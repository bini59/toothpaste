"""Pure milestone state queries, branch naming, and GitHub milestone branch helpers."""
from __future__ import annotations

import os
import re
import sqlite3
import subprocess
from collections.abc import Mapping, Sequence
from typing import Any, cast

from .config_runtime import default_repo, feature_base, project_map, repo_rules, settings
from .domain import (
    TicketSource,
    in_milestone as _domain_in_milestone,
    is_milestone_gid,
    notion_ticket_key,
    parse_milestone_gid,
    ticket_source,
)
from .notion_membership import MILESTONE_KIND_FIELDS, milestone_property  # pyright: ignore[reportUnknownVariableType]
from .proc import run
from .storage.records import event, now  # pyright: ignore[reportUnknownVariableType]

PREFIX = "milestone/"
# subtask stages that no longer hold the milestone back
FINISHED = {"milestone", "done", "closed", "skipped", "staged", "merged", "deploying"}
# A merged PR travels with its actual branch even if its source relation changes later.
_MERGED_SUBTASKS = """ FROM prs p JOIN tickets s ON s.gid=p.ticket_gid
    WHERE p.repo=:repo AND p.base=:base AND p.state='MERGED'
      AND (s.parent_gid=:parent OR (:parent LIKE 'notion:%' AND s.gid LIKE 'notion:%')
                               OR (:parent LIKE 'gh:%' AND s.gid LIKE 'gh:%')
                               OR (:parent NOT LIKE 'notion:%' AND :parent NOT LIKE 'gh:%'
                                   AND s.gid NOT LIKE 'ms:%' AND s.gid NOT LIKE 'notion:%' AND s.gid NOT LIKE 'gh:%')) """
# The current run's landed PR fixes its release destination even if the editable relation moves.
LANDED_PRS = """SELECT p.ticket_gid, p.repo, p.base FROM prs p
    JOIN runs r ON r.id=p.run_id
    WHERE (p.ticket_gid LIKE 'notion:%' OR p.ticket_gid LIKE 'gh:%') AND p.state='MERGED' AND p.base LIKE 'milestone/%'
      AND r.state!='abandoned' AND r.id=(SELECT max(id) FROM runs WHERE ticket_gid=p.ticket_gid)
      AND p.number=(SELECT max(number) FROM prs WHERE run_id=r.id)"""


def tag() -> str:
    return str(settings().get("milestone_tag") or "tp-milestone").lower()


def has_tag(tags: Sequence[str] | None) -> bool:
    return tag() in [x.lower() for x in tags or ()]


def is_ms(gid: str | None) -> bool:
    return is_milestone_gid(gid)


def ms_gid(parent_gid: str, repo: str) -> str:
    return f"ms:{parent_gid}:{repo}"


def parse(gid: str) -> tuple[str, str]:
    return parse_milestone_gid(gid)


def branch(parent_gid: str) -> str:
    if parent_gid.startswith("gh:"):
        # '+' cannot occur in GitHub repository names. Consecutive dots are illegal in a git ref.
        return PREFIX + re.sub(r"[:/#]", "-", parent_gid).replace("..", "+")
    return PREFIX + parent_gid.removeprefix("notion:")


def short(repo: str) -> str:
    """30_Shop_Api -> Api"""
    return repo.rsplit("_", 1)[-1]


def refresh_parent(con: sqlite3.Connection, parent: str, name: str, url: str) -> None:
    for gid, repo in con.execute(
        """SELECT gid, repo_override FROM tickets WHERE parent_gid=? AND gid LIKE 'ms:%'
           AND (parent_name IS NOT ? OR url IS NOT ?)""",
        (parent, name, url),
    ).fetchall():
        con.execute(
            "UPDATE tickets SET parent_name=?,name=?,url=? WHERE gid=?",
            (name, f"{name} · {short(str(repo))} 마일스톤", url, gid),
        )


def in_milestone(t: Mapping[str, Any] | sqlite3.Row) -> bool:
    return _domain_in_milestone(t)


def staging_of(
    repo: str | None,
    *,
    notion: bool = False,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> str | None:
    """Notion milestones need an approvable staging branch before production. Asana also uses the feature base."""
    rr: Mapping[str, Any] | None
    if repo:
        rr = repo_rules(repo) if rules is None else rules.get(repo)
    else:
        rr = None
    if rr and rr["staging"] and "staging" in rr["modes"]:
        stg = str(rr["staging"]["branch"])
        feature = not notion and (rr["train"] or rr.get("pr_into_staging"))
        if stg != rr["prod"]["branch"] and (feature or stg != rr["target"]):
            return stg
    return None


def supported(project: Mapping[str, Any], *, for_subtasks: bool = False) -> tuple[bool, str]:
    """Check the source binding, eligible work repos and settings needed for requested subtasks."""
    source = project["source"]
    repos: list[str | None] = [str(r["repo"]) for r in project.get("repos") or () if r.get("repo")]
    if source == "github":
        repos = [default_repo(dict(project))]
        if tag() == "tp":
            return False, "GitHub 마일스톤 라벨을 작업 라벨 tp와 다르게 설정하세요"
    elif source == "notion":
        cfg = cast(Mapping[str, Any], project.get("notion") or {})
        if not (
            cfg.get("connection_id")
            and cfg.get("data_source_id")
            and cfg.get("milestone_data_source_id")
            and milestone_property(dict(cfg))
        ):
            return False, "프로젝트에 Notion 마일스톤 DB와 관계 열을 설정하세요"
        if for_subtasks and not cfg.get("tag_property"):
            return False, "Notion 하위 티켓에 작업 태그를 넣을 태그 열을 설정하세요"
        if cfg["milestone_data_source_id"] == cfg["data_source_id"] and not all(
            cfg.get(k) for k in MILESTONE_KIND_FIELDS
        ):
            return False, "같은 Notion DB에서 사용할 마일스톤 판별 열과 태그를 설정하세요"
    elif source == "asana":
        st = settings()
        if not (project.get("asana_gid") and st.get("asana_enabled", True) and st.get("asana_workspace_gid")):
            return False, "Asana 프로젝트와 워크스페이스를 연결하세요"
    else:
        return False, "이 프로젝트의 티켓 출처는 마일스톤을 지원하지 않아요"
    mapped = cast(Mapping[str, Mapping[str, Any]], project_map()["repos"])
    if not any(r and mapped.get(r, {}).get("github") and staging_of(r, notion=source == "notion") for r in repos):
        return False, "프로젝트에 staging 머지가 설정된 GitHub 레포가 필요해요"
    return True, ""


def notion_milestone(t: Mapping[str, Any] | sqlite3.Row) -> bool:
    gid = str(t["gid"])
    return ticket_source(gid, unwrap_milestone=True) == TicketSource.NOTION and (is_ms(gid) or in_milestone(t))


def github_milestone(t: Mapping[str, Any] | sqlite3.Row) -> bool:
    gid = str(t["gid"])
    return ticket_source(gid, unwrap_milestone=True) == TicketSource.GITHUB and (is_ms(gid) or in_milestone(t))


def on_milestone_branch(t: Mapping[str, Any] | sqlite3.Row, base: str | None) -> bool:
    # An open subtask PR can still point here after sync clears its relation.
    return ticket_source(str(t["gid"])) in (TicketSource.NOTION, TicketSource.GITHUB) and (base or "").startswith(PREFIX)


def staging_config_error(
    t: Mapping[str, Any] | sqlite3.Row,
    repo: str,
    *,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> str | None:
    if github_milestone(t) and not staging_of(repo, rules=rules):
        return f"GitHub 마일스톤을 진행하려면 {repo}의 배포 설정에서 staging 머지를 설정하세요."
    if notion_milestone(t) and not staging_of(repo, notion=True, rules=rules):
        return (
            f"Notion 마일스톤에는 staging 머지가 필요해요. 프로젝트 → 설정 → 레포별 설정 → {repo} → 배포에서 "
            "‘staging 브랜치 사용’을 켜고 중간·prod 브랜치와 다른 staging 브랜치를 지정한 뒤, ‘배포 방식’에서 staging을 선택하세요."
        )
    if (in_milestone(t) or is_ms(str(t["gid"]))) and feature_base(repo, rules=cast(dict[str, Any] | None, rules)) and not staging_of(repo, rules=rules):
        return f"마일스톤 브랜치의 작업을 계속하려면 {repo}의 배포 설정에서 staging 머지를 설정하세요."
    return None


def base_for(t: Mapping[str, Any] | sqlite3.Row | None, repo: str | None) -> str | None:
    """Branch t's PR targets (and its worktree starts from): its milestone branch, else the repo's feature base."""
    # Keep an existing milestone's base even if staging merges are disabled before the next dispatch.
    if (
        t is not None
        and in_milestone(t)
        and (str(t["parent_gid"]).startswith(("notion:", "gh:")) or feature_base(repo) or staging_of(repo))
    ):
        return branch(str(t["parent_gid"]))
    return feature_base(repo)


def _gh(args: Sequence[str], check: bool = True, timeout: int = 120) -> subprocess.CompletedProcess[str]:
    return run(["gh", *args], timeout=timeout, check=check)


def _ahead(gh: str, base: str, head: str) -> int:
    """Commits head has that base lacks."""
    return int(_gh(["api", f"repos/{gh}/compare/{base}...{head}", "--jq", ".ahead_by"]).stdout.strip() or 0)


def check_retarget(gh: str, old_base: str, new_base: str, head: str) -> None:
    """Changing milestones must not take the old milestone's other work along on the feature PR."""
    fork = _gh(["api", f"repos/{gh}/compare/{old_base}...{head}", "--jq", ".merge_base_commit.sha"]).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{40}", fork) or _ahead(gh, new_base, fork):
        raise RuntimeError(f"{old_base}에서 가져온 커밋이 있어요. 이 작업의 커밋만 {new_base} 위로 옮겨 주세요")


def _github(con: sqlite3.Connection, repo: str) -> str | None:
    r = con.execute("SELECT github FROM repos WHERE name=?", (repo,)).fetchone()
    return str(r["github"]) if r and r["github"] else None


def ensure(con: sqlite3.Connection, t: Mapping[str, Any] | sqlite3.Row, repo: str) -> str:
    """Create the milestone branch of t's parent in repo (from the feature base) and its milestone ticket if missing.
    Returns the branch."""
    parent = str(t["parent_gid"])
    b, fb, gh = branch(parent), staging_of(repo, notion=parent.startswith("notion:")), _github(con, repo)
    if not (fb and gh):
        raise RuntimeError(f"{repo}: a milestone needs a staging branch and a GitHub repo")
    gid = ms_gid(parent, repo)
    if existing := con.execute("SELECT assigned FROM tickets WHERE gid=?", (gid,)).fetchone():
        if not existing["assigned"]:
            con.execute("UPDATE tickets SET assigned=1 WHERE gid=?", (gid,))
        return b
    if _gh(["api", f"repos/{gh}/git/ref/heads/{b}"], check=False).returncode:
        sha = _gh(["api", f"repos/{gh}/commits/{fb}", "--jq", ".sha"]).stdout.strip()
        _gh(["api", "-X", "POST", f"repos/{gh}/git/refs", "-f", f"ref=refs/heads/{b}", "-f", f"sha={sha}"])
        event(con, "milestone", f"{t['parent_name'] or t['parent_gid']}: {repo} {b} created from {fb} ({sha[:7]})", gid)
    p = con.execute("SELECT * FROM tickets WHERE gid=?", (parent,)).fetchone()
    if p and p["key"]:
        pkey = str(p["key"])
    elif parent.startswith("notion:"):
        mapped = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (parent,)).fetchone()
        pkey = str(mapped["key"]) if mapped and mapped["key"] else notion_ticket_key(parent.removeprefix("notion:"))
    else:
        pkey = parent if parent.startswith("gh:") else f"AS-{parent}"
    # A GitHub parent can live outside the synced projects. The canonical key names both repos.
    key = gid if parent.startswith("gh:") else f"{pkey}-{repo if parent.startswith('notion:') else short(repo)}"
    ts = now()
    con.execute(
        """INSERT INTO tickets(gid,key,name,url,project_gid,project_name,parent_gid,parent_name,notes,tags,
           has_tag,deps_json,open_deps,completed,assigned,first_seen,last_seen,repo_override)
           VALUES(?,?,?,?,?,?,?,?,?,'[]',1,'[]',0,0,1,?,?,?)""",
        (
            gid,
            key,
            f"{t['parent_name'] or pkey} · {short(repo)} 마일스톤",
            p["url"] if p else t["parent_url"],
            t["project_gid"],
            t["project_name"],
            parent,
            t["parent_name"],
            f"{repo}의 {b} 브랜치를 {fb}로 보내는 마일스톤 PR",
            ts,
            ts,
            repo,
        ),
    )
    return b


def landed_parents(con: sqlite3.Connection) -> dict[str, sqlite3.Row]:
    """Dashboard grouping follows the PR's actual destination across edits to the source ticket."""
    parents: dict[tuple[str, str], sqlite3.Row] = {
        (str(t["repo_override"]), branch(str(t["parent_gid"]))): t
        for t in con.execute(
            "SELECT parent_gid,parent_name,url,repo_override FROM tickets WHERE gid LIKE 'ms:notion:%' OR gid LIKE 'ms:gh:%'"
        )
    }
    out: dict[str, sqlite3.Row] = {}
    for p in con.execute(LANDED_PRS):
        t = parents.get((str(p["repo"]), str(p["base"])))
        if t is not None:
            out[str(p["ticket_gid"])] = t
    return out


def subtasks(con: sqlite3.Connection, parent_gid: str | None) -> list[sqlite3.Row]:
    """The parent's subtasks ticket-pilot works on (tagged), milestone tickets excluded."""
    if not parent_gid:
        return []
    if parent_gid.startswith(("notion:", "gh:")):
        # Keep active runs when their source filter or dispatch label changes.
        return cast(
            list[sqlite3.Row],
            con.execute(
                f"""SELECT t.* FROM tickets t LEFT JOIN ({LANDED_PRS}) landed ON landed.ticket_gid=t.gid
                    WHERE t.gid LIKE :source AND (
                        (landed.base IS NULL AND t.parent_gid=:parent AND t.in_milestone=1) OR
                        (landed.base=:base AND EXISTS (SELECT 1 FROM tickets ms WHERE ms.gid LIKE 'ms:%'
                           AND ms.parent_gid=:parent AND ms.repo_override=landed.repo)))
                      AND ((has_tag=1 AND assigned=1) OR
                           (SELECT state FROM runs WHERE ticket_gid=t.gid ORDER BY id DESC LIMIT 1) != 'abandoned')""",
                {"source": parent_gid.partition(":")[0] + ":%", "parent": parent_gid, "base": branch(parent_gid)},
            ).fetchall(),
        )
    return cast(
        list[sqlite3.Row],
        con.execute(
            "SELECT * FROM tickets WHERE parent_gid=? AND has_tag=1 AND assigned=1 AND gid NOT LIKE 'ms:%'",
            (parent_gid,),
        ).fetchall(),
    )


def ready(con: sqlite3.Connection, parent_gid: str) -> bool:
    if parent_gid.startswith(("notion:", "gh:")):
        # Relations remain editable after a PR lands. Its actual branch determines what still needs shipping.
        return unshipped(con, parent_gid) and not unfinished(con, parent_gid)
    subs = subtasks(con, parent_gid)
    return bool(subs) and all(s["stage"] in FINISHED for s in subs) and any(s["stage"] == "milestone" for s in subs)


def unfinished(con: sqlite3.Connection, parent_gid: str) -> list[sqlite3.Row]:
    """Tagged subtasks still being worked on (not yet in the milestone branch, done, closed or skipped)."""
    return [s for s in subtasks(con, parent_gid) if s["stage"] not in FINISHED and not s["completed"]]


def ticket_detail(con: sqlite3.Connection, t: Mapping[str, Any] | sqlite3.Row) -> dict[str, Any]:
    """Return a single ticket row along with its runs, PRs, and reviews."""
    runs = [dict(r) | {"raw_json": None} for r in con.execute("SELECT * FROM runs WHERE ticket_gid=?", (t["gid"],))]
    prs = [dict(r) for r in con.execute("SELECT * FROM prs WHERE ticket_gid=?", (t["gid"],))]
    revs = [dict(r) for r in con.execute("SELECT * FROM reviews WHERE ticket_gid=?", (t["gid"],))]
    return {"ticket": dict(t), "runs": runs, "prs": prs, "reviews": revs}


def detail(con: sqlite3.Connection, parent_gid: str) -> dict[str, Any] | None:
    """Return milestone metadata, subtasks, and per-repo milestone tickets/runs for a parent gid."""
    if not parent_gid:
        return None
    ms_rows = cast(
        list[sqlite3.Row],
        con.execute(
            "SELECT * FROM tickets WHERE gid LIKE 'ms:%' AND parent_gid=? ORDER BY repo_override, gid",
            (parent_gid,),
        ).fetchall(),
    )
    if parent_gid.startswith(("notion:", "gh:")):
        subtask_rows = cast(
            list[sqlite3.Row],
            con.execute(
                f"""SELECT t.* FROM tickets t LEFT JOIN ({LANDED_PRS}) landed ON landed.ticket_gid=t.gid
                    WHERE t.gid LIKE :source AND (
                        (landed.base IS NULL AND t.parent_gid=:parent AND t.in_milestone=1) OR
                        (landed.base=:base AND EXISTS (SELECT 1 FROM tickets ms WHERE ms.gid LIKE 'ms:%'
                           AND ms.parent_gid=:parent AND ms.repo_override=landed.repo)))
                      AND (t.assigned=1 OR t.completed=1 OR EXISTS (
                           SELECT 1 FROM runs r WHERE r.ticket_gid=t.gid AND r.state!='abandoned'))
                    ORDER BY t.first_seen, t.gid""",
                {"source": parent_gid.partition(":")[0] + ":%", "parent": parent_gid, "base": branch(parent_gid)},
            ).fetchall(),
        )
    else:
        subtask_rows = cast(
            list[sqlite3.Row],
            con.execute(
                """SELECT * FROM tickets WHERE parent_gid=? AND in_milestone=1 AND gid NOT LIKE 'ms:%'
                   AND (assigned=1 OR completed=1 OR EXISTS (
                        SELECT 1 FROM runs r WHERE r.ticket_gid=tickets.gid AND r.state!='abandoned'))
                   ORDER BY first_seen, gid""",
                (parent_gid,),
            ).fetchall(),
        )
    if not ms_rows and not subtask_rows:
        return None
    if parent_gid.startswith("notion:"):
        p_row = con.execute("SELECT key FROM tickets WHERE gid=?", (parent_gid,)).fetchone()
        if p_row and p_row["key"]:
            key = str(p_row["key"])
        else:
            m_row = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (parent_gid,)).fetchone()
            key = str(m_row["key"]) if m_row and m_row["key"] else notion_ticket_key(parent_gid.removeprefix("notion:"))
    elif parent_gid.startswith("gh:"):
        key = parent_gid
    else:
        key = f"AS-{parent_gid}"
    name = (
        next((r["parent_name"] for r in (*subtask_rows, *ms_rows) if r["parent_gid"] == parent_gid and r["parent_name"]), None)
        or key
    )
    url = next(
        (r["parent_url"] for r in subtask_rows if r["parent_gid"] == parent_gid and r["parent_url"]),
        None,
    ) or next((r["url"] for r in ms_rows if r["url"]), None)
    project_gid = next((r["project_gid"] for r in (*ms_rows, *subtask_rows) if r["project_gid"]), None)
    project_name = next((r["project_name"] for r in (*ms_rows, *subtask_rows) if r["project_name"]), None)
    ms_done_at = next((r["ms_done_at"] for r in ms_rows if not r["completed"] and r["ms_done_at"]), None)
    subtask_items: list[dict[str, Any]] = []
    for s in subtask_rows:
        run_row = con.execute(
            "SELECT repo FROM runs WHERE ticket_gid=? AND state!='abandoned' ORDER BY id DESC LIMIT 1",
            (s["gid"],),
        ).fetchone()
        repo = (run_row["repo"] if run_row else None) or s["repo_override"]
        subtask_items.append(
            {
                "gid": s["gid"],
                "key": s["key"],
                "name": s["name"],
                "url": s["url"],
                "stage": s["stage"],
                "repo": repo,
                "completed": s["completed"],
                "assigned": s["assigned"],
                "skip": s["skip"],
                "has_tag": s["has_tag"],
                "open_deps": s["open_deps"],
                "due_on": s["due_on"],
                "milestone_error": s["milestone_error"],
            }
        )
    repos = [
        {"repo": m["repo_override"] or parse(str(m["gid"]))[1], **ticket_detail(con, m)}
        for m in ms_rows
    ]
    return {
        "milestone": {
            "gid": parent_gid,
            "key": key,
            "name": name,
            "url": url,
            "project_gid": project_gid,
            "project_name": project_name,
            "branch": branch(parent_gid),
            "ready": ready(con, parent_gid),
            "ms_done_at": ms_done_at,
        },
        "subtasks": subtask_items,
        "repos": repos,
    }


def last_pr(con: sqlite3.Connection, gid: str) -> sqlite3.Row | None:
    return cast(
        sqlite3.Row | None,
        con.execute("SELECT * FROM prs WHERE ticket_gid=? ORDER BY number DESC LIMIT 1", (gid,)).fetchone(),
    )


def unshipped(con: sqlite3.Connection, parent_gid: str) -> bool:
    return bool(
        con.execute(
            """SELECT 1 FROM prs p JOIN tickets ms ON p.repo=ms.repo_override
               WHERE ms.gid LIKE 'ms:%' AND ms.parent_gid=? AND ms.assigned=1 AND p.base=? AND p.ticket_gid NOT LIKE 'ms:%'
                 AND p.state='MERGED' AND p.prod_at IS NULL LIMIT 1""",
            (parent_gid, branch(parent_gid)),
        ).fetchone()
    )


def merged_since(con: sqlite3.Connection, gid: str, since: str | None) -> list[sqlite3.Row]:
    """Subtask PRs merged into this milestone ticket's branch after `since` (the merge of its last milestone PR)."""
    parent, repo = parse(gid)
    return cast(
        list[sqlite3.Row],
        con.execute(
            "SELECT p.*" + _MERGED_SUBTASKS + "AND p.merged_at > :since",
            {"parent": parent, "repo": repo, "base": branch(parent), "since": since or ""},
        ).fetchall(),
    )


def carrying_pr(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    pr: Mapping[str, Any] | sqlite3.Row,
) -> sqlite3.Row | None:
    """Earliest merged milestone PR that shipped subtask `t`'s merged milestone-branch PR `pr`, or None."""
    base = pr["base"] or ""
    repo = pr["repo"]
    if not (repo and str(base).startswith(PREFIX)):
        return None
    gid = str(t["gid"])
    ms: str | None
    if gid.startswith("notion:"):
        ms = ms_gid("notion:" + str(base).removeprefix(PREFIX), str(repo))
    elif gid.startswith("gh:"):
        ms = next(
            (
                str(r["gid"])
                for r in con.execute(
                    "SELECT gid, parent_gid FROM tickets WHERE gid LIKE 'ms:gh:%' AND repo_override=?",
                    (repo,),
                )
                if branch(str(r["parent_gid"])) == base
            ),
            None,
        )
    else:
        ms = ms_gid(str(base).removeprefix(PREFIX), str(repo))
    if not ms:
        return None
    # Match complete()'s cutoff: a subtask merged at or before a milestone PR's merged_at rides with that round.
    return cast(
        sqlite3.Row | None,
        con.execute(
            """SELECT * FROM prs
               WHERE ticket_gid=? AND repo=? AND state='MERGED'
                 AND (? IS NULL OR merged_at IS NULL OR ? <= merged_at)
               ORDER BY COALESCE(merged_at, '9999'), number LIMIT 1""",
            (ms, repo, pr["merged_at"], pr["merged_at"]),
        ).fetchone(),
    )


def stage(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    pr: Mapping[str, Any] | sqlite3.Row | None,
) -> str | None:
    """A milestone ticket's own stage, or None for the ordinary PR flow (staging.compute_stage).
    collecting (하위작업 진행 중): a subtask is still being worked on (also while the milestone PR is open: it goes back
      to 작업 중, 2026-10-30), or the owner pressed 마일스톤 작업 완료 and tick is about to open the PR
    ms_hold (작업 완료 대기, 대기 column): every subtask is in, but the owner has not pressed 마일스톤 작업 완료. Nothing
      moves on mechanically: no milestone PR, no AI review, no staging approval (2026-10-30)
    New subtasks after a merged milestone PR start the next round the same way: on staging right away, after it went
    live once tick reopens the ticket."""
    raw_assigned: Any = (
        t.get("assigned", 1)
        if isinstance(t, Mapping)
        else (t["assigned"] if "assigned" in t.keys() else 1)
    )
    if raw_assigned is not None and not raw_assigned:
        if pr is not None:
            pr_state: Any = pr.get("state") if isinstance(pr, Mapping) else pr["state"]
            pr_prod: Any = (
                pr.get("prod_at")
                if isinstance(pr, Mapping)
                else (pr["prod_at"] if "prod_at" in pr.keys() else None)
            )
            pr_rel: Any = (
                pr.get("release_id")
                if isinstance(pr, Mapping)
                else (pr["release_id"] if "release_id" in pr.keys() else None)
            )
            if pr_state == "OPEN" or (pr_state == "MERGED" and not pr_prod and not pr_rel):
                return None
        return "closed"
    busy = unfinished(con, str(t["parent_gid"]))
    done: Any = t.get("ms_done_at") if isinstance(t, Mapping) else (t["ms_done_at"] if "ms_done_at" in t.keys() else None)
    if not pr:
        if t["skip"]:
            return "skipped"
        return "collecting" if busy or done else "ms_hold"
    if pr["state"] == "OPEN":
        return "collecting" if busy else None if done else "ms_hold"
    # a subtask merged after the milestone PR (live or only on staging) starts the next round (2026-11-10).
    if pr["state"] == "MERGED" and (busy or merged_since(con, str(t["gid"]), pr["merged_at"])):
        return "collecting" if busy or done else "ms_hold"
    return None


def awaiting_next_round(con: sqlite3.Connection, gid: str | None) -> bool:
    """The train waits for a milestone's next round to merge before shipping its staging commits."""
    if not is_ms(gid) or gid is None:
        return False
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
    if not t or not t["assigned"]:
        return False
    pr = last_pr(con, gid)
    return bool(pr and (pr["state"] != "MERGED" or stage(con, t, pr)))


def all_repos_live(con: sqlite3.Connection, parent: str) -> bool:
    return (
        not con.execute(
            "SELECT 1 FROM tickets WHERE gid LIKE 'ms:%' AND parent_gid=? AND completed=0 AND assigned=1",
            (parent,),
        ).fetchone()
        and not unfinished(con, parent)
        and not (parent.startswith(("notion:", "gh:")) and unshipped(con, parent))
    )


def commits(con: sqlite3.Connection, repo: str, prod: str, sha: str) -> set[str]:
    """Commits the milestone merge commit sha brought into staging that prod lacks (GitHub's PR commit list stops at
    250). ^sha^1 (staging before the merge) keeps out what the branch only got from syncing staging, so unapproved
    staging commits still stop the train."""
    rp = con.execute("SELECT path FROM repos WHERE name=?", (repo,)).fetchone()
    if not (rp and rp["path"] and os.path.isdir(str(rp["path"]))):
        return set()
    run(
        ["git", "-C", str(rp["path"]), "fetch", "-q", "--no-tags", "origin", f"+refs/heads/{prod}:refs/remotes/origin/{prod}", sha],
        timeout=180,
    )
    out = run(["git", "-C", str(rp["path"]), "rev-list", sha, f"^{sha}^1", f"^refs/remotes/origin/{prod}"], timeout=60).stdout
    return {ln.strip() for ln in out.splitlines() if re.fullmatch(r"[0-9a-f]{40}", ln.strip())}
