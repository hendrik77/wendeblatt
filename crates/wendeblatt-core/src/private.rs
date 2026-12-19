//! Private files outside the session store: the taxonomy cache and the config file.
//!
//! Thin public wrappers over the store's file helpers, so every crate writes
//! confidential data the same way: mode `0600`, temporary file in the same
//! directory, `fsync`, `rename`.

use std::path::Path;

use crate::error::Result;
use crate::session::fsutil;

/// Makes sure `dir` exists as a private directory (created with mode `0700`; an
/// existing one must belong to the user and not be writable by others, CRV-10).
///
/// # Errors
/// [`crate::Error::Config`] for an unsuitable existing directory, storage errors.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    fsutil::create_private_dir(dir)
}

/// Writes `bytes` to `target` atomically with mode `0600`.
///
/// # Errors
/// [`crate::Error::Storage`].
pub fn write_private_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    fsutil::write_atomic(target, bytes)
}
