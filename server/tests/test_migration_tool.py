"""tools/migration.py generates a migration only when the new module needs one and has none."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "tools"))

import migration  # noqa: E402


class NeedsMigration(unittest.TestCase):
    def test_a_module_that_migrates_by_itself_needs_none(self):
        self.assertFalse(migration.needs_migration({"AutoMigrate": {"migrate_plan": "+ table x"}})[0])

    def test_a_module_that_already_carries_the_migration_needs_no_new_one(self):
        needed, text = migration.needs_migration({"AutoMigrate": {"migrate_plan": "\u25b8 Manual migration from schema 0xab12"}})
        self.assertFalse(needed)
        self.assertIn("0xab12", text)

    def test_a_module_the_database_cannot_take_needs_one(self):
        self.assertTrue(migration.needs_migration({"ManualMigrate": {"reason": "column removed"}})[0])

    def test_an_unexpected_answer_is_an_error(self):
        with self.assertRaises(RuntimeError):
            migration.needs_migration({"Other": {}})


if __name__ == "__main__":
    unittest.main()
