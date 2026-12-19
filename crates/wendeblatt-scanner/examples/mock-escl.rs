//! Runs the mock eSCL scanner standalone, for manual testing of the CLI.
//!
//! ```text
//! cargo run -p wendeblatt-scanner --features mock --example mock-escl -- --pages 5
//! ```
//!
//! The scripted jobs cycle: job 1 delivers the fronts of N sheets (pages 1, 3, 5,
//! ...), job 2 delivers the backs in the order a flipped stack comes out (the
//! highest even number first). Options:
//!
//! * `--pages N`       sheets per document (default 3)
//! * `--back-pages M`  pages in the back pass (default N); `0` = empty feeder
//! * `--jam-at K`      jam before page K of the back pass (first time only)
//! * `--page-delay MS` time per page in milliseconds (default 300)
//! * `--port P`        listen port (default: a free port)
//! * `--root PATH`     eSCL root path (default `eSCL`)

use std::time::Duration;

use wendeblatt_scanner::mock::{JobScript, MockOptions, MockScanner, Script};

fn usage() -> ! {
    eprintln!(
        "usage: mock-escl [--pages N] [--back-pages M] [--jam-at K] [--page-delay MS] \
         [--port P] [--root PATH]"
    );
    std::process::exit(2);
}

fn number(args: &mut impl Iterator<Item = String>) -> u64 {
    args.next()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| usage())
}

fn main() {
    let mut pages = 3u32;
    let mut back_pages: Option<u32> = None;
    let mut jam_at: Option<usize> = None;
    let mut delay_ms = 300u64;
    let mut port = 0u16;
    let mut root = "eSCL".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pages" => pages = u32::try_from(number(&mut args)).unwrap_or_else(|_| usage()),
            "--back-pages" => {
                back_pages = Some(u32::try_from(number(&mut args)).unwrap_or_else(|_| usage()));
            }
            "--jam-at" => {
                jam_at = Some(usize::try_from(number(&mut args)).unwrap_or_else(|_| usage()));
            }
            "--page-delay" => delay_ms = number(&mut args),
            "--port" => port = u16::try_from(number(&mut args)).unwrap_or_else(|_| usage()),
            "--root" => root = args.next().unwrap_or_else(|| usage()),
            _ => usage(),
        }
    }
    let back_count = back_pages.unwrap_or(pages).min(pages);
    let fronts: Vec<u32> = (0..pages).map(|i| 2 * i + 1).collect();
    // Back of sheet i is page 2i+2; the flipped stack delivers the last sheet first.
    let backs: Vec<u32> = (0..back_count).rev().map(|i| 2 * i + 2).collect();
    let delay = Duration::from_millis(delay_ms);
    let mut back_job = JobScript::numbered(&backs).with_page_delay(delay);
    if back_count == 0 {
        back_job = JobScript::empty_feeder_conflict();
    }
    let mut jobs = vec![JobScript::numbered(&fronts).with_page_delay(delay)];
    if let Some(k) = jam_at {
        // The first back pass jams; the next one (the retry) is clean.
        jobs.push(back_job.clone().with_jam_at(k));
    }
    jobs.push(back_job);
    // After the retry, the next document starts with fronts again.
    let script = Script::new(jobs)
        .with_options(MockOptions {
            root,
            ..MockOptions::default()
        })
        .cycling();
    let mock = MockScanner::start_on(script, &format!("127.0.0.1:{port}"));
    println!("Mock eSCL scanner listening on {}", mock.url());
    println!("Scripted: {pages} front page(s), then {back_count} back page(s) in reverse order.");
    println!(
        "Use it with: wendeblatt scan start --profile <slug> --scanner {}",
        mock.url()
    );
    println!("Press Ctrl-C to stop.");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}
