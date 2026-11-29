//! Validation, persistence, and deepest-first closure prompt rendering for the Solve
//! verifier loop (`verifier_loop.rs`).

pub use research_tools::solve_verifier_core::build_solve_review_prompt;
pub(crate) use research_tools::solve_verifier_core::{
    build_solve_review_prompt_with_code, entry_digest, pause_trigger_json, persist_solve_verdicts,
    solve_verifier_system_prompt, validate_report_verdict, validate_target_batch,
};
