//! Which scanner a pass talks to, and the scanner key stored in the session
//! (`uuid:<lowercase uuid>` or `url:<normalised url>`, spec A.2).

use std::time::Duration;

use wendeblatt_core::ExitCode;
use wendeblatt_core::config::{Config, ScannerConfig};
use wendeblatt_scanner::escl::{EsclOptions, EsclScanner, normalise_base_url};
use wendeblatt_scanner::tls::Fingerprint;
use wendeblatt_scanner::{MdnsDiscovery, ScannerDiscovery, test_discovery_from_env};

use crate::error::{CliError, CliResult};

/// How long a scan waits for mDNS to find a scanner that is pinned by UUID. The stored
/// URL is the fallback, so this only bounds the delay when the scanner is not announcing.
const RESOLVE_WAIT: Duration = Duration::from_secs(3);

/// The discovery for this process: real mDNS, or the file-backed fake in test builds.
pub(crate) fn open_discovery() -> Box<dyn ScannerDiscovery> {
    test_discovery_from_env().unwrap_or_else(|| Box::new(MdnsDiscovery))
}

/// How the URL of a target was found (reported by `doctor` and `scanner info`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    /// A URL given by the user or stored without a UUID.
    Manual,
    /// Resolved through mDNS from the pinned UUID.
    Discovered,
    /// Pinned by UUID, but mDNS did not find it: the stored URL is used.
    StoredUrl,
}

impl Via {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Via::Manual => "manual",
            Via::Discovered => "mdns",
            Via::StoredUrl => "mdns-fallback-to-stored-url",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScannerTarget {
    /// Normalised eSCL base URL.
    pub url: String,
    /// The scanner key (lock name and manifest value).
    pub key: String,
    /// Pinned certificate fingerprint (colon-separated SHA-256), for `https://` URLs.
    pub cert_sha256: Option<String>,
    /// How the URL was found.
    pub via: Via,
}

impl ScannerTarget {
    /// An eSCL client for this target.
    pub(crate) fn connect(&self, mut opts: EsclOptions) -> CliResult<EsclScanner> {
        if is_https(&self.url) {
            let Some(pin) = &self.cert_sha256 else {
                return Err(CliError::new(
                    ExitCode::TlsOrTransportPolicy,
                    "this https:// scanner has no pinned certificate",
                )
                .with_hint(
                    "Pin it with: wendeblatt scanner add <name> --url <url> (or, for a scanner \
                     already in the config: wendeblatt scanner trust <name>)",
                ));
            };
            opts.pinned_certificate = Some(Fingerprint::parse(pin)?);
        }
        Ok(EsclScanner::new(&self.url, opts)?)
    }
}

fn normalised(url: &str) -> CliResult<String> {
    normalise_base_url(url).map_err(CliError::from)
}

fn is_https(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("https://")
}

/// The URL for a configured scanner: through mDNS if it has a UUID, else (or if mDNS
/// finds nothing) the stored URL. The scheme of the stored URL is kept: a pinned
/// `https://` scanner never silently falls back to `http://`.
fn locate(entry: &ScannerConfig, discovery: &dyn ScannerDiscovery) -> CliResult<(String, Via)> {
    let stored = normalised(&entry.url)?;
    let Some(uuid) = entry.uuid.as_deref() else {
        return Ok((stored, Via::Manual));
    };
    match discovery.find_by_uuid(uuid, RESOLVE_WAIT) {
        Ok(Some(found)) => match found.url_for(is_https(&stored)).map(normalised) {
            Some(url) => Ok((url?, Via::Discovered)),
            None => Ok((stored, Via::StoredUrl)),
        },
        Ok(None) => Ok((stored, Via::StoredUrl)),
        Err(e) => {
            tracing::info!("mDNS lookup failed, using the stored URL: {e}");
            Ok((stored, Via::StoredUrl))
        }
    }
}

fn from_entry(entry: &ScannerConfig, discovery: &dyn ScannerDiscovery) -> CliResult<ScannerTarget> {
    let (url, via) = locate(entry, discovery)?;
    let key = entry.uuid.as_ref().map_or_else(
        || {
            format!(
                "url:{}",
                normalised(&entry.url).unwrap_or_else(|_| url.clone())
            )
        },
        |u| format!("uuid:{u}"),
    );
    Ok(ScannerTarget {
        url,
        key,
        cert_sha256: entry.cert_sha256.clone(),
        via,
    })
}

/// A device that is not in the config, found by mDNS (`--scanner uuid:<uuid>`). Only
/// plain HTTP is used: an `https://` endpoint needs a pinned certificate first.
fn from_discovery(uuid: &str, discovery: &dyn ScannerDiscovery) -> CliResult<ScannerTarget> {
    let not_found = || {
        CliError::new(
            ExitCode::Config,
            format!(
                "no configured scanner has the UUID {uuid} and mDNS did not find it; \
                 add one with: wendeblatt scanner add <name> --url <url> --uuid {uuid}"
            ),
        )
    };
    let found = discovery
        .find_by_uuid(uuid, RESOLVE_WAIT)
        .ok()
        .flatten()
        .ok_or_else(not_found)?;
    let Some(http) = found.http_url.as_deref() else {
        return Err(CliError::new(
            ExitCode::TlsOrTransportPolicy,
            format!("the scanner {uuid} only offers HTTPS and has no pinned certificate"),
        )
        .with_hint(format!(
            "Pin it first: wendeblatt scanner add <name> --uuid {uuid}"
        )));
    };
    Ok(ScannerTarget {
        url: normalised(http)?,
        key: format!("uuid:{uuid}"),
        cert_sha256: None,
        via: Via::Discovered,
    })
}

/// Resolves `--scanner` (or the profile's scanner): a URL, `uuid:<uuid>` or the
/// name of a `[[scanners]]` entry.
pub(crate) fn resolve(
    config: &Config,
    reference: Option<&str>,
    discovery: &dyn ScannerDiscovery,
) -> CliResult<ScannerTarget> {
    let Some(reference) = reference else {
        return Err(CliError::config(
            "no scanner is configured for this profile; pass --scanner <url> \
             or set `scanner` in the profile",
        ));
    };
    let lower = reference.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let url = normalised(reference)?;
        let known = config
            .scanners
            .iter()
            .find(|s| normalised(&s.url).is_ok_and(|u| u == url));
        return match known {
            Some(entry) => from_entry(entry, discovery),
            None => Ok(ScannerTarget {
                key: format!("url:{url}"),
                url,
                cert_sha256: None,
                via: Via::Manual,
            }),
        };
    }
    if let Some(uuid) = reference.strip_prefix("uuid:") {
        let uuid = uuid.to_ascii_lowercase();
        return match config
            .scanners
            .iter()
            .find(|s| s.uuid.as_deref() == Some(uuid.as_str()))
        {
            Some(entry) => from_entry(entry, discovery),
            None if wendeblatt_core::config::is_uuid(&uuid) => from_discovery(&uuid, discovery),
            None => Err(CliError::config(format!("{uuid:?} is not a valid UUID"))),
        };
    }
    config.scanner(reference).map_or_else(
        || {
            Err(CliError::config(format!(
                "unknown scanner {reference:?}: not a URL, not `uuid:<uuid>` and not the name \
                 of a [[scanners]] entry"
            )))
        },
        |entry| from_entry(entry, discovery),
    )
}

/// Resolves the scanner key stored in a session manifest.
pub(crate) fn from_key(
    config: &Config,
    key: Option<&str>,
    discovery: &dyn ScannerDiscovery,
) -> CliResult<ScannerTarget> {
    match key {
        Some(k) if k.starts_with("url:") => resolve(config, Some(&k["url:".len()..]), discovery),
        Some(k) if k.starts_with("uuid:") => resolve(config, Some(k), discovery),
        _ => Err(CliError::config(
            "the session has no scanner recorded; restart pass 1 with --scanner",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wendeblatt_scanner::StaticDiscovery;
    use wendeblatt_scanner::discovery::{Service, TxtInfo, merge};

    const UUID: &str = "6d1f0c3e-0000-4000-8000-0123456789ab";

    fn config() -> Config {
        Config::parse(&format!(
            r#"
schema_version = 1
[[scanners]]
name = "office"
url = "http://192.0.2.50:80/eSCL"
uuid = "{UUID}"
[[scanners]]
name = "tailnet"
url = "http://printer.example.ts.net/eSCL"
"#
        ))
        .unwrap()
    }

    fn nothing() -> StaticDiscovery {
        StaticDiscovery::default()
    }

    fn found(url: &str, https: bool) -> StaticDiscovery {
        StaticDiscovery {
            scanners: merge(vec![Service {
                instance: "Found".into(),
                https,
                url: url.into(),
                txt: TxtInfo {
                    uuid: Some(UUID.into()),
                    ..TxtInfo::default()
                },
            }]),
        }
    }

    #[test]
    fn names_urls_and_uuids_resolve_without_discovery() {
        let c = config();
        let d = nothing();
        let by_name = resolve(&c, Some("office"), &d).unwrap();
        assert_eq!(by_name.url, "http://192.0.2.50/eSCL");
        assert_eq!(by_name.key, format!("uuid:{UUID}"));
        assert_eq!(by_name.via, Via::StoredUrl);
        assert_eq!(
            resolve(&c, Some(&format!("uuid:{}", UUID.to_uppercase())), &d).unwrap(),
            by_name
        );
        // A URL that matches a configured scanner picks up its UUID pin.
        assert_eq!(
            resolve(&c, Some("http://192.0.2.50/eSCL/"), &d).unwrap(),
            by_name
        );
        let ts = resolve(&c, Some("tailnet"), &d).unwrap();
        assert_eq!(ts.key, "url:http://printer.example.ts.net/eSCL");
        assert_eq!(ts.via, Via::Manual);
        let manual = resolve(&c, Some("HTTP://10.0.0.9:8080/rs"), &d).unwrap();
        assert_eq!(manual.key, "url:http://10.0.0.9:8080/rs");
    }

    #[test]
    fn a_uuid_pin_is_resolved_through_mdns_with_the_stored_scheme() {
        let c = config();
        let moved = resolve(&c, Some("office"), &found("http://192.0.2.77/eSCL", false)).unwrap();
        assert_eq!(moved.url, "http://192.0.2.77/eSCL");
        assert_eq!(moved.key, format!("uuid:{UUID}"));
        assert_eq!(moved.via, Via::Discovered);
        // The device only announces https now: the stored http URL stays.
        let only_https =
            resolve(&c, Some("office"), &found("https://192.0.2.77/eSCL", true)).unwrap();
        assert_eq!(only_https.url, "http://192.0.2.50/eSCL");
        assert_eq!(only_https.via, Via::StoredUrl);
    }

    #[test]
    fn a_bare_uuid_uses_mdns_and_only_plain_http() {
        let c = config();
        let other = "00000000-0000-4000-8000-000000000001";
        let err = resolve(&c, Some(&format!("uuid:{other}")), &nothing()).unwrap_err();
        assert_eq!(err.code.as_u8(), 60);
        let mut d = found("http://192.0.2.9/eSCL", false);
        d.scanners[0].uuid = Some(other.into());
        let t = resolve(&c, Some(&format!("uuid:{other}")), &d).unwrap();
        assert_eq!(
            (t.url.as_str(), t.via),
            ("http://192.0.2.9/eSCL", Via::Discovered)
        );
        let mut d = found("https://192.0.2.9/eSCL", true);
        d.scanners[0].uuid = Some(other.into());
        let err = resolve(&c, Some(&format!("uuid:{other}")), &d).unwrap_err();
        assert_eq!(err.code.as_u8(), 31);
        assert!(resolve(&c, Some("uuid:nonsense"), &nothing()).is_err());
    }

    #[test]
    fn unknown_references_are_config_errors() {
        let c = config();
        for r in [None, Some("nope")] {
            assert_eq!(resolve(&c, r, &nothing()).unwrap_err().code.as_u8(), 60);
        }
    }

    #[test]
    fn manifest_keys_round_trip() {
        let c = config();
        let t = from_key(&c, Some("url:http://10.0.0.9:8080/rs"), &nothing()).unwrap();
        assert_eq!(t.url, "http://10.0.0.9:8080/rs");
        assert!(from_key(&c, None, &nothing()).is_err());
        assert!(from_key(&c, Some("weird"), &nothing()).is_err());
    }
}
