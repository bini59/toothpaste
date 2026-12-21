"""Regression tests for Notion short key (<PREFIX>-<number>) issuance and legacy alias lookup."""
from __future__ import annotations

import io
import json
import unittest
from unittest import mock

from test_notion import DOCS_DB, OWNER, TEAM_DB, NotionDashboard, page, uid


def relation(*ids):
    return {"type": "relation", "relation": [{"id": i} for i in ids]}
from ticket_pilot import cli, milestone, milestone_state, notion_tickets, pipeline, ticket_write
from ticket_pilot.domain import (
    normalize_notion_key_prefix,
    notion_ticket_key,
    parse_notion_milestone_key,
    parse_notion_page_id,
    slug,
)
from ticket_pilot.storage.queries import find_ticket, find_ticket_row


class NotionKeyHelpersTest(unittest.TestCase):
    def test_normalize_prefix(self):
        self.assertEqual(normalize_notion_key_prefix("toothpaste"), "TOOTHPASTE")
        self.assertEqual(normalize_notion_key_prefix("my-app_01"), "MYAPP01")
        self.assertEqual(normalize_notion_key_prefix("한글-프로젝트"), "NT")
        self.assertEqual(normalize_notion_key_prefix(""), "NT")
        self.assertEqual(normalize_notion_key_prefix("a" * 30), "A" * 16)

    def test_parse_page_id_and_legacy_milestone_key(self):
        page_id = uid(42)
        legacy_key = notion_ticket_key(page_id)
        self.assertEqual(parse_notion_page_id(legacy_key), page_id)
        self.assertEqual(parse_notion_page_id(legacy_key.lower()), page_id)
        self.assertEqual(parse_notion_page_id(f"notion:{page_id}"), page_id)
        self.assertEqual(parse_notion_page_id(page_id), page_id)
        self.assertEqual(parse_notion_page_id(f"https://www.notion.so/Title-{page_id.replace('-', '')}"), page_id)
        self.assertIsNone(parse_notion_page_id("EXAMPLE-1"))
        self.assertIsNone(parse_notion_page_id("NT-invalid"))

        legacy_ms_key = f"{legacy_key}-29_Example_App"
        self.assertEqual(parse_notion_milestone_key(legacy_ms_key), (page_id, "29_Example_App"))
        self.assertIsNone(parse_notion_milestone_key("NT-12-app"))
        self.assertIsNone(parse_notion_milestone_key("EXAMPLE-1-app"))

    def test_slug_preserves_legacy_milestone_hash_and_short_keys(self):
        legacy_ms = f"{notion_ticket_key(uid(10))}-app"
        legacy_ms_other = f"{notion_ticket_key(uid(11))}-app"
        self.assertTrue(slug(legacy_ms).startswith("ms-app-"))
        self.assertNotEqual(slug(legacy_ms), slug(legacy_ms_other))
        self.assertEqual(slug("TOOTHPASTE-1-app"), "toothpaste-1-app")
        self.assertEqual(slug("EXAMPLE-12"), "example-12")


class NotionShortKeyIssuanceTest(NotionDashboard):
    def setUp(self):
        super().setUp()
        self.cfg = {
            "connection_id": self.seed_connection("team"),
            "data_source_id": TEAM_DB,
            "people_property": "people-id",
            "tag_property": "tag-id",
            "tag_option": "tp-id",
            "status_property": "status-id",
            "status_option": "todo-id",
        }
        self.save(self.cfg, "my-app")

    def _run_notion(self, *args):
        with mock.patch("sys.stdout", new_callable=io.StringIO) as out:
            cli.main(["notion", *args])
            return json.loads(out.getvalue())

    def test_sequence_issuance_idempotency_and_persistence(self):
        pipeline.sync()
        t1 = find_ticket(self.con, f"notion:{uid(101)}")
        t2 = find_ticket(self.con, f"notion:{uid(104)}")
        self.assertEqual((t1["key"], t2["key"]), ("MYAPP-1", "MYAPP-2"))

        # Re-syncing never changes issued numbers.
        pipeline.sync()
        self.assertEqual(find_ticket(self.con, f"notion:{uid(101)}")["key"], "MYAPP-1")
        self.assertEqual(find_ticket(self.con, f"notion:{uid(104)}")["key"], "MYAPP-2")

        # Even if a unique_id is added later or the ticket row is deleted and re-synced, the mapped key persists.
        self.fixture.pages[TEAM_DB][0]["properties"]["번호"] = {
            "id": "uid-col", "type": "unique_id", "unique_id": {"prefix": "NEW", "number": 99}
        }
        with self.con:
            self.con.execute("DELETE FROM tickets WHERE gid=?", (f"notion:{uid(101)}",))
        pipeline.sync()
        self.assertEqual(find_ticket(self.con, f"notion:{uid(101)}")["key"], "MYAPP-1")

        # A brand-new page gets the next sequence number.
        self.fixture.pages[TEAM_DB].append(page(500, "새 작업", [OWNER], ["tp"], "할 일"))
        pipeline.sync()
        self.assertEqual(find_ticket(self.con, f"notion:{uid(500)}")["key"], "MYAPP-3")

    def test_unique_id_priority_and_collision_fallback(self):
        # Seed an existing GitHub ticket holding APP-42 to force collision fallback.
        with self.con:
            self.con.execute(
                "INSERT INTO tickets(gid,key,name,assigned) VALUES('gh:example/app#42','APP-42','existing',1)"
            )
            self.con.execute(
                "INSERT INTO tickets(gid,key,name,assigned) VALUES('gh:example/app#1','MYAPP-1','existing-seq',1)"
            )
        # Page 0 has unique_id APP-42 (collides with GitHub) -> falls back to sequence skipping MYAPP-1 -> MYAPP-2.
        self.fixture.pages[TEAM_DB][0]["properties"]["번호"] = {
            "id": "uid-col", "type": "unique_id", "unique_id": {"prefix": "APP", "number": 42}
        }
        # Page 3 has unique_id with no prefix (number 7) -> uses normalized project prefix -> MYAPP-7.
        self.fixture.pages[TEAM_DB][3]["properties"]["번호"] = {
            "id": "uid-col", "type": "unique_id", "unique_id": {"prefix": None, "number": 7}
        }
        # Brand new page with non-colliding prefixed unique_id -> TP-17.
        p_new = page(501, "유니크 작업", [OWNER], ["tp"], "할 일")
        p_new["properties"]["번호"] = {
            "id": "uid-col", "type": "unique_id", "unique_id": {"prefix": "tp", "number": 17}
        }
        self.fixture.pages[TEAM_DB].append(p_new)

        pipeline.sync()
        self.assertEqual(find_ticket(self.con, f"notion:{uid(101)}")["key"], "MYAPP-2")
        self.assertEqual(find_ticket(self.con, f"notion:{uid(104)}")["key"], "MYAPP-7")
        self.assertEqual(find_ticket(self.con, f"notion:{uid(501)}")["key"], "TP-17")

        # Duplicate unique_id on another new page falls back to sequence without colliding.
        p_dup = page(502, "중복 유니크", [OWNER], ["tp"], "할 일")
        p_dup["properties"]["번호"] = {
            "id": "uid-col", "type": "unique_id", "unique_id": {"prefix": "TP", "number": 17}
        }
        self.fixture.pages[TEAM_DB].append(p_dup)
        pipeline.sync()
        self.assertEqual(find_ticket(self.con, f"notion:{uid(502)}")["key"], "MYAPP-3")

    def test_legacy_tickets_and_milestones_keep_existing_keys_and_aliases_work(self):
        legacy_gid = f"notion:{uid(101)}"
        legacy_key = notion_ticket_key(uid(101))
        ms_parent_gid = f"notion:{uid(301)}"
        legacy_ms_gid = milestone.ms_gid(ms_parent_gid, "app")
        legacy_ms_key = f"{notion_ticket_key(uid(301))}-app"
        with self.con:
            self.con.execute(
                """INSERT INTO tickets(gid,key,name,project_gid,assigned,has_tag)
                   VALUES(?,?,'legacy task','notion:my-app',1,1)""",
                (legacy_gid, legacy_key),
            )
            self.con.execute(
                """INSERT INTO tickets(gid,key,name,project_gid,parent_gid,assigned,has_tag,repo_override)
                   VALUES(?,?,'legacy ms','notion:my-app',?,1,1,'app')""",
                (legacy_ms_gid, legacy_ms_key, ms_parent_gid),
            )
        pipeline.sync()

        # Existing legacy NT-<uuid> ticket is NOT overwritten on re-sync.
        self.assertEqual(find_ticket(self.con, legacy_gid)["key"], legacy_key)
        self.assertEqual(find_ticket(self.con, legacy_key)["gid"], legacy_gid)
        # Newly synced ticket gets MYAPP-1 (legacy row did not consume sequence #1).
        new_t = find_ticket(self.con, f"notion:{uid(104)}")
        self.assertEqual(new_t["key"], "MYAPP-1")
        # Legacy milestone keeps its NT-<uuid>-app key and detail fallback.
        self.assertEqual(find_ticket(self.con, legacy_ms_key)["gid"], legacy_ms_gid)
        self.assertFalse(
            self.con.execute("SELECT 1 FROM notion_ticket_keys WHERE gid=?", (ms_parent_gid,)).fetchone()
        )
        # New ticket can be looked up by short key (case-insensitive), NT-<uuid>, notion:<uuid>, and URL.
        new_legacy = notion_ticket_key(uid(104))
        for ref in ("MYAPP-1", "myapp-1", new_legacy, new_legacy.lower(), f"notion:{uid(104)}",
                    f"https://www.notion.so/Page-{uid(104).replace('-', '')}"):
            with self.subTest(ref=ref):
                self.assertEqual(find_ticket(self.con, ref)["gid"], f"notion:{uid(104)}")
                self.assertEqual(ticket_write._resolve_gid(self.con, ref, "notion"), f"notion:{uid(104)}")

        # notion CLI commands accept both short key and legacy NT-<uuid> alias.
        self._run_notion("comment", "MYAPP-1", "short key comment")
        self._run_notion("comment", new_legacy, "legacy key comment")
        comments = [w[2]["parent"]["page_id"] for w in self.fixture.writes if w[1] == "/comments"]
        self.assertEqual(comments, [uid(104), uid(104)])

    def test_milestone_short_key_and_show_lookup(self):
        self.cfg["milestone_data_source_id"] = DOCS_DB
        self.cfg["milestone_property"] = "release-rel"
        self.fixture.props["출시"] = {
            "id": "release-rel", "type": "relation", "relation": {"data_source_id": DOCS_DB}
        }
        self.call("/api/config", {"updates": [
            {"scope": "repo.app", "value": {
                "path": str(self.root), "github": "example/app", "deploy": {
                    "modes": ["staging", "direct", "promote"], "staging": {"branch": "staging"},
                    "prod": {"branch": "main"},
                },
            }},
            {"scope": "project.my-app", "value": {
                "name": "my-app", "source": "notion", "notion": self.cfg,
                "repos": [{"repo": "app", "role": "app"}],
            }},
        ]})
        parent_id = uid(301)
        self.fixture.pages[TEAM_DB][0]["properties"]["출시"] = relation(parent_id)
        pipeline.sync()

        parent_key = notion_tickets.lookup_ticket_key(self.con, f"notion:{parent_id}")
        self.assertRegex(parent_key, r"^MYAPP-\d+$")
        with mock.patch.object(milestone_state, "_gh", return_value=mock.Mock(returncode=0)):
            milestone.ensure(self.con, find_ticket(self.con, f"notion:{uid(101)}"), "app")
        self.con.commit()

        ms_row = find_ticket(self.con, milestone.ms_gid(f"notion:{parent_id}", "app"))
        self.assertEqual(ms_row["key"], f"{parent_key}-app")
        # Legacy NT-<uuid>-app alias still resolves to the new milestone ticket.
        legacy_ms_key = f"{notion_ticket_key(parent_id)}-app"
        self.assertEqual(find_ticket_row(self.con, legacy_ms_key)["gid"], ms_row["gid"])
        self.assertEqual(
            ticket_write._resolve_gid(self.con, legacy_ms_key, "notion", for_milestone=True),
            f"notion:{parent_id}",
        )
        # When for_milestone=False, legacy milestone key stays untouched rather than becoming internal ms:notion:.
        self.assertEqual(
            ticket_write._resolve_gid(self.con, legacy_ms_key, "notion", for_milestone=False),
            legacy_ms_key,
        )
        # milestone_parent_gid checks notion_ticket_keys before the AS-<num> branch and resolves legacy ms keys.
        from ticket_pilot.cli_common import milestone_parent_gid

        self.assertEqual(milestone_parent_gid(self.con, legacy_ms_key), f"notion:{parent_id}")
        with self.con:
            self.con.execute(
                """INSERT INTO notion_ticket_keys(gid, project_id, key, created_at)
                   VALUES(?, 'as', 'AS-7', '2026-12-21T00:00:00Z')""",
                (f"notion:{uid(777)}",),
            )
        self.assertEqual(milestone_parent_gid(self.con, "AS-7"), f"notion:{uid(777)}")
        # tp show resolves milestone parent by both short key and legacy NT-<uuid>.
        for ref in (parent_key, notion_ticket_key(parent_id)):
            with mock.patch("sys.stdout", new_callable=io.StringIO) as out:
                cli.main(["show", ref])
                detail = json.loads(out.getvalue())
            self.assertEqual(detail["milestone"]["key"], parent_key)
            self.assertEqual(detail["repos"][0]["ticket"]["key"], f"{parent_key}-app")
