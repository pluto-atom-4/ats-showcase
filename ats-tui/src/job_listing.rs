use serde_json::Value;

use crate::selection::JobRow;

pub(crate) struct JobListing {
    pub(crate) jobs: Vec<JobRow>,
    pub(crate) warnings: Vec<String>,
}

pub(crate) fn parse_job_listing(text: &str) -> Option<JobListing> {
    let value: Value = serde_json::from_str(text).ok()?;
    let body = value.get("result").unwrap_or(&value);
    let jobs = body
        .get("jobs")?
        .as_array()?
        .iter()
        .filter_map(|job| {
            let field = |name: &str| job.get(name).and_then(Value::as_str).map(str::to_owned);
            Some(JobRow {
                id: field("id")?,
                posted_date: field("posted_date"),
                title: field("title").unwrap_or_default(),
                company: field("company").unwrap_or_default(),
                location: field("location").unwrap_or_default(),
                status: field("status").unwrap_or_default(),
            })
        })
        .collect();
    let warnings = body
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str().map(str::to_owned))
        .collect();
    Some(JobListing { jobs, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_shape_parses_jobs_and_warnings() {
        let text = r#"{"jobs":[{"id":"j1","title":"T","company":"C","location":"L","status":"new"}],"warnings":["w"]}"#;
        let listing = parse_job_listing(text).unwrap();
        assert_eq!(listing.jobs.len(), 1);
        assert_eq!(listing.jobs[0].id, "j1");
        assert_eq!(listing.jobs[0].posted_date, None);
        assert_eq!(listing.warnings, vec!["w".to_string()]);
    }

    #[test]
    fn wrapped_envelope_shape_reads_result_and_posted_date() {
        let text = r#"{"schema_version":1,"ok":true,"result":{"jobs":[{"id":"j2","posted_date":"2026-12-01","title":"T","company":"C","location":"L","status":"new"}],"warnings":[]},"error":null}"#;
        let listing = parse_job_listing(text).unwrap();
        assert_eq!(listing.jobs[0].id, "j2");
        assert_eq!(listing.jobs[0].posted_date.as_deref(), Some("2026-12-01"));
        assert!(listing.warnings.is_empty());
    }

    #[test]
    fn invalid_json_and_jobs_without_id_are_dropped() {
        assert!(parse_job_listing("not json").is_none());
        let listing = parse_job_listing(r#"{"jobs":[{"title":"x"}]}"#).unwrap();
        assert!(listing.jobs.is_empty());
    }
}
