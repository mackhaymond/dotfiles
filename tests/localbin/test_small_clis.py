"""Regression tests for small CLIs in dot_local/bin (chezmoi source files, run in place).

Nothing here touches tmux, the network, the keychain or real state: every run gets a
scratch HOME, and each case fails before the tool would reach any of those.

    python3 -m unittest discover -s ~/.local/share/chezmoi/tests/localbin -v
"""
import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
import tempfile
import unittest

BIN = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin"))


def src(name):
    return os.path.join(BIN, "executable_" + name)


class Scratch(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp(prefix="localbin-test-")
        self.env = dict(os.environ, HOME=self.home)
        for var in ("TMUX", "TMUX_PANE"):
            self.env.pop(var, None)

    def tearDown(self):
        shutil.rmtree(self.home, ignore_errors=True)

    def run_tool(self, argv, stdin=None, timeout=10):
        return subprocess.run(argv, input=stdin, capture_output=True, text=True, timeout=timeout, env=self.env,
                              cwd=self.home)


class AbbyDelegate(Scratch):
    def test_a_flag_without_its_value_is_refused_not_a_hang(self):
        # bash `shift 2` with one argument left shifts nothing: these looped forever
        for args in (["spawn", "--dir"], ["spawn", "--model"], ["wait", "--timeout"], ["wait", "%1", "--timeout"]):
            with self.subTest(args=args):
                p = self.run_tool(["bash", src("abby-delegate")] + args, timeout=5)
                self.assertEqual(p.returncode, 1)
                self.assertIn("needs a value", p.stderr)

    def test_no_command_prints_usage(self):
        p = self.run_tool(["bash", src("abby-delegate")])
        self.assertEqual(p.returncode, 2)
        self.assertIn("abby-delegate spawn", p.stderr)


class AbbyStatusline(Scratch):
    def test_corrupt_cache_line_is_not_an_arithmetic_error(self):
        d = os.path.join(self.home, ".claude-abby")
        os.makedirs(os.path.join(d, ".credits.lock"))   # a fresh lock: no background refresh (no network)
        with open(os.path.join(d, ".credits"), "w") as fh:
            fh.write("10.00 2.50 12x\n")
        p = self.run_tool(["bash", src("abby-statusline"), ""], stdin="{}")
        self.assertEqual(p.returncode, 0)
        self.assertEqual(p.stderr, "")
        self.assertIn("$7.50 left", p.stdout)


class AbbyHelp(Scratch):
    @unittest.skipUnless(shutil.which("claude"), "claude is not installed")
    def test_help_is_not_a_launch(self):
        # used to check the keychain, restart abby-guard and rewrite ~/.claude-abby before claude --help
        p = self.run_tool(["python3", src("abby"), "--help"], timeout=60)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertTrue(p.stdout.startswith("abby: Claude Code on abliteration.ai models"))
        self.assertIn("Every other flag is claude's own", p.stdout)
        self.assertEqual(os.listdir(self.home), [], "abby --help wrote into HOME")


class Tv(Scratch):
    def tv(self, *args):
        return self.run_tool(["python3", src("tv")] + list(args))

    def test_usage_errors_exit_2(self):
        for args in (["b", "--airpaly"], ["b", "--via", "foo"], ["b", "--via"], ["b", "--feed", "huge"],
                     ["nope"], ["--tv"], ["use"], ["fav", "bogus"]):
            with self.subTest(args=args):
                p = self.tv(*args)
                self.assertEqual(p.returncode, 2, p.stderr)
                self.assertTrue(p.stderr.startswith("tv: "), p.stderr)

    def test_json_usage_error_names_its_code(self):
        p = self.tv("--json", "b", "--airpaly")
        self.assertEqual(p.returncode, 2)
        self.assertIn('"code": "usage"', p.stdout)

    def test_b_accepts_every_flag_its_callers_pass(self):
        loader = importlib.machinery.SourceFileLoader("tv_under_test", src("tv"))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        tv = importlib.util.module_from_spec(spec)
        loader.exec_module(tv)
        for args in ([], ["--airplay"], ["--via", "app", "--fallback"], ["--via=airplay"], ["--app-only"],
                     ["--feed", "full"], ["--feed=plus"], ["--full"], ["--fullscreen"], ["--restart"], ["--force"],
                     ["--airplay", "--feed", "plus", "--restart"]):
            with self.subTest(args=args):
                tv.check_b_args(args)
        with self.assertRaises(tv.TVError):
            tv.check_b_args(["--airpaly"])


if __name__ == "__main__":
    unittest.main()
