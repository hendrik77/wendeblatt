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
* **Password manager (e.g. Bitwarden) as the runtime secret store:** the owner
  uses Bitwarden. Reading the token from it at scan time would need an unlocked
  vault: the `bw` CLI requires a session key (usually in the `BW_SESSION`
  environment variable, which the token rules forbid for Wendeblatt itself) and
  fails when the vault is locked, which breaks unattended launcher runs; the
  Bitwarden desktop app offers no API for other apps on macOS; Bitwarden Secrets
  Manager needs its own access token, which would again have to live in the
  Keychain. Instead, the password manager is the **source of truth and backup**,
  the Keychain the **runtime copy** per Mac. Supported workflow (no extra code):
  `bw get password "<item>" | wendeblatt server set-token <name> --token-stdin`.
  A Bitwarden `SecretStore` backend may be reconsidered after v1.0.

## Implementation notes (v0.2 part A, 2026-12-19)

### API version evidence (closes DR-17)
Checked against the paperless-ngx sources on GitHub (`src/paperless/settings`,
`docs/api.md`) per release:

| Release | Accepted API versions |
| :--- | :--- |
| 2.5 to 2.13 | 1 to 5 |
| 2.14 / 2.15 | up to 6 / up to 7 |
| 2.16 to 2.20.5 | 1 to 9 (default 9 from 2.17) |
| 3.0.0, 3.6.2, dev | 9 and 10 (default 10) |

The earlier value 5 would be rejected by 3.x. **Decision: pin `version=9`**, minimum
server 2.16.0. `docs/api.md` states that v10 redesigns the task endpoint and that v9
keeps serving the legacy list "until support for v9 is dropped" (deprecation policy:
at least one year after a new version). Moving to 10 is a later, separate change.
Verified on real servers: Paperless-ngx 2.20.5 and 3.5.1 (ADR 0013). The target server
of the owner runs 3.5.1; it reports API version 10 and accepts `version=9`.

**Duplicates differ by release.** 2.x and 3.x with `CONSUMER_DELETE_DUPLICATES` fail the
task and name the existing document (exit 36). 3.x by default stores the duplicate as a
new document. There the task answer carries no warning, but `GET /api/documents/<id>/`
lists `duplicate_documents` (same checksum). After a successful task `send` and
`session check` make one best-effort lookup (`?fields=id,duplicate_documents`; any
error is ignored) and report `possible_duplicate_of` (JSON array, empty if none) plus a
non-fatal human warning "Paperless reports this document may be a duplicate of #N".
Exit code stays 0.

### Other decisions
* TLS provider: `rustls` with the **ring** provider (`ureq` features
  `rustls-no-provider` and `platform-verifier`), no post-quantum key exchange; this
  keeps the build free of aws-lc C and CMake. `cargo deny` needed no policy change.
* A per-server `ca_file` **replaces** the platform trust for that server (stricter
  than "adds"): that server is trusted only through that PEM.
* Redirects are never followed (`max_redirects(0)`), environment proxies are ignored,
  `https_only` is set for https servers. The `Authorization` header is marked
  sensitive and built from a zeroizing buffer.
* The Keychain account is `paperless:<server-name>`. The macOS store is in the CLI
  (`security-framework`, macOS only); the trait and a memory store live in
  `wendeblatt-paperless`. On other platforms the CLI uses a store that always answers
  exit 40.
* **Tests inject a store** only through the cargo feature `test-store` of
  `wendeblatt-paperless` (enabled by the CLI's dev-dependency), which reads
  `WENDEBLATT_TEST_SECRET_DIR`. Without the feature the function is a constant `None`;
  CI checks that the release binary does not contain the variable name.
* Tokens are read from the no-echo prompt or the first line of stdin
  (`--token-stdin`), e.g. `bw get password paperless-home | wendeblatt server set-token home --token-stdin`.
  Never from arguments or environment variables.
* Cross-checking macOS on Linux: `ring` compiles C, so use
  `CC_aarch64_apple_darwin=true AR_aarch64_apple_darwin=true cargo check --workspace --target aarch64-apple-darwin`
  (only type-checks; native macOS CI builds normally).

## Implementation notes (v0.2 code review, 2026-12-20)
* **Pagination links (CRW-01):** only the path and query of `next` are used and they
  are requested on the configured server over its own connection settings; scheme, host
  and port of the link are ignored (Django builds them from the request `Host` header,
  which a reverse proxy may rewrite). A link without `/api/` is refused (exit 31). The
  token cannot move because the client never connects to the link's host.
* **Task identity (CRW-04):** the polled task entry must carry the requested `task_id`;
  otherwise exit 34 and the session is kept (`uploaded`), nothing is purged.
* **Connection test (CRW-12):** `/api/ui_settings/` needs `documents.view_uisettings`
  for non-superusers (2.20.5 and 3.5.1). On 403 the test falls back to `/api/profile/`
  (`IsAuthenticated` only, checked in both sources); that body contains the account's
  own token (`auth_token`), so it is parsed only to check that it is JSON and dropped.
  The tag and statistics endpoints were rejected: tags need `view_tag`, and statistics
  reads every document's content.
* **Token hygiene (CRW-07, CRW-08):** the stdin buffer is allocated once at full size
  and wiped on drop; the prompt line is wiped; usage errors of `server set-token` and
  `server add` never quote argument values.
* **System trust (CRW-03):** the Linux test sets `SSL_CERT_FILE`, which the platform
  verifier reads there; the macOS Keychain trust store is a G2 checklist item.
* **Keychain label (CRW-17):** items are labelled "Wendeblatt - Paperless <server>". An
  item written without a label (an older build) is replaced on the next `set-token`.
