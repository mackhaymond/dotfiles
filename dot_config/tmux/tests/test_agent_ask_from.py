"""ASKER GATE: @agent_ask_from and the heartbeat's needs-input re-arm.

PostToolUse (the `heartbeat` mode) fires for every agent in a Claude session,
subagents included. Until 2026-10-21 any of them re-armed `running` over the
main agent's open question: a background subagent's tool call turned an
AskUserQuestion's yellow into "working" while the question was still on
screen. Now needs-approval records who asked (@agent_ask_from: the payload's
agent_id, or "main") and, while the window is needs-input, the heartbeat
re-arms only for that agent - found by peeking at the head of the payload,
where Claude Code puts agent_id (before hook_event_name and the megabytes of
tool_response).

Drives the real script against a real, private tmux server (`tmux -L
<unique> -f /dev/null`, killed and its socket removed in tearDown), with the
same thin wrapper and stubs as test_agent_state_notice: no client is ever
attached, `#{window_active_clients}` answers $FAKE_ACTIVE_CLIENTS, lsappinfo
and notifyutil are stubbed. Payloads are built in Claude Code's own key
order and compact separators (JSON.stringify), see payload().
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

import test_agent_state_notice as sn

REAL_TMUX = sn.REAL_TMUX
MAIN = None   # payload(agent=MAIN): the main agent (no agent_id key at all)


def payload(event, agent=MAIN, compact=True, **rest):
    """A hook payload as Claude Code 2.1.306 serializes it: the base fields
    (wu()) first - agent_id among them, only for a subagent - then
    hook_event_name and the event's own fields."""
    d = {"session_id": "11111111-2222-3333-4444-555555555555",
         "transcript_path": "/Users/x/.claude/projects/-work/11111111.jsonl",
         "cwd": "/work/project",
         "permission_mode": "default"}
    if agent is not MAIN:
        d["agent_id"] = agent
        d["agent_type"] = "general-purpose"
    d["hook_event_name"] = event
    d.update(rest)
    return json.dumps(d, separators=(",", ":")) if compact else json.dumps(d, indent=2)


def post_tool_use(agent=MAIN, tool="Bash", tool_input=None, response="ok", **kw):
    return payload("PostToolUse", agent, tool_name=tool,
                   tool_input=tool_input if tool_input is not None else {"command": "ls"},
                   tool_response=response, tool_use_id="toolu_01", duration_ms=12, **kw)


def ask(agent=MAIN):
    return payload("PermissionRequest", agent, tool_name="AskUserQuestion",
                   tool_input={"questions": [{"question": "Which branch?", "options": []}]})


def perm(agent=MAIN, command="git push"):
    return payload("PermissionRequest", agent, tool_name="Bash", tool_input={"command": command})


def notification():
    # Claude builds the Notification without an agent context: never an agent_id.
    return payload("Notification", MAIN, message="Claude needs your permission to use Bash",
                   notification_type="permission_prompt")


@unittest.skipUnless(REAL_TMUX, "tmux executable required")
class AskerGateTests(sn.IndicatorNoticeTests):
    # The harness only (private server, stubs, env), not its test methods.
    for _n in [n for n in dir(sn.IndicatorNoticeTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def setUp(self):
        super().setUp()
        # `running` composes a title, whose detached condenser would call the
        # real copilot (it unpacks itself into $HOME): a stub that fails.
        sn.write_exe(self.bin / "copilot", "#!/bin/sh\nexit 1\n")

    def raw(self, mode, stdin):
        r = subprocess.run(["bash", str(self.script), mode, "claude"], input=stdin, text=True,
                           capture_output=True, env=self.env, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    def state(self):
        return self.opt("@agent_state")

    def start_turn(self):
        self.raw("running", payload("UserPromptSubmit", prompt="main task", prompt_id="p1"))
        self.assertEqual(self.state(), "running")

    # --- the reported bug ---

    def test_main_question_survives_a_subagents_heartbeat(self):
        self.start_turn()
        self.raw("needs-approval", ask())
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual(self.opt("@agent_detail_kind"), "ask")
        self.assertEqual(self.opt("@agent_ask_from"), "main")
        since = self.opt("@agent_since")
        # A background subagent keeps working: its PostToolUse, with a
        # tool_response far past the 8 KB peek and the 64 KB pipe buffer.
        self.raw("heartbeat", post_tool_use("a4f9c2e1d0b3", response="x" * 300_000))
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual(self.opt("@agent_since"), since)
        self.assertEqual(self.opt("@agent_ask_from"), "main")
        # The answer: AskUserQuestion's own PostToolUse, from the main agent.
        self.raw("heartbeat", post_tool_use(tool="AskUserQuestion", tool_input={"questions": []}))
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_main_heartbeat_rearms_its_own_gate(self):
        self.start_turn()
        self.raw("needs-approval", perm())
        self.raw("heartbeat", post_tool_use(response="y" * 50_000))
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    # --- a subagent's own gate ---

    def test_subagent_gate_rearms_only_for_that_subagent(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111"))
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
        self.raw("heartbeat", post_tool_use("bbbb2222"))
        self.assertEqual(self.state(), "needs-input", "another subagent's tool call")
        self.raw("heartbeat", post_tool_use())
        self.assertEqual(self.state(), "needs-input", "the main agent's tool call")
        self.raw("heartbeat", post_tool_use("aaaa1111"))
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_notification_twin_keeps_the_askers_id(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111"))
        self.raw("needs-approval", notification())
        self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
        self.assertEqual(self.opt("@agent_detail_kind"), "perm")
        self.raw("heartbeat", post_tool_use("bbbb2222"))
        self.assertEqual(self.state(), "needs-input")

    def test_permission_request_losing_the_race_still_records_the_asker(self):
        # The twin lands first: a gate with no asker yet (the old rule).
        self.start_turn()
        self.raw("needs-approval", notification())
        self.assertEqual(self.state(), "needs-input")
        self.assertFalse(self.has_opt("@agent_ask_from"))
        # Its PermissionRequest lands second, on the standing gate: recorded,
        # and from then on only that subagent re-arms.
        self.raw("needs-approval", perm("cccc3333"))
        self.assertEqual(self.opt("@agent_ask_from"), "cccc3333")
        self.assertEqual(self.opt("@agent_detail_kind"), "perm")
        self.raw("heartbeat", post_tool_use("bbbb2222"))
        self.raw("heartbeat", post_tool_use())
        self.assertEqual(self.state(), "needs-input")
        self.raw("heartbeat", post_tool_use("cccc3333"))
        self.assertEqual(self.state(), "running")

    def test_notification_alone_keeps_the_old_rule(self):
        self.start_turn()
        self.raw("needs-approval", notification())
        self.raw("heartbeat", post_tool_use("bbbb2222"))
        self.assertEqual(self.state(), "running")

    # --- the main agent's Stop and a subagent's gate ---

    def test_main_stop_leaves_a_subagents_gate_standing(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111", command="make deploy"))
        since = self.opt("@agent_since")
        self.raw("done", payload("Stop", last_assistant_message="Main is done."))
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual(self.opt("@agent_since"), since)
        self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
        self.assertEqual((self.opt("@agent_detail_kind"), self.opt("@agent_detail")),
                         ("perm", "Bash make deploy"))
        # Held like background work: the turn's result and owner recorded.
        self.assertTrue(self.opt("@agent_turn_result").endswith(" loud"))
        self.assertEqual(self.opt("@agent_bg_owner"), "user")
        # Another agent's tool call still leaves it; the asker's re-arms the
        # running that a held Stop stands on (the watcher drains it later).
        self.raw("heartbeat", post_tool_use("bbbb2222"))
        self.assertEqual(self.state(), "needs-input")
        self.raw("heartbeat", post_tool_use("aaaa1111"))
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_harness_turn_leaves_a_subagents_gate_standing(self):
        # 2026-12-04, agent T: a subagent's gate at 16:48, then ANOTHER
        # subagent's hand-back (a harness-injected UserPromptSubmit) at 16:54
        # turned it `running`, so it never showed as NEEDS YOU.
        wakeups = [
            "Another Claude session sent a message:\n<agent-message from=\"a39b5920\">\n"
            "[Subagent hand-back] done\n</agent-message>",
            "<task-notification>\n<task-id>bbbb2222</task-id>\n</task-notification>",
        ]
        for i, prompt in enumerate(wakeups):
            self.start_turn()
            self.raw("needs-approval", perm("aaaa1111", command="make deploy"))
            since = self.opt("@agent_since")
            self.raw("running", payload("UserPromptSubmit", prompt=prompt, prompt_id="w%d" % i))
            self.assertEqual(self.state(), "needs-input", prompt[:30])
            self.assertEqual(self.opt("@agent_since"), since)
            self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
            self.assertEqual((self.opt("@agent_detail_kind"), self.opt("@agent_detail")),
                             ("perm", "Bash make deploy"))
            # The asker's answer still re-arms.
            self.raw("heartbeat", post_tool_use("aaaa1111"))
            self.assertEqual(self.state(), "running")
            self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_harness_turn_still_leaves_a_main_gate(self):
        # The main agent's own gate: a wake-up turn means the main agent moved
        # on, as before.
        self.start_turn()
        self.raw("needs-approval", perm())
        self.raw("running", payload("UserPromptSubmit", prompt="<task-notification>\n</task-notification>",
                                    prompt_id="w9"))
        self.assertEqual(self.state(), "running")

    def test_held_stop_detail_returns_when_the_gate_ends(self):
        # Its reply waits in @agent_held_detail while the gate shows; the
        # asker's answer lands the window where the held Stop would have.
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111", command="make deploy"))
        self.raw("done", payload("Stop", last_assistant_message="Main is done."))
        self.assertEqual(self.opt("@agent_detail_kind"), "perm")
        self.assertEqual(self.opt("@agent_held_detail"), "done\tMain is done.")
        self.raw("heartbeat", post_tool_use("aaaa1111"))
        self.assertEqual(self.state(), "running")
        self.assertEqual((self.opt("@agent_detail_kind"), self.opt("@agent_detail")),
                         ("done", "Main is done."))
        self.assertFalse(self.has_opt("@agent_held_detail"))

    def test_held_stop_keeps_an_agent_turns_notify_user_reason(self):
        # An agent-originated turn that flagged Mack (notify_user) ends while
        # a subagent's gate stands: its reason is kept for when the gate ends,
        # also when the gate was seen first (idle + pending, consumed by its
        # answer).
        self.start_turn()
        self.set_opt("@agent_turn_origin", "agent p9 peer")
        self.set_opt("@agent_for_user", "1792600000 Please review the deploy")
        self.raw("needs-approval", perm("aaaa1111"))
        self.raw("done", payload("Stop", prompt_id="p9", last_assistant_message="reply to peer"))
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual(self.opt("@agent_held_detail"), "done\tPlease review the deploy")
        self.clear_current()
        self.assertEqual(self.state(), "idle")
        self.raw("heartbeat", post_tool_use("aaaa1111", tool_input={"command": "git push"}))
        self.assertEqual(self.state(), "running")
        self.assertEqual(self.opt("@agent_detail"), "Please review the deploy")
        self.assertFalse(self.has_opt("@agent_held_detail"))

    def test_a_new_prompt_drops_the_held_detail(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111"))
        self.raw("done", payload("Stop", last_assistant_message="Main is done."))
        self.raw("running", payload("UserPromptSubmit", prompt="next", prompt_id="p2"))
        self.assertFalse(self.has_opt("@agent_held_detail"))
        self.assertEqual(self.opt("@agent_detail"), "next")

    # --- subagent-stop (SubagentStop; not wired in settings.json yet) ---

    def test_subagent_stop_ends_only_its_own_gate(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111"))
        self.raw("done", payload("Stop", last_assistant_message="Main is done."))
        self.raw("subagent-stop", payload("SubagentStop", "bbbb2222"))
        self.assertEqual(self.state(), "needs-input")
        self.raw("subagent-stop", payload("SubagentStop", MAIN))
        self.assertEqual(self.state(), "needs-input")
        self.raw("subagent-stop", payload("SubagentStop", "aaaa1111"))
        self.assertEqual(self.state(), "running")
        self.assertEqual(self.opt("@agent_detail"), "Main is done.")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_subagent_stop_is_inert_off_its_gate(self):
        self.start_turn()
        self.raw("failed", payload("StopFailure", error="overloaded"))
        self.raw("subagent-stop", payload("SubagentStop", "aaaa1111"))
        self.assertEqual(self.state(), "failed")
        self.raw("needs-approval", ask())   # main's own gate
        self.raw("subagent-stop", payload("SubagentStop", "aaaa1111"))
        self.assertEqual(self.state(), "needs-input")
        self.clear_current()
        self.raw("subagent-stop", payload("SubagentStop", "aaaa1111"))
        self.assertEqual(self.state(), "idle")
        self.assertTrue(self.opt("@agent_pending"))

    def test_main_stop_ends_its_own_or_an_unrecorded_gate(self):
        for raise_gate in (lambda: self.raw("needs-approval", ask()),
                           lambda: self.raw("needs-approval", notification())):
            self.start_turn()
            raise_gate()
            self.raw("done", payload("Stop", last_assistant_message="ok"))
            self.assertEqual(self.state(), "done")
            self.assertFalse(self.has_opt("@agent_ask_from"))
            self.assertFalse(self.has_opt("@agent_bg_owner"))

    # --- where the id is read from ---

    def test_only_the_top_level_agent_id_counts(self):
        self.start_turn()
        self.raw("needs-approval", perm())
        # The main agent's tool call whose INPUT object has its own agent_id
        # key, and whose response string quotes one: still the main agent.
        self.raw("heartbeat", post_tool_use(tool="mcp__x__poke", tool_input={"agent_id": "zzzz"},
                                            response='{"agent_id":"qqqq"}'))
        self.assertEqual(self.state(), "running")

    def test_whitespace_in_the_payload(self):
        self.start_turn()
        self.raw("needs-approval", perm())
        self.raw("heartbeat", payload("PostToolUse", "dddd4444", compact=False, tool_name="Bash",
                                      tool_input={"command": "ls"}, tool_response="ok"))
        self.assertEqual(self.state(), "needs-input")

    def test_legacy_needs_input_without_an_asker_keeps_the_old_rule(self):
        # A window that went yellow before this deploy has no @agent_ask_from:
        # any tool call re-arms, as before (a gate nobody can end would stand).
        self.start_turn()
        self.set_opt("@agent_state", "needs-input")
        self.raw("heartbeat", post_tool_use("eeee5555"))
        self.assertEqual(self.state(), "running")

    def test_empty_or_unreadable_stdin_is_main(self):
        self.start_turn()
        self.raw("needs-approval", perm())
        self.raw("heartbeat", "")
        self.assertEqual(self.state(), "running")

    # --- every other path, as before ---

    def test_leaving_needs_input_drops_the_asker(self):
        for leave in (lambda: self.clear_current(),
                      lambda: self.raw("running", payload("UserPromptSubmit", prompt="next", prompt_id="p2")),
                      lambda: self.raw("failed", payload("StopFailure", error="overloaded")),
                      lambda: self.raw("idle", payload("SessionStart", source="resume"))):
            self.start_turn()
            self.raw("needs-approval", perm("aaaa1111"))
            self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
            leave()
            self.assertNotEqual(self.state(), "needs-input")
            self.assertFalse(self.has_opt("@agent_ask_from"))
        self.raw("needs-approval", perm("aaaa1111"))
        self.raw("clear", payload("SessionEnd", reason="other"))
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_running_failed_and_pending_are_unchanged(self):
        self.start_turn()
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assertEqual(self.state(), "running")
        self.raw("failed", payload("StopFailure", error="overloaded"))
        self.raw("heartbeat", post_tool_use())
        self.assertEqual(self.state(), "running")
        # A seen prompt (idle + @agent_pending) no gate is listed for (its
        # dialog went with no hook, and the watcher took it off) re-arms on
        # the next heartbeat, whoever's.
        self.raw("needs-approval", ask())
        self.clear_current()
        self.assertEqual(self.state(), "idle")
        self.assertTrue(self.opt("@agent_pending"))
        self.set_opt("@agent_prompt_open", "")
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_pending"))
        # Bare idle/done stay inert.
        self.raw("done", payload("Stop", last_assistant_message="ok"))
        self.raw("heartbeat", post_tool_use())
        self.assertEqual(self.state(), "done")

    # --- a seen gate (idle + @agent_pending) whose dialog is still up ---

    def claude_status(self, status):
        """What Claude's own session file says, as agent-status reports it."""
        exe = self.home / "agent-status-stub"
        sn.write_exe(exe, '#!/bin/sh\n[ "$1 $3 $4" = "get --field harness_record.status" ] && echo %s\n' % status)
        self.env["AGENT_STATUS_BIN"] = str(exe)

    def seen(self, stdin):
        self.start_turn()
        self.raw("needs-approval", stdin)
        self.clear_current()
        self.assert_still_asking()

    def assert_still_asking(self):
        self.assertEqual(self.state(), "idle")
        self.assertTrue(self.opt("@agent_pending"))

    def assert_resumed(self):
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_pending"))

    def test_a_subagents_heartbeat_leaves_mains_seen_gate(self):
        # 2026-12-22: 2 of 6 permission prompts were cleared unanswered.
        self.seen(perm())
        was = {o: self.opt(o) for o in ("@agent_pending", "@agent_since", "@agent_prompt_nonce",
                                        "@agent_prompt_open", "@agent_detail")}
        self.raw("heartbeat", post_tool_use("ffff6666", response="x" * 300_000))
        self.assert_still_asking()
        self.assertEqual({o: self.opt(o) for o in was}, was)
        # The gated tool itself proceeds: answered.
        self.claude_status("waiting")   # (a lagging status can't hold it)
        self.raw("heartbeat", post_tool_use(tool_input={"command": "git push"}))
        self.assert_resumed()

    def test_a_subagents_seen_gate_waits_for_its_own_call(self):
        self.seen(perm("aaaa1111"))
        self.raw("heartbeat", post_tool_use("bbbb2222", tool_input={"command": "git push"}))
        self.raw("heartbeat", post_tool_use())
        self.assert_still_asking()
        self.raw("heartbeat", post_tool_use("aaaa1111", tool_input={"command": "git push"}))
        self.assert_resumed()

    def age_gates(self, secs):
        """Every listed gate minted SECS ago (opt() strips the leading space)."""
        es = [e.rsplit("@", 1) for e in self.opt("@agent_prompt_open").split()]
        self.set_opt("@agent_prompt_open", "".join(" %s@%d" % (e, int(at) - secs) for e, at in es))

    def test_a_parallel_call_of_the_asker_leaves_its_seen_gate(self):
        self.seen(perm())
        # Just up: Claude's status can lag it, so it is not believed yet.
        self.claude_status("busy")
        self.raw("heartbeat", post_tool_use(tool_input={"command": "ls"}))
        self.assert_still_asking()
        self.age_gates(30)
        self.claude_status("waiting")
        self.raw("heartbeat", post_tool_use(tool_input={"command": "ls"}))
        self.assert_still_asking()
        self.assertTrue(self.opt("@agent_prompt_nonce"))

    def test_the_askers_next_call_after_a_denial_resumes(self):
        # Denied with feedback, or allowed with its input changed on the way:
        # no call matches the gate, and Claude is not waiting.
        for status in ("busy", None):
            with self.subTest(status=status):
                self.env.pop("AGENT_STATUS_BIN", None)
                self.seen(perm())
                self.age_gates(30)
                if status:
                    self.claude_status(status)
                self.raw("heartbeat", post_tool_use(tool_input={"command": "git push --dry-run"}))
                self.assert_resumed()
                self.assertEqual(self.opt("@agent_prompt_open"), "")
                self.assertFalse(self.has_opt("@agent_prompt_nonce"))

    def test_a_denied_gate_of_main_leaves_a_subagents(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111", command="make a"))
        self.raw("needs-approval", perm(command="make b"))
        self.clear_current()
        self.age_gates(30)
        self.claude_status("busy")
        self.raw("heartbeat", post_tool_use(tool_input={"command": "ls"}))
        self.assert_still_asking()

    def test_a_stuck_agent_status_does_not_hold_the_hook(self):
        self.seen(perm())
        self.age_gates(30)
        exe = self.home / "agent-status-stub"
        pid = self.home / "stub.pid"
        sn.write_exe(exe, '#!/bin/sh\necho $$ > "%s"\nexec sleep 8\n' % pid)
        self.env["AGENT_STATUS_BIN"] = str(exe)
        t = time.monotonic()
        self.raw("heartbeat", post_tool_use(tool_input={"command": "ls"}))
        self.assertLess(time.monotonic() - t, 5)
        self.assert_resumed()
        # ...and is not left behind.
        end = time.monotonic() + 2
        while time.monotonic() < end and subprocess.run(["/bin/kill", "-0", pid.read_text().strip()],
                                                        capture_output=True).returncode == 0:
            time.sleep(0.05)
        self.assertNotEqual(subprocess.run(["/bin/kill", "-0", pid.read_text().strip()],
                                           capture_output=True).returncode, 0)

    def test_an_old_gate_holds_only_while_claude_says_waiting(self):
        # Its status unknown, a dismissed dialog must not hold the tab for good.
        def stop():
            self.raw("done", payload("Stop", last_assistant_message="ok"))
        def call():
            self.raw("heartbeat", post_tool_use())
        for event, over in ((call, "running"), (stop, "done")):
            for status, held in (("waiting", True), (None, False), ("busy", False)):
                with self.subTest(over=over, status=status):
                    self.env.pop("AGENT_STATUS_BIN", None)
                    self.raw("idle", payload("SessionStart", source="startup"))
                    self.seen(perm("aaaa1111"))
                    self.age_gates(700)
                    if status:
                        self.claude_status(status)
                    event()
                    if held:
                        self.assert_still_asking()
                    else:
                        self.assertEqual(self.state(), over)
                        self.assertFalse(self.has_opt("@agent_pending"))

    def test_mains_stop_and_a_wakeup_leave_a_subagents_seen_gate(self):
        for status in ("waiting", None):
            with self.subTest(status=status):
                self.env.pop("AGENT_STATUS_BIN", None)
                self.seen(perm("aaaa1111", command="make deploy"))
                if status:
                    self.claude_status(status)
                nonce = self.opt("@agent_prompt_nonce")
                self.raw("running", payload("UserPromptSubmit", prompt_id="w1",
                                            prompt="<task-notification>\n</task-notification>"))
                self.assert_still_asking()
                self.raw("done", payload("Stop", last_assistant_message="Main is done."))
                self.assert_still_asking()
                self.assertEqual(self.opt("@agent_prompt_nonce"), nonce)
                self.assertEqual((self.opt("@agent_detail_kind"), self.opt("@agent_detail")),
                                 ("perm", "Bash make deploy"))
                self.assertEqual(self.opt("@agent_held_detail"), "done\tMain is done.")
                self.assertTrue(self.opt("@agent_bg_owner"))
                # Answered: where that Stop would have landed.
                self.raw("heartbeat", post_tool_use("aaaa1111", tool_input={"command": "make deploy"}))
                self.assert_resumed()
                self.assertEqual(self.opt("@agent_detail"), "Main is done.")

    def test_mains_stop_publishes_the_seen_subagents_gate_it_leaves_alone(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111", command="make a"))
        self.raw("needs-approval", perm(command="make b"))
        self.clear_current()
        self.assertFalse(self.has_opt("@agent_prompt_nonce"))   # two open
        self.raw("done", payload("Stop", last_assistant_message="ok"))
        self.assert_still_asking()
        self.assertIn(self.opt("@agent_prompt_nonce"), self.opt("@agent_prompt_open"))
        self.assertTrue(self.opt("@agent_prompt_nonce"))

    def test_a_seen_subagent_gate_that_is_over_holds_no_stop_and_macks_prompt_ends_one(self):
        self.seen(perm("aaaa1111"))
        self.claude_status("idle")      # denied; the watcher has not dropped it yet
        self.raw("done", payload("Stop", last_assistant_message="ok"))
        self.assertEqual(self.state(), "done")
        self.claude_status("waiting")
        self.seen(perm("aaaa1111"))
        self.raw("running", payload("UserPromptSubmit", prompt="next", prompt_id="p3"))
        self.assert_resumed()

    def test_one_of_two_seen_gates_answered_leaves_the_other(self):
        self.start_turn()
        self.raw("needs-approval", perm("aaaa1111", command="make a"))
        self.raw("needs-approval", perm(command="make b"))
        self.clear_current()
        self.raw("heartbeat", post_tool_use(tool_input={"command": "make b"}))
        self.assert_still_asking()
        self.raw("heartbeat", post_tool_use("aaaa1111", tool_input={"command": "make a"}))
        self.assert_resumed()

    def test_claudes_own_waiting_holds_a_seen_gate_nothing_names(self):
        self.seen(notification())       # a dialog with no PermissionRequest
        self.claude_status("waiting")
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assert_still_asking()
        self.set_opt("@agent_prompt_open", "")
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assert_still_asking()
        self.claude_status("busy")
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assert_resumed()

    def test_a_blocked_stops_record_does_not_run_over_a_seen_gate(self):
        t = self.root / "t.jsonl"
        t.write_text('{"message":{"role":"user","content":"Stop hook feedback:\\nunfinished"}}\n')
        self.seen(perm())
        d = dict(json.loads(post_tool_use()), transcript_path=str(t))
        self.raw("heartbeat", json.dumps(d, separators=(",", ":")))
        self.assert_still_asking()

    def test_a_harness_with_no_gate_cleanup_keeps_the_askers_rule(self):
        # Nothing takes a denied gate off another harness's list: a stale one
        # must not hold the tab, only the newest gate's asker counts.
        def grok(sub=None):
            return json.dumps(dict({"toolName": "x"}, **({"subagentType": sub} if sub else {})))
        now = str(int(time.time()))
        self.set_opt("@agent_kind", "grok")
        for who, resumed in ((None, False), ("explore", True)):
            self.set_opt("@agent_state", "idle")
            self.set_opt("@agent_pending", now)
            self.set_opt("@agent_prompt_open", " explore~-.%s@2 main~-.%s@1" % ("a" * 16, "b" * 16))
            r = subprocess.run(["bash", str(self.script), "heartbeat", "grok"], input=grok(who),
                               text=True, capture_output=True, env=self.env, timeout=15)
            self.assertEqual(r.returncode, 0, r.stderr)
            (self.assert_resumed if resumed else self.assert_still_asking)()

    def test_failed_is_rearmed_by_main_only(self):
        # The main turn died (529) while a background subagent works on: its
        # tool calls - PostToolUse, PostToolUseFailure - must not turn the red
        # back into `running` (FAILED IS MAIN'S). Main's own does.
        self.start_turn()
        self.raw("failed", payload("StopFailure", error="overloaded"))
        self.raw("heartbeat", post_tool_use("ffff6666"))
        self.assertEqual(self.state(), "failed")
        self.raw("heartbeat", post_tool_use())
        self.assertEqual(self.state(), "running")

    def test_viewed_prompt_writes_no_asker(self):
        # Lands in front of Mack's eyes: discharged to idle + pending at once.
        self.start_turn()
        env = dict(self.env, FAKE_FRONT="wez", FAKE_ACTIVE_CLIENTS="1")
        r = subprocess.run(["bash", str(self.script), "needs-approval", "claude"], input=ask("aaaa1111"),
                           text=True, capture_output=True, env=env, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state(), "idle")
        self.assertFalse(self.has_opt("@agent_ask_from"))

    def test_heartbeat_drains_a_huge_payload(self):
        # Written the way Claude writes it: the whole payload, then EOF. The
        # drain must really read the pipe (`<&0`; the bare `( cat & )` that
        # stood before read /dev/null), so the writer never gets EPIPE - and
        # the hook must not wait for it. 4 MB is far past the 64 KB pipe
        # buffer, so a hook that exits without draining always breaks the
        # pipe under the write. Both the running path and the needs-input
        # path (which reads 8 KB first) are checked.
        self.start_turn()
        big = post_tool_use("ffff6666", response="z" * 4_000_000).encode()
        for setup in (lambda: None, lambda: self.raw("needs-approval", perm())):
            setup()
            t = time.monotonic()
            p = subprocess.Popen(["bash", str(self.script), "heartbeat", "claude"],
                                 stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, env=self.env)
            try:
                p.stdin.write(big)
                p.stdin.close()
            except BrokenPipeError:
                self.fail("the hook left its stdin undrained (EPIPE on the writer)")
            finally:
                self.assertEqual(p.wait(timeout=15), 0)
            self.assertLess(time.monotonic() - t, 5)


if __name__ == "__main__":
    unittest.main()
