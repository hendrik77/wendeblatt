//! `profile list|show`.

use serde_json::{Value, json};
use wendeblatt_core::config::{ColorMode, Mode, ProfileConfig};

use crate::app::App;
use crate::cli::ProfileCommand;
use crate::error::{CliError, CliResult};

fn mode_word(m: Mode) -> &'static str {
    match m {
        Mode::Duplex => "duplex",
        Mode::Simplex => "simplex",
    }
}

fn color_word(c: ColorMode) -> &'static str {
    match c {
        ColorMode::Color => "color",
        ColorMode::Greyscale => "greyscale",
        ColorMode::Bw => "bw",
    }
}

fn summary(p: &ProfileConfig) -> Value {
    json!({
        "slug": p.slug,
        "display_name": p.display_name(),
        "mode": mode_word(p.mode),
        "resolution_dpi": p.resolution_dpi,
        "color_mode": color_word(p.color_mode),
        "scanner": p.scanner,
    })
}

pub(crate) fn run(app: &App, command: ProfileCommand) -> CliResult<()> {
    match command {
        ProfileCommand::List => {
            let profiles: Vec<Value> = app.config.profiles.iter().map(summary).collect();
            let mut human = String::new();
            if app.config.profiles.is_empty() {
                human.push_str(&format!(
                    "No profiles defined. Add [[profiles]] to {}\n",
                    app.paths.config.display()
                ));
            }
            for p in &app.config.profiles {
                human.push_str(&format!(
                    "{:<24} {} - {}, {} dpi, {}\n",
                    p.slug,
                    p.display_name(),
                    mode_word(p.mode),
                    p.resolution_dpi,
                    color_word(p.color_mode)
                ));
            }
            app.out.success(json!({ "profiles": profiles }), &human);
        }
        ProfileCommand::Show { slug } => {
            let p = app.config.profile(&slug).ok_or_else(|| {
                CliError::config(format!(
                    "unknown profile {slug:?}; see: wendeblatt profile list"
                ))
            })?;
            let mut value = serde_json::to_value(p)
                .map_err(|e| CliError::new(wendeblatt_core::ExitCode::Internal, e.to_string()))?;
            if let Some(map) = value.as_object_mut() {
                map.insert("display_name".into(), json!(p.display_name()));
            }
            let human = serde_json::to_string_pretty(&value).unwrap_or_default();
            app.out.success(json!({ "profile": value }), &human);
        }
    }
    Ok(())
}
