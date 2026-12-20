//! The `config.toml` model (ADR 0011 appendix).
//!
//! Parsing is strict: unknown keys are errors (a typo in a security option must
//! not be ignored), references must resolve and values must be in range. Secrets
//! never appear in this file.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::limits::Limits;
use crate::session::Options;

/// The `schema_version` this build understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Simplex or duplex scanning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Two passes, interleaved.
    Duplex,
    /// One pass, no flip.
    Simplex,
}

/// Colour mode of a scan profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    /// Full colour.
    Color,
    /// 8-bit greyscale.
    Greyscale,
    /// Black and white, produced client-side from greyscale.
    Bw,
}

/// Paper size of a scan profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaperSize {
    /// The full region the ADF advertises.
    AdfMax,
    /// ISO A4.
    A4,
    /// US Letter.
    Letter,
    /// US Legal.
    Legal,
}

impl PaperSize {
    /// The scan region in 1/300 inch (width, height) for an explicit size; `None` for
    /// [`PaperSize::AdfMax`] (the full region the feeder advertises).
    pub const fn region_300(self) -> Option<(u32, u32)> {
        match self {
            PaperSize::AdfMax => None,
            // 210 x 297 mm.
            PaperSize::A4 => Some((2480, 3508)),
            // 8.5 x 11 in.
            PaperSize::Letter => Some((2550, 3300)),
            // 8.5 x 14 in.
            PaperSize::Legal => Some((2550, 4200)),
        }
    }
}

/// What to do with a flagged blank back of the last paired sheet (spec 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrailingBlankPolicy {
    /// Stop headless sends until a decision is stored (default).
    Ask,
    /// Keep the page, marked.
    Keep,
    /// Omit the page from the PDF.
    Drop,
}

/// A Paperless-ngx server entry. Contains no secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Name, grammar `[a-z0-9][a-z0-9-]{0,31}`; also the Keychain account suffix.
    pub name: String,
    /// Base URL (`https://`, or `http://` with `allow_insecure_http`).
    pub url: String,
    /// Optional PEM root trusted for this server only.
    #[serde(default)]
    pub ca_file: Option<String>,
    /// Opt-in for plain `http://` (ADR 0010); only settable by editing the file.
    #[serde(default)]
    pub allow_insecure_http: bool,
}

/// A scanner entry (manual URL and pins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScannerConfig {
    /// Name, same grammar as server names.
    pub name: String,
    /// eSCL base URL including the root path.
    pub url: String,
    /// Device UUID (lowercase), the pin when present.
    #[serde(default)]
    pub uuid: Option<String>,
    /// Colon-separated SHA-256 of the device certificate (`_uscans`).
    #[serde(default)]
    pub cert_sha256: Option<String>,
}

fn default_dpi() -> u32 {
    300
}
fn default_true() -> bool {
    true
}
fn default_threshold() -> f64 {
    0.005
}
fn default_bw_threshold() -> u8 {
    128
}
fn default_mode() -> Mode {
    Mode::Duplex
}
fn default_color() -> ColorMode {
    ColorMode::Greyscale
}
fn default_paper() -> PaperSize {
    PaperSize::AdfMax
}
fn default_policy() -> TrailingBlankPolicy {
    TrailingBlankPolicy::Ask
}
fn default_ttl() -> u32 {
    24
}

/// A scan profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileConfig {
    /// Stable slug `[a-z0-9-]{1,64}`.
    pub slug: String,
    /// Display name (defaults to the slug).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Scanner name (a `[[scanners]]` entry).
    #[serde(default)]
    pub scanner: Option<String>,
    /// Server name for `send`.
    #[serde(default)]
    pub server: Option<String>,
    /// Duplex (default) or simplex.
    #[serde(default = "default_mode")]
    pub mode: Mode,
    /// Resolution in dpi, 75 to 1200.
    #[serde(default = "default_dpi")]
    pub resolution_dpi: u32,
    /// Colour mode.
    #[serde(default = "default_color")]
    pub color_mode: ColorMode,
    /// Paper size.
    #[serde(default = "default_paper")]
    pub paper_size: PaperSize,
    /// Back sides arrive in reverse order (default true).
    #[serde(default = "default_true")]
    pub reverse_back_order: bool,
    /// Rotate back pages by 180 degrees (default false).
    #[serde(default)]
    pub rotate_back_180: bool,
    /// Black-and-white cut-off, 1 to 255: in `color_mode = "bw"` a greyscale pixel
    /// at or above this value becomes white, a darker one black.
    #[serde(default = "default_bw_threshold")]
    pub bw_threshold: u8,
    /// Maximum ink fraction of a blank page, 0.0 to 0.2.
    #[serde(default = "default_threshold")]
    pub blank_threshold: f64,
    /// Trailing-blank policy.
    #[serde(default = "default_policy")]
    pub trailing_blank_back: TrailingBlankPolicy,
    /// Default Paperless tag IDs.
    #[serde(default)]
    pub default_tags: Vec<u32>,
}

impl ProfileConfig {
    /// The display name, falling back to the slug.
    pub fn display_name(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.slug)
    }

    /// The snapshot stored in a new session manifest (Appendix A.2).
    /// `scanner_key` is `uuid:<uuid>` or `url:<url>` as resolved by the caller.
    pub fn session_options(&self, scanner_key: Option<String>) -> Options {
        Options {
            profile_slug: self.slug.clone(),
            mode: self.mode,
            scanner: scanner_key,
            resolution_dpi: self.resolution_dpi,
            color_mode: self.color_mode,
            reverse_back_order: self.reverse_back_order,
            rotate_back_180: self.rotate_back_180,
            blank_threshold: self.blank_threshold,
            paper_size: self.paper_size,
            bw_threshold: self.bw_threshold,
            trailing_blank_back: self.trailing_blank_back,
        }
    }
}

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// File format version; must be [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Default server name.
    #[serde(default)]
    pub default_server: Option<String>,
    /// Session TTL in hours, 1 to 168 (default 24).
    #[serde(default = "default_ttl")]
    pub session_ttl_hours: u32,
    /// Paperless servers.
    #[serde(default)]
    pub servers: Vec<ServerConfig>,
    /// Scanners.
    #[serde(default)]
    pub scanners: Vec<ScannerConfig>,
    /// Scan profiles.
    #[serde(default)]
    pub profiles: Vec<ProfileConfig>,
    /// Safety limits.
    #[serde(default)]
    pub limits: Limits,
}

fn cfg_err(msg: impl Into<String>) -> Error {
    Error::Config(msg.into())
}

/// Whether `s` matches `[a-z0-9][a-z0-9-]{0,31}`.
pub fn is_valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Whether `s` matches `[a-z0-9-]{1,64}`.
pub fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn check_url(what: &str, url: &str) -> Result<bool> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(cfg_err(format!(
            "{what}: URL must start with http:// or https://"
        )));
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty()
        || authority.contains('@')
        || url.contains(['?', '#'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(cfg_err(format!(
            "{what}: URL must have a host and no credentials, query, fragment or spaces"
        )));
    }
    Ok(https)
}

/// Whether `s` is a lowercase UUID (`8-4-4-4-12` hex digits).
pub fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    let lens = [8, 4, 4, 4, 12];
    parts.len() == 5
        && parts.iter().zip(lens).all(|(p, l)| {
            p.len() == l
                && p.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

fn is_fingerprint(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    parts.len() == 32
        && parts.iter().all(|p| {
            p.len() == 2
                && p.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

impl Config {
    /// Parses and validates a configuration.
    ///
    /// # Errors
    /// [`Error::Config`] (exit 60) with a precise message.
    pub fn parse(text: &str) -> Result<Config> {
        let table: toml::Table = text
            .parse()
            .map_err(|e| cfg_err(format!("not valid TOML: {e}")))?;
        match table.get("schema_version") {
            Some(toml::Value::Integer(v)) if *v == i64::from(SCHEMA_VERSION) => {}
            Some(toml::Value::Integer(v)) => {
                return Err(cfg_err(format!(
                    "unsupported schema_version {v} (this build understands {SCHEMA_VERSION})"
                )));
            }
            _ => return Err(cfg_err("schema_version is required and must be an integer")),
        }
        let cfg: Config = toml::from_str(text).map_err(|e| cfg_err(e.to_string()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Reads, parses and validates a configuration file.
    ///
    /// # Errors
    /// [`Error::Config`] for content problems, [`Error::Storage`] for I/O errors.
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::storage("reading the configuration file", e))?;
        Self::parse(&text)
    }

    /// Looks a profile up by slug.
    pub fn profile(&self, slug: &str) -> Option<&ProfileConfig> {
        self.profiles.iter().find(|p| p.slug == slug)
    }

    /// Looks a server up by name.
    pub fn server(&self, name: &str) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.name == name)
    }

    /// Looks a scanner up by name.
    pub fn scanner(&self, name: &str) -> Option<&ScannerConfig> {
        self.scanners.iter().find(|s| s.name == name)
    }

    fn validate(&self) -> Result<()> {
        if !(1..=168).contains(&self.session_ttl_hours) {
            return Err(cfg_err("session_ttl_hours must be 1..=168"));
        }
        self.limits.validate().map_err(cfg_err)?;
        self.validate_servers()?;
        self.validate_scanners()?;
        self.validate_profiles()?;
        if let Some(d) = &self.default_server
            && self.server(d).is_none()
        {
            return Err(cfg_err(format!("default_server {d:?} is not defined")));
        }
        Ok(())
    }

    fn validate_servers(&self) -> Result<()> {
        let mut names = HashSet::new();
        for s in &self.servers {
            if !is_valid_name(&s.name) {
                return Err(cfg_err(format!(
                    "server name {:?} must match [a-z0-9][a-z0-9-]{{0,31}}",
                    s.name
                )));
            }
            if !names.insert(&s.name) {
                return Err(cfg_err(format!("duplicate server name {:?}", s.name)));
            }
            let https = check_url(&format!("server {:?}", s.name), &s.url)?;
            if !https && !s.allow_insecure_http {
                return Err(cfg_err(format!(
                    "server {:?} uses http:// without allow_insecure_http = true",
                    s.name
                )));
            }
        }
        Ok(())
    }

    fn validate_scanners(&self) -> Result<()> {
        let mut names = HashSet::new();
        for s in &self.scanners {
            if !is_valid_name(&s.name) {
                return Err(cfg_err(format!(
                    "scanner name {:?} must match [a-z0-9][a-z0-9-]{{0,31}}",
                    s.name
                )));
            }
            if !names.insert(&s.name) {
                return Err(cfg_err(format!("duplicate scanner name {:?}", s.name)));
            }
            check_url(&format!("scanner {:?}", s.name), &s.url)?;
            if s.uuid.as_deref().is_some_and(|u| !is_uuid(u)) {
                return Err(cfg_err(format!(
                    "scanner {:?}: uuid must be a lowercase UUID",
                    s.name
                )));
            }
            if s.cert_sha256.as_deref().is_some_and(|f| !is_fingerprint(f)) {
                return Err(cfg_err(format!(
                    "scanner {:?}: cert_sha256 must be 32 lowercase hex bytes separated by ':'",
                    s.name
                )));
            }
        }
        Ok(())
    }

    fn validate_profiles(&self) -> Result<()> {
        let mut slugs = HashSet::new();
        for p in &self.profiles {
            if !is_valid_slug(&p.slug) {
                return Err(cfg_err(format!(
                    "profile slug {:?} must match [a-z0-9-]{{1,64}}",
                    p.slug
                )));
            }
            if !slugs.insert(&p.slug) {
                return Err(cfg_err(format!("duplicate profile slug {:?}", p.slug)));
            }
            if let Some(n) = &p.display_name
                && (n.is_empty() || n.chars().count() > 80 || n.chars().any(char::is_control))
            {
                return Err(cfg_err(format!(
                    "profile {:?}: display_name must be 1..=80 characters without control characters",
                    p.slug
                )));
            }
            if !(75..=1200).contains(&p.resolution_dpi) {
                return Err(cfg_err(format!(
                    "profile {:?}: resolution_dpi must be 75..=1200",
                    p.slug
                )));
            }
            if p.bw_threshold == 0 {
                return Err(cfg_err(format!(
                    "profile {:?}: bw_threshold must be 1..=255",
                    p.slug
                )));
            }
            if !(0.0..=0.2).contains(&p.blank_threshold) {
                return Err(cfg_err(format!(
                    "profile {:?}: blank_threshold must be 0.0..=0.2",
                    p.slug
                )));
            }
            if let Some(sc) = &p.scanner
                && self.scanner(sc).is_none()
            {
                return Err(cfg_err(format!(
                    "profile {:?}: unknown scanner {sc:?}",
                    p.slug
                )));
            }
            if let Some(sv) = &p.server
                && self.server(sv).is_none()
            {
                return Err(cfg_err(format!(
                    "profile {:?}: unknown server {sv:?}",
                    p.slug
                )));
            }
            let mut tags = HashSet::new();
            if !p.default_tags.iter().all(|t| *t > 0 && tags.insert(*t)) {
                return Err(cfg_err(format!(
                    "profile {:?}: default_tags must be distinct positive IDs",
                    p.slug
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> String {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/examples/config.example.toml"
        );
        std::fs::read_to_string(path).expect("docs/examples/config.example.toml")
    }

    #[test]
    fn the_documented_example_parses() {
        let cfg = Config::parse(&example()).unwrap();
        assert_eq!(cfg.servers.len(), 2);
        assert_eq!(cfg.profiles.len(), 2);
        let p = cfg.profile("invoice-300").unwrap();
        assert_eq!(p.mode, Mode::Duplex);
        assert_eq!(p.default_tags, vec![3, 7]);
        assert!((p.blank_threshold - 0.005).abs() < f64::EPSILON);
        assert_eq!(cfg.limits, Limits::default());
        let q = cfg.profile("quick-simplex").unwrap();
        assert_eq!(q.mode, Mode::Simplex);
        assert!(q.reverse_back_order, "default true");
        assert_eq!(q.trailing_blank_back, TrailingBlankPolicy::Ask);
        assert_eq!(q.display_name(), "Quick simplex 200 dpi");
    }

    #[test]
    fn profile_snapshot_has_the_manifest_options() {
        let cfg = Config::parse(&example()).unwrap();
        let o = cfg
            .profile("invoice-300")
            .unwrap()
            .session_options(Some("uuid:x".into()));
        assert_eq!(o.profile_slug, "invoice-300");
        assert_eq!(o.resolution_dpi, 300);
        assert_eq!(o.scanner.as_deref(), Some("uuid:x"));
    }

    fn base() -> String {
        "schema_version = 1\n".to_string()
    }

    fn err(extra: &str) -> String {
        Config::parse(&format!("{}{extra}", base()))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn schema_version_is_enforced() {
        assert!(Config::parse("").is_err());
        let e = Config::parse("schema_version = 2\n").unwrap_err();
        assert!(e.to_string().contains("unsupported schema_version 2"));
        assert_eq!(e.exit_code().as_u8(), 60);
        assert!(Config::parse("schema_version = 1\n").is_ok());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(err("allow_http = true\n").contains("allow_http"));
        assert!(
            err("[[servers]]\nname=\"a\"\nurl=\"https://h\"\nallow_insecure_htpp=true\n")
                .contains("allow_insecure_htpp")
        );
    }

    #[test]
    fn http_needs_the_opt_in() {
        assert!(
            err("[[servers]]\nname=\"a\"\nurl=\"http://h:8000\"\n").contains("allow_insecure_http")
        );
        assert!(
            Config::parse(&format!(
                "{}[[servers]]\nname=\"a\"\nurl=\"http://h:8000\"\nallow_insecure_http=true\n",
                base()
            ))
            .is_ok()
        );
    }

    #[test]
    fn urls_are_checked() {
        for bad in [
            "ftp://h",
            "https://",
            "https://u:p@h",
            "https://h/?x=1",
            "https://h /x",
            "h",
        ] {
            let e = err(&format!("[[servers]]\nname=\"a\"\nurl=\"{bad}\"\n"));
            assert!(e.contains("URL"), "{bad}: {e}");
        }
    }

    #[test]
    fn name_and_slug_grammar() {
        assert!(is_valid_name("home"));
        assert!(is_valid_name("a-1"));
        assert!(!is_valid_name("-a"));
        assert!(!is_valid_name("A"));
        assert!(!is_valid_name("a:b"));
        assert!(!is_valid_name(&"a".repeat(33)));
        assert!(!is_valid_name(""));
        assert!(is_valid_slug("-a-"));
        assert!(is_valid_slug(&"a".repeat(64)));
        assert!(!is_valid_slug(&"a".repeat(65)));
        assert!(!is_valid_slug("a_b"));
    }

    #[test]
    fn duplicates_and_references_are_rejected() {
        assert!(err("[[profiles]]\nslug=\"a\"\n[[profiles]]\nslug=\"a\"\n").contains("duplicate"));
        assert!(err("[[profiles]]\nslug=\"a\"\nscanner=\"nope\"\n").contains("unknown scanner"));
        assert!(err("[[profiles]]\nslug=\"a\"\nserver=\"nope\"\n").contains("unknown server"));
        assert!(err("default_server=\"nope\"\n").contains("default_server"));
    }

    #[test]
    fn ranges_are_enforced() {
        assert!(err("session_ttl_hours = 0\n").contains("session_ttl_hours"));
        assert!(err("session_ttl_hours = 169\n").contains("session_ttl_hours"));
        assert!(err("[[profiles]]\nslug=\"a\"\nresolution_dpi=50\n").contains("resolution_dpi"));
        assert!(err("[[profiles]]\nslug=\"a\"\nblank_threshold=0.5\n").contains("blank_threshold"));
        assert!(err("[[profiles]]\nslug=\"a\"\nbw_threshold=0\n").contains("bw_threshold"));
        assert!(err("[[profiles]]\nslug=\"a\"\nbw_threshold=256\n").contains("bw_threshold"));
        assert!(err("[limits]\nmax_pages_per_pass = 0\n").contains("max_pages_per_pass"));
        assert!(err("[[profiles]]\nslug=\"a\"\ndefault_tags=[1,1]\n").contains("default_tags"));
    }

    #[test]
    fn scanner_pins_are_checked() {
        assert!(
            err("[[scanners]]\nname=\"s\"\nurl=\"http://h/eSCL\"\nuuid=\"XYZ\"\n").contains("uuid")
        );
        assert!(
            err("[[scanners]]\nname=\"s\"\nurl=\"https://h/eSCL\"\ncert_sha256=\"aa\"\n")
                .contains("cert_sha256")
        );
    }

    #[test]
    fn paper_sizes_map_to_regions_in_300ths_of_an_inch() {
        assert_eq!(PaperSize::AdfMax.region_300(), None);
        assert_eq!(PaperSize::A4.region_300(), Some((2480, 3508)));
        assert_eq!(PaperSize::Letter.region_300(), Some((2550, 3300)));
        assert_eq!(PaperSize::Legal.region_300(), Some((2550, 4200)));
    }

    #[test]
    fn integer_blank_threshold_is_accepted() {
        // TOML `0` is an integer; users will write it.
        let cfg = Config::parse(&format!(
            "{}[[profiles]]\nslug=\"a\"\nblank_threshold=0\n",
            base()
        ));
        assert!(cfg.is_ok(), "{cfg:?}");
    }
}
