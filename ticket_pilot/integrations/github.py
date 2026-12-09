"""GitHub token / gh CLI environment and API helpers (TP-112)."""
from __future__ import annotations

import json
import os
import subprocess
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from .. import runtime, secrets
from ..effects import active_effects

# tp and its agents use their own OAuth token (dashboard 설정 > GitHub 연결, server.py), never the owner's `gh` login:
# GH_TOKEN carries the token and GH_CONFIG_DIR points gh at an empty tp-only dir instead of ~/.config/gh.
GITHUB_KEYCHAIN: str = "ticket-pilot-github"
GH_CONFIG_DIR: Path = runtime.DATA / "gh"
# https git uses the same token: drop every configured credential helper (the owner's gh login, osxkeychain), then gh's.
# Without a token gh's helper is left out too: it falls back to the owner's keychain entry even with an empty GH_CONFIG_DIR.
GIT_NO_CREDENTIAL_ENV: dict[str, str] = {
    "GIT_CONFIG_COUNT": "1",
    "GIT_CONFIG_KEY_0": "credential.helper",
    "GIT_CONFIG_VALUE_0": "",
    "GIT_TERMINAL_PROMPT": "0",
}
GIT_CREDENTIAL_ENV: dict[str, str] = {
    **GIT_NO_CREDENTIAL_ENV,
    "GIT_CONFIG_COUNT": "2",
    "GIT_CONFIG_KEY_1": "credential.helper",
    "GIT_CONFIG_VALUE_1": "!gh auth git-credential",
}


class GitHubNotConnected(RuntimeError):
    def __init__(self) -> None:
        super().__init__("GitHub가 연결되지 않았어요. 대시보드 설정에서 GitHub를 연결하세요")


def _raw_github_token() -> str | None:
    return secrets.secret_get(GITHUB_KEYCHAIN, "github")  # ponytail: one `security` call per gh/git run, cache if it ever shows up


def github_token() -> str | None:
    if (eff := active_effects()) is not None:
        return eff.github.token()
    return _raw_github_token()


def _build_gh_env(base: Mapping[str, str] | None, required: bool, tok: str | None) -> dict[str, str]:
    if not tok and required:
        raise GitHubNotConnected()
    env = {
        k: v
        for k, v in (os.environ if base is None else base).items()
        if k not in ("GITHUB_TOKEN", "GH_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN")
    }
    GH_CONFIG_DIR.mkdir(parents=True, exist_ok=True)
    env.update(GIT_CREDENTIAL_ENV if tok else GIT_NO_CREDENTIAL_ENV, GH_CONFIG_DIR=str(GH_CONFIG_DIR))
    if tok:
        env["GH_TOKEN"] = tok
    return env


def raw_gh_env(base: Mapping[str, str] | None = None, required: bool = True) -> dict[str, str]:
    try:
        tok = _raw_github_token()
    except RuntimeError:
        if required:
            raise
        tok = None
    return _build_gh_env(base, required, tok)


def gh_env(base: Mapping[str, str] | None = None, required: bool = True) -> dict[str, str]:
    """base (default os.environ) with tp's GitHub token for gh and https git. required: raise GitHubNotConnected
    when no token is stored; otherwise gh/git just fail to authenticate (never with the owner's login)."""
    try:
        tok = github_token()
    except RuntimeError:  # secrets.json unreadable: gh says why; local git works without a token
        if required:
            raise
        tok = None
    return _build_gh_env(base, required, tok)


def _raw_run_gh(
    cmd: Sequence[str],
    cwd: str | None = None,
    timeout: float = 120,
    check: bool = True,
    input: str | None = None,
    *,
    use_raw_env: bool = False,
) -> subprocess.CompletedProcess[str]:
    cmd_list = list(cmd)
    env = raw_gh_env(None, required=True) if use_raw_env else gh_env(None, required=True)
    p = subprocess.run(cmd_list, cwd=cwd, capture_output=True, text=True, timeout=timeout, env=env, input=input)
    if check and p.returncode != 0:
        raise RuntimeError(
            f"{' '.join(cmd_list[:4])}... failed ({p.returncode}): {p.stderr.strip()[-800:] or p.stdout.strip()[-800:]}"
        )
    return p


def _raw_gh_api(
    method: str,
    path: str,
    body: dict[str, Any] | None = None,
    timeout: float = 120,
    *,
    use_raw_env: bool = False,
) -> Any:
    cmd = ["gh", "api", "-X", method, path]
    if body is not None:
        cmd += ["--input", "-"]
    p = _raw_run_gh(
        cmd,
        timeout=timeout,
        input=json.dumps(body) if body is not None else None,
        use_raw_env=use_raw_env,
    )
    return json.loads(p.stdout or "{}")


def _raw_gh_json(args: Sequence[str], cwd: str | None = None, *, use_raw_env: bool = False) -> Any:
    p = _raw_run_gh(["gh", *args], cwd=cwd, timeout=120, use_raw_env=use_raw_env)
    return json.loads(p.stdout or "null")


class DefaultGitHubClient:
    """Default GitHubClient backed by the gh CLI and keychain/secrets token."""

    def token(self) -> str | None:
        return _raw_github_token()

    def run(
        self,
        args: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 180,
        check: bool = True,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        return _raw_run_gh(["gh", *args], cwd=cwd, timeout=timeout, check=check, input=input, use_raw_env=True)

    def api(
        self,
        method: str,
        path: str,
        body: dict[str, Any] | None = None,
        timeout: float = 120,
    ) -> Any:
        return _raw_gh_api(method, path, body=body, timeout=timeout, use_raw_env=True)

    def json(self, args: Sequence[str], *, cwd: str | None = None) -> Any:
        return _raw_gh_json(args, cwd=cwd, use_raw_env=True)


def gh_api(method: str, path: str, body: dict[str, Any] | None = None, timeout: float = 120) -> Any:
    if (eff := active_effects()) is not None:
        return eff.github.api(method, path, body=body, timeout=timeout)
    return _raw_gh_api(method, path, body=body, timeout=timeout)


def gh_json(args: list[str], cwd: str | None = None) -> Any:
    if (eff := active_effects()) is not None:
        return eff.github.json(args, cwd=cwd)
    return _raw_gh_json(args, cwd=cwd)
