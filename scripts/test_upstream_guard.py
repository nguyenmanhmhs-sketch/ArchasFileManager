#!/usr/bin/env python3
"""Unit tests for scripts/upstream_guard.py using temporary git repositories."""

from __future__ import annotations

import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

import upstream_guard  # noqa: E402


def git(cwd: pathlib.Path, *args: str) -> str:
    res = subprocess.run(["git", *args], cwd=cwd, text=True, capture_output=True, check=True)
    return res.stdout.strip()


class UpstreamGuardTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = pathlib.Path(self._tmp.name)
        git(self.repo, "init", "-b", "main")
        git(self.repo, "config", "user.name", "Test User")
        git(self.repo, "config", "user.email", "test@example.com")

        self._write("release.toml", 'repo = "Koimsurai/Arke"\n')
        self._write("src/app.rs", "fn main() {}\n")
        self._write("src/sidebar/mod.rs", "pub fn draw() {}\n")
        self._write("src/sidebar/other.rs", "pub fn other() {}\n")
        self._write("docs/unrelated.md", "# Docs\n")
        self._write("README.md", "# Project\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "initial")

        # Fork branch with protected config and custom feature
        git(self.repo, "checkout", "-b", "fork")
        self._write("release.toml", 'repo = ""\n')
        self._write("src/sidebar/mod.rs", "pub fn draw() { /* bookmarks */ }\n")
        self._write("src/sidebar/bookmarks.rs", "pub struct BookmarkGroup;\n")
        self._write(
            ".fork/protected.toml",
            """
[upstream]
remote_ref = "main"

[fork]
require_empty_release_repo = true
required_files = ["src/sidebar/bookmarks.rs"]
forbidden_patterns = ["github.com/Koimsurai/Arke/releases"]
forbidden_scan_paths = ["README.md"]

[protection]
adjacent_dirs = ["src/sidebar/"]
watched_symbols = ["BookmarkGroup", "SidebarSection"]
always_blocked_paths = ["release.toml"]
ignore_fork_paths = [".fork/"]
""",
        )
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "fork changes")

        # Upstream commits on main
        git(self.repo, "checkout", "main")
        self._write("docs/unrelated.md", "# Docs updated\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "safe docs update")

        self._write("src/sidebar/other.rs", "pub fn other() { /* tweak */ }\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "review adjacent sidebar file")

        self._write("src/app.rs", "fn main() { let _ = BookmarkGroup; }\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "review watched symbol")

        self._write("src/sidebar/mod.rs", "pub fn draw() { /* upstream change */ }\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "blocked fork file")

        self._write("release.toml", 'repo = "Koimsurai/Arke"\n# bump\n')
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "blocked release.toml")

        git(self.repo, "checkout", "fork")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def _write(self, rel: str, content: str) -> None:
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def test_classifies_safe_review_and_blocked(self) -> None:
        cfg = upstream_guard.load_config(self.repo)
        _, fork_files, reports = upstream_guard.analyze_upstream(self.repo, cfg, "main")
        self.assertIn("src/sidebar/mod.rs", fork_files)
        self.assertNotIn(".fork/protected.toml", fork_files)

        by_subject = {r.subject: r for r in reports}
        self.assertEqual(by_subject["safe docs update"].status, "SAFE")
        self.assertEqual(by_subject["review adjacent sidebar file"].status, "REVIEW")
        self.assertEqual(by_subject["review watched symbol"].status, "REVIEW")
        self.assertEqual(by_subject["blocked fork file"].status, "BLOCKED")
        self.assertEqual(by_subject["blocked release.toml"].status, "BLOCKED")

    def test_verify_fork_passes_and_catches_violations(self) -> None:
        cfg = upstream_guard.load_config(self.repo)
        self.assertEqual(upstream_guard.verify_fork(self.repo, cfg), [])

        self._write("release.toml", 'repo = "Koimsurai/Arke"\n')
        errors = upstream_guard.verify_fork(self.repo, cfg)
        self.assertTrue(any("release.toml" in e for e in errors))

        self._write("release.toml", 'repo = ""\n')
        self._write("README.md", "Download https://github.com/Koimsurai/Arke/releases/latest\n")
        errors = upstream_guard.verify_fork(self.repo, cfg)
        self.assertTrue(any("Forbidden upstream link" in e for e in errors))


if __name__ == "__main__":
    unittest.main()
