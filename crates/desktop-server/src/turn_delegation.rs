//! Worker delegation specification & `DelegationConfig` builder extracted from `turn_runner.rs`.

use crate::agent_models::BuiltWorkerTransport;
use crate::paper_reader::PreparedPaperReader;
use crate::subagents::SubagentDef;
use agent::{
    compute_worker_tools, explore_worker_tools, lean_worker_tools, literature_worker_tools,
    CustomSubagentDelegation, DelegatedWorkerSpec, DelegationConfig, DEFAULT_WORKER_MAX_TURNS,
    EXPLORE_BRANCH_MAX_TURNS, WORKER_MAX_TOKENS,
};
use tools::Router;

pub(crate) fn make_worker_spec<'a>(
    role: &str,
    display_name: &str,
    built: &'a BuiltWorkerTransport,
    system_prompt: &str,
    allowed_tools: Vec<String>,
    max_turns: u32,
    effort: Option<String>,
) -> DelegatedWorkerSpec<'a> {
    DelegatedWorkerSpec {
        role: role.to_string(),
        display_name: display_name.to_string(),
        transport: &*built.transport,
        model: built.model.clone(),
        routing_reason: built.routing_reason.clone(),
        system_prompt: system_prompt.to_string(),
        allowed_tools,
        max_turns,
        max_tokens: WORKER_MAX_TOKENS,
        reasoning_effort: effort,
    }
}

pub(crate) struct WorkerTransportSet<'a> {
    pub compute: Option<&'a BuiltWorkerTransport>,
    pub literature: Option<&'a BuiltWorkerTransport>,
    pub lean: Option<&'a BuiltWorkerTransport>,
    pub explorer: Option<&'a BuiltWorkerTransport>,
    pub lean_router: Option<&'a Router>,
    pub paper_reader: Option<&'a PreparedPaperReader>,
    pub custom_subagents: &'a [(SubagentDef, BuiltWorkerTransport)],
    pub pinned_conventions: Option<String>,
    pub is_investigation: bool,
    pub paper_reading_turn: bool,
}

pub(crate) fn build_delegation_config<'a>(w: WorkerTransportSet<'a>) -> DelegationConfig<'a> {
    let skip = w.paper_reading_turn;
    DelegationConfig {
        compute_worker: if skip { None } else { w.compute.map(|b| {
            make_worker_spec(
                "compute_worker",
                "Compute Worker",
                b,
                "You are the isolated Compute Worker for reSearch. Use `sympy_eval` to run Python/SymPy/NumPy. \
                 Use `check_symbolic_identity(lhs, rhs, variable=x, domain=...)` for explicit domains and branch checks. \
                 Supply `limits=[(point, direction)]` or `dimensions={symbol: {base: power}}` where relevant. \
                 Use `check_convergence(run, levels, axis=..., atol=..., rtol=..., reference=...)` for precision, resolution, or basis refinement. \
                 Choose tolerances and an independent reference when available before running. Return the helper report as the last expression. \
                 Record checks and counterexamples with `tool_call_ref` on a `symbolic_computation` or `numerical_computation` Proof DAG entry. \
                 State excluded points and limitations. Treat a stable numerical result as empirical evidence. \
                 Use `set_random_seed(seed)` for stochastic calculations. Leave the final answer to the Orchestrator.",
                compute_worker_tools(),
                DEFAULT_WORKER_MAX_TURNS,
                None,
            )
        }) },
        literature_worker: w.literature.map(|b| {
            make_worker_spec(
                "literature_worker",
                "Literature Worker",
                b,
                "You are the isolated Literature Worker for reSearch. Use `arxiv_search`, `literature_search`, and `doc_ingest` to find or ingest papers. \
                 Use `search_paper_passages` to find supporting passages in ingested papers, `read_paper_lines` for numbered line ranges, and `fs_read` to inspect surrounding context. \
                 Return exact passages, source paths, line ranges and tool references alongside terms, conventions, and arXiv IDs or DOIs.",
                literature_worker_tools(),
                DEFAULT_WORKER_MAX_TURNS,
                None,
            )
        }),
        lean_worker: if skip { None } else { w.lean.map(|b| {
            make_worker_spec(
                "lean_worker",
                "Lean Prover Worker",
                b,
                "You are the isolated Lean Prover Worker for reSearch. Use `search_formal_library` to find reusable Lean and Physlib declarations in the attached workspace. \
                 Compare their statements and assumptions to the precise target. Run `lean_check` on the formalized claim without `sorry`, `admit`, or unproven axioms. \
                 Report reusable declarations, verified status, diagnostics, and recorded Proof DAG entries.",
                lean_worker_tools(),
                DEFAULT_WORKER_MAX_TURNS,
                None,
            )
        }) },
        lean_router: if skip { None } else { w.lean_router },
        explorer_worker: if skip { None } else { w.explorer.map(|b| {
            make_worker_spec(
                "explorer_worker",
                "Ultramath Explorer",
                b,
                "You are an isolated Ultramath Parallel Explorer branch for reSearch. Test only your assigned approach independently using allowed read/compute tools without modifying the Proof DAG. Report viability, exact symbolic/numerical checks, obstructions or counterexamples, and key equations concisely.",
                explore_worker_tools(),
                EXPLORE_BRANCH_MAX_TURNS,
                None,
            )
        }) },
        paper_reader: w.paper_reader.map(|r| r.as_config()),
        custom_subagents: if skip {
            Vec::new()
        } else {
            w.custom_subagents
                .iter()
                .map(|(sa, b)| CustomSubagentDelegation {
                    id: sa.id.clone(),
                    name: sa.name.clone(),
                    description: sa.description.clone(),
                    tools_profile: sa.tools_profile.clone(),
                    system_prompt: sa.system_prompt.clone(),
                    transport: &*b.transport,
                    model: b.model.clone(),
                    routing_reason: b.routing_reason.clone(),
                    reasoning_effort: sa.reasoning_effort.clone(),
                })
                .collect()
        },
        pinned_conventions: w.pinned_conventions,
        is_investigation: w.is_investigation,
    }
}
