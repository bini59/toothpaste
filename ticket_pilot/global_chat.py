"""Global standalone chat (#chat): neutral-workspace sessions, safe add_dirs handling, and project-draft parsing."""
from __future__ import annotations

import json
import os
import re
import sqlite3
import uuid
from collections.abc import Callable, Sequence
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Literal, cast

from . import config_runtime, runner, runtime
from .project_layout import project_layout
from .storage.config_io import PROJECT_SOURCES
from .storage.migrations import UNSORTED, project_slug

DATA = runtime.DATA
ROOT = runtime.ROOT

MAX_TEXT = 32_000
REPLY_LIMIT = 200_000
DEFAULT_TITLE = "새 전역 대화"
MAX_ADD_DIRS = 12
ADD_DIRS_CAPABLE_TOOLS = frozenset({"claude", "codex", "agy"})
ADD_DIRS_RESUME_CAPABLE_TOOLS = frozenset({"claude", "agy"})

PROJECT_ID_RE = re.compile(r"[a-z0-9][a-z0-9-]{0,39}")
REPO_KEY_RE = re.compile(r"[A-Za-z0-9_.-]+")
GITHUB_FULL_RE = re.compile(r"([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))/([A-Za-z0-9._-]{1,100})")
GITHUB_OWNER_RE = re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})")
GITHUB_NAME_RE = re.compile(r"[A-Za-z0-9._-]{1,100}")
ASANA_GID_RE = re.compile(r"\d+")

_FENCE_OPEN_RE = re.compile(r"^[ \t]*(`{3,}|~{3,})[ \t]*([^\s`~]*)[ \t]*$")
_PROMPT_PLACEHOLDERS_RE = re.compile(r"\{\{(OWNER|PROJECTS_CONTEXT|ADD_DIRS_NOTE|CURRENT_DRAFT|MESSAGE)\}\}")

_DRAFT_ALLOWED_KEYS = frozenset({"id", "name", "description", "source", "asana_gid", "repos"})
_REPO_ALLOWED_KEYS = frozenset({"repo", "role", "default", "description", "github", "create_repo"})
_CREATE_REPO_ALLOWED_KEYS = frozenset({"owner", "name", "description", "private"})

_MAX_NAME = 120
_MAX_DESC = 2000
_MAX_ROLE = 40
_MAX_REPO_DESC = 350


class GlobalChatError(Exception):
    """Domain error with an HTTP status code."""

    def __init__(self, message: str, status: int = 400) -> None:
        super().__init__(message)
        self.status = status


class GlobalChatNotFound(GlobalChatError):
    def __init__(self, message: str) -> None:
        super().__init__(message, status=404)


class GlobalChatConflict(GlobalChatError):
    def __init__(self, message: str) -> None:
        super().__init__(message, status=409)


AddDirsMode = Literal["none", "all", "capped", "prompt_only"]


@dataclass(frozen=True, slots=True)
class AddDirsPlan:
    dirs: tuple[str, ...]
    omitted: tuple[str, ...]
    mode: AddDirsMode
    note: str


ClockFn = Callable[[], datetime]


def _now_dt(clock: datetime | ClockFn | None = None) -> datetime:
    dt = clock() if callable(clock) else (clock if clock is not None else datetime.now(timezone.utc))
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def _iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).isoformat(timespec="seconds")


def _now_iso(clock: datetime | ClockFn | None = None) -> str:
    return _iso(_now_dt(clock))


def _parse_iso(raw: str) -> datetime:
    dt = datetime.fromisoformat(raw.replace("Z", "+00:00"))
    return dt.replace(tzinfo=timezone.utc) if dt.tzinfo is None else dt.astimezone(timezone.utc)


def _finished_at(end: float | None, clock: datetime | ClockFn | None = None) -> str:
    if isinstance(end, (int, float)):
        return datetime.fromtimestamp(end, timezone.utc).isoformat(timespec="seconds")
    return _now_iso(clock)


@contextmanager
def _write(con: sqlite3.Connection):
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def _work_dir() -> Path:
    d = DATA / "global-chat-work"
    d.mkdir(parents=True, exist_ok=True)
    return d


def _was_stopped(handle: str | None) -> bool:
    log = runner.log_path(handle)
    return bool(log and Path(f"{log}.stopped").exists())


def _tail(handle: str | None, n: int = 4000) -> str:
    log = runner.log_path(handle)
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


def _require_str(value: object, field_name: str, *, max_len: int | None = None) -> str:
    if not isinstance(value, str):
        raise GlobalChatError(f"{field_name}은(는) 문자열이어야 해요")
    stripped = value.strip()
    if not stripped:
        raise GlobalChatError(f"{field_name}을(를) 입력해 주세요")
    if max_len is not None and len(stripped) > max_len:
        raise GlobalChatError(f"{field_name}은(는) {max_len}자 이내여야 해요")
    return stripped


def _optional_str(value: object, field_name: str, *, max_len: int | None = None) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise GlobalChatError(f"{field_name}은(는) 문자열 또는 null이어야 해요")
    stripped = value.strip()
    if not stripped:
        return None
    if max_len is not None and len(stripped) > max_len:
        raise GlobalChatError(f"{field_name}은(는) {max_len}자 이내여야 해요")
    return stripped


def _validate_github_name(name: object, field_name: str) -> str:
    cleaned = _require_str(name, field_name, max_len=100)
    if cleaned in (".", "..") or GITHUB_NAME_RE.fullmatch(cleaned) is None:
        raise GlobalChatError(f"{field_name} 형식이 올바르지 않아요 (영문, 숫자, . _ - 만 사용)")
    return cleaned


def _validate_github_owner(owner: object, field_name: str) -> str:
    cleaned = _require_str(owner, field_name, max_len=39)
    if GITHUB_OWNER_RE.fullmatch(cleaned) is None or cleaned.endswith("-") or "--" in cleaned:
        raise GlobalChatError(f"{field_name} 형식이 올바르지 않아요 (GitHub owner/org 이름)")
    return cleaned


def _validate_create_repo(raw: object, idx: int, *, strict: bool) -> dict[str, Any]:
    prefix = f"repos[{idx}].create_repo"
    if not isinstance(raw, dict):
        raise GlobalChatError(f"{prefix}은(는) JSON 객체여야 해요")
    raw_d = cast(dict[str, Any], raw)
    if strict:
        extra = set(raw_d) - _CREATE_REPO_ALLOWED_KEYS
        if extra:
            raise GlobalChatError(f"{prefix}에 알 수 없는 필드가 있어요: {', '.join(sorted(extra))}")
    owner = _validate_github_owner(raw_d.get("owner"), f"{prefix}.owner")
    name = _validate_github_name(raw_d.get("name"), f"{prefix}.name")
    desc_raw = raw_d.get("description")
    if desc_raw is None:
        description = ""
    elif isinstance(desc_raw, str):
        description = desc_raw.strip()
        if len(description) > _MAX_REPO_DESC:
            raise GlobalChatError(f"{prefix}.description은(는) {_MAX_REPO_DESC}자 이내여야 해요")
    else:
        raise GlobalChatError(f"{prefix}.description은(는) 문자열이어야 해요")

    private_raw = raw_d.get("private")
    if private_raw is None:
        private = True
    elif isinstance(private_raw, bool):
        private = private_raw
    else:
        raise GlobalChatError(f"{prefix}.private은(는) true 또는 false여야 해요")

    return {
        "owner": owner,
        "name": name,
        "description": description,
        "private": private,
    }


def _validate_repo_entry(raw: object, idx: int, *, strict: bool) -> dict[str, Any]:
    prefix = f"repos[{idx}]"
    if not isinstance(raw, dict):
        raise GlobalChatError(f"{prefix}은(는) JSON 객체여야 해요")
    raw_d = cast(dict[str, Any], raw)
    if strict:
        extra = set(raw_d) - _REPO_ALLOWED_KEYS
        if extra:
            raise GlobalChatError(f"{prefix}에 알 수 없는 필드가 있어요: {', '.join(sorted(extra))}")

    github = _optional_str(raw_d.get("github"), f"{prefix}.github")
    create_raw = raw_d.get("create_repo")

    normalized_github: str | None = None
    normalized_create: dict[str, Any] | None = None
    derived_repo: str

    if github is not None:
        if create_raw is not None:
            raise GlobalChatError(f"{prefix}에는 github 또는 create_repo 중 정확히 하나가 필요해요")
        m = GITHUB_FULL_RE.fullmatch(github)
        if (
            m is None
            or m.group(1).endswith("-")
            or "--" in m.group(1)
            or m.group(2) in (".", "..")
        ):
            raise GlobalChatError(f"{prefix}.github은 owner/name 형식이어야 해요")
        normalized_github = github
        derived_repo = m.group(2)
    elif create_raw is None:
        raise GlobalChatError(f"{prefix}에는 github 또는 create_repo 중 정확히 하나가 필요해요")
    else:
        normalized_create = _validate_create_repo(create_raw, idx, strict=strict)
        derived_repo = str(normalized_create["name"])

    repo_key = _optional_str(raw_d.get("repo"), f"{prefix}.repo") or derived_repo
    if REPO_KEY_RE.fullmatch(repo_key) is None or repo_key in (".", ".."):
        raise GlobalChatError(f"{prefix}.repo 이름은 영문, 숫자, _ . - 만 쓸 수 있어요")

    role_raw = _optional_str(raw_d.get("role"), f"{prefix}.role", max_len=_MAX_ROLE)
    role = role_raw or "app"

    default_raw = raw_d.get("default")
    if default_raw is None:
        is_default = False
    elif isinstance(default_raw, bool):
        is_default = default_raw
    else:
        raise GlobalChatError(f"{prefix}.default는 true 또는 false여야 해요")

    desc_raw = raw_d.get("description")
    if desc_raw is None:
        description = ""
    elif isinstance(desc_raw, str):
        description = desc_raw.strip()
        if len(description) > _MAX_DESC:
            raise GlobalChatError(f"{prefix}.description은(는) {_MAX_DESC}자 이내여야 해요")
    else:
        raise GlobalChatError(f"{prefix}.description은(는) 문자열이어야 해요")

    entry: dict[str, Any] = {
        "repo": repo_key,
        "role": role,
        "default": is_default,
        "description": description,
    }
    if normalized_github is not None:
        entry["github"] = normalized_github
    else:
        entry["create_repo"] = normalized_create
    return entry


def validate_project_draft(raw: object, *, strict: bool = True) -> dict[str, Any]:
    """Validate and normalize a project-draft JSON object."""
    if not isinstance(raw, dict):
        raise GlobalChatError("프로젝트 초안은 JSON 객체여야 해요")
    raw_d = cast(dict[str, Any], raw)
    if strict:
        extra = set(raw_d) - _DRAFT_ALLOWED_KEYS
        if extra:
            raise GlobalChatError(f"프로젝트 초안에 알 수 없는 필드가 있어요: {', '.join(sorted(extra))}")

    name = _require_str(raw_d.get("name"), "name", max_len=_MAX_NAME)

    raw_id = _optional_str(raw_d.get("id"), "id")
    if raw_id is not None:
        if PROJECT_ID_RE.fullmatch(raw_id) is None or raw_id == UNSORTED:
            raise GlobalChatError(f"id는 영문 소문자, 숫자, - 로 40자 이내여야 해요 ('{UNSORTED}' 불가)")
        pid = raw_id
    else:
        pid = project_slug(name)

    desc_raw = raw_d.get("description")
    if desc_raw is None:
        description = ""
    elif isinstance(desc_raw, str):
        description = desc_raw.strip()
        if len(description) > _MAX_DESC:
            raise GlobalChatError(f"description은(는) {_MAX_DESC}자 이내여야 해요")
    else:
        raise GlobalChatError("description은(는) 문자열이어야 해요")

    source_raw = _optional_str(raw_d.get("source"), "source")
    source = source_raw or "none"
    if source not in PROJECT_SOURCES:
        raise GlobalChatError(f"source는 {', '.join(PROJECT_SOURCES)} 중 하나여야 해요")

    asana_gid = _optional_str(raw_d.get("asana_gid"), "asana_gid")
    if source == "asana":
        if asana_gid is not None and ASANA_GID_RE.fullmatch(asana_gid) is None:
            raise GlobalChatError("asana_gid는 숫자만 입력할 수 있어요")
    elif asana_gid is not None:
        raise GlobalChatError("asana_gid는 source가 'asana'일 때만 사용할 수 있어요")

    raw_repos = raw_d.get("repos")
    if raw_repos is None:
        repo_list: list[Any] = []
    elif isinstance(raw_repos, list):
        repo_list = cast(list[Any], raw_repos)
    else:
        raise GlobalChatError("repos는 목록이어야 해요")

    repos: list[dict[str, Any]] = []
    seen_keys: set[str] = set()
    seen_gh: set[str] = set()
    for i, item in enumerate(repo_list):
        entry = _validate_repo_entry(item, i, strict=strict)
        rkey = str(entry["repo"])
        if rkey in seen_keys:
            raise GlobalChatError(f"repos에 중복된 레포 이름이 있어요: {rkey}")
        seen_keys.add(rkey)
        if "github" in entry:
            gh_key = str(entry["github"]).lower()
        else:
            cr = cast(dict[str, Any], entry["create_repo"])
            gh_key = f"{cr['owner']}/{cr['name']}".lower()
        if gh_key in seen_gh:
            raise GlobalChatError(f"repos에 중복된 GitHub 레포가 있어요: {gh_key}")
        seen_gh.add(gh_key)
        repos.append(entry)

    default_count = sum(1 for r in repos if r["default"])
    if default_count > 1:
        raise GlobalChatError("기본 레포(default: true)는 하나만 지정할 수 있어요")
    if repos and default_count == 0:
        repos[0]["default"] = True

    out: dict[str, Any] = {
        "id": pid,
        "name": name,
        "description": description,
        "source": source,
        "repos": repos,
    }
    if source == "asana" and asana_gid is not None:
        out["asana_gid"] = asana_gid
    return out


def _iter_project_draft_blocks(text: str) -> list[str]:
    """Scan fenced code blocks so an unclosed earlier fence cannot swallow a later valid project-draft block."""
    blocks: list[str] = []
    open_marker: str | None = None
    open_lang: str | None = None
    buf: list[str] = []

    for line in text.splitlines():
        m = _FENCE_OPEN_RE.match(line)
        if m is not None:
            marker, lang = m.group(1), m.group(2).lower()
            if open_marker is None:
                open_marker = marker
                open_lang = lang
                buf = []
                continue
            if lang == "" and marker[0] == open_marker[0] and len(marker) >= len(open_marker):
                if open_lang == "project-draft":
                    blocks.append("\n".join(buf))
                open_marker = None
                open_lang = None
                buf = []
                continue
            if open_lang == "project-draft" and lang == "project-draft":
                # Earlier project-draft fence was never closed; restart from the new opening fence.
                buf = []
                open_marker = marker
                open_lang = lang
                continue
        if open_marker is not None and open_lang == "project-draft":
            buf.append(line)
    return blocks


def extract_project_draft(text: str | None) -> dict[str, Any] | None:
    """Extract and validate the last valid ```project-draft JSON block from assistant text."""
    if not isinstance(text, str) or not text:
        return None
    for raw_body in reversed(_iter_project_draft_blocks(text)):
        body = raw_body.strip()
        if not body:
            continue
        try:
            parsed: object = json.loads(body)
        except ValueError:
            continue
        if not isinstance(parsed, dict):
            continue
        try:
            return validate_project_draft(cast(dict[str, Any], parsed), strict=False)
        except GlobalChatError:
            continue
    return None


def _collect_repo_paths(layout: Sequence[dict[str, Any]]) -> list[str]:
    """Collect unique existing repository paths from project layout, default repos first."""
    default_paths: list[str] = []
    other_paths: list[str] = []
    work_real = os.path.realpath(str(DATA / "global-chat-work"))
    seen: set[str] = {work_real}

    for proj in layout:
        for repo in cast(Sequence[dict[str, Any]], proj.get("repos") or ()):
            raw_path = str(repo.get("path") or "")
            if not raw_path or not bool(repo.get("path_ok")) or not os.path.isdir(raw_path):
                continue
            real = os.path.realpath(raw_path)
            if real in seen:
                continue
            seen.add(real)
            if repo.get("default"):
                default_paths.append(raw_path)
            else:
                other_paths.append(raw_path)

    return [*default_paths, *other_paths]


def resolve_add_dirs(
    tool: str,
    *,
    resume: str | None = None,
    layout: Sequence[dict[str, Any]] | None = None,
    max_dirs: int = MAX_ADD_DIRS,
) -> AddDirsPlan:
    """Safely resolve --add-dir entries considering CLI support, resume mode, and repo count cap."""
    active_layout = project_layout() if layout is None else layout
    candidates = _collect_repo_paths(active_layout)
    if not candidates:
        return AddDirsPlan(dirs=(), omitted=(), mode="none", note="로컬에 존재하는 레포 체크아웃이 없습니다.")

    if tool not in ADD_DIRS_CAPABLE_TOOLS:
        return AddDirsPlan(
            dirs=(),
            omitted=tuple(candidates),
            mode="prompt_only",
            note=(
                f"`{tool}` CLI는 `--add-dir`을 지원하지 않아 레포를 추가 디렉터리로 마운트하지 않았습니다. "
                "위 목록의 절대 경로로 읽기 전용 접근(`git -C <path> ...`, 파일 읽기)하세요."
            ),
        )

    if resume and tool not in ADD_DIRS_RESUME_CAPABLE_TOOLS:
        return AddDirsPlan(
            dirs=(),
            omitted=tuple(candidates),
            mode="prompt_only",
            note=(
                f"`{tool}` CLI resume 모드는 `--add-dir`을 지원하지 않아 이전 턴의 경로 안내를 유지합니다. "
                "위 목록의 절대 경로로 읽기 전용 접근하세요."
            ),
        )

    limit = max(0, max_dirs)
    if len(candidates) > limit:
        included = tuple(candidates[:limit])
        omitted = tuple(candidates[limit:])
        note_lines = [
            f"등록된 레포({len(candidates)}개)가 상한({limit}개)을 넘어 기본 레포 우선으로 {len(included)}개만 `--add-dir`로 전달했습니다.",
            f"- `--add-dir` 미포함 경로(절대 경로로 읽기 전용 접근): {', '.join(f'`{p}`' for p in omitted)}",
        ]
        return AddDirsPlan(dirs=included, omitted=omitted, mode="capped", note="\n".join(note_lines))

    return AddDirsPlan(
        dirs=tuple(candidates),
        omitted=(),
        mode="all",
        note=(
            f"로컬 레포 체크아웃 {len(candidates)}개를 `--add-dir`로 연결했습니다(모두 **읽기 전용**으로 취급하세요)."
        ),
    )


def _projects_context(layout: Sequence[dict[str, Any]]) -> str:
    lines: list[str] = []
    for proj in layout:
        is_unsorted = bool(proj.get("unsorted"))
        repos = cast(Sequence[dict[str, Any]], proj.get("repos") or ())
        if is_unsorted and not repos:
            continue
        pid = str(proj.get("id") or "")
        pname = str(proj.get("name") or pid)
        source = str(proj.get("source") or "none")
        pdesc = str(proj.get("description") or "").strip()
        desc_part = f" — {pdesc}" if pdesc else ""
        lines.append(f"- Project `{pid}` ({pname}, source: {source}){desc_part}")
        if not repos:
            lines.append("  - (연결된 레포 없음)")
            continue
        for rr in repos:
            rname = str(rr.get("name") or "")
            role = str(rr.get("role") or "-")
            default_mark = ", default" if rr.get("default") else ""
            github = str(rr.get("github") or "-")
            path = str(rr.get("path") or "-")
            path_state = "ok" if rr.get("path_ok") else "missing"
            rdesc = str(rr.get("description") or "").strip()
            rdesc_part = f" — {rdesc}" if rdesc else ""
            lines.append(
                f"  - repo `{rname}` (role: {role}{default_mark}, GitHub: {github}, path: `{path}` [{path_state}]){rdesc_part}"
            )
    return "\n".join(lines) if lines else "(등록된 프로젝트·레포가 없어요 — 새 프로젝트를 `project-draft`로 제안할 수 있어요)"


def _prior_history_note(con: sqlite3.Connection, cid: str, exclude_user_text: str) -> str:
    rows = con.execute(
        """SELECT role, text FROM global_chat_messages
           WHERE conversation_id=? AND text IS NOT NULL ORDER BY id ASC""",
        (cid,),
    ).fetchall()
    history = list(rows)
    if history and history[-1]["role"] == "user" and history[-1]["text"] == exclude_user_text:
        history = history[:-1]
    if not history:
        return ""
    lines = ["# Earlier Conversation History (previous turns before tool change)"]
    for r in history[-12:]:
        label = "User" if r["role"] == "user" else "Assistant"
        snippet = str(r["text"] or "").strip()
        if len(snippet) > 1200:
            snippet = snippet[:1200] + "..."
        lines.append(f"- {label}: {snippet}")
    return "\n".join(lines) + "\n\n"


def _current_draft_section(draft_json: str | None) -> str:
    if not draft_json:
        return "- Current project draft: (none yet)"
    try:
        parsed: object = json.loads(draft_json)
    except ValueError:
        return "- Current project draft: (none yet)"
    if not isinstance(parsed, dict):
        return "- Current project draft: (none yet)"
    return (
        "- Current project draft JSON (modify only what the user asks to change, and emit the full updated `project-draft`):\n"
        f"```json\n{json.dumps(parsed, ensure_ascii=False, indent=2)}\n```"
    )


def _render_prompt(
    con: sqlite3.Connection,
    chat_row: dict[str, Any],
    text: str,
    *,
    layout: Sequence[dict[str, Any]],
    add_dirs_note: str,
) -> str:
    template = (ROOT / "prompts" / "global_chat.md").read_text(encoding="utf-8")
    cid = str(chat_row["id"])
    history_note = _prior_history_note(con, cid, text)
    replacements = {
        "OWNER": str(config_runtime.settings().get("owner_name", "the user")),
        "PROJECTS_CONTEXT": _projects_context(layout),
        "ADD_DIRS_NOTE": add_dirs_note,
        "CURRENT_DRAFT": _current_draft_section(cast(str | None, chat_row.get("draft_json"))),
        "MESSAGE": history_note + text,
    }
    return _PROMPT_PLACEHOLDERS_RE.sub(lambda m: replacements[m.group(1)], template)


def _row_to_chat(row: sqlite3.Row, *, running: bool = False) -> dict[str, Any]:
    raw_draft = row["draft_json"]
    draft: dict[str, Any] | None = None
    if raw_draft:
        try:
            parsed: object = json.loads(raw_draft)
            if isinstance(parsed, dict):
                draft = cast(dict[str, Any], parsed)
        except ValueError:
            draft = None
    return {
        "id": str(row["id"]),
        "title": str(row["title"]),
        "tool": cast(str | None, row["tool"]),
        "draft": draft,
        "running": bool(running),
        "created_at": str(row["created_at"]),
        "updated_at": str(row["updated_at"]),
    }


def _require_chat_id(chat_id: object) -> str:
    if not isinstance(chat_id, str) or not chat_id.strip():
        raise GlobalChatError("전역 대화 ID를 입력해 주세요")
    return chat_id.strip()


def _load_chat_row(con: sqlite3.Connection, chat_id: str) -> dict[str, Any]:
    cid = _require_chat_id(chat_id)
    row = con.execute("SELECT * FROM global_chat_conversations WHERE id=?", (cid,)).fetchone()
    if not row:
        raise GlobalChatNotFound(f"전역 대화를 찾을 수 없어요: {cid}")
    return dict(row)


def _finalize_row(con: sqlite3.Connection, row: sqlite3.Row, *, clock: datetime | ClockFn | None = None) -> bool:
    handle = cast(str | None, row["handle"])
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
    new_draft = extract_project_draft(reply) if (not failed and reply) else None

    with _write(con):
        cur = con.execute(
            """UPDATE global_chat_messages
               SET text=?, failed=?, finished_at=?
               WHERE id=? AND text IS NULL""",
            (reply, int(failed), finished_at, row["id"]),
        )
        if cur.rowcount:
            chat_row = con.execute(
                "SELECT updated_at FROM global_chat_conversations WHERE id=?",
                (row["conversation_id"],),
            ).fetchone()
            chat_updated_at = finished_at
            if chat_row and chat_row["updated_at"]:
                try:
                    if _parse_iso(str(chat_row["updated_at"])) > _parse_iso(finished_at):
                        chat_updated_at = str(chat_row["updated_at"])
                except ValueError:
                    pass
            updates = ["updated_at=?"]
            params: list[Any] = [chat_updated_at]
            if sid and not failed:
                updates.append("session=?")
                params.append(sid)
            if new_draft is not None:
                updates.append("draft_json=?")
                params.append(json.dumps(new_draft, ensure_ascii=False))
            params.append(row["conversation_id"])
            con.execute(
                f"UPDATE global_chat_conversations SET {', '.join(updates)} WHERE id=?",
                params,
            )
    return bool(cur.rowcount)


def _finalize_chat(con: sqlite3.Connection, chat_id: str, *, clock: datetime | ClockFn | None = None) -> int:
    rows = con.execute(
        """SELECT * FROM global_chat_messages
           WHERE conversation_id=? AND role='assistant' AND text IS NULL
           ORDER BY id ASC""",
        (chat_id,),
    ).fetchall()
    return sum(1 for r in rows if _finalize_row(con, r, clock=clock))


def finalize_all(con: sqlite3.Connection, *, clock: datetime | ClockFn | None = None) -> int:
    """Finalize any finished global chat turns across all conversations (safe for tick maintenance)."""
    rows = con.execute(
        """SELECT * FROM global_chat_messages
           WHERE role='assistant' AND text IS NULL
           ORDER BY id ASC"""
    ).fetchall()
    return sum(1 for r in rows if _finalize_row(con, r, clock=clock))


def list_chats(con: sqlite3.Connection, *, finalize: bool = True, clock: datetime | ClockFn | None = None) -> list[dict[str, Any]]:
    if finalize:
        finalize_all(con, clock=clock)
    rows = con.execute(
        """SELECT c.*,
                  EXISTS(SELECT 1 FROM global_chat_messages m
                         WHERE m.conversation_id=c.id AND m.role='assistant' AND m.text IS NULL) AS _running,
                  COALESCE((SELECT substr(m.text, 1, 140) FROM global_chat_messages m
                            WHERE m.conversation_id=c.id AND m.text IS NOT NULL
                            ORDER BY m.id DESC LIMIT 1), '') AS _preview
           FROM global_chat_conversations c
           ORDER BY c.updated_at DESC, c.rowid DESC"""
    ).fetchall()
    out: list[dict[str, Any]] = []
    for row in rows:
        item = _row_to_chat(row, running=bool(row["_running"]))
        item["preview"] = str(row["_preview"] or "")
        out.append(item)
    return out


def create_chat(con: sqlite3.Connection, title: str | None = None, *, clock: datetime | ClockFn | None = None) -> dict[str, Any]:
    clean_title = _optional_str(title, "title", max_len=80) or DEFAULT_TITLE
    now_iso = _now_iso(clock)
    chat_id = f"gc_{uuid.uuid4().hex[:12]}"
    with _write(con):
        con.execute(
            """INSERT INTO global_chat_conversations(id, title, session, tool, draft_json, created_at, updated_at)
               VALUES(?,?,?,?,?,?,?)""",
            (chat_id, clean_title, None, None, None, now_iso, now_iso),
        )
    return get_chat(con, chat_id, finalize=False, clock=clock)


def get_chat(
    con: sqlite3.Connection,
    chat_id: str,
    *,
    finalize: bool = True,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    if finalize:
        _finalize_chat(con, cid, clock=clock)
    row = con.execute(
        """SELECT c.*,
                  EXISTS(SELECT 1 FROM global_chat_messages m
                         WHERE m.conversation_id=c.id AND m.role='assistant' AND m.text IS NULL) AS _running
           FROM global_chat_conversations c WHERE c.id=?""",
        (cid,),
    ).fetchone()
    if not row:
        raise GlobalChatNotFound(f"전역 대화를 찾을 수 없어요: {cid}")
    return _row_to_chat(row, running=bool(row["_running"]))


def rename_chat(
    con: sqlite3.Connection,
    chat_id: str,
    title: str,
    *,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    cid = _require_chat_id(chat_id)
    collapsed = " ".join(_require_str(title, "title").split())
    if not collapsed:
        raise GlobalChatError("제목을 입력해 주세요")
    if len(collapsed) > 80:
        raise GlobalChatError("title은(는) 80자 이내여야 해요")
    clean_title = collapsed
    with _write(con):
        _load_chat_row(con, cid)
        con.execute(
            "UPDATE global_chat_conversations SET title=?, updated_at=? WHERE id=?",
            (clean_title, _now_iso(clock), cid),
        )
    return get_chat(con, cid, finalize=False, clock=clock)


def _serialize_message(row: sqlite3.Row) -> dict[str, Any]:
    handle = cast(str | None, row["handle"])
    role = str(row["role"])
    agent = runner.settings_of(handle).get("agent") if role == "assistant" and handle else None
    return {
        "id": int(row["id"]),
        "conversation_id": str(row["conversation_id"]),
        "role": role,
        "text": cast(str | None, row["text"]),
        "ts": str(row["ts"]),
        "agent": agent,
        "failed": bool(row["failed"]),
        "finished_at": cast(str | None, row["finished_at"]),
    }


def messages(
    con: sqlite3.Connection,
    chat_id: str,
    *,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    chat = get_chat(con, chat_id, finalize=True, clock=clock)
    rows = con.execute(
        """SELECT id, conversation_id, role, text, ts, handle, failed, finished_at
           FROM global_chat_messages WHERE conversation_id=? ORDER BY id ASC""",
        (chat["id"],),
    ).fetchall()
    serialized: list[dict[str, Any]] = []
    busy: dict[str, Any] | None = None
    for row in rows:
        m = _serialize_message(row)
        if m["text"] is None:
            handle = cast(str | None, row["handle"])
            progress: dict[str, Any] = (
                runner.stream_snapshot(handle)
                if (m["role"] == "assistant" and handle)
                else {"text": "", "tools": [], "log": ""}
            )
            busy = {"since": m["ts"], "turn": m["id"], **progress}
        serialized.append(m)
    return {"chat": chat, "messages": serialized, "draft": chat["draft"], "busy": busy}


def turn_state(
    con: sqlite3.Connection,
    chat_id: str,
    turn_id: int | None = None,
    *,
    finalize: bool = True,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    """Inspect a global chat conversation's running or specified assistant turn for SSE streaming."""
    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    if finalize:
        _finalize_chat(con, cid, clock=clock)

    cols = "id, conversation_id, role, text, ts, handle, failed, finished_at"
    if turn_id is not None:
        row = con.execute(
            f"SELECT {cols} FROM global_chat_messages WHERE conversation_id=? AND id=? AND role='assistant'",
            (cid, turn_id),
        ).fetchone()
        if not row:
            raise GlobalChatNotFound(f"메시지를 찾을 수 없어요: {turn_id}")
    else:
        row = con.execute(
            f"SELECT {cols} FROM global_chat_messages WHERE conversation_id=? AND role='assistant' AND text IS NULL ORDER BY id DESC LIMIT 1",
            (cid,),
        ).fetchone()
        if row is None:
            row = con.execute(
                f"SELECT {cols} FROM global_chat_messages WHERE conversation_id=? AND role='assistant' ORDER BY id DESC LIMIT 1",
                (cid,),
            ).fetchone()

    chat = get_chat(con, cid, finalize=False, clock=clock)
    if row is None:
        return {
            "conversation_id": cid,
            "turn": None,
            "role": None,
            "handle": None,
            "agent": None,
            "since": None,
            "running": False,
            "status": "idle",
            "failed": False,
            "message": None,
            "draft": chat["draft"],
        }

    handle = cast(str | None, row["handle"])
    running = row["text"] is None
    failed = bool(row["failed"])
    agent = runner.settings_of(handle).get("agent") if handle else None
    if running:
        status = "running"
        message = None
    else:
        if turn_id is None:
            status = "idle"
        elif _was_stopped(handle) or (handle is None and row["text"] == "(중단했어요)"):
            status = "stopped"
        elif failed:
            status = "failed"
        else:
            status = "completed"
        message = _serialize_message(row)
    return {
        "conversation_id": cid,
        "turn": int(row["id"]),
        "role": "assistant",
        "handle": handle,
        "agent": agent,
        "since": str(row["ts"]),
        "running": running,
        "status": status,
        "failed": failed,
        "message": message,
        "draft": chat["draft"],
    }


def send(
    con: sqlite3.Connection,
    chat_id: str,
    text: object,
    *,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    if not isinstance(text, str):
        raise GlobalChatError(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")
    clean_text = text.strip()
    if not clean_text or len(clean_text) > MAX_TEXT:
        raise GlobalChatError(f"메시지는 1~{MAX_TEXT}자로 입력해 주세요")

    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    _finalize_chat(con, cid, clock=clock)

    tool = str(runner.resolve(None, role="chat")["tool"])
    now_iso = _now_iso(clock)

    with _write(con):
        c = _load_chat_row(con, cid)
        if con.execute(
            "SELECT 1 FROM global_chat_messages WHERE conversation_id=? AND role='assistant' AND text IS NULL LIMIT 1",
            (cid,),
        ).fetchone():
            raise GlobalChatConflict("이전 답을 기다리는 중이에요")

        resume = cast(str | None, c["session"]) if c["session"] and c["tool"] == tool else None
        if (
            not con.execute(
                "SELECT 1 FROM global_chat_messages WHERE conversation_id=? AND role='user' LIMIT 1",
                (cid,),
            ).fetchone()
            and c["title"] == DEFAULT_TITLE
        ):
            new_title = " ".join(clean_text.split())[:60] or DEFAULT_TITLE
            con.execute("UPDATE global_chat_conversations SET title=? WHERE id=?", (new_title, cid))

        con.execute(
            "INSERT INTO global_chat_messages(conversation_id, role, text, ts) VALUES(?,?,?,?)",
            (cid, "user", clean_text, now_iso),
        )
        cur = con.execute(
            "INSERT INTO global_chat_messages(conversation_id, role, ts) VALUES(?,?,?)",
            (cid, "assistant", now_iso),
        )
        turn_id = int(cur.lastrowid or 0)
        con.execute("UPDATE global_chat_conversations SET updated_at=? WHERE id=?", (now_iso, cid))

    try:
        layout = project_layout()
        add_dirs_plan = resolve_add_dirs(tool, resume=resume, layout=layout)
        prompt_text = (
            clean_text
            if resume
            else _render_prompt(con, c, clean_text, layout=layout, add_dirs_note=add_dirs_plan.note)
        )
        add_dirs_arg = list(add_dirs_plan.dirs) if add_dirs_plan.dirs else None
        handle = runner.launch(
            str(_work_dir()),
            prompt_text,
            f"global-chat-{cid}",
            resume=resume,
            split_stderr=True,
            add_dirs=add_dirs_arg,
            role="chat",
            stream_events=True,
        )
    except Exception as e:  # noqa: BLE001
        fail_iso = _now_iso(clock)
        with _write(con):
            cur = con.execute(
                "UPDATE global_chat_messages SET text=?, failed=1, finished_at=? WHERE id=? AND text IS NULL",
                (f"(에이전트를 시작하지 못했어요: {e})", fail_iso, turn_id),
            )
            if cur.rowcount:
                con.execute("UPDATE global_chat_conversations SET updated_at=? WHERE id=?", (fail_iso, cid))
        raise GlobalChatError(f"전역 대화 에이전트를 시작하지 못했어요: {e}", 500) from e

    stale_reason: str | None = None
    with _write(con):
        cur = con.execute(
            "UPDATE global_chat_messages SET handle=? WHERE id=? AND text IS NULL",
            (handle, turn_id),
        )
        if cur.rowcount:
            if not resume:
                con.execute(
                    "UPDATE global_chat_conversations SET session=NULL, tool=? WHERE id=?",
                    (tool, cid),
                )
        else:
            chat_exists = con.execute(
                "SELECT 1 FROM global_chat_conversations WHERE id=?",
                (cid,),
            ).fetchone()
            stale_reason = "stopped" if chat_exists else "deleted"
    if stale_reason == "deleted":
        runner.stop(handle)
        raise GlobalChatNotFound(f"전역 대화를 찾을 수 없어요: {cid}")
    if stale_reason == "stopped":
        runner.stop(handle)
        raise GlobalChatConflict("전역 대화 응답이 중단되었어요")
    return {
        "turn": turn_id,
        "chat_id": cid,
        "add_dirs_mode": add_dirs_plan.mode,
    }


def stop(
    con: sqlite3.Connection,
    chat_id: str,
    *,
    clock: datetime | ClockFn | None = None,
) -> dict[str, Any]:
    cid = _require_chat_id(chat_id)
    _load_chat_row(con, cid)
    pending = con.execute(
        """SELECT id, handle FROM global_chat_messages
           WHERE conversation_id=? AND role='assistant' AND text IS NULL ORDER BY id ASC""",
        (cid,),
    ).fetchall()

    now_iso = _now_iso(clock)
    for r in pending:
        handle = cast(str | None, r["handle"])
        if handle:
            runner.stop(handle)
        partial = (runner.last_message(handle, REPLY_LIMIT) or "").strip() if handle else ""
        reply = partial or "(중단했어요)"
        with _write(con):
            cur = con.execute(
                """UPDATE global_chat_messages
                   SET text=?, failed=1, finished_at=?
                   WHERE id=? AND text IS NULL""",
                (reply, now_iso, r["id"]),
            )
            if cur.rowcount:
                con.execute("UPDATE global_chat_conversations SET updated_at=? WHERE id=?", (now_iso, cid))
        if cur.rowcount and handle and (log := runner.log_path(handle)) is not None:
            try:
                Path(f"{log}.stopped").write_text("1", encoding="utf-8")
            except OSError:
                pass
    return get_chat(con, cid, finalize=False, clock=clock)


def delete_chat(con: sqlite3.Connection, chat_id: str) -> None:
    cid = _require_chat_id(chat_id)
    handles: list[str] = []
    with _write(con):
        _load_chat_row(con, cid)
        handles = [
            str(r["handle"])
            for r in con.execute(
                "SELECT handle FROM global_chat_messages WHERE conversation_id=? AND text IS NULL AND handle IS NOT NULL",
                (cid,),
            )
        ]
        con.execute("DELETE FROM global_chat_messages WHERE conversation_id=?", (cid,))
        con.execute("DELETE FROM global_chat_conversations WHERE id=?", (cid,))
    for handle in handles:
        runner.stop(handle)
