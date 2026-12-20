//! Shared helpers for the integration tests.
#![allow(dead_code, missing_docs)]

use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use time::OffsetDateTime;
use wendeblatt_core::config::{ColorMode, Mode, PaperSize, TrailingBlankPolicy};
use wendeblatt_core::session::Options;

pub(crate) fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

pub(crate) fn options(mode: Mode) -> Options {
    Options {
        profile_slug: "test".into(),
        mode,
        scanner: Some("url:http://scanner.example/eSCL".into()),
        resolution_dpi: 300,
        color_mode: ColorMode::Greyscale,
        reverse_back_order: true,
        rotate_back_180: false,
        blank_threshold: 0.005,
        paper_size: PaperSize::AdfMax,
        bw_threshold: 128,
        trailing_blank_back: TrailingBlankPolicy::Ask,
    }
}

/// A greyscale JPEG whose content encodes `tag`, so pages are distinguishable.
pub(crate) fn page_jpeg(tag: u8, blank: bool) -> Vec<u8> {
    let (w, h) = (120u32, 160u32);
    let mut raw = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let ink =
                !blank && (20..100).contains(&x) && (30..30 + 40 + u32::from(tag)).contains(&y);
            raw.push(if ink { 15 } else { 245 });
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90)
        .write_image(&raw, w, h, ColorType::L8.into())
        .unwrap();
    out
}

/// A baseline YCbCr 4:4:4 JPEG of a uniform mid-grey page of `width` x `height`
/// pixels (both multiples of 16), built without ever holding the pixels: the
/// header comes from a tiny encoded image and the entropy-coded data is the
/// repeated code of one zero-coefficient MCU. A page of the pixel limit is thus a
/// few MB on disk and cheap to create, which lets tests feed limit-sized pages
/// through the pipeline and measure memory (CRV-02).
pub(crate) fn solid_grey_jpeg(width: u32, height: u32) -> Vec<u8> {
    assert!(
        width.trailing_zeros() >= 4
            && height.trailing_zeros() >= 4
            && width < 65536
            && height < 65536
    );
    let raw = vec![128u8; 16 * 16 * 3];
    let mut small = Vec::new();
    JpegEncoder::new_with_quality(&mut small, 90)
        .write_image(&raw, 16, 16, ColorType::Rgb8.into())
        .unwrap();
    let find = |m: u8| small.windows(2).position(|w| w == [0xFF, m]).unwrap();
    let (sof, sos) = (find(0xC0), find(0xDA));
    let sos_len = usize::from(u16::from_be_bytes([small[sos + 2], small[sos + 3]]));
    let mut out = small[..sos + 2 + sos_len].to_vec();
    out[sof + 5..sof + 7].copy_from_slice(&u16::try_from(height).unwrap().to_be_bytes());
    out[sof + 7..sof + 9].copy_from_slice(&u16::try_from(width).unwrap().to_be_bytes());
    // Four 8x8 MCUs (three zero blocks each) are exactly these 7 bytes with the
    // standard Huffman tables of the encoder; 16 x 16 pixels are four MCUs.
    let four_mcus = &small[small.len() - 2 - 7..small.len() - 2];
    assert_eq!(four_mcus, [0x28, 0x00, 0xA0, 0x02, 0x80, 0x0A, 0x00]);
    for _ in 0..(width / 16) * (height / 16) {
        out.extend_from_slice(four_mcus);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// Peak resident set size of this process in KiB (`VmHWM`), Linux only.
#[cfg(target_os = "linux")]
pub(crate) fn peak_rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// Resets the peak of [`peak_rss_kib`] to the current size, so that a test can
/// attribute the peak to what it does next (`/proc/self/clear_refs`, Linux 4.0+).
/// Returns `false` if the kernel refuses; the caller then skips the assertion.
#[cfg(target_os = "linux")]
pub(crate) fn reset_peak_rss() -> bool {
    std::fs::write("/proc/self/clear_refs", "5").is_ok()
}
