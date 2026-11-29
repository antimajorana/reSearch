//! Producing-code extraction and trivial-check citation rejection for the Solve verifier loop.

pub(crate) use research_tools::solve_verifier_core::extract_sympy_code_by_call;
#[cfg(test)]
pub(crate) use research_tools::solve_verifier_core::{
    build_handle_sources, reject_trivial_check_citation,
};
