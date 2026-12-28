"""Use real desktop routes and a scripted OpenAI-compatible provider on loopback."""

import json
from threading import Event

from playwright.sync_api import expect

from h5_support import (
    FakeLlmServer, all_user_text, api_json, assert_no_runtime_errors, configure_providers,
    open_h5_install, open_h5_page,
)


IDEA = "Boundary scaling for the entanglement entropy of gapped lattice systems"
PAPER = r"""\documentclass{article}
\begin{document}
\section{Main result}
Let $a,b>0$.
By expanding the nonnegative square $(a-b)^2$,
we obtain $(a+b)^2 \ge 4ab$.
\end{document}"""


def plan_call():
    plan = {
        "restatement": "Check the boundary scaling law for gapped systems.",
        "assumptions": ["Local couplings and a uniform spectral gap."],
        "subclaims": [{"text": "Entropy scales with the size of the boundary.", "idea_quote": "Boundary scaling"}],
        "terms": [{"term": "area law", "aliases": ["boundary law"]}],
        "perspectives": [
            {"kind": "exact", "question": "Is there a general bound?",
             "queries": [{"provider": "arxiv", "q": "area law gapped systems"}]},
            {"kind": "other_names", "question": "Which aliases are used?",
             "queries": [{"provider": "inspire", "q": "boundary law gapped lattice"}]},
        ],
        "questions": [], "exclusions": [],
    }
    return {"role": "assistant", "content": None, "tool_calls": [
        {"id": "call_a", "type": "function",
         "function": {"name": "record_idea_brief", "arguments": json.dumps(plan)}},
    ]}


def tool_call(call_id, name, args):
    return {"role": "assistant", "content": None, "tool_calls": [
        {"id": call_id, "type": "function", "function": {"name": name, "arguments": json.dumps(args)}},
    ]}


def check_problem_solving_modes(browser, binary):
    release = Event()
    results = [
        r"### Calculation" + "\n" + r"The maximum is $1/4$ since $x(1-x)=1/4-(x-1/2)^2$.",
        "I could not produce a verdict.",
        r"Equality holds exactly at $x=1/2$.",
        json.dumps({"verdict": "accepted", "summary": "The equality condition follows."}),
        r"The result assumes **positive** $a$ and $b$ [L4-L6].",
        r"Equality occurs at $a=b$.",
        plan_call(),
        "### A simple case\n- Start with a **product state**.\n- Its entropy is $S=0$.",
        "With nearest-neighbour couplings, check the correlations across the cut.",
        tool_call("call_b", "idea_search", {"queries": [
            {"qid": "q-chat-1", "provider": "arxiv", "q": "area law", "max_results": 2},
        ]}),
        tool_call("call_c", "idea_fetch_papers", {"keys": ["arxiv:2502.00009"]}),
        "I will continue without fetching the paper.",
    ]

    def reply(_path, _body, seq):
        if seq == 8:
            release.wait(timeout=12)
        value = results[seq - 1] if seq <= len(results) else "Unexpected extra model call."
        msg = value if isinstance(value, dict) else {"role": "assistant", "content": value}
        return {
            "id": f"chatcmpl_{seq}", "object": "chat.completion", "model": "gpt-4.1",
            "choices": [{"index": 0, "message": msg, "finish_reason": "tool_calls" if "tool_calls" in msg else "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 24, "total_tokens": 36},
        }

    fake = FakeLlmServer(reply)
    try:
        with open_h5_install(binary, api_base=fake.base_url) as install:
            ctx, page = open_h5_page(browser, install, width=1280, height=875, auto_approve=True)
            page.set_default_timeout(15000)
            page.locator("#composer-provider").select_option("openai")
            page.locator("#composer-model").select_option("gpt-4.1")
            composer = page.locator("#composer-input")
            composer.fill("Find the maximum of $x(1-x)$ over the reals.")
            page.locator("#composer-send").click()
            check = page.get_by_role("button", name="Draft a follow-up check")
            expect(check).to_be_visible(timeout=15000)
            assert len(fake.requests) == 2
            expect(page.locator(".msg-assistant-body").last).to_contain_text("The maximum")
            expect(page.locator(".verdict-card")).to_contain_text("did not return a usable review")
            composer.fill("A draft in progress")
            check.click()
            expect(composer).to_have_value("A draft in progress")
            composer.fill("")
            check.click()
            assert "Check the previous answer" in composer.input_value() and len(fake.requests) == 2
            composer.fill("When is the maximum attained?")
            page.locator("#composer-send").click()
            expect(page.locator(".verdict-card.is-verified")).to_be_visible(timeout=15000)
            assert len(fake.requests) == 4
            assert "I could not produce a verdict" not in json.dumps(fake.requests[2][1])

            page.locator("#new-investigation-btn").click()
            picker = page.locator("#investigation-file")
            expect(picker).to_be_enabled()
            page.get_by_test_id("investigate-model-provider").select_option("openai")
            page.get_by_test_id("investigate-model-select").select_option("openai::gpt-4.1")
            picker.set_input_files({"name": "test-paper.tex", "mimeType": "text/plain", "buffer": PAPER.encode()})
            page.locator("#investigation-question").fill("What are the assumptions of the inequality?")
            with page.expect_response("**/messages") as sent:
                page.locator("#investigation-setup [type=submit]").click()
            sid = sent.value.url.split("/")[-2]
            card = page.locator("#investigation-answer")
            link = card.locator(".line-cite")
            expect(link).to_have_attribute("data-read", "true", timeout=15000)
            assert len(fake.requests) == 5
            assert "4\tLet $a,b>0$." in all_user_text(fake.requests[4][1])
            link.click()
            expect(page.locator("#source-reader-dialog")).to_be_visible()
            expect(page.locator("#source-reader-body")).to_contain_text("nonnegative square")
            page.locator("#source-reader-close").click()
            composer.fill("Where does equality occur?")
            page.locator("#composer-send").click()
            expect(card).to_contain_text("No traceable line citations", timeout=15000)
            card.get_by_role("button", name="Find supporting lines").click()
            assert "Where does equality occur?" in composer.input_value() and len(fake.requests) == 6
            paper = api_json(page, "GET", f"/api/sessions/{sid}")["data"]["investigation"]
            assert paper["answers"][0]["cites"] == [{"start": 4, "end": 6, "read": True}]

            page.locator("#new-explore-btn").click()
            page.locator("#idea-setup-text").fill(IDEA)
            page.locator("#idea-setup-offline").check()
            page.get_by_test_id("explore-model-provider").select_option("openai")
            page.get_by_test_id("explore-model-select").select_option("openai::gpt-4.1")
            page.locator("#idea-setup-submit").click()
            stage = page.locator("#explore-session-stage")
            stage.locator('[data-action="start-next-stage"]').click()
            test = stage.get_by_role("button", name="Test the idea")
            expect(test).to_be_visible(timeout=15000)
            expect(stage).to_contain_text("No library matches")
            expect(stage).not_to_contain_text("nothing was searched")
            assert fake.requests[6][1]["tool_choice"] == "required"
            expect(stage.locator('[data-action="prepare-plan"]')).to_have_count(0)
            test.click()
            field = stage.locator(".idea-chat-input")
            assert "concrete example" in field.input_value() and len(fake.requests) == 7
            send = stage.locator('[data-action="send-explore-message"]')
            with page.expect_response("**/messages"):
                send.click()
            stage.locator('[data-explore-view="explore"]').click()
            release.set()
            stage.locator('[data-explore-view="conversation"]').click()
            expect(stage.locator(".idea-chat-msg-body li strong")).to_have_text("product state", timeout=15000)
            expect(send).to_be_enabled()
            assert "uniform spectral gap" in json.dumps(fake.requests[7][1])
            assert "tool_choice" not in fake.requests[7][1]
            field.fill("Focus on nearest-neighbour couplings.")
            stage.locator('[data-explore-view="explore"]').click()
            stage.locator('[data-sharpen-field="restatement"]').fill("Limit this to spin chains.")
            with page.expect_response("**/idea/answer") as saved:
                stage.locator('[data-action="save-sharpen-edits"]').click()
            assert saved.value.status == 200
            assert saved.value.request.post_data_json["restatement"] == "Limit this to spin chains."
            assert saved.value.json()["idea"]["sharpened_idea"]["restatement"] == "Limit this to spin chains."
            stage.locator('[data-explore-view="conversation"]').click()
            expect(field).to_have_value("Focus on nearest-neighbour couplings.")
            send.click()
            expect(stage).to_contain_text("correlations across the cut", timeout=15000)
            assert "Limit this to spin chains." in all_user_text(fake.requests[8][1])
            assert "library-only" in json.dumps(fake.requests[7][1])

            # A remote search must be refused in a library-only session. The
            # subsequent paper lookup needs an explicit, visible decision.
            configure_providers(page, auto_approve=False)
            field.fill("Check the paper in my library.")
            send.click()
            waiting = stage.locator(".approval-card[data-call-id]")
            expect(waiting).to_contain_text("arxiv:2502.00009", timeout=15000)
            expect(waiting).to_be_visible()
            assert len(fake.requests) == 11
            request_id = waiting.get_attribute("data-call-id")
            stage.locator('[data-explore-view="explore"]').click()
            expect(waiting).to_be_visible()
            page.reload()
            page.locator(".session-item:has([data-mode-tag=explore])").first.click()
            expect(waiting).to_have_attribute("data-call-id", request_id)
            expect(waiting).to_be_visible()
            stage.locator('[data-explore-view="conversation"]').click()
            with page.expect_response("**/approvals/*") as approval:
                waiting.get_by_role("button", name="Decline").click()
            assert approval.value.status == 200
            decision = approval.value.request.post_data_json
            assert decision["approved"] is False and decision["approve_for_session"] is False
            expect(waiting).to_have_count(0)
            expect(stage).to_contain_text("without fetching the paper", timeout=15000)
            expect(send).to_be_enabled()
            assert len(fake.requests) == len(results)
            assert all(path == "/v1/chat/completions" for path, _ in fake.requests)
            assert_no_runtime_errors(install)
            ctx.close()
    finally:
        release.set()
        fake.close()
