# ADR 0005: GUI toolkit

**Status:** Proposed – decided by Phase 0 spike
**Date:** 2026-12-19
**Related:** CR-16, CR-34, CR-40 (owner decision 3)

## Context
ADR 0002 left the GUI choice open. It determines the FFI surface, open-URL
events, notifications, drag and drop, accessibility, the build chain and CI. The
GUI is scheduled for v0.3, after the CLI vertical slice; the decision is needed
before v0.3, not before v0.1.

Candidates:
* **A. Pure Rust: `egui`/`eframe` plus a small Objective-C shim** (default).
  One toolchain. Open-URL events (`wendeblatt://`) are not supported out of the
  box by winit-based toolkits and need an Objective-C delegate shim (CR-16).
  Accessibility (VoiceOver) is limited and must be tested.
* **B. `iced`:** same class as A; accessibility is likely weaker. Not spiked
  unless A fails and B shows promise.
* **C. SwiftUI shell** talking to the Rust crates (via UniFFI or by calling the
  CLI/session store). Best native feel, VoiceOver, drag and drop, PDFKit and
  notifications; adds a Swift toolchain and an FFI or process boundary.

## Decision
**Default: A (egui/eframe + Objective-C shim)**, confirmed or replaced by a
**time-boxed Phase 0 spike (about one day per candidate)** with a written result
in `docs/reviews/`. Switch to C if A fails any criterion marked *required*.

Spike criteria:

| Criterion | Required |
| :--- | :--- |
| Receive an open-URL event in a bundled `.app` | only if the URL scheme ships |
| VoiceOver labels on thumbnails and controls; full keyboard operation | yes |
| Drag-reorder of 100 thumbnails stays responsive | yes (reorder is a Should) |
| Native notifications from a signed bundle | no (fallback: window state) |
| `.app` bundle builds, signs, notarizes in CI | yes |
| Memory use with 100 thumbnails | yes (budget in spec 10.8) |

Independent of the choice, the GUI uses the same crates and the same on-disk
session store ([ADR 0004](0004-session-and-process-model.md)); it does not embed
scanner or Paperless logic of its own. The `.app` carries
`NSLocalNetworkUsageDescription` and `NSBonjourServices`
([ADR 0006](0006-code-signing-and-distribution.md)).

## Consequences
### Positive
* A single decision point with objective criteria; no premature commitment.
* The CLI slice (v0.1 to v0.2) proceeds without waiting for this ADR.

### Negative / Risks
* If C wins, the project gains a Swift toolchain, a second CI path and an
  FFI or IPC boundary.
* If A wins, accessibility and native feel stay below SwiftUI; the Objective-C
  shim must be maintained.
* A one-day spike may not reveal long-term problems.

## Rejected alternatives
* **Tauri / web UI:** adds a JavaScript ecosystem (ADR 0002).
* **Deciding now without a spike:** accessibility and URL-event behaviour are
  exactly the unknowns the spike measures.
* **No GUI in v1.0:** the guided flip dialog, preview and mismatch resolution are
  Must requirements of the specification.
