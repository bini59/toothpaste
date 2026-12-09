"""Subprocess runner that automatically injects tp's GitHub credentials for gh and git."""
from __future__ import annotations

import subprocess
from collections.abc import Mapping, Sequence

from .effects import active_effects
from .integrations import github


def _raw_run(
    cmd: Sequence[str],
    cwd: str | None = None,
    timeout: float = 300,
    check: bool = True,
    env: Mapping[str, str] | None = None,
    input: str | None = None,
    *,
    use_raw_env: bool = False,
) -> subprocess.CompletedProcess[str]:
    cmd_list = list(cmd)
    # every gh call needs tp's token; git only for https remotes, and local git commands must work without one
    run_env: Mapping[str, str] | None = env
    if cmd_list and cmd_list[0] in ("gh", "git"):
        env_fn = github.raw_gh_env if use_raw_env else github.gh_env
        run_env = env_fn(env, required=cmd_list[0] == "gh")
    p = subprocess.run(cmd_list, cwd=cwd, capture_output=True, text=True, timeout=timeout, env=run_env, input=input)
    if check and p.returncode != 0:
        raise RuntimeError(
            f"{' '.join(cmd_list[:4])}... failed ({p.returncode}): {p.stderr.strip()[-800:] or p.stdout.strip()[-800:]}"
        )
    return p


class DefaultGitClient:
    """Default GitClient backed by subprocess.run."""

    def run(
        self,
        cmd: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 300,
        check: bool = True,
        env: Mapping[str, str] | None = None,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        return _raw_run(cmd, cwd=cwd, timeout=timeout, check=check, env=env, input=input, use_raw_env=True)


def run(
    cmd: list[str],
    cwd: str | None = None,
    timeout: float = 300,
    check: bool = True,
    env: Mapping[str, str] | None = None,
    input: str | None = None,
) -> subprocess.CompletedProcess[str]:
    if (eff := active_effects()) is not None:
        if cmd and cmd[0] == "gh":
            return eff.github.run(cmd[1:], cwd=cwd, timeout=timeout, check=check, input=input)
        return eff.git.run(cmd, cwd=cwd, timeout=timeout, check=check, env=env, input=input)
    return _raw_run(cmd, cwd=cwd, timeout=timeout, check=check, env=env, input=input)
