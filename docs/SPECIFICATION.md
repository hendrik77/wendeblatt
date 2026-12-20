# Wendeblatt – Technical and Functional Specification

**Version:** 1.9 (v1.0 scope, revised after the concept review; v0.1 data contracts in Appendix A)
**Status:** Accepted (gate G1, 2026-12-19)
**Platform:** macOS 14 or later, Apple Silicon only (owner decision 2026-12-19)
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

1. **Platform:** macOS 14 or later, **Apple Silicon (arm64) only** (CR-41; owner
   decision 2026-12-19: all target Macs are Apple Silicon, and one architecture
   halves release builds and test effort). Intel Macs are unsupported; building
   from source may work but is not tested. Tinycast itself needs macOS 26; that restricts only Tinycast use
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
5. **Paperless-ngx:** minimum version **2.16.0**; the REST API version is pinned
   with the header `Accept: application/json; version=9`. Version 9 is accepted by
   Paperless-ngx 2.16 to 2.20 and by 3.x (evidence in
   [ADR 0010](adr/0010-secret-storage-and-tls-trust.md), DR-17 closed). The earlier
   value 5 was wrong: 3.x rejects it.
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
  ships the CLI there; in v0.2 also `$HOME/.cargo/bin/wendeblatt` for a
  `cargo install`). No `PATH` lookup, no `eval`, no user-configurable binary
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
the **last sheet $T$ of the alignment, if that sheet is paired** (in neither $M$
nor $P$), and only if blank detection flags it. A surplus back (AC-16) and the
default 5/4 case (last sheet has no back) are never affected. Exact rules and the
order of exit 20 before exit 21: Appendix A.7.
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
* **$N_B = 0$:** not an error. `scan pass2` on an empty feeder exits with 11 and
  leaves the session `open` with pass 2 `pending`. The user then runs pass 2 again
  or declares "no back pass" with `session resolve --no-back`, which stores
  $M = \{1..N_F\}$ (`source = user`) and allows a simplex export $D = F$
  (Appendix A.6).
* **$N_F = 0$:** pass 2 is refused (exit code 53).
* **Interrupted pass:** restarting an `interrupted` pass discards its partial pages
  without a flag. Restarting a `complete` pass needs confirmation (`--force` on the
  CLI; exit 53 without TTY and flag). Rules in Appendix A.5. Resume/append is
  Deferred, as is re-scanning one page at position $k$ (CR-42).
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
  task ID; never a token; schema in Appendix A.2), page files `pass1/NNNN.jpg`,
  `pass2/NNNN.jpg`, a `lock` file. Session IDs are ULIDs (Appendix A.1).
* The root can be overridden with the environment variable `WENDEBLATT_HOME` (tests,
  development); the CLI documents it in `config path`. Directories `0700`, files `0600`, backup-exclusion attribute set.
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
* `scan cancel` asks the worker through a cancel request file in the session
  directory (A.4); no signal is sent and no PID is trusted (CRV-03).
* SIGINT/SIGTERM/SIGHUP: the worker cancels the scanner job (`DELETE {job}`), marks the
  pass `interrupted`, keeps the pages and exits with code 15. If the worker is
  killed outright, the OS releases the lock; the next command detects "state says
  running, lock is free", marks the pass `interrupted` and removes the stale lock.
* At most one running pass per session and **one running pass per scanner**
  (not one active session: a leftover `open` session does not block a new one).
  A second `scan start` on a busy scanner fails with code 13 (also for a
  scanner-reported `503`). Lock paths and rules: Appendix A.4.
* The configuration file is replaced atomically and guarded by a lock.

### 6.3 Default-session rule
`--session <id>` is optional on `pass2`, `status`, `wait`, `cancel`, `resolve`,
`export`, `send`. If omitted, the **single active session** is used (active =
`open` or `merged`). None: exit code 50. More than one: exit code 51, listing the
candidates. **Exception:** `session check` defaults to the single `uploaded`
session (Appendix A.3).

### 6.4 Lifecycle and retention

| State | Meaning | Leaves state when |
| :--- | :--- | :--- |
| `open` | pass 1 and/or pass 2 pages are being collected or are complete; alignment not final | alignment resolved or not needed → `merged` (automatic after the last pass completes, or by `session resolve`) |
| `merged` | alignment fixed, PDF buildable or built | upload accepted by Paperless → `uploaded`; restarting a pass → `open` |
| `uploaded` | Paperless returned a task ID, result pending | task `SUCCESS` → `confirmed` |
| `confirmed` | task `SUCCESS` | purged immediately |
| `purged` | all session files removed | terminal |

* Full per-pass and per-session transition tables: Appendix A.3.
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
  device UUID. Prefer `_uscans` when the device offers both; if the TLS probe of
  `scanner add --uuid` fails and the device also offers `_uscan`, the error names
  `--prefer-http` as the way to add the http endpoint (never a silent downgrade).
* mDNS answers are untrusted input (CRW-13). An announced address is used only if it
  is IPv4 private (RFC 1918), link-local `169.254/16` or CGNAT `100.64/10`, or IPv6
  unique-local `fc00::/7` or global unicast `2000::/3`; loopback, unspecified,
  broadcast, multicast, public IPv4, IPv4-mapped IPv6 and port 0 are dropped, and a
  refused address is never replaced by the announced host name.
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
   received are kept. If the job is no longer listed in `ScannerStatus`, the fallback of Appendix A.9
   applies. (Exact state names to be checked against the eSCL specification and
   ET-3750 traces in Phase 0.)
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

* **Version:** Paperless-ngx 2.16.0 or newer (2.x and 3.x). Every request carries
  `Accept: application/json; version=9`. Without the header the server answers with
  API v1. The task shape of v9 (status `PENDING|STARTED|SUCCESS|FAILURE|REVOKED`, a
  string `result`) is what the client parses; a duplicate is a `FAILURE` whose result
  mentions "duplicate" or a non-empty `duplicate_documents`. Paperless 3.x consumes a
  duplicate with a warning unless `CONSUMER_DELETE_DUPLICATES` is set, so exit 36
  appears only where the server rejects duplicates (verified: 2.20.5 rejects, 3.5.1
  does not). On success, `send` and `session check` look up the document once
  (`GET /api/documents/<id>/?fields=id,duplicate_documents`, best effort) and add
  `possible_duplicate_of: [ids]` to the JSON (empty list if none) and a warning line
  "Paperless reports this document may be a duplicate of #N" to the human output; the
  exit code stays 0.
* **Connection test:** `GET /api/ui_settings/` (user name, versions; needs the "view UI
  settings" permission in 2.20 and 3.5). On HTTP 403 the test falls back to
  `GET /api/profile/` (any logged-in account), which shows no user name.
* **Wait:** `send --wait-timeout <secs>` (1 to 3600, default 120; conflicts with
  `--no-wait`) bounds the polling; on timeout the session stays `uploaded` (exit 37).
* **Upload:** `POST /api/documents/post_document/`, `multipart/form-data`, fields
  `document` (required), `title`, `created`, `correspondent`, `document_type`,
  `storage_path`, `tags` (repeated), `archive_serial_number`, `custom_fields`.
  The body is streamed from disk. The response body is the task UUID.
* **Task polling:** `GET /api/tasks/?task_id=<uuid>` returns a list; the entry's
  `status` ends as `SUCCESS` (with the created document ID) or `FAILURE`. The entry's
  `task_id` must equal the requested one; any other answer is exit 34 and nothing is
  purged.
  Polling uses exponential backoff and a bounded timeout (default 120 s,
  configurable); on timeout the session stays `uploaded` and the CLI exits with
  code 37. `--no-wait` skips polling.
* **Errors:** `401` invalid token (exit 32); `403` missing permission (33);
  `413` payload rejected, typically by a reverse proxy (34); task `FAILURE` (35);
  a **duplicate** surfaces as a task `FAILURE` with a message and is reported
  separately (36); DNS, connect and timeout errors (30); TLS or transport-policy
  errors (31).
* **Taxonomy:** correspondents, document types and tags are fetched page by page
  (follow `next`: only its path and query are used, requested on the configured
  server, because Django builds the link from the `Host` header that a reverse proxy
  may rewrite; a link without an `/api/` path is refused with exit 31) and cached as
  non-document metadata (section 10.5). Names match exactly (case-sensitive) first,
  then ignoring case. If an upload that used cached IDs is answered with HTTP 400, the
  cache is refreshed once and the upload retried when the IDs changed.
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
├── scanner discover [--timeout <secs>]    list eSCL scanners found via mDNS
├── scanner info <url-or-id|name> [--raw <dir>]   show capabilities; --raw stores sanitised eSCL XML
├── scanner add <name> (--url <u> | --uuid <id>) [--prefer-http] [--accept-fingerprint <sha256>]
├── scanner trust <name> [--accept-fingerprint <sha256>]   (re)pin the certificate of an https scanner
├── profile list | show <slug>
├── scan start --profile <slug>            pass 1 (or the only pass for simplex)
│        [--scanner <url|id>] [--session <id>] [--detach] [--force] [--send [--server <name>]]
├── scan pass2 [--session <id>] [--detach] [--force] [--send [--server <name>]]
├── scan status [--session <id>]
├── scan wait   [--session <id>]
├── scan cancel [--session <id>]
├── session list | show [--session <id>] | check [--session <id>]
├── session resolve [--session <id>] (--accept-default | --missing-back <list> | --unpaired-back <list> | --no-back)
│          [--trailing-blank <keep|drop>]
├── session purge [--session <id> | --all | --expired]
├── export [--session <id>] -o <file.pdf> [--force]
├── send   [--session <id>] [--server <name>] [--title <t>] [--created <date>]
│          [--correspondent <id|name>] [--document-type <id|name>] [--tag <id|name>]... [--no-wait]
├── server add <name> --url <url> [--ca-file <pem>] | list | set-token <name> | test <name> | remove <name>
├── doctor                                 check Keychain, Local Network, config, scanner reachability
└── config path                            print config, log and session-store paths
```

Rules:
* Tokens are read only from a no-echo TTY prompt or from stdin (`server add`,
  `server set-token` with `--token-stdin`). Never from arguments or environment. A
  usage error of `server set-token` or `server add` never quotes the offending
  argument, because it could be a mistyped token.
* **There is no flag to allow plain `http://`.** The opt-in is the per-server key
  `allow_insecure_http = true` in `config.toml`, edited by hand (ADR 0010).
  `server add` with an `http://` URL refuses with exit code 31 and prints this
  hint. A changed certificate fingerprint of a pinned scanner also exits with 31
  (DR-13).
* `--missing-back` and `--unpaired-back` take a comma-separated list of sheet
  numbers (the set $M$ or $P$ of section 5.3).
* `--no-back` declares that the document has no back pass ($N_B = 0$, Appendix A.6).
  `--trailing-blank` stores the decision for policy `ask` (Appendix A.7).
* `scan start --session <id>` restarts pass 1 of an interrupted session; restart and
  `--force` rules for all passes are in Appendix A.5.
* `session purge` needs exactly one of `--session`, `--all`, `--expired` (no default
  session rule: discarding must be explicit).
* `scan wait` returns 0 when the pass completed; if the last pass failed or was
  cancelled it exits with that pass's code (12, 15, 11, ...) and the error envelope.
* Commands and flags of later releases (`scanner`, `send`, `server`, `doctor`,
  `session check`, `--send`) are part of the grammar from v0.1 and exit with 1
  (`internal`) and the message "... is not available in v0.1".

### 9.2 Output
* `--json`: exactly one JSON object on stdout per command; logs and prompts on
  stderr. Every object contains `"schema_version": 1`, `"ok": true|false` and, on
  failure, `"error": {"code": "<string>", "exit_code": <int>, "message": "…"}`.
* Fields per command: Appendix A.8. `error.details` is an optional object with
  structured data (for example the candidate IDs of exit 51).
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
| 34 | `upload_rejected` | HTTP 413, any other rejection (400, 404, 406, 5xx) or an unusable response |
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

### 10.3a Reference deployment (owner, 2026-12-19)
The owner's setup, used for Phase 0 tests and gate G2:

| Element | Setup |
| --- | --- |
| Scanner | Epson EcoTank (model to be confirmed in Phase 0) next to the desk, on the home Wi-Fi only. **Not** on Tailscale; scanning always happens on the local network, so mDNS discovery is the primary path and a manual URL the fallback. |
| Paperless-ngx | Homelab server `dune` on the same local network. **Always reached via Tailscale** (MagicDNS name), at home and when travelling; at home Tailscale normally uses a direct LAN path. |
| Clients | Three MacBooks: two used by the owner, one by a second user; both users may scan. Tailscale runs on the MacBooks and on `dune`. |

Consequences:
* **Per-user state:** config, sessions, logs and the Keychain token are per macOS
  user and per machine (already the case by design). Each user stores their own
  Paperless token once per MacBook. Each user has their own Paperless account
  and token (owner confirmed 2026-12-19), so Paperless records who uploaded what
  and the document owner is set by the server. No shared token exists.
* **Cross-machine scanner contention:** Wendeblatt's scanner lock is local to one
  machine. Two MacBooks starting a pass at the same time are arbitrated by the
  scanner itself (`503`/`409` → exit 13 `scanner_busy`, no data loss).
* **Paperless URL:** the tailnet name of `dune` (owner confirmed 2026-12-19). Upload
  therefore requires Tailscale to be running on the MacBook; scanning does not.
  If Tailscale is down, upload fails with exit 30 (`paperless_unreachable`) and
  the session and PDF are kept for a later `send`; `doctor` hints at Tailscale
  when the server host is a `*.ts.net` name or a `100.64.0.0/10` address.
  Confirmed setup: **HTTPS on the MagicDNS name with a non-default port**
  (`https://dune.<tailnet>.ts.net:<port>`; the exact host is kept out of this
  public repository). No custom CA and no `http` opt-in are needed. The server
  entry takes the base URL only; `server add` must strip a pasted web-UI path
  such as `/dashboard` (or reject it with a hint) and append `/api/` itself.
* **Local Network permission** must be granted per responsible app (Terminal,
  Raycast, Tinycast, later the GUI) on each MacBook; tested in Phase 0.

### 10.4 Local data hygiene
* Session store as in 6.1; permissions `0700`/`0600`; no iCloud or Time Machine
  inclusion; purge rules as in 6.4. Directories the tool **creates** get exactly
  `0700`. A store directory that **already exists** (for example a
  `WENDEBLATT_HOME` the user chose) is never chmod'ed; it is refused (exit 60) if
  it is a symlink, belongs to another user or is writable by group or others.
  Everything inside it (session directories, pages, manifests) is `0700`/`0600`
  regardless (code review CRV-10).
* **Exported documents are confidential:** `export -o` creates the file with mode
  `0600` regardless of the umask (the user may `chmod` it afterwards) and refuses to
  replace an existing file unless `--force` is given (exit 2); replacement is
  atomic (temporary file, `fsync`, `rename`). Code review CRV-09.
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
| Keychain service | `io.github.hendrik77.wendeblatt`, item label "Wendeblatt - Paperless <server>" | not applicable (in-memory store) |

`config.toml` is TOML with a top-level `schema_version`. `-v` sends logs to stderr
(`-v` info, `-vv` debug, `-vvv` trace). Unknown future `schema_version` values are
refused (exit 60). A missing config file is an empty configuration. `wendeblatt
config path` prints all paths.

Overrides for tests and development: `WENDEBLATT_HOME` sets the store root (and, if
set, the log directory becomes `<root>/logs`); `WENDEBLATT_CONFIG` sets the full path of
the config file. Both must be absolute paths in practice (`WENDEBLATT_HOME` is
checked) and are printed by `config path`.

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
  scale; blank detection also decodes at reduced scale (DCT scaling, luma only),
  so a page of the pixel limit (default 64 Mpx) peaks well under 50 MiB (CRV-02);
  PDF writing and the multipart upload stream from disk.
* **Budget:** below 300 MB resident memory for a 100-page 300 dpi job, enforced
  by tests (`memory_budget.rs`: PDF assembly; `memory_pipeline.rs`: receive,
  blank detection and PDF for 100 pages and for a limit-sized page; value
  confirmed in the Phase 0 PDF spike). Large uploads produce a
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
| **AC-17** | FR-3 | $N_B = 0$: pass 2 on an empty feeder, then `session resolve --no-back`, then `export` | `scan pass2` exits 11 and the session stays `open` with pass 2 `pending` (retry possible); after `--no-back` the session is `merged` and `export` writes the simplex PDF $D = F$ |
| **AC-18** | FR-2 | `reverse` off; `rotate_back_180` on | Order $[F_1,B_1,\dots]$; `/Rotate 180` on back pages; embedded JPEG streams byte-identical to the scanner output |
| **AC-19** | FR-1 | Mock eSCL faults: `404` after jam; `410` end; `503` at job creation; jam in pass 1 | `404`/`410` plus jam state is an error (exit 12) with pages kept; `503` gives exit 13; a clean end requires `Completed` and `ScannerAdfEmpty` |
| **AC-20** | FR-5 | Mock Paperless: task `FAILURE`, duplicate, 403, 413, slow task, task timeout | Distinct exit codes 35, 36, 33, 34, 37; session kept; polling bounded |
| **AC-21** | 10.2 | Server with a CA trusted by the system; per-server PEM; cross-origin or https→http redirect | System-trusted CA works without PEM (automated on Linux through `SSL_CERT_FILE`, on macOS by the G2 checklist); PEM trusts only its server; redirects not followed (exit 31) |
| **AC-22** | 6 | Kill the worker mid-pass; leave a session older than the TTL | Stale lock detected, pass marked `interrupted`; expired session purged at next command |
| **AC-23** | 6 | Two sessions active (a leftover `open` session plus a new `scan start`); `pass2` without `--session`; second `scan start` while a pass runs on the same scanner | Exit 51 with candidates; exit 13; no session state corrupted |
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
   accessibility pass, Developer ID signing, notarization, arm64 release build,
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
  rotation, whether `404` or `410` ends a job, `409`/`503` behaviour, and whether a
  blocked `NextDocument` returns promptly after `DELETE {job}` (the client relies on
  it; `scan cancel` waits up to 100 s otherwise, CRV-12).
* Paperless-ngx: **done** (v0.2 part A): API version 9, minimum 2.16.0, task schema
  checked against the sources and the contract test on 2.20.5 (ADR 0010, ADR 0013).
  Also run against 3.5.1 (API 10 reported, `version=9` accepted).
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
| 1.4 | 2026-12-19 | v0.1 data contracts (Appendix A): session ID and manifest, state machines, locking, restart rules, `session resolve --no-back` (AC-17 reachable), trailing-blank scope, JSON shapes per v0.1 command, eSCL fallback without job info; one running pass per scanner instead of one active session (DR-03 to DR-10, DR-12). |
| 1.5 | 2026-12-19 | v0.1 implementation notes: `WENDEBLATT_CONFIG` override, `-v` levels, empty config when the file is missing, `session purge` needs an explicit selector, `scan wait` exit codes, deferred commands exit 1; scanner transport is plain HTTP only until v0.2 (`https://` scanner URLs exit 60), B/W is requested as greyscale, `paper_size` is not yet honoured (ADR 0008 and 0009 implementation notes; all three resolved in 1.8). |
| 1.6 | 2026-12-19 | Code review fixes (CRV-01 to CRV-12): P6 restores the previous state and old pages are discarded only when the first new page is stored; lock order (session before scanner); `scan cancel` uses a cancel request file instead of signalling a PID; `export` writes `0600` and needs `--force` to overwrite; existing store directories are verified, not chmod'ed; default `max_pixels` 64 Mpx (ceiling 150 Mpx) with reduced-scale decoding; detached zero-page sessions are kept. |
| 1.7 | 2026-12-19 | v0.2 part A (Paperless, secrets): API version 9, minimum Paperless-ngx 2.16.0 (DR-17 closed); `send --wait-timeout`; `--send` rules (simplex `scan start` or `scan pass2`, not with `--detach`; server and token checked before scanning); `session check` polls once; `doctor`; code 34 wording; JSON shapes A.10. |
| 1.8 | 2026-12-20 | v0.2 part B (scanner side, launchers): mDNS discovery, `scanner discover|info|add|trust`, https scanners with SHA-256 certificate pinning (exit 31), client-side B/W threshold, honoured `paper_size`, manifest version 2, rotated log files, Raycast Script Commands (binary probe adds `~/.cargo/bin`), Paperless 3.x duplicate warning (`possible_duplicate_of`), contract test on 2.20.5 and 3.5.1; A.11. |
| 1.9 | 2026-12-20 | Code review v0.2 (CRW-01 to CRW-17): pagination follows path and query only; task ID must match; HTTP 400 refreshes the taxonomy cache once; exact-case names win; connection test falls back to `/api/profile/`; mDNS address policy and `--prefer-http` hint; token never echoed in usage errors; Keychain label; local-time upload file names; log rotation under a lock; A.11 names aligned with the code (`ScannerCapabilities.xml`, `mdns-fallback-to-stored-url`). |

---

## Appendix A – Data contracts (v0.1)

Normative contracts that the sections above refer to. They close the open items
DR-03 to DR-10 and DR-12 of the
[documentation review](reviews/2026-12-19-docs-review.md). Configuration keys are
in [ADR 0011](adr/0011-configuration-state-and-logging.md) (appendix) and the
end-of-pass table is in [ADR 0008](adr/0008-scanner-protocol-scope-and-escl-semantics.md).

### A.1 Session identifier

A session ID is a **ULID** written as 26 lowercase Crockford base32 characters
(`0-9`, `a-z` without `i`, `l`, `o`, `u`): 48 bits of millisecond time, 80 bits of
randomness. Grammar: `^[0-9a-hjkmnp-tv-z]{26}$`. It names the session directory, so
every parser (CLI, URL scheme in ADR 0012) must accept exactly this grammar and
nothing else (no prefixes, no path separators, no upper case). IDs sort by creation
time.

### A.2 Session manifest

`<session>/manifest.json`, UTF-8 JSON, `0600`, replaced atomically. Timestamps are
RFC 3339 in UTC. The manifest never contains tokens, titles, correspondents or file
paths outside the session directory.

```json
{
  "manifest_version": 2,
  "id": "01jf5k8x3c9m2q7r4t6v8w0yzb",
  "created_at": "2026-12-19T20:15:00Z",
  "updated_at": "2026-12-19T20:17:42Z",
  "state": "open",
  "options": {
    "profile_slug": "invoice-300",
    "mode": "duplex",
    "scanner": "uuid:6d1f0c3e-0000-4000-8000-0123456789ab",
    "resolution_dpi": 300,
    "color_mode": "greyscale",
    "reverse_back_order": true,
    "rotate_back_180": false,
    "blank_threshold": 0.005,
    "trailing_blank_back": "ask"
  },
  "passes": {
    "pass1": {
      "state": "complete",
      "started_at": "2026-12-19T20:15:01Z",
      "finished_at": "2026-12-19T20:16:10Z",
      "pages": [
        { "file": "0001.jpg", "bytes": 412331, "width_px": 2480, "height_px": 3508,
          "blank": false, "ink_fraction": 0.061, "user_rotation": 0, "deleted": false }
      ]
    },
    "pass2": { "state": "pending", "started_at": null, "finished_at": null, "pages": [] }
  },
  "alignment": { "state": "pending", "source": null, "missing_back": [], "unpaired_back": [] },
  "trailing_blank": { "decision": null },
  "upload": null,
  "last_error": null
}
```

| Field | Type | Meaning |
| :--- | :--- | :--- |
| `manifest_version` | integer | Currently `2` (v0.2: `options.paper_size`, `options.bw_threshold`). Version 1 is read and normalised with the defaults `adf-max` and `128`. A newer value is refused (exit 53 for a session, never silently migrated). |
| `id` | string | Session ID (A.1); must equal the directory name. |
| `created_at`, `updated_at` | string | `updated_at` changes on every write and is the TTL reference (6.4). |
| `state` | string | Session state: `open`, `merged`, `uploaded`, `confirmed` (A.3). `purged` is never stored: the directory is gone. |
| `options` | object | **Snapshot** of the profile values the session needs, so editing `config.toml` never changes a running or stored session. `mode` is `duplex` or `simplex`; `scanner` is the scanner key (`uuid:<lowercase uuid>` or `url:<normalised url>`) or `null`; `color_mode` is `color`, `greyscale` or `bw`; `paper_size` is `adf-max`, `a4`, `letter` or `legal`; `bw_threshold` is 1 to 255; `blank_threshold` is the ink fraction (ADR 0011); `trailing_blank_back` is `ask`, `keep` or `drop`. |
| `passes.pass1`, `passes.pass2` | object | Per-pass record. `pass2` is `null` for a simplex session. `state` is a pass state (A.3); `pages` lists the accepted pages in arrival order. |
| `passes.*.pages[]` | object | `file` (name in `pass1/` or `pass2/`, `NNNN.jpg`, 1-based, four digits), `bytes`, `width_px`, `height_px`, `blank` (bool, or `null` if not analysed), `ink_fraction` (number or `null`), `user_rotation` (0, 90, 180 or 270, clockwise, added to the automatic 180° of 5.5), `deleted` (bool, user removed the page; labels stay stable, 4 FR-4). |
| `alignment` | object | `state`: `pending` (duplex, pass 2 not complete), `not_needed` (simplex, or both passes complete with $N_F = N_B$), `unresolved` (both passes complete, $N_F \neq N_B$, nothing stored), `resolved` (5.3 set stored). `source`: `null`, `default-confirmed` or `user`. `missing_back` is $M$ and `unpaired_back` is $P$ as sorted sheet numbers; both `[]` unless `resolved`. |
| `trailing_blank.decision` | string or null | `null`, `keep` or `drop` (A.7). |
| `upload` | object or null | Set when the session leaves `merged`: `server` (name), `task_id`, `uploaded_at`. |
| `last_error` | object or null | `{ "code": "<error.code>", "exit_code": <int>, "at": "<time>" }` of the last failed upload or pass; no free text. |

The page files are `pass1/NNNN.jpg` and `pass2/NNNN.jpg` (scanner JPEG, unmodified),
the lock file is `lock` (A.4). A page file is created as a temporary file in the same
directory and renamed after `fsync`, then the manifest is updated; a crash can leave
a page file the manifest does not list (removed by crash cleanup, 6.4), never the
reverse.

### A.3 State machines

**Pass states** (`passes.passN.state`): `pending` (never started, or start failed
before the first page), `running`, `complete`, `interrupted`.

| # | From | To | Caused by | Condition and notes |
| ---: | :--- | :--- | :--- | :--- |
| P1 | `pending` | `running` | `scan start` (pass 1) or `scan pass2` | pass 2 needs pass 1 `complete` (else exit 53); a simplex session has no pass 2 (exit 53) |
| P2 | `interrupted` | `running` | restart: `scan start --session`, `scan pass2` | no flag needed; the partial pages are discarded once the first new page is stored (P6) |
| P3 | `complete` | `running` | restart with `--force` | discards the pass's pages once the first new page is stored (P6); session returns to `open` and the alignment is cleared (S3) |
| P4 | `running` | `complete` | worker: clean end of pass (7.2) | at least one page; the session is then evaluated (S1) |
| P5 | `running` | `interrupted` | signal (exit 15), fault (exit 12), or stale detection | pages received so far are kept; stale detection: manifest says `running`, session lock is free |
| P6 | `running` | (state before the start) | the pass failed or was cancelled before its **first page was stored** | exit 10, 11, 13, 14 or 60 at job creation, or exit 11, 12, 14 or 15 before the first page. The session is restored **exactly as it was before the start**: the old pages of a restarted pass (set aside in `passN.old/` until the first new page is stored), the alignment and the trailing-blank decision come back. A pass that was never started returns to `pending`. `last_error` records the failure. A new session created for this very pass is removed again when the run was in the foreground; a detached worker keeps it so that `scan wait` can report the stored error (exit 11, 12, 14 or 15) |
| P7 | `running` | any | any other command | refused with exit 52 (the worker holds the lock) |

Restart of `complete` without `--force`: on a TTY a confirmation prompt, without a
TTY exit 53 (DR-10). Discarding is always confined to the pass being restarted and
only becomes final when the first new page is stored (P6). A crash in between leaves
the pass `interrupted` with no pages; the set-aside pages are removed by the next
recovery.

**Session states** (`state`):

| # | From | To | Caused by | Condition and notes |
| ---: | :--- | :--- | :--- | :--- |
| S0 | (none) | `open` | `scan start` without `--session` | creates the directory and manifest; alignment `pending` (duplex) or `not_needed` once pass 1 completes (simplex) |
| S1 | `open` | `merged` | automatic after a pass completes | simplex: pass 1 `complete`. Duplex: both passes `complete` and $N_F = N_B$ (alignment `not_needed`) |
| S2 | `open` | `merged` | `session resolve` | stores the alignment (A.6); also valid in `merged` to replace it |
| S3 | `merged` | `open` | P3, or a restart of pass 1 or pass 2 | clears the alignment and any `trailing_blank.decision`; `scan pass2` on a `merged` session with a pending or interrupted pass 2 (the `--no-back` case) is such a restart |
| S4 | `merged` | `uploaded` | `send` | Paperless accepted the file and returned a task ID; `upload` is set |
| S5 | `uploaded` | `confirmed` | `send` (waiting) or `session check` | task `SUCCESS`; the session is purged immediately (S7) |
| S6 | `uploaded` | `merged` | `send` or `session check` | task `FAILURE` or upload error; `last_error` set, `upload` cleared |
| S7 | any | `purged` | `session purge`, S5, TTL expiry (6.4) | removes the directory; terminal |

Rules:
* **Active** (6.3) means `open` or `merged`.
* `export` and `send` need `merged`. In `open` they exit 20 if both passes are
  complete with an unresolved mismatch, and 53 otherwise (for example pass 2 not
  run; the message points to `scan pass2` or `session resolve --no-back`).
* `uploaded` sessions are not touched by passes or `resolve` (exit 53).
* `session check` without `--session` operates on the single `uploaded` session
  (none: exit 50, several: exit 51); this closes DR-05.
* The PDF is built on demand by `export` and `send`; it is not part of the state.
  `send` builds it as `<session>/document.pdf` (`0600`), removed with the session.

### A.4 Locking

All lock files are advisory (`flock`, via `std::fs::File::try_lock`) on local file
systems; the store must not be on a network volume (ADR 0004).

| Lock | Path | Held by | Rule |
| :--- | :--- | :--- | :--- |
| Session lock | `<session>/lock` | a worker for the whole running pass, and any command that changes the session while it runs (`resolve`, `purge`, `export`/`send` building, housekeeping) | exclusive, **non-blocking**; failure is exit 52. While held, the file contains the holder PID (one decimal line) for diagnostics only; it is **never** used to signal a process (CRV-03) |
| Cancel request | `<session>/cancel` | created by `scan cancel` (mode `0600`) | the worker removes a leftover file right after taking the session lock and watches for it (100 ms) while a pass runs; it then cancels the scanner job (`DELETE`), marks the pass `interrupted` and exits with 15. Stale-lock recovery removes it too. `scan cancel` waits up to 100 s for the pass to leave `running` (exit 52 otherwise) |
| Scanner lock | `<store>/locks/scanner-<h>.lock` | the worker of a running pass | exclusive, non-blocking; failure is exit 13. `<h>` is the first 16 hex digits of SHA-256 of the scanner key (A.2). The file is never deleted (deleting a lock file races with an opener) |
| Config lock | `<config dir>/config.toml.lock` | any config writer | exclusive, may block briefly (5 s), then exit 60 |

**Lock order:** a command that works on an existing session takes the session lock
first and the scanner lock second, so a start or restart on a `running` pass is
exit 52 (A.5, P7); exit 13 means a *different* session holds the scanner. `scan
start` without `--session` takes the scanner lock, then creates the session.

Readers (`status`, `show`, `list`, `wait`) take no lock; the atomic manifest
replacement gives them a consistent snapshot. **Uniqueness is enforced for running
passes only** (DR-06): a leftover `open` session does not block `scan start`; it
creates a second session, so two sessions can be active at once (exit 51 on
default-session commands, AC-23). `scan start` on a scanner whose lock is held fails
with exit 13.

### A.5 Restart rules (`--force`)

* `scan start --session <id>` and `scan pass2` on an **`interrupted`** pass restart it
  without a flag.
* On a **`complete`** pass they need `--force` (TTY: confirmation prompt instead; no
  TTY and no `--force`: exit 53).
* On a **`running`** pass: exit 52. On a **`pending`** pass: start normally.
* `--force` never overrides a lock or the `uploaded` state.
* `scan start` without `--session` always creates a new session.

### A.6 `N_B = 0` and the simplex export path

`session resolve --no-back` (new, additive to 9.1) stores the alignment
$M = \{1..N_F\}$ with `source = "user"`, so that $D = F$ (5.6):

* Allowed when pass 1 is `complete` and pass 2 holds **no pages** (state `pending`, or
  `interrupted` with zero pages). Otherwise exit 53.
* `scan pass2` on an empty ADF exits with 11 and leaves pass 2 `pending` (P6): not a
  failure of the session.
* After `--no-back` the session is `merged`; `export` and `send` work and AC-17 is
  reachable. Starting pass 2 later is a restart (S3).
* A simplex profile has no pass 2 and never needs this.

### A.7 Trailing blank back (DR-09)

The `trailing_blank_back` policy applies to exactly one page: the back of the last
sheet $T$ of the alignment, **and only if sheet $T$ is paired** (in neither $M$ nor
$P$) and blank detection flagged that page (`blank = true`). A surplus back (AC-16),
a sheet without back (default 5/4 case) and unflagged pages are never affected.

* `ask`: `export`/`send` stop with exit 21 until `trailing_blank.decision` is stored
  with `session resolve --trailing-blank <keep|drop>`.
* `keep`: the page stays, marked. `drop`: the page is omitted from the PDF; the
  manifest keeps it (label stable).
* Order of checks in `export`/`send`: exit 20 (alignment) before exit 21 (anomaly).

### A.8 JSON output of the v0.1 commands (DR-07)

Every object has `schema_version` (1) and `ok`. All fields below are top-level
fields next to them. `null` means "not applicable"; unknown fields must be ignored
by consumers. On failure only the envelope of 9.2 is present, and `error.details`
may carry structured data (for example `{"candidates": ["<id>", …]}` for exit 51).

**Session object** (`session`, used by several commands):

| Field | Type | Meaning |
| :--- | :--- | :--- |
| `id` | string | session ID |
| `state` | string | `open`, `merged`, `uploaded` |
| `mode` | string | `duplex` or `simplex` |
| `profile_slug` | string | profile used |
| `created_at`, `updated_at`, `expires_at` | string | RFC 3339 UTC; `expires_at = updated_at + session_ttl_hours` |
| `pass1`, `pass2` | object or null | `{ "state": "pending|running|complete|interrupted", "pages": <int> }`; `pass2` is `null` for simplex |
| `pages_front`, `pages_back` | int | $N_F$, $N_B$ (accepted pages, deleted ones included) |
| `alignment` | object | `state`, `source`, `missing_back`, `unpaired_back` as in A.2 |
| `output_pages` | int or null | $\lvert D \rvert$ after dropped pages when the alignment is resolved or not needed, else `null` |
| `flags` | array of string | any of `blank_pages` (some page flagged), `trailing_blank_pending` (policy `ask`, undecided), `surplus_back` |
| `next_action` | string | `run_pass1`, `run_pass2`, `wait` (a pass is running), `resolve_alignment`, `resolve_trailing_blank`, `export_or_send`, `check_upload`, `none` |

| Command | Success fields |
| :--- | :--- |
| `profile list` | `profiles`: array of `{slug, display_name, mode, resolution_dpi, color_mode, scanner}` |
| `profile show <slug>` | `profile`: all profile keys of ADR 0011 (no secrets exist there) |
| `scan start`, `scan pass2` | `session`; `pass` (1 or 2); `detached` (bool; with `--detach` the pass is `running` and returns at once); `exit_reason` (`complete`, `interrupted`, or `null` when detached) |
| `scan status`, `scan wait` | `session` |
| `scan cancel` | `session`; `cancelled` (bool, false if nothing was running) |
| `session list` | `sessions`: array of session objects (all states except purged) |
| `session show` | `session` |
| `session resolve` | `session` |
| `session purge` | `purged`: array of session IDs removed |
| `export` | `session_id`; `output` (the path given by the user, absolute); `pages` (int); `bytes` (int) |
| `config path` | `config`, `sessions`, `locks`, `taxonomy_cache`, `logs` (absolute paths) |

`send`, `session check`, `scanner`, `server` and `doctor` objects are defined with the
commands in v0.2.

### A.9 eSCL end of pass without job information (DR-12)

Summary; the full decision table is in ADR 0008. After `404`/`410` from
`NextDocument`, `GET ScannerStatus` is read. If the job is **not listed** (many
devices drop it), the pass is clean only if `AdfState` is `ScannerAdfEmpty` **and**
at least one page was received. With zero pages and `ScannerAdfEmpty` the result is
exit 11 (feeder empty). In every other case with missing information (no `AdfState`,
unknown value, status request failing) the pass ends with exit 12 and the pages are
kept. State names are re-checked against the ET-3750 traces in Phase 0.

### A.10 JSON output of the v0.2 part A commands

All objects carry `schema_version` and `ok` like A.8.

* `server add`: `{server: <server object>, stripped_path: string|null}`. The URL is
  reduced to its base (`/dashboard` and other web-UI paths are removed). `http://` is
  refused (exit 31); `allow_insecure_http` is set by editing the config.
* Server object: `{name, url, transport: "https"|"http", ca_file (file name only)|null, allow_insecure_http, default, token: "stored"|"missing"|"unavailable"}`.
* `server list`: `{servers: [<server object>]}`.
* `server set-token`: `{server, token: "stored"}`. `server remove`: `{removed, token_deleted, default_cleared}`.
* `server test`: `{server, url, transport, reachable: true, authenticated: true, user, server_version, api_version}` (plus a tailnet note in the human output).
* `send` and `session check`: `{session_id, server, task_id, state: "uploaded"|"confirmed", task_status: "PENDING"|"SUCCESS", document_id: int|null, purged: bool, waited: bool, pages, bytes, possible_duplicate_of: [int]}` (the last field only when confirmed; Paperless-ngx 3.x duplicates, exit code 0).
  Errors 35, 36 and 37 carry `details: {session_id, state, task_id, duplicate_of?}`.
* `scan start --send` and `scan pass2 --send`: the scan object plus `send: {...}` as above.
* `doctor`: `{checks: [{id, status: "ok"|"warn"|"fail"|"skipped", message, hint?, transport?, trust?, discovery?}], summary: {ok, warn, fail, skipped}}`.
  With a failed check the error envelope carries `details: {checks, summary}` and the
  exit code of the first failed check.

### A.11 v0.2 part B: scanners, certificates, B/W, paper size, logs

* **Discovery:** `mdns-sd`, services `_uscan._tcp` (http) and `_uscans._tcp` (https). The
  TXT keys `rs`, `UUID`, `ty`, `is`, `pdl`, `cs` give path, identity and capabilities.
  A config scanner with a `uuid` is resolved by mDNS at scan time (3 s); if nothing
  answers, the stored URL is used. The stored scheme is kept: there is no silent
  change from https to http. `--prefer-http` on `scanner add --uuid` stores the
  http endpoint on purpose.
* **Trust on first use (https scanners):** the leaf certificate is pinned by SHA-256 in
  `cert_sha256`; chain and host name are not evaluated (scanners use self-signed
  certificates), the handshake signature still is. An https scanner without a pin, or
  a changed certificate, ends with exit 31 before any request. `scanner add` and
  `scanner trust` show the fingerprint; the user confirms with `y` on a TTY or
  passes `--accept-fingerprint <sha256>`.
* `scanner discover`: `{timeout_secs, scanners: [{name, key, uuid, url, transport, http_url, https_url, model, feeder, document_formats, color_spaces}]}`;
  nothing found is exit 10 with a Local Network hint.
* `scanner info`: `{scanner: {url, transport, key, discovery: "manual"|"mdns"|"mdns-fallback-to-stored-url", uuid, model, feeder, adf_state, resolutions_dpi, color_modes, document_formats, max_region}}`.
  `--raw <dir>` writes `ScannerCapabilities.xml` and `ScannerStatus.xml` with serial numbers, UUIDs,
  URIs, addresses and comments removed (`sanitize_trace`); a document that cannot be
  sanitised is not written.
* `scanner add` and `scanner trust`: `{scanner: {name, url, transport, uuid, cert_sha256, pinned, model}}` (`trust` adds `changed`).
* **`bw`:** the scanner is asked for greyscale; Wendeblatt applies `bw_threshold`
  (default 128, 1 to 255; lighter is white) when it builds the PDF, producing a
  1-bit image. The page file in the session stays the scanner JPEG.
* **`paper_size`:** `a4` (2480 x 3508), `letter` (2550 x 3300) and `legal` (2550 x 4200)
  at 1/300 inch become the scan region, validated against the scanner capabilities;
  `adf-max` sends no region.
* **Logs:** `<log dir>/wendeblatt.log`, mode 0600, 1 MiB per file and four rotated
  files; start, finish and failure lines with the command name and exit code only, never
  paths of documents, titles, URLs or tokens (ADR 0011). `-v` also writes to stderr.
