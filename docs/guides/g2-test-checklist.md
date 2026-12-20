# G2 hardware test checklist (v0.2)

Purpose: confirm on the real scanner, a real Paperless-ngx server and a real Mac what the
mocks can only simulate. Install first ("Install from source on macOS" in the README).
Use placeholders in anything you paste back: `<scanner-ip>`, `<paperless-host>`,
`<token>`. Do not paste tokens, serial numbers or real host names into the repository.

Tick the boxes, note results in the last section, and attach the recorded eSCL
traces (they are sanitised by `--raw`; look through them anyway before sharing).

## Phase 0: scanner facts

- [ ] `wendeblatt scanner discover` lists the scanner (name, URL, https or http).
- [ ] `wendeblatt scanner info <name-or-url>` shows model, ADF, resolutions, formats.
- [ ] Record the eSCL traces for the specification:
      `wendeblatt scanner info <name-or-url> --raw ~/wendeblatt-trace`
      (capabilities and status, with identifiers redacted). Also record, with `-vv`
      and the log file, a full ADF job, an empty ADF at start, a cancel and a jam.
- [ ] Is the scanner offered as `_uscan._tcp` (http), `_uscans._tcp` (https) or both?
- [ ] Does the scanner end the job with `404` or `410` after the last page?
- [ ] Back-side order and rotation: does `reverse_back_order = true` give the right
      order, and is `rotate_back_180` needed?
- [ ] Does a blocked `NextDocument` return promptly after cancel (spec section 16)?

## Acceptance criteria on hardware

- [ ] Simplex: 3 sheets, one pass, `export`; 3 pages in order.
- [ ] **AC-1** Duplex: 5 sheets (fronts 1,3,5,7,9, backs 2,4,6,8,10), pass 1, flip,
      pass 2, `export`; exactly 10 pages in order 1..10.
- [ ] **AC-2** Mismatch: 5 fronts, 4 backs (hold back one sheet in pass 2); `export`
      is blocked (exit 20); `session resolve --accept-default` gives the defined 9-page
      order.
- [ ] **AC-3** Cancel or jam during pass 2: all 5 fronts are kept (exit 15 or 12);
      `scan pass2` again completes the document without loss.
- [ ] **AC-4** Blank page: put one empty sheet side in the stack; it is marked, not
      deleted; `session resolve --trailing-blank drop` removes a trailing blank back.
- [ ] Colour modes: one document each in `color`, `greyscale` and `bw`.
      For `bw` try `bw_threshold` 100, 128 and 160; pick a value that keeps thin text.
- [ ] Paper size: with `paper_size = "a4"` the page is complete (not cropped, not shifted
      to one side) in the ADF; repeat with `adf-max` and, if you have it, `letter`.
- [ ] **AC-10** From Raycast: **Scan fronts** with the profile slug, a notification
      arrives, flip, **Scan backs**, **Export PDF**. No session ID typed.
- [ ] Tinycast (best effort): the same scripts run; note the version.

## Paperless-ngx

- [ ] `wendeblatt server add <name> --url https://<paperless-host>`, token via
      `bw get password ... | wendeblatt server set-token <name> --token-stdin`.
- [ ] `wendeblatt server test <name>` reports version and user.
- [ ] **System trust (macOS verifier):** the server entry has **no** `ca_file` and uses
      the MagicDNS URL with the public certificate; `server test` succeeds. Then set
      `ca_file` to some unrelated PEM: `server test` must fail with exit 31 (a
      `ca_file` replaces the system trust for that server). Remove it again. (The
      Linux CI covers the same logic with `SSL_CERT_FILE`; only the real Keychain
      trust store is new here.)
- [ ] **More than 100 entries:** if the server has more than 100 tags, correspondents or
      document types, send with one of them **by name**
      (`send --tag "<name>"`); it must resolve (pagination behind the reverse proxy).
      A deleted-and-recreated tag name must work on the next send (cache refresh).
- [ ] **Second user:** with the second user's own account and token on their Mac (or
      macOS user), `server test` and a `send` work, and the document is owned by that
      Paperless user. If the account has only upload rights, `server test` shows no
      user name but succeeds.
- [ ] `wendeblatt send --title "G2 test"` reaches status confirmed and a document ID;
      the document is in Paperless with the right title and tags.
- [ ] Send the same document twice. 3.x stores a second copy: the output shows
      "Paperless reports this document may be a duplicate of #N" (exit 0).
- [ ] `scan start --profile <slug> --send` for simplex and `scan pass2 --send` for duplex.
- [ ] `wendeblatt doctor` is all green (or each warning has a clear hint).

## macOS behaviour

- [ ] **Local Network prompt from Terminal:** does it appear on the first discovery or
      scan? Does it apply when the scanner is reached by tailnet address?
- [ ] **Local Network prompt from Raycast:** same question, with the scripts.
- [ ] After declining, does the CLI print the hint (exit 10)? After enabling, does it work?
- [ ] **Keychain:** prompt on the first token use; no second prompt after "Always Allow";
      still silent after a reboot; what happens after reinstall without `codesign`.
- [ ] A scanner that offers https: the fingerprint prompt appears once; a later run
      does not ask; `scanner trust` re-pins after you change the certificate.
- [ ] **https handshake with the real scanner:** `scanner add <name> --uuid <uuid>`
      either shows the fingerprint prompt, or fails with exit 31. In the second case
      write the exact error text into the results table, then repeat with
      `scanner add <name> --uuid <uuid> --prefer-http` (the CLI prints this command
      when the scanner also offers http) and continue the checklist over http.
- [ ] **Keychain prompt count:** answer the first Keychain prompt with plain "Allow"
      (not "Always Allow") and count the prompts of one `scan start --send` (expect two:
      preflight read and upload) and of a following `send`; then remove the item
      ("Wendeblatt - Paperless <server>" in Keychain Access), store the token again and
      answer "Always Allow": no further prompt, also after a reboot.

## Failure behaviour

- [ ] **Cancel** during a pass (Raycast **Cancel scan** and `scan cancel`): the pass ends,
      pages scanned so far are kept, and the scanner is usable again at once.
- [ ] **Jam:** provoke a paper jam in pass 1 or pass 2; the error is clear (exit 12),
      nothing is lost, and the pass can be repeated.
- [ ] Empty ADF at start gives a clear error.
- [ ] Scanner switched off during a pass: error, no hang.

## Results

| Item | Result | Notes |
| --- | --- | --- |
| Scanner model and firmware | | |
| mDNS types offered | | |
| Job end (404 or 410) | | |
| Back order and rotation | | |
| Best `bw_threshold` | | |
| Local Network prompt (Terminal) | | |
| Local Network prompt (Raycast) | | |
| Keychain prompts ("Allow" vs "Always Allow") | | |
| https handshake error text (if any) | | |
| System-trust `server test` without `ca_file` | | |
| Paperless version | | |
| Other findings | | |
