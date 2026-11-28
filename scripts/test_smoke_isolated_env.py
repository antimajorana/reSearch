#!/usr/bin/env python3
"""Unit tests for scripts/smoke_isolated_env.py."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import smoke_isolated_env as sie  # noqa: E402


def _write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _snapshot_tree(root: Path) -> dict[str, tuple[bytes, int]]:
    snap: dict[str, tuple[bytes, int]] = {}
    for item in sorted(root.rglob("*")):
        rel = item.relative_to(root).as_posix()
        if item.is_file():
            st = item.stat()
            snap[rel] = (item.read_bytes(), st.st_mtime_ns)
        elif item.is_dir():
            snap[rel + "/"] = (b"<DIR>", 0)
    return snap


def _populate_realistic_source(root: Path) -> None:
    # Model sign-in / credential files (allowlisted)
    _write_bytes(
        root / "providers.json",
        b'{"providers":{"openai":{"api_key":"sk-test-123"}}}\n',
    )
    _write_bytes(root / "chatgpt" / "registration.dpapi", b"\x01\x02reg-dpapi")
    _write_bytes(root / "chatgpt" / "credentials.dpapi", b"\x03\x04cred-dpapi")

    # Lock / temp files inside chatgpt/ (must NOT be copied)
    _write_bytes(root / "chatgpt" / ".lock", b"")
    _write_bytes(root / "chatgpt" / ".credentials.dpapi.123.tmp", b"partial")

    # User research data & settings (must NOT be copied by default)
    _write_bytes(root / "ledger.db", b"SQLite format 3\x00ledger")
    _write_bytes(root / "ledger.db-wal", b"wal-bytes")
    _write_bytes(root / "sessions" / "sess-001" / "meta.json", b'{"title":"Secret"}')
    _write_bytes(root / "sessions" / "sess-001" / "sources" / "paper.pdf", b"%PDF-1.7")
    _write_bytes(root / "blobs" / "ab" / "abcdef01", b"blob-content")
    _write_bytes(root / "library" / "library.db", b"library-sqlite")
    _write_bytes(root / "library" / "lessons.db", b"lessons-sqlite")
    _write_bytes(root / "projects.json", b'{"projects":[{"id":"p1"}]}')
    _write_bytes(root / "experiments.json", b'{"experiments":[]}')
    _write_bytes(root / "subagents.json", b'{"subagents":[]}')
    _write_bytes(root / "investigation_settings.json", b'{"orient_call_cap":8}')
    _write_bytes(root / "ui_settings.json", b'{"default_provider":"openai"}')
    _write_bytes(root / "lit_settings.json", b'{"openalex_api_key":"oa-key"}')
    _write_bytes(root / "zotero.sqlite", b"zotero-db")
    _write_bytes(root / "runtime" / "python.exe", b"MZ")
    _write_bytes(root / "manuscript-drafts.lock", b"")


class TestSmokeIsolatedEnv(unittest.TestCase):
    def test_copies_only_auth_files_and_excludes_user_data(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)

            with sie.isolated_smoke_env(source_dir=source) as env:
                self.assertEqual(env.source_dir, source)
                self.assertTrue(env.data_dir.is_dir())
                self.assertNotEqual(env.data_dir.resolve(), source.resolve())
                self.assertEqual(env.copied_files, sie.MODEL_AUTH_PATHS)
                self.assertEqual(env.missing_files, ())

                # Verify exact copied file set in temp dir
                actual_files = sorted(
                    p.relative_to(env.data_dir).as_posix()
                    for p in env.data_dir.rglob("*")
                    if p.is_file()
                )
                self.assertEqual(actual_files, sorted(sie.MODEL_AUTH_PATHS))

                # Verify exact bytes match
                for rel in sie.MODEL_AUTH_PATHS:
                    self.assertEqual(
                        (env.data_dir / rel).read_bytes(),
                        (source / rel).read_bytes(),
                    )

                # Verify user data was never copied
                for forbidden in (
                    "sessions",
                    "ledger.db",
                    "ledger.db-wal",
                    "blobs",
                    "library",
                    "projects.json",
                    "experiments.json",
                    "subagents.json",
                    "investigation_settings.json",
                    "ui_settings.json",
                    "lit_settings.json",
                    "zotero.sqlite",
                    "runtime",
                    "manuscript-drafts.lock",
                    "chatgpt/.lock",
                    "chatgpt/.credentials.dpapi.123.tmp",
                ):
                    self.assertFalse(
                        (env.data_dir / forbidden).exists(),
                        f"{forbidden} must not be copied into isolated smoke dir",
                    )

    def test_source_dir_untouched_when_temp_dir_is_mutated(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)
            before = _snapshot_tree(source)

            with sie.isolated_smoke_env(source_dir=source) as env:
                # Mutate copied credentials and create fresh smoke research data
                (env.data_dir / "providers.json").write_bytes(b'{"providers":{}}\n')
                (env.data_dir / "chatgpt" / "credentials.dpapi").write_bytes(b"refreshed")
                (env.data_dir / "chatgpt" / "registration.dpapi").unlink()
                _write_bytes(env.data_dir / "ledger.db", b"smoke-ledger")
                _write_bytes(
                    env.data_dir / "sessions" / "smoke-1" / "meta.json",
                    b'{"title":"Smoke"}',
                )
                _write_bytes(env.data_dir / "projects.json", b'{"projects":[]}')

            after = _snapshot_tree(source)
            self.assertEqual(before, after)

    def test_cleanup_on_normal_exit_and_on_exception(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)

            with sie.isolated_smoke_env(source_dir=source) as env:
                temp_path = env.data_dir
                self.assertTrue(temp_path.exists())
            self.assertFalse(temp_path.exists())

            temp_path_err: Path | None = None
            with self.assertRaisesRegex(RuntimeError, "boom"):
                with sie.isolated_smoke_env(source_dir=source) as env:
                    temp_path_err = env.data_dir
                    self.assertTrue(temp_path_err.exists())
                    raise RuntimeError("boom")
            assert temp_path_err is not None
            self.assertFalse(temp_path_err.exists())

    def test_keep_true_preserves_temp_dir(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)

            kept_dir: Path | None = None
            try:
                with sie.isolated_smoke_env(source_dir=source, keep=True) as env:
                    kept_dir = env.data_dir
                    self.assertTrue(env.keep)
                assert kept_dir is not None
                self.assertTrue(kept_dir.is_dir())
                self.assertTrue((kept_dir / "providers.json").is_file())
                self.assertFalse((kept_dir / "sessions").exists())
            finally:
                if kept_dir is not None and kept_dir.exists():
                    sie._remove_tree(kept_dir)

    def test_missing_source_dir_and_partial_auth_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing_source = Path(tmp) / "does-not-exist"
            with sie.isolated_smoke_env(source_dir=missing_source) as env:
                self.assertTrue(env.data_dir.is_dir())
                self.assertEqual(env.copied_files, ())
                self.assertEqual(env.missing_files, sie.MODEL_AUTH_PATHS)
                self.assertEqual(list(env.data_dir.iterdir()), [])

            partial_source = Path(tmp) / "partial"
            _write_bytes(partial_source / "providers.json", b'{"providers":{}}\n')
            with sie.isolated_smoke_env(source_dir=partial_source) as env:
                self.assertEqual(env.copied_files, ("providers.json",))
                self.assertEqual(
                    env.missing_files,
                    ("chatgpt/registration.dpapi", "chatgpt/credentials.dpapi"),
                )
                self.assertFalse((env.data_dir / "chatgpt").exists())

    def test_opt_in_settings_flags(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)

            with sie.isolated_smoke_env(
                source_dir=source,
                include_ui_settings=True,
                include_lit_settings=True,
            ) as env:
                self.assertIn("ui_settings.json", env.copied_files)
                self.assertIn("lit_settings.json", env.copied_files)
                self.assertTrue((env.data_dir / "ui_settings.json").is_file())
                self.assertTrue((env.data_dir / "lit_settings.json").is_file())
                self.assertFalse((env.data_dir / "sessions").exists())
                self.assertFalse((env.data_dir / "ledger.db").exists())

    def test_skips_symlinked_auth_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)
            real_is_symlink = Path.is_symlink

            def fake_is_symlink(self_path: Path) -> bool:
                if self_path.name == "providers.json":
                    return True
                return real_is_symlink(self_path)

            with mock.patch.object(Path, "is_symlink", fake_is_symlink):
                with sie.isolated_smoke_env(source_dir=source) as env:
                    self.assertNotIn("providers.json", env.copied_files)
                    self.assertIn("providers.json", env.missing_files)
                    self.assertFalse((env.data_dir / "providers.json").exists())
                    self.assertTrue((env.data_dir / "chatgpt" / "credentials.dpapi").is_file())

    def test_default_source_data_dir_precedence(self) -> None:
        self.assertEqual(
            sie.default_source_data_dir(
                {
                    "RE_SEARCH_DATA": "/custom/re-search",
                    "RESEARCH_CORE_DATA": "/legacy/core",
                    "LOCALAPPDATA": "C:/Users/example/AppData/Local",
                }
            ),
            Path("/custom/re-search"),
        )
        self.assertEqual(
            sie.default_source_data_dir(
                {
                    "RESEARCH_CORE_DATA": "/legacy/core",
                    "LOCALAPPDATA": "C:/Users/example/AppData/Local",
                }
            ),
            Path("/legacy/core"),
        )
        self.assertEqual(
            sie.default_source_data_dir({"LOCALAPPDATA": "C:/Users/example/AppData/Local"}),
            Path("C:/Users/example/AppData/Local") / "re-search",
        )

    def test_env_vars_overrides_re_search_data_and_clears_legacy(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source"
            with sie.isolated_smoke_env(source_dir=source) as env:
                sub_env = env.env_vars(
                    {
                        "RE_SEARCH_DATA": str(source),
                        "RESEARCH_CORE_DATA": str(source),
                        "KEEP_ME": "1",
                    }
                )
                self.assertEqual(sub_env["RE_SEARCH_DATA"], str(env.data_dir))
                self.assertNotIn("RESEARCH_CORE_DATA", sub_env)
                self.assertEqual(sub_env["KEEP_ME"], "1")

    def test_cli_runs_command_isolated_and_cleans_up(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)
            before = _snapshot_tree(source)
            marker_out = Path(tmp) / "observed_dir.txt"

            probe = (
                "import os, pathlib; "
                "d = pathlib.Path(os.environ['RE_SEARCH_DATA']); "
                "assert (d / 'providers.json').is_file(); "
                "assert not (d / 'sessions').exists(); "
                "(d / 'providers.json').write_text('mutated', encoding='utf-8'); "
                "(d / 'smoke.txt').write_text('ok', encoding='utf-8'); "
                f"pathlib.Path({str(marker_out)!r}).write_text(str(d), encoding='utf-8')"
            )
            script = SCRIPTS_DIR / "smoke_isolated_env.py"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--source-dir",
                    str(source),
                    "--",
                    sys.executable,
                    "-c",
                    probe,
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            observed = Path(marker_out.read_text(encoding="utf-8"))
            self.assertFalse(observed.exists(), "temp dir should be cleaned up after CLI command")
            self.assertEqual(before, _snapshot_tree(source))

    def test_cli_keep_json_and_error_without_command_or_keep(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-data"
            _populate_realistic_source(source)
            script = SCRIPTS_DIR / "smoke_isolated_env.py"

            bad = subprocess.run(
                [sys.executable, str(script), "--source-dir", str(source)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(bad.returncode, 0)

            kept = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--source-dir",
                    str(source),
                    "--keep",
                    "--json",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(kept.returncode, 0, kept.stderr)
            payload = json.loads(kept.stdout)
            kept_path = Path(payload["data_dir"])
            try:
                self.assertTrue(kept_path.is_dir())
                self.assertTrue(payload["kept"])
                self.assertEqual(payload["copied_files"], list(sie.MODEL_AUTH_PATHS))
            finally:
                sie._remove_tree(kept_path)


if __name__ == "__main__":
    unittest.main()
