"""Locate and prepare the bundled `llmrace` native binary."""

from __future__ import annotations

import os
import shutil
import stat
import sys


def binary_filename() -> str:
    """Return the platform executable filename."""
    return "llmrace.exe" if sys.platform == "win32" else "llmrace"


def bundled_binary_path() -> str:
    """Return the expected path to the wheel-bundled `llmrace` binary."""
    return os.path.join(os.path.dirname(os.path.abspath(__file__)), "bin", binary_filename())


def ensure_executable(path: str) -> None:
    """Restore executable permission bits stripped during wheel installation."""
    if sys.platform == "win32":
        return
    mode = os.stat(path).st_mode
    if not mode & stat.S_IXUSR:
        os.chmod(path, mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def find_binary(*, allow_path_fallback: bool = True) -> str:
    """Resolve the `llmrace` executable path.

    Checks `LLMRACE_BIN` first, then the wheel-bundled binary, and finally
    `PATH` when `allow_path_fallback` is True.
    """
    override = os.environ.get("LLMRACE_BIN")
    if override and os.path.isfile(override):
        ensure_executable(override)
        return override

    bundled = bundled_binary_path()
    if os.path.isfile(bundled):
        ensure_executable(bundled)
        return bundled

    if allow_path_fallback:
        on_path = shutil.which("llmrace")
        if on_path:
            return on_path

    raise FileNotFoundError(
        f"llmrace: bundled binary not found at {bundled}\n"
        "This wheel may not match your platform; see "
        "https://github.com/dfbustosus/llmrace#install for alternatives."
    )
