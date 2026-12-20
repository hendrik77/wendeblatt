//! Client-side black and white (spec FR-1): a greyscale scan is cut to 1 bit per pixel.
//!
//! Most scanners do not offer `BlackAndWhite1` on the feeder (CR-11), so the profile
//! scans 8-bit greyscale and the page is thresholded when the PDF is built. The page
//! file on disk stays the scanner's JPEG (blank detection and the session store are
//! unchanged); the PDF embeds the thresholded image losslessly as 1-bit Flate.
//!
//! **Memory:** unlike the JPEG passthrough, this decodes one page at full size, one
//! byte per pixel, and packs it right away; at most one page is in memory at a time,
//! and the pixel limit of the profile bounds it (64 MB at the default limit). A colour
//! JPEG (a scanner that ignored the greyscale request) is accepted only up to
//! [`MAX_COLOUR_PIXELS`] because it needs three bytes per pixel while decoding.

use crate::error::{Error, Result};
use crate::jpeg;
use crate::limits::Limits;
use crate::pdf::RawImage;

/// Largest colour JPEG that is thresholded (3 bytes per pixel while decoding).
pub const MAX_COLOUR_PIXELS: u64 = 24_000_000;

/// Decodes a scanner JPEG and thresholds it: a pixel at or above `threshold` becomes
/// white, a darker one black.
///
/// # Errors
/// [`Error::Image`] if the JPEG violates the limits or cannot be decoded.
pub fn bilevel_from_jpeg(jpeg_bytes: &[u8], threshold: u8, limits: &Limits) -> Result<RawImage> {
    let info = jpeg::parse_header(jpeg_bytes)?;
    if info.pixels() > limits.max_pixels {
        return Err(Error::Image("page exceeds the pixel limit".into()));
    }
    if info.components != 1 && info.pixels() > MAX_COLOUR_PIXELS {
        return Err(Error::Image(
            "a colour page is too large to convert to black and white; scan in greyscale".into(),
        ));
    }
    let decode_err = |e: jpeg_decoder::Error| Error::Image(format!("JPEG cannot be decoded: {e}"));
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(jpeg_bytes));
    let pixels = decoder.decode().map_err(decode_err)?;
    let meta = decoder
        .info()
        .ok_or_else(|| Error::Image("JPEG has no image information".into()))?;
    let (width, height) = (u32::from(meta.width), u32::from(meta.height));
    let grey: Vec<u8> = match meta.pixel_format {
        jpeg_decoder::PixelFormat::L8 => pixels,
        jpeg_decoder::PixelFormat::RGB24 => pixels
            .chunks_exact(3)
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
    RawImage::bilevel_from_gray8(width, height, &grey, threshold)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blank::testutil::{jpeg_gray, jpeg_rgb};

    #[test]
    fn dark_pixels_become_black_and_light_ones_white() {
        // Left half black, right half white (JPEG ringing is far from the cut-off).
        let jpeg = jpeg_gray(64, 32, |x, _| if x < 32 { 20 } else { 235 });
        let img = bilevel_from_jpeg(&jpeg, 128, &Limits::default()).unwrap();
        assert_eq!((img.width(), img.height()), (64, 32));
        let row = &img.data()[..8];
        assert_eq!(&row[..4], &[0, 0, 0, 0]);
        assert_eq!(&row[4..], &[0xff, 0xff, 0xff, 0xff]);
    }

    #[test]
    fn the_threshold_moves_the_cut_off() {
        let jpeg = jpeg_gray(16, 16, |_, _| 150);
        let white = bilevel_from_jpeg(&jpeg, 100, &Limits::default()).unwrap();
        assert!(white.data().iter().all(|b| *b == 0xff));
        let black = bilevel_from_jpeg(&jpeg, 200, &Limits::default()).unwrap();
        assert!(black.data().iter().all(|b| *b == 0));
    }

    #[test]
    fn colour_pages_are_converted_by_luma_and_limits_are_enforced() {
        let jpeg = jpeg_rgb(16, 16, |_, _| [240, 240, 240]);
        let img = bilevel_from_jpeg(&jpeg, 128, &Limits::default()).unwrap();
        assert!(img.data().iter().all(|b| *b == 0xff));
        let tiny = Limits {
            max_pixels: 100,
            ..Limits::default()
        };
        assert!(bilevel_from_jpeg(&jpeg, 128, &tiny).is_err());
        assert!(bilevel_from_jpeg(b"junk", 128, &Limits::default()).is_err());
    }
}
