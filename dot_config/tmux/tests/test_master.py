"""THE MASTER (docs/master.md): scripts/master.sh, ⌥W ⌥W, and what keeps the
master agent's tab there and quiet.

Real tmux, never the live server: each test has its own `-L` socket,
TMUX_TMPDIR, HOME and XDG_STATE_HOME, and loads the REAL tmux.conf (rendered
as tests/test_keys_catalog.py does). Under that HOME the scripts named in
SCRIPTS are copies of this source and every other one a no-op, so no watcher,
resurrect or usage job runs; notify.sh is a stub that logs its arguments. `claude` is a fake that
behaves as the real one does towards master.sh: it refuses a --resume it
cannot do, runs the SessionStart hooks out of the --settings file it is given,
and then obeys one-word commands typed at it (a turn's hooks, quit, ^Z).
Clients attach from pseudo-terminals and keys are the bytes WezTerm sends.
Run with unittest or pytest.
"""
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import pty
import re
import shutil
import signal
import struct
import subprocess
import tempfile
import termios
import threading
import time
import unittest
import uuid

HERE = Path(__file__).resolve().parents[1]
SRC = HERE / "scripts"
TMUX = shutil.which("tmux")
JQ = shutil.which("jq")
AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
    "~/.cache/agent-state/target/release/agent-status")
SCRIPTS = ("master.sh", "master-guard.sh", "nav.sh", "closed-tabs.sh", "tab-busy-lib.sh", "kept.sh", "stash.sh", "settle.sh",
           "stash-root-keys.conf", "agent-jump.sh", "agent-tab-indicator.sh", "agent-core-lib.sh",
           "agent-session-lib.sh", "agent-topic-drift.awk", "inbox-view-lib.sh", "inbox-nav.sh")
COLS, ROWS = 120, 30
META_W = b"\x1bw"
PREFIX = b"\x13"            # C-s, as WezTerm sends it for every CMD chord

FAKE_CLAUDE = r'''#!/usr/bin/env python3
import json, os, signal, subprocess, sys
argv, home = sys.argv[1:], os.environ["HOME"]
arg = lambda f: argv[argv.index(f) + 1] if f in argv else None
with open(home + "/claude.log", "a") as f:
    f.write(json.dumps(argv) + "\n")
resume = arg("--resume")
sid = resume or arg("--session-id")
if resume and os.path.exists(home + "/refuse-resume"):
    print("No conversation found with session ID: " + resume)
    sys.exit(1)
d = home + "/.claude/projects/x"
os.makedirs(d, exist_ok=True)
open(d + "/" + sid + ".jsonl", "a").close()
hooks = json.load(open(arg("--settings")))["hooks"]
def fire(event, **more):
    p = json.dumps(dict(session_id=sid, hook_event_name=event, cwd=os.getcwd(),
                        transcript_path=d + "/" + sid + ".jsonl", **more))
    for group in hooks.get(event, []):
        for h in group["hooks"]:
            subprocess.run(["sh", "-c", h["command"]], input=p, text=True, capture_output=True)
fire("SessionStart", source="resume" if resume else "startup")
print("ready " + sid, flush=True)
for line in sys.stdin:
    w = line.strip()
    if w == "quit":
        fire("SessionEnd", reason="prompt_input_exit")
        sys.exit(0)
    elif w == "prompt":
        fire("UserPromptSubmit", prompt="Please look into the billing bug of the web shop")
    elif w == "stop":
        fire("Stop", last_assistant_message="All answered.")
    elif w == "fail":
        fire("StopFailure", error="overloaded")
    elif w == "limit":
        fire("StopFailure", error="rate_limit", last_assistant_message="You've hit your limit")
    elif w == "suspend":
        os.kill(os.getpid(), signal.SIGTSTP)
    print("did " + w, flush=True)
'''


def load_pause():
    spec = importlib.util.spec_from_file_location("agent_pause", SRC / "executable_agent-pause.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipIf(TMUX is None or JQ is None, "needs tmux and jq")
class Master(unittest.TestCase):
    def setUp(self):
        self.sock = "master-" + uuid.uuid4().hex[:12]
        self.tmp = Path(tempfile.mkdtemp(prefix="master-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "home"
        bin_ = self.home / ".local" / "bin"
        scripts = self.home / ".config" / "tmux" / "scripts"
        for d in (bin_, scripts, self.home / ".claude"):
            d.mkdir(parents=True)
        # Every other script is a no-op: a missing one's "returned 127" would
        # open view mode over a pane, which then eats the keys.
        for src in SRC.iterdir():
            if src.is_file():
                self.stub(scripts / src.name.removeprefix("executable_"), "#!/bin/sh\nexit 0\n")
        for name in SCRIPTS:
            src = SRC / f"executable_{name}"
            shutil.copy(src if src.exists() else SRC / name, scripts / name)
            (scripts / name).chmod(0o755)       # as chezmoi deploys it: hooks run some by path
        (scripts.parent / "master").symlink_to(HERE / "master")
        self.notes = self.home / "notify.log"
        self.stub(scripts / "notify.sh", f'#!/bin/sh\necho "$*" >>"{self.notes}"\n')
        for name in ("notifyutil", "cua-notch-visit"):
            self.stub(bin_ / name, "#!/bin/sh\nexit 0\n")
        self.stub(bin_ / "agent-ui", f'#!/bin/sh\n[ "$1" = pin ] && echo "$*" >>"{self.home}/pins.log"\nexit 0\n')
        self.stub(bin_ / "claude", FAKE_CLAUDE)
        # agent-state's own build; list is checked against it where it exists.
        if os.access(AGENT_STATUS, os.X_OK):
            (bin_ / "agent-status").symlink_to(AGENT_STATUS)
        (self.home / ".claude" / "settings.json").write_text(json.dumps({
            "theme": "dark", "editorMode": "vim", "model": "opus",
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "touch $HOME/HIS-HOOK-RAN"}]}]},
            "permissions": {"allow": ["Bash(git:*)"], "deny": ["Read(~/closed/**)", "mcp__closed"]}}))
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "MASTER_DIR", "MASTER_SCRIPTS", "CLAUDE_CONFIG_DIR")}
        sockdir = os.path.realpath(tempfile.mkdtemp(prefix="mt-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, sockdir, True)
        self.state = self.home / ".local" / "state" / "tmux-master"
        self.env.update(TMUX_TMPDIR=sockdir, TERM="xterm-256color", HOME=str(self.home), AGENT_STATE_NOTICE="",
                        XDG_STATE_HOME=str(self.home / ".local" / "state"), LC_ALL="en_US.UTF-8",
                        PATH=f"{bin_}:{self.env.get('PATH', '/usr/bin:/bin')}", AGENT_PAUSE_HOME=str(self.home),
                        AGENT_STATUS_DIR=str(self.tmp / "agent-status"),
                        RESURRECT_SAVE_ALLOW_SOCKET=f"{sockdir}/tmux-{os.getuid()}/{self.sock}",
                        TMPDIR=str(self.tmp))       # the live watcher's pid file is in the real one
        self.conf = self.tmp / "conf"
        self.conf.mkdir()
        (self.conf / "tmux.conf").write_text(
            (HERE / "tmux.conf.tmpl").read_text().replace("{{ .chezmoi.homeDir }}", str(self.home))
            .replace("{{ .homebrew_prefix }}", "/opt/homebrew"))
        for name in ("spaces.conf", "agent-birth.conf", "agent-pause.conf", "compat-38.conf"):
            shutil.copy(HERE / name, self.conf / name)
        self.children, self.pid = [], None
        self.addCleanup(self.reap)
        self.t("new-session", "-d", "-s", "main", "-x", str(COLS), "-y", str(ROWS), "sleep 1000")
        self.pid = int(self.t("display", "-p", "#{pid}"))
        r = self.t("source-file", str(self.conf / "tmux.conf"), check=False)
        self.assertEqual(r.stderr, "")
        self.a = self.t("display", "-p", "-t", "main:", "#{window_id}")
        self.b = self.t("new-window", "-d", "-t", "main:", "-P", "-F", "#{window_id}", "sleep 1000")
        self.t("new-session", "-d", "-s", "other", "sleep 1000")
        self.o = self.t("display", "-p", "-t", "other:", "#{window_id}")

    # -- harness ---------------------------------------------------------
    def stub(self, path, text):
        path.write_text(text)
        path.chmod(0o755)

    def t(self, *args, check=True):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, timeout=60)
        if check:
            if r.returncode:
                raise AssertionError(f"tmux {args}: {r.stderr}")
            return r.stdout.strip()
        return r

    def reap(self):
        for pid, fd in self.children:
            for stop in (lambda: os.kill(pid, signal.SIGTERM), lambda: os.waitpid(pid, 0), lambda: os.close(fd)):
                try:
                    stop()
                except OSError:
                    pass
        subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "kill-server"], env=self.env,
                       capture_output=True, timeout=60)
        if self.pid:
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass

    def attach(self, session="main"):
        before = set(self.t("list-clients", "-F", "#{client_name}").split())
        pid, fd = pty.fork()
        if pid == 0:
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
                os.execvpe(TMUX, [TMUX, "-L", self.sock, "-f", "/dev/null", "attach", "-t", session], self.env)
            finally:
                os._exit(127)
        self.children.append((pid, fd))

        def drain():
            try:
                while os.read(fd, 65536):
                    pass
            except OSError:
                pass
        threading.Thread(target=drain, daemon=True).start()
        new = self.until(lambda: set(self.t("list-clients", "-F", "#{client_name}").split()) - before, "no client")
        name = new.pop()
        self.until(lambda: self.hist(name), "nav.sh never recorded the client")
        return name, fd

    def until(self, fn, why, timeout=45.0):
        deadline = time.time() + timeout
        while True:
            got = fn()
            if got:
                return got
            if time.time() > deadline:
                self.fail(f"{why}: {got!r}")
            time.sleep(0.05)

    def at(self, client):
        rows = self.t("list-clients", "-F", "#{client_name}\t#{session_name}\t#{window_id}").splitlines()
        return next(tuple(r.split("\t")[1:]) for r in rows if r.startswith(client + "\t"))

    def arrives(self, client, session, win=None):
        self.until(lambda: self.at(client)[0] == session and (win is None or self.at(client)[1] == win),
                   f"{client} never got to {session} {win}")

    def hist(self, client):
        return self.t("show", "-gqv", "@nav_" + re.sub(r"[^A-Za-z0-9]", "_", client))

    def go_to(self, client, session, win):
        self.t("select-window", "-t", win)
        self.t("switch-client", "-c", client, "-t", f"={session}:")
        self.until(lambda: self.hist(client).split("|")[0].endswith(":" + win), "the move was never recorded")

    def press(self, fd, data):
        os.write(fd, data)

    def sh(self, *args, script="master.sh", **env):
        """A script as tmux runs it: $TMUX names this server."""
        e = dict(self.env, TMUX=f"{self.t('display', '-p', '#{socket_path}')},{self.pid},0", **env)
        return subprocess.run(["bash", str(self.home / ".config/tmux/scripts" / script), *args], env=e,
                              capture_output=True, text=True, timeout=120)

    def masters(self):
        rows = self.t("list-windows", "-a", "-F", "#{session_name} #{window_id} #{@agent_master}").splitlines()
        return [r.split()[1] for r in rows if r.startswith("master ")]

    def launches(self):
        log = self.home / "claude.log"
        return [json.loads(l) for l in log.read_text().splitlines()] if log.exists() else []

    def up(self):
        """ensure, and the fake claude is at its prompt: the window id."""
        n = len(self.launches())
        r = self.sh("ensure")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.ready(n)
        [win] = self.masters()
        self.t("set", "-w", "-t", win, "@master_new", "1")      # long ago: again means back
        return win

    def ready(self, n=0):
        self.until(lambda: len(self.launches()) > n, "claude never started")
        sid = self.launches()[-1][-1]
        self.until(lambda: f"ready {sid}" in self.screen(), "claude never came up")
        return sid

    def screen(self):
        return self.t("capture-pane", "-p", "-t", "=master:", check=False).stdout

    def tell(self, word):
        n = self.screen().count("did " + word)
        self.t("send-keys", "-t", "=master:", word, "Enter")
        self.until(lambda: self.screen().count("did " + word) > n, f"claude never did {word}")

    def opt(self, win, name):
        return self.t("show-options", "-wqv", "-t", win, name)

    def noted(self):
        return self.notes.read_text() if self.notes.exists() else ""

    # -- the key ---------------------------------------------------------
    def test_the_key_goes_there_and_back(self):
        win = self.up()
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        # With the tab there, going takes no script.
        self.t("set", "-g", "@master_sh", str(self.home / "no-script-runs"))
        self.press(fd, META_W + META_W)
        self.arrives(c, "master", win)
        self.t("set", "-g", "@master_sh", str(self.home / ".config/tmux/scripts/master.sh"))
        self.press(fd, META_W + META_W)
        self.arrives(c, "main", self.b)
        # From another space: back to that one, not to main.
        self.go_to(c, "other", self.o)
        self.press(fd, META_W + META_W)
        self.arrives(c, "master", win)
        self.press(fd, META_W + META_W)
        self.arrives(c, "other", self.o)
        self.assertEqual(len(self.launches()), 1)

    def test_the_key_starts_a_missing_tab(self):
        c, fd = self.attach()
        self.press(fd, META_W + META_W)
        self.arrives(c, "master")
        self.assertEqual(self.noted(), "")
        self.assertEqual(len(self.masters()), 1)

    def test_a_visit_leaves_the_history_alone(self):
        self.up()
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        self.go_to(c, "other", self.o)
        before = self.hist(c)
        self.press(fd, META_W + META_W)
        self.arrives(c, "master")
        time.sleep(0.5)
        self.assertEqual(self.hist(c), before)
        self.press(fd, META_W + META_W)
        self.arrives(c, "other", self.o)
        time.sleep(0.5)
        self.assertEqual(self.hist(c).split("|")[:2], before.split("|")[:2])
        self.press(fd, b"\x1bx")
        self.arrives(c, "main", self.b)
        self.press(fd, b"\x1bx")
        self.arrives(c, "main", self.a)

    def test_option_x_from_the_master_goes_back_too(self):
        self.up()
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        self.press(fd, META_W + META_W)
        self.arrives(c, "master")
        self.press(fd, b"\x1bx")
        self.arrives(c, "main", self.b)

    def test_an_impatient_second_press_stays(self):
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        self.press(fd, META_W + META_W)
        self.press(fd, META_W + META_W)     # before it is there
        self.arrives(c, "master")
        self.press(fd, META_W + META_W)     # just after
        for _ in range(8):
            time.sleep(0.1)
            self.assertEqual(self.at(c)[0], "master")
        [win] = self.masters()
        self.assertEqual(self.noted(), "")
        self.until(lambda: time.time() - int(self.opt(win, "@master_new")) >= 3, "")
        self.press(fd, META_W + META_W)
        self.arrives(c, "main", self.b)

    def test_show_goes_there_and_stays(self):
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        for _ in range(2):                  # the first makes the tab
            r = self.sh("show", c)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
            self.assertEqual(self.at(c)[0], "master")
        self.ready()
        self.t("set", "-w", "-t", self.masters()[0], "@master_new", "1")
        self.assertEqual((self.sh("show", c).returncode, self.at(c)[0]), (0, "master"))     # not only while new
        self.press(fd, META_W + META_W)     # and the key still goes back from there
        self.arrives(c, "main", self.b)
        self.assertEqual((self.sh("show", c).returncode, self.at(c)[0]), (0, "master"))     # the tab there already
        self.assertEqual((len(self.masters()), len(self.launches())), (1, 1))
        self.assertEqual(self.sh("show", "/dev/ttys999").returncode, 1)

    def test_go_says_nothing_and_needs_a_client(self):
        self.up()
        c, _ = self.attach()
        r = self.sh("go", c)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.arrives(c, "master")
        self.assertEqual(self.sh("go", "/dev/ttys999").returncode, 1)
        self.assertEqual(self.sh("window").stdout.split(), self.masters())

    # -- there, once -----------------------------------------------------
    def test_ensure_moves_nobody(self):
        c, _ = self.attach()
        self.go_to(c, "main", self.b)
        win = self.up()
        self.assertEqual(self.at(c), ("main", self.b))
        self.sh("ensure")
        self.assertEqual((self.masters(), len(self.launches())), ([win], 1))
        self.assertEqual(self.t("display", "-p", "-t", win, "#{@space_hidden} #{@agent_master} #{@agent_state} "
                                "#{@agent_summary} #{@agent_progress_auto} #{@agent_estimates} #{@agent_key}"),
                         "1 1 idle master 0 0")

    def test_two_presses_at_once_make_one_tab(self):
        (c1, f1), (c2, f2) = self.attach(), self.attach("other")
        self.press(f1, META_W + META_W)
        self.press(f2, META_W + META_W)
        self.arrives(c1, "master")
        self.arrives(c2, "master")
        self.ready()
        self.assertEqual((len(self.masters()), len(self.launches())), (1, 1))

    def test_many_ensures_make_one_tab(self):
        runs = [threading.Thread(target=self.sh, args=("ensure",)) for _ in range(6)]
        for r in runs:
            r.start()
        for r in runs:
            r.join()
        self.ready()
        self.assertEqual((len(self.masters()), len(self.launches())), (1, 1))

    def test_it_is_resumed(self):
        self.up()
        sid = self.launches()[0][self.launches()[0].index("--session-id") + 1]
        self.assertEqual((self.state / "session").read_text().strip(), sid)
        self.t("kill-session", "-t", "=master")
        self.up()
        self.assertEqual(self.launches()[-1][-2:], ["--resume", sid])

    def test_quit_comes_back_on_the_same_conversation(self):
        win = self.up()
        sid = self.launches()[0][-1]
        self.t("send-keys", "-t", "=master:", "quit", "Enter")
        # Straight back, or (quit within its first seconds) on Enter.
        self.until(lambda: len(self.launches()) > 1 or "Enter starts it again" in self.screen(), "nothing after quit")
        if len(self.launches()) == 1:
            self.t("send-keys", "-t", "=master:", "Enter")
        self.until(lambda: self.screen().count(f"ready {sid}") == 2, "claude never came up again")
        self.assertEqual(self.launches()[-1][-2:], ["--resume", sid])
        self.assertEqual((self.masters(), self.opt(win, "@agent_summary")), ([win], "master"))
        self.until(lambda: self.opt(win, "@agent_state") == "idle", "no state after the restart")

    def test_a_resume_that_fails_starts_a_new_conversation(self):
        self.up()
        old = self.launches()[0][-1]
        self.t("kill-session", "-t", "=master")
        (self.home / "refuse-resume").touch()
        self.sh("ensure")
        self.until(lambda: len(self.launches()) == 3, "no second try")
        new = self.ready(2)
        self.assertEqual([l[-2:] for l in self.launches()[1:]], [["--resume", old], ["--session-id", new]])
        self.until(lambda: (self.state / "session").read_text().strip() == new, "the new id was not kept")
        self.assertEqual((self.state / "session.failed").read_text().strip(), old)

    def test_a_lost_transcript_starts_a_new_conversation(self):
        self.up()
        old = self.launches()[0][-1]
        self.t("kill-session", "-t", "=master")
        (self.home / ".claude/projects/x" / f"{old}.jsonl").unlink()
        self.up()
        self.assertEqual(self.launches()[-1][-2], "--session-id")
        self.assertNotEqual(self.launches()[-1][-1], old)

    def test_a_missing_claude_keeps_the_conversation(self):
        self.up()
        sid = self.launches()[0][-1]
        self.t("kill-session", "-t", "=master")
        self.stub(self.home / ".local/bin/claude", "#!/bin/sh\nexit 127\n")
        self.sh("ensure")
        self.until(lambda: "Enter starts it again" in self.screen(), "no word")
        self.assertEqual((self.state / "session").read_text().strip(), sid)

    def test_a_claude_that_refuses_every_start_keeps_the_conversation(self):
        self.up()
        sid = self.launches()[0][-1]
        self.t("kill-session", "-t", "=master")
        real = (self.home / ".local/bin/claude").read_text()
        self.stub(self.home / ".local/bin/claude", "#!/bin/sh\necho unknown option; exit 1\n")
        self.sh("ensure")
        self.until(lambda: "Enter starts it again" in self.screen(), "no word")
        self.assertEqual((self.state / "session").read_text().strip(), sid)
        self.stub(self.home / ".local/bin/claude", real)
        self.t("send-keys", "-t", "=master:", "Enter")
        self.ready(1)
        self.assertEqual(self.launches()[-1][-2:], ["--resume", sid])

    def test_no_key_ends_the_tab_or_detaches_him(self):
        claude = self.home / ".local/bin/claude"
        real = claude.read_text()
        self.stub(claude, "#!/bin/sh\nexit 127\n")
        c, fd = self.attach()
        self.press(fd, META_W + META_W)
        self.arrives(c, "master")
        [win] = self.masters()
        self.until(lambda: "Enter starts it again" in self.screen(), "no word")
        for key in (b"\x03", b"\x03", b"\x04", b"\x1c", b"\x04", b"\x03"):
            self.press(fd, key)
            time.sleep(0.3)
            self.assertEqual((self.at(c), self.masters()), (("master", win), [win]), key)
        self.stub(claude, real)
        self.press(fd, b"\r")
        self.ready()
        # And if the tab goes all the same, he is somewhere, not out of tmux.
        self.t("kill-session", "-t", "=master")
        self.until(lambda: self.at(c)[0] in ("main", "other"), "detached")

    def test_enter_works_after_a_claude_killed_in_raw_mode(self):
        claude = self.home / ".local/bin/claude"
        real = claude.read_text()
        self.stub(claude, "#!/bin/sh\nstty raw -echo\nkill -9 $$\n")
        self.sh("ensure")
        self.until(lambda: "Enter starts it again" in self.screen(), "no word")
        self.stub(claude, real)
        self.t("send-keys", "-t", "=master:", "Enter")
        self.ready()

    def test_a_restore_on_another_server_makes_none(self):
        r = self.sh("ensure", RESURRECT_SAVE_ALLOW_SOCKET="")
        self.assertEqual((r.returncode, self.masters(), self.launches()), (1, [], []))

    def test_his_settings_unreadable_says_so_and_recovers(self):
        his = self.home / ".claude" / "settings.json"
        good = his.read_text()
        his.write_text("{ not json")
        self.sh("ensure")
        self.until(lambda: "Enter tries again" in self.screen(), "no word")
        self.assertEqual(([*self.state.glob("settings.json.*")], self.launches()), ([], []))
        his.write_text(good)
        self.t("send-keys", "-t", "=master:", "Enter")
        self.ready()

    def test_suspended_comes_straight_back(self):
        win = self.up()
        for _ in range(2):      # twice: bash leaves a loop whose job is stopped
            self.tell("suspend")
        self.assertEqual((self.masters(), len(self.launches())), ([win], 1))

    # -- what it is given --------------------------------------------------
    def test_the_launch(self):
        self.up()
        [argv] = self.launches()
        arg = lambda f: argv[argv.index(f) + 1]
        self.assertEqual(arg("--tools"), "Read,Grep,Glob,Agent")
        self.assertEqual(arg("--setting-sources"), "")
        for flag in ("--strict-mcp-config", "--no-chrome"):
            self.assertIn(flag, argv)
        self.assertNotIn("--channels", " ".join(argv))
        given = json.loads(Path(arg("--settings")).read_text())
        mine = json.loads((HERE / "master/settings.json").read_text())
        # His look and his denials; none of his hooks, allows or model.
        self.assertEqual((given["theme"], given["editorMode"]), ("dark", "vim"))
        self.assertEqual(given["hooks"], mine["hooks"])
        self.assertEqual(given["permissions"]["allow"], mine["permissions"]["allow"])
        self.assertNotIn("model", given)
        self.assertEqual(set(given["permissions"]["deny"]),
                         set(mine["permissions"]["deny"]) | {"Read(~/closed/**)", "mcp__closed"})
        for f in ("--mcp-config", "--append-system-prompt-file"):
            self.assertTrue(Path(arg(f)).is_file(), arg(f))

    def test_read_only_by_its_own_settings(self):
        s = json.loads((HERE / "master/settings.json").read_text())
        allow, deny = s["permissions"]["allow"], s["permissions"]["deny"]
        reads = {"Read", "Grep", "Glob", "Agent", "mcp__tmux__list_panes", "mcp__tmux__read_pane",
                 "mcp__tmux__whoami", "mcp__tmux__find_turns"}
        self.assertEqual(set(allow), reads)
        self.assertEqual(s["permissions"]["defaultMode"], "dontAsk")
        for tool in ("Bash", "Edit", "Write", "mcp__tmux__message_agent", "mcp__tmux__send_keys",
                     "Read(~/.local/state/tmux-mcp/**)"):
            self.assertIn(tool, deny)
        guard, agents, paths = s["hooks"]["PreToolUse"]
        self.assertEqual(paths["matcher"], "Read|Grep|Glob")
        for tool in reads | {"Task"}:
            self.assertIsNone(re.search(guard["matcher"], tool), tool)
        for tool in ("Bash", "Write", "mcp__tmux__message_agent", "mcp__tmux__list_panes_x", "ReadX", "mcp__new__x"):
            self.assertIsNotNone(re.search(guard["matcher"], tool), tool)
        run = lambda cmd, p: subprocess.run(["sh", "-c", cmd], input=json.dumps(p), capture_output=True, text=True)
        self.assertEqual(run(guard["hooks"][0]["command"], {}).returncode, 2)
        cmd = agents["hooks"][0]["command"]
        self.assertEqual(run(cmd, {"tool_input": {"prompt": "x"}}).returncode, 0)
        for where in ("worktree", "remote"):
            self.assertEqual(run(cmd, {"tool_input": {"isolation": where}}).returncode, 2)
        self.assertLess(len((HERE / "master/instructions.md").read_text().splitlines()), 60)

    def test_a_closed_file_is_closed_however_it_is_spelled(self):
        self.up()
        closed, near = self.home / "closed", self.home / "closed-not"
        for d in (closed, near):
            d.mkdir()
            (d / "token").write_text("x")
        (self.home / "link").symlink_to(closed)
        (self.home / "master" / "way").symlink_to(closed / "token")
        cmd = json.loads((HERE / "master/settings.json").read_text())["hooks"]["PreToolUse"][2]["hooks"][0]["command"]

        def asked(tool, **inp):
            p = {"tool_name": tool, "cwd": str(self.home / "master"), "tool_input": inp}
            return subprocess.run(["sh", "-c", cmd], input=json.dumps(p), capture_output=True, text=True, env=self.env).returncode
        h = os.path.realpath(self.home)
        for path in (f"{h}/closed/token", "~/closed/token", f"{h}/CLOSED/Token", f"{h}/link/token", "way", "../closed/token",
                     f"{h}/closed-not/../closed/token", f"/System/Volumes/Data{h}/closed/token", "/.vol/1/2",
                     f"\n{h}/closed/token", f"{h}/closed/token\n", f"\u00a0{h}/closed/token\ufeff", f"{h}/clo\nsed/token",
                     f"{h}/nothing-here"):
            self.assertEqual(asked("Read", file_path=path), 2, path)
        (near / "two  words ü").write_text("x")
        for path in (f"{h}/closed-not/token", f" {h}/closed-not/token ", f"{h}/closed-not/two  words ü", "~/.claude/projects/x"):
            self.assertEqual(asked("Read", file_path=path), 0, path)
        self.assertEqual([asked("Grep", pattern="x", path=p) for p in (h, "/", f"{h}/closed", f"\n{h}/closed", "/System/Volumes/Data",
                                                                    "/System/Volumes", f"/System/Volumes/Data{h}", f"{h}/closed-not")],
                         [2] * 7 + [0])
        self.assertEqual([asked("Glob", pattern=p) for p in (f"{h}/closed/*", "~/closed/*", "../closed/*", f"\n{h}/closed/*", "**/*.md")],
                         [2, 2, 2, 2, 0])
        self.assertEqual((asked("Grep", pattern="x"), asked("Glob", pattern="*", path=h)), (0, 0))
        (self.state / "settings.json").unlink()
        self.assertEqual(asked("Read", file_path=f"{h}/closed-not/token"), 2)       # nothing to check by

    # -- quiet -------------------------------------------------------------
    def test_a_finish_is_never_an_unseen_one(self):
        win = self.up()
        self.tell("prompt")
        self.assertEqual(self.opt(win, "@agent_state"), "running")
        self.tell("stop")
        self.assertEqual(self.opt(win, "@agent_state"), "idle")
        self.assertNotEqual(self.opt(win, "@agent_seen_at"), "")
        self.assertEqual(self.opt(win, "@agent_summary"), "master")     # its name is fixed
        self.tell("fail")
        self.assertEqual(self.opt(win, "@agent_state"), "failed")       # its own row shows it
        self.tell("prompt")
        self.tell("limit")                  # a usage limit: red, no pause, no resume later
        self.assertEqual(self.opt(win, "@agent_state"), "failed")
        self.assertEqual(self.opt(win, "@agent_limit") + self.opt(win, "@agent_paused"), "")
        self.assertEqual(self.noted(), "")
        self.assertFalse((self.home / "HIS-HOOK-RAN").exists())

    def test_it_is_in_no_queue(self):
        if not os.access(AGENT_STATUS, os.X_OK):
            self.skipTest("agent-status is not built")
        win = self.up()
        c, _ = self.attach()
        listed = lambda: [l.split("\t")[0] for l in self.sh("list", script="agent-jump.sh").stdout.splitlines()]

        def ask(w, state, since):
            self.t("set", "-w", "-t", w, "@agent_kind", "claude", ";", "set", "-w", "-t", w, "@agent_state", state, ";",
                   "set", "-w", "-t", w, "@agent_since", f"{since} {state}")
        for state in ("needs-input", "failed", "done"):
            now = int(time.time())
            self.t("switch-client", "-c", c, "-t", "=other:")
            time.sleep(0.5)                     # the focus hooks of the last round
            self.t("set", "-wu", "-t", self.b, "@agent_state")
            # Alone in asking, it is nothing to go to.
            ask(win, state, now - 500)
            self.until(lambda: listed() == [], f"{state}: listed")
            self.notes.write_text("")
            self.sh("next", c, script="agent-jump.sh")
            self.assertEqual((self.at(c)[0], "nothing needs you" in self.noted()), ("other", True), state)
            # With another asking, later than it: that one, and no other.
            ask(self.b, state, now)
            self.until(lambda: listed() == [self.b], f"{state}: the other tab is not listed alone")
            self.sh("next", c, script="agent-jump.sh")
            self.arrives(c, "main", self.b)

    def test_the_pause_key_leaves_it_out(self):
        m = load_pause()
        row = lambda w, s: {**{f.lstrip("@"): "" for f in m.PANE_FIELDS}, "pane_id": "%" + w, "window_id": "@" + w,
                            "session_name": s, "location": f"{s}:1.1", "pane_current_command": "claude",
                            "agent_state": "running", "agent_kind": "claude", "pane_active": "1", "pane_pid": "1"}
        panes = {"%1": row("1", "main"), "%2": row("2", "master")}
        found = m.scan(panes, {}, {"@1": (True, "running"), "@2": (True, "running")})
        self.assertEqual([t["window_id"] for part in found for t in part], ["@1"])

    # -- it stays ------------------------------------------------------------
    def test_every_guarded_key_refuses(self):
        win = self.up()
        c, fd = self.attach()
        self.press(fd, META_W + META_W)
        self.arrives(c, "master", win)
        keys = {"⌘W": b"x", "⌘⇧W": b"\x0c", "⌘⌥R": b"\x0b", "⌘⌥T": b"R", "⌘T": b"c", "prefix t": b"t",
                "prefix T": b"T", "prefix v": b"v", "⌘R": b"k", "prefix Q": b"Q", "prefix H": b"H"}
        windows = self.t("list-windows", "-a", "-F", "#{window_id}")
        for name, key in keys.items():
            self.notes.write_text("")
            self.press(fd, PREFIX + key)
            self.until(self.noted, f"{name} said nothing")
            time.sleep(0.3)
            note = self.noted().strip()
            self.assertEqual(len(note.splitlines()), 1, (name, note))
            if name not in ("prefix T", "⌘R", "prefix Q", "prefix H"):     # those say it in their own words
                self.assertIn("master: this tab always stays", note, name)
            self.assertEqual(self.t("list-windows", "-a", "-F", "#{window_id}"), windows, name)
            self.assertEqual(self.at(c), ("master", win), name)
            self.assertEqual(self.t("list-clients", "-F", "#{client_key_table}"), "root", name)
        self.assertFalse((self.home / "pins.log").exists())     # no pin
        self.assertEqual(self.opt(win, "@agent_kept"), "")
        self.assertEqual(len(self.launches()), 1)

    def test_the_same_keys_still_work_elsewhere(self):
        self.up()
        c, fd = self.attach()
        self.go_to(c, "main", self.b)
        count = lambda: len(self.t("list-windows", "-t", "=main:").splitlines())
        n = count()
        self.press(fd, PREFIX + b"c")
        self.until(lambda: count() == n + 1, "⌘T opened nothing")
        self.press(fd, PREFIX + b"t")
        self.until(lambda: (self.home / "pins.log").exists(), "prefix t pinned nothing")
        self.assertEqual(self.noted(), "")

    def test_no_script_takes_it_away(self):
        win = self.up()
        pane = self.t("display", "-p", "-t", win, "#{pane_id}")
        self.assertEqual(self.sh("close", pane, script="closed-tabs.sh").returncode, 3)
        self.assertIn("master: this tab always stays", self.noted())
        self.sh("close", "--pin", pane, script="closed-tabs.sh")
        self.sh("stash", win, script="stash.sh")
        self.sh(win, script="settle.sh")
        self.sh("toggle", win, script="kept.sh")
        self.assertEqual(self.masters(), [win])
        self.assertEqual(self.t("display", "-p", "-t", win, "#{session_name}|#{@agent_kept}|#{@tab_busy}"), "master||")

    # -- the config ------------------------------------------------------------
    def test_the_config_parses_and_names_it(self):
        for name in ("tmux.conf", "spaces.conf"):
            r = self.t("source-file", "-n", str(self.conf / name), check=False)
            self.assertEqual((r.returncode, r.stderr), (0, ""), name)
        self.assertIn("master", self.t("show", "-gv", "@space_hidden_sessions").split())
        self.assertIn("master", self.t("show", "-gv", "@resurrect-exclude-sessions").split())
        hook = self.t("show", "-gv", "@resurrect-hook-post-restore-all")
        self.assertTrue(hook.endswith("master.sh' ensure"), hook)
        subprocess.run(["bash", "-n"], input=hook, text=True, check=True)

    def test_every_hidden_list_agrees(self):
        """Literals on purpose: each is read where a tmux call or a fork would
        be felt, or in another language. tmux.conf's is the one they copy."""
        def names(f, pat):
            m = re.search(pat, (SRC / f).read_text(), re.M)
            self.assertIsNotNone(m, f"{f}: no {pat}")
            return set(re.findall(r"[a-z][a-z-]+", m.group(1)))
        full = set(self.t("show", "-gv", "@space_hidden_sessions").split())
        self.assertIn("master", full)
        for f, pat in {
            "executable_kept.sh": r'^HIDDEN="(.*)"',
            "executable_agent-refresh.sh": r'^HIDDEN=".*#\{session_name\} \*, (.*) #\{@space_hidden_sessions\}',
            "../agent-ui/src/sessions/rows.rs": r"^pub const EXCLUDE: .* = \[(.*)\];",
        }.items():
            self.assertEqual(names(f, pat), full, f)
        # The stash, which these two name by itself (HOLD; a tab there is parked already).
        for f, pat in {
            "executable_stash.sh": r"""printf '%s\\n' "\$HOLD" (.*)$""",
            "executable_closed-tabs.sh": r'\[\[ " (.*) " == \*" \$sess "\* \]\]',
        }.items():
            self.assertEqual(names(f, pat), full - {"stash"}, f)
        # Where agents are listed: a pending space's claude is one of them.
        for f, pat in {
            "executable_agent-jump.sh": r'^EXCLUDE="(.*)"', "agent-core-lib.sh": r'^SLOT_EXCLUDE="(.*)"',
            "../agent-state/src/publish.rs": r'^pub const EXCLUDE: &str = "(.*)"',
        }.items():
            self.assertEqual(names(f, pat), full - {"pending"}, f)
        self.assertEqual(load_pause().EXCLUDE, full - {"pending"})
        # (The master is there as its constant.)
        self.assertEqual(names("../agent-ui/src/model.rs", r"^pub const HIDDEN: .* = \[(.*)\];"), full - {"pending", "stash", "master"})


if __name__ == "__main__":
    unittest.main()
