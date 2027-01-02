# reSearch reference

## Providers

Open **Settings & Guide → Providers** and select a connected model in the composer.

| Option | Setup and usage |
| --- | --- |
| Anthropic, OpenAI, Gemini | Add an API key in Providers or set `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, or `GEMINI_API_KEY` (`GOOGLE_API_KEY` also works). Keys entered in the desktop app are saved in the local `providers.json`. API calls use the corresponding provider account. |
| Ollama | Start Ollama, then choose **Check again**. The default endpoint is `http://127.0.0.1:11434/v1`. Change it under **Advanced** or set `OLLAMA_API_KEY` when the server requires a key. |
| Sign in with ChatGPT | On Windows, sign in through the browser. The route uses your ChatGPT plan limits and stores tokens with Windows DPAPI. It uses a fixed Responses API endpoint. |
| Claude Code (`claude-cli`) | Install Claude Code and sign in with `claude.exe`. `core.exe` provides reSearch tools. To guard against alternate billing, the route checks for `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, Claude Code's Bedrock, Vertex and Foundry flags, and the CLI's reported `apiKeySource`. `RE_SEARCH_ALLOW_CLAUDE_ENV_AUTH=1` bypasses that guard. |
| OpenAI Codex CLI (`codex-cli`) | Install Codex CLI and sign in with `codex`. reSearch writes `codex-mcp.toml` to expose tools to the CLI. To guard against alternate billing, the route checks for `OPENAI_API_KEY` and `CODEX_API_KEY` (and auth source metadata). `RE_SEARCH_ALLOW_CODEX_ENV_AUTH=1` bypasses that guard. |
| Google Antigravity (`antigravity`) | Install and sign in with `agy.exe`. The route checks for `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL`, and `AGY_ADC_AUTH`. `RE_SEARCH_ALLOW_AGY_ENV_AUTH=1` bypasses that guard. |

The first turn locks the session to its route family. Start a new session to switch between in-core providers (API or ChatGPT), Claude Code, Codex CLI, and Antigravity. **Explain** and **Narrate Proof** use a connected in-core model, including when the main session uses a subscription CLI. The three subscription CLI routes replay a bounded transcript for follow-up turns. [Threat model](../THREAT-MODEL.md)

## Review modes and approvals

Choose the review mode under **Research options**.

| Mode | What the in-core route runs |
| --- | --- |
| Direct | A single orchestrator pass with tools. |
| Verified (default) | The orchestrator, calculation guard and independent model review, with up to three rounds. |
| Deep | Verified mode with strategist analysis after rejection to guide a revision. |
| Interactive | A proposed plan and a pause for your input before the main work, with verification enabled. |

Use **Conventions** in Research options to pin up to 2,000 characters of notation, units or assumptions for the active session. **Settings & Guide → Advanced** sets defaults for new sessions. In-core turns support live **Steer** notes. **Stop** applies to every route. **Explain** keeps its own thread and can pin a note to conventions or send it back to the orchestrator.

Under **Settings → Agents**, assign models to the orchestrator, workers, verifiers, strategist, narrator and Explain. Compute, literature, Lean and explorer workers favor smaller connected models by default. **Paper Reader** (`paper_reader`) defaults to an isolated instance of the primary model at `"low"` reasoning effort, with automatic/always-on/off and max-parallel controls. Custom agents use one of the `read_only`, `compute` or `full_research` tool profiles and can be selected under **Research options → Agent**.

The research tool policy requires an approval decision for code execution (`sympy_eval`, `lean_verify`, `external_cas_eval`), workspace writes (`fs_write`, `latex_patch`, `latex_compile`), and network reads (`arxiv_search`, `literature_search`). Workspace reads may run without a prompt. Desktop **Settings → Advanced → Auto-approve SymPy, workspace writes & literature lookups** is on by default and records eligible approvals in the ledger. Turn it off to inspect requests and approve once, decline or grant access for the session when offered. Session grants cover network reads, workspace writes and code execution with active containment. Revoke them in the session header. The standalone CLI prompts in the terminal for approval-required calls. [Threat model](../THREAT-MODEL.md)

### Extended tools, guided Solve, and MCP

- **Parallel approach swarm (`explore_approaches`)**: runs 2–4 distinct approach branches in parallel against a capped shared `SwarmBoard` (lemmas, counterexamples, obstructions) with per-branch `verify_identity` (isolated SymPy check) and `lean_goal_check` (20s `lean_verify`) tools, optional `target_lean_statement` lock, `stop_on_verified` sibling cancellation, best-first multi-round refinement (`rounds: 1..=3`), optional `synthesize` coordinator summary, mechanical scoring (`mechanical_score`, `recommended_branch`), and a `solve.swarm` ledger event whose branch `raw_blob` references are checked by `re-search verify`.
- **Lean axiom audit (`lean_verify`)**: type-checks Lean 4 code or workspace files, enforces optional immutable `target_statement` signatures (blocking weakening or shadowing), parses structured `goal_states` (`{case, hypotheses, target}`) and `diagnostics`, and runs `#print axioms` to flag `sorry` or non-standard axioms (unless `allow_custom_axioms` is set).
- **External CAS engines (`external_cas_eval`)**: detects installed `SageMath` (`sage`), `PARI/GP` (`gp`), `Cadabra2` (`cadabra2`), `FORM` (`form`), `Julia` (`julia`), and `Maxima` (`maxima`) on `PATH` and runs approval-gated scripts with scrubbed API-key env vars, secret-pattern redaction, bounded stdout/stderr, and timeouts.
- **Outbound stdio & Streamable HTTP MCP (`mcp_servers.json`)**: configured under **Settings → Advanced** (`GET /api/settings/engines`, `GET /api/settings/mcp`, `POST /api/settings/mcp`) with comma-safe argument parsing. Servers run over stdio (explicit `env_allowlist` filtering) or Streamable HTTP (`https://` or loopback `http://`, `Mcp-Session-Id`, SSE parsing) and expose secret-redacted tools under the `mcp_ext__*` prefix across Research, Solve, and CLI routes.
- **Guided Solve (`Work together`) & symbolic checks**: guided turns support full `solve/1` tool fusion, server-side `CORE_GUIDED_ACTION` gating in `core`, and CLI parity across `claude-cli`, `codex-cli`, and `antigravity` (`approaches`/`recap` block tools; `review` allows read-only/verification tools plus `mcp_ext__*`). The Solve notebook **Check algebra** tool pairs local polynomial expansion with a cached, sandboxed SymPy worker for general symbolic identity checks.

## Desktop launch and configuration

On Windows, launch **reSearch** from the Start menu or run `re-search-app.exe`. The native window uses WebView2; the Windows installer remains unsigned (code signing still requires a Windows certificate). `re-search desktop` uses a sibling native executable when available on Windows, and falls back to `re-search ui` for browser-only flags or when that executable is absent. [Windows installation and packaging](../packaging/windows/README.md)

The native app resolves command-line flags first, followed by environment variables, `re-search-app.json` beside the executable, and defaults. Relative paths in that file resolve beside the executable.

| Flag | Environment variable | JSON key |
| --- | --- | --- |
| `--data-dir DIR` | `RE_SEARCH_DATA` | `data_dir` |
| `--workspace DIR` | — | `workspace` |
| `--python EXE` | `RE_SEARCH_PYTHON` | `python` |
| `--worker-script PY` | `RE_SEARCH_WORKER_SCRIPT` | `worker_script` |
| `--core-exe EXE` | `RE_SEARCH_CORE_EXE` | `core_exe` |
| `--claude EXE` | `RE_SEARCH_CLAUDE` | `claude` |
| `--codex EXE` | `RE_SEARCH_CODEX` | `codex` |
| `--agy EXE` | `RE_SEARCH_AGY` | `agy` |
| `--port PORT` | — | — |

The native app also recognizes legacy `RESEARCH_CORE_*` forms for `DATA`, `PYTHON`, `WORKER_SCRIPT`, and `CLAUDE`. The Windows data directory defaults to `%LOCALAPPDATA%\re-search`. The workspace and data directory must be disjoint. The installed app discovers `runtime/python.exe`, `python/worker.py` and `core.exe` relative to the executable; `re-search ui` and `re-search desktop` also auto-discover a working `python3`/`python` with SymPy when `--python` is unset. Python compute and check workers run inside OS sandboxes: Windows `AppContainer`, Linux `bubblewrap` (`bwrap`), and macOS `sandbox-exec`. Port `0` selects a free port.

For headless browser automation, start the workbench without opening a browser and read the printed URL.

```sh
re-search ui --data-dir ./data --port 0 --no-open true --print-url-json true
```

The server binds to `127.0.0.1`. Protected API requests use `X-ReSearch-Token`. Same-origin event streams and downloads use scoped cookie authentication. Test endpoint overrides include `--api-base`, `--arxiv-base`, `--inspire-base`, `--crossref-base`, `--s2-base` and `--openalex-base`. The API provider override disables live model catalog fetches and leaves the ChatGPT endpoint fixed.

## CLI

`re-search run` defaults to the Claude Code route and supports `--route claude-cli|codex-cli|antigravity|api` (`codex` and `agy` aliases accepted). To use Anthropic, OpenAI, Gemini or Ollama, specify `--route api --provider PROVIDER` and configure credentials through the environment as needed. Use `--model MODEL` to select a model explicitly. On the API route and `resume`, pass an existing `--workspace DIR` or `--enable-research-tools true` for the research tool set. The minimal policy provides `sympy_eval` and `ledger_note`.

```sh
re-search run --route api --provider anthropic --workspace ./paper --data-dir ./data \
  --verification-mode true --calculation-mode true --prompt 'Derive and verify Lemma 1.'
re-search sessions --data-dir ./data
```

Set `source_session` to an ID from `sessions`, replace `6` with the ledger sequence at which to fork, and set `fork_session` to the ID returned by `fork` before running `diff`. `sessions` prints a header row, then one row per session with its event count, last update (UTC), mode and title. `show` prints a readable table with one row per ledger event: the sequence number, the seconds since the first event, the event kind and the payload as JSON, cut to 220 characters with ` ...`. The table is for reading, not parsing; `export --format zip` includes the full ledger as `ledger.json`. `show` also warns on stderr when the session fails verification.

```sh
re-search show "$source_session" --data-dir ./data
re-search resume "$source_session" --workspace ./paper --data-dir ./data \
  --prompt 'Continue with Lemma 2.'
re-search fork "$source_session" --at-seq 6 --assumption 'Assume k > 0' --data-dir ./data
re-search diff "$source_session" "$fork_session" --data-dir ./data
re-search export "$source_session" --format zip --out ./proof.zip --data-dir ./data
re-search writeup "$source_session" --format md --out ./proof.md --data-dir ./data
re-search verify "$source_session" --data-dir ./data
```

`export` supports `tex`, `html`, `zip` and `notebook` (a Jupyter `.ipynb`). `writeup` writes a Solve, Explore or Investigation session as a paper draft in `tex`, `md` or `bib` format; `--no-inline-marks` leaves out the inline evidence badges. `verify` without a session ID checks every session in the data directory and reports its progress and running time on stderr. `re-search help`, `--help` or `-h` prints the usage and `--version` prints the version. Exit codes are `0` for success, `1` when the ledger fails verification in any command (`verify`, `diff`, `fork`, `export`, `writeup` or `resume`), `2` for usage errors (including an unknown flag, a missing ledger database and an unknown session ID passed to `show`, `verify`, `diff`, `fork`, `export` or `writeup`), configuration or other startup errors, `3` for an aborted turn, `4` for a legacy unchained ledger, and `5` for model refusal on the in-core route.

## Exports and verification

Use **Folders…** in the session list to group sessions. Folder filters work with search and archived sessions. Moving a session between folders preserves its project and history.

Use **Projects → Back up project** for a restorable archive. The archive includes the project's sessions, folder assignments, evidence, saved papers, manuscript recovery copies, experiments, and private validation values. Restore it into a different installation or data directory with **Restore backup**. Existing projects and sessions retain their identities. External workspace folders must be backed up separately and reattached. The archive limit is 60 MiB compressed and 256 MiB expanded.

Cross-session project memory consolidation deduplicates active notebook entries and accepted verdicts across a project's sessions. It refreshes automatically on turn completion and session attach, is injected read-only as `consolidated_memory` into `<project_context>`, and is shown in the **Cross-session memory** panel under **Projects → Overview**. `GET /api/projects/{id}/memory` is strictly read-only; `POST /api/projects/{id}/consolidate-memory` writes the refreshed memory snapshot.

The workbench avoids duplicate headings, places **Guide** in the left-rail footer and **Pause on Explore** inside **Research options**, collapses Solve stage limits under **Limits & review** (`solve-limits-disclosure`), keeps folder management inline in the sidebar search bar, and persists unsent text drafts in `localStorage` under `re-search.drafts.*` (16 KiB limit per entry, cleared on discard or send, degrading safely when storage is unavailable).

Verified, Deep, and Interactive turns on in-core providers review the delivered answer and its Proof DAG together. The ledger records one full-solution verdict per review round. To request a separate verdict, use **Review this claim** on a passage in the answer or review a selected step in the proof graph. This action calls the configured in-core verifier. Tracing an answer, viewing historical evidence, and inspecting downstream dependencies run locally. Linked Lean and computation results apply to the claims and inputs they checked.

Use **Canvas → LaTeX** to export a report as `.tex`, `.html` or **Reproducible ZIP**. **Explain** exports its own thread as Markdown or HTML. A session ZIP includes `report.tex`, `report.html`, `references.bib` (when the session cites sources), `ledger.json`, available sources and recorded computation artifacts, with provenance in `replay_manifest.json` and instructions in `REPRODUCE.md`.

Run `python3 run_all_checks.py --verify-only` in the extracted bundle to check archived file hashes. With no flag, the script replays recorded successful computations with your Python privileges. Review the code before executing it and use the dependency versions recorded in the bundle. `re-search verify` checks the stored ledger, artifacts, and `solve.swarm` branch `raw_blob` references. The proof view shows model review and linked Lean results as separate evidence.

## Reading papers with Investigation

Choose **New investigation**, add a searchable PDF, text or LaTeX file, and optionally enter a reading question. Entering a question runs a direct question-first pass that produces an **Answer** card with checked `[Lstart–end]` citations you can open in the source reader (without building a map or conventions upfront), and lets you ask follow-up questions in the composer. Leaving the question blank—or requesting the map on demand—runs a mapping pass that gives a short **What, Why and How** summary with passages you can open, followed by the paper’s main results. A physical page range lets you select the article within a PDF containing several works. The original PDF opens locally, including scanned pages. Generating answers, overviews and branches requires readable source text and a connected model.

Open the result you care about to see its evidence. Keep the suggested reading question or enter your own, then choose **Develop this result**. The model traces the assumptions, derivations, methods or observations supporting that result for your question. Other results stay available for later. Reopen a saved branch immediately, develop a prerequisite in turn, or explore another question about the same result.

Conventions are extracted on demand: open **Conventions** beside the summary and start a review to catalog symbols, units, normalizations, signs, coordinate choices, or statistical reporting rules. Each entry gives the meaning, where it applies and the authors’ words. A convention inferred from usage includes the model’s rationale. Local changes can have separate entries for the same symbol. The catalog records the coverage of the review. If reading stops partway through or covers only a section, **Continue conventions review** or expanding to the whole paper adds to the saved entries and keeps the branches you have explored.

An arrow points from a prerequisite, cited result or piece of evidence to the claim it supports. The map distinguishes explicit dependencies from inferred ones and records a reason and a passage for each edge. Open a claim to inspect the saved text, its file hash, and the original PDF page when available. The coverage indicator reports how much of the paper the model says it mapped. A checked source anchor verifies the excerpt against saved bytes.

Corrections retain the original interpretation and are attached to a specific map revision. Checks, rechecks and further implications run on request and retain their own results. Starting linked Research carries the selected claim, its assumptions, related source passages and reader corrections into a fresh conversation. The return link opens the original Investigation. Sessions and their evidence are included in project backups.

## Development checks

In `crates/`, `desktop-app` hosts WebView2 and `desktop-server` runs the loopback HTTP and event stream. `agent` owns in-core turns, providers and review roles. `cli-route` supervises external provider CLIs. `policy` and `tools` enforce capabilities and approvals, `worker` and `research-tools` supply tool implementations, and `ledger` and `export` record and package the results.

```sh
cargo test --locked --workspace --no-fail-fast
node --test crates/desktop-server/tests/*.test.mjs
python -m unittest discover -s python
```

The Python checks use SymPy, NumPy and mpmath. On CI, the Ubuntu 24.04 `linux-checks` job installs `bubblewrap` and Python 3.12 math dependencies, runs the Python unit tests, runs `cargo clippy --locked --workspace --exclude desktop-app --all-targets -- -D warnings`, and executes `cargo test --locked -p worker --no-fail-fast`. For desktop, tablet and phone browser regression tests, install Python Playwright and Chromium, build the CLI with `cargo build --locked -p cli`, then run `python crates/desktop-server/tests/workbench_browser.py`. Pass `--chromium PATH` to use system Chromium or `--binary PATH` for a different CLI build. Run the Windows AppContainer probes with `cargo test --locked -p worker --test appcontainer_sandbox` and `RE_SEARCH_PYTHON` pointing to a Python installation with the numerical libraries. Windows also exercises DPAPI and vendor CLI process containment through mocked integrations.

reSearch draws on ideas from [OpenTorus](https://github.com/maximilianbehr/OpenTorus), [Open Math Harness](https://github.com/openmathmodel/open-math-harness) and [Solver Agent](https://github.com/starrfree/solver-agent).
