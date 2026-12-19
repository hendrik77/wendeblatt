# ADR 0014: Threat model

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-12, CR-24, CR-25, CR-27, CR-29 (owner decision 12);
[`SECURITY.md`](../../SECURITY.md)

## Context
The draft had security rules but no explicit threat model. Wendeblatt handles
private documents and one API token, talks to devices on the local network and
over Tailscale, and parses untrusted scanner data.

## Decision
### Assets
* Document contents (scans in the session store, the PDF, the upload).
* The Paperless API token (Keychain).
* Metadata: server URLs, taxonomy names, titles, scanner identity.
* Integrity of the output: a wrongly interleaved PDF is a harm too.

### Adversaries in scope
| Adversary | Examples | Main controls |
| :--- | :--- | :--- |
| Rogue or spoofed scanner on the network | fake `_uscan` service, malicious XML/JPEG | pinning, same-origin `Location`, XML without DTD, input caps, fuzzing ([ADR 0008](0008-scanner-protocol-scope-and-escl-semantics.md)) |
| Passive network observer on untrusted networks | café Wi-Fi | HTTPS to Paperless by default; plaintext only by explicit per-server opt-in |
| Active network attacker towards Paperless | TLS interception, redirect to another origin | rustls + platform verifier, per-server CA scope, no cross-origin or downgrade redirects ([ADR 0010](0010-secret-storage-and-tls-trust.md)) |
| Other local app or web page | opening `wendeblatt://` | navigation-only scheme ([ADR 0012](0012-ipc-and-url-scheme-deferred.md)), no localhost port |
| Compromised dependency or release | malicious crate, tampered binary | locked deps, `cargo deny`/`audit`, pinned Actions, checksums, provenance (spec 10.6), signing ([ADR 0006](0006-code-signing-and-distribution.md)) |
| Stolen backup or disk | | sessions excluded from backups, bounded retention; FileVault assumed |
| Careless launcher script | path hijack, token in script | fixed absolute paths, no tokens in scripts |

### Network context: local network and Tailscale
* Scanner and Paperless are used on the local network and via Tailscale.
* **Plaintext eSCL and plaintext `http://` Paperless are acceptable only on links
  the user trusts.** Tailscale traffic is WireGuard-encrypted, so inside the
  tailnet this is reasonable; on an untrusted network it is not. Wendeblatt does
  not classify networks: the per-server opt-in is the control, and `doctor`
  reports the transport in use.
* mDNS does not cross Tailscale; manual URLs (MagicDNS names, `100.x`) are
  first-class, so a spoofed mDNS announcement is less relevant there, but a
  compromised tailnet node can still be a rogue peer. Tailnet access control is
  the user's responsibility.
* `tailscale cert` HTTPS certificates are publicly trusted; they expose the
  machine name in Certificate Transparency logs.

### Reference deployment
The owner's deployment (spec section 10.3a): scanner on the home Wi-Fi only (not on
Tailscale); Paperless-ngx on the homelab server `dune`, always reached via its
Tailscale name (also at home); three MacBooks, two macOS users. Plaintext eSCL therefore only crosses
the home Wi-Fi (WPA-protected, trusted by the owner). Users are separated by macOS
accounts: each has their own Keychain item, config and session store.

### Out of scope (non-goals)
* **Malware running as the same user:** it can run the CLI once the Keychain
  prompt was answered "Always Allow", read session files and read the screen.
* A malicious or compromised Paperless server beyond what TLS and size limits
  prevent.
* Physical access to an unlocked Mac; secure erase on APFS/SSD.
* Availability attacks (a scanner that never answers is handled by timeouts, not
  defended against).

### Trust boundaries
Scanner → client (untrusted data); client → Paperless (authenticated, TLS);
launcher scripts → CLI (trusted caller, untrusted arguments); URL scheme → GUI
(untrusted); filesystem session store (trusted to the user only).

## Consequences
### Positive
* Controls are traceable to adversaries; reviewers can check the list.
* Explicit non-goals avoid false assurance.

### Negative / Risks
* Plaintext scan data on the LAN or tailnet is a known, accepted exposure.
* The model reflects the pre-implementation design; it must be re-reviewed at
  v1.0 and whenever IPC or the URL scheme change.
* Tailscale-specific behaviour (Local Network prompt on tailnet addresses) is
  **to be verified in Phase 0**.

## Rejected alternatives
* **Treating the threat model as a section of `SECURITY.md` only:** `SECURITY.md`
  links here; the full model is versioned with the other decisions.
* **Automatic "tailnet = trusted" detection:** a heuristic that could silently
  downgrade transport.
* **Demanding HTTPS for the scanner:** not offered by most devices.
