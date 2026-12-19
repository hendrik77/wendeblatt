//! AC-24 (PDF part, spec 10.8): a 100-page 300 dpi job is written within the
//! memory budget because only one page is in memory at a time.
//!
//! Linux only (reads `VmHWM` from `/proc/self/status`). This file holds a single
//! test so that the process peak is attributable to it.
#![cfg(target_os = "linux")]

use std::io::BufWriter;

use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use wendeblatt_core::Limits;
use wendeblatt_core::pdf::PdfBuilder;

fn peak_rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[test]
fn hundred_a4_pages_at_300_dpi_stay_far_below_the_budget() {
    // A4 at 300 dpi greyscale with texture, so the JPEG is a realistic few MB.
    let (w, h) = (2480u32, 3508u32);
    let mut raw = Vec::with_capacity((w * h) as usize);
    let mut seed = 12345u32;
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((seed >> 24) & 0x1F) as u8;
            raw.push(if (x / 40 + y / 40) % 7 == 0 {
                40 + noise
            } else {
                220 + noise
            });
        }
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 80)
        .write_image(&raw, w, h, ColorType::L8.into())
        .unwrap();
    drop(raw);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("job.pdf");
    let before = peak_rss_kib();
    let file = BufWriter::new(std::fs::File::create(&path).unwrap());
    let mut builder = PdfBuilder::new(file, Limits::default()).unwrap();
    for _ in 0..100 {
        builder.add_jpeg_page(&jpeg, 300, 0).unwrap();
    }
    builder.finish().unwrap();
    let after = peak_rss_kib();

    let size = std::fs::metadata(&path).unwrap().len();
    assert!(size >= 100 * jpeg.len() as u64, "all pages embedded");
    let growth_mib = after.saturating_sub(before) / 1024;
    let total_mib = after / 1024;
    // The PDF is far larger than the memory growth: nothing is accumulated.
    assert!(
        growth_mib * 4 < size / (1024 * 1024) + 16,
        "grew {growth_mib} MiB for {size} bytes"
    );
    assert!(
        total_mib < 300,
        "peak RSS {total_mib} MiB exceeds the 300 MB budget"
    );
}
