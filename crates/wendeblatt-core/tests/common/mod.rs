//! Shared helpers for the integration tests.
#![allow(dead_code, missing_docs)]

use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use time::OffsetDateTime;
use wendeblatt_core::config::{ColorMode, Mode, TrailingBlankPolicy};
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
