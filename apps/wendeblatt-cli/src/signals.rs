//! SIGINT, SIGTERM and SIGHUP handling for the pass worker (spec 6.2, ADR 0004).
//!
//! SIGHUP (closed terminal) is treated like SIGTERM, so the scanner job is
//! released as well (CRV-05). The first signal cancels the scanner job (`DELETE {job}`) from a watcher
//! thread, which makes the blocked `next()` return `Cancelled`; the worker then
//! marks the pass `interrupted`, keeps the pages and exits with 15. A second
//! signal ends the process at once (the stale-lock recovery of the next command
//! cleans up).

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use wendeblatt_scanner::CancelHandle;

#[derive(Clone)]
pub(crate) struct Interrupt {
    requested: Arc<AtomicBool>,
    handle: Arc<Mutex<Option<CancelHandle>>>,
}

impl Interrupt {
    /// Installs the handlers and starts the watcher thread.
    pub(crate) fn install() -> io::Result<Self> {
        let requested = Arc::new(AtomicBool::new(false));
        let handle: Arc<Mutex<Option<CancelHandle>>> = Arc::new(Mutex::new(None));
        let mut signals = Signals::new([SIGINT, SIGTERM, SIGHUP])?;
        let this = Self { requested, handle };
        let worker = this.clone();
        std::thread::Builder::new()
            .name("signals".into())
            .spawn(move || {
                let mut count = 0u32;
                for _ in signals.forever() {
                    count += 1;
                    if count >= 2 {
                        std::process::exit(130);
                    }
                    worker.trigger();
                }
            })?;
        Ok(this)
    }

    /// Also treats the appearance of `path` (the session's cancel request file, made by
    /// `scan cancel`) as a first signal. Polled by a small thread; no process is
    /// signalled by PID anywhere (CRV-03).
    pub(crate) fn watch_cancel_file(&self, path: PathBuf) -> io::Result<()> {
        let this = self.clone();
        std::thread::Builder::new()
            .name("cancel-file".into())
            .spawn(move || {
                while !this.requested() {
                    if path.exists() {
                        this.trigger();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            })?;
        Ok(())
    }

    /// Marks the pass as cancelled and cancels the registered job.
    fn trigger(&self) {
        self.requested.store(true, Ordering::SeqCst);
        let current = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(h) = current {
            let _ = h.cancel();
        }
    }

    /// Whether a signal arrived.
    pub(crate) fn requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// Registers the running job; cancels it at once if a signal already arrived.
    pub(crate) fn arm(&self, handle: &CancelHandle) {
        *self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handle.clone());
        if self.requested() {
            let _ = handle.cancel();
        }
    }
}
