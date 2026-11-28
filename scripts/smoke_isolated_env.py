#!/usr/bin/env python3
"""Create an isolated temporary reSearch data directory for smoke tests.

Copies ONLY allowlisted model sign-in / credential files from a source reSearch
data directory (default ``%LOCALAPPDATA%\\re-search``) into a fresh temporary
directory, without ever modifying the source directory or copying user research
data (sessions, ledger databases, blobs, library, projects, experiments, etc.).

Credential layout in ``<data_dir>`` (verified against the Rust crates):
- ``providers.json`` (``crates/agent/src/provider_config.rs``):
  API keys, base URLs, default models, and role assignments.
- ``chatgpt/registration.dpapi`` & ``chatgpt/credentials.dpapi``
  (``crates/chatgpt-auth/src/vault.rs``):
  Windows DPAPI-encrypted "Sign in with ChatGPT" registration and OAuth tokens.

Excluded by design (never copied):
- ``sessions/``, ``ledger.db`` (+ ``-wal`` / ``-shm``), ``blobs/``,
  ``library/``, ``projects.json``, ``experiments.json``, ``subagents.json``,
  ``investigation_settings.json``, ``zotero.sqlite``, ``runtime/``,
  ``manuscript-drafts.lock``, ``chatgpt/.lock``, and temporary files.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Iterator, Mapping, Sequence

# Strictly allowlisted relative POSIX paths for model sign-in credentials.
MODEL_AUTH_PATHS: tuple[str, ...] = (
    "providers.json",
    "chatgpt/registration.dpapi",
    "chatgpt/credentials.dpapi",
)

UI_SETTINGS_PATH = "ui_settings.json"
LIT_SETTINGS_PATH = "lit_settings.json"

# Documented user-data entries that must never enter the default allowlist.
EXCLUDED_USER_DATA_ENTRIES: frozenset[str] = frozenset(
    {
        "sessions",
        "ledger.db",
        "ledger.db-wal",
        "ledger.db-shm",
        "blobs",
        "library",
        "projects.json",
        "experiments.json",
        "subagents.json",
        "investigation_settings.json",
        "zotero.sqlite",
        "runtime",
        "manuscript-drafts.lock",
        "chatgpt/.lock",
    }
)


def default_source_data_dir(env: Mapping[str, str] | None = None) -> Path:
    """Resolve the default reSearch data directory matching ``desktop-app``."""
    environ = os.environ if env is None else env
    for var in ("RE_SEARCH_DATA", "RESEARCH_CORE_DATA"):
        value = environ.get(var, "").strip()
        if value:
            return Path(value)
    local_app_data = environ.get("LOCALAPPDATA", "").strip()
    if local_app_data:
        return Path(local_app_data) / "re-search"
    return Path.home() / ".local" / "share" / "re-search"


def _allowlisted_paths(
    *,
    include_ui_settings: bool = False,
    include_lit_settings: bool = False,
) -> tuple[str, ...]:
    paths = list(MODEL_AUTH_PATHS)
    if include_ui_settings:
        paths.append(UI_SETTINGS_PATH)
    if include_lit_settings:
        paths.append(LIT_SETTINGS_PATH)
    return tuple(paths)


def _is_safe_regular_file(source_root: Path, rel_posix: str) -> Path | None:
    """Return the source path iff it is a non-symlink regular file under source_root."""
    parts = PurePosixPath(rel_posix).parts
    if not parts or any(p in ("", ".", "..") for p in parts):
        raise ValueError(f"Invalid allowlisted relative path: {rel_posix!r}")

    cur = source_root
    if not cur.exists() or cur.is_symlink() or not cur.is_dir():
        return None
    resolved_root = cur.resolve()

    for part in parts[:-1]:
        cur = cur / part
        if not cur.exists() or cur.is_symlink() or not cur.is_dir():
            return None

    target = cur / parts[-1]
    if not target.exists() or target.is_symlink() or not target.is_file():
        return None

    try:
        target.resolve().relative_to(resolved_root)
    except ValueError:
        return None
    return target


def _chmod_private(path: Path, mode: int) -> None:
    if os.name != "nt":
        try:
            os.chmod(path, mode)
        except OSError:
            pass


def _copy_file_readonly_source(src: Path, dst: Path) -> None:
    """Read raw bytes from ``src`` (read-only) and write an independent copy to ``dst``."""
    dst.parent.mkdir(parents=True, exist_ok=True)
    _chmod_private(dst.parent, 0o700)
    with src.open("rb") as fh:
        data = fh.read()
    with dst.open("wb") as fh:
        fh.write(data)
    _chmod_private(dst, 0o600)


def _remove_tree(path: Path) -> None:
    if not path.exists():
        return

    def _handle_readonly(func, p, _exc_info):  # type: ignore[no-untyped-def]
        try:
            os.chmod(p, stat.S_IWRITE | stat.S_IREAD)
        except OSError:
            pass
        func(p)

    if sys.version_info >= (3, 12):
        shutil.rmtree(path, onexc=_handle_readonly)
    else:
        shutil.rmtree(path, onerror=_handle_readonly)


@dataclass(frozen=True)
class IsolatedSmokeEnv:
    """Metadata and helpers for a prepared isolated smoke-test data directory."""

    data_dir: Path
    source_dir: Path
    copied_files: tuple[str, ...]
    missing_files: tuple[str, ...]
    keep: bool = False

    def env_vars(self, base_env: Mapping[str, str] | None = None) -> dict[str, str]:
        """Return a subprocess environment pointing reSearch at ``self.data_dir``."""
        merged = dict(os.environ if base_env is None else base_env)
        merged["RE_SEARCH_DATA"] = str(self.data_dir)
        merged.pop("RESEARCH_CORE_DATA", None)
        return merged

    def cleanup(self) -> None:
        """Delete the temporary data directory."""
        _remove_tree(self.data_dir)


def prepare_isolated_smoke_env(
    source_dir: str | os.PathLike[str] | None = None,
    *,
    keep: bool = False,
    prefix: str = "re-search-smoke-",
    parent_dir: str | os.PathLike[str] | None = None,
    include_ui_settings: bool = False,
    include_lit_settings: bool = False,
) -> IsolatedSmokeEnv:
    """Create an isolated temporary data dir and copy only allowlisted auth files."""
    resolved_source = (
        default_source_data_dir() if source_dir is None else Path(source_dir)
    )
    parent = None if parent_dir is None else str(Path(parent_dir))
    if parent is not None:
        Path(parent).mkdir(parents=True, exist_ok=True)
    temp_dir = Path(tempfile.mkdtemp(prefix=prefix, dir=parent))
    _chmod_private(temp_dir, 0o700)

    copied: list[str] = []
    missing: list[str] = []
    allowlist = _allowlisted_paths(
        include_ui_settings=include_ui_settings,
        include_lit_settings=include_lit_settings,
    )
    try:
        for rel in allowlist:
            src = _is_safe_regular_file(resolved_source, rel)
            if src is None:
                missing.append(rel)
                continue
            dst = temp_dir.joinpath(*PurePosixPath(rel).parts)
            _copy_file_readonly_source(src, dst)
            copied.append(rel)
    except Exception:
        _remove_tree(temp_dir)
        raise

    return IsolatedSmokeEnv(
        data_dir=temp_dir,
        source_dir=resolved_source,
        copied_files=tuple(copied),
        missing_files=tuple(missing),
        keep=keep,
    )


@contextlib.contextmanager
def isolated_smoke_env(
    source_dir: str | os.PathLike[str] | None = None,
    keep: bool = False,
    *,
    prefix: str = "re-search-smoke-",
    parent_dir: str | os.PathLike[str] | None = None,
    include_ui_settings: bool = False,
    include_lit_settings: bool = False,
) -> Iterator[IsolatedSmokeEnv]:
    """Context manager yielding an :class:`IsolatedSmokeEnv` cleaned up on exit."""
    env = prepare_isolated_smoke_env(
        source_dir=source_dir,
        keep=keep,
        prefix=prefix,
        parent_dir=parent_dir,
        include_ui_settings=include_ui_settings,
        include_lit_settings=include_lit_settings,
    )
    try:
        yield env
    finally:
        if not keep:
            env.cleanup()


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Create an isolated temporary reSearch data directory seeded only "
            "with read-only model sign-in credentials."
        )
    )
    parser.add_argument(
        "--source-dir",
        type=Path,
        default=None,
        help="Source reSearch data directory (default: RE_SEARCH_DATA or %%LOCALAPPDATA%%\\re-search).",
    )
    parser.add_argument(
        "--keep",
        action="store_true",
        help="Keep the temporary data directory after exiting instead of deleting it.",
    )
    parser.add_argument(
        "--parent-dir",
        type=Path,
        default=None,
        help="Optional parent directory in which to create the temporary data directory.",
    )
    parser.add_argument(
        "--prefix",
        default="re-search-smoke-",
        help="Prefix for the created temporary directory name.",
    )
    parser.add_argument(
        "--include-ui-settings",
        action="store_true",
        help="Opt-in: also copy ui_settings.json (e.g., Antigravity consent acknowledgement).",
    )
    parser.add_argument(
        "--include-lit-settings",
        action="store_true",
        help="Opt-in: also copy lit_settings.json (optional OpenAlex API key).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit environment summary as JSON (when no command is run).",
    )
    parser.add_argument(
        "command",
        nargs=argparse.REMAINDER,
        help="Optional command to execute with RE_SEARCH_DATA pointed at the isolated directory (prefix with --).",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    cmd = list(args.command)
    if cmd and cmd[0] == "--":
        cmd = cmd[1:]

    if not cmd and not args.keep:
        parser.error(
            "Provide a command after `--` to run inside the isolated environment, "
            "or pass `--keep` to create a persistent temporary directory and print its path."
        )

    with isolated_smoke_env(
        source_dir=args.source_dir,
        keep=args.keep,
        prefix=args.prefix,
        parent_dir=args.parent_dir,
        include_ui_settings=args.include_ui_settings,
        include_lit_settings=args.include_lit_settings,
    ) as smoke:
        if not cmd:
            if args.json:
                print(
                    json.dumps(
                        {
                            "data_dir": str(smoke.data_dir),
                            "source_dir": str(smoke.source_dir),
                            "copied_files": list(smoke.copied_files),
                            "missing_files": list(smoke.missing_files),
                            "kept": smoke.keep,
                        }
                    )
                )
            else:
                print(smoke.data_dir)
            return 0

        completed = subprocess.run(cmd, env=smoke.env_vars(), check=False)
        return int(completed.returncode)


if __name__ == "__main__":
    sys.exit(main())
