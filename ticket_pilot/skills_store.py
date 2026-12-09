"""Store, read, validate, package, and modify standalone agent skill directories."""
from __future__ import annotations

import base64
import binascii
import hashlib
import io
import os
import re
import shutil
import stat
import tempfile
import threading
import zipfile
import zlib
from collections.abc import Iterator, Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .config_runtime import project_map  # pyright: ignore[reportUnknownVariableType]

MAX_MARKDOWN = 256 * 1024
MAX_PACKAGE = 10 * 1024 * 1024
MAX_FILES = 256
LOCK = threading.Lock()


class SkillError(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


def _directory(path: Path, *, create: bool = False) -> bool:
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        if create:
            path.mkdir(exist_ok=True)
            return _directory(path)
        return False
    if not stat.S_ISDIR(mode):
        raise SkillError(f"{path}: 일반 폴더를 사용해 주세요", 409)
    return True


def _under(base: Path, parts: tuple[str, ...], *, create: bool = False) -> Path | None:
    for part in parts:
        base /= part
        if not _directory(base, create=create):
            return None
    return base


@dataclass(frozen=True)
class Location:
    key: str
    base: Path
    parent: str
    shared: bool = False

    @property
    def active(self) -> Path:
        return self.base / self.parent / "skills"

    def folder(self, enabled: bool, *, create: bool = False) -> Path | None:
        root = self.active if enabled else self.active.with_name("skills.disabled")
        return _under(self.base, root.relative_to(self.base).parts, create=create)


def _config_location(key: str, env: str, home: Path) -> Location:
    path = Path(os.environ.get(env) or home / f".{key}").expanduser().resolve()
    anchor = Path(path.anchor)
    return Location(key, anchor, str(path.relative_to(anchor)))


def locations_for(agent: str, repo: str | None) -> list[Location]:
    if agent not in ("codex", "claude", "agy"):
        raise SkillError("에이전트를 선택해 주세요")
    if repo is not None:
        config = project_map()["repos"].get(repo, {})
        path = config.get("path")
        if not path:
            raise SkillError("등록된 저장소를 선택해 주세요", 404)
        base = Path(path).expanduser().resolve()
        if not base.is_dir():
            raise SkillError("등록된 저장소의 체크아웃 폴더를 찾을 수 없어요", 404)
        if agent == "claude":
            return [Location("claude", base, ".claude")]
        shared = Location("agents", base, ".agents", shared=True)
        if agent == "agy":
            return [shared, Location("agent", base, ".agent")]
        return [shared, Location("codex", base, ".codex")]

    home = Path.home().resolve()
    if agent == "claude":
        return [_config_location("claude", "CLAUDE_CONFIG_DIR", home)]
    if agent == "codex":
        return [Location("agents", home, ".agents"), _config_location("codex", "CODEX_HOME", home)]
    return [
        Location("config", home, ".gemini/config"),
        Location("cli", home, ".gemini/antigravity-cli"),
        Location("gemini", home, ".gemini"),
    ]


def valid_name(value: str) -> bool:
    return bool(value and not value.startswith(".") and not re.search(r"[/\\\x00-\x1f\x7f\ud800-\udfff]", value)
                and len(value.encode()) <= 255)


def path_exists(path: Path) -> bool:
    return os.path.lexists(path)


def _markdown(content: bytes) -> str:
    if len(content) > MAX_MARKDOWN:
        raise SkillError("SKILL.md는 256KB까지 저장할 수 있어요", 413)
    try:
        return content.decode("utf-8")
    except UnicodeError:
        raise SkillError("SKILL.md는 UTF-8 파일이어야 해요") from None


def _revision(info: os.stat_result, data: bytes) -> str:
    fingerprint = f"{info.st_dev}:{info.st_ino}:{info.st_mtime_ns}:".encode()
    return hashlib.sha256(fingerprint + data).hexdigest()


@dataclass(frozen=True)
class Snapshot:
    revision: str
    content: str | None = None
    mode: int = 0
    linked: bool = False
    error: str | None = None


def _read(path: Path) -> Snapshot:
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        raise SkillError("스킬 파일을 찾을 수 없어요", 404) from None
    with os.fdopen(fd, "rb") as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode):
            raise SkillError("SKILL.md는 일반 파일이어야 해요", 409)
        data = file.read(MAX_MARKDOWN + 1)
    revision = _revision(info, data)
    mode = stat.S_IMODE(info.st_mode) & 0o777
    try:
        return Snapshot(revision, content=_markdown(data), mode=mode)
    except SkillError as error:
        return Snapshot(revision, mode=mode, error=str(error))


def _location(locations: list[Location], key: str) -> Location:
    for location in locations:
        if location.key == key:
            return location
    raise SkillError("스킬 위치를 선택해 주세요")


def _package(location: Location, name: str, enabled: bool, *, nested: bool) -> Path:
    part_list = name.split("/")
    if not part_list or not all(map(valid_name, part_list)) or (len(part_list) > 1 and not nested):
        raise SkillError("스킬 폴더 이름을 확인해 주세요")
    root = location.folder(enabled)
    parent = _under(root, tuple(part_list[:-1])) if root is not None else None
    if parent is None:
        raise SkillError("스킬을 찾을 수 없어요. 목록을 다시 불러와 주세요", 404)
    package = parent / part_list[-1]
    if not (package.is_symlink() or _directory(package)):
        raise SkillError("스킬을 찾을 수 없어요. 목록을 다시 불러와 주세요", 404)
    return package


def _package_revision(package: Path, info: os.stat_result, manifest_revision: str) -> str:
    if stat.S_ISLNK(info.st_mode):
        return manifest_revision

    def raise_walk_error(error: OSError) -> None:
        raise error

    revision = hashlib.sha256(manifest_revision.encode("ascii"))
    # Renaming the package for activation changes the root's ctime on Linux.
    revision.update(f"{info.st_dev}:{info.st_ino}:{info.st_mode}:{info.st_mtime_ns}\0".encode("ascii"))
    for directory, dirs, files, fd in os.fwalk(package, onerror=raise_walk_error, follow_symlinks=False):
        relative = os.path.relpath(directory, package)
        dirs.sort()
        for name in sorted(dirs + files):
            entry = os.stat(name, dir_fd=fd, follow_symlinks=False)
            revision.update(os.fsencode(os.path.join(relative, name)) + b"\0")
            # ctime covers in-place edits even when the writer restores mtime.
            revision.update(f"{entry.st_dev}:{entry.st_ino}:{entry.st_mode}:{entry.st_size}:"
                            f"{entry.st_mtime_ns}:{entry.st_ctime_ns}\0".encode("ascii"))
    return revision.hexdigest()


def _read_manifest(package: Path, info: os.stat_result) -> Snapshot:
    if stat.S_ISLNK(info.st_mode):
        return Snapshot(_revision(info, os.fsencode(os.readlink(package))), linked=True)
    if not stat.S_ISDIR(info.st_mode):
        raise SkillError("스킬 폴더를 찾을 수 없어요", 404)
    return _read(package / "SKILL.md")


def _inventory(root: Path, *, nested: bool) -> Iterator[tuple[str, bool]]:
    parents = [root]
    while parents:
        for child in parents.pop().iterdir():
            if not valid_name(child.name):
                continue
            if child.is_symlink():
                yield child.relative_to(root).as_posix(), True
            elif child.is_dir():
                manifest = child / "SKILL.md"
                if not manifest.is_symlink() and manifest.is_file():
                    yield child.relative_to(root).as_posix(), False
                elif nested:
                    parents.append(child)


def list_skills(agent: str, repo: str | None) -> dict[str, Any]:
    locations: list[dict[str, Any]] = []
    items: list[dict[str, Any]] = []
    with LOCK:
        for location in locations_for(agent, repo):
            entry: dict[str, Any] = {"id": location.key, "path": str(location.active), "shared": location.shared}
            locations.append(entry)
            try:
                for enabled in (True, False):
                    root = location.folder(enabled)
                    if root is None:
                        continue
                    for name, linked in sorted(_inventory(root, nested=agent == "codex"), key=lambda item: item[0].casefold()):
                        items.append({"location": location.key, "name": name, "enabled": enabled,
                                      **({"linked": True} if linked else {})})
            except (SkillError, OSError) as error:
                entry["error"] = str(error)
    return {"locations": locations, "skills": items}


def read_skill(agent: str, repo: str | None, key: str, name: str, enabled: bool) -> dict[str, Any]:
    with LOCK:
        location = _location(locations_for(agent, repo), key)
        package = _package(location, name, enabled, nested=agent == "codex")
        info = package.lstat()
        snapshot = _read_manifest(package, info)
        try:
            revision: str | None = _package_revision(package, info, snapshot.revision)
        except OSError:
            # The editor can still use the manifest when the package cannot be scanned.
            revision = None
        return {"content": snapshot.content, "content_revision": snapshot.revision,
                "revision": revision, "path": str(package / "SKILL.md"),
                "linked": snapshot.linked, "content_error": snapshot.error}


def _content(value: object, agent: str, *, shared: bool = False) -> bytes:
    if not isinstance(value, str) or not value.strip() or "\0" in value:
        raise SkillError("SKILL.md 내용을 입력해 주세요")
    try:
        data = value.encode("utf-8")
    except UnicodeError:
        raise SkillError("SKILL.md는 UTF-8 파일이어야 해요") from None
    _markdown(data)
    required: set[str] = {"name", "description"} if agent == "codex" or shared else {"description"} if agent == "agy" else set()
    if required:
        lines = value.removeprefix("\ufeff").splitlines()
        close = next((i for i, line in enumerate(lines[1:], 1) if line.rstrip() in ("---", "...")), 0)
        if lines[0].rstrip() == "---" and close:
            for key in tuple(required):
                # Check the presence of the required keys. The CLI validates YAML and interprets the field values.
                if re.search(rf"""(?m)^(?:{key}|"{key}"|'{key}')[ \t]*:[ \t]*(?:[^\r\n# \t]|\r?\n[ \t]+\S)""",
                             "\n".join(lines[1:close])):
                    required.remove(key)
        if required:
            raise SkillError(f"SKILL.md 상단의 YAML에 {', '.join(sorted(required))}을(를) 입력해 주세요")
    return data


def _unpack(encoded: object, package: Path, agent: str, *, shared: bool) -> None:
    if not isinstance(encoded, str) or len(encoded) > 4 * ((MAX_PACKAGE + 2) // 3):
        raise SkillError("ZIP 파일은 10MB까지 설치할 수 있어요", 413)
    try:
        data = base64.b64decode(encoded, validate=True)
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            files = archive.infolist()
            if (len(data) > MAX_PACKAGE or len(files) > MAX_FILES
                    or sum(item.file_size for item in files) > MAX_PACKAGE):
                raise SkillError("ZIP은 압축을 풀었을 때 10MB, 256개 항목까지 설치할 수 있어요", 413)
            entries: dict[tuple[str, ...], zipfile.ZipInfo] = {}
            for item in files:
                parts = tuple(item.orig_filename.removesuffix("/").split("/"))
                mode = item.external_attr >> 16
                if (any(not part or part in (".", "..") or part.casefold() == ".git"
                        or re.search(r"[:\\\x00-\x1f\x7f]", part) for part in parts)
                        or stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR)
                        or parts in entries):
                    raise SkillError("ZIP에 사용할 수 없는 경로 또는 파일이 있어요")
                if parts[0] == "__MACOSX" or parts[-1] == ".DS_Store":
                    continue
                entries[parts] = item

            if ("SKILL.md",) not in entries:
                wrappers = {parts[0] for parts in entries}
                if len(wrappers) != 1:
                    raise SkillError("ZIP 하나에 SKILL.md가 있는 스킬 폴더 하나를 넣어 주세요")
                entries = {parts[1:]: item for parts, item in entries.items() if len(parts) > 1}
            manifest = entries.get(("SKILL.md",))
            if not manifest or manifest.is_dir():
                raise SkillError("ZIP에 SKILL.md 파일을 넣어 주세요")
            if manifest.file_size > MAX_MARKDOWN:
                raise SkillError("SKILL.md는 256KB까지 저장할 수 있어요", 413)
            _content(_markdown(archive.read(manifest)), agent, shared=shared)
            for parts, item in entries.items():
                dest = package.joinpath(*parts)
                if item.is_dir():
                    dest.mkdir(parents=True, exist_ok=True)
                    continue
                dest.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(item) as source, dest.open("xb") as target:
                    shutil.copyfileobj(source, target)
                if (item.external_attr >> 16) & stat.S_IXUSR:
                    dest.chmod(0o755)
    except (binascii.Error, zipfile.BadZipFile, zlib.error, RuntimeError, ValueError, FileExistsError, NotADirectoryError) as error:
        raise SkillError("ZIP 구조를 읽을 수 없어요") from error


def _install(location: Location, name: str, agent: str, body: Mapping[str, Any]) -> None:
    if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", name) or len(name) > 64:
        raise SkillError("스킬 이름은 영문 소문자·숫자·하이픈으로 64자까지 입력해 주세요")
    for enabled in (True, False):
        existing_root = location.folder(enabled)
        if existing_root is not None and path_exists(existing_root / name):
            raise SkillError("같은 이름의 스킬 폴더가 이미 있어요", 409)
    root = location.folder(True, create=True)
    if root is None:
        raise SkillError("스킬 폴더를 만들 수 없어요", 500)
    with tempfile.TemporaryDirectory(prefix=".tp-skill-", dir=root.parent) as tmp:
        package = Path(tmp) / name
        package.mkdir()
        if "archive" in body:
            _unpack(body["archive"], package, agent, shared=location.shared)
        else:
            (package / "SKILL.md").write_bytes(_content(body.get("content"), agent, shared=location.shared))
        package.rename(root / name)


def save_atomic(path: Path, data: bytes, mode: int) -> None:
    file = tempfile.NamedTemporaryFile(dir=path.parent, prefix=".tp-skill-", delete=False)
    tmp = Path(file.name)
    try:
        with file:
            file.write(data)
            os.fchmod(file.fileno(), mode)
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


def change_skill(agent: str, repo: str | None, key: str, name: str, body: Mapping[str, Any]) -> None:
    action = body.get("action")
    with LOCK:
        location = _location(locations_for(agent, repo), key)
        if action == "install":
            _install(location, name, agent, body)
            return
        enabled = body.get("enabled")
        if type(enabled) is not bool or action not in ("save", "toggle", "delete"):
            raise SkillError("스킬 작업과 상태를 확인해 주세요")
        package = _package(location, name, enabled, nested=agent == "codex")
        info = package.lstat()
        snapshot = _read_manifest(package, info)
        revision = snapshot.revision if action == "save" else _package_revision(package, info, snapshot.revision)
        if body.get("revision") != revision:
            raise SkillError("스킬 내용이 변경됐어요. 다시 열어 주세요", 409)
        if action == "save":
            if snapshot.linked:
                raise SkillError("연결된 스킬의 본문은 원본 폴더에서 편집해 주세요", 409)
            save_atomic(package / "SKILL.md", _content(body.get("content"), agent, shared=location.shared), snapshot.mode)
        elif action == "delete":
            if snapshot.linked:
                package.unlink()
            else:
                shutil.rmtree(package)
        else:
            root = location.folder(not enabled, create=True)
            if root is None:
                raise SkillError("스킬 폴더를 만들 수 없어요", 500)
            parent = _under(root, tuple(name.split("/")[:-1]), create=True)
            if parent is None:
                raise SkillError("스킬 폴더를 만들 수 없어요", 500)
            destination = parent / package.name
            if path_exists(destination):
                raise SkillError("옮길 위치에 같은 이름의 스킬 폴더가 이미 있어요", 409)
            package.rename(destination)
