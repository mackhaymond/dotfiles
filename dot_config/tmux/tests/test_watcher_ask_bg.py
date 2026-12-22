"""agent-tab-watcher.sh and a raised ask (the indicator's ASKS WHILE WORK IS
OUT): needs-input + @agent_ask_bg.

  - the viewed-discharge (Mack Cmd-Tabs back to the tab) of a raised ask,
    ENDS it (Mack, 2026-12-22) in ONE guarded command list: the shown line
    kept as @agent_ask_seen, @agent_seen_at E, `running` with work out, else
    idle. agent-ask's own (@agent_ask_id) is only marked, once;
  - a hook that moved the window first wins (CONDITIONAL WRITES);
  - its gear stays true for a background TASK (agent-bg-pending), which the
    watcher otherwise only asks about for `running`;
  - the GC drops @agent_ask_bg and @agent_ask_seen with the rest.
Fakes only (test_agent_jump_watcher's fake tmux; test_bg_task_hold's
session layout); no real tmux server is touched.
"""
import json
import time
import unittest

import test_agent_jump_watcher as jw
import test_bg_task_hold as bh
import test_watcher_conditional_writes as cw
from test_agent_state_notice import FAKE_LSAPPINFO, write_exe

ASKED = {"@agent_state": "needs-input", "@agent_since": "100 needs-input", "@agent_kind": "claude",
         "@agent_ask_bg": "1", "@agent_ask_from": "main", "@agent_detail_kind": "ask",
         "@agent_detail": "pick A or B"}


class WatcherAskBgTests(cw.WatcherConditionalWriteTests):
    for _n in [n for n in dir(cw.WatcherConditionalWriteTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def test_a_look_ends_a_raised_ask(self):
        for extra, want in (({"@agent_workflow": "1"}, "running"), ({"@agent_bg_owner": "user"}, "running"), ({}, "idle")):
            self.make(dict(ASKED, **extra), viewed=True)
            o = self.ticks(1)
            self.assertEqual(o["@agent_state"], want, extra)
            self.assertRegex(o["@agent_since"], r"^\d+ %s$" % want)
            self.assertEqual(o["@agent_ask_seen"], "pick A or B")
            self.assertEqual(o["@agent_ask_open"], "1", extra)   # seen, not answered
            self.assertRegex(o["@agent_seen_at"], r"^\d+$")
            for gone in ("@agent_ask_bg", "@agent_ask_from", "@agent_pending"):
                self.assertNotIn(gone, o, extra)

    def test_a_look_only_marks_agent_asks_own_question_once(self):
        ASKED = dict(globals()["ASKED"], **{"@agent_ask_id": "00ff"})
        for extra in ({"@agent_workflow": "1"}, {}):
            self.make(dict(ASKED, **extra), viewed=True)
            o = self.ticks(1)
            for k in ("@agent_state", "@agent_since", "@agent_detail_kind", "@agent_detail",
                      "@agent_ask_bg", "@agent_ask_from"):
                self.assertEqual(o[k], ASKED[k], (k, extra))
            self.assertNotIn("@agent_pending", o)
            seen = o["@agent_seen_at"]
            self.assertRegex(seen, r"^\d+$")
            self.assertEqual(o["@agent_ask_seen"], "pick A or B")
            # One guarded call: an if-shell carrying the copy and the stamp only.
            calls = [c for c in self.f.read()["calls"] if c[0] == "if-shell" and "@agent_seen_at" in c[-1]]
            self.assertEqual(len(calls), 1, calls)
            body = calls[0][-1]
            self.assertIn("#{!=:#{@agent_ask_id},}", calls[0][-2])
            for part in ("-F @agent_ask_seen '#{@agent_detail}'", "@agent_seen_at " + seen):
                self.assertIn(part, body)
            for never in ("@agent_state", "@agent_since", "-uw"):
                self.assertNotIn(never, body)
            # Later ticks, still viewed: no write at all.
            n = len(self.f.read()["calls"])
            o = self.ticks(2)
            later = [c for c in self.f.read()["calls"][n:] if c[0] in ("if-shell", "set-option")
                     and any(k in " ".join(c) for k in ("@agent_seen_at", "@agent_ask_seen", "@agent_state"))]
            self.assertEqual(later, [], extra)
            self.assertEqual(o["@agent_seen_at"], seen)
            self.assertEqual(o["@agent_state"], "needs-input")

    def test_a_hook_that_moved_first_wins(self):
        self.make(dict(ASKED, **{"@agent_workflow": "1"}), viewed=True)
        o = self.ticks(1, race="@agent_state=running,@agent_since=200 running")
        self.assertEqual(o["@agent_since"], "200 running")
        self.assertNotIn("@agent_seen_at", o)
        self.assertNotIn("@agent_ask_seen", o)
        self.assertEqual(o["@agent_detail_kind"], "ask")

    def test_not_viewed_is_left_alone(self):
        self.make(dict(ASKED, **{"@agent_workflow": "1"}))
        o = self.ticks(2)
        self.assertEqual(o["@agent_state"], "needs-input")
        self.assertEqual(o["@agent_ask_bg"], "1")

    def test_a_plain_gate_is_unchanged(self):
        plain = {k: v for k, v in ASKED.items() if k != "@agent_ask_bg"}
        self.make(dict(plain, **{"@agent_workflow": "1"}), viewed=True)
        o = self.ticks(1)
        self.assertEqual(o["@agent_state"], "idle")
        self.assertNotIn("@agent_ask_seen", o)

    def test_a_look_copies_only_an_ask(self):
        # @agent_ask_bg still set, but the detail is no longer the ask: the
        # look must not record it as a seen ask, on either branch.
        for extra, want in (({"@agent_workflow": "1"}, "running"), ({}, "idle")):
            self.make(dict(ASKED, **{"@agent_detail_kind": "perm", "@agent_detail": "Bash make deploy"}, **extra),
                      viewed=True)
            o = self.ticks(1)
            self.assertNotIn("@agent_ask_seen", o, extra)
            self.assertNotIn("@agent_ask_open", o, extra)
            self.assertEqual(o["@agent_state"], want, extra)
            self.assertRegex(o["@agent_seen_at"], r"^\d+$")

    def test_gc_drops_the_ask_options(self):
        self.make(dict(ASKED, **{"@agent_ask_seen": "pick A or B", "@agent_ask_open": "1", "@agent_turn_start": "123"}),
                  tty="/dev/ttys901")
        o = self.ticks(6)
        for name in ("@agent_state", "@agent_ask_bg", "@agent_ask_seen", "@agent_ask_open", "@agent_turn_start"):
            self.assertNotIn(name, o)


class AskBgGearTests(bh.BgTaskHoldTests):
    for _n in [n for n in dir(bh.BgTaskHoldTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def asked(self, **extra):
        st = self.f.read()
        st["windows"]["@1"]["opts"] = dict(ASKED, **extra)
        self.f.state.write_text(json.dumps(st))

    def test_a_raised_ask_keeps_its_gear_for_a_background_task(self):
        self.asked()
        o = self.ticks(2, rc=0)
        self.assertEqual(o["@agent_state"], "needs-input")
        self.assertEqual(o.get("@agent_workflow"), "1")
        self.assertEqual(len(self.asks()), 1)

    def test_a_plain_gate_never_asks(self):
        self.asked()
        st = self.f.read()
        del st["windows"]["@1"]["opts"]["@agent_ask_bg"]
        self.f.state.write_text(json.dumps(st))
        o = self.ticks(2, rc=0)
        self.assertEqual(o["@agent_state"], "needs-input")
        self.assertNotIn("@agent_workflow", o)
        self.assertEqual(self.asks(), [])


if __name__ == "__main__":
    unittest.main()
