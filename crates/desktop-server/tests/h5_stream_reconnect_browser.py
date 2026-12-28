"""H5 Suite (a): Active-stream SSE drop and mid-turn reconnect across all 4 modes."""

from __future__ import annotations

import base64
import json
import os
import re
import socket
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
    has_bundled_worker,
    open_h5_install,
    open_h5_page,
)


class _SseDropProxy:
    """Loopback TCP relay that lets tests drop active /events SSE sockets on offline transitions."""

    def __init__(self, target_port: int) -> None:
        self.target_port = target_port
        self._srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self._srv.bind(("127.0.0.1", 0))
        self._srv.listen(64)
        self.port = int(self._srv.getsockname()[1])
        self._sse_sockets: list[tuple[socket.socket, socket.socket]] = []
        self._lock = threading.Lock()
        self._closed = False
        threading.Thread(target=self._accept_loop, daemon=True).start()

    def _accept_loop(self) -> None:
        while not self._closed:
            try:
                client, _ = self._srv.accept()
                threading.Thread(target=self._handle, args=(client,), daemon=True).start()
            except OSError:
                break

    def _handle(self, client: socket.socket) -> None:
        try:
            upstream = socket.create_connection(("127.0.0.1", self.target_port), timeout=5)
            upstream.settimeout(None)
            client.settimeout(None)
        except Exception:
            client.close()
            return

        src_host = f"127.0.0.1:{self.port}".encode()
        dst_host = f"127.0.0.1:{self.target_port}".encode()

        def _forward_client() -> None:
            buf = b""
            header_done = False
            try:
                while True:
                    chunk = client.recv(65536)
                    if not chunk:
                        break
                    if not header_done:
                        buf += chunk
                        idx = buf.find(b"\r\n\r\n")
                        if idx < 0:
                            continue
                        header_done = True
                        head, rest = buf[: idx + 4], buf[idx + 4 :]
                        req_line = head.split(b"\r\n", 1)[0]
                        is_sse = b"/events" in req_line
                        if is_sse:
                            with self._lock:
                                self._sse_sockets.append((client, upstream))
                        rewritten = head.replace(src_host, dst_host)
                        if not is_sse:
                            rewritten = re.sub(
                                rb"(?i)\r\nConnection:\s*keep-alive",
                                b"\r\nConnection: close",
                                rewritten,
                            )
                            if not re.search(rb"(?i)\r\nConnection:", rewritten):
                                rewritten = rewritten[:-4] + b"\r\nConnection: close\r\n\r\n"
                        upstream.sendall(rewritten + rest)
                        buf = b""
                    else:
                        upstream.sendall(chunk)
            except Exception:
                pass
            finally:
                try:
                    upstream.shutdown(socket.SHUT_WR)
                except Exception:
                    pass

        t_req = threading.Thread(target=_forward_client, daemon=True)
        t_req.start()
        try:
            while True:
                data = upstream.recv(65536)
                if not data:
                    break
                client.sendall(data)
        except Exception:
            pass
        finally:
            try:
                client.shutdown(socket.SHUT_WR)
            except Exception:
                pass
            t_req.join(timeout=1.0)
            for sock in (client, upstream):
                try:
                    sock.close()
                except Exception:
                    pass

    def drop_active_sse(self) -> int:
        with self._lock:
            socks = list(self._sse_sockets)
            self._sse_sockets.clear()
        for client, upstream in socks:
            for sock in (client, upstream):
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except Exception:
                    pass
                try:
                    sock.close()
                except Exception:
                    pass
        return len(socks)

    def close(self) -> None:
        self._closed = True
        try:
            self._srv.close()
        except Exception:
            pass


def _assert_monotonic_cursors(frames: list[dict[str, Any]], fetches: list[dict[str, Any]], context: str) -> None:
    sse_ids = [int(f["sseId"]) for f in frames if int(f.get("sseId") or 0) > 0]
    assert sse_ids, f"{context}: expected non-empty SSE wire id sequence"
    for prev, nxt in zip(sse_ids, sse_ids[1:]):
        assert nxt >= prev, f"{context}: SSE id regressed {prev} -> {nxt} ({sse_ids})"
    assert sse_ids[-1] > sse_ids[0] or len(sse_ids) == 1, f"{context}: expected SSE id advance"
    seqs = [int(r.get("maxSeq") or 0) for r in fetches if int(r.get("maxSeq") or 0) > 0]
    for prev, nxt in zip(seqs, seqs[1:]):
        assert nxt >= prev, f"{context}: reconciled session seq regressed {prev} -> {nxt}"


def _wait_sse_ready(page: Page) -> None:
    page.wait_for_function(
        "() => window.__h5Probe.sseConns.at(-1)?.opens >= 1",
        timeout=10000,
    )


def _reset_probe_baseline(page: Page) -> None:
    page.evaluate(
        """() => {
          window.__h5Probe.sseFrames = [];
          window.__h5Probe.reconcileFetches = [];
          window.__h5Probe.maxSseId = 0;
        }"""
    )


def _wait_stream_approval(page: Page) -> tuple[Locator, str]:
    loc = page.locator("#message-stream .approval-card[data-call-id]")
    expect(loc.first).to_be_visible(timeout=12000)
    expect(loc).to_have_count(1)
    call_id = loc.first.get_attribute("data-call-id") or ""
    assert call_id, "expected non-empty data-call-id on #message-stream .approval-card"
    return loc.first, call_id


def _select_session_by_title(page: Page, title: str) -> None:
    page.reload(wait_until="domcontentloaded")
    expect(page.locator("#app-shell")).to_be_visible()
    item = page.locator("#session-list .session-item", has_text=title).first
    expect(item).to_be_visible(timeout=10000)
    item.click()


def _wait_turn_done(page: Page, sid: str, expected_text: str) -> None:
    deadline = time.monotonic() + 12.0
    while time.monotonic() < deadline:
        st = api_json(page, "GET", f"/api/sessions/{sid}")
        msgs = st["data"].get("messages") or []
        if not st["data"].get("running") and any(expected_text in (m.get("text") or "") for m in msgs):
            return
        time.sleep(0.1)
    raise AssertionError(f"session {sid} turn did not finish with {expected_text!r}")


def _check_research_reconnect(page: Page, ctx: Any) -> None:
    page.locator("#rail-more-menu > summary").click()
    page.locator("#new-research-btn").click()
    expect(page.locator("#session-list .session-item.is-active")).to_have_count(1, timeout=10000)
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")
    expect(page.locator("#composer-input")).to_be_visible()
    expect(page.locator("#composer-send")).to_be_enabled(timeout=10000)
    _wait_sse_ready(page)
    page.locator("#composer-provider").select_option("anthropic")
    page.locator("#composer-model").select_option("claude-haiku-4-5")

    _reset_probe_baseline(page)
    page.locator("#composer-input").fill("Run mid-turn reconnect verification in Research mode.")
    page.locator("#composer-send").click()

    card, call_id = _wait_stream_approval(page)
    _wait_sse_ready(page)
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_msgs = page.locator("#message-stream .msg-row").count()
    pre_traces = page.locator("#message-stream .trace-list > *").count()

    sid = page.evaluate("() => new URL(window.__h5Probe.sseConns.at(-1).url, location.origin).pathname.split('/')[3]")
    rec = drop_sse_once_and_reconnect(page, ctx, sid)
    assert rec["dropped"]

    card_loc = page.locator(f'#message-stream .approval-card[data-call-id="{call_id}"]')
    expect(card_loc).to_have_count(1)
    expect(card_loc).to_be_visible()
    assert page.locator("#message-stream .msg-row").count() == pre_msgs
    assert page.locator("#message-stream .trace-list > *").count() == pre_traces

    card_loc.get_by_role("button", name=re.compile(r"^Approve(\s+Once|\s*&\s*Run)$", re.I)).first.click()
    expect(page.locator("#message-stream .msg-row.assistant").last).to_contain_text(
        "Research reconnect done", timeout=12000
    )
    expect(card_loc).to_have_count(1)

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), f"Research SSE id did not advance: {pre_max_id} -> {probe['maxSseId']}"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "research")


def _check_investigate_reconnect(page: Page, ctx: Any) -> None:
    cfg = api_json(page, "PUT", "/api/settings/investigate", {"orient_auto_start": False})
    assert cfg["status"] == 200, f"disable orient_auto_start failed: {cfg}"
    title = "H5 Investigate Reconnect"
    created = api_json(page, "POST", "/api/sessions", {"title": title, "mode": "investigate"})
    assert created["status"] == 200, f"create investigate failed: {created}"
    sid = created["data"]["id"]
    tex_src = "\\section{Setup}\n\\begin{theorem}\\label{thm:h5}\nFor $x>0$, $x+1/x \\ge 2$.\n\\end{theorem}\n"
    tex_b64 = base64.b64encode(tex_src.encode("utf-8")).decode("ascii")
    up = api_json(page, "POST", f"/api/sessions/{sid}/upload", {"files": [{"name": "h5_inv.tex", "content_base64": tex_b64}]})
    assert up["status"] == 200, f"upload failed: {up}"
    source_id = up["data"]["ingested"][0]["source_id"]
    pin = api_json(page, "POST", f"/api/sessions/{sid}/investigation/skeleton", {"source_id": source_id, "pin": True})
    assert pin["status"] == 200, f"pin skeleton failed: {pin}"

    _select_session_by_title(page, title)
    _reset_probe_baseline(page)
    expect(page.locator("#investigation-v3-shell")).to_be_visible(timeout=10000)
    page.locator("#show-investigation-chat").click()
    expect(page.locator("#composer-input")).to_be_visible()
    expect(page.locator("#composer-send")).to_be_enabled(timeout=10000)
    page.locator("#composer-provider").select_option("anthropic")
    page.locator("#composer-model").select_option("claude-haiku-4-5")

    _wait_sse_ready(page)
    page.locator("#composer-input").fill("Write investigate trace note mid-turn.")
    page.locator("#composer-send").click()

    card, call_id = _wait_stream_approval(page)
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_msgs = page.locator("#message-stream .msg-row").count()
    pre_traces = page.locator("#message-stream .trace-list > *").count()

    drop_sse_once_and_reconnect(page, ctx, sid)

    card_loc = page.locator(f'#message-stream .approval-card[data-call-id="{call_id}"]')
    expect(card_loc).to_have_count(1)
    expect(card_loc).to_be_visible()
    assert page.locator("#message-stream .msg-row").count() == pre_msgs
    assert page.locator("#message-stream .trace-list > *").count() == pre_traces

    card_loc.get_by_role("button", name=re.compile(r"^Approve(\s+Once|\s*&\s*Run)$", re.I)).first.click()
    expect(page.locator("#message-stream .msg-row.assistant").last).to_contain_text(
        "Investigate reconnect done", timeout=12000
    )
    expect(card_loc).to_have_count(1)
    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Investigate SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "investigate")


def _check_explore_reconnect(page: Page, ctx: Any) -> None:
    title = "H5 Explore Reconnect"
    created = api_json(
        page,
        "POST",
        "/api/sessions",
        {
            "mode": "explore",
            "title": title,
            "text": "Investigate Krylov complexity scaling across non-Hermitian transitions.",
            "offline": True,
            "provider": "anthropic",
            "model": "claude-haiku-4-5",
        },
    )
    assert created["status"] == 200, f"create explore failed: {created}"
    sid = created["data"]["id"]

    _select_session_by_title(page, title)
    _reset_probe_baseline(page)
    expect(page.locator("#explore-session-stage")).to_be_visible(timeout=10000)
    _wait_sse_ready(page)

    turn_res = api_json(
        page,
        "POST",
        f"/api/sessions/{sid}/messages",
        {"prompt": "Run Explore library lookup mid-turn", "provider": "anthropic", "model": "claude-haiku-4-5"},
    )
    assert turn_res["status"] == 202, f"explore message POST failed: {turn_res}"

    # Explore hides the shared stream. Check the actual card a user can act on.
    card_loc = page.locator("#explore-session-stage .approval-card[data-call-id]")
    expect(card_loc).to_have_count(1, timeout=12000)
    expect(card_loc).to_be_visible()
    expect(card_loc).to_contain_text("arxiv:2502.00009")
    deadline = time.monotonic() + 12.0
    pending: list[dict[str, Any]] = []
    while time.monotonic() < deadline:
        st = api_json(page, "GET", f"/api/sessions/{sid}")
        pending = st["data"].get("pending_approvals") or []
        if len(pending) == 1:
            break
        time.sleep(0.05)
    assert len(pending) == 1, f"expected 1 pending approval for Explore {sid}, got {pending}"
    call_id = card_loc.first.get_attribute("data-call-id") or ""
    assert call_id and call_id == pending[0]["call_id"], f"call_id mismatch: dom={call_id} api={pending[0]}"
    digest = pending[0]["digest"]
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")
    pre_sections = page.locator("#explore-session-stage section").count()

    drop_sse_once_and_reconnect(page, ctx, sid)

    expect(card_loc).to_have_count(1)
    expect(card_loc).to_be_visible()
    expect(card_loc).to_have_attribute("data-call-id", call_id)
    st_after = api_json(page, "GET", f"/api/sessions/{sid}")
    pending_after = st_after["data"].get("pending_approvals") or []
    assert len(pending_after) == 1 and pending_after[0]["call_id"] == call_id and pending_after[0]["digest"] == digest
    assert page.locator("#explore-session-stage section").count() == pre_sections

    with page.expect_response(f"**/api/sessions/{sid}/approvals/{call_id}") as deny:
        card_loc.get_by_role("button", name="Decline").click()
    assert deny.value.status == 200
    assert deny.value.request.post_data_json == {
        "digest": digest, "approved": False, "approve_for_session": False,
    }
    expect(card_loc).to_have_count(0)
    expect(page.locator("#stream-status-pill")).not_to_contain_text("Reconnecting", timeout=12000)
    _wait_turn_done(page, sid, "Explore reconnect done")

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Explore SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "explore")


def _check_solve_reconnect(page: Page, ctx: Any) -> None:
    page.locator("#new-solve-btn").click()
    expect(page.locator('[data-testid="solve-setup-card"]')).to_be_visible(timeout=10000)
    page.locator('[data-testid="solve-statement-input"]').fill("Compute $I = \\int_0^1 x^2\\,dx$.")
    page.locator('[data-testid="solve-solver-provider"]').select_option("anthropic")
    page.locator('[data-testid="solve-solver-select"]').select_option("anthropic::claude-haiku-4-5")
    page.locator('[data-testid="solve-verifier-provider"]').select_option("openai")
    page.locator('[data-testid="solve-verifier-select"]').select_option("openai::gpt-4.1")

    _reset_probe_baseline(page)
    page.locator('[data-testid="solve-run-btn"]').click()
    expect(page.locator('[data-testid="solve-workspace"]')).to_be_visible(timeout=10000)

    solve_card = page.locator('#solve-session-stage .solve-stage-pending-slot [data-component="approval-card"]')
    expect(solve_card).to_be_visible(timeout=12000)
    expect(solve_card).to_have_count(1)
    _wait_sse_ready(page)
    sid = page.evaluate("() => new URL(window.__h5Probe.sseConns.at(-1).url, location.origin).pathname.split('/')[3]")
    pre_max_id = page.evaluate("() => window.__h5Probe.maxSseId")

    drop_sse_once_and_reconnect(page, ctx, sid)

    expect(solve_card).to_have_count(1)
    expect(solve_card).to_be_visible()

    solve_card.locator('[data-action="deny-one"]').first.click()
    expect(solve_card).to_have_count(0, timeout=12000)
    deadline = time.monotonic() + 12.0
    while time.monotonic() < deadline:
        st = api_json(page, "GET", f"/api/sessions/{sid}")
        if not st["data"].get("running") and not (st["data"].get("pending_approvals") or []):
            break
        time.sleep(0.05)
    else:
        raise AssertionError(f"Solve leg did not pause cleanly after Deny for {sid}")
    cont = api_json(page, "POST", f"/api/sessions/{sid}/solve/continue", {"note": "Continue Solve without literature search"})
    assert cont["status"] == 202, f"Solve continue failed: {cont}"
    _wait_turn_done(page, sid, "Solve reconnect done")

    probe = page.evaluate("() => window.__h5Probe")
    assert int(probe["maxSseId"]) > int(pre_max_id), "Solve SSE id did not advance after reconnect"
    _assert_monotonic_cursors(probe["sseFrames"], probe["reconcileFetches"], "solve")


def _check_packaged_calculation(page: Page, data_dir: Path) -> None:
    title = "Validate packaged Python"
    created = api_json(page, "POST", "/api/sessions", {"title": title, "mode": "research"})
    assert created["status"] == 200
    sid = created["data"]["id"]
    _select_session_by_title(page, title)
    _wait_sse_ready(page)
    page.locator("#composer-provider").select_option("anthropic")
    page.locator("#composer-model").select_option("claude-haiku-4-5")
    page.locator("#composer-input").fill(title)
    page.locator("#composer-send").click()
    card, call_id = _wait_stream_approval(page)
    assert not (data_dir / "runtime").exists(), "Python started staging before approval"
    # The disposable UI slot and the tool router intentionally use different
    # call IDs. Their common digest binds this decision to the ledger request.
    before = api_json(page, "GET", f"/api/sessions/{sid}")["data"]
    pending, = before["pending_approvals"]
    assert pending["call_id"] == call_id and pending["tool_id"] == "sympy_eval"
    digest = pending["digest"]
    request, = [e["payload"] for e in before["events"] if e["kind"] == "approval.requested"
                and e["payload"]["digest"] == digest]
    tool_call_id = request["call_id"]
    assert any(e["kind"] == "tool.request" and e["payload"]["tool"] == "sympy_eval" and
               e["payload"]["call_id"] == tool_call_id for e in before["events"])

    with page.expect_response("**/approvals/*", timeout=12000) as decision:
        card.get_by_role("button", name=re.compile(r"^Approve (Once|& Run)$")).click()
    assert decision.value.status == 200 and decision.value.request.post_data_json["approved"] is True
    assert decision.value.request.post_data_json["digest"] == digest
    # Staging and the sandbox handshake begin after approval. Inspect the
    # actual calculation before asserting that the final reply is displayed.
    deadline = time.monotonic() + 150
    while True:
        session = api_json(page, "GET", f"/api/sessions/{sid}")["data"]
        events = session["events"]
        result = next((e["payload"] for e in events
                       if e["kind"] == "tool.result" and e["payload"]["call_id"] == tool_call_id), None)
        if result is not None:
            break
        assert session["running"] and time.monotonic() < deadline, (
            "Missing calculation result", [e["kind"] for e in events],
            len(session["pending_approvals"]), len(session["pending_checkpoints"]),
        )
        time.sleep(0.25)
    assert any(e["kind"] == "approval.granted" and e["payload"]["digest"] == digest and
               e["payload"]["call_id"] == tool_call_id for e in events)
    assert result["ok"] and result["worker_execution"]["epoch"] > 0, result
    assert json.loads(result["result"]["inline"])["value"] == "5", result
    assert not session["pending_approvals"] and not session["pending_checkpoints"], (
        "Unexpected follow-up request", [e["kind"] for e in events],
        [p["tool_id"] for p in session["pending_approvals"]], len(session["pending_checkpoints"]),
    )
    _wait_turn_done(page, sid, "Packaged calculation complete.")
    completed = api_json(page, "GET", f"/api/sessions/{sid}")["data"]["events"]
    assert any(e["kind"] == "proof.entry" and e["payload"]["entry_type"] == "result" and
               e["payload"]["tool_call_ref"] == tool_call_id for e in completed)
    assert not any(e["kind"] in {"guardrail.blocked", "session.abort"} for e in completed)
    expect(page.locator("#message-stream .msg-row.assistant").last).to_contain_text(
        "Packaged calculation complete.", timeout=12000,
    )
    print("Approved sandbox calculation returned 5 and the final reply rendered.")


def check_h5_stream_reconnect(browser: Browser, binary: Path) -> None:
    def _mock_handler(_path: str, body: dict[str, Any], seq: int) -> dict[str, Any]:
        prompt = all_user_text(body)
        tcount = anthropic_tool_count(body)
        if "Validate packaged Python" in prompt:
            if tcount == 0:
                return anthropic_tools(
                    "claude-haiku-4-5", [("tu_h5_python", "sympy_eval", {"code": "2 + 3"})], f"m_{seq}",
                )
            if tcount == 1:
                # The research calculation gate requires a specific interpretation.
                # Use the reference returned by the real sandboxed worker.
                block, = [b for m in body["messages"] if isinstance(m.get("content"), list)
                          for b in m["content"] if b.get("type") == "tool_result"]
                calculation = json.loads(block["content"])
                assert calculation["value"] == "5", calculation
                return anthropic_tools("claude-haiku-4-5", [("tu_h5_interpret", "ledger_append", {
                    "entry_type": "result", "summary": "The sum is five.",
                    "details": "The evaluated expression 2 + 3 returned 5.",
                    "tool_call_ref": calculation["tool_call_ref"],
                })], f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", "Packaged calculation complete.", f"m_{seq}")
        if "Research mode" in prompt:
            if tcount == 0:
                return anthropic_tools("claude-haiku-4-5", [("tu_h5_research", "fs_write", {"path": "h5_r.txt", "content": "ok"})], f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", "Research reconnect done.", f"m_{seq}")
        if "investigate trace note" in prompt:
            if tcount == 0:
                return anthropic_tools("claude-haiku-4-5", [("tu_h5_investigate", "fs_write", {"path": "h5_i.txt", "content": "ok"})], f"m_{seq}")
            return anthropic_text("claude-haiku-4-5", "Investigate reconnect done.", f"m_{seq}")
        if "Explore library lookup" in prompt:
            if tcount == 0:
                return anthropic_tools(
                    "claude-haiku-4-5",
                    [("tu_h5_explore", "idea_fetch_papers", {"keys": ["arxiv:2502.00009"]})],
                    f"m_{seq}",
                )
            return anthropic_text("claude-haiku-4-5", "Explore reconnect done.", f"m_{seq}")
        if "int_0^1" in prompt or "Continue Solve" in prompt:
            if tcount == 0 and "Continue Solve" not in prompt:
                return anthropic_tools(
                    "claude-haiku-4-5",
                    [("tu_h5_solve", "literature_search", {"query": "polynomial integral", "max_results": 2})],
                    f"m_{seq}",
                )
            return anthropic_text("claude-haiku-4-5", "Solve reconnect done: $I = 1/3$.", f"m_{seq}")
        return anthropic_text("claude-haiku-4-5", "Fallback ok.", f"m_{seq}")

    llm = FakeLlmServer(_mock_handler)
    try:
        packaged = has_bundled_worker(binary)
        source_python = os.environ.get("RE_SEARCH_PYTHON") if os.name == "nt" and not packaged else None
        python = Path(source_python) if source_python else None
        with open_h5_install(binary, api_base=llm.base_url, test_python=python) as install:
            proxy = _SseDropProxy(install.port)
            install.url = install.url.replace(f":{install.port}", f":{proxy.port}")
            try:
                ctx, page = open_h5_page(browser, install, auto_approve=False)
                orig_set_offline = ctx.set_offline

                def _offline_with_sse_drop(offline: bool) -> None:
                    orig_set_offline(offline)
                    if offline:
                        proxy.drop_active_sse()

                ctx.set_offline = _offline_with_sse_drop  # type: ignore[method-assign]
                try:
                    _check_research_reconnect(page, ctx)
                    _check_investigate_reconnect(page, ctx)
                    _check_explore_reconnect(page, ctx)
                    _check_solve_reconnect(page, ctx)
                    assert not (install.data_dir / "runtime").exists(), (
                        "non-Python approval scenarios must not stage the math worker"
                    )
                    if packaged or python:
                        _check_packaged_calculation(page, install.data_dir)
                    print(f"H5(a) observed console_errors={install.console_errors!r}")
                    assert_no_runtime_errors(install, allow_offline_drop=False)
                finally:
                    ctx.close()
            finally:
                proxy.close()
    finally:
        llm.close()
    print("H5(a) active-stream SSE reconnect passed across Research, Investigate, Explore, and Solve")
