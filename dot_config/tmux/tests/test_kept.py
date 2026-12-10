"""scripts/kept.sh: KEPT tabs (docs/agent-roster.md "Kept tabs"): keep /
unkeep / toggle / confirm / pin, the question's menu, the tick (one toast per
asking episode) and its two hooks (snooze.sh wake-due starts it when its
tick-next is due; prefix T in spaces.conf), plus the protection a kept tab
gets: settle.sh asks first (a menu: let it go and settle, or keep it; only
its --let-go lets the keep go), desk-sweep.sh never closes it.

Live, on a PRIVATE tmux server (`tmux -L <unique> -f /dev/null`, its socket
under a short private TMUX_TMPDIR, killed in cleanup); HOME and
XDG_STATE_HOME the test's temp dir. No real agent: windows are `sleep` with
@agent_state set by hand. notify.sh is a stub that records its argv;
`tmux` for kept.sh is a wrapper (KEPT_TMUX_BIN) that logs display-menu
instead of drawing it (no client is attached). agent-ui is the debug build
(KEPT_AGENT_UI), its state file a temp one ($AGENT_UI_PINS), its notices
renamed so the real sidebars never hear them. The desk-sweep test runs on
test_desk_sweep's harness. Run with unittest or pytest.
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

HERE = Path(__file__).resolve().parents[1]
KEPT = HERE / "scripts" / "executable_kept.sh"
SETTLE = HERE / "scripts" / "executable_settle.sh"
SNOOZE = HERE / "scripts" / "executable_snooze.sh"
SPACES = HERE / "spaces.conf"
TMUX = shutil.which("tmux")
AGENT_UI = os.environ.get("AGENT_UI_BIN") or str(HERE / "agent-ui" / "target" / "debug" / "agent-ui")
DAY = 86400

# kept.sh's tmux: the real one on the private server, but display-menu is
# logged (one line, its args joined by US) instead of drawn.
# With $RACE_WIN set, a `list-windows` is answered, then that window's
# @agent_kept changes (an answer landing between the tick's list and its ask).
FAKE_TMUX = r"""#!/bin/bash
if [ "$1" = display-menu ]; then
    shift; ( IFS=$'\x1f'; printf '%s\n' "$*" ) >> "$MENU_LOG"; exit 0
fi
if [ "$1" = list-windows ] && [ -n "${RACE_WIN:-}" ]; then
    "$REAL_TMUX" -L "$SOCK" -f /dev/null "$@"; rc=$?
    "$REAL_TMUX" -L "$SOCK" -f /dev/null set-option -w -t "$RACE_WIN" @agent_kept 1
    exit $rc
fi
exec "$REAL_TMUX" -L "$SOCK" -f /dev/null "$@"
"""


@unittest.skipUnless(TMUX, "tmux not installed")
class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="kept-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        sockdir = tempfile.mkdtemp(prefix="kpt-", dir="/private/tmp")
        self.addCleanup(shutil.rmtree, sockdir, True)
        self.sock = "kept-" + uuid.uuid4().hex[:12]
        self.bin = Path(self.tmp, "bin")
        self.bin.mkdir()
        self.notify_log = Path(self.tmp, "notify.log")
        notify = Path(self.tmp, "notify-stub.sh")
        notify.write_text(f'#!/bin/sh\nfor a in "$@"; do printf "%s\\037" "$a"; done >> "{self.notify_log}"\n'
                          f'echo >> "{self.notify_log}"\n')
        notify.chmod(0o755)
        self.menu_log = Path(self.tmp, "menu.log")
        (self.bin / "tmux").write_text(FAKE_TMUX)
        (self.bin / "tmux").chmod(0o755)
        self.state = Path(self.tmp, "state")
        self.env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.env.update(HOME=self.tmp, TMUX_TMPDIR=sockdir, XDG_STATE_HOME=str(self.state), TERM="xterm-256color",
                        NOTIFY_SH=str(notify), MENU_LOG=str(self.menu_log), REAL_TMUX=TMUX, SOCK=self.sock,
                        KEPT_TMUX_BIN=str(self.bin / "tmux"), KEPT_AGENT_UI=AGENT_UI,
                        AGENT_UI_PINS=os.path.join(self.tmp, "pins.json"),
                        AGENT_UI_CLAUDE_SESSIONS=os.path.join(self.tmp, "sessions"),
                        AGENT_STATUS_CLAUDE_SESSIONS=os.path.join(self.tmp, "sessions"),
                        AGENT_PAUSE_STATE_DIR=os.path.join(self.tmp, "pause"),
                        AGENT_STATE_NOTICE="com.mackhaymond.test.kept." + self.sock,
                        AGENT_FOCUS_NOTICE="com.mackhaymond.test.kept.focus." + self.sock)
        os.makedirs(self.env["AGENT_UI_CLAUDE_SESSIONS"])
        self.addCleanup(self.kill_server)
        self.t("new-session", "-d", "-s", "main", "-x", "120", "-y", "38", "sleep 600")
        self.t("set", "-g", "exit-empty", "off")
        self.t("set-environment", "-g", "XDG_STATE_HOME", str(self.state))
        self.path = self.t("display", "-p", "#{socket_path}")
        self.now = int(time.time())

    def kill_server(self):
        subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "kill-server"], env=self.env, capture_output=True, timeout=10)

    def t(self, *args):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def script_env(self, **more):
        return dict(self.env, TMUX=f"{self.path},0,0", **more)

    def kept(self, *args, now=None, rc=0, **env):
        r = subprocess.run(["bash", str(KEPT), *args], env=self.script_env(KEPT_NOW=str(now or self.now), **env),
                           capture_output=True, text=True, timeout=30)
        if rc is not None:
            self.assertEqual(r.returncode, rc, (args, r.stdout, r.stderr))
        return r

    def agent(self, title, session="main", cmd="sleep 600", **opts):
        wid = self.t("new-window", "-d", "-t", f"={session}:", "-P", "-F", "#{window_id}", cmd)
        sets = {"@agent_state": "idle", "@agent_kind": "claude", "@agent_summary": title}
        sets.update({f"@{k}": str(v) for k, v in opts.items()})
        for k, v in sets.items():
            self.t("set", "-w", "-t", wid, k, v)
        return wid

    def opt(self, wid, name):
        return self.t("show-options", "-wqv", "-t", wid, name)

    def toasts(self):
        if not self.notify_log.exists():
            return []
        return [l.split("\x1f")[:-1] for l in self.notify_log.read_text().splitlines() if l]

    def menus(self):
        return [l.split("\x1f") for l in self.menu_log.read_text().splitlines()] if self.menu_log.exists() else []

    def next_at(self):
        f = self.state / "tmux-kept" / "tick-next"
        return int(f.read_text()) if f.exists() else None


class Keep(Base):
    def test_keep_unkeep_toggle(self):
        w = self.agent("Tax forms")
        r = self.kept("keep", w, "--print")
        self.assertEqual(r.stdout.strip(), "kept Tax forms · asks in 3 days")
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))
        # tick-next: the earliest of what is there, the ask, an hour from now.
        self.assertEqual(self.next_at(), self.now + 3600)
        self.assertEqual(self.kept("unkeep", w, "--print").stdout.strip(), "let go of Tax forms · an ordinary tab again")
        self.assertEqual(self.opt(w, "@agent_kept"), "")
        # Toggle: keeps, then (not asking) lets go; the tab is never closed.
        self.kept("toggle", w, "--print")
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))
        self.kept("toggle", w, "--print", now=self.now + 60)
        self.assertEqual(self.opt(w, "@agent_kept"), "")
        self.assertIn(w, self.t("list-windows", "-a", "-F", "#{window_id}").split())
        # Without --print it speaks through notify.sh.
        self.kept("keep", w)
        self.assertEqual(self.toasts()[-1][-1], "kept Tax forms · asks in 3 days")
        # @kept_ask_days is read: 5 days.
        self.t("set", "-g", "@kept_ask_days", "5")
        self.assertIn("asks in 5 days", self.kept("keep", w, "--print").stdout)

    def test_refusals(self):
        shell = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{window_id}", "sleep 600")
        home = self.agent("Home", space_home="1")
        kid = self.agent("Kid", agent_child=shell)
        self.t("new-session", "-d", "-s", "stash", "sleep 600")
        parked = self.agent("Parked", session="stash")
        self.t("new-session", "-d", "-s", "agents", "sleep 600")
        hidden = self.agent("Hidden", session="agents")
        for w, why in ((shell, "only agents are kept"), (home, "a space's home is never kept"),
                       (kid, "a delegated child folds under its parent"), (parked, "a parked tab is never kept"),
                       (hidden, "agents is not a space"), ("@999", "that tab is gone")):
            with self.subTest(why):
                r = self.kept("keep", w, "--print", rc=1)
                self.assertIn(why, r.stdout)
                if w != "@999":
                    self.assertEqual(self.opt(w, "@agent_kept"), "")

    @unittest.skipUnless(os.access(AGENT_UI, os.X_OK), "agent-ui not built")
    def test_a_pin_and_a_keep_exclude_each_other(self):
        w = self.agent("Pinned one")
        subprocess.run([AGENT_UI, "pin", "on", "--window", w], env=self.script_env(), capture_output=True, timeout=30, check=True)
        self.assertNotEqual(self.opt(w, "@agent_pinned"), "")
        self.assertEqual(self.opt(w, "@pin_key"), "1")
        # Keeping a pin unpins it (its digit with it).
        self.kept("keep", w, "--print")
        self.assertEqual((self.opt(w, "@agent_pinned"), self.opt(w, "@pin_key"), self.opt(w, "@agent_kept")), ("", "", str(self.now)))
        # Pinning a kept tab unkeeps it (agent-ui itself, prefix t's path).
        self.t("set", "-w", "-t", w, "@agent_kept_asked", "5")
        subprocess.run([AGENT_UI, "pin", "on", "--window", w], env=self.script_env(), capture_output=True, timeout=30, check=True)
        self.assertEqual((self.opt(w, "@agent_kept"), self.opt(w, "@agent_kept_asked")), ("", ""))
        self.assertEqual(self.opt(w, "@pin_key"), "1")
        # The menu's "Pin permanently": kept.sh pin.
        self.kept("keep", w, "--print")
        self.kept("pin", w)
        self.assertEqual(self.opt(w, "@agent_kept"), "")
        self.assertNotEqual(self.opt(w, "@agent_pinned"), "")

    def test_an_asking_tab_toggles_into_its_menu(self):
        w = self.agent("Old notes", agent_kept=self.now - 4 * DAY)
        self.kept("asking", w)
        self.kept("toggle", w, "--client", "/dev/ttys999")
        [m] = self.menus()
        self.assertEqual(m[m.index("-c") + 1], "/dev/ttys999")
        self.assertIn("Still need Old notes?", m[m.index("-T") + 1])
        labels = [m[i] for i in range(len(m)) if m[i] in ("Keep 3 more days", "Let it go", "Pin permanently")]
        self.assertEqual(labels, ["Keep 3 more days", "Let it go", "Pin permanently"])
        self.assertEqual([m[m.index(l) + 1] for l in labels], ["k", "l", "p"])
        self.assertTrue(all(f"confirm" in m[m.index(labels[0]) + 2] and w in m[m.index(labels[0]) + 2] for _ in [0]))
        self.assertIn(" unkeep ", m[m.index("Let it go") + 2])
        self.assertIn(" pin ", m[m.index("Pin permanently") + 2])
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now - 4 * DAY), "the menu changes nothing by itself")
        # --no-ask (the agent menu's Space k): unkeeps, no menu.
        self.kept("toggle", w, "--no-ask", "--client", "/dev/ttys999", "--print")
        self.assertEqual((self.opt(w, "@agent_kept"), len(self.menus())), ("", 1))

    def test_the_menu_items_run(self):
        # Each item's run-shell line, run as tmux would: confirm, unkeep, pin.
        w = self.agent("Old notes", agent_kept=self.now - 4 * DAY, agent_kept_asked=self.now - 4 * DAY)
        self.kept("menu", w, "--client", "/dev/ttys999")
        [m] = self.menus()
        def run(label):
            # The item's command as tmux parses it (source-file), in the
            # foreground so it is done when this returns.
            cmd = m[m.index(label) + 2]
            self.assertTrue(cmd.startswith("run-shell -b "), cmd)
            f = Path(self.tmp, "item.conf")
            f.write_text("run-shell " + cmd.removeprefix("run-shell -b ") + "\n")
            self.t("source-file", str(f))
        run("Keep 3 more days")
        kept = self.opt(w, "@agent_kept")
        self.assertAlmostEqual(int(kept), int(time.time()), delta=30)
        self.assertEqual(self.opt(w, "@agent_kept_asked"), "")
        run("Let it go")
        self.assertEqual(self.opt(w, "@agent_kept"), "")
        self.assertIn(w, self.t("list-windows", "-a", "-F", "#{window_id}").split())


class Tick(Base):
    def test_one_toast_per_episode(self):
        old = self.now - 4 * DAY
        a = self.agent("Asking one", agent_kept=old)
        b = self.agent("Fresh one", agent_kept=self.now - DAY)
        self.kept("tick")
        toasts = self.toasts()
        self.assertEqual(len(toasts), 1, toasts)
        self.assertEqual(toasts[0][-1], "Still need Asking one? It has been kept 4 days")
        self.assertIn("-a", toasts[0])
        self.assertIn("menu", toasts[0][toasts[0].index("-a") + 1])
        self.assertEqual(self.opt(a, "@agent_kept_asked"), str(old))
        self.assertEqual(self.opt(a, "@agent_state"), "idle", "never touches the state")
        # tick-next: when the next one will ask, an hour at most.
        self.assertEqual(self.next_at(), self.now + 3600)
        soon = self.agent("Soon one", agent_kept=self.now - 3 * DAY + 600)
        self.kept("tick")
        self.assertEqual(self.next_at(), self.now + 600)
        self.t("kill-window", "-t", soon)
        # Again: no second toast for the same episode.
        self.kept("tick", now=self.now + 120)
        self.assertEqual(len(self.toasts()), 1)
        # Confirmed: a new episode only once it asks again.
        self.kept("confirm", a, "--print", now=self.now + 200)
        self.assertEqual((self.opt(a, "@agent_kept"), self.opt(a, "@agent_kept_asked")), (str(self.now + 200), ""))
        self.kept("tick", now=self.now + 300)
        self.assertEqual(len(self.toasts()), 1)
        self.kept("tick", now=self.now + 200 + 3 * DAY)
        texts = [t[-1] for t in self.toasts()]
        self.assertEqual(texts.count("Still need Asking one? It has been kept 3 days"), 1, texts)
        self.assertEqual(texts.count("Still need Fresh one? It has been kept 4 days"), 1, texts)

    def test_tick_next_is_at_most_an_hour_and_never_later_than_it_was(self):
        w = self.agent("A")
        nf = self.state / "tmux-kept" / "tick-next"
        nf.parent.mkdir(parents=True)
        nf.write_text(f"{self.now + 120}\n")
        self.kept("keep", w, "--print")
        self.assertEqual(self.next_at(), self.now + 120, "an earlier look stays")
        nf.write_text(f"{self.now + 9 * DAY}\n")
        self.kept("confirm", w, "--print")
        self.assertEqual(self.next_at(), self.now + 3600)
        nf.write_text(f"{self.now + 9 * DAY}\n")
        self.kept("unkeep", w, "--print")
        self.assertEqual(self.next_at(), self.now + 3600, "any change: an hour at most")

    def test_an_agent_gone_to_its_shell_is_no_longer_kept(self):
        w = self.agent("Exits", cmd="/bin/sh", agent_kept=self.now - 4 * DAY, agent_kept_asked=self.now - 4 * DAY)
        quiet = self.agent("Restoring", cmd="exec sleep 600", agent_kept=self.now - DAY)   # no shell, no state yet
        self.t("set", "-wu", "-t", quiet, "@agent_state")
        for _ in range(100):
            if (self.t("display", "-p", "-t", w, "#{pane_current_command}"),
                    self.t("display", "-p", "-t", quiet, "#{pane_current_command}")) == ("sh", "sleep"):
                break
            time.sleep(0.05)
        self.t("set", "-wu", "-t", w, "@agent_state")                   # the agent exited to its shell
        self.kept("tick")
        self.assertEqual((self.opt(w, "@agent_kept"), self.opt(w, "@agent_kept_asked")), ("", ""))
        self.assertEqual(self.opt(quiet, "@agent_kept"), str(self.now - DAY), "no shell in the pane: left alone")
        # A new agent in the same window starts unkept.
        self.t("set", "-w", "-t", w, "@agent_state", "idle")
        self.kept("asking", w, rc=1)
        self.kept("tick")
        self.assertEqual(self.toasts(), [])

    @unittest.skipUnless(os.access(AGENT_UI, os.X_OK), "agent-ui not built")
    def test_the_sync_unkeeps_a_window_whose_agent_is_gone(self):
        w = self.agent("Exits", cmd="/bin/sh", agent_kept=self.now - DAY)
        for _ in range(100):
            if self.t("display", "-p", "-t", w, "#{window_name}") in ("sh", "bash", "zsh"):
                break
            time.sleep(0.05)
        r = subprocess.run([AGENT_UI, "pin", "sync"], env=self.script_env(), capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now - DAY), "an agent: kept")
        self.t("set", "-wu", "-t", w, "@agent_state")
        subprocess.run([AGENT_UI, "pin", "sync"], env=self.script_env(), capture_output=True, timeout=30, check=True)
        self.assertEqual(self.opt(w, "@agent_kept"), "")
        self.t("set", "-w", "-t", w, "@agent_state", "idle")
        subprocess.run([AGENT_UI, "pin", "sync"], env=self.script_env(), capture_output=True, timeout=30, check=True)
        self.assertEqual(self.opt(w, "@agent_kept"), "", "a new agent there is not kept")

    def test_a_linked_window_asks_from_its_shown_copy(self):
        self.t("new-session", "-d", "-s", "agents", "sleep 600")
        w = self.agent("Linked", session="agents", agent_kept=self.now - 4 * DAY)
        self.t("link-window", "-s", w, "-t", "=main:")
        self.kept("tick")
        self.assertEqual([t[-1] for t in self.toasts()], ["Still need Linked? It has been kept 4 days"])

    def test_an_answer_between_the_list_and_the_ask_wins(self):
        w = self.agent("Raced", agent_kept=self.now - 4 * DAY)
        self.kept("tick", RACE_WIN=w)
        self.assertEqual((self.toasts(), self.opt(w, "@agent_kept_asked")), ([], ""))
        self.assertEqual(self.opt(w, "@agent_kept"), "1")

    def test_off_pinned_and_parked_never_ask(self):
        self.t("set", "-g", "@kept_ask_days", "0")
        self.agent("Off", agent_kept=self.now - 40 * DAY)
        self.kept("tick")
        self.assertEqual(self.toasts(), [])
        self.assertEqual(self.next_at(), self.now + 3600)
        self.t("set", "-gu", "@kept_ask_days")
        self.t("kill-window", "-t", self.t("list-windows", "-t", "=main", "-F", "#{window_id}").split()[-1])
        self.agent("Pinned", agent_kept=self.now - 9 * DAY, agent_pinned=1)
        self.t("new-session", "-d", "-s", "stash", "sleep 600")
        self.agent("Parked", session="stash", agent_kept=self.now - 9 * DAY)
        self.kept("tick")
        self.assertEqual(self.toasts(), [])

    def test_wake_due_runs_the_tick_only_once_armed_and_due(self):
        calls = Path(self.tmp, "tick.calls")
        stub = Path(self.tmp, "kept-stub.sh")
        stub.write_text(f'#!/bin/bash\nprintf "%s\\n" "$*" >> "{calls}"\n')
        nf = self.state / "tmux-kept" / "tick-next"

        def tick(now):
            env = self.script_env(SNOOZE_NOW=str(now), KEPT_SH=str(stub), DESK_SWEEP_SH="/nonexistent")
            r = subprocess.run(["bash", str(SNOOZE), "wake-due"], env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return calls.read_text().splitlines() if calls.exists() else []
        self.assertEqual(tick(self.now), [])                      # not armed
        self.assertFalse(nf.parent.exists())
        nf.parent.mkdir(parents=True)
        self.assertEqual(tick(self.now), ["tick"])                # armed, no tick-next: due
        nf.write_text(f"{self.now + 100}\n")
        self.assertEqual(tick(self.now), ["tick"])                # not due yet
        self.assertEqual(tick(self.now + 100), ["tick", "tick"])  # due
        nf.write_text("junk\n")
        self.assertEqual(tick(self.now), ["tick"] * 3)            # malformed: due


@unittest.skipUnless(TMUX and shutil.which("jq"), "tmux / jq not installed")
class Settle(Base):
    """settle.sh on a kept tab: it asks (a menu on the client) instead of
    refusing, and only --let-go (the menu's item) lets the keep go, after
    every check passed again. agent-status is a stub: safe and idle unless
    $STATUS_BUSY names a file that exists (then: still working)."""
    STATUS = ("#!/bin/bash\ncat >/dev/null\n"
              "if [ -e \"${STATUS_BUSY:-/nonexistent}\" ]; then printf '0\\trunning\\t\\n1\\t\\t\\n1\\t\\tstill working: turn running\\n'\n"
              "else printf '0\\tidle\\t\\n1\\t\\t\\n0\\t\\t\\n'; fi\n")

    def setUp(self):
        super().setUp()
        st = Path(self.tmp, "agent-status")
        st.write_text(self.STATUS)
        st.chmod(0o755)
        self.busy = Path(self.tmp, "busy")
        # closed-tabs.sh stand-in: close-family kills the pane's window.
        closer = Path(self.tmp, "closed-tabs")
        closer.write_text(f'#!/bin/bash\n[ "$1" = close-family ] && "{TMUX}" -L {self.sock} -f /dev/null kill-window -t "$2"\nexit 0\n')
        closer.chmod(0o755)
        self.senv = dict(AGENT_STATUS_BIN=str(st), STATUS_BUSY=str(self.busy), CLOSED_TABS_SH=str(closer),
                         SETTLE_TMUX_BIN=str(self.bin / "tmux"))

    def settle(self, w, *more, client="/dev/ttys999", **env):
        r = subprocess.run(["bash", str(SETTLE), "settle", "--client", client, "--window", w, *more],
                           env=self.script_env(**{**self.senv, **env}), capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def alive(self, w):
        return w in self.t("list-windows", "-a", "-F", "#{window_id}").split()

    def texts(self):
        return [t[-1] for t in self.toasts()]

    def test_a_kept_tab_asks_instead_of_refusing(self):
        w = self.agent("Kept and #done", agent_kept=self.now)
        self.settle(w)
        [m] = self.menus()
        self.assertEqual(m[m.index("-c") + 1], "/dev/ttys999")
        self.assertEqual(m[m.index("-T") + 1], "#[align=centre] Kept: Kept and ##done ")
        labels = [x for x in m if x in ("Let it go and settle", "Keep it")]
        self.assertEqual(labels, ["Let it go and settle", "Keep it"])
        self.assertEqual([m[m.index(l) + 1] for l in labels], ["s", "k"])
        go = m[m.index("Let it go and settle") + 2]
        self.assertTrue(go.startswith("run-shell -b "), go)
        self.assertIn(f"--window '{w}' --let-go", go)
        self.assertEqual(m[m.index("Keep it") + 2], "", "Keep it: nothing runs")
        # Asking changed nothing: still kept, still open, no toast.
        self.assertEqual((self.opt(w, "@agent_kept"), self.alive(w), self.texts()), (str(self.now), True, []))
        # Both items parse as tmux commands (a quoting slip fails silently in a menu).
        f = Path(self.tmp, "items.conf")
        f.write_text(go + "\n")
        self.t("source-file", "-n", str(f))
        # The item, run as tmux would (in the foreground): let go, then settled.
        f.write_text("run-shell " + go.removeprefix("run-shell -b ") + "\n")
        self.t("source-file", str(f))
        self.assertFalse(self.alive(w))
        self.assertEqual(self.texts(), ["settled Kept and ##done · ⌘Z undoes"], "no `let go` toast of its own")

    def test_let_go_unkeeps_then_closes(self):
        w = self.agent("Done with it", agent_kept=self.now, agent_kept_asked=self.now)
        self.settle(w, "--let-go")
        self.assertFalse(self.alive(w))
        self.assertEqual(self.menus(), [])
        self.assertEqual(self.texts(), ["settled Done with it · ⌘Z undoes"])
        # Through kept.sh's own unkeep: it re-armed tick-next (an hour on).
        self.assertAlmostEqual(self.next_at() or 0, int(time.time()) + 3600, delta=60)

    def test_let_go_on_a_tab_that_is_no_longer_settleable_keeps_the_keep(self):
        w = self.agent("Busy again", agent_kept=self.now)
        self.busy.touch()
        self.settle(w, "--let-go")
        self.assertTrue(self.alive(w))
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))
        self.assertEqual(self.texts(), ["settle: still working: turn running"])
        # Turned busy between the first look and the last (agent-jump runs in
        # between): refused there too, the keep untouched.
        self.busy.unlink()
        jump = Path(self.tmp, "busy-jump")
        jump.write_text(f'#!/bin/bash\ntouch "{self.busy}"\nexit 0\n')
        jump.chmod(0o755)
        self.settle(w, "--let-go", AGENT_JUMP_SH=str(jump))
        self.assertTrue(self.alive(w))
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))
        self.assertEqual(self.texts()[-1], "settle: still working: turn running · not closed")
        # Split: refused, kept.
        self.busy.unlink()
        self.t("split-window", "-d", "-t", w, "sleep 600")
        self.settle(w, "--let-go")
        self.assertEqual(self.texts()[-1], "settle: split tab · close it the usual way")
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))
        self.assertEqual(self.menus(), [])

    def test_a_pin_never_asks(self):
        # (A tab is one or the other; were both set, the pin wins.)
        w = self.agent("Pinned", agent_pinned=1, agent_kept=self.now)
        for more in ((), ("--let-go",)):
            self.settle(w, *more)
        self.assertEqual(self.texts(), ["settle: pinned · prefix t unpins"] * 2)
        self.assertEqual((self.alive(w), self.opt(w, "@agent_kept"), self.menus()), (True, str(self.now), []))

    def test_no_client_to_ask_says_the_way_out(self):
        w = self.agent("Kept and done", agent_kept=self.now)
        # The real tmux ($TMUX is this server): no client /dev/ttys999, so
        # the menu cannot open.
        self.settle(w, SETTLE_TMUX_BIN="tmux")
        self.assertEqual(self.texts(), ["settle: kept · prefix T lets it go"])
        self.assertTrue(self.alive(w))
        self.assertEqual(self.opt(w, "@agent_kept"), str(self.now))


class Shape(unittest.TestCase):
    def test_parses_under_bash_32(self):
        for f in (KEPT, SETTLE, SNOOZE):
            r = subprocess.run(["/bin/bash", "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, (f, r.stderr))

    def test_prefix_T_is_bound_on_and_off(self):
        text = SPACES.read_text()
        self.assertIn("bind -N \"Keep this agent a while, or let it go\" T run-shell -b '#{@kept_sh} toggle \"#{window_id}\" --client \"#{client_name}\" >/dev/null 2>&1 || true'", text)
        self.assertIn('bind -N "Change the pane title" T command-prompt -I "#T" { select-pane -T "%%" }\n', text)


try:
    import test_desk_sweep as ds   # module only: the sweep's harness

    @unittest.skipUnless(ds.TMUX and shutil.which("jq") and shutil.which("perl") and os.access(ds.AGENT_STATUS, os.X_OK),
                         "tmux / jq / perl / agent-status not built")
    class DeskSweep(ds.Base):
        def test_a_kept_desk_tab_is_never_swept(self):
            kept = self.desk_tab("kept by option", agent_kept=self.now)
            sid = "ffffffff-1111-2222-3333-444444444444"
            stored = self.desk_tab("kept by store", sid=sid)
            other = self.desk_tab("other")
            f = Path(self.env["XDG_STATE_HOME"], "agent-ui", "pins.json")
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(json.dumps({"version": 1, "pins": [],
                                     "kept": [{"sid": sid, "at": 1, "server": "", "win": "@1", "seen": 1}]}))
            rows = self.listing()
            self.assertNotIn(kept, rows, "a kept tab is no desk tab")
            self.assertEqual(rows[stored][:3:2], ("kept", "kept"))
            self.sweep("run")
            self.assertTrue(self.alive(kept) and self.alive(stored))
            self.assertFalse(self.alive(other))
except ImportError:   # pragma: no cover
    pass


if __name__ == "__main__":
    unittest.main()
