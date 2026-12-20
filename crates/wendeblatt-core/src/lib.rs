//! Wendeblatt core: the platform-independent logic of the two-pass duplex scanner.
//!
//! * [`interleave`]: exact duplex interleaving and mismatch alignment (spec 5).
//! * [`session`]: the on-disk session store with checked state machine, locking
//!   and housekeeping (spec 6, Appendix A).
//! * [`pdf`]: streaming PDF assembly with JPEG passthrough (spec 11, ADR 0007).
//! * [`blank`]: blank-page marking (spec FR-3).
//! * [`config`]: the `config.toml` model (ADR 0011); [`config_edit`]: format-preserving
//!   edits of the file (`server add|remove`).
//! * [`private`]: private files and directories outside the session store.
//! * [`error`]: error type and the exit-code table of spec 9.3.
//! * [`secret`]: the `Secret` wrapper for tokens (ADR 0010).
//! * [`text`]: making text from untrusted devices safe to print.
//!
//! The crate contains no macOS-specific dependency except an optional extended
//! attribute on the session store, behind `cfg(target_os = "macos")`.

#![cfg_attr(
    test,
    allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        clippy::float_cmp,
        clippy::manual_is_multiple_of,
        clippy::manual_range_contains,
        clippy::needless_lifetimes
    )
)]

pub mod blank;
pub mod bw;
pub mod config;
pub mod config_edit;
pub mod error;
pub mod interleave;
pub mod jpeg;
pub mod limits;
pub mod pdf;
pub mod private;
pub mod secret;
pub mod session;
pub mod text;

pub use error::{Error, ExitCode, Result};
pub use limits::Limits;
pub use secret::Secret;
