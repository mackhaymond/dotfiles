"""scripts/agent-sleep.sh (the sleep verbs of agent-refresh.sh): an idle Claude
Code tab's process ends, its tab stays with a viewer of its last screen, and a
wake resumes it in the same pane.

Reuses test_agent_refresh.py's harness: a REAL private tmux server, the fake
`claude` (a C program that registers itself as Claude Code does and exits on
SIGTERM), the real stash.sh, closed-tabs.sh and agent-status. The viewer is a
stub (AGENT_SLEEP_VIEWER): it blocks on its terminal, exits 0 on SIGUSR1, on
two Spaces within a second or on Enter, 1 on SIGTERM/SIGHUP, and logs its argv
to home/viewer.log. The memory pressure is home/pressure, through a sysctl
stand-in (AGENT_SLEEP_SYSCTL).
"""
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import time
import unittest

import test_agent_refresh as tar
from test_agent_refresh import Base, HOUR, NEW, OLD, SCRIPTS

SLEEP = SCRIPTS / "executable_agent-sleep.sh"

VIEWER = r"""#!/usr/bin/env python3
import os, signal, sys, termios, time
H = os.environ["HOME"]
if sys.argv[1:2] != ["sleep-view"]:
    sys.exit(2)
if "--help" in sys.argv:
    sys.exit(0)
with open(H + "/viewer.log", "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\n")
old = termios.tcgetattr(0)
def done(code):
    termios.tcsetattr(0, termios.TCSANOW, old)
    os._exit(code)
signal.signal(signal.SIGUSR1, lambda *a: done(0))
signal.signal(signal.SIGTERM, lambda *a: done(1))
signal.signal(signal.SIGHUP, lambda *a: done(1))
signal.signal(signal.SIGINT, signal.SIG_IGN)
new = termios.tcgetattr(0)
new[3] &= ~(termios.ICANON | termios.ECHO)
new[6][termios.VMIN], new[6][termios.VTIME] = 1, 0
termios.tcsetattr(0, termios.TCSANOW, new)
sys.stdout.write("ASLEEP-PREVIEW\n")
sys.stdout.flush()
last = 0.0
while True:
    c = os.read(0, 1)
    if not c:
        done(1)
    if c in (b"\r", b"\n"):
        done(0)
    if c == b" ":
        if time.time() - last < 1:
            done(0)
        last = time.time()
"""


def setUpModule():
    tar.setUpModule()


def tearDownModule():
    tar.tearDownModule()


def alive(pid):
    try:
        os.kill(int(pid), 0)
        return True
    except OSError:
        return False


class SleepBase(Base):
    def setUp(self):
        super().setUp()
        h = self.home
        self.viewer = h / "viewer"
        self.exe(self.viewer, VIEWER)
        self.exe(h / "sysctl", '#!/bin/sh\ncat "$HOME/pressure" 2>/dev/null || echo 1\n')
        self.env.update({"AGENT_SLEEP_VIEWER": str(self.viewer), "AGENT_SLEEP_SYSCTL": str(h / "sysctl")})

    @property
    def sdir(self):
        return self.home / "state/agent-sleep"

    def rec_path(self, sid):
        return self.sdir / f"{sid}.json"

    def rec(self, sid):
        return json.loads(self.rec_path(sid).read_text())

    def edit_rec(self, sid, **kw):
        f = self.rec_path(sid)
        f.write_text(json.dumps(dict(json.loads(f.read_text()), **kw)))

    def sl(self, *args, env=None, rc=0, timeout=90):
        r = subprocess.run(["/bin/bash", str(SLEEP), *args], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=timeout)
        self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
        return r.stdout

    def verdict(self, win, *args, env=None):
        """`sleep <win> --dry-run`: "TAKEN", or the refusal's reason."""
        r = subprocess.run(["/bin/bash", str(SLEEP), "sleep", win, "--dry-run", *args], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=90)
        self.assertEqual(r.stderr, "")
        if r.returncode == 0:
            self.assertIn("WOULD SLEEP:", r.stdout)
            return "TAKEN"
        self.assertEqual(r.returncode, 3, r.stdout)
        return r.stdout.split(f"refused {win}: ", 1)[1].strip()

    def viewers(self):
        f = self.home / "viewer.log"
        return f.read_text().splitlines() if f.exists() else []

    def viewer_pid(self, win):
        ppid = self.t("display", "-p", "-t", win, "#{pane_pid}")
        fg = subprocess.run(["ps", "-o", "tpgid=", "-p", ppid], capture_output=True, text=True).stdout.strip()
        cmd = subprocess.run(["ps", "-ww", "-o", "command=", "-p", fg], capture_output=True, text=True).stdout
        return int(fg) if "sleep-view" in cmd else None

    def asleep(self, version=NEW, **kw):
        win, sid = self.agent(version=version, **kw)
        pid = self.records()[sid]["pid"]
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        return win, sid, pid

    def at_prompt(self, win):
        ppid = self.t("display", "-p", "-t", win, "#{pane_pid}")
        return subprocess.run(["ps", "-o", "tpgid=", "-p", ppid], capture_output=True, text=True).stdout.strip() == ppid

    def toasts(self):
        return super().toasts()


class Sleep(SleepBase):
    def test_sleep_by_hand(self):
        win, sid = self.agent(version=NEW)
        saved = {"@agent_pinned": "1792455117", "@agent_kept": "1", "@review_kept": "17", "@agent_detail": "50%; x;"}
        for o, v in saved.items():
            self.opt(win, o, v[:-1] + "\\;" if v.endswith(";") else v)
        since = self.opt(win, "@agent_since")
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        pid = self.records()[sid]["pid"]
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        # The process is gone (SIGTERM: the fake's stop hook ran), the tab stays.
        self.assertFalse(alive(pid))
        self.assertNotIn(sid, self.records())
        self.assertEqual(self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split(), [pane, ppid])
        self.assertRegex(self.opt(win, "@agent_asleep"), rf"^\d+ claude {sid}$")
        # The record: 0600, every field.
        f = self.rec_path(sid)
        self.assertEqual(f.stat().st_mode & 0o777, 0o600)
        r = self.rec(sid)
        for k in ("sid", "kind", "window", "pane", "cwd", "cmd", "line", "slept_at", "idle_since", "rss_kb", "title",
                  "cols", "rows", "snapshot", "opts"):
            self.assertIn(k, r)
        cwd = str(self.home / "work")
        self.assertEqual((r["sid"], r["kind"], r["window"], r["pane"], r["cwd"], r["title"]),
                         (sid, "claude", win, pane, cwd, "proj/My agent"))
        self.assertEqual(r["cmd"], f"command claude --model 'claude-opus-5-5' --resume '{sid}'")
        self.assertEqual(r["line"], f" '{self.viewer}' sleep-view --record '{f}' && touch '{f}.woke' && clear && cd '{cwd}' && {r['cmd']}")
        self.assertEqual((r["idle_since"], r["cols"], r["rows"], r["typed"]), (int(since.split()[0]), 100, 30, 1))
        self.assertIsInstance(r["slept_at"], int)
        self.assertGreater(r["rss_kb"], 0)
        snap = Path(r["snapshot"])
        self.assertEqual(snap, self.sdir / f"{sid}.ansi")
        self.assertEqual(snap.stat().st_mode & 0o777, 0o600)
        self.assertIn("status", snap.read_text())
        self.assertEqual((r["opts"]["@agent_since"], r["opts"]["@agent_state"], r["opts"]["@agent_kind"]), (since, "idle", "claude"))
        # The viewer is the shell's foreground job, on that record.
        self.assertTrue(self.viewer_pid(win))
        self.assertEqual(self.viewers(), [f"sleep-view --record {f}"])
        self.assertIn("ASLEEP-PREVIEW", self.t("capture-pane", "-p", "-t", win))
        # Still the same idle agent to everything else (the fake's SessionEnd
        # cleared them; the backstop put them back).
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_since"),
                          self.opt(win, "@agent_summary")), ("idle", "claude", since, "proj/My agent"))
        for o, v in saved.items():
            self.assertEqual(self.opt(win, o), v, o)
        out = self.sl("list")
        self.assertRegex(out, rf"^{win}\t-\t{sid}\t\d{{4}}-\d\d-\d\d \d\d:\d\d\t\d+ MB\tproj/My agent$")
        # Asleep: no second sleep, and a sweep leaves it be.
        self.assertEqual(self.verdict(win), "asleep")
        self.sl("sweep")
        self.assertEqual((len(self.viewers()), self.rec(sid)["typed"]), (1, 1))

    def test_refusals(self):
        win, sid = self.agent(version=NEW)
        pid = self.records()[sid]["pid"]
        self.assertEqual(self.verdict(win), "TAKEN")
        now = int(time.time())
        for o, v, why in (("@agent_state", "running", "state working"), ("@agent_state", "done", "state done"),
                          ("@agent_child", "@9", "delegated-child"), ("@agent_kids", "1 0", "delegating"),
                          ("@space_home", "1", "a home tab"),
                          ("@agent_since", f"{now - 1800} idle", "idle under 2h"),
                          ("@agent_since", "junk", "idle since when is unknown")):
            with self.subTest(f"{o}={v}"):
                was = self.opt(win, o)
                self.opt(win, o, v)
                self.assertIn(why, self.verdict(win))
                if o != "@agent_since":     # --force-idle lifts the idle rule only
                    self.assertIn(why, self.verdict(win, "--force-idle"))
                self.opt(win, o, was)
        # Any stamp's epoch dates it (not only `idle`), while it shows idle.
        self.opt(win, "@agent_since", f"{now - 3 * HOUR} done")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.opt(win, "@agent_since", f"{now - 60} idle")
        self.assertEqual(self.verdict(win, "--force-idle"), "TAKEN")
        # The idle needed: @sleep_idle, and 30 min under memory pressure.
        self.opt(win, "@agent_since", f"{now - 40 * 60} idle")
        self.assertIn("idle under 2h", self.verdict(win))
        (self.home / "pressure").write_text("2\n")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.opt(win, "@agent_since", f"{now - 20 * 60} idle")
        self.assertIn("idle under 30m (memory pressure)", self.verdict(win))
        (self.home / "pressure").write_text("1\n")
        self.t("set", "-g", "@sleep_idle", "600")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.t("set", "-gu", "@sleep_idle")
        self.opt(win, "@agent_since", f"{now - 3 * HOUR} idle")
        # No viewer (missing, or without the subcommand): refused, never killed.
        broken = self.home / "no-sub"
        self.exe(broken, "#!/bin/sh\nexit 1\n")
        for v in ("/nonexistent/agent-ui", str(broken)):
            with self.subTest(viewer=v):
                self.assertIn("no sleep viewer", self.verdict(win, env={"AGENT_SLEEP_VIEWER": v}))
                out = self.sl("sleep", win, env={"AGENT_SLEEP_VIEWER": v}, rc=3)
                self.assertIn("no sleep viewer", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), list(self.sdir.glob("*.json")) if self.sdir.exists() else []), ("", []))
        # A draft refuses (no carry-over), even past 8 h.
        d, _ = self.agent(version=NEW, idle=9 * HOUR, env="FAKE_DRAFT=half-a-thought")
        self.assertIn("unsent text", self.verdict(d))
        # On screen: by hand yes, the sweep no.
        self.t("select-window", "-t", win)
        self.attach()
        self.assertEqual(self.verdict(win), "TAKEN")
        out = self.sl("sweep", "--dry-run")
        self.assertRegex(out, rf"{win} [^\n]*\n    skip: on screen")
        self.assertEqual(self.records()[sid]["pid"], pid)

    def test_wake_with_space_space_then_the_sweep_tidies(self):
        win, sid, pid = self.asleep()
        snap = Path(self.rec(sid)["snapshot"])
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        argv = [json.loads(x) for x in (self.home / "argv.log").read_text().splitlines()]
        self.assertEqual(argv[-1], ["--model", "claude-opus-5-5", "--resume", sid])
        self.assertTrue(self.rec_path(sid).exists())     # until the sweep sees it
        self.assertTrue(Path(f"{self.rec_path(sid)}.woke").exists())   # the line's own wake stamp
        # The fake's SessionStart does not restamp the 3 h old @agent_since
        # (the state was already idle): the engine's @agent_woke dates the idle
        # clock instead, so this sweep does not put it straight back to sleep.
        self.sl("sweep")
        self.assertFalse(self.rec_path(sid).exists(), (self.sdir / "log").read_text())
        self.assertFalse(snap.exists())
        self.assertFalse(Path(f"{self.rec_path(sid)}.woke").exists())
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertGreaterEqual(int(self.opt(win, "@agent_woke")), int(time.time()) - 60)
        self.assertIn("is awake", (self.sdir / "log").read_text())
        self.assertNotIn("sleeping", (self.sdir / "log").read_text().split("is awake", 1)[1])
        self.assertIn("idle under 2h", self.verdict(win))
        self.sl("sweep")
        self.assertEqual((self.records()[sid]["pid"] != pid, len(self.viewers()), self.toasts()), (True, 1, []))

    def test_wake_wait(self):
        win, sid, pid = self.asleep()
        out = self.sl("wake", win, "--wait")
        self.assertIn(f"{win} is awake", out)
        rec = self.records()[sid]
        self.assertNotEqual(rec["pid"], pid)
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists()), ("", False))
        self.assertIn("not asleep", self.sl("wake", win, rc=3))
        self.sl("wake", "@999", rc=3)

    def test_a_failed_wake_is_told_and_the_marker_cleared(self):
        win, sid, pid = self.asleep()
        (self.home / "broken").touch()          # the resume exits at once
        self.sl("wake", win, "--wait", rc=1)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.assertEqual(self.opt(win, "@agent_asleep").split()[2], sid)
        self.sl("sweep")                        # within the grace: nothing yet
        self.assertEqual(self.toasts(), [])
        self.edit_rec(sid, woke_seen=int(time.time()) - 120)
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake failed")
        self.assertIn(f"Bring it back: cd '{self.home}/work' && command claude --model 'claude-opus-5-5' --resume '{sid}'", toast[9])
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertTrue(self.rec(sid)["failed"])  # kept, for its command
        self.assertEqual(len(self.viewers()), 1)   # never put back to sleep
        self.sl("sweep")
        self.assertEqual(len(self.toasts()), 1)

    def test_a_failed_space_space_wake_is_not_slept_again(self):
        win, sid, _ = self.asleep()
        (self.home / "broken").touch()
        self.t("send-keys", "-t", win, "Space", "Space")
        woke = Path(f"{self.rec_path(sid)}.woke")
        self.until("the wake stamp", woke.exists)
        self.until("its prompt", lambda: self.at_prompt(win) and "broken" in self.t("capture-pane", "-p", "-t", win))
        self.sl("sweep")                        # within the grace: neither re-typed nor told
        self.assertEqual((len(self.viewers()), self.toasts()), (1, []))
        os.utime(woke, (time.time() - 120,) * 2)
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake failed")
        self.assertEqual((self.opt(win, "@agent_asleep"), len(self.viewers()), woke.exists()), ("", 1, False))

    def test_wake_waits_for_the_lock_before_typing(self):
        """A sleep still settling holds the lock and types the viewer line: a
        wake that found no viewer must not type its resume into that pane too;
        under the lock it finds the viewer and signals it."""
        win, sid, pid = self.asleep()
        line = self.rec(sid)["line"]
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        holder = subprocess.Popen(["/bin/bash", "-c", "exec -a agent-refresh.sh sleep 60"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        time.sleep(0.2)
        start = " ".join(subprocess.run(["ps", "-o", "lstart=", "-p", str(holder.pid)], capture_output=True, text=True,
                                        env={"LC_ALL": "C", "PATH": "/bin:/usr/bin"}).stdout.split())
        lock = self.home / "state/agent-refresh/lock"
        lock.mkdir(parents=True)
        (lock / "pid").write_text(f"{holder.pid}\n{start}\n")
        # Held throughout: refused, nothing typed.
        out = self.sl("wake", win, rc=1, env={"AGENT_SLEEP_WAKE_LOCK": "1"})
        self.assertIn("busy", out)
        self.assertNotIn("clear; cd", self.t("capture-pane", "-p", "-t", win))
        # Held while the "settle" types the viewer line, then let go.
        w = subprocess.Popen(["/bin/bash", str(SLEEP), "wake", win, "--wait"], env=self.env,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        time.sleep(1)
        self.t("send-keys", "-t", win, "-l", line)
        self.t("send-keys", "-t", win, "Enter")
        self.until("the viewer", lambda: self.viewer_pid(win))
        holder.kill()
        holder.wait()
        out, err = w.communicate(timeout=90)
        self.assertEqual((w.returncode, err), (0, ""), out)
        self.assertIn("waking", out)
        self.assertNotEqual(self.records()[sid]["pid"], pid)
        argv = [json.loads(x) for x in (self.home / "argv.log").read_text().splitlines()]
        self.assertEqual(len(argv), 2)                          # one resume, not two
        self.assertNotIn("clear; cd", self.t("capture-pane", "-p", "-S", "-200", "-t", win))

    def test_a_record_from_another_server(self):
        """tidy re-binds the server too; a record whose marker is gone and whose
        conversation runs again is dropped quietly, never a "tmux restarted"
        failure with a command that would open it twice."""
        win, sid, pid = self.asleep()
        self.edit_rec(sid, server="1")
        env = {"AGENT_SLEEP_SERVER_SETTLE": "0"}
        self.sl("sweep", env=env)
        self.assertEqual(self.rec(sid)["server"], self.t("display", "-p", "#{start_time}"))
        self.edit_rec(sid, server="1")
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        # The indicator's SessionStart: the marker off, the idle clock restamped.
        self.opt(win, "@agent_asleep", "")
        self.opt(win, "@agent_since", f"{int(time.time())} idle")
        self.sl("sweep", env=env)
        self.assertEqual((self.rec_path(sid).exists(), self.toasts()), (False, []), (self.sdir / "log").read_text())
        self.assertIn("running again", (self.sdir / "log").read_text())

    def test_restore_and_the_sweep_retype_once(self):
        win, sid, _ = self.asleep()
        since = self.opt(win, "@agent_since")
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        # After a tmux restart only the marker is persisted: restore puts the
        # rest back from the record.
        for o in ("@agent_state", "@agent_kind", "@agent_since", "@agent_summary"):
            self.opt(win, o, "")
        self.assertIn("1 asleep again", self.sl("restore"))
        self.until("the viewer again", lambda: self.viewer_pid(win))
        self.assertEqual((len(self.viewers()), self.rec(sid)["typed"]), (2, 1))
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_since"),
                          self.opt(win, "@agent_summary")), ("idle", "claude", since, "proj/My agent"))
        self.assertEqual(self.sl("restore").strip().splitlines()[-1], "restore: 0 asleep again")   # idempotent
        # The sweep re-types it once more; a third end is a failure.
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.sl("sweep")
        self.until("the viewer again", lambda: self.viewer_pid(win))
        self.assertEqual(self.rec(sid)["typed"], 2)
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertIn("did not stay asleep", toast[9])
        self.assertIn(f"--resume '{sid}'", toast[9])
        self.assertEqual((self.opt(win, "@agent_asleep"), len(self.viewers())), ("", 3))

    def test_the_sweep(self):
        """Eligible tabs sleep, longest idle first; the timer is refresh's check."""
        a, sa = self.agent(version=NEW, idle=5 * HOUR)
        b, sb = self.agent(version=NEW, idle=3 * HOUR)
        c, sc = self.agent(version=NEW, idle=HOUR)
        out = self.sl("sweep", "--dry-run")
        self.assertEqual(re.findall(r"^(@\d+)", out, re.M), [a, b, c])
        self.assertEqual(out.count("WOULD SLEEP:"), 2)
        self.assertFalse(self.sdir.exists())       # a dry run writes nothing
        self.run_it("check")                       # (agent-refresh.sh: its pass, then the sweep)
        self.assertEqual({w: self.opt(w, "@agent_asleep").split()[-1:] for w in (a, b, c)}, {a: [sa], b: [sb], c: []})
        self.assertEqual(set(self.records()), {sc})
        log = (self.sdir / "log").read_text()
        self.assertLess(log.index(f"sleeping {a}"), log.index(f"sleeping {b}"))
        self.assertIn("sweep: 2 asleep", log)


class RefreshLeavesItAlone(SleepBase):
    def test_refresh_check_does_not_touch_a_sleeping_window(self):
        win, sid, pid = self.asleep(version=OLD)     # outdated: a refresh candidate, were it awake
        vp = self.viewer_pid(win)
        self.assertIn("asleep", self.verdict_refresh(win))
        self.run_it("check")
        self.assertIn(f"{win} -: asleep", self.log())
        self.assertEqual((self.viewer_pid(win), len(self.viewers()), self.journals()), (vp, 1, []))
        self.assertRegex(self.opt(win, "@agent_asleep"), rf" {sid}$")
        self.assertTrue(self.rec_path(sid).exists())

    def verdict_refresh(self, win):
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "once", win, "--dry-run"], env=self.env,
                           capture_output=True, text=True, timeout=90)
        return r.stdout


if __name__ == "__main__":
    unittest.main()
