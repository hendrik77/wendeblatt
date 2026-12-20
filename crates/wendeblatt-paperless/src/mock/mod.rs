//! An in-process Paperless-ngx server for tests and development (ADR 0013).
//!
//! A small HTTP/1.1 server on `127.0.0.1`, optionally behind TLS (`rustls`), with
//! **scripted** behaviour: a good upload, `401`, `403`, `413`, any other status, a
//! redirect, a dropped connection, a slow answer; tasks that succeed, fail, are
//! duplicates, take several polls or never finish; paginated correspondents, document
//! types and tags with a pagination link that can point to another origin.
//!
//! The mock holds the expected token only to compare it; the requests it records say
//! whether the token was right (`authorized`), never what it was.
//!
//! The API shapes follow Paperless-ngx 2.x with REST API version 9 (checked against
//! the sources, ADR 0010).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

pub mod pki;

const MAX_BODY: usize = 256 * 1024 * 1024;

/// What `POST /api/documents/post_document/` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadBehavior {
    /// `200` with a task ID.
    Accept,
    /// This status (for example `403`, `413`, `500`), with a short body.
    Status(u16),
    /// A redirect with this status and `Location`.
    Redirect {
        /// `301`, `302`, `307` or `308`.
        status: u16,
        /// The `Location` header.
        location: String,
    },
    /// Read the request, then close the connection without an answer.
    Hangup,
    /// Wait this long, then accept.
    Delay(Duration),
}

/// What the task endpoint reports for an uploaded document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskBehavior {
    /// `SUCCESS` with this document.
    Success {
        /// The created document.
        document_id: u64,
    },
    /// `FAILURE` with this message.
    Failure(String),
    /// `FAILURE`, "It is a duplicate of ... (#N)".
    Duplicate {
        /// The existing document.
        of: u64,
    },
    /// `STARTED` for this many polls, then `SUCCESS`.
    SuccessAfter {
        /// Number of polls that still see the task running.
        pending_polls: u32,
        /// The created document.
        document_id: u64,
    },
    /// `STARTED` forever.
    Pending,
    /// The task list is empty (the server does not know the task yet).
    Unknown,
    /// A `SUCCESS` for a different task (a server or proxy that ignores the filter).
    OtherTask {
        /// The document of that other task.
        document_id: u64,
    },
}

/// The taxonomy the mock serves.
#[derive(Debug, Clone, Default)]
pub struct TaxonomyScript {
    /// Correspondents (id, name).
    pub correspondents: Vec<(u64, String)>,
    /// Document types.
    pub document_types: Vec<(u64, String)>,
    /// Tags.
    pub tags: Vec<(u64, String)>,
    /// Items per page (0 means everything on one page).
    pub page_size: usize,
    /// Answer `403` for every list.
    pub forbidden: bool,
    /// Origin to put in `next` links instead of the one the request came to.
    pub next_origin: Option<String>,
}

/// The whole script of a mock server.
#[derive(Debug, Clone)]
pub struct Script {
    /// The token the server accepts (`Authorization: Token <token>`).
    pub token: String,
    /// API versions the server accepts in `Accept: ...; version=N`.
    pub api_versions: Vec<u8>,
    /// `X-Version` header.
    pub server_version: String,
    /// User name reported by `ui_settings`.
    pub username: String,
    /// Upload behaviour.
    pub upload: UploadBehavior,
    /// Task behaviour.
    pub task: TaskBehavior,
    /// Taxonomy.
    pub taxonomy: TaxonomyScript,
    /// Documents a 3.x server lists as `duplicate_documents` of any document.
    pub duplicate_documents: Vec<u64>,
    /// Answer `403` on `/api/ui_settings/` (an account without UI permissions).
    pub ui_settings_forbidden: bool,
    /// Answer an upload that names a correspondent, document type or tag ID that is not
    /// in the taxonomy with `400` (as Paperless does for an unknown primary key).
    pub reject_unknown_ids: bool,
}

impl Script {
    /// A server that accepts `token`, takes every upload and finishes the task at once.
    pub fn new(token: &str) -> Self {
        Self {
            token: token.to_string(),
            api_versions: vec![9, 10],
            server_version: "2.20.5-mock".into(),
            username: "mock-user".into(),
            upload: UploadBehavior::Accept,
            task: TaskBehavior::Success { document_id: 42 },
            taxonomy: TaxonomyScript::default(),
            duplicate_documents: Vec::new(),
            ui_settings_forbidden: false,
            reject_unknown_ids: false,
        }
    }
}

/// A file part of a recorded upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePart {
    /// Form field name.
    pub field: String,
    /// File name as sent.
    pub filename: String,
    /// Size in bytes.
    pub len: usize,
    /// Starts with `%PDF`.
    pub is_pdf: bool,
}

/// One request the mock saw.
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    /// HTTP method.
    pub method: String,
    /// Path and query.
    pub path: String,
    /// Whether the `Authorization` header carried the expected token.
    pub authorized: bool,
    /// The `Accept` header.
    pub accept: Option<String>,
    /// The `Content-Length`, if sent.
    pub content_length: Option<u64>,
    /// The body used chunked transfer encoding.
    pub chunked: bool,
    /// Text fields of a multipart body, in order.
    pub fields: Vec<(String, String)>,
    /// The file part of a multipart body.
    pub file: Option<FilePart>,
}

impl RecordedRequest {
    /// Values of a multipart text field.
    pub fn field(&self, name: &str) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

/// A server certificate chain and key (DER) for [`MockPaperless::start_tls`].
pub struct TlsIdentity {
    /// Certificate chain, leaf first.
    pub cert_chain_der: Vec<Vec<u8>>,
    /// Private key, PKCS#8 DER.
    pub key_der: Vec<u8>,
}

struct Shared {
    script: Mutex<Script>,
    requests: Mutex<Vec<RecordedRequest>>,
    polls: Mutex<HashMap<String, u32>>,
    uploads: Mutex<u64>,
}

/// A running mock server; it stops when dropped.
pub struct MockPaperless {
    addr: SocketAddr,
    tls: bool,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MockPaperless {
    /// Starts a plain-HTTP server on a free port.
    pub fn start(script: Script) -> Self {
        Self::spawn(script, None)
    }

    /// Starts an HTTPS server with this certificate.
    pub fn start_tls(script: Script, identity: &TlsIdentity) -> Self {
        let certs = identity
            .cert_chain_der
            .iter()
            .map(|c| rustls::pki_types::CertificateDer::from(c.clone()))
            .collect();
        let key = rustls::pki_types::PrivateKeyDer::try_from(identity.key_der.clone())
            .expect("a PKCS#8 key");
        #[allow(deprecated)] // the same ring provider the client uses
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("a usable certificate and key");
        Self::spawn(script, Some(Arc::new(config)))
    }

    fn spawn(script: Script, tls: Option<Arc<rustls::ServerConfig>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the mock Paperless");
        listener
            .set_nonblocking(true)
            .expect("non-blocking listener");
        let addr = listener.local_addr().expect("local address");
        let shared = Arc::new(Shared {
            script: Mutex::new(script),
            requests: Mutex::new(Vec::new()),
            polls: Mutex::new(HashMap::new()),
            uploads: Mutex::new(0),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let is_tls = tls.is_some();
        let thread = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (shared, tls) = (shared.clone(), tls.clone());
                            std::thread::spawn(move || serve_connection(stream, &shared, tls));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            })
        };
        Self {
            addr,
            tls: is_tls,
            shared,
            stop,
            thread: Some(thread),
        }
    }

    /// The base URL: `http://127.0.0.1:PORT` or `https://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!(
            "{}://127.0.0.1:{}",
            if self.tls { "https" } else { "http" },
            self.addr.port()
        )
    }

    /// The port.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Changes the script while the server runs.
    pub fn update(&self, change: impl FnOnce(&mut Script)) {
        change(&mut lock(&self.shared.script));
    }

    /// Everything the server received so far.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        lock(&self.shared.requests).clone()
    }

    /// The recorded uploads (`POST .../post_document/`).
    pub fn uploads(&self) -> Vec<RecordedRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.method == "POST" && r.path.starts_with("/api/documents/post_document/"))
            .collect()
    }
}

impl Drop for MockPaperless {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ---- connection handling --------------------------------------------------------

struct Request {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    chunked: bool,
}

fn serve_connection(stream: TcpStream, shared: &Shared, tls: Option<Arc<rustls::ServerConfig>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    match tls {
        None => {
            let mut stream = stream;
            handle(&mut stream, shared, false);
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        Some(config) => {
            let Ok(conn) = rustls::ServerConnection::new(config) else {
                return;
            };
            let mut stream = rustls::StreamOwned::new(conn, stream);
            handle(&mut stream, shared, true);
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
    }
}

fn handle<S: Read + Write>(stream: &mut S, shared: &Shared, tls: bool) {
    let Some(request) = read_request(stream) else {
        return;
    };
    let Some(response) = route(&request, shared, tls) else {
        return; // hang up
    };
    let _ = stream.write_all(&response);
    let _ = stream.flush();
}

fn read_request<S: Read>(stream: &mut S) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        reader.read_line(&mut line).ok()?;
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        let (k, v) = trimmed.split_once(':')?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    let chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let mut body = Vec::new();
    if chunked {
        loop {
            line.clear();
            reader.read_line(&mut line).ok()?;
            let size = usize::from_str_radix(line.trim().split(';').next()?, 16).ok()?;
            if size == 0 {
                line.clear();
                let _ = reader.read_line(&mut line);
                break;
            }
            if body.len() + size > MAX_BODY {
                return None;
            }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..]).ok()?;
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).ok()?;
        }
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
    {
        if len > MAX_BODY {
            return None;
        }
        body.resize(len, 0);
        reader.read_exact(&mut body).ok()?;
    }
    Some(Request {
        method,
        target,
        headers,
        body,
        chunked,
    })
}

fn http_response(status: u16, extra: &[(&str, String)], body: &str) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        406 => "Not Acceptable",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Status",
    };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        let _ = write!(out, "{k}: {v}\r\n");
    }
    out.push_str("\r\n");
    out.push_str(body);
    out.into_bytes()
}

fn version_of(accept: &str) -> Option<u8> {
    accept
        .split(';')
        .filter_map(|p| p.trim().strip_prefix("version="))
        .find_map(|v| v.trim().parse().ok())
}

fn route(req: &Request, shared: &Shared, tls: bool) -> Option<Vec<u8>> {
    let script = lock(&shared.script).clone();
    let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));
    let authorized = req
        .headers
        .get("authorization")
        .is_some_and(|v| *v == format!("Token {}", script.token));
    let accept = req.headers.get("accept").cloned();
    let mut recorded = RecordedRequest {
        method: req.method.clone(),
        path: req.target.clone(),
        authorized,
        accept: accept.clone(),
        content_length: req
            .headers
            .get("content-length")
            .and_then(|v| v.parse().ok()),
        chunked: req.chunked,
        fields: Vec::new(),
        file: None,
    };
    if req.method == "POST" {
        parse_multipart(req, &mut recorded);
    }
    let unknown_id = script.reject_unknown_ids && has_unknown_id(&script, &recorded);
    lock(&shared.requests).push(recorded);

    if !path.starts_with("/api/") {
        return Some(http_response(404, &[], "{\"detail\":\"Not found.\"}"));
    }
    let version = accept.as_deref().and_then(version_of);
    if let Some(v) = version
        && !script.api_versions.contains(&v)
    {
        return Some(http_response(
            406,
            &[],
            "{\"detail\":\"Invalid version in \\\"Accept\\\" header.\"}",
        ));
    }
    if !authorized {
        return Some(http_response(401, &[], "{\"detail\":\"Invalid token.\"}"));
    }
    let headers = [
        ("X-Api-Version", version.unwrap_or(10).to_string()),
        ("X-Version", script.server_version.clone()),
    ];
    match (req.method.as_str(), path) {
        ("GET", "/api/ui_settings/") if script.ui_settings_forbidden => Some(http_response(
            403,
            &headers,
            "{\"detail\":\"You do not have permission to perform this action.\"}",
        )),
        ("GET", "/api/profile/") => Some(http_response(
            200,
            &headers,
            &json!({"email": "", "first_name": "", "last_name": "", "auth_token": "mock-profile-token"})
                .to_string(),
        )),
        ("GET", "/api/ui_settings/") => Some(http_response(
            200,
            &headers,
            &json!({"user": {"id": 2, "username": script.username}, "settings": {}}).to_string(),
        )),
        ("POST", "/api/documents/post_document/") if unknown_id => Some(http_response(
            400,
            &headers,
            "{\"tags\":[\"Invalid pk - object does not exist.\"]}",
        )),
        ("POST", "/api/documents/post_document/") => upload(&script, shared, &headers),
        ("GET", "/api/tasks/") => Some(task(&script, shared, query, &headers)),
        ("GET", p) if p.starts_with("/api/documents/") && p.len() > "/api/documents/".len() => {
            let id: u64 = p
                .trim_start_matches("/api/documents/")
                .trim_end_matches('/')
                .parse()
                .unwrap_or(0);
            let dups: Vec<Value> = script
                .duplicate_documents
                .iter()
                .map(|d| json!({"id": d, "title": "Mock document", "deleted_at": null}))
                .collect();
            Some(http_response(
                200,
                &headers,
                &json!({"id": id, "duplicate_documents": dups}).to_string(),
            ))
        }
        ("GET", p) if p.starts_with("/api/") => {
            Some(taxonomy(&script, req, p, query, tls, &headers))
        }
        _ => Some(http_response(404, &[], "{\"detail\":\"Not found.\"}")),
    }
}

fn has_unknown_id(script: &Script, req: &RecordedRequest) -> bool {
    let t = &script.taxonomy;
    let unknown = |field: &str, items: &[(u64, String)]| {
        req.field(field).iter().any(|v| {
            v.parse::<u64>()
                .is_ok_and(|id| items.iter().all(|(i, _)| *i != id))
        })
    };
    unknown("correspondent", &t.correspondents)
        || unknown("document_type", &t.document_types)
        || unknown("tags", &t.tags)
}

fn upload(script: &Script, shared: &Shared, headers: &[(&str, String)]) -> Option<Vec<u8>> {
    let accept = |shared: &Shared| {
        let mut n = lock(&shared.uploads);
        *n += 1;
        let id = format!("6f1c5a4e-9a1b-4c3d-8e2f-{:012x}", *n);
        lock(&shared.polls).insert(id.clone(), 0);
        http_response(200, headers, &Value::String(id).to_string())
    };
    match &script.upload {
        UploadBehavior::Accept => Some(accept(shared)),
        UploadBehavior::Delay(d) => {
            std::thread::sleep(*d);
            Some(accept(shared))
        }
        UploadBehavior::Status(s) => Some(http_response(
            *s,
            &[],
            &json!({"detail": format!("scripted status {s}")}).to_string(),
        )),
        UploadBehavior::Redirect { status, location } => Some(http_response(
            *status,
            &[("Location", location.clone())],
            "",
        )),
        UploadBehavior::Hangup => None,
    }
}

fn task(script: &Script, shared: &Shared, query: &str, headers: &[(&str, String)]) -> Vec<u8> {
    let id = query
        .split('&')
        .find_map(|p| p.strip_prefix("task_id="))
        .unwrap_or("")
        .to_string();
    let poll = {
        let mut polls = lock(&shared.polls);
        let n = polls.entry(id.clone()).or_insert(0);
        *n += 1;
        *n
    };
    let entry = |status: &str, result: Option<String>, related: Option<u64>| {
        json!([{
            "id": 1,
            "task_id": id,
            "task_name": "consume_file",
            "task_file_name": "scan.pdf",
            "status": status,
            "result": result,
            "related_document": related.map(|r| r.to_string()),
        }])
    };
    let success = |doc: u64| {
        entry(
            "SUCCESS",
            Some(format!("Success. New document id {doc} created")),
            Some(doc),
        )
    };
    let body = match &script.task {
        TaskBehavior::Success { document_id } => success(*document_id),
        TaskBehavior::Failure(message) => entry("FAILURE", Some(message.clone()), None),
        TaskBehavior::Duplicate { of } => entry(
            "FAILURE",
            Some(format!(
                "scan.pdf: Not consuming scan.pdf: It is a duplicate of Mock document (#{of})."
            )),
            Some(*of),
        ),
        TaskBehavior::SuccessAfter {
            pending_polls,
            document_id,
        } => {
            if poll > *pending_polls {
                success(*document_id)
            } else {
                entry("STARTED", None, None)
            }
        }
        TaskBehavior::Pending => entry("STARTED", None, None),
        TaskBehavior::Unknown => json!([]),
        TaskBehavior::OtherTask { document_id } => {
            let mut v = success(*document_id);
            v[0]["task_id"] = json!("ffffffff-ffff-4fff-8fff-ffffffffffff");
            v
        }
    };
    http_response(200, headers, &body.to_string())
}

fn taxonomy(
    script: &Script,
    req: &Request,
    path: &str,
    query: &str,
    tls: bool,
    headers: &[(&str, String)],
) -> Vec<u8> {
    let t = &script.taxonomy;
    let (name, items) = match path {
        "/api/correspondents/" => ("correspondents", &t.correspondents),
        "/api/document_types/" => ("document_types", &t.document_types),
        "/api/tags/" => ("tags", &t.tags),
        _ => return http_response(404, &[], "{\"detail\":\"Not found.\"}"),
    };
    if t.forbidden {
        return http_response(
            403,
            &[],
            "{\"detail\":\"You do not have permission to perform this action.\"}",
        );
    }
    let page: usize = query
        .split('&')
        .find_map(|p| p.strip_prefix("page="))
        .and_then(|p| p.parse().ok())
        .unwrap_or(1)
        .max(1);
    let size = if t.page_size == 0 {
        items.len().max(1)
    } else {
        t.page_size
    };
    let start = (page - 1) * size;
    let slice: Vec<Value> = items
        .iter()
        .skip(start)
        .take(size)
        .map(|(id, n)| json!({"id": id, "name": n, "slug": n.to_lowercase()}))
        .collect();
    let next = (start + size < items.len()).then(|| {
        let origin = t.next_origin.clone().unwrap_or_else(|| {
            format!(
                "{}://{}",
                if tls { "https" } else { "http" },
                req.headers.get("host").cloned().unwrap_or_default()
            )
        });
        format!("{origin}/api/{name}/?page={}&page_size=100", page + 1)
    });
    http_response(
        200,
        headers,
        &json!({"count": items.len(), "next": next, "previous": null, "all": [], "results": slice})
            .to_string(),
    )
}

// ---- multipart parsing ---------------------------------------------------------------

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn parse_multipart(req: &Request, out: &mut RecordedRequest) {
    let Some(content_type) = req.headers.get("content-type") else {
        return;
    };
    let Some(boundary) = content_type.split("boundary=").nth(1) else {
        return;
    };
    let delimiter = format!("--{boundary}").into_bytes();
    let body = &req.body;
    let mut pos = 0;
    while let Some(start) = find(body, &delimiter, pos) {
        let after = start + delimiter.len();
        if body.get(after..after + 2) == Some(b"--") {
            break;
        }
        let Some(head_end) = find(body, b"\r\n\r\n", after) else {
            break;
        };
        let head = String::from_utf8_lossy(&body[after..head_end]).to_string();
        let content_start = head_end + 4;
        let Some(next) = find(body, &delimiter, content_start) else {
            break;
        };
        // The content ends with CRLF before the next delimiter.
        let content = &body[content_start..next.saturating_sub(2).max(content_start)];
        let name = disposition_param(&head, "name");
        match (name, disposition_param(&head, "filename")) {
            (Some(field), Some(filename)) => {
                out.file = Some(FilePart {
                    field,
                    filename,
                    len: content.len(),
                    is_pdf: content.starts_with(b"%PDF"),
                });
            }
            (Some(field), None) => out
                .fields
                .push((field, String::from_utf8_lossy(content).to_string())),
            _ => {}
        }
        pos = next;
    }
}

fn disposition_param(head: &str, key: &str) -> Option<String> {
    let marker = format!("{key}=\"");
    // `name="` must not match inside `filename="`.
    let mut from = 0;
    while let Some(i) = head[from..].find(&marker) {
        let at = from + i;
        let preceded_by_word = head[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        if !preceded_by_word {
            let rest = &head[at + marker.len()..];
            return rest.split('"').next().map(str::to_string);
        }
        from = at + marker.len();
    }
    None
}
