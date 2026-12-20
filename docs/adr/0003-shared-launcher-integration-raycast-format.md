# ADR 0003: Launcher integration via the CLI and the Raycast Script Command format (Raycast reference, Tinycast best effort)

**Status:** Accepted (owner review G1, 2026-12-19)
**Date:** 2026-12-19
**Related:** CR-16, CR-17, CR-18, CR-30, CR-46

## Context
**Wendeblatt** should be controllable from **Raycast** and, where possible, from
**Tinycast** ([`abue-ammar/tinycast`](https://github.com/abue-ammar/tinycast)).
Tinycast can run the Raycast extension format and Script Commands; it uses macOS'
built-in JavaScriptCore and SwiftUI instead of Node.js and Electron.

**All Tinycast runtime claims below are unverified.** They come from the
Tinycast documentation and third-party descriptions; the review could confirm
only JavaScriptCore + SwiftUI, Raycast-extension compatibility and the macOS 26
requirement. Tinycast is a young single-maintainer project (CR-17).
* No later writes to `stdin` with `child_process.spawn`.
* No streaming HTTP (SSE, download progress arrives at the end).
* `AbortError` may not stop a running `fetch`.
* Node modules `net` and `tls` load but reportedly fail when used.
* Script Commands are imported once; `zsh` does not read `~/.zshrc`, so a missing
  `PATH` gives exit code 127.
* Tinycast's stable version targets macOS 26 (Apple Silicon).

**Tested version: to be recorded in Phase 0** (Tinycast version and date).

## Decision
1. **The CLI is the normative integration interface.** All logic, secrets
   (Keychain) and TLS stay in the Rust backend. Launchers call `wendeblatt`
   (`--json`), whose contract (commands, exit codes, JSON schema) is in
   [ADR 0009](0009-cli-contract.md). Session state lives on disk
   ([ADR 0004](0004-session-and-process-model.md)), so launcher processes are
   short-lived and need no daemon.
2. **No Unix socket in v1.0.** A socket (HTTP over a `0600` Unix socket) is
   deferred to [ADR 0012](0012-ipc-and-url-scheme-deferred.md); if it is ever
   built, it is served by the GUI and is never required by the CLI.
3. **Script Commands are the v1.0 launcher interface**, in one package
   `integrations/raycast/scripts/`. Scripts probe a fixed list of absolute binary
   paths (`/opt/homebrew/bin/wendeblatt`, `/usr/local/bin/wendeblatt`), use no
   `PATH` lookup and no `eval` (CR-30), and never see tokens. They need no session
   ID: the CLI defaults to the single active session (CR-18).
4. **Raycast is the reference launcher; Tinycast is supported best effort** with
   the same Script Commands and no Tinycast-specific code. **No TypeScript
   extension in v1.0.** If one is built later, it stays outside the Rust
   workspace and must be tested against the Tinycast constraints listed above.
5. **Idempotency wording:** `scan status`, `scan wait`, `session list|show`,
   `export` and `profile list` are idempotent and safe to retry. **`scan start`
   and `scan pass2` are not idempotent**: each starts a physical scan; they are
   guarded by session and scanner locks and fail with defined exit codes if a pass
   is already running or the state does not allow it (CR-46).
6. The launcher-to-GUI hand-over uses `open -b io.github.hendrik77.wendeblatt
   --args …` until the optional URL scheme exists. Notifications from a launcher
   run are the script's own output; native notifications need a bundled, signed
   app (CR-16).

## Consequences
### Positive
* One implementation for Raycast, Tinycast and macOS Shortcuts.
* No Node.js or npm on the default path; no token or TLS code in JavaScript.
* A single normative interface that can be tested without any launcher.

### Negative / Risks
* In Tinycast, Script Commands are imported once (no live sync of the folder).
* Tinycast behaviour may change or differ from the unverified claims; there is no
  release-blocking Tinycast criterion (AC-14 covers Raycast; Tinycast is a
  recorded best-effort check).
* Users on macOS older than 26 cannot use Tinycast; Raycast and the CLI work.
* Hard-coded binary paths do not cover custom install locations; those users call
  the CLI directly or adapt their own scripts.

## Rejected alternatives
* **Separate Tinycast plugin:** doubles maintenance for a best-effort target.
* **Socket-based control in v1.0:** needs a protocol, a server and a defined
  behaviour when no GUI runs (CR-19); the on-disk session store makes it
  unnecessary.
* **TypeScript extension in v1.0:** adds a Node supply chain and Tinycast risk for
  little gain over Script Commands.
* **User-configurable binary path in scripts:** a path-hijack vector (CR-30).

## Implementation notes (v0.2 part B, 2026-12-20)
`integrations/raycast/scripts/` holds seven scripts (scan fronts, scan backs, status,
cancel, export PDF, send to Paperless, doctor) with `@raycast.schemaVersion 1`
metadata and package name "Wendeblatt". The binary is probed at
`/opt/homebrew/bin`, `/usr/local/bin` and `$HOME/.cargo/bin` (the last for a
`cargo install`); no `PATH` lookup, no `eval`, no jq. Notifications use
`osascript` with the text passed as an argument, never spliced into the script. CI runs
shellcheck. Tinycast: not yet tested (G2). A TypeScript extension stays deferred
(ADR 0012); if it is built later it can live in this repository, because Raycast
publishing needs only a subdirectory.
