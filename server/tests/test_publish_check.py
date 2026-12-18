"""publish_check.py turns the server's migration plan into a verdict and an exit code."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

import publish_check  # noqa: E402


class Verdict(unittest.TestCase):
    def test_a_module_that_migrates_in_place(self):
        code, text = publish_check.verdict({"AutoMigrate": {"migrate_plan": "+ table drain_lane", "break_clients": False, "token": "x"}})
        self.assertEqual(code, 0)
        self.assertIn("in place", text)
        self.assertIn("drain_lane", text)

    def test_a_change_that_disconnects_clients_says_so(self):
        code, text = publish_check.verdict({"AutoMigrate": {"migrate_plan": "+ column", "break_clients": True}})
        self.assertEqual(code, 0)
        self.assertIn("--break-clients", text)

    def test_a_module_that_needs_delete_data(self):
        code, text = publish_check.verdict({"ManualMigrate": {"reason": "column purchase.app_id removed"}})
        self.assertEqual(code, 2)
        self.assertIn("--delete-data", text)
        self.assertIn("column purchase.app_id removed", text)

    def test_a_module_with_a_migration_for_this_database(self):
        plan = "\u25b8 Manual migration from schema 0xab12\n  ~ table purchase"
        code, text = publish_check.verdict({"AutoMigrate": {"migrate_plan": plan, "break_clients": False}})
        self.assertEqual(code, 0)
        self.assertIn("with the module's migration", text)
        self.assertIn("0xab12", text)

    def test_needs_a_migration_on_a_chain_release_points_to_upgrade(self):
        code, text = publish_check.verdict({"ManualMigrate": {"reason": "r"}}, build="v0.16.0")
        self.assertEqual(code, 2)
        self.assertIn("upgrade.py", text)
        self.assertNotIn("--delete-data", text)

    def test_needs_a_migration_on_a_dev_build(self):
        code, text = publish_check.verdict({"ManualMigrate": {"reason": "r"}}, build="dev")
        self.assertEqual(code, 2)
        self.assertIn("tools/migration.py generate --db", text)

    def test_a_release_older_than_the_chain_still_needs_delete_data(self):
        code, text = publish_check.verdict({"ManualMigrate": {"reason": "r"}}, build="v0.1.0")
        self.assertEqual(code, 2)
        self.assertIn("--delete-data", text)

    def test_a_database_several_releases_behind_is_pointed_to_upgrade(self):
        code, text = publish_check.verdict({"AutoMigrate": {"migrate_plan": "+ table x"}}, build="v0.15.0", newer=["v0.16.0", "v0.17.0"])
        self.assertEqual(code, 0)
        self.assertIn("upgrade.py", text)
        self.assertIn("v0.16.0", text)

    def test_one_release_behind_needs_no_warning(self):
        code, text = publish_check.verdict({"AutoMigrate": {"migrate_plan": "+ table x"}}, build="v0.15.0", newer=["v0.16.0"])
        self.assertEqual(code, 0)
        self.assertNotIn("upgrade.py", text)

    def test_an_unknown_answer(self):
        self.assertEqual(publish_check.verdict({"Other": {}})[0], 1)


if __name__ == "__main__":
    unittest.main()
