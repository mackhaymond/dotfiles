#!/usr/bin/env python3
"""The indicator's ccpage_note: on Mack's own prompt to a Claude tab that has
shown a ccpage page, one line of prompt context saying whether the PDF pane
is up beside it (`ccpage status --hook`). ccpage itself is a stub here."""
import json
import subprocess
import unittest

from test_agent_origin import OriginHarness, write_exe

LINE = "ccpage pane: open beside this tab (your pages, page 3 of 3). Put it on a page."

FAKE_CCPAGE = """#!/bin/sh
echo "$*" >> "$HOME/ccpage.log"
[ -n "$FAKE_CCPAGE_SLEEP" ] && sleep "$FAKE_CCPAGE_SLEEP"
printf '%s\\n' "$FAKE_CCPAGE_OUT"
"""


class CcpageNoteTests(OriginHarness):
    def setUp(self):
        super().setUp()
        write_exe(self.home / ".local/bin/ccpage", FAKE_CCPAGE)

    def used(self):
        r = subprocess.run(self.tmuxcmd + ["set-option", "-p", "-t", self.pane, "@ccpage_session", "s1"],
                           text=True, capture_output=True, timeout=5)
        self.assertEqual(r.returncode, 0, r.stderr)

    def calls(self):
        log = self.home / "ccpage.log"
        return log.read_text().splitlines() if log.exists() else []

    def test_macks_prompt_in_a_ccpage_tab_gets_the_line(self):
        self.used()
        out = self.prompt("what's the plan", "p1", FAKE_CCPAGE_OUT=LINE)
        self.assertEqual(self.ctx(out), LINE)
        r = subprocess.run(self.tmuxcmd + ["show-options", "-pqv", "-t", self.pane, "@ccpage_note"],
                           text=True, capture_output=True, timeout=5)
        self.assertRegex(r.stdout.strip(), r"^\d+ 0 open$")
        self.assertEqual(self.calls(), ["--session s1 status --hook --pane %s" % self.pane])
        self.assertEqual(self.opt("@agent_state"), "running")

    def test_a_tab_that_never_used_ccpage_runs_nothing(self):
        out = self.prompt("hello", "p1", FAKE_CCPAGE_OUT=LINE)
        self.assertEqual(out, "")
        self.assertEqual(self.calls(), [])

    def test_only_a_ccpage_line_is_passed_on(self):
        self.used()
        self.assertEqual(self.prompt("hello", "p1", FAKE_CCPAGE_OUT="Traceback: boom"), "")
        self.assertEqual(self.prompt("hello", "p2", FAKE_CCPAGE_OUT=""), "")

    def test_a_peers_message_gets_its_own_context_only(self):
        self.used()
        self.set_opt("@agent_state", "idle")
        text = self.deliver("please rerun the suite")
        out = self.prompt(text, "p1", FAKE_CCPAGE_OUT=LINE)
        self.assertIn("not by Mack", json.loads(out)["hookSpecificOutput"]["additionalContext"])
        self.assertEqual(self.calls(), [])

    def test_other_harnesses_get_nothing(self):
        self.used()
        self.assertEqual(self.prompt("hello", "p1", agent="opencode", FAKE_CCPAGE_OUT=LINE), "")
        self.assertEqual(self.calls(), [])

    def test_codex_gets_the_line_too(self):
        # Codex 0.171 injects a UserPromptSubmit hook's additionalContext as
        # a developer message, as Claude does.
        from test_codex_indicator import FAKE_OWNER
        self.used()
        owners = self.root / "owners.json"
        owners.write_text(json.dumps({"s1": {"status": "bound", "session_id": "s1",
            "tmux_socket": self.socket, "pane": self.pane, "token": "tok", "binding_id": "b-s1",
            "frontend_pid": 1, "frontend_start": "x"}}))
        write_exe(self.home / ".local/bin/codex-terminal-owner", FAKE_OWNER)
        env = dict(FAKE_OWNER_STATE=str(owners), FAKE_FRONTEND="1", TMUX="/stale,1,0", TMUX_PANE="%999")
        self.hook("idle", "codex", payload={"session_id": "s1", "cwd": str(self.root), "source": "startup"}, **env)
        out = self.prompt("what's the plan", "p1", agent="codex", FAKE_CCPAGE_OUT=LINE, **env)
        self.assertEqual(self.ctx(out), LINE)
        self.assertEqual(self.calls(), ["--session s1 status --hook --pane %s" % self.pane])

    def test_a_stuck_ccpage_is_stopped(self):
        self.used()
        out = self.prompt("hello", "p1", FAKE_CCPAGE_OUT=LINE, FAKE_CCPAGE_SLEEP="15")
        self.assertEqual(out, "")
        self.assertEqual(self.opt("@agent_state"), "running")


if __name__ == "__main__":
    unittest.main()
