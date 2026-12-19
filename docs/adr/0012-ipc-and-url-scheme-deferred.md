# ADR 0012: IPC and URL scheme (deferred features)

**Status:** Accepted – deferred
**Date:** 2026-12-19
**Related:** CR-16, CR-19, CR-25 (owner decision 9)

## Context
The draft made a Unix-socket IPC and a `wendeblatt://` URL scheme Must
requirements. With an on-disk session store ([ADR 0004](0004-session-and-process-model.md))
the CLI needs no socket; the socket would serve only an optional extension. The
URL scheme needs a bundled `.app` and, with pure-Rust GUI toolkits, an
Objective-C shim ([ADR 0005](0005-gui-toolkit.md)). Any local app can open a
custom URL without a prompt, and browsers can after one confirmation.

## Decision
1. **Socket IPC is deferred beyond v1.0.** The CLI never depends on a socket.
2. **The URL scheme is a Should**, shipped only if the GUI toolkit spike shows
   reliable open-URL events. The following is the binding design if it ships:
   * **Navigation only:** `wendeblatt://open`, `wendeblatt://profile/<slug>`,
     `wendeblatt://session/<id>`. It never starts a scan, never uploads and never
     changes configuration. Starting anything needs a click in the GUI.
   * Parameters: only `slug` (`[a-z0-9-]{1,64}`) and session IDs; **no** paths,
     URLs, server addresses, tokens, titles or free text. Unknown keys, duplicate
     keys and oversized input are rejected.
   * The parser lives in `wendeblatt-core`, is pure, and is fuzzed (AC-12).
3. **Hand-over from launchers** uses `open -b io.github.hendrik77.wendeblatt --args …`
   until then.
4. **If a socket is ever introduced** (for an extension or live GUI updates), it
   requires a new ADR and at least: socket inside a `0700` directory with mode
   `0600`; peer UID check; the 104-byte `sun_path` limit respected; a versioned
   protocol; no token, file-path or server-URL parameters; served by the GUI only;
   defined behaviour when the GUI is not running.

## Consequences
### Positive
* Smaller v1.0 surface and no protocol to maintain.
* The riskiest local-app entry point (URL scheme) is constrained to navigation.

### Negative / Risks
* No launcher-to-GUI deep linking at v0.2; users open the app and pick the
  session.
* Extension features that need live state (progress streaming) are not available;
  launchers poll `scan status`.
* If the URL scheme ships, it still can be triggered by any local app or web page
  after a prompt; navigation-only limits the impact.

## Rejected alternatives
* **Socket as a Must:** no protocol, no server, no defined no-GUI behaviour.
* **URL scheme with action parameters (`start`, `send`):** a web page could start
  a physical scan or an upload.
* **A localhost HTTP port:** reachable by every local process and by browsers.
* **XPC service:** macOS-only, needs bundle and signing work disproportionate to
  v1.0.
