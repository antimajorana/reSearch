//! Extended Lean 4 verification and axiom-audit tool (`lean_verify`, `EffectClass::ExecuteCode`).
//!
//! Appends `#print axioms <decl>` for extracted or requested top-level `theorem`/`lemma`
//! declarations, classifies standard vs nonstandard axioms, and parses `unsolved goals` blocks.

use crate::lean_check::{
    clip_chars, find_on_path, is_ident_start, lake_library_paths, resolve_lean_binary,
    resolve_workspace_lean_file, run_bounded, scan_ident_end, scan_lean_anti_cheat,
    strip_lean_comments_and_strings, SCRUBBED_KEY_ENVS,
};
use crate::sandbox::is_symlink_or_junction;
use crate::ResearchEnv;
use policy::EffectClass;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tools::canon::random_hex;
use tools::{ApprovalScope, ToolDef};

pub const LEAN_VERIFY: &str = "lean_verify";
const DEFAULT_TIMEOUT_S: u64 = 60;
const MAX_TIMEOUT_S: u64 = 120;
const MAX_CODE_BYTES: usize = 65_536;
const MAX_DECLS: usize = 64;
const MAX_JSON_OUTPUT_CHARS: usize = 16_384;
const STANDARD_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];
const DECL_MODIFIERS: &[&str] = &["private", "protected", "noncomputable", "partial", "unsafe", "scoped", "local"];
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempFileGuard(Option<PathBuf>);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() { let _ = fs::remove_file(p); }
    }
}

pub fn lean_verify_def() -> ToolDef {
    ToolDef {
        id: LEAN_VERIFY.into(),
        description: "Verify a Lean 4 file or snippet and audit theorem/lemma axiom dependencies \
                      via `#print axioms`, flagging `sorryAx`, custom axioms, and unsolved goals."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "maxLength": 512, "description": "Workspace-relative `.lean` file path." },
                "code": { "type": "string", "maxLength": 65536, "description": "Inline Lean 4 source code to verify." },
                "declarations": { "type": "array", "items": { "type": "string", "maxLength": 256 }, "maxItems": 64, "description": "Optional theorem/lemma names to audit with `#print axioms`." },
                "allow_custom_axioms": { "type": "boolean", "description": "Allow nonstandard axioms (excluding `sorryAx`) to return ok=true while still reporting status=axioms_flagged (default false)." },
                "target_statement": { "type": "string", "maxLength": 8192, "description": "Optional immutable Lean theorem/lemma signature (`theorem foo ... : T`) that the candidate code must prove verbatim without weakening or shadowing." },
                "timeout_s": { "type": "integer", "minimum": 1, "maximum": 120, "description": "Execution timeout in seconds (default 60, max 120)." }
            },
            "additionalProperties": false
        }),
        effect: EffectClass::ExecuteCode,
        approval_scope: ApprovalScope::Once,
    }
}

/// Extract top-level `theorem` / `lemma` declaration names after stripping comments and strings.
pub fn extract_lean_declarations(source: &str) -> Vec<String> {
    let stripped = strip_lean_comments_and_strings(source);
    let mut out = Vec::new();
    for line in stripped.lines() {
        if line.is_empty() || line.starts_with([' ', '\t']) { continue; }
        let (mut i, mut found_kind) = (0usize, false);
        while i < line.len() {
            i += line[i..].len() - line[i..].trim_start().len();
            if i >= line.len() { break; }
            if line[i..].starts_with("@[") {
                if let Some(close) = line[i..].find(']') { i += close + 1; continue; }
                break;
            }
            let ch = line[i..].chars().next().unwrap();
            if !is_ident_start(ch) { break; }
            let end = scan_ident_end(line, i + ch.len_utf8());
            let tok = &line[i..end];
            i = end;
            if tok == "theorem" || tok == "lemma" { found_kind = true; break; }
            if !DECL_MODIFIERS.contains(&tok) { break; }
        }
        if !found_kind { continue; }
        i += line[i..].len() - line[i..].trim_start().len();
        if let Some(name) = parse_dotted_lean_name(&line[i..]) {
            if !out.contains(&name) { out.push(name); }
        }
    }
    out
}

fn parse_dotted_lean_name(s: &str) -> Option<String> {
    let (mut i, mut parts) = (0usize, Vec::new());
    loop {
        let ch = s[i..].chars().next()?;
        if ch == '«' {
            let start = i + ch.len_utf8();
            let rel = s[start..].find('»')?;
            let inner = &s[start..start + rel];
            if inner.is_empty() || inner.contains(['\n', '\r', '\0']) { return None; }
            parts.push(format!("«{inner}»"));
            i = start + rel + '»'.len_utf8();
        } else if is_ident_start(ch) {
            let end = scan_ident_end(s, i + ch.len_utf8());
            parts.push(s[i..end].to_string());
            i = end;
        } else { break; }
        if s[i..].starts_with('.') && s[i + 1..].chars().next().is_some_and(|c| c == '«' || is_ident_start(c)) {
            i += 1;
            continue;
        }
        break;
    }
    (!parts.is_empty()).then(|| parts.join("."))
}

/// Partition axioms into standard Lean axioms (`propext`, `Classical.choice`, `Quot.sound`)
/// and nonstandard axioms (such as `sorryAx`, custom axioms, or `Lean.trustCompiler`).
pub fn classify_axioms(axioms: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut standard, mut nonstandard) = (BTreeSet::new(), BTreeSet::new());
    for ax in axioms.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if STANDARD_AXIOMS.contains(&ax) { standard.insert(ax.to_string()); }
        else { nonstandard.insert(ax.to_string()); }
    }
    (standard.into_iter().collect(), nonstandard.into_iter().collect())
}

/// Parse Lean `#print axioms` output and extract any `unsolved goals` diagnostic blocks.
pub fn parse_print_axioms_output(stdout: &str, stderr: &str) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    static DEPENDS_RE: OnceLock<Regex> = OnceLock::new();
    static NO_AXIOMS_RE: OnceLock<Regex> = OnceLock::new();
    static DIAG_RE: OnceLock<Regex> = OnceLock::new();
    let depends_re = DEPENDS_RE.get_or_init(|| Regex::new(r"^\s*'([^']+)'\s+depends on axioms:\s*\[([^\]]*)\]\s*$").unwrap());
    let no_axioms_re = NO_AXIOMS_RE.get_or_init(|| Regex::new(r"^\s*'([^']+)'\s+does not depend on any axioms\.?\s*$").unwrap());
    let diag_re = DIAG_RE.get_or_init(|| Regex::new(r"(?i)^.+?:\d+:\d+:\s*(error|warning|info|information|note|hint)\s*:").unwrap());

    let (mut by_decl, mut unsolved_goals, mut cur) = (BTreeMap::new(), Vec::new(), Vec::<String>::new());
    let flush = |buf: &mut Vec<String>, out: &mut Vec<String>| {
        while buf.last().is_some_and(|l| l.trim().is_empty()) { buf.pop(); }
        if !buf.is_empty() { out.push(buf.join("\n")); buf.clear(); }
    };
    for stream in [stdout, stderr] {
        for line in stream.lines() {
            if let Some(caps) = depends_re.captures(line) {
                flush(&mut cur, &mut unsolved_goals);
                let list = caps[2].split(',').map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned).collect();
                by_decl.insert(caps[1].trim().to_string(), list);
            } else if let Some(caps) = no_axioms_re.captures(line) {
                flush(&mut cur, &mut unsolved_goals);
                by_decl.insert(caps[1].trim().to_string(), Vec::new());
            } else if line.contains("unsolved goals") {
                flush(&mut cur, &mut unsolved_goals);
                cur.push(line.trim_end().to_string());
            } else if diag_re.is_match(line.trim_start()) {
                flush(&mut cur, &mut unsolved_goals);
            } else if !cur.is_empty() {
                cur.push(line.trim_end().to_string());
            }
        }
        flush(&mut cur, &mut unsolved_goals);
    }
    (by_decl, unsolved_goals)
}

/// Parse structured Lean 4 diagnostics (`file:line:col: severity: message`) and tactic goal states
/// (`{ case, hypotheses, target }`) from stdout/stderr.
pub fn parse_lean_goal_states(stdout: &str, stderr: &str) -> (Vec<Value>, Vec<Value>) {
    static DIAG_RE: OnceLock<Regex> = OnceLock::new();
    let diag_re = DIAG_RE.get_or_init(|| {
        Regex::new(r"^\s*(.+?):(\d+):(\d+):\s*(error|warning|info|information|note|hint)\s*:\s*(.*)$").unwrap()
    });
    let mut diagnostics = Vec::new();
    let mut goal_blocks = Vec::<String>::new();
    let mut in_goal = false;
    let mut cur_goal = Vec::<String>::new();
    let flush_goal = |in_g: &mut bool, buf: &mut Vec<String>, out: &mut Vec<String>| {
        while buf.last().is_some_and(|l| l.trim().is_empty()) { buf.pop(); }
        if !buf.is_empty() { out.push(buf.join("\n")); buf.clear(); }
        *in_g = false;
    };
    for stream in [stdout, stderr] {
        for line in stream.lines() {
            if let Some(caps) = diag_re.captures(line) {
                flush_goal(&mut in_goal, &mut cur_goal, &mut goal_blocks);
                let msg = caps[5].trim();
                let severity = match caps[4].to_ascii_lowercase().as_str() {
                    "information" => "info".to_string(),
                    other => other.to_string(),
                };
                diagnostics.push(json!({
                    "file": caps[1].trim(),
                    "line": caps[2].parse::<u64>().unwrap_or(0),
                    "col": caps[3].parse::<u64>().unwrap_or(0),
                    "severity": severity,
                    "message": msg,
                }));
                if msg.contains("unsolved goals") { in_goal = true; }
            } else if line.contains("unsolved goals") {
                flush_goal(&mut in_goal, &mut cur_goal, &mut goal_blocks);
                in_goal = true;
            } else if in_goal {
                cur_goal.push(line.trim_end().to_string());
            } else if line.contains('⊢') || line.trim_start().starts_with("|-") {
                cur_goal.push(line.trim_end().to_string());
                flush_goal(&mut in_goal, &mut cur_goal, &mut goal_blocks);
            }
        }
        flush_goal(&mut in_goal, &mut cur_goal, &mut goal_blocks);
    }

    let mut goal_states = Vec::new();
    for block in goal_blocks {
        let mut case_name: Option<String> = None;
        let mut hyps = Vec::<String>::new();
        let mut target_lines = Vec::<String>::new();
        let mut reading_target = false;
        let push_state = |out: &mut Vec<Value>, c: &mut Option<String>, h: &mut Vec<String>, t: &mut Vec<String>, rt: &mut bool| {
            let target = t.join("\n").trim().to_string();
            if !target.is_empty() {
                out.push(json!({ "case": c.clone(), "hypotheses": std::mem::take(h), "target": target }));
            } else {
                h.clear();
            }
            t.clear();
            *rt = false;
        };
        for raw in block.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() { continue; }
            if let Some(rest) = trimmed.strip_prefix("case ") {
                if reading_target { push_state(&mut goal_states, &mut case_name, &mut hyps, &mut target_lines, &mut reading_target); }
                else { hyps.clear(); }
                case_name = Some(rest.trim().to_string());
            } else if let Some(after) = trimmed.strip_prefix('⊢').or_else(|| trimmed.strip_prefix("|-")) {
                if reading_target { push_state(&mut goal_states, &mut case_name, &mut hyps, &mut target_lines, &mut reading_target); }
                reading_target = true;
                target_lines.push(after.trim().to_string());
            } else if reading_target {
                target_lines.push(trimmed.to_string());
            } else {
                hyps.push(trimmed.to_string());
            }
        }
        push_state(&mut goal_states, &mut case_name, &mut hyps, &mut target_lines, &mut reading_target);
    }
    (goal_states, diagnostics)
}

fn validate_decl_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.contains(['\n', '\r', '\0', ';']) {
        return Err(format!("invalid Lean declaration name `{trimmed}`"));
    }
    if parse_dotted_lean_name(trimmed).as_deref() != Some(trimmed) {
        return Err(format!("invalid Lean declaration name `{trimmed}`"));
    }
    Ok(trimmed.to_string())
}

fn create_temp_lean_file(content: &str) -> Result<TempFileGuard, String> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("research_lean_verify_{}_{}_{seq}.lean", std::process::id(), random_hex(6)));
    let mut f = OpenOptions::new().write(true).create_new(true).open(&path)
        .map_err(|e| format!("failed to create scratch Lean file: {e}"))?;
    f.write_all(content.as_bytes()).map_err(|e| format!("failed to write scratch Lean file: {e}"))?;
    Ok(TempFileGuard(Some(path)))
}

fn workspace_has_lakefile(workspace: &Path) -> bool {
    ["lakefile.lean", "lakefile.toml"].iter().any(|name| {
        let p = workspace.join(name);
        fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && !is_symlink_or_junction(&p, &m))
    })
}

fn resolve_lake_binary(lean_bin: &Path) -> Option<PathBuf> {
    #[cfg(windows)] let name = "lake.exe";
    #[cfg(not(windows))] let name = "lake";
    lean_bin.parent().map(|d| d.join(name)).filter(|p| p.is_file()).or_else(|| find_on_path("lake"))
}

fn build_lean_command(env: &ResearchEnv, lean_bin: &Path, scratch_path: &Path) -> Result<Command, String> {
    let use_lake = env.lean_override.is_none()
        && std::env::var_os("RE_SEARCH_LEAN").is_none()
        && env.workspace_root.as_deref().is_some_and(workspace_has_lakefile);
    let mut cmd = if let Some(lake) = use_lake.then(|| resolve_lake_binary(lean_bin)).flatten() {
        let mut c = Command::new(lake);
        c.args(["env", "lean"]).arg(scratch_path);
        c
    } else {
        let mut c = Command::new(lean_bin);
        c.arg(scratch_path);
        if let Some(workspace) = &env.workspace_root {
            let mut paths = lake_library_paths(workspace)?;
            if !paths.is_empty() {
                if let Some(existing) = std::env::var_os("LEAN_PATH") { paths.extend(std::env::split_paths(&existing)); }
                c.env("LEAN_PATH", std::env::join_paths(paths).map_err(|e| format!("invalid Lean library path: {e}"))?);
            }
        }
        c
    };
    if let Some(ws) = &env.workspace_root { cmd.current_dir(ws); }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for k in SCRUBBED_KEY_ENVS { cmd.env_remove(k); }
    #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    Ok(cmd)
}

/// Run Lean 4 verification plus `#print axioms` audit on a workspace file or inline snippet.
pub fn run_lean_verify(env: &ResearchEnv, _session: &str, args: &Value) -> Result<Value, String> {
    const ALLOWED: &[&str] = &["path", "code", "declarations", "allow_custom_axioms", "target_statement", "timeout_s"];
    let obj = args.as_object().ok_or("arguments must be a JSON object")?;
    if let Some(k) = obj.keys().find(|k| !ALLOWED.contains(&k.as_str())) {
        return Err(format!("unknown argument `{k}`"));
    }
    let path_arg = match obj.get("path") { None | Some(Value::Null) => None, Some(v) => Some(v.as_str().ok_or("`path` must be a string")?) };
    let code_arg = match obj.get("code") { None | Some(Value::Null) => None, Some(v) => Some(v.as_str().ok_or("`code` must be a string")?) };
    let allow_custom_axioms = match obj.get("allow_custom_axioms") { None | Some(Value::Null) => false, Some(v) => v.as_bool().ok_or("`allow_custom_axioms` must be a boolean")? };
    let target_stmt = match obj.get("target_statement") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or("`target_statement` must be a string")?.trim();
            if s.len() > 8_192 { return Err("`target_statement` exceeds maximum of 8192 bytes".into()); }
            (!s.is_empty()).then_some(s)
        }
    };
    let timeout_s = match obj.get("timeout_s") {
        None | Some(Value::Null) => DEFAULT_TIMEOUT_S,
        Some(v) => {
            let n = v.as_u64().ok_or("`timeout_s` must be a positive integer")?;
            if !(1..=MAX_TIMEOUT_S).contains(&n) { return Err(format!("`timeout_s` must be between 1 and {MAX_TIMEOUT_S}")); }
            n
        }
    };
    let explicit_decls = match obj.get("declarations") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let arr = v.as_array().ok_or("`declarations` must be an array of strings")?;
            if arr.len() > MAX_DECLS { return Err(format!("`declarations` exceeds maximum of {MAX_DECLS} items")); }
            Some(arr.iter().map(|i| validate_decl_name(i.as_str().ok_or("each declaration must be a string")?)).collect::<Result<Vec<_>, _>>()?)
        }
    };
    match (path_arg, code_arg) {
        (Some(_), Some(_)) => return Err("provide either `path` or `code`, not both".into()),
        (None, None) => return Err("either `path` or `code` must be provided".into()),
        (Some(p), None) if p.trim().is_empty() => return Err("`path` must not be empty".into()),
        (None, Some(c)) if c.trim().is_empty() => return Err("`code` must not be empty".into()),
        (None, Some(c)) if c.len() > MAX_CODE_BYTES => return Err(format!("`code` exceeds maximum of {MAX_CODE_BYTES} bytes")),
        _ => {}
    }

    let source = if let Some(rel) = path_arg { resolve_workspace_lean_file(env, rel)?.2 } else { code_arg.expect("checked").to_string() };
    let code_sha256 = ledger::sha256_hex(source.as_bytes());
    let anti = scan_lean_anti_cheat(&source);
    let locked = target_stmt.map(crate::lean_target_lock::parse_locked_target).transpose()?;
    if let Some(ref lock) = locked {
        if let Err(reason) = crate::lean_target_lock::verify_source_matches_locked_target(&source, lock) {
            return Ok(json!({
                "ok": false, "status": "statement_mismatch", "target_locked": false,
                "locked_declaration": lock.name, "mismatch_reason": reason,
                "anti_cheat": anti, "standard_axioms": [], "nonstandard_axioms": [],
                "axioms_by_decl": {}, "unsolved_goals": [], "goal_states": [],
                "diagnostics": [], "code_sha256": code_sha256,
            }));
        }
    }
    let Some(lean_bin) = resolve_lean_binary(env) else {
        return Ok(json!({
            "ok": false, "status": "lean_unavailable",
            "hint": "Install Lean 4 (elan) and ensure `lean` is on PATH.",
            "target_locked": false,
            "locked_declaration": locked.as_ref().map(|l| l.name.as_str()),
            "anti_cheat": anti, "standard_axioms": [], "nonstandard_axioms": [],
            "axioms_by_decl": {}, "unsolved_goals": [], "goal_states": [],
            "diagnostics": [], "code_sha256": code_sha256,
        }));
    };

    let mut declarations = explicit_decls.unwrap_or_else(|| extract_lean_declarations(&source));
    if let Some(ref lock) = locked {
        if !declarations.contains(&lock.name) { declarations.push(lock.name.clone()); }
    }
    let mut augmented = source;
    if !augmented.ends_with('\n') { augmented.push('\n'); }
    for decl in &declarations { augmented.push_str(&format!("#print axioms {decl}\n")); }
    let guard = create_temp_lean_file(&augmented)?;
    let mut cmd = build_lean_command(env, &lean_bin, guard.0.as_deref().expect("present"))?;

    let start = Instant::now();
    let out = run_bounded(&mut cmd, Duration::from_secs(timeout_s))?;
    let wall_ms = start.elapsed().as_millis() as u64;
    let (axioms_by_decl, unsolved_goals) = parse_print_axioms_output(&out.stdout, &out.stderr);
    let (goal_states, diagnostics) = parse_lean_goal_states(&out.stdout, &out.stderr);
    let all_printed: Vec<String> = axioms_by_decl.values().flat_map(|v| v.iter().cloned()).collect();
    let (standard_axioms, nonstandard_axioms) = classify_axioms(&all_printed);
    let (stdout, stderr) = (clip_chars(&out.stdout, MAX_JSON_OUTPUT_CHARS), clip_chars(&out.stderr, MAX_JSON_OUTPUT_CHARS));
    let missing_locked_axiom = locked.as_ref().is_some_and(|l| !axioms_by_decl.contains_key(&l.name));

    let (ok, status) = if out.timed_out { (false, "timeout") }
    else if out.exit_code != Some(0) || anti.has_sorry_or_admit || nonstandard_axioms.iter().any(|a| a == "sorryAx") { (false, "rejected") }
    else if missing_locked_axiom { (false, "statement_mismatch") }
    else if !nonstandard_axioms.is_empty() || !anti.axioms.is_empty() { (allow_custom_axioms, "axioms_flagged") }
    else if !axioms_by_decl.is_empty() { (true, "verified") }
    else { (true, "typechecked") };
    let target_locked = ok && locked.is_some();
    let mut result = json!({
        "ok": ok, "status": status, "exit_code": out.exit_code, "anti_cheat": anti,
        "declarations": declarations, "standard_axioms": standard_axioms,
        "nonstandard_axioms": nonstandard_axioms, "axioms_by_decl": axioms_by_decl,
        "unsolved_goals": unsolved_goals, "goal_states": goal_states, "diagnostics": diagnostics,
        "allow_custom_axioms": allow_custom_axioms, "target_locked": target_locked,
        "locked_declaration": locked.as_ref().map(|l| l.name.as_str()),
        "stdout": stdout, "stderr": stderr, "code_sha256": code_sha256, "wall_ms": wall_ms,
    });
    if missing_locked_axiom {
        if let Some(ref lock) = locked {
            result["mismatch_reason"] = json!(format!("`#print axioms {}` did not confirm a top-level declaration", lock.name));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mock(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, body).unwrap();
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap(); }
        p
    }

    #[test]
    fn extract_declarations_and_classify_axioms() {
        let src = "-- theorem fake : True := trivial\n/- lemma nested : True := trivial -/\ndef s := \"theorem in_str : True := trivial\"\ntheorem Foo.bar : True := trivial\nprivate lemma «my lemma» : True := trivial\n@[simp] theorem baz : True := trivial\n  theorem indented_ignored : True := trivial\n";
        assert_eq!(extract_lean_declarations(src), vec!["Foo.bar", "«my lemma»", "baz"]);
        let (std_ax, nonstd_ax) = classify_axioms(&["propext".into(), "Classical.choice".into(), "Quot.sound".into(), "sorryAx".into(), "Lean.trustCompiler".into(), "MyAx".into()]);
        assert_eq!(std_ax, vec!["Classical.choice", "Quot.sound", "propext"]);
        assert_eq!(nonstd_ax, vec!["Lean.trustCompiler", "MyAx", "sorryAx"]);
    }

    #[test]
    fn parse_print_axioms_and_unsolved_goals() {
        let (map, goals) = parse_print_axioms_output(
            "'Foo.bar' depends on axioms: [propext, Classical.choice]\n'clean' does not depend on any axioms\n",
            "Proof.lean:4:2: error: unsolved goals\nx : Nat\n⊢ x = x\nProof.lean:9:0: error: type mismatch\n",
        );
        assert_eq!(map.get("Foo.bar"), Some(&vec!["propext".to_string(), "Classical.choice".to_string()]));
        assert_eq!(map.get("clean"), Some(&vec![]));
        assert_eq!(goals, vec!["Proof.lean:4:2: error: unsolved goals\nx : Nat\n⊢ x = x"]);
    }

    #[test]
    fn parse_lean_goal_states_and_diagnostics() {
        let stderr = "Proof.lean:4:2: error: unsolved goals\ncase hpos\nn : Nat\nh : n > 0\n⊢ n + 1 > 1\n\ncase hzero\n|- 0 = 0\nProof.lean:12:4: warning: unused variable\n";
        let (goals, diags) = parse_lean_goal_states("", stderr);
        assert_eq!(diags.len(), 2);
        assert_eq!((diags[0]["line"].as_u64(), diags[0]["col"].as_u64(), diags[0]["severity"].as_str()), (Some(4), Some(2), Some("error")));
        assert_eq!(diags[1]["severity"].as_str(), Some("warning"));
        assert_eq!(goals.len(), 2);
        assert_eq!(goals[0], json!({ "case": "hpos", "hypotheses": ["n : Nat", "h : n > 0"], "target": "n + 1 > 1" }));
        assert_eq!(goals[1], json!({ "case": "hzero", "hypotheses": [], "target": "0 = 0" }));
    }

    #[test]
    fn run_verify_missing_and_mock_scenarios() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, data) = (tmp.path().join("ws"), tmp.path().join("d"));
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join("p.lean"), "theorem t : True := trivial\n").unwrap();
        let env_missing = ResearchEnv::with_workspace(&data, &ws).unwrap().with_lean_override(tmp.path().join("missing-lean"));
        assert!(run_lean_verify(&env_missing, "s1", &json!({ "path": "../escape.lean" })).is_err());
        let miss = run_lean_verify(&env_missing, "s1", &json!({ "path": "p.lean" })).unwrap();
        assert_eq!((miss["ok"].as_bool(), miss["status"].as_str()), (Some(false), Some("lean_unavailable")));

        #[cfg(unix)] {
            let ok_bin = write_mock(tmp.path(), "ok.sh", "#!/bin/sh\necho \"'t' depends on axioms: [propext, Quot.sound]\"\nexit 0\n");
            let ok = run_lean_verify(&ResearchEnv::new(&data).with_lean_override(&ok_bin), "s1", &json!({ "code": "theorem t : True := trivial" })).unwrap();
            assert_eq!((ok["ok"].as_bool(), ok["status"].as_str(), &ok["standard_axioms"]), (Some(true), Some("verified"), &json!(["Quot.sound", "propext"])));
            let sorry_bin = write_mock(tmp.path(), "sorry.sh", "#!/bin/sh\necho \"'t' depends on axioms: [sorryAx]\"\nexit 0\n");
            let sr = run_lean_verify(&ResearchEnv::new(&data).with_lean_override(&sorry_bin), "s1", &json!({ "code": "theorem t : True := trivial" })).unwrap();
            assert_eq!((sr["ok"].as_bool(), sr["status"].as_str(), &sr["nonstandard_axioms"]), (Some(false), Some("rejected"), &json!(["sorryAx"])));
            let ax_bin = write_mock(tmp.path(), "ax.sh", "#!/bin/sh\necho \"'t' depends on axioms: [MyAx]\"\nexit 0\n");
            let env_ax = ResearchEnv::new(&data).with_lean_override(&ax_bin);
            let fl = run_lean_verify(&env_ax, "s1", &json!({ "code": "axiom MyAx : True\ntheorem t : True := MyAx" })).unwrap();
            let al = run_lean_verify(&env_ax, "s1", &json!({ "code": "axiom MyAx : True\ntheorem t : True := MyAx", "allow_custom_axioms": true })).unwrap();
            assert_eq!((fl["ok"].as_bool(), fl["status"].as_str(), al["ok"].as_bool(), al["status"].as_str()), (Some(false), Some("axioms_flagged"), Some(true), Some("axioms_flagged")));
            let goal_bin = write_mock(tmp.path(), "goal.sh", "#!/bin/sh\necho \"Proof.lean:1:2: error: unsolved goals\" >&2\necho \"⊢ False\" >&2\nexit 1\n");
            let gr = run_lean_verify(&ResearchEnv::new(&data).with_lean_override(&goal_bin), "s1", &json!({ "code": "theorem t : False := by" })).unwrap();
            assert_eq!((gr["ok"].as_bool(), gr["status"].as_str(), gr["unsolved_goals"].as_array().unwrap().len(), gr["goal_states"].as_array().unwrap().len(), gr["diagnostics"].as_array().unwrap().len()), (Some(false), Some("rejected"), 1, 1, 1));
            let lock_ok = run_lean_verify(&ResearchEnv::new(&data).with_lean_override(&ok_bin), "s1", &json!({ "code": "theorem t : True := trivial", "target_statement": "theorem t : True" })).unwrap();
            assert_eq!((lock_ok["ok"].as_bool(), lock_ok["target_locked"].as_bool(), lock_ok["locked_declaration"].as_str()), (Some(true), Some(true), Some("t")));
            let lock_bad = run_lean_verify(&ResearchEnv::new(&data).with_lean_override(&ok_bin), "s1", &json!({ "code": "theorem t : 1 = 1 := rfl", "target_statement": "theorem t : True" })).unwrap();
            assert_eq!((lock_bad["ok"].as_bool(), lock_bad["status"].as_str(), lock_bad["target_locked"].as_bool()), (Some(false), Some("statement_mismatch"), Some(false)));
        }
    }
}
