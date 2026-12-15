"""agent-progress (dot_local/bin/executable_agent-progress): the shell fallback
of tmux-mcp's `progress` tool. It writes @agent_progress "<pct> <epoch>
<turn_start> <until> <label>" on the calling agent's OWN tab (found through
scripts/agent-self-lib.sh) and appends one JSON line to the progress log.

Runs against a PRIVATE tmux server (`tmux -L <unique> -f /dev/null`, a private
TMUX_TMPDIR, TMUX unset for the harness, killed in cleanup). The CLI reaches it
through $TMUX, the way an agent's own shell would.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
import uuid

TMUXDIR = Path(__file__).resolve().parent.parent           # dot_config/tmux
CHEZ = TMUXDIR.parent.parent
CLI = CHEZ / "dot_local/bin/executable_agent-progress"
SELF_LIB = TMUXDIR / "scripts/agent-self-lib.sh"
REAL_TMUX = shutil.which("tmux")
# AGENT_PROGRESS_TEST_BASH=/bin/bash runs the CLI under macOS's bash 3.2.
BASH = os.environ.get("AGENT_PROGRESS_TEST_BASH") or shutil.which("bash")
SID = "1947d30c-49a7-47c8-b567-1d541f0673d1"


@unittest.skipUnless(REAL_TMUX and BASH, "tmux and bash required")
class AgentProgress(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="ap-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.tmpdir = self.tmp / "t"
        self.tmpdir.mkdir()
        self.home = self.tmp / "h"
        self.home.mkdir()
        self.log = self.home / ".local/state/agent-progress/log.jsonl"
        self.name = "ap-" + uuid.uuid4().hex[:8]
        self.base = {k: v for k, v in os.environ.items()
                     if k not in ("TMUX", "TMUX_PANE", "CODEX_THREAD_ID", "CUA_AGENT_ID", "AGENT_ROLE",
                                  "AGENT_PROGRESS_LOG", "TMUX_MCP_AGENT_TIME", "AGENT_PROGRESS_AGENT_TIME_S")}
        # UTF-8 for every tmux client here: under a C locale tmux prints a
        # non-ASCII label as "_" (an artifact of reading it back, not the CLI).
        # No agent-time here (tests/localbin/test_agent_progress.py has its
        # answers): the typed ETR is used and the CLI says why.
        self.base.update(HOME=str(self.home), TMUX_TMPDIR=str(self.tmpdir), LC_ALL="en_US.UTF-8",
                         AGENT_TIME_BIN=str(self.tmp / "no-agent-time"))
        self.socket = None
        self.addCleanup(self.cleanup)
        r = self.tm("new-session", "-d", "-s", "main", "-n", "agent", "-P", "-F",
                    "#{pane_id} #{window_id} #{socket_path} #{pid} #{pane_pid}", "sleep 600")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.apane, self.awin, self.socket, self.spid, self.apid = r.stdout.split()
        self.shpane, self.shwin = self.new_window("main", "shell")
        self.ptypane, self.ptywin = self.new_window("agents", "pty", session=True)
        for k, v in {"@agent_state": "running", "@agent_kind": "claude", "@agent_turn_start": "1700000000",
                     "@agent_session_id": SID}.items():
            self.tm("set-option", "-w", "-t", self.awin, k, v)

    def cleanup(self):
        subprocess.run([REAL_TMUX, "-L", self.name, "-f", "/dev/null", "kill-server"], capture_output=True,
                       env=self.base, timeout=5)
        if self.socket:
            Path(self.socket).unlink(missing_ok=True)

    def tm(self, *a):
        return subprocess.run([REAL_TMUX, "-L", self.name, "-f", "/dev/null", *a], capture_output=True,
                              text=True, env=self.base, timeout=10)

    def new_window(self, sess, name, session=False):
        verb = ["new-session", "-d", "-s", sess, "-n", name] if session else ["new-window", "-d", "-t", sess, "-n", name]
        r = self.tm(*verb, "-P", "-F", "#{pane_id} #{window_id}", "sleep 600")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split()

    def opt(self, win, name="@agent_progress"):
        return self.tm("show-options", "-wqv", "-t", win, name).stdout.rstrip("\n")

    def run_cli(self, *args, pane=None, **env):
        e = dict(self.base, TMUX="%s,%s,0" % (self.socket, self.spid), TMUX_PANE=pane or self.apane,
                 AGENT_SPAWN_SELF_LIB=str(SELF_LIB))
        e.update(env)
        return subprocess.run([BASH, str(CLI), *args], capture_output=True, text=True, env=e, timeout=15)

    def log_lines(self):
        if not self.log.exists():
            return []
        # Strict UTF-8: a stray byte anywhere would break every reader of the log.
        return [json.loads(l) for l in self.log.read_bytes().decode("utf-8").splitlines() if l.strip()]

    def test_sets_option_on_own_window_and_logs(self):
        before = int(time.time())
        r = self.run_cli("--etr=5", "40", "running", "tests")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = r.stdout.strip().split("\n")
        self.assertEqual(out, ["progress 40%, ~5m left (your etr; agent-time: agent-time not installed): "
                               "running tests on " + self.awin])
        pct, epoch, rest = self.opt(self.awin).split(" ", 2)
        self.assertEqual(pct, "40")
        self.assertGreaterEqual(int(epoch), before)
        self.assertEqual(rest, "1700000000 - running tests")
        self.assertEqual(self.log_lines(), [{
            "ts": int(epoch), "win": self.awin, "pane": self.apane, "sid": SID, "harness": "claude",
            "pct": 40, "until": None, "etr": 5, "etr_typed": 5, "etr_src": "typed",
            "label": "running tests", "via": "cli"}])
        self.assertEqual(self.log.stat().st_mode & 0o777, 0o600)

    def test_from_pty_shell_lands_on_agent_tab(self):
        # A tmux-pty-mcp shell window: TMUX_PANE is the pty's pane; the agent
        # that owns it (@pty_claude_pid) sits on the agent tab's tty.
        self.tm("set-option", "-w", "-t", self.ptywin, "@pty_claude_pid", self.apid)
        r = self.run_cli("--etr=5", "55", "from the pty", pane=self.ptypane)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^55 \d+ 1700000000 - from the pty$")
        self.assertEqual(self.opt(self.ptywin), "")

    def test_clamps_100_and_until(self):
        r = self.run_cli("--etr=5", "100", "3 kids out", "--until", "120")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^99 \d+ 1700000000 99 3 kids out$")
        self.log.chmod(0o644)               # an existing log with a looser mode is tightened
        r = self.run_cli("--etr=5", "--until=80", "40", "waiting")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^40 \d+ 1700000000 80 waiting$")
        self.assertEqual(self.log.stat().st_mode & 0o777, 0o600)
        r = self.run_cli("--etr=5", "40", "waiting", "--until", "60")   # --until after the label
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^40 \d+ 1700000000 60 waiting$")
        self.assertEqual([(l["pct"], l["until"]) for l in self.log_lines()], [(99, 99), (40, 80), (40, 60)])

    def test_etr_is_a_deadline_and_no_etr_is_refused(self):
        # A seed's mark (tmux-mcp's, a job's 0% placeholder) goes in the
        # report's own call.
        self.tm("set-option", "-w", "-t", self.awin, "@agent_progress_seed", "1")
        r = self.run_cli("60", "wiring", "--etr", "12.4")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.opt(self.awin, "@agent_progress_seed"), "")
        self.assertEqual(r.stdout, "progress 60%%, ~12m left (your etr; agent-time: agent-time not installed): "
                                   "wiring on %s\n" % self.awin)
        epoch = int(self.opt(self.awin).split(" ")[1])
        self.assertEqual(self.opt(self.awin, "@agent_progress_eta"), str(epoch + 12 * 60))
        # --etr=MIN, after the label, half up, a trailing "m"; over a day is a
        # day; under a minute is 1 (never a deadline at the report's own moment,
        # which the sidebar would show as over at once).
        for args, mins, words in ((["61", "x", "--etr=12.5"], 13, "~13m left"),
                                  (["--etr", "95m", "62", "y"], 95, "~1h35 left"),
                                  (["63", "z", "--until", "90", "--etr", "99999"], 1440, "~24h left"),
                                  (["64", "--etr", "0"], 1, "~1m left"),
                                  (["64", "--etr", "0.4"], 1, "~1m left")):
            r = self.run_cli(*args)
            self.assertEqual(r.returncode, 0, (args, r.stderr))
            self.assertIn(words, r.stdout.split("\n")[0])
            self.assertEqual(len(r.stdout.strip().split("\n")), 1, args)
            epoch = int(self.opt(self.awin).split(" ")[1])
            self.assertEqual(self.opt(self.awin, "@agent_progress_eta"), str(epoch + mins * 60), args)
        self.assertRegex(self.opt(self.awin), r"^64 \d+ 1700000000 -$")
        # A label ending in ";" and an etr: both reach tmux whole.
        r = self.run_cli("65", "a;", "--etr", "3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^65 \d+ 1700000000 - a;$")
        self.assertNotEqual(self.opt(self.awin, "@agent_progress_eta"), "")
        # No --etr and no agent-time to ask: refused, the last report and its
        # deadline stand.
        eta = self.opt(self.awin, "@agent_progress_eta")
        r = self.run_cli("70", "no estimate")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("no task tracked by agent-time for this tab (agent-time: agent-time not installed) "
                      "and no --etr given; pass --etr MIN", r.stderr)
        self.assertRegex(self.opt(self.awin), r"^65 ")
        self.assertEqual(self.opt(self.awin, "@agent_progress_eta"), eta)
        self.assertEqual([l["etr"] for l in self.log_lines()], [12, 13, 95, 1440, 1, 1, 3])

    def test_fractional_pct_floors(self):
        r = self.run_cli("--etr=5", "4.5", "x", "--until", "60.9")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^4 \d+ 1700000000 60 x$")
        self.assertEqual(self.log_lines()[0]["pct"], 4)

    def test_dash_words_inside_the_label_are_text(self):
        r = self.run_cli("--etr=5", "40", "check", "-h", "flag")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^40 \d+ 1700000000 - check -h flag$")
        r = self.run_cli("--etr=5", "40", "a", "--verbose", "b")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(self.awin), r"^40 \d+ 1700000000 - a --verbose b$")
        self.assertEqual([l["label"] for l in self.log_lines()], ["check -h flag", "a --verbose b"])
        r = self.run_cli("-h")               # help: the first argument only, reports nothing
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("usage:", r.stdout)
        self.assertEqual(len(self.log_lines()), 2)

    def test_invalid_utf8_bytes_dropped(self):
        # "\udce9" is the raw byte 0xE9 in argv (surrogateescape): latin-1 é.
        r = self.run_cli("--etr=5", "41", "\udce9latin1 café")
        self.assertEqual(r.returncode, 0, r.stderr)
        raw = self.tm("show-options", "-wqv", "-t", self.awin, "@agent_progress")
        self.assertRegex(raw.stdout.rstrip("\n"), r"^41 \d+ 1700000000 - latin1 café$")
        self.assertNotIn(b"\xe9l", self.log.read_bytes())
        self.assertEqual(self.log_lines()[0]["label"], "latin1 café")

    def test_strips_tab_and_newline_from_label(self):
        r = self.run_cli("--etr=5", "12", "a\tb\nc  é" + "x" * 60)
        self.assertEqual(r.returncode, 0, r.stderr)
        label = self.opt(self.awin).split(" ", 4)[4]
        self.assertTrue(label.startswith("a b c éx"), label)
        self.assertEqual(len(label), 48)
        self.assertNotIn("\t", label)
        self.assertEqual(self.log_lines()[0]["label"], label)

    def test_usage_errors(self):
        for args in (["abc"], ["-5"], ["-0.5"], ["1e3"], ["."], [], ["40", "--until", "20"], ["40", "--until", "x"],
                     ["40", "--bogus"], ["40", "waiting", "--until"], ["40", "x", "--etr", "-3"], ["40", "--etr", "soon"],
                     ["40", "--etr", "1e3"], ["40", "--etr", "."], ["40", "x", "--etr"], ["40"], ["40", "x", "--until", "60"]):
            r = self.run_cli(*args)
            self.assertEqual(r.returncode, 2, (args, r.stdout, r.stderr))
        self.assertEqual(self.opt(self.awin), "")
        self.assertEqual(self.log_lines(), [])

    def test_refuses_non_agent_window_and_subagent(self):
        r = self.run_cli("--etr=5", "10", "x", pane=self.shpane)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("no agent tab", r.stderr)
        self.assertEqual(self.opt(self.shwin), "")
        r = self.run_cli("--etr=5", "10", "x", CUA_AGENT_ID="a1b2c3")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("subagent", r.stderr)
        self.assertEqual(self.opt(self.awin), "")
        self.assertEqual(self.log_lines(), [])

    def test_tab_child_reports_on_its_own_window(self):
        # An agent-spawn child (AGENT_ROLE=child, @agent_parent set) writes its
        # own window, never its parent's.
        cpane, cwin = self.new_window("main", "child")
        for k, v in {"@agent_state": "running", "@agent_kind": "codex", "@agent_parent": self.awin}.items():
            self.tm("set-option", "-w", "-t", cwin, k, v)
        r = self.run_cli("--etr=5", "30", "child work", pane=cpane, AGENT_ROLE="child")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(self.opt(cwin), r"^30 \d+ 0 - child work$")
        self.assertEqual(self.opt(self.awin), "")
        self.assertEqual(self.log_lines()[0]["harness"], "codex")


if __name__ == "__main__":
    unittest.main()
