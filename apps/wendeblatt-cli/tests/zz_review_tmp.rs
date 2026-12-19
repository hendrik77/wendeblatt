#![allow(missing_docs)]
mod common;
use common::{Env, fronts};
use wendeblatt_scanner::mock::JobScript;

#[test]
fn detached_first_page_fault_loses_session() {
    let env = Env::new(vec![JobScript::numbered(&fronts(4)).with_jam_at(1)]);
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice", "--detach"]);
    assert_eq!(code, 0, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let (code, v) = env.json(&["scan", "wait", "--session", &id]);
    eprintln!("WAIT after first-page jam: code={code} {v}");
}

#[test]
fn page_limit_boundary_and_no_delete() {
    let env = Env::with_config(vec![JobScript::numbered(&fronts(2))], "[limits]\nmax_pages_per_pass = 2\n");
    // exactly 2 pages with limit 2
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    eprintln!("exact-limit pass: code={code} {v}; deletes={}", env.mock.delete_count());
    let env = Env::with_config(vec![JobScript::numbered(&fronts(5))], "[limits]\nmax_pages_per_pass = 2\n");
    let (code, v) = env.json(&["scan", "start", "--profile", "invoice"]);
    eprintln!("over-limit pass: code={code} {v}; deletes={}", env.mock.delete_count());
}

#[test]
fn bomb_page_peak_memory() {
    let bytes = std::fs::read("/tmp/claude-0/s/561107221294/scratchpad/bomb.jpg").unwrap();
    let t = std::time::Instant::now();
    let r = wendeblatt_core::blank::analyze_jpeg(&bytes, 0.005, &wendeblatt_core::Limits::default());
    eprintln!("BOMB analyze: {:?} in {:?}", r.map(|x| x.blank), t.elapsed());
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    for l in s.lines().filter(|l| l.starts_with("VmHWM")) { eprintln!("BOMB {l}"); }
}

#[test]
fn sigterm_latency_while_page_pending() {
    use std::process::Stdio;
    let env = Env::new(vec![JobScript::numbered(&fronts(3)).with_page_delay(std::time::Duration::from_secs(20))]);
    let mut child = env.std_command().args(["scan","start","--profile","invoice"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let t = std::time::Instant::now();
    std::process::Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    let st = child.wait().unwrap();
    eprintln!("LATENCY exit={:?} after {:?}; deletes={}", st.code(), t.elapsed(), env.mock.delete_count());
}

#[test]
fn escape_in_untrusted_xml_name_reaches_stderr() {
    use wendeblatt_scanner::mock::{MockOptions, MockScanner, Script};
    let env = Env::new(vec![JobScript::numbered(&[1])]);
    let rogue = MockScanner::start(Script::new(vec![JobScript::numbered(&[1])]).with_options(MockOptions {
        capabilities_body: Some("<A\u{1b}]0;PWNED\u{7}x/>".into()),
        ..MockOptions::default()
    }));
    let out = env.command().args(["scan","start","--profile","invoice","--scanner",&rogue.url()]).output().unwrap();
    eprintln!("ESC stderr bytes: {:?}", String::from_utf8_lossy(&out.stderr));
}
