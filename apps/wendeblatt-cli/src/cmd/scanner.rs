//! `scanner discover` and `scanner info` (spec 9.1, 7.1).

use std::time::Duration;

use serde_json::{Value, json};
use wendeblatt_core::ExitCode;
use wendeblatt_core::text::printable;
use wendeblatt_scanner::escl::EsclOptions;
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
        ScannerCommand::Info { target } => info(app, &target),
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

fn info(app: &App, reference: &str) -> CliResult<()> {
    let t = target::resolve(&app.config, Some(reference), app.discovery.as_ref())?;
    let scanner = t.connect(EsclOptions::default())?;
    let caps = scanner.capabilities()?;
    // The feeder state is a nicety; a failing status request does not fail `info`.
    let adf_state = scanner.adf_state().ok().flatten();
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
            }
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
