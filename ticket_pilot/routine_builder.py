"""Conversational routine (automation) builder: LLM chat sessions, draft extraction, and routine apply."""
from __future__ import annotations

import json
import re
import uuid
from collections.abc import Callable
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path

from . import routines, runner
from . import config_runtime
from . import runtime
from .routines import RoutineConflict, RoutineError, RoutineNotFound

DATA = runtime.DATA
ROOT = runtime.ROOT

MAX_TEXT = 32000
REPLY_LIMIT = 200_000
DEFAULT_TITLE = "새 자동화 만들기"

_DRAFT_FENCE_RE = re.compile(
    r"(?m)^[ \t]*(`{3,}|~{3,})[ \t]*routine-draft[ \t]*\r?\n(.*?)^[ \t]*\1[ \t]*$",
    re.DOTALL | re.IGNORECASE,
)
_DRAFT_ALLOWED_KEYS = frozenset(routines._UPDATABLE_FIELDS - {"builder_chat_id"})
_PROMPT_PLACEHOLDERS_RE = re.compile(r"\{\{(OWNER|MODE_SECTION|PROJECTS_CONTEXT|MESSAGE)\}\}")


def _now_dt(clock: datetime | Callable[[], datetime] | None = None) -> datetime:
    dt = clock() if callable(clock) else (clock if clock is not None else datetime.now(timezone.utc))
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def _iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).isoformat(timespec="seconds")


def _now_iso(clock: datetime | Callable[[], datetime] | None = None) -> str:
    return _iso(_now_dt(clock))


def _finished_at(end: float | None, clock: datetime | Callable[[], datetime] | None = None) -> str:
    if isinstance(end, (int, float)):
        return datetime.fromtimestamp(end, timezone.utc).isoformat(timespec="seconds")
    return _now_iso(clock)


@contextmanager
def _write(con):
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def _work_dir() -> Path:
    d = DATA / "routine-builder-work"
    d.mkdir(parents=True, exist_ok=True)
    return d


def _tail(handle: str | None, n: int = 4000) -> str:
    _, log = runner._parts(handle)
    if not log:
        return ""
    try:
        err = Path(f"{log}.err")
        if err.is_symlink() or not err.is_file():
            return ""
        size = err.stat().st_size
        with err.open("rb") as f:
            f.seek(max(0, size - n))
            return f.read().decode("utf-8", errors="replace")
    except OSError:
        return ""


def _normalize_optional_str(value, field_name: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise RoutineError(f"{field_name}은 문자열 또는 null이어야 해요")
    stripped = value.strip()
    return stripped or None


def _routine_to_draft(routine: dict) -> dict:
    draft = {
        "name": routine["name"],
        "description": routine.get("description") or "",
        "schedule_kind": routine["schedule_kind"],
        "schedule_spec": routine["schedule_spec"],
        "timezone": routine.get("timezone") or routines.DEFAULT_TIMEZONE,
        "project_id": routine.get("project_id"),
        "repo": routine.get("repo"),
        "notify_mode": routine.get("notify_mode") or "always",
        "timeout_min": routine.get("timeout_min") or routines.DEFAULT_TIMEOUT_MIN,
        "prompt": routine["prompt"],
        "enabled": bool(routine.get("enabled", True)),
    }
    if routine.get("agent") is not None:
        draft["agent"] = routine["agent"]
    return draft


def validate_draft(raw: dict, *, strict: bool = True) -> dict:
    """Validate and normalize a routine-draft JSON object."""
    if not isinstance(raw, dict):
        raise RoutineError("루틴 초안은 JSON 객체여야 해요")
    if strict:
        extra = set(raw) - _DRAFT_ALLOWED_KEYS
        if extra:
            raise RoutineError(f"루틴 초안에 알 수 없는 필드가 있어요: {', '.join(sorted(extra))}")

    has_enabled = "enabled" in raw and raw["enabled"] is not None
    enabled_val = raw["enabled"] if has_enabled else True
    has_agent = "agent" in raw
    agent_val = raw["agent"] if has_agent else None

    clean = routines._validate_fields(
        name=raw.get("name"),
        description="" if raw.get("description") is None else raw.get("description"),
        prompt=raw.get("prompt"),
        schedule_kind=raw.get("schedule_kind"),
        schedule_spec=raw.get("schedule_spec"),
        tz_name=raw.get("timezone"),
        timeout_min=routines.DEFAULT_TIMEOUT_MIN if raw.get("timeout_min") is None else raw.get("timeout_min"),
        notify_mode="always" if raw.get("notify_mode") is None else raw.get("notify_mode"),
        enabled=enabled_val,
        agent=agent_val,
        project_id=_normalize_optional_str(raw.get("project_id"), "project_id"),
        repo=_normalize_optional_str(raw.get("repo"), "repo"),
        builder_chat_id=None,
    )

    out = {
        "name": clean["name"],
        "description": clean["description"],
        "schedule_kind": clean["schedule_kind"],
        "schedule_spec": clean["schedule_spec"],
        "timezone": clean["timezone"],
        "project_id": clean["project_id"],
        "repo": clean["repo"],
        "notify_mode": clean["notify_mode"],
        "timeout_min": clean["timeout_min"],
        "prompt": clean["prompt"],
    }
    if has_enabled:
        out["enabled"] = clean["enabled"]
    if has_agent:
        out["agent"] = clean["agent"]
    return out


def extract_draft(text: str | None) -> dict | None:
    """Extract and validate the last valid ```routine-draft JSON block from assistant text."""
    if not isinstance(text, str) or not text:
        return None
    matches = list(_DRAFT_FENCE_RE.finditer(text))
    for match in reversed(matches):
        body = match.group(2).strip()
        if not body:
            continue
        try:
            parsed = json.loads(body)
        except ValueError:
            continue
        if not isinstance(parsed, dict):
            continue
        try:
            return validate_draft(parsed, strict=False)
        except RoutineError:
            continue
    return None


def _projects_context() -> str:
    pm = config_runtime.project_map()
    repos = pm.get("repos") or {}
    projects = pm.get("projects") or []
    lines: list[str] = []
    linked_repos: set[str] = set()

    for proj in projects:
        pid = proj.get("id") or ""
        pname = proj.get("name") or pid
        source = proj.get("source") or "none"
        lines.append(f"- Project `{pid}` ({pname}, source: {source})")
        proj_repos = proj.get("repos") or []
        if not proj_repos:
            lines.append("  - (연결된 레포 없음)")
            continue
        for rr in proj_repos:
            rname = rr.get("repo") or ""
            if not rname:
                continue
            linked_repos.add(rname)
            meta = repos.get(rname) or {}
            role = rr.get("role") or "-"
            default_mark = ", default" if rr.get("default") else ""
            github = meta.get("github") or "-"
            desc = (meta.get("description") or "").strip()
            desc_part = f" — {desc}" if desc else ""
            lines.append(f"  - repo `{rname}` (role: {role}{default_mark}, GitHub: {github}){desc_part}")

    unlinked = [name for name in repos if name not in linked_repos]
    if unlinked:
        lines.append("- Standalone repositories (no project):")
        for rname in unlinked:
            meta = repos.get(rname) or {}
            github = meta.get("github") or "-"
            desc = (meta.get("description") or "").strip()
            desc_part = f" — {desc}" if desc else ""
            lines.append(f"  - repo `{rname}` (GitHub: {github}){desc_part}")

    return "\n".join(lines) if lines else "(등록된 프로젝트·레포가 없어요 — `project_id: null`, `repo: null`로 중립 작업공간에서 실행할 수 있어요)"


def _mode_section(con, chat_row: dict) -> str:
    routine_id = chat_row.get("routine_id")
    raw_draft = chat_row.get("draft_json")
    current_draft = None
    if raw_draft:
        try:
            current_draft = json.loads(raw_draft)
        except ValueError:
            current_draft = None

    if routine_id:
        row = con.execute("SELECT * FROM routines WHERE id=?", (routine_id,)).fetchone()
        if row:
            routine = routines._row_to_routine(row)
            snapshot = current_draft if current_draft is not None else _routine_to_draft(routine)
            return (
                f"- Mode: **Edit existing routine** (`{routine['id']}` — {routine['name']})\n"
                "- Current routine configuration JSON (modify only what the user asks to change, and output the full updated `routine-draft`):\n"
                f"```json\n{json.dumps(snapshot, ensure_ascii=False, indent=2)}\n```"
            )

    if current_draft is not None:
        return (
            "- Mode: **Create new routine** (continuing from current draft)\n"
            f"```json\n{json.dumps(current_draft, ensure_ascii=False, indent=2)}\n```"
        )

    return "- Mode: **Create new routine** (no draft yet)"


def _prior_history_note(con, chat_id: str, exclude_user_text: str) -> str:
    rows = con.execute(
        """SELECT role, text FROM routine_builder_messages
           WHERE chat_id=? AND text IS NOT NULL ORDER BY id ASC""",
        (chat_id,),
    ).fetchall()
    # Skip the just-inserted current user message at the end.
    history = list(rows)
    if history and history[-1]["role"] == "user" and history[-1]["text"] == exclude_user_text:
        history = history[:-1]
    if not history:
        return ""
    lines = ["# Earlier Conversation History (previous turns before tool change)"]
    for r in history[-12:]:
        label = "User" if r["role"] == "user" else "Assistant"
        snippet = (r["text"] or "").strip()
        if len(snippet) > 1200:
            snippet = snippet[:1200] + "..."
        lines.append(f"- {label}: {snippet}")
    return "\n".join(lines) + "\n\n"


def _render_prompt(con, chat_row: dict, text: str) -> str:
    template = (ROOT / "prompts" / "routine_builder.md").read_text(encoding="utf-8")
    history_note = _prior_history_note(con, chat_row["id"], text)
    replacements = {
        "OWNER": config_runtime.settings().get("owner_name", "the user"),
        "MODE_SECTION": _mode_section(con, chat_row),
        "PROJECTS_CONTEXT": _projects_context(),
        "MESSAGE": history_note + text,
    }
    return _PROMPT_PLACEHOLDERS_RE.sub(lambda m: replacements[m.group(1)], template)


def _row_to_chat(row, *, running: bool = False) -> dict:
    raw_draft = row["draft_json"]
    draft = None
    if raw_draft:
        try:
            draft = json.loads(raw_draft)
        except ValueError:
            draft = None
    return {
        "id": row["id"],
        "routine_id": row["routine_id"],
        "title": row["title"],
        "tool": row["tool"],
        "draft": draft,
        "running": bool(running),
        "created_at": row["created_at"],
        "updated_at": row["updated_at"],
    }


def _require_chat_id(chat_id: str) -> str:
    if not isinstance(chat_id, str) or not chat_id.strip():
        raise RoutineError("빌더 대화 ID를 입력해 주세요")
    return chat_id.strip()


def _load_chat_row(con, chat_id: str) -> dict:
    cid = _require_chat_id(chat_id)
    row = con.execute("SELECT * FROM routine_builder_chats WHERE id=?", (cid,)).fetchone()
    if not row:
        raise RoutineNotFound(f"빌더 대화를 찾을 수 없어요: {cid}")
    return dict(row)


def _finalize_row(con, row, *, clock=None) -> bool:
    handle = row["handle"]
    if not handle:
        return False
    alive, code = runner.agent_state(handle)
    if alive:
        return False

    reply = (runner.last_message(handle, REPLY_LIMIT) or "").strip()
    failed = (code != 0) or (not reply)
    if not reply and failed:
        reply = f"(답을 받지 못했어요: exit {code})"
        err = _tail(handle, 1500).strip()
        if err:
            reply += f"\n\n```\n{err}\n```"

    _, end = runner.window(handle)
    finished_at = _finished_at(end, clock=clock)
    _, sid = runner.session(handle)
    new_draft = extract_draft(reply) if (not failed and reply) else None

    with _write(con):
        cur = con.execute(
            """UPDATE routine_builder_messages
               SET text=?, failed=?, finished_at=?
               WHERE id=? AND text IS NULL""",
            (reply, int(failed), finished_at, row["id"]),
        )
        if cur.rowcount:
            chat_row = con.execute(
                "SELECT updated_at FROM routine_builder_chats WHERE id=?",
                (row["chat_id"],),
            ).fetchone()
            chat_updated_at = finished_at
            if chat_row and chat_row["updated_at"]:
                try:
                    if routines._parse_iso(chat_row["updated_at"]) > routines._parse_iso(finished_at):
                        chat_updated_at = chat_row["updated_at"]
                except ValueError:
                    pass
            updates = ["updated_at=?"]
            params: list = [chat_updated_at]
            if sid and not failed:
                updates.append("session=?")
                params.append(sid)
            if new_draft is not None:
                updates.append("draft_json=?")
                params.append(json.dumps(new_draft, ensure_ascii=False))
            params.append(row["chat_id"])
            con.execute(
                f"UPDATE routine_builder_chats SET {', '.join(updates)} WHERE id=?",
                params,
            )
    return bool(cur.rowcount)


def _finalize_chat(con, chat_id: str, *, clock=None) -> int:
    rows = con.execute(
        """SELECT * FROM routine_builder_messages
           WHERE chat_id=? AND role='assistant' AND text IS NULL
           ORDER BY id ASC""",
        (chat_id,),
    ).fetchall()
    count = 0
    for r in rows:
        if _finalize_row(con, r, clock=clock):
            count += 1
    return count


def finalize_all(con, *, clock=None) -> int:
    """Finalize any finished builder turns across all sessions (safe to call from tick maintenance)."""
    rows = con.execute(
        """SELECT * FROM routine_builder_messages
           WHERE role='assistant' AND text IS NULL
           ORDER BY id ASC"""
    ).fetchall()
    count = 0
    for r in rows:
        if _finalize_row(con, r, clock=clock):
            count += 1
    return count


def create_chat(con, routine_id: str | None = None, *, clock=None) -> dict:
    clean_rid = _normalize_optional_str(routine_id, "routine_id")
    draft_json = None
    title = DEFAULT_TITLE
    if clean_rid is not None:
        routine = routines.get_routine(con, clean_rid)
        draft_json = json.dumps(_routine_to_draft(routine), ensure_ascii=False)
        title = f"{routine['name']} 수정"[:80]

    now_iso = _now_iso(clock)
    chat_id = f"rb_{uuid.uuid4().hex[:12]}"
    with _write(con):
        con.execute(
            """INSERT INTO routine_builder_chats(id, routine_id, title, session, tool, draft_json, created_at, updated_at)
               VALUES(?,?,?,?,?,?,?,?)""",
            (chat_id, clean_rid, title, None, None, draft_json, now_iso, now_iso),
        )
    return get_chat(con, chat_id, finalize=False, clock=clock)


def get_chat(con, chat_id: str, *, finalize: bool = True, clock=None) -> dict:
    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    if finalize:
        _finalize_chat(con, cid, clock=clock)
    row = con.execute(
        """SELECT c.*,
                  EXISTS(SELECT 1 FROM routine_builder_messages m
                         WHERE m.chat_id=c.id AND m.role='assistant' AND m.text IS NULL) AS _running
           FROM routine_builder_chats c WHERE c.id=?""",
        (cid,),
    ).fetchone()
    if not row:
        raise RoutineNotFound(f"빌더 대화를 찾을 수 없어요: {cid}")
    return _row_to_chat(row, running=bool(row["_running"]))


def messages(con, chat_id: str, *, clock=None) -> dict:
    chat = get_chat(con, chat_id, finalize=True, clock=clock)
    rows = [
        dict(r)
        for r in con.execute(
            """SELECT id, chat_id, role, text, ts, handle, failed, finished_at
               FROM routine_builder_messages WHERE chat_id=? ORDER BY id ASC""",
            (chat["id"],),
        )
    ]
    busy = None
    for m in rows:
        handle = m.pop("handle")
        if m["text"] is None:
            busy = {"since": m["ts"], "log": _tail(handle) if handle else ""}
        m["agent"] = runner.settings_of(handle).get("agent") if m["role"] == "assistant" and handle else None
        m["failed"] = bool(m["failed"])
    return {"chat": chat, "messages": rows, "draft": chat["draft"], "busy": busy}


def send(con, chat_id: str, text: str, *, clock=None) -> dict:
    if not isinstance(text, str):
        raise RoutineError(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")
    clean_text = text.strip()
    if not clean_text or len(clean_text) > MAX_TEXT:
        raise RoutineError(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")

    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    _finalize_chat(con, cid, clock=clock)

    tool = runner.resolve(None, role="work")["tool"]
    now_iso = _now_iso(clock)

    with _write(con):
        c = _load_chat_row(con, cid)
        if con.execute(
            "SELECT 1 FROM routine_builder_messages WHERE chat_id=? AND role='assistant' AND text IS NULL LIMIT 1",
            (cid,),
        ).fetchone():
            raise RoutineConflict("이전 답을 기다리는 중이에요")

        resume = c["session"] if c["session"] and c["tool"] == tool else None
        if not con.execute(
            "SELECT 1 FROM routine_builder_messages WHERE chat_id=? AND role='user' LIMIT 1",
            (cid,),
        ).fetchone() and c["title"] == DEFAULT_TITLE:
            new_title = " ".join(clean_text.split())[:60] or DEFAULT_TITLE
            con.execute("UPDATE routine_builder_chats SET title=? WHERE id=?", (new_title, cid))

        con.execute(
            "INSERT INTO routine_builder_messages(chat_id, role, text, ts) VALUES(?,?,?,?)",
            (cid, "user", clean_text, now_iso),
        )
        cur = con.execute(
            "INSERT INTO routine_builder_messages(chat_id, role, ts) VALUES(?,?,?)",
            (cid, "assistant", now_iso),
        )
        turn_id = cur.lastrowid
        con.execute("UPDATE routine_builder_chats SET updated_at=? WHERE id=?", (now_iso, cid))

    prompt_text = clean_text if resume else _render_prompt(con, c, clean_text)
    try:
        handle = runner.launch(
            str(_work_dir()),
            prompt_text,
            f"routine-builder-{cid}",
            resume=resume,
            split_stderr=True,
            role="work",
        )
    except Exception as e:  # noqa: BLE001
        fail_iso = _now_iso(clock)
        with _write(con):
            cur = con.execute(
                "UPDATE routine_builder_messages SET text=?, failed=1, finished_at=? WHERE id=? AND text IS NULL",
                (f"(에이전트를 시작하지 못했어요: {e})", fail_iso, turn_id),
            )
            if cur.rowcount:
                con.execute("UPDATE routine_builder_chats SET updated_at=? WHERE id=?", (fail_iso, cid))
        raise RoutineError(f"빌더 에이전트를 시작하지 못했어요: {e}", 500) from e

    stale_reason: str | None = None
    with _write(con):
        cur = con.execute(
            "UPDATE routine_builder_messages SET handle=? WHERE id=? AND text IS NULL",
            (handle, turn_id),
        )
        if cur.rowcount:
            if not resume:
                con.execute(
                    "UPDATE routine_builder_chats SET session=NULL, tool=? WHERE id=?",
                    (tool, cid),
                )
        else:
            chat_exists = con.execute(
                "SELECT 1 FROM routine_builder_chats WHERE id=?",
                (cid,),
            ).fetchone()
            stale_reason = "stopped" if chat_exists else "deleted"
    if stale_reason == "deleted":
        runner.stop(handle)
        raise RoutineNotFound(f"빌더 대화를 찾을 수 없어요: {cid}")
    if stale_reason == "stopped":
        runner.stop(handle)
        raise RoutineConflict("빌더 응답이 중단되었어요")
    return {"turn": turn_id, "chat_id": cid}


def stop(con, chat_id: str, *, clock=None) -> dict:
    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    pending = con.execute(
        """SELECT id, handle FROM routine_builder_messages
           WHERE chat_id=? AND role='assistant' AND text IS NULL ORDER BY id ASC""",
        (cid,),
    ).fetchall()

    now_iso = _now_iso(clock)
    for r in pending:
        handle = r["handle"]
        if handle:
            runner.stop(handle)
        partial = (runner.last_message(handle, REPLY_LIMIT) or "").strip() if handle else ""
        reply = partial or "(중단했어요)"
        with _write(con):
            cur = con.execute(
                """UPDATE routine_builder_messages
                   SET text=?, failed=1, finished_at=?
                   WHERE id=? AND text IS NULL""",
                (reply, now_iso, r["id"]),
            )
            if cur.rowcount:
                con.execute("UPDATE routine_builder_chats SET updated_at=? WHERE id=?", (now_iso, cid))
    return get_chat(con, cid, finalize=False, clock=clock)


def delete(con, chat_id: str) -> None:
    cid = _require_chat_id(chat_id)
    handles: list[str] = []
    with _write(con):
        _load_chat_row(con, cid)
        handles = [
            r["handle"]
            for r in con.execute(
                "SELECT handle FROM routine_builder_messages WHERE chat_id=? AND text IS NULL AND handle IS NOT NULL",
                (cid,),
            )
        ]
        con.execute("UPDATE routines SET builder_chat_id=NULL WHERE builder_chat_id=?", (cid,))
        con.execute("DELETE FROM routine_builder_messages WHERE chat_id=?", (cid,))
        con.execute("DELETE FROM routine_builder_chats WHERE id=?", (cid,))
    for handle in handles:
        runner.stop(handle)


def apply_draft(
    con,
    chat_id: str,
    overrides: dict | None = None,
    *,
    run_now: bool = False,
    clock=None,
) -> dict:
    """Create or update a routine from the chat's latest draft merged with optional user overrides."""
    if not isinstance(run_now, bool):
        raise RoutineError("run_now는 true/false여야 해요")
    if overrides is not None and not isinstance(overrides, dict):
        raise RoutineError("overrides는 JSON 객체여야 해요")

    chat = get_chat(con, chat_id, finalize=True, clock=clock)
    merged: dict = dict(chat["draft"] or {})
    if overrides:
        unknown = set(overrides) - _DRAFT_ALLOWED_KEYS
        if unknown:
            raise RoutineError(f"수정할 수 없는 필드예요: {', '.join(sorted(unknown))}")
        for k, v in overrides.items():
            if k in ("project_id", "repo"):
                merged[k] = _normalize_optional_str(v, k)
            else:
                merged[k] = v

    if not merged:
        raise RoutineError("적용할 루틴 초안이 아직 없어요")

    if chat["routine_id"]:
        update_fields = {k: v for k, v in merged.items() if k in _DRAFT_ALLOWED_KEYS}
        routine = routines.update_routine(
            con,
            chat["routine_id"],
            builder_chat_id=chat["id"],
            clock=clock,
            **update_fields,
        )
    else:
        routine = routines.create_routine(
            con,
            name=merged.get("name"),
            prompt=merged.get("prompt"),
            schedule_kind=merged.get("schedule_kind"),
            schedule_spec=merged.get("schedule_spec"),
            description="" if merged.get("description") is None else merged.get("description"),
            enabled=True if merged.get("enabled") is None else merged.get("enabled"),
            timezone=routines.DEFAULT_TIMEZONE if merged.get("timezone") is None else merged.get("timezone"),
            project_id=_normalize_optional_str(merged.get("project_id"), "project_id"),
            repo=_normalize_optional_str(merged.get("repo"), "repo"),
            agent=merged.get("agent"),
            timeout_min=routines.DEFAULT_TIMEOUT_MIN if merged.get("timeout_min") is None else merged.get("timeout_min"),
            notify_mode="always" if merged.get("notify_mode") is None else merged.get("notify_mode"),
            builder_chat_id=chat["id"],
            clock=clock,
        )

    now_iso = _now_iso(clock)
    with _write(con):
        con.execute(
            """UPDATE routine_builder_chats
               SET routine_id=?, title=?, draft_json=?, updated_at=?
               WHERE id=?""",
            (
                routine["id"],
                routine["name"][:80] if chat["title"] == DEFAULT_TITLE else chat["title"],
                json.dumps(_routine_to_draft(routine), ensure_ascii=False),
                now_iso,
                chat["id"],
            ),
        )

    run = None
    if run_now:
        run = routines.trigger_run(con, routine["id"], trigger="manual", clock=clock)
        routine = routines.get_routine(con, routine["id"])
    return {"routine": routine, "run": run}
