# Wendeblatt – Implementation Plan

**Status:** Binding – gate G1 passed on 2026-12-19 (all recommendations accepted)
**Last updated:** 2026-12-20 (v0.1 complete; v0.2 parts A and B done and independently code-reviewed, all findings resolved (CRW-01 to CRW-17); G2 ready: waiting for the owner's hardware test)

This plan turns [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) into releases.
Its phase order follows the recommendations of the
[concept review](docs/reviews/2026-12-19-concept-review.md) (CR-33). The owner
accepted all recommendations at gate G1 (see section 3).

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

**Status: implemented (2026-12-19).** The acceptance criteria listed below are
covered by automated tests against the mock scanner. Known gaps carried to v0.2:
HTTPS scanners (certificate pinning), mDNS discovery, client-side B/W thresholding,
`paper_size` (not in the manifest snapshot yet), log files, and everything of the
Paperless and Keychain scope. Implementation notes:
[ADR 0008](docs/adr/0008-scanner-protocol-scope-and-escl-semantics.md),
[ADR 0009](docs/adr/0009-cli-contract.md),
[ADR 0011](docs/adr/0011-configuration-state-and-logging.md).

| Item | Status | Where |
| --- | --- | --- |
| Workspace, CI, deny, toolchain, SECURITY, CONTRIBUTING | done (part A) | repository root |
| `wendeblatt-core` (interleaving, session store, PDF, blank marking, config) | done (part A) | `crates/wendeblatt-core` |
| eSCL client incl. the ADR 0008 decision table | done | `crates/wendeblatt-scanner/src/escl` |
| HTTP-level mock eSCL server with scripted faults | done | `crates/wendeblatt-scanner/src/mock` |
| CLI: `profile`, `scan`, `session`, `export`, `config path`, `--json`, exit codes | done | `apps/wendeblatt-cli` |
| AC-1, AC-2, AC-3, AC-17, AC-23 as integration tests | done | `apps/wendeblatt-cli/tests/acceptance.rs` |
| JSON contract tests per command (A.8) | done | `apps/wendeblatt-cli/tests/json_contract.rs` |
| Independent code review of v0.1 (Sonnet) | **open** | `docs/reviews/` |

- Cargo workspace, CI (Linux + macOS), `cargo deny` policy, `rust-toolchain.toml`,
  MSRV, `SECURITY.md`, `CONTRIBUTING.md`.
- `wendeblatt-core`: duplex interleaving incl. all special cases and mismatch
  handling (CR-04), on-disk session store with lifecycle and locking (CR-01,
  CR-02), temp storage `0700`/`0600`, PDF assembly.
- `wendeblatt-scanner`: `ScannerBackend` trait, eSCL client, HTTP-level mock eSCL
  server with scripted faults (CR-35).
- `wendeblatt-cli`: `profile list|show`, `scan start|pass2|status|wait|cancel`,
  `session list|show|resolve|purge`, `export`, `config path`; `--json` with
  `schema_version`; exit-code table (spec section 9.3).
- Acceptance (against the mock): AC-1, AC-2, AC-3, AC-6, AC-9, AC-15 to AC-19,
  AC-22 to AC-25; AC-4 as session flags. AC-6, AC-24 and AC-25 are partial until
  v0.2 (no Paperless client yet; see spec section 14).

### v0.2 – Real scanner, Paperless, Keychain, Script Commands → **first running software (G2)**

**Status: implemented and code-reviewed (2026-12-20, findings CRW-01 to CRW-17 resolved), G2 ready: waiting for the owner hardware test.** Checklist: [`docs/guides/g2-test-checklist.md`](docs/guides/g2-test-checklist.md). Contract test passed on Paperless-ngx 2.20.5 and 3.5.1.

- eSCL against the real device; mDNS discovery; capability-driven parameters.
- `wendeblatt-paperless`: upload, task polling, taxonomy fetch, error mapping,
  rustls with platform verifier and optional custom CA, http opt-in per server;
  mock Paperless server and contract test against the official Docker image.
- `SecretStore`: macOS Keychain + in-memory test implementation;
  `server add|test|remove` with no-echo token entry; `doctor` command.
- `integrations/raycast/scripts/`: Script Commands for Raycast (reference) and
  Tinycast (best effort).
- CLI additions: `scanner discover|info`, `send`, `server add|list|set-token|test|remove`,
  `session check`, `doctor`.
- Acceptance: AC-1 to AC-3 on hardware, AC-5, AC-7, AC-8, AC-10, AC-11, AC-13, AC-14,
  AC-20, AC-21; completion of AC-6, AC-24, AC-25.
- **Gate G2:** owner tests the full flow: scan duplex from Raycast → PDF in
  Paperless. At G2 the survey of existing tools in
  [ADR 0001](docs/adr/0001-build-instead-of-existing-tools.md) is re-run.

### v0.3 – Mac GUI

- GUI per ADR 0005: guided two-pass dialog, thumbnail preview (rotate, delete,
  reorder), mismatch resolution, blank-page marking, taxonomy selection, profiles.
- `.app` bundle, `NSLocalNetworkUsageDescription`, optional `wendeblatt://`
  (navigation only).
- Acceptance: AC-2 and AC-4 in the GUI, AC-12 if the URL scheme is in scope.

### v1.0 – Hardening and release

- Threat-model review ([ADR 0014](docs/adr/0014-threat-model.md)), fuzzing of eSCL and URL parsers, memory budget
  test, accessibility pass.
- Developer ID signing, notarization, Apple Silicon release build, Homebrew tap
  ([ADR 0006](docs/adr/0006-code-signing-and-distribution.md)).
- Acceptance: all v1.0 ACs incl. AC-9, AC-11, AC-14.

### Deferred (post v1.0)

Unix-socket IPC, TypeScript Raycast extension, upload history, retry queue,
split documents, flatbed, consume-folder export, profile import/export,
ImageCaptureCore/SANE backends. German UI is a Should in the specification
(English first, decision 11).

## 3. Decisions (gate G1, 2026-12-19)

See section 3 of the [concept review](docs/reviews/2026-12-19-concept-review.md).
The answers are recorded here and in the corresponding ADRs.

| # | Topic | Recommendation | Owner decision |
| --- | --- | --- | --- |
| 1 | Apple Developer ID & notarization | Yes | Accepted – owner enrols; see [`docs/guides/apple-developer-id.md`](docs/guides/apple-developer-id.md) |
| 2 | Session model | On-disk store, transient worker, no daemon, no socket in v1.0 | Accepted |
| 3 | GUI toolkit | Spike; default egui + small Obj-C shim | Accepted |
| 4 | "First running software" for G2 | v0.2 CLI on real scanner + Paperless + Raycast | Accepted |
| 5 | Retention of unfinished sessions | Until task `SUCCESS` or discard; 24 h TTL | Accepted |
| 6 | Mismatch default ($N_F \neq N_B$) | Last sheet(s) lack a back; user override; never headless | Accepted |
| 7 | Trailing blank back | Per profile, default "mark and ask" | Accepted |
| 8 | Tinycast support level | Best effort, Script Commands only | Accepted |
| 9 | URL scheme / socket in v1.0 | URL scheme Should (navigation), socket deferred | Accepted |
| 10 | Minimum versions | macOS 14+, Paperless-ngx 2.x pinned API version | Accepted |
| 11 | UI language | English v1.0, German next | Accepted |
| 12 | Plaintext eSCL on LAN | Accept, document, prefer `_uscans` | Accepted. Network context: scanner and Paperless are reached on the **local network and via Tailscale**. Tailscale traffic is WireGuard-encrypted; mDNS does not cross Tailscale, so manual scanner/server URLs (incl. MagicDNS `*.ts.net` names) are first-class |
