"""Tests of agent-ask (dot_local/bin/executable_agent-ask).

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/agent-ask -v

The spool is a temp XDG_STATE_HOME, and a fake agent-self-lib
(AGENT_SPAWN_SELF_LIB) stands in for tmux; NeedsYou gives it a private server
(`tmux -L`, killed at the end). Nothing touches live state.
"""
import json
import os
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import unittest

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin", "executable_agent-ask")
LIB = r"""
agent_self_window() {
    [ -n "$FAKE_PANE" ] || { AGENT_SELF_ERR="no tmux pane for this agent (TMUX_PANE unset)"; return 1; }
    AGENT_SELF_PANE=$FAKE_PANE AGENT_SELF_WIN=@7
}
agent_self_tm() { printf '%s\n' "$FAKE_ROW"; }
"""
# The same, on a private tmux server.
REAL_LIB = r"""
agent_self_window() {
    AGENT_SELF_PANE=$FAKE_PANE AGENT_SELF_WIN=$FAKE_WIN
}
agent_self_tm() { env -u TMUX -u TMUX_PANE tmux -L "$FAKE_SERVER" -f /dev/null "$@"; }
"""
Q = "Which snack?"
ASK = ["--question", Q, "--option", "Apple::sweet: in the fridge", "--option", 'Pear "x"::needs a day']


class AgentAsk(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.state = os.path.join(self.tmp.name, "state")
        self.root = os.path.join(self.state, "agent-question")
        lib = os.path.join(self.tmp.name, "lib.sh")
        with open(lib, "w") as f:
            f.write(LIB)
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "AGENT_ROLE", "CUA_AGENT_ID", "CODEX_THREAD_ID")}
        self.env.update(XDG_STATE_HOME=self.state, AGENT_SPAWN_SELF_LIB=lib, FAKE_PANE="%7", FAKE_ROW="s1|",
                        AGENT_STATE_NOTICE="")

    def run_it(self, args, **env):
        return subprocess.run([sys.executable, BIN] + args, env=dict(self.env, **env), capture_output=True, text=True,
                              timeout=20)

    def start(self, args, **env):
        p = subprocess.Popen([sys.executable, BIN] + args, env=dict(self.env, **env), text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.addCleanup(lambda: p.poll() is None and p.kill())
        end = time.time() + 10
        while time.time() < end:
            ids = [n for n in self.spool() if not n.startswith(".")]
            if ids:
                self.dir = os.path.join(self.root, ids[0])
                with open(os.path.join(self.dir, "request.json")) as f:
                    return p, json.load(f)
            time.sleep(0.02)
        p.kill()
        self.fail("no request appeared: %s" % (p.communicate(),))

    def spool(self):
        return os.listdir(self.root) if os.path.isdir(self.root) else []

    def answer(self, body):
        """As the gateway does it: a link into place, the file held open. -> the open file."""
        tmp = os.path.join(self.dir, ".answer.x")
        f = open(tmp, "w+")
        f.write(body if isinstance(body, str) else json.dumps(body, ensure_ascii=False))
        f.flush()
        os.link(tmp, os.path.join(self.dir, "answer.json"))
        os.unlink(tmp)
        self.addCleanup(f.close)
        return f

    def end(self, p, code):
        out, err = p.communicate(timeout=10)
        self.assertEqual(p.returncode, code, err)
        self.assertEqual(self.spool(), [])
        return out, err

    def word(self, f, want):
        end = time.time() + 5
        while time.time() < end:
            f.seek(0)
            if f.read().endswith("\n%s\n" % want):
                return
            time.sleep(0.02)
        self.fail("no word %r" % want)

    @staticmethod
    def one(labels, **more):
        return {"answers": [dict({"question": Q, "labels": labels}, **more)]}

    def test_the_request_is_what_the_question_hook_writes(self):
        p, r = self.start(ASK + ["--header", "Snack", "--timeout", "60"])
        rid = os.path.basename(self.dir)
        self.assertRegex(rid, r"^[0-9a-f]{16}$")
        created = r.pop("created")
        self.assertLess(abs(created - time.time()), 10)
        self.assertEqual(r, {
            "v": 1, "id": rid, "pane": "%7", "session_id": "s1", "tool_name": "AskUserQuestion",
            "tool_input": {"questions": [{"question": Q, "header": "Snack", "multiSelect": False, "other": False, "options": [
                {"label": "Apple", "description": "sweet: in the fridge"},
                {"label": 'Pear "x"', "description": "needs a day"}]}]},
            "pid": p.pid, "expires": created + 60, "call": "agent-ask-" + rid,
            "transcript": os.path.join(self.state, "agent-ask", rid + ".jsonl"), "can_answer": True})
        self.assertEqual(stat.S_IMODE(os.stat(self.dir).st_mode), 0o700)
        self.assertEqual(stat.S_IMODE(os.stat(os.path.join(self.dir, "request.json")).st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(os.stat(r["transcript"]).st_mode), 0o600)
        self.answer(self.one(["Apple"]))
        self.end(p, 0)

    def test_answered_and_recorded_for_the_gateway(self):
        p, r = self.start(ASK)
        f = self.answer(self.one(['Pear "x"']))
        out, _ = self.end(p, 0)
        self.assertEqual(out, 'Pear "x"\n')
        self.word(f, "printed")
        with open(r["transcript"]) as t:
            use, result = [json.loads(line) for line in t]
        self.assertEqual(use["message"]["content"][0]["id"], r["call"])
        block = result["message"]["content"][0]
        self.assertEqual((block["type"], block["tool_use_id"]), ("tool_result", r["call"]))
        self.assertEqual(block["content"], '"%s"="Pear "x""' % Q)
        self.assertEqual(result["toolUseResult"]["answers"], {Q: 'Pear "x"'})

    def test_several_and_a_text_of_his_own(self):
        p, r = self.start(ASK + ["--multi", "--other"])
        self.assertTrue(r["tool_input"]["questions"][0]["multiSelect"])
        self.assertTrue(r["tool_input"]["questions"][0]["other"])
        self.answer(self.one(["Apple", 'Pear "x"'], other="and tea"))
        self.assertEqual(self.end(p, 0)[0], 'Apple\nPear "x"\nother: and tea\n')

    def test_the_question_is_readable_in_the_pane(self):
        p, _ = self.start(ASK + ["--header", "Snack"])
        self.answer(self.one(["Apple"]))
        out, err = self.end(p, 0)
        self.assertEqual(out, "Apple\n")
        self.assertEqual(err.splitlines()[1:], ["Snack: Which snack?", "  1. Apple - sweet: in the fridge",
                                                '  2. Pear "x" - needs a day'])

    def test_json(self):
        p, _ = self.start(ASK + ["--json"])
        self.answer(self.one([], other="é"))
        self.assertEqual(json.loads(self.end(p, 0)[0]), {"question": Q, "labels": [], "other": "é"})

    def test_a_bad_answer_is_rejected_and_the_question_stays(self):
        p, _ = self.start(ASK)
        for bad in ("nonsense", "[]", {"plan": "approve"}, {"answers": []}, self.one(["Fig"]), self.one([]),
                    self.one(["Apple", 'Pear "x"']), self.one(["Apple"], other=" "), self.one([1]),
                    {"answers": [{"question": "Which?", "labels": ["Apple"]}]}):
            self.word(self.answer(bad), "rejected")
            self.assertIsNone(p.poll(), bad)
        self.answer(self.one(["Apple"]))
        self.assertEqual(self.end(p, 0)[0], "Apple\n")

    def test_timeout(self):
        p, r = self.start(ASK + ["--timeout", "1"])
        out, err = self.end(p, 3)
        self.assertEqual(out, "")
        self.assertIn("no answer in 1 s", err)
        self.assertIn("end your turn with the question and its options", err.splitlines()[-1])
        with open(r["transcript"]) as t:
            self.assertNotIn("tool_result", t.read())

    def test_skipped(self):
        p, _ = self.start(ASK)
        os.rename(self.dir, os.path.join(self.tmp.name, "gone"))
        self.assertEqual(self.end(p, 4)[0], "")
        for s in (signal.SIGTERM, signal.SIGINT):
            p, _ = self.start(ASK)
            p.send_signal(s)
            self.end(p, 4)

    def test_not_in_tmux(self):
        r = self.run_it(ASK, FAKE_PANE="")
        self.assertEqual((r.returncode, r.stdout, self.spool()), (5, "", []))
        self.assertIn("TMUX_PANE unset", r.stderr)

    def test_only_a_main_agent_asks(self):
        for env in ({"AGENT_ROLE": "child"}, {"CUA_AGENT_ID": "a1"}, {"FAKE_ROW": "s1|@3"}):
            r = self.run_it(ASK, **env)
            self.assertEqual((r.returncode, r.stdout, self.spool()), (1, "", []), env)
            self.assertIn("refused", r.stderr)

    def test_a_codex_subagent_is_refused(self):
        home = os.path.join(self.tmp.name, "home")
        os.makedirs(home + "/.local/bin")
        os.makedirs(home + "/.codex")
        owner = home + "/.local/bin/codex-terminal-owner"
        with open(owner, "w") as f:
            f.write('#!/bin/sh\n[ "$2" = bound1 ] && echo \'{"status":"bound"}\' || echo \'{"status":"unbound"}\'\n')
        os.chmod(owner, 0o755)
        asks = lambda thread: self.run_it(ASK + ["--timeout", "1"], HOME=home, CODEX_THREAD_ID=thread)
        self.assertEqual(asks("kid1").returncode, 3)  # no database: nothing says it is one
        db = sqlite3.connect(home + "/.codex/state_5.sqlite")
        self.addCleanup(db.close)
        self.assertEqual(asks("kid1").returncode, 3)  # nor an older one without the table
        db.execute("create table thread_spawn_edges (parent_thread_id, child_thread_id, status)")
        db.executemany("insert into thread_spawn_edges values ('p', ?, 'open')", [("kid1",), ("bound1",), ("s1",)])
        db.commit()
        r = asks("kid1")
        self.assertEqual((r.returncode, r.stdout, self.spool()), (1, "", []))
        self.assertIn("this Codex thread is a subagent's", r.stderr)
        for main in ("bound1", "s1", "other"):  # bound; the window's session; no parent
            self.assertEqual(asks(main).returncode, 3, main)

    def test_an_unwritable_state_directory(self):
        with open(self.state, "w"):
            pass
        r = self.run_it(ASK)
        self.assertEqual(r.returncode, 1)
        self.assertIn("cannot put the question up", r.stderr)

    def test_usage(self):
        one = ["--question", Q, "--option", "A"]
        for bad in ([], ASK[2:], one, one + ["--option", "A::twice"], one + ["--option", "::no label"],
                    ASK + ["--timeout", "0"], ASK + ["--timeout", "x"], ASK + ["--bogus"]):
            r = self.run_it(bad)
            self.assertEqual((r.returncode, self.spool()), (2, []), bad)
            self.assertIn("usage: agent-ask", r.stderr)
        r = self.run_it(["--help"])
        self.assertEqual(r.returncode, 0)
        self.assertIn("Exit: 0 answered", r.stdout)

    def test_old_records_go(self):
        own = os.path.join(self.state, "agent-ask")
        os.makedirs(own)
        for name, age in (("old.jsonl", 2 * 86400), ("new.jsonl", 60)):
            path = os.path.join(own, name)
            with open(path, "w"):
                pass
            os.utime(path, (time.time() - age,) * 2)
        os.symlink("/nowhere", os.path.join(own, "bad.jsonl"))  # does not stop the question
        p, _ = self.start(ASK)
        self.assertNotIn("old.jsonl", os.listdir(own))
        self.assertIn("new.jsonl", os.listdir(own))
        self.answer(self.one(["Apple"]))
        self.end(p, 0)


@unittest.skipUnless(shutil.which("tmux"), "tmux required")
class NeedsYou(AgentAsk):
    """The tab's own state, on a private tmux server."""
    for _n in [n for n in dir(AgentAsk) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    RUNNING = "running|run|it's `on`; $x \u00e9||"
    SHOWN = "#{@agent_state}|#{@agent_detail_kind}|#{@agent_detail}|#{@agent_ask_from}|#{@agent_ask_bg}"

    def setUp(self):
        super().setUp()
        self.server = "agentask-test-%d" % os.getpid()
        self.tm("new-session", "-d", "-x", "80", "-y", "24", "sleep 600")
        self.addCleanup(self.tm, "kill-server")
        pane, self.win = self.tm("display-message", "-p", "#{pane_id} #{window_id}").split()
        lib = os.path.join(self.tmp.name, "real.sh")
        with open(lib, "w") as f:
            f.write(REAL_LIB)
        self.env.update(AGENT_SPAWN_SELF_LIB=lib, FAKE_SERVER=self.server, FAKE_PANE=pane, FAKE_WIN=self.win)
        self.set(state="running", since="100 running", detail_kind="run", detail="it's `on`; $x \u00e9")
        self.set(turn_origin="user t1 -", turn_start="100", turn_end="90 t0 loud", turn_result="t0 loud")

    def tm(self, *args):
        env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        r = subprocess.run(["tmux", "-u", "-L", self.server, "-f", "/dev/null"] + list(args), env=env, capture_output=True,
                           text=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.rstrip("\n")

    def set(self, **options):
        for k, v in options.items():
            self.tm("set-option", "-w", "-t", self.win, "@agent_" + k, v)

    def get(self, name):
        return self.tm("display-message", "-p", "-t", self.win, "#{@agent_%s}" % name)

    def until(self, ok):
        end = time.time() + 10
        while not ok():
            self.assertLess(time.time(), end)
            time.sleep(0.05)

    def ended_by_a_stop(self, result, end=None, **more):
        """The turn stops on the open ask: the state stands. Then the question times out."""
        p, _ = self.start(ASK + ["--timeout", "3"])
        self.shows("needs-input|ask|Which snack?|main|1")
        self.set(turn_end="%d t1 %s" % (end or time.time(), result.split(" ")[0]), turn_result="t1 " + result, **more)
        self.end(p, 3)

    def shows(self, want):
        end = time.time() + 10
        while time.time() < end:
            got = self.tm("display-message", "-p", "-t", self.win, self.SHOWN)
            if got == want:
                return
            time.sleep(0.05)
        self.assertEqual(got, want)

    def test_raised_while_it_waits_and_taken_back_however_it_ends(self):
        nasty = "Which 'one'; $HOME `x` {a} \\ \"q\" #(id) 50%?"
        ask = ["--question", nasty, "--option", "A", "--option", "B", "--header", "Pick"]
        shown = "needs-input|ask|Pick: Which 'one'; $HOME `x` {a} \\ q (id) 50?|main|1"
        for how, code in (("answer", 0), ("timeout", 3), ("withdrawn", 4), (signal.SIGTERM, 4), (signal.SIGINT, 4),
                          (signal.SIGKILL, -9)):
            with self.subTest(how=how):
                p, _ = self.start(ask + (["--timeout", "4"] if how == "timeout" else []))
                self.shows(shown)
                self.assertRegex(self.get("since"), r"^\d+ needs-input$")
                if how == "answer":
                    self.answer({"answers": [{"question": nasty, "labels": ["B"]}]})
                elif how == "withdrawn":
                    os.rename(self.dir, os.path.join(self.tmp.name, "gone"))
                elif how != "timeout":
                    p.send_signal(how)
                    if how != signal.SIGKILL:
                        p.send_signal(how)  # impatient
                p.communicate(timeout=10)
                self.assertEqual(p.returncode, code)
                self.shows(self.RUNNING)
                self.assertRegex(self.get("since"), r"^\d+ running$")
                self.until(lambda: "@agent_ask" not in self.tm("show-options", "-w", "-t", self.win))
                self.assertEqual(self.spool(), [])

    def test_a_long_question_is_cut(self):
        p, _ = self.start(["--question", "x" * 200, "--option", "A", "--option", "B"])
        self.shows("needs-input|ask|" + "x" * 79 + "\u2026|main|1")
        p.terminate()
        self.end(p, 4)

    def test_what_replaced_it_is_left_alone(self):
        p, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        self.set(detail_kind="perm", detail="Bash ls")  # a gate landed on it
        self.tm("set-option", "-uw", "-t", self.win, "@agent_ask_bg")
        self.answer(self.one(["Apple"]))
        self.end(p, 0)
        self.shows("needs-input|perm|Bash ls|main|")

    def test_a_tab_that_needs_him_already_is_raised_afterwards(self):
        self.set(state="needs-input", since="100 needs-input", detail_kind="perm", detail="Bash ls")
        p, _ = self.start(ASK)
        time.sleep(1)
        self.shows("needs-input|perm|Bash ls||")
        self.set(state="running", since="200 running")
        self.shows("needs-input|ask|Which snack?|main|1")
        self.answer(self.one(["Apple"]))
        self.end(p, 0)
        self.shows("running|perm|Bash ls||")

    def test_a_turn_that_ended_on_it(self):
        now = int(time.time())
        self.ended_by_a_stop("loud", end=now + 1)
        self.shows("done|done|turn finished||")
        self.assertEqual(self.get("since"), "%d done" % (now + 1))

    def test_a_turn_that_ended_and_was_seen(self):
        self.ended_by_a_stop("loud", seen_at=str(int(time.time()) + 60))
        self.shows("idle|done|turn finished||")

    def test_a_turn_paused_on_it(self):
        self.ended_by_a_stop("paused", paused="123")
        self.shows(self.RUNNING.replace("running", "paused", 1))

    def test_a_turn_paused_on_it_and_resumed(self):
        self.ended_by_a_stop("paused")
        self.shows(self.RUNNING.replace("running", "idle", 1))

    def test_a_quiet_turn_goes_back_to_what_was_there(self):
        self.set(turn_origin="agent t1 bob", prior_state="done", prior_since="50 done", prior_detail_kind="done",
                 prior_detail="all 'green'")
        self.ended_by_a_stop("quiet needs-input")
        self.shows("done|done|all 'green'||")
        self.assertEqual(self.get("since"), "50 done")

    def test_a_quiet_turn_with_nothing_before_it_is_not_loud(self):
        self.set(turn_origin="agent t1 bob")
        self.ended_by_a_stop("quiet needs-input")
        self.shows(self.RUNNING.replace("running", "idle", 1))

    def test_a_stop_held_for_background_work_is_running(self):
        self.ended_by_a_stop("loud", bg_owner="user", held_detail="done\tit's out, {b}; more")
        self.shows("running|done|it's out, {b}; more||")
        self.assertEqual(self.get("held_detail"), "")

    def test_a_turn_a_peer_started_over_it_is_running(self):
        p, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        self.set(turn_end="%d t1 loud" % time.time(), turn_result="t1 loud", turn_origin="agent t2 bob")
        self.answer(self.one(["Apple"]))
        self.end(p, 0)
        self.shows(self.RUNNING)

    def test_a_done_tab_gets_its_own_stamp_and_detail_back(self):
        for seen, state in ((None, "done"), (str(int(time.time()) + 60), "idle")):
            self.set(state="done", since="70 done", detail_kind="done", detail="shipped")
            p, _ = self.start(ASK)
            self.shows("needs-input|ask|Which snack?|main|1")
            if seen:
                self.set(seen_at=seen)
            self.answer(self.one(["Apple"]))
            self.end(p, 0)
            self.shows(state + "|done|shipped||")
            self.assertEqual(self.get("since"), "70 done")

    def test_two_at_once_take_turns(self):
        first, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        one = self.get("ask_id")
        env = dict(self.env, XDG_STATE_HOME=self.state + "2")
        second = subprocess.Popen([sys.executable, BIN, "--question", "Second?", "--option", "A", "--option", "B"],
                                  env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.addCleanup(lambda: second.poll() is None and second.kill())
        time.sleep(2.5)
        self.assertEqual(self.get("ask_id"), one)
        self.answer(self.one(["Apple"]))
        self.end(first, 0)
        self.shows("needs-input|ask|Second?|main|1")
        self.assertNotEqual(self.get("ask_id"), one)
        second.terminate()
        second.communicate(timeout=10)
        self.shows(self.RUNNING)

    def test_another_ask_of_the_same_second_is_not_its_own(self):
        p, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        self.set(ask_id="f" * 16, detail="Another?")  # the same stamp, kind and state
        self.answer(self.one(["Apple"]))
        self.end(p, 0)
        self.shows("needs-input|ask|Another?|main|1")
        self.assertEqual(self.get("ask_id"), "f" * 16)

    def test_typing_to_the_agent_ends_it(self):
        p, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        # What the indicator's running arm writes for his prompt.
        self.tm("set-option", "-uw", "-t", self.win, "@agent_ask_bg", ";",
                "set-option", "-uw", "-t", self.win, "@agent_ask_from")
        self.set(turn_start=str(int(time.time())), detail_kind="run", detail="use pears", since="300 running",
                 state="running")
        t0 = time.time()
        _, err = self.end(p, 4)
        self.assertLess(time.time() - t0, 5)
        self.assertIn("he typed to you instead", err)
        self.shows("running|run|use pears||")
        self.assertEqual((self.get("since"), self.get("ask_id")), ("300 running", ""))

    def test_a_gate_that_came_and_went_brings_it_back(self):
        p, _ = self.start(ASK)
        self.shows("needs-input|ask|Which snack?|main|1")
        self.tm("set-option", "-uw", "-t", self.win, "@agent_ask_bg")
        self.set(detail_kind="perm", detail="Bash ls")
        time.sleep(2.5)
        self.assertIsNone(p.poll())
        self.set(state="running", since="300 running")
        self.shows("needs-input|ask|Which snack?|main|1")
        self.answer(self.one(["Apple"]))
        self.end(p, 0)


if __name__ == "__main__":
    unittest.main()
