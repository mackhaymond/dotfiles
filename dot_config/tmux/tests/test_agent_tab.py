"""agent-tab (~/.local/bin): an agent settles, parks or snoozes its own tab
because Mack told it to. It only arms; a worker acts once the turn is over.

Live, on test_settle_keys' harness (a private server, the real settle.sh,
stash.sh, snooze.sh and closed-tabs.sh, the built agent-status). The caller's
window is the one $TMUX_PANE names, as in an agent's own shell.
"""
import os
import subprocess
import time
import unittest

import test_settle_keys as sk

BIN = sk.HERE.parents[1] / "dot_local" / "bin" / "executable_agent-tab"


class AgentTab(sk.Keys):
    for _n in [n for n in dir(sk.Keys) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    def setUp(self):
        super().setUp()
        # These tabs run `sleep`, no agent: an empty composer is stood in for.
        self.real_stash = str(sk.HERE / "scripts" / "executable_stash.sh")
        self.t("set-environment", "-g", "STASH_SH", self.stub(
            "stash", f'[ "$1" = composer ] && exit 0\nexec bash "{self.real_stash}" "$@"\n'))

    def run_tab(self, wid, *args, **env):
        e = {**self.env, **self.job_env, "TMUX": f"{self.path},0,0",
             "TMUX_PANE": self.t("display", "-p", "-t", wid, "#{pane_id}"),
             "AGENT_TAB_SCRIPTS": str(self.scripts), "AGENT_TAB_WAIT_IDLE": "4", **env}
        for k in ("CUA_AGENT_ID", "CODEX_THREAD_ID"):
            if k not in env:
                e.pop(k, None)
        return subprocess.run(["bash", str(BIN), *args], env=e, capture_output=True, text=True, timeout=30)

    @property
    def scripts(self):
        # The library is sourced by its installed name.
        d = os.path.join(self.base, "scripts")
        if not os.path.isdir(d):
            os.makedirs(d)
            for f in (sk.HERE / "scripts").iterdir():
                os.symlink(f, os.path.join(d, f.name.replace("executable_", "")))
        return d

    def mine(self, title="mine", state="running", **opts):
        return self.agent("main", state, title, **{"turn_origin": "user t1", **opts})

    def armed(self, wid):
        return self.t("display", "-p", "-t", wid, "#{@agent_self_tab}")

    def arm(self, wid, *args):
        r = self.run_tab(wid, *args, "--said", "settle yourself")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("armed: this tab will " + args[0], r.stdout)

    def end(self, wid, state="done"):
        # What a real Stop writes.
        self.t("set", "-w", "-t", wid, "@agent_turn_result", "t1 loud", ";",
               "set", "-w", "-t", wid, "@agent_turn_end", f"{int(time.time())} t1 loud", ";",
               "set", "-w", "-t", wid, "@agent_state", state)

    def test_an_interrupted_turn_does_not_settle(self):
        a = self.mine(turn_result="t0 loud")
        self.arm(a, "settle")
        # The watcher's un-stick after an Esc: idle, an end with no turn id.
        self.t("set", "-w", "-t", a, "@agent_turn_end", f"{int(time.time())} - loud", ";",
               "set", "-w", "-t", a, "@agent_state", "idle")
        self.wait(lambda: self.toasts()[-1:], ["didn't settle itself: the turn was stopped"], timeout=20)
        self.assertTrue(self.alive(a))

    def test_an_interrupted_wake_up_after_the_stop_does_not_settle(self):
        a = self.mine()
        self.arm(a, "settle")
        time.sleep(2)
        self.end(a, "running")                     # held: work still out
        self.t("set", "-w", "-t", a, "@agent_turn_origin", "user w1")
        time.sleep(1.5)
        self.t("set", "-w", "-t", a, "@agent_state", "idle")   # Esc in the woken turn
        self.wait(lambda: self.toasts()[-1:], ["didn't settle itself: the turn was stopped"], timeout=20)
        self.assertTrue(self.alive(a))

    def test_a_queued_prompts_turn_is_not_taken_for_a_stopped_one(self):
        # It runs under the last turn's `done`; Claude's session says busy.
        a = self.blocked_stop("queued")
        self.arm(a, "settle")
        time.sleep(6)
        self.assertNotEqual(self.armed(a), "", self.toasts())
        os.unlink(os.path.join(self.sessions, "blocked.json"))
        self.end(a)
        self.wait(lambda: self.alive(a), False, timeout=30)

    def test_no_agent_found_is_not_an_empty_composer(self):
        a = self.mine(state="done")
        env = {**self.env, "TMUX": f"{self.path},0,0"}
        run = lambda: subprocess.run(["bash", self.real_stash, "composer", a], env=env, capture_output=True, text=True)
        r = run()
        self.assertEqual((r.returncode, r.stdout), (3, "can't find the agent to read its composer\n"))
        self.t("set", "-w", "-t", a, "@agent_asleep", "1 claude s")
        self.assertEqual(run().returncode, 0)

    def test_unsent_text_holds_a_settle(self):
        stash = self.stub("no-composer", 'echo "unsent text in the agent\'s composer"; exit 3\n')
        self.t("set-environment", "-g", "STASH_SH", stash)
        a = self.mine()
        self.arm(a, "settle")
        self.end(a)
        self.wait(lambda: self.toasts()[-1:], ["couldn't settle itself: unsent text in the agent's composer"], timeout=30)
        self.assertTrue(self.alive(a))

    def test_a_prompt_sent_before_the_arm_does_not_drop_it(self):
        a = self.mine()
        sent = int(time.time()) - 5
        self.arm(a, "settle")
        self.t("set", "-w", "-t", a, "@thread_at", str(sent))   # a split turn's Stop
        self.end(a)
        self.wait(lambda: self.alive(a), False, timeout=30)

    def test_it_settles_only_once_the_turn_is_over_and_moves_nobody(self):
        a = self.mine()
        self.agent("main", "done", "returned one", since=100)      # ⌥W - would jump here
        watching = self.agent("proj", "idle", "where Mack is")
        self.go(watching)
        self.arm(a, "settle")
        time.sleep(3)
        self.assertTrue(self.alive(a))
        self.end(a)
        self.wait(lambda: self.alive(a), False, timeout=30)
        self.wait(lambda: [e["label"] for e in self.history()], ["mine"], timeout=10)
        self.assertEqual(self.on("#{window_id}"), watching)
        self.wait(lambda: "settled mine · ⌘Z undoes" in self.toasts(), True, timeout=10)

    def test_a_kept_tab_goes_when_told_to(self):
        a = self.mine(kept=int(time.time()))
        self.arm(a, "settle")
        self.end(a, "idle")
        self.wait(lambda: self.alive(a), False, timeout=30)

    def test_typing_or_cancel_drops_it(self):
        a, b = self.mine("a"), self.mine("b")
        for w in (a, b):
            self.arm(w, "settle")
        self.t("set", "-w", "-t", a, "@thread_at", str(int(time.time()) + 1))
        self.assertIn("cancelled", self.run_tab(b, "cancel").stdout)
        self.wait(lambda: self.armed(a), "", timeout=10)
        for w in (a, b):
            self.end(w, "idle")
        time.sleep(4)
        self.assertTrue(self.alive(a) and self.alive(b))

    def test_work_still_out_is_waited_for_then_said(self):
        a = self.mine(workflow=1)
        self.arm(a, "settle")
        self.end(a)
        self.wait(lambda: any(t.startswith("couldn't settle itself: ") for t in self.toasts()), True, timeout=30)
        self.assertTrue(self.alive(a))
        self.assertEqual(self.armed(a), "")

    def test_snooze_reads_the_time_first(self):
        a = self.mine()
        r = self.run_tab(a, "snooze", "gibberish", "--said", "snooze")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.armed(a), "")
        self.arm(a, "snooze", "2h")
        self.assertRegex(self.armed(a), r" snooze \d{10} -$")
        self.assertIn("armed: snooze", self.run_tab(a, "status").stdout)

    def test_refusals(self):
        now = int(time.time())
        cases = [(self.mine("peer", turn_origin="agent t1 bob"), {}, "not started by Mack"),
                 (self.mine("no origin", turn_origin=""), {}, "not started by Mack"),
                 (self.mine("pinned", pinned=now), {}, "pinned"),
                 (self.mine("child", parent=self.M1), {}, "its parent closes it"),
                 (self.mine("sub"), {"CUA_AGENT_ID": "a1"}, "subagent")]
        for wid, env, why in cases:
            with self.subTest(why=why):
                r = self.run_tab(wid, "settle", "--said", "x", **env)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn(why, r.stderr)
                self.assertEqual(self.armed(wid), "")
        self.assertEqual(self.run_tab(cases[0][0], "settle").returncode, 64)


if __name__ == "__main__":
    unittest.main()
