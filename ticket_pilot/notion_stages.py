"""Queue stage changes with the host transition and deliver them from a separate tick worker."""
import fcntl
import os
import subprocess
import sys
from contextlib import contextmanager
from time import time

from . import milestone_state as milestone, notifications as N, notion, notion_tickets, notion_write
from . import runtime
from .effects import active_effects
from .storage import db as storage_db
from .storage import records


def _now_time() -> float:
    eff = active_effects()
    return eff.clock.time() if eff is not None else time()

BATCH_SIZE = 8
RETRY_SECONDS = 300
MILESTONE_DONE = "milestone_done"


def mapping_errors(configs, previous, *, con):
    """Check both sides of a shared DB binding against the proposed settings, in either save order."""
    for pid, cfg in configs.items():
        if not cfg.get("stage_statuses"):
            continue
        source = cfg["data_source_id"]
        try:
            notion_tickets.validate_stage_statuses(cfg, notion_tickets.milestone_kinds(configs.values(), source))
            # A separate milestone DB may itself be a peer's task DB. Its status column and option
            # are resolved by name. Only fetch those schemas when this binding or its markers change.
            parent = cfg.get("milestone_data_source_id")
            done = cfg["stage_statuses"].get("done")
            if con is None or not done or not parent or parent == source:
                continue
            kinds = notion_tickets.milestone_kinds(configs.values(), parent)
            old = previous.get(pid, {})
            binding = ("connection_id", "data_source_id", "status_property", "milestone_data_source_id")
            if not kinds or (all(old.get(k) == cfg.get(k) for k in binding)
                             and old.get("stage_statuses", {}).get("done") == done
                             and notion_tickets.milestone_kinds(previous.values(), parent) == kinds):
                continue
            pages = notion_write.ProjectPages(con, cfg, source=parent)
            col, choice = pages.status_target(done, by_id=True)
            notion_tickets.validate_stage_target(kinds, col["id"], choice["id"], milestone=True)
        except notion.NotionError as e:
            yield f"project.{pid}.notion.stage_statuses: {e}"


def enqueue(con, ticket, stage):
    """In restage's transaction. Keep the latest mapped transition until its page write succeeds."""
    parent = stage == MILESTONE_DONE
    gid = ticket["parent_gid"] if parent else ticket["gid"]
    if (not parent and stage not in notion_tickets.WRITE_STAGES) or (stage == "closed" and not con.execute(
            "SELECT 1 FROM runs WHERE id=(SELECT max(id) FROM runs WHERE ticket_gid=?) AND state!='abandoned'",
            (gid,)).fetchone()):
        con.execute("DELETE FROM notion_status_queue WHERE ticket_gid=?", (gid,))
        return
    pid = ticket["project_gid"].removeprefix("notion:")
    cfg = notion_tickets.project_config(con, pid)
    source = (cfg or {}).get("milestone_data_source_id" if parent else "data_source_id")
    if source and cfg.get("stage_statuses", {}).get("done" if parent else stage):
        # A former task can also have a pending write. Keep the milestone ticket's retry under its own GID.
        if parent and source == cfg["data_source_id"]:
            gid = ticket["gid"]
        con.execute("""INSERT OR REPLACE INTO notion_status_queue(ticket_gid,project_id,data_source_id,stage,next_attempt_at)
                       VALUES(?,?,?,?,?)""", (gid, pid, source, stage, _now_time()))


@contextmanager
def _worker_lock(mode):
    with runtime.DB_PATH.with_suffix(".notion-status.lock").open(mode) as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield None
        else:
            yield lock


def worker_running():
    """Mode switches and migrations check for detached writers before moving the database."""
    try:
        with _worker_lock("r") as lock:
            return lock is None
    except FileNotFoundError:
        return False


def start_worker(con):
    if not con.execute("SELECT 1 FROM notion_status_queue WHERE next_attempt_at<=? LIMIT 1", (_now_time(),)).fetchone():
        return
    with _worker_lock("a") as lock:
        if lock is None:
            return
        # The child inherits the held lock until exit, including if the tick exits first.
        # Give it its own output so a caller capturing the tick's pipes can return immediately.
        with runtime.DB_PATH.with_suffix(".notion-status.log").open("a") as log:
            return subprocess.Popen([sys.executable, "-m", "ticket_pilot.notion_stages"], cwd=runtime.ROOT,
                                    env={**os.environ, "TP_DB": str(runtime.DB_PATH.resolve())}, pass_fds=(lock.fileno(),),
                                    start_new_session=True, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)


def flush(con):
    """Process a batch of due pages, oldest due first. Keep network I/O outside SQLite transactions."""
    now_ts = _now_time()
    pending = con.execute("""SELECT id, ticket_gid FROM notion_status_queue WHERE next_attempt_at<=?
                             ORDER BY next_attempt_at, id LIMIT ?""", (now_ts, BATCH_SIZE)).fetchall()
    for job in pending:
        gid = job["ticket_gid"]
        if milestone.is_ms(gid):
            gid, _ = milestone.parse(gid)
        page_id = gid.removeprefix("notion:")
        with notion_write.page_lock(page_id):
            row = con.execute("SELECT * FROM notion_status_queue WHERE id=? AND next_attempt_at<=?",
                              (job["id"], _now_time())).fetchone()
            if not row:
                continue
            try:
                cfg = notion_tickets.project_config(con, row["project_id"])
                parent = row["stage"] == MILESTONE_DONE
                option = (cfg or {}).get("stage_statuses", {}).get("done" if parent else row["stage"])
                source = (cfg or {}).get("milestone_data_source_id" if parent else "data_source_id")
                if option and source == row["data_source_id"]:
                    kinds = notion_tickets.saved_milestone_kinds(con, source)
                    pages = notion_write.ProjectPages(con, cfg, source=source)
                    page = pages.client.page(page_id, pages.source)
                    role_kinds = notion_tickets.milestone_kinds([cfg]) if parent else kinds
                    tags = notion_tickets.milestone_tag_filters(pages.schema, role_kinds)
                    same_role = not tags or any(tagged(page) for tagged in tags.values()) == parent
                    props = (pages.status_change(page, option, by_id=True, milestone_kinds=kinds, milestone=parent)
                             if same_role else {})
                    other_unfinished = (
                        notion_tickets.external_unfinished_milestone_subtasks(
                            con, gid, project_id=row["project_id"], cfg=cfg, client=pages.client
                        )
                        if parent and same_role and milestone.all_repos_live(con, gid)
                        else None
                    )
                    # A host transition or settings save may have finished during the page/schema reads.
                    if (not con.execute("SELECT 1 FROM notion_status_queue WHERE id=?", (row["id"],)).fetchone()
                            or notion_tickets.project_config(con, row["project_id"]) != cfg
                            or notion_tickets.saved_milestone_kinds(con, source) != kinds):
                        continue
                    if same_role and (not parent or milestone.all_repos_live(con, gid)):
                        if other_unfinished and other_unfinished["count"] > 0:
                            ms_name = notion.page_title(page) or notion_tickets.lookup_ticket_key(con, gid, fallback_page_id=page_id)
                            n_other = other_unfinished["count"]
                            records.event(
                                con,
                                "milestone",
                                f"{ms_name}: 다른 담당자 작업 {n_other}개 진행 중이라 Notion 마일스톤 상태(운영 배포 확인) 반영을 건너뛰었어요 ({other_unfinished['summary']})",
                                gid,
                                data={
                                    "reason": "other_subtasks_in_progress",
                                    "count": n_other,
                                    "other_subtasks": other_unfinished["items"],
                                },
                            )
                            N.add(
                                con,
                                "ms_status_skipped",
                                f"{ms_name}: Notion 마일스톤 상태 반영 건너뜀 (다른 담당자 작업 {n_other}개 진행 중)",
                                f"내 레포는 모두 운영 반영됐지만 다른 담당자(또는 tp 미추적) 하위 작업 {n_other}개가 완료되지 않아 Notion 마일스톤 상태를 운영 배포 확인으로 바꾸지 않았어요.\n{other_unfinished['detail']}",
                                N.milestone_href(gid),
                                gid,
                                priority="info",
                            )
                        else:
                            pages.apply_properties(page, props)
                            records.event(con, "notion_write", f"Notion 상태 반영 · {row['stage']} · {notion_tickets.lookup_ticket_key(con, gid, fallback_page_id=page_id)}", gid)
                con.execute("DELETE FROM notion_status_queue WHERE id=?", (row["id"],))
            except (notion.NotionError, KeyError, TypeError, ValueError) as e:
                updated = con.execute("UPDATE notion_status_queue SET last_error=?, next_attempt_at=? WHERE id=?",
                                      (str(e), _now_time() + RETRY_SECONDS, row["id"]))
                if updated.rowcount and str(e) != row["last_error"]:
                    records.event(con, "error", f"Notion 상태 반영 대기 · {row['stage']} · {e}", gid)
            con.commit()


if __name__ == "__main__":
    flush(storage_db.db())
