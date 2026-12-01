STATUS: VERIFIED_READY

# Report: `qa-fix-1-shell` — App Shell, Topbar, SSE, Lessons, Library & OCR Fixes

- **Brief:** `qa-fix-1-shell`
- **Base commit (`origin/main` at branch creation):** `b33401356e73d2b9937c964c9a3e1ca3f3c4339f`
- **Merged `origin/main` before final push (`--no-ff`):** `fe865337de96898acc2848e13e1c55f0afb37633` (zero conflicts; unrelated commits in `cli-route`, `desktop-server/src/antigravity.rs`, `mcp-server`)
- **Branch pushed:** `gemini/modes/qa-fix-1-shell`
- **Environment:** Linux x86_64 non-root (`uid=1001(antigravity)`), `RE_SEARCH_PYTHON` unset, `rustc 1.100.0 (0ef1bc386 2026-11-09)`, Node.js v22, Playwright Chromium 159.0.8154.6

## Summary of Fixes Implemented

All 19 confirmed QA findings (`QA-01, 02, 03, 04, 06, 08, 09, 10, 11, 12, 13, 14, 15, 16, 17, 18, 22, 52, 53`) plus `app.js` hooks for `QA-07/63` were implemented across strictly disjoint batches (using Gemini 4 Neon subagents for Batch 2 Lessons and Batch 3 OCR/Library/CSS), followed by an independent Gemini 4 Carbon audit whose 4 empirical blockers (B1–B4) and 4 polish notes were resolved and re-verified:

1. **`QA-01` (`app_topbar.js`):** Guarded `re-search:select-tab` in `wirePostMessageBridge` with `shell?.getAttribute('data-project-overview') !== 'true' && !shell?.getAttribute('data-mode-stage')`.
2. **`QA-02` (`app_topbar.js`):** Narrow rail open (`<= 780px`) focuses first visible non-disabled control inside `#left-rail` (`#new-investigation-btn`, falling back to `#rail-close-btn`), never focusing hidden `#new-research-btn` inside closed `#rail-more-menu`.
3. **`QA-08` (`app_topbar.js`):** `openRenameSessionModal` captures opener element before closing `#topbar-session-menu` (resolving menu items to `#topbar-session-menu-btn`, and `initTopbarSessionMenu` calls `close(true)` before `onRename`), restoring focus on `<dialog>` `close` (guarded by `isConnected !== false`).
4. **`QA-03` (`app_sse.js`):** Left `src/auth.rs` untouched. When `EventSource` errors with `readyState === EventSource.CLOSED`, probes `/api/sessions/${id}` via `fetch` with `X-ReSearch-Token`; on HTTP 401 shows `"Session token expired — reopen from re-search desktop"` in both status pill (`err`) and toast.
5. **`QA-18` (`app_sse.js`):** Changed `onModelSelected` to pass `{ silent: true, persist: false }` to `setReasoningEffort` so unsent dropdown switches do not persist per-session effort prematurely (both model and effort persist symmetrically on Send in `app.js`).
6. **`QA-22` (`app.js`, `app_sse.js`):** Tracked `sendingSessionId` / `stopRequestedDuringSend` around `api.sendMessage(...)`. Stop / `Esc` during an in-flight `sendMessage` sets `stopRequestedDuringSend = true` and shows `"Stopping..."` without firing a premature HTTP 409; once `sendMessage` resolves, immediately calls `api.stopTurn(sessionId)`.
7. **`QA-53` (`app_sse.js`):** Forwarded `idea.*` and `evidence.*` SSE `session_event` payloads (`{ kind: d.kind, payload: d.payload ?? d.data ?? {} }`) to `globalThis.__reSearchModeStages?.getExploreController?.()?.handleSseEvent?.(...)`.
8. **`QA-04` + `QA-07/63` hooks (`app.js`):** Called `syncTopbarSessionMenu(topbarMenuEls(el), d.session || { id: d.id, title: d.session?.title || d.id, archived: false })` inside `onSessionActivated`. Extended `globalThis.__reSearchSessionRail` with `fileAndRefresh`, `selectById`, `getSessionTitle`, `getActiveSessionId`, and `getActiveSessionMode` while preserving `upsertSession`.
9. **`QA-06` (`new_menu.js`):** Set `if (entry.title) btn.title = entry.title; btn.classList?.add('mode-disabled');` inside `if (!entry.built)` of `bindNewMenu`.
10. **`QA-09` (`workbench_canvas.js`):** Disabled `#canvas-wide-btn` with descriptive tooltip `"Wide Canvas view is unavailable at this window width"` whenever computed `maxCanvas <= 520`, kept synchronized on init, resize, width updates, click, and `data-rail-open` mutations.
11. **`QA-10` (`projects.css`):** Added `#app-shell[data-project-overview="true"] #topbar-title-rename-btn` and `#app-shell[data-project-overview="true"] #session-usage-line` to the `display: none;` rule.
12. **`QA-11` (`guide.js`):** Updated Providers & Effort guide text to `"Choose provider, model, and reasoning effort beside Send."`.
13. **`QA-12` (`model_settings.js`):** Captured focused control identity (`id` or `data-model-key`) inside `hostEl` before `hostEl.replaceChildren(wrap)` and restored focus to the matching control after re-render.
14. **`QA-13` (`usage_tracker.js`, `usage_tracker.test.mjs`):** Removed raw `(model.attempt)` internal event identifier from `.usage-intro` copy (plain language only).
15. **`QA-14, 15, 16, 17` (`lessons.js`, `session_rail.js`, `routes_lessons_ui.rs`, `modals.css`, `lessons_ui.test.mjs`):**
    - Replaced Lessons overlay `<div>` with native `<dialog id="lessons-dialog-overlay" class="workbench-dialog">` opened via `showModal()` (native `Escape`, blocks `Ctrl+B`/`Ctrl+K` via `dialog[open]`, closes on backdrop click, restores focus to opener / `#open-lessons-btn`, preserves initial focus inside dialog across async `mgr.refresh()`, and suppresses async `close` focus theft when navigating to an origin session).
    - Added explicit `aria-label` + `.text-input`/`.compact-select` (`>= 28px` height) on all 7 Lessons controls, styled `.lesson-origin-link` with wrapping (`white-space: normal; overflow-wrap: anywhere; max-width: 100%`), and added Light/Dark token-based `.lessons-*` / `.lesson-*` styles in `modals.css`.
    - Added `{ preserveStatus: true }` to `refresh()` in restore, edit, and delete handlers so `[data-testid="lessons-status"]` is never wiped.
    - Set `data-session-id` on `.session-item` in `session_rail.js`, attached cached `session_title` in `routes_lessons_ui.rs` `handle_list_notes` (read-only ledger/meta lookup), preferred `session_title` over raw `s-...` IDs in `formatOriginLabel`, and wired `defaultNavigateOrigin` to close the modal (`{ restore: false }`) and navigate via `globalThis.__reSearchSessionRail.selectById` / `[data-session-id]`.
16. **`QA-52` (`index.html`, `connect.js`, `ocr_settings.js`, `library.js`, `library_sources.js`, `library_dialog.js`, `assets_table.rs`, `modals.css`):**
    - Preserved exact 6 `#settings-tab-*` tabs (`pkg4_browser.py` invariant).
    - Added `<div id="ocr-settings-host"></div>` in `#settings-panel-advanced`, lazily mounted `createOcrSettingsPanel` from `connect.js` on Advanced load/tab switch, and applied `.text-input` / `.pill-btn sm` / `aria-label` in `ocr_settings.js`.
    - Added `#open-library-btn` inside `#rail-more-menu` opening native `<dialog id="library-dialog" class="workbench-dialog">` via new `library_dialog.js` (registered only in `crates/desktop-server/src/assets_table.rs`), passing `getSessionTitle` into `library.js` (preserving `library_ui.test.mjs` fallback `'kandinsky-main'` / `'exp-sess-1 (read)'` when omitted), and suppressing async `close` focus theft on `"Open session"` navigation.
    - Added Light/Dark token-based `.ocr-settings-*` and `.library-*` styles in `modals.css`, hid duplicate inner `.library-pane-title` inside `#library-dialog-host`, and styled checkboxes with `accent-color: var(--accent)`.

## Changed and New Files (with Exact Line Counts)

All files satisfy `python3 scripts/check_file_length.py --base origin/main` and every brief/test cap:

| File | Status | Lines | Cap |
| --- | --- | ---: | ---: |
| `crates/desktop-server/assets/index.html` | Modified | 578 | <= 600 |
| `crates/desktop-server/assets/app.js` | Modified | 538 | <= 550 |
| `crates/desktop-server/assets/app_sse.js` | Modified | 485 | <= 550 |
| `crates/desktop-server/assets/app_topbar.js` | Modified | 527 | <= 550 |
| `crates/desktop-server/assets/new_menu.js` | Modified | 338 | <= 600 |
| `crates/desktop-server/assets/workbench_canvas.js` | Modified | 113 | <= 600 |
| `crates/desktop-server/assets/guide.js` | Modified | 59 | <= 600 |
| `crates/desktop-server/assets/model_settings.js` | Modified | 299 | <= 600 |
| `crates/desktop-server/assets/usage_tracker.js` | Modified | 281 | <= 600 |
| `crates/desktop-server/assets/lessons.js` | Modified | 520 | <= 600 |
| `crates/desktop-server/assets/session_rail.js` | Modified | 334 | <= 600 |
| `crates/desktop-server/assets/projects.css` | Modified | 267 | <= 600 |
| `crates/desktop-server/assets/modals.css` | Modified | 581 | <= 600 |
| `crates/desktop-server/assets/connect.js` | Modified | 503 | <= 600 |
| `crates/desktop-server/assets/ocr_settings.js` | Modified | 250 | <= 600 |
| `crates/desktop-server/assets/library.js` | Modified | 589 | <= 600 |
| `crates/desktop-server/assets/library_sources.js` | Modified | 510 | <= 600 |
| `crates/desktop-server/assets/library_dialog.js` | **New** | 129 | <= 200 |
| `crates/desktop-server/src/assets_table.rs` | Modified | 55 | <= 600 |
| `crates/desktop-server/src/routes_lessons_ui.rs` | Modified | 425 | <= 600 |
| `crates/desktop-server/tests/lessons_ui.test.mjs` | Modified | 594 | <= 600 |
| `crates/desktop-server/tests/usage_tracker.test.mjs` | Modified (see Decisions) | 295 | <= 600 |
| `crates/desktop-server/tests/qa_slice1_shell.test.mjs` | **New** | 442 | <= 450 |
| `crates/desktop-server/tests/qa_slice1_browser.py` | **New** | 375 | <= 450 |
| `docs/reports-v025/qa-fix-1-shell.md` | **New** | — | report |

Zero changes to `Cargo.toml`, `Cargo.lock`, `crates/*/Cargo.toml`, `docs/cloud-briefs/`, `src/auth.rs`, `workbench_browser.py`, `tool_defs.txt`, or `tool_profiles.txt`.

## Decisions & Assumptions Taken Unattended

1. **Updated `crates/desktop-server/tests/usage_tracker.test.mjs:167` (justified by `COMMON.md`):** Fix #14 (`QA-13`) explicitly removes `(model.attempt)` from `.usage-intro`, while `usage_tracker.test.mjs:167` asserted `assert.match(fullText, /model\.attempt/)`. Per `COMMON.md` ("Where your brief and this file disagree, this file wins" and "Update a test only when the approved UI change makes its expectation obsolete, and say so in the report"), line 167 was updated to assert `/durable attempt records/i` and `assert.doesNotMatch(fullText, /model\.attempt/)`. `usage_tracker.test.mjs` is exclusive to `usage_tracker.js` and has zero overlap with Slices 2–5.
2. **Lazy dynamic `import('/assets/ocr_settings.js')` in `connect.js`:** Existing untouched tests (`hitl_ui.test.mjs:193`, `composer_connect_ui.test.mjs:44,389`) import `connect.js` via `data:` URLs with only `'/assets/api.js'` stubbed. Using a lazy dynamic import triggered only when `#ocr-settings-host` is present and Settings/Advanced opens avoids breaking those tests and avoids any boot-time fetch before `api.initAuth()`.
3. **Async `<dialog>` `close` focus-theft suppression (Carbon audit B1):** Real Chromium dispatches `<dialog>` `'close'` asynchronously after `.close()`, which otherwise stole focus back to `#open-lessons-btn` / `#rail-more-menu > summary` right after `selectById(sid, { focus: true })` focused `#active-session-title`. Both `lessons.js` and `library_dialog.js` support `{ restore: false }` when closing for session navigation.
4. **Build profile disk hygiene:** Full debuginfo across all workspace integration test binaries exceeded 79 GiB on the 98 GiB VM overlay; running `cargo clean` and `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` kept `target/` at 17 GiB with identical test behavior.
5. **Pre-existing `clippy::borrow_deref_ref` in `routes_lessons_ui.rs:284`:** Simplified `&*transport` to `transport` in our owned file so `routes_lessons_ui.rs` has zero clippy warnings.

## Verification Commands & Exact Results

- `id` -> `uid=1001(antigravity)` (non-root)
- `python3 scripts/check_file_length.py --base origin/main` -> **PASS** (`No touched source file is over 600 lines.`)
- `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` -> **PASS** (0 syntax errors)
- `node --test crates/desktop-server/tests/*.test.mjs` -> **PASS** (`414 passed, 0 failed` on merged head)
- `cargo test --locked -p desktop-server --test h1_mode_driver --test ocr_routes --test library_routes --test lessons_routes --test lessons_b_routes` -> **PASS** on merged head:
  - `h1_mode_driver`: 4 passed, 0 failed
  - `lessons_b_routes`: 3 passed, 0 failed
  - `lessons_routes`: 2 passed, 0 failed
  - `library_routes`: 4 passed, 0 failed
  - `ocr_routes`: 4 passed, 0 failed
- `qa_slice1_browser.py --binary target/debug/re-search` -> **PASS** on merged head (all 19 findings, Light/Dark & `1280×800`/`1440×900` DOM/a11y/height probes, plus Carbon audit B1–B4 checks)
- `pkg4_browser.check_pkg4` & `pkg5a_shell_browser.check_pkg5a_shell` -> **PASS** on merged head
- `workbench_browser.py --binary target/debug/re-search` -> **PASS** (`[17/17] PASS` after Carbon audit fixes)
- `cargo test --workspace --locked --no-fail-fast` (with `RE_SEARCH_PYTHON` unset, `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`) -> `1641 passed, 3 failed, 2 ignored`:
  - `crates/agent/tests/admission_and_attempts.rs::retry_failure_and_midflight_cancel_emit_model_attempts_excluded_from_resume`: timing-sensitive under parallel workspace load; re-ran `cargo test --locked -p agent --test admission_and_attempts` -> **PASS** (`3 passed, 0 failed`).
  - Remaining 2 failures are proven pre-existing on `origin/main` (see below).
- `cargo clippy -p desktop-server --all-targets --locked` -> **0 warnings in touched files** (`routes_lessons_ui.rs`, `assets_table.rs`); workspace-wide `cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` fails on pre-existing `rustc 1.100.0` lints (see below).

## Pre-existing Failures (Proven on Base Commit `b33401356e73d2b9937c964c9a3e1ca3f3c4339f`)

Verified in a clean detached worktree at `origin/main` (`b33401356e73d2b9937c964c9a3e1ca3f3c4339f`) with `RE_SEARCH_PYTHON` unset:

1. **`cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or`** fails on base with `rustc 1.100.0`:
   - `crates/ledger/src/readonly.rs:41:68`: `clippy::manual_range_contains` (`b < 0x20 || b >= 0x7F`).
   - Additional pre-existing warnings exist in untouched files (`crates/export`, `crates/agent`, `crates/desktop-server`, `crates/desktop-server/tests/solve_cli_continue_and_models.rs:24`). Not touched per scope rules.
2. **`crates/desktop-server/tests/cli_turn_explore_http.rs::explore_conversation_turn_runs_e2e_on_claude_cli_and_antigravity`**:
   - Fails identically on base on Linux (`session.abort` with `"could not start the CLI: the worker runs on Windows only"`).
3. **`crates/mcp-server/tests/solve_verifier_mcp.rs::core_binary_verifier_role_isolates_tools_sandbox_checks_and_persists_verdict`**:
   - Fails identically on base on Linux (`panicked at crates/mcp-server/tests/solve_verifier_mcp.rs:378:5: assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)`).

## Not Runnable on Linux

- Windows-only `cfg(windows)` code (`AppContainerSandbox`, `JobObjectSandbox`, `crates/desktop-app` WebView2 windowing) does not compile or run on Linux.

## Bugs Noticed Outside Scope (Not Fixed)

- `crates/ledger/src/readonly.rs:41`: `b < 0x20 || b >= 0x7F` triggers `clippy::manual_range_contains` on `rustc 1.100.0`.
- `crates/desktop-server/tests/solve_cli_continue_and_models.rs:24`: unused import `std::collections::BTreeMap`.
- `crates/desktop-server/tests/cli_turn_explore_http.rs:275` & `crates/mcp-server/tests/solve_verifier_mcp.rs:378`: fail on Linux without Windows worker sandbox.
- `crates/agent/tests/admission_and_attempts.rs:487`: timing-sensitive mid-flight cancellation assertion can flake under heavy parallel workspace test load (passes 3/3 standalone).
