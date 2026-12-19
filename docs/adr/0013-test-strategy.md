# ADR 0013: Test strategy

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-22, CR-35, CR-09, CR-13

## Context
A trait-level `mock` scanner does not exercise the eSCL HTTP/XML client, and a
mock Paperless was only mentioned. Keychain, GUI, bundle, signing and Local Network
code can only run on macOS, while development and CI start on Linux. Real
hardware is needed for traces and paper-path behaviour.

## Decision
1. **HTTP-level mocks.** The mock scanner is a real in-process HTTP eSCL server
   with scripted faults: jam at page *k*, `503` busy, `404` vs `410` at end of job,
   slow pages, malformed XML, oversized responses, missing pages. The mock
   Paperless likewise: `401`, `403`, `413`, task `FAILURE`, duplicate, slow task,
   paginated taxonomy, cross-origin redirect.
2. **Fixtures from hardware:** ET-3750 traces recorded in Phase 0
   (`ScannerCapabilities`, `ScannerStatus`, full job, ADF empty at start, jam,
   cancel) replace invented responses in the mock where they differ.
3. **Property tests** for interleaving (spec 5.6) and for session-store
   transitions; unit tests for all special cases.
4. **Contract test** against the official Paperless-ngx Docker image in CI;
   it also verifies the pinned API version (spec 8).
5. **Platform split:** Linux CI runs `fmt`, `clippy -D warnings`, tests for
   `core`, `scanner`, `paperless`, the CLI against mocks, `cargo deny`, `cargo
   audit`. A macOS CI runner builds the CLI and GUI, runs Keychain tests
   against a temporary keychain, and the signing job (release only).
6. **Security tests:** canary-token grep (AC-5), temp audit (AC-6), fuzzing of the
   eSCL XML parser and (if shipped) the URL parser, redirect and TLS tests.
7. **Performance test:** the memory budget of spec 10.8 on a 100-page job.
8. **Manual hardware checklist** (owner, before each gate): real-scanner duplex
   run, jam, cancel, Local Network prompt from Terminal and Raycast, Keychain
   prompt behaviour, Raycast Script Commands, optional Tinycast check.
9. **AI-assisted development** does not change the bar: every change is reviewed
   by a separate review pass and stored in `docs/reviews/`
   ([`PLAN.md`](../../PLAN.md)).

## Consequences
### Positive
* Most of the product is testable offline and on Linux; faults are reproducible.
* The HTTP-level mocks double as protocol fixtures and documentation.

### Negative / Risks
* The mocks encode our understanding of the protocol; real devices may differ
  (mitigated by recorded traces and the owner's hardware checklist).
* The macOS runner adds cost and a second CI path.
* The Docker contract test needs network access and image pulls, so it may be
  flaky or slow.
* Keychain and Local Network behaviour cannot be fully automated.

## Rejected alternatives
* **Trait-only mocks:** skip the HTTP/XML layer, which is where the bugs are.
* **Tests only against real hardware:** not reproducible, not CI-capable.
* **Contract test only against a mock Paperless:** misses API drift.
* **macOS-only CI:** slower and costlier for the bulk of the code.
