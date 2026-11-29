//! Persisted UI settings (`ui_settings.json`), provider settings JSON view,
//! and model picker visibility preferences.

use crate::state::{write_private_file, AntigravityAck, DesktopState};
use agent::{ProviderKeyStore, ProviderKind, RoleAssignment};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

const UI_SETTINGS_FILE: &str = "ui_settings.json";
static UI_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const MAX_MODEL_PICKER_ENTRIES: usize = 1000;
const MAX_MODEL_PICKER_KEY_CHARS: usize = 200;

pub fn default_auto_approve_tools() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiSettings {
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub pinned_conventions: Option<String>,
    pub role_presets: Option<Value>,
    /// The person's acknowledgement of the Antigravity route's warning (terms risk, built-in
    /// tools outside re:Search's control), given by clicking in the Connect panel. Without
    /// it (or for an older notice version) the route refuses to start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antigravity_ack: Option<AntigravityAck>,
    #[serde(default = "default_auto_approve_tools")]
    pub auto_approve_tools: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_models: BTreeMap<String, crate::agent_models::AgentModelSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_readers_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_reader_max_parallel: Option<usize>,
    #[serde(default)]
    pub model_picker_show_older: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_picker_enabled: BTreeMap<String, bool>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            default_provider: None,
            default_model: None,
            pinned_conventions: None,
            role_presets: None,
            antigravity_ack: None,
            auto_approve_tools: default_auto_approve_tools(),
            agent_models: BTreeMap::new(),
            paper_readers_enabled: None,
            paper_reader_max_parallel: None,
            model_picker_show_older: false,
            model_picker_enabled: BTreeMap::new(),
        }
    }
}

pub fn model_picker_json(ui: &UiSettings) -> Value {
    json!({
        "show_older": ui.model_picker_show_older,
        "enabled": ui.model_picker_enabled,
    })
}

pub struct ModelPickerPatch {
    pub reset: bool,
    pub show_older: Option<bool>,
    pub enabled: Option<Vec<(String, Option<bool>)>>,
}

pub fn parse_model_picker_patch(
    val: &Value,
    current_enabled: &BTreeMap<String, bool>,
) -> Result<ModelPickerPatch, (u16, String)> {
    let obj = val
        .as_object()
        .ok_or_else(|| (400, "`model_picker` must be a JSON object".to_string()))?;

    let reset = match obj.get("reset") {
        Some(v) => v
            .as_bool()
            .ok_or_else(|| (400, "`model_picker.reset` must be a boolean".to_string()))?,
        None => false,
    };

    let show_older = match obj.get("show_older") {
        Some(v) => Some(
            v.as_bool()
                .ok_or_else(|| (400, "`model_picker.show_older` must be a boolean".to_string()))?,
        ),
        None => None,
    };

    let enabled = match obj.get("enabled") {
        Some(v) => {
            let map = v
                .as_object()
                .ok_or_else(|| (400, "`model_picker.enabled` must be a JSON object".to_string()))?;
            if map.len() > MAX_MODEL_PICKER_ENTRIES {
                return Err((
                    400,
                    format!("`model_picker.enabled` exceeds {MAX_MODEL_PICKER_ENTRIES} entries"),
                ));
            }
            let mut simulated = if reset {
                BTreeMap::new()
            } else {
                current_enabled.clone()
            };
            let mut ops = Vec::with_capacity(map.len());
            for (k, entry_val) in map {
                if k.trim().is_empty()
                    || k.chars().count() > MAX_MODEL_PICKER_KEY_CHARS
                    || k.chars().any(char::is_control)
                {
                    return Err((400, format!("invalid key in `model_picker.enabled`: `{k}`")));
                }
                let parsed = if entry_val.is_null() {
                    simulated.remove(k);
                    None
                } else if let Some(b) = entry_val.as_bool() {
                    simulated.insert(k.clone(), b);
                    Some(b)
                } else {
                    return Err((
                        400,
                        format!("`model_picker.enabled.{k}` must be a boolean or null"),
                    ));
                };
                ops.push((k.clone(), parsed));
            }
            if simulated.len() > MAX_MODEL_PICKER_ENTRIES {
                return Err((
                    400,
                    format!("`model_picker.enabled` exceeds {MAX_MODEL_PICKER_ENTRIES} entries"),
                ));
            }
            Some(ops)
        }
        None => None,
    };

    Ok(ModelPickerPatch {
        reset,
        show_older,
        enabled,
    })
}

pub fn apply_model_picker_patch(ui: &mut UiSettings, patch: ModelPickerPatch) {
    if patch.reset {
        ui.model_picker_show_older = false;
        ui.model_picker_enabled.clear();
    }
    if let Some(show_older) = patch.show_older {
        ui.model_picker_show_older = show_older;
    }
    if let Some(ops) = patch.enabled {
        for (k, v) in ops {
            match v {
                Some(b) => {
                    if ui.model_picker_enabled.len() < MAX_MODEL_PICKER_ENTRIES
                        || ui.model_picker_enabled.contains_key(&k)
                    {
                        ui.model_picker_enabled.insert(k, b);
                    }
                }
                None => {
                    ui.model_picker_enabled.remove(&k);
                }
            }
        }
    }
}

impl DesktopState {
    pub fn load_ui_settings(&self) -> UiSettings {
        let path = self.cfg.data_dir.join(UI_SETTINGS_FILE);
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write_ui_settings_locked(&self, settings: &UiSettings) -> Result<(), String> {
        fs::create_dir_all(&self.cfg.data_dir)
            .map_err(|e| format!("create data_dir failed: {e}"))?;
        let path = self.cfg.data_dir.join(UI_SETTINGS_FILE);
        let seq = UI_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .cfg
            .data_dir
            .join(format!(".ui_settings.tmp.{}.{seq}", std::process::id()));
        let mut bytes = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        write_private_file(&tmp, &path, &bytes)
    }

    pub fn save_ui_settings(&self, settings: &UiSettings) -> Result<(), String> {
        let _guard = self
            .ui_settings_lock
            .lock()
            .map_err(|_| "ui_settings lock poisoned".to_string())?;
        self.write_ui_settings_locked(settings)
    }

    pub fn update_ui_settings<F>(&self, f: F) -> Result<UiSettings, String>
    where
        F: FnOnce(&mut UiSettings),
    {
        let _guard = self
            .ui_settings_lock
            .lock()
            .map_err(|_| "ui_settings lock poisoned".to_string())?;
        let mut ui = self.load_ui_settings();
        f(&mut ui);
        self.write_ui_settings_locked(&ui)?;
        Ok(ui)
    }

    pub fn settings_json(&self) -> Result<Value, String> {
        let store = ProviderKeyStore::load_from_data_dir(&self.cfg.data_dir)?;
        let redacted = store.redacted_view();
        let ui = self.load_ui_settings();
        let has_key = |p: &str| redacted.providers.get(p).is_some_and(|e| e.configured);
        let model_picker = model_picker_json(&ui);
        Ok(json!({
            "has_anthropic_key": has_key("anthropic"),
            "has_openai_key": has_key("openai"),
            "has_gemini_key": has_key("gemini"),
            "has_ollama_key": has_key("ollama"),
            "providers": redacted.providers,
            "roles": redacted.roles,
            "default_provider": ui.default_provider.unwrap_or_else(|| redacted.roles.solver.provider.cli_name().to_string()),
            "default_model": ui.default_model.unwrap_or_else(|| redacted.roles.solver.model.clone()),
            "pinned_conventions": ui.pinned_conventions.unwrap_or_default(),
            "role_presets": ui.role_presets.unwrap_or_else(|| json!({})),
            "auto_approve_tools": ui.auto_approve_tools,
            "agent_models": ui.agent_models,
            "paper_readers_enabled": ui.paper_readers_enabled,
            "paper_reader_max_parallel": ui.paper_reader_max_parallel,
            "model_picker": model_picker,
        }))
    }
}

pub fn update_provider_roles_from_ui(roles: &mut RoleAssignment, ui: &UiSettings) {
    if let Some(p_raw) = &ui.default_provider {
        if let Ok(pk) = ProviderKind::parse(p_raw) {
            roles.solver.provider = pk;
            if let Some(m) = &ui.default_model {
                if !m.trim().is_empty() {
                    roles.solver.model = pk.resolve_model(m);
                }
            }
        }
    }
}
