"""Pause key (prefix P): scripts/executable_agent-pause.py.

Real tmux, never the live server: each test starts its own server under a
private TMUX_TMPDIR (TMUX and TMUX_PANE removed from the environment, and
`-f /dev/null`), so the script's bare `tmux` calls reach only that server.
Teardown kills it by its explicit socket path and removes the directory.

Agents are faked: each agent window runs `sleep`, and a claude-<pid>.json
record for that sleep's pid goes into a private tmux-assistant-resurrect dir
(TMUX_ASSISTANT_RESURRECT_DIR), which is exactly how the script (and tmux-mcp)
recognise an agent pane. tmux-mcp is a stub HTTP server in a thread that
speaks just enough Streamable-HTTP MCP and records every tools/call; the real
port is never touched. HOME and AGENT_PAUSE_STATE_DIR are private too.
Run with unittest or pytest.
"""
from datetime import datetime
import fcntl
import http.server
import importlib.util
import json
import os
from pathlib import Path
import pty
import shlex
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unittest
import unittest.mock

ROOT = Path(__file__).parents[1]
SCRIPT = ROOT / "scripts" / "executable_agent-pause.py"
CONF = ROOT / "agent-pause.conf"
TMUX = shutil.which("tmux")
TOKEN = "test-token-not-real"
# The status service the script asks: the crate's build unless AGENT_STATUS_BIN names one.
AGENT_STATUS = os.environ.get("AGENT_STATUS_BIN") or str(Path.home() / ".cache/agent-state/target/release/agent-status")


def load_module():
    spec = importlib.util.spec_from_file_location("agent_pause", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


AP = load_module()


class StubMcp:
    """Records calls; per-pane replies: sent (default) | held | refuse | error,
    and the post-send failures slow | drop | garbage."""

    def __init__(self, sse=True):
        self.calls, self.methods, self.deleted = [], [], 0
        self.reply = {}
        self.dialog_calls, self.dialog = [], {}
        self.slow = 2.5
        self.fail_initialized = False
        self.on_call = None   # f(args), run as each tools/call arrives (before the reply)
        self.sse = sse
        self.lock = threading.Lock()
        stub = self

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def send(self, code, obj=None, sid=None):
                body = b""
                if obj is not None:
                    raw = json.dumps(obj)
                    body = ("event: message\ndata: %s\n\n" % raw).encode() if stub.sse else raw.encode()
                self.send_response(code)
                self.send_header("Content-Type", "text/event-stream" if stub.sse else "application/json")
                if sid:
                    self.send_header("mcp-session-id", sid)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_DELETE(self):
                with stub.lock:
                    stub.deleted += 1
                self.send(200)

            def do_POST(self):
                n = int(self.headers.get("Content-Length") or 0)
                req = json.loads(self.rfile.read(n))
                if self.headers.get("Authorization") != "Bearer " + TOKEN:
                    self.send_response(401)
                    self.end_headers()
                    return
                m = req.get("method")
                with stub.lock:
                    stub.methods.append(m)
                if m == "initialize":
                    self.send(200, {"jsonrpc": "2.0", "id": req["id"], "result": {
                        "protocolVersion": req["params"]["protocolVersion"],
                        "capabilities": {"tools": {}}, "serverInfo": {"name": "stub", "version": "0"}}},
                        sid="stub-session")
                    return
                if m == "notifications/initialized":
                    self.send_response(500 if stub.fail_initialized else 202)
                    self.end_headers()
                    return
                assert self.headers.get("mcp-session-id") == "stub-session"
                args = req["params"]["arguments"]
                if req["params"]["name"] == "answer_limit_dialog":
                    # Kept apart from message_agent's calls. stub.dialog
                    # {pane: first reply line | "missing" (no such tool)}.
                    with stub.lock:
                        stub.dialog_calls.append(args)
                    how = stub.dialog.get(args["pane"], "no dialog")
                    if how == "missing":
                        self.send(200, {"jsonrpc": "2.0", "id": req["id"],
                                        "error": {"code": -32602, "message": "Tool answer_limit_dialog not found"}})
                    else:
                        self.send(200, {"jsonrpc": "2.0", "id": req["id"], "result": {"content": [
                            {"type": "text", "text": how + '\n{"options":[]}'}]}})
                    return
                with stub.lock:
                    stub.calls.append(args)
                if stub.on_call:
                    stub.on_call(args)
                how = stub.reply.get(args["pane"], "sent")
                p = args["pane"]
                # Failures AFTER the request arrived (tmux-mcp would deliver):
                if how in ("slow", "slowrefuse"):   # a slow reply (sent / refused)
                    time.sleep(stub.slow)
                    how = "sent" if how == "slow" else "refuse"
                elif how == "drop":          # hangs up: RemoteDisconnected
                    self.close_connection = True
                    return
                elif how == "garbage":       # a malformed status line: BadStatusLine
                    self.close_connection = True
                    self.wfile.write(b"HTTP/1.1 abc\r\n\r\n")
                    return
                text = {"sent": "sent to @x (s:1.0, pane %s)" % p,
                        "held": "held for @x (s:1.0, pane %s): its prompt box has a half-written draft in it." % p,
                        "chandown": "sent to @x (s:1.0, pane %s) (interrupted its running turn; channel "
                                    "down: pasted instead; if it persists, restart the tab)" % p,
                        # tmux-mcp's channel send that the Claude never took
                        # (its transcript never showed it): pasted once.
                        "resent": "sent to @x (s:1.0, pane %s) (interrupted its running turn; channel "
                                  "down: claude did not take the channel event, so it was resent by "
                                  "paste; if it persists, restart the tab)" % p,
                        "unconfirmed": "sent to @x (s:1.0, pane %s) via channel. not confirmed: no "
                                       "transcript to check it against (interrupted its running turn)" % p,
                        "refuse": "refused: x has no agent session"}.get(how, "no pane " + p)
                res = {"content": [{"type": "text", "text": text}]}
                if how == "error":
                    res["isError"] = True
                try:
                    self.send(200, {"jsonrpc": "2.0", "id": req["id"], "result": res})
                except OSError:
                    pass   # "slow": the client is gone

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.url = "http://127.0.0.1:%d/mcp" % self.httpd.server_address[1]
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def panes(self, message=None):
        return sorted(c["pane"] for c in self.calls if message is None or c["message"] == message)

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()


class Harness(unittest.TestCase):
    """A private tmux server + stub tmux-mcp + private dirs. No tests here."""

    def setUp(self):
        base = Path("/private/tmp/claude-%d" % os.getuid())
        base.mkdir(parents=True, exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="ap-", dir=str(base)))   # short: socket path limit
        self.addCleanup(shutil.rmtree, self.dir, True)
        for d in ("sock", "home", "state", "rec"):
            (self.dir / d).mkdir()
        (self.dir / "token").write_text(TOKEN + "\n")
        self.stub = StubMcp()
        self.addCleanup(self.stub.stop)
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("TMUX", "TMUX_PANE", "XDG_RUNTIME_DIR", "XDG_STATE_HOME", "TMUX_MCP_PORT")
                    and not k.startswith("AGENT_STATUS_")}
        self.env.update({
            # The status service, on this private server (ambient: TMUX unset,
            # TMUX_TMPDIR private), reading sessions from the private HOME and
            # pause files from the private state dir below.
            "AGENT_STATUS_BIN": AGENT_STATUS,
            "AGENT_STATUS_DIR": str(self.dir / "as"),
            "AGENT_STATUS_NOTICE": "",
            "AGENT_STATE_NOTICE": "",          # never the live publisher's notice
            "TMUX_TMPDIR": str(self.dir / "sock"),
            "HOME": str(self.dir / "home"),
            "AGENT_PAUSE_STATE_DIR": str(self.dir / "state"),
            "TMUX_MCP_URL": self.stub.url,
            "TMUX_MCP_TOKEN_FILE": str(self.dir / "token"),
            "TMUX_ASSISTANT_RESURRECT_DIR": str(self.dir / "rec"),
            "AGENT_PAUSE_WEZTERM": "off",      # never the real wezterm CLI
            "AGENT_PAUSE_DIALOG_DELAY": "0",   # limit-add's dialog pass, at once
            "TERM": "xterm-256color",
        })
        self.sock = None
        self.addCleanup(self.kill_server)
        self.t("-f", "/dev/null", "new-session", "-d", "-s", "main", "-x", "120", "-y", "30",
               "/bin/sleep 600")
        self.sock = self.t("display", "-p", "#{socket_path}")
        self.assertTrue(self.sock.startswith(str(self.dir)), self.sock)   # never the live server
        self.t("set", "-g", "exit-empty", "off")
        self.n = 0

    def kill_server(self):
        if self.sock:   # explicit socket only, never a bare kill-server
            subprocess.run([TMUX, "-S", self.sock, "kill-server"], env=self.env,
                           capture_output=True, timeout=10)

    # -- harness ---------------------------------------------------------
    def t(self, *args):
        r = subprocess.run([TMUX, *args], env=self.env, capture_output=True, text=True, timeout=10)
        if r.returncode:
            raise AssertionError("tmux %s: %s" % (args, r.stderr))
        return r.stdout.strip()

    def run_script(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), *args], env=self.env,
                              capture_output=True, text=True, timeout=60)

    def press(self):
        r = self.run_script("toggle", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "")   # the keybind path never prints
        return self.last_log()

    def last_log(self):
        lines = (self.dir / "state" / "log").read_text().splitlines()
        return json.loads(lines[-1])

    def wid(self, pane):
        return self.t("display", "-p", "-t", pane, "#{window_id}")

    def record(self, pane, sid, kind="claude", pid=None, **extra):
        pid = pid or int(self.t("display", "-p", "-t", pane, "#{pane_pid}"))
        (self.dir / "rec" / ("%s-%d.json" % (kind, pid))).write_text(json.dumps(dict({
            "session_id": sid, "cwd": "/x", "timestamp": "2026-10-15T10:00:%02dZ" % self.n,
            "env": {"tmux_pane": pane}}, **extra)))

    def window(self, state=None, workflow="", cua="", agent=True, summary=None):
        """A new window -> its pane id; agent=True also writes a session record."""
        self.n += 1
        pane = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:", "/bin/sleep 600")
        for opt, val in (("@agent_state", state), ("@agent_workflow", workflow), ("@agent_cua", cua),
                         ("@agent_summary", summary or ("proj/agent %d" % self.n))):
            if val:
                self.t("set", "-w", "-t", pane, opt, val)
        if agent:
            self.record(pane, "sid-%d" % self.n)
        return pane

    def claude_status(self, pane, status):
        """The pane's Claude sessions file (~/.claude/sessions/<pid>.json),
        whose `status` agent-status joins to the window."""
        pid = int(self.t("display", "-p", "-t", pane, "#{pane_pid}"))
        d = self.dir / "home" / ".claude" / "sessions"
        d.mkdir(parents=True, exist_ok=True)
        ms = int(time.time() * 1000)
        (d / ("%d.json" % pid)).write_text(json.dumps({
            "pid": pid, "sessionId": "real-" + pane, "status": status, "statusUpdatedAt": ms,
            "updatedAt": ms, "tmux": self.t("display", "-p", "-t", pane,
                                            "#{session_name}:#{window_id}.#{pane_id}")}))

    def state(self):
        p = self.dir / "state" / "paused.json"
        return json.loads(p.read_text()) if p.exists() else None

    def paused_opt(self):
        return self.t("display", "-p", "#{@agents_paused}")

    def age_misses(self, seconds):
        """The clock, injected: move every saved first miss `seconds` back."""
        p = self.dir / "state" / "paused.json"
        st = json.loads(p.read_text())
        for t in st["targets"]:
            if t.get("first_miss_at"):
                t["first_miss_at"] -= seconds
        p.write_text(json.dumps(st))


@unittest.skipUnless(TMUX, "tmux not installed")
class PauseKey(Harness):
    # -- pause selection ---------------------------------------------------
    def test_only_pausable_agents_are_paused(self):
        run = self.window("running")
        wf = self.window("idle", workflow="1")          # main agent idle, its workflow out
        drive = self.window("running", cua="Safari")    # driving an app inside its turn
        # A finished turn's cua linger is not work (agent-status, contract
        # 3.1 "cua tail after turn end"): no PAUSE for it any more.
        self.window("done", cua="Safari")
        for s in ("idle", "done", "needs-input", "failed"):
            self.window(s)
        self.window(None)                                # agent with no state yet
        self.window("running", agent=False)              # working, but no agent pane
        self.window(None, agent=False)                   # a plain shell window
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), sorted([run, wf, drive]))
        self.assertTrue(all(c["raw"] is True for c in self.stub.calls))
        st = self.state()
        self.assertEqual(sorted(t["pane_id"] for t in st["targets"]), sorted([run, wf, drive]))
        why = {t["pane_id"]: t["why"] for t in st["targets"]}   # agent-status's pausable.why
        self.assertEqual((why[run], why[wf], why[drive]),
                         ("turn running", "own background work out", "turn running, driving an app"))
        self.assertTrue(all(t["session_id"].startswith("sid-") for t in st["targets"]))
        self.assertEqual(self.paused_opt(), "3")
        # Truthful: delivered, not yet stopped.
        self.assertIn("pausing 3 agents", entry["message"])
        self.assertNotIn("paused 3", entry["message"])
        self.assertIn("1 working window had no agent pane", entry["message"])
        self.assertEqual(self.stub.deleted, 1)          # MCP session closed

    def test_a_blocked_stop_is_paused(self):
        # A Claude whose Stop a hook blocked: @agent_state done, but its
        # sessions file says busy since: the turn is still open (contract A1).
        a = self.window("done")
        self.t("set", "-w", "-t", a, "@agent_kind", "claude")
        self.t("set", "-w", "-t", a, "@agent_turn_end", "%d - loud" % (time.time() - 30))
        self.claude_status(a, "busy")
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.assertEqual(self.state()["targets"][0]["why"], "turn running")

    def test_no_agent_status_refuses_and_sends_nothing(self):
        self.window("running")
        self.env["AGENT_STATUS_BIN"] = str(self.dir / "no-such-agent-status")
        entry = self.press()
        self.assertEqual(entry["mode"], "refused")
        self.assertIn("nothing paused: agent-status unavailable", entry["message"])
        self.assertEqual(self.stub.methods, [])
        self.assertIsNone(self.state())
        self.assertFalse((self.dir / "state" / "progress.json").exists())
        r = self.run_script("dry-run")
        self.assertEqual(r.returncode, 1)
        self.assertIn("cannot tell who is working", r.stdout)
        self.assertNotIn("would pause", r.stdout)
        # It runs but fails (exit 2: here, no such tmux server): refused too.
        self.env.update(AGENT_STATUS_BIN=AGENT_STATUS, AGENT_STATUS_TMUX_SOCKET="no-such-server")
        entry = self.press()
        self.assertEqual(entry["mode"], "refused")
        self.assertIn("nothing paused: agent-status failed", entry["message"])
        self.assertEqual(self.stub.methods, [])

    def test_a_dialog_is_never_paused_but_a_raised_ask_with_work_out_is(self):
        # A real dialog on screen (a gate, here beside a cua linger) waits
        # on Mack: pause must not message it. A lone raised ask with
        # nothing running is the same.
        self.window("needs-input", cua="Safari")
        lone = self.window("needs-input")
        self.t("set", "-w", "-t", lone, "@agent_ask_bg", "1")
        entry = self.press()
        self.assertIn("no agents are working", entry["message"])
        self.assertIsNone(self.state())
        self.assertEqual(self.stub.methods, [])
        # ASKS WHILE WORK IS OUT: an ask the agent raised itself
        # (@agent_ask_bg) while its own background work is still out
        # (@agent_workflow) is still working: pause stops that work, and
        # the indicator keeps the ask through the pause.
        asked = self.window("needs-input", workflow="1")
        self.t("set", "-w", "-t", asked, "@agent_ask_bg", "1")
        entry = self.press()
        self.assertIn("pausing 1 agent", entry["message"])

    def test_zero_working_writes_nothing_and_contacts_nobody(self):
        self.window("idle")
        self.window("done")
        self.window("needs-input")
        entry = self.press()
        self.assertIn("no agents are working", entry["message"])
        self.assertIsNone(self.state())
        self.assertEqual(self.stub.methods, [])
        self.assertEqual(self.paused_opt(), "")

    def test_agent_pane_is_the_recorded_one_not_the_active_one(self):
        pane = self.window("running")
        other = self.t("split-window", "-d", "-P", "-F", "#{pane_id}", "-t", pane, "/bin/sleep 600")
        self.t("select-pane", "-t", other)
        self.press()
        self.assertEqual(self.stub.panes(), [pane])

    # -- opencode -----------------------------------------------------------
    def fake_opencode(self, *args):
        return self.fake_agent("opencode", *args)

    def fake_agent(self, name, *args):
        """A pane whose process is argv `<name> - <args>` (exec -a) and
        sleeps: python reading its program from stdin (`-`, which the argv
        rules skip as an option), so any args can follow."""
        prog = self.dir / "sleep.py"
        prog.write_text("import time\ntime.sleep(600)\n")
        cmd = "exec -a %s %s - %s < %s" % (name, shlex.quote(sys.executable),
                                          " ".join(shlex.quote(a) for a in args),
                                          shlex.quote(str(prog)))
        return self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:",
                      "/bin/bash -c %s" % shlex.quote(cmd))

    def wait_args(self, pane, needle):
        pid = int(self.t("display", "-p", "-t", pane, "#{pane_pid}"))
        deadline = time.time() + 5
        while needle not in AP.proc_args(pid) and time.time() < deadline:
            time.sleep(0.05)
        self.assertIn(needle, AP.proc_args(pid))
        return pid

    def test_opencode_agent_is_paused_as_opencode(self):
        self.n += 1
        oc = self.fake_opencode("--port", "0", "-c")
        pid = self.wait_args(oc, "opencode")
        self.t("set", "-w", "-t", oc, "@agent_state", "running")
        self.t("set", "-w", "-t", oc, "@agent_kind", "opencode")
        self.record(oc, "ses_abc", kind="opencode", pid=pid)
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [oc])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["session_id"], t["found_by"]), ("opencode", "ses_abc", "record"))

    def test_opencode_serve_and_attach_records_are_not_agents(self):
        panes = []
        for args in (("serve", "--port", "4096"), ("attach", "http://127.0.0.1:4096")):
            self.n += 1
            p = self.fake_opencode(*args)
            pid = self.wait_args(p, args[0])
            self.t("set", "-w", "-t", p, "@agent_state", "running")   # a leftover state
            self.record(p, "ses_%d" % self.n, kind="opencode", pid=pid)
            panes.append(p)
        entry = self.press()
        self.assertEqual(self.stub.calls, [])
        self.assertIsNone(self.state())
        self.assertIn("2 working windows had no agent pane", entry["message"])

    def test_opencode_command_fallback_needs_the_opencode_kind(self):
        # No record: an `opencode` pane is the agent only in a window marked
        # @agent_kind opencode (the watcher's TUI-only mark), and the kind is
        # opencode, never the old "claude" guess.
        b = self.dir / "bin"; b.mkdir()
        shutil.copy("/bin/sleep", b / "opencode")
        def win(kind):
            p = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:", "%s 600" % (b / "opencode"))
            self.t("set", "-w", "-t", p, "@agent_state", "running")
            if kind:
                self.t("set", "-w", "-t", p, "@agent_kind", kind)
            return p
        marked, unmarked = win("opencode"), win("")
        deadline = time.time() + 5
        while time.time() < deadline and self.t("display", "-p", "-t", marked, "#{pane_current_command}") != "opencode":
            time.sleep(0.05)
        self.assertEqual(self.t("display", "-p", "-t", unmarked, "#{pane_current_command}"), "opencode")
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [marked])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["found_by"]), ("opencode", "command"))
        self.assertIn("1 working window had no agent pane", entry["message"])

    # -- grok ---------------------------------------------------------------
    def test_grok_agent_is_paused_as_grok(self):
        self.n += 1
        g = self.fake_agent("grok", "-c")
        pid = self.wait_args(g, "grok")
        self.t("set", "-w", "-t", g, "@agent_state", "running")
        self.t("set", "-w", "-t", g, "@agent_kind", "grok")
        self.record(g, "019a-grok", kind="grok", pid=pid)
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [g])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["session_id"], t["found_by"]), ("grok", "019a-grok", "record"))

    def test_grok_headless_records_are_not_agents(self):
        for args in (("-p", "hi"), ("--single", "hi"), ("--prompt-file", "x.md")):
            self.n += 1
            p = self.fake_agent("grok", *args)
            pid = self.wait_args(p, args[0])
            self.t("set", "-w", "-t", p, "@agent_state", "running")   # a leftover state
            self.record(p, "gs_%d" % self.n, kind="grok", pid=pid)
        entry = self.press()
        self.assertEqual(self.stub.calls, [])
        self.assertIsNone(self.state())
        self.assertIn("3 working windows had no agent pane", entry["message"])

    def test_a_recorded_grok_whose_prompt_reads_like_a_subcommand_is_an_agent(self):
        # `grok "help me fix X"`: ps loses the quotes. Its session record
        # proves the TUI (utility subcommands never fire SessionStart).
        self.n += 1
        g = self.fake_agent("grok", "help", "me", "fix", "X")
        pid = self.wait_args(g, "help me")
        self.t("set", "-w", "-t", g, "@agent_state", "running")
        self.record(g, "019a-help", kind="grok", pid=pid)
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [g])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["session_id"]), ("grok", "019a-help"))

    def test_a_compat_claude_record_from_grok_is_grok(self):
        # Grok's compat Claude hooks filed its session as claude-<pid>.json
        # (`hookEventName` / "tool":"grok"): a grok pid makes it a grok record,
        # filter and all.
        self.n += 1
        g = self.fake_agent("grok", "-c")
        pid = self.wait_args(g, "grok")
        self.t("set", "-w", "-t", g, "@agent_state", "running")
        self.record(g, "019a-compat", kind="claude", pid=pid, hookEventName="session_start")
        self.n += 1
        h = self.fake_agent("grok", "-p", "hi")                  # headless: still dropped
        hpid = self.wait_args(h, "-p hi")
        self.t("set", "-w", "-t", h, "@agent_state", "running")
        self.record(h, "019a-headless", kind="claude", pid=hpid, tool="grok")
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [g])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["session_id"], t["found_by"]), ("grok", "019a-compat", "record"))
        self.assertIn("1 working window had no agent pane", entry["message"])

    def test_a_claude_record_overwritten_by_grok_stays_claude_without_its_session(self):
        # A `grok -p` in a Claude tab's Bash tool overwrote that Claude's
        # record with Grok's payload: still the Claude pane, session unknown,
        # and still resumed (a sid-less record identifies nobody else).
        c = self.window("running", agent=False)
        self.record(c, "grok-sid-not-claudes", tool="grok", hookEventName="stop")
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [c])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["session_id"], t["found_by"]), ("claude", "", "record"))
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [c])

    def test_grok_command_fallback_needs_the_grok_kind(self):
        # No record: a grok pane (pane_current_command `grok-macos-aarc`, the
        # real binary's p_comm cut short) is the agent only in a window
        # marked @agent_kind grok, and the kind is grok.
        b = self.dir / "bin"; b.mkdir()
        shutil.copy("/bin/sleep", b / "grok-macos-aarch64")
        def win(kind):
            p = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:",
                       "%s 600" % (b / "grok-macos-aarch64"))
            self.t("set", "-w", "-t", p, "@agent_state", "running")
            if kind:
                self.t("set", "-w", "-t", p, "@agent_kind", kind)
            return p
        marked, unmarked = win("grok"), win("")
        deadline = time.time() + 5
        while time.time() < deadline and not (
                self.t("display", "-p", "-t", marked, "#{pane_current_command}").startswith("grok")
                and self.t("display", "-p", "-t", unmarked, "#{pane_current_command}").startswith("grok")):
            time.sleep(0.05)
        self.assertTrue(self.t("display", "-p", "-t", unmarked, "#{pane_current_command}").startswith("grok"))
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [marked])
        (t,) = self.state()["targets"]
        self.assertEqual((t["kind"], t["found_by"]), ("grok", "command"))
        self.assertIn("1 working window had no agent pane", entry["message"])

    # -- copilot / agy ---------------------------------------------------------
    def test_copilot_and_agy_agents_are_paused_as_their_kinds(self):
        panes = {}
        for kind, args in (("copilot", ("--model", "gpt-5")), ("agy", ("--sandbox",))):
            self.n += 1
            p = self.fake_agent(kind, *args)
            pid = self.wait_args(p, kind)
            self.t("set", "-w", "-t", p, "@agent_state", "running")
            self.t("set", "-w", "-t", p, "@agent_kind", kind)
            self.record(p, "%s-sid" % kind, kind=kind, pid=pid)
            panes[kind] = p
        self.press()
        self.assertEqual(sorted(self.stub.panes(AP.PAUSE_MSG)), sorted(panes.values()))
        got = sorted((t["kind"], t["session_id"], t["found_by"]) for t in self.state()["targets"])
        self.assertEqual(got, [("agy", "agy-sid", "record"), ("copilot", "copilot-sid", "record")])

    def test_copilot_and_agy_headless_records_are_not_agents(self):
        for kind, args in (("copilot", ("-p", "hi")), ("copilot", ("--prompt=hi",)), ("agy", ("--print", "hi")),
                           ("copilot", ("sessions",)), ("agy", ("models",))):
            self.n += 1
            p = self.fake_agent(kind, *args)
            pid = self.wait_args(p, args[0])
            self.t("set", "-w", "-t", p, "@agent_state", "running")   # a leftover state
            self.record(p, "s_%d" % self.n, kind=kind, pid=pid)
        entry = self.press()
        self.assertEqual(self.stub.calls, [])
        self.assertIsNone(self.state())
        self.assertIn("5 working windows had no agent pane", entry["message"])

    def test_copilot_and_agy_command_fallback_needs_their_kind(self):
        # No record (Copilot files its session only at the first prompt): its
        # pane (pane_current_command `copilot` / `agy`) is the agent only in a
        # window marked with that kind.
        b = self.dir / "bin"; b.mkdir()
        for kind in ("copilot", "agy"):
            shutil.copy("/bin/sleep", b / kind)
        def win(cmd, kind):
            p = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:", "%s 600" % (b / cmd))
            self.t("set", "-w", "-t", p, "@agent_state", "running")
            if kind:
                self.t("set", "-w", "-t", p, "@agent_kind", kind)
            return p
        marked = [win("copilot", "copilot"), win("agy", "agy")]
        unmarked = [win("copilot", ""), win("agy", "copilot")]
        deadline = time.time() + 5
        while time.time() < deadline and any(
                self.t("display", "-p", "-t", p, "#{pane_current_command}") not in ("copilot", "agy")
                for p in marked + unmarked):
            time.sleep(0.05)
        entry = self.press()
        self.assertEqual(sorted(self.stub.panes(AP.PAUSE_MSG)), sorted(marked))
        self.assertEqual(sorted((t["kind"], t["found_by"]) for t in self.state()["targets"]),
                         [("agy", "command"), ("copilot", "command")])
        self.assertIn("2 working windows had no agent pane", entry["message"])

    def test_sessionless_target_needs_the_same_pane_process(self):
        # A command-fallback target has no session id, only a pane id. After
        # a server restore the same %N can be another agent: it must not get
        # the RESUME (2026-10-22). respawn-pane keeps the id, new pane_pid.
        b = self.dir / "bin"; b.mkdir()
        shutil.copy("/bin/sleep", b / "opencode")
        p = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:", "%s 600" % (b / "opencode"))
        self.t("set", "-w", "-t", p, "@agent_state", "running")
        self.t("set", "-w", "-t", p, "@agent_kind", "opencode")
        deadline = time.time() + 5
        while time.time() < deadline and self.t("display", "-p", "-t", p, "#{pane_current_command}") != "opencode":
            time.sleep(0.05)
        self.press()
        (t,) = self.state()["targets"]
        self.assertEqual((t["session_id"], t["pane_pid"], t["pane_cmd"]),
                         ("", self.t("display", "-p", "-t", p, "#{pane_pid}"), "opencode"))
        self.t("respawn-pane", "-k", "-t", p, "/bin/sleep 600")
        self.record(p, "sid-another-agent")
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertEqual(entry["targets"][0]["detail"], "pane now runs something else")

    # -- round trip --------------------------------------------------------
    def test_resume_goes_to_the_saved_set_not_a_fresh_scan(self):
        a = self.window("running")
        b = self.window("idle", workflow="1")
        idle = self.window("idle")
        self.press()
        # While the lid is shut: a finishes, the idle one starts working.
        self.t("set", "-w", "-t", a, "@agent_state", "done")
        self.t("set", "-w", "-t", idle, "@agent_state", "running")
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), sorted([a, b]))
        self.assertNotIn(idle, self.stub.panes())
        self.assertIsNone(self.state())
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertEqual(sorted(t["result"] for t in last["resume"]), ["sent", "sent"])
        self.assertEqual(self.paused_opt(), "")
        self.assertIn("resumed 2 agents", entry["message"])
        # A third press is a fresh pause again: b's workflow is still out.
        self.press()
        self.assertEqual(sorted(t["pane_id"] for t in self.state()["targets"]), sorted([b, idle]))

    def test_gone_pane_is_reported_and_skipped(self):
        a = self.window("running")
        b = self.window("running")
        self.press()
        self.t("kill-pane", "-t", a)
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [b])
        self.assertIn("gone 1", entry["message"])
        gone = [t for t in entry["targets"] if t["result"] == "gone"]
        self.assertEqual([t["pane_id"] for t in gone], [a])
        # A miss is kept (records lag after a resurrect restore)...
        self.assertIn("1 still paused — press prefix P again to retry", entry["message"])
        self.assertEqual([(t["pane_id"], t["miss_count"]) for t in self.state()["targets"]], [(a, 1)])
        self.assertEqual(self.paused_opt(), "1")
        # ...and a second miss a minute later drops it: the toggle leaves resume mode.
        self.age_misses(61)
        entry = self.press()
        self.assertIn("dropped after 2 misses", entry["message"])
        self.assertNotIn("still paused", entry["message"])
        self.assertIsNone(self.state())
        self.assertEqual(self.paused_opt(), "")
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [b])   # nothing new sent

    def test_resume_right_after_a_restore_retries_instead_of_pausing(self):
        a = self.window("running")
        self.press()
        recs = {f.name: f.read_text() for f in (self.dir / "rec").iterdir()}
        for f in (self.dir / "rec").iterdir():
            f.unlink()                                     # SessionStart hooks not run yet
        entry = self.press()
        self.assertIn("resume reached no agents", entry["message"])
        self.assertIsNotNone(self.state())
        entry = self.press()                               # an impatient second press
        self.assertNotIn("dropped", entry["message"])      # 2 misses, but not 60 s apart
        self.assertEqual(self.state()["targets"][0]["miss_count"], 2)
        for name, text in recs.items():                    # the hooks catch up
            (self.dir / "rec" / name).write_text(text)
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])   # resumed, not re-paused
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.assertIsNone(self.state())

    def test_resume_follows_the_session_to_a_new_pane(self):
        a = self.window("running")
        self.press()
        # A resurrect restore: a's pane is gone, the session lives on elsewhere.
        for f in (self.dir / "rec").iterdir():
            f.unlink()
        self.t("kill-pane", "-t", a)
        new = self.t("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main:", "/bin/sleep 600")
        self.record(new, "sid-1")
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [new])

    def test_pane_running_another_session_is_not_resumed(self):
        a = self.window("running")
        self.press()
        for f in (self.dir / "rec").iterdir():
            f.unlink()
        self.record(a, "sid-somebody-else")
        entry = self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertEqual(entry["targets"][0]["detail"], "pane now runs another session")
        self.age_misses(61)
        self.press()                      # the second miss, a minute on, drops it
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertIsNone(self.state())

    def test_claude_session_id_comes_from_the_sessions_file(self):
        a = self.window("running")
        pid = int(self.t("display", "-p", "-t", a, "#{pane_pid}"))
        d = self.dir / "home" / ".claude" / "sessions"
        d.mkdir(parents=True)
        (d / ("%d.json" % pid)).write_text(json.dumps({"pid": pid, "sessionId": "real-sid"}))
        self.press()
        self.assertEqual(self.state()["targets"][0]["session_id"], "real-sid")
        # Resume matches on it: the record still says sid-1, the pane runs real-sid.
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])

    def test_always_refused_agent_ages_out(self):
        a = self.window("running")
        self.press()
        self.stub.reply = {a: "refuse"}
        self.press()
        entry = self.press()                               # failed twice, quickly: kept
        self.assertNotIn("dropped", entry["message"])
        self.assertEqual(self.state()["targets"][0]["miss_count"], 2)
        self.assertEqual(self.paused_opt(), "1")
        self.age_misses(61)
        entry = self.press()                               # and again a minute on: dropped
        self.assertIn("1 dropped after 3 misses", entry["message"])
        self.assertIsNone(self.state())
        self.assertEqual(self.paused_opt(), "")
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertTrue(last["resume"][0]["dropped"])
        self.press()                                       # the toggle is free: a fresh pause
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a, a])

    def test_resume_that_reaches_nobody_keeps_the_set(self):
        a = self.window("running")
        b = self.window("running")
        self.press()
        self.stub.reply = {a: "refuse", b: "error"}
        entry = self.press()
        self.assertIn("resume reached no agents", entry["message"])
        self.assertIn("2 still paused — press prefix P again to retry", entry["message"])
        self.assertEqual(sorted(t["pane_id"] for t in self.state()["targets"]), sorted([a, b]))
        self.assertEqual(self.paused_opt(), "2")
        self.stub.reply = {b: "refuse"}
        entry = self.press()                               # retry: a gets it, b still not
        self.assertIn("resumed 1 agent", entry["message"])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [b])
        self.assertEqual(self.paused_opt(), "1")
        self.stub.reply = {}
        self.press()
        self.assertIsNone(self.state())
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), sorted([a, b]))   # never re-paused
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertEqual(last["resume_attempts"], 3)

    def test_paused_flag_follows_the_saved_set(self):
        """@agent_paused marks exactly the agents a PAUSE reached; a resume
        clears it (and a window still `paused` goes idle), a refused resume
        puts both back."""
        flag = lambda p: self.t("display", "-p", "-t", p, "#{@agent_paused}").strip()
        st = lambda p: self.t("display", "-p", "-t", p, "#{@agent_state}").strip()
        a = self.window("running")
        b = self.window("running")
        self.stub.reply = {b: "refuse"}
        self.press()
        self.assertTrue(flag(a).isdigit(), flag(a))
        self.assertEqual(flag(b), "")                      # refused: never paused
        self.t("set", "-w", "-t", a, "@agent_state", "paused")   # the hook's Stop
        self.stub.reply = {a: "refuse"}
        self.press()                                       # resume refused
        self.assertTrue(flag(a).isdigit())
        self.assertEqual(st(a), "paused")
        self.stub.reply = {}
        self.press()                                       # resume reaches a
        self.assertEqual((flag(a), st(a)), ("", "idle"))
        self.assertIsNone(self.state())
        # A window the RESUME's turn already made running is left running.
        self.t("set", "-w", "-t", b, "@agent_state", "running")
        self.press()
        self.t("set", "-w", "-t", b, "@agent_state", "running")
        self.press()
        self.assertEqual((flag(b), st(b)), ("", "running"))

    def test_gone_agent_leaves_no_flag_behind(self):
        """A paused pane that now runs another session (/clear, a restart)
        is gone for the resume, and its flag must still be cleared; a closed
        pane in the same set must not stop the others' flags from moving."""
        flag = lambda p: self.t("display", "-p", "-t", p, "#{@agent_paused}").strip()
        a = self.window("running")
        b = self.window("running")
        c = self.window("running")
        self.press()
        self.assertTrue(all(flag(p).isdigit() for p in (a, b, c)))
        self.record(a, "sid-new")                          # a's pane: another session now
        self.t("kill-pane", "-t", b)                       # b: closed
        self.t("set", "-w", "-t", a, "@agent_state", "paused")
        self.press()                                       # resume: a, b gone; c reached
        self.assertEqual(flag(a), "")
        self.assertEqual(self.t("display", "-p", "-t", a, "#{@agent_state}").strip(), "idle")
        self.assertEqual(flag(c), "")
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [c])

    def test_no_reply_after_send_counts_as_reached(self):
        a = self.window("running")
        b = self.window("running")
        self.env["AGENT_PAUSE_CALL_TIMEOUT"] = "1"
        self.stub.reply = {a: "slow"}
        entry = self.press()
        st = self.state()
        self.assertEqual({t["pane_id"]: t["result"] for t in st["targets"]}, {a: "unknown", b: "sent"})
        self.assertIn("1 unconfirmed", entry["message"])
        self.assertNotIn("kickstart", json.dumps(entry))   # a kickstart would drop held messages
        self.stub.reply = {}
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), sorted([a, b]))

    def test_broken_http_mid_delivery_never_loses_the_pause(self):
        a = self.window("running")
        b = self.window("running")
        c = self.window("running")
        self.stub.reply = {a: "drop", b: "garbage"}
        entry = self.press()
        self.assertEqual(entry["mode"], "pause")           # no crash
        st = self.state()
        self.assertEqual({t["pane_id"]: t["result"] for t in st["targets"]},
                         {a: "unknown", b: "unknown", c: "sent"})
        self.assertIn("pausing 3 agents", entry["message"])

    def test_initialize_failure_still_closes_the_session(self):
        self.window("running")
        self.stub.fail_initialized = True
        entry = self.press()
        self.assertIn("pause failed, nothing sent", entry["message"])
        self.assertEqual(self.stub.deleted, 1)
        self.assertEqual(self.stub.calls, [])
        self.assertIsNone(self.state())

    # -- delivery outcomes -------------------------------------------------
    def test_partial_failure_saves_only_the_delivered(self):
        a = self.window("running")
        b = self.window("running")
        h = self.window("running")
        self.stub.reply = {b: "refuse", h: "held"}
        entry = self.press()
        st = self.state()
        self.assertEqual(sorted(t["pane_id"] for t in st["targets"]), sorted([a, h]))
        self.assertEqual([t["pane_id"] for t in st["failed"]], [b])
        self.assertIn("FAILED 1", entry["message"])
        self.assertIn("WAITING on ", entry["message"])
        self.assertIn("(its prompt box has a half-written draft in it)", entry["message"])
        self.assertEqual(AP.held_reason("held for @x (s:1.0, pane %1): no prompt box on screen (a dialog "
                                        "or menu may be up). It will be delivered once the box has been "
                                        "empty for 3s (1 message waiting)."),
                         "no prompt box on screen (a dialog or menu may be up)")
        self.assertEqual(AP.held_reason(""), "its prompt box is not free: look at its tab")
        self.assertEqual(self.paused_opt(), "2")

    def test_channel_down_is_named_in_the_message(self):
        """tmux-mcp's "(channel down: pasted instead; …)" on a reply: the
        pause still counts as sent, and the message names that agent."""
        a = self.window("running")
        b = self.window("running")
        self.stub.reply = {b: "chandown"}
        entry = self.press()
        st = self.state()
        self.assertEqual(sorted(t["pane_id"] for t in st["targets"]), sorted([a, b]))
        label = next(t["label"] for t in st["targets"] if t["pane_id"] == b)
        self.assertIn(" · channel down: %s" % AP.short(label), entry["message"])
        self.assertEqual(entry["message"].count("channel down"), 1)
        self.stub.reply = {}
        self.press()     # resume: no note
        self.assertNotIn("channel down", self.last_log()["message"])

    def test_lost_channel_pause_is_resent_or_unconfirmed_never_plain_sent(self):
        """2026-12-09 17:53: a PAUSE went "via channel" into a deaf channel
        and was logged sent. tmux-mcp now checks the Claude took it: one it
        never took is pasted once ("resent by paste"), still a pause, and
        said so; one it could not check is "unconfirmed", never "sent"."""
        a = self.window("running")
        b = self.window("running")
        self.stub.reply = {a: "resent", b: "unconfirmed"}
        entry = self.press()
        st = self.state()
        self.assertEqual(sorted(t["pane_id"] for t in st["targets"]), sorted([a, b]))
        res = {t["pane_id"]: t["result"] for t in entry["targets"]}
        self.assertEqual(res, {a: "sent", b: "unknown"})
        la = next(t["label"] for t in st["targets"] if t["pane_id"] == a)
        self.assertIn(" · channel dead, resent by paste: %s" % AP.short(la), entry["message"])
        self.assertNotIn("channel down:", entry["message"])   # said once, as resent
        self.assertIn("1 unconfirmed", entry["message"])
        # One message_agent call per agent: tmux-mcp did the resend, not us.
        self.assertEqual(sorted(c["pane"] for c in self.stub.calls), sorted([a, b]))

    def test_all_failed_writes_no_state(self):
        a = self.window("running")
        b = self.window("running")
        self.stub.reply = {a: "refuse", b: "error"}
        entry = self.press()
        self.assertIsNone(self.state())
        self.assertIn("pause failed", entry["message"])
        self.assertEqual(self.paused_opt(), "")

    def test_json_responses_work_too(self):
        self.stub.sse = False
        a = self.window("running")
        self.press()
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [a])

    def test_unreachable_server_fails_clearly(self):
        self.window("running")
        self.env["TMUX_MCP_URL"] = "http://127.0.0.1:9/mcp"
        entry = self.press()
        self.assertIn("launchctl kickstart -k", entry["message"])
        self.assertIsNone(self.state())

    def test_bad_token_fails_clearly(self):
        self.window("running")
        (self.dir / "token").write_text("wrong\n")
        entry = self.press()
        self.assertIn("rejected the token", entry["message"])
        self.assertNotIn("wrong", entry["message"])
        self.assertIsNone(self.state())

    def test_resume_with_server_down_keeps_the_saved_set(self):
        self.window("running")
        self.press()
        self.env["TMUX_MCP_URL"] = "http://127.0.0.1:9/mcp"
        entry = self.press()
        self.assertIn("still paused", entry["message"])
        self.assertIsNotNone(self.state())
        self.assertEqual(self.paused_opt(), "1")

    # -- lock, status, dry-run --------------------------------------------
    def test_second_press_while_busy_sends_nothing(self):
        self.window("running")
        with open(self.dir / "state" / "lock", "a") as f:
            fcntl.flock(f.fileno(), fcntl.LOCK_EX)
            entry = self.press()
        self.assertEqual(entry["mode"], "busy")
        self.assertEqual(self.stub.methods, [])
        self.assertIsNone(self.state())

    def test_dismiss_turns_off_the_glow_and_keeps_the_pause(self):
        a = self.window("running")
        r = self.run_script("dismiss", "")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertIsNone(self.state())                    # nothing paused: a no-op
        self.press()
        self.run_script("dismiss", "")
        st = self.state()
        self.assertTrue(st["glow_dismissed_at"])
        self.assertEqual([t["pane_id"] for t in st["targets"]], [a])
        self.assertEqual(self.paused_opt(), "1")
        self.assertTrue(self.t("display", "-p", "-t", a, "#{@agent_paused}").strip())
        self.press()                                       # and prefix P still resumes it
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertIsNone(self.state())

    def wopt(self, pane, name):
        return self.t("display", "-p", "-t", pane, "#{%s}" % name).strip()

    # -- scheduled runs held by the pause (agent-gate.sh's held/) ----------
    def hold(self, sid, prompt="Daily sync", at=1798295880, n=1):
        d = self.dir / "state" / "held"
        d.mkdir(exist_ok=True)
        (d / ("%d.%d.held" % (at, n))).write_text("%d %%99\n%s\n" % (
            at, json.dumps({"session_id": sid, "prompt": prompt, "source": "schedule_wakeup"})))

    def held(self, want=None):
        """held/'s files; want: once they are that (the release is a process
        of its own), or whatever is there after 10 s."""
        d, end = self.dir / "state" / "held", time.time() + 10
        while True:
            now = sorted(p.name for p in d.iterdir())
            if want is None or now == want or time.time() > end:
                return now
            time.sleep(0.05)

    def test_a_resume_hands_over_held_runs_once_each(self):
        self.env["AGENT_PAUSE_GONE_WAIT"] = "0.1"
        a = self.window("running")
        idle = self.window("idle")
        self.press()
        self.hold("sid-2", n=1)
        self.hold("sid-2", at=1798299480, n=2)           # the same one an hour later
        self.hold("sid-2", "Weekly", n=3)
        self.hold("sid-gone", n=4)
        self.press()
        self.assertEqual(self.held([]), [])
        to_idle = sorted(c["message"] for c in self.stub.calls if c["pane"] == idle)
        self.assertEqual(len(to_idle), 2, to_idle)
        self.assertIn("fired 2 times", to_idle[0])
        self.assertTrue(to_idle[0].endswith("\n\nDaily sync"))
        self.assertTrue(to_idle[1].endswith("\n\nWeekly"))
        self.assertEqual(len([c for c in self.stub.calls if c["pane"] == a]), 2)   # PAUSE, RESUME

    def test_a_void_hands_over_held_runs_too(self):
        self.window("running")
        idle = self.window("idle")
        self.press()
        self.hold("sid-2")
        self.run_script("void", "")
        self.assertEqual(self.held([]), [])
        self.assertEqual([c["pane"] for c in self.stub.calls][-1:], [idle])

    def test_a_partial_resume_ends_the_hold_and_a_failed_one_does_not(self):
        a = self.window("running")
        self.window("idle")
        self.press()
        self.hold("sid-2")
        url, self.env["TMUX_MCP_URL"] = self.env["TMUX_MCP_URL"], "http://127.0.0.1:9/mcp"
        self.press()                                      # nothing went out
        self.assertTrue((self.dir / "state" / "holding").exists())
        self.assertEqual(self.held(), ["1798295880.1.held"])
        self.env["TMUX_MCP_URL"] = url
        self.stub.reply[a] = "refuse"
        self.press()
        self.assertTrue(self.state())                     # a stays saved
        self.assertFalse((self.dir / "state" / "holding").exists())
        self.assertEqual(self.held([]), [])

    def test_a_held_run_not_delivered_is_kept_for_release_held(self):
        self.window("running")
        idle = self.window("idle")
        self.press()
        self.hold("sid-2")
        self.assertIn("still paused", self.run_script("release-held").stdout)
        (self.dir / "state" / "holding").unlink()
        self.stub.reply[idle] = "refuse"
        self.assertIn("not delivered", self.run_script("release-held").stdout)
        self.assertEqual(self.held(), ["1798295880.1.held"])
        # A release that died mid-delivery leaves a claim: the next takes it up.
        d = self.dir / "state" / "held"
        (d / "1798295880.1.held").rename(d / "1798295880.1.taken")
        del self.stub.reply[idle]
        self.assertIn("started 1 scheduled run", self.run_script("release-held").stdout)
        self.assertEqual(self.held(), [])

    def test_a_session_still_coming_up_gets_its_held_run(self):
        idle = self.window("idle", agent=False)
        self.hold("sid-late")
        t = threading.Timer(1.0, self.record, [idle, "sid-late"])
        t.start()
        self.addCleanup(t.cancel)
        self.assertIn("started 1 scheduled run", self.run_script("release-held").stdout)
        self.assertEqual(self.stub.panes(), [idle])

    def test_a_second_release_waits_for_the_first(self):
        # The first read held/ already: what came in since is the second's.
        self.window("idle")
        self.hold("sid-1", "one", n=1)
        self.stub.on_call = lambda args: args["message"].endswith("one") and time.sleep(1.5)
        ps = []
        for n in (1, 2):
            ps.append(subprocess.Popen([sys.executable, str(SCRIPT), "release-held", "--toast", ""], env=self.env))
            time.sleep(0.8)
            if n == 1:
                self.hold("sid-1", "two", n=2)
        for p in ps:
            p.wait(20)
        self.assertEqual(self.held(), [])
        self.assertEqual([c["message"][-3:] for c in self.stub.calls], ["one", "two"])

    # -- a pause with nobody working ----------------------------------------
    def alone(self):
        f = self.dir / "state" / "holding"
        return f.read_text() if f.exists() else None

    def tick(self, idle, **times):
        """hold-tick with the last key or click `idle` s ago and kern.<x>time
        at now + times[x]. -> what `holding` has after it."""
        now = time.time()
        self.env.update(AGENT_PAUSE_IDLE=str(idle),
                        AGENT_PAUSE_TIMES=" ".join("kern.%stime=%f" % (k, now + v) for k, v in times.items()) or "x=0")
        self.assertEqual(self.run_script("hold-tick").returncode, 0)
        return self.alone()

    def pressed(self, ago):
        self.press()
        (self.dir / "state" / "holding").write_text("%d\n" % (time.time() - ago))

    def test_nobody_working_still_holds_and_a_second_press_undoes_it(self):
        self.window("idle")
        self.assertIn("wait until you're back", self.press()["message"])
        self.assertAlmostEqual(int(self.alone()), time.time(), delta=5)
        self.assertIsNone(self.state())                    # no empty set
        self.assertIn("held since", self.run_script("status").stdout)
        self.assertIn("on again", self.press()["message"])
        self.assertIsNone(self.alone())
        self.assertEqual(self.stub.methods, [])

    def test_a_pause_of_agents_takes_over_such_a_hold(self):
        self.press()
        self.window("running")
        self.press()
        self.assertEqual(len(self.state()["targets"]), 1)
        self.assertEqual(self.alone(), "")                 # held with the set now
        self.assertEqual(self.tick(0, wake=60), "")        # not the tick's to end
        self.press()
        self.assertIsNone(self.alone())

    def test_such_a_hold_ends_when_mack_is_back(self):
        self.pressed(300)
        self.assertTrue(self.tick(0))                      # still typing: about to shut the lid
        self.assertTrue(self.tick(200, sleep=-250, wake=-100))    # a wake, nobody at the keys
        self.assertTrue(self.tick(5, sleep=-1, wake=-100))        # asleep again
        self.assertTrue(self.tick(100, boot=-100))                # restarted, nobody there
        self.t("set", "-g", "@space_restore_pending", str(int(time.time())))
        self.assertTrue(self.tick(5, boot=-100))                  # its tabs are not back yet
        self.t("set", "-g", "@space_restore_pending", "done")
        self.assertIsNone(self.tick(5, sleep=-250, wake=-100))    # he used it since the wake
        self.pressed(3600)
        self.assertTrue(self.tick(3100))                   # never slept, last used just after the press
        self.assertIsNone(self.tick(5))                    # and now again

    def test_the_tick_hands_held_runs_back(self):
        self.window("idle")
        self.pressed(300)
        self.hold("sid-1", "Daily sync")
        self.assertIsNone(self.tick(5, sleep=-250, wake=-100))
        end = time.time() + 15
        while self.held() and time.time() < end:
            time.sleep(0.1)
        self.assertEqual(self.held(), [])
        self.assertEqual([c["message"][-10:] for c in self.stub.calls], ["Daily sync"])

    def test_a_new_pause_stops_the_release(self):
        self.window("idle")
        for n in (1, 2, 3):
            self.hold("sid-1", "job %d" % n, n=n)
        st = self.dir / "state"

        def pause_again(_):
            (st / "paused.json").write_text("{}")
            (st / "holding").touch()
        self.stub.on_call = pause_again
        self.run_script("release-held")
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(self.held(), ["1798295880.2.held", "1798295880.3.held"])

    def test_void_forgets_the_pause_and_messages_nobody(self):
        # Mack, 2026-10-28: a void cancels the RESUME, not the pause. The
        # agents stay paused (flag and state untouched) and each flag is
        # marked an orphan, @agent_pause_voided.
        a = self.window("running")
        b = self.window("running")
        self.press()
        flags = (self.wopt(a, "@agent_paused"), self.wopt(b, "@agent_paused"))
        self.assertTrue(all(flags))
        self.t("set", "-w", "-t", a, "@agent_state", "paused")   # the hook's Stop
        self.t("set", "-w", "-t", b, "@agent_state", "running")  # b never stopped
        calls = len(self.stub.calls)
        before = int(time.time())
        r = self.run_script("void", "")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertIn("pause voided: 2 agents stay paused, won't be resumed", self.last_log()["message"])
        self.assertEqual(len(self.stub.calls), calls)     # no RESUME, no MCP at all
        self.assertIsNone(self.state())
        self.assertEqual(self.paused_opt(), "")
        self.assertEqual((self.wopt(a, "@agent_paused"), self.wopt(b, "@agent_paused")), flags)
        self.assertEqual(self.wopt(a, "@agent_state"), "paused")
        self.assertEqual(self.wopt(b, "@agent_state"), "running")   # its Stop will end paused
        for p in (a, b):
            self.assertGreaterEqual(int(self.wopt(p, "@agent_pause_voided")), before)
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertTrue(last["voided_at"])
        self.assertEqual(last["still_paused"], 2)
        self.assertEqual(self.last_log()["still_paused"], 2)

    def test_the_press_after_a_void_is_a_fresh_pause_never_a_resume(self):
        a = self.window("running")
        b = self.window("running")
        self.press()
        for p in (a, b):
            self.t("set", "-w", "-t", p, "@agent_state", "paused")
        self.run_script("void", "")
        c = self.window("running")
        self.window("idle")
        self.press()                                       # pauses c alone
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), sorted([a, b, c]))   # 2 from the first press
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [c])
        for p in (a, b):                                   # still paused, still orphans
            self.assertEqual(self.wopt(p, "@agent_state"), "paused")
            self.assertTrue(self.wopt(p, "@agent_paused"))
            self.assertTrue(self.wopt(p, "@agent_pause_voided"))
        self.assertEqual(self.wopt(c, "@agent_pause_voided"), "")
        self.press()                                       # resumes c, never a or b
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [c])
        self.assertTrue(self.wopt(a, "@agent_paused"))

    def test_a_voided_agent_that_works_again_is_paused_and_resumed_afresh(self):
        # A voided window back at work (b never stopped) is a target of the
        # next press like any other: its flag becomes that press's (the
        # orphan mark goes), and that set's RESUME clears it.
        a = self.window("running")
        self.press()
        self.run_script("void", "")
        self.assertTrue(self.wopt(a, "@agent_pause_voided"))
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a, a])
        self.assertTrue(self.wopt(a, "@agent_paused"))
        self.assertEqual(self.wopt(a, "@agent_pause_voided"), "")
        self.run_script("void", "")                        # voided again, then...
        self.assertTrue(self.wopt(a, "@agent_pause_voided"))
        self.press()                                       # ...paused afresh, then resumed
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertEqual((self.wopt(a, "@agent_paused"), self.wopt(a, "@agent_pause_voided")), ("", ""))

    def test_a_voided_agent_a_fresh_pause_misses_stays_paused(self):
        # Voided while its workflow is still out: working, so the next press
        # targets it. A PAUSE it does not take must not un-pause it.
        a = self.window("running")
        self.press()
        self.t("set", "-w", "-t", a, "@agent_state", "paused")
        self.t("set", "-w", "-t", a, "@agent_workflow", "1")
        self.run_script("void", "")
        self.t("set", "-w", "-t", a, "@agent_paused", "100")   # an old stamp the press overwrites
        b = self.window("running")
        self.stub.reply = {a: "refuse"}
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), sorted([a, a, b]))
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [b])
        self.assertNotIn("orphan_flag", json.dumps(self.state()))
        self.assertEqual(self.wopt(a, "@agent_paused"), "100")   # its own stamp, back
        self.assertEqual(self.wopt(a, "@agent_state"), "paused")
        self.assertTrue(self.wopt(a, "@agent_pause_voided"))
        self.assertEqual(self.wopt(b, "@agent_pause_voided"), "")

    def test_the_orphan_put_back_posts_the_state_notice_after_it(self):
        # agent-status publishes from @agent_paused: the put-back flag must be
        # followed by a STATE NOTICE (mark_paused's came before it, and
        # mark_paused([]) posts none). A fake notifyutil records the flag
        # each notice saw; the name comes from $AGENT_STATE_NOTICE.
        a = self.window("running")
        self.press()
        self.t("set", "-w", "-t", a, "@agent_state", "paused")
        self.t("set", "-w", "-t", a, "@agent_workflow", "1")
        self.run_script("void", "")
        self.t("set", "-w", "-t", a, "@agent_paused", "100")
        b = self.window("running")
        fake = self.dir / "fakebin"
        fake.mkdir()
        log = self.dir / "notices"
        (fake / "notifyutil").write_text('#!/bin/sh\necho "$* $(%s -S %s show -wqv -t %s @agent_paused)" >> %s\n'
                                         % (TMUX, self.sock, a, log))
        (fake / "notifyutil").chmod(0o755)
        self.env["PATH"] = "%s:%s" % (fake, self.env.get("PATH", ""))
        self.env["AGENT_STATE_NOTICE"] = "com.example.test.ap-notice"
        self.stub.reply = {a: "refuse"}
        self.press()
        self.assertEqual(self.wopt(a, "@agent_paused"), "100")
        seen = log.read_text().splitlines()
        self.assertTrue(seen, "no notice")
        self.assertTrue(all(l.startswith("-p com.example.test.ap-notice") for l in seen), seen)
        self.assertEqual(seen[-1], "-p com.example.test.ap-notice 100")   # the last one saw the put-back
        # Empty name: nothing posted.
        log.unlink()
        self.env["AGENT_STATE_NOTICE"] = ""
        self.run_script("void", "")
        self.assertFalse(log.exists())

    def test_a_press_posts_the_state_notice_at_its_start_and_as_results_land(self):
        # The sidebar reads progress.json on the notice: a fake notifyutil
        # records how many targets were still "sending" at each one.
        for _ in range(3):
            self.window("running")
        fake = self.dir / "fakebin"
        fake.mkdir()
        log = self.dir / "notices"
        (fake / "notifyutil").write_text("#!/bin/sh\nset -- $(cat %s/state/progress.json | tr ',{}' '\\n' | "
                                         "grep -c '\"result\": *\"sending\"')\necho $1 >> %s\n" % (self.dir, log))
        (fake / "notifyutil").chmod(0o755)
        self.env["PATH"] = "%s:%s" % (fake, self.env.get("PATH", ""))
        self.env["AGENT_STATE_NOTICE"] = "com.example.test.ap-notice"
        self.press()
        seen = [int(n) for n in log.read_text().split()]
        self.assertEqual(seen[0], 3, seen)     # the press itself, before any delivery
        self.assertEqual(seen[-1], 0, seen)    # and the outcome
        self.assertEqual(seen, sorted(seen, reverse=True))

    def limit_mark_on_call(self, pane, e):
        """The stub marks `pane` rate-limited (the indicator's limit_mark) as
        the PAUSE to it arrives, i.e. during the delivery."""
        def on_call(args):
            if args["pane"] == pane:
                for opt, val in (("@agent_paused", e), ("@agent_limit", "%s five_hour %s" % (int(e) + 3600, e)),
                                 ("@agent_state", "paused")):
                    self.t("set", "-w", "-t", pane, opt, val)
                self.t("set", "-uw", "-t", pane, "@agent_pause_voided")
        self.stub.on_call = on_call

    def test_a_miss_limited_during_the_delivery_keeps_the_limits_flag(self):
        # Both kinds of miss: a voided set's agent (whose old stamp would go
        # back) and a plain one (whose flag would be cleared).
        a = self.window("running")
        self.press()
        self.t("set", "-w", "-t", a, "@agent_workflow", "1")
        self.run_script("void", "")
        self.t("set", "-w", "-t", a, "@agent_paused", "100")
        self.limit_mark_on_call(a, "555")
        self.stub.reply = {a: "refuse"}
        self.press()
        self.assertEqual(self.wopt(a, "@agent_paused"), "555")
        self.assertEqual(self.wopt(a, "@agent_pause_voided"), "")
        self.assertEqual(self.wopt(a, "@agent_state"), "paused")
        b = self.window("running")
        self.limit_mark_on_call(b, "777")
        self.stub.reply = {b: "refuse"}
        self.press()
        self.assertEqual(self.wopt(b, "@agent_paused"), "777")
        self.assertEqual(self.wopt(b, "@agent_state"), "paused")
        # Control: an unlimited plain miss is still cleared.
        c = self.window("running")
        self.stub.on_call = None
        self.stub.reply = {c: "refuse"}
        self.press()
        self.assertEqual(self.wopt(c, "@agent_paused"), "")

    def test_void_clears_an_old_pane_that_now_runs_another_session(self):
        # Gone, as the resume calls it: the old pane runs another agent now
        # (a /clear the hook missed, another /resume). That conversation is
        # not the paused one: its flag goes, never marked an orphan.
        a = self.window("running")
        b = self.window("running")
        self.press()
        for p in (a, b):
            self.t("set", "-w", "-t", p, "@agent_state", "paused")
        self.record(a, "sid-someone-else")
        self.run_script("void", "")
        self.assertEqual((self.wopt(a, "@agent_paused"), self.wopt(a, "@agent_pause_voided")), ("", ""))
        self.assertEqual(self.wopt(a, "@agent_state"), "idle")
        self.assertTrue(self.wopt(b, "@agent_paused"))              # b is still the paused one
        self.assertTrue(self.wopt(b, "@agent_pause_voided"))
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertEqual(last["still_paused"], 1)
        self.assertIn("1 agent stays paused", self.last_log()["message"])

    def test_mark_paused_drops_the_orphan_mark_both_ways(self):
        a = self.window("paused")
        b = self.window("idle")
        for p in (a, b):
            self.t("set", "-w", "-t", p, "@agent_paused", "7")
            self.t("set", "-w", "-t", p, "@agent_pause_voided", "8")
        env = {k: v for k, v in self.env.items()}
        with unittest.mock.patch.dict(os.environ, env, clear=True):
            AP.mark_paused([a], False)
            AP.mark_paused([b], True, repause=True)
        self.assertEqual((self.wopt(a, "@agent_paused"), self.wopt(a, "@agent_pause_voided")), ("", ""))
        self.assertEqual(self.wopt(a, "@agent_state"), "idle")
        self.assertTrue(self.wopt(b, "@agent_paused") not in ("", "7"))
        self.assertEqual(self.wopt(b, "@agent_pause_voided"), "")
        self.assertEqual(self.wopt(b, "@agent_state"), "paused")

    def test_void_of_a_gone_record_still_marks_its_flagged_window(self):
        # The agent's record is gone (locate finds nothing) but its old pane
        # still carries the flag: that window is still paused, so it is the
        # one marked.
        a = self.window("running")
        self.press()
        for f in (self.dir / "rec").iterdir():
            f.unlink()
        self.run_script("void", "")
        self.assertTrue(self.wopt(a, "@agent_paused"))
        self.assertTrue(self.wopt(a, "@agent_pause_voided"))

    def test_pause_is_urgent_resume_is_not(self):
        """The PAUSE overrides tmux-mcp's draft hold (urgent); the RESUME
        waits for a clear box like any other message."""
        a = self.window("running")
        self.press()
        self.press()
        urgent = {c["message"]: c.get("urgent") for c in self.stub.calls if c["pane"] == a}
        self.assertIs(urgent[AP.PAUSE_MSG], True)
        self.assertIsNone(urgent[AP.RESUME_MSG])

    def test_resume_only_never_pauses(self):
        a = self.window("running")
        r = self.run_script("resume", "")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertIn("nothing to resume", self.last_log()["message"])
        self.assertEqual(self.stub.methods, [])
        self.assertIsNone(self.state())
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        r = self.run_script("resume", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertIsNone(self.state())

    def test_dry_run_and_status_send_nothing(self):
        a = self.window("running")
        self.window("idle")
        r = self.run_script("dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("would pause 1:", r.stdout)
        self.assertIn(a, r.stdout)
        self.assertIn("skipped, not working (1):", r.stdout)
        self.assertEqual(self.run_script("status").stdout.strip(), "not paused")
        self.assertEqual(self.stub.methods, [])
        self.assertFalse((self.dir / "state" / "paused.json").exists())
        self.press()
        r = self.run_script("dry-run")
        self.assertIn("mode: RESUME", r.stdout)
        self.assertIn("-> " + a, r.stdout)
        self.assertIn("paused since", self.run_script("status").stdout)
        self.assertEqual(len(self.stub.calls), 1)       # only the press sent anything

    # -- external subagents (docs "External subagents") -------------------
    def family(self, parent_state, held):
        """A parent with a running child, an asking child and a finished
        one -> (parent pane, parent window id, running child, asking child)."""
        parent = self.window(parent_state, workflow="1")
        pwin = self.wid(parent)
        if held:   # its Stop was held for the children: running, the turn closed
            self.t("set", "-w", "-t", parent, "@agent_turn_start", "100")
            self.t("set", "-w", "-t", parent, "@agent_turn_end", "200 - quiet")
        run = self.window("running")
        ask = self.window("needs-input")
        fin = self.window("idle")
        for k in (run, ask, fin):
            self.t("set", "-w", "-t", k, "@agent_child", pwin)
        return parent, pwin, run, ask

    def flag(self, pane):
        return self.t("display", "-p", "-t", pane, "#{@agent_paused}")

    def sent(self, pane):
        """The texts tmux-mcp was asked to send to pane, in order."""
        return [c["message"] for c in self.stub.calls if c["pane"] == pane]

    def test_a_parent_is_told_and_its_children_are_its_to_stop(self):
        parent, pwin, run, ask = self.family("running", held=True)
        r = self.run_script("dry-run")
        self.assertIn("would pause 1:", r.stdout)
        self.assertIn("stopped by their parents (1):", r.stdout)
        self.press()
        # One agent: the parent. The child is in no count, but it is flagged
        # (its turn must end paused, or its finish would wake the parent).
        self.assertEqual([c["pane"] for c in self.stub.calls], [parent])
        text = self.sent(parent)[0]
        self.assertTrue(text.startswith(AP.PAUSE_MSG))
        self.assertIn("stop-kids %s" % pwin, text)
        st = self.state()
        self.assertEqual([t["pane_id"] for t in st["targets"]], [parent])
        self.assertEqual([(k["pane_id"], k["parent"], k["root"]) for k in st["kids"]], [(run, pwin, pwin)])
        self.assertEqual([t["pane_id"] for t in json.loads((self.dir / "state" / "progress.json").read_text())["targets"]],
                         [parent])
        self.assertTrue(self.flag(parent) and self.flag(run))
        self.assertEqual(self.flag(ask), "")
        self.assertEqual(self.t("show", "-gqv", "@agents_paused"), "1")
        # The parent has not stopped while the child works.
        self.assertEqual(has_stopped(self, parent), False)

        # The parent runs the command it was given: the child gets the PAUSE, urgent.
        r = self.run_script("stop-kids", pwin)
        self.assertEqual((r.returncode, len(r.stdout.splitlines())), (0, 1), r.stdout + r.stderr)
        self.assertEqual(self.sent(run), [AP.PAUSE_MSG])
        self.assertTrue([c for c in self.stub.calls if c["pane"] == run][0]["urgent"])
        self.assertEqual(self.sent(ask), [])
        self.t("set", "-w", "-t", run, "@agent_state", "paused")
        self.assertEqual(has_stopped(self, parent), True)
        # Again: nobody is left to stop.
        self.assertIn("none of your subagents", self.run_script("stop-kids", pwin).stdout)
        self.assertEqual(len(self.sent(run)), 1)

        # The RESUME reaches both, counts one.
        self.press()
        self.assertEqual(self.sent(parent)[1:], [AP.RESUME_MSG + AP.RESUME_KIDS_MSG])
        self.assertEqual(self.sent(run)[1:], [AP.RESUME_MSG])
        self.assertIsNone(self.state())
        self.assertEqual((self.flag(parent), self.flag(run)), ("", ""))
        last = self.last_log()
        self.assertIn("resumed 1 agent:", last["message"])

    def test_each_level_of_a_family_stops_the_next(self):
        top, mid, low = self.window("idle"), self.window("idle"), self.window("running")
        win = {p: self.wid(p) for p in (top, mid, low)}
        self.t("set", "-w", "-t", mid, "@agent_child", win[top])
        self.t("set", "-w", "-t", low, "@agent_child", win[mid])
        self.press()
        self.assertEqual([c["pane"] for c in self.stub.calls], [top])
        self.assertEqual({k["pane_id"]: k["root"] for k in self.state()["kids"]}, {mid: win[top], low: win[top]})
        self.run_script("stop-kids", win[top])
        self.assertEqual(len(self.stub.calls), 2)
        self.assertIn("stop-kids %s" % win[mid], self.sent(mid)[0])
        self.run_script("stop-kids", win[mid])
        self.assertEqual(self.sent(low), [AP.PAUSE_MSG])

    def test_a_parent_the_pause_misses_leaves_its_children_untouched(self):
        parent, pwin, run, _ = self.family("running", held=True)
        self.stub.reply[parent] = "refuse"
        self.press()
        self.assertIsNone(self.state())
        self.assertEqual((self.flag(parent), self.flag(run)), ("", ""))
        self.assertIn("this pause is over", self.run_script("stop-kids", pwin).stdout)
        self.assertEqual(self.sent(run), [])

    def test_a_child_whose_parent_shows_a_dialog_is_paused_itself(self):
        parent, _, run, _ = self.family("needs-input", held=False)
        self.press()
        self.assertEqual(self.sent(parent), [])
        self.assertEqual(self.sent(run), [AP.PAUSE_MSG])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [run])

    def test_stop_kids_says_which_child_it_could_not_reach(self):
        _, pwin, run, _ = self.family("running", held=True)
        self.press()
        self.stub.reply[run] = "refuse"
        r = self.run_script("stop-kids", pwin)
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAILED", r.stdout)

    def test_a_child_that_misses_the_resume_is_retried_as_its_own(self):
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        self.stub.reply[run] = "refuse"
        self.press()
        st = self.state()
        self.assertEqual(([t["pane_id"] for t in st["targets"]], st["kids"]), ([run], []))
        self.assertTrue(self.flag(run))
        self.assertEqual(self.flag(parent), "")
        del self.stub.reply[run]
        self.press()
        self.assertIsNone(self.state())
        self.assertEqual(len(self.sent(parent)), 2)     # its PAUSE and its RESUME, no more

    def test_a_child_not_back_yet_is_retried_not_lost(self):
        # Its tab is there but another session answers in it: not closed.
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        st = self.state()
        st["kids"][0]["session_id"] = "not-back-yet"
        (self.dir / "state" / "paused.json").write_text(json.dumps(st))
        self.press()
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [run])
        self.assertNotIn(AP.RESUME_MSG, self.sent(run))

    def test_after_a_tmux_restart_a_missing_child_is_retried(self):
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        st = self.state()
        st["paused_at"] = "2020-01-01T00:00:00-05:00"   # before this server
        (self.dir / "state" / "paused.json").write_text(json.dumps(st))
        self.t("kill-window", "-t", run)
        self.press()
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [run])

    def test_a_child_that_started_after_the_press_is_stopped_and_resumed(self):
        parent, pwin, run, _ = self.family("running", held=True)
        self.press()
        late = self.window("running")
        self.t("set", "-w", "-t", late, "@agent_child", pwin)
        self.run_script("stop-kids", pwin)
        self.assertEqual(self.sent(late), [AP.PAUSE_MSG])
        self.assertTrue(self.flag(late))
        self.assertEqual([(k["pane_id"], k["parent"], k["root"]) for k in self.state()["kids"]],
                         [(run, pwin, pwin), (late, pwin, pwin)])
        self.press()
        self.assertEqual(self.sent(late)[1:], [AP.RESUME_MSG])
        self.assertEqual(self.flag(late), "")
        self.assertIsNone(self.state())

    def test_a_pause_that_ends_while_stop_kids_sends_is_taken_back(self):
        # The resume (or the void) lands between its last look and the PAUSE.
        for end, texts, flagged in (("toggle", [AP.PAUSE_MSG, AP.RESUME_MSG], False), ("void", [AP.PAUSE_MSG], True)):
            with self.subTest(end):
                parent, pwin, run, _ = self.family("running", held=True)
                self.press()
                late = self.window("running")
                self.t("set", "-w", "-t", late, "@agent_child", pwin)

                def over(args):
                    if args["pane"] == late and len(self.sent(late)) == 1:
                        self.stub.on_call = None
                        self.run_script(end, "")
                self.stub.on_call = over
                self.run_script("stop-kids", pwin)
                self.assertEqual((self.sent(late), bool(self.flag(late))), (texts, flagged))
                self.assertEqual(self.sent(run)[-1], texts[-1])
                self.assertIsNone(self.state())
                for p in (parent, run, late):
                    self.t("kill-window", "-t", p)

    def test_a_child_paused_as_it_started_gets_the_resume(self):
        # No session record at the press; a Codex writes its first one later.
        parent, pwin, run, _ = self.family("running", held=True)
        self.press()
        st = self.state()
        st["kids"][0].update(session_id="", pid=None)
        (self.dir / "state" / "paused.json").write_text(json.dumps(st))
        self.run_script("stop-kids", pwin)
        self.press()
        self.assertEqual(self.sent(run), [AP.PAUSE_MSG, AP.RESUME_MSG])
        self.assertIsNone(self.state())

    def test_a_late_grandchild_settled_first_still_belongs_to_the_top(self):
        # Its own parent started after the press too, and is not saved yet.
        (top,), win = self.chain("running")
        self.press()
        mid, low = self.window("running"), self.window("running")
        self.t("set", "-w", "-t", mid, "@agent_child", win[top])
        self.t("set", "-w", "-t", low, "@agent_child", self.wid(mid))
        self.t("set", "-w", "-t", mid, "@agent_paused", "5")     # told, by a stop-kids still sending
        self.run_script("stop-kids", self.wid(mid))
        self.assertEqual([(k["pane_id"], k["root"]) for k in self.state()["kids"]], [(low, win[top])])

    def test_a_late_child_that_refuses_keeps_its_voided_flag(self):
        parent, pwin, run, _ = self.family("running", held=True)
        self.press()
        late = self.window("running")
        for opt, v in (("@agent_child", pwin), ("@agent_paused", "5"), ("@agent_pause_voided", "6")):
            self.t("set", "-w", "-t", late, opt, v)
        self.stub.reply[late] = "refuse"
        self.run_script("stop-kids", pwin)
        self.assertEqual(self.flag(late), "5")
        self.assertTrue(self.t("display", "-p", "-t", late, "#{@agent_pause_voided}"))
        self.assertEqual([k["pane_id"] for k in self.state()["kids"]], [run])

    def test_a_void_before_stop_kids_still_stops_the_children(self):
        parent, pwin, run, _ = self.family("running", held=True)
        self.press()
        self.run_script("void")
        self.run_script("stop-kids", pwin)
        self.assertEqual(self.sent(run), [AP.PAUSE_MSG])
        self.assertTrue(self.t("display", "-p", "-t", run, "#{@agent_pause_voided}"))

    def test_stop_kids_after_the_resume_sends_nothing(self):
        _, pwin, run, _ = self.family("running", held=True)
        self.press()
        self.press()
        n = len(self.stub.calls)
        self.assertIn("this pause is over", self.run_script("stop-kids", pwin).stdout)
        self.assertEqual(len(self.stub.calls), n)

    def test_a_resume_that_reaches_only_a_child_says_so(self):
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        self.t("kill-window", "-t", parent)
        self.press()
        self.assertEqual(self.sent(run), [AP.RESUME_MSG])
        last = self.last_log()
        self.assertIn("resumed 1 agent:", last["message"])

    def plan_after(self, change):
        """(targets, kids) as the PAUSE goes out, after `change` happened
        under the box."""
        with unittest.mock.patch.dict(os.environ, self.env, clear=True):
            box = AP.plan_pause()
            change()
            plan = AP.plan_pause([t["window_id"] for t in box.targets + box.unidentified])
        return [t["pane_id"] for t in plan.targets], [k["pane_id"] for k in plan.kids]

    def test_a_dialog_under_the_box_moves_the_pause_to_the_child(self):
        parent, _, run, _ = self.family("running", held=True)
        self.assertEqual(self.plan_after(lambda: self.t("set", "-w", "-t", parent, "@agent_state", "needs-input")),
                         ([run], []))

    def test_a_dialog_answered_under_the_box_keeps_the_child_in(self):
        parent, _, run, _ = self.family("needs-input", held=False)
        self.assertEqual(self.plan_after(lambda: self.t("set", "-w", "-t", parent, "@agent_state", "running")),
                         ([run], []))

    def test_an_agent_that_starts_under_the_box_is_not_paused(self):
        a, b = self.window("running"), self.window("idle")
        self.assertEqual(self.plan_after(lambda: self.t("set", "-w", "-t", b, "@agent_state", "running")), ([a], []))

    def chain(self, *states):
        """A family, each the next one's parent -> their panes, {pane: window id}."""
        panes = [self.window(s) for s in states]
        win = {p: self.wid(p) for p in panes}
        for up, down in zip(panes, panes[1:]):
            self.t("set", "-w", "-t", down, "@agent_child", win[up])
        return panes, win

    def test_a_dialog_in_the_middle_under_the_box_makes_the_grandchild_a_target(self):
        (top, mid, low), _ = self.chain("running", "idle", "running")
        self.assertEqual(self.plan_after(lambda: self.t("set", "-w", "-t", mid, "@agent_state", "needs-input")),
                         ([top, low], []))

    def test_a_dialog_in_the_middle_after_the_press_is_passed_over(self):
        (top, mid, low), win = self.chain("running", "idle", "running")
        self.press()
        self.t("set", "-w", "-t", mid, "@agent_state", "needs-input")
        self.run_script("stop-kids", win[top])
        self.assertEqual((self.sent(mid), self.sent(low)), ([], [AP.PAUSE_MSG]))

    def test_a_grandchild_the_key_told_gets_no_second_pause(self):
        (top, mid, low), win = self.chain("running", "needs-input", "running")
        self.press()
        self.assertEqual([c["pane"] for c in self.stub.calls], [top, low])
        self.assertIn("none of your subagents", self.run_script("stop-kids", win[top]).stdout)
        self.assertEqual(len(self.sent(low)), 1)

    def test_not_safe_while_a_child_works_under_a_parent_with_a_dialog(self):
        # The dialog came right after the PAUSE: the parent stops nobody now.
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        self.t("set", "-w", "-t", parent, "@agent_state", "needs-input")
        self.assertFalse(has_stopped(self, parent))
        self.t("set", "-w", "-t", run, "@agent_state", "paused")
        self.assertTrue(has_stopped(self, parent))

    def test_the_child_of_a_parent_with_no_pane_is_in_the_box(self):
        parent = self.window("running", agent=False)
        run = self.window("running")
        self.t("set", "-w", "-t", run, "@agent_child", self.wid(parent))
        with unittest.mock.patch.dict(os.environ, self.env, clear=True):
            box = AP.plan_pause()
        self.assertEqual(([t["pane_id"] for t in box.targets], box.kids, len(box.unidentified)), ([run], [], 1))

    def test_a_child_its_parent_closed_is_not_waited_for(self):
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        self.t("kill-window", "-t", run)
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG + AP.RESUME_KIDS_MSG) + self.stub.panes(AP.RESUME_MSG), [parent])
        self.assertIsNone(self.state())

    def test_a_void_keeps_the_children_paused_and_uncounted(self):
        parent, _, run, _ = self.family("running", held=True)
        self.press()
        self.run_script("void")
        for p in (parent, run):
            self.assertTrue(self.flag(p))
            self.assertTrue(self.t("display", "-p", "-t", p, "#{@agent_pause_voided}"))
        last = self.last_log()
        self.assertIn("1 agent stays paused", last["message"])


def has_stopped(case, pane):
    """agent-status's stopped_for_pause for pane, on the test's server."""
    r = subprocess.run([AGENT_STATUS, "check", pane, "stopped_for_pause"], env=case.env, capture_output=True,
                       text=True, timeout=30)
    assert r.returncode in (0, 1), r.stderr
    return r.returncode == 0


@unittest.skipUnless(TMUX, "tmux not installed")
class Popup(Harness):
    """The real popup, end to end, on the PRIVATE server only: one client
    attached from a pty this process opens (display-popup needs a client),
    keys typed into that pty. The toggle launches the popup and returns once
    delivery is done; the popup lives on in its own session, so "is it still
    up" is a pgrep for its press id (unique per press)."""

    def setUp(self):
        super().setUp()
        self.env["AGENT_PAUSE_POPUP"] = "on"   # opt-in; these tests are about it
        self.out = bytearray()
        self.child = None
        self.addCleanup(self.detach)
        pid, fd = pty.fork()
        if pid == 0:
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 140, 0, 0))
                os.execvpe(TMUX, [TMUX, "attach", "-t", "main"], self.env)
            finally:
                os._exit(127)
        self.child, self.fd = pid, fd

        def drain():
            while True:
                try:
                    b = os.read(fd, 65536)
                except OSError:
                    return
                if not b:
                    return
                self.out.extend(b)
        threading.Thread(target=drain, daemon=True).start()
        self.client = self.wait_for(lambda: self.t("list-clients", "-F", "#{client_name}"), "client attach")
        self.press_proc = None

    def detach(self):
        if self.press_proc and self.press_proc.poll() is None:
            self.press_proc.kill()
            self.press_proc.wait()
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

    def wait_for(self, fn, what, timeout=10):
        deadline = time.time() + timeout
        while time.time() < deadline:
            v = fn()
            if v:
                return v
            time.sleep(0.1)
        log = self.dir / "state" / "log"
        self.fail("timed out waiting for %s\nlog: %s" % (what, log.read_text()[-3000:] if log.exists() else "-"))

    def progress(self):
        p = self.dir / "state" / "progress.json"
        try:
            return json.loads(p.read_text())
        except (OSError, ValueError):
            return {}

    def press_with_popup(self):
        self.out.clear()
        before = self.progress().get("press")
        self.press_proc = subprocess.Popen([sys.executable, str(SCRIPT), "toggle", self.client],
                                           env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.press_id = self.wait_for(
            lambda: self.progress().get("press") not in (None, before) and self.progress()["press"],
            "this press's progress.json")

    def popup_alive(self):
        return subprocess.run(["pgrep", "-f", "press " + self.press_id],
                              capture_output=True).returncode == 0

    def popup_up(self, text):
        return text.encode() in bytes(self.out)

    def key(self, b):
        os.write(self.fd, b)

    def press_done(self, timeout=10):
        """The toggle finished and the popup closed."""
        try:
            self.press_proc.wait(timeout)
        except subprocess.TimeoutExpired:
            self.fail("the toggle never finished")
        self.wait_for(lambda: not self.popup_alive(), "the popup to close", timeout)

    def test_popup_is_off_unless_enabled(self):
        """Opt-in: with neither the env override nor @agent_pause_popup on, a
        press on a real client opens no popup and still pauses; the tmux
        option alone turns it on."""
        a = self.window("running")
        del self.env["AGENT_PAUSE_POPUP"]
        r = subprocess.run([sys.executable, str(SCRIPT), "toggle", self.client],
                           env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        lines = [json.loads(l) for l in (self.dir / "state" / "log").read_text().splitlines()]
        self.assertFalse([l for l in lines if l["mode"] == "popup"])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [a])
        self.t("set", "-g", "@agent_pause_popup", "on")
        self.press_with_popup()                            # the resume, now with its popup
        self.wait_for(lambda: self.popup_up("RESUMED") or not self.popup_alive(), "the RESUMED popup")
        lines = [json.loads(l) for l in (self.dir / "state" / "log").read_text().splitlines()]
        self.assertTrue([l for l in lines if l["mode"] == "popup"])
        self.press_done()

    # -- the key's confirm box (agent-pause.py key) ----------------------
    def ask_key(self, want):
        """prefix P on the real client; returns once the box is up."""
        self.env["AGENT_PAUSE_POPUP"] = "off"
        self.out.clear()
        self.press_proc = subprocess.Popen([sys.executable, str(SCRIPT), "key", self.client],
                                           env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.wait_for(lambda: self.popup_up(want) and self.popup_up("any other key cancels"), want)

    def ask_done(self):
        out, err = self.press_proc.communicate(timeout=20)
        self.assertEqual((self.press_proc.returncode, out), (0, b""), err)

    def test_key_space_pauses_then_space_resumes(self):
        a = self.window("running")
        self.ask_key("pause 1 agent?")
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [])     # nothing until Space
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.ask_key("resume 1 agent?")
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertIsNone(self.state())

    def test_key_pauses_exactly_the_agents_the_box_showed(self):
        # One scan: the box's. An agent that starts work while the box is up
        # is not in the yes Mack gave, so it gets no PAUSE (it used to: the
        # toggle scanned again and could pause a different count).
        a = self.window("running")
        self.ask_key("pause 1 agent?")
        self.window("running")
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [a])

    def test_key_drops_agents_that_stopped_or_asked_while_the_box_was_up(self):
        # The box's list, re-checked under the lock (one agent-status batch):
        # one that finished gets no PAUSE (it would start a fresh turn), one
        # now asking is not pausable (contract 3.1 e); the rest still go.
        a, b, c = self.window("running"), self.window("running"), self.window("running")
        self.ask_key("pause 3 agents?")
        self.t("set", "-w", "-t", a, "@agent_state", "idle")
        self.t("set", "-w", "-t", c, "@agent_state", "needs-input")
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [b])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [b])
        self.assertIn("pausing 1 agent:", self.last_log()["message"])

    def test_key_sends_nothing_when_everyone_stopped_while_asking(self):
        a = self.window("running")
        self.ask_key("pause 1 agent?")
        self.t("set", "-w", "-t", a, "@agent_state", "idle")
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.last_log()["mode"], "stale")
        self.assertIn("agents changed while asking", self.last_log()["message"])
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [])
        self.assertIsNone(self.state())

    def test_key_any_other_key_cancels(self):
        self.window("running")
        for k in (b"\r", b"\x1b", b"y", b"P", b"\x03", b"\x1b[A", b"\t", b"\x00"):
            with self.subTest(key=k):
                self.ask_key("pause 1 agent?")
                self.key(k)
                self.ask_done()
                self.assertEqual(self.last_log()["mode"], "cancel")
                self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [])
                self.assertIsNone(self.state())

    def test_key_cancel_keeps_a_saved_set(self):
        self.window("running")
        self.run_script("toggle", "")
        self.ask_key("resume 1 agent?")
        self.key(b"x")
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertIsNotNone(self.state())

    def test_key_yes_to_a_stale_question_sends_nothing(self):
        a = self.window("running")
        self.ask_key("pause 1 agent?")
        self.run_script("toggle", "")                      # paused from elsewhere
        self.key(b" ")
        self.ask_done()
        self.assertEqual(self.last_log()["mode"], "stale")
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])

    def test_key_client_lost_while_asking_sends_nothing(self):
        self.window("running")
        self.ask_key("pause 1 agent?")
        self.t("detach-client", "-t", self.client)
        self.ask_done()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [])

    def test_key_with_nobody_working_does_not_ask(self):
        self.window("idle")
        r = self.run_script("key", self.client)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertIn("no agents are working", self.last_log()["message"])

    def test_key_without_a_client_sends_nothing(self):
        self.window("running")
        self.assertEqual(self.run_script("key", "").returncode, 0)
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [])

    def test_key_box_shows_awkward_labels_literally(self):
        self.window("running", summary="a #{pid} `id` $(id) %s \\033 'q'")
        self.ask_key("pause 1 agent?")
        self.wait_for(lambda: self.popup_up("#{pid} `id` $(id) %s"), "the literal label")
        self.key(b"n")
        self.ask_done()

    def test_pause_popup_ignores_stray_keys_and_esc_keeps_the_set(self):
        a = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [a])
        self.key(b"x")
        time.sleep(1.5)
        self.assertTrue(self.popup_alive(), "a stray key closed the popup")
        self.key(b"\x1b")
        self.press_done()
        self.assertIsNotNone(self.state())                 # still paused for prefix P
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertEqual(self.paused_opt(), "1")

    def test_pause_popup_counts_stops_from_agent_status(self):
        # "stopped ✓" is agent-status's stopped_for_pause, and SAFE TO CLOSE
        # waits for every one.
        a = self.window("running")
        b = self.window("idle", workflow="1")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("0 of 2 stopped"), "the PAUSE view")
        self.t("set", "-w", "-t", a, "@agent_state", "paused")   # its PAUSE reply's Stop
        self.wait_for(lambda: self.popup_up("1 of 2 stopped"), "a's stop")
        self.assertFalse(self.popup_up("safe to close"))
        self.t("set", "-uw", "-t", b, "@agent_workflow")         # b's own work is in
        self.wait_for(lambda: self.popup_up("all 2 stopped"), "SAFE TO CLOSE")
        self.key(b"\x1b")
        self.press_done()

    def test_enter_resumes_from_the_popup(self):
        a = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        self.key(b"\r")
        self.wait_for(lambda: self.stub.panes(AP.RESUME_MSG), "the RESUME delivery")
        self.press_done()                                  # RESUMED view closes by itself
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertIsNone(self.state())
        self.assertTrue((self.dir / "state" / "paused.last.json").exists())
        self.assertEqual(self.paused_opt(), "")

    def test_resume_elsewhere_closes_the_open_pause_popup(self):
        a = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        r = self.run_script("toggle", "")                  # prefix P from "another client"
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.press_done()

    def test_prefix_p_resume_popup_closes_by_itself(self):
        self.window("running")
        # Paused with no client, so its fallback message is still on the
        # attached client's status line: a popup opened under a message drew
        # almost nothing on tmux 3.7c until open_popup cleared it.
        self.press()
        self.press_with_popup()                            # prefix P again: resume
        self.wait_for(lambda: self.popup_up("any key to close"), "the RESUMED popup")
        self.press_done()
        self.assertIsNone(self.state())

    def test_void_elsewhere_closes_the_pause_popup_as_voided(self):
        # CuaNotch / the sidebar voids while the PAUSE popup is up: a neutral
        # VOIDED, never "NOT RESUMED · dropped 0 unreachable agents".
        self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        view = self.dir / "state" / "view.pid"
        self.assertTrue(view.exists())
        # No notify.sh here (HOME is private), so a line would be tmux's own
        # message, under which the popup draws no new frame: the void must
        # leave the telling to the popup (2026-10-22 review).
        r = self.run_script("void", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        # The VOIDED view's own line; HEAD showed NOT RESUMED · dropped 0 here.
        self.wait_for(lambda: self.popup_up("pause voided — agents stay paused"), "the VOIDED view")
        self.press_done()
        self.assertFalse(self.popup_up("could be reached"))
        self.assertFalse(self.popup_up("dropped 0"))
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertFalse(view.exists())                    # the view cleans up after itself
        self.assertEqual(self.last_log()["mode"], "void")  # the line is still logged

    def test_void_with_no_pause_popup_still_says_so(self):
        self.window("running")
        self.press()                                       # no client: no popup
        r = self.run_script("void", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.state())
        self.wait_for(lambda: self.popup_up("stays paused, won't be resumed"), "the void's message line")

    def test_enter_that_reaches_nobody_stays_paused(self):
        a = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        self.stub.reply = {a: "refuse"}
        self.key(b"\r")
        self.wait_for(lambda: self.popup_up("press prefix P again"), "the retry note")
        time.sleep(1.5)
        self.assertTrue(self.popup_alive(), "the popup claimed a resume and closed")
        self.assertIsNotNone(self.state())
        self.assertEqual(self.paused_opt(), "1")
        self.stub.reply = {}
        self.key(b"\r")                                    # a retry from the popup works
        self.wait_for(lambda: self.stub.panes(AP.RESUME_MSG) == [a, a], "the retried RESUME")
        self.press_done()
        self.assertIsNone(self.state())

    def test_partial_resume_elsewhere_shows_the_partial_result(self):
        a = self.window("running")
        b = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        self.stub.reply = {b: "refuse"}
        self.run_script("toggle", "")                      # prefix P from "another client"
        self.wait_for(lambda: self.popup_up("1 still paused"), "the partial RESUMED view")
        self.press_done()
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [b])

    def test_enter_that_drops_the_last_agent_is_not_a_green_resume(self):
        a = self.window("running")
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        for f in (self.dir / "rec").iterdir():
            f.unlink()
        self.t("kill-pane", "-t", a)                       # the agent is really gone
        self.key(b"\r")                                    # miss 1: kept, still paused
        self.wait_for(lambda: self.popup_up("press prefix P again"), "the retry note")
        self.age_misses(61)
        self.out.clear()
        self.key(b"\r")                                    # miss 2 a minute on: dropped
        self.wait_for(lambda: self.popup_up("dropped 1 unreachable agent, nothing resumed"),
                      "the NOT RESUMED view")
        self.press_done()                                  # closes by itself
        screen = bytes(self.out)
        self.assertNotIn(b"told to pick up", screen)       # never the RESUMED view
        self.assertIn(b"no paused agent could be reached", screen)
        self.assertIsNone(self.state())
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])

    # -- the popup opens BEFORE delivery ----------------------------------
    def test_popup_is_up_while_delivery_runs(self):
        a = self.window("running")
        self.stub.reply = {a: "slow"}                      # tmux-mcp takes 2.5 s
        t0 = time.time()
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("sending PAUSE to 1 agent"), "the popup while sending", 2)
        self.assertLess(time.time() - t0, self.stub.slow)  # up before the reply
        self.assertIsNone(self.press_proc.poll())          # still delivering
        self.assertIsNone(self.state())                    # nothing resumable mid-flight
        self.assertEqual(self.run_script("toggle", "").returncode, 0)
        self.assertEqual(self.last_log()["mode"], "busy")  # a 2nd press is never a resume
        self.key(b"\r")                                    # Enter mid-delivery: ignored
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE view")
        time.sleep(0.5)
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [a])
        self.assertTrue(self.progress()["done"])
        self.key(b"\x1b")
        self.press_done()

    def test_pause_that_reaches_nobody_shows_not_paused(self):
        a = self.window("running")
        self.stub.reply = {a: "refuse"}
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("nothing is paused"), "the NOT PAUSED view")
        self.assertIsNone(self.state())
        self.assertEqual(self.progress()["outcome"], "failed")
        time.sleep(1.5)
        self.assertTrue(self.popup_alive(), "NOT PAUSED must wait for a key")
        self.key(b"x")
        self.press_done()

    def test_prefix_p_resume_reaching_nobody_shows_not_resumed(self):
        a = self.window("running")
        self.press()                                       # paused, no popup
        self.stub.reply = {a: "refuse"}
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("no paused agent could be reached"), "the NOT RESUMED view")
        self.press_done()                                  # closes by itself
        self.assertNotIn(b"told to pick up", bytes(self.out))
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [a])

    def test_esc_while_sending_still_reports_the_outcome(self):
        a = self.window("running")
        self.stub.reply = {a: "slowrefuse"}                # slow, then refused
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("sending PAUSE"), "the popup while sending", 2)
        self.key(b"\x1b")                                  # Esc still works mid-delivery
        self.wait_for(lambda: not self.popup_alive(), "the popup to close")
        self.out.clear()
        self.press_done()                                  # the toggle finishes delivering...
        self.assertIsNone(self.state())
        # ...and, the popup being gone, says how it went on the status line.
        self.wait_for(lambda: self.popup_up("pause failed"), "the outcome line")

    def test_error_in_delivery_finish_ends_the_sending_view(self):
        self.window("running")
        (self.dir / "state" / "paused.json").mkdir()       # write_json(paused.json) will fail
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("nothing is paused"), "the NOT PAUSED view")
        self.wait_for(lambda: self.popup_up("pause key error"), "the error in the popup")
        prog = self.progress()
        self.assertTrue(prog["done"])
        self.assertEqual(prog["outcome"], "failed")
        self.press_proc.wait(10)                           # main's handler: log + line
        modes = [json.loads(l)["mode"] for l in (self.dir / "state" / "log").read_text().splitlines()]
        self.assertIn("error", modes)
        self.key(b"x")
        self.wait_for(lambda: not self.popup_alive(), "the popup to close")

    def test_popup_stops_sending_when_the_toggle_died(self):
        dead = subprocess.Popen(["/usr/bin/true"])
        dead.wait()                                        # reaped: its pid is free
        self.press_id = "1-%d" % dead.pid
        (self.dir / "state" / "progress.json").write_text(json.dumps({
            "press": self.press_id, "mode": "pause", "done": False, "outcome": "", "message": "",
            "targets": [{"label": "proj/a", "location": "main:1.0", "pane_id": "%1",
                         "result": "sending"}]}))
        cmd = " ".join(shlex.quote(c) for c in
                       [sys.executable, str(SCRIPT), "watch", "pause", "--press", self.press_id])
        popup = subprocess.Popen([TMUX, "display-popup", "-c", self.client, "-E", "-w", "100",
                                  "-h", "24", cmd], env=self.env)
        self.addCleanup(lambda: popup.poll() is None and popup.kill())
        self.wait_for(lambda: self.popup_up("the pause key crashed"), "the crash note")
        self.assertIn(b"nothing is paused", bytes(self.out))   # NOT PAUSED, not a spinner
        self.key(b"x")
        popup.wait(10)

    def test_popup_centres_on_the_wezterm_tab(self):
        self.window("running")
        tty = self.t("list-clients", "-F", "#{client_tty}")
        wez = self.dir / "wez.json"
        wez.write_text(json.dumps([
            {"window_id": 0, "tab_id": 0, "pane_id": 0, "tty_name": tty, "left_col": 0, "top_row": 0,
             "size": {"cols": 140, "rows": 40}},
            {"window_id": 0, "tab_id": 0, "pane_id": 1, "tty_name": "/dev/ttys999", "left_col": 141,
             "top_row": 0, "size": {"cols": 59, "rows": 40}}]))
        self.env["AGENT_PAUSE_WEZTERM"] = str(wez)
        self.press_with_popup()
        self.wait_for(lambda: self.popup_up("resume all now"), "the PAUSE popup")
        geo = [json.loads(l) for l in (self.dir / "state" / "log").read_text().splitlines()
               if '"popup"' in l][-1]["geometry"]
        self.assertEqual(geo, [80, 24, 60, "C"])           # tab centre x=100: flush right
        self.assertRegex(bytes(self.out), rb"\x1b\[\d+;61H")  # drawn from column 61 (1-based)
        self.key(b"\x1b")
        self.press_done()


NOW = 2_000_000_000   # the limit engine's clock in these tests (AGENT_PAUSE_NOW)


@unittest.skipUnless(TMUX, "tmux not installed")
class RateLimits(Harness):
    """limited.json and limit-add / limit-tick / limit-auto / limit-resume
    (docs/agent-pause.md, "Rate-limited agents"). The clock, the last wake
    and DNS are injected (AGENT_PAUSE_NOW / _WAKETIME / _DNS), the stagger is
    0, and notify.sh is a fake that appends its arguments to a file. A
    limited window is marked the way the tab indicator marks one: state
    paused, @agent_paused, @agent_limit "<resets_at> <type> <since>"."""

    def setUp(self):
        super().setUp()
        notify = self.dir / "notify.sh"
        notify.write_text("#!/bin/sh\nprintf '%%s\\n' \"$*\" >> %s\n" % shlex.quote(str(self.dir / "notified")))
        notify.chmod(0o755)
        self.env.update({"AGENT_PAUSE_NOW": str(NOW), "AGENT_PAUSE_WAKETIME": str(NOW - 3600),
                         "AGENT_PAUSE_DNS": "ok", "AGENT_PAUSE_LIMIT_STAGGER": "0",
                         "AGENT_PAUSE_NOTIFY": str(notify)})
        self.usage()

    # -- harness ---------------------------------------------------------
    def at(self, t):
        self.env["AGENT_PAUSE_NOW"] = str(t)

    def usage(self, **kw):
        """usage.json as codexbar-usage-status.sh publishes it (the root)."""
        d = self.dir / "home" / ".cache" / "codexbar-tmux"
        d.mkdir(parents=True, exist_ok=True)
        u = {"account": "acct-a", "updated_at": NOW - 30, "fetched_at": NOW - 900,
             "session_locked": False, "session_used": 20, "weekly_locked": False, "weekly_used": 30,
             "scoped_locked": False, "scoped_used": 10}
        u.update(kw)
        (d / "usage.json").write_text(json.dumps(u))

    def switch(self, at):
        """A cswap account switch at `at`: sequence.json rewritten then."""
        d = self.dir / "home" / ".claude-swap-backup"
        d.mkdir(parents=True, exist_ok=True)
        (d / "sequence.json").write_text("{}")
        os.utime(d / "sequence.json", (at, at))

    def mark(self, pane, resets, typ="five_hour", since=NOW - 600, state="paused"):
        for opt, val in (("@agent_paused", str(since)), ("@agent_limit", "%d %s %d" % (resets, typ, since)),
                         ("@agent_state", state)):
            self.t("set", "-w", "-t", pane, opt, val)

    def limited(self, resets, typ="five_hour", since=NOW - 600):
        """A new agent window the indicator just marked, and its limit-add."""
        pane = self.window("paused")
        self.mark(pane, resets, typ, since)
        self.limit("limit-add", self.wid(pane))
        return pane

    def limit(self, *args):
        r = self.run_script(*args)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)   # hook/click paths never print
        return self.last_log()

    def tick(self):
        return self.limit("limit-tick")

    def opt(self, pane, name):
        return self.t("display", "-p", "-t", pane, "#{%s}" % name)

    def due(self):
        return self.t("show", "-gqv", "@agent_limit_due")

    def lim(self):
        p = self.dir / "state" / "limited.json"
        return json.loads(p.read_text())["targets"] if p.exists() else None

    def edit_lim(self, **kw):
        p = self.dir / "state" / "limited.json"
        d = json.loads(p.read_text())
        d["targets"][0].update(kw)
        p.write_text(json.dumps(d))

    def log_of(self, mode):
        """The last log line of that mode."""
        lines = (self.dir / "state" / "log").read_text().splitlines()
        return [json.loads(l) for l in lines if json.loads(l)["mode"] == mode][-1]

    def in_flight(self):
        """progress.json as a pause press writes it while delivering (this
        test process stands in for the live toggle)."""
        return self.progress_at(time.time())

    def progress_at(self, began):
        return json.dumps({"press": "%d-%d" % (began * 1000, os.getpid()), "mode": "pause",
                           "done": False, "outcome": "", "message": "", "targets": []})

    def notified(self, needle="limit lifted"):
        p = self.dir / "notified"
        return [l for l in (p.read_text().splitlines() if p.exists() else []) if needle in l]

    # -- limit-add ---------------------------------------------------------
    def test_limit_add_merges_and_keeps_attempts(self):
        p = self.limited(NOW + 3000)
        w = self.wid(p)
        (t,) = self.lim()
        self.assertEqual((t["window_id"], t["pane_id"], t["session_id"], t["kind"], t["resets_at"],
                          t["type"], t["since"], t["account"], t["attempts"]),
                         (w, p, "sid-1", "claude", NOW + 3000, "five_hour", NOW - 600, "acct-a", 0))
        self.edit_lim(attempts=2, resumed_at=NOW - 100)
        # The RESUME's turn hit the limit again, after a switch: the
        # indicator re-marks it. An idempotent merge: attempts kept.
        self.usage(account="acct-b")
        self.mark(p, NOW + 9000, "seven_day", NOW - 60)
        self.limit("limit-add", w)
        self.limit("limit-add", p)                         # a pane id names its window too
        (t,) = self.lim()
        self.assertEqual((t["resets_at"], t["type"], t["since"], t["account"], t["attempts"]),
                         (NOW + 9000, "seven_day", NOW - 60, "acct-b", 2))
        self.assertNotIn("resumed_at", t)                  # that RESUME is spent
        # A window with no @agent_limit is not added.
        other = self.window("idle")
        self.limit("limit-add", self.wid(other))
        self.assertEqual(len(self.lim()), 1)

    def test_due_is_the_earliest_possible_action(self):
        a = self.limited(NOW + 3000)
        self.assertEqual(self.due(), str(NOW + 3000 + AP.LIMIT_GRACE))
        b = self.limited(NOW + 1000)
        self.assertEqual(self.due(), str(NOW + 1000 + AP.LIMIT_GRACE))
        model = self.limited(0, "model")                   # never automatic: no due of its own
        self.assertEqual(self.due(), str(NOW + 1000 + AP.LIMIT_GRACE))
        # b moved on (a Stop cleared its limit) and a's window closed.
        self.t("set", "-wu", "-t", b, "@agent_limit")
        self.t("kill-window", "-t", a)
        self.tick()
        self.assertEqual([t["window_id"] for t in self.lim()], [self.wid(model)])
        self.assertEqual(self.due(), "")                   # only Mack can move a model limit on
        self.t("set", "-wu", "-t", model, "@agent_limit")
        self.tick()
        self.assertEqual(self.lim(), [])
        self.assertEqual(self.stub.calls, [])

    # -- limit-tick ---------------------------------------------------------
    def test_wall_clock_rule_waits_out_the_grace(self):
        p = self.limited(NOW - 100)                        # reset 100 s ago: auto-continue's turn
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(self.due(), str(NOW - 100 + AP.LIMIT_GRACE))
        self.at(NOW + 21)
        entry = self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        (call,) = self.stub.calls
        self.assertIsNone(call.get("urgent"))              # a draft holds it, like the RESUME
        self.assertTrue(AP.LIMIT_RESUME_MSG.startswith("[limit] Your usage limit has reset."))
        self.assertEqual(self.opt(p, "@agent_paused"), "")  # off before the paste...
        self.assertTrue(self.opt(p, "@agent_limit"))       # ...the limit kept until the outcome
        (t,) = self.lim()
        self.assertEqual((t["attempts"], t["resumed_at"], t["last_attempt"]), (1, NOW + 21, NOW + 21))
        self.assertIn("resumed 1", entry["message"])
        # Its turn runs: kept in the file, never prompted while running.
        self.t("set", "-w", "-t", p, "@agent_state", "running")
        self.at(NOW + 5000)
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(len(self.lim()), 1)
        self.assertEqual(self.due(), "")                   # its outcome decides, not a clock

    def test_a_running_limited_window_is_never_prompted(self):
        p = self.limited(NOW - 1000)
        self.t("set", "-wu", "-t", p, "@agent_paused")     # Mack typed a prompt into it
        self.t("set", "-w", "-t", p, "@agent_state", "running")
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(len(self.lim()), 1)

    def test_a_cswap_switch_frees_it_early(self):
        p = self.limited(NOW + 86400, "seven_day")         # the week resets tomorrow
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.tick()                                        # another account, but no switch seen
        self.assertEqual(self.stub.calls, [])
        self.switch(NOW - 300)
        self.usage(account="acct-b", weekly_locked=True, updated_at=NOW - 200)
        self.tick()                                        # switched, but to a locked week
        self.assertEqual(self.stub.calls, [])
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_a_false_lift_needs_a_newer_switch(self):
        p = self.limited(NOW + 86400, "seven_day")
        self.switch(NOW - 300)
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        # acct-b is out too: the RESUME's turn hits the limit, re-marked.
        self.at(NOW + 100)
        self.mark(p, NOW + 90000, "seven_day", NOW + 50)
        self.limit("limit-add", self.wid(p))
        self.at(NOW + 400)
        self.tick()                                        # that switch predates the new limit
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(self.due(), str(NOW + 90000 + AP.LIMIT_GRACE))
        self.switch(NOW + 500)                             # a newer switch, to a free account
        self.usage(account="acct-c", updated_at=NOW + 550)
        self.at(NOW + 600)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p, p])
        self.assertEqual(self.lim()[0]["attempts"], 2)

    def test_model_limit_never_auto_resumes_but_limit_resume_does(self):
        p = self.limited(0, "model")
        self.at(NOW + 10 ** 6)
        self.tick()
        self.assertEqual(self.stub.calls, [])
        entry = self.limit("limit-resume", self.wid(p))
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    # -- the pool (pool-aware resume) ----------------------------------------
    A1, A2 = "one@x/org-1", "two@x/org-2"

    def seq(self, active, at, reserve1=5):
        """sequence.json as cswap writes it: slot `active` in use since `at`;
        slot 1 keeps a weekly reserve."""
        d = self.dir / "home" / ".claude-swap-backup"
        d.mkdir(parents=True, exist_ok=True)
        (d / "sequence.json").write_text(json.dumps({
            "activeAccountNumber": active, "sequence": [1, 2], "accounts": {
                "1": {"email": "one@x", "organizationUuid": "org-1", "weeklyReservePct": reserve1},
                "2": {"email": "two@x", "organizationUuid": "org-2"}}}))
        os.utime(d / "sequence.json", (at, at))

    def override(self, slot, until):
        """cswap's reserveOverride: Mack chose `slot` inside its reserve."""
        d = self.dir / "home" / ".claude-swap-backup"
        d.mkdir(parents=True, exist_ok=True)
        (d / "autoswitch_state.json").write_text(json.dumps({"reserveOverride": {"account": slot, "until": until}}))

    def test_pool_replay_resumes_at_the_other_accounts_reset_on_stale_usage(self):
        # 2026-11-02: limited on slot 2 (weekly, resets in 40 h); Mack
        # switched to slot 1 inside its reserve (99 % of a 95 cap); the
        # publisher froze in its error state before the switch.
        r1, r2 = NOW + 10800, NOW + 40 * 3600
        self.seq(2, NOW - 8000)
        p = self.limited(r2, "seven_day", since=NOW - 7000)
        self.assertEqual(self.lim()[0]["account"], self.A2)        # cswap's active slot, not usage.json's
        self.seq(1, NOW - 60)
        self.override(1, NOW + 86400)
        self.usage(account=self.A2, state="error", updated_at=NOW - 200, weekly_used=100, weekly_pace={
            "scope": "pool", "window_minutes": 10080, "members": [
                {"slot": "1", "used": 99, "cap": 95, "resets_at": r1, "as_of": NOW - 215, "active": False},
                {"slot": "2", "used": 100, "cap": 100, "resets_at": r2, "as_of": NOW - 200, "active": True}]})
        self.tick()
        self.assertEqual(self.stub.calls, [])                      # 99 vs 100 - 2 (override): not free
        self.at(NOW + 400)                                         # the switch's settling poll is over
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(self.due(), str(r1 + AP.POOL_GRACE))      # slot 1's reset, not slot 2's
        self.at(r1 + AP.POOL_GRACE)
        entry = self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        self.assertIn("resumed 1", entry["message"])

    def test_a_limit_hit_while_a_switch_settles_is_the_old_accounts(self):
        # Slot 2 hit 100 %, cswap switched to slot 1 ten seconds ago, and
        # this agent (still on slot 2's cached token) hits its limit now: it
        # is slot 2's limit, so slot 1's headroom frees it once the switch
        # has settled, not on Nov 4.
        r2 = NOW + 40 * 3600
        self.seq(1, NOW - 10)
        self.usage(account=self.A2, weekly_pace={"scope": "pool", "window_minutes": 10080, "members": [
            {"slot": "1", "used": 6, "cap": 95, "resets_at": NOW + 7 * 86400, "as_of": NOW + 50},
            {"slot": "2", "used": 100, "cap": 100, "resets_at": r2 + 1, "as_of": NOW - 30}]})
        p = self.limited(r2, "seven_day", since=NOW)
        self.assertEqual(self.lim()[0]["account"], self.A2)
        self.tick()
        self.assertEqual(self.stub.calls, [])                      # inside SWITCH_SETTLE
        self.at(NOW + 60)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_pool_with_the_limited_account_active_is_the_clock_rule(self):
        r2 = NOW + 3000
        self.seq(2, NOW - 8000)
        p = self.limited(r2, "seven_day")
        self.usage(account=self.A2, weekly_pace={"scope": "pool", "window_minutes": 10080, "members": [
            {"slot": "1", "used": 10, "cap": 95, "resets_at": NOW - 200, "as_of": NOW - 30},
            {"slot": "2", "used": 100, "cap": 100, "resets_at": r2, "as_of": NOW - 30}]})
        self.tick()
        self.assertEqual(self.stub.calls, [])                      # slot 1 is free, but not in use
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_SWITCH_POLL))   # cswap should switch to it
        self.at(r2 + AP.LIMIT_GRACE)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    # -- the limit dialog ----------------------------------------------------
    def test_limit_add_answers_the_dialog_wait_or_dismiss(self):
        p = self.window("paused")
        self.stub.dialog[p] = "answered: auto-resume (Wait here, then continue automatically at 5:00 PM)"
        self.mark(p, NOW + 3000)
        self.limit("limit-add", self.wid(p))
        self.assertEqual(self.stub.dialog_calls, [{"pane": p, "choice": AP.DIALOG_WAIT}])
        self.assertEqual(self.lim()[0]["dialog"]["result"], "answered")
        self.assertEqual(self.stub.calls, [])                      # no message: only the key
        self.t("set", "-g", "@agent_limit_autoresume", "off")
        q = self.limited(NOW + 3000)
        self.assertEqual(self.stub.dialog_calls[-1], {"pane": q, "choice": AP.DIALOG_DISMISS})
        self.assertEqual(self.lim()[1]["dialog"]["result"], "none")

    def test_an_unreadable_dialog_blocks_the_resume_and_a_missing_tool_does_not(self):
        p = self.limited(NOW - 1000)                               # reset passed: due
        self.stub.dialog[p] = "unknown: a dialog that is not the limit dialog"
        self.at(NOW + 21)
        entry = self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(self.stub.dialog_calls[-1]["choice"], AP.DIALOG_DISMISS)   # at send: always
        (t,) = self.lim()
        self.assertEqual((t["last_result"], t["attempts"]), ("dialog", 1))
        self.assertTrue(self.opt(p, "@agent_paused"))             # never unflagged
        self.assertIn("not taken 1", entry["message"])
        # tmux-mcp without the tool: today's delivery (its guard holds).
        self.stub.dialog[p] = "missing"
        self.at(NOW + 21 + AP.LIMIT_BACKOFF)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        self.assertEqual(self.log_of("limit-dialog")["result"], "refused")

    def test_a_held_resume_blamed_on_the_dialog_says_so(self):
        p = self.limited(NOW - 1000)
        self.stub.reply[p] = "held"
        self.at(NOW + 21)
        self.tick()
        self.edit_lim(held_why="Claude's usage-limit dialog is open")
        self.t("set", "-wu", "-t", p, "@agent_paused")
        self.t("set", "-w", "-t", p, "@agent_state", "idle")
        self.at(NOW + 21 + AP.LIMIT_HELD_LIFT)
        self.tick()
        self.assertTrue(self.notified("limit dialog is open"))
        self.assertFalse(self.notified("behind a draft"))

    def test_a_grok_limit_waits_for_mack_and_carries_no_claude_account(self):
        # A free-tier 429 has no reset time (R=0): never resumed by the clock
        # or by a cswap switch (Claude's accounts), and no cswap account.
        p = self.window("paused", agent=False)
        self.t("set", "-w", "-t", p, "@agent_kind", "grok")
        self.record(p, "019a-grok", kind="grok")
        self.mark(p, 0, "model")
        self.limit("limit-add", self.wid(p))
        (t,) = self.lim()
        self.assertEqual((t["kind"], t["session_id"], t["resets_at"]), ("grok", "019a-grok", 0))
        self.assertNotIn("account", t)
        self.assertEqual(self.due(), "")
        self.switch(NOW - 300)
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.at(NOW + 10 ** 6)
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertNotIn("account", self.lim()[0])
        entry = self.limit("limit-resume", self.wid(p))     # Mack's click still does
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_limit_resume_refuses_until_eligible_unless_forced(self):
        p = self.limited(NOW + 3600)
        entry = self.limit("limit-resume", self.wid(p))
        self.assertFalse(entry["ok"])
        self.assertIn("rate-limited until ", entry["message"])
        self.assertTrue(self.notified("rate-limited until "))   # the click's toast
        self.assertEqual(self.stub.calls, [])
        entry = self.limit("limit-resume", "--force", self.wid(p))
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        # Wake and network graces are for the automatic path only.
        q = self.limited(NOW - 1000)
        self.env.update({"AGENT_PAUSE_WAKETIME": str(NOW - 5), "AGENT_PAUSE_DNS": "fail"})
        self.assertTrue(self.limit("limit-resume", self.wid(q))["ok"])

    def test_manual_pause_defers_and_its_resume_takes_them_along(self):
        p = self.limited(NOW - 1000)
        other = self.window("running")
        self.press()                                       # the pause key: p is not working
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [other])
        entry = self.tick()
        self.assertIn("deferred", entry["message"])
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [])
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_RETRY))
        self.t("set", "-w", "-t", other, "@agent_state", "paused")
        self.press()                                       # resume: RESUME, then the LIMIT text
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [other])
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        self.assertIn("limit lifted, resumed 1", self.log_of("limit-after-resume")["message"])
        # Two toasts, the resume's first: the limit half's staggers never hold it up.
        toasts = (self.dir / "notified").read_text().splitlines()
        first = next(i for i, l in enumerate(toasts) if "resumed 1 agent" in l)
        second = next(i for i, l in enumerate(toasts) if "limit lifted, resumed 1" in l)
        self.assertLess(first, second)
        self.assertNotIn("limit lifted", toasts[first])

    def test_the_tick_stops_when_a_manual_pause_begins(self):
        a = self.limited(NOW - 1000)
        b = self.limited(NOW - 1000)
        state = self.dir / "state" / "paused.json"
        self.stub.on_call = lambda args: state.write_text(json.dumps(
            {"version": 1, "paused_at": "x", "targets": [{"pane_id": "%999"}]}))
        entry = self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [a])
        self.assertIn("stopped: a manual pause began", entry["message"])
        self.assertEqual([t.get("attempts") for t in self.lim()], [1, 0])
        self.assertTrue(self.opt(b, "@agent_paused"))      # untouched

    def test_autoresume_off_lifts_and_notifies_once(self):
        self.t("set", "-g", "@agent_limit_autoresume", "off")
        p = self.limited(NOW - 1000)
        self.tick()
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(len(self.notified()), 1)
        self.assertEqual(self.opt(p, "@agent_limit_lifted"), str(NOW))
        self.assertEqual(self.lim()[0]["lifted_at"], NOW)
        self.assertEqual(self.due(), "")                   # waits for Mack
        self.limit("limit-auto", "on")
        self.assertEqual(self.t("show", "-gqv", "@agent_limit_autoresume"), "on")
        self.assertEqual(self.due(), str(NOW))             # the watcher's next tick
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        self.assertEqual(self.opt(p, "@agent_limit_lifted"), "")
        self.limit("limit-auto", "toggle")
        self.assertEqual(self.t("show", "-gqv", "@agent_limit_autoresume"), "off")

    def test_refused_resume_repauses_and_backs_off(self):
        p = self.limited(NOW - 1000)
        self.stub.reply = {p: "refuse"}
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(self.opt(p, "@agent_paused"), str(NOW - 600))   # put back, as the limit's since
        self.assertEqual(self.opt(p, "@agent_state"), "paused")
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_BACKOFF))
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)          # backing off
        self.at(NOW + AP.LIMIT_BACKOFF)
        self.tick()
        self.assertEqual(len(self.stub.calls), 2)

    def test_past_the_cap_it_waits_for_mack(self):
        p = self.limited(NOW - 1000)
        self.edit_lim(attempts=AP.LIMIT_MAX_ATTEMPTS, last_attempt=NOW - 5000)
        self.tick()
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(len(self.notified()), 1)
        self.assertTrue(self.opt(p, "@agent_limit_lifted"))
        self.assertEqual(self.due(), "")

    def test_wake_and_network_graces(self):
        self.limited(NOW - 1000)
        self.env["AGENT_PAUSE_WAKETIME"] = str(NOW - 10)
        entry = self.tick()
        self.assertIn("waking", entry["message"])
        self.assertEqual(self.due(), str(NOW - 10 + AP.WAKE_GRACE))
        self.env["AGENT_PAUSE_WAKETIME"] = str(NOW - 3600)
        self.env["AGENT_PAUSE_DNS"] = "fail"
        self.assertIn("offline: api.anthropic.com", self.tick()["message"])
        self.env["AGENT_PAUSE_DNS"] = "chatgpt.com"        # codex's host is no help to claude
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.env["AGENT_PAUSE_DNS"] = "api.anthropic.com"
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)

    # -- the pause key -------------------------------------------------------
    def test_toggle_resume_hands_a_limited_target_over(self):
        a, b, c = self.window("running"), self.window("running"), self.window("running")
        self.press()
        # While the lid was shut, a's and b's PAUSE replies hit the limit.
        self.mark(a, NOW + 3600)                           # still limited
        self.mark(b, NOW - 1000)                           # already lifted
        self.t("set", "-w", "-t", a, "@agent_paused", "123")    # the pause key's own stamp
        self.t("set", "-w", "-t", c, "@agent_state", "paused")
        self.press()
        entry = self.log_of("resume")
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [c])    # never the pause RESUME
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [b])
        # a is limited now: stays paused, its flag the limit's own since (the
        # indicator clears only that value on the turn's outcome).
        self.assertEqual(self.opt(a, "@agent_paused"), str(NOW - 600))
        self.assertEqual(self.opt(a, "@agent_state"), "paused")
        self.assertIsNone(self.state())                    # both left the saved set
        self.assertEqual(self.paused_opt(), "")
        self.assertEqual(sorted(t["window_id"] for t in self.lim()), sorted([self.wid(a), self.wid(b)]))
        self.assertIn("resumed 1 agent", entry["message"])
        self.assertIn("rate-limited until ", entry["message"])
        self.assertEqual(self.due(), str(NOW + 3600 + AP.LIMIT_GRACE))
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertEqual(sorted(t["result"] for t in last["resume"]), ["limited", "limited", "sent"])

    def test_pause_skips_limited_windows(self):
        lim = self.limited(NOW + 3600)
        self.t("set", "-w", "-t", lim, "@agent_workflow", "1")   # even with a workflow out
        run = self.window("running")
        self.press()
        self.assertEqual(self.stub.panes(AP.PAUSE_MSG), [run])
        self.assertEqual([t["pane_id"] for t in self.state()["targets"]], [run])

    def test_void_and_dismiss_leave_the_limited_set_alone(self):
        lim = self.limited(NOW + 3600)
        path = self.dir / "state" / "limited.json"
        before = path.read_text()
        self.window("running")
        self.press()
        self.run_script("dismiss", "")
        self.run_script("void", "")
        self.assertIsNone(self.state())
        self.assertEqual(path.read_text(), before)
        self.assertEqual(self.opt(lim, "@agent_limit"), "%d five_hour %d" % (NOW + 3600, NOW - 600))
        self.assertTrue(self.opt(lim, "@agent_paused"))

    def test_void_leaves_a_target_limited_since_the_pause_to_its_limit(self):
        # A saved target whose reply's turn hit a usage limit: its flag is
        # the limit's now (limited.json resumes it), so the void neither
        # touches it nor marks it an orphan. It still counts as paused.
        run = self.window("running")
        other = self.window("running")
        self.press()
        self.mark(run, NOW + 3600, "five_hour", NOW - 60)
        self.t("set", "-w", "-t", other, "@agent_state", "paused")
        self.run_script("void", "")
        self.assertEqual(self.opt(run, "@agent_paused"), str(NOW - 60))
        self.assertEqual(self.opt(run, "@agent_state"), "paused")
        self.assertEqual(self.opt(run, "@agent_pause_voided"), "")
        self.assertTrue(self.opt(other, "@agent_pause_voided"))
        last = json.loads((self.dir / "state" / "paused.last.json").read_text())
        self.assertEqual(last["still_paused"], 2)

    # -- review fixes ---------------------------------------------------------
    def test_a_held_resume_is_reached_never_resent(self):
        p = self.limited(NOW - 1000)
        self.stub.reply = {p: "held"}
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(self.opt(p, "@agent_paused"), "")  # left off: tmux-mcp will deliver it
        (t,) = self.lim()
        self.assertEqual((t["last_result"], t["held_at"], t["resumed_at"]), ("held", NOW, NOW))
        self.at(NOW + 300)
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        # Mack's click would queue a second copy: refused, unless forced.
        entry = self.limit("limit-resume", self.wid(p))
        self.assertFalse(entry["ok"])
        self.assertIn("already waiting behind the draft", entry["message"])
        self.assertTrue(self.notified("already waiting behind the draft"))
        self.assertEqual(len(self.stub.calls), 1)
        self.stub.reply = {}
        self.assertTrue(self.limit("limit-resume", "--force", self.wid(p))["ok"])
        self.assertEqual(len(self.stub.calls), 2)
        self.assertNotIn("held_at", self.lim()[0])         # pasted: nothing older waits

    def test_a_remark_after_a_held_send_does_not_hold_back_the_next_resume(self):
        p = self.limited(NOW + 86400, "seven_day")
        self.switch(NOW - 300)
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.stub.reply = {p: "held"}
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        # The held copy landed and its turn hit the limit: re-marked.
        self.mark(p, NOW + 90000, "seven_day", NOW + 50)
        self.limit("limit-add", self.wid(p))
        self.assertNotIn("held_at", self.lim()[0])
        self.switch(NOW + 100)                             # a newer switch frees it again
        self.usage(account="acct-c", updated_at=NOW + 150)
        self.stub.reply = {}
        self.at(NOW + 200)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p, p])   # at once, not in 2 h

    def test_a_held_resume_that_never_lands_is_lifted_for_mack(self):
        p = self.limited(NOW - 1000)
        self.stub.reply = {p: "held"}
        self.tick()
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_HELD_LIFT))
        self.at(NOW + AP.LIMIT_HELD_LIFT - 1)
        self.tick()
        self.assertEqual(self.notified(), [])
        self.at(NOW + AP.LIMIT_HELD_LIFT)
        self.tick()
        self.tick()
        self.assertEqual(len(self.notified()), 1)
        self.assertEqual(len(self.notified("a resume is waiting behind a draft in")), 1)   # says why
        self.assertEqual(self.opt(p, "@agent_limit_lifted"), str(NOW + AP.LIMIT_HELD_LIFT))
        self.assertEqual(len(self.stub.calls), 1)          # never resent
        self.assertEqual(self.due(), "")

    def test_a_pause_press_in_flight_defers_and_stops_the_tick(self):
        self.limited(NOW - 1000)
        prog = self.dir / "state" / "progress.json"
        prog.write_text(self.in_flight())                  # a pause press delivering
        self.assertIn("deferred", self.tick()["message"])
        self.assertEqual(self.stub.calls, [])
        prog.write_text(json.dumps(dict(json.loads(self.in_flight()), done=True)))
        prog.unlink()
        b = self.limited(NOW - 1000)
        self.stub.calls.clear()
        self.stub.on_call = lambda args: prog.write_text(self.in_flight())   # a press starts mid-run
        entry = self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        self.assertIn("stopped: a manual pause began", entry["message"])
        self.assertNotIn(b, self.stub.panes())

    def test_a_stale_in_flight_record_with_a_reused_pid_does_not_defer(self):
        p = self.limited(NOW - 1000)
        # A pause press "in flight" 11 min ago whose pid is alive again (here,
        # this test process): no press delivers that long.
        (self.dir / "state" / "progress.json").write_text(self.progress_at(time.time() - 660))
        self.assertNotIn("deferred", self.tick()["message"])
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_a_new_episode_starts_its_attempts_over(self):
        p = self.limited(NOW - 1000)
        self.edit_lim(attempts=3, last_attempt=NOW - 10000, resumed_at=NOW - 10000, last_result="sent")
        self.mark(p, NOW + 3600, since=NOW - 60)           # hours later: a new five-hour limit
        self.limit("limit-add", self.wid(p))
        (t,) = self.lim()
        self.assertEqual(t["attempts"], 0)
        self.assertNotIn("last_result", t)
        # A stale entry for the same window, another agent's, is pruned.
        path = self.dir / "state" / "limited.json"
        d = json.loads(path.read_text())
        d["targets"].append(dict(d["targets"][0], session_id="sid-gone", attempts=3))
        path.write_text(json.dumps(d))
        self.limit("limit-add", self.wid(p))
        self.assertEqual([(t["session_id"], t["attempts"]) for t in self.lim()], [("sid-1", 0)])

    def test_a_running_limited_target_is_resumed_not_handed_over(self):
        a = self.window("running")
        self.press()
        self.mark(a, NOW + 3600, state="running")          # P pressed during a [limit] turn
        self.press()
        self.assertEqual(self.stub.panes(AP.RESUME_MSG), [a])
        self.assertIsNone(self.state())
        self.assertIsNone(self.lim())                      # never handed to limited.json

    def test_a_switch_freed_retry_waits_for_its_backoff_not_the_reset(self):
        p = self.limited(NOW + 86400, "seven_day")
        self.switch(NOW - 300)
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.stub.reply = {p: "refuse"}
        self.tick()
        self.assertEqual(len(self.stub.calls), 1)
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_BACKOFF))
        self.at(NOW + AP.LIMIT_BACKOFF)
        self.env["AGENT_PAUSE_DNS"] = "fail"               # offline: the next look, not tomorrow
        self.tick()
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_BACKOFF + AP.LIMIT_RETRY))

    def test_a_switch_to_an_exhausted_account_frees_nothing(self):
        self.limited(NOW + 86400, "seven_day")
        self.switch(NOW - 300)
        # cswap's reading adopted: every flag reset to false, but the week is spent.
        self.usage(account="acct-b", updated_at=NOW - 200, weekly_used=100)
        self.tick()
        self.assertEqual(self.stub.calls, [])

    def test_the_pause_lock_is_free_while_the_resume_sends_limit_text(self):
        p = self.limited(NOW - 1000)
        other = self.window("running")
        self.press()
        self.t("set", "-w", "-t", other, "@agent_state", "paused")
        free = []

        def probe(args):
            if args["message"] == AP.LIMIT_RESUME_MSG:
                with open(self.dir / "state" / "lock", "a") as f:
                    try:
                        fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                        free.append(True)
                    except OSError:
                        free.append(False)
        self.stub.on_call = probe
        self.press()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])
        self.assertEqual(free, [True])                     # a pause press then would not be busy

    def test_limit_resume_recovers_an_agent_a_lost_resume_left_idle(self):
        p = self.limited(NOW - 1000)
        self.t("set", "-wu", "-t", p, "@agent_paused")
        self.t("set", "-w", "-t", p, "@agent_state", "idle")
        self.tick()
        self.assertEqual(self.stub.calls, [])              # the tick needs the full paused state
        self.assertTrue(self.limit("limit-resume", self.wid(p))["ok"])
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_a_switch_keeps_the_watcher_ticking_until_usage_catches_up(self):
        # The watcher runs one tick when sequence.json changes, but usage.json
        # catches up only on the status tick (every 15 s): that first tick
        # cannot see the new account yet.
        p = self.limited(NOW + 86400, "seven_day")         # since NOW - 600
        self.switch(NOW - 10)                              # usage.json: updated NOW - 30
        self.tick()
        self.assertEqual(self.stub.calls, [])
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_SWITCH_POLL))   # look again soon
        # It never settles: past the switch's window, back to the reset.
        self.at(NOW - 10 + AP.LIMIT_SWITCH_WAIT)
        self.tick()
        self.assertEqual(self.due(), str(NOW + 86400 + AP.LIMIT_GRACE))
        # Autoresume off still keeps looking (so the lift is noticed).
        self.t("set", "-g", "@agent_limit_autoresume", "off")
        self.at(NOW)
        self.tick()
        self.assertEqual(self.due(), str(NOW + AP.LIMIT_SWITCH_POLL))
        self.t("set", "-g", "@agent_limit_autoresume", "on")
        # usage.json caught up with the new account: the next tick sends.
        self.usage(account="acct-b", updated_at=NOW + 15)
        self.at(NOW + 20)
        self.tick()
        self.assertEqual(self.stub.panes(AP.LIMIT_RESUME_MSG), [p])

    def test_the_tick_reads_the_live_mark_over_a_stale_file(self):
        p = self.limited(NOW + 86400, "seven_day")         # since NOW - 600
        self.mark(p, NOW + 90000, "seven_day", NOW - 60)   # re-marked; its limit-add was lost
        self.switch(NOW - 300)                             # between the two marks
        self.usage(account="acct-b", updated_at=NOW - 200)
        self.tick()
        self.assertEqual(self.stub.calls, [])              # that switch predates the live limit
        self.assertEqual((self.lim()[0]["since"], self.lim()[0]["resets_at"]), (NOW - 60, NOW + 90000))
        self.assertEqual(self.lim()[0]["account"], "acct-a")   # the account it hit the limit on

    def test_status_and_dry_run_list_the_limited_set(self):
        self.limited(NOW + 3600)
        self.limited(0, "model")
        out = self.run_script("status").stdout
        self.assertIn("not paused", out)
        self.assertIn("rate-limited: 2 agents (auto-resume on)", out)
        self.assertIn("resets ", out)
        self.assertIn("resets unknown", out)
        self.assertIn("attempts 0", out)
        out = self.run_script("dry-run").stdout
        self.assertIn("rate-limited: 2 agents", out)
        self.assertEqual(self.stub.calls, [])


class Units(unittest.TestCase):
    def test_display_never_raises(self):
        # It runs after a press did its work: a tmux/notify.sh timeout must not
        # turn the press into a "pause key error" or skip the limit half.
        calls = []

        def slow(cmd, **kw):
            calls.append(cmd[0])
            raise subprocess.TimeoutExpired(cmd, kw.get("timeout", 0))
        for notify_ok in (True, False):
            with unittest.mock.patch.object(AP.subprocess, "run", side_effect=slow), \
                 unittest.mock.patch.object(AP.os, "access", return_value=notify_ok):
                self.assertIsNone(AP.display("/dev/ttys001", "⏸ paused 1 #a"))
        self.assertEqual(calls, ["tmux", "tmux"])   # list-clients; display-message

    def test_classify(self):
        ok = lambda t, err=False: {"result": {"content": [{"type": "text", "text": t}], "isError": err}}
        self.assertEqual(AP.classify(ok("sent to @a (m:1.0, pane %1)"))[0], "sent")
        self.assertEqual(AP.classify(ok("held for @a (m:1.0, pane %1): draft.\nmore"))[0], "held")
        self.assertEqual(AP.classify(ok("refused: a has no agent session"))[0], "failed")
        self.assertEqual(AP.classify(ok("no pane %9", True))[0], "failed")
        self.assertEqual(AP.classify(ok("NOT CONFIRMED in @a (m:1.0, pane %1): why.", True))[0], "unknown")
        self.assertEqual(AP.classify({"error": {"message": "boom"}}), ("failed", "boom"))

    def test_response_parsing(self):
        sse = 'event: message\nid: 1\ndata: {"jsonrpc":"2.0","method":"x"}\n\ndata: {"jsonrpc":"2.0","id":7,"result":{}}\n\n'
        self.assertEqual(AP.Mcp._response(sse, 7)["id"], 7)
        self.assertEqual(AP.Mcp._response('{"jsonrpc":"2.0","id":3,"result":{"a":1}}', 3)["result"], {"a": 1})
        with self.assertRaises(AP.McpUncertain):
            AP.Mcp._response("", 1)

    def test_sse_multiline_data_and_raw_line_separators(self):
        # One event split over two data: lines (joined with \n), CRLF framing,
        # and raw U+2028 / U+0085 inside a JSON string (JSON.stringify leaves
        # both unescaped), which str.splitlines() would cut.
        text = "line sep\x85nel"
        body = ('event: message\r\ndata: {"jsonrpc":"2.0","id":5,\r\n'
                'data: "result":{"content":[{"type":"text","text":"%s"}]}}\r\n\r\n' % text)
        m = AP.Mcp._response(body, 5)
        self.assertEqual(m["result"]["content"][0]["text"], text)

    def test_resume_bookkeeping_helpers(self):
        self.assertEqual(AP.resume_note({"still_paused": 2}), "2 still paused — press prefix P again to retry")
        self.assertEqual(AP.resume_note({}), "")
        self.assertTrue(AP.resume_reached({"resume": [{"result": "gone"}, {"result": "unknown"}]}))
        self.assertFalse(AP.resume_reached({"resume": [{"result": "gone"}, {"result": "failed"}]}))
        self.assertEqual(AP.resume_status({"result": "unknown"}, None), AP.UNCONFIRMED)
        self.assertEqual(AP.dropped_note({"resume": [{"dropped": True}, {"result": "gone"}]}),
                         "dropped 1 unreachable agent, nothing resumed")
        self.assertEqual(AP.on_key("dropped", b"x"), "close")
        bg, lines = AP.build_frame("dropped", [("a", "m:1.0", AP.GONE)], 100, 24, 0, close_in=2,
                                   note=AP.dropped_note({"resume": [{"dropped": True}]}))
        text = "\n".join(lines)
        self.assertEqual(bg, AP.PEACH)                     # never green
        self.assertTrue(all(r in text for r in AP.block("NOT RESUMED")))
        self.assertIn("dropped 1 unreachable agent", text)
        self.assertEqual(lines[-1].strip(), "closes in 2s · any key to close")

    def test_locate_sessionless_target_by_pane_pid(self):
        panes = {"%7": {"pane_pid": "500", "pane_current_command": "opencode"}}
        t = {"pane_id": "%7", "session_id": "", "pane_pid": "500", "pane_cmd": "opencode", "kind": "opencode"}
        other = (None, "pane now runs something else")
        self.assertEqual(AP.locate(t, panes, {}), ("%7", ""))
        self.assertEqual(AP.locate(dict(t, pane_pid="400"), panes, {}), other)   # renumbered after a restore
        self.assertEqual(AP.locate({"pane_id": "%7", "session_id": "", "kind": "opencode"}, panes, {}),
                         ("%7", ""))                                          # saved before pane_pid
        self.assertEqual(AP.locate(t, {}, {}), (None, "pane gone"))
        # The same shell (same pane_pid) now runs another agent: quit opencode,
        # start claude there; or one that has a session record (2026-10-22 review).
        claude = {"%7": dict(panes["%7"], pane_current_command="2.1.170")}
        self.assertEqual(AP.locate(t, claude, {}), other)
        self.assertEqual(AP.locate(t, {"%7": dict(panes["%7"], pane_current_command="zsh")}, {}), other)
        self.assertEqual(AP.locate(t, panes, {"%7": {"session_id": "sid-x", "kind": "opencode"}}), other)
        # A claude whose version string is its command is still that claude.
        c = dict(t, pane_cmd="2.1.170", kind="claude")
        self.assertEqual(AP.locate(c, claude, {}), ("%7", ""))

    def test_void_is_not_a_failed_resume(self):
        # void_pause's paused.last.json: paused.json + voided_at, no `resume`.
        base = AP.baseline({"paused_at": "T1", "targets": [{}]})
        last = {"paused_at": "T1", "targets": [{}], "voided_at": "T9", "still_paused": 0}
        self.assertTrue(AP.voided(last, base))
        self.assertFalse(AP.voided(dict(last, paused_at="T0"), base))   # an older pause's void
        self.assertFalse(AP.voided({"paused_at": "T1", "resume": []}, base))
        self.assertFalse(AP.voided(last, None))
        self.assertEqual(AP.on_key("voided", b"x"), "close")
        bg, lines = AP.build_frame("voided", [("a", "m:1.0", AP.STOPPED)], 100, 24, 0, close_in=2)
        text = "\n".join(lines)
        self.assertEqual(bg, AP.LAVENDER)                  # neither green nor peach
        self.assertTrue(all(r in text for r in AP.block("VOIDED")))
        self.assertIn("agents stay paused, won't be resumed", text)
        self.assertNotIn("could be reached", text)
        self.assertEqual(lines[-1].strip(), "closes in 2s · any key to close")

    def test_agent_command_fallback(self):
        # grok's pane_current_command is its p_comm cut to 15: a prefix match.
        for c in ("claude", "codex", "2.1.170", "opencode", "grok", "grok-macos-aarc"):
            self.assertTrue(AP.AGENT_CMD.match(c), c)
        for c in ("grok-linux-x86_", "grok-windows-x8"):
            self.assertTrue(AP.AGENT_CMD.match(c), c)
        for c in ("zsh", "sleep", "node", "2.1", "opencode-x", "agent", "xgrok", "grok-mcp-server",
                  "grokker", "grok-helper"):
            self.assertFalse(AP.AGENT_CMD.match(c), c)
        self.assertEqual([AP.cmd_kind(c) for c in ("claude", "2.1.170", "codex", "opencode", "grok-macos-aarc")],
                         ["claude", "claude", "codex", "opencode", "grok"])
        for c in ("copilot", "agy"):
            self.assertTrue(AP.AGENT_CMD.match(c), c)
            self.assertEqual(AP.cmd_kind(c), c)
        for c in ("copilot-cli", "agy-helper", "gh"):
            self.assertFalse(AP.AGENT_CMD.match(c), c)
        self.assertTrue(AP.cswap_blind({"kind": "copilot"}) and AP.cswap_blind({"kind": "agy"}))

    def test_grok_tui_args(self):
        # The shared Grok TUI rule (agent-tab-watcher.sh grok_tui_args, agent-ui).
        for a in ("grok", "/Users/me/.grok/bin/grok", "grok fix the tests", "grok -c", "grok -r",
                  "grok -r 019a-sid", "grok --resume 019a-sid", "grok -w", "grok -w feat fix it",
                  "grok dashboard", "grok -m grok-4 hi", "grok --model=grok-4 sessions-like",
                  "grok -s sessions", "grok --cwd /x", "grok - -c", "grok -- -p",
                  "grok -- help me"):                            # after `--`: prompt text
            self.assertTrue(AP.grok_tui_args(a), a)
        flags = ("grok -p hi", "grok --single hi", "grok --prompt-file x.md", "grok --prompt-json=x",
                 "grok -m grok-4 -p hi", "grok hi -p", "grok -h", "grok --help", "grok -v",
                 "grok --version", "grok --help=all", "grok --version=x",
                 "grok -phi", "grok -p=hi", "grok -hx", "grok -vV")        # glued short flags (v3)
        words = ("grok agent stdio", "grok leader list", "grok worker", "grok help me fix X",
                 "grok mcp add x -- -y srv",                     # `--` only ends option scanning
                 "grok sessions", "grok -r sessions", "grok -w mcp list", "grok --cwd /x models",
                 "grok --model grok-4 usage", "grok v", "grok disk-usage", "grok login")
        for a in flags + words:
            self.assertFalse(AP.grok_tui_args(a), a)
        # A session record (quotes lost: `grok "help me fix X"`) overrides a
        # subcommand word, never a flag.
        for a in words:
            self.assertTrue(AP.grok_tui_args(a, recorded=True), a)
        for a in flags:
            self.assertFalse(AP.grok_tui_args(a, recorded=True), a)

    def test_opencode_tui_args(self):
        # Same table as the watcher's opencode_tui_args (test_opencode_watcher).
        for a in ("opencode", "/opt/homebrew/bin/opencode", "opencode --port 0 -c",
                  "opencode -s ses_abc", "opencode ~/code/proj", "opencode --mini",
                  "opencode -m openai/gpt-5 --agent build", "opencode pr 12", "opencode -- serve"):
            self.assertTrue(AP.opencode_tui_args(a), a)
        for a in ("opencode serve", "opencode --port 4096 serve", "opencode web", "opencode mcp list",
                  "opencode debug config", "opencode run hi", "opencode attach http://127.0.0.1:4096",
                  "opencode -m a/b run hi", "opencode export ses_x", "opencode --log-level INFO serve"):
            self.assertFalse(AP.opencode_tui_args(a), a)

    # -- the popup: pure frame + key handling ---------------------------------
    def frame(self, mode, items, cols=100, rows=30, elapsed=5, **kw):
        bg, lines = AP.build_frame(mode, items, cols, rows, elapsed, **kw)
        self.assertEqual(len(lines), rows)
        self.assertTrue(all(len(l) == cols for l in lines), [len(l) for l in lines])
        return bg, lines, "\n".join(lines)

    def contains_block(self, text, word):
        return all(r in text for r in AP.block(word))

    def test_pause_frame_while_pausing(self):
        items = [("tmux/a", "main:1.0", AP.PAUSING), ("tmux/b", "main:2.0", AP.STOPPED),
                 ("tmux/c", "main:3.0", AP.HELD)]
        bg, lines, text = self.frame("pause", items, elapsed=65)
        self.assertEqual(bg, AP.PEACH)
        self.assertTrue(self.contains_block(text, "PAUSING"))
        self.assertIn("%s stopping all agents… 1 of 3 stopped · 1:05" % AP.SPINNER[0], text)
        self.assertIn("tmux/a", text)
        self.assertIn("main:3.0", text)
        self.assertIn(AP.SPINNER[0] + " " + AP.HELD, text)
        self.assertIn(AP.SPINNER[0] + " " + AP.PAUSING, text)
        self.assertNotIn(AP.SPINNER[0] + " " + AP.STOPPED, text)
        _, _, text = self.frame("pause", items, elapsed=65, spin=3)
        self.assertIn(AP.SPINNER[3] + " " + AP.PAUSING, text)
        self.assertEqual(lines[-1].strip(), AP.PAUSE_FOOT)
        self.assertNotIn("still working", text)

    def test_pause_frame_flips_to_safe_to_close(self):
        items = [("a", "m:1.0", AP.STOPPED), ("b", "m:2.0", AP.GONE), ("c", "m:3.0", AP.FAILED)]
        bg, _, text = self.frame("pause", items)
        self.assertEqual(bg, AP.GREEN)
        self.assertTrue(self.contains_block(text, "SAFE TO CLOSE"))
        self.assertIn("nothing still working — safe to close the lid", text)
        _, _, text = self.frame("pause", items[:1])
        self.assertIn("all 1 stopped", text)

    def test_still_working_after_three_minutes(self):
        items = [("slowpoke", "m:1.0", AP.PAUSING), ("b", "m:2.0", AP.STOPPED)]
        _, _, text = self.frame("pause", items, elapsed=AP.STILL_AFTER)
        self.assertIn("still working: slowpoke — close anyway or wait", text)

    def test_banner_wraps_then_degrades_on_small_popups(self):
        items = [("a", "m:1.0", AP.STOPPED)]
        _, _, text = self.frame("pause", items, cols=60, rows=20)      # SAFE TO CLOSE is 77 wide
        self.assertTrue(self.contains_block(text, "CLOSE"))
        self.assertFalse(self.contains_block(text, "SAFE TO CLOSE"))
        _, _, text = self.frame("pause", items, cols=20, rows=8)
        self.assertNotIn("█", text)
        self.frame("pause", items, cols=10, rows=3)                     # no crash at the floor

    def test_many_items_are_cut_with_a_count(self):
        items = [("agent %d" % i, "m:%d.0" % i, AP.PAUSING) for i in range(30)]
        _, lines, text = self.frame("pause", items, rows=20)
        self.assertRegex(text, r"\+\d+ more")
        self.assertEqual(lines[-1].strip(), AP.PAUSE_FOOT)

    def test_resume_frame_and_note(self):
        items = [("a", "m:1.0", AP.RESUMED), ("b", "m:2.0", AP.WORKING), ("c", "m:3.0", AP.GONE)]
        bg, lines, text = self.frame("resume", items, close_in=3)
        self.assertEqual(bg, AP.GREEN)
        self.assertTrue(self.contains_block(text, "RESUMED"))
        self.assertIn("2 of 3 agents told", text)
        self.assertEqual(lines[-1].strip(), "closes in 3s · any key to close")
        _, _, text = self.frame("pause", items[:1], note="pause key busy — press Enter again")
        self.assertIn("press Enter again", text)

    def test_row_statuses(self):
        row = lambda st="": {"agent_state": st}
        ps = AP.pause_status   # its second argument: the window's stopped_for_pause
        self.assertEqual(ps({"result": "sent"}, False), AP.PAUSING)
        self.assertEqual(ps({"result": "held"}, False), AP.HELD)
        self.assertEqual(ps({"result": "held"}, True), AP.STOPPED)
        self.assertEqual(ps({"result": "sent"}, None), AP.GONE)
        self.assertEqual(ps({"result": "sent"}, AP.UNKNOWN), AP.UNKNOWN)   # never a guessed stop
        self.assertNotIn(AP.UNKNOWN, AP.SETTLED)
        self.assertEqual(ps({"result": "failed"}, False), AP.FAILED)
        self.assertEqual(ps({"result": "unidentified"}, None), AP.NOT_SENT)
        rs = AP.resume_status
        self.assertEqual(rs({"result": "sent"}, row("idle")), AP.RESUMED)
        self.assertEqual(rs({"result": "sent"}, row("running")), AP.WORKING)
        self.assertEqual(rs({"result": "held"}, row("idle")), AP.HELD)
        self.assertEqual(rs({"result": "gone"}, None), AP.GONE)
        self.assertEqual(rs({"result": "failed"}, row("idle")), AP.FAILED)

    def test_only_no_such_window_reads_gone(self):
        # A code-2 batch line is "gone" only when agent-status says no such
        # window; any other error (an unknown verdict from a drifted binary,
        # a missing line) is UNKNOWN, never a settled row (no SAFE TO CLOSE).
        out = ("0\t1\tstopped\n1\t0\tturn running\n2\t\tno such window: %3\n"
               "2\t\tunknown verdict stopped_for_pause\n")
        with unittest.mock.patch.object(AP, "agent_status", return_value=out):
            stops = AP.pause_stops(["%1", "%2", "%3", "%4", "%5"])
        self.assertEqual(stops, {"%1": True, "%2": False, "%3": None})
        prog = {"mode": "pause", "targets": [{"pane_id": "%%%d" % i, "result": "sent"} for i in range(1, 6)]}
        self.assertEqual([s for _l, _loc, s in AP.progress_items(prog, stops)],
                         [AP.STOPPED, AP.PAUSING, AP.GONE, AP.UNKNOWN, AP.UNKNOWN])

    def test_keys(self):
        k = AP.on_key
        self.assertEqual(k("pause", b"\r"), "resume")
        self.assertEqual(k("pause", b"\n"), "resume")
        self.assertEqual(k("pause", b"\x1b"), "close")
        for stray in (b"x", b" ", b"q", b"\x1b[A", b"\x1b[I", b"\x7f", b""):
            self.assertIsNone(k("pause", stray), stray)
        for any_key in (b"x", b"\r", b"\x1b"):
            self.assertEqual(k("resumed", any_key), "close")
        self.assertIsNone(k("resumed", b""))

    def test_state_gone(self):
        st = {"paused_at": "T1", "targets": [{"pane_id": "%1"}, {"pane_id": "%2"}]}
        base = AP.baseline(st)
        self.assertEqual(base, ("T1", 0))
        self.assertFalse(AP.state_gone(base, st))
        self.assertTrue(AP.state_gone(base, None))
        self.assertTrue(AP.state_gone(base, dict(st, targets=[])))
        self.assertTrue(AP.state_gone(base, dict(st, paused_at="T2")))   # a newer pause
        # A partial resume elsewhere leaves a retry set: same pause, one more attempt.
        partial = dict(st, targets=st["targets"][1:], resume_attempts=1)
        self.assertTrue(AP.state_gone(base, partial))
        self.assertFalse(AP.state_gone(AP.baseline(partial), partial))

    def test_popup_size(self):
        self.assertEqual(AP.popup_size(200, 50), (140, 30))
        self.assertEqual(AP.popup_size(80, 24), (60, 16))
        self.assertEqual(AP.popup_size(50, 12), (50, 12))

    # -- popup_geometry: centre on the WezTerm tab ------------------------------
    @staticmethod
    def pane(tty, left, cols, top=0, rows=74, tab=0, window=0):
        return {"window_id": window, "tab_id": tab, "pane_id": left, "tty_name": tty,
                "left_col": left, "top_row": top, "size": {"cols": cols, "rows": rows}}

    def test_geometry_sidebar_right(self):
        # The live layout: tmux 0..236, divider 237, sidebar 238..271.
        wez = [self.pane("/dev/ttys000", 0, 237), self.pane("/dev/ttys018", 238, 34)]
        w, h, x, y = AP.popup_geometry(237, 74, "/dev/ttys000", wez)
        self.assertEqual((w, x, y), (190, 41, "C"))        # tab centre 136
        self.assertEqual(x + w / 2, 136)
        self.assertEqual(h, AP.popup_size(237, 74)[1])

    def test_geometry_sidebar_left(self):
        wez = [self.pane("/dev/ttys018", 0, 34), self.pane("/dev/ttys000", 35, 237)]
        w, h, x, y = AP.popup_geometry(237, 74, "/dev/ttys000", wez)
        self.assertEqual((w, x, y), (190, 6, "C"))         # 136 - 35 = 101 in client coords
        self.assertEqual(x + w / 2, 101)

    def test_geometry_no_sidebar_or_other_tabs_is_centred(self):
        alone = [self.pane("/dev/ttys000", 0, 237),
                 self.pane("/dev/ttys018", 0, 100, tab=1)]   # another tab does not count
        self.assertEqual(AP.popup_geometry(237, 74, "/dev/ttys000", alone),
                         AP.popup_size(237, 74) + ("C", "C"))

    def test_geometry_too_wide_sidebar_stays_inside(self):
        wez = [self.pane("/dev/ttys000", 0, 100), self.pane("/dev/ttys018", 101, 199)]
        w, h, x, y = AP.popup_geometry(100, 74, "/dev/ttys000", wez)
        self.assertEqual((w, x), (60, 40))                 # minimum width, flush right
        self.assertLessEqual(x + w, 100)

    def test_geometry_client_not_found_or_bad_data_is_centred(self):
        centred = AP.popup_size(237, 74) + ("C", "C")
        wez = [self.pane("/dev/ttys018", 238, 34)]
        self.assertEqual(AP.popup_geometry(237, 74, "/dev/ttys000", wez), centred)
        self.assertEqual(AP.popup_geometry(237, 74, "/dev/ttys000", []), centred)
        broken = [{"tty_name": "/dev/ttys000", "window_id": 0, "tab_id": 0}]
        self.assertEqual(AP.popup_geometry(237, 74, "/dev/ttys000", broken), centred)
        self.assertEqual(AP.popup_geometry(237, 74, "/dev/ttys000", [None, "x"]), centred)

    def test_geometry_stacked_vertically(self):
        wez = [self.pane("/dev/ttys000", 0, 140, top=0, rows=40),
               self.pane("/dev/ttys018", 0, 140, top=41, rows=20)]
        w, h, x, y = AP.popup_geometry(140, 40, "/dev/ttys000", wez)
        self.assertEqual(x, "C")
        self.assertEqual((h, y), (19, 40))                 # top 21, numeric -y = bottom
        self.assertLessEqual(y, 40)

    def test_wezterm_cli_never_auto_starts_a_mux(self):
        from unittest import mock
        seen = []

        def fake_run(argv, **kw):
            seen.append(argv)
            return subprocess.CompletedProcess(argv, 0, stdout="[]", stderr="")
        env = {k: v for k, v in os.environ.items() if k != "AGENT_PAUSE_WEZTERM"}
        with mock.patch.dict(os.environ, env, clear=True), \
             mock.patch("shutil.which", return_value="/fake/wezterm"), \
             mock.patch.object(AP.subprocess, "run", side_effect=fake_run):
            self.assertEqual(AP.wezterm_panes(), [])
        self.assertEqual(seen, [["/fake/wezterm", "cli", "--no-auto-start", "list", "--format", "json"]])

    def test_press_alive(self):
        self.assertTrue(AP.press_alive("1-%d" % os.getpid()))
        dead = subprocess.Popen(["/usr/bin/true"])
        dead.wait()
        self.assertFalse(AP.press_alive("1-%d" % dead.pid))
        self.assertTrue(AP.press_alive("garbage"))         # unparseable: assume alive

    def test_wezterm_panes_reads_an_injected_file(self):
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            json.dump([self.pane("/dev/ttys000", 0, 10)], f)
        self.addCleanup(os.unlink, f.name)
        old = os.environ.get("AGENT_PAUSE_WEZTERM")
        try:
            os.environ["AGENT_PAUSE_WEZTERM"] = f.name
            self.assertEqual(AP.wezterm_panes()[0]["tty_name"], "/dev/ttys000")
            os.environ["AGENT_PAUSE_WEZTERM"] = "off"
            self.assertIsNone(AP.wezterm_panes())
        finally:
            if old is None:
                os.environ.pop("AGENT_PAUSE_WEZTERM", None)
            else:
                os.environ["AGENT_PAUSE_WEZTERM"] = old

    # -- sending: progress rows and what follows -------------------------------
    def test_progress_items_and_after_sending(self):
        prog = {"mode": "pause", "targets": [
            {"label": "a", "location": "m:1.0", "pane_id": "%1", "result": "sending"},
            {"label": "b", "location": "m:2.0", "pane_id": "%2", "result": "sent"},
            {"label": "c", "location": "m:3.0", "pane_id": "%3", "result": "failed"},
            {"label": "d", "location": "m:4.0", "result": "unidentified"},
            {"label": "e", "location": "m:5.0", "pane_id": "%5", "result": "sent"}]}
        # pause rows read pause_stops(); %5 missing = agent-status failed
        self.assertEqual([s for _, _, s in AP.progress_items(prog, {"%2": False})],
                         [AP.SENDING, AP.PAUSING, AP.FAILED, AP.NOT_SENT, AP.UNKNOWN])
        rprog = {"mode": "resume", "targets": [
            {"label": "a", "resume_pane": "%1", "result": "sending"},
            {"label": "b", "resume_pane": None, "result": "gone"}]}
        self.assertEqual([s for _, _, s in AP.progress_items(rprog, {})], [AP.SENDING, AP.GONE])
        self.assertEqual(AP.after_sending({"mode": "pause", "outcome": "paused"}), "pause")
        self.assertEqual(AP.after_sending({"mode": "pause", "outcome": "failed"}), "notpaused")
        self.assertEqual(AP.after_sending({"mode": "resume", "outcome": "resumed"}), "resumed")
        self.assertEqual(AP.after_sending({"mode": "resume", "outcome": "not_resumed"}), "dropped")
        self.assertEqual(AP.after_sending({"mode": "resume", "outcome": "failed"}), "dropped")

    def test_sending_and_not_paused_frames(self):
        items = [("a", "m:1.0", AP.SENDING), ("b", "m:2.0", AP.PAUSING)]
        bg, lines = AP.build_frame("pause", items, 100, 24, 3, sending=True, spin=1)
        text = "\n".join(lines)
        self.assertEqual(bg, AP.PEACH)
        self.assertIn("sending PAUSE to 2 agents… 1 of 2 done", text)
        self.assertIn(AP.SPINNER[1] + " " + AP.SENDING, text)
        self.assertEqual(lines[-1].strip(), AP.SENDING_FOOT)
        bg, lines = AP.build_frame("resume", [("a", "m:1.0", AP.SENDING)], 100, 24, 0, sending=True)
        self.assertEqual(bg, AP.GREEN)
        self.assertIn("sending RESUME to 1 agent… 0 of 1 done", "\n".join(lines))
        self.assertIn(AP.SPINNER[0] + " " + AP.SENDING, "\n".join(lines))
        bg, lines = AP.build_frame("notpaused", [("a", "m:1.0", AP.FAILED)], 100, 24, 0,
                                   note="pause failed: no agent took the message")
        text = "\n".join(lines)
        self.assertEqual(bg, AP.PEACH)
        self.assertTrue(all(r in text for r in AP.block("NOT PAUSED")))
        self.assertIn("nothing is paused", text)
        self.assertIn("no agent took the message", text)
        self.assertEqual(lines[-1].strip(), "any key to close")
        self.assertEqual(AP.on_key("sending", b"\r"), None)    # Enter would race delivery
        self.assertEqual(AP.on_key("sending", b"x"), None)
        self.assertEqual(AP.on_key("sending", b"\x1b"), "close")
        self.assertEqual(AP.on_key("notpaused", b"x"), "close")

    def test_popup_cmd_carries_overrides_not_the_token(self):
        old = dict(os.environ)
        try:
            os.environ["TMUX_MCP_TOKEN_FILE"] = "/x/token"
            os.environ["AGENT_PAUSE_STATE_DIR"] = "/x/state dir"
            cmd = AP.popup_cmd("pause")
        finally:
            os.environ.clear()
            os.environ.update(old)
        self.assertIn("TMUX_MCP_TOKEN_FILE=/x/token", cmd)
        self.assertIn("'AGENT_PAUSE_STATE_DIR=/x/state dir'", cmd)
        self.assertTrue(cmd.endswith(" watch pause"))

    def test_swap_rule_needs_all_four(self):
        t = {"type": "seven_day", "since": 1000, "resets_at": 99999, "account": "a"}
        u = {"account": "b", "updated_at": 1200, "fetched_at": 0,
             "session_locked": True, "session_used": 40, "weekly_locked": False, "weekly_used": 30,
             "scoped_locked": True, "scoped_used": 100}
        E = lambda t=t, seq=1100, u=u: AP.limit_eligible(t, 2000, seq, u)
        self.assertEqual(E(), "switch")
        self.assertEqual(E(seq=900), "")                         # the switch came before the limit
        self.assertEqual(E(u=dict(u, updated_at=1050)), "")      # usage.json not newer than it
        self.assertEqual(E(u=dict(u, account="a")), "")          # still the same account
        self.assertEqual(E(u=dict(u, weekly_locked=True)), "")   # that account's week locked too
        # Right after a switch every *_locked reads false (cswap's reading is
        # adopted with the flags reset), so the window's own use decides...
        self.assertEqual(E(u=dict(u, weekly_used=100)), "")      # an exhausted account
        # ...or, with no reading, our own fetch after the switch.
        self.assertEqual(E(u=dict(u, weekly_used=None)), "")
        self.assertEqual(E(u=dict(u, weekly_used=None, fetched_at=1150)), "switch")
        # Each type reads its own window's family.
        self.assertEqual(E(t=dict(t, type="five_hour")), "")
        self.assertEqual(E(t=dict(t, type="five_hour"), u=dict(u, session_locked=False)), "switch")
        self.assertEqual(E(t=dict(t, type="seven_day_opus")), "")             # scoped: locked, 100%
        self.assertEqual(E(t=dict(t, type="seven_day_opus"), u=dict(u, scoped_locked=False)), "")
        no_scoped = dict(u, scoped_used=None)                    # no scoped reading: the week's
        self.assertEqual(E(t=dict(t, type="seven_day_sonnet"), u=no_scoped), "switch")
        self.assertEqual(E(t=dict(t, type="seven_day_sonnet"), u=dict(no_scoped, weekly_used=100)), "")
        self.assertEqual(E(t=dict(t, type="overage")), "switch")
        self.assertEqual(E(t=dict(t, type="codex")), "")         # codex: the clock only
        self.assertEqual(E(t=dict(t, kind="grok")), "")          # grok: cswap is Claude's only
        self.assertEqual(E(t=dict(t, type="grok")), "")
        self.assertEqual(E(t=dict(t, resets_at=0)), "")          # model limits: never
        self.assertEqual(E(t=dict(t, account=None)), "")         # whose limit it was is unknown
        self.assertEqual(AP.limit_eligible(t, 99999 + AP.LIMIT_GRACE, 0, {}), "reset")
        self.assertEqual(AP.limit_eligible(t, 99999 + AP.LIMIT_GRACE - 1, 0, {}), "")
        self.assertEqual(AP.limit_eligible(dict(t, lifted_at=5), 0, 0, {}), "lifted")

    # -- the pool: pure rules -------------------------------------------------
    P_NOW = 2_000_000_000
    SLOTS = {"1": "one@x/org-1", "2": "two@x/org-2"}

    def sw(self, active="1", mtime=None, override="", reserve=None):
        return {"active": active, "slots": dict(self.SLOTS), "reserve": {"1": 5.0} if reserve is None else reserve,
                "mtime": self.P_NOW - 3600 if mtime is None else mtime, "override": override}

    def pool_usage(self, w1=None, w2=None, state="ok", updated=None, session=None, **kw):
        n = self.P_NOW
        mem = lambda slot, d: dict({"slot": slot, "used": 50, "resets_at": n + 86400, "as_of": n - 30}, **(d or {}))
        u = {"account": self.SLOTS["2"], "state": state, "updated_at": n - 30 if updated is None else updated,
             "weekly_used": 100, "weekly_locked": False,
             "weekly_pace": {"scope": "pool", "window_minutes": 10080,
                             "members": [mem("1", dict({"cap": 95}, **(w1 or {}))), mem("2", w2)]}}
        if session is not None:
            u["session_pace"] = {"scope": "account", "window_minutes": 300, "members": session}
        u.update(kw)
        return u

    def target(self, **kw):
        return dict({"kind": "claude", "type": "seven_day", "since": self.P_NOW - 3600,
                     "resets_at": self.P_NOW + 40 * 3600, "account": self.SLOTS["2"]}, **kw)

    def test_pool_reserve_cap_and_override(self):
        n, t = self.P_NOW, self.target()
        E = lambda u, sw=None: AP.pool_eligible(t, n, u, sw or self.sw())
        self.assertEqual(E(self.pool_usage({"used": 99})), "")            # fresh 99 at cap 95
        self.assertEqual(E(self.pool_usage({"used": 94})), "")            # 1 under the cap: no headroom
        self.assertEqual(E(self.pool_usage({"used": 93})), "pool")        # cap - 2
        ov = self.sw(override="1")                                        # chosen inside its reserve
        self.assertEqual(E(self.pool_usage({"used": 99}), ov), "")        # 99 vs 98 still not free
        self.assertEqual(E(self.pool_usage({"used": 98}), ov), "pool")
        self.assertEqual(AP.limit_eligible(t, n, 0, self.pool_usage({"used": 93}), self.sw()), "pool")
        self.assertEqual(AP.limit_eligible(t, n, 0, self.pool_usage({"used": 93})), "")   # no sw: old rules

    def test_pool_limited_account_active_is_the_clock_rule(self):
        n, t = self.P_NOW, self.target()
        u = self.pool_usage(w2={"resets_at": n - 1000, "used": 100})    # its own window, still full
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw(active="2")), "")
        self.assertEqual(AP.limit_eligible(t, n, 0, u, self.sw(active="2")), "")
        self.assertEqual(AP.limit_eligible(t, t["resets_at"] + AP.LIMIT_GRACE, 0, u, self.sw(active="2")), "reset")
        # Read empty again: that is the early rule's, not the pool's.
        u0 = self.pool_usage(w2={"resets_at": n - 1000, "used": 0}, endpoint_at=n - 30)
        self.assertEqual(AP.pool_eligible(t, n, u0, self.sw(active="2")), "")
        self.assertEqual(AP.limit_eligible(t, n, 0, u0, self.sw(active="2")), "early")

    def test_early_reset_on_the_limited_account(self):
        # 2026-12-07: the limited account (in use) read 0% hours before resets_at.
        n, t = self.P_NOW, self.target()
        E = lambda u, sw=None, now=n, tt=t: AP.early_eligible(tt, now, u, sw or self.sw(active="2"))
        U = lambda w2, ep=n - 30, **kw: self.pool_usage(w2=w2, endpoint_at=ep, **kw)
        self.assertEqual(E(U({"used": 0})), "early")
        self.assertEqual(AP.limit_eligible(t, n, 0, U({"used": 0}), self.sw(active="2")), "early")
        self.assertEqual(E(U({"used": 98})), "early")                            # cap 100 - 2
        self.assertEqual(E(U({"used": 99})), "")                                 # no headroom
        self.assertEqual(E(U({"used": 100})), "")
        # Only a fresh ENDPOINT reading from after the limit proves it; the
        # active member's as_of is the render time and proves nothing.
        self.assertEqual(E(U({"used": 0}, ep=t["since"] - 5)), "")
        self.assertEqual(E(U({"used": 0}, ep=None)), "")
        self.assertEqual(E(U({"used": 0}, ep=n - AP.USAGE_FRESH - 5)), "")
        self.assertEqual(E(U({"used": 0}, state="error")), "")
        self.assertEqual(E(U({"used": 0}, updated=n - AP.USAGE_FRESH - 5)), "")
        self.assertEqual(E(U({"used": None})), "")
        # usage.json's root must describe the limited account (it lags a switch).
        self.assertEqual(E(U({"used": 0}, account=self.SLOTS["1"])), "")
        # Opus/sonnet: the scoped window published is another model's.
        self.assertEqual(E(U({"used": 0}), tt=dict(t, type="seven_day_opus")), "")
        self.assertEqual(E(U({"used": 0}), tt=dict(t, type="seven_day_sonnet")), "")
        # Within LIMIT_MATCH of resets_at: the member may have rolled at its own reset.
        r = t["resets_at"]
        late = lambda: U({"used": 0}, ep=r - 300, updated=r - 300)
        self.assertEqual(E(late(), now=r - AP.LIMIT_MATCH), "")
        self.assertEqual(E(late(), now=r - AP.LIMIT_MATCH - 1), "early")
        # Not the account in use (the pool rule's), nor inside a switch's settle.
        self.assertEqual(E(U({"used": 0}), self.sw(active="1")), "")
        self.assertEqual(E(U({"used": 0}), self.sw(active="2", mtime=n - 10)), "")
        # At or after resets_at it is the clock rule's (Claude's native continue first).
        self.assertEqual(E(U({"used": 0}), now=t["resets_at"]), "")
        # A five_hour limit needs its own session member: a free week is not enough.
        t5 = dict(t, type="five_hour")
        self.assertEqual(E(U({"used": 0}), tt=t5), "")
        sess = [{"slot": "2", "used": 100, "resets_at": n + 3600, "as_of": n - 30}]
        self.assertEqual(E(U({"used": 0}, session=sess), tt=t5), "")
        sess = [{"slot": "2", "used": 3, "resets_at": n + 3600, "as_of": n - 30}]
        self.assertEqual(E(U({"used": 0}, session=sess), tt=t5), "early")
        self.assertEqual(E(U({"used": 100}, session=sess), tt=t5), "")   # week still full
        # Codex and grok never.
        self.assertEqual(E(U({"used": 0}), tt=dict(t, type="codex")), "")
        self.assertEqual(E(U({"used": 0}), tt=dict(t, kind="grok")), "")

    def test_early_poll_while_the_limited_account_is_in_use(self):
        n, t = self.P_NOW, self.target()
        u = self.pool_usage({"used": 100, "resets_at": n + 90000}, {"used": 100, "resets_at": t["resets_at"]})
        self.assertEqual(AP.pool_due(t, n, u, self.sw(active="2")), n + AP.LIMIT_EARLY_POLL)
        # Just switched back to it: not before the switch settles (poll is later anyway).
        self.assertEqual(AP.pool_due(t, n, u, self.sw(active="2", mtime=n)), n + AP.LIMIT_EARLY_POLL)
        # Another account in use: no early poll (its reset is the pool's moment).
        self.assertEqual(AP.pool_due(t, n, u, self.sw(active="1")), n + 90000 + AP.POOL_GRACE)
        # Past resets_at (or within LIMIT_MATCH of it): the clock rule has it.
        self.assertIsNone(AP.pool_due(t, t["resets_at"], u, self.sw(active="2")))
        self.assertIsNone(AP.pool_due(t, t["resets_at"] - AP.LIMIT_MATCH, u, self.sw(active="2")))
        # Opus/sonnet: no early rule, so no early poll.
        self.assertNotEqual(AP.pool_due(dict(t, type="seven_day_opus"), n, u, self.sw(active="2")),
                            n + AP.LIMIT_EARLY_POLL)

    def test_pool_five_hour_needs_weekly_headroom_too(self):
        # The publisher's real shapes (usage.json, 2026-11-02): it never pools
        # the session window. With weekly-only slot 1 active, session_pace is
        # null; with slot 2 active it is {scope: account, members: [slot 2]}.
        n, t = self.P_NOW, self.target(type="five_hour", resets_at=self.P_NOW + 3000)
        E = lambda u: AP.pool_eligible(t, n, u, self.sw())
        slot2_only = [{"slot": "2", "used": 100, "resets_at": n + 3000, "as_of": n - 30}]
        for shape in ({"session_pace": None}, {"session": slot2_only}):
            self.assertEqual(E(self.pool_usage({"used": 40}, **shape)), "pool", shape)
            self.assertEqual(E(self.pool_usage({"used": 94}, **shape)), "", shape)   # into slot 1's reserve
            self.assertEqual(E(self.pool_usage({"used": 100}, **shape)), "", shape)
        nulls = [{"slot": "1", "used": None, "resets_at": None, "as_of": n - 30}]
        self.assertEqual(E(self.pool_usage({"used": 40}, session=nulls)), "pool")
        # A slot that does publish a session window must have it free.
        spent = [{"slot": "1", "used": 100, "resets_at": n + 600, "as_of": n - 30}]
        self.assertEqual(E(self.pool_usage({"used": 40}, session=spent)), "")
        s7 = self.target()
        self.assertEqual(AP.pool_eligible(s7, n, self.pool_usage({"used": 40}, session=spent), self.sw()), "")
        self.assertEqual(AP.pool_eligible(s7, n, self.pool_usage({"used": 40}), self.sw()), "pool")

    def test_pool_five_hour_waits_for_usage_written_since_the_switch(self):
        # Right after a switch session_pace still describes the old slot: no
        # session member for the new one proves nothing yet.
        n, t = self.P_NOW, self.target(type="five_hour", resets_at=self.P_NOW + 3000)
        slot2_only = [{"slot": "2", "used": 100, "resets_at": n + 3000, "as_of": n - 30}]
        u = self.pool_usage({"used": 40}, session=slot2_only, updated=n - 100)
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw(mtime=n - 60)), "")       # usage older than it
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw(mtime=n - 3600)), "pool")
        self.assertEqual(AP.pool_eligible(self.target(), n, u, self.sw(mtime=n - 60)), "pool")   # weekly: as before

    def test_pool_due_switch_poll_stops(self):
        # The "free but not active" poll: bounded from a stable anchor (never
        # the reading's as_of, which cswap moves every minute), and only for
        # a slot with every window the target needs.
        n, P = self.P_NOW, AP.LIMIT_SWITCH_POLL
        sw = self.sw(active="1", mtime=n - 7200)
        weekly = self.target(account=self.SLOTS["1"], since=n - 600, resets_at=n + 3 * 86400)
        opus = dict(weekly, type="seven_day_opus")
        for now in range(n - 500, n + 7200, 120):
            u = self.pool_usage({"used": 100, "resets_at": n + 3 * 86400},
                                {"used": 30, "as_of": now - 60, "resets_at": n + 6 * 86400}, updated=now - 30,
                                scoped_pace={"scope": "pool", "window_minutes": 10080, "members": [
                                    {"slot": "1", "used": 100, "resets_at": n + 3 * 86400, "as_of": now - 60},
                                    {"slot": "2", "used": 100, "resets_at": n + 5 * 86400, "as_of": now - 60}]})
            self.assertNotEqual(AP.pool_due(opus, now, u, sw), now + P, now - n)   # slot 2's opus is spent
            due = AP.pool_due(weekly, now, u, sw)
            if now < weekly["since"] + AP.LIMIT_SWITCH_WAIT:
                self.assertEqual(due, now + P, now - n)                              # cswap may switch
            else:
                # Back to the slow early-reset poll: the limited slot 1 is in use.
                self.assertEqual(due, now + AP.LIMIT_EARLY_POLL, now - n)

    def test_limit_sync_fills_an_account_as_limit_add_would(self):
        # limit-add refused to guess inside a switch's settle window: a
        # re-mark must not store the new active slot it ruled out.
        n = self.P_NOW
        t = {"kind": "claude", "type": "seven_day", "since": n - 900, "resets_at": n + 86400}
        row = {"agent_limit": "%d seven_day %d" % (n + 90000, n), "agent_limit_lifted": "", "pane_id": "%1"}
        AP.limit_sync(t, row, {"account": self.SLOTS["1"]}, self.sw(active="1", mtime=n - 10))
        self.assertEqual(t.get("account"), self.SLOTS["2"])

    def test_locate_by_the_same_live_pid_even_once_it_has_a_session(self):
        panes = {"%7": {"pane_pid": "500", "pane_current_command": "sleep"}}
        t = {"pane_id": "%7", "session_id": "", "pid": 900, "pane_pid": "500", "kind": "claude"}
        self.assertEqual(AP.locate(t, panes, {"%7": {"pid": 900, "session_id": ""}}), ("%7", ""))
        self.assertEqual(AP.locate(t, panes, {"%7": {"pid": 900, "session_id": "sid-later"}}), ("%7", ""))
        self.assertEqual(AP.locate(t, panes, {"%7": {"pid": 901, "session_id": "sid-x"}}),
                         (None, "pane now runs something else"))

    def test_switch_rule_five_hour_needs_the_new_accounts_week(self):
        # swap_freed: no session reading on weekly-only slot 1 proves nothing
        # about its week, which must be under its (reserve) cap too.
        t = {"kind": "claude", "type": "five_hour", "since": 1000, "resets_at": 99999, "account": "a"}
        u = {"account": "b", "updated_at": 1200, "fetched_at": 1150, "session_locked": False, "session_used": None,
             "weekly_locked": False, "weekly_used": 94, "session_pace": None,
             "weekly_pace": {"members": [{"slot": "1", "used": 94, "cap": 95, "active": True}]}}
        E = lambda u: AP.limit_eligible(t, 2000, 1100, u, self.sw())
        self.assertEqual(E(u), "")                                # 94 of a 95 cap
        self.assertEqual(E(dict(u, weekly_used=93)), "switch")
        self.assertEqual(E(dict(u, weekly_used=None, fetched_at=1050)), "")   # no week reading since the switch

    def test_limit_account_is_the_slot_that_hit_it(self):
        n, sw = self.P_NOW, self.sw(active="1", mtime=self.P_NOW - 10)   # cswap switched 10 s ago
        r2 = n + 40 * 3600
        u = self.pool_usage({"resets_at": n + 7 * 86400}, {"resets_at": r2 + 1, "used": 100}, account=self.SLOTS["2"])
        t = {"type": "seven_day", "since": n, "resets_at": r2}
        self.assertEqual(AP.limit_account(t, u, sw), self.SLOTS["2"])               # by its reset
        self.assertEqual(AP.limit_account(dict(t, resets_at=r2 + 1000), u, sw), self.SLOTS["2"])   # settling
        late = self.sw(active="1", mtime=n - AP.SWITCH_SETTLE - 1)
        self.assertEqual(AP.limit_account(dict(t, resets_at=r2 + 1000), u, late), self.SLOTS["1"])
        self.assertEqual(AP.limit_account(t, u, late), self.SLOTS["2"])             # the reset still decides
        self.assertEqual(AP.limit_account(t, {"account": "x"}, {}), "x")            # no cswap: usage.json

    def test_pool_trusts_only_fresh_readings_from_after_the_limit(self):
        n, t = self.P_NOW, self.target()
        E = lambda u: AP.pool_eligible(t, n, u, self.sw())
        self.assertEqual(E(self.pool_usage({"used": 10, "as_of": t["since"] - 5})), "")   # before the limit
        self.assertEqual(E(self.pool_usage({"used": 10, "as_of": n - AP.USAGE_FRESH - 5})), "")
        self.assertEqual(E(self.pool_usage({"used": 10}, state="error")), "")
        self.assertEqual(E(self.pool_usage({"used": 10}, updated=n - AP.USAGE_FRESH - 5)), "")
        # ...but a reset is a reset, stale or not, if the reading is from that window.
        r = n - AP.POOL_GRACE
        self.assertEqual(E(self.pool_usage({"used": 99, "resets_at": r, "as_of": r - 3600}, state="error")), "pool")
        self.assertEqual(E(self.pool_usage({"used": 99, "resets_at": r + 1, "as_of": r - 3600}, state="error")), "")
        self.assertEqual(E(self.pool_usage({"used": 99, "resets_at": r, "as_of": r - 8 * 86400})), "")
        self.assertEqual(E(self.pool_usage({"used": 10}, updated=n - AP.USAGE_DEAD - 5)), "")   # dead publisher

    def test_pool_waits_for_the_switch_to_settle(self):
        n, t = self.P_NOW, self.target()
        u = self.pool_usage({"used": 10})
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw(mtime=n - AP.SWITCH_SETTLE + 1)), "")
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw(mtime=n - AP.SWITCH_SETTLE)), "pool")
        self.assertEqual(AP.pool_due(t, n, u, self.sw(mtime=n - 10)), n - 10 + AP.SWITCH_SETTLE)

    def test_pool_leaves_codex_and_grok_alone(self):
        n = self.P_NOW
        u = self.pool_usage({"used": 10, "resets_at": n - 1000, "as_of": n - 2000})
        for t in (self.target(kind="grok"), self.target(type="grok"), self.target(kind="codex", type="codex"),
                  self.target(resets_at=0)):
            self.assertEqual(AP.pool_eligible(t, n, u, self.sw()), "", t)
            self.assertIsNone(AP.pool_due(t, n, u, self.sw()), t)
            self.assertEqual(AP.limit_eligible(t, n, 0, u, self.sw()), "", t)

    def test_pool_old_publisher_keeps_todays_rules(self):
        n, t = self.P_NOW, dict(self.target(), account="a")
        u = {"account": "b", "updated_at": 1200, "fetched_at": 0, "weekly_locked": False, "weekly_used": 99}
        self.assertEqual(AP.pool_eligible(t, n, u, self.sw()), "")
        self.assertIsNone(AP.pool_due(t, n, u, self.sw()))
        t = dict(t, since=1000, resets_at=n + 99999)
        self.assertEqual(AP.limit_eligible(t, n, 1100, u, self.sw()), "switch")   # 99 < 100, as before
        self.assertEqual(AP.limit_eligible(t, n, 1100, dict(u, state="error")), "")   # but not on error

    def test_window_free_honours_the_reserve_cap(self):
        # The latent bug: a switch into the last 1 % of a reserved account.
        u = {"weekly_locked": False, "weekly_used": 99, "weekly_pace": {"members": [
            {"slot": "1", "used": 99, "cap": 95, "active": True}]}}
        self.assertFalse(AP.window_free("weekly", 0, u, self.sw()))
        self.assertFalse(AP.window_free("weekly", 0, u, self.sw(override="1")))   # 99 vs 98
        self.assertTrue(AP.window_free("weekly", 0, dict(u, weekly_used=93), self.sw()))
        no_pace = {"weekly_locked": False, "weekly_used": 99}
        self.assertTrue(AP.window_free("weekly", 0, no_pace))

    def test_pool_due_is_the_other_accounts_reset(self):
        n, t = self.P_NOW, self.target()
        r1 = n + 10800
        u = self.pool_usage({"used": 99, "resets_at": r1}, {"resets_at": n + 40 * 3600, "used": 100}, state="error")
        self.assertEqual(AP.pool_due(t, n, u, self.sw()), r1 + AP.POOL_GRACE)
        # limit_due_at takes the earlier of its own reset and the pool's.
        tt = dict(t, window_id="@1")
        self.assertEqual(AP.limit_due_at([tt], True, n, pool_at={"@1": r1 + AP.POOL_GRACE}), r1 + AP.POOL_GRACE)
        self.assertEqual(AP.limit_due_at([tt], True, n), t["resets_at"] + AP.LIMIT_GRACE)
        # Another slot free but not active (limited one in use): poll for cswap's switch.
        u2 = self.pool_usage({"used": 10, "resets_at": n - 200, "as_of": n - 1000})
        self.assertEqual(AP.pool_due(t, n, u2, self.sw(active="2")), n + AP.LIMIT_SWITCH_POLL)
        # Past LIMIT_SWITCH_WAIT the switch poll stops; the limited account is
        # still in use, so only the early-reset poll remains.
        self.assertEqual(AP.pool_due(t, n + 600, u2, self.sw(active="2")), n + 600 + AP.LIMIT_EARLY_POLL)
        # A scoped (opus/sonnet) limit wakes at the earliest pooled scoped reset.
        rs = n + 5000
        us = dict(u, scoped_pace={"scope": "pool", "window_minutes": 10080, "members": [
            {"slot": "1", "used": 100, "resets_at": rs, "as_of": n - 30}]})
        self.assertEqual(AP.pool_due(dict(t, type="seven_day_opus"), n, us, self.sw()), rs + AP.POOL_GRACE)
        self.assertEqual(AP.pool_due(t, n, us, self.sw()), r1 + AP.POOL_GRACE)    # not for a weekly limit

    def test_dialog_reply_and_stuck_text(self):
        R = lambda text, err=False: {"result": {"content": [{"type": "text", "text": text}], "isError": err}}
        self.assertEqual(AP.dialog_reply(R("answered: dismiss (Escape)\n{}"))[0], "answered")
        self.assertEqual(AP.dialog_reply(R("no dialog\n{}"))[0], "none")
        self.assertEqual(AP.dialog_reply(R("unknown: two captures differ\n{}"))[0], "unknown")
        self.assertEqual(AP.dialog_reply(R("not answered: not a claude pane"))[0], "refused")
        self.assertEqual(AP.dialog_reply(R("boom", True))[0], "refused")
        self.assertEqual(AP.dialog_reply({"error": {"message": "Tool not found"}})[0], "refused")
        t = {"label": "proj/x", "last_result": "held"}
        self.assertIn("behind a draft", AP.stuck_text(dict(t, held_why="its prompt box has a half-written draft")))
        self.assertIn("limit dialog is open", AP.stuck_text(dict(t, held_why="Claude's usage-limit dialog is open")))
        self.assertIn("a dialog is open", AP.stuck_text(
            dict(t, held_why="no prompt box on screen (a dialog or menu may be up)")))
        self.assertIn("limit dialog is open", AP.stuck_text(dict(t, last_result="dialog")))

    def test_grok_limits_are_nobody_elses(self):
        # The DNS probe asks xAI, a cswap switch never frees (or polls for)
        # a grok target, and none ever carries a Claude cswap account.
        self.assertEqual(AP.limit_host({"kind": "grok", "type": "model"}), "api.x.ai")
        self.assertEqual(AP.limit_host({"kind": "claude", "type": "grok"}), "api.x.ai")
        self.assertEqual(AP.limit_host({"kind": "codex", "type": "codex"}), "chatgpt.com")
        self.assertEqual(AP.limit_host({"kind": "claude", "type": "five_hour"}), "api.anthropic.com")
        t = {"type": "five_hour", "since": 1000, "resets_at": 99999}
        self.assertTrue(AP.switch_settling(t, 1150, 1100, {"updated_at": 1050}))
        for g in (dict(t, kind="grok"), dict(t, type="grok")):
            self.assertFalse(AP.switch_settling(g, 1150, 1100, {"updated_at": 1050}), g)
        d = {"targets": []}
        g = {"window_id": "@1", "pane_id": "%1", "session_id": "gs-1", "kind": "grok",
             "resets_at": 0, "type": "model", "since": 1000}
        stored, renewed = AP.limit_merge(d, dict(g), "acct-a")
        self.assertTrue(renewed)
        self.assertNotIn("account", stored)
        stored["account"] = "acct-a"                             # a stale one from before
        stored, _ = AP.limit_merge(d, dict(g, since=2000), "acct-b")
        self.assertNotIn("account", stored)
        row = {"agent_limit": "0 model 3000", "agent_limit_lifted": "", "pane_id": "%1"}
        self.assertTrue(AP.limit_sync(stored, row, {"account": "acct-b"}, {}))
        self.assertNotIn("account", stored)
        # A claude target still gets now's account.
        c, _ = AP.limit_merge(d, dict(g, window_id="@2", session_id="cs-1", kind="claude"), "acct-a")
        self.assertEqual(c["account"], "acct-a")

    def test_copilot_and_agy_limits_are_nobody_elses(self):
        # Like grok's: their own host for the wake probe, never a cswap switch,
        # never a Claude account (by kind, or by the limit's own type).
        self.assertEqual(AP.limit_host({"kind": "copilot", "type": "copilot"}), "api.githubcopilot.com")
        self.assertEqual(AP.limit_host({"kind": "claude", "type": "copilot"}), "api.githubcopilot.com")
        self.assertEqual(AP.limit_host({"kind": "agy", "type": "agy"}), "cloudcode-pa.googleapis.com")
        self.assertEqual(AP.limit_host({"kind": "agy"}), "cloudcode-pa.googleapis.com")
        t = {"type": "five_hour", "since": 1000, "resets_at": 99999}
        for k in ("copilot", "agy"):
            for g in (dict(t, kind=k), dict(t, type=k)):
                self.assertTrue(AP.cswap_blind(g), g)
                self.assertFalse(AP.switch_settling(g, 1150, 1100, {"updated_at": 1050}), g)
            d = {"targets": []}
            g = {"window_id": "@1", "pane_id": "%1", "session_id": "s-" + k, "kind": k,
                 "resets_at": 0, "type": k, "since": 1000}
            stored, renewed = AP.limit_merge(d, dict(g), "acct-a")
            self.assertTrue(renewed)
            self.assertNotIn("account", stored)
            stored["account"] = "acct-a"                         # a stale one from before
            stored, _ = AP.limit_merge(d, dict(g, since=2000), "acct-b")
            self.assertNotIn("account", stored)
            row = {"agent_limit": "0 %s 3000" % k, "agent_limit_lifted": "", "pane_id": "%1"}
            self.assertTrue(AP.limit_sync(stored, row, {"account": "acct-b"}, {}))
            self.assertNotIn("account", stored)

    def test_fmt_local_one_date_format(self):
        # By calendar days in local time: today "5:31 PM", the next six days
        # "Tue 5:31 PM", anything else (a week on, or past) "Nov 2 5:31 PM".
        # 2026-10-26 is a Monday; the clock comes from AGENT_PAUSE_NOW.
        from unittest import mock
        at = lambda *a: datetime(*a).timestamp()
        with mock.patch.dict(os.environ, {"AGENT_PAUSE_NOW": str(at(2026, 10, 26, 15, 0))}):
            self.assertEqual(AP.fmt_local(at(2026, 10, 26, 17, 31)), "5:31 PM")       # same day
            self.assertEqual(AP.fmt_local(at(2026, 10, 26, 0, 5)), "12:05 AM")        # earlier today
            self.assertEqual(AP.fmt_local(at(2026, 10, 27, 0, 5)), "Tue 12:05 AM")    # +1, just past midnight
            self.assertEqual(AP.fmt_local(at(2026, 11, 1, 17, 31)), "Sun 5:31 PM")    # +6
            self.assertEqual(AP.fmt_local(at(2026, 11, 2, 17, 31)), "Nov 2 5:31 PM")  # +7
            self.assertEqual(AP.fmt_local(at(2026, 10, 20, 9, 5)), "Oct 20 9:05 AM")  # past
            self.assertEqual(AP.fmt_local(at(2026, 10, 25, 23, 59)), "Oct 25 11:59 PM")   # yesterday
            self.assertEqual(AP.fmt_local(0), "unknown")
        # Just before midnight, a reset a minute later is already "tomorrow".
        with mock.patch.dict(os.environ, {"AGENT_PAUSE_NOW": str(at(2026, 10, 26, 23, 59))}):
            self.assertEqual(AP.fmt_local(at(2026, 10, 27, 0, 0)), "Tue 12:00 AM")

    def test_limit_due_and_backoff(self):
        t = {"window_id": "@1", "resets_at": 1000, "attempts": 0}
        due = lambda ts, auto=True, **kw: AP.limit_due_at(ts, auto, 0, **kw)
        self.assertEqual(due([t]), 1000 + AP.LIMIT_GRACE)
        self.assertIsNone(due([t], actionable=set()))            # running: its outcome decides
        self.assertIsNone(due([dict(t, resets_at=0)]))
        late = dict(t, attempts=2, last_attempt=5000)
        self.assertEqual(due([late]), 5000 + 2 * AP.LIMIT_BACKOFF)
        self.assertIsNone(due([dict(t, lifted_at=9)], False))    # waits for Mack
        self.assertEqual(due([dict(t, lifted_at=9)]), 0)         # now
        self.assertIsNone(due([dict(late, lifted_at=9, attempts=3)]))
        # Freed by a switch: a retry waits for its backoff, not for the reset.
        week = dict(t, resets_at=10 ** 6, attempts=1, last_attempt=50)
        self.assertEqual(due([week], eligible={"@1"}), 50 + AP.LIMIT_BACKOFF)
        self.assertEqual(due([week]), 10 ** 6 + AP.LIMIT_GRACE)
        # A held copy that may still be queued: not before it would expire.
        self.assertEqual(AP.limit_due_at([dict(week, held_at=50)], True, 100, eligible={"@1"}),
                         50 + AP.LIMIT_HELD_MAX)
        self.assertTrue(AP.held_pending({"held_at": 50}, 50 + AP.LIMIT_HELD_MAX - 1))
        self.assertFalse(AP.held_pending({"held_at": 50}, 50 + AP.LIMIT_HELD_MAX))
        idle = {"agent_state": "idle", "agent_paused": "", "agent_limit": "1 five_hour 1"}
        sent = {"last_result": "held", "last_attempt": 0}
        self.assertTrue(AP.held_stuck(sent, idle, AP.LIMIT_HELD_LIFT))
        self.assertFalse(AP.held_stuck(sent, idle, AP.LIMIT_HELD_LIFT - 1))
        self.assertFalse(AP.held_stuck(sent, dict(idle, agent_state="running"), 10 ** 6))
        self.assertFalse(AP.held_stuck(dict(sent, last_result="sent"), idle, 10 ** 6))
        self.assertTrue(AP.limit_actionable(idle, loose=True))   # Mack's limit-resume
        self.assertFalse(AP.limit_actionable(idle))
        self.assertFalse(AP.limit_handover(dict(idle, agent_state="running")))
        self.assertTrue(AP.limit_handover(dict(idle, agent_state="paused")))
        self.assertEqual(AP.parse_limit("1761500000 five_hour 1761490000"),
                         (1761500000, "five_hour", 1761490000))
        self.assertIsNone(AP.parse_limit("garbage"))
        row = {"agent_state": "paused", "agent_paused": "1", "agent_limit": "1 five_hour 1"}
        self.assertTrue(AP.limit_actionable(row))
        self.assertFalse(AP.limit_actionable(dict(row, agent_state="running")))
        self.assertFalse(AP.limit_actionable(dict(row, agent_paused="")))
        self.assertEqual(AP.resume_status({"result": "limited"}, None), AP.LIMITED_ROW)

    def test_conf_binding(self):
        text = CONF.read_text()
        self.assertIn("\nset -g @agent_limit_autoresume on\n", text)
        binds = [l for l in text.splitlines() if l.startswith("bind")]
        self.assertEqual(len(binds), 1)
        self.assertIn("bind-key P run-shell -b", binds[0])
        self.assertIn("scripts/agent-pause.py key '#{client_name}'", binds[0])
        self.assertNotIn("{{", text)
        self.assertTrue(SCRIPT.read_text().startswith("#!/usr/bin/env python3\n"))


if __name__ == "__main__":
    unittest.main()
