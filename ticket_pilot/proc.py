"""Subprocess runner that automatically injects tp's GitHub credentials for gh and git."""
from __future__ import annotations

import subprocess
from collections.abc import Mapping

from .integrations import github


def run(cmd: list[str], cwd: str | None = None, timeout: float = 300, check: bool = True,
        env: Mapping[str, str] | None = None, input: str | None = None) -> subprocess.CompletedProcess[str]:
    # every gh call needs tp's token; git only for https remotes, and local git commands must work without one
    run_env: Mapping[str, str] | None = env
    if cmd and cmd[0] in ("gh", "git"):
        run_env = github.gh_env(env, required=cmd[0] == "gh")
    p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=timeout, env=run_env, input=input)
    if check and p.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd[:4])}... failed ({p.returncode}): {p.stderr.strip()[-800:] or p.stdout.strip()[-800:]}")
    return p
