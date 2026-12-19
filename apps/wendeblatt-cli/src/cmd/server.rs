//! `server add|list|set-token|test|remove` and the helpers other commands use to find a
//! server and its token (spec 9.1, ADR 0010).

use std::path::Path;

use serde_json::{Value, json};
use wendeblatt_core::ExitCode;
use wendeblatt_core::Secret;
use wendeblatt_core::config::{Config, ProfileConfig, ServerConfig, is_valid_name};
use wendeblatt_core::config_edit::{add_server, remove_server, update_config_file};
use wendeblatt_paperless::{BaseUrl, ClientOptions, PaperlessClient, PaperlessError};

use crate::app::App;
use crate::cli::ServerCommand;
use crate::error::{CliError, CliResult};
use crate::secrets::read_token;

pub(crate) fn run(app: &App, command: ServerCommand) -> CliResult<()> {
    match command {
        ServerCommand::Add {
            name,
            url,
            ca_file,
            token_stdin,
        } => add(app, &name, &url, ca_file.as_deref(), token_stdin),
        ServerCommand::List => {
            list(app);
            Ok(())
        }
        ServerCommand::SetToken { name, token_stdin } => set_token(app, &name, token_stdin),
        ServerCommand::Test { name } => test(app, &name),
        ServerCommand::Remove { name } => remove(app, &name),
    }
}

// ---- helpers used by send, session check and doctor ---------------------------------

/// Picks the server for `send`: `--server`, else the profile's `server`, else
/// `default_server`, else the only configured server.
pub(crate) fn resolve_server<'a>(
    config: &'a Config,
    explicit: Option<&str>,
    profile: Option<&ProfileConfig>,
) -> CliResult<&'a ServerConfig> {
    let name = explicit
        .map(str::to_string)
        .or_else(|| profile.and_then(|p| p.server.clone()))
        .or_else(|| config.default_server.clone());
    if let Some(name) = name {
        return config.server(&name).ok_or_else(|| {
            CliError::config(format!(
                "unknown server {name:?}; see: wendeblatt server list"
            ))
        });
    }
    match config.servers.as_slice() {
        [only] => Ok(only),
        [] => Err(CliError::config(
            "no Paperless server is configured; add one with: wendeblatt server add <name> --url <url>",
        )),
        _ => Err(CliError::config(
            "several servers are configured; choose one with --server <name> or set default_server",
        )),
    }
}

/// The token of `server`, or exit 40 if none is stored.
pub(crate) fn token_of(app: &App, server: &ServerConfig) -> CliResult<Secret> {
    app.secrets.get(&server.name)?.ok_or_else(|| {
        CliError::new(
            ExitCode::Keychain,
            format!("no token is stored for server {:?}", server.name),
        )
        .with_hint(format!(
            "Store one with: wendeblatt server set-token {} --token-stdin",
            server.name
        ))
    })
}

/// A client for `server` with its stored token.
pub(crate) fn client_for(
    app: &App,
    server: &ServerConfig,
    options: ClientOptions,
) -> CliResult<PaperlessClient> {
    let token = token_of(app, server)?;
    Ok(PaperlessClient::new(server, Some(token), options)?)
}

fn file_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

fn transport(server: &ServerConfig) -> &'static str {
    if server.url.to_ascii_lowercase().starts_with("https://") {
        "https"
    } else {
        "http"
    }
}

fn server_json(app: &App, server: &ServerConfig, check_token: bool) -> Value {
    let token = if check_token {
        match app.secrets.get(&server.name) {
            Ok(Some(_)) => "stored",
            Ok(None) => "missing",
            Err(_) => "unavailable",
        }
    } else {
        "stored"
    };
    json!({
        "name": server.name,
        "url": server.url,
        "transport": transport(server),
        "ca_file": server.ca_file.as_deref().and_then(file_name),
        "allow_insecure_http": server.allow_insecure_http,
        "default": app.config.default_server.as_deref() == Some(server.name.as_str()),
        "token": token,
    })
}

// ---- commands -------------------------------------------------------------------------

fn add(
    app: &App,
    name: &str,
    url: &str,
    ca_file: Option<&Path>,
    token_stdin: bool,
) -> CliResult<()> {
    if !is_valid_name(name) {
        return Err(CliError::usage(
            "the server name must match [a-z0-9][a-z0-9-]{0,31} (lowercase letters, digits, hyphen)",
        ));
    }
    if app.config.server(name).is_some() {
        return Err(CliError::config(format!(
            "server {name:?} already exists; change its token with `server set-token {name}` \
             or remove it first"
        )));
    }
    let base = BaseUrl::parse(url).map_err(|e| CliError::usage(e.to_string()))?;
    if !base.is_https() {
        // Spec 9.1: `server add` refuses http:// (no flag enables it).
        return Err(CliError::from(PaperlessError::InsecureHttp));
    }
    let ca_file = ca_file
        .map(|p| {
            std::path::absolute(p)
                .map(|a| a.to_string_lossy().into_owned())
                .map_err(|e| CliError::usage(format!("invalid --ca-file: {e}")))
        })
        .transpose()?;
    let entry = ServerConfig {
        name: name.to_string(),
        url: base.as_string(),
        ca_file,
        allow_insecure_http: false,
    };
    // Validate the CA file and the URL as the client will use them, before any prompt.
    PaperlessClient::new(&entry, None, ClientOptions::default())?;

    let token = read_token(token_stdin, name)?;
    app.secrets.set(name, &token)?;
    let written = update_config_file(&app.paths.config, |text| {
        add_server(text, &entry).map(|t| (t, ()))
    });
    if let Err(e) = written {
        // Do not leave a token behind for a server that was not added.
        let _ = app.secrets.delete(name);
        return Err(e.into());
    }
    let stripped = base.stripped_path().map(str::to_string);
    let mut human = format!("Added server {name} ({}).\n", entry.url);
    if let Some(s) = &stripped {
        human.push_str(&format!(
            "Removed the web-UI path {s} from the URL; Wendeblatt appends /api/ itself.\n"
        ));
    }
    human.push_str(&format!(
        "The token is stored in the Keychain.\nCheck the connection with: wendeblatt server test {name}"
    ));
    app.out.success(
        json!({
            "server": server_json_after_add(&entry),
            "stripped_path": stripped,
        }),
        &human,
    );
    Ok(())
}

fn server_json_after_add(entry: &ServerConfig) -> Value {
    json!({
        "name": entry.name,
        "url": entry.url,
        "transport": transport(entry),
        "ca_file": entry.ca_file.as_deref().and_then(file_name),
        "allow_insecure_http": false,
        "default": false,
        "token": "stored",
    })
}

fn list(app: &App) {
    let servers: Vec<Value> = app
        .config
        .servers
        .iter()
        .map(|s| server_json(app, s, true))
        .collect();
    let mut human = String::new();
    for s in &servers {
        human.push_str(&format!(
            "{}{}  {}  [{}{}]  token: {}\n",
            s["name"].as_str().unwrap_or(""),
            if s["default"] == true {
                " (default)"
            } else {
                ""
            },
            s["url"].as_str().unwrap_or(""),
            s["transport"].as_str().unwrap_or(""),
            if s["ca_file"].is_null() {
                ""
            } else {
                ", ca_file"
            },
            s["token"].as_str().unwrap_or(""),
        ));
    }
    if servers.is_empty() {
        human.push_str("No servers. Add one with: wendeblatt server add <name> --url <url>");
    }
    app.out.success(json!({ "servers": servers }), &human);
}

fn existing<'a>(app: &'a App, name: &str) -> CliResult<&'a ServerConfig> {
    app.config.server(name).ok_or_else(|| {
        CliError::config(format!(
            "unknown server {name:?}; see: wendeblatt server list"
        ))
    })
}

fn set_token(app: &App, name: &str, token_stdin: bool) -> CliResult<()> {
    let server = existing(app, name)?;
    let token = read_token(token_stdin, name)?;
    app.secrets.set(&server.name, &token)?;
    app.out.success(
        json!({ "server": server.name, "token": "stored" }),
        &format!("Stored the token for {name}."),
    );
    Ok(())
}

fn test(app: &App, name: &str) -> CliResult<()> {
    let server = existing(app, name)?;
    let client = client_for(app, server, ClientOptions::default())?;
    let info = client.test_connection()?;
    let api_ok = info.api_version.is_some();
    let human = format!(
        "{name}: reachable over {}, token accepted{}.\nPaperless-ngx {} (REST API {}).{}",
        transport(server),
        info.username
            .as_deref()
            .map(|u| format!(" (user {u})"))
            .unwrap_or_default(),
        info.server_version.as_deref().unwrap_or("version unknown"),
        info.api_version.as_deref().unwrap_or("unknown"),
        if client.base().is_tailnet_host() {
            "\nThe host is on your tailnet: Tailscale must be running to upload."
        } else {
            ""
        }
    );
    app.out.success(
        json!({
            "server": server.name,
            "url": client.base().as_string(),
            "transport": transport(server),
            "reachable": true,
            "authenticated": true,
            "user": info.username,
            "server_version": info.server_version,
            "api_version": info.api_version,
            "api_version_reported": api_ok,
            "tailnet_host": client.base().is_tailnet_host(),
        }),
        &human,
    );
    Ok(())
}

fn remove(app: &App, name: &str) -> CliResult<()> {
    existing(app, name)?;
    let cleared = update_config_file(&app.paths.config, |text| remove_server(text, name))?;
    // The config no longer lists the server; failing to delete the token must not hide
    // that, but it must be said.
    let token_deleted = match app.secrets.delete(name) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("warning: the token of {name} could not be deleted: {e}");
            false
        }
    };
    app.taxonomy_cache().remove(name);
    app.out.success(
        json!({
            "removed": name,
            "token_deleted": token_deleted,
            "default_cleared": cleared,
        }),
        &format!(
            "Removed server {name}{}{}.",
            if token_deleted { " and its token" } else { "" },
            if cleared {
                " (it was the default server)"
            } else {
                ""
            }
        ),
    );
    Ok(())
}
