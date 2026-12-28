"""Loopback-only fixtures for the Windows installer upgrade check."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
from http.client import HTTPConnection
import json
from pathlib import Path
from queue import Queue
import re
import subprocess
import sys
import threading
import time
from urllib.parse import urlsplit
from zipfile import ZipFile


SESSION = "Windows upgrade session"
PROJECT = "Windows upgrade project"
FINDING = "The periodic boundary terms cancel."
FILE = "manuscript.tex"
ORIGINAL = "\\section{Initial draft}\n"
FINAL = "\\section{Reviewed manuscript}\n"
DRAFT = "\\section{Unsaved revision}\n"


class Workbench:
    def __init__(self, port, token):
        self.port = port
        self.token = token

    def request(self, method, path, body=None, *, timeout=10, raw=False):
        headers = {"X-ReSearch-Token": self.token}
        encoded = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            encoded = json.dumps(body).encode("utf-8")
        conn = HTTPConnection("127.0.0.1", self.port, timeout=timeout)
        try:
            conn.request(method, path, body=encoded, headers=headers)
            response = conn.getresponse()
            data = response.read()
        finally:
            conn.close()
        if response.status not in (200, 201):
            raise RuntimeError(f"{method} {path} returned {response.status}: {data[:512]!r}")
        return data if raw else json.loads(data)


@contextmanager
def installed_server(binary, root, version):
    process = subprocess.Popen(
        [
            str(binary), "ui", "--no-open", "true", "--print-url-json", "true",
            "--data-dir", str(root / "data"), "--workspace", str(root / "workspace"),
            "--port", "0", "--api-base", "http://127.0.0.1:9",
            "--claude", str(root / "disabled-claude.exe"),
            "--agy", str(root / "disabled-antigravity.exe"),
        ],
        stdout=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    try:
        lines = Queue()
        reader = threading.Thread(target=lambda: lines.put(process.stdout.readline()), daemon=True)
        reader.start()
        try:
            launch = json.loads(lines.get(timeout=30))
            url = urlsplit(launch["base_url"])
            token = launch["token"]
            assert url.scheme == "http" and url.netloc == f"127.0.0.1:{url.port}"
            assert url.path in ("", "/") and not url.query and not url.fragment
            assert re.fullmatch(r"[a-f0-9]{64}", token)
        except Exception:
            raise RuntimeError("The installed CLI did not announce a valid loopback server.") from None
        api = Workbench(url.port, token)
        assert api.request("GET", "/api/health")["version"] == version
        if sys.platform == "win32":
            assert api.request("GET", "/api/connections")["capabilities"]["sympy_worker"] == "configured"
        yield api
    finally:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=15)
        process.stdout.close()


def approve_edit(api, session_path, manuscript, content, version, sample):
    with ThreadPoolExecutor(max_workers=1) as pool:
        initial = manuscript.read_bytes()
        started = time.monotonic()
        edit = pool.submit(
            api.request, "POST", f"{session_path}/latex/patch",
            {"path": FILE, "content": content, "expected_sha256": hashlib.sha256(initial).hexdigest()},
            timeout=150,
        )
        while True:
            pending = api.request("GET", f"{session_path}/approvals")["pending"]
            if pending:
                break
            if edit.done():
                edit.result()
                raise RuntimeError("The manuscript edit completed without requesting approval.")
            if time.monotonic() - started > 120:
                raise RuntimeError("The manuscript approval did not appear before its deadline.")
            time.sleep(0.05)
        (approval,) = pending
        assert approval["caller"] == "user:canvas"
        assert manuscript.read_bytes() == initial, "The file changed before approval."
        elapsed_ms = (time.monotonic() - started) * 1000
        print(f"upgrade_manuscript version={version} sample={sample} approval_ms={elapsed_ms:.2f}", flush=True)
        api.request(
            "POST", f"{session_path}/approvals/{approval['call_id']}",
            {"digest": approval["digest"], "approved": True, "approve_for_session": False},
        )
        assert edit.result()["ok"]
        assert manuscript.read_text(encoding="utf-8") == content


def seed(binary, root, version):
    workspace = root / "workspace"
    workspace.mkdir(parents=True)
    manuscript = workspace / FILE
    manuscript.write_bytes(ORIGINAL.encode("utf-8"))
    with installed_server(binary, root, version) as api:
        api.request("PUT", "/api/settings/providers", {"auto_approve_tools": False})
        session = api.request("POST", "/api/sessions", {"mode": "research", "title": SESSION})["id"]
        session_path = f"/api/sessions/{session}"
        project = api.request("POST", "/api/projects", {"title": PROJECT})["id"]
        project_path = f"/api/projects/{project}"
        api.request("PUT", f"{project_path}/sessions/{session}", {})
        api.request("POST", f"{project_path}/items", {
            "kind": "finding", "text": FINDING, "session_id": session,
        })
        api.request("POST", f"{session_path}/upload", {"files": [{
            "name": "source.tex",
            "content_base64": base64.b64encode(b"\\section{Boundary terms}\n").decode("ascii"),
        }]})
        for sample, content in enumerate(("\\section{First review}\n", FINAL), start=1):
            approve_edit(api, session_path, manuscript, content, version, sample)
        api.request("PUT", f"{session_path}/manuscript-drafts", {
            "workspace": str(workspace), "path": FILE,
            "draft": {"text": DRAFT, "originalContent": FINAL, "fileHash": None},
        })
        report = api.request("POST", f"{session_path}/verify", {})
        assert report["ok"] and report["event_count"] > 0
        backup = root / "baseline.research-backup.zip"
        backup.write_bytes(api.request("GET", f"{project_path}/export?format=backup", raw=True))
        with ZipFile(backup) as archive:
            assert archive.testzip() is None and archive.namelist()
        state = {
            "session": session, "project": project,
            "head": report["head_hash"], "events": report["event_count"],
            "backup_sha256": hashlib.sha256(backup.read_bytes()).hexdigest(),
        }
    (root / "expected.json").write_text(json.dumps(state), encoding="utf-8")


def recover(binary, root, version):
    state = json.loads((root / "expected.json").read_text(encoding="utf-8"))
    session_path = f"/api/sessions/{state['session']}"
    with installed_server(binary, root, version) as api:
        session = api.request("GET", session_path)
        assert session["title"] == SESSION and session["sources"]
        project = api.request("GET", f"/api/projects/{state['project']}")
        assert project["title"] == PROJECT and state["session"] in project["session_ids"]
        assert any(item["text"] == FINDING for item in project["items"])
        assert api.request("GET", "/api/settings/providers")["auto_approve_tools"] is False
        (draft,) = api.request("GET", f"{session_path}/manuscript-drafts")["drafts"]
        assert draft["path"] == FILE and draft["draft"]["text"] == DRAFT
        report = api.request("POST", f"{session_path}/verify", {})
        assert report["head_hash"] == state["head"] and report["event_count"] == state["events"]
    assert (root / "workspace" / FILE).read_text(encoding="utf-8") == FINAL
    assert hashlib.sha256((root / "baseline.research-backup.zip").read_bytes()).hexdigest() == state["backup_sha256"]
    print(f"Upgrade to {version} preserved project, session, source, settings, manuscript, draft, backup, and ledger head.", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("seed", "recover"))
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    action = seed if args.phase == "seed" else recover
    action(args.binary.resolve(), args.root.resolve(), args.version)
