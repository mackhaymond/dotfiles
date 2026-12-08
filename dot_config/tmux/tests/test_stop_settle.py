"""STOP SETTLE: a Stop that ends a turn while the next one is already queued
names it in @agent_turn_next (agent-state record.rs STOP_SETTLE).

A subagent's hand-back or <task-notification> waiting in Claude's queue when
the turn ends makes Claude start the next turn at once; the detectors count
a queued notification as delivered, so the Stop wrote `done` and the tab
flashed done / NEEDS YOU. The Stop now reads the transcript's queue: an
enqueue from the last QUEUE_FRESH s that nothing consumed (dequeue, remove,
or a user record / queued_command attachment carrying its text) writes
@agent_turn_next "<TE epoch> <turn id>" in the same command list as
@agent_turn_end; every other turn end clears it. Same private-server
harness as test_blocked_stop. Run with unittest.
"""
import datetime
import json
import unittest

import test_agent_ask_from as af
import test_agent_state_notice as sn

NOTE = "<task-notification>\n<task-id>a1b2</task-id>\n<status>completed</status>\n</task-notification>"


def ts(age=0.0):
    t = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(seconds=age)
    return t.strftime("%Y-%m-%dT%H:%M:%S.") + "%03dZ" % (t.microsecond // 1000)


def enq(content=NOTE, age=1.0):
    return {"type": "queue-operation", "operation": "enqueue", "timestamp": ts(age),
            "sessionId": "s", "content": content}


def deq(age=0.5):
    return {"type": "queue-operation", "operation": "dequeue", "timestamp": ts(age), "sessionId": "s"}


def user(text, age=0.5):
    return {"type": "user", "isSidechain": False, "timestamp": ts(age),
            "message": {"role": "user", "content": text}}


def queued_cmd(text, age=0.5):
    return {"type": "attachment", "timestamp": ts(age),
            "attachment": {"type": "queued_command", "prompt": text}}


@unittest.skipUnless(sn.REAL_TMUX, "tmux executable required")
class StopSettleTests(sn.IndicatorNoticeTests):
    for _n in [n for n in dir(sn.IndicatorNoticeTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    raw = af.AskerGateTests.raw
    state = af.AskerGateTests.state

    def setUp(self):
        super().setUp()
        sn.write_exe(self.bin / "copilot", "#!/bin/sh\nexit 1\n")
        self.tp = self.bin / "transcript.jsonl"
        self.tp.write_text("")

    def hook(self, event, **rest):
        d = {"session_id": "11111111-2222-3333-4444-555555555555",
             "transcript_path": str(self.tp), "cwd": "/work/project", "prompt_id": "p1",
             "hook_event_name": event}
        d.update(rest)
        return json.dumps(d, separators=(",", ":"))

    def write(self, *recs):
        self.tp.write_text("".join(json.dumps(r, separators=(",", ":")) + "\n" for r in recs))

    def stop(self, *recs):
        self.raw("running", self.hook("UserPromptSubmit", prompt="do it"))
        self.write(user("do it", age=20), *recs)
        self.raw("done", self.hook("Stop", last_assistant_message="All set."))
        return self.opt("@agent_turn_end"), self.opt("@agent_turn_next")

    def assert_names(self, te, nxt):
        self.assertTrue(te, "no turn end")
        e, tid = te.split()[:2]
        self.assertEqual(nxt, "%s %s" % (e, tid), (te, nxt))

    def test_a_waiting_notification_names_the_next_turn(self):
        te, nxt = self.stop(enq())
        self.assertIn(" p1 loud", te)
        self.assert_names(te, nxt)

    def test_nothing_queued_writes_no_marker(self):
        for recs in ((), (enq(), deq()), (enq(), user(NOTE)), (enq("check the build"), queued_cmd("check the build")),
                     (enq(age=120),)):
            te, nxt = self.stop(*recs)
            self.assertTrue(te)
            self.assertFalse(nxt, recs)

    def test_a_consumed_item_leaves_a_later_one_waiting(self):
        te, nxt = self.stop(enq("first", age=3), deq(age=2), enq(age=1))
        self.assert_names(te, nxt)

    def test_the_next_finish_clears_it(self):
        te, nxt = self.stop(enq())
        self.assert_names(te, nxt)
        te, nxt = self.stop(enq(), user(NOTE))
        self.assertFalse(nxt)


if __name__ == "__main__":
    unittest.main()
