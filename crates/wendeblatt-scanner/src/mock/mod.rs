//! An in-process eSCL scanner for tests and manual development (ADR 0013).
//!
//! The mock is a real HTTP server on `127.0.0.1` (one thread per request, std
//! threads only) that speaks enough eSCL for the client: capabilities, status,
//! job creation, `NextDocument` and `DELETE`. Behaviour is **scripted** per job:
//! number and content of pages, a jam at page *k*, `503` busy, `404` versus `410`
//! at the end, a job that is not listed after the end, malformed or oversized XML,
//! slow pages and cancellation. Pages are generated JPEGs with a visible number;
//! see [`pages`].
//!
//! ```no_run
//! use wendeblatt_scanner::mock::{JobScript, MockScanner, Script};
//! let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 3, 5])]));
//! println!("{}", mock.url()); // http://127.0.0.1:PORT/eSCL
//! ```
//!
//! Run it standalone: `cargo run -p wendeblatt-scanner --features mock --example
//! mock-escl -- --pages 5`.

pub mod pages;
pub mod tls;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tiny_http::{Header, Method, Request, Response, Server};

/// How a job ends: the HTTP code of `NextDocument` and what `ScannerStatus` then
/// reports (ADR 0008 decision table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    /// `404` or `410`.
    pub code: u16,
    /// `JobState` of the job entry in `ScannerStatus`; `None` means the job is not
    /// listed any more.
    pub job_state: Option<String>,
    /// `AdfState`; `None` means the element is absent.
    pub adf_state: Option<String>,
}

impl End {
    fn new(code: u16, job_state: Option<&str>, adf_state: Option<&str>) -> Self {
        Self {
            code,
            job_state: job_state.map(str::to_string),
            adf_state: adf_state.map(str::to_string),
        }
    }

    /// `404`, job `Completed`, feeder empty: the clean end.
    pub fn clean() -> Self {
        Self::new(404, Some("Completed"), Some("ScannerAdfEmpty"))
    }

    /// Like [`End::clean`] but with `410`.
    pub fn clean_410() -> Self {
        Self::new(410, Some("Completed"), Some("ScannerAdfEmpty"))
    }

    /// `404`, job dropped from the status, feeder empty.
    pub fn clean_not_listed() -> Self {
        Self::new(404, None, Some("ScannerAdfEmpty"))
    }

    /// A jam: `404`, job `Aborted`, `ScannerAdfJam`.
    pub fn jam() -> Self {
        Self::new(404, Some("Aborted"), Some("ScannerAdfJam"))
    }

    /// A stuck sheet that looks like a short pass: job `Completed`, feeder
    /// `ScannerAdfJam`.
    pub fn jam_after_completed() -> Self {
        Self::new(404, Some("Completed"), Some("ScannerAdfJam"))
    }

    /// A job that was cancelled on the device.
    pub fn cancelled_on_device() -> Self {
        Self::new(404, Some("Canceled"), Some("ScannerAdfLoaded"))
    }

    /// Fully custom end.
    pub fn custom(code: u16, job_state: Option<&str>, adf_state: Option<&str>) -> Self {
        Self::new(code, job_state, adf_state)
    }
}

/// A scripted page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The number drawn on the page; the image width is `BASE_WIDTH + tag`.
    pub tag: u32,
    /// Render an all-white page.
    pub blank: bool,
    /// Serve bytes that are not a JPEG instead of the page (a faulty device).
    pub garbage: bool,
}

/// What `POST /ScanJobs` does for a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Create {
    /// `201` with a `Location`.
    Ok,
    /// `503` this many times, then `201`.
    BusyThenOk(u32),
    /// `503` forever.
    AlwaysBusy,
    /// `409`; `ScannerStatus` then reports this `AdfState` (empty feeder or other).
    Conflict(String),
    /// `201`, but with this `Location` (cross-origin test).
    ForeignLocation(String),
    /// `201` without a `Location` header.
    NoLocation,
}

/// The script of one job (one pass).
#[derive(Debug, Clone)]
pub struct JobScript {
    /// Pages in the order the feeder delivers them.
    pub pages: Vec<Page>,
    /// Behaviour of job creation.
    pub create: Create,
    /// Number of `503 not ready` answers before every page.
    pub not_ready: u32,
    /// Time every page takes.
    pub page_delay: Duration,
    /// Before serving the page at this 0-based index the job ends like this
    /// (a jam at page *k* is `fault = Some((k - 1, End::jam()))`).
    pub fault: Option<(usize, End)>,
    /// The end after the last page.
    pub end: End,
}

impl JobScript {
    /// A job delivering pages with these tags, then a clean end.
    pub fn numbered(tags: &[u32]) -> Self {
        Self {
            pages: tags
                .iter()
                .map(|&tag| Page {
                    tag,
                    blank: false,
                    garbage: false,
                })
                .collect(),
            create: Create::Ok,
            not_ready: 0,
            page_delay: Duration::ZERO,
            fault: None,
            end: End::clean(),
        }
    }

    /// An empty feeder: job creation succeeds, the first `NextDocument` ends the
    /// job with an empty feeder.
    pub fn empty_feeder() -> Self {
        Self::numbered(&[])
    }

    /// An empty feeder reported as `409` at job creation.
    pub fn empty_feeder_conflict() -> Self {
        Self {
            create: Create::Conflict("ScannerAdfEmpty".into()),
            ..Self::numbered(&[])
        }
    }

    /// Marks the page at `index` (0-based) as blank.
    #[must_use]
    pub fn with_blank(mut self, index: usize) -> Self {
        if let Some(p) = self.pages.get_mut(index) {
            p.blank = true;
        }
        self
    }

    /// Makes the page at `index` (0-based) a file that is not a JPEG.
    #[must_use]
    pub fn with_garbage(mut self, index: usize) -> Self {
        if let Some(p) = self.pages.get_mut(index) {
            p.garbage = true;
        }
        self
    }

    /// A jam before the page with 1-based number `k` is delivered.
    #[must_use]
    pub fn with_jam_at(mut self, k: usize) -> Self {
        self.fault = Some((k.saturating_sub(1), End::jam()));
        self
    }

    /// Sets the end after the last page.
    #[must_use]
    pub fn with_end(mut self, end: End) -> Self {
        self.end = end;
        self
    }

    /// Sets the creation behaviour.
    #[must_use]
    pub fn with_create(mut self, create: Create) -> Self {
        self.create = create;
        self
    }

    /// Sets `503` answers before every page.
    #[must_use]
    pub fn with_not_ready(mut self, n: u32) -> Self {
        self.not_ready = n;
        self
    }

    /// Sets the time every page takes.
    #[must_use]
    pub fn with_page_delay(mut self, d: Duration) -> Self {
        self.page_delay = d;
        self
    }
}

/// Server-wide settings and fault injection.
#[derive(Debug, Clone)]
pub struct MockOptions {
    /// Root path (the TXT record `rs`), without slashes.
    pub root: String,
    /// Resolutions in dpi advertised for the feeder.
    pub resolutions: Vec<u32>,
    /// Maximum feeder region in 1/300 inch.
    pub max_region: (u32, u32),
    /// Device UUID.
    pub uuid: String,
    /// `AdfState` reported before any job.
    pub initial_adf_state: String,
    /// Replace the capabilities body (malformed or oversized XML tests).
    pub capabilities_body: Option<String>,
    /// Replace the status response (`HTTP code`, body); used for malformed XML and
    /// failing status requests.
    pub status_override: Option<(u16, String)>,
    /// Advertise a feeder at all.
    pub has_feeder: bool,
    /// Scheme of the job `Location` the server returns (`https` behind a [`tls::TlsFront`]).
    pub location_scheme: String,
}

impl Default for MockOptions {
    fn default() -> Self {
        Self {
            root: "eSCL".into(),
            resolutions: vec![150, 200, 300, 600],
            max_region: (2550, 4200),
            uuid: "6d1f0c3e-0000-4000-8000-0123456789ab".into(),
            initial_adf_state: "ScannerAdfLoaded".into(),
            capabilities_body: None,
            status_override: None,
            has_feeder: true,
            location_scheme: "http".into(),
        }
    }
}

/// Everything the mock does: options plus the job scripts.
#[derive(Debug, Clone)]
pub struct Script {
    /// Server-wide settings.
    pub options: MockOptions,
    /// One script per job, in creation order.
    pub jobs: Vec<JobScript>,
    /// After the last script: `true` starts over, `false` repeats the last one.
    pub cycle: bool,
}

impl Script {
    /// A script with default options.
    pub fn new(jobs: Vec<JobScript>) -> Self {
        Self {
            options: MockOptions::default(),
            jobs,
            cycle: false,
        }
    }

    /// Replaces the options.
    #[must_use]
    pub fn with_options(mut self, options: MockOptions) -> Self {
        self.options = options;
        self
    }

    /// Cycle through the job scripts forever.
    #[must_use]
    pub fn cycling(mut self) -> Self {
        self.cycle = true;
        self
    }
}

/// One request the mock received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    /// HTTP method.
    pub method: String,
    /// Request path.
    pub path: String,
    /// Request body (the `ScanSettings` of a `POST`).
    pub body: String,
}

struct Job {
    script_index: usize,
    served: usize,
    not_ready_left: u32,
    cancelled: bool,
    ended: Option<End>,
}

struct State {
    script: Script,
    created: usize,
    busy_served: u32,
    /// `AdfState` reported after a `409` at creation, until the next job exists.
    conflict_adf: Option<String>,
    jobs: HashMap<String, Job>,
    latest: Option<String>,
    requests: Vec<RecordedRequest>,
}

struct Shared {
    state: Mutex<State>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A running mock scanner; the server stops when it is dropped.
pub struct MockScanner {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    addr: std::net::SocketAddr,
    root: String,
}

impl MockScanner {
    /// Starts the server on a free port of `127.0.0.1`.
    ///
    /// # Panics
    /// If no port can be bound; this is a test helper.
    pub fn start(script: Script) -> Self {
        Self::start_on(script, "127.0.0.1:0")
    }

    /// Starts the server on `addr` (`host:port`).
    ///
    /// # Panics
    /// If the address cannot be bound; this is a test and development helper.
    pub fn start_on(script: Script, addr: &str) -> Self {
        let server = Arc::new(Server::http(addr).expect("bind the mock scanner"));
        let bound = server
            .server_addr()
            .to_ip()
            .expect("the mock scanner listens on an IP socket");
        let root = script.options.root.clone();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                script,
                created: 0,
                busy_served: 0,
                conflict_adf: None,
                jobs: HashMap::new(),
                latest: None,
                requests: Vec::new(),
            }),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (Arc::clone(&shared), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match server.recv_timeout(Duration::from_millis(50)) {
                        Ok(Some(request)) => {
                            let shared = Arc::clone(&shared);
                            std::thread::spawn(move || handle(&shared, request));
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            shared,
            stop,
            thread: Some(thread),
            addr: bound,
            root,
        }
    }

    /// The base URL of the eSCL root, for example `http://127.0.0.1:41234/eSCL`.
    pub fn url(&self) -> String {
        format!("http://{}/{}", self.addr, self.root)
    }

    /// The `host:port` the server listens on.
    pub fn addr(&self) -> std::net::SocketAddr {
        self.addr
    }

    /// All requests received so far.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.shared.lock().requests.clone()
    }

    /// Number of `DELETE` requests received (cancelled jobs).
    pub fn delete_count(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.method == "DELETE")
            .count()
    }

    /// Number of jobs created so far.
    pub fn jobs_created(&self) -> usize {
        self.shared.lock().jobs.len()
    }
}

impl Drop for MockScanner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header is valid")
}

fn respond(request: Request, code: u16, content_type: &str, body: Vec<u8>) {
    let response = Response::from_data(body)
        .with_status_code(code)
        .with_header(header("Content-Type", content_type));
    let _ = request.respond(response);
}

fn respond_empty(request: Request, code: u16) {
    let _ = request.respond(Response::empty(code));
}

fn handle(shared: &Shared, mut request: Request) {
    let method = request.method().clone();
    let path = request.url().split('?').next().unwrap_or("").to_string();
    let host = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str().to_string());
    let mut body = String::new();
    if method == Method::Post {
        let _ = request.as_reader().take(1 << 20).read_to_string(&mut body);
    }
    let root = {
        let mut st = shared.lock();
        st.requests.push(RecordedRequest {
            method: method.as_str().to_string(),
            path: path.clone(),
            body: body.clone(),
        });
        st.script.options.root.clone()
    };
    let prefix = format!("/{root}/");
    let Some(rest) = path.strip_prefix(&prefix) else {
        return respond_empty(request, 404);
    };
    let segments: Vec<&str> = rest.split('/').collect();
    match (&method, segments.as_slice()) {
        (Method::Get, ["ScannerCapabilities"]) => capabilities(shared, request),
        (Method::Get, ["ScannerStatus"]) => status(shared, request),
        (Method::Post, ["ScanJobs"]) => create_job(shared, request, &body, host.as_deref()),
        (Method::Get, ["ScanJobs", id, "NextDocument"]) => next_document(shared, request, id),
        (Method::Delete, ["ScanJobs", id]) => delete_job(shared, request, id),
        _ => respond_empty(request, 404),
    }
}

fn xml_response(request: Request, code: u16, body: String) {
    respond(request, code, "text/xml", body.into_bytes());
}

fn capabilities(shared: &Shared, request: Request) {
    let o = shared.lock().script.options.clone();
    if let Some(body) = o.capabilities_body {
        return xml_response(request, 200, body);
    }
    let mut resolutions = String::new();
    for r in &o.resolutions {
        let _ = write!(
            resolutions,
            "<scan:DiscreteResolution><scan:XResolution>{r}</scan:XResolution>\
             <scan:YResolution>{r}</scan:YResolution></scan:DiscreteResolution>"
        );
    }
    let adf = if o.has_feeder {
        format!(
            "<scan:Adf><scan:AdfSimplexInputCaps>\
             <scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>{w}</scan:MaxWidth>\
             <scan:MinHeight>16</scan:MinHeight><scan:MaxHeight>{h}</scan:MaxHeight>\
             <scan:SettingProfiles><scan:SettingProfile>\
             <scan:ColorModes><scan:ColorMode>Grayscale8</scan:ColorMode>\
             <scan:ColorMode>RGB24</scan:ColorMode></scan:ColorModes>\
             <scan:DocumentFormats><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>\
             </scan:DocumentFormats>\
             <scan:SupportedResolutions><scan:DiscreteResolutions>{resolutions}\
             </scan:DiscreteResolutions></scan:SupportedResolutions>\
             </scan:SettingProfile></scan:SettingProfiles>\
             </scan:AdfSimplexInputCaps></scan:Adf>",
            w = o.max_region.0,
            h = o.max_region.1
        )
    } else {
        String::new()
    };
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScannerCapabilities xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
         xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\
         <pwg:Version>2.6</pwg:Version><pwg:MakeAndModel>Wendeblatt Mock Scanner</pwg:MakeAndModel>\
         <scan:UUID>{uuid}</scan:UUID>{adf}</scan:ScannerCapabilities>",
        uuid = o.uuid
    );
    xml_response(request, 200, body);
}

fn status(shared: &Shared, request: Request) {
    let body = {
        let st = shared.lock();
        if let Some((code, body)) = &st.script.options.status_override {
            Err((*code, body.clone()))
        } else {
            Ok(status_xml(&st))
        }
    };
    match body {
        Ok(xml) => xml_response(request, 200, xml),
        Err((code, body)) => xml_response(request, code, body),
    }
}

fn script_for(st: &State, index: usize) -> &JobScript {
    let jobs = &st.script.jobs;
    let i = if st.script.cycle {
        index % jobs.len()
    } else {
        index.min(jobs.len() - 1)
    };
    &jobs[i]
}

fn status_xml(st: &State) -> String {
    // AdfState: a creation conflict wins until the next job exists, else the latest
    // job's end, else the initial state.
    let latest = st.latest.as_ref().and_then(|id| st.jobs.get(id));
    let adf: Option<String> = match (&st.conflict_adf, latest) {
        (Some(adf), _) => Some(adf.clone()),
        (None, Some(job)) => match &job.ended {
            Some(end) => end.adf_state.clone(),
            None => Some("ScannerAdfProcessing".to_string()),
        },
        _ => Some(st.script.options.initial_adf_state.clone()),
    };
    let mut jobs = String::new();
    for (id, job) in &st.jobs {
        let state = match &job.ended {
            None => Some("Processing".to_string()),
            Some(end) => end.job_state.clone(),
        };
        if let Some(state) = state {
            let _ = write!(
                jobs,
                "<scan:JobInfo><pwg:JobUri>/{root}/ScanJobs/{id}</pwg:JobUri>\
                 <pwg:JobUuid>{id}</pwg:JobUuid><pwg:JobState>{state}</pwg:JobState></scan:JobInfo>",
                root = st.script.options.root
            );
        }
    }
    let adf_xml = adf.map_or_else(String::new, |a| {
        format!("<scan:AdfState>{a}</scan:AdfState>")
    });
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScannerStatus xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
         xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\
         <pwg:Version>2.6</pwg:Version><pwg:State>Idle</pwg:State>{adf_xml}\
         <scan:Jobs>{jobs}</scan:Jobs></scan:ScannerStatus>"
    )
}

fn create_job(shared: &Shared, request: Request, body: &str, host: Option<&str>) {
    enum Outcome {
        Status(u16),
        Created { location: Option<String> },
    }
    let outcome = {
        let mut st = shared.lock();
        if st.script.jobs.is_empty() || !body.contains("<pwg:InputSource>Feeder<") {
            Outcome::Status(if st.script.jobs.is_empty() { 409 } else { 400 })
        } else {
            let script = script_for(&st, st.created).clone();
            match script.create {
                Create::AlwaysBusy => Outcome::Status(503),
                Create::Conflict(adf) => {
                    // One-shot: the next attempt uses the next script.
                    st.created += 1;
                    st.conflict_adf = Some(adf);
                    Outcome::Status(409)
                }
                Create::BusyThenOk(n) if st.busy_served < n => {
                    st.busy_served += 1;
                    Outcome::Status(503)
                }
                create => {
                    let index = st.created;
                    st.created += 1;
                    st.busy_served = 0;
                    st.conflict_adf = None;
                    let id = format!("{:08x}-0000-4000-8000-{:012x}", 0xe5c1_0000 + index, index);
                    st.jobs.insert(
                        id.clone(),
                        Job {
                            script_index: index,
                            served: 0,
                            not_ready_left: script.not_ready,
                            cancelled: false,
                            ended: None,
                        },
                    );
                    st.latest = Some(id.clone());
                    let location = match create {
                        Create::ForeignLocation(url) => Some(url),
                        Create::NoLocation => None,
                        _ => {
                            let authority = host.unwrap_or("127.0.0.1");
                            Some(format!(
                                "{}://{authority}/{}/ScanJobs/{id}",
                                st.script.options.location_scheme, st.script.options.root
                            ))
                        }
                    };
                    Outcome::Created { location }
                }
            }
        }
    };
    match outcome {
        Outcome::Status(code) => respond_empty(request, code),
        Outcome::Created { location } => {
            let mut response = Response::empty(201);
            if let Some(location) = location {
                response = response.with_header(header("Location", &location));
            }
            let _ = request.respond(response);
        }
    }
}

fn next_document(shared: &Shared, request: Request, id: &str) {
    enum Action {
        Status(u16),
        Page(Page, Duration),
    }
    let action = {
        let mut st = shared.lock();
        let Some(job) = st.jobs.get(id) else {
            drop(st);
            return respond_empty(request, 404);
        };
        let script = script_for(&st, job.script_index).clone();
        let job = st.jobs.get_mut(id).expect("job exists");
        if job.cancelled {
            Action::Status(404)
        } else if let Some(end) = &job.ended {
            Action::Status(end.code)
        } else if job.not_ready_left > 0 {
            job.not_ready_left -= 1;
            Action::Status(503)
        } else if let Some((at, end)) = script.fault.as_ref().filter(|(at, _)| *at == job.served) {
            let _ = at;
            job.ended = Some(end.clone());
            Action::Status(end.code)
        } else if job.served >= script.pages.len() {
            job.ended = Some(script.end.clone());
            Action::Status(script.end.code)
        } else {
            let page = script.pages[job.served];
            job.served += 1;
            job.not_ready_left = script.not_ready;
            Action::Page(page, script.page_delay)
        }
    };
    match action {
        Action::Status(code) => respond_empty(request, code),
        Action::Page(page, delay) => {
            // Take the page's time in slices so a DELETE wakes the request.
            let end = Instant::now() + delay;
            while Instant::now() < end {
                let cancelled = shared.lock().jobs.get(id).is_some_and(|j| j.cancelled);
                if cancelled {
                    return respond_empty(request, 404);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            respond(
                request,
                200,
                "image/jpeg",
                if page.garbage {
                    b"this is not a JPEG".to_vec()
                } else {
                    pages::render_page(page.tag, page.blank)
                },
            );
        }
    }
}

fn delete_job(shared: &Shared, request: Request, id: &str) {
    let found = {
        let mut st = shared.lock();
        match st.jobs.get_mut(id) {
            Some(job) => {
                job.cancelled = true;
                if job.ended.is_none() {
                    job.ended = Some(End::cancelled_on_device());
                }
                true
            }
            None => false,
        }
    };
    respond_empty(request, if found { 200 } else { 404 });
}
