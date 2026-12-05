"""stash.sh / closed-tabs.sh / snooze.sh: the 2026-12-04 snooze incidents.

1. A window of a HIDDEN session (agents, tasks, scratch, a session flagged
   @space_hidden, a tmux-pty-mcp ptymcp-* one) is no tab: park, snooze,
   `check --snooze` (the prefix Z menu) and `closed-tabs.sh close --pin`
   refuse it with a reason, and nothing moves.
2. A wake puts a window back into the session it came from — whichever
   session a client is looking at, and a hidden origin too — and falls back
   (logged) only when that session is gone.
3. Every "still working" refusal names WHICH check refused, in the log and in
   the toast; `check --snooze` refusals are logged too.

Same harness as test_stash_freeze.py: a private `-L` tmux started with
`-f /dev/null`, HOME/TMPDIR/XDG_STATE_HOME/STASH_LOG in a temp dir, everything
killed and removed in cleanup.
"""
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

    # -- 3. every busy refusal says which check refused -------------------------
    def refuse_with(self, w, p, prelude, verb='do_stash_many "$W"'):
        """Run <verb> with <prelude>'s stubs; the toasts, one per line."""
        toasts = Path(self.tmp, "toasts")
        toasts.unlink(missing_ok=True)
        self.source(f"""
W='{w}'
notify_user() {{ printf '%s\\n' "$*" >> '{toasts}'; }}
pid_in_window() {{ return 0; }}
has_unsent_input() {{ return 1; }}
session_has_running_workflow() {{ return 1; }}
session_has_running_subagent() {{ return 1; }}
has_live_cua() {{ return 1; }}
{prelude}
{verb}
""")
        return toasts.read_text() if toasts.exists() else ""

    def test_each_busy_reason_is_logged_and_toasted(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        self.run_job(p, f"'{self.fake('claude')}' 1000")
        # A process with a `caffeinate` child, as claude holds one per turn.
        caf = self.fake("caffeinate")
        holder = subprocess.Popen(["bash", "-c", f"'{caf}' 1000 & wait"])
        self.pids.append(holder.pid)
        self.addCleanup(lambda: (holder.kill(), holder.wait()))
        self.wait_for(lambda: subprocess.run(["pgrep", "-P", str(holder.pid)], capture_output=True).stdout.strip(),
                      "no caffeinate child")
        # A transcript written just now.
        tr = Path(self.tmp, ".claude/projects/p/sid-t.jsonl")

        def sessions(pid, sid, status):
            return (f"live_sessions() {{ printf '%s{SEP}%s{SEP}%s{SEP}%s{SEP}%s{SEP}%s\\n' "
                    f"{pid} {sid} {status} '{w}' '{p}' /tmp; }}")

        cases = [
            ("Claude says busy", sessions(123, "sid", "busy"), "",
             "its turn is still running (Claude says busy)"),
            ("caffeinate", sessions(holder.pid, "sid", "idle"), "",
             "its turn is still running (Claude holds caffeinate)"),
            ("transcript", sessions(123, "sid-t", "idle"), "transcript",
             "its transcript was written"),
            ("tab running", sessions(123, "sid", "idle"), "@agent_state running",
             "its tab says running"),
            ("workflow flag", sessions(123, "sid", "idle"), "@agent_workflow 1",
             "its tab shows a workflow in flight"),
            ("cua flag", sessions(123, "sid", "idle"), "@agent_cua 1",
             "its tab shows it driving an app (cua)"),
        ]
        for name, stubs, setup, detail in cases:
            with self.subTest(reason=name):
                for o in ("@agent_state", "@agent_workflow", "@agent_cua"):
                    self.t("set", "-uw", "-t", w, o)
                tr.unlink(missing_ok=True)
                if setup == "transcript":
                    tr.parent.mkdir(parents=True, exist_ok=True)
                    tr.write_text("{}\n")
                elif setup:
                    self.t("set", "-w", "-t", w, *setup.split())
                before = len(self.log())
                toast = self.refuse_with(w, p, stubs)
                logged = self.log()[before:]
                self.assertIn(f"refused to hide {w} — that agent is still working: {detail}", logged)
                self.assertIn(f"stash: that agent is still working: {detail}", toast)
                self.assertIn("— not hiding it", toast)
                self.assertEqual(self.session_of(w), "main")

    def test_the_pin_recheck_names_claudes_busy_record(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        out = self.source(f"""
live_sessions() {{ printf '%s{SEP}%s{SEP}busy{SEP}%s{SEP}%s{SEP}/tmp\\n' 123 sid '{w}' '{p}'; }}
has_unsent_input() {{ return 1; }}
pin_recheck '{w}' '{p}' claude; printf '%s|%s' $? "$RECHECK_WHY"
""")
        self.assertEqual(out, "0|that agent is still working: its turn is still running (Claude says busy)")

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
