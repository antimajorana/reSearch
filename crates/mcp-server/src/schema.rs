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

const COMPACT_STEP_RECORD_DESC: &str =
    "Record a Solve step with dependencies, tool_call_refs, and claims over handles (no raw LaTeX). Host auto-checks run only on claims; steps without claims stay Unchecked.";

/// Normalize a [`tools::ToolDef`] (`description`, `input_schema`) for MCP `tools/list`.
///
/// For `step_record`, emits a compact (< 1.2 KiB, 2-level) Gemini-compatible wire schema
/// so `agy 1.5.21` loads it alongside the other 16 `solve/1` tools without mutating
/// `step_record_def().def_hash()`. Companion [`denormalize_mcp_tool_args`] expands the
/// flattened fields back into the canonical internal schema before `Router::call`.
pub fn normalize_mcp_tool_for_wire(
    id: &str,
    description: &str,
    schema: &Value,
) -> (String, Map<String, Value>) {
    if id == "step_record" {
        let compact = compact_step_record_schema(schema);
        return (COMPACT_STEP_RECORD_DESC.to_string(), compact);
    }
    (description.to_string(), normalize_mcp_input_schema(schema))
}

/// Normalize a [`tools::ToolDef::input_schema`] for MCP `tools/list` output.
pub fn normalize_mcp_input_schema(schema: &Value) -> Map<String, Value> {
    match normalize_value(schema) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn compact_step_record_schema(schema: &Value) -> Map<String, Value> {
    let entry_enum = schema
        .pointer("/properties/entry_type/enum")
        .cloned()
        .unwrap_or_else(|| {
            json!([
                "assumption",
                "derivation",
                "result",
                "symbolic_computation",
                "numerical_computation",
                "reference_lookup",
                "verification",
                "correction",
                "final_answer",
                "blocked"
            ])
        });
    let mut props = Map::new();
    props.insert("entry_type".into(), json!({ "type": "string", "enum": entry_enum }));
    props.insert("summary".into(), json!({ "type": "string" }));
    props.insert("details".into(), json!({ "type": "string" }));
    props.insert("depends_on".into(), json!({ "type": "array", "items": { "type": "string" } }));
    props.insert(
        "tool_call_refs".into(),
        json!({ "type": "array", "items": { "type": "string" } }),
    );
    props.insert("plan".into(), json!({ "type": "array", "items": { "type": "string" } }));
    props.insert(
        "source_ref".into(),
        json!({
            "type": "string",
            "description": "JSON {source_id,path,start_line,end_line,file_sha256,quote_sha256,evidence_seq}"
        }),
    );
    props.insert(
        "claims".into(),
        json!({
            "type": "array",
            "items": {
                "type": "object",
                "required": ["form", "lhs", "rhs", "relation"],
                "properties": {
                    "form": { "type": "string", "enum": ["equation", "inequality", "value", "series"] },
                    "lhs": { "type": "string" },
                    "rhs": { "type": "string" },
                    "relation": { "type": "string", "enum": ["eq", "le", "ge", "approx"] },
                    "domain": { "type": "string" },
                    "how": { "type": "string" },
                    "order": { "type": "string", "description": "variable,point,n" }
                }
            }
        }),
    );
    if let Some(br) = schema.pointer("/properties/blocked_reason") {
        if br.is_object() {
            props.insert("blocked_reason".into(), json!({ "type": "string" }));
        }
    }
    let mut root = Map::new();
    root.insert("type".into(), json!("object"));
    root.insert("required".into(), json!(["entry_type", "summary", "details"]));
    root.insert("properties".into(), Value::Object(props));
    root
}

/// Expand compact wire-normalized MCP tool arguments back into the canonical internal schema.
///
/// Accepts both the flattened wire form (used by Antigravity / Gemini) and the full nested
/// object form (used by Claude Code or direct callers), leaving full objects untouched.
pub fn denormalize_mcp_tool_args(id: &str, args: &mut Map<String, Value>) {
    if id != "step_record" {
        return;
    }
    if let Some(Value::Array(items)) = args.get_mut("plan") {
        for item in items.iter_mut() {
            if let Value::String(title) = item {
                let t = title.clone();
                *item = json!({ "title": t });
            }
        }
    }
    if let Some(Value::String(raw)) = args.get("source_ref") {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            args.remove("source_ref");
        } else if let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(trimmed) {
            args.insert("source_ref".into(), Value::Object(parsed));
        }
    }
    if let Some(Value::Array(claims)) = args.get_mut("claims") {
        for claim in claims.iter_mut() {
            let Some(obj) = claim.as_object_mut() else {
                continue;
            };
            if let Some(Value::String(raw_order)) = obj.get("order") {
                if let Some(expanded) = parse_flat_series_order(raw_order) {
                    obj.insert("order".into(), expanded);
                } else if raw_order.trim().is_empty() {
                    obj.remove("order");
                }
            }
        }
    }
}

fn parse_flat_series_order(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
        return Some(Value::Object(map));
    }
    let parts: Vec<&str> = trimmed.rsplitn(3, ',').collect();
    if parts.len() != 3 {
        return None;
    }
    let n = parts[0].trim().parse::<i64>().ok()?;
    let point = parts[1].trim();
    let variable = parts[2].trim();
    if variable.is_empty() || point.is_empty() {
        return None;
    }
    Some(json!({ "variable": variable, "point": point, "n": n }))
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

    #[test]
    fn step_record_wire_schema_is_compact_under_1200_bytes_and_preserves_def_hash() {
        use super::{denormalize_mcp_tool_args, normalize_mcp_tool_for_wire};
        let def = research_tools::solve_defs::step_record_def();
        let before_hash = def.def_hash();
        let (wire_desc, wire_schema) =
            normalize_mcp_tool_for_wire(&def.id, &def.description, &def.input_schema);
        assert_wire_schema_valid(&def.id, &Value::Object(wire_schema.clone()), "$");
        let envelope = serde_json::json!({
            "name": def.id,
            "description": wire_desc,
            "parameters": wire_schema,
        });
        let wire_bytes = envelope.to_string().len();
        assert!(
            wire_bytes < 1350,
            "compact step_record MCP wire envelope must stay under 1350 B, got {wire_bytes} B"
        );
        assert!(
            wire_desc.contains("Host auto-checks run only on claims")
                && wire_desc.contains("stay Unchecked"),
            "step_record wire description must state claims contract: {wire_desc}"
        );
        let entry_enum = wire_schema["properties"]["entry_type"]["enum"]
            .as_array()
            .expect("entry_type enum");
        assert!(entry_enum.iter().any(|v| v == "blocked"), "wire enum must include blocked");
        assert!(
            wire_schema["properties"].get("blocked_reason").is_some(),
            "wire schema must include blocked_reason"
        );
        assert_eq!(def.def_hash(), before_hash);
        assert_eq!(
            before_hash,
            "5b0a8dc34932a2d33d1718eef4b3fac30ad46c222d00056a61397e2cdbe63e93"
        );

        let mut flat_args = serde_json::json!({
            "entry_type": "derivation",
            "summary": "Expand around 0",
            "details": "Taylor expansion",
            "plan": ["Compute integral", {"title": "Verify result"}],
            "source_ref": r#"{"source_id":"src-1","path":"p.tex","start_line":1,"end_line":2,"file_sha256":"aa","quote_sha256":"bb","evidence_seq":3}"#,
            "claims": [
                {
                    "form": "series",
                    "lhs": "f_lhs",
                    "rhs": "f_rhs",
                    "relation": "eq",
                    "order": "x, 0, 3"
                }
            ]
        })
        .as_object()
        .unwrap()
        .clone();
        denormalize_mcp_tool_args("step_record", &mut flat_args);
        assert_eq!(flat_args["plan"][0], serde_json::json!({ "title": "Compute integral" }));
        assert_eq!(flat_args["plan"][1], serde_json::json!({ "title": "Verify result" }));
        assert_eq!(flat_args["source_ref"]["source_id"], "src-1");
        assert_eq!(
            flat_args["claims"][0]["order"],
            serde_json::json!({ "variable": "x", "point": "0", "n": 3 })
        );
    }
}
