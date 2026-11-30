"""Shared hermetic harness, fake LLM server, SSE probe, and API helpers for H5 browser stress suites."""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable, Iterator
from urllib.parse import urlparse

from playwright.sync_api import Browser, BrowserContext, Page, expect

ROOT = Path(__file__).resolve().parents[3]
DEFAULT_PROVIDER_KEY = "sk-test-h5-hermetic"

CONNECTED_MODELS_FIXTURE = {
    "providers": [
        {
            "id": "anthropic",
            "label": "Anthropic API",
            "connected": True,
            "kind": "api-key",
            "models": [
                {"id": "claude-haiku-4-5", "label": "Claude Haiku 4.5", "key": "claude-haiku-4-5", "family": "anthropic", "reasoning": ["low", "medium"]},
                {"id": "claude-sonnet-4-5", "label": "Claude Sonnet 4.5", "key": "claude-sonnet-4-5", "family": "anthropic", "reasoning": ["low", "medium", "high"]},
            ],
        },
        {
            "id": "openai",
            "label": "OpenAI API",
            "connected": True,
            "kind": "api-key",
            "models": [
                {"id": "gpt-4.1", "label": "GPT-4.1", "key": "gpt-4.1", "family": "openai", "reasoning": []},
            ],
        },
    ]
}

INIT_PROBE_JS = r"""
(() => {
  if (window.__h5Installed) return;
  window.__h5Installed = true;
  if (window.__h5EnableExplore !== false) {
    try { localStorage.setItem('re-search-explore-enabled', '1'); } catch {}
  }
  const probe = {
    syncSource: 'dom/network (mode_stages syncSeq is module-private; tracked via SSE frame id + session seq)',
    sseFrames: [],
    sseConns: [],
    reconcileFetches: [],
    maxSseId: 0,
    maxLedgerSeq: 0,
  };
  window.__h5Probe = probe;

  const OrigES = window.EventSource;
  if (OrigES) {
    const wrapped = function(url, cfg) {
      const es = cfg !== undefined ? new OrigES(url, cfg) : new OrigES(url);
      const rec = {
        idx: probe.sseConns.length + 1,
        url: String(url || ''),
        opens: 0,
        errors: 0,
        events: [],
      };
      probe.sseConns.push(rec);
      const recordEv = (kind) => (ev) => {
        const rawId = ev && ev.lastEventId ? Number(ev.lastEventId) : 0;
        const sseId = Number.isFinite(rawId) && rawId > 0 ? rawId : 0;
        if (sseId > probe.maxSseId) probe.maxSseId = sseId;
        probe.sseFrames.push({ conn: rec.idx, kind, sseId, t: performance.now() });
      };
      es.addEventListener('open', () => { rec.opens += 1; rec.events.push({ type: 'open', readyState: es.readyState, t: performance.now() }); });
      es.addEventListener('error', () => { rec.errors += 1; rec.events.push({ type: 'error', readyState: es.readyState, t: performance.now() }); });
      const kinds = [
        'message', 'turn_started', 'text_delta', 'tool_trace', 'approval_requested',
        'approval_resolved', 'checkpoint_requested', 'checkpoint_resolved', 'dag_updated',
        'solve_updated', 'session_event', 'turn_complete', 'turn_error', 'turn_stopped',
      ];
      for (const k of kinds) es.addEventListener(k, recordEv(k));
      return es;
    };
    wrapped.CONNECTING = OrigES.CONNECTING;
    wrapped.OPEN = OrigES.OPEN;
    wrapped.CLOSED = OrigES.CLOSED;
    wrapped.prototype = OrigES.prototype;
    window.EventSource = wrapped;
  }

  const origFetch = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const url = typeof input === 'string' ? input : (input && input.url ? input.url : '');
    const resp = await origFetch(input, init);
    if (url.includes('/api/sessions/') && (!init || !init.method || init.method === 'GET')) {
      try {
        const cloned = resp.clone();
        const data = await cloned.json();
        let maxSeq = 0;
        for (const ev of Array.isArray(data?.events) ? data.events : []) {
          const s = Number(ev?.seq || 0);
          if (s > maxSeq) maxSeq = s;
        }
        for (const m of Array.isArray(data?.messages) ? data.messages : []) {
          const s = Number(m?.seq || 0);
          if (s > maxSeq) maxSeq = s;
        }
        for (const st of Array.isArray(data?.solve?.steps) ? data.solve.steps : []) {
          const s = Number(st?.seq || 0);
          if (s > maxSeq) maxSeq = s;
        }
        if (maxSeq > probe.maxLedgerSeq) probe.maxLedgerSeq = maxSeq;
        probe.reconcileFetches.push({ url, status: resp.status, maxSeq, t: performance.now() });
      } catch {}
    }
    return resp;
  };
})();
"""


def anthropic_text(model: str, text: str, msg_id: str = "msg_h5_t") -> dict[str, Any]:
    return {
        "id": msg_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "stop_reason": "end_turn",
        "content": [{"type": "text", "text": text}],
        "usage": {"input_tokens": 12, "output_tokens": 24},
    }


def anthropic_tools(model: str, calls: list[tuple[str, str, dict[str, Any]]], msg_id: str = "msg_h5_u") -> dict[str, Any]:
    return {
        "id": msg_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "stop_reason": "tool_use",
        "content": [{"type": "tool_use", "id": cid, "name": name, "input": args} for cid, name, args in calls],
        "usage": {"input_tokens": 18, "output_tokens": 30},
    }


def anthropic_tool_count(body: dict[str, Any]) -> int:
    total = 0
    for msg in body.get("messages") or []:
        content = msg.get("content")
        if isinstance(content, list):
            total += sum(1 for item in content if isinstance(item, dict) and item.get("type") == "tool_result")
    return total


def all_user_text(body: dict[str, Any]) -> str:
    parts: list[str] = []
    for msg in body.get("messages") or []:
        if msg.get("role") != "user":
            continue
        content = msg.get("content")
        if isinstance(content, str):
            parts.append(content)
        elif isinstance(content, list):
            for block in content:
                if isinstance(block, dict) and isinstance(block.get("text"), str):
                    parts.append(block["text"])
    return "\n".join(parts)


class FakeLlmServer:
    """Loopback fake HTTP server speaking Anthropic/OpenAI JSON for hermetic browser runs."""

    def __init__(self, handler: Callable[[str, dict[str, Any], int], dict[str, Any]]):
        self._handler = handler
        self._lock = threading.Lock()
        self._seq = 0
        self.requests: list[tuple[str, dict[str, Any]]] = []
        parent = self

        class ReqHandler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                length = int(self.headers.get("content-length") or "0")
                raw = self.rfile.read(length) if length > 0 else b"{}"
                try:
                    body = json.loads(raw.decode("utf-8"))
                except Exception:
                    body = {}
                with parent._lock:
                    parent._seq += 1
                    seq = parent._seq
                    parent.requests.append((self.path, body))
                payload = parent._handler(self.path, body, seq)
                out = json.dumps(payload).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(out)))
                self.end_headers()
                self.wfile.write(out)

            def do_GET(self) -> None:
                out = json.dumps({"data": [], "models": []}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(out)))
                self.end_headers()
                self.wfile.write(out)

            def log_message(self, format: str, *args: Any) -> None:
                return

        self._httpd = ThreadingHTTPServer(("127.0.0.1", 0), ReqHandler)
        self._httpd.daemon_threads = True
        self.port = self._httpd.server_address[1]
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()

    def close(self) -> None:
        self._httpd.shutdown()
        self._httpd.server_close()
        self._thread.join(timeout=5)


@dataclass
class H5Install:
    url: str
    port: int
    data_dir: Path
    workspace: Path
    proc: subprocess.Popen[str]
    page_errors: list[str] = field(default_factory=list)
    console_errors: list[str] = field(default_factory=list)


@contextmanager
def open_h5_install(
    binary: Path,
    api_base: str | None = None,
) -> Iterator[H5Install]:
    with tempfile.TemporaryDirectory(prefix="research-h5-") as tmp:
        root = Path(tmp)
        data_dir = root / "data"
        workspace = root / "workspace"
        data_dir.mkdir(parents=True, exist_ok=True)
        workspace.mkdir(parents=True, exist_ok=True)
        nonexistent = root / "missing-cli-binary"
        cmd = [
            str(binary),
            "ui",
            "--data-dir",
            str(data_dir),
            "--workspace",
            str(workspace),
            "--port",
            "0",
            "--no-open",
            "true",
            "--print-url-json",
            "true",
            "--agy",
            str(nonexistent),
            "--claude",
            str(nonexistent),
        ]
        if api_base:
            cmd.extend(["--api-base", api_base])
        env = os.environ.copy()
        env.pop("RE_SEARCH_PYTHON", None)
        proc = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=env,
        )
        try:
            assert proc.stdout is not None
            raw_line = proc.stdout.readline().strip()
            if not raw_line:
                raise RuntimeError(f"re-search ui failed to emit URL JSON (code={proc.poll()})")
            info = json.loads(raw_line)
            url = str(info["url"])
            parsed = urlparse(url)
            port = parsed.port or 0
            yield H5Install(url=url, port=port, data_dir=data_dir, workspace=workspace, proc=proc)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)


def open_h5_page(
    browser: Browser,
    install: H5Install,
    *,
    width: int = 1440,
    height: int = 900,
    explore_enabled: bool = True,
    mock_models: bool = True,
    auto_approve: bool = False,
) -> tuple[BrowserContext, Page]:
    ctx = browser.new_context(viewport={"width": width, "height": height})
    if not explore_enabled:
        ctx.add_init_script("window.__h5EnableExplore = false;")
    ctx.add_init_script(INIT_PROBE_JS)
    page = ctx.new_page()
    page.on("pageerror", lambda exc: install.page_errors.append(str(exc)))
    page.on(
        "console",
        lambda msg: install.console_errors.append(msg.text) if msg.type == "error" else None,
    )
    if mock_models:
        page.route(
            "**/api/models*",
            lambda route: route.fulfill(
                status=200,
                content_type="application/json",
                body=json.dumps(CONNECTED_MODELS_FIXTURE),
            ),
        )
    page.goto(install.url, wait_until="domcontentloaded")
    expect(page.locator("#app-shell")).to_be_visible()
    configure_providers(page, auto_approve=auto_approve)
    return ctx, page


def configure_providers(page: Page, *, auto_approve: bool = False) -> None:
    res = api_json(
        page,
        "PUT",
        "/api/settings/providers",
        {
            "keys": {"anthropic": DEFAULT_PROVIDER_KEY, "openai": DEFAULT_PROVIDER_KEY},
            "auto_approve_tools": auto_approve,
        },
    )
    assert res["status"] == 200, f"PUT /api/settings/providers failed: {res}"


def api_json(page: Page, method: str, path: str, body: Any = None) -> dict[str, Any]:
    return page.evaluate(
        """async ([method, path, body]) => {
          const token = sessionStorage.getItem('re-search-token')
            || document.querySelector('meta[name="re-search-csrf"]')?.content
            || '';
          const headers = {};
          if (token) headers['X-ReSearch-Token'] = token;
          const init = { method, credentials: 'same-origin', headers };
          if (body !== null && body !== undefined) {
            headers['Content-Type'] = 'application/json';
            init.body = JSON.stringify(body);
          }
          const resp = await fetch(path, init);
          const text = await resp.text();
          let data = null;
          try { data = text ? JSON.parse(text) : null; } catch { data = { raw: text }; }
          return { status: resp.status, data, raw: text };
        }""",
        [method, path, body],
    )


def assert_no_runtime_errors(install: H5Install, *, allow_sse_503: bool = False) -> None:
    assert not install.page_errors, f"unexpected pageerror(s): {install.page_errors}"
    bad_console = install.console_errors
    if allow_sse_503:
        bad_console = [
            msg for msg in bad_console
            if "503" not in msg and "Failed to load resource" not in msg and "ERR_FAILED" not in msg
        ]
    assert not bad_console, f"unexpected console.error(s): {bad_console}"


def drop_sse_once_and_reconnect(
    page: Page,
    ctx: BrowserContext,
    session_id: str,
    *,
    mode: str = "eof_reconnect",
) -> dict[str, Any]:
    """Force an active mid-turn SSE stream to drop once and wait for EventSource reconnect + reconcile."""
    before = page.evaluate("() => ({ conns: window.__h5Probe.sseConns.map(c => ({ idx: c.idx, opens: c.opens, errors: c.errors, url: c.url })), fetches: window.__h5Probe.reconcileFetches.length, maxSseId: window.__h5Probe.maxSseId, maxLedgerSeq: window.__h5Probe.maxLedgerSeq })")
    handled = {"dropped": False}
    pattern = f"**/api/sessions/{session_id}/events*"

    def _route_handler(route: Any) -> None:
        if not handled["dropped"]:
            handled["dropped"] = True
            if mode == "503":
                route.fulfill(status=503, content_type="text/plain", body="Service Unavailable")
            else:
                route.fulfill(
                    status=200,
                    headers={"Content-Type": "text/event-stream", "Cache-Control": "no-cache"},
                    body="retry: 60\n: simulated mid-turn SSE drop\n\n",
                )
            return
        route.continue_()

    page.route(pattern, _route_handler)
    try:
        ctx.set_offline(True)
        time.sleep(0.15)
        ctx.set_offline(False)

        deadline = time.monotonic() + 12.0
        while time.monotonic() < deadline:
            snap = page.evaluate(
                """() => {
                  const p = window.__h5Probe;
                  const conns = p.sseConns;
                  const latest = conns[conns.length - 1] || null;
                  return {
                    totalErrors: conns.reduce((a, c) => a + c.errors, 0),
                    totalOpens: conns.reduce((a, c) => a + c.opens, 0),
                    fetches: p.reconcileFetches.length,
                    maxSseId: p.maxSseId,
                    maxLedgerSeq: p.maxLedgerSeq,
                    latest,
                  };
                }"""
            )
            before_errs = sum(c["errors"] for c in before["conns"])
            before_opens = sum(c["opens"] for c in before["conns"])
            if (
                handled["dropped"]
                and snap["totalErrors"] > before_errs
                and snap["totalOpens"] > before_opens
                and snap["fetches"] > before["fetches"]
            ):
                return {"before": before, "after": snap, "dropped": True}
            time.sleep(0.08)
        raise AssertionError(f"SSE did not reconnect cleanly for {session_id}; before={before}, dropped={handled['dropped']}")
    finally:
        page.unroute(pattern)
