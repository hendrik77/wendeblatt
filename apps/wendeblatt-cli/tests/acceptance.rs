//! Acceptance criteria of the v0.1 plan against the mock scanner: AC-1, AC-2,
//! AC-3, AC-17, AC-23, restarts, cancel, `--detach` and the failure paths of a
//! pass. Every test runs the real binary with a private `WENDEBLATT_HOME`.
#![allow(missing_docs)]

mod common;

use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{Env, backs_reversed, fronts, pdf_tags};
use serde_json::Value;
use wendeblatt_scanner::mock::{Create, JobScript};

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn session_value(env: &Env) -> Value {
    let (code, v) = env.json(&["session", "show"]);
    assert_eq!(code, 0, "{v}");
    v["session"].clone()
}

// ---- AC-1 ---------------------------------------------------------------------

#[test]
fn ac1_five_sheets_with_reversed_backs_export_in_order() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)),
        JobScript::numbered(&backs_reversed(5)),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 5);
    assert_eq!(v["session"]["next_action"], "run_pass2");
    assert_eq!(v["exit_reason"], "complete");

    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pages_back"], 5);
    assert_eq!(v["session"]["state"], "merged");
    assert_eq!(v["session"]["output_pages"], 10);

    let (code, v) = env.json(&["export", "-o", env.out_pdf().to_str().unwrap()]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["pages"], 10);
    assert_eq!(pdf_tags(&env.out_pdf()), (1..=10).collect::<Vec<_>>());
}

#[test]
fn the_human_output_names_the_next_step() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(2)),
        JobScript::numbered(&backs_reversed(2)),
    ]);
    let out = env
        .command()
        .args(["scan", "start", "--profile", "invoice"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Flip the stack and run: wendeblatt scan pass2"),
        "{text}"
    );
    let out = env.command().args(["scan", "pass2"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("wendeblatt export"), "{text}");
}

// ---- AC-2 ---------------------------------------------------------------------

#[test]
fn ac2_page_count_mismatch_blocks_export_until_resolved() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)),
        // The last sheet has no back: backs of sheets 4..1.
        JobScript::numbered(&backs_reversed(4)),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["state"], "open");
    assert_eq!(v["session"]["alignment"]["state"], "unresolved");
    assert_eq!(v["session"]["next_action"], "resolve_alignment");

    let (code, v) = env.json(&["export", "-o", env.out_pdf().to_str().unwrap()]);
    assert_eq!(code, 20, "{v}");
    assert_eq!(v["error"]["code"], "page_mismatch");
    assert!(!env.out_pdf().exists(), "no file on a refused export");

    let (code, v) = env.json(&["session", "resolve", "--accept-default"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["state"], "merged");
    assert_eq!(v["session"]["alignment"]["source"], "default-confirmed");
    assert_eq!(v["session"]["output_pages"], 9);

    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), (1..=9).collect::<Vec<_>>());
}

#[test]
fn explicit_missing_back_list_orders_the_pages() {
    // Sheet 2 has no back: backs exist for sheets 1, 3 only.
    let env = Env::new(vec![
        JobScript::numbered(&fronts(3)),
        JobScript::numbered(&[6, 2]),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "pass2"]), 0);
    let (code, v) = env.json(&["session", "resolve", "--missing-back", "2"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["session"]["alignment"]["missing_back"],
        serde_json::json!([2])
    );
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    // F1 B1 F2 F3 B3 with tags: 1, 2, 3, 5, 6.
    assert_eq!(pdf_tags(&env.out_pdf()), vec![1, 2, 3, 5, 6]);
}

// ---- AC-3 ---------------------------------------------------------------------

#[test]
fn ac3_jam_in_pass_2_keeps_the_fronts_and_pass_2_can_be_repeated() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)),
        JobScript::numbered(&backs_reversed(5)).with_jam_at(3),
        JobScript::numbered(&backs_reversed(5)),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);

    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 12, "{v}");
    assert_eq!(v["error"]["code"], "adf_fault");
    assert_eq!(v["error"]["details"]["pages"], 2);
    let session = session_value(&env);
    assert_eq!(
        session["pass1"],
        serde_json::json!({"state": "complete", "pages": 5})
    );
    assert_eq!(
        session["pass2"],
        serde_json::json!({"state": "interrupted", "pages": 2})
    );
    assert_eq!(session["state"], "open");

    // Export is refused while pass 2 is incomplete.
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        53
    );

    // Pass 2 again: the partial pages are replaced, no --force needed (P2).
    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass2"]["pages"], 5);
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), (1..=10).collect::<Vec<_>>());
}

#[test]
fn a_jam_in_the_first_pass_is_exit_12_and_leaves_no_empty_session_for_a_new_start() {
    let env = Env::new(vec![JobScript::numbered(&fronts(4)).with_jam_at(1)]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 12, "{v}");
    assert!(env.sessions().is_empty(), "an empty new session is removed");
}

#[test]
fn a_jam_in_the_first_pass_with_pages_keeps_the_session_for_a_restart() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(4)).with_jam_at(3),
        JobScript::numbered(&fronts(4)),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 12, "{v}");
    let id = env.only_session_id();
    assert_eq!(session_value(&env)["pass1"]["state"], "interrupted");
    // Restart pass 1 of the same session (A.5): no flag needed for `interrupted`.
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--session", &id]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 4);
    assert_eq!(env.sessions().len(), 1);
}

// ---- AC-17 --------------------------------------------------------------------

#[test]
fn ac17_empty_feeder_in_pass_2_keeps_the_session_and_no_back_exports_the_fronts() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)),
        JobScript::empty_feeder_conflict(),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 11, "{v}");
    assert_eq!(v["error"]["code"], "adf_empty");
    let session = session_value(&env);
    assert_eq!(
        session["pass2"]["state"], "pending",
        "pass 2 returns to pending"
    );
    assert_eq!(session["state"], "open");

    let (code, v) = env.json(&["session", "resolve", "--no-back"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["state"], "merged");
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), fronts(5));
}

#[test]
fn an_empty_feeder_reported_after_job_creation_is_also_exit_11() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(2)),
        JobScript::empty_feeder(),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "pass2"]), 11);
    assert_eq!(session_value(&env)["pass2"]["state"], "pending");
}

#[test]
fn an_empty_feeder_at_the_start_leaves_no_session() {
    let env = Env::new(vec![JobScript::empty_feeder_conflict()]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 11);
    assert!(env.sessions().is_empty());
}

// ---- AC-23 --------------------------------------------------------------------

#[test]
fn ac23_default_session_rule_none_one_and_several() {
    let env = Env::new(vec![
        JobScript::numbered(&[1, 3]),
        JobScript::numbered(&[5, 7]),
        JobScript::numbered(&[8, 6]),
    ]);
    // None: exit 50.
    let (code, v) = env.json(&["scan", "status"]);
    assert_eq!(code, 50, "{v}");
    assert_eq!(v["error"]["code"], "session_not_found");

    // One: the default works.
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let first = env.only_session_id();
    let (code, v) = env.json(&["scan", "status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["id"], first.as_str());

    // A leftover open session does not block a new start; now there are two.
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.sessions().len(), 2);
    for args in [
        vec!["scan", "status"],
        vec!["scan", "pass2"],
        vec!["scan", "wait"],
        vec!["scan", "cancel"],
        vec!["session", "show"],
        vec!["session", "resolve", "--accept-default"],
        vec!["export", "-o", "x.pdf"],
    ] {
        let (code, v) = env.json(&args);
        assert_eq!(code, 51, "{args:?}: {v}");
        assert_eq!(v["error"]["code"], "session_ambiguous");
        assert_eq!(
            v["error"]["details"]["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    // With --session it works, and the pass runs on the chosen session only.
    let (code, v) = env.json(&["scan", "pass2", "--session", &first]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["id"], first.as_str());
    // Unknown (but well-formed) ID: exit 50.
    assert_eq!(
        env.code(&["scan", "status", "--session", "00000000000000000000000000"]),
        50
    );
    // Malformed ID: usage error.
    assert_eq!(env.code(&["scan", "status", "--session", "../etc"]), 2);
}

// ---- restarts and locks ----------------------------------------------------------

#[test]
fn restarting_a_complete_pass_needs_force_without_a_terminal() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(2)),
        JobScript::numbered(&[11, 13, 15]),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let id = env.only_session_id();
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--session", &id]);
    assert_eq!(code, 53, "{v}");
    assert_eq!(v["error"]["code"], "session_state");
    // The refused restart changed nothing.
    assert_eq!(session_value(&env)["pass1"]["pages"], 2);
    let (code, v) = env.json(&[
        "scan",
        "start",
        "--profile",
        "invoice",
        "--session",
        &id,
        "--force",
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 3);
}

/// CRV-01: a restart whose job creation fails must leave the old pass intact.
#[test]
fn a_restart_that_fails_at_job_creation_keeps_the_old_pages() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)),
        JobScript::empty_feeder_conflict(),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let id = env.only_session_id();
    let args = |extra: &'static [&'static str]| {
        let mut v = vec!["scan", "start", "--profile", "invoice", "--session", &id];
        v.extend_from_slice(extra);
        v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>()
    };
    // Empty feeder: exit 11.
    let a = args(&["--force"]);
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    assert_eq!(env.code(&refs), 11);
    let s = session_value(&env);
    assert_eq!(s["pass1"]["state"], "complete", "{s}");
    assert_eq!(s["pass1"]["pages"], 5);
    assert_eq!(s["pages_front"], 5);
    // Unreachable scanner: exit 10.
    let a = args(&["--force", "--scanner", "http://127.0.0.1:9/eSCL"]);
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    assert_eq!(env.code(&refs), 10);
    let s = session_value(&env);
    assert_eq!(s["pass1"]["state"], "complete", "{s}");
    assert_eq!(s["pass1"]["pages"], 5);
    // The page files are still on disk and the PDF export still works.
    assert_eq!(env.code(&["session", "resolve", "--no-back"]), 0);
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), fronts(5));
}

/// CRV-01 (second half): a failed `scan pass2` must not drop a stored `--no-back`.
#[test]
fn a_failed_pass_2_start_keeps_a_stored_no_back_alignment() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(3)),
        JobScript::empty_feeder_conflict(),
        JobScript::empty_feeder_conflict(),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "pass2"]), 11);
    assert_eq!(env.code(&["session", "resolve", "--no-back"]), 0);
    assert_eq!(session_value(&env)["state"], "merged");
    assert_eq!(env.code(&["scan", "pass2"]), 11);
    let s = session_value(&env);
    assert_eq!(s["state"], "merged", "{s}");
    assert_eq!(s["alignment"]["state"], "resolved", "{s}");
}

#[test]
fn pass_2_before_pass_1_and_on_a_simplex_session_is_exit_53() {
    let env = Env::new(vec![JobScript::numbered(&fronts(2))]);
    assert_eq!(env.code(&["scan", "start", "--profile", "simplex"]), 0);
    let (code, v) = env.json(&["scan", "pass2"]);
    assert_eq!(code, 53, "{v}");
    // A simplex session is merged after pass 1 and can be exported at once.
    assert_eq!(session_value(&env)["state"], "merged");
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), vec![1, 3]);
}

/// AC-23 (CRV-T1): a second `scan start` while a pass really runs on the same
/// scanner is exit 13, creates no session and does not touch the running one.
#[test]
fn a_second_start_while_a_pass_runs_on_the_scanner_is_exit_13() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(4)).with_page_delay(Duration::from_millis(400)),
        JobScript::numbered(&[101]),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();

    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 13, "{v}");
    assert_eq!(v["error"]["code"], "scanner_busy");
    assert_eq!(env.sessions().len(), 1, "no second session");
    assert_eq!(env.mock.jobs_created(), 1, "the scanner got no second job");
    let running = session_value(&env);
    assert_eq!(running["id"], id.as_str());
    assert_eq!(running["pass1"]["state"], "running", "{running}");

    // The running pass is undisturbed and completes with all its pages.
    let (code, v) = env.json(&["scan", "wait"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 4);
}

#[test]
fn a_busy_scanner_is_exit_13_and_a_persistent_503_does_not_hang() {
    let env = Env::new(vec![
        JobScript::numbered(&[1]).with_create(Create::AlwaysBusy),
    ]);
    let started = Instant::now();
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 13);
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(env.sessions().is_empty());
}

#[test]
fn an_unreachable_scanner_is_exit_10() {
    let env = Env::new(vec![JobScript::numbered(&[1])]);
    // Port 9 (discard) on loopback: nothing listens.
    let (code, v) = env.json(&[
        "scan",
        "start",
        "--profile",
        "invoice",
        "--scanner",
        "http://127.0.0.1:9/eSCL",
    ]);
    assert_eq!(code, 10, "{v}");
    assert_eq!(v["error"]["code"], "scanner_unreachable");
    assert!(env.sessions().is_empty());
}

#[test]
fn scanner_and_profile_errors_are_config_errors() {
    let env = Env::new(vec![JobScript::numbered(&[1])]);
    for args in [
        vec!["scan", "start", "--profile", "nope"],
        vec!["scan", "start", "--profile", "invoice", "--scanner", "nope"],
        vec!["profile", "show", "nope"],
    ] {
        let (code, v) = env.json(&args);
        assert_eq!(code, 60, "{args:?}: {v}");
        assert_eq!(v["error"]["code"], "config");
    }
    // An https:// scanner without a pinned certificate is a transport-policy error.
    let (code, v) = env.json(&[
        "scan",
        "start",
        "--profile",
        "invoice",
        "--scanner",
        "https://scanner.local/eSCL",
    ]);
    assert_eq!(code, 31, "{v}");
    assert!(env.sessions().is_empty());
    // A resolution the feeder does not offer is refused before a job exists.
    let env = Env::with_config(
        vec![JobScript::numbered(&[1])],
        "[[profiles]]\nslug = \"hires\"\nscanner = \"mock\"\nresolution_dpi = 1200\n",
    );
    let (code, v) = env.json(&["scan", "start", "--profile", "hires"]);
    assert_eq!(code, 60, "{v}");
    assert_eq!(env.mock.jobs_created(), 0);
    assert!(env.sessions().is_empty());
}

#[test]
fn a_rogue_scanner_response_is_exit_14() {
    use wendeblatt_scanner::mock::{MockOptions, MockScanner, Script};
    let env = Env::new(vec![JobScript::numbered(&[1])]);
    let rogue = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(
        MockOptions {
            capabilities_body: Some("<ScannerCapabilities><Adf>".into()),
            ..MockOptions::default()
        },
    ));
    let (code, v) = env.json(&[
        "scan",
        "start",
        "--profile",
        "invoice",
        "--scanner",
        &rogue.url(),
    ]);
    assert_eq!(code, 14, "{v}");
    assert!(env.sessions().is_empty());
}

// ---- cancel ---------------------------------------------------------------------

fn spawn_slow_pass(env: &Env) -> std::process::Child {
    let child = env
        .std_command()
        .args(["scan", "start", "--profile", "invoice"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until("the first page", || {
        let (_, v) = env.json(&["session", "list"]);
        v["sessions"]
            .as_array()
            .and_then(|s| s.first())
            .is_some_and(|s| s["pass1"]["pages"].as_u64().unwrap_or(0) >= 1)
    });
    child
}

#[test]
fn scan_cancel_stops_the_worker_with_exit_15_and_keeps_the_session() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(600)),
    ]);
    let mut child = spawn_slow_pass(&env);

    let (code, v) = env.json(&["scan", "cancel"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["cancelled"], true);
    assert_eq!(v["session"]["pass1"]["state"], "interrupted");
    assert!(v["session"]["pass1"]["pages"].as_u64().unwrap() >= 1);

    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(15), "the worker exits with 15");
    assert!(env.mock.delete_count() >= 1, "the eSCL job was cancelled");

    // The session is intact; waiting reports the interruption, and so can a restart.
    let (code, v) = env.json(&["scan", "wait"]);
    assert_eq!(code, 15, "{v}");
    assert_eq!(env.sessions().len(), 1);
    assert_eq!(env.code(&["session", "show"]), 0);
    // Nothing running any more: cancel is a no-op.
    let (code, v) = env.json(&["scan", "cancel"]);
    assert_eq!(code, 0);
    assert_eq!(v["cancelled"], false);
}

#[test]
fn sigterm_cancels_the_job_and_exits_with_15() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(600)),
    ]);
    let mut child = spawn_slow_pass(&env);
    let killed = std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    assert_eq!(child.wait().unwrap().code(), Some(15));
    assert!(env.mock.delete_count() >= 1);
    let session = session_value(&env);
    assert_eq!(session["pass1"]["state"], "interrupted");
    assert!(session["pass1"]["pages"].as_u64().unwrap() >= 1);
}

/// CRV-03: `scan cancel` must never signal a process just because its PID is in the
/// lock file (the file keeps the PID of a SIGKILLed worker, and PIDs are reused).
#[test]
fn scan_cancel_does_not_signal_the_pid_found_in_the_lock_file() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(600)),
    ]);
    let mut child = spawn_slow_pass(&env);
    child.kill().unwrap(); // SIGKILL: the lock is free, the manifest says `running`
    let _ = child.wait();
    let id = std::fs::read_dir(env.home().join("sessions"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .to_string_lossy()
        .to_string();

    // An unrelated process whose PID ends up in the lock file, while another
    // command briefly holds the lock (so the session still looks busy).
    let mut victim = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let lock_path = env.home().join("sessions").join(&id).join("lock");
    std::fs::write(&lock_path, format!("{}\n", victim.id())).unwrap();
    let holder = std::fs::File::open(&lock_path).unwrap();
    holder.try_lock().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        drop(holder);
    });

    let (code, v) = env.json(&["scan", "cancel", "--session", &id]);
    release.join().unwrap();
    let victim_alive = victim.try_wait().unwrap().is_none();
    let _ = victim.kill();
    let _ = victim.wait();
    assert!(victim_alive, "an unrelated process was signalled");
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["cancelled"], true);
}

/// A leftover cancel request (the worker died before it read it) must not cancel
/// the next pass.
#[test]
fn a_stale_cancel_request_does_not_cancel_the_next_pass() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(3)).with_jam_at(2),
        JobScript::numbered(&fronts(3)).with_page_delay(Duration::from_millis(100)),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 12);
    let id = env.only_session_id();
    let dir = env.home().join("sessions").join(&id);
    std::fs::write(dir.join("cancel"), b"").unwrap();
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--session", &id]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 3);
    assert!(!dir.join("cancel").exists());
}

#[test]
fn sighup_cancels_the_job_like_sigterm() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(600)),
    ]);
    let mut child = spawn_slow_pass(&env);
    let sent = std::process::Command::new("kill")
        .args(["-HUP", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert_eq!(child.wait().unwrap().code(), Some(15));
    assert_eq!(env.mock.delete_count(), 1, "the eSCL job was released");
    assert_eq!(session_value(&env)["pass1"]["state"], "interrupted");
}

/// CRV-05: every abnormal end releases the eSCL job (`DELETE`).
#[test]
fn a_pass_that_exceeds_the_page_limit_releases_the_scanner_job() {
    let env = Env::with_config(
        vec![JobScript::numbered(&fronts(3))],
        "[limits]\nmax_pages_per_pass = 2\n",
    );
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 14, "{v}");
    assert_eq!(env.mock.delete_count(), 1, "the job was deleted");
    // The valid pages are kept and the scanner is free for a retry.
    assert_eq!(session_value(&env)["pass1"]["pages"], 2);
}

/// CRV-06: exactly `max_pages_per_pass` sheets is a clean pass.
#[test]
fn a_pass_of_exactly_max_pages_per_pass_is_clean() {
    let env = Env::with_config(
        vec![JobScript::numbered(&fronts(2))],
        "[limits]\nmax_pages_per_pass = 2\n",
    );
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["pass1"]["pages"], 2);
    assert_eq!(env.mock.delete_count(), 0);
}

#[test]
fn a_killed_worker_is_recovered_as_interrupted() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(600)),
    ]);
    let mut child = spawn_slow_pass(&env);
    child.kill().unwrap(); // SIGKILL: no cleanup, the OS drops the lock
    let _ = child.wait();
    let (code, v) = env.json(&["scan", "status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["session"]["pass1"]["state"], "interrupted",
        "AC-22: stale pass detected"
    );
}

// ---- --detach and scan wait --------------------------------------------------------

#[test]
fn detach_returns_at_once_and_wait_blocks_until_the_pass_is_done() {
    let env = Env::new(vec![
        // Slow enough that even a stalled test process sees the pass still running.
        JobScript::numbered(&fronts(3)).with_page_delay(Duration::from_secs(1)),
        JobScript::numbered(&backs_reversed(3)).with_page_delay(Duration::from_millis(250)),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    // No wall-clock bound (flaky on loaded CI runners): the structural proof that
    // `--detach` returned before the pass ended is that the pass is still running
    // and pages are still to come.
    assert_eq!(v["detached"], true);
    assert_eq!(v["exit_reason"], Value::Null);
    assert_eq!(v["session"]["pass1"]["state"], "running");
    let id = v["session"]["id"].as_str().unwrap().to_string();

    // A command that needs the lock sees the running worker.
    assert_eq!(env.code(&["session", "resolve", "--accept-default"]), 52);

    let (code, v) = env.json(&["scan", "wait"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["session"]["id"], id.as_str());
    assert_eq!(
        v["session"]["pass1"],
        serde_json::json!({"state": "complete", "pages": 3})
    );

    let (code, v) = env.json(&["scan", "pass2", "--detach"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["pass"], 2);
    assert_eq!(env.code(&["scan", "wait"]), 0);
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    assert_eq!(pdf_tags(&env.out_pdf()), (1..=6).collect::<Vec<_>>());
}

#[test]
fn a_detached_pass_that_cannot_start_fails_synchronously() {
    let env = Env::new(vec![JobScript::empty_feeder_conflict()]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 11, "{v}");
    assert_eq!(v["error"]["code"], "adf_empty");
    let (code, v) = env.json(&["scan", "start", "--profile", "nope", "--detach"]);
    assert_eq!(code, 60, "{v}");
}

#[test]
fn wait_reports_a_jam_of_a_detached_pass_with_exit_12() {
    let env = Env::new(vec![JobScript::numbered(&fronts(4)).with_jam_at(2)]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = env.json(&["scan", "wait"]);
    assert_eq!(code, 12, "{v}");
    assert_eq!(v["error"]["code"], "adf_fault");
    assert_eq!(session_value(&env)["pass1"]["pages"], 1);
}

/// CRV-04: a first-page fault of a detached pass must be reported by `scan wait`.
#[test]
fn wait_reports_a_jam_at_page_1_of_a_detached_pass_with_exit_12() {
    let env = Env::new(vec![JobScript::numbered(&fronts(4)).with_jam_at(1)]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();
    let (code, v) = env.json(&["scan", "wait", "--session", &id]);
    assert_eq!(code, 12, "{v}");
    assert_eq!(v["error"]["code"], "adf_fault");
    // The empty session stays (state and error readable) until it is restarted
    // or expires; it is not a zero-page session of a foreground run.
    assert_eq!(env.sessions().len(), 1);
    assert_eq!(session_value(&env)["pass1"]["pages"], 0);
}

/// CRV-T3: a first page that is not a JPEG is exit 14 and, in the foreground,
/// leaves no empty session; in a detached pass `wait` reports it.
#[test]
fn a_first_page_that_is_not_a_jpeg_is_exit_14() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(3)).with_garbage(0),
        JobScript::numbered(&fronts(3)).with_garbage(0),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    assert_eq!(code, 14, "{v}");
    assert!(env.sessions().is_empty(), "foreground: no empty session");
    assert_eq!(env.mock.delete_count(), 1, "the job was released");

    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();
    let (code, v) = env.json(&["scan", "wait", "--session", &id]);
    assert_eq!(code, 14, "{v}");
    assert_eq!(session_value(&env)["pass1"]["pages"], 0);
}

/// CRV-07: A.5 / P7 say a start or restart on a running pass is exit 52; exit 13 is
/// for a different session holding the scanner.
#[test]
fn start_and_pass2_on_a_running_session_are_exit_52_not_13() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(4)).with_page_delay(Duration::from_millis(500)),
    ]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();
    for args in [
        vec!["scan", "start", "--profile", "invoice", "--session", &id],
        vec![
            "scan",
            "start",
            "--profile",
            "invoice",
            "--session",
            &id,
            "--force",
        ],
        vec!["scan", "pass2", "--session", &id],
    ] {
        let (code, v) = env.json(&args);
        assert_eq!(code, 52, "{args:?}: {v}");
        assert_eq!(v["error"]["code"], "session_busy");
    }
    // A new session on the same scanner is exit 13 and creates nothing.
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 13);
    assert_eq!(env.sessions().len(), 1);
    assert_eq!(env.code(&["scan", "cancel"]), 0);
}

#[test]
fn cancel_works_on_a_detached_pass() {
    let env = Env::new(vec![
        JobScript::numbered(&fronts(5)).with_page_delay(Duration::from_millis(500)),
    ]);
    assert_eq!(
        env.code(&["scan", "start", "--profile", "invoice", "--detach"]),
        0
    );
    let (code, v) = env.json(&["scan", "cancel"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["cancelled"], true);
    assert_eq!(env.code(&["scan", "wait"]), 15);
}

// ---- purge and export ------------------------------------------------------------

#[test]
fn purge_removes_sessions_and_export_refuses_incomplete_ones() {
    let env = Env::new(vec![
        JobScript::numbered(&[1, 3]),
        JobScript::numbered(&[5]),
    ]);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    assert_eq!(env.code(&["scan", "start", "--profile", "invoice"]), 0);
    let ids: Vec<String> = env
        .sessions()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        env.code(&["session", "purge"]),
        2,
        "needs --session, --all or --expired"
    );
    let (code, v) = env.json(&["session", "purge", "--session", &ids[0]]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["purged"], serde_json::json!([ids[0]]));
    // The remaining one is now the default; export needs pass 2 first.
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        53
    );
    let (code, v) = env.json(&["session", "purge", "--all"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["purged"], serde_json::json!([ids[1]]));
    assert!(env.sessions().is_empty());
    let (code, v) = env.json(&["session", "purge", "--expired"]);
    assert_eq!(code, 0);
    assert_eq!(v["purged"], serde_json::json!([]));
}

/// CRV-09: the exported document is confidential: mode 0600, no silent overwrite.
#[test]
fn the_exported_pdf_is_written_atomically_and_private() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new(vec![JobScript::numbered(&[1, 3])]);
    assert_eq!(env.code(&["scan", "start", "--profile", "simplex"]), 0);
    assert_eq!(
        env.code(&["export", "-o", env.out_pdf().to_str().unwrap()]),
        0
    );
    let mode = std::fs::metadata(env.out_pdf())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "exports are private by default: {mode:o}");
    let leftovers: Vec<_> = std::fs::read_dir(env.dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn export_refuses_to_overwrite_without_force() {
    let env = Env::new(vec![JobScript::numbered(&[1, 3])]);
    assert_eq!(env.code(&["scan", "start", "--profile", "simplex"]), 0);
    let out = env.out_pdf();
    std::fs::write(&out, b"precious").unwrap();
    let (code, v) = env.json(&["export", "-o", out.to_str().unwrap()]);
    assert_eq!(code, 2, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("--force"),
        "{v}"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"precious", "untouched");
    // --force replaces it (atomically, with mode 0600).
    let (code, v) = env.json(&["export", "-o", out.to_str().unwrap(), "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(pdf_tags(&out), vec![1, 3]);
}

// ---- store root hygiene (CRV-10) -------------------------------------------------

#[test]
fn an_existing_store_root_is_not_chmodded_and_a_loose_one_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new(vec![JobScript::numbered(&[1])]);
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    std::fs::create_dir(env.home()).unwrap();
    std::fs::set_permissions(env.home(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(env.code(&["session", "list"]), 0);
    assert_eq!(
        mode(&env.home()),
        0o755,
        "a user-chosen directory keeps its mode"
    );
    assert_eq!(mode(&env.home().join("sessions")), 0o700);

    std::fs::set_permissions(env.home(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let (code, v) = env.json(&["session", "list"]);
    assert_eq!(code, 60, "{v}");
    assert_eq!(mode(&env.home()), 0o777, "refused, not modified");

    std::fs::set_permissions(env.home(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = env.dir.path().join("link");
    std::os::unix::fs::symlink(env.home(), &link).unwrap();
    let out = env
        .command()
        .env("WENDEBLATT_HOME", &link)
        .args(["--json", "session", "list"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(60),
        "a symlinked store root is refused"
    );
}
