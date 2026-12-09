"""Shared project layout, ticket-to-project matching, and staged PR queries."""
from __future__ import annotations

import os
import sqlite3
from collections.abc import Callable, Mapping, Sequence
from typing import Any, cast

from .agent_env import describe
from .config_runtime import project_map, repo_rules, train_repos
from .domain import is_milestone_gid, parse_milestone_gid
from .storage.migrations import UNSORTED


def staged_by_repo(con: sqlite3.Connection, repos: list[str] | None = None) -> dict[str, list[sqlite3.Row]]:
    """PRs merged into each repo's staging branch and still awaiting production."""
    rules = repo_rules()
    selected = train_repos() if repos is None else repos
    out: dict[str, list[sqlite3.Row]] = {}
    for name in selected:
        rule = rules.get(name)
        if not rule or not rule["staging"]:
            continue
        rows = cast(
            list[sqlite3.Row],
            con.execute(
                """SELECT p.*, t.key, t.name tname, t.gid tgid FROM prs p
                   JOIN tickets t ON t.gid=p.ticket_gid
                   WHERE p.repo=? AND p.base=? AND p.state='MERGED'
                     AND p.release_id IS NULL AND p.prod_at IS NULL
                   ORDER BY p.merged_at""",
                (name, rule["staging"]["branch"]),
            ).fetchall(),
        )
        if rows:
            out[name] = rows
    return out


def staged_pr_urls(con: sqlite3.Connection, repos: list[str] | None = None) -> dict[str, list[str]]:
    return {name: [str(pr["url"]) for pr in prs] for name, prs in staged_by_repo(con, repos).items()}


def project_layout(
    *,
    pm: Mapping[str, Any] | None = None,
    describe_fn: Callable[[dict[str, Any] | None], str] | None = None,
) -> list[dict[str, Any]]:
    """Projects in settings order with their repos (default repo first), then 미분류 (UNSORTED) with the repos no
    project links. A repo in two projects is in both. repo/path/agent = the default repo the chat runs in."""
    pm_map = project_map() if pm is None else pm
    desc = describe if describe_fn is None else describe_fn
    repos_cfg = cast(Mapping[str, Any], pm_map.get("repos") or {})
    out: list[dict[str, Any]] = []
    linked: set[str] = set()

    def repo_entry(name: str, rr: Mapping[str, Any]) -> dict[str, Any]:
        e = cast(Mapping[str, Any], repos_cfg.get(name) or {})
        path = os.path.expanduser(str(e.get("path") or ""))
        return {
            "name": name,
            "role": rr.get("role"),
            "default": bool(rr.get("default")),
            "description": e.get("description") or "",
            "github": e.get("github") or "",
            "path": path,
            "path_ok": bool(path) and os.path.isdir(path),
            "agent_conf": e.get("agent"),
        }

    def project_entry(
        pid: str,
        name: str,
        source: Any,
        gid: Any,
        repos: list[dict[str, Any]],
        description: str = "",
    ) -> dict[str, Any]:
        repos.sort(key=lambda r: not r["default"])  # stable: settings order after the default repo
        d = repos[0] if repos else {}
        agent_conf = cast(dict[str, Any] | None, d.get("agent_conf"))
        return {
            "id": pid,
            "name": name,
            "source": source,
            "asana_gid": gid,
            "unsorted": pid == UNSORTED,
            "repos": repos,
            "repo": d.get("name"),
            "description": description or d.get("description") or "",
            "github": d.get("github") or "",
            "path": d.get("path") or "",
            "path_ok": bool(d.get("path_ok")),
            "agent": desc(agent_conf),
        }

    for p in cast(Sequence[Mapping[str, Any]], pm_map.get("projects") or ()):
        repos = [
            repo_entry(str(rr["repo"]), rr)
            for rr in cast(Sequence[Mapping[str, Any]], p.get("repos") or ())
            if rr.get("repo") in repos_cfg
        ]
        linked |= {str(r["name"]) for r in repos}
        out.append(project_entry(str(p["id"]), str(p["name"]), p.get("source"), p.get("asana_gid"), repos))
    rest = [repo_entry(str(n), {}) for n in repos_cfg if n not in linked]
    out.append(project_entry(UNSORTED, "미분류", "none", None, rest, "어느 프로젝트에도 속하지 않은 레포"))
    return out


def _repo_names(con: sqlite3.Connection, project: str) -> set[str]:
    if project == UNSORTED:
        return {
            str(r[0])
            for r in con.execute(
                "SELECT name FROM repos WHERE name NOT IN "
                "(SELECT repo FROM project_map WHERE repo IS NOT NULL)"
            )
        }
    return {
        str(r[0])
        for r in con.execute(
            "SELECT m.repo FROM project_map m JOIN repos r ON r.name=m.repo WHERE m.project_id=?",
            (project,),
        )
    }


def _in_project(
    con: sqlite3.Connection,
    project: str,
    ticket: Mapping[str, Any] | sqlite3.Row,
    runs: Sequence[Mapping[str, Any] | sqlite3.Row],
    prs: Sequence[Mapping[str, Any] | sqlite3.Row],
) -> bool:
    # Match web/src/lib.ts inProject() and ticketRepos(), including source ownership ahead of repo overlap.
    links = con.execute("SELECT project_id,repo FROM project_map WHERE project_gid=?", (ticket["project_gid"],)).fetchall()
    if links:
        return any(row["project_id"] == project for row in links)
    repos: set[str] = (
        {str(ticket["repo_override"])}
        if ticket["repo_override"]
        else {str(r["repo"]) for r in (*runs, *prs) if r["repo"]}
    )
    gid = str(ticket["gid"])
    if not repos and is_milestone_gid(gid):
        repos = {parse_milestone_gid(gid)[1]}
    return bool(repos & _repo_names(con, project))


def _visible_ticket(
    con: sqlite3.Connection,
    ticket: Mapping[str, Any] | sqlite3.Row,
    runs: Sequence[Mapping[str, Any] | sqlite3.Row],
    prs: Sequence[Mapping[str, Any] | sqlite3.Row],
) -> bool:
    if (not ticket["completed"] and ticket["assigned"]) or runs:
        return True
    staged = staged_pr_urls(con, sorted({str(p["repo"]) for p in prs if p["repo"]})) if prs else {}
    return any(p["url"] in staged.get(str(p["repo"]), ()) for p in prs)


def project_for_ticket(
    con: sqlite3.Connection,
    ticket: Mapping[str, Any] | sqlite3.Row,
    layout: Sequence[Mapping[str, Any]],
) -> str | None:
    """First project whose history page can show this ticket, in dashboard order."""
    gid = str(ticket["gid"])
    runs = cast(list[sqlite3.Row], con.execute("SELECT repo FROM runs WHERE ticket_gid=?", (gid,)).fetchall())
    prs = cast(list[sqlite3.Row], con.execute("SELECT repo,url FROM prs WHERE ticket_gid=?", (gid,)).fetchall())
    project = next(
        (
            str(p["id"])
            for p in layout
            if (p["id"] != UNSORTED or p["repos"]) and _in_project(con, str(p["id"]), ticket, runs, prs)
        ),
        None,
    )
    return project if project and _visible_ticket(con, ticket, runs, prs) else None
