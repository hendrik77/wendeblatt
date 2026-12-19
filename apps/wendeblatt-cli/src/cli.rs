//! The command tree (spec 9.1). Commands deferred to v0.2 are parsed so the
//! grammar is stable, and answer with a clear "not available in v0.1" error.

use clap::{Args, Parser, Subcommand};
use wendeblatt_core::session::SessionId;

/// Guided two-pass duplex scanning for single-sided ADF scanners.
#[derive(Debug, Parser)]
#[command(name = "wendeblatt", version, about, propagate_version = true)]
pub(crate) struct Cli {
    /// Emit exactly one JSON object on stdout.
    #[arg(long, global = true)]
    pub json: bool,
    /// Send logs to stderr (-v info, -vv debug, -vvv trace).
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Find and inspect scanners (v0.2).
    #[command(subcommand)]
    Scanner(ScannerCommand),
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
    /// Upload the PDF to Paperless-ngx (v0.2).
    Send(SendArgs),
    /// Manage Paperless-ngx servers (v0.2).
    #[command(subcommand)]
    Server(ServerCommand),
    /// Check the setup (v0.2).
    Doctor,
    /// Print config, session store, log and cache paths.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Internal: the detached pass worker.
    #[command(name = "__worker", hide = true, subcommand)]
    Worker(WorkerCommand),
}

#[derive(Debug, Subcommand)]
pub(crate) enum ScannerCommand {
    /// List eSCL scanners found via mDNS (v0.2).
    Discover,
    /// Show the capabilities of a scanner (v0.2).
    Info {
        /// Scanner URL or ID.
        target: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ProfileCommand {
    /// List profiles.
    List,
    /// Show one profile.
    Show {
        /// Profile slug.
        slug: String,
    },
}

fn parse_session_id(s: &str) -> Result<SessionId, String> {
    SessionId::parse(s).map_err(|e| e.to_string())
}

#[derive(Debug, Args, Clone, Default)]
pub(crate) struct SessionOpt {
    /// Session ID (default: the single active session).
    #[arg(long, value_parser = parse_session_id)]
    pub session: Option<SessionId>,
}

/// Flags that exist in the grammar but belong to v0.2.
#[derive(Debug, Args, Clone, Default)]
pub(crate) struct SendFlags {
    /// Upload the PDF to Paperless-ngx after the pass (v0.2).
    #[arg(long)]
    pub send: bool,
    /// Server for `--send` (v0.2).
    #[arg(long, requires = "send")]
    pub server: Option<String>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum ScanCommand {
    /// Pass 1 (or the only pass for simplex).
    Start {
        /// Profile slug.
        #[arg(long)]
        profile: String,
        /// Scanner URL, `uuid:<uuid>` or the name of a `[[scanners]]` entry.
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
        #[command(flatten)]
        send: SendFlags,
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
        #[command(flatten)]
        send: SendFlags,
    },
    /// Show the state of a session.
    Status(SessionOpt),
    /// Block until the running pass ends.
    Wait(SessionOpt),
    /// Cancel the running pass.
    Cancel(SessionOpt),
}

#[derive(Debug, Subcommand)]
pub(crate) enum WorkerCommand {
    /// Pass 1.
    Start {
        #[arg(long)]
        profile: String,
        #[arg(long)]
        scanner: Option<String>,
        #[command(flatten)]
        session: SessionOpt,
        #[arg(long)]
        force: bool,
    },
    /// Pass 2.
    Pass2 {
        #[command(flatten)]
        session: SessionOpt,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SessionCommand {
    /// List sessions.
    List,
    /// Show one session.
    Show(SessionOpt),
    /// Check the Paperless task of an uploaded session (v0.2).
    Check(SessionOpt),
    /// Store the alignment or a trailing-blank decision.
    Resolve {
        #[command(flatten)]
        session: SessionOpt,
        /// Confirm the default alignment (the last sheets lack a back).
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
        /// The session to discard.
        #[arg(long, value_parser = parse_session_id, group = "which")]
        session: Option<SessionId>,
        /// Purge every session.
        #[arg(long, group = "which")]
        all: bool,
        /// Purge expired sessions.
        #[arg(long, group = "which")]
        expired: bool,
    },
}

#[derive(Debug, Args)]
pub(crate) struct ExportArgs {
    #[command(flatten)]
    pub session: SessionOpt,
    /// Output file. It is created with mode 0600 (the document is confidential).
    #[arg(short, long)]
    pub output: std::path::PathBuf,
    /// Replace the output file if it exists.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub(crate) struct SendArgs {
    #[command(flatten)]
    pub session: SessionOpt,
    /// Paperless server name.
    #[arg(long)]
    pub server: Option<String>,
    /// Document title.
    #[arg(long)]
    pub title: Option<String>,
    /// Creation date.
    #[arg(long)]
    pub created: Option<String>,
    /// Correspondent ID or name.
    #[arg(long)]
    pub correspondent: Option<String>,
    /// Document type ID or name.
    #[arg(long)]
    pub document_type: Option<String>,
    /// Tag ID or name (repeatable).
    #[arg(long)]
    pub tag: Vec<String>,
    /// Do not wait for the Paperless task.
    #[arg(long)]
    pub no_wait: bool,
}

#[derive(Debug, Subcommand)]
pub(crate) enum ServerCommand {
    /// Add a server (v0.2).
    Add {
        /// Server name.
        name: String,
        /// Base URL.
        #[arg(long)]
        url: String,
        /// PEM file trusted for this server only.
        #[arg(long)]
        ca_file: Option<std::path::PathBuf>,
    },
    /// List servers (v0.2).
    List,
    /// Store a token (v0.2).
    SetToken {
        /// Server name.
        name: String,
        /// Read the token from stdin.
        #[arg(long)]
        token_stdin: bool,
    },
    /// Test a server (v0.2).
    Test {
        /// Server name.
        name: String,
    },
    /// Remove a server (v0.2).
    Remove {
        /// Server name.
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ConfigCommand {
    /// Print the paths.
    Path,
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
    fn parses_the_full_tree() {
        for args in [
            &["wendeblatt", "--json", "profile", "list"][..],
            &["wendeblatt", "profile", "show", "invoice-300"],
            &["wendeblatt", "scan", "start", "--profile", "p", "--detach"],
            &[
                "wendeblatt",
                "scan",
                "start",
                "--profile",
                "p",
                "--send",
                "--server",
                "home",
            ],
            &[
                "wendeblatt",
                "scan",
                "pass2",
                "--session",
                "01jf5k8x3c9m2q7r4t6v8w0yzb",
                "--force",
            ],
            &["wendeblatt", "scan", "status"],
            &["wendeblatt", "scan", "wait"],
            &["wendeblatt", "scan", "cancel"],
            &["wendeblatt", "session", "list"],
            &["wendeblatt", "session", "show"],
            &["wendeblatt", "session", "check"],
            &["wendeblatt", "session", "resolve", "--missing-back", "2,4"],
            &["wendeblatt", "session", "resolve", "--accept-default"],
            &[
                "wendeblatt",
                "session",
                "resolve",
                "--no-back",
                "--trailing-blank",
                "drop",
            ],
            &["wendeblatt", "session", "purge", "--all"],
            &["wendeblatt", "session", "purge", "--expired"],
            &["wendeblatt", "export", "-o", "out.pdf"],
            &[
                "wendeblatt",
                "send",
                "--tag",
                "a",
                "--tag",
                "b",
                "--no-wait",
            ],
            &["wendeblatt", "server", "add", "home", "--url", "https://x"],
            &["wendeblatt", "server", "list"],
            &["wendeblatt", "scanner", "discover"],
            &["wendeblatt", "scanner", "info", "http://x/eSCL"],
            &["wendeblatt", "doctor"],
            &["wendeblatt", "config", "path"],
            &["wendeblatt", "-vv", "config", "path"],
        ] {
            Cli::try_parse_from(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
    }

    #[test]
    fn rejects_conflicting_and_malformed_arguments() {
        for args in [
            &[
                "wendeblatt",
                "session",
                "resolve",
                "--no-back",
                "--accept-default",
            ][..],
            &["wendeblatt", "session", "purge", "--all", "--expired"],
            &["wendeblatt", "scan", "pass2", "--session", "NOT-AN-ID"],
            &["wendeblatt", "scan", "start"],
            &[
                "wendeblatt",
                "session",
                "resolve",
                "--trailing-blank",
                "maybe",
            ],
            &["wendeblatt", "export"],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
    }
}
