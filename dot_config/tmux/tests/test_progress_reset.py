"""@agent_progress ("<pct> <epoch> <turn_start> <until> <label>", the agent's
own % done toward handing back, written by tmux-mcp's `progress` tool and
agent-progress) is unset by agent-tab-indicator.sh when MACK submits his own
prompt (p_mack, and not the native auto-continuation: @thread_at's test), in
set_state's one command list, next to the @agent_turn_start stamp. A peer's
message, a harness wake-up, a /loop or schedule wake-up and the `system`
auto-continuation keep it. clear_state (SessionEnd) unsets it too. Its ETR
deadline, @agent_progress_eta, goes and stays with it every time.

Drives the real indicator against a private `tmux -L <unique> -f /dev/null`
server (test_agent_origin's OriginHarness, killed in cleanup). Run with
unittest or pytest.
"""
import unittest

import test_agent_origin as ao

REPORT = "40 1796400000 1796399000 - running tests"
ETA = "1796400720"


class ProgressResetTests(ao.OriginHarness):
    def seed(self):
        # (With tmux-mcp's seed mark, @agent_progress_seed: it travels with
        # the two, unset wherever they are.)
        self.set_opt("@agent_progress", REPORT)
        self.set_opt("@agent_progress_eta", ETA)
        self.set_opt("@agent_progress_seed", "1")
        self.assert_kept()

    def assert_cleared(self):
        self.assertFalse(self.has("@agent_progress"))
        self.assertFalse(self.has("@agent_progress_eta"))
        self.assertFalse(self.has("@agent_progress_seed"))

    def assert_kept(self, msg=None):
        self.assertEqual(self.opt("@agent_progress"), REPORT, msg)
        self.assertEqual(self.opt("@agent_progress_eta"), ETA, msg)
        self.assertEqual(self.opt("@agent_progress_seed"), "1", msg)

    def source_prompt(self, src, pid, text="keep going"):
        payload = {"session_id": "s1", "cwd": str(self.root), "hook_event_name": "UserPromptSubmit",
                   "prompt": text, "prompt_id": pid, "source": src,
                   "transcript_path": str(self.transcript)}
        self.hook("running", "claude", payload=payload)

    def test_macks_prompt_clears_it(self):
        self.seed()
        self.prompt("fix the parser", "p1")
        self.assertEqual(self.opt("@agent_state"), "running")
        self.assert_cleared()
        self.assertRegex(self.opt("@agent_turn_start"), r"^\d+$")

    def test_macks_prompt_keeps_it_while_work_is_out(self):
        for n, opt in enumerate(("@agent_workflow", "@agent_pending")):
            self.seed()
            self.set_opt(opt, "1")
            self.prompt("thanks", f"k{n}")
            self.assert_kept(opt)
            self.set_opt(opt, "")
        self.prompt("next thing", "k-after")
        self.assert_cleared()

    def test_mack_typing_mid_turn_clears_it(self):
        self.prompt("first", "p1")
        self.seed()
        self.prompt("and also this", "p1")
        self.assert_cleared()

    def test_user_source_clears_it(self):
        self.seed()
        self.source_prompt("user", "u1")
        self.assert_cleared()

    def test_verified_peer_message_keeps_it(self):
        self.set_opt("@agent_state", "idle")
        self.seed()
        self.prompt(self.deliver("please rerun the suite"), "p1")
        self.assertEqual(self.opt("@agent_turn_origin"), "agent p1 peer")
        self.assert_kept()

    def test_unverified_peer_opener_keeps_it(self):
        self.seed()
        self.prompt("[message from @ghost] do the thing", "p1")
        self.assert_kept()

    def test_harness_wakeup_keeps_it(self):
        self.prompt("mine", "p1")
        self.stop("p1")
        self.seed()
        self.prompt("<task-notification>\n<task-id>b1</task-id></task-notification>", "w1")
        self.assert_kept()

    def test_loop_schedule_poll_and_system_keep_it(self):
        self.seed()
        for i, src in enumerate(("loop_wakeup", "schedule_wakeup", "poll_event", "system")):
            self.source_prompt(src, "l%d" % i)
            self.assert_kept(src)

    def test_session_end_clears_it(self):
        self.prompt("mine", "p1")
        self.stop("p1")
        self.seed()
        payload = {"session_id": "s1", "cwd": str(self.root), "hook_event_name": "SessionEnd",
                   "reason": "exit", "transcript_path": str(self.transcript)}
        self.hook("clear", "claude", payload=payload)
        self.assertFalse(self.has("@agent_state"))
        self.assert_cleared()


if __name__ == "__main__":
    unittest.main()
