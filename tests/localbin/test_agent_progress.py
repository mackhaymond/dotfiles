"""Tests of agent-progress (dot_local/bin/executable_agent-progress): the ETR
is picked exactly as the MCP progress tool picks it (agent-time's for the
tab's task, else the typed --etr, else refused).

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/localbin -p 'test_agent_progress.py' -v

A fake agent-self-lib (AGENT_SPAWN_SELF_LIB) stands in for tmux: it records
every tmux command and answers the window read; a fake agent-time
(AGENT_TIME_BIN) records its argv and answers what the test says. The log is
a scratch file. Nothing touches tmux or the live logs.
"""
import json
import os
import subprocess
import tempfile
import unittest

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin",
                   "executable_agent-progress")

LIB = r"""
agent_self_window() { AGENT_SELF_PANE=%5; AGENT_SELF_WIN=@7; return 0; }
agent_self_tm() {
    printf '%s\n' "$*" >> "$FAKE_TM_LOG"
    case "$1" in display-message) printf '%s\n' "$FAKE_ROW" ;; esac
    return 0
}
"""

AGENT_TIME = r"""#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_AT_LOG"
[ -n "$FAKE_AT_SLEEP" ] && sleep "$FAKE_AT_SLEEP"
[ -n "$FAKE_AT_OUT" ] && printf '%s\n' "$FAKE_AT_OUT"
exit ${FAKE_AT_RC:-0}
"""


class AgentProgress(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        d = self.tmp.name
        self.lib = os.path.join(d, "lib.sh")
        with open(self.lib, "w") as f:
            f.write(LIB)
        self.at = os.path.join(d, "agent-time")
        with open(self.at, "w") as f:
            f.write(AGENT_TIME)
        os.chmod(self.at, 0o755)
        self.tm_log, self.at_log = os.path.join(d, "tm.log"), os.path.join(d, "at.log")
        self.plog = os.path.join(d, "progress", "log.jsonl")

    def tearDown(self):
        self.tmp.cleanup()

    def run_ap(self, *args, row="1700000000|sess-1|claude|claude", at_out="", at_rc=0, env=None):
        e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": self.tmp.name,
             "AGENT_SPAWN_SELF_LIB": self.lib, "AGENT_TIME_BIN": self.at, "AGENT_PROGRESS_LOG": self.plog,
             "FAKE_TM_LOG": self.tm_log, "FAKE_AT_LOG": self.at_log, "FAKE_ROW": row,
             "FAKE_AT_OUT": at_out, "FAKE_AT_RC": str(at_rc), "LANG": "en_US.UTF-8"}
        e.update(env or {})
        return subprocess.run(["bash", BIN, *args], env=e, capture_output=True, text=True, timeout=30)

    def lines(self, path):
        try:
            with open(path) as f:
                return [x.rstrip("\n") for x in f if x.strip()]
        except FileNotFoundError:
            return []

    def log(self):
        return [json.loads(x) for x in self.lines(self.plog)]

    def test_agent_time_fills_the_etr_when_none_is_typed(self):
        r = self.run_ap("40", "building", at_out='{"id": "a1b2c3", "etr": 12.4, "kind": "model+pace"}')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("progress 40%, ~12m left (agent-time a1b2c3, model+pace): building on @7", r.stdout)
        self.assertEqual(self.lines(self.at_log),
                         ["etr --json --log --pct 40 --win @7 --sid sess-1 --turn-start 1700000000"])
        ln = self.log()[0]
        self.assertEqual((ln["etr"], ln["etr_src"], ln["etr_typed"], ln["task"], ln["etr_kind"], ln["sid"]),
                         (12, "model", None, "a1b2c3", "model+pace", "sess-1"))
        tm = self.lines(self.tm_log)
        self.assertTrue(any("@agent_progress_eta" in x for x in tm))

    def test_agent_time_wins_over_the_typed_etr_which_goes_along(self):
        r = self.run_ap("50", "x", "--etr", "30", "--until", "80",
                        at_out='{"id": "a9", "etr": 7, "kind": "blend"}')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("~7m left (agent-time a9, blend; you said ~30m)", r.stdout)
        self.assertEqual(self.lines(self.at_log)[0].split(" --typed ")[1], "30")
        self.assertIn("--until 80", self.lines(self.at_log)[0])
        self.assertEqual((self.log()[0]["etr"], self.log()[0]["etr_typed"]), (7, 30))

    def test_typed_etr_when_agent_time_has_no_task(self):
        r = self.run_ap("10", "x", "--etr", "5", at_rc=1)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("~5m left (your etr; agent-time: no open task)", r.stdout)
        self.assertEqual((self.log()[0]["etr"], self.log()[0]["etr_src"]), (5, "typed"))

    def test_refused_with_neither(self):
        r = self.run_ap("10", "x", at_rc=1)
        self.assertEqual(r.returncode, 2)
        self.assertIn("no task tracked by agent-time", r.stderr)
        self.assertEqual(self.log(), [])
        self.assertFalse(any("set-option" in x for x in self.lines(self.tm_log)))

    def test_agent_time_too_slow_falls_back_to_typed(self):
        r = self.run_ap("10", "--etr", "9", at_out='{"id": "a1", "etr": 3}',
                        env={"FAKE_AT_SLEEP": "5", "AGENT_PROGRESS_AGENT_TIME_S": "1"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("(your etr; agent-time: no answer within 1s)", r.stdout)

    def test_codex_tab_uses_its_thread_id_as_the_session(self):
        r = self.run_ap("20", "x", row="0||codex|codex", at_out='{"id": "a2", "etr": 4}',
                        env={"CODEX_THREAD_ID": "01a23cf1-1748-7341-979b-df9195afa70d"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.lines(self.at_log), ["etr --json --log --pct 20 --win @7 --sid 01a23cf1-1748-7341-979b-df9195afa70d"])
        self.assertEqual((self.log()[0]["sid"], self.log()[0]["harness"]), ("01a23cf1-1748-7341-979b-df9195afa70d", "codex"))
        # A Claude tab never takes a stray CODEX_THREAD_ID.
        os.unlink(self.at_log)
        self.run_ap("20", "x", row="0||claude|claude", at_out='{"id": "a2", "etr": 4}',
                    env={"CODEX_THREAD_ID": "01a23cf1-1748-7341-979b-df9195afa70d"})
        self.assertEqual(self.lines(self.at_log), ["etr --json --log --pct 20 --win @7"])

    def test_usage_errors_still_refused(self):
        self.assertEqual(self.run_ap("10", "--etr").returncode, 2)
        self.assertEqual(self.run_ap("10", "--etr", "soon").returncode, 2)
        self.assertEqual(self.run_ap("abc").returncode, 2)
        r = self.run_ap("10", env={"CUA_AGENT_ID": "sub1"})
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.lines(self.at_log), [])


if __name__ == "__main__":
    unittest.main()
