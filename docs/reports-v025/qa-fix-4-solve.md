STATUS: VERIFIED_READY

# Report: `qa-fix-4-solve` — Solve Flow, Setup/Steps/Why, Mode Stages & Remember-Lesson Fixes

- **Brief:** `qa-fix-4-solve`
- **Base commit (`origin/main` at start):** `b33401356e73d2b9937c964c9a3e1ca3f3c4339f`
- **Merged `origin/main` before final push:** `fe865337de96898acc2848e13e1c55f0afb37633` (PR #116, `--no-ff`, zero overlap)
- **Work branch:** `work/qa-fix-4-solve` -> pushed to `origin/gemini/modes/qa-fix-4-solve`

## Changed & New Files (Exact Line Counts via `wc -l`)

All touched/new files are strictly within the allowed list and satisfy `python3 scripts/check_file_length.py --base origin/main` (`<= 600` lines; `solve_steps.js <= 599`, `mode_stages.js <= 585`).

| File | Status | Lines | Limit | Summary |
| --- | --- | ---: | ---: | --- |
| `crates/desktop-server/assets/mode_stages.js` | Modified | 583 | 585 | Wired `onRecheck`, `onOpenSource`, `onNavigateOrigin`, `fileAndRefresh`, `submitSolveStepCorrection`; removed duplicate `mountSolveArtifactsSection` outside `Artifacts` tab; moved helpers to `mode_stages_helpers.js`. |
| `crates/desktop-server/assets/mode_stages_helpers.js` | Modified | 157 | 600 | Added `submitSolveStepCorrection`, `openSolveSessionSource`, `navigateLessonOrigin`, `fileAndRefreshSession`, `solveDagSig`, `mapPendingApprovalGrants`. |
| `crates/desktop-server/assets/solve.css` | Modified | 572 | 600 | Added `.solve-table-row--dims` 4-column grid track (`solve.css:5-8` untouched). |
| `crates/desktop-server/assets/solve_setup.js` | Modified | 436 | 600 | Filtered `renderCollapsed()` `solve-given-steps` via `isGivenSetupStep` to Given/setup steps only. |
| `crates/desktop-server/assets/solve_setup_fields.js` | Modified | 524 | 600 | Added `stripOuterTexEnvWrappers` in `renderSafeMathPreview` (preserving `MATH_ENVS` and consecutive blocks) and `.solve-table-row--dims` on Dimensions rows. |
| `crates/desktop-server/assets/solve_steps.js` | Modified | 539 | 599 | Kept `solve-result-export` / `writeup-btn-bar` mounted when `steps.length > 0 \|\| view.done`, disabled Write up until final target exists, added plain-language helper note. |
| `crates/desktop-server/assets/solve_why.js` | Modified | 571 | 600 | Preserved correction draft & kept form open with inline error on failure without opening Remember card; sent `entry_id: step.entry_id` on `attach-source`. |
| `crates/desktop-server/assets/lesson_remember.js` | Modified | 340 | 600 | Added explicit `aria-label` on `remember-text-input`, `remember-scope-select`, `remember-field-input` plus unique `<label for>` association on Scope. |
| `crates/desktop-server/assets/components.css` | Modified | 566 | 600 | Added token-only Light/Dark `.remember-*` CSS (`min-height: 30px`, focus outlines, custom checkbox styling). |
| `crates/desktop-server/src/solve_view.rs` | Modified | 596 | 600 | Mapped `SolveRunStatus::Paused(PauseReason::ApprovalNeeded)` to `RunState::Paused` when `!running && pending_approvals_count == 0`. |
| `crates/desktop-server/src/solve_routes_ext.rs` | Modified | 426 | 600 | Accepted optional `entry_id` on `attach-source` (400 malformed, 404 unknown, 409 superseded before ingest) and persisted `"by": "user"` + `"target_entry_id"`. |
| `crates/desktop-server/src/agent_models.rs` | Modified | 593 | 600 | Added `NEEDS_SOLVE_PROVIDER` (keeping `NEEDS_API_PROVIDER` intact) and mapped it in `resolve_solve_verifier_transport`. |
| `crates/desktop-server/src/solve_turn_routes.rs` | Modified | 506 | 600 | Mapped `NEEDS_API_PROVIDER` to `NEEDS_SOLVE_PROVIDER` in `resolve_solve_solver_model`. |
| `crates/research-tools/src/solve_model.rs` | Modified | 485 | 600 | Added `#[serde(default)] pub user_attached: bool` on `EvidenceQuoteRecord`. |
| `crates/research-tools/src/solve_state.rs` | Modified | 589 | 600 | Parsed `user_attached` from `by == "user"` and bound `entry.source_ref` when replaying `user_attached` `evidence.quote` with `target_entry_id`. |
| `crates/research-tools/src/solve_own_tier.rs` | Modified | 588 | 600 | Allowed `user_attached` verified quotes to qualify for `Tier::Cited` (`Found`) without downgrading `Verified`/`CheckedNumerically` and preserving `ReferenceLookup` anti-cheat honesty. |
| `crates/export/src/writeup_solve.rs` | Modified | 571 | 600 | Replaced raw `` `solve.done` `` error with `"Solve write-up requires a final answer or completed result."`. |
| `crates/desktop-server/tests/solve_artifacts.test.mjs` | Modified | 466 | 600 | Updated `mode_stages` artifacts test to assert zero duplicate `.solve-artifacts-section` outside `Artifacts` tab and verify single mount/cleanup inside `[data-active-tab="artifacts"]`. |
| `crates/desktop-server/tests/qa_slice4_solve.test.mjs` | New | 383 | 450 | Node mock-DOM regression tests covering QA-43, 48 (frontend), 49, 50, 54, 55, 57 (frontend), 60, 61, 62, 63, 64 (frontend), 07. |
| `crates/desktop-server/tests/qa_slice4_routes.rs` | New | 286 | 300 | Rust HTTP & view integration tests covering QA-44, QA-48 (bind, 404, 409 superseded, Verified preservation, model anti-cheat), QA-64, QA-65. |
| `crates/desktop-server/tests/qa_slice4_browser.py` | New | 356 | 450 | Live headless Chromium Playwright regression suite (Light/Dark, 1280/1440/1920px) covering QA-43, 44, 48, 49, 50, 54, 55, 57, 60, 61, 62, 64. |

## Decisions, Assumptions & Independent Carbon Audit Fixes

1. **`QA-43` backward compatibility with existing unit tests (`solve_why.js`):** Existing tests (`lessons_ui.test.mjs:276` omits `onStepCorrected`, returning `undefined`; `solve_ui.test.mjs:336` returns `Array.prototype.push` numeric length) expect synchronous non-object callbacks to succeed. Failure detection in `solve_why.js` checks `res && typeof res === 'object' && ('ok' in res ? !res.ok : Boolean(res.error))` (plus promise rejection in `invokeCallback`). When a model is absent, `mode_stages_helpers.js` returns `{ ok: false, error: 'Connect a model before requesting a correction.' }`, keeping the form open with the user's draft text intact and never opening `"Remember this?"`.
2. **`QA-48` tier precedence & anti-cheat hardening (Gemini 4 Carbon audit Findings #1–#3):**
   - `solve_own_tier.rs`: Evaluated `evaluate_claims_computed_tier` before `user_attached` `matched_cited_quote` for non-`ReferenceLookup` steps so attaching a supporting citation to an already-`Verified` or `CheckedNumerically` step binds `source_ref` without downgrading its computed badge.
   - `solve_state.rs`: Gated `target_entry_id` `source_ref` binding on `rec.user_attached` (`by == "user"`) so model-authored `evidence.quote` events cannot hijack or overwrite `entry.source_ref` on any step (defense-in-depth alongside `solve_own_tier.rs`).
   - `solve_routes_ext.rs`: Rejected unknown `entry_id` with `404` and superseded `entry_id` with `409` prior to ingesting sources or writing events.
3. **`QA-63` origin field compatibility (`mode_stages_helpers.js`):** `navigateLessonOrigin` reads `origin?.session_id || origin?.session` because Rust `NodeRef` serializes `session` while callers may pass `session_id`, and guards the `[data-session-id="..."]` `querySelector` fallback in `try/catch`.
4. **`QA-57` environment stripping (`solve_setup_fields.js`):** `stripOuterTexEnvWrappers` only unwraps outer non-math environments (`!MATH_ENVS.has(env)`) where `findMatchingEnvEnd` reaches the end of the trimmed input, preserving all KaTeX math environments (`equation`, `align`, etc.) and consecutive blocks; empty stripped bodies fall back to the preview placeholder.
5. **`QA-62` Given step filter (`solve_setup.js`):** `isGivenSetupStep` keeps steps with `origin` in `setup`/`given`/`user` (or mock fixtures without `origin` whose badge is `given`/`Given`) and excludes `solver`/`worker` steps so derivation steps render once in `solve_steps.js`.
6. **Updated existing test:** `crates/desktop-server/tests/solve_artifacts.test.mjs:377-448` was updated to match the approved removal of the duplicate `mountSolveArtifactsSection` outside the `Artifacts` side tab (asserting 0 `.solve-artifacts-section` on the default `graph` tab and 1 inside `[data-active-tab="artifacts"]`, while keeping `ctrl.getSolveArtifacts()` accurate and verifying blob URL revocation on stage switch).
7. **Playwright Python interpreter:** On this VM, `/opt/pyenv/shims/python3` provides Playwright + Chromium `159.0.8154.6` (whereas `/home/antigravity/antimajorana/agentik/.venv/bin/python3` is earlier on `PATH` and does not include Playwright). All Playwright commands ran under `/opt/pyenv/shims/python3` with zero network calls and non-root `uid=1001`.

## Exact Verification Commands & Measured Results

All commands ran as non-root (`uid=1001(antigravity)`) with `RE_SEARCH_PYTHON` unset.

| Command | Result |
| --- | --- |
| `python3 scripts/check_file_length.py --base origin/main` | **PASS** (`No touched source file is over 600 lines.`) |
| `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` | **PASS** (exit 0, all JS assets valid) |
| `node --test crates/desktop-server/tests/*.test.mjs` | **PASS** (**415 passed, 0 failed**, including `qa_slice4_solve.test.mjs` 6/6, `solve_artifacts.test.mjs`, `wp5_solve_simplify.test.mjs`, `rich_render_surfaces.test.mjs`, `pkg5c_solve_explore.test.mjs`, `mode_stages_mount.test.mjs`) |
| `cargo clippy --workspace --all-targets --locked -- -A clippy::manual_unwrap_or` (Rust `1.100.0`) | **0 warnings in all touched/created files**; pre-existing warnings only in untouched base files (see below) |
| `cargo test --workspace --locked --no-fail-fast` | **1645 passed, 2 failed (pre-existing on `origin/main`), 2 ignored** |
| `cargo test --locked -p research-tools --test solve_evidence_labels` | **PASS** (**4 passed, 0 failed**) |
| `cargo test --locked -p export` | **PASS** (**62 passed, 0 failed** across unit + all 14 integration targets) |
| `cargo test --locked -p desktop-server --test qa_slice4_routes --test solve_s8_s9_routes --test solve_setup_routes --test mode_shell` | **PASS** (`qa_slice4_routes` 3/3, `solve_s8_s9_routes` 3/3, `solve_setup_routes` 5/5, `mode_shell` 4/4) |
| `cargo test --locked -p desktop-server --test antigravity_route` (post-merge) | **PASS** (**9 passed, 0 failed**) |
| `cargo build --locked -p cli` | **PASS** |
| `/opt/pyenv/shims/python3 crates/desktop-server/tests/qa_slice4_browser.py --binary target/debug/re-search` | **PASS** (`PASS: qa_slice4_solve_browser`) |
| `/opt/pyenv/shims/python3 crates/desktop-server/tests/pkg5c_solve_explore_browser.py --binary target/debug/re-search` | **PASS** (`Package 5C (Solve & Explore polish) live Chromium journey passed`) |
| `/opt/pyenv/shims/python3 crates/desktop-server/tests/workbench_browser.py --binary target/debug/re-search` | **PASS** (**17/17 journeys PASS**) |

## Pre-Existing Failures on `origin/main` (Proven on `b33401356e73d2b9937c964c9a3e1ca3f3c4339f`)

Verified in a detached temporary worktree at `origin/main` (`b33401356e73d2b9937c964c9a3e1ca3f3c4339f`):

1. **`cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` (Rust `1.100.0`):** Fails on untouched `crates/ledger/src/readonly.rs:41:68` (`clippy::manual_range_contains`) and reports additional pre-existing lints in untouched files (`crates/export/src/paper_map.rs:467`, `crates/agent/src/admission.rs:94`, `crates/agent/tests/admission_edge_cases.rs:270`, `crates/agent/tests/support/mod.rs:76-263`, `crates/desktop-server/src/{model_catalog.rs:414,model_catalog_families.rs:403,routes_lessons_ui.rs:236,solve_cli_verifier_flow.rs:33,solve_cli_verifier_resolve.rs:308,solve_cli_verifier.rs:196,turn_runner.rs:261-262}`, `crates/desktop-server/tests/solve_cli_continue_and_models.rs:24`). Zero clippy warnings exist in any file touched or created by this brief.
2. **`cargo test --locked -p desktop-server --test cli_turn_explore_http`:** Fails identically on `origin/main` on Linux (`explore_conversation_turn_runs_e2e_on_claude_cli_and_antigravity`, `crates/desktop-server/tests/cli_turn_explore_http.rs:275:5`: `"could not start the CLI: the worker runs on Windows only"`).
3. **`cargo test --locked -p mcp-server --test solve_verifier_mcp`:** Fails identically on `origin/main` on Linux (`core_binary_verifier_role_isolates_tools_sandbox_checks_and_persists_verdict`, `crates/mcp-server/tests/solve_verifier_mcp.rs:378:5`: `assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)`).

## Not Run on Linux / Out-of-Scope Bugs Noticed

- **Not run on Linux:** Windows-only `cfg(windows)` AppContainer sandbox, Job Object, and WebView2 (`crates/desktop-app`) runtime paths (the 3 `worker` integration targets compile with 0 tests on Linux).
- **Out-of-scope observations (not fixed):**
  - `crates/desktop-server/assets/session_rail.js:61-77`: `__reSearchSessionRail` currently exposes `upsertSession`; `selectById` and `fileAndRefresh` are delivered by another slice (Slice 1). `mode_stages_helpers.js` safely delegates via optional chaining (`rail?.selectById`, `rail?.fileAndRefresh`) with `[data-session-id="..."]` DOM fallback for `selectById`.
  - `crates/desktop-server/src/solve_routes_ext.rs:65-75`: The `entry_id` existence/superseded check runs before `ensure_session_source` (avoiding unnecessary fetches on invalid IDs) and is not re-checked inside `ledger_write_lock` at line 123 (a concurrent supersede between validation and append is unlikely on a single-user loopback UI, noted for future hardening).
