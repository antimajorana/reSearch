//! Shared desktop server state, pending UI approvals, settings, and provider construction.

use crate::auth::AuthGuard;
use crate::sse::SseHub;
use crate::DesktopConfig;
use agent::{
    AnthropicConfig, AnthropicTransport, GeminiConfig, GeminiTransport, OpenAiConfig, OpenAiTransport,
    ProviderKeyStore, ProviderKind, SecretKey, Transport,
};
use ledger::Ledger;
use research_tools::{validate_session_id, EditPreview, ResearchEnv};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

pub(crate) const DEFAULT_SESSION_TITLE: &str = "Research Session";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_model_title: Option<bool>,
    pub workspace_root: Option<String>,
    /// An explicitly detached or restored session must not inherit the launch workspace.
    #[serde(default)]
    pub workspace_detached: bool,
    pub pinned_conventions: Option<String>,
    #[serde(default)]
    pub verification_mode: bool,
    #[serde(default)]
    pub calculation_mode: bool,
    pub model_preset: Option<String>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    pub created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_info: Option<ForkInfo>,
    /// `Some("claude-cli")` / `Some("antigravity")` once the session is bound to that
    /// subscription-CLI route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub deleted: bool,
}

impl SessionMeta {
    pub(crate) fn allows_model_title(&self) -> bool {
        self.allow_model_title.unwrap_or(self.title == DEFAULT_SESSION_TITLE)
    }
}

/// Route value stored in [`SessionMeta::route`] (and accepted as `provider`) for the
/// Claude subscription route (the Claude Code CLI driven by re:Search).
pub const CLAUDE_CLI_ROUTE: &str = "claude-cli";

/// Route value stored in [`SessionMeta::route`] (and accepted as `provider`) for the
/// Antigravity route (the Antigravity CLI driven by re:Search). Also the route label in
/// its ledger start events.
pub const ANTIGRAVITY_ROUTE: &str = "antigravity";

/// Route value stored in [`SessionMeta::route`] (and accepted as `provider`) for the
/// OpenAI Codex CLI subscription route.
pub const CODEX_CLI_ROUTE: &str = "codex-cli";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkInfo {
    pub parent_session: String,
    pub forked_at_seq: u64,
    pub modified_assumption: Option<String>,
}

pub use crate::ui_settings::{default_auto_approve_tools, update_provider_roles_from_ui, UiSettings};

#[derive(Debug, Clone, Serialize)]
pub struct PendingApprovalView {
    pub call_id: String,
    pub caller: String,
    pub session: String,
    pub tool_id: String,
    pub effect: String,
    pub allow_session_approve: bool,
    pub canonical_args: String,
    pub digest: String,
    pub scope: String,
    pub containment: String,
    pub contained: bool,
    pub edit_preview: Option<EditPreview>,
    pub created_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ApprovalDecision {
    pub digest: String,
    pub approved: bool,
    pub approve_for_session: bool,
    pub responder: String,
}

pub struct PendingSlot {
    pub view: PendingApprovalView,
    pub decision: Mutex<Option<ApprovalDecision>>,
    pub cv: Condvar,
}

pub type ClaudeAuthCacheEntry = (
    std::time::Instant,
    PathBuf,
    Result<cli_route::claude_auth::ClaudeAuthProbe, String>,
);

pub struct DesktopState {
    pub cfg: DesktopConfig,
    pub auth: AuthGuard,
    pub sse: Arc<SseHub>,
    pub active_turns: Mutex<HashSet<String>>,
    pub(crate) backup_downloads: Mutex<HashMap<String, crate::projects::backup::Download>>,
    pub pending_approvals: Mutex<HashMap<(String, String), Arc<PendingSlot>>>,
    pub ledger_write_lock: Mutex<()>,
    /// Serializes load-modify-save updates to `ui_settings.json`.
    pub ui_settings_lock: Mutex<()>,
    /// Running subscription-CLI turns (`claude-cli`, `antigravity`, `codex-cli`), by session: route kind + stop handle.
    pub cli_turns: Mutex<HashMap<String, (crate::cli_turn::CliRouteKind, cli_route::StopHandle)>>,
    /// Running in-core API / ChatGPT turns, by session: cooperative cancellation token.
    pub api_turns: Mutex<HashMap<String, agent::CancelToken>>,
    /// Session-scoped human-approved capability grants keyed by `(session_id, effect)`.
    pub session_capability_grants: Mutex<HashMap<(String, policy::EffectClass), crate::session_lifecycle::SessionCapabilityGrant>>,
    /// Model lists fetched from providers, kept for [`crate::model_catalog::CACHE_TTL`].
    pub catalog: crate::model_catalog::Catalog,
    /// `claude --version` output once a probe succeeded (a failed probe is not kept).
    pub claude_version: std::sync::OnceLock<String>,
    /// Last authentication error reported by a Claude CLI turn; cleared on turn completion.
    pub claude_auth_error: Mutex<Option<String>>,
    /// Short-TTL cache for `claude auth status --json` probes (`M11`).
    pub claude_auth_cache: Mutex<Option<ClaudeAuthCacheEntry>>,
    /// Sign in with ChatGPT: tokens, sign-in attempts and the browser opener.
    pub chatgpt: crate::chatgpt::ChatGptHub,
    /// `agy --version` output once a probe succeeded (a failed probe is not kept).
    pub agy_version: std::sync::OnceLock<String>,
    /// Last authentication error reported by an Antigravity CLI turn; cleared on turn completion.
    pub agy_auth_error: Mutex<Option<String>>,
    /// Generation-tagged `agy models` cache, kept for [`crate::model_catalog::CACHE_TTL`].
    pub agy_models: Mutex<(u64, Option<crate::antigravity::AgyModelCache>)>,
    /// `codex --version` output once a probe succeeded (a failed probe is not kept).
    pub codex_version: std::sync::OnceLock<String>,
    /// Last authentication error reported by a Codex CLI turn; cleared on turn completion.
    pub codex_auth_error: Mutex<Option<String>>,
    /// Stage 15 Human-in-the-Loop steer queue and pending checkpoint slots.
    pub hitl: crate::hitl::HitlHub,
    /// H3 bounded per-session incremental projection caches for view/poll paths.
    pub projections: crate::projection_cache::DesktopProjections,
    /// Cached sandboxed SymPy worker for Solve notebook `algebra` checks.
    pub(crate) algebra_worker: Mutex<Option<crate::solve_algebra_worker::CachedAlgebraWorker>>,
}

impl DesktopState {
    pub fn new(cfg: DesktopConfig, auth: AuthGuard, sse: Arc<SseHub>, chatgpt: crate::chatgpt::ChatGptHub) -> Self {
        let (persisted_claude_err, persisted_agy_err, persisted_codex_err) =
            load_persisted_cli_auth_errors(&cfg.data_dir);
        Self {
            cfg,
            auth,
            sse,
            active_turns: Mutex::new(HashSet::new()),
            backup_downloads: Mutex::new(HashMap::new()),
            pending_approvals: Mutex::new(HashMap::new()),
            ledger_write_lock: Mutex::new(()),
            ui_settings_lock: Mutex::new(()),
            cli_turns: Mutex::new(HashMap::new()),
            api_turns: Mutex::new(HashMap::new()),
            session_capability_grants: Mutex::new(HashMap::new()),
            catalog: crate::model_catalog::Catalog::default(),
            claude_version: std::sync::OnceLock::new(),
            claude_auth_error: Mutex::new(persisted_claude_err),
            claude_auth_cache: Mutex::new(None),
            chatgpt,
            agy_version: std::sync::OnceLock::new(),
            agy_auth_error: Mutex::new(persisted_agy_err),
            agy_models: Mutex::new((0, None)),
            codex_version: std::sync::OnceLock::new(),
            codex_auth_error: Mutex::new(persisted_codex_err),
            hitl: crate::hitl::HitlHub::default(),
            projections: crate::projection_cache::DesktopProjections::default(),
            algebra_worker: Mutex::new(None),
        }
    }

    /// Persist or remove `<data_dir>/cli-auth-state.json` from current CLI auth error slots (`M11`).
    pub(crate) fn persist_cli_auth_errors(&self) {
        let claude = self.claude_auth_error.lock().ok().and_then(|g| g.clone());
        let antigravity = self.agy_auth_error.lock().ok().and_then(|g| g.clone());
        let codex = self.codex_auth_error.lock().ok().and_then(|g| g.clone());
        let path = self.cfg.data_dir.join(CLI_AUTH_STATE_FILE);
        if claude.is_none() && antigravity.is_none() && codex.is_none() {
            let _ = fs::remove_file(&path);
            return;
        }
        if fs::create_dir_all(&self.cfg.data_dir).is_err() {
            return;
        }
        let payload = PersistedCliAuthErrors { claude, antigravity, codex };
        if let Ok(bytes) = serde_json::to_vec(&payload) {
            let tmp = self.cfg.data_dir.join(format!("{CLI_AUTH_STATE_FILE}.tmp"));
            let _ = write_private_file(&tmp, &path, &bytes);
        }
    }

    /// Deny (never approve) pending approval cards of `session`, optionally only the one
    /// bound to `digest`. Used when the caller went away, the turn was stopped, or the
    /// server shuts down; `responder` says why. Returns how many cards were denied.
    pub fn deny_pending(&self, session: &str, digest: Option<&str>, responder: &str) -> usize {
        let slots: Vec<Arc<PendingSlot>> = match self.pending_approvals.lock() {
            Ok(map) => map
                .iter()
                .filter(|((sid, _), slot)| sid == session && digest.is_none_or(|d| slot.view.digest == d))
                .map(|(_, slot)| Arc::clone(slot))
                .collect(),
            Err(_) => return 0,
        };
        let mut denied = 0;
        for slot in slots {
            if let Ok(mut dec) = slot.decision.lock() {
                if dec.is_none() {
                    *dec = Some(ApprovalDecision {
                        digest: slot.view.digest.clone(),
                        approved: false,
                        approve_for_session: false,
                        responder: responder.to_string(),
                    });
                    slot.cv.notify_all();
                    denied += 1;
                }
            }
        }
        denied
    }

    /// Stop every running subscription-CLI turn of `kind` and deny its open approval cards.
    pub fn stop_cli_turns_of(&self, kind: crate::cli_turn::CliRouteKind) -> usize {
        let targets: Vec<(String, cli_route::StopHandle)> = match self.cli_turns.lock() {
            Ok(map) => map
                .iter()
                .filter(|(_, (k, _))| *k == kind)
                .map(|(sid, (_, h))| (sid.clone(), h.clone()))
                .collect(),
            Err(_) => return 0,
        };
        for (sid, h) in &targets {
            h.stop();
            self.deny_pending(sid, None, "supervisor: route turns stopped");
        }
        targets.len()
    }

    /// Stop every running subscription-CLI turn (kills each CLI process tree), then wait up to
    /// five seconds for those turns to record `session.abort` and delete their `mcp.json`
    /// (the process may exit right after this, e.g. when the app window closes).
    pub fn stop_all_cli_turns(&self) {
        let handles: Vec<cli_route::StopHandle> = match self.cli_turns.lock() {
            Ok(map) => map.values().map(|(_, h)| h.clone()).collect(),
            Err(_) => return,
        };
        if handles.is_empty() {
            return;
        }
        for h in handles {
            h.stop();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if self.cli_turns.lock().map(|m| m.is_empty()).unwrap_or(true) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    pub fn open_ledger(&self) -> Result<Ledger, String> {
        self.open_ledger_readwrite()
    }

    pub fn open_ledger_readwrite(&self) -> Result<Ledger, String> {
        Ledger::open_readwrite(&self.cfg.data_dir).map_err(|e| e.to_string())
    }

    pub fn open_ledger_readonly(&self) -> Result<Option<Ledger>, String> {
        Ledger::open_readonly(&self.cfg.data_dir).map_err(|e| e.to_string())
    }

    pub fn session_dir(&self, session_id: &str) -> Result<PathBuf, String> {
        validate_session_id(session_id).map_err(|e| e.to_string())?;
        Ok(self.cfg.data_dir.join("sessions").join(session_id))
    }

    pub fn meta_path(&self, session_id: &str) -> Result<PathBuf, String> {
        Ok(self.session_dir(session_id)?.join("meta.json"))
    }

    pub fn load_meta(&self, session_id: &str) -> Option<SessionMeta> {
        let path = self.meta_path(session_id).ok()?;
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save_meta(&self, meta: &SessionMeta) -> Result<(), String> {
        let dir = self.session_dir(&meta.id)?;
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create session dir: {e}"))?;
        let path = dir.join("meta.json");
        let tmp = dir.join(format!(".meta.tmp.{}", std::process::id()));
        let mut bytes = serde_json::to_vec_pretty(meta).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        fs::write(&tmp, &bytes).map_err(|e| format!("failed to write meta: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("failed to install meta: {e}"))?;
        Ok(())
    }

    pub fn list_meta_ids(&self) -> Vec<String> {
        let root = self.cfg.data_dir.join("sessions");
        let Ok(rd) = fs::read_dir(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in rd.flatten() {
            if entry.path().join("meta.json").is_file() {
                if let Some(name) = entry.file_name().to_str() {
                    if validate_session_id(name).is_ok() {
                        out.push(name.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    }

    pub(crate) fn session_restore_pending(&self, session_id: &str) -> Result<bool, String> {
        validate_session_id(session_id).map_err(|e| e.to_string())?;
        self.cfg.data_dir.join(research_tools::session_activity::pending_name(session_id))
            .try_exists().map_err(|e| e.to_string())
    }

    pub fn session_exists(&self, session_id: &str) -> Result<bool, String> {
        if self.session_restore_pending(session_id)? { return Ok(false); }
        if let Some(meta) = self.load_meta(session_id) {
            return Ok(!meta.deleted);
        }
        let Some(ledger) = self.open_ledger_readonly()? else {
            return Ok(false);
        };
        Ok(ledger.session_head(session_id).map_err(|e| e.to_string())?.is_some())
    }

    pub(crate) fn workspace_for(&self, meta: Option<&SessionMeta>) -> Option<PathBuf> {
        match meta {
            Some(m) if m.workspace_detached => None,
            _ => meta.and_then(|m| m.workspace_root.as_ref()).map(PathBuf::from)
                .or_else(|| self.cfg.workspace_root.clone()),
        }
    }

    pub fn research_env_for_session(&self, session_id: &str) -> Result<ResearchEnv, String> {
        let ws = self.workspace_for(self.load_meta(session_id).as_ref());
        let env = match ws {
            Some(root) => ResearchEnv::with_workspace(self.cfg.data_dir.clone(), root)
                .map_err(|e| e.to_string())?,
            None => ResearchEnv::new(self.cfg.data_dir.clone()),
        };
        Ok(env.with_endpoints(self.cfg.literature_endpoints.clone()))
    }

    pub fn pending_for_session(&self, session_id: &str) -> Vec<PendingApprovalView> {
        let Ok(map) = self.pending_approvals.lock() else {
            return Vec::new();
        };
        let mut list: Vec<PendingApprovalView> = map
            .iter()
            .filter(|((sid, _), _)| sid == session_id)
            .map(|(_, slot)| slot.view.clone())
            .collect();
        list.sort_by_key(|v| v.created_ms);
        list
    }

    pub fn resolve_pending(
        &self,
        session_id: &str,
        call_id: &str,
        digest: &str,
        approved: bool,
        approve_for_session: bool,
    ) -> Result<(), (u16, String)> {
        let slot = {
            let map = self
                .pending_approvals
                .lock()
                .map_err(|_| (500, "pending approval map poisoned".to_string()))?;
            map.get(&(session_id.to_string(), call_id.to_string())).cloned()
        }
        .ok_or_else(|| (404, format!("no pending approval `{call_id}` for `{session_id}`")))?;

        if slot.view.digest != digest {
            return Err((400, "approval digest mismatch".to_string()));
        }
        let mut dec = slot
            .decision
            .lock()
            .map_err(|_| (500, "approval slot lock poisoned".to_string()))?;
        if dec.is_some() {
            return Err((409, "approval already resolved".to_string()));
        }
        *dec = Some(ApprovalDecision {
            digest: digest.to_string(),
            approved,
            approve_for_session: approved && approve_for_session && slot.view.allow_session_approve,
            responder: "desktop-ui".to_string(),
        });
        slot.cv.notify_all();
        Ok(())
    }

    pub fn build_transport(
        &self,
        provider: ProviderKind,
        model: &str,
    ) -> Result<Box<dyn Transport>, String> {
        let store = ProviderKeyStore::load_from_data_dir(&self.cfg.data_dir).unwrap_or_default();
        // The base URL comes only from launch configuration or saved settings, never from a
        // request body: the stored provider key is sent to whatever host this names.
        let (base_url, _) = self.base_url_for(provider, &store);

        let live_https_stream = self.cfg.api_base_override.is_none() && base_url.starts_with("https://");
        match provider {
            ProviderKind::ChatGpt => crate::chatgpt::build_transport(self),
            ProviderKind::Anthropic => {
                let cfg = AnthropicConfig {
                    base_url,
                    stream: live_https_stream,
                    ..AnthropicConfig::default()
                };
                match AnthropicTransport::from_env(cfg.clone()) {
                    Ok(t) => Ok(Box::new(t)),
                    Err(env_err) => {
                        if let Some(raw) = store.key_for(ProviderKind::Anthropic) {
                            let secret = SecretKey::new(raw.to_string()).map_err(|e| e.to_string())?;
                            let t = AnthropicTransport::new(cfg, secret, "providers.json")
                                .map_err(|e| e.to_string())?;
                            Ok(Box::new(t))
                        } else {
                            Err(env_err.to_string())
                        }
                    }
                }
            }
            ProviderKind::OpenAi | ProviderKind::Ollama => {
                let cfg = OpenAiConfig {
                    provider,
                    base_url: base_url.clone(),
                    stream: live_https_stream,
                    ..OpenAiConfig::default()
                };
                match OpenAiTransport::from_env(cfg.clone()) {
                    Ok(t) => Ok(Box::new(t)),
                    Err(env_err) => {
                        if let Some(raw) = store.key_for(provider) {
                            let secret = SecretKey::new(raw.to_string()).map_err(|e| e.to_string())?;
                            let t = OpenAiTransport::new(cfg, Some(secret), "providers.json")
                                .map_err(|e| e.to_string())?;
                            Ok(Box::new(t))
                        } else {
                            Err(env_err.to_string())
                        }
                    }
                }
            }
            ProviderKind::Gemini => {
                let cfg = GeminiConfig {
                    base_url,
                    model: model.to_string(),
                    ..GeminiConfig::default()
                };
                match GeminiTransport::from_env(cfg.clone()) {
                    Ok(t) => Ok(Box::new(t)),
                    Err(env_err) => {
                        if let Some(raw) = store.key_for(ProviderKind::Gemini) {
                            let secret = SecretKey::new(raw.to_string()).map_err(|e| e.to_string())?;
                            let t = GeminiTransport::new(cfg, secret, "providers.json")
                                .map_err(|e| e.to_string())?;
                            Ok(Box::new(t))
                        } else {
                            Err(env_err.to_string())
                        }
                    }
                }
            }
        }
    }
}

const CLI_AUTH_STATE_FILE: &str = "cli-auth-state.json";

#[derive(Default, Serialize, Deserialize)]
struct PersistedCliAuthErrors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    antigravity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    codex: Option<String>,
}

fn load_persisted_cli_auth_errors(data_dir: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let raw = match fs::read_to_string(data_dir.join(CLI_AUTH_STATE_FILE)) {
        Ok(s) => s,
        Err(_) => return (None, None, None),
    };
    match serde_json::from_str::<PersistedCliAuthErrors>(&raw) {
        Ok(st) => (
            st.claude.filter(|s| !s.trim().is_empty()),
            st.antigravity.filter(|s| !s.trim().is_empty()),
            st.codex.filter(|s| !s.trim().is_empty()),
        ),
        Err(_) => (None, None, None),
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn write_private_file(tmp: &Path, dst: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(tmp).map_err(|e| format!("failed to open `{}`: {e}", tmp.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("failed to write `{}`: {e}", tmp.display()))?;
    let _ = f.sync_all();
    drop(f);
    fs::rename(tmp, dst).map_err(|e| format!("failed to install `{}`: {e}", dst.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub use crate::upload_codec::decode_base64;
pub(crate) use crate::upload_codec::{parse_multipart_files, UploadedFile};

