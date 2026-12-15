"""scripts/desk-sweep.sh: idle DESK tabs close themselves into the ⌘Z backlog
(its header has the rule), plus its two hooks: snooze.sh wake-due's fast path
starts it when its sweep-next is due or missing, and desk-new.sh
arms it after a birth.

Live, on test_closed_tabs_pin's ServerBase: a PRIVATE `-L` tmux server
(`-f /dev/null`, its own short TMUX_TMPDIR, killed in cleanup), HOME and
XDG_STATE_HOME the test's temp dir, the agent plugin faked (a `sleep 6001`
pane is "claude"), ai-exec a stub (the close's describe job never reaches a
model). Desk tabs are `sleep 6001` windows in `main` with `@agent_*` options
set by hand, cwd $HOME/desk, that first print a fake Claude prompt box (the
same bytes Claude draws: a `❯` line between `─` rules) for the draft guard.
The sweep's record (seen.json) is written by the test where a test needs a
history. The closes go through the REAL closed-tabs.sh. agent-status is the
REAL built binary (reaching this server through $TMUX), behind a thin
wrapper that answers for a window only where a test wrote an override
(paused, rate-limited, a dialog, caffeinate, an error: states a sleep pane
cannot produce). `tmux` on PATH is a wrapper too, so a test can make
list-clients fail or answer differently on its Nth call. notify.sh is a stub
that records its argv. Run with unittest or pytest.
"""
import fcntl
import json
import os
from pathlib import Path
import pty
import shutil
import signal
import stat
import struct
import subprocess
import termios
import threading
import time
import unittest
import uuid

import test_closed_tabs_pin as cp   # module only: the server harness

HERE = cp.HERE
SWEEP = HERE / "scripts" / "executable_desk-sweep.sh"
SNOOZE = HERE / "scripts" / "executable_snooze.sh"
DESK_NEW = HERE / "scripts" / "executable_desk-new.sh"
CLOSED = HERE / "scripts" / "executable_closed-tabs.sh"
TMUX = cp.TMUX
AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
    "~/.cache/agent-state/target/release/agent-status")
H = 3600
DAY = 86400

FAKE_AS = r"""#!/bin/bash
# The real agent-status unless the test wrote an override for this window.
d="$FAKE_AS_DIR"
case "$1" in
get)   if [ -f "$d/$2.rc" ]; then exit "$(cat "$d/$2.rc")"; fi
       if [ -f "$d/$2.get" ]; then cat "$d/$2.get"; exit 0; fi ;;
check) if [ -f "$d/$2.check" ]; then
           out=$(cat "$d/$2.check"); printf '%s\n' "$out"
           [ "${out%%	*}" = 1 ] && exit 0; exit 1
       fi ;;
esac
exec "$REAL_AGENT_STATUS" "$@"
"""

# tmux, but list-clients fails while $FAKE_TMUX_DIR/clients.fail exists, and
# its Nth call (counted in clients.n) prints clients.N instead when that exists;
# every call hangs (a wedged server) while $FAKE_TMUX_DIR/hang exists.
FAKE_TMUX = r"""#!/bin/bash
d="$FAKE_TMUX_DIR"
[ -f "$d/hang" ] && exec sleep 60
if [ "$1" = list-clients ]; then
    n=$(( $(cat "$d/clients.n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$d/clients.n"
    [ -f "$d/clients.fail" ] && exit 1
    [ -f "$d/clients.$n" ] && { cat "$d/clients.$n"; exit 0; }
fi
exec "$REAL_TMUX" "$@"
"""

# `get --field` order desk-sweep.sh asks for.
FIELDS = ("show", "show.why", "safe_to_close", "safe_to_close.why", "family_busy", "dialog",
          "kids.total", "family.children", "family.parent", "agent_session_id", "asleep", "alive")

RULE = "─" * 60
BOXES = {
    "empty": f"some reply\n{RULE}\n❯ \n{RULE}\n  ? for shortcuts\n",
    "placeholder": f"{RULE}\n❯ \x1b[2mTry \"refactor the parser\"\x1b[22m\n{RULE}\n",
    "typed": f"{RULE}\n❯ half a thought\n{RULE}\n",
    "multiline": f"{RULE}\n❯ first line\n  second line\n{RULE}\n",
    "none": "Do you want to proceed?\n❯ 1. Yes\n  2. No\n",
}


class Base(cp.ServerBase):
    def setUp(self):
        super().setUp()
        self.now = int(time.time())
        self.desk = os.path.join(self.tmp, "desk")
        os.makedirs(self.desk)
        self.fake_as = Path(self.tmp, "fake-as")
        self.fake_as.mkdir()
        (self.bin / "agent-status").write_text(FAKE_AS)
        (self.bin / "agent-status").chmod(0o755)
        self.fake_tmux = Path(self.tmp, "fake-tmux")
        self.fake_tmux.mkdir()
        (self.bin / "tmux").write_text(FAKE_TMUX)
        (self.bin / "tmux").chmod(0o755)
        self.boxes = Path(self.tmp, "boxes")
        self.boxes.mkdir()
        for name, text in BOXES.items():
            Path(self.boxes, name).write_text(text)
        self.notify_log = Path(self.tmp, "notify.log")
        notify = Path(self.tmp, "notify-stub.sh")
        notify.write_text(f'#!/bin/sh\nfor a in "$@"; do printf "%s\\037" "$a"; done >> "{self.notify_log}"\n'
                          f'echo >> "{self.notify_log}"\n')
        notify.chmod(0o755)
        for k in ("AGENT_UI_PINS", "DESK_DIR", "DESK_SPACE", "DESK_SWEEP_NOW", "DESK_SWEEP_SH"):
            self.env.pop(k, None)
        self.env.update(
            AGENT_STATUS_BIN=str(self.bin / "agent-status"), REAL_AGENT_STATUS=AGENT_STATUS,
            FAKE_AS_DIR=str(self.fake_as), FAKE_TMUX_DIR=str(self.fake_tmux), REAL_TMUX=TMUX,
            AGENT_STATUS_DIR=os.path.join(self.tmp, "as"),
            AGENT_STATUS_CLAUDE_SESSIONS=os.path.join(self.tmp, "claude-sessions"),
            AGENT_STATUS_NOTICE="", AGENT_FOCUS_NOTICE="", NOTIFY_SH=str(notify),
            CLOSED_TABS_SH=str(CLOSED))
        self.child = None
        self.addCleanup(self.detach)
        self.dstate = Path(self.env["XDG_STATE_HOME"], "tmux-desk")
        self.seen_file = self.dstate / "seen.json"
        self.rec = {}
        self.last_sweep = None
        self.home_win = self.t("display", "-p", "-t", "=main:", "#{window_id}")

    # -- harness ----------------------------------------------------------
    def sweep(self, *args, now=None, rc=0):
        env = self.script_env()
        env["DESK_SWEEP_NOW"] = str(self.now if now is None else now)
        r = subprocess.run(["bash", str(SWEEP), *args], env=env, capture_output=True, text=True, timeout=60)
        if rc is not None:
            self.assertEqual(r.returncode, rc, (args, r.stdout, r.stderr))
        return r

    def box_cmd(self, box):
        return f"cat '{self.boxes / box}'; exec sleep 6001"

    def desk_tab(self, title, age=3 * H, state="idle", path=None, session="main", sid="new", box="empty",
                 record="viewed", **opts):
        """A fake agent window: `sleep 6001` ("claude" to the fake plugin)
        at PATH (default ~/desk) showing BOX, @agent_since AGE seconds ago.
        RECORD: "viewed" (the record has it since AGE ago, on screen then),
        "unseen" (since AGE ago, never on screen), None (not recorded)."""
        wid = self.t("new-window", "-d", "-t", f"={session}:", "-P", "-F", "#{window_id}",
                     "-c", path or self.desk, self.box_cmd(box))
        self.dress(wid, title, age, state, sid, **opts)
        if record:
            self.record(wid, self.now - (age or 0), self.now - (age or 0) if record == "viewed" else None)
        return wid

    def dress(self, wid, title, age=3 * H, state="idle", sid="new", **opts):
        sets = {"@agent_state": state, "@agent_kind": "claude", "@agent_summary": title}
        if age is not None:
            sets["@agent_since"] = f"{self.now - age} {state}"
        if sid == "new":
            sid = str(uuid.uuid4())
        if sid:
            sets["@agent_session_id"] = sid
            pid = self.pane_pid(wid)
            Path(self.tmp, "ard", f"claude-{pid}.json").write_text(json.dumps({"session_id": sid}))
        for k, v in opts.items():
            sets[f"@{k}"] = str(v)
        for k, v in sets.items():
            self.t("set", "-w", "-t", wid, k, v)
        self.wait_drawn(wid)

    def wait_drawn(self, wid):
        for _ in range(100):
            if self.t("capture-pane", "-p", "-t", wid).strip():
                return
            time.sleep(0.02)

    def pane_pid(self, wid):
        return self.t("display", "-p", "-t", wid, "#{pane_pid}")

    def record(self, wid, first, viewed=None):
        """The sweep's record as a previous sweep would have left it."""
        self.rec[wid] = {"win": wid, "pid": int(self.pane_pid(wid)), "first": first, "viewed": viewed}
        self.write_record()

    def write_record(self):
        self.dstate.mkdir(parents=True, exist_ok=True)
        doc = {"version": 1, "desk": list(self.rec.values())}
        if self.last_sweep is not None:
            doc["last_sweep"] = self.last_sweep
        self.seen_file.write_text(json.dumps(doc))

    def seen(self):
        return {e["win"]: e for e in json.loads(self.seen_file.read_text())["desk"]}

    def override(self, wid, *, get=None, check=None, rc=None):
        if get is not None:
            vals = dict(zip(FIELDS, ("idle", "idle", "1", "nothing running", "0", "0", "0", "[]", "", "x-sid", "", "1")))
            vals.update(get)
            (self.fake_as / f"{wid}.get").write_text("".join(vals[f] + "\n" for f in FIELDS))
        if check is not None:
            (self.fake_as / f"{wid}.check").write_text(check + "\n")
        if rc is not None:
            (self.fake_as / f"{wid}.rc").write_text(str(rc))

    def windows(self):
        return self.t("list-windows", "-t", "=main", "-F", "#{window_id}").split()

    def alive(self, wid):
        return wid in self.t("list-windows", "-a", "-F", "#{window_id}").split()

    def listing(self, now=None):
        """{window: (verdict, idle, why, title)} from `list`."""
        out = self.sweep("list", now=now).stdout
        rows = {}
        for line in out.splitlines():
            wid, verdict, idle, why, title = line.split("\t")
            rows[wid] = (verdict, idle, why, title)
        return rows

    def log_lines(self):
        f = self.dstate / "sweep.log"
        return f.read_text().splitlines() if f.exists() else []

    def closes(self):
        return [l.split("\t")[2] for l in self.log_lines() if l.split("\t")[1:2] == ["closed"]]

    def toasts(self):
        if not self.notify_log.exists():
            return []
        # Only the sweep's: closed-tabs.sh says its own things through
        # NOTIFY_SH too (the fake plugin's session lookup after the kill).
        calls = [l.split("\x1f")[:-1] for l in self.notify_log.read_text().splitlines() if l]
        return [c for c in calls if "idle desk tab" in c[-1]]

    def next_at(self):
        f = self.dstate / "sweep-next"
        return int(f.read_text().strip()) if f.exists() else None

    def attach(self, session="main"):
        pid, fd = pty.fork()
        if pid == 0:
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 38, 120, 0, 0))
                os.execvpe(TMUX, [TMUX, "-L", self.sock, "-f", "/dev/null", "attach", "-t", session], self.env)
            finally:
                os._exit(127)
        self.child, self.fd = pid, fd

        def drain():
            while True:
                try:
                    if not os.read(fd, 65536):
                        return
                except OSError:
                    return
        threading.Thread(target=drain, daemon=True).start()
        for _ in range(100):
            if self.t("list-clients", "-F", "#{client_name}"):
                return
            time.sleep(0.05)
        self.fail("test client never attached")

    def detach(self):
        if self.child:
            try:
                os.kill(self.child, signal.SIGTERM)
                os.waitpid(self.child, 0)
            except OSError:
                pass
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.child = None


@unittest.skipUnless(TMUX and shutil.which("jq") and shutil.which("perl") and os.access(AGENT_STATUS, os.X_OK),
                     "tmux / jq / perl / agent-status not built")
class Sweep(Base):
    # -- the close itself --------------------------------------------------
    def test_an_idle_desk_tab_closes_into_the_backlog(self):
        wid = self.desk_tab("find a flat", age=2 * H + 600)
        young = self.desk_tab("still fresh", age=600)
        self.sweep("run")
        self.assertFalse(self.alive(wid))
        self.assertTrue(self.alive(young))
        # The ⌘Z entry: a plain close (unpinned), its desk cwd and label.
        [e] = self.entries()
        self.assertEqual((e["cwd"], e["label"], e["tool"]), (self.desk, "find a flat", "claude"))
        self.assertNotIn("pinned", e)
        # One log line: time, closed, window, idle seconds, title.
        [line] = self.log_lines()
        f = line.split("\t")
        self.assertEqual(f[1:], ["closed", wid, str(2 * H + 600), "find a flat"])
        # One quiet toast on every client, through notify.sh.
        self.assertEqual(self.toasts(), [["-c", "*", "-k", "info", "--", "closed 1 idle desk tab · ⌘Z"]])
        # A desk tab left: the next look within 10 minutes.
        self.assertEqual(self.next_at(), self.now + 600)
        # The record: the young tab only, 0600.
        self.assertEqual(set(self.seen()), {young})
        self.assertEqual(stat.S_IMODE(os.stat(self.seen_file).st_mode), 0o600)

    def test_two_closes_make_one_toast_and_no_desk_left_is_hourly(self):
        os.makedirs(os.path.join(self.desk, "sub"))
        a, b = self.desk_tab("one"), self.desk_tab("two", path=os.path.join(self.desk, "sub") + "/")
        self.sweep("run")
        self.assertFalse(self.alive(a) or self.alive(b))
        self.assertEqual(self.toasts(), [["-c", "*", "-k", "info", "--", "closed 2 idle desk tabs · ⌘Z"]])
        self.assertEqual(self.next_at(), self.now + H)
        self.assertEqual(self.seen(), {})

    def test_at_most_three_closes_per_sweep(self):
        wids = [self.desk_tab(f"t{i}") for i in range(5)]
        self.sweep("run")
        self.assertEqual(sum(self.alive(w) for w in wids), 2)
        self.assertEqual(self.toasts()[0][-1], "closed 3 idle desk tabs · ⌘Z")
        self.assertEqual(self.next_at(), self.now + 60)
        self.sweep("run")
        self.assertFalse(any(self.alive(w) for w in wids))

    def test_the_two_hour_boundary(self):
        wid = self.desk_tab("edge", age=0)
        self.assertEqual(self.listing(now=self.now + 7199)[wid][:3], ("kept", "1h59m", "idle 1h59m of 2h"))
        self.sweep("run", now=self.now + 7199)
        self.assertTrue(self.alive(wid))
        self.assertEqual(self.next_at(), self.now + 7200)
        self.assertEqual(self.listing(now=self.now + 7200)[wid][:2], ("would-close", "2h"))
        self.sweep("run", now=self.now + 7200)
        self.assertFalse(self.alive(wid))

    def test_the_limits_are_tmux_options_and_zero_is_off(self):
        wid = self.desk_tab("ask", age=900)
        self.t("set", "-g", "@desk_idle_close", "0")
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.assertEqual(self.next_at(), self.now + H)
        self.assertIn("off", self.sweep("list").stderr)
        self.t("set", "-g", "@desk_idle_close", "junk")
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.t("set", "-g", "@desk_idle_close", "600")
        self.sweep("run")
        self.assertFalse(self.alive(wid))
        # @desk_unseen_close shortens the unseen rule too.
        un = self.desk_tab("unseen one", age=2 * H, record="unseen")
        self.t("set", "-g", "@desk_unseen_close", "3600")
        self.sweep("run")
        self.assertFalse(self.alive(un))

    # -- A/J: the sweep's own record; the first sweep only records --------
    def test_the_first_sweep_records_and_closes_nothing(self):
        old = self.desk_tab("old", age=10 * H, record=None)
        self.sweep("run")
        self.assertTrue(self.alive(old))
        self.assertEqual(self.seen(), {old: {"win": old, "pid": int(self.pane_pid(old)), "first": self.now,
                                             "viewed": None, "touched": False}})
        self.assertEqual(json.loads(self.seen_file.read_text())["last_sweep"], self.now)
        self.assertIn("first sweep", self.log_lines()[-1])
        self.assertEqual(self.listing()[old][2], "not looked at since it came back, closes in 24h")
        # The first look then counts from the first sweep: 2 h after it,
        # once Mack has looked (a seen stamp after `first`).
        self.t("set", "-w", "-t", old, "@agent_seen_at", str(self.now + 60))
        self.sweep("run", now=self.now + 2 * H)
        self.assertTrue(self.alive(old))
        self.sweep("run", now=self.now + 2 * H + 60)
        self.assertFalse(self.alive(old))

    def test_list_on_a_first_run(self):
        old = self.desk_tab("old", record=None)
        self.assertEqual(self.listing()[old][2], "first sweep: recording only")
        self.assertFalse(self.seen_file.exists())          # list writes nothing

    def test_an_unreadable_record_is_a_first_run(self):
        old = self.desk_tab("old")
        self.seen_file.write_text("{not json")
        self.sweep("run")
        self.assertTrue(self.alive(old))
        self.assertEqual(self.seen()[old]["first"], self.now)

    def test_a_window_that_stops_being_a_desk_tab_leaves_the_record(self):
        a, b = self.desk_tab("a", age=60), self.desk_tab("b", age=60)
        self.t("set", "-w", "-t", b, "@agent_pinned", str(self.now))
        self.sweep("run")
        self.assertEqual(set(self.seen()), {a})

    # -- B: idle since is the latest stamp -------------------------------
    def test_reopened_by_cmd_z_is_new_for_two_hours(self):
        wid = self.desk_tab("reopen me", sid="dddddddd-1111-2222-3333-444444444444")
        self.sweep("run")
        self.assertFalse(self.alive(wid))
        [e] = self.entries()
        before = set(self.windows())
        self.run_script("reopen", "main", "", e["id"])          # the real closed-tabs reopen
        [new] = set(self.windows()) - before
        # The resumed claude: its old stamps put back, as the hooks would.
        self.t("respawn-pane", "-k", "-t", new, self.box_cmd("empty"))
        self.dress(new, "reopen me", age=5 * H, sid="dddddddd-1111-2222-3333-444444444444")
        self.attach()
        self.t("select-window", "-t", new)                     # Mack looks at it
        t1 = self.now + 60
        self.sweep("run", now=t1)
        self.assertTrue(self.alive(new))
        self.assertEqual(self.seen()[new]["first"], t1)
        self.assertEqual(self.seen()[new]["viewed"], t1)
        self.t("select-window", "-t", self.home_win)
        self.assertEqual(self.listing(now=t1 + 2 * H - 1)[new][:3], ("kept", "1h59m", "idle 1h59m of 2h"))
        self.sweep("run", now=t1 + 2 * H - 1)
        self.assertTrue(self.alive(new))
        self.sweep("run", now=t1 + 2 * H)
        self.assertFalse(self.alive(new))

    def test_an_unstashed_window_is_new(self):
        wid = self.desk_tab("parked a while")
        self.t("new-session", "-d", "-s", "stash", "sleep 600")
        self.t("move-window", "-d", "-s", wid, "-t", "=stash:")
        self.sweep("run")                                       # in stash: not a desk tab
        self.assertNotIn(wid, self.seen())
        self.t("move-window", "-d", "-s", wid, "-t", "=main:")
        t1 = self.now + 120
        self.sweep("run", now=t1)
        self.assertTrue(self.alive(wid))
        self.assertEqual(self.seen()[wid]["first"], t1)
        self.assertEqual(self.listing(now=t1)[wid][2], "not looked at since it came back, closes in 24h")

    def test_a_new_pane_pid_is_new(self):
        wid = self.desk_tab("respawned")
        self.t("respawn-pane", "-k", "-t", wid, self.box_cmd("empty"))
        self.wait_drawn(wid)
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.assertEqual(self.seen()[wid]["first"], self.now)

    def test_a_restart_recreated_tab_waits_24h_unless_looked_at(self):
        # A restart: a new window (new id, new pid) with its old stamps back,
        # state idle, nobody looking: it came back, nobody has seen it.
        old = self.desk_tab("before restart")
        self.sweep("run", now=self.now - 3 * H)                # the last sweep before the restart saw it young
        self.t("kill-window", "-t", old)
        new = self.desk_tab("after restart", age=5 * H, record=None, thread_at=self.now - 4 * H,
                            agent_turn_start=self.now - 4 * H, agent_seen_at=self.now - 4 * H)
        t1 = self.now
        self.sweep("run", now=t1)
        self.assertTrue(self.alive(new))
        for dt in (2 * H, DAY - 1):
            self.assertEqual(self.listing(now=t1 + dt)[new][0], "kept")
            self.sweep("run", now=t1 + dt)
            self.assertTrue(self.alive(new))
        self.assertIn("not looked at since it came back", self.listing(now=t1 + 2 * H)[new][2])
        self.sweep("run", now=t1 + DAY)
        self.assertFalse(self.alive(new))

    def test_a_quiet_finish_counts_from_its_turn_end(self):
        wid = self.desk_tab("agent-origin turn", age=5 * H, agent_turn_end=f"{self.now - 600} t9 quiet")
        self.assertEqual(self.listing()[wid][:3], ("kept", "10m", "idle 10m of 2h"))
        self.sweep("run")
        self.assertTrue(self.alive(wid))

    def test_seen_later_and_turn_start_count(self):
        seen = self.desk_tab("seen late", agent_seen_at=self.now - 1800)
        started = self.desk_tab("prompted", agent_turn_start=self.now - 900)
        rows = self.listing()
        self.assertEqual(rows[seen][:3], ("kept", "30m", "idle 30m of 2h"))
        self.assertEqual(rows[started][:3], ("kept", "15m", "idle 15m of 2h"))

    def test_on_screen_at_a_sweep_counts_from_then(self):
        wid = self.desk_tab("watched", age=5 * H)
        self.attach()
        self.t("select-window", "-t", wid)
        self.assertEqual(self.listing()[wid][:3:2], ("kept", "on screen"))
        self.sweep("run")
        self.assertEqual(self.seen()[wid]["viewed"], self.now)
        self.t("select-window", "-t", self.home_win)
        self.sweep("run", now=self.now + 2 * H - 1)
        self.assertTrue(self.alive(wid))
        self.sweep("run", now=self.now + 2 * H)
        self.assertFalse(self.alive(wid))

    # -- D: pins.json ----------------------------------------------------
    def pins(self, text):
        f = Path(self.env["XDG_STATE_HOME"], "agent-ui", "pins.json")
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(text)

    def test_a_pin_in_pins_json_keeps_it(self):
        sid = "eeeeeeee-1111-2222-3333-444444444444"
        pinned, other = self.desk_tab("pinned by store", sid=sid), self.desk_tab("other")
        self.pins(json.dumps({"version": 1, "pins": [{"sid": sid, "at": 1, "server": "", "win": "@1", "seen": 1}]}))
        self.assertEqual(self.listing()[pinned][:3:2], ("kept", "pinned"))
        self.sweep("run")
        self.assertTrue(self.alive(pinned))
        self.assertFalse(self.alive(other))

    def test_unreadable_pins_keep_everything(self):
        a, b = self.desk_tab("a"), self.desk_tab("b")
        for text in ("{broken", json.dumps({"version": 2, "pins": []}), json.dumps({"pins": "x"})):
            with self.subTest(text):
                self.pins(text)
                rows = self.listing()
                self.assertEqual({rows[a][2], rows[b][2]}, {"pins unreadable"})
                self.sweep("run")
                self.assertTrue(self.alive(a) and self.alive(b))

    # -- E: the draft guard ----------------------------------------------
    def test_the_prompt_box(self):
        tabs = {box: self.desk_tab(box, box=box) for box in BOXES}
        rows = self.listing()
        self.assertEqual(rows[tabs["empty"]][0], "would-close")
        self.assertEqual(rows[tabs["placeholder"]][0], "would-close")
        self.assertEqual(rows[tabs["typed"]][:3:2], ("kept", "text in the prompt box"))
        self.assertEqual(rows[tabs["multiline"]][:3:2], ("kept", "text in the prompt box"))
        self.assertEqual(rows[tabs["none"]][:3:2], ("kept", "no prompt box"))
        self.sweep("run")
        self.assertEqual({w for w in tabs.values() if not self.alive(w)}, {tabs["empty"], tabs["placeholder"]})

    def test_a_codex_desk_tab_closes_through_its_own_composer(self):
        # A non-Claude desk tab (@agent_kind codex): its composer read by
        # agent-refresh.sh's `helper box codex` (the dim placeholder = empty,
        # typed text = a draft, no `›` line = cannot tell). Only empty closes;
        # a kind with no reader, or no agent-refresh.sh at all, is kept.
        # The strict reader wants the cursor on the placeholder row (as the
        # real Codex screen has it), so the fake parks it there: up 3, col 3.
        for name, text in (("cx-empty", "• done.\n\n› \x1b[2mImplement {feature}\x1b[22m\n\n  ? for shortcuts\n\x1b[3A\x1b[3G"),
                           ("cx-typed", "• done.\n\n› half a thought\n\n  ? for shortcuts\n"),
                           ("cx-none", "Allow command?\n  1. Yes\n  2. No\n")):
            Path(self.boxes, name).write_text(text)
        tabs = {}
        for box in ("cx-empty", "cx-typed", "cx-none"):
            tabs[box] = self.desk_tab(box, box=box, agent_kind="codex")
            self.override(tabs[box], get={})
        other = self.desk_tab("cursor", box="cx-empty", agent_kind="cursor")
        self.override(other, get={})
        rows = self.listing()
        self.assertEqual(rows[tabs["cx-empty"]][0], "would-close")
        self.assertEqual(rows[tabs["cx-typed"]][:3:2], ("kept", "text in the prompt box"))
        self.assertEqual(rows[tabs["cx-none"]][:3:2], ("kept", "no prompt box"))
        self.assertEqual(rows[other][:3:2], ("kept", "no prompt box"))
        # agent-refresh.sh's `box <pane> <kind>` verb is what answers: a
        # stand-in that records its argv and exits RC. Only 0 is empty, 3 a
        # draft; 2, any other code, or no script at all: kept.
        stub = Path(self.tmp, "refresh-stub.sh")
        argv = Path(self.tmp, "refresh-argv")
        pane = self.t("display", "-p", "-t", tabs["cx-none"], "#{pane_id}")

        def listed(refresh, rc=None):
            if rc is not None:
                stub.write_text(f'printf "%s\\n" "$*" >> "{argv}"\nexit {rc}\n')
            env = self.script_env()
            env.update(DESK_SWEEP_NOW=str(self.now), AGENT_REFRESH_SH=str(refresh))
            r = subprocess.run(["bash", str(SWEEP), "list"], env=env, capture_output=True, text=True, timeout=60)
            row = [l.split("\t") for l in r.stdout.splitlines() if l.startswith(tabs["cx-none"] + "\t")][0]
            return row[1], row[3]
        self.assertEqual(listed(stub, 0)[0], "would-close")
        self.assertIn(f"box {pane} codex", argv.read_text().splitlines())
        self.assertEqual(listed(stub, 3), ("kept", "text in the prompt box"))
        for rc in (2, 1, 124):
            self.assertEqual(listed(stub, rc), ("kept", "no prompt box"), rc)
        self.assertEqual(listed(os.path.join(self.tmp, "no-such.sh")), ("kept", "no prompt box"))

    def test_a_sleeping_desk_tab_skips_the_box(self):
        # AGENT SLEEP: the sleep viewer has no prompt box, and a sleeping tab
        # has no draft by construction: agent-status says asleep (no live
        # agent), so the box is not read and the usual rules close it. One
        # whose agent is back (alive) gets the box check like any.
        asleep = '{"since":1700000000,"sid":"x-sid"}'
        sleeping = self.desk_tab("sleeping", box="none")
        self.override(sleeping, get={"asleep": asleep, "alive": ""})
        woken = self.desk_tab("woken", box="none")
        self.override(woken, get={"asleep": asleep, "alive": "1"})
        young = self.desk_tab("young sleeper", box="none", age=600)
        self.override(young, get={"asleep": asleep, "alive": ""})
        rows = self.listing()
        self.assertEqual(rows[sleeping][0], "would-close")
        self.assertEqual(rows[woken][:3:2], ("kept", "no prompt box"))
        self.assertEqual(rows[young][0], "kept")   # the idle rule still holds
        self.sweep("run")
        self.assertFalse(self.alive(sleeping))
        self.assertTrue(self.alive(woken) and self.alive(young))

    # -- F, G: not resumable, the clients -----------------------------------
    def test_no_session_id_is_not_resumable(self):
        wid = self.desk_tab("no sid", sid=None)
        self.assertEqual(self.listing()[wid][:3:2], ("kept", "not resumable"))
        self.sweep("run")
        self.assertTrue(self.alive(wid))

    def test_unreadable_clients_keep_everything(self):
        wid = self.desk_tab("old")
        Path(self.fake_tmux, "clients.fail").write_text("")
        self.assertEqual(self.listing()[wid][:3:2], ("kept", "clients unreadable"))
        self.sweep("run")
        self.assertTrue(self.alive(wid))

    def test_the_clients_are_read_last_right_before_the_close(self):
        wid = self.desk_tab("old")
        # The survey's read (call 1) sees nobody; the last look (call 2) sees
        # a client that just landed on it.
        Path(self.fake_tmux, "clients.2").write_text(f"{wid}\n")
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.assertIn("on screen (changed since the survey)", self.log_lines()[-1])
        self.assertEqual(self.toasts(), [])

    # -- H: the lock -----------------------------------------------------
    def test_the_lock_holds_the_sweepers_pid(self):
        wid = self.desk_tab("locked out")
        lock = self.dstate / "sweep.lock"
        lock.mkdir(parents=True)
        holder = subprocess.Popen(["sleep", "60"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        (lock / "pid").write_text(f"{holder.pid}\n")
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.assertIn("lock", self.log_lines()[-1])
        # A live pid and a lock over 15 minutes old: still held (a slow
        # sweep is never run over).
        t = time.time() - 16 * 60
        os.utime(lock, (t, t))
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        # No pid file (a sweeper that died before writing it): stale only
        # once over 15 minutes old.
        (lock / "pid").unlink()
        os.utime(lock, None)
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        os.utime(lock, (t, t))
        self.sweep("run")
        self.assertFalse(self.alive(wid))
        self.assertFalse(lock.exists())
        # A dead pid: stale at once.
        wid = self.desk_tab("dead holder")
        lock.mkdir()
        dead = subprocess.Popen(["true"])
        dead.wait()
        (lock / "pid").write_text(f"{dead.pid}\n")
        self.sweep("run")
        self.assertFalse(self.alive(wid))


    # -- round 2: a quick tab is touched -----------------------------------
    def test_a_quick_tab_used_before_any_sweep_saw_it_gets_two_hours(self):
        # The previous sweep ran 10 min ago; the tab was born 8 min ago, Mack
        # asked at once, read the reply 5 min ago and left.
        self.desk_tab("other", age=600)                        # a record: not a first run
        self.last_sweep = self.now - 600
        self.write_record()
        wid = self.desk_tab("quick q", age=300, record=None,
                            thread_at=self.now - 470, agent_turn_start=self.now - 470,
                            agent_seen_at=self.now - 300, agent_turn_end=f"{self.now - 310} t1 loud")
        self.sweep("run")
        self.assertTrue(self.seen()[wid]["touched"])
        self.assertEqual(self.listing(now=self.now + 2 * H - 1)[wid][:3], ("kept", "1h59m", "idle 1h59m of 2h"))
        self.sweep("run", now=self.now + 2 * H - 1)
        self.assertTrue(self.alive(wid))
        self.assertTrue(self.seen()[wid]["touched"])             # it sticks
        self.sweep("run", now=self.now + 2 * H)
        self.assertFalse(self.alive(wid))

    def test_the_very_first_sweep_counts_a_prompt_in_the_last_two_hours(self):
        recent = self.desk_tab("asked an hour ago", age=H, record=None, thread_at=self.now - H)
        stale = self.desk_tab("asked yesterday", age=DAY, record=None, agent_turn_start=self.now - 3 * H)
        self.sweep("run")                                          # records only
        self.assertEqual((self.seen()[recent]["touched"], self.seen()[stale]["touched"]), (True, False))
        self.sweep("run", now=self.now + 2 * H)
        self.assertFalse(self.alive(recent))
        self.assertTrue(self.alive(stale))
        self.assertIn("not looked at since it came back", self.listing(now=self.now + 2 * H)[stale][2])

    def test_a_born_marker_is_touched_once_and_removed(self):
        self.desk_tab("other", age=600)
        wid = self.desk_tab("just born", age=60, record=None)
        self.sweep("arm", "--born", wid)
        marker = self.dstate / "born" / wid
        self.assertEqual(marker.read_text().strip(), self.pane_pid(wid))
        self.sweep("run")
        self.assertFalse(marker.exists())
        self.assertTrue(self.seen()[wid]["touched"])
        self.sweep("run", now=self.now + 2 * H - 1)
        self.assertTrue(self.alive(wid))
        self.sweep("run", now=self.now + 2 * H)
        self.assertFalse(self.alive(wid))
        # A marker for another pane (the window id reused) is not this tab's.
        late = self.desk_tab("reused id", age=60, record=None)
        (self.dstate / "born" / late).write_text("1\n")
        self.sweep("run", now=self.now + 2 * H)
        self.assertFalse(self.seen()[late]["touched"])

    # -- round 2: a wedged tmux ----------------------------------------------
    def test_a_wedged_tmux_ends_the_sweep_with_everything_kept(self):
        wid = self.desk_tab("old")
        self.env["DESK_TMUX_TIMEOUT"] = "1"
        Path(self.fake_tmux, "hang").write_text("")
        start = time.time()
        self.sweep("run")
        self.assertLess(time.time() - start, 20)
        Path(self.fake_tmux, "hang").unlink()
        self.assertTrue(self.alive(wid))
        self.assertIn("tmux unreachable", self.log_lines()[-1])
        self.assertFalse((self.dstate / "sweep.lock").exists())

    # -- round 2: a pin on the id it resumed -----------------------------------
    def test_a_pin_on_the_resumed_id_keeps_it(self):
        old = "ffffffff-1111-2222-3333-444444444444"
        tabs = {}
        for name, args in (("spaced", f"--resume {old}"), ("glued", f"--resume={old}"), ("short", f"-r {old}"),
                           ("picker", "-r --verbose"), ("other id", "--resume 0000-other")):
            wid = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{window_id}", "-c", self.desk,
                         f"cat '{self.boxes / 'empty'}'; exec perl -e 'sleep 6001' -- {args}")
            self.dress(wid, name, sid="new")
            self.record(wid, self.now - 3 * H, self.now - 3 * H)
            tabs[name] = wid
        self.pins(json.dumps({"version": 1, "pins": [{"sid": old, "at": 1, "server": "", "win": "@1", "seen": 1}]}))
        rows = self.listing()
        self.assertEqual({n for n, w in tabs.items() if rows[w][2] == "pinned"}, {"spaced", "glued", "short"})
        self.sweep("run")
        self.assertEqual({n for n, w in tabs.items() if self.alive(w)}, {"spaced", "glued", "short"})

    # -- the rest of the keep rules ----------------------------------------
    def test_what_is_never_closed(self):
        os.makedirs(os.path.join(self.tmp, "desktop"))
        self.t("new-session", "-d", "-s", "proj", "-c", self.desk, "sleep 600")
        kept = {
            "working": self.desk_tab("working", state="running"),
            "needs you": self.desk_tab("asking", state="needs-input"),
            "failed": self.desk_tab("failed", state="failed"),
            "reply not seen yet": self.desk_tab("unseen", state="done"),
            "back from a snooze": self.desk_tab("woke", snooze_back=self.now - 60),
            "split tab": self.desk_tab("split"),
            "copy mode": self.desk_tab("copying"),
            "has subagents": self.desk_tab("parent"),
        }
        self.t("split-window", "-d", "-t", kept["split tab"], "-c", self.desk, "sleep 600")
        self.t("copy-mode", "-t", self.t("display", "-p", "-t", kept["copy mode"], "#{pane_id}"))
        child = self.desk_tab("kid", agent_parent=kept["has subagents"])
        # Overrides for what a sleep pane cannot be.
        fake = {
            "paused": self.desk_tab("paused"),
            "rate-limited": self.desk_tab("limited"),
            "dialog on screen": self.desk_tab("dialog"),
            "subagents busy": self.desk_tab("busy kids"),
            "agent-status unavailable": self.desk_tab("broken"),
            "pause flag": self.desk_tab("unsafe"),
        }
        self.override(fake["paused"], get={"show": "paused", "safe_to_close": "0"})
        self.override(fake["rate-limited"], get={"show": "limited", "safe_to_close": "0"})
        self.override(fake["dialog on screen"], get={"dialog": "1"})
        self.override(fake["subagents busy"], get={"family_busy": "1"})
        self.override(fake["agent-status unavailable"], rc=2)
        self.override(fake["pause flag"], get={"safe_to_close": "0", "safe_to_close.why": "pause flag"})
        caf = self.desk_tab("caffeinated")
        self.override(caf, check="0\tClaude holds caffeinate")
        # Not desk tabs at all: never listed.
        unlisted = [
            self.desk_tab("pinned", agent_pinned=self.now),
            self.desk_tab("home", space_home=1),
            self.desk_tab("desktop", path=os.path.join(self.tmp, "desktop")),
            self.desk_tab("other space", session="proj", record=None),
            child,
        ]
        shell = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{window_id}", "-c", self.desk, "sleep 600")
        rows = self.listing()
        for why, wid in list(kept.items()) + list(fake.items()):
            with self.subTest(why):
                self.assertEqual(rows[wid][0], "kept", rows[wid])
                self.assertTrue(rows[wid][2].startswith(why), rows[wid])
        for wid in unlisted + [shell]:
            self.assertNotIn(wid, rows)
        # The caffeinate check (--deep) runs only right before a close:
        # `list` passes it, the close does not.
        self.assertEqual(rows[caf][0], "would-close")
        self.sweep("run")
        for wid in list(kept.values()) + list(fake.values()) + unlisted + [shell, caf]:
            self.assertTrue(self.alive(wid), wid)
        self.assertEqual(self.closes(), [])
        self.assertEqual(self.toasts(), [])
        self.assertEqual(self.next_at(), self.now + 600)

    def test_dry_run_and_list_change_nothing(self):
        old, young = self.desk_tab("old ask"), self.desk_tab("young", age=60)
        before = self.seen_file.read_text()
        r = self.sweep("run", "--dry-run")
        self.assertEqual(r.stdout.splitlines(), [f"{old}\twould-close\t3h\tidle 3h\told ask"])
        self.assertEqual(self.sweep("--dry-run").stdout, r.stdout)
        rows = self.listing()
        self.assertEqual(rows[old], ("would-close", "3h", "idle 3h", "old ask"))
        self.assertEqual(rows[young], ("kept", "1m", "idle 1m of 2h", "young"))
        self.assertTrue(self.alive(old) and self.alive(young))
        self.assertEqual((self.log_lines(), self.toasts(), self.entries(), self.next_at()), ([], [], [], None))
        self.assertEqual(self.seen_file.read_text(), before)

    def test_a_pending_restore_defers_the_sweep(self):
        wid = self.desk_tab("wait")
        self.t("set", "-g", "@space_restore_pending", str(self.now - 60))
        self.sweep("run")
        self.assertTrue(self.alive(wid))
        self.assertIn("restore pending", self.log_lines()[-1])
        self.assertIsNone(self.next_at())         # still due: the next tick tries again
        self.t("set", "-g", "@space_restore_pending", "done")
        self.sweep("run")
        self.assertFalse(self.alive(wid))

    def test_arm_and_next(self):
        self.assertEqual(self.sweep("next").stdout, "")
        self.sweep("arm")
        self.assertEqual(self.next_at(), self.now + 600)
        self.sweep("arm", "3000")                     # later: the earlier one stays
        self.assertEqual(self.next_at(), self.now + 600)
        self.sweep("arm", "60")
        self.assertEqual(self.sweep("next").stdout.strip(), str(self.now + 60))


@unittest.skipUnless(TMUX, "tmux not installed")
class Hooks(cp.ServerBase):
    """snooze.sh wake-due starts the sweep once armed (the tmux-desk
    dir exists) and sweep-next is due or missing; desk-new.sh arms it."""

    def setUp(self):
        super().setUp()
        self.calls = Path(self.tmp, "sweep.calls")
        stub = Path(self.tmp, "sweep-stub.sh")
        stub.write_text(f'#!/bin/bash\nsleep "${{STUB_SLEEP:-0}}"\nprintf "%s\\n" "$*" >> "{self.calls}"\n')
        self.env["DESK_SWEEP_SH"] = str(stub)
        self.next_file = Path(self.env["XDG_STATE_HOME"], "tmux-desk", "sweep-next")

    def tick(self, now, want):
        env = dict(self.script_env(), SNOOZE_NOW=str(now))
        r = subprocess.run(["bash", str(SNOOZE), "wake-due"], env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        deadline = time.time() + 5
        while True:
            got = self.calls.read_text().splitlines() if self.calls.exists() else []
            if len(got) >= want or time.time() > deadline:
                break
            time.sleep(0.05)
        time.sleep(0.2)
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def test_wake_due_starts_the_sweep_only_once_armed(self):
        now = int(time.time())
        # Not armed (no tmux-desk dir): never due, nothing started, nothing made.
        self.assertEqual(self.tick(now, 1), [])
        self.assertFalse(self.next_file.parent.exists())
        # Armed, no sweep-next yet: due (the first sweep writes it).
        self.next_file.parent.mkdir(parents=True)
        self.assertEqual(self.tick(now, 1), ["run"])
        self.next_file.write_text(f"{now + 100}\n")
        self.assertEqual(self.tick(now, 2), ["run"])
        self.assertEqual(self.tick(now + 100, 2), ["run", "run"])
        self.next_file.write_text("junk\n")                          # malformed: due
        self.assertEqual(self.tick(now, 3), ["run"] * 3)

    def test_the_sweep_runs_inside_the_tick_under_a_cap(self):
        # launchd kills what a job leaves behind, so the sweep is not
        # backgrounded: the tick waits for it, and a stuck one is cut off.
        self.next_file.parent.mkdir(parents=True)
        self.env["STUB_SLEEP"] = "2"
        start = time.time()
        r = subprocess.run(["bash", str(SNOOZE), "wake-due"], env=dict(self.script_env(), SNOOZE_NOW="1"),
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertGreaterEqual(time.time() - start, 1.9)
        self.assertEqual(self.calls.read_text().splitlines(), ["run"])
        self.env["STUB_SLEEP"] = "20"
        start = time.time()
        r = subprocess.run(["bash", str(SNOOZE), "wake-due"],
                           env=dict(self.script_env(), SNOOZE_NOW="1", DESK_SWEEP_CAP="2"),
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertLess(time.time() - start, 6)

    def test_desk_new_arms_the_timer(self):
        launch = Path(self.tmp, "fake-launch.sh")
        launch.write_text("#!/bin/bash\necho @99\n")
        self.t("set", "-g", "@launch_sh", f"bash {launch}")
        env = dict(self.script_env(), DESK_DIR=os.path.join(self.tmp, "desk"))
        env.pop("DESK_SWEEP_SH")
        r = subprocess.run(["bash", str(DESK_NEW)], env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "@99\n"), r.stderr)
        self.assertAlmostEqual(int(self.next_file.read_text()), int(time.time()) + 600, delta=30)
        # ... and marks it born (no such window here: any pane).
        self.assertEqual(Path(self.next_file.parent, "born", "@99").read_text(), "\n")


class Shape(unittest.TestCase):
    def test_scripts_parse_under_bash_32(self):
        for f in (SWEEP, SNOOZE, DESK_NEW):
            r = subprocess.run(["/bin/bash", "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, (f, r.stderr))


if __name__ == "__main__":
    unittest.main()
