//! Parallel multi-agent approach swarm (`explore_approaches`) for Solve mode.
//! Launches 2..=4 distinct approach branches concurrently with isolated Python workers
//! and a capped shared [`SwarmBoard`] for lemmas, counterexamples, and obstructions.

use crate::delegate::{clip_chars, collect_text, extract_usage_tokens, CancelOnlyObserver};
use crate::runner::validate_turn;
use crate::transport::{
    CancelToken, ContentBlock, Message, ModelRequest, Role, StopReason, ToolSpec, Transport,
    TransportErrorKind,
};
use crate::verifier_tools::{IsolatedWorkerFactory, LazyIsolatedWorker};
use ledger::Ledger;
use research_tools::proof_dag::{read_proof_dag, ProofStatus};
use research_tools::solve_exprs::{run_expr_show, stage_exprs_in};
use research_tools::ResearchEnv;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tools::canon::canonical_json;

pub const EXPLORE_APPROACHES: &str = "explore_approaches";
pub const MAX_SWARM_BRANCHES: usize = 4;
pub const SWARM_BRANCH_MAX_TURNS: u32 = 6;
pub const SWARM_EVENT_KIND: &str = "solve.swarm";
const MAX_BOARD_ENTRIES: usize = 32;
const MAX_BOARD_TEXT_CHARS: usize = 1_200;
const SWARM_TOOL_OUTPUT_CHARS: usize = 6_000;
const MAX_SUMMARY_CHARS: usize = 600;
const JACCARD_LIMIT: f64 = 0.75;

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "that", "this", "into", "using", "use", "via", "over", "under", "then",
    "than", "are", "was", "were", "been", "being", "have", "has", "had", "can", "will", "would", "should", "could",
    "may", "might", "about", "after", "before", "between", "through", "by", "of", "to", "in", "on", "at", "as", "is",
    "it", "or", "an", "be", "do", "we", "no", "not", "if",
];

pub fn explore_approaches_tool_spec() -> ToolSpec {
    ToolSpec {
        name: EXPLORE_APPROACHES.to_string(),
        description: format!(
            "Launch 2..={MAX_SWARM_BRANCHES} distinct approach branches in parallel, each with an \
             isolated Python worker and a shared board for lemmas, counterexamples, and obstructions."
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "problem": { "type": "string", "description": "Mathematical or physics problem." },
                "approaches": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": MAX_SWARM_BRANCHES, "description": "2..=4 distinct strategies (pairwise Jaccard <= 0.75)." },
                "context": { "type": "string", "description": "Optional definitions or step IDs." }
            },
            "required": ["problem", "approaches"], "additionalProperties": false
        }),
    }
}

fn normalized_tokens(s: &str) -> BTreeSet<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| tok.len() >= 2 && !STOPWORDS.contains(tok))
        .map(str::to_string)
        .collect()
}

/// Reject fewer than 2, more than 4, empty, or near-duplicate approaches (`Jaccard > 0.75`).
pub fn check_distinct_approaches(approaches: &[String]) -> Result<(), String> {
    if !(2..=MAX_SWARM_BRANCHES).contains(&approaches.len()) {
        return Err(format!("`approaches` must contain 2..={MAX_SWARM_BRANCHES} entries (got {})", approaches.len()));
    }
    let mut trimmed = Vec::with_capacity(approaches.len());
    let mut sets = Vec::with_capacity(approaches.len());
    for (idx, raw) in approaches.iter().enumerate() {
        let t = raw.trim();
        if t.is_empty() {
            return Err(format!("approach {} must be a non-empty string", idx + 1));
        }
        sets.push(normalized_tokens(t));
        trimmed.push(t.to_ascii_lowercase());
    }
    for i in 0..sets.len() {
        for j in (i + 1)..sets.len() {
            let inter = sets[i].intersection(&sets[j]).count() as f64;
            let union = sets[i].union(&sets[j]).count() as f64;
            let jaccard = if union == 0.0 { if trimmed[i] == trimmed[j] { 1.0 } else { 0.0 } } else { inter / union };
            if jaccard > JACCARD_LIMIT {
                return Err(format!(
                    "approaches {} and {} are too similar (Jaccard {jaccard:.2} > {JACCARD_LIMIT:.2}); \
                     propose genuinely distinct strategies, coordinates, or representations",
                    i + 1, j + 1
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardEntry {
    pub id: usize,
    pub branch_index: usize,
    pub kind: String,
    pub summary: String,
    pub equation_or_witness: String,
}

#[derive(Clone, Default)]
pub struct SwarmBoard {
    entries: Arc<Mutex<Vec<BoardEntry>>>,
}

impl SwarmBoard {
    pub fn post(&self, branch_index: usize, kind: &str, summary: &str, equation_or_witness: &str) -> BoardEntry {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let clipped_summary = clip_chars(summary.trim(), MAX_BOARD_TEXT_CHARS);
        let clipped_eq = clip_chars(equation_or_witness.trim(), MAX_BOARD_TEXT_CHARS);
        let kind = match kind.trim() { "counterexample" => "counterexample", "obstruction" => "obstruction", _ => "lemma" }.into();
        if guard.len() >= MAX_BOARD_ENTRIES {
            return BoardEntry { id: 0, branch_index, kind, summary: clipped_summary, equation_or_witness: clipped_eq };
        }
        let entry = BoardEntry { id: guard.len() + 1, branch_index, kind, summary: clipped_summary, equation_or_witness: clipped_eq };
        guard.push(entry.clone());
        entry
    }

    pub fn read_since(&self, after_id: usize) -> Vec<BoardEntry> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|e| e.id > after_id).cloned().collect()
    }

    pub fn snapshot(&self) -> Vec<BoardEntry> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub struct SolveSwarmRunCtx<'a> {
    pub transport: &'a dyn Transport,
    pub model: String,
    pub max_tokens: u32,
    pub ledger: &'a Ledger,
    pub env: Arc<ResearchEnv>,
    pub session: &'a str,
    pub factory: &'a Arc<dyn IsolatedWorkerFactory>,
    pub cancel: Option<&'a CancelToken>,
    pub conventions: Option<&'a str>,
}

struct SwarmShared<'a> {
    transport: &'a dyn Transport,
    model: &'a str,
    max_tokens: u32,
    env: &'a Arc<ResearchEnv>,
    session: &'a str,
    factory: &'a Arc<dyn IsolatedWorkerFactory>,
    cancel: Option<&'a CancelToken>,
    conventions: Option<&'a str>,
    problem: &'a str,
    context: Option<&'a str>,
    total: usize,
    staged_exprs: &'a BTreeMap<String, String>,
    board: &'a SwarmBoard,
    tools: &'a [ToolSpec],
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchMetrics {
    pub sympy_ok_calls: u32,
    pub witnessed_lemmas_posted: u32,
    pub verified_checks_passed: u32,
    pub verified_checks_failed: u32,
    pub lean_verified_count: u32,
}

pub fn compute_mechanical_score(ok: bool, m: &BranchMetrics) -> i64 {
    100 * (m.lean_verified_count as i64)
        + 30 * (m.verified_checks_passed as i64)
        + (10 * (m.sympy_ok_calls as i64)).min(30)
        + (5 * (m.witnessed_lemmas_posted as i64)).min(15)
        - 25 * (m.verified_checks_failed as i64)
        - if ok { 0 } else { 25 }
}

struct BranchOutcome {
    index: usize,
    approach: String,
    ok: bool,
    turns: u32,
    input_tokens: u64,
    output_tokens: u64,
    tools_used: Vec<String>,
    metrics: BranchMetrics,
    mechanical_score: i64,
    final_text: String,
    transcript: Vec<Value>,
    error: Option<String>,
}

const FORBIDDEN_IDENTITY_WORDS: &[&str] = &[
    "import", "exec", "eval", "open", "compile", "getattr", "setattr", "delattr", "hasattr",
    "globals", "locals", "vars", "dir", "input", "breakpoint", "system", "popen", "subprocess",
    "os", "sys", "builtins", "lambda", "def", "class", "for", "while", "with", "try", "except",
    "raise", "yield", "return", "from", "pass", "del", "print", "type", "object", "dict", "list",
    "tuple", "set", "str", "repr", "format", "bytes", "memoryview", "range", "map", "filter",
];

pub(crate) fn validate_identity_side(raw: &str) -> Result<&str, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() || trimmed.len() > 512 {
        return Err("expression must be non-empty ASCII up to 512 characters");
    }
    let bytes = trimmed.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        let allowed = b.is_ascii_alphanumeric()
            || matches!(b, b'+' | b'-' | b'*' | b'/' | b'^' | b'(' | b')' | b',' | b' ');
        let decimal_dot = b == b'.' && i > 0 && i + 1 < bytes.len() && bytes[i - 1].is_ascii_digit() && bytes[i + 1].is_ascii_digit();
        if !allowed && !decimal_dot {
            return Err("unsupported or unsafe character in identity expression");
        }
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() { i += 1; }
            if FORBIDDEN_IDENTITY_WORDS.iter().any(|bad| bad.eq_ignore_ascii_case(&trimmed[start..i])) {
                return Err("unsafe keyword or identifier in identity expression");
            }
        } else { i += 1; }
    }
    Ok(trimmed)
}

fn build_verify_identity_script(lhs: &str, rhs: &str) -> Result<String, String> {
    let lhs_json = serde_json::to_string(lhs).map_err(|e| e.to_string())?;
    let rhs_json = serde_json::to_string(rhs).map_err(|e| e.to_string())?;
    Ok(format!(
        r#"# SWARM_VERIFY_IDENTITY
import json, re, sympy
from sympy.parsing.sympy_parser import parse_expr, standard_transformations, implicit_multiplication_application, convert_xor
_LOCAL = {{"sin": sympy.sin, "cos": sympy.cos, "tan": sympy.tan, "cot": sympy.cot, "sec": sympy.sec, "csc": sympy.csc, "asin": sympy.asin, "acos": sympy.acos, "atan": sympy.atan, "atan2": sympy.atan2, "sinh": sympy.sinh, "cosh": sympy.cosh, "tanh": sympy.tanh, "exp": sympy.exp, "log": sympy.log, "ln": sympy.log, "sqrt": sympy.sqrt, "Abs": sympy.Abs, "abs": sympy.Abs, "pi": sympy.pi, "E": sympy.E, "e": sympy.E, "I": sympy.I, "Rational": sympy.Rational, "diff": sympy.diff, "integrate": sympy.integrate, "simplify": sympy.simplify, "expand": sympy.expand, "factor": sympy.factor, "trigsimp": sympy.trigsimp}}
_GLOBAL = {{"__builtins__": {{}}, "Integer": sympy.Integer, "Float": sympy.Float, "Rational": sympy.Rational, "Symbol": sympy.Symbol}}
_TRANS = standard_transformations + (implicit_multiplication_application, convert_xor)
def _parse(s):
    loc = dict(_LOCAL)
    for t in re.findall(r"[A-Za-z][A-Za-z0-9]*", s):
        if t not in loc: loc[t] = sympy.Symbol(t)
    return parse_expr(s, local_dict=loc, global_dict=_GLOBAL, transformations=_TRANS)
def _run():
    d = _parse({lhs_json}) - _parse({rhs_json})
    s = sympy.simplify(d)
    if s == 0 or sympy.simplify(sympy.expand(s)) == 0 or sympy.simplify(sympy.expand_trig(sympy.expand(s))) == 0:
        return {{"ok": True, "holds": True, "method": "symbolic"}}
    syms = sorted(s.free_symbols, key=lambda x: x.name)
    samples = [sympy.Rational(1, 2), sympy.Rational(3, 2), 2, -1, 3]
    for i in range(len(samples)):
        pt = {{sym: samples[(i + j) % len(samples)] for j, sym in enumerate(syms)}}
        try:
            v = complex(s.subs(pt).evalf())
            if abs(v) > 1e-7 and v == v and abs(v) < 1e30:
                return {{"ok": True, "holds": False, "residual": str(s)[:160], "witness": ", ".join(f"{{k}}={{pt[k]}}" for k in syms)}}
        except Exception:
            continue
    return {{"ok": True, "holds": False, "residual": str(s)[:160], "witness": None}}
try: print(json.dumps(_run()))
except Exception as exc: print(json.dumps({{"ok": False, "error": str(exc)[:200]}}))
"#
    ))
}

fn spec(name: &str, desc: &str, schema: Value) -> ToolSpec {
    ToolSpec { name: name.into(), description: desc.into(), input_schema: schema }
}

fn swarm_tool_specs() -> Vec<ToolSpec> {
    vec![
        spec("sympy_eval", "Run Python/SymPy in an isolated branch worker; session handles are staged via expr(name).",
            json!({ "type": "object", "properties": { "code": { "type": "string" } }, "required": ["code"], "additionalProperties": false })),
        spec("verify_identity", "Check a symbolic identity `lhs == rhs` inside the isolated SymPy worker.",
            json!({ "type": "object", "properties": { "lhs": { "type": "string", "maxLength": 512 }, "rhs": { "type": "string", "maxLength": 512 } }, "required": ["lhs", "rhs"], "additionalProperties": false })),
        spec("lean_goal_check", "Type-check a Lean 4 snippet and audit axioms (20s timeout).",
            json!({ "type": "object", "properties": { "code": { "type": "string", "maxLength": 65536 }, "declarations": { "type": "array", "items": { "type": "string", "maxLength": 256 }, "maxItems": 64 }, "allow_custom_axioms": { "type": "boolean" } }, "required": ["code"], "additionalProperties": false })),
        spec("board_post", "Post a lemma, counterexample, or obstruction to the shared swarm board.",
            json!({ "type": "object", "properties": {
                "kind": { "type": "string", "enum": ["lemma", "counterexample", "obstruction"] },
                "summary": { "type": "string", "maxLength": MAX_BOARD_TEXT_CHARS },
                "equation_or_witness": { "type": "string", "maxLength": MAX_BOARD_TEXT_CHARS }
            }, "required": ["kind", "summary"], "additionalProperties": false })),
        spec("board_read", "Read findings posted by parallel branches after `after_id`.",
            json!({ "type": "object", "properties": { "after_id": { "type": "integer", "minimum": 0 } }, "additionalProperties": false })),
        spec("expr_show", "List or inspect saved `solve.expr` handles (read-only).",
            json!({ "type": "object", "properties": {
                "name": { "type": "string" }, "version": { "type": "integer", "minimum": 1 },
                "form": { "type": "string", "enum": ["latex", "str", "srepr"] },
                "include_srepr": { "type": "boolean" }, "max_chars": { "type": "integer", "minimum": 1, "maximum": 4000 }
            }, "additionalProperties": false })),
        spec("ledger_query", "Read session Proof DAG entries via a read-only ledger handle.",
            json!({ "type": "object", "properties": {
                "entry_id": { "type": "string" }, "include_superseded": { "type": "boolean" }
            }, "additionalProperties": false })),
    ]
}

fn with_ro_ledger(env: &ResearchEnv, f: impl FnOnce(&Ledger) -> Result<Value, String>) -> (bool, String) {
    match Ledger::open_readonly(&env.data_dir) {
        Ok(Some(ro)) => match f(&ro) {
            Ok(v) => (false, clip_chars(&canonical_json(&v), SWARM_TOOL_OUTPUT_CHARS)),
            Err(e) => (true, format!("ERROR: {e}")),
        },
        Ok(None) => (true, "ERROR: read-only ledger unavailable".into()),
        Err(e) => (true, format!("ERROR: failed to open read-only ledger: {e}")),
    }
}

fn dispatch_swarm_tool(idx: usize, name: &str, input: &Value, worker: &LazyIsolatedWorker, sh: &SwarmShared<'_>, metrics: &mut BranchMetrics) -> (bool, String) {
    match name {
        "sympy_eval" => {
            let Some(code) = input.get("code").and_then(Value::as_str) else { return (true, "ERROR: `code` must be a string".into()); };
            let exprs_arg = (!sh.staged_exprs.is_empty()).then_some(sh.staged_exprs);
            match worker.evaluate(code, exprs_arg, None) {
                Ok(out) => {
                    let mut val = out.result;
                    if val.get("error").is_none_or(Value::is_null) { metrics.sympy_ok_calls = metrics.sympy_ok_calls.saturating_add(1); }
                    if let Some(obj) = val.as_object_mut() { obj.insert("process".into(), json!(format!("swarm_b{}", idx + 1))); }
                    (false, clip_chars(&canonical_json(&val), SWARM_TOOL_OUTPUT_CHARS))
                }
                Err(e) => (true, format!("ERROR: isolated Python worker unavailable: {e}")),
            }
        }
        "verify_identity" => {
            let (Some(lhs_raw), Some(rhs_raw)) = (input.get("lhs").and_then(Value::as_str), input.get("rhs").and_then(Value::as_str)) else {
                metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                return (true, "ERROR: `lhs` and `rhs` must be strings".into());
            };
            let (lhs, rhs) = match (validate_identity_side(lhs_raw), validate_identity_side(rhs_raw)) {
                (Ok(l), Ok(r)) => (l, r),
                (Err(e), _) | (_, Err(e)) => {
                    metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                    return (true, format!("ERROR: {e}"));
                }
            };
            let script = match build_verify_identity_script(lhs, rhs) {
                Ok(s) => s,
                Err(e) => { metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1); return (true, format!("ERROR: {e}")); }
            };
            match worker.evaluate(&script, None, None) {
                Ok(out) => {
                    let parsed = out.result.get("stdout").and_then(Value::as_str)
                        .and_then(|s| s.lines().rev().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok()))
                        .or_else(|| out.result.get("holds").and_then(Value::as_bool).map(|_| out.result.clone()));
                    match parsed {
                        Some(v) if v.get("ok") == Some(&json!(true)) && v.get("holds") == Some(&json!(true)) => {
                            metrics.verified_checks_passed = metrics.verified_checks_passed.saturating_add(1);
                            (false, clip_chars(&canonical_json(&v), SWARM_TOOL_OUTPUT_CHARS))
                        }
                        Some(v) => {
                            metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                            (false, clip_chars(&canonical_json(&v), SWARM_TOOL_OUTPUT_CHARS))
                        }
                        None => {
                            metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                            (true, clip_chars(&canonical_json(&out.result), SWARM_TOOL_OUTPUT_CHARS))
                        }
                    }
                }
                Err(e) => { metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1); (true, format!("ERROR: {e}")) }
            }
        }
        "lean_goal_check" => {
            let Some(code) = input.get("code").and_then(Value::as_str) else {
                metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                return (true, "ERROR: `code` must be a string".into());
            };
            let mut args = serde_json::Map::new();
            args.insert("code".into(), json!(code));
            args.insert("timeout_s".into(), json!(20));
            if let Some(d) = input.get("declarations") { args.insert("declarations".into(), d.clone()); }
            if let Some(a) = input.get("allow_custom_axioms") { args.insert("allow_custom_axioms".into(), a.clone()); }
            match research_tools::lean_axiom_audit::run_lean_verify(sh.env, sh.session, &Value::Object(args)) {
                Ok(v) => {
                    let status = v.get("status").and_then(Value::as_str).unwrap_or("");
                    if v.get("ok") == Some(&json!(true)) {
                        metrics.lean_verified_count = metrics.lean_verified_count.saturating_add(1);
                    } else if status != "lean_unavailable" {
                        metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1);
                    }
                    (false, clip_chars(&canonical_json(&v), SWARM_TOOL_OUTPUT_CHARS))
                }
                Err(e) => { metrics.verified_checks_failed = metrics.verified_checks_failed.saturating_add(1); (true, format!("ERROR: {e}")) }
            }
        }
        "board_post" => {
            let kind = input.get("kind").and_then(Value::as_str).unwrap_or("");
            if !matches!(kind, "lemma" | "counterexample" | "obstruction") {
                return (true, "ERROR: `kind` must be `lemma`, `counterexample`, or `obstruction`".into());
            }
            let summary = input.get("summary").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if summary.is_empty() { return (true, "ERROR: `summary` must be a non-empty string".into()); }
            let eq = input.get("equation_or_witness").and_then(Value::as_str).unwrap_or("");
            let entry = sh.board.post(idx, kind, summary, eq);
            if entry.id == 0 { (true, format!("ERROR: swarm board is full (max {MAX_BOARD_ENTRIES} entries)")) }
            else {
                if kind == "lemma" && !eq.trim().is_empty() {
                    metrics.witnessed_lemmas_posted = metrics.witnessed_lemmas_posted.saturating_add(1);
                }
                (false, canonical_json(&json!(entry)))
            }
        }
        "board_read" => {
            let after_id = match input.get("after_id") {
                None | Some(Value::Null) => 0usize,
                Some(v) => match v.as_u64() { Some(n) => n as usize, None => return (true, "ERROR: `after_id` must be a non-negative integer".into()) },
            };
            let entries = sh.board.read_since(after_id);
            (false, canonical_json(&json!({ "count": entries.len(), "entries": entries })))
        }
        "expr_show" => with_ro_ledger(sh.env, |ro| run_expr_show(ro, sh.session, input)),
        "ledger_query" => with_ro_ledger(sh.env, |ro| {
            let dag = read_proof_dag(ro, sh.session)?;
            if let Some(eid) = input.get("entry_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                let e = dag.entries.into_iter().find(|e| e.entry_id == eid).ok_or_else(|| format!("proof entry `{eid}` not found"))?;
                return Ok(json!(e));
            }
            let inc = input.get("include_superseded").and_then(Value::as_bool).unwrap_or(true);
            let entries: Vec<_> = dag.entries.into_iter().filter(|e| inc || e.status != ProofStatus::Superseded).collect();
            Ok(json!({ "session": dag.session, "entries": entries, "edges": dag.edges }))
        }),
        other => (true, format!("DENIED: tool `{other}` is not permitted in solve swarm")),
    }
}

fn run_branch(idx: usize, approach: &str, sh: &SwarmShared<'_>) -> BranchOutcome {
    let worker = LazyIsolatedWorker::new(Arc::clone(sh.factory), sh.session, format!("swarm_b{}", idx + 1));
    let mut sys = format!(
        "You are Solve Swarm branch {}/{}. Test only your assigned strategy using `sympy_eval`, `verify_identity`, \
         `lean_goal_check`, `expr_show`, `ledger_query`, `board_post`, and `board_read`. Post concrete lemmas, \
         counterexamples, or obstructions promptly so teammates can use them. Do not claim unexecuted checks.",
        idx + 1, sh.total
    );
    if let Some(conv) = sh.conventions.map(str::trim).filter(|s| !s.is_empty()) {
        sys.push_str(&format!("\n\n<pinned_conventions>\n{conv}\n</pinned_conventions>"));
    }
    let mut user_msg = format!("Problem:\n{}\n\nAssigned Approach ({}/{}):\n{approach}", sh.problem, idx + 1, sh.total);
    if let Some(c) = sh.context { user_msg.push_str(&format!("\n\nContext:\n{c}")); }
    let mut messages = vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: user_msg.clone() }] }];
    let mut transcript = vec![json!({ "role": "user", "text": user_msg })];
    let (mut ok, mut turns, mut total_in, mut total_out) = (false, 0u32, 0u64, 0u64);
    let (mut final_text, mut error, mut tools_used) = (String::new(), None, Vec::<String>::new());
    let mut metrics = BranchMetrics::default();

    for turn in 1..=SWARM_BRANCH_MAX_TURNS {
        if sh.cancel.is_some_and(CancelToken::is_cancelled) { error = Some("stopped by user".into()); break; }
        turns = turn;
        let req = ModelRequest { model: sh.model.to_string(), system: Some(sys.clone()), messages: messages.clone(), tools: sh.tools.to_vec(), max_tokens: sh.max_tokens, reasoning_effort: None };
        let prepared = match crate::admission::admit_and_prepare(sh.transport, &req) { Ok(p) => p, Err(e) => { error = Some(e.to_string()); break; } };
        let mut obs = CancelOnlyObserver(sh.cancel);
        let resp = match sh.transport.send_prepared_streaming(&prepared, &mut obs) {
            Ok(r) => r,
            Err(e) if e.kind == TransportErrorKind::Cancelled => { error = Some("stopped by user".into()); break; }
            Err(e) => { error = Some(e.to_string()); break; }
        };
        let (in_tok, out_tok) = extract_usage_tokens(&resp.usage);
        total_in = total_in.saturating_add(in_tok);
        total_out = total_out.saturating_add(out_tok);
        transcript.push(json!({ "turn": turn, "stop_reason": resp.stop_reason.as_str(), "content": resp.content }));
        if let Some(reason) = validate_turn(&resp) { error = Some(reason); break; }
        match resp.stop_reason {
            StopReason::EndTurn | StopReason::StopSequence => { final_text = collect_text(&resp.content); ok = true; break; }
            StopReason::Refusal => { final_text = collect_text(&resp.content); error = Some("swarm branch refused request".into()); break; }
            StopReason::ToolUse => {
                if turn == SWARM_BRANCH_MAX_TURNS {
                    final_text = collect_text(&resp.content);
                    error = Some(format!("swarm branch reached max_turns ({SWARM_BRANCH_MAX_TURNS})"));
                    break;
                }
                messages.push(Message { role: Role::Assistant, content: resp.content.clone() });
                let mut results = Vec::new();
                for block in &resp.content {
                    let ContentBlock::ToolUse { id, name, input } = block else { continue };
                    if sh.cancel.is_some_and(CancelToken::is_cancelled) { error = Some("stopped by user".into()); break; }
                    if !tools_used.iter().any(|t| t == name) { tools_used.push(name.clone()); }
                    let (is_err, txt) = dispatch_swarm_tool(idx, name, input, &worker, sh, &mut metrics);
                    transcript.push(json!({ "turn": turn, "tool_result": name, "is_error": is_err, "content": txt }));
                    results.push(ContentBlock::ToolResult { tool_use_id: id.clone(), is_error: is_err, content: txt });
                }
                if error.is_some() { break; }
                messages.push(Message { role: Role::User, content: results });
            }
            StopReason::MaxTokens | StopReason::PauseTurn | StopReason::Other(_) => unreachable!(),
        }
    }
    drop(worker);
    let mechanical_score = compute_mechanical_score(ok, &metrics);
    BranchOutcome { index: idx, approach: approach.into(), ok, turns, input_tokens: total_in, output_tokens: total_out, tools_used, metrics, mechanical_score, final_text, transcript, error }
}

/// Run 2..=4 distinct approach branches in parallel, emit one `solve.swarm` v1 event, and return a compact summary.
pub fn run_solve_swarm(ctx: &SolveSwarmRunCtx<'_>, input: &Value) -> Result<Value, String> {
    let problem = input.get("problem").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if problem.is_empty() { return Err("`problem` must be a non-empty string".into()); }
    let arr = input.get("approaches").and_then(Value::as_array).ok_or("`approaches` must be an array of 2..=4 strings")?;
    let approaches: Vec<String> = arr.iter().map(|v| v.as_str().map(|s| s.trim().to_string()).ok_or("every entry in `approaches` must be a string")).collect::<Result<_, _>>()?;
    check_distinct_approaches(&approaches)?;
    let context = input.get("context").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let staged_exprs = stage_exprs_in(ctx.ledger, ctx.session).unwrap_or_default();
    let (board, tools) = (SwarmBoard::default(), swarm_tool_specs());
    let shared = SwarmShared {
        transport: ctx.transport, model: &ctx.model, max_tokens: ctx.max_tokens, env: &ctx.env,
        session: ctx.session, factory: ctx.factory, cancel: ctx.cancel, conventions: ctx.conventions,
        problem, context, total: approaches.len(), staged_exprs: &staged_exprs, board: &board, tools: &tools,
    };
    let shared_ref = &shared;
    let outcomes: Vec<BranchOutcome> = std::thread::scope(|s| {
        let handles: Vec<_> = approaches.iter().enumerate().map(|(idx, app)| s.spawn(move || run_branch(idx, app, shared_ref))).collect();
        handles.into_iter().enumerate().map(|(idx, h)| h.join().unwrap_or_else(|_| BranchOutcome {
            index: idx, approach: approaches[idx].clone(), ok: false, turns: 0, input_tokens: 0, output_tokens: 0,
            tools_used: Vec::new(), metrics: BranchMetrics::default(), mechanical_score: compute_mechanical_score(false, &BranchMetrics::default()),
            final_text: String::new(), transcript: Vec::new(), error: Some("swarm branch panicked".into()),
        })).collect()
    });
    let recommended_branch = outcomes
        .iter()
        .filter(|b| b.ok)
        .max_by(|a, b| a.mechanical_score.cmp(&b.mechanical_score).then_with(|| b.index.cmp(&a.index)))
        .map(|b| b.index);
    let mut branches_json = Vec::with_capacity(outcomes.len());
    for b in &outcomes {
        let blob_bytes = serde_json::to_vec(&json!({
            "index": b.index, "approach": b.approach, "ok": b.ok, "turns": b.turns, "tools_used": b.tools_used,
            "sympy_ok_calls": b.metrics.sympy_ok_calls, "witnessed_lemmas_posted": b.metrics.witnessed_lemmas_posted,
            "verified_checks_passed": b.metrics.verified_checks_passed, "verified_checks_failed": b.metrics.verified_checks_failed,
            "lean_verified_count": b.metrics.lean_verified_count, "mechanical_score": b.mechanical_score,
            "final_text": b.final_text, "error": b.error, "transcript": b.transcript,
        })).map_err(|e| e.to_string())?;
        let raw_blob = ctx.ledger.put_blob(&blob_bytes).map_err(|e| format!("swarm blob write failed: {e}"))?;
        let summary_src = if !b.final_text.trim().is_empty() { b.final_text.as_str() } else { b.error.as_deref().unwrap_or("(empty)") };
        branches_json.push(json!({
            "index": b.index, "approach": b.approach, "ok": b.ok, "turns": b.turns,
            "input_tokens": b.input_tokens, "output_tokens": b.output_tokens, "tools_used": b.tools_used,
            "sympy_ok_calls": b.metrics.sympy_ok_calls, "witnessed_lemmas_posted": b.metrics.witnessed_lemmas_posted,
            "verified_checks_passed": b.metrics.verified_checks_passed, "verified_checks_failed": b.metrics.verified_checks_failed,
            "lean_verified_count": b.metrics.lean_verified_count, "mechanical_score": b.mechanical_score,
            "raw_blob": raw_blob, "summary": clip_chars(summary_src, MAX_SUMMARY_CHARS), "error": b.error,
        }));
    }
    let board_entries = board.snapshot();
    let (total_in, total_out): (u64, u64) = (outcomes.iter().map(|b| b.input_tokens).sum(), outcomes.iter().map(|b| b.output_tokens).sum());
    let payload = json!({ "problem": problem, "branches": branches_json, "board": board_entries, "recommended_branch": recommended_branch, "total_input_tokens": total_in, "total_output_tokens": total_out });
    let ev = ctx.ledger.append_with_hash(ctx.session, SWARM_EVENT_KIND, 1, &payload).map_err(|e| format!("failed to append {SWARM_EVENT_KIND}: {e}"))?;
    Ok(json!({ "ok": outcomes.iter().any(|b| b.ok), "branch_count": outcomes.len(), "event_seq": ev.seq, "problem": clip_chars(problem, 300), "branches": branches_json, "board": board_entries, "recommended_branch": recommended_branch, "total_input_tokens": total_in, "total_output_tokens": total_out }))
}

#[cfg(test)]
#[path = "solve_swarm_tests.rs"]
mod tests;
