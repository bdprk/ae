"""Unit tests for the release-check helpers (no cargo invocation)."""

import unittest

import release_check


class ReleaseCheckHelpersTest(unittest.TestCase):
    def test_workspace_version_reads_the_package_table(self) -> None:
        text = (
            "[workspace]\nmembers = []\n\n"
            "[package]\n"
            'name = "ae"\n'
            'version = "1.0.0-rc.1"\n'
            'edition = "2024"\n'
        )
        self.assertEqual(release_check.workspace_version(text), "1.0.0-rc.1")

    def test_workspace_version_ignores_dependency_versions(self) -> None:
        text = (
            "[package]\n"
            'name = "ae"\n'
            'version = "2.0.0"\n'
            "\n[dependencies]\n"
            'toml = { version = "1" }\n'
        )
        self.assertEqual(release_check.workspace_version(text), "2.0.0")

    def test_changelog_entry_is_exact(self) -> None:
        text = "# Changelog\n\n## [Unreleased]\n\n## [1.0.0-rc.1] - UNRELEASED\n"
        self.assertTrue(release_check.changelog_has_version(text, "1.0.0-rc.1"))
        self.assertFalse(release_check.changelog_has_version(text, "1.0.0-rc.10"))
        self.assertFalse(release_check.changelog_has_version(text, "1.0.0"))

    def test_changelog_entry_accepts_a_bare_heading(self) -> None:
        self.assertTrue(
            release_check.changelog_has_version("## [1.0.0]\n", "1.0.0")
        )


if __name__ == "__main__":
    unittest.main()
