//! `doctor`: checks the setup and says what is wrong (spec 9.1, 10.3).
//!
//! It never prints a secret: the checks only say whether a token is stored. Each check
//! has a status (`ok`, `warn`, `fail`, `skipped`); any `fail` makes the command exit
//! with the code of the first failure (30, 32, 40, 60 ...) and, with `--json`, the error
//! envelope carries the full list under `error.details`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use wendeblatt_core::ExitCode;
use wendeblatt_core::config::{Config, ServerConfig};
use wendeblatt_core::session::SessionStore;
use wendeblatt_paperless::{BaseUrl, ClientOptions, PaperlessClient, PaperlessError, SecretStore};
use wendeblatt_scanner::escl::EsclOptions;
use wendeblatt_scanner::{ScannerBackend, ScannerDiscovery};

use crate::app::load_config;
use crate::error::{CliError, CliResult};
use crate::output::Out;
use crate::paths;
use crate::secrets;
use crate::target;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    Warn,
    Fail,
    Skipped,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
            Status::Skipped => "skipped",
        }
    }
}

struct Check {
    id: String,
    status: Status,
    message: String,
    exit: Option<ExitCode>,
    hint: Option<String>,
    extra: Value,
}

impl Check {
    fn new(id: impl Into<String>, status: Status, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status,
            message: message.into(),
            exit: None,
            hint: None,
            extra: json!({}),
        }
    }

    fn ok(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(id, Status::Ok, message)
    }

    fn failed(id: impl Into<String>, code: ExitCode, message: impl Into<String>) -> Self {
        let mut c = Self::new(id, Status::Fail, message);
        c.exit = Some(code);
        c
    }

    fn hint(mut self, hint: Option<impl Into<String>>) -> Self {
        self.hint = hint.map(Into::into);
        self
    }

    fn with(mut self, key: &str, value: Value) -> Self {
        if let Some(map) = self.extra.as_object_mut() {
            map.insert(key.to_string(), value);
        }
        self
    }

    fn json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "status": self.status.word(),
            "message": self.message,
        });
        if let Some(map) = v.as_object_mut() {
            if let Some(code) = self.exit {
                map.insert("exit_code".into(), json!(code.as_u8()));
            }
            if let Some(h) = &self.hint {
                map.insert("hint".into(), json!(h));
            }
            if let Some(extra) = self.extra.as_object() {
                map.extend(extra.clone());
            }
        }
        v
    }
}

fn mode_of(path: &Path) -> Option<u32> {
    std::fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn run(out: Out) -> CliResult<()> {
    let mut checks: Vec<Check> = Vec::new();
    let paths = paths::from_env()?;

    // Config.
    let config = if paths.config.exists() {
        match Config::load(&paths.config) {
            Ok(c) => {
                checks.push(Check::ok(
                    "config",
                    format!(
                        "{} server(s), {} scanner(s), {} profile(s)",
                        c.servers.len(),
                        c.scanners.len(),
                        c.profiles.len()
                    ),
                ));
                c
            }
            Err(e) => {
                checks.push(
                    Check::failed("config", e.exit_code(), e.to_string())
                        .hint(Some("Fix the file; see docs/examples/config.example.toml")),
                );
                empty_config()?
            }
        }
    } else {
        checks.push(Check::new(
            "config",
            Status::Warn,
            "there is no config file yet; add a server with `wendeblatt server add`",
        ));
        load_config(&paths.config)?
    };
    if let Some(mode) = mode_of(&paths.config).filter(|m| m & 0o077 != 0) {
        checks.push(
            Check::new(
                "config_permissions",
                Status::Warn,
                format!("the config file has mode {mode:03o}; 0600 is expected"),
            )
            .hint(Some(
                "Run: chmod 600 <config file> (see: wendeblatt config path)",
            )),
        );
    }

    // Session store.
    match SessionStore::open_default() {
        Ok(store) => {
            let n = store.list().map_or(0, |l| l.len());
            let loose = mode_of(store.root()).filter(|m| m & 0o077 != 0);
            checks.push(match loose {
                Some(m) => Check::new(
                    "session_store",
                    Status::Warn,
                    format!("the session store has mode {m:03o}; 0700 is expected"),
                ),
                None => Check::ok("session_store", format!("{n} session(s) in the store")),
            });
        }
        Err(e) => checks.push(Check::failed("session_store", e.exit_code(), e.to_string())),
    }

    // Secret store.
    let store = secrets::open();
    let secret_ok = match store.probe() {
        Ok(()) => {
            checks.push(Check::ok("secret_store", store.describe()));
            true
        }
        Err(e) => {
            checks.push(
                Check::failed(
                    "secret_store",
                    e.exit_code(),
                    format!("{}: {e}", store.describe()),
                )
                .hint(Some(e.hint())),
            );
            false
        }
    };

    // Scanners.
    let discovery = target::open_discovery();
    let mut tailnet = 0usize;
    for s in &config.scanners {
        checks.push(scanner_check(&config, &s.name, discovery.as_ref()));
        if BaseUrl::parse(&s.url).is_ok_and(|b| b.is_tailnet_host()) {
            tailnet += 1;
        }
    }
    if config.scanners.is_empty() {
        checks.push(Check::new(
            "scanners",
            Status::Skipped,
            "no scanner is configured (see: wendeblatt scanner discover, then scanner add)",
        ));
    }
    checks.push(discovery_check(discovery.as_ref()));

    // Servers.
    for server in &config.servers {
        let check = server_check(server, store.as_ref(), secret_ok);
        if BaseUrl::parse(&server.url).is_ok_and(|b| b.is_tailnet_host()) {
            tailnet += 1;
        }
        checks.push(check);
    }
    if config.servers.is_empty() {
        checks.push(Check::new(
            "servers",
            Status::Skipped,
            "no Paperless server is configured",
        ));
    }
    if tailnet > 0 {
        checks.push(Check::ok(
            "tailscale",
            format!(
                "{tailnet} configured host(s) are on your tailnet: Tailscale must be running \
                 on this Mac to reach them"
            ),
        ));
    }
    report(out, &checks)
}

fn empty_config() -> CliResult<Config> {
    Ok(Config::parse("schema_version = 1\n")?)
}

/// Browses mDNS for a short while: `ok` if anything answers, a warning (never a failure,
/// the manual URL path stays usable) with the Local Network hint otherwise.
fn discovery_check(discovery: &dyn ScannerDiscovery) -> Check {
    match discovery.discover(Duration::from_secs(2)) {
        Ok(found) if !found.is_empty() => Check::ok(
            "discovery",
            format!("mDNS found {} scanner(s) on this network", found.len()),
        ),
        Ok(_) => Check::new(
            "discovery",
            Status::Warn,
            "mDNS found no scanner on this network",
        )
        .hint(Some(
            "On macOS 15 and later the Local Network permission of Terminal or Raycast may be \
             missing (System Settings > Privacy & Security > Local Network). mDNS does not \
             cross Tailscale; use a manual scanner URL there.",
        )),
        Err(e) => Check::new("discovery", Status::Warn, e.to_string()),
    }
}

fn scanner_check(config: &Config, name: &str, discovery: &dyn ScannerDiscovery) -> Check {
    let id = format!("scanner:{name}");
    let t = match target::resolve(config, Some(name), discovery) {
        Ok(t) => t,
        Err(e) => return Check::failed(id, e.code, e.message),
    };
    let transport = if t.url.to_ascii_lowercase().starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let extra = |c: Check| {
        c.with("transport", json!(transport))
            .with("discovery", json!(t.via.word()))
    };
    let opts = EsclOptions {
        connect_timeout: Duration::from_secs(3),
        request_timeout: Duration::from_secs(5),
        ..EsclOptions::default()
    };
    let scanner = match t.connect(opts) {
        Ok(s) => s,
        Err(e) => {
            let hint = e.hint_text();
            return extra(Check::failed(id, e.code, e.message).hint(hint));
        }
    };
    let how = match t.via {
        target::Via::Manual => "manual URL",
        target::Via::Discovered => "found via mDNS",
        target::Via::StoredUrl => "mDNS did not find it, stored URL",
    };
    match scanner.capabilities() {
        Ok(caps) => extra(Check::ok(
            id,
            format!(
                "reachable over {transport} ({how}){}",
                caps.make_and_model
                    .map(|m| format!(": {}", wendeblatt_core::text::printable(&m, 60)))
                    .unwrap_or_default()
            ),
        )),
        Err(e) => {
            let msg = wendeblatt_core::text::printable(&e.to_string(), 200);
            let code = e.exit_code();
            extra(Check::failed(id, code, msg).hint(Some(
                "Check that the scanner is on, on the same network, and that the terminal \
                 has the macOS Local Network permission.",
            )))
        }
    }
}

fn server_check(server: &ServerConfig, store: &dyn SecretStore, secret_ok: bool) -> Check {
    let id = format!("server:{}", server.name);
    let https = server.url.to_ascii_lowercase().starts_with("https://");
    let trust = match (&server.ca_file, https) {
        (Some(p), _) => format!(
            "CA file {}",
            Path::new(p)
                .file_name()
                .map_or_else(|| "?".to_string(), |n| n.to_string_lossy().into_owned())
        ),
        (None, true) => "platform trust store".to_string(),
        (None, false) => "plain HTTP by explicit opt-in".to_string(),
    };
    let transport = format!("{} ({trust})", if https { "https" } else { "http" });
    let with = |c: Check| {
        c.with("transport", json!(if https { "https" } else { "http" }))
            .with("trust", json!(trust))
            .with("discovery", json!("manual"))
    };
    let opts = ClientOptions {
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(10),
        ..ClientOptions::default()
    };
    let token = if secret_ok {
        store.get(&server.name)
    } else {
        Ok(None)
    };
    let token = match token {
        Ok(t) => t,
        Err(e) => {
            return with(
                Check::failed(id, e.exit_code(), format!("{transport}: {e}")).hint(Some(e.hint())),
            );
        }
    };
    let has_token = token.is_some();
    let client = match PaperlessClient::new(server, token, opts) {
        Ok(c) => c,
        Err(e) => return with(from_paperless(id, &transport, &e)),
    };
    match client.test_connection() {
        Ok(info) => with(Check::ok(
            id,
            format!(
                "{transport}: reachable, TLS and token fine{}; Paperless-ngx {} (REST API {})",
                info.username
                    .map(|u| format!(" (user {u})"))
                    .unwrap_or_default(),
                info.server_version.as_deref().unwrap_or("?"),
                info.api_version.as_deref().unwrap_or("?"),
            ),
        )),
        // No token stored: reachability and TLS were fine if the server answered 401.
        Err(PaperlessError::Unauthorized) if !has_token => with(
            Check::failed(
                id,
                ExitCode::Keychain,
                format!("{transport}: the server is reachable, but no token is stored"),
            )
            .hint(Some(format!(
                "Store one with: wendeblatt server set-token {} --token-stdin",
                server.name
            ))),
        ),
        Err(e) => with(from_paperless(id, &transport, &e)),
    }
}

fn from_paperless(id: String, transport: &str, e: &PaperlessError) -> Check {
    Check::failed(id, e.exit_code(), format!("{transport}: {e}")).hint(e.hint())
}

fn report(out: Out, checks: &[Check]) -> CliResult<()> {
    let count = |s: Status| checks.iter().filter(|c| c.status == s).count();
    let summary = json!({
        "ok": count(Status::Ok),
        "warn": count(Status::Warn),
        "fail": count(Status::Fail),
        "skipped": count(Status::Skipped),
    });
    let list: Vec<Value> = checks.iter().map(Check::json).collect();
    let mut human = String::new();
    for c in checks {
        human.push_str(&format!(
            "[{:<7}] {}: {}\n",
            c.status.word(),
            c.id,
            c.message
        ));
        if let (Some(h), true) = (&c.hint, c.status != Status::Ok) {
            human.push_str(&format!("           hint: {h}\n"));
        }
    }
    let failed: Vec<&Check> = checks.iter().filter(|c| c.status == Status::Fail).collect();
    if let Some(first) = failed.first() {
        if !out.json {
            print!("{human}");
        }
        let code = first.exit.unwrap_or(ExitCode::Internal);
        return Err(CliError::new(
            code,
            format!("{} check(s) failed; see the list above", failed.len()),
        )
        .with_details(json!({ "checks": list, "summary": summary })));
    }
    out.success(json!({ "checks": list, "summary": summary }), &human);
    Ok(())
}
