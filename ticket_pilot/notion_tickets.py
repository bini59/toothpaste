"""Project-scoped Notion filters, ticket projection and queue preview."""
from __future__ import annotations

import contextvars
import hashlib
import json
import shlex
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field

from . import milestone_state as milestone, notion, notion_membership, stall
from .domain import (
    ACTIVE_RELEASE_STATUSES,
    normalize_notion_key_prefix,
    notion_ticket_key,
    parse_notion_milestone_key,
)
from .effects import active_effects
from .runtime import ROOT
from .storage.config_io import effective_config, read_config
from .storage.records import event, meta_get, meta_set, now
from .notion_membership import MILESTONE_KIND_FIELDS

FETCH_MAX_WORKERS = 4

FILTER_TYPES = {"people": ("people",), "tag": ("select", "multi_select"), "status": ("status", "select")}
FIELDS = {"connection_id", "data_source_id", "assignee", "people_property", "tag_property", "tag_option",
          "status_property", "status_option", "date_property", "milestone_data_source_id",
          "milestone_property", "blocked_by_property"} | notion_membership.FIELDS
# Stages of an actual Notion run. Filter membership and the pre-dispatch queue are read-only.
WRITE_STAGES = {"dispatched", "in_progress", "blocked", "agent_done", "pr_open", "rework", "conflict",
                "reviewed", "approving", "milestone", "staged", "merged", "deploying", "closed", "done"}
SYNC_STATE = "notion_sync"


def agent_rules(project_id):
    if not project_id:
        return ""
    return (ROOT / "prompts" / "notion.md").read_text().strip().replace("{{PROJECT_ID}}", shlex.quote(project_id))


def validate(cfg, *, con=None, previous=None):
    if (not isinstance(cfg, dict) or cfg.keys() - FIELDS - {"stage_statuses"}
            or any(not isinstance(cfg[k], str) for k in FIELDS & cfg.keys())):
        raise notion.NotionError("Notion 연결과 가져오기 조건을 확인하세요")
    account = cfg.get("connection_id", "").split(":")
    if len(account) != 2 or not all(notion.valid_id(v) for v in account):
        raise notion.NotionError("Notion 연결 계정을 골라 주세요")
    if not notion.valid_id(cfg.get("data_source_id")):
        raise notion.NotionError("공유한 데이터베이스를 골라 주세요")
    who = cfg.get("assignee", "me")
    if who not in ("me", "all") and not notion.valid_id(who):
        raise notion.NotionError("담당자를 골라 주세요")
    if who != "all" and not cfg.get("people_property"):
        raise notion.NotionError("담당자 열을 고르거나 담당자를 전체로 바꿔 주세요")
    for role in ("tag", "status"):
        if cfg.get(f"{role}_option") and not cfg.get(f"{role}_property"):
            raise notion.NotionError("선택한 값에 해당하는 열을 골라 주세요")
    notion_membership.validate(cfg)
    source = cfg.get("milestone_data_source_id")
    same_db = source == cfg["data_source_id"]
    if same_db:
        if not all(cfg.get(k, "").strip() for k in MILESTONE_KIND_FIELDS):
            raise notion.NotionError("작업 DB를 쓰려면 마일스톤 판별 열과 마일스톤 태그를 함께 골라 주세요")
        if (con is not None and cfg.get("parent_property") and cfg.get("milestone_property")
                and cfg["parent_property"] != cfg["milestone_property"]):
            raise notion.NotionError("같은 작업 DB에서는 마일스톤 관계 열 대신 상위 항목 관계 열을 사용하세요")
    elif any(k in cfg for k in MILESTONE_KIND_FIELDS):
        raise notion.NotionError("마일스톤 판별 열과 태그는 작업 DB를 마일스톤 DB로 쓸 때만 설정할 수 있어요")
    schema = None
    if source or cfg.get("milestone_property"):
        if not notion.valid_id(source):
            raise notion.NotionError("마일스톤 DB와 작업 DB의 마일스톤 관계 열을 함께 골라 주세요")
        rel = notion_membership.milestone_property(cfg)
        if same_db:
            if not (rel or "").strip():
                raise notion.NotionError("작업 DB를 마일스톤 DB로 쓰려면 상위 항목 관계 열을 함께 골라 주세요")
        elif not cfg.get("milestone_property", "").strip():
            raise notion.NotionError("마일스톤 DB와 작업 DB의 마일스톤 관계 열을 함께 골라 주세요")
        binding = ("connection_id", "data_source_id", "milestone_data_source_id", "milestone_property",
                   "parent_property", *MILESTONE_KIND_FIELDS)
        if con is not None and any(cfg.get(k) != (previous or {}).get(k) for k in binding):
            client = notion.Client(con, cfg["connection_id"])
            schema = {col["id"]: col for col in client.properties(cfg["data_source_id"])}
            notion_membership.relation_column(schema, cfg, "milestone")
            milestone_tag_filters(schema, milestone_kinds([cfg]))
    if blocked_by := cfg.get("blocked_by_property"):
        if not blocked_by.strip():
            raise notion.NotionError("선행 작업 관계 열을 확인하세요")
        if blocked_by in (cfg.get("parent_property"), cfg.get("project_property"), cfg.get("milestone_property")):
            raise notion.NotionError("선행 작업 관계 열은 상위 항목, 프로젝트, 마일스톤 관계 열과 따로 골라 주세요")
        binding = ("connection_id", "data_source_id", "blocked_by_property")
        if con is not None and any(cfg.get(k) != (previous or {}).get(k) for k in binding):
            if schema is None:
                client = notion.Client(con, cfg["connection_id"])
                schema = {col["id"]: col for col in client.properties(cfg["data_source_id"])}
            notion_membership.relation_column(schema, cfg, "blocked_by")
    stages = cfg.get("stage_statuses", {})
    if (not isinstance(stages, dict) or stages.keys() - WRITE_STAGES
            or any(not isinstance(v, str) or not v for v in stages.values())
            or (stages and not cfg.get("status_property"))):
        raise notion.NotionError("단계별로 반영할 Notion 상태 열과 선택지를 골라 주세요")
    validate_stage_statuses(cfg, milestone_kinds([cfg]))


def project_config(con, pid):
    row = con.execute("SELECT extra FROM config_projects WHERE id=? AND source='notion'", (pid,)).fetchone()
    return json.loads(row["extra"])["notion"] if row else None


def milestone_kinds(configs, source=None):
    return {(cfg["milestone_kind_property"], cfg["milestone_kind_option"])
            for cfg in configs if cfg.get("milestone_kind_property")
            and (source is None or cfg["data_source_id"] == source)}


def validate_stage_target(kinds, prop, option, *, milestone=False):
    if (prop, option) in kinds:
        raise notion.NotionError("이 DB의 마일스톤 태그를 작업 단계의 상태값으로 쓸 수 없어요. 다른 상태값을 골라 주세요")
    if milestone and any(column == prop for column, _ in kinds):
        raise notion.NotionError("운영 배포 확인 상태가 마일스톤 태그를 지울 수 있어요. 상태 열과 마일스톤 판별 열을 따로 골라 주세요")


def validate_stage_statuses(cfg, kinds):
    for stage, option in cfg.get("stage_statuses", {}).items():
        writes_parent = stage == "done" and cfg.get("milestone_data_source_id") == cfg["data_source_id"]
        validate_stage_target(kinds, cfg["status_property"], option, milestone=writes_parent)


def saved_milestone_kinds(con, source):
    """Dispatch and status workers need the current rules even between syncs."""
    rows = con.execute("SELECT extra FROM config_projects WHERE source='notion'")
    configs = (json.loads(row[0])["notion"] for row in rows)
    return milestone_kinds(configs, source)


def uses_milestone_kind(con, ticket):
    if not ticket["gid"].startswith("notion:"):
        return False
    cfg = project_config(con, ticket["project_gid"].removeprefix("notion:"))
    return bool(cfg and saved_milestone_kinds(con, cfg["data_source_id"]))


ticket_key = notion_ticket_key


def extract_unique_id(page):
    """Return (prefix_or_none, number) from a Notion page's unique_id property, if present."""
    props = page.get("properties") if isinstance(page, dict) else None
    if not isinstance(props, dict):
        return None
    for prop in props.values():
        if not isinstance(prop, dict) or prop.get("type") != "unique_id":
            continue
        value = prop.get("unique_id")
        if not isinstance(value, dict):
            continue
        number = value.get("number")
        if isinstance(number, bool) or not isinstance(number, int) or number < 0:
            continue
        prefix = value.get("prefix")
        return (prefix.strip() if isinstance(prefix, str) and prefix.strip() else None, number)
    return None


def _key_in_use(con, candidate, gid):
    return (
        con.execute(
            """SELECT 1 FROM tickets WHERE lower(key)=lower(?) AND gid!=?
               UNION ALL
               SELECT 1 FROM notion_ticket_keys WHERE lower(key)=lower(?) AND gid!=?
               LIMIT 1""",
            (candidate, gid, candidate, gid),
        ).fetchone()
        is not None
    )


def lookup_ticket_key(con, gid, *, fallback_page_id=None):
    """Return the persisted key for a Notion gid, falling back to legacy NT-<uuid> without allocating."""
    if con is not None:
        row = con.execute("SELECT key FROM tickets WHERE gid=?", (gid,)).fetchone()
        if row and row["key"]:
            return str(row["key"])
        mapped = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (gid,)).fetchone()
        if mapped and mapped["key"]:
            return str(mapped["key"])
    return notion_ticket_key(fallback_page_id or gid.removeprefix("notion:"))


def _has_legacy_milestone_key(con, parent_gid):
    rows = con.execute(
        "SELECT key FROM tickets WHERE gid LIKE 'ms:notion:%' AND parent_gid=?",
        (parent_gid,),
    ).fetchall()
    return any(parse_notion_milestone_key(r["key"]) is not None for r in rows)


def _has_existing_milestone_key(con, parent_gid):
    if con.execute("SELECT 1 FROM tickets WHERE gid=? AND key IS NOT NULL AND key!=''", (parent_gid,)).fetchone():
        return True
    if con.execute("SELECT 1 FROM notion_ticket_keys WHERE gid=?", (parent_gid,)).fetchone():
        return True
    return _has_legacy_milestone_key(con, parent_gid)


def resolve_ticket_key(con, gid, project_id, *, unique_id=None):
    """Return the stable short key for a Notion gid, issuing and persisting one if unseen.

    Existing rows in `tickets` (including legacy NT-<uuid> active tickets) keep their key unchanged.
    """
    existing = con.execute("SELECT key FROM tickets WHERE gid=?", (gid,)).fetchone()
    if existing and existing["key"]:
        return str(existing["key"])
    mapped = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (gid,)).fetchone()
    if mapped and mapped["key"]:
        return str(mapped["key"])

    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    project_prefix = normalize_notion_key_prefix(project_id)
    ts = now()
    if unique_id is not None:
        raw_prefix, number = unique_id
        uid_prefix = normalize_notion_key_prefix(raw_prefix, default=project_prefix) if raw_prefix else project_prefix
        candidate = f"{uid_prefix}-{number}"
        if not _key_in_use(con, candidate, gid):
            con.execute(
                """INSERT INTO notion_ticket_keys(gid, project_id, key, created_at)
                   VALUES(?, ?, ?, ?) ON CONFLICT(gid) DO NOTHING""",
                (gid, project_id, candidate, ts),
            )
            winner = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (gid,)).fetchone()
            return str(winner["key"]) if winner else candidate

    con.execute(
        "INSERT INTO notion_key_counters(prefix, next_num) VALUES(?, 1) ON CONFLICT(prefix) DO NOTHING",
        (project_prefix,),
    )
    row = con.execute("SELECT next_num FROM notion_key_counters WHERE prefix=?", (project_prefix,)).fetchone()
    n = int(row["next_num"]) if row else 1
    while _key_in_use(con, f"{project_prefix}-{n}", gid):
        n += 1
    candidate = f"{project_prefix}-{n}"
    con.execute("UPDATE notion_key_counters SET next_num=? WHERE prefix=?", (n + 1, project_prefix))
    con.execute(
        """INSERT INTO notion_ticket_keys(gid, project_id, key, created_at)
           VALUES(?, ?, ?, ?) ON CONFLICT(gid) DO NOTHING""",
        (gid, project_id, candidate, ts),
    )
    winner = con.execute("SELECT key FROM notion_ticket_keys WHERE gid=?", (gid,)).fetchone()
    return str(winner["key"]) if winner else candidate


def column(schema, cfg, role):
    kinds = FILTER_TYPES.get(role, (role,))
    if selected := cfg.get(f"{role}_property"):
        col = schema.get(selected)
        return col if col and col["type"] in kinds else None
    if role in ("title", "date", "people"):
        choices = [c for c in schema.values() if c["type"] in kinds]
        return choices[0] if len(choices) == 1 else None
    return None


def _query(client, cfg):
    """Resolve persistent property/option IDs to current names for the API. Missing filters must never widen a query."""
    schema = {p["id"]: p for p in client.properties(cfg["data_source_id"])}
    who = cfg.get("assignee", "me")
    filters = []
    for role in FILTER_TYPES:
        prop = cfg.get(f"{role}_property")
        if not prop or (role == "people" and who == "all"):
            continue
        col = column(schema, cfg, role)
        if not col:
            raise notion.NotionError("선택한 Notion 열이 바뀌었어요. 프로젝트 설정에서 다시 골라 주세요")
        if role == "people":
            condition = {"contains": client.account["user_id"] if who == "me" else who}
        elif option := cfg.get(f"{role}_option"):
            name = next((o["name"] for o in col["options"] if o["id"] == option), None)
            if name is None:
                raise notion.NotionError(f"{col['name']} 열의 선택지가 바뀌었어요. 값을 다시 골라 주세요")
            condition = {"contains" if col["type"] == "multi_select" else "equals": name}
        else:
            continue
        filters.append({"property": col["name"], col["type"]: condition})
    body: dict[str, object] = {"result_type": "page"}
    if filters:
        body["filter"] = filters[0] if len(filters) == 1 else {"and": filters}
    return client.items(f"/data_sources/{cfg['data_source_id']}/query", body), schema


def _options(prop):
    kind = prop.get("type")
    if kind == "multi_select":
        return [o["name"] for o in prop[kind]]
    option = prop.get(kind)
    return [option["name"]] if isinstance(option, dict) and option.get("name") else []


def _page_fields(page, cfg, schema, work_tag=None):
    props = page["properties"]

    def prop(role):
        col = column(schema, cfg, role)
        return props.get(col["name"], {}) if col else {}

    title = notion.page_title(page)
    tags = _options(prop("tag"))
    notes = [f"{k}: {notion.plain(p['rich_text'])}" for k, p in props.items() if p["type"] == "rich_text" and p["rich_text"]]
    fields = {"name": title or "제목 없음", "due_on": (prop("date").get("date") or {}).get("start"),
              "url": page["url"], "notes": "\n".join(notes), "section": next(iter(_options(prop("status"))), None),
              "tags": json.dumps(tags, ensure_ascii=False), "asana_modified_at": page["last_edited_time"]}
    if work_tag is not None:
        fields["has_tag"] = any(v.casefold() == work_tag.casefold() for v in tags)
    return fields


@dataclass
class Listing:
    rows: dict[str, dict] = field(default_factory=dict)
    unresolved: set[str] = field(default_factory=set)
    error: str | None = None
    parents: dict[str, dict] = field(default_factory=dict)
    milestones: set[str] = field(default_factory=set)
    milestone_pages: dict[str, dict] = field(default_factory=dict)
    closed_milestones: dict[str, tuple[str, str]] = field(default_factory=dict)


def _milestone_tag_filter(schema, prop, option):
    col = schema.get(prop)
    if not col or col["type"] not in FILTER_TYPES["tag"]:
        raise notion.NotionError("마일스톤 판별 열이 바뀌었어요. 이 열을 지정한 프로젝트 설정에서 다시 골라 주세요")
    if not any(o["id"] == option for o in col["options"]):
        raise notion.NotionError(f"{col['name']} 열의 마일스톤 태그가 바뀌었어요. 이 태그를 지정한 프로젝트 설정에서 다시 골라 주세요")

    def tagged(page):
        kind = col["type"]
        prop = page["properties"].get(col["name"], {})
        if prop.get("type") != kind or kind not in prop or prop.get("id", col["id"]) != col["id"]:
            raise notion.NotionError("페이지의 마일스톤 판별 열을 읽을 수 없어요. 프로젝트 설정에서 다시 골라 주세요")
        value = prop[kind]
        if kind == "select":
            return value is not None and value["id"] == option
        return any(o["id"] == option for o in value)

    return tagged


def milestone_tag_filters(schema, kinds):
    """Resolve every discriminator on the task DB, independent of the projects' import filters."""
    return {kind: _milestone_tag_filter(schema, *kind) for kind in sorted(kinds)}


def _milestone_kind_query_filter(schema, prop_id, option_id):
    col = schema[prop_id]
    name = next(o["name"] for o in col["options"] if o["id"] == option_id)
    condition = {"contains" if col["type"] == "multi_select" else "equals": name}
    return {"property": col["name"], col["type"]: condition}


def _milestone_status_name(page, cfg, schema, *, same_db):
    props = page["properties"]
    if same_db:
        col = column(schema, cfg, "status")
        prop = props.get(col["name"], {}) if col else {}
    else:
        prop = next((p for p in props.values() if p.get("type") == "status"), {})
    return next(iter(_options(prop)), None)


def _milestone_page_record(page, project, cfg, schema, *, same_db, direct=False):
    page_id = page["id"]
    return {
        "gid": f"notion:{page_id}",
        "key": ticket_key(page_id),
        "unique_id": extract_unique_id(page),
        "name": notion.page_title(page) or "제목 없음",
        "url": page.get("url") or f"https://www.notion.so/{page_id.replace('-', '')}",
        "section": _milestone_status_name(page, cfg, schema, same_db=same_db),
        "last_edited_time": page.get("last_edited_time"),
        "project_gid": f"notion:{project['id']}",
        "project_name": project["name"],
        "direct": direct,
    }


def _query_milestones(client, cfg, schema):
    milestone_source = cfg.get("milestone_data_source_id")
    if not milestone_source:
        return [], False
    same_db = milestone_source == cfg["data_source_id"]
    body: dict[str, object] = {"result_type": "page"}
    if same_db:
        body["filter"] = _milestone_kind_query_filter(
            schema, cfg["milestone_kind_property"], cfg["milestone_kind_option"]
        )
    return list(client.items(f"/data_sources/{milestone_source}/query", body)), same_db


def _parent_fields(parent=None, error=None):
    return {"parent_gid": f"notion:{parent['id']}" if parent else None,
            "parent_name": (notion.page_title(parent) or "제목 없음") if parent else None,
            "parent_url": parent["url"] if parent else None, "in_milestone": int(bool(parent)),
            "milestone_error": error}


def _milestone_parent(client, page, column, source, cache):
    prop = page["properties"].get(column["name"], {})
    if prop.get("type") != "relation" or not isinstance(prop.get("relation"), list):
        raise notion.NotionError("작업의 마일스톤 관계 열을 읽을 수 없어요")
    ids = set(client.relation_ids(page, column))
    if len(ids) > 1:
        raise notion.NotionError(f"마일스톤이 {len(ids)}개 연결되어 있어요. 한 개만 연결한 뒤 다시 동기화하세요")
    if ids:
        page_id = ids.pop()
        if not notion.valid_id(page_id):
            raise notion.NotionError("연결된 마일스톤 페이지 ID를 확인할 수 없어요")
        if page_id not in cache:
            cache[page_id] = client.page(page_id, source)
        return cache[page_id]


def _page_status(page, status_col):
    if not status_col:
        return None, None
    status_prop = (page.get("properties") or {}).get(status_col["name"], {})
    status_val = status_prop.get(status_col["type"]) if status_prop.get("type") == status_col["type"] else None
    if isinstance(status_val, dict):
        return status_val.get("id"), status_val.get("name")
    return None, None


def _milestone_project_config(con, parent_gid, *, project_id=None):
    if project_id:
        return project_id, project_config(con, project_id)
    row = con.execute(
        """SELECT project_gid FROM tickets
           WHERE parent_gid=? AND project_gid LIKE 'notion:%'
           ORDER BY (gid LIKE 'ms:notion:%') DESC, (completed=0 AND assigned=1) DESC, gid LIMIT 1""",
        (parent_gid,),
    ).fetchone()
    if row and row["project_gid"]:
        pid = row["project_gid"].removeprefix("notion:")
        return pid, project_config(con, pid)
    for pid, ms_map in (meta_get(con, SYNC_STATE, {}).get("milestones") or {}).items():
        if isinstance(ms_map, dict) and parent_gid in ms_map:
            return pid, project_config(con, pid)
    return None, None


def _format_external_subtask_item(item):
    who = ", ".join(item["assignees"]) if item["assignees"] else "담당자 없음"
    meta = f"{who} · {item['status']}" if item.get("status") else who
    return f"{item['title']} ({meta})"


def _format_external_subtasks_summary(items):
    if not items:
        return "", "", ""
    labels = [_format_external_subtask_item(item) for item in items]
    summary = ", ".join(labels[:3]) + (f" 외 {len(labels) - 3}개" if len(labels) > 3 else "")
    detail_lines = [f"- {label}" for label in labels[:10]]
    if len(labels) > 10:
        detail_lines.append(f"- 외 {len(labels) - 10}개")
    detail = "\n".join(detail_lines)
    warning = f"다른 담당자 작업 {len(items)}개 진행 중\n{detail}"
    return summary, detail, warning


def _resolve_assignees(client, entries, people_cache):
    if any(pid and not pname for pid, pname in entries) and people_cache is None:
        try:
            people_cache = {p["id"]: p["name"] for p in client.people() if p.get("id") and p.get("name")}
        except notion.NotionError:
            people_cache = {}
    names = []
    for pid, pname in entries:
        name = pname or (people_cache.get(pid) if pid and people_cache is not None else None) or (pid[:8] if pid else None)
        if name and name not in names:
            names.append(name)
    return names, people_cache


def _fetch_milestone_subtasks(con, parent_gid, *, project_id=None, cfg=None, client=None):
    """Fetch all active Notion subtask pages linked to `parent_gid`, ignoring assignee/tag/status filters."""
    if not parent_gid or not parent_gid.startswith("notion:"):
        return [], None
    page_id = parent_gid.removeprefix("notion:")
    if not notion.valid_id(page_id):
        return [], None
    if cfg is None:
        _, cfg = _milestone_project_config(con, parent_gid, project_id=project_id)
    if not cfg or not (
        cfg.get("data_source_id")
        and cfg.get("milestone_data_source_id")
        and notion_membership.milestone_property(cfg)
    ):
        return [], None
    if client is None:
        if not cfg.get("connection_id"):
            return [], None
        client = notion.Client(con, cfg["connection_id"])
    schema = {col["id"]: col for col in client.properties(cfg["data_source_id"])}
    milestone_col = notion_membership.relation_column(schema, cfg, "milestone")
    if not milestone_col:
        return [], client
    kinds = saved_milestone_kinds(con, cfg["data_source_id"]) | milestone_kinds([cfg], cfg["data_source_id"])
    tag_filters = milestone_tag_filters(schema, kinds) if kinds else {}
    status_col = column(schema, cfg, "status")
    done_option = (cfg.get("stage_statuses") or {}).get("done")
    people_col = column(schema, cfg, "people")
    body = {
        "result_type": "page",
        "filter": {"property": milestone_col["name"], "relation": {"contains": page_id}},
    }
    items = []
    for page in client.items(f"/data_sources/{cfg['data_source_id']}/query", body):
        if not notion.active_page(page):
            continue
        cid = page.get("id")
        if not notion.valid_id(cid) or cid == page_id:
            continue
        if tag_filters and any(tagged(page) for tagged in tag_filters.values()):
            continue
        props = page.get("properties") or {}
        status_id, status_name = _page_status(page, status_col)
        completed = bool(done_option and status_id == done_option)
        entries = []
        if people_col:
            people_prop = props.get(people_col["name"], {})
            if people_prop.get("type") == "people":
                for person in people_prop.get("people") or ():
                    if isinstance(person, dict):
                        pid = person.get("id")
                        pname = person.get("name")
                        entries.append((
                            pid if isinstance(pid, str) else None,
                            pname.strip() if isinstance(pname, str) and pname.strip() else None,
                        ))
        items.append({
            "gid": f"notion:{cid}",
            "key": lookup_ticket_key(con, f"notion:{cid}"),
            "title": notion.page_title(page) or "제목 없음",
            "url": page.get("url") or f"https://www.notion.so/{cid.replace('-', '')}",
            "status": status_name,
            "status_id": status_id,
            "completed": completed,
            "assignee_ids": [pid for pid, _ in entries if pid],
            "assignees": [pname for _, pname in entries if pname],
            "_assignee_entries": entries,
        })
    return items, client


def milestone_subtasks(con, parent_gid, *, project_id=None, cfg=None, client=None):
    """Return all active Notion subtasks linked to `parent_gid` without assignee/tag/status filters."""
    items, _ = _fetch_milestone_subtasks(con, parent_gid, project_id=project_id, cfg=cfg, client=client)
    return [{k: v for k, v in item.items() if k != "_assignee_entries"} for item in items]


def external_unfinished_milestone_subtasks(con, parent_gid, *, project_id=None, cfg=None, client=None):
    """Return summary and detail for active, unfinished Notion subtasks not tracked by ticket-pilot."""
    items, client = _fetch_milestone_subtasks(con, parent_gid, project_id=project_id, cfg=cfg, client=client)
    if not items:
        return {"count": 0, "items": [], "summary": "", "detail": "", "warning": ""}
    tracked_gids = {str(s["gid"]) for s in milestone.subtasks(con, parent_gid)}
    kept = [item for item in items if not item["completed"] and item["gid"] not in tracked_gids]
    if not kept:
        return {"count": 0, "items": [], "summary": "", "detail": "", "warning": ""}
    people_cache = None
    out = []
    for item in kept:
        assignees, people_cache = _resolve_assignees(client, item["_assignee_entries"], people_cache)
        out.append({
            "gid": item["gid"],
            "key": item["key"],
            "title": item["title"],
            "url": item["url"],
            "status": item["status"],
            "assignees": assignees,
        })
    summary, detail, warning = _format_external_subtasks_summary(out)
    return {"count": len(out), "items": out, "summary": summary, "detail": detail, "warning": warning}


def _blocked_by_deps(client, page, col, cfg, schema, cache):
    prop = page["properties"].get(col["name"], {})
    if prop.get("type") != "relation" or not isinstance(prop.get("relation"), list):
        raise notion.NotionError("작업의 선행 작업 관계 열을 읽을 수 없어요")
    done_option = cfg.get("stage_statuses", {}).get("done")
    status_col = column(schema, cfg, "status") if done_option else None
    deps = []
    for dep_id in dict.fromkeys(client.relation_ids(page, col)):
        if dep_id == page["id"]:
            continue
        if not notion.valid_id(dep_id):
            raise notion.NotionError("연결된 선행 작업 페이지 ID를 확인할 수 없어요")
        if dep_id not in cache:
            try:
                dep_page = client.read(f"/pages/{dep_id}")
            except notion.APIError as e:
                if e.status == 404:
                    deps.append({"gid": f"notion:{dep_id}", "name": ticket_key(dep_id), "completed": False})
                    continue
                raise
            if dep_page.get("id") != dep_id or not isinstance(dep_page.get("properties"), dict):
                raise notion.NotionError("선행 작업 페이지의 속성을 확인할 수 없어요")
            cache[dep_id] = dep_page
        dep_page = cache[dep_id]
        completed = not notion.active_page(dep_page)
        if not completed and done_option:
            status_id, _ = _page_status(dep_page, status_col)
            if status_id == done_option:
                completed = True
        deps.append({"gid": f"notion:{dep_id}", "name": notion.page_title(dep_page) or "제목 없음", "completed": completed})
    return deps


def matches(con, project, work_tag, rules, *, track_runs=False, account=notion._UNSET, running_rows=None, ms_parent_gids=None):
    cfg = project["notion"]
    validate(cfg)
    client = notion.Client(con, cfg["connection_id"], account=account)
    pages, schema = _query(client, cfg)
    pages = list(pages)
    milestone_col = notion_membership.relation_column(schema, cfg, "milestone")
    blocked_by_col = notion_membership.relation_column(schema, cfg, "blocked_by")
    tag_filters = milestone_tag_filters(schema, milestone_kinds(rules.values()))
    tagged_milestone = tag_filters.get((cfg.get("milestone_kind_property"), cfg.get("milestone_kind_option")))
    parent_cache = {}
    dep_cache = {p["id"]: p for p in pages if notion.valid_id(p.get("id"))}
    membership = notion_membership.Membership(client, cfg["data_source_id"], schema, rules, project["id"])
    if cfg.get("project_page_id"):
        client.page(cfg["project_page_id"], cfg["project_data_source_id"])
    listing = Listing()

    def is_milestone(page):
        return any(tagged(page) for tagged in tag_filters.values())

    def read_parent(gid, page=None):
        parent, error = None, None
        try:
            if page is None and (milestone_col or tag_filters):
                page = client.page(gid.removeprefix("notion:"), cfg["data_source_id"])
                if is_milestone(page):
                    listing.milestones.add(gid)
                    return
            if milestone_col:
                parent = _milestone_parent(client, page, milestone_col, cfg["milestone_data_source_id"], parent_cache)
                if parent and tagged_milestone:
                    own_tag = tagged_milestone(parent)
                    if own_tag or is_milestone(parent):
                        listing.milestones.add(f"notion:{parent['id']}")
                    if not own_tag:
                        # Unified same-DB parent_property also holds normal (--parent) subtasks; only a peer's
                        # milestone tag or a dedicated legacy milestone_property is a milestone link error.
                        if milestone_col["id"] == cfg.get("parent_property") and not is_milestone(parent):
                            parent = None
                        else:
                            raise notion.NotionError("연결된 행에 이 프로젝트의 마일스톤 태그가 없어요. 해당 태그가 붙은 행을 연결하세요")
        except notion.NotionError as e:
            parent, error = None, str(e)
        listing.parents[gid] = _parent_fields(parent, error)

    for page in pages:
        if not notion.active_page(page):
            continue
        page_id = page["id"]
        if not notion.valid_id(page_id):
            raise notion.NotionError("Notion 페이지 ID를 확인할 수 없어요")
        gid = f"notion:{page_id}"
        if is_milestone(page):
            listing.milestones.add(gid)
            continue
        owners, ancestors = membership.resolve(page)
        if owners is notion_membership.UNRESOLVED:
            listing.unresolved.add(gid)
            continue
        if owners is None:
            if cfg.get("project_page_id") or cfg.get("contains_property"):
                continue
        elif project["id"] not in owners:
            continue
        read_parent(gid, page)
        deps = _blocked_by_deps(client, page, blocked_by_col, cfg, schema, dep_cache) if blocked_by_col else []
        open_deps = sum(1 for d in deps if not d["completed"])
        dependencies = [f"notion:{i}" for i in ancestors]
        if tagged_milestone and (parent := listing.parents[gid]["parent_gid"]) and parent not in dependencies:
            dependencies.append(parent)  # editing the parent's tag can invalidate this task's dispatch
        listing.rows[gid] = {**_page_fields(page, cfg, schema, work_tag), "gid": gid, "key": ticket_key(page_id),
                             "unique_id": extract_unique_id(page),
                             "project_gid": f"notion:{project['id']}", "project_name": project["name"],
                             "ancestors": dependencies, "owners": owners,
                             "deps_json": json.dumps(deps, ensure_ascii=False), "open_deps": open_deps}
    if track_runs:
        if cfg.get("milestone_data_source_id"):
            ms_pages, same_db = _query_milestones(client, cfg, schema)
            for page in ms_pages:
                if not notion.active_page(page):
                    continue
                page_id = page.get("id")
                if not notion.valid_id(page_id):
                    raise notion.NotionError("Notion 페이지 ID를 확인할 수 없어요")
                gid = f"notion:{page_id}"
                if same_db:
                    if tagged_milestone and not tagged_milestone(page):
                        continue
                    listing.milestones.add(gid)
                    try:
                        owners, _ = membership.resolve(page)
                    except notion.PageNotFound:
                        continue
                    except notion.APIError as e:
                        if e.status == 404:
                            continue
                        raise
                    if owners is notion_membership.UNRESOLVED:
                        continue
                    if owners is None:
                        if cfg.get("project_page_id") or cfg.get("contains_property"):
                            continue
                    elif project["id"] not in owners:
                        continue
                parent_cache[page_id] = page
                listing.milestone_pages[gid] = _milestone_page_record(
                    page, project, cfg, schema, same_db=same_db, direct=False
                )
        if ms_parent_gids is not None:
            tracked_ms_parents = list(ms_parent_gids)
        else:
            tracked_ms_parents = [
                parent_gid
                for parent_gid, in con.execute(
                    """SELECT DISTINCT parent_gid FROM tickets
                       WHERE project_gid=? AND gid LIKE 'ms:notion:%'
                         AND completed=0 AND assigned=1 AND parent_gid IS NOT NULL""",
                    ("notion:" + project["id"],),
                ).fetchall()
            ]
        for parent_gid in tracked_ms_parents:
            if parent_gid in listing.milestone_pages or parent_gid in listing.closed_milestones:
                continue
            page_id = parent_gid.removeprefix("notion:")
            if not notion.valid_id(page_id):
                continue
            if page_id in parent_cache:
                page = parent_cache[page_id]
            else:
                try:
                    page = client.read(f"/pages/{page_id}")
                except notion.APIError as e:
                    if e.status == 404:
                        listing.closed_milestones[parent_gid] = (
                            "deleted",
                            "Notion 마일스톤 페이지가 삭제되었거나 접근할 수 없어요 (404)",
                        )
                    continue
                except notion.NotionError:
                    continue
            if not isinstance(page, dict) or page.get("id") != page_id or not isinstance(page.get("properties"), dict):
                continue
            if not notion.active_page(page):
                listing.closed_milestones[parent_gid] = (
                    "archived",
                    "Notion 마일스톤 페이지가 아카이브/휴지통 상태예요",
                )
                continue
            parent_cache[page_id] = page
            in_task_db = (page.get("parent") or {}).get("data_source_id") == cfg["data_source_id"]
            if in_task_db and tagged_milestone:
                try:
                    if tagged_milestone(page):
                        listing.milestones.add(parent_gid)
                except notion.NotionError:
                    pass
            listing.milestone_pages[parent_gid] = _milestone_page_record(
                page, project, cfg, schema, same_db=in_task_db, direct=True
            )
        # A stage write may exclude a running page from the import query. Its owner still needs current routing.
        has_ms_rule = bool(milestone_col or tag_filters)
        if running_rows is not None:
            gids = [gid for gid, needs_check in running_rows if has_ms_rule or needs_check]
        else:
            running = con.execute("""SELECT t.gid FROM tickets t WHERE project_gid=? AND completed=0
                                     AND gid LIKE 'notion:%' AND (? OR in_milestone=1 OR milestone_error IS NOT NULL)
                                     AND (SELECT state FROM runs WHERE ticket_gid=t.gid ORDER BY id DESC LIMIT 1) != 'abandoned'""",
                                  ("notion:" + project["id"], has_ms_rule))
            gids = [gid for gid, in running.fetchall()]
        for gid in gids:
            if gid not in listing.parents and gid not in listing.milestones:
                read_parent(gid)
    return listing


def _version(project, work_tag, rules):
    cfg = {k: v for k, v in project["notion"].items() if k != "stage_statuses"}
    if cfg.get("blocked_by_property"):
        cfg["blocked_by_done_status"] = (project["notion"].get("stage_statuses") or {}).get("done")
    inputs = [cfg, work_tag]
    if peers := {k: v for k, v in rules.items() if k != project["id"]}:
        inputs.append(peers)
    data = json.dumps(inputs, sort_keys=True).encode()
    return hashlib.sha256(data).hexdigest()


def begin_sync(con, projects):
    """Number listings in the same short write transaction as load_map, before reading any network pages."""
    if not projects and not meta_get(con, SYNC_STATE, {}).get("projects"):
        return None
    generation = meta_get(con, "notion_sync_generation", 0) + 1
    meta_set(con, "notion_sync_generation", generation)
    return generation


def page_edited(con, gid, page, source, schema):
    """Project a write response even outside the filter. Only a fresh listing may update membership."""
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    snapshot = meta_get(con, SYNC_STATE, {})
    generation = meta_get(con, "notion_sync_generation", 0)
    edited = snapshot.setdefault("edited", {})
    edited[gid] = generation
    for child, ancestors in snapshot.get("ancestors", {}).items():
        if gid in ancestors:
            edited[child] = generation
    meta_set(con, SYNC_STATE, snapshot)
    if (not page or page.get("id") != gid.removeprefix("notion:") or not page.get("properties")
            or not page.get("url") or not page.get("last_edited_time")):
        return  # partial page response
    owner = con.execute("SELECT project_gid FROM tickets WHERE gid=?", (gid,)).fetchone()
    cfg = project_config(con, owner[0].removeprefix("notion:")) if owner else None
    if cfg and cfg["data_source_id"] == source:
        fields = _page_fields(page, cfg, schema)
        con.execute("""UPDATE tickets SET name=:name, url=:url, notes=:notes, due_on=:due_on, section=:section,
                       tags=:tags, asana_modified_at=:asana_modified_at WHERE gid=:gid""",
                    {**fields, "gid": gid})


def prepare_fetch(con, projects, *, track_runs: bool = True) -> tuple[dict[str, dict], dict[str, list[tuple[str, bool]]]]:
    """Pre-read connection accounts and active run ticket GIDs on the main thread before parallel HTTP fetches."""
    accounts = {row["id"]: dict(row) for row in con.execute("SELECT * FROM notion_connections").fetchall()}
    running_by_project: dict[str, list[tuple[str, bool]]] = {}
    if track_runs and projects:
        rows = con.execute(
            """SELECT t.project_gid, t.gid, (t.in_milestone=1 OR t.milestone_error IS NOT NULL) AS needs_check
               FROM tickets t WHERE t.completed=0 AND t.gid LIKE 'notion:%'
                 AND (SELECT state FROM runs WHERE ticket_gid=t.gid ORDER BY id DESC LIMIT 1) != 'abandoned'"""
        ).fetchall()
        for row in rows:
            running_by_project.setdefault(row["project_gid"], []).append((row["gid"], bool(row["needs_check"])))
        ms_rows = con.execute(
            """SELECT DISTINCT project_gid, parent_gid FROM tickets
               WHERE gid LIKE 'ms:notion:%' AND completed=0 AND assigned=1 AND parent_gid IS NOT NULL"""
        ).fetchall()
        for row in ms_rows:
            running_by_project.setdefault(f"ms:{row['project_gid']}", []).append((row["parent_gid"], True))
    return accounts, running_by_project


def fetch_project(project, projects, work_tag, accounts, running_by_project, *, track_runs: bool = True):
    rules = notion_membership.settings(projects, project["notion"]["data_source_id"])
    key = (project["id"], _version(project, work_tag, rules))
    account = accounts.get((project.get("notion") or {}).get("connection_id"))
    running_rows = running_by_project.get("notion:" + project["id"], ())
    ms_parent_gids = (
        [gid for gid, _ in running_by_project.get("ms:notion:" + project["id"], ())]
        if track_runs else None
    )
    try:
        listing = matches(
            None, project, work_tag, rules,
            track_runs=track_runs, account=account, running_rows=running_rows, ms_parent_gids=ms_parent_gids,
        )
    except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
        listing = Listing(error=str(e))
    return key, listing


def fetch(con, projects, work_tag, *, through=None):
    """Finish each remote listing before taking the sync writer lock. Keep only complete project results."""
    selected = []
    for p in projects:
        selected.append(p)
        if p is through:
            break
    if not selected:
        return {}
    if len(selected) == 1:
        p = selected[0]
        rules = notion_membership.settings(projects, p["notion"]["data_source_id"])
        key = (p["id"], _version(p, work_tag, rules))
        try:
            return {key: matches(con, p, work_tag, rules, track_runs=through is None)}
        except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
            return {key: Listing(error=str(e))}
    accounts, running_by_project = prepare_fetch(con, selected, track_runs=through is None)
    track_runs = through is None
    eff = active_effects()
    if eff is not None and eff.deterministic:
        return dict(
            fetch_project(p, projects, work_tag, accounts, running_by_project, track_runs=track_runs)
            for p in selected
        )
    parent_ctx = contextvars.copy_context()
    with ThreadPoolExecutor(max_workers=min(FETCH_MAX_WORKERS, len(selected))) as pool:
        results = pool.map(
            lambda p: parent_ctx.copy().run(
                fetch_project, p, projects, work_tag, accounts, running_by_project, track_runs=track_runs
            ),
            selected,
        )
        return dict(results)


def _run_owners(con):
    # Once dispatched, a different project's filter must not take over this page's run or status writes.
    return dict(con.execute("""SELECT t.gid, t.project_gid FROM tickets t JOIN runs r ON r.id=(
                                 SELECT max(id) FROM runs WHERE ticket_gid=t.gid)
                               WHERE t.gid LIKE 'notion:%' AND r.state != 'abandoned'"""))


def _batches(con, projects, work_tag, listings, run_owners):
    # A page has one owner, the first matching configured project. Keep previous ownership on a failed
    # listing, or just for its unresolved pages, when the settings still match.
    current, confirmed_sources, confirmed_owners = [], {}, {}
    milestones_by_source = {}
    for p in projects:
        source = p["notion"]["data_source_id"]
        rules = notion_membership.settings(projects, source)
        version = _version(p, work_tag, rules)
        listing = listings.get((p["id"], version), Listing(error="조회 중 설정이 바뀌었어요. 다음 동기화에서 다시 읽어요"))
        confirmed_sources.update(dict.fromkeys(listing.rows, source))
        confirmed_sources.update(dict.fromkeys(listing.milestones, source))
        milestones_by_source.setdefault(source, set()).update(listing.milestones)
        for gid, row in listing.rows.items():
            if row["owners"] is not None:
                confirmed_owners.setdefault(gid, set()).update(row["owners"])
        current.append((p, version, listing))
    previous = meta_get(con, SYNC_STATE, {}).get("projects", {})
    claimed = set()
    for p, version, listing in current:
        pid = p["id"]
        source = p["notion"]["data_source_id"]
        # A peer may have seen the marker after this query, or read it through a child's relation.
        marked = milestones_by_source[source]
        for gid in marked & listing.rows.keys():
            del listing.rows[gid]
        for gid in marked & run_owners.keys():
            if run_owners[gid] == f"notion:{pid}":
                listing.parents[gid] = _parent_fields(error="진행 중인 작업에 마일스톤 태그가 붙었어요. 작업을 계속하려면 태그를 제거하세요")
        gids = set(listing.rows)
        if (listing.error or listing.unresolved) and previous.get(pid, {}).get("version") == version:
            held = {gid for gid, in con.execute("SELECT gid FROM tickets WHERE project_gid=? AND assigned=1",
                                                (f"notion:{pid}",))}
            if not listing.error:
                held &= listing.unresolved
            # A successful listing can confirm a move to another DB or an explicit owner in this DB.
            gids.update(gid for gid in held - marked if confirmed_sources.get(gid, source) == source
                        and (gid not in confirmed_owners or pid in confirmed_owners[gid]))
        owned = {gid for gid in gids - claimed if gid not in run_owners or run_owners[gid] == f"notion:{pid}"}
        claimed.update(owned)
        yield p, version, listing, owned


def _dispatch_source(con, project_gid, gid, parent_gid=None):
    doc = effective_config(read_config(con))
    pid = project_gid.removeprefix("notion:")
    projects = [p for p in doc["project_map"]["projects"] if p["source"] == "notion"]
    project = next((p for p in projects if p["id"] == pid), None)
    snapshot = meta_get(con, SYNC_STATE, {})
    if gid in snapshot.get("edited", {}) or parent_gid in snapshot.get("edited", {}):
        raise notion.NotionError("수정한 페이지의 가져오기 조건을 다음 동기화에서 확인한 뒤 작업을 시작해요")
    state = snapshot.get("projects", {}).get(pid, {})
    rules = notion_membership.settings(projects, project["notion"]["data_source_id"]) if project else {}
    if not project or not state.get("ready") or state["version"] != _version(project, doc["settings"]["asana_tag"], rules):
        raise notion.NotionError("현재 프로젝트 조건으로 동기화한 뒤 작업을 시작해요")
    if gid in state.get("unresolved", []):
        raise notion.NotionError("공유 작업 DB의 프로젝트 소속을 확인한 뒤 작업을 시작해요")
    return project["notion"]["connection_id"], state["version"]


def retry_error(con, ticket, *, lock=False):
    """Filtered runs may resume once sync has confirmed their current role and routing."""
    # A peer can introduce the first marker on this DB right up to a relaunch.
    if lock and ticket["gid"].startswith("notion:") and not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    if uses_milestone_kind(con, ticket):
        try:
            _dispatch_source(con, ticket["project_gid"], ticket["gid"], ticket["parent_gid"])
        except notion.NotionError as e:
            return str(e)
        current = con.execute("SELECT stage, project_gid, parent_gid, milestone_error FROM tickets WHERE gid=?",
                              (ticket["gid"],)).fetchone()
        if not current or any(current[k] != ticket[k] for k in ("stage", "project_gid", "parent_gid")):
            return "동기화 중 작업 단계나 마일스톤 연결이 바뀌었어요"
        return current["milestone_error"]


def _queued_ticket(con, ticket, repo, source, *, compute_stage_fn, chosen_repo_fn):
    project_gid = ticket["project_gid"]
    current = con.execute("SELECT * FROM tickets WHERE gid=?", (ticket["gid"],)).fetchone()
    if (not current or current["project_gid"] != project_gid or current["parent_gid"] != ticket["parent_gid"]
            or compute_stage_fn(con, current) != "queued"
            or chosen_repo_fn(con, current) != repo or _dispatch_source(con, project_gid, current["gid"]) != source):
        raise notion.NotionError("페이지를 읽는 동안 대기열이나 프로젝트 설정이 바뀌었어요")
    return current


def queued_page(con, ticket, repo, *, compute_stage_fn, chosen_repo_fn):
    source = _dispatch_source(con, ticket["project_gid"], ticket["gid"])
    client = notion.Client(con, source[0])
    markdown = client.markdown(ticket["gid"].removeprefix("notion:"))
    # A sync, skip or project edit can finish while the body is in flight. Build the brief from the current row.
    return _queued_ticket(
        con, ticket, repo, source, compute_stage_fn=compute_stage_fn, chosen_repo_fn=chosen_repo_fn
    ), markdown


def worktree_guard(con, ticket, repo, *, compute_stage_fn, chosen_repo_fn):
    # A separate source can switch to the task DB while worktree discovery or git fetch is running.
    if ticket["gid"].startswith("notion:"):
        source = _dispatch_source(con, ticket["project_gid"], ticket["gid"])

        def check(*, lock=True):
            # After the git fetch, serialize the local worktree/adoption and run insert with role changes.
            if lock and not con.in_transaction:
                con.execute("BEGIN IMMEDIATE")
            _queued_ticket(
                con, ticket, repo, source, compute_stage_fn=compute_stage_fn, chosen_repo_fn=chosen_repo_fn
            )

        return check


def _repo_override(old, project_gid, repos):
    # An override can name any registered repo, even for a project without mapped repos.
    if old and old["project_gid"] == project_gid and old["repo_override"] in repos:
        return old["repo_override"]
    return None


def _has_protected_milestone_pr(con, ms_gid):
    status_placeholders = ",".join("?" for _ in ACTIVE_RELEASE_STATUSES)
    active_statuses = tuple(s.value for s in ACTIVE_RELEASE_STATUSES)
    has_pr = con.execute(
        f"""SELECT 1 FROM prs p
            WHERE p.ticket_gid=?
              AND (p.state='OPEN'
                   OR (p.state='MERGED' AND p.prod_at IS NULL
                       AND (p.release_id IS NULL
                            OR EXISTS (SELECT 1 FROM releases rel WHERE rel.id=p.release_id AND rel.status IN ({status_placeholders})))))
            LIMIT 1""",
        (ms_gid, *active_statuses),
    ).fetchone()
    if has_pr:
        return True
    return bool(
        con.execute(
            f"""SELECT 1 FROM releases
                WHERE status IN ({status_placeholders})
                  AND (ticket_gid=? OR prs_json LIKE ?)
                LIMIT 1""",
            (*active_statuses, ms_gid, f'%"ticket_gid": "{ms_gid}"%'),
        ).fetchone()
    )


def _close_deleted_milestones(con, project_gid, closed_milestones, ts):
    for parent_gid, (close_code, reason) in closed_milestones.items():
        ms_rows = con.execute(
            """SELECT * FROM tickets
               WHERE gid LIKE 'ms:notion:%' AND project_gid=? AND parent_gid=? AND completed=0 AND assigned=1""",
            (project_gid, parent_gid),
        ).fetchall()
        for ms_row in ms_rows:
            if _has_protected_milestone_pr(con, ms_row["gid"]):
                continue
            con.execute(
                "UPDATE tickets SET assigned=0, ms_done_at=NULL, approve_requested_at=NULL WHERE gid=?",
                (ms_row["gid"],),
            )
            active_runs = con.execute(
                "SELECT id, repo, worktree_name FROM runs WHERE ticket_gid=? AND state='active'",
                (ms_row["gid"],),
            ).fetchall()
            for r in active_runs:
                con.execute(
                    "UPDATE runs SET state='abandoned', updated_at=? WHERE id=?",
                    (ts, r["id"]),
                )
                stall.clear_state(con, r["id"])
                event(
                    con,
                    "abandoned",
                    f"{ms_row['key']}: {reason} (run {r['id']} abandoned)",
                    ms_row["gid"],
                    run_id=r["id"],
                    data={"reason": close_code, "parent_gid": parent_gid, "repo": r["repo"], "worktree": r["worktree_name"]},
                )
            event(
                con,
                "milestone",
                f"{ms_row['key']}: {reason}; 닫힘으로 정리했어요",
                ms_row["gid"],
                data={"reason": close_code, "parent_gid": parent_gid},
            )
            con.execute("DELETE FROM notion_status_queue WHERE ticket_gid=?", (ms_row["gid"],))
        still_open = con.execute(
            "SELECT 1 FROM tickets WHERE gid LIKE 'ms:notion:%' AND parent_gid=? AND completed=0 AND assigned=1 LIMIT 1",
            (parent_gid,),
        ).fetchone()
        if not still_open:
            con.execute("DELETE FROM notion_status_queue WHERE ticket_gid=?", (parent_gid,))


def sync(con, generation, listings, ts, new_tagged):
    if generation is None:
        return {}
    # Settings may have changed during the network reads. Apply results against the same snapshot as the write.
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    snapshot = meta_get(con, SYNC_STATE, {})
    if snapshot.get("generation", 0) >= generation:
        return {}  # a more recent dashboard refresh or tick already applied its results
    edited = {gid: gen for gid, gen in snapshot.get("edited", {}).items() if gen >= generation}
    ancestors = snapshot.get("ancestors", {})
    tracked_milestones = dict(snapshot.get("milestones", {}))
    previous = con.execute("SELECT gid FROM tickets WHERE gid LIKE 'notion:%' AND assigned=1").fetchall()
    doc = effective_config(read_config(con))
    projects = [p for p in doc["project_map"]["projects"] if p["source"] == "notion"]
    seen, errors, state = set(edited), {}, {}
    run_owners = _run_owners(con)
    for p, version, listing, owned in _batches(con, projects, doc["settings"]["asana_tag"], listings, run_owners):
        state[p["id"]] = {"version": version, "ready": not listing.error}
        if held := owned & listing.unresolved:
            state[p["id"]]["unresolved"] = sorted(held)
        seen.update(owned)
        if listing.error:
            errors[p["id"]] = listing.error
            event(con, "error", f"Notion 동기화 ({p['name']}): {listing.error}")
            # A peer can still have confirmed the role of this project's active run.
        else:
            tracked_milestones[p["id"]] = {
                gid: {**info, "last_seen": ts} for gid, info in listing.milestone_pages.items()
            }
            for parent_gid, info in listing.milestone_pages.items():
                if not _has_existing_milestone_key(con, parent_gid):
                    resolve_ticket_key(con, parent_gid, p["id"], unique_id=info.get("unique_id"))
                milestone.refresh_parent(con, parent_gid, info["name"], info["url"])
                con.execute(
                    """UPDATE tickets SET last_seen=?
                       WHERE parent_gid=? AND gid LIKE 'ms:notion:%' AND completed=0 AND assigned=1""",
                    (ts, parent_gid),
                )
                con.execute(
                    """UPDATE tickets SET parent_name=?, parent_url=?
                       WHERE parent_gid=? AND in_milestone=1 AND gid LIKE 'notion:%'
                         AND (parent_name IS NOT ? OR parent_url IS NOT ?)""",
                    (info["name"], info["url"], parent_gid, info["name"], info["url"]),
                )
            if listing.closed_milestones:
                _close_deleted_milestones(con, "notion:" + p["id"], listing.closed_milestones, ts)
        for gid, row in listing.rows.items():
            if gid not in owned:
                continue
            # The first listing of a new dependency may already have been overtaken by a parent edit.
            if changed := [edited[parent] for parent in row["ancestors"] if parent in edited]:
                edited[gid] = max(max(changed), edited.get(gid, 0))
            if gid in edited:
                continue
            if row["ancestors"]:
                ancestors[gid] = row["ancestors"]
            else:
                ancestors.pop(gid, None)
            old = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
            if not old and _has_legacy_milestone_key(con, gid):
                key = row["key"]
            else:
                key = resolve_ticket_key(con, gid, p["id"], unique_id=row.get("unique_id"))
            already_tagged = old and (old["completed"] or (old["assigned"] and old["has_tag"]))
            if row["has_tag"] and gid not in run_owners and not already_tagged:
                new_tagged.append(key)
            con.execute("""INSERT INTO tickets(gid,key,name,url,project_gid,project_name,notes,section,tags,has_tag,
                                               asana_modified_at,assigned,deps_json,open_deps,first_seen,last_seen,repo_override,due_on)
                           VALUES(:gid,:key,:name,:url,:project_gid,:project_name,:notes,:section,:tags,:has_tag,
                                  :asana_modified_at,1,:deps_json,:open_deps,:ts,:ts,:repo_override,:due_on)
                           ON CONFLICT(gid) DO UPDATE SET name=excluded.name,url=excluded.url,project_gid=excluded.project_gid,
                             project_name=excluded.project_name,notes=excluded.notes,section=excluded.section,tags=excluded.tags,
                             has_tag=excluded.has_tag,asana_modified_at=excluded.asana_modified_at,assigned=1,
                             deps_json=excluded.deps_json,open_deps=excluded.open_deps,
                             last_seen=excluded.last_seen,repo_override=excluded.repo_override,due_on=excluded.due_on""",
                        {**row, "key": key, "repo_override": _repo_override(old, row["project_gid"], doc["project_map"]["repos"]),
                         "project_name": p["name"], "ts": ts})
        for gid, parent in listing.parents.items():
            active = run_owners.get(gid) == "notion:" + p["id"]
            if gid in edited or (gid not in owned and not active):
                continue
            old = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
            if error := parent["milestone_error"]:
                if error != old["milestone_error"]:
                    event(con, "error", f"{old['key']}: {error}", gid)
                if active:
                    # Keep the last known branch until the owner resolves an ambiguous relation.
                    parent = {k: old[k] if k != "milestone_error" else error for k in parent}
            if any(old[k] != v for k, v in parent.items()):
                if old["parent_gid"] != parent["parent_gid"] or old["milestone_error"] != parent["milestone_error"]:
                    con.execute("UPDATE tickets SET approve_requested_at=NULL,auto_approved_sha=NULL WHERE gid=?", (gid,))
                con.execute("""UPDATE tickets SET parent_gid=:parent_gid,parent_name=:parent_name,parent_url=:parent_url,
                               in_milestone=:in_milestone,milestone_error=:milestone_error WHERE gid=:gid""", {**parent, "gid": gid})
                if parent["parent_gid"] and not parent["milestone_error"]:
                    milestone.refresh_parent(con, parent["parent_gid"], parent["parent_name"], parent["parent_url"])
    current_pids = {p["id"] for p in projects}
    meta_set(con, SYNC_STATE, {"generation": generation, "projects": state, "edited": edited,
                               "ancestors": {gid: parents for gid, parents in ancestors.items() if gid in seen},
                               "milestones": {pid: ms for pid, ms in tracked_milestones.items() if pid in current_pids}})
    con.executemany("UPDATE tickets SET assigned=0 WHERE gid=?", [(r[0],) for r in previous if r[0] not in seen])
    return errors


def preview(con, projects, project, work_tag, *, compute_stage_fn):
    cfg = project["notion"]
    validate(cfg)
    # All rules on the same source determine membership. Only earlier projects break ties.
    relevant = []
    for p in projects:
        if p["id"] == project["id"]:
            relevant.append(project)
        elif p["source"] == "notion" and p["notion"]["data_source_id"] == cfg["data_source_id"]:
            relevant.append(p)
    if project not in relevant:
        relevant.append(project)
    listings = fetch(con, relevant, work_tag, through=project)
    for p, _, listing, owned in _batches(con, relevant, work_tag, listings, _run_owners(con)):
        if p is not project:
            continue
        if listing.error:
            raise notion.NotionError(listing.error)
        items = []
        registered = {r[0] for r in con.execute("SELECT name FROM repos")}
        repos = [{"repo": name} for name in project["repos"]]
        for gid, row in listing.rows.items():
            old = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
            ticket = {"completed": 0, "skip": 0, "open_deps": 0, **(dict(old) if old else {}), **row, **listing.parents[gid],
                      "repo_override": _repo_override(old, row["project_gid"], registered), "assigned": 1}
            stage = "other_project" if gid not in owned else compute_stage_fn(con, ticket, repos=repos)
            items.append({"gid": gid, "title": row["name"], "stage": stage, "auto_start": stage == "queued"})
        return {"count": len(items), "tickets": items}
