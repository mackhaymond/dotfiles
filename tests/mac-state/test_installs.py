"""`services install`: what it would run, and end to end in a temp home with
launchctl faked."""
import os
import subprocess
import tempfile
import unittest
from unittest import mock

from support import captured

import installs
import services
from common import CheckError


class Plans(unittest.TestCase):
    def test_install_steps(self):
        a, b = services.parse_services("a\tchezmoi\tchezmoi\t-\nb\t~/no/such/b\tmake install\tgit@h:b.git\n")
        script = ("set -o pipefail; chezmoi execute-template < '/s/run a.tmpl' | bash", None)
        clone = ("git clone -- git@h:b.git " + b.folder, None)
        self.assertEqual(installs.install_steps(a, "/s/run a.tmpl"), [script])
        self.assertEqual(installs.install_steps(b, None), [clone, ("make install", b.folder)])
        b.install = "chezmoi"
        self.assertEqual(installs.install_steps(b, "/s/run a.tmpl"), [clone, script])
        b.remote = "-"
        with self.assertRaises(CheckError):
            installs.install_steps(b, None)
        a.install = "~/.local/bin/tool --on"
        self.assertEqual(installs.install_steps(a, None), [("~/.local/bin/tool --on", None)])

    def test_same_installer(self):
        listed = services.parse_services(
            "a\t~/r\tmake a\t-\nb\t~/r/\tmake b\t-\nc\t~/q\tchezmoi\t-\nd\tchezmoi\tchezmoi\t-\n"
            "e\tchezmoi\ttool on\t-\nf\tchezmoi\ttool on\t-\ng\tchezmoi\tmanual: x\t-\nh\tchezmoi\tmanual: x\t-\n")
        got = installs.same_installer(listed, {"c": "/s/1", "d": "/s/1"})
        self.assertEqual({k: [s.label for s in v] for k, v in got.items()},
                         {"a": ["b"], "b": ["a"], "c": ["d"], "d": ["c"], "e": ["f"], "f": ["e"], "g": [], "h": []})

    def test_chezmoi_script_for(self):
        scripts = {"one": "# com.x.other\nLABEL=com.x.vitals\n", "two": "P=L/com.x.vitals-dog.plist\n"}
        self.assertEqual(installs.chezmoi_script_for("com.x.vitals", scripts), "one")
        self.assertEqual(installs.chezmoi_script_for("com.x.vitals-dog", scripts), "two")
        for label in ("com.x.other", "com.x"):
            with self.assertRaises(CheckError):
                installs.chezmoi_script_for(label, scripts)


class Install(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = tmp.name
        self.loaded, self.scripts, self.unfound = set(), {}, {}
        os.makedirs(self.path("Library/LaunchAgents"))
        # `chezmoi execute-template` that renders a script to itself.
        os.mkdir(self.path("bin"))
        with open(self.path("bin/chezmoi"), "w") as f:
            f.write("#!/bin/sh\ncat\n")
        os.chmod(self.path("bin/chezmoi"), 0o755)
        env = {"HOME": self.home, "PATH": self.path("bin") + ":" + os.environ["PATH"]}
        for patch in (mock.patch.dict(os.environ, env),
                      mock.patch.object(installs, "is_loaded", lambda label: label in self.loaded),
                      mock.patch.object(installs, "chezmoi_scripts", lambda _: (self.scripts, self.unfound))):
            patch.start()
            self.addCleanup(patch.stop)

    def path(self, name):
        return os.path.join(self.home, name)

    def touch(self, path):
        open(path, "w").close()

    def service(self, label, repo=None, makes=None, **kw):
        """A service whose installer leaves ran-<repo> and the plists of `makes`."""
        repo = repo or "repo-" + label
        os.makedirs(self.path(repo), exist_ok=True)
        plists = " ".join(services.plist_path(l) for l in makes or [label])
        s = services.Service(label, "~/" + repo, "echo x >>%s; touch %s" % (self.path("ran-" + repo), plists), "-")
        for key, value in kw.items():
            setattr(s, key, value)
        return s

    def install(self, listed, label=None):
        with captured() as out:
            worked = installs.install(listed, label)
        return worked, out.getvalue()

    def ran(self):
        return sorted(f for f in os.listdir(self.home) if f.startswith("ran-"))

    def read(self, name):
        with open(self.path(name)) as f:
            return f.read()

    def test_missing_installs_only_the_missing(self):
        self.touch(services.plist_path("a"))
        worked, out = self.install([self.service("a"), self.service("b"), self.service("c")])
        self.assertEqual((worked, self.ran()), (True, ["ran-repo-b", "ran-repo-c"]))
        self.assertLess(out.index("c: echo"), out.index("b: installed"))

    def test_nothing_missing(self):
        self.touch(services.plist_path("a"))
        self.assertEqual(self.install([self.service("a")]), (True, "Nothing is missing.\n"))

    def test_an_unknown_label(self):
        with self.assertRaises(CheckError):
            self.install([self.service("a")], "b")

    def test_present_is_refused_with_the_reason(self):
        self.touch(services.plist_path("a"))
        worked, out = self.install([self.service("a")], "a")
        self.assertEqual((worked, self.ran()), (False, []))
        self.assertIn("already installed", out)

    def test_running_without_a_plist_is_refused(self):
        self.loaded = {"a"}
        worked, out = self.install([self.service("a")], "a")
        self.assertEqual((worked, self.ran()), (False, []))
        self.assertIn("running although its plist is gone", out)

    def test_a_present_sibling_stops_the_shared_installer(self):
        a, b, other = self.service("a", "shared"), self.service("b", "shared"), self.service("c")
        by_hand = "(cd %s && %s)" % (self.path("shared"), a.install)

        def assert_refused():
            worked, out = self.install([a, b], "a")
            self.assertEqual((worked, self.ran()), (False, []))
            self.assertIn("its installer also handles b,", out)
            self.assertIn(by_hand, out)
        self.loaded = {"b"}
        assert_refused()
        self.loaded = set()
        self.touch(services.plist_path("b"))
        assert_refused()
        # --missing skips it, installs the rest and still says it is not done.
        worked, out = self.install([a, b, other])
        self.assertEqual((worked, self.ran()), (False, ["ran-repo-c"]))
        self.assertIn("a: not installed", out)

    def test_a_sibling_of_the_same_chezmoi_script_counts(self):
        self.scripts = {"a": self.path("script"), "b": self.path("script")}
        a, b = (self.service(l, install="chezmoi") for l in "ab")
        self.loaded = {"b"}
        worked, out = self.install([a, b], "a")
        self.assertFalse(worked)
        self.assertIn("its installer also handles b,", out)
        self.assertIn("chezmoi execute-template < " + self.path("script"), out)

    def test_no_chezmoi_script_is_said_and_the_rest_installed(self):
        self.unfound = {"a": "a: no chezmoi script names it"}
        worked, out = self.install([self.service("a", install="chezmoi"), self.service("b")])
        self.assertEqual((worked, self.ran()), (False, ["ran-repo-b"]))
        self.assertIn("mac-state: a: no chezmoi script names it\n", out)

    def test_missing_siblings_share_one_run(self):
        a, b = (self.service(l, "shared", makes=["a", "b"]) for l in "ab")
        self.assertTrue(self.install([a, b])[0])
        self.assertEqual(self.read("ran-shared"), "x\n")

    def test_an_existing_artifact_is_never_rebuilt(self):
        self.touch(self.path("App"))
        a = self.service("a", "shared", artifact=self.path("App"))
        b = self.service("b", "shared")
        for label in "ab":
            worked, out = self.install([a, b], label)
            self.assertEqual((worked, self.ran()), (False, []))
            self.assertIn("~/App exists", out)
            self.assertIn("By hand", out)
        os.remove(self.path("App"))
        self.assertTrue(self.install([a], "a")[0])

    def test_manual_is_printed_and_never_run(self):
        a = self.service("a", install="manual: touch it yourself", manual="touch it yourself")
        worked, out = self.install([a, self.service("b")])
        self.assertEqual((worked, self.ran()), (False, ["ran-repo-b"]))
        self.assertIn("a: to be done by hand: touch it yourself", out)

    def test_a_custom_command_of_a_chezmoi_service_runs_in_home(self):
        a = services.Service("a", "chezmoi", "pwd -P >where; touch " + services.plist_path("a"), "-")
        self.assertTrue(self.install([a], "a")[0])
        self.assertEqual(self.read("where").strip(), os.path.realpath(self.home))

    def test_every_clone_comes_before_a_shared_chezmoi_script(self):
        subprocess.run(["git", "init", "-q", self.path("origin")], check=True)
        with open(self.path("script"), "w") as f:
            f.write("cd %s && [ -d ca ] && [ -d cb ] && echo x >>ran-script && touch %s %s\n"
                    % (self.home, services.plist_path("a"), services.plist_path("b")))
        self.scripts = {"a": self.path("script"), "b": self.path("script")}
        listed = [self.service(l, install="chezmoi", remote=self.path("origin"), folder=self.path("c" + l))
                  for l in "ab"]
        worked, out = self.install(listed)
        self.assertTrue(worked, out)
        self.assertEqual(self.read("ran-script"), "x\n")

    def test_a_failed_clone_stops_that_install(self):
        a = self.service("a", remote=self.path("nowhere"), folder=self.path("gone"))
        self.assertEqual((self.install([a], "a")[0], self.ran()), (False, []))

    def test_an_install_that_leaves_no_plist_fails(self):
        self.assertFalse(self.install([self.service("a", install="true")], "a")[0])


if __name__ == "__main__":
    unittest.main()
