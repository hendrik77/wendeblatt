//! Blocking eSCL client (spec 7, ADR 0008).
//!
//! * `http://` (LAN and tailnet, decision 12) and `https://`. An HTTPS scanner is
//!   trusted only through its pinned certificate fingerprint ([`crate::tls`], trust on
//!   first use); without a pin the client refuses to connect (exit 31).
//! * No redirects and no environment proxy: a scanner is a local device, and the
//!   job `Location` must be same-origin as the configured base URL.
//! * The end of a pass follows the decision table of ADR 0008 ([`decide_end`]):
//!   a `404`/`410` alone never means "clean".

mod trace;
mod xml;

pub use trace::sanitize_trace;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ureq::http::Uri;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{Connector, TcpConnector};
use wendeblatt_core::Limits;
use wendeblatt_core::text::printable;

use crate::tls::{Fingerprint, PinnedTlsConnector};
use crate::{
    CancelHandle, Capabilities, PassEnd, ScanJob, ScanParams, ScannerBackend, ScannerError, Step,
};
use xml::{JobInfo, StatusInfo, build_scan_settings, parse_capabilities, parse_status};

/// Timing knobs of the client. The defaults suit a real device; tests shorten them.
#[derive(Debug, Clone)]
pub struct EsclOptions {
    /// TCP connect timeout.
    pub connect_timeout: Duration,
    /// Timeout of a single non-page request (capabilities, status, create, delete).
    pub request_timeout: Duration,
    /// How long one `NextDocument` may take overall, including `503` retries and
    /// waiting for a job that still reports `Processing`.
    pub page_timeout: Duration,
    /// Pause between polls while the device answers `503` or `Processing`.
    pub poll_interval: Duration,
    /// Retries of `POST ScanJobs` after `503` before giving up with exit 13.
    pub busy_retries: u32,
    /// First backoff after a `503` at job creation; doubled per retry.
    pub busy_backoff: Duration,
    /// SHA-256 of the leaf certificate an `https://` scanner must present. Required for
    /// `https://` URLs, ignored for `http://`.
    pub pinned_certificate: Option<Fingerprint>,
}

impl Default for EsclOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(15),
            page_timeout: Duration::from_secs(90),
            poll_interval: Duration::from_millis(500),
            busy_retries: 3,
            busy_backoff: Duration::from_millis(500),
            pinned_certificate: None,
        }
    }
}

/// Scheme, host and port of a URL, for the same-origin check.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    fn of(uri: &Uri) -> Option<Origin> {
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let host = uri.host()?.to_ascii_lowercase();
        let port = uri
            .port_u16()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });
        Some(Origin { scheme, host, port })
    }
}

/// Normalises a scanner base URL: lowercase scheme and host, default port removed,
/// no query or fragment, no trailing slash. This is the form stored as the scanner
/// key `url:<normalised url>` (spec A.2).
///
/// # Errors
/// [`ScannerError::Unsupported`] for anything that is not an `http://` or
/// `https://` URL with a host.
pub fn normalise_base_url(raw: &str) -> Result<String, ScannerError> {
    let bad = |why: &str| ScannerError::Unsupported(format!("invalid scanner URL: {why}"));
    let uri: Uri = raw.trim().parse().map_err(|_| bad("not a valid URL"))?;
    let origin = Origin::of(&uri).ok_or_else(|| bad("scheme and host are required"))?;
    if origin.scheme != "http" && origin.scheme != "https" {
        return Err(bad("only http:// and https:// are supported"));
    }
    if uri.authority().is_some_and(|a| a.as_str().contains('@')) {
        return Err(bad("credentials in the URL are not allowed"));
    }
    let default_port = if origin.scheme == "https" { 443 } else { 80 };
    let host = if origin.host.contains(':') {
        format!("[{}]", origin.host.trim_matches(['[', ']']))
    } else {
        origin.host.clone()
    };
    let port = if origin.port == default_port {
        String::new()
    } else {
        format!(":{}", origin.port)
    };
    let path = uri.path().trim_end_matches('/');
    Ok(format!("{}://{host}{port}{path}", origin.scheme))
}

/// A response with a bounded body.
struct Reply {
    status: u16,
    location: Option<String>,
    body: Vec<u8>,
}

/// Thin wrapper over the HTTP agent: bounded bodies, error mapping.
struct Http {
    agent: ureq::Agent,
    request_timeout: Duration,
}

impl Http {
    fn new(opts: &EsclOptions, pin: Option<Fingerprint>) -> Result<Self, ScannerError> {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            // A scanner is a local device: never go through an environment proxy.
            .proxy(None)
            .timeout_connect(Some(opts.connect_timeout))
            .build();
        let agent = match pin {
            // HTTPS: our own connector, so the pin is the only thing that is trusted.
            Some(pin) => ureq::Agent::with_parts(
                config,
                TcpConnector::default().chain(PinnedTlsConnector::new(pin)?),
                DefaultResolver::default(),
            ),
            None => config.into(),
        };
        Ok(Self {
            agent,
            request_timeout: opts.request_timeout,
        })
    }

    fn map_error(e: &ureq::Error) -> ScannerError {
        match e {
            ureq::Error::BodyExceedsLimit(_) => {
                ScannerError::Protocol("response body exceeds the limit".into())
            }
            ureq::Error::Rustls(e) => crate::tls::tls_error(e),
            ureq::Error::Tls(m) => ScannerError::TlsPolicy((*m).to_string()),
            ureq::Error::Timeout(_)
            | ureq::Error::ConnectionFailed
            | ureq::Error::HostNotFound
            | ureq::Error::Io(_) => ScannerError::Unreachable(e.to_string()),
            other => ScannerError::Protocol(printable(&other.to_string(), 200)),
        }
    }

    fn finish(
        mut response: ureq::http::Response<ureq::Body>,
        max_body: u64,
    ) -> Result<Reply, ScannerError> {
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body = response
            .body_mut()
            .with_config()
            .limit(max_body)
            .read_to_vec()
            .map_err(|e| Self::map_error(&e))?;
        Ok(Reply {
            status,
            location,
            body,
        })
    }

    fn get(&self, url: &str, max_body: u64, timeout: Duration) -> Result<Reply, ScannerError> {
        let response = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .map_err(|e| Self::map_error(&e))?;
        Self::finish(response, max_body)
    }

    fn post_xml(&self, url: &str, body: &str, max_body: u64) -> Result<Reply, ScannerError> {
        let response = self
            .agent
            .post(url)
            .config()
            .timeout_global(Some(self.request_timeout))
            .build()
            .header("Content-Type", "text/xml")
            .send(body)
            .map_err(|e| Self::map_error(&e))?;
        Self::finish(response, max_body)
    }

    fn delete(&self, url: &str) -> Result<Reply, ScannerError> {
        self.delete_within(url, self.request_timeout)
    }

    fn delete_within(&self, url: &str, timeout: Duration) -> Result<Reply, ScannerError> {
        let response = self
            .agent
            .delete(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .map_err(|e| Self::map_error(&e))?;
        Self::finish(response, 64 * 1024)
    }
}

/// The eSCL implementation of [`ScannerBackend`].
pub struct EsclScanner {
    base: String,
    origin: Origin,
    http: Arc<Http>,
    opts: EsclOptions,
    caps: OnceLock<Capabilities>,
}

impl std::fmt::Debug for EsclScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EsclScanner")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl EsclScanner {
    /// Creates a client for the eSCL root `base_url`, for example
    /// `http://192.168.1.50/eSCL` or `http://printer.tailnet.ts.net:80/eSCL`.
    ///
    /// # Errors
    /// [`ScannerError::Unsupported`] for an invalid URL;
    /// [`ScannerError::TlsPolicy`] for an `https://` URL without
    /// [`EsclOptions::pinned_certificate`].
    pub fn new(base_url: &str, opts: EsclOptions) -> Result<Self, ScannerError> {
        let base = normalise_base_url(base_url)?;
        let uri: Uri = base
            .parse()
            .map_err(|_| ScannerError::Unsupported("invalid scanner URL".into()))?;
        let origin = Origin::of(&uri)
            .ok_or_else(|| ScannerError::Unsupported("invalid scanner URL".into()))?;
        let pin = if origin.scheme == "https" {
            Some(opts.pinned_certificate.ok_or_else(|| {
                ScannerError::TlsPolicy(
                    "this https:// scanner has no pinned certificate; trust it first \
                     with: wendeblatt scanner trust <name>"
                        .into(),
                )
            })?)
        } else {
            None
        };
        Ok(Self {
            http: Arc::new(Http::new(&opts, pin)?),
            base,
            origin,
            opts,
            caps: OnceLock::new(),
        })
    }

    /// The normalised base URL.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// The `ScannerCapabilities` document as the scanner sent it (bounded), for traces.
    /// It contains device identifiers: pass it through [`sanitize_trace`] before it is
    /// stored or shared.
    ///
    /// # Errors
    /// See [`ScannerError`].
    pub fn raw_capabilities(&self) -> Result<Vec<u8>, ScannerError> {
        self.raw_document("ScannerCapabilities")
    }

    /// The `ScannerStatus` document as the scanner sent it; see
    /// [`EsclScanner::raw_capabilities`].
    ///
    /// # Errors
    /// See [`ScannerError`].
    pub fn raw_status(&self) -> Result<Vec<u8>, ScannerError> {
        self.raw_document("ScannerStatus")
    }

    fn raw_document(&self, name: &str) -> Result<Vec<u8>, ScannerError> {
        let reply = self.http.get(
            &self.url(name),
            Limits::default().max_xml_bytes,
            self.opts.request_timeout,
        )?;
        if reply.status != 200 {
            return Err(ScannerError::Protocol(format!(
                "{name} returned HTTP {}",
                reply.status
            )));
        }
        Ok(reply.body)
    }

    /// The feeder state from `ScannerStatus` (for example `ScannerAdfLoaded`), made
    /// short and printable; `None` if the device does not report one.
    ///
    /// # Errors
    /// See [`ScannerError`].
    pub fn adf_state(&self) -> Result<Option<String>, ScannerError> {
        let status = self.read_status(&Limits::default())?;
        Ok(status
            .adf_state
            .map(|s| sanitise(&s))
            .filter(|s| !s.is_empty()))
    }

    fn url(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.base)
    }

    fn read_status(&self, limits: &Limits) -> Result<StatusInfo, ScannerError> {
        read_status(
            &self.http,
            &self.url("ScannerStatus"),
            limits,
            self.opts.request_timeout,
        )
    }

    /// Resolves the `Location` header against the base origin and checks that it is
    /// same-origin (spec 7.1).
    fn job_url(&self, location: &str) -> Result<String, ScannerError> {
        let absolute = if location.starts_with('/') {
            format!(
                "{}://{}{}",
                self.origin.scheme,
                authority(&self.origin),
                location
            )
        } else {
            location.to_string()
        };
        let uri: Uri = absolute
            .parse()
            .map_err(|_| ScannerError::Protocol("job Location is not a valid URL".into()))?;
        if Origin::of(&uri).as_ref() != Some(&self.origin) {
            return Err(ScannerError::Protocol(
                "job Location is not on the scanner's origin".into(),
            ));
        }
        Ok(absolute.trim_end_matches('/').to_string())
    }
}

fn authority(origin: &Origin) -> String {
    let host = if origin.host.contains(':') {
        format!("[{}]", origin.host.trim_matches(['[', ']']))
    } else {
        origin.host.clone()
    };
    format!("{host}:{}", origin.port)
}

fn read_status(
    http: &Http,
    url: &str,
    limits: &Limits,
    timeout: Duration,
) -> Result<StatusInfo, ScannerError> {
    let reply = http.get(url, limits.max_xml_bytes, timeout)?;
    if reply.status != 200 {
        return Err(ScannerError::Protocol(format!(
            "ScannerStatus returned HTTP {}",
            reply.status
        )));
    }
    parse_status(&reply.body, limits)
}

/// Keeps device-supplied state names short and printable before they reach
/// messages (the device is untrusted).
fn sanitise(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(48)
        .collect()
}

impl ScannerBackend for EsclScanner {
    fn capabilities(&self) -> Result<Capabilities, ScannerError> {
        if let Some(caps) = self.caps.get() {
            return Ok(caps.clone());
        }
        // The XML cap of the default limits applies; a profile-specific cap is
        // enforced in `start_pass`, which receives the configured limits.
        let limits = Limits::default();
        let reply = self.http.get(
            &self.url("ScannerCapabilities"),
            limits.max_xml_bytes,
            self.opts.request_timeout,
        )?;
        if reply.status != 200 {
            return Err(ScannerError::Protocol(format!(
                "ScannerCapabilities returned HTTP {}",
                reply.status
            )));
        }
        let caps = parse_capabilities(&reply.body, &limits)?;
        Ok(self.caps.get_or_init(|| caps).clone())
    }

    fn start_pass(
        &self,
        params: &ScanParams,
        limits: &Limits,
    ) -> Result<Box<dyn ScanJob>, ScannerError> {
        let caps = if let Some(c) = self.caps.get() {
            c.clone()
        } else {
            let reply = self.http.get(
                &self.url("ScannerCapabilities"),
                limits.max_xml_bytes,
                self.opts.request_timeout,
            )?;
            if reply.status != 200 {
                return Err(ScannerError::Protocol(format!(
                    "ScannerCapabilities returned HTTP {}",
                    reply.status
                )));
            }
            let caps = parse_capabilities(&reply.body, limits)?;
            self.caps.get_or_init(|| caps).clone()
        };
        caps.validate(params)?;
        let region = params.region.or(caps.max_region);
        let settings = build_scan_settings(params, region);

        let mut backoff = self.opts.busy_backoff;
        let mut attempt = 0;
        let reply = loop {
            let reply =
                self.http
                    .post_xml(&self.url("ScanJobs"), &settings, limits.max_xml_bytes)?;
            if reply.status == 503 && attempt < self.opts.busy_retries {
                attempt += 1;
                std::thread::sleep(backoff);
                backoff = backoff.saturating_mul(2);
                continue;
            }
            break reply;
        };
        match reply.status {
            201 => {
                let location = reply.location.ok_or_else(|| {
                    ScannerError::Protocol("job creation returned no Location".into())
                })?;
                let job_url = self.job_url(&location)?;
                let job_path = Uri::try_from(job_url.as_str())
                    .map_err(|_| ScannerError::Protocol("invalid job URL".into()))?
                    .path()
                    .to_string();
                Ok(Box::new(EsclJob {
                    http: Arc::clone(&self.http),
                    status_url: self.url("ScannerStatus"),
                    job_url,
                    job_path,
                    limits: *limits,
                    opts: self.opts.clone(),
                    cancelled: Arc::new(AtomicBool::new(false)),
                    pages: 0,
                    finished: false,
                    ended_cleanly: false,
                }))
            }
            503 => Err(ScannerError::Busy),
            409 => {
                // Conflict: feeder empty or device busy. The status tells which.
                match self.read_status(limits) {
                    Ok(status) if status.adf_state.as_deref() == Some("ScannerAdfEmpty") => {
                        Err(ScannerError::AdfEmpty)
                    }
                    _ => Err(ScannerError::Busy),
                }
            }
            other => Err(ScannerError::Protocol(format!(
                "job creation returned HTTP {other}"
            ))),
        }
    }
}

/// What the end-of-pass rule decided after `404`/`410` (ADR 0008, A.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EndDecision {
    /// Clean end of the pass.
    Clean,
    /// The feeder was empty from the start (exit 11).
    Empty,
    /// Fault: jam, abort, unknown state or missing information (exit 12).
    Fault(String),
    /// The job is still running: ask `NextDocument` again.
    Retry,
}

fn same_job(info: &JobInfo, job_path: &str) -> bool {
    let last = |s: &str| {
        s.trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let wanted = last(job_path);
    if wanted.is_empty() {
        return false;
    }
    info.uri.as_deref().is_some_and(|u| last(u) == wanted)
        || info.uuid.as_deref().is_some_and(|u| u == wanted)
}

/// The decision table of ADR 0008 (and A.9), as a pure function.
///
/// `status` is `None` if the status request failed or was unparseable.
/// `pages` is the number of pages already received in this pass.
pub(crate) fn decide_end(status: Option<&StatusInfo>, job_path: &str, pages: u32) -> EndDecision {
    let Some(status) = status else {
        return EndDecision::Fault("the scanner status could not be read".into());
    };
    let adf = status.adf_state.as_deref();
    let adf_empty = adf == Some("ScannerAdfEmpty");
    let adf_text = adf.map_or_else(|| "absent".to_string(), sanitise);
    match status.jobs.iter().find(|j| same_job(j, job_path)) {
        Some(job) => match job.state.as_deref() {
            Some("Completed") if adf_empty && pages == 0 => EndDecision::Empty,
            Some("Completed") if adf_empty => EndDecision::Clean,
            Some("Completed") => EndDecision::Fault(format!(
                "the job completed but the feeder reports {adf_text}"
            )),
            Some("Aborted" | "Canceled") => EndDecision::Fault(format!(
                "the job was aborted or cancelled on the device (feeder: {adf_text})"
            )),
            Some("Processing" | "Pending" | "PendingHeld" | "Stopped") => EndDecision::Retry,
            other => EndDecision::Fault(format!(
                "unknown job state {}",
                other.map_or_else(|| "absent".to_string(), sanitise)
            )),
        },
        None if adf_empty && pages >= 1 => EndDecision::Clean,
        None if adf_empty => EndDecision::Empty,
        None => EndDecision::Fault(format!(
            "the job is not listed and the feeder reports {adf_text}"
        )),
    }
}

struct EsclJob {
    http: Arc<Http>,
    status_url: String,
    job_url: String,
    job_path: String,
    limits: Limits,
    opts: EsclOptions,
    cancelled: Arc<AtomicBool>,
    pages: u32,
    finished: bool,
    /// The job ended cleanly (`404`/`410` and a clean status): nothing to release.
    ended_cleanly: bool,
}

/// Longest wait for the best-effort `DELETE` when a job is dropped.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(5);

impl Drop for EsclJob {
    /// Releases the job on the device on every exit that is not a clean end
    /// (errors, limits, a caller that gives up), so the scanner does not keep
    /// feeding sheets or stay busy for the next client (CRV-05). Best effort;
    /// skipped when a cancel already sent the `DELETE`.
    fn drop(&mut self) {
        if self.ended_cleanly || self.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.http.delete_within(
            &self.job_url,
            RELEASE_TIMEOUT.min(self.opts.request_timeout),
        );
    }
}

impl EsclJob {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Sleeps `d` in short slices so a cancel is noticed quickly. Returns `false`
    /// if the job was cancelled meanwhile.
    fn sleep(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.is_cancelled() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20).min(d));
        }
        !self.is_cancelled()
    }

    fn poll(&mut self) -> Result<Step, ScannerError> {
        let deadline = Instant::now() + self.opts.page_timeout;
        let next_url = format!("{}/NextDocument", self.job_url);
        loop {
            if self.is_cancelled() {
                return Err(ScannerError::Cancelled);
            }
            let reply = match self.http.get(
                &next_url,
                self.limits.max_page_bytes,
                self.opts.page_timeout + Duration::from_secs(5),
            ) {
                Ok(r) => r,
                Err(_) if self.is_cancelled() => return Err(ScannerError::Cancelled),
                Err(e) => return Err(e),
            };
            if self.is_cancelled() {
                return Err(ScannerError::Cancelled);
            }
            match reply.status {
                200 => {
                    // Checked when one more page arrives, not before asking: a pass
                    // of exactly `max_pages_per_pass` pages ends cleanly (CRV-06).
                    if self.pages >= self.limits.max_pages_per_pass {
                        return Err(ScannerError::Protocol(
                            "the pass exceeds the page limit".into(),
                        ));
                    }
                    self.pages += 1;
                    return Ok(Step::Page(reply.body));
                }
                404 | 410 => {
                    let status = read_status(
                        &self.http,
                        &self.status_url,
                        &self.limits,
                        self.opts.request_timeout,
                    )
                    .ok();
                    if self.is_cancelled() {
                        return Err(ScannerError::Cancelled);
                    }
                    match decide_end(status.as_ref(), &self.job_path, self.pages) {
                        EndDecision::Clean => {
                            self.ended_cleanly = true;
                            return Ok(Step::End(PassEnd::Clean));
                        }
                        EndDecision::Empty => return Err(ScannerError::AdfEmpty),
                        EndDecision::Fault(why) => return Err(ScannerError::AdfFault(why)),
                        EndDecision::Retry => {
                            if Instant::now() >= deadline {
                                return Err(ScannerError::AdfFault(
                                    "the job did not finish in time".into(),
                                ));
                            }
                            if !self.sleep(self.opts.poll_interval) {
                                return Err(ScannerError::Cancelled);
                            }
                        }
                    }
                }
                503 => {
                    if Instant::now() >= deadline {
                        return Err(if self.pages == 0 {
                            ScannerError::Busy
                        } else {
                            ScannerError::AdfFault("the scanner stopped delivering pages".into())
                        });
                    }
                    if !self.sleep(self.opts.poll_interval) {
                        return Err(ScannerError::Cancelled);
                    }
                }
                other => {
                    return Err(ScannerError::Protocol(format!(
                        "NextDocument returned HTTP {other}"
                    )));
                }
            }
        }
    }
}

impl ScanJob for EsclJob {
    fn cancel_handle(&self) -> CancelHandle {
        let http = Arc::clone(&self.http);
        let url = self.job_url.clone();
        let flag = Arc::clone(&self.cancelled);
        CancelHandle::new(move || {
            flag.store(true, Ordering::SeqCst);
            // 200/204 done, 404/410 already gone: all fine (idempotent).
            http.delete(&url).map(|_| ())
        })
    }

    fn next(&mut self) -> Result<Step, ScannerError> {
        if self.finished {
            return Err(ScannerError::Protocol(
                "the job is finished and must not be polled again".into(),
            ));
        }
        let result = self.poll();
        if !matches!(result, Ok(Step::Page(_))) {
            self.finished = true;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xml::{JobInfo, StatusInfo};

    fn status(adf: Option<&str>, job_state: Option<&str>) -> StatusInfo {
        StatusInfo {
            adf_state: adf.map(str::to_string),
            jobs: job_state
                .map(|s| {
                    vec![JobInfo {
                        uri: Some("/eSCL/ScanJobs/abc".into()),
                        uuid: None,
                        state: Some(s.to_string()),
                    }]
                })
                .unwrap_or_default(),
        }
    }

    const JOB: &str = "/eSCL/ScanJobs/abc";

    /// Every row of the decision table of ADR 0008.
    #[test]
    fn decision_table_rows() {
        use EndDecision::{Clean, Empty, Retry};
        let fault = |d: EndDecision| matches!(d, EndDecision::Fault(_));
        // Completed + ScannerAdfEmpty: clean (any page count >= 1).
        assert_eq!(
            decide_end(
                Some(&status(Some("ScannerAdfEmpty"), Some("Completed"))),
                JOB,
                5
            ),
            Clean
        );
        // Completed + other or absent: a stuck sheet looks like a short pass.
        for adf in [
            Some("ScannerAdfLoaded"),
            Some("ScannerAdfJam"),
            Some("Weird"),
            None,
        ] {
            assert!(fault(decide_end(
                Some(&status(adf, Some("Completed"))),
                JOB,
                3
            )));
        }
        // Aborted or Canceled: always a fault, even with an empty feeder.
        for state in ["Aborted", "Canceled"] {
            for adf in [Some("ScannerAdfEmpty"), Some("ScannerAdfJam"), None] {
                assert!(fault(decide_end(Some(&status(adf, Some(state))), JOB, 2)));
            }
        }
        // Processing or Pending: not an end.
        for state in ["Processing", "Pending"] {
            assert_eq!(
                decide_end(
                    Some(&status(Some("ScannerAdfProcessing"), Some(state))),
                    JOB,
                    2
                ),
                Retry
            );
        }
        // Not listed + empty feeder: clean with >= 1 page, exit 11 with none.
        assert_eq!(
            decide_end(Some(&status(Some("ScannerAdfEmpty"), None)), JOB, 4),
            Clean
        );
        assert_eq!(
            decide_end(Some(&status(Some("ScannerAdfEmpty"), None)), JOB, 0),
            Empty
        );
        // Not listed + anything else, or status unavailable: exit 12.
        for adf in [
            Some("ScannerAdfJam"),
            Some("ScannerAdfLoaded"),
            Some("???"),
            None,
        ] {
            assert!(fault(decide_end(Some(&status(adf, None)), JOB, 4)));
            assert!(fault(decide_end(Some(&status(adf, None)), JOB, 0)));
        }
        assert!(fault(decide_end(None, JOB, 4)));
        assert!(fault(decide_end(None, JOB, 0)));
    }

    #[test]
    fn every_documented_fault_state_is_a_fault() {
        for adf in [
            "ScannerAdfJam",
            "ScannerAdfMispick",
            "ScannerAdfHatchOpen",
            "ScannerAdfDoorOpen",
            "ScannerAdfDuplexPageTooShort",
            "ScannerAdfDuplexPageTooLong",
            "ScannerAdfMultipickDetected",
        ] {
            for job in [Some("Completed"), None] {
                assert!(
                    matches!(
                        decide_end(Some(&status(Some(adf), job)), JOB, 3),
                        EndDecision::Fault(_)
                    ),
                    "{adf} {job:?}"
                );
            }
        }
    }

    #[test]
    fn completed_with_empty_feeder_and_no_pages_is_exit_11() {
        assert_eq!(
            decide_end(
                Some(&status(Some("ScannerAdfEmpty"), Some("Completed"))),
                JOB,
                0
            ),
            EndDecision::Empty
        );
    }

    #[test]
    fn job_is_matched_by_uri_or_uuid_not_by_prefix() {
        let other = StatusInfo {
            adf_state: Some("ScannerAdfEmpty".into()),
            jobs: vec![JobInfo {
                uri: Some("/eSCL/ScanJobs/abcd".into()),
                uuid: None,
                state: Some("Aborted".into()),
            }],
        };
        // A different job (abcd) must not be mistaken for ours (abc): not listed.
        assert_eq!(decide_end(Some(&other), JOB, 2), EndDecision::Clean);
        let by_uuid = StatusInfo {
            adf_state: Some("ScannerAdfEmpty".into()),
            jobs: vec![JobInfo {
                uri: None,
                uuid: Some("abc".into()),
                state: Some("Aborted".into()),
            }],
        };
        assert!(matches!(
            decide_end(Some(&by_uuid), JOB, 2),
            EndDecision::Fault(_)
        ));
    }

    #[test]
    fn device_state_names_are_sanitised_in_messages() {
        let evil = status(Some("Jam\u{1b}[31m\nHACK"), Some("Completed"));
        match decide_end(Some(&evil), JOB, 1) {
            EndDecision::Fault(m) => assert!(!m.contains('\u{1b}') && !m.contains('\n')),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn base_urls_are_normalised() {
        let n = |s: &str| normalise_base_url(s).unwrap();
        assert_eq!(
            n("HTTP://Scanner.LOCAL:80/eSCL/"),
            "http://scanner.local/eSCL"
        );
        assert_eq!(
            n("http://100.64.0.7:8080/eSCL"),
            "http://100.64.0.7:8080/eSCL"
        );
        assert_eq!(
            n("https://printer.tail1234.ts.net:443"),
            "https://printer.tail1234.ts.net"
        );
        assert_eq!(n("http://[::1]:8080/rs"), "http://[::1]:8080/rs");
        for bad in [
            "",
            "ftp://x/eSCL",
            "scanner.local/eSCL",
            "http://u:p@host/eSCL",
            "/eSCL",
        ] {
            assert!(normalise_base_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn https_scanners_need_a_pinned_certificate() {
        let err =
            EsclScanner::new("https://scanner.local/eSCL", EsclOptions::default()).unwrap_err();
        assert!(matches!(&err, ScannerError::TlsPolicy(m) if m.contains("scanner trust")));
        assert_eq!(err.exit_code().as_u8(), 31);
        let pinned = EsclOptions {
            pinned_certificate: Some(Fingerprint::of_der(b"x")),
            ..EsclOptions::default()
        };
        assert!(EsclScanner::new("https://scanner.local/eSCL", pinned).is_ok());
    }

    #[test]
    fn location_must_be_same_origin() {
        let s = EsclScanner::new("http://scanner.local:8080/eSCL", EsclOptions::default()).unwrap();
        assert_eq!(
            s.job_url("/eSCL/ScanJobs/1").unwrap(),
            "http://scanner.local:8080/eSCL/ScanJobs/1"
        );
        assert_eq!(
            s.job_url("http://SCANNER.local:8080/eSCL/ScanJobs/1/")
                .unwrap(),
            "http://SCANNER.local:8080/eSCL/ScanJobs/1"
        );
        for bad in [
            "http://evil.example/eSCL/ScanJobs/1",
            "http://scanner.local/eSCL/ScanJobs/1",
            "https://scanner.local:8080/eSCL/ScanJobs/1",
            "http://scanner.local:8080@evil.example/x",
        ] {
            assert!(s.job_url(bad).is_err(), "{bad}");
        }
    }
}
