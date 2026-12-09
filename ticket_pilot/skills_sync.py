"""Discover and synchronize bundled skill packs into agents' global skill directories."""
from __future__ import annotations

import difflib
import errno
import hashlib
import json
import os
import shutil
import sqlite3
import stat
import tempfile
from collections.abc import Sequence
from pathlib import Path
from typing import Any, cast

from . import config_runtime, runtime
from .skills_store import LOCK, Location, SkillError, locations_for, path_exists, save_atomic, valid_name
from .storage import config_io

BUNDLED_ROOT = runtime.ROOT / "skills_bundled"
SYNC_MANIFEST = ".tp-bundled-manifest.json"
SYNC_AGENTS = ("codex", "claude", "agy")
RO_ERRNOS = frozenset({errno.EROFS, errno.EACCES, errno.EPERM})
HOST_SYNC_HINT = "읽기 전용 마운트 경로라 건너뛰었어요. 호스트에서 `tp skills sync`를 실행하세요."
_DIFF_MAX_LINES = 60


def _valid_skill_dir(path: Path) -> bool:
    if path.is_symlink() or not path.is_dir() or not valid_name(path.name):
        return False
    manifest = path / "SKILL.md"
    return not manifest.is_symlink() and manifest.is_file()


def available_bundled_packs(bundled_root: Path | None = None) -> tuple[str, ...]:
    """Return sorted names of bundled skill packs available under `bundled_root`."""
    root = Path(bundled_root) if bundled_root is not None else BUNDLED_ROOT
    if not root.is_dir():
        return ()
    packs: list[str] = []
    for child in sorted(root.iterdir(), key=lambda p: p.name):
        if child.is_symlink() or not child.is_dir() or child.name.startswith("."):
            continue
        if any(_valid_skill_dir(entry) for entry in child.iterdir()):
            packs.append(child.name)
    return tuple(packs)


def _configured_bundled_packs() -> list[str]:
    """Read configured `global.skills.bundled`, falling back to read-only SQLite or defaults."""
    try:
        skills_cfg: Any = config_runtime.settings().get("skills")
        raw: Any = cast(dict[str, Any], skills_cfg).get("bundled", []) if isinstance(skills_cfg, dict) else []
        if isinstance(raw, list):
            return [str(x) for x in cast(list[Any], raw)]
    except (sqlite3.OperationalError, OSError):
        db_path = Path(runtime.DB_PATH)
        if db_path.is_file():
            con: sqlite3.Connection | None = None
            try:
                con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
                con.row_factory = sqlite3.Row
                eff: dict[str, Any] = config_io.effective_config(config_io.read_config(con))  # pyright: ignore[reportUnknownMemberType]
                skills_cfg2: Any = eff["settings"].get("skills")
                raw = cast(dict[str, Any], skills_cfg2).get("bundled", []) if isinstance(skills_cfg2, dict) else []
                if isinstance(raw, list):
                    return [str(x) for x in cast(list[Any], raw)]
            except (sqlite3.Error, OSError, KeyError, TypeError):
                pass
            finally:
                if con is not None:
                    con.close()
    default_skills = cast(dict[str, Any], config_io.DEFAULT_SETTINGS["skills"])
    default_bundled: Any = default_skills.get("bundled", [])
    return [str(x) for x in cast(list[Any], default_bundled)] if isinstance(default_bundled, list) else []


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
        if not valid_name(pack):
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
        locs = locations_for(agent, None)
        primary, secondary = locs[0], tuple(locs[1:])
        resolved = Path(os.path.abspath(primary.active))
        if resolved in seen_paths:
            continue
        seen_paths.add(resolved)
        targets.append((agent, primary, secondary))
    return targets


def _load_manifest(target_dir: Path) -> dict[str, Any]:
    path = target_dir / SYNC_MANIFEST
    if path.is_symlink() or not path.is_file():
        return {"version": 1, "skills": {}}
    try:
        data: Any = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"version": 1, "skills": {}}
    if not isinstance(data, dict):
        return {"version": 1, "skills": {}}
    data_map = cast(dict[str, Any], data)
    raw_skills: Any = data_map.get("skills")
    if not isinstance(raw_skills, dict):
        return {"version": 1, "skills": {}}
    return {"version": 1, "skills": dict(cast(dict[str, Any], raw_skills))}


def _write_manifest(target_dir: Path, manifest: dict[str, Any]) -> None:
    payload = (json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode("utf-8")
    save_atomic(target_dir / SYNC_MANIFEST, payload, 0o644)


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
            if backup.exists() and not path_exists(dest):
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


def _skill_disabled_in_locations(skill_name: str, primary: Location, secondary: Sequence[Location]) -> bool:
    for loc in (primary, *secondary):
        if path_exists(loc.active.with_name("skills.disabled") / skill_name):
            return True
    return False


def _skill_exists_in_secondary(skill_name: str, secondary: Sequence[Location]) -> bool:
    return any(path_exists(loc.active / skill_name) for loc in secondary)


def sync_bundled(
    *,
    check: bool = False,
    packs: Sequence[str] | None = None,
    bundled_root: Path | None = None,
    targets: Sequence[tuple[str, Location, tuple[Location, ...]]] | None = None,
) -> dict[str, Any]:
    """Sync configured bundled skill packs to each agent's global skills directory."""
    root = Path(bundled_root) if bundled_root is not None else BUNDLED_ROOT
    chosen_packs = list(_configured_bundled_packs() if packs is None else packs)
    bundled = _bundled_skills(chosen_packs, root)
    resolved_targets: list[tuple[str, Location, tuple[Location, ...]]] = list(
        global_sync_targets() if targets is None else targets
    )

    targets_out: list[dict[str, Any]] = []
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
            details: list[dict[str, Any]] = []
            entry: dict[str, Any] = {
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

            if path_exists(target_dir) and (target_dir.is_symlink() or not target_dir.is_dir()):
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

            manifest: dict[str, Any] = _load_manifest(target_dir) if target_dir.is_dir() else {"version": 1, "skills": {}}
            manifest_skills = cast(dict[str, Any], manifest["skills"])
            manifest_dirty = False

            for pack, skill_name, src_dir, src_hashes, src_digest in bundled:
                dest = target_dir / skill_name
                item: dict[str, Any] = {"name": skill_name, "pack": pack}

                if _skill_disabled_in_locations(skill_name, primary, secondary):
                    item["status"] = "disabled"
                    counts["disabled"] += 1
                    details.append(item)
                    continue

                if not path_exists(dest):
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
                            manifest_skills[skill_name] = {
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
                    if not check and not readonly and manifest_skills.get(skill_name) != expected:
                        manifest_skills[skill_name] = expected
                        manifest_dirty = True
                    item["status"] = "unchanged"
                    counts["unchanged"] += 1
                    details.append(item)
                    continue

                recorded: Any = manifest_skills.get(skill_name)
                managed_unmodified = (
                    dest_hashes is not None
                    and isinstance(recorded, dict)
                    and cast(dict[str, Any], recorded).get("files") == dest_hashes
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
                            manifest_skills[skill_name] = {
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


def format_sync_report(report: dict[str, Any]) -> str:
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
            for item_entry in cast(list[dict[str, Any]], t["skills"]):
                if item_entry["status"] in ("installed", "updated"):
                    lines.append(f"    - {item_entry['name']}: {item_entry['status']}")
            continue
        parts: list[str] = []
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
        for item_entry in cast(list[dict[str, Any]], t["skills"]):
            st = item_entry["status"]
            if st in ("installed", "updated", "would_install", "would_update", "modified", "disabled"):
                lines.append(
                    f"    - {item_entry['name']}: {st}"
                    + (f" ({item_entry['reason']})" if item_entry.get("reason") else "")
                )
                if report.get("check") and item_entry.get("diff"):
                    for dline in str(item_entry["diff"]).splitlines():
                        lines.append(f"      {dline}")
    return "\n".join(lines)
