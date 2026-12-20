# ADR 0008: Scanner protocol scope and eSCL semantics

**Status:** Accepted
**Date:** 2026-12-19
**Related:** CR-06, CR-10, CR-11, CR-12, CR-27, CR-35 (owner decision 12)

## Context
The draft treated "eSCL (Wi-Fi/LAN/USB)" as one solid layer and relied on "404 on
`NextDocument`" to signal that the feeder is empty. In practice the end-of-job
status code varies by device (`404`, sometimes `410`), `503` means "not ready", and
a jam can end a job with `404`/`410`, which would turn a jam into a clean short
pass. B/W modes, "Auto" paper size and the ADF's maximum resolution are not
uniform across devices. Scan data travels over HTTP, or HTTPS with a self-signed
device certificate. mDNS does not cross Tailscale.

## Decision
1. **Scope:** network eSCL only. eSCL over USB (IPP-over-USB) is, to our knowledge
   (CR-10, not verified on hardware), not usable by third-party apps on macOS. A later ImageCaptureCore backend can be added behind
   the `ScannerBackend` trait.
2. **Discovery:** mDNS `_uscan._tcp` and `_uscans._tcp`; TXT `rs` gives the root
   path. **Manual scanner URL is first-class** (IPs, hostnames, MagicDNS `*.ts.net`
   names, `100.x` addresses), because mDNS does not cross Tailscale.
3. **Pinning:** a profile pins the scanner by device UUID where reported, else by
   URL. For `_uscans`, trust the certificate on first use and store its
   fingerprint; fail on change. The job `Location` must be same-origin.
4. **End-of-pass rule:** on `404`/`410` from `NextDocument`, read `ScannerStatus`.
   The pass is clean only if the job's `pwg:JobState` is `Completed` **and**
   `scan:AdfState` is `ScannerAdfEmpty`. `Aborted`, `Canceled`, `ScannerAdfJam`,
   `ScannerAdfMispick` or `ScannerAdfHatchOpen` is an error (exit 12) with pages
   kept. `503` on `NextDocument` is retried within a per-page timeout. `409` or
   `503` at job creation: ADF empty gives exit 11, busy gives exit 13. Cancel with
   `DELETE {job}`. Exact state names and codes are checked against the eSCL
   specification and **recorded ET-3750 traces in Phase 0**, which become test
   fixtures.
   **Decision table after `404`/`410`** (DR-12; names as recalled from the eSCL
   specification, to be replaced by ET-3750 traces in Phase 0). `JobState` is read
   from the job entry in `ScannerStatus`; `AdfState` from `scan:AdfState`:

   | Job entry | `AdfState` | Pages received | Result |
   | :--- | :--- | :--- | :--- |
   | `Completed` | `ScannerAdfEmpty` | any | clean end (exit 0) |
   | `Completed` | other or absent | any | exit 12 (a stuck sheet looks like a short pass) |
   | `Aborted` or `Canceled` | any | any | exit 12 (a cancel on the device is also 12, DR-14) |
   | `Processing` or `Pending` | any | any | not an end: retry `NextDocument` within the per-page timeout, then exit 12 |
   | **not listed** (job already dropped) | `ScannerAdfEmpty` | at least 1 | clean end |
   | **not listed** | `ScannerAdfEmpty` | 0 | exit 11 (feeder was empty), pass returns to `pending` |
   | **not listed** | any other value, absent, or status request fails | any | exit 12, pages kept |

   Fault `AdfState` values (all give exit 12): `ScannerAdfJam`,
   `ScannerAdfMispick`, `ScannerAdfHatchOpen` (also read `ScannerAdfDoorOpen`),
   `ScannerAdfDuplexPageTooShort`, `ScannerAdfDuplexPageTooLong`,
   `ScannerAdfMultipickDetected`, and **any value not in the clean set**
   (`ScannerAdfEmpty`, plus `ScannerAdfLoaded` and `ScannerAdfProcessing` while a job
   is still running). Unknown means fault, never clean.
5. **Capability-driven parameters:** the UI and CLI offer only what
   `ScannerCapabilities` advertises for the feeder. B/W is client-side
   thresholding of greyscale. "Auto" paper size is replaced by "ADF maximum";
   regions are explicit in 1/300 inch. JPEG is requested.
6. **Plaintext is accepted** (decision 12): eSCL over HTTP is allowed without a
   per-scanner opt-in on trusted links (home LAN, tailnet), preferring `_uscans`
   when offered. The threat is documented in
   [ADR 0014](0014-threat-model.md). Wendeblatt does not detect "trusted" networks.
7. **Untrusted input:** XML parser without DTD or entity expansion; initial caps
   (tuned in v0.1): response body 1 MiB for XML, 64 MiB per page file, 64 million
   pixels per page (was 150 million, see the CRV-02 note below), 500 pages per pass. Over-limit data gives exit 14. The parser is
   fuzzed.
8. **Test doubles:** the mock scanner is a real in-process HTTP eSCL server with
   scripted faults ([ADR 0013](0013-test-strategy.md)).

## Implementation notes (v0.1 part B, 2026-12-19)
Choices made while implementing the client in `wendeblatt-scanner::escl`; none
changes a decision above.

* **Transport:** `ureq` 3 without any TLS feature. `http://` only; an `https://`
  scanner URL is refused with exit 60 until trust-on-first-use pinning (decision 3)
  is built in v0.2, together with `rustls`. Redirects are never followed and the
  environment proxy is ignored (a scanner is a local device). The same-origin check
  of the job `Location` compares scheme, host and port.
* **Decision table:** implemented as the pure function `decide_end` and tested row by
  row. Two clarifications: `Completed` + `ScannerAdfEmpty` with **zero** pages is
  exit 11, like the "not listed" row (a pass cannot be "clean" without a page);
  `JobState` values `PendingHeld` and `Stopped` are treated like `Pending`, any other
  unknown `JobState` is a fault. Device-supplied state names are filtered to
  alphanumerics and 48 characters before they reach a message.
* **Image decoder (CRV-02):** `jpeg-decoder` (no default features) replaces `image`
  for decoding, because only it offers DCT-domain scaling; `image` remains a
  dev-dependency (test encoder).
* **Job release (CRV-05):** `EsclJob` sends a best-effort `DELETE {job}` (5 s
  timeout) when it is dropped on any exit other than a clean end, unless a cancel
  already did, so errors, limit violations and a caller that gives up never leave the
  device feeding sheets or busy for the next client. The pass worker also handles
  `SIGHUP` like `SIGTERM`. `SIGKILL` cannot be handled; the device's own job timeout
  applies.
* **Cancel latency (CRV-12, decision):** cancelling relies on `DELETE {job}` making a
  blocked `NextDocument` return. The mock does; whether the ET-3750 does is a Phase 0
  fixture. A second connection with short timeouts that re-asks `NextDocument` is
  **not** used: two outstanding page requests could swallow a sheet. Until measured,
  `scan cancel` waits up to 100 s (page timeout plus margin) before reporting exit 52.
* **Page limit (CRV-06):** `max_pages_per_pass` is checked when one more page
  arrives, so a pass of exactly that many pages ends cleanly.
* **`503` on `NextDocument`** is retried every 500 ms within the page timeout (90 s);
  after the timeout it is exit 13 if no page has arrived yet, otherwise exit 12.
  `503` at job creation is retried 3 times with a doubling backoff from 500 ms, then
  exit 13. `409` at creation reads `ScannerStatus`: `ScannerAdfEmpty` is exit 11,
  anything else (or an unreadable status) is exit 13.
* **Capabilities:** resolutions come from `DiscreteResolutions` or from a
  `ResolutionRange` (standard values inside the range and step). Colour modes map
  to `color`, `greyscale`, `bw`. Parameters not advertised are refused with exit 60
  **before** a job is created. A scanner without `Adf` is refused the same way.
* **B/W:** a profile with `color_mode = "bw"` requests `Grayscale8` and the
  greyscale JPEG goes into the PDF unchanged; client-side thresholding needs the
  raw-image path of the PDF pipeline and is **v0.2**. The CLI prints a note.
* **`paper_size`:** the session manifest snapshot (Appendix A.2) has no paper size,
  so both passes use the ADF maximum region. Honouring `a4`, `letter` and `legal`
  needs a manifest field and is **v0.2**.
* **Plain `http://` to public addresses** (open item above): no guard in v0.1; the
  decision is moved to v0.2 together with discovery.
* **Mock scanner:** `wendeblatt-scanner::mock` (cargo feature `mock`, off for release
  builds) is the HTTP-level server of ADR 0013. Pages are generated JPEGs whose
  **width is `100 + page number`**, so the page order of an exported PDF can be
  verified from the image XObjects.

## Consequences
### Positive
* A jam can no longer look like a clean pass.
* Works on the local network and over Tailscale with the same configuration.
* Limits and parser rules bound the damage from a rogue scanner.

### Negative / Risks
* Plain-HTTP scan data can be read by anyone on the path; accepted on trusted
  links only.
* Device quirks may require per-model workarounds; fixtures from one device
  (ET-3750) do not prove behaviour of others.
* TOFU pinning of self-signed certificates is only as good as the first contact.
* **Pixel cap and memory (CRV-02):** the cap is 64 Mpx (A4 at 600 dpi in colour is
  35 Mpx, US legal at 600 dpi 43 Mpx) and configurable up to 150 Mpx. It is enforced
  from the header before any decode. Blank detection decodes **at reduced scale**
  (`jpeg-decoder`, DCT scaling to 1/2, 1/4 or 1/8, so a long edge of at least 256
  px remains) and keeps only the luma plane, so a limit-sized baseline page peaks at
  about 22 MiB even for a 150 Mpx page (measured in `tests/memory_pipeline.rs`) instead of the 570 MB
  measured with a full RGB decode at 150 Mpx. Progressive JPEGs keep all
  coefficients whatever the scale, so they are limited to 16 Mpx (exit 14 above).
* v1.0 does not refuse `http://` scanner URLs that point to public addresses; whether
  to add such a guard is **open (decide in v0.1)**.

## Rejected alternatives
* **Trust 404 alone:** conflates jam and end-of-feed.
* **USB eSCL, SANE, ImageCaptureCore in v1.0:** scope and platform cost.
* **Requiring HTTPS for scanners:** most devices offer only HTTP.
* **Client-side PDF or PNG from the device:** inconsistent support; JPEG is the
  common case and enables passthrough ([ADR 0007](0007-pdf-assembly-and-image-pipeline.md)).

## Implementation notes (v0.2 part B, 2026-12-20)
These replace the v0.1 notes on transport, B/W and `paper_size`.

* **Transport:** `https://` scanners work through `rustls` (ring provider) with a custom
  verifier that accepts exactly the pinned SHA-256 of the leaf certificate (decision 3,
  trust on first use); the handshake signature is still verified. It is installed in
  `ureq` through a connector. No pin or a different certificate is exit 31 before any
  request. Redirects are still never followed.
* **Discovery:** `mdns-sd` (no async runtime; licence Apache-2.0 or MIT). A UUID pin in
  the config is resolved at scan time with a 3 s wait and falls back to the stored URL;
  the stored scheme is kept, so there is no downgrade to http.
* **B/W:** the scanner delivers greyscale; the threshold (`bw_threshold`, default 128)
  is applied while the PDF is built, producing a 1-bit Flate image. The page file stays
  the scanner JPEG.
* **`paper_size`:** `a4`, `letter` and `legal` become a region in 1/300 inch (A4
  2480 x 3508) that is validated against the capabilities; `adf-max` sends no region.
  Manifest version 2 carries `paper_size` and `bw_threshold`. Whether the region
  is centred correctly on the ET-3750 ADF is a G2 item.
* **Trace recording:** `scanner info --raw <dir>` writes sanitised capabilities and
  status XML for Phase 0.

## Implementation notes (v0.2 code review, 2026-12-20)
* **mDNS answers are untrusted (CRW-13).** An announced address is accepted only if it
  is IPv4 private (RFC 1918), link-local `169.254/16` (printers without DHCP) or CGNAT
  `100.64/10` (a scanner on a tailnet), or IPv6 unique-local `fc00::/7` or global
  unicast `2000::/3` (a LAN device with a router-assigned address; this cannot be told
  apart from a public one, the pin and the UUID are the protection there). Loopback,
  unspecified, broadcast, multicast, public IPv4, IPv4-mapped IPv6, documentation
  ranges and port 0 are dropped. If addresses were announced but none passes, the
  announcement is ignored; the announced host name (accepted only as a `.local` name and
  only when no address was announced) is never a way around the filter.
* **https first, http discoverable (CRW-02).** `scanner add --uuid` still prefers
  `_uscans` (decision 6 and ADR 0014). If the TLS probe fails and the device also
  announced `_uscan`, the error prints the exact command with `--prefer-http`; the
  generic exit-31 hint of a stored scanner names it too. There is no automatic downgrade.
* **TLS tests (CRW-14).** The mock TLS front can present a certificate with another
  key (the handshake fails with `BadSignature`), use an RSA 2048 test key (committed as
  `test_rsa_2048_pkcs8.der`, a throw-away key that protects nothing) and offer TLS 1.2
  or 1.3 only.
