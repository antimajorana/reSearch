"""Live headless Chromium regression suite for qa-fix-5-explore (QA-05, 45, 46, 47, 51, 56, 58, 59)."""

import argparse
import base64
import json
from pathlib import Path
import tempfile

from playwright.sync_api import expect, sync_playwright
from recovery_example_browser import open_install


def _mock_models(page):
    page.route(
        "**/api/models*",
        lambda r: r.fulfill(
            json={
                "providers": [
                    {
                        "id": "openai",
                        "label": "OpenAI",
                        "route": "api",
                        "models": [
                            {"id": "gpt-6.2-exp", "label": "GPT-6.2 Explore", "default": True}
                        ],
                    }
                ]
            }
        ),
    )


def _set_theme(page, theme):
    page.evaluate(
        """(t) => {
          document.documentElement.classList.add('theme-switching');
          document.documentElement.setAttribute('data-theme', t);
          void document.documentElement.offsetWidth;
          document.documentElement.classList.remove('theme-switching');
        }""",
        theme,
    )


def _assert_probes(page, container_sel, label):
    result = page.evaluate(
        """(sel) => {
          const root = document.querySelector(sel);
          if (!root) return { missing: true };
          const unnamed = [];
          const rawCheckboxes = [];
          const tinyButtons = [];
          const clipped = [];
          for (const el of root.querySelectorAll('button, summary, input, select, textarea, [role="button"], [role="tab"]')) {
            if (el.closest('[hidden]') || el.hidden) continue;
            const det = el.closest('details');
            if (det && !det.open && el.tagName !== 'SUMMARY') continue;
            const st = getComputedStyle(el);
            if (st.display === 'none' || st.visibility === 'hidden') continue;
            const r = el.getBoundingClientRect();
            if (r.width === 0 || r.height === 0) continue;
            const aria = (el.getAttribute('aria-label') || '').trim();
            const wrap = el.closest('label') ? (el.closest('label').textContent || '').trim() : '';
            const txt = (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT') ? '' : (el.textContent || '').trim();
            if (!(aria || wrap || txt || (el.getAttribute('title') || '').trim())) {
              unnamed.push(`${el.tagName}.${el.className}`);
            }
            if (el.tagName === 'INPUT' && el.type === 'checkbox') {
              if (st.appearance !== 'none' && st.webkitAppearance !== 'none') rawCheckboxes.push(el.className || 'checkbox');
            }
            if ((el.tagName === 'BUTTON' || el.getAttribute('role') === 'tab' || (el.tagName === 'INPUT' && el.type !== 'checkbox') || el.tagName === 'TEXTAREA')
                && !el.classList.contains('gv-zoom-btn') && !el.classList.contains('line-cite') && r.height < 27.5) {
              tinyButtons.push({ text: txt.slice(0, 40) || el.tagName, h: r.height });
            }
          }
          for (const el of root.querySelectorAll('.idea-card-title, .idea-candidate-title, .idea-map-node-label')) {
            if (el.closest('[hidden]') || el.hidden) continue;
            const r = el.getBoundingClientRect();
            if (r.width > 0 && r.height > 0 && el.scrollWidth > el.clientWidth + 2) {
              clipped.push({ cls: el.className, sw: el.scrollWidth, cw: el.clientWidth });
            }
          }
          return {
            unnamed,
            rawCheckboxes,
            tinyButtons,
            clipped,
            stageOverflow: root.scrollWidth > root.clientWidth + 2,
            docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 2,
          };
        }""",
        container_sel,
    )
    assert not result.get("missing"), f"Missing {container_sel} in {label}"
    assert not result["unnamed"], f"Unnamed controls in {label}: {result['unnamed']}"
    assert not result["rawCheckboxes"], f"Raw checkboxes in {label}: {result['rawCheckboxes']}"
    assert not result["tinyButtons"], f"Buttons < 28px in {label}: {result['tinyButtons']}"
    assert not result["clipped"], f"Clipped titles in {label}: {result['clipped']}"
    assert not result["stageOverflow"], f"Stage horizontal overflow in {label}"
    assert not result["docOverflow"], f"Document horizontal overflow in {label}"


def _rich_explore_view():
    wrapped = (
        "\\begin{conjecture}[Spectral flow]\\label{conj:flow}\n"
        "For $d = 2$ crystals, edge-mode flow satisfies $b_n \\sim \\alpha n$.\n"
        "\\end{conjecture}"
    )
    return {
        "offline": True,
        "next_stage": "sharpen",
        "preset": "thorough",
        "statement": {"rev": 1, "text": wrapped},
        "stages": [
            {"id": "idea", "label": "Idea", "stored_state": "finished", "run_state": "done", "run_state_label": "Done"},
            {"id": "sharpen", "label": "Sharpen", "stored_state": "idle", "run_state": None, "run_state_label": "Idle"},
            {"id": "search", "label": "Search", "stored_state": "offline", "run_state": None, "run_state_label": "Offline"},
        ],
        "run_bar": {
            "state": "idle",
            "label": "Not started",
            "action": "continue",
            "stage": "sharpen",
            "preset_label": "Thorough",
            "queries_used": 0,
            "queries_max": 36,
            "papers_read": 0,
            "papers_max": 12,
            "modelCallsUsed": 0,
            "modelCallsMax": 55,
        },
        "budget": {
            "preset_label": "Thorough",
            "queries_used": 0,
            "max_queries": 36,
            "papers_fetched": 0,
            "max_papers": 12,
            "model_calls": {"used": 0, "cap": 55},
        },
        "empty_state": {
            "code": "offline_library_only",
            "message": "Offline: showing library matches only; nothing was searched",
        },
        "candidates": [
            {
                "key": "arxiv:2501.01234",
                "title": "Spectral Flow Diagnostics in Two-Dimensional Lattices",
                "authors": ["A. Researcher"],
                "year": 2025,
                "abstract_text": "We compute spectral flow under twisted boundary conditions.",
                "read_status": "unavailable",
                "read_badge": "unavailable",
            }
        ],
        "papers": [
            {"key": "arxiv:2501.01234", "status": "unavailable", "row_state": "unavailable"},
        ],
        "where_i_looked": {
            "scope_summary": "Perspectives answered: exact (2 hits), other names (1 hit).",
            "providers": [],
            "queries": [],
            "not_searched": ["Books and monographs"],
            "round2": {
                "eligible": True,
                "status": "idle",
                "preset_label": "Thorough",
                "thin_statements": [
                    {"target_kind": "node", "target_id": "k-1", "label": "Boundary flow", "summary": "Needs extra check"}
                ],
            },
        },
        "map": {
            "nodes": [{"id": "k-1", "kind": "known_result", "label": "Boundary flow", "papers": ["arxiv:2501.01234"]}],
            "edges": [],
            "legend": [],
        },
        "directions": [],
        "conversation": [
            {"role": "user", "text": "Summarize spectral flow scaling."},
            {"role": "assistant", "text": "The bound appears at [arxiv:2501.01234: L1-2] and [arxiv:2502.09999: L9]."},
        ],
        "chat_citations": [
            {
                "turn_seq": 4,
                "matched_count": 1,
                "unread_count": 1,
                "citations": [
                    {
                        "raw": "[arxiv:2501.01234: L1-2]",
                        "paper_ref": "arxiv:2501.01234",
                        "paper_key": "arxiv:2501.01234",
                        "source_id": "src-1",
                        "path": "src-1/main.tex",
                        "start_line": 1,
                        "end_line": 2,
                        "matched": True,
                        "status": "matched",
                    },
                    {
                        "raw": "[arxiv:2502.09999: L9]",
                        "paper_ref": "arxiv:2502.09999",
                        "start_line": 9,
                        "end_line": 9,
                        "matched": False,
                        "status": "unread",
                    },
                ],
            }
        ],
    }


def check_slice5_explore(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-qa5-") as temp:
        root = Path(temp)
        (root / "paper").mkdir()
        sample_tex = root / "paper" / "attached.tex"
        sample_tex.write_text("\\section{Spectral Flow}\nLine two.\n", encoding="utf-8")

        with open_install(browser, binary, root, before_navigate=_mock_models) as page:
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            page.set_viewport_size({"width": 1440, "height": 900})
            page.evaluate("() => window.localStorage.setItem('re-search-explore-enabled', '1')")

            # 1. Real offline Explore session creation verifies backend QA-05 + QA-47 before mocking rich view.
            real_sid = page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              const s = await api.createSession({
                mode: 'explore',
                text: '\\\\begin{conjecture}[Demo]\\\\label{c:1}\\nCheck $b_n \\\\sim \\\\alpha n$.\\n\\\\end{conjecture}',
                offline: true
              });
              return s.id || s.session?.id;
            }""")
            page.reload()
            page.locator("#session-list .session-item").filter(has=page.locator('[data-mode-tag="explore"]')).first.click()

            exp_stage = page.locator("#explore-session-stage")
            expect(exp_stage.locator('[data-idea-shell="true"]')).to_be_visible()
            search_pill = exp_stage.locator('[data-stage-id="search"]')
            expect(search_pill).to_have_attribute("data-stage-state", "offline")
            expect(search_pill).to_contain_text("Offline")
            expect(search_pill).not_to_contain_text("Done")
            expect(exp_stage.locator('[data-action="start-next-stage"]')).to_be_visible()
            expect(exp_stage.locator('[data-action="start-next-stage"]')).to_have_text("Start Sharpen")
            expect(exp_stage.locator(".idea-verbatim-text .katex").first).to_be_visible()
            expect(exp_stage.locator(".idea-verbatim-text")).not_to_contain_text("\\begin{conjecture}")

            # 2. Intercept rich fixture + action routes to verify every interactive flow end-to-end.
            rich_view = _rich_explore_view()
            recorded = {"continue": [], "messages": [], "export": [], "writeup": [], "cited": [], "round2": [], "more": [], "read": []}

            def route_session(route):
                resp = route.fetch()
                data = resp.json()
                data["idea"] = rich_view
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{real_sid}", route_session)
            page.route(f"**/api/sessions/{real_sid}/idea/continue", lambda r: (recorded["continue"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "idea": rich_view})))
            page.route(f"**/api/sessions/{real_sid}/messages", lambda r: (recorded["messages"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "reply": "Checked [arxiv:2501.01234: L1-2]."})))
            page.route(f"**/api/sessions/{real_sid}/idea/export*", lambda r: (recorded["export"].append((r.request.url, r.request.headers.get("x-research-token", ""))), r.fulfill(body='{"ok":true}', headers={"Content-Type": "application/json", "Content-Disposition": 'attachment; filename="demo.json"'})))
            page.route(f"**/api/sessions/{real_sid}/writeup*", lambda r: (recorded["writeup"].append(r.request.url), r.fulfill(body="% tex", headers={"Content-Type": "text/plain", "Content-Disposition": 'attachment; filename="demo.tex"'})))
            page.route(f"**/api/sessions/{real_sid}/idea/cited-since", lambda r: (recorded["cited"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "idea": rich_view})))
            page.route(f"**/api/sessions/{real_sid}/idea/round2", lambda r: (recorded["round2"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "idea": rich_view})))
            page.route(f"**/api/sessions/{real_sid}/idea/more", lambda r: (recorded["more"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "idea": rich_view})))
            page.route(f"**/api/sessions/{real_sid}/idea/read", lambda r: (recorded["read"].append(r.request.post_data_json), r.fulfill(json={"ok": True, "idea": rich_view})))

            page.reload()
            page.locator("#session-list .session-item").filter(has=page.locator('[data-mode-tag="explore"]')).first.click()
            expect(exp_stage.locator('[data-action="start-next-stage"]')).to_be_visible()

            # Launch Sharpen from idle Start button.
            exp_stage.locator('[data-action="start-next-stage"]').click()
            expect(exp_stage.locator('[data-idea-shell="true"]')).to_be_visible()
            assert len(recorded["continue"]) >= 1, "Start Sharpen must call /idea/continue"

            # Export JSON / BibTeX / Write-up with header token.
            exp_stage.locator('[data-action="export-idea-json"]').click()
            expect(exp_stage.locator('[data-testid="idea-export-status"]')).to_contain_text("Saved")
            exp_stage.locator('[data-action="export-idea-bib"]').click()
            exp_stage.locator('[data-action="download-writeup"]').click()
            expect(exp_stage.locator('[data-testid="writeup-status"]')).to_contain_text("Saved")
            assert any("format=json" in u and tok for u, tok in recorded["export"]), recorded["export"]
            assert any("format=bib" in u and tok for u, tok in recorded["export"]), recorded["export"]
            assert len(recorded["writeup"]) >= 1

            # Cited-since, Round 2, Search more about this node.
            exp_stage.locator('[data-action="cited-since"]').first.click()
            exp_stage.locator('[data-action="run-round2"]').click()
            exp_stage.locator('[data-action="search-more-node"]').click()
            assert len(recorded["cited"]) >= 1
            assert len(recorded["round2"]) >= 1
            assert any(p.get("node_id") == "k-1" for p in recorded["more"]), recorded["more"]

            # Attach PDF via hidden file input -> posts base64 to /idea/read.
            with page.expect_file_chooser() as fc_info:
                exp_stage.locator('[data-action="attach-pdf"]').first.click()
            fc_info.value.set_files(str(sample_tex))
            page.wait_for_timeout(200)
            assert len(recorded["read"]) >= 1, "Attach PDF must post to /idea/read"
            ap = recorded["read"][-1]["attach_pdf"]
            assert ap["paper_key"] == "arxiv:2501.01234"
            assert ap["file_name"] == "attached.tex"
            assert base64.b64decode(ap["bytes_base64"]).startswith(b"\\section{Spectral Flow}")

            # Explore view probes + hidden shell chrome checks.
            expect(page.locator("#stream-status-pill")).to_be_hidden()
            expect(page.locator("#canvas-toggle")).to_be_hidden()
            expect(page.locator("#canvas-drawer")).to_be_hidden()
            exp_text = exp_stage.inner_text()
            for forbidden in ("other_names", "special_case", "max_turns", "known_result", "not_relevant", "verified"):
                assert forbidden not in exp_text.lower(), f"Forbidden token {forbidden!r} in Explore text"

            for w, h in ((1280, 800), (1440, 900), (1920, 1000)):
                page.set_viewport_size({"width": w, "height": h})
                _set_theme(page, "light")
                _assert_probes(page, "#explore-session-stage", f"Explore {w}x{h} light")
                _set_theme(page, "dark")
                _assert_probes(page, "#explore-session-stage", f"Explore {w}x{h} dark")

            # 3. Conversation view toggle, citations, composer submit, and Light/Dark probes.
            page.set_viewport_size({"width": 1440, "height": 900})
            _set_theme(page, "light")
            exp_stage.locator('[data-explore-view="conversation"]').click()
            expect(exp_stage.locator('[data-idea-section="conversation"]')).to_be_visible()
            expect(exp_stage.locator('.idea-chat-inline-matched').first).to_be_visible()
            expect(exp_stage.locator('[data-chat-cite-status="matched"]').first).to_be_visible()
            expect(exp_stage.locator('[data-chat-cite-status="unread"]').first).to_be_visible()

            exp_stage.locator('[data-idea-chat-input="true"]').fill("Explain the boundary scaling.")
            exp_stage.locator('[data-action="send-explore-message"]').click()
            expect(exp_stage.locator('[data-idea-chat-list="true"]')).to_contain_text("Checked [arxiv:2501.01234: L1-2].")
            assert len(recorded["messages"]) >= 1
            assert recorded["messages"][-1]["prompt"] == "Explain the boundary scaling."
            _assert_probes(page, "#explore-session-stage", "Conversation 1440 light")
            _set_theme(page, "dark")
            _assert_probes(page, "#explore-session-stage", "Conversation 1440 dark")

            assert not errors, f"Page errors: {errors}"
            print("qa-fix-5-explore live Chromium journey passed")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=Path("target/debug/re-search"))
    args = cli.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            check_slice5_explore(browser, args.binary.resolve())
        finally:
            browser.close()


if __name__ == "__main__":
    main()
