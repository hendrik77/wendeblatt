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

- [ ] **AC-1** Simplex: 3 sheets, one pass, `export`; 3 pages in order.
- [ ] **AC-2** Duplex: 5 sheets, pass 1, flip, pass 2, `export`; 10 pages, fronts and
      backs interleaved correctly.
- [ ] **AC-3** Mismatch: remove one back page; `export` reports it (exit 20) and
      `session resolve` works.
- [ ] **AC-4** Colour modes: one document each in `color`, `greyscale` and `bw`.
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
| Keychain prompts | | |
| Paperless version | | |
| Other findings | | |
