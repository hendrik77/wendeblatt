//! The CLI error: an exit code (spec 9.3), a message, an optional hint for humans
//! and optional structured details for `--json` (`error.details`).

use serde_json::{Value, json};
use wendeblatt_core::text::printable;
use wendeblatt_core::{Error, ExitCode};
use wendeblatt_paperless::PaperlessError;
use wendeblatt_scanner::ScannerError;

/// A failed command.
#[derive(Debug)]
pub(crate) struct CliError {
    pub code: ExitCode,
    pub message: String,
    pub details: Option<Value>,
    pub hint: Option<String>,
}

impl CliError {
    pub(crate) fn new(code: ExitCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
            hint: None,
        }
    }

    #[must_use]
    pub(crate) fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    #[must_use]
    pub(crate) fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self::new(ExitCode::Usage, message)
    }

    pub(crate) fn config(message: impl Into<String>) -> Self {
        Self::new(ExitCode::Config, message)
    }
}

/// The next step a human can take after an error, by exit code.
fn default_hint(code: ExitCode) -> Option<&'static str> {
    Some(match code {
        ExitCode::ScannerUnreachable => {
            "Check the scanner URL and that the scanner is reachable from this machine \
             (same network, or on the tailnet). On macOS the Local Network permission \
             may be denied for this terminal."
        }
        ExitCode::AdfEmpty => "Load the stack into the feeder and run the command again.",
        ExitCode::AdfFault => {
            "Clear the feeder, put the remaining sheets back and run the same pass again; \
             the pages of the failed pass are replaced."
        }
        ExitCode::ScannerBusy => {
            "Wait until the scanner is idle (another client or another Wendeblatt pass uses it)."
        }
        ExitCode::ScannerProtocol => {
            "The scanner sent a response this version cannot use. Run with -vv for details."
        }
        ExitCode::PageMismatch => {
            "Resolve the alignment: wendeblatt session resolve --accept-default \
             (the last sheet has no back), --missing-back <list>, --unpaired-back <list> \
             or --no-back."
        }
        ExitCode::AnomalyBlocksSend => {
            "Decide on the flagged last back page: wendeblatt session resolve \
             --trailing-blank keep|drop"
        }
        ExitCode::SessionNotFound => {
            "Start a document with: wendeblatt scan start --profile <slug>"
        }
        ExitCode::SessionAmbiguous => {
            "Select one with --session <id>; see: wendeblatt session list"
        }
        ExitCode::SessionBusy => "A pass is running. Wait with: wendeblatt scan wait",
        ExitCode::Config => "See: wendeblatt config path, and docs/examples/config.example.toml",
        ExitCode::Keychain => {
            "Store a token with: wendeblatt server set-token <name> --token-stdin"
        }
        _ => return None,
    })
}

impl CliError {
    /// The hint shown to humans: an explicit one, else the default for the code.
    pub(crate) fn hint_text(&self) -> Option<String> {
        self.hint
            .clone()
            .or_else(|| default_hint(self.code).map(str::to_string))
    }
}

impl From<Error> for CliError {
    fn from(e: Error) -> Self {
        let code = e.exit_code();
        let mut err = CliError::new(code, e.to_string());
        if let Error::SessionAmbiguous { candidates } = &e {
            err.details = Some(json!({ "candidates": candidates }));
            err.hint = Some(format!(
                "Select one with --session <id>. Candidates: {}",
                candidates.join(", ")
            ));
        }
        err
    }
}

impl From<ScannerError> for CliError {
    fn from(e: ScannerError) -> Self {
        // Scanner messages can quote device-controlled text (CRV-08).
        let mut err = CliError::new(e.exit_code(), printable(&e.to_string(), 300));
        if matches!(e, ScannerError::TlsPolicy(_)) {
            err.hint = Some(
                "If the scanner was reset, replaced or updated, pin its new certificate with: \
                 wendeblatt scanner trust <name>. If nothing changed, do not continue: another \
                 device may be answering at the scanner's address. If the https handshake \
                 itself fails (an older device) and the scanner also offers http, add it \
                 over http instead: wendeblatt scanner add <name> --uuid <uuid> --prefer-http \
                 (see: wendeblatt scanner discover)."
                    .into(),
            );
        }
        err
    }
}

impl From<PaperlessError> for CliError {
    fn from(e: PaperlessError) -> Self {
        // Server text inside the message was made printable and short where it entered.
        let mut err = CliError::new(e.exit_code(), e.to_string());
        err.hint = e.hint().map(str::to_string);
        err
    }
}

pub(crate) type CliResult<T> = Result<T, CliError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_sessions_carry_candidates() {
        let e: CliError = Error::SessionAmbiguous {
            candidates: vec!["a".into(), "b".into()],
        }
        .into();
        assert_eq!(e.code, ExitCode::SessionAmbiguous);
        assert_eq!(e.details.unwrap()["candidates"][1], "b");
    }

    #[test]
    fn every_scanner_error_keeps_its_exit_code() {
        for (err, code) in [
            (ScannerError::AdfEmpty, 11),
            (ScannerError::Busy, 13),
            (ScannerError::Cancelled, 15),
            (ScannerError::Unsupported("x".into()), 60),
        ] {
            assert_eq!(CliError::from(err).code.as_u8(), code);
        }
    }
}
