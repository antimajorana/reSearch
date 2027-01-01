"""Verify mounted Solve setup (`solve_setup.js`), Explore shell (`idea.js`), and library send-back (`library_send_back.js`) in real headless Chromium."""

from pathlib import Path
import tempfile

from playwright.sync_api import expect
from recovery_example_browser import open_install
from solve_discussion_browser import check_solve_discussion
from solve_guidance_browser import check_solve_guidance
from problem_solving_modes_browser import check_problem_solving_modes


def check_draft_navigation(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-drafts-") as directory:
        root = Path(directory)
        (root / "paper").mkdir()

        def no_models(page):
            page.route("**/api/models*", lambda route: route.fulfill(json={"providers": []}))

        with open_install(browser, binary, root, before_navigate=no_models) as page:
            errors, posts = [], []
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.on("request", lambda r: posts.append(r.url) if r.method == "POST" else None)
            composer = page.locator("#composer-input")
            page.get_by_role("button", name="Find a paper").click()
            page.get_by_role("button", name="Check a derivation").click()
            assert "Klein" in composer.input_value()
            composer.fill("My own research question")
            page.get_by_role("button", name="Find a paper").click()
            expect(composer).to_have_value("My own research question")

            page.locator(".hero-tasks").get_by_role("button", name="Solve a problem").click()
            statement = page.locator("#solve-statement-input")
            with page.expect_response(lambda r: r.url.endswith("/solve/prefill") and bool(r.request.post_data_json["statement"])):
                statement.fill("Derive the spectrum of the harmonic oscillator")
            expect(page.locator(".solve-run-btn")).to_have_text("Save setup")
            expect(page.get_by_test_id("solve-limits-disclosure")).not_to_have_attribute("open", "")
            page.get_by_test_id("solve-limits-summary").click()
            total = page.get_by_test_id("solve-full-cap")
            pilot = page.get_by_test_id("solve-pilot-cap")
            expect(pilot).to_have_value("4")
            pilot.fill("5")
            pilot.press("Tab")
            page.get_by_test_id("solve-debug-depth").fill("3")
            page.get_by_test_id("solve-review-count").select_option("2")
            total.fill("")
            total.press_sequentially("36")
            total.press("Tab")
            expect(total).to_have_value("36")
            expect(pilot).to_have_value("5")
            page.locator("#new-explore-btn").click()
            idea = page.locator("#idea-setup-text")
            idea.fill("The entanglement area law for spin chains")
            page.locator("#idea-setup-seeds").fill("2405.01234")
            page.locator("#idea-setup-offline").check()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(statement).to_have_value("Derive the spectrum of the harmonic oscillator")
            expect(total).to_have_value("36")
            expect(pilot).to_have_value("5")
            with page.expect_response("**/solve/setup") as saved:
                page.locator(".solve-run-btn").click()
            budgets = saved.value.request.post_data_json["budgets"]
            for name, value in {"max_model_calls": 36, "pilot_max_model_calls": 5, "max_model_calls_per_leg": 16,
                                "max_debug_depth": 3, "review_count": 2}.items():
                assert budgets[name] == value, budgets
            assert saved.value.json()["view"]["setup"]["budgets"] == budgets
            expect(page.get_by_test_id("solve-collapsed-bar")).to_be_visible()
            assert not any(url.endswith("/solve/continue") for url in posts), posts
            page.locator("#new-explore-btn").click()
            expect(idea).to_have_value("The entanglement area law for spin chains")
            expect(page.locator("#idea-setup-seeds")).to_have_value("2405.01234")
            expect(page.locator("#idea-setup-offline")).to_be_checked()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            page.locator('[data-action="edit-setup"]').click()
            expect(total).to_have_value("36")
            expect(pilot).to_have_value("5")
            expect(page.get_by_test_id("solve-debug-depth")).to_have_value("3")
            expect(page.get_by_test_id("solve-review-count")).to_have_value("2")
            page.locator("#new-explore-btn").click()

            idea.fill("2405.01234")
            expect(idea).to_be_focused()
            page.get_by_role("button", name="Investigate this paper").click()
            identifier = page.locator("#investigation-v4-entry-input")
            expect(identifier).to_have_value("2405.01234")
            expect(identifier).to_be_focused()
            expect(page.locator('#investigation-panel input[type="file"]:visible')).to_have_count(1)
            question = page.locator("#investigation-question")
            question.fill("Which assumptions are essential?")
            page.locator(".inv-entry-card").evaluate("""card => {
                const dataTransfer = new DataTransfer();
                dataTransfer.items.add(new File(['sample'], 'draft.tex', { type: 'text/plain' }));
                card.dispatchEvent(new DragEvent('drop', { bubbles: true, dataTransfer }));
            }""")
            paper = page.locator("#investigation-file")
            assert paper.evaluate("el => el.files[0].name") == "draft.tex"
            page.locator("#new-investigation-btn").click()
            expect(identifier).to_have_value("")
            expect(question).to_have_value("")
            expect(paper).to_have_value("")
            page.locator(".session-item:has([data-mode-tag=investigate]):not(.is-active)").click()
            expect(identifier).to_have_value("2405.01234")
            expect(question).to_have_value("Which assumptions are essential?")
            assert paper.evaluate("el => el.files[0].name") == "draft.tex"
            expect(page.locator("#investigation-setup button[type=submit]")).to_have_text("Answer my question")
            assert not any("/investigation/open" in url or "/upload" in url or "/messages" in url for url in posts), posts

            page.locator("#research-home").click()
            expect(composer).to_have_value("My own research question")
            expect(page.locator(".session-item")).to_have_count(3)
            page.set_viewport_size({"width": 390, "height": 844})
            # The resize handler closes the rail asynchronously on narrow screens.
            shell = page.locator("#app-shell")
            expect(shell).to_have_attribute("data-rail-open", "false")
            page.locator("#rail-toggle").click()
            expect(shell).to_have_attribute("data-rail-open", "true")
            page.locator("#new-explore-btn").click()
            expect(shell).to_have_attribute("data-rail-open", "false")
            expect(idea).to_be_focused()
            page.locator("#topbar-home").click()
            expect(composer).to_have_value("My own research question")
            page.locator(".hero-tasks").get_by_role("button", name="Explore an idea").click()
            expect(idea).to_have_value("2405.01234")
            assert not errors, errors


def check_mode_stages(browser, binary):
    check_problem_solving_modes(browser, binary)
    check_solve_discussion(browser, binary)
    check_solve_guidance(browser, binary)
    check_draft_navigation(browser, binary)
    with tempfile.TemporaryDirectory(prefix="re-search-mode-stages-") as directory:
        root = Path(directory)
        (root / "paper").mkdir()

        def mock_no_models(page):
            page.route("**/api/models*", lambda r: r.fulfill(json={"providers": []}))
            page.add_init_script("window.localStorage.setItem('re-search-explore-enabled', '1');")

        def handle_unified_models(route):
            resp = route.fetch()
            data = resp.json()
            data["providers"] = [
                {
                    "id": "chatgpt", "label": "ChatGPT", "short_label": "ChatGPT", "route": "api",
                    "catalog": [
                        {"id": "gpt-6.2-astra", "base_id": "gpt-6.2-astra", "label": "Astra 6.2", "family": "astra", "version": "6.2", "is_latest": True, "default": True, "default_effort": "", "efforts": [{"id": "", "label": "Default"}, {"id": "low", "label": "Low"}, {"id": "high", "label": "High"}, {"id": "xhigh", "label": "Extra High"}]},
                        {"id": "gpt-6.1-astra", "base_id": "gpt-6.1-astra", "label": "Astra 6.1", "family": "astra", "version": "6.1", "is_latest": False, "default_effort": "", "efforts": [{"id": "", "label": "Default"}, {"id": "low", "label": "Low"}, {"id": "high", "label": "High"}]},
                        {"id": "gpt-6.2-sol", "base_id": "gpt-6.2-sol", "label": "Sol 6.2", "family": "sol", "version": "6.2", "is_latest": True, "default_effort": "", "efforts": [{"id": "", "label": "Default"}, {"id": "high", "label": "High"}]},
                    ],
                },
                {
                    "id": "claude-cli", "label": "Claude Code", "short_label": "Claude Code", "route": "claude-cli",
                    "catalog": [
                        {"id": "claude-sonnet-5-5", "base_id": "claude-sonnet-5-5", "label": "Sonnet 5.5", "family": "claude-sonnet", "version": "5.5", "is_latest": True, "default": True, "default_effort": "", "efforts": [{"id": "", "label": "Default"}, {"id": "high", "label": "High"}, {"id": "max", "label": "Max"}]},
                        {"id": "claude-sonnet-4-6", "base_id": "claude-sonnet-4-6", "label": "Sonnet 4.6", "family": "claude-sonnet", "version": "4.6", "is_latest": False, "default_effort": "", "efforts": [{"id": "", "label": "Default"}, {"id": "high", "label": "High"}]},
                    ],
                },
                {
                    "id": "antigravity", "label": "Antigravity (Google)", "short_label": "Antigravity", "route": "antigravity",
                    "models": [
                        {"id": "gemini-4-neon-medium", "label": "Gemini 4 Neon (Medium)"},
                        {"id": "gemini-4-neon-xhigh", "label": "Gemini 4 Neon (Extra High)"},
                    ],
                },
            ]
            route.fulfill(response=resp, json=data)

        with open_install(browser, binary, root, before_navigate=mock_no_models) as page:
            errors = []
            page.on("pageerror", lambda error: errors.append(str(error)))

            # 1. Left-rail Solve and Explore are both enabled by default without "not built yet".
            expect(page.locator("#new-solve-btn")).to_be_enabled()
            assert "not built yet" not in page.locator("#new-solve-btn").inner_text()
            expect(page.locator("#new-explore-btn")).to_be_enabled()
            assert "not built yet" not in page.locator("#new-explore-btn").inner_text()

            # 2. #home-explore-card is removed; clicking #new-explore-btn mounts Explore setup
            #    inside `#explore-session-stage` and submitting opens `[data-idea-shell="true"]`!
            expect(page.locator("#home-explore-card")).to_have_count(0)
            page.locator("#new-explore-btn").click()
            explore_stage = page.locator("#explore-session-stage")
            expect(explore_stage).to_be_visible()
            expect(explore_stage.locator("#idea-setup-text")).to_be_visible()
            explore_stage.locator("#idea-setup-text").fill(
                "Explore spectral gap scaling in coupled harmonic chains"
            )
            explore_stage.locator("#idea-setup-offline").check()
            explore_stage.locator("#idea-setup-submit").click()

            expect(explore_stage).to_be_visible()
            expect(explore_stage.locator('[data-idea-shell="true"]')).to_be_visible()
            expect(explore_stage.locator('[data-idea-section="stage-rail"]')).to_contain_text("Idea")
            expect(explore_stage.locator('[data-idea-section="stage-rail"]')).to_contain_text("Directions")
            expect(explore_stage.locator('[data-idea-section="idea-card"]')).to_contain_text(
                "Explore spectral gap scaling in coupled harmonic chains"
            )
            page.locator("#new-explore-btn").click()
            expect(explore_stage.locator("#idea-setup-text")).to_have_value("")
            expect(explore_stage.locator("#idea-setup-offline")).not_to_be_checked()

            # 3. Click left-rail Solve directly (no reload/API workaround) ->
            #    `mode_stages.js` mounts `solve_setup.js`, `solve_steps.js`, and `solve_transcribe.js` in `#solve-session-stage`!
            page.locator("#new-solve-btn").click()

            solve_stage = page.locator("#solve-session-stage")
            expect(solve_stage).to_be_visible()
            expect(explore_stage).to_be_hidden()
            expect(page.locator("#tab-dag")).to_be_hidden()
            expect(solve_stage.locator('[data-testid="solve-setup-card"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-setup-options"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-workspace"]')).to_be_visible()
            transcribe_tab = solve_stage.locator('[data-tab-id="transcribe"]')
            expect(transcribe_tab).to_be_visible()
            transcribe_tab.click()
            expect(solve_stage.locator('[data-testid="solve-transcribe-list"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-approval-host"]')).to_contain_text(
                "Approvals for this Solve run"
            )
            expect(solve_stage).to_contain_text("Numerically checked")
            assert "Checked numerically" not in solve_stage.inner_text()

            stmt = solve_stage.locator('[data-testid="solve-statement-input"]')
            stmt.click()
            with page.expect_response("**/solve/prefill"):
                stmt.press_sequentially(r"Compute $V_1(\phi)$", delay=20)
            expect(solve_stage.locator(".solve-sym-name")).to_have_count(1)
            expect(stmt).to_be_focused()
            with page.expect_response("**/solve/prefill"):
                page.keyboard.type(r" for $\lambda > 0$.", delay=20)
            expect(solve_stage.locator(".solve-sym-name")).to_have_count(2)
            expect(stmt).to_be_focused()
            expect(stmt).to_have_value(r"Compute $V_1(\phi)$ for $\lambda > 0$.")
            expect(solve_stage.locator('[data-testid="solve-katex-preview"] .katex').first).to_be_visible()
            # WP5-B: secondary setup fields live inside progressive disclosure `<details data-testid="solve-setup-options">`.
            solve_stage.locator('[data-testid="solve-setup-options"] > summary').click()
            solve_stage.locator('[data-testid="solve-conventions-input"]').fill("Euclidean signature, hbar = 1")
            solve_stage.locator('[data-testid="solve-run-btn"]').click()

            expect(solve_stage.locator('[data-testid="solve-collapsed-bar"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-given-steps"]')).to_contain_text("Given")
            expect(solve_stage.locator('[data-testid="solve-given-steps"]')).to_contain_text("Euclidean signature")

            # Switch back to the Explore session in the rail -> swaps cleanly to `#explore-session-stage`!
            page.locator("#session-list .session-item").filter(
                has=page.locator('[data-mode-tag="explore"]')
            ).click()
            expect(explore_stage).to_be_visible()
            expect(solve_stage).to_be_hidden()

            # 4. Open Projects -> Sources tab -> add a paper -> verify `library_send_back.js` mounts!
            page.locator("#projects-open-btn").click()
            page.get_by_role("button", name="New project", exact=True).click()
            page.get_by_label("Project name").fill("Mode Stages Library Check")
            page.get_by_role("button", name="Save project").click()
            page.get_by_role("tab", name="Sources").click()
            page.locator("[data-add-paper]").click()
            form = page.locator(".project-library-form")
            form.locator('input[name="title"]').fill("Synthetic Damping Bound")
            form.locator('input[name="reference"]').fill("arXiv:2405.01234v1")
            form.locator('textarea[name="bibtex"]').fill(
                "@article{synth2024,\n  title={Synthetic Damping Bound}\n}"
            )
            form.locator('button[type="submit"]').click()

            send_back = page.locator(".project-paper-send-back .library-send-back-slot")
            expect(send_back).to_be_visible()
            expect(send_back.locator(".send-back-export-btn")).to_have_text("Export BibTeX")
            expect(send_back.locator(".send-back-kandinsky-btn")).to_have_text("Send to Kandinsky")
            expect(send_back).to_contain_text("synth2024")
            send_back.locator(".send-back-export-btn").click()
            expect(send_back.locator(".send-back-dialog")).to_be_visible()

            # 5. Investigate setup renders its "Investigate a paper" heading only once (no duplicate heading).
            page.locator("#new-investigation-btn").click()
            expect(page.locator("#investigation-setup")).to_be_visible()
            expect(page.get_by_role("heading", name="Investigate a paper", exact=True)).to_have_count(1)

            # 6. With two connected models, Solve's Solver dropdown lists both plus "Not selected",
            #    and clicking Run with "Ask before running" unchecked starts the first leg automatically.
            continue_calls = []
            page.unroute("**/api/models*")
            page.route(
                "**/api/models*",
                lambda r: r.fulfill(
                    json={
                        "providers": [
                            {
                                "id": "chatgpt",
                                "label": "ChatGPT",
                                "route": "api",
                                "models": [
                                    {"id": "gpt-6.2-sol", "label": "gpt-6.2-sol", "default": True},
                                    {"id": "gpt-5.4", "label": "gpt-5.4", "default": False},
                                ],
                            }
                        ]
                    }
                ),
            )
            page.route(
                "**/solve/continue",
                lambda r: (
                    continue_calls.append((r.request.url, r.request.post_data)),
                    r.fulfill(status=202, json={"ok": True, "accepted": True}),
                ),
            )
            page.locator("#new-solve-btn").click()
            solver_opts = solve_stage.locator('[data-testid="solve-solver-select"] option')
            expect(solver_opts).to_have_count(3)
            expect(solver_opts.nth(0)).to_have_text("Not selected")
            expect(solver_opts.nth(1)).to_contain_text("gpt-6.2-sol")
            expect(solver_opts.nth(2)).to_contain_text("gpt-5.4")
            solver_opts_select = solve_stage.locator('[data-testid="solve-solver-select"]')
            solver_opts_select.select_option("chatgpt::gpt-6.2-sol")
            solve_stage.locator('[data-testid="solve-statement-input"]').fill(r"Compute $\int_0^1 x^2\,dx$.")
            with page.expect_response("**/solve/continue"):
                solve_stage.locator('[data-testid="solve-run-btn"]').click()
            assert len(continue_calls) == 1 and continue_calls[0][1] == "{}", continue_calls

            # Clicking RunBar Continue sends clean "{}" JSON (never serialized PointerEvent {"isTrusted":true}).
            with page.expect_response("**/solve/continue"):
                solve_stage.locator('[data-run-action="continue"]').click()
            assert len(continue_calls) == 2 and continue_calls[1][1] == "{}", continue_calls

            # 7. Unified 3-step picker across Chat & Solve (ChatGPT + Claude Code + Antigravity),
            #    effort-slug switching, and Settings -> Models persistence across reload.
            page.unroute("**/api/models*")
            page.route("**/api/models*", handle_unified_models)
            with page.expect_response("**/api/models*"):
                page.reload()
            page.locator("#rail-more-menu > summary").click()
            page.locator("#new-research-btn").click()

            # Chat 3-step picker: newest-per-family hides Astra 6.1, shows Astra 6.2 + Sol 6.2, Antigravity effort resolves slug.
            expect(page.locator("#composer-provider option")).to_have_count(5)  # 3 providers + 2 More actions
            expect(page.locator("#composer-model")).to_contain_text("Astra 6.2")
            assert "Astra 6.1" not in page.locator("#composer-model").inner_text()
            page.locator("#composer-provider").select_option("antigravity")
            expect(page.locator("#composer-effort option")).to_have_count(2)
            page.locator("#composer-effort").select_option("xhigh")
            expect(page.locator("#composer-effort")).to_have_value("xhigh")

            # #22: Solve shows ALL signed-in providers (including Claude & Antigravity) in BOTH Solver AND Verifier.
            page.locator("#new-solve-btn").click()
            expect(solve_stage.locator('[data-testid="solve-solver-provider"] option')).to_have_count(3)
            expect(solve_stage.get_by_test_id("solve-run-btn")).to_have_text("Run")
            expect(solve_stage.locator('[data-testid="solve-verifier-provider"] option')).to_have_count(3)
            solve_stage.locator('[data-testid="solve-solver-provider"]').select_option("chatgpt")
            assert "Astra 6.1" not in solve_stage.locator('[data-testid="solve-solver-select"]').inner_text()
            solve_stage.locator('[data-testid="solve-verifier-provider"]').select_option("antigravity")
            expect(solve_stage.locator('[data-testid="solve-verifier-provider"]')).to_have_value("antigravity")

            # Settings -> Models: toggle "Show older versions" ON + uncheck Sol 6.2 -> persists across reload!
            page.locator("#settings-btn").click()
            page.locator("#settings-tab-models").click()
            with page.expect_response(lambda r: "/api/settings/providers" in r.url and r.request.method == "PUT"):
                page.locator("#models-show-older-toggle").check()
            with page.expect_response(lambda r: "/api/settings/providers" in r.url and r.request.method == "PUT"):
                page.locator('[data-model-key="chatgpt::gpt-6.2-sol"]').uncheck()
            page.locator("#settings-close-btn").click()

            expect(solve_stage.locator('[data-testid="solve-solver-select"]')).to_contain_text("Astra 6.1")
            assert "Sol 6.2" not in solve_stage.locator('[data-testid="solve-solver-select"]').inner_text()

            with page.expect_response("**/api/models*"):
                page.reload()
            page.locator("#rail-more-menu > summary").click()
            page.locator("#new-research-btn").click()
            expect(page.locator("#composer-provider")).to_have_value("antigravity")
            expect(page.locator("#composer-effort")).to_have_value("xhigh")
            page.locator("#composer-provider").select_option("chatgpt")
            expect(page.locator("#composer-model")).to_contain_text("Astra 6.1")
            assert "Sol 6.2" not in page.locator("#composer-model").inner_text()
            assert not errors, errors

        # 8. Fresh-boot Explore setup opened via #new-explore-btn receives initial /api/models notification and carries selection into session.
        fresh_root = Path(directory) / "fresh"
        (fresh_root / "paper").mkdir(parents=True)

        def mock_explore_unified(explore_page):
            explore_page.route("**/api/models*", handle_unified_models)
            explore_page.add_init_script("window.localStorage.setItem('re-search-explore-enabled', '1');")

        with open_install(browser, binary, fresh_root, before_navigate=mock_explore_unified) as explore_page:
            explore_errors = []
            explore_page.on("pageerror", lambda error: explore_errors.append(str(error)))
            expect(explore_page.locator("#home-explore-card")).to_have_count(0)
            explore_page.locator("#new-explore-btn").click()
            fresh_explore_stage = explore_page.locator("#explore-session-stage")
            expect(fresh_explore_stage).to_be_visible()
            explore_prov_opts = fresh_explore_stage.locator('[data-testid="explore-model-provider"] option')
            expect(explore_prov_opts).to_have_count(4)
            expect(explore_prov_opts.nth(0)).to_have_text("Not selected")
            provider = fresh_explore_stage.locator('[data-testid="explore-model-provider"]')
            provider.select_option("chatgpt")
            provider.select_option("")
            expect(provider).to_have_value("")
            fresh_explore_stage.locator('[data-testid="explore-model-provider"]').select_option("claude-cli")
            expect(fresh_explore_stage.locator('[data-testid="explore-model-select"]')).to_contain_text("Sonnet 5.5")
            assert "Sonnet 4.6" not in fresh_explore_stage.locator('[data-testid="explore-model-select"]').inner_text()
            fresh_explore_stage.locator('[data-testid="explore-model-effort"]').select_option("high")
            fresh_explore_stage.locator("#idea-setup-text").fill("Explore Krylov scaling with selected CLI model")
            fresh_explore_stage.locator("#idea-setup-offline").check()
            fresh_explore_stage.locator("#idea-setup-submit").click()
            expect(fresh_explore_stage).to_be_visible()
            expect(fresh_explore_stage.locator('[data-idea-shell="true"]')).to_be_visible()
            expect(fresh_explore_stage.locator('[data-testid="explore-session-model-provider"]')).to_have_value("claude-cli")
            expect(fresh_explore_stage.locator('[data-testid="explore-session-model-select"]')).to_have_value("claude-cli::claude-sonnet-5-5")
            expect(fresh_explore_stage.locator('[data-testid="explore-session-model-effort"]')).to_have_value("high")
            assert not explore_errors, explore_errors
    print("Mode stages (Solve setup, Explore shell, Library send-back, and Unified 3-step models) browser check passed")
