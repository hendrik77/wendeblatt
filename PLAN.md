# Wendeblatt – Implementation Plan

**Status:** Draft – waiting for gate G1 (owner review of the concept review)
**Last updated:** 2026-12-19

This plan turns [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) into releases.
Its phase order follows the recommendations of the
[concept review](docs/reviews/2026-12-19-concept-review.md) (CR-33). It becomes
binding once the owner has answered the open decisions at gate G1.

## 1. Working model

| Role | Who | Responsibility |
| --- | --- | --- |
| Project owner | Hendrik | Decisions, review gates G1 and G2, hardware tests on the real scanner |
| Concept reviewer | Claude (Fable) | Independent review of specification and ADRs |
| Developer | Claude (Sonnet) | Implementation, tests, documentation updates |
| Code reviewer | Claude (Sonnet), separate review pass | Review of every change before merge; findings stored in `docs/reviews/` |

### Review gates

| Gate | When | Input for the owner | Outcome |
| --- | --- | --- | --- |
| **G1** | After the concept review | `docs/reviews/2026-12-19-concept-review.md`, section 3 "Decisions needed" | Decisions recorded; spec and ADRs updated; plan becomes binding |
| **G2** | After the first running software (end of v0.2, see below) | Running CLI on the real scanner, code review reports, changelog | Go/no-go for GUI work (v0.3) |

No work beyond the spec/ADR update starts before G1 is passed.

### Engineering practices

- Branch per change, small commits, [Conventional Commits](https://www.conventionalcommits.org/) messages.
- Every change: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`,
  `cargo deny check`, `cargo audit` – locally and in CI.
- Tests first for pure logic (duplex interleaving, URL/CLI parsing); property
  tests for interleaving; HTTP-level mock eSCL and mock Paperless servers.
- Platform-independent crates (`core`, `scanner`, `paperless`) build and test on
  Linux; macOS-only code (Keychain, GUI, bundle) sits behind traits and runs on a
  macOS CI runner (CR-22).
- Every architecture decision as an ADR in `docs/adr/`; every user-visible change
  in `CHANGELOG.md`; SemVer for releases and the CLI JSON contract.
- Secrets never in code, config, CLI arguments, env, logs or test fixtures; a
  canary-token test enforces this (CR-28).

## 2. Phases

### Phase 0 – Concept closure and spikes (before any product code)

1. **G1:** Owner answers the decisions in the review (section 3 there).
2. Update `SPECIFICATION.md` (v1.3) and ADR 0001–0003 with the accepted findings.
3. Write ADRs 0004–0014 as proposed by the review (session model, GUI toolkit,
   signing/distribution, PDF pipeline, eSCL scope, CLI contract, secrets/TLS,
   config/state/logging, IPC/URL scheme, test strategy, threat model).
4. Spikes, each with a short written result:
   - **Scanner (owner, on hardware):** confirm the exact model; record eSCL traces
     (`ScannerCapabilities`, `ScannerStatus`, a full ADF job, ADF empty at start,
     jam, cancel) as test fixtures; check paper path, back-side order and rotation.
   - **macOS:** Local Network prompt from Terminal, Raycast and Tinycast; Keychain
     access from a signed vs. unsigned CLI.
   - **PDF:** JPEG passthrough with `/Rotate` using `pdf-writer` vs. `lopdf`.
   - **GUI toolkit:** egui/eframe vs. SwiftUI shell against the criteria in CR-34
     (decision needed before v0.3, not before v0.1).

### v0.1 – Core and CLI against the mock scanner

- Cargo workspace, CI (Linux + macOS), `cargo deny` policy, `rust-toolchain.toml`,
  MSRV, `SECURITY.md`, `CONTRIBUTING.md`.
- `wendeblatt-core`: duplex interleaving incl. all special cases and mismatch
  handling (CR-04), on-disk session store with lifecycle and locking (CR-01,
  CR-02), temp storage `0700`/`0600`, PDF assembly.
- `wendeblatt-scanner`: `ScannerBackend` trait, eSCL client, HTTP-level mock eSCL
  server with scripted faults (CR-35).
- `wendeblatt-cli`: `profile list`, `scan start|pass2|status|wait|cancel`,
  `session list|purge`, `export`; `--json` with `schema_version`; exit-code table.
- Acceptance: AC-1, AC-2, AC-3, AC-6 against the mock.

### v0.2 – Real scanner, Paperless, Keychain, Script Commands → **first running software (G2)**

- eSCL against the real device; mDNS discovery; capability-driven parameters.
- `wendeblatt-paperless`: upload, task polling, taxonomy fetch, error mapping,
  rustls with platform verifier and optional custom CA, http opt-in per server;
  mock Paperless server and contract test against the official Docker image.
- `SecretStore`: macOS Keychain + in-memory test implementation;
  `server add|test|remove` with no-echo token entry; `doctor` command.
- `integrations/raycast/scripts/`: Script Commands for Raycast (reference) and
  Tinycast (best effort).
- Acceptance: AC-1 to AC-3 on hardware, AC-5 to AC-8, AC-10, AC-13.
- **Gate G2:** owner tests the full flow: scan duplex from Raycast → PDF in
  Paperless.

### v0.3 – Mac GUI

- GUI per ADR 0005: guided two-pass dialog, thumbnail preview (rotate, delete,
  reorder), mismatch resolution, blank-page marking, taxonomy selection, profiles.
- `.app` bundle, `NSLocalNetworkUsageDescription`, optional `wendeblatt://`
  (navigation only).
- Acceptance: AC-2 and AC-4 in the GUI, AC-12 if the URL scheme is in scope.

### v1.0 – Hardening and release

- Threat model in `SECURITY.md`, fuzzing of eSCL and URL parsers, memory budget
  test, accessibility pass.
- Developer ID signing, notarization, universal binary, Homebrew tap (if decided
  at G1).
- Acceptance: all v1.0 ACs incl. AC-9, AC-11, AC-14.

### Deferred (post v1.0 unless decided otherwise at G1)

Unix-socket IPC, TypeScript Raycast extension, upload history, retry queue,
split documents, flatbed, consume-folder export, profile import/export,
ImageCaptureCore/SANE backends, German UI.

## 3. Open decisions (from the concept review)

See section 3 of the [concept review](docs/reviews/2026-12-19-concept-review.md).
The answers will be recorded here and in the corresponding ADRs.

| # | Topic | Recommendation | Owner decision |
| --- | --- | --- | --- |
| 1 | Apple Developer ID & notarization | Yes | _open_ |
| 2 | Session model | On-disk store, transient worker, no daemon, no socket in v1.0 | _open_ |
| 3 | GUI toolkit | Spike; default egui + small Obj-C shim | _open_ |
| 4 | "First running software" for G2 | v0.2 CLI on real scanner + Paperless + Raycast | _open_ |
| 5 | Retention of unfinished sessions | Until task `SUCCESS` or discard; 24 h TTL | _open_ |
| 6 | Mismatch default ($N_F \neq N_B$) | Last sheet(s) lack a back; user override; never headless | _open_ |
| 7 | Trailing blank back | Per profile, default "mark and ask" | _open_ |
| 8 | Tinycast support level | Best effort, Script Commands only | _open_ |
| 9 | URL scheme / socket in v1.0 | URL scheme Should (navigation), socket deferred | _open_ |
| 10 | Minimum versions | macOS 14+, Paperless-ngx 2.x pinned API version | _open_ |
| 11 | UI language | English v1.0, German next | _open_ |
| 12 | Plaintext eSCL on LAN | Accept, document, prefer `_uscans` | _open_ |
