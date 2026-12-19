# Architecture Decision Records

Decisions are recorded as short ADRs. Status values: **Proposed**, **Accepted**,
**Accepted – deferred** (decided not to build in v1.0, design constraints fixed),
**Superseded**. ADRs 0001–0003 were accepted at the owner review (gate G1,
2026-12-19), together with the findings of the
[concept review](../reviews/2026-12-19-concept-review.md). ADR 0005 stays open
until its Phase 0 spike finishes; ADR 0007 was accepted in v0.1 with the library
decision (`pdf-writer`).

| No. | Title | Status | Related findings |
| :--- | :--- | :--- | :--- |
| [0001](0001-build-instead-of-existing-tools.md) | Build a dedicated tool instead of using existing scan tools | Accepted | CR-44 |
| [0002](0002-rust-as-core-language.md) | Rust for core, scanner client, Paperless API and CLI | Accepted | CR-22, CR-45 |
| [0003](0003-shared-launcher-integration-raycast-format.md) | Launcher integration via the CLI and Raycast Script Commands | Accepted | CR-16, CR-17, CR-18, CR-30, CR-46 |
| [0004](0004-session-and-process-model.md) | Session and process model | Accepted | CR-01, CR-02, CR-18–CR-21 |
| [0005](0005-gui-toolkit.md) | GUI toolkit | Proposed – decided by Phase 0 spike | CR-16, CR-34 |
| [0006](0006-code-signing-and-distribution.md) | Code signing, notarization and distribution | Accepted | CR-03, CR-14, CR-15, CR-41 |
| [0007](0007-pdf-assembly-and-image-pipeline.md) | PDF assembly and image pipeline | Accepted (library: `pdf-writer`, v0.1) | CR-36, CR-37 |
| [0008](0008-scanner-protocol-scope-and-escl-semantics.md) | Scanner protocol scope and eSCL semantics | Accepted | CR-06, CR-10–CR-12, CR-27, CR-35 |
| [0009](0009-cli-contract.md) | CLI contract | Accepted | CR-18, CR-23, CR-38 |
| [0010](0010-secret-storage-and-tls-trust.md) | Secret storage and TLS trust | Accepted | CR-14, CR-26, CR-28 |
| [0011](0011-configuration-state-and-logging.md) | Configuration, local state and logging | Accepted | CR-02, CR-20, CR-21, CR-28, CR-39 |
| [0012](0012-ipc-and-url-scheme-deferred.md) | IPC and URL scheme (deferred features) | Accepted – deferred | CR-19, CR-25 |
| [0013](0013-test-strategy.md) | Test strategy | Accepted | CR-09, CR-13, CR-22, CR-35 |
| [0014](0014-threat-model.md) | Threat model | Accepted | CR-12, CR-24, CR-25, CR-27, CR-29 |

## Template

Title, **Status**, **Date**, **Related**, Context, Decision, Consequences
(Positive, Negative / Risks), Rejected alternatives. Keep an ADR focused; supersede
rather than rewrite once it is accepted and implemented.
