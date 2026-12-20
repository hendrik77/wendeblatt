//! mDNS / DNS-SD discovery of eSCL scanners (spec 7.1, FR-1).
//!
//! The network part ([`MdnsDiscovery`], pure Rust through `mdns-sd`) is a thin shell
//! around pure functions that are unit-tested without a network:
//!
//! * [`parse_txt`] reads the TXT record (`rs`, `UUID`, `ty`, `pdl`, `cs`, `is`),
//! * [`build_url`] builds the eSCL base URL from address, port and `rs`,
//! * [`merge`] folds the `_uscan._tcp` and `_uscans._tcp` entries of one device into
//!   one [`DiscoveredScanner`] (HTTPS preferred when both are offered).
//!
//! Everything a device announces is untrusted text: it is made printable and short,
//! the `rs` path is restricted to URL-safe characters, and the UUID must be a UUID.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent};
use wendeblatt_core::config::is_uuid;
use wendeblatt_core::text::printable;

use crate::ScannerError;

/// Service type of plain-HTTP eSCL.
pub const SERVICE_HTTP: &str = "_uscan._tcp.local.";
/// Service type of eSCL over HTTPS.
pub const SERVICE_HTTPS: &str = "_uscans._tcp.local.";

/// A scanner found by discovery, one entry per device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredScanner {
    /// Service instance name as advertised (printable, shortened).
    pub name: String,
    /// The preferred base URL: HTTPS if the device offers `_uscans`, else HTTP.
    pub url: String,
    /// Whether [`DiscoveredScanner::url`] is an `https://` URL.
    pub https: bool,
    /// Base URL of the `_uscan._tcp` (HTTP) endpoint, if announced.
    pub http_url: Option<String>,
    /// Base URL of the `_uscans._tcp` (HTTPS) endpoint, if announced.
    pub https_url: Option<String>,
    /// Device UUID from the TXT record (lowercase, validated), if present.
    pub uuid: Option<String>,
    /// Model from the TXT key `ty`, for display.
    pub model: Option<String>,
    /// Whether the TXT key `is` lists the feeder (`adf`).
    pub adf: bool,
    /// Document formats (`pdl`), for display.
    pub document_formats: Vec<String>,
    /// Colour spaces (`cs`), for display.
    pub color_spaces: Vec<String>,
}

impl DiscoveredScanner {
    /// The URL of the given transport, if the device announced it.
    pub fn url_for(&self, https: bool) -> Option<&str> {
        if https {
            self.https_url.as_deref()
        } else {
            self.http_url.as_deref()
        }
    }
}

/// The TXT keys eSCL discovery needs (spec 7.1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TxtInfo {
    /// Root path (`rs`), normalised to start with `/`, without a trailing `/`.
    pub root: Option<String>,
    /// Device UUID (`UUID`), lowercase without prefix; `None` if absent or invalid.
    pub uuid: Option<String>,
    /// Model (`ty`).
    pub model: Option<String>,
    /// Document formats (`pdl`).
    pub document_formats: Vec<String>,
    /// Colour spaces (`cs`).
    pub color_spaces: Vec<String>,
    /// Input sources (`is`), lowercase.
    pub input_sources: Vec<String>,
}

impl TxtInfo {
    /// Whether the device lists an automatic document feeder.
    pub fn has_adf(&self) -> bool {
        self.input_sources.iter().any(|s| s == "adf")
    }
}

fn list(raw: Option<&str>) -> Vec<String> {
    raw.map(|v| {
        v.split(',')
            .map(|s| printable(s.trim(), 48))
            .filter(|s| !s.is_empty())
            .take(16)
            .collect()
    })
    .unwrap_or_default()
}

/// Normalises the TXT `rs` value: `eSCL`, `/eSCL` and `eSCL/` all become `/eSCL`.
/// Only URL-safe characters are accepted; anything else (a device could announce
/// `rs=../x?y#z`) yields `None`.
fn normalise_root(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let safe = trimmed.len() <= 64
        && trimmed
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-' | b'/'));
    safe.then(|| format!("/{trimmed}"))
}

fn normalise_uuid(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let bare = lower
        .strip_prefix("urn:uuid:")
        .or_else(|| lower.strip_prefix("uuid:"))
        .unwrap_or(&lower);
    is_uuid(bare).then(|| bare.to_string())
}

/// Reads the eSCL keys from a TXT record. `get` returns the value of a key (keys are
/// matched as announced: `rs`, `UUID`, `ty`, `pdl`, `cs`, `is`; the lookup is made
/// case-insensitive by the caller if the transport library does not do it).
pub fn parse_txt<'a>(get: impl Fn(&str) -> Option<&'a str>) -> TxtInfo {
    TxtInfo {
        root: get("rs").and_then(normalise_root),
        uuid: get("UUID").and_then(normalise_uuid),
        model: get("ty")
            .map(|v| printable(v.trim(), 80))
            .filter(|v| !v.is_empty()),
        document_formats: list(get("pdl")),
        color_spaces: list(get("cs")),
        input_sources: list(get("is"))
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect(),
    }
}

/// Builds the eSCL base URL, for example `http://192.0.2.10/eSCL` (default ports are
/// omitted). `root` is the normalised `rs` path (`/eSCL`); `None` means the common
/// default `/eSCL`.
pub fn build_url(https: bool, host: &str, port: u16, root: Option<&str>) -> String {
    let (scheme, default_port) = if https { ("https", 443) } else { ("http", 80) };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let port = if port == default_port || port == 0 {
        String::new()
    } else {
        format!(":{port}")
    };
    let root = root.unwrap_or("/eSCL");
    format!("{scheme}://{host}{port}{root}")
}

/// Whether an announced address may be used as a scanner address (CRW-13, ADR 0008).
///
/// mDNS answers are untrusted input from the whole Wi-Fi: a rogue device could announce a
/// known scanner UUID with an address that makes Wendeblatt send requests to a service on
/// this Mac (loopback) or on the internet. Accepted: IPv4 private ranges (RFC 1918),
/// link-local `169.254/16` (printers use it without DHCP) and the tailnet/CGNAT range
/// `100.64/10`; IPv6 unique-local `fc00::/7` and global unicast `2000::/3` (a LAN device
/// with a router-assigned address; this cannot be told from a public one). Everything
/// else (loopback, unspecified, broadcast, multicast, public IPv4, IPv4-mapped IPv6,
/// documentation or reserved ranges) is refused. IPv6 link-local needs a zone and is
/// skipped.
pub fn is_acceptable_address(addr: &IpAddr) -> bool {
    match addr {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_link_local() || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            let first = v.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xe000) == 0x2000
        }
    }
}

/// Picks the host for the URL from the announced addresses that pass
/// [`is_acceptable_address`]: a routable IPv4 address first (stable and independent of a
/// `.local` resolver), then an IPv6 address. Only if the device announced no address at
/// all, its own `.local` host name is used. Addresses that are all refused give `None`:
/// the announcement is ignored, never replaced by a name an attacker chose.
pub fn pick_host(addresses: &[IpAddr], hostname: &str) -> Option<String> {
    let mut v4: Vec<Ipv4Addr> = addresses
        .iter()
        .filter(|a| is_acceptable_address(a))
        .filter_map(|a| match a {
            IpAddr::V4(v) => Some(*v),
            IpAddr::V6(_) => None,
        })
        .collect();
    // Prefer non-link-local (169.254/16) addresses, then the lowest for determinism.
    v4.sort_by_key(|a| (a.is_link_local(), *a));
    if let Some(a) = v4.first() {
        return Some(a.to_string());
    }
    let v6 = addresses.iter().find_map(|a| match a {
        IpAddr::V6(v) if is_acceptable_address(a) => Some(v.to_string()),
        _ => None,
    });
    if v6.is_some() {
        return v6;
    }
    let name = hostname.trim_end_matches('.');
    let usable_name = name
        .rsplit_once('.')
        .is_some_and(|(_, tld)| tld.eq_ignore_ascii_case("local"))
        && valid_local_name(name);
    // Without any announced address the `.local` name is all there is; with only refused
    // addresses the announcement is dropped.
    (addresses
        .iter()
        .all(|a| matches!(a, IpAddr::V6(v) if (v.segments()[0] & 0xffc0) == 0xfe80))
        && usable_name)
        .then(|| name.to_string())
}

fn valid_local_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
}

/// One resolved service instance before merging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// Instance name as advertised.
    pub instance: String,
    /// `true` for `_uscans._tcp`.
    pub https: bool,
    /// Base URL built from address, port and `rs`.
    pub url: String,
    /// TXT record.
    pub txt: TxtInfo,
}

/// Folds the services of one device (same UUID, or same instance name when the device
/// announces no UUID) into one entry. HTTPS is preferred when both are offered
/// (spec 7.1). The result is sorted by name for stable output.
pub fn merge(services: Vec<Service>) -> Vec<DiscoveredScanner> {
    let mut by_key: HashMap<String, Vec<Service>> = HashMap::new();
    for s in services {
        let key = s
            .txt
            .uuid
            .as_ref()
            .map_or_else(|| format!("name:{}", s.instance), |u| format!("uuid:{u}"));
        by_key.entry(key).or_default().push(s);
    }
    let mut out: Vec<DiscoveredScanner> = by_key
        .into_values()
        .filter_map(|group| {
            let http = group.iter().find(|s| !s.https);
            let https = group.iter().find(|s| s.https);
            let primary = https.or(http)?;
            Some(DiscoveredScanner {
                name: printable(&primary.instance, 80),
                url: primary.url.clone(),
                https: primary.https,
                http_url: http.map(|s| s.url.clone()),
                https_url: https.map(|s| s.url.clone()),
                uuid: primary.txt.uuid.clone(),
                model: primary.txt.model.clone(),
                adf: group.iter().any(|s| s.txt.has_adf()),
                document_formats: primary.txt.document_formats.clone(),
                color_spaces: primary.txt.color_spaces.clone(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.url.cmp(&b.url)));
    out
}

/// Seam for mDNS discovery: the CLI programs against this trait so that the network
/// part can be replaced by a fake in tests.
pub trait ScannerDiscovery {
    /// Browses for scanners for at most `timeout`.
    ///
    /// # Errors
    /// [`ScannerError::Unreachable`] if nothing can be browsed (for example no
    /// usable network interface).
    fn discover(&self, timeout: Duration) -> Result<Vec<DiscoveredScanner>, ScannerError>;

    /// Looks for the device with this UUID (lowercase), for at most `timeout`.
    ///
    /// # Errors
    /// See [`ScannerDiscovery::discover`].
    fn find_by_uuid(
        &self,
        uuid: &str,
        timeout: Duration,
    ) -> Result<Option<DiscoveredScanner>, ScannerError> {
        Ok(self
            .discover(timeout)?
            .into_iter()
            .find(|s| s.uuid.as_deref() == Some(uuid)))
    }
}

/// A fixed list, for tests and for the file-backed test hook.
#[derive(Debug, Clone, Default)]
pub struct StaticDiscovery {
    /// What `discover` returns.
    pub scanners: Vec<DiscoveredScanner>,
}

impl ScannerDiscovery for StaticDiscovery {
    fn discover(&self, _timeout: Duration) -> Result<Vec<DiscoveredScanner>, ScannerError> {
        Ok(self.scanners.clone())
    }
}

/// Environment variable of the test hook (see [`test_discovery_from_env`]).
pub const TEST_DISCOVERY_ENV: &str = "WENDEBLATT_TEST_DISCOVERY";

#[cfg(feature = "mock")]
/// Parses the line format of the test hook: one scanner per line,
/// `name<TAB>url<TAB>uuid-or-dash[<TAB>http-url]`; an `https://` URL makes an HTTPS entry,
/// the optional fourth column adds the `http://` endpoint of the same device.
fn parse_fixture(text: &str) -> Vec<DiscoveredScanner> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let (name, url, uuid) = (f.next()?, f.next()?, f.next().unwrap_or("-"));
            let also_http = f.next().filter(|u| u.starts_with("http://"));
            let https = url.starts_with("https://");
            Some(DiscoveredScanner {
                name: name.to_string(),
                url: url.to_string(),
                https,
                http_url: (!https)
                    .then(|| url.to_string())
                    .or_else(|| also_http.map(str::to_string)),
                https_url: https.then(|| url.to_string()),
                uuid: (uuid != "-").then(|| uuid.to_string()),
                model: Some("Test Scanner".into()),
                adf: true,
                document_formats: vec!["image/jpeg".into()],
                color_spaces: vec!["color".into(), "grayscale".into()],
            })
        })
        .collect()
}

/// A discovery that reads its answer from the file named by `WENDEBLATT_TEST_DISCOVERY`
/// (an empty answer if the variable is not set), for CLI integration tests: they never
/// touch the real network. Only exists in builds with the cargo feature `mock` (enabled
/// by the CLI's dev-dependencies, never in a release build); otherwise it is always
/// `None`.
#[cfg(feature = "mock")]
pub fn test_discovery_from_env() -> Option<Box<dyn ScannerDiscovery>> {
    let scanners = std::env::var_os(TEST_DISCOVERY_ENV)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| parse_fixture(&text))
        .unwrap_or_default();
    Some(Box::new(StaticDiscovery { scanners }))
}

/// See the variant with the `mock` feature: always `None` here.
#[cfg(not(feature = "mock"))]
pub fn test_discovery_from_env() -> Option<Box<dyn ScannerDiscovery>> {
    None
}

/// How long `find_by_uuid` keeps listening after the first match, to also catch the
/// sibling `_uscan`/`_uscans` entry of the same device.
const SETTLE: Duration = Duration::from_millis(400);

/// Real mDNS discovery with `mdns-sd`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MdnsDiscovery;

fn unreachable_mdns(what: &str, e: &dyn std::fmt::Display) -> ScannerError {
    ScannerError::Unreachable(format!(
        "cannot browse mDNS ({what}: {})",
        printable(&e.to_string(), 120)
    ))
}

fn service_of(https: bool, resolved: &mdns_sd::ResolvedService) -> Option<Service> {
    let addresses: Vec<IpAddr> = resolved
        .get_addresses()
        .iter()
        .map(mdns_sd::ScopedIp::to_ip_addr)
        .collect();
    let txt = parse_txt(|key| {
        resolved.get_property_val_str(key).or_else(|| {
            // TXT keys are case-insensitive (RFC 6763); the library keeps the case.
            resolved
                .get_properties()
                .iter()
                .find(|p| p.key().eq_ignore_ascii_case(key))
                .map(mdns_sd::TxtProperty::val_str)
        })
    });
    if txt.root.is_none() && resolved.get_property_val_str("rs").is_some() {
        // An `rs` that is not URL-safe: ignore the device rather than guess.
        return None;
    }
    // Port 0 is not a service; a refused address drops the announcement (CRW-13).
    if resolved.get_port() == 0 {
        return None;
    }
    let host = pick_host(&addresses, resolved.get_hostname())?;
    let url = build_url(https, &host, resolved.get_port(), txt.root.as_deref());
    let fullname = resolved.get_fullname();
    let suffix = format!(".{}", if https { SERVICE_HTTPS } else { SERVICE_HTTP });
    let instance = fullname
        .strip_suffix(&suffix)
        .map_or_else(|| fullname.to_string(), mdns_sd::instance_name_unescaped);
    Some(Service {
        instance,
        https,
        url,
        txt,
    })
}

impl MdnsDiscovery {
    fn browse(
        timeout: Duration,
        stop_uuid: Option<&str>,
    ) -> Result<Vec<DiscoveredScanner>, ScannerError> {
        let daemon = ServiceDaemon::new().map_err(|e| unreachable_mdns("start", &e))?;
        let receivers = [
            (false, daemon.browse(SERVICE_HTTP)),
            (true, daemon.browse(SERVICE_HTTPS)),
        ];
        let receivers: Vec<(bool, mdns_sd::Receiver<ServiceEvent>)> = receivers
            .into_iter()
            .map(|(https, r)| {
                r.map(|r| (https, r))
                    .map_err(|e| unreachable_mdns("browse", &e))
            })
            .collect::<Result<_, _>>()?;

        let deadline = Instant::now() + timeout;
        let mut services: Vec<Service> = Vec::new();
        let mut settle_until: Option<Instant> = None;
        'outer: while Instant::now() < deadline {
            if settle_until.is_some_and(|t| Instant::now() >= t) {
                break;
            }
            let mut idle = true;
            for (https, rx) in &receivers {
                while let Ok(event) = rx.try_recv() {
                    idle = false;
                    if let ServiceEvent::ServiceResolved(resolved) = event
                        && let Some(service) = service_of(*https, &resolved)
                    {
                        if let Some(want) = stop_uuid
                            && service.txt.uuid.as_deref() == Some(want)
                            && settle_until.is_none()
                        {
                            settle_until = Some(Instant::now() + SETTLE);
                        }
                        services.push(service);
                        if services.len() > 256 {
                            break 'outer;
                        }
                    }
                }
            }
            if idle {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // Best effort: ask the daemon thread to stop and wait briefly for it.
        if let Ok(done) = daemon.shutdown() {
            let _ = done.recv_timeout(Duration::from_millis(500));
        }
        Ok(merge(services))
    }
}

impl ScannerDiscovery for MdnsDiscovery {
    fn discover(&self, timeout: Duration) -> Result<Vec<DiscoveredScanner>, ScannerError> {
        Self::browse(timeout, None)
    }

    fn find_by_uuid(
        &self,
        uuid: &str,
        timeout: Duration,
    ) -> Result<Option<DiscoveredScanner>, ScannerError> {
        Ok(Self::browse(timeout, Some(uuid))?
            .into_iter()
            .find(|s| s.uuid.as_deref() == Some(uuid)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txt(pairs: &[(&str, &str)]) -> TxtInfo {
        let map: HashMap<&str, &str> = pairs.iter().copied().collect();
        parse_txt(|k| map.get(k).copied())
    }

    #[test]
    fn txt_of_a_typical_epson() {
        let t = txt(&[
            ("rs", "eSCL"),
            ("UUID", "CFE92100-67C4-11D4-A45F-AABBCCDDEEFF"),
            ("ty", "EPSON ET-0000 Series"),
            (
                "pdl",
                "application/octet-stream,image/pwg-raster,image/urf,image/jpeg",
            ),
            ("cs", "color,grayscale,binary"),
            ("is", "platen,adf"),
        ]);
        assert_eq!(t.root.as_deref(), Some("/eSCL"));
        assert_eq!(
            t.uuid.as_deref(),
            Some("cfe92100-67c4-11d4-a45f-aabbccddeeff")
        );
        assert_eq!(t.model.as_deref(), Some("EPSON ET-0000 Series"));
        assert_eq!(t.document_formats.len(), 4);
        assert_eq!(t.color_spaces, ["color", "grayscale", "binary"]);
        assert!(t.has_adf());
    }

    #[test]
    fn txt_without_adf_or_with_odd_values() {
        let t = txt(&[
            ("rs", "/eSCL/"),
            ("is", "Platen"),
            ("UUID", "urn:uuid:6D1F0C3E-0000-4000-8000-0123456789AB"),
        ]);
        assert_eq!(t.root.as_deref(), Some("/eSCL"));
        assert!(!t.has_adf());
        assert_eq!(
            t.uuid.as_deref(),
            Some("6d1f0c3e-0000-4000-8000-0123456789ab")
        );
        // Missing keys are fine; an invalid UUID is dropped, not guessed.
        let t = txt(&[("UUID", "not-a-uuid")]);
        assert_eq!(t, TxtInfo::default());
        // An empty `rs` means the root of the host.
        assert_eq!(txt(&[("rs", "")]).root.as_deref(), Some(""));
    }

    #[test]
    fn hostile_rs_values_are_rejected() {
        for bad in [
            "../x",
            "a/../b",
            "e SCL",
            "eSCL?x=1",
            "eSCL#f",
            "a//b",
            "http://evil",
            "\u{1b}[2J",
            "a\r\nb",
        ] {
            assert_eq!(txt(&[("rs", bad)]).root, None, "{bad:?}");
        }
        assert_eq!(txt(&[("rs", &"a".repeat(65))]).root, None);
    }

    #[test]
    fn device_text_is_made_printable() {
        let t = txt(&[("ty", "Evil\u{1b}[31m Model"), ("cs", "color,\u{7}x")]);
        assert!(!t.model.unwrap().contains('\u{1b}'));
        assert!(!t.color_spaces.join(",").contains('\u{7}'));
    }

    #[test]
    fn urls_are_built_with_default_ports_omitted() {
        assert_eq!(
            build_url(false, "192.0.2.10", 80, Some("/eSCL")),
            "http://192.0.2.10/eSCL"
        );
        assert_eq!(
            build_url(true, "192.0.2.10", 443, Some("/eSCL")),
            "https://192.0.2.10/eSCL"
        );
        assert_eq!(
            build_url(true, "192.0.2.10", 8443, None),
            "https://192.0.2.10:8443/eSCL"
        );
        assert_eq!(
            build_url(false, "2001:db8::1", 8080, Some("/scan")),
            "http://[2001:db8::1]:8080/scan"
        );
        assert_eq!(
            build_url(false, "scanner.local", 80, Some("")),
            "http://scanner.local"
        );
    }

    #[test]
    fn the_host_prefers_routable_ipv4_then_ipv6_then_the_local_name() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(
            pick_host(
                &[
                    ip("169.254.1.1"),
                    ip("192.168.1.20"),
                    ip("192.168.1.10"),
                    ip("2001:db8::1")
                ],
                "x.local."
            )
            .as_deref(),
            Some("192.168.1.10")
        );
        assert_eq!(
            pick_host(&[ip("fe80::1"), ip("2001:db8::1")], "x.local.").as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(
            pick_host(&[ip("fe80::1")], "x.local.").as_deref(),
            Some("x.local")
        );
        assert_eq!(
            pick_host(&[ip("169.254.1.1")], "x.local.").as_deref(),
            Some("169.254.1.1")
        );
        assert_eq!(pick_host(&[], "x.local.").as_deref(), Some("x.local"));
    }

    #[test]
    fn crw13_unusable_addresses_and_names_drop_the_announcement() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for bad in [
            "127.0.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.251",
            "8.8.8.8",
            "192.0.2.10",
            "::1",
            "::",
            "ff02::fb",
            "::ffff:192.168.1.1",
        ] {
            assert!(!is_acceptable_address(&ip(bad)), "{bad}");
            // No fallback to the (attacker-chosen) host name either.
            assert_eq!(pick_host(&[ip(bad)], "x.local."), None, "{bad}");
        }
        for good in [
            "10.1.2.3",
            "172.16.0.5",
            "172.31.255.1",
            "192.168.0.9",
            "169.254.7.7",
            "100.100.1.2",
            "fd12:3456::1",
            "2a02:810::7",
        ] {
            assert!(is_acceptable_address(&ip(good)), "{good}");
        }
        assert!(!is_acceptable_address(&ip("172.32.0.1")));
        assert!(!is_acceptable_address(&ip("100.128.0.1")));
        // A name that is not a `.local` name is never used.
        assert_eq!(pick_host(&[], "evil.example.com."), None);
        assert_eq!(pick_host(&[], "127.0.0.1"), None);
        assert_eq!(pick_host(&[], "a b.local"), None);
    }

    fn service(instance: &str, https: bool, url: &str, uuid: Option<&str>) -> Service {
        Service {
            instance: instance.into(),
            https,
            url: url.into(),
            txt: TxtInfo {
                uuid: uuid.map(Into::into),
                input_sources: vec!["platen".into(), "adf".into()],
                ..TxtInfo::default()
            },
        }
    }

    #[test]
    fn one_device_with_both_services_is_one_entry_preferring_https() {
        let u = "6d1f0c3e-0000-4000-8000-0123456789ab";
        let merged = merge(vec![
            service("Epson", false, "http://192.0.2.10/eSCL", Some(u)),
            service("Epson", true, "https://192.0.2.10/eSCL", Some(u)),
            service("Other", false, "http://192.0.2.11/eSCL", None),
        ]);
        assert_eq!(merged.len(), 2);
        let epson = &merged[0];
        assert_eq!(epson.name, "Epson");
        assert!(epson.https);
        assert_eq!(epson.url, "https://192.0.2.10/eSCL");
        assert_eq!(epson.url_for(false), Some("http://192.0.2.10/eSCL"));
        assert_eq!(epson.url_for(true), Some("https://192.0.2.10/eSCL"));
        assert!(epson.adf);
        let other = &merged[1];
        assert!(!other.https);
        assert_eq!(other.uuid, None);
        assert_eq!(other.url_for(true), None);
    }

    #[test]
    fn find_by_uuid_filters_the_list() {
        let u = "6d1f0c3e-0000-4000-8000-0123456789ab";
        let d = StaticDiscovery {
            scanners: merge(vec![service("A", false, "http://192.0.2.10/eSCL", Some(u))]),
        };
        let t = Duration::from_millis(1);
        assert!(d.find_by_uuid(u, t).unwrap().is_some());
        assert!(
            d.find_by_uuid("00000000-0000-4000-8000-000000000000", t)
                .unwrap()
                .is_none()
        );
    }
}

/// Loopback test of the real mDNS stack. Multicast is not available everywhere (some
/// sandboxes and CI runners), so a run that cannot see its own announcement is reported
/// and skipped instead of failing; a run that sees it must read it correctly.
#[cfg(test)]
mod network_tests {
    use super::*;
    use mdns_sd::ServiceInfo;

    #[test]
    fn mdns_loopback_announcement_is_refused() {
        let Ok(announcer) = ServiceDaemon::new() else {
            eprintln!("skipped: no mDNS daemon");
            return;
        };
        let uuid = "6d1f0c3e-0000-4000-8000-0123456789ab";
        let props: HashMap<String, String> = [
            ("rs", "eSCL"),
            ("UUID", uuid),
            ("ty", "Mock Scanner 9000"),
            ("is", "platen,adf"),
            ("cs", "color,grayscale"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let info = ServiceInfo::new(
            SERVICE_HTTP,
            "Wendeblatt Test Scanner",
            "wendeblatt-test.local.",
            "127.0.0.1",
            18080,
            props,
        )
        .expect("service info");
        announcer.register(info).expect("register");
        std::thread::sleep(Duration::from_millis(300));
        let found = MdnsDiscovery.find_by_uuid(uuid, Duration::from_secs(4));
        let _ = announcer.shutdown();
        // CRW-13: an announcement with a loopback address is dropped, never offered.
        // (Where multicast loopback does not work the result is `None` for another reason.)
        match found {
            Ok(Some(s)) => panic!("a loopback announcement was accepted: {s:?}"),
            Ok(None) => {}
            Err(e) => eprintln!("skipped: {e}"),
        }
    }
}
