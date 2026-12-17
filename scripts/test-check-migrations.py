"""Exercise the migration check against disposable copies, without Cargo or a DB."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
BASELINE = Path("scripts/migrations-baseline.sha384")
DIRECTORIES = ("migrations", "migrations/sqlite")


class MigrationCheckTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix="atom-migration-check-")
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        paths = [BASELINE, Path("scripts/check-migrations.sh")]
        for name in DIRECTORIES:
            paths += [path.relative_to(ROOT) for path in (ROOT / name).glob("*.sql")]
        for path in paths:
            target = self.root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, target)

    def check(self, expected_error=None):
        result = subprocess.run(
            ["bash", "scripts/check-migrations.sh"], cwd=self.root,
            capture_output=True, text=True,
        )
        output = result.stdout + result.stderr
        if expected_error is None:
            self.assertEqual(result.returncode, 0, output)
        else:
            self.assertNotEqual(result.returncode, 0, output)
            self.assertIn(expected_error, output)

    def check_added(self, name, expected_error=None):
        """The check with a migration of `name` added, to either database."""
        for directory in DIRECTORIES:
            with self.subTest(directory=directory):
                path = self.root / directory / name
                path.write_text("SELECT 1;\n")
                self.check(expected_error)
                path.unlink()

    def test_current_migrations_pass(self):
        self.check()

    def test_a_forward_migration_passes(self):
        # The next free version: a fixed one would collide sooner or later.
        last = max(int(path.name[:3]) for path in (self.root / "migrations").glob("*.sql"))
        self.check_added(f"{last + 1:03d}_next.sql")

    def test_a_repeated_version_fails(self):
        self.check_added("002_duplicate.sql", "Duplicate migration version 2")

    def test_a_version_before_the_baseline_fails(self):
        self.check_added("000_before.sql", "must follow the 001 baseline")

    def test_a_name_without_a_version_fails(self):
        self.check_added("next.sql", "must use the NNN_name.sql form")

    def test_a_changed_or_missing_baseline_fails(self):
        for directory in DIRECTORIES:
            with self.subTest(directory=directory):
                path = self.root / directory / "001_initial.sql"
                original = path.read_text()
                path.write_text(original + "\n-- unexpected edit\n")
                self.check(f"{directory}/001_initial.sql: FAILED")
                path.unlink()
                self.check(f"{directory}/001_initial.sql: FAILED")
                path.write_text(original)

    def test_a_baseline_left_out_of_the_manifest_fails(self):
        path = self.root / BASELINE
        path.write_text(path.read_text().splitlines(keepends=True)[0])
        self.check("must contain each database's baseline exactly once")


if __name__ == "__main__":
    unittest.main()
