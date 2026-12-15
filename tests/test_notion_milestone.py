"""Notion milestone settings, dispatch and verified completion against the local HTTP fixture."""
import contextlib
import io
import json
from unittest import mock
from urllib.parse import urlencode
from urllib.request import urlopen

from test_notion import DOCS_DB, HOME_DB, MEMBER, OWNER, TEAM_DB, NotionDashboard, uid
from test_ticket_write import command
from ticket_pilot import (
    cli,
    dispatch,
    deploy,
    doctor,
    milestone,
    milestone_state,
    notion,
    notion_stages,
    notion_tickets,
    pipeline,
    pr_tracking,
    release,
    review,
    server,
)
from ticket_pilot import config_runtime
from ticket_pilot import runtime
from ticket_pilot.storage import records


def relation(*ids):
    return {"type": "relation", "relation": [{"id": i} for i in ids]}


class NotionMilestones(NotionDashboard):
    def setUp(self):
        super().setUp()
        self.cfg = {"connection_id": self.seed_connection("team"), "data_source_id": TEAM_DB, "people_property": "people-id",
                    "tag_property": "tag-id", "status_property": "status-id", "status_option": "todo-id",
                    "milestone_data_source_id": DOCS_DB, "milestone_property": "ms-rel", "stage_statuses": {"done": "done-id"}}
        self.fixture.props["출시"] = {"id": "ms-rel", "type": "relation", "relation": {"data_source_id": DOCS_DB}}
        for row in self.fixture.pages[TEAM_DB]:
            row["properties"]["출시"] = relation()
        self.parent = self.fixture.pages[DOCS_DB][1]
        self.parent["properties"]["라벨"]["multi_select"] = []
        self.parent_gid = "notion:" + self.parent["id"]
        self.child, self.other = self.fixture.pages[TEAM_DB][0], self.fixture.pages[TEAM_DB][3]
        self.child["properties"]["출시"] = relation(self.parent["id"])
        self.gid = "notion:" + self.child["id"]
        self.post("/api/config", {"updates": [
            {"scope": "global", "value": {"asana_enabled": False}},
            {"scope": "repo.app", "value": {
                "path": str(self.root), "github": "example/app", "deploy": {
                    "modes": ["staging", "direct", "promote"], "staging": {"branch": "staging"},
                    "prod": {"branch": "main"}}}},
            {"scope": "project.example", "value": {
                "name": "example", "source": "notion", "notion": self.cfg,
                "repos": [{"repo": "app", "role": "app"}]}}]})

    def add_repo(self, name, **deploy):
        self.post("/api/config", {"scope": f"repo.{name}", "value": {
            "path": str(self.root), "github": f"example/{name}", "deploy": {
                "modes": ["staging", "direct", "promote"], "staging": {"branch": "staging"},
                "prod": {"branch": "main"}, **deploy}}})

    def ticket(self, gid):
        return self.con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()

    def save_project(self, pid="example", cfg=None):
        self.post("/api/config", {"scope": "project." + pid, "value": {"source": "notion", "name": pid,
                  "notion": self.cfg if cfg is None else cfg, "repos": [{"repo": "app", "role": "app"}]}})

    def use_task_db(self, kind="select"):
        task = {"id": "task-id", "name": "작업"}
        marker = {"id": "milestone-id", "name": "마일스톤"}
        self.fixture.props["유형"] = {"id": "kind-id", "type": kind, kind: {"options": [task, marker]}}
        self.fixture.props["출시"]["relation"]["data_source_id"] = TEAM_DB
        self.parent = self.other  # also matches the assignee, work tag and status filters
        self.parent_gid = "notion:" + self.parent["id"]
        for row in self.fixture.pages[TEAM_DB]:
            row["properties"]["유형"] = {"type": kind, kind: [] if kind == "multi_select" else None}
        self.parent["properties"]["유형"][kind] = [task, marker] if kind == "multi_select" else marker
        self.child["properties"]["출시"] = relation(self.parent["id"])
        self.cfg.update(milestone_data_source_id=TEAM_DB, milestone_kind_property="kind-id",
                        milestone_kind_option="milestone-id")
        self.save_project()

    def test_milestone_is_excluded_from_every_project_sharing_the_task_db(self):
        self.use_task_db()
        peer = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        self.save_project("peer", peer)
        cli.main(["sync"])
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertEqual(self.stages(), {"계정 연결": "queued"})
        self.assertEqual(self.ticket(self.gid)["parent_gid"], self.parent_gid)
        self.assertEqual([(t["gid"], t["stage"]) for t in self.preview(peer, pid="peer")],
                         [(self.gid, "other_project")])
        starts = [s for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(len(starts), 1)
        self.assertIn(f"--base milestone/{self.parent['id']}", starts[0])

    def test_project_commands_create_related_pages_then_sync(self):
        self.cfg["parent_property"] = "parent-rel"
        self.cfg["tag_option"] = "docs-id"
        self.fixture.props["부모"] = {"id": "parent-rel", "type": "relation", "relation": {"data_source_id": TEAM_DB}}
        self.save_project()
        task = command("ticket", "create", "--project", "example", "--title", "Task", "--body", "Notes",
                       "--assignee", "me", "--tag", "tp")
        self.assertEqual((task["source"], task["gid"], task["ok"]), ("notion", "notion:" + uid(1001), True))
        sub = command("ticket", "create", "--project", "example", "--title", "Child", "--parent", task["gid"])
        self.assertEqual(self.fixture.pages[TEAM_DB][-1]["properties"]["부모"], relation(uid(1001)))
        self.assertEqual(sub["key"], notion_tickets.ticket_key(uid(1002)))
        self.assertEqual(command("ticket", "create", "--project", "example", "--title", "Wrong DB",
                                 "--milestone", task["key"], status=4)["code"], "parent_not_found")

        result = command("milestone", "create", "--project", "example", "--title", "Release", "--body", "Ship it",
                         "--assignee", "me", "--subtask", "a", "--subtask", "b")
        parent = self.fixture.pages[DOCS_DB][-1]
        self.assertEqual(result["gid"], "notion:" + parent["id"])
        self.assertEqual((parent["properties"]["개발 담당"]["people"], self.fixture.markdown[parent["id"]][1]["markdown"]),
                         ([{"id": OWNER}], "Ship it"))
        self.assertIsNone(self.ticket(result["gid"]))
        pipeline.sync()
        for i, sub in enumerate(result["subtasks"]):
            row = pipeline.find_ticket(self.con, sub["key"])
            self.assertEqual((row["name"], row["stage"], row["parent_gid"], row["in_milestone"]),
                             ("ab"[i], "queued", result["gid"], 1))
            self.assertEqual(milestone.base_for(row, "app"), "milestone/" + parent["id"])
        another = command("ticket", "create", "--project", "example", "--title", "c", "--milestone", result["gid"], "--tag", "버그")
        pipeline.sync()
        row = pipeline.find_ticket(self.con, another["key"])
        self.assertEqual((row["stage"], row["in_milestone"], set(json.loads(row["tags"]))), ("queued", 1, {"tp", "문서", "버그"}))

    def test_create_subtask_without_a_people_column(self):
        del self.cfg["people_property"]
        self.cfg["assignee"] = "all"
        del self.fixture.props["개발 담당"]
        self.save_project()
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a")
        self.assertEqual(len(result["subtasks"]), 1)
        self.assertEqual(self.fixture.pages[TEAM_DB][-1]["properties"]["출시"], relation(result["gid"].removeprefix("notion:")))

    def test_creating_subtasks_requires_a_configured_work_tag_column(self):
        del self.cfg["tag_property"]
        self.save_project()
        with mock.patch.object(notion, "Client") as client:
            for kind, opts in (("milestone", ("--subtask", "a")), ("ticket", ("--milestone", self.parent_gid))):
                with self.subTest(kind=kind):
                    result = command(kind, "create", "--project", "example", "--title", "Release", *opts, status=4)
                    self.assertEqual(result["code"], "milestone_unsupported")
                    self.assertIn("태그 열", result["message"])
            client.assert_not_called()
        self.assertEqual(self.fixture.writes, [])

        result = command("milestone", "create", "--project", "example", "--title", "Release")
        self.assertEqual(result["subtasks"], [])
        self.assertEqual(result["gid"], "notion:" + self.fixture.pages[DOCS_DB][-1]["id"])

    def test_single_select_import_tag_must_also_be_the_work_tag(self):
        prop = self.fixture.props["라벨"]
        prop["type"], prop["select"] = "select", prop.pop("multi_select")
        for row in self.fixture.pages[TEAM_DB]:
            labels = row["properties"]["라벨"]["multi_select"]
            row["properties"]["라벨"] = {"type": "select", "select": next(iter(labels), None)}
        self.cfg["tag_option"] = "docs-id"
        self.save_project()
        with mock.patch.object(self.fixture, "respond", wraps=self.fixture.respond) as respond:
            for kind, opts in (("milestone", ("--subtask", "a")), ("ticket", ("--milestone", self.parent_gid))):
                with self.subTest(kind=kind):
                    result = command(kind, "create", "--project", "example", "--title", "Release", *opts, status=4)
                    self.assertEqual(result["code"], "milestone_unsupported")
                    self.assertIn("다중 선택", result["message"])
        self.assertEqual([c.args[:2] for c in respond.call_args_list], [("GET", "/data_sources/" + TEAM_DB)] * 2)
        self.assertEqual(self.fixture.writes, [])

        with mock.patch.object(self.fixture, "respond", wraps=self.fixture.respond) as respond:
            result = command("milestone", "create", "--project", "example", "--title", "Release without subtasks")
        parent = self.fixture.pages[DOCS_DB][-1]
        self.assertEqual(result, {"ok": True, "source": "notion", "key": notion_tickets.ticket_key(parent["id"]),
                                  "gid": "notion:" + parent["id"], "url": parent["url"], "subtasks": []})
        self.assertEqual([c.args[:2] for c in respond.call_args_list], [("GET", "/data_sources/" + DOCS_DB), ("POST", "/pages")])

        self.cfg["tag_option"] = "tp-id"
        next(o for o in prop["select"]["options"] if o["id"] == "tp-id")["name"] = "TP"
        self.save_project()
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a")
        pipeline.sync()
        child = pipeline.find_ticket(self.con, result["subtasks"][0]["key"])
        self.assertEqual((child["stage"], child["parent_gid"]), ("queued", result["gid"]))

    def test_import_tag_cannot_mark_the_subtask_as_a_milestone(self):
        self.use_task_db("multi_select")
        self.cfg.update(tag_property="kind-id", tag_option="milestone-id")
        self.save_project()
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a", status=4)
        self.assertEqual(result["code"], "milestone_unsupported")
        self.assertIn("판별 태그", result["message"])
        self.assertEqual(self.fixture.writes, [])

    def test_created_milestone_is_reported_when_event_write_fails(self):
        with self.con:
            self.con.execute("""CREATE TRIGGER reject_event BEFORE INSERT ON events
                                WHEN NEW.kind='notion_write' BEGIN SELECT RAISE(FAIL,'fixture'); END""")
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a", status=5)
        parent = self.fixture.pages[DOCS_DB][-1]
        self.assertEqual(result["code"], "upstream_error")
        self.assertEqual(result["created"], {"key": notion_tickets.ticket_key(parent["id"]), "gid": "notion:" + parent["id"],
                                              "url": parent["url"]})
        self.assertEqual(len(self.fixture.writes), 1)

    def test_created_subtask_is_reported_when_ticket_insert_fails(self):
        with self.con:
            self.con.execute("""CREATE TRIGGER reject_ticket BEFORE INSERT ON tickets
                                WHEN NEW.name='created' BEGIN SELECT RAISE(FAIL,'fixture'); END""")
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "created",
                         "--subtask", "saved", "--subtask", "", status=5)
        child, saved = self.fixture.pages[TEAM_DB][-2:]
        identity = {"key": notion_tickets.ticket_key(child["id"]), "gid": "notion:" + child["id"], "url": child["url"]}
        self.assertEqual(result["code"], "upstream_error")
        self.assertEqual([(e["title"], e["created"]) for e in result["warnings"]], [("created", identity)])
        self.assertEqual([(e["title"], e["code"]) for e in result["failed"]], [("", "invalid_argument")])
        self.assertEqual(result["subtasks"], [{"key": identity["key"], "url": child["url"]},
                                              {"key": notion_tickets.ticket_key(saved["id"]), "url": saved["url"]}])
        self.assertIsNone(self.ticket(identity["gid"]))
        self.assertEqual(len(self.fixture.writes), 3)

    def test_create_same_db_milestone_sets_its_discriminator(self):
        self.use_task_db("multi_select")
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a")
        self.assertEqual(self.fixture.pages[TEAM_DB][-2]["properties"]["유형"]["multi_select"][0]["id"], "milestone-id")
        pipeline.sync()
        self.assertIsNone(self.ticket(result["gid"]))
        sub = pipeline.find_ticket(self.con, result["subtasks"][0]["key"])
        self.assertEqual((sub["in_milestone"], sub["parent_gid"]), (1, result["gid"]))
        self.assertEqual(command("ticket", "create", "--project", "example", "--title", "b", "--milestone",
                                 sub["key"], status=4)["code"], "parent_not_found")

    def test_shared_stage_mapping_is_validated_in_both_save_orders(self):
        self.use_task_db()
        plain = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        unsafe = {**plain, "status_property": "kind-id", "status_option": "", "stage_statuses": {"in_progress": "milestone-id"}}
        safe = {**unsafe, "stage_statuses": {"in_progress": "task-id", "done": "task-id"}}
        self.save_project("example", unsafe)  # no milestone rule remains on this DB
        peer = {"scope": "project.peer", "value": {"source": "notion", "name": "peer", "notion": self.cfg}}
        status, result, _ = self.call("/api/config", peer)
        self.assertEqual(status, 400)
        self.assertIn("project.example", result["error"])
        self.assertIn("마일스톤 태그", result["error"])
        self.assertIsNone(notion_tickets.project_config(self.con, "peer"))

        writer = {"source": "notion", "name": "example", "notion": safe}
        self.post("/api/config", {"updates": [peer, {"scope": "project.example", "value": writer}]})
        for dry_run in (True, False):
            status, result, _ = self.call("/api/config", {"scope": "project.example", "value": {**writer, "notion": unsafe},
                                                         "dry_run": dry_run})
            self.assertEqual(status, 400)
            self.assertIn("마일스톤 태그", result["error"])
        self.assertEqual(notion_tickets.project_config(self.con, "example"), safe)
        # With a same-DB milestone relation, "done" would also overwrite this column on parent rows.
        parent_writer = {**self.cfg, **safe, "milestone_kind_property": "tag-id", "milestone_kind_option": "docs-id"}
        status, result, _ = self.call("/api/config", {"scope": "project.example", "value": {**writer, "notion": parent_writer}})
        self.assertEqual(status, 400)
        self.assertIn("마일스톤 태그", result["error"])
        self.save_project("docs", {**unsafe, "data_source_id": DOCS_DB})  # IDs belong to the target DB

    def test_pending_stage_cannot_apply_a_peers_tag_and_retries_the_corrected_mapping(self):
        self.use_task_db()
        cfg = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        cfg.update(status_property="kind-id", status_option="", stage_statuses={"in_progress": "task-id"})
        self.save_project("example", cfg)
        self.save_project("peer")
        pipeline.sync()
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.gid,))
        pipeline.restage(self.con)
        self.con.commit()
        # A queue and configuration from an earlier installation bypass today's save validation.
        legacy = {**cfg, "stage_statuses": {"in_progress": "milestone-id"}}
        self.con.execute("UPDATE config_projects SET extra=? WHERE id='example'", (json.dumps({"notion": legacy}),))
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.fixture.writes, [])
        retry = self.con.execute("SELECT last_error, next_attempt_at FROM notion_status_queue WHERE ticket_gid=?", (self.gid,)).fetchone()
        self.assertIn("마일스톤 태그", retry["last_error"])
        pipeline.sync()
        self.assertEqual(self.stages(), {"계정 연결": "in_progress"})
        self.assertIsNone(self.ticket(self.parent_gid))

        self.save_project("example", cfg)
        with mock.patch.object(notion_stages, "time", return_value=retry["next_attempt_at"]):
            notion_stages.flush(self.con)
        self.assertEqual(self.fixture.writes, [("PATCH", "/pages/" + self.child["id"],
                                               {"properties": {"kind-id": {"select": {"id": "task-id"}}}})])
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue").fetchone())

    def test_separate_milestone_write_protects_markers_on_its_resolved_destination(self):
        # The separate milestone DB is also a peer's task DB. Its same-named status column uses different IDs.
        marker = {"id": "peer-marker", "name": "마일스톤"}
        done = {"id": "peer-done", "name": "완료"}
        self.fixture.props_by_source[DOCS_DB] = {
            "상태": {"type": "select", "id": "peer-select", "select": {"options": [marker, done]}},
            "출시": {"type": "relation", "id": "peer-rel", "relation": {"data_source_id": DOCS_DB}}}
        self.parent["properties"]["상태"] = {"type": "select", "select": marker}
        peer = {"connection_id": self.cfg["connection_id"], "assignee": "all", "data_source_id": DOCS_DB,
                "milestone_data_source_id": DOCS_DB, "milestone_property": "peer-rel",
                "milestone_kind_property": "peer-select", "milestone_kind_option": "peer-marker"}
        status, result, _ = self.call("/api/config", {"scope": "project.peer", "value": {
            "source": "notion", "name": "peer", "notion": peer}})
        self.assertEqual(status, 400)
        self.assertIn("마일스톤 태그", result["error"])

        self.save_project("peer", {k: v for k, v in peer.items() if not k.startswith("milestone_")})
        self.child["properties"]["상태"]["status"] = {"id": "done-id", "name": "완료"}
        ticket = {"gid": milestone.ms_gid(self.parent_gid, "app"), "parent_gid": self.parent_gid, "project_gid": "notion:example"}
        notion_stages.enqueue(self.con, ticket, notion_stages.MILESTONE_DONE)
        self.con.commit()
        read = notion.Client.page

        def restore_legacy_peer(client, page_id, source):
            page = read(client, page_id, source)
            with self.con:
                self.con.execute("UPDATE config_projects SET extra=? WHERE id='peer'", (json.dumps({"notion": peer}),))
            return page

        with mock.patch.object(milestone_state, "all_repos_live", return_value=True):
            with mock.patch.object(notion.Client, "page", restore_legacy_peer):
                notion_stages.flush(self.con)
            self.assertEqual(self.fixture.writes, [])
            notion_stages.flush(self.con)
        self.assertEqual(self.fixture.writes, [])
        self.assertEqual(self.parent["properties"]["상태"]["select"], marker)
        retry = self.con.execute("SELECT last_error, next_attempt_at FROM notion_status_queue").fetchone()
        self.assertIn("마일스톤 태그", retry["last_error"])

        schema = self.fixture.props_by_source[DOCS_DB]
        schema["유형"] = schema.pop("상태")
        schema["상태"] = {"type": "status", "id": "progress", "status": {"options": [done]}}
        props = self.parent["properties"]
        props["유형"] = props.pop("상태")
        props["상태"] = {"type": "status", "status": None}
        with mock.patch.object(notion_stages, "time", return_value=retry["next_attempt_at"]), \
                mock.patch.object(milestone_state, "all_repos_live", return_value=True):
            notion_stages.flush(self.con)
        self.assertEqual(props["상태"]["status"], done)
        self.assertEqual(props["유형"]["select"], marker)
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue").fetchone())

    def test_later_projects_marker_applies_outside_its_import_filters(self):
        self.use_task_db()
        plain = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        self.save_project("example", plain)
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.parent_gid)["stage"], "queued")

        # Only the first project imports this assignee. Its existing queue must pick up the new rule.
        self.save_project("peer", {**self.cfg, "assignee": MEMBER})
        self.assertEqual([t["gid"] for t in self.preview(plain)], [self.gid])
        self.assertFalse(any("would create" in s for s in self.dispatch_log()))
        cli.main(["sync"])
        self.assertFalse(self.ticket(self.parent_gid)["assigned"])
        starts = [s.splitlines()[0] for s in self.dispatch_log() if "would create" in s]
        self.assertNotIn("--- would create app/" + self.ticket(self.parent_gid)["key"].lower(), starts)
        self.assertIn("--- would create app/" + self.ticket(self.gid)["key"].lower(), starts)

    def test_marker_read_by_a_later_project_overrides_an_earlier_candidate(self):
        self.use_task_db()
        plain = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        self.save_project("example", plain)
        self.save_project("peer", self.cfg)
        kind = self.parent["properties"]["유형"]
        marker, kind["select"] = kind["select"], None
        # Return the parent on the first query page, then tag it before the peer's listing.
        self.fixture.pages[TEAM_DB].reverse()
        self.fixture.after_listing = lambda: kind.update(select=marker)
        cli.main(["sync"])
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertEqual(self.stages(), {"계정 연결": "queued"})

    def test_peer_run_blocks_when_only_the_linked_parent_confirms_its_tag(self):
        self.use_task_db()
        kind = self.parent["properties"]["유형"]
        marker, kind["select"] = kind["select"], None
        peer = {k: v for k, v in self.cfg.items() if not k.startswith("milestone_")}
        peer["stage_statuses"] = {"in_progress": "doing-id", "blocked": "doing-id"}
        self.save_project("peer", peer)
        self.cfg["tag_option"] = "docs-id"
        self.child["properties"]["라벨"]["multi_select"].append({"id": "docs-id", "name": "문서"})
        self.save_project()
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.parent_gid)["project_gid"], "notion:peer")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')",
                         (self.parent_gid,))
        pipeline.restage(self.con)
        self.con.commit()

        kind["select"] = marker
        # The owner's two-page query fails. The other project reads just its child and the linked parent.
        self.fixture.fail_cursor = TEAM_DB
        self.assertEqual(set(pipeline.sync()["notion_errors"]), {"peer"})
        card = next(t for t in server._state(self.con)["tickets"] if t["gid"] == self.parent_gid)
        self.assertEqual((card["assigned"], card["stage"], card["milestone_kind_blocked"]), (0, "blocked", True))
        self.assertIn("마일스톤 태그", card["milestone_error"])
        self.assertIsNotNone(self.con.execute("SELECT 1 FROM notion_status_queue WHERE ticket_gid=?", (self.parent_gid,)).fetchone())
        notion_stages.flush(self.con)
        self.assertEqual(self.fixture.writes, [])
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue").fetchone())

        self.fixture.fail_cursor = False
        self.child["properties"]["출시"] = relation()
        self.parent["properties"]["개발 담당"]["people"] = []
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.parent_gid)["stage"], "blocked")
        kind["select"] = None
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.parent_gid)["stage"], "in_progress")

    def test_each_relation_requires_its_own_tag_and_stale_tags_hold_only_the_shared_db(self):
        self.use_task_db("multi_select")
        self.save_project("peer", {**self.cfg, "milestone_kind_option": "task-id"})
        self.save_project("home", {"connection_id": self.connect("home"), "data_source_id": HOME_DB,
                                   "people_property": "people-id", "tag_property": "tag-id"})
        self.parent["properties"]["유형"]["multi_select"].pop()  # only the peer's tag remains
        cli.main(["sync"])
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertIn("마일스톤 태그가 없어요", self.ticket(self.gid)["milestone_error"])
        options = self.fixture.props["유형"]["multi_select"]["options"]
        options.pop(0)  # the peer's saved option no longer exists
        errors = pipeline.sync()["notion_errors"]
        self.assertEqual(set(errors), {"example", "peer"})
        self.assertTrue(all("다시 골라 주세요" in error for error in errors.values()))
        starts = [s.splitlines()[0] for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(starts, ["--- would create app/" + notion_tickets.ticket_key(uid(201)).lower()])

    def test_task_db_select_uses_ids_for_listing_dispatch_and_verified_status(self):
        self.use_task_db()
        self.assertEqual(notion_tickets.project_config(self.con, "example"), self.cfg)
        self.fixture.props["작업 유형"] = self.fixture.props.pop("유형")
        self.fixture.props["작업 유형"]["select"]["options"][1]["name"] = "출시 단위"
        for row in self.fixture.pages[TEAM_DB]:
            row["properties"]["작업 유형"] = row["properties"].pop("유형")
        self.assertEqual([t["gid"] for t in self.preview(self.cfg)], [self.gid])
        cli.main(["sync"])
        self.assertEqual(self.stages(), {"계정 연결": "queued"})
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertEqual(self.ticket(self.gid)["parent_gid"], self.parent_gid)
        starts = [s for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(len(starts), 1)
        self.assertIn(f"--base milestone/{self.parent['id']}", starts[0])

        self.parent["properties"]["개발 담당"]["people"] = []  # the relation target can be outside the query
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            base = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", base)
        gid = milestone.ms_gid(self.parent_gid, "app")
        self.ship(gid, "app", self.merged_pr(gid, "app", "staging"))
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "done-id")
        self.assertIsNone(self.ticket(self.parent_gid))

    def test_task_db_multi_select_holds_only_the_wrong_link_until_tagged(self):
        self.use_task_db("multi_select")
        values = self.parent["properties"]["유형"]["multi_select"]
        marker = values.pop()
        preview = {t["gid"]: t["stage"] for t in self.preview(self.cfg)}
        self.assertEqual(preview, {self.gid: "milestone_error", self.parent_gid: "queued"})
        cli.main(["sync"])
        self.assertIn("마일스톤 태그", self.ticket(self.gid)["milestone_error"])
        starts = [s.splitlines()[0] for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(starts, ["--- would create app/" + self.ticket(self.parent_gid)["key"].lower()])
        values.append(marker)
        cli.main(["sync"])
        self.assertEqual(self.stages(), {"계정 연결": "queued"})
        self.assertEqual(self.ticket(self.gid)["parent_gid"], self.parent_gid)
        self.assertNotIn(self.parent_gid, {t["gid"] for t in server._state(self.con)["tickets"]})

    def test_task_db_requires_valid_kind_binding_at_save_and_after_schema_changes(self):
        self.use_task_db()
        for change in ({"milestone_kind_property": ""}, {"milestone_kind_option": ""}, {"milestone_kind_property": "status-id"},
                       {"milestone_kind_option": "마일스톤"}, {"milestone_data_source_id": DOCS_DB},
                       {"status_property": "kind-id", "status_option": "", "stage_statuses": {"done": "task-id"}},
                       {"status_property": "kind-id", "status_option": "", "stage_statuses": {"in_progress": "milestone-id"}}):
            with self.subTest(change=change):
                value = {"source": "notion", "name": "example", "notion": {**self.cfg, **change}}
                status, result, _ = self.call("/api/config", {"scope": "project.example", "value": value})
                self.assertEqual(status, 400)
                self.assertIn("마일스톤", result["error"])
        cli.main(["sync"])
        col = self.fixture.props.pop("유형")
        for replacement in (None, {**col, "id": "new-column"}, {**col, "select": {"options": [{"id": "new-id", "name": "마일스톤"}]}}):
            with self.subTest(replacement=replacement):
                if replacement:
                    self.fixture.props["유형"] = replacement
                self.assertIn("다시 골라 주세요", pipeline.sync()["notion_errors"]["example"])
                status, result, _ = self.call("preview", {"project_id": "example", "repos": ["app"], "notion": self.cfg})
                self.assertEqual(status, 400)
                self.assertIn("다시 골라 주세요", result["error"])
                self.assertFalse(any("would create" in s for s in self.dispatch_log()))
                self.assertIsNone(self.ticket(self.parent_gid))
        self.fixture.props["유형"] = col
        cli.main(["sync"])
        self.assertTrue(any("would create" in s for s in self.dispatch_log()))

    def test_task_retagged_during_a_run_leaves_the_list_and_blocks_on_the_board(self):
        self.use_task_db()
        self.cfg["stage_statuses"]["blocked"] = "doing-id"
        self.save_project()
        cli.main(["sync"])
        fetch = notion_tickets.fetch
        def start_during_sync(*args):
            listings = fetch(*args)
            self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.gid,))
            self.con.commit()
            return listings
        self.child["properties"]["유형"]["select"] = self.parent["properties"]["유형"]["select"]
        with mock.patch.object(notion_tickets, "fetch", start_during_sync):
            cli.main(["sync"])
        self.assertEqual(self.preview(self.cfg), [])
        card = next(t for t in server._state(self.con)["tickets"] if t["gid"] == self.gid)
        self.assertEqual((card["assigned"], card["stage"], card["parent_gid"]), (0, "blocked", self.parent_gid))
        self.assertTrue(card["milestone_kind_blocked"])
        self.assertFalse(any("would create" in s for s in self.dispatch_log()))
        notion_stages.flush(self.con)
        self.assertEqual(self.fixture.writes, [])

        self.child["properties"]["유형"]["select"] = None
        cli.main(["sync"])
        t = self.ticket(self.gid)
        self.assertEqual((t["assigned"], t["stage"], t["milestone_error"]), (1, "in_progress", None))

    def test_changing_parent_tag_while_reading_brief_holds_child(self):
        self.use_task_db()
        self.cfg.update(milestone_kind_property="tag-id", milestone_kind_option="docs-id")
        self.save_project()
        cli.main(["sync"])
        key = self.ticket(self.parent_gid)["key"]
        cli.main(["notion", "tag", key, "문서"])
        cli.main(["sync"])
        self.assertEqual(self.stages(), {"계정 연결": "queued"})
        self.fixture.on_markdown = lambda: cli.main(["notion", "tag", key, "문서", "--remove"])
        self.assertFalse(any("would create" in s for s in self.dispatch_log()))
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "milestone_error")

    def test_filtered_run_retries_wait_for_parent_edits_and_a_valid_schema(self):
        self.use_task_db()
        self.cfg.update(milestone_kind_property="tag-id", milestone_kind_option="docs-id")
        self.save_project()
        cli.main(["sync"])
        parent = self.ticket(self.parent_gid)["key"]
        cli.main(["notion", "tag", parent, "문서"])
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,state,worktree_path,ws_comment)
                            VALUES (?,'app','active',?,'BLOCKED: 확인')""", (self.gid, str(self.root)))
        self.con.commit()
        self.child["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}
        cli.main(["sync"])
        pipeline.request_reply(self.gid, "계속")
        self.assertFalse(self.ticket(self.gid)["assigned"])
        def would_resume():
            return any("would relaunch" in s for s in self.dispatch_log())
        self.assertTrue(would_resume())
        cli.main(["notion", "tag", parent, "문서", "--remove"])
        self.assertFalse(would_resume())
        cli.main(["notion", "tag", parent, "문서"])
        options = self.fixture.props["라벨"]["multi_select"]["options"]
        marker = next(o for o in options if o["id"] == "docs-id")
        options.remove(marker)
        self.assertIn("다시 골라 주세요", pipeline.sync()["notion_errors"]["example"])
        self.assertFalse(would_resume())
        options.append(marker)
        cli.main(["sync"])
        self.assertTrue(would_resume())

    def test_retag_during_worktree_fetch_does_not_create_a_worktree_or_run(self):
        self.use_task_db()
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        def git(path, *args, **kwargs):
            if "fetch" in args:
                self.child["properties"]["유형"]["select"] = self.parent["properties"]["유형"]["select"]
                pipeline.sync()
            self.assertNotIn("add", args)
            return mock.Mock(returncode=0, stdout="")
        (self.root / "prompts").symlink_to(runtime.ROOT / "prompts", target_is_directory=True)
        with mock.patch.object(dispatch, "ROOT", self.root), mock.patch.object(dispatch, "github_token", return_value="fixture"), \
                mock.patch.object(pipeline.R, "worktrees", return_value=[]), \
                mock.patch.object(pipeline.R, "root", return_value=self.root), \
                mock.patch.object(pipeline.R, "_git", side_effect=git), mock.patch.object(pipeline.R, "launch") as launch:
            self.assertEqual(pipeline.dispatch(only=self.gid), [])
        launch.assert_not_called()
        self.assertIsNone(pipeline.latest_run(self.con, self.gid))
        self.assertFalse(self.ticket(self.gid)["assigned"])

    def test_switch_to_task_db_during_worktree_discovery_prevents_adoption(self):
        cli.main(["sync"])
        gid = "notion:" + self.other["id"]
        path = self.root / pipeline.slug(self.ticket(gid)["key"])
        def discover(_repos):
            self.use_task_db()
            cli.main(["sync"])
            return [{"repo": "app", "path": str(path)}]
        with mock.patch.object(dispatch, "github_token", return_value="fixture"), \
                mock.patch.object(pipeline.R, "worktrees", side_effect=discover), mock.patch.object(pipeline.R, "launch") as launch:
            self.assertEqual(pipeline.dispatch(only=gid), [])
        launch.assert_not_called()
        self.assertIsNone(pipeline.latest_run(self.con, gid))
        self.assertFalse(self.ticket(gid)["assigned"])

    def test_milestone_status_retry_preserves_resumed_tasks_status(self):
        self.use_task_db()
        self.cfg["stage_statuses"]["in_progress"] = "doing-id"
        self.save_project()
        prop = self.parent["properties"]["유형"]
        marker, prop["select"] = prop["select"], None
        cli.main(["sync"])
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.parent_gid,))
        self.con.commit()
        prop["select"] = marker
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", branch)
        gid = milestone.ms_gid(self.parent_gid, "app")
        self.fixture.deny_writes.add(("PATCH", "/pages/" + self.parent["id"]))
        self.ship(gid, "app", self.merged_pr(gid, "app", "staging"))
        retry = self.con.execute("SELECT next_attempt_at FROM notion_status_queue WHERE stage='milestone_done'").fetchone()
        self.assertIsNotNone(retry)
        prop["select"] = None
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.parent_gid)["stage"], "in_progress")
        self.fixture.deny_writes.clear()
        with mock.patch.object(notion_stages, "time", return_value=retry[0]):
            notion_stages.flush(self.con)
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "doing-id")
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue").fetchone())

    def test_save_checks_both_fields_and_the_target_then_sync_rechecks(self):
        for change in ({"milestone_property": ""}, {"milestone_data_source_id": ""}, {"milestone_property": "title"},
                       {"milestone_data_source_id": HOME_DB}, {"milestone_data_source_id": TEAM_DB}):
            with self.subTest(change=change):
                value = {"source": "notion", "name": "example", "notion": {**self.cfg, **change}}
                status, result, _ = self.call("/api/config", {"scope": "project.example", "value": value})
                self.assertEqual(status, 400)
                self.assertIn("마일스톤", result["error"])
        cli.main(["sync"])
        self.fixture.props["출시"]["relation"]["data_source_id"] = HOME_DB
        self.assertIn("마일스톤 관계 열", pipeline.sync()["notion_errors"]["example"])
        self.assertFalse(any("would create" in s for s in self.dispatch_log()))

    def test_sync_replaces_and_clears_parent_and_targets_its_branch(self):
        cli.main(["sync"])
        def projection():
            t = self.ticket(self.gid)
            return (t["parent_gid"], t["parent_name"], t["parent_url"], t["in_milestone"])
        self.assertEqual(projection(), (self.parent_gid, "가이드 초안", self.parent["url"], 1))
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertIn(f"--base milestone/{self.parent['id']}", "\n".join(self.dispatch_log()))
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.con.commit()
        self.parent["properties"]["제목"]["title"] = [{"plain_text": "가이드 최종본"}]
        cli.main(["sync"])
        self.assertEqual(projection()[1], "가이드 최종본")
        self.assertEqual(self.ticket(milestone.ms_gid(self.parent_gid, "app"))["name"], "가이드 최종본 · app 마일스톤")
        other = self.fixture.pages[DOCS_DB][0]
        self.child["properties"]["출시"] = relation(other["id"])
        cli.main(["sync"])
        self.assertEqual(projection(), ("notion:" + other["id"], "가이드 발행", other["url"], 1))
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        self.assertEqual(projection(), (None, None, None, 0))
        self.assertEqual(self.ticket(self.gid)["stage"], "queued")

    def test_schema_validation_preserves_concurrent_settings_save(self):
        read = notion.Client.properties

        def save_during_read(client, source):
            self.post("/api/config", {"scope": "global", "value": {"max_active_runs": 1}})
            return read(client, source)

        with mock.patch.object(notion.Client, "properties", save_during_read):
            status, result, _ = self.call("/api/config", {"scope": "project.second", "value": {
                "source": "notion", "name": "second", "notion": self.cfg}})
        self.assertEqual(status, 400)
        self.assertIn("다시 저장", result["error"])
        self.assertEqual(config_runtime.settings()["max_active_runs"], 1)
        self.assertIsNone(notion_tickets.project_config(self.con, "second"))

    def test_multiple_links_hold_only_that_ticket_and_recover(self):
        cli.main(["sync"])
        self.child["properties"]["출시"]["has_more"] = True
        self.fixture.relation_items[f"/pages/{self.child['id']}/properties/ms-rel"] = [self.parent["id"], uid(301)]
        tickets = self.preview(self.cfg)
        self.assertEqual({t["title"]: t["auto_start"] for t in tickets}, {"계정 연결": False, "팀 보드": True})
        for _ in range(2):
            cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "milestone_error")
        errors = self.con.execute("SELECT message FROM events WHERE kind='error' AND ticket_gid=?", (self.gid,)).fetchall()
        self.assertEqual(len(errors), 1)
        self.assertIn("마일스톤이 2개", errors[0][0])
        starts = [s for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(len(starts), 1)
        self.assertIn("팀 보드", starts[0])
        self.child["properties"]["출시"] = relation(self.parent["id"])
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "queued")
        self.assertIsNone(self.ticket(self.gid)["milestone_error"])

    def test_ticket_history_keeps_changed_milestone_errors_after_sync_resolves_them(self):
        stamp = "2026-11-29T12:00:00+00:00"
        later = "2026-11-29T12:10:00+00:00"
        path = "/api/tickets/history?" + urlencode({"project": "example", "ticket": self.gid})

        def history():
            with urlopen(self.origin + path, timeout=5) as response:
                data = json.load(response)
            return data, [r for r in data["timeline"] if r["kind"] == "configuration"]

        self.child["properties"]["출시"] = relation(self.parent["id"], uid(301))
        with mock.patch("ticket_pilot.ticket_sync.now", return_value=stamp), \
                mock.patch("ticket_pilot.storage.records.now", return_value=stamp):
            pipeline.sync()
        data, errors = history()
        self.assertEqual(data["ticket"]["stage"], "milestone_error")
        [first] = errors
        self.assertIn("마일스톤이 2개", first["text"])
        self.assertEqual(first["at"], stamp)
        self.assertEqual(data["current_block"]["record_id"], first["id"])

        self.child["properties"]["출시"] = relation(self.parent["id"], uid(301), uid(303))
        with mock.patch("ticket_pilot.storage.records.now", return_value=later):
            pipeline.sync()
            pipeline.sync()
        data, errors = history()
        first_again, second = errors
        self.assertEqual(first_again, first)
        self.assertIn("마일스톤이 3개", second["text"])
        self.assertEqual(second["at"], later)
        self.assertEqual(data["current_block"]["record_id"], second["id"])

        self.child["properties"]["출시"] = relation(self.parent["id"])
        pipeline.sync()
        data, retained = history()
        self.assertEqual(data["ticket"]["stage"], "queued")
        self.assertIsNone(data["current_block"])
        self.assertEqual(retained, errors)
        self.assertIsNone(pipeline.latest_run(self.con, self.gid))

    def test_sync_during_dispatch_does_not_start_on_the_old_branch(self):
        cli.main(["sync"])
        def unlink():
            self.child["properties"]["출시"] = relation()
            pipeline.sync()
        self.fixture.on_markdown = unlink
        lines = self.dispatch_log()
        self.assertTrue(any("대기열" in s for s in lines))
        self.assertFalse(any("계정 연결" in s for s in lines if "would create" in s))

    def test_direct_only_holds_the_subtask_before_dispatch_and_recovers(self):
        cli.main(["sync"])
        self.add_repo("app", modes=["direct"], staging=None)  # the saved queue still says "queued"
        with mock.patch.object(dispatch, "github_token", return_value="fixture"), \
                mock.patch.object(pipeline.R, "worktrees") as worktrees:
            self.assertEqual(pipeline.dispatch(only=self.gid), [])
        worktrees.assert_not_called()
        self.assertIsNone(pipeline.latest_run(self.con, self.gid))
        task = next(t for t in server._state(self.con)["tickets"] if t["gid"] == self.gid)
        self.assertEqual((task["parent_gid"], task["in_milestone"], task["stage"]), (self.parent_gid, 1, "needs_staging"))
        self.assertIn("app → 배포", task["staging_config_error"])
        self.assertIn("staging 브랜치 사용", task["staging_config_error"])
        self.assertIn("배포 방식", task["staging_config_error"])
        self.post("/api/config", {"scope": "global", "value": {"max_active_runs": 1}})
        cli.main(["sync"])
        starts = [s for s in self.dispatch_log() if "would create" in s]
        self.assertEqual(len(starts), 1)
        self.assertIn("팀 보드", starts[0])

        self.add_repo("app", staging={"branch": "dev"})
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "queued")
        lines = []
        pipeline.dispatch(only=self.gid, dry_run=True, log=lines.append)
        self.assertIn(f"--base {milestone.branch(self.parent_gid)} ", "\n".join(lines))

    def test_preview_and_assignment_check_the_selected_repo(self):
        self.add_repo("web", modes=["direct"], staging=None)
        for repos, stage in (([], "unmapped"), (["app", "web"], "needs_repo"), (["web"], "needs_staging"), (["app"], "queued")):
            with self.subTest(repos=repos):
                task = next(t for t in self.preview(self.cfg, repos) if t["gid"] == self.gid)
                self.assertEqual((task["stage"], task["auto_start"]), (stage, stage == "queued"))
        self.post("/api/config", {"scope": "project.example", "value": {"name": "example", "source": "notion",
                  "notion": self.cfg, "repos": [{"repo": name, "role": "app"} for name in ("app", "web")]}})
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "needs_repo")
        pipeline.assign(self.gid, "web")
        self.assertEqual(self.ticket(self.gid)["stage"], "needs_staging")
        task = next(t for t in self.preview(self.cfg, ["app"]) if t["gid"] == self.gid)
        self.assertFalse(task["auto_start"])  # the explicit override still selects web
        pipeline.assign(self.gid, "app")
        self.assertEqual(self.ticket(self.gid)["stage"], "queued")

    def test_staging_disabled_while_reading_the_brief_holds_the_subtask(self):
        cli.main(["sync"])
        self.fixture.on_markdown = lambda: self.add_repo("app", modes=["direct"], staging=None)
        with mock.patch.object(dispatch, "github_token", return_value="fixture"), \
                mock.patch.object(pipeline.R, "worktrees") as worktrees:
            self.assertEqual(pipeline.dispatch(only=self.gid), [])
        worktrees.assert_not_called()
        self.assertEqual(self.ticket(self.gid)["stage"], "needs_staging")

    def merged_pr(self, gid, repo, base):
        rid = self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,?,'active','in-review')",
                               (gid, repo)).lastrowid
        url = f"https://github.com/example/{repo}/pull/{rid}"
        self.con.execute("""INSERT INTO prs(url,number,run_id,ticket_gid,repo,state,base,merged_at)
                            VALUES (?,?,?,?,?,'MERGED',?,'2026-11-01')""", (url, rid, rid, gid, repo, base))
        return url

    def test_filtered_run_keeps_its_slot_and_rechecks_ambiguous_links(self):
        self.post("/api/config", {"scope": "global", "value": {"max_active_runs": 1}})
        cli.main(["sync"])
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.gid,))
        self.con.commit()
        self.child["properties"]["상태"]["status"] = {"name": "진행 중", "id": "doing-id"}
        self.child["properties"]["출시"] = relation(self.parent["id"], uid(301))
        cli.main(["sync"])
        t = self.ticket(self.gid)
        self.assertEqual((t["assigned"], t["stage"], t["parent_gid"]), (0, "in_progress", self.parent_gid))
        self.assertIn("마일스톤이 2개", t["milestone_error"])
        self.assertFalse(any("would create" in s for s in self.dispatch_log()))
        self.assertEqual(release.approval_target(self.con, t)[1], t["milestone_error"])
        self.con.execute("UPDATE tickets SET auto_approved_sha='old-head' WHERE gid=?", (self.gid,))
        self.con.commit()
        self.child["properties"]["출시"] = relation(uid(301))
        cli.main(["sync"])
        t = self.ticket(self.gid)
        self.assertEqual((t["parent_gid"], t["milestone_error"], t["auto_approved_sha"]), ("notion:" + uid(301), None, None))

    def test_unlinked_open_pr_retargets_only_when_its_old_base_is_contained(self):
        cli.main(["sync"])
        gid = milestone.ms_gid(self.parent_gid, "app")
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        rid = self.con.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES (?,'app','active')", (self.gid,)).lastrowid
        self.con.commit()
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        r = self.con.execute("SELECT r.*, 'example/app' github FROM runs r WHERE id=?", (rid,)).fetchone()
        old = milestone.branch(self.parent_gid)
        pr = {"number": 7, "url": "u7", "state": "OPEN", "isDraft": False, "headRefOid": "h", "title": "t",
              "createdAt": "2026-10-01", "updatedAt": "x", "baseRefName": old, "mergedAt": None,
              "mergeCommit": None, "mergeable": "MERGEABLE"}
        for ahead, target in ((1, old), (0, "staging")):
            with mock.patch.object(pr_tracking, "gh_json", return_value=[pr.copy()]), mock.patch.object(pr_tracking, "run") as patch, \
                    mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(stdout="a" * 40)), \
                    mock.patch.object(milestone_state, "_ahead", return_value=ahead):
                pr_tracking.refresh_prs(self.con, r, "tp/example")
            if ahead:
                patch.assert_not_called()
            else:
                self.assertIn("base=staging", patch.call_args.args[0])
            self.assertEqual(pipeline.run_pr(self.con, rid)["base"], target)
            milestone.reopen(self.con)
            self.assertEqual(self.ticket(gid)["completed"], int(not ahead))

        self.con.commit()
        self.assertFalse(self.fixture.writes)
        self.child["properties"]["출시"] = relation(self.parent["id"])
        cli.main(["sync"])
        self.assertEqual(milestone.reopen(self.con), 1)
        self.assertFalse(self.ticket(gid)["completed"])

    def reviewed_pr(self, gid, base):
        url = self.merged_pr(gid, "app", base)
        self.con.execute("UPDATE prs SET state='OPEN',merged_at=NULL,head_sha='head' WHERE url=?", (url,))
        self.con.execute("INSERT INTO reviews(pr_url,head_sha,verdict) VALUES (?,'head','approve')", (url,))
        pipeline.restage(self.con)
        self.con.commit()
        return url

    def assert_direct_blocked(self, gid, url, reason):
        status, result, _ = self.call("/api/deploy", {"mode": "direct", "ticket": gid})
        self.assertEqual(status, 400)
        self.assertIn(reason, result["error"])
        pr = next(p for p in server._state(self.con)["prs"] if p["url"] == url)
        self.assertEqual(pr["direct_deploy_error"], result["error"])
        self.assertEqual(self.con.execute("SELECT count(*) FROM releases").fetchone()[0], 0)

    def assert_last_deploy_failed(self, reason):
        row = self.con.execute("SELECT status,reason FROM releases ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual(row["status"], "failed")
        self.assertIn(reason, row["reason"])

    def check_unlink_without_staging_mode(self, target, **rule):
        cli.main(["sync"])
        old = milestone.branch(self.parent_gid)
        url = self.reviewed_pr(self.gid, old)
        self.add_repo("app", modes=["direct"], **rule)
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        run = dict(pipeline.latest_run(self.con, self.gid), github="example/app")
        pr = {"number": 1, "url": url, "state": "OPEN", "isDraft": True, "headRefOid": "head", "title": "task",
              "createdAt": records.now(), "updatedAt": records.now(), "baseRefName": old, "mergeable": "CONFLICTING"}
        fork = "a" * 40
        for ahead in (1, 0):
            reads = [[pr.copy()]]
            if not rule.get("pr_into_staging"):
                reads.append({"defaultBranchRef": {"name": target}})
            with (
                mock.patch.object(pr_tracking, "gh_json", side_effect=reads),
                mock.patch.object(pr_tracking, "run") as retarget,
                mock.patch.object(milestone_state, "_gh", side_effect=[mock.Mock(stdout=fork), mock.Mock(stdout=str(ahead))]) as compare,
            ):
                pr_tracking.refresh_prs(self.con, run, "tp/example")
            self.assertEqual(compare.call_args_list, [
                mock.call(["api", f"repos/example/app/compare/{old}...head", "--jq", ".merge_base_commit.sha"]),
                mock.call(["api", f"repos/example/app/compare/{target}...{fork}", "--jq", ".ahead_by"]),
            ])
            self.con.commit()
            stored = pipeline.run_pr(self.con, run["id"])
            if ahead:
                retarget.assert_not_called()
                self.assertEqual(stored["base"], old)
                self.assert_direct_blocked(self.gid, url, old)
                self.assertIsNone(pipeline.resume_staging_error(self.con, self.ticket(self.gid)))
            else:
                self.assertIn(f"base={target}", retarget.call_args.args[0])
                self.assertEqual((stored["base"], stored["mergeable"]), (target, None))
        self.post("/api/deploy", {"mode": "direct", "ticket": self.gid})

    def test_unlink_returns_to_dev_with_staging_mode_disabled(self):
        self.check_unlink_without_staging_mode("dev", pr_into_staging=True, staging={"branch": "dev"})

    def test_unlink_returns_to_github_default_without_a_configured_base(self):
        self.check_unlink_without_staging_mode("trunk", staging=None)

    def test_reviewed_main_pr_explains_missing_staging_until_settings_are_fixed(self):
        cli.main(["sync"])
        url = self.reviewed_pr(self.gid, "main")
        for rule in (None, {"modes": ["direct"], "staging": None}, {"modes": ["direct"], "pr_into_staging": True},
                     {"staging": {"branch": "main"}, "train": True, "preview_label": "preview"},
                     {"staging": {"branch": "main"}, "via": "next"}):
            with self.subTest(rule=rule):
                if rule is None:
                    self.post("/api/config", {"scope": "repo.app", "value": {"path": str(self.root), "github": "example/app"}})
                else:
                    self.add_repo("app", **rule)
                pr = next(p for p in server._state(self.con)["prs"] if p["url"] == url)
                reason = pr["staging_deploy_error"]
                self.assertIn("app → 배포", reason)
                self.assertEqual(pr["direct_deploy_error"], reason)
                self.assertEqual(release.approval_target(self.con, self.ticket(self.gid))[1], reason)
                for mode in ("direct", "staging", "preview"):
                    status, result, _ = self.call("/api/deploy", {"mode": mode, "ticket": self.gid})
                    self.assertEqual((status, result["error"]), (400, reason))
                self.assertIsNone(self.con.execute("SELECT id FROM releases").fetchone())

        self.add_repo("app")
        run = pipeline.latest_run(self.con, self.gid)
        pr = {"number": 1, "url": url, "state": "OPEN", "isDraft": True, "headRefOid": "head", "title": "task",
              "createdAt": records.now(), "updatedAt": records.now(), "baseRefName": "main", "mergeable": "MERGEABLE"}
        with mock.patch.object(pr_tracking, "gh_json", return_value=[pr]), mock.patch.object(pr_tracking, "run") as retarget, \
                mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            pr_tracking.refresh_prs(self.con, {**dict(run), "github": "example/app"}, "tp/example")
        base = milestone.branch(self.parent_gid)
        self.assertIn(f"base={base}", retarget.call_args.args[0])
        self.assertEqual(release.approval_target(self.con, self.ticket(self.gid))[0]["base"], base)

    def test_relaunch_checks_the_existing_worktrees_repo(self):
        cli.main(["sync"])
        self.reviewed_pr(self.gid, "main")
        self.add_repo("app", modes=["direct"], staging=None)
        self.add_repo("web")
        pipeline.assign(self.gid, "web")  # the existing worktree and PR still belong to app
        for stage, handler in (("rework", "rework"), ("conflict", "resolve_conflict"), ("blocked", "unblock")):
            with self.subTest(stage=stage):
                self.con.execute("UPDATE tickets SET stage=?, reply='계속' WHERE gid=?", (stage, self.gid))
                self.con.commit()
                lines = []
                with mock.patch.object(review, handler) as resume:
                    pipeline.dispatch(only=self.gid, dry_run=True, log=lines.append)
                resume.assert_not_called()
                self.assertTrue(any("app → 배포" in s for s in lines))

    def test_direct_request_checks_both_relation_and_original_pr_base(self):
        cli.main(["sync"])
        base = milestone.branch(self.parent_gid)
        url = self.reviewed_pr(self.gid, base)
        self.assertEqual(release.approval_target(self.con, self.ticket(self.gid))[0]["base"], base)
        self.assert_direct_blocked(self.gid, url, "staging")
        self.child["properties"]["출시"] = relation(self.parent["id"], uid(301))
        cli.main(["sync"])
        self.assertEqual(self.ticket(self.gid)["stage"], "reviewed")
        self.assert_direct_blocked(self.gid, url, "마일스톤이 2개")
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        self.assert_direct_blocked(self.gid, url, base)
        self.con.execute("UPDATE prs SET base='staging' WHERE url=?", (url,))
        self.con.commit()
        self.post("/api/deploy", {"mode": "direct", "ticket": self.gid})

    def test_queued_direct_deploy_rechecks_new_milestone_links_before_preparing(self):
        cli.main(["sync"])
        gid = "notion:" + self.other["id"]
        self.reviewed_pr(gid, "staging")
        for ids, reason in [([self.parent["id"]], "staging"), ([self.parent["id"], uid(301)], "마일스톤이 2개")]:
            with self.subTest(ids=ids):
                self.post("/api/deploy", {"mode": "direct", "ticket": gid})
                self.other["properties"]["출시"] = relation(*ids)
                cli.main(["sync"])
                with mock.patch.object(deploy, "_prepare") as prepare:
                    deploy.deploy_tick()
                prepare.assert_not_called()
                self.assert_last_deploy_failed(reason)
                self.other["properties"]["출시"] = relation()
                cli.main(["sync"])

    def test_direct_deploy_checks_live_pr_base_before_cherry_pick(self):
        cli.main(["sync"])
        gid = "notion:" + self.other["id"]
        self.reviewed_pr(gid, "staging")
        self.post("/api/deploy", {"mode": "direct", "ticket": gid})
        live = {"state": "OPEN", "baseRefName": milestone.branch(self.parent_gid), "headRefOid": "head"}
        with mock.patch.object(deploy, "gh_json", return_value=live), mock.patch.object(deploy, "_release_branch") as branch:
            deploy.deploy_tick()
        branch.assert_not_called()
        self.assert_last_deploy_failed(live["baseRefName"])

    def test_milestone_link_added_while_marking_draft_ready_stops_the_merge(self):
        cli.main(["sync"])
        gid = "notion:" + self.other["id"]
        url = self.reviewed_pr(gid, "main")
        self.post("/api/deploy", {"mode": "direct", "ticket": gid})
        live = {"state": "OPEN", "baseRefName": "main", "headRefOid": "head", "number": 1,
                "isDraft": True, "mergeable": "MERGEABLE", "statusCheckRollup": []}

        def link_while_ready(args):
            self.assertEqual(args, ["pr", "ready", url])
            self.other["properties"]["출시"] = relation(self.parent["id"])
            cli.main(["sync"])

        with mock.patch.object(deploy, "gh_json", return_value=live), \
                mock.patch.object(deploy, "_gh", side_effect=link_while_ready) as gh:
            deploy.deploy_tick()
        gh.assert_called_once_with(["pr", "ready", url])
        self.assert_last_deploy_failed("마일스톤 PR")

    def test_direct_deploy_rechecks_the_ticket_while_its_release_pr_waits_for_checks(self):
        cli.main(["sync"])
        gid = "notion:" + self.other["id"]
        self.reviewed_pr(gid, "staging")
        self.post("/api/deploy", {"mode": "direct", "ticket": gid})
        source = {"state": "OPEN", "baseRefName": "staging", "headRefOid": "head"}
        prod = {"state": "OPEN", "baseRefName": "main", "number": 42, "isDraft": False, "statusCheckRollup": []}
        views = [source, {**prod, "mergeable": "UNKNOWN"}, {**prod, "mergeable": "MERGEABLE"}]
        with mock.patch.object(deploy, "gh_json", side_effect=views), mock.patch.object(deploy, "POLL_S", -1), \
                mock.patch.object(deploy, "_release_branch", return_value=("release/test", None, None)), \
                mock.patch.object(deploy, "_open_pr", return_value="https://github.com/example/app/pull/42"), \
                mock.patch.object(deploy, "_gh") as merge:
            deploy.deploy_tick()
            self.assertEqual(self.con.execute("SELECT status FROM releases").fetchone()[0], "running")
            self.other["properties"]["출시"] = relation(self.parent["id"])
            cli.main(["sync"])
            deploy.deploy_tick()
        merge.assert_not_called()
        self.assert_last_deploy_failed("마일스톤 PR")

    def test_milestone_pr_goes_through_staging_before_promotion(self):
        cli.main(["sync"])
        gid = milestone.ms_gid(self.parent_gid, "app")
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            base = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", base)
        pipeline.restage(self.con)
        self.con.commit()
        self.post("/api/milestone-done", {"parent": self.parent_gid})
        url = self.reviewed_pr(gid, "staging")
        self.assert_direct_blocked(gid, url, "staging")
        self.assertIsNone(release.approval_target(self.con, self.ticket(gid))[1])
        self.con.execute("UPDATE prs SET state='MERGED',merged_at=? WHERE url=?", (records.now(), url))
        self.con.commit()
        self.post("/api/deploy", {"mode": "promote", "ticket": gid, "pr_url": url})

    def test_merged_child_ships_with_its_branch_after_relation_is_cleared(self):
        cli.main(["sync"])
        gid = milestone.ms_gid(self.parent_gid, "app")
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", branch)
        self.con.commit()
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        self.assertIsNone(self.ticket(self.gid)["parent_gid"])
        self.assertTrue(milestone.ready(self.con, self.parent_gid))
        self.assertEqual([t["gid"] for t in milestone.subtasks(self.con, self.parent_gid)], [self.gid])
        self.assertEqual(len(milestone.merged_subtasks(self.con, self.ticket(gid))), 1)
        displayed = next(t for t in server._state(self.con)["tickets"] if t["gid"] == self.gid)
        self.assertEqual(displayed["parent_gid"], self.parent_gid)
        self.ship(gid, "app", self.merged_pr(gid, "app", "staging"))
        self.assertEqual(self.ticket(self.gid)["completed"], 1)
        self.assertEqual(self.parent["properties"]["상태"]["status"]["name"], "완료")

    def test_milestone_briefs_are_distinct_for_similar_repos(self):
        cli.main(["sync"])
        names = []
        for repo in ("shop-api", "shop-accounts", "30_Api", "31_Api"):
            self.add_repo(repo)
            with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
                milestone.ensure(self.con, self.ticket(self.gid), repo)
            key = self.ticket(milestone.ms_gid(self.parent_gid, repo))["key"]
            names.append(pipeline.slug(key))
            self.con.commit()
        self.assertEqual(len(set(names)), len(names))

    def ship(self, gid, repo, url):
        rid = self.con.execute("INSERT INTO releases(repo,status,prs_json) VALUES (?,'deploying',?)",
                               (repo, json.dumps([{"url": url, "ticket_gid": gid}]))).lastrowid
        release.finalize(self.con, self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone())
        notion_stages.flush(self.con)

    def test_only_last_live_repo_completes_parent_in_its_own_database(self):
        # The two DBs have independent property and option IDs.
        self.fixture.props_by_source[DOCS_DB] = {
            "진척": {"type": "status", "id": "progress", "status": {"options": [{"id": "shipped", "name": "완료"}]}}}
        self.parent["properties"]["진척"] = self.parent["properties"].pop("상태")
        self.add_repo("web")
        self.other["properties"]["출시"] = relation(self.parent["id"])
        cli.main(["sync"])
        tickets = {}
        for page, repo in ((self.child, "app"), (self.other, "web")):
            child = self.ticket("notion:" + page["id"])
            gid = milestone.ms_gid(self.parent_gid, repo)
            with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
                branch = milestone.ensure(self.con, child, repo)
            self.assertEqual(milestone.parse(gid), (self.parent_gid, repo))
            self.assertEqual(branch, "milestone/" + self.parent["id"])
            self.assertEqual(self.ticket(gid)["key"], notion_tickets.ticket_key(self.parent["id"]) + "-" + repo)
            self.assertEqual(self.ticket(gid)["url"], self.parent["url"])
            self.merged_pr(child["gid"], repo, branch)
            tickets[repo] = gid
            page["properties"]["상태"]["status"] = {"name": "진행 중", "id": "doing-id"}
        self.con.commit()
        cli.main(["sync"])  # stage changes filtered both tasks out before their milestone PRs opened
        self.assertFalse(self.ticket(self.gid)["assigned"])
        self.assertTrue(milestone.ready(self.con, self.parent_gid))
        self.post("/api/milestone-done", {"parent": self.parent_gid})
        self.assertTrue(all(self.ticket(g)["ms_done_at"] for g in tickets.values()))
        urls = {repo: self.merged_pr(gid, repo, "staging") for repo, gid in tickets.items()}
        self.ship(tickets["app"], "app", urls["app"])
        self.assertEqual(self.fixture.writes[0][1], "/pages/" + self.child["id"])
        self.assertEqual(self.parent["properties"]["진척"]["status"]["name"], "할 일")
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue WHERE ticket_gid=?", (self.parent_gid,)).fetchone())

        path = "/pages/" + self.parent["id"]
        self.fixture.deny_writes.add(("PATCH", path))
        self.ship(tickets["web"], "web", urls["web"])
        retry = self.con.execute("SELECT * FROM notion_status_queue WHERE ticket_gid=?", (self.parent_gid,)).fetchone()
        self.assertIn("콘텐츠 수정", retry["last_error"])
        self.assertEqual(retry["data_source_id"], DOCS_DB)
        self.fixture.deny_writes.clear()
        with mock.patch.object(notion_stages, "time", return_value=retry["next_attempt_at"]):
            notion_stages.flush(self.con)
        self.assertEqual(self.parent["properties"]["진척"]["status"], {"name": "완료", "id": "shipped"})
        self.assertEqual(self.other["properties"]["상태"]["status"]["id"], "done-id")
        self.assertIsNone(self.ticket(self.parent_gid))
        self.assertEqual(sum(w[1] == path for w in self.fixture.writes), 1)

    def test_milestone_list_separate_and_same_db(self):
        # Separate milestone DB (DOCS_DB): includes empty milestones never saved to tickets table.
        created = command("milestone", "create", "--project", "example", "--title", "모바일 출시")
        self.assertIsNone(self.ticket(created["gid"]))
        listed = command("milestone", "list", "--project", "example", "--json")
        self.assertEqual((listed["ok"], listed["source"], listed["project"]), (True, "notion", "example"))
        by_gid = {m["gid"]: m for m in listed["milestones"]}
        self.assertIn(created["gid"], by_gid)
        self.assertIn(self.parent_gid, by_gid)
        self.assertEqual(by_gid[created["gid"]], {
            "key": created["key"], "gid": created["gid"], "title": "모바일 출시", "url": created["url"],
        })
        filtered = command("milestone", "list", "--project", "example", "모바일", "--json")
        self.assertEqual([m["gid"] for m in filtered["milestones"]], [created["gid"]])

        # Same DB with unified parent_property (no milestone_property): returns only milestone-tagged pages.
        self.use_task_db("multi_select")
        self.cfg["parent_property"] = self.cfg.pop("milestone_property")
        self.save_project()
        empty_ms = command("milestone", "create", "--project", "example", "--title", "빈 마일스톤")
        same_list = command("milestone", "list", "--project", "example", "--json")
        gids = {m["gid"] for m in same_list["milestones"]}
        self.assertEqual(gids, {self.parent_gid, empty_ms["gid"]})
        self.assertNotIn(self.gid, gids)
        filtered_same = command("milestone", "list", "--project", "example", "--query", "빈 마일스톤", "--json")
        self.assertEqual([m["gid"] for m in filtered_same["milestones"]], [empty_ms["gid"]])

    def test_notion_parent_and_milestone_resolution_formats(self):
        self.cfg["parent_property"] = "parent-rel"
        self.fixture.props["부모"] = {"id": "parent-rel", "type": "relation", "relation": {"data_source_id": TEAM_DB}}
        self.save_project()
        ms = command("milestone", "create", "--project", "example", "--title", "별도 DB 마일스톤")
        ms_uuid = ms["gid"].removeprefix("notion:")
        ms_hex = ms_uuid.replace("-", "")
        refs = [
            ms["key"],
            ms["gid"],
            ms_uuid,
            ms_hex,
            f"https://www.notion.so/workspace/Release-{ms_hex}?pvs=4",
            f"https://team.notion.site/{ms_hex}",
            f"https://www.notion.so/workspace/db000000000000000000000000000000?v=123&p={ms_hex}&pm=s",
            "별도 DB 마일스톤",
        ]
        for idx, ref in enumerate(refs):
            with self.subTest(ref=ref):
                child = command("ticket", "create", "--project", "example", "--title", f"Sub {idx}", "--milestone", ref)
                row = self.fixture.pages[TEAM_DB][-1]
                self.assertEqual(row["properties"]["출시"], relation(ms_uuid))
                self.assertEqual(child["source"], "notion")

        # Missing or ambiguous milestone title returns parent_not_found (exit 4), not upstream_error.
        self.assertEqual(command("ticket", "create", "--project", "example", "--title", "Miss",
                                 "--milestone", "존재하지 않는 마일스톤", status=4)["code"], "parent_not_found")
        command("milestone", "create", "--project", "example", "--title", "중복 마일스톤 A")
        command("milestone", "create", "--project", "example", "--title", "중복 마일스톤 B")
        self.assertEqual(command("ticket", "create", "--project", "example", "--title", "Ambiguous",
                                 "--milestone", "중복 마일스톤", status=4)["code"], "parent_not_found")

        # --parent also resolves URL and title in task DB.
        task = command("ticket", "create", "--project", "example", "--title", "일반 부모 작업")
        task_hex = task["gid"].removeprefix("notion:").replace("-", "")
        for ref in (f"https://www.notion.so/workspace/Task-{task_hex}", "일반 부모 작업"):
            command("ticket", "create", "--project", "example", "--title", "일반 자식", "--parent", ref)
            self.assertEqual(self.fixture.pages[TEAM_DB][-1]["properties"]["부모"], relation(task["gid"].removeprefix("notion:")))

    def test_same_db_unified_parent_property_distinguishes_normal_subtask_and_milestone(self):
        self.use_task_db("select")
        self.cfg["parent_property"] = self.cfg.pop("milestone_property")
        self.save_project()

        # Validation: same DB without parent_property (or milestone_property) fails; conflicting pair fails.
        no_rel = {k: v for k, v in self.cfg.items() if k != "parent_property"}
        status, result, _ = self.call("/api/config", {"scope": "project.example", "value": {
            "source": "notion", "name": "example", "notion": no_rel}})
        self.assertEqual(status, 400)
        self.assertIn("상위 항목 관계 열", result["error"])

        self.fixture.props["다른관계"] = {"id": "other-rel", "type": "relation", "relation": {"data_source_id": TEAM_DB}}
        conflict = {**self.cfg, "milestone_property": "other-rel"}
        status, result, _ = self.call("/api/config", {"scope": "project.example", "value": {
            "source": "notion", "name": "example", "notion": conflict}})
        self.assertEqual(status, 400)
        self.assertIn("상위 항목 관계 열", result["error"])

        # Same title on a normal task does not conflict when resolving --milestone by title.
        normal_parent = command("ticket", "create", "--project", "example", "--title", "공통 제목", "--assignee", "me", "--tag", "tp")
        ms = command("milestone", "create", "--project", "example", "--title", "공통 제목")
        ms_child = command("ticket", "create", "--project", "example", "--title", "마일스톤 하위", "--milestone", "공통 제목")
        normal_child = command("ticket", "create", "--project", "example", "--title", "일반 하위",
                               "--parent", normal_parent["key"], "--assignee", "me", "--tag", "tp")
        # Set status to todo so normal_child matches import filter.
        self.fixture.pages[TEAM_DB][-1]["properties"]["상태"]["status"] = {"id": "todo-id", "name": "할 일"}
        pipeline.sync()

        ms_row = pipeline.find_ticket(self.con, ms_child["key"])
        self.assertEqual((ms_row["in_milestone"], ms_row["parent_gid"], ms_row["milestone_error"], ms_row["stage"]),
                         (1, ms["gid"], None, "queued"))
        normal_row = pipeline.find_ticket(self.con, normal_child["key"])
        self.assertEqual((normal_row["in_milestone"], normal_row["parent_gid"], normal_row["milestone_error"], normal_row["stage"]),
                         (0, None, None, "queued"))
        self.assertIsNone(self.ticket(ms["gid"]))

    def _add_stage_status_options(self):
        extra = [
            {"id": "ms-id", "name": "마일스톤"},
            {"id": "staged-id", "name": "스테이징 QA"},
            {"id": "deploying-id", "name": "배포 중"},
        ]
        self.fixture.props["상태"]["status"]["options"].extend(extra)

    def test_subtask_notion_status_follows_milestone_through_staging_and_prod(self):
        self._add_stage_status_options()
        self.cfg["stage_statuses"] = {
            "in_progress": "doing-id",
            "milestone": "ms-id",
            "staged": "staged-id",
            "deploying": "deploying-id",
            "done": "done-id",
        }
        self.save_project()
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.gid,))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "doing-id")

        self.merged_pr(self.gid, "app", branch)
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "milestone")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "ms-id")
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "todo-id")

        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        ms_run_id = self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-review')",
                                     (ms_gid,)).lastrowid
        ms_url = f"https://github.com/example/app/pull/{ms_run_id}"
        self.con.execute("""INSERT INTO prs(url,number,run_id,ticket_gid,repo,state,base,merged_at)
                            VALUES (?,?,?,?,?,'OPEN','staging',NULL)""", (ms_url, ms_run_id, ms_run_id, ms_gid, "app"))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "milestone")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "ms-id")

        self.con.execute("UPDATE prs SET state='MERGED', merged_at='2026-11-02' WHERE url=?", (ms_url,))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "staged")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "staged-id")

        rid = self.con.execute(
            "INSERT INTO releases(repo,status,prs_json) VALUES ('app','deploying',?)",
            (json.dumps([{"url": ms_url, "ticket_gid": ms_gid}]),),
        ).lastrowid
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "deploying")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "deploying-id")

        release.finalize(self.con, self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone())
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "done")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "done-id")
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "done-id")

    def test_unmapped_milestone_stage_preserves_pending_retry_and_updates_on_staging(self):
        self._add_stage_status_options()
        self.cfg["stage_statuses"] = {"in_progress": "doing-id", "staged": "staged-id", "done": "done-id"}
        self.save_project()
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-progress')", (self.gid,))
        self.fixture.deny_writes.add(("PATCH", "/pages/" + self.child["id"]))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        queued = self.con.execute("SELECT stage, last_error FROM notion_status_queue WHERE ticket_gid=?", (self.gid,)).fetchone()
        self.assertEqual(queued["stage"], "in_progress")
        self.assertTrue(queued["last_error"])

        self.merged_pr(self.gid, "app", branch)
        pipeline.restage(self.con)
        self.con.commit()
        self.assertEqual(self.ticket(self.gid)["stage"], "milestone")
        still = self.con.execute("SELECT stage FROM notion_status_queue WHERE ticket_gid=?", (self.gid,)).fetchone()
        self.assertIsNotNone(still)
        self.assertEqual(still["stage"], "in_progress")

        self.fixture.deny_writes.clear()
        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        self.merged_pr(ms_gid, "app", "staging")
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "staged")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "staged-id")
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue WHERE ticket_gid=?", (self.gid,)).fetchone())

    def test_multi_round_and_unlinked_notion_subtasks_follow_carrying_milestone_pr(self):
        self._add_stage_status_options()
        self.cfg["stage_statuses"] = {"in_progress": "doing-id", "milestone": "ms-id", "staged": "staged-id", "done": "done-id"}
        self.save_project()
        self.other["properties"]["출시"] = relation(self.parent["id"])
        other_gid = "notion:" + self.other["id"]
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")

        u1 = self.merged_pr(self.gid, "app", branch)
        self.con.execute("UPDATE prs SET merged_at='2026-11-01T01:00:00Z' WHERE url=?", (u1,))
        u2 = self.merged_pr(other_gid, "app", branch)
        self.con.execute("UPDATE prs SET merged_at='2026-11-01T04:00:00Z' WHERE url=?", (u2,))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)

        # Unlink child's Notion milestone relation after its PR already landed in the milestone branch.
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])

        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        ms1 = self.merged_pr(ms_gid, "app", "staging")
        self.con.execute("UPDATE prs SET merged_at='2026-11-01T02:00:00Z' WHERE url=?", (ms1,))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(self.gid)["stage"], "staged")
        self.assertEqual(self.child["properties"]["상태"]["status"]["id"], "staged-id")
        self.assertEqual(self.ticket(other_gid)["stage"], "milestone")
        self.assertEqual(self.other["properties"]["상태"]["status"]["id"], "ms-id")

        ms2 = self.merged_pr(ms_gid, "app", "staging")
        self.con.execute("UPDATE prs SET merged_at='2026-11-01T05:00:00Z' WHERE url=?", (ms2,))
        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.ticket(other_gid)["stage"], "staged")
        self.assertEqual(self.other["properties"]["상태"]["status"]["id"], "staged-id")

    def test_backfill_pre_fix_milestone_subtasks_when_milestone_already_staged(self):
        self._add_stage_status_options()
        self.cfg["stage_statuses"] = {"in_progress": "doing-id", "staged": "staged-id", "done": "done-id"}
        self.save_project()
        self.other["properties"]["출시"] = relation(self.parent["id"])
        other_gid = "notion:" + self.other["id"]
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")

        for gid, page_obj in ((self.gid, self.child), (other_gid, self.other)):
            self.merged_pr(gid, "app", branch)
            page_obj["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}
            self.con.execute("UPDATE tickets SET stage='milestone', assigned=0 WHERE gid=?", (gid,))
        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        self.merged_pr(ms_gid, "app", "staging")
        self.con.execute("UPDATE tickets SET stage='staged' WHERE gid=?", (ms_gid,))
        self.con.commit()

        pipeline.restage(self.con)
        self.con.commit()
        notion_stages.flush(self.con)
        for gid, page_obj in ((self.gid, self.child), (other_gid, self.other)):
            self.assertEqual(self.ticket(gid)["stage"], "staged")
            self.assertEqual(page_obj["properties"]["상태"]["status"]["id"], "staged-id")

    def test_milestone_stage_status_rejects_milestone_kind_option(self):
        self.use_task_db()
        bad = {**self.cfg, "status_property": "kind-id", "status_option": "", "stage_statuses": {"milestone": "milestone-id"}}
        status, result, _ = self.call("/api/config", {"scope": "project.example", "value": {
            "source": "notion", "name": "example", "notion": bad}})
        self.assertEqual(status, 400)
        self.assertIn("마일스톤", result["error"])

    def _show(self, ref):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["show", ref])
        return json.loads(out.getvalue())

    def test_tp_show_resolves_notion_milestone_and_per_repo_ticket(self):
        self.cfg["parent_property"] = "parent-rel"
        self.cfg["tag_option"] = "docs-id"
        self.fixture.props["부모"] = {"id": "parent-rel", "type": "relation", "relation": {"data_source_id": TEAM_DB}}
        self.save_project()
        result = command("milestone", "create", "--project", "example", "--title", "Release", "--subtask", "a", "--subtask", "b")
        ms_gid = result["gid"]
        ms_uuid = ms_gid.removeprefix("notion:")
        ms_hex = ms_uuid.replace("-", "")
        pipeline.sync()

        # Before dispatch: no ms: ticket or run exists yet, but milestone key/gid/UUID/URL all work.
        for ref in (
            result["key"],
            result["key"].lower(),
            ms_gid,
            ms_uuid,
            result["url"],
            f"https://www.notion.so/workspace/Release-{ms_hex}",
        ):
            with self.subTest(ref=ref):
                shown = self._show(ref)
                self.assertEqual(shown["milestone"]["gid"], ms_gid)
                self.assertEqual(shown["milestone"]["key"], result["key"])
                self.assertEqual(shown["milestone"]["name"], "Release")
                self.assertEqual(shown["milestone"]["url"], result["url"])
                self.assertEqual(shown["milestone"]["branch"], f"milestone/{ms_uuid}")
                self.assertFalse(shown["milestone"]["ready"])
                self.assertIsNone(shown["milestone"]["ms_done_at"])
                self.assertEqual([s["name"] for s in shown["subtasks"]], ["a", "b"])
                self.assertEqual(shown["repos"], [])

        # Regular Notion ticket lookup by key and URL still returns single-ticket shape.
        sub_a = pipeline.find_ticket(self.con, result["subtasks"][0]["key"])
        sub_hex = sub_a["gid"].removeprefix("notion:").replace("-", "")
        for ref in (sub_a["key"], f"https://www.notion.so/workspace/Sub-{sub_hex}"):
            shown = self._show(ref)
            self.assertEqual(shown["ticket"]["gid"], sub_a["gid"])
            self.assertIn("runs", shown)
            self.assertNotIn("milestone", shown)

        # After milestone.ensure() creates ms:notion:<uuid>:app and runs/PRs/reviews exist:
        with mock.patch.object(milestone_state, "_gh"):
            base = milestone.ensure(self.con, sub_a, "app")
        ms_ticket_gid = milestone.ms_gid(ms_gid, "app")
        ms_ticket_key = f"{result['key']}-app"
        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_name,branch,state,ws_status,raw_json) VALUES (?,?,?,?,?,?,?)",
            (ms_ticket_gid, "app", "app-ms", base, "active", "in-review", '{"secret":"raw"}'),
        ).lastrowid
        pr_url = "https://github.com/example/app/pull/77"
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,base,head_sha) VALUES (?,?,?,?,?,?,?,?,?)",
            (pr_url, rid, ms_ticket_gid, "app", "example/app", 77, "OPEN", "staging", "sha1"),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES (?,?,?,?,?)",
            (pr_url, ms_ticket_gid, "sha1", "approve", "looks good"),
        )
        # Also test a landed subtask whose relation was later cleared.
        sub_b = pipeline.find_ticket(self.con, result["subtasks"][1]["key"])
        sub_b_rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','finished','completed')",
            (sub_b["gid"],),
        ).lastrowid
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,base,merged_at) VALUES (?,?,?,?,?,?,?,?,?)",
            ("https://github.com/example/app/pull/78", sub_b_rid, sub_b["gid"], "app", "example/app", 78, "MERGED", base, "2026-12-01"),
        )
        self.con.execute("UPDATE tickets SET parent_gid=NULL,in_milestone=0,assigned=0 WHERE gid=?", (sub_b["gid"],))
        self.con.commit()

        shown = self._show(result["key"])
        self.assertEqual(len(shown["repos"]), 1)
        repo_entry = shown["repos"][0]
        self.assertEqual(repo_entry["repo"], "app")
        self.assertEqual(repo_entry["ticket"]["gid"], ms_ticket_gid)
        self.assertEqual(repo_entry["ticket"]["key"], ms_ticket_key)
        self.assertEqual(len(repo_entry["runs"]), 1)
        self.assertIsNone(repo_entry["runs"][0]["raw_json"])
        self.assertEqual([p["number"] for p in repo_entry["prs"]], [77])
        self.assertEqual([r["verdict"] for r in repo_entry["reviews"]], ["approve"])
        self.assertEqual({s["gid"] for s in shown["subtasks"]}, {sub_a["gid"], sub_b["gid"]})

        # Direct lookup of -<repo> milestone ticket returns single-ticket shape.
        repo_shown = self._show(ms_ticket_key)
        self.assertEqual(repo_shown["ticket"]["gid"], ms_ticket_gid)
        self.assertIsNone(repo_shown["runs"][0]["raw_json"])
        self.assertNotIn("milestone", repo_shown)

        # Unknown Notion key still fails with ticket not found.
        with self.assertRaisesRegex(SystemExit, "ticket not found"):
            self._show("NT-00000000000000000000000000000999")

    def test_milestone_discovery_ignores_assignee_and_status_filters(self):
        self.use_task_db()
        # Same-DB project with project scope (contains_property) + separate-DB peer.
        self.fixture.props["코드"] = {"id": "code-id", "type": "rich_text", "rich_text": {}}
        for row in self.fixture.pages[TEAM_DB]:
            row["properties"]["코드"] = {"type": "rich_text", "rich_text": [{"plain_text": "TP-1"}]}
        self.cfg.update(contains_property="code-id", contains_text="TP-")
        self.save_project()

        # Change milestone assignee to MEMBER and status to 진행 중, then 완료 -> still discovered!
        self.parent["properties"]["개발 담당"]["people"] = [{"id": MEMBER}]
        self.parent["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            cli.main(["sync"])
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        ms_gid = milestone.ms_gid(self.parent_gid, "app")

        for status_id, status_name, title in (("doing-id", "진행 중", "진행 마일스톤"), ("done-id", "완료", "완료 마일스톤")):
            self.parent["properties"]["상태"]["status"] = {"id": status_id, "name": status_name}
            self.parent["properties"]["제목"]["title"] = [{"plain_text": title}]
            cli.main(["sync"])
            snap = records.meta_get(self.con, notion_tickets.SYNC_STATE, {})
            tracked = snap["milestones"]["example"][self.parent_gid]
            self.assertEqual((tracked["name"], tracked["section"], tracked["direct"]), (title, status_name, False))
            self.assertEqual(self.ticket(ms_gid)["parent_name"], title)
            self.assertEqual(self.ticket(self.gid)["parent_name"], title)
            self.assertIsNone(self.ticket(self.parent_gid))

        # Out-of-scope same-DB milestone (or one whose parent is unshared 404) is skipped without failing sync.
        self.fixture.props["상위 항목"] = {"id": "parent-rel", "type": "relation", "relation": {"data_source_id": TEAM_DB}}
        saved_ms_prop = self.cfg.pop("milestone_property")
        self.cfg["parent_property"] = "parent-rel"
        self.save_project()
        self.parent["properties"]["상위 항목"] = relation(uid(9999))  # missing/unshared parent -> 404
        self.parent["properties"]["코드"] = {"type": "rich_text", "rich_text": [{"plain_text": "OTHER-1"}]}
        self.child["properties"]["출시"] = relation()
        self.con.execute("UPDATE tickets SET completed=1 WHERE gid=?", (ms_gid,))
        self.con.commit()
        cli.main(["sync"])
        snap = records.meta_get(self.con, notion_tickets.SYNC_STATE, {})
        self.assertNotIn(self.parent_gid, snap["milestones"]["example"])
        self.assertIsNone(self.ticket(self.parent_gid))
        self.parent["properties"].pop("상위 항목", None)
        self.cfg.pop("parent_property", None)
        self.cfg["milestone_property"] = saved_ms_prop

        # Separate milestone DB (DOCS_DB) discovers milestones without a discriminator tag.
        self.fixture.props["출시"]["relation"]["data_source_id"] = DOCS_DB
        sep_cfg = {
            "connection_id": self.cfg["connection_id"],
            "data_source_id": TEAM_DB,
            "people_property": "people-id",
            "tag_property": "tag-id",
            "status_property": "status-id",
            "status_option": "todo-id",
            "milestone_data_source_id": DOCS_DB,
            "milestone_property": "ms-rel",
        }
        self.save_project("sep", sep_cfg)
        cli.main(["sync"])
        snap = records.meta_get(self.con, notion_tickets.SYNC_STATE, {})
        self.assertIn("notion:" + uid(301), snap["milestones"]["sep"])
        self.assertIn("notion:" + uid(302), snap["milestones"]["sep"])

    def test_direct_reread_and_deleted_or_archived_milestone_cleanup(self):
        self.use_task_db()
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        # Remove milestone tag so discovery query omits self.parent, while ms:notion:* ticket remains -> direct re-read!
        self.parent["properties"]["유형"]["select"] = None
        self.parent["properties"]["제목"]["title"] = [{"plain_text": "직접 재조회 마일스톤"}]
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        snap = records.meta_get(self.con, notion_tickets.SYNC_STATE, {})
        self.assertTrue(snap["milestones"]["example"][self.parent_gid]["direct"])
        self.assertEqual(self.ticket(ms_gid)["parent_name"], "직접 재조회 마일스톤")
        self.assertEqual(self.ticket(ms_gid)["assigned"], 1)

        # Transient HTTP 503 on direct re-read must NOT close the ms: ticket.
        orig_respond = self.fixture.respond

        def transient_503(method, path, headers, body):
            if method == "GET" and path == f"/pages/{self.parent['id']}":
                return 503, {}
            return orig_respond(method, path, headers, body)

        with mock.patch.object(self.fixture, "respond", side_effect=transient_503):
            cli.main(["sync"])
        self.assertEqual(self.ticket(ms_gid)["assigned"], 1)

        # Model an orphan ms:notion:* ticket with an active run and stage='in_progress' when its parent is deleted (404).
        run_id = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_name,state,ws_status) VALUES (?,'app','ms-wt','active','in-progress')",
            (ms_gid,),
        ).lastrowid
        self.con.execute("UPDATE tickets SET stage='in_progress' WHERE gid=?", (ms_gid,))
        self.con.commit()
        self.fixture.pages[TEAM_DB].remove(self.parent)
        cli.main(["sync"])
        self.assertEqual(milestone.reopen(self.con, log=lambda *_: None), 0)
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.tick(log=lambda *_: None)

        row = self.ticket(ms_gid)
        self.assertEqual((row["assigned"], row["completed"], row["stage"]), (0, 0, "closed"))
        self.assertIsNotNone(row["done_at"])
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (run_id,)).fetchone()["state"], "abandoned")
        kinds = {r["kind"] for r in self.con.execute("SELECT kind FROM events WHERE ticket_gid=?", (ms_gid,)).fetchall()}
        self.assertTrue({"abandoned", "milestone", "stage"} <= kinds)
        report = doctor.check_all(self.con, check_worktrees=False)
        self.assertFalse([f for f in report.findings if f.ticket_gid == ms_gid])

        # Also verify archived / in_trash cleanup on a second milestone.
        other_ms_page = self.fixture.pages[DOCS_DB][0]
        other_parent_gid = "notion:" + other_ms_page["id"]
        self.fixture.props["출시"]["relation"]["data_source_id"] = DOCS_DB
        self.cfg.update(milestone_data_source_id=DOCS_DB)
        self.cfg.pop("milestone_kind_property", None)
        self.cfg.pop("milestone_kind_option", None)
        self.save_project()
        self.child["properties"]["출시"] = relation(other_ms_page["id"])
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        other_ms_gid = milestone.ms_gid(other_parent_gid, "app")
        other_ms_page["archived"] = True
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        self.assertEqual((self.ticket(other_ms_gid)["assigned"], self.ticket(other_ms_gid)["stage"]), (0, "closed"))

    def test_deleted_milestone_protected_while_open_or_untracked_merged_pr_exists(self):
        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, self.ticket(self.gid), "app")
        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,'app','active','in-review')", (ms_gid,)
        ).lastrowid
        pr_url = "https://github.com/example/app/pull/888"
        self.con.execute("UPDATE tickets SET ms_done_at='2026-12-01' WHERE gid=?", (ms_gid,))
        self.con.execute(
            "INSERT INTO prs(url,number,run_id,ticket_gid,repo,state,base,merged_at) VALUES (?,?,?,?,?,'OPEN','staging',NULL)",
            (pr_url, 888, rid, ms_gid, "app"),
        )
        self.con.commit()

        # Delete parent page while PR is OPEN -> ms: ticket stays assigned=1, active run kept.
        self.fixture.pages[DOCS_DB].remove(self.parent)
        self.child["properties"]["출시"] = relation()
        cli.main(["sync"])
        self.assertEqual((self.ticket(ms_gid)["assigned"], self.ticket(ms_gid)["stage"]), (1, "pr_open"))
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (rid,)).fetchone()["state"], "active")

        # Merged PR without prod_at/release_id still protects it.
        self.con.execute("UPDATE prs SET state='MERGED', merged_at='2026-12-01' WHERE url=?", (pr_url,))
        self.con.commit()
        cli.main(["sync"])
        self.assertEqual((self.ticket(ms_gid)["assigned"], self.ticket(ms_gid)["stage"]), (1, "staged"))

        # Once closed without merge, next sync closes the ms: ticket and abandons the active run.
        self.con.execute("UPDATE prs SET state='CLOSED', merged_at=NULL WHERE url=?", (pr_url,))
        self.con.commit()
        cli.main(["sync"])
        self.assertEqual((self.ticket(ms_gid)["assigned"], self.ticket(ms_gid)["stage"]), (0, "closed"))
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (rid,)).fetchone()["state"], "abandoned")

    def test_milestone_all_subtasks_filters_and_same_db_exclusions(self):
        from test_notion import page as notion_page

        # Separate DB: include teammate's untagged / in-progress subtask, unassigned subtask,
        # exclude done (stage_statuses.done) and archived subtasks, and do not flag tp-tracked child.
        teammate_active = self.fixture.pages[TEAM_DB][1]  # 사용 설명: people=[MEMBER], tags=[문서], status=할 일
        teammate_active["properties"]["출시"] = relation(self.parent["id"])
        teammate_active["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}
        teammate_done = self.fixture.pages[TEAM_DB][2]  # 배포 완료: people=[MEMBER], tags=[tp], status=완료
        teammate_done["properties"]["출시"] = relation(self.parent["id"])
        unassigned_active = notion_page(190, "미배정 작업", [], [], "할 일")
        unassigned_active["properties"]["출시"] = relation(self.parent["id"])
        archived_active = notion_page(191, "아카이브 작업", [MEMBER], ["문서"], "할 일")
        archived_active["properties"]["출시"] = relation(self.parent["id"])
        archived_active["archived"] = True
        self.fixture.pages[TEAM_DB].extend([unassigned_active, archived_active])

        cli.main(["sync"])
        all_subs = notion_tickets.milestone_subtasks(self.con, self.parent_gid, project_id="example")
        self.assertEqual(
            {s["gid"] for s in all_subs},
            {self.gid, f"notion:{teammate_active['id']}", f"notion:{teammate_done['id']}", f"notion:{unassigned_active['id']}"},
        )
        ext = notion_tickets.external_unfinished_milestone_subtasks(self.con, self.parent_gid, project_id="example")
        self.assertEqual(ext["count"], 2)
        by_gid = {item["gid"]: item for item in ext["items"]}
        self.assertNotIn(self.gid, by_gid)
        self.assertNotIn(f"notion:{teammate_done['id']}", by_gid)
        self.assertNotIn(f"notion:{archived_active['id']}", by_gid)
        self.assertEqual(by_gid[f"notion:{teammate_active['id']}"]["assignees"], ["서준"])
        self.assertEqual(by_gid[f"notion:{teammate_active['id']}"]["status"], "진행 중")
        self.assertEqual(by_gid[f"notion:{unassigned_active['id']}"]["assignees"], [])
        self.assertIn("다른 담당자 작업 2개 진행 중", ext["warning"])
        self.assertIn("사용 설명 (서준 · 진행 중)", ext["warning"])
        self.assertIn("미배정 작업 (담당자 없음 · 할 일)", ext["warning"])

        # Same DB: exclude milestone-tagged rows even if they link to another milestone row.
        self.use_task_db()
        other_ms_row = notion_page(192, "동일 DB 하위 마일스톤 행", [MEMBER], ["문서"], "할 일")
        other_ms_row["properties"]["유형"] = {"type": "select", "select": {"id": "milestone-id", "name": "마일스톤"}}
        other_ms_row["properties"]["출시"] = relation(self.parent["id"])
        self.fixture.pages[TEAM_DB].append(other_ms_row)
        teammate_active["properties"]["출시"] = relation(self.parent["id"])
        unassigned_active["properties"]["출시"] = relation(self.parent["id"])
        same_db_subs = notion_tickets.milestone_subtasks(self.con, self.parent_gid, project_id="example")
        self.assertNotIn(f"notion:{other_ms_row['id']}", {s["gid"] for s in same_db_subs})
        self.assertIn(f"notion:{teammate_active['id']}", {s["gid"] for s in same_db_subs})

    def test_milestone_done_warns_and_confirms_for_other_subtasks(self):
        teammate = self.fixture.pages[TEAM_DB][1]  # 사용 설명: MEMBER, tag 문서, status 할 일
        teammate["properties"]["출시"] = relation(self.parent["id"])
        teammate["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}

        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", branch)
        pipeline.restage(self.con)
        self.con.commit()
        ms_gid = milestone.ms_gid(self.parent_gid, "app")

        # 1. Dashboard API warns (409) without force, then succeeds with force=True.
        status, body, _ = self.call("/api/milestone-done", {"parent": self.parent_gid})
        self.assertEqual(status, 409)
        self.assertEqual(body["code"], "other_subtasks_in_progress")
        self.assertEqual(body["count"], 1)
        self.assertIn("다른 담당자 작업 1개 진행 중", body["error"])
        self.assertEqual(body["other_subtasks"][0]["title"], "사용 설명")
        self.assertEqual(body["other_subtasks"][0]["assignees"], ["서준"])
        self.assertEqual(body["other_subtasks"][0]["status"], "진행 중")
        self.assertIsNone(self.ticket(ms_gid)["ms_done_at"])

        self.post("/api/milestone-done", {"parent": self.parent_gid, "force": True})
        self.assertIsNotNone(self.ticket(ms_gid)["ms_done_at"])

        # 2. CLI warns without --force, then succeeds with --force.
        cli.main(["milestone-done", self.parent_gid, "--cancel"])
        self.assertIsNone(self.ticket(ms_gid)["ms_done_at"])

        with self.assertRaises(SystemExit) as ctx:
            cli.main(["milestone-done", self.parent_gid])
        msg = str(ctx.exception)
        self.assertIn("다른 담당자 작업 1개 진행 중", msg)
        self.assertIn("사용 설명", msg)
        self.assertIn("서준", msg)
        self.assertIn("--force", msg)
        self.assertIsNone(self.ticket(ms_gid)["ms_done_at"])

        cli.main(["milestone-done", self.parent_gid, "--force"])
        self.assertIsNotNone(self.ticket(ms_gid)["ms_done_at"])

        # 3. Once teammate's subtask is done, both API and CLI succeed without force/warning.
        cli.main(["milestone-done", self.parent_gid, "--cancel"])
        teammate["properties"]["상태"]["status"] = {"id": "done-id", "name": "완료"}

        self.post("/api/milestone-done", {"parent": self.parent_gid})
        self.assertIsNotNone(self.ticket(ms_gid)["ms_done_at"])

        cli.main(["milestone-done", self.parent_gid, "--cancel"])
        cli.main(["milestone-done", self.parent_gid])
        self.assertIsNotNone(self.ticket(ms_gid)["ms_done_at"])

    def test_notion_stages_flush_protects_milestone_done_when_other_subtasks_unfinished(self):
        teammate = self.fixture.pages[TEAM_DB][1]  # 사용 설명: MEMBER, tag 문서
        teammate["properties"]["출시"] = relation(self.parent["id"])
        teammate["properties"]["상태"]["status"] = {"id": "doing-id", "name": "진행 중"}

        cli.main(["sync"])
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            branch = milestone.ensure(self.con, self.ticket(self.gid), "app")
        self.merged_pr(self.gid, "app", branch)
        pipeline.restage(self.con)
        self.con.commit()
        ms_gid = milestone.ms_gid(self.parent_gid, "app")
        self.post("/api/milestone-done", {"parent": self.parent_gid, "force": True})

        # Ship my repo while teammate's subtask is still in progress: Notion milestone status stays untouched.
        self.ship(ms_gid, "app", self.merged_pr(ms_gid, "app", "staging"))
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "todo-id")
        self.assertIsNone(self.con.execute("SELECT 1 FROM notion_status_queue WHERE ticket_gid=?", (self.parent_gid,)).fetchone())
        skip_events = self.con.execute(
            "SELECT message FROM events WHERE kind='milestone' AND ticket_gid=? ORDER BY id DESC",
            (self.parent_gid,),
        ).fetchall()
        self.assertTrue(any("다른 담당자 작업 1개 진행 중" in r["message"] and "건너뛰었어요" in r["message"] for r in skip_events))
        skip_alerts = self.con.execute(
            "SELECT kind, priority, title, body, href FROM notifications WHERE kind='ms_status_skipped' AND ticket_gid=?",
            (self.parent_gid,),
        ).fetchall()
        self.assertEqual(len(skip_alerts), 1)
        self.assertEqual(skip_alerts[0]["priority"], "info")
        self.assertIn("다른 담당자 작업 1개 진행 중", skip_alerts[0]["title"])
        self.assertIn("사용 설명 (서준 · 진행 중)", skip_alerts[0]["body"])
        self.assertEqual(skip_alerts[0]["href"], f"#milestones/{self.parent_gid}")

        # Once teammate's subtask is done, MILESTONE_DONE flush updates the Notion milestone status normally.
        teammate["properties"]["상태"]["status"] = {"id": "done-id", "name": "완료"}
        notion_stages.enqueue(self.con, self.ticket(ms_gid), notion_stages.MILESTONE_DONE)
        self.con.commit()
        notion_stages.flush(self.con)
        self.assertEqual(self.parent["properties"]["상태"]["status"]["id"], "done-id")
        self.assertEqual(
            self.con.execute("SELECT COUNT(*) FROM notifications WHERE kind='ms_status_skipped'").fetchone()[0],
            1,
        )
