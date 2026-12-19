# Wendeblatt – Technical and Functional Specification

**Version:** 1.2 (v1.0 scope including launcher control)
**Status:** Draft (concept review pending)
**Platform:** macOS (Apple Silicon & Intel)
**License:** MIT (see [`LICENSE`](../LICENSE))
**Technology core:** Rust (core, scanner adapter, Paperless client, CLI)

> *Wendeblatt* (German: "turn-over sheet") is the project name. All project
> documentation is in English. Notation: $N_F$ = number of front-side pages
> (pass 1), $N_B$ = number of back-side pages (pass 2).

---

## 1. Product vision, goals and non-goals

### Problem
Single-sided ADF scanners (simplex feeder without hardware duplex, e.g. Epson
EcoTank ET-3750) currently require manual re-sorting in the Preview app when
scanning double-sided document stacks. Existing open-source Mac apps cover either
manual duplex sorting or the Paperless-ngx API properly – not both in one guided,
secure workflow with launcher integration.

### Goal
A small, local, security-focused open-source Mac app that feeds a document stack
through the top feeder (ADF) in **two guided passes** (front sides → flip → back
sides), interleaves the pages correctly, surfaces plausibility errors before
upload, and securely hands the finished PDF to **Paperless-ngx** via its API –
controllable both from a Mac UI and directly from **Raycast** and **Tinycast**.

### Explicit non-goals (v1.0)
* No OCR of its own (Paperless-ngx does this server-side).
* No document archive / no persistent local database.
* No cloud services, user accounts, telemetry or unverifiable auto-updater.
* No mobile platforms, no special hardware-duplex features.
* No automatic AI tagging in the client.

---

## 2. Assumptions and pre-clarification (Phase 0)

1. **Exact scanner model:** Verify whether the device is the **Epson EcoTank
   ET-3750** (or another model).
2. **Protocol test:** Check whether the device reliably supports **eSCL/AirScan**
   (Wi-Fi/LAN/USB) with ADF multi-page feeding and an "ADF empty" status. If
   *not*, **SANE** or **ImageCaptureCore** (→ SwiftUI shell) must be added as a
   backend adapter.
3. **Paperless-ngx deployment:** Does Paperless-ngx run on the local network or
   via VPN (WireGuard/Tailscale) with a valid HTTPS certificate or a private local
   root CA?
4. **Tinycast platform:** The current stable Homebrew version of Tinycast targets
   **macOS 26 (Apple Silicon)**. The integration is therefore designed
   launcher-agnostic via CLI, local Unix socket and the shared Raycast format.

---

## 3. Core workflow (user journey)

1. **Choose profile & connection:** The user opens the app (or triggers a profile
   from a launcher) and selects a scan profile (e.g. *"Invoice B/W 300 dpi"*).
2. **Pass 1 – front sides:** Insert the stack face up → **"Start scan (front
   sides)"**. Pages appear continuously as thumbnails.
3. **Guided intermediate step:** Show the detected front-side count ($N_F$) and a
   clear instruction to flip the stack (incl. an orientation hint). In launcher
   mode a macOS notification is shown.
4. **Pass 2 – back sides:** Insert the flipped stack → **"Scan back sides"**.
   Pages are counted live ($N_B$).
5. **Check & merge:** The app checks $N_F = N_B$, interleaves automatically and
   shows the final page order as a preview (incl. blank-page marking, rotate and
   delete).
6. **Upload to Paperless-ngx:** Optionally set title, correspondent, document
   type, tags and date → **"Send to Paperless"**. The app uploads the PDF, checks
   the server task status and then reliably deletes the temporary files.

---

## 4. Functional requirements (MoSCoW)

### FR-1: Scanner discovery & control
* **Must:** Automatic discovery of eSCL/AirScan scanners on the local network
  (mDNS/Bonjour) plus manual IP/URL entry as a fallback.
* **Must:** Control of the **ADF (top feeder)** with selectable parameters:
  resolution (150 / 200 / 300 / 600 dpi), colour mode (colour / greyscale / B/W),
  paper size (A4, Letter, Auto).
* **Must:** Detection of the feeder state ("ADF empty" ends a pass cleanly; paper
  jam / network loss produce an understandable error).
* **Should:** Clean cancellation of running scans and manual re-scan of
  individual missing pages.
* **Could:** Flatbed single scan (receipts, passports, stapled pages) and an
  optional SANE/ImageCaptureCore backend via the adapter interface.

### FR-2: Two-pass duplex & merge
* **Must:** Guided **"Manual duplex"** mode with automatic interleaving (details in
  section 5).
* **Must:** Per-profile options: **"Reverse back-side order"** (default: on) and
  **"Rotate back sides 180°"** (for flipping over the long vs. short edge).
* **Must:** Single-sided quick mode (simplex, 1 pass, no flipping).
* **Should:** Save as a single image-based PDF with clean page size (A4) and
  optional JPEG compression to limit file size.

### FR-3: Plausibility check & error recovery
* **Must:** Hard warning on mismatched page counts ($N_F \neq N_B$). The
  **"Send" button stays disabled until the user consciously confirms/corrects**.
* **Must:** On paper jam or cancellation during pass 2, the pages already scanned
  in pass 1 are kept; pass 2 can be repeated separately.
* **Should:** Optional **blank-page detection** (configurable threshold for
  ink/pixel coverage): only marks detected blank pages in yellow for quick
  deselection – **no blind automatic deletion** by default.
* **Could:** Split function ("Split into new document here") when several letters
  were fed in one stack.

### FR-4: Preview & post-processing
* **Must:** Thumbnail overview of the merged order with clear labels
  (`Sheet 1 – front`, `Sheet 1 – back`, etc.).
* **Must:** Rotate (90° L/R, 180°), delete or move individual pages (drag & drop
  or up/down action).
* **Should:** Enlarged single-page view (zoom / quick check).
* **Should:** Local export ("Save as PDF…") as an independent fallback without
  Paperless.

### FR-5: Paperless-ngx integration
* **Must:** Direct REST API connection to `POST /api/documents/post_document/`
  (multipart upload) with token authentication (`Authorization: Token ...`).
* **Must:** Support for multiple server connections (e.g. *Private*, *Test
  instance*).
* **Must:** Connection test button with meaningful error messages (DNS, TLS
  certificate, HTTP 401/403, timeout).
* **Should:** Fetch and cache **correspondents, document types and tags** from the
  Paperless API for pre-selection before upload (plus title & date).
* **Should:** Evaluate the task ID and poll for completion (`SUCCESS` /
  `FAILURE`), incl. an upload history (metadata only, no document content).
* **Should:** Fallback export to a local/mounted `consume` folder.
* **Could:** Local retry queue for failed uploads when VPN/Wi-Fi is unavailable
  (explicit opt-in only).

### FR-6: Scan profiles & configuration
* **Must:** Create, edit and select named scan profiles (resolution, colour, mode
  simplex/duplex, back-side reversal, 180° rotation, default tags).
* **Should:** Import/export of profile configurations (strictly **without** API
  tokens).

### FR-7: Launcher & quick control (Raycast & Tinycast)
* **Must:** Stable, scriptable **CLI (`wendeblatt`)** as the shared backend for
  Raycast, Tinycast and macOS Shortcuts:
  * start a scan by profile name (e.g. `wendeblatt scan start --profile invoice-duplex`),
  * continue a running two-pass workflow (`wendeblatt scan pass2 --session <ID>`),
  * status, cancel and profile listing commands (`profile list`, `scan status`,
    `scan cancel`),
  * optional **`--json` output** and **defined exit codes** (success, hardware
    error, page mismatch $N_F \neq N_B$, Paperless error, cancelled).
* **Must:** **macOS URL scheme (`wendeblatt://`)** to open the GUI in a specific
  state from Raycast/Tinycast.
* **Must:** **One shared launcher package (`integrations/raycast/`)** compatible
  with **Raycast and Tinycast**:
  * **Script Commands** with shebang, `@raycast.title` and **absolute/configurable
    binary paths** (prevents exit code 127 in Tinycast without *Load shell
    environment*).
  * **Optional Raycast extension** (compatible with Tinycast's
    JavaScriptCore/SwiftUI runtime) without `stdin` streaming in
    `child_process.spawn`, without SSE/streaming HTTP, without the Node modules
    `net`/`tls` and without `fetch` abort; cancellation always happens explicitly
    via `scan cancel` or the Unix socket.
* **Should:** **Hand-over between launcher and GUI:** by default the preview opens
  after pass 2 for a quick visual check.
* **Could:** **Direct upload flag (`--send`)** only for simplex profiles or
  error-free duplex runs ($N_F = N_B$ and no detected blank pages). On anomalies,
  headless mode aborts with its own exit code and refers to the GUI.

---

## 5. Exact specification of the two-pass duplex logic

The scanner delivers raw images (e.g. JPEG/PNG) in both passes. **The PDF is
generated exactly once at the end**, before export/upload.

Given:
* Pass 1 (front sides): $F = [F_1, F_2, \dots, F_{N_F}]$
* Pass 2 (back sides): $B = [B_1, B_2, \dots, B_{N_B}]$

For the normal case (**"Reverse back sides" = on**, equal page count
$n = N_F = N_B$) the target order is:

$$D = [F_1, B_n, F_2, B_{n-1}, \dots, F_n, B_1]$$

**Special cases (must be covered by unit tests):**
* *Option "Reverse back sides" = off:* $[F_1, B_1, F_2, B_2, \dots, F_n, B_n]$.
* *Option "Rotate back sides 180°" = on:* rotation is applied to all elements of
  $B$ only after assignment.
* *Unequal page count ($N_F \neq N_B$):* No silent truncation! The difference is
  marked in the preview (e.g. option *"Keep last page without back side"*).
* *Single sheet ($n = 1$):* $[F_1, B_1]$.
* *Empty pass 2 ($N_B = 0$):* Offer switching to simplex or repeating pass 2.

---

## 6. Non-functional requirements and security concept

* **Secret management:** Paperless API tokens are stored **exclusively in the
  macOS Keychain** – never in config files, CLI arguments, environment variables,
  URL schemes, launcher scripts or logs.
* **Transport encryption:** **HTTPS/TLS by default.** Unencrypted `http://` is
  blocked and requires an explicit, warning-laden opt-in per server. Support for a
  private local root CA (`.pem`) in the Rust backend.
* **Temporary data hygiene:** All intermediate images live in a session-specific,
  user-exclusive directory (permissions `0700`, files `0600`) outside
  iCloud/Time Machine sync paths. Reliable deletion after upload or app exit incl.
  crash cleanup on next start.
* **Strict URL scheme hardening (`wendeblatt://`):** No silent uploads, no
  arbitrary file paths, target server URLs or tokens – only allowlisted profile
  IDs/names and view navigation.
* **Protected session control (IPC):** Communication between `wendeblatt` /
  extension and the running GUI happens exclusively via a local Unix domain socket
  in a `0700` directory (socket `0600`) – **no open `localhost` HTTP port**.
* **Log & output hygiene:** Logs and `--json` output never contain tokens,
  authorization headers, document content or foreign file paths.
* **Supply-chain security:** `cargo audit` and `cargo deny` in CI, pinned
  `Cargo.lock`, reproducible builds; the optional JS/TS Raycast extension stays
  strictly separate from the Rust workspace.
* **Performance & reliability:** Pages are streamed directly to disk (only
  thumbnails in RAM). All scanner and network I/O runs asynchronously off the UI
  thread.
* **Open-source quality:** `README.md`, `SECURITY.md`, `CONTRIBUTING.md` and a
  complete **offline mock scanner** for tests and CI without hardware.

---

## 7. Proposed module architecture (Rust workspace)

* **`crates/wendeblatt-core`:** Pure logic without GUI (`duplex` interleaving,
  `pdf` assembly, `image_ops`, `storage` with `0700`/`0600` & crash cleanup, URL
  scheme allowlist parser).
* **`crates/wendeblatt-scanner`:** `ScannerBackend` trait, `escl` implementation
  (mDNS + HTTP/XML), `mock` scanner (optionally later a `sane` or
  `ImageCaptureCore` adapter).
* **`crates/wendeblatt-paperless`:** REST client (`post_document`, taxonomy
  fetch, task polling, custom-CA TLS) and `SecretStore` interface (macOS
  Keychain).
* **`apps/wendeblatt-cli`:** Stable v1.0 automation entry point (binary:
  `wendeblatt`, `--json`, exit codes, session IDs, Keychain access).
* **`apps/wendeblatt-gui`:** UI layer (pure Rust `egui`/`iced` *or* thin SwiftUI
  shell via `UniFFI`), registers `wendeblatt://` and the `0600` Unix socket.
* **`integrations/raycast/`:**
  * `scripts/`: Ready-made Script Commands (for direct import into Raycast &
    Tinycast).
  * `extension/` *(optional)*: Separate extension package for Raycast & Tinycast.

---

## 8. Acceptance criteria (Definition of Done for v1.0)

| ID | Test case | Expected result |
| :--- | :--- | :--- |
| **AC-1** | 5-sheet test stack (fronts 1,3,5,7,9; backs reversed 10,8,6,4,2) | PDF has exactly 10 pages in order `1..10` |
| **AC-2** | 5 front sides but only 4 back sides | Warning appears, sending blocked; after explicit confirmation a correctly marked 9-page PDF is produced |
| **AC-3** | Cancellation/paper jam during pass 2 | All 5 front sides are kept; pass 2 can be repeated without loss |
| **AC-4** | Blank page in the stack | Blank page is marked, not deleted unasked; removable with one click |
| **AC-5** | Secret audit after configuration & upload | No Paperless tokens in plain text in config, temp folders, process list or logs |
| **AC-6** | Temp directory audit | No scan images remain in the temp directory after upload/app exit |
| **AC-7** | Connection loss / wrong token | Clear error message without crash; local PDF kept for retry/export |
| **AC-8** | Unencrypted `http://` without opt-in | Connection rejected with a security warning |
| **AC-9** | CI run without scanner hardware | All unit/integration tests green; `cargo audit`/`cargo deny` without critical findings |
| **AC-10** | Two-pass scan from Raycast/Tinycast → flip → pass 2 via launcher | Session continues cleanly; correct PDF order as in `AC-1` |
| **AC-11** | Headless call with `--send --json` when $N_F \neq N_B$ | Upload blocked, defined exit code + JSON, session kept for GUI correction |
| **AC-12** | Manipulated `wendeblatt://` call | Parameters rejected; no silent upload, no data leak |
| **AC-13** | Launcher control without token in scripts/env | Scan & upload use only the macOS Keychain token |
| **AC-14** | Dual launcher check (Raycast & Tinycast) | Script Commands (and optional extension) run unchanged in Raycast and Tinycast without requiring Node in Tinycast |

---

## 9. Implementation roadmap

1. **Phase 0 – hardware & stack spike:** Verify Epson model & eSCL/AirScan ADF
   behaviour, final UI choice (pure Rust vs. SwiftUI shell) and crate audit.
2. **Phase 1 (`v0.1`) – workspace & stable CLI:** `wendeblatt-core`,
   `wendeblatt-scanner` (eSCL + mock), `wendeblatt-paperless` (Keychain + TLS) and
   `wendeblatt-cli` (`wendeblatt`) with `--json`, exit codes and session IDs
   (`AC-1` to `AC-3`, `AC-5`, `AC-6`).
3. **Phase 2 (`v0.2`) – Mac GUI & IPC:** Guided two-pass dialog, thumbnail
   preview, profiles, taxonomy selection, `wendeblatt://` URL scheme and `0600`
   Unix socket.
4. **Phase 3 (`v1.0`) – launchers, hardening & release:** `integrations/raycast/`
   (Script Commands + optional extension), tests for `AC-10` to `AC-14`,
   `SECURITY.md`, GitHub Actions and release builds.
