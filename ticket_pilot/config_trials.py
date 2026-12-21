"""Base-branch check trial runs and dashboard config state payloads."""
from __future__ import annotations

import copy
import json
import os
import re
import subprocess
import sys
from pathlib import Path

from . import agent_fallback
from . import checks as K
from . import config_runtime
from . import config_store
from . import config_validation
from . import doctor
from .integrations import github
from .storage import db as storage_db
from .storage import records
from .config_schema import AGENTS, AGENT_EFFORTS, MERGES, MODES, NOTIFICATION_PRIORITIES, READ_ONLY, VERSIONS, ConfigError
from .config_store import _db, apply, backup_dir, changes, current, repo_names, repo_view, view
from .runtime import ROOT
from .storage.records import event, meta_get, meta_set, now

CANARY_META_KEY = "config_canary_rollouts"
_ROLLOUT_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,47}$")


def base_ref(repo: str) -> str:
    """The branch ticket PRs of this repo target: its feature base, else the GitHub default branch."""
    fb = config_runtime.feature_base(repo)
    if fb:
        return f"origin/{fb}"
    path = (config_runtime.project_map()["repos"].get(repo) or {}).get("path")
    if path:
        p = subprocess.run(["git", "-C", os.path.expanduser(path), "symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
                           capture_output=True, text=True)
        if p.returncode == 0 and p.stdout.strip():
            return p.stdout.strip()
    rr = config_runtime.repo_rules(repo)
    return f"origin/{rr['target']}" if rr else "origin/main"


def _alive(pid) -> bool:
    try:
        os.kill(int(pid), 0)
        return True
    except (OSError, TypeError, ValueError):
        return False


def check_runs(con) -> dict:
    """Latest trial run per repo; a 'running' row whose process is gone becomes an error."""
    out = {}
    for r in con.execute("SELECT * FROM config_check_runs WHERE id IN (SELECT max(id) FROM config_check_runs GROUP BY repo)"):
        r = dict(r)
        if r["status"] == "running" and not _alive(r["pid"]):
            con.execute("UPDATE config_check_runs SET status='error', error=?, finished_at=? WHERE id=?",
                        ("검사 프로세스가 끝나버렸어요 (로그 확인)", now(), r["id"]))
            con.commit()
            r.update(status="error", error="검사 프로세스가 끝나버렸어요 (로그 확인)")
        r["results"] = json.loads(r["results"]) if r["results"] else []
        out[r["repo"]] = r
    return out


def start_check_run(repo: str, *, db_fn=None, base_ref_fn=None) -> int:
    """Run the saved checks of repo on its base branch in the background (tp check --repo --ref --record)."""
    cfg = K.repo_checks(repo)
    if not cfg or cfg["ci"]:
        raise ConfigError([f"{repo}: 로컬 검사 명령이 없어요 (CI를 쓰는 레포는 GitHub 검사를 읽어요)"])
    with _db(db_fn=db_fn) as con:
        return _start_check_run(con, repo, K, base_ref_fn=base_ref_fn)


def _start_check_run(con, repo, K, *, base_ref_fn=None) -> int:
    live = con.execute("SELECT * FROM config_check_runs WHERE repo=? AND status='running' ORDER BY id DESC LIMIT 1",
                       (repo,)).fetchone()
    if live and _alive(live["pid"]):
        raise ConfigError([f"{repo}: 시험 실행이 이미 돌고 있어요 (#{live['id']})"])
    ref = (base_ref if base_ref_fn is None else base_ref_fn)(repo)
    rid = con.execute("INSERT INTO config_check_runs(repo,ref,status,started_at) VALUES(?,?, 'running', ?)",
                      (repo, ref, now())).lastrowid
    log = K.LOG_DIR / f"config-{repo}-{rid}.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    with open(log, "w") as f:
        proc = subprocess.Popen([sys.executable, "-m", "ticket_pilot.cli", "check", "--repo", repo, "--ref", ref,
                                 "--record", str(rid)], cwd=ROOT, stdout=f, stderr=subprocess.STDOUT,
                                stdin=subprocess.DEVNULL, start_new_session=True,
                                env={**os.environ, "PYTHONPATH": str(ROOT)})
    con.execute("UPDATE config_check_runs SET pid=?, log_path=? WHERE id=?", (proc.pid, str(log), rid))
    event(con, "config", f"{repo}: base 브랜치({ref}) 검사 시험 실행 #{rid} 시작")
    con.commit()
    return rid


def record_check_run(rid: int, repo: str, ref: str, *, db_fn=None):
    """Body of the detached trial: fetch the base branch, run the checks (checks.baseline), store the result."""
    con = (storage_db.db if db_fn is None else db_fn)()
    try:
        path = os.path.expanduser(config_runtime.project_map()["repos"][repo]["path"])
        if ref.startswith("origin/"):
            subprocess.run(["git", "-C", path, "fetch", "origin", ref.removeprefix("origin/")], timeout=300,
                           capture_output=True, env=github.gh_env(required=False))
        res = K.baseline(repo, ref)
        ok = all(r["status"] in K.OK for r in res)
        con.execute("UPDATE config_check_runs SET status=?, sha=?, results=?, finished_at=? WHERE id=?",
                    ("pass" if ok else "fail", res[0]["sha"] if res else None, json.dumps(res, ensure_ascii=False), now(), rid))
    except BaseException as e:  # noqa: BLE001  SystemExit from baseline included
        con.execute("UPDATE config_check_runs SET status='error', error=?, finished_at=? WHERE id=?", (str(e)[:800], now(), rid))
        con.commit()
        raise
    con.commit()


def trial_log(rid: int, name: str | None = None, *, db_fn=None) -> str | None:
    """Log of a trial run (one check's log, or the run's own output); only files under data/checks are served."""
    with _db(db_fn=db_fn) as con:
        r = con.execute("SELECT * FROM config_check_runs WHERE id=?", (rid,)).fetchone()
    if not r:
        return None
    path = r["log_path"]
    if name:
        path = next((x.get("log") for x in json.loads(r["results"] or "[]") if x.get("name") == name), None)
    f = Path(path or "-").resolve()
    if not f.is_relative_to(K.LOG_DIR.resolve()) or not f.is_file():
        return ""
    b = f.read_bytes()
    return ("…(앞부분 생략)\n" if len(b) > 400_000 else "") + b[-400_000:].decode("utf-8", "replace")


def repo_info(repo: str, *, db_fn=None, base_ref_fn=None) -> dict | None:
    """Filesystem and git base_ref metadata for a single configured repo."""
    with _db(db_fn=db_fn) as con:
        doc = current(con)
    r = view(doc)["repo"].get(repo)
    if r is None:
        return None
    p = Path(os.path.expanduser(r["path"])) if r.get("path") else None
    path_ok = bool(p and p.is_dir())
    base = None
    try:
        base = (base_ref if base_ref_fn is None else base_ref_fn)(repo) if r.get("checks") else None
    except Exception:  # noqa: BLE001
        pass
    workflows: list[str] = []
    if path_ok and p is not None:
        wf_dir = p / ".github" / "workflows"
        try:
            entries = list(wf_dir.iterdir()) if wf_dir.is_dir() else []
        except OSError:
            entries = []
        for entry in entries:
            if entry.suffix.lower() not in (".yml", ".yaml"):
                continue
            try:
                if entry.is_file():
                    workflows.append(entry.name)
            except OSError:
                continue
        workflows.sort()
    return {"repo": repo, "path_ok": path_ok,
            "review_md": bool(path_ok and p is not None and (p / "REVIEW.md").is_file()), "base_ref": base,
            "workflows": workflows}


def api_state(*, db_fn=None, backup_dir_fn=None) -> dict:
    with _db(db_fn=db_fn) as con:
        return _api_state(con, backup_dir_fn=backup_dir_fn)


def _api_state(con, *, backup_dir_fn=None) -> dict:
    doc = current(con)
    v = view(doc)
    known = {str(p["asana_gid"]): p["name"] for p in doc["project_map"]["projects"] if p.get("asana_gid")}
    for r in con.execute("SELECT DISTINCT project_gid, project_name FROM tickets WHERE project_gid NOT LIKE 'notion:%'"):
        known.setdefault(r["project_gid"], r["project_name"] or r["project_gid"])
    bdir = (backup_dir if backup_dir_fn is None else backup_dir_fn)()
    return {"config": v, "read_only": list(READ_ONLY), "modes": list(MODES),
            "merges": list(MERGES), "versions": list(VERSIONS), "agents": list(AGENTS),
            "agent_fallback": agent_fallback.status(con),
            "notification_priorities": list(NOTIFICATION_PRIORITIES),
            "agent_efforts": {k: list(v) for k, v in AGENT_EFFORTS.items()},
            "check_runs": check_runs(con), "projects": known,
            "imported_at": records.meta_get(con, "config_imported"),
            "backups": {"dir": str(bdir), "count": len(list(bdir.glob("config-*.json"))) if bdir.is_dir() else 0}}


def plan_check_run(repo: str, *, base_ref_fn=None) -> dict:
    """Dry-run check trial plan: resolve base_ref and active checks without writing DB or running commands."""
    cfg = K.repo_checks(repo)
    if not cfg or cfg["ci"]:
        raise ConfigError([f"{repo}: 로컬 검사 명령이 없어요 (CI를 쓰는 레포는 GitHub 검사를 읽어요)"])
    ref = (base_ref if base_ref_fn is None else base_ref_fn)(repo)
    return {
        "dry_run": True,
        "repo": repo,
        "ref": ref,
        "checks": [{"name": c["name"], "cmd": c["cmd"], "dir": c.get("dir")} for c in cfg["checks"]],
    }


def dry_run_config_change(con, scope: str, value, *, validate_fn=None) -> dict:
    """Validate and summarize a proposed config scope change without persisting anything."""
    old_doc = current(con)
    new_doc = apply(old_doc, scope, value)
    validator = config_validation.validate if validate_fn is None else validate_fn
    errors = validator(new_doc, old_doc, con=con)
    diff = changes(old_doc, new_doc)
    affected_repos: set[str] = set()
    if scope.startswith("repo."):
        affected_repos.add(scope.split(".", 1)[1])
    for ch in diff:
        if ch["scope"] not in ("global",) and not ch["scope"].startswith("project:"):
            affected_repos.add(ch["scope"])
    active_by_repo: dict[str, int] = {}
    if affected_repos:
        marks = ",".join("?" for _ in affected_repos)
        for row in con.execute(
            f"SELECT repo, COUNT(*) c FROM runs WHERE state='active' AND repo IN ({marks}) GROUP BY repo",
            tuple(sorted(affected_repos)),
        ):
            active_by_repo[str(row["repo"])] = int(row["c"])
    read_only_touched = sorted({
        ch["key"] for ch in diff if ch["scope"] == "global" and ch["key"].split(".", 1)[0] in READ_ONLY
    })
    deploy_modified = any(ch["key"] == "deploy" or ch["key"].startswith("deploy.") for ch in diff)
    return {
        "dry_run": True,
        "scope": scope,
        "valid": not errors,
        "errors": errors,
        "changes": diff,
        "affected_repos": sorted(affected_repos),
        "active_runs_by_repo": active_by_repo,
        "risk_flags": {
            "read_only_touched": read_only_touched,
            "deploy_modified": deploy_modified,
            "active_runs_affected": sum(active_by_repo.values()) > 0,
        },
    }


def _dedupe_repos(repos) -> list[str]:
    out: list[str] = []
    for r in repos or ():
        name = str(r).strip()
        if name and name not in out:
            out.append(name)
    return out


def _deep_merge_dict(base: dict, over: dict) -> dict:
    out = copy.deepcopy(base)
    for k, v in over.items():
        if isinstance(v, dict) and isinstance(out.get(k), dict):
            out[k] = _deep_merge_dict(out[k], v)
        else:
            out[k] = copy.deepcopy(v)
    return out


def _apply_repo_patch(doc: dict, repo: str, patch: dict) -> dict:
    cur = repo_view(doc, repo)
    merged = _deep_merge_dict(cur, patch)
    return apply(doc, f"repo.{repo}", merged)


def _validate_rollout_inputs(name: str, patch, canary_repos, all_repos: list[str]) -> list[str]:
    errs: list[str] = []
    if not isinstance(name, str) or not _ROLLOUT_NAME_RE.fullmatch(name):
        errs.append("롤아웃 이름은 영문 소문자, 숫자, . _ - 로 48자 이내여야 해요")
    if not isinstance(patch, dict) or not patch:
        errs.append("카나리 패치(patch)는 비어 있지 않은 객체여야 해요")
    repos = _dedupe_repos(canary_repos)
    if not repos:
        errs.append("카나리 대상 레포를 1개 이상 지정해야 해요")
    missing = [r for r in repos if r not in all_repos]
    if missing:
        errs.append(f"레포 목록에 없는 레포예요: {', '.join(missing)}")
    if errs:
        raise ConfigError(errs)
    return repos


def _active_runs_counts(con, repos: list[str]) -> dict[str, int]:
    if not repos:
        return {}
    marks = ",".join("?" for _ in repos)
    rows = con.execute(
        f"SELECT repo, COUNT(*) c FROM runs WHERE state='active' AND repo IN ({marks}) GROUP BY repo",
        tuple(repos),
    ).fetchall()
    return {str(r["repo"]): int(r["c"]) for r in rows}


def plan_canary_rollout(con, name: str, *, patch: dict, canary_repos, validate_fn=None) -> dict:
    """Preview a repo-scoped canary config patch without modifying settings."""
    old_doc = current(con)
    known = repo_names(old_doc)
    canary_list = _validate_rollout_inputs(name, patch, canary_repos, known)
    candidate = copy.deepcopy(old_doc)
    for repo in canary_list:
        candidate = _apply_repo_patch(candidate, repo, patch)
    validator = config_validation.validate if validate_fn is None else validate_fn
    errors = validator(candidate, old_doc, con=con)
    diff = changes(old_doc, candidate)
    remaining = [r for r in known if r not in set(canary_list)]
    return {
        "name": name,
        "dry_run": True,
        "valid": not errors,
        "errors": errors,
        "canary_repos": canary_list,
        "remaining_repos": remaining,
        "changes": diff,
        "affected_active_runs": _active_runs_counts(con, canary_list),
    }


def start_canary_rollout(
    con,
    name: str,
    *,
    patch: dict,
    canary_repos,
    actor: str = "cli",
    dry_run: bool = False,
    validate_fn=None,
    save_fn=None,
) -> dict:
    """Apply a validated config patch ONLY to `canary_repos` and record rollback state."""
    plan = plan_canary_rollout(con, name, patch=patch, canary_repos=canary_repos, validate_fn=validate_fn)
    rollouts = dict(meta_get(con, CANARY_META_KEY) or {})
    existing = rollouts.get(name)
    if existing and existing.get("status") == "canary":
        raise ConfigError([f"카나리 롤아웃 '{name}'이 이미 진행 중이에요"])
    if dry_run:
        return plan
    if not plan["valid"]:
        raise ConfigError(plan["errors"])

    old_doc = current(con)
    canary_list = plan["canary_repos"]
    previous_by_repo = {repo: repo_view(old_doc, repo) for repo in canary_list}
    candidate = copy.deepcopy(old_doc)
    for repo in canary_list:
        candidate = _apply_repo_patch(candidate, repo, patch)
    saver = config_store.save if save_fn is None else save_fn
    applied_changes = saver(con, candidate, actor, note=f"canary start:{name}", old=old_doc)

    record = {
        "name": name,
        "status": "canary",
        "actor": actor,
        "started_at": now(),
        "updated_at": now(),
        "patch": copy.deepcopy(patch),
        "canary_repos": canary_list,
        "promoted_repos": [],
        "previous_by_repo": previous_by_repo,
    }
    rollouts[name] = record
    meta_set(con, CANARY_META_KEY, rollouts)
    event(
        con,
        "config_canary",
        f"canary '{name}' started on {', '.join(canary_list)}",
        data={"action": "start", "rollout": name, "canary_repos": canary_list},
    )
    con.commit()
    return {
        "name": name,
        "dry_run": False,
        "status": "canary",
        "canary_repos": canary_list,
        "remaining_repos": plan["remaining_repos"],
        "changes": applied_changes,
    }


def _rollout_health(con, record: dict) -> dict:
    canary_repos = list(record.get("canary_repos") or [])
    started_at = str(record.get("started_at") or "")
    runs = check_runs(con)
    repo_checks: dict[str, str | None] = {}
    gate_reasons: list[str] = []
    for repo in canary_repos:
        r = runs.get(repo)
        if r and (not started_at or str(r.get("started_at") or "") >= started_at):
            status = str(r.get("status") or "")
            repo_checks[repo] = status
            if status in ("fail", "error"):
                gate_reasons.append(f"{repo}: check trial status={status}")
        else:
            repo_checks[repo] = None
    doc_report = doctor.check_all(con, check_worktrees=False)
    if not doc_report.ok:
        gate_reasons.append(f"doctor errors={doc_report.summary['errors']}")
    return {
        "canary_checks": repo_checks,
        "doctor_ok": doc_report.ok,
        "doctor_errors": doc_report.summary["errors"],
        "ready_to_promote": len(gate_reasons) == 0,
        "gate_reasons": gate_reasons,
    }


def canary_status(con, name: str | None = None) -> dict:
    """Return status and promotion gate health for one or all canary rollouts."""
    rollouts = dict(meta_get(con, CANARY_META_KEY) or {})
    known = set(repo_names(current(con)))
    if name is not None:
        rec = rollouts.get(name)
        if not rec:
            raise ConfigError([f"카나리 롤아웃 '{name}'을 찾을 수 없어요"])
        covered = set(rec.get("canary_repos") or []) | set(rec.get("promoted_repos") or [])
        return {
            **{k: v for k, v in rec.items() if k != "previous_by_repo"},
            "remaining_repos": sorted(known - covered),
            "health": _rollout_health(con, rec),
        }
    items = []
    for rname, rec in sorted(rollouts.items()):
        covered = set(rec.get("canary_repos") or []) | set(rec.get("promoted_repos") or [])
        items.append({
            **{k: v for k, v in rec.items() if k != "previous_by_repo"},
            "name": rname,
            "remaining_repos": sorted(known - covered),
            "health": _rollout_health(con, rec),
        })
    return {"rollouts": items}


def promote_canary_rollout(
    con,
    name: str,
    *,
    target_repos=None,
    actor: str = "cli",
    dry_run: bool = False,
    require_checks_pass: bool = True,
    validate_fn=None,
    save_fn=None,
) -> dict:
    """Promote a canary patch to remaining (or specified) repos after verifying canary health."""
    rollouts = dict(meta_get(con, CANARY_META_KEY) or {})
    rec = copy.deepcopy(rollouts.get(name))
    if not rec or rec.get("status") != "canary":
        raise ConfigError([f"승격할 수 있는 진행 중 카나리 롤아웃 '{name}'이 없어요"])

    health = _rollout_health(con, rec)
    if require_checks_pass and not health["ready_to_promote"]:
        raise ConfigError([f"카나리 건강 게이트를 통과하지 못했어요: {'; '.join(health['gate_reasons'])}"])

    old_doc = current(con)
    known = repo_names(old_doc)
    covered = set(rec.get("canary_repos") or []) | set(rec.get("promoted_repos") or [])
    if target_repos is None:
        targets = [r for r in known if r not in covered]
    else:
        targets = _dedupe_repos(target_repos)
        missing = [r for r in targets if r not in known]
        if missing:
            raise ConfigError([f"레포 목록에 없는 레포예요: {', '.join(missing)}"])
        targets = [r for r in targets if r not in covered]

    candidate = copy.deepcopy(old_doc)
    patch = rec["patch"]
    for repo in targets:
        candidate = _apply_repo_patch(candidate, repo, patch)
    validator = config_validation.validate if validate_fn is None else validate_fn
    errors = validator(candidate, old_doc, con=con)
    diff = changes(old_doc, candidate)
    remaining_after = [r for r in known if r not in (covered | set(targets))]
    if dry_run:
        return {
            "name": name,
            "dry_run": True,
            "valid": not errors,
            "errors": errors,
            "target_repos": targets,
            "remaining_repos": remaining_after,
            "changes": diff,
            "health": health,
        }
    if errors:
        raise ConfigError(errors)

    prev = dict(rec.get("previous_by_repo") or {})
    for repo in targets:
        prev.setdefault(repo, repo_view(old_doc, repo))
    saver = config_store.save if save_fn is None else save_fn
    applied_changes = saver(con, candidate, actor, note=f"canary promote:{name}", old=old_doc) if targets else []

    promoted = list(rec.get("promoted_repos") or []) + targets
    new_status = "promoted" if not remaining_after else "canary"
    rec.update(
        status=new_status,
        promoted_repos=promoted,
        previous_by_repo=prev,
        updated_at=now(),
        promoted_at=now() if new_status == "promoted" else None,
    )
    rollouts[name] = rec
    meta_set(con, CANARY_META_KEY, rollouts)
    event(
        con,
        "config_canary",
        f"canary '{name}' promoted to {', '.join(targets) or '(none)'} (status={new_status})",
        data={"action": "promote", "rollout": name, "target_repos": targets, "status": new_status},
    )
    con.commit()
    return {
        "name": name,
        "dry_run": False,
        "status": new_status,
        "target_repos": targets,
        "remaining_repos": remaining_after,
        "changes": applied_changes,
    }


def rollback_canary_rollout(
    con,
    name: str,
    *,
    actor: str = "cli",
    dry_run: bool = False,
    validate_fn=None,
    save_fn=None,
) -> dict:
    """Restore previous repo settings for all repos touched by a canary rollout."""
    rollouts = dict(meta_get(con, CANARY_META_KEY) or {})
    rec = copy.deepcopy(rollouts.get(name))
    if not rec or rec.get("status") not in ("canary", "promoted"):
        raise ConfigError([f"롤백할 수 있는 카나리 롤아웃 '{name}'이 없어요"])

    old_doc = current(con)
    known = set(repo_names(old_doc))
    previous_by_repo: dict[str, dict] = dict(rec.get("previous_by_repo") or {})
    restored_repos: list[str] = []
    candidate = copy.deepcopy(old_doc)
    for repo, snap in previous_by_repo.items():
        if repo in known:
            candidate = apply(candidate, f"repo.{repo}", snap)
            restored_repos.append(repo)

    validator = config_validation.validate if validate_fn is None else validate_fn
    errors = validator(candidate, old_doc, con=con)
    diff = changes(old_doc, candidate)
    if dry_run:
        return {
            "name": name,
            "dry_run": True,
            "valid": not errors,
            "errors": errors,
            "restored_repos": restored_repos,
            "changes": diff,
        }
    if errors:
        raise ConfigError(errors)

    saver = config_store.save if save_fn is None else save_fn
    applied_changes = saver(con, candidate, actor, note=f"canary rollback:{name}", old=old_doc) if diff else []
    rec.update(status="rolled_back", updated_at=now(), rolled_back_at=now())
    rollouts[name] = rec
    meta_set(con, CANARY_META_KEY, rollouts)
    event(
        con,
        "config_canary",
        f"canary '{name}' rolled back ({', '.join(restored_repos)})",
        data={"action": "rollback", "rollout": name, "restored_repos": restored_repos},
    )
    con.commit()
    return {
        "name": name,
        "dry_run": False,
        "status": "rolled_back",
        "restored_repos": restored_repos,
        "changes": applied_changes,
    }


def is_canary_repo(con, name: str, repo: str) -> bool:
    """Return True if `repo` is currently in the active canary cohort of `name`."""
    rollouts = meta_get(con, CANARY_META_KEY) or {}
    rec = rollouts.get(name) if isinstance(rollouts, dict) else None
    if not isinstance(rec, dict) or rec.get("status") != "canary":
        return False
    return repo in (rec.get("canary_repos") or ())
