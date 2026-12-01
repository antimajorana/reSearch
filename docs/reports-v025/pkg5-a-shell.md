STATUS: VERIFIED_READY

# Package 5 Slice A (`pkg5-a-shell`) — Verification & Hand-Back Report

- **Brief**: `pkg5-a-shell`
- **Base branch**: `origin/ui/v024-pkg5-simplification-and-polish`
- **Base commit**: `c04a916501af89af7d6be9c6eaa10f8974416124` (branched from `origin/main` `df96a12`, including zero-behaviour split `00351d4` and unverified WIP draft `c04a916`)
- **Target branch**: `gemini/modes/pkg5-a-shell` (local work branch `work/pkg5-a-shell`)

---

## 1. Summary of Changes (All 8 Owner-Approved Items)

1. **Canvas only in Research**
   - Hidden `#canvas-toggle`, `#canvas-drawer`, `#canvas-resizer`, and `#tab-dag` in Solve, Investigate, and Explore via JS (`app_topbar.js` `syncCanvasForMode`, `workbench.js` `setDrawerOpen`) and CSS (`layout.css`).
   - Research keeps Canvas, closed by default (`index.html` `data-canvas-open="false"`, `app.js` `boot()`).
   - `Ctrl+\` (`workbench.js`), `re-search:select-tab` postMessage (`app_topbar.js`), `activateCanvasTab` (`app_topbar.js`), and `setDrawerOpen('canvas', true)` (`workbench.js`) are no-ops outside Research (or while `data-mode-stage` is active).
   - Switching from Research (with Canvas open) to Solve/Investigate/Explore closes and hides Canvas and resets `canvasManuallySet`; switching back restores Research's closed-by-default rule.
   - Focus guard (`app.js` `applyModeChrome` + `workbench.js` `setDrawerOpen`): `#canvas-toggle` is hidden before `setDrawerOpen('canvas', false)` runs, and focus moves to `#active-session-title` (`tabindex="-1"`) rather than a hidden toggle if focus was inside `#canvas-drawer`.
2. **Status**
   - `#stream-status-pill` and `#pipeline-bar` are hidden in Solve, Investigate, and Explore (`app_topbar.js`, `layout.css`).
   - In Research, `#pipeline-bar` shows only while `startLivePipeline` is active (`workbench.js`) and stays hidden after `finishLivePipeline` and `applySessionTelemetry`.
3. **Rail**
   - Removed static `not built yet` badge and `disabled`/`aria-disabled` on `#new-explore-btn` (`index.html`, `new_menu.js`). Clicking `#new-explore-btn` dispatches `re-search:new-mode` and opens Explore setup directly in `#explore-session-stage` via `mode_stages.js` `openNewExploreSetup`.
   - Removed `#home-explore-card` from `index.html` and removed its top-level auto-mount from `new_menu.js` (keeping `mountExploreCard` exported for backwards-compatible unit tests).
   - Renamed rail footer button (`lessons.js` `mountLessonsNavButton`) to **`Lessons`** with full phrase tooltip (`"What I have learnt — view, edit, or delete saved correction lessons"`) and `aria-label="Lessons — What I have learnt"`, while preserving `LESSONS_PAGE_TITLE = 'What I have learnt'` for the modal dialog heading.
   - Added `flex-wrap: wrap` and compact horizontal padding/gap to `.rail-footer` (`layout.css`) after `pkg5a_shell_browser.py` caught a 20.4 px horizontal overflow at the 264 px rail when `"Settings & Connect"` was shown (0 connected providers).
   - Set `title="Manage folders"` and `aria-label="Manage folders"` on `#manage-session-folders` (`index.html`).
4. **Workspace pill**
   - Added `normalizeWorkspacePath(p)` in `session_rail.js` (strips `\\?\UNC\`, `\\?\`, trailing slashes while preserving roots).
   - Updated `updateWorkspaceBadges` (`session_rail.js`) so `#active-workspace-pill` displays only the folder basename (`basenameOf(normalized)`), places the full normalized path in `title`, and hides `#active-workspace-pill` outside Research unless `opts.explicit === true`.
   - Tracked explicitly attached per-session workspaces in `app_topbar.js` (`markExplicitWorkspace` / `isExplicitWorkspace` backed by `localStorage['re-search-explicit-workspaces']`) and wired `app.js` so non-Research sessions inheriting the server launch `--workspace` hide `#active-workspace-pill` unless explicitly attached (`sess.workspace_attached` or user attach via `handleAttachWorkspace`).
5. **Composer & Hero**
   - Deleted duplicate `#composer-effort-btn` and `#effort-popover` (`index.html`, `modals.css`, `composer.js`, `effort_picker.js`, `workbench.js`).
   - `#composer-effort` owns effort selection with per-session persistence (`effort_picker.js`, `app.js`, `app_sse.js`). Reordered `applySession` before `applySessionEffort` in `app.js` and prioritized remembered per-session overrides over stale `meta.reasoning_effort` in `effort_picker.js` so unsent effort overrides survive session switching.
   - Added 18 px spacing between "Investigate a paper →" and "Open a research project →" on the hero (`components.css` `.project-shortcut + .project-shortcut`).
6. **Settings > Agents & Models (`subagents.js`)**
   - Rendered Orchestrator (`orchestrator`), Full Solution Verifier (`full_verifier`), and Research Strategist (`strategist`) plus Custom Specialists up front.
   - Collapsed all remaining built-in workers under `<details class="subagents-advanced-workers">` (`<summary>Advanced worker overrides</summary>`), closed by default (preserving open state across live catalog refreshes), using safe DOM APIs and the same filtered newest-per-family catalog (`getVisibleCatalogForProvider`).
7. **Settings > Advanced**
   - Collapsed `<details id="connect-advanced" class="connect-advanced">` by default (`index.html`).
8. **Projects / Sources**
   - Removed dead legacy project-tab button remnants (`#project-tab-question`, `#project-tab-open-questions`, `#project-tab-validation`) from `index.html`.
   - **Grep proof (unused at runtime)**:
     `rg -n "project-tab-(question|open-questions|validation)" crates/desktop-server/assets/ crates/desktop-server/src/` returned **0 matches** (`projects_tabs.js` mounts `#project-tab-overview`, `#project-tab-findings`, `#project-tab-sources`, `#project-tab-experiments` and keeps the combined subpanels `#project-question-panel`, `#project-open-questions-panel`, `#project-validation-panel`).
   - Research Canvas Sources: `index_sources.html` starts `.formal-library` (Physlib) `hidden`; `canvas_sources_search.js` hides and collapses (`hidden = true; open = false`) `#session-literature` (Search History) whenever empty and unhides it when non-empty.
   - Fixed Projects → Solve and Projects → Explore transitions (`mode_stages.js` `dismissProjectsOverlay`, `new_menu.js`) found by the independent Gemini 4 Carbon audit so `#projects-open-btn` resets from `"Back to research"` to `"Projects"` and `data-project-overview="true"` is cleanly cleared.

---

## 2. Changed & New Files (Exact Line Counts vs `origin/main`)

Every touched source file is `<= 600` lines; new test files are `<= 500` lines; `app.js`, `app_sse.js`, `app_topbar.js` are `<= 550` lines.

### Assets & Rust (`crates/desktop-server/`)
| File | Lines | Notes |
| --- | ---: | --- |
| `crates/desktop-server/assets/app.js` | 514 | Research-only Canvas/status chrome, explicit workspace tracking, applySession/effort ordering, focus fix |
| `crates/desktop-server/assets/app_sse.js` | 456 | `c04a916` effort sync persistence flags |
| `crates/desktop-server/assets/app_topbar.js` | 532 | `isCanvasAllowedForMode`, `syncCanvasForMode`, `wireModeStageEvents`, explicit workspace store |
| `crates/desktop-server/assets/canvas_sources_search.js` | 479 | Collapse & hide `#session-literature` when empty |
| `crates/desktop-server/assets/components.css` | 541 | Hero `.project-shortcut + .project-shortcut` spacing (`00351d4` split HITL styles) |
| `crates/desktop-server/assets/components_hitl.css` | 52 | Split from `components.css` in `00351d4` |
| `crates/desktop-server/assets/composer.js` | 580 | Removed `#effort-popover` Esc handling (`c04a916`) |
| `crates/desktop-server/assets/effort_picker.js` | 124 | Removed popover DOM; kept per-session persistence; prefer remembered choice over stale `meta` |
| `crates/desktop-server/assets/index.html` | 564 | Removed `#home-explore-card`, `#effort-popover`, `#composer-effort-btn`, legacy project-tab buttons, Explore `not built yet`; updated `#manage-session-folders`; collapsed `#connect-advanced` |
| `crates/desktop-server/assets/index_sources.html` | 62 | Start `.formal-library` `hidden` |
| `crates/desktop-server/assets/layout.css` | 480 | Hide Canvas/status in Explore + Solve/Investigate; wrap & compact `.rail-footer` for 264 px rail |
| `crates/desktop-server/assets/lessons.js` | 462 | Rail footer button `"Lessons"` with full `"What I have learnt…"` tooltip & `aria-label` |
| `crates/desktop-server/assets/modals.css` | 383 | Deleted `#effort-popover` rules; added `.subagents-advanced-workers` disclosure styles |
| `crates/desktop-server/assets/mode_stages.js` | 584 | Added `openNewExploreSetup`, `dismissProjectsOverlay`, `syncFromRail` guard, `re-search:session-activated` dispatch |
| `crates/desktop-server/assets/mode_stages_helpers.js` | 87 | Split from `mode_stages.js` in `00351d4` |
| `crates/desktop-server/assets/new_menu.js` | 336 | Enabled Explore without `not built yet`; added `enableExploreButton`; removed `#home-explore-card` auto-mount |
| `crates/desktop-server/assets/session_rail.js` | 311 | Added `normalizeWorkspacePath`; basename-only `#active-workspace-pill` hidden outside Research unless explicit |
| `crates/desktop-server/assets/subagents.js` | 534 | Up-front primary roles (`orchestrator`, `full_verifier`, `strategist`); collapsed `"Advanced worker overrides"` `<details>` |
| `crates/desktop-server/assets/workbench.js` | 532 | Research-only `startLivePipeline` / `setDrawerOpen('canvas', true)` / `Ctrl+\`; hidden-toggle focus fallback |
| `crates/desktop-server/assets/workbench_canvas.js` | 86 | Split from `workbench.js` in `00351d4` |
| `crates/desktop-server/src/assets.rs` | 500 | `c04a916` test assertion `"home-explore-card"` → `"new-explore-btn"` |
| `crates/desktop-server/src/assets_table.rs` | 50 | `00351d4` registered split assets |

### Tests (`crates/desktop-server/tests/`)
| File | Lines | Category & Reason for Update |
| --- | ---: | --- |
| `crates/desktop-server/tests/pkg5a_shell.test.mjs` | 446 | **New** Node regression suite covering all 8 Slice A items + audit regressions |
| `crates/desktop-server/tests/pkg5a_shell_browser.py` | 308 | **New** Playwright regression suite covering all 8 items, Light/Dark 1280/1440/1920, Projects→Solve/Explore, Canvas focus |
| `crates/desktop-server/tests/workbench_browser.py` | 195 | Registered `check_pkg5a_shell` only (per brief) |
| `crates/desktop-server/tests/hitl_ui.test.mjs` | 355 | `00351d4` split stylesheet reference |
| `crates/desktop-server/tests/navigation.test.mjs` | 211 | Added `isCanvasAllowedForMode`/`normalizeSessionMode` stubs; updated returning-session Canvas expectation to closed-by-default |
| `crates/desktop-server/tests/lessons_ui.test.mjs` | 447 | Updated obsolete `#open-lessons-btn` assertion to `"Lessons"` text + `LESSONS_PAGE_TITLE` in `title` |
| `crates/desktop-server/tests/workbench_stage10_11.test.mjs` | 215 | Removed obsolete `#effort-popover` / `#composer-effort-btn` required-ID assertions (note: brief referred to this file as `workbench_stage10_ui.test.mjs`) |
| `crates/desktop-server/tests/wp5_shell_simplify.test.mjs` | 558 | Updated obsolete assertions for `#home-explore-card` removal and Research-only Canvas |
| `crates/desktop-server/tests/mode_stages_browser.py` | 282 | Updated obsolete Explore-disabled / `#home-explore-card` steps to click enabled `#new-explore-btn` and use `#explore-session-stage` |
| `crates/desktop-server/tests/investigation_layout_browser.py` | 503 | Updated obsolete Research Canvas auto-open and Investigate Canvas-open assertions to match Research-only default-closed Canvas |
| `crates/desktop-server/tests/new_menu_and_rail.test.mjs` | 337 | *Not listed in brief (disjoint from pkg5-b/c)*: updated obsolete Explore-disabled / `not built yet` assertions |
| `crates/desktop-server/tests/mode_stages_mount.test.mjs` | 532 | *Not listed in brief (disjoint from pkg5-b/c)*: updated 3 obsolete `exploreEntry.built === false` lines |
| `crates/desktop-server/tests/session_folders_browser.py` | 74 | *Not listed in brief (disjoint from pkg5-b/c)*: updated `"Folders…"` → `"Manage folders"` and fixed last-folder-removed wait race where `#session-folder-filter` intentionally hides when 0 folders remain |
| `crates/desktop-server/tests/pkg4_browser.py` | 346 | *Not listed in brief (disjoint from pkg5-b/c)*: expanded `.subagents-advanced-workers > summary` before checking `#agent-model-compute_worker` |
| `crates/desktop-server/tests/pkg3_browser.py` | 274 | *Merge note for `pkg5-c`*: added 2 lines at `:258-259` (Research DAG cite section, disjoint from Solve/Explore edits in `pkg5-c`) to open Research Canvas before clicking `#tab-latex`, required so `workbench_browser.py` passes 12/12 under `COMMON.md` |

---

## 3. Decisions & Assumptions

1. **Explicit vs inherited workspace detection (`app.js`, `app_topbar.js`, `session_rail.js`)**: `routes_session.rs:209` copies the server's launch `--workspace` into `meta.workspace_root` on every new session regardless of mode. Because `routes_session.rs` is outside Slice A's owned Rust files, Slice A tracks user-attached session workspaces in `localStorage['re-search-explicit-workspaces']` (plus honoring `sess.workspace_attached` if present) so Solve/Investigate/Explore sessions launched under `--workspace` hide `#active-workspace-pill` unless explicitly attached.
2. **Keeping `mountExploreCard` exported**: Non-owned `mode_stages_mount.test.mjs` tests `mountExploreCard` directly. We removed `#home-explore-card` from `index.html` and removed the top-level auto-mount from `new_menu.js`, while leaving the `mountExploreCard` export intact.
3. **Physlib `isFormalLibraryAvailable` compatibility**: Non-owned `wp5_projects_sources.test.mjs:342-349` asserts that `workspace_root: '/workspace/lean-physlib'` unhides `.formal-library` while `formal_library_available: false` or empty `workspace_root` hides it. We preserved that contract and added `hidden` to `index_sources.html` so Physlib starts hidden on initial paint and when no workspace is configured.
4. **Updating obsolete tests outside `pkg5-a-shell.md`'s list**: `COMMON.md` takes precedence ("Every browser journey in `workbench_browser.py` must print PASS"). We applied minimal, strictly scoped updates to obsolete assertions in `new_menu_and_rail.test.mjs`, `mode_stages_mount.test.mjs`, `session_folders_browser.py`, `pkg4_browser.py`, and a 2-line Canvas-open guard at `pkg3_browser.py:258-259` (Research section only).
5. **Debuginfo profile env vars on Linux VM**: Used `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (as documented in `HANDOFF-v025.md`) because default DWARF symbols filled `target/` to 79.7 GiB on the 98 GiB overlay filesystem.

---

## 4. Verification Commands & Exact Measured Results

Environment: non-root user `uid=1001(antigravity)`, `RE_SEARCH_PYTHON` unset, `rustc 1.100.0 (0ef1bc386 2026-11-09)`, Playwright `1.65.2` + bundled Chromium in isolated `/tmp/re-search-pw-venv`.

| Command | Result |
| --- | --- |
| `python3 scripts/check_file_length.py --base origin/main` | **PASS** — `No touched source file is over 600 lines.` |
| `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` | **PASS** — 0 syntax errors |
| `node --test crates/desktop-server/tests/*.test.mjs` | **PASS** — `397 passed, 0 failed, 0 skipped` |
| `CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p cli` | **PASS** — compiled cleanly |
| `/tmp/re-search-pw-venv/bin/python crates/desktop-server/tests/workbench_browser.py --binary target/debug/re-search` | **PASS** — **12/12 PASS** (`workbench 1440x900`, `workbench 1024x768`, `workbench 390x844`, `research display`, `pdf preview`, `recovery example`, `investigation`, `session folders`, `mode stages`, `pkg3`, `pkg4`, `pkg5a shell simplification and polish`) |
| Standalone `investigation_layout_browser.py::check_investigation_layout` | **PASS** — `Package 1 layout, Whole paper graph, Canvas/DAG chrome, and composer tests passed` |
| `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 cargo test --workspace --locked --no-fail-fast` | **1,642 passed; 2 failed; 2 ignored** — both failures proven pre-existing on base `c04a916` (see Section 5) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` | **Pre-existing failures on Rust 1.100.0** in untouched crates (`ledger`, `agent`, `export`, and untouched `desktop-server` modules); 0 warnings in any Slice A file (see Section 5) |

---

## 5. Pre-Existing Failures Proven on Base Commit `c04a916`

Verified in a detached git worktree at base `c04a916` (`git worktree add --detach /tmp/reSearch-base-proof c04a916`):

1. **`-p desktop-server --test cli_turn_explore_http`** (`explore_conversation_turn_runs_e2e_on_claude_cli_and_antigravity`):
   - Fails identically on base `c04a916` (`panicked at crates/desktop-server/tests/cli_turn_explore_http.rs:275:5`) on Linux because `JobObjectSandbox` returns `"could not start the CLI: the worker runs on Windows only"`.
2. **`-p mcp-server --test solve_verifier_mcp`** (`core_binary_verifier_role_isolates_tools_sandbox_checks_and_persists_verdict`):
   - Fails identically on base `c04a916` (`panicked at crates/mcp-server/tests/solve_verifier_mcp.rs:378:5: assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)`).
3. **Rust `1.100.0` `cargo clippy` lints in untouched crates**:
   - Proven on base `c04a916`: `crates/ledger/src/readonly.rs:41:68` (`clippy::manual_range_contains`).
   - Also observed in untouched files under Rust 1.100.0: `crates/agent/src/admission.rs:94` (`clippy::ptr_arg`), `crates/export/src/paper_map.rs:467` (`clippy::redundant_closure`), and untouched `desktop-server` files (`model_catalog.rs`, `model_catalog_families.rs`, `routes_lessons_ui.rs`, `solve_cli_verifier*.rs`, `turn_runner.rs`). Zero warnings in `assets.rs` or `assets_table.rs`.

---

## 6. Independent Gemini 4 Carbon Audit & Resolutions

An independent Gemini 4 Carbon (`pro`) audit reviewed the entire diff and probed live Chromium before final verification. All actionable findings inside Slice A's scope were fixed and covered by regression tests before final verification:
- **Fixed (P1)**: Clicking `#new-explore-btn` or `#new-solve-btn` while Projects was open left `data-project-overview="true"` stuck and `#projects-open-btn` showing `"Back to research"`. Fixed via `dismissProjectsOverlay()` in `mode_stages.js` + event ordering in `new_menu.js`, covered by live assertions in `pkg5a_shell_browser.py`.
- **Fixed (P2)**: Leaving Research while focused inside `#canvas-drawer` briefly focused `#canvas-toggle` before hiding it. Fixed in `app.js` `applyModeChrome` + `workbench.js` `setDrawerOpen`, covered in `pkg5a_shell_browser.py`.
- **Fixed (P2)**: Unsent effort override on a previously started session was reverted on switch-away-and-back. Fixed in `app.js` (`applySession` before `applySessionEffort`) + `effort_picker.js` (remembered override beats stale `meta.reasoning_effort`), covered in `pkg5a_shell.test.mjs`.
- **Fixed (P3)**: Replaced `C:\Users\antimajorana\...` fixture in `pkg5a_shell.test.mjs` with `C:\Users\alice\...`; added `1920x1000` viewport overflow check in `pkg5a_shell_browser.py`; committed `session_folders_browser.py`.

---

## 7. What Could Not Be Run on Linux & Bugs Noticed Outside Owned Files

- **Not run on Linux**: Windows-only `cfg(windows)` code (`AppContainerSandbox`, `JobObjectSandbox`, native WebView2 `re-search-app.exe`).
- **Bugs noticed outside Slice A's owned files (not fixed)**:
  1. `crates/desktop-server/src/lib.rs:248` and `crates/desktop-server/src/routes_session.rs:209,218-220`: Launch `--workspace` and `POST /api/sessions` validate via `ResearchEnv::with_workspace` but discard the canonicalized `PathBuf`, storing the raw uncanonicalized string (unlike `crates/desktop-server/src/workspace_ops.rs:141-145`). On Windows, if `--workspace` is passed as an 8.3 short path (`ANTIMA~1`), the server sends the 8.3 path to the UI (`normalizeWorkspacePath` in JS cannot expand Windows 8.3 short names). Canonicalizing `cfg.workspace_root` in `lib.rs` and `routes_session.rs` via `strip_verbatim_prefix` would close this completely.
  2. `crates/desktop-server/assets/canvas_sources.js:59`: `isFormalLibraryAvailable` treats any non-empty `sess.workspace_root` as Physlib-configured when `formal_library_available`/`physlib_available` are omitted by the backend (kept intact to avoid breaking non-owned `wp5_projects_sources.test.mjs:344`).
  3. `crates/desktop-server/assets/workbench.js:464-481`: Narrowing viewport `<= 780px` closes the left rail and widening back to `1440px` leaves it closed (pre-existing responsive behavior).
  4. `crates/desktop-server/assets/index_investigation.html:16`: Raw `<input type="file">` (`Choose File`) in Primary paper card (owned by `pkg5-b-investigate`).

---

## 8. Verification Screenshots (`docs/reports-v025/pkg5-a-shell/`)

All 12 screenshots were captured via headless Chromium and visually inspected (Light + Dark at 1440×900 and 1920×1000):

- **Research hero**:
  - `docs/reports-v025/pkg5-a-shell/research-hero-1440x900-light.png`
  - `docs/reports-v025/pkg5-a-shell/research-hero-1440x900-dark.png`
  - `docs/reports-v025/pkg5-a-shell/research-hero-1920x1000-light.png`
  - `docs/reports-v025/pkg5-a-shell/research-hero-1920x1000-dark.png`
- **Solve stage**:
  - `docs/reports-v025/pkg5-a-shell/solve-stage-1440x900-light.png`
  - `docs/reports-v025/pkg5-a-shell/solve-stage-1440x900-dark.png`
  - `docs/reports-v025/pkg5-a-shell/solve-stage-1920x1000-light.png`
  - `docs/reports-v025/pkg5-a-shell/solve-stage-1920x1000-dark.png`
- **Investigate stage**:
  - `docs/reports-v025/pkg5-a-shell/investigate-stage-1440x900-light.png`
  - `docs/reports-v025/pkg5-a-shell/investigate-stage-1440x900-dark.png`
  - `docs/reports-v025/pkg5-a-shell/investigate-stage-1920x1000-light.png`
  - `docs/reports-v025/pkg5-a-shell/investigate-stage-1920x1000-dark.png`
