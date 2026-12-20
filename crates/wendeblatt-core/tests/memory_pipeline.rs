//! AC-24 (spec 10.8, CRV-02, CRV-T2): the real pipeline stays within the 300 MB
//! budget. Pages go through `SessionGuard::add_page` (header check, **blank
//! detection with a JPEG decode**, atomic write, manifest) and then into the PDF,
//! including a page of exactly the default pixel limit.
//!
//! Linux only (`VmHWM`). Peak resets use `/proc/self/clear_refs`; if the kernel
//! refuses, the test is skipped rather than reporting a meaningless number.
#![cfg(target_os = "linux")]

mod common;

use common::{now, options, peak_rss_kib, reset_peak_rss, solid_grey_jpeg};
use wendeblatt_core::Limits;
use wendeblatt_core::config::Mode;
use wendeblatt_core::pdf;
use wendeblatt_core::session::{PassNo, SessionStore};

const BUDGET_MIB: u64 = 300;

/// The largest square page (multiple of 16 per side) within `max_pixels`.
fn limit_sized_side(max_pixels: u64) -> u32 {
    let mut side = 16u32;
    while u64::from(side + 16) * u64::from(side + 16) <= max_pixels {
        side += 16;
    }
    side
}

#[test]
fn a_page_of_the_default_pixel_limit_is_analysed_within_the_budget() {
    let limits = Limits::default();
    let side = limit_sized_side(limits.max_pixels);
    let jpeg = solid_grey_jpeg(side, side);
    assert!(u64::from(side) * u64::from(side) <= limits.max_pixels);
    // The limit is meant to admit a real scan: A4 at 600 dpi in colour (35 Mpx).
    assert!(
        limits.max_pixels >= 4960 * 7016,
        "A4 at 600 dpi must be allowed"
    );

    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::open(dir.path().join("store")).unwrap();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    g.begin_pass(PassNo::One, false, now()).unwrap();

    if !reset_peak_rss() {
        eprintln!("skipped: cannot reset VmHWM");
        return;
    }
    let started = peak_rss_kib();
    let record = g.add_page(PassNo::One, &jpeg, now()).unwrap();
    let peak_mib = peak_rss_kib() / 1024;
    assert_eq!(record.blank, Some(true), "a uniform page is blank");
    assert_eq!(
        u64::from(record.width_px) * u64::from(record.height_px),
        u64::from(side) * u64::from(side)
    );
    assert!(
        peak_mib < BUDGET_MIB / 2,
        "analysing a limit-sized page peaked at {peak_mib} MiB (started at {} MiB); budget {BUDGET_MIB} MB with margin",
        started / 1024
    );
}

#[test]
fn a_hundred_a4_pages_through_receive_blank_detection_and_pdf_stay_within_the_budget() {
    // A4 at 300 dpi, 3-component: the realistic job of AC-24.
    let jpeg = solid_grey_jpeg(2480, 3504);
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::open(dir.path().join("store")).unwrap();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    g.begin_pass(PassNo::One, false, now()).unwrap();
    if !reset_peak_rss() {
        eprintln!("skipped: cannot reset VmHWM");
        return;
    }
    for _ in 0..100 {
        g.add_page(PassNo::One, &jpeg, now()).unwrap();
    }
    g.finish_pass(PassNo::One, now()).unwrap();
    let out = dir.path().join("job.pdf");
    let summary =
        pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, true, false)
            .unwrap();
    let peak_mib = peak_rss_kib() / 1024;
    assert_eq!(summary.pages, 100);
    assert!(
        peak_mib < BUDGET_MIB,
        "peak RSS {peak_mib} MiB exceeds the {BUDGET_MIB} MB budget"
    );
}

#[test]
fn a_large_progressive_page_is_rejected_before_it_is_decoded() {
    // Progressive decoding keeps all coefficients: refuse it above 16 Mpx.
    let mut jpeg = solid_grey_jpeg(8000, 8000);
    let sof = jpeg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    jpeg[sof + 1] = 0xC2;
    let started = std::time::Instant::now();
    let err = wendeblatt_core::blank::analyze_jpeg(&jpeg, 0.005, &Limits::default()).unwrap_err();
    assert!(err.to_string().contains("progressive"), "{err}");
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn black_and_white_conversion_of_a_limit_sized_page_stays_within_the_budget() {
    // The B/W path decodes at full size (1 byte per pixel); the default pixel limit
    // bounds it (spec 10.8).
    use wendeblatt_core::config::ColorMode;
    let limits = Limits::default();
    let side = limit_sized_side(limits.max_pixels);
    let jpeg = {
        use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
        let raw = vec![200u8; side as usize * side as usize];
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 80)
            .write_image(&raw, side, side, ColorType::L8.into())
            .unwrap();
        out
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::open(dir.path().join("store")).unwrap();
    let mut opts = options(Mode::Simplex);
    opts.color_mode = ColorMode::Bw;
    let mut g = store.create_session(opts, now()).unwrap();
    g.begin_pass(PassNo::One, false, now()).unwrap();
    g.add_page(PassNo::One, &jpeg, now()).unwrap();
    g.finish_pass(PassNo::One, now()).unwrap();
    if !reset_peak_rss() {
        eprintln!("skipped: cannot reset VmHWM");
        return;
    }
    let out = dir.path().join("bw.pdf");
    pdf::export_session_pdf(g.dir(), g.manifest(), &limits, &out, true, false).unwrap();
    let peak_mib = peak_rss_kib() / 1024;
    assert!(
        peak_mib < BUDGET_MIB,
        "B/W conversion of a limit-sized page peaked at {peak_mib} MiB; budget {BUDGET_MIB} MB"
    );
}
