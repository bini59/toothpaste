"""Import tickets from Asana, GitHub Issues and Notion into SQLite."""
from __future__ import annotations

import contextvars
import json
import re
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPException

from . import milestone_state as M
from . import notion_tickets
from .config_runtime import project_map, settings
from .domain import issue_ref  # noqa: F401
from .effects import active_effects
from .integrations.asana import AsanaError, TASK_FIELDS, asana, asana_all, asana_workspace
from .proc import run
from .staging import record_configuration_errors, restage
from .storage.db import db, load_map
from .storage.records import event, meta_set, now

SYNC_MAX_WORKERS = 6


def field(task: dict, name: str):
    for c in task.get("custom_fields") or []:
        if c.get("name") == name and c.get("display_value"):
            return c["display_value"]
    return None


ISSUE_LABEL = "tp"


def _open_issues(gh: str) -> list:
    # Fetch the immediate parent and blockers in the same listing, including issues in another repository.
    # Finish every page before marking missing issues closed.
    owner, name = gh.split("/")
    query = """query($owner:String!, $name:String!, $endCursor:String) {
      repository(owner:$owner, name:$name) { issues(states:OPEN, first:100, after:$endCursor,
                                                    orderBy:{field:CREATED_AT, direction:DESC}) {
        pageInfo { hasNextPage endCursor }
        nodes { number title body url updatedAt labels(first:100) { nodes { name } }
                parent { number title url repository { nameWithOwner } labels(first:100) { nodes { name } } }
                blockedBy(first:20) { nodes { number title state repository { nameWithOwner } } } }
      } }
    }"""
    data = run(["gh", "api", "graphql", "--paginate", "-f", f"owner={owner}", "-f", f"name={name}", "-f", f"query={query}",
                "--jq", ".data.repository.issues.nodes[] | @json"], timeout=120)
    issues = [json.loads(line) for line in data.stdout.splitlines()]
    for issue in issues:
        issue["labels"] = issue["labels"]["nodes"]
        if parent := issue.get("parent"):
            parent["labels"] = parent["labels"]["nodes"]
        if blocked_by := issue.get("blockedBy"):
            issue["blockedBy"] = blocked_by["nodes"]
    return issues


def issue_repos() -> dict:
    """{repo: (key prefix, label or None)} of the repos whose GitHub issues are tickets.
    settings.github_issues (legacy): every open issue. Repos of a `source: github` project (TP-92): open issues labeled
    `tp` only; the key prefix still comes from github_issues when the repo is listed there, else from the repo name
    (32_Ticket_pilot -> TICKETPILO) so two repos do not both make GH-<n>."""
    gi = settings().get("github_issues") or {}
    out = {repo: (prefix, None) for repo, prefix in gi.items()}
    for p in project_map().get("projects") or []:
        if p.get("source") == "github":
            for r in p.get("repos") or []:
                name = re.sub(r"[^A-Z0-9]", "", r["repo"].upper()).lstrip("0123456789")[:10]
                out[r["repo"]] = (gi.get(r["repo"]) or name or "GH", ISSUE_LABEL)
    return out


def _fetch_github_issues(gh_slugs: list[str]) -> dict[str, object]:
    unique = list(dict.fromkeys(gh_slugs))
    if not unique:
        return {}
    eff = active_effects()
    if len(unique) == 1 or (eff is not None and eff.deterministic):
        out: dict[str, object] = {}
        for gh in unique:
            try:
                out[gh] = _open_issues(gh)
            except Exception as exc:  # noqa: BLE001
                out[gh] = exc
        return out

    parent_ctx = contextvars.copy_context()

    def fetch_one(gh: str):
        try:
            return gh, parent_ctx.copy().run(_open_issues, gh)
        except Exception as exc:  # noqa: BLE001
            return gh, exc

    with ThreadPoolExecutor(max_workers=min(SYNC_MAX_WORKERS, len(unique))) as pool:
        return dict(pool.map(fetch_one, unique))


def sync_issues(con, ts: str, new_tagged: list, *, prefetched: dict[str, object] | None = None) -> None:
    """Open issues of issue_repos() are tagged tickets for their repo. A closed (or deleted) issue completes the
    ticket; ticket-pilot closes it itself once the change is live. An open issue whose `tp` label was removed drops
    out like an Asana task assigned to someone else (assigned=0; re-labeling brings it back)."""
    sources = issue_repos()
    repo_names = {r[0].lower(): r[0] for r in con.execute("SELECT github FROM repos WHERE github IS NOT NULL")}
    # a repo that is no longer an issue source (project switched to asana/none, repo unlinked): its tickets drop out
    con.executemany("UPDATE tickets SET assigned=0 WHERE completed=0 AND assigned=1 AND gid LIKE 'gh:%' AND repo_override=?",
                    [(r[0],) for r in con.execute("SELECT DISTINCT repo_override FROM tickets WHERE gid LIKE 'gh:%'")
                     if r[0] not in sources])
    targets = []
    for repo, (prefix, label) in sources.items():
        r = con.execute("SELECT github FROM repos WHERE name=?", (repo,)).fetchone()
        if not r or not r["github"]:
            continue
        targets.append((repo, r["github"], prefix, label))
    if not targets:
        return
    fetched = _fetch_github_issues([gh for _, gh, _, _ in targets]) if prefetched is None else dict(prefetched)
    missing = [gh for _, gh, _, _ in targets if gh not in fetched]
    if missing:
        fetched.update(_fetch_github_issues(missing))
    for repo, gh, prefix, label in targets:
        raw = fetched.get(gh)
        if isinstance(raw, Exception):  # keep the Asana sync going; do not close tickets on a failed read
            event(con, "error", f"github issues {gh}: {str(raw)[:300]}")
            continue
        issues = raw or []
        seen, still_open = set(), set()
        for i in issues:
            gid, key = f"gh:{gh}#{i['number']}", f"{prefix}-{i['number']}"
            still_open.add(gid)
            labels = [lb["name"] for lb in i.get("labels") or []]
            is_parent = M.has_tag(labels)
            if not is_parent and label and label not in [x.lower() for x in labels]:
                continue
            seen.add(gid)
            parent = i.get("parent") or {}
            parent_gid = None
            if parent:
                owner_repo = parent["repository"]["nameWithOwner"]
                parent_gid = f"gh:{repo_names.get(owner_repo.lower(), owner_repo)}#{parent['number']}"
            in_ms = M.has_tag([lb["name"] for lb in parent.get("labels") or []])
            if in_ms:
                M.refresh_parent(con, parent_gid, parent["title"], parent["url"])
            deps = []
            for d in i.get("blockedBy") or []:
                if not d:
                    continue
                owner_repo = d["repository"]["nameWithOwner"]
                dep_gid = f"gh:{repo_names.get(owner_repo.lower(), owner_repo)}#{d['number']}"
                deps.append({"gid": dep_gid, "name": d.get("title"), "completed": d.get("state") == "CLOSED"})
            open_deps = sum(1 for d in deps if not d["completed"])
            if not is_parent and not con.execute(
                    "SELECT 1 FROM tickets WHERE gid=? AND completed=0 AND assigned=1 AND has_tag=1", (gid,)).fetchone():
                new_tagged.append(key)
            con.execute("""
              INSERT INTO tickets(gid,key,name,url,project_name,notes,tags,has_tag,deps_json,open_deps,completed,assigned,
                                  asana_modified_at,first_seen,last_seen,repo_override,parent_gid,parent_name,parent_url,in_milestone)
              VALUES(?,?,?,?,?,?,?,?,?,?,0,1,?,?,?,?,?,?,?,?)
              ON CONFLICT(gid) DO UPDATE SET key=excluded.key,name=excluded.name,notes=excluded.notes,tags=excluded.tags,
                deps_json=excluded.deps_json,open_deps=excluded.open_deps,
                completed=0,assigned=1,has_tag=excluded.has_tag,asana_modified_at=excluded.asana_modified_at,
                last_seen=excluded.last_seen,parent_gid=excluded.parent_gid,parent_name=excluded.parent_name,
                parent_url=excluded.parent_url,in_milestone=excluded.in_milestone
            """, (gid, key, i["title"], i["url"], f"GitHub {gh}", i.get("body") or "",
                  json.dumps(labels), int(not is_parent), json.dumps(deps), open_deps, i.get("updatedAt"), ts, ts, repo, parent_gid,
                  parent.get("title"), parent.get("url"), int(in_ms)))
        for row in con.execute("SELECT gid FROM tickets WHERE completed=0 AND gid GLOB ?", (f"gh:{gh}#*",)).fetchall():
            if row["gid"] not in seen:
                col = "assigned=0" if row["gid"] in still_open else "completed=1"
                con.execute(f"UPDATE tickets SET {col} WHERE gid=?", (row["gid"],))


def _fetch_asana(workspace: str, mapped: set[str], hidden: set[str], existing_gids: list[str]) -> dict:
    tasks = asana_all("/tasks", {
        "assignee": "me", "workspace": workspace, "completed_since": "now", "opt_fields": TASK_FIELDS,
    })
    dep_gids: list[str] = []
    dep_seen: set[str] = set()
    seen: set[str] = set()
    for t in tasks:
        if t.get("completed"):
            continue
        parent = t.get("parent") or {}
        projects = t.get("projects") or parent.get("projects") or []
        proj = next((p for p in projects if p["gid"] in mapped), projects[0] if projects else None)
        if proj and proj["gid"] in hidden:
            continue
        seen.add(t["gid"])
        for d in t.get("dependencies") or []:
            dgid = d["gid"]
            if dgid not in dep_seen:
                dep_seen.add(dgid)
                dep_gids.append(dgid)

    dep_cache: dict[str, dict] = {}
    eff = active_effects()
    if len(dep_gids) == 1 or (len(dep_gids) > 1 and eff is not None and eff.deterministic):
        for dgid in dep_gids:
            dep_cache[dgid] = asana("GET", f"/tasks/{dgid}", {"opt_fields": "name,completed"})["data"]
    elif len(dep_gids) > 1:
        parent_ctx = contextvars.copy_context()

        def fetch_dep(dgid: str):
            return dgid, parent_ctx.copy().run(asana, "GET", f"/tasks/{dgid}", {"opt_fields": "name,completed"})["data"]

        with ThreadPoolExecutor(max_workers=min(SYNC_MAX_WORKERS, len(dep_gids))) as pool:
            dep_cache = dict(pool.map(fetch_dep, dep_gids))

    gone = [gid for gid in existing_gids if gid not in seen]
    me = asana("GET", "/users/me", {"opt_fields": "gid"})["data"]["gid"] if gone else None
    gone_results: dict[str, dict | None] = {}
    if gone:
        def fetch_gone(gid: str):
            try:
                return gid, asana("GET", f"/tasks/{gid}", {"opt_fields": "completed,assignee"})["data"]
            except AsanaError as e:
                if e.status not in (403, 404):
                    raise  # A failed lookup cannot tell us whether the ticket is still assigned.
                return gid, None

        if len(gone) == 1 or (eff is not None and eff.deterministic):
            for gid in gone:
                _, val = fetch_gone(gid)
                gone_results[gid] = val
        else:
            parent_ctx = contextvars.copy_context()

            def fetch_gone_ctx(gid: str):
                return parent_ctx.copy().run(fetch_gone, gid)

            with ThreadPoolExecutor(max_workers=min(SYNC_MAX_WORKERS, len(gone))) as pool:
                gone_results = dict(pool.map(fetch_gone_ctx, gone))
    return {"tasks": tasks, "dep_cache": dep_cache, "me": me, "gone": gone_results}


def _sync_asana(con, st, mapped, names, hidden, ts, new_tagged, *, prefetched=None):
    if prefetched is None:
        existing_gids = [
            r["gid"] for r in con.execute(
                "SELECT gid FROM tickets WHERE completed=0 AND assigned=1 "
                "AND gid NOT LIKE 'gh:%' AND gid NOT LIKE 'ms:%' AND gid NOT LIKE 'notion:%'"
            ).fetchall()
        ]
        prefetched = _fetch_asana(asana_workspace(), mapped, set(hidden), existing_gids)
    elif isinstance(prefetched, Exception):
        raise prefetched
    tasks = prefetched["tasks"]
    dep_cache = prefetched["dep_cache"]
    seen = set()
    for t in tasks:
        if t.get("completed"):
            continue
        parent = t.get("parent") or {}
        projects = t.get("projects") or parent.get("projects") or []
        proj = next((p for p in projects if p["gid"] in mapped), projects[0] if projects else None)
        if proj and proj["gid"] in hidden:
            continue
        section = next((m.get("section", {}).get("name") for m in t.get("memberships") or []
                        if proj and (m.get("project") or {}).get("gid") == proj["gid"]), None)
        key = field(t, "ID") or f"AS-{t['gid']}"
        tags = [g["name"] for g in t.get("tags") or []]
        deps = []
        for d in t.get("dependencies") or []:
            dd = dep_cache[d["gid"]]
            deps.append({"gid": d["gid"], "name": dd.get("name"), "completed": dd.get("completed")})
        has_tag = 1 if st["asana_tag"] in [x.lower() for x in tags] else 0
        in_ms = 1 if parent.get("gid") and M.has_tag([g.get("name") or "" for g in parent.get("tags") or []]) else 0
        old = con.execute("SELECT has_tag FROM tickets WHERE gid=?", (t["gid"],)).fetchone()
        if has_tag and (not old or not old["has_tag"]):
            new_tagged.append(key)
        con.execute("""
          INSERT INTO tickets(gid,key,name,url,project_gid,project_name,section,parent_gid,parent_name,due_on,notes,tags,
                              has_tag,deps_json,open_deps,completed,assigned,asana_modified_at,first_seen,last_seen,
                              in_milestone)
          VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,0,1,?,?,?,?)
          ON CONFLICT(gid) DO UPDATE SET key=excluded.key,name=excluded.name,url=excluded.url,
            project_gid=excluded.project_gid,project_name=excluded.project_name,section=excluded.section,
            parent_gid=excluded.parent_gid,parent_name=excluded.parent_name,due_on=excluded.due_on,notes=excluded.notes,
            tags=excluded.tags,has_tag=excluded.has_tag,deps_json=excluded.deps_json,open_deps=excluded.open_deps,
            completed=0,assigned=1,asana_modified_at=excluded.asana_modified_at,last_seen=excluded.last_seen,
            in_milestone=excluded.in_milestone
        """, (t["gid"], key, t.get("name"), t.get("permalink_url"), proj and proj["gid"],
              proj and (names.get(proj["gid"]) or proj["name"].strip()),  # The owner's map names win over Asana's
              section, parent.get("gid"), parent.get("name"), t.get("due_on"), t.get("notes"), json.dumps(tags),
              has_tag, json.dumps(deps), sum(1 for d in deps if not d["completed"]), t.get("modified_at"), ts, ts, in_ms))
        seen.add(t["gid"])
    me = prefetched["me"]
    gone_results = prefetched["gone"]
    for gid, d in gone_results.items():
        if d is None:
            con.execute("UPDATE tickets SET assigned=0 WHERE gid=?", (gid,))
        elif d.get("completed"):
            con.execute("UPDATE tickets SET completed=1 WHERE gid=?", (gid,))
        elif (d.get("assignee") or {}).get("gid") != me:
            con.execute("UPDATE tickets SET assigned=0 WHERE gid=?", (gid,))
    return len(seen), len(gone_results)


_DEFAULT_SYNC_ASANA = _sync_asana
_DEFAULT_SYNC_ISSUES = sync_issues
_DEFAULT_NOTION_FETCH = notion_tickets.fetch


def sync(log=print) -> dict:
    st = settings()
    con = db()
    mapping = project_map()
    load_map(con, mapping)
    sources = [p for p in mapping["projects"] if p["source"] == "notion"]
    notion_generation = notion_tickets.begin_sync(con, sources)
    con.commit()

    mapped = {r["project_gid"] for r in con.execute("SELECT project_gid FROM project_map WHERE repo IS NOT NULL")}
    names = {r["project_gid"]: r["project_name"] for r in con.execute("SELECT project_gid, project_name FROM project_map")}
    hidden = list(mapping.get("hidden_projects") or {})
    asana_on = bool(st.get("asana_enabled", True))
    use_asana_prefetch = asana_on and (_sync_asana is _DEFAULT_SYNC_ASANA)
    use_issues_prefetch = (sync_issues is _DEFAULT_SYNC_ISSUES)
    use_notion_prefetch = bool(sources) and (notion_tickets.fetch is _DEFAULT_NOTION_FETCH)

    # Pre-read all lookup inputs on the main thread before concurrent network reads.
    existing_asana_gids = [
        r["gid"] for r in con.execute(
            "SELECT gid FROM tickets WHERE completed=0 AND assigned=1 "
            "AND gid NOT LIKE 'gh:%' AND gid NOT LIKE 'ms:%' AND gid NOT LIKE 'notion:%'"
        ).fetchall()
    ] if use_asana_prefetch else []
    gh_slugs = []
    if use_issues_prefetch:
        for repo in issue_repos():
            r = con.execute("SELECT github FROM repos WHERE name=?", (repo,)).fetchone()
            if r and r["github"]:
                gh_slugs.append(r["github"])
        gh_slugs = list(dict.fromkeys(gh_slugs))
    notion_accounts, notion_running = (
        notion_tickets.prepare_fetch(con, sources, track_runs=True) if use_notion_prefetch else ({}, {})
    )

    asana_prefetched = None
    work = []
    if use_asana_prefetch:
        try:
            ws = asana_workspace()
        except (AsanaError, OSError, HTTPException, ValueError) as exc:
            asana_prefetched = exc
        else:
            def fetch_asana_task(workspace=ws):
                try:
                    return ("asana", None, _fetch_asana(workspace, mapped, set(hidden), existing_asana_gids))
                except (AsanaError, OSError, HTTPException, ValueError) as exc:
                    return ("asana", None, exc)

            work.append(fetch_asana_task)
    for slug in gh_slugs:
        def fetch_gh_task(gh=slug):
            try:
                return ("gh", gh, _open_issues(gh))
            except Exception as exc:  # noqa: BLE001
                return ("gh", gh, exc)

        work.append(fetch_gh_task)
    if use_notion_prefetch:
        for p in sources:
            def fetch_notion_task(proj=p):
                key, listing = notion_tickets.fetch_project(
                    proj, sources, st["asana_tag"], notion_accounts, notion_running, track_runs=True,
                )
                return ("notion", key, listing)

            work.append(fetch_notion_task)

    gh_prefetched: dict[str, object] = {}
    notion_listings = {} if not sources else (
        notion_tickets.fetch(con, sources, st["asana_tag"]) if not use_notion_prefetch else {}
    )
    eff = active_effects()
    if len(work) == 1 or (len(work) > 1 and eff is not None and eff.deterministic):
        results = [fn() for fn in work]
    elif len(work) > 1:
        parent_ctx = contextvars.copy_context()
        with ThreadPoolExecutor(max_workers=min(SYNC_MAX_WORKERS, len(work))) as pool:
            results = list(pool.map(lambda fn: parent_ctx.copy().run(fn), work))
    else:
        results = []
    for kind, key, val in results:
        if kind == "asana":
            asana_prefetched = val
        elif kind == "gh":
            gh_prefetched[key] = val
        elif kind == "notion":
            notion_listings[key] = val

    # Single-thread, single-transaction SQLite apply phase.
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    con.executemany("UPDATE tickets SET assigned=0 WHERE completed=0 AND project_gid=?", [(g,) for g in hidden])
    record_configuration_errors(con)
    ts, new_tagged = now(), []
    incomplete, dropped, asana_error = 0, 0, None
    if asana_on:
        con.execute("SAVEPOINT asana_sync")
        try:
            if use_asana_prefetch:
                incomplete, dropped = _sync_asana(
                    con, st, mapped, names, hidden, ts, new_tagged, prefetched=asana_prefetched,
                )
            else:
                incomplete, dropped = _sync_asana(con, st, mapped, names, hidden, ts, new_tagged)
            con.execute("RELEASE asana_sync")
        except (AsanaError, OSError, HTTPException, ValueError) as e:
            con.execute("ROLLBACK TO asana_sync")
            con.execute("RELEASE asana_sync")
            new_tagged.clear()
            asana_error = str(e)
            event(con, "error", f"Asana 동기화: {asana_error}")
    if use_issues_prefetch:
        sync_issues(con, ts, new_tagged, prefetched=gh_prefetched)
    else:
        sync_issues(con, ts, new_tagged)
    notion_errors = notion_tickets.sync(con, notion_generation, notion_listings, ts, new_tagged)
    for k in new_tagged:
        event(con, "tagged", f"{k} tagged")
    restage(con)
    meta_set(con, "last_sync", ts)
    con.commit()
    res = {"incomplete": incomplete, "dropped": dropped, "new_tagged": new_tagged}
    if asana_error:
        res["asana_error"] = asana_error
    if notion_errors:
        res["notion_errors"] = notion_errors
    log(f"sync: {res}")
    return res
