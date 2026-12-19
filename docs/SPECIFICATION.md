# Wendeblatt – Technical and Functional Specification

**Version:** 1.3 (v1.0 scope, revised after the concept review)
**Status:** Accepted (gate G1, 2026-12-19)
**Platform:** macOS 14 or later, universal binary (Apple Silicon and Intel)
**License:** MIT (see [`LICENSE`](../LICENSE))
**Technology core:** Rust (core, scanner client, Paperless client, CLI)

> *Wendeblatt* (German: "turn-over sheet") is the project name. All project
> documentation is in English.
>
> **Notation:** $N_F$ = number of front-side pages (pass 1), $N_B$ = number of
> back-side pages (pass 2). A *sheet* is one physical sheet of paper, numbered
> $1 \dots$ in the order it is fed in pass 1. $F_i$ is the scan of the front of
> sheet $i$. $B_j$ is the $j$-th page that arrives in pass 2; which sheet it
> belongs to is defined in section 5.
>
> **Related documents:** [`PLAN.md`](../PLAN.md) (phases and gates),
> [`docs/adr/`](adr/README.md) (decisions),
> [concept review](reviews/2026-12-19-concept-review.md) (findings `CR-xx`).
> Normative words: *must*, *should*, *could* follow the MoSCoW levels of section 4.

---

## 1. Product vision, goals and non-goals

### Problem
Single-sided ADF scanners (simplex feeder without hardware duplex, e.g. Epson
EcoTank ET-3750) require manual re-sorting when scanning double-sided document
stacks. Existing open-source Mac tools cover either manual duplex sorting or the
Paperless-ngx API, not both in one guided, secure workflow with launcher
integration (see [ADR 0001](adr/0001-build-instead-of-existing-tools.md)).

### Goal
A small, local, security-focused open-source Mac tool that feeds a document stack
through the ADF in **two guided passes** (front sides, flip, back sides),
interleaves the pages correctly, surfaces plausibility problems before upload,
and hands the finished PDF to **Paperless-ngx** via its API. It is controlled
from a CLI (the stable automation interface), from Raycast Script Commands and,
from v0.3, from a Mac GUI.

### Non-goals (v1.0)
* No OCR of its own (Paperless-ngx does this server-side).
* **No document archive.** Wendeblatt keeps scanned pages only as transient
  working data in a session (section 6) until they are uploaded and confirmed, or
  discarded, or expired. Upload history and a retry queue are not part of v1.0.
* No cloud services, user accounts, telemetry or auto-updater.
* No mobile platforms, no special hardware-duplex features, no USB scanner access.
* No automatic AI tagging in the client.
* No permanent background daemon (ADR 0004).

---

## 2. Assumptions, platform and Phase 0 items

1. **Platform:** macOS 14 or later, one universal (arm64 + x86_64) binary
   (CR-41). Tinycast itself needs macOS 26; that restricts only Tinycast use
   (section 4, FR-7), not Wendeblatt.
2. **Development platform:** development and CI start on Linux. `wendeblatt-core`,
   `-scanner` and `-paperless` must build and test on Linux without macOS
   dependencies; macOS-only code (Keychain, GUI, bundle) sits behind traits and is
   tested on a macOS CI runner and with a manual hardware checklist (CR-22,
   ADR 0013). On Linux, the XDG equivalents of the paths in section 10.5 apply.
3. **Scanner:** network eSCL/AirScan only (CR-10). USB and other backends
   (ImageCaptureCore, SANE) are out of scope for v1.0 and would be added behind
   the `ScannerBackend` trait.
4. **Network context (decision 12):** the scanner and Paperless-ngx are reached
   on the local network and via Tailscale. Consequences are in section 10.3.
5. **Paperless-ngx:** minimum version **2.x**; the REST API version is pinned
   with the header `Accept: application/json; version=5`. The value 5 and the
   lowest 2.x release that supports it are **to be verified in the Phase 0
   contract test** against the official Docker image (CR-13).
6. **Phase 0 items still to be verified** are collected in section 16.

---

## 3. Core workflow (user journey)

1. **Choose profile and scanner:** the user selects a scan profile (e.g.
   *"Invoice 300 dpi greyscale, duplex"*) in the GUI or names it on the CLI or in a
   launcher command.
2. **Pass 1, front sides:** stack face up in the ADF (device-dependent, see
   section 5) → start. Pages are written to the session store as they arrive.
3. **Flip step:** the tool reports $N_F$ and shows or prints flip instructions.
   The session stays on disk; nothing needs to keep running.
4. **Pass 2, back sides:** flipped stack → start pass 2. Pages are counted live
   ($N_B$). The session is found automatically if it is the only active one.
5. **Check and merge:** $N_F$ and $N_B$ are compared. If equal, the pages are
   interleaved. If not, the user must resolve the alignment (section 5.3); a
   headless run never guesses. The GUI shows the resulting page order as a
   preview (labels, blank-page marks, rotate, delete).
6. **Export or upload:** a local PDF can always be written. For upload the user
   may set title, correspondent, document type, tags and date. The PDF is sent to
   Paperless-ngx; the session is purged once the server task reports `SUCCESS`.

---

## 4. Functional requirements (MoSCoW)

Scope decisions follow CR-32. Items marked **Deferred** are not part of v1.0 and
tracked in section 4.8.

### FR-1: Scanner discovery and control
* **Must:** discovery of eSCL scanners on the local network via mDNS/Bonjour
  (`_uscan._tcp`, `_uscans._tcp`). **Manual scanner URL entry is first-class**,
  not a fallback: mDNS does not cross Tailscale (section 10.3). Manual URLs may
  be IP addresses, hostnames, MagicDNS names (`*.ts.net`) or tailnet `100.x`
  addresses.
* **Must:** ADF (top feeder) control, with all parameters **driven by
  `ScannerCapabilities`** (section 7.3): resolution from the advertised list,
  colour mode (colour, greyscale, B/W), paper size "ADF maximum" or an explicit
  size the device accepts.
* **Must:** B/W is produced client-side by thresholding a greyscale scan; it does
  not depend on the device offering a 1-bit mode.
* **Must:** end-of-pass and fault detection per section 7.2 ("ADF empty" ends a
  pass cleanly; jam, mispick, open hatch, aborted job and network loss are
  errors that keep the pages already received).
* **Must:** cancellation of a running pass (`scan cancel`, SIGINT/SIGTERM).
* **Deferred:** flatbed scanning, re-scan of single pages (CR-42; insertion
  semantics undefined, see 5.6), USB, SANE/ImageCaptureCore backends.

### FR-2: Two-pass duplex and merge
* **Must:** guided manual duplex with automatic interleaving (section 5).
* **Must:** per-profile options `reverse_back_order` (default: on) and
  `rotate_back_180` (default: off).
* **Must:** simplex quick mode (one pass, no flip).
* **Must:** one image-based PDF per session (section 11): scanner JPEGs embedded
  unmodified, page size derived from pixel size and dpi, per-page `/Rotate`.

### FR-3: Plausibility check and error recovery
* **Must:** mismatch handling for $N_F \neq N_B$ with defined default alignment
  and explicit user override (section 5.3). Upload and `export` stay blocked until
  the alignment is confirmed.
* **Must:** after a jam or cancellation, completed passes are kept. A pass that
  was interrupted is repeated from scratch (its partial pages are replaced);
  resuming or appending to a partial pass is Deferred (5.6).
* **Must:** blank-page detection with a per-profile threshold that **marks**
  pages only. Marks use a non-colour indicator (CR-40). No page is removed
  automatically except by the explicit trailing-blank-back policy (5.4).
* **Must:** a per-profile `trailing_blank_back` policy: `ask` (default), `keep`,
  `drop` (CR-08).
* **Should:** cheap heuristics for double-feeds: page-length outliers and
  blank-pattern consistency across both passes (CR-05).
* **Limitation (documented, not solvable by counting):** $N_F = N_B$ does not
  prove correct pairing. A double-feed in both passes, or one double-feed plus
  one stray page, yields equal counts and a wrongly interleaved PDF. The preview
  is therefore the default gate before upload in the GUI.
* **Deferred:** "split into new document here".

### FR-4: Preview and post-processing (GUI, v0.3)
* **Must:** thumbnail overview of the merged order, labelled by sheet and side
  (`Sheet 3 – back`). Labels are bound to sheet and side, not to the PDF page
  index, so blank removal does not renumber them.
* **Must:** rotate (90° left/right, 180°) and delete individual pages.
* **Must:** **local PDF export** ("Save as PDF…" and `wendeblatt export`),
  independent of Paperless (needed for AC-7).
* **Should:** reorder pages (drag and drop or up/down action); enlarged
  single-page view.

### FR-5: Paperless-ngx integration
* **Must:** upload via `POST /api/documents/post_document/` (multipart) with
  `Authorization: Token <token>` (section 8).
* **Must:** one or more server connections, defined in the config file; the token
  of each is in the Keychain.
* **Must:** connection test (`server test`) with distinct messages for DNS,
  connect/timeout, TLS, HTTP 401, 403.
* **Must:** task polling until `SUCCESS` or `FAILURE`, bounded and with backoff;
  `--no-wait` to skip it. Duplicate, 403 and 413 map to distinct errors.
* **Should:** fetch (paginated) and cache correspondents, document types and tags
  for pre-selection. The CLI accepts numeric IDs (Must) and names (Should,
  resolved through the taxonomy fetch).
* **Deferred:** upload history, local retry queue, consume-folder export (when
  implemented: temporary name in the same directory, then atomic rename, CR-31).

### FR-6: Scan profiles and configuration
* **Must:** named profiles in `config.toml` with a stable slug
  (`[a-z0-9-]{1,64}`) separate from the display name: resolution, colour mode,
  simplex/duplex, reverse, rotate 180°, blank threshold, trailing-blank policy,
  scanner reference, default tags.
* **Should:** ship a profile preset for the Epson ET-3750 once Phase 0 has
  recorded its paper path and back-side behaviour (CR-07), and a two-sheet
  calibration run.
* **Deferred:** profile import/export.

### FR-7: Launchers and quick control
* **Must:** the **CLI (`wendeblatt`) is the normative automation interface**
  (section 9). It is the single backend for Raycast, Tinycast and macOS
  Shortcuts.
* **Must:** one launcher package `integrations/raycast/scripts/` with **Script
  Commands**. Raycast is the reference launcher. Scripts locate the binary by
  probing a fixed list of absolute paths (`/opt/homebrew/bin/wendeblatt`,
  `/usr/local/bin/wendeblatt`; plus the app-bundle path if ADR 0006 packaging
  ships the CLI there). No `PATH` lookup, no `eval`, no user-configurable binary
  path (CR-30). Scripts never handle tokens.
* **Must:** `pass2` and the other session commands find the active session
  without a typed ID (section 6.3), so a Script Command needs no arguments for
  the second pass.
* **Tinycast: best effort.** The same Script Commands should work; no
  Tinycast-specific code, no extension. The Tinycast version and date tested are
  recorded in ADR 0003 during Phase 0 (CR-17).
* **Should:** URL scheme `wendeblatt://` for **navigation only** (open the GUI,
  select a profile slug, show a session). It never starts a scan, never uploads
  and accepts no paths, URLs or tokens. Parser grammar is in ADR 0012. Hand-over
  from a launcher to the GUI uses `open -b io.github.hendrik77.wendeblatt --args …`
  until the scheme exists.
* **Should:** `--send` on `scan start` (simplex) and `scan pass2` as shorthand
  for pass completion followed by `send`.
* **Deferred:** Unix-socket IPC and the TypeScript Raycast extension (ADR 0012).

### 4.8 Scope summary

| Level | Items |
| :--- | :--- |
| **Must** | eSCL ADF simplex and duplex; capability-driven parameters; mismatch handling; blank marking and trailing-blank policy; session store and lifecycle; PDF export; Paperless upload with task polling; multiple servers via config; Keychain; CLI with `--json` and exit codes; Raycast Script Commands; preview with rotate/delete (GUI) |
| **Should** | URL scheme (navigation); `--send` shorthand; taxonomy fetch and cache; double-feed heuristics; page reorder; ET-3750 preset and calibration run; German UI; Tinycast verification |
| **Could** | Direct scripting niceties (shell completions), enlarged view extras |
| **Deferred (post-v1.0)** | Unix-socket IPC, TypeScript extension, upload history, retry queue, split documents, flatbed, consume-folder export, profile import/export, re-scan insertion, pass resume/append, USB/SANE/ImageCaptureCore |

---

## 5. Exact specification of the two-pass duplex logic

The scanner delivers JPEG images in both passes. They are written to the session
store as received. **The PDF is generated once**, after the alignment is
resolved (section 11).

### 5.1 Inputs and parameters
* $F = [F_1, \dots, F_{N_F}]$ in arrival order; $F_i$ is the front of sheet $i$.
* $B = [B_1, \dots, B_{N_B}]$ in arrival order.
* `reverse` (default on): the stack is flipped as a whole, so the last sheet is
  scanned first in pass 2. With `reverse` off, back sides arrive in sheet order.
* `rotate_back_180`: see 5.5.

Whether a given scanner and flipping habit need `reverse` and rotation is a
device property; the ET-3750 values are recorded in Phase 0 (CR-07).

### 5.2 Equal page count ($N_F = N_B = n$)
With `reverse` on, $B_j$ is the back of sheet $n+1-j$:

$$D = [F_1, B_n, F_2, B_{n-1}, \dots, F_n, B_1]$$

With `reverse` off, $B_j$ is the back of sheet $j$:
$D = [F_1, B_1, F_2, B_2, \dots, F_n, B_n]$. For $n = 1$: $D = [F_1, B_1]$.

### 5.3 Unequal page count: a total function
Let $T = \max(N_F, N_B)$ be the number of sheets in the alignment, numbered
$1 \dots T$.

* $M \subseteq \{1..T\}$ is the set of sheets **without a back**, $|M| = T - N_B$.
* $P \subseteq \{1..T\}$ is the set of sheets **without a front**, $|P| = T - N_F$.
* At most one of $M$, $P$ is non-empty (if $N_F = N_B$ both are empty).

Fronts are assigned in ascending order to the sheets not in $P$. Let
$S = [s_1 < \dots < s_{N_B}]$ be the sheets not in $M$. With `reverse` on, $B_j$ is
the back of sheet $s_{N_B+1-j}$; with `reverse` off, $B_j$ is the back of $s_j$.
The output $D$ walks sheets $1 \dots T$ and emits the front (if the sheet has
one), then the back (if it has one). **No page is ever dropped by this function.**

**Default alignment** (decision 6): the **last** sheets of the stack lack the
missing pages: $M = \{N_B+1, \dots, N_F\}$ if $N_B < N_F$, and
$P = \{N_F+1, \dots, N_B\}$ if $N_B > N_F$. **User override:** the user may
choose any $M$ (or $P$) of the right size, in the GUI preview or with
`session resolve` (section 9). The chosen alignment is stored in the session
manifest with `source = user` or `source = default-confirmed`. A headless run
never picks an alignment: `export` and `send` exit with code 20 until one is
stored.

**Worked examples** (`reverse` on):

| $N_F$ | $N_B$ | Alignment | $D$ |
| :--- | :--- | :--- | :--- |
| 5 | 5 | none needed | $[F_1,B_5,F_2,B_4,F_3,B_3,F_4,B_2,F_5,B_1]$ |
| 5 | 4 | default, $M=\{5\}$; $B_1$ is the back of sheet 4, $B_4$ of sheet 1 | $[F_1,B_4,F_2,B_3,F_3,B_2,F_4,B_1,F_5]$ (9 pages) |
| 5 | 4 | user, $M=\{2\}$; $S=[1,3,4,5]$, $B_1 \to 5$, $B_2 \to 4$, $B_3 \to 3$, $B_4 \to 1$ | $[F_1,B_4,F_2,F_3,B_3,F_4,B_2,F_5,B_1]$ |
| 3 | 4 | default, $P=\{4\}$; $B_j$ is the back of sheet $5-j$ | $[F_1,B_4,F_2,B_3,F_3,B_2,B_1]$ ($B_1$ unpaired, last) |

With `reverse` off and $N_F=5$, $N_B=4$, default: $[F_1,B_1,F_2,B_2,F_3,B_3,F_4,B_4,F_5]$.

### 5.4 Trailing blank back and blank marking
An odd-page document ends with a sheet whose back is blank but is scanned in
pass 2. The profile policy `trailing_blank_back` applies only to the back page of
the **last sheet in $D$** and only if blank detection flags it:
* `ask` (default): the GUI marks it and asks; a headless `send` stops with
  exit code 21.
* `keep`: keep it, marked.
* `drop`: omit it from the PDF. The manifest keeps it with the label
  `Sheet k – back (blank, dropped)`, so labels stay stable.

Blank detection flags only; it never changes $D$ by itself.

### 5.5 Rotation
`rotate_back_180` is applied after the alignment, to every element that came from
$B$, as a per-page `/Rotate` entry in the PDF. Pixel data is not re-encoded
(section 11). Interactive rotations in the preview add to it.

### 5.6 Special cases and limits
* **$N_B = 0$:** not an error. The session stays open with pass 1 complete; the
  tool offers pass 2 or a simplex export $D = F$.
* **$N_F = 0$:** pass 2 is refused (exit code 53).
* **Interrupted pass:** restarting a pass discards that pass's partial pages after
  confirmation (`--force` on the CLI). Resume/append is Deferred, as is
  re-scanning one page at position $k$ (CR-42).
* **Test requirement:** all cases above, including `reverse` off, both
  alignments, $N_B = 0$ and $n = 1$, are covered by unit tests plus property
  tests: $|D| = N_F + N_B$ minus dropped blanks; every input page appears exactly
  once; with $N_F = N_B$ and `reverse` on, reversing the back sequence gives the
  `reverse` off result.

---

## 6. Session model and lifecycle

Decisions: [ADR 0004](adr/0004-session-and-process-model.md) (CR-01, CR-02,
CR-18, CR-21).

### 6.1 Single source of truth: the on-disk session store
* Location: `~/Library/Caches/io.github.hendrik77.wendeblatt/sessions/<id>/`
  (Linux: `$XDG_CACHE_HOME/io.github.hendrik77.wendeblatt/sessions/<id>/`).
* Contents: `manifest.json` (state, passes, alignment, labels, flags, Paperless
  task ID; never a token), page files `pass1/NNNN.jpg`, `pass2/NNNN.jpg`, a
  `lock` file. Directories `0700`, files `0600`, backup-exclusion attribute set.
  No document title or correspondent is stored beyond what the user entered for
  the pending upload.
* The manifest is replaced atomically (write temp file, `fsync`, `rename`).
* CLI and GUI both read and write this store. There is **no daemon and no
  socket in v1.0**.

### 6.2 Workers and locking
* A pass runs in a **transient worker process** that holds an advisory lock on
  the session `lock` file and a per-scanner lock. `scan start` and `scan pass2`
  run the worker **in the foreground and block** until the pass ends;
  `--detach` re-executes the binary as a worker, prints the session ID and
  returns at once. `scan wait` blocks until the pass ends.
* SIGINT/SIGTERM: the worker cancels the scanner job (`DELETE {job}`), marks the
  pass `interrupted`, keeps the pages and exits with code 15. If the worker is
  killed outright, the OS releases the lock; the next command detects "state says
  running, lock is free", marks the pass `interrupted` and removes the stale lock.
* At most one running pass per session and one active session per scanner.
  A second `scan start` on a busy scanner fails with code 13 (also for a
  scanner-reported `503`).
* The configuration file is replaced atomically and guarded by a lock.

### 6.3 Default-session rule
`--session <id>` is optional on `pass2`, `status`, `wait`, `cancel`, `resolve`,
`export`, `send`. If omitted, the **single active session** is used (active =
not yet `uploaded`, `confirmed` or `purged`). None: exit code 50. More than one:
exit code 51, listing the candidates.

### 6.4 Lifecycle and retention

| State | Meaning | Leaves state when |
| :--- | :--- | :--- |
| `open` | pass 1 and/or pass 2 pages are being collected or are complete; alignment not final | alignment resolved or not needed → `merged` |
| `merged` | alignment fixed, PDF buildable or built | upload accepted by Paperless → `uploaded` |
| `uploaded` | Paperless returned a task ID, result pending | task `SUCCESS` → `confirmed` |
| `confirmed` | task `SUCCESS` | purged immediately |
| `purged` | all session files removed | terminal |

* A session is purged **only** after task `SUCCESS` or an explicit discard
  (`session purge`), or when it expires. A task `FAILURE` or a network error
  returns the session to `merged` with the error recorded; the local PDF stays
  available for retry or `export`.
* **TTL:** a session with no activity for `session_ttl_hours` (default 24, 1–168)
  is purged automatically. The check runs at the start of every `wendeblatt`
  command and at GUI start; there is no timer process. Sessions in `uploaded`
  state also expire, then rely on the Paperless server having the document or
  not; `session check` polls the task and purges on `SUCCESS`.
* **Crash cleanup:** stale locks and orphaned temp files are removed by the same
  startup check.
* "Deletion" means `unlink`. Confidentiality at rest relies on FileVault; secure
  erase on APFS/SSD is not claimed (CR-20). macOS may purge `Caches` under disk
  pressure; a purged session cannot be recovered.

---

## 7. Scanner protocol: network eSCL

Decisions: [ADR 0008](adr/0008-scanner-protocol-scope-and-escl-semantics.md)
(CR-06, CR-10, CR-11, CR-12).

### 7.1 Discovery and transport
* mDNS service types `_uscan._tcp` (HTTP) and `_uscans._tcp` (HTTPS); the TXT
  record gives the root path (`rs`, commonly `eSCL`) and, where present, a
  device UUID. Prefer `_uscans` when the device offers both.
* Manual URL (`scanner` entry in a profile or `--scanner`) bypasses mDNS. The
  scanner is pinned in the profile by device UUID where the device reports one,
  otherwise by URL.
* A `_uscans` endpoint normally presents a self-signed certificate: trust on
  first use, store the certificate fingerprint in the config, fail on change.
* The job `Location` returned by the scanner must be **same-origin** as the
  scanner URL; anything else is rejected.
* Scan data travels over plain HTTP unless `_uscans` is used. This is accepted
  (section 10.3, decision 12).

### 7.2 Job flow and end-of-pass rule
1. `GET /eSCL/ScannerCapabilities` (once per run).
2. `POST /eSCL/ScanJobs` with `InputSource=Feeder` and `DocumentFormat=image/jpeg`.
   `201` returns the job `Location`. `503` (busy): bounded retry, then exit 13.
   `409` or equivalent at creation: read `ScannerStatus`; ADF empty → exit 11,
   otherwise exit 13. Exact device behaviour is recorded as fixtures in Phase 0.
3. Repeat `GET {job}/NextDocument`: `200` is one page, written to the session
   store immediately. `503` means "not ready", retry within a per-page timeout.
4. **`404` or `410` is only a candidate for "end of job".** Then read
   `GET /eSCL/ScannerStatus`. The pass ended **cleanly** only if the job's
   `pwg:JobState` is `Completed` **and** `scan:AdfState` is `ScannerAdfEmpty`.
   `Aborted` or `Canceled`, or `ScannerAdfJam`, `ScannerAdfMispick`,
   `ScannerAdfHatchOpen`, end the pass with an error (exit 12); the pages already
   received are kept. (Exact state names to be checked against the eSCL
   specification and ET-3750 traces in Phase 0.)
5. Cancel: `DELETE {job}`.

### 7.3 Capability-driven parameters
The UI and CLI offer only what `ScannerCapabilities` advertises for the feeder:
resolutions (the ADF maximum may be below 600 dpi), colour modes, supported
document formats and size limits. Regions are explicit, in 1/300 inch units;
"Auto" paper size does not exist; "ADF maximum" is the full advertised region.
JPEG is requested; PNG or PDF output from the device is not supported in v1.0.

### 7.4 Untrusted input (CR-27)
Scanner XML and images are untrusted. Requirements: an XML parser configured
without DTD processing or entity expansion; caps on response size, page file
size, pixel dimensions, pixels per page and pages per pass (initial values in
ADR 0008, tuned in v0.1); the eSCL parser is a fuzz target.

---

## 8. Paperless-ngx integration details

Decisions: [ADR 0010](adr/0010-secret-storage-and-tls-trust.md) (transport and
secrets), CR-13.

* **Version:** Paperless-ngx 2.x. Every request carries
  `Accept: application/json; version=5` (**value to be verified in the Phase 0
  contract test**). Without the header the server answers with API v1.
* **Upload:** `POST /api/documents/post_document/`, `multipart/form-data`, fields
  `document` (required), `title`, `created`, `correspondent`, `document_type`,
  `storage_path`, `tags` (repeated), `archive_serial_number`, `custom_fields`.
  The body is streamed from disk. The response body is the task UUID.
* **Task polling:** `GET /api/tasks/?task_id=<uuid>` returns a list; the entry's
  `status` ends as `SUCCESS` (with the created document ID) or `FAILURE`.
  Polling uses exponential backoff and a bounded timeout (default 120 s,
  configurable); on timeout the session stays `uploaded` and the CLI exits with
  code 37. `--no-wait` skips polling.
* **Errors:** `401` invalid token (exit 32); `403` missing permission (33);
  `413` payload rejected, typically by a reverse proxy (34); task `FAILURE` (35);
  a **duplicate** surfaces as a task `FAILURE` with a message and is reported
  separately (36); DNS, connect and timeout errors (30); TLS or transport-policy
  errors (31).
* **Taxonomy:** correspondents, document types and tags are fetched page by page
  (follow `next`, which must be same-origin) and cached as non-document metadata
  (section 10.5).
* **Contract test:** CI runs the client against the official Paperless-ngx Docker
  image in addition to the mock server (ADR 0013).

---

## 9. CLI contract

Decisions: [ADR 0009](adr/0009-cli-contract.md) (CR-23, CR-38). The CLI follows
SemVer; the command names, exit codes and JSON fields below are the public
contract from v1.0.

### 9.1 Command tree

```text
wendeblatt [--json] [-v|--verbose] [--version] [--help]
├── scanner discover                       list eSCL scanners found via mDNS
├── scanner info <url-or-id>               show capabilities of a scanner
├── profile list | show <slug>
├── scan start --profile <slug>            pass 1 (or the only pass for simplex)
│        [--scanner <url|id>] [--session <id>] [--detach] [--force] [--send [--server <name>]]
├── scan pass2 [--session <id>] [--detach] [--force] [--send [--server <name>]]
├── scan status [--session <id>]
├── scan wait   [--session <id>]
├── scan cancel [--session <id>]
├── session list | show [--session <id>] | check [--session <id>]
├── session resolve [--session <id>] (--accept-default | --missing-back <list> | --unpaired-back <list>)
├── session purge [--session <id> | --all | --expired]
├── export [--session <id>] -o <file.pdf>
├── send   [--session <id>] [--server <name>] [--title <t>] [--created <date>]
│          [--correspondent <id|name>] [--document-type <id|name>] [--tag <id|name>]... [--no-wait]
├── server add <name> --url <url> [--ca-file <pem>] | list | set-token <name> | test <name> | remove <name>
├── doctor                                 check Keychain, Local Network, config, scanner reachability
└── config path                            print config, log and session-store paths
```

Rules:
* Tokens are read only from a no-echo TTY prompt or from stdin (`server add`,
  `server set-token` with `--token-stdin`). Never from arguments or environment.
* **There is no flag to allow plain `http://`.** The opt-in is the per-server key
  `allow_insecure_http = true` in `config.toml`, edited by hand (ADR 0010).
  `server add` with an `http://` URL refuses and prints this hint.
* `--missing-back` and `--unpaired-back` take a comma-separated list of sheet
  numbers (the set $M$ or $P$ of section 5.3).
* `scan start --session <id>` restarts pass 1 of an interrupted session.

### 9.2 Output
* `--json`: exactly one JSON object on stdout per command; logs and prompts on
  stderr. Every object contains `"schema_version": 1`, `"ok": true|false` and, on
  failure, `"error": {"code": "<string>", "exit_code": <int>, "message": "…"}`.
* Additive changes keep `schema_version`; removing or retyping a field increments
  it and the CLI major version. Output never contains tokens, authorization
  headers, document content or foreign file paths. Document titles are not logged.

### 9.3 Exit codes

| Code | Name (`error.code`) | Meaning |
| ---: | :--- | :--- |
| 0 | `ok` | success |
| 1 | `internal` | unexpected internal error |
| 2 | `usage` | invalid arguments or flags |
| 10 | `scanner_unreachable` | no route, timeout or discovery found nothing (may be Local Network denial; hint printed) |
| 11 | `adf_empty` | feeder empty when the pass started |
| 12 | `adf_fault` | jam, mispick, open hatch or aborted job during a pass; pages kept |
| 13 | `scanner_busy` | scanner busy (other client, `503`) or locked by another Wendeblatt session |
| 14 | `scanner_protocol` | unparseable response or limit exceeded (section 7.4) |
| 15 | `cancelled` | cancelled by user or signal; pages kept |
| 20 | `page_mismatch` | $N_F \neq N_B$ and no alignment stored |
| 21 | `anomaly_blocks_send` | flagged blank or trailing blank under policy `ask`, or heuristic anomaly, blocks a headless send |
| 30 | `paperless_unreachable` | DNS, connect or timeout error towards Paperless |
| 31 | `tls_or_transport_policy` | certificate not trusted, cross-origin or downgrade redirect, `http://` without opt-in |
| 32 | `unauthorized` | HTTP 401 |
| 33 | `forbidden` | HTTP 403 |
| 34 | `upload_rejected` | HTTP 413 or other rejection of the upload |
| 35 | `task_failed` | Paperless task `FAILURE` |
| 36 | `duplicate` | task `FAILURE` identified as duplicate document |
| 37 | `task_timeout` | task still pending after the poll limit; session kept in `uploaded` |
| 40 | `keychain` | Keychain locked, access denied or no token stored |
| 50 | `session_not_found` | no active session (or given ID unknown) |
| 51 | `session_ambiguous` | several active sessions and no `--session` |
| 52 | `session_busy` | session locked by a running worker |
| 53 | `session_state` | operation invalid in the session's state (e.g. pass 2 without pass 1) |
| 60 | `config` | invalid config, unknown profile or server, unsupported `schema_version` |
| 70 | `storage` | disk, permission or PDF-writing error |

Codes are stable; new codes are added, existing ones never change meaning.

---

## 10. Non-functional requirements and security

Threat model and non-goals: [ADR 0014](adr/0014-threat-model.md);
reporting: [`SECURITY.md`](../SECURITY.md).

### 10.1 Secrets
* Paperless tokens are stored **only in the macOS login Keychain** (service
  `io.github.hendrik77.wendeblatt`, one item per server) - never in config files,
  CLI arguments, environment variables, URL schemes, launcher scripts, session
  directories or logs (ADR 0010).
* The token is held in a secret type that redacts itself in `Debug`/`Display` and
  zeroizes on drop. HTTP debug logging is off.
* A CI test seeds a **canary token** and greps logs, `--json` output, the config
  and the session directory for it (automates AC-5).
* The `SecretStore` trait has a Keychain implementation (macOS) and an in-memory
  implementation (tests, Linux CI). A locked or denied Keychain gives exit code 40.
* Keychain behaviour with signed vs. unsigned binaries is verified in Phase 0
  (CR-14, ADR 0006).

### 10.2 Transport and TLS (CR-26)
* Paperless: **HTTPS by default** using `rustls` with the platform verifier
  (`rustls-platform-verifier`), so a CA trusted in the macOS keychain works
  without a PEM file.
* An optional per-server PEM (`ca_file`) adds a root **for that server only**.
  There is no "accept invalid certificates" option.
* Redirects to another origin, or from `https` to `http`, are not followed.
* Plain `http://` requires `allow_insecure_http = true` for that server in the
  config file. It cannot be set by CLI flag, URL parameter or environment.
* Scanner transport is covered in 7.1 and 10.3.

### 10.3 Network context: local network and Tailscale (decision 12)
* The scanner and Paperless-ngx are reached on the local network **and** via
  Tailscale.
* **Plaintext on trusted links:** eSCL over HTTP is accepted without a per-scanner
  opt-in (most devices offer nothing else), and `http://` Paperless remains an
  explicit per-server opt-in. Tailscale traffic is WireGuard-encrypted, so plain
  HTTP *inside the tailnet* is acceptable; it is not acceptable on untrusted
  networks. Wendeblatt does **not** detect "tailnet = trusted" in v1.0; the user
  decides per server.
* **mDNS/Bonjour does not cross Tailscale.** Manual scanner URL and Paperless URL
  entry, including MagicDNS names (`*.ts.net`) and `100.x` addresses, are
  first-class and are tested as such. How the scanner itself becomes reachable
  over Tailscale (for example a subnet router on its LAN) is outside Wendeblatt.
* **HTTPS over Tailscale:** a Paperless server can use certificates obtained with
  `tailscale cert` (publicly trusted, Let's Encrypt), so no custom CA is needed.
  Such certificates appear in public Certificate Transparency logs, which makes
  the machine name public; this is a Tailscale property, noted here for users.
* Whether macOS Local Network privacy applies to tailnet addresses is **to be
  verified in Phase 0**.
* A `wendeblatt doctor` run reports which transport (http/https, discovery or
  manual) is in use for the scanner and each server.

### 10.4 Local data hygiene
* Session store as in 6.1; permissions `0700`/`0600`; no iCloud or Time Machine
  inclusion; purge rules as in 6.4.
* Logs and `--json` never contain tokens, authorization headers, document content
  or foreign file paths.
* A cached taxonomy (names of correspondents, types, tags) is sensitive metadata:
  stored `0600` under the Caches directory with an expiry, never in the config.

### 10.5 Configuration, state and logs (CR-39, ADR 0011)

| Item | macOS | Linux (development, tests) |
| :--- | :--- | :--- |
| Config | `~/Library/Application Support/Wendeblatt/config.toml` | `$XDG_CONFIG_HOME/wendeblatt/config.toml` |
| Sessions | `~/Library/Caches/io.github.hendrik77.wendeblatt/sessions/<id>/` | `$XDG_CACHE_HOME/io.github.hendrik77.wendeblatt/sessions/<id>/` |
| Taxonomy cache | `~/Library/Caches/io.github.hendrik77.wendeblatt/taxonomy/` | same, under `$XDG_CACHE_HOME` |
| Logs | `~/Library/Logs/Wendeblatt/` (rotated) | `$XDG_STATE_HOME/wendeblatt/logs/` |
| Keychain service | `io.github.hendrik77.wendeblatt` | not applicable (in-memory store) |

`config.toml` is TOML with a top-level `schema_version`. `-v` sends logs to stderr.
Unknown future `schema_version` values are refused (exit 60). `wendeblatt config
path` prints all paths.

### 10.6 Supply chain (CR-29)
* Locked dependencies (`Cargo.lock`, builds with `--locked`); `cargo deny`
  (advisories, licences, bans, sources) with a committed policy; `cargo audit`.
* GitHub Actions pinned by commit SHA; Dependabot or Renovate enabled.
* Releases publish SHA-256 checksums and a build provenance attestation.
  **Reproducible builds are not claimed**: signed, notarized macOS artifacts cannot
  realistically be verified that way.
* A declared MSRV and update policy (set in v0.1).
* Signing and notarization: [ADR 0006](adr/0006-code-signing-and-distribution.md).
* A TypeScript extension, if it is ever built, stays outside the Rust workspace.

### 10.7 Concurrency (CR-21)
Per-session and per-scanner locks (6.2); atomic config writes; scanner `503` maps
to exit code 13.

### 10.8 Performance and memory (CR-37)
* Never more than one decoded page in memory; thumbnails decoded at reduced
  scale; PDF writing and the multipart upload stream from disk.
* **Budget:** below 300 MB resident memory for a 100-page 300 dpi job, enforced
  by a test (value confirmed in the Phase 0 PDF spike). Large uploads produce a
  size warning.
* All scanner and network I/O is asynchronous and off the GUI thread.

### 10.9 i18n and accessibility (CR-40)
* The v1.0 UI is English with all strings externalised; German is a Should.
* Full keyboard operation; VoiceOver labels on thumbnails and controls; blank
  and error states use a non-colour indicator in addition to colour.

### 10.10 Open-source quality
`README.md`, `SECURITY.md`, `CONTRIBUTING.md`, a CHANGELOG, and a complete
**offline mock** of the scanner and of Paperless-ngx as real in-process HTTP
servers with scripted faults (ADR 0013).

---

## 11. PDF pipeline

Decisions: [ADR 0007](adr/0007-pdf-assembly-and-image-pipeline.md) (CR-36, CR-37).

* Scanner JPEGs are embedded **unmodified** (DCT passthrough); no re-encoding.
* Page size is derived from pixel dimensions and dpi (not forced to A4).
* Rotation uses the per-page `/Rotate` entry.
* Client-side B/W pages are written as lossless 1-bit images.
* A small low-level PDF writer is used (`pdf-writer` or `lopdf`, decided after the
  Phase 0 spike). The output is validated with an independent reader in CI.

---

## 12. Proposed module architecture (Rust workspace)

* **`crates/wendeblatt-core`:** duplex alignment and interleaving, session store
  and lifecycle (locks, TTL, atomic writes), PDF assembly, image operations,
  config model, URL-scheme allowlist parser (if shipped).
* **`crates/wendeblatt-scanner`:** `ScannerBackend` trait, eSCL client (mDNS +
  HTTP/XML), HTTP-level mock eSCL server for tests.
* **`crates/wendeblatt-paperless`:** REST client, taxonomy, task polling, TLS
  setup, `SecretStore` trait; mock Paperless server for tests.
* **`apps/wendeblatt-cli`:** binary `wendeblatt` (section 9), Keychain
  `SecretStore` implementation (macOS-only module).
* **`apps/wendeblatt-gui`:** GUI per [ADR 0005](adr/0005-gui-toolkit.md) (v0.3).
* **`integrations/raycast/scripts/`:** Script Commands for Raycast and Tinycast.

The three library crates have no macOS-specific dependencies.

---

## 13. Acceptance criteria (Definition of Done for v1.0)

### 13.1 Release-blocking criteria
Every criterion maps to a **Must** of section 4. "Mock" means the in-process HTTP
mock servers of ADR 0013; hardware runs use the real scanner.

| ID | Maps to | Test case | Expected result |
| :--- | :--- | :--- | :--- |
| **AC-1** | FR-2 | 5-sheet stack, fronts 1,3,5,7,9; backs arrive 10,8,6,4,2 (`reverse` on) | PDF has exactly 10 pages in order `1..10` |
| **AC-2** | FR-3 | 5 fronts, 4 backs, no alignment chosen | Warning; `export`/`send` blocked (exit 20, send button disabled). After explicit confirmation of the default alignment ($M=\{5\}$) the 9-page PDF is $[F_1,B_4,F_2,B_3,F_3,B_2,F_4,B_1,F_5]$ with $B_1$ = back of sheet 4 |
| **AC-3** | FR-3 | Cancellation or jam during pass 2 | All 5 front sides kept; pass 2 can be repeated; exit 12 or 15; no data loss |
| **AC-4** | FR-3 | Blank page in the stack | Page is marked with a non-colour indicator, not deleted unasked; removable with one action. Trailing blank back follows the profile policy (`ask`/`keep`/`drop`) |
| **AC-5** | 10.1 | Secret audit after configuration, upload and failure paths | Canary token appears nowhere in config, session dirs, process list, logs or `--json` output |
| **AC-6** | 6.4 | Temp directory audit | After task `SUCCESS`, explicit discard or TTL purge, no scan images remain |
| **AC-7** | FR-4, FR-5 | Connection loss or wrong token during upload | Clear error (exit 30/32), no crash; session and local PDF kept; `export` works |
| **AC-8** | 10.2 | `http://` server without opt-in; opt-in only via config | Rejected with a security message (exit 31); no CLI flag can enable it |
| **AC-9** | 10.6 | CI on Linux without scanner hardware, plus macOS job | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace` pass; `cargo deny check` passes with the committed policy; `cargo audit` reports nothing outside documented, justified ignores; macOS job builds and runs macOS-only tests |
| **AC-10** | FR-7 | Pass 1 from a Raycast Script Command, flip, pass 2 from a second Script Command with no typed session ID | Session continues; PDF order as `AC-1` |
| **AC-11** | FR-3, FR-5, FR-7 | `wendeblatt send --json` on a session with $N_F \neq N_B$ and no stored alignment | Upload blocked, exit 20, JSON error object with `schema_version`; session kept for correction |
| **AC-13** | FR-5, 10.1 | Launcher control with no token in scripts or environment | Scan and upload use only the Keychain token (exit 40 if none) |
| **AC-14** | FR-7 | Script Commands in Raycast from a fresh install with no shell environment | Run unchanged; binary found by path probing; no Node required. Tinycast run is a best-effort check recorded in ADR 0003, not release-blocking |
| **AC-15** | FR-3 | 5 fronts, 4 backs, user sets $M=\{2\}$ | PDF is $[F_1,B_4,F_2,F_3,B_3,F_4,B_2,F_5,B_1]$ |
| **AC-16** | FR-3 | 3 fronts, 4 backs (default) | PDF is $[F_1,B_4,F_2,B_3,F_3,B_2,B_1]$; surplus back present, marked, not dropped |
| **AC-17** | FR-3 | $N_B = 0$ | No error; session stays open; simplex export and pass-2 retry offered |
| **AC-18** | FR-2 | `reverse` off; `rotate_back_180` on | Order $[F_1,B_1,\dots]$; `/Rotate 180` on back pages; embedded JPEG streams byte-identical to the scanner output |
| **AC-19** | FR-1 | Mock eSCL faults: `404` after jam; `410` end; `503` at job creation; jam in pass 1 | `404`/`410` plus jam state is an error (exit 12) with pages kept; `503` gives exit 13; a clean end requires `Completed` and `ScannerAdfEmpty` |
| **AC-20** | FR-5 | Mock Paperless: task `FAILURE`, duplicate, 403, 413, slow task, task timeout | Distinct exit codes 35, 36, 33, 34, 37; session kept; polling bounded |
| **AC-21** | 10.2 | Server with a CA trusted by the system; per-server PEM; cross-origin or https→http redirect | System-trusted CA works without PEM; PEM trusts only its server; redirects not followed (exit 31) |
| **AC-22** | 6 | Kill the worker mid-pass; leave a session older than the TTL | Stale lock detected, pass marked `interrupted`; expired session purged at next command |
| **AC-23** | 6 | Two sessions active; `pass2` without `--session`; second `scan start` on a busy scanner | Exit 51 with candidates; exit 13; no session state corrupted |
| **AC-24** | 10.8 | 100-page 300 dpi job (mock) | PDF built and uploaded within the memory budget of 10.8 |
| **AC-25** | 9 | CLI contract test over all commands | Every documented exit code is reachable; every `--json` object has `schema_version`; stdout holds only JSON |

### 13.2 Conditional criteria (Should features)
Required only if the feature ships in v1.0; otherwise recorded as deferred.

| ID | Maps to | Test case | Expected result |
| :--- | :--- | :--- | :--- |
| **AC-12** | FR-7 URL scheme | Manipulated `wendeblatt://` calls (unknown keys, paths, URLs, tokens, oversized input) | Parameters rejected; nothing starts or uploads; parser fuzzed without findings |

---

## 14. Implementation roadmap

Mirrors [`PLAN.md`](../PLAN.md), which is binding for scheduling.

1. **Phase 0 – concept closure and spikes:** spec v1.3 and ADRs 0001–0014; spikes
   for scanner traces on the real ET-3750, Local Network and Keychain behaviour,
   PDF library, GUI toolkit.
2. **v0.1 – core and CLI against the mock:** workspace, CI, session store, duplex
   logic, PDF assembly, HTTP-level mock eSCL, CLI to a local PDF.
   ACs: 1, 2, 3, 6, 9, 15–19, 22–25 (against the mock), 4 as session flags.
   Partial in v0.1 because Paperless is not built yet: AC-6 covers discard and TTL
   purge (the task-`SUCCESS` purge is checked in v0.2); AC-24 covers PDF building
   within the memory budget (the upload part is checked in v0.2); AC-25 covers
   every code reachable without Paperless or Keychain (codes 30–37 and 40 join in
   v0.2).
3. **v0.2 – real scanner, Paperless, Keychain, Script Commands (first running
   software, gate G2):** eSCL on hardware, Paperless client and contract test,
   `SecretStore`, `server`/`doctor`, Script Commands.
   ACs: 1–3 on hardware, 5, 7, 8, 10, 11, 13, 14, 20, 21; completion of AC-6,
   AC-24 and AC-25 (see v0.1).
4. **v0.3 – Mac GUI:** guided dialog, preview, mismatch resolution, blank
   marking, profiles; `.app` bundle; optional URL scheme. ACs: 2 and 4 in the
   GUI, 12 if shipped.
5. **v1.0 – hardening and release:** threat-model review, fuzzing, memory budget,
   accessibility pass, Developer ID signing, notarization, universal binary,
   Homebrew tap. All release-blocking ACs.

---

## 15. Decisions at gate G1 (summary)

See [`PLAN.md`](../PLAN.md) section 3 for the full table. Session model: ADR 0004.
GUI: ADR 0005 (spike). Signing: ADR 0006. Mismatch default and trailing-blank
policy: sections 5.3, 5.4. Tinycast best effort: ADR 0003. URL scheme Should,
socket deferred: ADR 0012. Minimum macOS 14, Paperless-ngx 2.x with pinned API
version: sections 2 and 8. English UI: 10.9. Plaintext eSCL and the Tailscale
context: 10.3, ADR 0014.

---

## 16. To be verified in Phase 0

* Exact scanner model and ET-3750 behaviour: eSCL traces (capabilities, status,
  full ADF job, ADF empty at start, jam, cancel), paper path, back-side order and
  rotation, whether `404` or `410` ends a job, `409`/`503` behaviour.
* Paperless-ngx: API version value (5 assumed), lowest 2.x release supporting it,
  current task schema, via the contract test.
* macOS: Local Network prompt attribution from Terminal, Raycast, Tinycast and the
  GUI; whether it applies to tailnet addresses; Keychain access from signed and
  unsigned CLI; whether CLI and GUI can share a Keychain item without a second
  prompt.
* PDF: `pdf-writer` vs. `lopdf` (ADR 0007); memory budget value.
* GUI toolkit (ADR 0005), decided before v0.3.
* Tinycast: version and date tested.
* Limit values of section 7.4 and ADR 0008.

---

## 17. Change history

| Version | Date | Change |
| :--- | :--- | :--- |
| 1.2 | 2026-12 | German draft translated to English: first complete specification, status "Draft (concept review pending)". Notation changed to $N_F$/$N_B$. |
| 1.3 | 2026-12-19 | Revised after the concept review (CR-01 to CR-46), all recommendations accepted at gate G1. Added: session model and lifecycle, retention, exact mismatch alignment and AC-2 sequence, trailing-blank policy, eSCL end-of-pass semantics, Paperless API details, CLI tree and exit-code table, JSON `schema_version` rule, config/log locations, TLS and network context (local network and Tailscale), threat-model reference, PDF pipeline, i18n and accessibility, minimum macOS 14, Paperless-ngx 2.x. Scope reduced to the revised MoSCoW (socket, extension, history, retry queue, split, flatbed, consume folder, profile import/export deferred; URL scheme Should; local PDF export Must). Acceptance criteria rewritten and extended (AC-15 to AC-25). Roadmap aligned with `PLAN.md`. Blank-page marking promoted to Must so that AC-4 and the trailing-blank policy map to a Must. |
