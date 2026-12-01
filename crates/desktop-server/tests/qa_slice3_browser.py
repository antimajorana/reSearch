"""Playwright browser regression verification for QA Slice 3 (Investigate V3 shell, entry, KaTeX, layout)."""

import argparse
import json
from pathlib import Path
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
from recovery_example_browser import open_install

SAMPLE_TEX = r"""\documentclass{article}
\newcommand{\E}{\mathbb{E}}
\newtheorem{lemma}{Lemma}[section]
\newtheorem{theorem}[lemma]{Theorem}
\begin{document}
\title{Spectral Bound for $\lambda_1$}
\section{Setup}\label{sec:setup}
\begin{lemma}[Lower bound for $\alpha$]\label{lem:alpha}
Let $\alpha > 0$ satisfy $\alpha \le \lambda_1$.
\end{lemma}
\section{Main Result}\label{sec:main}
\begin{theorem}[Gap for $\lambda_1$]\label{thm:gap}
By Lemma~\ref{lem:alpha}, the spectral gap satisfies $\lambda_1 \ge \alpha > 0$.
\end{theorem}
\end{document}
"""


def _augment_mapview(route):
    if route.request.method != "GET":
        route.continue_()
        return
    resp = route.fetch()
    if resp.status != 200:
        route.fulfill(response=resp)
        return
    mv = resp.json()
    nodes = list(mv.get("nodes") or [])
    stmts = [n for n in nodes if n.get("kind") in ("theorem", "lemma")]
    sec = next((n for n in nodes if n.get("kind") == "section"), None)
    main_id = stmts[-1]["id"] if stmts else (nodes[0]["id"] if nodes else "")
    stmt_ids = {n.get("id") for n in stmts if n.get("id")} or ({main_id} if main_id else set())
    for n in nodes:
        if n.get("id") in stmt_ids:
            n["gist"] = r"Establishes $\lambda_1 \ge \alpha > 0$ from the lemma."
            n["context_cards"] = [{
                "origin": "paper",
                "type": "prerequisite",
                "title": r"Bound on $\alpha$",
                "body": r"Uses $\alpha > 0$ from Section 1.",
                "hypotheses": [{"text": r"Assume $\alpha > 0$"}],
            }]
    mv["main_result_tags"] = [main_id] if main_id else []
    mv["skip_plan"] = {
        "empty": False,
        "main_result_tags": mv["main_result_tags"],
        "basis": "explicit",
        "basis_text": "by explicit cross-references",
        "statement_minutes": 4.0,
        "proof_minutes": 6.0,
        "sections": [{
            "section_tag": sec["id"] if sec else main_id,
            "label": sec.get("title", "Setup") if sec else "Setup",
            "need": "statement",
            "read_minutes": 4.0,
        }],
        "summary_line": "Main statements: 4 min",
    }
    mv["tasks"] = [{
        "request_seq": 1,
        "task": "orient",
        "tags": [],
        "source_id": mv.get("source_id") or "src-1",
        "skeleton_seq": mv.get("skeleton_seq") or 1,
        "stored_status": "done",
        "run_state": "done",
        "model_calls": {"cap": 8, "used": 1, "remaining": 7},
        "saved_items": 1,
    }]
    headers = dict(resp.headers)
    headers.pop("content-length", None)
    route.fulfill(status=200, headers=headers, body=json.dumps(mv))


def check_qa_slice3(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-qa3-") as tmp:
        root = Path(tmp)
        (root / "paper").mkdir()
        tex_path = root / "paper" / "spectral_qa3.tex"
        tex_path.write_text(SAMPLE_TEX, encoding="utf-8")

        models_connected = [False]

        def setup_routes(page):
            def handle_models(route):
                if models_connected[0]:
                    route.fulfill(json={"providers": [{
                        "id": "openai", "label": "OpenAI", "route": "api",
                        "models": [{"id": "gpt-qa3", "label": "GPT QA3", "default": True}],
                    }]})
                else:
                    route.fulfill(json={"providers": []})

            page.route("**/api/models*", handle_models)
            page.route("**/api/library*", lambda r: r.fulfill(json={
                "count": 1,
                "papers": [{
                    "paper": {"key": "arxiv:2501.00042", "title": "QA3 Library Unwrap Paper"},
                    "session_count": 1,
                }],
            }))
            page.route("**/investigation/mapview", _augment_mapview)

        with open_install(browser, binary, root, before_navigate=setup_routes) as page:
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.set_viewport_size({"width": 1440, "height": 900})

            page.get_by_role("button", name="Investigate", exact=True).click()
            expect(page.locator("#investigation-setup")).to_be_visible()

            # QA-26 & QA-40: Entry card unwraps PaperSummary and has #investigation-v4-entry-input.
            entry = page.locator("#investigation-v4-entry")
            expect(entry).to_be_visible(timeout=10000)
            expect(page.locator("#investigation-v4-entry-input")).to_be_visible()
            expect(entry).to_contain_text("QA3 Library Unwrap Paper", timeout=10000)

            # QA-30 (entry): live models-updated clears no-model note without reload.
            no_model = entry.locator(".inv-entry-no-model")
            expect(no_model).to_be_visible()
            models_connected[0] = True
            page.evaluate("""() => {
                document.dispatchEvent(new CustomEvent('research:models-updated', {
                    detail: { providers: [{ id: 'openai', models: [{ id: 'gpt-qa3', label: 'GPT QA3' }] }] }
                }));
            }""")
            expect(no_model).to_be_hidden()

            # Open the sample TeX paper via #investigation-setup (QA-40 keeps it visible & working).
            page.locator("#investigation-file").set_input_files(str(tex_path))
            page.locator("#investigation-setup button[type='submit']").click()

            shell = page.locator("#investigation-v3-shell")
            expect(shell).to_be_visible(timeout=15000)
            expect(shell.locator(".inv-node-statement .katex").first).to_be_visible(timeout=10000)

            # QA-41: deduplicated skip bar + "Orient (1 reading)" singular.
            expect(shell.locator(".inv-skip-strip")).to_be_visible()
            expect(shell.locator(".inv-wm-skip-bar")).to_be_hidden()
            expect(shell.locator(".inv-v7-orient-runbar")).to_contain_text("Orient (1 reading)")

            # QA-25: approval banner remains visible even when Orient RunBar is active.
            page.evaluate("""() => {
                const st = document.getElementById('investigation-status');
                if (st) { st.hidden = false; st.dataset.approval = 'true'; st.textContent = 'Review in Conversation'; }
            }""")
            expect(page.locator("#investigation-status")).to_be_visible()
            page.evaluate("""() => {
                const st = document.getElementById('investigation-status');
                if (st) { st.dataset.approval = ''; }
            }""")
            expect(page.locator("#investigation-status")).to_be_hidden()

            # QA-32: KaTeX renders in node card title, relation btn, Block B gist, and context card.
            expect(shell.locator(".ui-node-card-title .katex").first).to_be_visible()
            expect(shell.locator(".inv-v8-gist .katex").first).to_be_visible()
            expect(shell.locator(".inv-ctx-card-title .katex").first).to_be_visible()

            # QA-36: Focused argument aria-pressed flips false in Results mode.
            focus_btn = shell.locator('[data-testid="inv-shell-toolbar"]').get_by_role("button", name="Focused argument")
            shell.locator('[data-wm-mode="results"]').click()
            expect(focus_btn).to_have_attribute("aria-pressed", "false")
            shell.locator('[data-wm-mode="focused"]').click()
            expect(focus_btn).to_have_attribute("aria-pressed", "true")

            # QA-38: Write-up format & checkbox inside Export ▾ persist across node selection.
            shell.locator('[data-testid="inv-export-menu"] summary').click()
            shell.locator('[data-testid="writeup-format"]').select_option("md")
            shell.locator('[data-testid="writeup-inline-marks"]').uncheck()
            shell.locator('[data-testid="inv-export-menu"] summary').click()

            # QA-29: neighbour click keeps breadcrumb + Back, and Back returns cleanly.
            expect(shell.locator(".inv-wm-rel-btn").first).to_be_visible()
            expect(shell.locator(".inv-wm-rel-btn .katex").first).to_be_visible()
            shell.locator(".inv-wm-rel-btn").first.click()
            back_btn = shell.locator('[data-wm-action="back"]')
            expect(back_btn).to_be_visible()
            expect(shell.locator(".inv-wm-crumb-btn .katex").first).to_be_visible()

            # Verify QA-38 persistence after node selection.
            shell.locator('[data-testid="inv-export-menu"] summary').click()
            expect(shell.locator('[data-testid="writeup-format"]')).to_have_value("md")
            expect(shell.locator('[data-testid="writeup-inline-marks"]')).not_to_be_checked()
            shell.locator('[data-testid="inv-export-menu"] summary').click()

            # QA-41: Ask replaces unedited "Regarding ...: " prefix across nodes.
            shell.locator('[data-action="ask"]').click()
            comp = page.locator("#composer-input")
            first_prefix = comp.input_value()
            assert first_prefix.startswith("Regarding "), f"Expected Regarding prefix: {first_prefix!r}"
            back_btn.click()
            expect(shell.locator('[data-wm-action="back"]')).to_have_count(0)
            shell.locator('[data-action="ask"]').click()
            second_prefix = comp.input_value()
            assert second_prefix.startswith("Regarding ") and second_prefix != first_prefix, (
                f"Expected updated prefix: {first_prefix!r} -> {second_prefix!r}"
            )

            # QA-37: Symbol lookup opens popover with excerpt and Escape closes & restores focus.
            sym_input = shell.locator(".inv-symbol-input")
            sym_btn = shell.get_by_role("button", name="Define symbol")
            sym_input.fill(r"\E")
            sym_btn.click()
            expect(shell.locator(".inv-symbol-popover")).to_be_visible()
            page.keyboard.press("Escape")
            expect(shell.locator(".inv-symbol-popover")).to_have_count(0)
            expect(sym_btn).to_be_focused()

            # QA-33 & QA-34: badge wraps inside node column (no overflow) and PDF input CSS >= 24px in Light & Dark.
            for theme in ("light", "dark"):
                page.evaluate("(t) => document.documentElement.setAttribute('data-theme', t)", theme)
                page.wait_for_timeout(100)
                geom = page.evaluate("""() => {
                    const col = document.querySelector('#investigation-v3-shell .inv-col--node');
                    const d = document.createElement('div');
                    d.className = 'pdf-toolbar';
                    const inp = document.createElement('input');
                    inp.type = 'number';
                    inp.className = 'text-input';
                    d.appendChild(inp);
                    document.body.appendChild(d);
                    const h = inp.getBoundingClientRect().height;
                    d.remove();
                    return { w: col ? col.clientWidth : 0, sw: col ? col.scrollWidth : 0, pdfInputH: h };
                }""")
                assert geom["sw"] <= geom["w"] + 2, f"{theme}: node column overflow: {geom}"
                assert geom["pdfInputH"] >= 24.0, f"{theme}: .pdf-toolbar input too short: {geom}"

            assert not errors, f"Unexpected pageerror(s): {errors}"
            print("PASS qa_slice3_browser: QA-25..41 Investigate browser checks")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    args = parser.parse_args()
    with sync_playwright() as p:
        browser = p.chromium.launch(headless=True)
        try:
            check_qa_slice3(browser, args.binary)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
