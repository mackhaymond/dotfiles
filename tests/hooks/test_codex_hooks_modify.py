"""Tests of dot_codex/modify_hooks.json.tmpl (chezmoi's modify_ script for
~/.codex/hooks.json): rendered with a fake home, run on fixture files.

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/hooks -v

Also the registered DarkWake gate command's fast path (GATE): run under zsh
with a fake pmset that logs each call.
"""
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import unittest

SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
TMPL = os.path.join(SRC, "dot_codex", "modify_hooks.json.tmpl")
GATE_SH = os.path.join(SRC, "dot_claude", "hooks", "executable_agent-gate.sh")
HOME = "/Users/someone"


def render(home=HOME):
    with open(TMPL) as f:
        return f.read().replace("{{ .chezmoi.homeDir | toJson }}", json.dumps(home))


class Modify(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cxmod-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.script = os.path.join(self.d, "modify.py")
        with open(self.script, "w") as f:
            f.write(render())

    def run_on(self, text):
        r = subprocess.run(["/usr/bin/python3", self.script], input=text.encode(), capture_output=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.decode(), r.stderr.decode()

    def test_the_template_renders_only_the_home(self):
        self.assertEqual(render().count("{{"), 0)

    def test_existing_groups_stay_in_place_new_ones_are_appended(self):
        mine = {"hooks": [{"type": "command", "command": "notchbar-hook pre", "timeout": 5}]}
        theirs = {"matcher": "Bash", "hooks": [{"type": "command", "command": "herdr pre", "timeout": 7}]}
        start = {"hooks": {"PreToolUse": [mine, theirs], "Stop": [{"hooks": [{"type": "command", "command": "x"}]}]},
                 "other": {"keep": True}}
        out, _ = self.run_on(json.dumps(start, indent=2) + "\n")
        got = json.loads(out)
        self.assertEqual(got["other"], {"keep": True})
        pre = got["hooks"]["PreToolUse"]
        # Every existing group keeps its index (Codex keys trust by position).
        self.assertEqual(pre[:2], [mine, theirs])
        cmds = [g["hooks"][0]["command"] for g in pre[2:]]
        self.assertEqual(len(cmds), 3)
        self.assertIn("chezmoi-guard.ts", cmds[0])
        self.assertIn("codex-progress-hook", cmds[1])
        self.assertTrue(cmds[2].endswith("# agent-gate wake-hold"), cmds[2])
        self.assertEqual(pre[4]["hooks"][0]["timeout"], 86400)
        self.assertIn(HOME + "/.claude/hooks/agent-gate.sh", cmds[2])
        self.assertEqual(got["hooks"]["Stop"][0], start["hooks"]["Stop"][0])
        # The gate is the one wake-hold group, on PreToolUse only.
        n = sum("agent-gate wake-hold" in h["command"] for gs in got["hooks"].values() for g in gs for h in g["hooks"])
        self.assertEqual(n, 1)

    def test_idempotent(self):
        once, _ = self.run_on("")
        twice, _ = self.run_on(once)
        self.assertEqual(once, twice)
        # A present entry is never rewritten (a tuned timeout stays).
        d = json.loads(once)
        for g in d["hooks"]["PreToolUse"]:
            if "agent-gate wake-hold" in g["hooks"][0]["command"]:
                g["hooks"][0]["timeout"] = 600
        tuned = json.dumps(d, indent=2) + "\n"
        again, _ = self.run_on(tuned)
        self.assertEqual(again, tuned)

    def test_malformed_input_passes_through_byte_for_byte(self):
        for bad in ("{oops", "[1, 2]\n", '{"hooks": []}', '{"hooks": {"PreToolUse": {}}}', "\"str\""):
            out, err = self.run_on(bad)
            self.assertEqual(out, bad, bad)
            self.assertIn("left as it is", err, bad)


class GateFastPath(unittest.TestCase):
    """The registered command (GATE) under `zsh -c`, as Codex runs it under
    `$SHELL -lc`: the gate (and its pmset) at most once per GATE_TTL s while
    awake; a DarkWake with no fresh stamp still holds."""

    def setUp(self):
        if not os.path.exists("/bin/zsh"):
            self.skipTest("no zsh")
        self.d = tempfile.mkdtemp(prefix="gatefp-")
        self.addCleanup(shutil.rmtree, self.d, True)
        home = os.path.join(self.d, "home")
        os.makedirs(os.path.join(home, ".claude", "hooks"))
        shutil.copy(GATE_SH, os.path.join(home, ".claude", "hooks", "agent-gate.sh"))
        os.chmod(os.path.join(home, ".claude", "hooks", "agent-gate.sh"), 0o755)
        ns = {}
        src = render(home)
        exec(src[:src.index("STARTUP =")], ns)
        self.cmd, self.ttl = ns["GATE"], ns["GATE_TTL"]
        self.flag = os.path.join(self.d, "dark")
        self.log = os.path.join(self.d, "pmset.log")
        os.mkdir(os.path.join(self.d, "bin"))
        pm = os.path.join(self.d, "bin", "pmset")
        with open(pm, "w") as f:
            f.write('#!/bin/sh\necho x >> "%s"\nif [ -e "%s" ]; then echo "Current System Capabilities are: CPU Network Disk"; '
                    'else echo "Current System Capabilities are: CPU Graphics Audio Network Disk"; fi\n' % (self.log, self.flag))
        os.chmod(pm, 0o755)
        self.stamp = os.path.join(self.d, "agent-gate-awake")
        self.env = {"PATH": os.path.join(self.d, "bin") + ":/usr/bin:/bin", "HOME": home, "TMPDIR": self.d,
                    "AGENT_GATE_POLL_S": "0.2"}

    def run_gate(self, shell="/bin/zsh"):
        t0 = time.monotonic()
        r = subprocess.run([shell, "-c", self.cmd], input=b'{"hook_event_name":"PreToolUse"}', capture_output=True,
                           env=self.env, timeout=20)
        return r, time.monotonic() - t0

    def pmsets(self):
        if not os.path.exists(self.log):
            return 0
        with open(self.log) as f:
            return len(f.read().splitlines())

    def test_awake_checks_once_then_skips(self):
        r, _ = self.run_gate()
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(self.pmsets(), 1)
        with open(self.stamp) as f:
            self.assertAlmostEqual(int(f.read()), time.time(), delta=5)
        for _ in range(3):
            r, _ = self.run_gate()
            self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(self.pmsets(), 1)   # no pmset (no gate) on the fast path

    def test_old_future_or_junk_stamps_mean_the_gate(self):
        for v in (str(int(time.time()) - self.ttl - 1), str(int(time.time()) + 100), "junk", ""):
            with open(self.stamp, "w") as f:
                f.write(v + "\n")
            before = self.pmsets()
            r, _ = self.run_gate()
            self.assertEqual((r.returncode, r.stdout), (0, b""), v)
            self.assertEqual(self.pmsets(), before + 1, v)

    def test_dark_wake_still_holds(self):
        # A stamp from before the sleep (older than the TTL), then DarkWake.
        with open(self.stamp, "w") as f:
            f.write(str(int(time.time()) - 300))
        open(self.flag, "w").close()
        threading.Timer(1.2, os.unlink, [self.flag]).start()
        r, took = self.run_gate()
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertGreaterEqual(took, 1.1)
        # Awake again: stamped, the next call is fast.
        before = self.pmsets()
        self.run_gate()
        self.assertEqual(self.pmsets(), before)

    def test_another_shell_always_runs_the_gate(self):
        for _ in range(2):
            r, _ = self.run_gate("/bin/sh")
            self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(self.pmsets(), 2)
        self.assertFalse(os.path.exists(self.stamp))


if __name__ == "__main__":
    unittest.main()
