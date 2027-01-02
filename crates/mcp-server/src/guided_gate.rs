//! Server-side enforcement of `CORE_GUIDED_ACTION` for guided `Work together` CLI turns.

use research_tools::solve_defs::SOLVE_FINISH;

/// Read-only / verification tools allowed during guided `review` turns (plus `mcp_ext__*`).
pub const REVIEW_READ_ONLY_TOOLS: &[&str] = &[
    "sympy_eval",
    "check_run",
    "expr_show",
    "check_expression_sanity",
    "ledger_query",
    "read_paper_lines",
    "search_paper_passages",
    "lean_verify",
    "external_cas_eval",
];

/// Validate whether `tool_name` may execute under `CORE_GUIDED_ACTION`.
///
/// - `None` or blank: unrestricted (normal turn).
/// - `"approaches"` / `"recap"`: no tools permitted.
/// - `"review"`: strictly `REVIEW_READ_ONLY_TOOLS` plus `mcp_ext__*`.
/// - any other non-empty guided action (`"step"`, `"revise"`, `"check"`, `"challenge"`, `"explain"`):
///   all registered tools except `solve_finish`.
pub fn check_guided_tool_allowed(guided_action: Option<&str>, tool_name: &str) -> Result<(), String> {
    let Some(action) = guided_action.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let lower = action.to_ascii_lowercase();
    match lower.as_str() {
        "approaches" | "recap" => Err(format!(
            "guided `{lower}` turn does not permit tool execution; reply directly"
        )),
        "review" => {
            if REVIEW_READ_ONLY_TOOLS.contains(&tool_name) || tool_name.starts_with("mcp_ext__") {
                Ok(())
            } else {
                Err(format!(
                    "tool `{tool_name}` is withheld during guided `review` turns"
                ))
            }
        }
        _ => {
            if tool_name == SOLVE_FINISH {
                Err("`solve_finish` is withheld during guided `Work together` turns".into())
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_guided_tool_allowed;

    #[test]
    fn guided_gate_enforces_none_no_tools_review_and_step_policies() {
        // None / blank: unrestricted.
        assert!(check_guided_tool_allowed(None, "solve_finish").is_ok());
        assert!(check_guided_tool_allowed(Some("  "), "step_record").is_ok());

        // approaches / recap: deny all tools.
        for action in ["approaches", "recap", "RECAP"] {
            for tool in ["sympy_eval", "expr_show", "solve_finish", "mcp_ext__s__t"] {
                let err = check_guided_tool_allowed(Some(action), tool).unwrap_err();
                assert!(err.contains("does not permit tool execution"), "{err}");
            }
        }

        // review: allow only read-only/verification + mcp_ext__*.
        for allowed in [
            "sympy_eval",
            "check_run",
            "expr_show",
            "check_expression_sanity",
            "ledger_query",
            "read_paper_lines",
            "search_paper_passages",
            "lean_verify",
            "external_cas_eval",
            "mcp_ext__sym__integrate",
        ] {
            assert!(
                check_guided_tool_allowed(Some("review"), allowed).is_ok(),
                "expected `{allowed}` to be allowed in review"
            );
        }
        for denied in ["step_record", "solve_finish", "fs_write", "set_session_title"] {
            let err = check_guided_tool_allowed(Some("review"), denied).unwrap_err();
            assert!(err.contains("withheld during guided `review`"), "{err}");
        }

        // step / revise / check / challenge / explain: allow tools except solve_finish.
        for action in ["step", "revise", "check", "challenge", "explain"] {
            assert!(check_guided_tool_allowed(Some(action), "sympy_eval").is_ok());
            assert!(check_guided_tool_allowed(Some(action), "step_record").is_ok());
            assert!(check_guided_tool_allowed(Some(action), "lean_verify").is_ok());
            let err = check_guided_tool_allowed(Some(action), "solve_finish").unwrap_err();
            assert!(err.contains("`solve_finish` is withheld"), "{err}");
        }
    }
}
