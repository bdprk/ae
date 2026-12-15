#!/usr/bin/env python3
"""Unit tests for scripts/check_commits.py."""

import unittest

import check_commits


class ValidateSubjectTests(unittest.TestCase):
    def test_accepts_history_shapes(self):
        accepted = [
            "feat(std): add rsplit_once to string_utils",
            "fix: treat CRLF as one line break and add ae help",
            "docs(adr): record the pure borrowck authority",
            "refactor(parser): split declaration recovery",
            "test: pin partial field moves",
            "chore: preserve uncommitted WIP before worktree cleanup",
            "perf(concurrency): refcount mutex handles",
            "ci: run the layering gate",
            "build: drop the incremental cache",
            "style: normalize the formatter output",
            "bench: pass the fib depth explicitly to every twin",
            "revert: restore the previous cache key",
            "feat(types)!: make Bytes nominal",
        ]
        for subject in accepted:
            with self.subTest(subject=subject):
                self.assertIsNone(check_commits.validate_subject(subject))

    def test_rejects_untyped_and_malformed(self):
        rejected = [
            "updated the parser",
            "Update parser",
            "fix parser",
            "feat:",
            "feat: ",
            "feat(Scope): lowercase scopes only",
            "Feat: lowercase types only",
            "feature: not an allowed type",
            "fix(): empty scope",
        ]
        for subject in rejected:
            with self.subTest(subject=subject):
                self.assertIsNotNone(check_commits.validate_subject(subject))

    def test_length_limit(self):
        self.assertIsNotNone(
            check_commits.validate_subject("fix: " + "x" * check_commits.MAX_SUBJECT)
        )

    def test_generated_subjects_are_skipped(self):
        for subject in [
            'Merge branch "main" into agent/docs',
            'Revert "feat(std): add rsplit_once"',
            "fixup! feat(std): add rsplit_once",
            "squash! feat(std): add rsplit_once",
        ]:
            with self.subTest(subject=subject):
                self.assertIsNone(check_commits.validate_subject(subject))

    def test_empty_subject(self):
        self.assertIsNotNone(check_commits.validate_subject(""))
        self.assertIsNotNone(check_commits.validate_subject("   "))


class HookTests(unittest.TestCase):
    def test_hook_runs_this_checker(self):
        self.assertIn("check_commits.py", check_commits.HOOK_SCRIPT)
        self.assertIn("--message-file", check_commits.HOOK_SCRIPT)
        self.assertIn(check_commits.HOOK_MARKER, check_commits.HOOK_SCRIPT)


if __name__ == "__main__":
    unittest.main()