//! The command tree (spec 9.1).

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
    /// Find, inspect and pin scanners.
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
    /// Upload the PDF to Paperless-ngx.
    Send(SendArgs),
    /// Manage Paperless-ngx servers.
    #[command(subcommand)]
    Server(ServerCommand),
    /// Check the setup: config, secret store, scanner and server reachability.
    Doctor,
    /// Print config, session store, log and cache paths.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Internal: the detached pass worker.
    #[command(name = "__worker", hide = true, subcommand)]
    Worker(WorkerCommand),
}

impl Command {
    /// A short name for the log file: the command (and subcommand) only, never arguments.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Command::Scanner(c) => match c {
                ScannerCommand::Discover { .. } => "scanner discover",
                ScannerCommand::Info { .. } => "scanner info",
                ScannerCommand::Add { .. } => "scanner add",
                ScannerCommand::Trust { .. } => "scanner trust",
            },
            Command::Profile(_) => "profile",
            Command::Scan(c) => match c {
                ScanCommand::Start { .. } => "scan start",
                ScanCommand::Pass2 { .. } => "scan pass2",
                ScanCommand::Status(_) => "scan status",
                ScanCommand::Wait(_) => "scan wait",
                ScanCommand::Cancel(_) => "scan cancel",
            },
            Command::Session(_) => "session",
            Command::Export(_) => "export",
            Command::Send(_) => "send",
            Command::Server(_) => "server",
            Command::Doctor => "doctor",
            Command::Config(_) => "config",
            Command::Worker(WorkerCommand::Start { .. }) => "worker start",
            Command::Worker(WorkerCommand::Pass2 { .. }) => "worker pass2",
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum ScannerCommand {
    /// List eSCL scanners found via mDNS.
    Discover {
        /// How long to browse, in seconds.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=30))]
        timeout: u64,
    },
    /// Show the capabilities of a scanner.
    Info {
        /// Scanner URL, `uuid:<uuid>` or the name of a `[[scanners]]` entry.
        target: String,
        /// Save the sanitised ScannerCapabilities and ScannerStatus documents (serial
        /// numbers, UUIDs, URIs and addresses removed) as XML files in this directory,
        /// for bug reports and test fixtures.
        #[arg(long, value_name = "DIR")]
        raw: Option<std::path::PathBuf>,
    },
    /// Add a scanner to the config; an https:// scanner is pinned (trust on first use).
    Add {
        /// Scanner name (`[a-z0-9][a-z0-9-]{0,31}`), used by profiles and `--scanner`.
        name: String,
        /// eSCL base URL, for example http://192.0.2.10/eSCL.
        #[arg(long, required_unless_present = "uuid")]
        url: Option<String>,
        /// Device UUID: with --url it is stored as the pin; without --url the scanner
        /// is found by mDNS and its URL is taken from there.
        #[arg(long)]
        uuid: Option<String>,
        /// With --uuid only: use the http:// endpoint even if https:// is offered.
        #[arg(long, requires = "uuid", conflicts_with = "url")]
        prefer_http: bool,
        /// Non-interactive confirmation of an https:// certificate: its SHA-256
        /// fingerprint as shown by an earlier run.
        #[arg(long, value_name = "SHA256")]
        accept_fingerprint: Option<String>,
    },
    /// Pin or re-pin the certificate of an https:// scanner (after confirmation).
    Trust {
        /// Name of a `[[scanners]]` entry.
        name: String,
        /// Non-interactive confirmation: the SHA-256 fingerprint of the certificate the
        /// scanner presents.
        #[arg(long, value_name = "SHA256")]
        accept_fingerprint: Option<String>,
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

/// `--send` and its server (shorthand for the pass followed by `send`).
#[derive(Debug, Args, Clone, Default)]
pub(crate) struct SendFlags {
    /// Upload the PDF to Paperless-ngx after the pass (simplex on `scan start`, or
    /// `scan pass2`); waits for the Paperless task.
    #[arg(long)]
    pub send: bool,
    /// Server for `--send`.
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
        #[arg(long, conflicts_with = "send")]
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
        #[arg(long, conflicts_with = "send")]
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
    /// Check the Paperless task of an uploaded session; a finished one is purged.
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
    /// How long to wait for the Paperless task, in seconds (default 120).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=3600), conflicts_with = "no_wait")]
    pub wait_timeout: Option<u64>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum ServerCommand {
    /// Add a server and store its token.
    Add {
        /// Server name (`[a-z0-9][a-z0-9-]{0,31}`).
        name: String,
        /// Base URL; a pasted web-UI URL such as https://host:3006/dashboard is reduced
        /// to its base.
        #[arg(long)]
        url: String,
        /// PEM file trusted for this server only.
        #[arg(long)]
        ca_file: Option<std::path::PathBuf>,
        /// Read the token from stdin (first line) instead of the no-echo prompt.
        #[arg(long)]
        token_stdin: bool,
    },
    /// List servers.
    List,
    /// Store or replace the token of a server.
    SetToken {
        /// Server name.
        name: String,
        /// Read the token from stdin (first line) instead of the no-echo prompt.
        #[arg(long)]
        token_stdin: bool,
    },
    /// Test a server: DNS, TLS, token, API version.
    Test {
        /// Server name.
        name: String,
    },
    /// Remove a server, its token and its cached taxonomy.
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
    #[allow(clippy::too_many_lines)]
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
            &[
                "wendeblatt",
                "server",
                "add",
                "home",
                "--url",
                "https://x",
                "--ca-file",
                "/tmp/ca.pem",
                "--token-stdin",
            ],
            &["wendeblatt", "server", "list"],
            &["wendeblatt", "server", "set-token", "home", "--token-stdin"],
            &["wendeblatt", "server", "test", "home"],
            &["wendeblatt", "server", "remove", "home"],
            &["wendeblatt", "send", "--wait-timeout", "30"],
            &["wendeblatt", "scanner", "discover"],
            &["wendeblatt", "scanner", "discover", "--timeout", "5"],
            &["wendeblatt", "scanner", "info", "http://x/eSCL"],
            &["wendeblatt", "scanner", "info", "x", "--raw", "/tmp/trace"],
            &[
                "wendeblatt",
                "scanner",
                "add",
                "epson",
                "--url",
                "http://x/eSCL",
            ],
            &[
                "wendeblatt",
                "scanner",
                "add",
                "epson",
                "--uuid",
                "6d1f0c3e-0000-4000-8000-0123456789ab",
                "--prefer-http",
            ],
            &[
                "wendeblatt",
                "scanner",
                "add",
                "e",
                "--url",
                "https://x/eSCL",
                "--accept-fingerprint",
                "aa",
            ],
            &["wendeblatt", "scanner", "trust", "epson"],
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
                "scan",
                "start",
                "--profile",
                "p",
                "--send",
                "--detach",
            ],
            &["wendeblatt", "send", "--no-wait", "--wait-timeout", "5"],
            &["wendeblatt", "send", "--wait-timeout", "0"],
            &["wendeblatt", "scan", "pass2", "--server", "home"],
            &[
                "wendeblatt",
                "session",
                "resolve",
                "--trailing-blank",
                "maybe",
            ],
            &["wendeblatt", "export"],
            &["wendeblatt", "scanner", "add", "epson"],
            &[
                "wendeblatt",
                "scanner",
                "add",
                "e",
                "--url",
                "http://x",
                "--prefer-http",
            ],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
    }
}
