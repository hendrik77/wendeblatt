//! The hidden `__worker` subcommand: a detached pass (spec 6.2).
//!
//! The parent waits for one JSON line on stdout: `{"ready":true,...}` once the
//! scanner accepted the job, or the usual error envelope if the pass could not
//! start. After the handshake the worker is silent; the result is in the
//! manifest (`scan status`, `scan wait`).

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use crate::app::App;
use crate::cli::WorkerCommand;
use crate::output::error_object;
use crate::pass::{self, Kind, PassArgs};

pub(crate) fn run(app: &App, command: WorkerCommand) -> ! {
    let args = match command {
        WorkerCommand::Start {
            profile,
            scanner,
            session,
            force,
        } => PassArgs {
            kind: Kind::Start { profile, scanner },
            session: session.session,
            force,
            detached: true,
        },
        WorkerCommand::Pass2 { session, force } => PassArgs {
            kind: Kind::Pass2,
            session: session.session,
            force,
            detached: true,
        },
    };
    let ready = AtomicBool::new(false);
    let result = pass::run(app, &args, false, &mut |id, pass| {
        let line = json!({ "ready": true, "session_id": id.to_string(), "pass": pass.number() });
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        ready.store(true, Ordering::SeqCst);
    });
    match result {
        Ok(_) => std::process::exit(0),
        Err(err) => {
            if !ready.load(Ordering::SeqCst) {
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "{}", error_object(&err));
                let _ = out.flush();
            }
            // The parent re-emits the envelope; the exit status carries the code.
            std::process::exit(i32::from(err.code.as_u8()));
        }
    }
}
