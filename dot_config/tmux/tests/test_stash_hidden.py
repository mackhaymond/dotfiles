"""stash.sh / closed-tabs.sh / snooze.sh: the 2026-12-04 snooze incidents.

1. A window of a HIDDEN session (agents, tasks, scratch, a session flagged
   @space_hidden, a tmux-pty-mcp ptymcp-* one) is no tab: park, snooze,
   `check --snooze` (the prefix Z menu) and `closed-tabs.sh close --pin`
   refuse it with a reason, and nothing moves.
2. A wake puts a window back into the session it came from — whichever
   session a client is looking at, and a hidden origin too — and falls back
   (logged) only when that session is gone.
3. An agent tab's refusal is its agent-status `safe_to_close` verdict, and the
   verdict's own reason is the refusal, in the log and in the toast (so it
   names the rule that refused): still working, needs you, paused,
   rate-limited, Claude's caffeinate (--deep); stash's own transcript input
   says so too; no answer from agent-status refuses an agent tab but not a
   shell; a finished turn's cua tail no longer refuses. `check --snooze`
   refusals are logged too.

Same harness as test_stash_freeze.py: a private `-L` tmux started with
`-f /dev/null`, HOME/TMPDIR/XDG_STATE_HOME/STASH_LOG in a temp dir, everything
killed and removed in cleanup.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import unittest

from test_stash_freeze import Base, SEP, STASH, TMUX
from test_stash_snooze import PIN_STUB

HERE = Path(__file__).resolve().parents[1]
CLOSED_TABS = HERE / "scripts" / "executable_closed-tabs.sh"
SNOOZE = HERE / "scripts" / "executable_snooze.sh"


class Hidden(Base):
    def setUp(self):
        super().setUp()
        self.stub.write_text(PIN_STUB)
        snooze = Path(self.tmp, "snooze.sh")
        snooze.write_text("#!/bin/bash\n:\n")
        self.env["SNOOZE_SH"] = str(snooze)
        self.when = str(int(time.time()) + 3600)

    def fake(self, name):
        f = Path(self.tmp, "bin", name)
        f.parent.mkdir(exist_ok=True)
        shutil.copy("/bin/sleep", f)
        return f

    def hidden_window(self, session):
        """A window of <session>, which has a spare one too (so no refusal
        is about emptying it)."""
        if session not in self.t("list-sessions", "-F", "#{session_name}").split():
            self.t("new-session", "-d", "-s", session, "-c", self.tmp)
        return self.new_window(session)

    def check(self, *args):
        r = subprocess.run(["bash", str(STASH), "check", *args], env=self.script_env(),
                           capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout

    def stash_path(self):
        return STASH

    # -- 1. hidden sessions are refused --------------------------------------
    def test_snooze_and_park_of_a_hidden_sessions_window_are_refused(self):
        self.keep_one()
        for sess, flag in (("agents", None), ("ptymcp-ab12", None), ("side", "@space_hidden")):
            with self.subTest(session=sess):
                w = self.hidden_window(sess)
                if flag:
                    self.t("set", "-t", f"={sess}:", flag, "1")
                job = self.run_job(self.pane(w), "sleep 1000")
                self.assertEqual(self.script("snooze", self.when, w), "")         # nothing got an alarm
                self.script("stash", w)
                self.script("stash-many", w)
                self.assertEqual(self.session_of(w), sess)                         # nothing moved
                self.assertFalse(self.state(job).startswith("T"))                   # nor froze
                for o in ("@stash_wake", "@stash_origin", "@stash_ts"):
                    self.assertEqual(self.opt(w, o), "", o)
                self.assertIn(f"refused to hide {w} — it is in the hidden session {sess}, not a tab", self.log())
                rc, out = self.check("--snooze", w)
                self.assertEqual((rc, out.strip()),
                                 (3, f"it's in the hidden session {sess}, not a tab — not snoozing it"))
        self.assertNotIn("stash", self.t("list-sessions", "-F", "#{session_name}").split())

    def test_a_hidden_agent_tab_is_never_closed_into_a_pin(self):
        # The pin path (one-pane agent tab) is refused before any close.
        self.mode.write_text("pin")
        w = self.hidden_window("agents")
        self.run_job(self.pane(w), f"'{self.fake('codex')}' 1000")
        self.assertEqual(self.script("snooze", self.when, w), "")
        self.assertEqual(self.session_of(w), "agents")
        self.assertFalse(self.calls.exists())

    def test_snooze_sh_apply_refuses_a_hidden_window_and_logs_it(self):
        self.keep_one()
        w = self.hidden_window("agents")
        env = dict(self.script_env(), STASH_SH=str(self.stash_path()), CLOSED_TABS_SH=str(self.stub),
                   NOTIFY_SH=os.path.join(self.tmp, "no-notify"))
        r = subprocess.run(["bash", str(SNOOZE), "apply", self.when, f"w:{w}"], env=env,
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.session_of(w), "agents")
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        slog = Path(self.env["XDG_STATE_HOME"], "tmux-snooze", "log").read_text()
        self.assertIn(f"apply: stash.sh snooze took nothing of {w}", slog)
        self.assertIn(f"refused to hide {w} — it is in the hidden session agents", self.log())

    def test_closed_tabs_close_pin_refuses_a_hidden_sessions_pane(self):
        w = self.hidden_window("agents")
        p = self.pane(w)
        env = dict(self.script_env(), XDG_STATE_HOME=self.env["XDG_STATE_HOME"])
        r = subprocess.run(["bash", str(CLOSED_TABS), "close", "--pin", p], env=env,
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("not stashed — it's in the hidden session agents, not a tab", r.stderr)
        self.assertEqual(self.session_of(w), "agents")                         # pane untouched

    # -- 2. a wake goes back where it came from --------------------------------
    def attach(self, session):
        """A control-mode client looking at <session>, for the whole test."""
        c = subprocess.Popen([TMUX, "-L", self.sock, "-f", "/dev/null", "-C", "attach", "-t", f"={session}"],
                             env=self.env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: (c.kill(), c.wait()))
        self.wait_for(lambda: self.t("display", "-p", "-t", f"={session}:", "#{session_attached}") != "0",
                      "client did not attach")
        return c

    def test_a_snoozed_tab_wakes_into_its_own_session_not_the_clients(self):
        self.keep_one()
        self.t("new-session", "-d", "-s", "work", "-c", self.tmp)
        self.new_window("work")
        w = self.new_window("work")
        self.script("snooze", self.when, w)
        self.assertEqual(self.session_of(w), "stash")
        self.attach("main")                                       # the client is in main
        out = self.script("wake", w)
        self.assertTrue(out.endswith("\twork\n"), out)
        self.assertEqual(self.session_of(w), "work")
        self.assertEqual(self.t("display", "-p", "-t", "=work:", "#{session_attached}"), "0")  # no client moved
        self.assertNotIn("falling back", self.log())

    def test_a_window_parked_out_of_a_hidden_session_wakes_back_into_it(self):
        # Parks from a hidden session are refused now; one parked before
        # (incident: @27 out of `agents`) goes back there, not onto main.
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.t("new-session", "-d", "-s", "agents", "-c", self.tmp)
        self.t("set", "-w", "-t", w, "@stash_origin", "agents")
        self.attach("main")
        self.script("wake", w)
        self.assertEqual(self.session_of(w), "agents")

    def test_a_gone_hidden_origin_falls_back_logged_and_is_never_revived(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.t("set", "-w", "-t", w, "@stash_origin", "ptymcp-gone")
        self.t("set", "-w", "-t", w, "@stash_origin_dir", self.tmp)
        self.script("wake", w)
        self.assertEqual(self.session_of(w), "main")
        self.assertNotIn("ptymcp-gone", self.t("list-sessions", "-F", "#{session_name}").split())
        self.assertIn("wake: origin ptymcp-gone is gone or closing — falling back to main", self.log())

    # -- 3. every refusal is the verdict's reason ------------------------------
    def refuse_with(self, w, p, prelude, verb='do_stash_many "$W"', env=None):
        """Run <verb> with <prelude>'s stubs; the toasts, one per line."""
        toasts = Path(self.tmp, "toasts")
        toasts.unlink(missing_ok=True)
        self.source(f"""
W='{w}'
notify_user() {{ printf '%s\\n' "$*" >> '{toasts}'; }}
pid_in_window() {{ return 0; }}
has_unsent_input() {{ return 1; }}
{prelude}
{verb}
""", env=env)
        return toasts.read_text() if toasts.exists() else ""

    def claude_tab(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        self.run_job(p, f"'{self.fake('claude')}' 1000")
        return w, p

    def sessions(self, w, p, pid=123, sid="sid", status="idle"):
        return (f"live_sessions() {{ printf '%s{SEP}%s{SEP}%s{SEP}%s{SEP}%s{SEP}%s\\n' "
                f"{pid} {sid} {status} '{w}' '{p}' /tmp; }}")

    def set_opts(self, w, opts):
        for o in ("@agent_state", "@agent_kind", "@agent_workflow", "@agent_cua", "@agent_limit",
                  "@agent_paused", "@agent_turn_end", "@agent_turn_origin"):
            self.t("set", "-uw", "-t", w, o)
        for o, v in opts.items():
            self.t("set", "-w", "-t", w, o, v)

    def test_each_refusal_is_the_verdicts_reason_logged_and_toasted(self):
        w, p = self.claude_tab()
        resets = str(int(time.time()) + 3600)
        cases = [
            ("turn running", {"@agent_state": "running"}, "still working: turn running"),
            ("own work", {"@agent_state": "idle", "@agent_workflow": "1"}, "still working: own background work out"),
            # The 2026-12-05 changes: an open ask, a pause, a rate limit.
            ("ask", {"@agent_state": "needs-input"}, "needs you"),
            ("paused", {"@agent_state": "paused"}, "paused: prefix P resumes it"),
            ("done + pause flag", {"@agent_state": "done", "@agent_paused": "100"}, "paused: prefix P resumes it"),
            ("limited", {"@agent_state": "paused", "@agent_limit": f"{resets} seven_day 100"},
             "rate-limited: auto-resume pending"),
        ]
        for name, opts, why in cases:
            with self.subTest(reason=name):
                self.set_opts(w, opts)
                before = len(self.log())
                toast = self.refuse_with(w, p, self.sessions(w, p))
                logged = self.log()[before:]
                self.assertIn(f"refused to hide {w} — {why}", logged)
                self.assertIn(f"stash: {why} — not parking it", toast)
                self.assertEqual(self.session_of(w), "main")

    def test_claudes_caffeinate_refuses_through_the_deep_verdict(self):
        w, p = self.claude_tab()
        # A process with a `caffeinate` child, as claude holds one per turn,
        # registered as this tab's claude (the session file agent-status joins).
        caf = self.fake("caffeinate")
        holder = subprocess.Popen(["bash", "-c", f"'{caf}' 1000 & wait"])
        self.pids.append(holder.pid)
        self.addCleanup(lambda: (holder.kill(), holder.wait()))
        self.wait_for(lambda: subprocess.run(["pgrep", "-P", str(holder.pid)], capture_output=True).stdout.strip(),
                      "no caffeinate child")
        sdir = Path(self.env["AGENT_STATUS_CLAUDE_SESSIONS"])
        sdir.mkdir(parents=True, exist_ok=True)
        (sdir / f"{holder.pid}.json").write_text(json.dumps({
            "pid": holder.pid, "sessionId": "sid", "tmux": f"main:{w}.{p}", "status": "idle",
            "updatedAt": int(time.time() * 1000), "statusUpdatedAt": int(time.time() * 1000)}))
        self.set_opts(w, {"@agent_state": "done", "@agent_kind": "claude"})
        toast = self.refuse_with(w, p, self.sessions(w, p, holder.pid))
        self.assertIn(f"refused to hide {w} — Claude holds caffeinate", self.log())
        self.assertIn("stash: Claude holds caffeinate — not parking it", toast)
        self.assertEqual(self.session_of(w), "main")

    def test_the_transcript_refuses_a_tab_with_no_agent_record(self):
        w, p = self.claude_tab()
        tr = Path(self.tmp, ".claude/projects/p/sid-t.jsonl")
        tr.parent.mkdir(parents=True, exist_ok=True)
        tr.write_text("{}\n")
        toast = self.refuse_with(w, p, self.sessions(w, p, sid="sid-t"))
        self.assertRegex(self.log(), rf"refused to hide {w} — its transcript was written [0-9]+s ago")
        self.assertRegex(toast, r"stash: its transcript was written [0-9]+s ago — not parking it")

    def test_claude_says_busy_refuses_a_tab_with_no_agent_record(self):
        # The watcher is dead or never tagged the tab: no record, so the
        # verdict sees no turn and no background work. Claude's own sessions
        # file saying busy (a turn, or its workflow or subagent, which die with
        # the kill) refuses, in the classify and in the re-check before the kill.
        w, p = self.claude_tab()
        busy = self.sessions(w, p, status="busy")
        toast = self.refuse_with(w, p, busy)
        self.assertIn(f"refused to hide {w} — still working: Claude says busy", self.log())
        self.assertIn("stash: still working: Claude says busy — not parking it", toast)
        self.assertEqual(self.session_of(w), "main")
        out = self.source(f"{busy}\nhas_unsent_input() {{ return 1; }}\n"
                          f"pin_recheck '{w}' '{p}' claude; printf '%s|%s' $? \"$RECHECK_WHY\"")
        self.assertEqual(out, "0|still working: Claude says busy")
        out = self.source(f"{self.sessions(w, p)}\nhas_unsent_input() {{ return 1; }}\n"
                          f"pin_recheck '{w}' '{p}' claude; printf '%s|%s' $? \"$RECHECK_WHY\"")
        self.assertEqual(out, "1|")                                     # idle: clear

    def test_a_stale_working_flag_on_a_tab_with_no_agent_still_parks(self):
        # A watcher that died with `running` frozen on a tab whose agent has
        # exited: its verdict still says working, but nothing is there to
        # refuse for, so it parks (and is frozen like any shell job).
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        job = self.run_job(p, "sleep 1000")
        self.set_opts(w, {"@agent_state": "running"})
        self.assertEqual(self.refuse_with(w, p, ""), "")
        self.assertEqual(self.session_of(w), "stash")
        self.assertNotIn(f"refused to hide {w}", self.log())
        self.assertTrue(self.state(job).startswith("T"))
        # A registered claude in that window (not its foreground job) keeps
        # the verdict's refusal.
        w2 = self.new_window()
        p2 = self.pane(w2)
        self.run_job(p2, "sleep 1000")
        self.set_opts(w2, {"@agent_state": "running"})
        toast = self.refuse_with(w2, p2, self.sessions(w2, p2))
        self.assertIn(f"refused to hide {w2} — still working: turn running", self.log())
        self.assertIn("stash: still working: turn running — not parking it", toast)
        self.assertEqual(self.session_of(w2), "main")

    def test_no_answer_from_agent_status_refuses_an_agent_tab_not_a_shell(self):
        w, p = self.claude_tab()
        shell = self.new_window()
        gone = {"AGENT_STATUS_BIN": os.path.join(self.tmp, "no-agent-status")}
        toast = self.refuse_with(w, p, self.sessions(w, p), env=gone)
        self.assertIn(f"refused to hide {w} — agent-status unavailable", self.log())
        self.assertIn("stash: agent-status unavailable — not parking it", toast)
        self.assertEqual(self.session_of(w), "main")
        out = self.source(f"pin_recheck '{w}' '{p}' codex; printf '%s|%s' $? \"$RECHECK_WHY\"", env=gone)
        self.assertEqual(out, "0|agent-status unavailable")
        self.refuse_with(shell, self.pane(shell), "", env=gone)
        self.assertEqual(self.session_of(shell), "stash")               # a shell needs no verdict

    def test_a_finished_turns_cua_tail_no_longer_refuses(self):
        w, p = self.claude_tab()
        rc = Path(self.tmp, "dry-rc")
        dry = f'STASH_DRY=1; do_stash_many "$W" >/dev/null; printf %s "$DRY_RC" > \'{rc}\''
        for state in ("done", "idle"):
            with self.subTest(state=state):
                self.set_opts(w, {"@agent_state": state, "@agent_cua": "1"})
                self.assertEqual(self.refuse_with(w, p, self.sessions(w, p), verb=dry), "")
                self.assertEqual(rc.read_text(), "0")                  # `check`: it would go
        # Live (an open turn), it is still driving: refused.
        self.set_opts(w, {"@agent_state": "running", "@agent_cua": "1"})
        self.refuse_with(w, p, self.sessions(w, p))
        self.assertIn(f"refused to hide {w} — still working: turn running, driving an app", self.log())

    def test_the_pin_recheck_is_the_verdict_read_fresh(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        for state, want in (("running", "0|still working: turn running"), ("needs-input", "0|needs you"),
                            ("paused", "0|paused: prefix P resumes it"), ("done", "1|")):
            with self.subTest(state=state):
                self.t("set", "-w", "-t", w, "@agent_state", state)
                out = self.source(f"has_unsent_input() {{ return 1; }}\n"
                                  f"pin_recheck '{w}' '{p}' claude; printf '%s|%s' $? \"$RECHECK_WHY\"")
                self.assertEqual(out, want)

    def test_check_snooze_logs_its_refusal_and_plain_check_does_not(self):
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('ssh')}' 1000")
        rc, out = self.check(w)
        self.assertEqual(rc, 3)
        self.assertEqual(self.log(), "")                         # agent-refresh's poll: silent
        rc, out = self.check("--snooze", w)
        self.assertEqual((rc, out.strip()), (3, "ssh in the foreground — not snoozing it"))
        self.assertIn(f"check: refused to hide {w} — ssh in the foreground", self.log())
        self.assertEqual(self.session_of(w), "main")


if __name__ == "__main__":
    unittest.main()
