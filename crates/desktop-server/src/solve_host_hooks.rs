//! Desktop `SolveHostHooks` wiring S14 (`review_steps` & finish verifier batches) and
//! S20 (`compute_blind`) into the in-core `solve/1` execution loop (`solve_turn_routes.rs`).

use crate::agent_models::resolve_in_core_role_model;
use crate::approver::UiApprover;
use crate::cli_turn::CliRouteKind;
use crate::solve_cli_verifier::{
    handle_cli_review_steps, resolve_solve_verifier, run_cli_finish_review_batches,
    SolveVerifierRoute,
};
use crate::solve_workers::DesktopIsolatedWorkerFactory;
use crate::state::DesktopState;
use agent::delegate_blind::{
    compute_blind_tool_spec, run_compute_blind, BlindComputeConfig, BlindComputeRunCtx,
};
use agent::verifier_loop::{
    handle_review_steps, run_finish_review_batches, select_finish_review_targets_for,
    SolveVerifierConfig, SolveVerifierRunCtx,
};
use agent::verifier_tools::{review_steps_tool_spec, IsolatedWorkerFactory, REVIEW_STEPS};
use agent::{CancelToken, ProviderKind, SolveHostHooks, ToolSpec, Transport};
use ledger::Ledger;
use research_tools::solve_gates::{PauseTrigger, COMPUTE_BLIND};
use research_tools::solve_model::{PauseReason, ReviewPolicy, RoleModel, SolveSetup};
use research_tools::solve_state::SolveState;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::Arc;
use tools::Approver;

#[path = "solve_host_tools.rs"]
mod host_tools;

pub(crate) struct DesktopSolveHostHooks {
    pub(crate) guidance: Option<agent::solve_prompts::GuidedSolveTurn>,
    state: Arc<DesktopState>,
    env: Arc<ResearchEnv>,
    req: Value,
    solver_fallback: RoleModel,
    mcp_cache: host_tools::HostMcpCache,
    research_only: bool,
}

type BuiltRoleTransport = (Box<dyn Transport>, RoleModel);

impl DesktopSolveHostHooks {
    pub(crate) fn new(
        state: Arc<DesktopState>,
        env: Arc<ResearchEnv>,
        req: Value,
        solver_fallback: RoleModel,
    ) -> Self {
        Self {
            guidance: None,
            state,
            env,
            req,
            solver_fallback,
            mcp_cache: host_tools::HostMcpCache::default(),
            research_only: false,
        }
    }

    pub(crate) fn new_for_research(
        state: Arc<DesktopState>,
        env: Arc<ResearchEnv>,
        req: Value,
        solver_fallback: RoleModel,
    ) -> Self {
        let mut h = Self::new(state, env, req, solver_fallback);
        h.research_only = true;
        h
    }

    fn approver_and_factory(&self) -> (Arc<dyn Approver>, Arc<dyn IsolatedWorkerFactory>) {
        let factory: Arc<dyn IsolatedWorkerFactory> =
            Arc::new(DesktopIsolatedWorkerFactory::new(Arc::clone(&self.state)));
        let contained = factory.isolated_workers_contained();
        let containment = if contained {
            format!("{} isolated Solve worker", crate::solve_runtime::host_sandbox_label())
        } else {
            "desktop host (no sandboxed Python isolated worker configured)".to_string()
        };
        let approver: Arc<dyn Approver> =
            Arc::new(UiApprover::new(Arc::clone(&self.state), containment, contained));
        (approver, factory)
    }

    fn parse_role_transport(
        &self,
        role: &RoleModel,
    ) -> Option<Result<BuiltRoleTransport, String>> {
        let p_raw = role.provider.trim();
        if p_raw.is_empty() || CliRouteKind::from_provider(&p_raw.to_ascii_lowercase()).is_some() {
            return None;
        }
        let pk = ProviderKind::parse(p_raw).ok()?;
        let m = if role.model.trim().is_empty() {
            pk.default_model().to_string()
        } else {
            pk.resolve_model(role.model.trim())
        };
        Some(
            self.state
                .build_transport(pk, &m)
                .map(|transport| {
                    (
                        transport,
                        RoleModel {
                            provider: pk.cli_name().to_string(),
                            model: m,
                        },
                    )
                })
                .map_err(|e| format!("failed to build Solve compute transport: {e}")),
        )
    }

    fn build_compute_transport(
        &self,
        setup: &SolveSetup,
    ) -> Result<BuiltRoleTransport, String> {
        if let Some(ref compute_role) = setup.roles.compute {
            if let Some(res) = self.parse_role_transport(compute_role) {
                return res;
            }
        }
        if let Some(res) = self.parse_role_transport(&self.solver_fallback) {
            return res;
        }
        let (pk, m) = resolve_in_core_role_model(&self.state, "compute_worker", None, true)
            .map_err(|(_, msg)| msg)?;
        let transport = self
            .state
            .build_transport(pk, &m)
            .map_err(|e| format!("failed to build Solve compute transport: {e}"))?;
        Ok((
            transport,
            RoleModel {
                provider: pk.cli_name().to_string(),
                model: m,
            },
        ))
    }

    fn resolve_verifier_route(
        &self,
        setup_roles: Option<&research_tools::solve_model::SolveRoles>,
    ) -> Result<SolveVerifierRoute, (u16, String)> {
        let ui = self.state.load_ui_settings();
        // Only forward an explicit `req.verifier` object: top-level `req.{provider,model}` is the solver's route.
        let verifier_req = self.req.get("verifier").map(|v| json!({ "verifier": v }));
        resolve_solve_verifier(
            &self.state,
            &ui,
            setup_roles,
            verifier_req.as_ref(),
            Some(&self.solver_fallback),
        )
    }

    fn exec_review_steps(
        &self,
        ledger: &Ledger,
        session: &str,
        input: &Value,
        cancel: Option<&CancelToken>,
    ) -> (bool, String) {
        let events = match ledger.read_session(session) {
            Ok(evs) => evs,
            Err(e) => return (true, json!({ "error": e.to_string() }).to_string()),
        };
        let state = SolveState::from_events(&events);
        let setup_roles = state.setup.as_ref().map(|s| &s.roles);
        let route = match self.resolve_verifier_route(setup_roles) {
            Ok(r) => r,
            Err((_, msg)) => return (true, json!({ "error": msg }).to_string()),
        };
        match route {
            SolveVerifierRoute::InCore(target) => {
                let (approver, factory) = self.approver_and_factory();
                let config = SolveVerifierConfig::new(target.role);
                let ctx = SolveVerifierRunCtx {
                    transport: target.transport.as_ref(),
                    ledger,
                    env: Arc::clone(&self.env),
                    session,
                    config: &config,
                    approver,
                    factory: &factory,
                    cancel,
                };
                match handle_review_steps(&ctx, input) {
                    Ok(val) => (false, val.to_string()),
                    Err(err) => (true, json!({ "error": err }).to_string()),
                }
            }
            SolveVerifierRoute::Cli(target) => {
                match handle_cli_review_steps(&self.state, &self.env, session, &target, input, cancel) {
                    Ok(val) => (false, val.to_string()),
                    Err(err) => (true, json!({ "error": err }).to_string()),
                }
            }
        }
    }

    fn exec_compute_blind(
        &self,
        ledger: &Ledger,
        session: &str,
        call_id: &str,
        input: &Value,
        cancel: Option<&CancelToken>,
    ) -> (bool, String) {
        let events = match ledger.read_session(session) {
            Ok(evs) => evs,
            Err(e) => return (true, json!({ "error": e.to_string() }).to_string()),
        };
        let state = SolveState::from_events(&events);
        let Some(ref setup) = state.setup else {
            return (
                true,
                json!({ "error": "Solve setup must be recorded before `compute_blind`" })
                    .to_string(),
            );
        };
        let (transport, role) = match self.build_compute_transport(setup) {
            Ok(pair) => pair,
            Err(err) => return (true, json!({ "error": err }).to_string()),
        };
        let (_, factory) = self.approver_and_factory();
        let config = BlindComputeConfig::new(role);
        let ctx = BlindComputeRunCtx {
            transport: transport.as_ref(),
            ledger,
            env: Arc::clone(&self.env),
            session,
            config: &config,
            factory: &factory,
            cancel,
        };
        match run_compute_blind(&ctx, call_id, input) {
            Ok(res) => match serde_json::to_string(&res) {
                Ok(s) => (false, s),
                Err(e) => (true, json!({ "error": e.to_string() }).to_string()),
            },
            Err(err) => (true, json!({ "error": err }).to_string()),
        }
    }
}

impl SolveHostHooks for DesktopSolveHostHooks {
    fn guided_turn(&self) -> Option<&agent::solve_prompts::GuidedSolveTurn> {
        self.guidance.as_ref()
    }

    fn extra_tool_specs(&self) -> Vec<ToolSpec> {
        let mut specs = if self.research_only {
            Vec::new()
        } else {
            vec![review_steps_tool_spec(), compute_blind_tool_spec()]
        };
        specs.extend(host_tools::extra_host_tool_specs(
            &self.state,
            &self.env,
            &self.mcp_cache,
        ));
        specs
    }

    fn handle_host_tool(
        &self,
        ledger: &Ledger,
        session: &str,
        tool_name: &str,
        call_id: &str,
        input: &Value,
        cancel: Option<&CancelToken>,
    ) -> Option<Result<(bool, String), String>> {
        match tool_name {
            REVIEW_STEPS if !self.research_only => {
                Some(Ok(self.exec_review_steps(ledger, session, input, cancel)))
            }
            COMPUTE_BLIND if !self.research_only => {
                Some(Ok(self.exec_compute_blind(ledger, session, call_id, input, cancel)))
            }
            other => host_tools::dispatch_host_extension_tool(
                &self.state,
                &self.env,
                &self.req,
                &self.solver_fallback,
                &self.mcp_cache,
                ledger,
                session,
                other,
                input,
                cancel,
            ),
        }
    }

    fn before_solve_finish(
        &self,
        ledger: &Ledger,
        session: &str,
        input: &Value,
        cancel: Option<&CancelToken>,
    ) -> Result<Option<PauseTrigger>, String> {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Ok(Some(PauseTrigger {
                reason: PauseReason::Interrupted,
                message: "stopped by user".into(),
                open_items: Vec::new(),
            }));
        }
        let final_entry_id = input
            .get("final_entry_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if final_entry_id.is_empty() {
            return Ok(None);
        }
        let events = ledger.read_session(session).map_err(|e| e.to_string())?;
        let state = SolveState::from_events(&events);
        let Some(ref setup) = state.setup else {
            return Ok(None);
        };
        if setup.review == ReviewPolicy::Off {
            return Ok(None);
        }
        let Some(entry) = state.entry(final_entry_id) else {
            return Ok(None);
        };
        if entry.superseded_by.is_some() {
            return Ok(None);
        }
        if select_finish_review_targets_for(&state, final_entry_id, None).is_empty() {
            return Ok(None);
        }

        let route = match self.resolve_verifier_route(Some(&setup.roles)) {
            Ok(r) => r,
            Err((_, msg)) => {
                let reason = if cancel.is_some_and(CancelToken::is_cancelled) {
                    PauseReason::Interrupted
                } else {
                    PauseReason::TransportError
                };
                return Ok(Some(PauseTrigger {
                    reason,
                    message: msg,
                    open_items: Vec::new(),
                }));
            }
        };

        let finish_res = match route {
            SolveVerifierRoute::InCore(target) => {
                let (approver, factory) = self.approver_and_factory();
                let config = SolveVerifierConfig::new(target.role);
                let ctx = SolveVerifierRunCtx {
                    transport: target.transport.as_ref(),
                    ledger,
                    env: Arc::clone(&self.env),
                    session,
                    config: &config,
                    approver,
                    factory: &factory,
                    cancel,
                };
                run_finish_review_batches(&ctx, final_entry_id)
            }
            SolveVerifierRoute::Cli(target) => run_cli_finish_review_batches(
                &self.state,
                &self.env,
                session,
                &target,
                final_entry_id,
                None,
                cancel,
            ),
        };
        match finish_res {
            Ok(summary) => {
                if let Some(stuck) = summary.verification_stuck {
                    let message = stuck
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Gate G6: verification stuck (2+ consecutive rejected or incomplete batches)")
                        .to_string();
                    let open_items = stuck
                        .get("open_items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    return Ok(Some(PauseTrigger {
                        reason: PauseReason::VerificationStuck,
                        message,
                        open_items,
                    }));
                }
                Ok(None)
            }
            Err(err) => {
                let reason = if cancel.is_some_and(CancelToken::is_cancelled) {
                    PauseReason::Interrupted
                } else {
                    PauseReason::TransportError
                };
                Ok(Some(PauseTrigger {
                    reason,
                    message: err,
                    open_items: Vec::new(),
                }))
            }
        }
    }
}
