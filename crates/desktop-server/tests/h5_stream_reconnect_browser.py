"""H5 Suite (a): Active-stream SSE drop and mid-turn reconnect across all 4 modes."""

from __future__ import annotations

import re
import threading
import time
from pathlib import Path
from typing import Any

from playwright.sync_api import Browser, Locator, Page, expect

from h5_support import (
    FakeLlmServer,
    all_user_text,
    anthropic_text,
    anthropic_tool_count,
    anthropic_tools,
    api_json,
    assert_no_runtime_errors,
    drop_sse_once_and_reconnect,
    open_h5_install,
    open_h5_page,
)


def _assert_monotonic_cursors(frames: list[dict[str, Any]], fetches: list[dict[str, Any]], context: str) -> None:
    sse_ids = [int(f["sseId"]) for f in frames if int(f.get("sseId") or 0) > 0]
    assert sse_ids, f"{context}: expected non-empty SSE wire id sequence"
    for prev, nxt in zip(sse_ids, sse_ids[1:]):
        assert nxt >= prev, f"{context}: SSE id regressed {prev} -> {nxt} ({sse_ids})"
    assert sse_ids[-1] > sse_ids[0] or len(sse_ids) == 1, f"{context}: expected SSE id advance"
    seqs = [int(r.get("maxSeq") or 0) for r in fetches if int(r.get("maxSeq") or 0) > 0]
    for prev, nxt in zip(seqs, seqs[1:]):
        assert nxt >= prev, f"{context}: reconciled session seq regressed {prev} -> {nxt}"


def _wait_sse_ready(page: Page, expected_conns: int = 1) -> None:
    deadline = time.monotonic() + 10.0
    while time.monotonic() < deadline:
        ok = page.evaluate(
            "(n) => window.__h5Probe.sseConns.length >= n && window.__h5Probe.sseConns.some(c => c.opens >= 1)",
            expected_conns,
        )
        if ok:
            return
        time.sleep(0.05)
    raise AssertionError("timed out waiting for initial SSE EventSource open")


def _wait_mid_turn_approval(page: Page, call_id: str, scope: Locator | None = None) -> Locator:
    loc = (scope or page).locator(
        f'.approval-card[data-call-id="{call_id}"], [data-component="approval-card"][data-call-id="{call_id}"], [data-component="approval-card"]'
    )
    expect(loc.first).to_be_visible(timeout=12000)
    return loc.first


def _reset_probe_baseline(page: Page) -> None:
    page.evaluate(
        """() => {
          window.__h5Probe.sseFrames = [];
          window.__h5Probe.reconcileFetches = [];
          window.__h5Probe.maxSseId = 0;
        }"""
    )


def _check_research_reconnect(page: Page, ctx: Any) -> None:
    page.locator("#rail-more-menu > summary").click()
    page.locator("#new-research-btn").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")
    expect(page.locator("#composer-input")).to_be_visible()
    page.locator("#composer-provider").select_option("anthropic")
    page.locator("#composer-model").select_option("claude-haiku-4-5")

    _reset_probe_baseline(page)
    page.locator("#composer-input").fill("Run mid-turn reconnect verification in Research mode.")
    page.locator("#composer-send").click()

    card = _wait_mid_turn_approval(page, "tu_h5_research")
    _wait_sse_ready(page)
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_msgs = page.locator("#chat-messages .msg").count()

    sid = page.evaluate("() => document.querySelector('#session-list .session-item.active')?.dataset?.sessionId || ''")
    if not sid:
        sid = page.evaluate("() => new URL(window.__h5Probe.sseConns.at(-1).url, location.origin).pathname.split('/')[3]")
    rec = drop_sse_once_and_reconnect(page, ctx, sid)
    assert rec["dropped"]

    expect(page.locator('.approval-card[data-call-id="tu_h5_research"]')).to_have_count(1)
    expect(card).to_be_visible()
    assert page.locator("#chat-messages .msg").count() == pre_msgs

    card.get_by_role("button", name=re.compile(r"^Allow(\s+once)?$", re.I)).first.click()
    expect(page.locator("#chat-messages .msg.assistant").last).to_contain_text(
        "Research reconnect done", timeout=12000
    )
    expect(page.locator('.approval-card[data-call-id="tu_h5_research"]')).to_have_count(1)

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), f"Research SSE id did not advance: {pre_max_id} -> {probe['maxSseId']}"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "research")


def _check_investigate_reconnect(page: Page, ctx: Any) -> None:
    created = api_json(page, "POST", "/api/sessions", {"title": "H5 Investigate Reconnect", "mode": "investigate"})
    assert created["status"] == 200, f"create investigate failed: {created}"
    sid = created["data"]["id"]
    tex_src = "\\section{Setup}\n\\begin{theorem}\\label{thm:h5}\nFor $x>0$, $x+1/x \\ge 2$.\n\\end{theorem}\n"
    up = api_json(page, "POST", f"/api/sessions/{sid}/upload", {"files": [{"name": "h5_inv.tex", "text": tex_src}]})
    assert up["status"] == 200, f"upload failed: {up}"

    _reset_probe_baseline(page)
    page.locator(f'#session-list .session-item[data-session-id="{sid}"]').click()
    expect(page.locator("#investigation-v3-shell")).to_be_visible(timeout=10000)
    page.locator("#show-investigation-chat").click()
    expect(page.locator("#composer-input")).to_be_visible()
    page.locator("#composer-provider").select_option("anthropic")
    page.locator("#composer-model").select_option("claude-haiku-4-5")

    _wait_sse_ready(page)
    page.locator("#composer-input").fill("Write investigate trace note mid-turn.")
    page.locator("#composer-send").click()

    card = _wait_mid_turn_approval(page, "tu_h5_investigate")
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_msgs = page.locator("#chat-messages .msg").count()

    drop_sse_once_and_reconnect(page, ctx, sid)

    expect(page.locator('.approval-card[data-call-id="tu_h5_investigate"]')).to_have_count(1)
    expect(card).to_be_visible()
    assert page.locator("#chat-messages .msg").count() == pre_msgs

    card.get_by_role("button", name=re.compile(r"^Allow(\s+once)?$", re.I)).first.click()
    expect(page.locator("#chat-messages .msg.assistant").last).to_contain_text(
        "Investigate reconnect done", timeout=12000
    )
    expect(page.locator('.approval-card[data-call-id="tu_h5_investigate"]')).to_have_count(1)
    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Investigate SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "investigate")


def _check_explore_reconnect(page: Page, ctx: Any) -> None:
    created = api_json(
        page,
        "POST",
        "/api/sessions",
        {
            "mode": "explore",
            "title": "H5 Explore Reconnect",
            "text": "Investigate Krylov complexity scaling across non-Hermitian transitions.",
            "offline": True,
            "provider": "anthropic",
            "model": "claude-haiku-4-5",
        },
    )
    assert created["status"] == 200, f"create explore failed: {created}"
    sid = created["data"]["id"]

    _reset_probe_baseline(page)
    page.locator(f'#session-list .session-item[data-session-id="{sid}"]').click()
    expect(page.locator("#explore-session-stage")).to_be_visible(timeout=10000)
    _wait_sse_ready(page)

    turn_res = page.evaluate(
        """async (sid) => {
          const token = sessionStorage.getItem('re-search-token') || '';
          const resp = await fetch(`/api/sessions/${sid}/messages`, {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'Content-Type': 'application/json', ...(token ? { 'X-ReSearch-Token': token } : {}) },
            body: JSON.stringify({ prompt: 'Run Explore search tool mid-turn', provider: 'anthropic', model: 'claude-haiku-4-5' }),
          });
          return resp.status;
        }""",
        sid,
    )
    assert turn_res == 202, f"explore message POST failed: {turn_res}"

    explore_card = _wait_mid_turn_approval(
        page,
        "tu_h5_explore",
        page.locator('[data-idea-section="plan-approval"]'),
    )
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_sections = page.locator("#explore-session-stage section").count()

    drop_sse_once_and_reconnect(page, ctx, sid)

    expect(page.locator('[data-idea-section="plan-approval"] [data-component="approval-card"]')).to_have_count(1)
    expect(explore_card).to_be_visible()
    assert page.locator("#explore-session-stage section").count() == pre_sections

    explore_card.get_by_role("button", name=re.compile(r"^Deny", re.I)).first.click()
    expect(page.locator("#stream-status-pill")).not_to_contain_text("Reconnecting", timeout=12000)

    deadline = time.monotonic() + 12.0
    while time.monotonic() < deadline:
        st = api_json(page, "GET", f"/api/sessions/{sid}")
        msgs = st["data"].get("messages") or []
        if not st["data"].get("running") and any("Explore reconnect done" in (m.get("text") or "") for m in msgs):
            break
        time.sleep(0.1)
    else:
        raise AssertionError("Explore turn did not finish cleanly after post-reconnect approval interaction")

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Explore SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "explore")


def _check_solve_reconnect(page: Page, ctx: Any) -> None:
    page.locator("#new-solve-btn").click()
    expect(page.locator('[data-testid="solve-setup-card"]')).to_be_visible(timeout=10000)
    page.locator('[data-testid="solve-statement-input"]').fill("Compute $I = \\int_0^1 x^2\\,dx$.")
    page.locator('[data-testid="solve-solver-provider"]').select_option("anthropic")
    page.locator('[data-testid="solve-solver-model"]').select_option("claude-haiku-4-5")
    page.locator('[data-testid="solve-verifier-provider"]').select_option("openai")
    page.locator('[data-testid="solve-verifier-model"]').select_option("gpt-4.1")

    _reset_probe_baseline(page)
    page.locator('[data-testid="solve-run-btn"]').click()
    expect(page.locator('[data-testid="solve-workspace"]')).to_be_visible(timeout=10000)

    solve_card = _wait_mid_turn_approval(
        page,
        "tu_h5_solve",
        page.locator('#solve-session-stage'),
    )
    _wait_sse_ready(page)
    sid = page.evaluate("() => new URL(window.__h5Probe.sseConns.at(-1).url, location.origin).pathname.split('/')[3]")
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")

    drop_sse_once_and_reconnect(page, ctx, sid)

    expect(
        page.locator('#solve-session-stage [data-component="approval-card"], #solve-session-stage .approval-card')
    ).to_have_count(1)
    expect(solve_card).to_be_visible()

    solve_card.get_by_role("button", name=re.compile(r"^Deny", re.I)).first.click()
    deadline = time.monotonic() + 12.0
    while time.monotonic() < deadline:
        st = api_json(page, "GET", f"/api/sessions/{sid}")
        msgs = st["data"].get("messages") or []
        if not st["data"].get("running") and any("Solve reconnect done" in (m.get("text") or "") for m in msgs):
            break
        time.sleep(0.1)
    else:
        raise AssertionError("Solve turn did not finish cleanly after post-reconnect approval interaction")

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Solve SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "solve")


def check_h5_stream_reconnect(browser: Browser, binary: Path) -> None:
    def _mock_handler(_path: str, body: dict[str, Any], seq: int) -> dict[str, Any]:
        prompt = all_user_text(body)
        tcount = anthropic_tool_count(body)
        if "Research mode" in prompt:
            if tcount == 0:
                return anthropic_tools("claude-haiku-4-5", [("tu_h5_research", "fs_write", {"path": "h5_r.txt", "content": "ok"})], f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", "Research reconnect done.", f"m_{seq}")
        if "investigate trace note" in prompt:
            if tcount == 0:
                return anthropic_tools("claude-haiku-4-5", [("tu_h5_investigate", "fs_write", {"path": "h5_i.txt", "content": "ok"})], f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", "Investigate reconnect done.", f"m_{seq}")
        if "Explore search tool" in prompt:
            if tcount == 0:
                return anthropic_tools(
                    "claude-haiku-4-5",
                    [("tu_h5_explore", "idea_search", {"queries": [{"qid": "q1", "provider": "theoremsearch", "q": "Krylov complexity"}]})],
                    f"m_{seq}",
                )
            return anthropic_text("claude-haiku-4-5", "Explore reconnect done.", f"m_{seq}")
        if "int_0^1" in prompt or "Continue Solve" in prompt or tcount >= 0:
            if tcount == 0:
                return anthropic_tools(
                    "claude-haiku-4-5",
                    [("tu_h5_solve", "literature_search", {"query": "polynomial integral", "limit": 2})],
                    f"m_{seq}",
                )
            return anthropic_text("claude-haiku-4-5", "Solve reconnect done: $I = 1/3$.", f"m_{seq}")
        return anthropic_text("claude-haiku-4-5", "Fallback ok.", f"m_{seq}")

    llm = FakeLlmServer(_mock_handler)
    try:
        with open_h5_install(binary, api_base=llm.base_url) as install:
            ctx, page = open_h5_page(browser, install, auto_approve=False)
            try:
                _check_research_reconnect(page, ctx)
                _check_investigate_reconnect(page, ctx)
                _check_explore_reconnect(page, ctx)
                _check_solve_reconnect(page, ctx)
                assert_no_runtime_errors(install)
            finally:
                ctx.close()
    finally:
        llm.close()
    print("H5(a) active-stream SSE reconnect passed across Research, Investigate, Explore, and Solve")
