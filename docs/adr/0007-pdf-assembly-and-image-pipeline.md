# ADR 0007: PDF assembly and image pipeline

**Status:** Accepted – library choice decided in v0.1 (2026-12-19, evidence below);
GUI-side thumbnail pipeline stays open until ADR 0005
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
6. **Validation:** the test suite validates generated PDFs with an independent
   reader: `lopdf` as a dev-dependency (page count, order, MediaBox, `/Rotate`,
   embedded JPEG byte-identical, Flate content of raw images). Poppler (`pdfinfo`,
   `pdftoppm`) was used for a manual cross-check of a generated file (page size,
   rotation). qpdf is not required.
7. **Input limits and decoding:** the pixel cap of ADR 0008 is checked from the JPEG
   header before any decode; whole-page decoding happens only for blank detection,
   one page at a time (DR-15). Passthrough accepts baseline, extended sequential and
   progressive Huffman JPEGs with 8-bit precision and 1 or 3 components; CMYK,
   arithmetic-coded, lossless and 12-bit files are rejected (`scanner_protocol`, exit
   14), never repaired.

### Library choice: `pdf-writer` (decided, v0.1)
Candidates were **`pdf-writer`** (low-level, streaming-friendly writer) and
**`lopdf`** (object-model library that can also read and modify). Criteria:
JPEG passthrough without re-encoding, per-page `/Rotate`, 1-bit image support,
streaming memory profile for 100 pages, validation by an independent reader,
maintenance state and licence. Default on a tie: `pdf-writer`.

**Result: `pdf-writer` 0.16 (MIT/Apache-2.0), with `miniz_oxide` for Flate.**
Evidence, from `wendeblatt-core` (`src/pdf.rs`, `tests/memory_budget.rs`):

| Criterion | Result |
| :--- | :--- |
| JPEG passthrough | `image_xobject` with `DCTDecode`; the embedded stream is byte-identical to the input (test compares `lopdf`'s stream content with the source bytes, AC-18) |
| Per-page `/Rotate`, MediaBox from pixels and dpi | `Page::rotate`, `media_box`; verified for 0/90/180/270 and for 200 and 300 dpi |
| 1-bit and 8-bit raw images | `FlateDecode` with `BitsPerComponent` 1 or 8, content verified after decompression |
| Streaming memory profile | `pdf-writer` has no document-level streaming, so each page's objects are built in a small `Chunk`, written and dropped; the xref table and trailer are written by `PdfBuilder` (about 40 lines). 100 textured A4 pages at 300 dpi ran with a process peak of about 13 MiB including the test fixture (debug build, Linux; the test asserts growth proportional to one page and a total below 300 MB, `tests/memory_budget.rs`) |
| Independent reader | `lopdf` (tests) and Poppler `pdfinfo` accept the files; a 120-page file has a valid xref |
| Maintenance, licence | actively maintained (Typst project), MIT OR Apache-2.0, passes `cargo deny` |

`lopdf` was rejected as the writer because it builds the whole document in memory.
It stays as a **dev-dependency** reader. No quality or size difference exists
between the two for JPEG passthrough; the decision rests on memory behaviour.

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
