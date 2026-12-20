# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
the project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- v0.2 part B, scanner side: mDNS discovery (`scanner discover`, `scanner info`
  with `--raw` sanitised eSCL traces, `scanner add`, `scanner trust`); `https://`
  scanners with trust-on-first-use SHA-256 certificate pinning (exit 31 on a missing
  or changed pin); UUID pins resolved at scan time; client-side black and white
  (`bw_threshold`, 1-bit PDF pages); `paper_size` a4, letter and legal honoured
  (manifest version 2, version 1 still readable); rotated private log files
  (ADR 0011); `doctor` discovery check.
- Raycast and Tinycast Script Commands in `integrations/raycast/` (scan fronts, scan
  backs, status, cancel, export PDF, send to Paperless, doctor) with a shellcheck CI job.
- `send` and `session check` warn when Paperless-ngx 3.x stored the document as a
  possible duplicate (`possible_duplicate_of`, exit 0); the contract test runs on
  Paperless-ngx 2.20.5 and 3.5.1 (script default and workflow matrix).
- README "Install from source on macOS" and `docs/guides/g2-test-checklist.md`.
- v0.2 part A, Paperless-ngx: `wendeblatt-paperless` (HTTPS client on `ureq` and
  `rustls` with the platform verifier, per-server `ca_file`, no redirects, no
  insecure-certificate option, `http://` only with `allow_insecure_http`; streamed
  upload, bounded task polling, duplicate detection, taxonomy with cache), a
  `SecretStore` trait with a macOS Keychain store, and a mock Paperless server.
- CLI: `server add|list|set-token|test|remove` (tokens via no-echo prompt or
  `--token-stdin`, for example from Bitwarden; pasted web-UI URLs such as `/dashboard`
  are reduced to the base), `send` (`--wait-timeout`, `--no-wait`), `session check`,
  `scan start|pass2 --send`, `doctor`. Exit codes 30 to 37 and 40 are reachable.
- Contract test against the official Docker image: `scripts/contract-test.sh`, optional
  workflow `contract.yml`; passed on Paperless-ngx 2.20.5.
- `wendeblatt-core`: format-preserving config edits (`toml_edit`).

### Fixed
- Code review of v0.2 (CRW-01 to CRW-17, `docs/reviews/2026-12-20-code-review-v0.2.md`):
  - Taxonomy pagination no longer fails behind a reverse proxy that rewrites `Host`;
    a task answer for another task ID is exit 34 and never purges a session; HTTP 400
    after a name resolved from the cache refreshes the cache once and retries; an
    exact-case name wins over a case-insensitive one.
  - `server test` works for accounts without UI permissions (falls back to
    `/api/profile/`); `https://::1/` and other colon hosts that are not bracketed IPv6
    are refused.
  - mDNS answers with loopback, public, broadcast or multicast addresses or port 0 are
    dropped; a failing https probe of a discovered scanner prints the `--prefer-http`
    command.
  - Token buffers are wiped; a token typed as an argument is not echoed by the usage
    error; the Keychain item has a label; upload file names use local time; log
    rotation is locked across processes and files open with `O_NOFOLLOW`.
  - CI lints the macOS-only code (clippy on the macOS target) and greps the release
    binary for every `WENDEBLATT_TEST_` hook; new tests cover a stolen certificate (bad
    handshake signature), RSA certificates and TLS 1.2.
  - README: Xcode command line tools, toolchain wording, `--prefer-http`, Keychain
    prompts; spec 1.9 aligns the `scanner info` names with the code; the G2 checklist
    has the five new items.

### Changed
- Paperless API version pinned to 9 (was 5, which Paperless-ngx 3.x rejects); minimum
  server 2.16.0 (spec 1.7, ADR 0010, DR-17 closed).

### Fixed
- An empty upload file name made Paperless answer HTTP 400; it now defaults to
  `document.pdf`.

### Added (v0.1)
- `wendeblatt-scanner`: blocking eSCL client (`escl`) on `ureq` without TLS, with a
  hardened `quick-xml` parser (no DOCTYPE or custom entities, size, depth and node
  caps), a capability model that validates the requested resolution, colour mode
  and region, the `ScanSettings` builder, the `NextDocument` loop, the end-of-pass
  decision table of ADR 0008 (404/410 then `ScannerStatus` with `JobState` and
  `AdfState`), `503` retry with bounded backoff, `409` handling, same-origin job
  `Location` and `DELETE` cancel through a thread-safe `CancelHandle`. A
  `ScannerDiscovery` trait is the seam for mDNS in v0.2.
- `wendeblatt-scanner` feature `mock`: an in-process HTTP eSCL server with scripted
  jobs (n pages, jam at page k, busy, 404 vs 410, job not listed after the end,
  malformed or oversized XML, slow pages, cancel) and generated numbered JPEG pages;
  `cargo run -p wendeblatt-scanner --features mock --example mock-escl` runs it
  standalone.
- `wendeblatt` CLI commands: `profile list|show`, `scan start|pass2|status|wait|cancel`
  (blocking by default, `--detach` runs a background worker), `session
  list|show|resolve|purge`, `export -o file.pdf`, `config path`; `--json` with
  `schema_version`, logs on stderr with `-v`; exit codes of spec 9.3. SIGINT and
  SIGTERM cancel the scanner job and end the pass with exit 15, pages kept.
- `WENDEBLATT_CONFIG` overrides the config file path (tests, development).
- Integration tests: AC-1, AC-2, AC-3, AC-17, AC-23, restarts, scanner busy and
  unreachable, rogue scanner, cancel, killed worker, `--detach` with `scan wait`,
  and exact JSON field sets for every command; client tests for every row of the
  decision table.
- ADR implementation notes: 0008 (client, B/W and `paper_size` limits), 0009
  (`--detach`, deferred commands, `scan wait`), 0011 (paths, logging); specification
  v1.5.

- English specification (`docs/SPECIFICATION.md`), translated from the German
  draft v1.2.
- ADR 0001 (build instead of existing tools), ADR 0002 (Rust as core language),
  ADR 0003 (shared launcher integration via the Raycast format), translated to
  English.
- `README.md`, `PLAN.md` and this changelog.
- Concept review report (`docs/reviews/`).
- ADRs 0004 to 0014: session and process model, GUI toolkit (proposed), code
  signing and distribution, PDF pipeline (proposed), scanner protocol and eSCL
  semantics, CLI contract, secret storage and TLS trust, configuration and
  logging, IPC and URL scheme (deferred), test strategy, threat model.
- Documentation review report (`docs/reviews/2026-12-19-docs-review.md`).
- `docs/adr/README.md` index of all ADRs with status.
- `SECURITY.md` with private reporting via GitHub Security Advisories.
- `docs/guides/apple-developer-id.md` owner guide for enrolment, signing and
  notarization.
- Specification: session model and lifecycle, exact mismatch alignment and AC-2
  sequence, trailing-blank policy, eSCL end-of-pass rules, Paperless API details,
  CLI command tree, exit-code table and JSON `schema_version` rule, config, state
  and log locations, TLS rules, network context (local network and Tailscale),
  PDF pipeline, i18n and accessibility, change history, acceptance criteria AC-15
  to AC-25.

- Specification Appendix A "Data contracts (v0.1)": session ID (ULID), session
  manifest, per-pass and per-session state machines, locking and lock paths,
  restart and `--force` rules, `session resolve --no-back` (makes AC-17 reachable),
  trailing-blank scope, JSON output shape of every v0.1 command, eSCL end-of-pass
  fallback without job information (closes DR-03 to DR-10, DR-12 to DR-15).
- ADR 0011 appendix: `config.toml` key tables, name and slug grammar, blank
  threshold definition and limits; commented `docs/examples/config.example.toml`.
- Cargo workspace with `wendeblatt-core`, `wendeblatt-scanner` (trait only),
  `wendeblatt-paperless` (skeleton) and the `wendeblatt` CLI (command tree skeleton);
  `rust-toolchain.toml`, MSRV 1.89, workspace lints (`unsafe_code = "forbid"`,
  clippy pedantic), `deny.toml`, committed `Cargo.lock`.
- `wendeblatt-core`: exact duplex interleaving with mismatch alignment and property
  tests; on-disk session store with checked state machine, advisory locks, atomic
  manifest writes, TTL purge and crash cleanup; streaming PDF assembly with JPEG
  passthrough (`pdf-writer`); blank-page marking; `config.toml` model; `Secret`
  type; error type and exit-code enum matching spec 9.3.
- CI (`.github/workflows/ci.yml`: Linux fmt, clippy, tests, `cargo deny`, `cargo
  audit`, macOS target check, MSRV; macOS build and test; actions pinned by commit
  SHA), Dependabot for cargo and GitHub Actions, `CONTRIBUTING.md`.

### Fixed
- `wendeblatt-core`: `PdfSummary.bytes` now is the size of the finished PDF (it
  excluded the page tree, catalog and cross-reference table).
- Code review CRV-01: a restart (`scan start --force`, `--session`, `scan pass2`) that
  fails or is cancelled before its first page no longer destroys the old pass; the old
  pages are set aside and restored (spec A.3 P6, ADR 0004 item 11). A failed
  `scan pass2` also keeps a stored `--no-back` alignment.
- Code review CRV-04: a detached pass whose first page fails keeps its session, so
  `scan wait` reports exit 12 or 14 instead of `session not found` (50).
- Code review CRV-07: `scan start --session` and `scan pass2` on a running pass exit
  52 (spec A.5), not 13; the session lock is taken before the scanner lock.
- Code review CRV-05: the eSCL job is deleted on the scanner on every abnormal end of
  a pass (protocol and limit errors, page-limit error, a caller that gives up) through
  a drop guard; `SIGHUP` now cancels a pass like `SIGTERM`.
- Code review CRV-06: a pass of exactly `max_pages_per_pass` pages ends cleanly
  instead of exit 14.
- Code review CRV-08: text that a scanner controls (XML root element name, make and
  model, document formats, HTTP error text) is made printable (control and bidi
  characters replaced, length capped) before it reaches a message
  (`wendeblatt_core::text::printable`), so a rogue device cannot set the terminal
  title or inject escape sequences.
- Code review CRV-09: `export -o` now creates the PDF with mode 0600 (it was the
  umask, typically 0644) and refuses to replace an existing file unless `--force` is
  given (exit 2). Spec 9.1 and 10.4 amended.
- Code review CRV-10: an existing store directory (for example a `WENDEBLATT_HOME`
  chosen by the user) is no longer chmod'ed to 0700; a symlink, a foreign owner or a
  group/other-writable directory is refused with exit 60.
- Code review CRV-03: `scan cancel` no longer signals the PID stored in the session
  lock file (it survives a SIGKILL and can be reused by an unrelated process). It now
  creates a cancel request file that the worker watches; the `nix` dependency of the
  CLI is gone. `scan cancel` waits up to 100 s (was 30 s) for the worker to stop.
- Code review CRV-02: page analysis decodes JPEGs at reduced scale (`jpeg-decoder`
  DCT scaling, luma only) instead of a full RGB decode, so a page of the pixel limit
  needs about 22 MiB instead of several hundred (measured). The default `max_pixels` is now
  64 million (A4 at 600 dpi in colour is 35 million) and configurable up to 150
  million (was 150 million, up to 600 million). Progressive JPEGs above 16 million
  pixels are refused (exit 14). `image` is a dev-dependency only. New process-level
  memory test `memory_pipeline.rs` (receive, blank detection, PDF; CRV-T2).
- Code review CRV-11: a new session is created under a staging name and renamed into
  place when complete, so a concurrent command's housekeeping can no longer make
  `scan start` fail with exit 52 on a brand-new session (reproduced with three
  concurrent housekeeping loops).
- Code review CRV-12: a failing directory `fsync` after a successful atomic rename is
  logged instead of failing the write (the file is already in place, and callers
  rolled back state that the disk had). `scan cancel` waits for a slow device.

### Known limitations (v0.1; resolved in v0.2 part B except the last)
- Scanners over plain `http://` only, B/W as greyscale, `paper_size` not honoured, no
  mDNS discovery, no log files.
- Not tested on a real scanner (gate G2).

### Changed
- Platform narrowed to Apple Silicon only (CR-41, owner decision); no universal
  binary.
- Commands of v0.2 (`scanner`, `send`, `server`, `doctor`, `session check`, `--send`)
  are part of the command tree and exit 1 with "not available in v0.1".
- Specification raised to version 1.4: one running pass per scanner instead of one
  active session per scanner (DR-06); `session check` defaults to the single
  `uploaded` session (DR-05); `session resolve` gains `--no-back` and
  `--trailing-blank`; AC-17 and AC-23 reworded to be reachable.
- ADR 0007 accepted: `pdf-writer` chosen with evidence (JPEG passthrough, `/Rotate`,
  streaming memory profile, independent reader validation).
- Documentation review report: DR-03 to DR-10, DR-12 to DR-15, DR-21 and DR-22
  marked resolved.
- Specification raised to version 1.3, status "Accepted (gate G1, 2026-12-19)":
  v1.0 scope reduced (Unix-socket IPC, TypeScript extension, upload history,
  retry queue, split, flatbed, consume-folder export and profile import/export
  deferred; URL scheme is a Should; local PDF export is a Must), minimum macOS 14
  with a universal binary, Paperless-ngx 2.x with a pinned API version header
  (to be verified in Phase 0), acceptance criteria rewritten so every
  release-blocking criterion maps to a Must, roadmap aligned with `PLAN.md`.
- ADR 0001 to 0003 accepted at gate G1 and revised: survey date and links and the
  "contribute upstream" alternative (0001), GUI choice split out and signing
  referenced (0002), CLI made normative, socket deferred, idempotency wording
  fixed, Tinycast marked best effort with tested version to be recorded (0003).
- Non-goal "no persistent local database" reworded to "no document archive".
- Page-count notation in the specification changed from $N_V$/$N_R$ (German
  *Vorderseite*/*Rückseite*) to $N_F$/$N_B$ (front/back).
- License fixed to MIT (matching the existing `LICENSE` file).
