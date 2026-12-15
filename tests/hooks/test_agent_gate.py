"""Tests of agent-gate.sh (dot_claude/hooks/executable_agent-gate.sh): the
DarkWake hold in its Claude (`pre-tool`) and Codex (`wake-hold`) modes, and
that `wake-hold` never runs Claude's weekly-reserve check.

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/hooks -v

A fake `pmset` first on PATH says DarkWake (no Graphics capability) while a
flag file exists; HOME is a temp dir, so the reserve check reads only the
files written here.
"""
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import unittest

GATE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_claude", "hooks",
                    "executable_agent-gate.sh")


class Gate(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="gate-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.flag = os.path.join(self.d, "dark")
        os.mkdir(os.path.join(self.d, "bin"))
        pm = os.path.join(self.d, "bin", "pmset")
        with open(pm, "w") as f:
            f.write('#!/bin/sh\nif [ -e "%s" ]; then echo "Current System Capabilities are: CPU Network Disk"; '
                    'else echo "Current System Capabilities are: CPU Graphics Audio Network Disk"; fi\n' % self.flag)
        os.chmod(pm, 0o755)
        self.env = {"PATH": os.path.join(self.d, "bin") + ":/usr/bin:/bin", "HOME": self.d, "AGENT_GATE_POLL_S": "0.2"}

    def gate(self, mode, stdin=b'{"hook_event_name":"PreToolUse"}', timeout=20):
        t0 = time.monotonic()
        r = subprocess.run(["sh", GATE, mode], input=stdin, capture_output=True, env=self.env, timeout=timeout)
        return r, time.monotonic() - t0

    def reserve_spent(self):
        """The Claude main account at 95% of its week (past the 90% reserve)."""
        with open(os.path.join(self.d, ".claude.json"), "w") as f:
            json.dump({"oauthAccount": {"emailAddress": "mackhaymond@gmail.com"}}, f)
        live = os.path.join(self.d, ".cache", "codexbar-tmux")
        os.makedirs(live)
        with open(os.path.join(live, "claude-live.json"), "w") as f:
            json.dump({"account": "mackhaymond@gmail.com", "seven_day": {"used": 95, "resets_at": int(time.time()) + 86400}}, f)

    def test_awake_wake_hold_passes_at_once_with_nothing_printed(self):
        r, took = self.gate("wake-hold")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 2)

    def test_wake_hold_waits_out_a_dark_wake(self):
        open(self.flag, "w").close()
        threading.Timer(1.5, os.unlink, [self.flag]).start()
        r, took = self.gate("wake-hold")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertGreaterEqual(took, 1.4)
        self.assertLess(took, 6)

    def test_wake_hold_never_runs_the_reserve(self):
        self.reserve_spent()
        r, _ = self.gate("wake-hold")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        # Claude's pre-tool does stop there (the check this mode leaves out).
        r, _ = self.gate("pre-tool")
        self.assertEqual(r.returncode, 0)
        self.assertEqual(json.loads(r.stdout)["continue"], False)

    def test_pre_tool_still_holds(self):
        open(self.flag, "w").close()
        threading.Timer(1.0, os.unlink, [self.flag]).start()
        r, took = self.gate("pre-tool")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertGreaterEqual(took, 0.9)

    def test_prompt_mode_never_holds(self):
        open(self.flag, "w").close()
        r, took = self.gate("prompt")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 2)

    def test_the_codex_registration_fails_open_without_the_script(self):
        """The modify script's command (GATE, rendered): a missing gate exits
        0 and prints nothing, under zsh (Codex's $SHELL here) and sh."""
        with open(os.path.join(os.path.dirname(GATE), "..", "..", "dot_codex", "modify_hooks.json.tmpl")) as f:
            src = f.read().replace("{{ .chezmoi.homeDir | toJson }}", json.dumps(os.path.join(self.d, "nope")))
        ns = {}
        exec(src[:src.index("STARTUP =")], ns)
        for shell in ("/bin/zsh", "/bin/sh"):
            r = subprocess.run([shell, "-c", ns["GATE"]], input=b"{}", capture_output=True,
                               env={**self.env, "TMPDIR": self.d}, timeout=10)
            self.assertEqual((r.returncode, r.stdout), (0, b""), shell)


if __name__ == "__main__":
    unittest.main()
