"""Tests of codex-progress-hook (dot_local/bin/executable_codex-progress-hook).

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/localbin -p 'test_codex_progress_hook.py' -v

A fake /hooks/progress server on an ephemeral loopback port stands in for
tmux-mcp; the hook is pointed at it with CODEX_PROGRESS_HOOK_URL. Nothing
touches the live server on 7998.
"""
import http.server
import json
import os
import socket
import subprocess
import sys
import threading
import time
import unittest

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin",
                   "executable_codex-progress-hook")

DENY = {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                               "permissionDecisionReason": "report progress first"}}
NUDGE_POST = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "Progress report due."}}
NUDGE_PROMPT = {"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": "Subagent progress"}}


def payload(ev, **kw):
    d = {"session_id": "01a23cf1-1748-7341-979b-df9195afa70d", "turn_id": "t1", "transcript_path": None,
         "cwd": "/w", "model": "gpt-5.5", "hook_event_name": ev}
    d.update(kw)
    return d


class Fake:
    """A /hooks/progress stand-in: answers `reply` (bytes) after `delay` s
    and records each request's headers and JSON body."""

    def __init__(self):
        self.reply, self.delay, self.seen = b"", 0.0, []
        fake = self

        class H(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                n = int(self.headers.get("Content-Length") or 0)
                fake.seen.append({"path": self.path, "host": self.headers.get("Host"),
                                  "ct": self.headers.get("Content-Type"), "body": json.loads(self.rfile.read(n))})
                time.sleep(fake.delay)
                try:
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(fake.reply)))
                    self.end_headers()
                    self.wfile.write(fake.reply)
                except OSError:
                    pass

            def log_message(self, *a):
                pass

        self.srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.srv.daemon_threads = True
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


def closed_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


class Hook(unittest.TestCase):
    def setUp(self):
        self.fake = Fake()

    def tearDown(self):
        self.fake.close()

    def run_hook(self, stdin, event=None, port=None, env=None):
        e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": os.environ.get("HOME", "/tmp"),
             "CODEX_PROGRESS_HOOK_URL": f"http://127.0.0.1:{port or self.fake.port}/hooks/progress"}
        e.update(env or {})
        data = stdin if isinstance(stdin, bytes) else json.dumps(stdin).encode()
        t0 = time.monotonic()
        r = subprocess.run([BIN] + ([event] if event else []), input=data, capture_output=True, env=e, timeout=10)
        return r, time.monotonic() - t0

    def test_fails_open_fast_when_the_server_is_down(self):
        for ev in ("PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"):
            r, took = self.run_hook(payload(ev, tool_name="Bash", tool_input={"command": "ls"}), ev, port=closed_port())
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"", b""), ev)
            self.assertLess(took, 1.0, ev)

    def test_fails_open_within_the_deadline_when_the_server_hangs(self):
        self.fake.reply, self.fake.delay = json.dumps(DENY).encode(), 3.0
        r, took = self.run_hook(payload("PreToolUse", tool_name="Bash", tool_input={}), "PreToolUse")
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 1.5)

    def test_bad_stdin_is_the_no_op(self):
        for raw in (b"", b"{oops", b"[1,2]", b'"str"', json.dumps(payload("Nope")).encode()):
            r, _ = self.run_hook(raw, "PreToolUse")
            self.assertEqual((r.returncode, r.stdout), (0, b""), raw)
        self.assertEqual(self.fake.seen, [])

    def test_posts_codex_marked_body_to_the_endpoint(self):
        p = payload("PreToolUse", tool_name="mcp__tmux__progress", tool_input={"pct": 3})
        del p["hook_event_name"]  # the argv names it
        r, _ = self.run_hook(p, "PreToolUse")
        self.assertEqual(r.returncode, 0)
        s = self.fake.seen[0]
        self.assertEqual(s["path"], "/hooks/progress")
        self.assertEqual(s["host"], f"127.0.0.1:{self.fake.port}")
        self.assertEqual(s["ct"], "application/json")
        self.assertEqual(s["body"]["harness"], "codex")
        self.assertEqual(s["body"]["hook_event_name"], "PreToolUse")
        self.assertEqual(s["body"]["tool_input"], {"pct": 3})

    def test_passes_through_what_codex_takes(self):
        for ev, reply in (("PreToolUse", DENY), ("PostToolUse", NUDGE_POST), ("UserPromptSubmit", NUDGE_PROMPT)):
            self.fake.reply = json.dumps(reply).encode()
            r, _ = self.run_hook(payload(ev, tool_name="Bash", tool_input={}, prompt="x"), ev)
            self.assertEqual(r.returncode, 0)
            self.assertEqual(json.loads(r.stdout), reply, ev)

    def test_drops_anything_else(self):
        bad = [
            ("PreToolUse", NUDGE_POST),                      # another event's answer
            ("PostToolUse", DENY),
            ("Stop", {"decision": "block", "reason": "x"}),  # Stop is never blocked
            ("PreToolUse", {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}}),
            ("PreToolUse", {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                                                   "permissionDecisionReason": ""}}),
            ("PostToolUse", {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "x",
                                                    "updatedMCPToolOutput": 1}}),
            ("PostToolUse", {**NUDGE_POST, "continue": False}),
        ]
        for ev, reply in bad:
            self.fake.reply = json.dumps(reply).encode()
            r, _ = self.run_hook(payload(ev, tool_name="Bash", tool_input={}), ev)
            self.assertEqual((r.returncode, r.stdout), (0, b""), (ev, reply))
        for raw in (b"", b"<html>oops</html>", b"[]"):
            self.fake.reply = raw
            r, _ = self.run_hook(payload("PreToolUse", tool_name="Bash", tool_input={}), "PreToolUse")
            self.assertEqual((r.returncode, r.stdout), (0, b""), raw)

    def test_oversized_stdin_is_drained_not_cut_off(self):
        """Over the 1 MiB cap: nothing posted, nothing printed, and the writer
        gets to write all of it (no broken pipe)."""
        e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": os.environ.get("HOME", "/tmp"),
             "CODEX_PROGRESS_HOOK_URL": f"http://127.0.0.1:{self.fake.port}/hooks/progress"}
        big = json.dumps(payload("PostToolUse", tool_name="Bash", tool_input={"command": "x" * (3 << 20)})).encode()
        p = subprocess.Popen([BIN, "PostToolUse"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=e)
        err = None
        try:
            p.stdin.write(big)
            p.stdin.close()
        except BrokenPipeError as x:
            err = x
        out = p.stdout.read()
        self.assertEqual(p.wait(timeout=10), 0)
        self.assertIsNone(err)
        self.assertEqual(out, b"")
        self.assertEqual(self.fake.seen, [])

    def test_the_answer_is_written_whole(self):
        """A large answer goes out whole (written after the deadline timer
        is off), parseable as one JSON object."""
        reply = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "y" * 200000}}
        self.fake.reply = json.dumps(reply).encode()
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse")
        self.assertEqual(json.loads(r.stdout), reply)

    def test_kill_switch(self):
        self.fake.reply = json.dumps(DENY).encode()
        r, _ = self.run_hook(payload("PreToolUse", tool_name="Bash", tool_input={}), "PreToolUse",
                             env={"CODEX_PROGRESS_HOOK_OFF": "1"})
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(self.fake.seen, [])


if __name__ == "__main__":
    unittest.main()
