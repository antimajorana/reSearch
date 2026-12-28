"""A text-only solver turn must remain usable without a structured solve.done."""

from playwright.sync_api import expect

from h5_support import (
    FakeLlmServer, all_user_text, anthropic_text, api_json,
    assert_no_runtime_errors, has_bundled_worker, open_h5_install, open_h5_page,
)


def check_solve_discussion(browser, binary):
    _check_solve_discussion(browser, binary, worker_available=False)
    if has_bundled_worker(binary):
        _check_solve_discussion(browser, binary, worker_available=True)


def _check_solve_discussion(browser, binary, *, worker_available):
    statement = r"Compute $\int_0^1 x^2\,dx$ and explain the method."
    answer = r"The power rule gives $x^3/3+C$. Evaluating at the bounds yields $1/3$."
    question = "Why does the constant disappear?"
    follow_up = r"The constant cancels because $(1/3+C)-(0+C)=1/3$."

    def reply(path, _body, seq):
        if path == "/v1/chat/completions":
            # Deliberately omit a root, then return a correction on explicit request.
            content = (r"The only root is $x=3$." if seq == 3 else
                       r"I missed the negative root. Factoring $(x-3)(x+3)=0$ gives $x=\pm 3$.")
            return {
                "id": f"chatcmpl_{seq}", "object": "chat.completion", "model": "gpt-4.1",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content},
                             "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 22, "total_tokens": 32},
            }
        return anthropic_text("claude-haiku-4-5", answer if seq == 1 else follow_up, f"msg_solve_{seq}")

    fake = FakeLlmServer(reply)
    try:
        with open_h5_install(
            binary, api_base=fake.base_url, worker_unavailable=not worker_available,
        ) as install:
            ctx, page = open_h5_page(browser, install, width=1280, height=820)
            page.locator("#new-solve-btn").click()
            # Run immediately after paste. This must use the current symbols even
            # when the debounced prefill has not fired yet.
            page.locator("#solve-statement-input").fill(statement)
            with page.expect_response("**/solve/setup") as saved:
                page.get_by_test_id("solve-run-btn").click()
            symbols = saved.value.request.post_data_json["symbols"]
            assert any(s["name"] == "x" and "real" in s["assumptions"] for s in symbols)
            sid = saved.value.url.split("/")[-3]
            discussion = page.get_by_test_id("solve-discussion")
            latest = discussion.locator(":scope > .solve-responses > .solve-response")
            expect(latest).to_be_visible(timeout=15000)
            expect(latest).to_contain_text("The power rule gives")
            expect(latest.locator(".katex").first).to_be_visible()
            expect(latest).to_contain_text("Not independently checked")
            expect(page.get_by_test_id("solve-result-sheet")).to_have_count(0)
            assert statement in all_user_text(fake.requests[0][1])
            assert "self-contained worked solution" in str(fake.requests[0][1]["system"])
            system = str(fake.requests[0][1]["system"])
            assert ("sandboxed Python worker is unavailable" in system) == (not worker_available)
            if worker_available:
                assert any(tool["name"] == "sympy_eval" for tool in fake.requests[0][1]["tools"])

            draft = page.get_by_test_id("solve-follow-up")
            ask = page.get_by_test_id("solve-ask")
            expect(ask).to_be_disabled()
            draft.fill(question)
            page.locator("#new-explore-btn").click()
            expect(page.locator("#idea-setup-text")).to_be_visible()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(draft).to_have_value(question)
            assert len(fake.requests) == 1
            with page.expect_response("**/solve/continue") as sent:
                ask.click()
            assert sent.value.status == 202
            assert sent.value.request.post_data_json == {"note": question, "follow_up": True}
            expect(draft).to_have_value("")
            expect(latest).to_contain_text("The constant cancels", timeout=15000)
            expect(latest).to_contain_text(question)
            assert len(fake.requests) == 2
            second = all_user_text(fake.requests[1][1])
            assert question in second and answer in second
            solve = api_json(page, "GET", f"/api/sessions/{sid}")["data"]["solve"]
            assert solve["done"] is None
            assert [r["text"] for r in solve["solver_replies"]] == [answer, follow_up]
            assert solve["run_state"]["model_calls_used"] == 2

            page.reload()
            page.locator(".session-item:has([data-mode-tag=solve])").click()
            expect(latest).to_contain_text(question)
            discussion.locator("summary").click()
            expect(discussion.locator(".solve-response-history .solve-response")).to_contain_text("The power rule")
            page.set_viewport_size({"width": 390, "height": 844})
            expect(page.locator("#app-shell")).to_have_attribute("data-rail-open", "false")
            expect(draft).to_be_visible()
            assert discussion.evaluate("e => e.scrollWidth <= e.clientWidth + 1")
            assert len(fake.requests) == 2

            page.set_viewport_size({"width": 1280, "height": 820})
            page.locator("#rail-toggle").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-rail-open", "true")
            page.locator("#new-solve-btn").click()
            page.get_by_test_id("solve-solver-provider").select_option("openai")
            page.get_by_test_id("solve-solver-select").select_option("openai::gpt-4.1")
            page.locator("#solve-statement-input").fill(r"Find all real roots of $x^2=9$.")
            page.get_by_test_id("solve-run-btn").click()
            expect(latest).to_contain_text("The only root", timeout=15000)
            expect(latest).to_contain_text("Not independently checked")
            expect(discussion.locator(".solve-response-history")).to_have_count(0)
            check = discussion.get_by_role("button", name="Check the answer")
            check.click()
            note = draft.input_value()
            assert "missing solutions" in note and len(fake.requests) == 3
            draft.fill(note + " Check both signs.")
            expect(check).to_be_disabled()
            ask.click()
            expect(latest).to_contain_text("I missed the negative root", timeout=15000)
            expect(latest).to_contain_text("Not independently checked")
            assert len(fake.requests) == 4
            assert fake.requests[-1][0] == "/v1/chat/completions"
            sent_text = all_user_text(fake.requests[-1][1])
            assert "Check both signs." in sent_text and "The only root" in sent_text
            assert "power rule" not in sent_text
            expect(page.get_by_test_id("solve-result-sheet")).to_have_count(0)
            assert_no_runtime_errors(install)
            ctx.close()
    finally:
        fake.close()
