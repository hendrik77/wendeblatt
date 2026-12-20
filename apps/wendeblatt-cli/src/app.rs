//! The per-invocation context: paths, configuration, session store.

use std::path::Path;

use time::OffsetDateTime;
use wendeblatt_core::config::Config;
use wendeblatt_core::session::{HousekeepingReport, SessionStore};
use wendeblatt_paperless::SecretStore;
use wendeblatt_scanner::ScannerDiscovery;

use crate::error::CliResult;
use crate::output::Out;
use crate::paths::{self, Paths};

pub(crate) fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

pub(crate) struct App {
    pub out: Out,
    pub paths: Paths,
    pub config: Config,
    pub store: SessionStore,
    /// The token store (Keychain, or the test store in test builds).
    pub secrets: Box<dyn SecretStore>,
    /// mDNS discovery (a fake in test builds).
    pub discovery: Box<dyn ScannerDiscovery>,
    /// What the startup housekeeping did (`session purge --expired` reports it).
    pub housekeeping: HousekeepingReport,
}

/// Loads the config file. A missing file is an empty configuration (so that
/// `session list` and friends work before anything is set up).
pub(crate) fn load_config(path: &Path) -> CliResult<Config> {
    if path.exists() {
        Ok(Config::load(path)?)
    } else {
        Ok(Config::parse("schema_version = 1\n")?)
    }
}

impl App {
    /// Resolves paths, loads the config, opens the store and runs housekeeping
    /// (TTL purge, stale-lock recovery, crash cleanup), as every command does.
    pub(crate) fn open(out: Out) -> CliResult<App> {
        let paths = paths::from_env()?;
        let config = load_config(&paths.config)?;
        let store = SessionStore::open_default()?.with_limits(config.limits);
        let housekeeping = match store.housekeeping(now(), config.session_ttl_hours) {
            Ok(report) => {
                if !report.expired.is_empty() || !report.recovered.is_empty() {
                    tracing::info!(
                        expired = report.expired.len(),
                        recovered = report.recovered.len(),
                        "housekeeping"
                    );
                }
                report
            }
            Err(e) => {
                tracing::warn!("housekeeping failed: {e}");
                HousekeepingReport::default()
            }
        };
        Ok(App {
            out,
            paths,
            config,
            store,
            secrets: crate::secrets::open(),
            discovery: crate::target::open_discovery(),
            housekeeping,
        })
    }

    pub(crate) fn ttl(&self) -> u32 {
        self.config.session_ttl_hours
    }
}

impl App {
    /// The taxonomy cache of this installation (ADR 0011).
    pub(crate) fn taxonomy_cache(&self) -> wendeblatt_paperless::TaxonomyCache {
        wendeblatt_paperless::TaxonomyCache::new(self.paths.taxonomy_cache.clone())
    }
}
