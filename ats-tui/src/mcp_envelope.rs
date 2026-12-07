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
}
