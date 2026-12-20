//! `scanner discover|info|add|trust` (spec 9.1, 7.1).
//!
//! Trust on first use for `https://` scanners: `add` and `trust` read the certificate
//! the scanner presents (a handshake that sends no data), show its SHA-256 fingerprint
//! and pin it in the config only after an explicit confirmation: a `y` on the terminal,
//! or `--accept-fingerprint <sha256>` where there is no terminal. Everything afterwards
//! connects only to a scanner presenting exactly that certificate.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use wendeblatt_core::ExitCode;
use wendeblatt_core::config::{ScannerConfig, is_uuid, is_valid_name};
use wendeblatt_core::config_edit::{add_scanner, set_scanner_cert, update_config_file};
use wendeblatt_core::private::{ensure_private_dir, write_private_atomic};
use wendeblatt_core::text::printable;
use wendeblatt_scanner::escl::{EsclOptions, EsclScanner, normalise_base_url, sanitize_trace};
use wendeblatt_scanner::tls::{Fingerprint, probe_fingerprint};
use wendeblatt_scanner::{DiscoveredScanner, ScannerBackend};

use crate::app::App;
use crate::cli::ScannerCommand;
use crate::error::{CliError, CliResult};
use crate::target;

/// Printed when discovery finds nothing (spec CR-15): on macOS 15 and later this is
/// usually the Local Network permission.
const LOCAL_NETWORK_HINT: &str = "mDNS found no scanner. On macOS 15 and later the app that runs \
wendeblatt (Terminal, Raycast, ...) needs the Local Network permission: System Settings > \
Privacy & Security > Local Network. mDNS also works only on the scanner's own network (not \
through Tailscale, and not across subnets); add the scanner by URL instead: \
wendeblatt scanner add <name> --url http://<address>/eSCL";

pub(crate) fn run(app: &App, command: ScannerCommand) -> CliResult<()> {
    match command {
        ScannerCommand::Discover { timeout } => discover(app, timeout),
        ScannerCommand::Info { target, raw } => info(app, &target, raw.as_deref()),
        ScannerCommand::Add {
            name,
            url,
            uuid,
            prefer_http,
            accept_fingerprint,
        } => add(
            app,
            &name,
            url.as_deref(),
            uuid.as_deref(),
            prefer_http,
            accept_fingerprint.as_deref(),
        ),
        ScannerCommand::Trust {
            name,
            accept_fingerprint,
        } => trust(app, &name, accept_fingerprint.as_deref()),
    }
}

fn transport(url: &str) -> &'static str {
    if url.to_ascii_lowercase().starts_with("https://") {
        "https"
    } else {
        "http"
    }
}

fn scanner_json(s: &DiscoveredScanner) -> Value {
    json!({
        "name": s.name,
        "key": s.uuid.as_ref().map(|u| format!("uuid:{u}")),
        "uuid": s.uuid,
        "url": s.url,
        "transport": transport(&s.url),
        "http_url": s.http_url,
        "https_url": s.https_url,
        "model": s.model,
        "feeder": s.adf,
        "document_formats": s.document_formats,
        "color_spaces": s.color_spaces,
    })
}

fn discover(app: &App, timeout: u64) -> CliResult<()> {
    let found = app
        .discovery
        .discover(Duration::from_secs(timeout))
        .map_err(CliError::from)?;
    if found.is_empty() {
        return Err(CliError::new(
            ExitCode::ScannerUnreachable,
            format!("no eSCL scanner was announced via mDNS within {timeout} s"),
        )
        .with_hint(LOCAL_NETWORK_HINT));
    }
    let mut human = format!("{} scanner(s) found via mDNS:\n", found.len());
    for s in &found {
        human.push_str(&format!(
            "\n  {}{}\n",
            s.name,
            s.model
                .as_deref()
                .filter(|m| *m != s.name)
                .map(|m| format!(" ({m})"))
                .unwrap_or_default()
        ));
        human.push_str(&format!(
            "    id:      {}\n",
            s.uuid
                .as_ref()
                .map_or_else(|| "(none announced)".to_string(), |u| format!("uuid:{u}"))
        ));
        human.push_str(&format!("    url:     {}\n", s.url));
        if s.https && s.http_url.is_some() {
            human.push_str(&format!(
                "    http:    {}\n",
                s.http_url.as_deref().unwrap_or("")
            ));
        }
        human.push_str(&format!(
            "    feeder:  {}\n",
            if s.adf { "yes" } else { "not announced" }
        ));
        let cmd = match &s.uuid {
            Some(u) => format!("wendeblatt scanner add <name> --uuid {u}"),
            None => format!("wendeblatt scanner add <name> --url {}", s.url),
        };
        human.push_str(&format!("    add:     {cmd}\n"));
    }
    app.out.success(
        json!({
            "timeout_secs": timeout,
            "scanners": found.iter().map(scanner_json).collect::<Vec<_>>(),
        }),
        &human,
    );
    Ok(())
}

fn info(app: &App, reference: &str, raw: Option<&Path>) -> CliResult<()> {
    let t = target::resolve(&app.config, Some(reference), app.discovery.as_ref())?;
    let scanner = t.connect(EsclOptions::default())?;
    let caps = scanner.capabilities()?;
    // The feeder state is a nicety; a failing status request does not fail `info`.
    let adf_state = scanner.adf_state().ok().flatten();
    let trace = raw.map(|dir| save_trace(&scanner, dir)).transpose()?;
    let region = caps
        .max_region
        .map(|(w, h)| json!({ "width": w, "height": h }));
    let model = caps.make_and_model.as_deref().map(|m| printable(m, 80));
    let mut human = format!(
        "Scanner: {}\n",
        model.as_deref().unwrap_or("(model not reported)")
    );
    human.push_str(&format!("  url:         {}\n", t.url));
    human.push_str(&format!("  transport:   {}\n", transport(&t.url)));
    human.push_str(&format!("  found by:    {}\n", t.via.word()));
    human.push_str(&format!(
        "  uuid:        {}\n",
        caps.uuid.as_deref().unwrap_or("(not reported)")
    ));
    human.push_str(&format!(
        "  feeder:      {}{}\n",
        if caps.has_feeder { "yes" } else { "no" },
        adf_state
            .as_deref()
            .map(|s| format!(" ({s})"))
            .unwrap_or_default()
    ));
    human.push_str(&format!(
        "  resolutions: {}\n",
        join(
            &caps
                .resolutions_dpi
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
        )
    ));
    human.push_str(&format!("  colour:      {}\n", join(&caps.color_modes)));
    human.push_str(&format!(
        "  formats:     {}\n",
        join(&caps.document_formats)
    ));
    if let Some((w, h)) = caps.max_region {
        human.push_str(&format!("  max region:  {w} x {h} (1/300 inch)\n"));
    }
    if let Some(files) = &trace {
        human.push_str(&format!(
            "\nSanitised trace written:\n  {}\nCheck the files, then attach them to your bug report.\n",
            files.join("\n  ")
        ));
    }
    app.out.success(
        json!({
            "scanner": {
                "url": t.url,
                "transport": transport(&t.url),
                "key": t.key,
                "discovery": t.via.word(),
                "uuid": caps.uuid,
                "model": model,
                "feeder": caps.has_feeder,
                "adf_state": adf_state,
                "resolutions_dpi": caps.resolutions_dpi,
                "color_modes": caps.color_modes,
                "document_formats": caps.document_formats,
                "max_region": region,
            },
            "trace_files": trace,
        }),
        &human,
    );
    Ok(())
}

fn join(items: &[String]) -> String {
    if items.is_empty() {
        "(not reported)".to_string()
    } else {
        items.join(", ")
    }
}

// ---- trace ---------------------------------------------------------------------------

/// Writes `ScannerCapabilities.xml` and `ScannerStatus.xml`, sanitised, `0600`, into
/// `dir` (created `0700` if missing). Returns the file paths.
fn save_trace(scanner: &EsclScanner, dir: &Path) -> CliResult<Vec<String>> {
    let limits = wendeblatt_core::Limits::default();
    let documents = [
        ("ScannerCapabilities.xml", scanner.raw_capabilities()?),
        ("ScannerStatus.xml", scanner.raw_status()?),
    ];
    ensure_private_dir(dir)?;
    let mut written = Vec::new();
    for (name, bytes) in documents {
        let clean = sanitize_trace(&bytes, &limits)?;
        let path = dir.join(name);
        write_private_atomic(&path, clean.as_bytes())?;
        written.push(path.display().to_string());
    }
    Ok(written)
}

// ---- add and trust -------------------------------------------------------------------

fn is_https(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("https://")
}

/// Host and port of a normalised `https://` base URL.
fn https_host_port(url: &str) -> CliResult<(String, u16)> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| CliError::config("not an https:// URL"))?;
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (
            h,
            p.parse::<u16>()
                .map_err(|_| CliError::config("invalid port in the scanner URL"))?,
        ),
        _ => (authority, 443),
    };
    Ok((host.to_string(), port))
}

fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn confirm(question: &str) -> bool {
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "{question} [y/N] ");
    let _ = err.flush();
    drop(err);
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Reads the certificate of `url` and returns its fingerprint once the user confirmed it.
/// `previous` is the fingerprint pinned before (re-pinning), shown next to the new one.
fn confirmed_fingerprint(
    url: &str,
    previous: Option<&Fingerprint>,
    accept: Option<&str>,
) -> CliResult<Fingerprint> {
    let (host, port) = https_host_port(url)?;
    let found = probe_fingerprint(&host, port, Duration::from_secs(5))?;
    let refuse = |message: String| {
        CliError::new(ExitCode::TlsOrTransportPolicy, message)
            .with_details(json!({ "fingerprint": found.to_colon_hex() }))
    };
    if let Some(accepted) = accept {
        let accepted = Fingerprint::parse(accepted)?;
        if accepted != found {
            return Err(refuse(format!(
                "the scanner presents the certificate {found}, not {accepted}; nothing was pinned"
            )));
        }
        return Ok(found);
    }
    if !interactive() {
        return Err(refuse(format!(
            "the scanner presents the certificate with the SHA-256 fingerprint {found}; \
             pinning needs your confirmation"
        ))
        .with_hint(format!(
            "Check that this is your scanner, then repeat the command with: \
             --accept-fingerprint {found}"
        )));
    }
    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "The scanner presents a certificate with the SHA-256 fingerprint:"
    );
    let _ = writeln!(err, "  {found}");
    if let Some(old) = previous {
        let _ = writeln!(err, "The pinned certificate was:\n  {old}");
        let _ = writeln!(
            err,
            "This is expected after a factory reset or a firmware update. If nothing of the \
             kind happened, another device may be answering at the scanner's address."
        );
    }
    drop(err);
    if confirm("Trust this certificate and pin it?") {
        Ok(found)
    } else {
        Err(refuse(
            "the certificate was not trusted; nothing was pinned".into(),
        ))
    }
}

/// Where a scanner given by UUID is: from mDNS, https preferred. The flag says whether
/// the device also announced an http:// endpoint (the fallback of CRW-02).
fn url_from_discovery(app: &App, uuid: &str, prefer_http: bool) -> CliResult<(String, bool)> {
    let found = app
        .discovery
        .find_by_uuid(uuid, Duration::from_secs(5))
        .map_err(CliError::from)?
        .ok_or_else(|| {
            CliError::new(
                ExitCode::ScannerUnreachable,
                format!("mDNS did not find a scanner with the UUID {uuid}"),
            )
            .with_hint(LOCAL_NETWORK_HINT)
        })?;
    let url = if prefer_http {
        found.http_url.as_deref()
    } else {
        found.https_url.as_deref().or(found.http_url.as_deref())
    };
    let url = url.map(str::to_string).ok_or_else(|| {
        CliError::new(
            ExitCode::ScannerUnreachable,
            "the scanner announces no usable eSCL endpoint for that transport",
        )
    })?;
    Ok((url, found.http_url.is_some()))
}

fn entry_json(entry: &ScannerConfig, model: Option<&str>) -> Value {
    json!({
        "name": entry.name,
        "url": entry.url,
        "transport": transport(&entry.url),
        "uuid": entry.uuid,
        "cert_sha256": entry.cert_sha256,
        "pinned": entry.cert_sha256.is_some(),
        "model": model,
    })
}

fn add(
    app: &App,
    name: &str,
    url: Option<&str>,
    uuid: Option<&str>,
    prefer_http: bool,
    accept: Option<&str>,
) -> CliResult<()> {
    if !is_valid_name(name) {
        return Err(CliError::usage(
            "the scanner name must match [a-z0-9][a-z0-9-]{0,31} (lowercase letters, digits, hyphen)",
        ));
    }
    if app.config.scanner(name).is_some() {
        return Err(CliError::config(format!(
            "a scanner named {name:?} exists already; for a changed certificate use: \
             wendeblatt scanner trust {name}"
        )));
    }
    let uuid = uuid.map(str::to_ascii_lowercase);
    if let Some(u) = &uuid
        && !is_uuid(u)
    {
        return Err(CliError::usage(format!("{u:?} is not a UUID")));
    }
    let mut http_fallback = false;
    let url = match (url, &uuid) {
        (Some(u), _) => normalise_base_url(u).map_err(CliError::from)?,
        (None, Some(u)) => {
            let (found, has_http) = url_from_discovery(app, u, prefer_http)?;
            http_fallback = has_http && !prefer_http;
            normalise_base_url(&found).map_err(CliError::from)?
        }
        (None, None) => return Err(CliError::usage("give --url or --uuid")),
    };
    let cert = if is_https(&url) {
        // CRW-02: the https handshake of an older device can fail although it also
        // offers plain http. A probe failure carries no fingerprint (a declined or
        // mismatching one does); point to the http endpoint then.
        match confirmed_fingerprint(&url, None, accept) {
            Err(e) if http_fallback && e.details.is_none() => {
                let uuid = uuid.as_deref().unwrap_or("<uuid>");
                return Err(e.with_hint(format!(
                    "This scanner also offers plain http. If its https certificate or TLS \
                     settings are not accepted, add it over http with: \
                     wendeblatt scanner add {name} --uuid {uuid} --prefer-http"
                )));
            }
            other => Some(other?),
        }
    } else {
        if accept.is_some() {
            return Err(CliError::usage(
                "--accept-fingerprint only applies to https:// scanners",
            ));
        }
        None
    };

    // Best effort: read the device UUID and model so the scanner can be found by UUID
    // later. A scanner that is off right now is still added.
    let opts = EsclOptions {
        connect_timeout: Duration::from_secs(3),
        request_timeout: Duration::from_secs(5),
        pinned_certificate: cert,
        ..EsclOptions::default()
    };
    let (mut learned_uuid, mut model) = (None, None);
    match EsclScanner::new(&url, opts).and_then(|s| s.capabilities()) {
        Ok(caps) => {
            learned_uuid = caps.uuid;
            model = caps.make_and_model;
        }
        Err(e) => eprintln!(
            "note: the scanner did not answer ({}); it was added without checking it",
            printable(&e.to_string(), 120)
        ),
    }
    if let (Some(given), Some(learned)) = (&uuid, &learned_uuid)
        && given != learned
    {
        eprintln!("note: the scanner reports the UUID {learned}, not {given}; keeping {given}");
    }
    let entry = ScannerConfig {
        name: name.to_string(),
        url: url.clone(),
        uuid: uuid.or(learned_uuid).filter(|u| is_uuid(u)),
        cert_sha256: cert.map(|c| c.to_colon_hex()),
    };
    update_config_file(&app.paths.config, |text| {
        Ok((add_scanner(text, &entry)?, ()))
    })?;
    let mut human = format!("Added scanner {name}\n  url:   {}\n", entry.url);
    if let Some(u) = &entry.uuid {
        human.push_str(&format!("  id:    uuid:{u}\n"));
    }
    if let Some(fp) = &entry.cert_sha256 {
        human.push_str(&format!("  pinned certificate: {fp}\n"));
    }
    human.push_str(&format!(
        "Use it in a profile with: scanner = \"{name}\" (see: wendeblatt profile list)\n"
    ));
    app.out.success(
        json!({ "scanner": entry_json(&entry, model.as_deref()) }),
        &human,
    );
    Ok(())
}

fn trust(app: &App, name: &str, accept: Option<&str>) -> CliResult<()> {
    let entry = app.config.scanner(name).ok_or_else(|| {
        CliError::config(format!(
            "unknown scanner {name:?}; add it first with: wendeblatt scanner add {name} --url <url>"
        ))
    })?;
    // The scanner may have moved: use the address mDNS reports for a UUID-pinned entry.
    let t = target::resolve(&app.config, Some(name), app.discovery.as_ref())?;
    if !is_https(&t.url) {
        return Err(CliError::config(format!(
            "scanner {name:?} uses http://; there is no certificate to pin"
        )));
    }
    let previous = entry
        .cert_sha256
        .as_deref()
        .map(Fingerprint::parse)
        .transpose()?;
    let (host, port) = https_host_port(&t.url)?;
    let current = probe_fingerprint(&host, port, Duration::from_secs(5))?;
    if previous == Some(current) {
        let mut updated = entry.clone();
        updated.cert_sha256 = Some(current.to_colon_hex());
        app.out.success(
            json!({ "scanner": entry_json(&updated, None), "changed": false }),
            &format!("The certificate of {name} is already pinned and unchanged:\n  {current}"),
        );
        return Ok(());
    }
    let confirmed = confirmed_fingerprint(&t.url, previous.as_ref(), accept)?;
    let fp = confirmed.to_colon_hex();
    update_config_file(&app.paths.config, |text| {
        Ok((set_scanner_cert(text, name, &fp)?, ()))
    })?;
    let mut updated = entry.clone();
    updated.cert_sha256 = Some(fp.clone());
    app.out.success(
        json!({ "scanner": entry_json(&updated, None), "changed": true }),
        &format!("Pinned the certificate of {name}:\n  {fp}"),
    );
    Ok(())
}
