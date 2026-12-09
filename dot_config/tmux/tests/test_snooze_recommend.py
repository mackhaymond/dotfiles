"""snooze-recommend.py: the snooze time an agent's latest reply recommends
("SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL <date>"), for snooze.sh's menu.

The module is loaded from scripts/ (its time reader, snooze-when.py, beside
it). "Now" is SNOOZE_NOW and TZ is America/Denver, as in test_snooze.py.
Transcripts are fixtures written per test; the Claude session lookup reads a
fake CLAUDE_CONFIG_DIR. Run with unittest or pytest.
"""
import importlib.util
import json
import os
from datetime import datetime, timezone
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parents[1]
HELPER = HERE / "scripts" / "executable_snooze-recommend.py"
TZ = ZoneInfo("America/Denver")
PY = "/usr/bin/python3" if os.path.exists("/usr/bin/python3") else shutil.which("python3")


def local(y, mo, d, h=0, mi=0):
    return int(datetime(y, mo, d, h, mi, tzinfo=TZ).timestamp())


def iso(t):
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.123Z")


# Mon 2026-11-16 10:15 MST.
NOW = local(2026, 11, 16, 10, 15)


def load():
    spec = importlib.util.spec_from_file_location("snooze_recommend", HELPER)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class Base(unittest.TestCase):
    def setUp(self):
        self.old_env = dict(os.environ)
        self.addCleanup(self.restore)
        os.environ["TZ"] = "America/Denver"
        time.tzset()
        os.environ["SNOOZE_NOW"] = str(NOW)
        os.environ.pop("SNOOZE_WHEN", None)
        os.environ.pop("CLAUDE_CONFIG_DIR", None)
        self.m = load()
        self.tmp = Path(tempfile.mkdtemp(prefix="snzrec-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def restore(self):
        os.environ.clear()
        os.environ.update(self.old_env)
        time.tzset()

    def rec(self, reply, at=NOW):
        return self.m.recommended(reply, at)


class Line(Base):
    def test_forms_of_the_line(self):
        jan3 = local(2027, 1, 3, 9)
        for text in ("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**",
                     "SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3",                 # no bold
                     "**SAFE TO SETTLE: RECOMMEND SNOOZE UNTIL Jan 3**",             # colon
                     "**SAFE TO SETTLE - RECOMMEND SNOOZE UNTIL Jan 3**",            # dash
                     "**SAFE TO SETTLE — RECOMMEND SNOOZE UNTIL Jan 3**",       # em dash
                     "**SAFE TO SETTLE RECOMMEND SNOOZE UNTIL Jan 3**",              # nothing
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL:** Jan 3",
                     "  **SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL** Jan 3  ",
                     "Safe to settle, recommend snooze until jan 3",                 # any case
                     "__SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3__",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**: the grades post then.",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3** — then rerun CI",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3 (when grades post)**",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3; then rerun**",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3, when the grades post**",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3 then rerun the deploy**",
                     "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan. 3.**"):
            with self.subTest(text=text):
                self.assertEqual(self.rec("Done.\n\n" + text), (jan3, self.rec(text)[1]))

    def test_date_forms(self):
        for words, want in (("Jan 3", local(2027, 1, 3, 9)),
                            ("January 3, 2027", local(2027, 1, 3, 9)),
                            ("2027-01-03", local(2027, 1, 3, 9)),
                            ("Sun Jan 3", local(2027, 1, 3, 9)),
                            ("Sunday, January 3, 2027", local(2027, 1, 3, 9)),
                            ("Monday", local(2026, 11, 23, 9)),
                            ("tomorrow 9am", local(2026, 11, 17, 9)),
                            ("tomorrow at 2pm", local(2026, 11, 17, 14)),
                            ("Jan 3, 2pm", local(2027, 1, 3, 14)),
                            ("Jan 3 at 9 a.m.", local(2027, 1, 3, 9)),
                            ("Fri 9:30am", local(2026, 11, 20, 9, 30)),
                            ("12/1", local(2026, 12, 1, 9)),
                            ("next week", local(2026, 11, 23, 9)),
                            ("end of the month", local(2026, 11, 30, 17)),
                            ("3 days", NOW + 3 * 86400)):
            with self.subTest(words=words):
                r = self.rec("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL %s**" % words)
                self.assertIsNotNone(r, words)
                self.assertEqual(r[0], want, (words, datetime.fromtimestamp(r[0], TZ)))

    def test_trailing_words_are_cut_not_read(self):
        S = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL %s**"
        self.assertEqual(self.rec(S % "Monday 9am when CI is green")[0], local(2026, 11, 23, 9))
        self.assertEqual(self.rec(S % "Monday 9am when CI is green")[1], "Monday 9am")
        # Past a comma only into the rest of a date or a time.
        self.assertEqual(self.rec(S % "Jan 3, 2 weeks after launch")[0], local(2027, 1, 3, 9))
        self.assertEqual(self.rec(S % "Jan 3, 2")[0], local(2027, 1, 3, 9))
        self.assertEqual(self.rec(S % "Jan 3, at 2")[0], local(2027, 1, 3, 14))

    def test_no_recommendation(self):
        for reply in ("", "All done.", "**SAFE TO SETTLE**", "**SAFE TO SETTLE, RECOMMEND PARK**: context",
                      "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL <date>**",
                      "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL whenever**",
                      "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL**",
                      "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL the grades post**",
                      # Already past (today, 9:00 < 10:15).
                      "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL today 9am**",
                      # Not the line's form: prose, a bullet, a quote, a code fence.
                      "I'd say SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3",
                      "- **SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**",
                      "> SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3",
                      "```\n**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**\n```",
                      "RECOMMEND SNOOZE UNTIL Jan 3",
                      "**SAFE TO SETTLE, SNOOZE UNTIL Jan 3**"):
            with self.subTest(reply=reply):
                self.assertIsNone(self.rec(reply))

    def test_the_last_settle_line_decides(self):
        snooze = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**"
        self.assertIsNone(self.rec(snooze + "\n\nOn second thought:\n\n**SAFE TO SETTLE**"))
        self.assertEqual(self.rec("**SAFE TO SETTLE**\n" + snooze)[0], local(2027, 1, 3, 9))
        self.assertEqual(self.rec(snooze + "\n\n**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 5**")[0],
                         local(2027, 1, 5, 9))

    def test_settle_verdict(self):
        """THE SETTLE VERDICT (@agent_settle): the reply's last non-empty
        line, when bold, decides; park, snooze with its epoch, else settle (a
        date that does not read or has passed included); a reason after the
        bold part changes nothing; no bold line (prose, a bullet, a fence) is
        none."""
        v = lambda reply: self.m.settle_verdict(reply, NOW)
        self.assertEqual(v("Done.\n\n**SAFE TO SETTLE**"), "settle")
        self.assertEqual(v("**SAFE TO SETTLE, RECOMMEND PARK**: worth keeping, likely picked up again"), "park")
        self.assertEqual(v("__SAFE TO SETTLE; recommend park__"), "park")
        self.assertEqual(v("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**: the grades post then"),
                         "snooze %d" % local(2027, 1, 3, 9))
        for unread in ("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL the grades post**",
                       "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL today 9am**"):
            self.assertEqual(v(unread), "settle", unread)
        self.assertEqual(v("**SAFE TO SETTLE, RECOMMEND PARK**\n\nlater:\n\n**SAFE TO SETTLE**"), "settle")
        for none in ("", "All done.", "SAFE TO SETTLE", "I'd say SAFE TO SETTLE",
                     "- **SAFE TO SETTLE**", "```\n**SAFE TO SETTLE**\n```"):
            self.assertIsNone(v(none), none)

    def test_settle_verdict_ends_the_reply(self):
        """The verdict must END the reply: a bold line mid-reply with more
        after it (prose, a sentence starting with the words, a code block) is
        none; trailing blank lines and a reason on the line itself are fine;
        a code block before it is no matter. The snooze menu keeps its looser
        rule (the last such line anywhere)."""
        v = lambda reply: self.m.settle_verdict(reply, NOW)
        self.assertEqual(v("Done.\n\n**SAFE TO SETTLE, RECOMMEND PARK**: likely picked up again\n\n  \n"), "park")
        self.assertEqual(v("```\nls\n```\n\n**SAFE TO SETTLE**"), "settle")
        for mid in ("**SAFE TO SETTLE**\n\nOne more thing: CI is still running.",
                    "**SAFE TO SETTLE, RECOMMEND PARK**\nSAFE TO SETTLE means nothing is out.",
                    "**SAFE TO SETTLE**\n\n```\nlog\n```"):
            self.assertIsNone(v(mid), mid)
        snooze = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**\n\nThen re-check."
        self.assertIsNone(v(snooze))
        self.assertEqual(self.rec(snooze)[0], local(2027, 1, 3, 9))

    def test_read_as_of_the_reply(self):
        S = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL %s**"
        # Written Sunday 20:00: "tomorrow 9am" is Monday 9:00 — past by now (10:15).
        self.assertIsNone(self.rec(S % "tomorrow 9am", at=local(2026, 11, 15, 20)))
        # Written Sunday 20:00: "tomorrow 2pm" is today 14:00.
        self.assertEqual(self.rec(S % "tomorrow 2pm", at=local(2026, 11, 15, 20))[0], local(2026, 11, 16, 14))
        # Written last Thursday: "Monday" was today 9:00, past.
        self.assertIsNone(self.rec(S % "Monday", at=local(2026, 11, 12, 15)))
        # "in 3 days" counts from the reply.
        self.assertEqual(self.rec(S % "in 3 days", at=NOW - 86400)[0], NOW + 2 * 86400)

    def test_labels(self):
        L = self.m.label
        self.assertEqual(L(local(2026, 11, 16, 18)), "today 18:00")
        self.assertEqual(L(local(2026, 11, 17, 9)), "tomorrow 9:00")
        self.assertEqual(L(local(2026, 11, 20, 9, 30)), "Fri 9:30")
        self.assertEqual(L(local(2026, 11, 23, 9)), "Mon Nov 23 9:00")
        self.assertEqual(L(local(2027, 1, 3, 9)), "Sun Jan 3 2027 9:00")


def jl(path, *entries):
    Path(path).write_text("".join((e if isinstance(e, str) else json.dumps(e)) + "\n" for e in entries))
    return str(path)


SNOOZE = "Wrapped up.\n\n**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL tomorrow 2pm** — CI reruns then."
WANT = local(2026, 11, 17, 14)


def cu(text, **kw):
    e = {"type": "user", "message": {"role": "user", "content": text}}
    e.update(kw)
    return e


def ca(*blocks, mid="m1", ts=NOW - 600, **kw):
    e = {"type": "assistant", "timestamp": iso(ts),
         "message": {"role": "assistant", "id": mid,
                     "content": [b if isinstance(b, dict) else {"type": "text", "text": b} for b in blocks]}}
    e.update(kw)
    return e


class Transcripts(Base):
    def reply(self, kind, *entries):
        p = jl(self.tmp / ("t-%s.jsonl" % kind), *entries)
        reply, at = self.m.latest_reply(kind, p)
        return reply, at

    def test_claude_latest_message(self):
        r, at = self.reply("claude", cu("do it"), ca("Working.", {"type": "tool_use", "id": "t", "name": "x"}, mid="a"),
                           cu([{"type": "tool_result", "tool_use_id": "t", "content": "ok"}]),
                           ca(SNOOZE, mid="b", ts=NOW - 60))
        self.assertEqual(r, SNOOZE)
        self.assertEqual(at, NOW - 60)
        self.assertEqual(self.m.recommended(r, at)[0], WANT)

    def test_claude_message_split_over_entries(self):
        r, _ = self.reply("claude", cu("do it"), ca("Part one.", mid="z"),
                          ca("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**", mid="z"))
        self.assertIn("Part one.", r)
        self.assertEqual(self.m.recommended(r, NOW)[0], local(2027, 1, 3, 9))

    def test_claude_only_the_last_message(self):
        # The line in an earlier message of the turn, a later one without it.
        r, _ = self.reply("claude", cu("do it"), ca(SNOOZE, mid="a"), ca("One more thing: done.", mid="b"))
        self.assertEqual(r, "One more thing: done.")
        self.assertIsNone(self.m.recommended(r, NOW))

    def test_claude_newer_prompt_voids_it(self):
        for prompt in (cu("and now this"), cu([{"type": "text", "text": "[message from @w] more"}])):
            with self.subTest(prompt=prompt):
                self.assertEqual(self.reply("claude", cu("do it"), ca(SNOOZE), prompt), (None, None))

    def test_claude_skips_meta_and_sidechain(self):
        r, _ = self.reply("claude", cu("do it"), ca(SNOOZE, mid="a"),
                          cu("<system-reminder>x</system-reminder>", isMeta=True),
                          ca("A subagent's text.", mid="s", isSidechain=True),
                          {"type": "system", "subtype": "stop_hook_summary"})
        self.assertEqual(r, SNOOZE)

    def test_newer_reply_without_the_line(self):
        r, _ = self.reply("claude", cu("do it"), ca(SNOOZE, mid="a"), cu("ok, one more"),
                          ca("Done, nothing else.", mid="b"))
        self.assertIsNone(self.m.recommended(r, NOW))

    def test_timestamp_missing_uses_mtime(self):
        p = jl(self.tmp / "t.jsonl", cu("x"), {"type": "assistant", "message": {"content": [
            {"type": "text", "text": SNOOZE}]}})
        os.utime(p, (NOW - 120, NOW - 120))
        self.assertEqual(self.m.latest_reply("claude", p), (SNOOZE, NOW - 120))

    def test_bounded_tail_grows_only_when_it_saw_nothing(self):
        self.m.TAIL = 1024
        big = {"type": "user", "message": {"content": [{"type": "tool_result", "content": "x" * 5000}]}}
        p = jl(self.tmp / "t.jsonl", cu("do it"), ca(SNOOZE), big)
        self.assertEqual(self.m.latest_reply("claude", p)[0], SNOOZE)
        # The file's head is not reread once a tail holds a prompt.
        p = jl(self.tmp / "u.jsonl", ca(SNOOZE, mid="old"), {"type": "pad", "x": "y" * 5000}, cu("new prompt"))
        self.assertEqual(self.m.latest_reply("claude", p), (None, None))

    def test_codex(self):
        line = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**"
        r, at = self.reply("codex",
                           {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                               {"type": "input_text", "text": "<environment_context>x</environment_context>"}]}},
                           {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                               {"type": "input_text", "text": "do it"}]}},
                           {"timestamp": iso(NOW - 30), "type": "response_item", "payload": {
                               "type": "message", "role": "assistant", "content": [
                                   {"type": "output_text", "text": "Done.\n" + line}]}},
                           {"timestamp": iso(NOW - 29), "type": "event_msg", "payload": {
                               "type": "task_complete", "last_agent_message": "Done.\n" + line}})
        self.assertEqual(r, "Done.\n" + line)
        self.assertEqual(at, NOW - 29)
        self.assertEqual(self.m.recommended(r, at)[0], local(2027, 1, 3, 9))
        # Context injected after the reply is no prompt.
        r, _ = self.reply("codex", {"type": "response_item", "payload": {"type": "message", "role": "assistant",
                                                                         "content": [{"type": "output_text",
                                                                                      "text": line}]}},
                          {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                              {"type": "input_text", "text": "<environment_context>y</environment_context>"}]}})
        self.assertEqual(r, line)

    def test_copilot_and_agy(self):
        line = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**"
        r, _ = self.reply("copilot", {"type": "user.message", "data": {"content": "go"}},
                          {"type": "assistant.message", "data": {"content": line}},
                          {"type": "assistant.message", "data": {"content": "", "toolRequests": []}})
        self.assertEqual(r, line)
        r, at = self.reply("agy", {"type": "USER_INPUT", "content": "go"},
                           {"type": "PLANNER_RESPONSE", "content": line, "created_at": "2026-11-16T17:00:00Z"})
        self.assertEqual((r, at), (line, local(2026, 11, 16, 10)))
        self.assertEqual(self.reply("agy", {"type": "PLANNER_RESPONSE", "content": line},
                                    {"type": "USER_INPUT", "content": "again"}), (None, None))


class Lookup(Base):
    """`window`: from the window's fields to the transcript, end to end
    through the CLI as snooze.sh runs it (-I -S)."""

    def setUp(self):
        super().setUp()
        self.cdir = self.tmp / "claude"
        (self.cdir / "sessions").mkdir(parents=True)
        (self.cdir / "projects" / "-x-proj").mkdir(parents=True)

    def session(self, pid, sid, tmux, updated=1):
        (self.cdir / "sessions" / ("%d.json" % pid)).write_text(json.dumps(
            {"pid": pid, "sessionId": sid, "tmux": tmux, "updatedAt": updated}))

    def transcript(self, sid, *entries):
        return jl(self.cdir / "projects" / "-x-proj" / (sid + ".jsonl"), *entries)

    def cli(self, *args, stdin=""):
        env = dict(os.environ, CLAUDE_CONFIG_DIR=str(self.cdir), HOME=str(self.tmp))
        r = subprocess.run([PY, "-I", "-S", str(HELPER), *args], env=env, input=stdin,
                           capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_claude_window(self):
        self.session(os.getpid(), "sid-1", "main:@7.%12")
        self.transcript("sid-1", cu("go"), ca(SNOOZE))
        self.assertEqual(self.cli("window", "claude", "", "@7", "%12", "", ""), "%d\ttomorrow 14:00\n" % WANT)
        # Another pane: nothing.
        self.assertEqual(self.cli("window", "claude", "", "@7", "%13", "", ""), "")
        # "%1" is not "%12".
        self.assertEqual(self.cli("window", "claude", "", "@7", "%1", "", ""), "")

    def test_dead_or_older_session_records(self):
        self.session(os.getpid(), "sid-new", "main:@7.%12", updated=5)
        self.session(2 ** 22 + 12345, "sid-dead", "main:@7.%12", updated=9)    # no such pid
        self.session(os.getppid(), "sid-old", "main:@7.%12", updated=1)
        self.transcript("sid-new", cu("go"), ca("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**"))
        self.transcript("sid-dead", cu("go"), ca("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 9**"))
        self.transcript("sid-old", cu("go"), ca("**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 7**"))
        self.assertEqual(self.cli("window", "claude", "", "@7", "%12", "", "").split("\t")[0],
                         str(local(2027, 1, 3, 9)))

    def test_codex_and_copilot_by_their_window_options(self):
        line = "**SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL Jan 3**"
        roll = jl(self.tmp / "rollout.jsonl", {"type": "event_msg", "payload": {
            "type": "task_complete", "last_agent_message": line}})
        self.assertTrue(self.cli("window", "codex", "", "@7", "%12", roll, "").startswith(str(local(2027, 1, 3, 9))))
        ev = jl(self.tmp / "events.jsonl", {"type": "assistant.message", "data": {"content": line}})
        self.assertTrue(self.cli("window", "copilot", "", "@7", "%12", "", ev).startswith(str(local(2027, 1, 3, 9))))

    def test_nothing_is_never_an_error(self):
        for args in (("window", "claude", "", "@7", "%12", "", ""), ("window", "opencode", "", "@7", "%1", "", ""),
                     ("window", "codex", "", "@7", "%1", "/nonexistent", ""), ("window", "claude", "", "", "", "", ""),
                     ("window", "claude", "", "@7", "../x", "", ""), ("file", "claude", "/nonexistent")):
            with self.subTest(args=args):
                self.assertEqual(self.cli(*args), "")
        # A sessionId that would leave projects/ is not followed.
        self.session(os.getpid(), "../../x", "main:@7.%12")
        self.assertEqual(self.cli("window", "claude", "", "@7", "%12", "", ""), "")

    def test_a_broken_reader_is_no_recommendation(self):
        bad = self.tmp / "when.py"
        bad.write_text("raise SystemError\n")
        self.session(os.getpid(), "sid-1", "main:@7.%12")
        self.transcript("sid-1", cu("go"), ca(SNOOZE))
        os.environ["SNOOZE_WHEN"] = str(bad)
        self.assertEqual(self.cli("window", "claude", "", "@7", "%12", "", ""), "")

    def test_text_verb(self):
        self.assertEqual(self.cli("text", "--at", str(NOW), stdin=SNOOZE), "%d\ttomorrow 14:00\n" % WANT)
        self.assertEqual(self.cli("text", stdin="**SAFE TO SETTLE**"), "")

    def test_settle_verb(self):
        self.assertEqual(self.cli("settle", "--at", str(NOW), stdin=SNOOZE), "snooze %d\n" % WANT)
        self.assertEqual(self.cli("settle", stdin="ok\n**SAFE TO SETTLE**"), "settle\n")
        self.assertEqual(self.cli("settle", stdin="**SAFE TO SETTLE, RECOMMEND PARK**"), "park\n")
        self.assertEqual(self.cli("settle", stdin="nothing to say"), "")


if __name__ == "__main__":
    unittest.main()
