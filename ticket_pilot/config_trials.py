"""Base-branch check trial runs and dashboard config state payloads."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

from . import config_runtime
from .integrations import github
from .storage import db as storage_db
from .storage import records
from .config_schema import AGENTS, AGENT_EFFORTS, MERGES, MODES, NOTIFICATION_PRIORITIES, READ_ONLY, VERSIONS, ConfigError
from .config_store import _db, backup_dir, current, view
from .runtime import ROOT
from .storage.records import event, now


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
    from . import checks as K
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
    from . import checks as K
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
    from . import checks as K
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
    base = None
    try:
        base = (base_ref if base_ref_fn is None else base_ref_fn)(repo) if r.get("checks") else None
    except Exception:  # noqa: BLE001
        pass
    return {"repo": repo, "path_ok": bool(p and p.is_dir()),
            "review_md": bool(p and (p / "REVIEW.md").is_file()), "base_ref": base}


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
            "notification_priorities": list(NOTIFICATION_PRIORITIES),
            "agent_efforts": {k: list(v) for k, v in AGENT_EFFORTS.items()},
            "check_runs": check_runs(con), "projects": known,
            "imported_at": records.meta_get(con, "config_imported"),
            "backups": {"dir": str(bdir), "count": len(list(bdir.glob("config-*.json"))) if bdir.is_dir() else 0}}
