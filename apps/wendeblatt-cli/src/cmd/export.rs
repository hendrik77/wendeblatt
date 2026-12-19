//! `export -o file.pdf`.

use serde_json::json;
use wendeblatt_core::pdf::export_session_pdf;
use wendeblatt_core::session::Selection;

use crate::app::{App, now};
use crate::cli::ExportArgs;
use crate::error::{CliError, CliResult};

pub(crate) fn run(app: &App, args: &ExportArgs) -> CliResult<()> {
    let id = app
        .store
        .select(Selection::Active, args.session.session.as_ref())?;
    // Building the PDF reads the session; hold the lock so no pass or resolve
    // changes it meanwhile (A.4).
    let guard = app.store.open_locked(&id, now())?;
    let output = std::path::absolute(&args.output)
        .map_err(|e| CliError::usage(format!("invalid output path: {e}")))?;
    let summary = export_session_pdf(
        guard.dir(),
        guard.manifest(),
        &app.config.limits,
        &output,
        true,
        args.force,
    )?;
    app.out.success(
        json!({
            "session_id": id.to_string(),
            "output": output.display().to_string(),
            "pages": summary.pages,
            "bytes": summary.bytes,
        }),
        &format!(
            "Wrote {} page(s), {} bytes to {}",
            summary.pages,
            summary.bytes,
            output.display()
        ),
    );
    Ok(())
}
