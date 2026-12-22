use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

const SUPPORTED_SCHEMA_VERSION: u64 = 1;

#[derive(Debug, Deserialize)]
pub struct Envelope {
    // version is checked on the raw Value in parse_envelope; field kept for the schema
    #[allow(dead_code)]
    pub schema_version: u64,
    pub ok: bool,
    #[serde(default)]
    pub result: Option<EnvelopeResult>,
    #[serde(default)]
    pub error: Option<EnvelopeError>,
    #[serde(default)]
    pub log: Vec<LogRecord>,
}

#[derive(Debug, Deserialize)]
pub struct EnvelopeResult {
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EnvelopeError {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LogRecord {
    pub level: String,
    pub target: String,
    pub message: String,
    // not surfaced yet; kept so the schema round-trips
    #[allow(dead_code)]
    #[serde(default)]
    pub fields: Option<HashMap<String, Value>>,
}

pub fn parse_envelope(text: &str) -> Result<Envelope, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid envelope JSON: {e}"))?;
    let version = value
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| "envelope missing integer schema_version".to_string())?;
    if version > SUPPORTED_SCHEMA_VERSION {
        return Err(format!(
            "unsupported envelope schema_version {version} (max {SUPPORTED_SCHEMA_VERSION})"
        ));
    }
    serde_json::from_value(value).map_err(|e| format!("invalid envelope: {e}"))
}

pub fn envelope_lines(env: &Envelope, show_python: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if env.ok {
        if let Some(result) = &env.result {
            if let Some(summary) = &result.summary {
                lines.push(summary.clone());
            }
            if let Some(path) = &result.output_path {
                lines.push(format!("output: {path}"));
            }
        }
    } else if let Some(error) = &env.error {
        let code = error.code.as_deref().unwrap_or("error");
        let message = error.message.as_deref().unwrap_or("(no message)");
        lines.push(format!("error [{code}]: {message}"));
    }
    if show_python {
        lines.extend(
            env.log
                .iter()
                .filter(|r| r.target == "mcp::python")
                .map(|r| format!("[{}] {}", r.level, r.message)),
        );
    }
    lines
}

// Reached only through JobResult's derive, which is dead outside tests until #1407.
#[allow(dead_code)]
fn null_as_empty<'de, D>(deserializer: D) -> Result<Vec<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Vec<Value>>::deserialize(deserializer).map(Option::unwrap_or_default)
}

// Not called from the UI until #1407 wires job status into the TUI.
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
pub struct JobResult {
    pub job_id: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub counts: Option<JobCounts>,
    #[serde(default, deserialize_with = "null_as_empty")]
    pub failed: Vec<Value>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
pub struct JobCounts {
    #[serde(default)]
    pub companies: Option<u64>,
    #[serde(default)]
    pub done: Option<u64>,
    #[serde(default)]
    pub jobs: Option<u64>,
    #[serde(default)]
    pub failed: Option<u64>,
}

#[allow(dead_code)]
pub fn parse_job_result(result: &Value) -> Option<JobResult> {
    JobResult::deserialize(result).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"{
        "schema_version": 1,
        "ok": true,
        "tool": "search_jobs",
        "result": {
            "summary": "3 jobs found",
            "output_path": "/tmp/out.json",
            "counts": {"jobs": 3}
        },
        "error": null,
        "log": [
            {"ts": "2026-12-06T10:00:00Z", "level": "INFO", "target": "ats.search",
             "message": "query done", "fields": {"hits": 3, "q": "rust"}}
        ],
        "meta": {"duration_ms": 12}
    }"#;

    #[test]
    fn parses_full_envelope_kept_fields() {
        let env = parse_envelope(FULL).expect("valid envelope");
        assert_eq!(env.schema_version, 1);
        assert!(env.ok);
        let result = env.result.expect("result present");
        assert_eq!(result.summary.as_deref(), Some("3 jobs found"));
        assert_eq!(result.output_path.as_deref(), Some("/tmp/out.json"));
        assert!(env.error.is_none());
        assert_eq!(env.log.len(), 1);
        let record = &env.log[0];
        assert_eq!(record.level, "INFO");
        assert_eq!(record.target, "ats.search");
        assert_eq!(record.message, "query done");
        let fields = record.fields.as_ref().expect("fields present");
        assert_eq!(fields.get("hits"), Some(&serde_json::json!(3)));
        assert_eq!(fields.get("q"), Some(&serde_json::json!("rust")));
    }

    #[test]
    fn ignores_unknown_keys_at_every_level() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "future_top": [1, 2],
            "result": {"summary": "s", "output_path": null, "extra": {"a": 1}},
            "log": [
                {"level": "WARN", "target": "t", "message": "m", "span_id": 7}
            ]
        }"#;
        let env = parse_envelope(text).expect("unknown keys must be ignored");
        let result = env.result.expect("result present");
        assert_eq!(result.summary.as_deref(), Some("s"));
        assert!(result.output_path.is_none());
        assert_eq!(env.log.len(), 1);
        assert_eq!(env.log[0].level, "WARN");
        assert!(env.log[0].fields.is_none());
    }

    #[test]
    fn rejects_higher_schema_version_with_single_line_error() {
        let text = r#"{"schema_version": 2, "ok": true, "result": null}"#;
        let err = parse_envelope(text).expect_err("schema 2 must be rejected");
        assert!(!err.contains('\n'), "error must be one line: {err:?}");
        assert!(err.contains("schema_version 2"), "unexpected error: {err}");
    }

    #[test]
    fn parses_error_envelope() {
        let text = r#"{
            "schema_version": 1,
            "ok": false,
            "result": null,
            "error": {"code": "E_TIMEOUT", "message": "backend timed out"},
            "log": []
        }"#;
        let env = parse_envelope(text).expect("error envelope parses");
        assert!(!env.ok);
        assert!(env.result.is_none());
        let error = env.error.expect("error present");
        assert_eq!(error.code.as_deref(), Some("E_TIMEOUT"));
        assert_eq!(error.message.as_deref(), Some("backend timed out"));
        assert!(env.log.is_empty());
    }

    #[test]
    fn invalid_json_returns_err_without_panic() {
        assert!(parse_envelope("{not json").is_err());
    }

    fn job_from_envelope(text: &str) -> Option<JobResult> {
        let value: Value = serde_json::from_str(text).expect("valid json");
        parse_job_result(value.get("result")?)
    }

    #[test]
    fn job_running_parses_id_and_status() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {"job_id": "job-1", "status": "running"},
            "log": []
        }"#;
        assert!(parse_envelope(text).expect("envelope parses").ok);
        let job = job_from_envelope(text).expect("job result present");
        assert_eq!(job.job_id, "job-1");
        assert_eq!(job.status.as_deref(), Some("running"));
        assert!(job.counts.is_none());
        assert!(job.failed.is_empty());
    }

    #[test]
    fn job_done_parses_counts_and_failed_list() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {
                "job_id": "job-2",
                "status": "done",
                "counts": {"companies": 3, "done": 2, "jobs": 10, "failed": 1},
                "failed": [{"company": "acme", "error": "timeout"}]
            }
        }"#;
        let job = job_from_envelope(text).expect("job result present");
        assert_eq!(job.status.as_deref(), Some("done"));
        let counts = job.counts.expect("counts present");
        assert_eq!(counts.companies, Some(3));
        assert_eq!(counts.done, Some(2));
        assert_eq!(counts.jobs, Some(10));
        assert_eq!(counts.failed, Some(1));
        assert_eq!(job.failed.len(), 1);
        assert_eq!(job.failed[0]["company"], "acme");
    }

    #[test]
    fn job_cancelled_parses_status() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {
                "job_id": "job-3",
                "status": "cancelled",
                "counts": {"companies": 5, "done": 2, "jobs": 4, "failed": 0}
            }
        }"#;
        let job = job_from_envelope(text).expect("job result present");
        assert_eq!(job.status.as_deref(), Some("cancelled"));
        assert_eq!(job.counts.expect("counts present").done, Some(2));
        assert!(job.failed.is_empty());
    }

    #[test]
    fn job_failed_keeps_failed_entries() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {
                "job_id": "job-4",
                "status": "failed",
                "counts": {"companies": 2, "done": 1, "jobs": 3, "failed": 1},
                "failed": [{"company": "globex", "error": "403"}, "raw-entry"]
            }
        }"#;
        let job = job_from_envelope(text).expect("job result present");
        assert_eq!(job.status.as_deref(), Some("failed"));
        assert_eq!(job.failed.len(), 2);
        assert_eq!(job.failed[0]["error"], "403");
        assert_eq!(job.failed[1], serde_json::json!("raw-entry"));
    }

    #[test]
    fn job_failed_null_is_empty_list() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {"job_id": "job-5", "status": "done", "failed": null}
        }"#;
        let job = job_from_envelope(text).expect("job result present");
        assert_eq!(job.job_id, "job-5");
        assert!(job.failed.is_empty());
    }

    #[test]
    fn non_job_result_returns_none() {
        let text = r#"{
            "schema_version": 1,
            "ok": true,
            "result": {"summary": "3 jobs found", "output_path": "/tmp/out.json"}
        }"#;
        assert!(job_from_envelope(text).is_none());
        assert!(
            job_from_envelope(r#"{"schema_version": 1, "ok": true, "result": null}"#).is_none()
        );
    }

    #[test]
    fn envelope_lines_success_shows_summary_and_output_path() {
        let env = parse_envelope(
            r#"{"schema_version": 1, "ok": true,
                "result": {"summary": "3 jobs found", "output_path": "/tmp/out.json"}, "log": []}"#,
        )
        .expect("valid envelope");
        assert_eq!(
            envelope_lines(&env, false),
            ["3 jobs found", "output: /tmp/out.json"]
        );
    }

    #[test]
    fn envelope_lines_success_without_output_path_omits_line() {
        let env = parse_envelope(
            r#"{"schema_version": 1, "ok": true, "result": {"summary": "3 jobs found"}, "log": []}"#,
        )
        .expect("valid envelope");
        assert_eq!(envelope_lines(&env, false), ["3 jobs found"]);
    }

    #[test]
    fn envelope_lines_error_is_single_line() {
        let env = parse_envelope(
            r#"{"schema_version": 1, "ok": false,
                "error": {"code": "E_TIMEOUT", "message": "backend timed out"}, "log": []}"#,
        )
        .expect("valid envelope");
        assert_eq!(
            envelope_lines(&env, false),
            ["error [E_TIMEOUT]: backend timed out"]
        );
    }

    #[test]
    fn envelope_lines_hides_python_log_without_show_python() {
        let env = parse_envelope(
            r#"{"schema_version": 1, "ok": true, "result": {"summary": "s"},
                "log": [
                    {"level": "INFO", "target": "mcp::python", "message": "started"},
                    {"level": "WARN", "target": "ats.search", "message": "other"}
                ]}"#,
        )
        .expect("valid envelope");
        assert_eq!(envelope_lines(&env, false), ["s"]);
    }

    #[test]
    fn envelope_lines_shows_only_python_log_with_show_python() {
        let env = parse_envelope(
            r#"{"schema_version": 1, "ok": true, "result": {"summary": "s"},
                "log": [
                    {"level": "INFO", "target": "mcp::python", "message": "started"},
                    {"level": "WARN", "target": "ats.search", "message": "other"}
                ]}"#,
        )
        .expect("valid envelope");
        assert_eq!(envelope_lines(&env, true), ["s", "[INFO] started"]);
    }
}
