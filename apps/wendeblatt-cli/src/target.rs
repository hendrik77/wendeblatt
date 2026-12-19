//! Which scanner a pass talks to, and the scanner key stored in the session
//! (`uuid:<lowercase uuid>` or `url:<normalised url>`, spec A.2).

use wendeblatt_core::config::Config;
use wendeblatt_scanner::escl::normalise_base_url;

use crate::error::{CliError, CliResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScannerTarget {
    /// Normalised eSCL base URL.
    pub url: String,
    /// The scanner key (lock name and manifest value).
    pub key: String,
}

fn normalised(url: &str) -> CliResult<String> {
    normalise_base_url(url).map_err(CliError::from)
}

fn from_entry(entry: &wendeblatt_core::config::ScannerConfig) -> CliResult<ScannerTarget> {
    let url = normalised(&entry.url)?;
    let key = entry
        .uuid
        .as_ref()
        .map_or_else(|| format!("url:{url}"), |u| format!("uuid:{u}"));
    Ok(ScannerTarget { url, key })
}

/// Resolves `--scanner` (or the profile's scanner): a URL, `uuid:<uuid>` or the
/// name of a `[[scanners]]` entry.
pub(crate) fn resolve(config: &Config, reference: Option<&str>) -> CliResult<ScannerTarget> {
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
            Some(entry) => from_entry(entry),
            None => Ok(ScannerTarget {
                key: format!("url:{url}"),
                url,
            }),
        };
    }
    if let Some(uuid) = reference.strip_prefix("uuid:") {
        let uuid = uuid.to_ascii_lowercase();
        return config
            .scanners
            .iter()
            .find(|s| s.uuid.as_deref() == Some(uuid.as_str()))
            .map_or_else(
                || {
                    Err(CliError::config(format!(
                        "no configured scanner has the UUID {uuid} (mDNS discovery is v0.2; \
                         add a [[scanners]] entry with its URL)"
                    )))
                },
                from_entry,
            );
    }
    config.scanner(reference).map_or_else(
        || {
            Err(CliError::config(format!(
                "unknown scanner {reference:?}: not a URL and not the name of a [[scanners]] entry"
            )))
        },
        from_entry,
    )
}

/// Resolves the scanner key stored in a session manifest.
pub(crate) fn from_key(config: &Config, key: Option<&str>) -> CliResult<ScannerTarget> {
    match key {
        Some(k) if k.starts_with("url:") => resolve(config, Some(&k["url:".len()..])),
        Some(k) if k.starts_with("uuid:") => resolve(config, Some(k)),
        _ => Err(CliError::config(
            "the session has no scanner recorded; restart pass 1 with --scanner",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::parse(
            r#"
schema_version = 1
[[scanners]]
name = "office"
url = "http://192.168.1.50:80/eSCL"
uuid = "6d1f0c3e-0000-4000-8000-0123456789ab"
[[scanners]]
name = "tailnet"
url = "http://printer.example.ts.net/eSCL"
"#,
        )
        .unwrap()
    }

    #[test]
    fn names_urls_and_uuids_resolve() {
        let c = config();
        let by_name = resolve(&c, Some("office")).unwrap();
        assert_eq!(by_name.url, "http://192.168.1.50/eSCL");
        assert_eq!(by_name.key, "uuid:6d1f0c3e-0000-4000-8000-0123456789ab");
        assert_eq!(
            resolve(&c, Some("uuid:6D1F0C3E-0000-4000-8000-0123456789AB")).unwrap(),
            by_name
        );
        // A URL that matches a configured scanner picks up its UUID pin.
        assert_eq!(
            resolve(&c, Some("http://192.168.1.50/eSCL/")).unwrap(),
            by_name
        );
        let ts = resolve(&c, Some("tailnet")).unwrap();
        assert_eq!(ts.key, "url:http://printer.example.ts.net/eSCL");
        let manual = resolve(&c, Some("HTTP://10.0.0.9:8080/rs")).unwrap();
        assert_eq!(manual.key, "url:http://10.0.0.9:8080/rs");
    }

    #[test]
    fn unknown_references_are_config_errors() {
        let c = config();
        for r in [
            None,
            Some("nope"),
            Some("uuid:00000000-0000-4000-8000-000000000000"),
        ] {
            assert_eq!(resolve(&c, r).unwrap_err().code.as_u8(), 60);
        }
    }

    #[test]
    fn manifest_keys_round_trip() {
        let c = config();
        let t = from_key(&c, Some("url:http://10.0.0.9:8080/rs")).unwrap();
        assert_eq!(t.url, "http://10.0.0.9:8080/rs");
        assert!(from_key(&c, None).is_err());
        assert!(from_key(&c, Some("weird")).is_err());
    }
}
