"""Keys that say at once that they heard him: prefix r (reload), prefix C-s
(save the layout), ⌘Q's press count (WezTerm) and prefix u's usage preview.

The reload and the save are pressed for real: the REAL tmux.conf (rendered
with a throwaway HOME, as test_keys_catalog loads it) on a private server in
its own TMUX_TMPDIR, with a nested client that gets the keys. No script of
Mack's is in that HOME but notify.sh and conf-reload.sh, and a stand-in for
the save. WezTerm is
never run: its Lua is checked by luac and its shell text run by /bin/sh
against the private server. Run with unittest or pytest.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import unittest

import test_keys_catalog as kc   # module only: the real-config server

HERE = kc.HERE
SCRIPTS = HERE / "scripts"
WEZTERM = HERE.parent / "wezterm" / "wezterm.lua.tmpl"
USAGE = SCRIPTS / "codexbar-usage-key.sh"
TMUX = kc.TMUX
LUAC = shutil.which("luac")
BREW = "/opt/homebrew"


class Pressed(kc.Live):
    """kc.Live's server, its config also where prefix r reads it, and a
    client to press keys on. (Its own tests are not run again here.)"""

    def setUp(self):
        super().setUp()
        self.home = Path(self.tmp) / "home"
        self.state = Path(self.tmp) / "state"
        self.conf = self.home / ".config" / "tmux"
        shutil.copytree(Path(self.tmp) / "conf", self.conf)
        (self.conf / "scripts").mkdir()
        # Every script and program the config names, doing nothing: a missing
        # one would open view mode over the pane the keys go to.
        names = [str(self.conf / "scripts" / re.sub(r"^executable_", "", p.name)) for p in SCRIPTS.iterdir() if p.is_file()]
        names += [str(self.home / ".local" / "bin" / n) for n in ("cua-notch-visit", "agent-status")]
        names += [str(self.home / ".tmux" / "plugins" / "tpm" / "tpm")]
        for n in names:
            os.makedirs(os.path.dirname(n), exist_ok=True)
            Path(n).write_text("#!/bin/sh\nexit 0\n")
            os.chmod(n, 0o755)
        for n in ("notify.sh", "conf-reload.sh"):      # the real ones
            shutil.copy(SCRIPTS / ("executable_" + n), self.conf / "scripts" / n)
            os.chmod(self.conf / "scripts" / n, 0o755)
        for k, v in (("XDG_STATE_HOME", str(self.state)), ("AGENT_FOCUS_NOTICE", "")):
            self.t("set-environment", "-g", k, v)
        self.t("new-session", "-d", "-s", "host", "-x", "120", "-y", "40",
               f"env -u TMUX -u TMUX_PANE {TMUX} -L {self.sock} -f /dev/null attach -t main")
        self.wait(lambda: self.t("list-clients", "-F", "#{session_name}").strip() == "main")
        self.t("set", "-g", "display-time", "3000")
        # The first load (above, no scripts yet) left its errors on the panes.
        for _ in range(3):
            time.sleep(0.2)
            for pane in self.t("list-panes", "-a", "-f", "#{pane_in_mode}", "-F", "#{pane_id}").split():
                self.t("send-keys", "-t", pane, "-X", "cancel")

    def wait(self, f, timeout=8.0):
        end = time.time() + timeout
        while time.time() < end:
            v = f()
            if v:
                return v
            time.sleep(0.03)
        self.fail("timed out; said: %s" % self.said())

    def press(self, *keys):
        self.t("send-keys", "-t", "host:", *keys)

    def said(self):
        log = self.state / "tmux-notify" / "log"
        return [l.split("\t")[3] for l in log.read_text().splitlines()] if log.exists() else []

    def mode(self):
        return self.t("display", "-p", "-t", "main:", "#{pane_mode}").strip()


# unittest and pytest would run the parents' tests again through the import.
for _n in [n for n in dir(kc.Live) if n.startswith("test_")]:
    setattr(Pressed, _n, None)


@unittest.skipIf(TMUX is None, "no tmux")
class Reload(Pressed):
    def test_the_rendered_config_parses(self):
        for name in ("tmux.conf", "spaces.conf"):
            r = self.t("source-file", "-n", str(self.conf / name), check=False)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""), name)

    def edit(self, name, extra):
        """NAME with EXTRA at its end; the old text back after the test."""
        f = self.conf / name
        self.good.setdefault(name, f.read_text())
        f.write_text(self.good[name] + "\n" + extra + "\n")

    def reload(self, *keys):
        """Press it; what was said until the outcome (a message per press)."""
        before = len(self.said())
        self.press("C-s", "r")
        self.wait(lambda: len(self.said()) >= before + 2)
        time.sleep(0.2)
        self.assertEqual(self.mode(), "")       # never view mode over his pane
        said = self.said()[before:]
        self.assertEqual(said[0], "reloading tmux config…")
        return said[1:]

    def setUp(self):
        super().setUp()
        self.good = {}

    def test_reload_says_so_at_once_and_when_done_every_time(self):
        # Something slow in it, whose output is no error: the first toast is
        # up meanwhile.
        self.edit("tmux.conf", "run-shell \"sleep 0.6; echo hello; echo '/x:1: hi' >&2\"")
        for n in (1, 2):
            self.press("C-s", "r")
            self.wait(lambda: self.said()[2 * n - 2:] == ["reloading tmux config…"])
            self.wait(lambda: self.said()[2 * n - 2:] == ["reloading tmux config…", "config reloaded"])
            time.sleep(0.2)
        self.assertEqual(self.mode(), "")
        self.assertEqual(len(self.said()), 4)

    def test_every_kind_of_error_is_said_and_never_reloaded(self):
        for name, extra, want in (
                ("tmux.conf", "if -F 1 {", r"tmux\.conf:\d+: syntax error"),
                ("spaces.conf", "if -F 1 {", r"spaces\.conf:\d+: syntax error"),
                ("agent-pause.conf", "if -F 1 {", r"agent-pause\.conf:\d+: syntax error"),
                ("agent-pause.conf", "nosuchcmd x", r"agent-pause\.conf:\d+: unknown command: nosuchcmd"),
                ("tmux.conf", "nosuchcmd x", r"tmux\.conf:\d+: unknown command: nosuchcmd"),
                ("tmux.conf", "set -g not-an-option 1", r"invalid option: not-an-option"),
                ("spaces.conf", "if -F 1 { set -g not-an-option 1 }", r"invalid option: not-an-option"),
                ("tmux.conf", 'run-shell -C "set -g not-an-option 1"', r"invalid option: not-an-option"),
                ("tmux.conf", 'run-shell "echo out; exit 3"', r"'echo out; exit 3' returned 3"),
                ("tmux.conf", "set -g not-an-option 1\nset -g nor-this 1\nset -g status maybe",
                 r"invalid option: not-an-option · \+2 more"),
                # A run-shell that works after it: tmux's exit status is 0 again.
                ("tmux.conf", "set -g not-an-option 1\nrun-shell true", r"invalid option: not-an-option"),
                ("tmux.conf", "run-shell 'exit 3'\nrun-shell true", r"'exit 3' returned 3"),
                # Said literally: neither a format nor strftime.
                ("tmux.conf", "set -g status '#{pid}%H'", r"unknown value: #\{pid\}%H")):
            self.edit(name, extra)
            for _ in range(2 if name == "agent-pause.conf" else 1):     # a second press says it again
                [got] = self.reload()
                self.assertRegex(got, "^config error: " + want + "$", (name, extra))
            (self.conf / name).write_text(self.good[name])
        self.assertEqual(self.reload(), ["config reloaded"])

    def test_the_error_is_an_error_toast_that_stays(self):
        # No sidebar here: tmux's message. With one: the card and its time.
        self.edit("tmux.conf", "set -g not-an-option 1")
        self.reload()
        self.assertIn("config error: invalid option: not-an-option", self.t("capture-pane", "-p", "-t", "host:"))
        self.t("set", "-g", "@sidebar_pids", str(os.getpid()))
        self.t("set", "-g", "@sidebar_clients", self.t("list-clients", "-F", "#{client_name}"))
        self.t("set", "-gu", "@toast")
        self.reload()
        rec = self.t("show", "-gqv", "@toast").split("\x1e")[-1].split("\t")
        self.assertEqual(rec[2:4] + rec[5:6], ["error", "15", "config error: invalid option: not-an-option"])

    def test_two_quick_presses_run_one_after_the_other(self):
        log = os.path.join(self.tmp, "order")
        self.edit("tmux.conf", f"run-shell 'echo start >>{log}; sleep 0.5; echo end >>{log}'")
        self.press("C-s", "r")
        self.press("C-s", "r")
        self.wait(lambda: self.said().count("config reloaded") == 2)
        self.assertEqual(Path(log).read_text().split(), ["start", "end"] * 2)
        self.assertEqual(len(self.said()), 4)

    def test_the_command_line_loads_what_the_key_loaded(self):
        # The old key ran source-file in its own queue, with a client and a
        # current pane: the same options, keys and hooks come out of both.
        def state():
            return {w: self.t(*w.split()) for w in
                    ("show -g", "show -s", "show -gw", "show -w -t main:", "show -t main:", "list-keys", "show-hooks -g")}
        self.t("bind", "-T", "prefix", "F12", "source-file", str(self.conf / "tmux.conf"), ";", "set", "-g", "@keyed", "1")
        self.press("C-s", "F12")
        self.wait(lambda: self.t("show", "-gqv", "@keyed") == "1")
        time.sleep(0.5)
        keyed = state()
        self.assertEqual(self.reload(), ["config reloaded"])
        time.sleep(0.5)
        cli = state()
        for what in keyed:
            self.assertEqual(cli[what].splitlines(), keyed[what].splitlines(), what)


@unittest.skipIf(TMUX is None, "no tmux")
class Save(Pressed):
    def test_the_key_neither_blocks_nor_opens_view_mode(self):
        save = self.conf / "scripts" / "resurrect-save.sh"
        save.write_text("#!/bin/sh\necho noise; echo noise >&2; sleep 1.5; touch '%s/saved'; exit 3\n" % self.tmp)
        save.chmod(0o755)
        t0 = time.time()
        self.press("C-s", "C-s")
        self.press("C-s", "c")          # the next key is not held up
        self.wait(lambda: len(self.t("list-windows", "-t", "main").splitlines()) > 1, timeout=1.2)
        self.assertLess(time.time() - t0, 1.3)
        self.wait(lambda: os.path.exists(os.path.join(self.tmp, "saved")))
        time.sleep(0.3)
        self.assertEqual({l for l in self.t("list-panes", "-s", "-t", "main", "-F", "#{pane_mode}").split() if l}, set())


@unittest.skipIf(TMUX is None, "no tmux")
class Quit(Pressed):
    """⌘Q's toast: the shell text of wezterm.lua.tmpl, run as WezTerm runs it."""

    def script(self):
        text = WEZTERM.read_text().replace("{{ .homebrew_prefix }}", BREW)
        return re.search(r"local QUIT_TOAST = \[\[\n(.*?)\]\]", text, re.S).group(1)

    def quit_press(self, n, tty, env=None, notify=None):
        e = dict({"HOME": str(self.home), "PATH": "/usr/bin:/bin", "TMUX_TMPDIR": self.env["TMUX_TMPDIR"],
                  "XDG_STATE_HOME": str(self.state), "AGENT_FOCUS_NOTICE": ""}, **(env or {}))
        # WezTerm's server is the default socket; here, this one.
        body = self.script().replace("tmux display-message", f"tmux -L {self.sock} display-message") \
            .replace("tmux set-option", f"tmux -L {self.sock} set-option")
        e["NOTIFY_TMUX"] = f"tmux -L {self.sock}"
        return subprocess.run(["/bin/sh", "-c", body, "quit-toast", str(n), "5", "1.5", tty,
                               notify or str(self.conf / "scripts" / "notify.sh")],
                              env=e, capture_output=True, text=True, timeout=10)

    def test_one_card_that_counts(self):
        client = self.t("list-clients", "-F", "#{client_name}").strip()
        # A live sidebar for this client (this process's pid), one other toast up.
        self.t("set", "-g", "@sidebar_pids", str(os.getpid()))
        self.t("set", "-g", "@sidebar_clients", client)
        rec = "\t".join(["1", str(int(time.time() * 1000)), "info", "60", client, "other", ""])
        self.t("set", "-g", "@toast", rec)
        self.t("set", "-g", "@toast_seq", "1")
        for n in (1, 2, 3):
            r = self.quit_press(n, client)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        recs = [x.split("\t") for x in self.t("show", "-gqv", "@toast").strip("\n").split("\x1e")]
        self.assertEqual([x[5] for x in recs], ["other", "⌘Q 3 of 5 — keep pressing to quit"])
        self.assertEqual((recs[1][3], recs[1][4]), ("1.5", client))
        # A pane that is no tmux client: still said.
        self.quit_press(4, "/dev/ttys999")
        self.assertEqual(self.said()[-1], "⌘Q 4 of 5 — keep pressing to quit")

    def test_no_tmux_or_no_notify_is_silent(self):
        r = self.quit_press(2, "", env={"TMUX_TMPDIR": self.tmp})
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertEqual(self.said(), [])
        self.assertEqual([p for p in os.listdir(self.tmp) if p.startswith("tmux-") and
                          os.listdir(os.path.join(self.tmp, p))], [])     # and no server was started
        r = self.quit_press(2, "", notify="/nonexistent/notify.sh")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))


class WeztermShape(unittest.TestCase):
    @unittest.skipIf(LUAC is None, "no luac")
    def test_the_rendered_lua_parses(self):
        text = WEZTERM.read_text().replace("{{ .homebrew_prefix }}", BREW)
        self.assertNotIn("{{ .", text)
        r = subprocess.run([LUAC, "-p", "-"], input=text, capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_the_press_never_blocks_the_gui(self):
        text = WEZTERM.read_text()
        guard = text[text.index("local function quit_toast"):text.index("-- ── CMD+B")]
        self.assertIn("wezterm.background_child_process, {", guard)
        self.assertNotRegex(guard, r"run_child_process|toast_notification")
        self.assertEqual(guard.count("quit_toast("), 2)   # its definition, and each counted press


@unittest.skipIf(TMUX is None, "no tmux")
class Usage(unittest.TestCase):
    """prefix u posts the sidebar's notice as the preview starts and ends."""

    def test_the_preview_posts_the_focus_notice_at_both_ends(self):
        tmp = tempfile.mkdtemp(prefix="usage-key-", dir="/tmp")
        self.addCleanup(shutil.rmtree, tmp, True)
        shutil.copy(USAGE, tmp)
        Path(tmp, "codexbar-usage-status.sh").write_text(
            f'case "$1" in --auth-required) exit 1;; --refresh) exit 0;; --publish) echo publish >>{tmp}/log;; esac\n')
        bin_ = Path(tmp, "bin")
        bin_.mkdir()
        (bin_ / "notifyutil").write_text(f'#!/bin/sh\necho "$*" >>{tmp}/log\n')
        (bin_ / "notifyutil").chmod(0o755)
        env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        env.update(TMUX_TMPDIR=tmp, PATH=f"{bin_}:{env['PATH']}", AGENT_FOCUS_NOTICE="com.example.test.focus")
        t = lambda *a: subprocess.run([TMUX, "-f", "/dev/null", *a], env=env, capture_output=True, text=True, timeout=10)
        self.assertEqual(t("new-session", "-d", "-s", "u", "sleep 60").returncode, 0)
        sock = t("display", "-p", "#{socket_path}").stdout.strip()
        self.addCleanup(lambda: subprocess.run([TMUX, "-S", sock, "kill-server"], env=env, capture_output=True))
        t("set", "-g", "@codexbar_reset_view_seconds", "1")
        r = subprocess.run(["bash", f"{tmp}/codexbar-usage-key.sh"], env=dict(env, TMUX=f"{sock},0,0"),
                           capture_output=True, text=True, timeout=10)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        note = "-p com.example.test.focus"
        read = lambda: Path(tmp, "log").read_text().splitlines()
        end = time.time() + 1
        while note not in read() and time.time() < end:
            time.sleep(0.02)
        self.assertEqual(read()[:2], ["publish", note])           # the preview, then the notice
        end = time.time() + 5
        while (t("show", "-gqv", "@codexbar_reset_preview_nonce").stdout.strip() or read()[-1] != note) and time.time() < end:
            time.sleep(0.05)
        self.assertEqual(read()[-2:], ["publish", note])          # the end of it, the same
        self.assertEqual(t("show", "-gqv", "@codexbar_reset_preview_nonce").stdout.strip(), "")


if __name__ == "__main__":
    unittest.main()
