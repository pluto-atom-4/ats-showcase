use std::collections::HashMap;

use rmcp::model::Tool;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamHint {
    pub name: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagHint {
    pub flag: String,
    pub kind: String,
    pub required: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ToolCatalog {
    params: HashMap<String, Vec<ParamHint>>,
    flags: HashMap<String, Vec<FlagHint>>,
    // Same flags as `flags`, shaped as ParamHint so `App::param_hint` can return a borrow.
    flag_params: HashMap<String, Vec<ParamHint>>,
    descriptions: HashMap<String, String>,
}

impl ToolCatalog {
    pub fn from_tools(tools: &[Tool]) -> Self {
        let params = tools
            .iter()
            .map(|tool| (tool.name.to_string(), param_hints(&tool.input_schema)))
            .collect();
        let flags: HashMap<String, Vec<FlagHint>> = tools
            .iter()
            .map(|tool| (tool.name.to_string(), flag_hints(tool)))
            .collect();
        let flag_params = flags
            .iter()
            .map(|(tool, hints)| {
                let mut shaped: Vec<ParamHint> = hints
                    .iter()
                    .map(|hint| ParamHint {
                        name: hint.flag.clone(),
                        required: hint.required,
                    })
                    .collect();
                shaped.push(ParamHint {
                    name: HELP_FLAG.to_owned(),
                    required: false,
                });
                (tool.clone(), shaped)
            })
            .collect();
        let descriptions = tools
            .iter()
            .filter_map(|tool| {
                Some((
                    tool.name.to_string(),
                    tool.description.as_ref()?.to_string(),
                ))
            })
            .collect();
        Self {
            params,
            flags,
            flag_params,
            descriptions,
        }
    }

    pub fn params(&self, tool: &str) -> &[ParamHint] {
        self.params.get(tool).map_or(&[], Vec::as_slice)
    }

    pub fn flags(&self, tool: &str) -> &[FlagHint] {
        self.flags.get(tool).map_or(&[], Vec::as_slice)
    }

    pub fn flag_params(&self, tool: &str) -> &[ParamHint] {
        self.flag_params.get(tool).map_or(&[], Vec::as_slice)
    }

    pub fn description(&self, tool: &str) -> Option<&str> {
        self.descriptions.get(tool).map(String::as_str)
    }

    pub fn knows(&self, tool: &str) -> bool {
        self.params.contains_key(tool)
    }
}

const ALLOWED_FLAGS_META: &str = "ats/allowedFlags";
pub const HELP_FLAG: &str = "--help";

fn flag_hints(tool: &Tool) -> Vec<FlagHint> {
    let Some(entries) = tool
        .meta
        .as_ref()
        .and_then(|meta| meta.get(ALLOWED_FLAGS_META))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            Some(FlagHint {
                flag: entry.get("flag")?.as_str()?.to_owned(),
                kind: entry
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("str")
                    .to_owned(),
                required: entry
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

fn param_hints(schema: &serde_json::Map<String, Value>) -> Vec<ParamHint> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    properties
        .keys()
        .map(|name| ParamHint {
            name: name.clone(),
            required: required.contains(&name.as_str()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn tool(name: &'static str, schema: Value) -> Tool {
        let Value::Object(map) = schema else {
            panic!("schema must be an object");
        };
        Tool::new(name, "test tool", Arc::new(map))
    }

    fn names(hints: &[ParamHint]) -> Vec<&str> {
        hints.iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn tool_catalog_params_keep_schema_property_order() {
        let catalog = ToolCatalog::from_tools(&[tool(
            "query_jobs",
            json!({
                "type": "object",
                "properties": {
                    "zeta": {"type": "string"},
                    "alpha": {"type": "string"},
                    "mid": {"type": "integer"}
                }
            }),
        )]);
        assert_eq!(
            names(catalog.params("query_jobs")),
            ["zeta", "alpha", "mid"]
        );
    }

    #[test]
    fn tool_catalog_marks_required_from_required_array() {
        let catalog = ToolCatalog::from_tools(&[tool(
            "query_jobs",
            json!({
                "type": "object",
                "properties": {
                    "keyword": {"type": "string"},
                    "min_score": {"type": "integer"}
                },
                "required": ["keyword"]
            }),
        )]);
        assert_eq!(
            catalog.params("query_jobs"),
            [
                ParamHint {
                    name: "keyword".into(),
                    required: true
                },
                ParamHint {
                    name: "min_score".into(),
                    required: false
                },
            ]
        );
    }

    #[test]
    fn tool_catalog_unknown_tool_is_empty() {
        let catalog = ToolCatalog::from_tools(&[tool(
            "query_jobs",
            json!({"type": "object", "properties": {"keyword": {"type": "string"}}}),
        )]);
        assert!(catalog.params("missing").is_empty());
    }

    #[test]
    fn tool_catalog_tool_without_properties_is_empty() {
        let catalog = ToolCatalog::from_tools(&[tool("stats", json!({"type": "object"}))]);
        assert!(catalog.params("stats").is_empty());
    }

    fn flagged_tool(meta: Value) -> Tool {
        let mut tool = tool(
            "crawl_list",
            json!({"type": "object", "properties": {"keyword": {"type": "string"}}}),
        );
        let Value::Object(map) = meta else {
            panic!("meta must be an object");
        };
        tool.meta = Some(rmcp::model::MetaObject(map));
        tool
    }

    fn flag_names(hints: &[FlagHint]) -> Vec<&str> {
        hints.iter().map(|h| h.flag.as_str()).collect()
    }

    #[test]
    fn flags_parsed_in_server_order_with_defaults() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": [
                {"flag": "--company", "kind": "str", "required": false},
                {"flag": "--headless", "kind": "bool", "required": false},
                {"flag": "--timeout-ms"}
            ]
        }))]);
        assert_eq!(
            catalog.flags("crawl_list"),
            [
                FlagHint {
                    flag: "--company".into(),
                    kind: "str".into(),
                    required: false,
                },
                FlagHint {
                    flag: "--headless".into(),
                    kind: "bool".into(),
                    required: false,
                },
                FlagHint {
                    flag: "--timeout-ms".into(),
                    kind: "str".into(),
                    required: false,
                },
            ]
        );
    }

    #[test]
    fn flags_missing_meta_is_empty() {
        let catalog = ToolCatalog::from_tools(&[tool(
            "crawl_list",
            json!({"type": "object", "properties": {}}),
        )]);
        assert!(catalog.flags("crawl_list").is_empty());
        assert_eq!(
            catalog.flag_params("crawl_list"),
            [ParamHint {
                name: "--help".into(),
                required: false,
            }]
        );
    }

    #[test]
    fn help_flag_is_last_in_flag_params() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": [
                {"flag": "--company", "kind": "str", "required": false},
                {"flag": "--headless", "kind": "bool", "required": true}
            ]
        }))]);
        assert_eq!(
            names(catalog.flag_params("crawl_list")),
            ["--company", "--headless", "--help"]
        );
        assert_eq!(
            flag_names(catalog.flags("crawl_list")),
            ["--company", "--headless"]
        );
    }

    #[test]
    fn description_is_exposed_per_tool() {
        let catalog = ToolCatalog::from_tools(&[tool(
            "query_jobs",
            json!({"type": "object", "properties": {}}),
        )]);
        assert_eq!(catalog.description("query_jobs"), Some("test tool"));
        assert_eq!(catalog.description("missing"), None);
        assert!(catalog.knows("query_jobs"));
        assert!(!catalog.knows("missing"));
    }

    #[test]
    fn tool_without_description_has_none() {
        let mut bare = tool("stats", json!({"type": "object", "properties": {}}));
        bare.description = None;
        let catalog = ToolCatalog::from_tools(&[bare]);
        assert_eq!(catalog.description("stats"), None);
        assert!(catalog.knows("stats"));
    }

    #[test]
    fn flags_unknown_tool_is_empty() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": [{"flag": "--company", "kind": "str", "required": false}]
        }))]);
        assert!(catalog.flags("missing").is_empty());
    }

    #[test]
    fn flags_malformed_entries_are_skipped() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": [
                "--bare",
                {"kind": "str"},
                {"flag": 7, "kind": "str"},
                {"flag": "--company", "kind": "str", "required": false}
            ]
        }))]);
        assert_eq!(flag_names(catalog.flags("crawl_list")), ["--company"]);
    }

    #[test]
    fn flags_non_array_value_is_empty() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": {"flag": "--company"}
        }))]);
        assert!(catalog.flags("crawl_list").is_empty());
    }

    #[test]
    fn params_unchanged_when_flag_meta_present() {
        let catalog = ToolCatalog::from_tools(&[flagged_tool(json!({
            "ats/allowedFlags": [{"flag": "--company", "kind": "str", "required": false}]
        }))]);
        assert_eq!(
            catalog.params("crawl_list"),
            [ParamHint {
                name: "keyword".into(),
                required: false,
            }]
        );
    }

    #[test]
    fn tool_catalog_job_tools_require_job_id() {
        let schema = json!({
            "type": "object",
            "properties": {"job_id": {"title": "Job Id", "type": "string"}},
            "required": ["job_id"],
        });
        let catalog = ToolCatalog::from_tools(&[
            tool("crawl_list_status", schema.clone()),
            tool("crawl_list_cancel", schema),
        ]);
        for name in ["crawl_list_status", "crawl_list_cancel"] {
            assert_eq!(
                catalog.params(name),
                [ParamHint {
                    name: "job_id".into(),
                    required: true,
                }]
            );
        }
    }

    #[test]
    fn tool_catalog_jobs_tools_expose_their_params() {
        let catalog = ToolCatalog::from_tools(&[
            tool("list_jobs", json!({"type": "object", "properties": {}})),
            tool(
                "select_jobs",
                json!({
                    "type": "object",
                    "properties": {"job_ids": {"type": "array"}},
                    "required": ["job_ids"],
                }),
            ),
        ]);
        assert!(catalog.params("list_jobs").is_empty());
        assert_eq!(
            catalog.params("select_jobs"),
            [ParamHint {
                name: "job_ids".into(),
                required: true,
            }]
        );
    }

    #[test]
    fn tool_catalog_default_is_empty() {
        assert!(ToolCatalog::default().params("query_jobs").is_empty());
        assert!(ToolCatalog::default().flags("query_jobs").is_empty());
        assert!(!ToolCatalog::default().knows("query_jobs"));
    }
}
