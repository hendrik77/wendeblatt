# ADR 0009: CLI contract

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-18, CR-23, CR-38

## Context
The CLI (`wendeblatt`) is the normative automation interface for launchers,
Shortcuts and tests ([ADR 0003](0003-shared-launcher-integration-raycast-format.md)).
The draft promised "defined exit codes" and `--json` without a table, a schema or
versioning, and implied commands (server management, session handling, export,
doctor) without specifying them.

## Decision
1. **Command tree** (full grammar in spec section 9.1):

   ```text
   wendeblatt scanner discover | info <url-or-id>
   wendeblatt profile list | show <slug>
   wendeblatt scan start | pass2 | status | wait | cancel
   wendeblatt session list | show | check | resolve | purge
   wendeblatt export
   wendeblatt send
   wendeblatt server add | list | set-token | test | remove
   wendeblatt doctor
   wendeblatt config path
   ```

2. **Output rules:** with `--json`, exactly one JSON object on stdout; logs and
   prompts on stderr. Every object has `schema_version` (integer, currently 1)
   and `ok`; failures carry `error.code`, `error.exit_code`, `error.message`.
   Additive changes keep the version; removals or type changes increment it and
   the CLI major version. No tokens, authorization headers, document content,
   titles or foreign paths in output or logs.
3. **Exit codes** (stable; new codes may be added, existing ones never change):

   | Code | `error.code` | Meaning |
   | ---: | :--- | :--- |
   | 0 | `ok` | success |
   | 1 | `internal` | unexpected error |
   | 2 | `usage` | invalid arguments |
   | 10 | `scanner_unreachable` | no route, timeout, nothing discovered |
   | 11 | `adf_empty` | feeder empty at pass start |
   | 12 | `adf_fault` | jam, mispick, hatch open, aborted job |
   | 13 | `scanner_busy` | scanner busy or locked |
   | 14 | `scanner_protocol` | unparseable response or limit exceeded |
   | 15 | `cancelled` | cancelled by user or signal |
   | 20 | `page_mismatch` | $N_F \neq N_B$, no alignment stored |
   | 21 | `anomaly_blocks_send` | flagged blank or anomaly blocks headless send |
   | 30 | `paperless_unreachable` | DNS, connect or timeout |
   | 31 | `tls_or_transport_policy` | certificate, redirect or `http` policy |
   | 32 | `unauthorized` | HTTP 401 |
   | 33 | `forbidden` | HTTP 403 |
   | 34 | `upload_rejected` | HTTP 413 or other rejection |
   | 35 | `task_failed` | Paperless task `FAILURE` |
   | 36 | `duplicate` | duplicate document |
   | 37 | `task_timeout` | task pending after poll limit |
   | 40 | `keychain` | locked, denied or no token |
   | 50 | `session_not_found` | no active session |
   | 51 | `session_ambiguous` | several active sessions |
   | 52 | `session_busy` | session locked by a worker |
   | 53 | `session_state` | operation invalid in this state |
   | 60 | `config` | invalid config, unknown profile or server |
   | 70 | `storage` | disk, permission or PDF-writing error |

4. **Secrets and security flags:** tokens are read only from a no-echo TTY prompt
   or from stdin (`--token-stdin`), never from arguments or environment. **There is
   no CLI flag for plain `http://`**; the opt-in is a per-server key in the config
   file ([ADR 0010](0010-secret-storage-and-tls-trust.md)).
5. **Session arguments:** `--session` is optional and defaults to the single
   active session ([ADR 0004](0004-session-and-process-model.md)).
6. **Headless safety:** `export` and `send` never choose a mismatch alignment; they
   exit with 20 until `session resolve` stored one. `send` exits with 21 when an
   unresolved anomaly applies.
7. **JSON per command and v0.1 additions:** the fields of every v0.1 command are in
   [spec Appendix A.8](../SPECIFICATION.md#appendix-a--data-contracts-v01).
   `session resolve` gains `--no-back` (declare $N_B = 0, makes AC-17 reachable)
   and `--trailing-blank <keep|drop>`; `error.details` may carry structured data
   such as the candidate IDs of exit 51 (DR-03, DR-07, DR-09).
8. **Versioning:** the CLI follows SemVer; commands, exit codes and JSON fields
   above are the public contract from v1.0. A contract test (AC-25) exercises
   every code.

## Consequences
### Positive
* Launchers and scripts can branch on exit codes and parse JSON reliably.
* The contract is testable without hardware (mock servers).

### Negative / Risks
* A stable contract is costly to change; mistakes in v0.x are cheaper than in
  1.x, so the tree is exercised from v0.1.
* 25 non-zero exit codes are many for shell users; the string `error.code` helps.
* Removing the `--allow-http` flag costs convenience for users who really need
  plain HTTP (they edit the config file).

## Rejected alternatives
* **Only 0/1 exit codes with JSON detail:** shell scripts cannot branch.
* **Tokens via `--token` or environment variable:** process list and environment
  leaks.
* **A flag to enable `http://`:** can be set by a script or URL unnoticed.
* **JSON lines output:** not needed; commands emit one result object.
