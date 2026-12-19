//! Minimal JPEG header inspection (no decoding).
//!
//! Scanner JPEGs are embedded unmodified in the PDF (ADR 0007), so all that is
//! needed is the pixel size, the number of components and a sanity check that the
//! file is a complete, supported JPEG. Anything else is rejected, never repaired.

use crate::error::{Error, Result};

/// Facts read from a JPEG header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegInfo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Number of colour components: 1 (greyscale) or 3 (YCbCr/RGB).
    pub components: u8,
    /// Whether the file is progressive (SOF2). PDF `DCTDecode` supports it.
    pub progressive: bool,
}

impl JpegInfo {
    /// Number of pixels (`width * height`).
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

fn reject(msg: &str) -> Error {
    Error::Image(msg.to_string())
}

/// Parses the header of a JPEG file held in memory.
///
/// Accepts baseline (SOF0), extended sequential (SOF1) and progressive (SOF2)
/// Huffman JPEGs with 8-bit precision and 1 or 3 components, and requires the file
/// to end with an EOI marker (trailing zero padding is tolerated).
///
/// # Errors
/// [`Error::Image`] for anything else (not a JPEG, truncated, arithmetic coding,
/// lossless, 12-bit, CMYK, zero dimensions).
pub fn parse_header(data: &[u8]) -> Result<JpegInfo> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return Err(reject("not a JPEG (missing SOI)"));
    }
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
    if end < 4 || data[end - 2] != 0xFF || data[end - 1] != 0xD9 {
        return Err(reject("truncated JPEG (missing EOI)"));
    }

    let mut pos = 2usize;
    loop {
        // Find the next marker: 0xFF followed by a non-0xFF, non-zero byte.
        while pos < data.len() && data[pos] != 0xFF {
            pos += 1;
        }
        while pos < data.len() && data[pos] == 0xFF {
            pos += 1;
        }
        let Some(&marker) = data.get(pos) else {
            return Err(reject("JPEG ends before the frame header"));
        };
        pos += 1;
        match marker {
            // Standalone markers without a length.
            0x00 | 0x01 | 0xD0..=0xD8 => {}
            0xD9 => return Err(reject("JPEG has no frame header")),
            0xDA => return Err(reject("JPEG scan before frame header")),
            _ => {
                let Some(len_bytes) = data.get(pos..pos + 2) else {
                    return Err(reject("truncated JPEG segment"));
                };
                let len = usize::from(u16::from_be_bytes([len_bytes[0], len_bytes[1]]));
                if len < 2 || pos + len > data.len() {
                    return Err(reject("invalid JPEG segment length"));
                }
                let segment = &data[pos + 2..pos + len];
                match marker {
                    0xC0..=0xC2 => return parse_sof(marker, segment),
                    // Lossless, differential, arithmetic-coded frames.
                    0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                        return Err(reject("unsupported JPEG coding process"));
                    }
                    _ => {}
                }
                pos += len;
            }
        }
    }
}

fn parse_sof(marker: u8, seg: &[u8]) -> Result<JpegInfo> {
    if seg.len() < 6 {
        return Err(reject("truncated JPEG frame header"));
    }
    let precision = seg[0];
    let height = u32::from(u16::from_be_bytes([seg[1], seg[2]]));
    let width = u32::from(u16::from_be_bytes([seg[3], seg[4]]));
    let components = seg[5];
    if precision != 8 {
        return Err(reject("unsupported JPEG precision (only 8 bit)"));
    }
    if width == 0 || height == 0 {
        return Err(reject("JPEG has a zero dimension"));
    }
    if components != 1 && components != 3 {
        return Err(reject(
            "unsupported JPEG component count (only greyscale and colour)",
        ));
    }
    if seg.len() < 6 + 3 * usize::from(components) {
        return Err(reject("truncated JPEG frame header"));
    }
    Ok(JpegInfo {
        width,
        height,
        components,
        progressive: marker == 0xC2,
    })
}

#[cfg(test)]
pub(crate) fn synthetic_header(sof: u8, precision: u8, w: u16, h: u16, comps: u8) -> Vec<u8> {
    let mut v = vec![0xFF, 0xD8];
    // APP0 filler segment to exercise segment skipping.
    v.extend([0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00]);
    v.extend([0xFF, sof]);
    let len = 8 + 3 * u16::from(comps);
    v.extend(len.to_be_bytes());
    v.push(precision);
    v.extend(h.to_be_bytes());
    v.extend(w.to_be_bytes());
    v.push(comps);
    for i in 0..comps {
        v.extend([i + 1, 0x11, 0]);
    }
    v.extend([0xFF, 0xDA, 0x00, 0x02]);
    v.extend([0xFF, 0xD9]);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_baseline_and_progressive() {
        let b = parse_header(&synthetic_header(0xC0, 8, 2480, 3508, 3)).unwrap();
        assert_eq!(
            (b.width, b.height, b.components, b.progressive),
            (2480, 3508, 3, false)
        );
        assert_eq!(b.pixels(), 2480 * 3508);
        let p = parse_header(&synthetic_header(0xC2, 8, 10, 20, 1)).unwrap();
        assert!(p.progressive);
        assert_eq!(p.components, 1);
    }

    #[test]
    fn tolerates_trailing_zero_padding() {
        let mut v = synthetic_header(0xC0, 8, 10, 10, 1);
        v.extend([0, 0, 0]);
        assert!(parse_header(&v).is_ok());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_header(b"").is_err());
        assert!(parse_header(b"GIF89a....").is_err());
        assert!(
            parse_header(&synthetic_header(0xC9, 8, 10, 10, 1)).is_err(),
            "arithmetic"
        );
        assert!(
            parse_header(&synthetic_header(0xC3, 8, 10, 10, 1)).is_err(),
            "lossless"
        );
        assert!(
            parse_header(&synthetic_header(0xC0, 12, 10, 10, 1)).is_err(),
            "12 bit"
        );
        assert!(
            parse_header(&synthetic_header(0xC0, 8, 10, 10, 4)).is_err(),
            "cmyk"
        );
        assert!(
            parse_header(&synthetic_header(0xC0, 8, 0, 10, 1)).is_err(),
            "zero width"
        );
        let mut trunc = synthetic_header(0xC0, 8, 10, 10, 1);
        trunc.truncate(trunc.len() - 2);
        assert!(parse_header(&trunc).is_err(), "no EOI");
        // A segment whose length points past the end of the data.
        assert!(parse_header(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 0xFF, 0xD9]).is_err());
    }

    #[test]
    fn never_panics_on_arbitrary_prefixes() {
        let full = synthetic_header(0xC0, 8, 100, 100, 3);
        for n in 0..full.len() {
            let _ = parse_header(&full[..n]);
        }
    }
}
