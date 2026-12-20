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
//!   Rotation takes an exclusive advisory lock on `wendeblatt.log.lock` and re-checks the
//!   size under it, so concurrent processes rotate once. The log is opened with
//!   `O_NOFOLLOW` (a symlink at the path is refused).
//! * Logging never fails a command: every I/O problem is swallowed.
//! * Content: session IDs, counts and exit codes. Never tokens, authorization headers,
//!   document titles or content, URLs or file names of documents; callers of `tracing`
//!   macros keep to that, and the canary test (AC-5) checks the files.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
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

    fn lock_path(&self) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.lock"))
    }

    /// Opens a private file for appending without ever following a symlink at `path`.
    fn open_private(path: &Path) -> io::Result<fs::File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(OFlag::O_NOFOLLOW.bits())
            .open(path)
    }

    /// Rotates under an exclusive advisory lock so that two processes (the CLI and a
    /// detached worker) never shift the files twice for the same overflow: the size is
    /// checked again once the lock is held.
    fn rotate_locked(&self, incoming: u64) -> io::Result<()> {
        let lock = Self::open_private(&self.lock_path())?;
        lock.lock()?;
        let path = self.path();
        if fs::metadata(&path).is_ok_and(|m| m.len() + incoming > self.max_bytes) {
            let _ = fs::remove_file(self.rotated(self.keep));
            for n in (1..self.keep).rev() {
                let _ = fs::rename(self.rotated(n), self.rotated(n + 1));
            }
            let _ = fs::rename(&path, self.rotated(1));
        }
        // The lock is released when `lock` is dropped.
        Ok(())
    }

    /// Appends one event, rotating first if it would not fit. The log path is opened
    /// with `O_NOFOLLOW`: a symlink planted there is refused, not followed.
    pub(crate) fn append(&self, bytes: &[u8]) -> io::Result<()> {
        if !self.dir.exists() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
        }
        let path = self.path();
        let mut file = Self::open_private(&path)?;
        let incoming = bytes.len() as u64;
        if file.metadata()?.len() + incoming > self.max_bytes {
            drop(file);
            self.rotate_locked(incoming)?;
            file = Self::open_private(&path)?;
        }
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
                "wendeblatt.log.3",
                "wendeblatt.log.lock"
            ]
        );
        for n in names.iter().filter(|n| *n != "wendeblatt.log.lock") {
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
    fn a_symlink_planted_at_a_rotated_name_or_lock_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::write(&target, "keep\n").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join("wendeblatt.log.lock")).unwrap();
        let log = RotatingLog::with_limits(dir.path().to_path_buf(), 10, 2);
        log.append(b"0123456789\n").unwrap_or(());
        let _ = log.append(b"0123456789\n");
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep\n");
    }

    #[test]
    fn concurrent_writers_rotate_once_per_overflow_and_lose_no_line() {
        // CRW-09: many writers with a tiny limit and room for every file; each line must
        // survive exactly once and no file may grow far beyond the limit.
        let dir = tempfile::tempdir().unwrap();
        let log = RotatingLog::with_limits(dir.path().to_path_buf(), 200, 1000);
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for i in 0..40 {
                        log.append(format!("t{t} line {i:03}\n").as_bytes())
                            .unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let mut lines = Vec::new();
        for e in fs::read_dir(dir.path()).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "lock") {
                continue;
            }
            // The limit is soft: writers that checked the size at the same moment may each
            // append one more line (at most 8 lines of 15 bytes).
            assert!(fs::metadata(&p).unwrap().len() <= 200 + 8 * 15, "{p:?}");
            lines.extend(fs::read_to_string(&p).unwrap().lines().map(str::to_string));
        }
        lines.sort();
        let before = lines.len();
        lines.dedup();
        assert_eq!(before, 8 * 40, "lines lost");
        assert_eq!(lines.len(), 8 * 40, "lines duplicated");
    }

    #[test]
    fn the_writer_never_reports_an_error() {
        let mut w = RotatingLog::new(PathBuf::from("/proc/definitely/not/writable")).make_writer();
        assert_eq!(w.write(b"abc").unwrap(), 3);
    }
}
