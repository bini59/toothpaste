"""Settings read/write, scope views, diffing, history, backups, and export/import."""
from __future__ import annotations

import copy
import json
import threading
from contextlib import contextmanager
from pathlib import Path

from . import config_runtime
from . import runtime
from .storage import config_io
from .storage import db as storage_db
from .storage import migrations
from .config_schema import BACKUP_KEEP, READ_ONLY, REPO_INFO, REPO_KEYS, ConfigError
from .config_validation import validate
from .storage.records import event, now
from .storage import settings_backup


@contextmanager
def _db(*, db_fn=None):
    """One connection per operation; closed outside the main thread (db() opens a new one per call there)."""
    con = (storage_db.db if db_fn is None else db_fn)()
    try:
        yield con
    finally:
        if threading.current_thread() is not threading.main_thread():
            con.close()


def backup_dir() -> Path:
    """Return the settings backup directory next to the active SQLite database."""
    return settings_backup.backup_dir(runtime.DB_PATH)


def current(con) -> dict:
    """Effective settings {"settings", "project_map"} (stored values over code defaults)."""
    return config_io.effective_config(config_io.read_config(con))


# ---------------------------------------------------------------- views (what the CLI paths and the dashboard edit)

def repo_names(doc) -> list[str]:
    pm, dep = doc["project_map"]["repos"], doc["settings"]["deploy"]["repos"]
    return list(pm) + [n for n in dep if n not in pm]


def repo_view(doc, name) -> dict:
    e = dict(doc["project_map"]["repos"].get(name) or {})
    v = {k: e.pop(k, None) for k in REPO_INFO}
    checks, ci, review = e.pop("checks", None), e.pop("ci", None), e.pop("review", None)
    v.update(e)  # any other map keys stay editable
    links = [{"project_id": p["id"], "project": p.get("name"), **({"asana_gid": p["asana_gid"]} if p.get("asana_gid") else {}),
              "role": rr.get("role"), "default": bool(rr.get("default"))}
             for p in doc["project_map"]["projects"] for rr in p.get("repos") or [] if rr.get("repo") == name]
    v.update(checks=list(checks or []), ci=bool(ci), review=dict(review or {}),
             deploy=copy.deepcopy(doc["settings"]["deploy"]["repos"].get(name)), links=links)
    return v


def global_view(doc) -> dict:
    st = doc["settings"]
    g = {k: copy.deepcopy(v) for k, v in st.items() if k != "deploy"}
    g["deploy"] = {k: v for k, v in st["deploy"].items() if k != "repos"}
    g["hidden_projects"] = dict(doc["project_map"].get("hidden_projects") or {})
    return g


def project_view(p) -> dict:
    return {"source": p.get("source"), "asana_gid": p.get("asana_gid"),
            **{k: copy.deepcopy(v) for k, v in p.items() if k != "id"}, "repos": copy.deepcopy(p.get("repos") or [])}


def view(doc) -> dict:
    return {"global": global_view(doc),
            "repo": {n: repo_view(doc, n) for n in repo_names(doc)},
            "project": {str(p["id"]): project_view(p) for p in doc["project_map"]["projects"]}}


def apply(doc: dict, scope: str, value) -> dict:
    """A copy of doc with one scope replaced by value (a view of that scope; None deletes a repo or project)."""
    doc = copy.deepcopy(doc)
    st, pm = doc["settings"], doc["project_map"]
    kind, _, name = scope.partition(".")
    if kind == "global" and not name:
        if not isinstance(value, dict):
            raise ConfigError(["global: 객체여야 해요"])
        for k, v in value.items():
            if k == "hidden_projects":
                pm["hidden_projects"] = v if v is not None else {}
            elif k == "deploy":
                st["deploy"] = {**(v or {}), "repos": st["deploy"]["repos"]}
            elif v is None:
                st.pop(k, None)  # back to the code default
            else:
                st[k] = v
        return doc
    if kind == "repo" and name:
        if value is None:
            pm["repos"].pop(name, None)
            st["deploy"]["repos"].pop(name, None)
            for p in pm["projects"]:
                p["repos"] = [r for r in p.get("repos") or [] if r.get("repo") != name]
            for e in pm["repos"].values():
                if isinstance(e, dict) and isinstance(e.get("depends_on"), list) and name in e["depends_on"]:
                    rest = [x for x in e.pop("depends_on") if x != name]
                    if rest:
                        e["depends_on"] = rest
            return doc
        if not isinstance(value, dict):
            raise ConfigError([f"repo.{name}: 객체여야 해요"])
        info = {k: v for k, v in value.items() if k not in REPO_KEYS and v is not None}
        entry = dict(info)
        if value.get("checks"):
            entry["checks"] = value["checks"]
        if value.get("ci"):
            entry["ci"] = value["ci"]
        review = {k: v for k, v in (value.get("review") or {}).items() if v is not None}
        if review:
            entry["review"] = review
        if entry:
            pm["repos"][name] = entry
        else:
            pm["repos"].pop(name, None)
        if value.get("deploy"):
            st["deploy"]["repos"][name] = value["deploy"]  # an existing rule keeps its place (train order)
        else:
            st["deploy"]["repos"].pop(name, None)
        if "links" in value:
            _set_links(pm, name, value["links"] or [])
        return doc
    if kind == "project" and name:
        ps = pm["projects"]
        i = next((i for i, p in enumerate(ps) if str(p["id"]) == name), None)
        if value is None:
            if i is not None:
                ps.pop(i)
            return doc
        if not isinstance(value, dict):
            raise ConfigError([f"project.{name}: 객체여야 해요"])
        repos = ps[i].get("repos", []) if i is not None else []
        p = {"id": name, **{k: v for k, v in value.items() if k not in ("id", "repos") and v is not None},
             "repos": value["repos"] if "repos" in value else repos}
        p.setdefault("source", "asana" if p.get("asana_gid") else "none")
        if i is None:
            ps.append(p)
        else:
            ps[i] = p
        return doc
    raise ConfigError([f"알 수 없는 범위 '{scope}' (global, repo.<이름>, project.<id>)"])


def _set_links(pm, repo, links):
    """The projects a repo belongs to: [{project_id | asana_gid, project?, role, default}]. A link by asana_gid goes to
    the project of that Asana project; an unknown one adds a new asana project (name = project). A new link's default
    only applies to a project without a default repo (the 레포 추가 wizard must not move a project's chat repo; set
    the default on the project, project.<id>.repos)."""
    want = {}
    by_gid = {str(p["asana_gid"]): p["id"] for p in pm["projects"] if p.get("asana_gid")}
    for ln in links:
        if not isinstance(ln, dict) or not (ln.get("project_id") or ln.get("asana_gid")):
            raise ConfigError([f"repo.{repo}.links: 항목마다 project_id나 asana_gid가 필요해요"])
        pid = ln.get("project_id") or by_gid.get(str(ln["asana_gid"]))
        if not pid:  # a new Asana project: norm_projects gives it an id
            pm["projects"] = migrations.norm_projects(pm["projects"] + [{"asana_gid": str(ln["asana_gid"]),
                                                                     "name": ln.get("project") or str(ln["asana_gid"])}])
            pid = pm["projects"][-1]["id"]
            by_gid[str(ln["asana_gid"])] = pid
            pm["projects"][-1]["repos"] = []
        want[str(pid)] = ln
    unknown = set(want) - {str(p["id"]) for p in pm["projects"]}
    if unknown:
        raise ConfigError([f"repo.{repo}.links: 없는 프로젝트예요: {', '.join(sorted(unknown))}"])
    for p in pm["projects"]:
        pid = str(p["id"])
        rows = list(p.get("repos") or [])
        mine = next((r for r in rows if r.get("repo") == repo), None)
        if pid in want:
            ln = want.pop(pid)
            dflt = ln.get("default") and (mine or not any(r.get("default") for r in rows))
            new = {"repo": repo, "role": ln.get("role"), **({"default": True} if dflt else {})}
            if mine:
                rows[rows.index(mine)] = new
            else:
                rows.append(new)
            if dflt:  # one default repo per project
                rows = [r if r.get("repo") == repo else {k: v for k, v in r.items() if k != "default"} for r in rows]
        elif mine:
            rows.remove(mine)
        p["repos"] = rows


# ---------------------------------------------------------------- history, save, backups

def _flat(v, pre="") -> dict:
    if isinstance(v, dict) and (v or pre):
        out = {}  # an empty dict adds no key: {} and null read the same in the history
        for k, x in v.items():
            out.update(_flat(x, f"{pre}.{k}" if pre else str(k)))
        return out
    return {pre: v}


def changes(old: dict, new: dict) -> list[dict]:
    """[{scope, key, old, new}] between two docs. A project's repos are recorded on the project (project:<id>)."""
    a, b = view(old), view(new)
    for v in (a, b):
        for r in v["repo"].values():
            r.pop("links", None)
    out = []

    def cmp(scope, x, y):
        fx, fy = _flat(x or {}), _flat(y or {})
        for k in list(fx) + [k for k in fy if k not in fx]:
            if fx.get(k) != fy.get(k):
                out.append({"scope": scope, "key": k, "old": fx.get(k), "new": fy.get(k)})

    cmp("global", a["global"], b["global"])
    for n in list(a["repo"]) + [n for n in b["repo"] if n not in a["repo"]]:
        cmp(n, a["repo"].get(n), b["repo"].get(n))
    for g in list(a["project"]) + [g for g in b["project"] if g not in a["project"]]:
        cmp(f"project:{g}", a["project"].get(g), b["project"].get(g))
    return [c for c in out if c["key"]]  # "" = an empty scope on one side


def save(con, new: dict, actor: str, note: str | None = None, *, old=None,
         validate_fn=None, backup_fn=None) -> list[dict]:
    """Validate and store new (a full doc); record each changed key and back up. Returns the changes.
    Running work is not touched: the next tick (and the dashboard within CONFIG_TTL_S) reads the new values."""
    from .pipeline import record_configuration_errors

    old = old if old is not None else current(con)
    new = config_io.effective_config(new)
    errs = (validate if validate_fn is None else validate_fn)(new, old, con=con)
    if errs:
        raise ConfigError(errs)
    ch = changes(old, new)
    if not ch:
        return []
    # Notion schema validation runs outside the write lock. Never replace a concurrent settings save.
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
        if current(con) != old:
            con.rollback()
            raise ConfigError(["확인하는 동안 설정이 바뀌었어요. 새로 고친 뒤 다시 저장하세요"])
    record_configuration_errors(con, rules=config_runtime.repo_rules(config=old))
    config_io.write_config(con, new)
    ts = now()
    for c in ch:
        con.execute("INSERT INTO settings_history(ts,actor,scope,key,old,new) VALUES(?,?,?,?,?,?)",
                    (ts, actor, c["scope"], c["key"], json.dumps(c["old"], ensure_ascii=False),
                     json.dumps(c["new"], ensure_ascii=False)))
    meta = sorted({c["scope"] for c in ch})
    event(con, "config", f"설정 변경 ({actor}): {', '.join(meta)} · {len(ch)}개 항목" + (f" · {note}" if note else ""))
    storage_db.load_map(con, new["project_map"])
    removed_repos = old["project_map"]["repos"].keys() - new["project_map"]["repos"].keys()
    con.executemany("UPDATE tickets SET repo_override=NULL WHERE gid LIKE 'notion:%' AND repo_override=?",
                    [(repo,) for repo in removed_repos])
    record_configuration_errors(con, rules=config_runtime.repo_rules(config=new))
    con.commit()
    config_io.config_cache_clear()
    (backup if backup_fn is None else backup_fn)(con)
    return ch


def backup(con, *, backup_dir_fn=None, keep=None) -> Path:
    """data/backups/config-<UTC time>.json (export shape); keeps the newest BACKUP_KEEP."""
    bdir = (backup_dir if backup_dir_fn is None else backup_dir_fn)()
    return settings_backup.write_backup(current(con), bdir, BACKUP_KEEP if keep is None else keep)


# ---------------------------------------------------------------- CLI-style operations (also used by the API)

def _walk(root, parts):
    cur = root
    for p in parts:
        if isinstance(cur, dict) and p in cur:
            cur = cur[p]
        else:
            raise ConfigError([f"'{'.'.join(parts)}' 경로가 없어요"])
    return cur


def get(path: str = "", *, db_fn=None) -> object:
    with _db(db_fn=db_fn) as con:
        v = view(current(con))
    return _walk(v, [p for p in path.split(".") if p]) if path else v


def _scope_of(parts: list[str]) -> tuple[str, list[str]]:
    if not parts:
        raise ConfigError(["경로가 필요해요 (global.<키>, repo.<이름>[.<키>], project.<id>[.<키>])"])
    if parts[0] == "global":
        return "global", parts[1:]
    if parts[0] in ("repo", "project") and len(parts) >= 2:
        return f"{parts[0]}.{parts[1]}", parts[2:]
    raise ConfigError([f"알 수 없는 경로 '{'.'.join(parts)}' (global.<키>, repo.<이름>[.<키>], project.<id>[.<키>])"])


def scope_value(doc, scope: str):
    v = view(doc)
    kind, _, name = scope.partition(".")
    if kind == "global":
        return v["global"]
    return v["repo" if kind == "repo" else "project"].get(name)


def set_path(path: str, value, actor: str = "cli", dry_run: bool = False, *, db_fn=None, update_fn=None) -> list[dict]:
    """tp config set global.max_active_runs 4 / repo.<name>.deploy.staging.branch '"staging"'."""
    parts = [p for p in path.split(".") if p]
    scope, rest = _scope_of(parts)
    with _db(db_fn=db_fn) as con:
        doc = current(con)
    if rest:
        sv = copy.deepcopy(scope_value(doc, scope))
        if sv is None:  # a new repo or project
            sv = {} if scope.startswith("project.") else {k: None for k in REPO_INFO} | {"checks": [], "ci": False,
                                                                                       "review": {}, "deploy": None}
        cur = sv
        for p in rest[:-1]:
            if not isinstance(cur.get(p), dict):
                cur[p] = {}
            cur = cur[p]
        if value is None and scope == "global":
            cur[rest[-1]] = None  # apply() drops top-level None (code default); nested None is removed below
            if len(rest) > 1:
                cur.pop(rest[-1])
        elif value is None:
            cur.pop(rest[-1], None)
        else:
            cur[rest[-1]] = value
        value = sv
    return (update if update_fn is None else update_fn)(scope, value, actor=actor, dry_run=dry_run)


def update(scope: str, value, actor: str, dry_run: bool = False, create: bool = False, dashboard: bool = False,
           *, update_many_fn=None) -> list[dict]:
    """Replace one scope (global | repo.<name> | project.<id>) with value; validated, recorded, backed up.
    dry_run: validate and return the changes only (the dashboard's confirm step).
    create: a new repo or project only (프로젝트 추가), an existing one is refused instead of replaced."""
    return (update_many if update_many_fn is None else update_many_fn)(
        [{"scope": scope, "value": value, "create": create}], actor, dry_run, dashboard
    )


def update_many(items: list, actor: str, dry_run: bool = False, dashboard: bool = False, *,
                db_fn=None, validate_fn=None, save_fn=None) -> list[dict]:
    """update() for several scopes, applied in order and saved (or dry-run) as one change: the 프로젝트 추가 wizard
    creates its new repos and the project that lists them together (TP-93).
    dashboard: the 설정 page (READ_ONLY keys refused); since TP-152 its actor is a person, not the word dashboard."""
    if not isinstance(items, list) or not items:
        raise ConfigError(["updates: 하나 이상의 {scope, value}가 필요해요"])
    with _db(db_fn=db_fn) as con:
        cur = current(con)
        new = cur
        for it in items:
            if not isinstance(it, dict) or not isinstance(it.get("scope"), str):
                raise ConfigError(["updates: 항목마다 scope가 필요해요"])
            scope, value = it["scope"], it.get("value")
            if it.get("create") and scope.startswith("repo.") and scope[5:] in repo_names(new):
                raise ConfigError([f"{scope}: 이미 있는 레포 이름이에요"])
            if it.get("create") and scope.startswith("project.") and scope[8:] in view(new)["project"]:
                raise ConfigError([f"{scope}: 이미 있는 프로젝트 id예요"])
            if (dashboard or actor == "dashboard") and scope == "global" and isinstance(value, dict):
                for k in READ_ONLY:
                    if k in value and value[k] != cur["settings"].get(k):
                        raise ConfigError([f"global.{k}: 재시작이 필요한 값이라 여기서는 바꿀 수 없어요 (tp config set)"])
            new = apply(new, scope, value)
        if dry_run:
            new = config_io.effective_config(new)
            errs = (validate if validate_fn is None else validate_fn)(new, cur, con=con)
            if errs:
                raise ConfigError(errs)
            return changes(cur, new)
        return (save if save_fn is None else save_fn)(con, new, actor, old=cur)


def _read_doc(text: str) -> dict:
    """Normalize an exported or legacy JSON payload into {settings?, project_map?}."""
    doc = json.loads(text)
    if not isinstance(doc, dict):
        raise ConfigError(["가져올 파일은 JSON 객체여야 해요"])
    if "settings" in doc or "project_map" in doc:
        return {"settings": doc.get("settings") or {}, "project_map": doc.get("project_map") or {}}
    if "repos" in doc and "projects" in doc:  # a bare project_map.json
        return {"project_map": doc}
    return {"settings": doc}  # a bare settings.json


def import_doc(doc: dict, actor: str = "import", dry_run: bool = False, *,
               db_fn=None, validate_fn=None, save_fn=None) -> list[dict]:
    """Replace the settings with an export / backup ({"settings", "project_map"}); a bare settings.json or
    project_map.json replaces only its half."""
    with _db(db_fn=db_fn) as con:
        cur = current(con)
        new = config_io.effective_config({"settings": doc["settings"] if "settings" in doc else cur["settings"],
                                     "project_map": doc["project_map"] if "project_map" in doc else cur["project_map"]})
        if dry_run:
            errs = (validate if validate_fn is None else validate_fn)(new, cur, con=con)
            if errs:
                raise ConfigError(errs)
            return changes(cur, new)
        return (save if save_fn is None else save_fn)(con, new, actor, old=cur)


def import_file(path: str, actor: str = "import", *, import_doc_fn=None) -> list[dict]:
    return (import_doc if import_doc_fn is None else import_doc_fn)(_read_doc(Path(path).read_text()), actor=actor)


def export(path: str | None = None, *, db_fn=None) -> dict:
    with _db(db_fn=db_fn) as con:
        doc = current(con)
    if path:
        Path(path).write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
    return doc


def history(scope: str | list[str] | tuple[str, ...] | None = None, limit: int = 300, con=None,
            *, db_fn=None) -> list[dict]:
    """Newest first; scope = global, a repo name or project:<id> (or a sequence of scopes)."""
    if con is None:
        with _db(db_fn=db_fn) as c:
            return history(scope, limit, c)
    q, a = "SELECT * FROM settings_history", ()
    if isinstance(scope, (list, tuple)):
        scopes = [s for s in scope if s]
        if scopes:
            q, a = q + f" WHERE scope IN ({','.join('?' for _ in scopes)})", tuple(scopes)
    elif scope:
        q, a = q + " WHERE scope=?", (scope,)
    return [dict(r) | {"old": json.loads(r["old"]) if r["old"] else None, "new": json.loads(r["new"]) if r["new"] else None}
            for r in con.execute(q + " ORDER BY id DESC LIMIT ?", (*a, limit))]
