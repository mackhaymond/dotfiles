"""claude-trust: marks the folders Claude Code keys trust on (the repo's root,
a worktree's main repo, the folder itself) in .claude.json, and nothing else.
Run with unittest or pytest."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

BIN = Path(__file__).resolve().parents[3] / "dot_local/bin/executable_claude-trust"
if not BIN.exists():
    BIN = Path.home() / ".local/bin/claude-trust"
GIT = ["git", "-c", "user.name=x", "-c", "user.email=x@x"]


class ClaudeTrust(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.root = Path(os.path.realpath(t.name))
        self.cfg = self.root / "cfg/.claude.json"
        self.cfg.parent.mkdir()
        self.write({"numStartups": 3, "note": "é", "projects": {"/old": {"allowedTools": ["x"]}}})

    def write(self, data):
        self.cfg.write_text(json.dumps(data, ensure_ascii=False))
        self.cfg.chmod(0o600)

    def run_in(self, d, what="stderr"):
        r = subprocess.run([str(BIN)], cwd=d, env=dict(os.environ, HOME=str(self.root), CLAUDE_CONFIG_DIR=str(self.cfg.parent)),
                           capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(list(self.cfg.parent.glob(".claude.json.trust-*")), [])
        return getattr(r, what)

    def trusted(self):
        p = json.loads(self.cfg.read_text())["projects"]
        return {k for k, v in p.items() if v.get("hasTrustDialogAccepted")}

    def repo(self, name):
        d = self.root / name
        d.mkdir(parents=True)
        subprocess.run([*GIT, "init", "-q"], cwd=d, check=True)
        subprocess.run([*GIT, "commit", "-q", "--allow-empty", "-m", "x"], cwd=d, check=True)
        return d

    def test_a_plain_folder_and_the_rest_of_the_file(self):
        d = self.root / "plain"
        d.mkdir()
        self.assertEqual(self.run_in(d, "stdout"), "marked\n")
        self.assertEqual(self.trusted(), {str(d)})
        data = json.loads(self.cfg.read_text())
        self.assertEqual((data["numStartups"], data["note"], data["projects"]["/old"]), (3, "é", {"allowedTools": ["x"]}))
        self.assertEqual(self.cfg.stat().st_mode & 0o777, 0o600)
        self.assertFalse(Path(str(self.cfg) + ".lock").exists())

    def test_repos(self):
        a = self.repo("a")
        (a / "sub").mkdir()
        self.run_in(a / "sub")
        self.assertEqual(self.trusted(), {str(a), str(a / "sub")})
        nested = self.repo("a/nested")
        self.run_in(nested)
        self.assertIn(str(nested), self.trusted())

    def test_a_worktree_is_its_main_repo(self):
        a = self.repo("a")
        subprocess.run([*GIT, "worktree", "add", "-q", str(self.root / "wt")], cwd=a, check=True)
        self.run_in(self.root / "wt")
        self.assertEqual(self.trusted(), {str(a), str(self.root / "wt")})

    def test_marked_already_writes_nothing(self):
        a = self.repo("a")
        self.run_in(a)
        before = self.cfg.stat()
        self.assertEqual(self.run_in(a, "stdout"), "")
        self.assertEqual((self.cfg.stat().st_ino, self.cfg.stat().st_mtime_ns), (before.st_ino, before.st_mtime_ns))

    def test_a_held_lock_or_a_bad_file_never_fails_or_writes(self):
        lock = Path(str(self.cfg) + ".lock")
        lock.mkdir()
        text = self.cfg.read_text()
        t = time.monotonic()
        self.assertIn("is held", self.run_in(self.root))
        self.assertLess(time.monotonic() - t, 6)
        self.assertEqual(self.cfg.read_text(), text)
        self.assertTrue(lock.exists())     # not ours to remove
        lock.rmdir()
        self.cfg.write_text("{ half")
        self.run_in(self.root)
        self.assertEqual(self.cfg.read_text(), "{ half")


if __name__ == "__main__":
    unittest.main()
