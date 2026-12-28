"""Exercise the actual guided UI against the repo's scripted CLI. Never a live grade."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from playwright.sync_api import sync_playwright
from live_windows import (BENCHMARKS, HELD_GUIDED, MODEL, RESEARCH, REVIEWER, VERSION,
                          NativeApp, isolated_env, read_launch)


def script(root, text, model=MODEL, tools=()):
    frames = [
        {"event": "init", "init": {"permission_mode": "request-review", "tools": tools, "model": model}},
        {"event": "step_update", "step_update": {"step_index": 0, "state": "DONE",
                                                "step_type": "agent_response", "text_delta": text}},
        {"event": "result", "result": {"status": "SUCCESS", "num_turns": 1, "response": text}},
    ]
    (root / "script.ndjson").write_text("\n".join(map(json.dumps, frames)), encoding="utf-8")


class FixtureApp(NativeApp):
    """Only the CLI's replies are scripted. Keep all assertions in the live runner."""

    def __init__(self, page, root):
        super().__init__(page, 35, MODEL, REVIEWER)
        self.root = root

    def guided_turn(self, path, action, note, case):
        script(self.root, "Scripted step.", REVIEWER if action == "review" else MODEL)
        return super().guided_turn(path, action, note, case)

    def message(self, path, prompt, case, **options):
        script(self.root, "Scripted reply.", tools=["call_mcp_tool"])
        return super().message(path, prompt, case, **options)

    def explore(self, case):
        script(self.root, json.dumps({
            "restatement": "Test cross-cut correlations on a chain.",
            "assumptions": ["Finite spin chain"],
            "subclaims": [{"text": "Test entanglement", "idea_quote": "entanglement across a cut"},
                          {"text": "Test correlations", "idea_quote": "pairs of individual spins"}],
            "terms": [{"term": "Entanglement", "aliases": ["entropy"]}],
            "perspectives": [{"kind": "exact", "question": "Find spin examples",
                              "queries": [{"provider": "arxiv", "q": "spin chain correlations"}]},
                             {"kind": "other_names", "question": "Alternative names",
                              "queries": [{"provider": "inspire", "q": "entanglement entropy"}]}],
            "questions": [], "exclusions": [],
        }))
        return super().explore(case)


def extra_cases(app):
    failures = []
    for name in [*HELD_GUIDED, "cluster", "paper", *RESEARCH]:
        case = {"transcript": []}
        try:
            if name in HELD_GUIDED:
                app.held_guided(name, case)
            elif name == "cluster":
                app.explore(case)
            elif name == "paper":
                app.investigate(case)
            else:
                app.research(name, case)
            print(f"PASS scripted held-out {name} entries={len(case['transcript'])}", flush=True)
        except Exception as exc:
            print(f"FAIL scripted held-out {name} entries={len(case['transcript'])} {exc}", flush=True)
            failures.append(name)
    if failures:
        raise AssertionError(f"Failed scripted cases: {failures}")


def run(binary, all_modes=False):
    fixtures = Path(__file__).resolve().parents[2] / "crates/cli-route/fixtures"
    with tempfile.TemporaryDirectory(prefix="research-scripted-") as directory, sync_playwright() as pw:
        root = Path(directory)
        agy = root / "agy.exe"
        subprocess.run(["rustc", str(fixtures / "fake_agy.rs"), "-o", str(agy)], check=True)
        shutil.copyfile(fixtures / "agy_models_1_5_13.txt", root / "models.txt")
        (root / "version.txt").write_text(VERSION, encoding="utf-8")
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
                app = FixtureApp(page, root)
                app.request("PUT", "/api/settings/providers",
                            {"auto_approve_tools": False, "paper_readers_enabled": False})
                catalog = app.catalog(VERSION)
                for i, (name, *_rest) in enumerate(BENCHMARKS):
                    script(root, "### 1. Direct argument\n### 2. Contradiction\nScripted transport test only.")
                    case = {"transcript": []}
                    app.benchmark(i, catalog, case)
                    assert len(case["transcript"]) == 7
                    assert json.loads((root / "mcp_copy.json").read_text()) == {"mcpServers": {}}
                    print(f"PASS scripted Antigravity UI {name} turns=7", flush=True)
                assert (root / "invocations.txt").read_text().count("--input-format") == 42
                if all_modes:
                    extra_cases(app)
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=15)


if __name__ == "__main__":
    if os.name != "nt":
        raise SystemExit("Windows Job Object required.")
    run(Path(sys.argv[1]).resolve(strict=True), "--all-modes" in sys.argv[2:])
