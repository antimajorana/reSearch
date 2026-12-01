"""Live headless Chromium regression suite for Package 5C (Solve & Explore polish)."""

import argparse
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
                            {"id": "gpt-6.2-sol", "label": "GPT-6.2 Sol", "default": True}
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


def _assert_controls_named_and_styled(page, container_sel, label):
    issues = page.evaluate(
        """(sel) => {
          const root = document.querySelector(sel);
          if (!root) return ['missing container ' + sel];
          const bad = [];
          const nodes = root.querySelectorAll('button, summary, input, select, textarea, [role="button"]');
          for (const el of nodes) {
            if (el.closest('[hidden]') || el.hidden) continue;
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
            let wrapLabel = '';
            const parentLabel = el.closest('label');
            if (parentLabel) wrapLabel = (parentLabel.textContent || '').trim();
            else if (el.id) {
              const assoc = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
              if (assoc) wrapLabel = (assoc.textContent || '').trim();
            }
            const visibleText = (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT')
              ? ''
              : (el.textContent || '').trim();
            const name = ariaLabel || labelledBy || wrapLabel || visibleText || (el.getAttribute('title') || '').trim();
            if (!name) bad.push(`unnamed ${el.tagName}.${el.className}`);
            if (el.tagName === 'INPUT' && el.type === 'checkbox') {
              if (st.appearance !== 'none' && st.webkitAppearance !== 'none') {
                bad.push(`raw checkbox ${el.className || el.id}`);
              }
            }
          }
          return bad;
        }""",
        container_sel,
    )
    assert not issues, f"Control issues in {label}: {issues}"


def _assert_no_horizontal_clip(page, container_sel, label):
    metrics = page.evaluate(
        """(sel) => {
          const root = document.querySelector(sel);
          if (!root) return { missing: true };
          const clipped = [];
          for (const el of root.querySelectorAll('.idea-card-title, .idea-candidate-title, .idea-map-node-label, .solve-why-title-wrap')) {
            if (el.closest('[hidden]') || el.hidden) continue;
            const det = el.closest('details');
            if (det && !det.open) continue;
            const r = el.getBoundingClientRect();
            if (r.width === 0 || r.height === 0) continue;
            if (el.scrollWidth > el.clientWidth + 2) {
              clipped.push({ cls: el.className, text: (el.textContent || '').slice(0, 60), sw: el.scrollWidth, cw: el.clientWidth });
            }
          }
          return {
            stageScrollW: root.scrollWidth,
            stageClientW: root.clientWidth,
            docScrollW: document.documentElement.scrollWidth,
            docClientW: document.documentElement.clientWidth,
            clipped,
          };
        }""",
        container_sel,
    )
    assert not metrics.get("missing"), f"Missing {container_sel} in {label}"
    assert metrics["stageScrollW"] <= metrics["stageClientW"] + 2, f"Stage overflow in {label}: {metrics}"
    assert metrics["docScrollW"] <= metrics["docClientW"] + 2, f"Doc overflow in {label}: {metrics}"
    assert not metrics["clipped"], f"Clipped titles in {label}: {metrics['clipped']}"


def _solve_fixture():
    return {
        "setup": {
            "revision": 1,
            "statement": r"Evaluate the Gaussian integral $\int_{-\infty}^{\infty} e^{-a x^2}\,dx$ for $a > 0$",
            "task_kind": "calculate",
            "math_sha256": "m-pkg5c",
            "done": [{"id": "final_result_tier", "kind": "final_tier_at_least", "params": {"tier": "verified"}}],
            "symbols": [{"name": "a", "assumptions": ["positive", "real"]}],
            "budgets": {"max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 2},
            "review": "final_only",
        },
        "run_state": {
            "state": "done",
            "label": "Done",
            "running": False,
            "model_calls_used": 4,
            "model_calls_max": 24,
            "model_calls_breakdown": {"solver": 3, "verifier": 1, "delegated": 0},
            "open_items": [],
        },
        "done": {
            "final_entry_id": "e-2",
            "status": "finished",
            "criteria": [{"id": "final_result_tier", "kind": "final_tier_at_least", "met": True, "evidence": {"required": "verified"}}],
            "rests_on": {"given": [], "cited": [], "assumed_by_model": [], "weakest": [{"entry_id": "e-1", "tier": "verified"}]},
            "summary_markdown": r"Polar coordinates give $I^2 = \pi / a$, hence $I = \sqrt{\pi / a}$ for $a > 0$.",
        },
        "handles": [
            {"handle": "lhs@1", "name": "lhs", "version": 1, "portable": True, "latex": r"\int_{-\infty}^{\infty} e^{-a x^2}\,dx", "srepr_sha256": "sha-l", "produced_by": {"call_id": "call-1", "result_seq": 2}},
            {"handle": "rhs@1", "name": "rhs", "version": 1, "portable": True, "latex": r"\sqrt{\frac{\pi}{a}}", "srepr_sha256": "sha-r", "produced_by": {"call_id": "call-2", "result_seq": 3}},
        ],
        "receipts": [{"call_id": "call-1", "tool": "sympy_eval", "ok": True, "wall_ms": 42}],
        "steps": [
            {
                "entry_id": "e-1",
                "seq": 1,
                "entry_type": "derivation",
                "summary": r"Square the integral and switch to polar coordinates: $I^2 = \frac{\pi}{a}$.",
                "details": "Jacobian contributes factor $r$.",
                "depends_on": [],
                "claim_sha256": "c-1",
                "claims": [{"lhs": "lhs@1", "relation": "eq", "rhs": "rhs@1"}],
                "badge": {"own": "verified", "effective": "verified", "label": "Verified"},
            },
            {
                "entry_id": "e-2",
                "seq": 2,
                "entry_type": "final_answer",
                "summary": r"Take the positive square root to obtain $I = \sqrt{\pi / a}$.",
                "depends_on": ["e-1"],
                "claim_sha256": "c-2",
                "claims": [{"lhs": "lhs@1", "relation": "eq", "rhs": "rhs@1"}],
                "badge": {"own": "verified", "effective": "verified", "label": "Verified"},
            },
        ],
        "checks": [
            {"check_id": "chk-1", "claim_sha256": "c-1", "claim_index": 0, "entry_id": "e-1", "math_sha256": "m-pkg5c", "name": "identity_symbolic", "outcome": "pass", "asked_by": "host", "evidence": {"residual_latex": "0", "guard_points": 5}},
        ],
        "graph": {
            "nodes": [
                {"id": "e-1", "label": "Polar coordinates", "effective": "verified", "own": "verified"},
                {"id": "e-2", "label": "Final answer", "effective": "verified", "own": "verified"},
            ],
            "edges": [{"src": "e-1", "dst": "e-2"}],
            "legend": [],
        },
        "artifacts": [],
    }


def _explore_fixture():
    idea_text = "Can edge-mode spectral flow distinguish fragile topology from atomic limits in 2D crystals?"
    return {
        "statement": {"text": idea_text, "rev": 1},
        "idea": {"text": idea_text, "revision": 1},
        "idea_text": idea_text,
        "preset": "standard",
        "stages": [
            {"id": "idea", "stored_state": "done", "run_state": "done"},
            {"id": "sharpen", "stored_state": "done", "run_state": "done"},
            {"id": "search", "stored_state": "done", "run_state": "done"},
            {"id": "triage", "stored_state": "done", "run_state": "done"},
            {"id": "read", "stored_state": "paused", "run_state": "paused"},
            {"id": "map", "stored_state": "done", "run_state": "done"},
            {"id": "directions", "stored_state": "done", "run_state": "done"},
        ],
        "run_bar": {
            "state": "paused",
            "reason": "max_turns",
            "preset_label": "Standard",
            "queries_used": 6,
            "queries_max": 18,
            "papers_read": 2,
            "papers_max": 6,
            "modelCallsUsed": 8,
            "modelCallsMax": 24,
        },
        "budget": {
            "preset_label": "Standard",
            "queries_used": 6,
            "max_queries": 18,
            "papers_fetched": 2,
            "max_papers": 6,
            "model_calls": {"used": 8, "cap": 24},
        },
        "sharpened_idea": {
            "restatement": "Distinguish fragile topological bands from obstructed atomic limits via boundary spectral flow.",
            "subclaims": [{
                "id": "sc-1",
                "text": "Boundary spectral flow survives weak symmetry-preserving disorder.",
                "quote": "edge-mode spectral flow distinguish fragile topology",
            }],
            "perspectives": [
                {
                    "id": "p-1",
                    "kind": "other_names",
                    "question": "What alternative terminology describes fragile band topology?",
                    "queries": [{"provider": "semantic_scholar", "q": "fragile topology Wilson loop"}],
                }
            ],
            "clarifying_questions": [
                {"id": "cq-1", "question": "Which symmetry class?", "options": ["Class AI (spinless)", "Class AII (spinful)"], "answer": "Class AI (spinless)"}
            ],
        },
        "triage": {
            "items": [
                {"key": "arxiv:2401.10001", "relevance": "core", "reason": "Directly studies fragile band winding and boundary modes."},
                {"key": "arxiv:2401.20002", "relevance": "unrelated", "reason": "Focuses on classical acoustic waveguides."},
            ],
            "reading_list": ["arxiv:2401.10001"],
        },
        "candidates": [
            {
                "key": "arxiv:2401.10001",
                "title": "Fragile Band Topology, Twisted Boundary Conditions, and Spectral Flow Diagnostics in Two-Dimensional Crystalline Lattices",
                "authors": ["A. Researcher", "B. Theorist"],
                "year": 2024,
                "abstract": "We analyze fragile topological phases using twisted boundary spectral flow.",
                "in_library": True,
                "owned": True,
            },
            {
                "key": "arxiv:2401.20002",
                "title": "Acoustic Waveguide Dispersion in Periodic Media",
                "authors": ["C. Author"],
                "year": 2023,
                "abstract": "Classical dispersion curves for acoustic cavities.",
            },
        ],
        "map": {
            "nodes": [
                {"id": "k-1", "kind": "known_result", "label": "Wilson-loop winding diagnostic for fragile bands", "relation_to_idea": "other_name", "papers": ["arxiv:2401.10001"]},
                {"id": "q-1", "kind": "open_question", "label": "Stability of boundary flow under weak C2T-preserving disorder", "papers": []},
            ],
            "edges": [{"src": "k-1", "dst": "q-1", "label": "motivates"}],
        },
        "notes": [{"target_kind": "node", "target_id": "k-1", "action": "not_relevant", "comment": "Focus on real-space disorder regime."}],
        "verdicts": {
            "verdicts": [
                {
                    "subclaim_id": "sc-1",
                    "subclaim_text": "Boundary spectral flow survives weak symmetry-preserving disorder.",
                    "status": "related",
                    "sentence": "Clean-limit winding is established; disorder stability remains open.",
                }
            ]
        },
    }


def check_pkg5c(browser, binary, screenshot_dir=None):
    shot_root = Path(screenshot_dir) if screenshot_dir else None
    if shot_root:
        shot_root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="re-search-pkg5c-") as temp:
        root = Path(temp)
        (root / "paper").mkdir()
        with open_install(browser, binary, root, before_navigate=_mock_models) as page:
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            page.set_viewport_size({"width": 1440, "height": 900})

            # Create a project so Save Finding promotes into a real project.
            page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              await api.createProject({ title: 'Gaussian Integrals Project', question: 'Collect verified analytic integrals' });
            }""")

            # 1. Solve session with Result Sheet + Why? + Write-up Export + Artifacts empty state.
            solve_sid = page.evaluate("""async () => {
              const ms = window.__reSearchModeStages;
              const res = await ms.openNewSolveSession({ title: 'Gaussian integral check' });
              return res?.id || res?.session?.id;
            }""")
            solve_view = _solve_fixture()

            def route_solve_session(route):
                resp = route.fetch()
                data = resp.json()
                data["solve"] = solve_view
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{solve_sid}", route_solve_session)
            page.route(f"**/api/sessions/{solve_sid}/solve/view", lambda r: r.fulfill(json=solve_view))
            page.reload()
            page.locator("#session-list .session-item").filter(has_text="Gaussian integral check").click()

            solve_stage = page.locator("#solve-session-stage")
            expect(solve_stage.locator('[data-testid="solve-result-sheet"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-result-export"]')).to_be_visible()
            expect(page.locator("#stream-status-pill")).to_be_hidden()

            # Legend collapsed by default behind ? Legend with aria-label "Badge legend".
            legend_det = solve_stage.locator('[data-testid="solve-legend-disclosure"]')
            expect(legend_det).to_be_visible()
            expect(legend_det).not_to_have_attribute("open", "")
            legend_btn = solve_stage.locator('[data-testid="solve-legend-toggle"]')
            expect(legend_btn).to_have_text("? Legend")
            expect(legend_btn).to_have_attribute("aria-label", "Badge legend")
            legend_btn.click()
            expect(legend_det).to_have_attribute("open", "")
            expect(solve_stage.locator('[data-testid="solve-legend"]')).to_be_visible()
            legend_btn.click()
            expect(legend_det).not_to_have_attribute("open", "")

            # Check derivation tab accessibility & Artifacts tab empty state.
            solve_stage.locator('[role="tab"][data-tab-id="transcribe"]').click()
            expect(solve_stage.locator('[data-testid="solve-transcribe-form"]')).to_be_visible()
            _assert_controls_named_and_styled(page, "#solve-session-stage", "Solve transcribe tab")
            solve_stage.locator('[role="tab"][data-tab-id="artifacts"]').click()
            expect(solve_stage.locator('[data-testid="solve-artifacts-empty"]')).to_be_visible()
            expect(solve_stage.locator('[data-testid="solve-artifacts-empty"]')).to_contain_text("No artifacts")
            solve_stage.locator('[role="tab"][data-tab-id="graph"]').click()

            # Open Why? on e-1: check spacing, plain check label, inline forms, styled controls, and plain wording.
            solve_stage.locator('[data-testid="solve-step-card"][data-entry-id="e-1"] [data-badge-role="primary"]').click()
            why = solve_stage.locator('[data-testid="solve-why-popover"]')
            expect(why).to_be_visible()
            expect(why.locator(".solve-why-title-wrap")).to_have_text("e-1 · derivation")
            expect(why.locator(".solve-why-check-name")).to_have_text("Symbolic identity")
            expect(why.locator('[data-why-action="save_finding"]')).to_be_visible()
            why.locator('[data-why-action="attach_source"]').click()
            expect(why.locator('[data-testid="solve-attach-source-form"]')).to_be_visible()
            _assert_controls_named_and_styled(page, '[data-testid="solve-why-popover"]', "Solve Why attach_source")
            why.locator('[data-why-action="add_check"]').click()
            expect(why.locator('[data-testid="solve-add-check-form"]')).to_be_visible()
            _assert_controls_named_and_styled(page, '[data-testid="solve-why-popover"]', "Solve Why add_check")
            why.locator('[data-why-action="add_check"]').click()

            solve_text = solve_stage.inner_text()
            for forbidden in ("final_different_model_review", "solve.done", "proof.entry", "max_turns", "e-1derivation"):
                assert forbidden not in solve_text, f"Forbidden token {forbidden!r} in Solve stage"

            _assert_controls_named_and_styled(page, "#solve-session-stage", "Solve 1440 light")
            if page.locator("#canvas-toggle").get_attribute("aria-expanded") == "true":
                page.locator("#canvas-toggle").click()
            for w, h in ((1280, 800), (1440, 900), (1920, 1000)):
                page.set_viewport_size({"width": w, "height": h})
                _set_theme(page, "light")
                _assert_no_horizontal_clip(page, "#solve-session-stage", f"Solve {w}x{h} light")
                if shot_root and w in (1440, 1920):
                    page.locator('[data-testid="solve-result-export"]').scroll_into_view_if_needed()
                    page.screenshot(path=str(shot_root / f"solve-result-why-{w}-light.png"))
                    why.scroll_into_view_if_needed()
                    page.screenshot(path=str(shot_root / f"solve-why-panel-{w}-light.png"))
                _set_theme(page, "dark")
                _assert_no_horizontal_clip(page, "#solve-session-stage", f"Solve {w}x{h} dark")
                if shot_root and w in (1440, 1920):
                    page.locator('[data-testid="solve-result-export"]').scroll_into_view_if_needed()
                    page.screenshot(path=str(shot_root / f"solve-result-why-{w}-dark.png"))
                    why.scroll_into_view_if_needed()
                    page.screenshot(path=str(shot_root / f"solve-why-panel-{w}-dark.png"))
            _set_theme(page, "light")
            page.set_viewport_size({"width": 1440, "height": 900})

            # Click Save Finding -> opens Projects -> Findings with promote form prefilled.
            why.locator('[data-why-action="save_finding"]').click()
            expect(page.locator("#project-overview")).to_be_visible()
            expect(page.locator("#project-findings-panel")).to_be_visible()
            expect(page.locator("#project-promote-form")).to_be_visible()
            expect(page.locator("#project-promote-label")).to_contain_text("e-1")
            expect(page.locator("#project-promote-text")).to_have_value(
                r"Square the integral and switch to polar coordinates: $I^2 = \frac{\pi}{a}$."
            )
            expect(page.locator("#project-promote-text")).to_be_focused()
            page.locator("#projects-open-btn").click()
            expect(page.locator("#project-overview")).to_be_hidden()

            # 2. Explore stage: styled controls, RunBar owns status, plain wording, zero clipped titles.
            page.evaluate("() => window.localStorage.setItem('re-search-explore-enabled', '1')")
            exp_view = _explore_fixture()
            exp_sid = page.evaluate("""async (text) => {
              const api = await import('/assets/api.js');
              const s = await api.createSession({ mode: 'explore', text, offline: true });
              return s.id || s.session?.id;
            }""", exp_view["idea_text"])

            def route_exp_session(route):
                resp = route.fetch()
                data = resp.json()
                data["idea"] = exp_view
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{exp_sid}", route_exp_session)
            page.reload()
            page.locator("#session-list .session-item").filter(has=page.locator('[data-mode-tag="explore"]')).first.click()

            exp_stage = page.locator("#explore-session-stage")
            expect(exp_stage.locator('[data-idea-shell="true"]')).to_be_visible()
            expect(exp_stage.locator('[data-idea-section="run-bar"] .ui-run-bar')).to_be_visible()
            expect(page.locator("#stream-status-pill")).to_be_hidden()
            expect(exp_stage.locator('[data-idea-section="run-bar"]')).to_contain_text("model-call limit reached")
            expect(exp_stage.locator('[data-idea-section="stage-rail"]')).to_contain_text("Done")
            expect(exp_stage.locator('[data-triage-group="core"]')).to_be_visible()
            expect(exp_stage.locator('details[data-triage-group="unrelated"]')).not_to_have_attribute("open", "")
            expect(exp_stage.locator(".idea-verdict-table tbody tr")).to_have_count(1)
            exp_stage.locator('[data-map-list-node="k-1"]').click()
            expect(exp_stage.locator(".idea-map-drawer")).to_contain_text("known result")
            expect(exp_stage.locator(".idea-map-drawer")).to_contain_text("other name")
            expect(exp_stage.locator(".idea-map-drawer")).to_contain_text("not relevant")

            exp_text = exp_stage.inner_text()
            for forbidden in ("final_different_model_review", "solve.done", "proof.entry", "max_turns", "known_result", "other_names", "not_relevant"):
                assert forbidden not in exp_text, f"Forbidden token {forbidden!r} in Explore stage"

            _assert_controls_named_and_styled(page, "#explore-session-stage", "Explore 1440 light")
            if page.locator("#canvas-toggle").get_attribute("aria-expanded") == "true":
                page.locator("#canvas-toggle").click()
            for w, h in ((1280, 800), (1440, 900), (1920, 1000)):
                page.set_viewport_size({"width": w, "height": h})
                _set_theme(page, "light")
                _assert_no_horizontal_clip(page, "#explore-session-stage", f"Explore {w}x{h} light")
                if shot_root and w in (1440, 1920):
                    page.screenshot(path=str(shot_root / f"explore-stage-{w}-light.png"))
                _set_theme(page, "dark")
                _assert_no_horizontal_clip(page, "#explore-session-stage", f"Explore {w}x{h} dark")
                if shot_root and w in (1440, 1920):
                    page.screenshot(path=str(shot_root / f"explore-stage-{w}-dark.png"))

            assert not errors, errors
            print("Package 5C (Solve & Explore polish) live Chromium journey passed")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=Path("target/debug/re-search"))
    cli.add_argument("--screenshots", type=Path, default=None)
    args = cli.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            check_pkg5c(browser, args.binary.resolve(), screenshot_dir=args.screenshots)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
