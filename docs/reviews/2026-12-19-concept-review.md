# Wendeblatt concept review

**Date:** 2026-12-19  
**Reviewer:** Claude (Fable), independent concept review  
**Scope:** `docs/SPECIFICATION.md` v1.2, ADR 0001–0003  
**Status:** Awaiting owner review (gate G1)

Reviewed, without editing anything: `/home/user/wendeblatt/docs/SPECIFICATION.md` (v1.2) and `/home/user/wendeblatt/docs/adr/0001-build-instead-of-existing-tools.md`, `0002-rust-as-core-language.md`, `0003-shared-launcher-integration-raycast-format.md`.

Confidence tags on external facts: **[H]** high, **[M]** medium, **[L]** low or unverified. I did three quick web searches (Tinycast, Paperless API, Homebrew cask policy); everything else is from knowledge and nothing was tested on hardware.

## 1. Executive summary

The concept is sound in its core: the duplex formula and AC-1 are correct, the Paperless endpoint and auth header are correct, and the security instincts are good. It is not yet implementable as written, for five reasons:

1. **No session/process model.** `scan start` followed later by `scan pass2 --session` from short-lived launcher processes needs a defined state owner. The spec only describes a socket owned by the GUI, yet schedules AC-10-style behaviour ("session IDs") in Phase 1, before the GUI exists.
2. **Contradictory retention rules.** "Delete on app exit", "no persistent local DB" and AC-6 conflict with AC-3, AC-7, AC-11, the upload history, the taxonomy cache and the retry queue.
3. **Signing and bundling is treated as an afterthought, but several Musts depend on it.** Keychain UX, the Local Network prompt, the URL scheme, notifications and Homebrew cask distribution all need a Developer-ID-signed, notarized `.app`.
4. **The page count is trusted too much.** eSCL "404 on NextDocument" is not a reliable "ADF empty" signal on its own, and with `N_F ≠ N_B` the spec does not define which sheet lacks its back. The check also cannot see a double-feed in both passes.
5. **v1.0 is over-scoped.** Socket IPC, URL scheme, the optional extension, multi-server and Tinycast parity are all Must. The GUI toolkit is undecided although it determines the URL scheme, notifications, accessibility and build chain.

Recommendation: fix findings CR-01 to CR-06 in the spec and add six ADRs before Phase 1. Reorder the roadmap so that a CLI-only vertical slice (mock → real scanner → local PDF → Paperless) is the "first running software" for the owner's second review.

## 2. Findings

### 2.1 Correctness: duplex logic and acceptance criteria

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-04 | High | Duplex §5, AC-2 | With `N_F ≠ N_B` the alignment is undefined. With reversal on, 5 fronts and 4 backs can mean the last sheet has no back (B1 belongs to sheet 4), the first sheet's back is missing, or a double-feed occurred mid-stack. "Correctly marked 9-page PDF" is not testable. `N_B > N_F` is not specified at all. | Define a total function: a default alignment (pair from the end of the stack) plus an explicit user choice of which sheet lacks its back, with preview. Specify `N_B > N_F` (surplus backs shown unpaired, never dropped). Restate AC-2 with an exact expected sequence. Headless mode never guesses and exits with the mismatch code. |
| CR-05 | High | Plausibility §FR-3 | `N_F = N_B` does not prove correctness. A double-feed in both passes, or one double-feed plus one stray page, yields equal counts and a wrongly interleaved PDF. | State this limitation. Add cheap heuristics as Should: page-length outliers and blank-pattern consistency. Keep the preview as the default gate before upload. |
| CR-07 | Medium | Duplex §5 | Whether backs need reversal and 180° rotation depends on the ADF paper path and on how the user flips the stack. "Insert face up" and "reverse = on" are device assumptions; the simple U-turn-ADF case does support reverse = on. | Phase 0 must record the ET-3750 behaviour and ship it as a profile preset. Add a two-sheet calibration run as Should. Use a per-page `/Rotate` entry in the PDF instead of re-encoding pixels. |
| CR-08 | Medium | Duplex / FR-7 | `--send` is blocked by any detected blank page. Odd-page documents always have a blank last back, so `--send` is nearly useless for duplex. `--send` (Could) also depends on blank detection (Should). | Add a per-profile policy for a trailing blank back (keep / drop / ask). Define the interplay of blank removal with sheet labels. |
| CR-09 | Medium | AC table | AC and MoSCoW are inconsistent: AC-4 tests a Should, AC-11 a Could, AC-14 an optional extension. No AC covers: reverse off, rotation, `N_B = 0`, `N_B > N_F`, jam in pass 1, task `FAILURE` or duplicate, custom CA, crash cleanup, concurrent sessions, large jobs. AC-9 "without critical findings" is vague. | Make every v1.0 AC map to a Must, or promote the feature. Add the missing ACs. Define AC-9 as "`cargo deny check` passes with the committed policy". |

### 2.2 Correctness: external facts

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-06 | High | eSCL | Flow is right **[H]**: `POST /eSCL/ScanJobs` returns `201` with `Location`; repeated `GET {job}/NextDocument`; `GET /eSCL/ScannerStatus` gives `pwg:State`, `scan:AdfState` and per-job `pwg:JobState`. But `404` on NextDocument is only the conventional end-of-job signal **[M]**. Some devices return `410`; `503` means "not ready, retry"; a jam can also end the job with 404/410. Counting on 404 alone can turn a jam into a "clean" short pass. | End-of-pass rule: after 404/410, read ScannerStatus. Clean only if JobState is `Completed` and AdfState is `ScannerAdfEmpty`. `Aborted`/`Canceled` or `ScannerAdfJam`/`Mispick`/`HatchOpen` is an error with pages kept. Handle `409`/`503` at job creation (ADF empty at start, busy). Cancel with `DELETE {job}`. Record real ET-3750 traces in Phase 0 as fixtures. |
| CR-10 | Medium | eSCL | "eSCL (Wi-Fi/LAN/USB)": eSCL over USB is IPP-over-USB and needs a bridge that macOS does not expose to third-party apps **[M-H]**. | Scope v1.0 to network eSCL. USB only via a later ImageCaptureCore backend. |
| CR-11 | Medium | eSCL parameters | Unvalidated assumptions: (a) B/W (`BlackAndWhite1`) is often not offered **[M]**; (b) "Paper size Auto" has no reliable eSCL equivalent on ADFs; regions are explicit, in 1/300 inch **[M-H]**; (c) ADF maximum resolution may be below 600 dpi; (d) output is usually `image/jpeg` or `application/pdf`, PNG is rare **[M]**. | Drive the UI from `ScannerCapabilities`. Implement B/W as client-side thresholding of greyscale. Replace "Auto" with "ADF maximum" in v1.0. Request JPEG. |
| CR-12 | Medium | eSCL discovery and transport | Not specified: service types `_uscan._tcp` and `_uscans._tcp`, the TXT `rs` root path **[H]**, and that scan data travels as plain HTTP or TLS with a self-signed device certificate. Document content on the LAN is therefore outside the "HTTPS by default" rule. | State this in the threat model. Pin the scanner by its mDNS UUID in the profile. If `_uscans` is used, trust the certificate on first use. Require the job `Location` to be same-origin as the scanner. |
| CR-13 | Medium | Paperless API | Correct **[H]**: `POST /api/documents/post_document/` multipart with `document`, `title`, `created`, `correspondent`, `document_type`, `storage_path`, `tags` (repeated), `archive_serial_number`, `custom_fields`; header `Authorization: Token <t>`; the response is the task UUID. Correct **[M-H]**: `GET /api/tasks/?task_id=<uuid>` returns a list with `status` and the created document ID. Missing: API version pinning (unversioned requests get v1 per the docs), minimum server version, duplicate handling (a duplicate surfaces as task `FAILURE`), pagination of taxonomy lists, 403 on missing permissions, 413 from reverse proxies, poll timeout and backoff. I could not confirm the current task schema of the newest releases **[L]**. | Send `Accept: application/json; version=N` and pin N. Define a minimum Paperless-ngx version. Map duplicate, 403 and 413 to distinct errors. Bound polling and add `--no-wait`. Run a contract test against the official Docker image in CI. |
| CR-14 | High | macOS Keychain | An unsigned or ad-hoc-signed CLI can use the login keychain without entitlements **[H]**. The item ACL is bound to the code identity, so every rebuild or upgrade re-prompts, and the CLI and GUI are different identities unless both carry the same Developer ID **[M-H]**. The data-protection keychain needs entitlements that a bare CLI cannot carry **[H]**. A locked keychain (SSH, headless) fails. | Decide on Developer ID signing now (see CR-03). Use the file-based login keychain with one service name. Define an exit code for "keychain locked or denied". Add `SecretStore` implementations: keychain (macOS) and in-memory (tests, Linux CI). |
| CR-15 | High | macOS Local Network | On macOS 15 and later, Local Network privacy applies to LAN access (mDNS, scanner, a LAN Paperless). For a CLI the permission is attributed to the responsible process: Terminal, Raycast or Tinycast **[M-H]**. A detached worker or the GUI is its own subject and needs its own prompt; unsigned binaries have had flaky persistence **[M]**. A denial looks like a timeout or "no route to host". | Phase 0 must test from Terminal, Raycast, Tinycast and the GUI. Add `NSLocalNetworkUsageDescription` (and `NSBonjourServices`) to the bundle. Detect the pattern and print a specific hint. Add a `wendeblatt doctor` command. |
| CR-16 | High | macOS URL scheme and notifications | `wendeblatt://` needs an `.app` bundle with `CFBundleURLTypes` **[H]**. With pure-Rust egui/iced (winit), receiving open-URL events is not supported out of the box and needs an Objective-C delegate shim **[M-H]**. "A macOS notification in launcher mode" likewise needs a bundled, signed app; a bare CLI can only use `osascript` **[H]**. | Include both points in the GUI-toolkit ADR. Demote the URL scheme to Should; `open -b <bundle-id> --args …` covers hand-over. In launcher mode rely on the script's own output until a bundle exists. |
| CR-17 | Medium | Tinycast | All Tinycast runtime claims in ADR-0003 are unverifiable from the docs. Third-party pages confirm only JavaScriptCore + SwiftUI, Raycast-extension compatibility and the macOS 26 requirement **[L-M]**; I could not reach the repository itself. It is a young single-maintainer project. | Record the Tinycast version and date tested in ADR-0003. Make Tinycast "supported best-effort via Script Commands" and keep Raycast as the reference launcher. AC-14 covers Script Commands only. |

### 2.3 Architecture gaps and contradictions

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-01 | Critical | Session ownership | Nothing defines who owns session state between `scan start` and `scan pass2` when no GUI runs. §6 gives the socket to the GUI; ADR-0003 calls the CLI the "primary bridge"; Phase 1 promises session IDs without a GUI. Whether `scan start` blocks is also undefined, as is what happens to a running ADF pass if the launcher kills the script. | No permanent daemon. An on-disk session store (manifest + page files, atomic writes) is the single source of truth for CLI and GUI. A pass runs in a transient worker holding an advisory lock; `scan start` blocks by default and `--detach` returns the session ID at once. Add `scan wait`. Clean up stale locks. |
| CR-02 | Critical | Retention | Contradictions: (a) "delete after upload or app exit" and AC-6 versus AC-3, AC-7 and AC-11, which keep sessions; (b) "no persistent local database" versus upload history, taxonomy cache and retry queue; (c) deletion after upload, but before or after task `SUCCESS`? | Define a session lifecycle (open → merged → uploaded → confirmed → purged). Purge only after task `SUCCESS` or an explicit discard. Give unfinished sessions a TTL (e.g. 24 h) and add `session list/purge`. Reword the non-goal to "no document archive". Move history and the retry queue out of v1.0. |
| CR-18 | High | Launcher ergonomics | Script Commands cannot carry a session ID from one invocation to the next without the user typing it. `scan pass2 --session <ID>` as the only form makes AC-10 clumsy. | `--session` is optional and defaults to the single open session; fail with a distinct code if there is none or more than one. Allow one active session per scanner. |
| CR-19 | High | IPC socket | The socket is a Must but has no defined protocol, server, command set, versioning or behaviour when the GUI is not running. With an on-disk session store it is only needed for the optional extension. | Remove the socket from v1.0. If kept: check the peer UID, create it inside the `0700` directory, respect the 104-byte path limit, version the protocol, and expose no token, file-path or server-URL parameters. |
| CR-20 | Medium | Temp location | "Outside iCloud/Time Machine" has no concrete path. `$TMPDIR` is per-user and not backed up, but the OS purges it **[M-H]**. "Reliable deletion" cannot mean secure erase on APFS/SSD. | Use `~/Library/Caches/<bundle-id>/sessions/<id>/` with the backup-exclusion attribute, `0700`/`0600`. Say "unlink; confidentiality at rest relies on FileVault". |
| CR-21 | Medium | Concurrency | GUI and CLI can act on the same session, profile file or scanner at once. Scanner-busy from another client is not covered. | Lock per session and per scanner. Write config atomically. Map `503` busy to a clear error. |
| CR-22 | Medium | Development and CI platform | Keychain, GUI, bundle, signing and Local Network code can only be built and tested on macOS. Development is planned with an AI agent, and this workspace is Linux. | Keep `core`, `scanner` and `paperless` free of macOS dependencies and green on Linux CI. Isolate macOS code behind traits. Add a macOS CI runner and a manual hardware test checklist. |
| CR-23 | Low | CLI surface | Commands implied by the requirements but not specified: server add/test/remove (token entry), session list/purge, export, doctor, config path. | Specify the full command tree. Tokens are read only from a no-echo TTY prompt or stdin. |

### 2.4 Security

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-03 | High | Signing and distribution | There is no decision on Developer ID, notarization or the distribution channel, although ADR-0001 rejects Scan Station partly for being un-notarized. Homebrew announced removal of casks that fail Gatekeeper by September 2026 and dropped `--no-quarantine` **[M-H]**; I did not confirm the current enforcement state. | Decide now. Recommended: Developer ID + hardened runtime + notarization, no App Sandbox, universal binary, own Homebrew tap (formula for the CLI, cask for the app). Define a minimum macOS version. |
| CR-24 | Medium | Threat model | There is no explicit threat model. Uncovered: a rogue or spoofed scanner on the LAN, another local app or a web page invoking the URL scheme, a compromised dependency, a stolen backup. Same-user malware should be stated as out of scope: it can simply run the CLI once the keychain prompt was "Always Allow"ed. | Add a threat model to `SECURITY.md` (assets, adversaries, trust boundaries, non-goals). |
| CR-25 | Medium | URL scheme | Any local app can open `wendeblatt://` without a prompt, and browsers after one **[H]**. The spec allows "profile names", which is free text. Starting a scan from a URL is a physical side effect. | URLs carry only navigation and a profile slug (`[a-z0-9-]{1,64}`). Nothing starts without a click in the GUI. Reject unknown keys. Fuzz the parser. |
| CR-26 | Medium | TLS / custom CA / http | Unspecified: the TLS stack, the scope of a custom CA, redirect policy, and where the http opt-in lives. | Use rustls with the platform verifier, so a CA trusted in the macOS keychain works without a PEM. An optional PEM is an additional root for that one server only. Never offer "accept invalid certificates". Follow no cross-origin or https→http redirects. Store the http opt-in per server in config, never as a CLI flag or URL parameter. |
| CR-27 | Medium | Untrusted input | Scanner XML and images are untrusted. Limits are not specified. | Use an XML parser without DTD/entity expansion. Cap response sizes, image dimensions and page count. Fuzz the eSCL parser. |
| CR-28 | Medium | Token and log hygiene | Rules are stated but not enforced by design. Sensitive metadata (titles, correspondents) in history, logs and `--json` is not addressed. | Wrap the token in a secret type that redacts on debug and zeroizes on drop. Keep HTTP debug logging off. Add a CI test that greps logs, JSON output and the session directory for a canary token (automates AC-5). Do not log document titles by default. |
| CR-29 | Medium | Supply chain | "Reproducible builds" is not realistically verifiable for signed, notarized macOS artifacts. Missing: licence and source policy, pinned GitHub Actions, release provenance, MSRV, update policy. | Reword to "verifiable builds: locked dependencies, published checksums, build provenance attestation". Use `cargo deny` for advisories, licences and sources. Pin Actions by SHA. Enable Dependabot or Renovate. |
| CR-30 | Low | Launcher scripts | A "configurable binary path" in scripts is a path-hijack vector, and Homebrew paths differ (`/opt/homebrew/bin`, `/usr/local/bin`). | Scripts probe a fixed list of absolute paths, with no `PATH` lookup and no `eval`. |
| CR-31 | Low | Consume-folder fallback | Writing directly into a watched or SMB-mounted folder can cause partial-file ingestion. | Write to a temporary name in the same directory and rename atomically. Could for v1.0. |

### 2.5 Scope, sequencing and testability

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-32 | High | Scope | v1.0 Musts are too many for a first release: multi-server, URL scheme, socket, optional extension, Tinycast parity, page move/reorder, taxonomy. | v1.0 Must: eSCL ADF simplex and duplex, mismatch handling, preview with rotate/delete, one or more servers via config, upload with task polling, Keychain, CLI with JSON and exit codes, Script Commands, local PDF export (promote: AC-7 needs it). Defer: socket, extension, URL scheme (Should), history, retry queue, split, flatbed, consume-folder, profile import/export. |
| CR-33 | High | Sequencing | Phase 1 bundles five large deliverables. Script Commands are thin CLI wrappers but come last, and the GUI comes before any launcher feedback. | Proposed order: P0 spike (scanner traces, signing, Local Network, GUI toolkit, PDF library) → v0.1 core + mock + CLI to a local PDF → v0.2 real eSCL + Paperless + Keychain + Script Commands; this is the "first running software" review → v0.3 GUI → v1.0 hardening, signing, release. |
| CR-34 | High | GUI decision | egui/iced versus SwiftUI is left open in ADR-0002 and §7. It determines the FFI surface, URL events, notifications, drag and drop, accessibility, the build chain and CI. | Decide in Phase 0 with a written ADR and a one-day spike per candidate: open-URL event, VoiceOver, drag-reorder of 100 thumbnails, bundle and notarize. See decision 3. |
| CR-35 | Medium | Testability | A `mock` trait implementation does not exercise the eSCL HTTP/XML client. No mock Paperless is specified in the spec, only mentioned in ADR-0002. | Build the mock scanner as a real in-process HTTP eSCL server with scripted faults (jam at page k, 503, 404 versus 410, slow pages, malformed XML, missing pages). Same for Paperless (401, 403, 413, task FAILURE, duplicate, slow task). Add property tests for interleaving. |

### 2.6 Missing requirements

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-36 | High | PDF generation | No library is chosen, and this is the main Rust-side risk. "Clean page size (A4)" conflicts with Letter/Auto. Re-encoding JPEGs loses quality and costs memory. | Embed scanner JPEGs unmodified, rotate with `/Rotate`, set the page size from pixels and dpi. Write 1-bit pages losslessly. Use a small low-level writer (candidates: `pdf-writer`, `lopdf`) and decide by ADR after a spike. Validate the output with an independent reader in CI. |
| CR-37 | Medium | Memory and size | A4 at 600 dpi colour is about 104 MB decoded per page. A 50-sheet duplex job can produce a PDF of several hundred MB. Thumbnails and blank detection need decoding. | Never hold more than one decoded page. Decode at reduced scale for thumbnails. Stream PDF writing and the multipart upload from disk. Set a budget (e.g. under 300 MB RSS for 100 pages) and a test. Warn on large uploads. |
| CR-38 | Medium | CLI contract | "Defined exit codes" and `--json` have no table, no schema and no versioning. | Add an exit-code table to the spec (ok, usage, scanner unreachable, ADF empty at start, jam, mismatch, anomalies blocking `--send`, Paperless network/TLS, auth, task failure or duplicate, cancelled, keychain, session not found or ambiguous). Put `schema_version` in every JSON object. JSON on stdout, logs on stderr. Use SemVer for the CLI. |
| CR-39 | Medium | Config and logging | No config format or location, schema version, or log location and rotation. | TOML in `~/Library/Application Support/Wendeblatt/config.toml` with `schema_version`. Stable profile slugs separate from display names. Logs in `~/Library/Logs/Wendeblatt/` with rotation; `-v` to stderr. |
| CR-40 | Medium | i18n and accessibility | The UI language is undefined (the documentation is English, the name and likely users are German). There are no accessibility requirements. Marking blank pages only in yellow is colour-only signalling. | v1.0 UI in English with externalised strings; German as Should. Require full keyboard operation, VoiceOver labels on thumbnails and controls, and a non-colour indicator. |
| CR-41 | Low | Platform | "Apple Silicon & Intel" with no minimum macOS version; Tinycast needs macOS 26. | State a minimum (e.g. macOS 14) and ship a universal binary. |
| CR-42 | Low | FR-1 re-scan | "Manual re-scan of individual missing pages" has no insertion semantics. | Define "insert the scanned page(s) at position k", or defer. |

### 2.7 ADR quality

| ID | Sev. | Area | Finding | Recommendation |
|---|---|---|---|---|
| CR-43 | Medium | ADR status | All three ADRs are "Accepted" on the day they were written, before this review and before owner sign-off. | Set them to "Proposed" until the owner's first review. |
| CR-44 | Medium | ADR-0001 | Market-survey claims (star counts, feature gaps) are undated and unverified here **[L]**. The option "contribute upstream to papercrab or NAPS2" is not weighed. Paperless's built-in double-sided collation is dismissed without noting that it does solve the collation itself. | Add a survey date and links, and an explicit "contribute upstream" alternative with the reason for rejection. |
| CR-45 | Medium | ADR-0002 | It decides Rust but embeds an undecided GUI choice. It lists signing as a mere "risk" although Musts depend on it. | Split the GUI choice into its own ADR and reference the signing ADR. |
| CR-46 | Medium | ADR-0003 | It says "CLI or HTTP over Unix socket" without stating which is normative or who serves the socket. The "idempotent commands" claim is wrong for `scan start`. Tinycast facts carry no version. | Make the CLI normative, mark the socket as deferred, fix the idempotency wording, and add the tested versions. |

## 3. Decisions needed from the project owner

1. **Apple Developer Program (about 99 USD per year) for Developer ID and notarization?** Recommended: yes. Without it there are keychain re-prompts on each update, Gatekeeper friction and no Homebrew cask.
2. **Session model?** Recommended: on-disk session store, a transient lock-holding worker per pass, no permanent daemon, and no Unix socket in v1.0.
3. **GUI toolkit?** Recommended: decide by a Phase 0 spike. My default is egui/eframe plus a small Objective-C shim, for a single toolchain. Switch to a SwiftUI shell if the spike fails on URL events, VoiceOver or drag and drop. Either way the GUI comes after the CLI slice.
4. **What counts as "first running software" for your second review?** Recommended: v0.2, meaning the CLI with a real ET-3750, local PDF, Paperless upload and Raycast Script Commands, with no GUI yet.
5. **Retention of unfinished sessions?** Recommended: keep until task `SUCCESS` or explicit discard, with a 24 h TTL on abandoned sessions and automatic purge.
6. **Mismatch default (`N_F ≠ N_B`)?** Recommended: assume the last sheet(s) of the stack lack a back, always let the user override in the preview, and never auto-resolve headless.
7. **Trailing blank back on odd-page documents?** Recommended: per-profile, default "mark and ask" in the GUI, with opt-in "drop trailing blank back" to make `--send` usable.
8. **Tinycast support level?** Recommended: best-effort via Script Commands only. Raycast is the reference; no extension in v1.0.
9. **URL scheme and socket in v1.0?** Recommended: URL scheme as Should (navigation only), socket deferred.
10. **Minimum versions?** Recommended: macOS 14 or later (universal binary) and a pinned minimum Paperless-ngx 2.x with an explicit API version header.
11. **UI language?** Recommended: English in v1.0 with externalised strings, German next.
12. **Is plaintext eSCL on the LAN acceptable?** Recommended: yes, documented in the threat model; prefer `_uscans` when the device offers it.

## 4. Proposed new ADRs

| No. | Title | Must decide |
|---|---|---|
| 0004 | Session and process model | On-disk session store, worker lifetime, locking, lifecycle and retention, default-session rule |
| 0005 | GUI toolkit | egui/iced versus SwiftUI + UniFFI, with spike criteria (URL events, accessibility, drag and drop, notifications, bundling) |
| 0006 | Code signing, notarization and distribution | Developer ID, hardened runtime, no sandbox, Homebrew tap, universal binary, minimum macOS |
| 0007 | PDF assembly and image pipeline | JPEG passthrough, `/Rotate`, 1-bit handling, library choice, memory budget |
| 0008 | Scanner protocol scope and eSCL end-of-pass semantics | Network eSCL only, capability-driven UI, completion and jam rules, scanner pinning and transport |
| 0009 | CLI contract | Command tree, exit-code table, JSON schema versioning, stdout/stderr rules, SemVer |
| 0010 | Secret storage and TLS trust | Login keychain item layout and ACL, `SecretStore` trait, rustls with platform verifier, custom CA scope, http opt-in, redirects |
| 0011 | Configuration, local state and logging | TOML location and schema, what may persist (cache, history), log location and redaction |
| 0012 | IPC and URL scheme (deferred features) | Socket protocol and peer check if and when introduced; URL grammar and allowlist |
| 0013 | Test strategy | HTTP-level mock eSCL and mock Paperless, real-Paperless contract test, Linux and macOS CI split, hardware checklist |
| 0014 | Threat model (or a section of `SECURITY.md`) | Assets, adversaries, non-goals |

Sources (web checks):
- [Tinycast on Open Source Alternatives](https://www.opensourcealternatives.to/item/tinycast)
- [Tinycast review, pyshine](https://pyshine.com/Tinycast-Native-MacOS-Launcher-Runs-Raycast-Extensions-Free/)
- [Paperless-ngx REST API docs](https://docs.paperless-ngx.com/api)
- [Paperless-ngx REST API docs (beta mirror)](https://paperless-ngx.readthedocs.io/en/beta/api.html)
- [Homebrew 5.0.0 summary, Workbrew](https://workbrew.com/blog/homebrew-5-0-0)
- [TomatoBar issue on cask disablement 2026-09-01](https://github.com/ivoronin/TomatoBar/issues/102)
- [Homebrew Acceptable Casks](https://docs.brew.sh/Acceptable-Casks)
