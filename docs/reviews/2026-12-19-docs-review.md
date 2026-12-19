# Wendeblatt documentation review

**Date:** 2026-12-19
**Reviewer:** Claude (Sonnet), documentation review
**Scope:** commit `9d65528`: `docs/SPECIFICATION.md` v1.3, ADR 0001-0014, `docs/adr/README.md`, `PLAN.md`, `README.md`, `CHANGELOG.md`, `SECURITY.md`, `docs/guides/apple-developer-id.md`, checked against `docs/reviews/2026-12-19-concept-review.md`
**Status:** Complete. Clear-cut fixes applied (uncommitted). Open items below; DR-03 to DR-08 should be settled before or during v0.1.

## 1. Result in brief

* **Duplex math:** all four worked examples, AC-1, AC-2, AC-15, AC-16, the `reverse` off case and the property-test statement were checked by hand and are **correct** (section 3).
* **Coverage of CR-01 to CR-46:** every finding is addressed; none is missing (section 4).
* **Cross-references:** exit-code table (spec 9.3 vs ADR 0009), identifiers (`io.github.hendrik77.wendeblatt`, `.cli`), paths, ADR statuses, relative links: consistent. No broken links.
* **Main risk for v0.1:** the session store, state machine, JSON shapes and config/profile schema are specified only as prose or not at all (DR-03 to DR-08). Also the AC-to-phase mapping had a gap (DR-01, fixed).

## 2. Findings

| ID | Severity | Location | Finding | Action |
| :--- | :--- | :--- | :--- | :--- |
| DR-01 | Medium | Spec 14 (v0.1), PLAN v0.1/v0.2 | AC-6 (purge after task `SUCCESS`), AC-24 (upload within budget) and AC-25 (every documented exit code reachable, incl. 30-37 and 40) were scheduled in v0.1, but Paperless client and Keychain arrive in v0.2. | fixed: marked partial in v0.1 (discard/TTL purge, PDF build, codes reachable without Paperless/Keychain) and completed in v0.2, in spec and PLAN |
| DR-02 | Low | Spec 9.1 | The command tree drew `info` nested under `scanner discover`; ADR 0009 and PLAN say `scanner info <url-or-id>`. | fixed |
| DR-03 | High | Spec 5.6, 9.3, AC-17, 4 FR-1 | **`N_B = 0` is not reachable as specified.** Pass 2 on an empty ADF is exit 11 (`adf_empty`), and `export` with $N_F \neq N_B$ and no alignment is exit 20. AC-17 requires "no error, simplex export offered". There is no command to declare "this document has no back pass" or to export pass 1 alone. | open - recommendation: add `export --simplex` (or `session resolve --no-back`) that stores the alignment $M=\{1..N_F\}$ with `source = user`; state that exit 11 on pass 2 leaves the session `open` with pass 2 `pending`, not complete |
| DR-04 | High | Spec 6.1, 6.4, ADR 0004 | **Manifest and state machine are prose only.** Undefined: manifest field names and `manifest_version`; session ID format (ADR 0012 says "session IDs" with no grammar, the URL parser needs one); per-pass states (only `interrupted` and "running" appear; suggest `pending`, `running`, `complete`, `interrupted`); when `open` becomes `merged` for simplex and for equal counts (automatic on pass completion, or at first `export`/`send`/`resolve`?); the way back from `merged` to `open` when the user re-runs pass 2 after merging. | open - recommendation: before coding, add a "Session manifest" subsection (JSON example, ULID or UUIDv4 ID, pass states, transition table incl. which command causes each) to spec 6 or ADR 0004 |
| DR-05 | Medium | Spec 6.3 vs 6.4 | "Active" excludes `uploaded`, but `session check` (the only way to move `uploaded` to `confirmed` after `send --no-wait` or exit 37) takes an optional `--session` that "defaults to the single active session". With the default it can never find an `uploaded` session (exit 50). | open - recommendation: `session check` without `--session` operates on the single `uploaded` session (or all of them) |
| DR-06 | Medium | Spec 6.2, ADR 0004 item 4, AC-23 | "One active session per scanner" contradicts AC-23 ("two sessions active", exit 51) with one mock scanner, and no exit code is defined for `scan start` when an `open` (not running) session already holds the scanner. Exit 13 covers only a running pass. The per-scanner lock file path and key (profile slug? UUID? URL hash?) are not defined. | open - recommendation: enforce uniqueness only for running passes (the lock); for a leftover `open` session, `scan start` succeeds and creates a second session, so 51 stays reachable. AC-23 then needs no second scanner. Define the lock path, e.g. `Caches/<id>/locks/<sha256(scanner-key)>.lock` |
| DR-07 | High | Spec 9.2, ADR 0009, AC-25 | **JSON shapes per command are undefined**; only the envelope (`schema_version`, `ok`, `error`) exists. Launcher scripts and the contract test need field names for at least `scan start/pass2/status/wait` (session ID, pass state, page counts $N_F$/$N_B$, alignment state, next action), `session list/show`, `profile list/show`, `export` (output path, page count), `send` (task ID, document ID), `config path`. | open - recommendation: add a table of top-level fields per command to spec 9.2 before v0.1 freezes the CLI; v0.1 commands first (`profile`, `scan`, `session`, `export`, `config path`) |
| DR-08 | High | Spec FR-6, ADR 0011 | **Config and profile schema are lists of concepts, not keys.** Named keys exist only for `reverse_back_order`, `rotate_back_180`, `trailing_blank_back`, `session_ttl_hours`, `allow_insecure_http`, `ca_file`, `default_server`, `slug`, `display_name`. Missing: keys and value sets for resolution, colour mode, duplex/simplex, blank threshold (range, unit), scanner reference and pin (UUID/URL/fingerprint), default tags (IDs or names), server `name` charset (also used in the Keychain account `paperless:<name>`), table layout (`[[profiles]]`, `[[servers]]`, `[[scanners]]`?). | open - recommendation: add a commented example `config.toml` and a key table to ADR 0011 and have a test parse it |
| DR-09 | Medium | Spec 4 FR-3, 5.4, AC-16 | Trailing-blank policy scope: "back page of the last sheet in $D$" does not exist in the 5/4 default case (sheet 5 has no back) and is the unpaired surplus back in AC-16. With `drop` it could drop the surplus back that AC-16 says must not be dropped. Also the precedence of exit 21 vs 20 is unstated. | open - recommendation: define the policy as applying only when the last sheet has a back that came from a *paired* sheet; surplus backs are never dropped; exit 20 takes precedence over 21 |
| DR-10 | Medium | Spec 5.6, 9.1 | Restart rules are ambiguous: `scan start --session <id>` "restarts pass 1 of an interrupted session", 5.6 says restart needs `--force` "after confirmation". Not stated: restarting an interrupted pass 2 (`scan pass2` again, with or without `--force`?), restarting a *completed* pass, and non-TTY behaviour without `--force`. | open - recommendation: restart of `interrupted` needs no flag; discarding a `complete` pass needs `--force`; non-TTY without `--force` exits 53 |
| DR-11 | Medium | Spec 13.1 | Several Musts have no acceptance criterion although 13.1 says every Must maps to one: FR-4 preview (thumbnails, rotate, delete), simplex quick mode (only partly AC-17), mDNS discovery and capability-driven parameters (FR-1), `server test` distinct messages (only AC-7 partly), multiple servers. The header sentence is also loose: AC-5/9/21/24 map to NFR sections, not Musts. | open - recommendation: add AC-26 to AC-30 (simplex run; capability-driven options; `server test` messages; multi-server selection; GUI preview rotate/delete in v0.3) and reword the header to "Must or NFR" |
| DR-12 | Medium | Spec 7.2, ADR 0008 | End-of-pass rule needs `JobState` after the job ended. Many devices drop the job from `ScannerStatus` once `NextDocument` returns 404. Fallback for "job info missing" is not defined (treat as clean if `AdfState` is `ScannerAdfEmpty`? as fault?). State names (`ScannerAdfHatchOpen` vs `ScannerAdfDoorOpen`, `ScannerAdfDuplexPageTooShort/Long`) are marked "check in Phase 0" but only partly. | open - recommendation: record in the Phase 0 trace, decide the fallback before v0.1 mock scripts are written; default: no job info plus `ScannerAdfEmpty` is clean, anything else is exit 12 |
| DR-13 | Low | Spec 9.1/9.3 | `server add` with an `http://` URL "refuses and prints this hint" but the exit code is not given (31 fits, 60 or 2 are alternatives). Same for an unknown scanner pin change (TOFU mismatch): exit 31 or 10? | open - recommendation: 31 for both |
| DR-14 | Low | Spec 7.2 / 9.3 | Exit 12 applies to "aborted job during a pass"; exit 15 to cancellation. A scanner-side cancel (button on the device) yields `Canceled`; spec maps it to 12, which may surprise. | open - recommendation: keep, but document in ADR 0008 |
| DR-15 | Low | ADR 0008 item 7 vs spec 10.8 | The pixel cap (150 Mpx) allows a decoded page of about 450 MB (RGB), more than the 300 MB RSS budget. Fine for caps because only thumbnails are decoded at reduced scale; the cap and the "never decode full page" rule must be linked in code and tests. | open - recommendation: add a sentence to ADR 0008/0007 |
| DR-16 | Low | ADR 0008 item 1 | "eSCL over USB is not exposed to third-party apps on macOS" was stated as fact; the concept review had it as medium-high confidence. | fixed: reworded as "to our knowledge, not verified" |
| DR-17 | Low | Spec 2 item 5, 8 | Paperless API version: "5" is an assumption (lowest version needed may differ, and newer 2.x releases support higher versions). Already marked "to be verified"; also note that pinning below the server's maximum is deliberate and safe. | open - recommendation: no change now; confirm in the Phase 0 contract test |
| DR-18 | Low | PLAN, ADR README | PLAN v1.0 said "Threat model in `SECURITY.md`" (it is ADR 0014 now) and "Homebrew tap (if decided at G1)" (ADR 0006 decides it); "Deferred" listed German UI while spec makes it a Should; ADR README "Related findings" omitted several CR IDs listed in the ADR headers. | fixed |
| DR-19 | Low | ADR 0009 | "25 exit codes" counted non-zero codes only (the table has 26 rows). | fixed: "25 non-zero exit codes" |
| DR-20 | Low | CHANGELOG | The documentation review report was not listed. | fixed |
| DR-21 | Info | Spec 10.10, PLAN v0.1, apple-developer-id guide | `CONTRIBUTING.md` and `rust-toolchain.toml` are referenced as existing deliverables but do not exist yet (planned for v0.1). The guide says the Team ID "will appear in `CONTRIBUTING.md`". | open - recommendation: create both in the first v0.1 commit |
| DR-22 | Info | ADR 0001 | "Re-run the survey at gate G2" appears only in ADR 0001, not in PLAN G2. | open - recommendation: add one line to PLAN gate G2 |

## 3. Duplex and mismatch math (hand verification)

Definitions as in spec 5.3: $T=\max(N_F,N_B)$, fronts go to sheets not in $P$, $S$ = sheets not in $M$ (ascending), `reverse` on: $B_j \to s_{N_B+1-j}$.

* **AC-1** (5 sheets, backs arrive 10,8,6,4,2): $B_1=10$ is the back of sheet 5; $D = [1,2,\dots,10]$. Correct.
* **Equal, reverse on:** $D=[F_1,B_n,F_2,B_{n-1},\dots,F_n,B_1]$; $n=1$ gives $[F_1,B_1]$. Correct.
* **5/4 default** ($M=\{5\}$, $S=[1,2,3,4]$): $B_1\to4$, $B_2\to3$, $B_3\to2$, $B_4\to1$, so $D=[F_1,B_4,F_2,B_3,F_3,B_2,F_4,B_1,F_5]$, 9 pages. Matches the table and AC-2.
* **5/4 user $M=\{2\}$** ($S=[1,3,4,5]$): $B_1\to5$, $B_2\to4$, $B_3\to3$, $B_4\to1$; sheet 1: $F_1,B_4$; sheet 2: $F_2$; sheet 3: $F_3,B_3$; sheet 4: $F_4,B_2$; sheet 5: $F_5,B_1$. Matches AC-15.
* **3/4 default** ($T=4$, $P=\{4\}$, $S=[1,2,3,4]$): $B_j\to5-j$; $D=[F_1,B_4,F_2,B_3,F_3,B_2,B_1]$, 7 pages. Matches AC-16 and the table ("$B_j$ is the back of sheet $5-j$").
* **reverse off, 5/4 default:** $B_j\to s_j$; $D=[F_1,B_1,\dots,F_4,B_4,F_5]$. Correct.
* **Totality and size:** $|M|=T-N_B$, $|P|=T-N_F$, at most one non-empty; $|D|=N_F+N_B$. Correct. $N_B=0$: $M=\{1..N_F\}$ gives $D=F$, consistent with 5.6 (but see DR-03 for how a user reaches it).
* **Property test** "with $N_F=N_B$, reversing $B$ under `reverse` on equals `reverse` off": correct.
* **Image math:** A4 at 600 dpi RGB is $4961\times7016\times3\approx104$ MB, as stated in ADR 0007.

## 4. Coverage of CR-01 to CR-46

All 46 are addressed. Mapping of the less obvious ones:

| CR | Where |
| :--- | :--- |
| 05 | Spec FR-3 (limitation, Should heuristics), exit 21 |
| 07 | Spec 5.1, FR-6 (preset, calibration run), ADR 0007 |
| 08 | Spec 5.4, FR-3 |
| 09 | Spec 13 (AC-9 defined; mapping gaps in DR-11) |
| 15 | Spec 10.3, 9.3 (exit 10 hint), `doctor`, ADR 0006/0005 bundle keys, Phase 0 |
| 20 | Spec 6.1, 6.4, ADR 0004 |
| 23 | Spec 9.1 |
| 31 | Spec FR-5 (Deferred, atomic rename noted) |
| 33, 34 | PLAN phases, ADR 0005 |
| 41 | Spec 2 item 1, ADR 0006 |
| 42 | Spec FR-1 Deferred, 5.6 |
| 43 to 46 | ADR statuses at G1, ADR 0001 to 0003 revised |

No finding is missing. Partial: CR-15 asks to "detect the pattern" of Local Network denial; the spec only says exit 10 "may be Local Network denial; hint printed" (acceptable).

## 5. Fixes made (uncommitted)

* `docs/SPECIFICATION.md`: command tree (`scanner info` no longer nested); roadmap notes for partial AC-6/24/25 in v0.1 and completion in v0.2.
* `PLAN.md`: same AC notes; threat-model wording; Homebrew tap reference to ADR 0006; German UI wording in "Deferred".
* `docs/adr/0008-scanner-protocol-scope-and-escl-semantics.md`: USB claim softened.
* `docs/adr/0009-cli-contract.md`: "25 non-zero exit codes".
* `docs/adr/README.md`: "Related findings" synchronised with ADR headers.
* `CHANGELOG.md`: this report listed.
