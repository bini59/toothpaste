"""Project onboarding (TP-87, 프로젝트 추가 wizard): pick a GitHub repo and Asana projects from lists, check or clone
the local checkout. Saving goes through the normal POST /api/config (config.update), not through here.

  github_repos / asana_projects   lists for the pickers, cached in memory for CACHE_S (refresh=True refetches)
  check_path(path, github)         is it a git checkout whose origin is that GitHub repo (https/ssh spelling ignored)
  start_clone(github, name)        `gh repo clone` into <clone_root>/<name> in a background thread; clone_status polls it
  create_repo(...)                 `gh repo create` via gh_env(), invalidate the GitHub cache, then start_clone
"""
from __future__ import annotations

import itertools
import json
import os
import re
import subprocess
import threading
import time
from pathlib import Path

from . import config_runtime
from .integrations import asana
from .integrations import github as github_api

CACHE_S = 300
GITHUB_RE = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")
NAME_RE = re.compile(r"[A-Za-z0-9_.-]+")  # same rule as config.validate for repo names
OWNER_RE = re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?")
CREATE_REPO_OPTIONS = frozenset({"name", "owner", "description", "private", "init_readme"})
MAX_DESCRIPTION_LEN = 350
MAX_REPO_NAME_LEN = 100
_GITHUB_URL_RE = re.compile(r"github\.com[:/]+([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+?)(?:\.git)?/?$")
_HTTP_401_RE = re.compile(r"(?:\bhttp\s+401\b|\(401\)|\bstatus\s*[:=]?\s*401\b)")
_HTTP_403_RE = re.compile(r"(?:\bhttp\s+403\b|\(403\)|\bstatus\s*[:=]?\s*403\b)")
_HTTP_404_RE = re.compile(r"(?:\bhttp\s+404\b|\(404\)|\bstatus\s*[:=]?\s*404\b)")
_cache: dict[str, tuple[float, list]] = {}
_cache_gen: dict[str, int] = {}
_lock = threading.Lock()
_jobs: dict[int, dict] = {}  # ponytail: in-memory clone jobs, lost on a dashboard restart (the clone itself still lands)
_ids = itertools.count(1)


class OnboardError(RuntimeError):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


def invalidate_github_cache() -> None:
    _cache_gen["github"] = _cache_gen.get("github", 0) + 1
    _cache.pop("github", None)


def _cached(key: str, fetch, refresh: bool) -> list:
    hit = _cache.get(key)
    if hit and not refresh and time.monotonic() - hit[0] < CACHE_S:
        return hit[1]
    gen = _cache_gen.get(key, 0)
    data = fetch()
    if _cache_gen.get(key, 0) == gen:
        _cache[key] = (time.monotonic(), data)
    return data


def _fetch_github() -> list[dict]:
    p = subprocess.run(["gh", "api", "user/repos?affiliation=owner,collaborator,organization_member&per_page=100",
                        "--paginate", "--jq", ".[] | select(.archived | not) | {full_name, description, default_branch}"],
                       capture_output=True, text=True, timeout=120, env=github_api.gh_env())
    if p.returncode != 0:
        raise RuntimeError(f"gh api user/repos 실패 (대시보드 설정의 GitHub 연결 확인): {p.stderr.strip()[-400:]}")
    return sorted((json.loads(ln) for ln in p.stdout.splitlines() if ln.strip()), key=lambda r: r["full_name"].lower())


def _fetch_asana() -> list[dict]:
    ps = asana.asana_all("/projects", {"workspace": asana.asana_workspace(), "archived": False, "opt_fields": "name"})
    return sorted(({"gid": str(p["gid"]), "name": p.get("name") or ""} for p in ps), key=lambda p: p["name"].lower())


def github_repos(refresh: bool = False) -> dict:
    """{repos: [{full_name, description, default_branch}]} without the already registered ones, or {repos: [], error}."""
    try:
        repos = _cached("github", _fetch_github, refresh)
    except Exception as e:  # noqa: BLE001  shown as a hint, the wizard still works with a typed path
        return {"repos": [], "error": str(e)}
    taken = {norm_github(r.get("github") or "") for r in config_runtime.project_map()["repos"].values()}
    return {"repos": [r for r in repos if r["full_name"].lower() not in taken]}


def asana_projects(refresh: bool = False) -> dict:
    """{projects: [{gid, name}]} of the workspace without hidden_projects, or {projects: [], error}."""
    try:
        ps = _cached("asana:" + asana.asana_workspace(), _fetch_asana, refresh)  # a newly picked workspace refetches
    except Exception as e:  # noqa: BLE001  AsanaError (no PAT, API) / no workspace
        return {"projects": [], "error": str(e)}
    hidden = {str(g) for g in config_runtime.project_map().get("hidden_projects") or {}}
    return {"projects": [p for p in ps if p["gid"] not in hidden]}


def norm_github(url: str) -> str:
    """owner/repo (lowercase) of a GitHub remote in any spelling: https, ssh, git@host:, with or without .git."""
    u = url.strip().removesuffix("/").removesuffix(".git")
    m = re.search(r"github\.com[:/]+([^/]+/[^/]+)$", u)
    return (m.group(1) if m else u).lower()


def _valid_github(github) -> str:
    if not isinstance(github, str) or not GITHUB_RE.fullmatch(github):
        raise SystemExit("github은 owner/repo 형식이어야 해요")
    return github


def check_path(path, github) -> dict:
    """{exists, is_git, origin, matches}: path is a folder, the root of a git checkout, and its origin is the github repo."""
    _valid_github(github)
    if not isinstance(path, str) or not path.strip():
        raise SystemExit("경로가 비어 있어요")
    d = Path(os.path.expanduser(path.strip()))
    if not d.is_absolute():
        raise SystemExit("절대 경로를 넣어 주세요 (~/ 가능)")
    out = {"exists": d.is_dir(), "is_git": False, "origin": None, "matches": False}
    if not out["exists"]:
        return out
    top = subprocess.run(["git", "-C", str(d), "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    # the checkout root itself, not a subfolder of one (worktrees, checks and dev commands run from path)
    out["is_git"] = top.returncode == 0 and os.path.realpath(top.stdout.strip()) == os.path.realpath(d)
    if out["is_git"]:
        o = subprocess.run(["git", "-C", str(d), "remote", "get-url", "origin"], capture_output=True, text=True)
        out["origin"] = (o.stdout.strip() or None) if o.returncode == 0 else None
        out["matches"] = bool(out["origin"]) and norm_github(out["origin"]) == github.lower()
    return out


def clone_root() -> Path:
    return Path(os.path.realpath(os.path.expanduser(config_runtime.settings()["clone_root"])))


def clone_target(name) -> Path:
    """<clone_root>/<name>; a name that would leave clone_root ('..', '.') is refused."""
    if not isinstance(name, str) or not NAME_RE.fullmatch(name):
        raise SystemExit("레포 이름은 영문, 숫자, _ . - 만 써요")
    root = clone_root()
    t = Path(os.path.realpath(root / name))
    if t.parent != root:
        raise SystemExit(f"클론 위치가 clone_root({root}) 밖이에요: {name}")
    return t


def start_clone(github, name) -> dict:
    """{id, path, status}. An existing target is not touched: status 'exists' (the wizard checks it as a typed path)."""
    _valid_github(github)
    t = clone_target(name)
    with _lock:
        if any(j["path"] == str(t) and j["status"] == "running" for j in _jobs.values()):
            raise SystemExit(f"{t}에 이미 클론하는 중이에요")
        jid = next(_ids)
        job = _jobs[jid] = {"id": jid, "github": github, "path": str(t), "status": "running", "error": None}
        if t.exists() or os.path.lexists(t.parent / name):
            job["status"] = "exists"
            return dict(job)
    t.parent.mkdir(parents=True, exist_ok=True)
    threading.Thread(target=_clone, args=(job,), daemon=True).start()
    return dict(job)


def _clone(job: dict):
    try:
        p = subprocess.run(["gh", "repo", "clone", job["github"], job["path"]], capture_output=True, text=True,
                           timeout=1800, stdin=subprocess.DEVNULL, env=github_api.gh_env())
        job.update(status="done" if p.returncode == 0 else "error",
                   error=None if p.returncode == 0 else (p.stderr.strip() or p.stdout.strip())[-2000:])
    except Exception as e:  # noqa: BLE001  timeout, gh missing
        job.update(status="error", error=str(e))


def clone_status(jid: int) -> dict | None:
    j = _jobs.get(jid)
    return dict(j) if j else None


def _validate_create_repo_inputs(
    name,
    owner=None,
    description=None,
    private=True,
    init_readme=False,
) -> tuple[str, str | None, str | None, bool, bool]:
    if (
        not isinstance(name, str)
        or not NAME_RE.fullmatch(name)
        or name.startswith("-")
        or name in (".", "..")
        or len(name) > MAX_REPO_NAME_LEN
        or name.lower().endswith(".git")
    ):
        raise SystemExit("레포 이름은 영문, 숫자, _ . - 만 써요 (최대 100자, 하이픈 시작/.git 끝 불가)")
    clean_owner: str | None = None
    if owner is not None:
        if not isinstance(owner, str):
            raise SystemExit("owner는 문자열이어야 해요")
        s = owner.strip()
        if s:
            if not OWNER_RE.fullmatch(s):
                raise SystemExit("owner는 영문, 숫자, - 만 쓸 수 있어요 (1~39자, 시작/끝 하이픈 불가)")
            clean_owner = s
    clean_desc: str | None = None
    if description is not None:
        if not isinstance(description, str):
            raise SystemExit("description은 문자열이어야 해요")
        s = description.strip()
        if s:
            if len(s) > MAX_DESCRIPTION_LEN:
                raise SystemExit(f"설명은 {MAX_DESCRIPTION_LEN}자 이내여야 해요")
            if any(ord(ch) < 32 or ord(ch) == 127 for ch in s):
                raise SystemExit("설명에 제어 문자나 줄바꿈을 넣을 수 없어요")
            clean_desc = s
    if not isinstance(private, bool):
        raise SystemExit("private는 true/false여야 해요")
    if not isinstance(init_readme, bool):
        raise SystemExit("init_readme는 true/false여야 해요")
    return name, clean_owner, clean_desc, private, init_readme


def _parse_created_github(stdout: str, fallback: str) -> str:
    for line in stdout.splitlines():
        m = _GITHUB_URL_RE.search(line.strip())
        if m:
            return m.group(1)
    if GITHUB_RE.fullmatch(fallback):
        return fallback
    return ""


def _create_repo_error(target_repo: str, returncode: int, stderr: str, stdout: str) -> OnboardError:
    detail = (stderr.strip() or stdout.strip())[-800:]
    low = detail.lower()
    if any(k in low for k in ("name already exists", "already exists", "repository exists")):
        return OnboardError(f"같은 이름의 GitHub 레포가 이미 있어요 ({target_repo}): {detail}", status=409)
    if _HTTP_401_RE.search(low) or any(
        k in low for k in ("bad credentials", "not logged in", "authentication failed", "invalid token")
    ):
        return OnboardError(f"GitHub 인증에 실패했어요. 대시보드 설정에서 GitHub를 다시 연결해 주세요: {detail}", status=401)
    if "rate limit" in low:
        return OnboardError(f"GitHub API 요청 한도에 걸렸어요. 잠시 뒤 다시 시도해 주세요: {detail}", status=429)
    if _HTTP_403_RE.search(low) or any(
        k in low
        for k in (
            "forbidden",
            "permission",
            "resource not accessible",
            "insufficient",
            "must have admin",
            "admin access",
            "saml",
            "missing required scope",
            "insufficient scope",
            "needs the ",
        )
    ):
        return OnboardError(
            f"GitHub 레포 생성 권한이 부족해요 ({target_repo}). 조직 권한이나 OAuth 스코프를 확인해 주세요: {detail}",
            status=403,
        )
    if _HTTP_404_RE.search(low) or any(
        k in low for k in ("could not resolve to an organization", "could not resolve to a user", "repository not found")
    ):
        return OnboardError(f"GitHub owner를 찾지 못했어요 ({target_repo}): {detail}", status=404)
    return OnboardError(f"GitHub 레포 생성에 실패했어요 ({target_repo}): {detail or f'exit {returncode}'}", status=502)


def create_repo(
    name,
    *,
    owner=None,
    description=None,
    private=True,
    init_readme=False,
) -> dict:
    """Create a GitHub repo with `gh repo create`, invalidate the repo cache, and start cloning into <clone_root>/<name>."""
    clean_name, clean_owner, clean_desc, is_private, with_readme = _validate_create_repo_inputs(
        name,
        owner=owner,
        description=description,
        private=private,
        init_readme=init_readme,
    )
    target = clone_target(clean_name)
    link_path = target.parent / clean_name
    with _lock:
        if any(j["path"] == str(target) and j["status"] == "running" for j in _jobs.values()):
            raise OnboardError(f"{target}에 이미 클론하는 중이에요", status=409)
    if target.exists() or os.path.lexists(link_path):
        conflict = target if target.exists() else link_path
        raise OnboardError(
            f"로컬 경로가 이미 있어요: {conflict} (덮어쓰지 않았어요. 기존 경로를 확인하거나 다른 이름을 써 주세요)",
            status=409,
        )
    try:
        env = github_api.gh_env()
    except github_api.GitHubNotConnected as e:
        raise OnboardError(str(e), status=400) from None
    except RuntimeError as e:
        raise OnboardError(f"GitHub 인증 정보를 읽지 못했어요: {e}", status=500) from None

    target_repo = f"{clean_owner}/{clean_name}" if clean_owner else clean_name
    cmd = ["gh", "repo", "create", target_repo, "--private" if is_private else "--public"]
    if clean_desc is not None:
        cmd.append(f"--description={clean_desc}")
    if with_readme:
        cmd.append("--add-readme")

    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL, env=env)
    except subprocess.TimeoutExpired:
        invalidate_github_cache()
        raise OnboardError(
            "GitHub 레포 생성 시간이 초과됐어요. 잠시 뒤 GitHub 레포 목록을 새로고침해 확인해 주세요",
            status=504,
        ) from None
    except FileNotFoundError:
        raise OnboardError(
            "gh CLI를 찾지 못했어요. 서버에 GitHub CLI가 설치되어 있는지 확인해 주세요",
            status=500,
        ) from None
    except OSError as e:
        raise OnboardError(f"gh CLI 실행에 실패했어요: {e}", status=500) from None

    if p.returncode != 0:
        raise _create_repo_error(target_repo, p.returncode, p.stderr, p.stdout)

    invalidate_github_cache()

    github = _parse_created_github(p.stdout, target_repo)
    if not github:
        try:
            u = subprocess.run(
                ["gh", "api", "user", "--jq", ".login"],
                capture_output=True,
                text=True,
                timeout=30,
                stdin=subprocess.DEVNULL,
                env=env,
            )
            login = u.stdout.strip() if u.returncode == 0 else ""
        except (subprocess.TimeoutExpired, OSError):
            login = ""
        if login and OWNER_RE.fullmatch(login):
            github = f"{login}/{clean_name}"
        else:
            raise OnboardError(
                "레포는 생성됐지만 owner/repo 이름을 확인하지 못했어요. GitHub 레포 목록을 새로고침해 주세요",
                status=502,
            )

    try:
        job = start_clone(github, clean_name)
    except SystemExit as e:
        raise OnboardError(f"GitHub 레포({github})는 생성됐지만 클론을 시작하지 못했어요: {e}", status=409) from None
    return {"github": github, "path": job["path"], "clone": job}
