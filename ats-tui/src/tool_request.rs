use serde_json::{json, Value};

use crate::app::{
    Command, TOOL_BATCH_PROCESSOR, TOOL_CRAWL_DETAILS, TOOL_CRAWL_LIST, TOOL_CRAWL_LIST_CANCEL,
    TOOL_CRAWL_LIST_STATUS, TOOL_LIST_JOBS, TOOL_QUERY, TOOL_SELECT_JOBS, TOOL_STATS,
};

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Text,
    Int,
    Switch(bool),
}

/// Prompt flag, JSON key, and value kind; the MCP wrapper adds the server-side arguments.
pub(crate) type FlagSpec = (&'static str, &'static str, Kind);

pub(crate) const CRAWL_LIST_FLAGS: &[FlagSpec] = &[
    ("--company", "company", Kind::Text),
    ("--headless", "headless", Kind::Switch(true)),
    ("--no-headless", "headless", Kind::Switch(false)),
    ("--timeout-ms", "timeout_ms", Kind::Int),
    ("--output-dir", "output_dir", Kind::Text),
    ("--config-dir", "config_dir", Kind::Text),
    ("--force", "force", Kind::Switch(true)),
];
const CRAWL_DETAILS_FLAGS: &[FlagSpec] = &[
    ("--input", "input", Kind::Text),
    ("--max-jobs", "max_jobs", Kind::Int),
    ("--timeout-ms", "timeout_ms", Kind::Int),
    ("--config-dir", "config_dir", Kind::Text),
];
const BATCH_PROCESSOR_FLAGS: &[FlagSpec] = &[
    ("--input-path", "input_path", Kind::Text),
    ("--company", "company", Kind::Text),
    ("--config-dir", "config_dir", Kind::Text),
    (
        "--min-sections-for-real-jd",
        "min_sections_for_real_jd",
        Kind::Int,
    ),
    (
        "--min-description-chars",
        "min_description_chars",
        Kind::Int,
    ),
    (
        "--fallback-min-section-confidence",
        "fallback_min_section_confidence",
        Kind::Text,
    ),
];

fn flags_to_json(args: &[String], allowed: &[FlagSpec]) -> Result<Value, String> {
    let mut map = serde_json::Map::new();
    let mut tokens = args.iter();
    while let Some(flag) = tokens.next() {
        let Some((_, key, kind)) = allowed.iter().find(|(name, _, _)| *name == flag.as_str())
        else {
            return Err(format!("unknown argument `{flag}`"));
        };
        let value = match kind {
            Kind::Switch(on) => json!(on),
            Kind::Text => {
                let raw = tokens
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                json!(raw)
            }
            Kind::Int => {
                let raw = tokens
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                let number = raw
                    .parse::<u64>()
                    .map_err(|_| format!("{flag} needs a whole number"))?;
                json!(number)
            }
        };
        map.insert((*key).to_owned(), value);
    }
    Ok(Value::Object(map))
}

/// The MCP tool and JSON arguments for a command; `Ok(None)` when no tool is called.
pub(crate) fn tool_request(command: Command) -> Result<Option<(&'static str, Value)>, String> {
    Ok(match command {
        Command::Usage => None,
        Command::Stats => Some((TOOL_STATS, json!({}))),
        Command::ListJobs => Some((TOOL_LIST_JOBS, json!({}))),
        Command::SelectJobs { ids } => Some((TOOL_SELECT_JOBS, json!({ "job_ids": ids }))),
        Command::Query { keyword, min_score } => Some((
            TOOL_QUERY,
            json!({ "keyword": keyword, "min_score": min_score }),
        )),
        Command::CrawlList { args } => {
            Some((TOOL_CRAWL_LIST, flags_to_json(&args, CRAWL_LIST_FLAGS)?))
        }
        Command::CrawlListStatus { job } => Some((TOOL_CRAWL_LIST_STATUS, job_args(job)?)),
        Command::CrawlListCancel { job } => Some((TOOL_CRAWL_LIST_CANCEL, job_args(job)?)),
        Command::CrawlDetails { args } => Some((
            TOOL_CRAWL_DETAILS,
            flags_to_json(&args, CRAWL_DETAILS_FLAGS)?,
        )),
        Command::BatchProcessor { args } => Some((
            TOOL_BATCH_PROCESSOR,
            flags_to_json(&args, BATCH_PROCESSOR_FLAGS)?,
        )),
    })
}

fn job_args(job: Option<String>) -> Result<Value, String> {
    job.map(|id| json!({ "job_id": id }))
        .ok_or_else(|| "a job id is required".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_and_select_build_their_requests() {
        assert_eq!(
            tool_request(Command::ListJobs),
            Ok(Some((TOOL_LIST_JOBS, json!({}))))
        );
        assert_eq!(
            tool_request(Command::SelectJobs {
                ids: vec!["a".to_owned(), "b".to_owned()]
            }),
            Ok(Some((TOOL_SELECT_JOBS, json!({ "job_ids": ["a", "b"] }))))
        );
    }

    #[test]
    fn crawl_list_flag_names_match_server_order() {
        let expected = [
            "--company",
            "--headless",
            "--no-headless",
            "--timeout-ms",
            "--output-dir",
            "--config-dir",
            "--force",
        ];
        let actual: Vec<&str> = CRAWL_LIST_FLAGS.iter().map(|(name, _, _)| *name).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn details_and_batch_accept_advertised_flags() {
        let args = |raw: &[&str]| raw.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
        assert_eq!(
            flags_to_json(
                &args(&["--timeout-ms", "5", "--config-dir", "c"]),
                CRAWL_DETAILS_FLAGS
            ),
            Ok(json!({ "timeout_ms": 5, "config_dir": "c" }))
        );
        assert_eq!(
            flags_to_json(
                &args(&[
                    "--input-path",
                    "p",
                    "--config-dir",
                    "c",
                    "--min-sections-for-real-jd",
                    "3",
                    "--min-description-chars",
                    "200",
                    "--fallback-min-section-confidence",
                    "0.5",
                ]),
                BATCH_PROCESSOR_FLAGS,
            ),
            Ok(json!({
                "input_path": "p",
                "config_dir": "c",
                "min_sections_for_real_jd": 3,
                "min_description_chars": 200,
                "fallback_min_section_confidence": "0.5",
            }))
        );
        assert_eq!(
            flags_to_json(&args(&["--output", "x"]), CRAWL_DETAILS_FLAGS),
            Err("unknown argument `--output`".to_owned())
        );
        assert_eq!(
            flags_to_json(&args(&["--output-json", "x"]), BATCH_PROCESSOR_FLAGS),
            Err("unknown argument `--output-json`".to_owned())
        );
    }
}
