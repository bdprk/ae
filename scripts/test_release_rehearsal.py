"""Unit tests for the release-rehearsal helpers (no clone or cargo)."""

import unittest

import release_rehearsal


class VersionRewriteTest(unittest.TestCase):
    def test_package_version_changes_only_the_package_table(self) -> None:
        text = (
            "[workspace]\n"
            'members = ["crates/ae-compiler"]\n'
            "\n"
            "[package]\n"
            'name = "ae"\n'
            'version = "1.0.0-rc.1"\n'
            'edition = "2024"\n'
            "\n"
            "[dependencies]\n"
            'toml = { version = "1" }\n'
        )
        rewritten = release_rehearsal.rewrite_package_version(text, "0.9.0")
        self.assertIn('[package]\nname = "ae"\nversion = "0.9.0"', rewritten)
        self.assertIn('toml = { version = "1" }', rewritten)
        self.assertEqual(rewritten.count('version = "0.9.0"'), 1)

    def test_package_version_preserves_crlf(self) -> None:
        text = '[package]\r\nname = "ae"\r\nversion = "1.0.0-rc.1"\r\n'
        rewritten = release_rehearsal.rewrite_package_version(text, "0.9.0")
        self.assertEqual(
            rewritten,
            '[package]\r\nname = "ae"\r\nversion = "0.9.0"\r\n',
        )

    def test_package_version_requires_a_package_table(self) -> None:
        with self.assertRaises(ValueError):
            release_rehearsal.rewrite_package_version("[workspace]\n", "0.9.0")

    def test_lock_version_changes_only_the_named_package(self) -> None:
        text = (
            "version = 4\n"
            "\n"
            "[[package]]\n"
            'name = "ae"\n'
            'version = "1.0.0-rc.1"\n'
            'dependencies = ["ae-compiler"]\n'
            "\n"
            "[[package]]\n"
            'name = "ae-compiler"\n'
            'version = "0.1.1"\n'
        )
        rewritten = release_rehearsal.rewrite_lock_version(text, "ae", "0.9.0")
        self.assertIn('name = "ae"\nversion = "0.9.0"', rewritten)
        self.assertIn('name = "ae-compiler"\nversion = "0.1.1"', rewritten)
        self.assertEqual(rewritten.count('version = "0.9.0"'), 1)

    def test_lock_version_requires_the_package(self) -> None:
        with self.assertRaises(ValueError):
            release_rehearsal.rewrite_lock_version(
                '[[package]]\nname = "ae-compiler"\nversion = "0.1.1"\n',
                "ae",
                "0.9.0",
            )


class ChangelogEntryTest(unittest.TestCase):
    def test_entry_is_inserted_before_the_next_version(self) -> None:
        text = (
            "# Changelog\n\n"
            "## [Unreleased]\n\nNo changes.\n\n"
            "## [1.0.0-rc.1] - UNRELEASED\n\nNotes.\n"
        )
        rewritten = release_rehearsal.insert_changelog_entry(text, "0.9.0", "2026-12-02")
        self.assertIn("## [0.9.0] - 2026-12-02 rehearsal", rewritten)
        self.assertLess(rewritten.index("## [0.9.0]"), rewritten.index("## [1.0.0-rc.1]"))
        self.assertIn("## [Unreleased]", rewritten)

    def test_entry_is_idempotent(self) -> None:
        text = "## [Unreleased]\n\n## [0.9.0] - 2026-12-02 rehearsal\n"
        self.assertEqual(
            release_rehearsal.insert_changelog_entry(text, "0.9.0", "2026-12-03"),
            text,
        )

    def test_entry_is_appended_without_a_version_marker(self) -> None:
        rewritten = release_rehearsal.insert_changelog_entry("# Changelog\n", "0.9.0", "2026-12-02")
        self.assertIn("## [0.9.0] - 2026-12-02 rehearsal", rewritten)


class OutputTest(unittest.TestCase):
    def test_normalize_output_strips_crlf_and_surrounding_space(self) -> None:
        self.assertEqual(
            release_rehearsal.normalize_output("Hello, ae!\r\n"),
            "Hello, ae!",
        )


if __name__ == "__main__":
    unittest.main()
