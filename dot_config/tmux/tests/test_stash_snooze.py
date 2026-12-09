"""stash.sh: snooze (2026-11-13) — `snooze`, `set-wake`, `wake`, the rows'
7th field, the sidecar's field 12, and the `snooze.sh reschedule` nudge.

Same harness as test_stash_freeze.py (a private `-L` tmux started with
`-f /dev/null`, HOME/TMPDIR/XDG_STATE_HOME in a temp dir, everything killed and
removed in cleanup); closed-tabs.sh and snooze.sh are stubs that record their
calls. The pin stub prints the new entry's id, as `close --pin` does.
"""
import json
from pathlib import Path
import time
import unittest

from test_stash_freeze import Base, SEP, STUB, TMUX, STASH as STASH_PATH

PIN_STUB = STUB.replace(
    'pin=""; [ "$1" = close ] && [ "$2" = --pin ] && { pin=1; set -- close "$3"; }',
    'pin=""; wake=""\n'
    'if [ "$1" = close ] && [ "$2" = --pin ]; then\n'
    '    pin=1\n'
    '    if [ "$3" = --wake ]; then wake="$4"; set -- close "$5"; else set -- close "$3"; fi\n'
    'fi').replace(
    'echo "$1${pin:+ --pin} $2 $where" >> "$calls"',
    'echo "$1${pin:+ --pin}${wake:+ --wake $wake} $2 $where" >> "$calls"').replace(
    'pin) tmux kill-pane -t "$2"; exit 0 ;;',
    'pin) tmux kill-pane -t "$2"; echo "1700000000-42"; exit 0 ;;')


class Snooze(Base):
    def setUp(self):
        super().setUp()
        self.stub.write_text(PIN_STUB)
        self.resched = Path(self.tmp, "resched-calls")
        snooze = Path(self.tmp, "snooze.sh")
        snooze.write_text(f'#!/bin/bash\necho "$*" >> "{self.resched}"\n')
        self.env["SNOOZE_SH"] = str(snooze)
        self.when = str(int(time.time()) + 3600)

    def rescheduled(self, n=1):
        self.wait_for(lambda: self.resched.exists() and self.resched.read_text().count("reschedule") >= n,
                      "snooze.sh reschedule was not run")

    def rows(self):
        return {r.split(SEP)[0]: r.split(SEP) for r in self.script("rows").splitlines()}

    def fake(self, name):
        f = Path(self.tmp, "bin", name)
        f.parent.mkdir(exist_ok=True)
        import shutil
        shutil.copy("/bin/sleep", f)
        return f

    # -- snooze ------------------------------------------------------------
    def test_a_tab_is_parked_frozen_and_gets_its_alarm(self):
        self.keep_one()
        w = self.new_window()
        job = self.run_job(self.pane(w), "sleep 1000")
        out = self.script("snooze", self.when, w)
        self.assertEqual(out, f"w:{w}\n")
        self.assertEqual(self.session_of(w), "stash")
        self.assertTrue(self.state(job).startswith("T"))
        self.assertEqual(self.opt(w, "@stash_wake"), self.when)
        row = self.rows()[w]
        self.assertEqual(len(row), 7)
        self.assertEqual((row[4], row[6]), ("frozen", self.when))
        self.rescheduled()

    def test_a_one_pane_agent_is_pinned_with_the_wake(self):
        self.mode.write_text("pin")
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        self.run_job(p, f"'{self.fake('codex')}' 1000")
        out = self.script("snooze", self.when, w)
        self.assertEqual(out, "p:1700000000-42\n")
        self.assertEqual(self.calls.read_text().split()[:5], ["close", "--pin", "--wake", self.when, p])
        self.assertEqual(self.session_of(w), "")

    def test_a_refusal_snoozes_nothing_and_says_what_stash_says(self):
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('ssh')}' 1000")
        self.assertEqual(self.script("snooze", self.when, w), "")
        self.assertEqual(self.session_of(w), "main")
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        self.assertIn("ssh in the foreground", self.log())
        time.sleep(0.3)
        self.assertFalse(self.resched.exists())

    def test_a_plain_stash_has_no_alarm_and_prints_nothing(self):
        self.keep_one()
        w = self.new_window()
        self.t("set", "-w", "-t", w, "@stash_wake", "123")      # stale, from nowhere
        self.assertEqual(self.script("stash", w), "")
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        self.assertEqual(self.rows()[w][6], "")

    def test_a_bad_wake_time_does_nothing(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", "soon", w)
        self.assertEqual(self.session_of(w), "main")

    # -- set-wake ----------------------------------------------------------
    def test_set_wake_sets_and_clears_only_parked_windows(self):
        self.keep_one()
        w = self.new_window()
        other = self.new_window()
        self.script("stash", w)
        self.script("set-wake", self.when, w, other)
        self.assertEqual(self.opt(w, "@stash_wake"), self.when)
        self.assertEqual(self.opt(other, "@stash_wake"), "")       # not parked: skipped
        self.rescheduled(1)
        self.script("set-wake", "", w)
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        self.assertEqual(self.session_of(w), "stash")              # still stashed
        self.rescheduled(2)

    # -- wake --------------------------------------------------------------
    def test_wake_brings_it_home_at_the_end_thawed_without_switching(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        self.t("rename-window", "-t", w, "devsrv")
        self.t("set", "-w", "-t", w, "automatic-rename", "off")
        job = self.run_job(p, "sleep 1000")
        self.script("snooze", self.when, w)
        self.new_window()                                          # another tab after it
        self.t("select-window", "-t", "main:1")
        active = self.t("display", "-p", "-t", "main:", "#{window_id}")
        out = self.script("wake", w)
        self.assertEqual(out, "devsrv\tmain\n")
        self.assertEqual(self.session_of(w), "main")
        last = self.t("list-windows", "-t", "main", "-F", "#{window_id}").split()[-1]
        self.assertEqual(last, w)                                  # end of the bar
        self.assertEqual(self.t("display", "-p", "-t", "main:", "#{window_id}"), active)
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        self.assertEqual(self.opt(w, "@stash_frozen"), "")
        self.wait_for(lambda: self.tpgid(p) == job and not self.state(job).startswith("T"), "not thawed")
        self.rescheduled(2)

    def test_wake_with_its_origin_gone_lands_in_main(self):
        self.keep_one()
        self.t("new-session", "-d", "-s", "work")
        self.t("new-window", "-d", "-t", "work:")
        w = self.t("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_id}")
        self.script("snooze", self.when, w)
        self.t("kill-session", "-t", "=work")
        out = self.script("wake", w)
        self.assertTrue(out.endswith("\tmain\n"), out)
        self.assertEqual(self.session_of(w), "main")

    def test_wake_never_falls_back_into_a_hidden_session(self):
        # A hidden session is never a FALLBACK (origin gone): main is. One
        # that IS the origin and still there gets its window back
        # (test_stash_hidden.py, 2026-12-04).
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.t("new-session", "-d", "-s", "agents")
        self.t("set", "-w", "-t", w, "@stash_origin", "gone-space")
        self.t("set", "-uw", "-t", w, "@stash_origin_dir")          # nothing to revive it from
        self.script("wake", w)
        self.assertEqual(self.session_of(w), "main")

    # -- the back mark (@snooze_back) ----------------------------------------
    def test_wake_marks_it_back_and_a_park_or_hand_unpark_does_not(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        before = int(time.time())
        self.script("wake", w)
        self.assertEqual(self.session_of(w), "main")
        back = self.opt(w, "@snooze_back")
        self.assertRegex(back, r"^\d+$")
        self.assertGreaterEqual(int(back), before)
        # Snoozed again: the mark goes with the park, so it never rides back
        # out stale; unparked by hand, it gets none.
        self.script("snooze", self.when, w)
        self.assertEqual(self.session_of(w), "stash")
        self.assertEqual(self.opt(w, "@snooze_back"), "")
        self.script("unstash-many", w)
        self.assertEqual(self.session_of(w), "main")
        self.assertEqual(self.opt(w, "@snooze_back"), "")
        # A plain park drops it too.
        self.t("set", "-w", "-t", w, "@snooze_back", "123")
        self.script("stash", w)
        self.assertEqual(self.opt(w, "@snooze_back"), "")

    def test_a_family_woken_together_is_marked_at_its_root_only(self):
        # A parent and its subagents under one alarm: only the root gets the
        # mark (nobody lands on a kid, so its mark would never clear). A kid
        # woken without its parent is its own root; an orphan's link is none.
        self.keep_one()
        p, k, k2, orphan = (self.new_window() for _ in range(4))
        for w in (p, k, k2, orphan):
            self.script("snooze", self.when, w)
        self.t("set", "-w", "-t", k, "@agent_child", p)           # the derived link
        self.t("set", "-w", "-t", k2, "@agent_parent", k)         # raw link only, under k
        self.t("set", "-w", "-t", orphan, "@agent_parent", p)
        self.t("set", "-w", "-t", orphan, "@agent_kid_orphan", "1")
        self.script("wake", p, k, k2, orphan)
        marked = {w: bool(self.opt(w, "@snooze_back")) for w in (p, k, k2, orphan)}
        self.assertEqual(marked, {p: True, k: False, k2: False, orphan: True})
        # Alone, a kid is the root of what woke.
        self.script("snooze", self.when, k)
        self.script("wake", k)
        self.assertRegex(self.opt(k, "@snooze_back"), r"^\d+$")

    def test_a_wake_into_a_watched_space_stays_marked_until_landed_on(self):
        # The real clear hooks (tmux.conf.tmpl's [60] pair) on this private
        # server, and a client looking at main: the wake lands with -d at the
        # end of the bar, so nothing clears it until the client goes there.
        from test_snooze import attach_client, back_hooks_conf
        conf = Path(self.tmp, "back.conf")
        conf.write_text(back_hooks_conf())
        self.t("source-file", str(conf))
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        client = attach_client([TMUX, "-L", self.sock, "-f", "/dev/null"], self.env, "main", self)
        looking = self.t("display", "-p", "-t", "main:", "#{window_id}")
        self.script("wake", w)
        time.sleep(0.3)
        self.assertNotEqual(self.t("display", "-p", "-c", client, "#{window_id}"), w)
        self.assertEqual(self.t("display", "-p", "-c", client, "#{window_id}"), looking)
        self.assertRegex(self.opt(w, "@snooze_back"), r"^\d+$")
        self.t("select-window", "-t", w)
        self.wait_for(lambda: self.opt(w, "@snooze_back") == "", "landing did not clear @snooze_back")

    def test_wake_skips_what_is_not_parked(self):
        self.keep_one()
        w = self.new_window()
        self.assertEqual(self.script("wake", w, "@999"), "")
        self.assertEqual(self.session_of(w), "main")

    # -- early unpark and discard ------------------------------------------
    def test_park_snooze_unpark_and_wake_drop_the_settle_verdict(self):
        """@agent_settle (the agent's SAFE TO SETTLE verdict, the sidebar
        shelf's SETTLE) is acted on by a park or snooze: gone with the park,
        and never back with the tab, by hand or by its alarm."""
        self.keep_one()
        w = self.new_window()
        for verb in (("stash",), ("snooze", self.when)):
            with self.subTest(verb=verb[0]):
                self.t("set", "-w", "-t", w, "@agent_settle", "park")
                self.script(*verb, w)
                self.assertEqual(self.session_of(w), "stash")
                self.assertEqual(self.opt(w, "@agent_settle"), "")
                # One set while parked (from before this change) never rides back.
                self.t("set", "-w", "-t", w, "@agent_settle", "settle")
                self.script("unstash-many", w)
                self.assertEqual(self.session_of(w), "main")
                self.assertEqual(self.opt(w, "@agent_settle"), "")
        self.script("snooze", self.when, w)
        self.t("set", "-w", "-t", w, "@agent_settle", "settle")
        self.script("wake", w)
        self.assertEqual(self.session_of(w), "main")
        self.assertEqual(self.opt(w, "@agent_settle"), "")

    def test_unstash_before_the_alarm_clears_it(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.rescheduled(1)
        self.script("unstash-many", w)
        self.assertEqual(self.session_of(w), "main")
        self.assertEqual(self.opt(w, "@stash_wake"), "")
        self.rescheduled(2)

    def fake_space_sh(self, mode="ok"):
        """SPACE_SH: `revive` makes the session (or fails / makes a hidden
        one), and is logged."""
        self.revives = Path(self.tmp, "revives")
        self.revives.unlink(missing_ok=True)
        sh = Path(self.tmp, "space.sh")
        sh.write_text(
            "#!/bin/bash\n"
            f'printf "%s\\n" "$*" >> "{self.revives}"\n'
            + ("exit 1\n" if mode == "fail" else "")
            + """sid=$(tmux new-session -d -s "$2" -c "$3" -P -F '#{session_id}') || exit 1\n"""
            + ('tmux set-option -t "$sid" @space_hidden 1\n' if mode == "hidden" else "")
            + 'echo "$sid"\n')
        self.env["SPACE_SH"] = str(sh)

    def parked_then_gone(self, verb=("snooze",), color="#89b4fa"):
        """A tab of `work` (at its own folder) parked, and `work` closed."""
        self.t("new-session", "-d", "-s", "work", "-c", str(self.work))
        if color:
            self.t("set", "-t", "work", "@space_color", color)
        self.new_window("work")                                    # never the last tab
        w = self.new_window("work")
        self.script(*verb, *([self.when] if verb == ("snooze",) else []), w)
        self.assertEqual(self.session_of(w), "stash")
        self.t("kill-session", "-t", "=work")
        return w

    def test_a_snoozed_window_unparked_by_hand_brings_its_space_back(self):
        for n, (cmd, color) in enumerate((("unstash-many", "#89b4fa"), ("unstash", ""))):
            with self.subTest(cmd):
                self.keep_one()
                w = self.parked_then_gone(color=color)
                self.fake_space_sh()
                self.script(cmd, w)
                self.assertEqual(self.revives.read_text(), f"revive work {self.work} {color}\n")
                self.assertEqual(self.session_of(w), "work")
                self.assertEqual(self.t("display", "-p", "-t", "=work:", "#{window_id}"), w)   # current there
                for o in ("@stash_wake", "@stash_origin", "@stash_origin_dir", "@stash_origin_color"):
                    self.assertEqual(self.opt(w, o), "", o)
                self.rescheduled(2 * (n + 1))
                self.t("kill-session", "-t", "=work")

    def test_a_snoozed_window_unparked_under_macos_bin_bash(self):
        import subprocess
        self.keep_one()
        w = self.parked_then_gone(color="")                        # an empty last field
        self.fake_space_sh()
        r = subprocess.run(["/bin/bash", str(STASH_PATH), "unstash-many", w], env=self.script_env(),
                           capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.revives.read_text(), f"revive work {self.work} \n")
        self.assertEqual(self.session_of(w), "work")

    def test_only_a_snoozed_window_is_revived_by_hand(self):
        self.keep_one()
        for name in ("plain stashed", "unsnoozed"):
            with self.subTest(name):
                w = self.parked_then_gone(("stash",) if name == "plain stashed" else ("snooze",))
                if name == "unsnoozed":
                    self.script("set-wake", "", w)
                self.fake_space_sh()
                self.script("unstash-many", w)
                self.assertFalse(self.revives.exists())
                self.assertEqual(self.session_of(w), "main")

    def test_a_hand_revive_that_cannot_work_lands_where_you_are(self):
        self.keep_one()
        for name, mode in (("fails", "fail"), ("hidden result", "hidden"), ("no folder", "ok"),
                           ("hidden origin", "ok"), ("the stash itself", "ok"), ("origin there", "ok")):
            with self.subTest(name):
                w = self.parked_then_gone()
                want = "main"
                if name == "no folder":
                    self.t("set", "-wu", "-t", w, "@stash_origin_dir")
                elif name == "hidden origin":
                    self.t("set", "-w", "-t", w, "@stash_origin", "agents")    # hidden, and gone
                elif name == "the stash itself":
                    self.t("set", "-w", "-t", w, "@stash_origin", "stash")
                elif name == "origin there":
                    self.t("new-session", "-d", "-s", "work", "-c", str(self.work))
                    want = "work"
                self.fake_space_sh(mode)
                self.script("unstash-many", w)
                self.assertEqual(self.session_of(w), want)
                self.assertEqual(self.opt(w, "@stash_wake"), "")
                self.assertEqual(self.revives.exists(), name in ("fails", "hidden result"))
                if name in ("hidden result", "origin there"):
                    self.t("kill-session", "-t", "=work")

    def test_no_hand_revive_while_a_restore_is_pending(self):
        self.keep_one()
        for pending, want in ((str(int(time.time()) - 60), "main"), ("done", "work"),
                              (str(int(time.time()) - 901), "work")):
            with self.subTest(pending=pending):
                w = self.parked_then_gone()
                self.fake_space_sh()
                self.t("set", "-g", "@space_restore_pending", pending)
                self.script("unstash-many", w)
                self.assertEqual(self.session_of(w), want)
                self.assertEqual(self.revives.exists(), want == "work")
                self.assertEqual(self.opt(w, "@stash_wake"), "")
                if want == "work":
                    self.t("kill-session", "-t", "=work")

    def test_a_space_being_closed_takes_no_tab(self):
        # @space_closing: its kill-session would take the tab, on no record.
        self.keep_one()
        for verb in ("wake", "unstash-many"):
            for park in (("snooze",), ("stash",)):
                with self.subTest(verb=verb, park=park):
                    w = self.parked_then_gone(park)
                    self.t("new-session", "-d", "-s", "work", "-c", str(self.work))
                    self.t("set", "-t", "work", "@space_closing", "1")
                    self.fake_space_sh()                      # `revive` fails: the name is taken
                    self.script(verb, w)
                    self.assertEqual(self.session_of(w), "main")
                    self.t("kill-session", "-t", "=work")

    def test_the_fallback_skips_a_space_being_closed(self):
        # "Where you are" is closing too: the next visible session, never it.
        self.keep_one()
        self.t("new-session", "-d", "-s", "other")
        self.fake_space_sh("fail")
        for verb in ("wake", "unstash-many"):
            with self.subTest(verb):
                w = self.parked_then_gone()
                self.t("set", "-t", "main", "@space_closing", "1")
                self.script(verb, w)
                self.assertEqual(self.session_of(w), "other")
                self.t("set", "-u", "-t", "main", "@space_closing")

    def test_nowhere_open_leaves_it_parked(self):
        self.keep_one()
        w = self.parked_then_gone()
        self.fake_space_sh("fail")
        self.t("set", "-t", "main", "@space_closing", "1")
        for verb in ("wake", "unstash-many"):
            with self.subTest(verb):
                self.script(verb, w)
                self.assertEqual(self.session_of(w), "stash")
                self.assertEqual(self.opt(w, "@stash_wake"), self.when)

    def test_kill_many_of_a_snoozed_window_reschedules(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.rescheduled(1)
        self.script("kill-many", w)
        self.assertEqual(self.session_of(w), "")
        self.rescheduled(2)

    # -- surviving a restart ------------------------------------------------
    def test_the_alarm_and_the_job_survive_a_restart(self):
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        job = self.run_job(p, "sleep 1000")
        self.script("snooze", self.when, w)
        self.script("publish")
        rows = [r.split(SEP) for r in (self.rdir / "stash-state.tsv").read_text().splitlines()]
        parked = [r for r in rows if r[0] == "stash"]
        self.assertEqual(len(parked[0]), 13)                       # 13: the origin's folder
        self.assertEqual(parked[0][11], self.when)
        self.assertEqual(json.loads(parked[0][10])[0]["cmd"], "sleep 1000")

        self.reap()
        self.wait_for(lambda: self.state(job) == "", "the frozen job outlived its server")
        self.start_server()
        self.keep_one()
        self.t("new-session", "-d", "-s", "stash", "-c", str(self.work))
        w2 = self.t("list-windows", "-t", "stash", "-F", "#{window_id}")
        self.wait_prompt(self.pane(w2))
        n = self.resched.read_text().count("reschedule")
        self.script("restore-state")
        self.assertEqual(self.opt(w2, "@stash_wake"), self.when, self.log())
        self.assertEqual(self.opt(w2, "@stash_cold"), "1")
        self.rescheduled(n + 1)
        self.script("wake", w2)
        p2 = self.pane(w2)
        self.wait_for(lambda: self.tpgid(p2) != self.pane_pid(p2), "the command was not re-run")
        new = self.tpgid(p2)
        self.pids.append(new)
        self.wait_for(lambda: self.argv_of(new) == "sleep 1000", "wrong command re-run")

    # -- check (round 2) ---------------------------------------------------
    def check(self, *args):
        import subprocess
        r = subprocess.run(["bash", str(STASH_PATH), "check", *args], env=self.script_env(),
                           capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout

    def test_check_says_yes_with_no_side_effect(self):
        self.keep_one()
        w = self.new_window()
        job = self.run_job(self.pane(w), "sleep 1000")
        self.assertEqual(self.check(w), (0, ""))
        self.assertEqual(self.session_of(w), "main")
        self.assertFalse(self.state(job).startswith("T"))
        self.assertEqual(self.opt(w, "@stash_frozen"), "")
        self.assertNotIn("stash", self.t("list-sessions", "-F", "#{session_name}").split())
        self.assertEqual(self.log(), "")

    def test_check_gives_the_refusal_and_3(self):
        self.keep_one()
        w = self.new_window()
        job = self.run_job(self.pane(w), f"'{self.fake('ssh')}' 1000")
        self.assertEqual(self.check(w), (3, "ssh in the foreground — not parking it\n"))
        self.assertNotIn("refused", self.log())                  # plain check: silent
        self.assertEqual(self.check("--snooze", w), (3, "ssh in the foreground — not snoozing it\n"))
        self.assertEqual(self.session_of(w), "main")
        self.assertFalse(self.state(job).startswith("T"))
        # The prefix Z menu's check logs its refusal, marked (2026-12-04).
        self.assertEqual(self.log().count("refused"), 1)
        self.assertIn(f"check: refused to hide {w} — ssh in the foreground", self.log())

    def test_check_covers_home_only_tab_and_already_parked(self):
        home = self.t("list-windows", "-t", "main", "-F", "#{window_id}").split()[0]
        self.t("set", "-w", "-t", home, "@space_home", "1")
        self.assertEqual(self.check(home), (3, "that's the space's home tab — it stays\n"))
        self.t("new-session", "-d", "-s", "solo")
        solo = self.t("list-windows", "-t", "solo", "-F", "#{window_id}")
        self.assertEqual(self.check(solo), (3, "that's the only tab in this session — not parking it\n"))
        self.keep_one()
        w = self.new_window()
        self.script("stash", w)
        self.assertEqual(self.check(w), (3, "already parked\n"))

    def test_check_runs_the_deep_guards(self):
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('claude')}' 1000")
        # A fake claude shows no composer: "a draft may be there" — refused.
        self.assertEqual(self.check(w), (3, "unsent text in the agent's composer — not parking it\n"))
        self.assertFalse(self.calls.exists())                     # never offered to close --pin

    def test_check_may_pass_a_draft_and_only_that(self):
        """STASH_CHECK_ALLOW_DRAFT (agent-refresh.sh carries the draft over):
        `check` passes the composer, nothing else, and no other verb does."""
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('claude')}' 1000")
        self.env["STASH_CHECK_ALLOW_DRAFT"] = "1"
        self.assertEqual(self.check(w), (0, ""))
        self.assertFalse(self.calls.exists())
        self.script("stash", w)
        self.assertEqual(self.session_of(w), "main")              # a park still refuses it
        w2 = self.new_window()
        self.run_job(self.pane(w2), f"'{self.fake('ssh')}' 1000")
        self.assertEqual(self.check(w2), (3, "ssh in the foreground — not parking it\n"))

    def test_a_snooze_refusal_says_not_snoozing(self):
        said = Path(self.tmp, "said")
        rec = Path(self.tmp, "notify-rec")
        rec.write_text(f'#!/bin/sh\necho "$*" >> "{said}"\n')
        rec.chmod(0o755)
        self.env["NOTIFY_SH"] = str(rec)
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('ssh')}' 1000")
        self.script("snooze", self.when, w)
        self.assertIn("snooze: ssh in the foreground — not snoozing it", said.read_text())
        self.script("stash", w)
        self.assertIn("stash: ssh in the foreground — not parking it", said.read_text().splitlines()[-1])

    # -- polish: check resolves a pin's session up front ---------------------
    def test_check_refuses_an_agent_close_pin_would_refuse_without_closing_it(self):
        import subprocess
        real = Path(STASH_PATH).with_name("executable_closed-tabs.sh")
        self.env["CLOSED_TABS_SH"] = str(real)
        self.keep_one()
        w = self.new_window()
        p = self.pane(w)
        job = self.run_job(p, f"'{self.fake('codex')}' 1000")
        # No harness lookup reachable here (HOME is a temp dir), so close
        # --pin's own lookup finds no agent: check says the same, first.
        rc, out = self.check("--snooze", w)
        self.assertEqual(rc, 3)
        self.assertTrue(out.endswith(" — not snoozing it\n"), out)
        why = out[:-len(" — not snoozing it\n")]
        self.assertEqual(self.session_of(w), "main")                # nothing closed
        self.assertTrue(self.state(job))
        r = subprocess.run(["bash", str(real), "close", "--pin", p], env=self.script_env(),
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 3)
        self.assertIn(f"closed-tabs: not stashed — {why}", r.stderr)  # the very same words
        self.assertEqual(self.session_of(w), "main")

    def test_check_with_an_agent_close_pin_would_take_is_a_yes(self):
        # The stub has no lookup functions: not second-guessed.
        self.keep_one()
        w = self.new_window()
        self.run_job(self.pane(w), f"'{self.fake('codex')}' 1000")
        self.assertEqual(self.check(w), (0, ""))
        self.assertEqual(self.session_of(w), "main")

    def test_logs_and_describes_stay_out_of_the_real_home(self):
        out = self.source('printf "%s|%s" "$LOGFILE" "${STASH_NO_DESCRIBE:-}"')
        self.assertEqual(out, f"{self.env['STASH_LOG']}|1")
        out = self.source('printf "%s" "$LOGFILE"', env={"STASH_LOG": ""})
        self.assertEqual(out, f"{self.tmp}/Library/Logs/tmux-stash.log")
        self.keep_one()
        w = self.new_window()
        self.script("stash", w)
        self.assertEqual(self.source(f"do_describe '{w}'; echo rc=$?"), "rc=0\n")
        self.assertEqual(self.opt(w, "@stash_desc"), "")

    def test_previews_follow_xdg_state_home(self):
        out = self.source('printf "%s" "$PREVIEW_DIR"')
        self.assertEqual(out, str(Path(self.env["XDG_STATE_HOME"], "tmux-stash", "previews")))

    def test_a_wake_only_row_keeps_fields_10_and_11_in_place(self):
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.script("publish")
        row = [r.split(SEP) for r in (self.rdir / "stash-state.tsv").read_text().splitlines()
               if r.startswith("stash" + SEP)][0]
        self.assertEqual(len(row), 13)                             # 13: the origin's folder
        self.assertEqual((row[10], row[11], row[12]), ("", self.when, self.tmp))
        self.assertTrue(row[9])                                    # icwd still there

    # -- the origin space survives a restart (fields 13, 14) -------------------
    def restart_into_stash(self):
        """A restart: a new server whose `stash` holds one shell where the
        parked window was (as resurrect brings it back); restore-state run."""
        self.reap()
        self.start_server()
        self.keep_one()
        self.t("new-session", "-d", "-s", "stash", "-c", str(self.work))
        w = self.t("list-windows", "-t", "stash", "-F", "#{window_id}")
        self.wait_prompt(self.pane(w))
        self.script("restore-state")
        return w

    def test_a_snooze_across_a_restart_still_brings_its_closed_space_back(self):
        space = Path(self.tmp, "proj dir")
        space.mkdir()
        self.t("new-session", "-d", "-s", "work", "-c", str(space))
        self.t("set", "-t", "work", "@space_color", "#89b4fa")
        self.new_window("work")                                   # a spare: never the last tab
        w = self.new_window("work")
        self.script("snooze", self.when, w)
        self.assertEqual((self.opt(w, "@stash_origin_dir"), self.opt(w, "@stash_origin_color")),
                         (str(space), "#89b4fa"))
        self.script("publish")
        sidecar = self.rdir / "stash-state.tsv"
        [row] = [r.split(SEP) for r in sidecar.read_text().splitlines() if r.startswith("stash" + SEP)]
        self.assertEqual((len(row), row[11], row[12], row[13]), (14, self.when, str(space), "#89b4fa"))

        w2 = self.restart_into_stash()
        self.assertEqual((self.opt(w2, "@stash_origin"), self.opt(w2, "@stash_wake")), ("work", self.when), self.log())
        self.assertEqual((self.opt(w2, "@stash_origin_dir"), self.opt(w2, "@stash_origin_color")),
                         (str(space), "#89b4fa"))
        # `work` did not come back with the restart: the wake makes it again
        # at its folder (spaces off on this bare server: a plain session).
        self.env["SPACE_SH"] = str(STASH_PATH.with_name("executable_space.sh"))
        out = self.script("wake", w2)
        self.assertTrue(out.endswith("\twork\n"), out)
        self.assertEqual(self.session_of(w2), "work")
        self.assertEqual(self.t("display", "-p", "-t", "=work:", "#{session_path}"), str(space))
        for o in ("@stash_origin", "@stash_origin_dir", "@stash_origin_color"):
            self.assertEqual(self.opt(w2, o), "", o)

    def test_a_twelve_field_row_still_restores(self):
        # A sidecar from before fields 13/14: everything it has comes back,
        # and the window simply has no recorded folder (a wake then lands in
        # main, as before).
        self.keep_one()
        w = self.new_window()
        self.script("snooze", self.when, w)
        self.script("publish")
        sidecar = self.rdir / "stash-state.tsv"
        rows = [r.split(SEP) for r in sidecar.read_text().splitlines()]
        sidecar.write_text("".join(SEP.join(r[:12]) + "\n" for r in rows))
        w2 = self.restart_into_stash()
        self.assertEqual((self.opt(w2, "@stash_origin"), self.opt(w2, "@stash_wake")), ("main", self.when), self.log())
        self.assertEqual(self.opt(w2, "@stash_origin_dir"), "")
        self.assertTrue(self.script("wake", w2).endswith("\tmain\n"))


if __name__ == "__main__":
    unittest.main()
