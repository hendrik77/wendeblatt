# ADR 0001: Build a dedicated tool instead of using existing scan tools

**Status:** Accepted
**Date:** 2026-12-19

## Context
We need an open-source scan tool for macOS that takes a single-sided ADF
(simplex feeder, e.g. Epson EcoTank ET-3750), runs two guided passes
(front sides → flip → back sides in reverse order), merges the pages
automatically, uploads securely to **Paperless-ngx**, and can be driven from
**Raycast/Tinycast**.

A market survey (including GitHub) found:

* **NAPS2** (`cyanfish/naps2`): Mature and capable. Offers *Manual Duplex + Reverse
  back sides*, but no guided two-pass flip dialog, no native Paperless REST API
  (only the `consume` folder / CLI scripting) and no direct Raycast/Tinycast
  integration.
* **papercrab** (`Ninso112/papercrab`): Conceptually very close (Rust/`egui`,
  guided two-pass flow), but brand new (1 star, no audit, no Paperless REST API).
* **Scan Station** (`BenBoffie/scan-station`): Good Paperless API support incl.
  macOS Keychain, but no automatic two-pass interleaving, very young and not
  notarized by Apple.
* **scan-to-paperless** / **Softduplex**: CLI/server tools only, no Mac GUI.
* **Paperless-ngx built-in (`double-sided`)**: Works only via the file system
  (`consume` folder), not via the web UI or REST API, and does not pre-check
  $N_F = N_B$ or skewed pages.
* **Proprietary tools (PDFScanner, VueScan)**: Not open source, no Paperless
  integration.

## Decision
We build **Wendeblatt** as a small, dedicated open-source application focused on:

1. a guided two-pass duplex workflow with a plausibility check ($N_F = N_B$),
2. a direct, secure Paperless-ngx REST API client incl. macOS Keychain and
   TLS/custom CA,
3. clean launcher control (Raycast & Tinycast) via CLI, URL scheme and Unix socket.

## Consequences
### Positive
* Exact fit for the desired workflow (incl. security and launcher requirements).
* Full control over data hygiene, TLS behaviour, Keychain usage and supply chain.
* No patchwork of workarounds (e.g. SMB `consume` folder + Folder Action).

### Negative / Risks
* Own development and maintenance effort (incl. scanner compatibility and macOS
  signing/notarization).
* Some Epson models may have eSCL/AirScan quirks → checked up front in
  **Phase 0**; if necessary, fall back to SANE or `ImageCaptureCore`.

## Rejected alternatives
* **NAPS2 + `consume` folder / Folder Action:** Remains a sensible interim
  workaround that works today, but provides neither native Paperless API metadata
  selection nor the guided launcher workflow.
