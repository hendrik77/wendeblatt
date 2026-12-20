//! The pass worker: one scan pass from lock to final manifest state (spec 6.2,
//! Appendix A.3 and A.4, ADR 0004).
//!
//! Sequence: session lock (an existing session) or scanner lock first, then the
//! other one, `begin_pass`, job creation, one `add_page` per page, then
//! `finish_pass` on a clean end. On a failure before the first page a restart is
//! rolled back (the old pages come back, CRV-01); otherwise the pass becomes
//! `interrupted` or `pending`. Signals cancel the scanner job and end the pass
//! with exit 15 and the pages kept.

use serde_json::json;
use wendeblatt_core::ExitCode;
use wendeblatt_core::config::{ColorMode, ProfileConfig};
use wendeblatt_core::session::{
    Manifest, PassNo, PassState, ScannerLock, Selection, SessionGuard, SessionId,
};
use wendeblatt_scanner::escl::EsclOptions;
use wendeblatt_scanner::{ScanParams, ScannerBackend, Step};

use crate::app::{App, now};
use crate::error::{CliError, CliResult};
use crate::signals::Interrupt;
use crate::target::{self, ScannerTarget};

/// What to run.
#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// Pass 1 of a profile (new session, or restart of `session`).
    Start {
        profile: String,
        scanner: Option<String>,
    },
    /// Pass 2 of the selected session.
    Pass2,
}

#[derive(Debug, Clone)]
pub(crate) struct PassArgs {
    pub kind: Kind,
    pub session: Option<SessionId>,
    pub force: bool,
    /// Run as the detached worker: after the handshake the caller can no longer
    /// be told about a failure directly, so the session is kept (CRV-04).
    pub detached: bool,
}

/// The result of a clean pass.
pub(crate) struct PassDone {
    pub manifest: Manifest,
    pub pass: PassNo,
}

impl PassArgs {
    pub(crate) fn pass_no(&self) -> PassNo {
        match self.kind {
            Kind::Start { .. } => PassNo::One,
            Kind::Pass2 => PassNo::Two,
        }
    }
}

/// Brings the manifest into the right state after a failure and builds the
/// error to report. Consumes the guard (it may purge a session created for
/// this very pass that holds no pages).
///
/// * A pass that failed before its first page is rolled back: the session is
///   exactly as it was before the start, old pages included (P6, CRV-01).
/// * Otherwise the pass becomes `interrupted` (P5).
/// * A brand-new foreground session without a page is removed. A detached worker
///   keeps it (state and `last_error` stay readable for `scan wait`, CRV-04), and
///   so does a cancel.
fn fail(
    mut guard: SessionGuard,
    pass: PassNo,
    created: bool,
    keep_empty: bool,
    mut err: CliError,
    pages: usize,
) -> CliError {
    let id = guard.manifest().id.to_string();
    // One manifest write: the new state and `last_error` together, so that a
    // concurrent `scan wait` never sees one without the other.
    if let Err(e) = guard.fail_pass(pass, err.code, now()) {
        tracing::warn!("could not record the failure: {e}");
    }
    if created && pages == 0 && !keep_empty && err.code != ExitCode::Cancelled {
        // A brand-new session without a single page is useless: do not leave an
        // active session behind that would make `--session` mandatory later. A
        // cancel is the exception: the user asked for the session to stay intact.
        match guard.purge() {
            Ok(()) => return err,
            Err(e) => tracing::warn!("could not remove the empty session: {e}"),
        }
    }
    err.details = Some(json!({ "session_id": id, "pass": pass.number(), "pages": pages }));
    err
}

fn scan_params(manifest: &Manifest) -> ScanParams {
    let o = &manifest.options;
    ScanParams {
        resolution_dpi: o.resolution_dpi,
        color: o.color_mode == ColorMode::Color,
        region: None,
    }
}

/// Asks on a terminal whether a completed pass may be discarded (A.3).
fn confirm_restart(pass: PassNo, pages: usize) -> bool {
    use std::io::{BufRead, Write};
    let mut err = std::io::stderr().lock();
    let _ = write!(
        err,
        "Pass {} is complete ({pages} page(s)). Restarting discards them. Continue? [y/N] ",
        pass.number()
    );
    let _ = err.flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Whether a completed pass needs a confirmation: applies `force` and, on a
/// terminal, the prompt (A.5). Without a terminal the core refuses with exit 53.
pub(crate) fn effective_force(
    manifest: &Manifest,
    pass: PassNo,
    force: bool,
    can_prompt: bool,
) -> bool {
    if force || !can_prompt {
        return force;
    }
    match manifest.pass(pass) {
        Some(p) if p.state == PassState::Complete => confirm_restart(pass, p.pages.len()),
        _ => false,
    }
}

/// Takes the locks and returns the locked session, whether this run created it, and
/// the scanner lock. An existing session is locked first: a start or restart on a
/// running pass is exit 52 (A.5, P7), not 13. A new session takes the scanner lock
/// first (exit 13), then creates itself.
fn acquire(
    app: &App,
    args: &PassArgs,
    target: &ScannerTarget,
    profile: Option<&ProfileConfig>,
) -> CliResult<(SessionGuard, bool, ScannerLock)> {
    let existing = match (&args.kind, &args.session) {
        (Kind::Start { .. }, None) => None,
        (Kind::Start { .. }, Some(id)) => Some(id.clone()),
        (Kind::Pass2, _) => Some(app.store.select(Selection::Active, args.session.as_ref())?),
    };
    if let Some(sid) = existing {
        let guard = app.store.open_locked(&sid, now())?;
        let lock = app.store.lock_scanner(&target.key)?;
        return Ok((guard, false, lock));
    }
    let lock = app.store.lock_scanner(&target.key)?;
    let options = profile
        .ok_or_else(|| CliError::new(ExitCode::Internal, "profile missing"))?
        .session_options(Some(target.key.clone()));
    Ok((app.store.create_session(options, now())?, true, lock))
}

/// Runs one pass. `on_ready` is called once the scanner accepted the job and the
/// pass is `running` (the detached parent waits for it).
pub(crate) fn run(
    app: &App,
    args: &PassArgs,
    can_prompt: bool,
    on_ready: &mut dyn FnMut(&SessionId, PassNo),
) -> CliResult<PassDone> {
    let interrupt = Interrupt::install().map_err(|e| {
        CliError::new(
            ExitCode::Internal,
            format!("cannot install signal handlers: {e}"),
        )
    })?;
    let pass = args.pass_no();

    // 1. Everything that can fail without side effects comes first.
    let (target, profile): (ScannerTarget, _) = match &args.kind {
        Kind::Start { profile, scanner } => {
            let p = app.config.profile(profile).ok_or_else(|| {
                CliError::config(format!(
                    "unknown profile {profile:?}; see: wendeblatt profile list"
                ))
            })?;
            let reference = scanner.as_deref().or(p.scanner.as_deref());
            (
                target::resolve(&app.config, reference, app.discovery.as_ref())?,
                Some(p),
            )
        }
        Kind::Pass2 => {
            let sid = app.store.select(Selection::Active, args.session.as_ref())?;
            let manifest = app.store.load(&sid)?;
            (
                target::from_key(
                    &app.config,
                    manifest.options.scanner.as_deref(),
                    app.discovery.as_ref(),
                )?,
                None,
            )
        }
    };
    let scanner = target.connect(EsclOptions::default())?;

    // 2. Locks.
    let (mut guard, created, _scanner_lock) = acquire(app, args, &target, profile)?;
    let id = guard.manifest().id.clone();
    if guard.manifest().options.color_mode == ColorMode::Bw {
        eprintln!(
            "note: black-and-white is scanned as 8-bit greyscale in v0.1 \
             (client-side thresholding arrives in v0.2)"
        );
    }

    // A leftover cancel request must not cancel this pass; from here on a request
    // made by `scan cancel` does (CRV-03).
    guard.clear_cancel_request();
    let cancel_file = guard.cancel_request_path();

    // 3. begin_pass (P1 to P3).
    let force = effective_force(guard.manifest(), pass, args.force, can_prompt);
    if let Err(e) = guard.begin_pass(pass, force, now()) {
        let err = CliError::from(e);
        if created {
            let _ = guard.purge();
        }
        return Err(err);
    }
    tracing::info!(session = %id, pass = pass.number(), "pass started");

    // 4. Create the job (capabilities are validated here).
    let params = scan_params(guard.manifest());
    let mut job = match scanner.start_pass(&params, &app.config.limits) {
        Ok(job) => job,
        Err(e) => return Err(fail(guard, pass, created, false, e.into(), 0)),
    };
    interrupt.arm(&job.cancel_handle());
    if let Err(e) = interrupt.watch_cancel_file(cancel_file) {
        tracing::warn!("cannot watch for cancel requests: {e}");
    }
    on_ready(&id, pass);
    // From here on a detached caller has been told "ready".
    let keep_empty = args.detached;

    // 5. The page loop.
    let mut pages = 0usize;
    loop {
        match job.next() {
            Ok(Step::Page(bytes)) => match guard.add_page(pass, &bytes, now()) {
                Ok(_) => {
                    pages += 1;
                    tracing::info!(session = %id, page = pages, "page stored");
                }
                Err(e) => {
                    drop(job); // releases the eSCL job (DELETE) before the bookkeeping
                    return Err(fail(guard, pass, created, keep_empty, e.into(), pages));
                }
            },
            Ok(Step::End(_)) => {
                if let Err(e) = guard.finish_pass(pass, now()) {
                    return Err(fail(guard, pass, created, keep_empty, e.into(), pages));
                }
                break;
            }
            Err(e) => {
                tracing::info!(session = %id, "pass failed: {e}");
                drop(job); // releases the eSCL job unless a cancel already did
                return Err(fail(guard, pass, created, keep_empty, e.into(), pages));
            }
        }
    }
    Ok(PassDone {
        manifest: guard.manifest().clone(),
        pass,
    })
}
