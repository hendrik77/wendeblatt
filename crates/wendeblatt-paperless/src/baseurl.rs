//! The base URL of a Paperless-ngx server (spec 10.3a, ADR 0010).
//!
//! Users paste the address of the web UI, for example
//! `https://dune.example.ts.net:3006/dashboard`. [`BaseUrl::parse`] reduces that to
//! the base (`https://dune.example.ts.net:3006`): the UI path (`/dashboard`, `/documents`,
//! `/api/...`) and any query or fragment are stripped, and `/api/` is appended by the
//! client when it builds a request URL. A path in front of a known UI route is kept as
//! the prefix of a sub-path installation (`/paperless/dashboard` gives `/paperless`).
//! Limitation: the path is cut at the first UI segment, so a sub-path prefix that
//! itself starts with one of those words (`/mail/paperless`) cannot be used.
//! Credentials in the URL are refused.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::error::PaperlessError;

/// First path segments that belong to the web UI or the API, not to a sub-path
/// installation. Everything from the first such segment on is stripped.
const UI_SEGMENTS: &[&str] = &[
    "api",
    "dashboard",
    "documents",
    "view",
    "tags",
    "correspondents",
    "documenttypes",
    "storagepaths",
    "customfields",
    "attributes",
    "mail",
    "tasks",
    "settings",
    "logs",
    "config",
    "upload",
    "trash",
    "usersgroups",
    "workflows",
    "accounts",
    "admin",
    "apps",
    "saved-views",
];

/// A normalised server base: scheme, host, optional port, optional sub-path prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl {
    https: bool,
    /// Lowercase host; IPv6 literals without brackets.
    host: String,
    port: Option<u16>,
    /// Empty, or `/segment[/segment]` without a trailing slash.
    prefix: String,
    /// The UI path that was stripped while parsing, if any.
    stripped: Option<String>,
}

fn url_err(msg: impl Into<String>) -> PaperlessError {
    PaperlessError::Url(msg.into())
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
}

impl BaseUrl {
    /// Parses and normalises a server URL as a user types or pastes it.
    ///
    /// # Errors
    /// [`PaperlessError::Url`] with a message that says what to change.
    pub fn parse(input: &str) -> Result<BaseUrl, PaperlessError> {
        let input = input.trim();
        if input.is_empty() || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(url_err("the URL is empty or contains spaces"));
        }
        let (https, rest) = if let Some(r) = strip_scheme(input, "https://") {
            (true, r)
        } else if let Some(r) = strip_scheme(input, "http://") {
            (false, r)
        } else {
            return Err(url_err(
                "the URL must start with https:// (or http://, which needs an opt-in)",
            ));
        };
        // Drop fragment and query: they are never part of a base URL.
        let rest = rest.split(['#', '?']).next().unwrap_or("");
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if authority.contains('@') {
            return Err(url_err(
                "credentials in the URL are not allowed; the token is stored separately",
            ));
        }
        let (host, port) = split_host_port(authority)?;
        let (prefix, stripped) = reduce_path(path);
        Ok(BaseUrl {
            https,
            host,
            port: port.filter(|p| *p != if https { 443 } else { 80 }),
            prefix,
            stripped,
        })
    }

    /// Whether the scheme is `https`.
    pub fn is_https(&self) -> bool {
        self.https
    }

    /// The lowercase host (IPv6 literals without brackets).
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port, `None` for the scheme's default.
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// The UI path that parsing removed (for example `/dashboard`), if any.
    pub fn stripped_path(&self) -> Option<&str> {
        self.stripped.as_deref()
    }

    /// `scheme://host[:port]` without the sub-path.
    pub fn origin(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match self.port {
            Some(p) => format!("{scheme}://{host}:{p}"),
            None => format!("{scheme}://{host}"),
        }
    }

    /// The normalised base URL as stored in the config: origin plus sub-path, no
    /// trailing slash.
    pub fn as_string(&self) -> String {
        format!("{}{}", self.origin(), self.prefix)
    }

    /// The URL of an API path, for example `api_url("tasks/?task_id=x")` gives
    /// `https://host/api/tasks/?task_id=x`.
    pub fn api_url(&self, path_and_query: &str) -> String {
        format!(
            "{}/api/{}",
            self.as_string(),
            path_and_query.trim_start_matches('/')
        )
    }

    /// Whether the host is a Tailscale name (`*.ts.net`) or address (`100.64.0.0/10`,
    /// `fd7a:115c:a1e0::/48`). Used only for a hint, never for trust decisions.
    pub fn is_tailnet_host(&self) -> bool {
        is_tailnet_host(&self.host)
    }
}

impl std::fmt::Display for BaseUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.as_string())
    }
}

fn strip_scheme<'a>(input: &'a str, scheme: &str) -> Option<&'a str> {
    (input.len() >= scheme.len() && input[..scheme.len()].eq_ignore_ascii_case(scheme))
        .then(|| &input[scheme.len()..])
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), PaperlessError> {
    let bad_port = || url_err("the port must be a number from 1 to 65535");
    let bracketed = authority.starts_with('[');
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (addr, after) = inner
            .split_once(']')
            .ok_or_else(|| url_err("unterminated IPv6 address"))?;
        let ip: Ipv6Addr = addr.parse().map_err(|_| url_err("invalid IPv6 address"))?;
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':').ok_or_else(bad_port)?),
        };
        (ip.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_ascii_lowercase(), Some(p)),
            None => (authority.to_ascii_lowercase(), None),
        }
    };
    // Only a parsed, bracketed IPv6 address may contain a colon; everything else must be
    // a plain host name or IPv4 address.
    if !bracketed && !valid_host(&host) {
        return Err(url_err("the URL has no valid host name"));
    }
    let port = match port {
        None => None,
        Some(p) => {
            let n: u16 = p.parse().map_err(|_| bad_port())?;
            if n == 0 {
                return Err(bad_port());
            }
            Some(n)
        }
    };
    Ok((host, port))
}

/// Keeps the sub-path prefix in front of the first UI or API segment.
fn reduce_path(path: &str) -> (String, Option<String>) {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let cut = segments
        .iter()
        .position(|s| UI_SEGMENTS.contains(&s.to_ascii_lowercase().as_str()))
        .unwrap_or(segments.len());
    let join = |parts: &[&str]| parts.iter().fold(String::new(), |acc, s| acc + "/" + s);
    let prefix = join(&segments[..cut]);
    let stripped = (cut < segments.len()).then(|| join(&segments[cut..]));
    (prefix, stripped)
}

/// Whether `host` is a Tailscale MagicDNS name or tailnet IP address.
pub fn is_tailnet_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if host.ends_with(".ts.net") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => is_cgnat(ip),
        Ok(IpAddr::V6(ip)) => {
            let s = ip.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
        Err(_) => false,
    }
}

fn is_cgnat(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> String {
        BaseUrl::parse(s).unwrap().as_string()
    }

    #[test]
    fn a_pasted_web_ui_url_becomes_the_base() {
        // The reference deployment: MagicDNS name, non-default port, UI path.
        let b = BaseUrl::parse("https://dune.example.ts.net:3006/dashboard").unwrap();
        assert_eq!(b.as_string(), "https://dune.example.ts.net:3006");
        assert_eq!(b.stripped_path(), Some("/dashboard"));
        assert_eq!(
            b.api_url("documents/post_document/"),
            "https://dune.example.ts.net:3006/api/documents/post_document/"
        );
        assert!(b.is_tailnet_host());
    }

    #[test]
    fn ui_and_api_paths_query_and_fragment_are_stripped() {
        for (input, want) in [
            ("https://h.example/", "https://h.example"),
            ("https://h.example", "https://h.example"),
            ("https://h.example/api/", "https://h.example"),
            (
                "https://h.example/api/documents/?page=2",
                "https://h.example",
            ),
            (
                "https://h.example/documents/12/details",
                "https://h.example",
            ),
            ("https://h.example/tags?sort=name#x", "https://h.example"),
            ("HTTPS://H.Example:443/Dashboard", "https://h.example"),
            (
                "https://h.example:8443/accounts/login/?next=/",
                "https://h.example:8443",
            ),
        ] {
            assert_eq!(norm(input), want, "{input}");
        }
    }

    #[test]
    fn a_sub_path_installation_keeps_its_prefix() {
        let b = BaseUrl::parse("https://h.example/paperless/dashboard").unwrap();
        assert_eq!(b.as_string(), "https://h.example/paperless");
        assert_eq!(b.stripped_path(), Some("/dashboard"));
        assert_eq!(
            b.api_url("tasks/"),
            "https://h.example/paperless/api/tasks/"
        );
        assert_eq!(
            norm("https://h.example/paperless/"),
            "https://h.example/paperless"
        );
    }

    #[test]
    fn ipv6_and_default_ports() {
        assert_eq!(norm("http://[::1]:8000/"), "http://[::1]:8000");
        assert_eq!(norm("http://h.example:80"), "http://h.example");
        assert_eq!(
            norm("https://100.100.1.2:3006/x"),
            "https://100.100.1.2:3006/x"
        );
    }

    #[test]
    fn rejects_unusable_urls() {
        for bad in [
            "",
            "dune.example.ts.net",
            "ftp://h.example",
            "https://",
            "https://user:pw@h.example",
            "https://h.example:99999",
            "https://h.example:0",
            "https://h.example:abc",
            "https://h ost.example",
            "https://[::1",
            "https://.example",
            "https://::1/",
            "https://a:b:80/x",
            "https://2001:db8::1/",
            "https://[a:b]:80",
        ] {
            assert!(BaseUrl::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_ui_segment_inside_a_sub_path_prefix_is_a_known_limitation() {
        // Documented (spec A.10): the path is cut at the first UI segment, so a prefix
        // that itself starts with a UI word cannot be used as a sub-path.
        assert_eq!(
            norm("https://h.example/mail/paperless/dashboard"),
            "https://h.example"
        );
        assert_eq!(
            norm("https://h.example/pl/mail/dashboard"),
            "https://h.example/pl"
        );
    }

    #[test]
    fn detects_tailnet_hosts() {
        for yes in [
            "server.tailnet-example.ts.net",
            "100.64.0.1",
            "100.127.255.254",
            "fd7a:115c:a1e0::1",
        ] {
            assert!(is_tailnet_host(yes), "{yes}");
        }
        for no in [
            "example.com",
            "100.63.0.1",
            "100.128.0.1",
            "192.168.1.1",
            "ts.net.example.com",
        ] {
            assert!(!is_tailnet_host(no), "{no}");
        }
    }
}
