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
Its hands' other side, the gateway's hook.ts and shim.ts, is a fake in a folder
of the test's own ($MASTER_HANDS), run by the real bun; where a test sets none
they are missing, as on a Mac without the gateway.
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
from unittest import mock
import uuid

HERE = Path(__file__).resolve().parents[1]
SRC = HERE / "scripts"
TMUX = shutil.which("tmux")
JQ = shutil.which("jq")
BUN = shutil.which("bun")
AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
    "~/.cache/agent-state/target/release/agent-status")
SCRIPTS = ("master.sh", "master-guard.sh", "master-shell.sh", "nav.sh", "closed-tabs.sh", "tab-busy-lib.sh", "kept.sh",
           "stash.sh", "settle.sh", "stash-root-keys.conf", "agent-jump.sh", "agent-tab-indicator.sh", "agent-core-lib.sh",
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

# It logs what it is told and what tmux showed then, and answers as the file `say` beside it has it.
FAKE_HOOK = r'''
const e = await Bun.stdin.json(), dir = import.meta.dir;
const tmux = Bun.spawnSync(["tmux", "display-message", "-p", "-t", process.env.TMUX_PANE ?? "", "#{@agent_keyed}|#{@agent_state}"]);
require("fs").appendFileSync(dir + "/log", JSON.stringify({ ...e, tmux: tmux.stdout.toString().trim() }) + "\n");
const say = await Bun.file(dir + "/say").json();
if (say.sleep) await Bun.sleep(say.sleep);
if (say.out) console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: e.hook_event_name, additionalContext: say.out } }));
if (say.err) console.error(say.err);
process.exit(say.exit ?? 0);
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
            "autoMode": {"environment": ["$defaults", "his Mac"], "allow": ["his site"], "classifyAllShell": True},
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "touch $HOME/HIS-HOOK-RAN"}]}]},
            "permissions": {"allow": ["Bash(git:*)"], "deny": ["Read(~/closed/**)", "mcp__closed"]}}))
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "MASTER_DIR", "MASTER_SCRIPTS", "MASTER_HANDS", "MASTER_VOICE", "CLAUDE_CONFIG_DIR")}
        sockdir = os.path.realpath(tempfile.mkdtemp(prefix="mt-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, sockdir, True)
        self.state = self.home / ".local" / "state" / "tmux-master"
        self.env.update(TMUX_TMPDIR=sockdir, TERM="xterm-256color", HOME=str(self.home), AGENT_STATE_NOTICE="",
                        XDG_STATE_HOME=str(self.home / ".local" / "state"), LC_ALL="en_US.UTF-8",
                        MASTER_VOICE="0",           # only the tests of it have it on, as it is live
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
        self.assertEqual(arg("--tools"), "Read,Grep,Glob,Agent,WebSearch,WebFetch")
        self.assertEqual(arg("--setting-sources"), "")
        self.assertEqual(arg("--permission-mode"), "auto")
        for flag in ("--strict-mcp-config", "--no-chrome"):
            self.assertIn(flag, argv)
        self.assertNotIn("--channels", " ".join(argv))      # his voice is off
        self.assertEqual(argv[argv.index("--mcp-config") + 2], "--no-chrome")
        given = json.loads(Path(arg("--settings")).read_text())
        mine = json.loads((HERE / "master/settings.json").read_text())
        # His look, his denials and what he told auto mode; none of his hooks, allows or model.
        self.assertEqual(given["autoMode"], {"environment": ["$defaults", "his Mac", *mine["autoMode"]["environment"][1:]],
                                             "allow": ["his site"], "classifyAllShell": True, "soft_deny": mine["autoMode"]["soft_deny"]})
        self.assertEqual((given["theme"], given["editorMode"]), ("dark", "vim"))
        self.assertEqual(given["hooks"], mine["hooks"])
        self.assertEqual(given["permissions"]["allow"], mine["permissions"]["allow"])
        self.assertEqual(given["env"].keys() - {"CLAUDE_CODE_TMUX_TRUECOLOR"}, mine["env"].keys())
        self.assertNotIn("model", given)
        self.assertEqual(given["enabledPlugins"], {"harness-guards@harness": True})     # his rules for mail and the house
        self.assertEqual(set(given["permissions"]["deny"]),
                         set(mine["permissions"]["deny"]) | {"Read(~/closed/**)", "mcp__closed"})
        for f in ("--mcp-config", "--append-system-prompt-file"):
            self.assertTrue(Path(arg(f)).is_file(), arg(f))

    def test_only_what_is_on_its_own_list(self):
        s = json.loads((HERE / "master/settings.json").read_text())
        allow, deny = s["permissions"]["allow"], s["permissions"]["deny"]
        reads = {"Read", "Grep", "Glob", "Agent", "mcp__tmux__list_panes", "mcp__tmux__read_pane",
                 "mcp__tmux__whoami", "mcp__tmux__find_turns"}
        hands = {f"mcp__hands__{t}" for t in ("tell", "stop", "start", "adopt", "detach", "tab")}
        # The shell and the web's pages are on no list: an allow would keep auto mode from looking at them.
        asked = {"mcp__pty__run", "WebFetch"}
        self.assertEqual(set(allow), reads | hands | {"WebSearch", "mcp__pty__read_pty"})
        self.assertEqual(s["permissions"]["defaultMode"], "auto")
        self.assertFalse(asked & set(deny))
        # No other Claude session gets a word in, from this Mac or through claude.ai.
        self.assertEqual([s[k] for k in ("crossSessionInbound", "isolatePeerMachines", "disableRemoteControl")],
                         ["refuse", True, True])
        for tool in ("Bash", "Edit", "Write", "mcp__tmux__message_agent", "mcp__tmux__send_keys",
                     "mcp__tmux__wake_me", "mcp__pty__send_keys", "mcp__pty__spawn_pty",
                     "Read(~/.local/state/tmux-mcp/**)",
                     "Read(~/.config/mobile-gateway/**)", "Read(//**/*.p8)",
                     "mcp__hands__answer", "mcp__easel", "mcp__computer-use"):
            self.assertIn(tool, deny)
        guard, agents, *_ = s["hooks"]["PreToolUse"]
        for tool in set(allow) | asked | {"Task", "mcp__kite__tell", "mcp__kite__cancel_order"}:
            self.assertIsNone(re.search(guard["matcher"], tool), tool)
        for tool in ("Bash", "Write", "mcp__tmux__message_agent", "mcp__tmux__list_panes_x", "ReadX", "mcp__new__x",
                     "mcp__pty__send_keys", "mcp__pty__run_x", "mcp__hands__answer", "mcp__hands__tell_x", "mcp__kite__", "mcp__kitex__tell"):
            self.assertIsNotNone(re.search(guard["matcher"], tool), tool)
        run = lambda cmd, p: subprocess.run(["sh", "-c", cmd], input=json.dumps(p), capture_output=True, text=True)
        self.assertEqual(run(guard["hooks"][0]["command"], {}).returncode, 2)
        cmd = agents["hooks"][0]["command"]
        self.assertEqual(run(cmd, {"tool_input": {"prompt": "x"}}).returncode, 0)
        for where in ("worktree", "remote"):
            self.assertEqual(run(cmd, {"tool_input": {"isolation": where}}).returncode, 2)
        self.assertLess(len((HERE / "master/instructions.md").read_text().splitlines()), 190)

    def its_hook(self, matcher):
        """The command of the PreToolUse hook that master/settings.json has under this matcher (the first, if more)."""
        groups = json.loads((HERE / "master/settings.json").read_text())["hooks"]["PreToolUse"]
        return next(g["hooks"][0]["command"] for g in groups if g["matcher"] == matcher)

    LOOKED = (0, '"Read-only command LOOKS')

    def shell(self, command, **more):
        """(exit, stdout) of the shell's hook for a command, with a stand-in for the hook that knows a look."""
        looks = self.home / ".claude/hooks/pty-read-only.ts"
        looks.parent.mkdir(exist_ok=True)
        looks.write_text("""
const { command } = (await Bun.stdin.json()).tool_input;
if (/^(ls|cat|cd|ps|tmux|grep|find)/.test(command)) console.log('"Read-only command LOOKS');
if (command.startsWith("rmk")) console.log('"reMarkable');
""")
        p = {"hook_event_name": "PreToolUse", "tool_name": "mcp__pty__run", "tool_input": {"command": command}, **more}
        r = subprocess.run(["sh", "-c", self.its_hook("mcp__pty__run")], input=json.dumps(p), capture_output=True, text=True, env=self.env)
        return r.returncode, r.stdout.strip()

    def test_its_shell_looks_freely_and_does_more_only_with_a_permit(self):
        self.hands(exit=0)      # the gateway: a turn that he typed
        self.assertEqual([self.shell(c) for c in ("ls", "rm x", "rmk put x.pdf")], [self.LOOKED, (0, ""), (0, "")])
        self.assertEqual([self.shell(c, agent_id="a") for c in ("ls", "rm x")], [self.LOOKED, (2, "")])
        for no in (2, 1):       # one that he spoke; no gateway
            self.hands(exit=no)
            self.assertEqual([self.shell(c) for c in ("ls", "rm x", "cat a/us*")], [self.LOOKED, (2, ""), (2, "")])

    def test_a_look_in_its_shell_names_what_it_reads(self):
        self.hands(exit=0)
        # A subagent gets no permit, so 2 is "no plain look".
        for why, commands in {
            "a closed name, however it is spelled": (
                "cat ~/.local/state/tmux-mcp/x", "cat a/tmux-m''cp/x", "cat a/TMUX-MCP/x", "cat a/user\\-token", "cat /.vol/1/2",
                "cat a/user-to\\\nken", 'cat "a/user-to\\\nken"', "cat a/u\u017fer-token",
                "cat a/AuthKey_X.p8", "cat a/x.PEM | head", "cat a/b.key", "cat a/apns.json"),
            "a name that the shell makes up": (
                "cat a/us*", "cat a/us?r", "cat a/[u]x", "cat a/{u,v}", "cat a/(u|v)", "cat $X", 'cat "$X"', "cat `x`", "cat !!:s/_/-/",
                "cd tmux-pty-mcp && cd pty- ''"),
            "quotes that only seem to be around it": ("""cat "a'" b* "'" """, "cat a # '\ncat b* # '"),
            "a search through a folder": (
                "grep -rh . a", "grep -1r x a", "grep --recurs . a", "grep -d recurse . a", 'grep -E "a|." -r a', "grep '' -''r a",
                "git grep --no-index x a", "git diff a b", "git -C ~ diff a b", "diff -r a b", "ls; rg x"),
            "a program that gets or builds the name by itself": (
                'find a -name "user-toke?" -print0 | sort --files0-from=/dev/stdin', """cat a | awk 'BEGIN{ARGV[1]="us" "er"}1'""",
                "echo x | sed -n -f - a", "ls a | xargs cat", "tmux list-windows -F '#(cat a)'",
                "tmux display-message -p '#%(cat a)'", "tmux list-sessions -F '#{E:#{a:35}(cat a)}'", "tmux list-windows -F '#{version}##{x}'", "ls\ncat2 a", "X=1 cat a"),
        }.items():
            for c in commands:
                self.assertEqual(self.shell(c, agent_id="a"), (2, ""), (why, c))
        for c in ("tmux list-windows -a -F '#{window_id} $x | y'", 'tmux list-windows -F "#{window_id}*"', "ps -Aro pid,pcpu,command | head -15 | cut -c1-220",
                  "grep -n 'a*|b' b", "cat a 2>&1 | head -5; ls b", "find a -name '*.log' 2>/dev/null", "cd ~/a && git log --oneline -5",
                  "grep -A3 x a | sort -n", "cat a | sed -n '1,20p'", "ls a && echo '---' && git -C ~/a status --short"):
            self.assertEqual(self.shell(c, agent_id="a"), self.LOOKED, c)

    def test_a_closed_file_is_closed_however_it_is_spelled(self):
        self.up()
        closed, near = self.home / "closed", self.home / "closed-not"
        for d in (closed, near):
            d.mkdir()
            (d / "token").write_text("x")
        (self.home / "link").symlink_to(closed)
        (self.home / "master" / "way").symlink_to(closed / "token")
        cmd = self.its_hook("Read|Grep|Glob")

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

    # -- its hands ---------------------------------------------------------
    def hands(self, **say):
        """The gateway's side, and what its hook says."""
        if not BUN:
            self.skipTest("needs bun")
        d = self.tmp / "hands"
        d.mkdir(exist_ok=True)
        (d / "hook.ts").write_text(FAKE_HOOK)
        (d / "shim.ts").write_text('console.log("shim " + import.meta.dir, ...process.argv.slice(2));')
        (d / "say").write_text(json.dumps(say))
        self.env["MASTER_HANDS"] = str(d)
        self.t("set-environment", "-g", "MASTER_HANDS", str(d))
        return d

    def told(self):
        log = self.tmp / "hands" / "log"
        return [json.loads(l) for l in log.read_text().splitlines()] if log.exists() else []

    def hook(self, event, win=None, **more):
        """All the hooks of one event as claude runs them: [(exit, stdout, stderr)]."""
        e = dict(self.env)
        if win:
            e.update(TMUX=f"{self.t('display', '-p', '#{socket_path}')},{self.pid},0",
                     TMUX_PANE=self.t("display", "-p", "-t", win, "#{pane_id}"))
        p = json.dumps(dict(session_id="1" * 8, hook_event_name=event, cwd=str(self.home), **more))

        def matches(m):     # claude's rule: plain names are names, all else is a pattern
            tool = more.get("tool_name", "")
            return not m or (tool in m.split("|") if re.fullmatch(r"[\w|]+", m) else re.search(m, tool))
        groups = json.loads((HERE / "master/settings.json").read_text())["hooks"][event]
        runs = [subprocess.run(["sh", "-c", h["command"]], input=p, text=True, capture_output=True, env=e, timeout=60)
                for g in groups if matches(g.get("matcher")) for h in g["hooks"]]
        return [(r.returncode, r.stdout, r.stderr) for r in runs]

    def refused(self, tool, **more):
        return any(code == 2 for code, _, _ in self.hook("PreToolUse", tool_name=tool, tool_input={"id": "%1"}, **more))

    def test_the_gateway_hears_of_each_turn_before_the_marks_are_gone(self):
        self.hands()
        win = self.up()
        self.t("set", "-w", "-t", win, "@agent_keyed", f"{int(time.time())} peer")
        self.tell("prompt")
        self.assertEqual((self.opt(win, "@agent_keyed"), self.opt(win, "@agent_state")), ("", "running"))
        self.tell("stop")
        self.tell("fail")
        self.t("send-keys", "-t", "=master:", "quit", "Enter")
        self.until(lambda: len(self.told()) >= 5, "the end was not reported")
        told = self.told()
        self.assertEqual([e["hook_event_name"] for e in told][:5],
                         ["SessionStart", "UserPromptSubmit", "Stop", "StopFailure", "SessionEnd"])
        self.assertEqual({e["session_id"] for e in told}, {self.launches()[0][-1]})
        self.assertEqual(told[1]["prompt"], "Please look into the billing bug of the web shop")
        self.assertRegex(told[1]["tmux"], r"^\d+ peer\|idle$")

    def test_what_both_say_to_the_model_is_one_answer(self):
        self.hands(out="only look")
        win = self.up()
        said = lambda: self.hook("UserPromptSubmit", win, prompt="do it")
        [(code, out, _)] = said()
        self.assertEqual((code, json.loads(out)["hookSpecificOutput"]),
                         (0, {"hookEventName": "UserPromptSubmit", "additionalContext": "only look"}))
        self.tell("stop")
        self.t("set", "-w", "-t", win, "@agent_keyed", f"{int(time.time())} peer")
        [(code, out, _)] = said()
        text = json.loads(out)["hookSpecificOutput"]["additionalContext"]
        self.assertRegex(text, r"(?s)^This turn was started by a message from @peer.*\n\nonly look$")
        self.assertEqual([*self.state.glob("said.*")], [])

    def test_without_the_gateway_a_prompt_goes_through_and_a_call_does_not(self):
        win = self.up()
        bun = self.home / ".local/bin/bun"

        def check(why):
            self.t("set", "-w", "-t", win, "@agent_state", "idle")
            began = time.time()
            self.assertEqual([r[:2] for r in self.hook("UserPromptSubmit", win, prompt="hello")], [(0, "")], why)
            took = time.time() - began
            self.assertEqual(self.opt(win, "@agent_state"), "running", why)
            for event in ("Stop", "StopFailure", "SessionStart", "SessionEnd"):
                self.assertEqual({r[0] for r in self.hook(event)}, {0}, (why, event))
            self.assertTrue(self.refused("mcp__hands__tell"), why)
            self.assertFalse(self.refused("mcp__tmux__list_panes"), why)
            return took
        check("no files")
        self.stub(bun, "#!/bin/sh\nexit 127\n")
        self.hands()
        check("no bun")
        bun.unlink()
        for code in (1, 2, 3):      # 2 would take a prompt away, or keep a turn from ending
            self.hands(exit=code, err="no")
            check(f"exit {code}")
        self.hands()
        quick = min(self.took(win) for _ in range(3))
        self.hands(sleep=20_000)
        self.assertLess(check("slow"), quick + 1.5)     # half a second, and a busy Mac's share

    def took(self, win):
        began = time.time()
        self.hook("UserPromptSubmit", win, prompt="hello")
        return time.time() - began

    def test_a_call_needs_the_gateways_yes_and_is_never_a_subagents(self):
        self.hands()
        call = lambda **more: self.hook("PreToolUse", tool_name="mcp__hands__tell", tool_input={"id": "%1", "text": "x"}, **more)
        self.assertEqual(call(), [(0, "", "")])
        self.assertEqual(self.told()[-1]["tool_input"], {"id": "%1", "text": "x"})
        for tool in ("stop", "start", "adopt", "detach", "tab"):
            self.assertFalse(self.refused("mcp__hands__" + tool), tool)
        asked = len(self.told())
        # The gateway would say yes to all of these.
        for tool in ("hands__tell", "hands__start", "hands__tab", "hands__answer", "kite__tell", "kite__answer"):
            self.assertTrue(self.refused("mcp__" + tool, agent_id="a1", agent_type="general-purpose"), tool)
        self.assertFalse(self.refused("mcp__kite__answer"))         # the voice's go the same way
        for tool in ("mcp__hands__answer", "mcp__tmux__message_agent", "Bash"):
            self.assertTrue(self.refused(tool), tool)
        self.assertEqual([e for e in self.told()[asked:] if e.get("agent_id")], [])
        self.hands(exit=2, err="Not in a turn that he spoke.")
        self.assertTrue(self.refused("mcp__kite__answer"))
        self.assertEqual(call(), [(2, "", "Not in a turn that he spoke.\n")])

    def test_the_server_is_the_gateways_shim(self):
        d = self.hands()
        s = json.loads((HERE / "master/mcp.json").read_text())["mcpServers"]
        voice = json.loads((HERE / "master/voice-mcp.json").read_text())["mcpServers"]
        self.assertEqual((set(s), set(voice)), ({"tmux", "pty", "hands"}, {"kite"}))
        for server, said in ((s["hands"], ""), (voice["kite"], " kite")):
            for scripts in ("$HOME/.config/tmux/scripts", str(self.home / ".config/tmux/scripts")):      # claude fills in ${NAME:-default}
                args = [re.sub(r"\$\{MASTER_SCRIPTS:-[^}]*\}", lambda _: scripts, a) for a in server["args"]]
                r = subprocess.run([server["command"], *args], env=self.env, capture_output=True, text=True, timeout=60)
                self.assertEqual(r.stdout, f"shim {os.path.realpath(d)}{said}\n", r.stderr)

    # -- his voice (on in master.sh) -----------------------------------------
    def test_with_his_voice_the_channel_comes_in_and_nothing_else(self):
        d = self.hands()
        (d / "voice-rules.ts").write_text('console.log("THE RULES");')
        self.t("set-environment", "-g", "MASTER_VOICE", "1")
        self.up()
        [argv] = self.launches()
        self.assertNotIn("--strict-mcp-config", argv)       # a strict claude takes no channel
        self.assertIn("--channels=plugin:tmux-channel@tmux-mcp", argv)
        for flag, n in (("--mcp-config", 2), ("--append-system-prompt-file", 1)):
            at = argv.index(flag) + 1
            self.assertTrue(all(Path(f).is_file() for f in argv[at:at + n]), flag)
            self.assertTrue(argv[at + n].startswith("--"), flag)
        self.assertEqual(argv[argv.index("--setting-sources") + 1], "")     # with this his own servers and plugins stay out
        given = json.loads((self.state / "settings.json").read_text())
        mine = json.loads((HERE / "master/settings.json").read_text())
        self.assertEqual(given["enabledPlugins"], {"harness-guards@harness": True, "tmux-channel@tmux-mcp": True})
        self.assertEqual((given["disableClaudeAiConnectors"], given["enableArtifact"]), (True, False))
        self.assertEqual(given["env"]["ENABLE_TOOL_SEARCH"], "false")
        self.assertIn("CLAUDE_CODE_AUTO_COMPACT_WINDOW", given["env"])
        self.assertEqual(given["permissions"]["allow"], mine["permissions"]["allow"] + ["mcp__kite__*"])
        self.assertLessEqual(set(mine["permissions"]["deny"]) | {"mcp__closed"}, set(given["permissions"]["deny"]))
        # Of the hooks it only adds one and lets one run beside: all that refuse a call stand.
        [beat], [same] = given["hooks"].pop("PostToolUse"), mine["hooks"].pop("PostToolUse")
        self.assertIs(beat["hooks"][0].pop("async"), True)
        self.assertEqual(beat, same)
        self.assertIn("master.sh\" report", given["hooks"].pop("PreCompact")[0]["hooks"][0]["command"])
        self.assertEqual((given["hooks"], given["crossSessionInbound"]), (mine["hooks"], "refuse"))
        self.assertIs(given["promptSuggestionEnabled"], False)
        page, voice = ((HERE / "master" / f).read_text() for f in ("instructions.md", "voice.md"))
        self.assertEqual((self.state / "voice.md").read_text(), f"{page}{voice}\nTHE RULES\n")

    def test_what_he_spoke_waits_for_the_gateway_and_for_nothing_else(self):
        win = self.up()
        running = lambda: self.opt(win, "@agent_state") == "running"
        self.env["MASTER_VOICE"] = "1"
        ui = self.home / ".config/tmux/scripts/agent-tab-indicator.sh"
        real = ui.read_text()
        self.stub(ui, real.replace("\n", "\nsleep 2\n", 1))
        self.hands(exit=3)
        began = time.time()
        self.assertEqual(self.hook("UserPromptSubmit", win, prompt="go"), [(0, "", "")])
        self.assertLess(time.time() - began, 1.5)
        self.assertFalse(running())
        self.until(running, "the row was not marked")
        # Any other: the marks are read before they are gone, and the indicator's text is the model's.
        self.stub(ui, real)
        self.tell("stop")
        self.hands(out="only look")
        self.assertIn("only look", self.hook("UserPromptSubmit", win, prompt="do it")[0][1])
        self.assertTrue(running())

    def test_while_agents_are_paused_what_he_spoke_is_not_looked_up_as_a_schedule(self):
        win = self.up()
        self.env["MASTER_VOICE"] = "1"
        paused, looks = self.tmp / "pause", self.tmp / "looks"
        paused.mkdir()
        (paused / "holding").touch()
        (paused / "paused.json").write_text("{}")
        self.env["AGENT_PAUSE_STATE_DIR"] = str(paused)
        gate = self.tmp / "gate.sh"
        self.stub(gate, f'#!/bin/sh\necho "$1 $2" >>"{looks}"\nexit 1\n')
        self.env["AGENT_GATE_SH"] = str(gate)
        self.hands(exit=3)
        self.hook("UserPromptSubmit", win, prompt="go")
        self.until(lambda: self.opt(win, "@agent_state") == "running", "the row was not marked")
        self.assertFalse(looks.exists())
        self.tell("stop")
        self.hands()
        self.hook("UserPromptSubmit", win, prompt="go")
        self.assertEqual(looks.read_text(), "scheduled 10\n")      # any other: as ever

    def test_with_his_voice_a_subagents_call_is_still_refused(self):
        self.env["MASTER_VOICE"] = "1"
        self.hands()
        self.assertFalse(self.refused("mcp__kite__tell"))
        asked = len(self.told())
        self.assertTrue(self.refused("mcp__kite__tell", agent_id="a1", agent_type="Explore"))
        self.assertEqual(len(self.told()), asked)
        self.assertFalse(self.refused("mcp__kite__tell", agent_id=None))

    def test_the_voices_rules_missing_or_slow_hold_up_no_start(self):
        d = self.hands()
        self.t("set-environment", "-g", "MASTER_VOICE", "1")
        half = ('console.log("HALF"); process.exit(1);', 'console.log("HALF"); await Bun.sleep(30_000);')
        for rules, voice in ((None, False), (half[0], False), ('console.log("THE RULES");', True), *((h, True) for h in half)):
            if rules:
                (d / "voice-rules.ts").write_text(rules)
            began = time.time()
            self.up()
            self.assertLess(time.time() - began, 15)
            argv = self.launches()[-1]
            # None yet: a start without his voice, which the gateway then answers itself.
            self.assertEqual(any(a.startswith("--channels") for a in argv), voice, rules)
            self.assertEqual("--strict-mcp-config" in argv, not voice, rules)
            self.assertEqual("mcp__kite__*" in (self.state / "settings.json").read_text(), voice, rules)
            told = Path(argv[argv.index("--append-system-prompt-file") + 1]).read_text()
            self.assertEqual("THE RULES" in told, voice, rules)      # the last good ones
            self.assertNotIn("HALF", told)
            self.assertNotIn("voice", self.screen())
            self.t("kill-session", "-t", "=master")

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
        rec = {"family": {"parent": None}, "v": {"pausable": {"value": True, "why": "running"},
                                                 "paused_by_parent": {"value": False, "why": ""}}}
        with mock.patch.object(m, "list_panes", return_value=panes), \
                mock.patch.object(m, "agent_records", return_value={}), \
                mock.patch.object(m, "status_agents", return_value={"@1": rec, "@2": rec}):
            plan = m.plan_pause()
        self.assertEqual([t["window_id"] for t in plan.targets], ["@1"])
        self.assertEqual(plan.idle + plan.unidentified, [])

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
