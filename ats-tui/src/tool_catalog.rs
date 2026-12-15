use std::collections::HashMap;

use rmcp::model::Tool;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamHint {
    pub name: String,
    pub required: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ToolCatalog {
    params: HashMap<String, Vec<ParamHint>>,
}

impl ToolCatalog {
    pub fn from_tools(tools: &[Tool]) -> Self {
        let params = tools
            .iter()
            .map(|tool| (tool.name.to_string(), param_hints(&tool.input_schema)))
            .collect();
        Self { params }
    }

    pub fn params(&self, tool: &str) -> &[ParamHint] {
        self.params.get(tool).map_or(&[], Vec::as_slice)
    }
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

    #[test]
    fn tool_catalog_default_is_empty() {
        assert!(ToolCatalog::default().params("query_jobs").is_empty());
    }
}
