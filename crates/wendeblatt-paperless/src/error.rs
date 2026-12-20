//! Errors of the Paperless client and their exit codes (spec 8 and 9.3).
//!
//! Messages never contain the token, request headers or document content. Text from
//! the server is shortened and made printable by the caller that builds the error.

use wendeblatt_core::ExitCode;

/// Where a redirect would have led, as far as it is safe to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectKind {
    /// To another host or port.
    CrossOrigin,
    /// From `https` to `http`.
    Downgrade,
    /// Same origin (or relative), for example `http` to `https` or a login page.
    SameOrigin,
}

/// An error of the Paperless client.
#[derive(Debug, thiserror::Error)]
pub enum PaperlessError {
    /// The server URL cannot be used (exit 60).
    #[error("invalid server URL: {0}")]
    Url(String),
    /// The `ca_file` cannot be used (exit 60).
    #[error("cannot use ca_file: {0}")]
    CaFile(String),
    /// `http://` without `allow_insecure_http = true` (exit 31).
    #[error(
        "the server URL uses http:// but the server has no `allow_insecure_http = true` \
         in the config file; Wendeblatt refuses plain HTTP without that opt-in"
    )]
    InsecureHttp,
    /// DNS, connect or timeout error (exit 30).
    #[error("cannot reach the Paperless server: {reason}")]
    Unreachable {
        /// What failed (DNS, connection refused, timeout, ...).
        reason: String,
        /// The host is a Tailscale name or address (hint for the user).
        tailscale: bool,
    },
    /// Certificate or TLS handshake problem (exit 31).
    #[error("TLS problem: {reason}")]
    Tls {
        /// What failed, in words.
        reason: String,
    },
    /// The server answered with a redirect, which is never followed (exit 31).
    #[error("{}", redirect_message(*.status, *.kind, .to.as_deref()))]
    Redirect {
        /// The HTTP status (301, 302, 307, 308, ...).
        status: u16,
        /// Where it pointed.
        kind: RedirectKind,
        /// Origin (scheme, host, port) the redirect pointed to, if it could be read.
        to: Option<String>,
    },
    /// A pagination link is not an API link (exit 31).
    #[error(
        "the server's pagination link is not an API link; it was not followed \
         (only the path of a link is ever requested, on the server you configured)"
    )]
    ForeignLink,
    /// HTTP 401 (exit 32).
    #[error("the server rejected the token (HTTP 401)")]
    Unauthorized,
    /// HTTP 403 (exit 33).
    #[error("the account has no permission for this request (HTTP 403)")]
    Forbidden,
    /// HTTP 400 (exit 34): the server rejected a field, for example an unknown ID.
    #[error("the server rejected the request (HTTP 400): {0}")]
    BadRequest(String),
    /// HTTP 413, 406, any other rejection or an unusable response (exit 34).
    #[error("{0}")]
    Rejected(String),
    /// Task `FAILURE` (exit 35).
    #[error("Paperless could not process the document: {0}")]
    TaskFailed(String),
    /// Task `FAILURE` because the document already exists (exit 36).
    #[error("Paperless rejected the document as a duplicate{}", duplicate_suffix(*.of))]
    Duplicate {
        /// The ID of the existing document, if the server said.
        of: Option<u64>,
    },
    /// The task was still pending when polling ended (exit 37).
    #[error(
        "the Paperless task was still pending when waiting ended; check it later with `wendeblatt session check`"
    )]
    TaskTimeout,
    /// A name given for a correspondent, document type or tag cannot be resolved
    /// (exit 2).
    #[error("{0}")]
    Lookup(String),
    /// Reading the PDF failed, or another local error (exit 70).
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A core error (storage, configuration).
    #[error(transparent)]
    Core(#[from] wendeblatt_core::Error),
}

fn duplicate_suffix(of: Option<u64>) -> String {
    of.map(|id| format!(" of document #{id}"))
        .unwrap_or_default()
}

fn redirect_message(status: u16, kind: RedirectKind, to: Option<&str>) -> String {
    let target = to.map(|t| format!(" to {t}")).unwrap_or_default();
    match kind {
        RedirectKind::CrossOrigin => format!(
            "the server redirected (HTTP {status}){target}, to another origin; \
             redirects are never followed because the token would leave the server"
        ),
        RedirectKind::Downgrade => format!(
            "the server redirected (HTTP {status}){target}, from https to http; \
             redirects are never followed"
        ),
        RedirectKind::SameOrigin => format!(
            "the server redirected (HTTP {status}){target}; redirects are never followed. \
             Use the final URL as the server URL (for example https:// instead of http://)"
        ),
    }
}

impl PaperlessError {
    /// The exit code of spec 9.3.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            PaperlessError::Url(_) | PaperlessError::CaFile(_) => ExitCode::Config,
            PaperlessError::InsecureHttp
            | PaperlessError::ForeignLink
            | PaperlessError::Tls { .. }
            | PaperlessError::Redirect { .. } => ExitCode::TlsOrTransportPolicy,
            PaperlessError::Unreachable { .. } => ExitCode::PaperlessUnreachable,
            PaperlessError::Unauthorized => ExitCode::Unauthorized,
            PaperlessError::Forbidden => ExitCode::Forbidden,
            PaperlessError::Rejected(_) | PaperlessError::BadRequest(_) => ExitCode::UploadRejected,
            PaperlessError::TaskFailed(_) => ExitCode::TaskFailed,
            PaperlessError::Duplicate { .. } => ExitCode::Duplicate,
            PaperlessError::TaskTimeout => ExitCode::TaskTimeout,
            PaperlessError::Lookup(_) => ExitCode::Usage,
            PaperlessError::Io { .. } => ExitCode::Storage,
            PaperlessError::Core(e) => e.exit_code(),
        }
    }

    /// A next step for humans, where one is known.
    pub fn hint(&self) -> Option<&'static str> {
        Some(match self {
            PaperlessError::Unreachable {
                tailscale: true, ..
            } => {
                "The server is on your tailnet: check that Tailscale is running and connected \
                 on this Mac. The session and its PDF are kept; run `wendeblatt send` again."
            }
            PaperlessError::Unreachable { .. } => {
                "Check the server URL, that the server is running and that this Mac can reach \
                 it. The session and its PDF are kept; run `wendeblatt send` again."
            }
            PaperlessError::InsecureHttp => {
                "Use https://, or edit config.toml by hand and add `allow_insecure_http = true` \
                 to this server (acceptable inside a tailnet). There is no command-line flag."
            }
            PaperlessError::Tls { .. } => {
                "A server with a private CA needs `ca_file = \"/path/ca.pem\"` in its config \
                 entry. For a Tailscale name, `tailscale cert` issues a publicly trusted \
                 certificate that needs no ca_file."
            }
            PaperlessError::Unauthorized => {
                "Store a valid token with: wendeblatt server set-token <name> --token-stdin \
                 (create one in Paperless under My Profile)."
            }
            PaperlessError::Forbidden => {
                "The Paperless account needs permission to add documents (and to view tags, \
                 correspondents and document types if you use names)."
            }
            PaperlessError::TaskTimeout => {
                "The upload was accepted. Check the result later: wendeblatt session check"
            }
            PaperlessError::Duplicate { .. } => {
                "The same file is already in Paperless (or in its trash). The local session is \
                 kept; discard it with `wendeblatt session purge` if you do not need it."
            }
            _ => return None,
        })
    }
}

/// Result alias.
pub type Result<T, E = PaperlessError> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_has_the_documented_exit_code() {
        let io = || std::io::Error::other("x");
        let cases: Vec<(PaperlessError, u8)> = vec![
            (PaperlessError::Url(String::new()), 60),
            (PaperlessError::CaFile(String::new()), 60),
            (PaperlessError::InsecureHttp, 31),
            (
                PaperlessError::Unreachable {
                    reason: String::new(),
                    tailscale: false,
                },
                30,
            ),
            (
                PaperlessError::Tls {
                    reason: String::new(),
                },
                31,
            ),
            (
                PaperlessError::Redirect {
                    status: 302,
                    kind: RedirectKind::CrossOrigin,
                    to: None,
                },
                31,
            ),
            (PaperlessError::ForeignLink, 31),
            (PaperlessError::Unauthorized, 32),
            (PaperlessError::Forbidden, 33),
            (PaperlessError::Rejected(String::new()), 34),
            (PaperlessError::BadRequest(String::new()), 34),
            (PaperlessError::TaskFailed(String::new()), 35),
            (PaperlessError::Duplicate { of: Some(3) }, 36),
            (PaperlessError::TaskTimeout, 37),
            (PaperlessError::Lookup(String::new()), 2),
            (
                PaperlessError::Io {
                    context: String::new(),
                    source: io(),
                },
                70,
            ),
        ];
        for (e, code) in cases {
            assert_eq!(e.exit_code().as_u8(), code, "{e}");
        }
    }

    #[test]
    fn redirect_messages_say_why_nothing_was_followed() {
        let e = PaperlessError::Redirect {
            status: 301,
            kind: RedirectKind::SameOrigin,
            to: Some("https://h.example".into()),
        };
        let text = e.to_string();
        assert!(text.contains("never followed") && text.contains("https://h.example"));
    }
}
