"""mru-session-switch.sh's per-session agent rollup (`decorate`).

The rank comes from agent-status's published @agent_show: a REAL private tmux
server (`-f /dev/null -L`, private TMUX_TMPDIR, $TMUX unset, killed after),
raw agent options set on its windows, then the built `agent-status publish`
(state, pause and session files in temp dirs) writes @agent_show. Run with
unittest or pytest.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import unittest

SCRIPTS = Path(os.environ.get(
    "AGENT_TMUX_SCRIPTS",
    str(Path.home() / ".local/share/chezmoi/dot_config/tmux/scripts")))
MRU = SCRIPTS / "executable_mru-session-switch.sh"
AGENT_STATUS = Path(os.environ.get("AGENT_STATUS_BIN") or Path.home() / ".cache/agent-state/target/release/agent-status")
COLOURS = {"243;139;168": "red", "249;226;175": "yellow", "166;227;161": "green", "245;194;231": "pink",
           "108;112;134": "grey"}


@unittest.skipUnless(shutil.which("tmux") and AGENT_STATUS.exists(), "tmux and a built agent-status required")
class RollupTests(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="mru-", dir="/private/tmp"))     # short: sun_path
        self.addCleanup(shutil.rmtree, self.dir, True)
        for d in ("home", "sessions", "pause", "status"):
            (self.dir / d).mkdir()
        self.name = f"mru{os.getpid()}"
        base = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.tenv = dict(base, TMUX_TMPDIR=str(self.dir))
        self.addCleanup(subprocess.run, ["tmux", "-L", self.name, "kill-server"], env=self.tenv, capture_output=True)
        self.t("-f", "/dev/null", "new-session", "-d", "-s", "home", "/bin/sleep 600")
        sock = self.t("display", "-p", "-t", "home", "#{socket_path}")
        self.env = dict(base, HOME=str(self.dir / "home"), TMUX=f"{sock},0,0", TMUX_TMPDIR=str(self.dir),
                        AGENT_STATUS_BIN=str(AGENT_STATUS), AGENT_STATUS_CLAUDE_SESSIONS=str(self.dir / "sessions"),
                        AGENT_PAUSE_STATE_DIR=str(self.dir / "pause"), AGENT_STATUS_DIR=str(self.dir / "status"),
                        AGENT_STATUS_NOTICE="", AGENT_STATE_NOTICE="", LANG="en_US.UTF-8")

    def t(self, *args):
        r = subprocess.run(["tmux", "-L", self.name, *args], env=self.tenv, capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def win(self, session, **opts):
        if subprocess.run(["tmux", "-L", self.name, "has-session", "-t", f"={session}"], env=self.tenv,
                          capture_output=True).returncode:
            self.t("new-session", "-d", "-s", session, "/bin/sleep 600")
        w = self.t("new-window", "-d", "-t", f"{session}:", "-P", "-F", "#{window_id}", "/bin/sleep 600")
        for k, v in opts.items():
            self.t("set-option", "-w", "-t", w, k, str(v))
        return w

    def publish(self):
        r = subprocess.run([str(AGENT_STATUS), "publish"], env=self.env, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)

    def decorate(self, *sessions):
        src = re.sub(r'^main "\$@"\s*$', "", MRU.read_text(), flags=re.M)
        f = self.dir / "mru.sh"
        f.write_text(src + '\ndecorate "$1"\n')
        r = subprocess.run(["bash", str(f), "\n".join(sessions)], env=self.env, capture_output=True, text=True,
                           timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = {}
        for line in r.stdout.splitlines():
            name, deco = line.split("\t", 1)
            m = re.search(r"\x1b\[38;2;([0-9;]+)m●", deco)
            out[name] = (COLOURS[m.group(1)] if m else "", re.sub(r"\x1b\[[0-9;]*m", "", deco))
        return out

    def test_rank_is_agent_status_show(self):
        now = int(time.time())
        # A seen gate (idle with a live @agent_pending) still needs you: rank 1.
        self.win("gate", **{"@agent_state": "idle", "@agent_since": f"{now - 60} idle", "@agent_pending": now})
        # A cua tail on a finished turn is not in flight: idle.
        self.win("tail", **{"@agent_state": "idle", "@agent_since": f"{now - 60} idle", "@agent_cua": "1"})
        # done with the pause key's flag is paused: idle rank, never needing you.
        self.win("flag", **{"@agent_state": "done", "@agent_since": f"{now - 60} done", "@agent_paused": now})
        # done + a cua tail is done.
        self.win("done", **{"@agent_state": "done", "@agent_since": f"{now - 60} done", "@agent_cua": "1"})
        # A parent held by its running child is working; the child itself is
        # folded in; an asking child counts.
        p = self.win("fam", **{"@agent_state": "idle", "@agent_since": f"{now - 60} idle"})
        self.win("fam", **{"@agent_state": "running", "@agent_since": f"{now - 30} running", "@agent_child": p})
        names = ("gate", "tail", "flag", "done", "fam", "home")
        self.assertEqual({n: d for n, d in self.decorate(*names).items() if d[1]}, {})   # nothing published yet
        self.publish()
        got = self.decorate(*names)
        self.assertEqual(got["gate"], ("yellow", "● 1 needs you"))
        self.assertEqual(got["tail"], ("grey", "● 1 idle"))
        self.assertEqual(got["flag"], ("grey", "● 1 idle"))
        self.assertEqual(got["done"], ("green", "● 1 needs you"))
        self.assertEqual(got["fam"], ("pink", "● 1 working"))
        self.assertEqual(got["home"], ("", ""))                                       # no agent: no rollup
        self.win("fam", **{"@agent_state": "needs-input", "@agent_since": f"{now - 10} needs-input",
                           "@agent_child": p})
        self.publish()
        self.assertEqual(self.decorate("fam")["fam"], ("yellow", "● 1 needs you · 1 working"))


@unittest.skipUnless(shutil.which("tmux"), "tmux required")
class PickTests(unittest.TestCase):
    """main's pick: a stub fzf on PATH picks the row, a tmux shim logs every
    call (then runs the private server's tmux), NOTIFY_SH logs any message."""

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="mru-", dir="/private/tmp"))     # short: sun_path
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.name = f"mrupick{os.getpid()}"
        base = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.tenv = dict(base, TMUX_TMPDIR=str(self.dir))
        self.addCleanup(subprocess.run, ["tmux", "-L", self.name, "kill-server"], env=self.tenv, capture_output=True)
        self.t("-f", "/dev/null", "new-session", "-d", "-s", "home", "/bin/sleep 600")
        sock = self.t("display", "-p", "-t", "home", "#{socket_path}")
        bin_ = self.dir / "bin"
        bin_.mkdir()
        self.calls, self.notes = self.dir / "tmux-calls", self.dir / "notes"
        real = shutil.which("tmux")
        (bin_ / "tmux").write_text(f'#!/bin/sh\nprintf "%s|" "$@" >> "{self.calls}"\necho >> "{self.calls}"\n'
                                   f'exec "{real}" "$@"\n')
        (bin_ / "notify").write_text(f'#!/bin/sh\necho "$*" >> "{self.notes}"\n')
        for f in ("tmux", "notify"):
            (bin_ / f).chmod(0o755)
        self.bin = bin_
        self.env = dict(base, HOME=str(self.dir), TMUX=f"{sock},0,0", TMUX_TMPDIR=str(self.dir),
                        PATH=f"{bin_}:{base['PATH']}", NOTIFY_SH=str(bin_ / "notify"), PREVIEW_DISABLED="1")

    def t(self, *args):
        r = subprocess.run(["tmux", "-L", self.name, *args], env=self.tenv, capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def pick(self, selection, query=""):
        (self.bin / "fzf").write_text(f"#!/bin/sh\ncat >/dev/null\nprintf '%s\\n%s\\n' '{query}' '{selection}'\n")
        (self.bin / "fzf").chmod(0o755)
        subprocess.run(["bash", str(MRU)], env=self.env, capture_output=True, text=True, timeout=30)
        calls = self.calls.read_text().splitlines() if self.calls.exists() else []
        notes = self.notes.read_text() if self.notes.exists() else ""
        return calls, notes

    def session(self, name):
        """Make session NAME; its id ($N), what the switch must name."""
        return self.t("new-session", "-d", "-s", name, "-P", "-F", "#{session_id}", "/bin/sleep 600")

    def test_an_existing_session_with_a_space_is_switched_to(self):
        sid = self.session("my proj")
        calls, notes = self.pick("my proj")
        self.assertEqual(notes, "")
        self.assertIn(f"switch-client|-t|{sid}|", calls)
        self.assertFalse([c for c in calls if c.startswith("command-prompt|")], calls)

    def test_an_existing_session_with_a_colon_or_dot_is_switched_to(self):
        # As a target "a:b" is session a, window b: the pick goes by exact name.
        for name in ("a:b", "c.d"):
            sid = self.session(name)
            self.calls.unlink(missing_ok=True)
            calls, notes = self.pick(name)
            self.assertEqual(notes, "", name)
            self.assertIn(f"switch-client|-t|{sid}|", calls)

    def test_typing_session_colon_window_does_not_jump_to_that_window(self):
        self.session("p")
        calls, notes = self.pick("", query="p:0")
        self.assertIn("Invalid session name", notes)
        self.assertFalse([c for c in calls if c.startswith(("command-prompt|", "switch-client|"))], calls)

    def test_a_new_name_with_a_space_is_still_refused(self):
        calls, notes = self.pick("", query="new proj")
        self.assertIn("Invalid session name", notes)
        self.assertFalse([c for c in calls if c.startswith(("command-prompt|", "switch-client|"))], calls)


if __name__ == "__main__":
    unittest.main()
