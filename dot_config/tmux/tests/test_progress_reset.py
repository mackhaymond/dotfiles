"""@agent_progress ("<pct> <epoch> <turn_start> <until> <label>", the agent's
own % done toward handing back, written by tmux-mcp's `progress` tool and
agent-progress) is unset by agent-tab-indicator.sh when MACK submits his own
prompt (p_mack, and not the native auto-continuation: @thread_at's test), in
set_state's one command list, next to the @agent_turn_start stamp. A peer's
message, a harness wake-up, a /loop or schedule wake-up and the `system`
auto-continuation keep it. clear_state (SessionEnd) unsets it too.

Drives the real indicator against a private `tmux -L <unique> -f /dev/null`
server (test_agent_origin's OriginHarness, killed in cleanup). Run with
unittest or pytest.
"""
import unittest

import test_agent_origin as ao

REPORT = "40 1796400000 1796399000 - running tests"


class ProgressResetTests(ao.OriginHarness):
    def seed(self):
        self.set_opt("@agent_progress", REPORT)
        self.assertEqual(self.opt("@agent_progress"), REPORT)

    def source_prompt(self, src, pid, text="keep going"):
        payload = {"session_id": "s1", "cwd": str(self.root), "hook_event_name": "UserPromptSubmit",
                   "prompt": text, "prompt_id": pid, "source": src,
                   "transcript_path": str(self.transcript)}
        self.hook("running", "claude", payload=payload)

    def test_macks_prompt_clears_it(self):
        self.seed()
        self.prompt("fix the parser", "p1")
        self.assertEqual(self.opt("@agent_state"), "running")
        self.assertFalse(self.has("@agent_progress"))
        self.assertRegex(self.opt("@agent_turn_start"), r"^\d+$")

    def test_macks_prompt_keeps_it_while_work_is_out(self):
        for n, opt in enumerate(("@agent_workflow", "@agent_pending")):
            self.seed()
            self.set_opt(opt, "1")
            self.prompt("thanks", f"k{n}")
            self.assertEqual(self.opt("@agent_progress"), REPORT, opt)
            self.set_opt(opt, "")
        self.prompt("next thing", "k-after")
        self.assertFalse(self.has("@agent_progress"))

    def test_mack_typing_mid_turn_clears_it(self):
        self.prompt("first", "p1")
        self.seed()
        self.prompt("and also this", "p1")
        self.assertFalse(self.has("@agent_progress"))

    def test_user_source_clears_it(self):
        self.seed()
        self.source_prompt("user", "u1")
        self.assertFalse(self.has("@agent_progress"))

    def test_verified_peer_message_keeps_it(self):
        self.set_opt("@agent_state", "idle")
        self.seed()
        self.prompt(self.deliver("please rerun the suite"), "p1")
        self.assertEqual(self.opt("@agent_turn_origin"), "agent p1 peer")
        self.assertEqual(self.opt("@agent_progress"), REPORT)

    def test_unverified_peer_opener_keeps_it(self):
        self.seed()
        self.prompt("[message from @ghost] do the thing", "p1")
        self.assertEqual(self.opt("@agent_progress"), REPORT)

    def test_harness_wakeup_keeps_it(self):
        self.prompt("mine", "p1")
        self.stop("p1")
        self.seed()
        self.prompt("<task-notification>\n<task-id>b1</task-id></task-notification>", "w1")
        self.assertEqual(self.opt("@agent_progress"), REPORT)

    def test_loop_schedule_poll_and_system_keep_it(self):
        self.seed()
        for i, src in enumerate(("loop_wakeup", "schedule_wakeup", "poll_event", "system")):
            self.source_prompt(src, "l%d" % i)
            self.assertEqual(self.opt("@agent_progress"), REPORT, src)

    def test_session_end_clears_it(self):
        self.prompt("mine", "p1")
        self.stop("p1")
        self.seed()
        payload = {"session_id": "s1", "cwd": str(self.root), "hook_event_name": "SessionEnd",
                   "reason": "exit", "transcript_path": str(self.transcript)}
        self.hook("clear", "claude", payload=payload)
        self.assertFalse(self.has("@agent_state"))
        self.assertFalse(self.has("@agent_progress"))


if __name__ == "__main__":
    unittest.main()
