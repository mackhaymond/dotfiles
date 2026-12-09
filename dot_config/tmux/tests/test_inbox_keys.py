"""The keys in the sidebar's INBOX view (docs/nav.md "Keys in the inbox
view"): where a close, park, snooze or settle lands the client
(scripts/inbox-nav.sh land, through closed-tabs.sh / stash.sh / snooze.sh /
settle.sh), ⌥L / ⌥H walking the inbox's own rows (inbox-nav.sh step over
`agent-ui order`), ⌘R (prefix k) from a desk tab and from a hidden session,
and the double-tap after a close (nav.sh last). The by-space view keeps
today's behaviour: the same close there still lands where tmux puts it and
asks to close the emptied space.

A PRIVATE tmux server (`-L inbox-keys-<uuid>`, `-f /dev/null`, its own short
TMUX_TMPDIR, never the user's) with spaces faked by their options (@spaces
on, @space_home / @space_home_pane on each home, @space_hidden on hidden
sessions), nav.sh's hooks loaded from tmux.conf.tmpl (pointed at the source
copy), and a nested REAL client attached from a pane of a hidden `host`
session (test_close_last_tab's harness): where the client is comes from
list-clients, whether a close-space box is up from that pane's screen. HOME,
XDG_STATE_HOME and TMPDIR are the test's temp dir (closed-tabs' history,
nav's state, the logs); notify.sh is a stub that logs; no window runs a real
shell or agent (`sleep`, `zsh -f`); agent-ui is the BUILT binary of this
source (agent-ui/target), reaching this server through $TMUX. Teardown kills
the server. Run with unittest or pytest.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

HERE = Path(__file__).resolve().parents[1]
SCRIPTS = HERE / "scripts"
CLOSED = SCRIPTS / "executable_closed-tabs.sh"
STASH = SCRIPTS / "executable_stash.sh"
SNOOZE = SCRIPTS / "executable_snooze.sh"
SETTLE = SCRIPTS / "executable_settle.sh"
NAV = SCRIPTS / "executable_nav.sh"
INBOX = SCRIPTS / "executable_inbox-nav.sh"
LIB = SCRIPTS / "inbox-view-lib.sh"
SPACES = HERE / "spaces.conf"
CONF = HERE / "tmux.conf.tmpl"
TMUX = shutil.which("tmux")
LIFE = "sleep 600"
HIDDEN = "agents tasks stash scratch btop-popup pending"
NAV_LIVE = "#{HOME}/.config/tmux/scripts/nav.sh"


def agent_ui():
    env = os.environ.get("AGENT_UI_BIN")
    if env:
        return env
    for kind in ("debug", "release"):
        p = HERE / "agent-ui" / "target" / kind / "agent-ui"
        if p.exists():
            return str(p)
    return None


AGENT_UI = agent_ui()
AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
    "~/.cache/agent-state/target/release/agent-status")


def nav_lines():
    keep = lambda l: "scripts/nav.sh" in l and l.startswith(("set-hook", "bind-key"))
    return [l.replace(NAV_LIVE, f"bash {NAV}") for l in CONF.read_text().splitlines() if keep(l)]


def on_line(prefix):
    """spaces.conf's on-branch line starting with `prefix` (the first)."""
    text = SPACES.read_text()
    on = text[:text.index("\n%else\n")].splitlines()
    return next(l for l in on if l.startswith(prefix))


class Lib(unittest.TestCase):
    """inbox-view-lib.sh's rule is the sidebar's (bands::View::of): trimmed,
    any case."""

    def test_the_rule(self):
        for v, want in (("inbox", 0), (" Inbox ", 0), ("INBOX", 0), ("spaces", 1), ("", 1), ("inboxx", 1)):
            r = subprocess.run(["/bin/bash", "-c", f'. "{LIB}"; inbox_view_is "$1"', "x", v])
            self.assertEqual(r.returncode, want, repr(v))

    def test_scripts_parse_under_bash_3_2(self):
        for f in (INBOX, NAV, CLOSED, STASH, SETTLE, LIB, SCRIPTS / "executable_agent-launch.sh"):
            r = subprocess.run(["/bin/bash", "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, (f, r.stderr))


@unittest.skipUnless(TMUX and shutil.which("jq") and AGENT_UI, "tmux / jq / a built agent-ui needed")
class InboxKeys(unittest.TestCase):
    def setUp(self):
        self.sock = "inbox-keys-" + uuid.uuid4().hex[:12]
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="inbox-keys-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        sockdir = tempfile.mkdtemp(prefix="ik-", dir="/private/tmp")
        self.addCleanup(shutil.rmtree, sockdir, True)
        bin_ = Path(self.tmp, "bin")
        bin_.mkdir()
        for name, body in (("ai-exec", "exit 1"), ("notifyutil", "exit 0")):
            (bin_ / name).write_text(f"#!/bin/sh\n{body}\n")
            (bin_ / name).chmod(0o755)
        py = bin_ / "python3"
        py.symlink_to(os.path.realpath(sys.executable))
        self.notes = Path(self.tmp, "notify.log")
        self.notifier = Path(self.tmp, "notify.sh")
        self.notifier.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> "{self.notes}"\n')
        self.notifier.chmod(0o755)
        self.wrapper = Path(self.tmp, "closed-tabs.sh")
        self.wrapper.write_text(f'#!/bin/sh\nexec bash "{CLOSED}" "$@"\n')
        self.wrapper.chmod(0o755)
        stash_self = Path(self.tmp, "stash-self")
        stash_self.write_text(f'#!/bin/sh\nexec bash "{STASH}" "$@"\n')
        stash_self.chmod(0o755)
        self.space_log = Path(self.tmp, "space.log")
        Path(self.tmp, "space.sh").write_text(f'printf "%s\\n" "$*" >> "{self.space_log}"\n')
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "AGENT_UI_TMUX_SOCKET", "INBOX_VIEW_TMUX", "NAV_SH", "INBOX_NAV_SH")}
        self.env.update(TERM="xterm-256color", HOME=self.tmp, TMPDIR=self.tmp + "/", TMUX_TMPDIR=sockdir,
                        XDG_STATE_HOME=os.path.join(self.tmp, "state"), AGENT_FOCUS_NOTICE="",
                        AGENT_STATE_NOTICE="", NOTIFY_SH=str(self.notifier), NOTIFY_TMUX="true",
                        CLOSED_TABS_SH=str(self.wrapper), INBOX_AGENT_UI=AGENT_UI,
                        STASH_SH=str(STASH), STASH_SELF=str(stash_self), STASH_LOG=os.path.join(self.tmp, "stash.log"),
                        STASH_NO_DESCRIBE="1", SNOOZE_SH=str(SNOOZE),
                        AGENT_SPAWN_BIN=os.path.join(self.tmp, "no-agent-spawn"),
                        AGENT_UI_NO_INSIGHT="1",
                        PATH=f"{bin_}:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin")
        self.procs = []
        self.addCleanup(self.reap)
        self.main = self.space("main", 0)
        self.path = self.t("display", "-p", "#{socket_path}")
        self.env["STASH_ALLOW_SOCKET"] = self.path
        for opt, val in (("exit-empty", "off"), ("@spaces", "on"), ("@space_hidden_sessions", HIDDEN),
                         ("@space_sh", f"bash {self.tmp}/space.sh"), ("@notify_sh", str(self.notifier)),
                         ("@sidebar_view", "inbox"), ("@inbox_nav_sh", f"bash {INBOX}")):
            self.t("set", "-g", opt, val)
        self.t("set-environment", "-g", "STASH_ALLOW_SOCKET", self.path)
        conf = Path(self.tmp, "nav.conf")
        conf.write_text("\n".join(nav_lines()) + "\n")
        self.t("source-file", str(conf))
        attach = f"env -u TMUX -u TMUX_PANE tmux -L {self.sock} -f /dev/null attach -t main"
        self.t("new-session", "-d", "-s", "host", "-x", "120", "-y", "40", attach)
        self.t("set", "-t", "host", "@space_hidden", "1")
        self.client = self.wait(lambda: self.t("list-clients", "-F", "#{client_name}"))
        self.wait(lambda: self.hist().get("cur", [""])[0].endswith(self.main[0]), True)

    # -- harness ---------------------------------------------------------
    def t(self, *args):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def reap(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
            p.wait()
        subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "kill-server"], env=self.env,
                       capture_output=True, timeout=10)

    def wait(self, f, want=None, timeout=6.0):
        end = time.time() + timeout
        while True:
            v = f()
            if (v == want) if want is not None else v:
                return v
            if time.time() > end:
                self.fail(f"timed out: last {v!r}, want {want!r}")
            time.sleep(0.05)

    def space(self, name, tabs):
        """A session whose first window is its home: (home window, home pane)."""
        if name == "main":
            self.t("new-session", "-d", "-s", "main", "-x", "120", "-y", "38", "-c", self.tmp, LIFE)
        else:
            self.t("new-session", "-d", "-s", name, "-c", self.tmp, LIFE)
        home = self.t("display", "-p", "-t", f"={name}:", "#{window_id}")
        pane = self.t("display", "-p", "-t", f"={name}:", "#{pane_id}")
        self.t("set", "-w", "-t", home, "@space_home", "1")
        self.t("set", "-p", "-t", pane, "@space_home_pane", "1")
        return home, pane

    def agent(self, session, ago, title, state="idle", cwd=None):
        """An idle agent tab (no real agent: `sleep`), its state `ago` seconds old."""
        w = self.t("new-window", "-d", "-t", f"={session}:", "-P", "-F", "#{window_id}",
                   "-c", cwd or self.tmp, LIFE)
        for k, v in (("@agent_state", state), ("@agent_since", f"{int(time.time()) - ago} {state}"),
                     ("@agent_summary", title)):
            self.t("set", "-w", "-t", w, k, v)
        return w

    def shell_tab(self, session):
        """A plain idle shell: what a park takes."""
        w = self.t("new-window", "-d", "-t", f"={session}:", "-P", "-F", "#{window_id}", "/bin/zsh -f")
        self.wait(lambda: self.t("capture-pane", "-p", "-t", w))
        return w

    def pane(self, w):
        return self.t("display", "-p", "-t", w, "#{pane_id}")

    def script_env(self, **more):
        return dict(self.env, TMUX=f"{self.path},0,0", **more)

    def run_script(self, script, *args, **env):
        r = subprocess.run(["bash", str(script), *args], env=self.script_env(**env), capture_output=True,
                           text=True, timeout=60)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout

    def start(self, script, *args):
        p = subprocess.Popen(["bash", str(script), *args], env=self.script_env(),
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.procs.append(p)
        return p

    def where(self):
        for l in self.t("list-clients", "-F", "#{client_name}\t#{session_name}\t#{window_id}").splitlines():
            c, *rest = l.split("\t")
            if c == self.client:
                return tuple(rest)
        return None

    def go(self, w):
        """The client onto `w`, as a click would (the hooks record it)."""
        self.t("switch-client", "-c", self.client, "-t", w)
        self.wait(lambda: self.where()[1], w)
        self.wait(lambda: self.hist().get("cur", [""])[0].endswith(":" + w), True)

    def hist(self):
        out = subprocess.run(["bash", str(NAV), "show", self.client], env=self.script_env(),
                             capture_output=True, text=True, timeout=10).stdout
        h = {}
        for line in out.splitlines():
            k, _, v = line.partition(" ")
            h.setdefault(k, []).append(v)
        return h

    def seq(self):
        key = re.sub(r"[^A-Za-z0-9]", "_", self.client)
        return self.t("show", "-gqv", f"@nav_seq_{key}")

    def fresh_history(self):
        """Nothing to go back to: the history reset where the client is."""
        self.run_script(NAV, "attach", self.client)

    def order(self):
        r = subprocess.run([AGENT_UI, "order", "--client", self.client], env=self.script_env(),
                           capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split()

    def alive(self, w):
        return w in self.t("list-windows", "-a", "-F", "#{window_id}").split()

    def session_of(self, w):
        return self.t("display", "-p", "-t", w, "#{session_name}")

    def screen(self):
        return subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "capture-pane", "-p", "-t", "host:"],
                              env=self.env, capture_output=True, text=True, timeout=10).stdout

    def box(self):
        return "close space" in self.screen()

    def asks(self):
        log = Path(self.tmp, "state", "tmux-closed-tabs", "log")
        return log.read_text().count("ask-space") if log.exists() else 0

    def assert_no_box(self, settle=0.8):
        time.sleep(settle)
        self.assertFalse(self.box())
        self.assertEqual(self.asks(), 0)

    def toasts(self):
        return self.notes.read_text() if self.notes.exists() else ""

    def close(self, w):
        """prefix x's y (closed-tabs.sh close --ask-space CLIENT PANE)."""
        self.run_script(CLOSED, "close", "--ask-space", self.client, self.pane(w))
        self.wait(lambda: self.alive(w), False)

    def two_spaces(self):
        """main: A1 (10 min), A2 (20 min) and a shell S; proj: B1 (5 min)
        alone with its home. The inbox lists B1, A1, A2 (OPEN, newest
        first), then S."""
        self.proj = self.space("proj", 0)
        self.a1 = self.agent("main", 600, "alpha one")
        self.a2 = self.agent("main", 1200, "alpha two")
        self.s = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{window_id}", "-c", self.tmp, LIFE)
        self.b1 = self.agent("proj", 300, "beta one")
        self.assertEqual(self.order(), [self.b1, self.a1, self.a2, self.s])

    # -- order -----------------------------------------------------------
    def test_order_follows_the_view_and_skips_homes(self):
        self.two_spaces()
        self.t("set", "-g", "@sidebar_view", "spaces")
        self.t("set", "-g", "@strip_scope", "all")
        # By space: main's cards in window order, its shell, then proj's.
        self.assertEqual(self.order(), [self.a1, self.a2, self.s, self.b1])
        self.assertNotIn(self.main[0], self.order())
        r = subprocess.run([AGENT_UI, "order", "--client", self.client, "--json"], env=self.script_env(),
                           capture_output=True, text=True, timeout=10)
        self.assertIn(f'"window":"{self.b1}","session":"proj","band":"space"', r.stdout)

    # -- close -----------------------------------------------------------
    def test_inbox_close_lands_on_the_tab_it_came_from_across_spaces_and_never_asks(self):
        self.two_spaces()
        self.go(self.a2)
        self.go(self.a1)
        self.go(self.b1)                      # came from main's A1
        before = int(self.seq())
        self.close(self.b1)
        self.assertEqual(self.where(), ("main", self.a1))
        self.assert_no_box()                  # proj is its home alone: no box in the inbox
        self.assertEqual(self.t("list-windows", "-t", "=proj", "-F", "#{window_id}"), self.proj[0])
        # ONE ordinary move: one history write, the closed tab left behind.
        self.assertEqual(int(self.seq()), before + 1)
        h = self.hist()
        self.assertEqual(h["cur"][0].split(":")[1], self.a1)
        self.assertEqual(h["prev"][0].split(":")[1], self.b1)
        # The double-tap: the closed tab is dead, so it is the one before the landing.
        self.run_script(NAV, "last", self.client)
        self.wait(lambda: self.where()[1], self.a2)
        self.run_script(NAV, "last", self.client)
        self.wait(lambda: self.where()[1], self.a1)

    def test_with_no_history_the_next_row_else_the_one_before(self):
        self.two_spaces()
        self.go(self.a1)
        self.fresh_history()
        self.assertEqual(self.run_script(INBOX, "pick", self.client, self.a1).strip(), self.a2)
        self.close(self.a1)
        self.assertEqual(self.where(), ("main", self.a2))
        # The last row: the one before it.
        self.go(self.s)
        self.fresh_history()
        self.close(self.s)
        self.assertEqual(self.where(), ("main", self.a2))
        self.assert_no_box()

    def test_by_space_close_is_todays(self):
        self.two_spaces()
        self.t("set", "-g", "@sidebar_view", "spaces")
        self.go(self.a1)
        self.go(self.b1)
        p = self.start(CLOSED, "close", "--ask-space", self.client, self.pane(self.b1))
        # As before: tmux lands it, the emptied space asks, on its home.
        self.wait(self.box)
        self.wait(self.asks, 1)
        self.assertEqual(self.where(), ("proj", self.proj[0]))
        self.t("send-keys", "-t", "host:", "Escape")
        self.wait(self.box, False)
        p.wait(timeout=5)
        self.assertEqual(self.where(), ("proj", self.proj[0]))

    def test_closing_a_tab_not_on_screen_moves_nobody(self):
        self.two_spaces()
        self.go(self.a1)
        self.close(self.b1)                   # the menu's x on proj's last tab
        self.assertEqual(self.where(), ("main", self.a1))
        self.assert_no_box()
        self.close(self.a2)
        self.assertEqual(self.where(), ("main", self.a1))

    def test_prefix_x_y_lands_through_the_real_binding(self):
        self.two_spaces()
        scripts = Path(self.tmp, ".config", "tmux", "scripts")
        scripts.mkdir(parents=True)
        shutil.copy(self.wrapper, scripts / "closed-tabs.sh")
        conf = Path(self.tmp, "x.conf")
        conf.write_text(on_line("bind x ") + "\n")
        self.t("source-file", str(conf))
        self.go(self.a2)
        self.go(self.b1)
        self.t("send-keys", "-K", "-c", self.client, "C-b", "x")
        self.wait(lambda: "Close" in self.screen())
        self.t("send-keys", "-K", "-c", self.client, "y")
        self.wait(lambda: self.alive(self.b1), False)
        self.wait(lambda: self.where(), ("main", self.a2))
        self.assert_no_box()

    # -- park, snooze ------------------------------------------------------
    def test_park_and_snooze_land_the_same_way(self):
        self.two_spaces()
        b2, b3 = self.shell_tab("proj"), self.shell_tab("proj")
        self.go(self.a1)
        self.go(b2)
        self.run_script(STASH, "stash", b2)
        self.assertEqual(self.session_of(b2), "stash")
        self.assertEqual(self.where(), ("main", self.a1))
        self.go(self.a2)
        self.go(b3)
        self.run_script(SNOOZE, "apply-text", "-c", self.client, "--ask-space", "1h", f"w:{b3}")
        self.assertEqual(self.session_of(b3), "stash")
        self.assertEqual(self.where(), ("main", self.a2))
        self.assert_no_box()

    # -- settle ------------------------------------------------------------
    @unittest.skipUnless(os.access(AGENT_STATUS, os.X_OK), "agent-status not built")
    def test_settle_with_nothing_returned_lands_by_the_inbox_rule(self):
        self.two_spaces()
        self.go(self.a2)
        self.go(self.b1)
        sessions = Path(self.tmp, "claude-sessions")
        sessions.mkdir()
        self.run_script(SETTLE, "settle", "--client", self.client, "--window", self.b1,
                        AGENT_STATUS_BIN=AGENT_STATUS, AGENT_STATUS_CLAUDE_SESSIONS=str(sessions),
                        AGENT_PAUSE_STATE_DIR=os.path.join(self.tmp, "agent-pause"), AGENT_STATUS_NOTICE="")
        self.assertFalse(self.alive(self.b1))
        self.assertEqual(self.where(), ("main", self.a2))
        self.assertIn("settled beta one", self.toasts())
        self.assert_no_box()

    @unittest.skipUnless(os.access(AGENT_STATUS, os.X_OK), "agent-status not built")
    def test_settle_when_every_returned_row_vanishes_is_no_move(self):
        # Two returned tabs listed, both gone by the jump (agent-jump exit 3):
        # nothing moved, so the close still lands by the inbox rule.
        self.two_spaces()
        self.go(self.a2)
        self.go(self.b1)
        jump = Path(self.tmp, "agent-jump.sh")
        jump.write_text('case "$1" in\n'
                        '  list) printf "@998\\tmain\\tx\\tdone\\n@999\\tmain\\ty\\tdone\\n" ;;\n'
                        '  jump) exit 3 ;;\n'
                        'esac\n')
        sessions = Path(self.tmp, "claude-sessions")
        sessions.mkdir()
        self.run_script(SETTLE, "settle", "--client", self.client, "--window", self.b1,
                        AGENT_JUMP_SH=str(jump),
                        AGENT_STATUS_BIN=AGENT_STATUS, AGENT_STATUS_CLAUDE_SESSIONS=str(sessions),
                        AGENT_PAUSE_STATE_DIR=os.path.join(self.tmp, "agent-pause"), AGENT_STATUS_NOTICE="")
        self.assertFalse(self.alive(self.b1))
        self.assertEqual(self.where(), ("main", self.a2))
        self.assert_no_box()

    # -- ⌥L / ⌥H -----------------------------------------------------------
    def test_option_l_and_h_walk_the_inbox_across_spaces_and_wrap(self):
        self.two_spaces()
        conf = Path(self.tmp, "lh.conf")
        conf.write_text(on_line("bind -n M-l ") + "\n" + on_line("bind -n M-h ") + "\n")
        self.t("source-file", str(conf))
        rows = self.order()
        self.go(self.main[0])                 # a home is no row: ⌥L starts at the first
        for want in rows + rows[:1]:
            self.t("send-keys", "-K", "-c", self.client, "M-l")
            self.wait(lambda: self.where()[1], want)
        for want in [rows[-1]] + rows[::-1]:
            self.t("send-keys", "-K", "-c", self.client, "M-h")
            self.wait(lambda: self.where()[1], want)
        self.go(self.main[0])
        self.t("send-keys", "-K", "-c", self.client, "M-h")
        self.wait(lambda: self.where()[1], rows[-1])
        # The by-space view: today's step, this space's agents only.
        self.t("set", "-g", "@sidebar_view", "spaces")
        self.t("set", "-g", "@space_sh", f"bash {SCRIPTS / 'executable_space.sh'}")
        self.go(self.a1)
        self.t("send-keys", "-K", "-c", self.client, "M-l")
        self.wait(lambda: self.where()[1], self.a2)
        self.t("send-keys", "-K", "-c", self.client, "M-l")
        self.wait(lambda: self.where()[1], self.a1)

    def test_step_latency(self):
        self.two_spaces()
        self.go(self.a1)
        runs = []
        for _ in range(8):
            t0 = time.monotonic()
            self.run_script(INBOX, "step", "next", self.client)
            runs.append(time.monotonic() - t0)
        runs.sort()
        print(f"\ninbox-nav.sh step: median {runs[len(runs) // 2] * 1000:.0f} ms, max {runs[-1] * 1000:.0f} ms",
              file=sys.stderr)
        self.assertLess(runs[len(runs) // 2], 0.25)

    # -- ⌘R (prefix k) -----------------------------------------------------
    def test_cmd_r_from_a_desk_tab_and_from_a_hidden_session(self):
        self.t("set", "-g", "default-shell", "/bin/sh")
        self.t("set", "-g", "default-command", "exec sleep 600")
        desk_log = Path(self.tmp, "desk.log")
        stub = Path(self.tmp, "desk-new.sh")
        stub.write_text(f'printf "%s\\n" "$*" >> "{desk_log}"\n')
        self.t("set", "-g", "@desk_sh", f"bash {stub}")
        conf = Path(self.tmp, "k.conf")
        conf.write_text(on_line("bind k ") + "\n")
        self.t("source-file", str(conf))
        os.makedirs(os.path.join(self.tmp, "desk", "2026-12-07-t1"))
        d = self.agent("main", 60, "a desk ask", cwd=os.path.join(self.tmp, "desk", "2026-12-07-t1"))
        self.go(d)
        before = self.t("list-windows", "-a", "-F", "#{window_id}").split()
        self.t("send-keys", "-K", "-c", self.client, "C-b", "k")
        self.wait(lambda: desk_log.exists() and desk_log.read_text(), f"--switch --client {self.client}\n")
        self.assertEqual(self.t("list-windows", "-a", "-F", "#{window_id}").split(), before)
        # A hidden session: refused with a toast, nothing made.
        self.t("new-session", "-d", "-s", "agents", "-c", self.tmp, LIFE)
        self.t("set", "-t", "agents", "@space_hidden", "1")
        self.t("switch-client", "-c", self.client, "-t", "agents")
        self.wait(lambda: self.where()[0], "agents")
        before = self.t("list-windows", "-a", "-F", "#{window_id}").split()
        self.t("send-keys", "-K", "-c", self.client, "C-b", "k")
        self.wait(lambda: "space: not a space · no new tab here" in self.toasts(), True)
        time.sleep(0.3)
        self.assertEqual(self.t("list-windows", "-a", "-F", "#{window_id}").split(), before)
        # Anywhere else: as before, a tab after this one, landed on.
        a = self.agent("main", 60, "plain")
        self.go(a)
        before = set(self.t("list-windows", "-a", "-F", "#{window_id}").split())
        self.t("send-keys", "-K", "-c", self.client, "C-b", "k")
        new = self.wait(lambda: set(self.t("list-windows", "-a", "-F", "#{window_id}").split()) - before)
        (w,) = new
        self.assertEqual(self.session_of(w), "main")
        self.wait(lambda: self.where()[1], w)
        self.assertEqual(desk_log.read_text().count("\n"), 1)

    # -- review round 1 ------------------------------------------------------
    def second_client(self):
        """Another nested client, from a pane of a hidden `host2`, on main."""
        before = set(self.t("list-clients", "-F", "#{client_name}").split())
        attach = f"env -u TMUX -u TMUX_PANE tmux -L {self.sock} -f /dev/null attach -t main"
        self.t("new-session", "-d", "-s", "host2", "-x", "120", "-y", "40", attach)
        self.t("set", "-t", "host2", "@space_hidden", "1")
        new = self.wait(lambda: set(self.t("list-clients", "-F", "#{client_name}").split()) - before)
        (c,) = new
        return c

    def where_of(self, c):
        for l in self.t("list-clients", "-F", "#{client_name}\t#{session_name}\t#{window_id}").splitlines():
            n, *rest = l.split("\t")
            if n == c:
                return tuple(rest)

    def set_hist(self, c, cur, prev):
        """c's history: on `cur`, having come from `prev` (both main's)."""
        sid = self.t("display", "-p", "-t", "=main:", "#{session_id}")
        key = re.sub(r"[^A-Za-z0-9]", "_", c)
        self.t("set", "-g", f"@nav_{key}", f"{sid}:{cur}|{sid}:{prev}||{sid}:{prev}")
        self.t("set", "-g", f"@nav_seq_{key}", "100")

    def test_two_clients_on_one_session_do_not_drag_each_other(self):
        self.two_spaces()
        other = self.second_client()
        self.t("select-window", "-t", self.a1)
        self.wait(lambda: (self.where()[1], self.where_of(other)[1]), (self.a1, self.a1))
        time.sleep(0.5)                       # the hooks' own writes first
        # Both on main:A1 (one current window per session): this client came
        # from S, the other from A2.
        self.set_hist(self.client, self.a1, self.s)
        self.set_hist(other, self.a1, self.a2)
        self.run_script(CLOSED, "close", "--ask-space", self.client, self.pane(self.a1))
        self.wait(lambda: self.alive(self.a1), False)
        # The PRESSING client lands first, on its own tab; the other one moved
        # with it (same session) and is then left alone, not landed again.
        self.assertEqual(self.where(), ("main", self.s))
        self.assertEqual(self.where_of(other), ("main", self.s))
        h = self.hist()
        self.assertEqual((h["cur"][0].split(":")[1], h["prev"][0].split(":")[1]), (self.s, self.a1))

    def test_a_split_tab_keeps_its_client(self):
        self.two_spaces()
        self.go(self.a2)
        self.go(self.a1)
        p2 = self.t("split-window", "-d", "-t", self.a1, "-P", "-F", "#{pane_id}", LIFE)
        self.run_script(CLOSED, "close", "--ask-space", self.client, p2)
        self.assertEqual(self.where(), ("main", self.a1))
        p2 = self.t("split-window", "-d", "-t", self.a1, "-P", "-F", "#{pane_id}", LIFE)
        self.run_script(CLOSED, "close-family", "--ask-space", self.client, p2)
        self.assertTrue(self.alive(self.a1))
        self.assertEqual(self.where(), ("main", self.a1))
        self.assert_no_box()

    def test_a_tab_that_stays_gets_its_client_back(self):
        self.two_spaces()
        self.go(self.a2)
        self.go(self.b1)
        landed = self.run_script(INBOX, "land", "--client", self.client, self.b1)
        self.assertEqual(self.where(), ("main", self.a2))
        self.assertEqual(landed.strip().split("\x1f"), [self.client, self.b1, self.a2])
        # The close was refused after all: back on it, one ordinary move.
        self.run_script(INBOX, "unland", landed)
        self.wait(lambda: self.where(), ("proj", self.b1))
        # Gone (closed) or moved on since: nobody is pulled back.
        landed = self.run_script(INBOX, "land", self.b1)
        self.go(self.s)
        self.run_script(INBOX, "unland", landed)
        time.sleep(0.3)
        self.assertEqual(self.where(), ("main", self.s))

    def test_nav_quiet_last_says_when_every_try_lost(self):
        self.two_spaces()
        self.go(self.a2)
        self.go(self.a1)
        fake = Path(self.tmp, "fakebin")
        fake.mkdir()
        (fake / "tmux").write_text(f'#!/bin/sh\ncase "$1" in if-shell) echo NAV-CAS-FAIL; exit 0 ;; esac\nexec {TMUX} "$@"\n')
        (fake / "tmux").chmod(0o755)
        env = dict(PATH=f"{fake}:{self.env['PATH']}", NAV_MAX_RACES="2")
        r = subprocess.run(["bash", str(NAV), "last", self.client, "--quiet"], env=self.script_env(**env),
                           capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 3, r.stderr)
        r = subprocess.run(["bash", str(NAV), "last", self.client], env=self.script_env(**env),
                           capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)     # plain last: as always
        self.assertEqual(self.where(), ("main", self.a1))

    def test_a_hung_agent_ui_falls_through_to_tmux(self):
        self.two_spaces()
        hung = Path(self.tmp, "hung-agent-ui")
        hung.write_text("#!/bin/sh\nexec sleep 30\n")
        hung.chmod(0o755)
        self.go(self.a1)
        self.fresh_history()                  # nothing to go back to: the order is asked
        t0 = time.monotonic()
        r = subprocess.run(["bash", str(CLOSED), "close", "--ask-space", self.client, self.pane(self.a1)],
                           env=self.script_env(INBOX_AGENT_UI=str(hung)), capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertLess(time.monotonic() - t0, 4.0)
        self.assertFalse(self.alive(self.a1))
        self.assertEqual(self.where()[0], "main")   # where tmux put it


if __name__ == "__main__":
    unittest.main()
