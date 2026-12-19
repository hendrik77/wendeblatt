//! Session objects (Appendix A.8) and their human rendering with next-step hints.

use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use wendeblatt_core::session::{AlignmentState, Manifest, NextAction, SessionState, SessionView};

/// The JSON session object.
pub(crate) fn session_json(manifest: &Manifest, ttl_hours: u32) -> Value {
    serde_json::to_value(manifest.view(ttl_hours)).unwrap_or(Value::Null)
}

fn ts(t: time::OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

fn state_word(s: SessionState) -> &'static str {
    match s {
        SessionState::Open => "open",
        SessionState::Merged => "merged",
        SessionState::Uploaded => "uploaded",
        SessionState::Confirmed => "confirmed",
    }
}

fn pass_word(p: wendeblatt_core::session::PassState) -> &'static str {
    use wendeblatt_core::session::PassState::{Complete, Interrupted, Pending, Running};
    match p {
        Pending => "pending",
        Running => "running",
        Complete => "complete",
        Interrupted => "interrupted",
    }
}

/// The `--session <id>` suffix for hints when the default would be ambiguous.
fn session_arg(id: &str, several_active: bool) -> String {
    if several_active {
        format!(" --session {id}")
    } else {
        String::new()
    }
}

/// The next step for a human, as a command line.
pub(crate) fn next_step(
    manifest: &Manifest,
    view: &SessionView,
    several_active: bool,
) -> Option<String> {
    let id = view.id.to_string();
    let arg = session_arg(&id, several_active);
    Some(match view.next_action {
        NextAction::RunPass1 => format!(
            "Start pass 1 again: wendeblatt scan start --profile {} --session {id}",
            view.profile_slug
        ),
        NextAction::RunPass2 => {
            let interrupted = manifest
                .passes
                .pass2
                .as_ref()
                .is_some_and(|p| p.state == wendeblatt_core::session::PassState::Interrupted);
            if interrupted {
                format!(
                    "Put the back sides in the feeder again and run: wendeblatt scan pass2{arg}"
                )
            } else {
                format!("Flip the stack and run: wendeblatt scan pass2{arg}")
            }
        }
        NextAction::Wait => {
            format!("A pass is running. Wait for it with: wendeblatt scan wait{arg}")
        }
        NextAction::ResolveAlignment => format!(
            "{} front and {} back pages: resolve with: wendeblatt session resolve{arg} \
             --accept-default (the last sheet has no back), or --missing-back <sheets>, \
             --unpaired-back <sheets>, --no-back",
            view.pages_front, view.pages_back
        ),
        NextAction::ResolveTrailingBlank => format!(
            "The last back page looks blank. Decide with: wendeblatt session resolve{arg} \
             --trailing-blank keep|drop"
        ),
        NextAction::ExportOrSend => {
            format!("Write the PDF with: wendeblatt export{arg} -o <file.pdf>")
        }
        NextAction::CheckUpload | NextAction::None => return None,
    })
}

/// Multi-line human summary of one session.
pub(crate) fn session_human(
    manifest: &Manifest,
    view: &SessionView,
    several_active: bool,
) -> String {
    let mut s = format!(
        "Session {} ({}, {}, profile {})\n",
        view.id,
        state_word(view.state),
        match view.mode {
            wendeblatt_core::config::Mode::Duplex => "duplex",
            wendeblatt_core::config::Mode::Simplex => "simplex",
        },
        view.profile_slug
    );
    s.push_str(&format!(
        "  pass 1: {}, {} page(s)\n",
        pass_word(view.pass1.state),
        view.pass1.pages
    ));
    if let Some(p2) = &view.pass2 {
        s.push_str(&format!(
            "  pass 2: {}, {} page(s)\n",
            pass_word(p2.state),
            p2.pages
        ));
    }
    match view.alignment.state {
        AlignmentState::Resolved => s.push_str(&format!(
            "  alignment: resolved ({})\n",
            match view.alignment.source {
                Some(wendeblatt_core::session::AlignmentSource::DefaultConfirmed) =>
                    "default confirmed",
                _ => "set by you",
            }
        )),
        AlignmentState::Unresolved => s.push_str("  alignment: page counts differ, not resolved\n"),
        AlignmentState::NotNeeded | AlignmentState::Pending => {}
    }
    if let Some(n) = view.output_pages {
        s.push_str(&format!("  output: {n} page(s)\n"));
    }
    if !view.flags.is_empty() {
        s.push_str(&format!("  flags: {}\n", view.flags.join(", ")));
    }
    s.push_str(&format!("  expires: {}\n", ts(view.expires_at)));
    if let Some(step) = next_step(manifest, view, several_active) {
        s.push_str(&format!("Next: {step}\n"));
    }
    s
}
