//! The eSCL client against the HTTP-level mock scanner: every row of the ADR 0008
//! decision table, busy and conflict handling at job creation, hostile responses
//! and cancellation.
#![allow(missing_docs)]

use std::time::{Duration, Instant};

use wendeblatt_core::Limits;
use wendeblatt_scanner::escl::{EsclOptions, EsclScanner};
use wendeblatt_scanner::mock::pages::tag_for_width;
use wendeblatt_scanner::mock::{Create, End, JobScript, MockOptions, MockScanner, Script};
use wendeblatt_scanner::{PassEnd, ScanJob, ScanParams, ScannerBackend, ScannerError, Step};

fn fast() -> EsclOptions {
    EsclOptions {
        connect_timeout: Duration::from_millis(500),
        request_timeout: Duration::from_secs(5),
        page_timeout: Duration::from_millis(600),
        poll_interval: Duration::from_millis(10),
        busy_retries: 2,
        busy_backoff: Duration::from_millis(5),
        pinned_certificate: None,
    }
}

fn params() -> ScanParams {
    ScanParams {
        resolution_dpi: 300,
        color: false,
        region: None,
    }
}

fn scanner(mock: &MockScanner) -> EsclScanner {
    EsclScanner::new(&mock.url(), fast()).unwrap()
}

fn start(mock: &MockScanner) -> Result<Box<dyn ScanJob>, ScannerError> {
    scanner(mock).start_pass(&params(), &Limits::default())
}

/// Runs a job to its end: the page tags received and the terminal result.
fn drain(job: &mut dyn ScanJob) -> (Vec<u32>, Result<PassEnd, ScannerError>) {
    let mut tags = Vec::new();
    loop {
        match job.next() {
            Ok(Step::Page(jpeg)) => {
                let info = wendeblatt_core::jpeg::parse_header(&jpeg).unwrap();
                tags.push(tag_for_width(info.width).unwrap());
            }
            Ok(Step::End(end)) => return (tags, Ok(end)),
            Err(e) => return (tags, Err(e)),
        }
    }
}

fn run(script: JobScript) -> (Vec<u32>, Result<PassEnd, ScannerError>) {
    let mock = MockScanner::start(Script::new(vec![script]));
    let mut job = start(&mock).expect("job creation");
    drain(job.as_mut())
}

// ---- decision table rows ----------------------------------------------------

#[test]
fn clean_pass_delivers_pages_in_order() {
    let (tags, end) = run(JobScript::numbered(&[1, 3, 5]));
    assert_eq!(tags, vec![1, 3, 5]);
    assert!(matches!(end, Ok(PassEnd::Clean)));
}

#[test]
fn end_with_410_is_equivalent_to_404() {
    let (tags, end) = run(JobScript::numbered(&[2, 4]).with_end(End::clean_410()));
    assert_eq!(tags, vec![2, 4]);
    assert!(matches!(end, Ok(PassEnd::Clean)));
}

#[test]
fn job_not_listed_after_end_with_empty_feeder_and_pages_is_clean() {
    let (tags, end) = run(JobScript::numbered(&[1, 3]).with_end(End::clean_not_listed()));
    assert_eq!(tags.len(), 2);
    assert!(matches!(end, Ok(PassEnd::Clean)));
}

#[test]
fn job_not_listed_with_empty_feeder_and_no_pages_is_exit_11() {
    let (tags, end) = run(JobScript::numbered(&[]).with_end(End::clean_not_listed()));
    assert!(tags.is_empty());
    assert!(matches!(end, Err(ScannerError::AdfEmpty)));
}

#[test]
fn completed_job_with_empty_feeder_and_no_pages_is_exit_11() {
    let (_, end) = run(JobScript::empty_feeder());
    assert!(matches!(end, Err(ScannerError::AdfEmpty)));
}

#[test]
fn jam_keeps_the_pages_and_is_a_fault_never_a_clean_end() {
    let (tags, end) = run(JobScript::numbered(&[1, 3, 5, 7]).with_jam_at(3));
    assert_eq!(tags, vec![1, 3], "pages before the jam are delivered");
    let err = end.unwrap_err();
    assert!(matches!(err, ScannerError::AdfFault(_)), "{err:?}");
    assert_eq!(err.exit_code().as_u8(), 12);
}

#[test]
fn completed_job_with_a_stuck_sheet_is_a_fault() {
    let (_, end) = run(JobScript::numbered(&[1]).with_end(End::jam_after_completed()));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn completed_job_that_leaves_paper_in_the_feeder_is_a_fault() {
    let end = End::custom(404, Some("Completed"), Some("ScannerAdfLoaded"));
    let (_, end) = run(JobScript::numbered(&[1, 2]).with_end(end));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn completed_job_without_adf_state_is_a_fault() {
    let end = End::custom(404, Some("Completed"), None);
    let (_, end) = run(JobScript::numbered(&[1, 2]).with_end(end));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn job_cancelled_on_the_device_is_exit_12() {
    let (tags, end) = run(JobScript::numbered(&[1, 3, 5]).with_end(End::cancelled_on_device()));
    assert_eq!(tags.len(), 3);
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn aborted_with_an_empty_feeder_is_still_a_fault() {
    let end = End::custom(404, Some("Aborted"), Some("ScannerAdfEmpty"));
    let (_, end) = run(JobScript::numbered(&[1]).with_end(end));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn processing_job_is_retried_then_times_out_as_a_fault() {
    let end = End::custom(404, Some("Processing"), Some("ScannerAdfProcessing"));
    let started = Instant::now();
    let (tags, end) = run(JobScript::numbered(&[1]).with_end(end));
    assert_eq!(tags.len(), 1);
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
    assert!(
        started.elapsed() >= Duration::from_millis(500),
        "must wait for the per-page timeout"
    );
}

#[test]
fn job_not_listed_with_a_jam_state_is_a_fault() {
    let end = End::custom(404, None, Some("ScannerAdfJam"));
    let (_, end) = run(JobScript::numbered(&[1, 3]).with_end(end));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn job_not_listed_without_adf_state_is_a_fault() {
    let end = End::custom(410, None, None);
    let (_, end) = run(JobScript::numbered(&[1, 3]).with_end(end));
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn failing_status_request_at_the_end_is_a_fault() {
    let options = MockOptions {
        status_override: Some((500, "boom".into())),
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 2])]).with_options(options));
    let mut job = start(&mock).unwrap();
    let (tags, end) = drain(job.as_mut());
    assert_eq!(tags.len(), 2);
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn malformed_status_xml_at_the_end_is_a_fault() {
    let options = MockOptions {
        status_override: Some((200, "<ScannerStatus><oops>".into())),
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
    let mut job = start(&mock).unwrap();
    let (_, end) = drain(job.as_mut());
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
}

#[test]
fn not_ready_503_before_each_page_is_retried() {
    let (tags, end) = run(JobScript::numbered(&[1, 3, 5]).with_not_ready(3));
    assert_eq!(tags, vec![1, 3, 5]);
    assert!(matches!(end, Ok(PassEnd::Clean)));
}

#[test]
fn endless_503_before_the_first_page_is_exit_13() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1]).with_not_ready(10_000),
    ]));
    let mut job = start(&mock).unwrap();
    assert!(matches!(job.next(), Err(ScannerError::Busy)));
}

// ---- job creation -----------------------------------------------------------

#[test]
fn busy_503_at_creation_is_retried_then_succeeds() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1]).with_create(Create::BusyThenOk(2)),
    ]));
    let mut job = start(&mock).expect("two 503s are within the retry budget");
    let (tags, end) = drain(job.as_mut());
    assert_eq!(tags, vec![1]);
    assert!(end.is_ok());
}

#[test]
fn persistent_503_at_creation_is_exit_13() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1]).with_create(Create::AlwaysBusy),
    ]));
    let err = start(&mock).err().expect("must fail");
    assert!(matches!(err, ScannerError::Busy), "{err:?}");
    assert_eq!(err.exit_code().as_u8(), 13);
}

#[test]
fn conflict_with_empty_feeder_is_exit_11() {
    let mock = MockScanner::start(Script::new(vec![JobScript::empty_feeder_conflict()]));
    let err = start(&mock).err().expect("must fail");
    assert!(matches!(err, ScannerError::AdfEmpty), "{err:?}");
}

#[test]
fn conflict_with_loaded_feeder_is_busy_exit_13() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1]).with_create(Create::Conflict("ScannerAdfLoaded".into())),
    ]));
    let err = start(&mock).err().expect("must fail");
    assert!(matches!(err, ScannerError::Busy), "{err:?}");
}

#[test]
fn job_creation_sends_feeder_jpeg_resolution_and_region() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let _job = start(&mock).unwrap();
    let post = mock
        .requests()
        .into_iter()
        .find(|r| r.method == "POST")
        .expect("a POST");
    assert!(post.path.ends_with("/ScanJobs"));
    for needle in [
        "<pwg:InputSource>Feeder</pwg:InputSource>",
        "<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>",
        "<scan:XResolution>300</scan:XResolution>",
        "<scan:ColorMode>Grayscale8</scan:ColorMode>",
        "<pwg:Width>2550</pwg:Width>",
        "<pwg:Height>4200</pwg:Height>",
        "escl:ThreeHundredthsOfInches",
    ] {
        assert!(
            post.body.contains(needle),
            "missing {needle}: {}",
            post.body
        );
    }
}

// ---- hostile and unsupported ------------------------------------------------

#[test]
fn cross_origin_location_is_rejected() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1]).with_create(
        Create::ForeignLocation("http://evil.example/eSCL/ScanJobs/x".into()),
    )]));
    let err = start(&mock).err().expect("must fail");
    assert!(matches!(err, ScannerError::Protocol(_)), "{err:?}");
}

#[test]
fn missing_location_is_a_protocol_error() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1]).with_create(Create::NoLocation),
    ]));
    assert!(matches!(
        start(&mock).err().expect("must fail"),
        ScannerError::Protocol(_)
    ));
}

#[test]
fn malformed_capabilities_xml_is_exit_14() {
    for body in [
        "not xml at all",
        "<ScannerCapabilities><Adf>",
        "<Other/>",
        "",
    ] {
        let options = MockOptions {
            capabilities_body: Some(body.into()),
            ..MockOptions::default()
        };
        let mock =
            MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
        let err = scanner(&mock).capabilities().unwrap_err();
        assert_eq!(err.exit_code().as_u8(), 14, "{body:?}: {err:?}");
    }
}

#[test]
fn doctype_in_capabilities_is_refused() {
    let body = "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><ScannerCapabilities/>";
    let options = MockOptions {
        capabilities_body: Some(body.into()),
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
    assert!(matches!(
        scanner(&mock).capabilities(),
        Err(ScannerError::Protocol(_))
    ));
}

#[test]
fn oversized_capabilities_xml_is_exit_14() {
    let big = format!(
        "<ScannerCapabilities>{}</ScannerCapabilities>",
        " ".repeat(5000)
    );
    let options = MockOptions {
        capabilities_body: Some(big),
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
    let limits = Limits {
        max_xml_bytes: 1024,
        ..Limits::default()
    };
    let err = scanner(&mock)
        .start_pass(&params(), &limits)
        .err()
        .expect("must fail");
    assert!(matches!(err, ScannerError::Protocol(_)), "{err:?}");
}

#[test]
fn parameters_the_feeder_does_not_offer_are_refused_before_a_job_exists() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let s = scanner(&mock);
    let err = s
        .start_pass(
            &ScanParams {
                resolution_dpi: 1200,
                ..params()
            },
            &Limits::default(),
        )
        .err()
        .expect("must fail");
    assert!(matches!(err, ScannerError::Unsupported(_)), "{err:?}");
    assert_eq!(err.exit_code().as_u8(), 60);
    assert!(
        mock.requests().iter().all(|r| r.method != "POST"),
        "no job must be created"
    );
    let err = s
        .start_pass(
            &ScanParams {
                region: Some((9999, 9999)),
                ..params()
            },
            &Limits::default(),
        )
        .err()
        .expect("must fail");
    assert!(matches!(err, ScannerError::Unsupported(_)));
}

#[test]
fn a_scanner_without_feeder_is_unsupported() {
    let options = MockOptions {
        has_feeder: false,
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
    assert!(matches!(
        start(&mock).err().expect("must fail"),
        ScannerError::Unsupported(_)
    ));
}

#[test]
fn page_and_page_count_limits_are_enforced() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 3, 5])]));
    let limits = Limits {
        max_pages_per_pass: 2,
        ..Limits::default()
    };
    let mut job = scanner(&mock).start_pass(&params(), &limits).unwrap();
    let (tags, end) = drain(job.as_mut());
    assert_eq!(tags.len(), 2);
    assert!(matches!(end, Err(ScannerError::Protocol(_))));

    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let limits = Limits {
        max_page_bytes: 64 << 10,
        ..Limits::default()
    };
    // A page larger than the cap: tag 1 is small, so shrink the cap below it instead.
    let tiny = Limits {
        max_page_bytes: 1,
        ..limits
    };
    let mut job = scanner(&mock).start_pass(&params(), &tiny).unwrap();
    assert!(matches!(job.next(), Err(ScannerError::Protocol(_))));
}

/// CRV-06: a pass of exactly `max_pages_per_pass` pages ends cleanly.
#[test]
fn a_pass_of_exactly_the_page_limit_is_clean() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 3])]));
    let limits = Limits {
        max_pages_per_pass: 2,
        ..Limits::default()
    };
    let mut job = scanner(&mock).start_pass(&params(), &limits).unwrap();
    let (tags, end) = drain(job.as_mut());
    assert_eq!(tags, vec![1, 3]);
    assert!(matches!(end, Ok(PassEnd::Clean)), "{end:?}");
    drop(job);
    assert_eq!(mock.delete_count(), 0, "a clean end needs no DELETE");
}

// ---- the job is always released (CRV-05) --------------------------------------

#[test]
fn dropping_a_job_after_a_page_limit_error_deletes_it() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 3, 5])]));
    let limits = Limits {
        max_pages_per_pass: 2,
        ..Limits::default()
    };
    let mut job = scanner(&mock).start_pass(&params(), &limits).unwrap();
    let (_, end) = drain(job.as_mut());
    assert!(matches!(end, Err(ScannerError::Protocol(_))));
    assert_eq!(mock.delete_count(), 0);
    drop(job);
    assert_eq!(mock.delete_count(), 1);
}

#[test]
fn dropping_a_job_after_an_oversized_page_deletes_it() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let limits = Limits {
        max_page_bytes: 1,
        ..Limits::default()
    };
    let mut job = scanner(&mock).start_pass(&params(), &limits).unwrap();
    assert!(matches!(job.next(), Err(ScannerError::Protocol(_))));
    drop(job);
    assert_eq!(mock.delete_count(), 1);
}

#[test]
fn dropping_a_job_after_a_jam_or_in_the_middle_deletes_it_once() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1, 3, 5]).with_jam_at(2),
        JobScript::numbered(&[1, 3, 5]),
    ]));
    let mut job = start(&mock).unwrap();
    let (_, end) = drain(job.as_mut());
    assert!(matches!(end, Err(ScannerError::AdfFault(_))));
    drop(job);
    assert_eq!(mock.delete_count(), 1);

    // Dropped with pages still to come (the caller gave up): released as well.
    let mut job = start(&mock).unwrap();
    assert!(matches!(job.next(), Ok(Step::Page(_))));
    drop(job);
    assert_eq!(mock.delete_count(), 2);
}

#[test]
fn an_explicitly_cancelled_job_is_not_deleted_twice() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1, 3])]));
    let mut job = start(&mock).unwrap();
    job.cancel().unwrap();
    drop(job);
    assert_eq!(mock.delete_count(), 1);
}

#[test]
fn unreachable_scanner_is_exit_10() {
    // Bind and drop to obtain a port nobody listens on.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let s = EsclScanner::new(&format!("http://127.0.0.1:{port}/eSCL"), fast()).unwrap();
    let err = s.capabilities().unwrap_err();
    assert!(matches!(err, ScannerError::Unreachable(_)), "{err:?}");
    assert_eq!(err.exit_code().as_u8(), 10);
}

#[test]
fn custom_root_path_is_honoured() {
    let options = MockOptions {
        root: "rs-custom".into(),
        ..MockOptions::default()
    };
    let mock =
        MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(options));
    assert!(mock.url().ends_with("/rs-custom"));
    let mut job = start(&mock).unwrap();
    assert_eq!(drain(job.as_mut()).0, vec![1]);
}

// ---- cancel -----------------------------------------------------------------

#[test]
fn cancel_from_another_thread_interrupts_a_slow_page_and_deletes_the_job() {
    let mock = MockScanner::start(Script::new(vec![
        JobScript::numbered(&[1, 3, 5]).with_page_delay(Duration::from_secs(30)),
    ]));
    let mut job = start(&mock).unwrap();
    let handle = job.cancel_handle();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        handle.cancel()
    });
    let started = Instant::now();
    let result = job.next();
    assert!(matches!(result, Err(ScannerError::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "cancel must be prompt"
    );
    t.join().unwrap().unwrap();
    assert_eq!(mock.delete_count(), 1);
    // Idempotent.
    job.cancel().unwrap();
}

#[test]
fn polling_a_finished_job_again_is_an_error() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let mut job = start(&mock).unwrap();
    let _ = drain(job.as_mut());
    assert!(job.next().is_err());
}
