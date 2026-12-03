"""Unit tests verifying Playwright browser journey shard partitioning."""

import ast
import re
from pathlib import Path
import sys
import tomllib
import unittest

TESTS_DIR = Path(__file__).resolve().parent
if str(TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(TESTS_DIR))

from workbench_browser import JOURNEY_NAMES, parse_shard_spec, select_shard

# Rust integration tests run only in the ds-e2e job (they need the real `core` binary), never
# in the two desktop-server shards. Must match the workflow; see the workflow test below.
E2E_ONLY = {"solve_cli_e2e_parity", "solve_call_counts"}


class WorkbenchBrowserShardTests(unittest.TestCase):
    def test_journey_catalog_has_all_21_unique_journeys_and_matches_builder(self):
        self.assertEqual(len(JOURNEY_NAMES), 21)
        self.assertEqual(len(set(JOURNEY_NAMES)), 21)

        source = (TESTS_DIR / "workbench_browser.py").read_text(encoding="utf-8")
        tree = ast.parse(source)
        builder = next(
            node
            for node in tree.body
            if isinstance(node, ast.FunctionDef) and node.name == "_build_journeys"
        )
        list_node = next(
            stmt.value
            for stmt in builder.body
            if isinstance(stmt, ast.Assign)
            and any(isinstance(t, ast.Name) and t.id == "all_journeys" for t in stmt.targets)
        )
        self.assertIsInstance(list_node, ast.List)
        builder_names = []
        for elt in list_node.elts:
            self.assertIsInstance(elt, ast.Tuple)
            self.assertIsInstance(elt.elts[0], ast.Constant)
            builder_names.append(elt.elts[0].value)
        self.assertEqual(builder_names, list(JOURNEY_NAMES))

    def test_default_single_shard_returns_all_journeys_in_order(self):
        self.assertEqual(select_shard(JOURNEY_NAMES, "1/1"), list(JOURNEY_NAMES))

    def test_shard_partitions_are_disjoint_balanced_and_complete(self):
        for total in (1, 2, 3, 4, 5, 7, 21):
            shards = [
                select_shard(JOURNEY_NAMES, f"{index}/{total}")
                for index in range(1, total + 1)
            ]
            lengths = [len(shard) for shard in shards]
            self.assertTrue(all(length > 0 for length in lengths), f"empty shard for total={total}")
            self.assertLessEqual(max(lengths) - min(lengths), 1, f"unbalanced shards for total={total}")
            flattened = [name for shard in shards for name in shard]
            self.assertEqual(len(flattened), 21, f"duplicate/dropped journey for total={total}")
            self.assertEqual(set(flattened), set(JOURNEY_NAMES), f"union mismatch for total={total}")

    def test_two_shard_split_counts(self):
        shard1 = select_shard(JOURNEY_NAMES, "1/2")
        shard2 = select_shard(JOURNEY_NAMES, "2/2")
        self.assertEqual(len(shard1), 11)
        self.assertEqual(len(shard2), 10)
        self.assertTrue(set(shard1).isdisjoint(shard2))
        self.assertEqual(set(shard1) | set(shard2), set(JOURNEY_NAMES))

    def test_invalid_shard_specs_raise_value_error(self):
        for bad in ("", "1", "0/2", "3/2", "-1/2", "1/0", "a/b", "1/2/3", " 1/2", "1/2 ", "+1/2"):
            with self.subTest(spec=bad):
                with self.assertRaises(ValueError):
                    parse_shard_spec(bad)

    def test_desktop_server_rust_integration_shards_cover_all_files(self):
        manifest = tomllib.loads((TESTS_DIR.parent / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertNotIn("test", manifest, "Custom [[test]] targets must be added to shard discovery")
        all_stems = sorted(p.stem for p in TESTS_DIR.glob("*.rs"))
        self.assertGreaterEqual(len(all_stems), 100)
        self.assertLessEqual(E2E_ONLY, set(all_stems))
        sharded_pool = [s for s in all_stems if s not in E2E_ONLY]
        shard1 = select_shard(sharded_pool, "1/2")
        shard2 = select_shard(sharded_pool, "2/2")
        self.assertEqual(len(shard1) + len(shard2) + len(E2E_ONLY), len(all_stems))
        self.assertLessEqual(abs(len(shard1) - len(shard2)), 1)
        self.assertTrue(set(shard1).isdisjoint(shard2))
        self.assertTrue(E2E_ONLY.isdisjoint(set(shard1) | set(shard2)))
        self.assertEqual(E2E_ONLY | set(shard1) | set(shard2), set(all_stems))

    def test_workflow_uses_the_same_e2e_only_set(self):
        workflow = (TESTS_DIR.parents[2] / ".github" / "workflows" / "workbench-checks.yml").read_text(encoding="utf-8")
        exclusions = re.findall(r"p\.stem not in \(([^)]*)\)", workflow)
        self.assertEqual(len(exclusions), 2, "expected the two desktop-server shard lines")
        for found in exclusions:
            self.assertEqual(set(ast.literal_eval(f"({found},)")), E2E_ONLY, found)
        e2e_line = next(line for line in workflow.splitlines() if "--test solve_cli_e2e_parity" in line)
        self.assertEqual(set(re.findall(r"--test (\w+)", e2e_line)), E2E_ONLY)
        # Every test that needs the real core binary must be in the E2E-only set.
        needs_core = {p.stem for p in TESTS_DIR.glob("*.rs") if "resolve_real_core_exe" in p.read_text(encoding="utf-8")}
        self.assertLessEqual(needs_core, E2E_ONLY)

if __name__ == "__main__":
    unittest.main()
