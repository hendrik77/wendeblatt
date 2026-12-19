//! Generated test pages: greyscale JPEGs with a visible page number.
//!
//! The width of the image is `BASE_WIDTH + tag`, so a page can be identified from
//! its JPEG header alone (and, after PDF assembly, from the image XObject), which
//! makes the order of an exported PDF verifiable without image decoding.

use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};

/// Width of a page with tag 0; the tag is added to it.
pub const BASE_WIDTH: u32 = 100;
/// Height of every generated page.
pub const HEIGHT: u32 = 150;

/// 5x7 glyphs for the digits 0 to 9, one `u8` row each (bit 4 is the left pixel).
const GLYPHS: [[u8; 7]; 10] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
];

const SCALE: u32 = 5;

/// The image width a page with `tag` has.
pub fn width_for_tag(tag: u32) -> u32 {
    BASE_WIDTH + tag
}

/// The tag encoded in an image width, if it is one of ours.
pub fn tag_for_width(width: u32) -> Option<u32> {
    width.checked_sub(BASE_WIDTH)
}

/// Renders a page: white paper with the decimal `tag` in black digits, or an
/// all-white page if `blank`.
///
/// # Panics
/// Never in practice: encoding a small in-memory greyscale image cannot fail.
pub fn render_page(tag: u32, blank: bool) -> Vec<u8> {
    let (w, h) = (width_for_tag(tag), HEIGHT);
    let mut raw = vec![245u8; (w * h) as usize];
    if !blank {
        let text = tag.to_string();
        let mut x0 = 12u32;
        for ch in text.bytes() {
            let glyph = &GLYPHS[usize::from(ch - b'0')];
            for (row, bits) in (0u32..).zip(glyph.iter()) {
                for col in 0..5u32 {
                    if bits & (1 << (4 - col)) != 0 {
                        for dy in 0..SCALE {
                            for dx in 0..SCALE {
                                let x = x0 + col * SCALE + dx;
                                let y = 24 + row * SCALE + dy;
                                if x < w && y < h {
                                    raw[(y * w + x) as usize] = 20;
                                }
                            }
                        }
                    }
                }
            }
            x0 += 6 * SCALE;
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 85)
        .write_image(&raw, w, h, ColorType::L8.into())
        .expect("encoding an in-memory greyscale image cannot fail");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_width_identifies_the_tag() {
        let jpeg = render_page(7, false);
        let info = wendeblatt_core::jpeg::parse_header(&jpeg).unwrap();
        assert_eq!(info.width, width_for_tag(7));
        assert_eq!(tag_for_width(info.width), Some(7));
        assert_eq!(info.height, HEIGHT);
    }

    #[test]
    fn blank_pages_are_blank_and_numbered_pages_are_not() {
        let limits = wendeblatt_core::Limits::default();
        let blank =
            wendeblatt_core::blank::analyze_jpeg(&render_page(3, true), 0.005, &limits).unwrap();
        assert!(blank.blank);
        for tag in [1, 9, 10, 42] {
            let page =
                wendeblatt_core::blank::analyze_jpeg(&render_page(tag, false), 0.005, &limits)
                    .unwrap();
            assert!(!page.blank, "tag {tag} ink {}", page.ink_fraction);
        }
    }
}
