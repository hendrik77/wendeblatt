//! Wendeblatt Paperless-ngx client (spec 8, FR-5, ADR 0010).
//!
//! * [`client`]: the blocking HTTPS client (upload, task polling, taxonomy, connection
//!   test) with rustls and the platform verifier, an optional per-server CA, no
//!   redirects and no way to disable certificate verification.
//! * [`baseurl`]: base-URL normalisation (a pasted web-UI URL becomes the base).
//! * [`store`]: the [`SecretStore`] trait with an in-memory and an "unavailable"
//!   implementation; the macOS Keychain implementation lives in the CLI.
//! * [`taxonomy`]: correspondents, document types, tags: names, resolution, cache.
//! * [`task`]: the consumption task states.
//! * `mock` (cargo feature `mock`): an in-process Paperless server for tests.
//!
//! The crate has no macOS-specific dependency.

#![cfg_attr(
    test,
    allow(
        clippy::cast_possible_truncation,
        clippy::needless_lifetimes,
        clippy::unreadable_literal
    )
)]

pub mod baseurl;
pub mod client;
pub mod error;
#[cfg(feature = "mock")]
pub mod mock;
mod multipart;
pub mod store;
pub mod task;
pub mod taxonomy;

pub use baseurl::{BaseUrl, is_tailnet_host};
pub use client::{
    API_VERSION, ClientOptions, PaperlessClient, PollOptions, ServerInfo, TaskDone, UploadMeta,
};
pub use error::{PaperlessError, RedirectKind};
pub use store::{
    KEYCHAIN_SERVICE, MemoryStore, SecretError, SecretStore, UnavailableStore, account_for,
    test_store_from_env,
};
pub use task::{TaskMismatch, TaskState, parse_task_response, parse_task_response_for};
pub use taxonomy::{Item, Kind, Taxonomy, TaxonomyCache};
