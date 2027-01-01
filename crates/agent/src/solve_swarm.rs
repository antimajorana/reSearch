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

struct BranchOutcome {
    index: usize,
    approach: String,
    ok: bool,
    turns: u32,
    input_tokens: u64,
    output_tokens: u64,
    tools_used: Vec<String>,
    final_text: String,
    transcript: Vec<Value>,
    error: Option<String>,
}

fn spec(name: &str, desc: &str, schema: Value) -> ToolSpec {
    ToolSpec { name: name.into(), description: desc.into(), input_schema: schema }
}

fn swarm_tool_specs() -> Vec<ToolSpec> {
    vec![
        spec("sympy_eval", "Run Python/SymPy in an isolated branch worker; session handles are staged via expr(name).",
            json!({ "type": "object", "properties": { "code": { "type": "string" } }, "required": ["code"], "additionalProperties": false })),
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

fn dispatch_swarm_tool(idx: usize, name: &str, input: &Value, worker: &LazyIsolatedWorker, sh: &SwarmShared<'_>) -> (bool, String) {
    match name {
        "sympy_eval" => {
            let Some(code) = input.get("code").and_then(Value::as_str) else { return (true, "ERROR: `code` must be a string".into()); };
            let exprs_arg = (!sh.staged_exprs.is_empty()).then_some(sh.staged_exprs);
            match worker.evaluate(code, exprs_arg, None) {
                Ok(out) => {
                    let mut val = out.result;
                    if let Some(obj) = val.as_object_mut() { obj.insert("process".into(), json!(format!("swarm_b{}", idx + 1))); }
                    (false, clip_chars(&canonical_json(&val), SWARM_TOOL_OUTPUT_CHARS))
                }
                Err(e) => (true, format!("ERROR: isolated Python worker unavailable: {e}")),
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
            else { (false, canonical_json(&json!(entry))) }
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
        "You are Solve Swarm branch {}/{}. Test only your assigned strategy using `sympy_eval`, `expr_show`, \
         `ledger_query`, `board_post`, and `board_read`. Post concrete lemmas, counterexamples, or obstructions \
         promptly so teammates can use them. Do not claim unexecuted checks.",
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
                    let (is_err, txt) = dispatch_swarm_tool(idx, name, input, &worker, sh);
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
    BranchOutcome { index: idx, approach: approach.into(), ok, turns, input_tokens: total_in, output_tokens: total_out, tools_used, final_text, transcript, error }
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
            tools_used: Vec::new(), final_text: String::new(), transcript: Vec::new(), error: Some("swarm branch panicked".into()),
        })).collect()
    });
    let mut branches_json = Vec::with_capacity(outcomes.len());
    for b in &outcomes {
        let blob_bytes = serde_json::to_vec(&json!({ "index": b.index, "approach": b.approach, "ok": b.ok, "turns": b.turns, "tools_used": b.tools_used, "final_text": b.final_text, "error": b.error, "transcript": b.transcript })).map_err(|e| e.to_string())?;
        let raw_blob = ctx.ledger.put_blob(&blob_bytes).map_err(|e| format!("swarm blob write failed: {e}"))?;
        let summary_src = if !b.final_text.trim().is_empty() { b.final_text.as_str() } else { b.error.as_deref().unwrap_or("(empty)") };
        branches_json.push(json!({
            "index": b.index, "approach": b.approach, "ok": b.ok, "turns": b.turns,
            "input_tokens": b.input_tokens, "output_tokens": b.output_tokens, "tools_used": b.tools_used,
            "raw_blob": raw_blob, "summary": clip_chars(summary_src, MAX_SUMMARY_CHARS), "error": b.error,
        }));
    }
    let board_entries = board.snapshot();
    let (total_in, total_out): (u64, u64) = (outcomes.iter().map(|b| b.input_tokens).sum(), outcomes.iter().map(|b| b.output_tokens).sum());
    let payload = json!({ "problem": problem, "branches": branches_json, "board": board_entries, "total_input_tokens": total_in, "total_output_tokens": total_out });
    let ev = ctx.ledger.append_with_hash(ctx.session, SWARM_EVENT_KIND, 1, &payload).map_err(|e| format!("failed to append {SWARM_EVENT_KIND}: {e}"))?;
    Ok(json!({ "ok": outcomes.iter().any(|b| b.ok), "branch_count": outcomes.len(), "event_seq": ev.seq, "problem": clip_chars(problem, 300), "branches": branches_json, "board": board_entries, "total_input_tokens": total_in, "total_output_tokens": total_out }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{ModelResponse, PreparedRequest, TransportError, TransportInfo};
    use crate::verifier_tools::{CheckRunnerBinding, IsolatedEvalOutput, IsolatedPythonWorker};
    use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
    use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
    use std::sync::{atomic::{AtomicUsize, Ordering}, Barrier};
    use std::time::Duration;
    use tools::WorkerEpoch;

    struct StubWorker(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl IsolatedPythonWorker for StubWorker {
        fn evaluate(&self, code: &str, exprs_in: Option<&BTreeMap<String, String>>, _: Duration, _: Option<u64>) -> Result<IsolatedEvalOutput, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(IsolatedEvalOutput { result: json!({ "ok": true, "code": code, "exprs": exprs_in.map(|m| m.len()).unwrap_or(0) }), epoch: 1, request_id: 1, environment: None })
        }
        fn live_epoch(&self) -> Option<u64> { Some(1) }
        fn is_contained(&self) -> bool { true }
        fn containment_summary(&self) -> String { "stub".into() }
    }
    impl Drop for StubWorker { fn drop(&mut self) { self.1.fetch_add(1, Ordering::SeqCst); } }

    struct StubFactory(Arc<AtomicUsize>, Arc<AtomicUsize>);
    struct StubCheck;
    impl CheckProcessRunner for StubCheck { fn run_check(&self, _: &str, _: &BTreeMap<String, String>, _: &Value, _: Duration, _: Option<u64>) -> Result<CheckExecResult, CheckExecError> { unreachable!() } }
    impl WorkerEpoch for StubCheck { fn live_epoch(&self) -> Option<u64> { Some(1) } fn is_contained(&self) -> bool { true } }
    impl CheckCanonicalizer for StubCheck { fn canonicalize(&self, _: &str) -> Result<CanonicalizedExpr, String> { unreachable!() } }
    impl IsolatedWorkerFactory for StubFactory {
        fn spawn_isolated_python_worker(&self, _: &str, _: &str) -> Result<Box<dyn IsolatedPythonWorker>, String> { Ok(Box::new(StubWorker(Arc::clone(&self.0), Arc::clone(&self.1)))) }
        fn check_runner(&self, _: &str) -> Result<CheckRunnerBinding, String> { Ok((Arc::new(StubCheck), Arc::new(StubCheck), true)) }
        fn check_canonicalizer(&self, _: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> { Ok(Arc::new(StubCheck)) }
    }

    struct SwarmMockTransport(Barrier, Barrier);
    impl Transport for SwarmMockTransport {
        fn info(&self) -> TransportInfo { TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "T".into() } }
        fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> { Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() }) }
        fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
            let body: Value = serde_json::from_slice(&prepared.body).unwrap();
            let (txt, n) = (body["messages"].to_string(), body["messages"].as_array().unwrap().len());
            let is_b1 = txt.contains("Assigned Approach (1/2)");
            let (stop, content) = match (is_b1, n) {
                (_, 1) => { self.0.wait(); (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "s1".into(), name: "sympy_eval".into(), input: json!({ "code": "1+1" }) }]) }
                (true, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "p1".into(), name: "board_post".into(), input: json!({ "kind": "lemma", "summary": "Parity invariant holds", "equation_or_witness": "P^2 = 1" }) }]),
                (false, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "p2".into(), name: "board_post".into(), input: json!({ "kind": "counterexample", "summary": "Fails at k=0", "equation_or_witness": "k=0" }) }]),
                (_, 5) => { self.1.wait(); (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "r1".into(), name: "board_read".into(), input: json!({ "after_id": 0 }) }]) }
                (true, _) => { assert!(txt.contains("Fails at k=0")); (StopReason::EndTurn, vec![ContentBlock::Text { text: "B1 saw counterexample".into() }]) }
                (false, _) => { assert!(txt.contains("Parity invariant holds")); (StopReason::EndTurn, vec![ContentBlock::Text { text: "B2 saw lemma".into() }]) }
            };
            Ok(ModelResponse { raw_body: b"{}".to_vec(), id: Some("sw".into()), model: "m".into(), stop_reason: stop, content, usage: json!({ "input_tokens": 10, "output_tokens": 5 }) })
        }
    }

    #[test]
    fn distinct_approaches_rejects_duplicates_and_bad_counts() {
        for bad in [vec!["only one"], vec!["a1", "b2", "c3", "d4", "e5"], vec!["Jordan-Wigner", "  "], vec!["Use contour integration in the upper half plane", "Contour integration in the upper half plane"]] {
            assert!(check_distinct_approaches(&bad.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
        assert!(check_distinct_approaches(&["Jordan-Wigner transformation".into(), "Majorana pairing ansatz".into()]).is_ok());
    }

    #[test]
    fn parallel_swarm_shares_board_drops_workers_and_emits_ledger_event() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (ledger, session, env) = (Ledger::open(tmp.path()).unwrap(), "s-swarm-test", Arc::new(ResearchEnv::new(tmp.path())));
        let (evals, drops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::clone(&evals), Arc::clone(&drops)));
        let transport = SwarmMockTransport(Barrier::new(2), Barrier::new(2));
        let ctx = SolveSwarmRunCtx { transport: &transport, model: "m".into(), max_tokens: 1024, ledger: &ledger, env, session, factory: &factory, cancel: None, conventions: Some("hbar=1") };
        let res = run_solve_swarm(&ctx, &json!({ "problem": "Check gap", "approaches": ["Jordan-Wigner transformation", "Majorana pairing ansatz"] })).unwrap();
        assert_eq!((res["ok"].clone(), res["branch_count"].clone(), res["board"].as_array().unwrap().len(), res["total_input_tokens"].clone(), res["total_output_tokens"].clone()), (json!(true), json!(2), 2, json!(80), json!(40)));
        assert_eq!((evals.load(Ordering::SeqCst), drops.load(Ordering::SeqCst)), (2, 2));
        let evs = ledger.read_session(session).unwrap();
        let sw: Vec<_> = evs.iter().filter(|e| e.kind == SWARM_EVENT_KIND).collect();
        assert_eq!((sw.len(), sw[0].schema_version), (1, 1));
        for b in sw[0].payload["branches"].as_array().unwrap() { assert!(!ledger.get_blob(b["raw_blob"].as_str().unwrap()).unwrap().is_empty()); }
        ledger.verify_session(session).unwrap();
    }
}
