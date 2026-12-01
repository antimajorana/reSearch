"""Playwright browser verification for Package 5B Investigate simplification and visual polish."""

import json
import os
from pathlib import Path
import re
import tempfile

from playwright.sync_api import expect
from recovery_example_browser import open_install

SAMPLE_TEX = r"""\documentclass{article}
\newtheorem{lemma}{Lemma}[section]
\newtheorem{theorem}[lemma]{Theorem}
\newtheorem{definition}[lemma]{Definition}
\begin{document}
\title{Spectral Cohomology Bounds}
\section{BOUNDS}\label{sec:bounds}
\begin{definition}[Quadratic energy]\label{def:energy}
For $u \in H^1$, set $E(u) = \int |\nabla u|^2\,dx$.
\end{definition}
\begin{lemma}[Coercivity]\label{lem:coercive}
Every normalized mode satisfies $E(u) \ge \lambda_1 \|u\|_2^2$ by COHOMOLOGY.
\end{lemma}
\section{Main Spectral Bound}\label{sec:main}
\begin{theorem}[Spectral Gap Bound]\label{thm:gap}
Under Definition~\ref{def:energy}, the lowest excited COHOMOLOGY energy obeys $E(u_1) > 0$.
\end{theorem}
\begin{proof}
Apply Lemma~\ref{lem:coercive} to the orthogonal complement.
\end{proof}
\section{Unreferenced Appendix}\label{sec:app}
Auxiliary remarks not referenced by the main theorem.
\end{document}
"""


def _augment_mapview(route, open_tasks):
    if route.request.method != "GET":
        route.continue_()
        return
    resp = route.fetch()
    if resp.status != 200:
        route.fulfill(response=resp)
        return
    mv = resp.json()
    nodes = list(mv.get("nodes") or [])
    sections = [n for n in nodes if n.get("kind") == "section"]
    stmts = [n for n in nodes if n.get("kind") in ("theorem", "lemma", "definition")]
    main_id = stmts[-1]["id"] if stmts else (nodes[0]["id"] if nodes else "")
    skip_sections = []
    for idx, sec in enumerate(sections):
        is_last = idx == len(sections) - 1 and len(sections) > 1
        skip_sections.append({
            "section_tag": sec["id"],
            "label": sec.get("title") or sec.get("label") or f"Section {idx + 1}",
            "need": "unreferenced" if is_last else "statement",
            "read_minutes": 19.0 if is_last else 29.0,
            "dim": is_last,
        })
    mv["main_result_tags"] = [main_id] if main_id else []
    mv["skip_plan"] = {
        "empty": False,
        "main_result_tags": mv["main_result_tags"],
        "basis": "explicit",
        "basis_text": "by explicit cross-references",
        "statement_minutes": 58.0,
        "proof_minutes": 58.0,
        "unreferenced_minutes": 19.0,
        "sections": skip_sections,
        "summary_line": "Main statements: 58 min · Full proofs: 58 min · Unreferenced: 19 min",
    }
    mv["orient_call_cap"] = 8
    mv["orient_auto_start"] = False
    mv["tasks"] = [
        {
            "request_seq": 1,
            "task": "orient",
            "tags": [],
            "source_id": mv.get("source_id") or "src-1",
            "skeleton_seq": mv.get("skeleton_seq") or 1,
            "stored_status": "partial",
            "run_state": "paused",
            "model_calls": {"cap": 8, "used": 2, "remaining": 6},
            "saved_items": 1,
        },
        *open_tasks,
    ]
    for n in nodes:
        if open_tasks and n.get("id") in (open_tasks[-1].get("tags") or []):
            n["gist"] = "Establishes a strictly positive spectral gap from the quadratic energy definition."
    headers = dict(resp.headers)
    headers.pop("content-length", None)
    route.fulfill(status=200, headers=headers, body=json.dumps(mv))


def _set_theme(page, theme):
    page.evaluate(
        "(t) => { document.documentElement.setAttribute('data-theme', t); }",
        theme,
    )
    page.wait_for_timeout(120)


def _check_viewport_geometry(page, width, height, theme, shot_dir):
    page.set_viewport_size({"width": width, "height": height})
    _set_theme(page, theme)
    page.evaluate("() => { const p = document.getElementById('investigation-panel'); if (p) p.scrollTop = 0; }")
    page.wait_for_timeout(150)
    metrics = page.evaluate(
        """() => {
            const cols = [...document.querySelectorAll('#investigation-v3-shell .inv-col')].map((el) => ({
                cls: el.className,
                w: el.clientWidth,
                sw: el.scrollWidth,
            }));
            const singleWordRects = [];
            for (const el of document.querySelectorAll('#investigation-v3-shell .inv-node-statement, #investigation-v3-shell .inv-result-preview')) {
                const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
                let node;
                while ((node = walker.nextNode())) {
                    const idx = node.textContent.indexOf('COHOMOLOGY');
                    if (idx !== -1) {
                        const r = document.createRange();
                        r.setStart(node, idx);
                        r.setEnd(node, idx + 10);
                        singleWordRects.push(r.getClientRects().length);
                        break;
                    }
                }
            }
            const missingNames = [];
            for (const el of document.querySelectorAll('#investigation-v3-shell button, #investigation-v3-shell summary, #investigation-v3-shell input, #investigation-v3-shell select')) {
                if (el.offsetParent === null) continue;
                const name = (el.getAttribute('aria-label') || el.textContent || el.title || '').trim();
                const labelled = el.closest('label')?.textContent?.trim() || '';
                if (!name && !labelled) missingNames.push(el.outerHTML.slice(0, 80));
            }
            const rawDefaultBtns = [];
            for (const btn of document.querySelectorAll('#investigation-v3-shell .inv-v7-pin-btn, #investigation-v3-shell .inv-skip-dim-toggle, #investigation-v3-shell .inv-skip-section, #investigation-v3-shell .inv-node-action-btn, #investigation-v3-shell .inv-v8-open-btn')) {
                if (btn.offsetParent === null) continue;
                const cs = getComputedStyle(btn);
                if (cs.backgroundColor === 'rgb(239, 239, 239)' || cs.backgroundColor === 'rgb(240, 240, 240)') {
                    rawDefaultBtns.push({ text: btn.textContent.trim(), bg: cs.backgroundColor });
                }
            }
            const pill = document.querySelector('#investigation-v3-shell .inv-skip-section');
            const pLabel = pill?.querySelector('.inv-skip-section-label')?.getBoundingClientRect();
            const pTime = pill?.querySelector('.inv-skip-section-time')?.getBoundingClientRect();
            return {
                cols,
                singleWordRects,
                missingNames,
                rawDefaultBtns,
                pillText: pill ? pill.textContent.trim() : '',
                pillGap: (pLabel && pTime) ? (pTime.left - pLabel.right) : 0,
                themeBg: getComputedStyle(document.body).backgroundColor,
            };
        }"""
    )
    tag = f"{width}x{height} {theme}"
    assert len(metrics["cols"]) == 3, f"{tag}: expected 3 columns: {metrics}"
    for col in metrics["cols"]:
        assert col["w"] >= 280, f"{tag}: column narrower than 280px: {col}"
        assert col["sw"] <= col["w"] + 2, f"{tag}: horizontal overflow: {col}"
    assert metrics["singleWordRects"] and all(n == 1 for n in metrics["singleWordRects"]), (
        f"{tag}: COHOMOLOGY wrapped mid-word: {metrics['singleWordRects']}"
    )
    assert not metrics["missingNames"], f"{tag}: interactive controls missing accessible name: {metrics['missingNames']}"
    assert not metrics["rawDefaultBtns"], f"{tag}: unstyled raw browser buttons found: {metrics['rawDefaultBtns']}"
    assert "BOUNDS29" not in metrics["pillText"], f"{tag}: section label/time ran together: {metrics['pillText']!r}"
    assert metrics["pillGap"] >= 4.0, f"{tag}: insufficient visual gap in section pill: {metrics['pillGap']}"

    for menu_tid in ("inv-export-menu", "inv-orient-options-menu"):
        menu_loc = page.locator(f"#investigation-v3-shell [data-testid='{menu_tid}']")
        menu_loc.locator("summary").click()
        pop_metrics = page.evaluate(
            """(tid) => {
                const menu = document.querySelector(`#investigation-v3-shell [data-testid="${tid}"]`);
                const pop = menu ? menu.querySelector('.inv-toolbar-menu-popover') : null;
                const panel = document.getElementById('investigation-panel');
                const r = pop ? pop.getBoundingClientRect() : null;
                return {
                    open: Boolean(menu && menu.open),
                    left: r ? r.left : -1,
                    right: r ? r.right : 99999,
                    width: r ? r.width : 0,
                    vw: window.innerWidth,
                    panelSw: panel ? panel.scrollWidth : 0,
                    panelCw: panel ? panel.clientWidth : 0,
                };
            }""",
            menu_tid,
        )
        assert pop_metrics["open"], f"{tag}: {menu_tid} failed to open"
        assert pop_metrics["left"] >= 0, f"{tag}: {menu_tid} clipped left edge: {pop_metrics}"
        assert pop_metrics["right"] <= pop_metrics["vw"] + 1, f"{tag}: {menu_tid} clipped right edge: {pop_metrics}"
        assert pop_metrics["panelSw"] <= pop_metrics["panelCw"] + 2, (
            f"{tag}: {menu_tid} caused horizontal overflow: {pop_metrics}"
        )
        page.keyboard.press("Escape")

    if shot_dir:
        out_dir = Path(shot_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        page.screenshot(path=out_dir / f"investigate-{width}x{height}-{theme}.png", animations="disabled")
    return metrics["themeBg"]


def check_pkg5b_investigate(browser, binary):
    shot_dir = os.environ.get("RESEARCH_PKG5B_SCREENSHOTS", "").strip()
    with tempfile.TemporaryDirectory(prefix="re-search-pkg5b-") as tmp:
        root = Path(tmp)
        (root / "paper").mkdir()
        tex_path = root / "paper" / "spectral_bounds.tex"
        tex_path.write_text(SAMPLE_TEX, encoding="utf-8")

        sidetalk_posts = []
        sidetalk_after_explain = []
        explain_clicked = [False]
        open_tasks = []
        task_requests = []

        def setup_routes(page):
            page.route("**/api/models*", lambda r: r.fulfill(json={"providers": [
                {"id": "openai", "label": "OpenAI", "route": "api",
                 "models": [{"id": "gpt-fixture", "label": "GPT Fixture", "default": True}]}
            ]}))

            def handle_sidetalk(route):
                if route.request.method == "POST":
                    sidetalk_posts.append(route.request.url)
                if explain_clicked[0]:
                    sidetalk_after_explain.append((route.request.method, route.request.url))
                route.continue_()

            page.route("**/sidetalk*", handle_sidetalk)
            page.route("**/investigation/mapview", lambda r: _augment_mapview(r, open_tasks))

            def handle_tasks(route):
                body = route.request.post_data_json or {}
                task_requests.append(body)
                if body.get("task") == "open":
                    open_tasks.append({
                        "request_seq": 10 + len(open_tasks),
                        "task": "open",
                        "tags": body.get("tags") or [],
                        "run_state": "done",
                        "saved_items": 1,
                        "model_calls": {"used": 1, "cap": 6},
                    })
                route.fulfill(status=202, json={"status": "running"})

            page.route("**/investigation/tasks", handle_tasks)
            page.route("**/settings/investigate*", lambda r: r.fulfill(status=200, json=r.request.post_data_json or {}))

        with open_install(browser, binary, root, before_navigate=setup_routes) as page:
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.set_viewport_size({"width": 1440, "height": 900})

            expect(page.locator("#composer-model option:checked")).to_have_text("GPT Fixture")
            page.get_by_role("button", name="Investigate", exact=True).click()
            expect(page.locator("#investigation-setup")).to_be_visible()
            page.locator("#investigation-file").set_input_files(str(tex_path))
            page.locator("#investigation-setup button[type='submit']").click()

            shell = page.locator("#investigation-v3-shell")
            expect(shell).to_be_visible(timeout=15000)
            expect(shell.locator(".inv-node-statement .katex").first).to_be_visible()

            # 1. No internal n-... / m-... node ids visible anywhere in Investigate shell.
            shell_text = shell.inner_text()
            assert not re.search(r"\b[nm]-[A-Za-z0-9_-]{3,}\b", shell_text), f"Internal node id leaked: {shell_text}"
            expect(shell.locator(".ui-node-card-tag")).to_have_count(0)
            expect(shell.locator(".inv-result-tag")).to_have_count(0)

            # 2. Single Next steps hand-off row (zero duplicates in upper node toolbar).
            expect(shell.locator('.inv-node-actions [data-action="derive_solve"]')).to_have_count(0)
            expect(shell.locator('.inv-node-actions [data-action="extend_explore"]')).to_have_count(0)
            handoff = shell.locator(".inv-node-handoff-slot")
            expect(handoff).to_contain_text("Next steps")
            expect(shell.get_by_role("button", name="Derive in Solve", exact=True)).to_have_count(1)
            expect(shell.get_by_role("button", name="Has this been extended?", exact=True)).to_have_count(1)
            expect(shell.get_by_role("button", name="Search wider in Explore", exact=True)).to_have_count(1)

            # 6. Rendered TeX statements by default + Show raw TeX toggle.
            shell.locator(".inv-result-item").filter(has_text="Spectral Gap Bound").click()
            expect(shell.locator(".ui-node-card-title")).to_contain_text("Spectral Gap Bound")
            stmt = shell.locator(".inv-node-statement")
            expect(stmt).to_be_visible()
            expect(stmt.locator(".katex").first).to_be_visible()
            assert r"\begin{theorem}" not in stmt.inner_text()
            assert r"\end{theorem}" not in stmt.inner_text()
            raw_toggle = shell.locator('[data-action="toggle-raw-tex"]')
            expect(raw_toggle).to_have_text("Show raw TeX")
            raw_toggle.click()
            raw_pre = shell.locator(".inv-node-raw-tex")
            expect(raw_pre).to_be_visible()
            expect(raw_pre).to_contain_text(r"\begin{theorem}")
            expect(raw_toggle).to_have_attribute("aria-pressed", "true")
            raw_toggle.click()
            expect(raw_pre).to_be_hidden()
            expect(stmt).to_be_visible()

            # 4. Export ▾ and Orient options ▾ disclosures, Escape focus, persistence across node selection, and #investigation-status hidden.
            expect(shell.locator(".inv-v7-orient-runbar")).to_be_visible()
            expect(page.locator("#investigation-status")).to_be_hidden()

            export_menu = shell.locator('[data-testid="inv-export-menu"]')
            expect(export_menu).to_be_visible()
            export_summary = export_menu.locator("summary")
            export_summary.click()
            expect(export_menu).to_have_attribute("open", "")
            expect(export_menu.locator('[data-testid="writeup-btn-bar"]')).to_be_visible()
            expect(export_menu.locator('[data-action="export-rsmap"]')).to_be_visible()
            expect(export_menu.locator('[data-action="export-html"]')).to_be_visible()
            expect(export_menu.locator('[data-action="import-rsmap"]')).to_be_visible()
            export_menu.locator('[data-action="export-rsmap"]').focus()
            page.keyboard.press("Escape")
            expect(export_menu).not_to_have_attribute("open", "")
            expect(export_summary).to_be_focused()

            orient_menu = shell.locator('[data-testid="inv-orient-options-menu"]')
            orient_summary = orient_menu.locator("summary")
            orient_summary.click()
            expect(orient_menu).to_have_attribute("open", "")
            expect(orient_menu.locator('[data-setting="orient_auto_start"]')).to_be_visible()
            expect(orient_menu.locator('[data-setting="orient_call_cap"]')).to_be_visible()
            orient_menu.locator('[data-setting="orient_auto_start"]').focus()
            page.keyboard.press("Escape")
            expect(orient_menu).not_to_have_attribute("open", "")
            expect(orient_summary).to_be_focused()

            # Select another node and verify Export ▾ + Write up remain mounted and reachable.
            shell.locator(".inv-result-item").nth(0).click()
            expect(shell.locator('[data-testid="inv-export-menu"]')).to_be_visible()
            shell.locator('[data-testid="inv-export-menu"] summary').click()
            expect(shell.locator('[data-testid="inv-export-menu"] [data-testid="writeup-btn-bar"]')).to_be_visible()
            shell.locator('[data-testid="inv-export-menu"] summary').click()

            # Select the theorem again for Explain + screenshots.
            shell.locator(".inv-result-item").filter(has_text="Spectral Gap Bound").click()
            expect(shell.locator(".ui-node-card-title")).to_contain_text("Spectral Gap Bound")

            # 3. Inline Explain renders on the node card and never opens #canvas-drawer or #tab-sidetalk.
            explain_btn = shell.locator(".inv-v8-open-btn")
            expect(explain_btn).to_have_text("Explain this statement")
            explain_clicked[0] = True
            explain_btn.click()
            expect(shell.locator(".inv-v8-gist")).to_contain_text("strictly positive spectral gap", timeout=10000)
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "false")
            expect(page.locator("#tab-sidetalk")).to_have_attribute("aria-selected", "false")
            assert sidetalk_posts == [], f"Explain must never POST /sidetalk: {sidetalk_posts}"
            assert sidetalk_after_explain == [], f"Explain click must never call /sidetalk: {sidetalk_after_explain}"
            assert any(req.get("task") == "open" for req in task_requests), f"Expected open task: {task_requests}"

            # 5. Layout, tokenized visual system, Light & Dark theme contrast, and screenshots at 1280/1440/1920.
            bgs = {}
            for w, h in [(1280, 800), (1440, 900), (1920, 1000)]:
                for theme in ("light", "dark"):
                    bgs[theme] = _check_viewport_geometry(page, w, h, theme, shot_dir)
            assert bgs["light"] != bgs["dark"], f"Light and Dark themes must differ: {bgs}"
            _set_theme(page, "light")

            assert not errors, f"Unexpected pageerror(s): {errors}"
            print("Package 5B Investigate cleanup, inline Explain, toolbar menus, rendered TeX, and Light/Dark layout passed")
