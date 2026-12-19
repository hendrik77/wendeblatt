//! Output: one JSON object on stdout with `--json` (spec 9.2), human text
//! otherwise. Errors go to stdout as the JSON envelope, or to stderr as text.
//! Writes ignore errors (a closed pipe must not panic).

use std::io::Write;

use serde_json::{Map, Value, json};

use crate::error::CliError;

/// The schema version of the JSON contract.
pub(crate) const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Out {
    pub json: bool,
}

/// Builds the success envelope: `schema_version`, `ok` and the command's fields.
pub(crate) fn success_object(fields: Value) -> Value {
    let mut map = Map::new();
    map.insert("schema_version".into(), json!(SCHEMA_VERSION));
    map.insert("ok".into(), json!(true));
    if let Value::Object(fields) = fields {
        map.extend(fields);
    }
    Value::Object(map)
}

/// Builds the failure envelope of spec 9.2.
pub(crate) fn error_object(err: &CliError) -> Value {
    let mut error = json!({
        "code": err.code.code_str(),
        "exit_code": err.code.as_u8(),
        "message": err.message,
    });
    if let (Some(details), Some(map)) = (&err.details, error.as_object_mut()) {
        map.insert("details".into(), details.clone());
    }
    json!({ "schema_version": SCHEMA_VERSION, "ok": false, "error": error })
}

fn print_line(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

impl Out {
    /// Prints a success: the JSON object, or `human` text.
    pub(crate) fn success(self, fields: Value, human: &str) {
        if self.json {
            print_line(&success_object(fields).to_string());
        } else if !human.is_empty() {
            print_line(human.trim_end());
        }
    }

    /// Prints a failure.
    pub(crate) fn failure(self, err: &CliError) {
        if self.json {
            print_line(&error_object(err).to_string());
        } else {
            let mut e = std::io::stderr().lock();
            let _ = writeln!(e, "wendeblatt: error: {}", err.message);
            if let Some(hint) = err.hint_text() {
                let _ = writeln!(e, "hint: {hint}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wendeblatt_core::ExitCode;

    #[test]
    fn envelopes_have_schema_version_and_ok() {
        let ok = success_object(json!({ "x": 1 }));
        assert_eq!(ok["schema_version"], 1);
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["x"], 1);
        let err =
            error_object(&CliError::new(ExitCode::AdfEmpty, "empty").with_details(json!({"a": 1})));
        assert_eq!(err["ok"], false);
        assert_eq!(err["error"]["code"], "adf_empty");
        assert_eq!(err["error"]["exit_code"], 11);
        assert_eq!(err["error"]["details"]["a"], 1);
    }
}
