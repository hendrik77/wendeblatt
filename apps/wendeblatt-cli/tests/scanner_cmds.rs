//! `scanner discover|info` and the resolution of a UUID-pinned scanner through mDNS
//! (spec 7.1, FR-1). The CLI binary of the test build reads its discovery answer from a
//! file (`WENDEBLATT_TEST_DISCOVERY`), so no test touches the real network.
#![allow(missing_docs, unreachable_pub)]

mod common;

use common::Env;
use wendeblatt_scanner::mock::JobScript;

const UUID: &str = "6d1f0c3e-0000-4000-8000-0123456789ab";

fn write_fixture(env: &Env, text: &str) -> std::path::PathBuf {
    let path = env.dir.path().join("discovery.tsv");
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn discover_lists_scanners_with_ids_and_a_json_object() {
    let env = Env::new(vec![]);
    let fixture = write_fixture(
        &env,
        &format!("Epson Test\thttp://192.0.2.10/eSCL\t{UUID}\nNo Id\thttp://192.0.2.11/eSCL\t-\n"),
    );
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["--json", "scanner", "discover", "--timeout", "1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v = common::parse_json(&out);
    let list = v["scanners"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["key"], format!("uuid:{UUID}"));
    assert_eq!(list[0]["url"], "http://192.0.2.10/eSCL");
    assert_eq!(list[0]["transport"], "http");
    assert_eq!(list[0]["feeder"], true);
    assert_eq!(list[1]["key"], serde_json::Value::Null);
    // The human form suggests the next step.
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["scanner", "discover"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&format!("wendeblatt scanner add <name> --uuid {UUID}")));
}

#[test]
fn discover_finding_nothing_is_exit_10_with_the_local_network_hint() {
    let env = Env::new(vec![]);
    let (code, v) = env.json(&["scanner", "discover", "--timeout", "1"]);
    assert_eq!(code, 10, "{v}");
    assert_eq!(v["error"]["code"], "scanner_unreachable");
    let out = env
        .command()
        .args(["scanner", "discover", "--timeout", "1"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Local Network"), "{err}");
    assert!(err.contains("scanner add"), "{err}");
}

#[test]
fn info_shows_the_capabilities_of_a_scanner() {
    let env = Env::new(vec![]);
    let (code, v) = env.json(&["scanner", "info", "mock"]);
    assert_eq!(code, 0, "{v}");
    let s = &v["scanner"];
    assert_eq!(s["uuid"], UUID);
    assert_eq!(s["feeder"], true);
    assert_eq!(s["transport"], "http");
    assert_eq!(s["discovery"], "manual");
    assert!(s["resolutions_dpi"].as_array().unwrap().len() >= 2);
    assert!(s["max_region"]["width"].as_u64().unwrap() > 0);
    // By URL as well, and an unreachable scanner is exit 10.
    let (code, _) = env.json(&["scanner", "info", &env.mock.url()]);
    assert_eq!(code, 0);
    let (code, _) = env.json(&["scanner", "info", "http://127.0.0.1:1/eSCL"]);
    assert_eq!(code, 10);
}

#[test]
fn a_uuid_pin_is_resolved_through_mdns_and_falls_back_to_the_stored_url() {
    // The stored URL is dead; discovery says where the scanner is now.
    let env = Env::with_config(
        vec![JobScript::numbered(&[1])],
        &format!(
            "[[scanners]]\nname = \"pinned\"\nurl = \"http://127.0.0.1:1/eSCL\"\nuuid = \"{UUID}\"\n\
             [[profiles]]\nslug = \"pinned-simplex\"\nscanner = \"pinned\"\nmode = \"simplex\"\n"
        ),
    );
    let fixture = write_fixture(&env, &format!("Mock\t{}\t{UUID}\n", env.mock.url()));
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["--json", "scanner", "info", "pinned"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = common::parse_json(&out);
    assert_eq!(v["scanner"]["discovery"], "mdns");
    assert_eq!(v["scanner"]["key"], format!("uuid:{UUID}"));
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["--json", "scan", "start", "--profile", "pinned-simplex"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    // Without a discovery answer the dead stored URL is used: exit 10.
    let (code, _) = env.json(&["scanner", "info", "pinned"]);
    assert_eq!(code, 10);
}

// ---- scanner add, trust and https pinning --------------------------------------------

use wendeblatt_scanner::mock::tls::{SelfSigned, TlsFront};
use wendeblatt_scanner::mock::{MockOptions, Script};

fn https_script(pages: &[u32]) -> Script {
    let mut script = Script::new(vec![JobScript::numbered(pages)]);
    script.options = MockOptions {
        location_scheme: "https".into(),
        ..MockOptions::default()
    };
    script
}

fn config_text(env: &Env) -> String {
    std::fs::read_to_string(env.config_path()).unwrap()
}

#[test]
fn add_without_a_terminal_shows_the_fingerprint_and_pins_nothing() {
    let env = Env::with_script(https_script(&[1]), "");
    let cert = SelfSigned::generate();
    let front = TlsFront::start(env.mock.addr(), &cert);
    let url = front.url("eSCL");
    let before = config_text(&env);
    let (code, v) = env.json(&["scanner", "add", "epson", "--url", &url]);
    assert_eq!(code, 31, "{v}");
    assert_eq!(v["error"]["code"], "tls_or_transport_policy");
    let shown = cert.fingerprint().to_colon_hex();
    assert_eq!(v["error"]["details"]["fingerprint"], shown);
    assert!(v["error"]["message"].as_str().unwrap().contains(&shown));
    assert_eq!(config_text(&env), before, "nothing was written");
    // A fingerprint that is not the presented one is refused too.
    let other = SelfSigned::generate().fingerprint().to_colon_hex();
    let (code, v) = env.json(&[
        "scanner",
        "add",
        "epson",
        "--url",
        &url,
        "--accept-fingerprint",
        &other,
    ]);
    assert_eq!(code, 31, "{v}");
    assert_eq!(config_text(&env), before);
}

#[test]
fn add_with_the_accepted_fingerprint_pins_it_and_scans_work_over_tls() {
    let env = Env::with_script(https_script(&[1]), "");
    let cert = SelfSigned::generate();
    let front = TlsFront::start(env.mock.addr(), &cert);
    let url = front.url("eSCL");
    let fp = cert.fingerprint().to_colon_hex();
    // Without upper-case or separators the fingerprint is still recognised.
    let loose = fp.replace(':', "").to_uppercase();
    let (code, v) = env.json(&[
        "scanner",
        "add",
        "epson",
        "--url",
        &url,
        "--accept-fingerprint",
        &loose,
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["scanner"]["transport"], "https");
    assert_eq!(v["scanner"]["cert_sha256"], fp);
    assert_eq!(v["scanner"]["uuid"], UUID, "learned from the capabilities");
    let text = config_text(&env);
    assert!(text.contains(&format!("cert_sha256 = \"{fp}\"")), "{text}");
    assert!(
        text.contains("[[profiles]]"),
        "the rest of the file is kept"
    );
    std::fs::write(
        env.config_path(),
        format!("{text}\n[[profiles]]\nslug = \"tls-simplex\"\nscanner = \"epson\"\nmode = \"simplex\"\n"),
    )
    .unwrap();
    // Info and a scan go through the pinned TLS connection.
    let (code, v) = env.json(&["scanner", "info", "epson"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["scanner"]["transport"], "https");
    let (code, v) = env.json(&["scan", "start", "--profile", "tls-simplex"]);
    assert_eq!(code, 0, "{v}");
    // Adding the same name again is refused.
    let (code, _) = env.json(&["scanner", "add", "epson", "--url", &url]);
    assert_eq!(code, 60);
}

#[test]
fn a_changed_certificate_is_exit_31_until_it_is_trusted_again() {
    let env = Env::with_script(https_script(&[1]), "");
    let old = SelfSigned::generate();
    let new = SelfSigned::generate();
    let front = TlsFront::start(env.mock.addr(), &new);
    let url = front.url("eSCL");
    let pinned_old = old.fingerprint().to_colon_hex();
    let entry = format!(
        "[[scanners]]\nname = \"epson\"\nurl = \"{url}\"\ncert_sha256 = \"{pinned_old}\"\n"
    );
    let text = format!("{}\n{entry}", config_text(&env));
    std::fs::write(env.config_path(), text).unwrap();

    let (code, v) = env.json(&["scanner", "info", "epson"]);
    assert_eq!(code, 31, "{v}");
    let message = v["error"]["message"].as_str().unwrap();
    assert!(message.contains("different certificate"), "{message}");
    let out = env
        .command()
        .args(["scanner", "info", "epson"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("scanner trust"));
    assert!(
        env.mock.requests().is_empty(),
        "no request reached the scanner"
    );

    // Re-pinning needs the new fingerprint explicitly.
    let wrong = SelfSigned::generate().fingerprint().to_colon_hex();
    let (code, _) = env.json(&["scanner", "trust", "epson", "--accept-fingerprint", &wrong]);
    assert_eq!(code, 31);
    let (code, _) = env.json(&["scanner", "trust", "epson"]);
    assert_eq!(code, 31, "no terminal and no --accept-fingerprint");
    let new_fp = new.fingerprint().to_colon_hex();
    let (code, v) = env.json(&["scanner", "trust", "epson", "--accept-fingerprint", &new_fp]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["changed"], true);
    assert!(config_text(&env).contains(&new_fp));
    assert!(!config_text(&env).contains(&pinned_old));
    let (code, _) = env.json(&["scanner", "info", "epson"]);
    assert_eq!(code, 0);
    // Trusting again changes nothing.
    let (code, v) = env.json(&["scanner", "trust", "epson"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["changed"], false);
}

#[test]
fn an_https_scanner_without_a_pin_is_refused_before_any_connection() {
    let env = Env::with_script(https_script(&[1]), "");
    let cert = SelfSigned::generate();
    let front = TlsFront::start(env.mock.addr(), &cert);
    let url = front.url("eSCL");
    let text = format!(
        "{}\n[[scanners]]\nname = \"unpinned\"\nurl = \"{url}\"\n",
        config_text(&env)
    );
    std::fs::write(env.config_path(), text).unwrap();
    for args in [
        vec!["scanner", "info", "unpinned"],
        vec!["scanner", "info", url.as_str()],
    ] {
        let (code, v) = env.json(&args);
        assert_eq!(code, 31, "{args:?}: {v}");
    }
    assert!(env.mock.requests().is_empty());
}

#[test]
fn add_over_plain_http_learns_the_uuid_and_rejects_a_fingerprint() {
    let env = Env::new(vec![]);
    let url = env.mock.url();
    let (code, v) = env.json(&["scanner", "add", "plain", "--url", &url]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["scanner"]["uuid"], UUID);
    assert_eq!(v["scanner"]["pinned"], false);
    let (code, _) = env.json(&[
        "scanner",
        "add",
        "other",
        "--url",
        &url,
        "--accept-fingerprint",
        "aa",
    ]);
    assert_eq!(code, 2);
    // A bad name and a bad UUID are usage errors.
    assert_eq!(
        env.json(&["scanner", "add", "Bad Name", "--url", &url]).0,
        2
    );
    assert_eq!(
        env.json(&["scanner", "add", "x", "--url", &url, "--uuid", "nope"])
            .0,
        2
    );
}

#[test]
fn add_by_uuid_takes_the_url_from_mdns() {
    let env = Env::new(vec![]);
    let fixture = write_fixture(&env, &format!("Mock\t{}\t{UUID}\n", env.mock.url()));
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["--json", "scanner", "add", "found", "--uuid", UUID])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = common::parse_json(&out);
    assert_eq!(v["scanner"]["url"], env.mock.url());
    assert_eq!(v["scanner"]["uuid"], UUID);
    // An unknown UUID is exit 10 with the hint.
    let (code, _) = env.json(&[
        "scanner",
        "add",
        "nobody",
        "--uuid",
        "00000000-0000-4000-8000-000000000009",
    ]);
    assert_eq!(code, 10);
}

#[test]
fn crw02_a_failing_https_probe_of_a_discovered_scanner_points_to_prefer_http() {
    let env = Env::new(vec![]);
    // The device announces https on a port that does not speak TLS, and http as well.
    let dead_tls = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = dead_tls.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in dead_tls.incoming().flatten() {
            use std::io::Write;
            let mut s = s;
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let fixture = write_fixture(
        &env,
        &format!(
            "Epson\thttps://127.0.0.1:{port}/eSCL\t{UUID}\t{}\n",
            env.mock.url()
        ),
    );
    let run = |extra: &[&str]| {
        env.command()
            .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
            .args(["scanner", "add", "epson", "--uuid", UUID])
            .args(extra)
            .output()
            .unwrap()
    };
    let out = run(&[]);
    assert_eq!(out.status.code(), Some(31));
    let hint = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        hint.contains("--prefer-http") && hint.contains(UUID),
        "{hint}"
    );
    // The suggested command works and stores the http endpoint.
    let out = run(&["--prefer-http"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains(&env.mock.url()));
}

#[test]
fn crw02_no_prefer_http_hint_when_the_scanner_offers_no_http() {
    let env = Env::new(vec![]);
    let fixture = write_fixture(&env, &format!("Epson\thttps://127.0.0.1:1/eSCL\t{UUID}\n"));
    let out = env
        .command()
        .env("WENDEBLATT_TEST_DISCOVERY", &fixture)
        .args(["scanner", "add", "epson", "--uuid", UUID])
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let hint = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!hint.contains("--prefer-http"), "{hint}");
}

#[test]
fn info_raw_writes_sanitised_traces_with_private_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new(vec![]);
    let dir = env.dir.path().join("trace");
    let (code, v) = env.json(&["scanner", "info", "mock", "--raw", dir.to_str().unwrap()]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["trace_files"].as_array().unwrap().len(), 2);
    for name in ["ScannerCapabilities.xml", "ScannerStatus.xml"] {
        let path = dir.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(UUID), "{name} leaks the UUID: {text}");
        assert!(!text.contains("127.0.0.1"), "{name} leaks an address");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let caps = std::fs::read_to_string(dir.join("ScannerCapabilities.xml")).unwrap();
    assert!(caps.contains("REDACTED"));
    assert!(caps.contains("ScannerCapabilities"));
}
