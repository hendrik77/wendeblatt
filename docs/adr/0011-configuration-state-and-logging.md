# ADR 0011: Configuration, local state and logging

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-02, CR-20, CR-21, CR-28, CR-39

## Context
The draft had no config format or location, no schema version, no definition of
what may persist locally (it forbade a database while listing history, taxonomy
cache and retry queue) and no log location or rotation.

## Decision
1. **Config:** TOML at `~/Library/Application Support/Wendeblatt/config.toml`
   (Linux: `$XDG_CONFIG_HOME/wendeblatt/config.toml`). Top-level `schema_version`
   (integer); unknown future versions are refused (exit 60). Mode `0600`. Written
   atomically under a lock (CLI and GUI may both write).
2. **Contents:** servers (`name`, `url`, optional `ca_file`, `allow_insecure_http`,
   no secrets), profiles (stable `slug` matching `[a-z0-9-]{1,64}`, separate
   `display_name`, scan parameters, duplex options, blank threshold,
   `trailing_blank_back`, scanner reference, default tags), scanner pins
   (UUID or URL, certificate fingerprint for `_uscans`), `default_server`,
   `session_ttl_hours`. Slugs never change when a display name is edited.
3. **What may persist besides config:**

   | Data | Location | Retention |
   | :--- | :--- | :--- |
   | Sessions (pages, manifest) | `…/Caches/io.github.hendrik77.wendeblatt/sessions/<id>/` | until task `SUCCESS`, discard or 24 h TTL ([ADR 0004](0004-session-and-process-model.md)) |
   | Taxonomy cache (Should) | `…/Caches/io.github.hendrik77.wendeblatt/taxonomy/` | expires; `0600`; metadata only |
   | Logs | `~/Library/Logs/Wendeblatt/` (Linux: `$XDG_STATE_HOME/wendeblatt/logs/`) | rotated by size and count |

   No upload history, no retry queue and no document archive in v1.0.
4. **Logging:** `tracing`-style structured logs to the log directory; `-v` also
   to stderr. Levels default to `info`. No tokens, authorization headers, document
   content, titles or foreign paths; HTTP debug logging is off. Redaction is
   verified by the canary test ([ADR 0010](0010-secret-storage-and-tls-trust.md)).
5. **Linux paths:** XDG equivalents are used for development and tests only;
   Linux is not a supported runtime platform for scanning in v1.0.
6. `wendeblatt config path` prints all of the above paths.

## Consequences
### Positive
* A single documented place for every kind of local data; easy to audit.
* Stable slugs keep launcher scripts working across renames.
* Atomic writes make concurrent CLI and GUI use safe.

### Negative / Risks
* Hand-editable config can be broken by hand; the parser must give precise
  errors (exit 60).
* Config contains server URLs (not secrets) but still reveals infrastructure; the
  `0600` mode is the only protection.
* Schema migrations are needed from the first change after v1.0.
* Rotated logs remain on disk; users must be told where they are.

## Rejected alternatives
* **JSON or plist config:** TOML is hand-editable with comments.
* **SQLite for state:** contradicts the "no archive" non-goal and adds a
  dependency ([ADR 0004](0004-session-and-process-model.md)).
* **Config in the session store or in `$TMPDIR`:** wrong lifetime.
* **Logging to the unified macOS log only:** harder to attach to bug reports and
  not available on Linux CI.
