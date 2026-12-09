"""TP-162 secret store: the keychain on macOS, ~/.config/ticket-pilot/secrets.json (mode 600) elsewhere. These test
the file store on every OS (core.KEYCHAIN off); the keychain path is covered by test_github / test_asana_connect.
Run: python3 -m unittest discover tests"""
import json
import multiprocessing
import os
import shutil
import stat
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import config_runtime
from ticket_pilot.integrations import asana
from ticket_pilot.integrations import github
from ticket_pilot import secrets


def _rotate_with_pending_delete(path, snapshot, deleting, deleted):
    write = secrets._secrets_write

    def hold(values):
        snapshot.set()  # the rotation has read its snapshot but has not replaced the file
        if not deleting.wait(10):
            raise RuntimeError("delete process did not start")
        deleted.wait(0.3)
        write(values)

    with mock.patch.object(secrets, "KEYCHAIN", False), mock.patch.object(secrets, "SECRETS_FILE", path), \
            mock.patch.object(secrets, "_secrets_write", hold):
        secrets.secret_set("notion", "account", "rotated")


class FileStoreTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.f = self.tmp / ".config" / "ticket-pilot" / "secrets.json"
        for p in (mock.patch.object(secrets, "KEYCHAIN", False), mock.patch.object(secrets, "SECRETS_FILE", self.f),
                  mock.patch.object(secrets.subprocess, "run", side_effect=AssertionError("no `security` off macOS"))):
            p.start()
            self.addCleanup(p.stop)

    def mode(self, p: Path) -> int:
        return stat.S_IMODE(p.stat().st_mode)

    def test_set_get_delete(self):
        self.assertIsNone(secrets.secret_get("ticket-pilot-github", "github"))  # no file yet
        secrets.secret_set("ticket-pilot-github", "github", "gho_abc123")
        secrets.secret_set("ticket-pilot-asana", "asana", "2/1/2:ff")
        self.assertEqual(secrets.secret_get("ticket-pilot-github", "github"), "gho_abc123")
        self.assertEqual(secrets.secret_get("ticket-pilot-asana"), "2/1/2:ff")  # any account (core.asana_token)
        self.assertIsNone(secrets.secret_get("ticket-pilot-github", "other"))
        self.assertEqual((self.mode(self.f), self.mode(self.f.parent)), (0o600, 0o700))
        secrets.secret_set("ticket-pilot-github", "github", "gho_new")  # replaces
        self.assertEqual(github.github_token(), "gho_new")
        secrets.secret_delete("ticket-pilot-github", "github")
        secrets.secret_delete("ticket-pilot-github", "github")  # missing is fine
        self.assertIsNone(github.github_token())
        self.assertEqual(json.loads(self.f.read_text()), {"ticket-pilot-asana": {"asana": "2/1/2:ff"}})
        self.assertEqual(self.mode(self.f), 0o600)

    def test_wide_permissions_are_refused(self):
        secrets.secret_set("s", "a", "tok")
        for mode in (0o644, 0o640, 0o604):
            self.f.chmod(mode)
            with self.assertRaisesRegex(RuntimeError, f"권한이 {mode:o}") as e:
                secrets.secret_get("s", "a")
            self.assertNotIn("tok", str(e.exception))
            with self.assertRaises(RuntimeError):
                secrets.secret_set("s", "a", "tok2")
        self.f.chmod(0o600)
        self.assertEqual(secrets.secret_get("s", "a"), "tok")

    def test_unreadable_store_only_blocks_token_users(self):
        secrets.secret_set("ticket-pilot-github", "github", "gho_x")
        self.f.chmod(0o644)
        env = github.gh_env({"PATH": "/bin"}, required=False)  # local git still runs, without a token
        self.assertNotIn("GH_TOKEN", env)
        with self.assertRaisesRegex(RuntimeError, "권한이 644"):
            github.gh_env({}, required=True)
        with mock.patch.object(config_runtime, "settings", return_value={"asana_keychain_service": "s"}), \
                mock.patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(asana.AsanaError, "권한이 644"):
                asana.asana_token()

    def test_atomic_write_keeps_old_file_on_failure(self):
        secrets.secret_set("s", "a", "old")
        with mock.patch.object(secrets.os, "replace", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                secrets.secret_set("s", "a", "new")
        self.assertEqual(secrets.secret_get("s", "a"), "old")
        self.assertEqual(sorted(os.listdir(self.f.parent)), ["secrets.json", "secrets.json.lock"])

    def test_rotation_and_delete_from_different_processes(self):
        secrets.secret_set("dashboard", "account", "old")
        ctx = multiprocessing.get_context("spawn")
        snapshot, deleting, deleted = ctx.Event(), ctx.Event(), ctx.Event()
        worker = ctx.Process(target=_rotate_with_pending_delete, args=(self.f, snapshot, deleting, deleted))
        worker.start()
        try:
            self.assertTrue(snapshot.wait(10))
            deleting.set()
            secrets.secret_delete("dashboard", "account")
            deleted.set()
            worker.join(10)
            self.assertEqual(worker.exitcode, 0)
        finally:
            if worker.is_alive():
                worker.terminate()
                worker.join()
        self.assertEqual(json.loads(self.f.read_text()), {"notion": {"account": "rotated"}})

    def test_folder_is_tightened(self):
        self.f.parent.mkdir(parents=True, mode=0o755)
        self.f.parent.chmod(0o755)
        secrets.secret_set("s", "a", "v")
        self.assertEqual(self.mode(self.f.parent), 0o700)

    def test_bad_values_are_refused(self):
        for bad in ("", "a b", "x\nadd-generic-password", None):
            with self.assertRaisesRegex(RuntimeError, "형식"):
                secrets.secret_set("s", "a", bad)
        self.assertFalse(self.f.exists())

    def test_asana_token_hint_off_macos(self):
        with mock.patch.dict(os.environ, {}, clear=False), mock.patch.object(config_runtime, "settings",
                                                                             return_value={"asana_keychain_service": "svc"}):
            os.environ.pop("ASANA_PAT", None)
            with self.assertRaisesRegex(asana.AsanaError, "ASANA_PAT") as e:
                asana.asana_token()
            self.assertNotIn("security", str(e.exception))
            secrets.secret_set("svc", "asana", "2/1/2:ab")
            self.assertEqual(asana.asana_token(), "2/1/2:ab")


if __name__ == "__main__":
    unittest.main()
