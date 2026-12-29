"""TP-49: settings live in SQLite. Defaults in code, a one-time import of the old JSON files, the same dict shapes
for settings()/repo_rules()/project_map()/repo_checks(), validation, history + backups, export/import round trip.
Run: python3 -m unittest discover tests"""
import copy
import json
import os
import shutil
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import (
    checks as K,
    config as G,
    config_schema,
    config_store,
    config_trials,
    config_validation,
    pipeline as P,
)
from ticket_pilot import config_runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema
from ticket_pilot.storage import migrations


def mem_db():
    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    con.executescript(schema.SCHEMA)
    storage_db._migrate(con)
    return con


def use_db(con):
    """Point every settings read/write at con; returns the started patches."""
    config_io.config_cache_clear()
    ps = [mock.patch.object(config_runtime, "_config_con", lambda: con), mock.patch.object(G, "db", lambda: con)]
    for p in ps:
        p.start()
    return ps


def legacy(tmp: Path):
    """A small settings.json + project_map.json in the pre-TP-49 shape."""
    (tmp / "shop").mkdir()
    (tmp / "site").mkdir()
    st = {"asana_workspace_gid": "1", "asana_tag": "orca", "asana_keychain_service": "ticket-pilot-asana",
          "max_active_runs": 2, "agent": "codex", "git_user": "alice", "dashboard_port": 3032,
          "review": {"max_rework_rounds": 4, "_comment": "c"}, "check": {"timeout_min": 7, "max_parallel": 1},
          "release": {"weekdays": [0, 2], "at": "10:00", "window_min": 120, "timezone": "Asia/Seoul",
                      "staging_branch": "staging", "main_branch": "main", "retarget_since": ""},
          "deploy": {"_comment": "rules", "deploy_timeout_min": 45, "repos": {
              "site": {"train": True, "merge": "merge", "modes": ["staging", "direct", "promote", "all"],
                       "staging": {"branch": "staging", "pipeline": "site-staging"},
                       "prod": {"branch": "main", "pipeline": "site-prod", "smoke": ["https://x.test/"]}},
              "shop": {"merge": "squash", "modes": ["direct"], "version": "npm-patch", "via": "main",
                       "prod": {"branch": "production", "workflow": "deploy.yml"}}}},
          "github_issues": {"shop": "ZS"}}
    pm = {"_comment": "map",
          "repos": {"shop": {"orca_repo_id": "z1", "path": str(tmp / "shop"), "github": "o/shop", "description": "Z",
                             "checks": [{"name": "typecheck", "cmd": "pnpm tsc"}, {"name": "s", "dir": "studio", "cmd": "t"}]},
                    "site": {"orca_repo_id": "n1", "path": str(tmp / "site"), "github": "o/site", "description": "N", "ci": True}},
          "projects": [{"asana_gid": "11", "name": "Web", "confidence": "high",
                        "repos": [{"repo": "site", "role": "fe", "default": True}, {"repo": "shop", "role": "be"}]}],
          "_hidden_comment": "hidden", "hidden_projects": {"99": "Old"}}
    (tmp / "settings.json").write_text(json.dumps(st))
    (tmp / "project_map.json").write_text(json.dumps(pm))
    return st, pm


def old_repo_rules(st):
    """core.repo_rules() before TP-49 (read from settings.json), to compare shapes."""
    out = {}
    for n, r in st.get("deploy", {}).get("repos", {}).items():
        r = dict(r)
        r.setdefault("staging", None)
        r.setdefault("via", None)
        r.setdefault("merge", "merge")
        r.setdefault("modes", ["direct"])
        r.setdefault("train", False)
        r["target"] = r["via"] or r["prod"]["branch"]
        out[n] = r
    return out


# settings added after the pre-TP-49 files (local runner, milestones): an imported file without them reads the code defaults
RUNNER_KEYS = ("asana_enabled", "worktree_root", "clone_root", "branch_prefix", "agent_max_min", "agent_max_tool_calls",
               "agent_max_tokens", "stall", "milestone_tag", "agent_asana_write",
               "owner_name", "instance_name", "cors_origins", "lan_share", "theme", "agents", "agent_fallback", "agent_instructions", "update", "skills", "garden",
               "notifications", "chat")


def tp91(pm):
    """The legacy project_map with the ids/sources TP-91 gives its projects."""
    return {**pm, "projects": [{"id": "web", "source": "asana", **p} for p in pm["projects"]]}


def with_runner_defaults(st):
    out = {**{k: config_io.DEFAULT_SETTINGS[k] for k in RUNNER_KEYS}, **st}
    out["review"] = {**config_io.DEFAULT_SETTINGS["review"], **(st.get("review") or {})}
    return out


class ConfigTest(unittest.TestCase):
    def setUp(self):
        self.con = mem_db()
        self.tmp = Path(tempfile.mkdtemp())
        self.p = use_db(self.con) + [mock.patch.object(G, "backup_dir", lambda: self.tmp / "backups")]
        for p in self.p[2:]:
            p.start()

    def tearDown(self):
        for p in self.p:
            p.stop()
        config_io.config_cache_clear()
        self.con.close()
        shutil.rmtree(self.tmp, ignore_errors=True)

    def import_json(self):
        return migrations.import_legacy_json(self.con, self.tmp, config_io.write_config, G.backup)

    def imported(self):
        st, pm = legacy(self.tmp)
        self.assertTrue(self.import_json())
        return st, pm

    # TP-121: the default worktree / clone roots moved under ~/tp-work; an install from before keeps what it used
    def test_new_db_uses_tp_work_roots(self):
        self.assertFalse(migrations.pin_legacy_roots(self.con, config_io.config_cache_clear))
        self.assertEqual(G.get("global.worktree_root"), "~/tp-work/worktrees")
        self.assertEqual(G.get("global.clone_root"), "~/tp-work/repos")
        # still a new install after its first settings are saved: the mark stops a later pin
        self.con.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings','agent','\"claude\"',0)")
        self.assertFalse(migrations.pin_legacy_roots(self.con, config_io.config_cache_clear))
        config_io.config_cache_clear()
        self.assertEqual(G.get("global.worktree_root"), "~/tp-work/worktrees")

    # TP-184: new installs use the tp / tp-milestone tags; an install from before keeps orca / orca-milestone
    def test_default_tags(self):
        self.assertFalse(migrations.pin_legacy_tags(self.con, config_io.config_cache_clear))  # new DB
        self.assertEqual((G.get("global.asana_tag"), G.get("global.milestone_tag")), ("tp", "tp-milestone"))

    def test_existing_db_keeps_its_tags(self):
        self.con.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings','asana_tag','\"mine\"',0)")
        self.assertTrue(migrations.pin_legacy_tags(self.con, config_io.config_cache_clear))  # stored tag stays; the unstored milestone tag keeps the old default
        self.assertEqual((G.get("global.asana_tag"), G.get("global.milestone_tag")), ("mine", "orca-milestone"))
        self.assertFalse(migrations.pin_legacy_tags(self.con, config_io.config_cache_clear))

    # TOOTHPASTE-356: new installs use 43032; existing DBs without a stored dashboard_port keep 3032
    def test_default_port_and_legacy_pin(self):
        self.assertFalse(migrations.pin_legacy_port(self.con, config_io.config_cache_clear))  # new DB
        self.assertEqual(G.get("global.dashboard_port"), 43032)
        # existing DB in use without a stored dashboard_port keeps 3032
        con2 = mem_db()
        con2.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings','agent','\"codex\"',0)")
        with mock.patch.object(config_runtime, "_config_con", lambda: con2), mock.patch.object(G, "db", lambda: con2):
            config_io.config_cache_clear()
            self.assertTrue(migrations.pin_legacy_port(con2, config_io.config_cache_clear))
            self.assertEqual(G.get("global.dashboard_port"), 3032)
            self.assertFalse(migrations.pin_legacy_port(con2, config_io.config_cache_clear))
        # existing DB that already stored a custom port keeps its stored value
        con3 = mem_db()
        con3.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings','dashboard_port','4500',0)")
        with mock.patch.object(config_runtime, "_config_con", lambda: con3), mock.patch.object(G, "db", lambda: con3):
            config_io.config_cache_clear()
            self.assertFalse(migrations.pin_legacy_port(con3, config_io.config_cache_clear))
            self.assertEqual(G.get("global.dashboard_port"), 4500)

    def test_cors_origins_and_instance_name_validation(self):
        self.imported()
        G.set_path("global.instance_name", "My Mac Mini")
        G.set_path("global.cors_origins", ["https://app.example.com/", "https://other.example.com:8443"])
        self.assertEqual(G.get("global.instance_name"), "My Mac Mini")
        self.assertEqual(G.get("global.cors_origins"), ["https://app.example.com/", "https://other.example.com:8443"])
        for bad in (["*"], ["https://app.example.com/path"], ["ftp://app.example.com"], ["https://a.example", "https://a.example/"]):
            with self.assertRaises(G.ConfigError):
                G.set_path("global.cors_origins", bad)
        with self.assertRaises(G.ConfigError):
            G.set_path("global.instance_name", "x" * 81)

    def test_existing_db_keeps_stored_roots(self):
        for i, (k, v) in enumerate({"worktree_root": "~/ticket-pilot/worktrees", "clone_root": "~/somewhere"}.items()):
            self.con.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings',?,?,?)", (k, json.dumps(v), i))
        self.assertFalse(migrations.pin_legacy_roots(self.con, config_io.config_cache_clear))
        self.assertEqual(G.get("global.worktree_root"), "~/ticket-pilot/worktrees")
        self.assertEqual(G.get("global.clone_root"), "~/somewhere")

    def test_existing_db_without_stored_roots_keeps_old_defaults(self):
        self.imported()  # the legacy files have neither key: this install has been using the old code defaults
        self.assertTrue(migrations.pin_legacy_roots(self.con, config_io.config_cache_clear))
        self.assertEqual(G.get("global.worktree_root"), "~/ticket-pilot/worktrees")
        self.assertEqual(G.get("global.clone_root"), "~/Desktop/07_Project")
        self.assertFalse(migrations.pin_legacy_roots(self.con, config_io.config_cache_clear))

    def history(self):
        return [dict(r) for r in self.con.execute("SELECT scope,key,old,new,actor FROM settings_history ORDER BY id")]

    # ------------------------------------------------------------ defaults and import
    def test_defaults_without_db_values_or_files(self):
        self.assertFalse(self.import_json())
        st = config_runtime.settings()
        self.assertEqual(st["max_active_runs"], 3)
        self.assertEqual(st["review"]["max_rework_rounds"], 3)
        self.assertEqual(st["review"]["max_parallel"], 2)
        self.assertEqual((st["check"]["timeout_min"], st["check"]["max_parallel"]), (10, 2))
        self.assertEqual(st["dashboard_port"], 43032)
        self.assertEqual(config_runtime.repo_rules(), {})
        self.assertEqual(config_runtime.project_map(), {"repos": {}, "projects": [], "hidden_projects": {}})
        self.assertIsNone(K.repo_checks("shop"))
        self.assertEqual(K.conf(), {"timeout_min": 10.0, "max_parallel": 2})
        self.assertEqual(P.max_rework_rounds(), 3)

    def test_import_once_then_json_is_not_read(self):
        st, pm = self.imported()
        self.assertEqual(G.export(), {"settings": with_runner_defaults(st), "project_map": tp91(pm)})
        self.assertEqual(self.con.execute("SELECT count(*) c FROM events WHERE kind='config'").fetchone()["c"], 1)
        self.assertEqual(len(list((self.tmp / "backups").glob("config-*.json"))), 1)
        (self.tmp / "settings.json").write_text(json.dumps({**st, "max_active_runs": 9}))
        self.assertFalse(self.import_json())
        config_io.config_cache_clear()
        self.assertEqual(config_runtime.settings()["max_active_runs"], 2)

    def test_missing_files_are_imported_once_they_appear(self):
        self.assertFalse(self.import_json())  # e.g. the deploy restored them a moment later
        self.imported()
        self.assertEqual(config_runtime.settings()["max_active_runs"], 2)

    def test_same_shapes_as_the_json_files(self):
        st, pm = self.imported()
        self.assertEqual(config_runtime.settings(), with_runner_defaults(st))
        self.assertEqual(config_runtime.repo_rules(), old_repo_rules(st))
        self.assertEqual(list(config_runtime.repo_rules()), ["site", "shop"])  # deploy order = train order
        self.assertEqual(config_runtime.repo_rules("shop")["target"], "main")
        self.assertEqual(config_runtime.train_repos(), ["site"])
        self.assertEqual(config_runtime.feature_base("site"), "staging")
        self.assertEqual(config_runtime.project_map(), tp91(pm))
        self.assertEqual(K.repo_checks("shop"), {"ci": False, "checks": pm["repos"]["shop"]["checks"]})
        self.assertEqual(K.repo_checks("site"), {"ci": True, "checks": []})
        self.assertIsNone(K.repo_checks("other"))
        self.assertEqual(K.conf(), {"timeout_min": 7.0, "max_parallel": 1})
        storage_db.load_map(self.con)
        self.assertEqual({r["name"] for r in self.con.execute("SELECT name FROM repos")}, {"shop", "site"})

    def test_partial_settings_fill_in_code_defaults(self):
        config_io.write_config(self.con, {"settings": {"max_active_runs": 5, "check": {"timeout_min": 3}}, "project_map": {}})
        st = config_runtime.settings()
        self.assertEqual((st["max_active_runs"], st["check"]["timeout_min"], st["check"]["max_parallel"]), (5, 3, 2))
        self.assertEqual(st["review"]["max_rework_rounds"], 3)
        self.assertEqual(st["review"]["max_parallel"], 2)

    # ------------------------------------------------------------ validation
    def test_invalid_values_are_not_saved(self):
        self.imported()
        before = G.export()
        bad = [("global.max_active_runs", 0, "1~10"), ("global.max_active_runs", True, "1~10"),
               ("global.agent", "gpt", "agent"), ("global.release.at", "25:00", "HH:MM"),
               ("global.release.timezone", "Mars/Base", "시간대"), ("global.github_issues.ghost", "GH", "레포 목록"),
               ("repo.shop.deploy.modes", ["direct", "yolo"], "yolo"), ("repo.shop.deploy.modes", [], "modes"),
               ("repo.site.deploy.staging.branch", "", "staging.branch"), ("repo.shop.deploy.prod.workflow", " ", "workflow"),
               ("repo.shop.deploy.merge", "rebase", "merge"),
               ("repo.shop.checks", [{"name": "x"}], "cmd"), ("repo.shop.checks", [{"cmd": "x"}], "name"),
               ("repo.shop.checks", [{"name": "a", "cmd": "b", "dir": "../up"}], "dir"),
               ("repo.shop.checks", [{"name": "a", "cmd": "b", "env": "x"}], "모르는 키"),
               ("repo.shop.ci", True, "같이 쓸 수 없어요"), ("repo.shop.path", str(self.tmp / "gone"), "폴더가 없어요"),
               ("repo.shop.review.max_rework_rounds", 50, "0~20"),
               ("global.review.max_parallel", 0, "1~8"),
               ("global.review.max_parallel", 9, "1~8"),
               ("global.review.max_parallel", True, "1~8"),
               ("global.review.max_parallel", "2", "1~8"),
               ("repo.site.depends_on", "shop", "목록"), ("repo.site.depends_on", ["ghost"], "레포 목록"),
               ("repo.site.depends_on", ["site"], "자기 자신"), ("repo.site.depends_on", ["shop", "shop"], "두 번"),
               ("global.update.check_min", 9, "10~10080"), ("global.update.auto", "yes", "true 또는 false"),
               ("global.skills", ["pstack"], "객체"), ("global.skills.bundled", "pstack", "목록"),
               ("global.skills.bundled", ["pstack", "pstack"], "두 번"),
               ("global.skills.bundled", ["unknown-pack"], "알 수 없는 번들 팩"),
               ("global.notifications", "urgent", "객체"),
               ("global.notifications", {"push_min_priority": "urgent", "extra": 1}, "push_min_priority만"),
               ("global.notifications.push_min_priority", "critical", "urgent, action, info"),
               ("repo.shop.deploy.prod.release", False, "true만"),
               ("repo.shop.deploy.staging", None, None)]  # shop has no staging: removing nothing is no change
        for path, val, why in bad:
            with self.subTest(path=path, val=val):
                if why is None:
                    self.assertEqual(G.set_path(path, val), [])
                    continue
                with self.assertRaises(G.ConfigError) as cm:
                    G.set_path(path, val)
                self.assertTrue(any(why in e for e in cm.exception.errors), cm.exception.errors)
        self.assertEqual(G.export(), before)
        self.assertEqual(self.history(), [])
        # a repo whose own checks are switched off may still read CI
        G.set_path("repo.shop.checks", [{"name": "typecheck", "cmd": "pnpm tsc", "off": True, "reason": "base fails"}])
        G.set_path("repo.shop.ci", True)
        self.assertEqual(K.repo_checks("shop"), {"ci": True, "checks": []})
        G.set_path("global.update.check_min", 10)  # TP-186: the shortest interval
        self.assertEqual(config_runtime.settings()["update"], {"auto": False, "check_min": 10})
        G.set_path("global.skills.bundled", [])
        self.assertEqual(config_runtime.settings()["skills"], {"bundled": []})
        G.set_path("global.skills.bundled", ["pstack"])
        self.assertEqual(config_runtime.settings()["skills"], {"bundled": ["pstack"]})
        G.set_path("global.review.max_parallel", 3)
        self.assertEqual(config_runtime.settings()["review"]["max_parallel"], 3)
        G.set_path("global.review.max_parallel", 1)
        self.assertEqual(config_runtime.settings()["review"]["max_parallel"], 1)

    def test_depends_on_reaches_diff_queue(self):
        from ticket_pilot import diffs as F
        self.imported()
        G.set_path("repo.site.depends_on", ["shop"])
        G.set_path("repo.site.agent_instructions", "site 검사 지침")
        self.assertEqual(G.get("repo.site")["depends_on"], ["shop"])
        con = config_runtime._config_con()
        con.execute("""INSERT INTO staging_diffs(repo, github, prod_branch, staging_branch, staging_head, ahead, verdict)
                       VALUES ('site','o/site','main','staging','abc',2,'ready'), ('shop','o/shop','production','main','d',1,'ready')""")
        queue = {d["repo"]: d for d in F.diff_queue(con)}
        self.assertEqual(queue["site"]["depends_on"], [{"repo": "shop", "github": "o/shop", "prod_branch": "production"}])
        self.assertEqual(queue["shop"]["depends_on"], [])
        self.assertEqual(queue["site"]["repo_instructions"], "site 검사 지침")
        self.assertIsNone(queue["shop"]["repo_instructions"])
        self.assertEqual(G.get("global.github_issues"), {"shop": "ZS"})
        G.set_path("global.github_issues", {})
        G.set_path("repo.shop", None)  # deleting a repo drops it from the others' depends_on
        self.assertIsNone(G.get("repo.site")["depends_on"])

    def test_agent_instructions_are_validated_and_saved_at_each_scope(self):
        self.imported()
        self.assertEqual(G.get("global.agent_instructions"), "")
        self.assertIsNone(G.get("repo.site.agent_instructions"))
        G.set_path("global.agent_instructions", "전역 지침\n둘째 줄")
        G.set_path("repo.site.agent_instructions", "site 지침")
        for path in ("global.agent_instructions", "repo.site.agent_instructions"):
            with self.subTest(path=path), self.assertRaises(G.ConfigError):
                G.set_path(path, {"work": "wrong shape"})
        exported = G.export()
        self.assertEqual(exported["settings"]["agent_instructions"], "전역 지침\n둘째 줄")
        self.assertEqual(exported["project_map"]["repos"]["site"]["agent_instructions"], "site 지침")
        self.assertIsNone(G.get("repo.shop.agent_instructions"))

    def test_dashboard_cannot_change_restart_values(self):
        self.imported()
        g = G.get("global")
        with self.assertRaises(G.ConfigError):
            G.update("global", {**g, "dashboard_port": 4000}, actor="dashboard")
        self.assertEqual(G.update("global", {**g, "max_active_runs": 5}, actor="dashboard")[0]["key"], "max_active_runs")

    # ------------------------------------------------------------ history, backups, next read
    def test_change_is_recorded_backed_up_and_read_next(self):
        self.imported()
        self.assertEqual(config_runtime.settings()["max_active_runs"], 2)
        ch = G.set_path("repo.shop.deploy.prod.branch", "release", actor="cli")
        self.assertEqual(ch, [{"scope": "shop", "key": "deploy.prod.branch", "old": "production", "new": "release"}])
        self.assertEqual(config_runtime.repo_rules("shop")["prod"]["branch"], "release")
        G.update("global", {"max_active_runs": 6}, actor="dashboard")
        self.assertEqual(config_runtime.settings()["max_active_runs"], 6)
        h = self.history()
        self.assertEqual([(x["actor"], x["scope"], x["key"], json.loads(x["old"]), json.loads(x["new"])) for x in h],
                         [("cli", "shop", "deploy.prod.branch", "production", "release"),
                          ("dashboard", "global", "max_active_runs", 2, 6)])
        self.assertEqual([x["key"] for x in G.history("shop")], ["deploy.prod.branch"])
        backups = sorted((self.tmp / "backups").glob("config-*.json"))
        self.assertEqual(len(backups), 3)  # import + two changes
        self.assertEqual(json.loads(backups[-1].read_text()), G.export())

    def test_backups_keep_the_newest(self):
        self.imported()
        with mock.patch.object(G, "BACKUP_KEEP", 3):
            for n in range(1, 7):
                G.set_path("global.max_active_runs", n)
        files = sorted((self.tmp / "backups").glob("config-*.json"))
        self.assertEqual(len(files), 3)
        self.assertEqual(json.loads(files[-1].read_text())["settings"]["max_active_runs"], 6)

    def test_create_refuses_an_existing_repo(self):
        # 프로젝트 추가 wizard (TP-87): a new repo under a taken name must not replace that repo's settings
        self.imported()
        (self.tmp / "new").mkdir()
        with self.assertRaisesRegex(G.ConfigError, "이미 있는 레포"):
            G.update("repo.shop", {"path": str(self.tmp / "new"), "github": "o/x"}, actor="dashboard", dry_run=True, create=True)
        ch = G.update("repo.fresh", {"path": str(self.tmp / "new"), "github": "o/x"}, actor="dashboard", create=True)
        self.assertIn("github", {c["key"] for c in ch})

    def test_dry_run_saves_nothing(self):
        self.imported()
        ch = G.set_path("global.check.max_parallel", 3, dry_run=True)
        self.assertEqual(ch, [{"scope": "global", "key": "check.max_parallel", "old": 1, "new": 3}])
        self.assertEqual(config_runtime.settings()["check"]["max_parallel"], 1)
        self.assertEqual(self.history(), [])

    # ------------------------------------------------------------ export / import
    def test_export_import_round_trip(self):
        self.imported()
        G.set_path("repo.shop.review.max_rework_rounds", 1)
        f = self.tmp / "export.json"
        G.export(str(f))
        saved = json.loads(f.read_text())
        G.set_path("global.max_active_runs", 7)
        with self.assertRaises(G.ConfigError):
            G.set_path("repo.shop", None)  # still listed in github_issues
        G.set_path("repo.site", None)
        self.assertNotIn("site", config_runtime.repo_rules())
        ch = G.import_file(str(f))
        self.assertTrue(any(c["key"] == "max_active_runs" and c["new"] == 2 for c in ch))
        self.assertEqual(G.export(), saved)
        self.assertEqual(G.import_file(str(f)), [])  # importing the same values again changes nothing
        self.assertEqual(self.history()[-1]["actor"], "import")
        bad = copy.deepcopy(saved)
        bad["settings"]["deploy"]["repos"]["shop"]["modes"] = ["nope"]
        f.write_text(json.dumps(bad))
        with self.assertRaises(G.ConfigError):
            G.import_file(str(f))
        self.assertEqual(G.export(), saved)

    # ------------------------------------------------------------ repo scope details
    def test_links_and_review_override(self):
        self.imported()
        v = G.get("repo.shop")
        v["links"] = [{"asana_gid": "11", "role": "be", "default": True}, {"asana_gid": "12", "project": "New", "role": "app"}]
        G.update("repo.shop", v, actor="dashboard")
        ps = {p["asana_gid"]: p for p in config_runtime.project_map()["projects"]}
        self.assertEqual(ps["11"]["repos"], [{"repo": "site", "role": "fe"}, {"repo": "shop", "role": "be", "default": True}])
        self.assertEqual(ps["12"], {"id": "new", "source": "asana", "asana_gid": "12", "name": "New",
                                    "repos": [{"repo": "shop", "role": "app"}]})
        self.assertEqual({(r["project_id"], r["project_gid"], r["repo"], r["is_default"])
                          for r in self.con.execute("SELECT * FROM project_map")},
                         {("web", "11", "site", 0), ("web", "11", "shop", 1), ("new", "12", "shop", 0)})  # derived table
        v["links"] = [{"project_id": "web", "role": "be"}]  # by tp project id; dropping "new" unlinks shop there
        G.update("repo.shop", v, actor="dashboard")
        ps = {p["id"]: p for p in config_runtime.project_map()["projects"]}
        site = G.get("repo.site")  # a new link does not take the default from a project that has one (the wizard)
        site["links"] = [{"project_id": "new", "role": "fe", "default": True}]
        G.update("repo.site", site, actor="dashboard")
        self.assertEqual(next(p for p in config_runtime.project_map()["projects"] if p["id"] == "new")["repos"],
                         [{"repo": "site", "role": "fe", "default": True}])  # "new" had no default: it applies
        self.assertEqual((ps["web"]["repos"][1], ps["new"]["repos"]), ({"repo": "shop", "role": "be"}, []))
        self.assertEqual(P.max_rework_rounds("shop"), 4)
        G.set_path("repo.shop.review.max_rework_rounds", 1)
        self.assertEqual((P.max_rework_rounds("shop"), P.max_rework_rounds("site")), (1, 4))
        G.set_path("repo.shop.review.max_rework_rounds", None)
        self.assertEqual(P.max_rework_rounds("shop"), 4)


    # ------------------------------------------------------------ TP-91 projects
    def test_project_without_asana_and_two_repos(self):
        self.imported()
        G.update("project.tools", {"name": "Tools", "source": "none",
                                   "repos": [{"repo": "shop", "role": "be", "default": True}, {"repo": "site", "role": "fe"}]},
                 actor="dashboard", create=True)
        p = next(p for p in config_runtime.project_map()["projects"] if p["id"] == "tools")
        self.assertEqual((p["source"], p.get("asana_gid"), [r["repo"] for r in p["repos"]]), ("none", None, ["shop", "site"]))
        self.assertEqual({(r["project_gid"], r["repo"]) for r in self.con.execute("SELECT * FROM project_map WHERE project_id='tools'")},
                         {(None, "shop"), (None, "site")})
        self.assertEqual(self.history()[-1]["scope"], "project:tools")
        with self.assertRaises(G.ConfigError):  # create refuses an existing id
            G.update("project.tools", {"name": "X", "source": "none"}, actor="dashboard", create=True)
        for value, msg in (({"name": "A", "source": "asana"}, "gid"), ({"name": "A", "source": "none", "asana_gid": "5"}, "source asana"),
                           ({"name": "A", "source": "jira"}, "source"), ({"name": "A", "source": "asana", "asana_gid": "11"}, "같은 Asana")):
            with self.assertRaises(G.ConfigError) as e:
                G.update("project.other", value, actor="dashboard")
            self.assertIn(msg, str(e.exception))
        for bad in ("Bad_ID", migrations.UNSORTED):
            with self.assertRaises(G.ConfigError):
                G.update(f"project.{bad}", {"name": "A", "source": "none"}, actor="dashboard")

    def test_wizard_creates_repos_and_project_in_one_change(self):
        """TP-93: two new repos + a project with no source, saved together; a bad item saves nothing."""
        self.imported()
        for n in ("a1", "b1"):
            (self.tmp / n).mkdir()
        items = [{"scope": "repo.a1", "value": {"path": str(self.tmp / "a1"), "github": "o/a1", "links": []}, "create": True},
                 {"scope": "repo.b1", "value": {"path": str(self.tmp / "b1"), "github": "o/b1", "links": []}, "create": True},
                 {"scope": "project.duo", "create": True, "value": {"name": "Duo", "source": "none", "asana_gid": None,
                  "repos": [{"repo": "a1", "role": "fe"}, {"repo": "b1", "role": "be", "default": True}]}}]
        before = G.export()
        self.assertTrue(G.update_many(items, actor="dashboard", dry_run=True))
        self.assertEqual(G.export(), before)  # dry run writes nothing
        with self.assertRaises(G.ConfigError):  # project lists a repo that is not created: whole batch refused
            G.update_many(items[:1] + items[2:], actor="dashboard")
        self.assertEqual(G.export(), before)
        G.update_many(items, actor="dashboard")
        p = next(p for p in config_runtime.project_map()["projects"] if p["id"] == "duo")
        self.assertEqual((p["source"], p["repos"]), ("none", [{"repo": "a1", "role": "fe"}, {"repo": "b1", "role": "be", "default": True}]))
        self.assertEqual({"a1", "b1"} <= set(config_runtime.project_map()["repos"]), True)
        with self.assertRaises(G.ConfigError):  # create still refuses an existing repo
            G.update_many(items[:1], actor="dashboard")

    def test_new_shape_round_trip_and_old_export_gets_the_same_ids(self):
        st, pm = self.imported()
        G.update("project.tools", {"name": "Tools", "source": "github", "repos": [{"repo": "shop", "role": "be"}]},
                 actor="dashboard", create=True)
        saved = G.export()
        f = self.tmp / "export.json"
        f.write_text(json.dumps(saved))
        G.update("project.tools", None, actor="dashboard")
        G.import_file(str(f))
        self.assertEqual(G.export(), saved)
        f.write_text(json.dumps({"settings": st, "project_map": pm}))  # a pre-TP-91 export
        G.import_file(str(f))
        self.assertEqual(G.export()["project_map"]["projects"], tp91(pm)["projects"])

    def test_migration_from_asana_keyed_tables(self):
        con = sqlite3.connect(":memory:")
        con.row_factory = sqlite3.Row
        con.executescript("""
          CREATE TABLE config_projects (asana_gid TEXT PRIMARY KEY, pos INTEGER, name TEXT, extra TEXT);
          CREATE TABLE config_project_repos (asana_gid TEXT, repo TEXT, pos INTEGER, role TEXT, is_default INTEGER,
                                             PRIMARY KEY (asana_gid, repo));
          CREATE TABLE project_map (project_gid TEXT, project_name TEXT, repo TEXT, role TEXT, is_default INTEGER,
                                    confidence TEXT, note TEXT, PRIMARY KEY (project_gid, repo));
          CREATE TABLE chat_conversations (id TEXT PRIMARY KEY, repo TEXT, title TEXT, session TEXT, tool TEXT,
                                           created_at TEXT, updated_at TEXT);
          INSERT INTO config_projects VALUES ('11','0','Main Site','{"confidence": "high"}'),
                                             ('12','1','글로벌 웹','{}'), ('13','2','Main Site','{}');
          INSERT INTO config_project_repos VALUES ('11','site',0,'fe',1), ('11','shop',1,'be',0), ('12','shop',0,'be',1);
          INSERT INTO chat_conversations(id,repo) VALUES ('c1','shop'), ('c2','site'), ('c3','tp');
        """)
        con.executescript(schema.SCHEMA)
        with mock.patch.object(config_io, "read_config", side_effect=RuntimeError("boom")), self.assertRaises(RuntimeError):
            storage_db._migrate(con)  # a failure halfway keeps the old tables, the next start migrates again
        self.assertEqual(con.execute("SELECT count(*) FROM config_project_repos WHERE asana_gid IS NOT NULL").fetchone()[0], 3)
        storage_db._migrate(con)
        self.assertEqual([tuple(r) for r in con.execute("SELECT id,name,source,asana_gid,extra FROM config_projects ORDER BY pos")],
                         [("main-site", "Main Site", "asana", "11", '{"confidence": "high"}'),
                          ("asana-12", "글로벌 웹", "asana", "12", "{}"), ("main-site-2", "Main Site", "asana", "13", "{}")])
        self.assertEqual({tuple(r) for r in con.execute("SELECT project_id,repo,role,is_default FROM config_project_repos")},
                         {("main-site", "site", "fe", 1), ("main-site", "shop", "be", 0), ("asana-12", "shop", "be", 1)})
        self.assertEqual(dict(con.execute("SELECT id, project_id FROM chat_conversations").fetchall()),
                         {"c1": "main-site", "c2": "main-site", "c3": migrations.UNSORTED})
        self.assertIn("project_id", {r["name"] for r in con.execute("PRAGMA table_info(project_map)")})
        storage_db._migrate(con)  # runs once
        self.assertEqual(con.execute("SELECT count(*) FROM config_projects").fetchone()[0], 3)

    def test_split_modules_preserve_facade_api(self):
        self.assertIs(G.ConfigError, config_schema.ConfigError)
        self.assertIs(G._models_cache, config_schema._models_cache)
        self.assertIs(G._models_lock, config_schema._models_lock)
        self.assertIs(G.DEFAULT_SETTINGS, config_io.DEFAULT_SETTINGS)
        self.assertIs(G.DEFAULT_MAP, config_io.DEFAULT_MAP)
        self.assertIs(G.PROJECT_SOURCES, config_io.PROJECT_SOURCES)
        self.assertEqual(G.UNSORTED, migrations.UNSORTED)
        self.assertIs(G.MODES, config_schema.MODES)
        self.assertIs(G.REPO_INFO, config_schema.REPO_INFO)
        self.assertEqual(G.BACKUP_KEEP, config_schema.BACKUP_KEEP)

        # Standalone module helpers behave identically to the facade.
        self.assertEqual(config_store._read_doc('{"max_active_runs": 4}'), {"settings": {"max_active_runs": 4}})
        self.assertEqual(config_store._read_doc('{"repos": {}, "projects": []}'),
                         {"project_map": {"repos": {}, "projects": []}})
        base_doc = config_io.effective_config(None)
        self.assertEqual(config_validation.validate(base_doc), [])
        changed_doc = config_io.effective_config({"settings": {"max_active_runs": 4}})
        self.assertEqual(config_store.changes(base_doc, changed_doc),
                         [{"scope": "global", "key": "max_active_runs", "old": 3, "new": 4}])
        self.assertFalse(config_trials._alive(None))

        # Facade forwards patchable hooks on ticket_pilot.config.
        self.imported()
        with mock.patch.object(G, "codex_models", return_value=[{"id": "gpt-test", "name": "GPT", "efforts": ["high"], "default_effort": "high"}]):
            models = G.agent_models()
            self.assertEqual(models["codex"][0]["id"], "gpt-test")
            with mock.patch.object(G.shutil, "which", return_value=None):
                state = G.agent_models_state()
                self.assertEqual(state["agent_models"]["codex"][0]["id"], "gpt-test")
        wf_dir = self.tmp / "shop" / ".github" / "workflows"
        wf_dir.mkdir(parents=True)
        (wf_dir / "z-deploy.yaml").write_text("name: deploy\n")
        (wf_dir / "a-ci.yml").write_text("name: ci\n")
        (wf_dir / "README.md").write_text("ignore\n")
        (wf_dir / "nested.yml").mkdir()
        with mock.patch.object(G, "base_ref", return_value="origin/custom") as base_mock:
            info = G.repo_info("shop")
            self.assertEqual(info["base_ref"], "origin/custom")
            self.assertEqual(info["workflows"], ["a-ci.yml", "z-deploy.yaml"])
            base_mock.assert_called_once_with("shop")
        self.assertEqual(G.repo_info("site")["workflows"], [])
        api = G.api_state()
        self.assertEqual(Path(api["backups"]["dir"]).resolve(), (self.tmp / "backups").resolve())
        self.assertEqual(api["backups"]["count"], 1)
        self.assertEqual(api["notification_priorities"], ["urgent", "action", "info"])

        # global.notifications.push_min_priority defaults to "action" and accepts urgent | action | info
        self.assertEqual(G.get("global.notifications"), {"push_min_priority": "action"})
        for level in ("urgent", "info", "action"):
            G.set_path("global.notifications.push_min_priority", level)
            self.assertEqual(G.get("global.notifications.push_min_priority"), level)

    def test_agent_runaway_guardrail_settings_validation(self):
        self.assertEqual(G.get("global.agent_max_tool_calls"), 300)
        self.assertEqual(G.get("global.agent_max_tokens"), 40_000_000)

        for key, valid_vals, bad_vals in (
            ("global.agent_max_tool_calls", (0, 1, 500, 10_000), (-1, 10_001, True, "300", 1.5)),
            ("global.agent_max_tokens", (0, 1_000_000, 1_000_000_000), (-1, 1_000_000_001, False, "100", 1.5)),
        ):
            for val in valid_vals:
                G.set_path(key, val)
                self.assertEqual(G.get(key), val)
            for bad in bad_vals:
                with self.assertRaises(G.ConfigError) as ctx:
                    G.set_path(key, bad)
                self.assertTrue(any(key in e for e in ctx.exception.errors), ctx.exception.errors)

    def test_stall_settings_validation(self):
        self.assertEqual(
            G.get("global.stall"),
            {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4},
        )
        G.set_path("global.stall.enabled", False)
        self.assertFalse(G.get("global.stall.enabled"))
        G.set_path("global.stall.enabled", True)
        self.assertTrue(G.get("global.stall.enabled"))

        for key, valid_vals, bad_vals in (
            ("global.stall.idle_min", (0, 1, 10, 1440), (-1, 1441, True, "10", 1.5)),
            ("global.stall.tool_min", (0, 1, 8, 1440), (-1, 1441, False, "8", 2.5)),
            ("global.stall.repeat_count", (0, 2, 4, 100), (-1, 101, True, "4", 1.5)),
        ):
            for val in valid_vals:
                G.set_path(key, val)
                self.assertEqual(G.get(key), val)
            for bad in bad_vals:
                with self.assertRaises(G.ConfigError) as ctx:
                    G.set_path(key, bad)
                self.assertTrue(any(key in e for e in ctx.exception.errors), ctx.exception.errors)

        with self.assertRaises(G.ConfigError):
            G.set_path("global.stall", {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4, "extra": 1})


class ClaudeModelsCatalogTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="tp-claude-cat-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.addCleanup(G.clear_models_cache)
        G.clear_models_cache()

    def _write_catalog(self, config_dir: Path, name: str, payload: object) -> Path:
        cat_dir = config_dir / "cache" / "model-catalog"
        cat_dir.mkdir(parents=True, exist_ok=True)
        path = cat_dir / name
        path.write_text(payload if isinstance(payload, str) else json.dumps(payload), encoding="utf-8")
        return path

    def test_reads_latest_catalog_orders_main_aliases_overflow_and_respects_env(self):
        cfg_dir = self.tmp / "claude-a"
        # Older valid file
        self._write_catalog(
            cfg_dir,
            "old-cc.json",
            {
                "fetchedAt": 1000,
                "catalog": {"config": {"models": [
                    {"id": "claude-opus-5-0", "name": "Opus 5.0", "section": "main",
                     "runtime": {"family": "opus", "effort_levels": ["low", "high"], "default_effort": "high"}},
                ]}},
            },
        )
        # Newer badges file (must be ignored)
        self._write_catalog(
            cfg_dir,
            "zzz-cc.badges.json",
            {
                "fetchedAt": 99999,
                "catalog": {"config": {"models": [
                    {"id": "should-ignore", "name": "Ignore", "section": "main"},
                ]}},
            },
        )
        # Newer corrupt file (must be skipped in favor of latest valid file)
        self._write_catalog(cfg_dir, "corrupt-cc.json", "{not json")
        # Non-finite fetchedAt must not outrank valid numeric timestamps
        self._write_catalog(
            cfg_dir,
            "inf-cc.json",
            {
                "fetchedAt": "Infinity",
                "catalog": {"config": {"models": [
                    {"id": "claude-opus-inf", "name": "Opus Inf", "section": "main"},
                ]}},
            },
        )
        # Latest valid file
        self._write_catalog(
            cfg_dir,
            "latest-cc.json",
            {
                "fetchedAt": 5000,
                "catalog": {
                    "config": {
                        "models": [
                            {"id": "claude-opus-4-6", "name": "Opus 4.6", "section": "overflow",
                             "runtime": {"family": "opus", "effort_levels": ["low", "medium", "high", "max"], "default_effort": "high"}},
                            {"id": "claude-opus-5-5", "name": "Opus 5.5", "section": "main",
                             "runtime": {"family": "opus", "effort_levels": ["low", "medium", "high", "xhigh", "max"], "default_effort": "medium"}},
                            {"id": "claude-fable-5-2", "name": "Fable 5.2", "section": "main",
                             "runtime": {"family": "fable", "effort_levels": ["low", "medium", "high", "xhigh", "max"], "default_effort": "medium"}},
                            {"id": "claude-sonnet-5-5", "name": "Sonnet 5.5", "section": "main",
                             "runtime": {"family": "sonnet", "effort_levels": ["low", "medium", "high", "xhigh", "max"], "default_effort": "medium"}},
                            {"id": "claude-haiku-4-5-20251001", "name": "Haiku 4.5", "section": "overflow",
                             "runtime": {"family": "haiku"}},
                            {"id": "claude-haiku-5-5", "name": "Haiku 5.5", "section": "main",
                             "runtime": {"family": "haiku", "effort_levels": ["low", "medium", "high"], "default_effort": "invalid"}},
                        ],
                        "provider_alias_targets": {
                            "opus": {"default": "claude-opus-5-5"},
                            "fable": {"default": "claude-fable-5-2"},
                        },
                    }
                },
            },
        )
        with mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": str(cfg_dir)}):
            models = G.claude_models()
            ids = [m["id"] for m in models]
            self.assertEqual(ids, [
                "claude-opus-5-5", "claude-fable-5-2", "claude-sonnet-5-5", "claude-haiku-5-5",
                "opus", "sonnet", "fable", "haiku",
                "claude-opus-4-6", "claude-haiku-4-5-20251001",
            ])
            by_id = {m["id"]: m for m in models}
            self.assertEqual(by_id["claude-opus-5-5"]["name"], "Opus 5.5")
            self.assertEqual(by_id["claude-opus-5-5"]["default_effort"], "medium")
            self.assertEqual(by_id["claude-haiku-5-5"]["default_effort"], None)
            self.assertEqual(by_id["claude-haiku-5-5"]["efforts"], ["low", "medium", "high"])
            self.assertEqual(by_id["claude-haiku-4-5-20251001"]["efforts"], list(G.AGENT_EFFORTS["claude"]))
            self.assertEqual(by_id["claude-haiku-4-5-20251001"]["default_effort"], None)
            self.assertEqual(by_id["claude-opus-4-6"]["efforts"], ["low", "medium", "high", "max"])
            # Alias labels come from provider_alias_targets or runtime.family fallback.
            self.assertEqual(by_id["opus"]["name"], "Opus (최신 · 5.5)")
            self.assertEqual(by_id["fable"]["name"], "Fable (최신 · 5.2)")
            self.assertEqual(by_id["sonnet"]["name"], "Sonnet (최신 · 5.5)")
            self.assertEqual(by_id["haiku"]["name"], "Haiku (최신 · 5.5)")
            self.assertEqual(by_id["haiku"]["efforts"], ["low", "medium", "high"])

            # agent_models() wires claude_models() and config validation accepts both versioned IDs and aliases.
            with mock.patch.object(G, "codex_models", return_value=[]):
                am = G.agent_models()
                self.assertEqual(am["claude"][0]["id"], "claude-opus-5-5")
                self.assertEqual(G._agent_conf_errors("global.agents.work", {"tool": "claude", "model": "opus", "effort": "high"}, "claude"), [])
                self.assertEqual(G._agent_conf_errors("global.agents.work", {"tool": "claude", "model": "claude-opus-4-6", "effort": "max"}, "claude"), [])
                self.assertTrue(G._agent_conf_errors("global.agents.work", {"tool": "claude", "model": "claude-opus-4-6", "effort": "xhigh"}, "claude"))

        # Switching CLAUDE_CONFIG_DIR to an empty dir invalidates cache and falls back to CLAUDE_MODELS.
        empty_dir = self.tmp / "claude-empty"
        with mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": str(empty_dir)}):
            fallback = G.claude_models()
            self.assertEqual([m["id"] for m in fallback], [m["id"] for m in G.CLAUDE_MODELS])
            self.assertEqual([m["name"] for m in fallback], [m["name"] for m in G.CLAUDE_MODELS])
            self.assertTrue(all(m["efforts"] == list(G.AGENT_EFFORTS["claude"]) for m in fallback))

    def test_falls_back_when_catalog_missing_or_corrupt(self):
        cfg_dir = self.tmp / "claude-bad"
        self._write_catalog(cfg_dir, "bad-cc.json", "{broken")
        self._write_catalog(cfg_dir, "empty-cc.json", {"fetchedAt": 10, "catalog": {"config": {"models": []}}})
        with mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": str(cfg_dir)}):
            models = G.claude_models(refresh=True)
            self.assertEqual([m["id"] for m in models], [m["id"] for m in G.CLAUDE_MODELS])
            self.assertTrue(all(m["default_effort"] is None for m in models))

    def test_cache_ttl_and_refresh(self):
        cfg_dir = self.tmp / "claude-cache"
        cat_path = self._write_catalog(
            cfg_dir,
            "a-cc.json",
            {"fetchedAt": 1, "catalog": {"config": {"models": [
                {"id": "claude-opus-5-4", "name": "Opus 5.4", "section": "main", "runtime": {"family": "opus"}},
            ]}}},
        )
        with mock.patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": str(cfg_dir)}):
            self.assertEqual(G.claude_models()[0]["id"], "claude-opus-5-4")
            cat_path.write_text(json.dumps({
                "fetchedAt": 2,
                "catalog": {"config": {"models": [
                    {"id": "claude-opus-5-5", "name": "Opus 5.5", "section": "main", "runtime": {"family": "opus"}},
                ]}},
            }), encoding="utf-8")
            # Cached hit still returns 5.4
            self.assertEqual(G.claude_models()[0]["id"], "claude-opus-5-4")
            # refresh=True reloads 5.5
            self.assertEqual(G.claude_models(refresh=True)[0]["id"], "claude-opus-5-5")


if __name__ == "__main__":
    unittest.main()

