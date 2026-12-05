"""A tmux restart keeps agent-spawn's parent/child links and @snooze_back
(2026-12-04: a restart dropped both).

The real save, guard and restore-hook scripts against PRIVATE tmux servers
(`tmux -L <unique> -f /dev/null`, private TMUX_TMPDIR, TMUX unset, all killed
in cleanup), a fake HOME and a fake resurrect dir:

  server A: parents, agent-spawn children, tabs woken from a snooze
  (@snooze_back); resurrect-save.sh saves it (with a hand-written
  assistant-sessions.json, the sidecar assistant-save.sh would write), then
  A is killed;
  server B: the same layout rebuilt at the same indexes (what resurrect's
  restore.sh does), then assistant-restore.sh, the post-restore hook: it puts
  the persisted window options back and starts `agent-spawn relink --wait` in
  the background, which links each pair the save saw linked once both of its
  sessions have come back (a session tracker's record for the new pane) and
  started (@agent_state).

No agent runs: panes run `sleep`, the hook's resume guards skip them, and the
tests write the trackers' records and the states the hooks would. Run with
unittest or pytest.
"""
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
import uuid

TMUXDIR = Path(__file__).resolve().parent.parent           # dot_config/tmux
CHEZ = TMUXDIR.parent.parent
SPAWN = CHEZ / "dot_local/bin/executable_agent-spawn"
SCRIPTS = TMUXDIR / "scripts"
SAVE = SCRIPTS / "executable_resurrect-save.sh"
GUARD = SCRIPTS / "executable_resurrect-guard.sh"
RESTORE_HOOK = SCRIPTS / "executable_assistant-restore.sh"
LAUNCH = SCRIPTS / "executable_agent-launch.sh"
PLUGIN = Path.home() / ".config/tmux/plugins/tmux-assistant-resurrect"
REAL_TMUX = shutil.which("tmux")
US = "\x1f"


def load_cli():
    ldr = importlib.machinery.SourceFileLoader("agent_spawn_cli_rl", str(SPAWN))
    spec = importlib.util.spec_from_loader("agent_spawn_cli_rl", ldr)
    mod = importlib.util.module_from_spec(spec)
    ldr.exec_module(mod)
    return mod


AS = load_cli()


def write_exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class ReadLayout(unittest.TestCase):
    def test_only_the_snapshot_last_names_counts(self):
        d = Path(tempfile.mkdtemp(prefix="rl-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, d, True)
        f = d / "tab-state.txt"
        f.write_text(US.join(["snapshot", "tmux_resurrect_A.txt", "111"]) + "\n"
                     + US.join(["pane", "work", "1", "0", "%5", "s-abcd1234", "%2"]) + "\n"
                     + US.join(["pane", "work", "2", "0", "%6", "", ""]) + "\n")
        (d / "last").symlink_to("tmux_resurrect_A.txt")
        start, panes = AS.read_layout(str(f))
        self.assertEqual(start, "111")
        self.assertEqual(panes["%5"], {"target": "work:1.0", "spawn_id": "s-abcd1234", "parent_pane": "%2"})
        self.assertEqual(panes["%6"], {"target": "work:2.0", "spawn_id": "", "parent_pane": ""})
        # `last` moved on (a held or reverted save): the file describes
        # another layout than the sidecars, so it is not used at all.
        (d / "last").unlink()
        (d / "last").symlink_to("tmux_resurrect_B.txt")
        self.assertEqual(AS.read_layout(str(f)), (None, {}))
        (d / "last").unlink()
        self.assertEqual(AS.read_layout(str(f)), (None, {}))
        # A file from before the link fields: rows carry no evidence.
        (d / "last").symlink_to("tmux_resurrect_A.txt")
        f.write_text(US.join(["snapshot", "tmux_resurrect_A.txt", "111"]) + "\n"
                     + US.join(["pane", "work", "1", "0", "%5"]) + "\n")
        self.assertEqual(AS.read_layout(str(f))[1]["%5"]["spawn_id"], None)

    def test_evidence_decides_which_sessions_count(self):
        m = {"id": "s-abcd1234", "server": {"start_time": "111"}, "created": 0,
             "parent": {"pane": "%2", "session_id": "sid-p"},
             "child": {"pane": "%5", "session_id": "sid-c", "harness": "codex"}, "turns": []}
        sessions = {"work:0.0": "sid-p2", "work:1.0": "sid-c2"}
        rows = {"%2": {"target": "work:0.0", "spawn_id": "", "parent_pane": ""},
                "%5": {"target": "work:1.0", "spawn_id": "s-abcd1234", "parent_pane": "%2"}}
        # Live at the save: what ran there leads (a /clear'd parent's new id).
        self.assertEqual(AS.old_sessions(m, ("111", rows), sessions),
                         (["sid-p2", "sid-p"], ["sid-c2", "sid-c"], True))
        # Saved NOT so linked: nothing.
        for sp, pp in (("", "%2"), ("s-other0000", "%2"), ("s-abcd1234", ""), ("s-abcd1234", "%9")):
            rows["%5"].update(spawn_id=sp, parent_pane=pp)
            self.assertEqual(AS.old_sessions(m, ("111", rows), sessions), ([], [], False), (sp, pp))
        # No evidence (another server's file, or no row): only known ids.
        self.assertEqual(AS.old_sessions(m, ("999", rows), sessions), (["sid-p"], ["sid-c"], None))
        rows["%5"].update(spawn_id=None, parent_pane=None)
        self.assertEqual(AS.old_sessions(m, ("111", rows), sessions), (["sid-p"], ["sid-c"], None))
        sessions["work:0.0"] = "sid-p"
        self.assertEqual(AS.old_sessions(m, ("111", rows), sessions)[0], ["sid-p"])


@unittest.skipUnless(REAL_TMUX and (PLUGIN / "scripts/lib-detect.sh").exists(),
                     "tmux and tmux-assistant-resurrect required")
class RestartLinks(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="rl-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "h"
        (self.home / ".local/state/tmux-mcp").mkdir(parents=True)
        (self.home / ".local/state/tmux-mcp/token").write_text("test-token\n")
        self.bin = self.tmp / "b"
        self.bin.mkdir()
        for c in ("claude", "abby", "codex", "opencode", "grok", "copilot", "agy", "cursor-agent", "aider"):
            write_exe(self.bin / c, "#!/bin/sh\nexit 1\n")
        write_exe(self.bin / "agent-spawn", '#!/bin/sh\nexec python3 "%s" "$@"\n' % SPAWN)
        self.res = self.tmp / "r"           # the session trackers' records
        self.res.mkdir()
        self.rdir = self.tmp / "z"          # @resurrect-dir
        self.rdir.mkdir()
        # The hook's background relink (its argv names this dir) must not
        # outlive a failed test.
        self.addCleanup(subprocess.run, ["pkill", "-f", "--", "--layout %s/" % self.rdir], capture_output=True)
        self.tmpdir = self.tmp / "t"
        self.tmpdir.mkdir()
        self.state = self.home / ".local/state/agent-spawn"
        path = "%s:%s:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin" % (self.bin, os.path.dirname(REAL_TMUX))
        self.base = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE", "CODEX_THREAD_ID",
                                                                     "AGENT_SPAWN_STATE", "AGENT_SPAWN_DIR")}
        self.base.update(HOME=str(self.home), PATH=path, TMUX_TMPDIR=str(self.tmpdir),
                         LAUNCH_PATH=str(self.bin), LAUNCH_HOME=str(self.home),
                         AGENT_SPAWN_LAUNCH=str(LAUNCH), AGENT_SPAWN_SELF_LIB=str(SCRIPTS / "agent-self-lib.sh"),
                         AGENT_SPAWN_SESSION_LIB=str(SCRIPTS / "agent-session-lib.sh"),
                         AGENT_SPAWN_CLOSED_TABS="/usr/bin/true", AGENT_SPAWN_POLL="0.1",
                         TMUX_MCP_URL="http://127.0.0.1:9/mcp", TMUX_ASSISTANT_RESURRECT_DIR=str(self.res),
                         TMUX_ASSISTANT_RESURRECT_PLUGIN=str(PLUGIN), AGENT_SPAWN_BIN=str(self.bin / "agent-spawn"),
                         NOTIFY_SH="/usr/bin/true", CLAUDE_CHANNELS_LIB="/dev/null",
                         # result/list ask agent-status (on the record's server, -S): its files are the test's
                         AGENT_STATUS_BIN=os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser(
                             "~/.cache/agent-state/target/release/agent-status"),
                         AGENT_STATUS_CLAUDE_SESSIONS=str(self.tmp / "sessions"),
                         AGENT_PAUSE_STATE_DIR=str(self.tmp / "pause"), AGENT_STATUS_DIR=str(self.tmp / "as"))
        self.servers = []
        self.addCleanup(self.cleanup)

    def cleanup(self):
        for name, sock in self.servers:
            subprocess.run([REAL_TMUX, "-L", name, "-f", "/dev/null", "kill-server"], capture_output=True,
                           env=self.base, timeout=5)
            Path(sock).unlink(missing_ok=True)

    # --- helpers ---

    def server(self):
        """A new private server with session `work`; its socket path."""
        self.name = "rl-" + uuid.uuid4().hex[:8]
        r = self.tm("new-session", "-d", "-s", "work", "-x", "120", "-y", "30", "-P", "-F",
                    "#{socket_path}", "sleep 600")
        self.assertEqual(r.returncode, 0, r.stderr)
        sock = r.stdout.strip()
        self.servers.append((self.name, sock))
        self.tm("set", "-g", "default-command", "sleep 600")
        self.tm("set", "-g", "exit-empty", "off")
        self.tm("set", "-g", "@resurrect-dir", str(self.rdir))
        self.tm("set", "-g", "@resurrect-capture-pane-contents", "off")
        self.tm("set", "-g", "@resurrect-startup-grace-seconds", "0")
        self.tm("set", "-g", "@assistant-resurrect-client-wait", "0")
        self.env = dict(self.base, TMUX="%s,0,0" % sock, RESURRECT_SAVE_ALLOW_SOCKET=sock)
        return sock

    def tm(self, *a):
        return subprocess.run([REAL_TMUX, "-L", self.name, "-f", "/dev/null", *a], capture_output=True,
                              text=True, env=self.base, timeout=10)

    def out(self, *a):
        return self.tm(*a).stdout.strip()

    def opt(self, win, name):
        return self.tm("show-options", "-wqv", "-t", win, name).stdout.rstrip("\n")

    def setw(self, win, **opts):
        for k, v in opts.items():
            r = self.tm("set-option", "-w", "-t", win, k, str(v))
            self.assertEqual(r.returncode, 0, r.stderr)

    def unsetw(self, win, *names):
        for k in names:
            self.tm("set-option", "-uw", "-t", win, k)

    def cli(self, *a, **env):
        return subprocess.run(["python3", str(SPAWN), *a], capture_output=True, text=True,
                              env=dict(self.env, **env), timeout=60)

    def meta(self, sid):
        return json.loads((self.state / sid / "meta.json").read_text())

    def put_meta(self, sid, m):
        (self.state / sid / "meta.json").write_text(json.dumps(m))

    def record(self, pane, sid):
        """The session tracker's record for the harness in PANE (its pid on
        PANE's tty: the pane's own process)."""
        pid = self.out("display-message", "-p", "-t", pane, "#{pane_pid}")
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps(
            {"session_id": sid, "transcript_path": "", "env": {"tmux_pane": pane}}))

    def ids(self, target):
        return self.out("display-message", "-p", "-t", target, "#{window_id} #{pane_id}").split()

    def target(self, pane):
        return self.out("display-message", "-p", "-t", pane, "#{session_name}:#{window_index}.#{pane_index}")

    def agent(self, win, key=""):
        self.setw(win, **dict({"@agent_state": "idle", "@agent_kind": "claude"}, **({"@agent_key": key} if key else {})))

    def spawn(self, ppane, task):
        r = self.cli("spawn", "--task", task, "--", "do it", TMUX_PANE=ppane)
        self.assertEqual(r.returncode, 0, r.stderr)
        sid, pane, win = r.stdout.split()[:3]
        return sid, pane, win

    def wait_for(self, fn, what, timeout=20):
        end = time.time() + timeout
        while time.time() < end:
            v = fn()
            if v:
                return v
            time.sleep(0.1)
        self.fail("timed out waiting for " + what)

    def save(self, mode="", sessions=None):
        """resurrect-save.sh; SESSIONS {target: session id} becomes the
        assistant-sessions.json assistant-save.sh would write."""
        r = subprocess.run(["bash", str(SAVE), mode], env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        if sessions is not None:
            (self.rdir / "assistant-sessions.json").write_text(json.dumps({"timestamp": "t", "sessions": [
                {"pane": t, "tool": "claude", "session_id": s, "cwd": ""} for t, s in sessions.items()]}))
        return os.readlink(self.rdir / "last")

    def tab_state(self):
        return [l.split(US) for l in (self.rdir / "tab-state.txt").read_text().splitlines()]

    def restart(self):
        """Kill this server; a new one with the saved layout rebuilt at the
        same indexes, its ids shifted past the old ones."""
        last = os.readlink(self.rdir / "last")
        windows = [l.split("\t") for l in (self.rdir / last).read_text().splitlines() if l.startswith("window\t")]
        start = int(self.out("display-message", "-p", "#{start_time}"))
        self.tm("kill-server")
        # start_time has one-second resolution: B must not share A's.
        while int(time.time()) <= start:
            time.sleep(0.05)
        self.server()
        # A new server numbers its ids from @0/%0 again: burn a few, so the
        # restored tabs' ids differ from the saved ones (as they do live).
        for _ in range(9):
            self.tm("kill-window", "-t", self.out("new-window", "-d", "-P", "-F", "#{window_id}"))
        for w in windows:
            if w[2] != "0":
                self.assertEqual(self.tm("new-window", "-d", "-t", "work:%s" % w[2]).returncode, 0)

    def restore_hook(self, **env):
        r = subprocess.run(["bash", str(RESTORE_HOOK)], env=dict(self.env, AGENT_SPAWN_RELINK_WAIT="30", **env),
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        p = self.rdir / "assistant-restore.log"
        return p.read_text() if p.exists() else ""

    def marks(self):
        return [m for m in self.out("list-windows", "-t", "work", "-F", "#{window_index}=#{@snooze_back}").split()
                if not m.endswith("=")]

    def attach(self, session):
        """A real client on SESSION (a pty-backed `tmux attach`)."""
        primary, secondary = os.openpty()
        proc = subprocess.Popen([REAL_TMUX, "-L", self.name, "-f", "/dev/null", "attach", "-t", session],
                                env=self.base, stdin=secondary, stdout=secondary, stderr=secondary,
                                start_new_session=True)
        os.close(secondary)

        def done():
            proc.kill()
            proc.wait()
            os.close(primary)
        self.addCleanup(done)
        self.wait_for(lambda: session in self.out("list-clients", "-F", "#{client_session}").split(), "a client")

    # --- the restart ---

    def test_restart_keeps_links_and_snooze_back(self):
        # Server A.
        self.server()
        pw, pp = self.ids("work:0")
        self.agent(pw, "a")
        (s1, c1p, c1w), (s2, c2p, c2w) = self.spawn(pp, "keeps its link"), self.spawn(pp, "loses its child")
        self.assertEqual(self.opt(pw, "@agent_kids")[:1], "2")
        snooze_w = self.out("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_id}")
        self.setw(snooze_w, **{"@snooze_back": "1796000000"})
        self.out("new-window", "-d", "-t", "work:")
        self.record(pp, "sid-parent")
        self.record(c1p, "sid-c1")
        self.record(c2p, "sid-c2")
        # The second child's harness exits before the save: its session is in
        # no sidecar, only in its record (as reply_for would have kept it).
        m2 = self.meta(s2)
        m2["child"]["session_id"] = "sid-c2"
        self.put_meta(s2, m2)
        target = {p: self.target(p) for p in (pp, c1p, c2p)}
        snooze_idx = self.out("display-message", "-p", "-t", snooze_w, "#{window_index}")
        start_a = self.out("display-message", "-p", "#{start_time}")

        last = self.save(sessions={target[pp]: "sid-parent", target[c1p]: "sid-c1"})
        rows = self.tab_state()
        self.assertEqual(rows[0], ["snapshot", last, start_a])
        self.assertIn(["pane"] + target[c1p].replace(":", ".").split(".") + [c1p, s1, pp], rows)
        self.assertIn(["pane"] + target[pp].replace(":", ".").split(".") + [pp, "", ""], rows)
        self.assertEqual([x for x in rows if x[0] == "wopt"], [["wopt", "work", snooze_idx, "@snooze_back", "1796000000"]])
        before2 = self.meta(s2)

        # Server B: the layout rebuilt at the same indexes, then the hook.
        self.restart()
        start_b = self.out("display-message", "-p", "#{start_time}")
        self.assertNotEqual(start_a, start_b)
        log = self.restore_hook()
        self.assertIn("put back 1 persisted window option(s)", log)
        self.assertEqual(self.marks(), ["%s=1796000000" % snooze_idx])

        # The resumed harnesses come back: their records first...
        npw, npp = self.ids(target[pp])
        ncw, ncp = self.ids(target[c1p])
        self.assertNotEqual((npw, ncw), (pw, c1w))
        self.record(npp, "sid-parent")
        self.record(ncp, "sid-c1")
        time.sleep(1)
        self.assertEqual(self.opt(ncw, "@agent_spawn_id"), "")     # not started yet: not linked
        # ...then their SessionStart (the hooks' states).
        self.agent(npw, "q")
        self.agent(ncw)
        logf = self.rdir / "assistant-restore.log"
        self.wait_for(lambda: "relink: %s relinked" % s1 in logf.read_text(), "the relink")
        self.wait_for(lambda: "relink: %s left alone" % s2 in logf.read_text(), "s2's verdict")
        self.assertIn("the child (session sid-c2) did not come back", logf.read_text())

        want = {"@agent_parent": npw, "@agent_parent_pane": npp, "@agent_spawn_id": s1,
                "@agent_spawn_task": "keeps its link", "@agent_spawn_mode": "async", "@agent_child": npw}
        self.assertEqual({k: self.opt(ncw, k) for k in want}, want)
        self.assertRegex(self.opt(npw, "@agent_kids"), r"^1 [01]$")   # kids_reconcile ran
        m1 = self.meta(s1)
        self.assertEqual(m1["server"]["start_time"], start_b)
        self.assertEqual((m1["parent"]["window"], m1["parent"]["pane"], m1["parent"]["key"], m1["parent"]["handle"]),
                         (npw, npp, "q", "q"))
        self.assertEqual((m1["child"]["window"], m1["child"]["pane"], m1["child"]["session_id"]),
                         (ncw, ncp, "sid-c1"))
        self.assertEqual(len(m1["relinks"]), 1)
        # One side missing: untouched.
        self.assertEqual(self.meta(s2), before2)
        self.assertEqual(self.opt(self.ids(target[c2p])[0], "@agent_spawn_id"), "")

        # Twice is a no-op.
        r = self.cli("relink", "--id", s1, TMUX_PANE=npp)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("%s already linked" % s1, r.stdout)
        self.assertEqual(self.meta(s1), m1)
        r = self.cli("relink")
        self.assertNotIn(s1, r.stdout)                              # this server's: not a candidate
        self.assertEqual(self.meta(s2), before2)

        # The parent sees its child, and the child's report reaches it.
        mine = json.loads(self.cli("list", "--json", TMUX_PANE=npp).stdout)
        self.assertEqual([(x["id"], x["live"]) for x in mine], [(s1, True)])
        r = self.cli("report", "restored and done", TMUX_PANE=ncp)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.setw(ncw, **{"@agent_state": "running", "@agent_turn_start": int(time.time()),
                          "@agent_turn_origin": "agent t9 x"})
        self.setw(ncw, **{"@agent_state": "idle", "@agent_turn_end": "%d t9 loud" % time.time()})
        r = self.cli("result", s1, "--json", TMUX_PANE=npp)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = json.loads(r.stdout)
        self.assertEqual((r["reply_source"], r["reply"], r["pane"]), ("report", "restored and done", ncp))

    def test_links_not_live_at_the_save_stay_cut(self):
        self.server()
        p1w, p1p = self.ids("work:0")
        self.agent(p1w, "a")
        self.record(p1p, "sid-p1")                  # before the spawns: the records name them
        p2w, p2p = self.out("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_id} #{pane_id}").split()
        self.agent(p2w, "b")
        self.record(p2p, "sid-p2")
        s1, c1p, c1w = self.spawn(p1p, "parent replaced")
        s2, c2p, c2w = self.spawn(p2p, "child replaced")
        self.record(c1p, "sid-c1")
        self.record(c2p, "sid-c2")
        for s, sid in ((s1, "sid-c1"), (s2, "sid-c2")):
            m = self.meta(s)
            m["child"]["session_id"] = sid
            self.put_meta(s, m)
        self.assertEqual(self.meta(s1)["parent"]["session_id"], "sid-p1")
        # Parent 1 exits: kids_plan orphans its child, and a new claude (Z)
        # starts in its pane.
        self.unsetw(c1w, "@agent_parent", "@agent_parent_pane")
        self.setw(c1w, **{"@agent_kid_orphan": "a"})
        self.record(p1p, "sid-z")
        # Child 2's harness exits: the watcher's GC strips its tab, and a
        # stranger starts there.
        self.unsetw(c2w, "@agent_parent", "@agent_parent_pane", "@agent_spawn_id", "@agent_spawn_task",
                    "@agent_spawn_mode")
        self.record(c2p, "sid-stranger")
        tg = {p: self.target(p) for p in (p1p, p2p, c1p, c2p)}
        self.save(sessions={tg[p1p]: "sid-z", tg[p2p]: "sid-p2", tg[c1p]: "sid-c1", tg[c2p]: "sid-stranger"})
        before = {s: self.meta(s) for s in (s1, s2)}

        self.restart()
        self.restore_hook()
        new = {p: self.ids(tg[p]) for p in tg}
        for p, sid in ((p1p, "sid-z"), (p2p, "sid-p2"), (c1p, "sid-c1"), (c2p, "sid-stranger")):
            self.record(new[p][1], sid)
            self.agent(new[p][0])
        logf = self.rdir / "assistant-restore.log"
        for s in (s1, s2):
            self.wait_for(lambda: "relink: %s left alone: the save saw no live link" % s in logf.read_text(), s)
        for p in (c1p, c2p):
            self.assertEqual((self.opt(new[p][0], "@agent_spawn_id"), self.opt(new[p][0], "@agent_parent")), ("", ""))
        self.assertEqual({s: self.meta(s) for s in (s1, s2)}, before)
        # Without the save's evidence (no usable layout) only sessions the
        # record knows count: neither Z nor the stranger is taken.
        for s in (s1, s2):
            r = self.cli("relink", "--id", s, "--layout", "/dev/null")
            self.assertIn("%s left alone" % s, r.stdout)
        for p in (c1p, c2p):
            self.assertEqual(self.opt(new[p][0], "@agent_spawn_id"), "")
        self.assertEqual({s: self.meta(s) for s in (s1, s2)}, before)

    def test_dry_run_and_tabs_that_are_never_taken(self):
        self.server()
        pw, pp = self.ids("work:0")
        self.agent(pw, "a")
        s, cp, cw = self.spawn(pp, "x")
        s2, cp2, cw2 = self.spawn(pp, "y")
        self.record(pp, "sid-p")
        self.record(cp, "sid-c")
        # As if from the server before a restart: old ids, no link options.
        # The second record names the SAME child session (two records may
        # not both take one tab).
        for x, cpane in ((s, "%901"), (s2, "%902")):
            m = self.meta(x)
            m["server"]["start_time"] = "1"
            m["parent"].update(window="@900", pane="%900", session_id="sid-p")
            m["child"].update(window="@" + cpane[1:], pane=cpane, session_id="sid-c")
            self.put_meta(x, m)
        m = self.meta(s)
        for k in ("@agent_parent", "@agent_parent_pane", "@agent_spawn_id", "@agent_spawn_task"):
            self.tm("set-option", "-uw", "-t", cw, k)
        r = self.cli("relink", "--id", s, "--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("%s would relink: parent @900 %%900 -> %s %s (session sid-p)" % (s, pw, pp), r.stdout)
        self.assertIn("would set on %s: @agent_parent='%s'" % (cw, pw), r.stdout)
        self.assertEqual(self.meta(s), m)
        self.assertEqual(self.opt(cw, "@agent_spawn_id"), "")
        # Without --id only the layout's server's records are candidates.
        self.assertIn("nothing to relink", self.cli("relink", "--dry-run").stdout)
        # A tab that already is another record's child is never taken.
        self.setw(cw, **{"@agent_spawn_id": "s-other0000"})
        r = self.cli("relink", "--id", s)
        self.assertIn("already s-other0000's child", r.stdout)
        self.assertEqual(self.meta(s), m)
        self.assertEqual(self.opt(cw, "@agent_parent"), "")
        # Nor an orphaned one.
        self.tm("set-option", "-uw", "-t", cw, "@agent_spawn_id")
        self.setw(cw, **{"@agent_kid_orphan": "a"})
        r = self.cli("relink", "--id", s)
        self.assertIn("is orphaned", r.stdout)
        self.assertEqual(self.opt(cw, "@agent_spawn_id"), "")
        # Freed, it links - and only one of two records naming it does.
        self.tm("set-option", "-uw", "-t", cw, "@agent_kid_orphan")
        tab_state = self.rdir / "tab-state.txt"
        tab_state.write_text(US.join(["snapshot", "tmux_resurrect_X.txt", "1"]) + "\n")
        (self.rdir / "last").symlink_to("tmux_resurrect_X.txt")
        r = self.cli("relink")
        won = s if "%s relinked" % s in r.stdout else s2      # whichever came first
        lost = s2 if won == s else s
        self.assertIn("%s relinked" % won, r.stdout)
        self.assertIn("%s left alone: the child's tab %s was just taken" % (lost, cw), r.stdout)
        self.assertEqual((self.opt(cw, "@agent_spawn_id"), self.opt(cw, "@agent_parent")), (won, pw))
        self.assertEqual(self.meta(lost)["server"]["start_time"], "1")

    # --- @snooze_back ---

    def test_snooze_back_moves_the_fingerprint_and_the_tab_state(self):
        self.server()
        w = self.out("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_id}")
        idx = self.out("display-message", "-p", "-t", w, "#{window_index}")
        self.save("quiet")                              # no fingerprint yet: a full save
        self.assertEqual([x for x in self.tab_state() if x[0] == "wopt"], [])
        fp = (self.rdir / ".save-fingerprint").read_text()
        self.setw(w, **{"@snooze_back": "42"})
        self.save("quiet")
        self.assertNotEqual((self.rdir / ".save-fingerprint").read_text().split("\n", 1)[1], fp.split("\n", 1)[1])
        self.assertEqual([x for x in self.tab_state() if x[0] == "wopt"], [["wopt", "work", idx, "@snooze_back", "42"]])
        self.unsetw(w, "@snooze_back")                  # Mack landed on it
        self.save("quiet")
        self.assertEqual([x for x in self.tab_state() if x[0] == "wopt"], [])

    def test_restore_skips_a_window_a_client_is_on_and_a_running_server(self):
        self.server()
        a = self.out("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_index}")
        b = self.out("new-window", "-d", "-t", "work:", "-P", "-F", "#{window_index}")
        for i in (a, b):
            self.setw("work:" + i, **{"@snooze_back": "7"})
        self.save()
        # A prefix C-r on the server that wrote the file puts nothing back
        # (Mack landed on both since).
        self.unsetw("work:" + a, "@snooze_back")
        self.unsetw("work:" + b, "@snooze_back")
        self.assertNotIn("put back", self.restore_hook())
        self.assertEqual(self.marks(), [])
        # After a restart: back, except on the window a client is already on.
        self.restart()
        self.tm("select-window", "-t", "work:" + a)
        self.attach("work")
        self.assertIn("put back 1 persisted window option(s)", self.restore_hook())
        self.assertEqual(self.marks(), ["%s=7" % b])

    def test_guard_archives_and_reverts_tab_state(self):
        def snap(name, panes):
            (self.rdir / name).write_text("".join("pane\twork\t%d\t1\t:*\t0\t:\t:/\t1\tzsh\t:\n" % i
                                                  for i in range(panes)) + "state\twork\t\n")

        def tab_state(name):
            (self.rdir / "tab-state.txt").write_text(US.join(["snapshot", name, "1"]) + "\n"
                                                     + US.join(["wopt", "work", "1", "@snooze_back", "7"]) + "\n")

        def guard():
            r = subprocess.run(["bash", str(GUARD)], env=dict(self.base, RESURRECT_DIR=str(self.rdir),
                               RESURRECT_SERVER_START="", RESURRECT_EXCLUDE="agents"),
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)

        def link(name):
            (self.rdir / "last").unlink(missing_ok=True)
            (self.rdir / "last").symlink_to(name)
        good, bad = "tmux_resurrect_20261201T100000.txt", "tmux_resurrect_20261201T110000.txt"
        snap(good, 6)
        tab_state(good)
        link(good)
        guard()                                          # first run: adopted, archived
        self.assertEqual((self.rdir / "sidecar" / good / "tab-state.txt").read_text(),
                         (self.rdir / "tab-state.txt").read_text())
        snap(bad, 1)                                     # a shrink nothing checked
        tab_state(bad)
        link(bad)
        guard()
        self.assertEqual(os.readlink(self.rdir / "last"), good)
        self.assertEqual(self.tab_state()[0][1], good)  # reverted with `last`
        # An archive from before tab-state.txt existed: the current file stays,
        # naming the rejected snapshot, so neither reader uses it.
        (self.rdir / "sidecar" / good / "tab-state.txt").unlink()
        tab_state(bad)
        link(bad)
        guard()
        self.assertEqual((os.readlink(self.rdir / "last"), self.tab_state()[0][1]), (good, bad))
        self.assertEqual(AS.read_layout(str(self.rdir / "tab-state.txt")), (None, {}))
        self.server()
        self.tm("new-window", "-d", "-t", "work:1")
        self.assertNotIn("put back", self.restore_hook())
        self.assertEqual(self.marks(), [])


if __name__ == "__main__":
    unittest.main()
