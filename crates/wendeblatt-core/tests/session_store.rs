//! Integration tests of the on-disk session store (spec 6, Appendix A).
#![allow(clippy::case_sensitive_file_extension_comparisons)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::{now, options, page_jpeg};
use lopdf::Document;
use time::Duration;
use wendeblatt_core::Limits;
use wendeblatt_core::config::Mode;
use wendeblatt_core::error::{Error, ExitCode};
use wendeblatt_core::pdf;
use wendeblatt_core::session::{
    PassNo, PassState, Resolution, Selection, SessionId, SessionState, SessionStore,
};

fn store() -> (tempfile::TempDir, SessionStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::open(dir.path().join("store")).unwrap();
    (dir, store)
}

fn mode_of(p: &std::path::Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// Scans a pass of `n` pages tagged `base..base+n`.
fn scan(
    g: &mut wendeblatt_core::session::SessionGuard,
    pass: PassNo,
    base: u8,
    n: u8,
    blank_idx: &[u8],
) {
    g.begin_pass(pass, false, now()).unwrap();
    for i in 0..n {
        g.add_page(pass, &page_jpeg(base + i, blank_idx.contains(&i)), now())
            .unwrap();
    }
    g.finish_pass(pass, now()).unwrap();
}

#[test]
fn layout_permissions_and_roundtrip() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    let id = g.manifest().id.clone();
    scan(&mut g, PassNo::One, 0, 2, &[]);
    let dir = store.sessions_dir().join(id.as_str());

    assert_eq!(mode_of(store.root()), 0o700);
    assert_eq!(mode_of(&store.sessions_dir()), 0o700);
    assert_eq!(mode_of(&store.locks_dir()), 0o700);
    assert_eq!(mode_of(&dir), 0o700);
    assert_eq!(mode_of(&dir.join("pass1")), 0o700);
    assert_eq!(mode_of(&dir.join("manifest.json")), 0o600);
    assert_eq!(mode_of(&dir.join("lock")), 0o600);
    assert_eq!(mode_of(&dir.join("pass1/0001.jpg")), 0o600);
    // No temp files after a clean run.
    for e in fs::read_dir(&dir)
        .unwrap()
        .chain(fs::read_dir(dir.join("pass1")).unwrap())
    {
        assert!(!e.unwrap().file_name().to_string_lossy().contains(".tmp-"));
    }
    // The lock file carries the holder PID while held.
    assert_eq!(
        fs::read_to_string(dir.join("lock")).unwrap().trim(),
        std::process::id().to_string()
    );

    let loaded = store.load(&id).unwrap();
    assert_eq!(&loaded, g.manifest());
    assert_eq!(loaded.n_front(), 2);
    let json = fs::read_to_string(dir.join("manifest.json")).unwrap();
    assert!(json.contains("\"manifest_version\": 2"));
}

/// AC-1 end to end: store, interleave, PDF with the right page order.
#[test]
fn full_duplex_session_exports_pages_in_order() {
    let (d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    // Fronts tagged 1,3,5,7,9 and backs 10,8,6,4,2 (backs arrive reversed).
    g.begin_pass(PassNo::One, false, now()).unwrap();
    for t in [1u8, 3, 5, 7, 9] {
        g.add_page(PassNo::One, &page_jpeg(t, false), now())
            .unwrap();
    }
    g.finish_pass(PassNo::One, now()).unwrap();
    assert_eq!(g.manifest().state, SessionState::Open);
    g.begin_pass(PassNo::Two, false, now()).unwrap();
    for t in [10u8, 8, 6, 4, 2] {
        g.add_page(PassNo::Two, &page_jpeg(t, false), now())
            .unwrap();
    }
    g.finish_pass(PassNo::Two, now()).unwrap();
    assert_eq!(g.manifest().state, SessionState::Merged);

    let out = d.path().join("out.pdf");
    let summary =
        pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, false, true)
            .unwrap();
    assert_eq!(summary.pages, 10);
    // The reported size is the size of the finished file (page tree, catalog and
    // cross-reference table included).
    assert_eq!(summary.bytes, fs::metadata(&out).unwrap().len());

    // The expected content in order 1..=10.
    let doc = Document::load_mem(&fs::read(&out).unwrap()).unwrap();
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(ids.len(), 10);
    for (i, pid) in ids.iter().enumerate() {
        let page = doc.get_dictionary(*pid).unwrap();
        let res = page.get(b"Resources").unwrap().as_dict().unwrap();
        let x = res.get(b"XObject").unwrap().as_dict().unwrap();
        let img = doc
            .get_object(x.get(b"Im0").unwrap().as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap();
        assert_eq!(
            img.content,
            page_jpeg(u8::try_from(i + 1).unwrap(), false),
            "page {} content",
            i + 1
        );
    }
    // No temp file next to the output.
    assert_eq!(
        fs::read_dir(d.path())
            .unwrap()
            .filter(|e| e
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-"))
            .count(),
        0
    );
}

/// AC-2, AC-11 at the store level: export blocked with exit 20 until resolved.
#[test]
fn mismatch_blocks_export_until_resolved() {
    let (d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 5, &[]);
    scan(&mut g, PassNo::Two, 20, 4, &[]);
    let out = d.path().join("x.pdf");
    let err = pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, false, true)
        .unwrap_err();
    assert_eq!(err.exit_code(), ExitCode::PageMismatch);
    assert!(!out.exists(), "no output file on error");
    g.resolve(&Resolution::AcceptDefault, now()).unwrap();
    let s = pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, false, true)
        .unwrap();
    assert_eq!(s.pages, 9);
    // Persisted: a fresh load sees the resolution.
    let reloaded = store.load(&g.manifest().id).unwrap();
    assert_eq!(reloaded.state, SessionState::Merged);
}

/// AC-17: no back pass, simplex export of pass 1.
#[test]
fn no_back_exports_simplex() {
    let (d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 3, &[]);
    g.begin_pass(PassNo::Two, false, now()).unwrap();
    g.abort_pass_before_first_page(PassNo::Two, now()).unwrap();
    g.resolve(&Resolution::NoBack, now()).unwrap();
    let out = d.path().join("simplex.pdf");
    let s = pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, true, true)
        .unwrap();
    assert_eq!(s.pages, 3);
    assert_eq!(mode_of(&out), 0o600);
}

#[test]
fn bad_pages_are_rejected_without_touching_the_session() {
    let (_d, store) = store();
    let limits = Limits {
        max_pixels: 1_000,
        ..Limits::default()
    };
    let store = store.with_limits(limits);
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    // Not running yet.
    assert!(matches!(
        g.add_page(PassNo::One, &page_jpeg(1, false), now()),
        Err(Error::SessionState(_))
    ));
    g.begin_pass(PassNo::One, false, now()).unwrap();
    let e = g
        .add_page(PassNo::One, &page_jpeg(1, false), now())
        .unwrap_err();
    assert_eq!(e.exit_code(), ExitCode::ScannerProtocol, "pixel limit");
    assert!(g.add_page(PassNo::One, b"not a jpeg", now()).is_err());
    assert_eq!(g.manifest().n_front(), 0);
    assert_eq!(fs::read_dir(g.dir().join("pass1")).unwrap().count(), 0);
}

/// AC-3 and AC-22: a killed worker leaves `running`; the next command repairs it.
#[test]
fn killed_worker_is_detected_and_pass_marked_interrupted() {
    let (_d, store) = store();
    let id;
    {
        let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
        id = g.manifest().id.clone();
        scan(&mut g, PassNo::One, 0, 3, &[]);
        g.begin_pass(PassNo::Two, false, now()).unwrap();
        g.add_page(PassNo::Two, &page_jpeg(9, false), now())
            .unwrap();
        // While the worker lives, readers see `running` and no recovery happens.
        let m = store.load_checked(&id, now()).unwrap();
        assert_eq!(m.passes.pass2.as_ref().unwrap().state, PassState::Running);
        assert!(matches!(
            store.open_locked(&id, now()),
            Err(Error::SessionBusy)
        ));
        // Simulate a hard kill: the guard disappears without any state change.
        drop(g);
    }
    // A leftover temp file and an unlisted page from the crash.
    let dir = store.sessions_dir().join(id.as_str());
    fs::write(dir.join(".manifest.json.tmp-1-aa"), b"x").unwrap();
    fs::write(dir.join("pass2/0002.jpg"), b"orphan").unwrap();

    let m = store.load_checked(&id, now()).unwrap();
    assert_eq!(
        m.passes.pass2.as_ref().unwrap().state,
        PassState::Interrupted
    );
    assert_eq!(m.n_back(), 1, "pages received so far are kept");
    assert_eq!(m.n_front(), 3);
    assert!(
        !dir.join("pass2/0002.jpg").exists(),
        "unlisted page removed"
    );
    // Pass 2 can be repeated without a flag.
    let mut g = store.open_locked(&id, now()).unwrap();
    g.begin_pass(PassNo::Two, false, now()).unwrap();
    assert_eq!(g.manifest().n_back(), 0);
}

#[test]
fn locks_report_busy_and_release_on_drop() {
    let (_d, store) = store();
    let g = store.create_session(options(Mode::Simplex), now()).unwrap();
    let id = g.manifest().id.clone();
    assert_eq!(
        store.open_locked(&id, now()).unwrap_err().exit_code(),
        ExitCode::SessionBusy
    );
    assert_eq!(
        store.purge(&id, now()).unwrap_err().exit_code(),
        ExitCode::SessionBusy
    );
    drop(g);
    drop(store.open_locked(&id, now()).unwrap());

    let key = "uuid:6d1f0c3e-0000-4000-8000-0123456789ab";
    let l1 = store.lock_scanner(key).unwrap();
    assert_eq!(
        store.lock_scanner(key).unwrap_err().exit_code(),
        ExitCode::ScannerBusy
    );
    assert!(
        store.lock_scanner("url:http://other/eSCL").is_ok(),
        "other scanner is free"
    );
    drop(l1);
    assert!(store.lock_scanner(key).is_ok());
    let p = store.scanner_lock_path(key);
    let name = p.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("scanner-")
            && name.len() == "scanner-".len() + 16 + ".lock".len()
            && name.ends_with(".lock")
    );
    assert_eq!(p.parent().unwrap(), store.locks_dir());
}

/// DR-06: a leftover open session does not block a new one; AC-23 selection.
#[test]
fn default_session_selection() {
    let (_d, store) = store();
    assert_eq!(
        store
            .select(Selection::Active, None)
            .unwrap_err()
            .exit_code(),
        ExitCode::SessionNotFound
    );
    let a = store
        .create_session(options(Mode::Duplex), now())
        .unwrap()
        .manifest()
        .id
        .clone();
    assert_eq!(store.select(Selection::Active, None).unwrap(), a);
    let b = store
        .create_session(options(Mode::Duplex), now())
        .unwrap()
        .manifest()
        .id
        .clone();
    match store.select(Selection::Active, None).unwrap_err() {
        Error::SessionAmbiguous { candidates } => {
            assert_eq!(candidates, vec![a.to_string(), b.to_string()]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(store.select(Selection::Active, Some(&b)).unwrap(), b);
    let unknown = SessionId::generate().unwrap();
    assert_eq!(
        store
            .select(Selection::Active, Some(&unknown))
            .unwrap_err()
            .exit_code(),
        ExitCode::SessionNotFound
    );
    // `session check` looks at uploaded sessions only (DR-05).
    assert!(store.select(Selection::Uploaded, None).is_err());
    let mut g = store.open_locked(&a, now()).unwrap();
    scan(&mut g, PassNo::One, 0, 1, &[]);
    scan(&mut g, PassNo::Two, 5, 1, &[]);
    g.update(|m| m.mark_uploaded("home", "task", now()))
        .unwrap();
    drop(g);
    assert_eq!(store.select(Selection::Uploaded, None).unwrap(), a);
    assert_eq!(
        store.select(Selection::Active, None).unwrap(),
        b,
        "uploaded is no longer active"
    );
}

/// AC-6 (discard) and AC-22 (TTL): nothing remains after purge or expiry.
#[test]
fn purge_and_ttl_remove_everything() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 2, &[]);
    let id = g.manifest().id.clone();
    g.purge().unwrap();
    assert!(!store.sessions_dir().join(id.as_str()).exists());
    assert_eq!(fs::read_dir(store.sessions_dir()).unwrap().count(), 0);

    let mut old = store.create_session(options(Mode::Simplex), now()).unwrap();
    scan(&mut old, PassNo::One, 0, 1, &[]);
    let old_id = old.manifest().id.clone();
    drop(old);
    let fresh = store
        .create_session(options(Mode::Simplex), now())
        .unwrap()
        .manifest()
        .id
        .clone();

    // Nothing is expired now.
    let r = store.housekeeping(now(), 24).unwrap();
    assert!(r.expired.is_empty());
    // 25 hours later both are older than the TTL; `fresh` is locked by nobody now
    // (its guard was dropped), so both expire.
    let r = store.housekeeping(now() + Duration::hours(25), 24).unwrap();
    assert!(
        r.expired.contains(&old_id) && r.expired.contains(&fresh),
        "{r:?}"
    );
    assert_eq!(fs::read_dir(store.sessions_dir()).unwrap().count(), 0);
}

#[test]
fn housekeeping_skips_busy_sessions_and_cleans_crash_leftovers() {
    let (_d, store) = store();
    let busy = store.create_session(options(Mode::Simplex), now()).unwrap();
    let busy_id = busy.manifest().id.clone();

    // A crashed session: running pass, temp file, unlisted page.
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    let id = g.manifest().id.clone();
    g.begin_pass(PassNo::One, false, now()).unwrap();
    g.add_page(PassNo::One, &page_jpeg(1, false), now())
        .unwrap();
    drop(g);
    let dir = store.sessions_dir().join(id.as_str());
    fs::write(dir.join("pass1/.0002.jpg.tmp-9-ff"), b"partial").unwrap();
    fs::write(dir.join("pass1/0002.jpg"), b"unlisted").unwrap();

    // An orphan directory (crash during creation) and a foreign entry.
    let orphan = SessionId::generate().unwrap();
    fs::create_dir(store.sessions_dir().join(orphan.as_str())).unwrap();
    fs::write(store.sessions_dir().join("README"), b"leave me").unwrap();

    let r = store
        .housekeeping(now() + Duration::hours(2), 24 * 7)
        .unwrap();
    assert!(r.busy.contains(&busy_id));
    assert!(r.recovered.contains(&id));
    assert!(r.files_removed >= 2, "{r:?}");
    assert_eq!(r.orphans_removed, 1);
    assert!(store.sessions_dir().join("README").exists());
    assert!(!dir.join("pass1/0002.jpg").exists());
    assert!(!dir.join("pass1/.0002.jpg.tmp-9-ff").exists());
    assert_eq!(
        store.load(&id).unwrap().passes.pass1.state,
        PassState::Interrupted
    );
    assert!(store.load(&busy_id).is_ok(), "busy session untouched");
}

#[test]
fn corrupt_and_foreign_manifests_are_reported_not_trusted() {
    let (_d, store) = store();
    let id = store
        .create_session(options(Mode::Simplex), now())
        .unwrap()
        .manifest()
        .id
        .clone();
    let path = store.sessions_dir().join(id.as_str()).join("manifest.json");

    fs::write(&path, b"{ not json").unwrap();
    assert_eq!(store.load(&id).unwrap_err().exit_code(), ExitCode::Storage);

    // A manifest that claims another ID (copied directory) is refused.
    let other = SessionId::generate().unwrap();
    let g = store.create_session(options(Mode::Simplex), now()).unwrap();
    let mut m: serde_json::Value =
        serde_json::from_slice(&fs::read(g.dir().join("manifest.json")).unwrap()).unwrap();
    drop(g);
    m["id"] = serde_json::Value::String(other.to_string());
    fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
    assert_eq!(store.load(&id).unwrap_err().exit_code(), ExitCode::Storage);

    // A future manifest_version is refused with exit 53, never migrated silently.
    m["id"] = serde_json::Value::String(id.to_string());
    m["manifest_version"] = serde_json::json!(3);
    fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
    assert_eq!(
        store.load(&id).unwrap_err().exit_code(),
        ExitCode::SessionState
    );

    // list() skips unreadable sessions; housekeeping reports them.
    let listed = store.list().unwrap();
    assert!(listed.iter().all(|s| s.id != id));
    let r = store.housekeeping(now(), 24).unwrap();
    assert!(r.unreadable.contains(&id.to_string()));
    // A corrupt session older than the TTL is purged.
    let r = store.housekeeping(now() + Duration::hours(30), 24).unwrap();
    assert!(r.expired.contains(&id));
}

#[test]
fn restart_discards_pages_on_disk() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 3, &[]);
    assert_eq!(
        g.begin_pass(PassNo::One, false, now())
            .unwrap_err()
            .exit_code(),
        ExitCode::SessionState
    );
    g.begin_pass(PassNo::One, true, now()).unwrap();
    assert_eq!(fs::read_dir(g.dir().join("pass1")).unwrap().count(), 0);
    assert_eq!(g.manifest().state, SessionState::Open);
}

/// CRV-01: a restart keeps the old pages until the first new page is stored.
#[test]
fn restart_sets_old_pages_aside_and_restores_them_on_failure() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 3, &[]);
    let before = g.manifest().clone();
    let first_page = fs::read(g.dir().join("pass1/0001.jpg")).unwrap();

    g.begin_pass(PassNo::One, true, now()).unwrap();
    assert!(g.has_staged_restore());
    assert_eq!(g.manifest().passes.pass1.state, PassState::Running);
    assert_eq!(fs::read_dir(g.dir().join("pass1")).unwrap().count(), 0);
    assert!(g.dir().join("pass1.old/0001.jpg").exists());

    g.fail_pass(PassNo::One, ExitCode::ScannerBusy, now())
        .unwrap();
    assert!(!g.has_staged_restore());
    let mut expected = before.clone();
    expected.last_error = g.manifest().last_error.clone();
    assert_eq!(g.manifest().last_error.as_ref().unwrap().exit_code, 13);
    assert_eq!(g.manifest(), &expected, "manifest back to the old state");
    assert_eq!(
        fs::read(g.dir().join("pass1/0001.jpg")).unwrap(),
        first_page
    );
    assert!(!g.dir().join("pass1.old").exists());
    // On disk too.
    assert_eq!(&store.load(&before.id).unwrap(), g.manifest());
}

#[test]
fn the_first_new_page_makes_the_discard_final() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    scan(&mut g, PassNo::One, 0, 3, &[]);
    g.begin_pass(PassNo::One, true, now()).unwrap();
    g.add_page(PassNo::One, &page_jpeg(9, false), now())
        .unwrap();
    assert!(!g.has_staged_restore());
    assert!(!g.dir().join("pass1.old").exists());
    // Later failures keep the pass and its page: interrupted, with the error.
    g.fail_pass(PassNo::One, ExitCode::AdfFault, now()).unwrap();
    assert_eq!(g.manifest().passes.pass1.pages.len(), 1);
    assert_eq!(g.manifest().passes.pass1.state, PassState::Interrupted);
    assert_eq!(g.manifest().last_error.as_ref().unwrap().exit_code, 12);
}

#[test]
fn set_aside_pages_of_a_crashed_restart_are_removed_by_recovery() {
    let (_d, store) = store();
    let (id, dir) = {
        let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
        scan(&mut g, PassNo::One, 0, 2, &[]);
        g.begin_pass(PassNo::One, true, now()).unwrap();
        (g.manifest().id.clone(), g.dir().to_path_buf())
        // The guard is dropped without restore_staged: the worker died.
    };
    assert!(dir.join("pass1.old").exists());
    let g = store.open_locked(&id, now()).unwrap();
    assert_eq!(g.manifest().passes.pass1.state, PassState::Interrupted);
    assert!(!dir.join("pass1.old").exists(), "stale pages are removed");
}

/// CRV-11: housekeeping of another command must never make the creator of a
/// brand-new session fail with `SessionBusy`.
#[test]
fn creating_sessions_while_another_command_runs_housekeeping_never_reports_busy() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let (_d, store) = store();
    let stop = Arc::new(AtomicBool::new(false));
    let hammers: Vec<_> = (0..3)
        .map(|_| {
            let (store, stop) = (store.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    store.housekeeping(now(), 24).unwrap();
                }
            })
        })
        .collect();
    let mut guards = Vec::new();
    for i in 0..2000 {
        match store.create_session(options(Mode::Simplex), now()) {
            Ok(g) => guards.push(g),
            Err(e) => panic!("create_session #{i} failed: {e}"),
        }
    }
    stop.store(true, Ordering::Relaxed);
    for h in hammers {
        h.join().unwrap();
    }
    assert_eq!(guards.len(), 2000);
    // Every session is complete and listable; no staging leftovers.
    assert_eq!(store.list().unwrap().len(), 2000);
    let leftovers = fs::read_dir(store.sessions_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_staging_directory_left_by_a_crash_is_removed_after_the_grace_period() {
    let (_d, store) = store();
    let stale = store.sessions_dir().join(".new-01ma87encwte6x24nt5sdthjdm");
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join("lock"), b"").unwrap();
    let r = store.housekeeping(now(), 24).unwrap();
    assert_eq!(
        r.orphans_removed, 0,
        "young staging directories are left alone"
    );
    assert!(stale.exists());
    let r = store.housekeeping(now() + Duration::hours(2), 24).unwrap();
    assert_eq!(r.orphans_removed, 1);
    assert!(!stale.exists());
}

#[test]
fn failed_update_leaves_memory_and_disk_unchanged() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Duplex), now()).unwrap();
    let before = fs::read(g.dir().join("manifest.json")).unwrap();
    let m_before = g.manifest().clone();
    assert!(g.resolve(&Resolution::AcceptDefault, now()).is_err());
    assert_eq!(g.manifest(), &m_before);
    assert_eq!(fs::read(g.dir().join("manifest.json")).unwrap(), before);
}

/// A version 1 manifest (v0.1) has no `paper_size` and no `bw_threshold`: it is read with
/// the defaults and rewritten as version 2 on the next change.
#[test]
fn a_version_1_manifest_is_read_and_upgraded() {
    let (_d, store) = store();
    let mut g = store.create_session(options(Mode::Simplex), now()).unwrap();
    let id = g.manifest().id.clone();
    scan(&mut g, PassNo::One, 1, 1, &[]);
    drop(g);
    let path = store.sessions_dir().join(id.as_str()).join("manifest.json");
    let mut m: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    m["manifest_version"] = serde_json::json!(1);
    let o = m["options"].as_object_mut().unwrap();
    assert!(o.remove("paper_size").is_some() && o.remove("bw_threshold").is_some());
    fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();

    let loaded = store.load(&id).unwrap();
    assert_eq!(loaded.manifest_version, 2);
    assert_eq!(
        loaded.options.paper_size,
        wendeblatt_core::config::PaperSize::AdfMax
    );
    assert_eq!(loaded.options.bw_threshold, 128);
    // A change writes the current format.
    let mut g = store.open_locked(&id, now()).unwrap();
    g.begin_pass(PassNo::One, true, now()).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"manifest_version\": 2"), "{text}");
}

/// B/W profiles embed 1-bit Flate images (lossless), not the scanner JPEG.
#[test]
fn black_and_white_sessions_embed_one_bit_flate_images() {
    use wendeblatt_core::config::ColorMode;
    let (d, store) = store();
    let mut opts = options(Mode::Simplex);
    opts.color_mode = ColorMode::Bw;
    let mut g = store.create_session(opts, now()).unwrap();
    scan(&mut g, PassNo::One, 1, 2, &[]);
    assert_eq!(g.manifest().state, SessionState::Merged);
    let out = d.path().join("bw.pdf");
    pdf::export_session_pdf(g.dir(), g.manifest(), &Limits::default(), &out, false, true).unwrap();
    let doc = Document::load_mem(&fs::read(&out).unwrap()).unwrap();
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(ids.len(), 2);
    for pid in ids {
        let page = doc.get_dictionary(pid).unwrap();
        let res = page.get(b"Resources").unwrap().as_dict().unwrap();
        let x = res.get(b"XObject").unwrap().as_dict().unwrap();
        let img = doc
            .get_object(x.get(b"Im0").unwrap().as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap();
        assert_eq!(
            img.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(),
            1
        );
        assert_eq!(
            img.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"FlateDecode"
        );
        assert!(img.dict.get(b"Width").unwrap().as_i64().unwrap() > 0);
    }
}
