# ADR 0002: Rust for core, scanner client, Paperless API and CLI

**Status:** Accepted (owner review G1, 2026-12-19)
**Date:** 2026-12-19
**Related:** CR-22, CR-45

## Context
**Wendeblatt** processes potentially malformed scanner responses (eSCL/XML),
high-resolution image and PDF data, and confidential Paperless API tokens. It
should be resource-efficient, easy to test and audit, and start fast as a CLI
binary called from macOS launchers.

## Decision
The domain and infrastructure core is a **modular Rust workspace**:
`wendeblatt-core`, `wendeblatt-scanner`, `wendeblatt-paperless` and the
`wendeblatt-cli` application. The three library crates have **no macOS-specific
dependencies** and build and test on Linux; macOS-only code (Keychain, GUI,
bundle) sits behind traits and is built on a macOS CI runner (CR-22,
[ADR 0013](0013-test-strategy.md)).

The **GUI toolkit is not decided here.** It has its own ADR with spike criteria:
[ADR 0005](0005-gui-toolkit.md). Whatever is chosen, the GUI is a separate
application layer on top of the same crates and the same on-disk session store
([ADR 0004](0004-session-and-process-model.md)).

**Code signing, notarization and distribution** are decided in
[ADR 0006](0006-code-signing-and-distribution.md). Several Must requirements
(Keychain stability, Local Network prompt, URL scheme, notifications, Homebrew
cask) depend on it, so it is a precondition, not a risk to be handled later.

## Consequences
### Positive
* **Memory safety** when parsing HTTP/XML streams and image data.
* **Small footprint and fast start-up** for launcher invocations; streaming of
  pages to disk with low RAM use.
* **Small supply-chain surface:** no Electron/Node.js in the core; audits with
  `cargo audit` and `cargo deny`.
* **Testability:** fully offline tests against HTTP-level mock servers, no
  hardware required, Linux CI for most of the code.

### Negative / Risks
* No direct access to `ImageCaptureCore`; USB scanners are out of scope for v1.0
  (eSCL over the network only, [ADR 0008](0008-scanner-protocol-scope-and-escl-semantics.md)).
  A later backend needs a Swift/Objective-C bridge.
* Rust GUI toolkits have less macOS polish than SwiftUI (see ADR 0005).
* macOS specifics remain: Local Network permission, Keychain code-identity
  binding, `.app` bundling, signing and notarization.
* Some Rust crates in the macOS area (Keychain, mDNS) are less mature than the
  platform APIs; each is audited when chosen.

## Rejected alternatives
* **Tauri (Rust + web frontend):** adds a JavaScript ecosystem to audit.
* **Pure Python tool:** lower performance, awkward distribution on macOS without
  a runtime, weaker memory-safety guarantees.
* **Swift for everything:** strongest macOS integration, but weaker Linux CI,
  and the project and its AI-assisted development are set up around Rust.
