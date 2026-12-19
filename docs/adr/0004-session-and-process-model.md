# ADR 0004: Session and process model

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-01, CR-02, CR-18, CR-19, CR-20, CR-21 (owner decisions 2 and 5)

## Context
A two-pass scan spans several short-lived launcher invocations: `scan start`,
a physical flip by the user, then `scan pass2`. Nothing in the first draft
defined who owns the state in between when no GUI runs, whether `scan start`
blocks, what happens if a launcher kills the script, or when scanned pages are
deleted. The draft also contradicted itself: "delete on app exit" versus
sessions that must survive a jam, a failed upload or a headless mismatch.

## Decision
1. **No permanent daemon.** State lives in an **on-disk session store**, the
   single source of truth for CLI and GUI:
   `~/Library/Caches/io.github.hendrik77.wendeblatt/sessions/<id>/`
   (Linux: `$XDG_CACHE_HOME/io.github.hendrik77.wendeblatt/sessions/<id>/`),
   containing `manifest.json`, page files per pass and a `lock` file. Directories
   `0700`, files `0600`, backup-exclusion attribute set. The manifest is written
   atomically (temp file, `fsync`, `rename`).
2. **A pass runs in a transient worker** that holds an advisory lock on the
   session and on the scanner. `scan start` and `scan pass2` run the worker in the
   foreground and block; `--detach` returns the session ID at once; `scan wait`
   blocks on a running pass.
3. **Signals and crashes:** SIGINT/SIGTERM cancel the scanner job and mark the
   pass `interrupted`, pages kept (exit 15). After a hard kill the OS drops the
   lock; the next command detects the stale state, marks the pass `interrupted`
   and cleans up.
4. **Default session:** `--session` is optional. The single active session
   (`open` or `merged`) is used; none gives exit 50, several give exit 51;
   `session check` uses the single `uploaded` session. **One running pass per
   scanner** (scanner lock, exit 13), not one active session: a leftover `open`
   session never blocks a new `scan start` (DR-05, DR-06).
5. **Lifecycle:** `open` → `merged` → `uploaded` → `confirmed` → `purged`
   (definitions in spec section 6.4). A session is purged only after the Paperless
   task reports `SUCCESS` or after an explicit `session purge`. **Unfinished
   sessions expire after 24 hours of inactivity** (`session_ttl_hours`, default 24);
   expiry is evaluated at the start of every command and at GUI start.
6. **Restarting a pass replaces its partial pages**; resume/append and single-page
   re-scan are deferred.
7. **No Unix socket in v1.0** ([ADR 0012](0012-ipc-and-url-scheme-deferred.md)).
8. Deletion is `unlink`; confidentiality at rest relies on FileVault.
9. The non-goal "no persistent database" is reworded to **"no document archive"**.
   Upload history and a retry queue are deferred.

10. **Data contracts (amendment, 2026-12-19):** session ID (ULID), manifest
    fields and `manifest_version`, per-pass and per-session transition tables,
    lock files and paths, restart/`--force` rules, the `N_B = 0` path
    (`session resolve --no-back`) and the trailing-blank scope are specified in
    [spec Appendix A](../SPECIFICATION.md#appendix-a--data-contracts-v01)
    (DR-03 to DR-06, DR-09, DR-10). Implementation: `wendeblatt-core::session`.

## Consequences
### Positive
* Launcher scripts need no state and no running GUI; AC-10 works headless.
* CLI and GUI cannot diverge: both use the same store and manifest.
* Crash and cancel behaviour is defined and testable (AC-3, AC-22, AC-23).

### Negative / Risks
* Pages sit on disk until upload confirmation or TTL; the data-hygiene rule is
  "bounded retention", not "delete on exit".
* No timer process: expiry happens only when some `wendeblatt` command or the GUI
  runs. Stale sessions can outlive the TTL on an idle machine.
* macOS may purge `~/Library/Caches` under disk pressure and lose a session.
* An interrupted pass must be repeated in full.
* Advisory locks are only reliable on local file systems; the store must not be
  placed on a network volume.

## Rejected alternatives
* **Permanent background service / launchd agent:** more attack surface, a
  protocol to define, and an installation step; not needed.
* **GUI-owned state with a Unix socket:** makes the headless path depend on a
  running GUI (CR-19).
* **State in memory plus `$TMPDIR`:** the OS purges it without notice, and there
  is no recovery after a crash.
* **SQLite database:** adds a dependency and a "database" that contradicts the
  non-goal; a manifest file per session is sufficient.
