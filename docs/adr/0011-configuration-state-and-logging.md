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

## Implementation notes (v0.1 part B, 2026-12-19)
* **`WENDEBLATT_CONFIG`** (full path of the config file) overrides the config
  location, next to `WENDEBLATT_HOME` for the store root. Both exist for tests and
  development. With `WENDEBLATT_HOME` set, the log directory is `<root>/logs`; the
  taxonomy cache is always `<root>/taxonomy`. `config path` prints the resolved
  paths and does not create anything.
* A **missing config file** is an empty configuration (`profile list` is empty,
  `session list` works); an invalid one is exit 60 (`config path` still works).
* **Logging:** `tracing` events go to stderr only with `-v` (info), `-vv` (debug) or
  `-vvv` (trace); the default is silent. Log files with rotation in the log directory
  are **v0.2**. Logs contain session IDs and counts, never document content, titles,
  scanner response bodies or foreign paths.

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

## Appendix: `config.toml` schema (v0.1, schema_version 1)

A commented, complete example is
[`docs/examples/config.example.toml`](../examples/config.example.toml). The
`wendeblatt-core` test suite parses it, so the example cannot drift from the
parser. Unknown keys are an error (exit 60), because a typo in a security option
such as `allow_insecure_http` must not be ignored. Tables are arrays of tables:
`[[servers]]`, `[[scanners]]`, `[[profiles]]`, plus the single table `[limits]`.

**Grammars.** Profile `slug`: `[a-z0-9-]{1,64}`. Server and scanner `name`:
`[a-z0-9][a-z0-9-]{0,31}` (it is also the Keychain account suffix
`paperless:<name>`, so no `:` or spaces). All slugs and names are unique within
their table. References (`scanner`, `server`, `default_server`) must resolve.

**Top level**

| Key | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `schema_version` | integer | required | currently `1` |
| `default_server` | string | none | name of a server |
| `session_ttl_hours` | integer | 24 | 1 to 168 |

**`[[servers]]`**

| Key | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `name` | string | required | grammar above |
| `url` | string | required | `https://` or `http://` base URL, no credentials, query or fragment |
| `ca_file` | string | none | PEM file, trusted for this server only |
| `allow_insecure_http` | bool | false | required for an `http://` URL (ADR 0010) |

**`[[scanners]]`**

| Key | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `name` | string | required | grammar above |
| `url` | string | required | base URL of the eSCL root, `http://` or `https://` |
| `uuid` | string | none | device UUID (lowercase, 36 characters); the pin when present |
| `cert_sha256` | string | none | colon-separated SHA-256 of the device certificate (`_uscans`) |

**`[[profiles]]`**

| Key | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `slug` | string | required | grammar above |
| `display_name` | string | = slug | 1 to 80 characters, no control characters |
| `scanner` | string | none | scanner name; `--scanner` overrides |
| `server` | string | `default_server` | server for `send` |
| `mode` | string | `duplex` | `duplex` or `simplex` |
| `resolution_dpi` | integer | 300 | 75 to 1200; checked against capabilities at scan time |
| `color_mode` | string | `greyscale` | `color`, `greyscale`, `bw` (client-side threshold) |
| `paper_size` | string | `adf-max` | `adf-max`, `a4`, `letter`, `legal` |
| `reverse_back_order` | bool | true | spec 5.1 |
| `rotate_back_180` | bool | false | spec 5.5 |
| `blank_threshold` | float | 0.005 | maximum ink fraction of a blank page, 0.0 to 0.2 (see below) |
| `trailing_blank_back` | string | `ask` | `ask`, `keep`, `drop` (spec 5.4, A.7) |
| `default_tags` | array of integer | `[]` | Paperless tag IDs (names are a Should) |

**Blank threshold.** The page is converted to greyscale and reduced to at most 256
pixels on its long edge by area averaging; a 3 percent margin on each side is
ignored (edge shadows, punch holes). The reference paper level is the 90th
percentile of the remaining grey values; a pixel counts as *ink* if it is more than
48 levels (of 255) darker, or darker than 64 in absolute terms (so a solid black page
is never blank). `ink_fraction` is ink pixels divided by pixels; the page
is flagged blank if `ink_fraction <= blank_threshold`. The result only marks.

**`[limits]`** (spec 7.4, ADR 0008; each value may be lowered or raised within the
range shown in the example, defaults otherwise): `max_xml_bytes` (1048576),
`max_page_bytes` (67108864), `max_pixels` (64000000, range 1000000 to 150000000), `max_pages_per_pass` (500).

## Implementation notes (v0.2 part A, 2026-12-19)
* `server add` and `server remove` edit `config.toml` in place (format and comments
  preserved, atomic `0600` write, lock file `<config>.lock`); `remove` refuses while a
  profile uses the server. `allow_insecure_http` is never written by the CLI.
* The taxonomy cache is `<store root>/taxonomy/<server>.json` (`0600`, directory
  `0700`), TTL 24 hours, one refetch on a name miss; `server remove` deletes it.
* Pasted web-UI URLs are reduced to the base URL (`/dashboard`, `/documents` ... and
  query or fragment are removed; a path before such a segment is kept as sub-path).

## Implementation notes (v0.2 part B, 2026-12-20)
* **Log files:** `wendeblatt.log` in the log directory (`config path`), written by a
  rotating writer: 1 MiB per file, four rotated files, mode 0600, directory 0700
  when created, symlinks are not followed, write errors are ignored (a log must never
  fail a command). Lines are `tracing` events: command name at start and finish, exit
  code and error code on failure. Document paths, titles, URLs, tokens and scanner
  addresses are not logged at the default level. `-v` additionally writes to stderr.
* **Profile keys:** `bw_threshold` (1 to 255, default 128) and the honoured `paper_size`.
* **Scanner entries:** `cert_sha256` is written by `scanner add` and `scanner trust`
  (comments and layout of the config file are preserved).

## Implementation notes (v0.2 code review, 2026-12-20)
* **Rotation (CRW-09):** rotating takes an exclusive advisory lock (`std::fs::File::lock`)
  on `wendeblatt.log.lock` in the log directory and re-checks the size under the lock, so
  the CLI and a detached worker rotate once. The log and lock files are opened with
  `O_NOFOLLOW`. The size limit stays soft: writers that checked at the same moment may
  each add one line.
* **Upload file name (CRW-10):** `scan-YYYYMMDD-HHMMSS.pdf` uses local time (the `time`
  crate with `local-offset`; UTC if the offset is indeterminate). Paperless uses it as
  the title when none is given.
