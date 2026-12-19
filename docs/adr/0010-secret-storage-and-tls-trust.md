# ADR 0010: Secret storage and TLS trust

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-14, CR-26, CR-28 (owner decision 12)

## Context
Paperless API tokens are the only long-lived secret. macOS Keychain behaviour
depends on code identity and on whether the keychain is unlocked, and the draft
did not define the TLS stack, the scope of a custom CA, redirect handling or the
place of the `http://` opt-in. The scanner and Paperless are reached on the local
network and via Tailscale.

## Decision
### Secret storage
1. Tokens live **only in the macOS login Keychain** as generic-password items:
   service `io.github.hendrik77.wendeblatt`, account = `paperless:<server-name>`.
   The file-based login keychain is used (no entitlements needed for a bare CLI).
   The data-protection keychain is not used.
2. A **`SecretStore` trait** with two implementations: macOS Keychain, and
   in-memory for tests and Linux CI. A locked or denied Keychain yields exit
   code 40 with a hint; headless sessions over SSH may fail this way.
3. The token is held in a **secret type** that redacts in `Debug`/`Display` and
   zeroizes on drop (candidate crates: `secrecy`, `zeroize`; confirmed in v0.2).
   HTTP debug logging stays off. Document titles are not logged by default.
4. A **canary-token test** in CI greps logs, `--json` output, the config file and
   the session directory (automates AC-5).
5. Tokens are entered via no-echo TTY or stdin only.

### TLS
6. **`rustls` with `rustls-platform-verifier`.** A CA trusted in the macOS system
   keychain works without a PEM file.
7. An optional **per-server PEM** (`ca_file`) adds a root **for that server only**.
   There is **no "accept invalid certificates" option** in any form.
8. **No redirects** to another origin and none from `https` to `http`.
9. **Plain `http://` is a per-server opt-in** (`allow_insecure_http = true`) in
   `config.toml`, never a CLI flag, URL parameter or environment variable. A server
   without the opt-in refuses `http://` (exit 31).
10. **Tailscale context:** tailnet traffic is WireGuard-encrypted, so the `http://`
    opt-in is a reasonable choice for a server only reached inside the tailnet; the
    decision stays explicit per server, with **no automatic "tailnet = trusted"
    detection in v1.0**. For HTTPS, a certificate from `tailscale cert` is publicly
    trusted (Let's Encrypt) and works with the platform verifier without a custom
    CA. Such certificates are listed in public Certificate Transparency logs.

## Consequences
### Positive
* One trusted mechanism for tokens; nothing secret on disk or in arguments.
* Corporate or home CAs trusted by macOS work without extra configuration.
* No way to weaken certificate verification by mistake.

### Negative / Risks
* Keychain items are bound to the code identity: unsigned or re-signed builds
  re-prompt, and CLI and GUI may need separate approval
  ([ADR 0006](0006-code-signing-and-distribution.md); **to be verified in
  Phase 0**).
* Same-user malware can read the token once the user chose "Always Allow";
  out of scope ([ADR 0014](0014-threat-model.md)).
* Editing a config file to enable `http://` is less convenient than a flag.
* `rustls-platform-verifier` depends on macOS Security framework behaviour; its
  handling of unusual trust settings is **to be verified in Phase 0**.

## Rejected alternatives
* **Token in the config file or an environment variable:** leaks via backups,
  process list and logs.
* **Own encrypted file with a master password:** reinvents the Keychain.
* **`native-tls`/OpenSSL:** extra system dependency and inconsistent trust.
* **"Skip verification" option for self-signed servers:** a single support
  request would turn it into the default; a per-server CA covers the use case.
* **Following cross-origin redirects:** token exposure to a third party.
