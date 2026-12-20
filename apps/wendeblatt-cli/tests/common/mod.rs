//! Shared helpers: a temporary `WENDEBLATT_HOME`, a config file pointing at the
//! mock eSCL scanner, and a reader for the page order of an exported PDF.
#![allow(dead_code, missing_docs, unreachable_pub)]

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;
use wendeblatt_scanner::mock::pages::tag_for_width;
use wendeblatt_scanner::mock::{JobScript, MockScanner, Script};

pub const BIN: &str = env!("CARGO_BIN_EXE_wendeblatt");

/// Fronts of `n` sheets in feeder order: 1, 3, 5, ...
pub fn fronts(n: u32) -> Vec<u32> {
    (0..n).map(|i| 2 * i + 1).collect()
}

/// Backs of the first `n` sheets as a flipped stack delivers them: highest first.
pub fn backs_reversed(n: u32) -> Vec<u32> {
    (0..n).rev().map(|i| 2 * i + 2).collect()
}

pub struct Env {
    pub dir: TempDir,
    pub mock: MockScanner,
}

impl Env {
    pub fn new(jobs: Vec<JobScript>) -> Env {
        Self::with_config(jobs, "")
    }

    /// `extra` is appended to the config (more profiles, for example).
    pub fn with_config(jobs: Vec<JobScript>, extra: &str) -> Env {
        Self::with_script(Script::new(jobs), extra)
    }

    /// Like `with_config` with a prepared mock script (for example `https` locations).
    pub fn with_script(script: Script, extra: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let mock = MockScanner::start(script);
        let env = Env { dir, mock };
        std::fs::write(env.config_path(), env.config_text(extra)).unwrap();
        env
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir.path().join("config.toml")
    }

    pub fn config_text(&self, extra: &str) -> String {
        format!(
            r#"schema_version = 1

[[scanners]]
name = "mock"
url = "{url}"

[[profiles]]
slug = "invoice"
display_name = "Invoice, duplex"
scanner = "mock"
mode = "duplex"
resolution_dpi = 300
color_mode = "greyscale"

[[profiles]]
slug = "simplex"
scanner = "mock"
mode = "simplex"
resolution_dpi = 200
color_mode = "color"

{extra}
"#,
            url = self.mock.url()
        )
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.env("WENDEBLATT_HOME", self.home())
            .env("WENDEBLATT_CONFIG", self.config_path())
            .env_remove("RUST_LOG")
            .timeout(Duration::from_secs(60));
        cmd
    }

    /// A plain `std` command for processes the test manages itself.
    pub fn std_command(&self) -> std::process::Command {
        let mut cmd = std::process::Command::new(BIN);
        cmd.env("WENDEBLATT_HOME", self.home())
            .env("WENDEBLATT_CONFIG", self.config_path());
        cmd
    }

    /// Runs `wendeblatt --json <args>` and returns the exit code and the single
    /// JSON object on stdout.
    pub fn json(&self, args: &[&str]) -> (i32, Value) {
        let output = self
            .command()
            .arg("--json")
            .args(args)
            .output()
            .expect("run wendeblatt");
        (output.status.code().unwrap_or(-1), parse_json(&output))
    }

    /// Runs the command and returns only the exit code.
    pub fn code(&self, args: &[&str]) -> i32 {
        self.command()
            .args(args)
            .output()
            .unwrap()
            .status
            .code()
            .unwrap_or(-1)
    }

    /// The single active session ID.
    pub fn only_session_id(&self) -> String {
        let (code, v) = self.json(&["session", "list"]);
        assert_eq!(code, 0);
        let sessions = v["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1, "{v}");
        sessions[0]["id"].as_str().unwrap().to_string()
    }

    pub fn sessions(&self) -> Vec<Value> {
        let (_, v) = self.json(&["session", "list"]);
        v["sessions"].as_array().unwrap().clone()
    }

    pub fn out_pdf(&self) -> PathBuf {
        self.dir.path().join("out.pdf")
    }
}

/// Stdout must be exactly one JSON object.
pub fn parse_json(output: &Output) -> Value {
    let text = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    assert_eq!(
        text.trim().lines().count(),
        1,
        "stdout must be one JSON line, got: {text:?} (stderr: {})",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: Value = serde_json::from_str(text.trim()).expect("stdout is JSON");
    assert_eq!(v["schema_version"], 1);
    assert!(v["ok"].is_boolean());
    v
}

/// The page tags of a PDF in page order, read from the image width of each page
/// (see `wendeblatt_scanner::mock::pages`).
pub fn pdf_tags(path: &Path) -> Vec<u32> {
    let doc = lopdf::Document::load(path).expect("the exported file is a valid PDF");
    let mut tags = Vec::new();
    for (_no, page_id) in doc.get_pages() {
        let page = doc.get_dictionary(page_id).unwrap();
        let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
        let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
        assert_eq!(xobjects.len(), 1, "one image per page");
        let (_, image_ref) = xobjects.iter().next().unwrap();
        let image = doc
            .get_object(image_ref.as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap();
        let width = image.dict.get(b"Width").unwrap().as_i64().unwrap();
        tags.push(tag_for_width(u32::try_from(width).unwrap()).expect("one of our pages"));
    }
    tags
}
