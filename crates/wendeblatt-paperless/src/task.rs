//! Paperless consumption tasks (`GET /api/tasks/?task_id=<uuid>`).
//!
//! With API version 9 (the pinned version) the server answers with a plain list of
//! task objects in every 2.16+ and 3.x release (checked against the sources, ADR 0010).
//! The fields used are `status` (`PENDING`, `STARTED`, `SUCCESS`, `FAILURE`,
//! `REVOKED`), `result` (a human-readable string), `related_document` (a string in
//! 2.x, an integer in 3.x) and, in 3.x, `duplicate_documents`. A paginated answer
//! (`{"results": [...]}`, API version 10) is accepted too.

use serde_json::Value;

/// The state of a task as far as Wendeblatt cares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskState {
    /// Queued or running (also: the server does not list the task yet).
    Pending,
    /// Done; the created document's ID if the server told.
    Success {
        /// ID of the created document.
        document_id: Option<u64>,
    },
    /// The document already exists.
    Duplicate {
        /// ID of the existing document, if known.
        of: Option<u64>,
    },
    /// Failed for another reason; the (shortened) message of the server.
    Failure {
        /// What the server said.
        message: String,
    },
}

/// The answer lists a task, but not the one that was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskMismatch;

/// Parses the body of `GET /api/tasks/?task_id=<task_id>` and makes sure the state
/// belongs to **that** task. An entry whose `task_id` equals the requested one is used;
/// a non-empty list without such an entry is a [`TaskMismatch`] (a proxy or server that
/// ignores the filter must never make an unrelated `SUCCESS` purge a session).
///
/// # Errors
/// [`TaskMismatch`] as described.
pub fn parse_task_response_for(body: &Value, task_id: &str) -> Result<TaskState, TaskMismatch> {
    let list = task_list(body);
    if list.is_empty() {
        return Ok(TaskState::Pending);
    }
    list.iter()
        .find(|t| {
            t.get("task_id")
                .and_then(Value::as_str)
                .is_some_and(|got| got.eq_ignore_ascii_case(task_id))
        })
        .map(task_state)
        .ok_or(TaskMismatch)
}

fn task_list(body: &Value) -> &[Value] {
    match body {
        Value::Array(a) => a.as_slice(),
        Value::Object(o) => o
            .get("results")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
        _ => &[],
    }
}

/// Parses the body of `GET /api/tasks/?task_id=...` without checking the task ID
/// (first entry). Prefer [`parse_task_response_for`].
pub fn parse_task_response(body: &Value) -> TaskState {
    let list = match body {
        Value::Array(a) => a.as_slice(),
        Value::Object(o) => o
            .get("results")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
        _ => &[],
    };
    list.first().map_or(TaskState::Pending, task_state)
}

fn task_state(task: &Value) -> TaskState {
    let status = task.get("status").and_then(Value::as_str).unwrap_or("");
    let result = task.get("result").and_then(Value::as_str).unwrap_or("");
    match status.to_ascii_uppercase().as_str() {
        "SUCCESS" => TaskState::Success {
            document_id: id_of(task.get("related_document")).or_else(|| created_id(result)),
        },
        "FAILURE" | "REVOKED" => {
            let duplicates = task.get("duplicate_documents").and_then(Value::as_array);
            let is_duplicate = result.to_ascii_lowercase().contains("duplicate")
                || duplicates.is_some_and(|d| !d.is_empty());
            if is_duplicate {
                let of = duplicates
                    .and_then(|d| d.first())
                    .and_then(|d| id_of(d.get("id")))
                    .or_else(|| hash_id(result))
                    .or_else(|| id_of(task.get("related_document")));
                TaskState::Duplicate { of }
            } else {
                TaskState::Failure {
                    message: if result.is_empty() {
                        format!("task status {status}")
                    } else {
                        result.to_string()
                    },
                }
            }
        }
        _ => TaskState::Pending,
    }
}

fn id_of(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// "Success. New document id 42 created" and "New document id 42 created".
fn created_id(result: &str) -> Option<u64> {
    let rest = result.split("document id ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// "It is a duplicate of Title (#12)" and "duplicate of document #12".
fn hash_id(result: &str) -> Option<u64> {
    let rest = result.rsplit('#').next().filter(|_| result.contains('#'))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pending_and_unknown() {
        assert_eq!(parse_task_response(&json!([])), TaskState::Pending);
        assert_eq!(
            parse_task_response(&json!([{"status": "STARTED"}])),
            TaskState::Pending
        );
        assert_eq!(
            parse_task_response(&json!({"results": [{"status": "PENDING"}]})),
            TaskState::Pending
        );
        assert_eq!(parse_task_response(&json!("x")), TaskState::Pending);
    }

    #[test]
    fn a_task_for_another_id_is_a_mismatch() {
        let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let other =
            json!([{"task_id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "status": "SUCCESS"}]);
        assert_eq!(parse_task_response_for(&other, id), Err(TaskMismatch));
        let none = json!([{"status": "SUCCESS"}]);
        assert_eq!(parse_task_response_for(&none, id), Err(TaskMismatch));
        assert_eq!(
            parse_task_response_for(&json!([]), id),
            Ok(TaskState::Pending)
        );
        let right = json!([{"task_id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "status": "STARTED"},
            {"task_id": id.to_uppercase(), "status": "SUCCESS", "related_document": 3}]);
        assert_eq!(
            parse_task_response_for(&right, id),
            Ok(TaskState::Success {
                document_id: Some(3)
            })
        );
    }

    #[test]
    fn success_in_the_2x_and_3x_shapes() {
        // 2.x: related_document is a string.
        assert_eq!(
            parse_task_response(&json!([{"status": "SUCCESS", "related_document": "42",
                "result": "Success. New document id 42 created"}])),
            TaskState::Success {
                document_id: Some(42)
            }
        );
        // 3.x with API v9: an integer.
        assert_eq!(
            parse_task_response(&json!([{"status": "SUCCESS", "related_document": 7}])),
            TaskState::Success {
                document_id: Some(7)
            }
        );
        // Only the message names the document.
        assert_eq!(
            parse_task_response(&json!([{"status": "SUCCESS", "related_document": null,
                "result": "Success. New document id 9 created"}])),
            TaskState::Success {
                document_id: Some(9)
            }
        );
        assert_eq!(
            parse_task_response(&json!([{"status": "SUCCESS"}])),
            TaskState::Success { document_id: None }
        );
    }

    #[test]
    fn duplicates_are_told_apart_from_other_failures() {
        // 2.x message.
        assert_eq!(
            parse_task_response(&json!([{"status": "FAILURE",
                "result": "scan.pdf: Not consuming scan.pdf: It is a duplicate of Gas bill (#12)."}])),
            TaskState::Duplicate { of: Some(12) }
        );
        // 3.x v9 compatibility message plus the duplicate list.
        assert_eq!(
            parse_task_response(&json!([{"status": "FAILURE",
                "result": "Not consuming: It is a duplicate of document #5",
                "duplicate_documents": [{"id": 5, "title": "x", "deleted_at": null}]}])),
            TaskState::Duplicate { of: Some(5) }
        );
        assert_eq!(
            parse_task_response(&json!([{"status": "FAILURE", "result": "OCR failed: boom"}])),
            TaskState::Failure {
                message: "OCR failed: boom".into()
            }
        );
        assert_eq!(
            parse_task_response(&json!([{"status": "FAILURE"}])),
            TaskState::Failure {
                message: "task status FAILURE".into()
            }
        );
    }
}
