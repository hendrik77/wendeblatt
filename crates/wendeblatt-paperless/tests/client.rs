//! The Paperless client against the in-process mock server: upload, task polling,
//! error mapping (AC-7, AC-20), transport policy (AC-8, AC-21) and the taxonomy.
#![allow(missing_docs, clippy::cast_possible_truncation)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use time::OffsetDateTime;
use wendeblatt_core::Secret;
use wendeblatt_core::config::ServerConfig;
use wendeblatt_paperless::mock::pki::TestPki;
use wendeblatt_paperless::mock::{
    MockPaperless, Script, TaskBehavior, TaxonomyScript, UploadBehavior,
};
use wendeblatt_paperless::{
    ClientOptions, Kind, PaperlessClient, PaperlessError, PollOptions, RedirectKind, UploadMeta,
};

const TOKEN: &str = "canary-token-0123456789abcdef";

fn quick() -> ClientOptions {
    ClientOptions {
        connect_timeout: Duration::from_secs(2),
        request_timeout: Duration::from_secs(2),
        upload_timeout: Duration::from_secs(5),
    }
}

fn poll() -> PollOptions {
    PollOptions {
        timeout: Duration::from_secs(3),
        initial: Duration::from_millis(10),
        max_interval: Duration::from_millis(40),
    }
}

fn server(url: &str) -> ServerConfig {
    ServerConfig {
        name: "mock".into(),
        url: url.into(),
        ca_file: None,
        allow_insecure_http: true,
    }
}

fn client(mock: &MockPaperless) -> PaperlessClient {
    PaperlessClient::new(&server(&mock.url()), Some(Secret::new(TOKEN)), quick()).unwrap()
}

fn pdf(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("doc.pdf");
    let mut bytes = b"%PDF-1.4\n".to_vec();
    bytes.extend((0..200_000u32).map(|i| (i % 253) as u8));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn meta() -> UploadMeta {
    UploadMeta {
        title: Some("Gas bill 2026".into()),
        created: Some("2026-12-01".into()),
        correspondent: Some(3),
        document_type: Some(4),
        tags: vec![7, 9],
        filename: "scan-20261219-201500.pdf".into(),
    }
}

// ---- connection test and API pinning --------------------------------------------

#[test]
fn the_connection_test_reads_user_and_versions_and_pins_the_api_version() {
    let mock = MockPaperless::start(Script::new(TOKEN));
    let info = client(&mock).test_connection().unwrap();
    assert_eq!(info.username.as_deref(), Some("mock-user"));
    assert_eq!(info.api_version.as_deref(), Some("9"));
    assert_eq!(info.server_version.as_deref(), Some("2.20.5-mock"));
    let r = &mock.requests()[0];
    assert_eq!(r.path, "/api/ui_settings/");
    assert_eq!(r.accept.as_deref(), Some("application/json; version=9"));
    assert!(r.authorized);
}

#[test]
fn crw12_an_account_without_ui_permission_can_still_test_the_connection() {
    let mut script = Script::new(TOKEN);
    script.ui_settings_forbidden = true;
    let mock = MockPaperless::start(script);
    let info = client(&mock).test_connection().unwrap();
    assert_eq!(info.username, None);
    assert_eq!(info.api_version.as_deref(), Some("9"));
    assert_eq!(info.server_version.as_deref(), Some("2.20.5-mock"));
    let paths: Vec<String> = mock.requests().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["/api/ui_settings/", "/api/profile/"]);
    assert!(!format!("{info:?}").contains("mock-profile-token"));
}

#[test]
fn a_server_without_api_version_9_is_reported_clearly() {
    let mut script = Script::new(TOKEN);
    script.api_versions = vec![5];
    let mock = MockPaperless::start(script);
    let e = client(&mock).test_connection().unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 34);
    assert!(e.to_string().contains("version 9"), "{e}");
}

#[test]
fn a_wrong_url_that_is_not_paperless_is_reported() {
    let mock = MockPaperless::start(Script::new(TOKEN));
    // /api/ui_settings/ answers 404 under a sub-path the mock does not know.
    let s = server(&format!("{}/not-paperless", mock.url()));
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 34);
    assert!(e.to_string().contains("not a Paperless-ngx API"), "{e}");
}

// ---- upload ----------------------------------------------------------------------

#[test]
fn upload_streams_the_pdf_with_content_length_and_all_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = pdf(&dir);
    let mock = MockPaperless::start(Script::new(TOKEN));
    let c = client(&mock);
    let task = c.upload(&path, &meta()).unwrap();
    assert!(task.starts_with("6f1c5a4e-"));
    let up = &mock.uploads()[0];
    assert!(up.authorized);
    assert!(!up.chunked, "the upload must carry a Content-Length");
    assert!(up.content_length.unwrap() > 200_000);
    assert_eq!(up.field("title"), ["Gas bill 2026"]);
    assert_eq!(up.field("created"), ["2026-12-01"]);
    assert_eq!(up.field("correspondent"), ["3"]);
    assert_eq!(up.field("document_type"), ["4"]);
    assert_eq!(up.field("tags"), ["7", "9"]);
    let file = up.file.as_ref().unwrap();
    assert_eq!(file.field, "document");
    assert_eq!(file.filename, "scan-20261219-201500.pdf");
    assert_eq!(file.len as u64, std::fs::metadata(&path).unwrap().len());
    assert!(file.is_pdf);
    let done = c.wait_for_task(&task, &poll()).unwrap();
    assert_eq!(done.document_id, Some(42));
}

#[test]
fn optional_fields_are_omitted_when_not_given() {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockPaperless::start(Script::new(TOKEN));
    client(&mock)
        .upload(
            &pdf(&dir),
            &UploadMeta {
                filename: "a.pdf".into(),
                ..UploadMeta::default()
            },
        )
        .unwrap();
    assert!(mock.uploads()[0].fields.is_empty());
}

fn upload_error(behavior: UploadBehavior) -> PaperlessError {
    let dir = tempfile::tempdir().unwrap();
    let mut script = Script::new(TOKEN);
    script.upload = behavior;
    let mock = MockPaperless::start(script);
    client(&mock).upload(&pdf(&dir), &meta()).unwrap_err()
}

#[test]
fn http_errors_map_to_their_exit_codes() {
    // AC-20: 403 and 413 distinct; 500 and 400 are "rejected".
    assert_eq!(
        upload_error(UploadBehavior::Status(403))
            .exit_code()
            .as_u8(),
        33
    );
    let e = upload_error(UploadBehavior::Status(413));
    assert_eq!(e.exit_code().as_u8(), 34);
    assert!(e.to_string().contains("413"), "{e}");
    assert_eq!(
        upload_error(UploadBehavior::Status(500))
            .exit_code()
            .as_u8(),
        34
    );
    assert_eq!(
        upload_error(UploadBehavior::Status(400))
            .exit_code()
            .as_u8(),
        34
    );
    assert_eq!(
        upload_error(UploadBehavior::Status(401))
            .exit_code()
            .as_u8(),
        32
    );
}

#[test]
fn a_wrong_token_is_401_and_the_message_never_contains_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockPaperless::start(Script::new(TOKEN));
    let c = PaperlessClient::new(
        &server(&mock.url()),
        Some(Secret::new("wrong-token")),
        quick(),
    )
    .unwrap();
    let e = c.upload(&pdf(&dir), &meta()).unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 32);
    let text = format!("{e} {e:?} {c:?}");
    assert!(
        !text.contains("wrong-token") && !text.contains(TOKEN),
        "{text}"
    );
    assert!(!mock.requests()[0].authorized);
}

#[test]
fn connection_loss_is_unreachable_and_a_slow_server_times_out() {
    let e = upload_error(UploadBehavior::Hangup);
    assert_eq!(e.exit_code().as_u8(), 30, "{e}");
    let mut script = Script::new(TOKEN);
    script.upload = UploadBehavior::Delay(Duration::from_secs(3));
    let mock = MockPaperless::start(script);
    let c = PaperlessClient::new(
        &server(&mock.url()),
        Some(Secret::new(TOKEN)),
        ClientOptions {
            upload_timeout: Duration::from_millis(300),
            ..quick()
        },
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let e = c.upload(&pdf(&dir), &meta()).unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 30, "{e}");
    assert!(e.to_string().contains("timed out"), "{e}");
}

#[test]
fn nothing_listens_and_dns_fails() {
    // A port that was just closed.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let c = PaperlessClient::new(
        &server(&format!("http://127.0.0.1:{port}")),
        Some(Secret::new(TOKEN)),
        quick(),
    )
    .unwrap();
    let e = c.test_connection().unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 30, "{e}");
    assert!(matches!(
        e,
        PaperlessError::Unreachable {
            tailscale: false,
            ..
        }
    ));

    let mut s = server("https://paperless.invalid");
    s.allow_insecure_http = false;
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 30, "{e}");
    assert!(e.to_string().contains("DNS"), "{e}");
}

#[test]
fn an_unreachable_tailnet_host_carries_the_tailscale_hint() {
    // 100.64.0.1 is in the tailnet range and unroutable here: connect fails or times out.
    let s = server("http://100.64.0.1:3006");
    let c = PaperlessClient::new(
        &s,
        Some(Secret::new(TOKEN)),
        ClientOptions {
            connect_timeout: Duration::from_millis(300),
            request_timeout: Duration::from_millis(500),
            ..quick()
        },
    )
    .unwrap();
    let e = c.test_connection().unwrap_err();
    assert!(
        matches!(
            e,
            PaperlessError::Unreachable {
                tailscale: true,
                ..
            }
        ),
        "{e}"
    );
    assert!(e.hint().unwrap().contains("Tailscale"));
}

// ---- tasks (AC-20) ----------------------------------------------------------------

fn task_error(task: TaskBehavior) -> (PaperlessError, MockPaperless) {
    let dir = tempfile::tempdir().unwrap();
    let mut script = Script::new(TOKEN);
    script.task = task;
    let mock = MockPaperless::start(script);
    let c = client(&mock);
    let id = c.upload(&pdf(&dir), &meta()).unwrap();
    (c.wait_for_task(&id, &poll()).unwrap_err(), mock)
}

#[test]
fn task_failure_and_duplicate_have_distinct_exit_codes() {
    let (e, _) = task_error(TaskBehavior::Failure("OCR failed: boom".into()));
    assert_eq!(e.exit_code().as_u8(), 35);
    assert!(e.to_string().contains("OCR failed"), "{e}");
    let (e, _) = task_error(TaskBehavior::Duplicate { of: 12 });
    assert_eq!(e.exit_code().as_u8(), 36);
    assert!(matches!(e, PaperlessError::Duplicate { of: Some(12) }));
    // The message does not echo the title of the existing document.
    assert!(!e.to_string().contains("Mock document"), "{e}");
}

#[test]
fn a_slow_task_is_polled_with_backoff_until_it_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let mut script = Script::new(TOKEN);
    script.task = TaskBehavior::SuccessAfter {
        pending_polls: 4,
        document_id: 77,
    };
    let mock = MockPaperless::start(script);
    let c = client(&mock);
    let id = c.upload(&pdf(&dir), &meta()).unwrap();
    let done = c.wait_for_task(&id, &poll()).unwrap();
    assert_eq!(done.document_id, Some(77));
    let polls = mock
        .requests()
        .iter()
        .filter(|r| r.path.starts_with("/api/tasks/"))
        .count();
    assert_eq!(polls, 5);
}

#[test]
fn a_task_answer_for_another_task_id_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut script = Script::new(TOKEN);
    script.task = TaskBehavior::OtherTask { document_id: 5 };
    let mock = MockPaperless::start(script);
    let c = client(&mock);
    let id = c.upload(&pdf(&dir), &meta()).unwrap();
    let e = c.wait_for_task(&id, &poll()).unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 34, "{e:?}");
}

#[test]
fn polling_is_bounded_and_ends_with_the_timeout_error() {
    for behaviour in [TaskBehavior::Pending, TaskBehavior::Unknown] {
        let dir = tempfile::tempdir().unwrap();
        let mut script = Script::new(TOKEN);
        script.task = behaviour;
        let mock = MockPaperless::start(script);
        let c = client(&mock);
        let id = c.upload(&pdf(&dir), &meta()).unwrap();
        let started = Instant::now();
        let e = c
            .wait_for_task(
                &id,
                &PollOptions {
                    timeout: Duration::from_millis(400),
                    initial: Duration::from_millis(20),
                    max_interval: Duration::from_millis(100),
                },
            )
            .unwrap_err();
        assert_eq!(e.exit_code().as_u8(), 37);
        assert!(started.elapsed() < Duration::from_secs(3));
        // Backoff: far fewer polls than one per 20 ms.
        let polls = mock
            .requests()
            .iter()
            .filter(|r| r.path.starts_with("/api/tasks/"))
            .count();
        assert!((3..=12).contains(&polls), "{polls} polls");
    }
}

// ---- transport policy (AC-8, AC-21) -------------------------------------------------

#[test]
fn http_needs_the_per_server_opt_in() {
    let mut s = server("http://127.0.0.1:1");
    s.allow_insecure_http = false;
    let e = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 31);
    assert!(matches!(e, PaperlessError::InsecureHttp));
    assert!(e.hint().unwrap().contains("allow_insecure_http"));
}

#[test]
fn redirects_are_never_followed() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = MockPaperless::start(Script::new(TOKEN));
    let cases = [
        (
            format!("{}/api/documents/post_document/", elsewhere.url()),
            RedirectKind::CrossOrigin,
        ),
        ("/accounts/login/".to_string(), RedirectKind::SameOrigin),
    ];
    for status in [301u16, 302, 307, 308] {
        for (location, kind) in &cases {
            let mut script = Script::new(TOKEN);
            script.upload = UploadBehavior::Redirect {
                status,
                location: location.clone(),
            };
            let mock = MockPaperless::start(script);
            let e = client(&mock).upload(&pdf(&dir), &meta()).unwrap_err();
            assert_eq!(e.exit_code().as_u8(), 31, "{status} {location}: {e}");
            assert!(
                matches!(&e, PaperlessError::Redirect { kind: k, .. } if k == kind),
                "{e:?}"
            );
            assert_eq!(mock.requests().len(), 1);
        }
    }
    assert!(
        elsewhere.requests().is_empty(),
        "the redirect target must never be contacted"
    );
}

#[test]
fn a_redirect_from_https_to_http_is_a_downgrade() {
    let pki = TestPki::new();
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki.ca_pem()).unwrap();
    let mut script = Script::new(TOKEN);
    script.upload = UploadBehavior::Redirect {
        status: 302,
        location: "http://127.0.0.1:9/x".into(),
    };
    let mock = MockPaperless::start_tls(script, &pki.server_identity());
    let mut s = server(&mock.url());
    s.ca_file = Some(ca.to_string_lossy().into_owned());
    s.allow_insecure_http = false;
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.upload(&pdf(&dir), &meta()).unwrap_err();
    assert!(
        matches!(
            &e,
            PaperlessError::Redirect {
                kind: RedirectKind::Downgrade,
                ..
            }
        ),
        "{e:?}"
    );
    assert_eq!(e.exit_code().as_u8(), 31);
}

fn tls_server(
    pki: &TestPki,
    ca_pem: Option<&str>,
) -> (MockPaperless, ServerConfig, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockPaperless::start_tls(Script::new(TOKEN), &pki.server_identity());
    let mut s = server(&mock.url());
    s.allow_insecure_http = false;
    if let Some(pem) = ca_pem {
        let path = dir.path().join("ca.pem");
        std::fs::write(&path, pem).unwrap();
        s.ca_file = Some(path.to_string_lossy().into_owned());
    }
    (mock, s, dir)
}

#[test]
fn a_private_ca_is_rejected_without_ca_file_and_accepted_with_it() {
    let pki = TestPki::new();
    let (_mock, s, _dir) = tls_server(&pki, None);
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 31, "{e}");
    assert!(matches!(e, PaperlessError::Tls { .. }), "{e:?}");
    assert!(e.hint().unwrap().contains("ca_file"));

    let (_mock, s, _dir) = tls_server(&pki, Some(pki.ca_pem()));
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    assert_eq!(
        c.test_connection().unwrap().username.as_deref(),
        Some("mock-user")
    );
}

#[test]
fn the_per_server_ca_trusts_only_its_own_server() {
    let pki_a = TestPki::new();
    let pki_b = TestPki::new();
    // The server is signed by CA B; the file holds CA A only.
    let (_mock, s, _dir) = tls_server(&pki_b, Some(pki_a.ca_pem()));
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert!(matches!(e, PaperlessError::Tls { .. }), "{e:?}");
}

#[test]
fn a_certificate_for_another_name_is_rejected() {
    let pki = TestPki::new();
    let dir = tempfile::tempdir().unwrap();
    let identity = pki.server_identity_for(&["other.example"], false);
    let mock = MockPaperless::start_tls(Script::new(TOKEN), &identity);
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki.ca_pem()).unwrap();
    let mut s = server(&mock.url());
    s.allow_insecure_http = false;
    s.ca_file = Some(ca.to_string_lossy().into_owned());
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert!(
        matches!(&e, PaperlessError::Tls { reason } if reason.contains("not valid for this host")),
        "{e:?}"
    );
}

#[test]
fn https_to_a_plain_http_port_is_a_tls_error() {
    let mock = MockPaperless::start(Script::new(TOKEN));
    let mut s = server(&mock.url().replacen("http://", "https://", 1));
    s.allow_insecure_http = false;
    let c = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick()).unwrap();
    let e = c.test_connection().unwrap_err();
    assert!(
        matches!(
            e,
            PaperlessError::Tls { .. } | PaperlessError::Unreachable { .. }
        ),
        "{e:?}"
    );
}

#[test]
fn bad_ca_files_are_config_errors() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    };
    for (file, expect) in [
        (write("empty.pem", ""), "no PEM certificate"),
        (write("junk.pem", "hello"), "no PEM certificate"),
        (
            write(
                "key.pem",
                "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            ),
            "private key",
        ),
        (
            dir.path()
                .join("missing.pem")
                .to_string_lossy()
                .into_owned(),
            "cannot be read",
        ),
    ] {
        let mut s = server("https://paperless.example");
        s.allow_insecure_http = false;
        s.ca_file = Some(file);
        let e = PaperlessClient::new(&s, None, quick()).unwrap_err();
        assert_eq!(e.exit_code().as_u8(), 60);
        assert!(e.to_string().contains(expect), "{e}");
    }
}

// ---- taxonomy ---------------------------------------------------------------------

fn names(v: &[(u64, &str)]) -> Vec<(u64, String)> {
    v.iter().map(|(i, n)| (*i, (*n).to_string())).collect()
}

fn taxonomy_script() -> Script {
    let mut script = Script::new(TOKEN);
    script.taxonomy = TaxonomyScript {
        correspondents: names(&[
            (1, "Stadtwerke"),
            (2, "Finanzamt"),
            (3, "Bank"),
            (4, "Arzt"),
            (5, "Schule"),
        ]),
        document_types: names(&[(1, "Invoice")]),
        tags: names(&[(7, "Tax"), (8, "Home")]),
        page_size: 2,
        ..TaxonomyScript::default()
    };
    script
}

#[test]
fn the_taxonomy_is_fetched_page_by_page_and_names_resolve() {
    let mock = MockPaperless::start(taxonomy_script());
    let tax = client(&mock)
        .fetch_taxonomy("home", OffsetDateTime::now_utc())
        .unwrap();
    assert_eq!(tax.correspondents.len(), 5);
    assert_eq!(tax.document_types.len(), 1);
    assert_eq!(tax.tags.len(), 2);
    assert_eq!(tax.resolve(Kind::Correspondent, "finanzamt").unwrap(), 2);
    let pages = mock
        .requests()
        .iter()
        .filter(|r| r.path.starts_with("/api/correspondents/"))
        .count();
    assert_eq!(pages, 3, "5 items at 2 per page");
}

#[test]
fn a_pagination_link_with_another_host_and_port_is_followed_on_our_origin() {
    // CRW-01: a proxy that rewrites Host makes Django emit a link with another host and
    // port. Only path and query count; the request goes to the configured origin.
    let elsewhere = MockPaperless::start(taxonomy_script());
    let mut script = taxonomy_script();
    script.taxonomy.next_origin = Some(elsewhere.url());
    let mock = MockPaperless::start(script);
    let tax = client(&mock)
        .fetch_taxonomy("home", OffsetDateTime::now_utc())
        .unwrap();
    assert_eq!(tax.correspondents.len(), 5);
    assert!(elsewhere.requests().is_empty(), "nothing is sent elsewhere");
}

#[test]
fn a_proxy_that_reports_http_in_the_link_does_not_break_pagination() {
    // The link says http:// although we talk https: only host and port matter, and the
    // follow-up request goes over our own (https) connection.
    let pki = TestPki::new();
    let dir = tempfile::tempdir().unwrap();
    let mut script = taxonomy_script();
    let mock = MockPaperless::start_tls(script.clone(), &pki.server_identity());
    script.taxonomy.next_origin = Some(format!("http://127.0.0.1:{}", mock.port()));
    mock.update(|s| *s = script);
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki.ca_pem()).unwrap();
    let mut s = server(&mock.url());
    s.allow_insecure_http = false;
    s.ca_file = Some(ca.to_string_lossy().into_owned());
    let tax = PaperlessClient::new(&s, Some(Secret::new(TOKEN)), quick())
        .unwrap()
        .fetch_taxonomy("home", OffsetDateTime::now_utc())
        .unwrap();
    assert_eq!(tax.correspondents.len(), 5);
}

#[test]
fn a_forbidden_taxonomy_is_exit_33() {
    let mut script = taxonomy_script();
    script.taxonomy.forbidden = true;
    let mock = MockPaperless::start(script);
    let e = client(&mock)
        .fetch_taxonomy("home", OffsetDateTime::now_utc())
        .unwrap_err();
    assert_eq!(e.exit_code().as_u8(), 33);
}
