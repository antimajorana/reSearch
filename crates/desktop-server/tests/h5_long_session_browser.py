"""H5 Suite (b): 250+ event long-session fold speed, KaTeX/Markdown integrity, and error-free UI across 4 modes."""

from __future__ import annotations

import base64
import sqlite3
import statistics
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
    auth_get_timing_ms,
    open_h5_install,
    open_h5_page,
)

WARM_API_BOUND_MS = 300.0
CLIENT_RENDER_BOUND_MS = 2000.0
MIN_EVENTS = 250


def _ledger_event_count(data_dir: Path, session_id: str) -> int:
    db_path = data_dir / "ledger.db"
    assert db_path.exists(), f"missing ledger db at {db_path}"
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        row = conn.execute("SELECT COUNT(*) FROM event WHERE session = ?", (session_id,)).fetchone()
        return int(row[0]) if row else 0
    finally:
        conn.close()


def _wait_idle(page: Page, sid: str, timeout_s: float = 30.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        res = api_json(page, "GET", f"/api/sessions/{sid}")
        if res["status"] == 200 and not res["data"].get("running"):
            return res["data"]
        time.sleep(0.08)
    raise AssertionError(f"session {sid} remained running after {timeout_s}s")


def _upload_tex(page: Page, sid: str, name: str, text: str) -> None:
    b64 = base64.b64encode(text.encode("utf-8")).decode("ascii")
    res = api_json(
        page,
        "POST",
        f"/api/sessions/{sid}/upload",
        {"files": [{"name": name, "content_base64": b64}]},
    )
    assert res["status"] == 200, f"upload {name} to {sid} failed: {res}"


def _time_api_get(page: Page, path: str, samples: int = 5) -> tuple[float, float]:
    cold = auth_get_timing_ms(page, path)
    # Use the 2nd-fastest of 5 warm samples so a single Chromium GC/scheduler pause on
    # debug Windows CI runners does not flake the strict 300ms cached-view bound.
    warm_samples = sorted(auth_get_timing_ms(page, path) for _ in range(samples))
    return cold, warm_samples[min(1, len(warm_samples) - 1)]


def _measure_switch_and_render(
    page: Page,
    title_match: str,
    anchor_title: str,
    visible_selector: str,
    *,
    expect_hidden_anchor: bool = True,
) -> float:
    anchor_item = page.locator("#session-list .session-item", has_text=anchor_title).first
    expect(anchor_item).to_be_visible(timeout=10000)
    anchor_item.click()
    if expect_hidden_anchor:
        expect(page.locator("#message-stream")).to_be_visible(timeout=10000)
    page.wait_for_timeout(60)
    target_item = page.locator("#session-list .session-item", has_text=title_match).first
    expect(target_item).to_be_visible(timeout=10000)
    t0 = time.monotonic()
    target_item.click()
    expect(page.locator(visible_selector).first).to_be_visible(timeout=10000)
    return (time.monotonic() - t0) * 1000.0


def _assert_markdown_and_katex(
    page: Page,
    container_sel: str,
    mode_name: str,
    *,
    require_visible: bool = True,
    min_katex: int = 2,
) -> int:
    container = page.locator(container_sel).first
    if require_visible:
        expect(container).to_be_visible(timeout=10000)
    else:
        expect(container).to_be_attached(timeout=10000)
    info = page.evaluate(
        """(sel) => {
          const el = document.querySelector(sel);
          if (!el) return null;
          return {
            katex: el.querySelectorAll('.katex').length,
            katexError: el.querySelectorAll('.katex-error').length,
            h3: el.querySelectorAll('h3, h1, h2').length,
            strong: el.querySelectorAll('strong, b').length,
            code: el.querySelectorAll('code, pre').length,
            ul: el.querySelectorAll('ul, ol').length,
            textLen: (el.textContent || '').trim().length,
          };
        }""",
        container_sel,
    )
    assert info is not None, f"{mode_name}: missing {container_sel}"
    assert info["katex"] >= min_katex, f"{mode_name}: expected >= {min_katex} .katex in {container_sel}, got {info}"
    assert info["katexError"] == 0, f"{mode_name}: unexpected .katex-error in {container_sel}: {info}"
    assert info["h3"] >= 1 and info["strong"] >= 1 and info["code"] >= 1 and info["ul"] >= 1, (
        f"{mode_name}: expected formatted Markdown (h3, strong, code, ul) in {container_sel}, got {info}"
    )
    return int(info["katex"])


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
                    (f"so_{seq}_{i}", "ledger_note", {"text": f"Solve checkpoint {i}: $\\alpha_{i} = {i}^2$"})
                    for i in range(35)
                ]
                return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", rich_markdown_reply, f"m_{seq}")

        if tcount < 35:
            calls = [
                (f"n1_{seq}_{i}", "ledger_note", {"text": f"Event batch 1 note {i}: $x_{i} = {i}$"})
                for i in range(35)
            ]
            return anthropic_tools("claude-haiku-4-5", calls, f"m_{seq}")
        if tcount < 60:
            calls = [
                (f"n2_{seq}_{i}", "ledger_note", {"text": f"Event batch 2 note {i}: $y_{i} = {i+1}$"})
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
                anchor_title = "H5 Anchor Session"
                anchor = api_json(page, "POST", "/api/sessions", {"title": anchor_title})
                assert anchor["status"] == 200, f"anchor create failed: {anchor}"

                # 1. Seed Research 250+ events
                res_title = "H5 Long Research"
                res_s = api_json(page, "POST", "/api/sessions", {"title": res_title})
                assert res_s["status"] == 200, f"research create failed: {res_s}"
                res_sid = res_s["data"]["id"]
                post_r = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{res_sid}/messages",
                    {"prompt": "H5_LONG_RESEARCH generate 250+ events", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert post_r["status"] == 202, f"research post failed: {post_r}"
                _wait_idle(page, res_sid)

                # 2. Seed Investigate 250+ events (upload .tex + pin skeleton + 60 ledger_note calls)
                inv_title = "H5 Long Investigate"
                inv_s = api_json(page, "POST", "/api/sessions", {"title": inv_title, "mode": "investigate"})
                assert inv_s["status"] == 200, f"investigate create failed: {inv_s}"
                inv_sid = inv_s["data"]["id"]
                _upload_tex(
                    page,
                    inv_sid,
                    "long_inv.tex",
                    "\\section{Theory}\n\\begin{lemma}\\label{lem:1}\nIf $a>0$, then $a^2>0$.\n\\end{lemma}\n",
                )
                inv_snap = api_json(page, "GET", f"/api/sessions/{inv_sid}")
                src_id = inv_snap["data"]["sources"][0]["source_id"]
                pin_res = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{inv_sid}/investigation/skeleton",
                    {"source_id": src_id, "pin": True},
                )
                assert pin_res["status"] == 200, f"investigate skeleton pin failed: {pin_res}"
                post_i = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{inv_sid}/messages",
                    {
                        "prompt": "H5_LONG_INVESTIGATE generate 250+ events",
                        "provider": "anthropic",
                        "model": "claude-haiku-4-5",
                        "investigation_source_id": src_id,
                        "investigation_scope": "question",
                    },
                )
                assert post_i["status"] == 202, f"investigate post failed: {post_i}"
                _wait_idle(page, inv_sid)

                # 3. Seed Explore 250+ events with math in session title
                exp_title_query = "H5 Long Explore"
                exp_title = f"{exp_title_query} $\\zeta(2)$"
                exp_s = api_json(
                    page,
                    "POST",
                    "/api/sessions",
                    {
                        "mode": "explore",
                        "title": exp_title,
                        "text": "Spectral statistics of non-Hermitian Sachdev-Ye-Kitaev Hamiltonians.",
                        "offline": True,
                        "provider": "anthropic",
                        "model": "claude-haiku-4-5",
                    },
                )
                assert exp_s["status"] == 200, f"explore create failed: {exp_s}"
                exp_sid = exp_s["data"]["id"]
                _upload_tex(
                    page,
                    exp_sid,
                    "exp_ref.tex",
                    "\\section{Main}\nTheorem 1 and Lemma 2 establish spectral spacing.\n",
                )
                post_e = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{exp_sid}/messages",
                    {"prompt": "H5_LONG_EXPLORE analyze spectral passages", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert post_e["status"] == 202, f"explore post failed: {post_e}"
                _wait_idle(page, exp_sid)

                # 4. Seed Solve 250+ events (setup + 35 ledger_note calls + 115 transcribed equations)
                sol_title = "H5 Long Solve"
                sol_s = api_json(page, "POST", "/api/sessions", {"mode": "solve", "title": sol_title})
                assert sol_s["status"] == 200, f"solve create failed: {sol_s}"
                sol_sid = sol_s["data"]["id"]
                setup_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/setup",
                    {
                        "task_kind": "check_derivation",
                        "statement": "Verify partial sum $\\sum_{k=1}^n k = n(n+1)/2$ and asymptotic $\\zeta(2)=\\pi^2/6$.",
                        "target": {"description": "Check closed-form partial sum derivation", "form": "closed_form"},
                        "done": [],
                        "conventions": "Natural units",
                        "symbols": [{"name": "n", "assumptions": ["positive"]}],
                        "roles": {
                            "solver": {"provider": "anthropic", "model": "claude-haiku-4-5"},
                            "verifier": {"provider": "openai", "model": "gpt-4.1"},
                        },
                        "ask_before_running": False,
                    },
                )
                assert setup_s["status"] == 200, f"solve/setup failed: {setup_s}"
                cont_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/continue",
                    {"note": "H5_LONG_SOLVE verify and summarize", "provider": "anthropic", "model": "claude-haiku-4-5"},
                )
                assert cont_s["status"] == 202, f"solve/continue failed: {cont_s}"
                _wait_idle(page, sol_sid)
                eq_blocks = "\n".join(
                    f"\\begin{{equation}}\nS_{{{i}}} = \\sum_{{k=1}}^{{{i}}} k = \\frac{{{i}({i}+1)}}{{2}}\n\\end{{equation}}"
                    for i in range(1, 116)
                )
                tr_s = api_json(
                    page,
                    "POST",
                    f"/api/sessions/{sol_sid}/solve/transcribe",
                    {"file_name": "h5_long_deriv.tex", "tex": eq_blocks},
                )
                assert tr_s["status"] == 200, f"solve/transcribe failed: {tr_s}"

                # Reload once so #session-list renders all seeded sessions and rail math titles
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#app-shell")).to_be_visible(timeout=10000)
                expect(page.locator("#session-list .session-item")).to_have_count(5, timeout=10000)

                # Verify Research
                ev_r = _ledger_event_count(install.data_dir, res_sid)
                assert ev_r >= MIN_EVENTS, f"Research expected >= {MIN_EVENTS} events, got {ev_r}"
                cold_r, warm_r = _time_api_get(page, f"/api/sessions/{res_sid}")
                assert warm_r <= WARM_API_BOUND_MS, f"Research warm GET {warm_r:.1f}ms > {WARM_API_BOUND_MS}ms"
                render_r = _measure_switch_and_render(page, res_title, anchor_title, "#message-stream .msg-row.assistant")
                assert render_r <= CLIENT_RENDER_BOUND_MS, f"Research render {render_r:.1f}ms > {CLIENT_RENDER_BOUND_MS}ms"
                kx_r = _assert_markdown_and_katex(page, "#message-stream .msg-row.assistant", "research")
                metrics["research"] = {"events": ev_r, "cold_ms": round(cold_r, 1), "warm_ms": round(warm_r, 1), "render_ms": round(render_r, 1), "katex": kx_r}

                # Verify Investigate
                ev_i = _ledger_event_count(install.data_dir, inv_sid)
                assert ev_i >= MIN_EVENTS, f"Investigate expected >= {MIN_EVENTS} events, got {ev_i}"
                cold_i, warm_i = _time_api_get(page, f"/api/sessions/{inv_sid}")
                assert warm_i <= WARM_API_BOUND_MS, f"Investigate warm GET {warm_i:.1f}ms > {WARM_API_BOUND_MS}ms"
                render_i = _measure_switch_and_render(page, inv_title, anchor_title, "#investigation-v3-shell")
                assert render_i <= CLIENT_RENDER_BOUND_MS, f"Investigate render {render_i:.1f}ms > {CLIENT_RENDER_BOUND_MS}ms"
                page.locator("#show-investigation-chat").click()
                kx_i = _assert_markdown_and_katex(page, "#message-stream .msg-row.assistant", "investigate")
                metrics["investigate"] = {"events": ev_i, "cold_ms": round(cold_i, 1), "warm_ms": round(warm_i, 1), "render_ms": round(render_i, 1), "katex": kx_i}

                # Verify Explore (stage + rail KaTeX title + hidden #message-stream rendered via rich_render)
                ev_e = _ledger_event_count(install.data_dir, exp_sid)
                assert ev_e >= MIN_EVENTS, f"Explore expected >= {MIN_EVENTS} events, got {ev_e}"
                cold_e, warm_e = _time_api_get(page, f"/api/sessions/{exp_sid}")
                assert warm_e <= WARM_API_BOUND_MS, f"Explore warm GET {warm_e:.1f}ms > {WARM_API_BOUND_MS}ms"
                render_e = _measure_switch_and_render(
                    page,
                    exp_title_query,
                    anchor_title,
                    '#explore-session-stage [data-idea-shell="true"]',
                )
                assert render_e <= CLIENT_RENDER_BOUND_MS, f"Explore render {render_e:.1f}ms > {CLIENT_RENDER_BOUND_MS}ms"
                kx_e = _assert_markdown_and_katex(
                    page, "#message-stream .msg-row.assistant", "explore-stream", require_visible=False
                )
                exp_rail = page.locator("#session-list .session-item", has_text=exp_title_query).first
                rail_kx = exp_rail.locator(".session-item-title .katex").count()
                rail_kx_err = exp_rail.locator(".session-item-title .katex-error").count()
                assert rail_kx >= 1, f"Explore rail item expected >= 1 .katex node in title, got {rail_kx}"
                assert rail_kx_err == 0, f"Explore rail item had .katex-error ({rail_kx_err})"
                metrics["explore"] = {"events": ev_e, "cold_ms": round(cold_e, 1), "warm_ms": round(warm_e, 1), "render_ms": round(render_e, 1), "katex": kx_e + rail_kx}

                # Verify Solve (step cards, collapsed summary KaTeX, Transcribe KaTeX, and stream Markdown/KaTeX)
                ev_s = _ledger_event_count(install.data_dir, sol_sid)
                assert ev_s >= MIN_EVENTS, f"Solve expected >= {MIN_EVENTS} events, got {ev_s}"
                cold_s, warm_s = _time_api_get(page, f"/api/sessions/{sol_sid}/solve/view")
                assert warm_s <= WARM_API_BOUND_MS, f"Solve warm GET {warm_s:.1f}ms > {WARM_API_BOUND_MS}ms"
                render_s = _measure_switch_and_render(
                    page,
                    sol_title,
                    anchor_title,
                    '[data-testid="solve-workspace"] [data-testid="solve-step-card"]',
                )
                assert render_s <= CLIENT_RENDER_BOUND_MS, f"Solve render {render_s:.1f}ms > {CLIENT_RENDER_BOUND_MS}ms"
                step_cards = page.locator('[data-testid="solve-workspace"] [data-testid="solve-step-card"]').count()
                assert step_cards >= 100, f"Solve expected >= 100 step cards, got {step_cards}"
                assert page.locator('[data-testid="solve-workspace"] .solve-step-details').count() >= 100
                summary_kx = page.locator('[data-testid="solve-collapsed-bar"] .solve-collapsed-summary .katex').count()
                assert summary_kx >= 1, f"Solve collapsed summary expected >= 1 .katex node, got {summary_kx}"
                assert page.locator('[data-testid="solve-collapsed-bar"] .solve-collapsed-summary .katex-error').count() == 0
                page.locator('[data-testid="solve-workspace"] [data-tab-id="transcribe"]').click()
                expect(page.locator('[data-testid="solve-transcribe-list"]')).to_be_visible(timeout=10000)
                sol_kx = page.locator('[data-testid="solve-workspace"] .katex').count()
                assert sol_kx >= 10, f"Solve expected >= 10 .katex nodes in workspace, got {sol_kx}"
                assert page.locator('[data-testid="solve-workspace"] .katex-error').count() == 0
                stream_kx_s = _assert_markdown_and_katex(
                    page, "#message-stream .msg-row.assistant", "solve-stream", require_visible=False
                )
                metrics["solve"] = {"events": ev_s, "cold_ms": round(cold_s, 1), "warm_ms": round(warm_s, 1), "render_ms": round(render_s, 1), "katex": sol_kx + summary_kx + stream_kx_s}

                assert_no_runtime_errors(install, allow_offline_drop=False)
            finally:
                ctx.close()
    finally:
        llm.close()

    for mode_name, m in metrics.items():
        print(
            f"H5(b) [{mode_name}] events={m['events']} cold_api_ms={m['cold_ms']} "
            f"warm_api_ms={m['warm_ms']} render_ms={m['render_ms']} katex_nodes={m['katex']} errors=0"
        )
    print("H5(b) long-session 250+ event fold passed across Research, Investigate, Explore, and Solve")
