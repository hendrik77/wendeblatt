# ADR 0006: Code signing, notarization and distribution

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-03, CR-14, CR-15, CR-41 (owner decisions 1 and 10);
[`docs/guides/apple-developer-id.md`](../guides/apple-developer-id.md)

## Context
Several Must requirements depend on a stable code identity: the login Keychain
item ACL is bound to the code identity, so unsigned or ad-hoc-signed builds
re-prompt after every rebuild; the Local Network permission and notifications are
attributed to bundles; the URL scheme needs a bundle; Homebrew has been removing
casks that fail Gatekeeper (current enforcement state not verified here).

## Decision
1. **Apple Developer Program enrolment by the owner**; **Developer ID Application**
   signing, **hardened runtime**, **notarization** with `notarytool` for every
   release artifact. **No App Sandbox** (the CLI must reach the login Keychain,
   the network and the Caches directory freely).
2. **Identifiers** (fixed; changing them later breaks Keychain access):

   | Item | Value |
   | :--- | :--- |
   | Bundle identifier / code-signing identifier (GUI) | `io.github.hendrik77.wendeblatt` |
   | CLI code-signing identifier | `io.github.hendrik77.wendeblatt.cli` |
   | Keychain service name | `io.github.hendrik77.wendeblatt` |
   | Session store directory | `…/Caches/io.github.hendrik77.wendeblatt/` |

3. **Apple Silicon only** (`aarch64-apple-darwin`); **minimum macOS 14**. Owner
   decision 2026-12-19 (CR-41): a universal binary was considered and dropped
   because no Intel Mac is in use; it would double release builds and leave the
   x86_64 build untested. Revisit only on demand.
4. **Distribution:** GitHub Releases (zip/dmg with SHA-256 checksums and build
   provenance attestation) and **an own Homebrew tap**: a formula for the CLI and a
   cask for the app. Proposed tap repository: `hendrik77/homebrew-wendeblatt`
   (name to be confirmed). Whether the cask also links the CLI from the bundle is
   decided during v1.0 packaging. The tap is not subject to homebrew-core
   acceptance rules, but unsigned artifacts are still not shipped.
5. **A bare CLI binary cannot be stapled;** Gatekeeper checks the notarization
   ticket online on first launch. `.app` and `.dmg` are stapled.
6. **Release signing runs only in a GitHub Actions `release` environment** with
   required reviewer; pull requests never see the secrets.
7. **Until enrolment is complete,** development builds are ad-hoc signed. Expect
   Keychain prompts after every rebuild; choose *Allow*, not *Always Allow*.
8. **Bundle requirements:** `NSLocalNetworkUsageDescription` and
   `NSBonjourServices` (`_uscan._tcp`, `_uscans._tcp`) in the GUI bundle.

## Consequences
### Positive
* Stable Keychain access across updates (same Team ID and identifier).
* Gatekeeper-friendly installs; the tap gives a one-command install.
* Provenance and checksums support the supply-chain statement in spec 10.6.

### Negative / Risks
* Annual cost (about 99 USD) and dependency on an Apple account; certificate and
  API key loss would block releases (backup instructions are in the guide).
* CLI and GUI have different code identities; whether they can share a Keychain
  item without a second prompt is **to be verified in Phase 0**.
* Local Network permission attribution for the CLI (Terminal, Raycast or
  Tinycast as responsible process) is **to be verified in Phase 0**; a
  `wendeblatt doctor` check mitigates support cost.
* No sandbox means no sandbox-based containment; the threat model accounts for it
  ([ADR 0014](0014-threat-model.md)).

## Rejected alternatives
* **Unsigned or ad-hoc distribution:** Keychain re-prompts, Gatekeeper friction.
* **Mac App Store with App Sandbox:** the CLI-first design does not fit.
* **homebrew-core submission first:** acceptance criteria and review time; a tap
  is faster and under our control.
* **Self-signed certificate or a shared team certificate:** no Gatekeeper trust.
