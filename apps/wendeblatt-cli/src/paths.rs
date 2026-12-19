//! Where things live (ADR 0011, spec 6.1).
//!
//! * Session store root: `WENDEBLATT_HOME`, else the platform cache directory
//!   (resolved by `wendeblatt_core::session::SessionStore::default_root`).
//! * Config file: `WENDEBLATT_CONFIG` (a file path; for tests and development),
//!   else `~/Library/Application Support/Wendeblatt/config.toml` on macOS and
//!   `$XDG_CONFIG_HOME/wendeblatt/config.toml` elsewhere.
//! * Logs: `<WENDEBLATT_HOME>/logs` if set, else `~/Library/Logs/Wendeblatt` on
//!   macOS and `$XDG_STATE_HOME/wendeblatt/logs` elsewhere.
//! * Taxonomy cache: `<store root>/taxonomy` (v0.2).

use std::path::{Path, PathBuf};

use wendeblatt_core::session::{SessionStore, WENDEBLATT_HOME_ENV};

use crate::error::{CliError, CliResult};

/// Environment variable that overrides the config file path.
pub(crate) const CONFIG_ENV: &str = "WENDEBLATT_CONFIG";

/// All paths printed by `config path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paths {
    pub config: PathBuf,
    pub sessions: PathBuf,
    pub locks: PathBuf,
    pub taxonomy_cache: PathBuf,
    pub logs: PathBuf,
}

fn absolute(p: PathBuf) -> PathBuf {
    std::path::absolute(&p).unwrap_or(p)
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Pure resolution (testable without touching the environment).
pub(crate) fn resolve(
    store_root: &Path,
    config_override: Option<PathBuf>,
    home_override: bool,
    xdg_config: Option<PathBuf>,
    xdg_state: Option<PathBuf>,
    home: Option<&Path>,
    macos: bool,
) -> CliResult<Paths> {
    let need_home = || {
        home.filter(|h| h.is_absolute())
            .map(Path::to_path_buf)
            .ok_or_else(|| CliError::config("HOME is not set"))
    };
    let config = if let Some(p) = config_override {
        p
    } else if macos {
        need_home()?.join("Library/Application Support/Wendeblatt/config.toml")
    } else {
        xdg_config
            .filter(|p| p.is_absolute())
            .map_or_else(|| need_home().map(|h| h.join(".config")), Ok)?
            .join("wendeblatt/config.toml")
    };
    let logs = if home_override {
        store_root.join("logs")
    } else if macos {
        need_home()?.join("Library/Logs/Wendeblatt")
    } else {
        xdg_state
            .filter(|p| p.is_absolute())
            .map_or_else(|| need_home().map(|h| h.join(".local/state")), Ok)?
            .join("wendeblatt/logs")
    };
    Ok(Paths {
        config: absolute(config),
        sessions: store_root.join("sessions"),
        locks: store_root.join("locks"),
        taxonomy_cache: store_root.join("taxonomy"),
        logs: absolute(logs),
    })
}

/// Resolves the paths from the environment. Does not create anything.
pub(crate) fn from_env() -> CliResult<Paths> {
    let root = SessionStore::default_root()?;
    resolve(
        &root,
        env_path(CONFIG_ENV),
        env_path(WENDEBLATT_HOME_ENV).is_some(),
        env_path("XDG_CONFIG_HOME"),
        env_path("XDG_STATE_HOME"),
        env_path("HOME").as_deref(),
        cfg!(target_os = "macos"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn linux_defaults_follow_xdg() {
        let r = resolve(
            &p("/c/app"),
            None,
            false,
            Some(p("/x/config")),
            Some(p("/x/state")),
            Some(&p("/h")),
            false,
        )
        .unwrap();
        assert_eq!(r.config, p("/x/config/wendeblatt/config.toml"));
        assert_eq!(r.logs, p("/x/state/wendeblatt/logs"));
        assert_eq!(r.sessions, p("/c/app/sessions"));
        assert_eq!(r.locks, p("/c/app/locks"));
        assert_eq!(r.taxonomy_cache, p("/c/app/taxonomy"));
        let r = resolve(&p("/c/app"), None, false, None, None, Some(&p("/h")), false).unwrap();
        assert_eq!(r.config, p("/h/.config/wendeblatt/config.toml"));
        assert_eq!(r.logs, p("/h/.local/state/wendeblatt/logs"));
    }

    #[test]
    fn macos_defaults() {
        let r = resolve(
            &p("/c/app"),
            None,
            false,
            None,
            None,
            Some(&p("/Users/me")),
            true,
        )
        .unwrap();
        assert_eq!(
            r.config,
            p("/Users/me/Library/Application Support/Wendeblatt/config.toml")
        );
        assert_eq!(r.logs, p("/Users/me/Library/Logs/Wendeblatt"));
    }

    #[test]
    fn overrides_win() {
        let r = resolve(
            &p("/tmp/w"),
            Some(p("/etc/w.toml")),
            true,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(r.config, p("/etc/w.toml"));
        assert_eq!(r.logs, p("/tmp/w/logs"));
    }

    #[test]
    fn missing_home_is_a_config_error() {
        assert!(resolve(&p("/c"), None, false, None, None, None, false).is_err());
    }
}
