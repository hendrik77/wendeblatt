//! The [`SecretStore`] trait and its platform-independent implementations
//! (spec 10.1, ADR 0010).
//!
//! Tokens are stored per server under the account `paperless:<server-name>`. The
//! macOS Keychain implementation lives in the CLI (`apps/wendeblatt-cli`, macOS-only
//! module, spec 12). Here:
//!
//! * [`MemoryStore`]: in memory, for unit tests.
//! * [`UnavailableStore`]: what a build without a Keychain (Linux) uses. It never
//!   stores anything and answers every call with a clear error, so a release binary
//!   can **not** silently fall back to a plaintext or environment-based store.
//! * `test_store_from_env` (cargo feature `test-store`): a file-backed store that the
//!   integration tests of the CLI binary select with an environment variable. The
//!   feature is off in every release build; without it the function returns `None`
//!   and the environment variable is not even in the binary.

use std::collections::HashMap;
use std::sync::Mutex;

use wendeblatt_core::{ExitCode, Secret};

/// The Keychain service name (spec 10.1).
pub const KEYCHAIN_SERVICE: &str = "io.github.hendrik77.wendeblatt";

/// The account (item name) under which the token of server `name` is stored.
pub fn account_for(server: &str) -> String {
    format!("paperless:{server}")
}

/// Why a secret could not be read or written (all exit 40).
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// The store is locked, access was denied or the user cancelled a prompt.
    #[error("the secret store refused access: {0}")]
    Denied(String),
    /// There is no usable secret store on this platform or in this session.
    #[error("no secret store is available: {0}")]
    Unavailable(String),
    /// Any other failure of the backend.
    #[error("the secret store failed: {0}")]
    Backend(String),
}

impl SecretError {
    /// Always exit code 40 (`keychain`).
    pub fn exit_code(&self) -> ExitCode {
        ExitCode::Keychain
    }

    /// A next step for humans.
    pub fn hint(&self) -> &'static str {
        match self {
            SecretError::Denied(_) => {
                "Unlock the login Keychain (open Keychain Access, or log in again), and allow \
                 access when macOS asks. Over SSH the Keychain is often locked: run \
                 `security unlock-keychain` first."
            }
            SecretError::Unavailable(_) => {
                "Tokens are stored in the macOS Keychain; this build or session has none. \
                 Wendeblatt never keeps tokens in files or environment variables."
            }
            SecretError::Backend(_) => "Run with -vv for details, or see `wendeblatt doctor`.",
        }
    }
}

/// Storage for the API token of each server.
pub trait SecretStore: Send + Sync {
    /// A short name for diagnostics (`doctor`).
    fn describe(&self) -> &'static str;

    /// Reads the token of `server`; `Ok(None)` if none is stored.
    ///
    /// # Errors
    /// [`SecretError`] if the store cannot be used.
    fn get(&self, server: &str) -> Result<Option<Secret>, SecretError>;

    /// Stores (or replaces) the token of `server`.
    ///
    /// # Errors
    /// [`SecretError`] if the store cannot be used.
    fn set(&self, server: &str, token: &Secret) -> Result<(), SecretError>;

    /// Removes the token of `server`; removing a missing token succeeds.
    ///
    /// # Errors
    /// [`SecretError`] if the store cannot be used.
    fn delete(&self, server: &str) -> Result<(), SecretError>;

    /// Checks that the store can be used at all, without prompting for a secret
    /// (`doctor`): reads a name that never exists.
    ///
    /// # Errors
    /// [`SecretError`] if the store cannot be used.
    fn probe(&self) -> Result<(), SecretError> {
        self.get("doctor-probe-does-not-exist").map(|_| ())
    }
}

/// A store in memory for tests of library code.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<HashMap<String, Secret>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn items(&self) -> std::sync::MutexGuard<'_, HashMap<String, Secret>> {
        self.items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl SecretStore for MemoryStore {
    fn describe(&self) -> &'static str {
        "in-memory store (tests)"
    }

    fn get(&self, server: &str) -> Result<Option<Secret>, SecretError> {
        Ok(self.items().get(&account_for(server)).cloned())
    }

    fn set(&self, server: &str, token: &Secret) -> Result<(), SecretError> {
        self.items().insert(account_for(server), token.clone());
        Ok(())
    }

    fn delete(&self, server: &str) -> Result<(), SecretError> {
        self.items().remove(&account_for(server));
        Ok(())
    }
}

/// The store of a platform without a Keychain: every call fails with a clear error.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableStore;

impl UnavailableStore {
    fn error() -> SecretError {
        SecretError::Unavailable(
            "this platform has no supported secure token store (the macOS Keychain is the only \
             one); tokens are never stored in files or environment variables"
                .into(),
        )
    }
}

impl SecretStore for UnavailableStore {
    fn describe(&self) -> &'static str {
        "none (no Keychain on this platform)"
    }

    fn get(&self, _server: &str) -> Result<Option<Secret>, SecretError> {
        Err(Self::error())
    }

    fn set(&self, _server: &str, _token: &Secret) -> Result<(), SecretError> {
        Err(Self::error())
    }

    fn delete(&self, _server: &str) -> Result<(), SecretError> {
        Err(Self::error())
    }
}

#[cfg(feature = "test-store")]
mod file_store {
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::path::PathBuf;

    use wendeblatt_core::Secret;

    use super::{SecretError, SecretStore, account_for};

    /// File-backed store for CLI integration tests (feature `test-store`).
    pub(super) struct FileStore {
        pub(super) dir: PathBuf,
    }

    impl FileStore {
        fn path(&self, server: &str) -> PathBuf {
            self.dir.join(account_for(server).replace(':', "_"))
        }
    }

    fn backend(e: &std::io::Error) -> SecretError {
        SecretError::Backend(e.to_string())
    }

    impl SecretStore for FileStore {
        fn describe(&self) -> &'static str {
            "file store (TEST BUILD ONLY)"
        }

        fn get(&self, server: &str) -> Result<Option<Secret>, SecretError> {
            match fs::read_to_string(self.path(server)) {
                Ok(t) => Ok(Some(Secret::new(t))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(backend(&e)),
            }
        }

        fn set(&self, server: &str, token: &Secret) -> Result<(), SecretError> {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)
                .map_err(|e| backend(&e))?;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(self.path(server))
                .map_err(|e| backend(&e))?;
            f.write_all(token.expose().as_bytes())
                .map_err(|e| backend(&e))
        }

        fn delete(&self, server: &str) -> Result<(), SecretError> {
            match fs::remove_file(self.path(server)) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(backend(&e)),
            }
        }
    }
}

/// The environment variable that selects the file store in test builds.
#[cfg(feature = "test-store")]
const TEST_STORE_ENV: &str = "WENDEBLATT_TEST_SECRET_DIR";

/// In a build with the cargo feature `test-store` and the environment variable
/// `WENDEBLATT_TEST_SECRET_DIR` set, a file-backed store in that directory; otherwise
/// `None`. Without the feature (every release build) this is a constant `None`.
#[cfg(feature = "test-store")]
pub fn test_store_from_env() -> Option<Box<dyn SecretStore>> {
    let dir = std::env::var_os(TEST_STORE_ENV)?;
    Some(Box::new(file_store::FileStore { dir: dir.into() }))
}

/// See the variant with the `test-store` feature: always `None` here.
#[cfg(not(feature = "test-store"))]
pub fn test_store_from_env() -> Option<Box<dyn SecretStore>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "canary-token-0123456789";

    #[test]
    fn the_account_name_follows_the_adr() {
        assert_eq!(account_for("home"), "paperless:home");
    }

    #[test]
    fn memory_store_round_trip() {
        let s = MemoryStore::new();
        assert!(s.get("home").unwrap().is_none());
        s.set("home", &Secret::new(CANARY)).unwrap();
        assert_eq!(s.get("home").unwrap().unwrap().expose(), CANARY);
        assert!(s.get("other").unwrap().is_none());
        s.delete("home").unwrap();
        s.delete("home").unwrap();
        assert!(s.get("home").unwrap().is_none());
        s.probe().unwrap();
    }

    #[test]
    fn unavailable_store_fails_with_exit_40_and_never_stores() {
        let s = UnavailableStore;
        let e = s.set("home", &Secret::new(CANARY)).unwrap_err();
        assert_eq!(e.exit_code().as_u8(), 40);
        assert!(s.get("home").is_err());
        assert!(s.probe().is_err());
        assert!(!e.to_string().contains(CANARY));
    }

    #[cfg(not(feature = "test-store"))]
    #[test]
    fn without_the_feature_the_test_store_does_not_exist() {
        assert!(test_store_from_env().is_none());
    }
}
