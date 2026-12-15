"""Tests of codex-inbox (dot_local/bin/executable_codex-inbox), the Codex end
of tmux-mcp's mid-turn channel (`via codex hook`).

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/localbin -p 'test_codex_inbox.py' -v

The inbox is a temp dir (CODEX_INBOX_DIR); messages are written the way
tmux-mcp's codexInboxPost writes them, and a temp file stands in for the
thread's transcript (what Codex records: the hook's output, JSON-escaped).
"""
import importlib.machinery
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import unittest

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin",
                   "executable_codex-inbox")
SID = "01a277e5-c8ef-75f2-98f6-927e6c8ebecc"
IDS = re.compile(r"\[tmux-inbox ([^\]]+)\]")
# The script itself, for its OUT_MAX and render() (its main() is not run).
CI = importlib.machinery.SourceFileLoader("codex_inbox", BIN).load_module()


class Inbox(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="cxinbox-")
        self.tp = os.path.join(self.root, "rollout.jsonl")
        open(self.tp, "w").close()
        self.n = 0

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    @property
    def d(self):
        return os.path.join(self.root, SID)

    def files(self, sid=SID):
        d = os.path.join(self.root, sid)
        return sorted(f for f in os.listdir(d) if not f.startswith(".")) if os.path.isdir(d) else []

    def post(self, text, sid=SID):
        d = os.path.join(self.root, sid)
        os.makedirs(d, exist_ok=True)
        self.n += 1
        name = "%d-%06d-%s.msg" % (int(time.time() * 1000), self.n, "ab12cd34")
        with open(os.path.join(d, name), "w") as f:
            json.dump({"text": text}, f)
        return os.path.join(d, name)

    def record(self, out):
        """Codex records the answer in the transcript (as the rollout does)."""
        with open(self.tp, "a") as f:
            f.write(json.dumps({"payload": out}) + "\n")

    def age(self, seconds=10):
        for f in os.listdir(self.d):
            p = os.path.join(self.d, f)
            t = os.path.getmtime(p) - seconds
            os.utime(p, (t, t))

    def run_hook(self, event, sid=SID, raw=None, argv_event=None, tp=True):
        p = {"session_id": sid, "hook_event_name": event, "turn_id": "t"}
        if tp:
            p["transcript_path"] = self.tp
        r = subprocess.run(["python3", BIN, argv_event or event], input=raw if raw is not None else json.dumps(p),
                           capture_output=True, text=True, env=dict(os.environ, CODEX_INBOX_DIR=self.root), timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout) if r.stdout.strip() else None

    @staticmethod
    def body(out):
        return out["reason"] if "decision" in out else out["hookSpecificOutput"]["additionalContext"]

    def test_post_tool_use_hands_every_waiting_message_as_context_in_order(self):
        self.post("[message from @a] first")
        self.post("[message from @b] second")
        out = self.run_hook("PostToolUse")
        ctx = out["hookSpecificOutput"]
        self.assertEqual(ctx["hookEventName"], "PostToolUse")
        self.assertIn("message_agent", ctx["additionalContext"])  # the header says how to reply
        self.assertLess(ctx["additionalContext"].index("first"), ctx["additionalContext"].index("second"))
        self.assertEqual(len(IDS.findall(ctx["additionalContext"])), 2)
        # printed: offered, waiting for the transcript to show it
        self.assertEqual([f.endswith(".offered") for f in self.files()], [True, True])
        self.record(out)
        self.assertIsNone(self.run_hook("PostToolUse"))  # the same event twice: nothing new
        self.assertEqual(self.files(), [])                # confirmed: gone

    def test_an_offer_codex_never_recorded_is_offered_again(self):
        # Printed, then dropped on the way (the progress hook's 1 MB cap, a
        # kill, Codex): not in the transcript. Not judged for OFFER_GRACE_S.
        self.post("lost on the way")
        self.assertIsNotNone(self.run_hook("PostToolUse"))
        self.assertIsNone(self.run_hook("PostToolUse"))   # too young to judge
        self.age()
        out = self.run_hook("Stop")
        self.assertEqual(out["decision"], "block")
        self.assertIn("lost on the way", out["reason"])

    def test_a_hook_killed_after_claiming_is_offered_again(self):
        f = self.post("claimed then killed")
        dead = subprocess.Popen(["true"])
        dead.wait()
        os.rename(f, "%s.claimed.%d" % (f, dead.pid))
        self.age()
        out = self.run_hook("PostToolUse")
        self.assertIn("claimed then killed", self.body(out))
        # A claim by a run still alive (this test's own pid) is left alone.
        g = self.post("in flight")
        os.rename(g, "%s.claimed.%d" % (g, os.getpid()))
        self.age()
        self.record(out)
        self.assertIsNone(self.run_hook("PostToolUse"))
        self.assertTrue(os.path.exists("%s.claimed.%d" % (g, os.getpid())))

    def test_more_than_a_megabyte_waits_its_turn_and_all_of_it_arrives(self):
        big = ["%d:%s" % (i, chr(65 + i) * (300 * 1024)) for i in range(5)]  # 1.5 MB in all
        for t in big:
            self.post(t)
        got = []
        for _ in range(10):
            out = self.run_hook("PostToolUse")
            if not out:
                break
            raw = json.dumps(out)
            self.assertLess(len(raw.encode()), 1024 * 1024)  # under codex-progress-hook's cap
            got += [m for m in big if m in self.body(out)]
            self.record(out)
        self.assertEqual(got, big)
        self.assertEqual(self.files(), [])

    def drain(self, msgs, event="PostToolUse"):
        """Runs the hook until nothing is offered; every answer stays under
        OUT_MAX as printed and under the progress hook's 1 MiB after its own
        json.dumps (merged() re-dumps it with a few KB of its own)."""
        got = []
        for _ in range(20):
            out = self.run_hook(event)
            if not out:
                break
            self.assertLessEqual(len(json.dumps(out)), CI.OUT_MAX)
            self.assertLess(len((json.dumps(out) + "\n").encode()) + 64 * 1024, 1024 * 1024)
            got += [m for m in msgs if m in self.body(out)]
            self.record(out)
            self.age()
        return got

    def test_cjk_emoji_and_control_characters_are_sized_as_printed(self):
        # ~200 KiB of UTF-8 each, but 6x / 3x / 6x that once JSON-escaped:
        # sized by UTF-8 they would go out as one answer of ~2 MiB and be
        # dropped by the progress hook, again and again.
        msgs = ["cjk " + "漢字" * 35000,             # 3 B UTF-8, 6 printed
                "emoji " + "\U0001f600" * 22000,            # 4 B UTF-8, 12 printed
                "ctl " + "\x01\x1f\t\n\"\\" * 15000,        # 6, 6, 2, 2, 2, 2 printed
                "mixed é中\U0001f680\x07 " * 8000]
        for t in msgs:
            self.post(t)
        self.assertEqual(self.drain(msgs), msgs)
        self.assertEqual(self.files(), [])

    def answer_size(self, name, text, event="PostToolUse"):
        return len(json.dumps(CI.render(event, [(name, text)])))

    def test_a_message_exactly_at_the_limit_goes_one_byte_over_waits(self):
        for over in (0, 1):
            f = self.post("x")
            name = os.path.basename(f)
            # emoji (12 printed) then ASCII to land exactly on OUT_MAX + over
            text = "\U0001f600" * 40000
            text += "a" * (CI.OUT_MAX + over - self.answer_size(name, text, "Stop"))
            with open(f, "w") as fh:
                json.dump({"text": text}, fh)
            self.assertEqual(self.answer_size(name, text, "Stop"), CI.OUT_MAX + over)
            out = self.run_hook("Stop")
            if over:
                # Too big for any answer: left waiting for tmux-mcp to queue
                # it after the turn, and the turn is NOT marked continuing.
                self.assertIsNone(out)
                self.assertEqual(self.files(), [name])
                self.assertFalse(os.path.exists(os.path.join(self.d, ".continuing")))
            else:
                self.assertEqual(len(json.dumps(out)), CI.OUT_MAX)
                self.assertTrue(os.path.exists(os.path.join(self.d, ".continuing")))
                self.record(out)
                self.assertIsNone(self.run_hook("Stop"))  # confirmed, the turn ends
                self.assertEqual(self.files(), [])

    def test_an_oversize_message_does_not_hold_up_the_ones_after_it(self):
        big = self.post("漢" * (CI.OUT_MAX // 6))  # alone it prints past OUT_MAX
        self.post("small after it")
        out = self.run_hook("PostToolUse")
        self.assertIn("small after it", self.body(out))
        self.assertNotIn("漢", self.body(out))
        self.assertTrue(os.path.exists(big))  # still waiting, untouched

    def test_user_prompt_submit_too(self):
        self.post("hi")
        out = self.run_hook("UserPromptSubmit")
        self.assertEqual(out["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit")
        self.assertIn("hi", out["hookSpecificOutput"]["additionalContext"])

    def test_stop_continues_the_turn_and_marks_it_continuing(self):
        cont = os.path.join(self.d, ".continuing")
        self.post("one more thing")
        out = self.run_hook("Stop")
        self.assertEqual(out["decision"], "block")
        self.assertIn("one more thing", out["reason"])
        self.assertTrue(os.path.exists(cont))
        # a tool call in the continued turn keeps it fresh
        t = time.time() - 100
        os.utime(cont, (t, t))
        self.record(out)
        self.run_hook("PostToolUse")
        self.assertGreater(os.path.getmtime(cont), time.time() - 5)
        # the next Stop with nothing to hand over: the turn ends, mark gone
        self.assertIsNone(self.run_hook("Stop"))
        self.assertFalse(os.path.exists(cont))
        # a new turn clears a mark an interrupted turn left behind
        open(cont, "w").close()
        self.run_hook("UserPromptSubmit")
        self.assertFalse(os.path.exists(cont))

    def test_every_run_leaves_seen_and_the_transcript_path(self):
        for ev in ("UserPromptSubmit", "PostToolUse", "Stop", "SessionStart"):
            sid = "01a277e5-0000-7000-8000-%012d" % len(ev)
            self.assertIsNone(self.run_hook(ev, sid=sid))
            self.assertTrue(os.path.isfile(os.path.join(self.root, sid, ".seen")), ev)
            self.assertEqual(open(os.path.join(self.root, sid, ".transcript")).read(), self.tp)

    def test_other_events_and_other_threads_take_nothing(self):
        f = self.post("for me")
        self.assertIsNone(self.run_hook("PreToolUse"))
        self.assertIsNone(self.run_hook("PostToolUse", sid="01a277e5-ffff-7000-8000-000000000000"))
        self.assertTrue(os.path.exists(f))

    def test_a_withdrawn_message_is_skipped(self):
        f = self.post("withdrawn")
        os.rename(f, f + ".withdrawn.1")  # tmux-mcp took it back
        self.post("still here")
        out = self.run_hook("PostToolUse")
        self.assertNotIn("withdrawn", self.body(out))
        self.assertIn("still here", self.body(out))

    def test_no_transcript_known_a_printed_offer_counts_as_delivered(self):
        self.post("x")
        self.assertIsNotNone(self.run_hook("PostToolUse", tp=False))
        self.age()
        self.assertIsNone(self.run_hook("PostToolUse", tp=False))
        self.assertEqual(self.files(), [])

    def test_fails_open_on_bad_input(self):
        self.post("x")
        for raw in ("", "not json", "[]", json.dumps({"session_id": "../etc", "hook_event_name": "Stop"}),
                    json.dumps({"hook_event_name": "PostToolUse"})):
            r = subprocess.run(["python3", BIN, "PostToolUse"], input=raw, capture_output=True, text=True,
                               env=dict(os.environ, CODEX_INBOX_DIR=self.root), timeout=10)
            self.assertEqual((r.returncode, r.stdout), (0, ""), raw)
        # a broken message file is dropped, the rest still delivered
        with open(os.path.join(self.d, "%d-000099-zz.msg" % int(time.time() * 1000)), "w") as fh:
            fh.write("{broken")
        out = self.run_hook("PostToolUse")
        self.assertIn("x", self.body(out))

    def test_argv_event_is_only_a_fallback(self):
        self.post("y")
        raw = json.dumps({"session_id": SID})
        out = self.run_hook("PostToolUse", raw=raw, argv_event="Stop")
        self.assertEqual(out["decision"], "block")

    def test_fast(self):
        self.post("z")
        t = time.time()
        self.run_hook("PostToolUse")
        self.assertLess(time.time() - t, 1.0)


if __name__ == "__main__":
    unittest.main()
