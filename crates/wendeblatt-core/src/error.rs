//! Error type and exit-code table (spec 9.3, ADR 0009).

use std::fmt;
use std::io;
use std::path::PathBuf;

/// The CLI exit codes of spec section 9.3, shared by every front end.
///
/// Codes are stable: new ones are added, existing ones never change meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExitCode {
    /// 0 `ok`
    Ok,
    /// 1 `internal`
    Internal,
    /// 2 `usage`
    Usage,
    /// 10 `scanner_unreachable`
    ScannerUnreachable,
    /// 11 `adf_empty`
    AdfEmpty,
    /// 12 `adf_fault`
    AdfFault,
    /// 13 `scanner_busy`
    ScannerBusy,
    /// 14 `scanner_protocol`
    ScannerProtocol,
    /// 15 `cancelled`
    Cancelled,
    /// 20 `page_mismatch`
    PageMismatch,
    /// 21 `anomaly_blocks_send`
    AnomalyBlocksSend,
    /// 30 `paperless_unreachable`
    PaperlessUnreachable,
    /// 31 `tls_or_transport_policy`
    TlsOrTransportPolicy,
    /// 32 `unauthorized`
    Unauthorized,
    /// 33 `forbidden`
    Forbidden,
    /// 34 `upload_rejected`
    UploadRejected,
    /// 35 `task_failed`
    TaskFailed,
    /// 36 `duplicate`
    Duplicate,
    /// 37 `task_timeout`
    TaskTimeout,
    /// 40 `keychain`
    Keychain,
    /// 50 `session_not_found`
    SessionNotFound,
    /// 51 `session_ambiguous`
    SessionAmbiguous,
    /// 52 `session_busy`
    SessionBusy,
    /// 53 `session_state`
    SessionState,
    /// 60 `config`
    Config,
    /// 70 `storage`
    Storage,
}

impl ExitCode {
    /// Every code, in table order.
    pub const ALL: [ExitCode; 26] = [
        ExitCode::Ok,
        ExitCode::Internal,
        ExitCode::Usage,
        ExitCode::ScannerUnreachable,
        ExitCode::AdfEmpty,
        ExitCode::AdfFault,
        ExitCode::ScannerBusy,
        ExitCode::ScannerProtocol,
        ExitCode::Cancelled,
        ExitCode::PageMismatch,
        ExitCode::AnomalyBlocksSend,
        ExitCode::PaperlessUnreachable,
        ExitCode::TlsOrTransportPolicy,
        ExitCode::Unauthorized,
        ExitCode::Forbidden,
        ExitCode::UploadRejected,
        ExitCode::TaskFailed,
        ExitCode::Duplicate,
        ExitCode::TaskTimeout,
        ExitCode::Keychain,
        ExitCode::SessionNotFound,
        ExitCode::SessionAmbiguous,
        ExitCode::SessionBusy,
        ExitCode::SessionState,
        ExitCode::Config,
        ExitCode::Storage,
    ];

    /// The numeric process exit code.
    pub const fn as_u8(self) -> u8 {
        match self {
            ExitCode::Ok => 0,
            ExitCode::Internal => 1,
            ExitCode::Usage => 2,
            ExitCode::ScannerUnreachable => 10,
            ExitCode::AdfEmpty => 11,
            ExitCode::AdfFault => 12,
            ExitCode::ScannerBusy => 13,
            ExitCode::ScannerProtocol => 14,
            ExitCode::Cancelled => 15,
            ExitCode::PageMismatch => 20,
            ExitCode::AnomalyBlocksSend => 21,
            ExitCode::PaperlessUnreachable => 30,
            ExitCode::TlsOrTransportPolicy => 31,
            ExitCode::Unauthorized => 32,
            ExitCode::Forbidden => 33,
            ExitCode::UploadRejected => 34,
            ExitCode::TaskFailed => 35,
            ExitCode::Duplicate => 36,
            ExitCode::TaskTimeout => 37,
            ExitCode::Keychain => 40,
            ExitCode::SessionNotFound => 50,
            ExitCode::SessionAmbiguous => 51,
            ExitCode::SessionBusy => 52,
            ExitCode::SessionState => 53,
            ExitCode::Config => 60,
            ExitCode::Storage => 70,
        }
    }

    /// The string used as `error.code` in JSON output.
    pub const fn code_str(self) -> &'static str {
        match self {
            ExitCode::Ok => "ok",
            ExitCode::Internal => "internal",
            ExitCode::Usage => "usage",
            ExitCode::ScannerUnreachable => "scanner_unreachable",
            ExitCode::AdfEmpty => "adf_empty",
            ExitCode::AdfFault => "adf_fault",
            ExitCode::ScannerBusy => "scanner_busy",
            ExitCode::ScannerProtocol => "scanner_protocol",
            ExitCode::Cancelled => "cancelled",
            ExitCode::PageMismatch => "page_mismatch",
            ExitCode::AnomalyBlocksSend => "anomaly_blocks_send",
            ExitCode::PaperlessUnreachable => "paperless_unreachable",
            ExitCode::TlsOrTransportPolicy => "tls_or_transport_policy",
            ExitCode::Unauthorized => "unauthorized",
            ExitCode::Forbidden => "forbidden",
            ExitCode::UploadRejected => "upload_rejected",
            ExitCode::TaskFailed => "task_failed",
            ExitCode::Duplicate => "duplicate",
            ExitCode::TaskTimeout => "task_timeout",
            ExitCode::Keychain => "keychain",
            ExitCode::SessionNotFound => "session_not_found",
            ExitCode::SessionAmbiguous => "session_ambiguous",
            ExitCode::SessionBusy => "session_busy",
            ExitCode::SessionState => "session_state",
            ExitCode::Config => "config",
            ExitCode::Storage => "storage",
        }
    }

    /// Looks a code up by its numeric value.
    pub fn from_u8(code: u8) -> Option<ExitCode> {
        Self::ALL.iter().copied().find(|c| c.as_u8() == code)
    }
}

impl fmt::Display for ExitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.code_str(), self.as_u8())
    }
}

/// Errors of `wendeblatt-core`. Every variant maps to one [`ExitCode`].
///
/// Messages never contain secrets, document content or foreign paths.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid arguments (for example a malformed session ID or sheet list).
    #[error("invalid argument: {0}")]
    Usage(String),
    /// No session with this ID, or no active session.
    #[error("session not found: {0}")]
    SessionNotFound(String),
    /// Several active sessions and none selected.
    #[error("several sessions are active; select one with --session")]
    SessionAmbiguous {
        /// IDs of the candidate sessions.
        candidates: Vec<String>,
    },
    /// The session or scanner lock is held by another process.
    #[error("session is locked by a running worker")]
    SessionBusy,
    /// The scanner lock is held by another running pass.
    #[error("scanner is locked by another Wendeblatt pass")]
    ScannerBusy,
    /// The operation is not valid in the current session or pass state.
    #[error("operation not valid in this state: {0}")]
    SessionState(String),
    /// The page counts differ and no alignment is stored.
    #[error(
        "front and back page counts differ ({n_front} vs {n_back}); resolve the alignment first"
    )]
    PageMismatch {
        /// Number of front pages.
        n_front: usize,
        /// Number of back pages.
        n_back: usize,
    },
    /// A flagged page needs a decision before sending (policy `ask`).
    #[error("a flagged trailing blank back needs a decision: {0}")]
    AnomalyBlocksSend(String),
    /// Invalid configuration.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// A scanner image violates a limit or is not an acceptable JPEG.
    #[error("rejected scanner image: {0}")]
    Image(String),
    /// Disk, permission or PDF-writing error.
    #[error("storage error: {context}: {source}")]
    Storage {
        /// What was being done.
        context: String,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A manifest or file could not be parsed.
    #[error("corrupt data in {path}: {message}")]
    Corrupt {
        /// File name (relative to the store, never a foreign path).
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
}

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The exit code for this error (spec 9.3).
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Error::Usage(_) => ExitCode::Usage,
            Error::SessionNotFound(_) => ExitCode::SessionNotFound,
            Error::SessionAmbiguous { .. } => ExitCode::SessionAmbiguous,
            Error::SessionBusy => ExitCode::SessionBusy,
            Error::ScannerBusy => ExitCode::ScannerBusy,
            Error::SessionState(_) => ExitCode::SessionState,
            Error::PageMismatch { .. } => ExitCode::PageMismatch,
            Error::AnomalyBlocksSend(_) => ExitCode::AnomalyBlocksSend,
            Error::Config(_) => ExitCode::Config,
            Error::Image(_) => ExitCode::ScannerProtocol,
            Error::Storage { .. } | Error::Corrupt { .. } => ExitCode::Storage,
        }
    }

    /// Helper to wrap an I/O error with context.
    pub fn storage(context: impl Into<String>, source: io::Error) -> Self {
        Error::Storage {
            context: context.into(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn numeric_codes_are_unique_and_round_trip() {
        let mut seen = HashSet::new();
        for c in ExitCode::ALL {
            assert!(seen.insert(c.as_u8()), "duplicate {c}");
            assert_eq!(ExitCode::from_u8(c.as_u8()), Some(c));
        }
        assert_eq!(ExitCode::from_u8(99), None);
    }

    /// The enum must match the table of spec 9.3 exactly (number and string).
    #[test]
    fn matches_the_specification_table() {
        let spec = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/SPECIFICATION.md");
        let Ok(text) = std::fs::read_to_string(spec) else {
            return; // sources not available (packaged build)
        };
        let section = text
            .split("### 9.3 Exit codes")
            .nth(1)
            .and_then(|t| t.split("Codes are stable").next())
            .expect("section 9.3");
        let mut rows = Vec::new();
        for line in section.lines() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 4 {
                continue;
            }
            if let Ok(n) = cells[1].parse::<u8>() {
                rows.push((n, cells[2].trim_matches('`').to_string()));
            }
        }
        let ours: Vec<(u8, String)> = ExitCode::ALL
            .iter()
            .map(|c| (c.as_u8(), c.code_str().to_string()))
            .collect();
        assert_eq!(rows, ours);
    }

    #[test]
    fn errors_map_to_expected_codes() {
        assert_eq!(Error::SessionBusy.exit_code(), ExitCode::SessionBusy);
        assert_eq!(Error::ScannerBusy.exit_code(), ExitCode::ScannerBusy);
        assert_eq!(
            Error::PageMismatch {
                n_front: 5,
                n_back: 4
            }
            .exit_code()
            .as_u8(),
            20
        );
        assert_eq!(
            Error::AnomalyBlocksSend(String::new()).exit_code().as_u8(),
            21
        );
        assert_eq!(
            Error::SessionAmbiguous { candidates: vec![] }
                .exit_code()
                .as_u8(),
            51
        );
        assert_eq!(Error::Config("x".into()).exit_code().as_u8(), 60);
    }
}
