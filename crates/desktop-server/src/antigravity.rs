//! The Connect entry and model catalog for Antigravity.

use crate::model_catalog::CACHE_TTL;
use crate::state::{now_ms, DesktopState, ANTIGRAVITY_ROUTE};
use cli_route::antigravity::{self as agy, Antigravity, AgyModel, ALLOW_ENV_AUTH_VAR};
use cli_route::VendorCli;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Label of the route in the Connect panel and the model dropdown.
pub const AGY_LABEL: &str = "Antigravity (Google)";
/// Plain-text note shown beside the model of a session on this route.
pub const AGY_NOTE: &str = "Antigravity CLI";
const HOW_TO: &str = "Install the Antigravity CLI (`agy`) and sign in once by running `agy` in a terminal.";
/// Model used when neither the request nor the session names one and the list has it.
pub const DEFAULT_AGY_MODEL: &str = "gemini-4-neon-medium";
/// Shown when `agy models` has never answered (from models supported in 1.5.13+ and 1.5.21).
pub const FALLBACK_MODELS: [(&str, &str); 17] = [
    ("gemini-4-carbon-low", "Gemini 4 Carbon (Low)"),
    ("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
    ("gemini-4-carbon-high", "Gemini 4 Carbon (High)"),
    ("gemini-4-neon-low", "Gemini 4 Neon (Low)"),
    ("gemini-4-neon-medium", "Gemini 4 Neon (Medium)"),
    ("gemini-4-neon-high", "Gemini 4 Neon (High)"),
    ("gemini-4-neon-xhigh", "Gemini 4 Neon (XHigh)"),
    ("gemini-4-hydrogen-low", "Gemini 4 Hydrogen (Low)"),
    ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"),
    ("gemini-4-hydrogen-high", "Gemini 4 Hydrogen (High)"),
    ("gemini-4-hydrogen-xhigh", "Gemini 4 Hydrogen (XHigh)"),
    ("claude-opus-5-5-low", "Claude Opus 5.5 (Low)"),
    ("claude-opus-5-5-medium", "Claude Opus 5.5 (Medium)"),
    ("claude-opus-5-5-high", "Claude Opus 5.5 (High)"),
    ("claude-sonnet-5-5-low", "Claude Sonnet 5.5 (Low)"),
    ("claude-sonnet-5-5-medium", "Claude Sonnet 5.5 (Medium)"),
    ("claude-sonnet-5-5-high", "Claude Sonnet 5.5 (High)"),
];
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const ERROR_TTL: Duration = Duration::from_secs(30);

/// Last `agy models` result.
#[derive(Clone)]
pub struct AgyModelCache {
    pub models: Vec<AgyModel>,
    pub ok_ms: Option<i64>,
    pub error: Option<String>,
    pub checked: Instant,
}

/// Whether the Antigravity CLI is located and allowed by the environment auth guard.
pub fn is_available(state: &DesktopState) -> bool {
    let env = |n: &str| state.env_var(n);
    Antigravity::new()
        .locate(state.cfg.agy_exe.as_deref(), &env)
        .ok()
        .is_some_and(|p| p.is_file())
        && agy::check_env_auth(&env).is_ok()
}

/// Whether the route can start a turn now, and why not.
pub struct AgyStatus {
    pub connected: bool,
    pub found: bool,
    pub status: String,
    pub how_to: Option<String>,
    pub version: Option<String>,
    pub exe: Option<PathBuf>,
}

pub fn agy_status(state: &DesktopState) -> AgyStatus {
    let env = |n: &str| state.env_var(n);
    let exe = Antigravity::new().locate(state.cfg.agy_exe.as_deref(), &env).ok().filter(|p| p.is_file());
    let Some(exe) = exe else {
        return AgyStatus {
            connected: false,
            found: false,
            status: "The Antigravity CLI (agy) was not found on this computer.".to_string(),
            how_to: Some(HOW_TO.to_string()),
            version: None,
            exe: None,
        };
    };
    let allowed = match agy::check_env_auth(&env) {
        Ok(names) => names,
        Err(_) => {
            let names = cli_route::env_auth::detect(agy::AGY_ENV_AUTH_VARS, &env).join(", ");
            return AgyStatus {
                connected: false,
                found: true,
                status: format!(
                    "Blocked: {names} set in re:Search's environment; with it the Antigravity CLI may not use your Google plan login."
                ),
                how_to: Some(format!("Unset {names} before starting re:Search, or set {ALLOW_ENV_AUTH_VAR}=1 to use it anyway.")),
                version: None,
                exe: Some(exe),
            };
        }
    };
    let version = match state.agy_version.get() {
        Some(v) => Ok(v.clone()),
        None => run_version(&exe).inspect(|v| {
            let _ = state.agy_version.set(v.clone());
        }),
    };
    let v = match version {
        Ok(v) => v,
        Err(e) => {
            return AgyStatus {
                connected: false,
                found: true,
                status: format!("Antigravity CLI detected (version check failed: {e})."),
                how_to: Some(HOW_TO.to_string()),
                version: None,
                exe: Some(exe),
            };
        }
    };
    if let Some(err) = state.agy_auth_error.lock().ok().and_then(|g| g.clone()) {
        return AgyStatus {
            connected: false,
            found: true,
            status: format!("Antigravity CLI is installed but its last turn could not sign in: {err}"),
            how_to: Some("Run `agy` in a terminal, sign in again and refresh Connections.".to_string()),
            version: Some(v),
            exe: Some(exe),
        };
    }
    let mut status = format!("Antigravity CLI {v} ready.");
    if !allowed.is_empty() {
        status.push_str(&format!(
            " Using {} via {ALLOW_ENV_AUTH_VAR}.",
            allowed.join(", ")
        ));
    }
    AgyStatus {
        connected: true,
        found: true,
        status,
        how_to: None,
        version: Some(v),
        exe: Some(exe),
    }
}

fn run_version(exe: &std::path::Path) -> Result<String, String> {
    let raw = agy::run_bounded(exe, &["--version"], VERSION_TIMEOUT)?;
    let v: String = agy::parse_cli_version(raw.lines().next().unwrap_or(""))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        .take(40)
        .collect();
    if v.is_empty() {
        Err("no version printed".to_string())
    } else {
        Ok(v)
    }
}

/// An expired login is persisted across restarts. On explicit refresh only,
/// let the official CLI enumerate its models before allowing a user retry.
/// A version string alone says nothing about whether login has recovered.
pub(crate) fn retry_discovery(state: &DesktopState) {
    let Some(previous) = state.agy_auth_error.lock().ok().and_then(|g| g.clone()) else { return };
    let env = |name: &str| state.env_var(name);
    if agy::check_env_auth(&env).is_err() { return; }
    let Ok(exe) = Antigravity::new().locate(state.cfg.agy_exe.as_deref(), &env) else { return };
    if !exe.is_file() || agy::list_models(&exe, agy::MODELS_TIMEOUT).is_err() { return; }
    if let Ok(mut slot) = state.agy_auth_error.lock() {
        if slot.as_ref() != Some(&previous) { return; }
        *slot = None;
    }
    if let Ok(mut cache) = state.agy_models.lock() {
        cache.0 = cache.0.wrapping_add(1);
        cache.1 = None;
    }
    state.persist_cli_auth_errors();
}

/// The Connect panel entry.
pub fn connection_entry(state: &DesktopState) -> Value {
    let st = agy_status(state);
    json!({
        "id": ANTIGRAVITY_ROUTE,
        "label": AGY_LABEL,
        "kind": "subscription",
        "route": ANTIGRAVITY_ROUTE,
        "connected": st.connected,
        "found": st.found,
        "status": st.status,
        "how_to": st.how_to,
        "version": st.version,
        "accepts_key": false,
        "key_required": false,
        "has_saved_key": false,
        "key_source": null,
        "key_env": null,
        "base_url": null,
        "session_note": AGY_NOTE,
    })
}

fn model_json(id: &str, label: &str, is_default: bool) -> Value {
    json!({ "id": id, "label": label, "provider": ANTIGRAVITY_ROUTE, "default": is_default })
}

fn is_agy_orchestrator(id: &str) -> bool {
    id.to_ascii_lowercase().contains("orchestrator")
}

/// The model group, when the CLI is available.
/// `agy models` makes no model call; it is run at most once per [`CACHE_TTL`] (30 s after
/// a failure), never while holding the cache lock.
pub fn model_group(state: &DesktopState, refresh: bool) -> Option<Value> {
    let (generation, cached) = state.agy_models.lock().ok().map(|c| (c.0, c.1.clone()))?;
    let st = agy_status(state);
    let exe = st.exe.filter(|_| st.connected)?;
    if state.agy_models.lock().ok()?.0 != generation {
        return None;
    }
    let fresh = cached.as_ref().filter(|c| {
        let ttl = if c.error.is_some() { ERROR_TTL } else { CACHE_TTL };
        !refresh && c.checked.elapsed() < ttl
    });
    let (entry, how) = match fresh {
        Some(c) => (c.clone(), "cache"),
        None => {
            let mut e = cached.unwrap_or(AgyModelCache { models: Vec::new(), ok_ms: None, error: None, checked: Instant::now() });
            e.checked = Instant::now();
            match agy::list_models(&exe, agy::MODELS_TIMEOUT) {
                Ok(models) => {
                    e.models = models;
                    e.ok_ms = Some(now_ms());
                    e.error = None;
                }
                Err(err) => e.error = Some(err.chars().filter(|c| !c.is_control()).take(300).collect()),
            }
            let committed = if let Ok(mut c) = state.agy_models.lock() {
                if c.0 == generation {
                    c.1 = Some(e.clone());
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if !committed {
                return None;
            }
            (e, "live")
        }
    };
    let (mut models, source, stale): (Vec<AgyModel>, &str, bool) = match (&entry.error, entry.models.is_empty()) {
        (None, false) => (entry.models.clone(), how, false),
        (Some(_), false) => (entry.models.clone(), "cache", true),
        (_, true) => (
            FALLBACK_MODELS.iter().map(|(id, label)| AgyModel { id: id.to_string(), label: format!("{label} (built-in list)") }).collect(),
            "fallback",
            true,
        ),
    };
    models.retain(|m| !is_agy_orchestrator(&m.id));
    let ui = state.load_ui_settings();
    if state.agy_models.lock().ok()?.0 != generation {
        return None;
    }
    let saved = ui.default_provider.as_deref().filter(|p| *p == ANTIGRAVITY_ROUTE).and(ui.default_model.clone());
    let has = |id: &str| models.iter().any(|m| m.id == id);
    let default = saved
        .and_then(|id| {
            if has(&id) {
                Some(id)
            } else {
                models
                    .iter()
                    .find(|m| m.id.eq_ignore_ascii_case(&format!("{id}-medium")))
                    .or_else(|| {
                        models.iter().find(|m| {
                            crate::model_catalog_rules::split_effort_suffix(&m.id)
                                .is_some_and(|(base, _)| base.eq_ignore_ascii_case(&id))
                        })
                    })
                    .map(|m| m.id.clone())
            }
        })
        .or_else(|| has(DEFAULT_AGY_MODEL).then(|| DEFAULT_AGY_MODEL.to_string()))
        .or_else(|| models.first().map(|m| m.id.clone()));
    let list: Vec<Value> = models.iter().map(|m| model_json(&m.id, &m.label, default.as_deref() == Some(m.id.as_str()))).collect();
    let catalog_in: Vec<(String, String, Option<i64>, bool)> = models
        .iter()
        .map(|m| (m.id.clone(), m.label.clone(), None, default.as_deref() == Some(m.id.as_str())))
        .collect();
    let catalog = crate::model_catalog_families::build_provider_catalog(ANTIGRAVITY_ROUTE, &catalog_in);
    Some(json!({
        "id": ANTIGRAVITY_ROUTE,
        "label": AGY_LABEL,
        "short_label": crate::model_catalog_families::short_provider_label(ANTIGRAVITY_ROUTE),
        "kind": "subscription",
        "route": ANTIGRAVITY_ROUTE,
        "session_note": AGY_NOTE,
        "models": list,
        "catalog": catalog,
        "source": source,
        "stale": stale,
        "error": entry.error,
        "fetched_ms": entry.ok_ms,
    }))
}

fn known_agy_model_ids(state: Option<&DesktopState>) -> Vec<String> {
    if let Some(s) = state {
        if let Ok(guard) = s.agy_models.lock() {
            if let Some(cache) = guard.1.as_ref() {
                if !cache.models.is_empty() {
                    return cache.models.iter().map(|m| m.id.clone()).collect();
                }
            }
        }
    }
    FALLBACK_MODELS.iter().map(|(id, _)| (*id).to_string()).collect()
}

/// Resolve a raw Antigravity slug (including legacy saved slugs like `gemini-4-neon-high`
/// or bare family ids like `gemini-4-neon`) + optional `reasoning_effort` into the matching
/// `<family>-<effort>` slug from the cached/fallback Antigravity list.
pub(crate) fn resolve_model_for_effort(
    state: Option<&DesktopState>,
    raw_model: &str,
    effort: Option<&str>,
) -> String {
    let trimmed = raw_model.trim();
    if trimmed.is_empty() {
        return DEFAULT_AGY_MODEL.to_string();
    }
    let known = known_agy_model_ids(state);
    let base = crate::model_catalog_rules::split_effort_suffix(trimmed)
        .map(|(b, _)| b)
        .unwrap_or(trimmed);
    if let Some(eff) = agent::normalize_reasoning_effort(effort) {
        let candidate = format!("{base}-{eff}");
        if let Some(found) = known.iter().find(|id| id.eq_ignore_ascii_case(&candidate)) {
            return found.clone();
        }
    }
    if let Some(exact) = known.iter().find(|id| id.eq_ignore_ascii_case(trimmed)) {
        return exact.clone();
    }
    let med = format!("{base}-medium");
    if let Some(found) = known.iter().find(|id| id.eq_ignore_ascii_case(&med)) {
        return found.clone();
    }
    if let Some(found) = known.iter().find(|id| {
        crate::model_catalog_rules::split_effort_suffix(id)
            .is_some_and(|(b, _)| b.eq_ignore_ascii_case(base))
    }) {
        return found.clone();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthGuard;
    use crate::sse::SseHub;
    use crate::DesktopConfig;

    fn test_cfg(dir: &std::path::Path) -> DesktopConfig {
        DesktopConfig {
            port: 0,
            data_dir: dir.to_path_buf(),
            workspace_root: None,
            python: None,
            worker_script: None,
            api_base_override: None,
            literature_endpoints: research_tools::LiteratureEndpoints::default(),
            open_window: false,
            print_url_json: false,
            eval_timeout_s: 30,
            core_exe: None,
            claude_exe: None,
            agy_exe: None,
            connection_env: Some(std::collections::BTreeMap::new()),
            chatgpt_test: None,
        }
    }

    fn test_state(dir: &std::path::Path) -> DesktopState {
        let cfg = test_cfg(dir);
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt)
    }

    #[test]
    fn resolve_agy_saved_slug_and_effort_mapping() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(tmp.path());
        // Legacy saved slug preserved when effort is unset, updated when effort is explicit.
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-4-neon-high", None), "gemini-4-neon-high");
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-4-neon-high", Some("xhigh")), "gemini-4-neon-xhigh");
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-4-neon", None), "gemini-4-neon-medium");
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-4-carbon-medium", Some("xhigh")), "gemini-4-carbon-medium");

        // Live cached list overrides fallback when populated.
        if let Ok(mut guard) = state.agy_models.lock() {
            guard.1 = Some(AgyModelCache {
                models: vec![
                    AgyModel { id: "gemini-5-nova-low".into(), label: "Gemini 5 Nova (Low)".into() },
                    AgyModel { id: "gemini-5-nova-xhigh".into(), label: "Gemini 5 Nova (Extra High)".into() },
                    AgyModel { id: "gemini-pro-orchestrator".into(), label: "Orchestrator (Carbon)".into() },
                ],
                ok_ms: Some(1),
                error: None,
                checked: Instant::now(),
            });
        }
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-5-nova-low", Some("xhigh")), "gemini-5-nova-xhigh");
        assert_eq!(resolve_model_for_effort(Some(&state), "gemini-pro-orchestrator", Some("high")), "gemini-pro-orchestrator");
    }

    #[test]
    fn model_group_marks_saved_legacy_agy_slug_as_default_family() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = cli_route::testkit::FakeCli::new_agy(tmp.path(), "agy");
        fake.write("version.txt", "1.5.14");
        fake.write("models.txt", include_str!("../../cli-route/fixtures/agy_models_1_5_13.txt"));
        let mut cfg = test_cfg(tmp.path());
        cfg.agy_exe = Some(fake.exe);
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt);
        state.update_ui_settings(|ui| {
            ui.default_provider = Some(ANTIGRAVITY_ROUTE.to_string());
            ui.default_model = Some("gemini-4-neon-high".to_string());
        }).unwrap();
        let grp = model_group(&state, true).expect("antigravity group");
        let neon = grp["catalog"].as_array().unwrap().iter().find(|e| e["base_id"] == "gemini-4-neon").unwrap();
        assert_eq!(neon["default"], true);
        assert_eq!(neon["default_effort"], "high");
        assert_eq!(neon["id"], "gemini-4-neon-high");
    }

    #[test]
    fn default_and_fallback_models_exclude_removed_flash_and_select_neon_medium() {
        assert_eq!(DEFAULT_AGY_MODEL, "gemini-4-neon-medium");
        assert!(FALLBACK_MODELS.iter().any(|(id, _)| *id == DEFAULT_AGY_MODEL));
        assert!(!FALLBACK_MODELS.iter().any(|(id, _)| id.starts_with("gemini-3.8-flash")));

        let tmp = tempfile::tempdir().unwrap();
        let fake = cli_route::testkit::FakeCli::new_agy(tmp.path(), "agy");
        fake.write("version.txt", "1.5.21");
        fake.write("models.txt", "");
        let mut cfg = test_cfg(tmp.path());
        cfg.agy_exe = Some(fake.exe);
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt);
        assert_eq!(resolve_model_for_effort(Some(&state), "", None), "gemini-4-neon-medium");

        state.update_ui_settings(|ui| {
            ui.default_provider = Some(ANTIGRAVITY_ROUTE.to_string());
            ui.default_model = Some("gemini-3.8-flash-medium".to_string());
        }).unwrap();
        let grp = model_group(&state, true).expect("fallback antigravity group");
        assert_eq!(grp["source"], "fallback");
        let list = grp["models"].as_array().unwrap();
        assert!(!list.iter().any(|m| m["id"].as_str().unwrap_or("").contains("3.8-flash")));
        let defaults: Vec<&Value> = list.iter().filter(|m| m["default"] == true).collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0]["id"], "gemini-4-neon-medium");
    }

    #[test]
    fn model_group_filters_agy_orchestrators_and_falls_back_saved_orchestrator_default() {
        assert!(is_agy_orchestrator("gemini-pro-orchestrator"));
        assert!(is_agy_orchestrator("gemini-pro-orchestrator-neon"));
        assert!(is_agy_orchestrator("GEMINI-PRO-ORCHESTRATOR-ARGON"));
        assert!(!is_agy_orchestrator("gemini-4-neon-medium"));
        assert!(!is_agy_orchestrator("claude-opus-5-5-high"));

        let tmp = tempfile::tempdir().unwrap();
        let fake = cli_route::testkit::FakeCli::new_agy(tmp.path(), "agy");
        fake.write("version.txt", "1.5.14");
        fake.write("models.txt", include_str!("../../cli-route/fixtures/agy_models_1_5_13.txt"));
        let mut cfg = test_cfg(tmp.path());
        cfg.agy_exe = Some(fake.exe);
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt);
        state.update_ui_settings(|ui| {
            ui.default_provider = Some(ANTIGRAVITY_ROUTE.to_string());
            ui.default_model = Some("gemini-pro-orchestrator".to_string());
        }).unwrap();

        let grp = model_group(&state, true).expect("antigravity group");
        let list = grp["models"].as_array().unwrap();
        assert_eq!(list.len(), 24);
        assert!(!list.iter().any(|m| is_agy_orchestrator(m["id"].as_str().unwrap_or(""))));
        assert!(list.iter().any(|m| m["id"] == DEFAULT_AGY_MODEL && m["default"] == true));
        let defaults: Vec<&Value> = list.iter().filter(|m| m["default"] == true).collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0]["id"], DEFAULT_AGY_MODEL);

        let catalog = grp["catalog"].as_array().unwrap();
        assert!(!catalog.iter().any(|e| {
            is_agy_orchestrator(e["id"].as_str().unwrap_or(""))
                || is_agy_orchestrator(e["base_id"].as_str().unwrap_or(""))
        }));
        let neon = catalog.iter().find(|e| e["base_id"] == "gemini-4-neon").expect("gemini-4-neon family");
        assert_eq!(neon["id"], DEFAULT_AGY_MODEL);
        assert_eq!(neon["default"], true);
    }
}
