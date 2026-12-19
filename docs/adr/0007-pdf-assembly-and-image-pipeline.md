# ADR 0007: PDF assembly and image pipeline

**Status:** Proposed – decided by Phase 0 spike (the JPEG passthrough principle is
Accepted)
**Date:** 2026-12-19
**Related:** CR-07, CR-36, CR-37

## Context
The PDF is the product. No library was chosen in the draft, "clean A4 page size"
conflicted with Letter and ADF-maximum scans, and re-encoding scanner JPEGs loses
quality and costs memory. A4 at 600 dpi colour is about 104 MB decoded per page;
a 50-sheet duplex job can produce several hundred MB of PDF.

## Decision
### Accepted principles
1. **JPEG passthrough:** the JPEG bytes from the scanner are embedded unmodified
   as `DCTDecode` image streams. No decode/encode for colour and greyscale pages.
2. **Page size from the image:** MediaBox = pixel dimensions divided by dpi, in
   points. No forcing to A4.
3. **Rotation via `/Rotate`** per page (back-side 180° and interactive rotations
   accumulate); pixels are not rewritten.
4. **B/W:** produced client-side by thresholding a greyscale scan (eSCL B/W is
   often not offered); written as lossless 1-bit data.
5. **Memory:** never more than one decoded page in memory; thumbnails decoded at
   reduced scale (JPEG scaled decoding); PDF writing and the multipart upload
   stream from disk. Target: below 300 MB RSS for 100 pages at 300 dpi (to be
   confirmed by the spike; enforced by AC-24).
6. **Validation:** CI validates generated PDFs with an independent reader
   (candidates: qpdf, poppler; to be chosen in v0.1).

### Library choice (decided by the spike)
Candidates: **`pdf-writer`** (low-level, streaming-friendly writer) and
**`lopdf`** (object-model library that can also read and modify). Spike criteria:
JPEG passthrough without re-encoding, per-page `/Rotate`, 1-bit image support,
streaming memory profile for 100 pages, validation by an independent reader,
maintenance state and licence (checked by `cargo deny`). Default if the spike
ties: `pdf-writer`, because the project only writes PDFs.

## Consequences
### Positive
* No quality loss, minimal CPU and memory for colour and greyscale pages.
* Output structure is simple and easy to validate.

### Negative / Risks
* The PDF is as large as the scanner's JPEGs; there is no recompression to save
  size. Compression is controlled only through scan settings. A size warning
  appears for large uploads.
* Passthrough depends on valid JPEGs from the device; malformed JPEGs must be
  rejected at the input limits (spec 7.4), not repaired.
* Some JPEG variants (CMYK, progressive) may not embed cleanly; to be checked
  against ET-3750 output in Phase 0.
* Client-side B/W thresholding is a decode/encode step with a small CPU cost.

## Rejected alternatives
* **Generate the PDF through a platform API (PDFKit/CoreGraphics):** not
  available on Linux CI, and it may re-encode images.
* **Re-encode all pages to a common format:** quality loss and memory cost.
* **Forcing A4:** wrong for Letter and for ADF-maximum scans.
* **`printpdf` or heavier layout libraries:** more than needed for image pages.
