STATUS: VERIFIED_READY

# Package 5C Report — `pkg5-c-solve-explore`

- **Brief:** `pkg5-c-solve-explore` (per `COMMON.md`, `PKG5-APPROVED.md`, `pkg5-c-solve-explore.md`)
- **Base branch / commit:** `origin/main` @ `df96a128683fa8a773551608aba9fc57875d1daa`
- **Work branch:** `work/pkg5-c-solve-explore` -> pushed to `origin/gemini/modes/pkg5-c-solve-explore`
- **Subagent orchestration:** Disjoint research and implementation delegated to Gemini 4 Neon (`flash`) subagents (Solve vs. Explore); independent pre-push audit and final re-audit performed by Gemini 4 Carbon (`pro`) (**Final Verdict: PASS**).

---

## Summary of Changes

1. **Zero-behaviour-change CSS split (`f7db31e`):** Split `.solve-why-*` rules from `solve.css` into `crates/desktop-server/assets/solve_why.css`, imported via `@import url('/assets/solve_why.css');` at line 1 of `solve.css`, and registered `/assets/solve_why.css` in `crates/desktop-server/src/mode_driver_solve.rs` (`SOLVE_ASSETS`) without modifying `index.html` or `mode_stages.js`.
2. **Collapsible `? Legend` (`solve_badges.js`, `solve_why.css`):** Wrapped `.solve-legend` inside a closed-by-default `<details class="solve-legend-disclosure" data-testid="solve-legend-disclosure">` with a styled pill toggle `<summary class="solve-legend-summary" aria-label="Badge legend" data-testid="solve-legend-toggle">? Legend</summary>`, preserving `solve_ui.test.mjs` verified-note invariants.
3. **Save Finding in Solve "Why?" (`projects.js`, `solve_steps.js`, `solve_why.js`):**
   - Added **Save Finding** (`[data-why-action="save_finding"]`) to the Solve "Why?" step actions bar.
   - Updated `promoteProjectStep` in `projects.js` to fall back to `callbacks.getActiveProjectId?.()` when `projectId` is omitted and classify Solve `superseded_by` / `badge.own === 'failed'` / `badge.effective === 'failed'` steps as `failed_approach`; exported `promoteFindingStep` and registered `globalThis.__reSearchPromoteStep` inside `initProjects` so Solve opens **Projects → Findings** with `#project-promote-form` prefilled and focused without touching `mode_stages.js`.
   - Guarded the fallback closure in `solve_steps.js` so `Save Finding` disables cleanly when `sessionId` is empty and no callback is supplied.
4. **"Why?" polish, write-up controls & Solve control styling (`solve_why.js`, `solve_why_helpers.js`, `solve_why.css`, `solve.css`, `solve_artifacts.js`, `solve_exprs.js`, `solve_transcribe.js`, `solve_setup.js`, `solve_setup_fields.js`, `formula_transcription.js`):**
   - Fixed header spacing (`e-1derivation` -> `e-1 · derivation`) via explicit separator span and flex `.solve-why-title-wrap`, plus formatted `entry_type` (`final_answer` -> `final answer`).
   - Applied shared token classes (`pill-btn sm`, `text-input`, `compact-select`) and non-empty accessible names (`aria-label` / `<label for>`) to every button, input, select, and textarea across `solve_why.js`, `solve_artifacts.js`, `solve_exprs.js`, `solve_transcribe.js`, `solve_setup.js`, `solve_setup_fields.js`, and `formula_transcription.js`.
   - Styled Write-up export format `<select>` and custom `appearance: none` checkboxes (`.writeup-inline-checkbox`, `.solve-check-row input[type="checkbox"]`, `.formula-transcription-optin`) in `solve.css` using `tokens.css` variables for Light and Dark parity while keeping `mountWriteupButton`'s signature, `data-testid="writeup-btn-bar"`, and `writeup_btn.test.mjs` expectations untouched.
   - Replaced undefined `--surface-*` / `--text-muted` / `--badge-*` tokens in `solve.css` Artifacts rules with valid `tokens.css` tokens, and made `.solve-workspace-grid` responsive (`repeat(auto-fit, minmax(min(100%, 300px), 1fr))` + `min-width: 0`) so 1280px viewports never overflow horizontally.
5. **Artifacts empty state (`solve_artifacts.js`):** `renderSolveArtifacts` now keeps the Artifacts tabpanel visible and renders a plain empty-state message (`[data-testid="solve-artifacts-empty"]`: `"No artifacts yet. Plots, tables, and exported files from calculations appear here."`) when empty, while `mountSolveArtifactsSection` passes `hideWhenEmpty: true` so the standalone bottom section continues hiding when empty (`solve_artifacts.test.mjs`).
6. **Plain wording (`run_bar.js`, `solve_state_roles.js`, `solve_steps.js`, `solve_why.js`, `solve_why_helpers.js`, `idea_state.js`, `idea*.js`):**
   - Added `sanitizeRunReason()` in `run_bar.js` (applied to `reason`, `detail`, and `openItems`) and `idea_state.js` so `max_turns`, `stopped_at_cap`, `end_turn`, `approval_needed`, `solve.*`, `proof.*`, `idea.*`, and `final_different_model_review` never surface verbatim.
   - Removed raw `criterion.id` fallback in `solve_state_roles.js` (`'Check criterion'`), formatted check names in Solve "Why?" (`formatCheckNameLabel`: e.g. `Symbolic identity`, `Dimensional analysis`) and producing code headers (`Producing calculation`), and cleaned raw field names (`library_key`, `source_id`, `start_line`) out of Solve "Why?" placeholders/errors.
   - Formatted Explore `node.kind`, `relation_to_idea`, note `action`, perspective `kind`, provider names (`Semantic Scholar`, `arXiv`, `INSPIRE-HEP`, etc.), query statuses, and direction `effort`/`method`/`risk` fallbacks.
7. **Explore & Library polish (`idea.css`, `idea*.js`, `solve.css`, `library.js`, `library_sources.js`, `project_library.css`):**
   - Styled all Explore checkboxes (`.idea-checkbox` custom `appearance: none` token box), clarifying-question `<select>` (`compact-select idea-select`), `<details class="idea-triage-group">`, `.idea-directions-loose > summary`, `.idea-quote-mark` (replacing raw browser yellow in Dark mode), and previously unstyled Explore read/net/chat/verdict containers using strictly `tokens.css` variables (0 undefined tokens).
   - Hid `#stream-status-pill` for `[data-mode-stage="explore"]` in `solve.css` so Explore's `RunBar` owns status; removed trailing hyphen from `.ui-run-bar-extra`.
   - Wrapped `.idea-verdict-table` in `.idea-table-wrap` (`overflow-x: auto`), made `.idea-map-layout` responsive (`min-width: 0`, collapsing cleanly below `1180px`), and added `overflow-wrap: anywhere` and wrapping button rules so titles/cards never clip at 1280, 1440, or 1920 px.
   - Added valid ARIA `role="listbox"` / `role="option"` on Explore map list/rows, `aria-label` on inline Explore chat citation buttons, `role="group" aria-labelledby` on Explore setup model picker, and accessible names + `pill-btn` / `compact-select` / checkbox styling in `library.js`, `library_sources.js`, and `project_library.css`.

---

## Changed & New Files (with Line Counts)

All touched source files are `<= 600` lines and all new test files are `<= 500` lines (verified by `python3 scripts/check_file_length.py --base origin/main`).

| File | Status | Lines |
| --- | --- | ---: |
| `crates/desktop-server/assets/formula_transcription.js` | Modified | 428 |
| `crates/desktop-server/assets/idea.css` | Modified | 443 |
| `crates/desktop-server/assets/idea.js` | Modified | 493 |
| `crates/desktop-server/assets/idea_chat_ui.js` | Modified | 477 |
| `crates/desktop-server/assets/idea_directions.js` | Modified | 414 |
| `crates/desktop-server/assets/idea_map.js` | Modified | 419 |
| `crates/desktop-server/assets/idea_net_ui.js` | Modified | 307 |
| `crates/desktop-server/assets/idea_read_ui.js` | Modified | 187 |
| `crates/desktop-server/assets/idea_search.js` | Modified | 580 |
| `crates/desktop-server/assets/idea_setup.js` | Modified | 512 |
| `crates/desktop-server/assets/idea_sharpen_ui.js` | Modified | 178 |
| `crates/desktop-server/assets/idea_state.js` | Modified | 586 |
| `crates/desktop-server/assets/idea_verdict_ui.js` | Modified | 357 |
| `crates/desktop-server/assets/library.js` | Modified | 585 |
| `crates/desktop-server/assets/library_sources.js` | Modified | 507 |
| `crates/desktop-server/assets/project_library.css` | Modified | 130 |
| `crates/desktop-server/assets/projects.js` | Modified | 529 |
| `crates/desktop-server/assets/run_bar.js` | Modified | 350 |
| `crates/desktop-server/assets/solve.css` | Modified | 568 |
| `crates/desktop-server/assets/solve_artifacts.js` | Modified | 383 |
| `crates/desktop-server/assets/solve_badges.js` | Modified | 444 |
| `crates/desktop-server/assets/solve_exprs.js` | Modified | 260 |
| `crates/desktop-server/assets/solve_setup.js` | Modified | 429 |
| `crates/desktop-server/assets/solve_setup_fields.js` | Modified | 474 |
| `crates/desktop-server/assets/solve_state_roles.js` | Modified | 198 |
| `crates/desktop-server/assets/solve_steps.js` | Modified | 529 |
| `crates/desktop-server/assets/solve_transcribe.js` | Modified | 518 |
| `crates/desktop-server/assets/solve_why.css` | New | 248 |
| `crates/desktop-server/assets/solve_why.js` | Modified | 556 |
| `crates/desktop-server/assets/solve_why_helpers.js` | Modified | 192 |
| `crates/desktop-server/src/mode_driver_solve.rs` | Modified | 532 |
| `crates/desktop-server/tests/pkg5c_solve_explore.test.mjs` | New | 469 |
| `crates/desktop-server/tests/pkg5c_solve_explore_browser.py` | New | 478 |
| `crates/desktop-server/tests/workbench_browser.py` | Modified (+2 lines) | 195 |

### Screenshots (`docs/reports-v025/pkg5-c-solve-explore/`)
- Solve Result Sheet + Export write-up + `? Legend`:
  - `docs/reports-v025/pkg5-c-solve-explore/solve-result-why-1440-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-result-why-1440-dark.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-result-why-1920-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-result-why-1920-dark.png`
- Solve "Why?" panel (`e-1 · derivation`, `Symbolic identity`, `Save Finding` action bar):
  - `docs/reports-v025/pkg5-c-solve-explore/solve-why-panel-1440-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-why-panel-1440-dark.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-why-panel-1920-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/solve-why-panel-1920-dark.png`
- Explore stage (Prior-work verdicts, Concept map, Node drawer, styled controls):
  - `docs/reports-v025/pkg5-c-solve-explore/explore-stage-1440-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/explore-stage-1440-dark.png`
  - `docs/reports-v025/pkg5-c-solve-explore/explore-stage-1920-light.png`
  - `docs/reports-v025/pkg5-c-solve-explore/explore-stage-1920-dark.png`

---

## Decisions & Assumptions

1. **Loading `solve_why.css` without editing `index.html` or `mode_stages.js`:** Because `index.html` and `mode_stages.js` belong to Slice A, `solve.css` loads `solve_why.css` via `@import url('/assets/solve_why.css');` (permitted under `http_srv.rs` CSP) and `mode_driver_solve.rs` serves `/assets/solve_why.css`.
2. **Wiring Solve "Why?" -> Projects Findings without editing `mode_stages.js`:** `projects.js` exposes `globalThis.__reSearchPromoteStep` during `initProjects()` (matching the existing `globalThis.__reSearchSessionRail` / `__reSearchModeStages` pattern) plus a named `promoteFindingStep` export, so `solve_steps.js` / `solve_why.js` trigger `promoteProjectStep` cleanly in the live browser while keeping Node unit tests free of `/assets/...` import failures.
3. **Preserving Package 3 (`#29`) technical evidence keys in `solve_why_helpers.js`:** Existing test `crates/desktop-server/tests/solve_why.test.mjs:238-239, 255-256` explicitly asserts `formatEvidenceSummary` returns `{ key: 'residual_latex', value: '0' }` and `{ key: 'guard_points', value: '5' }` and checks `c1.textContent.includes('residual_latex')` / `'guard_points'`. Per `COMMON.md` ("Never weaken... an existing test or assertion"), we kept those technical metric keys intact while formatting check titles (`Symbolic identity`, etc.), entry types (`final answer`), producing code labels, placeholders, and RunBar reasons/details/open items into plain wording.
4. **Hiding `#stream-status-pill` in Explore via `solve.css`:** Added `#stream-status-pill` to `#app-shell[data-mode-stage="explore"]` in `solve.css:5` (owned by Slice C) so RunBar owns status immediately without touching Slice A's `layout.css` or `app_topbar.js`.
5. **Existing tests updated:** Zero existing tests were weakened, skipped, or modified (other than the authorized 2-line journey registration in `workbench_browser.py`).
6. **Build profile env for Linux disk budget:** Full workspace `cargo test` with default `DEBUG=2` generated ~79 GB across 160+ integration test binaries and filled the 98 GB VM root overlay; running with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0` kept `target/` under ~8 GB and allowed all workspace test binaries to compile and execute cleanly.

---

## Verification Results

### Failing-Before Proof (run on split base commit `f7db31e` before implementation)
- `node --test crates/desktop-server/tests/pkg5c_solve_explore.test.mjs`: **0 passed, 6 failed**
  - `Pkg5C-1`: `'DIV' !== 'DETAILS'`
  - `Pkg5C-2`: `Why? actions bar must include Save Finding button`
  - `Pkg5C-3`: `'e-1derivation' !== 'e-1 · derivation'`
  - `Pkg5C-4`: `Artifacts tab panel must stay visible when empty` (`true !== false`)
  - `Pkg5C-5`: `paused label leaked max_turns: Paused: max_turns`
  - `Pkg5C-6`: `Offline checkbox must carry .idea-checkbox`

### Final Verification (non-root `uid=1001(antigravity)`, `RE_SEARCH_PYTHON` unset, HEAD `f439de1`)

| Command | Result | Details |
| --- | --- | --- |
| `id` | PASS | `uid=1001(antigravity)` (non-root) |
| `python3 scripts/check_file_length.py --base origin/main` | PASS | `No touched source file is over 600 lines.` |
| `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` | PASS | 0 syntax errors |
| `node --test crates/desktop-server/tests/*.test.mjs` | PASS | **397 passed, 0 failed, 0 skipped** (including 6/6 `pkg5c_solve_explore.test.mjs`) |
| `cargo build --locked -p cli` | PASS | Clean build (0 warnings in touched files) |
| `python3 crates/desktop-server/tests/workbench_browser.py --binary target/debug/re-search` | PASS | **12/12 PASS** (including `[12/12] PASS pkg5c solve why legend artifacts explore polish`) |
| `cargo test --workspace --locked --no-fail-fast` | 1642 pass / 2 pre-existing fail / 2 ignored | See Pre-Existing Failures below (proved identical on `origin/main`) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` | Pre-existing lints on `rustc 1.100.0` | **0 warnings in our only modified Rust file (`mode_driver_solve.rs`)**; see Pre-Existing Failures below |

---

## Pre-Existing Failures (Proved on Base Commit `origin/main` @ `df96a128683fa8a773551608aba9fc57875d1daa`)

All reproduced identically on an untouched checkout of `origin/main` (`df96a128683fa8a773551608aba9fc57875d1daa`) using a throwaway `CARGO_TARGET_DIR=/tmp/base-proof-target` (deleted immediately after):

1. **`cargo clippy` under `rustc 1.100.0 (0ef1bc386 2026-11-09)`** (newer than `1.97` noted in `RULES.md`):
   - `crates/ledger/src/readonly.rs:41` (`clippy::manual_range_contains`) — proved directly on `origin/main`.
   - `crates/agent/src/admission.rs:94` (`clippy::ptr_arg`), `crates/export/src/paper_map.rs:467` (`clippy::redundant_closure`), and 8 pre-existing lints in untouched `crates/desktop-server/src/{model_catalog.rs:414, model_catalog_families.rs:403, routes_lessons_ui.rs:236, solve_cli_verifier_flow.rs:33, solve_cli_verifier_resolve.rs:308, solve_cli_verifier.rs:196, turn_runner.rs:261-262}`.
   - Zero lints in our only modified Rust file (`crates/desktop-server/src/mode_driver_solve.rs`).
2. **`cargo test --locked -p desktop-server --test cli_turn_explore_http`** (`explore_conversation_turn_runs_e2e_on_claude_cli_and_antigravity`):
   - Fails on Linux on both `HEAD` and `origin/main` at `crates/desktop-server/tests/cli_turn_explore_http.rs:275` with `session.abort: "could not start the CLI: the worker runs on Windows only"`.
3. **`cargo test --locked -p mcp-server --test solve_verifier_mcp`** (`core_binary_verifier_role_isolates_tools_sandbox_checks_and_persists_verdict`):
   - Fails on Linux on both `HEAD` and `origin/main` at `crates/mcp-server/tests/solve_verifier_mcp.rs:378` (`assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)`). Note `mcp-server` has zero dependency on `desktop-server`.

---

## Could Not Run on Linux

- `cfg(windows)` code paths (AppContainer sandbox, Job Object memory limits, WebView2 desktop shell, Windows-only CLI worker runner).

---

## Bugs Noticed But Not Fixed (Out of Scope / Unowned)

- `crates/desktop-server/assets/app_sse.js` & `crates/desktop-server/assets/mode_stages.js`: Neither file forwards live `session_event` (`idea.*`) or `approval_requested`/`approval_resolved` SSE envelopes to `activeExploreCtrl.handleSseEvent(...)` (`idea.js:473`), so live Explore SSE streaming updates do not reach the Explore UI without a reload (both files are outside Slice C ownership).
- `crates/desktop-server/assets/idea.js:349-395`: `createExploreSessionController` does not wire `onCitedSince`, `onRunRound2`, `onSearchMoreNode`, or a default `onAttachPdf` callback into `renderExploreSession`, so those Explore citation-net / PDF attach actions are inert unless supplied via `deps` (left unchanged as behavioral wiring outside visual polish scope).
- `crates/desktop-server/assets/idea_state.js:210-212`: The `idea.map` SSE reducer branch clears `directions` and `map_stale` without updating `state.view.map` or `state.view.verdicts` from the incoming event payload.
- `crates/desktop-server/tests/recovery_example_browser.py:35-40`: `open_manuscript()` uses a bare `toggle.get_attribute("aria-expanded")` check immediately after `page.goto()` rather than an auto-retrying `expect(...)`, which can flake under heavy CPU contention if `app.js` finishes attaching listeners after the click (passes reliably on idle CPU; file is outside Slice C ownership).
