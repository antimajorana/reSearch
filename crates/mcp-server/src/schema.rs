//! MCP wire JSON Schema normalization for external CLI clients.
//!
//! Internal [`tools::ToolDef`] schemas are pinned by `def_hash()` for fail-closed
//! session resume (`crates/research-tools/tests/golden/tool_defs.txt`) and must not
//! be mutated in place. External MCP clients that translate `tools/list` into
//! Google Gemini `FunctionDeclaration.parameters` (`agy` 1.5.21+) reject `type: "array"`
//! properties without `items` and omit `oneOf` in favor of `anyOf`. Normalizing at the
//! MCP wire boundary preserves every tool's `def_hash()` while keeping wire schemas
//! valid across both Claude and Gemini clients.

use serde_json::{json, Map, Value};

/// Normalize a [`tools::ToolDef::input_schema`] for MCP `tools/list` output.
pub fn normalize_mcp_input_schema(schema: &Value) -> Map<String, Value> {
    match normalize_value(schema) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn is_array_schema(map: &Map<String, Value>) -> bool {
    match map.get("type") {
        Some(Value::String(t)) => t == "array",
        Some(Value::Array(types)) => types.iter().any(|v| v.as_str() == Some("array")),
        _ => false,
    }
}

fn normalize_value(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(normalize_value).collect()),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len() + 1);
            let has_any_of = map.contains_key("anyOf");
            for (k, v) in map {
                let target_key = if k == "oneOf" && !has_any_of {
                    "anyOf".to_string()
                } else {
                    k.clone()
                };
                out.insert(target_key, normalize_value(v));
            }
            if is_array_schema(&out) && !out.contains_key("items") {
                out.insert("items".to_string(), json!({ "type": "string" }));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_mcp_input_schema;
    use serde_json::Value;

    fn assert_wire_schema_valid(tool_id: &str, value: &Value, path: &str) {
        match value {
            Value::Array(items) => {
                for (idx, item) in items.iter().enumerate() {
                    assert_wire_schema_valid(tool_id, item, &format!("{path}[{idx}]"));
                }
            }
            Value::Object(map) => {
                let is_array = match map.get("type") {
                    Some(Value::String(t)) => t == "array",
                    Some(Value::Array(ts)) => ts.iter().any(|v| v.as_str() == Some("array")),
                    _ => false,
                };
                if is_array {
                    assert!(
                        map.contains_key("items"),
                        "tool `{tool_id}` array schema at `{path}` is missing `items`"
                    );
                }
                assert!(
                    !map.contains_key("oneOf"),
                    "tool `{tool_id}` schema at `{path}` still contains `oneOf`"
                );
                for (k, v) in map {
                    assert_wire_schema_valid(tool_id, v, &format!("{path}.{k}"));
                }
            }
            _ => {}
        }
    }

    #[test]
    fn tex_audit_wire_schema_adds_string_items_without_changing_def_hash() {
        let def = research_tools::tex_audit::tex_audit_def();
        let before_hash = def.def_hash();
        let wire = Value::Object(normalize_mcp_input_schema(&def.input_schema));
        for field in ["quotes", "withdrawn_arxiv_ids", "retracted_dois"] {
            assert_eq!(
                wire["properties"][field]["items"]["type"],
                Value::String("string".to_string()),
                "expected string items for tex_audit.{field}"
            );
        }
        assert_eq!(def.def_hash(), before_hash);
        assert_eq!(
            before_hash,
            "4b4b39fa65ed09bde63435dd2662f8699f5f040f5772368b70808113d7595888"
        );
    }

    #[test]
    fn all_registered_and_verifier_tool_wire_schemas_are_gemini_compatible() {
        let mut defs = research_tools::all_research_tool_defs();
        defs.push(tools::builtin::ledger_note_def());
        defs.push(tools::builtin::session_title_def());
        defs.push(tools::builtin::sympy_eval_def());
        defs.push(research_tools::solve_verifier_core::report_verdict_tool_def());
        for def in &defs {
            let wire = Value::Object(normalize_mcp_input_schema(&def.input_schema));
            assert_wire_schema_valid(&def.id, &wire, "$");
        }
        let rv = research_tools::solve_verifier_core::report_verdict_tool_def();
        let rv_wire = Value::Object(normalize_mcp_input_schema(&rv.input_schema));
        let issues_items = &rv_wire["properties"]["verdicts"]["items"]["properties"]["issues"]["items"];
        assert!(issues_items.get("anyOf").is_some(), "report_verdict issues.items should use anyOf");
        assert!(issues_items.get("oneOf").is_none());
    }
}
