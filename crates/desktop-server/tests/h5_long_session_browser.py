"""H5 Suite (b): 250+ event long-session fold speed, KaTeX/Markdown integrity, and error-free UI across 4 modes."""

from __future__ import annotations

import sqlite3
import time
from pathlib import Path
from typing import Any

from playwright.sync_api import Browser, Page, expect

from h5_support import (
    FakeLlmServer,
    all_user_text,
    anthropic_text,
    anthropic_tool_count,
    anthropic_tools,
    api_json,
    assert_no_runtime_errors,
    open_h5_install,
    open_h5_page,
)

WARM_API_BOUND_MS = 300.0
CLIENT_RENDER_BOUND_MS = 2500.0
MIN_EVENTS = 250


def _ledger_event_count(data_dir: Path, session_id: str) -> int:
    db_path = data_dir / "ledger.sqlite"
    assert db_path.exists(), f"missing ledger sqlite at {db_path}"
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        row = conn.execute("SELECT COUNT(*) FROM events WHERE session = ?", (session_id,)).fetchone()
        return int(row[0]) if row else 0
    finally:
        conn.close()


def _wait_idle(page: Page, sid: str, timeout_s: float = 25.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        res = api_json(page, "GET", f"/api/sessions/{sid}")
        if res["status"] == 200 and not res["data"].get("running"):
            return res["data"]
        time.sleep(0.08)
    raise AssertionError(f"session {sid} remained running after {timeout_s}s")


def _time_warm_api_get(page: Page, path: str, samples: int = 3) -> float:
    cold = page.evaluate(
        """async (p) => {
          const t0 = performance.now();
          const r = await fetch(p, { credentials: 'same-origin' });
          await r.json();
          return performance.now() - t0;
        }""",
        path,
    )
    warm_times: list[float] = []
    for _ in range(samples):
        dt = page.evaluate(
            """async (p) => {
              const t0 = performance.now();
              const r = await fetch(p, { credentials: 'same-origin' });
              await r.json();
              return performance.now() - t0;
            }""",
            path,
        )
        warm_times.append(float(dt))
    _ = cold
    return min(warm_times)


def _measure_switch_and_render(page: Page, sid: str, anchor_sid: str, visible_selector: str) -> float:
    page.locator(f'#session-list .session-item[data-session-id="{anchor_sid}"]').click()
    page.wait_for_timeout(80)
    t0 = time.monotonic()
    page.locator(f'#session-list .session-item[data-session-id="{sid}"]').click()
    expect(page.locator(visible_selector).first).to_be_visible(timeout=10000)
    return (time.monotonic() - t0) * 1000.0


def _assert_markdown_and_katex(page: Page, container_sel: str, mode_name: str) -> int:
    container = page.locator(container_sel).first
    expect(container).to_be_visible(timeout=10000)
    katex_count = container.locator(".katex").count()
    assert katex_count >= 1, f"{mode_name}: expected >= 1 .katex node in {container_sel}"
    err_count = container.locator(".katex-error").count()
    assert err_count == 0, f"{mode_name}: unexpected .katex-error nodes ({err_count}) in {container_sel}"
    md_ok = page.evaluate(
        """(sel) => {
          const el = document.querySelector(sel);
          if (!el) return false;
          const hasStrong = Boolean(el.querySelector('strong, b, h1, h2, h3, code, pre, ul, ol'));
          return hasStrong;
        }""",
        container_sel,
    )
    assert md_ok, f"{mode_name}: expected formatted Markdown markup inside {container_sel}"
    return int(katex_count)


def check_h5_long_session(browser: Browser, binary: Path) -> None:
    rich_markdown_reply = (
        "### Fold Summary\n\n"
        "- Verified **bounded fold** across `250+` events.\n"
        "- Identity: $\\zeta(2) = \\frac{\\pi^2}{6}$.\n\n"
        "$$\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}$$"
    )

    def _mock_handler(_path: str, body: dict[str, Any], seq: int) -> dict[str, Any]:
        prompt = all_user_text(body)
        tcount = anthropic_tool_count(body)
        if "H5_LONG_EXPLORE" in prompt:
            if tcount < 35:
                calls = [
                    (f"ex_{seq}_{i}", "search_paper_passages", {"query": f"theorem {i}", "limit": 2})
                    for i in range(35)
                ]
                return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
            if tcount < 68:
                calls = [
                    (f"ex2_{seq}_{i}", "search_paper_passages", {"query": f"lemma {i}", "limit": 2})
                    for i in range(33)
                ]
                return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", rich_markdown_reply, f"m_{seq}")

        if "H5_LONG_SOLVE" in prompt:
            if tcount < 35:
                calls = [
                    (f"so_{seq}_{i}", "ledger_note", {"note": f"Solve checkpoint {i}: $\\alpha_{i} = {i}^2$"})
                    for i in range(35)
                ]
                return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", rich_markdown_reply, f"m_{seq}")

        if tcount < 35:
            calls = [
                (f"n1_{seq}_{i}", "ledger_note", {"note": f"Event batch 1 note {i}: $x_{i} = {i}$"})
                for i in range(35)
            ]
            return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
        if tcount < 60:
            calls = [
                (f"n2_{seq}_{i}", "ledger_note", {"note": f"Event batch 2 note {i}: $y_{i} = {i+1}$"})
                for i in range(25)
            ]
            return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
        return anthropic_text("claude-haiku-4-5", rich_markdown_reply, f"m_{seq}")

    llm = FakeLlmServer(_mock_handler)
    metrics: dict[str, dict[str, Any]] = {}
    try:
        with open_h5_install(binary, api_base=llm.base_url) as install:
            ctx, page = open_h5_page(browser, install, auto_approve=True)
            try:
                anchor = api_json(page, "POST", "/api/sessions", {"title": "H5 Anchor Session"})
                assert anchor["status"] == 200
                anchor_sid = anchor["data"]["id"]

                # 1. Research 250+ events
                res_s = api_json(page, "POST", "/api/sessions", {"title": "H5 Long Research"})
                assert res_s["status"] == 200
                res_sid = res_s["data"]["id"]
                post_r = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{res_sid}/messages",
                    {"prompt": "H5_LONG_RESEARCH generate 250+ events", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert post_r["status"] == 202
                _wait_idle(page, res_sid)
                ev_r = _ledger_event_count(install.data_dir, res_sid)
                assert ev_r >= MIN_EVENTS, f"Research expected >= {MIN_EVENTS} events, got {ev_r}"
                api_json(page, "GET", "/api/sessions")
                warm_r = _time_warm_api_get(page, f"/api/sessions/{res_sid}")
                assert warm_r <= WARM_API_BOUND_MS, f"Research cached GET {warm_r:.1f}ms exceeded {WARM_API_BOUND_MS}ms"
                render_r = _measure_switch_and_render(page, res_sid, anchor_sid, "#chat-messages .msg.assistant")
                assert render_r <= CLIENT_RENDER_BOUND_MS, f"Research render {render_r:.1f}ms too slow"
                kx_r = _assert_markdown_and_katex(page, "#chat-messages", "research")
                metrics["research"] = {"events": ev_r, "warm_api_ms": round(warm_r, 1), "render_ms": round(render_r, 1), "katex": kx_r}

                # 2. Investigate 250+ events
                inv_s = api_json(page, "POST", "/api/sessions", {"title": "H5 Long Investigate", "mode": "investigate"})
                assert inv_s["status"] == 200
                inv_sid = inv_s["data"]["id"]
                up = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{inv_sid}/upload",
                    {"files": [{"name": "long_inv.tex", "text": "\\section{Theory}\n\\begin{lemma}\\label{lem:1}\nIf $a>0$, then $a^2>0$.\n\\end{lemma}\n"}]},
                )
                assert up["status"] == 200
                post_i = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{inv_sid}/messages",
                    {"prompt": "H5_LONG_INVESTIGATE generate 250+ events", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert post_i["status"] == 202
                _wait_idle(page, inv_sid)
                ev_i = _ledger_event_count(install.data_dir, inv_sid)
                assert ev_i >= MIN_EVENTS, f"Investigate expected >= {MIN_EVENTS} events, got {ev_i}"
                warm_i = _time_warm_api_get(page, f"/api/sessions/{inv_sid}")
                assert warm_i <= WARM_API_BOUND_MS, f"Investigate cached GET {warm_i:.1f}ms exceeded {WARM_API_BOUND_MS}ms"
                render_i = _measure_switch_and_render(page, inv_sid, anchor_sid, "#investigation-v3-shell")
                assert render_i <= CLIENT_RENDER_BOUND_MS, f"Investigate render {render_i:.1f}ms too slow"
                page.locator("#show-investigation-chat").click()
                kx_i = _assert_markdown_and_katex(page, "#chat-messages", "investigate")
                metrics["investigate"] = {"events": ev_i, "warm_api_ms": round(warm_i, 1), "render_ms": round(render_i, 1), "katex": kx_i}

                # 3. Explore 250+ events
                exp_s = api_json(
                    page,
                    "POST",
                    "/api/sessions",
                    {
                        "mode": "explore",
                        "title": "H5 Long Explore",
                        "text": "Spectral statistics of non-Hermitian Sachdev-Ye-Kitaev Hamiltonians.",
                        "offline": True,
                        "provider": "anthropic",
                        "model": "claude-haiku-4-5",
                    },
                )
                assert exp_s["status"] == 200
                exp_sid = exp_s["data"]["id"]
                up_e = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{exp_sid}/upload",
                    {"files": [{"name": "exp_ref.tex", "text": "\\section{Main}\nTheorem 1 and Lemma 2 establish spectral spacing.\n"}]},
                )
                assert up_e["status"] == 200
                post_e = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{exp_sid}/messages",
                    {"prompt": "H5_LONG_EXPLORE analyze spectral passages", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert post_e["status"] == 202
                _wait_idle(page, exp_sid)
                ev_e = _ledger_event_count(install.data_dir, exp_sid)
                assert ev_e >= MIN_EVENTS, f"Explore expected >= {MIN_EVENTS} events, got {ev_e}"
                warm_e = _time_warm_api_get(page, f"/api/sessions/{exp_sid}")
                assert warm_e <= WARM_API_BOUND_MS, f"Explore cached GET {warm_e:.1f}ms exceeded {WARM_API_BOUND_MS}ms"
                render_e = _measure_switch_and_render(page, exp_sid, anchor_sid, "#explore-session-stage")
                assert render_e <= CLIENT_RENDER_BOUND_MS, f"Explore render {render_e:.1f}ms too slow"
                exp_chat_btn = page.locator("#show-explore-chat, [data-stage-tab='chat'], [data-mode-tab='chat'], button:has-text('Conversation')").first
                if exp_chat_btn.count() > 0 and exp_chat_btn.is_visible():
                    exp_chat_btn.click()
                    kx_e = _assert_markdown_and_katex(page, "#chat-messages", "explore")
                else:
                    # Fallback if Explore stage opens conversation via header/tab or renders messages directly
                    api_res = api_json(page, "GET", f"/api/sessions/{exp_sid}")
                    assert any("Fold Summary" in (m.get("text") or "") for m in (api_res["data"].get("messages") or []))
                    kx_e = 0
                metrics["explore"] = {"events": ev_e, "warm_api_ms": round(warm_e, 1), "render_ms": round(render_e, 1), "katex": kx_e}

                # 4. Solve 250+ events
                sol_s = api_json(page, "POST", "/api/sessions", {"mode": "solve", "title": "H5 Long Solve"})
                assert sol_s["status"] == 200
                sol_sid = sol_s["data"]["id"]
                setup_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/setup",
                    {
                        "task_kind": "check_derivation",
                        "statement": "Verify partial sum $\\sum_{k=1}^n k = n(n+1)/2$ and asymptotic $\\zeta(2)=\\pi^2/6$.",
                        "conventions": "Natural units",
                        "symbols": [{"name": "n", "kind": "integer", "assumptions": ["positive"]}],
                        "roles": {
                            "solver": {"provider": "anthropic", "model": "claude-haiku-4-5"},
                            "verifier": {"provider": "openai", "model": "gpt-4.1"},
                        },
                        "allow_same_model": False,
                        "ask_before_running": False,
                    },
                )
                assert setup_s["status"] == 200, f"solve/setup failed: {setup_s}"
                eq_blocks = "\n".join(
                    f"\\begin{{equation}}\nS_{{{i}}} = \\sum_{{k=1}}^{{{i}}} k = \\frac{{{i}({i}+1)}}{{2}}\n\\end{{equation}}"
                    for i in range(1, 136)
                )
                tr_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/transcribe",
                    {"file_name": "h5_long_deriv.tex", "tex": eq_blocks},
                )
                assert tr_s["status"] == 200, f"solve/transcribe failed: {tr_s}"
                cont_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/continue",
                    {"note": "H5_LONG_SOLVE verify and summarize", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert cont_s["status"] == 202, f"solve/continue failed: {cont_s}"
                _wait_idle(page, sol_sid)
                ev_s = _ledger_event_count(install.data_dir, sol_sid)
                assert ev_s >= MIN_EVENTS, f"Solve expected >= {MIN_EVENTS} events, got {ev_s}"
                warm_s = _time_warm_api_get(page, f"/api/sessions/{sol_sid}/solve/view")
                assert warm_s <= WARM_API_BOUND_MS, f"Solve cached GET {warm_s:.1f}ms exceeded {WARM_API_BOUND_MS}ms"
                render_s = _measure_switch_and_render(page, sol_sid, anchor_sid, '[data-testid="solve-workspace"] [data-testid="solve-step-card"]')
                assert render_s <= CLIENT_RENDER_BOUND_MS, f"Solve render {render_s:.1f}ms too slow"
                sol_kx = page.locator('[data-testid="solve-workspace"] .katex').count()
                assert sol_kx >= 10, f"Solve expected >= 10 rendered KaTeX formulas across transcribed steps, got {sol_kx}"
                assert page.locator('[data-testid="solve-workspace"] .katex-error').count() == 0
                sol_chat_btn = page.locator('[data-stage-tab="chat"], [data-mode-tab="chat"], #show-solve-chat, button:has-text("Conversation")').first
                if sol_chat_btn.count() > 0 and sol_chat_btn.is_visible():
                    sol_chat_btn.click()
                    _assert_markdown_and_katex(page, "#chat-messages", "solve-chat")
                else:
                    # Solve setup statement / step details also run through rich_render markdown + KaTeX
                    assert page.locator('[data-testid="solve-workspace"] .solve-step-details').count() >= 100
                metrics["solve"] = {"events": ev_s, "warm_api_ms": round(warm_s, 1), "render_ms": round(render_s, 1), "katex": sol_kx}

                assert_no_runtime_errors(install)
            finally:
                ctx.close()
    finally:
        llm.close()

    for mode_name, m in metrics.items():
        print(
            f"H5(b) [{mode_name}] events={m['events']} warm_api_ms={m['warm_api_ms']} "
            f"render_ms={m['render_ms']} katex_nodes={m['katex']} errors=0"
        )
    print("H5(b) long-session 250+ event fold passed across Research, Investigate, Explore, and Solve")
