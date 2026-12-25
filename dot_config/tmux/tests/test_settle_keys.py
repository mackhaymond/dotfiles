"""The inbox keys (spaces.conf): ⌥W - settles this tab (scripts/settle.sh
settle: an agent agent-status calls safe_to_close, with no busy subagent
(family_busy), closes into the ⌘Z backlog through the REAL closed-tabs.sh,
then the client goes to the next returned agent), ⌥W . jumps
to the next returned agent (settle.sh next: agent-jump.sh list's `done` rows,
oldest first, through agent-jump.sh jump), and ⌥V flips the sidebar view
(scripts/sidebar-view.sh: @sidebar_view inbox <-> spaces, inbox at config
load, read trimmed and in any case);
the old scope cycle moved to ⌥⇧V (M-V).

Live, on test_spaces' harness: a PRIVATE `-L` server started with
`-f /dev/null` (its socket under a short private TMUX_TMPDIR, set below when
the caller did not), spaces.conf sourced with @spaces on, one client attached
from a pty this process opens (never the user's tty), and the server killed
in cleanup. Keys go through `send-keys -K -c <client>`, the real bindings.
No real agent runs: windows are `sleep` with @agent_state set by hand. The
server's global environment (what run-shell jobs get) has HOME and
XDG_STATE_HOME in the test's temp dir (closed-tabs' history, notify.sh's log)
and a PATH whose `ai-exec` (closed-tabs' describe) and `notifyutil` are
stubs, so nothing reaches a model or the live sidebar. agent-status is the
built binary (AGENT_STATUS_BIN), reaching this server through $TMUX, with
its Claude session files and pause files in the temp dir.
Run with unittest or pytest.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
    "~/.cache/agent-state/target/release/agent-status")

# The socket's directory must be short (sun_path); macOS's $TMPDIR is not.
if not os.environ.get("TMUX_TMPDIR"):
    import atexit
    import shutil
    os.environ["TMUX_TMPDIR"] = tempfile.mkdtemp(prefix="uh.", dir="/tmp")
    atexit.register(shutil.rmtree, os.environ["TMUX_TMPDIR"], True)

import test_spaces as ts   # noqa: E402  (module only: the server harness)

HERE = ts.HERE
SETTLE = HERE / "scripts" / "executable_settle.sh"
VIEW = HERE / "scripts" / "executable_sidebar-view.sh"
CLOSED = HERE / "scripts" / "executable_closed-tabs.sh"
TMUX = ts.TMUX


class Shape(unittest.TestCase):
    def test_bind_lines(self):
        on = ts.on_branch().splitlines()
        dash = [l for l in on if l.startswith("bind -T jump - ")]
        dot = [l for l in on if l.startswith("bind -T jump . ")]
        self.assertEqual(len(dash), 1, dash)
        self.assertEqual(len(dot), 1, dot)
        self.assertIn('#{@settle_sh} settle --client "#{client_name}" --window "#{window_id}"', dash[0])
        self.assertIn('#{@settle_sh} next --client "#{client_name}"', dot[0])
        for l in dash + dot:
            self.assertIn(">/dev/null 2>&1 || true", l)
        mv = [l for l in on if l.startswith("bind -n M-v ")]
        self.assertEqual(len(mv), 1, mv)
        self.assertIn('#{@sidebar_view_sh} toggle --client "#{client_name}"', mv[0])
        self.assertIn("unbind -q -n M-V\n", ts.else_branch())

    def test_scripts_parse(self):
        for f in (SETTLE, VIEW):
            r = subprocess.run(["bash", "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


@unittest.skipUnless(TMUX and ts.shutil.which("jq") and os.access(AGENT_STATUS, os.X_OK),
                     "tmux / jq / agent-status not installed")
class Keys(ts.Server):
    def source(self):
        if not hasattr(self, "stubs"):
            base = os.path.realpath(self.tmp)
            self.base = base
            self.stubs = os.path.join(base, "bin")
            os.makedirs(self.stubs)
            for name, body in (("ai-exec", "exit 1"), ("notifyutil", "exit 0")):
                p = Path(self.stubs, name)
                p.write_text(f"#!/bin/sh\n{body}\n")
                p.chmod(0o755)
            self.sessions = os.path.join(base, "claude-sessions")
            os.makedirs(self.sessions)
            self.job_env = {
                "PATH": f"{self.stubs}:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin",
                "HOME": base,
                "XDG_STATE_HOME": self.env["XDG_STATE_HOME"],
                "CLOSED_TABS_SH": str(CLOSED),
                "AGENT_SPAWN_BIN": os.path.join(base, "no-agent-spawn"),
                "AGENT_FOCUS_NOTICE": "",
                "AGENT_STATUS_BIN": AGENT_STATUS,
                "AGENT_STATUS_CLAUDE_SESSIONS": self.sessions,
                "AGENT_PAUSE_STATE_DIR": os.path.join(base, "agent-pause"),
                "AGENT_STATUS_NOTICE": "",
            }
            for k, v in self.job_env.items():
                self.t("set-environment", "-g", k, v)
            self.t("set", "-g", "@settle_sh", f"bash {SETTLE}")
            self.t("set", "-g", "@sidebar_view_sh", f"bash {VIEW}")
        super().source()

    def setUp(self):
        super().setUp()
        self.t("set", "-g", "default-shell", "/bin/sh")
        self.t("set", "-g", "default-command", "exec sleep 600")
        self.M1 = self.wait_home("main")
        self.proj = os.path.join(self.base, "proj")
        os.makedirs(self.proj)
        self.new_session("proj", path=self.proj)
        self.wait_home("proj")
        self.attach("main")

    # -- helpers ----------------------------------------------------------
    def agent(self, session, state, title, **opts):
        wid = self.new_window(session, state)
        self.t("set", "-w", "-t", wid, "@agent_summary", title)
        for k, v in opts.items():
            self.t("set", "-w", "-t", wid, f"@agent_{k}", str(v))
        return wid

    def alive(self, wid):
        return wid in self.t("list-windows", "-a", "-F", "#{window_id}").split()

    def history(self):
        f = Path(self.env["XDG_STATE_HOME"], "tmux-closed-tabs", "history.jsonl")
        if not f.exists():
            return []
        return [json.loads(l) for l in f.read_text().splitlines() if l.strip()]

    def toasts(self):
        f = Path(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        if not f.exists():
            return []
        return [l.split("\t")[3] for l in f.read_text().splitlines() if l.count("\t") >= 3]

    def run_settle(self, *args):
        env = dict(self.env, **self.job_env, TMUX=f"{self.path},0,0")
        return subprocess.run(["bash", str(SETTLE), *args], env=env, capture_output=True, text=True, timeout=60)

    def go(self, wid):
        self.t("select-window", "-t", wid)
        sess = self.t("display", "-p", "-t", wid, "#{session_name}")
        self.t("switch-client", "-c", self.client, "-t", f"={sess}")
        self.wait(lambda: self.on("#{window_id}"), wid)

    # -- settle -----------------------------------------------------------
    def test_option_w_dash_settles_an_idle_agent_into_the_backlog_and_goes_to_the_returned_one(self):
        a = self.agent("main", "idle", "fix the #parser")
        later = self.agent("proj", "done", "newer one", since=200)
        ret = self.agent("main", "done", "returned one", since=100)
        self.go(a)
        self.key("M-w", "-")
        self.wait(lambda: self.alive(a), False, timeout=20)
        self.wait(lambda: [e["label"] for e in self.history()], ["fix the #parser"], timeout=10)
        hist = self.history()
        self.assertEqual(hist[0]["session"], "main")
        self.assertFalse(hist[0].get("pinned", False))       # the backlog, where ⌘Z reopens
        self.wait(lambda: self.on("#{window_id}"), ret, timeout=10)
        self.wait(lambda: "settled fix the #parser · ⌘Z undoes" in self.toasts(), True, timeout=10)
        self.assertTrue(self.alive(later) and self.alive(ret))

    def test_settle_with_nothing_returned_stays_where_tmux_lands(self):
        a = self.agent("main", "failed", "broke")
        self.go(a)
        r = self.run_settle("settle", "--client", self.client, "--window", a)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertFalse(self.alive(a))
        self.assertEqual(self.on(), f"main:{self.M1}")
        self.assertIn("settled broke · ⌘Z undoes", self.toasts())
        self.assertNotIn("nothing returned", self.toasts())

    def blocked_stop(self, title):
        """A done claude whose Stop a hook blocked: its session file says busy
        after the turn end (agent-status A1: the turn is still open)."""
        now = int(time.time())
        wid = self.agent("main", "done", title, kind="claude", turn_start=now - 60,
                         turn_origin="user t1", turn_end=f"{now - 10} t1 loud")
        pane = self.t("display", "-p", "-t", wid, "#{pane_id}")
        Path(self.sessions, "blocked.json").write_text(json.dumps({
            "pid": os.getpid(), "sessionId": "s-blocked", "tmux": f"main:{wid}.{pane}",
            "status": "busy", "statusUpdatedAt": now * 1000, "updatedAt": now * 1000}))
        return wid

    def test_refusals_leave_the_tab_alone(self):
        shell = self.new_window("main")
        now = int(time.time())
        cases = [
            (self.agent("main", "running", "busy"), "settle: still working: turn running"),
            (self.agent("main", "paused", "held"), "settle: paused: prefix P resumes it"),
            (self.agent("main", "needs-input", "asks"), "settle: needs you"),
            (self.agent("main", "idle", "pinned", pinned=1700000000), "settle: pinned · prefix t unpins"),
            # Work still out whatever the state says (review 1).
            (self.agent("main", "done", "fleet", workflow=1), "settle: still working: own background work out"),
            # A seen gate (idle + a fresh @agent_pending) is a question, not work.
            (self.agent("main", "idle", "gate seen", pending=now), "settle: needs you"),
            (self.agent("main", "done", "pausing", paused=1700000000), "settle: paused: prefix P resumes it"),
            # A turn kept alive by a blocked Stop is refused.
            (self.blocked_stop("blocked stop"), "settle: still working: turn running"),
            (self.M1, "settle: home"),
            # A shell with a command in front, and no client to ask on.
            (shell, "settle: running sleep · ⌘W closes it"),
        ]
        split = self.agent("main", "idle", "split")
        self.t("split-window", "-d", "-t", split)
        cases.append((split, "settle: split tab · close it the usual way"))
        for wid, why in cases:
            with self.subTest(why=why, wid=wid):
                n = len(self.toasts())
                r = self.run_settle("settle", "--client", "/dev/ttys999" if wid == shell else self.client,
                                    "--window", wid)
                self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
                self.assertTrue(self.alive(wid))
                self.assertEqual(self.toasts()[n:], [why])
        self.assertEqual(self.history(), [])

    def test_a_finished_agent_with_only_the_cua_tail_settles(self):
        # @agent_cua after the turn ended is the 60 s linger: it drives nothing.
        a = self.agent("main", "done", "drove an app", cua=1)
        self.settle(a)
        self.assertFalse(self.alive(a))
        self.assertIn("settled drove an app · ⌘Z undoes", self.toasts())

    def test_without_agent_status_it_refuses(self):
        a = self.agent("main", "idle", "fine otherwise")
        env = {**self.env, **self.job_env, "TMUX": f"{self.path},0,0",
               "AGENT_STATUS_BIN": os.path.join(self.base, "no-agent-status")}
        r = subprocess.run(["bash", str(SETTLE), "settle", "--client", self.client, "--window", a],
                           env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertTrue(self.alive(a))
        self.assertEqual(self.toasts()[-1], "settle: agent-status unavailable")
        self.assertEqual(self.history(), [])

    # -- the live family (review 2) ---------------------------------------
    def kid(self, parent, state, title, **opts):
        return self.agent("main", state, title, child=parent, **opts)

    def settle(self, wid):
        r = self.run_settle("settle", "--client", self.client, "--window", wid)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def test_busy_subagents_refuse_from_the_live_family_not_the_derived_counts(self):
        cases = []
        # No @agent_kids* at all, a running child.
        p = self.agent("main", "idle", "p-missing")
        cases.append((p, [self.kid(p, "running", "c-run")]))
        # Stale counts that say nothing is busy, a child that is.
        p = self.agent("main", "done", "p-stale", kids="1 0", kids_sub="1 0")
        cases.append((p, [self.kid(p, "needs-input", "c-ask")]))
        # A running GRANDchild under an idle child.
        p = self.agent("main", "idle", "p-grand")
        c = self.kid(p, "idle", "c-idle")
        cases.append((p, [c, self.kid(c, "running", "g-run")]))
        # Children whose own state reads done, with work still out or a pause
        # flag (agent-status: run / paused).
        for flag in ("workflow", "paused"):
            p = self.agent("main", "idle", f"p-{flag}")
            cases.append((p, [self.kid(p, "done", f"c-{flag}", **{flag: 1})]))
        # An idle child with its own background work out holds the parent.
        p = self.agent("main", "idle", "p-idle-work")
        cases.append((p, [self.kid(p, "idle", "c-idle-work", workflow=1)]))
        p = self.agent("main", "idle", "p-paused-state")
        cases.append((p, [self.kid(p, "paused", "c-paused")]))
        # Linked by @agent_parent only (no @agent_child yet), as family_rows reads it.
        p = self.agent("main", "idle", "p-parent-link")
        cases.append((p, [self.agent("main", "running", "c-link", parent=p)]))
        for parent, kids in cases:
            with self.subTest(parent=parent):
                n = len(self.toasts())
                self.settle(parent)
                self.assertEqual(self.toasts()[n:], ["settle: has running children"])
                for w in [parent] + kids:
                    self.assertTrue(self.alive(w), w)
        self.assertEqual(self.history(), [])

    def test_idle_subagents_go_with_it_even_when_the_counts_say_busy(self):
        p = self.agent("main", "idle", "parent ok", kids="2 1", kids_sub="2 1")   # stale: says busy
        kids = [self.kid(p, "done", "kid one"), self.kid(p, "idle", "kid two"),
                self.kid(p, "done", "kid three", cua=1)]                          # a cua tail is no work
        other = self.agent("proj", "running", "another space's")                   # never in the family
        self.settle(p)
        for w in [p] + kids:
            self.wait(lambda: self.alive(w), False, timeout=20)
        self.assertTrue(self.alive(other))
        hist = self.history()
        self.assertEqual(sorted(e["label"] for e in hist), ["kid one", "kid three", "kid two", "parent ok"])
        self.assertEqual(len({e.get("group") for e in hist}), 1)                  # one ⌘Z group

    # -- move first, then close (review 3) and the last look (review 4) ---
    def stub(self, name, body):
        p = Path(self.base, name)
        p.write_text("#!/bin/sh\n" + body)
        p.chmod(0o755)
        return str(p)

    def test_a_never_used_agent_says_it_was_not_kept(self):
        a = self.agent("main", "idle", "main/New Session")
        self.job_env["CLOSED_TABS_SH"] = self.stub("closed-tabs-unused.sh",
            '[ "$1" = close-family ] || exit 0\n'
            '[ "$CLOSED_TABS_TELL" = 1 ] || exit 1\n'
            'tmux kill-pane -t "$2" && echo not-kept\n')
        r = self.run_settle("settle", "--client", self.client, "--window", a)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertFalse(self.alive(a))
        self.assertIn("closed main/New Session · never used, not kept", self.toasts())
        self.assertFalse([t for t in self.toasts() if "⌘Z" in t])

    def test_a_slow_close_never_pulls_the_client_back(self):
        a = self.agent("main", "idle", "slow one")
        ret = self.agent("main", "done", "returned", since=100)
        elsewhere = self.agent("proj", "running", "where Mack went")
        slow = self.stub("slow-closed-tabs", f'sleep 2\nexec bash "{CLOSED}" "$@"\n')
        self.go(a)
        env = {**self.env, **self.job_env, "TMUX": f"{self.path},0,0", "CLOSED_TABS_SH": slow}
        p = subprocess.Popen(["bash", str(SETTLE), "settle", "--client", self.client, "--window", a],
                             env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            # It moved on BEFORE the close: on the returned tab, the settled one still open.
            self.wait(lambda: self.on("#{window_id}"), ret, timeout=10)
            self.assertTrue(self.alive(a))
            self.go(elsewhere)                     # Mack moves on during the close
            out, err = p.communicate(timeout=60)
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
        self.assertEqual((p.returncode, out), (0, ""), err)
        self.assertFalse(self.alive(a))
        self.assertEqual([e["label"] for e in self.history()], ["slow one"])
        self.assertEqual(self.on(), f"proj:{elsewhere}")
        self.assertIn("settled slow one · ⌘Z undoes", self.toasts())

    def test_an_agent_that_turned_busy_before_the_close_is_not_closed(self):
        a = self.agent("main", "idle", "took a message")
        ret = self.agent("main", "done", "returned", since=100)
        jump = HERE / "scripts" / "executable_agent-jump.sh"
        # While the client moves on, a message lands: the agent runs again.
        busy = self.stub("busy-jump", f'[ "$1" = jump ] && {TMUX} -L {self.sock} -f /dev/null '
                                      f'set -w -t {a} @agent_state running\nexec bash "{jump}" "$@"\n')
        self.go(a)
        env = {**self.env, **self.job_env, "TMUX": f"{self.path},0,0", "AGENT_JUMP_SH": busy}
        r = subprocess.run(["bash", str(SETTLE), "settle", "--client", self.client, "--window", a],
                           env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertTrue(self.alive(a))
        self.assertEqual(self.history(), [])
        self.assertEqual(self.on("#{window_id}"), ret)
        self.assertEqual(self.toasts()[-1], "settle: still working: turn running · not closed")

    # -- a kept tab asks first (Mack, 2026-12-10) -------------------------
    def attach(self, session="main"):
        """The harness's client, its output also kept (the last 256 KB in
        self.screen) so a test can see a menu drawn: tmux has no format
        that says a menu is open."""
        self.screen = bytearray()
        real_read = os.read
        def read(fd, n):
            b = real_read(fd, n)
            if fd == getattr(self, "fd", None):
                self.screen += b
                del self.screen[:-262144]
            return b
        ts.os.read = read             # the drain thread reads through ts.os
        self.addCleanup(setattr, ts.os, "read", real_read)
        super().attach(session)

    def drawn(self, text):
        return text.encode() in bytes(self.screen)

    def kept_tab(self, title):
        a = self.agent("main", "idle", title, kept=int(time.time()))
        self.go(a)
        self.drawn_quiet()
        self.screen.clear()
        self.key("M-w", "-")
        self.wait(lambda: self.drawn("Let it go and settle") and self.drawn("Keep it")
                  and self.drawn(f"Kept: {title}"), True, timeout=10)
        self.drawn_quiet()
        # Asking changed nothing.
        self.assertTrue(self.alive(a))
        self.assertEqual(self.t("show", "-wqv", "-t", a, "@agent_kept") != "", True)
        self.assertEqual(self.history(), [])
        return a

    def test_option_w_dash_on_a_kept_tab_asks_and_s_lets_it_go_and_settles(self):
        a = self.kept_tab("kept and done")
        n = len(self.toasts())
        self.key("s")
        self.wait(lambda: self.alive(a), False, timeout=20)
        self.wait(lambda: [e["label"] for e in self.history()], ["kept and done"], timeout=10)
        self.wait(lambda: "settled kept and done · ⌘Z undoes" in self.toasts(), True, timeout=10)
        self.assertFalse(any(t.startswith("let go of") for t in self.toasts()[n:]), self.toasts())
        # Through kept.sh's own unkeep (it re-armed its tick).
        self.assertTrue(Path(self.env["XDG_STATE_HOME"], "tmux-kept", "tick-next").exists())

    def test_option_w_dash_on_a_kept_tab_k_or_escape_keeps_it(self):
        for key in ("k", "Escape"):
            with self.subTest(key=key):
                a = self.kept_tab(f"still need it {key}")
                kept = self.t("show", "-wqv", "-t", a, "@agent_kept")
                self.key(key)
                time.sleep(0.5)
                self.drawn_quiet()
                # The menu is gone: a key goes to the pane again, not the menu
                # (an `s` now would have settled it).
                self.key("s")
                time.sleep(1.0)
                self.assertTrue(self.alive(a))
                self.assertEqual(self.t("show", "-wqv", "-t", a, "@agent_kept"), kept)
                self.assertEqual(self.on("#{window_id}"), a)
                self.assertEqual(self.history(), [])
                self.assertFalse(any("settle" in t for t in self.toasts()), self.toasts())

    # -- a shell settles too (Mack, 2026-12-12) ---------------------------
    def shell(self, name, command="/bin/sh"):
        return self.t("new-window", "-d", "-t", "main:", "-n", name, "-P", "-F", "#{window_id}", command)

    def test_option_w_dash_settles_a_shell_at_its_prompt_and_goes_to_the_returned_one(self):
        s = self.shell("scratch")
        # (macOS's /bin/sh shows as bash.)
        self.wait(lambda: self.t("display", "-p", "-t", s, "#{pane_current_command}") in ("sh", "bash"), True)
        ret = self.agent("main", "done", "returned one", since=100)
        self.go(s)
        self.key("M-w", "-")
        self.wait(lambda: self.alive(s), False, timeout=20)
        self.wait(lambda: [e["label"] for e in self.history()], ["scratch"], timeout=10)
        self.assertFalse(self.history()[0].get("pinned", False))
        self.wait(lambda: self.on("#{window_id}"), ret, timeout=10)
        self.wait(lambda: "settled scratch · ⌘Z undoes" in self.toasts(), True, timeout=10)

    def busy_shell(self, name):
        s = self.shell(name, "sleep 600")
        self.go(s)
        self.drawn_quiet()
        self.screen.clear()
        self.key("M-w", "-")
        self.wait(lambda: self.drawn("Settle anyway") and self.drawn("Keep it")
                  and self.drawn("Running: sleep"), True, timeout=10)
        self.drawn_quiet()
        self.assertTrue(self.alive(s))
        self.assertEqual(self.history(), [])
        return s

    def test_option_w_dash_on_a_shell_running_a_command_asks_and_s_settles_it(self):
        s = self.busy_shell("server")
        self.key("s")
        self.wait(lambda: self.alive(s), False, timeout=20)
        self.wait(lambda: [e["label"] for e in self.history()], ["server"], timeout=10)
        self.wait(lambda: "settled server · ⌘Z undoes" in self.toasts(), True, timeout=10)

    def test_option_w_dash_on_a_shell_running_a_command_k_or_escape_keeps_it(self):
        for key in ("k", "Escape"):
            with self.subTest(key=key):
                s = self.busy_shell(f"server {key}")
                self.key(key)
                time.sleep(0.5)
                self.drawn_quiet()
                self.key("s")
                time.sleep(1.0)
                self.assertTrue(self.alive(s))
                self.assertEqual(self.on("#{window_id}"), s)
                self.assertEqual(self.history(), [])
                self.assertFalse(any("settle" in t for t in self.toasts()), self.toasts())

    def test_a_command_started_after_the_first_look_is_not_killed(self):
        # The last look reads the command again: --anyway is the only way past.
        s = self.shell("late", "sleep 600")
        r = self.run_settle("settle", "--client", "/dev/ttys999", "--window", s, "--let-go")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertTrue(self.alive(s))
        self.assertEqual(self.toasts()[-1], "settle: running sleep · ⌘W closes it")
        r = self.run_settle("settle", "--client", "/dev/ttys999", "--window", s, "--anyway")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertFalse(self.alive(s))
        self.assertEqual(self.toasts()[-1], "settled late · ⌘Z undoes")

    def test_a_script_in_the_foreground_is_not_a_prompt(self):
        # A running script shows as its interpreter (bash), as a prompt does.
        s = self.shell("deploy")
        self.t("send-keys", "-t", s, "sh -c 'sleep 600; :'", "Enter")
        self.wait(lambda: "sleep 600" in subprocess.run(["ps", "-axo", "command="], capture_output=True,
                                                         text=True).stdout, True)
        time.sleep(0.5)
        r = self.run_settle("settle", "--client", "/dev/ttys999", "--window", s)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertTrue(self.alive(s))
        self.assertRegex(self.toasts()[-1], r"^settle: running (sh|bash|sleep) · ⌘W closes it$")

    def test_a_shell_with_subagent_tabs_still_linked_is_refused(self):
        # An agent that just exited: no @agent_state, its child still linked.
        s = self.shell("was an agent")
        kid = self.agent("main", "running", "its child", child=s)
        for more in ((), ("--anyway",)):
            r = self.run_settle("settle", "--client", "/dev/ttys999", "--window", s, *more)
            self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
            self.assertEqual(self.toasts()[-1], "settle: has subagent tabs · close it the usual way")
        self.assertTrue(self.alive(s) and self.alive(kid))
        self.assertEqual(self.history(), [])

    def test_a_tab_with_agent_state_and_no_record_is_not_taken_for_a_shell(self):
        # (agent-status reads @agent_state, so this cannot be built here: the
        # guard is that a shell needs BOTH no record and no @agent_state.)
        src = SETTLE.read_text()
        self.assertEqual(src.count('[ "$why" = "not an agent tab" ] && [ -z "$astate" ]'), 1)
        self.assertEqual(src.count('[ "$why" = "not an agent tab" ] && [ -z "$now_state" ]'), 1)

    def test_the_key_refuses_a_working_agent(self):
        a = self.agent("main", "running", "still going")
        self.go(a)
        self.key("M-w", "-")
        self.wait(lambda: "settle: still working: turn running" in self.toasts(), True, timeout=10)
        self.assertTrue(self.alive(a))
        self.assertEqual(self.on("#{window_id}"), a)
        self.assertEqual(self.history(), [])

    # -- next returned ----------------------------------------------------
    def test_next_returned_order_and_the_none_case(self):
        newer = self.agent("proj", "done", "newer", since=300)
        older = self.agent("main", "done", "older", since=100)
        self.agent("main", "failed", "red", since=10)            # its own key (⌥S)
        self.agent("main", "needs-input", "yellow", since=20)    # likewise
        self.agent("main", "done", "paused one", since=5, paused=1)
        self.agent("main", "done", "fleet out", since=6, workflow=1)
        self.agent("main", "idle", "seen", since=1)
        self.assertEqual(self.run_settle("pick").stdout, f"{older}\tmain\n")
        self.assertEqual(self.run_settle("pick", "--except", older).stdout, f"{newer}\tproj\n")
        self.key("M-w", ".")
        self.wait(self.on, f"main:{older}", timeout=10)
        # From there (its own window skipped), the next one, in another space.
        self.key("M-w", ".")
        self.wait(self.on, f"proj:{newer}", timeout=10)
        for w in (newer, older):
            self.t("set", "-w", "-t", w, "@agent_state", "idle")
        self.key("M-w", ".")
        self.wait(lambda: "nothing returned" in self.toasts(), True, timeout=10)
        self.assertEqual(self.on(), f"proj:{newer}")

    # -- sidebar view -----------------------------------------------------
    def view(self):
        return self.t("show", "-gqv", "@sidebar_view")

    def test_option_v_flips_the_view_and_option_shift_v_keeps_the_scope_cycle(self):
        # spaces.conf starts a server in the inbox view (unset at load → inbox).
        self.assertEqual(self.view(), "inbox")
        env = dict(self.env, **self.job_env, TMUX=f"{self.path},0,0")
        get = lambda: subprocess.run(["bash", str(VIEW), "get"], env=env, capture_output=True,
                                     text=True, timeout=20).stdout
        self.assertEqual(get(), "inbox\n")
        for want in ("spaces", "inbox"):
            self.key("M-v")
            self.wait(self.view, want, timeout=10)
            self.wait(lambda: self.toasts()[-1:], [f"sidebar: {want}"], timeout=10)
        self.assertEqual(get(), "inbox\n")
        r = subprocess.run(["bash", str(VIEW), "spaces", "--client", self.client], env=env,
                           capture_output=True, text=True, timeout=20)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertEqual(self.view(), "spaces")
        self.assertEqual(subprocess.run(["bash", str(VIEW), "sideways"], env=env, capture_output=True).returncode, 2)
        # The scope is untouched by the view, and still cycles on ⌥⇧V.
        self.assertEqual(self.t("show", "-gqv", "@strip_scope"), "")
        for want in ("active", "all", "space"):
            self.key("M-V")
            self.wait(lambda: self.t("show", "-gqv", "@strip_scope"), want)
        self.assertEqual(self.view(), "spaces")

    def test_view_reads_the_option_trimmed_in_any_case(self):
        # The sidebar (agent-ui View::of) and inbox-view-lib.sh read " Inbox"
        # as the inbox view; get and toggle must too, or the first ⌥V press
        # "flips" to the inbox it already shows.
        env = dict(self.env, **self.job_env, TMUX=f"{self.path},0,0")
        run = lambda *a: subprocess.run(["bash", str(VIEW), *a], env=env, capture_output=True,
                                        text=True, timeout=20)
        self.t("set", "-g", "@sidebar_view", " Inbox")
        self.assertEqual(run("get").stdout, "inbox\n")
        self.assertEqual(run("toggle").returncode, 0)
        self.assertEqual(self.view(), "spaces")
        self.assertEqual(run("get").stdout, "spaces\n")
        self.t("set", "-g", "@sidebar_view", "Spaces ")
        self.assertEqual(run("get").stdout, "spaces\n")
        self.assertEqual(run("toggle").returncode, 0)
        self.assertEqual(self.view(), "inbox")
        # Unset after all (the config sets it at load): reads as spaces.
        self.t("set", "-gu", "@sidebar_view")
        self.assertEqual(run("get").stdout, "spaces\n")
        self.assertEqual(run("toggle").returncode, 0)
        self.assertEqual(self.view(), "inbox")


if __name__ == "__main__":
    unittest.main()
