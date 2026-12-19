# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
the project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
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

### Changed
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
