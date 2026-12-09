"""Manage standalone agent skill packages and bundled skill synchronization."""

import base64
import binascii
import difflib
import errno
import hashlib
import io
import json
import os
import re
import shutil
import sqlite3
import stat
import tempfile
import threading
import zipfile
import zlib
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

from . import config_runtime
from . import runtime
from .storage import config_io
from .config_runtime import project_map

MAX_MARKDOWN = 256 * 1024
MAX_PACKAGE = 10 * 1024 * 1024
MAX_FILES = 256
LOCK = threading.Lock()
BUNDLED_ROOT = runtime.ROOT / "skills_bundled"
SYNC_MANIFEST = ".tp-bundled-manifest.json"
SYNC_AGENTS = ("codex", "claude", "agy")
RO_ERRNOS = frozenset({errno.EROFS, errno.EACCES, errno.EPERM})
HOST_SYNC_HINT = "읽기 전용 마운트 경로라 건너뛰었어요. 호스트에서 `tp skills sync`를 실행하세요."
_DIFF_MAX_LINES = 60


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


def _locations(agent: str, repo: str | None) -> list[Location]:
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


def _name(value: str) -> bool:
    return bool(value and not value.startswith(".") and not re.search(r"[/\\\x00-\x1f\x7f\ud800-\udfff]", value)
                and len(value.encode()) <= 255)


def _exists(path: Path) -> bool:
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
    parts = tuple(name.split("/"))
    if not all(map(_name, parts)) or (len(parts) > 1 and not nested):
        raise SkillError("스킬 폴더 이름을 확인해 주세요")
    root = location.folder(enabled)
    parent = _under(root, parts[:-1]) if root is not None else None
    if parent is None:
        raise SkillError("스킬을 찾을 수 없어요. 목록을 다시 불러와 주세요", 404)
    package = parent / parts[-1]
    if not (package.is_symlink() or _directory(package)):
        raise SkillError("스킬을 찾을 수 없어요. 목록을 다시 불러와 주세요", 404)
    return package


def _package_revision(package: Path, info: os.stat_result, manifest_revision: str) -> str:
    if stat.S_ISLNK(info.st_mode):
        return manifest_revision

    def raise_walk_error(error):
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


def _inventory(root: Path, *, nested: bool):
    parents = [root]
    while parents:
        for child in parents.pop().iterdir():
            if not _name(child.name):
                continue
            if child.is_symlink():
                yield child.relative_to(root).as_posix(), True
            elif child.is_dir():
                manifest = child / "SKILL.md"
                if not manifest.is_symlink() and manifest.is_file():
                    yield child.relative_to(root).as_posix(), False
                elif nested:
                    parents.append(child)


def list_skills(agent: str, repo: str | None) -> dict:
    locations, items = [], []
    with LOCK:
        for location in _locations(agent, repo):
            entry = {"id": location.key, "path": str(location.active), "shared": location.shared}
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


def read_skill(agent: str, repo: str | None, key: str, name: str, enabled: bool) -> dict:
    with LOCK:
        location = _location(_locations(agent, repo), key)
        package = _package(location, name, enabled, nested=agent == "codex")
        info = package.lstat()
        snapshot = _read_manifest(package, info)
        try:
            revision = _package_revision(package, info, snapshot.revision)
        except OSError:
            # The editor can still use the manifest when the package cannot be scanned.
            revision = None
        return {"content": snapshot.content, "content_revision": snapshot.revision,
                "revision": revision, "path": str(package / "SKILL.md"),
                "linked": snapshot.linked, "content_error": snapshot.error}


def _content(value, agent: str, *, shared: bool = False) -> bytes:
    if not isinstance(value, str) or not value.strip() or "\0" in value:
        raise SkillError("SKILL.md 내용을 입력해 주세요")
    try:
        data = value.encode("utf-8")
    except UnicodeError:
        raise SkillError("SKILL.md는 UTF-8 파일이어야 해요") from None
    _markdown(data)
    required = {"name", "description"} if agent == "codex" or shared else {"description"} if agent == "agy" else set()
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


def _unpack(encoded, package: Path, agent: str, *, shared: bool):
    if not isinstance(encoded, str) or len(encoded) > 4 * ((MAX_PACKAGE + 2) // 3):
        raise SkillError("ZIP 파일은 10MB까지 설치할 수 있어요", 413)
    try:
        data = base64.b64decode(encoded, validate=True)
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            files = archive.infolist()
            if (len(data) > MAX_PACKAGE or len(files) > MAX_FILES
                    or sum(item.file_size for item in files) > MAX_PACKAGE):
                raise SkillError("ZIP은 압축을 풀었을 때 10MB, 256개 항목까지 설치할 수 있어요", 413)
            entries = {}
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


def _install(location: Location, name: str, agent: str, body: dict):
    if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", name) or len(name) > 64:
        raise SkillError("스킬 이름은 영문 소문자·숫자·하이픈으로 64자까지 입력해 주세요")
    for enabled in (True, False):
        root = location.folder(enabled)
        if root is not None and _exists(root / name):
            raise SkillError("같은 이름의 스킬 폴더가 이미 있어요", 409)
    root = location.folder(True, create=True)
    with tempfile.TemporaryDirectory(prefix=".tp-skill-", dir=root.parent) as tmp:
        package = Path(tmp) / name
        package.mkdir()
        if "archive" in body:
            _unpack(body["archive"], package, agent, shared=location.shared)
        else:
            (package / "SKILL.md").write_bytes(_content(body.get("content"), agent, shared=location.shared))
        package.rename(root / name)


def _save(path: Path, data: bytes, mode: int):
    file = tempfile.NamedTemporaryFile(dir=path.parent, prefix=".tp-skill-", delete=False)
    tmp = Path(file.name)
    try:
        with file:
            file.write(data)
            os.fchmod(file.fileno(), mode)
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


def change_skill(agent: str, repo: str | None, key: str, name: str, body: dict):
    action = body.get("action")
    with LOCK:
        location = _location(_locations(agent, repo), key)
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
            _save(package / "SKILL.md", _content(body.get("content"), agent, shared=location.shared), snapshot.mode)
        elif action == "delete":
            if snapshot.linked:
                package.unlink()
            else:
                shutil.rmtree(package)
        else:
            root = location.folder(not enabled, create=True)
            parent = _under(root, tuple(name.split("/")[:-1]), create=True)
            destination = parent / package.name
            if _exists(destination):
                raise SkillError("옮길 위치에 같은 이름의 스킬 폴더가 이미 있어요", 409)
            package.rename(destination)


def _valid_skill_dir(path: Path) -> bool:
    if path.is_symlink() or not path.is_dir() or not _name(path.name):
        return False
    manifest = path / "SKILL.md"
    return not manifest.is_symlink() and manifest.is_file()


def available_bundled_packs(bundled_root: Path | None = None) -> tuple[str, ...]:
    """Return sorted names of bundled skill packs available under `bundled_root`."""
    root = Path(bundled_root) if bundled_root is not None else BUNDLED_ROOT
    if not root.is_dir():
        return ()
    packs = []
    for child in sorted(root.iterdir(), key=lambda p: p.name):
        if child.is_symlink() or not child.is_dir() or child.name.startswith("."):
            continue
        if any(_valid_skill_dir(entry) for entry in child.iterdir()):
            packs.append(child.name)
    return tuple(packs)


def _configured_bundled_packs() -> list[str]:
    """Read configured `global.skills.bundled`, falling back to read-only SQLite or defaults."""
    try:
        raw = (config_runtime.settings().get("skills") or {}).get("bundled", [])
        if isinstance(raw, list):
            return [str(x) for x in raw]
    except (sqlite3.OperationalError, OSError):
        db_path = Path(runtime.DB_PATH)
        if db_path.is_file():
            con = None
            try:
                con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
                con.row_factory = sqlite3.Row
                raw = ((config_io.effective_config(config_io.read_config(con))["settings"].get("skills") or {}).get("bundled", []))
                if isinstance(raw, list):
                    return [str(x) for x in raw]
            except (sqlite3.Error, OSError, KeyError, TypeError):
                pass
            finally:
                if con is not None:
                    con.close()
    return list(config_io.DEFAULT_SETTINGS["skills"]["bundled"])


def _dir_file_hashes(directory: Path) -> dict[str, str] | None:
    """Hash all regular files under `directory`; return None if unreadable, missing, a symlink, or containing symlinks/special files."""
    if directory.is_symlink() or not directory.is_dir():
        return None
    hashes: dict[str, str] = {}
    walk_errors: list[OSError] = []
    for top, dirs, files in os.walk(directory, onerror=walk_errors.append, followlinks=False):
        if walk_errors:
            return None
        top_path = Path(top)
        for name in dirs:
            entry = top_path / name
            if entry.is_symlink():
                return None
        dirs[:] = sorted(d for d in dirs if d != "__MACOSX")
        for name in sorted(files):
            if name == ".DS_Store":
                continue
            entry = top_path / name
            try:
                info = entry.lstat()
                if not stat.S_ISREG(info.st_mode):
                    return None
                data = entry.read_bytes()
            except OSError:
                return None
            rel = entry.relative_to(directory).as_posix()
            hashes[rel] = hashlib.sha256(data).hexdigest()
    if walk_errors:
        return None
    return hashes


def _tree_digest(hashes: dict[str, str]) -> str:
    payload = "".join(f"{k}\0{v}\n" for k, v in sorted(hashes.items())).encode("utf-8")
    return hashlib.sha256(payload).hexdigest()


def _bundled_skills(packs: Sequence[str], bundled_root: Path) -> list[tuple[str, str, Path, dict[str, str], str]]:
    """Collect `(pack, skill_name, src_dir, file_hashes, tree_digest)` in pack order (first pack wins)."""
    seen: set[str] = set()
    items: list[tuple[str, str, Path, dict[str, str], str]] = []
    for pack in packs:
        if not _name(pack):
            raise SkillError(f"번들 스킬 팩 이름이 올바르지 않아요: {pack}")
        pack_dir = bundled_root / pack
        if not pack_dir.is_dir() or pack_dir.is_symlink():
            raise SkillError(f"번들 스킬 팩을 찾을 수 없어요: {pack}", 404)
        for entry in sorted(pack_dir.iterdir(), key=lambda p: p.name):
            if not _valid_skill_dir(entry):
                continue
            if entry.name in seen:
                continue
            hashes = _dir_file_hashes(entry)
            if hashes is None or "SKILL.md" not in hashes:
                raise SkillError(f"번들 스킬 구성을 읽을 수 없어요: {pack}/{entry.name}", 500)
            seen.add(entry.name)
            items.append((pack, entry.name, entry, hashes, _tree_digest(hashes)))
    return items


def global_sync_targets() -> list[tuple[str, Location, tuple[Location, ...]]]:
    """Resolve deduplicated global `(agent, primary_location, secondary_locations)` sync targets."""
    targets: list[tuple[str, Location, tuple[Location, ...]]] = []
    seen_paths: set[Path] = set()
    for agent in SYNC_AGENTS:
        locs = _locations(agent, None)
        primary, secondary = locs[0], tuple(locs[1:])
        resolved = Path(os.path.abspath(primary.active))
        if resolved in seen_paths:
            continue
        seen_paths.add(resolved)
        targets.append((agent, primary, secondary))
    return targets


def _load_manifest(target_dir: Path) -> dict:
    path = target_dir / SYNC_MANIFEST
    if path.is_symlink() or not path.is_file():
        return {"version": 1, "skills": {}}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"version": 1, "skills": {}}
    if not isinstance(data, dict) or not isinstance(data.get("skills"), dict):
        return {"version": 1, "skills": {}}
    return {"version": 1, "skills": dict(data["skills"])}


def _write_manifest(target_dir: Path, manifest: dict) -> None:
    payload = (json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode("utf-8")
    _save(target_dir / SYNC_MANIFEST, payload, 0o644)


def _is_readonly_path(path: Path) -> bool:
    for probe in (path, *path.parents):
        if not os.path.lexists(probe):
            continue
        st_rdonly = getattr(os, "ST_RDONLY", 0)
        if st_rdonly and hasattr(os, "statvfs"):
            try:
                if os.statvfs(probe).f_flag & st_rdonly:
                    return True
            except OSError:
                pass
        return not os.access(probe, os.W_OK)
    return False


def _probe_writable(target_dir: Path) -> bool:
    if _is_readonly_path(target_dir):
        return False
    try:
        target_dir.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=target_dir, prefix=".tp-probe-", delete=True):
            pass
    except OSError as error:
        if error.errno in RO_ERRNOS:
            return False
        raise
    return True


def _copy_skill_tree(src: Path, dst: Path) -> None:
    for top, dirs, files in os.walk(src, followlinks=False):
        top_path = Path(top)
        rel = top_path.relative_to(src)
        dirs[:] = sorted(d for d in dirs if d != "__MACOSX")
        out_dir = dst / rel
        out_dir.mkdir(parents=True, exist_ok=True)
        for name in sorted(files):
            if name == ".DS_Store":
                continue
            src_file = top_path / name
            dst_file = out_dir / name
            shutil.copyfile(src_file, dst_file)
            mode = 0o755 if (src_file.lstat().st_mode & stat.S_IXUSR) else 0o644
            dst_file.chmod(mode)


def _install_bundled_skill(src: Path, dest: Path) -> None:
    with tempfile.TemporaryDirectory(prefix=".tp-sync-", dir=dest.parent) as tmp:
        staged = Path(tmp) / dest.name
        staged.mkdir()
        _copy_skill_tree(src, staged)
        staged.rename(dest)


def _replace_bundled_skill(src: Path, dest: Path) -> None:
    with tempfile.TemporaryDirectory(prefix=".tp-sync-", dir=dest.parent) as tmp:
        tmp_dir = Path(tmp)
        staged = tmp_dir / "new"
        backup = tmp_dir / "old"
        staged.mkdir()
        _copy_skill_tree(src, staged)
        dest.rename(backup)
        try:
            staged.rename(dest)
        except BaseException:
            if backup.exists() and not _exists(dest):
                backup.rename(dest)
            raise


def _skill_diff(src_dir: Path, dest_dir: Path, pack: str, skill_name: str) -> str:
    if dest_dir.is_symlink():
        return "심볼릭 링크로 연결된 기존 스킬이라 건너뛰어요"
    if not dest_dir.is_dir():
        return "폴더가 아닌 기존 항목이라 건너뛰어요"
    dest_hashes = _dir_file_hashes(dest_dir)
    if dest_hashes is None:
        return "읽을 수 없거나 심볼릭 링크/특수 파일이 포함된 기존 스킬이라 건너뛰어요"
    src_hashes = _dir_file_hashes(src_dir) or {}
    notes: list[str] = []
    extra = sorted(set(dest_hashes) - set(src_hashes))
    missing = sorted(set(src_hashes) - set(dest_hashes))
    changed_other = sorted(
        k for k in (set(src_hashes) & set(dest_hashes)) - {"SKILL.md"} if src_hashes[k] != dest_hashes[k]
    )
    if extra:
        notes.append(f"추가 파일: {', '.join(extra)}")
    if missing:
        notes.append(f"빠진 파일: {', '.join(missing)}")
    if changed_other:
        notes.append(f"변경된 파일: {', '.join(changed_other)}")

    src_md = src_dir / "SKILL.md"
    dst_md = dest_dir / "SKILL.md"
    diff_lines: list[str] = []
    if not dst_md.is_symlink() and dst_md.is_file():
        try:
            src_text = src_md.read_text(encoding="utf-8")
            dst_text = dst_md.read_text(encoding="utf-8")
            if src_text != dst_text:
                diff_lines = list(
                    difflib.unified_diff(
                        dst_text.splitlines(keepends=True),
                        src_text.splitlines(keepends=True),
                        fromfile=f"installed/{skill_name}/SKILL.md",
                        tofile=f"{pack}/{skill_name}/SKILL.md",
                    )
                )
        except UnicodeError:
            notes.append("SKILL.md가 UTF-8이 아니에요")
        except OSError as error:
            notes.append(f"SKILL.md를 읽을 수 없어요 ({error.strerror or error})")
    else:
        notes.append("SKILL.md 없음")

    parts: list[str] = []
    if notes:
        parts.append("; ".join(notes))
    if diff_lines:
        if len(diff_lines) > _DIFF_MAX_LINES:
            shown = "".join(diff_lines[:_DIFF_MAX_LINES]).rstrip("\n")
            parts.append(f"{shown}\n... (이하 {len(diff_lines) - _DIFF_MAX_LINES}줄 생략)")
        else:
            parts.append("".join(diff_lines).rstrip("\n"))
    return "\n".join(parts) or "내용이 달라 건너뛰어요"


def _skill_disabled_in_locations(skill_name: str, primary: Location, secondary: tuple[Location, ...]) -> bool:
    for loc in (primary, *secondary):
        if _exists(loc.active.with_name("skills.disabled") / skill_name):
            return True
    return False


def _skill_exists_in_secondary(skill_name: str, secondary: tuple[Location, ...]) -> bool:
    return any(_exists(loc.active / skill_name) for loc in secondary)


def sync_bundled(
    *,
    check: bool = False,
    packs: Sequence[str] | None = None,
    bundled_root: Path | None = None,
    targets: Sequence[tuple[str, Location, tuple[Location, ...]]] | None = None,
) -> dict:
    """Sync configured bundled skill packs to each agent's global skills directory."""
    root = Path(bundled_root) if bundled_root is not None else BUNDLED_ROOT
    chosen_packs = list(_configured_bundled_packs() if packs is None else packs)
    bundled = _bundled_skills(chosen_packs, root)
    resolved_targets = list(global_sync_targets() if targets is None else targets)

    targets_out: list[dict] = []
    with LOCK:
        for agent, primary, secondary in resolved_targets:
            target_dir = primary.active
            counts = {
                "installed": 0,
                "updated": 0,
                "unchanged": 0,
                "modified": 0,
                "disabled": 0,
                "would_install": 0,
                "would_update": 0,
            }
            details: list[dict] = []
            entry: dict = {
                "agent": agent,
                "location": primary.key,
                "path": str(target_dir),
                "readonly": False,
                "hint": None,
                "error": None,
                "counts": counts,
                "skills": details,
            }
            targets_out.append(entry)

            if _exists(target_dir) and (target_dir.is_symlink() or not target_dir.is_dir()):
                entry["error"] = f"{target_dir}: 일반 폴더가 아니라 동기화할 수 없어요"
                continue

            readonly = _is_readonly_path(target_dir)
            if not check and not readonly and bundled:
                try:
                    readonly = not _probe_writable(target_dir)
                except OSError as error:
                    entry["error"] = str(error)
                    continue
            if readonly:
                entry["readonly"] = True
                entry["hint"] = HOST_SYNC_HINT

            manifest = _load_manifest(target_dir) if target_dir.is_dir() else {"version": 1, "skills": {}}
            manifest_dirty = False

            for pack, skill_name, src_dir, src_hashes, src_digest in bundled:
                dest = target_dir / skill_name
                item: dict = {"name": skill_name, "pack": pack}

                if _skill_disabled_in_locations(skill_name, primary, secondary):
                    item["status"] = "disabled"
                    counts["disabled"] += 1
                    details.append(item)
                    continue

                if not _exists(dest):
                    if _skill_exists_in_secondary(skill_name, secondary):
                        item["status"] = "modified"
                        item["reason"] = "보조 전역 스킬 경로에 이미 있어 건너뛰어요"
                        counts["modified"] += 1
                    elif check or readonly:
                        item["status"] = "would_install"
                        counts["would_install"] += 1
                    else:
                        try:
                            _install_bundled_skill(src_dir, dest)
                        except OSError as error:
                            if error.errno in RO_ERRNOS:
                                readonly = True
                                entry["readonly"] = True
                                entry["hint"] = HOST_SYNC_HINT
                                item["status"] = "would_install"
                                counts["would_install"] += 1
                            else:
                                entry["error"] = str(error)
                                break
                        else:
                            manifest["skills"][skill_name] = {
                                "pack": pack,
                                "digest": src_digest,
                                "files": dict(src_hashes),
                            }
                            manifest_dirty = True
                            item["status"] = "installed"
                            counts["installed"] += 1
                    details.append(item)
                    continue

                dest_hashes = _dir_file_hashes(dest)
                if dest_hashes == src_hashes:
                    expected = {"pack": pack, "digest": src_digest, "files": dict(src_hashes)}
                    if not check and not readonly and manifest["skills"].get(skill_name) != expected:
                        manifest["skills"][skill_name] = expected
                        manifest_dirty = True
                    item["status"] = "unchanged"
                    counts["unchanged"] += 1
                    details.append(item)
                    continue

                recorded = manifest["skills"].get(skill_name)
                managed_unmodified = (
                    dest_hashes is not None
                    and isinstance(recorded, dict)
                    and recorded.get("files") == dest_hashes
                )
                if managed_unmodified:
                    if check or readonly:
                        item["status"] = "would_update"
                        if check:
                            item["diff"] = _skill_diff(src_dir, dest, pack, skill_name)
                        counts["would_update"] += 1
                    else:
                        try:
                            _replace_bundled_skill(src_dir, dest)
                        except OSError as error:
                            if error.errno in RO_ERRNOS:
                                readonly = True
                                entry["readonly"] = True
                                entry["hint"] = HOST_SYNC_HINT
                                item["status"] = "would_update"
                                counts["would_update"] += 1
                            else:
                                entry["error"] = str(error)
                                break
                        else:
                            manifest["skills"][skill_name] = {
                                "pack": pack,
                                "digest": src_digest,
                                "files": dict(src_hashes),
                            }
                            manifest_dirty = True
                            item["status"] = "updated"
                            counts["updated"] += 1
                else:
                    item["status"] = "modified"
                    if check:
                        item["diff"] = _skill_diff(src_dir, dest, pack, skill_name)
                    counts["modified"] += 1
                details.append(item)

            if not check and manifest_dirty and not entry["error"]:
                try:
                    _write_manifest(target_dir, manifest)
                except OSError as error:
                    if error.errno in RO_ERRNOS:
                        entry["readonly"] = True
                        entry["hint"] = HOST_SYNC_HINT
                    else:
                        entry["error"] = str(error)

    return {
        "check": check,
        "packs": chosen_packs,
        "skill_count": len(bundled),
        "targets": targets_out,
        "has_changes": any(
            (t["counts"]["would_install"] or t["counts"]["would_update"])
            for t in targets_out
            if not t["readonly"] and not t["error"]
        ),
        "has_readonly": any(t["readonly"] for t in targets_out),
        "has_errors": any(t["error"] for t in targets_out),
    }


def format_sync_report(report: dict) -> str:
    """Render a human-readable summary of `sync_bundled()`."""
    packs = ", ".join(report.get("packs") or ()) or "(없음)"
    mode = "확인 (--check)" if report.get("check") else "동기화"
    lines = [f"번들 스킬 {mode}: 팩 [{packs}] · {report.get('skill_count', 0)}개"]
    for t in report.get("targets") or ():
        c = t["counts"]
        if t.get("error"):
            lines.append(f"  [{t['agent']}] {t['path']}: 오류 - {t['error']}")
            continue
        if t.get("readonly"):
            pending = c["would_install"] + c["would_update"]
            done = c["installed"] + c["updated"]
            done_part = f"완료 {done} / " if done else ""
            lines.append(
                f"  [{t['agent']}] {t['path']}: 건너뜀 (읽기 전용, {done_part}변경 예정 {pending} / 유지 {c['unchanged']} / 수정됨 {c['modified']} / 비활성 {c['disabled']})"
            )
            lines.append(f"    안내: {t['hint']}")
            for item in t["skills"]:
                if item["status"] in ("installed", "updated"):
                    lines.append(f"    - {item['name']}: {item['status']}")
            continue
        parts = []
        if report.get("check"):
            for key, label in (
                ("would_install", "설치 예정"),
                ("would_update", "업데이트 예정"),
                ("unchanged", "유지"),
                ("modified", "사용자 수정 보호"),
                ("disabled", "비활성 유지"),
            ):
                if c[key]:
                    parts.append(f"{label} {c[key]}")
        else:
            for key, label in (
                ("installed", "설치"),
                ("updated", "업데이트"),
                ("unchanged", "유지"),
                ("modified", "사용자 수정 보호"),
                ("disabled", "비활성 유지"),
            ):
                if c[key]:
                    parts.append(f"{label} {c[key]}")
        summary = ", ".join(parts) if parts else "대상 없음"
        lines.append(f"  [{t['agent']}] {t['path']}: {summary}")
        for item in t["skills"]:
            st = item["status"]
            if st in ("installed", "updated", "would_install", "would_update", "modified", "disabled"):
                lines.append(f"    - {item['name']}: {st}" + (f" ({item['reason']})" if item.get("reason") else ""))
                if report.get("check") and item.get("diff"):
                    for dline in item["diff"].splitlines():
                        lines.append(f"      {dline}")
    return "\n".join(lines)
