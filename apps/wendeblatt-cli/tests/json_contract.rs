//! The `--json` contract of every v0.1 command (spec 9.2, Appendix A.8): exact
//! field sets and types, one object on stdout, logs on stderr, error envelope.
#![allow(missing_docs)]

mod common;

use common::{Env, backs_reversed, fronts};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use wendeblatt_scanner::mock::{JobScript, MockOptions, Script};

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
    k.sort();
    k
}

#[track_caller]
fn assert_keys(v: &Value, expected: &[&str]) {
    let mut e: Vec<String> = expected.iter().map(ToString::to_string).collect();
    e.sort();
    assert_eq!(keys(v), e, "unexpected field set in {v}");
}

#[track_caller]
fn assert_rfc3339(v: &Value) {
    OffsetDateTime::parse(v.as_str().expect("a string"), &Rfc3339)
        .unwrap_or_else(|e| panic!("{v} is not RFC 3339: {e}"));
}

const ENVELOPE: [&str; 2] = ["schema_version", "ok"];

fn with(extra: &[&'static str]) -> Vec<&'static str> {
    let mut all = ENVELOPE.to_vec();
    all.extend_from_slice(extra);
    all
}

/// The session object of A.8.
#[track_caller]
fn assert_session(s: &Value) {
    assert_keys(
        s,
        &[
            "id",
            "state",
            "mode",
            "profile_slug",
            "created_at",
            "updated_at",
            "expires_at",
            "pass1",
            "pass2",
            "pages_front",
            "pages_back",
            "alignment",
            "output_pages",
            "flags",
            "next_action",
        ],
    );
    assert_eq!(s["id"].as_str().unwrap().len(), 26);
    for t in ["created_at", "updated_at", "expires_at"] {
        assert_rfc3339(&s[t]);
    }
    assert_keys(&s["pass1"], &["state", "pages"]);
    assert!(s["pass1"]["pages"].is_u64());
    assert!(s["pass2"].is_null() || s["pass2"]["pages"].is_u64());
    assert!(s["pages_front"].is_u64() && s["pages_back"].is_u64());
    assert_keys(
        &s["alignment"],
        &["state", "source", "missing_back", "unpaired_back"],
    );
    assert!(s["output_pages"].is_null() || s["output_pages"].is_u64());
    assert!(s["flags"].is_array());
    assert!(s["next_action"].is_string());
    // expires_at = updated_at + 24 h (the default TTL).
    let updated = OffsetDateTime::parse(s["updated_at"].as_str().unwrap(), &Rfc3339).unwrap();
    let expires = OffsetDateTime::parse(s["expires_at"].as_str().unwrap(), &Rfc3339).unwrap();
    assert_eq!(expires - updated, time::Duration::hours(24));
}

fn duplex_env() -> Env {
    Env::new(vec![
        JobScript::numbered(&fronts(3)),
        JobScript::numbered(&backs_reversed(3)),
    ])
}

#[test]
fn profile_list_and_show() {
    let env = duplex_env();
    let (code, v) = env.json(&["profile", "list"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["profiles"]));
    let profiles = v["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_keys(
        &profiles[0],
        &[
            "slug",
            "display_name",
            "mode",
            "resolution_dpi",
            "color_mode",
            "scanner",
        ],
    );
    assert_eq!(profiles[0]["slug"], "invoice");
    assert_eq!(profiles[0]["display_name"], "Invoice, duplex");
    assert_eq!(profiles[0]["mode"], "duplex");
    assert_eq!(profiles[0]["resolution_dpi"], 300);
    assert_eq!(profiles[0]["color_mode"], "greyscale");
    assert_eq!(profiles[0]["scanner"], "mock");
    assert_eq!(
        profiles[1]["display_name"], "simplex",
        "falls back to the slug"
    );

    let (code, v) = env.json(&["profile", "show", "invoice"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["profile"]));
    assert_keys(
        &v["profile"],
        &[
            "slug",
            "display_name",
            "scanner",
            "server",
            "mode",
            "resolution_dpi",
            "color_mode",
            "paper_size",
            "reverse_back_order",
            "rotate_back_180",
            "bw_threshold",
            "blank_threshold",
            "trailing_blank_back",
            "default_tags",
        ],
    );
    assert_eq!(v["profile"]["reverse_back_order"], true);
    assert_eq!(v["profile"]["trailing_blank_back"], "ask");
}

#[test]
fn profile_list_without_a_config_file_is_empty_not_an_error() {
    let env = duplex_env();
    std::fs::remove_file(env.config_path()).unwrap();
    let (code, v) = env.json(&["profile", "list"]);
    assert_eq!(code, 0);
    assert_eq!(v["profiles"], json!([]));
}

#[test]
fn scan_commands() {
    let env = duplex_env();
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session", "pass", "detached", "exit_reason"]));
    assert_session(&v["session"]);
    assert_eq!(
        (v["pass"].clone(), v["detached"].clone()),
        (json!(1), json!(false))
    );
    assert_eq!(v["exit_reason"], "complete");
    assert_eq!(v["session"]["next_action"], "run_pass2");
    assert_eq!(v["session"]["pass2"]["state"], "pending");

    let (code, v) = env.json(&["scan", "status"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session"]));
    assert_session(&v["session"]);

    let (code, v) = env.json(&["scan", "pass2", "--detach"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session", "pass", "detached", "exit_reason"]));
    assert_session(&v["session"]);
    assert_eq!(
        (v["pass"].clone(), v["detached"].clone()),
        (json!(2), json!(true))
    );
    assert!(v["exit_reason"].is_null());

    let (code, v) = env.json(&["scan", "wait"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session"]));
    assert_session(&v["session"]);
    assert_eq!(v["session"]["state"], "merged");
    assert_eq!(v["session"]["output_pages"], 6);
    assert_eq!(v["session"]["next_action"], "export_or_send");

    let (code, v) = env.json(&["scan", "cancel"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session", "cancelled"]));
    assert_session(&v["session"]);
    assert_eq!(v["cancelled"], false, "nothing was running");
}

#[test]
fn session_commands() {
    // Three fronts, two backs: the page counts differ.
    let env = Env::new(vec![
        JobScript::numbered(&fronts(3)),
        JobScript::numbered(&backs_reversed(2)),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "pass2"]), 0);

    let (code, v) = env.json(&["session", "list"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["sessions"]));
    assert_eq!(v["sessions"].as_array().unwrap().len(), 1);
    assert_session(&v["sessions"][0]);

    let (code, v) = env.json(&["session", "show"]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session"]));
    assert_session(&v["session"]);
    assert_eq!(v["session"]["state"], "open");
    assert_eq!(v["session"]["alignment"]["state"], "unresolved");
    assert_eq!(v["session"]["alignment"]["source"], Value::Null);
    assert_eq!(v["session"]["output_pages"], Value::Null);
    assert_eq!(v["session"]["next_action"], "resolve_alignment");

    let (code, v) = env.json(&["session", "resolve", "--accept-default"]);
    assert_eq!(code, 0, "{v}");
    assert_keys(&v, &with(&["session"]));
    assert_session(&v["session"]);
    assert_eq!(v["session"]["alignment"]["state"], "resolved");
    assert_eq!(v["session"]["alignment"]["missing_back"], json!([3]));
    assert_eq!(v["session"]["output_pages"], 5);

    let id = v["session"]["id"].as_str().unwrap().to_string();
    let (code, v) = env.json(&["session", "purge", "--session", &id]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["purged"]));
    assert_eq!(v["purged"], json!([id]));
}

#[test]
fn export_and_config_path() {
    let env = duplex_env();
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "pass2"]), 0);
    let out = env.out_pdf();
    let (code, v) = env.json(&["export", "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert_keys(&v, &with(&["session_id", "output", "pages", "bytes"]));
    assert_eq!(v["pages"], 6);
    assert_eq!(v["output"], out.to_str().unwrap());
    assert_eq!(
        v["bytes"].as_u64().unwrap(),
        std::fs::metadata(&out).unwrap().len()
    );
    assert!(v["session_id"].is_string());

    // A relative output path is reported as an absolute path.
    let (code, v) = env
        .command()
        .current_dir(env.dir.path())
        .args(["--json", "export", "-o", "relative.pdf"])
        .output()
        .map(|o| (o.status.code().unwrap(), common::parse_json(&o)))
        .unwrap();
    assert_eq!(code, 0, "{v}");
    assert!(std::path::Path::new(v["output"].as_str().unwrap()).is_absolute());

    let (code, v) = env.json(&["config", "path"]);
    assert_eq!(code, 0);
    assert_keys(
        &v,
        &with(&["config", "sessions", "locks", "taxonomy_cache", "logs"]),
    );
    for k in ["config", "sessions", "locks", "taxonomy_cache", "logs"] {
        assert!(
            std::path::Path::new(v[k].as_str().unwrap()).is_absolute(),
            "{k}"
        );
    }
    assert_eq!(v["config"], env.config_path().to_str().unwrap());
    assert_eq!(v["sessions"], env.home().join("sessions").to_str().unwrap());
}

#[test]
fn config_path_works_with_a_broken_config() {
    let env = duplex_env();
    std::fs::write(env.config_path(), "this is = not [valid").unwrap();
    assert_eq!(env.code(&["config", "path"]), 0);
    let (code, v) = env.json(&["profile", "list"]);
    assert_eq!(code, 60);
    assert_eq!(v["error"]["code"], "config");
}

#[test]
fn error_envelope_has_code_exit_code_and_message() {
    let env = duplex_env();
    let (code, v) = env.json(&["scan", "status"]);
    assert_eq!(code, 50);
    assert_keys(&v, &with(&["error"]));
    assert_eq!(v["ok"], false);
    assert_keys(&v["error"], &["code", "exit_code", "message"]);
    assert_eq!(v["error"]["code"], "session_not_found");
    assert_eq!(v["error"]["exit_code"], 50);
    assert!(
        v["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
}

#[test]
fn usage_errors_are_exit_2_and_json_when_asked() {
    let env = duplex_env();
    let (code, v) = env.json(&["scan", "start"]);
    assert_eq!(code, 2);
    assert_eq!(v["error"]["code"], "usage");
    assert_eq!(v["error"]["exit_code"], 2);
    let (code, v) = env.json(&["session", "resolve"]);
    assert_eq!(code, 2, "{v}");
    let (code, v) = env.json(&["no-such-command"]);
    assert_eq!(code, 2);
    assert_eq!(v["error"]["code"], "usage");
    // Without --json, clap prints to stderr and exits 2.
    let out = env.command().args(["scan", "start"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    // Help and version are not errors.
    for flag in ["--help", "--version"] {
        let out = env.command().arg(flag).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{flag}");
    }
}

#[test]
fn logs_go_to_stderr_and_stdout_stays_one_json_object() {
    let env = duplex_env();
    let out = env
        .command()
        .args(["-vv", "--json", "scan", "start", "--profile", "invoice"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v = common::parse_json(&out);
    assert_eq!(v["ok"], true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("pass started"), "{stderr}");
    assert!(stderr.contains("page stored"), "{stderr}");
    // Default verbosity prints no logs.
    let out = env
        .command()
        .args(["--json", "session", "list"])
        .output()
        .unwrap();
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn black_and_white_profiles_are_scanned_as_greyscale_and_exported_as_one_bit() {
    let env = Env::with_config(
        vec![JobScript::numbered(&[1, 3])],
        "[[profiles]]\nslug = \"bw\"\nscanner = \"mock\"\nmode = \"simplex\"\ncolor_mode = \"bw\"\nbw_threshold = 100\n",
    );
    let out = env
        .command()
        .args(["scan", "start", "--profile", "bw"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty(), "no v0.1 note any more");
    let post = env
        .mock
        .requests()
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap();
    assert!(post.body.contains("Grayscale8"));
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    let doc = lopdf::Document::load(env.out_pdf()).unwrap();
    for (_, page_id) in doc.get_pages() {
        let page = doc.get_dictionary(page_id).unwrap();
        let xobjects = page
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap();
        let (_, image_ref) = xobjects.iter().next().unwrap();
        let image = doc
            .get_object(image_ref.as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap();
        assert_eq!(
            image
                .dict
                .get(b"BitsPerComponent")
                .unwrap()
                .as_i64()
                .unwrap(),
            1
        );
    }
}

fn region_of_first_post(env: &Env) -> (u32, u32) {
    let post = env
        .mock
        .requests()
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap();
    let grab = |tag: &str| -> u32 {
        let open = format!("<pwg:{tag}>");
        let start = post.body.find(&open).unwrap() + open.len();
        post.body[start..]
            .split('<')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    (grab("Width"), grab("Height"))
}

#[test]
fn paper_size_selects_the_scan_region_and_is_checked_against_the_feeder() {
    for (paper, expected) in [
        ("a4", (2480, 3508)),
        ("letter", (2550, 3300)),
        ("adf-max", (2550, 4200)),
    ] {
        let env = Env::with_config(
            vec![JobScript::numbered(&[1])],
            &format!(
                "[[profiles]]\nslug = \"p\"\nscanner = \"mock\"\nmode = \"simplex\"\npaper_size = \"{paper}\"\n"
            ),
        );
        let (code, v) = env.json(&["scan", "start", "--profile", "p"]);
        assert_eq!(code, 0, "{paper}: {v}");
        assert_eq!(region_of_first_post(&env), expected, "{paper}");
        // The choice is part of the session snapshot.
        let sessions = env.sessions();
        assert_eq!(sessions.len(), 1);
    }
    // A feeder smaller than the paper: refused before a job exists (exit 60).
    let mut script = Script::new(vec![JobScript::numbered(&[1])]);
    script.options = MockOptions {
        max_region: (2480, 3508),
        ..MockOptions::default()
    };
    let env = Env::with_script(
        script,
        "[[profiles]]\nslug = \"legal\"\nscanner = \"mock\"\nmode = \"simplex\"\npaper_size = \"legal\"\n",
    );
    let (code, v) = env.json(&["scan", "start", "--profile", "legal"]);
    assert_eq!(code, 60, "{v}");
    assert_eq!(env.mock.jobs_created(), 0);
}

#[test]
fn every_command_is_logged_to_a_private_file_with_the_exit_code_but_no_message() {
    use std::os::unix::fs::PermissionsExt;
    let env = duplex_env();
    assert_eq!(
        env.code(&["scan", "start", "--profile", "no-such-profile-xyz"]),
        60
    );
    let log = env.home().join("logs/wendeblatt.log");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("command=\"scan start\""), "{text}");
    assert!(
        text.contains("failed") && text.contains("exit=60"),
        "{text}"
    );
    assert!(
        !text.contains("no-such-profile-xyz"),
        "arguments and messages stay out of the log: {text}"
    );
    assert_eq!(
        std::fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // `config path` reports the directory.
    let (_, v) = env.json(&["config", "path"]);
    assert_eq!(v["logs"], env.home().join("logs").to_str().unwrap());
}
