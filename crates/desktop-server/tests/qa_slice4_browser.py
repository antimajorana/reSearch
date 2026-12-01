"""Live headless Chromium regression suite for QA slice 4 (Solve flow, Setup/Steps/Why, Mode Stages & Remember-Lesson)."""

import argparse
from pathlib import Path
import tempfile

from playwright.sync_api import expect, sync_playwright
from pkg5c_solve_explore_browser import (
    _assert_controls_named_and_styled,
    _assert_no_horizontal_clip,
    _mock_models,
    _set_theme,
)
from recovery_example_browser import open_install


def _mock_no_models(page):
    page.route("**/api/models*", lambda r: r.fulfill(json={"providers": []}))


def _solve_view_no_final(*, model_connected=False, with_source=False):
    step2 = {
        "entry_id": "e-2",
        "seq": 2,
        "entry_type": "derivation",
        "origin": "solver",
        "summary": "Integrate Gaussian term in polar coordinates.",
        "details": "Switch to polar coordinates $(r, \\theta)$.",
        "depends_on": ["e-1"],
        "derived_depends_on": [],
        "claims": [],
        "badge": {
            "own": "cited" if with_source else "unchecked",
            "effective": "cited" if with_source else "unchecked",
            "label": "Found" if with_source else "Unchecked",
            "grade": "matched_quote_full_text" if with_source else "model_statement",
            "border": "solid" if with_source else "dashed",
            "flags": [],
        },
        "receipt_refs": [],
    }
    if with_source:
        step2["source_ref"] = {
            "source_id": "src-qa60",
            "path": "src-qa60/notes.tex",
            "start_line": 2,
            "end_line": 2,
            "quote": "Gaussian integral identity holds for a > 0.",
            "evidence_seq": 5,
        }
    return {
        "setup": {
            "revision": 1,
            "statement": r"Evaluate $\int_{-\infty}^{\infty} e^{-a x^2} dx$",
            "task_kind": "calculate",
            "math_sha256": "m-qa4",
            "conventions": "a > 0 real",
            "symbols": [{"name": "a", "assumptions": ["positive", "real"]}],
            "done": [],
            "budgets": {"max_model_calls": 24},
        },
        "run_state": {
            "state": "paused",
            "label": "Paused",
            "reason": "approval_needed",
            "running": False,
            "model_calls_used": 1,
            "model_calls_max": 24,
            "open_items": [],
        },
        "steps": [
            {
                "entry_id": "e-1",
                "seq": 1,
                "entry_type": "assumption",
                "origin": "setup",
                "summary": "Setup conventions",
                "details": "a > 0 real",
                "depends_on": [],
                "derived_depends_on": [],
                "claims": [],
                "badge": {
                    "own": "given",
                    "effective": "given",
                    "label": "Given",
                    "provenance_tag": "you",
                    "grade": "user_statement",
                    "border": "plain",
                    "flags": [],
                },
                "receipt_refs": [],
            },
            step2,
        ],
        "graph": {"nodes": [], "edges": [], "legend": []},
        "handles": [],
        "receipts": [],
        "checks": [],
        "artifacts": [
            {"artifact_id": "art-1", "name": "summary.csv", "mime": "text/csv", "bytes": 128}
        ],
        "done": None,
        "model_connected": model_connected,
        "approval_grants": {"pending_approvals": [], "grants": []},
    }


def _check_setup_dims_and_preview(page, solve_stage):
    """QA-50 (4-column Dimensions row on one horizontal line) & QA-57 (LaTeX env unwrap in preview)."""
    stmt_in = solve_stage.locator('[data-testid="solve-statement-input"]')
    expect(stmt_in).to_be_visible()
    wrapped = (
        "\\begin{theorem}[Gauss]\\label{thm:gauss}\n"
        "For $a > 0$, $\\int_{-\\infty}^{\\infty} e^{-a x^2}\\,dx = \\sqrt{\\pi/a}$.\n"
        "\\end{theorem}"
    )
    stmt_in.fill(wrapped)
    preview = solve_stage.locator('[data-testid="solve-katex-preview"]')
    expect(preview).to_contain_text("For")
    preview_text = preview.inner_text()
    for raw_tok in (r"\begin{theorem}", r"\label{thm:gauss}", r"\end{theorem}"):
        assert raw_tok not in preview_text, f"QA-57 failed: raw {raw_tok!r} leaked in preview"
    assert preview.locator(".katex").count() >= 1, "QA-57 failed: KaTeX should render unwrapped math"

    opts_det = solve_stage.locator('[data-testid="solve-setup-options"]')
    if opts_det.get_attribute("open") is None:
        solve_stage.locator('[data-testid="solve-setup-options-summary"]').click()
    expect(opts_det).to_have_attribute("open", "")
    solve_stage.locator('[data-action="add-dimension"]').click()

    dim_row = solve_stage.locator('[data-testid="solve-dimensions-table"] .solve-table-row--dims').first
    expect(dim_row).to_be_visible()
    for w in (1280, 1440, 1920):
        page.set_viewport_size({"width": w, "height": 900})
        ys = dim_row.evaluate(
            "(row) => Array.from(row.children).map((c) => Math.round(c.getBoundingClientRect().top))"
        )
        assert len(ys) == 4, f"Expected 4 children in dimensions row, got {ys}"
        assert max(ys) - min(ys) <= 6, f"QA-50 failed at {w}px: dimensions row wrapped vertically ({ys})"
    page.set_viewport_size({"width": 1440, "height": 900})


def _check_no_model_correction_and_layout(browser, binary, root):
    """QA-43, QA-44, QA-49, QA-61, QA-62, QA-64 with zero models connected."""
    with open_install(browser, binary, root / "no-model", before_navigate=_mock_no_models) as page:
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.set_viewport_size({"width": 1440, "height": 900})

        sid = page.evaluate("""async () => {
          const res = await window.__reSearchModeStages.openNewSolveSession({ title: 'QA4 NoModel' });
          return res?.id || res?.session?.id;
        }""")
        solve_stage = page.locator("#solve-session-stage")
        _check_setup_dims_and_preview(page, solve_stage)

        view_payload = _solve_view_no_final(model_connected=False)
        recheck_hits = []
        continue_hits = []

        def _route_session(route):
            resp = route.fetch()
            data = resp.json()
            data["solve"] = view_payload
            route.fulfill(response=resp, json=data)

        page.route(f"**/api/sessions/{sid}", _route_session)
        page.route(f"**/api/sessions/{sid}/solve/view", lambda r: r.fulfill(json=view_payload))
        page.route(
            f"**/api/sessions/{sid}/solve/recheck",
            lambda r: (recheck_hits.append(1), r.fulfill(json={"ok": True, "view": view_payload})),
        )
        page.route(
            f"**/api/sessions/{sid}/solve/continue",
            lambda r: (continue_hits.append(1), r.fulfill(status=400, json={"error": "no model"})),
        )
        page.reload()
        page.locator("#session-list .session-item").filter(has_text="QA4 NoModel").click()

        # QA-62: Given steps card shows ONLY e-1 (setup), NOT solver derivation e-2.
        given_box = solve_stage.locator('[data-testid="solve-given-steps"]')
        expect(given_box).to_be_visible()
        assert given_box.locator(".solve-given-card").count() == 1, "QA-62 failed: solver step duplicated in Given steps"
        expect(given_box).to_contain_text("Setup conventions")
        assert "Integrate Gaussian term" not in given_box.inner_text()

        # QA-44: Paused (approval_needed) with 0 pending approvals enables Continue in RunBar.
        cont_btn = solve_stage.get_by_role("button", name="Continue")
        expect(cont_btn).to_be_visible()
        expect(cont_btn).to_be_enabled()

        # QA-64: Export bar mounted with disabled Write up button and plain helper note.
        export_box = solve_stage.locator('[data-testid="solve-result-export"]')
        expect(export_box).to_be_visible()
        expect(export_box.locator('[data-action="download-writeup"]')).to_be_disabled()
        note = export_box.locator('[data-testid="solve-writeup-unavailable-note"]')
        expect(note).to_be_visible()
        assert "solve.done" not in note.inner_text()

        # QA-61: No duplicate artifacts outside Artifacts side tab.
        assert solve_stage.locator(".solve-artifacts-section").count() == 0
        solve_stage.locator('[role="tab"][data-tab-id="artifacts"]').click()
        assert solve_stage.locator(".solve-artifacts-section").count() == 1
        expect(solve_stage.locator(".solve-artifact-card")).to_have_count(1)
        solve_stage.locator('[role="tab"][data-tab-id="graph"]').click()

        # QA-49: Collapsed setup bar Re-run checks posts /solve/recheck.
        with page.expect_response(f"**/api/sessions/{sid}/solve/recheck"):
            solve_stage.locator('[data-testid="solve-collapsed-bar"] [data-action="recheck"]').click()
        assert len(recheck_hits) >= 1, "QA-49 failed: collapsed bar Re-run checks did not POST /solve/recheck"

        # QA-43: Submitting correction with no connected model keeps form open, shows inline error, no Remember card.
        solve_stage.locator('[data-testid="solve-step-card"][data-entry-id="e-2"] [data-badge-role="primary"]').click()
        why = solve_stage.locator('[data-testid="solve-why-popover"]')
        expect(why).to_be_visible()
        why.locator('[data-why-action="correct_step"]').click()
        corr_input = why.locator('[data-testid="solve-correct-input"]')
        corr_input.fill("Check Jacobian factor r dr dtheta")
        why.locator('[data-action="submit-correction"]').click()

        expect(why.locator(".solve-error-banner")).to_contain_text("Connect a model before requesting a correction.")
        expect(why.locator('[data-testid="solve-correct-form"]')).to_be_visible()
        expect(why.locator('[data-testid="solve-correct-input"]')).to_have_value("Check Jacobian factor r dr dtheta")
        expect(why.locator('[data-testid="remember-lesson-card"]')).to_have_count(0)
        assert len(continue_hits) == 0
        assert not errors, f"Unexpected page errors (no-model flow): {errors}"


def _check_connected_model_remember_and_source(browser, binary, root):
    """QA-48 frontend, QA-54/55 Remember card a11y + Light/Dark CSS, QA-60 Source Reader."""
    with open_install(browser, binary, root / "with-model", before_navigate=_mock_models) as page:
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.set_viewport_size({"width": 1440, "height": 900})

        sid = page.evaluate("""async () => {
          const res = await window.__reSearchModeStages.openNewSolveSession({ title: 'QA4 WithModel' });
          return res?.id || res?.session?.id;
        }""")
        view_payload = _solve_view_no_final(model_connected=True, with_source=True)
        attach_bodies = []

        def _route_session(route):
            resp = route.fetch()
            data = resp.json()
            data["solve"] = view_payload
            data["sources"] = [{
                "source_id": "src-qa60",
                "title": "QA60 Notes",
                "files": ["src-qa60/notes.tex"],
                "primary_path": "src-qa60/notes.tex",
            }]
            route.fulfill(response=resp, json=data)

        page.route(f"**/api/sessions/{sid}", _route_session)
        page.route(f"**/api/sessions/{sid}/solve/view", lambda r: r.fulfill(json=view_payload))
        page.route(
            f"**/api/sessions/{sid}/solve/continue",
            lambda r: r.fulfill(json={"ok": True, "accepted": True, "view": view_payload}),
        )
        page.route(
            f"**/api/sessions/{sid}/solve/attach-source",
            lambda r: (
                attach_bodies.append(r.request.post_data_json),
                r.fulfill(json={"ok": True, "view": view_payload}),
            ),
        )
        reader_urls = []
        page.route(
            f"**/api/sessions/{sid}/workspace/file*",
            lambda r: (
                reader_urls.append(r.request.url),
                r.fulfill(json={
                    "path": "src-qa60/notes.tex",
                    "content": "Line 1\nGaussian integral identity holds for a > 0.\nLine 3\n",
                }),
            ),
        )
        page.reload()
        page.locator("#session-list .session-item").filter(has_text="QA4 WithModel").click()

        solve_stage = page.locator("#solve-session-stage")
        step2_card = solve_stage.locator('[data-testid="solve-step-card"][data-entry-id="e-2"]')
        expect(step2_card).to_be_visible()

        # QA-60: Quote chip opens Source Reader modal at the cited lines.
        step2_card.locator(".ui-quote-chip button").first.click()
        reader = page.locator("#source-reader-dialog")
        expect(reader).to_be_visible()
        expect(reader).to_contain_text("Gaussian integral identity holds")
        assert any("start_line=2" in u and "end_line=2" in u for u in reader_urls), f"QA-60 missing cited line params: {reader_urls}"
        reader.locator('button[aria-label="Close Source Reader"]').click()
        expect(reader).to_be_hidden()

        # QA-48 frontend: attach-source form posts entry_id: 'e-2'.
        step2_card.locator('[data-badge-role="primary"]').click()
        why = solve_stage.locator('[data-testid="solve-why-popover"]')
        expect(why).to_be_visible()
        why.locator('[data-why-action="attach_source"]').click()
        af = why.locator('[data-testid="solve-attach-source-form"]')
        af.locator('[name="source"]').fill("src-qa60")
        af.locator('[name="start_line"]').fill("2")
        af.locator('[name="end_line"]').fill("2")
        af.locator('[name="quote"]').fill("Gaussian integral identity holds for a > 0.")
        af.locator('button[type="submit"]').click()
        expect(af).to_be_hidden()
        assert attach_bodies and attach_bodies[0].get("entry_id") == "e-2", f"QA-48 failed: {attach_bodies}"

        # QA-54 & QA-55: Step correction with connected model opens Remember card with ARIA names + styled Light/Dark CSS.
        why.locator('[data-why-action="correct_step"]').click()
        why.locator('[data-testid="solve-correct-input"]').fill("Remember Jacobian factor r")
        why.locator('[data-action="submit-correction"]').click()
        rem = why.locator('[data-testid="remember-lesson-card"]')
        expect(rem).to_be_visible()
        _assert_controls_named_and_styled(page, '[data-testid="remember-lesson-card"]', "Remember card light")

        for theme in ("light", "dark"):
            _set_theme(page, theme)
            heights = rem.evaluate("""(el) => ({
              selectH: el.querySelector('[data-testid="remember-scope-select"]').getBoundingClientRect().height,
              fieldH: el.querySelector('[data-testid="remember-field-input"]').getBoundingClientRect().height,
              taH: el.querySelector('[data-testid="remember-text-input"]').getBoundingClientRect().height,
            })""")
            assert heights["selectH"] >= 28, f"QA-55 select height too small in {theme}: {heights}"
            assert heights["fieldH"] >= 28, f"QA-55 field height too small in {theme}: {heights}"
            assert heights["taH"] >= 50, f"QA-55 textarea height too small in {theme}: {heights}"
            for w in (1280, 1440, 1920):
                page.set_viewport_size({"width": w, "height": 900})
                _assert_no_horizontal_clip(page, "#solve-session-stage", f"QA4 Remember {w} {theme}")
        assert not errors, f"Unexpected page errors (with-model flow): {errors}"


def check_qa_slice4(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-qa4-") as temp:
        root = Path(temp)
        (root / "no-model" / "paper").mkdir(parents=True)
        (root / "with-model" / "paper").mkdir(parents=True)
        _check_no_model_correction_and_layout(browser, binary, root)
        _check_connected_model_remember_and_source(browser, binary, root)
    print("PASS: qa_slice4_solve_browser")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--binary", required=True)
    args = ap.parse_args()
    with sync_playwright() as p:
        browser = p.chromium.launch()
        try:
            check_qa_slice4(browser, Path(args.binary).resolve())
        finally:
            browser.close()


if __name__ == "__main__":
    main()
