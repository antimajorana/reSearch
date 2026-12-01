"""Live headless Chromium regression suite for qa-fix-1-shell (Slice 1)."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import expect, sync_playwright


@contextmanager
def _open_server(browser, binary, data_dir, viewport=(1440, 900), before_navigate=None):
    cmd = [
        str(binary), "ui", "--data-dir", str(data_dir),
        "--port", "0", "--no-open", "true", "--print-url-json", "true",
        "--agy", str(data_dir.parent / "unavailable-agy.exe"),
        "--claude", str(data_dir.parent / "unavailable-claude.exe"),
        "--api-base", "http://127.0.0.1:9",
    ]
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
                    },
                    {
                        "id": "gpt-5.1-astra",
                        "base_id": "gpt-5.1-astra",
                        "label": "Astra 5.1",
                        "family": "astra",
                        "version": "5.1",
                        "is_latest": False,
                        "default": False,
                        "default_effort": "",
                        "efforts": [{"id": "", "label": "Default"}],
                    },
                ],
            }
        ]
    }
    page.route("**/api/models*", lambda route: route.fulfill(json=payload))


def _probe_controls(page, root_selector, label):
    issues = page.evaluate("""(sel) => {
      const root = document.querySelector(sel);
      if (!root) return [`missing root ${sel}`];
      const bad = [];
      const ctrls = root.querySelectorAll('button, input:not([type="hidden"]):not([type="file"]):not([type="checkbox"]), select, textarea');
      for (const el of ctrls) {
        const st = getComputedStyle(el);
        const r = el.getBoundingClientRect();
        if (st.display === 'none' || st.visibility === 'hidden' || r.width === 0 || r.height === 0) continue;
        if (r.height < 27.5) bad.push(`height ${r.height.toFixed(1)}px on ${el.tagName}#${el.id}.${el.className}`);
        const lbl = (el.getAttribute('aria-label') || el.getAttribute('aria-labelledby') || '').trim();
        const text = (el.textContent || '').trim();
        const wrapLabel = el.closest('label') ? el.closest('label').textContent.trim() : '';
        const forLabel = el.id ? (document.querySelector(`label[for="${CSS.escape(el.id)}"]`)?.textContent || '').trim() : '';
        if (!lbl && !text && !wrapLabel && !forLabel) {
          bad.push(`unnamed control ${el.tagName}#${el.id}.${el.className}`);
        }
      }
      if (document.documentElement.scrollWidth > document.documentElement.clientWidth + 2) {
        bad.push(`horizontal overflow ${document.documentElement.scrollWidth} > ${document.documentElement.clientWidth}`);
      }
      return bad;
    }""", root_selector)
    assert not issues, f"{label} probe issues: {issues}"


def _set_theme(page, theme):
    if page.locator("html").get_attribute("data-theme") != theme:
        page.locator("#theme-toggle").click()
    expect(page.locator("html")).to_have_attribute("data-theme", theme)


def check_qa_slice1(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-qa1-") as temp:
        data_dir = Path(temp) / "data"
        with _open_server(browser, binary, data_dir, viewport=(1440, 900), before_navigate=_mock_models) as page:
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            shell = page.locator("#app-shell")
            expect(page.locator("#composer-input")).to_be_visible()

            # Seed two Research sessions + a saved lesson pointing to the first session.
            seeded = page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              const s1 = await api.createSession({ title: 'Chern Number Study' });
              const s2 = await api.createSession({ title: 'Second Research Session' });
              const tok = api.getCsrfToken();
              const resp = await fetch('/api/lessons/notes', {
                method: 'POST',
                credentials: 'same-origin',
                headers: { 'Content-Type': 'application/json', 'X-ReSearch-Token': tok },
                body: JSON.stringify({
                  text: 'Keep gauge conventions explicit.',
                  scope: { kind: 'mode_field', mode: 'solve', field: 'qft' },
                  from: { session: s1.id, mode: 'solve', id: 'e-1' },
                  model_summary: false,
                }),
              });
              if (!resp.ok) throw new Error(`lesson create failed: ${resp.status}`);
              return { s1: s1.id, s2: s2.id };
            }""")
            page.reload()
            expect(page.locator(f'.session-item[data-session-id="{seeded["s1"]}"]')).to_be_visible()
            expect(page.locator(f'.session-item[data-session-id="{seeded["s2"]}"]')).to_be_visible()

            # Select s2 so we can verify Lessons origin click navigates to s1.
            page.locator(f'.session-item[data-session-id="{seeded["s2"]}"]').click()
            expect(page.locator("#active-session-title")).to_have_text("Second Research Session")

            # QA-01 & QA-10: Projects overview blocks postMessage select-tab & hides rename btn + usage line.
            page.evaluate("""() => {
              const u = document.getElementById('session-usage-line');
              if (u) { u.textContent = '2 calls'; u.hidden = false; }
            }""")
            page.locator("#projects-open-btn").click()
            expect(shell).to_have_attribute("data-project-overview", "true")
            expect(page.locator("#topbar-title-rename-btn")).to_be_hidden()
            expect(page.locator("#session-usage-line")).to_be_hidden()
            page.evaluate("() => window.postMessage({ type: 're-search:select-tab', tab: 'tab-sources' }, window.location.origin)")
            expect(shell).to_have_attribute("data-canvas-open", "false")
            page.locator("#projects-open-btn").click()
            expect(shell).not_to_have_attribute("data-project-overview", "true")

            # QA-08: Rename modal focus restoration (both from topbar menu item and title rename button).
            page.locator("#topbar-session-menu-btn").click()
            page.locator("#topbar-rename-btn").click()
            expect(page.locator("#rename-session-dialog")).to_be_visible()
            page.keyboard.press("Escape")
            expect(page.locator("#rename-session-dialog")).to_be_hidden()
            assert page.evaluate("() => document.activeElement?.id") == "topbar-session-menu-btn"

            page.locator("#topbar-title-rename-btn").click()
            expect(page.locator("#rename-session-dialog")).to_be_visible()
            page.keyboard.press("Escape")
            expect(page.locator("#rename-session-dialog")).to_be_hidden()
            assert page.evaluate("() => document.activeElement?.id") == "topbar-title-rename-btn"

            # QA-09: #canvas-wide-btn enabled at 1440px, disabled with tooltip at 1180px with rail open (maxCanvas <= 520).
            page.locator("#canvas-toggle").click()
            expect(shell).to_have_attribute("data-canvas-open", "true")
            expect(page.locator("#canvas-wide-btn")).to_be_enabled()
            page.set_viewport_size({"width": 1180, "height": 800})
            expect(page.locator("#canvas-wide-btn")).to_be_visible()
            expect(page.locator("#canvas-wide-btn")).to_be_disabled()
            assert "unavailable" in (page.locator("#canvas-wide-btn").get_attribute("title") or "").lower()
            page.set_viewport_size({"width": 1440, "height": 900})
            expect(page.locator("#canvas-wide-btn")).to_be_enabled()
            if shell.get_attribute("data-canvas-open") == "true":
                page.locator("#canvas-toggle").click()

            # QA-02: Narrow rail open focuses #new-investigation-btn (not hidden #new-research-btn).
            page.set_viewport_size({"width": 740, "height": 820})
            expect(shell).to_have_attribute("data-rail-open", "false")
            page.locator("#rail-toggle").click()
            expect(shell).to_have_attribute("data-rail-open", "true")
            assert page.evaluate("() => document.activeElement?.id") == "new-investigation-btn"
            page.locator("#rail-close-btn").click()
            page.set_viewport_size({"width": 1440, "height": 900})
            if shell.get_attribute("data-rail-open") == "false":
                page.locator("#rail-toggle").click()

            # QA-04: onSessionActivated shows topbar session menu.
            page.evaluate("""(sid) => {
              document.dispatchEvent(new CustomEvent('re-search:session-activated', {
                detail: { id: sid, mode: 'explore', session: { id: sid, title: 'Activated Explore', archived: false } },
              }));
            }""", seeded["s2"])
            expect(page.locator("#topbar-session-menu")).to_be_visible()
            expect(page.locator("#topbar-title-rename-btn")).to_be_visible()
            page.locator(f'.session-item[data-session-id="{seeded["s2"]}"]').click()
            expect(page.locator("#active-session-title")).to_have_text("Second Research Session")

            # QA-11, QA-12, QA-13, QA-52 (Settings: exact 6 tabs, Guide, Models focus, Usage, Advanced -> OCR).
            page.locator("#settings-btn").click()
            expect(page.locator("#settings-dialog")).to_be_visible()
            expect(page.locator("[data-settings-tab]")).to_have_count(6)

            page.locator("#settings-tab-guide").click()
            expect(page.locator("#settings-guide-content")).to_contain_text(
                "Choose provider, model, and reasoning effort beside Send."
            )

            page.locator("#settings-tab-usage").click()
            expect(page.locator(".usage-intro")).to_be_visible()
            assert "model.attempt" not in page.locator(".usage-intro").inner_text()

            page.locator("#settings-tab-models").click()
            older_cb = page.locator("#models-show-older-toggle")
            expect(older_cb).to_be_visible()
            older_cb.focus()
            with page.expect_response(lambda r: "/api/settings/providers" in r.url and r.request.method == "PUT"):
                older_cb.check()
            assert page.evaluate("() => document.activeElement?.id") == "models-show-older-toggle"

            page.locator("#settings-tab-advanced").click()
            ocr_panel = page.locator("#ocr-settings-host .ocr-settings-panel")
            expect(ocr_panel).to_be_visible()
            for vp in [(1280, 800), (1440, 900)]:
                page.set_viewport_size({"width": vp[0], "height": vp[1]})
                for theme in ("light", "dark"):
                    page.evaluate("(t) => document.documentElement.setAttribute('data-theme', t)", theme)
                    _probe_controls(page, "#ocr-settings-host", f"OCR {theme} {vp}")
            page.evaluate("() => document.documentElement.setAttribute('data-theme', 'light')")
            page.locator("#settings-close-btn").click()
            expect(page.locator("#settings-dialog")).to_be_hidden()

            # QA-14, 15, 16, 17: Lessons native <dialog>, initial focus (B3), long-title wrap (B2), shortcuts, status, origin nav (B1).
            page.locator("#open-lessons-btn").click()
            lessons_dlg = page.locator("dialog#lessons-dialog-overlay.workbench-dialog")
            expect(lessons_dlg).to_be_visible()
            expect(lessons_dlg).to_have_attribute("open", "")
            expect(page.locator('[data-testid="lesson-origin-link"]')).to_contain_text("Chern Number Study")
            assert seeded["s1"] not in page.locator('[data-testid="lesson-origin-link"]').inner_text()
            page.wait_for_timeout(80)
            assert page.evaluate("() => Boolean(document.getElementById('lessons-dialog-overlay')?.contains(document.activeElement))"), (
                "B3: Lessons initial focus must stay inside dialog after async refresh"
            )
            assert page.evaluate("""() => {
              const p = document.querySelector('#lessons-dialog-overlay .lessons-modal-panel');
              return p ? p.scrollWidth <= p.clientWidth + 2 : false;
            }"""), "B2: Lessons modal panel must not overflow horizontally"

            # Ctrl+B / Ctrl+K blocked while Lessons <dialog> is open.
            rail_before = shell.get_attribute("data-rail-open")
            page.keyboard.press("Control+b")
            assert shell.get_attribute("data-rail-open") == rail_before
            page.keyboard.press("Control+k")
            assert page.evaluate("() => document.activeElement?.id") != "session-search"

            # Open Edit + Restore + Export and probe all 7 controls across Light/Dark & 1280/1440.
            page.locator('[data-action="toggle-restore-lessons"]').click()
            page.locator('[data-action="export-lessons"]').click()
            expect(page.locator('[data-testid="lessons-backup-json"]')).to_be_visible()
            page.locator('[data-action="edit-lesson"]').click()
            expect(page.locator('[data-testid="lesson-edit-input"]')).to_be_visible()
            for vp in [(1280, 800), (1440, 900)]:
                page.set_viewport_size({"width": vp[0], "height": vp[1]})
                for theme in ("light", "dark"):
                    page.evaluate("(t) => document.documentElement.setAttribute('data-theme', t)", theme)
                    _probe_controls(page, "#lessons-dialog-overlay", f"Lessons {theme} {vp}")
            page.evaluate("() => document.documentElement.setAttribute('data-theme', 'light')")

            # Save edit -> status message MUST survive refresh (QA-16).
            page.locator('[data-testid="lesson-edit-input"]').fill("Keep metric and gauge conventions explicit.")
            page.locator('[data-action="save-lesson-edit"]').click()
            expect(page.locator('[data-testid="lessons-status"]')).to_contain_text("Saved lesson update.")

            # Clicking origin closes Lessons modal, navigates to s1, and keeps focus on #active-session-title (B1/QA-17).
            page.locator('[data-testid="lesson-origin-link"]').click()
            expect(lessons_dlg).to_be_hidden()
            expect(page.locator("#active-session-title")).to_have_text("Chern Number Study")
            page.wait_for_timeout(80)
            assert page.evaluate("() => document.activeElement?.id") == "active-session-title", (
                "B1: async Lessons dialog close must not steal focus from #active-session-title"
            )

            # Re-open Lessons and press Escape -> closes & restores focus to #open-lessons-btn (QA-14).
            page.locator("#open-lessons-btn").click()
            expect(lessons_dlg).to_be_visible()
            page.keyboard.press("Escape")
            expect(lessons_dlg).to_be_hidden()
            assert page.evaluate("() => document.activeElement?.id") == "open-lessons-btn"

            # QA-52: Library native <dialog id="library-dialog"> with detail drawer, getSessionTitle, Escape focus, and Open session (B1/B4).
            lib_paper = {
                "paper": {"key": "arxiv:2401.00001", "title": "Topology Notes", "authors": ["Ada"], "year": 2024},
                "owned": False, "has_fulltext": False, "finding_count": 1,
            }
            lib_detail = {
                "paper": lib_paper["paper"], "source_items": [], "fulltext": [],
                "seen": [{"session_id": seeded["s2"], "role": "read"}],
                "findings": [{"role": "read", "session_id": seeded["s2"], "quote": "Key lemma."}],
            }
            page.route("**/api/library", lambda r: r.fulfill(json={"papers": [lib_paper]}))
            page.route("**/api/library/arxiv%3A2401.00001", lambda r: r.fulfill(json=lib_detail))
            more = page.locator("#rail-more-menu")
            if more.get_attribute("open") is None:
                more.locator("summary").first.click()
            page.locator("#open-library-btn").click()
            lib_dlg = page.locator("dialog#library-dialog.workbench-dialog")
            expect(lib_dlg).to_be_visible()
            expect(lib_dlg).to_have_attribute("open", "")
            expect(page.locator("#library-dialog-host .library-pane")).to_be_visible()
            page.locator("#library-dialog .library-paper-open-btn").click()
            expect(page.locator("#library-dialog .library-detail-drawer")).to_be_visible()
            expect(page.locator("#library-dialog .library-detail-seen")).to_contain_text("Second Research Session (read)")
            for vp in [(1280, 800), (1440, 900)]:
                page.set_viewport_size({"width": vp[0], "height": vp[1]})
                for theme in ("light", "dark"):
                    page.evaluate("(t) => document.documentElement.setAttribute('data-theme', t)", theme)
                    _probe_controls(page, "#library-dialog", f"Library Papers+Detail {theme} {vp}")
            page.locator("#library-dialog .library-tab-sources").click()
            expect(page.locator("#library-dialog .library-sources-panel")).to_be_visible()
            _probe_controls(page, "#library-dialog", "Library Sources")
            page.evaluate("() => document.documentElement.setAttribute('data-theme', 'light')")
            page.keyboard.press("Escape")
            expect(lib_dlg).to_be_hidden()
            assert page.evaluate("() => document.activeElement?.classList?.contains('rail-more-summary')"), (
                "Escape on Library dialog must restore focus to #rail-more-menu summary"
            )
            # Re-open and click Open session -> must navigate to s2 and keep focus on #active-session-title (B1).
            more.locator("summary").first.click()
            page.locator("#open-library-btn").click()
            expect(lib_dlg).to_be_visible()
            page.locator("#library-dialog .library-tab-papers").click()
            page.locator("#library-dialog .library-paper-open-btn").click()
            page.locator("#library-dialog .library-detail-seen button", has_text="Open session").click()
            expect(lib_dlg).to_be_hidden()
            expect(page.locator("#active-session-title")).to_have_text("Second Research Session")
            page.wait_for_timeout(80)
            assert page.evaluate("() => document.activeElement?.id") == "active-session-title", (
                "B1: async Library dialog close must not steal focus from #active-session-title"
            )
            _set_theme(page, "dark")
            _set_theme(page, "light")

            assert not errors, f"Unexpected pageerror(s): {errors}"

    print("QA Slice 1 browser checks (all 19 findings + Light/Dark 1280/1440 probes) passed")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--binary", required=True)
    args = ap.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            check_qa_slice1(browser, Path(args.binary))
        finally:
            browser.close()


if __name__ == "__main__":
    main()
