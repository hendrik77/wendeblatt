# Code review: Wendeblatt v0.1 implementation

| | |
| :--- | :--- |
| **Date** | 2026-12-19 |
| **Reviewer** | Claude (Sonnet), independent code review (did not write the code) |
| **Scope** | `git diff 7b96df9..HEAD -- crates apps Cargo.toml deny.toml .github rust-toolchain.toml` (branch `claude/brave-albattani-olz5rx`, reviewed at `993839f`, 54 files, about 13,100 lines) |
| **Requirements** | `docs/SPECIFICATION.md` v1.5 (sections 5 to 10, Appendix A), ADR 0004, 0007, 0008, 0009, 0011, 0013, 0014 |
| **Status** | Complete; all findings resolved, see section 5. Source code was not modified by the reviewer. 12 findings plus 3 test-quality notes (1 High, 4 Medium, 7 Low). No Critical finding. |

## 1. Summary

The core is in good shape. Interleaving matches spec 5.2 and 5.3 (worked examples, both `reverse` modes, proptests for the
spec's invariants), the manifest state machine is a pure, well-tested implementation of A.3, atomic writes and file modes
are applied correctly, the eSCL client refuses redirects, ignores proxies, checks the job `Location` origin, caps body
sizes and refuses DOCTYPE, and the end-of-pass rule follows the ADR 0008 table. I found no panic path reachable from
untrusted scanner input. Quality commands: `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace` (all
pass), `cargo deny check` (ok), `cargo audit` (no vulnerabilities, exit 0) and `cargo +1.89 check` (MSRV) are all clean.

The problems are concentrated in the pass worker's failure handling and in a few places where the implementation deviates
from the contract. All items marked CONFIRMED were reproduced with the real binary and the mock scanner (scratch
experiments and a temporary test, both removed).

Most important:

1. **CRV-01 (High): a restart discards the old pages before the scanner has accepted a job.** `scan start --force` on a
   complete pass 1 with an unreachable scanner or an empty feeder destroyed all five scanned pages. Reproduced.
2. **CRV-02 (Medium): the pixel limit of 150 Mpx contradicts the 300 MB budget.** A 2.2 MB JPEG of 12000 x 12000 px made
   blank detection peak at 570 MB RSS. A misbehaving scanner can exhaust memory.
3. **CRV-03 (Medium): `scan cancel` signals whatever PID is in the lock file.** The PID survives a SIGKILL and is not
   verified. Reproduced: an unrelated process was terminated.
4. **CRV-04 and CRV-05 (Medium): error paths of a detached or failed pass lose information or leave the scanner busy.**
   A first-page fault in a detached pass purges the session so that `scan wait` answers exit 50, and non-cancel errors
   never `DELETE` the eSCL job.

Note on repository hygiene: commit `d492635` (made by another actor during this review) accidentally contains my
temporary reproducer `apps/wendeblatt-cli/tests/zz_review_tmp.rs`. The file is deleted in the working tree; remove it
from history with a normal `git rm` commit.

## 2. Findings

Severity: Critical (exploitable or data destroying in normal use), High (data loss or security weakness with a plausible
trigger), Medium (wrong behaviour or resource exhaustion under realistic conditions), Low (edge case, hardening, contract
deviation with a workaround).

| ID | Sev | Location | Finding | Failure scenario | Recommendation | Verdict |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| CRV-01 | High | `apps/wendeblatt-cli/src/pass.rs:208` (`begin_pass`) before `:219` (`start_pass`); `session/store.rs` `begin_pass` (deletes `passN/`); `session/manifest.rs` `begin_pass` | `begin_pass` persists the restart (pages cleared, pass `running`, session back to `open`, alignment and trailing decision cleared) and `SessionGuard::begin_pass` deletes the old page directory **before** the scanner has accepted a job. If job creation then fails (exit 10, 11, 13, 14, 60) the pass goes to `pending`/`interrupted` and the old pages are gone. A.3 P6 literally says "old pages of a discarded attempt stay discarded", but it was written for a failed fresh start, not for a user who confirmed a restart of a good pass. The same ordering also drops a stored `--no-back` alignment when a later `scan pass2` fails (S3 applied to an attempt that never started). | User runs `scan start --session ID --force` to redo pass 1 with the scanner switched off, the wrong `--scanner`, or an empty feeder. Reproduced: session with 5 complete front pages, `--force` against `http://127.0.0.1:9/eSCL` gives exit 10 and the session now shows `pages_front: 0`, pass 1 `pending`. The 5 scanned originals may already be back in the tray, so the work is lost. | Make the restart two-phase: validate, create the job (capabilities and `POST ScanJobs` succeed), and only then apply `begin_pass` and delete the old pages; or stage the old pages in `passN.old/` and delete them after the first new page is stored. Add a test for "restart fails, old pass intact". Amend A.3 P6 to say what is kept. | CONFIRMED |
| CRV-02 | Medium | `crates/wendeblatt-core/src/limits.rs:27` (`max_pixels` 150 M), `blank.rs:135` (`image::load_from_memory_with_format`), `session/store.rs` `add_page` | Page analysis fully decodes every JPEG (RGB, then a luma copy) after checking only `width * height <= max_pixels`. The default limit allows 150 Mpx, which needs 450 MB for RGB plus 150 MB for luma, against the 300 MB budget of spec 10.8 and the "one decoded page" rule. `max_pixels` may even be raised to 600 M in config. Decoding cannot be interrupted by a signal and is not time bounded. | Hostile or faulty scanner (or any host that wins the HTTP race on a LAN, plain HTTP) sends a 2 MB all-white 12000 x 12000 JPEG. Measured: 570 MB peak RSS and 27 s in a debug build for one page; 500 such pages are allowed per pass. Linux OOM kill of the worker, or memory pressure on a MacBook. | Lower the default `max_pixels` to what real scans need (A4 at 600 dpi colour is 35 Mpx; 64 Mpx is generous) and the validated maximum accordingly; decode with DCT scaling (1/8) or row-wise so memory stays below the budget; decode greyscale directly. Add a test that sends a limit-sized page and asserts RSS. | CONFIRMED |
| CRV-03 | Medium | `apps/wendeblatt-cli/src/cmd/scan.rs:272` (`read_holder_pid`) and `:305` (`kill`); `session/store.rs` `write_pid`, `Drop` | `scan cancel` sends SIGTERM to the PID found in the `lock` file whenever the manifest says `running` and the lock is held by anyone. The PID is neither verified (process start time, executable, process group) nor guaranteed fresh: it stays in the file after a SIGKILL of the worker, and a lock holder that does not call `write_pid` (housekeeping, a starting worker between `try_lock` and `write_pid` in `open_locked`) leaves the stale number in place. | Worker SIGKILLed (file keeps its PID, confirmed: file still contains the dead PID). The number is reused by an unrelated process. In the short window where another command holds the lock before recovery completes, `scan cancel` signals the unrelated process. Reproduced by holding the lock from another process with a victim PID in the file: the victim was terminated. The window is narrow, the consequence (SIGTERM to an arbitrary same-user process) is not. | Write the PID before releasing control in `open_locked`/housekeeping paths, truncate the file when the lock is taken, and record `pid` plus process start time (or a random token the worker also publishes in the manifest); before `kill`, verify the process (`/proc/<pid>/stat` start time on Linux, `proc_pidinfo` on macOS, or compare with the token). Prefer signalling via the process that holds the OFD lock. | CONFIRMED (mechanism); window is narrow |
| CRV-04 | Medium | `apps/wendeblatt-cli/src/pass.rs:89` (`created && pages == 0` purge) and `cmd/worker.rs`, `cmd/scan.rs` (`wait`) | In a detached pass the handshake is sent once the job is accepted. If the very first page then fails (jam at page 1, oversized or malformed first page, scanner drops), `fail()` purges the brand-new session. The error code and message are lost: `scan wait --session ID` answers exit 50 `session not found`, not 12 or 14. | `scan start --detach` prints a session ID and succeeds; the first sheet jams. A launcher that calls `scan wait --session ID` gets "session not found" and cannot tell a jam from a bug. Reproduced (exit 50). The foreground path is fine because the error is returned directly. | After the handshake never purge: keep the empty session in `interrupted`/`pending` with `last_error` (housekeeping removes it at the TTL), or persist a tombstone so `wait` can report the stored error. Add a test "detached, jam at page 1". | CONFIRMED |
| CRV-05 | Medium | `apps/wendeblatt-cli/src/pass.rs:246-251` (error branch of the page loop), `escl/mod.rs` (`EsclJob` has no `Drop`) | The eSCL job is deleted (`DELETE {job}`) only for `Cancelled` and for an `add_page` failure. Protocol errors, limit errors, timeouts and the pass-limit error leave the job running on the scanner; so do SIGHUP, the second SIGINT (`process::exit(130)`) and SIGKILL. | A page that exceeds `max_page_bytes`, or the page-limit error, ends the pass with exit 14 but the scanner keeps feeding sheets into its output tray and stays busy for other clients (and for the user's retry: exit 13). Reproduced with `max_pages_per_pass = 2`: exit 14, `DELETE` count 0. | Cancel the job in every error exit of the loop (best effort, short timeout) and on `Drop` of the job; handle SIGHUP like SIGTERM. | CONFIRMED |
| CRV-06 | Low | `escl/mod.rs:536` (`poll`) | The page-limit check runs before the end-of-job check, so a pass with exactly `max_pages_per_pass` pages fails with exit 14 instead of ending cleanly (one more `NextDocument` would have returned 404). | `max_pages_per_pass = 2` and a two-sheet pass gives exit 14 with the valid pages kept. At the default of 500, a 500-page pass is rejected. | Check the limit when a 200 page would be added (`pages + 1 > max`), not before asking. | CONFIRMED |
| CRV-07 | Low | `apps/wendeblatt-cli/src/pass.rs:184` (scanner lock before session lock) | Lock order differs from the contract. A.5 and P7 say a start or restart on a **running** pass exits 52, but the scanner lock is taken first, so the answer is 13 (`scanner_busy`). Callers keyed on 52 (wait, then retry) behave differently from callers keyed on 13. | Detached pass running on session S; `scan start --session S` and `scan pass2 --session S` both exit 13. Reproduced. | If the target session is known, check the session lock (or `has_running_pass`) first and return 52; keep 13 for a different session on the same scanner. Add a test for A.5. | CONFIRMED |
| CRV-08 | Low | `escl/xml.rs:238`, `:324` (`expected ScannerCapabilities, got {name}`) | The only device-controlled string that reaches human output without `sanitise` is the XML root element name (truncated to 40 chars, control characters kept). In human mode it is written to stderr. | A rogue device on the LAN names the root element `<A ESC ]0;...BEL>`: the terminal title (or other escape sequences) is set by data from the network. Reproduced with the mock. JSON mode escapes it. | Pass every device string through `sanitise` (ASCII alphanumerics only) or `escape_default`; also for `make_and_model` before it is ever printed. | CONFIRMED |
| CRV-09 | Low | `apps/wendeblatt-cli/src/cmd/export.rs:25` (`private = false`), `pdf.rs` `export_session_pdf` | `export` creates the confidential PDF with the umask (typically 0644) and silently replaces an existing file (`rename`). A test asserts the umask behaviour as intended. The spec's 10.4 stresses 0600 for local data; `send` will use 0600 (A.3). | Export to a shared folder or `~/Documents` leaves a world-readable copy of a confidential document; `-o` on an existing file overwrites it without a prompt or flag. | Default to 0600 and offer `--mode`/umask opt-out, or document the decision in ADR 0014; refuse an existing target without `--force` (or ask on a TTY). | CONFIRMED (documented decision, weakly justified) |
| CRV-10 | Low | `session/fsutil.rs:25` (`create_private_dir`) | `create_private_dir` forces mode 0700 on an existing directory and follows symlinks. `WENDEBLATT_HOME` (and the root and `sessions`/`locks` subdirectories) are not checked for ownership or for being a symlink. | `WENDEBLATT_HOME=/some/shared/dir` or a typo pointing to `$HOME` silently chmods that directory to 0700 on the first command. Reproduced: a 0755 directory became 0700. Not exploitable without write access to the store, so Low. | Create new directories with 0700, but only verify (and refuse) loose modes or foreign owners on existing ones; use `symlink_metadata` and refuse symlinks. | CONFIRMED |
| CRV-11 | Low | `session/store.rs:194` (`create_session`) vs `housekeeping` | `create_session` creates the directory and only then opens and locks `lock`. A concurrent command's housekeeping can open and lock the same file in between; the creator then gets `SessionBusy` (exit 52) on a brand-new session. | A launcher polling `scan status` while `scan start` creates a session fails sporadically with 52. A 6-way parallel `session list` loop against 80 starts did not trigger it (window is microseconds). | Create the session in `sessions/.new-<rand>/` and rename after the manifest is written, or retry `try_lock` once, or let housekeeping skip directories without a manifest younger than a few seconds before locking. | PLAUSIBLE |
| CRV-12 | Low | `escl/mod.rs` `poll` (`NextDocument` GET with `page_timeout + 5 s`), `cmd/scan.rs:316` (30 s cancel wait) | Cancellation relies on the `DELETE` making the blocked `NextDocument` return. The mock does that (SIGTERM exit in 19 ms), but a device that keeps the request open until the sheet is scanned would delay the worker for up to 95 s, while `scan cancel` gives up after 30 s with exit 52. Also a manifest/disk divergence: `write_atomic` returns an error if the post-rename directory `fsync` fails, after the new file is already in place, and `SessionGuard::update` then rolls the in-memory copy back (docs promise "both unchanged"). | Real ET-3750 behaviour is a Phase 0 fixture. The fsync case needs a failing filesystem. | Measure on the device; if needed use a second connection with short read timeouts and poll the cancel flag. Treat a failed directory `fsync` after a successful rename as success with a warning. | PLAUSIBLE |

### Test quality notes (priority 4)

| ID | Sev | Location | Note |
| :--- | :--- | :--- | :--- |
| CRV-T1 | Low | `tests/acceptance.rs:349` (`a_scanner_locked_by_another_pass_is_exit_13`) | AC-23 says "second `scan start` while a pass runs on the same scanner gives exit 13". The test holds the scanner lock from the test process, so no real running pass is involved and "no session state corrupted" is not asserted. A real two-process version works (verified manually) and should replace it. |
| CRV-T2 | Low | `crates/wendeblatt-core/tests/memory_budget.rs` | The AC-24 test measures only `PdfBuilder` with one in-memory JPEG; peak RSS (`VmHWM`) already includes the 8.7 MB source buffers, so "growth" is close to zero by construction. The real pipeline (receive, `add_page` decode, `write_layout_pdf` for 100 pages) is not measured, which is why CRV-02 went unnoticed. Add a process-level test with 100 pages from the mock, sampling the child's RSS. |
| CRV-T3 | Low | `tests/acceptance.rs` (various) | Missing negative tests that would have caught findings above: restart that fails at job creation (CRV-01), detached pass with a first-page fault (CRV-04), pass of exactly `max_pages_per_pass` (CRV-06), `DELETE` on protocol error (CRV-05), A.5 exit 52 on a running pass (CRV-07), non-JPEG first page, stale PID content. Timing: `detach_returns_at_once` asserts `< 700 ms` wall clock including process spawn in a debug build; this will be flaky on a loaded CI runner (macOS in particular). |

The AC-1, AC-2, AC-3, AC-17 and AC-23 tests do verify what they claim (they run the real binary, check exit codes, session
states and the page order of the produced PDF by reading the image widths from the PDF), apart from the two gaps above.

## 3. Checked and found fine

Correctness
* Interleaving (`interleave.rs`): total function; `reverse` on/off, M and P sets, the worked examples of 5.3 (5/5, 5/4
  default, 5/4 with M={2}, 3/4 default), `reverse` off 5/4, n = 1, N_B = 0, N_F = 0; `validate` rejects wrong size,
  duplicates, out-of-range and wrong-kind sets before any allocation; proptests cover "every page exactly once", ordering
  invariants, sheet structure and the reverse/forward equivalence.
* State machine (`manifest.rs`) against A.3: P1 to P7, S0 to S7, restart rules of A.5 (`force`, interrupted without flag,
  running gives busy), `evaluate()` (S1) incl. a stored alignment surviving, `--no-back` preconditions of A.6, trailing
  blank rules of A.7 (only the paired last back, flagged, order exit 20 before 21), `check_invariants` on load.
* Atomic writes: temp file with `create_new` and mode 0600, `fsync`, `rename`, directory `fsync`; temp names random;
  file-before-manifest order in `add_page` (a crash leaves an unlisted page, never a listed missing page); stray-file
  cleanup only under the session lock and only for temp names and unlisted page files.
* Stale-lock recovery: advisory `flock` is released by the OS on SIGKILL; `load_checked` and `open_locked` mark the
  pass `interrupted` (verified, also AC-22 test). Housekeeping skips locked sessions, so it cannot touch a running
  session; TTL purge uses `updated_at` that every page refreshes; unreadable manifests are kept until the TTL; orphan
  directories get a one hour grace.
* `--detach`: the worker is re-executed with `--json __worker`, own process group, stdin null; parent waits for one
  handshake line; failure before the pass is returned synchronously with the right exit code; the worker is silent
  afterwards (broken pipe cannot panic; Rust ignores SIGPIPE and output errors are discarded).
* Signals: first SIGINT/SIGTERM cancels the job from a watcher thread and exits 15 with pages kept, a signal before
  `arm` is honoured, a second signal exits at once (recovered as stale).
* Exit codes: `ExitCode` table matches 9.3 (names and numbers), `Error::Image` maps to 14, `ScannerError` to 10 to 15 and
  60, newer `manifest_version` to 53, clap errors to 2 (also as JSON), `--json` stdout is one object (AC-25 test).
* eSCL end-of-pass: `decide_end` implements the ADR 0008 table, including "not listed" fallbacks (A.9), job matching by
  last path segment (not prefix), `Aborted`/`Canceled`/jam states give exit 12, `Processing` retries are time bounded.

Security
* Permissions: directories 0700 and files 0600 are applied explicitly (not only via the mode argument), independent of
  umask; verified on a real run (`home`, `sessions/<id>`, `pass1`, `lock`, `manifest.json`, pages).
* Path traversal: `SessionId` is the only way from text to a directory name, strict grammar, also on deserialization
  and in clap (`../etc` gives exit 2); `session_dir` never joins unvalidated text; manifest ID must equal the directory.
  Config names, slugs and URLs are validated; no config value is used as a file path in v0.1 except `ca_file` (v0.2).
* Symlinks and temp files: temp files use `O_EXCL` with a random suffix, final names are installed by `rename` (replaces
  a symlink, never writes through it); export output follows the same rule.
* eSCL client: no redirects (`max_redirects(0)`), no environment proxy, HTTP only (https refused until pinning), bodies
  bounded by `Limits` while reading (not by `Content-Length`), per-request and per-page timeouts, `503` retries bounded,
  `Location` origin check incl. userinfo trick (`host:port@evil`), no credentials in URLs, response status mapping
  without trusting free text.
* XML: DOCTYPE refused, only predefined entities and character references, depth and node caps, size cap, namespace
  prefixes ignored, root element checked. JPEG header parser: bounds-checked slicing, rejects arithmetic, lossless,
  12 bit, CMYK, zero dimensions, missing EOI; pixel counts in `u64`; no arithmetic overflow in PDF page sizes (dpi
  range checked, `f32` math); no panics found in `jpeg.rs`, `xml.rs`, `blank.rs` on malformed input.
* Log hygiene: `tracing` calls contain only session ID, pass number and page count; errors carry no tokens, titles or
  foreign paths (`Corrupt` shows a path relative to the store); `Secret` has no `Serialize` and a redacting `Debug`.
* Supply chain: workflow actions pinned by SHA, Dependabot for cargo and actions, `unsafe_code = forbid`, `cargo deny`
  policy (advisories, licences, bans, sources) and `cargo audit` clean, MSRV 1.89 builds.

## 4. Commands run

| Command | Result |
| :--- | :--- |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | all suites pass |
| `cargo deny check` | advisories, bans, licences, sources ok |
| `cargo audit` | 166 dependencies scanned, no vulnerabilities (exit 0) |
| `cargo +1.89 check --workspace --all-targets --locked` | ok (MSRV claim holds) |
| `cargo clippy --workspace -- -W clippy::unwrap_used -W clippy::expect_used -W clippy::panic -W clippy::indexing_slicing` | no `unwrap`, `expect` or `panic` in non-test code; indexing sites on untrusted data (JPEG, XML, blank) inspected and guarded |

Reproducers (all removed; nothing in the source tree was changed): CLI runs against the standalone mock scanner for
CRV-01, 03, 07, 10, 11; a temporary integration test for CRV-04, 05, 06, 08, 12 and a 12000 x 12000 JPEG for CRV-02.

## 5. Resolution (developer, 2026-12-19)

Every CONFIRMED finding got a failing regression test first (checked against the old code), then the fix. Commits are on
branch `claude/brave-albattani-olz5rx`. Quality commands after the last commit: `cargo fmt --all --check`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo test --workspace` (three runs, 240 tests, no flake),
`cargo check --workspace --target aarch64-apple-darwin`, `cargo deny check`, `cargo audit`,
`cargo +1.89 check --workspace --all-targets --locked`: all clean.

| ID | Resolution | Commit | Decision and notes |
| :--- | :--- | :--- | :--- |
| CRV-01 | Fixed | `b6d14fc` | Not "create job first" but a stronger rule: a restart sets the old pages aside (`passN.old/`) and remembers the manifest; they are deleted when the first new page is stored. Any failure or cancel before that restores the session exactly (also covers an empty feeder reported after job creation, a jam at page 1, and the dropped `--no-back` alignment). A.3 P6 and ADR 0004 item 11 amended. Tests: `a_restart_that_fails_at_job_creation_keeps_the_old_pages`, `a_failed_pass_2_start_keeps_a_stored_no_back_alignment`, core `restart_sets_old_pages_aside_and_restores_them_on_failure`. |
| CRV-02 | Fixed | `14aa2c8` | Dependency-light option: `jpeg-decoder` (no default features) with DCT scaling replaces the full `image` decode (and `image` becomes dev-only), so the release tree has one decoder crate fewer. Default `max_pixels` 64 Mpx (A4 at 600 dpi colour 35 Mpx allowed), ceiling 150 Mpx. Measured peak for a limit-sized page: about 22 MiB (570 MB before). Progressive JPEGs keep all coefficients, so above 16 Mpx they are refused (exit 14). ADR 0008, 0011, spec 10.8 amended. Test: `memory_pipeline.rs`. |
| CRV-03 | Fixed | `7746c10` | Chosen design: no PID signalling at all. `scan cancel` creates `<session>/cancel`; the worker clears leftovers at start and watches it (100 ms). Needs no `/proc`, `libproc` or `unsafe`; the CLI's `nix` dependency is gone. ADR 0004 item 13, spec A.4, ADR 0009. Test: `scan_cancel_does_not_signal_the_pid_found_in_the_lock_file` (victim process survives), `a_stale_cancel_request_does_not_cancel_the_next_pass`. |
| CRV-04 | Fixed | `b6d14fc`, `9f39878` | A detached worker keeps a zero-page session after the handshake; `scan wait` returns 12/14/15. Foreground runs still remove an empty new session. `9f39878` makes "new state + `last_error`" one manifest write (an intermittent `wait` result was found while testing). Test: `wait_reports_a_jam_at_page_1_of_a_detached_pass_with_exit_12`. |
| CRV-05 | Fixed | `e17c2a9` | `Drop` guard on the eSCL job (best-effort `DELETE`, 5 s) unless the job ended cleanly or was cancelled; SIGHUP handled like SIGTERM. SIGKILL cannot be handled (documented in ADR 0008). Tests in `escl_client.rs` and `a_pass_that_exceeds_the_page_limit_releases_the_scanner_job`, `sighup_cancels_the_job_like_sigterm`. |
| CRV-06 | Fixed | `e17c2a9` | Limit checked when a page arrives. Tests: `a_pass_of_exactly_the_page_limit_is_clean` (client) and `a_pass_of_exactly_max_pages_per_pass_is_clean` (CLI). |
| CRV-07 | Fixed | `b6d14fc` | Session lock before scanner lock for an existing session; exit 13 stays for a different session. Spec A.4 lock order. Test: `start_and_pass2_on_a_running_session_are_exit_52_not_13`. |
| CRV-08 | Fixed | `30d3cb4` | `wendeblatt_core::text::printable` (control and bidi characters replaced, length capped) applied to XML protocol errors, make and model, document formats, HTTP client errors and again in `From<ScannerError> for CliError`. Tests: `hostile_root_element_names_are_neutralised_in_messages`, `make_and_model_is_printable_and_short`. |
| CRV-09 | Fixed | `870bdb5` | Decision: 0600 by default (the document is confidential, spec 10.4), no opt-out flag (the user can `chmod`); existing target refused (exit 2) unless `--force`. Spec 9.1 and 10.4 amended; the old test that asserted the umask was replaced. |
| CRV-10 | Fixed | `3ad8c08` | New directories exactly 0700; existing ones are never chmod'ed and are refused (exit 60) if symlink, foreign owner or group/other-writable. Mode 0755 of a user-chosen directory is accepted unchanged (inner session data stays 0700/0600). Spec 10.4, ADR 0004 item 12. |
| CRV-11 | Fixed (reproduced) | `698c472` | Reproduced reliably with three concurrent housekeeping loops (the review's single loop never hit the window). Sessions are built in `sessions/.new-<id>/` and renamed last; stale staging directories are removed after the one hour grace. ADR 0004 item 14. |
| CRV-12 | Half fixed, half decision | `0cd9bd4` | Failed directory `fsync` after a successful rename is now a logged warning (unit test with an injected failing sync). Cancel latency on a device that ignores `DELETE` is **a decision**: re-asking `NextDocument` on a second connection could swallow a sheet, so the client keeps relying on `DELETE`; `scan cancel` waits up to 100 s (was 30 s); the question is a Phase 0 item (spec 16, ADR 0008). |
| CRV-T1 | Fixed | `5b4f725` | AC-23 test runs a real detached pass and checks no second session or job, and that the running pass completes. |
| CRV-T2 | Fixed | `14aa2c8` | `memory_pipeline.rs`: limit-sized page and 100 A4 pages through `add_page` (blank detection) and PDF export, peak RSS via `VmHWM` with `clear_refs` reset. In-process rather than a child-process sampler; it covers the same code path. |
| CRV-T3 | Fixed | with each fix, `5b4f725` | Failure-path tests: failed restart, jam at page 1 (detached), exact page limit, `DELETE` on protocol error, exit 52, non-JPEG first page, stale PID content, stale cancel file. The `< 700 ms` assertion was removed (structural check instead). |

Repository hygiene: `apps/wendeblatt-cli/tests/zz_review_tmp.rs` was already removed from the tree by `e31dbf0`; it remains in
the history of `d492635` only.
