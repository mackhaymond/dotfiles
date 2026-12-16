"""Codex state parity, round 2 (2026-12-14): the readers against a REAL codex
0.177.4 run, and the watcher/indicator rules built on them.

  * codex_tail (agent-tab-watcher.sh): a question asked from inside a
    code-mode exec cell is `ask`; the last turn's id and whether it carries a
    turn_attribution (a /compact's own turn does not).
  * codex_bg_scan (agent-core-lib.sh): background terminals and subagents a
    turn left running.
  * the watcher: a /compact after a Stop is not that turn going on; a Stop
    held for background work stays running with the gear and finishes done
    when it drains.
  * codex_limit_hit (agent-core-lib.sh): calls codex-limit once, tolerates
    it missing.

Fixtures: tests/fixtures/codex-0177/, one real rollout (thread
01a277dd-0d01-7d31-8bec-c2ecfa5926d5, scrubbed: instructions, context and
reasoning blobs dropped) cut at the moments that matter. The watcher runs
against test_agent_jump_watcher's fake tmux. Run with unittest.
"""
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import threading
import time
import unittest

import test_agent_jump_watcher as jw
import test_codex_indicator as ci
import test_codex_watcher_parity as cp

FIX = Path(__file__).resolve().parent / "fixtures" / "codex-0177"
CORE_LIB = jw.WATCHER.parent / "agent-core-lib.sh"
TAIL_FN = ('eval "$(awk \'/^codex_tail\\(\\) \\{/{f=1} f{print} f&&/^\\}/{f=0}\' "$1")"\n'
           'CODEX_TAIL_BYTES=65536\n')


def fx(name):
    return (FIX / name).read_text()


def upto(text, pat):
    """The text through the end of the first line holding pat."""
    i = text.index(pat)
    return text[:text.index("\n", i) + 1]


def bash(script, *args, env=None):
    r = subprocess.run(["bash", "-c", script, "t", *args], capture_output=True, text=True, timeout=20,
                       env=env or os.environ.copy())
    assert r.returncode == 0, r.stderr
    return r.stdout


class Tmp:
    def __init__(self):
        self.dir = Path(tempfile.mkdtemp(prefix="cx-state-"))

    def file(self, name, text):
        p = self.dir / name
        p.write_text(text)
        return str(p)

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


def codex_tail(path):
    out = bash(TAIL_FN + 'codex_tail "$2"; printf "%s|%s|%s|%s\\n" "$cx_mark" "$cx_tid" "$cx_attr" "$cx_txt"',
               str(jw.WATCHER), path)
    return out.rstrip("\n").split("|")


def bg_scan(path, codex_home="/nonexistent-codex-home"):
    """(terminals, live children). CODEX_HOME: where codex_kid_done looks
    for the children's own rollouts (none by default: a child is live)."""
    env = dict(os.environ, CODEX_HOME=codex_home)
    out = bash('. "$1"; codex_bg_scan "$2"; echo "$CB_TERM $CB_KIDS"', str(CORE_LIB), path, env=env)
    return tuple(int(x) for x in out.split())


KID = "01a277e2-7da8-7ed1-8250-e67e4a537d5e"   # the real child of subagent-*.jsonl


def kid_rollout(home, last):
    """A child's own rollout under HOME/sessions, its last turn marker LAST."""
    d = Path(home) / "sessions/2026/12/15"
    d.mkdir(parents=True, exist_ok=True)
    started = '{"timestamp":"2026-12-15T04:07:42.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"k1"}}\n'
    closed = '{"timestamp":"2026-12-15T04:08:40.000Z","type":"event_msg","payload":{"type":"%s","turn_id":"k1"}}\n'
    (d / ("rollout-2026-12-15T04-07-41-%s.jsonl" % KID)).write_text(
        started + (closed % last if last != "task_started" else ""))


class RealRolloutReaderTests(unittest.TestCase):
    def setUp(self):
        self.t = Tmp()

    def tearDown(self):
        self.t.close()

    def test_question_inside_a_code_mode_exec_cell_is_an_ask(self):
        mark, tid, attr, txt = codex_tail(str(FIX / "exec-ask-open.jsonl"))
        self.assertEqual((mark, attr, txt), ("ask", "1", "Pick A or B?"))
        # Answered (retained_context verified_answer): the turn goes on.
        ans = self.t.file("ans.jsonl", upto(fx("exec-ask-answered.jsonl"), '"verified_answer"'))
        self.assertEqual(codex_tail(ans)[0], "started")
        self.assertEqual(codex_tail(str(FIX / "exec-ask-answered.jsonl"))[0], "complete")

    def test_a_yielded_cell_is_still_asking_until_it_runs_out(self):
        text = fx("exec-ask-open.jsonl")
        call = [ln for ln in text.splitlines() if '"custom_tool_call",' in ln and "request_user_input" in ln][-1]
        cid = call.split('"call_id":"')[1].split('"')[0]
        yielded = text + ('{"timestamp":"2026-12-15T04:04:30.000Z","type":"response_item","payload":'
                          '{"type":"custom_tool_call_output","call_id":"%s","output":"Script running with cell ID 3"}}\n' % cid)
        self.assertEqual(codex_tail(self.t.file("y.jsonl", yielded))[0], "ask")
        # ANOTHER cell running out ("Script completed") is not this ask's
        # answer (review 2026-12-15, item 3); the ask cell's own non-yield
        # output, or the verified_answer, is.
        ran = yielded + ('{"timestamp":"2026-12-15T04:04:40.000Z","type":"response_item","payload":'
                         '{"type":"function_call_output","call_id":"call_w","output":"Script completed"}}\n')
        self.assertEqual(codex_tail(self.t.file("r.jsonl", ran))[0], "ask")
        own = yielded + ('{"timestamp":"2026-12-15T04:04:41.000Z","type":"response_item","payload":'
                         '{"type":"custom_tool_call_output","call_id":"%s","output":"Script failed"}}\n' % cid)
        self.assertEqual(codex_tail(self.t.file("o.jsonl", own))[0], "started")

    def test_the_async_ask_and_a_mention_are_not_asks(self):
        # Item 4: only a real call counts - not the _async one, not a call
        # in a comment or a string, not one without `tools.`.
        call = [ln for ln in fx("exec-ask-open.jsonl").splitlines()
                if '"custom_tool_call",' in ln and "request_user_input" in ln][-1]
        started = fx("exec-ask-open.jsonl").splitlines()[0] + "\n"
        real = "const r = await tools.message_user__request_user_input("
        self.assertIn(real, call)
        self.assertEqual(codex_tail(self.t.file("c.jsonl", started + call + "\n"))[0], "ask")
        for i, to in enumerate([
                "const r = await tools.message_user__request_user_input_async(",
                "// never call tools.request_user_input(x)\\nconst r = f(",
                "/* tools.request_user_input( */ const r = f(",
                "const r = f(\\\"tools.request_user_input(\\\", ",
                "const r = f('tools.request_user_input(', ",
                "const r = f(`tools.request_user_input(`, ",
                "const r = request_user_input("]):
            text = started + call.replace(real, to, 1) + "\n"
            self.assertNotEqual(codex_tail(self.t.file("m%d.jsonl" % i, text))[0], "ask", to)
        text = started + call.replace(real, "// a note\\n" + real, 1) + "\n"
        self.assertEqual(codex_tail(self.t.file("n.jsonl", text))[0], "ask", "a real call after a comment")

    def test_review_turn_is_attributed_unlike_a_compaction(self):
        # Item 7 (a real /review, codex 0.177.4): its task_started carries a
        # turn_attribution (turn_trigger null), so the compaction rule never
        # takes it for one.
        mark, tid, attr, _ = codex_tail(str(FIX / "review-parent.jsonl"))
        self.assertEqual((mark, attr), ("complete", "1"))
        self.assertTrue(tid)

    def test_compaction_turn_has_a_new_id_and_no_attribution(self):
        first = codex_tail(self.t.file("f.jsonl", upto(fx("compact-running.jsonl"), '"type":"task_complete"')))
        comp = codex_tail(str(FIX / "compact-running.jsonl"))
        self.assertEqual((first[0], first[2]), ("complete", "1"))
        self.assertEqual((comp[0], comp[2]), ("started", "0"))
        self.assertNotEqual(first[1], comp[1])
        self.assertTrue(comp[1])
        self.assertEqual(codex_tail(str(FIX / "compact-done.jsonl"))[0], "complete")

    def test_background_terminals_and_subagents_outliving_the_turn(self):
        self.assertEqual(bg_scan(str(FIX / "bg-terminal-running.jsonl")), (1, 0))
        self.assertEqual(bg_scan(str(FIX / "bg-terminal-exited.jsonl")), (0, 0))
        self.assertEqual(bg_scan(str(FIX / "subagent-running.jsonl")), (0, 1))
        self.assertEqual(bg_scan(str(FIX / "subagent-done.jsonl")), (0, 0))
        for f in ("compact-done.jsonl", "exec-ask-answered.jsonl"):
            self.assertEqual(bg_scan(str(FIX / f)), (0, 0), f)
        # A resume (a new session_meta) forgets the old frontend's work.
        meta = fx("bg-terminal-running.jsonl").splitlines()[0] + "\n"
        self.assertEqual(bg_scan(self.t.file("m.jsonl", fx("bg-terminal-running.jsonl") + meta)), (0, 0))
        self.assertEqual(bg_scan(str(self.t.dir / "missing.jsonl")), (0, 0))
        self.assertEqual(bg_scan(""), (0, 0))

    def test_a_child_whose_own_rollout_closed_is_not_out(self):
        # Item 2: codex does not always write the parent's closing
        # SubAgentActivity (real: rollout-2026-08-19T17-54-53-01a01c05…).
        # The child's own rollout decides then.
        home = self.t.dir / "codex-home"
        self.assertEqual(bg_scan(str(FIX / "subagent-running.jsonl"), str(home)), (0, 1), "no child file: out")
        kid_rollout(home, "task_started")
        self.assertEqual(bg_scan(str(FIX / "subagent-running.jsonl"), str(home)), (0, 1), "its turn open: out")
        kid_rollout(home, "task_complete")
        self.assertEqual(bg_scan(str(FIX / "subagent-running.jsonl"), str(home)), (0, 0), "its turn closed")
        kid_rollout(home, "turn_aborted")
        self.assertEqual(bg_scan(str(FIX / "subagent-running.jsonl"), str(home)), (0, 0), "aborted")


class CodexLimitHitTests(unittest.TestCase):
    def test_calls_codex_limit_once_and_tolerates_it_missing(self):
        t = Tmp()
        try:
            log = t.dir / "calls.log"
            fake = t.dir / "codex-limit"
            fake.write_text('#!/bin/sh\nprintf "%%s|" "$@" >> "%s"; echo >> "%s"\n' % (log, log))
            fake.chmod(0o755)
            env = dict(os.environ, CODEX_LIMIT_BIN=str(fake))
            out = bash('. "$1"; codex_limit_hit @7 1797000000 01a1-turn /r/roll.jsonl; echo rc=$?',
                       str(CORE_LIB), env=env)
            self.assertEqual(out.strip(), "rc=0")
            for _ in range(50):          # detached: it lands shortly
                if log.exists() and log.read_text().strip():
                    break
                time.sleep(0.05)
            self.assertEqual(log.read_text().splitlines(), ["hit|@7|1797000000|01a1-turn|/r/roll.jsonl|"])
            env = dict(os.environ, CODEX_LIMIT_BIN=str(t.dir / "absent"))
            out = bash('. "$1"; codex_limit_hit @7 1 t /r; echo rc=$?', str(CORE_LIB), env=env)
            self.assertEqual(out.strip(), "rc=0")
        finally:
            t.close()

    def test_both_limit_writers_call_it(self):
        w = jw.WATCHER.read_text()
        i = (jw.WATCHER.parent / "executable_agent-tab-indicator.sh").read_text()
        self.assertEqual(w.count('codex_limit_hit "$win" "$r" "$tid" "$rp"'), 1)
        self.assertEqual(i.count('codex_limit_hit "$win" "$CL_R" "$s_id" "$cx_roll"'), 1)


def task_line(t, tid, attributed):
    attr = (',"turn_attribution":{"turn_id":"%s","turn_trigger":"user"}' % tid) if attributed else ""
    return ('{"timestamp":"%s","ordinal":1,"type":"event_msg","payload":{"type":"task_started",'
            '"turn_id":"%s"%s,"started_at":1}}\n' % (cp.iso(t), tid, attr))


def complete_line(t, tid):
    return ('{"timestamp":"%s","ordinal":1,"type":"event_msg","payload":{"type":"task_complete",'
            '"turn_id":"%s","last_agent_message":"ok"}}\n' % (cp.iso(t), tid))


class WatcherTests(unittest.TestCase):
    make = cp.CodexParityTests.make
    run_ticks = cp.CodexParityTests.run_ticks
    rollout = cp.CodexParityTests.rollout
    put = cp.CodexParityTests.put
    codex_window = cp.CodexParityTests.codex_window
    calls = cp.CodexParityTests.calls

    def tearDown(self):
        self.f.close()

    def test_a_compaction_after_the_stop_is_not_the_turn_going_on(self):
        now = int(time.time())
        self.make({}, [])
        user = task_line(now - 90, "T1", True) + complete_line(now - 10, "T1")
        compact = self.rollout("rollout-c.jsonl", user + task_line(now - 6, "T2", False) + cp.line_at(now - 3))
        agent_turn = self.rollout("rollout-a.jsonl", user + task_line(now - 6, "T3", True) + cp.line_at(now - 3))
        blocked = self.rollout("rollout-b.jsonl", task_line(now - 90, "T1", True) + cp.line_at(now - 3))
        te = {"@agent_turn_end": "%d T1 loud" % (now - 10), "@agent_detail_kind": "done", "@agent_detail": "ok"}
        self.put({
            "@1": self.codex_window(1, "done", now - 10, compact, **te),
            "@2": self.codex_window(2, "done", now - 10, agent_turn, **te),
            "@3": self.codex_window(3, "done", now - 10, blocked, **te),
            # No id in the turn end: the old rule stands.
            "@4": self.codex_window(4, "done", now - 10, compact, **dict(te, **{"@agent_turn_end": "%d - loud" % (now - 10)})),
        }, [{"window": "@%d" % i, "tty": cp.CODEX_TTY} for i in range(1, 5)])
        s = self.run_ticks(2)
        got = {w: s["windows"][w]["opts"]["@agent_state"] for w in ("@1", "@2", "@3", "@4")}
        self.assertEqual(got, {"@1": "done", "@2": "running", "@3": "running", "@4": "running"})

    def held(self, rp):
        now = int(time.time())
        return self.codex_window(1, "running", now - 30, rp, **{
            "@agent_bg_owner": "user", "@agent_turn_end": "%d T1 loud" % (now - 30),
            "@agent_detail_kind": "done", "@agent_detail": "started"})

    def check_hold_then_release(self, running_fx, drained_fx):
        self.make({}, [])
        rp = self.rollout("rollout-h.jsonl", fx(running_fx))
        self.put({"@1": self.held(rp)}, [{"window": "@1", "tty": cp.CODEX_TTY}])
        s = self.run_ticks(4)
        o = s["windows"]["@1"]["opts"]
        self.assertEqual(o["@agent_state"], "running", "held while the work is out")
        self.assertTrue(o.get("@agent_workflow"), o)
        self.assertEqual(o.get("@agent_bg_owner"), "user")
        Path(rp).write_text(fx(drained_fx))
        s = self.run_ticks(5)
        o = s["windows"]["@1"]["opts"]
        self.assertEqual(o["@agent_state"], "done", o)
        self.assertNotIn("@agent_bg_owner", o)
        self.assertFalse(o.get("@agent_workflow"), o)

    def test_a_background_terminal_holds_the_tab_then_it_finishes_done(self):
        self.check_hold_then_release("bg-terminal-running.jsonl", "bg-terminal-exited.jsonl")

    def test_a_subagent_holds_the_tab_then_it_finishes_done(self):
        self.check_hold_then_release("subagent-running.jsonl", "subagent-done.jsonl")

    def test_a_live_turns_subagent_lights_the_gear_and_holds_nothing(self):
        # Mid-turn (no Stop, no @agent_bg_owner), as a Claude's background
        # subagent does: the gear while the child is out, gone when it ends.
        # A background terminal alone is not a subagent: no gear mid-turn.
        for fixture, gear in (("subagent-running.jsonl", True), ("subagent-done.jsonl", False),
                              ("bg-terminal-running.jsonl", False)):
            with self.subTest(fixture):
                now = int(time.time())
                self.make({}, [])
                rp = self.rollout("rollout-l.jsonl", task_line(now - 50, "T9", True) + fx(fixture)
                                  + task_line(now - 20, "T9", True) + cp.line_at(now - 1))
                self.put({"@1": self.codex_window(1, "running", now - 60, rp, **{"@agent_detail_kind": "run"})},
                         [{"window": "@1", "tty": cp.CODEX_TTY}])
                o = self.run_ticks(3)["windows"]["@1"]["opts"]
                self.assertEqual(o["@agent_state"], "running", o)
                self.assertEqual(bool(o.get("@agent_workflow")), gear, o)
                self.assertNotIn("@agent_bg_owner", o)
                self.f.close()

    def test_the_gears_answer_never_drops_a_later_childs_gate(self):
        # The live turn was scanned with no child out; then a child is
        # spawned, its prompt raises the tab, and the parent's turn ends.
        now = int(time.time())
        self.make({}, [])
        tid = codex_tail(str(FIX / "subagent-running.jsonl"))[1]
        rp = self.rollout("rollout-w.jsonl", task_line(now - 50, "T0", True) + cp.line_at(now - 1))
        self.put({"@1": self.codex_window(1, "running", now - 60, rp, **{"@agent_detail_kind": "run"})},
                 [{"window": "@1", "tty": cp.CODEX_TTY}])
        text, env = fx("subagent-running.jsonl") + complete_line(now - 5, tid), self.f.env()

        def later():
            time.sleep(1.5)
            Path(rp).write_text(text)
            subprocess.run([shutil.which("tmux", path=env["PATH"]), "set-option", "-w", "-t", "@1", "@agent_ask_from", KID, ";",
                            "set-option", "-w", "-t", "@1", "@agent_since", "%d needs-input" % (now - 30), ";",
                            "set-option", "-w", "-t", "@1", "@agent_state", "needs-input"], env=env, capture_output=True)
        t = threading.Thread(target=later)
        t.start()
        o = self.run_ticks(12)["windows"]["@1"]["opts"]
        t.join()
        self.assertEqual((o["@agent_state"], o.get("@agent_ask_from")), ("needs-input", KID), o)

    def test_a_real_exec_cell_question_raises_needs_input(self):
        now = int(time.time())
        self.make({}, [])
        rp = self.rollout("rollout-q.jsonl", fx("exec-ask-open.jsonl"))
        self.put({"@1": self.codex_window(1, "running", now - 60, rp, **{"@agent_detail_kind": "run"})},
                 [{"window": "@1", "tty": cp.CODEX_TTY}])
        s = self.run_ticks(3)
        o = s["windows"]["@1"]["opts"]
        self.assertEqual((o["@agent_state"], o["@agent_detail_kind"], o["@agent_detail"], o["@agent_ask_from"]),
                         ("needs-input", "ask", "Pick A or B?", "main"))


    # --- review 2026-12-15 ---

    def gated(self, rp, asker, idx=1):
        now = int(time.time())
        return self.codex_window(idx, "needs-input", now - 30, rp, **{
            "@agent_ask_from": asker, "@agent_detail_kind": "approval", "@agent_detail": "Bash: ls"})

    def test_a_childs_gate_outlives_the_parents_turn_end_until_the_child_ends(self):
        # Item 1: needs-input raised by a routed child; the parent's turn then
        # completes (after the stamp) while the child's prompt still waits.
        now = int(time.time())
        self.make({}, [])
        tid = codex_tail(str(FIX / "subagent-running.jsonl"))[1]
        rp = self.rollout("rollout-g.jsonl", fx("subagent-running.jsonl") + complete_line(now - 5, tid))
        main = self.rollout("rollout-m.jsonl", fx("subagent-running.jsonl") + complete_line(now - 5, tid))
        self.put({"@1": self.gated(rp, KID), "@2": self.gated(main, "main", 2)},
                 [{"window": "@1", "tty": cp.CODEX_TTY}, {"window": "@2", "tty": cp.CODEX_TTY}])
        s = self.run_ticks(5)
        o = s["windows"]["@1"]["opts"]
        self.assertEqual((o["@agent_state"], o.get("@agent_ask_from")), ("needs-input", KID), o)
        # The same turn end over main's own gate still finishes it.
        self.assertNotEqual(s["windows"]["@2"]["opts"]["@agent_state"], "needs-input")
        # The child's own rollout closes (it ended or failed): the gate is gone.
        kid_rollout(self.f.home / ".codex", "task_complete")
        s = self.run_ticks(5)
        o = s["windows"]["@1"]["opts"]
        self.assertEqual(o["@agent_state"], "done", o)
        self.assertNotIn("@agent_ask_from", o)

    def test_a_child_that_never_closes_in_the_parent_releases_by_its_own_rollout(self):
        # Item 2: no closing SubAgentActivity in the parent, but the child's
        # own rollout shows its turn closed: the hold ends.
        self.make({}, [])
        rp = self.rollout("rollout-h.jsonl", fx("subagent-running.jsonl"))
        kid_rollout(self.f.home / ".codex", "task_complete")
        self.put({"@1": self.held(rp)}, [{"window": "@1", "tty": cp.CODEX_TTY}])
        o = self.run_ticks(4)["windows"]["@1"]["opts"]
        self.assertEqual(o["@agent_state"], "done", o)
        self.assertNotIn("@agent_bg_owner", o)

    def test_no_background_hold_outlives_its_cap(self):
        # Item 2: a child whose rollout never closes (or a dev server in a
        # background terminal) holds at most AGENT_TAB_CODEX_BG_HOLD_MAX s,
        # counted from the held Stop's turn end.
        for fixture in ("subagent-running.jsonl", "bg-terminal-running.jsonl"):
            with self.subTest(fixture):
                self.make({}, [])
                rp = self.rollout("rollout-h.jsonl", fx(fixture))
                self.put({"@1": self.held(rp)}, [{"window": "@1", "tty": cp.CODEX_TTY}])
                r = self.f.run("agent-tab-watcher.sh", timeout=20, AGENT_TAB_WATCHER_MAX_TICKS="4",
                               FAKE_TAIL_LOG=str(self.tail_log), AGENT_TAB_CODEX_BG_HOLD_MAX="20")
                self.assertEqual(r.returncode, 0, r.stderr)
                o = self.f.read()["windows"]["@1"]["opts"]
                self.assertEqual(o["@agent_state"], "done", o)
                self.f.close()

    def failing(self, **extra):
        now = int(time.time())
        text = (task_line(now - 50, "T9", True) + cp.line_at(now - 40) +
                '{"timestamp":"%s","ordinal":9,"type":"event_msg","payload":{"type":"task_complete",'
                '"turn_id":"T9","last_agent_message":null,"error":{"message":"Selected model is at capacity.",'
                '"codex_error_info":"server_overloaded"}}}\n' % cp.iso(now - 5))
        self.make({}, [])
        rp = self.rollout("rollout-f.jsonl", text)
        self.put({"@1": self.codex_window(1, "running", now - 60, rp, **dict({"@agent_detail_kind": "run"}, **extra))},
                 [{"window": "@1", "tty": cp.CODEX_TTY}])
        return self.run_ticks(3)

    def test_the_watcher_claims_a_failure_once(self):
        # Item 5, watcher first: it writes failed and claims the turn.
        o = self.failing()["windows"]["@1"]["opts"]
        self.assertEqual((o["@agent_state"], o.get("@agent_fail_turn"), o.get("@agent_fail_by")),
                         ("failed", "T9", "w"), o)

    def test_a_failure_the_indicator_claimed_is_not_written_by_the_watcher(self):
        # Item 5, Stop first / at the same moment: the indicator's claim
        # landed (its write may not have yet): the watcher writes nothing.
        s = self.failing(**{"@agent_fail_turn": "T9", "@agent_fail_by": "i1"})
        o = s["windows"]["@1"]["opts"]
        self.assertEqual(o["@agent_state"], "running", o)
        wrote = [c for c in s["calls"] if c[:1] == ["set-option"] and "failed" in c]
        self.assertFalse(wrote, wrote)


class IndicatorTests(unittest.TestCase):
    """The hook side, on test_codex_indicator's isolated harness (fake tmux,
    fake codex-terminal-owner; thread "aaaa" bound to window @7)."""
    setUp_ = ci.IndicatorIntegrationTests.setUp
    tearDown = ci.IndicatorIntegrationTests.tearDown
    bind = ci.IndicatorIntegrationTests.bind
    hook = ci.IndicatorIntegrationTests.hook
    window = ci.IndicatorIntegrationTests.window
    set_rollout = ci.IndicatorIntegrationTests.set_rollout

    def setUp(self):
        self.setUp_()
        shutil.copy(ci.SOURCE.parent / "agent-topic-drift.awk", self.root)

    def put(self, **opts):
        state = json.loads(self.state.read_text())
        state["windows"]["@7"].update(opts)
        self.state.write_text(json.dumps(state))

    def calls(self):
        return json.loads(self.state.read_text())["calls"]

    def threads(self, parent="aaaa"):
        (self.root / ".codex").mkdir(exist_ok=True)
        with sqlite3.connect(self.root / ".codex/state_5.sqlite") as db:
            db.execute("create table threads (id text, thread_source text, rollout_path text, name text, title text)")
            db.execute("create table thread_spawn_edges (parent_thread_id text, child_thread_id text, status text)")
            db.execute("insert into threads values (?, 'user', '', 'Parent thread', 'hi')", (parent,))
            db.execute("insert into threads values ('cccc', 'subagent', '/r/kid.jsonl', 'kid', 'kid')")
            db.execute("insert into threads values ('dddd', 'subagent', '/r/kid2.jsonl', 'kid2', 'kid2')")
            db.execute("insert into thread_spawn_edges values (?, 'cccc', 'open')", (parent,))
            db.execute("insert into thread_spawn_edges values (?, 'dddd', 'open')", (parent,))

    def test_a_failure_the_watcher_recorded_is_not_written_or_paged_again(self):
        self.hook("running")
        self.set_rollout(ci.IndicatorIntegrationTests.STARTED + ci.IndicatorIntegrationTests.FAILED)
        # The watcher read the failed task_complete first (A FAILED TURN IS
        # PAGED ONCE): its turn end names the turn.
        self.put(**{"@agent_state": "failed", "@agent_detail_kind": "fail",
                    "@agent_turn_end": "%d t-1 failed" % int(time.time()), "@agent_turn_result": "t-1 loud"})
        n = len(self.calls())
        w = self.hook("done", turn_id="t-1", last_agent_message=None)
        self.assertEqual(w["@agent_state"], "failed")
        # (The owner binding is re-stamped on every codex hook; nothing else.)
        wrote = [c for c in self.calls()[n:] if c[0] == "set-option"
                 and not set(c) & {"@agent_session_id", "@agent_owner_token"}]
        self.assertFalse(wrote, wrote)

    def test_a_stop_with_a_background_terminal_running_is_held(self):
        self.hook("running")
        tid = codex_tail(str(FIX / "bg-terminal-running.jsonl"))[1]
        self.set_rollout(fx("bg-terminal-running.jsonl"))
        w = self.hook("done", turn_id=tid, last_agent_message="started")
        self.assertEqual((w["@agent_state"], w.get("@agent_bg_owner")), ("running", "user"))
        # Its exit is in the rollout by the next Stop: nothing out, done.
        self.hook("running")
        self.set_rollout(fx("bg-terminal-exited.jsonl"))
        w = self.hook("done", turn_id=tid, last_agent_message="started")
        self.assertEqual(w["@agent_state"], "done")
        self.assertNotIn("@agent_bg_owner", w)

    def test_a_stop_with_a_subagent_out_is_held(self):
        self.hook("running")
        self.set_rollout(fx("subagent-running.jsonl"))
        self.assertEqual(self.hook("done", turn_id="x", last_agent_message="spawned")["@agent_state"], "running")

    def test_a_subagents_approval_gate_is_the_parents_and_only_its_answer_clears_it(self):
        self.threads()
        self.hook("running")
        w = self.hook("needs-approval", sid="cccc", tool_name="Bash", tool_input={"command": "ls"})
        self.assertEqual((w["@agent_state"], w.get("@agent_ask_from")), ("needs-input", "cccc"))
        self.assertNotEqual(w.get("@agent_rollout"), "/r/kid.jsonl", "a child's rollout is never the tab's")
        # Another subagent's tool call, and its Stop: not the tab's.
        self.assertEqual(self.hook("heartbeat", sid="dddd")["@agent_state"], "needs-input")
        self.assertEqual(self.hook("done", sid="cccc", turn_id="k1")["@agent_state"], "needs-input")
        # The asking subagent's next tool call: its gate was answered.
        self.assertEqual(self.hook("heartbeat", sid="cccc")["@agent_state"], "running")
        # ...and once answered, its tool calls are inert again.
        self.hook("done", turn_id="t-1", last_agent_message="ok")
        self.assertEqual(self.hook("heartbeat", sid="cccc")["@agent_state"], "done")
        # Ending (SubagentStop, agent_id under the parent's session) ends it too.
        self.hook("running")
        self.hook("needs-approval", sid="cccc", tool_name="Bash", tool_input={"command": "ls"})
        self.assertEqual(self.hook("subagent-stop", sid="aaaa", agent_id="cccc")["@agent_state"], "running")

    def test_a_thread_with_no_parent_stays_inert(self):
        self.threads()
        self.hook("running")
        before = self.window()
        self.hook("needs-approval", sid="eeee", tool_name="Bash", tool_input={"command": "ls"})
        self.assertEqual(self.window(), before)

    def test_codex_prompts_feed_topic_drift_and_a_stated_task_titles_the_tab(self):
        sid = "aaaa0000-1111"          # (task_seen wants a real-length id)
        self.bind(sid)
        self.threads(sid)
        self.hook("running", sid=sid, prompt="Fix the sidebar row percent for codex tabs please")
        drift = self.root / ".cache/agent-tab/drift" / sid
        self.assertTrue(drift.exists(), "a codex prompt feeds the detector")
        self.hook("heartbeat", sid=sid, hook_event_name="PostToolUse", tool_name="Bash",
                  tool_input={"command": 'agent-time start "Codex sidebar percent" --kind implement'},
                  tool_response="ok")
        text = drift.read_text()
        self.assertIn("task\tCodex sidebar percent\n", text)
        # A routed subagent's prompt never does.
        self.hook("running", sid="cccc", prompt="Unrelated child work about printers")
        self.assertEqual(drift.read_text(), text)

    # --- review 2026-12-15 ---

    def inbox(self):
        d = self.root / "inbox" / "aaaa"
        d.mkdir(parents=True, exist_ok=True)
        return d

    def stop(self):
        return self.hook("done", turn_id="t-1", last_agent_message="ok",
                         _env={"CODEX_INBOX_DIR": str(self.root / "inbox")})

    def until(self, pred, secs=6.0):
        end = time.monotonic() + secs
        while time.monotonic() < end:
            if pred(self.window()):
                return True
            time.sleep(0.1)
        return pred(self.window())

    def test_a_stop_the_inbox_blocked_stays_running(self):
        # Item 6: codex-inbox answered this Stop with decision block (a
        # message arrived at turn end): the turn goes on, no done, no page.
        self.hook("running")
        d = self.inbox()
        (d / ".continuing").touch()
        t = time.time() + 2
        os.utime(d / ".continuing", (t, t))
        w = self.stop()
        self.assertEqual(w["@agent_state"], "running")
        self.assertNotEqual(w.get("@agent_detail_kind"), "done")

    def test_a_stop_racing_the_inbox_waits_for_its_answer(self):
        # Item 6, the hook order: codex-inbox runs in another hooks.json
        # group, maybe after this Stop. A message waiting = undecided: no
        # write now, a re-check once the inbox has answered.
        self.hook("running")
        d = self.inbox()
        msg = d / ("1765000000000-1-ab.msg")
        msg.write_text('{"text":"hi"}')
        self.assertEqual(self.stop()["@agent_state"], "running")
        # The inbox blocks (claims the message, writes the marker).
        time.sleep(0.5)
        msg.unlink()
        (d / ".continuing").touch()
        time.sleep(4)
        self.assertEqual(self.window()["@agent_state"], "running")
        # ...and when it did not block (the message was withdrawn), the
        # deferred Stop paints done.
        (d / ".continuing").unlink()
        msg.write_text('{"text":"hi"}')
        self.assertEqual(self.stop()["@agent_state"], "running")
        time.sleep(0.5)
        msg.unlink()
        self.assertTrue(self.until(lambda w: w["@agent_state"] == "done"), self.window())

    def test_a_stale_or_absent_continuation_marker_is_an_ordinary_stop(self):
        self.hook("running")
        self.assertEqual(self.stop()["@agent_state"], "done")
        self.hook("running")
        d = self.inbox()
        (d / ".continuing").touch()
        t = time.time() - 700          # an Esc'd continuation, 11+ min ago
        os.utime(d / ".continuing", (t, t))
        self.assertEqual(self.stop()["@agent_state"], "done")

    def test_failure_claim_stop_first_watcher_first_and_simultaneous(self):
        # Item 5. Stop first: the Stop writes failed and claims the turn.
        self.hook("running")
        self.set_rollout(ci.IndicatorIntegrationTests.STARTED + ci.IndicatorIntegrationTests.FAILED)
        w = self.hook("done", turn_id="t-1", last_agent_message=None)
        self.assertEqual((w["@agent_state"], w.get("@agent_fail_turn")), ("failed", "t-1"))
        self.assertTrue(w.get("@agent_fail_by", "").startswith("i"), w)
        # Watcher first, its turn end not yet read: the claim alone stops it.
        self.hook("running")
        self.put(**{"@agent_fail_turn": "t-1", "@agent_fail_by": "w"})
        n = len(self.calls())
        w = self.hook("done", turn_id="t-1", last_agent_message=None)
        self.assertEqual(w["@agent_state"], "running")
        self.assertFalse([c for c in self.calls()[n:] if c[:1] == ["set-option"] and "failed" in c])
        # Simultaneous: two Stops at once, both reading no failure: one write.
        self.hook("running")
        self.set_rollout((ci.IndicatorIntegrationTests.STARTED + ci.IndicatorIntegrationTests.FAILED).replace("t-1", "t-2"))
        n = len(self.calls())
        data = json.dumps(dict(session_id="aaaa", cwd="/work/project", turn_id="t-2", last_agent_message=None))
        procs = [subprocess.Popen(["bash", str(self.script), "done", "codex"], stdin=subprocess.PIPE,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=self.env, cwd=self.root)
                 for _ in range(2)]
        for p in procs:
            p.communicate(data.encode(), timeout=15)
        writes = [c for c in self.calls()[n:] if c[:1] == ["set-option"] and c[-2:] == ["@agent_state", "failed"]]
        self.assertEqual(len(writes), 1, writes)
        self.assertEqual(self.window()["@agent_state"], "failed")

    def test_stale_subagent_markers_from_a_crashed_child(self):
        # Item 8: a child that crashed with its gate open leaves its marker
        # under $TMPDIR/agent-tab-cxsub.$UID (no SubagentStop ever came).
        self.threads()
        mark = self.root / ("agent-tab-cxsub.%d" % os.getuid()) / "cccc"
        mark.parent.mkdir(exist_ok=True)
        # The tab moved on (running): a later call from that thread is inert,
        # and the marker goes.
        self.hook("running")
        mark.touch()
        before = self.window()
        self.assertEqual(self.hook("heartbeat", sid="cccc"), before)
        self.assertFalse(mark.exists())
        # Over MAIN's own gate: the stale child never answers it.
        self.hook("needs-approval", tool_name="Bash", tool_input={"command": "ls"})
        mark.touch()
        w = self.hook("heartbeat", sid="cccc")
        self.assertEqual((w["@agent_state"], w.get("@agent_ask_from")), ("needs-input", "main"))
        # Over a finished turn: inert.
        self.hook("heartbeat")
        self.hook("done", turn_id="t-1", last_agent_message="ok")
        mark.touch()
        self.assertEqual(self.hook("heartbeat", sid="cccc")["@agent_state"], "done")
        # Without a marker, a child's calls never reach the tab at all.
        self.assertEqual(self.hook("heartbeat", sid="dddd")["@agent_state"], "done")
        # A marker whose thread has no bound parent: dropped.
        (mark.parent / "eeee").touch()
        before = self.window()
        self.assertEqual(self.hook("heartbeat", sid="eeee"), before)


if __name__ == "__main__":
    unittest.main()
