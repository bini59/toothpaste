"""프로젝트 page 채팅: the owner talks to a headless agent about one project (TP-91: a project has 1..N repos).

Each turn is one detached agent (runner.launch) in the project's default repo checkout, the other repos opened with
--add-dir, with the default repo's agent settings (repo.<name>.agent, else the global agent). The first turn sends prompts/chat.md + the message and records the
agent's session. Later turns resume it with the new message and a reminder of the attachment command.
The reply is the agent's final message (runner.last_message), read when the process has exited; the dashboard
polls messages(), which finalizes finished turns. One running turn per conversation. The tick also finalizes
turns and summarizes idle Claude sessions so the next turn can start fresh with the summary.

User and assistant attachments live in data/chat-uploads/<conversation>/ and are listed in chat_messages.attachments.
The agent gets the user's files as paths (codex also gets images with --image) and adds its own via tp chat attach.
Deleting the conversation deletes both.
"""
from __future__ import annotations

import base64
import binascii
import html
import json
import mimetypes
import os
import re
import shutil
import sqlite3
import threading
import uuid
from contextlib import ExitStack, contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path
from urllib.parse import quote

from . import agent_fallback
from . import config_schema
from . import config_validation
from . import notion_tickets
from . import runner as R
from .config_runtime import project_map, settings
from .effects import active_clock
from .project_layout import project_layout
from .runtime import DATA, ROOT
from .storage.db import db
from .storage.migrations import UNSORTED
from .storage.records import event, meta_get, meta_set, now
from .storage.schema import PROJECT_MEMORY_MAX_CHARS

_CORE_DB = db

MAX_TEXT = 32000
MEMORY_MAX_CHARS = PROJECT_MEMORY_MAX_CHARS
SEARCH_DEFAULT_LIMIT = 20
SEARCH_MAX_LIMIT = 100
MESSAGES_DEFAULT_LIMIT = 50
MESSAGES_MAX_LIMIT = 200
REPLY_LIMIT = 200_000
BTW_CACHE_WARM_WINDOW = timedelta(minutes=4)
BTW_TTL = timedelta(minutes=30)
BTW_RECENT_TURNS = 3
BTW_CONTEXT_MSG_MAX_CHARS = 1200
_BTW_LOCK = threading.RLock()
_BTW_THREADS: dict[str, dict] = {}
COMPACT_IDLE_MIN = 50
COMPACT_IDLE = timedelta(minutes=COMPACT_IDLE_MIN)
COMPACT_MIN_TOKENS = 60_000
COMPACT_TIMEOUT = timedelta(minutes=5)
COMPACT_LIMIT = 2  # keep a backlog of old conversations from starting all at once
SUMMARY_LIMIT = 6000
COMPACT_RAW_LIMIT = 12_000
RESET_DEFAULT_TEXT = "새 세션으로 시작했어요"
AUTO_RESET_TEXT = "컨텍스트 토큰 임계치 초과로 새 세션으로 전환했어요"
_USAGE_UPDATE = """input_tokens=?, cache_read_input_tokens=?, cache_creation_input_tokens=?,
                  output_tokens=?, context_tokens=?"""
COMPACT_PROMPT = (
    "/compact Produce two XML-tagged sections in your summary:\n"
    "1. <handoff>...</handoff>: Short-term handoff for the next fresh project chat turn in under 4,000 characters. "
    "Retain immediate goals, recent context, completed work, open tasks, and relevant paths or ticket IDs.\n"
    "2. <project_memory>...</project_memory>: Updated persistent project memory (complete rewrite, strictly under 4,000 characters). "
    "Merge durable project facts, user preferences, architectural decisions, and conventions from this conversation "
    "with the existing memory, and prune outdated or completed items so it does not grow unbounded."
)
_HANDOFF_TAG_RE = re.compile(r"<handoff>\s*(.*?)\s*</handoff>", re.DOTALL | re.IGNORECASE)
_MEMORY_TAG_RE = re.compile(r"<project_memory>\s*(.*?)\s*</project_memory>", re.DOTALL | re.IGNORECASE)
UPLOADS = DATA / "chat-uploads"
MAX_FILE = 20 * 1024 * 1024
MAX_FILES = 10
IMAGES = {"image/png", "image/jpeg", "image/gif", "image/webp"}  # what codex --image and the thumbnails take
_ARTIFACT_TYPES = {".html": "text/html", ".htm": "text/html", ".svg": "image/svg+xml"}
_BAD_NAME = re.compile(r'[\x00-\x1f\x7f/\\:*?"<>|]')
_AGENT_UNSET = object()


def validate_agent_config(agent: dict | str | None) -> dict | None:
    """Validate and normalize a per-conversation chat agent override ({tool, model, effort, ultracode})."""
    if agent is None:
        return None
    if isinstance(agent, str):
        if not agent.strip():
            return None
        try:
            agent = json.loads(agent)
        except ValueError as e:
            raise SystemExit(f"agent JSON이 올바르지 않아요: {e}") from None
    if not isinstance(agent, dict):
        raise SystemExit("agent는 {tool, model, effort, ultracode} 객체여야 해요")
    extra = set(agent) - config_schema.AGENT_KEYS
    if extra:
        raise SystemExit(f"agent: 알 수 없는 키 {', '.join(sorted(extra))}")
    normalized = {k: (None if v == "" else v) for k, v in agent.items()}
    cleaned = {k: v for k, v in normalized.items() if v is not None}
    if not cleaned:
        return None
    st = settings()
    inherit = ((st.get("agents") or {}).get("chat") or {}).get("tool") or st.get("agent")
    errs = config_validation._agent_conf_errors("agent", normalized, inherit, models={})
    if errs:
        raise SystemExit("; ".join(errs))
    out: dict = {}
    for k in ("tool", "model", "effort"):
        if cleaned.get(k):
            out[k] = cleaned[k]
    if cleaned.get("ultracode") is True:
        out["ultracode"] = True
    return out or None


def _parse_agent_json(raw: str | None) -> dict | None:
    if not raw or not isinstance(raw, str):
        return None
    try:
        val = json.loads(raw)
    except ValueError:
        return None
    return val if isinstance(val, dict) and val else None


def _resolve_chat_agent(conf: dict | None) -> dict:
    try:
        return R.resolve(conf, "chat")
    except TypeError:
        return R.resolve(conf)


def _describe_chat_agent(conf: dict | None) -> str:
    try:
        return R.describe(conf, "chat")
    except TypeError:
        return R.describe(conf)


def _conversation_agent(conv: dict) -> tuple[dict | None, dict]:
    override = _parse_agent_json(conv.get("agent_json"))
    effective = _resolve_chat_agent(override)
    return override, effective


def _mime_type(name: str) -> str:
    ext = Path(name).suffix.lower()
    if ext in _ARTIFACT_TYPES:
        return _ARTIFACT_TYPES[ext]
    return mimetypes.guess_type(name)[0] or "application/octet-stream"


def _layout() -> list[dict]:
    """Projects in settings order with their repos (default repo first), then 미분류 (UNSORTED) with the repos no
    project links. A repo in two projects is in both. repo/path = the default repo the chat runs in; agent = chat default."""
    return project_layout(pm=project_map(), describe_fn=lambda _conf: _describe_chat_agent(None))


def _focus(p: dict, repo: str | None) -> dict:
    """p as one conversation sees it: the conversation's repo first while it is still in the project (a session lives
    in the checkout it started in), else the default repo. 미분류 opens only that repo, not the unrelated others."""
    main = next((r for r in p["repos"] if r["name"] == repo), p["repos"][0] if p["repos"] else None)
    if not main:
        return p
    others = [] if p["unsorted"] else [r for r in p["repos"] if r is not main]
    return {**p, "repos": [main, *others], "repo": main["name"], "github": main["github"], "path": main["path"],
            "path_ok": main["path_ok"]}


def _owner(c, layout) -> str:
    """The project a conversation shows under: its project_id while that project exists, else the first project with
    its repo (the project was deleted, or the conversation predates TP-91), else 미분류."""
    ids = {p["id"] for p in layout if not p["unsorted"]}
    if c["project_id"] in ids:
        return c["project_id"]
    return next((p["id"] for p in layout if any(r["name"] == c["repo"] for r in p["repos"])), UNSORTED)


# TP-103: finished replies (failed ones too) after the last one the owner saw (chat_conversations.read_id)
UNREAD = """(SELECT COUNT(*) FROM chat_messages m WHERE m.conversation_id=c.id AND m.role='assistant'
             AND m.text IS NOT NULL AND m.id > COALESCE(c.read_id, 0))"""


def _finalize_all(con) -> None:
    """Finish turns whose process ended, so the sidebar's running dot and unread counts move without opening that chat."""
    rows = con.execute("SELECT * FROM chat_messages WHERE role IN ('assistant', 'compaction') AND text IS NULL").fetchall()
    for r in rows:
        _finalize(con, r)
    if rows:
        con.commit()


def projects() -> list[dict]:
    """Projects (see _layout) with their chat activity; 미분류 only while it has repos or conversations."""
    con = db()
    _finalize_all(con)
    layout = _layout()
    stats: dict = {}
    for c in con.execute(
            f"""SELECT c.id, c.repo, c.project_id, c.updated_at, COALESCE(c.is_main, 0) AS is_main, c.agent_json,
                       {UNREAD} AS unread,
                      EXISTS(SELECT 1 FROM chat_messages m WHERE m.conversation_id=c.id AND m.role IN ('assistant', 'compaction')
                             AND m.text IS NULL) AS running FROM chat_conversations c"""):
        st = stats.setdefault(_owner(c, layout), {"conversations": 0, "running": 0, "unread": 0, "last_at": None, "main_agent": None})
        st["conversations"] += 1
        st["running"] += c["running"]
        st["unread"] += c["unread"]
        st["last_at"] = max(st["last_at"] or "", c["updated_at"] or "") or None
        if c["is_main"]:
            st["main_agent"] = _parse_agent_json(c["agent_json"])
    out = []
    for p in layout:
        st = stats.get(p["id"]) or {}
        if p["unsorted"] and not p["repos"] and not st:
            continue
        for r in p["repos"]:
            r.pop("agent_conf")
        out.append({**p, "agent": _describe_chat_agent(st.get("main_agent")),
                    "conversations": st.get("conversations") or 0, "running": st.get("running") or 0,
                    "unread": st.get("unread") or 0, "last_at": st.get("last_at")})
    return out


def inbox() -> list[dict]:
    """수신함 (TP-103): conversations of every project with unread replies, latest reply first. last_id = the newest
    reply listed (read_all marks only up to what was shown)."""
    con = db()
    _finalize_all(con)
    layout = _layout()
    names = {p["id"]: p["name"] for p in layout}
    out = []
    for c in con.execute(
            f"""SELECT * FROM (SELECT c.id, c.repo, c.project_id, c.title, {UNREAD} AS unread,
                          (SELECT MAX(m.id) FROM chat_messages m WHERE m.conversation_id=c.id AND m.role='assistant'
                           AND m.text IS NOT NULL) AS last_id FROM chat_conversations c) WHERE unread > 0"""):
        m = con.execute("SELECT substr(text,1,140) AS preview, failed, COALESCE(finished_at, ts) AS at "
                        "FROM chat_messages WHERE id=?", (c["last_id"],)).fetchone()
        owner = _owner(c, layout)
        out.append({"id": c["id"], "title": c["title"], "project_id": owner, "project": names.get(owner, owner),
                    "unread": c["unread"], "last_id": c["last_id"], "preview": m["preview"], "failed": bool(m["failed"]),
                    "at": m["at"]})
    out.sort(key=lambda r: (r["at"] or "", r["last_id"]), reverse=True)
    return out


def _upto(v) -> int:
    if isinstance(v, bool) or not isinstance(v, int) or v < 0:
        raise SystemExit("잘못된 메시지 id예요")
    return v


def read(ident: str, upto) -> None:
    """The owner saw the conversation's replies up to message id upto (the newest one the open thread showed)."""
    read_all([{"id": ident, "upto": upto}])


def read_all(items) -> None:
    """Marks [{id, upto}] read: the open thread, or 수신함 모두 읽음 with each listed conversation's newest reply.
    Per conversation: a reply's id is taken when its turn starts, so one global id could swallow a turn still running."""
    if not isinstance(items, list) or not all(isinstance(i, dict) for i in items):
        raise SystemExit("잘못된 요청이에요")
    con = db()
    marks = [(i.get("id"), _upto(i.get("upto"))) for i in items]
    for ident, _ in marks:
        _conv(con, ident)
    for ident, upto in marks:
        con.execute("UPDATE chat_conversations SET read_id=? WHERE id=? AND COALESCE(read_id, 0) < ?", (upto, ident, upto))
    con.commit()


def _project(pid: str) -> dict:
    p = next((p for p in _layout() if p["id"] == pid), None)
    if not p:
        raise SystemExit(f"설정에 없는 프로젝트예요: {pid}")
    return p


def _conv(con, ident: str) -> dict:
    row = con.execute("SELECT * FROM chat_conversations WHERE id=?", (ident,)).fetchone()
    if not row:
        raise SystemExit("없는 대화예요")
    return dict(row)


def _dir(ident: str):
    if not re.fullmatch(r"(?:c|btw)[0-9a-f]{16}", ident or ""):
        raise SystemExit("없는 대화예요")
    return UPLOADS / ident


def _check_file_count(files: list, existing: int = 0) -> None:
    if not isinstance(files, list) or existing + len(files) > MAX_FILES:
        raise SystemExit(f"첨부는 메시지 하나에 {MAX_FILES}개까지 보낼 수 있어요")


def _prepare_files(files: list) -> list[tuple[str, bytes]]:
    """Validate browser uploads (base64 objects) or CLI paths before taking the database write lock."""
    _check_file_count(files)
    todo = []
    for f in files:
        if isinstance(f, Path):
            name = f.name
        else:
            name = f.get("name") if isinstance(f, dict) else None
        name = name.strip() if isinstance(name, str) else ""
        if not name or name.startswith(".") or len(name) > 120 or _BAD_NAME.search(name):
            raise SystemExit(f"잘못된 파일 이름이에요: {str(name)[:120]!r} (/ \\ : * ? \" < > | 와 제어 문자, "
                             "점으로 시작하는 이름은 쓸 수 없어요)")
        try:
            if isinstance(f, Path):
                if not f.is_file():
                    raise SystemExit(f"{f}: 첨부할 일반 파일을 찾을 수 없어요")
                with f.open("rb") as src:
                    data = src.read(MAX_FILE + 1)
            else:
                data = base64.b64decode(f.get("data") or "", validate=True)
        except (binascii.Error, OSError, ValueError, TypeError):
            raise SystemExit(f"{name}: 파일 내용을 읽지 못했어요") from None
        if len(data) > MAX_FILE:
            raise SystemExit(f"{name}: 파일이 너무 커요 (파일당 {MAX_FILE // 1048576}MB까지)")
        todo.append((name, data))
    return todo


@contextmanager
def _attachment_transaction(con):
    """Serialize message changes with delete/finalize and keep newly written files only if the commit succeeds."""
    with ExitStack() as rollback:
        with con:
            con.execute("BEGIN IMMEDIATE")
            yield rollback
        rollback.pop_all()


def _save(ident: str, files: list[tuple[str, bytes]], rollback: ExitStack) -> list[dict]:
    if not files:
        return []
    d = _dir(ident)
    if d.is_symlink():
        raise SystemExit("잘못된 대화 첨부 폴더예요")
    d.mkdir(parents=True, exist_ok=True)
    out = []
    for name, data in files:
        stored = f"{uuid.uuid4().hex[:8]}-{name.replace(',', '_')}"  # codex splits --image values on commas
        path = d / stored
        with path.open("xb") as dest:
            rollback.callback(path.unlink, missing_ok=True)
            dest.write(data)
        out.append({"name": name, "file": stored, "size": len(data),
                    "type": _mime_type(name)})
    return out


def attach(paths: list[Path]) -> int:
    """Append local files to the running assistant message that launched this command."""
    ident = os.environ.get("TP_CHAT_ID")
    turn = os.environ.get("TP_CHAT_TURN_ID")
    if not ident or not turn:
        raise SystemExit("프로젝트 채팅에서 답변을 작성하는 중에만 첨부할 수 있어요")
    files = _prepare_files(paths)
    con = db()
    with _attachment_transaction(con) as rollback:
        row = con.execute("""SELECT attachments, handle FROM chat_messages WHERE conversation_id=? AND id=?
                             AND role='assistant' AND text IS NULL""", (ident, turn)).fetchone()
        if not row or (row["handle"] and not R.running(row["handle"])):
            raise SystemExit("첨부할 답변이 진행 중이 아니에요")
        attachments = json.loads(row["attachments"] or "[]")
        _check_file_count(files, len(attachments))
        attachments.extend(_save(ident, files, rollback))
        con.execute("UPDATE chat_messages SET attachments=? WHERE id=?", (json.dumps(attachments, ensure_ascii=False), turn))
    return len(files)


def file_path(ident: str, name: str):
    """An uploaded file of the conversation (GET /api/chat/file), or None; never anything outside its directory."""
    try:
        d = _dir(ident)
    except SystemExit:
        return None
    if d.is_symlink() or not name or "/" in name or "\\" in name:
        return None
    f = (d / name).resolve()
    return f if f.parent == d.resolve() and f.is_file() else None


def with_files(text: str, ident: str, atts: list[dict]) -> str:
    """The message as the agent gets it: the text plus the absolute paths of the attachments."""
    if not atts:
        return text
    d = _dir(ident).resolve()
    lines = "\n".join(f"- {d / a['file']}" + (" (이미지)" if a["type"] in IMAGES else "") for a in atts)
    return (f"{text}\n\n" if text else "") + ("첨부 파일 (사용자가 이 메시지에 붙인 파일, Read 도구로 직접 열어 확인하세요; "
                                                f"이미지는 내용을 보고 답하세요):\n{lines}")


def title_of(text: str) -> str:
    return " ".join(text.split())[:60] or "새 대화"


_CONV_SUMMARY_SQL = f"""SELECT c.id, c.repo, c.project_id, c.title, c.tool, c.agent_json, c.created_at, c.updated_at,
          COALESCE(c.is_main, 0) AS is_main,
          EXISTS(SELECT 1 FROM chat_messages m WHERE m.conversation_id=c.id AND m.role IN ('assistant', 'compaction')
                 AND m.text IS NULL) AS running, {UNREAD} AS unread,
          coalesce((SELECT substr(m.text,1,140) FROM chat_messages m WHERE m.conversation_id=c.id
                    AND m.role NOT IN ('compaction', 'reset') AND m.text IS NOT NULL ORDER BY m.id DESC LIMIT 1), '') AS preview
   FROM chat_conversations c"""


def _serialize_conversation(row) -> dict:
    d = dict(row)
    d["is_main"] = bool(d.get("is_main"))
    override, effective = _conversation_agent(d)
    d.pop("agent_json", None)
    d["agent"] = override
    d["effective_agent"] = effective
    return d


def conversations(project: str) -> list[dict]:
    con = db()
    layout = _layout()
    ids = [c["id"] for c in con.execute("SELECT id, repo, project_id FROM chat_conversations") if _owner(c, layout) == project]
    if not ids:
        return []
    _finalize_ids(con, ids)
    return [_serialize_conversation(r) for r in con.execute(
        f"""{_CONV_SUMMARY_SQL} WHERE c.id IN ({",".join("?" * len(ids))})
           ORDER BY COALESCE(c.is_main, 0) DESC, c.updated_at DESC, c.rowid DESC""", ids)]


def main_conversation(project: str) -> dict:
    """Return the project's single main conversation, creating it automatically if absent.
    Existing multi-chat conversations stay as read-only archives (is_main=0)."""
    p = _project(project)
    con = db()
    row = con.execute(
        "SELECT id FROM chat_conversations WHERE project_id=? AND is_main=1 LIMIT 1",
        (p["id"],),
    ).fetchone()
    if row is None:
        p_focus = _focus(p, None)
        with con:
            if not con.in_transaction:
                con.execute("BEGIN IMMEDIATE")
            row = con.execute(
                "SELECT id FROM chat_conversations WHERE project_id=? AND is_main=1 LIMIT 1",
                (p["id"],),
            ).fetchone()
            if row is None:
                ident = "c" + uuid.uuid4().hex[:16]
                ts = now()
                con.execute(
                    "INSERT INTO chat_conversations(id,project_id,repo,title,created_at,updated_at,is_main) "
                    "VALUES(?,?,?,?,?,?,1)",
                    (ident, p["id"], p_focus["repo"], p["name"], ts, ts),
                )
            else:
                ident = row["id"]
    else:
        ident = row["id"]
    _finalize_ids(con, [ident])
    summary = con.execute(f"{_CONV_SUMMARY_SQL} WHERE c.id=?", (ident,)).fetchone()
    return _serialize_conversation(summary)


def get_memory(project: str) -> dict:
    """Read the project's persistent chat memory (empty string if not set yet)."""
    p = _project(project)
    con = db()
    row = con.execute(
        "SELECT project_id, content, updated_at, updated_by FROM project_memory WHERE project_id=?",
        (p["id"],),
    ).fetchone()
    return {
        "project_id": p["id"],
        "content": row["content"] if row else "",
        "updated_at": row["updated_at"] if row else None,
        "updated_by": row["updated_by"] if row else None,
        "max_length": MEMORY_MAX_CHARS,
    }


def set_memory(project: str, content: str, *, updated_by: str | None = None) -> dict:
    """Update the project's persistent chat memory (hard cap: 4,000 chars; empty string resets)."""
    p = _project(project)
    if not isinstance(content, str):
        raise SystemExit("메모리 내용은 문자열이어야 해요")
    if len(content) > MEMORY_MAX_CHARS:
        raise SystemExit(
            f"프로젝트 메모리는 최대 {MEMORY_MAX_CHARS:,}자까지 저장할 수 있어요 (현재 {len(content):,}자)"
        )
    con = db()
    ts = now()
    with con:
        con.execute(
            """INSERT INTO project_memory(project_id, content, updated_at, updated_by)
               VALUES(?, ?, ?, ?)
               ON CONFLICT(project_id) DO UPDATE SET
                 content=excluded.content,
                 updated_at=excluded.updated_at,
                 updated_by=excluded.updated_by""",
            (p["id"], content, ts, updated_by),
        )
    return {
        "project_id": p["id"],
        "content": content,
        "updated_at": ts,
        "updated_by": updated_by,
        "max_length": MEMORY_MAX_CHARS,
    }


def _build_fts_query(raw: str) -> str:
    """Convert user/agent query text into a safe SQLite FTS5 MATCH expression."""
    cleaned = (raw or "").replace("\x00", " ")
    tokens = [t.strip() for t in re.findall(r'"[^"]+"|\S+', cleaned)]
    terms: list[str] = []
    for tok in tokens:
        inner = tok[1:-1] if len(tok) >= 2 and tok[0] == '"' and tok[-1] == '"' else tok
        inner = inner.strip()
        if not inner or not re.search(r"\w", inner):
            continue
        escaped = inner.replace('"', '""')
        terms.append(f'"{escaped}"')
    return " ".join(terms)


def current_chat_project() -> str | None:
    """Infer the active project when invoked inside a project chat agent (TP_CHAT_ID)."""
    ident = os.environ.get("TP_CHAT_ID")
    if not ident:
        return None
    con = db()
    row = con.execute("SELECT id, repo, project_id FROM chat_conversations WHERE id=?", (ident,)).fetchone()
    if not row:
        return None
    return _owner(row, _layout())


def search_messages(
    query: str,
    *,
    project: str | None = None,
    limit: int = SEARCH_DEFAULT_LIMIT,
    highlight: tuple[str, str] = ("<mark>", "</mark>"),
    escape_html: bool = True,
) -> list[dict]:
    """Full-text search across main and archived chat messages via SQLite FTS5 (read-only)."""
    if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1:
        raise SystemExit("limit은 1 이상의 정수여야 해요")
    capped_limit = min(limit, SEARCH_MAX_LIMIT)
    if project is not None:
        _project(project)
    fts_query = _build_fts_query(query)
    if not fts_query:
        return []
    con = db()
    layout = _layout()
    owner_by_conv: dict[str, str] = {}
    for c in con.execute("SELECT id, repo, project_id FROM chat_conversations"):
        owner = _owner(c, layout)
        if project is None or owner == project:
            owner_by_conv[c["id"]] = owner
    if not owner_by_conv:
        return []
    start_mark, end_mark = highlight
    sql_start, sql_end = ("\x01", "\x02") if escape_html else (start_mark, end_mark)
    params: list = [sql_start, sql_end, fts_query]
    where_conv = ""
    if project is not None:
        conv_ids = list(owner_by_conv)
        where_conv = f" AND m.conversation_id IN ({','.join('?' * len(conv_ids))})"
        params.extend(conv_ids)
    params.append(capped_limit)
    rows = con.execute(
        f"""SELECT m.id, m.conversation_id, m.role, COALESCE(m.finished_at, m.ts) AS ts,
                   c.title AS conversation_title, COALESCE(c.is_main, 0) AS is_main,
                   snippet(chat_messages_fts, 0, ?, ?, '…', 24) AS snippet
            FROM chat_messages_fts
            JOIN chat_messages m ON m.id = chat_messages_fts.rowid
            JOIN chat_conversations c ON c.id = m.conversation_id
            WHERE chat_messages_fts MATCH ?{where_conv}
            ORDER BY bm25(chat_messages_fts), m.id DESC
            LIMIT ?""",
        params,
    ).fetchall()
    out = []
    for r in rows:
        snip = r["snippet"]
        if escape_html:
            snip = html.escape(snip, quote=False).replace("\x01", start_mark).replace("\x02", end_mark)
        out.append(
            {
                "message_id": r["id"],
                "conversation_id": r["conversation_id"],
                "conversation_title": r["conversation_title"],
                "project_id": owner_by_conv.get(r["conversation_id"], ""),
                "role": r["role"],
                "snippet": snip,
                "ts": r["ts"],
                "is_main": bool(r["is_main"]),
                "is_archive": not bool(r["is_main"]),
            }
        )
    return out


def create(project: str, repo: str | None = None, *, agent: dict | str | None = None) -> str:
    """A new conversation of project, in its default repo or repo (one of its repos; 미분류 picks one this way)."""
    p = _project(project)
    if repo and not any(r["name"] == repo for r in p["repos"]):
        raise SystemExit(f"{p['name']}에 없는 레포예요: {repo}")
    p = _focus(p, repo)
    clean_agent = validate_agent_config(agent)
    agent_json = json.dumps(clean_agent, ensure_ascii=False) if clean_agent else None
    con = db()
    ident = "c" + uuid.uuid4().hex[:16]
    con.execute("INSERT INTO chat_conversations(id,project_id,repo,title,agent_json,created_at,updated_at) VALUES(?,?,?,?,?,?,?)",
                (ident, p["id"], p["repo"], "새 대화", agent_json, now(), now()))
    con.commit()
    return ident


def set_agent(*, ident: str | None = None, project: str | None = None, agent: dict | str | None = None) -> dict:
    """Set or clear (None/{}) a conversation's per-conversation agent override."""
    clean_agent = validate_agent_config(agent)
    if ident is None:
        if not project:
            raise SystemExit("project 또는 id가 필요해요")
        target_id = str(main_conversation(project)["id"])
    else:
        target_id = ident
    agent_json = json.dumps(clean_agent, ensure_ascii=False) if clean_agent else None
    con = db()
    conv = _conv(con, target_id)
    if project is not None and _owner(conv, _layout()) != project:
        raise SystemExit("해당 프로젝트의 대화가 아니에요")
    con.execute("UPDATE chat_conversations SET agent_json=? WHERE id=?", (agent_json, target_id))
    con.commit()
    summary = con.execute(f"{_CONV_SUMMARY_SQL} WHERE c.id=?", (target_id,)).fetchone()
    return {"ok": True, "id": target_id, "conversation": _serialize_conversation(summary)}


def rename(ident: str, title: str) -> None:
    title = " ".join((title or "").split())[:80]
    if not title:
        raise SystemExit("제목을 입력해 주세요")
    con = db()
    _conv(con, ident)
    con.execute("UPDATE chat_conversations SET title=? WHERE id=?", (title, ident))
    con.commit()


def delete(ident: str) -> None:
    """Stops a running turn, then removes the conversation (the agent's own session files stay)."""
    con = db()
    con.execute("BEGIN IMMEDIATE")
    with con:
        _conv(con, ident)
        handles = con.execute("SELECT handle FROM chat_messages WHERE conversation_id=? AND text IS NULL AND handle IS NOT NULL",
                              (ident,)).fetchall()
        con.execute("DELETE FROM chat_messages WHERE conversation_id=?", (ident,))
        con.execute("DELETE FROM chat_conversations WHERE id=?", (ident,))
    for r in handles:
        R.stop(r["handle"])
    shutil.rmtree(_dir(ident), ignore_errors=True)


def stop(ident: str) -> None:
    con = db()
    _conv(con, ident)
    for r in con.execute("SELECT id, handle FROM chat_messages WHERE conversation_id=? AND role='assistant' AND text IS NULL",
                         (ident,)).fetchall():
        if log := R.log_path(r["handle"]):
            try:
                Path(f"{log}.stopped").write_text("1", encoding="utf-8")
            except OSError:
                pass
        R.stop(r["handle"])
        _, end = R.window(r["handle"])
        usage = R.turn_usage(r["handle"], end)
        con.execute(f"UPDATE chat_messages SET text=?, failed=1, finished_at=?, {_USAGE_UPDATE} WHERE id=? AND text IS NULL",
                    (R.last_message(r["handle"], REPLY_LIMIT) or "(중단했어요)", now(), *usage, r["id"]))
    con.commit()


def was_stopped(handle: str | None) -> bool:
    log = R.log_path(handle)
    return bool(log and Path(f"{log}.stopped").exists())


def _truncate_memory(text: str, limit: int = MEMORY_MAX_CHARS) -> str:
    cleaned = (text or "").strip()
    if len(cleaned) <= limit:
        return cleaned
    cut = cleaned[:limit]
    nl = cut.rfind("\n")
    if nl >= int(limit * 0.8):
        return cut[:nl].rstrip()
    return cut.rstrip()


def _compact_prompt(existing_memory: str) -> str:
    cleaned = (existing_memory or "").strip()
    if not cleaned:
        return COMPACT_PROMPT
    return (
        f"{COMPACT_PROMPT}\n\n"
        "Existing project memory to update and prune:\n"
        f"<existing_project_memory>\n{cleaned}\n</existing_project_memory>"
    )


def parse_compaction_summary(raw: str) -> tuple[str, str | None]:
    """Extract (short_term_handoff, updated_project_memory_or_None) from a single compaction response.
    Returns memory=None when no non-empty <project_memory> block is present so callers preserve existing memory."""
    text = (raw or "").strip()
    if not text:
        return "", None
    m_handoff = _HANDOFF_TAG_RE.search(text)
    m_memory = _MEMORY_TAG_RE.search(text)
    memory: str | None = None
    if m_memory:
        extracted_mem = m_memory.group(1).strip()
        if extracted_mem:
            memory = _truncate_memory(extracted_mem, MEMORY_MAX_CHARS)
    if m_handoff:
        handoff = m_handoff.group(1).strip()[:SUMMARY_LIMIT]
    elif m_memory:
        remainder = _MEMORY_TAG_RE.sub("", text).strip()
        handoff = (remainder or (memory or ""))[:SUMMARY_LIMIT]
    else:
        handoff = text[:SUMMARY_LIMIT]
    return handoff, memory


def _memory_prompt_section(p: dict, memory: str | None, *, include_search_hint: bool) -> str:
    cleaned = (memory or "").strip()
    if not include_search_hint and not cleaned:
        return ""
    parts: list[str] = []
    if cleaned:
        parts.append(
            f"Project memory (persistent chat context for {p['name']}):\n"
            f"<project_memory>\n{cleaned}\n</project_memory>"
        )
    if include_search_hint:
        parts.append(
            "Archive search:\n"
            '- To search past messages in this project\'s main chat and archived threads, '
            'run `{{TP}} chat search "<query>"` (add `--limit N` if needed).'
        )
    return "\n" + "\n\n".join(parts) + "\n"


def prompt(p: dict, text: str, *, memory: str | None = None, include_search_hint: bool = False) -> str:
    others = "\n".join(f"  - {r['name']} ({r['role'] or '-'}, GitHub {r['github'] or '-'}): {r['path']}"
                       for r in p["repos"][1:] if r["path_ok"]) or "  (없음)"
    template = (
        (ROOT / "prompts" / "chat.md").read_text()
        .replace("{{PROJECT}}", p["name"])
        .replace("{{OTHER_REPOS}}", others)
        .replace("{{NOTION}}", notion_tickets.agent_rules(p["id"] if p.get("source") == "notion" else None))
        .replace("{{PROJECT_ID}}", p.get("id") or "PROJECT_ID")
        .replace("{{REPO}}", p["repo"])
        .replace("{{GITHUB}}", p["github"] or "(GitHub 정보 없음)")
        .replace("{{PATH}}", p["path"])
        .replace("{{OWNER}}", settings().get("owner_name", "the user"))
    )
    mem_section = _memory_prompt_section(p, memory, include_search_hint=include_search_hint)
    replacements = {"{{PROJECT_MEMORY}}": mem_section, "{{MESSAGE}}": text}
    return re.sub(
        r"\{\{PROJECT_MEMORY\}\}|\{\{MESSAGE\}\}",
        lambda m: replacements[m.group(0)],
        template,
    )


def reset(*, project: str | None = None, ident: str | None = None, reason: str | None = None) -> dict:
    """Clear the conversation's active session and record a role='reset' boundary marker."""
    if ident is None:
        if not project:
            raise SystemExit("project 또는 id가 필요해요")
        target_id = str(main_conversation(project)["id"])
    else:
        target_id = ident
    con = db()
    conv = _conv(con, target_id)
    if project is not None and _owner(conv, _layout()) != project:
        raise SystemExit("해당 프로젝트의 대화가 아니에요")
    _finalize_ids(con, [target_id])
    _check_idle(con, target_id)
    marker_text = (reason or "").strip() or RESET_DEFAULT_TEXT
    ts = now()
    with _attachment_transaction(con):
        conv_locked = _conv(con, target_id)
        _check_idle(con, target_id)
        before_ctx = None
        if conv_locked.get("session"):
            last_ctx = con.execute(
                """SELECT context_tokens FROM chat_messages
                   WHERE conversation_id=? AND role='assistant' AND context_tokens IS NOT NULL
                     AND id > COALESCE(
                       (SELECT MAX(id) FROM chat_messages WHERE conversation_id=? AND role IN ('reset', 'compaction')),
                       0
                     )
                   ORDER BY id DESC LIMIT 1""",
                (target_id, target_id),
            ).fetchone()
            if last_ctx is not None:
                before_ctx = last_ctx["context_tokens"]
        con.execute("UPDATE chat_conversations SET session=NULL, updated_at=? WHERE id=?", (ts, target_id))
        cur = con.execute(
            """INSERT INTO chat_messages(conversation_id, role, text, ts, finished_at, before_context_tokens)
               VALUES(?, 'reset', ?, ?, ?, ?)""",
            (target_id, marker_text, ts, ts, before_ctx),
        )
        marker_id = cur.lastrowid
    summary = con.execute(f"{_CONV_SUMMARY_SQL} WHERE c.id=?", (target_id,)).fetchone()
    return {
        "ok": True,
        "id": target_id,
        "message_id": marker_id,
        "conversation": _serialize_conversation(summary),
    }


def _check_idle(con, ident: str) -> None:
    row = con.execute("SELECT role FROM chat_messages WHERE conversation_id=? AND text IS NULL", (ident,)).fetchone()
    if row:
        raise SystemExit("대화를 압축하는 중이에요" if row["role"] == "compaction" else "이전 답을 기다리는 중이에요")


def _previous_result(con, ident: str):
    return con.execute("""SELECT id, role, text, compaction_id FROM chat_messages
                          WHERE conversation_id=? AND role IN ('assistant', 'compaction', 'reset')
                          AND failed=0 AND text IS NOT NULL ORDER BY id DESC LIMIT 1""", (ident,)).fetchone()


def _provider_handoff_context(con, ident: str, old_tool: str | None, new_tool: str,
                              *, before_id: int | None = None, limit: int = SUMMARY_LIMIT) -> str | None:
    """Build a bounded handoff context from recent conversation turns when switching chat providers."""
    clause = " AND id < ?" if before_id is not None else ""
    params = (ident, before_id) if before_id is not None else (ident,)
    compaction = con.execute(
        f"""SELECT id, text FROM chat_messages WHERE conversation_id=? AND role='compaction'
            AND failed=0 AND text IS NOT NULL{clause} ORDER BY id DESC LIMIT 1""",
        params,
    ).fetchone()
    after_clause = " AND id > ?" if compaction else ""
    msg_params = (ident, *([before_id] if before_id is not None else []), *([compaction["id"]] if compaction else []))
    rows = con.execute(
        f"""SELECT role, text FROM chat_messages WHERE conversation_id=? AND role IN ('user', 'assistant')
            AND failed=0 AND text IS NOT NULL{clause}{after_clause} ORDER BY id DESC LIMIT 12""",
        msg_params,
    ).fetchall()
    parts: list[str] = []
    if compaction and (compaction["text"] or "").strip():
        parts.append(f"Summary:\n{compaction['text'].strip()}")
    recent: list[str] = []
    for r in reversed(rows):
        body = (r["text"] or "").strip()
        if not body:
            continue
        label = "User" if r["role"] == "user" else "Assistant"
        if len(body) > 1200:
            body = body[:1200] + "…"
        recent.append(f"{label}: {body}")
    if recent:
        parts.append("\n\n".join(recent))
    if not parts:
        return None
    joined = "\n\n".join(parts)
    if len(joined) > limit:
        joined = "…" + joined[-limit:]
    prev_label = old_tool or "previous"
    return f"Earlier conversation handoff (switched agent provider {prev_label} -> {new_tool}; background only):\n{joined}"


def send(ident: str, text: str, files: list | None = None, *, agent: object = _AGENT_UNSET) -> int:
    """Records the owner's message (and its attachments, see _save) and starts the agent turn; returns the assistant
    message id."""
    text = (text or "").strip()
    if (not text and not files) or len(text) > MAX_TEXT:
        raise SystemExit(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")
    con = db()
    c = _conv(con, ident)
    p = _focus(_project(_owner(c, _layout())), c["repo"])
    if not p["repo"]:
        raise SystemExit(f"{p['name']}에 연결된 레포가 없어요 (설정에서 레포를 추가해 주세요)")
    if not p["path_ok"]:
        raise SystemExit(f"{p['repo']} 체크아웃이 없어요: {p['path'] or '경로 미설정'} (설정에서 경로를 확인해 주세요)")
    _finalize_ids(con, [ident])
    _check_idle(con, ident)  # checked again under the lock; this one skips the upload
    if agent is not _AGENT_UNSET:
        override = validate_agent_config(agent)  # type: ignore[arg-type]
        agent_json_update: tuple[bool, str | None] = (True, json.dumps(override, ensure_ascii=False) if override else None)
    else:
        override = _parse_agent_json(c.get("agent_json"))
        agent_json_update = (False, None)
    primary_tool = _resolve_chat_agent(override)["tool"]
    fb = agent_fallback.select_provider(con, primary_tool)
    if fb.exhausted:
        wait_msg = "모든 에이전트 제공사가 한도에 도달했어요"
        if fb.earliest_reset:
            wait_msg += f" (가장 빠른 복귀 시각: {fb.earliest_reset})"
        event(con, "agent_fallback_exhausted", wait_msg,
              data={"conversation_id": ident, "earliest_reset": fb.earliest_reset, "reason": fb.reason})
        con.commit()
        raise SystemExit(wait_msg)
    tool = fb.provider if fb.switched and fb.provider else primary_tool
    launch_agent = {"tool": tool} if fb.switched and fb.provider else override
    prepared = _prepare_files(files or [])
    with _attachment_transaction(con) as rollback:
        c = _conv(con, ident)
        _check_idle(con, ident)
        if agent_json_update[0]:
            con.execute("UPDATE chat_conversations SET agent_json=? WHERE id=?", (agent_json_update[1], ident))
        atts = _save(ident, prepared, rollback)
        # A session lives in the checkout it started in. A different repo or tool starts a new session.
        resume = c["session"] if c["session"] and c["tool"] == tool and c["repo"] == p["repo"] else None
        prior = _previous_result(con, ident)
        handoff = prior if prior and prior["role"] == "compaction" and not c["session"] else None
        compaction_id = None
        if tool == "claude":
            compaction_id = handoff["id"] if handoff else (prior["compaction_id"] if resume and prior else None)
        if not con.execute("SELECT 1 FROM chat_messages WHERE conversation_id=? AND role='user'", (ident,)).fetchone() \
                and c["title"] == "새 대화":
            con.execute("UPDATE chat_conversations SET title=? WHERE id=?",
                        (title_of(text or " ".join(a["name"] for a in atts)), ident))
        con.execute("INSERT INTO chat_messages(conversation_id,role,text,ts,attachments) VALUES(?,?,?,?,?)",
                    (ident, "user", text, now(), json.dumps(atts, ensure_ascii=False) if atts else None))
        user_msg_id = con.execute("SELECT last_insert_rowid()").fetchone()[0]
        con.execute("INSERT INTO chat_messages(conversation_id,role,ts,compaction_id) VALUES(?,?,?,?)",
                    (ident, "assistant", now(), compaction_id))
        turn = con.execute("SELECT last_insert_rowid()").fetchone()[0]
        con.execute("UPDATE chat_conversations SET updated_at=? WHERE id=?", (now(), ident))
    msg = with_files(text, ident, atts)
    if resume:
        # Older sessions were told to share /tmp paths and may also predate Notion writes.
        msg = "Share screenshots and files in this reply with `{{TP}} chat attach <path>...`.\n\n" + msg
        if p.get("source") == "notion":
            msg = ("For requested Notion ticket edits, use `{{TP}} notion` "
                   f"with `--project {p['id']}`. " + "See `{{TP}} notion --help`.\n\n" + msg)
    if handoff:
        msg = (f"Earlier chat summary (background only):\n{handoff['text']}\n\n"
               f"Current user message:\n{msg}")
    elif not resume and c["tool"] and c["tool"] != tool:
        switch_handoff = _provider_handoff_context(con, ident, c["tool"], tool, before_id=user_msg_id)
        if switch_handoff:
            msg = f"{switch_handoff}\n\nCurrent user message:\n{msg}"
    images = [str(_dir(ident).resolve() / a["file"]) for a in atts if a["type"] in IMAGES]
    dirs = [r["path"] for r in p["repos"][1:] if r["path_ok"]]
    is_main = bool(c.get("is_main"))
    mem_content: str | None = None
    if not resume and is_main:
        mem_row = con.execute("SELECT content FROM project_memory WHERE project_id=?", (p["id"],)).fetchone()
        mem_content = mem_row["content"] if mem_row else ""
    launch_prompt = msg if resume else prompt(p, msg, memory=mem_content, include_search_hint=is_main)
    try:
        handle = R.launch(p["path"], launch_prompt, f"chat-{p['id']}-{ident}", agent=launch_agent,
                          resume=resume, split_stderr=True, images=images, add_dirs=dirs, role="chat",
                          chat_turn=(ident, turn), repo=p["repo"], stream_events=True)
    except Exception as e:  # noqa: BLE001
        con.execute("UPDATE chat_messages SET text=?, failed=1, finished_at=? WHERE id=?",
                    (f"(에이전트를 시작하지 못했어요: {e})", now(), turn))
        con.commit()
        raise SystemExit(f"에이전트를 시작하지 못했어요: {e}") from e
    con.execute("UPDATE chat_messages SET handle=? WHERE id=?", (handle, turn))
    if not resume:
        con.execute("UPDATE chat_conversations SET session=NULL, tool=?, repo=?, project_id=? WHERE id=?",
                    (tool, p["repo"], p["id"], ident))
    if fb.switched and fb.provider:
        meta_set(con, f"chat_fallback_tried:{turn}", [primary_tool, fb.provider])
        agent_fallback.record_fallback_event(
            con, primary_tool, fb.provider, fb.reason or "preflight",
            scope="chat", extra={"conversation_id": ident, "turn_id": turn},
        )
    con.commit()
    return turn


def _retry_chat_fallback(con, row) -> tuple[bool, str | None]:
    """On rate-limit failure, cooldown failed provider and retry the turn once on the next provider."""
    is_rl, rl_code, reset_dt = agent_fallback.detect_rate_limit_handle(row["handle"])
    if not is_rl:
        return False, None
    ident = row["conversation_id"]
    conv_row = con.execute("SELECT * FROM chat_conversations WHERE id=?", (ident,)).fetchone()
    if not conv_row:
        return False, None
    c = dict(conv_row)
    failed_tool = R.settings_of(row["handle"]).get("agent") or c.get("tool") or _resolve_chat_agent(None)["tool"]
    agent_fallback.set_cooldown(con, failed_tool, until=reset_dt, reason=rl_code or "rate_limit")
    tried_key = f"chat_fallback_tried:{row['id']}"
    tried = list(meta_get(con, tried_key) or [])
    if failed_tool not in tried:
        tried.append(failed_tool)
    fb = agent_fallback.select_provider(
        con, failed_tool, exclude=set(tried), force_switch=True, reason=rl_code or "rate_limit"
    )
    if fb.switched and fb.provider:
        try:
            p = _focus(_project(_owner(c, _layout())), c["repo"])
        except SystemExit:
            return False, None
        if not p["repo"] or not p["path_ok"]:
            return False, None
        user_row = con.execute(
            "SELECT id, text, attachments FROM chat_messages WHERE conversation_id=? AND role='user' AND id < ? ORDER BY id DESC LIMIT 1",
            (ident, row["id"]),
        ).fetchone()
        if not user_row:
            return False, None
        atts = json.loads(user_row["attachments"] or "[]")
        msg = with_files(user_row["text"] or "", ident, atts)
        switch_handoff = _provider_handoff_context(con, ident, failed_tool, fb.provider, before_id=user_row["id"])
        if switch_handoff:
            msg = f"{switch_handoff}\n\nCurrent user message:\n{msg}"
        images = [str(_dir(ident).resolve() / a["file"]) for a in atts if a["type"] in IMAGES]
        dirs = [r["path"] for r in p["repos"][1:] if r["path_ok"]]
        # Claim this failed handle atomically so concurrent _finalize callers cannot launch duplicate retries.
        claimed = con.execute(
            "UPDATE chat_messages SET handle=NULL WHERE id=? AND text IS NULL AND handle=?",
            (row["id"], row["handle"]),
        )
        if not claimed.rowcount:
            return True, None
        con.commit()
        is_main = bool(c.get("is_main"))
        mem_content: str | None = None
        if is_main:
            mem_row = con.execute("SELECT content FROM project_memory WHERE project_id=?", (p["id"],)).fetchone()
            mem_content = mem_row["content"] if mem_row else ""
        try:
            new_handle = R.launch(
                p["path"], prompt(p, msg, memory=mem_content, include_search_hint=is_main), f"chat-{p['id']}-{ident}",
                agent={"tool": fb.provider}, resume=None, split_stderr=True,
                images=images, add_dirs=dirs, role="chat", chat_turn=(ident, row["id"]),
                repo=p["repo"], stream_events=True,
            )
        except Exception:  # noqa: BLE001
            con.execute("UPDATE chat_messages SET handle=? WHERE id=? AND text IS NULL AND handle IS NULL",
                        (row["handle"], row["id"]))
            return False, None
        tried.append(fb.provider)
        meta_set(con, tried_key, tried)
        con.execute("UPDATE chat_messages SET handle=? WHERE id=? AND text IS NULL AND handle IS NULL",
                    (new_handle, row["id"]))
        con.execute("UPDATE chat_conversations SET session=NULL, tool=?, repo=?, project_id=? WHERE id=?",
                    (fb.provider, p["repo"], p["id"], ident))
        agent_fallback.record_fallback_event(
            con, failed_tool, fb.provider, rl_code or "rate_limit",
            scope="chat_retry", extra={"conversation_id": ident, "turn_id": row["id"]},
        )
        return True, None
    con.execute("DELETE FROM meta WHERE k=?", (tried_key,))
    if fb.exhausted:
        reset_note = f" (가장 빠른 복귀 시각: {fb.earliest_reset})" if fb.earliest_reset else ""
        return False, f"(모든 에이전트 제공사가 한도에 도달했어요{reset_note})"
    return False, None


def _finalize(con, row) -> None:
    """Fills in a finished turn's reply and binds the agent session to the conversation."""
    if row["role"] == "compaction":
        _finalize_compaction(con, row)
        return
    if not row["handle"]:
        return  # launch still in progress (send() sets the handle right after)
    alive, code = R.agent_state(row["handle"])
    if alive:
        return
    reply = R.last_message(row["handle"], REPLY_LIMIT)
    failed = code != 0
    if not reply and not failed:
        # The agent may have attached its entire reply after the poll fetched this row.
        files = con.execute("SELECT attachments FROM chat_messages WHERE id=?", (row["id"],)).fetchone()
        failed = not (files and json.loads(files["attachments"] or "[]"))
    exhausted_msg: str | None = None
    if failed and not was_stopped(row["handle"]) and agent_fallback.is_enabled():
        retried, exhausted_msg = _retry_chat_fallback(con, row)
        if retried:
            return
    if exhausted_msg:
        err = _tail(row["handle"], 1500).strip()
        reply = f"{exhausted_msg}\n\n```\n{err}\n```" if err else exhausted_msg
    elif not reply and failed:
        if was_stopped(row["handle"]):
            reply = "(중단했어요)"
        else:
            reply = f"(답을 받지 못했어요: exit {code})"
            err = _tail(row["handle"], 1500).strip()
            if err:
                reply += f"\n\n```\n{err}\n```"
    _, end = R.window(row["handle"])
    finished_at = _finished_at(end)
    usage = R.turn_usage(row["handle"], end)
    agent, sid = R.session(row["handle"])
    finished = con.execute(f"""UPDATE chat_messages SET text=?, failed=?, finished_at=?, claude_session_id=?, {_USAGE_UPDATE}
                               WHERE id=? AND text IS NULL""",
                           (reply, int(failed), finished_at, sid if agent == "claude" else None, *usage, row["id"]))
    if not finished.rowcount:  # a dashboard request or the tick may have finalized the same turn
        return
    con.execute("DELETE FROM meta WHERE k=?", (f"chat_fallback_tried:{row['id']}",))
    if sid and not failed:
        con.execute("UPDATE chat_conversations SET session=? WHERE id=?", (sid, row["conversation_id"]))
    con.execute("UPDATE chat_conversations SET updated_at=? WHERE id=?", (finished_at, row["conversation_id"]))


def _finalize_compaction(con, row) -> None:
    alive, code = R.agent_state(row["handle"])
    if alive:
        if datetime.fromisoformat(now()) - datetime.fromisoformat(row["ts"]) < COMPACT_TIMEOUT:
            return
        R.stop(row["handle"])
    raw_summary = R.compacted_summary(row["handle"], COMPACT_RAW_LIMIT) if code == 0 else ""
    handoff, updated_memory = parse_compaction_summary(raw_summary) if raw_summary else ("", None)
    usage = R.compacted_usage(row["handle"])
    _, end = R.window(row["handle"])
    finished_at = _finished_at(end)
    done = con.execute(f"""UPDATE chat_messages SET text=?, failed=?, finished_at=?, {_USAGE_UPDATE}
                           WHERE id=? AND text IS NULL""", (handoff, int(not handoff), finished_at, *usage, row["id"]))
    if done.rowcount and handoff:
        con.execute("UPDATE chat_conversations SET session=NULL WHERE id=?", (row["conversation_id"],))
        if updated_memory is not None:
            conv = con.execute(
                "SELECT project_id, COALESCE(is_main, 0) AS is_main FROM chat_conversations WHERE id=?",
                (row["conversation_id"],),
            ).fetchone()
            pid = (conv["project_id"] or "").strip() if conv else ""
            if conv and bool(conv["is_main"]) and pid and pid != UNSORTED:
                compaction_started = row["ts"] or finished_at
                con.execute(
                    """INSERT INTO project_memory(project_id, content, updated_at, updated_by)
                       VALUES(?, ?, ?, ?)
                       ON CONFLICT(project_id) DO UPDATE SET
                         content=excluded.content,
                         updated_at=excluded.updated_at,
                         updated_by=excluded.updated_by
                       WHERE project_memory.updated_at <= ?""",
                    (pid, updated_memory, finished_at, "compaction", compaction_started),
                )


def _finished_at(end: float | None) -> str:
    return datetime.fromtimestamp(end, timezone.utc).isoformat(timespec="seconds") if end is not None else now()


def _runner_claude_session(handle: str | None) -> str | None:
    """Stopped and older failed turns may only have a session ID in the runner metadata."""
    tool, session = R.session(handle)
    return session if tool == "claude" else None


def _compact_thresholds() -> tuple[timedelta, int]:
    chat_cfg = settings().get("chat")
    idle_min = chat_cfg.get("compact_idle_min") if isinstance(chat_cfg, dict) else None
    min_tokens = chat_cfg.get("compact_min_tokens") if isinstance(chat_cfg, dict) else None
    idle = (
        timedelta(minutes=idle_min)
        if isinstance(idle_min, int) and not isinstance(idle_min, bool) and idle_min > 0
        else COMPACT_IDLE
    )
    tokens = (
        min_tokens
        if isinstance(min_tokens, int) and not isinstance(min_tokens, bool) and min_tokens > 0
        else COMPACT_MIN_TOKENS
    )
    return idle, tokens


# A later measured failure in the same session takes precedence over the last successful turn.
_COMPACTION_DUE = """SELECT c.id, c.repo, c.project_id, COALESCE(c.is_main, 0) AS is_main, c.session,
    baseline.context_tokens AS before_context_tokens
    FROM chat_conversations c JOIN chat_messages baseline ON baseline.id=(
        SELECT m.id FROM chat_messages m WHERE m.conversation_id=c.id AND m.role='assistant'
          AND (m.failed=0 OR (m.failed=1 AND m.context_tokens IS NOT NULL
               AND COALESCE(m.claude_session_id, runner_claude_session(m.handle))=c.session))
        ORDER BY m.id DESC LIMIT 1)
    WHERE c.tool='claude' AND c.session IS NOT NULL AND datetime(c.updated_at) <= datetime(?)
    AND baseline.context_tokens >= ?
    AND NOT EXISTS (SELECT 1 FROM chat_messages m WHERE m.conversation_id=c.id AND m.text IS NULL)
    AND (SELECT m.role FROM chat_messages m WHERE m.conversation_id=c.id ORDER BY m.id DESC LIMIT 1)='assistant'"""

# Non-Claude idle sessions that exceed the context token threshold reset cleanly without a /compact hook.
_AUTO_RESET_DUE = """SELECT c.id, baseline.context_tokens AS before_context_tokens
    FROM chat_conversations c JOIN chat_messages baseline ON baseline.id=(
        SELECT m.id FROM chat_messages m WHERE m.conversation_id=c.id AND m.role='assistant'
          AND (m.failed=0 OR (m.failed=1 AND m.context_tokens IS NOT NULL))
        ORDER BY m.id DESC LIMIT 1)
    WHERE c.tool IS NOT NULL AND c.tool != 'claude' AND c.session IS NOT NULL
    AND datetime(c.updated_at) <= datetime(?)
    AND baseline.context_tokens >= ?
    AND NOT EXISTS (SELECT 1 FROM chat_messages m WHERE m.conversation_id=c.id AND m.text IS NULL)
    AND (SELECT m.role FROM chat_messages m WHERE m.conversation_id=c.id ORDER BY m.id DESC LIMIT 1)='assistant'"""


def compact_idle(con) -> None:
    """Start summaries in the background for idle Claude sessions and auto-reset idle non-Claude sessions
    whose context tokens exceed the configured threshold."""
    _finalize_all(con)
    idle_delta, min_tokens = _compact_thresholds()
    cutoff = (datetime.fromisoformat(now()) - idle_delta).isoformat()
    due = (cutoff, min_tokens)
    reset_candidates = con.execute(_AUTO_RESET_DUE + " ORDER BY c.updated_at DESC", due).fetchall()
    for candidate in reset_candidates:
        con.execute("BEGIN IMMEDIATE")
        with con:
            c = con.execute(_AUTO_RESET_DUE + " AND c.id=?", (*due, candidate["id"])).fetchone()
            if not c:
                continue
            ts = now()
            con.execute("UPDATE chat_conversations SET session=NULL WHERE id=?", (c["id"],))
            con.execute(
                """INSERT INTO chat_messages(conversation_id, role, text, ts, finished_at, before_context_tokens)
                   VALUES(?, 'reset', ?, ?, ?, ?)""",
                (c["id"], AUTO_RESET_TEXT, ts, ts, c["before_context_tokens"]),
            )
    active = con.execute("SELECT COUNT(*) FROM chat_messages WHERE role='compaction' AND text IS NULL").fetchone()[0]
    slots = COMPACT_LIMIT - active
    if slots <= 0:
        return
    con.create_function("runner_claude_session", 1, _runner_claude_session)
    candidates = con.execute(_COMPACTION_DUE + " ORDER BY c.updated_at DESC", due).fetchall()
    if not candidates:
        return
    repos = project_map()["repos"]
    for candidate in candidates:
        con.execute("BEGIN IMMEDIATE")
        with con:
            c = con.execute(_COMPACTION_DUE + " AND c.id=?", (*due, candidate["id"])).fetchone()
            if not c:
                continue
            path = os.path.expanduser((repos.get(c["repo"]) or {}).get("path") or "")
            if not os.path.isdir(path):
                continue
            last = con.execute("""SELECT handle FROM chat_messages WHERE conversation_id=?
                                  AND role='assistant' AND failed=0 ORDER BY id DESC LIMIT 1""", (c["id"],)).fetchone()
            prior = R.settings_of(last["handle"]) if last else {}
            before = c["before_context_tokens"]
            existing_mem = ""
            if bool(c["is_main"]) and c["project_id"] and c["project_id"] != UNSORTED:
                mem_row = con.execute(
                    "SELECT content FROM project_memory WHERE project_id=?",
                    (c["project_id"],),
                ).fetchone()
                if mem_row:
                    existing_mem = mem_row["content"] or ""
            agent = {"tool": "claude", "model": prior.get("model"), "effort": prior.get("effort"),
                     "ultracode": prior.get("ultracode")}
            tag = f"chat-compact-{c['id']}"
            try:
                handle = R.launch(path, _compact_prompt(existing_mem), tag, agent=agent, resume=c["session"],
                                  split_stderr=True, role="chat", compact=True)
            except OSError as e:
                print(f"{tag}: could not start summarization: {e}", flush=True)
                con.execute("""INSERT INTO chat_messages(conversation_id,role,ts,text,failed,finished_at,before_context_tokens)
                               VALUES(?,'compaction',?,'',1,?,?)""", (c["id"], now(), now(), before))
                continue
            con.execute("""INSERT INTO chat_messages(conversation_id,role,ts,handle,before_context_tokens)
                           VALUES(?,'compaction',?,?,?)""", (c["id"], now(), handle, before))
            slots -= 1
        if not slots:
            break


def compaction_report(days: int | None) -> list[dict]:
    con = db()
    try:
        _finalize_all(con)
        cutoff = (datetime.fromisoformat(now()) - timedelta(days=days)).isoformat() if days else ""
        # A successful handoff reply establishes the session that future turns can resume.
        rows = con.execute("""WITH attempts AS (
                                SELECT m.*, (SELECT a.claude_session_id FROM chat_messages a
                                             WHERE m.failed=0 AND a.conversation_id=m.conversation_id
                                               AND a.id>m.id AND a.compaction_id=m.id AND a.role='assistant'
                                               AND a.failed=0 AND a.text IS NOT NULL AND a.claude_session_id IS NOT NULL
                                             ORDER BY a.id LIMIT 1) AS handoff_session
                                FROM chat_messages m
                                WHERE m.role='compaction' AND m.finished_at >= ? AND m.text IS NOT NULL
                              ), followups AS (
                                SELECT a.compaction_id, MIN(CASE WHEN a.failed=0 OR a.context_tokens IS NOT NULL
                                                                THEN a.id END) AS first_id, COUNT(*) AS turns,
                                       COUNT(a.context_tokens) AS measured, SUM(a.context_tokens) AS context_sum
                                FROM attempts m JOIN chat_messages a ON a.conversation_id=m.conversation_id
                                  AND a.id>m.id AND a.compaction_id=m.id AND a.role='assistant'
                                  AND a.claude_session_id=m.handoff_session AND a.text IS NOT NULL
                                GROUP BY a.compaction_id
                              )
                              SELECT m.id, c.title, m.finished_at, m.failed, m.before_context_tokens,
                                     first.context_tokens AS first_context_tokens,
                                     m.input_tokens + m.cache_read_input_tokens + m.cache_creation_input_tokens
                                       + m.output_tokens AS cost_tokens,
                                     COALESCE(f.turns, 0) AS turns, COALESCE(f.measured, 0) AS measured,
                                     m.before_context_tokens * f.measured - f.context_sum AS gross_tokens,
                                     f.turns IS NOT NULL AS continued
                              FROM attempts m JOIN chat_conversations c ON c.id=m.conversation_id
                              LEFT JOIN followups f ON f.compaction_id=m.id
                              LEFT JOIN chat_messages first ON first.id=f.first_id
                              ORDER BY m.finished_at DESC, m.id DESC""", (cutoff,)).fetchall()
    finally:
        _close_if_worker(con)
    report = []
    for row in rows:
        item = dict(row)
        gross = item.pop("gross_tokens")
        cost = item["cost_tokens"]
        before, first = item["before_context_tokens"], item["first_context_tokens"]
        item["first_savings_tokens"] = before - first if before is not None and first is not None else None
        item["failed"] = bool(item["failed"])
        item["continued"] = bool(item["continued"])
        if item["failed"] or not item["continued"]:
            gross = 0
        item["net_savings_tokens"] = gross - cost if gross is not None and cost is not None else None
        report.append(item)
    return report


def compaction_metrics(days: int | None) -> dict:
    """Return compaction rows along with session reset counts and /btw fork vs lightweight token metrics."""
    _finalize_all_btw()
    rows = compaction_report(days)
    con = db()
    try:
        cutoff = (datetime.fromisoformat(now()) - timedelta(days=days)).isoformat() if days else ""
        reset_row = con.execute(
            """SELECT COUNT(*) AS total,
                      SUM(CASE WHEN text = ? THEN 1 ELSE 0 END) AS auto_count,
                      SUM(CASE WHEN COALESCE(text, '') != ? THEN 1 ELSE 0 END) AS manual_count,
                      AVG(before_context_tokens) AS avg_before
               FROM chat_messages
               WHERE role = 'reset' AND COALESCE(finished_at, ts) >= ?""",
            (AUTO_RESET_TEXT, AUTO_RESET_TEXT, cutoff),
        ).fetchone()
        btw_row = con.execute(
            """SELECT COUNT(*) AS total,
                      SUM(CASE WHEN mode = 'fork' THEN 1 ELSE 0 END) AS fork_count,
                      SUM(CASE WHEN mode = 'lightweight' THEN 1 ELSE 0 END) AS lightweight_count,
                      SUM(CASE WHEN failed != 0 THEN 1 ELSE 0 END) AS failed_count,
                      SUM(CASE WHEN input_tokens IS NOT NULL THEN 1 ELSE 0 END) AS measured,
                      SUM(input_tokens + cache_read_input_tokens + cache_creation_input_tokens + output_tokens) AS total_tokens,
                      SUM(CASE WHEN mode = 'fork'
                               THEN input_tokens + cache_read_input_tokens + cache_creation_input_tokens + output_tokens END) AS fork_tokens,
                      SUM(CASE WHEN mode = 'lightweight'
                               THEN input_tokens + cache_read_input_tokens + cache_creation_input_tokens + output_tokens END) AS lightweight_tokens,
                      SUM(cache_read_input_tokens) AS cache_read_tokens,
                      SUM(CASE WHEN mode = 'fork' THEN cache_read_input_tokens END) AS fork_cache_read_tokens,
                      SUM(CASE WHEN mode = 'lightweight' THEN cache_read_input_tokens END) AS lightweight_cache_read_tokens,
                      SUM(input_tokens + cache_creation_input_tokens + output_tokens) AS non_cache_tokens,
                      SUM(CASE WHEN mode = 'fork'
                               THEN input_tokens + cache_creation_input_tokens + output_tokens END) AS fork_non_cache_tokens,
                      SUM(CASE WHEN mode = 'lightweight'
                               THEN input_tokens + cache_creation_input_tokens + output_tokens END) AS lightweight_non_cache_tokens
               FROM chat_btw_metrics
               WHERE finished_at >= ?""",
            (cutoff,),
        ).fetchone()
    finally:
        _close_if_worker(con)
    resets = {
        "total": int(reset_row["total"] or 0),
        "manual": int(reset_row["manual_count"] or 0),
        "auto": int(reset_row["auto_count"] or 0),
        "avg_before_context_tokens": (
            round(reset_row["avg_before"]) if reset_row["avg_before"] is not None else None
        ),
    }
    btw_total = int(btw_row["total"] or 0)
    btw_fork = int(btw_row["fork_count"] or 0)
    btw_light = int(btw_row["lightweight_count"] or 0)
    btw = {
        "total": btw_total,
        "fork": btw_fork,
        "lightweight": btw_light,
        "failed": int(btw_row["failed_count"] or 0),
        "fork_ratio": round(btw_fork / btw_total, 4) if btw_total > 0 else None,
        "lightweight_ratio": round(btw_light / btw_total, 4) if btw_total > 0 else None,
        "measured": int(btw_row["measured"] or 0),
        "total_tokens": int(btw_row["total_tokens"]) if btw_row["total_tokens"] is not None else None,
        "fork_tokens": int(btw_row["fork_tokens"]) if btw_row["fork_tokens"] is not None else None,
        "lightweight_tokens": (
            int(btw_row["lightweight_tokens"]) if btw_row["lightweight_tokens"] is not None else None
        ),
        "cache_read_tokens": (
            int(btw_row["cache_read_tokens"]) if btw_row["cache_read_tokens"] is not None else None
        ),
        "fork_cache_read_tokens": (
            int(btw_row["fork_cache_read_tokens"]) if btw_row["fork_cache_read_tokens"] is not None else None
        ),
        "lightweight_cache_read_tokens": (
            int(btw_row["lightweight_cache_read_tokens"])
            if btw_row["lightweight_cache_read_tokens"] is not None
            else None
        ),
        "non_cache_tokens": (
            int(btw_row["non_cache_tokens"]) if btw_row["non_cache_tokens"] is not None else None
        ),
        "fork_non_cache_tokens": (
            int(btw_row["fork_non_cache_tokens"]) if btw_row["fork_non_cache_tokens"] is not None else None
        ),
        "lightweight_non_cache_tokens": (
            int(btw_row["lightweight_non_cache_tokens"])
            if btw_row["lightweight_non_cache_tokens"] is not None
            else None
        ),
    }
    return {"rows": rows, "resets": resets, "btw": btw}


def _finalize_ids(con, ids: list[str]) -> None:
    rows = con.execute(f"""SELECT * FROM chat_messages WHERE conversation_id IN ({",".join("?" * len(ids))})
                           AND role IN ('assistant', 'compaction') AND text IS NULL""", ids).fetchall()
    for r in rows:
        _finalize(con, r)
    if rows:
        con.commit()


def _tail(handle: str, n: int = 4000) -> str:
    """The end of a running turn's stderr (codex prints its steps there; claude -p prints only at the end)."""
    _, log = R._parts(handle)
    try:
        err = f"{log}.err"
        size = os.path.getsize(err)
        with open(err, "rb") as f:
            f.seek(max(0, size - n))
            return f.read().decode(errors="replace")
    except (OSError, TypeError):
        return ""


def _close_if_worker(con) -> None:
    if db is _CORE_DB and threading.current_thread() is not threading.main_thread():
        con.close()


def _serialize_message(ident: str, row: dict) -> dict:
    m = dict(row)
    if m["role"] == "compaction" and m["text"] is not None:
        m["text"] = "대화가 압축됐어요"
    handle = m.pop("handle", None)
    m["agent"] = R.settings_of(handle).get("agent") if m["role"] == "assistant" else None
    m["failed"] = bool(m["failed"])
    serialized = []
    for a in json.loads(m["attachments"] or "[]"):
        raw_type = a.get("type") or ""
        mime = raw_type if raw_type and raw_type != "application/octet-stream" else _mime_type(a["name"])
        serialized.append({"name": a["name"], "size": a["size"], "type": mime, "image": mime in IMAGES,
                           "url": f"/api/chat/file?id={ident}&name={quote(a['file'])}"})
    m["attachments"] = serialized
    return m


def turn_progress(handle: str | None) -> dict:
    return R.stream_snapshot(handle)


def turn_state(ident: str, turn_id: int | None = None, *, finalize: bool = True) -> dict:
    """Inspect a conversation's running or specified turn for SSE streaming."""
    con = db()
    try:
        _conv(con, ident)
        if finalize:
            _finalize_ids(con, [ident])
        cols = "id, role, text, ts, handle, failed, finished_at, attachments"
        if turn_id is not None:
            row = con.execute(
                f"SELECT {cols} FROM chat_messages WHERE conversation_id=? AND id=? AND role IN ('assistant', 'compaction')",
                (ident, turn_id),
            ).fetchone()
            if not row:
                raise SystemExit("없는 메시지예요")
        else:
            row = con.execute(
                f"SELECT {cols} FROM chat_messages WHERE conversation_id=? "
                "AND role IN ('assistant', 'compaction') AND text IS NULL ORDER BY id DESC LIMIT 1",
                (ident,),
            ).fetchone()
            if row is None:
                row = con.execute(
                    f"SELECT {cols} FROM chat_messages WHERE conversation_id=? "
                    "AND role IN ('assistant', 'compaction') ORDER BY id DESC LIMIT 1",
                    (ident,),
                ).fetchone()
        if row is None:
            return {
                "conversation_id": ident, "turn": None, "role": None, "handle": None, "agent": None,
                "since": None, "running": False, "status": "idle", "failed": False, "message": None,
            }
        r = dict(row)
        handle = r["handle"]
        running = r["text"] is None
        failed = bool(r["failed"])
        agent = R.settings_of(handle).get("agent") if r["role"] == "assistant" and handle else None
        if running:
            status = "running"
            message = None
        else:
            if turn_id is None:
                status = "idle"
            elif was_stopped(handle):
                status = "stopped"
            elif failed:
                status = "failed"
            else:
                status = "completed"
            message = None if (r["role"] == "compaction" and failed) else _serialize_message(ident, r)
        return {
            "conversation_id": ident,
            "turn": r["id"],
            "role": r["role"],
            "handle": handle,
            "agent": agent,
            "since": r["ts"],
            "running": running,
            "status": status,
            "failed": failed,
            "message": message,
        }
    finally:
        _close_if_worker(con)


def messages(ident: str, *, limit: int | None = None, before: int | None = None) -> dict:
    if limit is not None and (isinstance(limit, bool) or not isinstance(limit, int) or limit < 1):
        raise ValueError("limit은 1 이상의 정수여야 해요")
    if before is not None and (isinstance(before, bool) or not isinstance(before, int) or before < 1):
        raise ValueError("before는 1 이상의 정수여야 해요")
    con = db()
    _conv(con, ident)
    _finalize_ids(con, [ident])
    c = _serialize_conversation(_conv(con, ident))

    effective_limit: int | None = None
    if limit is not None:
        effective_limit = min(limit, MESSAGES_MAX_LIMIT)
    elif before is not None:
        effective_limit = MESSAGES_DEFAULT_LIMIT

    has_more = False
    if effective_limit is None:
        raw_rows = con.execute(
            "SELECT id, role, text, ts, handle, failed, finished_at, attachments FROM chat_messages "
            "WHERE conversation_id=? AND (role!='compaction' OR failed=0) ORDER BY id",
            (ident,),
        ).fetchall()
    else:
        if before is not None:
            fetched = con.execute(
                "SELECT id, role, text, ts, handle, failed, finished_at, attachments FROM chat_messages "
                "WHERE conversation_id=? AND (role!='compaction' OR failed=0) AND id < ? "
                "ORDER BY id DESC LIMIT ?",
                (ident, before, effective_limit + 1),
            ).fetchall()
        else:
            fetched = con.execute(
                "SELECT id, role, text, ts, handle, failed, finished_at, attachments FROM chat_messages "
                "WHERE conversation_id=? AND (role!='compaction' OR failed=0) "
                "ORDER BY id DESC LIMIT ?",
                (ident, effective_limit + 1),
            ).fetchall()
        if len(fetched) > effective_limit:
            has_more = True
            fetched = fetched[:effective_limit]
        raw_rows = list(reversed(fetched))

    rows = []
    busy = None
    for raw in raw_rows:
        r = dict(raw)
        handle = r["handle"]
        m = _serialize_message(ident, r)
        if m["text"] is None:
            progress = (
                turn_progress(handle)
                if m["role"] == "assistant" and handle
                else {"text": "", "tools": [], "log": ""}
            )
            busy = {"since": m["ts"], "turn": m["id"], **progress}
        rows.append(m)

    if busy is None and effective_limit is not None:
        running_raw = con.execute(
            "SELECT id, role, text, ts, handle, failed, finished_at, attachments FROM chat_messages "
            "WHERE conversation_id=? AND text IS NULL AND (role!='compaction' OR failed=0) "
            "ORDER BY id DESC LIMIT 1",
            (ident,),
        ).fetchone()
        if running_raw is not None:
            rr = dict(running_raw)
            handle = rr["handle"]
            progress = (
                turn_progress(handle)
                if rr["role"] == "assistant" and handle
                else {"text": "", "tools": [], "log": ""}
            )
            busy = {"since": rr["ts"], "turn": rr["id"], **progress}

    next_before = rows[0]["id"] if (has_more and rows) else None
    return {
        "conversation": c,
        "messages": rows,
        "busy": busy,
        "has_more": has_more,
        "next_before": next_before,
    }


def _parse_iso_utc(raw: str | None) -> datetime | None:
    if not raw or not isinstance(raw, str):
        return None
    try:
        dt = datetime.fromisoformat(raw.replace("Z", "+00:00"))
    except ValueError:
        return None
    return dt.replace(tzinfo=timezone.utc) if dt.tzinfo is None else dt.astimezone(timezone.utc)


def _truncate_context_text(text: str, limit: int = BTW_CONTEXT_MSG_MAX_CHARS) -> str:
    cleaned = (text or "").strip()
    if len(cleaned) <= limit:
        return cleaned
    return cleaned[: max(0, limit - 1)].rstrip() + "…"


def _btw_thread_or_error(thread_id: str | None) -> dict:
    if not isinstance(thread_id, str) or not re.fullmatch(r"btw[0-9a-f]{16}", thread_id):
        raise SystemExit("없는 임시 대화예요")
    thread = _BTW_THREADS.get(thread_id)
    if thread is None:
        raise SystemExit("없는 임시 대화예요")
    return thread


def _record_btw_metrics(rows: list[tuple]) -> None:
    if not rows:
        return
    con = db()
    try:
        with con:
            con.executemany(
                """INSERT INTO chat_btw_metrics(
                     project_id, thread_id, mode, reason, tool, failed, finished_at,
                     input_tokens, cache_read_input_tokens, cache_creation_input_tokens,
                     output_tokens, context_tokens
                   ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)""",
                rows,
            )
    except sqlite3.Error:
        pass
    finally:
        _close_if_worker(con)


def _finalize_btw_thread(thread: dict) -> list[tuple]:
    metrics: list[tuple] = []
    for msg in thread["messages"]:
        if msg["role"] != "assistant" or msg["text"] is not None:
            continue
        handle = msg.get("handle")
        if not handle:
            continue
        alive, code = R.agent_state(handle)
        if alive:
            continue
        reply = R.last_message(handle, REPLY_LIMIT)
        failed = code != 0
        if not reply and not failed:
            failed = True
        if not reply and failed:
            if was_stopped(handle):
                reply = "(중단했어요)"
            else:
                reply = f"(답을 받지 못했어요: exit {code})"
                err = _tail(handle, 1500).strip()
                if err:
                    reply += f"\n\n```\n{err}\n```"
        _, end = R.window(handle)
        finished_at = _finished_at(end)
        usage = R.turn_usage(handle, end)
        _, sid = R.session(handle)
        msg["text"] = reply
        msg["failed"] = int(failed)
        msg["finished_at"] = finished_at
        if not msg.get("metric_recorded"):
            msg["metric_recorded"] = True
            turn_mode = msg.get("turn_mode") or thread["mode"]
            if turn_mode not in ("fork", "lightweight"):
                turn_mode = "lightweight"
            metrics.append(
                (
                    thread["project_id"],
                    thread["id"],
                    turn_mode,
                    msg.get("turn_reason") or thread.get("reason"),
                    msg.get("turn_tool") or thread.get("tool"),
                    int(failed),
                    finished_at,
                    *usage,
                )
            )
        if sid and not failed:
            thread["session"] = sid
        thread["updated_at"] = finished_at
        thread["updated_at_ts"] = end if end is not None else active_clock().time()
    return metrics


def _finalize_all_btw() -> None:
    metrics: list[tuple] = []
    with _BTW_LOCK:
        for thread in list(_BTW_THREADS.values()):
            metrics.extend(_finalize_btw_thread(thread))
    _record_btw_metrics(metrics)


def cleanup_expired_btw_threads() -> int:
    """Remove idle ephemeral /btw threads older than BTW_TTL and delete their uploaded files."""
    now_ts = active_clock().time()
    ttl_s = BTW_TTL.total_seconds()
    removed_ids: list[str] = []
    metrics: list[tuple] = []
    with _BTW_LOCK:
        for tid, thread in list(_BTW_THREADS.items()):
            metrics.extend(_finalize_btw_thread(thread))
            has_running = any(m["role"] == "assistant" and m["text"] is None for m in thread["messages"])
            if not has_running and (now_ts - thread["updated_at_ts"]) >= ttl_s:
                _BTW_THREADS.pop(tid, None)
                removed_ids.append(tid)
    _record_btw_metrics(metrics)
    for tid in removed_ids:
        shutil.rmtree(_dir(tid), ignore_errors=True)
    return len(removed_ids)


def _evaluate_btw_strategy(con, p: dict, tool: str) -> tuple[str, str, dict | None]:
    """Decide whether a new /btw thread can safely fork a warm Claude main session or must use lightweight fallback."""
    row = con.execute(
        "SELECT id, repo, session, tool, updated_at FROM chat_conversations WHERE project_id=? AND is_main=1 LIMIT 1",
        (p["id"],),
    ).fetchone()
    main_conv = dict(row) if row is not None else None
    if tool != "claude":
        return "lightweight", "non_claude", main_conv
    if (
        main_conv is None
        or not main_conv.get("session")
        or main_conv.get("tool") != "claude"
        or main_conv.get("repo") != p["repo"]
    ):
        return "lightweight", "no_main_session", main_conv
    busy = con.execute(
        "SELECT 1 FROM chat_messages WHERE conversation_id=? AND text IS NULL LIMIT 1",
        (main_conv["id"],),
    ).fetchone()
    if busy is not None:
        return "lightweight", "main_busy", main_conv
    last_msg = con.execute(
        """SELECT finished_at, ts, failed, claude_session_id
           FROM chat_messages
           WHERE conversation_id=? AND role='assistant' AND text IS NOT NULL
           ORDER BY id DESC LIMIT 1""",
        (main_conv["id"],),
    ).fetchone()
    if last_msg is None or last_msg["failed"]:
        return "lightweight", "cache_cold", main_conv
    if last_msg["claude_session_id"] and last_msg["claude_session_id"] != main_conv["session"]:
        return "lightweight", "cache_cold", main_conv
    finished_dt = _parse_iso_utc(last_msg["finished_at"] or last_msg["ts"])
    now_dt = _parse_iso_utc(now())
    if finished_dt is None or now_dt is None or (now_dt - finished_dt) > BTW_CACHE_WARM_WINDOW:
        return "lightweight", "cache_cold", main_conv
    return "fork", "warm_claude_cache", main_conv


def _recent_main_messages(con, main_id: str) -> list[dict]:
    limit = BTW_RECENT_TURNS * 2
    rows = con.execute(
        """SELECT role, text FROM chat_messages
           WHERE conversation_id=? AND role IN ('user', 'assistant')
             AND text IS NOT NULL AND failed=0
           ORDER BY id DESC LIMIT ?""",
        (main_id, limit),
    ).fetchall()
    return [dict(r) for r in reversed(rows)]


def _btw_fork_prompt(text: str) -> str:
    return (
        "[Side Question (/btw)]\n"
        "This is an ephemeral side-panel question forked from the main chat. "
        "Answer concisely in Korean unless the user writes in another language. "
        "Keep the workspace read-only.\n\n"
        f"{text}"
    )


def _btw_lightweight_prompt(
    p: dict,
    memory: str,
    recent_msgs: list[dict],
    prior_btw_msgs: list[dict],
    text: str,
) -> str:
    owner = settings().get("owner_name", "the user")
    sections = [
        (
            f"You are answering an ephemeral /btw side-panel question for project {p['name']} "
            f"(main repo {p['repo']}, checkout {p['path']}).\n"
            f"Keep the workspace read-only (never edit files, switch branches, commit, or push). "
            f"Answer {owner} concisely in Korean unless they write in another language."
        )
    ]
    if memory.strip():
        sections.append(f"## Project Memory\n{memory.strip()}")
    if recent_msgs:
        lines = []
        for m in recent_msgs:
            label = "User" if m["role"] == "user" else "Assistant"
            lines.append(f"- {label}: {_truncate_context_text(m['text'])}")
        sections.append("## Recent Main Chat Turns\n" + "\n".join(lines))
    if prior_btw_msgs:
        lines = []
        for m in prior_btw_msgs:
            label = "User" if m["role"] == "user" else "Assistant"
            lines.append(f"- {label}: {_truncate_context_text(m['text'])}")
        sections.append("## Previous /btw Turns\n" + "\n".join(lines))
    sections.append(f"## Current /btw Question\n{text}")
    return "\n\n".join(sections)


def btw_send(
    project: str | None,
    text: str,
    *,
    thread_id: str | None = None,
    files: list | None = None,
) -> dict:
    """Start or continue an ephemeral /btw side thread without blocking or mutating the main chat."""
    cleanup_expired_btw_threads()
    text = (text or "").strip()
    if (not text and not files) or len(text) > MAX_TEXT:
        raise SystemExit(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")
    prepared = _prepare_files(files or [])

    pre_metrics: list[tuple] = []
    try:
        with _BTW_LOCK:
            existing = _btw_thread_or_error(thread_id) if thread_id else None
            if existing is not None:
                pre_metrics.extend(_finalize_btw_thread(existing))
                if project and project != existing["project_id"]:
                    raise SystemExit("다른 프로젝트의 임시 대화예요")
                if any(m["role"] == "assistant" and m["text"] is None for m in existing["messages"]):
                    raise SystemExit("이전 답을 기다리는 중이에요")
                target_project = existing["project_id"]
                preferred_repo = existing["repo"]
            else:
                if not project:
                    raise SystemExit("project 파라미터가 필요해요")
                target_project = project
                preferred_repo = None
    finally:
        _record_btw_metrics(pre_metrics)

    p_base = _project(target_project)
    con = db()
    try:
        main_row = con.execute(
            "SELECT repo, agent_json FROM chat_conversations WHERE project_id=? AND is_main=1 LIMIT 1",
            (p_base["id"],),
        ).fetchone()
        p = _focus(p_base, preferred_repo or (main_row["repo"] if main_row else None))
        if not p["repo"]:
            raise SystemExit(f"{p['name']}에 연결된 레포가 없어요 (설정에서 레포를 추가해 주세요)")
        if not p["path_ok"]:
            raise SystemExit(f"{p['repo']} 체크아웃이 없어요: {p['path'] or '경로 미설정'} (설정에서 경로를 확인해 주세요)")
        agent = _parse_agent_json(main_row["agent_json"]) if main_row else None
        tool = _resolve_chat_agent(agent)["tool"]
        if existing is None:
            mode, reason, main_conv = _evaluate_btw_strategy(con, p, tool)
        else:
            mode, reason, main_conv = existing["mode"], "continue", None
            if existing["session"] is None or existing["tool"] != tool or existing["repo"] != p["repo"]:
                _, _, main_conv = _evaluate_btw_strategy(con, p, tool)
        memory_row = con.execute("SELECT content FROM project_memory WHERE project_id=?", (p["id"],)).fetchone()
        memory_text = memory_row["content"] if memory_row else ""
        recent_main = _recent_main_messages(con, main_conv["id"]) if main_conv else []
    finally:
        _close_if_worker(con)

    ts = now()
    ts_float = active_clock().time()
    atts: list[dict] = []
    post_metrics: list[tuple] = []
    try:
        with ExitStack() as rollback:
            with _BTW_LOCK:
                if thread_id:
                    thread = _btw_thread_or_error(thread_id)
                    post_metrics.extend(_finalize_btw_thread(thread))
                    if any(m["role"] == "assistant" and m["text"] is None for m in thread["messages"]):
                        raise SystemExit("이전 답을 기다리는 중이에요")
                    tid = thread["id"]
                    is_continuation = True
                    resume_sid = (
                        thread["session"]
                        if thread["session"] and thread["tool"] == tool and thread["repo"] == p["repo"]
                        else None
                    )
                    fork_session = False
                    prior_btw = [
                        {"role": m["role"], "text": m["text"]}
                        for m in thread["messages"]
                        if m["text"] is not None and not m["failed"]
                    ][-(BTW_RECENT_TURNS * 2) :]
                else:
                    tid = "btw" + uuid.uuid4().hex[:16]
                    is_continuation = False
                    resume_sid = main_conv["session"] if (mode == "fork" and main_conv) else None
                    fork_session = mode == "fork" and bool(resume_sid)
                    prior_btw = []
                    thread = {
                        "id": tid,
                        "project_id": p["id"],
                        "repo": p["repo"],
                        "tool": tool,
                        "session": None,
                        "mode": mode,
                        "reason": reason,
                        "created_at": ts,
                        "updated_at": ts,
                        "updated_at_ts": ts_float,
                        "next_message_id": 1,
                        "messages": [],
                    }
                atts = _save(tid, prepared, rollback)
                if not is_continuation:
                    _BTW_THREADS[tid] = thread
                if not resume_sid:
                    thread["session"] = None
                    thread["tool"] = tool
                    thread["repo"] = p["repo"]
                    if is_continuation:
                        thread["mode"] = "lightweight"
                user_id = thread["next_message_id"]
                assistant_id = user_id + 1
                thread["next_message_id"] = assistant_id + 1
                thread["messages"].append(
                    {
                        "id": user_id,
                        "role": "user",
                        "text": text,
                        "ts": ts,
                        "handle": None,
                        "failed": 0,
                        "finished_at": ts,
                        "attachments": json.dumps(atts, ensure_ascii=False) if atts else None,
                    }
                )
                assistant_msg = {
                    "id": assistant_id,
                    "role": "assistant",
                    "text": None,
                    "ts": ts,
                    "handle": None,
                    "failed": 0,
                    "finished_at": None,
                    "attachments": None,
                    "turn_mode": thread["mode"],
                    "turn_reason": reason,
                    "turn_tool": tool,
                    "metric_recorded": False,
                }
                thread["messages"].append(assistant_msg)
                thread["updated_at"] = ts
                thread["updated_at_ts"] = ts_float
            rollback.pop_all()
    finally:
        _record_btw_metrics(post_metrics)

    msg = with_files(text, tid, atts)
    if fork_session:
        launch_prompt = _btw_fork_prompt(msg)
    elif is_continuation and resume_sid:
        launch_prompt = msg
    else:
        launch_prompt = _btw_lightweight_prompt(p, memory_text, recent_main, prior_btw, msg)

    images = [str(_dir(tid).resolve() / a["file"]) for a in atts if a["type"] in IMAGES]
    dirs = [r["path"] for r in p["repos"][1:] if r["path_ok"]]
    try:
        handle = R.launch(
            p["path"],
            launch_prompt,
            f"btw-{p['id']}-{tid}",
            agent=agent,
            resume=resume_sid,
            split_stderr=True,
            images=images,
            add_dirs=dirs,
            role="chat",
            repo=p["repo"],
            stream_events=True,
            fork_session=fork_session,
        )
    except Exception as e:  # noqa: BLE001
        with _BTW_LOCK:
            assistant_msg["text"] = f"(에이전트를 시작하지 못했어요: {e})"
            assistant_msg["failed"] = 1
            assistant_msg["finished_at"] = now()
            thread["updated_at"] = assistant_msg["finished_at"]
            thread["updated_at_ts"] = active_clock().time()
        raise SystemExit(f"에이전트를 시작하지 못했어요: {e}") from e

    stop_orphaned = False
    was_deleted = False
    with _BTW_LOCK:
        if tid not in _BTW_THREADS:
            stop_orphaned = True
            was_deleted = True
        elif assistant_msg["text"] is not None:
            stop_orphaned = True
        else:
            assistant_msg["handle"] = handle
    if stop_orphaned:
        R.stop(handle)
        if was_deleted:
            raise SystemExit("없는 임시 대화예요")

    return {
        "thread_id": tid,
        "message_id": assistant_id,
        "mode": thread["mode"],
        "reason": reason,
    }


def btw_state(thread_id: str, message_id: int | None = None, *, finalize: bool = True) -> dict:
    """Inspect an ephemeral /btw thread's running or specified turn for SSE streaming."""
    cleanup_expired_btw_threads()
    metrics: list[tuple] = []
    try:
        with _BTW_LOCK:
            thread = _btw_thread_or_error(thread_id)
            if finalize:
                metrics.extend(_finalize_btw_thread(thread))
            msgs = [_serialize_message(thread_id, m) for m in thread["messages"]]
            target = None
            if message_id is not None:
                for m in thread["messages"]:
                    if m["id"] == message_id and m["role"] == "assistant":
                        target = m
                        break
                if target is None:
                    raise SystemExit("없는 메시지예요")
            else:
                for m in reversed(thread["messages"]):
                    if m["role"] == "assistant" and m["text"] is None:
                        target = m
                        break
                if target is None:
                    for m in reversed(thread["messages"]):
                        if m["role"] == "assistant":
                            target = m
                            break
            if target is None:
                result = {
                    "thread_id": thread_id,
                    "project_id": thread["project_id"],
                    "mode": thread["mode"],
                    "message_id": None,
                    "turn": None,
                    "handle": None,
                    "agent": thread["tool"],
                    "since": None,
                    "running": False,
                    "status": "idle",
                    "failed": False,
                    "message": None,
                    "messages": msgs,
                }
            else:
                handle = target["handle"]
                running = target["text"] is None
                failed = bool(target["failed"])
                agent = R.settings_of(handle).get("agent") if handle else thread["tool"]
                if running:
                    status = "running"
                    serialized_msg = None
                else:
                    if message_id is None:
                        status = "idle"
                    elif was_stopped(handle):
                        status = "stopped"
                    elif failed:
                        status = "failed"
                    else:
                        status = "completed"
                    serialized_msg = _serialize_message(thread_id, target)
                result = {
                    "thread_id": thread_id,
                    "project_id": thread["project_id"],
                    "mode": thread["mode"],
                    "message_id": target["id"],
                    "turn": target["id"],
                    "handle": handle,
                    "agent": agent,
                    "since": target["ts"],
                    "running": running,
                    "status": status,
                    "failed": failed,
                    "message": serialized_msg,
                    "messages": msgs,
                }
    finally:
        _record_btw_metrics(metrics)
    return result


def btw_stop(thread_id: str) -> dict:
    """Stop any running turn in an ephemeral /btw thread without touching the main chat."""
    cleanup_expired_btw_threads()
    handles_to_stop: list[tuple[dict, str, str, str, str | None, str | None]] = []
    with _BTW_LOCK:
        thread = _btw_thread_or_error(thread_id)
        for m in thread["messages"]:
            if m["role"] == "assistant" and m["text"] is None:
                if m.get("handle"):
                    handles_to_stop.append(
                        (
                            m,
                            m["handle"],
                            thread["project_id"],
                            m.get("turn_mode") or thread["mode"],
                            m.get("turn_reason") or thread.get("reason"),
                            m.get("turn_tool") or thread.get("tool"),
                        )
                    )
                else:
                    finished_at = now()
                    m["text"] = "(중단했어요)"
                    m["failed"] = 1
                    m["finished_at"] = finished_at
                    thread["updated_at"] = finished_at
                    thread["updated_at_ts"] = active_clock().time()
    stopped_metrics: list[tuple] = []
    for m, handle, project_id, turn_mode, turn_reason, turn_tool in handles_to_stop:
        if log := R.log_path(handle):
            try:
                Path(f"{log}.stopped").write_text("1", encoding="utf-8")
            except OSError:
                pass
        R.stop(handle)
        reply = R.last_message(handle, REPLY_LIMIT) or "(중단했어요)"
        _, end = R.window(handle)
        finished_at = _finished_at(end)
        usage = R.turn_usage(handle, end)
        with _BTW_LOCK:
            if m["text"] is None:
                m["text"] = reply
                m["failed"] = 1
                m["finished_at"] = finished_at
            if not m.get("metric_recorded"):
                m["metric_recorded"] = True
                safe_mode = turn_mode if turn_mode in ("fork", "lightweight") else "lightweight"
                stopped_metrics.append(
                    (project_id, thread_id, safe_mode, turn_reason, turn_tool, 1, finished_at, *usage)
                )
            if thread_id in _BTW_THREADS:
                _BTW_THREADS[thread_id]["updated_at"] = finished_at
                _BTW_THREADS[thread_id]["updated_at_ts"] = active_clock().time()
    _record_btw_metrics(stopped_metrics)
    return {"ok": True, "thread_id": thread_id}


def btw_delete(thread_id: str) -> dict:
    """Stop any running turn and immediately remove an ephemeral /btw thread and its uploads."""
    cleanup_expired_btw_threads()
    handles: list[tuple[dict, str, str, str, str | None, str | None]] = []
    metrics: list[tuple] = []
    try:
        with _BTW_LOCK:
            thread = _btw_thread_or_error(thread_id)
            metrics.extend(_finalize_btw_thread(thread))
            for m in thread["messages"]:
                if m["role"] == "assistant" and m["text"] is None and m.get("handle"):
                    handles.append(
                        (
                            m,
                            m["handle"],
                            thread["project_id"],
                            m.get("turn_mode") or thread["mode"],
                            m.get("turn_reason") or thread.get("reason"),
                            m.get("turn_tool") or thread.get("tool"),
                        )
                    )
            _BTW_THREADS.pop(thread_id, None)
    finally:
        _record_btw_metrics(metrics)
    aborted_metrics: list[tuple] = []
    for m, h, project_id, turn_mode, turn_reason, turn_tool in handles:
        R.stop(h)
        if not m.get("metric_recorded"):
            m["metric_recorded"] = True
            _, end = R.window(h)
            finished_at = _finished_at(end)
            usage = R.turn_usage(h, end)
            safe_mode = turn_mode if turn_mode in ("fork", "lightweight") else "lightweight"
            aborted_metrics.append(
                (project_id, thread_id, safe_mode, turn_reason, turn_tool, 1, finished_at, *usage)
            )
    _record_btw_metrics(aborted_metrics)
    shutil.rmtree(_dir(thread_id), ignore_errors=True)
    return {"ok": True, "thread_id": thread_id}


def btw_promote(
    *,
    thread_id: str | None = None,
    message_id: int | None = None,
    project: str | None = None,
    text: str | None = None,
    mode: str = "append",
    updated_by: str | None = None,
) -> dict:
    """Promote a /btw answer (or edited excerpt) into project_memory while strictly enforcing the 4,000-char cap."""
    cleanup_expired_btw_threads()
    if mode not in ("append", "replace"):
        raise SystemExit("mode는 append 또는 replace여야 해요")
    snippet = text.strip() if isinstance(text, str) else ""
    target_project = project
    promote_metrics: list[tuple] = []
    if thread_id:
        try:
            with _BTW_LOCK:
                thread = _btw_thread_or_error(thread_id)
                promote_metrics.extend(_finalize_btw_thread(thread))
                if target_project and target_project != thread["project_id"]:
                    raise SystemExit("다른 프로젝트의 임시 대화예요")
                target_project = thread["project_id"]
                if not snippet:
                    chosen = None
                    if message_id is not None:
                        for m in thread["messages"]:
                            if m["id"] == message_id and m["role"] == "assistant":
                                chosen = m
                                break
                        if chosen is None:
                            raise SystemExit("없는 메시지예요")
                    else:
                        for m in reversed(thread["messages"]):
                            if m["role"] == "assistant" and m["text"] is not None and not m["failed"]:
                                chosen = m
                                break
                    if chosen is None or not (chosen["text"] or "").strip():
                        raise SystemExit("메모리에 반영할 답변이 없어요")
                    snippet = chosen["text"].strip()
        finally:
            _record_btw_metrics(promote_metrics)
    if not target_project:
        raise SystemExit("project 또는 thread_id가 필요해요")
    if not snippet:
        raise SystemExit("메모리에 반영할 내용이 비어 있어요")

    p = _project(target_project)
    con = db()
    truncated = False
    ts = now()
    try:
        with con:
            if not con.in_transaction:
                con.execute("BEGIN IMMEDIATE")
            row = con.execute("SELECT content FROM project_memory WHERE project_id=?", (p["id"],)).fetchone()
            existing = (row["content"] if row else "").rstrip()
            if mode == "replace" or not existing:
                if len(snippet) > MEMORY_MAX_CHARS:
                    combined = snippet[: MEMORY_MAX_CHARS - 1].rstrip() + "…"
                    truncated = True
                else:
                    combined = snippet
            else:
                sep = "\n\n"
                remaining = MEMORY_MAX_CHARS - len(existing) - len(sep)
                if remaining < 2:
                    raise SystemExit(
                        f"프로젝트 메모리가 가득 찼어요 (최대 {MEMORY_MAX_CHARS:,}자). 기존 메모리를 정리한 뒤 다시 시도해 주세요"
                    )
                if len(snippet) > remaining:
                    clipped = snippet[: remaining - 1].rstrip() + "…"
                    combined = existing + sep + clipped
                    truncated = True
                else:
                    combined = existing + sep + snippet
            con.execute(
                """INSERT INTO project_memory(project_id, content, updated_at, updated_by)
                   VALUES(?, ?, ?, ?)
                   ON CONFLICT(project_id) DO UPDATE SET
                     content=excluded.content,
                     updated_at=excluded.updated_at,
                     updated_by=excluded.updated_by""",
                (p["id"], combined, ts, updated_by),
            )
    finally:
        _close_if_worker(con)
    return {
        "project_id": p["id"],
        "content": combined,
        "updated_at": ts,
        "updated_by": updated_by,
        "max_length": MEMORY_MAX_CHARS,
        "truncated": truncated,
    }
