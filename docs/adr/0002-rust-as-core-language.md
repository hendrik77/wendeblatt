# ADR 0002: Rust for core, scanner client, Paperless API and CLI

**Status:** Accepted
**Date:** 2026-12-19

## Context
**Wendeblatt** processes potentially malformed scanner responses (eSCL/XML),
high-resolution image and PDF data, and confidential Paperless API tokens. At the
same time it should be resource-efficient, easy to test, easy to audit and
callable as a fast CLI binary from macOS launchers (Raycast/Tinycast).

## Decision
The entire domain and infrastructure core is implemented as a **modular Rust
workspace** (`wendeblatt-core`, `wendeblatt-scanner`, `wendeblatt-paperless`,
`wendeblatt-cli`). The GUI layer stays strictly separate (pure Rust via
`egui`/`iced` for the fastest open-source MVP, or optionally a thin **SwiftUI
shell** via `UniFFI` for a native macOS feel and `ImageCaptureCore` access).

## Consequences
### Positive
* **Memory safety:** Whole classes of bugs (buffer overflows, use-after-free)
  disappear when parsing HTTP/XML streams and image data.
* **Performance & small footprint:** Deterministic streaming of 30–50+ sheets to
  disk with minimal RAM; very short start-up times for `wendeblatt` (CLI, ideal
  for launcher invocations).
* **Small supply-chain attack surface:** No Electron/Node.js in the core; clear
  audits with `cargo audit` and `cargo deny`.
* **High testability & portability:** Fully offline tests with a mock scanner and
  a mock Paperless server, no hardware required.

### Negative / Risks
* **No direct access to `ImageCaptureCore`:** Pure Rust uses eSCL/AirScan (or
  SANE). If the target device has no reliable eSCL, `ImageCaptureCore` requires a
  thin Swift/Objective-C bridge.
* **Non-native UI feel with pure Rust:** `egui`/`iced` lack the macOS polish of
  SwiftUI (drag & drop, PDFKit, accessibility).
* **macOS specifics remain:** `Local Network` permission (mDNS/Bonjour), Keychain
  entitlements, `.app` bundling and code signing/notarization remain Xcode/macOS
  tasks.

## Rejected alternatives
* **Tauri (Rust + web frontend):** Adds audit and supply-chain complexity through
  an additional JavaScript/frontend ecosystem.
* **Pure Python tool:** Lower performance, more awkward distribution on macOS
  without a local runtime, and weaker memory-safety guarantees.
