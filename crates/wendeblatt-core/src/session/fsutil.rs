//! File-system helpers: private permissions, atomic writes, backup exclusion.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Lower-case hexadecimal rendering of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Marker inside temporary file names; housekeeping removes leftovers.
pub(crate) const TMP_MARKER: &str = ".tmp-";

/// Makes sure `dir` exists as a private directory.
///
/// * A directory that does not exist is created (with its parents) and `dir`
///   itself gets exactly mode `0700`, whatever the umask.
/// * A directory that exists is **not modified** (it may be a folder the user
///   chose, such as a shared one): it is accepted if it is a real directory (not
///   a symlink), owned by the current user and not writable by group or others.
///   Anything else is refused with [`Error::Config`] (CRV-10).
pub(crate) fn create_private_dir(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|e| Error::storage("creating a private directory", e))?;
    }
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| Error::storage("restricting directory permissions", e)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => check_existing_dir(dir),
        Err(e) => Err(Error::storage("creating a private directory", e)),
    }
}

fn check_existing_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    let meta = fs::symlink_metadata(dir)
        .map_err(|e| Error::storage("inspecting a private directory", e))?;
    let refuse = |why: &str| {
        Err(Error::Config(format!(
            "{} {why}; choose another location (WENDEBLATT_HOME) or fix it",
            dir.display()
        )))
    };
    if meta.file_type().is_symlink() {
        return refuse("is a symbolic link");
    }
    if !meta.is_dir() {
        return refuse("is not a directory");
    }
    if meta.uid() != nix::unistd::geteuid().as_raw() {
        return refuse("belongs to another user");
    }
    if meta.mode() & 0o022 != 0 {
        return refuse("is writable by group or others");
    }
    Ok(())
}

/// Opens (creating if needed) a file with mode `0600` for read and write.
pub(crate) fn open_private_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|e| Error::storage("opening a private file", e))
}

/// Flushes directory metadata (a rename or create) to disk.
pub(crate) fn sync_dir(dir: &Path) -> Result<()> {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| Error::storage("syncing a directory", e))
}

fn tmp_path(target: &Path) -> Result<PathBuf> {
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Usage("invalid file name".into()))?;
    let mut rnd = [0u8; 6];
    getrandom::fill(&mut rnd).map_err(|e| {
        Error::storage(
            "reading OS randomness",
            std::io::Error::other(e.to_string()),
        )
    })?;
    let suffix = hex(&rnd);
    Ok(target.with_file_name(format!(
        ".{name}{TMP_MARKER}{}-{suffix}",
        std::process::id()
    )))
}

/// Writes `bytes` to `target` atomically: temp file (mode `0600`) in the same
/// directory, `fsync`, `rename`, directory `fsync`. A crash leaves either the old
/// file or the new one, plus possibly a temp file that housekeeping removes.
///
/// If only the final directory `fsync` fails, the new file is already in place, so
/// the write is reported as a success (with a warning): failing here would make
/// callers roll back state that the disk already has (CRV-12).
pub(crate) fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    write_atomic_with(target, bytes, sync_dir)
}

fn write_atomic_with(
    target: &Path,
    bytes: &[u8],
    sync_parent: impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    let tmp = tmp_path(target)?;
    let result = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, target)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(Error::storage("writing a file atomically", e));
    }
    if let Some(parent) = target.parent()
        && let Err(e) = sync_parent(parent)
    {
        tracing::warn!("the file is in place but its directory could not be synced: {e}");
    }
    Ok(())
}

/// Whether a file name is a temporary file written by [`write_atomic`].
pub(crate) fn is_tmp_name(name: &str) -> bool {
    name.starts_with('.') && name.contains(TMP_MARKER)
}

/// The binary property list `"com.apple.backupd"` that Time Machine expects in the
/// `com.apple.metadata:com_apple_backup_excludeItem` extended attribute.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn backup_exclusion_plist() -> Vec<u8> {
    const TEXT: &[u8] = b"com.apple.backupd";
    let mut v = Vec::new();
    v.extend_from_slice(b"bplist00");
    // Object 0: ASCII string; length 17 does not fit the 4-bit field, so the marker
    // is 0x5F followed by an int object (0x10 = 1-byte int) holding the length.
    v.extend_from_slice(&[0x5F, 0x10, u8::try_from(TEXT.len()).unwrap_or(0)]);
    v.extend_from_slice(TEXT);
    let offset_table_start = v.len() as u64;
    v.push(0x08); // offset of object 0
    // Trailer: 5 unused bytes, sort version, offset int size, object ref size,
    // object count, top object, offset table offset.
    v.extend_from_slice(&[0; 5]);
    v.extend_from_slice(&[0, 1, 1]);
    v.extend_from_slice(&1u64.to_be_bytes());
    v.extend_from_slice(&0u64.to_be_bytes());
    v.extend_from_slice(&offset_table_start.to_be_bytes());
    v
}

/// Marks `path` as excluded from Time Machine backups. Best effort and macOS only:
/// the session store lives in `Caches`, which is already excluded by default, so a
/// failure is ignored.
#[cfg(target_os = "macos")]
pub(crate) fn exclude_from_backup(path: &Path) {
    let _ = xattr::set(
        path,
        "com.apple.metadata:com_apple_backup_excludeItem",
        &backup_exclusion_plist(),
    );
}

/// No-op on platforms without the attribute.
#[cfg(not(target_os = "macos"))]
pub(crate) fn exclude_from_backup(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("manifest.json");
        write_atomic(&target, b"one").unwrap();
        write_atomic(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_private_dir_is_0700_whatever_the_umask() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("a/b");
        create_private_dir(&d).unwrap();
        assert_eq!(mode(&d), 0o700);
        // Idempotent.
        create_private_dir(&d).unwrap();
        assert_eq!(mode(&d), 0o700);
    }

    /// CRV-10: an existing directory chosen by the user is not chmod'ed.
    #[test]
    fn an_existing_dir_is_left_alone_not_forced_to_0700() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("shared");
        fs::create_dir(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&d).unwrap();
        assert_eq!(
            mode(&d),
            0o755,
            "the mode of a pre-existing directory stays"
        );
    }

    #[test]
    fn an_existing_dir_writable_by_others_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [0o770, 0o707, 0o777] {
            let d = dir.path().join(format!("w{bad:o}"));
            fs::create_dir(&d).unwrap();
            fs::set_permissions(&d, fs::Permissions::from_mode(bad)).unwrap();
            let err = create_private_dir(&d).unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{err}");
            assert_eq!(mode(&d), bad, "refused, and not modified");
        }
    }

    #[test]
    fn a_symlinked_dir_or_a_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            create_private_dir(&link).unwrap_err(),
            Error::Config(_)
        ));
        let file = dir.path().join("file");
        fs::write(&file, b"x").unwrap();
        assert!(create_private_dir(&file).is_err());
    }

    /// CRV-12: a failing directory sync after a successful rename is not an error.
    #[test]
    fn a_failed_directory_sync_after_the_rename_is_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("manifest.json");
        let failing = |_: &Path| -> Result<()> {
            Err(Error::storage(
                "syncing a directory",
                std::io::Error::other("EIO"),
            ))
        };
        write_atomic_with(&target, b"new", failing).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        // A failure before the rename still is an error and leaves no temp file.
        let missing = dir.path().join("no-such-dir/x");
        assert!(write_atomic_with(&missing, b"x", sync_dir).is_err());
    }

    #[test]
    fn temp_names_are_recognised() {
        let t = tmp_path(Path::new("/x/manifest.json")).unwrap();
        assert!(is_tmp_name(t.file_name().unwrap().to_str().unwrap()));
        assert!(!is_tmp_name("manifest.json"));
        assert!(!is_tmp_name("0001.jpg"));
    }

    #[test]
    fn backup_plist_has_a_valid_binary_plist_layout() {
        let p = backup_exclusion_plist();
        assert_eq!(&p[..8], b"bplist00");
        assert_eq!(p.len(), 8 + 3 + 17 + 1 + 32);
        assert_eq!(&p[11..28], b"com.apple.backupd");
        let trailer = &p[p.len() - 32..];
        let table_offset = u64::from_be_bytes(trailer[24..32].try_into().unwrap());
        assert_eq!(table_offset, 28);
        assert_eq!(p[28], 0x08);
        assert_eq!(u64::from_be_bytes(trailer[8..16].try_into().unwrap()), 1);
    }
}
