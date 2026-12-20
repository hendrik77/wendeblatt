//! Logging (spec 10.5, ADR 0011): events go to a rotated log file in the log directory
//! and, with `-v`, also to stderr.
//!
//! * The file always records `info` and above (`-vv` debug, `-vvv` trace); stderr
//!   stays silent unless `-v` is given.
//! * The directory is `~/Library/Logs/Wendeblatt` on macOS, `$XDG_STATE_HOME/wendeblatt/logs`
//!   on Linux and `<WENDEBLATT_HOME>/logs` when that override is set. A directory this
//!   tool creates is `0700`, the files are `0600`. An existing directory keeps its mode.
//! * Rotation is by size: `wendeblatt.log` is renamed to `wendeblatt.log.1` once it would
//!   exceed 1 MiB, older files shift up, and at most [`KEEP`] rotated files remain
//!   (about 5 MiB in total). Several processes (the CLI and a detached worker) append to
//!   the same file; every event is one `O_APPEND` write, so lines do not interleave.
//! * Logging never fails a command: every I/O problem is swallowed.
//! * Content: session IDs, counts and exit codes. Never tokens, authorization headers,
//!   document titles or content, URLs or file names of documents; callers of `tracing`
//!   macros keep to that, and the canary test (AC-5) checks the files.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use tracing::Level;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry};

/// File name of the current log.
pub(crate) const FILE_NAME: &str = "wendeblatt.log";
/// Size at which the log is rotated.
pub(crate) const MAX_BYTES: u64 = 1024 * 1024;
/// Rotated files kept next to the current one.
pub(crate) const KEEP: usize = 4;

/// A rotating, private log file. Cheap to clone; opens the file for every write.
#[derive(Debug, Clone)]
pub(crate) struct RotatingLog {
    dir: PathBuf,
    max_bytes: u64,
    keep: usize,
}

impl RotatingLog {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self::with_limits(dir, MAX_BYTES, KEEP)
    }

    pub(crate) fn with_limits(dir: PathBuf, max_bytes: u64, keep: usize) -> Self {
        Self {
            dir,
            max_bytes,
            keep,
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    fn rotated(&self, n: usize) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.{n}"))
    }

    fn rotate(&self) {
        let _ = fs::remove_file(self.rotated(self.keep));
        for n in (1..self.keep).rev() {
            let _ = fs::rename(self.rotated(n), self.rotated(n + 1));
        }
        let _ = fs::rename(self.path(), self.rotated(1));
    }

    /// Appends one event, rotating first if it would not fit.
    pub(crate) fn append(&self, bytes: &[u8]) -> io::Result<()> {
        if !self.dir.exists() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
        }
        let path = self.path();
        // Never write through a symlink planted at the log path.
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::other("the log file is a symlink"));
        }
        if fs::metadata(&path).is_ok_and(|m| m.len() + bytes.len() as u64 > self.max_bytes) {
            self.rotate();
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(bytes)
    }
}

/// The writer handed to `tracing`: errors never surface.
pub(crate) struct LogWriter(RotatingLog);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = self.0.append(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for RotatingLog {
    type Writer = LogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogWriter(self.clone())
    }
}

fn level_of(verbose: u8) -> Level {
    match verbose {
        0 | 1 => Level::INFO,
        2 => Level::DEBUG,
        _ => Level::TRACE,
    }
}

/// Installs the subscriber. `log_dir` is `None` if the paths cannot be resolved (no
/// `HOME`); then only stderr logging (with `-v`) is active.
pub(crate) fn init(verbose: u8, log_dir: Option<&Path>) {
    let level = level_of(verbose);
    let stderr_layer = (verbose > 0).then(|| {
        tracing_subscriber::fmt::layer()
            .with_writer(io::stderr)
            .with_target(false)
            .with_filter(LevelFilter::from_level(level))
    });
    let file_layer = log_dir.map(|dir| {
        tracing_subscriber::fmt::layer()
            .with_writer(RotatingLog::new(dir.to_path_buf()))
            .with_ansi(false)
            .with_target(false)
            .with_filter(LevelFilter::from_level(level))
    });
    // Best effort: a second initialisation (tests) is ignored.
    let _ = Registry::default()
        .with(stderr_layer)
        .with(file_layer)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn files_are_private_and_the_directory_is_created_private() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("a/b/logs");
        let log = RotatingLog::new(logs.clone());
        log.append(b"first\n").unwrap();
        assert_eq!(mode(&logs), 0o700);
        assert_eq!(mode(&logs.join(FILE_NAME)), 0o600);
        log.append(b"second\n").unwrap();
        assert_eq!(
            fs::read_to_string(logs.join(FILE_NAME)).unwrap(),
            "first\nsecond\n"
        );
    }

    #[test]
    fn an_existing_directory_keeps_its_mode() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750)).unwrap();
        RotatingLog::new(dir.path().to_path_buf())
            .append(b"x\n")
            .unwrap();
        assert_eq!(mode(dir.path()), 0o750);
    }

    #[test]
    fn rotation_is_by_size_and_keeps_a_fixed_number_of_files() {
        let dir = tempfile::tempdir().unwrap();
        let log = RotatingLog::with_limits(dir.path().to_path_buf(), 100, 3);
        for i in 0..40 {
            log.append(format!("line {i:03} {}\n", "x".repeat(20)).as_bytes())
                .unwrap();
        }
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                FILE_NAME,
                "wendeblatt.log.1",
                "wendeblatt.log.2",
                "wendeblatt.log.3"
            ]
        );
        for n in &names {
            let p = dir.path().join(n);
            assert!(fs::metadata(&p).unwrap().len() <= 100, "{n}");
            assert_eq!(mode(&p), 0o600, "{n}");
        }
        // The newest line is in the current file, older ones in the rotated files.
        assert!(
            fs::read_to_string(dir.path().join(FILE_NAME))
                .unwrap()
                .contains("line 039")
        );
        assert!(
            fs::read_to_string(dir.path().join("wendeblatt.log.1"))
                .unwrap()
                .contains("line 03")
        );
    }

    #[test]
    fn a_symlink_at_the_log_path_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::write(&target, "keep\n").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(FILE_NAME)).unwrap();
        assert!(
            RotatingLog::new(dir.path().to_path_buf())
                .append(b"x\n")
                .is_err()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep\n");
    }

    #[test]
    fn the_writer_never_reports_an_error() {
        let mut w = RotatingLog::new(PathBuf::from("/proc/definitely/not/writable")).make_writer();
        assert_eq!(w.write(b"abc").unwrap(), 3);
    }
}
