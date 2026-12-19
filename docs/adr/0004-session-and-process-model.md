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

11. **Failed starts roll back, detached faults stay readable, lock order
    (amendment, code review CRV-01, CRV-04, CRV-07):**
    * A restart sets the old pages aside (`passN.old/`) and remembers the previous
      manifest; they are deleted when the first new page is stored. A pass that
      fails or is cancelled before that restores the session exactly as it was
      (A.3 P6). Rationale: the user may already have put the originals back; a
      failed restart (scanner off, empty feeder, wrong `--scanner`) must not
      destroy a good pass.
    * A detached worker keeps a zero-page session after the "ready" handshake, so
      `scan wait` reports the recorded exit code (12, 14, 15) instead of
      `session not found`. A foreground run still removes a brand-new session
      without pages, because the error is returned to the caller directly. The
      leftover empty session expires with the TTL or is removed by `session
      purge`.
    * An existing session is locked before the scanner (exit 52 on a running
      pass); a new session takes the scanner lock first (exit 13).

12. **Store directory checks (amendment, CRV-10):** new directories are created
    `0700`; an existing store root, `sessions/` or `locks/` is never chmod'ed.
    It is refused with exit 60 when it is a symlink, owned by another user or
    writable by group or others. This removes the surprise of
    `WENDEBLATT_HOME=<shared dir>` silently becoming `0700`, at the cost of a
    clear error for a loose directory.

13. **Cancel without PIDs (amendment, CRV-03):** `scan cancel` no longer sends
    SIGTERM to the PID found in the session `lock` file. That number survives a
    SIGKILL of the worker and can name an unrelated process after PID reuse, and
    verifying it (start time via `/proc` on Linux, `libproc` on macOS) needs
    platform code or `unsafe`. Instead the command creates `<session>/cancel`
    (`0600`, same user only); the worker clears leftovers at start and watches the
    file from a small thread, which triggers the same path as SIGTERM (cancel job,
    mark `interrupted`, exit 15). Cost: up to 100 ms extra latency and no way to stop
    a worker that no longer runs its watcher thread (it can still be stopped with
    SIGTERM by the user). The PID stays in the lock file for diagnostics only.

14. **Sessions are created under a staging name (amendment, CRV-11):** a new
    session is built in `sessions/.new-<id>/` (lock taken, manifest written) and
    renamed to `sessions/<id>/` last. Housekeeping and `list` ignore names that are
    not session IDs, so a concurrent command can never lock a half-created session
    and make the creator fail with exit 52. A staging directory left by a crash is
    removed by housekeeping after the one hour grace of orphan directories.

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
