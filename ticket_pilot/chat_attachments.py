"""Shared attachment validation, safe storage, MIME typing, and prompt path formatting for project and global chat."""
from __future__ import annotations

import base64
import binascii
import mimetypes
import re
import uuid
from collections.abc import Sequence
from contextlib import ExitStack
from pathlib import Path
from typing import Any, cast

MAX_FILE = 20 * 1024 * 1024
MAX_FILES = 10
IMAGES = frozenset({"image/png", "image/jpeg", "image/gif", "image/webp"})
ARTIFACT_TYPES: dict[str, str] = {".html": "text/html", ".htm": "text/html", ".svg": "image/svg+xml"}
BAD_NAME_RE = re.compile(r'[\x00-\x1f\x7f/\\:*?"<>|]')


class AttachmentError(ValueError):
    """Validation or safe-storage failure for chat attachments."""


def mime_type(name: str) -> str:
    ext = Path(name).suffix.lower()
    if ext in ARTIFACT_TYPES:
        return ARTIFACT_TYPES[ext]
    return mimetypes.guess_type(name)[0] or "application/octet-stream"


def check_file_count(files: object, existing: int = 0, *, max_files: int = MAX_FILES) -> None:
    if not isinstance(files, list) or existing + len(cast(list[Any], files)) > max_files:
        raise AttachmentError(f"첨부는 메시지 하나에 {max_files}개까지 보낼 수 있어요")


def prepare_files(
    files: object,
    *,
    max_file: int = MAX_FILE,
    max_files: int = MAX_FILES,
) -> list[tuple[str, bytes]]:
    """Validate browser uploads ({name, data} base64 dicts) or CLI Paths before taking a DB write lock."""
    check_file_count(files, max_files=max_files)
    file_list = cast(list[Any], files)
    todo: list[tuple[str, bytes]] = []
    for f in file_list:
        if isinstance(f, Path):
            raw_name: object = f.name
        elif isinstance(f, dict):
            raw_name = cast(dict[str, Any], f).get("name")
        else:
            raw_name = None
        name = raw_name.strip() if isinstance(raw_name, str) else ""
        if (
            not name
            or name.startswith(".")
            or len(name) > 120
            or len(name.encode("utf-8")) > 240
            or BAD_NAME_RE.search(name)
        ):
            raise AttachmentError(
                f"잘못된 파일 이름이에요: {str(name)[:120]!r} (/ \\ : * ? \" < > | 와 제어 문자, "
                "점으로 시작하는 이름은 쓸 수 없어요)"
            )
        try:
            if isinstance(f, Path):
                if not f.is_file():
                    raise AttachmentError(f"{f}: 첨부할 일반 파일을 찾을 수 없어요")
                with f.open("rb") as src:
                    data = src.read(max_file + 1)
            else:
                raw_data = cast(dict[str, Any], f).get("data")
                if raw_data is None:
                    raw_data = ""
                if not isinstance(raw_data, str):
                    raise TypeError("data must be base64 string")
                data = base64.b64decode(raw_data, validate=True)
        except AttachmentError:
            raise
        except (binascii.Error, OSError, ValueError, TypeError):
            raise AttachmentError(f"{name}: 파일 내용을 읽지 못했어요") from None
        if len(data) > max_file:
            raise AttachmentError(f"{name}: 파일이 너무 커요 (파일당 {max_file // 1048576}MB까지)")
        todo.append((name, data))
    return todo


def save_files(
    upload_dir: Path,
    files: Sequence[tuple[str, bytes]],
    rollback: ExitStack,
) -> list[dict[str, Any]]:
    """Write validated files into upload_dir, registering unlink callbacks on rollback."""
    if not files:
        return []
    if upload_dir.is_symlink():
        raise AttachmentError("잘못된 대화 첨부 폴더예요")
    upload_dir.mkdir(parents=True, exist_ok=True)
    out: list[dict[str, Any]] = []
    for name, data in files:
        stored = f"{uuid.uuid4().hex[:8]}-{name.replace(',', '_')}"  # codex splits --image values on commas
        path = upload_dir / stored
        with path.open("xb") as dest:
            rollback.callback(path.unlink, missing_ok=True)
            dest.write(data)
        out.append({
            "name": name,
            "file": stored,
            "size": len(data),
            "type": mime_type(name),
        })
    return out


def safe_file_path(upload_dir: Path, name: str) -> Path | None:
    """Resolve an uploaded file inside upload_dir, blocking path traversal, null bytes, and symlinks."""
    if upload_dir.is_symlink() or not name or "\x00" in name or "/" in name or "\\" in name:
        return None
    try:
        d_resolved = upload_dir.resolve()
        f = (upload_dir / name).resolve()
        return f if f.parent == d_resolved and f.is_file() else None
    except (OSError, ValueError):
        return None


def with_files(text: str, upload_dir: Path, atts: Sequence[dict[str, Any]]) -> str:
    """Format the message text with absolute attachment paths for the agent prompt."""
    if not atts:
        return text
    d = upload_dir.resolve()
    lines = "\n".join(
        f"- {d / str(a['file'])}" + (" (이미지)" if a.get("type") in IMAGES else "")
        for a in atts
    )
    return (f"{text}\n\n" if text else "") + (
        "첨부 파일 (사용자가 이 메시지에 붙인 파일, Read 도구로 직접 열어 확인하세요; "
        f"이미지는 내용을 보고 답하세요):\n{lines}"
    )


def image_paths(upload_dir: Path, atts: Sequence[dict[str, Any]]) -> list[str]:
    """Absolute paths of image attachments for runners that accept --image."""
    if not atts:
        return []
    d = upload_dir.resolve()
    return [str(d / str(a["file"])) for a in atts if a.get("type") in IMAGES]
