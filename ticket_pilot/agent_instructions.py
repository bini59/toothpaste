"""Native CLI instruction files that the dashboard can edit."""
from __future__ import annotations

import hashlib
import os
import stat
import threading
import uuid
from contextlib import ExitStack, contextmanager
from pathlib import Path

from .config_runtime import project_map

REPO_FILES = ("AGENTS.md", "AGENTS.override.md", "CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md",
              ".claude/AGENTS.md", "GEMINI.md", ".agents/AGENTS.md", ".agents/GEMINI.md")
MAX_FILE_BYTES = 4 * 1024 * 1024
_lock = threading.Lock()


class FileError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def _files(repo: str | None) -> dict[str, tuple[Path, str]]:
    home = Path.home()
    if repo is None:
        codex = Path(os.environ.get("CODEX_HOME") or home / ".codex").expanduser()
        claude = Path(os.environ.get("CLAUDE_CONFIG_DIR") or home / ".claude").expanduser()
        return {"Codex · AGENTS.md": (codex, "AGENTS.md"),
                "Codex · AGENTS.override.md": (codex, "AGENTS.override.md"),
                "Claude · CLAUDE.md": (claude, "CLAUDE.md"),
                **{f"Antigravity · {name}": (home / ".gemini", name)
                   for name in ("GEMINI.md", "AGENTS.md", "config/GEMINI.md", "config/AGENTS.md")}}
    entry = project_map()["repos"].get(repo)
    if not entry:
        raise FileError(404, "등록된 레포를 찾을 수 없어요")
    path = Path(entry["path"]).expanduser() if entry.get("path") else None
    if not path or not path.is_dir():
        raise FileError(404, "레포 설정에 저장된 체크아웃 폴더를 찾을 수 없어요")
    return {name: (path, name) for name in REPO_FILES}


def files(repo: str | None) -> list[str]:
    return list(_files(repo))


def _target(repo: str | None, name: str) -> tuple[Path, Path]:
    allowed = _files(repo)
    if name not in allowed:
        raise FileError(404, "편집할 수 있는 지침 파일을 선택하세요")
    base, relative = allowed[name]
    try:
        root = base.resolve()
        path = root / relative
        target = path.resolve()
    except RuntimeError as e:  # Path.resolve() on Python 3.11/3.12 for a symlink loop
        raise FileError(400, "지침 파일의 링크가 순환해요") from e
    # Allow links between the named files in one scope (e.g. CLAUDE.md -> AGENTS.md).
    paths = {root / rel for b, rel in allowed.values() if b == base}
    if target not in paths:
        raise FileError(400, "지침 파일의 링크가 편집 범위 밖을 가리켜요")
    return path, target


@contextmanager
def _directory(path: Path, *, create=False):
    # Walk the canonical path without following replacement links. Read and rename use the same parent fd.
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    with ExitStack() as stack:
        parent = os.open(path.anchor, flags)
        stack.callback(os.close, parent)
        for part in path.parts[1:]:
            if create:
                try:
                    os.mkdir(part, dir_fd=parent)
                except FileExistsError:
                    pass
            parent = os.open(part, flags, dir_fd=parent)
            stack.callback(os.close, parent)
        yield parent


def _read(parent: int, name: str) -> tuple[bytes | None, int]:
    try:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    except FileNotFoundError:
        return None, 0o600
    with os.fdopen(fd, "rb") as f:
        st = os.fstat(f.fileno())
        if not stat.S_ISREG(st.st_mode):
            raise FileError(400, "일반 Markdown 파일만 편집할 수 있어요")
        data = f.read(MAX_FILE_BYTES + 1)
        if len(data) > MAX_FILE_BYTES:
            raise FileError(400, "지침 파일은 4 MiB까지 편집할 수 있어요")
    return data, stat.S_IMODE(st.st_mode)


def _document(path: Path, target: Path, data: bytes | None) -> dict:
    try:
        content = (data or b"").decode("utf-8")
    except UnicodeDecodeError as e:
        raise FileError(400, "UTF-8 Markdown 파일만 편집할 수 있어요") from e
    # Include the target so a moved checkout or redirected link invalidates an open editor too.
    revision = hashlib.sha256(os.fsencode(target) + b"\0" + (b"missing" if data is None else b"file\0" + data))
    return {"path": str(path), "target": str(target), "content": content, "exists": data is not None,
            "revision": revision.hexdigest()}


def document(repo: str | None, name: str) -> dict:
    path, target = _target(repo, name)
    try:
        with _directory(target.parent) as parent:
            data, _ = _read(parent, target.name)
    except FileNotFoundError:
        data = None
    return _document(path, target, data)


def save(repo: str | None, name: str, content: str, revision: str) -> dict:
    try:
        data = content.encode("utf-8")
    except UnicodeEncodeError as e:
        raise FileError(400, "UTF-8로 저장할 수 없는 문자가 있어요") from e
    if len(data) > MAX_FILE_BYTES:
        raise FileError(400, "지침 파일은 4 MiB까지 편집할 수 있어요")
    with _lock:
        path, target = _target(repo, name)
        create = revision == _document(path, target, None)["revision"]
        conflict = "파일이 바뀌었어요. 파일을 다시 읽고 수정해 주세요"
        try:
            with _directory(target.parent, create=create) as parent:
                previous, mode = _read(parent, target.name)
                if _document(path, target, previous)["revision"] != revision:
                    raise FileError(409, conflict)
                if previous != data:
                    temp = f".tp-instructions-{uuid.uuid4().hex}"
                    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=parent)
                    try:
                        with os.fdopen(fd, "wb") as f:
                            f.write(data)
                            os.fchmod(f.fileno(), mode)
                        if _read(parent, target.name) != (previous, mode):
                            raise FileError(409, conflict)
                        os.replace(temp, target.name, src_dir_fd=parent, dst_dir_fd=parent)
                    finally:
                        try:
                            os.unlink(temp, dir_fd=parent)
                        except FileNotFoundError:
                            pass
        except FileNotFoundError as e:
            raise FileError(409, conflict) from e
        return _document(path, target, data)
