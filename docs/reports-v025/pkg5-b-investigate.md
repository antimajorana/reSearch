STATUS: VERIFIED_READY

# Package 5B Report — Investigate Cleanup, Inline Explain, Toolbar Menus, Visual Polish, Rendered TeX

- **Brief**: `pkg5-b-investigate` (governed by `COMMON.md`, `PKG5-APPROVED.md`, `pkg5-b-investigate.md`)
- **Base branch & commit**: `main` at `df96a128683fa8a773551608aba9fc57875d1daa`
- **Work branch**: `work/pkg5-b-investigate` (pushed to `origin/gemini/modes/pkg5-b-investigate`)
- **Environment**: Linux x86_64, non-root `uid=1001(antigravity)`, `RE_SEARCH_PYTHON` unset, `rustc 1.100.0 (0ef1bc386 2026-11-09)`, Node.js v22, `/opt/pyenv/shims/python3` with Playwright 1.65.2 + bundled headless Chromium

---

## 1. Summary of Implemented Changes

1. **Zero internal `n-...` / `m-...` node IDs in visible Investigate UI**:
   - Added [`investigation_labels.js`](../../crates/desktop-server/assets/investigation_labels.js) with `isInternalNodeId`, `sanitizeVisibleLabel` (stripping both standalone IDs and embedded parenthetical backend fallback IDs such as `"proof step (m-abc123defg)"` while preserving mathematical prose like `"(n-dimensional)"`), and `humanNodeLabel`.
   - Removed `.ui-node-card-tag` and `.inv-result-tag` visible ID chips; stored internal IDs in `data-node-id` attributes only.
   - Applied `humanNodeLabel` / `sanitizeVisibleLabel` across node card headings, relation chips & tooltips, results list, outline, breadcrumbs/steps/runbar, Ask prefill, PDF lookup, read-only `.rsmap` preview, context candidates & cards, WholeMap view, and `graph_view.js` (node cards, lane titles, edge descriptions, node `aria-label`).

2. **Single clean `Next steps` hand-off row**:
   - Removed duplicated `Derive in Solve` (`derive_solve`) and `Has this been extended?` (`extend_explore`) buttons from the upper node toolbar (`NODE_ACTIONS` in `investigation_node.js`) and removed the dead action branch in `investigation_v3_shell.js`.
   - Labelled the single hand-off bar in `investigation_handoff_ui.js` with a visible `"Next steps"` heading and `role="group" aria-label="Next steps"`, holding **Derive in Solve**, **Has this been extended?**, and **Search wider in Explore** once each.

3. **Inline Explain (never opens `#canvas-drawer` or `#tab-sidetalk`)**:
   - Updated `Explain this statement` (`investigation_node_model.js`) to run `onOpenNode` (`startOpenTag` -> `/investigation/tasks` `"open"`) inline on the node card with inline `role="status"` pending feedback and `role="alert"` error reporting, without ever touching `#canvas-drawer`, `#tab-sidetalk`, or `POST /sidetalk`.

4. **Toolbar menus (`Export ▾`, `Orient options ▾`) & duplicate status suppression**:
   - Folded `Export .rsmap`, `Export HTML`, `Import .rsmap`, copyright/private-notes checkboxes (state preserved on `st`), and the `Write up` box (`mountWriteupButton` from unedited `writeup_btn.js`) into a single styled `<details data-testid="inv-export-menu">` (`Export ▾`) mounted directly inside `renderShell` (`investigation_v3_shell.js`), fixing the pre-existing bug where share/write-up controls disappeared when switching nodes.
   - Tucked `Auto-orient on open` and `Orient cap` into `<details data-testid="inv-orient-options-menu">` (`Orient options ▾`).
   - Added `wireToolbarMenu` / `positionToolbarMenuPopover` (`investigation_labels.js`) for Escape-key closing with focus return to `<summary>`, sibling menu mutual exclusion, outside-click dismissal, and symmetrical viewport/panel clamping so popovers never clip at 1280, 1440, or 1920 px.
   - Added monotonic `shareSyncSeq` guard in `investigation_share_ui.js` (`syncWithShare`) and `destroyInvestigationWriteup()` in `investigation_v3_shell.js` error/hide paths so overlapping `syncSession` calls cannot destroy a live `Write up` controller.
   - Hid `#investigation-status` whenever the Orient RunBar is active (`investigation.js` `isOrientBarVisible()` + CSS `:has()` fallback in `investigation.css`).

5. **Unified Light & Dark visual system**:
   - Styled all previously raw browser controls (`Pin as main result`, `Dim unreferenced sections`, `Proof`, `Note`, `Ask`, `Source lines`, `PDF page`, context card actions replacing nonexistent `.btn.btn-small`, notes save, symbol popover, Block B controls, disclosure triggers/popovers, checkboxes, number inputs) with shared `pill-btn sm` and theme tokens across Light and Dark modes (zero unwrapped hardcoded hex colors in Investigate CSS).
   - Added explicit separator (` · `) and flex gap inside `.inv-skip-section` pills (`investigation_skip.js`, `investigation.css`) so section titles and reading durations (e.g. `BOUNDS · 29 min`) never run together.
   - Added tokenized `:focus-visible` outlines (`2px solid var(--accent)`) across Investigate controls.

6. **Rendered TeX/Markdown statements by default with `Show raw TeX` toggle**:
   - Routed node statements and result snippets through `renderStatementProse` (`investigation_labels.js` -> shared `rich_render.js` `renderLatexPreview` / `renderRichBlock`), normalizing theorem-like environments (`thm`, `lem`, `prop`, etc.) so raw `\begin{theorem}...\end{theorem}` never displays by default.
   - Added a `Show raw TeX` / `Show rendered` toggle pill (`aria-pressed`) revealing verbatim source safely inside `<pre class="inv-node-raw-tex">` populated exclusively via `textContent`.

---

## 2. Decisions & Assumptions Recorded (Unattended Mode)

- **Split-first refactor (`71ea7be`)**: Before feature edits, split three near-limit files cleanly with zero behavior change:
  - `investigation.js` (599 -> 472 lines) -> extracted `investigation_origin_ui.js` (re-exported through `investigation_state.js` so existing unowned tests with hardcoded import maps resolve it cleanly without modifying unowned test files).
  - `investigation_v3_shell.js` (597 -> 507 lines) -> extracted `investigation_v3_entry.js`.
  - `investigation_context.js` (592 -> 515 lines) -> extracted `investigation_context_helpers.js`.
  - Registered all four new JS assets (`investigation_origin_ui.js`, `investigation_v3_entry.js`, `investigation_context_helpers.js`, `investigation_labels.js`) in `crates/desktop-server/src/mode_driver_investigate.rs`.
- **Zero-`innerHTML` mock-DOM compatibility**: Several existing unit tests pass plain prose without `window.katex` and assert `innerHtmlWrites === 0`. `renderStatementProse` routes to `renderLatexPreview` whenever structural TeX markup (`\begin{...}`, `\label`, `\ref`, `\cite`, `\emph`, etc.) is present, to `renderRichBlock` when KaTeX is available, and falls back to `el.textContent` for plain text without KaTeX — preserving all zero-`innerHTML` tests while ensuring TeX statements never render raw.
- **`graph_view.js` scoping**: `graph_view.js` is shared with Explore and Solve; `graphNodeLabel` only replaces `n-...` / `m-...` / `outline-...` internal IDs and embedded parenthetical IDs, leaving non-Investigate synthetic IDs untouched so Solve/Research graph tests keep passing.
- **Popover default alignment**: `.inv-toolbar-menu-popover` defaults to `right: 0; left: auto` so `Export ▾` and `Orient options ▾` on the right side of the toolbar do not flash/clip on the first frame before `<details>` fires its async `toggle` event, and `positionToolbarMenuPopover` symmetrically flips/clamps against `#investigation-panel` and `window.innerWidth` on both `summary` click microtask and `toggle`.
- **Obsolete existing unit tests updated**:
  - `crates/desktop-server/tests/investigation_v3_ui.test.mjs`: updated assertions that previously expected `derive_solve` and `extend_explore` buttons inside `.inv-node-actions` (upper toolbar), matching approved change #2 (one hand-off row in `Next steps`).
  - `crates/desktop-server/tests/investigation_handoff_ui.test.mjs`: updated upper-toolbar action count assertions to reflect removal of the duplicate upper hand-off buttons while keeping all `Next steps` hand-off assertions intact.

---

## 3. Changed & Added Files (Exact Line Counts)

All touched source files are `<= 600` lines (`python3 scripts/check_file_length.py --base origin/main` -> `No touched source file is over 600 lines.`). All new test files are `<= 500` lines. Zero forbidden files (`Cargo.toml`, `Cargo.lock`, `tool_defs.txt`, `tool_profiles.txt`, `writeup_btn.js`, `stage_dom_fixture.mjs`, `index.html`, `layout.css`, `components.css`, `mode_stages.js`, `docs/cloud-briefs/`) were touched.

| Lines | Status | Path |
| ---: | --- | --- |
| 590 | modified | `crates/desktop-server/assets/graph_view.js` |
| 316 | modified | `crates/desktop-server/assets/investigation.css` |
| 480 | modified | `crates/desktop-server/assets/investigation.js` |
| 274 | modified | `crates/desktop-server/assets/investigation_badges.js` |
| 515 | modified | `crates/desktop-server/assets/investigation_context.js` |
| 364 | modified | `crates/desktop-server/assets/investigation_context_cards.js` |
| 125 | added | `crates/desktop-server/assets/investigation_context_helpers.js` |
| 300 | modified | `crates/desktop-server/assets/investigation_handoff_ui.js` |
| 236 | added | `crates/desktop-server/assets/investigation_labels.js` |
| 484 | modified | `crates/desktop-server/assets/investigation_node.js` |
| 496 | modified | `crates/desktop-server/assets/investigation_node_model.js` |
| 204 | modified | `crates/desktop-server/assets/investigation_notes_ui.js` |
| 231 | modified | `crates/desktop-server/assets/investigation_orient_ui.js` |
| 139 | added | `crates/desktop-server/assets/investigation_origin_ui.js` |
| 256 | modified | `crates/desktop-server/assets/investigation_outline.js` |
| 301 | modified | `crates/desktop-server/assets/investigation_results.js` |
| 344 | modified | `crates/desktop-server/assets/investigation_share_ui.js` |
| 496 | modified | `crates/desktop-server/assets/investigation_shell.css` |
| 340 | modified | `crates/desktop-server/assets/investigation_skip.js` |
| 130 | modified | `crates/desktop-server/assets/investigation_state.js` |
| 119 | added | `crates/desktop-server/assets/investigation_v3_entry.js` |
| 519 | modified | `crates/desktop-server/assets/investigation_v3_shell.js` |
| 567 | modified | `crates/desktop-server/assets/investigation_wholemap.js` |
| 494 | modified | `crates/desktop-server/assets/investigation_wholemap_model.js` |
| 535 | modified | `crates/desktop-server/src/mode_driver_investigate.rs` |
| 442 | modified | `crates/desktop-server/tests/investigation_handoff_ui.test.mjs` |
| 453 | modified | `crates/desktop-server/tests/investigation_v3_ui.test.mjs` |
| 494 | added | `crates/desktop-server/tests/pkg5b_investigate.test.mjs` |
| 367 | added | `crates/desktop-server/tests/pkg5b_investigate_browser.py` |
| 195 | modified | `crates/desktop-server/tests/workbench_browser.py` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1280x800-light.png` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1280x800-dark.png` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1440x900-light.png` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1440x900-dark.png` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1920x1000-light.png` |
| PNG | added | `docs/reports-v025/pkg5-b-investigate/investigate-1920x1000-dark.png` |

---

## 4. Independent Gemini 4 Carbon Audit & Resolutions

An independent Gemini 4 Carbon (`pro`) audit reviewed `origin/main..2cddd6e` against `COMMON.md`, `PKG5-APPROVED.md`, and `pkg5-b-investigate.md`. It verified strict file ownership, line limits, zero untrusted `innerHTML`, and functional requirements, and flagged 3 code blockers plus minor polish items — all fixed in commit `f101e0e`:

1. **`Export ▾` popover clipping at `1280×800`**: Fixed by defaulting `.inv-toolbar-menu-popover` to right-aligned (`right: 0; left: auto`) with responsive `min-width`/`max-width`, adding symmetrical microtask + `toggle` clamping in `positionToolbarMenuPopover` / `wireToolbarMenu`, and adding live open-popover bounds assertions for both `Export ▾` and `Orient options ▾` at `1280×800`, `1440×900`, and `1920×1000` in `pkg5b_investigate_browser.py`.
2. **Embedded `(m-...)` / `(n-...)` IDs bypassing anchored regex** (from `investigation_mapview_v8.rs:108` fallback `"proof step (m-abc123defg)"`) and unsanitized `graph_view.js` lane titles: Fixed in `sanitizeVisibleLabel` / `humanNodeLabel` (`investigation_labels.js`) and `graphNodeLabel` / lane titles (`graph_view.js`), with unit regression tests in `pkg5b_investigate.test.mjs`.
3. **Concurrent `syncSession` race in `investigation_share_ui.js`**: Fixed by guarding `syncWithShare` with a monotonic `shareSyncSeq` counter and adding `destroyInvestigationWriteup()` in `investigation_v3_shell.js`'s `catch` path.
4. **Polish**: Added tokenized `:focus-visible` outlines (`investigation.css`), sibling menu auto-close, and outside-click dismissal (`wireToolbarMenu`).

---

## 5. Screenshots & Visual Verification

Captured and visually inspected all 6 Investigate Paper-view screenshots in Light and Dark themes after `f101e0e`:

- `docs/reports-v025/pkg5-b-investigate/investigate-1280x800-light.png`
- `docs/reports-v025/pkg5-b-investigate/investigate-1280x800-dark.png`
- `docs/reports-v025/pkg5-b-investigate/investigate-1440x900-light.png`
- `docs/reports-v025/pkg5-b-investigate/investigate-1440x900-dark.png`
- `docs/reports-v025/pkg5-b-investigate/investigate-1920x1000-light.png`
- `docs/reports-v025/pkg5-b-investigate/investigate-1920x1000-dark.png`

All 6 confirm: 3 columns `>= 280px`, zero horizontal overflow, clean `Export ▾` and `Orient options ▾` menus (including verified non-clipping open popover bounds at all 3 widths), KaTeX-rendered theorem statements with `Show raw TeX` pill, single `Next steps` hand-off row, properly spaced `BOUNDS · 29 min` section jump pills, zero raw unstyled buttons, and zero internal `n-`/`m-` IDs.

---

## 6. Verification Commands & Measured Results

| Command | Outcome |
| --- | --- |
| `id` | `uid=1001(antigravity)` (non-root) |
| `python3 scripts/check_file_length.py --base origin/main` | **PASS** — `No touched source file is over 600 lines.` |
| `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` | **PASS** — all JS assets valid syntax |
| `node --test crates/desktop-server/tests/*.test.mjs` | **PASS** — **397 passed, 0 failed, 0 skipped** (includes 6/6 new tests in `pkg5b_investigate.test.mjs`, which failed 0/6 prior to implementation) |
| `unset RE_SEARCH_PYTHON && CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p cli` | **PASS** — exit 0 |
| `unset RE_SEARCH_PYTHON && CARGO_PROFILE_DEV_DEBUG=0 cargo test --workspace --locked --no-fail-fast` | **1,642 passed, 2 failed, 2 ignored** across 228 test suites; both failures proven pre-existing on `origin/main` (see §7). All `desktop-server` Investigate/mode tests (`h1_mode_driver` 4/4, `h1_mode_driver_parity` 3/3, `investigation_v3_routes`, `handoff_routes`, `mode_shell`, `writeup_investigate_routes`, `desktop-server --lib` 136/136) **PASS**. |
| `unset RE_SEARCH_PYTHON && /opt/pyenv/shims/python3 crates/desktop-server/tests/workbench_browser.py --binary target/debug/re-search` | **PASS 12/12** at `2cddd6e`. After `f101e0e`: `pkg5b investigate cleanup explain menus polish` `[12/12]` **PASS** (3/3 consecutive runs, with open `Export ▾` and `Orient options ▾` popover bounds asserted at 1280/1440/1920 Light & Dark); standalone `investigation_browser.py` (including `investigation_layout_browser.py`) **PASS**; every one of the 12 journeys passed across the `f101e0e` runs, with two pre-existing timing races observed in untouched browser tests (documented in §9). |
| `unset RE_SEARCH_PYTHON && cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` | **FAIL (pre-existing on `origin/main` under `rustc 1.100.0`)** — zero warnings/errors in touched `crates/desktop-server/src/mode_driver_investigate.rs` (see §7). |

---

## 7. Pre-Existing Failures Proven on Base Commit (`df96a128`)

Verified in a clean detached worktree at `origin/main` (`df96a128683fa8a773551608aba9fc57875d1daa`), which was removed immediately after verification:

1. **`cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or`** under `rustc 1.100.0 (0ef1bc386 2026-11-09)`:
   - Fails identically on `origin/main` at `crates/ledger/src/readonly.rs:41:68` (`error: manual !Range::contains implementation`), plus pre-existing lints in untouched crates (`crates/agent/src/admission.rs:94`, `crates/export/src/paper_map.rs:467`, and untouched `desktop-server` files `model_catalog.rs:414`, `model_catalog_families.rs:403`, `routes_lessons_ui.rs:236`, `solve_cli_verifier_flow.rs:33`, `solve_cli_verifier_resolve.rs:308`, `solve_cli_verifier.rs:196`, `turn_runner.rs:261-262`).
   - Our sole touched Rust file (`crates/desktop-server/src/mode_driver_investigate.rs`) produces **0** clippy warnings or errors.
2. **`cargo test -p desktop-server --test cli_turn_explore_http --locked`**:
   - Panics identically on `origin/main` at `crates/desktop-server/tests/cli_turn_explore_http.rs:275:5` (`"could not start the CLI: the worker runs on Windows only"`).
3. **`cargo test -p mcp-server --test solve_verifier_mcp --locked`**:
   - Panics identically on `origin/main` at `crates/mcp-server/tests/solve_verifier_mcp.rs:378:5` (`assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)` because the verifier worker requires Windows).

---

## 8. Not Run / Platform Limitations

- Windows-only `cfg(windows)` AppContainer / JobObject sandbox tests (`crates/worker/tests/appcontainer_sandbox.rs`, `job_memory_limit.rs`, `python_worker.rs`) compile with 0 tests on Linux and were not executed on Windows.
- Note on `CARGO_PROFILE_DEV_DEBUG=0`: full workspace Rust builds with default `debuginfo=2` generated 79.2 GiB of integration test binaries in `target/debug/build/desktop-server` and filled the 98 GiB root overlay; building and testing with `CARGO_PROFILE_DEV_DEBUG=0` (same unoptimized codegen and assertions, stripped DWARF) kept `target/` at 16 GiB and completed all 228 suites cleanly.

---

## 9. Noticed Unfixed Bugs (Outside `pkg5-b-investigate` Ownership)

- `crates/desktop-server/tests/session_folders_browser.py:68-71`: Clicking `"Remove folder"` deletes the last remaining folder, which causes WP5-A's UI to hide `#session-folder-filter`; line 71 (`filters.select_option(label="Unfiled")`) races against that async response and flakes with a 30 s visibility timeout when the server responds quickly.
- `crates/desktop-server/tests/investigation_layout_browser.py:427-436`: Clicking `#new-investigation-btn` while already in `investigate` mode lets `expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")` resolve immediately before the new session finishes switching, occasionally racing `set_input_files` on line 435 and clearing `#investigation-file` before form submit.
- `crates/desktop-server/src/investigation_mapview_v8.rs:108`: Fallback model node label appends ` ({r.tag})` (e.g. `"proof step (m-abc123defg)"`). Now stripped on the client by `sanitizeVisibleLabel`, but the backend fallback could also drop the internal tag directly.
- `crates/desktop-server/src/assets.rs:464` & `crates/desktop-server/src/mode_driver_investigate.rs:184-187`: Shared `graph_view.js` (in `CORE_ASSETS`) imports `./investigation_labels.js` (registered in `INVESTIGATE_ASSETS`). Works today via `lookup_mode_asset` fallback and passes `h1_mode_driver`, but moving `investigation_labels.js` into `CORE_ASSETS` once `assets.rs` is editable would remove the core->investigate asset coupling.
- `crates/desktop-server/assets/investigation_legacy.js:46,76`: Deprecated legacy V1/V2 fallback renderer still prints raw `item.id` / `peer` strings.
