//! `send`, the upload step shared with `scan ... --send`, and `session check`
//! (spec 8, 9.1, Appendix A.3 S4 to S6).
//!
//! Order of events, so that a failure never loses scans:
//! 1. lock the session and compute the page layout: a page-count mismatch (exit 20), an
//!    unresolved trailing blank (exit 21) or a wrong state (exit 53) stop here, before
//!    any network or Keychain access;
//! 2. find the server and its token (exit 60 / 40);
//! 3. build `document.pdf` inside the session directory (mode `0600`);
//! 4. upload (the session stays `merged` on any error, with `last_error` recorded);
//! 5. `merged` to `uploaded` as soon as Paperless returned a task ID;
//! 6. unless `--no-wait`, poll the task: `SUCCESS` purges the session, `FAILURE` returns
//!    it to `merged`, a timeout keeps it `uploaded` (exit 37).

use std::time::Duration;

use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use wendeblatt_core::ExitCode;
use wendeblatt_core::config::ProfileConfig;
use wendeblatt_core::pdf::export_session_pdf;
use wendeblatt_core::session::{Selection, SessionGuard, SessionId, SessionState};
use wendeblatt_paperless::{
    ClientOptions, Kind, PaperlessClient, PaperlessError, PollOptions, TaskState, Taxonomy,
    UploadMeta,
};

use crate::app::{App, now};
use crate::cli::{SendArgs, SessionOpt};
use crate::cmd::server::{client_for, resolve_server, token_of};
use crate::error::{CliError, CliResult};

/// What the user asked `send` to do.
#[derive(Debug, Clone, Default)]
pub(crate) struct SendRequest {
    pub server: Option<String>,
    pub title: Option<String>,
    pub created: Option<String>,
    pub correspondent: Option<String>,
    pub document_type: Option<String>,
    pub tags: Vec<String>,
    pub no_wait: bool,
    pub wait_timeout: Option<u64>,
}

/// The result of a send: the JSON fields and the human text.
pub(crate) struct SendOutcome {
    pub json: Value,
    pub human: String,
}

pub(crate) fn run(app: &App, args: &SendArgs) -> CliResult<()> {
    let request = SendRequest {
        server: args.server.clone(),
        title: args.title.clone(),
        created: args.created.clone(),
        correspondent: args.correspondent.clone(),
        document_type: args.document_type.clone(),
        tags: args.tag.clone(),
        no_wait: args.no_wait,
        wait_timeout: args.wait_timeout,
    };
    let id = app
        .store
        .select(Selection::Active, args.session.session.as_ref())?;
    let outcome = send_session(app, &id, &request)?;
    app.out.success(outcome.json, &outcome.human);
    Ok(())
}

/// Checks, before a scan starts, that a later `--send` can work: the server resolves and
/// a token is stored. A scan whose upload cannot work is not worth starting.
pub(crate) fn preflight(app: &App, server: Option<&str>, profile_slug: &str) -> CliResult<()> {
    let profile = app.config.profile(profile_slug);
    let server = resolve_server(&app.config, server, profile)?;
    token_of(app, server)?;
    Ok(())
}

fn progress(app: &App, text: &str) {
    if !app.out.json {
        eprintln!("{text}");
    }
}

fn session_error(err: CliError, id: &SessionId) -> CliError {
    err.with_details(json!({ "session_id": id.to_string() }))
}

fn parse_created(text: &str) -> CliResult<String> {
    if is_date(text) || OffsetDateTime::parse(text, &Rfc3339).is_ok() {
        Ok(text.to_string())
    } else {
        Err(CliError::usage(
            "--created must be a date (2026-12-19) or an RFC 3339 time (2026-12-19T08:30:00+01:00)",
        ))
    }
}

fn is_date(text: &str) -> bool {
    time::format_description::parse_borrowed::<2>("[year]-[month]-[day]")
        .ok()
        .and_then(|f| time::Date::parse(text, &f).ok())
        .is_some()
}

/// Numeric IDs are used as they are; anything else is a name.
fn numeric(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().filter(|n| *n > 0)
}

fn needs_names(req: &SendRequest) -> bool {
    req.correspondent
        .as_deref()
        .is_some_and(|c| numeric(c).is_none())
        || req
            .document_type
            .as_deref()
            .is_some_and(|c| numeric(c).is_none())
        || req.tags.iter().any(|t| numeric(t).is_none())
}

/// Resolved IDs of the optional fields.
struct Resolved {
    correspondent: Option<u64>,
    document_type: Option<u64>,
    tags: Vec<u64>,
}

fn resolve_with(tax: &Taxonomy, req: &SendRequest) -> Result<Resolved, PaperlessError> {
    let one = |kind: Kind, value: Option<&String>| {
        value
            .map(|v| numeric(v).map_or_else(|| tax.resolve(kind, v), Ok))
            .transpose()
    };
    let mut tags = Vec::new();
    for t in &req.tags {
        tags.push(numeric(t).map_or_else(|| tax.resolve(Kind::Tag, t), Ok)?);
    }
    Ok(Resolved {
        correspondent: one(Kind::Correspondent, req.correspondent.as_ref())?,
        document_type: one(Kind::DocumentType, req.document_type.as_ref())?,
        tags,
    })
}

/// Resolves names through the cached taxonomy; a name that is not found triggers one
/// fresh fetch (the list may have changed on the server). The flag says whether the
/// answer came from the cache (it may be stale, see `refresh_names`).
fn resolve_names(
    app: &App,
    client: &PaperlessClient,
    server: &str,
    req: &SendRequest,
) -> CliResult<(Resolved, bool)> {
    let numbers_only = || {
        resolve_with(
            &Taxonomy {
                server: server.to_string(),
                fetched_at: OffsetDateTime::UNIX_EPOCH,
                correspondents: vec![],
                document_types: vec![],
                tags: vec![],
            },
            req,
        )
    };
    if !needs_names(req) {
        return Ok((numbers_only()?, false));
    }
    if let Some(cached) = app.taxonomy_cache().load(server, now())
        && let Ok(resolved) = resolve_with(&cached, req)
    {
        return Ok((resolved, true));
    }
    Ok((refresh_names(app, client, server, req)?, false))
}

/// Fetches the taxonomy afresh, stores it and resolves the names against it.
fn refresh_names(
    app: &App,
    client: &PaperlessClient,
    server: &str,
    req: &SendRequest,
) -> CliResult<Resolved> {
    progress(
        app,
        "Fetching correspondents, document types and tags from Paperless...",
    );
    let fresh = client.fetch_taxonomy(server, now())?;
    if let Err(e) = app.taxonomy_cache().store(&fresh) {
        tracing::warn!("the taxonomy cache could not be written: {e}");
    }
    Ok(resolve_with(&fresh, req)?)
}

/// `scan-YYYYMMDD-HHMMSS.pdf` in the user's local time (Paperless uses the file name as
/// the title when none is given). If the local offset cannot be determined (a
/// multi-threaded process on Unix), UTC is used.
fn upload_filename() -> String {
    let t = OffsetDateTime::now_local().unwrap_or_else(|_| now());
    format!(
        "scan-{:04}{:02}{:02}-{:02}{:02}{:02}.pdf",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// Uploads one session. See the module documentation for the order of events.
#[allow(clippy::too_many_lines)]
pub(crate) fn send_session(app: &App, id: &SessionId, req: &SendRequest) -> CliResult<SendOutcome> {
    let mut guard = app.store.open_locked(id, now())?;
    // 1. Page order: exit 20 / 21 / 53 before any network or Keychain access.
    if let Err(e) = guard.manifest().layout() {
        let hint = (guard.manifest().state == SessionState::Uploaded)
            .then_some("The upload was already accepted; check it with: wendeblatt session check");
        let mut err = session_error(CliError::from(e), id);
        if let Some(h) = hint {
            err = err.with_hint(h);
        }
        return Err(err);
    }
    // 2. Server, token, metadata.
    let profile = app.config.profile(&guard.manifest().options.profile_slug);
    let server = resolve_server(&app.config, req.server.as_deref(), profile)?;
    let created = req.created.as_deref().map(parse_created).transpose()?;
    let client = client_for(app, server, ClientOptions::default())?;
    let (mut resolved, from_cache) = resolve_names(app, &client, &server.name, req)?;
    let mut tags = merged_tags(profile, &resolved.tags);

    // 3. The PDF.
    let pdf = guard.dir().join("document.pdf");
    let summary = export_session_pdf(
        guard.dir(),
        guard.manifest(),
        &app.config.limits,
        &pdf,
        true,
        true,
    )
    .map_err(|e| session_error(e.into(), id))?;
    progress(
        app,
        &format!(
            "Uploading {} page(s), {} bytes to {}...",
            summary.pages, summary.bytes, server.name
        ),
    );

    // 4. Upload.
    let mut meta = UploadMeta {
        title: req.title.clone(),
        created,
        correspondent: resolved.correspondent,
        document_type: resolved.document_type,
        tags,
        filename: upload_filename(),
    };
    let mut result = client.upload(&pdf, &meta);
    // CRW-11: HTTP 400 for IDs that came from the 24 h cache may mean the object was
    // deleted on the server. Refresh the cache once and retry if the IDs changed.
    if from_cache
        && matches!(result, Err(PaperlessError::BadRequest(_)))
        && let Ok(fresh) = refresh_names(app, &client, &server.name, req)
    {
        tags = merged_tags(profile, &fresh.tags);
        if fresh.correspondent != resolved.correspondent
            || fresh.document_type != resolved.document_type
            || fresh.tags != resolved.tags
        {
            resolved = fresh;
            meta.correspondent = resolved.correspondent;
            meta.document_type = resolved.document_type;
            meta.tags = tags;
            result = client.upload(&pdf, &meta);
        }
    }
    let task_id = match result {
        Ok(task) => task,
        Err(e) => return Err(fail_kept(&mut guard, id, e)),
    };

    // 5. merged -> uploaded.
    guard.update(|m| m.mark_uploaded(&server.name, &task_id, now()))?;
    let mut json = json!({
        "session_id": id.to_string(),
        "server": server.name,
        "task_id": task_id,
        "pages": summary.pages,
        "bytes": summary.bytes,
    });
    if req.no_wait {
        merge(
            &mut json,
            json!({
                "state": "uploaded", "waited": false, "task_status": "PENDING",
                "document_id": Value::Null, "purged": false,
            }),
        );
        return Ok(SendOutcome {
            human: format!(
                "Uploaded to {} (task {task_id}). Not waiting for Paperless.\n\
                 Check the result later with: wendeblatt session check",
                server.name
            ),
            json,
        });
    }

    // 6. Wait for the task.
    progress(app, "Waiting for Paperless to process the document...");
    let poll = PollOptions {
        timeout: Duration::from_secs(req.wait_timeout.unwrap_or(120)),
        ..PollOptions::default()
    };
    match client.wait_for_task(&task_id, &poll) {
        Ok(done) => {
            confirm_and_purge(guard)?;
            let duplicates = done
                .document_id
                .map(|d| client.duplicates_of(d))
                .unwrap_or_default();
            merge(
                &mut json,
                json!({
                    "state": "confirmed", "waited": true, "task_status": "SUCCESS",
                    "document_id": done.document_id, "purged": true,
                    "possible_duplicate_of": duplicates,
                }),
            );
            Ok(SendOutcome {
                human: format!(
                    "Paperless stored the document{} on {}. The local session was removed.{}",
                    done.document_id
                        .map(|d| format!(" (document #{d})"))
                        .unwrap_or_default(),
                    server.name,
                    duplicate_warning(&duplicates)
                ),
                json,
            })
        }
        Err(e) => Err(fail_after_upload(&mut guard, id, &task_id, e)),
    }
}

/// The non-fatal warning of Paperless-ngx 3.x, which stores duplicates as new documents.
fn duplicate_warning(duplicates: &[u64]) -> String {
    if duplicates.is_empty() {
        return String::new();
    }
    let list = duplicates
        .iter()
        .map(|d| format!("#{d}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("\nWarning: Paperless reports this document may be a duplicate of {list}.")
}

fn merged_tags(profile: Option<&ProfileConfig>, given: &[u64]) -> Vec<u64> {
    let mut tags: Vec<u64> = profile
        .map(|p| p.default_tags.iter().map(|t| u64::from(*t)).collect())
        .unwrap_or_default();
    for t in given {
        if !tags.contains(t) {
            tags.push(*t);
        }
    }
    tags
}

fn merge(target: &mut Value, extra: Value) {
    if let (Value::Object(t), Value::Object(e)) = (target, extra) {
        t.extend(e);
    }
}

/// `SUCCESS`: `uploaded` to `confirmed` (S5), then the session directory is removed (S7).
fn confirm_and_purge(mut guard: SessionGuard) -> CliResult<()> {
    guard.update(|m| m.mark_confirmed(now()))?;
    guard.purge()?;
    Ok(())
}

/// An upload that did not get a task ID: the session stays `merged` with the error noted.
fn fail_kept(guard: &mut SessionGuard, id: &SessionId, e: PaperlessError) -> CliError {
    let code = e.exit_code();
    if let Err(re) = guard.record_error(code, now()) {
        tracing::warn!("could not record the error: {re}");
    }
    CliError::from(e).with_details(json!({ "session_id": id.to_string(), "state": "merged" }))
}

/// An error after the upload was accepted (S6): a failed task returns the session to
/// `merged`; a timeout or a failed poll keeps it `uploaded` so `session check` can
/// finish the job.
fn fail_after_upload(
    guard: &mut SessionGuard,
    id: &SessionId,
    task_id: &str,
    e: PaperlessError,
) -> CliError {
    let code = e.exit_code();
    let task_ended = matches!(
        e,
        PaperlessError::TaskFailed(_) | PaperlessError::Duplicate { .. }
    );
    let result = if task_ended {
        guard.update(|m| m.mark_upload_failed(code, now()))
    } else {
        guard.record_error(code, now())
    };
    if let Err(re) = result {
        tracing::warn!("could not update the session: {re}");
    }
    let state = if task_ended { "merged" } else { "uploaded" };
    let mut details = json!({
        "session_id": id.to_string(),
        "state": state,
        "task_id": task_id,
    });
    if let (PaperlessError::Duplicate { of: Some(of) }, Some(map)) = (&e, details.as_object_mut()) {
        map.insert("duplicate_of".into(), json!(of));
    }
    CliError::from(e).with_details(details)
}

// ---- session check ----------------------------------------------------------------------

/// `session check`: polls the task of the single `uploaded` session once.
pub(crate) fn check(app: &App, opt: &SessionOpt) -> CliResult<()> {
    let id = app
        .store
        .select(Selection::Uploaded, opt.session.as_ref())?;
    let mut guard = app.store.open_locked(&id, now())?;
    let Some(upload) = guard.manifest().upload.clone() else {
        return Err(session_error(
            CliError::new(
                ExitCode::SessionState,
                "the session is not waiting for a Paperless task",
            ),
            &id,
        ));
    };
    let server = app.config.server(&upload.server).ok_or_else(|| {
        CliError::config(format!(
            "the session was uploaded to server {:?}, which is no longer configured",
            upload.server
        ))
    })?;
    let client = client_for(app, server, ClientOptions::default())?;
    let state = client
        .task_state(&upload.task_id)
        .map_err(|e| fail_after_upload(&mut guard, &id, &upload.task_id, e))?;
    match state {
        TaskState::Success { document_id } => {
            confirm_and_purge(guard)?;
            let duplicates = document_id
                .map(|d| client.duplicates_of(d))
                .unwrap_or_default();
            app.out.success(
                json!({
                    "session_id": id.to_string(),
                    "server": upload.server,
                    "task_id": upload.task_id,
                    "state": "confirmed",
                    "task_status": "SUCCESS",
                    "document_id": document_id,
                    "purged": true,
                    "possible_duplicate_of": duplicates,
                }),
                &format!(
                    "Paperless stored the document{}. The local session was removed.{}",
                    document_id
                        .map(|d| format!(" (document #{d})"))
                        .unwrap_or_default(),
                    duplicate_warning(&duplicates)
                ),
            );
            Ok(())
        }
        TaskState::Pending => {
            app.out.success(
                json!({
                    "session_id": id.to_string(),
                    "server": upload.server,
                    "task_id": upload.task_id,
                    "state": "uploaded",
                    "task_status": "PENDING",
                    "document_id": Value::Null,
                    "purged": false,
                }),
                "Paperless is still processing the document. Check again later.",
            );
            Ok(())
        }
        TaskState::Duplicate { of } => Err(fail_after_upload(
            &mut guard,
            &id,
            &upload.task_id,
            PaperlessError::Duplicate { of },
        )),
        TaskState::Failure { message } => Err(fail_after_upload(
            &mut guard,
            &id,
            &upload.task_id,
            PaperlessError::TaskFailed(wendeblatt_core::text::printable(&message, 200)),
        )),
    }
}
