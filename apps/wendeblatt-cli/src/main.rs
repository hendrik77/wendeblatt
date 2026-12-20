//! The `wendeblatt` command line interface (spec section 9, ADR 0009).
//!
//! Commands: `profile`, `scan` (with `--send`), `session` (incl. `check`), `export`,
//! `send`, `server`, `scanner`, `doctor` and `config path`.
//!
//! Output: with `--json` exactly one JSON object on stdout (`schema_version`,
//! `ok`, command fields; failures carry `error`), otherwise human text. Logs go to
//! a rotated file in the log directory and, with `-v`/`-vv`/`-vvv`, to stderr; they never contain secrets,
//! document content or titles.

// Human text is assembled with `push_str(&format!(..))` for readability; the
// allocation does not matter for a CLI.
#![allow(clippy::format_push_string)]

mod app;
mod cli;
mod cmd;
mod error;
#[cfg(target_os = "macos")]
mod keychain;
mod logging;
mod output;
mod pass;
mod paths;
mod render;
mod secrets;
mod signals;
mod target;

use std::ffi::OsString;

use clap::Parser;
use clap::error::ErrorKind;
use wendeblatt_core::ExitCode;

use crate::app::App;
use crate::cli::{Cli, Command, ConfigCommand};
use crate::error::{CliError, CliResult};
use crate::output::Out;

fn dispatch(cli: Cli, out: Out) -> CliResult<()> {
    match cli.command {
        Command::Config(ConfigCommand::Path) => {
            let paths = paths::from_env()?;
            cmd::config_cmd::path(out, &paths);
            Ok(())
        }
        Command::Scanner(c) => cmd::scanner::run(&App::open(out)?, c),
        Command::Send(a) => cmd::send::run(&App::open(out)?, &a),
        Command::Server(c) => cmd::server::run(&App::open(out)?, c),
        Command::Doctor => cmd::doctor::run(out),
        Command::Profile(c) => cmd::profile::run(&App::open(out)?, c),
        Command::Scan(c) => cmd::scan::run(&App::open(out)?, c),
        Command::Session(c) => cmd::session::run(&App::open(out)?, c),
        Command::Export(a) => cmd::export::run(&App::open(out)?, &a),
        Command::Worker(w) => cmd::worker::run(&App::open(out)?, w),
    }
}

/// Whether the command line is for a command that handles a token (`server set-token`,
/// `server add`): its usage errors must not quote argument values.
fn carries_token(args: &[OsString]) -> bool {
    let words: Vec<&str> = args
        .iter()
        .skip(1)
        .filter_map(|a| a.to_str())
        .filter(|a| !a.starts_with('-'))
        .collect();
    words
        .windows(2)
        .any(|w| w[0] == "server" && matches!(w[1], "set-token" | "add"))
}

fn exit(code: ExitCode) -> std::process::ExitCode {
    std::process::ExitCode::from(code.as_u8())
}

fn main() -> std::process::ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let json_requested = args.iter().any(|a| a == "--json");
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(e) => {
            let informational =
                matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion);
            // A missing argument quotes no value; every other kind may.
            let echoes_values = e.kind() != ErrorKind::MissingRequiredArgument;
            if !informational && echoes_values && carries_token(&args) {
                // clap would echo the offending value, which may be the token itself.
                let err = CliError::usage(
                    "invalid arguments; the offending value is not shown because it could be \
                     a token. The token is never an argument: use the hidden prompt or \
                     --token-stdin (see `wendeblatt server set-token --help`)",
                );
                Out {
                    json: json_requested,
                }
                .failure(&err);
                return exit(ExitCode::Usage);
            }
            if json_requested && !informational {
                let message = e.to_string();
                let first = message
                    .lines()
                    .next()
                    .unwrap_or("invalid arguments")
                    .trim_start_matches("error: ")
                    .to_string();
                let err = CliError::usage(first);
                Out { json: true }.failure(&err);
                return exit(ExitCode::Usage);
            }
            e.exit();
        }
    };
    let log_dir = paths::from_env().ok().map(|p| p.logs);
    logging::init(cli.verbose, log_dir.as_deref());
    let out = Out { json: cli.json };
    let name = cli.command.name();
    tracing::info!(command = name, "started");
    match dispatch(cli, out) {
        Ok(()) => {
            tracing::info!(command = name, "finished");
            exit(ExitCode::Ok)
        }
        Err(err) => {
            // The code only: the message can quote paths or device text.
            tracing::warn!(
                command = name,
                exit = err.code.as_u8(),
                code = err.code.code_str(),
                "failed"
            );
            out.failure(&err);
            exit(err.code)
        }
    }
}
