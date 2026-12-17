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
        # What each `pmset -g …` prints: a file in self.d, so a test can change
        # it while the gate is waiting. Real output, 2026-12-17.
        with open(pm, "w") as f:
            f.write("""#!/bin/sh
d="%s"
case "$*" in
"-g systemstate")
	if [ -e "$d/dark" ]; then echo "Current System Capabilities are: CPU Network Disk"
	else echo "Current System Capabilities are: CPU Graphics Audio Network Disk"; fi ;;
"-g") cat "$d/settings" ;;
"-g batt") cat "$d/batt" ;;
"-g assertions") cat "$d/assertions" ;;
esac
""" % self.d)
        self.say("settings", "System-wide power settings:\n SleepDisabled\t\t0\nCurrently in use:\n sleep 20\n")
        self.power("Battery Power")
        self.held()
        os.chmod(pm, 0o755)
        self.env = {"PATH": os.path.join(self.d, "bin") + ":/usr/bin:/bin", "HOME": self.d, "AGENT_GATE_POLL_S": "0.2"}

    def say(self, name, text):
        with open(os.path.join(self.d, name), "w") as f:
            f.write(text)

    def power(self, source):
        self.say("batt", "Now drawing from '%s'\n -InternalBattery-0 (id=1)\t100%%; charged;\n" % source)

    def held(self, *lines):
        """`pmset -g assertions`, always with the holders that do NOT count."""
        self.say("assertions", "Assertion status system-wide:\n   PreventSystemSleep             1\n"
                 "   PreventUserIdleSystemSleep     1\nListed by owning process:\n"
                 "   pid 398(WindowServer): [0x1] 00:00:02 PreventSystemSleep named: \"com.apple.WindowServer.DMGrace\"  \n"
                 "   pid 23509(caffeinate): [0x2] 00:01:11 PreventUserIdleSystemSleep named: \"caffeinate command-line tool\"  \n"
                 + "".join("   pid %s  \n" % l for l in lines))

    AWAKE = '3897(Awake): [0x3] 11:57:57 PreventSystemSleep named: "com.mackhaymond.Awake: Manual hold"'
    CAFFEINATE = '99(caffeinate): [0x4] 00:57:57 PreventSystemSleep named: "caffeinate command-line tool"'

    def assertHolds(self, mode="pre-tool"):
        """The gate waits for as long as the DarkWake lasts."""
        open(self.flag, "w").close()
        threading.Timer(1.2, os.unlink, [self.flag]).start()
        r, took = self.gate(mode)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertGreaterEqual(took, 1.1)

    def assertPasses(self, mode="pre-tool"):
        """The gate lets the call through although the DarkWake goes on."""
        open(self.flag, "w").close()
        r, took = self.gate(mode, timeout=8)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 2)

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

    def test_awake_holding_the_mac_up_on_ac_passes(self):
        """2026-12-17: lid shut, Awake on, AC, DarkWake for 8 hours."""
        self.power("AC Power")
        self.held(self.AWAKE)
        for mode in ("pre-tool", "wake-hold"):
            self.assertPasses(mode)

    def test_caffeinate_s_on_ac_passes(self):
        self.power("AC Power")
        self.held(self.CAFFEINATE)
        self.assertPasses()

    def test_the_same_hold_on_battery_still_waits(self):
        """macOS ignores PreventSystemSleep there: these are 9 s naps."""
        self.held(self.AWAKE)
        self.assertHolds()

    def test_ac_without_a_real_hold_still_waits(self):
        """WindowServer's grace hold and an idle-only caffeinate don't count."""
        self.power("AC Power")
        self.assertHolds()

    def test_sleep_disabled_passes_on_battery(self):
        self.say("settings", "System-wide power settings:\n SleepDisabled\t\t1\nCurrently in use:\n sleep 20\n")
        self.assertPasses()

    def test_a_hold_that_starts_mid_wait_releases_it(self):
        open(self.flag, "w").close()
        self.power("AC Power")
        threading.Timer(1.0, self.held, [self.AWAKE]).start()
        r, took = self.gate("pre-tool", timeout=8)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertGreaterEqual(took, 0.9)
        self.assertLess(took, 4)

    def test_unreadable_holders_still_wait(self):
        for name in ("settings", "batt", "assertions"):
            os.unlink(os.path.join(self.d, name))
        self.assertHolds()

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
