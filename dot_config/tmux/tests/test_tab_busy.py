"""`@tab_busy` (scripts/tab-busy-lib.sh): the mark a tab wears while a script
parks, snoozes, closes, settles, sleeps or wakes it, and the "reopening …"
toast of a tab that has no row yet.

The REAL source scripts on a PRIVATE tmux server, test_closed_tabs_seam's way:
a `tmux` on PATH that pins `-L busy-<uuid> -f /dev/null`, its own short
TMUX_TMPDIR, killed in teardown; HOME, XDG_STATE_HOME and TMPDIR in a temp
dir. That wrapper also logs every set-option / move-window / kill-pane /
display-menu / display-popup and every mark it was asked for, and the notify.sh stub logs its toasts in the
same file, so the tests read one ordered list of what the user saw: marked
before the work, cleared on every way out. `notifyutil` is a stub (nothing
reaches the live sidebar), agent-status a stub that knows no agent. No agent
runs.
"""
import json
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
LIB = SCRIPTS / "tab-busy-lib.sh"
STASH = SCRIPTS / "executable_stash.sh"
CLOSED = SCRIPTS / "executable_closed-tabs.sh"
SETTLE = SCRIPTS / "executable_settle.sh"
SNOOZE = SCRIPTS / "executable_snooze.sh"
SLEEP = SCRIPTS / "executable_agent-sleep.sh"
VIEW_RS = HERE / "agent-ui" / "src" / "view.rs"
TMUX = shutil.which("tmux")
BASH = "/bin/bash"
ZSH = shutil.which("zsh") or "/bin/zsh"

TMUX_LOG = r'''#!/bin/sh
case "$1" in
    set-option|move-window|kill-pane|display-menu|display-popup) printf '%%s\n' "$*" >> '%(log)s' ;;
    # The marks: "if-shell -F -t WIN TEST COMMAND". The command, unquoted.
    if-shell) case "$6" in *@tab_busy*) printf '%%s\n' "$6" | tr -d "'" >> '%(log)s' ;; esac ;;
esac
exec '%(tmux)s' -L %(sock)s -f /dev/null "$@"
'''
NOTIFY = r'''#!/bin/sh
kind=info
while [ $# -gt 0 ]; do
    case "$1" in -k) kind=$2; shift 2 ;; -c|-t|-T|-m|-a) shift 2 ;; --) shift; break ;; *) break ;; esac
done
printf 'TOAST %%s %%s\n' "$kind" "$*" >> '%(log)s'
'''
# `batch`: one line per question, CODE TAB VALUE TAB WHY: no record of the
# window, no busy family, safe to close.
AGENT_STATUS = r'''#!/bin/sh
[ "$1" = batch ] || exit 1
while read -r _ q; do
    case "$q" in safe_to_close) printf '0\t\tyes\n' ;; *) printf '1\t\tno record\n' ;; esac
done
'''


class Constant(unittest.TestCase):
    def test_the_expiry_is_the_sidebars(self):
        m = re.search(r"const BUSY_TTL: \w+ = (\d+)", VIEW_RS.read_text())
        if not m:
            self.skipTest("agent-ui has no BUSY_TTL yet")
        sh = re.search(r"^BUSY_TTL=(\d+)$", LIB.read_text(), re.M)
        self.assertEqual(m.group(1), sh.group(1))


@unittest.skipUnless(TMUX and shutil.which("jq") and os.path.exists(ZSH), "tmux / jq / zsh not installed")
class Base(unittest.TestCase):
    def setUp(self):
        self.sock = "busy-" + uuid.uuid4().hex[:10]
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="tab-busy-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        sockdir = tempfile.mkdtemp(prefix="t.", dir="/tmp")           # short: sun_path
        self.addCleanup(shutil.rmtree, sockdir, True)
        bin_ = Path(self.tmp, "bin")
        bin_.mkdir()
        self.logf = Path(self.tmp, "log")
        self.logf.touch()
        sub = {"log": self.logf, "tmux": TMUX, "sock": self.sock}
        for name, text in (("tmux", TMUX_LOG % sub), ("notify", NOTIFY % sub),
                           ("agent-status", AGENT_STATUS), ("ai-exec", "#!/bin/sh\nexit 1\n"),
                           ("notifyutil", "#!/bin/sh\nexit 0\n"), ("none", "#!/bin/sh\nexit 0\n"),
                           ("stash-self", f'#!/bin/sh\nexec bash "{STASH}" "$@"\n')):
            (bin_ / name).write_text(text)
            (bin_ / name).chmod(0o755)
        (bin_ / "python3").symlink_to(os.path.realpath(sys.executable))
        self.hist = Path(self.tmp, "state", "tmux-closed-tabs", "history.jsonl")
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "TAB_BUSY_OWNED", "TAB_BUSY_WINS",
                                 "TAB_REOPEN_SAID")}
        self.env.update(PATH=f"{bin_}:{self.env.get('PATH', '/usr/bin:/bin')}", HOME=self.tmp,
                        XDG_STATE_HOME=os.path.join(self.tmp, "state"), TMPDIR=self.tmp + "/",
                        TMUX_TMPDIR=sockdir, TERM="xterm-256color", SHELL=ZSH,
                        NOTIFY_SH=str(bin_ / "notify"), AGENT_STATUS_BIN=str(bin_ / "agent-status"),
                        AGENT_JUMP_SH=str(bin_ / "none"), AGENT_SPAWN_BIN=os.path.join(self.tmp, "no-spawn"),
                        STASH_LOG=os.path.join(self.tmp, "stash.log"), STASH_NO_DESCRIBE="1",
                        STASH_SELF=str(bin_ / "stash-self"), STASH_SH=str(STASH),
                        CLOSED_TABS_SH=str(CLOSED), SNOOZE_SH=str(SNOOZE))
        self.tmux = str(bin_ / "tmux")      # by its path: never a bare `tmux kill-server`
        self.addCleanup(lambda: subprocess.run([self.tmux, "kill-server"], env=self.env,
                                               capture_output=True, timeout=10))
        self.home = self.t("new-session", "-d", "-s", "main", "-x", "200", "-y", "50",
                           "-P", "-F", "#{window_id}", f"{ZSH} -f")
        for opt, val in (("exit-empty", "off"), ("default-command", f"{ZSH} -f"),
                         ("base-index", "1"), ("renumber-windows", "on")):
            self.t("set", "-g", opt, val)

    def t(self, *args, check=True):
        r = subprocess.run([self.tmux, *args], env=self.env, capture_output=True, text=True, timeout=10)
        if check:
            self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def run_(self, script, *args, **env):
        return subprocess.run([BASH, str(script), *args], env={**self.env, **env},
                              capture_output=True, text=True, timeout=60)

    def wait(self, f, what, timeout=10.0):
        end = time.time() + timeout
        while not (v := f()):
            if time.time() > end:
                self.fail(f"timed out waiting for {what}\n" + "\n".join(self.log()))
            time.sleep(0.05)
        return v

    def window(self, name="work"):
        w = self.t("new-window", "-d", "-P", "-F", "#{window_id}", "-t", "=main:", "-n", name, "-c", "/tmp")
        self.wait(lambda: self.t("display", "-p", "-t", w, "#{pane_current_command}") == "zsh", "a prompt")
        return w

    def session_of(self, w):
        return self.t("display", "-p", "-t", w, "#{session_name}", check=False)

    def busy(self, w):
        return self.t("show", "-wqv", "-t", w, "@tab_busy", check=False)

    def fresh(self):
        """Forget what the setup logged."""
        self.logf.write_text("")

    def log(self):
        return self.logf.read_text().splitlines()

    def marks(self, w=None):
        """The @tab_busy writes asked for, in order: the verb, or "-" for a
        clear (tmux may have refused either: the lib's WHOSE MARK)."""
        out = []
        for line in self.log():
            m = re.match(r"set-option -(u?)w -t (\S+) @tab_busy ?(\w*)", line)
            if m and w in (None, m[2]):
                out.append("-" if m[1] else m[3])
        return out

    def toasts(self):
        return [l[6:] for l in self.log() if l.startswith("TOAST ")]

    def at(self, pattern):
        """The log's first line matching the pattern, as an index."""
        for i, line in enumerate(self.log()):
            if re.search(pattern, line):
                return i
        self.fail(f"no {pattern!r} in\n" + "\n".join(self.log()))

    def entry(self, id_, **kw):
        e = {"id": id_, "ts": int(time.time()), "session": "main", "tmux_session": "", "session_created": "",
             "index": 9, "cwd": "/tmp", "label": "my label", "tool": "", "session_id": "", "cmd": "", **kw}
        self.hist.parent.mkdir(parents=True, exist_ok=True)
        with self.hist.open("a") as f:
            f.write(json.dumps(e, separators=(",", ":")) + "\n")
        return e


class Lib(Base):
    def sh(self, body, **env):
        r = subprocess.run([BASH, "-euo", "pipefail", "-c", f'. "{LIB}"\n{body}'], env={**self.env, **env},
                           capture_output=True, text=True, timeout=20)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))

    def test_marks_and_clears_past_a_window_that_is_gone(self):
        a, b = self.window(), self.window()
        self.sh(f'busy_mark parking @999 {a} "" {b}')
        for w in (a, b):
            self.assertRegex(self.busy(w), r"^parking \d{10}$")
        self.put(a, "")
        self.put(b, "")
        self.sh(f"""busy_mark parking @999 {a} {b}; [ -n "$(tmux show -wqv -t {a} @tab_busy)" ]
            busy_clear @999 {a} {b}; busy_clear; busy_clear {a}; busy_mark parking; busy_mark parking main:1 @ '@1;x'""")
        self.assertEqual((self.busy(a), self.busy(b), self.busy(self.home)), ("", "", ""))

    def put(self, w, value):
        """What another process (or the sidebar) wrote."""
        self.t("set", "-w", "-t", w, "@tab_busy", value)

    def test_a_clear_takes_away_only_its_own_mark(self):
        w, now = self.window(), int(time.time())
        # Never marked by this process; overwritten since; marked again since.
        self.put(w, f"waking {now}")
        self.sh(f"busy_clear {w}")
        self.assertEqual(self.busy(w), f"waking {now}")
        for other in (f"waking {now}", f"parking {now - 1}", f"closing {now}"):
            with self.subTest(other):
                self.put(w, "")
                self.sh(f"busy_mark parking {w}; tmux set -w -t {w} @tab_busy '{other}'; busy_clear {w}; busy_clear {w}")
                self.assertEqual(self.busy(w), other)
        self.put(w, "")
        self.sh(f"busy_mark parking {w}; busy_mark closing {w}; busy_clear {w}")
        self.assertEqual(self.busy(w), "")

    def test_whose_mark_it_is(self):
        w, now = self.window(), int(time.time())
        live, dead = now - 5, now - 100
        for was, verb, asleep, taken in (
                (f"parking {live}", "parking", "", False),       # a double press: the first one's
                (f"parking {dead}", "parking", "", True),
                (f"parking {live}", "closing", "", True),        # the newer action shows
                (f"sleeping {live}", "waking", "1 claude x", True),
                (f"sleeping {live}", "sleeping", "", False),
                (f"parking {live}", "sleeping", "", False),      # a sleep never takes a live one
                (f"waking {live}", "sleeping", "1 claude x", False),
                (f"waking {live}", "sleeping", "", True),        # a finished wake's leftover
                (f"waking {live}", "waking", "1 claude x", False),
                (f"waking {dead}", "sleeping", "1 claude x", True),
                ("nonsense", "sleeping", "", True)):
            with self.subTest(was=was, verb=verb, asleep=asleep):
                self.put(w, was)
                self.t("set", "-w", "-t", w, "@agent_asleep", asleep)
                self.sh(f"busy_mark {verb} {w}")
                self.assertRegex(self.busy(w), rf"^{verb} \d+$" if taken else f"^{was}$")
                self.put(w, was)
                self.sh(f"busy_mark {verb} {w}; busy_clear {w}")
                self.assertEqual(self.busy(w), "" if taken else was)

    def test_one_owner(self):
        w = self.window()
        # The marker's own clear works; a child's mark and clear do nothing.
        self.sh(f"""busy_mark snoozing {w}
            bash -c '. "{LIB}"; busy_mark parking {w}; busy_clear {w}'""")
        self.assertRegex(self.busy(w), r"^snoozing ")
        self.put(w, "")
        self.sh(f"busy_mark closing {w}; busy_clear {w}")
        self.assertEqual(self.busy(w), "")

    def test_a_child_marks_the_windows_its_parent_did_not(self):
        a, b, c = self.window(), self.window(), self.window()
        self.sh(f"""busy_mark snoozing {a}
            bash -c '. "{LIB}"; busy_mark parking {a} {b} {c}
                bash -c ". \\"{LIB}\\"; busy_mark closing {a} {b}; busy_clear {a} {b}"
                busy_clear {a} {c}'""")
        self.assertRegex(self.busy(a), "^snoozing ")
        self.assertRegex(self.busy(b), "^parking ")
        self.assertEqual(self.busy(c), "")

    def test_busy_tmux_names_the_command(self):
        w = self.window()
        path = ":".join(d for d in self.env["PATH"].split(":") if d != os.path.dirname(self.tmux))
        self.sh(f"busy_mark moving {w}", BUSY_TMUX=self.tmux, PATH=path)
        self.assertRegex(self.busy(w), r"^moving ")


class Park(Base):
    def test_parking_until_it_is_in_the_stash(self):
        w = self.window()
        self.fresh()
        self.run_(STASH, "stash", w)
        self.assertEqual(self.session_of(w), "stash")
        self.assertEqual(self.marks(w), ["parking", "-"])
        # First of all, and cleared where it is now.
        self.assertIn("@tab_busy parking", self.log()[0])
        self.assertLess(self.at("^move-window"), self.at("-uw .*@tab_busy"))
        self.assertEqual(self.busy(w), "")

    def test_a_refusal_clears_it(self):
        self.fresh()
        self.run_(STASH, "stash", self.home)            # the session's only tab
        self.assertEqual(self.session_of(self.home), "main")
        self.assertEqual(self.marks(self.home), ["parking", "-"])
        self.assertEqual(self.busy(self.home), "")

    def test_a_busy_lock_is_waited_for_marked_then_cleared(self):
        w = self.window()
        lock = Path(self.tmp, f"tmux-stash.{os.getuid()}.lock")
        lock.mkdir()
        (lock / "pid").write_text(str(os.getpid()))
        p = subprocess.Popen([BASH, str(STASH), "stash", w], env=self.env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.wait(lambda: self.busy(w).startswith("parking "), "the mark")
        time.sleep(0.5)
        self.assertTrue(self.busy(w))
        self.assertEqual(self.session_of(w), "main")
        shutil.rmtree(lock)
        p.wait(20)
        self.assertEqual((self.session_of(w), self.busy(w)), ("stash", ""))

    def test_check_never_marks(self):
        w = self.window()
        self.fresh()
        for args in (["check", w], ["check", "--snooze", w], ["check", self.home]):
            self.run_(STASH, *args)
        self.assertEqual(self.marks(), [])

    def kids(self):
        """A parent with two subagent tabs, all shells: a family that is
        refused whole ("has no agent left")."""
        p, k1, k2 = self.window("p"), self.window("k1"), self.window("k2")
        self.t("set", "-g", "@agent_kids_any", "1")
        for k in (k1, k2):
            self.t("set", "-w", "-t", k, "@agent_parent", p)
            self.t("set", "-w", "-t", k, "@agent_child", p)
        self.fresh()
        return p, k1, k2

    def test_a_family_refused_whole_is_cleared(self):
        for script, args, verb in ((STASH, ["stash"], "parking"), (STASH, ["stash-many"], "parking"),
                                   (STASH, ["sel-commit"], "parking"),
                                   (STASH, ["snooze", str(int(time.time()) + 7200)], "snoozing"),
                                   (SNOOZE, ["apply", str(int(time.time()) + 7200)], "snoozing")):
            with self.subTest(args=args[0], script=script.name):
                fam = self.kids()
                if args[0] == "sel-commit":
                    self.t("set", "-w", "-t", fam[0], "@stash_sel", "1")
                self.run_(script, *args, fam[0])
                for w in fam:
                    marks = self.marks(w)
                    self.assertEqual((self.session_of(w), self.busy(w), set(marks[:-1]), marks[-1]),
                                     ("main", "", {verb}, "-"), marks)

    def test_a_family_checked_is_not_marked(self):
        fam = self.kids()
        self.run_(STASH, "check", fam[0])
        self.run_(STASH, "check", "--snooze", fam[0])
        self.assertEqual(self.marks(), [])

    def test_a_range_is_marked_before_its_tint_goes(self):
        self.t("set", "-w", "-t", self.home, "@space_home", "1")
        a, b, c = self.window(), self.window(), self.window()
        for w in (self.home, a, b):
            self.t("set", "-w", "-t", w, "@stash_sel", "1")
        self.fresh()
        self.run_(STASH, "sel-commit", a)
        self.assertEqual([self.session_of(w) for w in (a, b, c)], ["stash", "stash", "main"])
        for w in (a, b):
            self.assertEqual(self.marks(w), ["parking", "-"])
            self.assertLess(self.at(f"-t {w} @tab_busy parking"), self.at("@stash_sel"))
        self.assertEqual(self.marks(self.home) + self.marks(c), [])

    def test_a_range_refused_is_cleared(self):
        a = self.window()
        for w in (self.home, a):
            self.t("set", "-w", "-t", w, "@stash_sel", "1")
        self.fresh()
        self.run_(STASH, "sel-commit", a)               # every tab there is
        self.assertEqual((self.session_of(a), self.busy(a), self.busy(self.home)), ("main", "", ""))
        self.assertEqual(self.marks(a), ["parking", "-"])

    def test_a_mark_held_by_the_caller_is_left_alone(self):
        w = self.window()
        self.fresh()
        self.run_(STASH, "stash", w, TAB_BUSY_OWNED="1")
        self.assertEqual((self.session_of(w), self.marks()), ("stash", []))

    def test_without_the_lib_every_action_works(self):
        d = Path(self.tmp, "nolib")
        d.mkdir()
        for f in (STASH, CLOSED, SETTLE, SNOOZE):
            shutil.copy(f, d)
        a, b, c = self.window(), self.window(), self.window()
        self.fresh()
        r = self.run_(d / STASH.name, "stash", a)
        self.assertEqual((r.stdout, r.stderr), ("", ""))
        self.run_(d / CLOSED.name, "close", self.t("display", "-p", "-t", b, "#{pane_id}"))
        self.run_(d / SETTLE.name, "settle", "--client", "nobody", "--window", c,
                  CLOSED_TABS_SH=str(d / CLOSED.name))
        self.assertEqual([self.session_of(w) for w in (a, b, c)], ["stash", "", ""])
        self.assertEqual(self.marks(), [])


class Close(Base):
    def pane(self, w):
        return self.t("display", "-p", "-t", w, "#{pane_id}")

    def test_closing_before_the_kill(self):
        for verb in (["close"], ["close", "--ask-space", "nobody"], ["close-family"]):
            with self.subTest(verb):
                w = self.window()
                p = self.pane(w)
                self.fresh()
                self.run_(CLOSED, *verb, p)
                self.assertEqual(self.session_of(w), "")
                self.assertLess(self.at("@tab_busy closing"), self.at("^kill-pane"))
                self.assertEqual(self.marks(w)[0], "closing")

    def test_a_split_that_stays_is_cleared(self):
        for verb in (["close"], ["close", "--ask-space", "nobody"], ["close-family"]):
            with self.subTest(verb):
                w = self.window()
                self.t("split-window", "-d", "-t", w)
                self.fresh()
                self.run_(CLOSED, *verb, self.pane(w))
                self.assertEqual(self.session_of(w), "main")
                self.assertEqual((self.marks(w), self.busy(w)), (["closing", "-"], ""))

    def test_a_pin_refused_is_cleared(self):
        w = self.window()
        self.fresh()
        r = self.run_(CLOSED, "close", "--pin", self.pane(w))      # no agent in it
        self.assertEqual(r.returncode, 3)
        self.assertEqual((self.marks(w), self.busy(w)), (["parking", "-"], ""))

    def test_nothing_while_the_question_is_up(self):
        w = self.window()
        self.fresh()
        self.run_(STASH, "sel-kill", w, "nobody")
        p = subprocess.Popen([BASH, str(CLOSED), "close-ask", "--yn", "nobody", self.pane(w)], env=self.env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.wait(lambda: any(l.startswith("display-popup") for l in self.log()), "the box")
        time.sleep(0.3)
        self.assertEqual(self.marks(), [])
        self.t("kill-window", "-t", w)                              # ends its retries
        p.wait(20)

    def test_a_range_close(self):
        a, b = self.window(), self.window()
        for w in (a, b):
            self.t("set", "-w", "-t", w, "@stash_sel", "1")
        self.fresh()
        self.run_(STASH, "sel-kill-go", "", "0", a, b)
        self.assertEqual((self.session_of(a), self.session_of(b)), ("", ""))
        for w in (a, b):
            self.assertLess(self.at(f"-t {w} @tab_busy closing"), self.at("@stash_sel"))
            self.assertLess(self.at(f"-t {w} @tab_busy closing"), self.at("^kill-pane"))
            self.assertEqual(self.marks(w)[0], "closing")          # (and the closes mark nothing)
            self.assertNotIn("closing", self.marks(w)[1:])

    def test_a_range_close_refused_is_cleared(self):
        a = self.window()
        self.fresh()
        self.run_(STASH, "sel-kill-go", "", "0", a, self.home)      # would end the session
        self.assertEqual((self.session_of(a), self.session_of(self.home)), ("main", "main"))
        self.assertEqual((self.marks(a), self.busy(a)), (["closing", "-"], ""))

    def test_a_discard_from_the_stash(self):
        w = self.window()
        self.run_(STASH, "stash", w)
        self.fresh()
        self.run_(STASH, "kill-many", w)
        self.assertEqual(self.session_of(w), "")
        self.assertEqual(self.marks(w)[0], "closing")
        self.assertLess(self.at("@tab_busy closing"), self.at("^kill-pane"))


class Settle(Base):
    def settle(self, w, *args):
        self.fresh()
        self.run_(SETTLE, "settle", "--client", "nobody", "--window", w, *args)

    def test_settling_until_it_is_closed(self):
        w = self.window()
        self.settle(w)
        self.assertEqual(self.session_of(w), "")
        self.assertEqual(self.marks(w)[0], "settling")
        self.assertNotIn("closing", self.marks(w))                  # the close inherits the mark
        self.assertLess(self.at("@tab_busy settling"), self.at("^kill-pane"))
        self.assertEqual(self.toasts(), ["ok settled work · ⌘Z undoes"])

    def test_every_refusal_clears_it(self):
        for opt, why in (("@space_home", "home"), ("@agent_pinned", "pinned"),
                         ("@agent_state", "not an agent tab")):
            with self.subTest(why):
                w = self.window()
                self.t("set", "-w", "-t", w, opt, "1")
                self.settle(w)
                self.assertEqual(self.session_of(w), "main", self.log())
                self.assertEqual((self.marks(w), self.busy(w)), (["settling", "-"], ""))
                self.assertIn(why, self.toasts()[0])

    def test_cleared_before_the_kept_question(self):
        w = self.window()
        self.t("set", "-w", "-t", w, "@agent_kept", "1")
        self.settle(w)
        self.assertEqual(self.busy(w), "")
        self.assertLess(self.at("-uw .*@tab_busy"), self.at("^display-menu"))
        self.assertNotIn("settling", self.marks(w)[1:])


class Snooze(Base):
    def test_the_menu_is_marked_while_it_checks_only(self):
        w = self.window()
        self.fresh()
        self.run_(SNOOZE, "menu", "nobody", w)
        self.assertEqual((self.marks(w), self.busy(w)), (["snoozing", "-"], ""))
        self.assertLess(self.at("-uw .*@tab_busy"), self.at("^display-menu"))

    def test_the_menu_refused_is_cleared(self):
        self.fresh()
        self.run_(SNOOZE, "menu", "nobody", self.home)              # the only tab
        self.assertEqual((self.marks(self.home), self.busy(self.home)), (["snoozing", "-"], ""))
        self.assertEqual(len(self.toasts()), 1)
        self.assertFalse([l for l in self.log() if l.startswith("display-menu")])

    def test_a_pick_is_marked_through_the_park(self):
        w = self.window()
        self.fresh()
        self.run_(SNOOZE, "apply-text", "2h", w)
        self.assertEqual(self.session_of(w), "stash")
        self.assertEqual((self.marks(w), self.busy(w)), (["snoozing", "-"], ""))
        self.assertLess(self.at("^move-window"), self.at("-uw .*@tab_busy"))

    def test_a_pick_refused_or_unreadable_is_cleared(self):
        for args in (["apply", str(int(time.time()) + 7200)], ["apply-text", "whenever pigs fly"]):
            with self.subTest(args[0]):
                self.fresh()
                self.run_(SNOOZE, *args, self.home)
                self.assertEqual((self.marks(self.home), self.busy(self.home)), (["snoozing", "-"], ""))
                self.assertEqual(len(self.toasts()), 1, self.toasts())

    def test_an_unsnooze_that_failed_says_so(self):
        self.fresh()
        self.run_(SNOOZE, "apply", "unsnooze", "p:17-no-such")
        self.assertEqual(len(self.toasts()), 1)
        self.assertRegex(self.toasts()[0], "^warn ⏰ couldn't unsnooze")

    def test_an_unsnooze_the_stash_lock_held_up_says_so(self):
        """Slow: stash.sh waits ten seconds for its lock."""
        w = self.window("parked one")
        self.run_(STASH, "stash", w)
        self.fresh()
        lock = Path(self.tmp, f"tmux-stash.{os.getuid()}.lock")
        lock.mkdir()
        (lock / "pid").write_text(str(os.getpid()))
        self.run_(SNOOZE, "apply", "unsnooze", w)
        self.assertEqual(self.toasts(), ["warn ⏰ couldn't unsnooze parked one — try again"])
        self.assertEqual(self.marks(), [])


class Sleep(Base):
    """The dispatch only (test_agent_sleep.py has the sleep itself)."""

    def setUp(self):
        super().setUp()
        self.env.update(AGENT_REFRESH_ALLOW_SOCKET=self.t("display", "-p", "#{socket_path}"), AGENT_STATE_NOTICE="")

    def test_refusals_clear_it(self):
        w = self.window()
        for verb, word, code in (("sleep", "sleeping", (1, 3)), ("wake", "waking", (3,))):
            with self.subTest(verb):
                self.fresh()
                self.assertIn(self.run_(SLEEP, verb, w).returncode, code)
                self.assertEqual((self.marks(w), self.busy(w)), ([word, "-"], ""))

    def test_a_refused_sleep_leaves_the_running_ones_mark(self):
        w, now = self.window(), int(time.time())
        for mark in (f"sleeping {now}", f"parking {now}"):
            with self.subTest(mark):
                self.t("set", "-w", "-t", w, "@tab_busy", mark)
                self.assertIn(self.run_(SLEEP, "sleep", w).returncode, (1, 3))
                self.assertEqual(self.busy(w), mark)

    def test_a_dry_run_and_the_timer_mark_nothing(self):
        w = self.window()
        self.fresh()
        self.run_(SLEEP, "sleep", w, "--dry-run")
        self.run_(SLEEP, "sweep")
        self.assertEqual(self.marks(), [])


class Reopen(Base):
    def test_said_before_the_history_lock_and_once(self):
        self.entry("100-1", label="fix #12 and more")
        lock = self.hist.parent / "lock"
        lock.mkdir()
        self.fresh()
        p = subprocess.Popen([BASH, str(CLOSED), "reopen", "", ""], env=self.env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.wait(self.toasts, "the toast")
        self.assertEqual(self.hist.read_text().count("100-1"), 1)   # still waiting
        lock.rmdir()
        p.wait(20)
        self.assertEqual(self.toasts(), ["info reopening fix ##12 and more…"])
        self.assertEqual(self.hist.read_text(), "")

    def test_several_and_a_family_are_counted(self):
        self.entry("100-1", group="g", group_ord=0)
        self.entry("100-2", group="g", group_ord=1)
        self.entry("100-3")
        self.run_(CLOSED, "reopen", "", "", "100-2", "100-3")
        self.wait(self.toasts, "the toast")
        self.assertEqual(self.toasts(), ["info reopening 3 tabs…"])

    def test_nothing_to_reopen_is_one_warning(self):
        self.run_(CLOSED, "reopen", "", "")
        self.assertEqual(self.toasts(), ["warn closed-tabs: nothing to reopen"])

    def test_already_open_is_said_once(self):
        sid = str(uuid.uuid4())
        live = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)", "--resume", sid])
        self.addCleanup(live.wait)
        self.addCleanup(live.kill)
        self.entry("100-1", tool="claude", session_id=sid, cmd=f"command claude --resume '{sid}'")
        self.run_(CLOSED, "reopen", "", "", "100-1")
        self.assertEqual(len(self.toasts()), 2, self.toasts())
        self.assertEqual(self.toasts()[0], "info reopening my label…")
        self.assertIn("is open already", self.toasts()[1])
        self.assertIn("100-1", self.hist.read_text())               # kept

    def test_the_tab_is_there_before_any_second_toast(self):
        """Its session is gone: said once the tab is back, never waited for
        (the "reopening …" toast is still being posted here)."""
        slow = Path(self.tmp, "bin", "notify-slow")
        slow.write_text(f'#!/bin/sh\ncase "$*" in *reopening*) sleep 3 ;; esac\nexec "{self.env["NOTIFY_SH"]}" "$@"\n')
        slow.chmod(0o755)
        self.entry("100-1", session="vanished")
        n = len(self.t("list-windows", "-t", "=main").splitlines())
        self.run_(CLOSED, "reopen", "", "", "100-1", NOTIFY_SH=str(slow))
        self.assertEqual(len(self.t("list-windows", "-t", "=main").splitlines()), n + 1)
        self.assertEqual(self.toasts(), [])
        self.wait(lambda: len(self.toasts()) == 2, "both toasts")
        self.assertIn("info closed-tabs: its session is gone — reopened in main", self.toasts())

    def test_one_toast_for_a_pick_of_both_kinds(self):
        w = self.window()
        self.run_(STASH, "stash", w)
        self.entry("100-1", pinned=True)
        self.fresh()
        self.run_(CLOSED, "pick-act", "", "", "", "p:100-1", f"w:{w}")
        self.wait(lambda: self.session_of(w) == "main" and self.toasts(), "the window back")
        time.sleep(0.3)
        self.assertEqual(self.toasts(), ["info reopening 2 tabs…"])

    def test_an_unstash_says_its_name(self):
        w = self.window("parked one")
        self.run_(STASH, "stash", w)
        self.fresh()
        self.run_(STASH, "unstash", w, "")
        self.wait(self.toasts, "the toast")
        self.assertEqual(self.session_of(w), "main")
        self.assertEqual(self.toasts(), ["info reopening parked one…"])


if __name__ == "__main__":
    unittest.main()
