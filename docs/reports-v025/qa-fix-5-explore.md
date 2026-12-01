STATUS: VERIFIED_READY

# Report: `qa-fix-5-explore` — Explore P0 Offline Stage, Conversation UI, Idle Start & Citation Unification

- **Brief:** `qa-fix-5-explore`
- **Work branch:** `work/qa-fix-5-explore` → pushed to `origin/gemini/modes/qa-fix-5-explore`
- **Initial base commit (`origin/main` at branch creation):** `b33401356e73d2b9937c964c9a3e1ca3f3c4339f`
- **Merged `origin/main` (`--no-ff`, zero conflicts):** `fe86533` (merge commit `ba56600`)
- **Early checkpoint commit pushed:** `36e1271`

---

## 1. Fixes Delivered

1. **`QA-05` [P0 — Offline Search Stage Honesty]** (`idea_search.rs`, `idea_view.rs`, `idea_search.js`, `idea.css`):
   - When `offline == true` (zero external queries attempted), `idea_search.rs` no longer emits `ExploreStageState::Finished` for `IdeaStage::Search`; it leaves the stage non-finished (`Skipped` / `offline` in projection).
   - `idea_view.rs` surfaces `Search` as `"offline"` with display label `"Offline — library only"` (and `status_label` `"Offline"`), and `idea_search.js` / `idea.css` render a distinct muted non-check badge rather than green `✓ Done` above `"Offline: showing library matches only; nothing was searched"`.
2. **`QA-45` [P1 — Unified Explore Citations & Legacy Replay]** (`cli_turn_explore.rs`, `idea_chat_cites.rs`, `idea_chat_ui.js`):
   - Deduplicated citation extraction and checking onto `idea_chat_cites.rs`, shrinking `cli_turn_explore.rs` from 598 lines down to 395 lines (`< 500`).
   - Preserved `check_explore_cli_citations(...)` return struct compatibility (`.read`, `.status`, `.paper_key`) for existing `cli_turn_explore.rs` integration tests.
   - `record_explore_cli_citations` now emits `EVENT_IDEA_CHAT_CITATIONS` using the canonical `idea_chat.rs` schema (`{ turn_seq, caller, matched_count, unread_count, citations: [{ raw, paper_ref, matched, ... }] }`).
   - `idea_chat_ui.js` cleanly normalizes both canonical `{ citations: [...] }` and legacy `{ since_seq, cites: [{ raw_ref, read }] }` ledger events with pure DOM (`createElement` + `textContent`, zero `innerHTML`, zero `verified`/`novel`/`proved` claims).
3. **`QA-46` [P1 — Self-Contained Explore | Conversation Toggle]** (`idea.js`, `idea_actions.js`, `idea.css`, `idea_chat_ui.js`, `idea_view.rs`, `mode_driver_explore.rs`):
   - Added an **Explore | Conversation** segmented view toggle inside `#explore-session-stage` without modifying `solve.css` or `stream.js` (keeping `#stream-status-pill` hidden in Explore mode per `pkg5c_solve_explore.test.mjs:467`).
   - Registered `idea_actions.js` solely in `mode_driver_explore.rs`.
   - `idea_view.rs` projects conversation messages (`conversation_messages`) and `chat_citations` into the Explore view payload.
   - Conversation view renders message history, live `idea.chat_citations` + `text_delta` SSE updates (in-place streaming bubble update via `activeChatUi.updateStreaming` without full shell teardown), inline composer posting to `POST /api/sessions/${id}/messages` with Explore's `modelPayload()`, and clickable citations via `linkExploreChatCitations` + `mountExploreChatCitations` wired to `openExploreSource` / `openExplorePageImage`.
   - Scoped `openExploreSseBridge` strictly to `activeView === 'conversation'` so Explore view never opens a duplicate `EventSource` alongside `app_sse.js`.
   - All buttons/inputs in Conversation view have accessible names, height `>= 28px`, and Light/Dark theme token styling.
4. **`QA-47` [P1 — Idle Start Action]** (`idea.js`, `idea_actions.js`, `idea_view.rs`):
   - When `rbModel.state === 'idle'` and `view?.next_stage` is present (e.g., `'sharpen'`), renders a primary `"Start Sharpen"` (or stage-specific `"Start <Stage>"`) action button that calls `invokeOp('continue', modelPayload())` and is disabled with an explanatory tooltip when no model is connected.
5. **`QA-51` [P2 — Explore Export, Write-up, Cited-since, Round-2, Search More]** (`idea.js`, `idea_actions.js`, `idea_search.js`, `mode_driver_explore.rs`):
   - Mounted `mountWriteupButton` (preserving `.idea-checkbox` styling on the inline checkbox) alongside JSON and BibTeX Blob download buttons (`GET /api/sessions/${id}/idea/export?format=json|bib`).
   - Wired `onCitedSince` (`POST /api/sessions/${id}/idea/cited-since`), `onRunRound2` (`POST /api/sessions/${id}/idea/round2`), and `onSearchMoreNode` (`POST /api/sessions/${id}/idea/more`) into `renderCandidateList`, `renderWhereILooked`, and `renderIdeaMapSection`.
6. **`QA-59` [P2 — Attach PDF/TeX Upload]** (`idea.js`, `idea_actions.js`):
   - Wired `onAttachPdf` into reading queue and candidate cards, opening a hidden `<input type="file" accept=".pdf,.tex">` and posting `{ attach_pdf: { paper_key, file_name, bytes_base64 } }` to `POST /api/sessions/${id}/idea/read`.
7. **`QA-56` [P2 — Plain-English Perspective Labels]** (`crates/research-tools/src/prior_work_wording.rs`):
   - Mapped all 7 `PerspectiveKind` variants in `format_perspective_brief` to plain-English labels (`exact`, `other names`, `generalisation`, `special case`, `method`, `obstruction`, `adjacent field`) instead of raw `p.kind.as_str()`.
8. **`QA-58` UI side + `3-17.5` [Loading Flash & Verbatim Idea Math]** (`idea.js`, `idea.css`):
   - While initial load is in flight (`!stmt?.text && state?.busy`), renders `'Loading idea statement…'` in a separate `.idea-loading-note` (`role="status"`) instead of flashing `'No idea statement recorded.'` or writing placeholder text into `.idea-verbatim-text`.
   - Strips balanced outer LaTeX environments (`\begin{...}[...]\label{...}...\end{...}` only when the opening environment matches the final closing environment without premature closure) and renders inline/display math via pure-DOM KaTeX (`renderInlineMath` / `createElement` + `textContent`, zero `.innerHTML =`, safe fallback when KaTeX is absent).

---

## 2. Changed & New Files (Exact Line Counts)

Every touched file is strictly inside the brief's allowlist and satisfies `python3 scripts/check_file_length.py --base origin/main` (`<= 600` lines, plus tighter brief caps).

| File | Status | Lines | Brief Cap |
| --- | --- | ---: | ---: |
| `crates/desktop-server/assets/idea.css` | Modified | 518 | `<= 600` |
| `crates/desktop-server/assets/idea.js` | Modified | 544 | `<= 550` |
| `crates/desktop-server/assets/idea_actions.js` | New | 445 | `<= 450` |
| `crates/desktop-server/assets/idea_chat_ui.js` | Modified | 491 | `<= 600` |
| `crates/desktop-server/assets/idea_search.js` | Modified | 582 | `<= 600` |
| `crates/desktop-server/src/mode_driver_explore.rs` | Modified | 292 | `<= 600` |
| `crates/desktop-server/src/cli_turn_explore.rs` | Modified | 395 | `< 500` |
| `crates/desktop-server/src/idea_chat_cites.rs` | Modified | 503 | `<= 600` |
| `crates/desktop-server/src/idea_view.rs` | Modified | 498 | `<= 600` |
| `crates/desktop-server/src/idea_search.rs` | Modified | 574 | `<= 600` |
| `crates/research-tools/src/prior_work_wording.rs` | Modified | 561 | `<= 600` |
| `crates/desktop-server/tests/qa_slice5_explore.test.mjs` | New | 431 | `<= 450` |
| `crates/desktop-server/tests/qa_slice5_routes.rs` | New | 272 | `<= 300` |
| `crates/desktop-server/tests/qa_slice5_browser.py` | New | 358 | `<= 450` |
| `docs/reports-v025/qa-fix-5-explore.md` | New (report) | — | — |

No changes were made to `Cargo.toml`, `Cargo.lock`, `crates/*/Cargo.toml`, golden files, `solve.css`, `stream.js`, `workbench_browser.py`, or any file outside the allowlist. `docs/cloud-briefs/` was never committed.

---

## 3. Decisions & Assumptions Made Unattended

- **Conversation SSE Isolation:** Opened `openExploreSseBridge` only when `activeView === 'conversation'` and closed it when switching back to `explore`, preventing a second concurrent `EventSource` in Explore view that would interfere with `app_sse.js`'s monotonic SSE cursor tracking (verified by `workbench_browser.py` `[12/17] h5 stream reconnect`).
- **Loading Note Element Separation (`3-17.5`):** Rendered `'Loading idea statement…'` in `.idea-loading-note` (`role="status"`) rather than `.idea-verbatim-text` so existing handoff checks (`h5_audit_regressions_browser.py:363-369`) wait for the real statement text instead of mistaking the loading message for the statement body.
- **Write-up Checkbox Consistency:** Applied `.idea-checkbox` to `writeupCtrl.inlineCheckbox` inside `mountExploreExportBar` to satisfy `pkg5c_solve_explore.test.mjs:408` and keep custom checkbox visuals uniform.
- **Balanced Outer LaTeX Stripping (`QA-58`):** Only strip an outer `\begin{env}...\end{env}` wrapper when the environment nesting depth returns to zero at the very end of the string, avoiding corruption of multi-block text such as `\begin{remark}A.\end{remark} ... \begin{remark}B.\end{remark}`.
- **Multi-turn Citation Merge & Session Switching:** `collectAllCitations` deduplicates across turns preferring `matched: true` entries over earlier unmatched ones; switching Explore sessions resets `chatBusy`, `draftText`, `activeView`, and `selectedMapNodeLabel`; `warning`/`system` messages display a `Notice` badge; and map focus chips show human-readable `Focused topic: <label>` instead of raw node IDs.
- **Preserving Existing `prior_work_wording_tests.rs:241`:** Kept `GateFailure::MissingOtherNamesPerspective` at `prior_work_wording.rs:265` returning `"alternative-name (other_names) perspective had no answered query"` so the existing unit test stays untouched and green, while mapping all 7 perspectives to plain English in `format_perspective_brief` (`prior_work_wording.rs:526-545`) as specified by `QA-56`.

---

## 4. Subagents & Independent Carbon Audit

- **Two Gemini 4 Neon workers** executed disjoint Rust edits (`prior_work_wording.rs`, `idea_chat_cites.rs`, `cli_turn_explore.rs`; and `idea_search.rs`, `idea_view.rs`).
- **One Gemini 4 Carbon (`pro`, read-only `research`) auditor** independently reviewed `origin/main..HEAD` against `COMMON.md`, `PKG5-APPROVED.md`, `qa-fix-5-explore.md`, and `RULES.md`:
  - Confirmed zero allowlist violations, zero `innerHTML` uses, zero Rule S8 wording violations, and all file lengths within limits.
  - Identified 5 non-blocking UX/correctness improvements (in-place streaming bubble updates, session-switch state reset, matched-preferring citation merge + `Notice` badge + human-readable topic label, balanced LaTeX environment check), all implemented in commit `27e1373` and covered by unit tests.
  - Identified 1 allowlist-outside architectural gap in `idea.rs` and `idea_projection_queries.rs` documented in Section 7 below.

---

## 5. Verification Commands & Exact Results

All verification commands ran as non-root (`uid=1001`), with `unset RE_SEARCH_PYTHON`, and `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (to avoid exhausting VM disk space with multi-GB debuginfo artifacts).

| Check | Exact Command | Result |
| --- | --- | --- |
| File lengths | `python3 scripts/check_file_length.py --base origin/main` | **PASS** (`No touched source file is over 600 lines.`) |
| JS syntax | `for f in crates/desktop-server/assets/*.js; do node --check "$f"; done` | **PASS** (0 errors across all JS assets) |
| Node unit suite (post-merge) | `node --test crates/desktop-server/tests/*.test.mjs` | **PASS — 414/414 passed, 0 failed** (409 existing + 5 new in `qa_slice5_explore.test.mjs`) |
| Clippy (touched crates) | `cargo clippy --locked -p research-tools --all-targets -- -D warnings -A clippy::manual_unwrap_or` | **PASS** (0 warnings) |
| Clippy (desktop-server touched files) | `cargo clippy --locked -p desktop-server --all-targets -- -A clippy::manual_unwrap_or` | **PASS** on all touched files (0 warnings in touched files; 8 pre-existing lints in untouched files — see Section 6) |
| Workspace Rust tests | `cargo test --workspace --locked --no-fail-fast` | **1,645 passed, 2 failed (both pre-existing on `origin/main`), 2 ignored** (see Section 6) |
| Targeted Explore Rust tests (post-merge) | `cargo test --locked -p research-tools --lib prior_work_wording` | **PASS — 8/8 passed** |
| Targeted Explore Rust tests (post-merge) | `cargo test --locked -p desktop-server --test cli_turn_explore --test h1_mode_driver --test idea_chat --test qa_slice5_routes --test idea_chat_http --test idea_citation_net --test idea_export_route --test idea_flow --test idea_search_triage --test handoff_routes --test writeup_explore_routes` | **PASS — 38/38 passed** (`cli_turn_explore` 4, `h1_mode_driver` 4, `idea_chat` 5, `qa_slice5_routes` 3, `idea_chat_http` 1, `idea_citation_net` 4, `idea_export_route` 2, `idea_flow` 5, `idea_search_triage` 4, `handoff_routes` 5, `writeup_explore_routes` 1) |
| Binary build (post-merge) | `cargo build --locked -p cli` | **PASS** (`target/debug/re-search`) |
| Playwright — Slice 5 (post-merge) | `/tmp/pw-venv/bin/python crates/desktop-server/tests/qa_slice5_browser.py --binary target/debug/re-search` | **PASS** (offline Search non-Done, idle Start Sharpen, Conversation toggle + message + citation chips, Export/Write-up/Cited-since/Round-2/Attach-PDF, 0 probe `(a)-(e)` violations, Light & Dark themes) |
| Playwright — Pkg 5c (post-merge) | `/tmp/pw-venv/bin/python crates/desktop-server/tests/pkg5c_solve_explore_browser.py --binary target/debug/re-search` | **PASS** |
| Playwright — Full Workbench (post-merge) | `/tmp/pw-venv/bin/python crates/desktop-server/tests/workbench_browser.py --binary target/debug/re-search` | **PASS — 17/17 journeys passed** (`[1/17]` through `[17/17]`, including `[12/17] h5 stream reconnect` and `[14/17] h5 audit regressions`) |

*(Note: The brief mentions `--test idea_net_routes --test idea_export --test idea_search_routes`; the actual test target names in this repository are `idea_citation_net`, `idea_export_route`, and `idea_search_triage`, all of which were run and passed above.)*

---

## 6. Pre-Existing Failures (Proven on Base Commit `b334013`)

Per `COMMON.md`, these failures were reproduced on a detached worktree at base commit `b33401356e73d2b9937c964c9a3e1ca3f3c4339f` and left unedited:

1. **`desktop-server --test cli_turn_explore_http` (1 failure on Linux):**
   - Error: `could not start the CLI: the worker runs on Windows only`.
   - Reproduced identically on base commit `b334013` (Linux lacks the Windows-only CLI worker).
2. **`mcp-server --test solve_verifier_mcp` (1 failure on Linux):**
   - Error: `assertion failed: matches!(tier.own, Tier::ModelAgreed | Tier::Verified)` at `crates/mcp-server/tests/solve_verifier_mcp.rs:378`.
   - Reproduced identically on base commit `b334013` (also verified `mcp-server` was not touched by our branch).
3. **`cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::manual_unwrap_or` on Rust 1.100.0:**
   - Fails on base commit `b334013` with Rust 1.100.0 lints in untouched crates/files:
     - `crates/ledger/src/readonly.rs:41` (`clippy::manual_range_contains`)
     - `crates/agent/src/admission.rs:94`
     - `crates/export/src/paper_map.rs:467`
     - 8 pre-existing lints in untouched files inside `crates/desktop-server`.
   - Every file touched by `qa-fix-5-explore` produces **0** Clippy warnings.

### What Could Not Be Run on Linux

- Windows-only `cfg(windows)` code paths, AppContainer isolation tests, and the Windows CLI worker spawn (`cli_turn_explore_http`) cannot execute on this Linux cloud runner.
- No real external network searches or vendor CLI sessions were run (per `COMMON.md` no-network test rule).

---

## 7. Bugs Noticed But Not Fixed (Out of Scope / Strict Allowlist)

1. **Offline Explore Sharpen → Triage stage progression blocked in allowlist-excluded files (`crates/desktop-server/src/idea.rs:440-444, 494-497` and `crates/desktop-server/src/idea_projection_queries.rs:125-129`):**
   - **What fails:** In `idea::next_stage` (`idea.rs:440-444`), `idea::validate_recorder_stage(RecordIdeaTriage)` (`idea.rs:494-497`), and `IdeaProjection::next_stage` (`idea_projection_queries.rs:125-129`), `search_ready` / `search_ok` still requires `r.stored_state == Some(ExploreStageState::Finished)` even when `is_offline_session(events)` / `self.offline` is `true`.
   - **Interaction with `QA-05`:** Because `QA-05` requires `idea_search.rs` NOT to emit `ExploreStageState::Finished` for `IdeaStage::Search` when `offline == true`, on a newly created offline Explore session *after* `Sharpen` finishes, `next_stage` returns `Some(IdeaStage::Search)` instead of `Some(IdeaStage::Triage)` and `validate_recorder_stage(RecordIdeaTriage)` rejects triage recording until those three checks treat `offline == true` (with a completed offline search/candidates event or `Skipped` state) as satisfying `search_ready`/`search_ok` without `Finished`.
   - **Why not fixed here:** Both `crates/desktop-server/src/idea.rs` and `crates/desktop-server/src/idea_projection_queries.rs` are strictly outside the `qa-fix-5-explore` file allowlist and must be updated in a follow-up integration/coordinator patch.
2. **Legacy `other_names` token in `GateFailure::MissingOtherNamesPerspective` (`crates/research-tools/src/prior_work_wording.rs:265`):**
   - Still reads `"alternative-name (other_names) perspective had no answered query"` because `crates/research-tools/tests/prior_work_wording_tests.rs:241` (outside our allowlist) asserts that exact substring. `format_perspective_brief` (`prior_work_wording.rs:526-545`) uses plain-English `"other names"` as required by `QA-56`.
3. **Conversation live SSE streaming in Playwright (`crates/desktop-server/tests/qa_slice5_browser.py`):**
   - Because no live vendor CLI runs on Linux CI, `qa_slice5_browser.py` mocks `POST /api/sessions/*/messages` synchronously and verifies the full rendered Conversation transcript, citation chips, and `idea.chat_citations` wiring; incremental `text_delta` SSE streaming updates (`updateStreaming`) are verified in Node unit tests (`crates/desktop-server/tests/qa_slice5_explore.test.mjs`) rather than against a live streaming CLI worker.
