"""Project-scoped Notion page commands used by the CLI, chat, ticket agents and host."""
from __future__ import annotations

import fcntl
import json
import os
import sqlite3
import threading
from contextlib import contextmanager
from datetime import date
from functools import cached_property

from . import notion, notion_membership, notion_tickets
from . import config_runtime
from . import runtime
from .domain import parse_notion_page_id
from .storage import db as storage_db
from .storage import records


class InvalidFields(notion.NotionError):
    """The requested values cannot be written to the configured columns."""


class DepNotFound(notion.PageNotFound):
    """A referenced dependency page is absent from the selected data source."""


class MilestoneUnsupported(notion.NotionError):
    """The configured import and dispatch values cannot be written to a milestone task."""


class CreateRecordError(notion.NotionError):
    def __init__(self, message, created):
        super().__init__(message)
        self.created = created


@contextmanager
def page_lock(page_id):
    """Serialize tp's read/modify/write of a page across dashboard, tick and CLI processes."""
    if not notion.valid_id(page_id):
        raise notion.NotionError("Notion 페이지 ID를 확인할 수 없어요")
    folder = runtime.DB_PATH.parent / "notion-page-locks"
    folder.mkdir(parents=True, exist_ok=True)
    with (folder / page_id).open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def parse_page_id(ref):
    """Extract a canonical Notion page UUID from NT-..., notion:..., bare UUID, or Notion page URL."""
    return parse_notion_page_id(ref)


def _milestone_query_filter(schema, cfg):
    prop, option = (cfg[k] for k in notion_tickets.MILESTONE_KIND_FIELDS)
    notion_tickets.milestone_tag_filters(schema, {(prop, option)})
    col = schema[prop]
    name = next(o["name"] for o in col["options"] if o["id"] == option)
    condition = {"contains" if col["type"] == "multi_select" else "equals": name}
    return {"property": col["name"], col["type"]: condition}


def _rich_text(text):
    if not text.strip():
        raise notion.NotionError("빈 텍스트를 입력할 수 없어요")
    return [{"type": "text", "text": {"content": text[i:i + 2000]}} for i in range(0, len(text), 2000)]


def _option(column, value, *, new_tag=False, by_id=False):
    for option in column["options"]:
        if value == option["id"] or (not by_id and value == option["name"]):
            return {"id": option["id"]}
    if new_tag and value.strip():
        return {"name": value}
    names = ", ".join(o["name"] for o in column["options"])
    raise InvalidFields(f"{column['name']} 열에 해당 선택지가 없어요. 현재 선택지: {names}")


class ProjectPages:
    def __init__(self, con, cfg, *, source=None, client=None):
        self.con = con
        self.cfg = cfg
        self.client = client or notion.Client(con, cfg["connection_id"])
        self.source = source or cfg["data_source_id"]

    @cached_property
    def schema(self):
        return {col["id"]: col for col in self.client.properties(self.source)}

    def column(self, role):
        cfg = self.cfg if self.source == self.cfg["data_source_id"] else {}
        col = notion_tickets.column(self.schema, cfg, role)
        if col:
            return col
        label = {"people": "담당자", "date": "마감일", "tag": "태그", "status": "상태", "title": "제목"}[role]
        raise InvalidFields(f"프로젝트 설정에서 {label} 열을 확인하세요")

    def fields(self, title, assignee, due):
        props = {}
        if title is not None:
            props[self.column("title")["id"]] = {"title": _rich_text(title)}
        if assignee is not None:
            user = self.client.account["user_id"] if assignee == "me" else assignee
            if user != "none" and not notion.valid_id(user):
                matches = [p["id"] for p in self.client.people() if p["name"] == user]
                if len(matches) != 1:
                    raise notion.NotionError("담당자 이름이 없거나 겹쳐요. Notion 사용자 ID를 지정하세요")
                user = matches[0]
            props[self.column("people")["id"]] = {"people": [] if user == "none" else [{"id": user}]}
        if due is not None:
            try:
                value = None if due == "none" else {"start": date.fromisoformat(due).isoformat()}
            except ValueError:
                raise notion.NotionError("마감일은 YYYY-MM-DD 또는 none으로 입력하세요") from None
            props[self.column("date")["id"]] = {"date": value}
        return props

    def find_parent(self, ref, *, milestone=False, label="부모 작업"):
        target_source = self.cfg["milestone_data_source_id"] if milestone else self.source
        page_id = parse_page_id(ref)
        if not page_id and self.con is not None and (ref or "").strip():
            key_ref = ref.strip()
            local = {
                gid for gid, in self.con.execute(
                    """SELECT gid FROM tickets WHERE gid LIKE 'notion:%' AND lower(key)=lower(?)
                       UNION
                       SELECT gid FROM notion_ticket_keys WHERE lower(key)=lower(?)""",
                    (key_ref, key_ref),
                ).fetchall()
            }
            if len(local) == 1:
                page_id = next(iter(local)).removeprefix("notion:")
            elif len(local) > 1:
                kind = "마일스톤" if milestone else label
                choices = ", ".join(sorted(local)[:10])
                raise notion.PageNotFound(f"{kind} 후보가 여러 개예요. gid를 지정하세요: {choices}")
        if not page_id:
            query = (ref or "").strip()
            kind = "마일스톤" if milestone else label
            if not query:
                raise notion.PageNotFound(f"{kind}의 제목이나 티켓 키를 입력하세요")
            target = self if target_source == self.source else ProjectPages(self.con, self.cfg, source=target_source, client=self.client)
            title_filter = {"property": target.column("title")["name"], "title": {"contains": query}}
            if milestone and target_source == self.source:
                query_filter = {"and": [title_filter, _milestone_query_filter(target.schema, self.cfg)]}
            else:
                query_filter = title_filter
            rows = self.client.rows(target_source, query_filter=query_filter)
            candidates = [r for r in rows if r["name"] == query] or rows
            if not candidates:
                db_label = "마일스톤 DB" if milestone and target_source != self.source else "작업 DB"
                raise notion.PageNotFound(f"{db_label}에서 {kind}을 찾을 수 없어요: {ref}")
            if len(candidates) > 1:
                choices = ", ".join(
                    f"{r['name']} ({notion_tickets.lookup_ticket_key(self.con, 'notion:' + r['id'])})"
                    for r in candidates[:10]
                )
                raise notion.PageNotFound(f"{kind} 후보가 여러 개예요. 티켓 키를 지정하세요: {choices}")
            page_id = candidates[0]["id"]
        try:
            page = self.client.page(page_id, target_source)
        except notion.APIError as e:
            if e.status == 404:
                raise notion.PageNotFound(f"{ref}: {e}") from e
            raise
        if milestone and target_source == self.source:
            kinds = notion_tickets.milestone_tag_filters(self.schema, notion_tickets.milestone_kinds([self.cfg]))
            if not any(tagged(page) for tagged in kinds.values()):
                raise notion.PageNotFound(f"이 프로젝트의 마일스톤 태그가 없는 페이지예요: {ref}")
        return page_id

    def create(self, args, *, milestone=None, milestone_parent=False):
        props = self.fields(args.title, args.assignee, args.due)
        filters = self.milestone_task_filters(args.tag) if milestone else self.create_filters(args.status, args.tag)
        if args.parent is not None or milestone:
            role = "milestone" if milestone else "parent"
            col = notion_membership.relation_column(self.schema, self.cfg, role)
            if not col:
                raise InvalidFields("프로젝트 설정에서 상위 항목 관계 열을 먼저 골라 주세요")
            props[col["id"]] = {"relation": [{"id": self.find_parent(milestone or args.parent, milestone=bool(milestone))}]}
        if deps := getattr(args, "depends_on", None):
            col = notion_membership.relation_column(self.schema, self.cfg, "blocked_by")
            if not col:
                raise InvalidFields("프로젝트 설정에서 선행 작업 관계 열을 먼저 골라 주세요")
            if col["id"] in props:
                raise InvalidFields("선행 작업 관계 열은 다른 관계 열과 따로 골라 주세요")
            dep_ids = []
            for ref in dict.fromkeys(deps):
                try:
                    dep_id = self.find_parent(ref, label="선행 작업")
                except notion.PageNotFound as e:
                    raise DepNotFound(str(e)) from e
                if dep_id not in dep_ids:
                    dep_ids.append(dep_id)
            props[col["id"]] = {"relation": [{"id": dep_id} for dep_id in dep_ids]}
        task_db = self.source == self.cfg["data_source_id"]
        if task_db and (col := notion_membership.relation_column(self.schema, self.cfg, "project")):
            row = self.cfg["project_page_id"]
            if col["id"] in props and props[col["id"]]["relation"] != [{"id": row}]:
                raise InvalidFields("프로젝트 관계와 부모 관계에 서로 다른 행을 지정할 수 없어요")
            self.client.page(row, self.cfg["project_data_source_id"])
            props[col["id"]] = {"relation": [{"id": row}]}
        if milestone_parent and task_db:
            prop, option = (self.cfg[k] for k in notion_tickets.MILESTONE_KIND_FIELDS)
            notion_tickets.milestone_tag_filters(self.schema, {(prop, option)})
            kind = self.schema[prop]["type"]
            props[prop] = {kind: [{"id": option}] if kind == "multi_select" else {"id": option}}
        body = {"parent": {"type": "data_source_id", "data_source_id": self.source}, "properties": {**props, **filters}}
        if args.body:
            body["markdown"] = args.body
        return self.client.write("POST", "/pages", body, "콘텐츠 추가")

    def create_filters(self, status, names, *, milestone=False):
        props = {}
        if status is not None:
            col = self.column("status")
            props[col["id"]] = {col["type"]: _option(col, status)}
        if names or milestone:
            col = self.column("tag")
            tags = []
            if milestone:
                if option := self.cfg.get("tag_option"):
                    tags.append(_option(col, option, by_id=True))
                work_tag = config_runtime.settings()["asana_tag"]
                work_option = next((o for o in col["options"] if o["name"].casefold() == work_tag.casefold()), None)
                choice = {"id": work_option["id"]} if work_option else {"name": work_tag}
                if choice not in tags:
                    tags.append(choice)
                if col["type"] == "select" and len(tags) > 1:
                    raise InvalidFields("가져오기 태그와 작업 태그가 다르면 Notion 태그 열을 다중 선택으로 설정하세요")
            for name in names or []:
                choice = _option(col, name, new_tag=True)
                if choice not in tags:
                    tags.append(choice)
            if col["type"] == "select" and len(tags) != 1:
                raise InvalidFields("단일 선택 열에는 태그를 하나만 지정하세요")
            if milestone:
                markers = notion_tickets.saved_milestone_kinds(self.con, self.source)
                if any((col["id"], choice.get("id")) in markers for choice in tags):
                    raise InvalidFields("마일스톤 판별 태그를 하위 티켓에 쓸 수 없어요. 가져오기 태그와 작업 태그를 확인하세요")
            value = {col["type"]: tags if col["type"] == "multi_select" else tags[0]}
            if col["id"] in props and props[col["id"]] != value:
                raise InvalidFields("상태와 태그가 같은 열이에요. 한 가지 값만 지정하세요")
            props[col["id"]] = value
        return props

    def milestone_task_filters(self, names=None):
        status = self.cfg.get("status_option") or None
        try:
            filters = self.create_filters(status, None, milestone=True)
        except InvalidFields as e:
            raise MilestoneUnsupported(str(e)) from e
        return self.create_filters(status, names, milestone=True) if names else filters

    def _remember(self, page_id, page):
        try:
            with self.con:
                notion_tickets.page_edited(self.con, "notion:" + page_id, page, self.source, self.schema)
        except sqlite3.Error as e:
            key = notion_tickets.lookup_ticket_key(self.con, "notion:" + page_id, fallback_page_id=page_id)
            raise notion.NotionError(f"{key}의 로컬 DB 저장에 실패했어요. Notion 페이지를 확인하세요") from e

    def apply_properties(self, page, props):
        page_id = page["id"]
        if props:
            try:
                page = self.client.write("PATCH", f"/pages/{page_id}", {"properties": props})
            except notion.UncertainWrite:
                self._remember(page_id, None)  # an older listing cannot safely dispatch this page
                raise
        self._remember(page_id, page)  # an idempotent retry can already see the requested value

    def update(self, page, args):
        props = self.fields(args.title, args.assignee, args.due)
        if not props and args.body is None:
            raise notion.NotionError("수정할 제목, 본문, 담당자 또는 마감일을 지정하세요")
        if props:
            self.apply_properties(page, props)
        if args.body is not None:
            try:
                self.client.write("PATCH", f"/pages/{page['id']}/markdown",
                                  {"type": "replace_content", "replace_content": {"new_str": args.body}})
            except notion.NotionError as e:
                if props:
                    raise notion.NotionError(f"속성은 저장했어요. 본문 변경을 확인하세요. {e}") from e
                raise

    @staticmethod
    def current(page, col):
        prop = page["properties"].get(col["name"])
        if not prop or prop["type"] != col["type"]:
            raise notion.NotionError(f"{col['name']} 열이 바뀌었어요. 다시 시도하세요")
        return prop[col["type"]]

    def _milestone_status(self, option_id):
        # Notion property and option IDs belong to one data source. Resolve the configured task
        # option to its name before looking up the corresponding option on the milestone page.
        task_schema = {c["id"]: c for c in self.client.properties(self.cfg["data_source_id"])}
        task_col = notion_tickets.column(task_schema, self.cfg, "status")
        option = next((o for o in task_col["options"] if o["id"] == option_id), None) if task_col else None
        if not option:
            raise notion.NotionError("작업 DB의 운영 배포 확인 상태를 다시 골라 주세요")
        columns = [c for c in self.schema.values() if c["type"] in notion_tickets.FILTER_TYPES["status"]]
        matches = [c for c in columns if c["name"] == task_col["name"]] or [c for c in columns if c["type"] == "status"]
        if len(matches) != 1:
            raise notion.NotionError(f"마일스톤 DB에 '{task_col['name']}' 열이나 하나의 상태 열이 필요해요")
        return matches[0], option["name"]

    def status_target(self, value, *, by_id=False):
        if self.source == self.cfg["data_source_id"]:
            col = self.column("status")
        else:
            col, value = self._milestone_status(value)
            by_id = False
        return col, _option(col, value, by_id=by_id)

    def status_change(self, page, value, *, by_id=False, milestone_kinds=(), milestone=False):
        col, choice = self.status_target(value, by_id=by_id)
        current = self.current(page, col)
        if current and current["id"] == choice["id"]:
            return {}
        notion_tickets.validate_stage_target(milestone_kinds, col["id"], choice["id"], milestone=milestone)
        return {col["id"]: {col["type"]: choice}}

    def tag_change(self, page, value, remove):
        col = self.column("tag")
        choice = _option(col, value, new_tag=True)
        current = self.current(page, col)
        multi = col["type"] == "multi_select"
        tags = current if multi else ([current] if current else [])
        field, wanted = next(iter(choice.items()))
        present = any(t[field] == wanted for t in tags)
        if remove:
            if not present:
                return {}
            updated = [{"id": t["id"]} for t in tags if t[field] != wanted] if multi else None
        else:
            if present:
                return {}
            updated = [{"id": t["id"]} for t in tags] + [choice] if multi else choice
        return {col["id"]: {col["type"]: updated}}

    def comment(self, page_id, text):
        result = self.client.write("POST", "/comments", {"parent": {"page_id": page_id}, "rich_text": _rich_text(text)}, "댓글 추가")
        if not result.get("id"):
            raise notion.NotionError("댓글 ID를 확인할 수 없어요. 다시 요청하기 전에 Notion 페이지에서 댓글을 확인하세요")


def list_milestones(con, cfg, query=None):
    source = cfg["milestone_data_source_id"]
    same_db = source == cfg["data_source_id"]
    pages = ProjectPages(con, cfg, source=source)
    filters = []
    if same_db:
        filters.append(_milestone_query_filter(pages.schema, cfg))
    if query:
        filters.append({"property": pages.column("title")["name"], "title": {"contains": query}})
    body = {"result_type": "page"}
    if filters:
        body["filter"] = filters[0] if len(filters) == 1 else {"and": filters}
    items = []
    for page in pages.client.items(f"/data_sources/{source}/query", body):
        if not notion.active_page(page):
            continue
        page_id = page["id"]
        title = notion.page_title(page) or "제목 없음"
        if query and query.casefold() not in title.casefold():
            continue
        url = page.get("url") or "https://www.notion.so/" + page_id.replace("-", "")
        items.append({"key": notion_tickets.lookup_ticket_key(con, "notion:" + page_id), "gid": "notion:" + page_id, "title": title, "url": url})
    return items


def run(args, *, milestone=None, milestone_parent=False, with_subtasks=False, allow_gardener=False):
    tag = os.environ.get("TP_AGENT", "")
    if tag.startswith("auto-") and not (allow_gardener and args.op == "create" and tag == "auto-gardener"):
        raise notion.NotionError("자동화 에이전트는 Notion 페이지를 수정할 수 없어요")
    con = storage_db.db()
    try:
        pid = args.project
        if args.op != "create":
            ticket = con.execute("""SELECT gid, key, project_gid, url FROM tickets WHERE gid LIKE 'notion:%'
                                    AND (lower(key)=lower(?) OR gid=?)""", (args.ticket, args.ticket)).fetchone()
            if not ticket:
                ticket = con.execute("""SELECT t.gid, t.key, t.project_gid, t.url
                                        FROM notion_ticket_keys k JOIN tickets t ON t.gid=k.gid
                                        WHERE t.gid LIKE 'notion:%' AND lower(k.key)=lower(?)""", (args.ticket,)).fetchone()
            if not ticket and (parsed_id := parse_page_id(args.ticket)):
                ticket = con.execute("SELECT gid, key, project_gid, url FROM tickets WHERE gid=?",
                                     (f"notion:{parsed_id}",)).fetchone()
            if not ticket:
                raise notion.NotionError(f"Notion 티켓을 찾을 수 없어요: {args.ticket}")
            # Shared databases can have several projects; dispatch ownership does not select the chat's account.
            if pid is None:
                pid = ticket["project_gid"].removeprefix("notion:")
        cfg = notion_tickets.project_config(con, pid)
        if not cfg:
            raise notion.NotionError(f"프로젝트 {pid}에 연결된 Notion 데이터베이스가 없어요")
        pages = ProjectPages(con, cfg)
        if milestone_parent:
            if with_subtasks:
                pages.milestone_task_filters()
            if cfg["milestone_data_source_id"] != pages.source:
                pages = ProjectPages(con, cfg, source=cfg["milestone_data_source_id"])
        if args.op == "create":
            page = pages.create(args, milestone=milestone, milestone_parent=milestone_parent)
            page_id = page.get("id")
            if not notion.valid_id(page_id):
                raise notion.NotionError("생성 응답의 페이지 ID를 확인할 수 없어요. 프로젝트 DB를 확인하세요")
            gid, key = "notion:" + page_id, notion_tickets.ticket_key(page_id)
            url = page.get("url") or "https://www.notion.so/" + page_id.replace("-", "")
            unique_id = notion_tickets.extract_unique_id(page)
        else:
            gid, key, url = ticket["gid"], ticket["key"], ticket["url"]
            unique_id = None
            page_id = gid.removeprefix("notion:")
            with page_lock(page_id):
                page = pages.client.page(page_id, pages.source)
                if args.op == "update":
                    pages.update(page, args)
                elif args.op == "tag":
                    pages.apply_properties(page, pages.tag_change(page, args.name, args.remove))
                elif args.op == "status":
                    if args.value is None:
                        return {"key": key, "options": pages.column("status")["options"]}
                    pages.apply_properties(page, pages.status_change(page, args.value))
                else:
                    pages.comment(page_id, args.text)
        fallback_result = {"key": key, "gid": gid, "url": url}
        actor = os.environ.get("TP_AGENT") or "cli"
        try:
            with con:
                if args.op == "create":
                    if not con.in_transaction:
                        con.execute("BEGIN IMMEDIATE")
                    key = notion_tickets.resolve_ticket_key(con, gid, pid, unique_id=unique_id)
                    if not milestone_parent:
                        # Return a usable key before sync, including when the page doesn't match the import filter.
                        ts = records.now()
                        inserted = con.execute("""INSERT INTO tickets(gid,key,name,url,project_gid,assigned,first_seen,last_seen)
                                                  VALUES(?,?,?,?,?,0,?,?) ON CONFLICT(gid) DO NOTHING""",
                                               (gid, key, args.title, url, "notion:" + pid, ts, ts))
                        if inserted.rowcount:
                            notion_tickets.page_edited(con, gid, page, pages.source, pages.schema)
                        else:
                            row = con.execute("SELECT key FROM tickets WHERE gid=?", (gid,)).fetchone()
                            if row and row["key"]:
                                key = str(row["key"])
                records.event(con, "notion_write", f"{actor} · {pid} · {key} · {args.op}", gid)
        except sqlite3.Error as e:
            message = f"Notion 요청은 처리됐어요 ({fallback_result['key']} {url}). 로컬 DB 기록을 저장할 수 없어요"
            if args.op == "create":
                raise CreateRecordError(message, fallback_result) from e
            raise notion.NotionError(message) from e
        return {"key": key, "gid": gid, "url": url}
    finally:
        if threading.current_thread() is not threading.main_thread():
            con.close()


def command(args):
    if args.op == "create" and os.environ.get("TP_AGENT"):
        raise SystemExit("에이전트는 `tp notion create`로 티켓을 만들 수 없어요. `tp ticket create` 또는 `tp milestone create`를 사용하세요.")
    try:
        result = run(args)
        result.pop("gid", None)  # keep the original tp notion output
        print(json.dumps(result, ensure_ascii=False))
    except notion.NotionError as e:
        raise SystemExit(str(e)) from None


def register(parsers):
    group = parsers.add_parser("notion", help="프로젝트에 연결된 Notion DB의 티켓 생성·편집")
    ops = group.add_subparsers(dest="op", required=True)
    for op, help_text in (("create", "페이지를 만들고 티켓 키와 링크 받기 (CLI 전용; 에이전트는 tp ticket create / tp milestone create 사용)"), ("update", "지정한 속성·본문 수정"),
                          ("status", "DB의 상태 선택지 조회 또는 변경"), ("tag", "태그 추가·제거"),
                          ("comment", "티켓 페이지에 댓글 추가")):
        p = ops.add_parser(op, help=help_text)
        p.set_defaults(fn=command)
        p.add_argument("--project", required=op == "create", help="프로젝트 설정의 ID")
        if op != "create":
            p.add_argument("ticket", help="Notion 티켓 키 (예: APP-1, NT-…)")
        if op in ("create", "update"):
            p.add_argument("--title", required=op == "create")
            p.add_argument("--body", help="페이지 본문 전체 (Markdown)")
            p.add_argument("--assignee", help="me, 사용자 ID·이름 또는 none")
            p.add_argument("--due", help="YYYY-MM-DD 또는 none")
        if op == "create":
            p.add_argument("--parent", help="같은 작업 DB에 있는 부모 티켓 키 (예: APP-1, NT-…) 또는 제목")
            p.add_argument("--depends-on", action="append", help="선행 작업 티켓 키 (예: APP-1, NT-…) 또는 제목 (반복 가능)")
            p.add_argument("--tag", action="append", help="태그 이름 (반복 가능)")
            p.add_argument("--status", help="상태 선택지 이름 또는 ID")
        elif op == "status":
            p.add_argument("value", nargs="?", help="선택지 이름 또는 ID (생략하면 목록)")
        elif op == "tag":
            p.add_argument("name")
            p.add_argument("--remove", action="store_true", help="이 태그만 제거")
        elif op == "comment":
            p.add_argument("text")
