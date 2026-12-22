"""ASKS WHILE WORK IS OUT: agent-tab-indicator.sh's Stop asks agent-turn-asks
whether a turn held `running` by background work ended ASKING Mack, and
raises needs-input (detail kind ask, @agent_ask_bg 1) when it did.

The contract (cua-notch 547f0e7, the orchestrator's pins):
  - a synchronous `agent-turn-asks --marker-only --since @agent_turn_start`,
    SIGTERMed at 300 ms; exit 0 raises at once;
  - EXPLICIT ONLY (2026-10-26): nothing else. No marker = the Stop stays
    `running` and the decider's full (model) mode is never run;
  - a look at a raised ask ENDS it (Mack, 2026-12-22): the shown line kept
    as @agent_ask_seen, @agent_seen_at, and `running` while work is out or a
    turn runs over it, else idle. agent-ask's own (@agent_ask_id) is only
    marked seen, once;
  - a later Stop whose line equals @agent_ask_seen raises nothing; a real
    prompt from Mack (not a harness wake-up, not a peer) and a non-compact
    SessionStart unset @agent_ask_seen.

Drives the real script against a private tmux server (the harness of
test_agent_ask_from / test_agent_state_notice). agent-bg-pending and
agent-turn-asks are fakes in the fake $HOME/.local/bin; the fake decider's
behaviour is baked into its file.
"""
import json
import os
from pathlib import Path
import subprocess
import time
import unittest

import test_agent_ask_from as af
import test_agent_state_notice as sn

payload = af.payload

FAKE_ASKS = r"""#!/bin/bash
log=%(log)s
echo "argv $*" >> "$log"
trap 'echo term >> "$log"; exit 2' TERM
cat > /dev/null
case " $* " in
    *" --marker-only "*) sleep %(m_sleep)s & wait $!; line=%(m_line)s; rc=%(m_rc)s ;;
    *) echo full >> "$log"; sleep %(f_sleep)s & wait $!; line=%(f_line)s; rc=%(f_rc)s ;;
esac
[ -z "$line" ] || printf '%%s\n' "$line"
exit "$rc"
"""

# The private server's tmux, logging every argv (one line per invocation,
# US between arguments) so a test can see what landed in ONE command list.
LOGGING_TMUX = """#!/bin/sh
case "$*" in
    *'#{window_active_clients}'*)
        if [ -n "${FAKE_ACTIVE_CLIENTS:-}" ]; then echo "$FAKE_ACTIVE_CLIENTS"; exit 0; fi ;;
esac
if [ -n "${TMUX_ARGV_LOG:-}" ]; then
    (IFS=$(printf '\\037'); printf '%%s\\n' "$*") >> "$TMUX_ARGV_LOG"
fi
exec %s "$@"
"""


@unittest.skipUnless(sn.REAL_TMUX, "tmux executable required")
class AsksWhileWorkIsOutTests(af.AskerGateTests):
    for _n in [n for n in dir(af.AskerGateTests) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def setUp(self):
        super().setUp()
        self.lbin = self.home / ".local/bin"
        self.lbin.mkdir(parents=True)
        self.asks_log = self.root / "asks.log"
        self.bg_pending(True)
        self.decider()
        self.argv_log = self.root / "tmux-argv.log"
        sn.write_exe(self.bin / "tmux", LOGGING_TMUX % sn.REAL_TMUX)

    # --- fakes and helpers ---

    def bg_pending(self, out):
        sn.write_exe(self.lbin / "agent-bg-pending", "#!/bin/sh\nexit %d\n" % (0 if out else 1))

    def decider(self, m_rc=2, m_line="", m_sleep=0, f_rc=1, f_line="", f_sleep=0):
        q = lambda s: "'" + s.replace("'", "'\\''") + "'"
        sn.write_exe(self.lbin / "agent-turn-asks", FAKE_ASKS % dict(
            log=q(str(self.asks_log)), m_rc=m_rc, m_line=q(m_line), m_sleep=m_sleep,
            f_rc=f_rc, f_line=q(f_line), f_sleep=f_sleep))

    def calls(self):
        return self.asks_log.read_text().splitlines() if self.asks_log.exists() else []

    def stop(self, msg="Three reviewers are still out.", **kw):
        kw.setdefault("prompt_id", "p1")
        t = time.monotonic()
        self.raw("done", payload("Stop", last_assistant_message=msg, **kw))
        return time.monotonic() - t

    def wait_for(self, pred, secs=10):
        end = time.monotonic() + secs
        while time.monotonic() < end:
            if pred():
                return True
            time.sleep(0.1)
        return pred()

    def raised(self, line):
        self.assertEqual(self.state(), "needs-input")
        self.assertEqual((self.opt("@agent_detail_kind"), self.opt("@agent_detail")), ("ask", line))
        self.assertEqual(self.opt("@agent_ask_bg"), "1")
        self.assertEqual(self.opt("@agent_ask_from"), "main")

    def not_raised(self):
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_bg"))
        self.assertNotEqual(self.opt("@agent_detail_kind"), "ask")

    def raise_by_marker(self, line="pick (A) in-memory or (B) on-disk"):
        self.start_turn()
        self.decider(m_rc=0, m_line=line)
        self.stop()
        self.raised(line)

    # --- the marker (synchronous) ---

    def test_marker_hit_raises_needs_input(self):
        self.start_turn()
        start = self.opt("@agent_turn_start")
        self.assertRegex(start, r"^\d+$")
        self.decider(m_rc=0, m_line="the new staging connection string")
        self.stop()
        self.raised("the new staging connection string")
        # Held like background work: a loud turn, Mack's work out.
        self.assertTrue(self.opt("@agent_turn_result").endswith(" loud"))
        self.assertEqual(self.opt("@agent_bg_owner"), "user")
        self.assertEqual(self.calls(), ["argv --marker-only --since " + start])
        # A background subagent's tool call never re-arms over it.
        self.raw("heartbeat", af.post_tool_use("a4f9c2e1d0b3"))
        self.assertEqual(self.state(), "needs-input")
        # No full run after a marker hit.
        time.sleep(0.5)
        self.assertNotIn("full", self.calls())

    def test_marker_line_is_sanitised(self):
        self.start_turn()
        self.decider(m_rc=0, m_line='pick #1 or "two"; ')
        self.stop()
        self.raised("pick 1 or two")

    def test_no_background_work_never_asks(self):
        self.bg_pending(False)
        self.start_turn()
        self.decider(m_rc=0, m_line="anything")
        self.stop()
        self.assertEqual(self.state(), "done")
        self.assertEqual(self.calls(), [])

    def test_marker_makes_an_agent_started_turn_loud(self):
        self.start_turn()
        self.set_opt("@agent_turn_origin", "agent p9 peer")
        self.set_opt("@agent_prior_state", "idle")
        self.decider(m_rc=0, m_line="approve the deploy")
        self.stop(prompt_id="p9")
        self.raised("approve the deploy")
        self.assertEqual(self.opt("@agent_turn_result"), "p9 loud")
        self.assertFalse(self.has_opt("@agent_prior_state"))

    def test_quiet_turn_gets_no_model_run(self):
        self.start_turn()
        self.set_opt("@agent_turn_origin", "agent p9 peer")
        self.decider(m_rc=2, f_rc=0, f_line="a question for the peer")
        self.stop(prompt_id="p9")
        time.sleep(1.0)
        self.not_raised()
        self.assertEqual(self.calls(), [c for c in self.calls() if c.startswith("argv --marker-only")])

    def test_viewed_marker_stays_running_and_is_seen(self):
        self.start_turn()
        self.decider(m_rc=0, m_line="which branch")
        env = dict(self.env, FAKE_FRONT="wez", FAKE_ACTIVE_CLIENTS="1")
        r = subprocess.run(["bash", str(self.script), "done", "claude"], text=True, capture_output=True,
                           input=payload("Stop", last_assistant_message="m", prompt_id="p1"), env=env, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.not_raised()
        self.assertEqual(self.opt("@agent_ask_seen"), "which branch")
        self.assertEqual(self.opt("@agent_ask_open"), "1")
        sn.IndicatorNoticeTests.assert_recent_epoch(self, self.opt("@agent_seen_at"))

    # --- the budget ---

    def test_a_slow_marker_call_is_stopped_at_the_budget(self):
        self.start_turn()
        self.stop()                      # warm-up: the same path, a fast decider
        fast = self.stop()
        self.decider(m_rc=0, m_line="too late", m_sleep=5)
        slow = self.stop()
        self.assertLess(slow, fast + 0.8, (fast, slow))
        self.assertLess(slow, 3.0)
        self.assertTrue(self.wait_for(lambda: "term" in self.calls(), 2), self.calls())
        self.not_raised()

    # --- EXPLICIT ONLY: no model guess (2026-10-26) ---

    def test_no_marker_stays_running_and_never_runs_the_full_decider(self):
        # The decider's full mode would say yes; it must never be asked.
        self.start_turn()
        start = self.opt("@agent_turn_start")
        self.decider(m_rc=2, f_rc=0, f_line="run sudo make install")
        self.stop()
        self.assertEqual(self.state(), "running")
        self.assertTrue(self.opt("@agent_turn_result").endswith(" loud"))
        time.sleep(1.5)
        self.not_raised()
        self.assertEqual(self.calls(), ["argv --marker-only --since " + start])
        self.assertNotIn("full", self.calls())
        self.assertEqual(sorted(p.name for p in self.root.glob("agent-tab-askbg.*")), [])

    def test_the_detached_ask_mode_is_gone(self):
        self.start_turn()
        self.set_opt("@agent_turn_result", "p1 loud")
        tok = self.opt("@agent_turn_origin") + "|p1 loud"
        pf = self.root / "payload.json"
        pf.write_text(payload("Stop", last_assistant_message="m", prompt_id="p1"))
        self.decider(f_rc=0, f_line="anything")
        r = subprocess.run(["bash", str(self.script), "ask-bg", self.win, tok, str(pf), "claude"],
                           text=True, capture_output=True, input="", env=dict(self.env, FAKE_ACTIVE_CLIENTS=""),
                           timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.not_raised()
        self.assertEqual(self.calls(), [])

    # --- a look ---

    def look_list(self):
        return [l.split("\x1f") for l in self.argv_log.read_text().splitlines()] if self.argv_log.exists() else []

    def fake_status(self, turn_open):
        sn.write_exe(self.root / "agent-status", "#!/bin/sh\necho %d\n" % turn_open)
        self.env["AGENT_STATUS_BIN"] = str(self.root / "agent-status")

    def test_a_look_ends_a_raised_ask(self):
        # (gear, the held Stop's owner, a turn running over it) -> the state
        for wf, owner, turn, want in (("1", "user", 0, "running"), ("", "user", 0, "running"),
                                      ("", "", 1, "running"), ("", "", 0, "idle")):
            with self.subTest(wf=wf, owner=owner, turn=turn):
                self.fake_status(turn)
                self.raise_by_marker("pick A or B")
                self.set_opt("@agent_workflow", wf)
                self.set_opt("@agent_bg_owner", owner)
                self.clear_current()
                self.assertEqual(self.state(), want)
                self.assertRegex(self.opt("@agent_since"), "^[0-9]+ %s$" % want)
                self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")
                self.assertEqual(self.opt("@agent_ask_open"), "1")   # seen, not answered: yellow
                sn.IndicatorNoticeTests.assert_recent_epoch(self, self.opt("@agent_seen_at"))
                for gone in ("@agent_ask_bg", "@agent_ask_from", "@agent_pending"):
                    self.assertFalse(self.has_opt(gone), gone)
                # The same marker at the next Stop does not raise it again.
                self.bg_pending(True)
                self.stop(msg="still going", prompt_id="p1")
                self.assertNotEqual(self.state(), "needs-input")
                self.raw("clear", payload("SessionEnd", reason="other"))

    def test_a_look_only_marks_agent_asks_own_question(self):
        self.raise_by_marker("pick A or B")
        self.set_opt("@agent_ask_id", "00ff")
        since = self.opt("@agent_since")
        self.clear_current()
        self.raised("pick A or B")
        self.assertEqual(self.opt("@agent_since"), since)
        self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")
        self.argv_log.unlink(missing_ok=True)
        self.env["TMUX_ARGV_LOG"] = str(self.argv_log)
        self.clear_current()
        self.env.pop("TMUX_ARGV_LOG")
        self.assertEqual([c for c in self.look_list() if c[0] in ("set-option", "if-shell")], [])

    def test_a_plain_gate_look_is_unchanged(self):
        self.start_turn()
        self.raw("needs-approval", af.ask())
        self.set_opt("@agent_workflow", "1")
        self.clear_current()
        self.assertEqual(self.state(), "idle")
        self.assertFalse(self.has_opt("@agent_ask_seen"))
        self.assertFalse(self.has_opt("@agent_ask_open"))

    def test_a_look_at_an_answered_gate_is_running(self):
        # Approved elsewhere, its tool still running: agent-status says
        # working. A look must not put it back in NEEDS YOU.
        sn.write_exe(self.root / "agent-status", "#!/bin/sh\necho working\n")
        self.env["AGENT_STATUS_BIN"] = str(self.root / "agent-status")
        self.start_turn()
        self.raw("needs-approval", af.ask())
        self.clear_current()
        self.assertEqual(self.state(), "running")
        for gone in ("@agent_pending", "@agent_ask_from", "@agent_detail_kind"):
            self.assertFalse(self.has_opt(gone), gone)

    def test_leaving_needs_input_any_way_drops_ask_bg(self):
        # (The main agent's own tool call no longer leaves it: a raised ask
        # is Mack's to answer, see test_a_raised_ask_stands_until_mack_answers.)
        for leave in (lambda: self.raw("running", payload("UserPromptSubmit", prompt="answer", prompt_id="p2")),
                      lambda: self.raw("failed", payload("StopFailure", error="overloaded")),
                      lambda: self.raw("clear", payload("SessionEnd", reason="other"))):
            self.raise_by_marker()
            leave()
            self.assertNotEqual(self.state(), "needs-input")
            self.assertFalse(self.has_opt("@agent_ask_bg"))

    # --- seen once, not re-pinged ---

    def test_the_same_line_is_not_raised_again(self):
        self.raise_by_marker("pick A or B")
        self.set_opt("@agent_workflow", "1")
        self.clear_current()
        self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")
        # The work reports back: a woken turn, its Stop with the marker standing.
        self.raw("running", payload("UserPromptSubmit", prompt="<task-notification>x</task-notification>",
                                    prompt_id="p2"))
        self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")   # not Mack replying
        self.stop(prompt_id="p2")
        self.not_raised()
        self.assertNotIn("full", self.calls())
        # Same text after the sanitiser (a quote, extra spaces): still seen,
        # nothing re-raised.
        self.decider(m_rc=0, m_line='pick  "A" or B ')
        self.stop(prompt_id="p2")
        self.not_raised()
        # A different question is a new one, and a look ends THAT one too.
        self.decider(m_rc=0, m_line="now pick C or D")
        self.stop(prompt_id="p2")
        self.raised("now pick C or D")
        self.assertFalse(self.has_opt("@agent_ask_open"))   # the new one has not been seen
        self.clear_current()
        self.not_raised()
        self.assertEqual(self.opt("@agent_ask_open"), "1")
        self.assertEqual(self.opt("@agent_ask_seen"), "now pick C or D")

    def test_a_subagent_hand_back_does_not_start_the_asks_turn(self):
        # 2026-12-02 (agent X): a hand-back arriving as a BARE <agent-message>
        # read as Mack speaking, moved @agent_turn_start past the marker, and
        # the woken turn's Stop dropped a standing ask from NEEDS YOU while
        # CuaNotch (agent-turn-asks, transcript rule) still showed it.
        self.set_opt("@agent_turn_start", "100")
        for i, p in enumerate(('<agent-message from="aad4">\n[Subagent hand-back] report</agent-message>',
                               '  <agent-message from="a2">report',
                               'Another Claude session sent a message:\n<agent-message from="b1">hi')):
            self.raw("running", payload("UserPromptSubmit", prompt=p, prompt_id="w%d" % i))
            self.assertEqual(self.opt("@agent_turn_start"), "100", p)
        self.raw("running", payload("UserPromptSubmit", prompt="go on", prompt_id="u1"))
        self.assertNotEqual(self.opt("@agent_turn_start"), "100")

    def test_mack_replying_or_a_new_session_forgets_the_seen_line(self):
        for forget, gone in (
                (lambda: self.raw("running", payload("UserPromptSubmit", prompt="A", prompt_id="p5")), True),
                (lambda: self.raw("idle", payload("SessionStart", source="resume")), True),
                (lambda: self.raw("idle", payload("SessionStart", source="compact")), False),
                # An unverified "[message from @h]" (a peer's or the relay's)
                # is not Mack replying either (2026-12-05: p_mack only).
                (lambda: self.raw("running", payload("UserPromptSubmit", prompt="[message from @peer] hi",
                                                     prompt_id="p6")), False)):
            self.set_opt("@agent_ask_seen", "pick A or B")
            self.set_opt("@agent_ask_open", "1")
            forget()
            self.assertEqual(not self.has_opt("@agent_ask_seen"), gone)
            self.assertEqual(not self.has_opt("@agent_ask_open"), gone)

    def test_a_verified_peer_message_is_not_mack_replying(self):
        self.start_turn()
        self.set_opt("@agent_ask_seen", "pick A or B")
        body = "[message from @peer] status?"
        import hashlib
        sha = hashlib.sha1(body.encode()).hexdigest()
        self.set_opt("@agent_inbound", "%d %s peer agent" % (int(time.time()), sha))
        self.raw("running", payload("UserPromptSubmit", prompt=body, prompt_id="p7"))
        self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")

    # --- review round 1 ---

    def test_a_subagents_gate_replaces_a_raised_ask(self):
        self.raise_by_marker("pick A or B")
        self.raw("needs-approval", af.perm("aaaa1111", command="make deploy"))
        self.assertEqual(self.state(), "needs-input")
        self.assertFalse(self.has_opt("@agent_ask_bg"))
        self.assertEqual(self.opt("@agent_ask_from"), "aaaa1111")
        self.assertEqual(self.opt("@agent_detail_kind"), "perm")
        # Its look is a gate's: idle + pending, no ask seen.
        self.set_opt("@agent_workflow", "1")
        self.clear_current()
        self.assertEqual(self.state(), "idle")
        self.assertFalse(self.has_opt("@agent_ask_seen"))

    def test_the_notification_twin_alone_replaces_it_too(self):
        self.raise_by_marker("pick A or B")
        self.raw("needs-approval", af.notification())
        self.assertFalse(self.has_opt("@agent_ask_bg"))
        self.assertEqual(self.opt("@agent_detail_kind"), "perm")
        self.assertFalse(self.has_opt("@agent_ask_from"))   # no asker known yet

    def test_a_look_copies_only_an_ask(self):
        self.raise_by_marker("pick A or B")
        self.set_opt("@agent_detail_kind", "perm")   # not an ask any more
        self.set_opt("@agent_workflow", "1")
        self.clear_current()
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_seen"))
        sn.IndicatorNoticeTests.assert_recent_epoch(self, self.opt("@agent_seen_at"))

    def test_a_look_takes_the_counted_form_too(self):
        self.raise_by_marker("pick A or B")
        self.set_opt("@agent_ask_bg", "1 3")
        self.set_opt("@agent_workflow", "1")
        self.clear_current()
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_bg"))
        self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B")

    def test_one_sanitiser_fork_and_no_extra_read_per_stop(self):
        real_jq = __import__("shutil").which("jq")
        jq_log = self.root / "jq.log"
        sn.write_exe(self.bin / "jq", '#!/bin/sh\nprintf "%%s\\n" "$*" | tail -c 40 | tr -d "\\n" >> %s; echo >> %s\nexec %s "$@"\n'
                     % (jq_log, jq_log, real_jq))
        self.start_turn()
        self.set_opt("@agent_ask_seen", "an older question")
        self.decider(m_rc=0, m_line="a new question")
        self.env["TMUX_ARGV_LOG"] = str(self.argv_log)
        jq_log.write_text("")
        self.stop()
        self.raised("a new question")
        cleans = [l for l in jq_log.read_text().splitlines() if l.endswith("clean")]
        self.assertEqual(len(cleans), 1, cleans)
        reads = [a for a in self.look_list() if "show-options" in a and "@agent_turn_start" in a]
        self.assertEqual(reads, [])

    # --- a raised ask is Mack's to answer (2026-12-05) ---
    #
    # Window @2, 2026-12-05: "Desk section: ..." raised at a held Stop went
    # `running` 5 s later when the progress relay's channel message started
    # a turn; the running arm's gate hold covered only a SUBAGENT asker.

    WAKEUPS = (
        ("task-notification", "<task-notification>\n<task-id>bbbb2222</task-id>\n</task-notification>"),
        ("hand-back", "Another Claude session sent a message:\n<agent-message from=\"a39b5920\">\n"
                      "[Subagent hand-back] done\n</agent-message>"),
        ("relay channel", "<channel source=\"plugin:tmux-channel:inbox\" from=\"progress-relay\" pane=\"-\">\n"
                          "[message from @progress-relay] reviewer at 40%\n</channel>"),
        ("verified peer", "[message from @peer] status?"),
    )

    def wake(self, name, prompt, pid):
        if name == "verified peer":
            import hashlib
            sha = hashlib.sha1(prompt.encode()).hexdigest()
            self.set_opt("@agent_inbound", "%d %s peer agent" % (int(time.time()), sha))
        self.raw("running", payload("UserPromptSubmit", prompt=prompt, prompt_id=pid))

    def test_a_raised_ask_stands_until_mack_answers(self):
        line = "Desk tabs: should idle ones auto-close"
        for name, prompt in self.WAKEUPS:
            for out_at_stop in (True, False):
                why = (name, out_at_stop)
                self.bg_pending(True)
                self.raise_by_marker(line)
                since = self.opt("@agent_since")
                self.decider(m_rc=2)          # the woken turn raises nothing new
                # (i) a turn Mack did not type starts: the ask stands.
                self.wake(name, prompt, "w1")
                self.raised(line)
                self.assertEqual(self.opt("@agent_since"), since, why)
                # (ii) that turn's own tool calls - main's, a subagent's -
                # and a subagent's stop leave it too.
                self.raw("heartbeat", af.post_tool_use(response="y" * 50_000))
                self.raw("heartbeat", af.post_tool_use("a4f9c2e1d0b3"))
                self.raw("subagent-stop", payload("SubagentStop", "a4f9c2e1d0b3"))
                self.raised(line)
                # (iii) its Stop, work still out or not: still the ask,
                # never done/idle or the woken turn's reply.
                self.bg_pending(out_at_stop)
                self.stop(msg="Reviewer finished.", prompt_id="w1")
                self.raised(line)
                self.assertEqual(self.opt("@agent_since"), since, why)
                self.raw("heartbeat", af.post_tool_use())
                self.raised(line)
                # (iv) Mack's own prompt answers it.
                self.raw("running", payload("UserPromptSubmit", prompt="close them after 2h", prompt_id="u2"))
                self.assertEqual(self.state(), "running", why)
                self.assertFalse(self.has_opt("@agent_ask_bg"), why)
                self.assertFalse(self.has_opt("@agent_ask_from"), why)
                self.assertEqual(self.opt("@agent_detail_kind"), "run", why)
                # Clean slate for the next round.
                self.raw("done", payload("Stop", last_assistant_message="ok", prompt_id="u2"))
                self.raw("clear", payload("SessionEnd", reason="other"))

    def test_a_newer_ask_from_the_woken_turn_replaces_it(self):
        self.raise_by_marker("pick A or B")
        self.wake("task-notification", self.WAKEUPS[0][1], "w1")
        self.raised("pick A or B")
        self.decider(m_rc=0, m_line="now pick C or D")
        self.stop(prompt_id="w1")
        self.raised("now pick C or D")
        # The same marker still standing re-raises the same line: no change.
        self.stop(prompt_id="w1")
        self.raised("now pick C or D")

    # --- review round (2026-12-05): split case, nothing out, viewed, relay ---

    def split_transcript(self, pid, text, kind="human"):
        tp = self.root / ("t-%s.jsonl" % pid)
        row = {"type": "user", "promptId": pid, "origin": {"kind": kind},
               "promptSource": "queued", "message": {"role": "user", "content": text}}
        # Compact, as Claude Code writes it (JSON.stringify): split_classify
        # greps for the literal "promptId":"<id>".
        tp.write_text(json.dumps(row, separators=(",", ":")) + "\n")
        return str(tp)

    def woken_stop_keeps(self, line, out):
        self.bg_pending(True)
        self.raise_by_marker(line)
        self.wake("task-notification", self.WAKEUPS[0][1], "w1")
        self.decider(m_rc=2)
        self.bg_pending(out)
        self.stop(msg="reviewer done", prompt_id="w1")
        self.raised(line)

    def test_macks_split_case_answer_ends_the_ask(self):
        # His answer, queued while the model wrote, ran as its own turn with
        # no UserPromptSubmit: only its Stop (an unannounced prompt_id whose
        # transcript row is human) says he spoke.
        for out in (True, False):
            self.woken_stop_keeps("pick A or B", out)
            self.clear_current()                       # seen first
            # The marker he answered is still "since" the stale turn start:
            # it must not raise again.
            self.decider(m_rc=0, m_line="pick A or B")
            tp = self.split_transcript("s3", "B please")
            self.raw("done", payload("Stop", last_assistant_message="Going with B", prompt_id="s3",
                                     transcript_path=tp))
            self.assertEqual(self.state(), "running" if out else "done", out)
            self.assertFalse(self.has_opt("@agent_ask_bg"), out)
            self.assertFalse(self.has_opt("@agent_ask_from"), out)
            self.assertNotEqual(self.opt("@agent_detail_kind"), "ask", out)
            self.assertEqual(self.opt("@agent_turn_result"), "s3 loud")
            # A NEW question in a turn like that one still raises.
            self.bg_pending(True)
            self.decider(m_rc=0, m_line="now pick C or D")
            self.raw("done", payload("Stop", last_assistant_message="m", prompt_id="s4",
                                     transcript_path=self.split_transcript("s4", "and?")))
            self.raised("now pick C or D")
            sn.IndicatorNoticeTests.assert_recent_epoch(self, self.opt("@agent_turn_start"))
            self.raw("clear", payload("SessionEnd", reason="other"))

    def test_a_split_case_peer_message_keeps_the_ask(self):
        # The same unannounced turn from a "[message from @peer]" row is not him.
        self.woken_stop_keeps("pick A or B", False)
        tp = self.split_transcript("s4", "[message from @peer] status?")
        self.raw("done", payload("Stop", last_assistant_message="fine", prompt_id="s4", transcript_path=tp))
        self.raised("pick A or B")

    def test_a_newer_ask_with_nothing_out_replaces_it(self):
        self.raise_by_marker("pick A or B")
        since = self.opt("@agent_since")
        self.wake("task-notification", self.WAKEUPS[0][1], "w1")
        time.sleep(1.1)
        self.decider(m_rc=0, m_line="now pick C or D")
        self.bg_pending(False)
        self.stop(msg="All reviewers back. Now pick C or D?", prompt_id="w1")
        self.raised("now pick C or D")
        self.assertNotEqual(self.opt("@agent_since"), since)
        self.assertEqual(len([c for c in self.calls() if c.startswith("argv --marker-only")]), 2)

    def test_a_viewed_newer_ask_replaces_the_open_one(self):
        for out in (True, False):
            self.raise_by_marker("pick A or B")
            self.wake("task-notification", self.WAKEUPS[0][1], "w1")
            self.decider(m_rc=0, m_line="now pick C or D")
            self.bg_pending(out)
            env = dict(self.env, FAKE_FRONT="wez", FAKE_ACTIVE_CLIENTS="1")
            r = subprocess.run(["bash", str(self.script), "done", "claude"], text=True, capture_output=True,
                               input=payload("Stop", last_assistant_message="m", prompt_id="w1"), env=env,
                               timeout=15)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(self.state(), "running" if out else "idle")
            self.assertFalse(self.has_opt("@agent_ask_bg"), out)
            self.assertEqual(self.opt("@agent_ask_seen"), "now pick C or D", out)
            self.assertFalse(self.has_opt("@agent_held_detail"), out)
            sn.IndicatorNoticeTests.assert_recent_epoch(self, self.opt("@agent_seen_at"))
            self.raw("clear", payload("SessionEnd", reason="other"))
            self.bg_pending(True)

    def test_a_relay_or_peer_message_keeps_the_seen_line(self):
        for name, prompt in self.WAKEUPS[1:]:
            self.raise_by_marker("pick A or B")
            self.clear_current()
            self.wake(name, prompt, "w1")
            self.assertEqual(self.state(), "running", name)
            self.assertEqual(self.opt("@agent_ask_seen"), "pick A or B", name)
            self.raw("clear", payload("SessionEnd", reason="other"))

    def test_a_pause_and_resume_keep_the_ask(self):
        # 2026-12-05: the pause key messaged an agent whose raised ask was
        # open while a wake-up turn ran. The paused Stop wrote `paused`
        # (leaving needs-input drops ask_bg/ask_from) and RESUME turned that
        # into idle: Mack's question was gone without him answering it.
        line = "Desk tabs: should idle ones auto-close"
        pause = "[message from @peer] PAUSE: stop at the next safe point."
        resume = "[message from @peer] RESUME: carry on."
        for joins_w1 in (True, False):
            for out in (True, False):
                why = (joins_w1, out)
                self.bg_pending(True)
                self.raise_by_marker(line)
                self.decider(m_rc=2)
                self.wake("task-notification", self.WAKEUPS[0][1], "w1")
                self.raised(line)
                stamp = str(int(time.time()))
                if joins_w1:
                    # The PAUSE lands inside the woken turn: its Stop is paused.
                    self.set_opt("@agent_paused", stamp)
                    pid = "w1"
                else:
                    self.bg_pending(False)
                    self.stop(msg="Reviewer finished.", prompt_id="w1")
                    self.raised(line)
                    self.set_opt("@agent_paused", stamp)
                    self.wake("verified peer", pause, "p2")
                    self.raised(line)
                    pid = "p2"
                self.bg_pending(out)
                self.stop(msg="Paused.", prompt_id=pid)
                self.raised(line)
                self.assertEqual(self.opt("@agent_paused"), stamp, why)
                self.assertEqual(self.opt("@agent_turn_result"), "%s paused" % pid, why)
                # RESUME: agent-pause.py drops the flag (and turns only a
                # `paused` state idle), then messages the agent.
                self.tmux("set-option", "-uw", "-t", self.win, "@agent_paused")
                self.wake("verified peer", resume, "r1")
                self.raised(line)
                self.bg_pending(False)
                self.stop(msg="Resumed and finished.", prompt_id="r1")
                self.raised(line)
                # Mack's own prompt answers it.
                self.raw("running", payload("UserPromptSubmit", prompt="close them after 2h", prompt_id="u2"))
                self.assertEqual(self.state(), "running", why)
                self.assertFalse(self.has_opt("@agent_ask_bg"), why)
                self.assertFalse(self.has_opt("@agent_ask_from"), why)
                self.raw("done", payload("Stop", last_assistant_message="ok", prompt_id="u2"))
                self.raw("clear", payload("SessionEnd", reason="other"))

    def tmux(self, *args):
        r = subprocess.run(self.tmuxcmd + list(args), text=True, capture_output=True, timeout=5)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_a_main_permission_gate_still_resumes_its_turn(self):
        # (v) Plain: the gate's own PostToolUse goes running.
        self.start_turn()
        self.raw("needs-approval", af.perm())
        self.raw("heartbeat", af.post_tool_use())
        self.assertEqual(self.state(), "running")
        # Landing on a raised ask (in its woken turn), the gate replaces it,
        # and answering it resumes the turn as before.
        self.raise_by_marker("pick A or B")
        self.wake("task-notification", self.WAKEUPS[0][1], "w1")
        self.raw("needs-approval", af.perm(command="git push"))
        self.assertEqual((self.state(), self.opt("@agent_detail_kind")), ("needs-input", "perm"))
        self.assertFalse(self.has_opt("@agent_ask_bg"))
        self.raw("heartbeat", af.post_tool_use())
        self.assertEqual(self.state(), "running")
        self.assertFalse(self.has_opt("@agent_ask_from"))


if __name__ == "__main__":
    unittest.main()
