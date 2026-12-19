//! Blank-page marking (spec FR-3, ADR 0011 appendix "Blank threshold").
//!
//! The detector only **marks**; it never changes the page order or removes a page.
//! It is a coverage heuristic on a downscaled greyscale copy:
//!
//! 1. reduce to at most [`MAX_EDGE`] pixels on the long edge by area averaging
//!    (averaging also suppresses scanner speckle),
//! 2. ignore a [`MARGIN_PERCENT`] percent margin on each side (edge shadows, punch
//!    holes),
//! 3. take the 90th percentile of the remaining grey values as the paper level,
//! 4. a pixel is *ink* if it is at least [`INK_DELTA`] levels darker than the paper
//!    level, or darker than [`ABSOLUTE_DARK`] (so a solid black page is not blank),
//! 5. the page is blank if the ink fraction is at most the threshold.

use crate::error::{Error, Result};
use crate::jpeg;
use crate::limits::Limits;

/// Longest edge of the analysis image in pixels.
pub const MAX_EDGE: usize = 256;
/// Margin ignored on each side, in percent of the dimension.
pub const MARGIN_PERCENT: usize = 3;
/// Levels (of 255) a pixel must be darker than the paper level to count as ink.
pub const INK_DELTA: u8 = 48;
/// Pixels darker than this always count as ink.
pub const ABSOLUTE_DARK: u8 = 64;

/// Largest progressive JPEG (in pixels) that is analysed. A progressive file keeps
/// all coefficients (2 bytes per sample) in memory whatever the decode scale, which
/// at the general pixel limit would exceed the memory budget; scanners deliver
/// baseline JPEGs, so larger progressive pages are rejected (exit 14).
pub const PROGRESSIVE_MAX_PIXELS: u64 = 16_000_000;

/// Result of the analysis of one page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlankReport {
    /// Fraction of ink pixels in `0.0..=1.0`.
    pub ink_fraction: f32,
    /// `ink_fraction <= threshold`.
    pub blank: bool,
}

/// Analyses an 8-bit greyscale image (`data.len() == width * height`).
///
/// # Panics
/// Panics if `data.len() != width * height` (a programming error).
#[allow(clippy::cast_possible_truncation)] // ratio in 0..=1 narrowed to f32
pub fn analyze_gray(data: &[u8], width: usize, height: usize, threshold: f64) -> BlankReport {
    assert_eq!(data.len(), width * height, "grey image size mismatch");
    if width == 0 || height == 0 {
        return BlankReport {
            ink_fraction: 0.0,
            blank: true,
        };
    }
    let (small, tw, th) = downscale(data, width, height);

    let mx = tw * MARGIN_PERCENT / 100;
    let my = th * MARGIN_PERCENT / 100;
    let (x0, x1, y0, y1) = (mx, tw - mx, my, th - my);
    let (x0, x1, y0, y1) = if x1 > x0 && y1 > y0 {
        (x0, x1, y0, y1)
    } else {
        (0, tw, 0, th)
    };

    let mut histogram = [0u32; 256];
    for y in y0..y1 {
        for &v in &small[y * tw + x0..y * tw + x1] {
            histogram[usize::from(v)] += 1;
        }
    }
    let total = u32::try_from((x1 - x0) * (y1 - y0)).unwrap_or(u32::MAX);
    // 90th percentile.
    let target = u32::try_from((u64::from(total) * 90).div_ceil(100)).unwrap_or(u32::MAX);
    let mut seen = 0u32;
    let mut paper = 255u8;
    for (level, &count) in histogram.iter().enumerate() {
        seen += count;
        if seen >= target {
            paper = u8::try_from(level).unwrap_or(255);
            break;
        }
    }
    let relative_limit = paper.saturating_sub(INK_DELTA);
    let ink: u32 = histogram
        .iter()
        .enumerate()
        .filter(|(level, _)| {
            let l = u8::try_from(*level).unwrap_or(255);
            l < relative_limit || l < ABSOLUTE_DARK
        })
        .map(|(_, &c)| c)
        .sum();
    let ink_fraction = (f64::from(ink) / f64::from(total)) as f32;
    BlankReport {
        ink_fraction,
        blank: f64::from(ink_fraction) <= threshold,
    }
}

/// Area-averaging reduction to at most [`MAX_EDGE`] pixels on the long edge.
fn downscale(data: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let long = width.max(height);
    if long <= MAX_EDGE {
        return (data.to_vec(), width, height);
    }
    let tw = (width * MAX_EDGE / long).max(1);
    let th = (height * MAX_EDGE / long).max(1);
    let mut out = vec![0u8; tw * th];
    for ty in 0..th {
        let sy0 = ty * height / th;
        let sy1 = ((ty + 1) * height / th).max(sy0 + 1).min(height);
        for tx in 0..tw {
            let sx0 = tx * width / tw;
            let sx1 = ((tx + 1) * width / tw).max(sx0 + 1).min(width);
            let mut sum = 0u64;
            for sy in sy0..sy1 {
                sum += data[sy * width + sx0..sy * width + sx1]
                    .iter()
                    .map(|&v| u64::from(v))
                    .sum::<u64>();
            }
            let n = ((sy1 - sy0) * (sx1 - sx0)) as u64;
            out[ty * tw + tx] = u8::try_from(sum / n).unwrap_or(255);
        }
    }
    (out, tw, th)
}

/// Decodes a scanner JPEG **at reduced scale** and analyses it. The header is
/// checked against `limits` before any decoding. The decoder scales in the DCT
/// domain (1/2, 1/4 or 1/8) so that the analysis image stays at about
/// [`MAX_EDGE`] pixels on the long edge or more, and a page of the pixel limit is
/// never held as full-size pixels (spec 10.8, CRV-02). Only the luma plane that
/// the analysis needs is kept.
///
/// # Errors
/// [`Error::Image`] if the JPEG violates the limits or cannot be decoded.
pub fn analyze_jpeg(jpeg_bytes: &[u8], threshold: f64, limits: &Limits) -> Result<BlankReport> {
    let info = jpeg::parse_header(jpeg_bytes)?;
    if info.pixels() > limits.max_pixels {
        return Err(Error::Image("page exceeds the pixel limit".into()));
    }
    if info.progressive && info.pixels() > PROGRESSIVE_MAX_PIXELS {
        return Err(Error::Image(format!(
            "progressive JPEG pages are limited to {PROGRESSIVE_MAX_PIXELS} pixels"
        )));
    }
    let decode_err = |e: jpeg_decoder::Error| Error::Image(format!("JPEG cannot be decoded: {e}"));
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(jpeg_bytes));
    let edge = u16::try_from(MAX_EDGE).unwrap_or(u16::MAX);
    decoder.scale(edge, edge).map_err(decode_err)?;
    let pixels = decoder.decode().map_err(decode_err)?;
    let meta = decoder
        .info()
        .ok_or_else(|| Error::Image("JPEG has no image information".into()))?;
    let (width, height) = (usize::from(meta.width), usize::from(meta.height));
    let grey = match meta.pixel_format {
        jpeg_decoder::PixelFormat::L8 => pixels,
        jpeg_decoder::PixelFormat::RGB24 => pixels
            .chunks_exact(3)
            // ITU-R BT.601 luma in integer arithmetic.
            .map(|p| {
                let y =
                    (299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2])) / 1000;
                u8::try_from(y).unwrap_or(255)
            })
            .collect(),
        other => {
            return Err(Error::Image(format!(
                "unsupported JPEG pixel format {other:?}"
            )));
        }
    };
    if grey.len() != width * height {
        return Err(Error::Image("decoded image has an unexpected size".into()));
    }
    Ok(analyze_gray(&grey, width, height, threshold))
}

#[cfg(test)]
pub(crate) mod testutil {
    use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};

    /// Encodes an 8-bit greyscale image as a baseline JPEG.
    pub(crate) fn jpeg_gray(w: u32, h: u32, pixel: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let mut raw = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                raw.push(pixel(x, y));
            }
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .write_image(&raw, w, h, ColorType::L8.into())
            .expect("encode");
        out
    }

    /// Encodes an RGB image as a baseline JPEG.
    pub(crate) fn jpeg_rgb(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut raw = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                raw.extend(pixel(x, y));
            }
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .write_image(&raw, w, h, ColorType::Rgb8.into())
            .expect("encode");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    const T: f64 = 0.005;

    fn grey(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect()
    }

    #[test]
    fn white_page_is_blank() {
        let img = grey(600, 800, |_, _| 250);
        let r = analyze_gray(&img, 600, 800, T);
        assert!(r.blank);
        assert!(r.ink_fraction < 0.001);
    }

    #[test]
    fn page_with_a_text_block_is_not_blank() {
        // A dark block covering about 6 percent of the page.
        let img = grey(600, 800, |x, y| {
            if (100..250).contains(&x) && (100..260).contains(&y) {
                20
            } else {
                245
            }
        });
        let r = analyze_gray(&img, 600, 800, T);
        assert!(!r.blank);
        assert!(
            r.ink_fraction > 0.04 && r.ink_fraction < 0.1,
            "{}",
            r.ink_fraction
        );
    }

    #[test]
    fn sparse_speckle_does_not_defeat_blank_detection() {
        // 12 isolated black pixels in a 600x800 white page: averaging removes them.
        let img = grey(
            600,
            800,
            |x, y| if x % 97 == 3 && y % 211 == 5 { 0 } else { 250 },
        );
        assert!(analyze_gray(&img, 600, 800, T).blank);
    }

    #[test]
    fn grey_tinted_paper_is_still_blank() {
        let img = grey(600, 800, |_, _| 190);
        assert!(analyze_gray(&img, 600, 800, T).blank);
    }

    #[test]
    fn scanner_edge_shadow_is_ignored_by_the_margin() {
        // A dark band of 2 percent at the left and right edges.
        let img = grey(500, 700, |x, _| if x < 10 || x >= 490 { 30 } else { 248 });
        assert!(analyze_gray(&img, 500, 700, T).blank);
    }

    #[test]
    fn solid_black_page_is_not_blank() {
        let img = grey(300, 300, |_, _| 0);
        let r = analyze_gray(&img, 300, 300, T);
        assert!(!r.blank);
        assert!((r.ink_fraction - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn threshold_decides_the_borderline() {
        // About 1 percent ink.
        let img = grey(600, 800, |x, y| {
            if (200..260).contains(&x) && (300..380).contains(&y) {
                10
            } else {
                250
            }
        });
        let r = analyze_gray(&img, 600, 800, T);
        assert!(!r.blank);
        assert!(analyze_gray(&img, 600, 800, 0.05).blank);
        assert!(!analyze_gray(&img, 600, 800, 0.0).blank);
    }

    #[test]
    fn tiny_and_empty_images_do_not_panic() {
        assert!(analyze_gray(&[], 0, 0, T).blank);
        assert!(analyze_gray(&[255], 1, 1, T).blank);
        assert!(!analyze_gray(&[0], 1, 1, T).blank);
        let _ = analyze_gray(&grey(3, 2, |x, _| (x * 80) as u8), 3, 2, T);
        let _ = analyze_gray(&grey(1000, 1, |_, _| 7), 1000, 1, T);
    }

    #[test]
    fn jpeg_round_trip() {
        let white = jpeg_gray(300, 400, |_, _| 245);
        assert!(analyze_jpeg(&white, T, &Limits::default()).unwrap().blank);
        let text = jpeg_rgb(300, 400, |x, y| {
            if (50..150).contains(&x) && (60..160).contains(&y) {
                [10, 10, 10]
            } else {
                [240, 240, 240]
            }
        });
        assert!(!analyze_jpeg(&text, T, &Limits::default()).unwrap().blank);
    }

    #[test]
    fn jpeg_limits_and_garbage_are_rejected() {
        let jpg = jpeg_gray(300, 400, |_, _| 245);
        let tight = Limits {
            max_pixels: 1_000_000,
            ..Limits::default()
        };
        assert!(analyze_jpeg(&jpg, T, &tight).is_ok());
        // Valid header but absurd dimensions (header-only synthetic file).
        let huge = jpeg::synthetic_header(0xC0, 8, 65535, 65535, 1);
        assert!(matches!(
            analyze_jpeg(&huge, T, &Limits::default()),
            Err(Error::Image(_))
        ));
        assert!(analyze_jpeg(b"not a jpeg", T, &Limits::default()).is_err());
        // Header fine, entropy data missing: decode must fail cleanly.
        let broken = jpeg::synthetic_header(0xC0, 8, 20, 20, 1);
        assert!(analyze_jpeg(&broken, T, &Limits::default()).is_err());
    }
}
