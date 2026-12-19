//! The `wendeblatt` command line interface (spec section 9).
//!
//! Skeleton: the global flags and the v0.1 command tree are defined here; the
//! commands are implemented in v0.1 part B. Until then every command fails with
//! exit code 1 and a clear message, and the JSON error envelope of spec 9.2 is
//! already produced.

use clap::{Args, Parser, Subcommand};
use wendeblatt_core::ExitCode;

/// Guided two-pass duplex scanning for single-sided ADF scanners.
#[derive(Debug, Parser)]
#[command(name = "wendeblatt", version, about, propagate_version = true)]
struct Cli {
    /// Emit exactly one JSON object on stdout.
    #[arg(long, global = true)]
    json: bool,
    /// Send logs to stderr.
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Scan profiles.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Run or control a scan pass.
    #[command(subcommand)]
    Scan(ScanCommand),
    /// Inspect and manage sessions.
    #[command(subcommand)]
    Session(SessionCommand),
    /// Write the merged PDF of a session to a file.
    Export(ExportArgs),
    /// Print config, session store, log and cache paths.
    #[command(subcommand)]
    Config(ConfigCommand),
}

#[derive(Debug, Subcommand)]
enum ProfileCommand {
    /// List profiles.
    List,
    /// Show one profile.
    Show { slug: String },
}

#[derive(Debug, Args)]
struct SessionOpt {
    /// Session ID (default: the single active session).
    #[arg(long)]
    session: Option<String>,
}

#[derive(Debug, Subcommand)]
enum ScanCommand {
    /// Pass 1 (or the only pass for simplex).
    Start {
        /// Profile slug.
        #[arg(long)]
        profile: String,
        /// Scanner URL or ID.
        #[arg(long)]
        scanner: Option<String>,
        #[command(flatten)]
        session: SessionOpt,
        /// Return at once and run the pass in a detached worker.
        #[arg(long)]
        detach: bool,
        /// Discard a completed pass when restarting.
        #[arg(long)]
        force: bool,
    },
    /// Pass 2 (back sides).
    Pass2 {
        #[command(flatten)]
        session: SessionOpt,
        /// Return at once and run the pass in a detached worker.
        #[arg(long)]
        detach: bool,
        /// Discard a completed pass when restarting.
        #[arg(long)]
        force: bool,
    },
    /// Show the state of a session.
    Status(SessionOpt),
    /// Block until the running pass ends.
    Wait(SessionOpt),
    /// Cancel the running pass.
    Cancel(SessionOpt),
}

#[derive(Debug, Subcommand)]
enum SessionCommand {
    /// List sessions.
    List,
    /// Show one session.
    Show(SessionOpt),
    /// Store the alignment or a trailing-blank decision.
    Resolve {
        #[command(flatten)]
        session: SessionOpt,
        /// Confirm the default alignment.
        #[arg(long, group = "how")]
        accept_default: bool,
        /// Comma-separated sheet numbers without a back.
        #[arg(long, value_delimiter = ',', group = "how")]
        missing_back: Option<Vec<u32>>,
        /// Comma-separated sheet numbers without a front.
        #[arg(long, value_delimiter = ',', group = "how")]
        unpaired_back: Option<Vec<u32>>,
        /// The document has no back pass.
        #[arg(long, group = "how")]
        no_back: bool,
        /// Decision for a flagged trailing blank back.
        #[arg(long, value_parser = ["keep", "drop"])]
        trailing_blank: Option<String>,
    },
    /// Discard sessions.
    Purge {
        #[command(flatten)]
        session: SessionOpt,
        /// Purge every session.
        #[arg(long)]
        all: bool,
        /// Purge expired sessions.
        #[arg(long)]
        expired: bool,
    },
}

#[derive(Debug, Args)]
struct ExportArgs {
    #[command(flatten)]
    session: SessionOpt,
    /// Output file.
    #[arg(short, long)]
    output: std::path::PathBuf,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Print the paths.
    Path,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let code = ExitCode::Internal;
    let message = "this command is not implemented yet (v0.1 part B)";
    if cli.json {
        let out = serde_json::json!({
            "schema_version": 1,
            "ok": false,
            "error": { "code": code.code_str(), "exit_code": code.as_u8(), "message": message },
        });
        println!("{out}");
    } else {
        eprintln!("wendeblatt: {message}");
    }
    std::process::ExitCode::from(code.as_u8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn command_tree_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_the_v01_tree() {
        for args in [
            &["wendeblatt", "--json", "profile", "list"][..],
            &["wendeblatt", "scan", "start", "--profile", "p", "--detach"],
            &["wendeblatt", "scan", "pass2", "--session", "x", "--force"],
            &["wendeblatt", "session", "resolve", "--missing-back", "2,4"],
            &[
                "wendeblatt",
                "session",
                "resolve",
                "--no-back",
                "--trailing-blank",
                "drop",
            ],
            &["wendeblatt", "export", "-o", "out.pdf"],
            &["wendeblatt", "config", "path"],
        ] {
            Cli::try_parse_from(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
        assert!(
            Cli::try_parse_from([
                "wendeblatt",
                "session",
                "resolve",
                "--no-back",
                "--accept-default"
            ])
            .is_err()
        );
    }
}
