# ADR 0001: Build a dedicated tool instead of using existing scan tools

**Status:** Accepted (owner review G1, 2026-12-19)
**Date:** 2026-12-19
**Related:** CR-44

## Context
We need an open-source scan tool for macOS that takes a single-sided ADF
(simplex feeder, e.g. Epson EcoTank ET-3750), runs two guided passes
(front sides, flip, back sides in reverse order), merges the pages
automatically, uploads securely to **Paperless-ngx**, and can be driven from
**Raycast** (and, best effort, Tinycast).

**Survey date:** the market survey behind this ADR was done for the German draft
of the specification and was **not dated or re-verified** at the time. It was
reviewed on 2026-12-19; star counts and release states are intentionally not
quoted because they change. Details below must be re-checked before relying on
them for a new decision.

* **NAPS2** ([`cyanfish/naps2`](https://github.com/cyanfish/naps2), C#/.NET):
  mature and capable. Offers manual duplex with reversed back sides, but no
  guided two-pass flip dialog, no native Paperless REST API (only a consume
  folder or CLI scripting) and no launcher integration.
* **papercrab** ([`Ninso112/papercrab`](https://github.com/Ninso112/papercrab)):
  conceptually close (Rust/`egui`, guided two-pass flow), but a very young project
  with no audit and no Paperless REST API.
* **Scan Station** ([`BenBoffie/scan-station`](https://github.com/BenBoffie/scan-station)):
  Paperless API support including the macOS Keychain, but no automatic two-pass
  interleaving, a very young project, not notarized by Apple at the time of the
  survey.
* **scan-to-paperless**, **Softduplex**: CLI/server tools only, no Mac GUI
  (links to be added when the survey is repeated).
* **Paperless-ngx built-in double-sided collation**
  ([documentation](https://docs.paperless-ngx.com/usage/)): it **does solve the
  collation itself**, but only for files dropped into the consume folder, not via
  the web UI or REST API. It does not guide the scan, check $N_F$ against $N_B$
  or provide launcher control.
* **Proprietary tools (PDFScanner, VueScan):** not open source, no Paperless
  integration.

## Decision
We build **Wendeblatt** as a small, dedicated open-source tool focused on:

1. a guided two-pass duplex workflow with a defined, testable plausibility check
   (spec section 5),
2. a direct, secure Paperless-ngx REST API client with macOS Keychain and
   platform-verified TLS ([ADR 0010](0010-secret-storage-and-tls-trust.md)),
3. clean launcher control through a stable CLI and Script Commands
   ([ADR 0003](0003-shared-launcher-integration-raycast-format.md)).

The GUI toolkit is a separate decision ([ADR 0005](0005-gui-toolkit.md));
signing and distribution are in [ADR 0006](0006-code-signing-and-distribution.md).

## Consequences
### Positive
* Exact fit for the workflow, including security and launcher requirements.
* Full control over data hygiene, TLS behaviour, Keychain usage and supply chain.
* No patchwork of workarounds (SMB consume folder plus Folder Action).

### Negative / Risks
* Own development and maintenance effort, including scanner compatibility and
  macOS signing and notarization.
* Some Epson models may have eSCL quirks. This is checked in **Phase 0** on the
  real device; the backend sits behind a trait so another one can be added.
* The survey may be stale; a stronger upstream project may appear.

## Rejected alternatives
* **NAPS2 + consume folder / Folder Action:** remains a sensible interim
  workaround that works today, but offers neither Paperless API metadata
  selection nor the guided launcher workflow.
* **Contribute upstream (to papercrab or NAPS2) instead of a new project:**
  rejected. NAPS2 is a large C#/.NET code base whose architecture and governance
  we do not control; adding a guided flow, a Paperless REST client, a stable
  automation contract, Keychain handling and launcher integration would be a
  long-lived fork in a different language. papercrab is a very young single-author
  project with different goals and no security review. Our requirements on
  secrets, TLS, session handling and supply chain need control of the whole code
  base. **Reconsider** if an upstream project adopts these features, and
  re-run the survey at gate G2.
* **Paperless-ngx built-in collation alone:** solves only the collation, only for
  the consume folder, and gives no pre-check or launcher control.
