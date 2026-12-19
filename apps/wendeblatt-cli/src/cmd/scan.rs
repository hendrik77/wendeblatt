//! `scan start|pass2|status|wait|cancel` (spec 9.1, Appendix A.8).

use std::io::{BufRead, BufReader, IsTerminal};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wendeblatt_core::ExitCode;
use wendeblatt_core::session::{Manifest, PassNo, PassState, Selection, SessionId};

use crate::app::{App, now};
use crate::cli::{ScanCommand, SendFlags, SessionOpt};
use crate::cmd::send as send_cmd;
use crate::error::{CliError, CliResult};
use crate::pass::{self, Kind, PassArgs};
use crate::render::{session_human, session_json};

pub(crate) fn can_prompt() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn several_active(app: &App) -> bool {
    app.store
        .list()
        .is_ok_and(|all| all.iter().filter(|m| m.is_active()).count() > 1)
}

/// The session object and human summary of one manifest.
fn session_output(app: &App, manifest: &Manifest) -> (Value, String) {
    let view = manifest.view(app.ttl());
    let human = session_human(manifest, &view, several_active(app));
    (session_json(manifest, app.ttl()), human)
}

/// `--send` shorthand: checks, before anything is scanned, that the upload can work.
/// On `scan start` the profile must be simplex (a duplex document needs `scan pass2`).
fn preflight_send(
    app: &App,
    send: &SendFlags,
    start_profile: Option<&str>,
    session: Option<&SessionId>,
) -> CliResult<()> {
    if !send.send {
        return Ok(());
    }
    let mut slug = start_profile.map(str::to_string);
    if let Some(p) = start_profile.and_then(|p| app.config.profile(p))
        && p.mode == wendeblatt_core::config::Mode::Duplex
    {
        return Err(CliError::usage(
            "--send on `scan start` needs a simplex profile; for a duplex document use \
             `scan pass2 --send` after the second pass",
        ));
    }
    if slug.is_none() {
        // `scan pass2`: the profile of the session that will be used.
        let sid = app.store.select(Selection::Active, session).ok();
        slug = sid
            .and_then(|s| app.store.load(&s).ok())
            .map(|m| m.options.profile_slug);
    }
    send_cmd::preflight(app, send.server.as_deref(), slug.as_deref().unwrap_or(""))
}

/// Uploads the session a foreground pass just finished (`--send`), with the defaults of
/// `send` (no title, waits for the task).
fn send_after_pass(
    app: &App,
    send: &SendFlags,
    id: &SessionId,
) -> CliResult<Option<send_cmd::SendOutcome>> {
    if !send.send {
        return Ok(None);
    }
    let request = send_cmd::SendRequest {
        server: send.server.clone(),
        ..send_cmd::SendRequest::default()
    };
    send_cmd::send_session(app, id, &request).map(Some)
}

pub(crate) fn run(app: &App, command: ScanCommand) -> CliResult<()> {
    match command {
        ScanCommand::Start {
            profile,
            scanner,
            session,
            detach,
            force,
            send,
        } => {
            preflight_send(app, &send, Some(&profile), session.session.as_ref())?;
            let args = PassArgs {
                kind: Kind::Start { profile, scanner },
                session: session.session,
                force,
                detached: detach,
            };
            run_pass(app, &args, detach, &send)
        }
        ScanCommand::Pass2 {
            session,
            detach,
            force,
            send,
        } => {
            preflight_send(app, &send, None, session.session.as_ref())?;
            let args = PassArgs {
                kind: Kind::Pass2,
                session: session.session,
                force,
                detached: detach,
            };
            run_pass(app, &args, detach, &send)
        }
        ScanCommand::Status(opt) => status(app, &opt),
        ScanCommand::Wait(opt) => wait(app, &opt),
        ScanCommand::Cancel(opt) => cancel(app, &opt),
    }
}

fn run_pass(app: &App, args: &PassArgs, detach: bool, send: &SendFlags) -> CliResult<()> {
    let pass_no = args.pass_no();
    if detach {
        let (id, pass) = spawn_worker(app, args)?;
        let manifest = app.store.load(&id)?;
        let (session, human) = session_output(app, &manifest);
        app.out.success(
            json!({
                "session": session,
                "pass": pass.number(),
                "detached": true,
                "exit_reason": Value::Null,
            }),
            &format!(
                "Pass {} started in the background (session {id}).\nWait for it with: \
                 wendeblatt scan wait --session {id}\n\n{human}",
                pass.number()
            ),
        );
        return Ok(());
    }
    let done = pass::run(app, args, can_prompt(), &mut |_, _| {})?;
    let (session, human) = session_output(app, &done.manifest);
    let pages = done.manifest.pass(done.pass).map_or(0, |p| p.pages.len());
    let send_result = send_after_pass(app, send, &done.manifest.id)?;
    let mut fields = json!({
        "session": session,
        "pass": done.pass.number(),
        "detached": false,
        "exit_reason": "complete",
    });
    let mut text = format!(
        "Pass {} complete: {pages} page(s).\n{human}",
        pass_no.number()
    );
    if let Some(outcome) = send_result {
        if let Some(map) = fields.as_object_mut() {
            map.insert("send".into(), outcome.json);
        }
        text = format!(
            "Pass {} complete: {pages} page(s).\n{}",
            pass_no.number(),
            outcome.human
        );
    }
    app.out.success(fields, &text);
    Ok(())
}

// ---- detach -----------------------------------------------------------------

fn peek_manifest(app: &App, args: &PassArgs) -> CliResult<Option<Manifest>> {
    match (&args.kind, &args.session) {
        (Kind::Start { .. }, None) => Ok(None),
        (Kind::Start { .. }, Some(id)) => Ok(Some(app.store.load(id)?)),
        (Kind::Pass2, _) => {
            let sid = app.store.select(Selection::Active, args.session.as_ref())?;
            Ok(Some(app.store.load(&sid)?))
        }
    }
}

/// Re-executes this binary as the pass worker and waits for its handshake line.
fn spawn_worker(app: &App, args: &PassArgs) -> CliResult<(SessionId, PassNo)> {
    // The confirmation prompt belongs to the parent: the worker has no terminal.
    let force = match peek_manifest(app, args)? {
        Some(m) => pass::effective_force(&m, args.pass_no(), args.force, can_prompt()),
        None => args.force,
    };
    let exe = std::env::current_exe().map_err(|e| {
        CliError::new(
            ExitCode::Internal,
            format!("cannot find the executable: {e}"),
        )
    })?;
    let mut cmd = Command::new(exe);
    cmd.arg("--json").arg("__worker");
    match &args.kind {
        Kind::Start { profile, scanner } => {
            cmd.args(["start", "--profile", profile]);
            if let Some(s) = scanner {
                cmd.args(["--scanner", s]);
            }
        }
        Kind::Pass2 => {
            cmd.arg("pass2");
        }
    }
    if let Some(id) = &args.session {
        cmd.args(["--session", &id.to_string()]);
    }
    if force {
        cmd.arg("--force");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Own process group: Ctrl-C in the shell must not kill the worker.
        .process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| CliError::new(ExitCode::Internal, format!("cannot start the worker: {e}")))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CliError::new(ExitCode::Internal, "no worker output"))?;
    let mut line = String::new();
    let read = BufReader::new(stdout).read_line(&mut line);
    if read.map_or(true, |n| n == 0) {
        let status = child.wait().ok().and_then(|s| s.code());
        let code = status
            .and_then(|c| u8::try_from(c).ok())
            .and_then(ExitCode::from_u8)
            .unwrap_or(ExitCode::Internal);
        return Err(CliError::new(
            code,
            "the worker exited before the pass started",
        ));
    }
    let value: Value = serde_json::from_str(line.trim())
        .map_err(|_| CliError::new(ExitCode::Internal, "unreadable worker handshake"))?;
    if value["ready"] == true {
        let id = value["session_id"]
            .as_str()
            .and_then(|s| SessionId::parse(s).ok())
            .ok_or_else(|| CliError::new(ExitCode::Internal, "worker reported no session"))?;
        let pass = if value["pass"] == 2 {
            PassNo::Two
        } else {
            PassNo::One
        };
        // The worker keeps running; do not wait for it.
        return Ok((id, pass));
    }
    // A failure before the pass started: re-emit the worker's error.
    let error = &value["error"];
    let code = error["exit_code"]
        .as_u64()
        .and_then(|c| u8::try_from(c).ok())
        .and_then(ExitCode::from_u8)
        .unwrap_or(ExitCode::Internal);
    let mut err = CliError::new(code, error["message"].as_str().unwrap_or("the pass failed"));
    if !error["details"].is_null() {
        err.details = Some(error["details"].clone());
    }
    let _ = child.wait();
    Err(err)
}

// ---- status, wait, cancel -----------------------------------------------------

fn select_active(app: &App, opt: &SessionOpt) -> CliResult<SessionId> {
    Ok(app.store.select(Selection::Active, opt.session.as_ref())?)
}

fn status(app: &App, opt: &SessionOpt) -> CliResult<()> {
    let id = select_active(app, opt)?;
    let manifest = app.store.load_checked(&id, now())?;
    let (session, human) = session_output(app, &manifest);
    app.out.success(json!({ "session": session }), &human);
    Ok(())
}

/// How a finished (not running) session's last pass ended, as an error if it
/// failed. A worker records the code of its failure in `last_error`.
fn failure_of(manifest: &Manifest) -> Option<CliError> {
    let last_pass_interrupted = [Some(&manifest.passes.pass1), manifest.passes.pass2.as_ref()]
        .into_iter()
        .flatten()
        .any(|p| p.state == PassState::Interrupted);
    let code = match &manifest.last_error {
        Some(le) => ExitCode::from_u8(le.exit_code).unwrap_or(ExitCode::Internal),
        None if last_pass_interrupted => ExitCode::Cancelled,
        None => return None,
    };
    Some(
        CliError::new(code, "the last pass did not complete").with_details(json!({
            "session_id": manifest.id.to_string(),
        })),
    )
}

fn wait(app: &App, opt: &SessionOpt) -> CliResult<()> {
    let id = select_active(app, opt)?;
    loop {
        let manifest = app.store.load_checked(&id, now())?;
        if manifest.has_running_pass() {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        if let Some(err) = failure_of(&manifest) {
            return Err(err);
        }
        let (session, human) = session_output(app, &manifest);
        app.out.success(json!({ "session": session }), &human);
        return Ok(());
    }
}

/// How long `scan cancel` waits for the worker to stop: a blocked `NextDocument` may
/// take up to the page timeout (90 s plus margin) on a device that ignores `DELETE`.
const CANCEL_WAIT: Duration = Duration::from_secs(100);

fn cancel(app: &App, opt: &SessionOpt) -> CliResult<()> {
    let id = select_active(app, opt)?;
    // `load_checked` also recovers a stale `running` pass (no worker holds the lock).
    let manifest = app.store.load_checked(&id, now())?;
    if !manifest.has_running_pass() {
        let (session, human) = session_output(app, &manifest);
        app.out.success(
            json!({ "session": session, "cancelled": false }),
            &format!("Nothing is running.\n{human}"),
        );
        return Ok(());
    }
    // No signal and no PID: a request file in the session directory that the worker
    // watches (ADR 0004 item 13, CRV-03).
    app.store.request_cancel(&id)?;
    // The worker cancels the job, marks the pass interrupted and exits.
    let deadline = Instant::now() + CANCEL_WAIT;
    loop {
        let manifest = app.store.load_checked(&id, now())?;
        if !manifest.has_running_pass() {
            let (session, human) = session_output(app, &manifest);
            app.out.success(
                json!({ "session": session, "cancelled": true }),
                &format!("Cancelled. The pages received so far are kept.\n{human}"),
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(CliError::new(
                ExitCode::SessionBusy,
                "the worker did not stop in time",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
