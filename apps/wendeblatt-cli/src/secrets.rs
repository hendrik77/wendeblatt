//! Which secret store the CLI uses, and how a token is entered (ADR 0010).
//!
//! * Release builds on macOS: the login Keychain. Elsewhere: an "unavailable" store
//!   that fails with exit 40; there is no file or environment fallback.
//! * Test builds only (cargo feature `test-store` of `wendeblatt-paperless`, enabled by
//!   this crate's dev-dependencies): a file store selected by an environment variable.
//! * A token is read from a no-echo terminal prompt or from stdin (`--token-stdin`),
//!   never from an argument or the environment.

use std::io::{IsTerminal, Read, Write};

use wendeblatt_core::Secret;
use wendeblatt_paperless::{SecretError, SecretStore};

use crate::error::{CliError, CliResult};

/// Longest token accepted (Paperless tokens have 40 characters).
const MAX_TOKEN_LEN: usize = 512;

/// The store for this process.
pub(crate) fn open() -> Box<dyn SecretStore> {
    if let Some(store) = wendeblatt_paperless::test_store_from_env() {
        return store;
    }
    platform_store()
}

#[cfg(target_os = "macos")]
fn platform_store() -> Box<dyn SecretStore> {
    Box::new(crate::keychain::KeychainStore)
}

#[cfg(not(target_os = "macos"))]
fn platform_store() -> Box<dyn SecretStore> {
    Box::new(wendeblatt_paperless::UnavailableStore)
}

impl From<SecretError> for CliError {
    fn from(e: SecretError) -> Self {
        let mut err = CliError::new(e.exit_code(), e.to_string());
        err.hint = Some(e.hint().to_string());
        err
    }
}

/// Checks the shape of a token before it is stored: printable ASCII without spaces.
/// (A token goes into an HTTP header; anything else would be a paste mistake.)
fn validated(raw: &str) -> CliResult<Secret> {
    let token = raw.trim_end_matches(['\r', '\n']).trim();
    if token.is_empty() {
        return Err(CliError::usage("the token is empty"));
    }
    if token.len() > MAX_TOKEN_LEN || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(CliError::usage(
            "that does not look like an API token (printable characters without spaces, \
             at most 512); copy it again from Paperless under My Profile",
        ));
    }
    Ok(Secret::new(token))
}

/// Reads a token: from the first line of stdin with `--token-stdin`, otherwise from a
/// no-echo prompt on the terminal.
pub(crate) fn read_token(token_stdin: bool, server: &str) -> CliResult<Secret> {
    if token_stdin {
        let mut text = String::new();
        std::io::stdin()
            .lock()
            .take(MAX_TOKEN_LEN as u64 * 4)
            .read_to_string(&mut text)
            .map_err(|e| CliError::usage(format!("cannot read the token from stdin: {e}")))?;
        let first = text.lines().next().unwrap_or("");
        return validated(first);
    }
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return Err(CliError::usage(
            "no terminal for the token prompt; pipe the token in with --token-stdin, for example: \
             bw get password \"<item>\" | wendeblatt server set-token <name> --token-stdin",
        ));
    }
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "Paperless API token for {server} (input is hidden): ");
    let _ = err.flush();
    drop(err);
    let line = rpassword::read_password()
        .map_err(|e| CliError::usage(format!("cannot read the token: {e}")))?;
    validated(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_validated_and_trimmed() {
        assert_eq!(validated("abc123\n").unwrap().expose(), "abc123");
        assert_eq!(validated("  abc123\r\n").unwrap().expose(), "abc123");
        for bad in ["", "   ", "a b", "tok\u{e4}n", &"x".repeat(513)] {
            assert!(validated(bad).is_err(), "{bad:?}");
        }
    }
}
