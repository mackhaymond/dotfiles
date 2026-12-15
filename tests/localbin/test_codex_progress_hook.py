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


SID = "01a23cf1-1748-7341-979b-df9195afa70d"
TMUX_BIN = "/opt/homebrew/bin/tmux" if os.path.exists("/opt/homebrew/bin/tmux") else "tmux"


def payload(ev, **kw):
    d = {"session_id": SID, "turn_id": "t1", "transcript_path": None,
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

    # --- the hooked mark (@agent_progress_hooked on $TMUX_PANE's window) ---

    def fake_tmux(self):
        """A tmux stand-in recording its argv, one line per call; and the env
        that points the hook at it, inside pane %7."""
        import tempfile
        d = tempfile.mkdtemp(prefix="cph-")
        self.addCleanup(lambda: __import__("shutil").rmtree(d, True))
        log = os.path.join(d, "calls")
        exe = os.path.join(d, "tmux")
        with open(exe, "w") as f:
            f.write('#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s"\n' % log)
        os.chmod(exe, 0o755)
        env = {"CODEX_PROGRESS_HOOK_TMUX": exe, "TMUX": "/tmp/x/default,1,0", "TMUX_PANE": "%7"}
        def calls(n=None):
            """The calls so far; with n, waiting (up to 3 s) for n of them:
            the mark is set by a detached child after the hook exits."""
            t0 = time.monotonic()
            while True:
                c = []
                if os.path.exists(log):
                    with open(log) as f:
                        c = f.read().splitlines()
                if n is None or len(c) >= n or time.monotonic() - t0 > 3:
                    return c
                time.sleep(0.05)
        return env, calls

    MARK = "if-shell -F -t %%7 #{==:#{@agent_session_id},%s} set-option -w -t %%7 @agent_progress_hooked '" % SID
    UNMARK = "if-shell -F -t %%7 #{m:* %s,#{@agent_progress_hooked}} set-option -wu -t %%7 @agent_progress_hooked" % SID

    def test_the_server_asks_for_the_mark_on_a_tool_event(self):
        env, calls = self.fake_tmux()
        for ev, rest in (("PreToolUse", DENY), ("PostToolUse", NUDGE_POST), ("PostToolUse", None)):
            self.fake.reply = json.dumps({**(rest or {}), "tab": "hooked"}).encode()
            r, _ = self.run_hook(payload(ev, tool_name="Bash", tool_input={}), ev, env=env)
            self.assertEqual(r.returncode, 0)
            # The "tab" key is taken off; the rest is read as before.
            self.assertEqual(json.loads(r.stdout) if r.stdout else None, rest, ev)
        c = calls(3)
        self.assertEqual(len(c), 3)
        for line in c:
            # Guarded in tmux: only while the window is this session's.
            self.assertTrue(line.startswith(self.MARK), line)
            epoch, sid = line[len(self.MARK):].rstrip("'").split()
            self.assertAlmostEqual(int(epoch), time.time(), delta=30)
            self.assertEqual(sid, SID)

    def test_a_slow_tmux_never_holds_the_hook(self):
        """The mark's tmux call runs after the hook exited (a detached child),
        so even with the inbox's full wait the hook ends inside its group's
        3 s timeout, its answer printed."""
        env, calls = self.fake_tmux()
        slow = os.path.join(os.path.dirname(env["CODEX_PROGRESS_HOOK_TMUX"]), "slow-tmux")
        with open(slow, "w") as f:
            f.write('#!/bin/sh\nsleep 0.8\nexec "%s" "$@"\n' % env["CODEX_PROGRESS_HOOK_TMUX"])
        os.chmod(slow, 0o755)
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "m"}}
        ienv, _ = self.fake_inbox(json.dumps(msg), delay=1.8)
        self.fake.reply = json.dumps({"tab": "hooked"}).encode()
        r, took = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse",
                                env={**env, **ienv, "CODEX_PROGRESS_HOOK_TMUX": slow})
        self.assertEqual(json.loads(r.stdout), msg)
        self.assertLess(took, 2.5)
        self.assertEqual(len(calls(1)), 1)   # and the mark still lands

    def test_marks_only_its_own_session_on_a_real_tmux(self):
        """The guards, on a private tmux server: a mark only while the
        window's @agent_session_id is the event's session; a SessionEnd
        unmarks only its own session's mark (a subagent's leaves the
        parent's)."""
        name = "cph-test-%d" % os.getpid()
        tm = [TMUX_BIN, "-L", name, "-f", "/dev/null"]
        clean = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        def t(*a):
            return subprocess.run(tm + list(a), capture_output=True, text=True, env=clean, timeout=10).stdout.strip()
        subprocess.run(tm + ["new-session", "-d", "-s", "x", "sleep 600"], check=True, env=clean, timeout=10)
        self.addCleanup(lambda: subprocess.run(tm + ["kill-server"], env=clean, timeout=10))
        sock = t("display-message", "-p", "#{socket_path}")
        pane = t("display-message", "-p", "-t", "x:0", "#{pane_id}")
        env = {"TMUX": sock + ",1,0", "TMUX_PANE": pane, "CODEX_PROGRESS_HOOK_TMUX": TMUX_BIN}
        hooked = lambda: t("show-options", "-wqv", "-t", pane, "@agent_progress_hooked")
        def settle(want):
            t0 = time.monotonic()
            while hooked() != want and time.monotonic() - t0 < 3:
                time.sleep(0.05)
            return hooked()
        self.fake.reply = json.dumps({"tab": "hooked"}).encode()
        tool = lambda sid: self.run_hook(payload("PostToolUse", session_id=sid, tool_name="Bash", tool_input={}),
                                         "PostToolUse", env=env)
        # The window is another session's (or none's): no mark.
        tool(SID)
        time.sleep(0.5)
        self.assertEqual(hooked(), "")
        t("set-option", "-w", "-t", pane, "@agent_session_id", SID)
        tool("01a2-subagent")
        time.sleep(0.5)
        self.assertEqual(hooked(), "")
        tool(SID)
        self.assertRegex(settle("x"), r"^\d+ %s$" % SID)
        mark = hooked()
        # A subagent's SessionEnd: the parent's mark stays.
        self.run_hook(payload("SessionEnd", session_id="01a2-subagent"), "SessionEnd", env=env)
        time.sleep(0.5)
        self.assertEqual(hooked(), mark)
        # Its own: gone.
        self.run_hook(payload("SessionEnd"), "SessionEnd", env=env)
        self.assertEqual(settle(""), "")

    def test_no_mark_unless_asked_and_in_tmux(self):
        env, calls = self.fake_tmux()
        # Not asked; asked on an event that is no proof; asked something else.
        for ev, reply in (("PreToolUse", {}), ("UserPromptSubmit", {"tab": "hooked"}), ("Stop", {"tab": "hooked"}),
                          ("PostToolUse", {"tab": "nope"}), ("PostToolUse", {"tab": 1})):
            self.fake.reply = json.dumps(reply).encode()
            r, _ = self.run_hook(payload(ev, tool_name="Bash", tool_input={}), ev, env=env)
            self.assertEqual((r.returncode, r.stdout), (0, b""), (ev, reply))
        self.assertEqual(calls(), [])
        # Asked, but no session id (or one unsafe in a format): nothing.
        self.fake.reply = json.dumps({"tab": "hooked"}).encode()
        for sid in (None, "", "a,b}", "x" * 101):
            r, _ = self.run_hook(payload("PostToolUse", session_id=sid, tool_name="Bash", tool_input={}), "PostToolUse", env=env)
            self.assertEqual((r.returncode, r.stdout), (0, b""), sid)
        time.sleep(0.5)
        self.assertEqual(calls(), [])
        # Asked, but no tmux pane (or a pane id that is not one): nothing.
        self.fake.reply = json.dumps({"tab": "hooked"}).encode()
        for bad in ({"TMUX_PANE": ""}, {"TMUX": ""}, {"TMUX_PANE": "%7;rm"}, {"TMUX_PANE": "main:1"}):
            r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse",
                                 env={**env, **bad})
            self.assertEqual((r.returncode, r.stdout), (0, b""), bad)
        time.sleep(0.5)
        self.assertEqual(calls(), [])
        # The kill switch marks nothing either.
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse",
                             env={**env, "CODEX_PROGRESS_HOOK_OFF": "1"})
        self.assertEqual(calls(), [])

    def test_session_end_unmarks_server_or_not(self):
        env, calls = self.fake_tmux()
        r, _ = self.run_hook(payload("SessionEnd", reason="exit"), "SessionEnd", env=env)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        r, _ = self.run_hook(payload("SessionEnd", reason="exit"), "SessionEnd", port=closed_port(), env=env)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(calls(2), [self.UNMARK] * 2)

    def test_a_broken_tmux_changes_nothing(self):
        env, _ = self.fake_tmux()
        self.fake.reply = json.dumps({**DENY, "tab": "hooked"}).encode()
        for exe in ("/nonexistent/tmux", "/usr/bin/false"):
            r, _ = self.run_hook(payload("PreToolUse", tool_name="Bash", tool_input={}), "PreToolUse",
                                 env={**env, "CODEX_PROGRESS_HOOK_TMUX": exe})
            self.assertEqual((r.returncode, json.loads(r.stdout)), (0, DENY), exe)

    # --- THE INBOX: codex-inbox rides the same groups ---

    def fake_inbox(self, body, delay=0.0):
        """A codex-inbox stand-in printing `body` (str) after `delay` s and
        recording its argv and stdin; the env that points the hook at it."""
        import tempfile
        d = tempfile.mkdtemp(prefix="cpi-")
        self.addCleanup(lambda: __import__("shutil").rmtree(d, True))
        exe = os.path.join(d, "codex-inbox")
        with open(os.path.join(d, "out"), "w") as f:
            f.write(body)
        with open(exe, "w") as f:
            f.write('#!/bin/sh\necho "$@" >> "%s/argv"\ncat > "%s/stdin"\nsleep %s\ncat "%s/out"\n' % (d, d, delay, d))
        os.chmod(exe, 0o755)

        def seen():
            out = {}
            for k in ("argv", "stdin"):
                p = os.path.join(d, k)
                if os.path.exists(p):
                    with open(p, "rb") as f:
                        out[k] = f.read()
            return out
        return {"CODEX_INBOX_BIN": exe}, seen

    def test_inbox_alone_passes_through(self):
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "[message from @peer] hi"}}
        env, seen = self.fake_inbox(json.dumps(msg))
        p = payload("PostToolUse", tool_name="Bash", tool_input={"command": "ls"})
        r, _ = self.run_hook(p, "PostToolUse", env=env)
        self.assertEqual(json.loads(r.stdout), msg)
        s = seen()
        self.assertEqual(s["argv"], b"PostToolUse\n")
        self.assertEqual(json.loads(s["stdin"]), p)   # the hook's own stdin, as Codex sent it
        # Stop: its block passes through (this hook never blocks on its own).
        block = {"decision": "block", "reason": "[message from @peer] wait"}
        env, _ = self.fake_inbox(json.dumps(block))
        r, _ = self.run_hook(payload("Stop", stop_hook_active=False), "Stop", env=env)
        self.assertEqual(json.loads(r.stdout), block)
        # Server down, kill switch on: the inbox still runs.
        env, seen = self.fake_inbox(json.dumps(block))
        r, _ = self.run_hook(payload("Stop"), "Stop", port=closed_port(), env={**env, "CODEX_PROGRESS_HOOK_OFF": "1"})
        self.assertEqual(json.loads(r.stdout), block)

    def test_inbox_answers_are_not_inflated(self):
        """Alone, codex-inbox's answer goes out as the bytes it printed;
        merged, as UTF-8 (no \\u escapes), so CJK or emoji never grow."""
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "[message from @peer] 你好 🎉"}}
        body = json.dumps(msg, ensure_ascii=False)
        env, _ = self.fake_inbox(body)
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse", env=env)
        self.assertEqual(r.stdout, body.encode() + b"\n")
        self.fake.reply = json.dumps(NUDGE_POST).encode()
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse", env=env)
        self.assertIn("你好 🎉".encode(), r.stdout)
        self.assertNotIn(b"\\u", r.stdout)
        self.assertEqual(json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"],
                         "Progress report due.\n\n[message from @peer] 你好 🎉")

    def test_inbox_and_reminder_are_merged(self):
        self.fake.reply = json.dumps(NUDGE_POST).encode()
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "[message from @peer] hi"}}
        env, _ = self.fake_inbox(json.dumps(msg))
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse", env=env)
        self.assertEqual(json.loads(r.stdout), {"hookSpecificOutput": {
            "hookEventName": "PostToolUse", "additionalContext": "Progress report due.\n\n[message from @peer] hi"}})
        self.fake.reply = json.dumps(NUDGE_PROMPT).encode()
        msg = {"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": "m"}}
        env, _ = self.fake_inbox(json.dumps(msg))
        r, _ = self.run_hook(payload("UserPromptSubmit", prompt="x"), "UserPromptSubmit", env=env)
        self.assertEqual(json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"], "Subagent progress\n\nm")

    def test_inbox_runs_on_its_events_only_and_bad_answers_are_dropped(self):
        msg = {"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": "x"}}
        env, seen = self.fake_inbox(json.dumps(msg))
        for ev in ("PreToolUse", "SessionEnd", "SubagentStop", "SubagentStart"):
            r, _ = self.run_hook(payload(ev, tool_name="Bash", tool_input={}), ev, env=env)
            self.assertEqual((r.returncode, r.stdout), (0, b""), ev)
        self.assertEqual(seen(), {})
        self.fake.reply = json.dumps(NUDGE_POST).encode()
        for bad in ("oops", "[]", json.dumps({"decision": "block", "reason": "x"}),
                    json.dumps({"hookSpecificOutput": {"hookEventName": "Stop", "additionalContext": "x"}}),
                    json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": ""}})):
            env, _ = self.fake_inbox(bad)
            r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse", env=env)
            self.assertEqual(json.loads(r.stdout), NUDGE_POST, bad)
        for bad in ("{}", json.dumps({"decision": "approve", "reason": "x"}), json.dumps({"decision": "block", "reason": " "})):
            env, _ = self.fake_inbox(bad)
            r, _ = self.run_hook(payload("Stop"), "Stop", env=env)
            self.assertEqual(r.stdout, b"", bad)
        # Missing or not executable: today's behaviour.
        r, _ = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse",
                             env={"CODEX_INBOX_BIN": "/nonexistent/codex-inbox"})
        self.assertEqual(json.loads(r.stdout), NUDGE_POST)

    def test_a_late_inbox_is_killed_within_budget(self):
        block = {"decision": "block", "reason": "late"}
        env, _ = self.fake_inbox(json.dumps(block), delay=5)
        r, took = self.run_hook(payload("Stop"), "Stop", env=env)
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 2.8)   # inside the group's 3 s timeout
        # Killed after it printed a whole answer (it claimed the message):
        # that answer is still used; a half-printed one is not.
        import tempfile
        d = tempfile.mkdtemp(prefix="cpi-")
        self.addCleanup(lambda: __import__("shutil").rmtree(d, True))
        for body, want in ((json.dumps(block), block), (json.dumps(block)[:10], None)):
            exe = os.path.join(d, "inbox-%d" % len(body))
            with open(exe, "w") as f:
                f.write("#!/bin/sh\ncat >/dev/null\nprintf '%%s' '%s'\nexec sleep 5\n" % body)
            os.chmod(exe, 0o755)
            r, took = self.run_hook(payload("Stop"), "Stop", env={"CODEX_INBOX_BIN": exe})
            self.assertEqual(json.loads(r.stdout) if r.stdout else None, want, body)
            self.assertLess(took, 2.8)
        # A slow-but-in-time one (and a hung server) still gets through.
        self.fake.reply, self.fake.delay = json.dumps(NUDGE_POST).encode(), 3.0
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "m"}}
        env, _ = self.fake_inbox(json.dumps(msg), delay=1.2)
        r, took = self.run_hook(payload("PostToolUse", tool_name="Bash", tool_input={}), "PostToolUse", env=env)
        self.assertEqual(json.loads(r.stdout), msg)
        self.assertLess(took, 2.8)

    def test_an_oversized_post_tool_use_still_reaches_the_inbox(self):
        msg = {"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "m"}}
        env, seen = self.fake_inbox(json.dumps(msg))
        big = payload("PostToolUse", tool_name="Bash", tool_input={"command": "x" * (3 << 20)})
        r, _ = self.run_hook(big, "PostToolUse", env=env)
        self.assertEqual(json.loads(r.stdout), msg)
        self.assertEqual(len(seen()["stdin"]), len(json.dumps(big)))
        self.assertEqual(self.fake.seen, [])   # too big to post, as before

    def test_subagent_stop_reaches_the_indicator(self):
        """SubagentStop's exact stdin goes to `bash <indicator> subagent-stop
        codex`, detached (a slow indicator never holds the hook), kill switch
        or not; other events never; a missing script is a no-op."""
        import tempfile
        d = tempfile.mkdtemp(prefix="cpr-")
        self.addCleanup(lambda: __import__("shutil").rmtree(d, True))
        ind = os.path.join(d, "agent-tab-indicator.sh")
        with open(ind, "w") as f:
            f.write('sleep 1\necho "$*" >> "%s/argv"\ncat >> "%s/stdin"\necho noise\n' % (d, d))
        def seen(n_lines, wait=4):
            t0 = time.monotonic()
            while time.monotonic() - t0 < wait:
                p = os.path.join(d, "argv")
                if os.path.exists(p):
                    with open(p) as f:
                        lines = f.read().splitlines()
                    if len(lines) >= n_lines:
                        time.sleep(0.2)
                        return lines
                time.sleep(0.05)
            return []
        p = payload("SubagentStop", agent_id="k1", agent_type="worker", last_assistant_message="done")
        r, took = self.run_hook(p, "SubagentStop", env={"CODEX_INDICATOR": ind})
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertLess(took, 0.9)   # the indicator's 1 s is not ours
        self.assertEqual(seen(1), ["subagent-stop codex"])
        with open(os.path.join(d, "stdin"), "rb") as f:
            self.assertEqual(json.loads(f.read()), p)
        # Kill switch and a dead server: still relayed.
        r, _ = self.run_hook(p, "SubagentStop", port=closed_port(),
                             env={"CODEX_INDICATOR": ind, "CODEX_PROGRESS_HOOK_OFF": "1"})
        self.assertEqual(seen(2), ["subagent-stop codex"] * 2)
        # Other events: never.
        for ev in ("Stop", "SubagentStart", "PostToolUse", "SessionEnd"):
            self.run_hook(payload(ev, tool_name="Bash", tool_input={}), ev, env={"CODEX_INDICATOR": ind})
        time.sleep(1.5)
        self.assertEqual(seen(2), ["subagent-stop codex"] * 2)
        # Missing script: nothing, exit 0.
        r, _ = self.run_hook(p, "SubagentStop", env={"CODEX_INDICATOR": os.path.join(d, "nope.sh")})
        self.assertEqual((r.returncode, r.stdout), (0, b""))

    def test_kill_switch(self):
        self.fake.reply = json.dumps(DENY).encode()
        r, _ = self.run_hook(payload("PreToolUse", tool_name="Bash", tool_input={}), "PreToolUse",
                             env={"CODEX_PROGRESS_HOOK_OFF": "1"})
        self.assertEqual((r.returncode, r.stdout), (0, b""))
        self.assertEqual(self.fake.seen, [])


if __name__ == "__main__":
    unittest.main()
