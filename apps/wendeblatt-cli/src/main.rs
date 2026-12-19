//! The `wendeblatt` command line interface (spec section 9, ADR 0009).
//!
//! Commands: `profile`, `scan` (with `--send`), `session` (incl. `check`), `export`,
//! `send`, `server`, `doctor` and `config path`. `scanner discover|info` is part of the
//! grammar and answers "not available yet" (exit 1) until v0.2 part B.
//!
//! Output: with `--json` exactly one JSON object on stdout (`schema_version`,
//! `ok`, command fields; failures carry `error`), otherwise human text. Logs go to
//! stderr through `tracing` (`-v`, `-vv`, `-vvv`) and never contain secrets,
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

fn init_tracing(verbose: u8) {
    let level = match verbose {
        0 => return,
        1 => tracing::Level::INFO,
        2 => tracing::Level::DEBUG,
        _ => tracing::Level::TRACE,
    };
    // Logging is best effort: a second initialisation (tests) is ignored.
    let _ = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}

fn dispatch(cli: Cli, out: Out) -> CliResult<()> {
    match cli.command {
        Command::Config(ConfigCommand::Path) => {
            let paths = paths::from_env()?;
            cmd::config_cmd::path(out, &paths);
            Ok(())
        }
        Command::Scanner(_) => Err(CliError::not_available("`scanner`")),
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

fn exit(code: ExitCode) -> std::process::ExitCode {
    std::process::ExitCode::from(code.as_u8())
}

fn main() -> std::process::ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let json_requested = args.iter().any(|a| a == "--json");
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(e) => {
            if json_requested
                && !matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion)
            {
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
    init_tracing(cli.verbose);
    let out = Out { json: cli.json };
    match dispatch(cli, out) {
        Ok(()) => exit(ExitCode::Ok),
        Err(err) => {
            out.failure(&err);
            exit(err.code)
        }
    }
}
