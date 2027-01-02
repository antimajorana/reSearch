//! Multi-round best-first refinement digest, early-stop observer, and coordinator synthesis
//! helpers split from `solve_swarm.rs` to keep both modules concise.

use crate::delegate::{clip_chars, collect_text, extract_usage_tokens, CancelOnlyObserver};
use crate::runner::validate_turn;
use crate::solve_swarm::{BoardEntry, BranchOutcome};
use crate::transport::{
    CancelToken, ContentBlock, Message, ModelRequest, Role, StopReason, StreamObserver,
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct CombinedCancelObserver<'a> {
    pub(crate) user: Option<&'a CancelToken>,
    pub(crate) early_stop: &'a CancelToken,
}

impl StreamObserver for CombinedCancelObserver<'_> {
    fn is_cancelled(&self) -> bool {
        self.user.is_some_and(CancelToken::is_cancelled) || self.early_stop.is_cancelled()
    }
}

pub(crate) fn is_user_cancelled(user: Option<&CancelToken>) -> bool {
    user.is_some_and(CancelToken::is_cancelled)
}

pub(crate) fn record_verified_winner(
    idx: usize,
    stop_on_verified: bool,
    target_locked: bool,
    metrics: &crate::solve_swarm::BranchMetrics,
    early_stop: &CancelToken,
    winner_idx: &AtomicUsize,
) {
    if !stop_on_verified {
        return;
    }
    let won = if target_locked {
        metrics.target_lean_verified
    } else {
        metrics.lean_verified_count > 0
    };
    if won {
        let _ = winner_idx.compare_exchange(usize::MAX, idx, Ordering::SeqCst, Ordering::SeqCst);
        early_stop.cancel();
    }
}

pub(crate) fn select_recommended_branch(outcomes: &[BranchOutcome]) -> Option<usize> {
    outcomes
        .iter()
        .filter(|b| b.ok && !b.early_stopped)
        .max_by(|a, b| a.mechanical_score.cmp(&b.mechanical_score).then_with(|| b.index.cmp(&a.index)))
        .or_else(|| {
            outcomes
                .iter()
                .filter(|b| b.ok)
                .max_by(|a, b| a.mechanical_score.cmp(&b.mechanical_score).then_with(|| b.index.cmp(&a.index)))
        })
        .map(|b| b.index)
}

pub(crate) fn build_next_round_context(
    base_context: Option<&str>,
    round_completed: u32,
    outcomes: &[BranchOutcome],
    board: &[BoardEntry],
) -> String {
    let mut parts = Vec::new();
    if let Some(c) = base_context.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(c.to_string());
    }
    parts.push(format!("=== Refinement Digest after Round {round_completed} ==="));
    if let Some(best_idx) = select_recommended_branch(outcomes) {
        if let Some(best) = outcomes.iter().find(|b| b.index == best_idx) {
            parts.push(format!(
                "Best branch so far: #{} (score {}, lean_verified={}, target_locked={}, sympy_checks={}/{})\nApproach: {}\nSummary: {}",
                best.index + 1,
                best.mechanical_score,
                best.metrics.lean_verified_count,
                best.metrics.target_lean_verified,
                best.metrics.verified_checks_passed,
                best.metrics.verified_checks_passed + best.metrics.verified_checks_failed,
                best.approach,
                clip_chars(&best.final_text, 400),
            ));
        }
    }
    if !board.is_empty() {
        parts.push("Shared board findings:".into());
        for entry in board {
            parts.push(format!(
                "- [#{} branch {} {}] {}: {}",
                entry.id,
                entry.branch_index + 1,
                entry.kind,
                entry.summary,
                entry.equation_or_witness
            ));
        }
    }
    parts.join("\n")
}

pub(crate) fn run_coordinator_synthesis(
    ctx: &crate::solve_swarm::SolveSwarmRunCtx<'_>,
    problem: &str,
    outcomes: &[BranchOutcome],
    board: &[BoardEntry],
    recommended_branch: Option<usize>,
) -> (Option<String>, u64, u64) {
    if is_user_cancelled(ctx.cancel) {
        return (None, 0, 0);
    }
    let mut prompt = format!("Problem:\n{problem}\n\nBranch outcomes:\n");
    for b in outcomes {
        prompt.push_str(&format!(
            "- Branch {} ({}): ok={}, early_stopped={}, score={}, lean_verified={}, target_locked={}, checks_passed={}, checks_failed={}\n  Summary: {}\n",
            b.index + 1,
            b.approach,
            b.ok,
            b.early_stopped,
            b.mechanical_score,
            b.metrics.lean_verified_count,
            b.metrics.target_lean_verified,
            b.metrics.verified_checks_passed,
            b.metrics.verified_checks_failed,
            clip_chars(if b.final_text.trim().is_empty() { b.error.as_deref().unwrap_or("(empty)") } else { &b.final_text }, 350),
        ));
    }
    if let Some(rec) = recommended_branch {
        prompt.push_str(&format!("\nMechanically recommended branch: {}\n", rec + 1));
    }
    if !board.is_empty() {
        prompt.push_str("\nShared board:\n");
        for e in board {
            prompt.push_str(&format!("- [{} b{}] {}: {}\n", e.kind, e.branch_index + 1, e.summary, e.equation_or_witness));
        }
    }
    prompt.push_str("\nSynthesize the single strongest verified path, list eliminated obstructions/counterexamples, and state what remains unverified (if anything).");
    let req = ModelRequest {
        model: ctx.model.clone(),
        system: Some("You are the Solve Swarm coordinator. Write a concise, strictly honest synthesis using only the tool-backed branch outcomes and board entries provided. Do not invent checks.".into()),
        messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: prompt }] }],
        tools: Vec::new(),
        max_tokens: ctx.max_tokens,
        reasoning_effort: None,
    };
    let Ok(prepared) = crate::admission::admit_and_prepare(ctx.transport, &req) else {
        return (None, 0, 0);
    };
    let mut obs = CancelOnlyObserver(ctx.cancel);
    let Ok(resp) = ctx.transport.send_prepared_streaming(&prepared, &mut obs) else {
        return (None, 0, 0);
    };
    let (in_tok, out_tok) = extract_usage_tokens(&resp.usage);
    if validate_turn(&resp).is_some() || !matches!(resp.stop_reason, StopReason::EndTurn | StopReason::StopSequence) {
        return (None, in_tok, out_tok);
    }
    let text = collect_text(&resp.content);
    let trimmed = text.trim();
    ((!trimmed.is_empty()).then(|| clip_chars(trimmed, 1_600)), in_tok, out_tok)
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
        if !allowed && !decimal_dot { return Err("unsupported or unsafe character in identity expression"); }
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

pub(crate) fn build_verify_identity_script(lhs: &str, rhs: &str) -> Result<String, String> {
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
