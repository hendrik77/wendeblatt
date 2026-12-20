//! Paperless-ngx integration (v0.2 part A) against the in-process mock server:
//! `server`, `send`, `session check`, `--send` and `doctor` with AC-5, AC-6, AC-7,
//! AC-8, AC-11, AC-13, AC-20 and AC-21. The token lives in the file-backed test store
//! that only test builds contain (`WENDEBLATT_TEST_SECRET_DIR`).
#![allow(missing_docs, clippy::too_many_lines)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use assert_cmd::Command;
use common::{Env, backs_reversed, fronts};
use serde_json::Value;
use wendeblatt_paperless::mock::pki::TestPki;
use wendeblatt_paperless::mock::{
    MockPaperless, Script as PScript, TaskBehavior, TaxonomyScript, UploadBehavior,
};
use wendeblatt_scanner::mock::JobScript;

const TOKEN: &str = "canary-9f8e7d6c5b4a39281706f5e4d3c2b1a0";

struct Px {
    env: Env,
    paperless: MockPaperless,
    secrets: PathBuf,
}

fn server_block(url: &str, extra: &str) -> String {
    format!("[[servers]]\nname = \"mock\"\nurl = \"{url}\"\nallow_insecure_http = true\n{extra}\n")
}

impl Px {
    fn new() -> Px {
        Self::with(PScript::new(TOKEN))
    }

    fn with(script: PScript) -> Px {
        let paperless = MockPaperless::start(script);
        let env = Env::with_config(
            vec![JobScript::numbered(&fronts(2))],
            &server_block(&paperless.url(), ""),
        );
        let secrets = env.dir.path().join("secrets");
        let px = Px {
            env,
            paperless,
            secrets,
        };
        px.set_token(TOKEN);
        px
    }

    fn cmd(&self) -> Command {
        let mut cmd = self.env.command();
        cmd.env("WENDEBLATT_TEST_SECRET_DIR", &self.secrets);
        cmd
    }

    fn set_token(&self, token: &str) {
        let out = self
            .cmd()
            .args(["--json", "server", "set-token", "mock", "--token-stdin"])
            .write_stdin(format!("{token}\n"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let out = self.cmd().arg("--json").args(args).output().unwrap();
        (out.status.code().unwrap_or(-1), common::parse_json(&out))
    }

    fn scan(&self) {
        let (code, v) = self.json(&["scan", "start", "--profile", "simplex"]);
        assert_eq!(code, 0, "{v}");
    }

    fn state(&self) -> String {
        let sessions = self.env.sessions();
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        sessions[0]["state"].as_str().unwrap().to_string()
    }

    fn no_session(&self) -> bool {
        self.env.sessions().is_empty()
    }
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, found);
        } else {
            found.push(p);
        }
    }
}

// ---- AC-5 canary --------------------------------------------------------------------

/// A document title that must never reach a log file (ADR 0011).
const TITLE_CANARY: &str = "Canary-Title-7f3a9c";

#[test]
fn ac5_the_token_appears_nowhere_but_the_secret_store() {
    let px = Px::new();
    px.scan();
    let mut outputs = Vec::new();
    for args in [
        vec!["-vvv", "send", "--title", TITLE_CANARY],
        vec!["-vvv", "server", "test", "mock"],
        vec!["-vvv", "server", "list"],
        vec!["-vvv", "doctor"],
        vec!["-vvv", "session", "list"],
    ] {
        let out = px.cmd().args(&args).output().unwrap();
        outputs.push((args.clone(), out.stdout, out.stderr));
    }
    for (args, stdout, stderr) in &outputs {
        for stream in [stdout, stderr] {
            assert!(
                !String::from_utf8_lossy(stream).contains(TOKEN),
                "token leaked by {args:?}"
            );
        }
    }
    // Files: config and the whole WENDEBLATT_HOME (sessions, manifests, logs).
    let mut files = Vec::new();
    walk(&px.env.home(), &mut files);
    files.push(px.env.config_path());
    for f in files {
        let bytes = std::fs::read(&f).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(TOKEN),
            "token in {}",
            f.display()
        );
    }
    // Log files exist (the check above is not vacuous), are private, and hold neither the
    // token nor the document title.
    let log_dir = px.env.home().join("logs");
    let mut logs = Vec::new();
    walk(&log_dir, &mut logs);
    assert!(!logs.is_empty(), "the commands wrote no log file");
    assert!(
        logs.iter().any(|f| std::fs::read_to_string(f)
            .is_ok_and(|t| t.contains("started") && t.contains("command=\"send\""))),
        "the log records the commands"
    );
    for f in &logs {
        use std::os::unix::fs::PermissionsExt;
        let text = std::fs::read_to_string(f).unwrap();
        assert!(!text.contains(TOKEN), "token in {}", f.display());
        assert!(!text.contains(TITLE_CANARY), "title in {}", f.display());
        assert_eq!(
            std::fs::metadata(f).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // The only copy is in the (test) secret store.
    let mut stored = Vec::new();
    walk(&px.secrets, &mut stored);
    assert!(
        stored
            .iter()
            .any(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains(TOKEN)))
    );
    // The mock never saw the token in a place other than the header (it only reports
    // `authorized`); every request was authorised.
    assert!(
        px.paperless
            .requests()
            .iter()
            .filter(|r| r.path != "/")
            .all(|r| r.authorized)
    );
}

#[test]
fn crw08_a_token_typed_as_an_argument_is_never_echoed_by_the_usage_error() {
    let px = Px::new();
    for args in [
        vec!["server", "set-token", "mock", TOKEN],
        vec!["--json", "server", "set-token", "mock", TOKEN],
        vec!["server", "set-token", "mock", "--token-stdin=", TOKEN],
        vec!["server", "set-token", "mock", "--token", TOKEN],
        vec![
            "server",
            "add",
            "other",
            "--url",
            "https://h.example",
            TOKEN,
        ],
    ] {
        let out = px.cmd().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!all.contains(TOKEN), "{args:?}: {all}");
        assert!(!all.is_empty());
    }
    // Other commands keep clap's helpful messages.
    let out = px.cmd().args(["session", "list", "oops"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("oops"));
}

#[test]
fn ac5_the_token_is_not_on_the_command_line_of_the_child() {
    let px = Px::new();
    // `--token` does not exist; the value would be a usage error.
    let out = px
        .cmd()
        .args(["server", "set-token", "mock", "--token", TOKEN])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

// ---- servers ------------------------------------------------------------------------

#[test]
fn server_add_normalises_a_pasted_dashboard_url_and_keeps_comments() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "# my comment\nschema_version = 1\n").unwrap();
    let secrets = dir.path().join("secrets");
    let run = |args: &[&str], stdin: &str| {
        Command::new(common::BIN)
            .env("WENDEBLATT_HOME", dir.path().join("home"))
            .env("WENDEBLATT_CONFIG", &config)
            .env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            .arg("--json")
            .args(args)
            .write_stdin(stdin.to_string())
            .output()
            .unwrap()
    };
    let out = run(
        &[
            "server",
            "add",
            "home",
            "--url",
            "https://dune.example.ts.net:3006/dashboard",
            "--token-stdin",
        ],
        &format!("{TOKEN}\n"),
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let v = common::parse_json(&out);
    assert_eq!(v["server"]["url"], "https://dune.example.ts.net:3006");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("# my comment"));
    assert!(text.contains("https://dune.example.ts.net:3006\""));
    assert!(!text.contains("dashboard"));
    assert!(!text.contains("allow_insecure_http"));
    assert!(!text.contains(TOKEN));
    // List shows it without a token value.
    let out = run(&["server", "list"], "");
    let v = common::parse_json(&out);
    assert_eq!(v["servers"][0]["name"], "home");
    assert_eq!(v["servers"][0]["token"], "stored");
    // Remove deletes the entry and the token; the comment stays.
    let out = run(&["server", "remove", "home"], "");
    assert_eq!(out.status.code(), Some(0));
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("# my comment")
    );
    let mut left = Vec::new();
    walk(&secrets, &mut left);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn ac8_server_add_refuses_plain_http() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "schema_version = 1\n").unwrap();
    let out = Command::new(common::BIN)
        .env("WENDEBLATT_HOME", dir.path().join("home"))
        .env("WENDEBLATT_CONFIG", &config)
        .env("WENDEBLATT_TEST_SECRET_DIR", dir.path().join("s"))
        .args([
            "--json",
            "server",
            "add",
            "x",
            "--url",
            "http://paperless.lan",
            "--token-stdin",
        ])
        .write_stdin(format!("{TOKEN}\n"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(31));
    assert!(
        !std::fs::read_to_string(&config)
            .unwrap()
            .contains("[[servers]]")
    );
}

#[test]
fn ac8_a_config_entry_without_the_opt_in_is_refused_at_use() {
    let paperless = MockPaperless::start(PScript::new(TOKEN));
    let env = Env::with_config(
        vec![JobScript::numbered(&fronts(2))],
        &format!(
            "[[servers]]\nname = \"mock\"\nurl = \"{}\"\n",
            paperless.url()
        ),
    );
    let out = env
        .command()
        .env("WENDEBLATT_TEST_SECRET_DIR", env.dir.path().join("s"))
        .args(["--json", "server", "test", "mock"])
        .output()
        .unwrap();
    // The config is invalid (http without opt-in): a config error, nothing is sent.
    assert!(matches!(out.status.code(), Some(31 | 60)), "{out:?}");
    assert!(paperless.requests().is_empty());
}

#[test]
fn server_test_reports_versions_and_a_wrong_token_is_exit_32() {
    let px = Px::new();
    let (code, v) = px.json(&["server", "test", "mock"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["api_version"], "9");
    px.set_token("another-token-value");
    let (code, v) = px.json(&["server", "test", "mock"]);
    assert_eq!(code, 32, "{v}");
}

// ---- AC-13 --------------------------------------------------------------------------

#[test]
fn ac13_without_a_stored_token_send_is_exit_40_and_the_session_stays() {
    let px = Px::new();
    px.scan();
    std::fs::remove_dir_all(&px.secrets).unwrap();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 40, "{v}");
    assert_eq!(px.state(), "merged");
    assert!(px.paperless.uploads().is_empty());
}

#[test]
fn ac13_a_release_like_run_without_the_test_store_is_exit_40_and_ignores_the_env() {
    // Without WENDEBLATT_TEST_SECRET_DIR the platform store is used; on Linux that is
    // the "unavailable" store. (On macOS this test is skipped: it would touch the
    // real Keychain.)
    if cfg!(target_os = "macos") {
        return;
    }
    let px = Px::new();
    px.scan();
    let out = px
        .env
        .command()
        .env("WENDEBLATT_PAPERLESS_TOKEN", TOKEN)
        .env("PAPERLESS_TOKEN", TOKEN)
        .args(["--json", "send"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(40));
    assert!(px.paperless.uploads().is_empty());
}

// ---- send: success, AC-6 ------------------------------------------------------------

#[test]
fn send_uploads_with_metadata_confirms_and_purges() {
    let mut script = PScript::new(TOKEN);
    script.taxonomy = TaxonomyScript {
        correspondents: vec![(3, "Stadtwerke".into())],
        document_types: vec![(5, "Rechnung".into())],
        tags: vec![(7, "scan".into()), (8, "gas".into())],
        page_size: 1,
        ..TaxonomyScript::default()
    };
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&[
        "send",
        "--title",
        "Gas bill",
        "--created",
        "2026-12-19",
        "--correspondent",
        "stadtwerke",
        "--document-type",
        "Rechnung",
        "--tag",
        "scan",
        "--tag",
        "8",
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["state"], "confirmed");
    assert_eq!(v["document_id"], 42);
    assert_eq!(v["purged"], true);
    let uploads = px.paperless.uploads();
    assert_eq!(uploads.len(), 1);
    let up = &uploads[0];
    assert!(up.authorized);
    assert_eq!(up.field("title"), vec!["Gas bill"]);
    assert_eq!(up.field("correspondent"), vec!["3"]);
    assert_eq!(up.field("document_type"), vec!["5"]);
    let mut tags = up.field("tags");
    tags.sort_unstable();
    assert_eq!(tags, vec!["7", "8"]);
    // AC-6: nothing of the scan is left.
    assert!(px.no_session());
    let mut files = Vec::new();
    walk(&px.env.home(), &mut files);
    assert!(
        files.iter().all(|f| !matches!(
            f.extension().and_then(|e| e.to_str()),
            Some("jpg" | "pdf" | "png")
        )),
        "{files:?}"
    );
}

#[test]
fn crw11_a_stale_cached_id_is_refreshed_once_and_the_upload_retried() {
    let mut script = PScript::new(TOKEN);
    script.taxonomy.tags = vec![(7, "Tax".into())];
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send", "--tag", "Tax"]);
    assert_eq!(code, 0, "{v}");
    // The tag is deleted and created again on the server; the cache still says 7.
    px.paperless.update(|s| {
        s.taxonomy.tags = vec![(9, "Tax".into())];
        s.reject_unknown_ids = true;
    });
    px.scan();
    let (code, v) = px.json(&["send", "--tag", "Tax"]);
    assert_eq!(code, 0, "{v}");
    let uploads = px.paperless.uploads();
    assert_eq!(uploads.len(), 3, "first, rejected, retried");
    assert_eq!(uploads[1].field("tags"), vec!["7"]);
    assert_eq!(uploads[2].field("tags"), vec!["9"]);
}

#[test]
fn crw11_a_400_for_a_numeric_id_is_not_retried() {
    let mut script = PScript::new(TOKEN);
    script.reject_unknown_ids = true;
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send", "--tag", "55"]);
    assert_eq!(code, 34, "{v}");
    assert_eq!(px.paperless.uploads().len(), 1);
    assert_eq!(px.state(), "merged");
}

#[test]
fn crw10_the_default_upload_name_uses_local_time() {
    let px = Px::new();
    px.scan();
    // POSIX TZ syntax, needs no zoneinfo database: "XXX-5" is UTC+5.
    let out = px
        .cmd()
        .env("TZ", "XXX-5")
        .args(["--json", "send"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let up = &px.paperless.uploads()[0];
    let name = up.file.as_ref().unwrap().filename.clone();
    let stamp = name
        .strip_prefix("scan-")
        .and_then(|n| n.strip_suffix(".pdf"))
        .unwrap();
    let num = |r: std::ops::Range<usize>| stamp[r].parse::<u32>().unwrap();
    let date = time::Date::from_calendar_date(
        i32::try_from(num(0..4)).unwrap(),
        time::Month::try_from(u8::try_from(num(4..6)).unwrap()).unwrap(),
        u8::try_from(num(6..8)).unwrap(),
    )
    .unwrap();
    let clock = time::Time::from_hms(
        u8::try_from(num(9..11)).unwrap(),
        u8::try_from(num(11..13)).unwrap(),
        u8::try_from(num(13..15)).unwrap(),
    )
    .unwrap();
    let local = time::PrimitiveDateTime::new(date, clock);
    let expected = time::OffsetDateTime::now_utc() + time::Duration::hours(5);
    let diff = (local.assume_utc() - expected).whole_seconds().abs();
    assert!(
        diff < 120,
        "{name} is not UTC+5 local time (off by {diff}s)"
    );
}

#[test]
fn an_unknown_correspondent_name_is_a_usage_error_before_the_upload() {
    let px = Px::new();
    px.scan();
    let (code, v) = px.json(&["send", "--correspondent", "nobody"]);
    assert_eq!(code, 2, "{v}");
    assert!(px.paperless.uploads().is_empty());
    assert_eq!(px.state(), "merged");
}

#[test]
fn no_wait_leaves_the_session_uploaded_and_session_check_confirms_it() {
    let px = Px::new();
    px.scan();
    let (code, v) = px.json(&["send", "--no-wait"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["state"], "uploaded");
    assert_eq!(px.state(), "uploaded");
    let (code, v) = px.json(&["session", "check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["state"], "confirmed");
    assert!(px.no_session());
}

#[test]
fn session_check_with_a_pending_task_exits_0_and_keeps_the_session() {
    let mut script = PScript::new(TOKEN);
    script.task = TaskBehavior::Pending;
    let px = Px::with(script);
    px.scan();
    assert_eq!(px.json(&["send", "--no-wait"]).0, 0);
    let (code, v) = px.json(&["session", "check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["task_status"], "PENDING");
    assert_eq!(px.state(), "uploaded");
}

// ---- AC-20 --------------------------------------------------------------------------

#[test]
fn ac20_a_failed_task_is_exit_35_and_the_session_returns_to_merged() {
    let mut script = PScript::new(TOKEN);
    script.task = TaskBehavior::Failure("unsupported file".into());
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 35, "{v}");
    assert_eq!(px.state(), "merged");
    // The PDF is still exportable.
    assert_eq!(
        px.env
            .code(&["export", "-o", px.env.out_pdf().to_str().unwrap()]),
        0
    );
}

#[test]
fn crw04_a_success_for_another_task_is_exit_34_and_nothing_is_purged() {
    let mut script = PScript::new(TOKEN);
    script.task = TaskBehavior::OtherTask { document_id: 99 };
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 34, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("different task"),
        "{v}"
    );
    assert!(!px.no_session(), "the session must not be purged");
    assert_eq!(px.state(), "uploaded");
}

#[test]
fn ac20_a_duplicate_is_exit_36() {
    let mut script = PScript::new(TOKEN);
    script.task = TaskBehavior::Duplicate { of: 17 };
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 36, "{v}");
    assert_eq!(v["error"]["details"]["duplicate_of"], 17);
    assert_eq!(px.state(), "merged");
}

#[test]
fn a_3x_duplicate_is_a_non_fatal_warning() {
    let mut script = PScript::new(TOKEN);
    script.duplicate_documents = vec![7, 9];
    let px = Px::with(script);
    px.scan();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["state"], "confirmed");
    assert_eq!(v["possible_duplicate_of"], serde_json::json!([7, 9]));
}

#[test]
fn no_duplicates_gives_an_empty_list() {
    let px = Px::with(PScript::new(TOKEN));
    px.scan();
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["possible_duplicate_of"], serde_json::json!([]));
}

#[test]
fn ac20_a_slow_task_times_out_with_exit_37_and_stays_uploaded() {
    let mut script = PScript::new(TOKEN);
    script.task = TaskBehavior::Pending;
    let px = Px::with(script);
    px.scan();
    let started = std::time::Instant::now();
    let (code, v) = px.json(&["send", "--wait-timeout", "1"]);
    assert_eq!(code, 37, "{v}");
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(px.state(), "uploaded");
    // Later the task finishes.
    px.paperless
        .update(|s| s.task = TaskBehavior::Success { document_id: 9 });
    let (code, v) = px.json(&["session", "check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["document_id"], 9);
}

#[test]
fn ac20_session_check_failure_returns_the_session_to_merged() {
    let px = Px::new();
    px.scan();
    assert_eq!(px.json(&["send", "--no-wait"]).0, 0);
    px.paperless
        .update(|s| s.task = TaskBehavior::Failure("boom".into()));
    let (code, _) = px.json(&["session", "check"]);
    assert_eq!(code, 35);
    assert_eq!(px.state(), "merged");
}

#[test]
fn ac7_upload_rejections_map_to_their_exit_codes_and_keep_the_session() {
    for (status, expected) in [(403u16, 33), (413, 34), (500, 34)] {
        let mut script = PScript::new(TOKEN);
        script.upload = UploadBehavior::Status(status);
        let px = Px::with(script);
        px.scan();
        let (code, v) = px.json(&["send"]);
        assert_eq!(code, expected, "status {status}: {v}");
        assert_eq!(px.state(), "merged");
        assert_eq!(
            px.env
                .code(&["export", "-o", px.env.out_pdf().to_str().unwrap()]),
            0
        );
    }
}

#[test]
fn ac7_a_wrong_token_is_exit_32_and_a_dropped_connection_is_exit_30_or_34() {
    let px = Px::new();
    px.scan();
    px.set_token("wrong-token");
    let (code, _) = px.json(&["send"]);
    assert_eq!(code, 32);
    assert_eq!(px.state(), "merged");
    px.set_token(TOKEN);
    px.paperless.update(|s| s.upload = UploadBehavior::Hangup);
    let (code, _) = px.json(&["send"]);
    assert!(matches!(code, 30 | 34), "{code}");
    assert_eq!(px.state(), "merged");
}

#[test]
fn a_connection_that_cannot_be_made_is_exit_30() {
    let px = Px::new();
    px.scan();
    // Rewrite the config to a port nobody listens on.
    let text = std::fs::read_to_string(px.env.config_path()).unwrap();
    let text = text.replace(&px.paperless.url(), "http://127.0.0.1:1");
    std::fs::write(px.env.config_path(), text).unwrap();
    let (code, _) = px.json(&["send"]);
    assert_eq!(code, 30);
    assert_eq!(px.state(), "merged");
}

#[test]
fn a_redirect_is_not_followed_and_is_exit_31() {
    let px = Px::new();
    px.scan();
    px.paperless.update(|s| {
        s.upload = UploadBehavior::Redirect {
            status: 307,
            location: "http://127.0.0.1:1/elsewhere".into(),
        };
    });
    let (code, v) = px.json(&["send"]);
    assert_eq!(code, 31, "{v}");
    assert_eq!(px.state(), "merged");
}

// ---- AC-11 --------------------------------------------------------------------------

#[test]
fn ac11_page_count_mismatch_blocks_send_without_any_network_contact() {
    let paperless = MockPaperless::start(PScript::new(TOKEN));
    let env = Env::with_config(
        vec![
            JobScript::numbered(&fronts(3)),
            JobScript::numbered(&backs_reversed(2)),
        ],
        &server_block(&paperless.url(), ""),
    );
    let secrets = env.dir.path().join("secrets");
    let run = |args: &[&str]| {
        let out = env
            .command()
            .env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            .arg("--json")
            .args(args)
            .write_stdin(format!("{TOKEN}\n"))
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), common::parse_json(&out))
    };
    assert_eq!(run(&["server", "set-token", "mock", "--token-stdin"]).0, 0);
    assert_eq!(run(&["scan", "start", "--profile", "invoice"]).0, 0);
    // Pass 2 itself succeeds; the mismatch blocks export and send.
    assert_eq!(run(&["scan", "pass2"]).0, 0);
    let (code, v) = run(&["send"]);
    assert_eq!(code, 20, "{v}");
    assert!(paperless.requests().is_empty());
    assert!(paperless.uploads().is_empty());
}

#[test]
fn ac11_pass2_send_on_a_mismatch_is_exit_20_and_keeps_the_session() {
    let paperless = MockPaperless::start(PScript::new(TOKEN));
    let env = Env::with_config(
        vec![
            JobScript::numbered(&fronts(3)),
            JobScript::numbered(&backs_reversed(2)),
        ],
        &server_block(&paperless.url(), ""),
    );
    let secrets = env.dir.path().join("secrets");
    let run = |args: &[&str]| {
        let out = env
            .command()
            .env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            .arg("--json")
            .args(args)
            .write_stdin(format!("{TOKEN}\n"))
            .output()
            .unwrap();
        out.status.code().unwrap_or(-1)
    };
    assert_eq!(run(&["server", "set-token", "mock", "--token-stdin"]), 0);
    assert_eq!(run(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(run(&["scan", "pass2", "--send"]), 20);
    assert!(paperless.uploads().is_empty());
    assert_eq!(env.sessions().len(), 1);
}

// ---- --send -------------------------------------------------------------------------

#[test]
fn scan_start_send_on_a_simplex_profile_scans_uploads_and_purges() {
    let px = Px::new();
    let (code, v) = px.json(&["scan", "start", "--profile", "simplex", "--send"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["send"]["state"], "confirmed");
    assert_eq!(px.paperless.uploads().len(), 1);
    assert!(px.no_session());
}

#[test]
fn scan_start_send_needs_a_simplex_profile_and_does_not_scan() {
    let px = Px::new();
    let (code, v) = px.json(&["scan", "start", "--profile", "invoice", "--send"]);
    assert_eq!(code, 2, "{v}");
    assert_eq!(px.env.mock.jobs_created(), 0);
    let (code, _) = px.json(&[
        "scan",
        "start",
        "--profile",
        "simplex",
        "--send",
        "--detach",
    ]);
    assert_eq!(code, 2);
}

#[test]
fn scan_start_send_without_a_token_fails_before_scanning() {
    let px = Px::new();
    std::fs::remove_dir_all(&px.secrets).unwrap();
    let (code, v) = px.json(&["scan", "start", "--profile", "simplex", "--send"]);
    assert_eq!(code, 40, "{v}");
    assert_eq!(px.env.mock.jobs_created(), 0);
}

#[test]
fn pass2_send_uploads_the_merged_duplex_document() {
    let paperless = MockPaperless::start(PScript::new(TOKEN));
    let env = Env::with_config(
        vec![
            JobScript::numbered(&fronts(2)),
            JobScript::numbered(&backs_reversed(2)),
        ],
        &server_block(&paperless.url(), ""),
    );
    let secrets = env.dir.path().join("secrets");
    let run = |args: &[&str]| {
        let out = env
            .command()
            .env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            .arg("--json")
            .args(args)
            .write_stdin(format!("{TOKEN}\n"))
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), common::parse_json(&out))
    };
    assert_eq!(run(&["server", "set-token", "mock", "--token-stdin"]).0, 0);
    assert_eq!(run(&["scan", "start", "--profile", "invoice"]).0, 0);
    let (code, v) = run(&["scan", "pass2", "--send"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["send"]["state"], "confirmed");
    assert_eq!(paperless.uploads().len(), 1);
    assert!(env.sessions().is_empty());
}

// ---- AC-21: TLS ---------------------------------------------------------------------

fn tls_setup(pki: &TestPki) -> (MockPaperless, Env, PathBuf) {
    let paperless = MockPaperless::start_tls(PScript::new(TOKEN), &pki.server_identity());
    let env = Env::with_config(
        vec![JobScript::numbered(&fronts(2))],
        &format!(
            "[[servers]]\nname = \"mock\"\nurl = \"{}\"\n",
            paperless.url()
        ),
    );
    let ca = env.dir.path().join("ca.pem");
    std::fs::write(&ca, pki.ca_pem()).unwrap();
    let secrets = env.dir.path().join("secrets");
    (paperless, env, secrets)
}

#[test]
fn ac21_an_unknown_ca_is_exit_31_and_a_ca_file_makes_it_work() {
    let pki = TestPki::new();
    let (paperless, env, secrets) = tls_setup(&pki);
    let run = |args: &[&str], envs: &[(&str, &Path)]| {
        let mut c = env.command();
        c.env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            // Proxies in the environment must be ignored.
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("HTTP_PROXY", "http://127.0.0.1:1");
        for (k, v) in envs {
            c.env(k, v);
        }
        let out = c
            .arg("--json")
            .args(args)
            .write_stdin(format!("{TOKEN}\n"))
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), common::parse_json(&out))
    };
    assert_eq!(
        run(&["server", "set-token", "mock", "--token-stdin"], &[]).0,
        0
    );
    // No trust for the test CA: refused, nothing sent.
    let (code, v) = run(&["server", "test", "mock"], &[]);
    assert_eq!(code, 31, "{v}");
    assert!(paperless.requests().is_empty());
    // With the CA file in the server entry it works (the entry is rewritten by `add`).
    let ca = env.dir.path().join("ca.pem");
    let text = std::fs::read_to_string(env.config_path()).unwrap();
    std::fs::write(
        env.config_path(),
        text.replace(
            "[[servers]]\nname = \"mock\"\n",
            &format!(
                "[[servers]]\nname = \"mock\"\nca_file = \"{}\"\n",
                ca.display()
            ),
        ),
    )
    .unwrap();
    let (code, v) = run(&["server", "test", "mock"], &[]);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn crw03_a_system_trusted_ca_works_without_a_pem_and_a_ca_file_replaces_it() {
    // The platform verifier reads the system trust store; on Linux that is where
    // SSL_CERT_FILE points (on macOS it is the Keychain, covered by the G2 checklist).
    let pki = TestPki::new();
    let (paperless, env, secrets) = tls_setup(&pki);
    let system_ca = env.dir.path().join("ca.pem");
    let run = |args: &[&str]| {
        let out = env
            .command()
            .env("WENDEBLATT_TEST_SECRET_DIR", &secrets)
            .env("SSL_CERT_FILE", &system_ca)
            .arg("--json")
            .args(args)
            .write_stdin(format!("{TOKEN}\n"))
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), common::parse_json(&out))
    };
    assert_eq!(run(&["server", "set-token", "mock", "--token-stdin"]).0, 0);
    let (code, v) = run(&["server", "test", "mock"]);
    assert_eq!(code, 0, "system trust without a ca_file: {v}");
    assert!(!paperless.requests().is_empty());
    // A ca_file with another CA replaces the system trust for this server.
    let other = env.dir.path().join("other-ca.pem");
    std::fs::write(&other, TestPki::new().ca_pem()).unwrap();
    let text = std::fs::read_to_string(env.config_path()).unwrap();
    std::fs::write(
        env.config_path(),
        text.replace(
            "[[servers]]\nname = \"mock\"\n",
            &format!(
                "[[servers]]\nname = \"mock\"\nca_file = \"{}\"\n",
                other.display()
            ),
        ),
    )
    .unwrap();
    let (code, v) = run(&["server", "test", "mock"]);
    assert_eq!(code, 31, "a ca_file replaces the system trust: {v}");
}

#[test]
fn ac21_server_add_with_ca_file_validates_and_stores_it() {
    let pki = TestPki::new();
    let paperless = MockPaperless::start_tls(PScript::new(TOKEN), &pki.server_identity());
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki.ca_pem()).unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "schema_version = 1\n").unwrap();
    let out = Command::new(common::BIN)
        .env("WENDEBLATT_HOME", dir.path().join("home"))
        .env("WENDEBLATT_CONFIG", &config)
        .env("WENDEBLATT_TEST_SECRET_DIR", dir.path().join("s"))
        .args(["--json", "server", "add", "tls", "--url"])
        .arg(format!("{}/dashboard", paperless.url()))
        .arg("--ca-file")
        .arg(&ca)
        .arg("--token-stdin")
        .write_stdin(format!("{TOKEN}\n"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let out = Command::new(common::BIN)
        .env("WENDEBLATT_HOME", dir.path().join("home"))
        .env("WENDEBLATT_CONFIG", &config)
        .env("WENDEBLATT_TEST_SECRET_DIR", dir.path().join("s"))
        .args(["--json", "server", "test", "tls"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    // A garbage CA file is refused at `add` (exit 60) and nothing is written.
    let bad = dir.path().join("bad.pem");
    std::fs::write(&bad, "not a certificate").unwrap();
    let out = Command::new(common::BIN)
        .env("WENDEBLATT_HOME", dir.path().join("home"))
        .env("WENDEBLATT_CONFIG", &config)
        .env("WENDEBLATT_TEST_SECRET_DIR", dir.path().join("s"))
        .args(["--json", "server", "add", "bad", "--url"])
        .arg(paperless.url())
        .arg("--ca-file")
        .arg(&bad)
        .arg("--token-stdin")
        .write_stdin(format!("{TOKEN}\n"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(60), "{out:?}");
    assert!(!std::fs::read_to_string(&config).unwrap().contains("bad"));
}

// ---- doctor -------------------------------------------------------------------------

#[test]
fn doctor_reports_each_check_and_exits_0_when_all_is_well() {
    let px = Px::new();
    let (code, v) = px.json(&["doctor"]);
    assert_eq!(code, 0, "{v}");
    let checks = v["checks"].as_array().unwrap();
    let ids: Vec<&str> = checks.iter().map(|c| c["id"].as_str().unwrap()).collect();
    for want in ["config", "session_store", "secret_store", "server:mock"] {
        assert!(ids.contains(&want), "{ids:?}");
    }
    assert!(v["summary"]["ok"].as_u64().unwrap() >= 3);
    // The scanner is reported as a manual URL; discovery found nothing (test fake): a
    // warning with the Local Network hint, not a failure.
    let scanner = checks.iter().find(|c| c["id"] == "scanner:mock").unwrap();
    assert_eq!(scanner["discovery"], "manual");
    let discovery = checks.iter().find(|c| c["id"] == "discovery").unwrap();
    assert_eq!(discovery["status"], "warn");
    assert!(
        discovery["hint"]
            .as_str()
            .unwrap()
            .contains("Local Network")
    );
    for c in checks {
        assert!(["ok", "warn", "fail", "skipped"].contains(&c["status"].as_str().unwrap()));
    }
}

#[test]
fn doctor_exits_with_the_code_of_the_first_failure_and_lists_all_checks() {
    let px = Px::new();
    px.set_token("wrong");
    let (code, v) = px.json(&["doctor"]);
    assert_eq!(code, 32, "{v}");
    assert_eq!(v["error"]["code"], "unauthorized");
    let checks = v["error"]["details"]["checks"].as_array().unwrap();
    assert!(checks.iter().any(|c| c["status"] == "fail"));
}

#[test]
fn doctor_works_with_a_broken_config() {
    let px = Px::new();
    std::fs::write(px.env.config_path(), "this is [not toml").unwrap();
    let (code, v) = px.json(&["doctor"]);
    assert_eq!(code, 60, "{v}");
    assert_eq!(v["error"]["details"]["checks"][0]["id"], "config");
}
