//! The on-disk session store (spec section 6, Appendix A).
//!
//! * [`SessionId`]: ULID identifiers with a strict grammar.
//! * [`Manifest`]: the manifest model and the **pure, checked state machine**
//!   (every transition of Appendix A.3 is a method that returns an error for an
//!   invalid one).
//! * [`SessionStore`] and [`SessionGuard`]: the file system layer with private
//!   permissions, atomic writes, advisory locks, housekeeping (TTL purge, crash
//!   cleanup).
//!
//! # Location
//! The store root is, in order of precedence:
//! 1. the environment variable `WENDEBLATT_HOME` (an absolute path; intended for
//!    tests and development; the store then lives directly in that directory),
//! 2. macOS: `~/Library/Caches/io.github.hendrik77.wendeblatt`,
//! 3. elsewhere: `$XDG_CACHE_HOME/io.github.hendrik77.wendeblatt`, falling back to
//!    `~/.cache/io.github.hendrik77.wendeblatt`.
//!
//! Below the root: `sessions/<id>/` and `locks/`. Pass an explicit path to
//! [`SessionStore::open`] to avoid the environment altogether.

pub(crate) mod fsutil;
mod id;
mod manifest;
mod store;

pub use id::SessionId;
pub use manifest::{
    AlignmentRecord, AlignmentSource, AlignmentState, LastError, LayoutEntry, Manifest, NextAction,
    Omitted, Options, PageRecord, PassNo, PassRecord, PassState, Passes, Resolution, SessionState,
    SessionView, TrailingBlank, TrailingDecision, Upload,
};
pub use store::{
    HousekeepingReport, ScannerLock, Selection, SessionGuard, SessionStore, WENDEBLATT_HOME_ENV,
};

/// Manifest format version written by this build. Version 2 added `options.paper_size`
/// and `options.bw_threshold`.
pub const MANIFEST_VERSION: u32 = 2;

/// The oldest manifest version this build still reads. A version 1 manifest (v0.1) is
/// read with the defaults of the fields version 2 added and rewritten as version 2 on
/// its next update. Newer versions are refused, never migrated silently.
pub const MIN_MANIFEST_VERSION: u32 = 1;
