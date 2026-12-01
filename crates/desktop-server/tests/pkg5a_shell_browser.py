"""Live headless Chromium regression suite for Package 5 Slice A (`pkg5-a-shell`)."""

from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import expect


@contextmanager
def _open_server(browser, binary, data_dir, workspace_dir=None, viewport=(1440, 900), before_navigate=None):
    cmd = [
        str(binary), "ui", "--data-dir", str(data_dir),
        "--port", "0", "--no-open", "true", "--print-url-json", "true",
        "--agy", str(data_dir.parent / "unavailable-agy.exe"),
        "--claude", str(data_dir.parent / "unavailable-claude.exe"),
        "--api-base", "http://127.0.0.1:9",
    ]
    if workspace_dir is not None:
        cmd.extend(["--workspace", str(workspace_dir)])
    server = subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True)
    context = browser.new_context(viewport={"width": viewport[0], "height": viewport[1]})
    try:
        page = context.new_page()
        if before_navigate:
            before_navigate(page)
        page.goto(json.loads(server.stdout.readline())["url"])
        yield page
    finally:
        server.kill()
        server.wait(timeout=10)
        server.stdout.close()
        context.close()


def _mock_models(page):
    payload = {
        "providers": [
            {
                "id": "openai",
                "label": "OpenAI",
                "short_label": "OpenAI",
                "route": "api",
                "connected": True,
                "catalog": [
                    {
                        "id": "gpt-6.2-astra",
                        "base_id": "gpt-6.2-astra",
                        "label": "Astra 6.2",
                        "family": "astra",
                        "version": "6.2",
                        "is_latest": True,
                        "default": True,
                        "default_effort": "",
                        "efforts": [
                            {"id": "", "label": "Default"},
                            {"id": "low", "label": "Low"},
                            {"id": "high", "label": "High"},
                        ],
                    }
                ],
            }
        ]
    }
    page.route("**/api/models*", lambda route: route.fulfill(json=payload))


def _open_new_research(page):
    more = page.locator("#rail-more-menu")
    if more.get_attribute("open") is None:
        more.locator("summary").first.click()
    page.locator("#new-research-btn").click()


def _assert_no_horizontal_overflow(page, label):
    overflow = page.evaluate("""() => {
      const root = document.documentElement;
      const body = document.body;
      return {
        docScroll: root.scrollWidth,
        docClient: root.clientWidth,
        bodyScroll: body ? body.scrollWidth : 0,
        bodyClient: body ? body.clientWidth : 0,
      };
    }""")
    assert overflow["docScroll"] <= overflow["docClient"] + 2, f"{label}: doc overflow {overflow}"
    assert overflow["bodyScroll"] <= overflow["bodyClient"] + 2, f"{label}: body overflow {overflow}"


def check_pkg5a_shell(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-pkg5a-") as temp:
        root = Path(temp)
        gauge_ws = root / "GaugePaper"
        gauge_ws.mkdir()
        (gauge_ws / "paper.tex").write_text(r"\section{Gauge Theory}", encoding="utf-8")
        data_dir = root / "data"

        with _open_server(browser, binary, data_dir, workspace_dir=gauge_ws, before_navigate=_mock_models) as page:
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            shell = page.locator("#app-shell")
            expect(page.locator("#composer-input")).to_be_visible()

            # 1. Canvas only in Research: starts closed on Research hero, opens with Ctrl+\,
            #    hides and closes in Solve/Investigate/Explore, ignores Ctrl+\ and postMessage there,
            #    and restores closed-by-default when returning to Research.
            expect(shell).to_have_attribute("data-session-mode", "research")
            expect(shell).to_have_attribute("data-canvas-open", "false")
            expect(page.locator("#canvas-toggle")).to_be_visible()

            page.keyboard.press("Control+Backslash")
            expect(shell).to_have_attribute("data-canvas-open", "true")
            expect(page.locator("#canvas-drawer")).to_be_visible()

            # 2 & 4. Status pills on Research; create a Research session so server --workspace attaches.
            expect(page.locator("#stream-status-pill")).to_be_visible()
            expect(page.locator("#pipeline-bar")).to_be_hidden()

            # 5. Composer effort & Hero shortcut spacing.
            expect(page.locator("#composer-effort-btn")).to_have_count(0)
            expect(page.locator("#effort-popover")).to_have_count(0)
            effort_sel = page.locator("#composer-effort")
            expect(effort_sel).to_be_enabled()
            expect(effort_sel.locator("option")).to_have_count(3)
            effort_sel.select_option("high")
            expect(effort_sel).to_have_value("high")
            effort_sel.select_option("low")
            expect(effort_sel).to_have_value("low")

            shortcut_gap = page.evaluate("""() => {
              const inv = document.querySelector('.empty-hero .investigation-shortcut');
              const proj = document.querySelectorAll('.empty-hero .project-shortcut')[1];
              if (!inv || !proj) return null;
              const a = inv.getBoundingClientRect();
              const b = proj.getBoundingClientRect();
              return { gap: b.left - a.right, overlaps: !(b.left >= a.right || b.top >= a.bottom || a.top >= b.bottom) };
            }""")
            assert shortcut_gap is not None, "Expected both hero shortcuts"
            assert not shortcut_gap["overlaps"] and shortcut_gap["gap"] >= 12.0, f"Bad hero shortcut gap: {shortcut_gap}"

            _open_new_research(page)
            expect(shell).to_have_attribute("data-session-mode", "research")
            ws_pill = page.locator("#active-workspace-pill")
            expect(ws_pill).to_be_visible()
            expect(ws_pill).to_have_text("GaugePaper")
            ws_title = ws_pill.get_attribute("title") or ""
            assert "GaugePaper" in ws_title and str(gauge_ws.resolve()) in ws_title, f"Unexpected ws title: {ws_title!r}"

            # 3. Rail checks: Explore enabled without 'not built yet', #home-explore-card absent,
            #    Lessons button text/title/no-clip, and folder manager tooltip/aria-label.
            expect(page.locator("#new-explore-btn")).to_be_enabled()
            expect(page.locator("#new-explore-btn")).not_to_contain_text("not built yet")
            expect(page.locator("#home-explore-card")).to_have_count(0)

            lessons_btn = page.locator("#open-lessons-btn")
            expect(lessons_btn).to_be_visible()
            expect(lessons_btn).to_have_text("Lessons")
            lessons_title = lessons_btn.get_attribute("title") or ""
            assert "What I have learnt" in lessons_title, f"Unexpected Lessons title: {lessons_title!r}"
            lessons_clip = page.evaluate("""() => {
              const rail = document.getElementById('left-rail');
              const btn = document.getElementById('open-lessons-btn');
              if (!rail || !btn) return null;
              const rr = rail.getBoundingClientRect();
              const br = btn.getBoundingClientRect();
              return { btnRight: br.right, railRight: rr.right, sw: btn.scrollWidth, cw: btn.clientWidth };
            }""")
            assert lessons_clip is not None
            assert lessons_clip["btnRight"] <= lessons_clip["railRight"] + 1, lessons_clip
            assert lessons_clip["sw"] <= lessons_clip["cw"] + 1, lessons_clip

            folders_btn = page.locator("#manage-session-folders")
            expect(folders_btn).to_have_attribute("title", "Manage folders")
            expect(folders_btn).to_have_attribute("aria-label", "Manage folders")

            # Switch across Solve -> Investigate -> Explore and check Canvas/Status/Workspace pill rules.
            def assert_non_research_chrome(mode_name):
                expect(shell).to_have_attribute("data-session-mode", mode_name)
                expect(shell).to_have_attribute("data-canvas-open", "false")
                expect(page.locator("#canvas-toggle")).to_be_hidden()
                expect(page.locator("#canvas-drawer")).to_be_hidden()
                expect(page.locator("#stream-status-pill")).to_be_hidden()
                expect(page.locator("#pipeline-bar")).to_be_hidden()
                expect(ws_pill).to_be_hidden()
                page.keyboard.press("Control+Backslash")
                page.evaluate("() => window.postMessage({ type: 're-search:select-tab', tab: 'tab-sources' }, window.location.origin)")
                expect(shell).to_have_attribute("data-canvas-open", "false")
                expect(page.locator("#canvas-drawer")).to_be_hidden()

            page.locator("#new-solve-btn").click()
            expect(page.locator("#solve-session-stage")).to_be_visible()
            assert_non_research_chrome("solve")

            page.locator("#new-investigation-btn").click()
            expect(page.locator("#investigation-setup")).to_be_visible()
            assert_non_research_chrome("investigate")

            page.locator("#new-explore-btn").click()
            expect(page.locator("#explore-session-stage")).to_be_visible()
            assert_non_research_chrome("explore")

            # Return to Research -> Canvas toggle visible, drawer closed-by-default, status & workspace pill restored.
            _open_new_research(page)
            expect(shell).to_have_attribute("data-session-mode", "research")
            expect(shell).to_have_attribute("data-canvas-open", "false")
            expect(page.locator("#canvas-toggle")).to_be_visible()
            expect(page.locator("#stream-status-pill")).to_be_visible()
            expect(page.locator("#pipeline-bar")).to_be_hidden()
            expect(ws_pill).to_be_visible()
            expect(ws_pill).to_have_text("GaugePaper")

            # 6 & 7. Settings > Agents & Models + Settings > Advanced.
            page.locator("#settings-btn").click()
            expect(page.locator("#settings-dialog")).to_be_visible()
            page.locator("#settings-tab-subagents").click()
            expect(page.locator("#agent-model-orchestrator")).to_be_visible()
            expect(page.locator("#agent-model-full_verifier")).to_be_visible()
            expect(page.locator("#agent-model-strategist")).to_be_visible()
            adv_workers = page.locator(".subagents-advanced-workers")
            expect(adv_workers).to_be_visible()
            expect(adv_workers).not_to_have_attribute("open", "")
            expect(adv_workers.locator("summary")).to_have_text("Advanced worker overrides")
            expect(page.locator("#agent-model-compute_worker")).to_be_hidden()
            adv_workers.locator("summary").click()
            expect(adv_workers).to_have_attribute("open", "")
            expect(page.locator("#agent-model-compute_worker")).to_be_visible()

            page.locator("#settings-tab-advanced").click()
            connect_adv = page.locator("#connect-advanced")
            expect(connect_adv).to_be_visible()
            expect(connect_adv).not_to_have_attribute("open", "")
            page.locator("#settings-close-btn").click()
            expect(page.locator("#settings-dialog")).to_be_hidden()

            # 8. Projects / Sources: legacy tabs removed, Search History hidden when empty.
            expect(page.locator("#project-tab-question")).to_have_count(0)
            expect(page.locator("#project-tab-open-questions")).to_have_count(0)
            expect(page.locator("#project-tab-validation")).to_have_count(0)

            page.keyboard.press("Control+Backslash")
            expect(shell).to_have_attribute("data-canvas-open", "true")
            page.locator("#tab-sources").click()
            expect(page.locator("#panel-sources")).to_be_visible()
            expect(page.locator("#session-literature")).to_be_hidden()
            page.keyboard.press("Control+Backslash")
            expect(shell).to_have_attribute("data-canvas-open", "false")

            # 9. Light & Dark themes + 1920x1000 / 1440x900 / 1280x820 overflow checks.
            for width, height in [(1920, 1000), (1440, 900), (1280, 820)]:
                page.set_viewport_size({"width": width, "height": height})
                for theme in ("light", "dark"):
                    cur = page.locator("html").get_attribute("data-theme")
                    if cur != theme:
                        page.locator("#theme-toggle").click()
                    expect(page.locator("html")).to_have_attribute("data-theme", theme)
                    _assert_no_horizontal_overflow(page, f"{theme} {width}x{height}")

            # 10. Carbon-audit regressions: Projects -> Explore / Solve must clear data-project-overview,
            #     and switching out of Research while focused inside Canvas must not focus hidden #canvas-toggle.
            page.locator("#projects-open-btn").click()
            expect(shell).to_have_attribute("data-project-overview", "true")
            page.locator("#new-explore-btn").click()
            expect(shell).not_to_have_attribute("data-project-overview", "true")
            expect(page.locator("#projects-open-btn")).to_have_text("Projects")
            expect(page.locator("#explore-session-stage")).to_be_visible()
            exp_box = page.locator("#explore-session-stage").bounding_box()
            assert exp_box and exp_box["width"] > 200 and exp_box["height"] > 100, f"Explore hidden/collapsed: {exp_box}"

            page.locator("#projects-open-btn").click()
            expect(shell).to_have_attribute("data-project-overview", "true")
            page.locator("#new-solve-btn").click()
            expect(shell).not_to_have_attribute("data-project-overview", "true")
            expect(page.locator("#projects-open-btn")).to_have_text("Projects")
            expect(page.locator("#solve-session-stage")).to_be_visible()
            sol_box = page.locator("#solve-session-stage").bounding_box()
            assert sol_box and sol_box["width"] > 200 and sol_box["height"] > 100, f"Solve hidden/collapsed: {sol_box}"

            _open_new_research(page)
            expect(shell).to_have_attribute("data-session-mode", "research")
            expect(page.locator("#canvas-toggle")).to_be_visible()
            page.keyboard.press("Control+Backslash")
            expect(shell).to_have_attribute("data-canvas-open", "true")
            page.locator("#tab-latex").focus()
            page.locator("#new-explore-btn").click()
            expect(shell).to_have_attribute("data-session-mode", "explore")
            active_id = page.evaluate("() => document.activeElement?.id || ''")
            assert active_id != "canvas-toggle", "Focus must not land on hidden #canvas-toggle"
            assert not page.evaluate("() => Boolean(document.getElementById('canvas-drawer')?.contains(document.activeElement))")

            assert not errors, f"Unexpected pageerror(s): {errors}"

        # 8b. Separate no-workspace server instance: .formal-library starts hidden.
        no_ws_data = root / "no-ws-data"
        with _open_server(browser, binary, no_ws_data, workspace_dir=None, viewport=(1280, 820), before_navigate=_mock_models) as no_ws_page:
            no_ws_errors = []
            no_ws_page.on("pageerror", lambda err: no_ws_errors.append(str(err)))
            expect(no_ws_page.locator("#active-workspace-pill")).to_be_hidden()
            no_ws_page.keyboard.press("Control+Backslash")
            expect(no_ws_page.locator("#app-shell")).to_have_attribute("data-canvas-open", "true")
            no_ws_page.locator("#tab-sources").click()
            expect(no_ws_page.locator("#panel-sources")).to_be_visible()
            expect(no_ws_page.locator(".formal-library")).to_be_hidden()
            expect(no_ws_page.locator("#session-literature")).to_be_hidden()
            assert not no_ws_errors, f"Unexpected no-ws pageerror(s): {no_ws_errors}"

    print("Pkg5a shell simplification, mode chrome, workspace pill, and layout checks passed")
