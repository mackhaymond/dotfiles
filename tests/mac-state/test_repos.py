"""What of a repo is only on this Mac, on real git repos in a temp folder."""
import os
import subprocess
import tempfile
import unittest
from unittest import mock

import support  # noqa: F401 (makes the library importable)

import repos


class Repos(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = os.path.join(tmp.name, "repo")
        self.commits = 0
        env = {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        for who in ("AUTHOR", "COMMITTER"):
            env.update({"GIT_%s_NAME" % who: "x", "GIT_%s_EMAIL" % who: "x@x"})
        patch = mock.patch.dict(os.environ, env)
        patch.start()
        self.addCleanup(patch.stop)
        origin = os.path.join(tmp.name, "origin")
        subprocess.run(["git", "init", "-q", "--bare", origin], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", self.dir], check=True)
        self.git("remote", "add", "origin", origin)

    def git(self, *args):
        subprocess.run(["git", "-C", self.dir] + list(args), check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def commit(self, n=1):
        for _ in range(n):
            # Two commits with one message, parent and second would be one commit.
            self.commits += 1
            self.git("commit", "--allow-empty", "-m", str(self.commits))

    def write(self, name):
        with open(os.path.join(self.dir, name), "a") as f:
            f.write("x\n")

    def look(self):
        return repos.issue(self.dir), repos.work_in_progress(self.dir)

    def test_pushed_and_clean(self):
        self.commit()
        self.git("push", "origin", "main")
        self.assertEqual(self.look(), (None, ""))

    def test_only_heads_commits_are_an_issue(self):
        self.commit()
        self.git("push", "origin", "main")
        self.commit(2)
        self.assertEqual(self.look(), ("2 commits not pushed", ""))

    def test_everything_else_is_work_in_progress(self):
        self.write("a")
        self.git("add", "a")
        self.commit()
        self.git("push", "origin", "main")
        for branch, n in (("one", 3), ("two", 2)):
            self.git("checkout", "-b", branch, "main")
            self.commit(n)
        self.git("checkout", "main")
        self.write("a")
        self.git("stash")
        for name in ("a", "b", "c"):
            self.write(name)
        self.assertEqual(self.look(), (None, "5 commits on 2 branches, 1 stash, 3 changed files"))

    def test_no_remote(self):
        self.commit()
        self.git("remote", "remove", "origin")
        self.assertEqual(self.look(), ("source repo has no remote", ""))

    def test_no_commits(self):
        self.write("a")
        self.assertEqual(self.look(), ("source repo has no commits", "1 changed file"))

    def test_no_repo(self):
        with tempfile.TemporaryDirectory() as empty:
            self.assertEqual((repos.issue(empty), repos.work_in_progress(empty)), ("source is not a git repo", ""))
        self.assertEqual((repos.issue("/no/such"), repos.work_in_progress("/no/such")),
                         ("source folder missing", ""))


if __name__ == "__main__":
    unittest.main()
