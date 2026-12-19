# Security policy

## Reporting a vulnerability

Please report vulnerabilities **privately** through GitHub Security Advisories:
open the repository's **Security** tab and choose **Report a vulnerability**
(<https://github.com/hendrik77/wendeblatt/security/advisories/new>). Do not open
a public issue for a suspected vulnerability, and do not include real API tokens
or private documents in a report.

Include the affected version or commit, steps to reproduce, and the impact you
expect. You can expect an acknowledgement; there is no guaranteed response time
because this is a single-maintainer project.

## Supported versions

No version has been released yet. Until `v1.0`, only the `main` branch is
considered; fixes are not backported. This section is updated at the first
release.

## Threat model

The assets, adversaries, trust boundaries and explicit non-goals are described in
[ADR 0014](docs/adr/0014-threat-model.md). In short: Wendeblatt defends against
malformed scanner data, network attackers towards Paperless-ngx, misuse of
launcher entry points and supply-chain issues. It does **not** defend against
malware running as the same user or against physical access to an unlocked Mac.
Plaintext eSCL and opt-in `http://` Paperless connections are accepted only on
links the user trusts (local network, Tailscale).

## Handling of secrets

Paperless API tokens are stored only in the macOS Keychain and must never appear
in logs, configuration files, arguments or issues (see
[ADR 0010](docs/adr/0010-secret-storage-and-tls-trust.md)). If you find a place
where a token leaks, please report it as a vulnerability.
