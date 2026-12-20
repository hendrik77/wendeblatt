//! The blocking HTTPS client for the Paperless-ngx API (spec 8, 10.2, ADR 0010).
//!
//! Security properties, all enforced here and covered by tests:
//!
//! * TLS through `rustls` with the platform verifier; an optional per-server PEM
//!   (`ca_file`) is trusted instead, for that server only. There is no way to turn
//!   verification off.
//! * `http://` only with `allow_insecure_http = true` (exit 31 otherwise).
//! * Redirects are never followed, on any status: the token must not leave the server
//!   the user configured. A redirect is reported (exit 31).
//! * Environment proxy settings are ignored.
//! * The token is sent only as `Authorization: Token <token>`, in a header value marked
//!   sensitive; it is never part of a URL, a message or a log line.
//! * Response bodies are read with a size limit.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::http::HeaderValue;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, TlsProvider, parse_pem};
use ureq::{Agent, SendBody};
use wendeblatt_core::Secret;
use wendeblatt_core::config::ServerConfig;
use wendeblatt_core::text::printable;
use zeroize::Zeroizing;

use crate::baseurl::BaseUrl;
use crate::error::{PaperlessError, RedirectKind, Result};
use crate::multipart::Multipart;
use crate::task::{TaskState, parse_task_response_for};
use crate::taxonomy::{Item, Kind, Taxonomy};

/// The pinned REST API version (spec 8, ADR 0010): supported by Paperless-ngx 2.16
/// and every 3.x release.
pub const API_VERSION: u8 = 9;

/// Largest JSON answer accepted.
const MAX_JSON_BYTES: u64 = 8 * 1024 * 1024;
/// Largest `ca_file`.
const MAX_CA_BYTES: u64 = 1024 * 1024;
/// Pages of one taxonomy list read at most (with 100 items per page).
const MAX_TAXONOMY_PAGES: usize = 500;

/// Timeouts of the client.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// TCP connect timeout.
    pub connect_timeout: Duration,
    /// Timeout of one ordinary request.
    pub request_timeout: Duration,
    /// Timeout of the whole upload request.
    pub upload_timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            upload_timeout: Duration::from_secs(600),
        }
    }
}

/// How `wait_for_task` polls.
#[derive(Debug, Clone)]
pub struct PollOptions {
    /// Give up after this long (default 120 s, spec 8).
    pub timeout: Duration,
    /// First pause between polls; doubles up to `max_interval`.
    pub initial: Duration,
    /// Longest pause between polls.
    pub max_interval: Duration,
}

impl Default for PollOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            initial: Duration::from_millis(500),
            max_interval: Duration::from_secs(5),
        }
    }
}

/// Metadata for an upload. Every field is optional.
#[derive(Debug, Clone, Default)]
pub struct UploadMeta {
    /// Document title.
    pub title: Option<String>,
    /// Creation date (`YYYY-MM-DD` or RFC 3339), passed through.
    pub created: Option<String>,
    /// Correspondent ID.
    pub correspondent: Option<u64>,
    /// Document type ID.
    pub document_type: Option<u64>,
    /// Tag IDs.
    pub tags: Vec<u64>,
    /// File name sent to the server (reduced to safe ASCII).
    pub filename: String,
}

/// What the connection test learned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    /// `X-Api-Version` of the answer.
    pub api_version: Option<String>,
    /// `X-Version`: the Paperless-ngx release.
    pub server_version: Option<String>,
    /// The user name the token belongs to.
    pub username: Option<String>,
}

/// A finished task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDone {
    /// The created document, if the server said.
    pub document_id: Option<u64>,
}

struct Reply {
    body: Vec<u8>,
    api_version: Option<String>,
    server_version: Option<String>,
}

/// A client for one server.
pub struct PaperlessClient {
    agent: Agent,
    base: BaseUrl,
    token: Option<Secret>,
    opts: ClientOptions,
}

impl std::fmt::Debug for PaperlessClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaperlessClient")
            .field("base", &self.base.as_string())
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

impl PaperlessClient {
    /// Creates a client for `server`. `token` may be `None` for a probe that only
    /// checks reachability and TLS (`doctor`).
    ///
    /// # Errors
    /// [`PaperlessError::Url`], [`PaperlessError::InsecureHttp`] (plain `http://`
    /// without the opt-in), [`PaperlessError::CaFile`].
    pub fn new(server: &ServerConfig, token: Option<Secret>, opts: ClientOptions) -> Result<Self> {
        let base = BaseUrl::parse(&server.url)?;
        if !base.is_https() && !server.allow_insecure_http {
            return Err(PaperlessError::InsecureHttp);
        }
        let agent = build_agent(&base, server, &opts)?;
        Ok(Self {
            agent,
            base,
            token,
            opts,
        })
    }

    /// The normalised base URL.
    pub fn base(&self) -> &BaseUrl {
        &self.base
    }

    // ---- requests ---------------------------------------------------------------

    fn authorization(&self) -> Option<HeaderValue> {
        let token = self.token.as_ref()?;
        let text = Zeroizing::new(format!("Token {}", token.expose()));
        // A token with characters that cannot be in a header is useless anyway.
        let mut value = HeaderValue::from_str(&text).ok()?;
        value.set_sensitive(true);
        Some(value)
    }

    fn accept() -> String {
        format!("application/json; version={API_VERSION}")
    }

    fn get(&self, path_and_query: &str) -> Result<Reply> {
        let url = self.base.api_url(path_and_query);
        let mut request = self
            .agent
            .get(&url)
            .header("Accept", Self::accept())
            .config()
            .timeout_global(Some(self.opts.request_timeout))
            .build();
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", auth);
        }
        let response = request.call().map_err(|e| self.map_error(&e))?;
        self.finish(response)
    }

    fn finish(&self, mut response: ureq::http::Response<ureq::Body>) -> Result<Reply> {
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(|v| printable(v, 64))
        };
        let api_version = header("x-api-version");
        let server_version = header("x-version");
        let location = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if (300..400).contains(&status) {
            return Err(self.redirect_error(status, location.as_deref()));
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_JSON_BYTES)
            .read_to_vec()
            .map_err(|e| self.map_error(&e))?;
        match status {
            200..=299 => Ok(Reply {
                body,
                api_version,
                server_version,
            }),
            401 => Err(PaperlessError::Unauthorized),
            403 => Err(PaperlessError::Forbidden),
            406 => Err(PaperlessError::Rejected(format!(
                "the server does not support REST API version {API_VERSION} (HTTP 406); \
                 Wendeblatt needs Paperless-ngx 2.16 or newer"
            ))),
            413 => Err(PaperlessError::Rejected(
                "the server or a proxy in front of it rejected the upload as too large \
                 (HTTP 413); raise client_max_body_size or the equivalent limit"
                    .into(),
            )),
            404 => Err(PaperlessError::Rejected(
                "HTTP 404: this URL is not a Paperless-ngx API; check the server URL \
                 (host, port and any sub-path)"
                    .into(),
            )),
            400 => Err(PaperlessError::BadRequest(printable(
                &String::from_utf8_lossy(&body),
                200,
            ))),
            other => Err(PaperlessError::Rejected(format!(
                "unexpected answer from the server (HTTP {other})"
            ))),
        }
    }

    fn redirect_error(&self, status: u16, location: Option<&str>) -> PaperlessError {
        let target = location
            .filter(|l| l.contains("://"))
            .and_then(|l| BaseUrl::parse(l).ok());
        let (kind, to) = match target {
            Some(t) if self.base.is_https() && !t.is_https() => {
                (RedirectKind::Downgrade, Some(t.origin()))
            }
            Some(t) if t.origin() != self.base.origin() => {
                (RedirectKind::CrossOrigin, Some(t.origin()))
            }
            Some(t) => (RedirectKind::SameOrigin, Some(t.origin())),
            None => (RedirectKind::SameOrigin, None),
        };
        PaperlessError::Redirect { status, kind, to }
    }

    fn map_error(&self, e: &ureq::Error) -> PaperlessError {
        let unreachable = |reason: String| PaperlessError::Unreachable {
            reason,
            tailscale: self.base.is_tailnet_host(),
        };
        if let Some(reason) = tls_reason(e) {
            return PaperlessError::Tls { reason };
        }
        match e {
            ureq::Error::Timeout(_) => unreachable(
                "the connection or the answer timed out (is the server reachable from here?)"
                    .into(),
            ),
            ureq::Error::HostNotFound => unreachable(self.dns_message()),
            // The standard resolver reports DNS failures as an I/O error with this text.
            ureq::Error::Io(io)
                if io
                    .to_string()
                    .contains("failed to lookup address information") =>
            {
                unreachable(self.dns_message())
            }
            ureq::Error::ConnectionFailed => {
                unreachable("the connection was refused or there is no route to the host".into())
            }
            ureq::Error::Io(io) => unreachable(format!(
                "the connection failed ({})",
                printable(&io.to_string(), 120)
            )),
            ureq::Error::BodyExceedsLimit(_) => {
                PaperlessError::Rejected("the server's answer is larger than expected".into())
            }
            ureq::Error::Protocol(_) | ureq::Error::LargeResponseHeader(..) => {
                PaperlessError::Rejected(
                    "the server did not answer with valid HTTP; is the URL (and port) right?"
                        .into(),
                )
            }
            ureq::Error::RequireHttpsOnly(_) | ureq::Error::TlsRequired => {
                PaperlessError::InsecureHttp
            }
            other => unreachable(printable(&other.to_string(), 160)),
        }
    }

    fn dns_message(&self) -> String {
        format!(
            "DNS lookup failed: the host name {:?} cannot be resolved",
            self.base.host()
        )
    }

    // ---- API --------------------------------------------------------------------

    /// The connection test of `server test` and `doctor`: an authenticated read of
    /// `/api/ui_settings/` (user name and versions). That view needs the "view UI
    /// settings" permission in 2.20 and 3.5; an account that may only upload gets 403
    /// there, so the test then falls back to `/api/profile/`, which every logged-in
    /// account may read (the user name is then unknown). The profile body contains the
    /// account's own token; it is parsed only to check that it is JSON and dropped.
    ///
    /// # Errors
    /// See [`PaperlessError`]: unreachable (30), TLS (31), 401 (32), 403 (33), or an
    /// answer that is not Paperless-ngx JSON (34).
    pub fn test_connection(&self) -> Result<ServerInfo> {
        let (reply, with_user) = match self.get("ui_settings/") {
            Ok(reply) => (reply, true),
            Err(PaperlessError::Forbidden) => (self.get("profile/")?, false),
            Err(e) => return Err(e),
        };
        let json: Value = serde_json::from_slice(&reply.body).map_err(|_| {
            PaperlessError::Rejected(
                "the answer is not Paperless-ngx API data; check the server URL (a web page \
                 or another service answers there)"
                    .into(),
            )
        })?;
        Ok(ServerInfo {
            api_version: reply.api_version,
            server_version: reply.server_version,
            username: json
                .pointer("/user/username")
                .and_then(Value::as_str)
                .filter(|_| with_user)
                .map(|u| printable(u, 80)),
        })
    }

    /// Uploads the PDF at `pdf` (streamed from disk) and returns the task ID.
    ///
    /// # Errors
    /// See [`PaperlessError`].
    pub fn upload(&self, pdf: &Path, meta: &UploadMeta) -> Result<String> {
        let file = File::open(pdf).map_err(|e| PaperlessError::Io {
            context: "opening the PDF".into(),
            source: e,
        })?;
        let mut fields: Vec<(&str, String)> = Vec::new();
        if let Some(t) = &meta.title {
            fields.push(("title", t.clone()));
        }
        if let Some(c) = &meta.created {
            fields.push(("created", c.clone()));
        }
        if let Some(c) = meta.correspondent {
            fields.push(("correspondent", c.to_string()));
        }
        if let Some(d) = meta.document_type {
            fields.push(("document_type", d.to_string()));
        }
        for t in &meta.tags {
            fields.push(("tags", t.to_string()));
        }
        let refs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let body = Multipart::new(
            &refs,
            "document",
            // Paperless (DRF) treats an empty file name as "not a file" (HTTP 400).
            if meta.filename.trim().is_empty() {
                "document.pdf"
            } else {
                &meta.filename
            },
            "application/pdf",
            file,
        )?;
        let (content_type, len) = (body.content_type.clone(), body.len);

        let url = self.base.api_url("documents/post_document/");
        let mut request = self
            .agent
            .post(&url)
            .header("Accept", Self::accept())
            .header("Content-Type", content_type)
            .header("Content-Length", len.to_string())
            .config()
            .timeout_global(Some(self.opts.upload_timeout))
            .build();
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", auth);
        }
        let response = request
            .send(SendBody::from_owned_reader(body.into_reader()))
            .map_err(|e| self.map_error(&e))?;
        let reply = self.finish(response)?;
        parse_task_id(&reply.body)
    }

    /// Reads the state of a task once.
    ///
    /// # Errors
    /// See [`PaperlessError`].
    pub fn task_state(&self, task_id: &str) -> Result<TaskState> {
        if !valid_task_id(task_id) {
            return Err(PaperlessError::Rejected("invalid task ID".into()));
        }
        let reply = self.get(&format!("tasks/?task_id={task_id}"))?;
        let json: Value = serde_json::from_slice(&reply.body)
            .map_err(|_| PaperlessError::Rejected("the task answer is not valid JSON".into()))?;
        parse_task_response_for(&json, task_id).map_err(|_| {
            PaperlessError::Rejected(
                "the server answered with a different task than the one asked for; \
                 nothing was removed locally"
                    .into(),
            )
        })
    }

    /// Asks which other documents share the content of `document_id`.
    ///
    /// Paperless-ngx 3.x lists them as `duplicate_documents` on the document; 2.x has no such
    /// field and rejects duplicates in the task instead. This is a courtesy lookup: any error
    /// or an unexpected answer yields an empty list, never a failure of the upload.
    pub fn duplicates_of(&self, document_id: u64) -> Vec<u64> {
        let Ok(reply) = self.get(&format!(
            "documents/{document_id}/?fields=id,duplicate_documents"
        )) else {
            return Vec::new();
        };
        let Ok(json) = serde_json::from_slice::<Value>(&reply.body) else {
            return Vec::new();
        };
        json.get("duplicate_documents")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|d| d.get("id").and_then(Value::as_u64))
                    .filter(|id| *id != document_id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Polls a task with exponential backoff until it ends or `poll.timeout` passes.
    ///
    /// # Errors
    /// [`PaperlessError::Duplicate`] (36), [`PaperlessError::TaskFailed`] (35),
    /// [`PaperlessError::TaskTimeout`] (37), or the error of a failed poll.
    pub fn wait_for_task(&self, task_id: &str, poll: &PollOptions) -> Result<TaskDone> {
        let deadline = Instant::now() + poll.timeout;
        let mut pause = poll.initial;
        loop {
            match self.task_state(task_id)? {
                TaskState::Success { document_id } => return Ok(TaskDone { document_id }),
                TaskState::Duplicate { of } => return Err(PaperlessError::Duplicate { of }),
                TaskState::Failure { message } => {
                    return Err(PaperlessError::TaskFailed(printable(&message, 200)));
                }
                TaskState::Pending => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(PaperlessError::TaskTimeout);
            }
            std::thread::sleep(pause.min(deadline - now));
            pause = (pause * 2).min(poll.max_interval);
        }
    }

    /// Fetches correspondents, document types and tags, page by page.
    ///
    /// # Errors
    /// See [`PaperlessError`]; a pagination link to another origin is refused.
    pub fn fetch_taxonomy(&self, server_name: &str, now: time::OffsetDateTime) -> Result<Taxonomy> {
        Ok(Taxonomy {
            server: server_name.to_string(),
            fetched_at: now,
            correspondents: self.fetch_list(Kind::Correspondent)?,
            document_types: self.fetch_list(Kind::DocumentType)?,
            tags: self.fetch_list(Kind::Tag)?,
        })
    }

    fn fetch_list(&self, kind: Kind) -> Result<Vec<Item>> {
        let mut path = format!("{}/?page_size=100", kind.endpoint());
        let mut items = Vec::new();
        for _ in 0..MAX_TAXONOMY_PAGES {
            let reply = self.get(&path)?;
            let json: Value = serde_json::from_slice(&reply.body).map_err(|_| {
                PaperlessError::Rejected("the list answer is not valid JSON".into())
            })?;
            for entry in json
                .get("results")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
            {
                if let (Some(id), Some(name)) = (
                    entry.get("id").and_then(Value::as_u64),
                    entry.get("name").and_then(Value::as_str),
                ) {
                    items.push(Item {
                        id,
                        name: printable(name, 200),
                    });
                }
            }
            match json.get("next").and_then(Value::as_str) {
                None => return Ok(items),
                Some(next) => path = self.same_origin_path(next)?,
            }
        }
        Err(PaperlessError::Rejected(
            "the server's list has too many pages".into(),
        ))
    }

    /// Turns a `next` link into an API path on **our** origin. Only path and query are
    /// used; scheme, host and port of the link are ignored, because Django builds the
    /// link from the request `Host` header and a reverse proxy often drops the port or
    /// reports `http`. We request the path ourselves over our own connection settings, so
    /// a link can never move the token to another place.
    fn same_origin_path(&self, next: &str) -> Result<String> {
        let foreign = || PaperlessError::ForeignLink;
        let parsed = ureq::http::Uri::try_from(next).map_err(|_| foreign())?;
        let path_and_query = parsed
            .path_and_query()
            .map(ureq::http::uri::PathAndQuery::as_str)
            .ok_or_else(foreign)?;
        path_and_query
            .split_once("/api/")
            .map(|(_, rest)| rest.to_string())
            .ok_or_else(foreign)
    }
}

fn valid_task_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn parse_task_id(body: &[u8]) -> Result<String> {
    let text = serde_json::from_slice::<String>(body)
        .ok()
        .or_else(|| {
            std::str::from_utf8(body)
                .ok()
                .map(|t| t.trim().trim_matches('"').to_string())
        })
        .unwrap_or_default();
    if valid_task_id(&text) {
        Ok(text)
    } else {
        Err(PaperlessError::Rejected(
            "the server accepted the upload but did not return a task ID".into(),
        ))
    }
}

// ---- TLS ---------------------------------------------------------------------------

fn build_agent(base: &BaseUrl, server: &ServerConfig, opts: &ClientOptions) -> Result<Agent> {
    let roots = match &server.ca_file {
        None => RootCerts::PlatformVerifier,
        Some(path) => RootCerts::new_with_certs(&load_ca_file(Path::new(path))?),
    };
    // The ring provider has no post-quantum key exchange (rustls deprecates it for that
    // reason); aws-lc-rs would add one but needs a C/CMake toolchain. Accepted, ADR 0010.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(roots)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .https_only(base.is_https())
        .http_status_as_error(false)
        // Redirects are never followed (ADR 0010): they are reported instead.
        .max_redirects(0)
        // A proxy from the environment would see the token.
        .proxy(None)
        .timeout_connect(Some(opts.connect_timeout))
        .user_agent(concat!("wendeblatt/", env!("CARGO_PKG_VERSION")))
        .build();
    Ok(Agent::new_with_config(config))
}

fn load_ca_file(path: &Path) -> Result<Vec<Certificate<'static>>> {
    use std::io::Read;
    let name = path
        .file_name()
        .map_or_else(|| "ca_file".into(), |n| n.to_string_lossy().into_owned());
    let fail = |why: &str| PaperlessError::CaFile(format!("{name}: {why}"));
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| fail(&format!("cannot be read ({})", e.kind())))?
        .take(MAX_CA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(&format!("cannot be read ({})", e.kind())))?;
    if bytes.len() as u64 > MAX_CA_BYTES {
        return Err(fail("is larger than 1 MiB"));
    }
    let mut certs = Vec::new();
    for item in parse_pem(&bytes) {
        match item.map_err(|_| fail("is not valid PEM"))? {
            PemItem::Certificate(c) => certs.push(c),
            // A private key in a CA file is a mistake worth saying: do not use it.
            PemItem::PrivateKey(_) => {
                return Err(fail("contains a private key; use the CA certificate only"));
            }
            _ => {}
        }
    }
    if certs.is_empty() {
        return Err(fail("contains no PEM certificate"));
    }
    Ok(certs)
}

/// If `e` is a TLS problem, says what is wrong in words.
fn tls_reason(e: &ureq::Error) -> Option<String> {
    use rustls::CertificateError as C;
    fn find_rustls<'a>(
        mut err: Option<&'a (dyn std::error::Error + 'static)>,
    ) -> Option<&'a rustls::Error> {
        while let Some(e) = err {
            if let Some(r) = e.downcast_ref::<rustls::Error>() {
                return Some(r);
            }
            err = e.source();
        }
        None
    }
    let rustls_error = match e {
        ureq::Error::Rustls(r) => Some(r),
        ureq::Error::Io(io) => io
            .get_ref()
            .and_then(|inner| find_rustls(Some(inner as &(dyn std::error::Error + 'static)))),
        _ => None,
    };
    if let Some(r) = rustls_error {
        return Some(match r {
            rustls::Error::InvalidCertificate(c) => match c {
                C::UnknownIssuer => "the server certificate is not signed by an authority this \
                                     Mac trusts (a private CA needs `ca_file`)"
                    .to_string(),
                C::NotValidForName | C::NotValidForNameContext { .. } => {
                    "the server certificate is not valid for this host name".to_string()
                }
                C::Expired | C::ExpiredContext { .. } => {
                    "the server certificate has expired".to_string()
                }
                C::NotValidYet | C::NotValidYetContext { .. } => {
                    "the server certificate is not valid yet (is this Mac's clock right?)"
                        .to_string()
                }
                C::Revoked => "the server certificate was revoked".to_string(),
                other => format!("the server certificate was rejected ({other:?})"),
            },
            rustls::Error::InvalidMessage(_) | rustls::Error::PeerIncompatible(_) => {
                "the server did not complete a TLS handshake (is this an http:// port?)".to_string()
            }
            other => printable(&format!("TLS error: {other}"), 160),
        });
    }
    match e {
        ureq::Error::Tls(msg) => Some(printable(msg, 160)),
        ureq::Error::Pem(_) => Some("a certificate could not be read".to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_ids_are_checked_before_they_reach_a_url() {
        assert!(valid_task_id("6f1c5a4e-9a1b-4c3d-8e2f-0123456789ab"));
        for bad in ["", "a/b", "x y", "../..", "6f1c5a4e?x=1"] {
            assert!(!valid_task_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_upload_answer_is_a_json_string() {
        assert_eq!(
            parse_task_id(b"\"6f1c5a4e-9a1b-4c3d-8e2f-0123456789ab\"").unwrap(),
            "6f1c5a4e-9a1b-4c3d-8e2f-0123456789ab"
        );
        assert!(parse_task_id(b"{\"detail\":\"x\"}").is_err());
        assert!(parse_task_id(b"").is_err());
    }

    /// No code path may switch certificate verification off.
    #[test]
    fn verification_is_never_disabled_in_the_sources() {
        let src = include_str!("client.rs");
        let forbidden = ["disable_", "verification"].concat();
        let hits = src.matches(forbidden.as_str()).count();
        assert_eq!(hits, 0, "{forbidden} must not be used");
    }
}
