//! Streaming PDF assembly (spec 11, ADR 0007).
//!
//! * Scanner JPEGs are embedded **unmodified** as `DCTDecode` streams.
//! * The page size comes from the pixel size and the dpi, not from a fixed paper
//!   size; rotation is a per-page `/Rotate`.
//! * Raw client-side images (1-bit B/W, 8-bit greyscale) are stored losslessly
//!   with `FlateDecode`.
//! * **Memory:** [`PdfBuilder`] serialises each page's objects with `pdf-writer`
//!   into a small chunk, writes it to the output and drops it. Only the page being
//!   added is in memory; the cross-reference table needs one `u64` per object.
//!   The file layout is: header, then per page image, content stream and page
//!   object, then page tree, catalog, xref table and trailer.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use pdf_writer::writers::Catalog;
use pdf_writer::{Chunk, Content, Filter, Name, Rect, Ref};

use crate::config::ColorMode;
use crate::error::{Error, Result};
use crate::jpeg;
use crate::limits::Limits;
use crate::session::{LayoutEntry, Manifest};

const CATALOG: Ref = Ref::new(1);
const PAGE_TREE: Ref = Ref::new(2);
const FIRST_PAGE_OBJECT: i32 = 3;
const OBJECTS_PER_PAGE: i32 = 3;

/// Pixel layout of a [`RawImage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawFormat {
    /// 1 bit per pixel, rows padded to whole bytes, `1` is white (DeviceGray).
    Gray1,
    /// 8 bits per pixel greyscale.
    Gray8,
}

/// An uncompressed raster image produced on the client (for example by B/W
/// thresholding). Compressed losslessly with Flate when embedded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawImage {
    width: u32,
    height: u32,
    format: RawFormat,
    data: Vec<u8>,
}

impl RawImage {
    /// Wraps 8-bit greyscale pixels.
    ///
    /// # Errors
    /// [`Error::Image`] if the size does not match or a dimension is zero.
    pub fn gray8(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::checked(width, height, RawFormat::Gray8, data)
    }

    /// Wraps packed 1-bit pixels (rows padded to whole bytes, `1` is white).
    ///
    /// # Errors
    /// [`Error::Image`] if the size does not match or a dimension is zero.
    pub fn gray1(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::checked(width, height, RawFormat::Gray1, data)
    }

    fn checked(width: u32, height: u32, format: RawFormat, data: Vec<u8>) -> Result<Self> {
        let row = match format {
            RawFormat::Gray8 => u64::from(width),
            RawFormat::Gray1 => u64::from(width).div_ceil(8),
        };
        if width == 0 || height == 0 || row * u64::from(height) != data.len() as u64 {
            return Err(Error::Image(
                "raw image size does not match its dimensions".into(),
            ));
        }
        Ok(RawImage {
            width,
            height,
            format,
            data,
        })
    }

    /// Thresholds greyscale pixels to a 1-bit image: `>= threshold` becomes white.
    /// This is the client-side B/W conversion of spec FR-1.
    ///
    /// # Errors
    /// [`Error::Image`] if the size does not match.
    pub fn bilevel_from_gray8(width: u32, height: u32, gray: &[u8], threshold: u8) -> Result<Self> {
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) != gray.len() as u64 {
            return Err(Error::Image(
                "greyscale image size does not match its dimensions".into(),
            ));
        }
        let row_bytes = (width as usize).div_ceil(8);
        let mut out = vec![0u8; row_bytes * height as usize];
        for (y, row) in gray.chunks_exact(width as usize).enumerate() {
            for (x, &v) in row.iter().enumerate() {
                if v >= threshold {
                    out[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        Self::checked(width, height, RawFormat::Gray1, out)
    }

    /// The pixel data (packed rows for 1-bit images).
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }
}

/// Counts bytes written to the inner writer (for the xref offsets).
struct Counting<W> {
    inner: W,
    written: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Incremental PDF writer; see the module documentation for the memory model.
pub struct PdfBuilder<W: Write> {
    out: Counting<W>,
    /// Byte offset of each object, index = object number (0 unused).
    offsets: Vec<u64>,
    pages: Vec<Ref>,
    limits: Limits,
}

fn io_err(e: io::Error) -> Error {
    Error::storage("writing the PDF", e)
}

fn check_rotation(rotation: u16) -> Result<i32> {
    match rotation {
        0 | 90 | 180 | 270 => Ok(i32::from(rotation)),
        _ => Err(Error::Usage("rotation must be 0, 90, 180 or 270".into())),
    }
}

impl<W: Write> PdfBuilder<W> {
    /// Starts a PDF and writes the header.
    ///
    /// # Errors
    /// [`Error::Storage`] on write errors.
    pub fn new(out: W, limits: Limits) -> Result<Self> {
        let mut out = Counting {
            inner: out,
            written: 0,
        };
        out.write_all(b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n")
            .map_err(io_err)?;
        Ok(PdfBuilder {
            out,
            offsets: vec![0, 0, 0],
            pages: Vec::new(),
            limits,
        })
    }

    /// Number of pages added so far.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Bytes written to the output so far.
    pub fn bytes_written(&self) -> u64 {
        self.out.written
    }

    fn emit(&mut self, id: Ref, chunk: &Chunk) -> Result<()> {
        let index = usize::try_from(id.get()).unwrap_or(0);
        if self.offsets.len() <= index {
            self.offsets.resize(index + 1, 0);
        }
        self.offsets[index] = self.out.written;
        self.out.write_all(chunk.as_bytes()).map_err(io_err)
    }

    /// Adds a page that embeds `jpeg` unmodified (DCT passthrough).
    ///
    /// `dpi` determines the page size: `points = pixels * 72 / dpi`. `rotation` is
    /// the clockwise `/Rotate` (0, 90, 180, 270).
    ///
    /// # Errors
    /// [`Error::Image`] for a JPEG that is malformed, unsupported or over the
    /// limits; [`Error::Usage`] for a bad `dpi` or `rotation`.
    pub fn add_jpeg_page(&mut self, jpeg_bytes: &[u8], dpi: u32, rotation: u16) -> Result<()> {
        if jpeg_bytes.len() as u64 > self.limits.max_page_bytes {
            return Err(Error::Image("page file exceeds the size limit".into()));
        }
        let info = jpeg::parse_header(jpeg_bytes)?;
        if info.pixels() > self.limits.max_pixels {
            return Err(Error::Image("page exceeds the pixel limit".into()));
        }
        let gray = info.components == 1;
        self.add_page(info.width, info.height, dpi, rotation, |chunk, id| {
            let mut image = chunk.image_xobject(id, jpeg_bytes);
            image.filter(Filter::DctDecode);
            image.width(i32::try_from(info.width).unwrap_or(i32::MAX));
            image.height(i32::try_from(info.height).unwrap_or(i32::MAX));
            if gray {
                image.color_space().device_gray();
            } else {
                image.color_space().device_rgb();
            }
            image.bits_per_component(8);
        })
    }

    /// Adds a page from a raw image, compressed losslessly with Flate.
    ///
    /// # Errors
    /// [`Error::Image`] over the pixel limit; [`Error::Usage`] for a bad `dpi` or
    /// `rotation`.
    pub fn add_raw_page(&mut self, image: &RawImage, dpi: u32, rotation: u16) -> Result<()> {
        if u64::from(image.width) * u64::from(image.height) > self.limits.max_pixels {
            return Err(Error::Image("page exceeds the pixel limit".into()));
        }
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&image.data, 6);
        let bits = match image.format {
            RawFormat::Gray1 => 1,
            RawFormat::Gray8 => 8,
        };
        self.add_page(image.width, image.height, dpi, rotation, |chunk, id| {
            let mut x = chunk.image_xobject(id, &compressed);
            x.filter(Filter::FlateDecode);
            x.width(i32::try_from(image.width).unwrap_or(i32::MAX));
            x.height(i32::try_from(image.height).unwrap_or(i32::MAX));
            x.color_space().device_gray();
            x.bits_per_component(bits);
        })
    }

    fn add_page(
        &mut self,
        width_px: u32,
        height_px: u32,
        dpi: u32,
        rotation: u16,
        write_image: impl FnOnce(&mut Chunk, Ref),
    ) -> Result<()> {
        if dpi == 0 || dpi > 4800 {
            return Err(Error::Usage("dpi must be 1..=4800".into()));
        }
        let rotation = check_rotation(rotation)?;
        let index =
            i32::try_from(self.pages.len()).map_err(|_| Error::Image("too many pages".into()))?;
        let base = FIRST_PAGE_OBJECT + OBJECTS_PER_PAGE * index;
        let (image_id, content_id, page_id) =
            (Ref::new(base), Ref::new(base + 1), Ref::new(base + 2));
        #[allow(clippy::cast_precision_loss)]
        let (w, h) = (
            width_px as f32 * 72.0 / dpi as f32,
            height_px as f32 * 72.0 / dpi as f32,
        );

        let mut chunk = Chunk::new();
        write_image(&mut chunk, image_id);
        self.emit(image_id, &chunk)?;

        let mut chunk = Chunk::new();
        let mut content = Content::new();
        content.save_state();
        content.transform([w, 0.0, 0.0, h, 0.0, 0.0]);
        content.x_object(Name(b"Im0"));
        content.restore_state();
        chunk.stream(content_id, &content.finish());
        self.emit(content_id, &chunk)?;

        let mut chunk = Chunk::new();
        {
            let mut page = chunk.page(page_id);
            page.parent(PAGE_TREE);
            page.media_box(Rect::new(0.0, 0.0, w, h));
            page.rotate(rotation);
            page.contents(content_id);
            page.resources().x_objects().pair(Name(b"Im0"), image_id);
        }
        self.emit(page_id, &chunk)?;
        self.pages.push(page_id);
        Ok(())
    }

    /// Writes the page tree, catalog, cross-reference table and trailer, flushes
    /// and returns the inner writer.
    ///
    /// # Errors
    /// [`Error::Storage`] on write errors; [`Error::Usage`] if no page was added.
    pub fn finish(self) -> Result<W> {
        self.finish_counted().map(|(out, _)| out)
    }

    /// Like [`PdfBuilder::finish`], but also returns the total number of bytes
    /// written (the size of the finished file).
    ///
    /// # Errors
    /// See [`PdfBuilder::finish`].
    pub fn finish_counted(mut self) -> Result<(W, u64)> {
        if self.pages.is_empty() {
            return Err(Error::Usage("a PDF needs at least one page".into()));
        }
        let mut chunk = Chunk::new();
        chunk
            .pages(PAGE_TREE)
            .kids(self.pages.iter().copied())
            .count(i32::try_from(self.pages.len()).unwrap_or(i32::MAX));
        self.emit(PAGE_TREE, &chunk)?;
        let mut chunk = Chunk::new();
        chunk.indirect(CATALOG).start::<Catalog>().pages(PAGE_TREE);
        self.emit(CATALOG, &chunk)?;

        let xref_start = self.out.written;
        let size = self.offsets.len();
        let mut xref = String::with_capacity(size * 20 + 64);
        let _ = write!(xref, "xref\n0 {size}\n0000000000 65535 f \n");
        for offset in &self.offsets[1..] {
            let _ = writeln!(xref, "{offset:010} 00000 n ");
        }
        let _ = write!(
            xref,
            "trailer\n<< /Size {size} /Root {} 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
            CATALOG.get()
        );
        self.out.write_all(xref.as_bytes()).map_err(io_err)?;
        self.out.flush().map_err(io_err)?;
        Ok((self.out.inner, self.out.written))
    }
}

/// Result of writing a session PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfSummary {
    /// Pages written (omitted pages not counted).
    pub pages: usize,
    /// Bytes written.
    pub bytes: u64,
}

fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|e| Error::storage("opening a page file", e))?;
    let mut buf = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|e| Error::storage("reading a page file", e))?;
    if buf.len() as u64 > max {
        return Err(Error::Image("page file exceeds the size limit".into()));
    }
    Ok(buf)
}

/// How the pages of a session are encoded into the PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageEncoding {
    /// Scan resolution (determines the page size in points).
    pub dpi: u32,
    /// `Some(cut-off)` converts every page to 1-bit black and white ([`crate::bw`]);
    /// `None` embeds the scanner JPEG unmodified.
    pub bw_threshold: Option<u8>,
}

impl PageEncoding {
    /// The encoding the session's profile snapshot asks for.
    pub fn of(manifest: &Manifest) -> Self {
        let o = &manifest.options;
        PageEncoding {
            dpi: o.resolution_dpi,
            bw_threshold: (o.color_mode == ColorMode::Bw).then_some(o.bw_threshold),
        }
    }
}

/// Writes the PDF of a merged session to `out`, one page at a time.
///
/// The page order, rotation and omissions come from [`Manifest::layout`], so the
/// alignment (exit 20) and trailing-blank (exit 21) checks apply.
///
/// # Errors
/// Errors of `Manifest::layout`, [`Error::Image`] for a rejected page file and
/// [`Error::Storage`]. [`Error::Usage`] if every page was omitted.
pub fn write_session_pdf<W: Write>(
    session_dir: &Path,
    manifest: &Manifest,
    limits: &Limits,
    out: W,
) -> Result<(W, PdfSummary)> {
    let layout = manifest.layout()?;
    write_layout_pdf(
        session_dir,
        &layout,
        PageEncoding::of(manifest),
        limits,
        out,
    )
}

/// Like [`write_session_pdf`] for an already computed layout.
///
/// # Errors
/// See [`write_session_pdf`].
pub fn write_layout_pdf<W: Write>(
    session_dir: &Path,
    layout: &[LayoutEntry],
    encoding: PageEncoding,
    limits: &Limits,
    out: W,
) -> Result<(W, PdfSummary)> {
    let mut builder = PdfBuilder::new(out, *limits)?;
    for entry in layout.iter().filter(|e| e.omitted.is_none()) {
        let bytes = read_limited(&session_dir.join(&entry.file), limits.max_page_bytes)?;
        if let Some(threshold) = encoding.bw_threshold {
            let image = crate::bw::bilevel_from_jpeg(&bytes, threshold, limits)?;
            drop(bytes);
            builder.add_raw_page(&image, encoding.dpi, entry.rotation)?;
        } else {
            builder.add_jpeg_page(&bytes, encoding.dpi, entry.rotation)?;
        }
        // `bytes` is dropped here: one page of image data at a time.
    }
    let pages = builder.page_count();
    let (out, written) = builder.finish_counted()?;
    Ok((
        out,
        PdfSummary {
            pages,
            bytes: written,
        },
    ))
}

/// Exports a merged session to `output`, atomically (temporary file in the same
/// directory, `fsync`, rename). With `private` the file gets mode `0600`,
/// otherwise the process umask applies. An existing `output` (also a symlink) is
/// refused unless `overwrite` is set; it is then replaced atomically.
///
/// # Errors
/// [`Error::Usage`] if `output` exists and `overwrite` is false; otherwise see
/// [`write_session_pdf`]. The output file is not created or changed on error.
pub fn export_session_pdf(
    session_dir: &Path,
    manifest: &Manifest,
    limits: &Limits,
    output: &Path,
    private: bool,
    overwrite: bool,
) -> Result<PdfSummary> {
    use std::os::unix::fs::OpenOptionsExt;

    // Validate the layout before touching the file system.
    let layout = manifest.layout()?;
    let name = output
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Usage("invalid output file name".into()))?;
    if !overwrite && fs::symlink_metadata(output).is_ok() {
        return Err(Error::Usage(format!(
            "{} already exists; use --force to replace it",
            output.display()
        )));
    }
    let mut rnd = [0u8; 6];
    getrandom::fill(&mut rnd)
        .map_err(|e| Error::storage("reading OS randomness", io::Error::other(e.to_string())))?;
    let suffix = crate::session::fsutil::hex(&rnd);
    let tmp = output.with_file_name(format!(".{name}.tmp-{}-{suffix}", std::process::id()));

    let result = (|| -> Result<PdfSummary> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        if private {
            options.mode(0o600);
        }
        let file = options
            .open(&tmp)
            .map_err(|e| Error::storage("creating the output file", e))?;
        let (file, summary) = write_layout_pdf(
            session_dir,
            &layout,
            PageEncoding::of(manifest),
            limits,
            io::BufWriter::new(file),
        )?;
        let file = file
            .into_inner()
            .map_err(|e| Error::storage("writing the PDF", e.into_error()))?;
        file.sync_all()
            .map_err(|e| Error::storage("syncing the PDF", e))?;
        fs::rename(&tmp, output).map_err(|e| Error::storage("moving the PDF into place", e))?;
        Ok(summary)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blank::testutil::{jpeg_gray, jpeg_rgb};
    use lopdf::{Document, Object};

    /// A sink that records how many bytes arrived after every write call.
    struct Probe {
        data: Vec<u8>,
    }
    impl Write for Probe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.data.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn page_jpeg(n: u8) -> Vec<u8> {
        jpeg_rgb(64 + u32::from(n) * 8, 96, |x, y| {
            [n.wrapping_mul(40), (x % 256) as u8, (y % 256) as u8]
        })
    }

    fn media_box(doc: &Document, page_id: lopdf::ObjectId) -> [f32; 4] {
        let page = doc.get_dictionary(page_id).unwrap();
        let arr = page.get(b"MediaBox").unwrap().as_array().unwrap();
        let mut out = [0.0; 4];
        for (i, o) in arr.iter().enumerate() {
            out[i] = match o {
                Object::Integer(v) => *v as f32,
                Object::Real(v) => *v as f32,
                other => panic!("{other:?}"),
            };
        }
        out
    }

    fn rotate(doc: &Document, page_id: lopdf::ObjectId) -> i64 {
        doc.get_dictionary(page_id)
            .unwrap()
            .get(b"Rotate")
            .unwrap()
            .as_i64()
            .unwrap()
    }

    fn image_stream<'a>(doc: &'a Document, page_id: lopdf::ObjectId) -> &'a lopdf::Stream {
        let page = doc.get_dictionary(page_id).unwrap();
        let res = page.get(b"Resources").unwrap().as_dict().unwrap();
        let xobjects = res.get(b"XObject").unwrap().as_dict().unwrap();
        let id = xobjects.get(b"Im0").unwrap().as_reference().unwrap();
        doc.get_object(id).unwrap().as_stream().unwrap()
    }

    #[test]
    fn jpegs_are_embedded_byte_identical_with_size_order_and_rotation() {
        let jpegs: Vec<Vec<u8>> = (1..=4).map(page_jpeg).collect();
        let rotations = [0u16, 180, 90, 270];
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        for (j, r) in jpegs.iter().zip(rotations) {
            b.add_jpeg_page(j, 300, r).unwrap();
        }
        let pdf = b.finish().unwrap().data;
        assert!(pdf.starts_with(b"%PDF-1.5"));

        let doc = Document::load_mem(&pdf).expect("independent reader accepts the file");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 4, "page count");
        for (i, (_, &pid)) in pages.iter().enumerate() {
            let w_px = 64 + (i as u32 + 1) * 8;
            let mb = media_box(&doc, pid);
            assert_eq!(mb[0], 0.0);
            assert_eq!(mb[1], 0.0);
            assert!(
                (mb[2] - w_px as f32 * 72.0 / 300.0).abs() < 0.01,
                "width {mb:?}"
            );
            assert!((mb[3] - 96.0 * 72.0 / 300.0).abs() < 0.01, "height {mb:?}");
            assert_eq!(
                rotate(&doc, pid),
                i64::from(rotations[i]),
                "rotate of page {i}"
            );
            let img = image_stream(&doc, pid);
            assert_eq!(
                img.dict.get(b"Filter").unwrap().as_name().unwrap(),
                b"DCTDecode"
            );
            assert_eq!(
                img.content, jpegs[i],
                "page {i}: JPEG stream must be byte-identical (order too)"
            );
            assert_eq!(
                img.dict.get(b"Width").unwrap().as_i64().unwrap(),
                i64::from(w_px)
            );
            assert_eq!(
                img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
                b"DeviceRGB"
            );
        }
    }

    #[test]
    fn greyscale_jpeg_uses_device_gray_and_dpi_scales_the_page() {
        let j = jpeg_gray(200, 100, |x, _| (x % 256) as u8);
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        b.add_jpeg_page(&j, 200, 0).unwrap();
        let pdf = b.finish().unwrap().data;
        let doc = Document::load_mem(&pdf).unwrap();
        let (_, &pid) = doc.get_pages().iter().next().unwrap();
        let mb = media_box(&doc, pid);
        assert!(
            (mb[2] - 72.0).abs() < 0.01 && (mb[3] - 36.0).abs() < 0.01,
            "{mb:?}"
        );
        assert_eq!(
            image_stream(&doc, pid)
                .dict
                .get(b"ColorSpace")
                .unwrap()
                .as_name()
                .unwrap(),
            b"DeviceGray"
        );
    }

    #[test]
    fn raw_images_are_flate_compressed_and_lossless() {
        let gray: Vec<u8> = (0..16 * 8).map(|i| (i * 3 % 256) as u8).collect();
        let bw = RawImage::bilevel_from_gray8(16, 8, &gray, 128).unwrap();
        let g8 = RawImage::gray8(16, 8, gray.clone()).unwrap();
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        b.add_raw_page(&bw, 300, 0).unwrap();
        b.add_raw_page(&g8, 300, 0).unwrap();
        let pdf = b.finish().unwrap().data;
        let doc = Document::load_mem(&pdf).unwrap();
        let pages: Vec<_> = doc.get_pages().into_values().collect();
        let one = image_stream(&doc, pages[0]);
        assert_eq!(
            one.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(),
            1
        );
        assert_eq!(
            one.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"FlateDecode"
        );
        assert_eq!(one.decompressed_content().unwrap(), bw.data);
        let eight = image_stream(&doc, pages[1]);
        assert_eq!(
            eight
                .dict
                .get(b"BitsPerComponent")
                .unwrap()
                .as_i64()
                .unwrap(),
            8
        );
        assert_eq!(eight.decompressed_content().unwrap(), gray);
    }

    #[test]
    fn bilevel_threshold_packs_bits_msb_first() {
        let gray = [0u8, 255, 0, 255, 255, 0, 0, 0, 255, 255]; // 10 px, one row
        let bw = RawImage::bilevel_from_gray8(10, 1, &gray, 128).unwrap();
        assert_eq!(bw.data, vec![0b0101_1000, 0b1100_0000]);
        assert!(RawImage::bilevel_from_gray8(10, 2, &gray, 128).is_err());
        assert!(RawImage::gray1(10, 1, vec![0]).is_err());
        assert!(RawImage::gray8(0, 1, vec![]).is_err());
    }

    #[test]
    fn output_streams_page_by_page() {
        // After each page the bytes are already in the sink: nothing is buffered
        // until `finish`, so memory does not grow with the page count.
        let j = page_jpeg(1);
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        let mut last = b.bytes_written();
        for _ in 0..5 {
            b.add_jpeg_page(&j, 300, 0).unwrap();
            let now = b.bytes_written();
            assert!(now >= last + j.len() as u64);
            last = now;
        }
        let sink = b.finish().unwrap();
        assert!(sink.data.len() as u64 > last);
    }

    #[test]
    fn bad_input_is_rejected() {
        let j = page_jpeg(1);
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        assert!(b.add_jpeg_page(&j, 0, 0).is_err());
        assert!(b.add_jpeg_page(&j, 300, 45).is_err());
        assert!(b.add_jpeg_page(b"junk", 300, 0).is_err());
        let tight = Limits {
            max_pixels: 100,
            ..Limits::default()
        };
        let mut t = PdfBuilder::new(Probe { data: vec![] }, tight).unwrap();
        assert!(matches!(t.add_jpeg_page(&j, 300, 0), Err(Error::Image(_))));
        assert!(b.finish().is_err(), "no pages");
    }

    #[test]
    fn large_documents_have_a_valid_xref() {
        let j = jpeg_gray(16, 16, |_, _| 200);
        let mut b = PdfBuilder::new(Probe { data: vec![] }, Limits::default()).unwrap();
        for _ in 0..120 {
            b.add_jpeg_page(&j, 300, 0).unwrap();
        }
        let pdf = b.finish().unwrap().data;
        let doc = Document::load_mem(&pdf).unwrap();
        assert_eq!(doc.get_pages().len(), 120);
    }
}
