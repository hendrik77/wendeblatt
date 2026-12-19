//! Scanner abstraction for Wendeblatt (spec section 7, ADR 0008).
//!
//! This crate defines the [`ScannerBackend`] trait that the CLI and the GUI
//! program against. The eSCL client and the HTTP-level mock scanner are added in
//! v0.1 part B; further backends (ImageCaptureCore, SANE) are out of scope for
//! v1.0 and would implement the same trait.
//!
//! The trait is **blocking** on purpose: a pass runs in a transient worker process
//! (ADR 0004), and the GUI calls it from a worker thread. Implementations must
//! enforce the input limits of `wendeblatt_core::Limits` and the end-of-pass table
//! of ADR 0008 (a jam must never look like a clean end).

use wendeblatt_core::{ExitCode, Limits};

/// What the scanner advertises for the feeder (spec 7.3). Parameters offered to
/// the user come from here and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Resolutions in dpi the feeder supports.
    pub resolutions_dpi: Vec<u32>,
    /// Colour modes the device offers natively (`"color"`, `"greyscale"`).
    pub color_modes: Vec<String>,
    /// Maximum feeder region in 1/300 inch (width, height).
    pub max_region: Option<(u32, u32)>,
    /// Device UUID, if reported.
    pub uuid: Option<String>,
}

/// Parameters of one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanParams {
    /// Resolution in dpi (must be advertised).
    pub resolution_dpi: u32,
    /// `true` for colour, `false` for 8-bit greyscale (B/W is done client-side).
    pub color: bool,
    /// Region in 1/300 inch (width, height); `None` means "ADF maximum".
    pub region: Option<(u32, u32)>,
}

/// How a pass ended (ADR 0008 decision table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassEnd {
    /// The feeder ran empty and the job completed: a clean end.
    Clean,
}

/// One step of a running pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// One scanned page as JPEG bytes.
    Page(Vec<u8>),
    /// The pass ended cleanly.
    End(PassEnd),
}

/// Errors of a scanner backend; each maps to an exit code of spec 9.3.
#[derive(Debug, thiserror::Error)]
pub enum ScannerError {
    /// No route, timeout or nothing discovered (exit 10).
    #[error("scanner unreachable: {0}")]
    Unreachable(String),
    /// The feeder was empty when the pass started (exit 11).
    #[error("the feeder is empty")]
    AdfEmpty,
    /// Jam, mispick, open hatch or aborted job during a pass (exit 12).
    #[error("feeder fault: {0}")]
    AdfFault(String),
    /// The scanner is busy (exit 13).
    #[error("scanner busy")]
    Busy,
    /// Unparseable response or limit exceeded (exit 14).
    #[error("scanner protocol error: {0}")]
    Protocol(String),
    /// The pass was cancelled (exit 15).
    #[error("cancelled")]
    Cancelled,
}

impl ScannerError {
    /// The exit code for this error.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            ScannerError::Unreachable(_) => ExitCode::ScannerUnreachable,
            ScannerError::AdfEmpty => ExitCode::AdfEmpty,
            ScannerError::AdfFault(_) => ExitCode::AdfFault,
            ScannerError::Busy => ExitCode::ScannerBusy,
            ScannerError::Protocol(_) => ExitCode::ScannerProtocol,
            ScannerError::Cancelled => ExitCode::Cancelled,
        }
    }
}

/// A running scan job.
pub trait ScanJob {
    /// Blocks until the next page is available or the pass ends.
    ///
    /// # Errors
    /// See [`ScannerError`]; after an error the job must not be polled again.
    fn next(&mut self) -> Result<Step, ScannerError>;

    /// Cancels the job on the device (`DELETE {job}` for eSCL). Idempotent.
    ///
    /// # Errors
    /// [`ScannerError::Unreachable`] if the device cannot be reached.
    fn cancel(&mut self) -> Result<(), ScannerError>;
}

/// A scanner the tool can talk to.
pub trait ScannerBackend {
    /// Reads the capabilities of the feeder.
    ///
    /// # Errors
    /// See [`ScannerError`].
    fn capabilities(&self) -> Result<Capabilities, ScannerError>;

    /// Starts a feeder job. Fails with [`ScannerError::AdfEmpty`] if there is no
    /// paper and with [`ScannerError::Busy`] if the device is busy.
    ///
    /// # Errors
    /// See [`ScannerError`].
    fn start_pass(
        &self,
        params: &ScanParams,
        limits: &Limits,
    ) -> Result<Box<dyn ScanJob>, ScannerError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_to_the_exit_code_table() {
        assert_eq!(ScannerError::AdfEmpty.exit_code().as_u8(), 11);
        assert_eq!(ScannerError::AdfFault("jam".into()).exit_code().as_u8(), 12);
        assert_eq!(ScannerError::Busy.exit_code().as_u8(), 13);
        assert_eq!(
            ScannerError::Protocol(String::new()).exit_code().as_u8(),
            14
        );
        assert_eq!(ScannerError::Cancelled.exit_code().as_u8(), 15);
        assert_eq!(
            ScannerError::Unreachable(String::new()).exit_code().as_u8(),
            10
        );
    }
}
