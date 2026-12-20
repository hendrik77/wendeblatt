//! The file-system layer of the session store (Appendix A.2, A.4).

use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use super::fsutil::{
    create_private_dir, exclude_from_backup, is_tmp_name, open_private_file, sync_dir, write_atomic,
};
use super::{
    Manifest, Options, PageRecord, PassNo, PassState, Resolution, SessionId, SessionState,
    TrailingDecision,
};
use crate::blank;
use crate::error::{Error, ExitCode, Result};
use crate::jpeg;
use crate::limits::Limits;

/// Name of the environment variable that overrides the store root.
pub const WENDEBLATT_HOME_ENV: &str = "WENDEBLATT_HOME";

const APP_ID: &str = "io.github.hendrik77.wendeblatt";
/// Name of the cancel request file inside a session directory (`scan cancel`).
const CANCEL_FILE: &str = "cancel";
/// Prefix of the name a session directory has while it is being created.
const STAGING_PREFIX: &str = ".new-";
/// An orphan directory (no manifest) must be this old before housekeeping removes it.
const ORPHAN_GRACE: time::Duration = time::Duration::hours(1);

/// Which sessions a default-session lookup considers (spec 6.3, Appendix A.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// `open` or `merged`: for `pass2`, `status`, `wait`, `cancel`, `resolve`,
    /// `export`, `send`.
    Active,
    /// `uploaded`: for `session check`.
    Uploaded,
}

/// What [`SessionStore::housekeeping`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HousekeepingReport {
    /// Sessions removed because they were inactive for longer than the TTL.
    pub expired: Vec<SessionId>,
    /// Sessions whose `running` pass was marked `interrupted` (stale lock).
    pub recovered: Vec<SessionId>,
    /// Temporary or unlisted page files removed.
    pub files_removed: usize,
    /// Orphan directories (crash during creation) removed.
    pub orphans_removed: usize,
    /// Sessions skipped because a worker holds the lock.
    pub busy: Vec<SessionId>,
    /// Sessions whose manifest could not be read (kept unless older than the TTL).
    pub unreadable: Vec<String>,
}

/// The session store rooted at one directory.
#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
    limits: Limits,
}

/// An advisory lock on a scanner, held for a running pass. Released on drop.
#[derive(Debug)]
pub struct ScannerLock {
    _file: File,
}

fn try_lock(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(Error::storage("locking", e)),
    }
}

fn read_dir_names(dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| Error::storage("listing a directory", e))? {
        let entry = entry.map_err(|e| Error::storage("listing a directory", e))?;
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

impl SessionStore {
    /// The default store root (see the module documentation of `session`).
    ///
    /// # Errors
    /// [`Error::Config`] if `WENDEBLATT_HOME` is not absolute or no home
    /// directory can be determined.
    pub fn default_root() -> Result<PathBuf> {
        Self::resolve_root(
            std::env::var_os(WENDEBLATT_HOME_ENV).map(PathBuf::from),
            std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
            cfg!(target_os = "macos"),
        )
    }

    /// Pure path resolution behind [`SessionStore::default_root`] (testable).
    pub(crate) fn resolve_root(
        override_dir: Option<PathBuf>,
        xdg_cache: Option<PathBuf>,
        home: Option<PathBuf>,
        macos: bool,
    ) -> Result<PathBuf> {
        if let Some(dir) = override_dir.filter(|d| !d.as_os_str().is_empty()) {
            return if dir.is_absolute() {
                Ok(dir)
            } else {
                Err(Error::Config(format!(
                    "{WENDEBLATT_HOME_ENV} must be an absolute path"
                )))
            };
        }
        let home = home.filter(|h| h.is_absolute());
        if macos {
            let home = home.ok_or_else(|| Error::Config("HOME is not set".into()))?;
            return Ok(home.join("Library/Caches").join(APP_ID));
        }
        let cache = xdg_cache
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".cache")))
            .ok_or_else(|| Error::Config("neither XDG_CACHE_HOME nor HOME is set".into()))?;
        Ok(cache.join(APP_ID))
    }

    /// Opens the store at `root`, creating `root`, `sessions/` and `locks/` with
    /// mode `0700`.
    ///
    /// # Errors
    /// [`Error::Storage`] on I/O errors.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let store = SessionStore {
            root: root.into(),
            limits: Limits::default(),
        };
        create_private_dir(&store.root)?;
        create_private_dir(&store.sessions_dir())?;
        create_private_dir(&store.locks_dir())?;
        exclude_from_backup(&store.sessions_dir());
        Ok(store)
    }

    /// Opens the store at [`SessionStore::default_root`].
    ///
    /// # Errors
    /// See [`SessionStore::default_root`] and [`SessionStore::open`].
    pub fn open_default() -> Result<Self> {
        Self::open(Self::default_root()?)
    }

    /// Sets the input limits used for pages added through a guard.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The store root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory holding one directory per session.
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    /// The directory holding scanner lock files.
    pub fn locks_dir(&self) -> PathBuf {
        self.root.join("locks")
    }

    fn session_dir(&self, id: &SessionId) -> PathBuf {
        self.sessions_dir().join(id.as_str())
    }

    /// The scanner lock file for a scanner key (`uuid:...` or `url:...`).
    pub fn scanner_lock_path(&self, scanner_key: &str) -> PathBuf {
        let digest = Sha256::digest(scanner_key.as_bytes());
        let hex = super::fsutil::hex(&digest[..8]);
        self.locks_dir().join(format!("scanner-{hex}.lock"))
    }

    /// Creates a new session (S0) and returns it locked.
    ///
    /// # Errors
    /// [`Error::Storage`] on I/O errors.
    pub fn create_session(&self, options: Options, now: OffsetDateTime) -> Result<SessionGuard> {
        let id = SessionId::generate()?;
        // Build the session under a name that no other command looks at (it is not
        // a session ID), take the lock, write the manifest, and only then move it
        // into place. Housekeeping of a concurrent command can therefore never lock
        // a half-created session (CRV-11).
        let staging = self.sessions_dir().join(format!("{STAGING_PREFIX}{id}"));
        let dir = self.session_dir(&id);
        let result = (|| -> Result<SessionGuard> {
            create_private_dir(&staging)?;
            exclude_from_backup(&staging);
            let lock = open_private_file(&staging.join("lock"))?;
            if !try_lock(&lock)? {
                return Err(Error::SessionBusy);
            }
            let mut guard = SessionGuard {
                dir: staging.clone(),
                manifest: Manifest::new(id, options, now),
                lock,
                limits: self.limits,
                staged: None,
            };
            guard.write_pid()?;
            guard.persist()?;
            fs::rename(&staging, &dir)
                .map_err(|e| Error::storage("moving a new session into place", e))?;
            guard.dir.clone_from(&dir);
            sync_dir(&self.sessions_dir())?;
            Ok(guard)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    /// Reads a manifest without locking (readers get a consistent snapshot thanks
    /// to the atomic replacement).
    ///
    /// # Errors
    /// [`Error::SessionNotFound`] if there is no such session, [`Error::Corrupt`]
    /// for an unreadable or unsupported manifest.
    pub fn load(&self, id: &SessionId) -> Result<Manifest> {
        read_manifest(&self.session_dir(id), id)
    }

    /// Like [`SessionStore::load`], but if the manifest says a pass is running
    /// while no worker holds the lock (killed worker), the pass is marked
    /// `interrupted` first (P5, stale detection, AC-22).
    ///
    /// # Errors
    /// As [`SessionStore::load`] plus storage errors from the recovery.
    pub fn load_checked(&self, id: &SessionId, now: OffsetDateTime) -> Result<Manifest> {
        let manifest = self.load(id)?;
        if !manifest.has_running_pass() {
            return Ok(manifest);
        }
        match self.open_locked(id, now) {
            Ok(guard) => Ok(guard.manifest.clone()),
            Err(Error::SessionBusy) => Ok(manifest),
            Err(e) => Err(e),
        }
    }

    /// Lists all readable sessions, sorted by ID (creation time). Unreadable
    /// sessions are skipped; [`SessionStore::housekeeping`] reports them.
    ///
    /// # Errors
    /// [`Error::Storage`] if the sessions directory cannot be listed.
    pub fn list(&self) -> Result<Vec<Manifest>> {
        let mut out = Vec::new();
        for name in read_dir_names(&self.sessions_dir())? {
            let Ok(id) = SessionId::parse(&name) else {
                continue;
            };
            if let Ok(m) = self.load(&id) {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// Resolves the session a command works on (spec 6.3).
    ///
    /// With `requested` the session must exist (exit 50). Without it, exactly one
    /// session must match `selection`: none gives exit 50, several give exit 51
    /// with the candidates.
    ///
    /// # Errors
    /// [`Error::SessionNotFound`], [`Error::SessionAmbiguous`] or storage errors.
    pub fn select(&self, selection: Selection, requested: Option<&SessionId>) -> Result<SessionId> {
        if let Some(id) = requested {
            self.load(id)?;
            return Ok(id.clone());
        }
        let candidates: Vec<SessionId> = self
            .list()?
            .into_iter()
            .filter(|m| match selection {
                Selection::Active => m.is_active(),
                Selection::Uploaded => m.state == SessionState::Uploaded,
            })
            .map(|m| m.id)
            .collect();
        match candidates.len() {
            0 => Err(Error::SessionNotFound("no matching session".to_string())),
            1 => Ok(candidates
                .into_iter()
                .next()
                .unwrap_or_else(|| unreachable!())),
            _ => Err(Error::SessionAmbiguous {
                candidates: candidates.iter().map(ToString::to_string).collect(),
            }),
        }
    }

    /// Locks a session exclusively and non-blocking, recovering a stale `running`
    /// pass (the holder died) before returning.
    ///
    /// # Errors
    /// [`Error::SessionBusy`] (exit 52) if another process holds the lock;
    /// [`Error::SessionNotFound`] if the session does not exist.
    pub fn open_locked(&self, id: &SessionId, now: OffsetDateTime) -> Result<SessionGuard> {
        let dir = self.session_dir(id);
        if !dir.is_dir() {
            return Err(Error::SessionNotFound(id.to_string()));
        }
        let lock = open_private_file(&dir.join("lock"))?;
        if !try_lock(&lock)? {
            return Err(Error::SessionBusy);
        }
        let manifest = read_manifest(&dir, id)?;
        let mut guard = SessionGuard {
            dir,
            manifest,
            lock,
            limits: self.limits,
            staged: None,
        };
        guard.write_pid()?;
        if guard.recover_stale(now)? {
            guard.remove_stray_files();
        }
        Ok(guard)
    }

    /// Asks the worker of a running pass to stop by creating the session's cancel
    /// request file (`0600`). The worker polls it, cancels the scanner job and
    /// marks the pass `interrupted`. No signal is sent and no PID is trusted
    /// (CRV-03). Safe to call at any time; a request nobody reads is removed by
    /// the next worker or by stale-lock recovery.
    ///
    /// # Errors
    /// [`Error::SessionNotFound`] if there is no such session; storage errors.
    pub fn request_cancel(&self, id: &SessionId) -> Result<()> {
        let dir = self.session_dir(id);
        if !dir.is_dir() {
            return Err(Error::SessionNotFound(id.to_string()));
        }
        open_private_file(&dir.join(CANCEL_FILE)).map(|_| ())
    }

    /// Takes the scanner lock for a running pass (Appendix A.4).
    ///
    /// # Errors
    /// [`Error::ScannerBusy`] (exit 13) if another pass holds it.
    pub fn lock_scanner(&self, scanner_key: &str) -> Result<ScannerLock> {
        let file = open_private_file(&self.scanner_lock_path(scanner_key))?;
        if try_lock(&file)? {
            Ok(ScannerLock { _file: file })
        } else {
            Err(Error::ScannerBusy)
        }
    }

    /// Discards a session and its pages (`session purge`, S7).
    ///
    /// # Errors
    /// [`Error::SessionBusy`] if a worker holds the lock.
    pub fn purge(&self, id: &SessionId, now: OffsetDateTime) -> Result<()> {
        self.open_locked(id, now)?.purge()
    }

    /// Startup check run by every command and by the GUI (spec 6.4): TTL purge,
    /// stale-lock recovery, removal of orphaned temporary files, unlisted page
    /// files and orphan directories. Sessions with a live worker are skipped.
    ///
    /// # Errors
    /// [`Error::Storage`] if the sessions directory cannot be listed. Errors on a
    /// single session are recorded in the report instead of aborting.
    pub fn housekeeping(&self, now: OffsetDateTime, ttl_hours: u32) -> Result<HousekeepingReport> {
        let mut report = HousekeepingReport::default();
        for name in read_dir_names(&self.sessions_dir())? {
            let dir = self.sessions_dir().join(&name);
            if !dir.is_dir() {
                continue;
            }
            let Ok(id) = SessionId::parse(&name) else {
                // A session directory that never got its final name (crash while
                // creating it) is removed after the grace period.
                if name.starts_with(STAGING_PREFIX)
                    && fs::metadata(&dir)
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| now - OffsetDateTime::from(t) > ORPHAN_GRACE)
                    && fs::remove_dir_all(&dir).is_ok()
                {
                    report.orphans_removed += 1;
                }
                continue;
            };
            let Ok(lock) = open_private_file(&dir.join("lock")) else {
                continue;
            };
            if !matches!(try_lock(&lock), Ok(true)) {
                report.busy.push(id);
                continue;
            }
            let manifest_path = dir.join("manifest.json");
            let Ok(manifest) = read_manifest(&dir, &id) else {
                let age_ref = fs::metadata(&manifest_path)
                    .or_else(|_| fs::metadata(&dir))
                    .and_then(|m| m.modified())
                    .ok()
                    .map(OffsetDateTime::from);
                let old = |grace: time::Duration| age_ref.is_some_and(|t| now - t > grace);
                if manifest_path.exists() {
                    if old(time::Duration::hours(i64::from(ttl_hours))) {
                        let _ = fs::remove_dir_all(&dir);
                        report.expired.push(id);
                    } else {
                        report.unreadable.push(name);
                    }
                } else if old(ORPHAN_GRACE) {
                    let _ = fs::remove_dir_all(&dir);
                    report.orphans_removed += 1;
                }
                continue;
            };
            let mut guard = SessionGuard {
                dir: dir.clone(),
                manifest,
                lock,
                limits: self.limits,
                staged: None,
            };
            if guard.manifest.is_expired(now, ttl_hours) {
                if guard.purge().is_ok() {
                    report.expired.push(id);
                }
                continue;
            }
            if guard.manifest.has_running_pass() && guard.recover_stale(now).is_ok() {
                report.recovered.push(id.clone());
            }
            report.files_removed += guard.remove_stray_files();
        }
        Ok(report)
    }
}

fn read_manifest(dir: &Path, id: &SessionId) -> Result<Manifest> {
    let path = dir.join("manifest.json");
    let rel = PathBuf::from(id.as_str()).join("manifest.json");
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::SessionNotFound(id.to_string()));
        }
        Err(e) => return Err(Error::storage("reading a manifest", e)),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| Error::Corrupt {
        path: rel.clone(),
        message: e.to_string(),
    })?;
    let mut manifest = manifest;
    if !(super::MIN_MANIFEST_VERSION..=super::MANIFEST_VERSION).contains(&manifest.manifest_version)
    {
        return Err(Error::SessionState(format!(
            "unsupported manifest_version {} (this build understands {} to {})",
            manifest.manifest_version,
            super::MIN_MANIFEST_VERSION,
            super::MANIFEST_VERSION
        )));
    }
    // An older manifest was filled with the defaults of the newer fields while it was
    // parsed; from here on it is a current one and is written as such.
    manifest.manifest_version = super::MANIFEST_VERSION;
    if manifest.id != *id {
        return Err(Error::Corrupt {
            path: rel,
            message: "manifest ID does not match the directory".into(),
        });
    }
    manifest
        .check_invariants()
        .map_err(|message| Error::Corrupt { path: rel, message })?;
    Ok(manifest)
}

/// An exclusively locked session. All mutations go through it and are persisted
/// atomically; a failed operation leaves both the manifest on disk and the
/// in-memory copy unchanged. The lock is released on drop.
#[derive(Debug)]
pub struct SessionGuard {
    dir: PathBuf,
    manifest: Manifest,
    lock: File,
    limits: Limits,
    /// The state before a restart that discarded pages, kept until the first new
    /// page is committed (CRV-01); see [`SessionGuard::begin_pass`].
    staged: Option<Staged>,
}

/// What `begin_pass` set aside: the manifest before the start and, if pages were
/// discarded, the old page directory (`passN.old/`).
#[derive(Debug)]
struct Staged {
    pass: PassNo,
    manifest: Manifest,
    pages_set_aside: bool,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        // Best effort: clear the PID so a stale number is not left behind.
        let _ = self.lock.set_len(0);
    }
}

impl SessionGuard {
    /// The current manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The session directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Absolute path of a page file inside the session.
    pub fn page_path(&self, pass: PassNo, file: &str) -> PathBuf {
        self.dir.join(pass.dir_name()).join(file)
    }

    /// Path of the cancel request file of this session (see
    /// [`SessionStore::request_cancel`]); a worker watches it.
    pub fn cancel_request_path(&self) -> PathBuf {
        self.dir.join(CANCEL_FILE)
    }

    /// Removes a leftover cancel request. A worker calls this right after it took
    /// the lock and before it marks its pass `running`, so only a request made
    /// while the pass runs can cancel it.
    pub fn clear_cancel_request(&self) {
        let _ = fs::remove_file(self.cancel_request_path());
    }

    fn write_pid(&mut self) -> Result<()> {
        self.lock
            .set_len(0)
            .map_err(|e| Error::storage("writing the lock file", e))?;
        // The handle is opened without append; position 0 after set_len is not
        // guaranteed on a reused handle, so seek explicitly.
        std::io::Seek::seek(&mut self.lock, std::io::SeekFrom::Start(0))
            .map_err(|e| Error::storage("writing the lock file", e))?;
        writeln!(self.lock, "{}", std::process::id())
            .and_then(|()| self.lock.sync_data())
            .map_err(|e| Error::storage("writing the lock file", e))
    }

    fn persist(&self) -> Result<()> {
        let json = serde_json::to_vec_pretty(&self.manifest).map_err(|e| Error::Corrupt {
            path: "manifest.json".into(),
            message: e.to_string(),
        })?;
        write_atomic(&self.dir.join("manifest.json"), &json)
    }

    /// Applies `change` to a copy of the manifest and persists it; on any error
    /// nothing changes.
    ///
    /// # Errors
    /// Whatever `change` returns, or a storage error.
    pub fn update<R>(&mut self, change: impl FnOnce(&mut Manifest) -> Result<R>) -> Result<R> {
        let mut next = self.manifest.clone();
        let result = change(&mut next)?;
        let previous = std::mem::replace(&mut self.manifest, next);
        if let Err(e) = self.persist() {
            self.manifest = previous;
            return Err(e);
        }
        Ok(result)
    }

    /// Marks a `running` pass as `interrupted` when the lock was free (the worker
    /// died). Returns whether anything changed. Stray files are removed separately.
    ///
    /// # Errors
    /// Storage errors.
    pub fn recover_stale(&mut self, now: OffsetDateTime) -> Result<bool> {
        let mut changed = false;
        for pass in [PassNo::One, PassNo::Two] {
            if self
                .manifest
                .pass(pass)
                .is_some_and(|p| p.state == PassState::Running)
            {
                self.update(|m| m.interrupt_pass(pass, now))?;
                self.clear_cancel_request();
                changed = true;
            }
        }
        Ok(changed)
    }

    fn old_dir(&self, pass: PassNo) -> PathBuf {
        self.dir.join(format!("{}.old", pass.dir_name()))
    }

    /// Starts or restarts a pass (P1 to P3).
    ///
    /// The previous manifest is remembered, and when the restart discards pages
    /// they are **set aside** (`passN.old/`) instead of being deleted. They are
    /// deleted when the first new page is committed ([`SessionGuard::add_page`]);
    /// if the pass fails before that, [`SessionGuard::restore_staged`] brings the
    /// session back exactly as it was (CRV-01).
    ///
    /// # Errors
    /// See `Manifest::begin_pass`.
    pub fn begin_pass(&mut self, pass: PassNo, force: bool, now: OffsetDateTime) -> Result<()> {
        let before = self.manifest.clone();
        let discard = self.update(|m| m.begin_pass(pass, force, now))?;
        let pass_dir = self.dir.join(pass.dir_name());
        let old_dir = self.old_dir(pass);
        let pages_set_aside = discard && pass_dir.exists();
        if pages_set_aside {
            if old_dir.exists() {
                fs::remove_dir_all(&old_dir)
                    .map_err(|e| Error::storage("discarding old pages", e))?;
            }
            fs::rename(&pass_dir, &old_dir)
                .map_err(|e| Error::storage("setting old pages aside", e))?;
        }
        self.staged = Some(Staged {
            pass,
            manifest: before,
            pages_set_aside,
        });
        create_private_dir(&pass_dir)?;
        sync_dir(&self.dir)
    }

    /// Whether a started pass can still be rolled back (no page committed yet).
    pub fn has_staged_restore(&self) -> bool {
        self.staged.is_some()
    }

    /// Ends a failed or cancelled pass and records `code` in `last_error`, in **one**
    /// manifest write (a concurrent `scan wait` must never see the new state
    /// without the error).
    ///
    /// * Before the first page was stored the session is restored exactly as it
    ///   was before [`SessionGuard::begin_pass`]: the new (empty) pass directory is
    ///   removed, set-aside pages come back, the old manifest returns (P6).
    /// * Otherwise the pass becomes `interrupted` and keeps its pages (P5).
    ///
    /// # Errors
    /// Storage errors; the manifest is then left as it is.
    pub fn fail_pass(&mut self, pass: PassNo, code: ExitCode, now: OffsetDateTime) -> Result<()> {
        let stored = self
            .manifest
            .pass(pass)
            .is_some_and(|p| !p.pages.is_empty());
        let Some(staged) = self.staged.take().filter(|s| s.pass == pass && !stored) else {
            return self.update(|m| {
                let _ = m.interrupt_pass(pass, now);
                m.record_error(code, now);
                Ok(())
            });
        };
        let result = (|| -> Result<()> {
            if staged.pages_set_aside {
                let pass_dir = self.dir.join(pass.dir_name());
                if pass_dir.exists() {
                    fs::remove_dir_all(&pass_dir)
                        .map_err(|e| Error::storage("restoring old pages", e))?;
                }
                fs::rename(self.old_dir(pass), &pass_dir)
                    .map_err(|e| Error::storage("restoring old pages", e))?;
            }
            let previous = staged.manifest.clone();
            self.update(|m| {
                *m = previous;
                m.record_error(code, now);
                Ok(())
            })?;
            sync_dir(&self.dir)
        })();
        if result.is_err() {
            self.staged = Some(staged);
        }
        result
    }

    /// The first new page is stored: the set-aside pages are deleted for good.
    fn commit_staged(&mut self) {
        if let Some(staged) = self.staged.take()
            && staged.pages_set_aside
        {
            let _ = fs::remove_dir_all(self.old_dir(staged.pass));
        }
    }

    /// Accepts one scanner JPEG into a running pass.
    ///
    /// The JPEG is checked against the limits and the supported variants
    /// (`jpeg::parse_header`), analysed for blankness with the session's
    /// threshold, written atomically as `NNNN.jpg`, and recorded in the manifest.
    /// The image is rejected, never repaired, if it is malformed.
    ///
    /// # Errors
    /// [`Error::Image`] (exit 14) for a rejected image; [`Error::SessionState`]
    /// unless the pass is running; storage errors.
    pub fn add_page(
        &mut self,
        pass: PassNo,
        jpeg_bytes: &[u8],
        now: OffsetDateTime,
    ) -> Result<PageRecord> {
        let running = self
            .manifest
            .pass(pass)
            .is_some_and(|p| p.state == PassState::Running);
        if !running {
            return Err(Error::SessionState(
                "pages can only be added to a running pass".into(),
            ));
        }
        if jpeg_bytes.len() as u64 > self.limits.max_page_bytes {
            return Err(Error::Image("page file exceeds the size limit".into()));
        }
        let info = jpeg::parse_header(jpeg_bytes)?;
        if info.pixels() > self.limits.max_pixels {
            return Err(Error::Image("page exceeds the pixel limit".into()));
        }
        let report = blank::analyze_jpeg(
            jpeg_bytes,
            self.manifest.options.blank_threshold,
            &self.limits,
        )?;
        let index = self.manifest.pass(pass).map_or(0, |p| p.pages.len()) + 1;
        let record = PageRecord {
            file: format!("{index:04}.jpg"),
            bytes: jpeg_bytes.len() as u64,
            width_px: info.width,
            height_px: info.height,
            blank: Some(report.blank),
            ink_fraction: Some(f64::from(report.ink_fraction)),
            user_rotation: 0,
            deleted: false,
        };
        // File first, manifest second: a crash leaves an unlisted file, never a
        // listed page without a file.
        write_atomic(&self.page_path(pass, &record.file), jpeg_bytes)?;
        let limits = self.limits;
        let rec = record.clone();
        self.update(|m| m.add_page(pass, rec, &limits, now))?;
        self.commit_staged();
        Ok(record)
    }

    /// Clean end of a pass (P4, S1).
    ///
    /// # Errors
    /// See `Manifest::finish_pass`.
    pub fn finish_pass(&mut self, pass: PassNo, now: OffsetDateTime) -> Result<()> {
        self.update(|m| m.finish_pass(pass, now))
    }

    /// Cancel or fault (P5).
    ///
    /// # Errors
    /// See `Manifest::interrupt_pass`.
    pub fn interrupt_pass(&mut self, pass: PassNo, now: OffsetDateTime) -> Result<()> {
        self.update(|m| m.interrupt_pass(pass, now))
    }

    /// Start failed before the first page (P6).
    ///
    /// # Errors
    /// See `Manifest::abort_pass_before_first_page`.
    pub fn abort_pass_before_first_page(
        &mut self,
        pass: PassNo,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.update(|m| m.abort_pass_before_first_page(pass, now))
    }

    /// `session resolve` (S2).
    ///
    /// # Errors
    /// See `Manifest::resolve`.
    pub fn resolve(&mut self, resolution: &Resolution, now: OffsetDateTime) -> Result<()> {
        self.update(|m| m.resolve(resolution, now))
    }

    /// `session resolve --trailing-blank`.
    ///
    /// # Errors
    /// See `Manifest::set_trailing_blank_decision`.
    pub fn set_trailing_blank_decision(
        &mut self,
        decision: TrailingDecision,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.update(|m| m.set_trailing_blank_decision(decision, now))
    }

    /// Records a failed operation in `last_error`.
    ///
    /// # Errors
    /// Storage errors.
    pub fn record_error(&mut self, code: ExitCode, now: OffsetDateTime) -> Result<()> {
        self.update(|m| {
            m.record_error(code, now);
            Ok(())
        })
    }

    /// Deletes the session directory while holding the lock (S7). Deletion is
    /// `unlink`; confidentiality at rest relies on FileVault (spec 6.4).
    ///
    /// # Errors
    /// [`Error::Storage`] if the directory cannot be removed.
    pub fn purge(self) -> Result<()> {
        fs::remove_dir_all(&self.dir).map_err(|e| Error::storage("purging a session", e))?;
        if let Some(parent) = self.dir.parent() {
            let _ = sync_dir(parent);
        }
        Ok(())
    }

    /// Removes temporary files and page files the manifest does not list (crash
    /// leftovers). Safe because the caller holds the lock. Returns the count.
    fn remove_stray_files(&self) -> usize {
        let mut removed = 0;
        let mut stale_dirs = 0;
        let mut remove = |p: &Path| {
            if fs::remove_file(p).is_ok() {
                removed += 1;
            }
        };
        if let Ok(names) = read_dir_names(&self.dir) {
            for name in names.iter().filter(|n| is_tmp_name(n)) {
                remove(&self.dir.join(name));
            }
        }
        for pass in [PassNo::One, PassNo::Two] {
            // A restart that never wrote a page (crash): the set-aside pages are
            // stale (the manifest was already rewritten).
            if self.staged.is_none() && fs::remove_dir_all(self.old_dir(pass)).is_ok() {
                stale_dirs += 1;
            }
            let listed: Vec<&str> = self
                .manifest
                .pass(pass)
                .map(|p| p.pages.iter().map(|r| r.file.as_str()).collect())
                .unwrap_or_default();
            let dir = self.dir.join(pass.dir_name());
            if let Ok(names) = read_dir_names(&dir) {
                for name in names {
                    if is_tmp_name(&name) || !listed.contains(&name.as_str()) {
                        remove(&dir.join(&name));
                    }
                }
            }
        }
        removed + stale_dirs
    }
}
