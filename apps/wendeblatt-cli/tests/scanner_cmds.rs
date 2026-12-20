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
