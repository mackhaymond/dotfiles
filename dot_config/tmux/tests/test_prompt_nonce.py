"""@agent_prompt_nonce / @agent_prompt_input_hash: which gate is on screen.

An answer sent from elsewhere (the phone's Allow / Deny) must reach the prompt
it was drawn for and no other. @agent_since and @agent_detail can't say which:
a look at the tab moves the first, and two gates can share the second. So
every gate gets a nonce (PROMPT CORE in agent-core-lib.sh): a look keeps it,
the gate's end unsets it, and while two gates are open there is none, because
nobody can say which dialog is up.

PromptNonceTests drives the real indicator against a real, private tmux server
(test_agent_state_notice's harness). WatcherTests runs the real watcher on
test_agent_jump_watcher's FAKE tmux; the fake can't expand the formats a mint
uses, so the commands the watcher sent are replayed on a private server too.
"""
import hashlib
import json
import os
import subprocess
import threading
import time
import unittest

import test_agent_ask_from as af
import test_agent_jump_watcher as jw
import test_agent_state_notice as sn
import test_copilot_agy_watcher as aw
import test_watcher_conditional_writes as cw

NONCE, HASH, OPEN = "@agent_prompt_nonce", "@agent_prompt_input_hash", "@agent_prompt_open"
HEX16 = r"^[0-9a-f]{16}$"

FAKE_OWNER = """#!/bin/sh
printf '{"status":"bound","tmux_socket":"%s","pane":"%s","token":"t1","binding_id":"b1"}\\n' "$OWN_SOCKET" "$OWN_PANE"
"""


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()[:32]


def input_hash(tool_input):
    return sha(json.dumps(tool_input, separators=(",", ":"), ensure_ascii=False))


def done(command, agent=af.MAIN, **more):
    """The PostToolUse of the tool call perm(command) asked for."""
    return af.post_tool_use(agent=agent, tool_input=dict({"command": command}, **more))


@unittest.skipUnless(sn.REAL_TMUX, "tmux executable required")
class PromptNonceTests(sn.IndicatorNoticeTests):
    # The harness only, not its test methods.
    for _n in [n for n in dir(sn.IndicatorNoticeTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def setUp(self):
        super().setUp()
        sn.write_exe(self.bin / "copilot", "#!/bin/sh\nexit 1\n")

    def raw(self, mode, stdin, agent="claude", **env):
        r = subprocess.run(["bash", str(self.script), mode, agent], input=stdin, text=True,
                           capture_output=True, env=dict(self.env, **env), timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)

    def gate(self, command="git push", agent=af.MAIN, **env):
        """A gate that must come out as the only one open: its nonce."""
        self.raw("needs-approval", af.perm(agent, command=command), **env)
        n = self.opt(NONCE)
        self.assertRegex(n, HEX16)
        return n

    def assert_no_nonce(self):
        self.assertFalse(self.has_opt(NONCE))
        self.assertFalse(self.has_opt(HASH))

    # --- minted ---

    def test_a_permission_request_mints_a_nonce_and_hashes_the_whole_input(self):
        cmd = 'printf "é %s" ' + "x" * 200
        self.gate(cmd)
        self.assertEqual(self.opt("@agent_state"), "needs-input")
        self.assertEqual(self.opt(HASH), input_hash({"command": cmd}))

    def test_a_question_mints_one_and_its_answered_call_closes_it(self):
        self.raw("needs-approval", af.ask())
        self.assertEqual(self.opt("@agent_detail_kind"), "ask")
        self.assertRegex(self.opt(NONCE), HEX16)
        q = json.loads(af.ask())["tool_input"]
        self.raw("heartbeat", af.post_tool_use(tool="AskUserQuestion",
                                               tool_input=dict(q, answers={"Which branch?": "main"})))
        self.assert_no_nonce()
        self.gate()   # nothing left open: the next gate is alone

    def test_a_gate_landing_while_viewed_mints_one(self):
        self.gate(**self.VIEWING)
        self.assertEqual(self.opt("@agent_state"), "idle")
        self.assertTrue(self.opt("@agent_pending"))

    def test_no_tool_input_means_no_hash(self):
        self.raw("needs-approval", af.payload("PermissionRequest", tool_name="Bash"))
        self.assertRegex(self.opt(NONCE), HEX16)
        self.assertFalse(self.has_opt(HASH))

    def test_grok_and_opencode_gates_mint_and_any_call_of_the_asker_closes_them(self):
        note = json.dumps({"session_id": "s1", "cwd": str(self.root), "hook_event_name": "Notification",
                           "notification_type": "permission_prompt",
                           "message": "Grok needs your permission to use Bash"})
        for agent, stdin in (("grok", note), ("opencode", af.perm())):
            with self.subTest(agent=agent):
                self.raw("needs-approval", stdin, agent=agent)
                self.assertEqual(self.opt("@agent_state"), "needs-input")
                self.assertRegex(self.opt(NONCE), HEX16)
                self.raw("heartbeat", "{}", agent=agent)
                self.assertEqual(self.opt("@agent_state"), "running")
                self.assert_no_nonce()
                self.assertEqual(self.opt(OPEN), "")

    def test_a_codex_gate_mints_and_its_own_call_closes_it(self):
        own = self.home / ".local/bin"
        own.mkdir(parents=True)
        sn.write_exe(own / "codex-terminal-owner", FAKE_OWNER)
        env = dict(OWN_SOCKET=self.socket, OWN_PANE=self.pane)
        self.set_opt("@agent_session_id", "aaaa")
        self.set_opt("@agent_owner_token", "t1")
        # Codex adds its reason to the request, not to the call that follows.
        ask = {"session_id": "aaaa", "cwd": str(self.root), "hook_event_name": "PermissionRequest",
               "tool_name": "Bash", "tool_input": {"command": "touch x", "description": "may I?"}}
        self.raw("needs-approval", json.dumps(ask), agent="codex", **env)
        self.assertEqual(self.opt("@agent_kind"), "codex")
        self.assertRegex(self.opt(NONCE), HEX16)
        self.assertEqual(self.opt(HASH), input_hash({"command": "touch x"}))
        ran = dict(ask, hook_event_name="PostToolUse", tool_input={"command": "touch x"})
        self.raw("heartbeat", json.dumps(ran), agent="codex", **env)
        self.assertEqual((self.opt("@agent_state"), self.opt(OPEN)), ("running", ""))
        self.assert_no_nonce()

    # --- kept ---

    def test_a_look_keeps_it_though_it_restamps_the_window(self):
        n, h, since = self.gate(), self.opt(HASH), self.opt("@agent_since")
        self.clear_current()
        self.assertEqual(self.opt("@agent_state"), "idle")
        self.assertNotEqual(self.opt("@agent_since"), since)   # what the old id was made of
        self.clear_current()
        self.assertEqual((self.opt(NONCE), self.opt(HASH)), (n, h))

    def test_the_notification_twin_keeps_it(self):
        n = self.gate()
        self.raw("needs-approval", af.notification())
        self.assertEqual(self.opt(NONCE), n)
        self.clear_current()
        self.raw("needs-approval", af.notification(), **self.VIEWING)   # still looking at it
        self.assertEqual((self.opt("@agent_state"), self.opt(NONCE)), ("idle", n))

    def test_another_agents_tool_call_keeps_it_looked_at_or_not(self):
        n = self.gate()
        self.raw("heartbeat", af.post_tool_use(agent="sub1"))
        self.assertEqual((self.opt("@agent_state"), self.opt(NONCE)), ("needs-input", n))
        # Looked at, the dialog is still up: the phone can still answer it.
        self.clear_current()
        self.raw("heartbeat", af.post_tool_use(agent="sub1"))
        self.assertEqual((self.opt("@agent_state"), self.opt(NONCE)), ("idle", n))
        self.assertTrue(self.opt("@agent_pending"))
        self.assertIn(n, self.opt(OPEN))

    def test_a_subagents_gate_outlives_the_main_agents_stop(self):
        n = self.gate(agent="sub.1")
        self.raw("done", af.payload("Stop", last_assistant_message="waiting on it"))
        self.assertEqual((self.opt("@agent_state"), self.opt(NONCE)), ("needs-input", n))
        self.raw("subagent-stop", af.payload("SubagentStop", "sub.1"))
        self.assert_no_nonce()
        self.assertEqual(self.opt(OPEN), "")

    def test_a_late_or_different_notification_is_another_dialog(self):
        # A denied (no hook says so), then a dialog with no PermissionRequest.
        def note(message):
            return af.payload("Notification", message=message, notification_type="permission_prompt")
        same = "Claude needs your permission to use Bash"
        for what, message, age, twin in (
                ("twin", same, 6, True),
                ("names no tool", "Claude Code needs your input", 6, True),
                ("names no tool, 2.1.357", "Claude needs your permission", 6, True),
                ("a sandbox dialog", "A sandboxed command needs network access", 1, False),
                ("another tool", "Claude needs your permission to use Fetch", 1, False),
                ("late", same, 30, False)):
            for look in (False, True):
                with self.subTest(what=what, look=look):
                    self.raw("idle", af.payload("SessionStart", source="startup"))
                    n = self.gate()
                    at = self.opt(OPEN).rsplit("@", 1)
                    self.set_opt(OPEN, f" {at[0]}@{int(at[1]) - age}")   # (opt() strips the space)
                    if look:
                        self.clear_current()
                    was = self.opt("@agent_state")
                    self.raw("needs-approval", note(message), **(self.VIEWING if look else {}))
                    self.assertEqual(self.opt("@agent_state"), was)
                    if twin:
                        self.assertEqual(self.opt(NONCE), n)
                    else:
                        self.assert_no_nonce()
                        self.raw("heartbeat", done("git push"))
                        self.assert_no_nonce()

    def test_the_twin_of_an_edit_or_an_mcp_gate_has_another_name(self):
        for tool, shown in (("Edit", "Update"), ("mcp__cua__click", "cua - click (MCP)")):
            with self.subTest(tool=tool):
                self.raw("idle", af.payload("SessionStart", source="startup"))
                self.raw("needs-approval", af.payload("PermissionRequest", tool_name=tool,
                                                      tool_input={"file_path": "/x/y"}))
                n = self.opt(NONCE)
                self.raw("needs-approval", af.payload(
                    "Notification", notification_type="permission_prompt",
                    message=f"Claude needs your permission to use {shown}"))
                self.assertRegex(n, HEX16)
                self.assertEqual(self.opt(NONCE), n)

    # --- two gates open: none ---

    def test_two_open_gates_have_no_nonce_until_one_is_left(self):
        self.gate("make a")
        self.raw("needs-approval", af.perm("sub1", command="make b"))
        self.assert_no_nonce()
        self.raw("heartbeat", done("make a"))          # not the last asker's: still needs-input
        self.assertEqual(self.opt("@agent_state"), "needs-input")
        self.assertRegex(self.opt(NONCE), HEX16)       # one left, and it is b
        self.assertEqual(self.opt(HASH), input_hash({"command": "make b"}))

    def test_an_unrelated_call_does_not_make_a_new_gate_the_only_one(self):
        self.gate("make a")
        self.raw("heartbeat", done("ls"))              # ran beside it; a may still be up
        self.assert_no_nonce()
        self.raw("needs-approval", af.perm(command="make b"))
        self.assertEqual(self.opt("@agent_state"), "needs-input")
        self.assert_no_nonce()

    def test_gates_landing_at_once_never_leave_a_nonce(self):
        ps = [subprocess.Popen(["bash", str(self.script), "needs-approval", "claude"], env=self.env,
                               stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                               text=True) for _ in range(2)]
        for i, p in enumerate(ps):
            p.stdin.write(af.perm(command=f"make {i}"))
            p.stdin.close()
        self.assertEqual([p.wait(timeout=20) for p in ps], [0, 0])
        self.assertEqual(self.opt(OPEN).count("~"), 2)
        self.assert_no_nonce()

    def test_the_same_prompt_again_gets_another_nonce(self):
        shown = "echo " + "a" * 100
        seen = []
        for cmd in (shown + "1", shown + "2", shown + "2"):
            seen.append((self.gate(cmd), self.opt(HASH), self.opt("@agent_detail")))
            self.raw("heartbeat", done(cmd))
        self.assertEqual(len({s[2] for s in seen}), 1)   # one text
        self.assertEqual(len({s[0] for s in seen}), 3)
        self.assertNotEqual(seen[0][1], seen[1][1])      # the detail cut the difference off
        self.assertEqual(seen[1][1], seen[2][1])

    def test_a_notification_raising_a_gate_carries_no_earlier_nonce(self):
        # A dialog with no PermissionRequest (a network request), after a gate
        # Mack looked at: which one is up is unknown.
        self.gate()
        self.clear_current()
        self.raw("needs-approval", af.notification())
        self.assertEqual(self.opt("@agent_state"), "needs-input")
        self.assert_no_nonce()
        self.raw("heartbeat", done("git push"))          # the first gate's end reveals nothing
        self.assert_no_nonce()

    # --- unset ---

    def test_a_turn_end_is_read_after_its_mode_is_rewritten(self):
        # agy's one Stop hook (`done`) is a cancel when it says so: every gate
        # is closed then, a subagent's too; a plain end leaves the subagent's.
        for reason, left in (("USER_CANCELED", ""), ("NO_TOOL_CALL", " sub1~-.%s@1" % ("b" * 16))):
            with self.subTest(reason=reason):
                self.set_opt("@agent_state", "running")
                self.set_opt("@agent_kind", "agy")
                self.set_opt(OPEN, " main~-.%s@1 sub1~-.%s@1" % ("a" * 16, "b" * 16))
                self.raw("done", json.dumps({"conversationId": "c1", "terminationReason": reason,
                                             "fullyIdle": True, "finalModelOutput": "ok"}), agent="agy")
                self.assertNotEqual(self.opt("@agent_state"), "running")
                self.assertEqual(self.opt(OPEN), left.strip())

    def test_the_answer_unsets_it_looked_at_or_not(self):
        for look in (False, True):
            with self.subTest(look=look):
                self.gate()
                if look:
                    self.clear_current()
                self.raw("heartbeat", done("git push"))
                self.assertEqual((self.opt("@agent_state"), self.opt(OPEN)), ("running", ""))
                self.assert_no_nonce()

    def test_every_other_way_out_unsets_it(self):
        for mode, event in (("running", "UserPromptSubmit"), ("done", "Stop"),
                            ("failed", "StopFailure"), ("idle", "SessionStart"),
                            ("clear", "SessionEnd")):
            for look in (False, True):
                with self.subTest(mode=mode, look=look):
                    self.gate()
                    if look:
                        self.clear_current()
                    self.raw(mode, af.payload(event, prompt="go on", source="startup",
                                              error="overloaded", reason="other"))
                    self.assertNotEqual(self.opt("@agent_state"), "needs-input")
                    self.assert_no_nonce()
                    self.assertEqual(self.opt(OPEN), "")

    def test_a_usage_limit_unsets_it(self):
        self.gate()
        self.raw("failed", af.payload("StopFailure", error="rate_limit"))
        self.assertEqual(self.opt("@agent_state"), "paused")
        self.assert_no_nonce()
        self.assertFalse(self.has_opt(OPEN))

    def test_a_raised_ask_has_none(self):
        # agent-turn-asks says the turn ended asking Mack, its work still out.
        text = self.script.read_text()
        start = text.index("ask_raise() {")
        body = text[start:text.index("\n}\n", start) + 3]
        self.gate()
        r = subprocess.run(["bash", "-c", "ss_extra=()\nss_add() { [ ${#ss_extra[@]} -eq 0 ] || ss_extra+=(\\;); "
                            "ss_extra+=(\"$@\"); }\n" + body + 'ask_raise "$1" "A or B?"\ntmux "${ss_extra[@]}"',
                            "x", self.win], env=self.env, text=True, capture_output=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.opt("@agent_ask_bg"), "1")
        self.assert_no_nonce()

    # --- what a reader gets today: the raw option, in the gateway's list ---

    def test_list_windows_hands_it_out(self):
        n = self.gate()
        r = subprocess.run(self.tmuxcmd + ["list-windows", "-a", "-F", "#{%s} #{%s}" % (NONCE, HASH)],
                           text=True, capture_output=True, timeout=5)
        self.assertEqual(r.stdout.strip(), f"{n} {self.opt(HASH)}")

    # --- the watcher's own raise, replayed on this server ---

    def test_the_watchers_raise_mints_one(self):
        w = aw.AgyStepStoreTests("test_a_waiting_step_raises_needs_input_and_its_end_lowers_it")
        w.setUp()
        self.addCleanup(w.doCleanups)
        w.setup_agy("running", "run", [(101, 9, aw.agy_payload("run_command", "Run uv sync"))])
        w.run_ticks(3)
        raises = [c for c in w.f.read()["calls"] if c[0] == "if-shell" and "@agent_state needs-input" in c[-1]]
        self.assertEqual(len(raises), 1, raises)
        self.set_opt("@agent_state", "running")
        call = [a.replace("@1 ", self.win + " ") if i == len(raises[0]) - 1 else self.win if a == "@1" else a
                for i, a in enumerate(raises[0])]
        r = subprocess.run(self.tmuxcmd + call, text=True, capture_output=True, timeout=5)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual((self.opt("@agent_state"), self.opt("@agent_detail")), ("needs-input", "Run uv sync"))
        self.assertRegex(self.opt(NONCE), HEX16)
        self.assertEqual(self.opt(HASH), sha("Run uv sync"))

    def test_the_watchers_raise_is_the_same_raise_with_a_gate_added(self):
        # One command string carries both: a quoting slip in the gate's part
        # would lose the raise. So: the whole string against itself without it.
        for i, text in enumerate(("Run uv sync", "a; b 'c' \"d\" #{x} $HOME \\ %1 \u00e9 (y) & z", "")):
            w = aw.AgyStepStoreTests("test_a_waiting_step_raises_needs_input_and_its_end_lowers_it")
            w.setUp()
            self.addCleanup(w.doCleanups)
            w.setup_agy("running", "run", [(101, 9, aw.agy_payload("run_command", text))])
            w.run_ticks(3)
            sent = next(c for c in w.f.read()["calls"] if c[0] == "if-shell" and "@agent_state needs-input" in c[-1])
            cut = sent[-1].index(" ; set-option -w -F -t @1 @agent_prompt_open")
            got = []
            for cmds in (sent[-1][:cut], sent[-1]):
                for before in ("", " sub1~-.%s@1" % ("b" * 16)):   # none open; one open
                    with self.subTest(text=text, before=before):
                        for o in ("@agent_detail", "@agent_detail_kind", "@agent_since", NONCE, HASH):
                            subprocess.run(self.tmuxcmd + ["set-option", "-uw", "-t", self.win, o], timeout=5)
                        self.set_opt("@agent_state", "running")
                        self.set_opt(OPEN, before)
                        call = [self.win if a == "@1" else a for a in sent[:-1]] + [cmds.replace("@1 ", self.win + " ")]
                        r = subprocess.run(self.tmuxcmd + call, text=True, capture_output=True, timeout=5)
                        self.assertEqual((r.returncode, r.stderr), (0, ""))
                        shown = subprocess.run(self.tmuxcmd + ["show-options", "-w", "-t", self.win], text=True,
                                               capture_output=True, timeout=5).stdout.splitlines()
                        got.append([x for x in shown if not x.startswith("@agent_prompt_")])
                        if cmds == sent[-1]:
                            self.assertEqual(self.opt(OPEN).count("~"), 2 if before else 1)
                            self.assertEqual(self.has_opt(NONCE), not before)
            self.assertIn("@agent_state needs-input", got[0])
            self.assertEqual([got[0]] * 4, got)

    # --- the watcher's look at the session file, replayed on this server ---

    def watched(self, gates, status="busy", ticks=3, sessions=".claude/sessions", then=None, known="1"):
        """OPEN here after the watcher's own commands for a window holding
        gates, whose session file (in `sessions`) says status, and `then`
        2.5 s later."""
        w = WatcherTests("test_a_viewed_discharge_keeps_it")
        self.addCleanup(w.doCleanups)
        now = int(time.time())
        w.make({"@agent_state": "running", "@agent_since": f"{now} running", "@agent_kind": "claude", OPEN: gates})
        d = w.f.home / sessions
        d.mkdir(parents=True)
        (d / "4242.json").write_text('{"pid":4242,"status":"%s"}' % status)
        if then:
            t = threading.Timer(2.5, lambda: (d / "4242.json").write_text('{"pid":4242,"status":"%s"}' % then))
            t.start()
            self.addCleanup(t.join)
        w.ticks(ticks, AGENT_TAB_WATCHER_GATES_KNOWN=known)
        self.set_opt(OPEN, gates)
        sent = [c for c in w.f.read()["calls"] if any("@agent_prompt" in a for a in c) and "list-panes" not in c]
        # The first write's one command list: the list, two unsets, two
        # if-shells (the fake logs it command by command, and an if-shell's
        # own commands after it: those are the real server's to run or not).
        first = sent[:3] + [c for c in sent if c[0] == "if-shell"][:2]
        for c in first:
            r = subprocess.run(self.tmuxcmd + [a.replace("@1 ", self.win + " ") if " " in a else
                                               self.win if a == "@1" else a for a in c],
                               text=True, capture_output=True, timeout=5)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
        return self.opt(OPEN)

    def test_the_watcher_counts_each_gate_from_its_own_mint(self):
        # a is gone; b was minted after the look, its status still lagging.
        a = " main~-.%s@100" % ("a" * 16)
        b = " main~%s.%s@%d" % ("c" * 32, "b" * 16, int(time.time()) + 300)
        note = " note~-.%s@100" % ("d" * 16)
        self.assertEqual(self.watched(b + note + a), b.strip())
        self.assertEqual((self.opt(NONCE), self.opt(HASH)), ("b" * 16, "c" * 32))   # b, alone, is known

    def test_one_look_is_not_enough_and_a_waiting_one_never(self):
        a = " main~-.%s@100" % ("a" * 16)
        self.assertEqual(self.watched(a, ticks=1), a.strip())
        self.assertEqual(self.watched(a, status="waiting"), a.strip())

    def test_a_status_that_lags_a_new_dialog_does_not_drop_its_gate(self):
        # Claude's hooks run before its session file says `waiting`.
        def young():
            return " main~-.%s@%d" % ("a" * 16, int(time.time()) - 1)
        a = young()
        self.assertEqual(self.watched(a, ticks=4), a.strip())
        self.assertEqual(self.watched(young(), status="waiting", then="busy", ticks=7), "")   # seen up, then gone

    def test_a_new_watcher_takes_every_published_nonce_back(self):
        a = " main~%s.%s@%d" % ("c" * 32, "a" * 16, int(time.time()) - 1)
        self.set_opt(NONCE, "a" * 16)
        self.set_opt(HASH, "c" * 32)
        got = self.watched(a, status="waiting", ticks=1, known="")
        self.assertRegex(got, r"^note~-\.[0-9a-f]{16}@\d+" + a + "$")
        self.assert_no_nonce()

    def test_the_watcher_finds_the_session_of_abby_and_of_a_swapped_account(self):
        a = " main~-.%s@100" % ("a" * 16)
        for d in (".claude-abby/sessions", ".claude-swap-backup/sessions/2-user_x.com/sessions"):
            with self.subTest(d=d):
                self.assertEqual(self.watched(a, sessions=d), "")

    # --- the Rust half (agent-state/, agent-ui/), not written yet ---

    @unittest.skip("agent-state (Rust) does not publish the nonce in snapshot.json yet")
    def test_the_snapshot_carries_it(self):
        pass

    @unittest.skip("agent-ui answer (Rust) has no --nonce yet")
    def test_answer_takes_the_current_nonce_and_refuses_an_old_one(self):
        pass


class WatcherTests(cw.WatcherConditionalWriteTests):
    """The real watcher over a window with an open gate, on the fake tmux."""
    for _n in [n for n in dir(cw.WatcherConditionalWriteTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    GATE = {NONCE: "0123456789abcdef", HASH: "a" * 32, OPEN: " main~" + "a" * 32 + ".0123456789abcdef@100"}

    def ticks(self, n, race="", **extra):
        return super().ticks(n, race, **dict({"AGENT_TAB_WATCHER_GATES_KNOWN": "1"}, **extra))

    def window(self, state, age=5, status=None, viewed=False, kind="claude"):
        now = int(time.time())
        o = dict(self.GATE, **{"@agent_state": state, "@agent_since": f"{now - age} {state}",
                               "@agent_kind": kind, "@agent_detail_kind": "perm", "@agent_detail": "Bash ls"})
        if state == "idle":
            o["@agent_pending"] = str(now - age)
        self.make(o, status=status, viewed=viewed)
        return o

    def test_a_viewed_discharge_keeps_it(self):
        self.window("needs-input", status="waiting", viewed=True)
        o = self.ticks(1)
        self.assertEqual(o["@agent_state"], "idle")
        self.assertEqual({k: o.get(k) for k in self.GATE}, self.GATE)

    def test_a_dialog_still_up_keeps_it_until_the_expiry(self):
        was = self.window("idle", status="waiting")
        o = self.ticks(3)
        self.assertEqual({k: o.get(k) for k in was}, was)

    def test_a_dialog_gone_for_two_ticks_drops_it_long_before_the_expiry(self):
        for status in ("busy", "shell"):
            with self.subTest(status=status):
                was = self.window("idle", status=status)
                o = self.ticks(1)
                self.assertEqual(o.get(NONCE), self.GATE[NONCE])
                o = self.ticks(3)
                self.assertNotIn(NONCE, o)     # (the list: PromptNonceTests.watched)
                self.assertNotIn(HASH, o)
                self.assertEqual(o["@agent_pending"], was["@agent_pending"])   # the stamp's own rule

    def test_a_dialog_still_up_past_the_expiry_is_kept_and_answerable(self):
        # Its stamp is renewed (every reader counts the 600 s itself), from
        # half its life on; the state, the nonce and the detail stand.
        for status, age in (("waiting", 601), ("waiting", 400), ("waiting", 3000)):
            with self.subTest(status=status, age=age):
                was = self.window("idle", age=age, status=status)
                t = int(time.time())
                o = self.ticks(1)
                self.assertGreaterEqual(int(o["@agent_pending"]), t)
                same = [k for k in was if k != "@agent_pending"]
                self.assertEqual({k: o.get(k) for k in same}, {k: was[k] for k in same})

    def test_a_dialog_gone_expires_with_the_stamp(self):
        for status, state in (("idle", "idle"), ("shell", "idle"), ("busy", "running")):
            with self.subTest(status=status):
                self.window("idle", age=601, status=status)
                o = self.ticks(1)
                self.assertEqual(o["@agent_state"], state)
                self.assertNotIn("@agent_pending", o)
                self.assertNotIn(NONCE, o)
        # Its agent gone.
        o = self.window("idle", age=601, status="waiting")
        self.make(o, status="waiting", tty="/dev/ttys901")
        self.assertNotIn("@agent_pending", self.ticks(1))

    def test_an_unknown_status_is_bounded(self):
        # No session file found: nobody can say the dialog is up, so it asks
        # for 600 s and no longer, and its gate goes too.
        was = self.window("idle", age=400)
        self.assertEqual(self.ticks(1)["@agent_pending"], was["@agent_pending"])   # not renewed
        self.window("idle", age=601)
        o = self.ticks(3)
        self.assertEqual(o["@agent_state"], "idle")
        for k in ("@agent_pending", NONCE, HASH):
            self.assertNotIn(k, o)
        def drops():   # (the fake can't edit the list: the write is the evidence)
            return [c for c in self.f.read()["calls"] if c[0] == "set-option" and OPEN in c and "-F" in c]
        self.assertTrue(drops())
        # Under the cap, or one Mack has yet to look at: kept.
        young = " main~-.%s@%d" % ("a" * 16, int(time.time()) - 500)
        for state, gates in (("idle", young), ("needs-input", self.GATE[OPEN])):
            with self.subTest(state=state):
                self.make(dict(self.window(state), **{OPEN: gates}))
                self.assertEqual(self.ticks(3)[OPEN], gates)
                self.assertEqual(drops(), [])

    # --- a main Stop held on a subagent's seen gate, the gate gone ---

    HELD = "done\tMain is done."

    def held(self, status, age=30, gates="", viewed=False, **more):
        now = int(time.time())
        o = {"@agent_state": "idle", "@agent_since": f"{now - age} idle", "@agent_kind": "claude",
             "@agent_pending": str(now - age), "@agent_detail_kind": "perm", "@agent_detail": "Bash ls",
             "@agent_held_detail": self.HELD, "@agent_bg_owner": "user", "@agent_turn_start": str(now - 900),
             "@agent_turn_end": f"{now - age} t1 loud", "@agent_turn_result": "t1 loud"}
        if gates:
            o[OPEN] = gates
        o.update(more)
        self.make(o, status=status, viewed=viewed)
        return o

    def states_written(self):
        return [c[-1] for c in self.f.read()["calls"] if c[0] == "set-option" and c[-2:-1] == ["@agent_state"]]

    def assert_delivered(self, o, was, state="done"):
        self.assertEqual(o["@agent_state"], state)
        self.assertRegex(o["@agent_since"], r"^\d+ %s$" % state)
        self.assertEqual((o["@agent_detail_kind"], o["@agent_detail"]), ("done", "Main is done."))
        for k in ("@agent_held_detail", "@agent_bg_owner", "@agent_pending", NONCE, OPEN):
            self.assertNotIn(k, o)
        self.assertEqual(o["@agent_turn_end"], was["@agent_turn_end"])   # that Stop's own
        self.assertEqual(self.states_written().count(state), 1)

    def notices(self):
        p = self.f.dir / "notices"
        return p.read_text().splitlines() if p.exists() else []

    def test_a_held_stop_is_delivered_once_when_its_gate_is_gone(self):
        for status in ("idle", "shell"):
            with self.subTest(status=status):
                was = self.held(status)
                sn.write_exe(self.f.bin / "notifyutil", '#!/bin/sh\necho "$2" >> "%s"\n' % (self.f.dir / "notices"))
                self.assert_delivered(self.ticks(6, AGENT_STATE_NOTICE="t.state"), was)
                self.assertEqual(len(self.notices()), 1)
        # In front of Mack's eyes: seen, as that Stop would have been.
        was = self.held("idle", viewed=True)
        o = self.ticks(6)
        self.assert_delivered(o, was, "idle")
        self.assertIn("@agent_seen_at", o)

    def test_a_held_stop_with_an_unknown_status_is_delivered_at_the_expiry(self):
        stale = " sub1~-.%s@100" % ("a" * 16)
        self.held(None, gates=stale)
        self.assertEqual(self.ticks(1)["@agent_state"], "idle")
        was = self.held(None, age=601, gates=stale)
        self.assert_delivered(self.ticks(5), was)

    def test_a_held_quiet_or_paused_stop_ends_as_itself(self):
        o = self.held("idle", **{"@agent_prior_state": "done", "@agent_prior_since": "50 done",
                                 "@agent_prior_detail_kind": "done", "@agent_prior_detail": "Mack's result"})
        o = self.ticks(4)
        self.assertEqual((o["@agent_state"], o["@agent_since"], o["@agent_detail"]), ("done", "50 done", "Mack's result"))
        self.assertNotIn("@agent_held_detail", o)
        self.held("idle", **{"@agent_paused": "123"})
        o = self.ticks(4)
        self.assertEqual((o["@agent_state"], o["@agent_detail"]), ("paused", "Main is done."))
        self.assertNotIn("@agent_held_detail", o)

    def test_a_held_stop_waits_while_the_dialog_or_the_work_is_there(self):
        gate = " sub1~-.%s@%d" % ("a" * 16, int(time.time()) - 30)
        for status, gates in (("waiting", gate), ("waiting", ""), ("busy", ""), (None, gate)):
            with self.subTest(status=status, gates=gates):
                was = self.held(status, gates=gates)
                o = self.ticks(4)
                self.assertEqual({k: o.get(k) for k in was}, was)
        # Allowed, a long tool: at the expiry the tab is where that Stop
        # stood, running with its detail, and not finished.
        self.held("busy", age=601)
        o = self.ticks(4)
        self.assertEqual((o["@agent_state"], o["@agent_detail"]), ("running", "Main is done."))
        self.assertNotIn("@agent_held_detail", o)
        self.assertEqual(o["@agent_bg_owner"], "user")
        self.assertNotIn("done", self.states_written())

    def test_a_held_stop_never_lands_over_a_new_turn(self):
        self.held("idle")
        o = self.ticks(4, race="@agent_state=running,@agent_since=200 running")
        self.assertEqual((o["@agent_state"], o["@agent_since"]), ("running", "200 running"))
        self.assertEqual(o["@agent_held_detail"], self.HELD)

    def test_a_dialog_landing_at_the_expiry_keeps_its_stamp_and_nonce(self):
        # The tick read an expired stamp; a new dialog's hook then wrote its
        # own before held_end's write, which finds the window changed. The
        # plain expiry after it must not take the NEW stamp for the old one.
        fresh, nonce = str(int(time.time())), "f" * 16
        for status in ("busy", None):
            for stash in (self.HELD, None):
                with self.subTest(status=status, stash=stash):
                    o = self.held(status, age=700)
                    if not stash:
                        del o["@agent_held_detail"]
                        self.make(o, status=status)
                    got = self.ticks(1, race=f"@agent_pending={fresh},{NONCE}={nonce},{HASH}={'b' * 32}")
                    self.assertEqual((got["@agent_state"], got["@agent_pending"], got.get(NONCE), got.get(HASH)),
                                     ("idle", fresh, nonce, "b" * 32))
                    self.assertEqual(got.get("@agent_held_detail"), stash)

    def test_a_held_stop_with_no_detail_is_asked_about_once(self):
        # Nothing stashed: nothing to deliver, and no call every third tick.
        o = self.held("idle")
        del o["@agent_held_detail"]
        self.make(o, status="idle")
        got = self.ticks(10)
        self.assertEqual((got["@agent_state"], got["@agent_pending"]), ("idle", o["@agent_pending"]))
        self.assertEqual(len([c for c in self.f.read()["calls"]
                              if c[0] == "if-shell" and "@agent_held_detail" in c[-2]]), 1)

    def test_the_held_detail_copy_is_what_real_tmux_makes_of_it(self):
        # The fake only imitates #{s/…//:…}: the watcher's own commands, on a
        # private server, with text tmux could trip on.
        self.held("idle")
        self.ticks(4)
        sent = [c for c in self.f.read()["calls"] if "-F" in c and c[0] == "set-option" and "@agent_held_detail" in c[-1]]
        self.assertEqual(len(sent), 2)
        sock = "held-detail-test-%d" % os.getpid()
        env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        def t(*a):
            r = subprocess.run([sn.REAL_TMUX, "-L", sock, "-f", "/dev/null", *a], env=env, text=True,
                               capture_output=True, timeout=5)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.rstrip("\n")
        try:
            win = t("new-session", "-d", "-P", "-F", "#{window_id}", "/bin/sleep 60")
            for text in ("Main is done.", "a, b: {c} é …/x | y; z", ""):
                t("set-option", "-w", "-t", win, "@agent_held_detail", "done\t" + text)
                cond = "#{!=:#{@agent_held_detail},}"
                self.assertEqual(t("display-message", "-p", "-t", win, cond), "1")
                for c in sent:
                    t(*[win if a == "@1" else a for a in c])
                self.assertEqual((t("show-options", "-wqv", "-t", win, "@agent_detail_kind"),
                                  t("show-options", "-wqv", "-t", win, "@agent_detail")), ("done", text))
        finally:
            subprocess.run([sn.REAL_TMUX, "-L", sock, "kill-server"], env=env, capture_output=True)

    def test_another_harness_keeps_the_plain_expiry(self):
        # Nothing takes its denied gate off the list: listed proves nothing.
        self.window("idle", age=601, kind="codex")
        self.assertNotIn("@agent_pending", self.ticks(1))

    def test_the_gc_drops_all_of_it(self):
        o = self.window("needs-input")
        self.make(o, tty="/dev/ttys901")   # the agent is gone, a zsh in its place
        o = self.ticks(7)
        for k in self.GATE:
            self.assertNotIn(k, o)


if __name__ == "__main__":
    unittest.main()
