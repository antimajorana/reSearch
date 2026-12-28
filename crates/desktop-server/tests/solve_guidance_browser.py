"""Exercise deliberate pauses, user steering and recovery with a scripted API."""

import json

from copy import deepcopy

from playwright.sync_api import expect

from h5_support import CONNECTED_MODELS_FIXTURE, FakeLlmServer, all_user_text, api_json, assert_no_runtime_errors, open_h5_install, open_h5_page


PROBLEM = r"For continuous $f$ on $[0,1]$, find $\lim_{n\to\infty} n\int_0^1 x^n f(x)\,dx$."
METHODS = (
    "### 1. Split the interval\n"
    r"Separate a small interval near $1$ from the rest. Continuity controls the first part, "
    r"and geometric decay controls the other." "\n\n"
    "### 2. Change variables\n"
    r"Use $t=x^{n+1}$ and dominated convergence. This is shorter if you are comfortable with that theorem."
    "\n\nI suggest the first method to see where continuity matters. Which would you like to try?"
)


def check_solve_guidance(browser, binary, capture=None):
    results = [
        METHODS,
        r"Choose $\delta>0$ so that $|f(x)-f(1)|<\varepsilon$ for $1-\delta<x\leq 1$. "
        "This uses continuity at the endpoint. How would you bound the remaining interval?",
        "The choice of delta depends on epsilon, but it does not depend on n.",
        r"Your bound is valid because $x^n$ is increasing on $[0,1]$. "
        r"To apply it to the full integrand, also use $|f(x)|\leq M$ where $M=\max_{[0,1]} |f|$.",
        "The contribution away from the endpoint vanishes by geometric decay. Shall we handle the endpoint?",
        {"role": "assistant", "content": None, "tool_calls": [
            {"id": "bad-tool", "type": "function", "function": {"name": "solve_finish", "arguments": "{}"}},
        ]},
        "So far the remaining issue is the endpoint estimate.",
        "Another option is to use integration by parts if f has enough regularity. Can you justify that here?",
        "For a constant function the integral reduces to a power integral. Can you evaluate it?",
        r"Writing $f(x)=c$ gives $n\int_0^1 x^nf(x)\,dx=nc\int_0^1 x^n\,dx$. "
        "Pulling out the constant keeps the factor of n. Would you like to evaluate the integral?",
        "The substitution follows for constant f. Nothing here proves the general case.",
        "A function need not be constant to be continuous. What would happen for f(x)=x?",
    ]

    def reply(_path, _body, seq):
        value = results[seq - 1] if seq <= len(results) else "Unexpected extra model call"
        message = value if isinstance(value, dict) else {"role": "assistant", "content": value}
        return {
            "id": f"chatcmpl_{seq}", "object": "chat.completion", "model": _body.get("model", "gpt-4.1"),
            "choices": [{"index": 0, "message": message,
                         "finish_reason": "tool_calls" if "tool_calls" in message else "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 24, "total_tokens": 36},
        }

    fake = FakeLlmServer(reply)
    try:
        with open_h5_install(binary, api_base=fake.base_url) as install:
            ctx, page = open_h5_page(browser, install, width=1280, height=920, auto_approve=True)
            page.set_default_timeout(12000)
            models = deepcopy(CONNECTED_MODELS_FIXTURE)
            openai = next(p for p in models["providers"] if p["id"] == "openai")
            openai["catalog"].append(dict(openai["catalog"][0], id="gpt-4.1-mini",
                                          base_id="gpt-4.1-mini", label="GPT-4.1 mini", default=False))
            page.route("**/api/models*", lambda route: route.fulfill(json=models))
            page.reload()
            page.locator("#new-solve-btn").click()
            page.get_by_test_id("solve-solver-provider").select_option("openai")
            page.get_by_test_id("solve-solver-select").select_option("openai::gpt-4.1")
            page.locator("#solve-statement-input").fill(PROBLEM)
            page.get_by_test_id("solve-work-together").check()
            page.get_by_test_id("solve-verifier-provider").select_option("openai")
            page.get_by_test_id("solve-verifier-select").select_option("openai::gpt-4.1-mini")
            run = page.get_by_test_id("solve-run-btn")
            expect(run).to_have_text("Compare approaches")
            if capture:
                capture(page, "setup")
            with page.expect_response("**/solve/setup") as saved:
                run.click()
            assert saved.value.status == 200, saved.value.text()
            assert saved.value.json()["view"]["setup"]["work_together"] is True
            sid = saved.value.url.split("/")[-3]
            panel = page.get_by_test_id("solve-guidance")
            field = page.get_by_test_id("solve-steer")
            send = page.get_by_test_id("solve-steer-send")
            latest = panel.locator(":scope > .solve-responses > .solve-response")

            def view():
                return api_json(page, "GET", f"/api/sessions/{sid}/solve/view")["data"]

            expect(latest).to_contain_text("Split the interval", timeout=15000)
            expect(send).to_be_disabled()
            assert len(fake.requests) == 1
            assert "Compare approaches only" in json.dumps(fake.requests[0][1])
            assert "continuous" in all_user_text(fake.requests[0][1])
            assert view()["run_state"]["running"] is False
            assert view()["done"] is None
            expect(page.locator('#solve-session-stage [data-run-action="continue"]')).to_have_count(0)
            options = panel.locator(".solve-guidance-choices button")
            expect(options).to_have_count(2)
            expect(panel.get_by_role("button", name="Revise step", exact=True)).to_have_count(0)
            if capture:
                capture(page, "options")
            options.first.click()
            direction = field.input_value() + " Avoid measure theory."
            field.fill(direction)
            expect(options.last).to_be_disabled()
            page.locator("#new-explore-btn").click()
            expect(page.locator("#idea-setup-text")).to_be_visible()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(field).to_have_value(direction)
            assert len(fake.requests) == 1
            send.click()
            expect(latest).to_contain_text("remaining interval", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            assert len(fake.requests) == 2
            assert "exactly one meaningful" in json.dumps(fake.requests[1][1])
            assert direction in all_user_text(fake.requests[1][1])
            if capture:
                capture(page, "step")
            page.reload()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(panel.locator(".solve-direction")).to_contain_text("Avoid measure theory")
            panel.get_by_role("button", name="Explain", exact=True).click()
            field.fill("Does the size of the interval depend on n?")
            assert len(fake.requests) == 2
            send.click()
            expect(latest).to_contain_text("depends on epsilon", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            panel.get_by_role("button", name="Check my work").click()
            field.fill(r"Can I use $x^n\le (1-\delta)^n$ away from the endpoint?")
            send.click()
            expect(latest).to_contain_text("Your bound is valid", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            assert len(fake.requests) == 4
            assert "Avoid measure theory" in all_user_text(fake.requests[3][1])
            if capture:
                capture(page, "check")
            send.click()
            expect(latest).to_contain_text("contribution away", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 2
            assert len(fake.requests) == 5
            panel.get_by_role("button", name="Recap", exact=True).click()
            field.fill("Which estimate is missing?")
            send.click()
            expect(panel.locator('[role="alert"]')).to_contain_text("No tool ran", timeout=15000)
            expect(field).to_have_value("Which estimate is missing?")
            assert len(fake.requests) == 6 and view()["done"] is None
            assert view()["guidance"]["step_count"] == 2
            send.click()
            expect(latest).to_contain_text("remaining issue", timeout=15000)
            expect(send).to_be_enabled()
            expect(field).to_have_value("")
            expect(send).to_have_text("Take next step")
            assert view()["guidance"]["step_count"] == 2
            assert len(fake.requests) == 7 and all(not body.get("tools") for _, body in fake.requests)
            assert view()["run_state"]["model_calls_used"] == 7
            page.set_viewport_size({"width": 390, "height": 844})
            assert panel.evaluate("e => e.scrollWidth <= e.clientWidth + 1")
            if capture:
                capture(page, "mobile")
            page.set_viewport_size({"width": 1280, "height": 920})
            panel.get_by_role("button", name="Other approaches").click()
            send.click()
            expect(latest).to_contain_text("integration by parts", timeout=15000)
            expect(send).to_be_disabled()
            expect(options).to_have_count(0)
            assert view()["guidance"]["step_count"] == 0
            assert "Compare approaches only" in json.dumps(fake.requests[7][1])
            field.fill("Assume f is constant for a warm-up.")
            send.click()
            expect(latest).to_contain_text("power integral", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            assert "Assume f is constant" in view()["guidance"]["direction"]
            panel.get_by_role("button", name="Revise step", exact=True).click()
            expect(send).to_be_disabled()
            field.fill("Please show the factor of n explicitly when pulling out the constant.")
            send.click()
            expect(latest).to_contain_text("Pulling out the constant", timeout=15000)
            expect(latest).to_contain_text("Step 1 · Revised")
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            assert "Revisit the current mathematical step" in json.dumps(fake.requests[9][1])
            assert "power integral" in all_user_text(fake.requests[9][1])
            earlier = panel.locator("details.solve-response-history")
            earlier.locator("summary").click()
            expect(earlier).to_contain_text("power integral")
            earlier.locator("summary").click()
            if capture:
                capture(page, "revision")
            page.get_by_role("button", name="Edit setup").click()
            expect(page.get_by_test_id("solve-work-together")).to_be_checked()
            page.get_by_test_id("solve-full-cap").fill("30")
            run.click()
            expect(panel.locator(".solve-direction")).to_contain_text("Assume f is constant")
            expect(page.get_by_role("button", name="Edit setup")).to_be_visible()
            assert view()["run_state"]["model_calls_max"] == 30
            assert view()["guidance"]["step_count"] == 1
            # Save a result and a local counterexample without spending a model call.
            latest.get_by_role("button", name="Add note").click()
            panel.get_by_label("Note category").select_option("result")
            panel.get_by_label("Notebook entry").fill("Bound M is finite by compactness")
            panel.get_by_role("button", name="Save note").click()
            expect(panel.locator(".solve-book-card")).to_contain_text("Bound M")
            panel.get_by_role("button", name="Check algebra").click()
            # This polynomial has no bearing on the accepted compactness bound.
            panel.get_by_label("Link to exchange", exact=False).uncheck()
            panel.get_by_label("Polynomial equality").fill("(x+1)^2=x^2+1")
            panel.get_by_role("button", name="Check and save").click()
            expect(panel.locator(".solve-book-card")).to_contain_text("disagree at")
            panel.get_by_role("button", name="Evaluate", exact=True).click()
            for score in panel.locator(".solve-book-rating select").all():
                score.select_option("2")
            panel.get_by_label("Evaluation comment").fill("private evaluation marker")
            panel.get_by_role("button", name="Save evaluation").click()
            expect(panel.locator(".solve-book")).to_contain_text("8/8")
            assert len(fake.requests) == 10
            panel.get_by_role("button", name="Second opinion", exact=True).click()
            expect(send).to_be_enabled()
            send.click()
            expect(latest).to_contain_text("Nothing here proves", timeout=15000)
            expect(send).to_be_enabled()
            assert view()["guidance"]["step_count"] == 1
            review = fake.requests[10][1]
            assert review["model"] == "gpt-4.1-mini"
            assert "Bound M is finite" in all_user_text(review)
            assert "Not an identity" in all_user_text(review)
            assert "step_to_review" in all_user_text(review)
            assert "private evaluation marker" not in json.dumps(review)
            # Changing branches keeps the human draft and isolates new notes.
            field.fill("Resume on Main")
            latest.get_by_role("button", name="Branch here").click()
            panel.get_by_label("Branch name").fill("Linear case")
            panel.get_by_role("button", name="Create branch").click()
            expect(panel.get_by_role("button", name="Branches · Linear case")).to_be_visible()
            expect(field).to_have_value("")
            latest.get_by_role("button", name="Add note").click()
            panel.get_by_label("Notebook entry").fill("Does this hold for linear functions?")
            panel.get_by_role("button", name="Save note").click()
            expect(panel.locator(".solve-book")).to_contain_text("linear functions")
            panel.get_by_role("button", name="Challenge me").click()
            field.fill("Continuity implies constancy.")
            send.click()
            expect(latest).to_contain_text("need not be constant", timeout=15000)
            expect(send).to_be_enabled()
            assert fake.requests[11][1]["model"] == "gpt-4.1"
            assert "linear functions" in all_user_text(fake.requests[11][1])
            assert view()["guidance"]["step_count"] == 1
            panel.get_by_role("button", name="Branches · Linear case").click()
            panel.get_by_role("button", name="Switch branch").click()
            expect(field).to_have_value("Resume on Main")
            expect(latest).to_contain_text("Nothing here proves")
            page.reload()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(panel.get_by_role("button", name="Notebook (2)")).to_be_visible()
            assert view()["guidance"]["notebook"]["active"] == 0
            assert view()["run_state"]["model_calls_used"] == 12
            panel.get_by_role("button", name="Check algebra").click()
            panel.get_by_label("Polynomial equality").fill("x^2>0")
            panel.get_by_label("Test values").fill("x=0")
            panel.get_by_label("Assumptions for this check").fill("All real x")
            panel.get_by_role("button", name="Check and save").click()
            expect(panel.locator(".solve-book")).to_contain_text("Fails at x=0")
            expect(panel.get_by_role("button", name="Notebook (3) · 1 to review")).to_be_visible()
            assert view()["guidance"]["notebook"]["items"][0]["stale"]
            assert len(fake.requests) == 12
            page.get_by_role("button", name="Edit setup").click()
            page.get_by_test_id("solve-work-together").uncheck()
            run.click()
            expect(panel).to_have_count(0)
            discussion = page.get_by_test_id("solve-discussion")
            expect(discussion).to_contain_text("Nothing here proves")
            discussion.locator("details.solve-response-history > summary").click()
            expect(discussion).to_contain_text("Pulling out the constant")
            assert len(fake.requests) == 12
            page.locator("#new-solve-btn").click()
            page.locator(".solve-benchmarks summary").click()
            page.get_by_label("Benchmark problem", exact=True).select_option("2")
            page.get_by_role("button", name="Load problem").click()
            expect(page.get_by_test_id("solve-work-together")).to_be_checked()
            assert "intermediate states" in page.locator("#solve-statement-input").input_value()
            assert "42" not in page.locator("#solve-statement-input").input_value()
            assert len(fake.requests) == 12
            assert_no_runtime_errors(install)
            ctx.close()
    finally:
        fake.close()
