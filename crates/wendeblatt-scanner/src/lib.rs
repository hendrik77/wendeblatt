//! Scanner abstraction for Wendeblatt (spec section 7, ADR 0008).
//!
//! This crate defines the [`ScannerBackend`] trait that the CLI and the GUI
//! program against, and its eSCL implementation ([`escl`]). The HTTP-level mock
//! scanner (`mock`, behind the `mock` feature) is a real in-process eSCL server
//! used by tests and as a development tool. Further backends (ImageCaptureCore,
//! SANE) are out of scope for v1.0 and would implement the same trait.
//!
//! The trait is **blocking** on purpose: a pass runs in a transient worker process
//! (ADR 0004), and the GUI calls it from a worker thread. Implementations must
//! enforce the input limits of `wendeblatt_core::Limits` and the end-of-pass table
//! of ADR 0008 (a jam must never look like a clean end).

use std::sync::Arc;
use std::time::Duration;

use wendeblatt_core::{ExitCode, Limits};

pub mod escl;
#[cfg(feature = "mock")]
pub mod mock;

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
    /// Device UUID, if reported (lowercase, without a `uuid:` prefix).
    pub uuid: Option<String>,
    /// Whether the device advertises an automatic document feeder at all.
    pub has_feeder: bool,
    /// Document formats the feeder offers (MIME types), e.g. `image/jpeg`.
    pub document_formats: Vec<String>,
    /// Make and model as reported, for messages only.
    pub make_and_model: Option<String>,
}

impl Capabilities {
    /// Checks `params` against what the feeder advertises (spec 7.3): parameters
    /// the device does not offer are refused before a job is created.
    ///
    /// # Errors
    /// [`ScannerError::Unsupported`] naming the first offending parameter.
    pub fn validate(&self, params: &ScanParams) -> Result<(), ScannerError> {
        if !self.has_feeder {
            return Err(ScannerError::Unsupported(
                "the scanner does not advertise an automatic document feeder".into(),
            ));
        }
        if !self.document_formats.is_empty()
            && !self.document_formats.iter().any(|f| f == "image/jpeg")
        {
            return Err(ScannerError::Unsupported(
                "the feeder cannot deliver image/jpeg".into(),
            ));
        }
        if !self.resolutions_dpi.is_empty()
            && !self.resolutions_dpi.contains(&params.resolution_dpi)
        {
            return Err(ScannerError::Unsupported(format!(
                "{} dpi is not supported by the feeder (advertised: {})",
                params.resolution_dpi,
                join_numbers(&self.resolutions_dpi)
            )));
        }
        // B/W is produced client-side from greyscale, so greyscale (or colour,
        // which the profile asked for explicitly) must be offered natively.
        let wanted = if params.color { "color" } else { "greyscale" };
        if !self.color_modes.is_empty() && !self.color_modes.iter().any(|m| m == wanted) {
            return Err(ScannerError::Unsupported(format!(
                "colour mode {wanted} is not supported by the feeder (advertised: {})",
                self.color_modes.join(", ")
            )));
        }
        if let (Some((rw, rh)), Some((mw, mh))) = (params.region, self.max_region)
            && (rw > mw || rh > mh)
        {
            return Err(ScannerError::Unsupported(format!(
                "region {rw}x{rh} exceeds the feeder maximum {mw}x{mh} (1/300 inch)"
            )));
        }
        Ok(())
    }
}

fn join_numbers(values: &[u32]) -> String {
    values
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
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
    /// The request cannot be served by this scanner or this build, for example a
    /// resolution the feeder does not offer or an `https://` scanner URL (exit 60).
    #[error("not supported: {0}")]
    Unsupported(String),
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
            ScannerError::Unsupported(_) => ExitCode::Config,
        }
    }
}

/// A cheap, thread-safe handle that cancels a job from another thread (a signal
/// watcher, for example). After `cancel` returns, a blocked [`ScanJob::next`]
/// returns [`ScannerError::Cancelled`] soon.
#[derive(Clone)]
pub struct CancelHandle {
    action: Arc<dyn Fn() -> Result<(), ScannerError> + Send + Sync>,
}

impl CancelHandle {
    /// Wraps the cancel action of a backend.
    pub fn new(action: impl Fn() -> Result<(), ScannerError> + Send + Sync + 'static) -> Self {
        Self {
            action: Arc::new(action),
        }
    }

    /// Cancels the job on the device. Idempotent.
    ///
    /// # Errors
    /// [`ScannerError::Unreachable`] if the device cannot be reached; the local
    /// job is cancelled regardless.
    pub fn cancel(&self) -> Result<(), ScannerError> {
        (self.action)()
    }
}

impl std::fmt::Debug for CancelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CancelHandle")
    }
}

/// A scanner found by discovery. Discovery itself (mDNS `_uscan._tcp` and
/// `_uscans._tcp`) is v0.2; manual URLs are first-class and need none of this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredScanner {
    /// Service name as advertised.
    pub name: String,
    /// Base URL of the eSCL root, including the TXT `rs` path.
    pub url: String,
    /// Device UUID from the TXT record, if present.
    pub uuid: Option<String>,
}

/// Seam for mDNS discovery (v0.2). Nothing implements it in v0.1.
pub trait ScannerDiscovery {
    /// Browses for scanners for at most `timeout`.
    ///
    /// # Errors
    /// [`ScannerError::Unreachable`] if nothing can be browsed.
    fn discover(&self, timeout: Duration) -> Result<Vec<DiscoveredScanner>, ScannerError>;
}

/// A running scan job.
pub trait ScanJob {
    /// A handle that cancels this job from another thread.
    fn cancel_handle(&self) -> CancelHandle;

    /// Blocks until the next page is available or the pass ends.
    ///
    /// # Errors
    /// See [`ScannerError`]; after an error the job must not be polled again.
    fn next(&mut self) -> Result<Step, ScannerError>;

    /// Cancels the job on the device (`DELETE {job}` for eSCL). Idempotent.
    ///
    /// # Errors
    /// [`ScannerError::Unreachable`] if the device cannot be reached.
    fn cancel(&mut self) -> Result<(), ScannerError> {
        self.cancel_handle().cancel()
    }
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
