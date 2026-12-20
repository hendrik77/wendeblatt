//! The session manifest and its checked state machine (Appendix A.2, A.3).
//!
//! Everything here is pure: methods take the current time as an argument and
//! never touch the disk, so the whole state machine is unit and property tested
//! without a file system. [`super::SessionGuard`] persists the result.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{MANIFEST_VERSION, SessionId};
use crate::config::{ColorMode, Mode, PaperSize, TrailingBlankPolicy};
use crate::error::{Error, ExitCode, Result};
use crate::interleave::{Alignment, Side, Slot, interleave};
use crate::limits::Limits;

/// Session state (Appendix A.3). `purged` is never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    /// Pages are being collected or the alignment is not final.
    Open,
    /// Alignment fixed; the PDF can be built.
    Merged,
    /// Paperless accepted the file; task result pending.
    Uploaded,
    /// Task `SUCCESS`; the session is purged immediately.
    Confirmed,
}

/// State of one pass (Appendix A.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PassState {
    /// Never started, or the start failed before the first page.
    Pending,
    /// A worker is scanning.
    Running,
    /// Finished cleanly.
    Complete,
    /// Cancelled, faulted or crashed; partial pages are kept until a restart.
    Interrupted,
}

/// Which pass: 1 (fronts, or the only simplex pass) or 2 (backs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PassNo {
    /// Pass 1.
    One,
    /// Pass 2.
    Two,
}

impl PassNo {
    /// 1 or 2.
    pub fn number(self) -> u8 {
        match self {
            PassNo::One => 1,
            PassNo::Two => 2,
        }
    }

    /// The directory name inside the session (`pass1`, `pass2`).
    pub fn dir_name(self) -> &'static str {
        match self {
            PassNo::One => "pass1",
            PassNo::Two => "pass2",
        }
    }
}

/// Profile values snapshotted into the session (Appendix A.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Options {
    /// Slug of the profile used.
    pub profile_slug: String,
    /// Duplex or simplex.
    pub mode: Mode,
    /// Scanner key: `uuid:<uuid>` or `url:<normalised url>`.
    pub scanner: Option<String>,
    /// Resolution in dpi (used for the PDF page size).
    pub resolution_dpi: u32,
    /// Colour mode.
    pub color_mode: ColorMode,
    /// `reverse_back_order`.
    pub reverse_back_order: bool,
    /// `rotate_back_180`.
    pub rotate_back_180: bool,
    /// Blank threshold (ink fraction).
    pub blank_threshold: f64,
    /// Paper size of the profile (manifest version 2; version 1 manifests read as
    /// `adf-max`, which is what v0.1 scanned).
    #[serde(default = "default_paper_size")]
    pub paper_size: PaperSize,
    /// B/W cut-off (manifest version 2; version 1 manifests read as 128).
    #[serde(default = "default_bw_threshold")]
    pub bw_threshold: u8,
    /// Trailing-blank policy.
    pub trailing_blank_back: TrailingBlankPolicy,
}

fn default_paper_size() -> PaperSize {
    PaperSize::AdfMax
}

fn default_bw_threshold() -> u8 {
    128
}

/// One accepted page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageRecord {
    /// File name inside `pass1/` or `pass2/` (`NNNN.jpg`).
    pub file: String,
    /// File size in bytes.
    pub bytes: u64,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Blank flag from detection, `None` if not analysed.
    pub blank: Option<bool>,
    /// Ink fraction from detection.
    pub ink_fraction: Option<f64>,
    /// Extra clockwise rotation by the user: 0, 90, 180 or 270.
    pub user_rotation: u16,
    /// The user removed the page; labels stay stable.
    pub deleted: bool,
}

/// Record of one pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PassRecord {
    /// Pass state.
    pub state: PassState,
    /// When the current attempt started.
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    /// When it finished or was interrupted.
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// Accepted pages in arrival order.
    pub pages: Vec<PageRecord>,
}

impl PassRecord {
    fn new() -> Self {
        PassRecord {
            state: PassState::Pending,
            started_at: None,
            finished_at: None,
            pages: Vec::new(),
        }
    }
}

/// Both pass records; `pass2` is `None` for a simplex session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passes {
    /// Pass 1.
    pub pass1: PassRecord,
    /// Pass 2 (`null` for simplex).
    pub pass2: Option<PassRecord>,
}

/// State of the alignment (Appendix A.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentState {
    /// Duplex, pass 2 not complete.
    Pending,
    /// Simplex, or equal counts.
    NotNeeded,
    /// Both passes complete, counts differ, nothing stored.
    Unresolved,
    /// A set of spec 5.3 is stored.
    Resolved,
}

/// Where a stored alignment came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlignmentSource {
    /// The user confirmed the default.
    DefaultConfirmed,
    /// The user chose a set (or `--no-back`).
    User,
}

/// The alignment record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignmentRecord {
    /// State.
    pub state: AlignmentState,
    /// Source, if resolved.
    pub source: Option<AlignmentSource>,
    /// The set $M$ (sheets without a back).
    pub missing_back: Vec<u32>,
    /// The set $P$ (sheets without a front).
    pub unpaired_back: Vec<u32>,
}

impl AlignmentRecord {
    fn with_state(state: AlignmentState) -> Self {
        AlignmentRecord {
            state,
            source: None,
            missing_back: vec![],
            unpaired_back: vec![],
        }
    }
}

/// The user's decision for a flagged trailing blank back (Appendix A.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrailingDecision {
    /// Keep the page.
    Keep,
    /// Omit the page.
    Drop,
}

/// Trailing-blank decision storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailingBlank {
    /// The stored decision, if any.
    pub decision: Option<TrailingDecision>,
}

/// Upload bookkeeping (no title, no token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    /// Server name.
    pub server: String,
    /// Paperless task ID.
    pub task_id: String,
    /// When the upload was accepted.
    #[serde(with = "time::serde::rfc3339")]
    pub uploaded_at: OffsetDateTime,
}

/// The last error, without free text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastError {
    /// `error.code` string.
    pub code: String,
    /// Exit code.
    pub exit_code: u8,
    /// When it happened.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
}

/// How `session resolve` changes the alignment (spec 9.1, Appendix A.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// `--accept-default`: confirm the default alignment of spec 5.3.
    AcceptDefault,
    /// `--missing-back <list>`: the set $M$.
    MissingBack(Vec<u32>),
    /// `--unpaired-back <list>`: the set $P$.
    UnpairedBack(Vec<u32>),
    /// `--no-back`: the document has no back pass ($N_B = 0$).
    NoBack,
}

/// Why a layout entry is not part of the PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omitted {
    /// The user deleted the page.
    Deleted,
    /// The trailing blank back was dropped by policy or decision.
    TrailingBlank,
}

/// One entry of the final page order, with everything the PDF builder needs.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEntry {
    /// The interleaving slot (sheet, side, pairing).
    pub slot: Slot,
    /// Stable label such as `Sheet 3 – back`.
    pub label: String,
    /// Path relative to the session directory, e.g. `pass2/0004.jpg`.
    pub file: String,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Total clockwise rotation (0, 90, 180, 270): automatic 180 plus user rotation.
    pub rotation: u16,
    /// Blank flag of the page.
    pub blank: bool,
    /// `Some` if the page is left out of the PDF.
    pub omitted: Option<Omitted>,
}

/// What the user should do next (`next_action` in the JSON contract, A.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NextAction {
    /// Start pass 1.
    RunPass1,
    /// Flip the stack and start pass 2.
    RunPass2,
    /// A pass is running.
    Wait,
    /// Resolve the page mismatch.
    ResolveAlignment,
    /// Decide on the flagged trailing blank back.
    ResolveTrailingBlank,
    /// Export or send.
    ExportOrSend,
    /// Check the Paperless task.
    CheckUpload,
    /// Nothing.
    None,
}

/// Summary of a pass for [`SessionView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PassView {
    /// Pass state.
    pub state: PassState,
    /// Number of accepted pages.
    pub pages: usize,
}

/// The `session` object of the JSON contract (Appendix A.8).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionView {
    /// Session ID.
    pub id: SessionId,
    /// Session state.
    pub state: SessionState,
    /// Duplex or simplex.
    pub mode: Mode,
    /// Profile slug.
    pub profile_slug: String,
    /// Creation time.
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Last change.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// `updated_at` plus the TTL.
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// Pass 1.
    pub pass1: PassView,
    /// Pass 2, `null` for simplex.
    pub pass2: Option<PassView>,
    /// $N_F$.
    pub pages_front: usize,
    /// $N_B$.
    pub pages_back: usize,
    /// Alignment record.
    pub alignment: AlignmentRecord,
    /// Number of pages in the PDF, if known.
    pub output_pages: Option<usize>,
    /// Flags: `blank_pages`, `trailing_blank_pending`, `surplus_back`.
    pub flags: Vec<&'static str>,
    /// Suggested next step.
    pub next_action: NextAction,
}

/// The session manifest (`manifest.json`, Appendix A.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format version, currently [`MANIFEST_VERSION`].
    pub manifest_version: u32,
    /// Session ID, equal to the directory name.
    pub id: SessionId,
    /// Creation time.
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Time of the last change (TTL reference).
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Session state.
    pub state: SessionState,
    /// Profile snapshot.
    pub options: Options,
    /// Pass records.
    pub passes: Passes,
    /// Alignment record.
    pub alignment: AlignmentRecord,
    /// Trailing-blank decision.
    pub trailing_blank: TrailingBlank,
    /// Upload bookkeeping.
    pub upload: Option<Upload>,
    /// Last error.
    pub last_error: Option<LastError>,
}

fn state_err(msg: impl Into<String>) -> Error {
    Error::SessionState(msg.into())
}

/// Truncates a timestamp to whole seconds (the manifest has second precision).
pub(crate) fn whole_seconds(t: OffsetDateTime) -> OffsetDateTime {
    t.replace_nanosecond(0).unwrap_or(t)
}

impl Manifest {
    /// Creates the manifest of a new session (transition S0).
    pub fn new(id: SessionId, options: Options, now: OffsetDateTime) -> Manifest {
        let now = whole_seconds(now);
        let simplex = options.mode == Mode::Simplex;
        Manifest {
            manifest_version: MANIFEST_VERSION,
            id,
            created_at: now,
            updated_at: now,
            state: SessionState::Open,
            options,
            passes: Passes {
                pass1: PassRecord::new(),
                pass2: if simplex {
                    None
                } else {
                    Some(PassRecord::new())
                },
            },
            alignment: AlignmentRecord::with_state(if simplex {
                AlignmentState::NotNeeded
            } else {
                AlignmentState::Pending
            }),
            trailing_blank: TrailingBlank { decision: None },
            upload: None,
            last_error: None,
        }
    }

    fn touch(&mut self, now: OffsetDateTime) {
        self.updated_at = whole_seconds(now);
    }

    /// The record of a pass, if the session has it.
    pub fn pass(&self, pass: PassNo) -> Option<&PassRecord> {
        match pass {
            PassNo::One => Some(&self.passes.pass1),
            PassNo::Two => self.passes.pass2.as_ref(),
        }
    }

    fn pass_mut(&mut self, pass: PassNo) -> Result<&mut PassRecord> {
        match pass {
            PassNo::One => Ok(&mut self.passes.pass1),
            PassNo::Two => self
                .passes
                .pass2
                .as_mut()
                .ok_or_else(|| state_err("a simplex session has no pass 2")),
        }
    }

    /// $N_F$: pages accepted in pass 1.
    pub fn n_front(&self) -> usize {
        self.passes.pass1.pages.len()
    }

    /// $N_B$: pages accepted in pass 2 (0 for simplex).
    pub fn n_back(&self) -> usize {
        self.passes.pass2.as_ref().map_or(0, |p| p.pages.len())
    }

    /// Whether the session is active (`open` or `merged`, spec 6.3).
    pub fn is_active(&self) -> bool {
        matches!(self.state, SessionState::Open | SessionState::Merged)
    }

    /// Whether any pass is marked running.
    pub fn has_running_pass(&self) -> bool {
        self.passes.pass1.state == PassState::Running
            || self
                .passes
                .pass2
                .as_ref()
                .is_some_and(|p| p.state == PassState::Running)
    }

    /// Whether the session expired: no activity for `ttl_hours` (spec 6.4).
    pub fn is_expired(&self, now: OffsetDateTime, ttl_hours: u32) -> bool {
        now - self.updated_at > time::Duration::hours(i64::from(ttl_hours))
    }

    // ---- pass transitions (P1 to P6) ---------------------------------------

    /// Starts or restarts a pass (P1, P2, P3). Returns `true` if the pass's old
    /// pages must be deleted from disk by the caller.
    ///
    /// # Errors
    /// * [`Error::SessionState`] (53): session `uploaded`/`confirmed`, pass 2 of a
    ///   simplex session or before pass 1 is complete, or restart of a `complete`
    ///   pass without `force`.
    /// * [`Error::SessionBusy`] (52): the pass is `running`.
    pub fn begin_pass(&mut self, pass: PassNo, force: bool, now: OffsetDateTime) -> Result<bool> {
        if !self.is_active() {
            return Err(state_err(
                "the session was already uploaded; a pass cannot be started",
            ));
        }
        if pass == PassNo::Two && self.passes.pass1.state != PassState::Complete {
            return Err(state_err("pass 1 is not complete; run pass 1 first"));
        }
        let rec = self.pass_mut(pass)?;
        match rec.state {
            PassState::Running => return Err(Error::SessionBusy),
            PassState::Complete if !force => {
                return Err(state_err(format!(
                    "pass {} is complete; restarting discards its pages and needs --force",
                    pass.number()
                )));
            }
            PassState::Complete | PassState::Pending | PassState::Interrupted => {}
        }
        let discard = !rec.pages.is_empty();
        rec.state = PassState::Running;
        rec.pages.clear();
        rec.started_at = Some(whole_seconds(now));
        rec.finished_at = None;
        // S3: back to `open`, alignment and decision cleared.
        self.state = SessionState::Open;
        self.trailing_blank.decision = None;
        self.alignment = AlignmentRecord::with_state(if self.options.mode == Mode::Simplex {
            AlignmentState::NotNeeded
        } else {
            AlignmentState::Pending
        });
        self.last_error = None;
        self.touch(now);
        Ok(discard)
    }

    /// Records an accepted page of a running pass.
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the pass is running; [`Error::Image`] if the
    /// pass would exceed `limits.max_pages_per_pass`.
    pub fn add_page(
        &mut self,
        pass: PassNo,
        page: PageRecord,
        limits: &Limits,
        now: OffsetDateTime,
    ) -> Result<()> {
        let rec = self.pass_mut(pass)?;
        if rec.state != PassState::Running {
            return Err(state_err("pages can only be added to a running pass"));
        }
        if rec.pages.len() >= limits.max_pages_per_pass as usize {
            return Err(Error::Image(format!(
                "more than {} pages in one pass",
                limits.max_pages_per_pass
            )));
        }
        rec.pages.push(page);
        self.touch(now);
        Ok(())
    }

    /// Clean end of a pass (P4); the session is then evaluated (S1).
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the pass is running with at least one page.
    pub fn finish_pass(&mut self, pass: PassNo, now: OffsetDateTime) -> Result<()> {
        let rec = self.pass_mut(pass)?;
        if rec.state != PassState::Running {
            return Err(state_err("only a running pass can finish"));
        }
        if rec.pages.is_empty() {
            return Err(state_err(
                "a pass without pages cannot complete; abort it instead",
            ));
        }
        rec.state = PassState::Complete;
        rec.finished_at = Some(whole_seconds(now));
        self.evaluate();
        self.touch(now);
        Ok(())
    }

    /// Cancel, fault or stale detection (P5): keeps the pages received so far.
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the pass is running.
    pub fn interrupt_pass(&mut self, pass: PassNo, now: OffsetDateTime) -> Result<()> {
        let rec = self.pass_mut(pass)?;
        if rec.state != PassState::Running {
            return Err(state_err("only a running pass can be interrupted"));
        }
        rec.state = PassState::Interrupted;
        rec.finished_at = Some(whole_seconds(now));
        self.touch(now);
        Ok(())
    }

    /// Start failed before the first page (P6): the pass returns to `pending`.
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the pass is running with no pages.
    pub fn abort_pass_before_first_page(
        &mut self,
        pass: PassNo,
        now: OffsetDateTime,
    ) -> Result<()> {
        let rec = self.pass_mut(pass)?;
        if rec.state != PassState::Running || !rec.pages.is_empty() {
            return Err(state_err(
                "only a running pass without pages can return to pending",
            ));
        }
        rec.state = PassState::Pending;
        rec.started_at = None;
        self.touch(now);
        Ok(())
    }

    /// Re-evaluates `open` versus `merged` and the alignment after a pass change (S1).
    fn evaluate(&mut self) {
        if !self.is_active() {
            return;
        }
        if self.options.mode == Mode::Simplex {
            self.alignment = AlignmentRecord::with_state(AlignmentState::NotNeeded);
            self.state = if self.passes.pass1.state == PassState::Complete {
                SessionState::Merged
            } else {
                SessionState::Open
            };
            return;
        }
        let both = self.passes.pass1.state == PassState::Complete
            && self
                .passes
                .pass2
                .as_ref()
                .is_some_and(|p| p.state == PassState::Complete);
        let (nf, nb) = (self.n_front(), self.n_back());
        if self.alignment.state == AlignmentState::Resolved {
            // A stored alignment stays valid unless both passes are complete and
            // the counts make it invalid (cannot happen without a restart, which
            // clears it, but stay safe).
            if both
                && self
                    .current_alignment()
                    .and_then(|a| a.validate(nf, nb).ok())
                    .is_none()
            {
                self.alignment = AlignmentRecord::with_state(AlignmentState::Unresolved);
                self.state = SessionState::Open;
            } else {
                self.state = SessionState::Merged;
            }
            return;
        }
        if both {
            if nf == nb {
                self.alignment = AlignmentRecord::with_state(AlignmentState::NotNeeded);
                self.state = SessionState::Merged;
            } else {
                self.alignment = AlignmentRecord::with_state(AlignmentState::Unresolved);
                self.state = SessionState::Open;
            }
        } else {
            self.alignment = AlignmentRecord::with_state(AlignmentState::Pending);
            self.state = SessionState::Open;
        }
    }

    // ---- resolve (S2), trailing blank ---------------------------------------

    /// Stores an alignment (S2, Appendix A.6). Valid in `open` and `merged`.
    ///
    /// # Errors
    /// [`Error::SessionState`] if the session is not active, is simplex, or the
    /// passes are not in a state that allows the chosen resolution;
    /// [`Error::Usage`] for an invalid set.
    pub fn resolve(&mut self, resolution: &Resolution, now: OffsetDateTime) -> Result<()> {
        if !self.is_active() {
            return Err(state_err("the session was already uploaded"));
        }
        if self.has_running_pass() {
            return Err(Error::SessionBusy);
        }
        let Some(pass2) = self.passes.pass2.as_ref() else {
            return Err(state_err("a simplex session needs no alignment"));
        };
        if self.passes.pass1.state != PassState::Complete {
            return Err(state_err("pass 1 is not complete"));
        }
        let (nf, nb) = (self.n_front(), pass2.pages.len());
        let (alignment, source) = match resolution {
            Resolution::NoBack => {
                if nb != 0 || pass2.state == PassState::Complete {
                    return Err(state_err(
                        "--no-back is only valid while pass 2 holds no pages",
                    ));
                }
                (Alignment::no_back(nf), AlignmentSource::User)
            }
            other => {
                if pass2.state != PassState::Complete {
                    return Err(state_err(
                        "pass 2 is not complete; run it, or use --no-back",
                    ));
                }
                if nf == nb {
                    return Err(state_err(
                        "front and back counts are equal; nothing to resolve",
                    ));
                }
                match other {
                    Resolution::AcceptDefault => (
                        Alignment::default_for(nf, nb),
                        AlignmentSource::DefaultConfirmed,
                    ),
                    Resolution::MissingBack(s) => (
                        Alignment::from_user_set(true, s.clone()),
                        AlignmentSource::User,
                    ),
                    Resolution::UnpairedBack(s) => (
                        Alignment::from_user_set(false, s.clone()),
                        AlignmentSource::User,
                    ),
                    Resolution::NoBack => unreachable!("handled above"),
                }
            }
        };
        alignment.validate(nf, nb)?;
        self.alignment = AlignmentRecord {
            state: AlignmentState::Resolved,
            source: Some(source),
            missing_back: alignment.missing_back().to_vec(),
            unpaired_back: alignment.unpaired_back().to_vec(),
        };
        self.state = SessionState::Merged;
        self.trailing_blank.decision = None;
        self.touch(now);
        Ok(())
    }

    /// Stores the decision for a flagged trailing blank back (Appendix A.7).
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the session is `merged`.
    pub fn set_trailing_blank_decision(
        &mut self,
        decision: TrailingDecision,
        now: OffsetDateTime,
    ) -> Result<()> {
        if self.state != SessionState::Merged {
            return Err(state_err("the alignment must be resolved first"));
        }
        self.trailing_blank.decision = Some(decision);
        self.touch(now);
        Ok(())
    }

    /// The alignment to use for interleaving, if one is stored or not needed.
    pub fn current_alignment(&self) -> Option<Alignment> {
        match self.alignment.state {
            AlignmentState::NotNeeded => Some(if self.options.mode == Mode::Simplex {
                Alignment::no_back(self.n_front())
            } else {
                Alignment::Equal
            }),
            AlignmentState::Resolved => Some(if !self.alignment.missing_back.is_empty() {
                Alignment::MissingBack(self.alignment.missing_back.clone())
            } else if !self.alignment.unpaired_back.is_empty() {
                Alignment::UnpairedBack(self.alignment.unpaired_back.clone())
            } else {
                Alignment::Equal
            }),
            AlignmentState::Pending | AlignmentState::Unresolved => None,
        }
    }

    // ---- upload transitions (S4, S5, S6) -------------------------------------

    /// `merged` to `uploaded` (S4).
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the session is `merged`.
    pub fn mark_uploaded(
        &mut self,
        server: &str,
        task_id: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        if self.state != SessionState::Merged {
            return Err(state_err("only a merged session can be uploaded"));
        }
        self.upload = Some(Upload {
            server: server.to_string(),
            task_id: task_id.to_string(),
            uploaded_at: whole_seconds(now),
        });
        self.state = SessionState::Uploaded;
        self.last_error = None;
        self.touch(now);
        Ok(())
    }

    /// `uploaded` to `confirmed` (S5); the caller then purges the session.
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the session is `uploaded`.
    pub fn mark_confirmed(&mut self, now: OffsetDateTime) -> Result<()> {
        if self.state != SessionState::Uploaded {
            return Err(state_err("only an uploaded session can be confirmed"));
        }
        self.state = SessionState::Confirmed;
        self.touch(now);
        Ok(())
    }

    /// `uploaded` to `merged` after a task `FAILURE` (S6), recording the error.
    ///
    /// # Errors
    /// [`Error::SessionState`] unless the session is `uploaded`.
    pub fn mark_upload_failed(&mut self, code: ExitCode, now: OffsetDateTime) -> Result<()> {
        if self.state != SessionState::Uploaded {
            return Err(state_err("only an uploaded session can fail"));
        }
        self.state = SessionState::Merged;
        self.upload = None;
        self.record_error(code, now);
        Ok(())
    }

    /// Records `last_error` (code string and number only).
    pub fn record_error(&mut self, code: ExitCode, now: OffsetDateTime) {
        self.last_error = Some(LastError {
            code: code.code_str().to_string(),
            exit_code: code.as_u8(),
            at: whole_seconds(now),
        });
        self.touch(now);
    }

    // ---- layout ---------------------------------------------------------------

    fn page_for(&self, slot: &Slot) -> &PageRecord {
        let pass = if slot.page.side == Side::Front {
            &self.passes.pass1
        } else {
            self.passes.pass2.as_ref().unwrap_or(&self.passes.pass1)
        };
        &pass.pages[slot.page.index]
    }

    /// The final page order for `export` and `send` (spec 5, Appendix A.7).
    ///
    /// Checks, in this order: the session state, the alignment (exit 20), the
    /// trailing-blank decision (exit 21). Pages deleted by the user and a dropped
    /// trailing blank are returned with `omitted` set, so labels stay stable.
    ///
    /// # Errors
    /// [`Error::PageMismatch`], [`Error::AnomalyBlocksSend`] or
    /// [`Error::SessionState`].
    pub fn layout(&self) -> Result<Vec<LayoutEntry>> {
        match self.state {
            SessionState::Merged => {}
            SessionState::Open => {
                return if self.alignment.state == AlignmentState::Unresolved {
                    Err(Error::PageMismatch {
                        n_front: self.n_front(),
                        n_back: self.n_back(),
                    })
                } else {
                    Err(state_err(
                        "the session is not complete; run pass 2 or use `session resolve --no-back`",
                    ))
                };
            }
            SessionState::Uploaded | SessionState::Confirmed => {
                return Err(state_err("the session was already uploaded"));
            }
        }
        let alignment = self
            .current_alignment()
            .ok_or_else(|| state_err("no alignment stored"))?;
        let slots = interleave(
            self.n_front(),
            self.n_back(),
            self.options.reverse_back_order,
            self.options.rotate_back_180,
            &alignment,
        )?;

        // Trailing-blank candidate: the last page, if it is the back of a paired
        // sheet and flagged blank (Appendix A.7).
        let candidate = slots.last().filter(|s| {
            s.page.side == Side::Back && s.paired && self.page_for(s).blank == Some(true)
        });
        let drop_trailing = match candidate {
            None => false,
            Some(_) => match (
                self.trailing_blank.decision,
                self.options.trailing_blank_back,
            ) {
                (Some(TrailingDecision::Keep), _) | (None, TrailingBlankPolicy::Keep) => false,
                (Some(TrailingDecision::Drop), _) | (None, TrailingBlankPolicy::Drop) => true,
                (None, TrailingBlankPolicy::Ask) => {
                    return Err(Error::AnomalyBlocksSend(
                        "run `session resolve --trailing-blank keep|drop`".to_string(),
                    ));
                }
            },
        };

        let last_index = slots.len().checked_sub(1);
        let mut out = Vec::with_capacity(slots.len());
        for (i, slot) in slots.iter().enumerate() {
            let page = self.page_for(slot);
            let pass_dir = if slot.page.side == Side::Front {
                PassNo::One
            } else {
                PassNo::Two
            }
            .dir_name();
            let omitted = if page.deleted {
                Some(Omitted::Deleted)
            } else if drop_trailing && Some(i) == last_index {
                Some(Omitted::TrailingBlank)
            } else {
                None
            };
            let side = if slot.page.side == Side::Front {
                "front"
            } else {
                "back"
            };
            let suffix = match omitted {
                Some(Omitted::TrailingBlank) => " (blank, dropped)",
                Some(Omitted::Deleted) => " (deleted)",
                None => "",
            };
            let auto = if slot.rotate_180 { 180 } else { 0 };
            out.push(LayoutEntry {
                slot: *slot,
                label: format!("Sheet {} \u{2013} {side}{suffix}", slot.sheet),
                file: format!("{pass_dir}/{}", page.file),
                width_px: page.width_px,
                height_px: page.height_px,
                rotation: (auto + page.user_rotation) % 360,
                blank: page.blank == Some(true),
                omitted,
            });
        }
        Ok(out)
    }

    // ---- views ------------------------------------------------------------------

    /// The session object of the JSON contract (Appendix A.8).
    pub fn view(&self, ttl_hours: u32) -> SessionView {
        let layout = self.layout();
        let trailing_pending = matches!(layout, Err(Error::AnomalyBlocksSend(_)));
        let output_pages = layout
            .as_ref()
            .ok()
            .map(|l| l.iter().filter(|e| e.omitted.is_none()).count());
        let mut flags = Vec::new();
        let any_blank = [Some(&self.passes.pass1), self.passes.pass2.as_ref()]
            .into_iter()
            .flatten()
            .flat_map(|p| p.pages.iter())
            .any(|p| p.blank == Some(true) && !p.deleted);
        if any_blank {
            flags.push("blank_pages");
        }
        if trailing_pending {
            flags.push("trailing_blank_pending");
        }
        if !self.alignment.unpaired_back.is_empty() {
            flags.push("surplus_back");
        }
        let view_pass = |p: &PassRecord| PassView {
            state: p.state,
            pages: p.pages.len(),
        };
        SessionView {
            id: self.id.clone(),
            state: self.state,
            mode: self.options.mode,
            profile_slug: self.options.profile_slug.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            expires_at: self.updated_at + time::Duration::hours(i64::from(ttl_hours)),
            pass1: view_pass(&self.passes.pass1),
            pass2: self.passes.pass2.as_ref().map(view_pass),
            pages_front: self.n_front(),
            pages_back: self.n_back(),
            alignment: self.alignment.clone(),
            output_pages,
            flags,
            next_action: self.next_action(trailing_pending),
        }
    }

    fn next_action(&self, trailing_pending: bool) -> NextAction {
        match self.state {
            SessionState::Uploaded => NextAction::CheckUpload,
            SessionState::Confirmed => NextAction::None,
            SessionState::Merged if trailing_pending => NextAction::ResolveTrailingBlank,
            SessionState::Merged => NextAction::ExportOrSend,
            SessionState::Open => {
                if self.has_running_pass() {
                    NextAction::Wait
                } else if self.passes.pass1.state != PassState::Complete {
                    NextAction::RunPass1
                } else if self.alignment.state == AlignmentState::Unresolved {
                    NextAction::ResolveAlignment
                } else {
                    NextAction::RunPass2
                }
            }
        }
    }

    /// Verifies the invariants a stored manifest must satisfy.
    ///
    /// # Errors
    /// A description of the first violated invariant.
    pub fn check_invariants(&self) -> std::result::Result<(), String> {
        if self.manifest_version != MANIFEST_VERSION {
            return Err(format!(
                "unsupported manifest_version {}",
                self.manifest_version
            ));
        }
        if self.options.mode == Mode::Simplex && self.passes.pass2.is_some() {
            return Err("simplex session with pass 2".into());
        }
        if self.options.mode == Mode::Duplex && self.passes.pass2.is_none() {
            return Err("duplex session without pass 2".into());
        }
        for (no, rec) in [
            (PassNo::One, Some(&self.passes.pass1)),
            (PassNo::Two, self.passes.pass2.as_ref()),
        ]
        .into_iter()
        .filter_map(|(n, r)| r.map(|r| (n, r)))
        {
            if rec.state == PassState::Complete && rec.pages.is_empty() {
                return Err(format!("pass {} complete without pages", no.number()));
            }
            if rec.state == PassState::Pending && !rec.pages.is_empty() {
                return Err(format!("pass {} pending with pages", no.number()));
            }
            if rec
                .pages
                .iter()
                .any(|p| ![0, 90, 180, 270].contains(&p.user_rotation))
            {
                return Err("invalid user_rotation".into());
            }
        }
        if self.state == SessionState::Merged {
            let ok = match self.alignment.state {
                AlignmentState::NotNeeded | AlignmentState::Resolved => true,
                AlignmentState::Pending | AlignmentState::Unresolved => false,
            };
            if !ok {
                return Err("merged session without a usable alignment".into());
            }
        }
        if self.state == SessionState::Open
            && self.alignment.state == AlignmentState::Resolved
            && self.has_running_pass()
        {
            return Err("open session with resolved alignment while a pass runs".into());
        }
        if self.state == SessionState::Uploaded && self.upload.is_none() {
            return Err("uploaded session without upload record".into());
        }
        if self.has_running_pass() && self.state != SessionState::Open {
            return Err("a running pass in a session that is not open".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ColorMode, Mode, PaperSize, TrailingBlankPolicy};
    use proptest::prelude::*;

    fn t(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
    }

    pub(crate) fn options(mode: Mode) -> Options {
        Options {
            profile_slug: "p".into(),
            mode,
            scanner: None,
            resolution_dpi: 300,
            color_mode: ColorMode::Greyscale,
            reverse_back_order: true,
            rotate_back_180: false,
            blank_threshold: 0.005,
            paper_size: PaperSize::AdfMax,
            bw_threshold: 128,
            trailing_blank_back: TrailingBlankPolicy::Ask,
        }
    }

    fn page(n: usize, blank: bool) -> PageRecord {
        PageRecord {
            file: format!("{n:04}.jpg"),
            bytes: 10,
            width_px: 2480,
            height_px: 3508,
            blank: Some(blank),
            ink_fraction: Some(if blank { 0.0 } else { 0.1 }),
            user_rotation: 0,
            deleted: false,
        }
    }

    fn run_pass(m: &mut Manifest, pass: PassNo, n: usize, blanks: &[usize]) {
        m.begin_pass(pass, false, t(0)).unwrap();
        for i in 0..n {
            m.add_page(
                pass,
                page(i + 1, blanks.contains(&i)),
                &Limits::default(),
                t(1),
            )
            .unwrap();
        }
        m.finish_pass(pass, t(2)).unwrap();
    }

    fn duplex(nf: usize, nb: usize) -> Manifest {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, nf, &[]);
        run_pass(&mut m, PassNo::Two, nb, &[]);
        m
    }

    fn labels(l: &[LayoutEntry]) -> Vec<String> {
        l.iter()
            .filter(|e| e.omitted.is_none())
            .map(|e| {
                format!(
                    "{}{}",
                    if e.slot.page.side == Side::Front {
                        'F'
                    } else {
                        'B'
                    },
                    e.slot.page.index + 1
                )
            })
            .collect()
    }

    #[test]
    fn equal_counts_merge_automatically() {
        let m = duplex(5, 5);
        assert_eq!(m.state, SessionState::Merged);
        assert_eq!(m.alignment.state, AlignmentState::NotNeeded);
        assert_eq!(
            labels(&m.layout().unwrap()).join(" "),
            "F1 B5 F2 B4 F3 B3 F4 B2 F5 B1"
        );
        m.check_invariants().unwrap();
    }

    /// AC-2 and AC-11: blocked until confirmed, then the 9-page order.
    #[test]
    fn ac2_mismatch_blocks_until_default_is_confirmed() {
        let mut m = duplex(5, 4);
        assert_eq!(m.state, SessionState::Open);
        assert_eq!(m.alignment.state, AlignmentState::Unresolved);
        let err = m.layout().unwrap_err();
        assert!(matches!(
            err,
            Error::PageMismatch {
                n_front: 5,
                n_back: 4
            }
        ));
        assert_eq!(err.exit_code().as_u8(), 20);
        assert_eq!(m.view(24).next_action, NextAction::ResolveAlignment);
        m.resolve(&Resolution::AcceptDefault, t(3)).unwrap();
        assert_eq!(m.state, SessionState::Merged);
        assert_eq!(m.alignment.source, Some(AlignmentSource::DefaultConfirmed));
        assert_eq!(
            labels(&m.layout().unwrap()).join(" "),
            "F1 B4 F2 B3 F3 B2 F4 B1 F5"
        );
    }

    #[test]
    fn ac15_user_set() {
        let mut m = duplex(5, 4);
        m.resolve(&Resolution::MissingBack(vec![2]), t(3)).unwrap();
        assert_eq!(m.alignment.source, Some(AlignmentSource::User));
        assert_eq!(
            labels(&m.layout().unwrap()).join(" "),
            "F1 B4 F2 F3 B3 F4 B2 F5 B1"
        );
    }

    #[test]
    fn ac16_surplus_back_is_kept_and_never_dropped() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, 3, &[]);
        // The surplus back is B1 (index 0), flagged blank, and policy is `drop`.
        m.options.trailing_blank_back = TrailingBlankPolicy::Drop;
        run_pass(&mut m, PassNo::Two, 4, &[0]);
        m.resolve(&Resolution::AcceptDefault, t(3)).unwrap();
        let l = m.layout().unwrap();
        assert_eq!(labels(&l).join(" "), "F1 B4 F2 B3 F3 B2 B1");
        assert!(
            l.iter().all(|e| e.omitted.is_none()),
            "surplus back must stay"
        );
        assert!(m.view(24).flags.contains(&"surplus_back"));
    }

    /// AC-17 / DR-03: pass 2 on an empty feeder, then --no-back, then export.
    #[test]
    fn ac17_no_back_path() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, 3, &[]);
        assert_eq!(m.state, SessionState::Open);
        // Pass 2 starts, the feeder is empty (exit 11): back to pending.
        m.begin_pass(PassNo::Two, false, t(4)).unwrap();
        m.abort_pass_before_first_page(PassNo::Two, t(5)).unwrap();
        assert_eq!(m.passes.pass2.as_ref().unwrap().state, PassState::Pending);
        assert_eq!(m.state, SessionState::Open);
        assert_eq!(m.view(24).next_action, NextAction::RunPass2);
        // Not yet exportable.
        assert_eq!(m.layout().unwrap_err().exit_code(), ExitCode::SessionState);
        m.resolve(&Resolution::NoBack, t(6)).unwrap();
        assert_eq!(m.state, SessionState::Merged);
        assert_eq!(labels(&m.layout().unwrap()).join(" "), "F1 F2 F3");
        assert_eq!(m.view(24).output_pages, Some(3));
        // Pass 2 later is a restart (S3): back to open, alignment cleared.
        m.begin_pass(PassNo::Two, false, t(7)).unwrap();
        assert_eq!(m.state, SessionState::Open);
        assert_eq!(m.alignment.state, AlignmentState::Pending);
    }

    #[test]
    fn no_back_is_refused_when_pass_two_has_pages() {
        let mut m = duplex(3, 2);
        assert!(m.resolve(&Resolution::NoBack, t(3)).is_err());
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        assert!(
            m.resolve(&Resolution::NoBack, t(1)).is_err(),
            "pass 1 not complete"
        );
    }

    #[test]
    fn resolve_rejects_bad_requests() {
        let mut m = duplex(5, 5);
        assert_eq!(
            m.resolve(&Resolution::AcceptDefault, t(3))
                .unwrap_err()
                .exit_code(),
            ExitCode::SessionState
        );
        let mut m = duplex(5, 4);
        assert_eq!(
            m.resolve(&Resolution::MissingBack(vec![9]), t(3))
                .unwrap_err()
                .exit_code(),
            ExitCode::Usage
        );
        assert_eq!(
            m.resolve(&Resolution::MissingBack(vec![1, 2]), t(3))
                .unwrap_err()
                .exit_code(),
            ExitCode::Usage
        );
        assert_eq!(
            m.resolve(&Resolution::UnpairedBack(vec![1]), t(3))
                .unwrap_err()
                .exit_code(),
            ExitCode::Usage
        );
        assert_eq!(
            m.state,
            SessionState::Open,
            "failed resolve changes nothing"
        );
        let mut s = Manifest::new(SessionId::generate().unwrap(), options(Mode::Simplex), t(0));
        run_pass(&mut s, PassNo::One, 2, &[]);
        assert!(s.resolve(&Resolution::AcceptDefault, t(3)).is_err());
    }

    #[test]
    fn simplex_merges_after_pass_one() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Simplex), t(0));
        assert!(m.passes.pass2.is_none());
        assert_eq!(
            m.begin_pass(PassNo::Two, false, t(1))
                .unwrap_err()
                .exit_code(),
            ExitCode::SessionState
        );
        run_pass(&mut m, PassNo::One, 2, &[]);
        assert_eq!(m.state, SessionState::Merged);
        assert_eq!(labels(&m.layout().unwrap()).join(" "), "F1 F2");
        m.check_invariants().unwrap();
    }

    #[test]
    fn restart_rules() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        assert_eq!(
            m.begin_pass(PassNo::Two, false, t(0))
                .unwrap_err()
                .exit_code(),
            ExitCode::SessionState
        );
        m.begin_pass(PassNo::One, false, t(1)).unwrap();
        assert_eq!(
            m.begin_pass(PassNo::One, true, t(1))
                .unwrap_err()
                .exit_code(),
            ExitCode::SessionBusy
        );
        m.add_page(PassNo::One, page(1, false), &Limits::default(), t(2))
            .unwrap();
        m.interrupt_pass(PassNo::One, t(3)).unwrap();
        // Interrupted restarts without a flag and reports that pages are discarded.
        assert!(m.begin_pass(PassNo::One, false, t(4)).unwrap());
        assert_eq!(m.n_front(), 0);
        m.add_page(PassNo::One, page(1, false), &Limits::default(), t(5))
            .unwrap();
        m.finish_pass(PassNo::One, t(6)).unwrap();
        // Complete needs --force.
        assert_eq!(
            m.begin_pass(PassNo::One, false, t(7))
                .unwrap_err()
                .exit_code(),
            ExitCode::SessionState
        );
        assert!(m.begin_pass(PassNo::One, true, t(7)).unwrap());
    }

    /// AC-3: an interrupted pass 2 keeps pass 1 and can be repeated.
    #[test]
    fn ac3_interrupted_pass_two_keeps_pass_one() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, 5, &[]);
        m.begin_pass(PassNo::Two, false, t(3)).unwrap();
        m.add_page(PassNo::Two, page(1, false), &Limits::default(), t(4))
            .unwrap();
        m.interrupt_pass(PassNo::Two, t(5)).unwrap();
        assert_eq!(m.n_front(), 5);
        assert_eq!(m.passes.pass1.state, PassState::Complete);
        assert_eq!(m.state, SessionState::Open);
        run_pass_again(&mut m);
        assert_eq!(m.state, SessionState::Merged);
    }

    fn run_pass_again(m: &mut Manifest) {
        m.begin_pass(PassNo::Two, false, t(6)).unwrap();
        for i in 0..5 {
            m.add_page(PassNo::Two, page(i + 1, false), &Limits::default(), t(7))
                .unwrap();
        }
        m.finish_pass(PassNo::Two, t(8)).unwrap();
    }

    #[test]
    fn restarting_pass_one_clears_the_alignment_and_reopens() {
        let mut m = duplex(5, 4);
        m.resolve(&Resolution::AcceptDefault, t(3)).unwrap();
        m.set_trailing_blank_decision(TrailingDecision::Keep, t(3))
            .unwrap();
        m.begin_pass(PassNo::One, true, t(4)).unwrap();
        assert_eq!(m.state, SessionState::Open);
        assert_eq!(m.alignment.state, AlignmentState::Pending);
        assert_eq!(m.trailing_blank.decision, None);
        m.check_invariants().unwrap();
    }

    #[test]
    fn trailing_blank_policy_ask_keep_drop() {
        // Equal counts, 2 sheets; B1 (index 0) is the back of the last sheet 2.
        let build = |policy| {
            let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
            m.options.trailing_blank_back = policy;
            run_pass(&mut m, PassNo::One, 2, &[]);
            run_pass(&mut m, PassNo::Two, 2, &[0]);
            m
        };
        // ask: blocked with exit 21 until a decision is stored.
        let mut m = build(TrailingBlankPolicy::Ask);
        let e = m.layout().unwrap_err();
        assert_eq!(e.exit_code(), ExitCode::AnomalyBlocksSend);
        assert!(m.view(24).flags.contains(&"trailing_blank_pending"));
        assert_eq!(m.view(24).next_action, NextAction::ResolveTrailingBlank);
        m.set_trailing_blank_decision(TrailingDecision::Drop, t(3))
            .unwrap();
        let l = m.layout().unwrap();
        assert_eq!(l.last().unwrap().omitted, Some(Omitted::TrailingBlank));
        assert_eq!(
            l.last().unwrap().label,
            "Sheet 2 \u{2013} back (blank, dropped)"
        );
        assert_eq!(m.view(24).output_pages, Some(3));
        m.set_trailing_blank_decision(TrailingDecision::Keep, t(4))
            .unwrap();
        assert!(m.layout().unwrap().iter().all(|e| e.omitted.is_none()));
        // keep and drop need no decision.
        assert!(
            build(TrailingBlankPolicy::Keep)
                .layout()
                .unwrap()
                .iter()
                .all(|e| e.omitted.is_none())
        );
        assert_eq!(
            build(TrailingBlankPolicy::Drop)
                .layout()
                .unwrap()
                .last()
                .unwrap()
                .omitted,
            Some(Omitted::TrailingBlank)
        );
    }

    #[test]
    fn trailing_blank_only_applies_to_a_paired_last_sheet() {
        // 5 fronts / 4 backs default: sheet 5 has no back, so even a blank flagged
        // B1 (the back of sheet 4) is not "trailing"; policy ask does not block.
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, 5, &[]);
        run_pass(&mut m, PassNo::Two, 4, &[0]);
        m.resolve(&Resolution::AcceptDefault, t(3)).unwrap();
        assert!(m.layout().is_ok());
    }

    #[test]
    fn mismatch_takes_precedence_over_anomaly() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        run_pass(&mut m, PassNo::One, 3, &[]);
        run_pass(&mut m, PassNo::Two, 2, &[0]);
        assert_eq!(m.layout().unwrap_err().exit_code(), ExitCode::PageMismatch);
    }

    #[test]
    fn deleted_pages_are_omitted_but_keep_their_label() {
        let mut m = duplex(2, 2);
        m.passes.pass1.pages[0].deleted = true;
        let l = m.layout().unwrap();
        assert_eq!(l[0].omitted, Some(Omitted::Deleted));
        assert_eq!(l[0].label, "Sheet 1 \u{2013} front (deleted)");
        assert_eq!(l[1].label, "Sheet 1 \u{2013} back");
    }

    #[test]
    fn rotation_adds_automatic_and_user_rotation() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Duplex), t(0));
        m.options.rotate_back_180 = true;
        run_pass(&mut m, PassNo::One, 1, &[]);
        run_pass(&mut m, PassNo::Two, 1, &[]);
        m.passes.pass2.as_mut().unwrap().pages[0].user_rotation = 90;
        let l = m.layout().unwrap();
        assert_eq!(l[0].rotation, 0);
        assert_eq!(l[1].rotation, 270);
        assert_eq!(l[1].file, "pass2/0001.jpg");
    }

    #[test]
    fn upload_lifecycle() {
        let mut m = duplex(2, 2);
        assert!(m.mark_confirmed(t(5)).is_err());
        m.mark_uploaded("home", "task-1", t(5)).unwrap();
        assert_eq!(m.state, SessionState::Uploaded);
        assert!(!m.is_active());
        assert_eq!(m.view(24).next_action, NextAction::CheckUpload);
        assert!(m.layout().is_err());
        assert!(m.begin_pass(PassNo::One, true, t(6)).is_err());
        assert!(m.resolve(&Resolution::AcceptDefault, t(6)).is_err());
        m.mark_upload_failed(ExitCode::TaskFailed, t(7)).unwrap();
        assert_eq!(m.state, SessionState::Merged);
        assert_eq!(m.last_error.as_ref().unwrap().exit_code, 35);
        assert!(m.upload.is_none());
        m.mark_uploaded("home", "task-2", t(8)).unwrap();
        m.mark_confirmed(t(9)).unwrap();
        assert_eq!(m.state, SessionState::Confirmed);
    }

    #[test]
    fn page_limit_is_enforced() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Simplex), t(0));
        let limits = Limits {
            max_pages_per_pass: 2,
            ..Limits::default()
        };
        m.begin_pass(PassNo::One, false, t(0)).unwrap();
        m.add_page(PassNo::One, page(1, false), &limits, t(1))
            .unwrap();
        m.add_page(PassNo::One, page(2, false), &limits, t(1))
            .unwrap();
        let e = m
            .add_page(PassNo::One, page(3, false), &limits, t(1))
            .unwrap_err();
        assert_eq!(e.exit_code(), ExitCode::ScannerProtocol);
    }

    #[test]
    fn empty_pass_cannot_complete() {
        let mut m = Manifest::new(SessionId::generate().unwrap(), options(Mode::Simplex), t(0));
        m.begin_pass(PassNo::One, false, t(0)).unwrap();
        assert!(m.finish_pass(PassNo::One, t(1)).is_err());
        m.abort_pass_before_first_page(PassNo::One, t(1)).unwrap();
        assert!(m.abort_pass_before_first_page(PassNo::One, t(2)).is_err());
    }

    #[test]
    fn ttl_expiry() {
        let m = duplex(1, 1);
        let updated = m.updated_at;
        assert!(!m.is_expired(updated + time::Duration::hours(24), 24));
        assert!(m.is_expired(
            updated + time::Duration::hours(24) + time::Duration::seconds(1),
            24
        ));
        assert_eq!(m.view(24).expires_at, updated + time::Duration::hours(24));
    }

    #[test]
    fn json_round_trip_and_field_names() {
        let m = duplex(3, 2);
        let json = serde_json::to_string_pretty(&m).unwrap();
        for key in [
            "manifest_version",
            "created_at",
            "options",
            "passes",
            "pass1",
            "pass2",
            "alignment",
            "trailing_blank",
            "upload",
            "last_error",
            "user_rotation",
            "ink_fraction",
        ] {
            assert!(json.contains(&format!("\"{key}\"")), "{key}");
        }
        assert!(json.contains("\"state\": \"open\""));
        assert!(json.contains("\"state\": \"unresolved\""));
        let back: Manifest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
        let s = Manifest::new(SessionId::generate().unwrap(), options(Mode::Simplex), t(0));
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains("\"pass2\":null")
        );
    }

    #[derive(Debug, Clone)]
    enum Op {
        Begin(PassNo, bool),
        Add(PassNo),
        Finish(PassNo),
        Interrupt(PassNo),
        Abort(PassNo),
        Resolve(u8),
        Decide(bool),
        Upload,
        Fail,
        Confirm,
    }

    fn arb_op() -> impl Strategy<Value = Op> {
        let pass = prop_oneof![Just(PassNo::One), Just(PassNo::Two)];
        prop_oneof![
            (pass.clone(), any::<bool>()).prop_map(|(p, f)| Op::Begin(p, f)),
            pass.clone().prop_map(Op::Add),
            pass.clone().prop_map(Op::Finish),
            pass.clone().prop_map(Op::Interrupt),
            pass.prop_map(Op::Abort),
            (0u8..4).prop_map(Op::Resolve),
            any::<bool>().prop_map(Op::Decide),
            Just(Op::Upload),
            Just(Op::Fail),
            Just(Op::Confirm),
        ]
    }

    proptest! {
        /// Random command sequences never panic, never break the invariants and a
        /// failed operation never changes the manifest.
        #[test]
        fn random_sequences_keep_invariants(
            simplex in any::<bool>(),
            ops in proptest::collection::vec(arb_op(), 0..60),
        ) {
            let mode = if simplex { Mode::Simplex } else { Mode::Duplex };
            let mut m = Manifest::new(SessionId::generate().unwrap(), options(mode), t(0));
            let mut n = 0usize;
            for (i, op) in ops.into_iter().enumerate() {
                let now = t(i as i64 + 1);
                let before = m.clone();
                n += 1;
                let result: Result<()> = match op {
                    Op::Begin(p, f) => m.begin_pass(p, f, now).map(|_| ()),
                    Op::Add(p) => m.add_page(p, page(n, n % 7 == 0), &Limits::default(), now),
                    Op::Finish(p) => m.finish_pass(p, now),
                    Op::Interrupt(p) => m.interrupt_pass(p, now),
                    Op::Abort(p) => m.abort_pass_before_first_page(p, now),
                    Op::Resolve(k) => {
                        let r = match k {
                            0 => Resolution::AcceptDefault,
                            1 => Resolution::NoBack,
                            2 => Resolution::MissingBack(vec![1]),
                            _ => Resolution::UnpairedBack(vec![1]),
                        };
                        m.resolve(&r, now)
                    }
                    Op::Decide(keep) => m.set_trailing_blank_decision(
                        if keep { TrailingDecision::Keep } else { TrailingDecision::Drop }, now),
                    Op::Upload => m.mark_uploaded("s", "t", now),
                    Op::Fail => m.mark_upload_failed(ExitCode::TaskFailed, now),
                    Op::Confirm => m.mark_confirmed(now),
                };
                if result.is_err() {
                    prop_assert_eq!(&m, &before, "failed operation changed the manifest");
                }
                prop_assert!(m.check_invariants().is_ok(), "{:?}", m.check_invariants());
                // layout() is total: it returns Ok or one of the documented errors.
                if let Err(e) = m.layout() {
                    prop_assert!(matches!(e.exit_code(), ExitCode::PageMismatch | ExitCode::AnomalyBlocksSend | ExitCode::SessionState | ExitCode::Usage));
                }
                let _ = m.view(24);
            }
        }
    }
}
