"""Live headless Chromium regression suite for Package 3 (#23-30)."""

from pathlib import Path
import re
import tempfile

from playwright.sync_api import expect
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
    page.route("**/solve/continue", lambda r: r.fulfill(status=202, json={"status": "running"}))


def check_pkg3(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-pkg3-") as temp:
        root = Path(temp)
        (root / "paper").mkdir()
        with open_install(browser, binary, root, before_navigate=_mock_models) as page:
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))

            # 1. #23 & #30: Solve setup prefill defaults to Calculate (24 calls, final_only) and
            #    collapsed setup summary + math-titled Solve session render KaTeX without raw $.
            page.locator("#new-solve-btn").click()
            solve_stage = page.locator("#solve-session-stage")
            expect(solve_stage.locator('[data-testid="solve-setup-card"]')).to_be_visible()

            stmt = solve_stage.locator('[data-testid="solve-statement-input"]')
            stmt.click()
            with page.expect_response("**/solve/prefill") as pre_resp_info:
                stmt.fill(r"Compute $\sum_{n=1}^\infty 1/n^2$")
            prefill_json = pre_resp_info.value.json()
            assert prefill_json["prefill"]["task_kind"] == "calculate"
            assert prefill_json["prefill"]["budgets"]["max_model_calls"] == 24
            assert prefill_json["prefill"]["budgets"]["max_model_calls_per_leg"] == 16
            assert prefill_json["prefill"]["review"] == "final_only"

            with page.expect_response("**/solve/setup"):
                solve_stage.locator('[data-testid="solve-run-btn"]').click()

            collapsed_summary = solve_stage.locator('[data-testid="solve-collapsed-bar"] .solve-collapsed-summary')
            expect(collapsed_summary).to_be_visible()
            expect(collapsed_summary.locator(".katex").first).to_be_visible()
            assert "$" not in collapsed_summary.inner_text()
            expect(solve_stage.locator('[data-run-field="budget"]')).to_contain_text("of at most 24 model calls")

            # Verify math in topbar title when creating a math-titled Solve session (#23).
            solve_sid = page.evaluate("""async () => {
              const ms = window.__reSearchModeStages;
              const res = await ms.openNewSolveSession({ title: 'Pkg3 $\\\\int_0^1 x^2\\\\,dx$' });
              return res?.id || res?.session?.id;
            }""")
            expect(page.locator("#active-session-title .katex").first).to_be_visible()
            assert "$" not in page.locator("#active-session-title").inner_text()

            # 2. #27, #28, #29, #30: Stale Result Sheet criteria, Rests on spacing, Why compared formulas
            #    (including non-trivial unevaluated_srepr_sha256 vs identical sides), and breakdown pill.
            solve_view_override = {
                "setup": {
                    "revision": 1,
                    "statement": r"Compute $\sum_{n=1}^\infty 1/n^2$",
                    "task_kind": "calculate",
                    "math_sha256": "m-1",
                    "done": [{"id": "final_result_tier", "kind": "final_tier_at_least", "params": {"tier": "verified"}}],
                    "symbols": [],
                    "budgets": {"max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 2},
                    "review": "final_only",
                },
                "run_state": {
                    "state": "done_open_items",
                    "label": "Done (open items)",
                    "running": False,
                    "model_calls_used": 6,
                    "model_calls_max": 24,
                    "model_calls_breakdown": {"solver": 5, "verifier": 1, "delegated": 0},
                    "open_items": [],
                },
                "done": {
                    "final_entry_id": "e-8",
                    "status": "finished",
                    "criteria": [{"id": "final_result_tier", "kind": "final_tier_at_least", "met": True, "evidence": {}}],
                    "rests_on": {
                        "given": [], "cited": [], "assumed_by_model": [],
                        "weakest": [{"entry_id": "e-7", "tier": "verified"}, {"entry_id": "e-6", "tier": "verified"}],
                    },
                },
                "result_sheet": {
                    "done": False,
                    "status": "not_done",
                    "status_line": "Not done: 1 step stale",
                    "criteria": [{"id": "final_result_tier", "kind": "final_tier_at_least", "met": False, "evidence": {"actual": "stale"}}],
                },
                "handles": [
                    {"handle": "lhs@1", "name": "lhs", "version": 1, "portable": True, "latex": r"\sum_{n=1}^{\infty} \frac{1}{n^2}", "srepr_sha256": "sha-l", "produced_by": {"call_id": "call-1", "result_seq": 2}},
                    {"handle": "rhs@1", "name": "rhs", "version": 1, "portable": True, "latex": r"\frac{\pi^2}{6}", "srepr_sha256": "sha-r", "produced_by": {"call_id": "call-2", "result_seq": 3}},
                    {"handle": "int@1", "name": "int", "version": 1, "portable": True, "latex": "8", "str_preview": "8", "srepr_sha256": "sha-8", "unevaluated_srepr_sha256": "sha-uneval-int", "produced_by": {"call_id": "call-3", "result_seq": 4}},
                    {"handle": "val@1", "name": "val", "version": 1, "portable": True, "latex": "8", "str_preview": "8", "srepr_sha256": "sha-8", "produced_by": {"call_id": "call-3", "result_seq": 5}},
                    {"handle": "dup_a@1", "name": "dup_a", "version": 1, "portable": True, "latex": "x^2", "srepr_sha256": "sha-dup", "produced_by": {"call_id": "call-4", "result_seq": 6}},
                    {"handle": "dup_b@1", "name": "dup_b", "version": 1, "portable": True, "latex": "x^2", "srepr_sha256": "sha-dup", "produced_by": {"call_id": "call-5", "result_seq": 7}},
                ],
                "receipts": [],
                "steps": [
                    {"entry_id": "e-6", "seq": 1, "entry_type": "derivation", "summary": "Setup step", "depends_on": [], "claims": [], "badge": {"own": "verified", "effective": "verified", "label": "Verified"}},
                    {"entry_id": "e-7", "seq": 2, "entry_type": "derivation", "summary": "Superseded lemma", "depends_on": [], "superseded_by": "e-9", "claims": [], "badge": {"own": "verified", "effective": "verified", "label": "Verified"}},
                    {
                        "entry_id": "e-8", "seq": 3, "entry_type": "final_answer", "summary": "Final sum", "depends_on": ["e-7"], "claim_sha256": "c-8",
                        "claims": [
                            {"lhs": "lhs@1", "relation": "eq", "rhs": "rhs@1"},
                            {"lhs": "int@1", "relation": "eq", "rhs": "val@1"},
                            {"lhs": "dup_a@1", "relation": "eq", "rhs": "dup_b@1"},
                        ],
                        "badge": {"own": "verified", "effective": "stale", "stale": True, "label": "Stale"},
                    },
                ],
                "checks": [
                    {"check_id": "chk-1", "claim_sha256": "c-8", "claim_index": 0, "entry_id": "e-8", "math_sha256": "m-1", "name": "identity_symbolic", "outcome": "pass", "asked_by": "host", "evidence": {"residual_latex": "0", "guard_points": 5}},
                    {"check_id": "chk-2", "claim_sha256": "c-8", "claim_index": 1, "entry_id": "e-8", "math_sha256": "m-1", "name": "identity_symbolic", "outcome": "pass", "asked_by": "host", "evidence": {}},
                    {"check_id": "chk-3", "claim_sha256": "c-8", "claim_index": 2, "entry_id": "e-8", "math_sha256": "m-1", "name": "identity_symbolic", "outcome": "pass", "asked_by": "host", "evidence": {}},
                ],
                "graph": {"nodes": [], "edges": [], "legend": []},
                "artifacts": [],
            }

            def route_solve_view(route):
                resp = route.fetch()
                data = resp.json()
                data["solve"] = solve_view_override
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{solve_sid}", route_solve_view)
            page.route(f"**/api/sessions/{solve_sid}/solve/view", lambda r: r.fulfill(json=solve_view_override))
            page.locator("#session-list .session-item").nth(1).click()
            page.locator("#session-list .session-item").filter(has_text="Pkg3").click()

            expect(solve_stage.locator('[data-run-field="breakdown"]')).to_have_text("(solver 5 · verifier 1)")
            expect(solve_stage.locator('[data-testid="solve-done-heading"]')).to_have_text("Not done: 1 step stale")
            crit_li = solve_stage.locator('[data-criterion-id="final_result_tier"]')
            expect(crit_li).to_have_attribute("data-met", "false")
            expect(crit_li).to_contain_text("Open")
            assert "Met" not in crit_li.inner_text()
            rests_text = solve_stage.locator('[data-testid="solve-result-rests"]').inner_text()
            assert re.search(r"Rests on: e-7 \(superseded\), e-6 \(Verified\)", rests_text), rests_text
            assert "one-7" not in rests_text

            # Open "Why?" popover on e-8 (#29).
            solve_stage.locator('[data-testid="solve-step-card"][data-entry-id="e-8"] [data-badge-role="primary"]').click()
            why = solve_stage.locator('[data-testid="solve-why-popover"]')
            expect(why).to_be_visible()
            c1 = why.locator('[data-check-id="chk-1"]')
            expect(c1.locator('[data-testid="solve-why-check-claim"] .katex')).to_be_visible()
            expect(c1.locator('[data-testid="solve-why-check-claim"]')).to_contain_text(
                "lhs@1 from calculation call-1 vs rhs@1 from calculation call-2"
            )
            expect(c1.locator('[data-testid="solve-why-trivial-warning"]')).to_have_count(0)
            c2 = why.locator('[data-check-id="chk-2"]')
            expect(c2.locator('[data-testid="solve-why-trivial-warning"]')).to_have_count(0)
            c3 = why.locator('[data-check-id="chk-3"]')
            expect(c3.locator('[data-testid="solve-why-trivial-warning"]')).to_contain_text("Trivial (identical sides)")

            # 3. #25: Real `mode: "investigation"` session Conversation view `[L...]` links (read:true & read:false).
            with page.expect_response(lambda r: r.url.endswith("/api/sessions") and r.request.method == "POST"):
                page.locator("#new-investigation-btn").click()
            expect(page.locator("#investigation-setup")).to_be_visible()
            inv_sid = page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              const rows = (await api.listSessions()).sessions;
              return rows.find(s => s.mode === 'investigation' || s.mode === 'investigate').id;
            }""")
            paper_body = "Line 1: unit mass.\nLine 2: second assumption.\nLine 3: conclusion.\n"
            page.get_by_label("Your question").fill("Which lines?")
            page.get_by_label("Primary paper", exact=True).set_input_files(
                {"name": "notes.txt", "mimeType": "text/plain", "buffer": paper_body.encode()}
            )
            page.route(f"**/api/sessions/{inv_sid}/messages", lambda r: r.fulfill(status=202, json={"status": "running"}))
            with page.expect_response(f"**/api/sessions/{inv_sid}/upload"):
                page.get_by_role("button", name="Answer my question").click()

            def route_inv_session(route):
                resp = route.fetch()
                data = resp.json()
                assert data["mode"] == "investigation", data["mode"]
                src_id = data["sources"][0]["source_id"]
                data["running"] = False
                data["investigation"] = {
                    **(data.get("investigation") or {}),
                    "source_id": src_id,
                    "answers": [{
                        "seq": 3, "question": "Which lines?", "status": "answered",
                        "text": "Confirmed [L1] and unconfirmed [L2].",
                        "cites": [{"start": 1, "end": 1, "read": True}, {"start": 2, "end": 2, "read": False}],
                    }],
                }
                data["messages"] = [{"role": "assistant", "seq": 9, "text": "Confirmed [L1] and unconfirmed [L2]."}]
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{inv_sid}", route_inv_session)
            page.reload()
            page.locator("#session-list .session-item").filter(has=page.locator('[data-mode-tag="investigate"]')).first.click()
            expect(page.locator("#investigation-answer")).to_be_visible()
            page.get_by_role("button", name="Open in Conversation").click()
            stream = page.locator("#message-stream")
            expect(stream.locator(".line-cite:not(.line-cite--unconfirmed)")).to_have_text("L1")
            unconf = stream.locator(".line-cite.line-cite--unconfirmed")
            expect(unconf).to_have_text("L2")
            expect(unconf).to_have_attribute("title", "Opens these lines. The app could not confirm the model read them in this turn.")
            unconf.click()
            expect(page.locator("#source-reader-dialog")).to_be_visible()
            expect(page.locator("#source-reader-status")).to_contain_text("Line 2")
            page.keyboard.press("Escape")

            # 4. #24 & #26: Direct/Research `[e-N]` step citations and Proof DAG `"Not reviewed"` status.
            res_sid = page.evaluate("""async () => {
              const api = await import('/assets/api.js');
              const s = await api.createSession({ title: 'Direct integral check' });
              return s.id;
            }""")
            dag_payload = {
                "session": res_sid,
                "entries": [{
                    "entry_id": "e-1", "seq": 2, "entry_type": "derivation",
                    "summary": r"Integral step $\int_0^1 x^2\,dx = 1/3$",
                    "details": "Direct pass.", "depends_on": [],
                    "status": "Not reviewed", "review_status": "pending",
                    "verification": None, "superseded_by": None,
                }],
            }
            page.route(f"**/api/sessions/{res_sid}/dag", lambda r: r.fulfill(json=dag_payload))

            def route_res_session(route):
                resp = route.fetch()
                data = resp.json()
                data["messages"] = [{"role": "assistant", "seq": 5, "text": "See [e-1] and nonexistent [e-999]."}]
                route.fulfill(response=resp, json=data)

            page.route(f"**/api/sessions/{res_sid}", route_res_session)
            page.reload()
            page.locator("#session-list .session-item").filter(has_text="Direct integral check").click()
            expect(stream.locator('.step-cite[data-entry-id="e-1"]')).to_be_visible()
            expect(stream.locator('.step-cite[data-entry-id="e-999"]')).to_be_visible()

            # Hallucinated [e-999] must NOT switch to #tab-dag.
            if page.locator("#canvas-toggle").get_attribute("aria-expanded") != "true":
                page.locator("#canvas-toggle").click()
            page.locator("#tab-latex").click()
            stream.locator('.step-cite[data-entry-id="e-999"]').click()
            expect(page.locator("#tab-latex")).to_have_attribute("aria-selected", "true")
            expect(page.locator("#tab-dag")).to_have_attribute("aria-selected", "false")

            # Real [e-1] switches to Proof DAG and displays "Not reviewed" (never "pending").
            stream.locator('.step-cite[data-entry-id="e-1"]').click()
            expect(page.locator("#tab-dag")).to_have_attribute("aria-selected", "true")
            dag_detail = page.locator("#dag-node-detail")
            expect(dag_detail).to_contain_text("Not reviewed")
            assert "pending" not in dag_detail.inner_text().lower()
            assert "pending" not in (page.locator("#proof-dag-svg").text_content() or "").lower()

            assert not errors, errors
            print("Package 3 (#23-30) live Chromium journey passed")
