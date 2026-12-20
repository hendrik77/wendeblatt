//! Format-preserving edits of `config.toml` for `server add|remove` and `scanner add|trust`.
//!
//! The file is edited as text with `toml_edit`, so comments and the order of the
//! user's keys survive. Every result is validated by [`Config::parse`] before it
//! replaces the file, and the replacement is atomic and guarded by the config lock
//! (`<config>.lock`, spec A.4). The opt-in `allow_insecure_http` is never written
//! by this module: it can only be set by hand (ADR 0010).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

use crate::config::{Config, ScannerConfig, ServerConfig};
use crate::error::{Error, Result};
use crate::private::write_private_atomic;

/// How long a config writer waits for the lock (spec A.4).
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// The text of an empty configuration.
pub const EMPTY_CONFIG: &str = "schema_version = 1\n";

fn cfg(message: impl Into<String>) -> Error {
    Error::Config(message.into())
}

/// Adds a `[[servers]]` entry (name, url and optionally `ca_file`).
///
/// # Errors
/// [`Error::Config`] if the name exists or the result is not a valid configuration.
pub fn add_server(text: &str, server: &ServerConfig) -> Result<String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| cfg(format!("not valid TOML: {e}")))?;
    let mut table = Table::new();
    table["name"] = value(server.name.as_str());
    table["url"] = value(server.url.as_str());
    if let Some(ca) = &server.ca_file {
        table["ca_file"] = value(ca.as_str());
    }
    if let Some(item) = doc.get_mut("servers") {
        item.as_array_of_tables_mut()
            .ok_or_else(|| cfg("`servers` is not an array of tables"))?
            .push(table);
    } else {
        let mut array = ArrayOfTables::new();
        array.push(table);
        doc["servers"] = Item::ArrayOfTables(array);
    }
    let out = doc.to_string();
    Config::parse(&out)?;
    Ok(out)
}

/// Adds a `[[scanners]]` entry (name, url and optionally `uuid` and `cert_sha256`).
///
/// # Errors
/// [`Error::Config`] if the name exists or the result is not a valid configuration.
pub fn add_scanner(text: &str, scanner: &ScannerConfig) -> Result<String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| cfg(format!("not valid TOML: {e}")))?;
    let mut table = Table::new();
    table["name"] = value(scanner.name.as_str());
    table["url"] = value(scanner.url.as_str());
    if let Some(uuid) = &scanner.uuid {
        table["uuid"] = value(uuid.as_str());
    }
    if let Some(fp) = &scanner.cert_sha256 {
        table["cert_sha256"] = value(fp.as_str());
    }
    if let Some(item) = doc.get_mut("scanners") {
        item.as_array_of_tables_mut()
            .ok_or_else(|| cfg("`scanners` is not an array of tables"))?
            .push(table);
    } else {
        let mut array = ArrayOfTables::new();
        array.push(table);
        doc["scanners"] = Item::ArrayOfTables(array);
    }
    let out = doc.to_string();
    Config::parse(&out)?;
    Ok(out)
}

/// Sets (or replaces) `cert_sha256` of the scanner `name`, keeping the rest of the file.
///
/// # Errors
/// [`Error::Config`] if there is no such scanner or the result is not valid.
pub fn set_scanner_cert(text: &str, name: &str, fingerprint: &str) -> Result<String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| cfg(format!("not valid TOML: {e}")))?;
    let array = doc
        .get_mut("scanners")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(|| cfg(format!("unknown scanner {name:?}")))?;
    let table = (0..array.len())
        .find(|i| {
            array
                .get(*i)
                .and_then(|t| t.get("name"))
                .and_then(Item::as_str)
                == Some(name)
        })
        .and_then(|i| array.get_mut(i))
        .ok_or_else(|| cfg(format!("unknown scanner {name:?}")))?;
    table["cert_sha256"] = value(fingerprint);
    let out = doc.to_string();
    Config::parse(&out)?;
    Ok(out)
}

/// Removes the `[[servers]]` entry `name`. A `default_server` pointing at it is
/// removed too (the result is reported by the second return value).
///
/// # Errors
/// [`Error::Config`] if there is no such server, a profile still uses it, or the
/// result is not a valid configuration.
pub fn remove_server(text: &str, name: &str) -> Result<(String, bool)> {
    let config = Config::parse(text)?;
    if config.server(name).is_none() {
        return Err(cfg(format!("unknown server {name:?}")));
    }
    if let Some(p) = config
        .profiles
        .iter()
        .find(|p| p.server.as_deref() == Some(name))
    {
        return Err(cfg(format!(
            "profile {:?} uses server {name:?}; change its `server` key first",
            p.slug
        )));
    }
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| cfg(format!("not valid TOML: {e}")))?;
    let array = doc
        .get_mut("servers")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(|| cfg("`servers` is not an array of tables"))?;
    let index = (0..array.len())
        .find(|i| {
            array
                .get(*i)
                .and_then(|t| t.get("name"))
                .and_then(Item::as_str)
                == Some(name)
        })
        .ok_or_else(|| cfg(format!("unknown server {name:?}")))?;
    array.remove(index);
    if array.is_empty() {
        doc.remove("servers");
    }
    let cleared = config.default_server.as_deref() == Some(name);
    if cleared {
        doc.remove("default_server");
    }
    let out = doc.to_string();
    Config::parse(&out)?;
    Ok((out, cleared))
}

fn lock_file(path: &Path) -> Result<File> {
    let lock_path = path.with_file_name(format!(
        "{}.lock",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.toml")
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)
        .map_err(|e| Error::storage("opening the config lock", e))?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(cfg("the configuration file is locked by another process"));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(fs::TryLockError::Error(e)) => {
                return Err(Error::storage("locking the configuration", e));
            }
        }
    }
}

/// Reads the configuration text (an empty configuration if the file is missing),
/// lets `edit` change it and replaces the file atomically with mode `0600`, all
/// under the config lock. Returns whatever `edit` returned next to the new text.
///
/// # Errors
/// Whatever `edit` returns, [`Error::Config`] for a lock timeout, storage errors.
pub fn update_config_file<R>(
    path: &Path,
    edit: impl FnOnce(&str) -> Result<(String, R)>,
) -> Result<R> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|e| Error::storage("creating the configuration directory", e))?;
    }
    let _guard = lock_file(path)?;
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => EMPTY_CONFIG.to_string(),
        Err(e) => return Err(Error::storage("reading the configuration file", e)),
    };
    let (new_text, result) = edit(&text)?;
    write_private_atomic(path, new_text.as_bytes())?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str, url: &str, ca: Option<&str>) -> ServerConfig {
        ServerConfig {
            name: name.into(),
            url: url.into(),
            ca_file: ca.map(Into::into),
            allow_insecure_http: false,
        }
    }

    const BASE: &str = "# my notes\nschema_version = 1\ndefault_server = \"home\"\n\n[[servers]]\nname = \"home\"\nurl = \"https://h.example\" # keep me\n";

    #[test]
    fn add_preserves_comments_and_validates() {
        let out = add_server(BASE, &server("work", "https://w.example", Some("/ca.pem"))).unwrap();
        assert!(out.contains("# my notes"));
        assert!(out.contains("# keep me"));
        let cfg = Config::parse(&out).unwrap();
        assert_eq!(cfg.servers.len(), 2);
        assert_eq!(
            cfg.server("work").unwrap().ca_file.as_deref(),
            Some("/ca.pem")
        );
        assert!(!out.contains("allow_insecure_http"));
    }

    #[test]
    fn add_to_an_empty_config_and_reject_duplicates() {
        let out = add_server(EMPTY_CONFIG, &server("a", "https://a.example", None)).unwrap();
        assert_eq!(Config::parse(&out).unwrap().servers.len(), 1);
        assert!(add_server(&out, &server("a", "https://b.example", None)).is_err());
    }

    #[test]
    fn add_refuses_http_without_the_opt_in() {
        // The validator refuses; the module never writes the opt-in itself.
        assert!(add_server(EMPTY_CONFIG, &server("a", "http://a.example", None)).is_err());
    }

    #[test]
    fn remove_clears_the_default_and_refuses_used_servers() {
        let (out, cleared) = remove_server(BASE, "home").unwrap();
        assert!(cleared);
        assert!(!out.contains("servers"));
        assert!(!out.contains("default_server"));
        assert!(out.contains("# my notes"));
        assert!(remove_server(BASE, "nope").is_err());
        let with_profile = format!("{BASE}\n[[profiles]]\nslug = \"p\"\nserver = \"home\"\n");
        let err = remove_server(&with_profile, "home").unwrap_err();
        assert!(err.to_string().contains("profile \"p\""));
    }

    #[test]
    fn scanners_are_added_and_pinned_without_touching_comments() {
        let fp = "aa:".repeat(31) + "aa";
        let scanner = ScannerConfig {
            name: "epson".into(),
            url: "https://192.0.2.10/eSCL".into(),
            uuid: Some("6d1f0c3e-0000-4000-8000-0123456789ab".into()),
            cert_sha256: Some(fp.clone()),
        };
        let out = add_scanner(BASE, &scanner).unwrap();
        assert!(out.contains("# my notes") && out.contains("# keep me"));
        let cfg = Config::parse(&out).unwrap();
        assert_eq!(cfg.scanner("epson").unwrap(), &scanner);
        assert!(add_scanner(&out, &scanner).is_err(), "duplicate name");
        // Re-pin: replaces the value, keeps the entry.
        let fp2 = "bb:".repeat(31) + "bb";
        let out2 = set_scanner_cert(&out, "epson", &fp2).unwrap();
        assert_eq!(
            Config::parse(&out2)
                .unwrap()
                .scanner("epson")
                .unwrap()
                .cert_sha256
                .as_deref(),
            Some(fp2.as_str())
        );
        assert!(!out2.contains(&fp));
        assert!(set_scanner_cert(&out, "nope", &fp2).is_err());
        assert!(set_scanner_cert(BASE, "epson", &fp2).is_err());
        // An invalid fingerprint never reaches the file.
        assert!(set_scanner_cert(&out, "epson", "not a fingerprint").is_err());
    }

    #[test]
    fn update_writes_atomically_with_mode_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        update_config_file(&path, |t| {
            Ok((add_server(t, &server("a", "https://a.example", None))?, ()))
        })
        .unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(Config::load(&path).unwrap().servers.len(), 1);
    }
}
