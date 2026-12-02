"""Live headless Chromium regression suite for Package 4 (#13-#16, #19-#22, Guide)."""

import json
from pathlib import Path
import tempfile

from playwright.sync_api import expect
from recovery_example_browser import open_install


def _assert_all_visible_buttons_named(page, context_label):
    unnamed = page.evaluate("""() => {
      const nodes = Array.from(document.querySelectorAll('button, summary, [role="button"]'));
      const bad = [];
      for (const el of nodes) {
        if (el.closest('[hidden]') || el.hidden) continue;
        const dlg = el.closest('dialog');
        if (dlg && !dlg.open) continue;
        const det = el.closest('details');
        if (det && !det.open && el.tagName !== 'SUMMARY') continue;
        const st = getComputedStyle(el);
        if (st.display === 'none' || st.visibility === 'hidden') continue;
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const ariaLabel = (el.getAttribute('aria-label') || '').trim();
        const lby = (el.getAttribute('aria-labelledby') || '').trim();
        const labelledBy = lby
          ? lby.split(/\\s+/).map((id) => document.getElementById(id)?.textContent || '').join(' ').trim()
          : '';
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {
          acceptNode(n) {
            return n.parentElement?.closest('[aria-hidden="true"]')
              ? NodeFilter.FILTER_REJECT
              : NodeFilter.FILTER_ACCEPT;
          },
        });
        let visibleText = '';
        for (let n = walker.nextNode(); n; n = walker.nextNode()) visibleText += n.nodeValue || '';
        const name = ariaLabel || labelledBy || visibleText.trim() || (el.getAttribute('title') || '').trim();
        if (!name) bad.push({ tag: el.tagName, id: el.id || '', cls: el.className || '' });
      }
      return bad;
    }""")
    assert not unnamed, f"Unnamed visible buttons in {context_label}: {unnamed}"


def check_pkg4(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-pkg4-") as temp:
        root = Path(temp)
        (root / "paper").mkdir()
        with open_install(browser, binary, root) as page:
            page.set_viewport_size({"width": 1440, "height": 900})
            errors = []
            console_errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            page.on(
                "console",
                lambda msg: console_errors.append(msg.text)
                if msg.type == "error" or "ResizeObserver" in msg.text
                else None,
            )

            # Seed two chats including a long title (#13) so one is active and one inactive.
            page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              await api.createSession({ title: 'Research question about Hall conductivity' });
              await api.createSession({ title: 'Secondary benchmark thread' });
            }""")
            page.reload()

            # 1. #13: Both inactive & active sidebar rows give >= 160px width & >= 20 visible chars,
            #    .session-badges lives inside .session-item-meta (never .session-title-row), and no action overlap.
            hall_row = page.locator(".session-row").filter(has_text="Research question about Hall conductivity")
            expect(hall_row).to_be_visible()
            for state_label in ("inactive", "active"):
                if state_label == "active":
                    hall_row.locator(".session-item").click()
                    hall_row.hover()
                metrics = hall_row.evaluate("""(row) => {
                  const title = row.querySelector('.session-item-title');
                  const titleRow = row.querySelector('.session-title-row');
                  const meta = row.querySelector('.session-item-meta');
                  const badges = row.querySelector('.session-badges');
                  const actions = row.querySelector('.session-row-actions');
                  const cs = getComputedStyle(title);
                  const canvas = document.createElement('canvas');
                  const ctx = canvas.getContext('2d');
                  ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
                  const prefix20 = (title.textContent || '').trim().slice(0, 20);
                  const prefixW = ctx.measureText(prefix20).width;
                  const tr = title.getBoundingClientRect();
                  const ar = actions ? actions.getBoundingClientRect() : null;
                  const overlaps = Boolean(ar && ar.width > 0 && ar.height > 0 && !(ar.top >= tr.bottom - 1 || ar.left >= tr.right - 1));
                  return {
                    clientWidth: title.clientWidth,
                    prefixW,
                    inTitleRow: Boolean(titleRow && badges && titleRow.contains(badges)),
                    inMeta: Boolean(meta && badges && meta.contains(badges)),
                    overlaps,
                  };
                }""")
                assert metrics["clientWidth"] >= 160, f"{state_label}: expected clientWidth >= 160, got {metrics}"
                assert metrics["prefixW"] <= metrics["clientWidth"], f"{state_label}: fewer than 20 chars fit before ellipsis: {metrics}"
                assert not metrics["inTitleRow"] and metrics["inMeta"], f"{state_label}: badges placement wrong: {metrics}"
                assert not metrics["overlaps"], f"{state_label}: action buttons overlap title: {metrics}"

            # 2. #16 & #19: Topbar ⋯ menu accessible name, aria-expanded sync, outside click, Esc, focusin, dialog open.
            menu = page.locator("#topbar-session-menu")
            menu_btn = page.get_by_role("button", name="Session actions")
            expect(menu_btn).to_be_visible()
            expect(menu_btn).to_have_attribute("aria-expanded", "false")

            menu_btn.click()
            expect(menu).to_have_attribute("open", "")
            expect(menu_btn).to_have_attribute("aria-expanded", "true")

            # Outside click closes menu
            page.locator("#session-search").click()
            expect(menu).not_to_have_attribute("open", "")
            expect(menu_btn).to_have_attribute("aria-expanded", "false")

            # Escape closes open menu
            menu_btn.click()
            expect(menu).to_have_attribute("open", "")
            page.keyboard.press("Escape")
            expect(menu).not_to_have_attribute("open", "")

            # Programmatic dialog open without outside pointerdown (#manage-session-folders) closes menu
            menu_btn.click()
            expect(menu).to_have_attribute("open", "")
            page.evaluate("() => document.getElementById('manage-session-folders').click()")
            expect(menu).not_to_have_attribute("open", "")
            expect(page.locator("#session-folder-dialog")).to_be_visible()
            _assert_all_visible_buttons_named(page, "folder dialog")
            page.get_by_role("button", name="Close session folders").click()

            # Focusin outside menu closes it
            menu_btn.click()
            expect(menu).to_have_attribute("open", "")
            page.evaluate("() => document.getElementById('session-search').focus()")
            expect(menu).not_to_have_attribute("open", "")

            # Opening Settings while ⋯ menu is open closes menu and syncs aria-expanded=false
            menu_btn.click()
            expect(menu).to_have_attribute("open", "")
            page.evaluate("() => document.getElementById('settings-btn').click()")
            expect(menu).not_to_have_attribute("open", "")
            expect(menu_btn).to_have_attribute("aria-expanded", "false")
            expect(page.locator("#settings-dialog")).to_be_visible()
            page.locator("#settings-close-btn").click()

            # Scan all visible buttons/controls in workbench view (#19)
            _assert_all_visible_buttons_named(page, "workbench")

            # 3. #14: Solve session auto-titles from problem statement + Rename from ⋯ menu, title button, and dblclick math roundtrip.
            page.locator("#new-solve-btn").click()
            solve_stage = page.locator("#solve-session-stage")
            expect(solve_stage.locator('[data-testid="solve-statement-input"]')).to_be_visible()
            solve_stage.locator('[data-testid="solve-statement-input"]').fill(
                "Compute the Berry curvature of a two-band Chern insulator"
            )
            with page.expect_response("**/solve/setup"):
                solve_stage.locator('[data-testid="solve-run-btn"]').click()

            expect(page.locator("#active-session-title")).to_contain_text("Compute the Berry curvature")
            expect(page.locator(".session-row.is-active .session-item-title")).to_contain_text("Compute the Berry curvature")
            _assert_all_visible_buttons_named(page, "solve view")

            # Rename via title pencil button (#topbar-title-rename-btn); #topbar-rename-btn is removed (N17)
            expect(page.locator("#topbar-rename-btn")).to_have_count(0)
            page.locator("#topbar-title-rename-btn").click()
            expect(page.locator("#rename-session-dialog")).to_be_visible()
            page.locator("#rename-session-input").fill("Berry curvature notes")
            with page.expect_response("**/title"):
                page.locator("#rename-session-dialog button[type='submit']").click()
            expect(page.locator("#active-session-title")).to_have_text("Berry curvature notes")
            expect(page.locator(".session-row.is-active .session-item-title")).to_have_text("Berry curvature notes")

            # Rename via double-click on title with KaTeX math and verify reopen prefills raw TeX (not HTML/MathML duplicate)
            page.locator("#active-session-title").dblclick()
            expect(page.locator("#rename-session-dialog")).to_be_visible()
            math_title = r"Compute $H(\mathbf{k})$ eigenmodes"
            page.locator("#rename-session-input").fill(math_title)
            with page.expect_response("**/title"):
                page.locator("#rename-session-dialog button[type='submit']").click()
            expect(page.locator("#active-session-title .katex")).to_have_count(1)
            page.locator("#topbar-title-rename-btn").click()
            expect(page.locator("#rename-session-dialog")).to_be_visible()
            assert page.locator("#rename-session-input").input_value() == math_title

            # Rename directly from title edit button and verify reload persistence
            page.locator("#rename-session-input").fill("Hall Chern notes")
            with page.expect_response("**/title"):
                page.locator("#rename-session-dialog button[type='submit']").click()
            expect(page.locator("#active-session-title")).to_have_text("Hall Chern notes")
            page.reload()
            expect(page.locator("#active-session-title")).to_have_text("Hall Chern notes")

            # 4. Settings > Guide removes stale Validation tab claim + #19 check across all Settings tabs
            page.locator("#settings-btn").click()
            expect(page.locator("#settings-dialog")).to_be_visible()
            tabs = [t.strip() for t in page.locator("[data-settings-tab]").all_text_contents()]
            assert tabs == ["Providers", "Model list", "Agents", "Usage", "User Guide", "Advanced"], f"Unexpected Settings tabs: {tabs}"
            assert all("CLIs" not in t and "Agents & Models" not in t for t in tabs), f"Stale tab label in {tabs}"
            for tab_id in (
                "#settings-tab-providers",
                "#settings-tab-models",
                "#settings-tab-subagents",
                "#settings-tab-usage",
                "#settings-tab-guide",
                "#settings-tab-advanced",
            ):
                page.locator(tab_id).click()
                _assert_all_visible_buttons_named(page, f"settings {tab_id}")
            page.locator("#settings-tab-guide").click()
            guide = page.locator("#settings-guide-content")
            expect(guide).to_contain_text("Findings")
            assert "Validation tab" not in guide.inner_text()
            assert "Its Validation and Experiments tabs" not in guide.inner_text()
            page.locator("#settings-close-btn").click()

            # 5. #19 Projects view: Project actions accessible name + aria-expanded + visible button audit across tabs & menu
            page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              await api.createProject({ title: 'Pkg4 Accessibility Project', question: 'Test actions menu' });
            }""")
            page.reload()
            page.locator("#projects-open-btn").click()
            expect(page.locator("#project-overview")).to_be_visible()
            proj_more = page.locator("#project-more-menu")
            proj_btn = page.get_by_role("button", name="Project actions")
            expect(proj_btn).to_be_visible()
            expect(proj_btn).to_have_attribute("aria-expanded", "false")
            proj_btn.click()
            expect(proj_more).to_have_attribute("open", "")
            expect(proj_btn).to_have_attribute("aria-expanded", "true")
            _assert_all_visible_buttons_named(page, "projects menu open")
            page.keyboard.press("Escape")
            expect(proj_more).not_to_have_attribute("open", "")
            for ptab in (
                "#project-tab-overview",
                "#project-tab-findings",
                "#project-tab-sources",
                "#project-tab-experiments",
            ):
                page.locator(ptab).click()
                _assert_all_visible_buttons_named(page, f"projects {ptab}")
            page.locator("#project-tab-overview").click()

            # 6. #21 & #22 Live Chromium check: Settings > Agents + route-locked model picker filtering
            mock_models = {
                "providers": [
                    {
                        "id": "openai",
                        "label": "OpenAI",
                        "route": "api",
                        "connected": True,
                        "catalog": [
                            {"id": "gpt-5", "base_id": "gpt-5", "label": "GPT-5", "family": "gpt", "is_latest": True, "default": True, "default_effort": "medium", "efforts": ["default", "medium", "high"]},
                            {"id": "gpt-4.1", "base_id": "gpt-4.1", "label": "GPT-4.1", "family": "gpt", "is_latest": False, "default": False, "default_effort": "default", "efforts": ["default"]},
                        ],
                    },
                    {
                        "id": "antigravity",
                        "label": "Antigravity (Google)",
                        "route": "antigravity",
                        "connected": True,
                        "catalog": [
                            {
                                "id": "gemini-4-neon-medium",
                                "base_id": "gemini-4-neon",
                                "label": "Gemini 4 Neon",
                                "family": "gemini-neon",
                                "is_latest": True,
                                "default": True,
                                "default_effort": "medium",
                                "efforts": ["low", "medium", "high"],
                                "effort_models": {"low": "gemini-4-neon-low", "medium": "gemini-4-neon-medium", "high": "gemini-4-neon-high"},
                            },
                        ],
                    },
                    {
                        "id": "claude-cli",
                        "label": "Claude Code (Subscription)",
                        "route": "claude-cli",
                        "connected": True,
                        "catalog": [
                            {"id": "sonnet", "base_id": "sonnet", "label": "Claude Sonnet", "family": "claude-sonnet", "is_latest": True, "default": False, "default_effort": "medium", "efforts": ["low", "medium", "high"]},
                        ],
                    },
                ],
            }
            page.route(
                "**/api/models*",
                lambda route: route.fulfill(status=200, content_type="application/json", body=json.dumps(mock_models)),
            )
            page.locator("#settings-btn").click()
            with page.expect_response("**/api/models*"):
                page.locator("#settings-tab-subagents").click()
            adv_workers = page.locator(".subagents-advanced-workers")
            expect(adv_workers).to_be_visible()
            adv_workers.locator("summary").click()
            expect(page.locator("#agent-model-compute_worker")).to_be_visible()
            expect(page.locator("#agent-model-compute_worker option", has_text="GPT-5")).to_be_attached()
            compute_opts = page.locator("#agent-model-compute_worker option").all_text_contents()
            assert "GPT-5" in compute_opts and "GPT-4.1" not in compute_opts, f"Unexpected default opts: {compute_opts}"
            orch_opts = page.locator("#agent-model-orchestrator option").all_text_contents()
            assert orch_opts.count("Gemini 4 Neon") == 1, f"Expected single collapsed Antigravity option: {orch_opts}"

            with page.expect_response("**/api/models*"):
                page.locator("#settings-tab-models").click()
            older_cb = page.locator("#models-show-older-toggle")
            expect(older_cb).to_be_visible()
            with page.expect_response(lambda r: "/api/settings/providers" in r.url and r.request.method == "PUT"):
                older_cb.check()
            compute_opts_live = page.locator("#agent-model-compute_worker option").all_text_contents()
            assert "GPT-4.1" in compute_opts_live, f"Expected live older version opt after toggle: {compute_opts_live}"
            page.locator("#settings-close-btn").click()

            # #22: Started API session hides Antigravity/Claude Code CLI options in #composer-provider & #composer-model
            page.evaluate("""() => document.getElementById('projects-close-btn')?.click()""")
            api_sid = page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              const s = await api.createSession({ title: 'API Started Route Check' });
              return s.id;
            }""")
            page.route(
                f"**/api/sessions/{api_sid}",
                lambda route: route.fulfill(
                    status=200,
                    content_type="application/json",
                    body=json.dumps({
                        "id": api_sid,
                        "title": "API Started Route Check",
                        "mode": "research",
                        "route": "api",
                        "messages": [{"role": "user", "text": "Hello"}],
                        "meta": {"route": "api", "default_provider": "openai", "default_model": "gpt-5"},
                    }),
                ),
            )
            page.reload()
            page.locator(".session-row", has_text="API Started Route Check").locator(".session-item").click()
            expect(page.locator("#composer-provider")).to_be_visible()
            prov_vals = page.locator("#composer-provider option").evaluate_all("els => els.map(e => e.value)")
            assert "openai" in prov_vals, f"Expected openai in {prov_vals}"
            assert "antigravity" not in prov_vals and "claude-cli" not in prov_vals, (
                f"CLI routes must be hidden on started API session: {prov_vals}"
            )
            model_text = page.locator("#composer-model").inner_text()
            assert "(not available in this session)" not in model_text
            page.unroute(f"**/api/sessions/{api_sid}")
            page.unroute("**/api/models*")

            assert not errors, errors
            ro_errors = [m for m in console_errors if "ResizeObserver" in m]
            assert not ro_errors, f"Unexpected ResizeObserver console error(s): {ro_errors}"
            assert not console_errors, f"Unexpected console error(s): {console_errors}"
        print("Pkg4 browser checks (#13-#16, #19-#22, Guide) passed")
