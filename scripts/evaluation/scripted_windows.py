"""Exercise the actual guided UI against the repo's scripted CLI. Never a live grade."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from playwright.sync_api import sync_playwright
from live_windows import BENCHMARKS, MODEL, REVIEWER, VERSION, NativeApp, isolated_env, read_launch


def run(binary):
    fixtures = Path(__file__).resolve().parents[2] / "crates/cli-route/fixtures"
    with tempfile.TemporaryDirectory(prefix="research-scripted-") as directory, sync_playwright() as pw:
        root = Path(directory)
        agy = root / "agy.exe"
        subprocess.run(["rustc", str(fixtures / "fake_agy.rs"), "-o", str(agy)], check=True)
        shutil.copyfile(fixtures / "agy_models_1_5_13.txt", root / "models.txt")
        (root / "version.txt").write_text(VERSION, encoding="utf-8")
        frames = [
            {"event":"init", "init":{"permission_mode":"request-review", "tools":[], "model":MODEL}},
            {"event":"result", "result":{"status":"SUCCESS","num_turns":1,
             "response":"### 1. Direct argument\n### 2. Contradiction\nScripted transport test only."}},
        ]
        (root / "script.ndjson").write_text("\n".join(map(json.dumps, frames)), encoding="utf-8")
        data, work = root / "data", root / "workspace"
        data.mkdir()
        work.mkdir()
        proc = subprocess.Popen(
            [str(binary), "ui", "--no-open", "true", "--print-url-json", "true",
             "--port", "0", "--data-dir", str(data), "--workspace", str(work),
             "--agy", str(agy), "--claude", str(root / "absent.exe"), "--api-base", "http://127.0.0.1:9"],
            cwd=work, env=isolated_env(root), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        )
        try:
            url, origin = read_launch(proc)
            with pw.chromium.launch(headless=True) as browser:
                context = browser.new_context(service_workers="block")
                context.route("**/*", lambda route: route.continue_()
                              if route.request.url.startswith(origin + "/") else route.abort())
                page = context.new_page()
                page.goto(url, wait_until="domcontentloaded")
                page.locator("#app-shell").wait_for(state="visible")
                app = NativeApp(page, 35, MODEL, REVIEWER)
                catalog = app.catalog(VERSION)
                for i, (name, *_rest) in enumerate(BENCHMARKS):
                    case = {"transcript": []}
                    app.benchmark(i, catalog, case)
                    assert len(case["transcript"]) == 7
                    assert json.loads((root / "mcp_copy.json").read_text()) == {"mcpServers": {}}
                    print(f"PASS scripted Antigravity UI {name} turns=7", flush=True)
                assert (root / "invocations.txt").read_text().count("--input-format") == 42
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=15)


if __name__ == "__main__":
    if os.name != "nt":
        raise SystemExit("Windows Job Object required.")
    run(Path(sys.argv[1]).resolve(strict=True))
