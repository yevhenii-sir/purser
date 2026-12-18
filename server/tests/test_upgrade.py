"""upgrade.py walks a database through every release after its own, in order, and stops safely."""
import http.client
import os
import sys
import unittest
import urllib.parse
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

import releases  # noqa: E402
import stdb  # noqa: E402
import upgrade  # noqa: E402

BASE = "https://stdb.example.com"
AUTO = {"AutoMigrate": {"migrate_plan": "(plan)", "break_clients": False, "token": "t"}}


class FakeServer:
    """A database that runs whatever release was published last (the wasm bytes are the tag)."""

    def __init__(self, build, tags, plans=None, bad_downloads=()):
        self.build = build
        self.tags = tags
        self.plans = plans or {}
        self.bad_downloads = bad_downloads if isinstance(bad_downloads, dict) else set(bad_downloads)
        self.published = []
        self.urls = []
        self.backups = []
        self.build_checks = 0
        self.out = []
        self.repos = []

    def database_build(self, base, db):
        self.build_checks += 1
        return {"version": self.build.lstrip("v"), "build": self.build}

    def download(self, tag, dest_dir, repo=releases.REPO):
        self.repos.append(repo)
        if tag in self.bad_downloads:
            raise self.bad_downloads[tag] if isinstance(self.bad_downloads, dict) else ValueError("sha256 mismatch")
        os.makedirs(dest_dir, exist_ok=True)
        path = os.path.join(dest_dir, "purser.wasm")
        with open(path, "wb") as f:
            f.write(tag.encode())
        return path

    def plan(self, base, db, tok, wasm):
        return self.plans.get(wasm.decode(), AUTO)

    def request(self, method, url, tok, body=None, content_type="text/plain", timeout=60):
        assert method == "PUT", method
        self.urls.append(url)
        self.published.append(body.decode())
        self.build = body.decode()
        return '{"Success":{}}'

    def backup(self, base, db, directory):
        self.backups.append((directory, list(self.published)))
        return True

    def run(self, target=None, **kw):
        with mock.patch.object(releases, "database_build", self.database_build), \
                mock.patch.object(releases, "published", lambda repo=releases.REPO: self.repos.append(repo) or list(self.tags)), \
                mock.patch.object(releases, "download", self.download), \
                mock.patch.object(upgrade.publish_check, "plan", self.plan), \
                mock.patch.object(stdb, "request", self.request), \
                mock.patch.object(upgrade, "take_backup", self.backup):
            return upgrade.run(BASE, "billing", "tok", target, out=self.out.append, **kw)

    @property
    def text(self):
        return "\n".join(self.out)


class Upgrade(unittest.TestCase):
    def test_a_dev_build_is_refused(self):
        s = FakeServer("dev", ["v0.15.0", "v0.16.0"])
        self.assertEqual(s.run(), 2)
        self.assertEqual(s.published, [])
        self.assertIn("tools/migration.py generate --db", s.text)

    def test_older_than_the_chain_is_refused(self):
        s = FakeServer("v0.14.0", ["v0.14.0", "v0.15.0", "v0.16.0"])
        with mock.patch.object(releases, "CHAIN_START", "0.15.0"):
            self.assertEqual(s.run(), 2)
        self.assertEqual(s.published, [])
        self.assertIn("--delete-data", s.text)
        self.assertIn("backup.py", s.text)

    def test_nothing_to_do_at_the_target(self):
        s = FakeServer("v0.18.0", ["v0.16.0", "v0.17.0", "v0.18.0"])
        self.assertEqual(s.run("v0.18.0"), 0)
        self.assertEqual(s.published, [])
        self.assertEqual(s.backups, [])

    def test_an_unknown_target_is_refused(self):
        s = FakeServer("v0.16.0", ["v0.16.0", "v0.17.0"])
        self.assertEqual(s.run("v0.17.5"), 2)
        self.assertEqual(s.published, [])

    def test_the_target_may_omit_the_v(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"])
        self.assertEqual(s.run("0.16.0"), 0)
        self.assertEqual(s.published, ["v0.16.0"])

    def test_a_build_that_is_not_a_version_is_refused_like_dev(self):
        s = FakeServer("fork-7", ["v0.15.0", "v0.16.0"])
        self.assertEqual(s.run(), 2)
        self.assertEqual(s.published, [])
        self.assertIn("not a release", s.text)

    def test_a_database_that_does_not_exist_is_refused(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])
        s.database_build = lambda base, db: (_ for _ in ()).throw(LookupError("no database billing"))
        self.assertEqual(s.run(), 2)
        self.assertIn("no database billing", s.text)

    def test_a_truncated_download_stops_the_chain(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"], bad_downloads={"v0.17.0": http.client.IncompleteRead(b"")})
        self.assertEqual(s.run(), 1)
        self.assertEqual(s.published, ["v0.16.0"])
        self.assertIn("is on v0.16.0", s.text)

    def test_releases_come_from_the_repository_asked_for(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])
        self.assertEqual(s.run(repo="someone/purser-fork"), 0)
        self.assertEqual(set(s.repos), {"someone/purser-fork"})

    def test_walks_the_chain_in_order(self):
        s = FakeServer("v0.15.0", ["v0.14.0", "v0.15.0", "v0.16.0", "v0.17.0"])
        self.assertEqual(s.run(), 0)
        self.assertEqual(s.published, ["v0.16.0", "v0.17.0"])
        self.assertEqual(len(s.backups), 1)
        self.assertEqual(s.backups[0][1], [], "the backup is taken before the first publish")
        self.assertIn("v0.15.0", s.backups[0][0])
        self.assertGreaterEqual(s.build_checks, 3, "the build is read before and after every step")
        self.assertIn("v0.17.0", s.out[-1])

    def test_stops_before_a_step_that_does_not_publish_in_place(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"], plans={"v0.17.0": {"ManualMigrate": {"reason": "x"}}})
        self.assertEqual(s.run(), 1)
        self.assertEqual(s.published, ["v0.16.0"])
        self.assertIn("is on v0.16.0", s.text)
        self.assertIn("x", s.text)

    def test_a_second_run_continues_where_the_first_stopped(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"], bad_downloads={"v0.17.0"})
        self.assertEqual(s.run(), 1)
        s.bad_downloads = set()
        self.assertEqual(s.run(), 0)
        self.assertEqual(s.published, ["v0.16.0", "v0.17.0"])

    def test_a_bad_download_stops_the_chain(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"], bad_downloads={"v0.17.0"})
        self.assertEqual(s.run(), 1)
        self.assertEqual(s.published, ["v0.16.0"])
        self.assertIn("is on v0.16.0", s.text)
        self.assertIn("sha256", s.text)

    def test_a_step_the_database_did_not_take_stops_the_chain(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"])
        real = s.request

        def stuck(*a, **kw):
            real(*a, **kw)
            s.build = "v0.15.0"  # the publish answered, but the database still runs the old module
            return "{}"
        s.request = stuck
        self.assertEqual(s.run(), 1)
        self.assertEqual(s.published, ["v0.16.0"])
        self.assertIn("is on v0.15.0", s.text)

    def test_a_publish_that_timed_out_reports_what_the_database_runs(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"])
        real = s.request

        def timed_out(*a, **kw):
            real(*a, **kw)  # the server went on and finished the update
            raise stdb.StdbError("PUT: timed out")
        s.request = timed_out
        self.assertEqual(s.run(), 1)
        self.assertIn("is on v0.16.0", s.text)
        self.assertNotIn("is on v0.15.0", s.text)

    def test_a_publish_error_with_no_healthz_says_the_state_is_unknown(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])

        def failed(*a, **kw):
            s.database_build = lambda base, db: (_ for _ in ()).throw(OSError("connection refused"))
            raise stdb.StdbError("PUT: timed out")
        s.request = failed
        self.assertEqual(s.run(), 1)
        self.assertIn("check /healthz", s.text)
        self.assertNotIn("whole and running", s.text)

    def test_dry_run_publishes_nothing(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0", "v0.17.0"])
        self.assertEqual(s.run(dry_run=True), 0)
        self.assertEqual(s.published, [])
        self.assertEqual(s.backups, [])
        self.assertIn("v0.16.0", s.text)
        self.assertIn("v0.17.0", s.text)

    def test_no_backup_skips_it(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])
        self.assertEqual(s.run(backup=False), 0)
        self.assertEqual(s.backups, [])

    def test_a_failed_backup_publishes_nothing(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])
        s.backup = lambda base, db, directory: False
        self.assertEqual(s.run(), 1)
        self.assertEqual(s.published, [])

    def test_break_clients_passes_the_token(self):
        plan = {"AutoMigrate": {"migrate_plan": "+ column", "break_clients": True, "token": "abc"}}
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"], plans={"v0.16.0": plan})
        self.assertEqual(s.run(), 0)
        query = urllib.parse.parse_qs(urllib.parse.urlsplit(s.urls[0]).query)
        self.assertEqual((query["policy"], query["token"]), (["BreakClients"], ["abc"]))
        self.assertTrue(s.urls[0].startswith(f"{BASE}/v1/database/billing"))

    def test_a_publish_without_break_clients_sends_no_policy(self):
        s = FakeServer("v0.15.0", ["v0.15.0", "v0.16.0"])
        self.assertEqual(s.run(), 0)
        self.assertNotIn("policy", s.urls[0])
        self.assertNotIn("clear", s.urls[0])


if __name__ == "__main__":
    unittest.main()
