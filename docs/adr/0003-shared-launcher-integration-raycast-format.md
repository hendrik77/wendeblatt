# ADR 0003: Shared launcher integration via CLI, Unix socket and the Raycast format (for Raycast & Tinycast)

**Status:** Accepted
**Date:** 2026-12-19

## Context
**Wendeblatt** should be conveniently controllable from **Raycast** and
**Tinycast** (`github.com/abue-ammar/tinycast`) already in version 1.0. Research
showed that Tinycast supports the **Raycast extension format** directly (both
*Script Commands* and full *Extensions* incl. `package.json`), but runs extensions
without Electron/Node.js in macOS' built-in **JavaScriptCore** with **SwiftUI**.

Important runtime differences in Tinycast:

* No later writes to `stdin` with `child_process.spawn`.
* No streaming HTTP (SSE / download progress only arrive at the very end).
* `AbortError` does not reliably stop a running `fetch` in the background.
* Node modules `net` and `tls` load but fail when used; WebSocket certificate
  validation cannot be disabled.
* **HTTP over Unix domain sockets** and `.local` resolution work.
* Script Commands are imported once; `zsh` does not read `~/.zshrc` by default
  (exit code 127 if `PATH` is missing).
* Tinycast's current stable version targets macOS 26 (Apple Silicon).

## Decision
1. **One shared format:** We do **not** build a separate Tinycast plugin. We
   maintain a single package `integrations/raycast/` that runs in both
   **Raycast** and **Tinycast**.
2. **CLI + local Unix socket as the primary bridge:** All logic, secrets (macOS
   Keychain) and TLS/custom-CA connections stay in the **Rust backend**. The
   launcher layer talks exclusively via `wendeblatt --json` (short, idempotent
   commands for pass 1, pass 2, status, cancel) or via **HTTP over a `0600` Unix
   domain socket**.
3. **Script Commands are the v1.0 default** (with shebang, `@raycast.title` and
   absolute/configurable binary paths). An optional TypeScript extension stays
   strictly separate from the Rust workspace and avoids all Tinycast
   incompatibilities (no `stdin` streaming, no SSE, no `net`/`tls`, no `fetch`
   abort).

## Consequences
### Positive
* One implementation and maintenance effort for **both** launchers (plus free
  usability from macOS Shortcuts).
* No Node.js/npm dependency on the v1.0 default path (Script Commands).
* No token or TLS risk in the JavaScript layer; clean separation between launcher
  and Rust core.

### Negative / Risks
* In Tinycast, Script Commands are **imported once** (no automatic live sync of
  the folder) and show the default terminal icon.
* For a later extension, every change must be explicitly tested against
  Tinycast's JavaScriptCore quirks (`AC-14`).
* Users on older macOS versions (< macOS 26) may use Raycast or the CLI/app
  directly.
