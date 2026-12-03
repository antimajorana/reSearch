"""F11: the export bundle's run_all_checks.py must not count uncompared or skipped steps as passed."""

import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[2] / "crates" / "export" / "src" / "replay_checks.py"

STUB_WORKER = '''
def make_namespace():
    return {}

def runtime_environment():
    return {}

def evaluate(code, namespace, exprs_in=None):
    out = "1\\n" if "print" in code else ""
    return {"stdout": out, "stderr": "", "truncated": False}
'''


class ReplaySummaryTest(unittest.TestCase):
    def run_bundle(self, steps, solve_checks=None):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            shutil.copy(SCRIPT, root / "run_all_checks.py")
            runtime = root / "_re_search_runtime"
            runtime.mkdir()
            (runtime / "__init__.py").write_text("", encoding="utf-8")
            (runtime / "worker.py").write_text(STUB_WORKER, encoding="utf-8")
            (root / "code").mkdir()
            entries = []
            for name, code, recorded in steps:
                (root / "code" / name).write_bytes(code.encode("utf-8"))
                entries.append({
                    "path": f"code/{name}",
                    "sha256": hashlib.sha256(code.encode("utf-8")).hexdigest(),
                    "recorded_result": recorded,
                })
            manifest = {
                "schema_version": 1,
                "workers": [{"steps": entries}],
                "runtime_files": [],
                "source_files": [],
                "solve_checks": solve_checks or [],
            }
            (root / "replay_manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, "run_all_checks.py"], cwd=root, capture_output=True, text=True, check=False
            )
            return proc.returncode, proc.stdout

    def test_uncompared_step_is_not_reported_as_passed(self):
        code, out = self.run_bundle([("step_15.py", "x = 1\n", {"value": "1"})])
        self.assertEqual(code, 0, out)
        self.assertIn("UNCOMPARED: code/step_15.py", out)
        self.assertIn("0 step(s) matched recorded results; 1 ran without a comparable recorded result", out)
        self.assertIn("no recorded results were compared", out)
        self.assertNotIn("passed", out)

    def test_matched_and_uncompared_steps_are_counted_separately(self):
        steps = [
            ("step_1.py", "print(1)\n", {"stdout": "1\n", "truncated": False}),
            ("step_2.py", "y = 2\n", {"value": "2"}),
        ]
        code, out = self.run_bundle(steps)
        self.assertEqual(code, 0, out)
        self.assertIn("MATCH: code/step_1.py (stdout)", out)
        self.assertIn("1 step(s) matched recorded results; 1 ran without", out)
        self.assertNotIn("no recorded results were compared", out)

    def test_skipped_solve_checks_are_not_counted_as_matched(self):
        script = _load_script()
        checks = [{"check_id": "chk-1", "name": "identity_symbolic", "outcome": "not_run"}]
        lines = script.replay_summary([[]], checks)
        self.assertIn("[run_all_checks] 0 solve check(s) matched; 1 skipped", lines)
        self.assertEqual(script.solve_check_skip_reason(checks[0]), "was not_run")


def _load_script():
    import importlib.util

    spec = importlib.util.spec_from_file_location("replay_checks_under_test", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


if __name__ == "__main__":
    unittest.main()
