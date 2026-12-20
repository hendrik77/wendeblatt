//! `https://` scanners: trust on first use with a pinned certificate (spec 7.1, 10.2).
//! The mock scanner sits behind a TLS front with a throw-away self-signed certificate.
#![allow(missing_docs)]

use std::net::TcpListener;
use std::time::Duration;

use wendeblatt_core::Limits;
use wendeblatt_scanner::escl::{EsclOptions, EsclScanner};
use wendeblatt_scanner::mock::tls::{SelfSigned, TlsFront, TlsVersions};
use wendeblatt_scanner::mock::{JobScript, MockOptions, MockScanner, Script};
use wendeblatt_scanner::tls::{Fingerprint, probe_fingerprint};
use wendeblatt_scanner::{ScanParams, ScannerBackend, ScannerError, Step};

fn options(pin: Option<Fingerprint>) -> EsclOptions {
    EsclOptions {
        connect_timeout: Duration::from_secs(2),
        request_timeout: Duration::from_secs(5),
        page_timeout: Duration::from_secs(5),
        poll_interval: Duration::from_millis(10),
        pinned_certificate: pin,
        ..EsclOptions::default()
    }
}

/// A mock scanner behind a TLS front.
struct Https {
    mock: MockScanner,
    front: TlsFront,
    identity: SelfSigned,
}

impl Https {
    fn new(pages: &[u32]) -> Self {
        let mut script = Script::new(vec![JobScript::numbered(pages)]);
        script.options = MockOptions {
            location_scheme: "https".into(),
            ..MockOptions::default()
        };
        let mock = MockScanner::start(script);
        let identity = SelfSigned::generate();
        let front = TlsFront::start(mock.addr(), &identity);
        Self {
            mock,
            front,
            identity,
        }
    }

    fn url(&self) -> String {
        self.front.url("eSCL")
    }
}

fn params() -> ScanParams {
    ScanParams {
        resolution_dpi: 300,
        color: false,
        region: None,
    }
}

#[test]
fn a_pinned_scanner_serves_a_complete_pass_over_tls() {
    let h = Https::new(&[1, 3]);
    let scanner = EsclScanner::new(&h.url(), options(Some(h.identity.fingerprint()))).unwrap();
    let caps = scanner.capabilities().expect("capabilities over TLS");
    assert!(caps.has_feeder);
    let mut job = scanner.start_pass(&params(), &Limits::default()).unwrap();
    let mut pages = 0;
    while let Step::Page(_) = job.next().unwrap() {
        pages += 1;
    }
    assert_eq!(pages, 2);
}

#[test]
fn a_different_certificate_is_refused_with_exit_31_and_both_fingerprints() {
    let h = Https::new(&[1]);
    let other = SelfSigned::generate().fingerprint();
    let scanner = EsclScanner::new(&h.url(), options(Some(other))).unwrap();
    let err = scanner.capabilities().unwrap_err();
    assert_eq!(err.exit_code().as_u8(), 31, "{err}");
    let ScannerError::TlsPolicy(message) = &err else {
        panic!("{err:?}");
    };
    assert!(message.contains("different certificate"), "{message}");
    assert!(message.contains(&other.to_colon_hex()), "{message}");
    assert!(
        message.contains(&h.identity.fingerprint().to_colon_hex()),
        "{message}"
    );
    // Nothing reached the scanner: the handshake failed before any request.
    assert!(h.mock.requests().is_empty());
}

#[test]
fn a_scanner_that_changed_its_certificate_is_refused() {
    // The same address and port, a new certificate (a factory reset, for example).
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let old = SelfSigned::generate();
    let new = SelfSigned::generate();
    let front = TlsFront::start(mock.addr(), &new);
    let scanner = EsclScanner::new(&front.url("eSCL"), options(Some(old.fingerprint()))).unwrap();
    assert_eq!(scanner.capabilities().unwrap_err().exit_code().as_u8(), 31);
}

#[test]
fn an_https_scanner_without_a_pin_is_never_contacted() {
    let h = Https::new(&[1]);
    let err = EsclScanner::new(&h.url(), options(None)).unwrap_err();
    assert!(matches!(err, ScannerError::TlsPolicy(_)));
    assert!(h.mock.requests().is_empty());
}

#[test]
fn the_probe_reads_the_fingerprint_and_sends_no_application_data() {
    let h = Https::new(&[1]);
    let addr = h.front.addr();
    let fp = probe_fingerprint(&addr.ip().to_string(), addr.port(), Duration::from_secs(3))
        .expect("probe");
    assert_eq!(fp, h.identity.fingerprint());
    // Give a (wrongly) sent request time to arrive before asserting that none did.
    std::thread::sleep(Duration::from_millis(200));
    assert!(h.mock.requests().is_empty());
}

#[test]
fn a_server_that_does_not_speak_tls_is_an_error_not_a_hang() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            use std::io::Write;
            let mut stream = stream;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let url = format!("https://127.0.0.1:{port}/eSCL");
    let scanner = EsclScanner::new(&url, options(Some(Fingerprint::of_der(b"x")))).unwrap();
    let err = scanner.capabilities().unwrap_err();
    assert!(matches!(
        err,
        ScannerError::TlsPolicy(_) | ScannerError::Unreachable(_) | ScannerError::Protocol(_)
    ));
    assert!(probe_fingerprint("127.0.0.1", port, Duration::from_secs(2)).is_err());
}

/// Runs a capabilities request against a front with `identity` pinned.
fn capabilities_through(front: &TlsFront, pin: &SelfSigned) -> Result<(), ScannerError> {
    let scanner = EsclScanner::new(&front.url("eSCL"), options(Some(pin.fingerprint()))).unwrap();
    scanner.capabilities().map(|_| ())
}

#[test]
fn crw14_a_peer_with_the_pinned_certificate_but_another_key_is_refused() {
    // The certificate is public; only the owner of its private key may complete the
    // handshake. A front that presents the pinned certificate and signs with another
    // key must fail the handshake signature check (the pin alone would pass).
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let genuine = SelfSigned::generate();
    let thief = SelfSigned::generate();
    let front = TlsFront::start_impersonating(mock.addr(), &genuine, &thief);
    let err = capabilities_through(&front, &genuine).unwrap_err();
    assert!(
        matches!(
            err,
            ScannerError::TlsPolicy(_) | ScannerError::Unreachable(_)
        ),
        "{err:?}"
    );
    assert!(
        mock.requests().is_empty(),
        "no request may reach the scanner"
    );
    // The same front with the right key works (the test setup is sound).
    let ok = TlsFront::start(mock.addr(), &genuine);
    capabilities_through(&ok, &genuine).expect("the real key");
}

#[test]
fn crw14_the_signature_check_also_covers_an_rsa_certificate() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let rsa = SelfSigned::generate_rsa();
    let other = SelfSigned::generate();
    let front = TlsFront::start_impersonating(mock.addr(), &rsa, &other);
    assert!(capabilities_through(&front, &rsa).is_err());
    assert!(mock.requests().is_empty());
}

#[test]
fn crw14_an_rsa_certificate_pins_and_works_on_tls_12_and_13() {
    for versions in [
        TlsVersions::Both,
        TlsVersions::Tls12Only,
        TlsVersions::Tls13Only,
    ] {
        let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
        let rsa = SelfSigned::generate_rsa();
        let front = TlsFront::start_versions(mock.addr(), &rsa, versions);
        capabilities_through(&front, &rsa).unwrap_or_else(|e| panic!("{versions:?}: {e}"));
        let addr = front.addr();
        let fp = probe_fingerprint(&addr.ip().to_string(), addr.port(), Duration::from_secs(3))
            .unwrap_or_else(|e| panic!("probe {versions:?}: {e}"));
        assert_eq!(fp, rsa.fingerprint(), "{versions:?}");
    }
}

#[test]
fn crw14_an_ecdsa_certificate_works_on_tls_12_only() {
    let mock = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]));
    let ec = SelfSigned::generate();
    let front = TlsFront::start_versions(mock.addr(), &ec, TlsVersions::Tls12Only);
    capabilities_through(&front, &ec).expect("TLS 1.2 with ECDSA");
}
