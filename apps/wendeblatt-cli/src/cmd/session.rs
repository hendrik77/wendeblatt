//! `session list|show|check|resolve|purge`.

use serde_json::json;
use wendeblatt_core::ExitCode;
use wendeblatt_core::session::{Resolution, Selection, SessionId, TrailingDecision};

use crate::app::{App, now};
use crate::cli::SessionCommand;
use crate::error::{CliError, CliResult};
use crate::render::{session_human, session_json};

fn count_active(app: &App) -> usize {
    app.store
        .list()
        .map_or(0, |all| all.iter().filter(|m| m.is_active()).count())
}

pub(crate) fn run(app: &App, command: SessionCommand) -> CliResult<()> {
    match command {
        SessionCommand::List => list(app),
        SessionCommand::Show(opt) => {
            let id = app.store.select(Selection::Active, opt.session.as_ref())?;
            let manifest = app.store.load_checked(&id, now())?;
            let view = manifest.view(app.ttl());
            let human = session_human(&manifest, &view, count_active(app) > 1);
            app.out.success(
                json!({ "session": session_json(&manifest, app.ttl()) }),
                &human,
            );
            Ok(())
        }
        SessionCommand::Check(_) => Err(CliError::not_available("session check")),
        SessionCommand::Resolve {
            session,
            accept_default,
            missing_back,
            unpaired_back,
            no_back,
            trailing_blank,
        } => {
            let resolution = if accept_default {
                Some(Resolution::AcceptDefault)
            } else if let Some(list) = missing_back {
                Some(Resolution::MissingBack(list))
            } else if let Some(list) = unpaired_back {
                Some(Resolution::UnpairedBack(list))
            } else if no_back {
                Some(Resolution::NoBack)
            } else {
                None
            };
            let decision = trailing_blank.as_deref().map(|d| match d {
                "keep" => TrailingDecision::Keep,
                _ => TrailingDecision::Drop,
            });
            if resolution.is_none() && decision.is_none() {
                return Err(CliError::usage(
                    "nothing to resolve: give --accept-default, --missing-back, \
                     --unpaired-back, --no-back or --trailing-blank",
                ));
            }
            let id = app
                .store
                .select(Selection::Active, session.session.as_ref())?;
            let mut guard = app.store.open_locked(&id, now())?;
            if let Some(r) = &resolution {
                guard.resolve(r, now())?;
            }
            if let Some(d) = decision {
                guard.set_trailing_blank_decision(d, now())?;
            }
            let manifest = guard.manifest().clone();
            drop(guard);
            let view = manifest.view(app.ttl());
            let human = format!(
                "Stored.\n{}",
                session_human(&manifest, &view, count_active(app) > 1)
            );
            app.out.success(
                json!({ "session": session_json(&manifest, app.ttl()) }),
                &human,
            );
            Ok(())
        }
        SessionCommand::Purge {
            session,
            all,
            expired,
        } => purge(app, session, all, expired),
    }
}

fn list(app: &App) -> CliResult<()> {
    let manifests = app.store.list()?;
    let sessions: Vec<_> = manifests
        .iter()
        .map(|m| session_json(m, app.ttl()))
        .collect();
    let mut human = String::new();
    if manifests.is_empty() {
        human.push_str("No sessions.\n");
    }
    for m in &manifests {
        let v = m.view(app.ttl());
        human.push_str(&format!(
            "{}  {:<8} {} front, {} back  profile {}\n",
            v.id,
            serde_json::to_value(v.state)
                .ok()
                .and_then(|s| s.as_str().map(str::to_string))
                .unwrap_or_default(),
            v.pages_front,
            v.pages_back,
            v.profile_slug
        ));
    }
    app.out.success(json!({ "sessions": sessions }), &human);
    Ok(())
}

fn purge(app: &App, session: Option<SessionId>, all: bool, expired: bool) -> CliResult<()> {
    let mut purged: Vec<String> = Vec::new();
    let mut busy: Vec<String> = Vec::new();
    if let Some(id) = session {
        app.store.load(&id)?;
        app.store.purge(&id, now())?;
        purged.push(id.to_string());
    } else if all {
        for m in app.store.list()? {
            match app.store.purge(&m.id, now()) {
                Ok(()) => purged.push(m.id.to_string()),
                Err(wendeblatt_core::Error::SessionBusy) => busy.push(m.id.to_string()),
                Err(e) => return Err(e.into()),
            }
        }
    } else if expired {
        // The startup housekeeping already removed the expired sessions; report
        // them, and sweep any that became expired meanwhile.
        purged.extend(app.housekeeping.expired.iter().map(ToString::to_string));
        for m in app.store.list()? {
            if m.is_expired(now(), app.ttl()) {
                match app.store.purge(&m.id, now()) {
                    Ok(()) => purged.push(m.id.to_string()),
                    Err(wendeblatt_core::Error::SessionBusy) => busy.push(m.id.to_string()),
                    Err(e) => return Err(e.into()),
                }
            }
        }
    } else {
        return Err(CliError::usage(
            "say what to purge: --session <id>, --all or --expired",
        ));
    }
    if !busy.is_empty() {
        return Err(CliError::new(
            ExitCode::SessionBusy,
            format!(
                "{} session(s) are locked by a running pass and were kept",
                busy.len()
            ),
        )
        .with_details(json!({ "purged": purged, "busy": busy })));
    }
    let human = if purged.is_empty() {
        "Nothing to purge.".to_string()
    } else {
        format!("Purged {} session(s): {}", purged.len(), purged.join(", "))
    };
    app.out.success(json!({ "purged": purged }), &human);
    Ok(())
}
