"""agent-wake (dot_local/bin/executable_agent-wake): the command line of
tmux-mcp's wakes.

Runs against an HTTP server of its own on a free port, a state directory of
its own for the token, and a stand-in for agent-self-lib.sh: no tmux, no live
server, no live token.
"""

import contextlib
import datetime
from http.server import BaseHTTPRequestHandler, HTTPServer
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

CHEZ = Path(__file__).resolve().parent.parent.parent.parent
CLI = CHEZ / "dot_local/bin/executable_agent-wake"
TOKEN = "t0ken-of-the-test"

_loader = importlib.machinery.SourceFileLoader("agent_wake", str(CLI))
agent_wake = importlib.util.module_from_spec(importlib.util.spec_from_loader("agent_wake", _loader))
with mock.patch.object(sys, "dont_write_bytecode", True):
    _loader.exec_module(agent_wake)


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.seen.append((self.path, self.headers["Authorization"], self.headers["Content-Type"], json.loads(raw)))
        status, body = self.server.answer
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class AgentWake(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="aw-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.state = self.tmp / "state"
        self.state.mkdir()
        (self.state / "token").write_text(TOKEN + "\n")
        self.lib = self.tmp / "self-lib.sh"
        self.lib.write_text("agent_self_window() { AGENT_SELF_PANE=%7; }\n")
        self.srv = HTTPServer(("127.0.0.1", 0), Handler)
        self.srv.seen, self.srv.answer = [], (200, {"ok": True, "text": "noted w-12"})
        threading.Thread(target=self.srv.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)
        self.env = {"PATH": "/usr/bin:/bin", "HOME": str(self.tmp), "TMUX_MCP_STATE_DIR": str(self.state),
                    "AGENT_SPAWN_SELF_LIB": str(self.lib), "PYTHONDONTWRITEBYTECODE": "1",
                    "AGENT_WAKE_URL": "http://127.0.0.1:%d" % self.srv.server_port}

    def cli(self, *args, python=sys.executable, **env):
        r = subprocess.run([python, str(CLI), *args], capture_output=True, text=True, timeout=30,
                           env={k: v for k, v in dict(self.env, **env).items() if v is not None})
        self.assertNotIn(TOKEN, r.stdout + r.stderr)
        self.assertNotIn("Traceback", r.stderr)
        return r

    def sent(self, *args, **env):
        """The one request these arguments make: (verb, body)."""
        self.srv.seen.clear()
        r = self.cli(*args, **env)
        self.assertEqual((r.returncode, r.stderr), (0, ""), args)
        self.assertEqual(len(self.srv.seen), 1)
        path, auth, kind, body = self.srv.seen[0]
        self.assertEqual((auth, kind), ("Bearer " + TOKEN, "application/json"))
        self.assertTrue(path.startswith("/wakes/"), path)
        return path[len("/wakes/"):], body

    def refused(self, code, *args, **env):
        """What a call that never reaches the server says."""
        self.srv.seen.clear()
        r = self.cli(*args, **env)
        self.assertEqual((r.returncode, r.stdout), (code, ""), (args, r.stderr))
        self.assertEqual(self.srv.seen, [])
        self.assertTrue(r.stderr.strip())
        return r.stderr

    # -- fire --

    def test_fire(self):
        self.assertEqual(self.sent("fire", "nightly"), ("fire", {"name": "nightly", "failed": False}))
        want = ("fire", {"name": "nightly", "text": "3 broke", "failed": True})
        for args in (("nightly", "3 broke", "--failed"), ("nightly", "--failed", "3 broke"),
                     ("--failed", "nightly", "3 broke")):
            self.assertEqual(self.sent("fire", *args), want)
        self.assertEqual(self.sent("fire", "nightly", "--", "-3 \u00b0C")[1]["text"], "-3 \u00b0C")

    def test_fire_from_a_launch_agent(self):
        # No tmux, no pane, macOS's own python3 by the bare PATH, and a proxy
        # in the environment that must not be asked.
        env = {k: v for k, v in self.env.items() if k != "AGENT_SPAWN_SELF_LIB"}
        env.update(http_proxy="http://127.0.0.1:1", CUA_AGENT_ID="a1")
        r = subprocess.run(["/usr/bin/env", "python3", str(CLI), "fire", "nightly"], capture_output=True, text=True,
                           env=env, cwd="/", timeout=30)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "noted w-12\n", ""))
        self.assertEqual(self.srv.seen[0][3], {"name": "nightly", "failed": False})

    def test_the_token_is_read_from_home_without_the_override(self):
        home = self.tmp / ".local/state/tmux-mcp"
        home.mkdir(parents=True)
        (home / "token").write_text(TOKEN)
        self.sent("fire", "x", TMUX_MCP_STATE_DIR=None)

    # -- add --

    def added(self, *args):
        verb, body = self.sent("add", *args, "--then", "commit it")
        self.assertEqual((verb, body.pop("pane"), body.pop("then")), ("add", "%7", "commit it"))
        return body

    def test_add(self):
        self.assertEqual(self.added("pty", "suite"), {"on": {"kind": "pty", "pty": "suite"}})
        self.assertEqual(self.added("pty", "suite", "--until", "^FIX-DONE"),
                         {"on": {"kind": "pty", "pty": "suite", "until": "^FIX-DONE"}})
        self.assertEqual(self.added("agent", "d"), {"on": {"kind": "agent", "pane": "d"}})
        self.assertEqual(self.added("ask", "d", "is it landed?"),
                         {"on": {"kind": "ask", "pane": "d", "ask": "is it landed?"}})
        self.assertEqual(self.added("signal", "nightly"), {"on": {"kind": "signal", "name": "nightly"}})
        self.assertEqual(self.added("signal", "mail", "--standby"),
                         {"on": {"kind": "signal", "name": "mail", "standby": True}})
        self.assertEqual(self.added("pty", "see", "--standby"), {"on": {"kind": "pty", "pty": "see", "standby": True}})

    def test_add_for_and_at_are_epoch_ms(self):
        body = self.added("signal", "nightly", "--for", "1h30m")
        self.assertAlmostEqual(body["deadline"], (time.time() + 5400) * 1000, delta=20000)
        body = self.added("at", "20m")
        self.assertEqual(body["on"]["kind"], "time")
        self.assertAlmostEqual(body["on"]["at"], (time.time() + 1200) * 1000, delta=20000)
        self.assertNotIn("deadline", body)

    def test_durations_and_times(self):
        for text, want in (("90s", 90), ("20m", 1200), ("2h", 7200), ("1h30m", 5400), ("1D", 86400),
                           ("", None), ("20", None), ("0m", None), ("m", None), ("1m2h", None), ("-5m", None)):
            self.assertEqual(agent_wake.seconds(text), want, text)
        noon = datetime.datetime(2027, 1, 1, 12, 0, 30)
        for text, want in (("15:30", (1, 15, 30)), ("3:30pm", (1, 15, 30)), ("3 PM", (1, 15, 0)), ("9am", (2, 9, 0)),
                           ("12am", (2, 0, 0)), ("12:00", (2, 12, 0)), ("2027-01-05T09:00", (5, 9, 0)),
                           ("2027-01-05 09:00", (5, 9, 0))):
            self.assertEqual(agent_wake.when(text, noon.timestamp()),
                             datetime.datetime(2027, 1, *want).timestamp(), text)
        self.assertEqual(agent_wake.when("2027-01-05T09:00:00Z", 0), 1799139600)
        for text in ("25:00", "13pm", "0am", "9:75", "15", "soon", ""):
            self.assertIsNone(agent_wake.when(text, noon.timestamp()), text)

    # -- list, done, cancel --

    def test_list(self):
        self.srv.answer = (200, {"ok": True, "text": "w-12 pty suite", "wakes": [{"id": "w-12"}]})
        r = self.cli("list")
        self.assertEqual((r.returncode, r.stdout), (0, "w-12 pty suite\n"))
        self.assertEqual(self.srv.seen[0][0::3], ("/wakes/list", {"pane": "%7"}))
        self.assertEqual(json.loads(self.cli("list", "--json").stdout), [{"id": "w-12"}])
        self.srv.answer = (200, {"ok": True, "text": "none"})
        self.assertEqual(self.cli("list", "--json").stdout, "[]\n")

    def test_done_and_cancel(self):
        self.assertEqual(self.sent("done", "w-12"), ("done", {"pane": "%7", "id": "w-12", "failed": False}))
        self.assertEqual(self.sent("done", "w-12", "--failed", "no"),
                         ("done", {"pane": "%7", "id": "w-12", "text": "no", "failed": True}))
        self.assertEqual(self.sent("cancel", "w-12", "--why", "did it by hand"),
                         ("cancel", {"pane": "%7", "id": "w-12", "why": "did it by hand"}))

    # -- exit codes --

    def test_a_refusal_is_1_with_the_servers_words(self):
        for status in (200, 400, 409):
            self.srv.answer = (status, {"ok": False, "text": "nobody waits for nightly"})
            r = self.cli("fire", "nightly")
            self.assertEqual((r.returncode, r.stdout, r.stderr), (1, "", "agent-wake: nobody waits for nightly\n"))

    def test_usage_is_2(self):
        then = ("--then", "x")
        for args in ((), ("wake",), ("fire",), ("fire", ""), ("fire", "a", "b", "c"), ("fire", "a", "--fail"),
                     ("list", "x"), ("done",), ("cancel", "w-1"), ("cancel", "w-1", "--why", " "),
                     ("add", "pty", "suite"), ("add", "pty", "suite", "--then", ""), ("add", "pty") + then,
                     ("add", "build", "x") + then, ("add", "ask", "d") + then, ("add", "agent", "d", "what") + then,
                     ("add", "agent", "d", "--until", "x") + then, ("add", "at", "20m", "--for", "1h") + then,
                     ("add", "at", "soon") + then, ("add", "at", "2020-01-01T00:00") + then,
                     ("add", "signal", "x", "--for", "20") + then, ("add", "agent", "d", "--standby") + then,
                     ("add", "at", "20m", "--standby") + then):
            with self.subTest(args=args):
                self.refused(2, *args)

    def test_no_server_is_3(self):
        with socket.socket() as s:            # bound, never listening: a port nobody answers on
            s.bind(("127.0.0.1", 0))
            self.assertIn("not reachable", self.refused(3, "fire", "x",
                                                        AGENT_WAKE_URL="http://127.0.0.1:%d" % s.getsockname()[1]))
        # Something else answers, or a tmux-mcp from before wakes.
        for answer in ((404, b"not found"), (401, {"error": "unauthorized"}), (200, b"[]"), (200, b"\xff")):
            self.srv.answer = answer
            r = self.cli("fire", "x")
            self.assertEqual(r.returncode, 3, answer)
            self.assertIn("HTTP %d" % answer[0], r.stderr)
        (self.state / "token").unlink()
        self.assertIn("token", self.refused(3, "fire", "x"))

    def test_a_server_that_never_answers_is_3(self):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            s.listen()
            env = dict(self.env, AGENT_WAKE_URL="http://127.0.0.1:%d" % s.getsockname()[1])
            err = io.StringIO()
            with mock.patch.dict(os.environ, env), mock.patch.object(agent_wake, "ANSWER_S", 0.1), \
                    contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as stop:
                agent_wake.main(["fire", "x"])
        self.assertEqual(stop.exception.code, 3)
        self.assertIn("may have taken it", err.getvalue())

    def test_the_token_never_leaves_this_machine(self):
        for url in ("http://example.com:7998", "https://127.0.0.1:7998", "127.0.0.1:7998", "http://127.0.0.1:x"):
            self.refused(2, "fire", "x", AGENT_WAKE_URL=url)

    # -- whose tab --

    def test_only_fire_goes_without_an_agents_tab(self):
        self.lib.write_text('agent_self_window() { AGENT_SELF_ERR="no tmux pane"; return 1; }\n')
        calls = (("list",), ("done", "w-1"), ("cancel", "w-1", "--why", "x"), ("add", "pty", "s", "--then", "x"))
        for args in calls:
            self.assertIn("no tmux pane", self.refused(1, *args))
            self.assertIn("subagent", self.refused(1, *args, CUA_AGENT_ID="a1"))
        self.sent("fire", "x")
        self.sent("fire", "x", CUA_AGENT_ID="a1")
        self.refused(1, "list", AGENT_SPAWN_SELF_LIB=str(self.tmp / "missing.sh"))

    def test_help(self):
        r = self.cli("--help")
        self.assertEqual(r.returncode, 0)
        self.assertIn("agent-wake fire NAME", r.stdout)
        self.assertEqual(self.cli("add", "--help").returncode, 0)


if __name__ == "__main__":
    unittest.main()
