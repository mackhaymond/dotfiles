"""@agent_settle: THE SETTLE VERDICT the tab indicator publishes at a Stop.

The agent's final reply (the Stop payload's last_assistant_message), read by
snooze-recommend.py `settle`: its last bold SAFE TO SETTLE line → `settle`,
`park` or `snooze <epoch>`. Set or unset by every Stop, unset by a real
prompt and when the session ends, never set on a tab child. The sidebar's
inbox shelf lists it (agent-ui `Agent::settles`).

Reuses test_codex_indicator's fake-tmux harness (isolated HOME/TMPDIR; no
real tmux server, model call, watcher or GUI). Run with unittest or pytest.
"""
import json
import time
import unittest

import test_codex_indicator as ci

SETTLE_PY = ci.SOURCE.parent / "executable_snooze-recommend.py"

# The indicator fake, with the hook's one family read (`watched`: the window's
# active clients, then its @agent_parent / @agent_child / ... options)
# answered from the window's state, so a test can make @7 a tab child.
_WATCHED = "   elif target=='@7': print('0')\n"
FAKE_TMUX = ci.FAKE_TMUX.replace(
    _WATCHED,
    "   elif target=='@7' and '#{@agent_parent}' in fmt:\n"
    "    print(__import__('re').sub(r'#\\{(@[a-z_]+)\\}', lambda m: s['windows']['@7'].get(m.group(1), ''),"
    " fmt.replace('#{window_active_clients}', '0')))\n" + _WATCHED, 1)
assert FAKE_TMUX != ci.FAKE_TMUX


class SettleHookTests(ci.IndicatorIntegrationTests):
    def setUp(self):
        super().setUp()
        (self.bin / "tmux").write_text(FAKE_TMUX)
        self.env["AGENT_SETTLE_PY"] = str(SETTLE_PY)

    def claude(self, mode, **payload):
        return self.hook(mode, agent="claude", **payload)

    def stop(self, reply):
        return self.claude("done", hook_event_name="Stop", last_assistant_message=reply)

    def set_option(self, name, value):
        s = json.loads(self.state.read_text())
        s["windows"]["@7"][name] = value
        self.state.write_text(json.dumps(s))

    def test_each_verdict(self):
        self.claude("running", prompt="go")
        w = self.stop("All done.\n\n**SAFE TO SETTLE**")
        self.assertEqual(w.get("@agent_settle"), "settle")
        w = self.stop("Kept it.\n\n**SAFE TO SETTLE, RECOMMEND PARK**: likely picked up again")
        self.assertEqual(w.get("@agent_settle"), "park")
        w = self.stop("CI reruns.\n\n**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL tomorrow 9am** — then check")
        kind, _, epoch = w.get("@agent_settle", "").partition(" ")
        self.assertEqual(kind, "snooze", w.get("@agent_settle"))
        self.assertTrue(epoch.isdigit() and int(epoch) > time.time(), epoch)
        # A date that does not read: a plain settle.
        w = self.stop("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL the grades post**")
        self.assertEqual(w.get("@agent_settle"), "settle")

    def test_a_stop_without_the_line_unsets_it(self):
        self.stop("**SAFE TO SETTLE**")
        w = self.stop("Still on it; tests are running.")
        self.assertNotIn("@agent_settle", w)
        self.stop("**SAFE TO SETTLE**")
        w = self.stop("I'd say SAFE TO SETTLE once CI is green.")
        self.assertNotIn("@agent_settle", w)

    def test_a_new_turn_and_the_sessions_end_unset_it(self):
        self.assertEqual(self.stop("**SAFE TO SETTLE**").get("@agent_settle"), "settle")
        w = self.claude("running", prompt="one more thing")
        self.assertNotIn("@agent_settle", w)
        self.assertEqual(self.stop("**SAFE TO SETTLE, RECOMMEND PARK**").get("@agent_settle"), "park")
        w = self.claude("clear", hook_event_name="SessionEnd", reason="other")
        self.assertNotIn("@agent_settle", w)

    def test_a_wake_up_turn_unsets_it(self):
        """A harness wake-up (a task notification: TURN_JQ's "sys") starts a
        turn too; one that then ends by interrupt has no Stop to say again,
        so the start already drops the old verdict."""
        self.assertEqual(self.stop("**SAFE TO SETTLE**").get("@agent_settle"), "settle")
        w = self.claude("running", prompt="<task-notification>\n<task-id>b1</task-id></task-notification>")
        self.assertNotIn("@agent_settle", w)
        w = self.claude("interrupt", hook_event_name="Stop")
        self.assertNotIn("@agent_settle", w)

    def test_the_verdict_must_end_the_reply(self):
        w = self.stop("**SAFE TO SETTLE**\n\nOne more thing: CI is still running.")
        self.assertNotIn("@agent_settle", w)
        w = self.stop("Done.\n\n**SAFE TO SETTLE, RECOMMEND PARK**: likely picked up again\n")
        self.assertEqual(w.get("@agent_settle"), "park")

    def test_never_on_a_tab_child(self):
        for opt, val in [("@agent_parent", "@3"), ("@agent_child", "@3"), ("@agent_spawn_id", "s-abc12")]:
            with self.subTest(opt=opt):
                # A stale verdict (from before it became a child) goes too.
                self.set_option("@agent_settle", "park")
                self.set_option(opt, val)
                w = self.stop("**SAFE TO SETTLE**")
                self.assertNotIn("@agent_settle", w)
                s = json.loads(self.state.read_text())
                s["windows"]["@7"].pop(opt, None)
                self.state.write_text(json.dumps(s))


if __name__ == "__main__":
    unittest.main()
