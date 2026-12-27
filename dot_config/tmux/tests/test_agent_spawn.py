"""agent-spawn (dot_local/bin/executable_agent-spawn), its abby-delegate shim,
agent-launch.sh's `table` verb and agent-self-lib.sh: external subagents
(plan: external-subagents/plan.md §2.1-2.3).

Unit tests load the CLI as a module: the per-harness transcript readers on
the fixtures in tests/fixtures/agent-spawn/ (one per harness), the launch
lines built from agent-launch.sh's table, the exit codes (A1), Codex hook
trust and Grok leader mode.

Live tests run against a PRIVATE tmux server (`tmux -L <unique> -f
/dev/null`, a private short TMUX_TMPDIR, TMUX unset, killed in cleanup). No
real agent ever runs: the server's default-command is a FAKE HARNESS that
records the tab's ZSH_AUTOSTART and env, prints a startup dialog when told
to, and (when told to) plays one turn the way the hooks would: running with
@agent_turn_start / @agent_turn_origin, then idle with @agent_turn_end,
reply.md, @agent_reply_at and @agent_spawn_result=ready (U1's writes). Other
cases set those options directly. tmux-mcp is a stub HTTP server in this
process (TMUX_MCP_URL); the token comes from the fake HOME's token file.
Run with unittest or pytest.
"""
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
from unittest import mock
import threading
import time
import unittest
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TMUXDIR = Path(__file__).resolve().parent.parent           # dot_config/tmux
CHEZ = TMUXDIR.parent.parent
SPAWN = CHEZ / "dot_local/bin/executable_agent-spawn"
SHIM = CHEZ / "dot_local/bin/executable_abby-delegate"
SCRIPTS = TMUXDIR / "scripts"
LAUNCH = SCRIPTS / "executable_agent-launch.sh"
FIX = TMUXDIR / "tests/fixtures/agent-spawn"
REAL_TMUX = shutil.which("tmux")
STATUS_BIN = os.environ.get("AGENT_STATUS_BIN") or os.path.expanduser("~/.cache/agent-state/target/release/agent-status")


def load_cli():
    ldr = importlib.machinery.SourceFileLoader("agent_spawn_cli", str(SPAWN))
    spec = importlib.util.spec_from_loader("agent_spawn_cli", ldr)
    mod = importlib.util.module_from_spec(spec)
    ldr.exec_module(mod)
    return mod


AS = load_cli()


def write_exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Unit(unittest.TestCase):
    def test_not_started_screens(self):
        v = AS.startup_verdict
        # A known dialog: named by its question, after DIALOG_AFTER.
        self.assertEqual(v(SCREEN_TRUST, "claude", 10), ("dialog", "startup dialog: Quick safety check: "
                                                                  "Is this a project you created or one you trust?"))
        self.assertEqual(v(SCREEN_TRUST, "claude", AS.DIALOG_AFTER - 1), ("wait", None))
        self.assertEqual(v(" Is this a project you trust?\n \u276f 1. Yes\n", "claude", 10),
                         ("dialog", "startup dialog: Is this a project you trust?"))
        codex = ("> You are running Codex in /private/tmp\n\n"
                 "\u203a 1. Yes, allow Codex to work in this folder without asking for approval\n"
                 "  2. Require approval of edits and commands\n")
        self.assertEqual(v(codex, "codex", 10),
                         ("dialog", "startup dialog: Yes, allow Codex to work in this folder without asking for approval"))
        # Prompt boxes (a menu row is none): the harness is up.
        for text, kind in ((SCREEN_CLAUDE_BOX, "claude"), ("\u256d\u2500\u2500\u2500\u2500\u256e\n\u2502 > hi \u2502\n"
                           "\u2570\u2500\u2500\u2500\u2500\u256f\n", "claude"),
                           (">_ OpenAI Codex\n\n\u203a Ask Codex to do anything\n", "codex"),
                           ("  \u2503 Ask anything\n  \u2579\u2580\u2580\u2580\u2580\u2580\u2580\n", "opencode"),
                           ("\u2500\u2500\u2500\u2500\u2500\u2500\n> \n\u2500\u2500\u2500\u2500\u2500\u2500\n", "agy")):
            for age in (1, 40, 90):
                self.assertEqual(v(text, kind, age), ("box", None), text)
        # Anything else: not started, past NOT_STARTED_AFTER (a prompt line
        # first); a blank or loading screen only past GRACE.
        login = "  Welcome to Grok CLI\n\n  Please paste your API key:\n"
        self.assertEqual(v(login, "grok", AS.NOT_STARTED_AFTER - 1), ("wait", None))
        self.assertEqual(v(login, "grok", AS.NOT_STARTED_AFTER), ("screen", "not started: Please paste your API key:"))
        self.assertEqual(v("  Loading MCP servers...\n", "claude", AS.NOT_STARTED_AFTER + 1), ("wait", None))
        self.assertEqual(v("  Loading MCP servers...\n", "claude", AS.GRACE), ("screen", "not started: Loading MCP servers..."))
        self.assertEqual(v("", "claude", AS.NOT_STARTED_AFTER + 1), ("wait", None))
        self.assertEqual(v("\n\n", "claude", 70), ("screen", "not started: nothing on screen 70s after the spawn"))

    def test_exit_codes_are_pinned(self):
        self.assertEqual((AS.EXIT_DONE, AS.EXIT_NEEDS, AS.EXIT_FAILED, AS.EXIT_GONE, AS.EXIT_REFUSED,
                          AS.EXIT_PAUSED, AS.EXIT_TIMEOUT, AS.EXIT_USAGE), (0, 10, 11, 12, 13, 14, 75, 2))
        self.assertEqual((AS.STATUS_EXIT["cancelled"], AS.STATUS_EXIT["paused"]), (12, 14))
        r = subprocess.run(["python3", str(SPAWN), "wait"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)                       # argparse usage

    def test_id_format(self):
        ids = {AS.new_id() for _ in range(20)}
        for i in ids:
            self.assertRegex(i, r"^s-[0-9a-z]{6}[0-9a-z]{4}$")
            self.assertTrue(AS.valid_id(i))
        self.assertGreater(len(ids), 15)
        self.assertFalse(AS.valid_id("../x"))

    def test_one_line(self):
        self.assertEqual(AS.one_line("fix #3 | now;\n\tthen ;"), "fix 3 now; then")
        self.assertEqual(len(AS.one_line("é" * 200)), 80)

    def test_readers_on_fixtures(self):
        self.assertEqual(AS.read_claude(FIX / "claude.jsonl"), "Final part A.\n\nFinal part B: ünïcode kept.")
        self.assertEqual(AS.read_codex(FIX / "codex.jsonl"), "Codex final answer.")
        self.assertEqual(AS.read_copilot(FIX / "copilot-events.jsonl"), "Copilot final answer.")
        self.assertEqual(AS.read_agy(FIX / "agy-transcript.jsonl"), "Agy final answer.")
        self.assertEqual(AS.read_opencode_export((FIX / "opencode-export.json").read_text()), "OpenCode final answer.")
        self.assertEqual(AS.read_grok_export((FIX / "grok-export.md").read_text()),
                         "Grok final line one.\nGrok final line two.")
        self.assertIsNone(AS.read_claude(FIX / "missing.jsonl"))

    def test_table_and_launch_lines(self):
        env = dict(os.environ, LAUNCH_PATH="/nonexistent", LAUNCH_HOME="/nonexistent")
        env.pop("TMUX", None)
        out = subprocess.run(["bash", str(LAUNCH), "table"], capture_output=True, text=True, env=env).stdout
        rows = {l.split()[0]: l.split() for l in out.splitlines()}
        self.assertEqual(rows["opencode"], ["opencode", "o", "opencode", "opencode", "-", "--prompt", "-m", "0"])
        self.assertEqual(rows["aider"][5:7], ["-", "-"])
        AS.LAUNCH = str(LAUNCH)
        t = {k: dict(zip(("id", "letter", "cmd", "kind", "harness", "prompt", "model", "installed"), v))
             for k, v in rows.items()}
        f = "/s/s-x/task.md"
        # The launch prompt only points at the brief: the brief is never in
        # the harness's own argv (a `pkill -f` quoted from it killed a child).
        q = AS.sq(AS.pointer_prompt(f))
        self.assertIn(f, q)
        ad = "'--add-dir=/s/s-x' "
        old_home = AS.HOME
        AS.HOME = "/nonexistent"
        try:
            self.assertEqual(AS.launch_line(t["claude"], f, "opus"),
                             "unset CLAUDE_CONFIG_DIR ANTHROPIC_BASE_URL ANTHROPIC_CUSTOM_HEADERS; "
                             "command claude --model 'opus' " + ad + "-- " + q)
            self.assertEqual(AS.launch_line(t["abby"], f), "command abby " + ad + q)
            self.assertEqual(AS.launch_line(t["codex"], f, "m1"), "command codex -m 'm1' -- " + q)
            self.assertEqual(AS.launch_line(t["opencode"], f, "p/m"), "command opencode -m 'p/m' --prompt " + q)
            self.assertEqual(AS.launch_line(t["copilot"], f, auto=True),
                             "command copilot --allow-all-tools " + ad + "-i " + q)
            self.assertEqual(AS.launch_line(t["agy"], f, "g"), "command agy --model 'g' " + ad + "-i " + q)
            self.assertTrue(AS.launch_line(t["grok"], f).endswith("grok " + ad + "-- " + q))
            hq = AS.sq(AS.pointer_prompt(f, "[task from @a · agent-spawn s-x]"))
            self.assertTrue(hq.startswith("'[task from @a · agent-spawn s-x] Your task brief is in "))
            self.assertEqual(AS.launch_line(t["codex"], f, header="[task from @a · agent-spawn s-x]",
                                            on_exit="command '/b/agent-spawn' _exited s-x $?"),
                             "command codex -- " + hq + "; command '/b/agent-spawn' _exited s-x $?")
            # --resume (claude, codex): `--resume ID` before the pointer; with no
            # prompt, no pointer and no --add-dir at all.
            self.assertEqual(AS.launch_line(t["claude"], f, resume="abc-123-def", prompt=False,
                                            on_exit="command '/b/agent-spawn' _exited s-x $?"),
                             "unset CLAUDE_CONFIG_DIR ANTHROPIC_BASE_URL ANTHROPIC_CUSTOM_HEADERS; "
                             "command claude --resume 'abc-123-def'; command '/b/agent-spawn' _exited s-x $?")
            self.assertEqual(AS.launch_line(t["claude"], f, resume="abc-123-def"),
                             "unset CLAUDE_CONFIG_DIR ANTHROPIC_BASE_URL ANTHROPIC_CUSTOM_HEADERS; "
                             "command claude --resume 'abc-123-def' " + ad + "-- " + q)
            # codex: the `resume ID` subcommand after the global flags (as
            # closed-tabs.sh reopens one), the pointer after it.
            self.assertEqual(AS.launch_line(t["codex"], f, "m1", resume="abc-123-def", prompt=False,
                                            on_exit="command '/b/agent-spawn' _exited s-x $?"),
                             "command codex -m 'm1' resume 'abc-123-def'; command '/b/agent-spawn' _exited s-x $?")
            self.assertEqual(AS.launch_line(t["codex"], f, resume="abc-123-def"),
                             "command codex resume 'abc-123-def' -- " + q)
            for h in ("abby", "opencode", "grok"):
                with self.assertRaises(AS.Fail) as c:
                    AS.launch_line(t[h], f, resume="abc-123-def")
                self.assertEqual(c.exception.code, 13)
            with self.assertRaises(AS.Fail) as c:
                AS.launch_line(t["claude"], f, prompt=False)
            self.assertEqual(c.exception.code, 2)
            with self.assertRaises(AS.Fail) as c:
                AS.launch_line(dict(t["copilot"], prompt="-p"), f)
            self.assertEqual(c.exception.code, 13)
            with self.assertRaises(AS.Fail):
                AS.launch_line(t["aider"], f)
            # tmux-mcp's channel: claude and abby get claude-channels.sh's flag,
            # `=` form (variadic --channels must not eat the prompt); others don't.
            os.environ["AGENT_SPAWN_CHANNELS_LIB"] = str(SCRIPTS / "claude-channels.sh")
            try:
                ch = "'--channels=plugin:tmux-channel@tmux-mcp' "
                self.assertEqual(AS.launch_line(t["claude"], f, "opus"),
                                 "unset CLAUDE_CONFIG_DIR ANTHROPIC_BASE_URL ANTHROPIC_CUSTOM_HEADERS; "
                                 "command claude " + ch + "--model 'opus' " + ad + "-- " + q)
                self.assertEqual(AS.launch_line(t["abby"], f), "command abby " + ch + ad + q)
                self.assertEqual(AS.launch_line(t["codex"], f, "m1"), "command codex -m 'm1' -- " + q)
            finally:
                os.environ.pop("AGENT_SPAWN_CHANNELS_LIB", None)
        finally:
            AS.HOME = old_home

    def test_codex_trust_and_grok_leader(self):
        tmp = Path(tempfile.mkdtemp(prefix="as-unit-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        (tmp / ".codex").mkdir()
        hp = tmp / ".codex/hooks.json"
        hp.write_text(json.dumps({"hooks": {
            "SessionStart": [{"hooks": [{"command": "x"}]}, {"hooks": [{"command": "~/agent-tab-indicator.sh idle codex"}]}],
            "Stop": [{"hooks": [{"command": "~/agent-tab-indicator.sh done codex"}]}]}}))
        cfg = tmp / ".codex/config.toml"
        good = ('[hooks.state."%s:session_start:1:0"]\ntrusted_hash = "sha256:a"\n'
                '[hooks.state."%s:stop:0:0"]\ntrusted_hash = "sha256:b"\n') % (hp, hp)
        old = AS.HOME
        AS.HOME = str(tmp)
        try:
            cfg.write_text(good)
            self.assertIsNone(AS.codex_trust())
            cfg.write_text(good.split("[hooks.state.\"%s:stop" % hp)[0])
            self.assertIn("Stop", AS.codex_trust())
            (tmp / ".grok").mkdir()
            (tmp / ".grok/config.toml").write_text("[cli]\nuse_leader = true\n")
            os.environ["GROK_HOME"] = str(tmp / ".grok")
            self.assertTrue(AS.grok_leader())
        finally:
            AS.HOME = old
            os.environ.pop("GROK_HOME", None)


class DetachTitle(unittest.TestCase):
    """A detached Claude tab keeps its task title: agent-spawn writes it into
    the transcript as a rename (keep_task_title)."""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, True)
        self.tp = self.d / "t.jsonl"
        self.meta = {"id": "s-x", "task": "Sweep: cua-notch bugs", "created": 1,
                     "child": {"kind": "claude", "harness": "claude", "session_id": "abc", "transcript": str(self.tp)}}
        old, oldd = AS.load_meta, AS.TITLE_DRIFT_DIR
        AS.load_meta = lambda sid: self.meta
        AS.TITLE_DRIFT_DIR = str(self.d)
        self.addCleanup(setattr, AS, "load_meta", old)
        self.addCleanup(setattr, AS, "TITLE_DRIFT_DIR", oldd)
        (self.d / "abc").write_text("v\t1\nseen_ai\tAgent-spawn task brief\n")

    def test_the_task_title_is_appended_as_a_rename(self):
        self.tp.write_text("x" * (AS.TITLE_HEAD + 1))           # no trailing newline
        self.assertEqual(AS.keep_task_title("s-x", "%1", paint=False), "written")
        last = self.tp.read_text().splitlines()[-1]
        self.assertEqual(json.loads(last), {"type": "custom-title", "customTitle": "Sweep: cua-notch bugs", "sessionId": "abc"})
        self.assertEqual((self.d / "abc").read_text().splitlines()[-1], "seen_custom\tSweep: cua-notch bugs")

    def test_no_drift_state_yet_waits(self):
        self.tp.write_text("x" * (AS.TITLE_HEAD + 1))
        (self.d / "abc").unlink()
        self.assertEqual(AS.keep_task_title("s-x", "%1", paint=False), "wait")

    def test_fit_title_cuts_at_a_word(self):
        self.assertEqual(AS.fit_title("Sweep: tmux scripts and their failing tests"), "Sweep: tmux scripts and")
        self.assertEqual(AS.fit_title("short"), "short")

    def test_a_transcript_still_inside_the_launch_read_waits(self):
        self.tp.write_text("{}\n")
        self.assertEqual(AS.keep_task_title("s-x", "%1", paint=False), "wait")
        self.assertEqual(self.tp.read_text(), "{}\n")

    def test_an_adopted_tab_and_another_harness_are_left_alone(self):
        self.tp.write_text("x" * (AS.TITLE_HEAD + 1) + "\n")
        before = self.tp.read_text()
        self.meta["adopted"] = {"at": 1}
        self.assertEqual(AS.keep_task_title("s-x", "%1", paint=False), "skip")
        del self.meta["adopted"]
        self.meta["child"]["kind"] = "codex"
        self.assertEqual(AS.keep_task_title("s-x", "%1", paint=False), "skip")
        self.assertEqual(self.tp.read_text(), before)


class Observe(unittest.TestCase):
    """observe/collect on hand-made rows (no tmux)."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="as-obs-")
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.old = AS.STATE
        AS.STATE = self.dir
        self.addCleanup(setattr, AS, "STATE", self.old)
        self.t = AS.now()

    def meta(self, turns):
        sid = "s-" + uuid.uuid4().hex[:10]
        os.makedirs(os.path.join(self.dir, sid))
        m = {"id": sid, "created": self.t - 300, "mode": "async", "notify": True, "server": {},
             "parent": {"window": "@1", "pane": "%1"},
             "child": {"pane": "%9", "window": "@9", "kind": "claude", "harness": "claude"}, "turns": turns}
        AS.write_file(AS.reg(sid, "meta.json"), json.dumps(m))
        return m

    def row(self, m, fin="done", start=None, tid=None, end=None, open_=False, since=None, ask=None,
            limit=None, end_id=None, **k):
        """A live row with the agent-status record fields agent-spawn reads;
        the raw @agent_turn_end carries END_ID (default the turn id, else -)."""
        r = dict.fromkeys(AS.ROW_FIELDS, "")
        r.update(pane="%9", win="@9", spawn_id=m["id"], turn_start=str(start or ""),
                 turn_end="%d %s loud" % (end, end_id or tid or "-") if end else "")
        r.update(k)
        r["rec"] = {"turn": {"start": start, "id": tid, "end": end, "open": open_}, "since": since,
                    "ask": ask and {"detail": ask}, "detail": {"kind": "", "text": ""},
                    "limit": limit and {"kind": limit}, "v": {"final_for_spawn": {"value": fin}}}
        return r

    class NoScan:
        def out(self, *a):
            raise AssertionError("scanned the screen: %r" % (a,))

        def run(self, *a):
            return None

    def test_busy_child_is_running_not_unstarted(self):
        t = self.t
        m = self.meta([{"n": 1, "sent_at": t - 900, "turn_start": t - 890, "status": "running"},
                       {"n": 2, "sent_at": t - 600, "status": "pending"}])
        # Still working (an earlier turn, its own work, kids): the message is
        # queued. Paused: paused at once.
        r = self.row(m, fin=None, state="idle", start=t - 890, tid="t1", end=t - 880)
        self.assertEqual(AS.observe(m, r, self.NoScan())[0], "running")
        r = self.row(m, fin="paused", state="paused", start=t - 890, tid="t1")
        self.assertEqual(AS.observe(m, r, self.NoScan())[0], "paused")

    def test_final_for_spawn_decides(self):
        t = self.t
        m = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "running"}])
        base = dict(start=t - 290, tid="t1", end=t - 5)
        # A held or blocked Stop (its end written, still working): not over.
        self.assertEqual(AS.observe(m, self.row(m, fin=None, state="running", **base))[0], "running")
        self.assertEqual(AS.observe(m, self.row(m, fin=None, state="done", **base))[0], "running")
        # Paused: final, its own outcome, never collected as done.
        self.assertEqual(AS.observe(m, self.row(m, fin="paused", state="paused", **base))[0], "paused")
        r = self.row(m, fin="paused", state="idle", **base)
        res = AS.collect(m, {"%9": r}, self.NoScan.__new__(self.NoScan))
        self.assertEqual((res["status"], res["result"]), ("paused", None))
        self.assertFalse(os.path.exists(AS.reg(m["id"], "reply-1.md")))
        # An open ask (a seen gate on an idle tab too): needs-input, its words.
        st = AS.observe(m, self.row(m, fin="needs-input", state="idle", ask="Bash: ls", **dict(base, end=None)))
        self.assertEqual((st[0], st[2]), ("needs-input", "Bash: ls"))
        # Rate-limited: failed, "rate limited".
        st = AS.observe(m, self.row(m, fin="limited", state="idle", limit="weekly", **base))
        self.assertEqual((st[0], st[2]), ("failed", "rate limited: weekly"))
        # Done needs this turn's end; an end agent-status does not close (an
        # older turn's) is no finish.
        self.assertEqual(AS.observe(m, self.row(m, state="idle", **dict(base, end=None)))[0], "running")
        self.assertEqual(AS.observe(m, self.row(m, state="idle", **base))[0], "done")

    def test_a_window_closed_after_its_row_reads_gone(self):
        # list-panes saw the child, then it closed before agent-status ran:
        # gone (exit 12), never "agent-status unavailable".
        t = self.t
        m = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "running"}])

        def bare():
            r = self.row(m, fin=None)
            del r["rec"]
            return r

        def fake(tm, *a):
            if a[0] == "list":
                return json.dumps({"agents": [dict(self.row(m)["rec"], window_id="@8")]})
            raise AS.Fail(AS.EXIT_ERR, "agent-status unavailable: no such window: @9")

        class Tm:
            def __init__(self, live):
                self.live = live

            def out(self, *a):
                return "@9\n" if self.live else None
        old = AS.agent_status
        AS.agent_status = fake
        self.addCleanup(setattr, AS, "agent_status", old)
        self.assertEqual(AS.attach_records(Tm(False), {"%9": bare()}), {})       # the batch snapshot
        self.assertEqual(AS.look(m, bare(), Tm(False))[1], "gone")                # a single get
        self.assertEqual(AS.collect(m, {"%9": bare()}, Tm(False))["status"], "gone")
        with self.assertRaises(AS.Fail):                                          # still there: refuse
            AS.look(m, bare(), Tm(True))

    def test_unsent_follow_up_is_not_started(self):
        t = self.t
        # A `send` turn with no ids must start strictly after the message.
        m = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "done"},
                       {"n": 2, "sent_at": t - 20, "status": "pending"}])
        r = self.row(m, state="idle", start=t - 20, end=t - 20)
        self.assertEqual(AS.observe(m, r, None)[0], "starting")

    def test_a_follow_up_answered_in_its_own_second_is_done(self):
        # agy's rpc delivery starts the turn in the second the message was
        # sent. Seen live 2026-12-07: it read running, then (ended) "failed:
        # no turn started 60s after the message".
        t = self.t
        m = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "done"},
                       {"n": 2, "sent_at": t - 90, "status": "pending"}])
        self.assertEqual(AS.observe(m, self.row(m, fin=None, state="running", start=t - 90, end=None), None)[0],
                         "running")
        st, _, _, ch = AS.observe(m, self.row(m, state="idle", start=t - 90, end=t - 88), None)
        self.assertEqual((st, ch.get("turn_end")), ("done", t - 88))

    def test_a_dead_harness_fails_its_turn(self):
        t = self.t
        m = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "running"}])
        AS.write_file(AS.reg(m["id"], "exit.json"), json.dumps(
            {"at": t - 10, "status": 143, "signal": "SIGTERM", "last_record": "assistant tool_use Bash"}))
        base = dict(start=t - 290, tid="t1")
        for r in (self.row(m, fin=None, state="running", **base), None,
                  # the watcher's own end after the death is no finish
                  self.row(m, state="idle", end=t - 8, **base)):
            st, _, detail, ch = AS.observe(m, r, None)
            self.assertEqual(st, "failed", r)
            self.assertRegex(detail, r"^died: killed by SIGTERM at \d\d:\d\d:\d\d \(exit 143\); "
                                     r"last transcript record: assistant tool_use Bash$")
            self.assertEqual(ch.get("status"), "failed")
        # A real finish before the exit stays done; so does one from the same second with a turn id.
        self.assertEqual(AS.observe(m, self.row(m, state="idle", end=t - 20, **base))[0], "done")
        self.assertEqual(AS.observe(m, self.row(m, state="idle", end=t - 10, **base))[0], "done")
        # A harness Mack relaunched in that tab (a newer turn) voids the record,
        # in the row or (tab gone) in the stored turns.
        self.assertEqual(AS.observe(m, self.row(m, fin=None, state="running", start=t - 5, tid="t2"))[0], "running")
        m2 = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "failed"},
                        {"n": 2, "sent_at": t - 6, "turn_start": t - 5, "turn_end": t - 2, "status": "done"}])
        AS.write_file(AS.reg(m2["id"], "exit.json"), json.dumps({"at": t - 10, "status": 143, "signal": "SIGTERM"}))
        self.assertEqual(AS.observe(m2, None)[0], "done")
        # A turn that ended failed (limited) before the exit keeps its reason;
        # a done one keeps done with the tab gone, its real id sharing the second.
        m3 = self.meta([{"n": 1, "sent_at": t - 300, "turn_start": t - 290, "status": "running"}])
        AS.write_file(AS.reg(m3["id"], "exit.json"), json.dumps({"at": t - 10, "status": 143, "signal": "SIGTERM"}))
        st, _, detail, ch = AS.observe(m3, self.row(m3, fin="limited", state="idle", end=t - 30, **base))
        self.assertEqual((st, detail), ("failed", "rate limited"))
        # The watcher's `-` end in the death's own second (no Stop: killed
        # mid-turn) is the death, not a finish, though agent-status closes it.
        st, _, detail, ch = AS.observe(m3, self.row(m3, state="idle", end=t - 10, end_id="-", **base))
        self.assertEqual((st, ch.get("status")), ("failed", "failed"))
        self.assertTrue(detail.startswith("died: killed by SIGTERM"), detail)
        st, _, _, ch = AS.observe(m3, self.row(m3, state="idle", end=t - 10, **base))
        self.assertEqual((st, ch.get("end_id")), ("done", "t1"))
        AS.record_changes(m3["id"], 1, ch)
        self.assertEqual(AS.observe(AS.load_meta(m3["id"]), None)[0], "done")
        # A clean exit keeps a rate-limit failure's own reason.
        AS.write_file(AS.reg(m["id"], "exit.json"), json.dumps({"at": t - 10, "status": 0, "signal": None}))
        r = self.row(m, fin="limited", state="idle", limit="weekly", **base)
        self.assertEqual(AS.observe(m, r, None)[1:3], ("idle", "rate limited: weekly"))
        self.assertEqual(AS.death_text({"at": t, "status": 1}).split(" at ")[0], "died: exited with status 1")

    def test_last_record(self):
        p = os.path.join(self.dir, "t.jsonl")
        with open(p, "w") as f:
            f.write(json.dumps({"type": "user", "message": {"content": "hi"}}) + "\n")
            f.write(json.dumps({"type": "assistant", "message": {"content": [
                {"type": "text", "text": "x"}, {"type": "tool_use", "name": "Bash"}]}}) + "\n")
            f.write(json.dumps({"type": "file-history-snapshot"}) + "\n")
            f.write(json.dumps({"type": "cost-state", "modelUsage": {}}) + "\n")
            f.write(json.dumps({"type": "api-request-blob", "message": {"content": [{"type": "text"}]}}) + "\n")
        self.assertEqual(AS.last_record(p, claude=True), "assistant tool_use Bash")
        self.assertEqual(AS.last_record(p), "api-request-blob text")
        with open(p, "a") as f:
            f.write(json.dumps({"type": "response_item", "payload": {"type": "function_call", "name": "shell"}}) + "\n")
        self.assertEqual(AS.last_record(p), "response_item function_call shell")
        self.assertEqual(AS.last_record(p + ".missing"), "")

    def test_transcript_fallback_wants_the_pointer_first(self):
        old = AS.HOME
        AS.HOME = self.dir
        self.addCleanup(setattr, AS, "HOME", old)
        proj = os.path.join(self.dir, ".claude/projects/-x")
        os.makedirs(proj)
        sid = "s-abcd1234"
        ptr = AS.pointer_prompt("/r/%s/task.md" % sid, "[task from @a · agent-spawn %s]" % sid)
        child = os.path.join(proj, "child.jsonl")
        parent = os.path.join(proj, "parent.jsonl")
        with open(child, "w") as f:
            f.write(json.dumps({"type": "user", "message": {"content": ptr}}) + "\n")
        # The parent names the id, even the pointer (a ps listing), but not as its first prompt; it is newer.
        with open(parent, "w") as f:
            f.write(json.dumps({"type": "user", "message": {"content": "spawn a child"}}) + "\n")
            f.write(json.dumps({"type": "user", "message": {"content": [{"type": "tool_result", "content": ptr}]}}) + "\n")
        os.utime(parent, (self.t + 5, self.t + 5))
        self.assertEqual(AS.claude_transcript_with(sid, self.t - 60), child)
        self.assertEqual(AS.claude_transcript_with("s-zzzz9999", self.t - 60), "")


class FakeMcp:
    """tmux-mcp's HTTP endpoint, recording every tools/call."""

    def __init__(self):
        calls = self.calls = []
        replies = self.replies = []     # texts to answer tools/call with, in order

        class H(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_DELETE(self):
                self.send_response(200)
                self.end_headers()

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
                if "id" not in body:
                    self.send_response(202)
                    self.end_headers()
                    return
                if body.get("method") == "tools/call":
                    calls.append({"auth": self.headers.get("Authorization"), "pane": self.headers.get("X-Tmux-Pane"),
                                  "name": body["params"]["name"], "args": body["params"]["arguments"]})
                    rp = replies.pop(0) if replies else "delivered"
                    if isinstance(rp, str):
                        rp = {"text": rp}
                    res = {"content": [{"type": "text", "text": rp["text"]}], "isError": rp.get("isError", False)}
                else:
                    res = {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "fake"}}
                data = json.dumps({"jsonrpc": "2.0", "id": body["id"], "result": res}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("mcp-session-id", "sess-1")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.url = "http://127.0.0.1:%d/mcp" % self.srv.server_address[1]

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


# What harnesses draw before a first turn (NOT STARTED). Claude Code's trust
# prompt (2.x) and its prompt box, codex's trust menu and box, an OpenCode
# box edge, and screens no pattern knows.
SCREEN_TRUST = """ Accessing workspace:

 /private/tmp

 Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source project, or work from your team). If not, take a moment to review what's in this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 \u276f 1. Yes, I trust this folder
   2. No, exit

 Enter to confirm \u00b7 Esc to cancel
"""
SCREEN_CLAUDE_BOX = """ \u273b Welcome to Claude Code!

\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500
\u276f\u00a0
\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500
  ? for shortcuts
"""


FAKE_HARNESS = r"""#!/bin/sh
# The tab's "agent": records what it was launched with, never runs one.
printf '%s\n' "$ZSH_AUTOSTART" > "$FAKE_DIR/autostart-$AGENT_SPAWN_ID"
env > "$FAKE_DIR/env-$AGENT_SPAWN_ID"
[ -f "$FAKE_DIR/dialog" ] && cat "$FAKE_DIR/dialog"
[ -f "$FAKE_DIR/screen" ] && cat "$FAKE_DIR/screen"
if [ -f "$FAKE_DIR/auto" ]; then
    w=$(tmux display-message -p -t "$TMUX_PANE" '#{window_id}')
    sleep 0.3
    now=$(date +%s)
    tmux set -w -t "$w" @agent_state running \; set -w -t "$w" @agent_turn_start "$now" \; \
         set -w -t "$w" @agent_turn_origin "user p1 -"
    sleep 0.3
    printf 'Fake reply for %s\n' "$AGENT_SPAWN_ID" > "$HOME/.local/state/agent-spawn/$AGENT_SPAWN_ID/reply.md"
    now=$(date +%s)
    tmux set -w -t "$w" @agent_state idle \; set -w -t "$w" @agent_since "$now idle" \; \
         set -w -t "$w" @agent_turn_end "$now p1 loud" \; set -w -t "$w" @agent_reply_at "$now" \; \
         set -w -t "$w" @agent_spawn_result ready
fi
if [ -f "$FAKE_DIR/esc" ]; then
    # vim-mode Claude: the first Escape only leaves INSERT; the second ends the turn.
    stty raw -echo
    n=0
    while :; do
        c=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
        [ -n "$c" ] || break
        [ "$c" = 1b ] || continue
        n=$((n + 1))
        echo "$n" > "$FAKE_DIR/esc-$AGENT_SPAWN_ID"
        if [ "$n" -ge 2 ]; then
            w=$(tmux display-message -p -t "$TMUX_PANE" '#{window_id}')
            tmux set -w -t "$w" @agent_state idle \; set -w -t "$w" @agent_turn_end "$(date +%s) p1 loud"
        fi
    done
fi
exec sleep 600
"""


@unittest.skipUnless(REAL_TMUX and os.access(STATUS_BIN, os.X_OK), "tmux and agent-status required")
class Live(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="u2-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "h"
        (self.home / ".local/state/tmux-mcp").mkdir(parents=True)
        (self.home / ".local/state/tmux-mcp/token").write_text("test-token\n")
        self.bin = self.tmp / "b"
        self.bin.mkdir()
        for c in ("claude", "abby", "codex", "opencode", "grok", "copilot", "agy", "cursor-agent", "aider"):
            write_exe(self.bin / c, "#!/bin/sh\nexit 1\n")
        write_exe(self.bin / "agent-spawn", '#!/bin/sh\nexec python3 "%s" "$@"\n' % SPAWN)
        self.fake = self.tmp / "f"
        self.fake.mkdir()
        write_exe(self.tmp / "harness.sh", FAKE_HARNESS)
        write_exe(self.tmp / "closed-tabs.sh",
                  '#!/bin/sh\necho "$@" >> "%s/closed.log"\ncase "$1" in close|close-family) tmux kill-pane -t "$2" ;; esac\nexit 0\n' % self.fake)
        self.res = self.tmp / "r"
        self.res.mkdir()
        self.tmpdir = self.tmp / "t"
        self.tmpdir.mkdir()
        self.name = "u2-" + uuid.uuid4().hex[:8]
        path = "%s:%s:/usr/bin:/bin" % (self.bin, os.path.dirname(REAL_TMUX))
        self.base = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE", "CODEX_THREAD_ID")}
        self.base.update(HOME=str(self.home), PATH=path, TMUX_TMPDIR=str(self.tmpdir), FAKE_DIR=str(self.fake))
        self.socket = None
        self.addCleanup(self.cleanup)
        r = self.tm("new-session", "-d", "-s", "main", "-x", "120", "-y", "30", "-P", "-F",
                    "#{pane_id} #{window_id} #{socket_path} #{pid}", "sleep 600")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.ppane, self.pwin, self.socket, pid = r.stdout.split()
        self.tm("set", "-g", "default-shell", "/bin/sh")
        self.tm("set", "-g", "default-command", str(self.tmp / "harness.sh"))
        self.setw(self.pwin, **{"@agent_state": "idle", "@agent_kind": "claude", "@agent_key": "a"})
        self.mcp = FakeMcp()
        self.addCleanup(self.mcp.close)
        self.env = dict(self.base, TMUX="%s,%s,0" % (self.socket, pid), TMUX_PANE=self.ppane,
                        LAUNCH_PATH=str(self.bin), LAUNCH_HOME=str(self.home),
                        AGENT_SPAWN_LAUNCH=str(LAUNCH), AGENT_SPAWN_SELF_LIB=str(SCRIPTS / "agent-self-lib.sh"),
                        AGENT_SPAWN_SESSION_LIB=str(SCRIPTS / "agent-session-lib.sh"),
                        AGENT_SPAWN_CLOSED_TABS=str(self.tmp / "closed-tabs.sh"),
                        AGENT_SPAWN_POLL="0.1", AGENT_SPAWN_BATCH_S="0", AGENT_SPAWN_DIALOG_AFTER="0",
                        AGENT_SPAWN_FOLLOWUP_GRACE="1", AGENT_SPAWN_RETRY_S="0.1", AGENT_SPAWN_CANCEL_WAIT="0.1",
                        TMUX_MCP_URL=self.mcp.url, TMUX_ASSISTANT_RESURRECT_DIR=str(self.res),
                        AGENT_SPAWN_BIN=str(self.bin / "agent-spawn"),
                        # agent-status on this server (agent-spawn passes -S), never Mack's files
                        AGENT_STATUS_BIN=STATUS_BIN, AGENT_STATUS_CLAUDE_SESSIONS=str(self.tmp / "sessions"),
                        AGENT_PAUSE_STATE_DIR=str(self.tmp / "pause"), AGENT_STATUS_DIR=str(self.tmp / "as"),
                        AGENT_STATE_NOTICE="")
        self.env.pop("AGENT_SPAWN_STATE", None)
        self.state = self.home / ".local/state/agent-spawn"

    def cleanup(self):
        subprocess.run([REAL_TMUX, "-L", self.name, "-f", "/dev/null", "kill-server"], capture_output=True,
                       env=self.base, timeout=5)
        if self.socket:
            Path(self.socket).unlink(missing_ok=True)

    # --- helpers ---

    def tm(self, *a):
        return subprocess.run([REAL_TMUX, "-L", self.name, "-f", "/dev/null", *a], capture_output=True,
                              text=True, env=self.base, timeout=10)

    def opt(self, win, name):
        return self.tm("show-options", "-wqv", "-t", win, name).stdout.rstrip("\n")

    def setw(self, win, **opts):
        for k, v in opts.items():
            r = self.tm("set-option", "-w", "-t", win, k, str(v))
            self.assertEqual(r.returncode, 0, r.stderr)

    def cli(self, *a, timeout=30, input=None, **env):
        return subprocess.run(["python3", str(SPAWN), *a], capture_output=True, text=True, input=input,
                              env=dict(self.env, **env), timeout=timeout)

    def spawn(self, *a, **env):
        r = self.cli("spawn", *a, **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        sid, pane, win, letter = r.stdout.split()
        return sid, pane, win

    def meta(self, sid):
        return json.loads((self.state / sid / "meta.json").read_text())

    def agent_window(self, session="main", **opts):
        r = self.tm("new-window", "-d", "-t", session, "-P", "-F", "#{pane_id} #{window_id}", "sleep 600")
        pane, win = r.stdout.split()
        self.setw(win, **dict({"@agent_state": "idle"}, **opts))
        return pane, win

    def start_turn(self, win, tid, ts=None):
        ts = ts or int(time.time())
        self.setw(win, **{"@agent_state": "running", "@agent_turn_start": ts, "@agent_turn_origin": "agent %s x" % tid})
        return ts

    def end_turn(self, win, tid, kind="loud", state="idle", epoch=None):
        e = epoch or int(time.time())
        self.setw(win, **{"@agent_state": state, "@agent_turn_end": "%d %s %s" % (e, tid, kind)})

    # --- spawn ---

    def test_spawn_births_child_in_place_and_never_moves_focus(self):
        active = self.tm("display-message", "-p", "-t", "main", "#{window_id}").stdout.strip()
        s1, p1, w1 = self.spawn("--task", "Parser rewrite", "--", "rewrite the parser")
        s2, p2, w2 = self.spawn("--harness", "codex", "--model", "m9", "--", "second\nline two")
        self.assertEqual(self.tm("display-message", "-p", "-t", "main", "#{window_id}").stdout.strip(), active)
        order = self.tm("list-windows", "-t", "main", "-F", "#{window_id}").stdout.split()
        self.assertEqual(order[:3], [self.pwin, w1, w2])               # after the parent's last child
        want = {"@agent_state": "idle", "@agent_kind": "claude", "@agent_parent": self.pwin,
                "@agent_parent_pane": self.ppane, "@agent_spawn_id": s1, "@agent_spawn_task": "Parser rewrite",
                "@agent_spawn_mode": "async", "@agent_key": ""}
        self.assertEqual({k: self.opt(w1, k) for k in want}, want)
        self.assertRegex(self.opt(w1, "@agent_born"), r"^\d+$")
        self.assertRegex(self.opt(w1, "@agent_since"), r"^\d+ idle$")
        self.assertTrue(self.opt(w1, "@agent_summary").endswith("/New Session"))
        self.assertEqual((self.opt(w2, "@agent_kind"), self.opt(w2, "@agent_spawn_task")), ("codex", "second"))
        self.assertEqual(self.opt(self.pwin, "@agent_kids"), "2 2")      # kids_reconcile ran
        # The launch line and env, as the tab got them.
        for _ in range(50):
            if (self.fake / ("autostart-" + s2)).exists():
                break
            time.sleep(0.1)
        task = self.state / s1 / "task.md"
        self.assertEqual((self.fake / ("autostart-" + s1)).read_text().strip(),
                         "unset CLAUDE_CONFIG_DIR ANTHROPIC_BASE_URL ANTHROPIC_CUSTOM_HEADERS; command claude "
                         "'--add-dir=%s' -- %s; command '%s' _exited %s $?" % (
                             task.parent, AS.sq(AS.pointer_prompt(str(task), "[task from @a · agent-spawn %s]" % s1)),
                             self.bin / "agent-spawn", s1))
        self.assertNotIn("rewrite the parser", (self.fake / ("autostart-" + s1)).read_text())
        self.assertIn("command codex -m 'm9' -- ", (self.fake / ("autostart-" + s2)).read_text())
        env = (self.fake / ("env-" + s1)).read_text().splitlines()
        for kv in ("AGENT_ROLE=child", "AGENT_SPAWN_ID=" + s1, "AGENT_PARENT_PANE=" + self.ppane, "AGENT_PARENT_KEY=a"):
            self.assertIn(kv, env)
        body = task.read_text()
        self.assertTrue(body.startswith("[task from @a · agent-spawn %s]\n\nrewrite the parser\n" % s1))
        self.assertIn("never run agent-needs-you", body)
        self.assertIn("never `pkill -f`", body)
        self.assertIn("put it in your final reply", body)
        # Registry: 0600 files in a 0700 dir; the server it belongs to.
        self.assertEqual(stat.S_IMODE(os.stat(self.state / s1).st_mode), 0o700)
        for f in ("task.md", "meta.json", "events.log"):
            self.assertEqual(stat.S_IMODE(os.stat(self.state / s1 / f).st_mode), 0o600, f)
        m = self.meta(s1)
        self.assertEqual((m["child"]["pane"], m["child"]["window"], m["mode"], m["notify"]), (p1, w1, "async", True))
        self.assertEqual(m["server"]["socket"], os.path.realpath(self.socket))
        self.assertTrue(m["server"]["start_time"].isdigit())
        self.assertEqual(m["parent"]["window"], self.pwin)
        self.assertEqual(m["turns"][0]["status"], "pending")
        # tmux-mcp's call: --parent and --json on every verb, the prompt on
        # stdin (`-- -`), the registry where AGENT_SPAWN_DIR says.
        other = self.tmp / "reg"
        r = self.cli("spawn", "--harness", "claude", "--task", "T", "--no-notify", "--parent", self.ppane,
                     "--json", "--", "-", input="from stdin\n", TMUX_PANE="", AGENT_SPAWN_DIR=str(other))
        self.assertEqual(r.returncode, 0, r.stderr)
        info = json.loads(r.stdout)
        self.assertEqual(set(info), {"id", "pane", "window", "letter", "harness", "dir"})
        self.assertIn("\n\nfrom stdin\n", (other / info["id"] / "task.md").read_text())
        self.assertEqual(json.loads((other / info["id"] / "meta.json").read_text())["parent"]["pane"], self.ppane)
        for verb in (["wait", "--all", "--timeout", "0.2"], ["result", "--max-chars", "5"], ["cancel"]):
            r = self.cli(*verb, "--parent", self.ppane, "--json", info["id"], AGENT_SPAWN_DIR=str(other))
            self.assertIn(r.returncode, (0, 12, 75), (verb, r.stderr))
            self.assertIn(info["id"], r.stdout)
        r = self.cli("list", "--parent", self.ppane, "--json", AGENT_SPAWN_DIR=str(other))
        self.assertEqual([x["id"] for x in json.loads(r.stdout)], [info["id"]])
        self.assertIn("result", json.loads(r.stdout)[0])

    def test_refusals(self):
        def refused(*a, **env):
            r = self.cli("spawn", *a, "--", "x", **env)
            self.assertEqual(r.returncode, 13, (a, r.stdout, r.stderr))
            return r.stderr
        self.assertIn("hookless", refused("--harness", "cursor"))
        self.assertIn("hookless", refused("--harness", "aider"))
        # A home tab, and a hidden session: refused unless --space.
        self.setw(self.pwin, **{"@space_home": "1"})
        self.assertIn("home", refused())
        self.spawn("--space", "main", "--", "ok")
        self.tm("set-option", "-wu", "-t", self.pwin, "@space_home")
        self.tm("new-session", "-d", "-s", "agents", "sleep 600")
        self.tm("set-option", "-t", "agents", "@space_hidden", "1")
        hp, hw = self.agent_window("agents")
        self.assertIn("hidden", refused(TMUX_PANE=hp))
        # Not an agent at all.
        sp = self.tm("new-window", "-d", "-t", "main", "-P", "-F", "#{pane_id}", "sleep 600").stdout.strip()
        self.assertIn("agent window", refused(TMUX_PANE=sp))
        # Depth: a grandchild is fine, a great-grandchild is not.
        _, aw = self.agent_window()
        bp, bw = self.agent_window(**{"@agent_parent": aw})
        cp, cw = self.agent_window(**{"@agent_parent": bw})
        self.assertIn("deep", refused(TMUX_PANE=cp))
        self.spawn("--force", "--", "x", TMUX_PANE=cp)
        # Fan-out: the root (aw) has b, c, and c's forced child: three more is six.
        for _ in range(3):
            self.spawn("--", "x", TMUX_PANE=bp)
        self.assertIn("live children", refused(TMUX_PANE=bp))
        # Not installed.
        os.unlink(self.bin / "agy")
        self.assertIn("not installed", refused("--harness", "agy"))

    # --- wait ---

    def test_wait_exit_codes(self):
        cases = {}
        for name in ("needs", "failed", "gone", "timeout", "unstarted"):
            cases[name] = self.spawn("--", name)
        s, _, w = cases["needs"]
        self.setw(w, **{"@agent_state": "needs-input", "@agent_detail": "Bash: rm -rf"})
        r = self.cli("wait", s)
        self.assertEqual(r.returncode, 10, r.stderr)
        self.assertIn("needs-input", r.stdout.splitlines()[0])
        s, _, w = cases["failed"]
        self.start_turn(w, "p1")
        self.end_turn(w, "p1", kind="failed", state="failed")
        self.assertEqual(self.cli("wait", s).returncode, 11)
        s, _, w = cases["gone"]
        self.tm("kill-window", "-t", w)
        r = self.cli("wait", s, "--json")
        self.assertEqual((r.returncode, json.loads(r.stdout)[0]["status"]), (12, "gone"))
        s, _, w = cases["timeout"]
        self.start_turn(w, "p1")
        r = self.cli("wait", s, "--timeout", "0.5")
        self.assertEqual(r.returncode, 75)
        self.assertIn("still going", r.stdout)
        s, _, w = cases["unstarted"]
        r = self.cli("wait", s, "--json", AGENT_SPAWN_START_GRACE="1")
        self.assertEqual(r.returncode, 11)
        self.assertIn("not started", json.loads(r.stdout)[0]["detail"])
        # --any returns on the first; --all reports the worst.
        r = self.cli("wait", cases["timeout"][0], cases["failed"][0], "--any", "--timeout", "5")
        self.assertEqual(r.returncode, 11)
        r = self.cli("wait", cases["needs"][0], cases["failed"][0], "--all", "--timeout", "5")
        self.assertEqual(r.returncode, 11)
        # --all ends at once on a failure, even with another child running.
        t0 = time.time()
        r = self.cli("wait", cases["timeout"][0], cases["failed"][0], "--all", "--timeout", "8")
        self.assertEqual(r.returncode, 11)
        self.assertLess(time.time() - t0, 5)
        # The same id twice is one wait.
        r = self.cli("wait", cases["failed"][0], cases["failed"][0], "--json")
        self.assertEqual(len(json.loads(r.stdout)), 1)

    def test_wait_follows_agent_status(self):
        # A paused child is final: outcome paused, exit 14, and no wake (the
        # same PAUSE stopped its parent).
        s, _, w = self.spawn("--", "paused")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1", kind="paused", state="paused")
        r = self.cli("wait", s, "--json", "--timeout", "5")
        self.assertEqual((r.returncode, json.loads(r.stdout)[0]["status"]), (14, "paused"), r.stderr)
        self.assertEqual((self.cli("_deliver", s).returncode, self.mcp.calls), (0, []))
        # Done, then flagged by the PAUSE (its Stop won the race): paused too.
        s, _, w = self.spawn("--", "flagged")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        self.setw(w, **{"@agent_paused": int(time.time())})
        self.assertEqual(self.cli("wait", s, "--timeout", "5").returncode, 14)
        # An open ask on an idle tab (a gate Mack has seen): needs-input.
        s, _, w = self.spawn("--", "asks")
        self.start_turn(w, "p1")
        self.setw(w, **{"@agent_state": "idle", "@agent_pending": int(time.time()), "@agent_detail": "Bash: ls"})
        r = self.cli("wait", s, "--json", "--timeout", "5")
        self.assertEqual((r.returncode, json.loads(r.stdout)[0]["detail"]), (10, "Bash: ls"), r.stderr)
        # A blocked Stop: its end is written, but Claude says busy since: not final.
        s, p, w = self.spawn("--", "blocked")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1", state="done")
        (self.tmp / "sessions").mkdir()
        sess = self.tmp / "sessions/1.json"

        def claude(status):
            ms = int(time.time() * 1000) + 500
            sess.write_text(json.dumps({"pid": int(self.tm("display-message", "-p", "-t", p, "#{pane_pid}").stdout),
                                        "sessionId": "x", "tmux": "main:%s.%s" % (w, p), "status": status,
                                        "statusUpdatedAt": ms, "updatedAt": ms}))
        claude("busy")
        self.assertEqual(self.cli("wait", s, "--timeout", "1").returncode, 75)
        claude("idle")
        self.assertEqual(self.cli("wait", s, "--timeout", "5").returncode, 0)
        # No agent-status, no verdict: wait refuses, list says unknown.
        r = self.cli("wait", s, "--timeout", "5", AGENT_STATUS_BIN=str(self.tmp / "missing"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("agent-status unavailable", r.stderr)
        r = self.cli("list", "--json", AGENT_STATUS_BIN=str(self.tmp / "missing"))
        self.assertEqual({x["status"] for x in json.loads(r.stdout)}, {"unknown"})

    def test_wait_and_list_ask_agent_status_once_per_round(self):
        # Several children on one server: one `list --all --json` per poll
        # round (and per list), never a `get` per child.
        kids = [self.spawn("--", "k%d" % k) for k in range(3)]
        for _, _, w in kids:
            self.start_turn(w, "p1")
        log = self.tmp / "as.log"
        write_exe(self.tmp / "as-log", '#!/bin/sh\necho "$*" >> "%s"\nexec "%s" "$@"\n' % (log, STATUS_BIN))
        r = self.cli("wait", *[s for s, _, _ in kids], "--timeout", "0.5", AGENT_STATUS_BIN=str(self.tmp / "as-log"))
        self.assertEqual(r.returncode, 75, r.stderr)
        r = self.cli("list", "--json", AGENT_STATUS_BIN=str(self.tmp / "as-log"))
        self.assertEqual({x["status"] for x in json.loads(r.stdout)}, {"running"})
        calls = log.read_text().splitlines()
        self.assertTrue(calls)
        self.assertEqual({c.split(" ", 2)[2] for c in calls}, {"list --all --json"}, calls)

    def test_list_all_reads_each_server_of_a_socket(self):
        # A record of an EARLIER server on the same socket, read first: it is
        # gone, the live child after it is not (2026-12-22: it read "gone").
        s, _, w = self.spawn("--", "live")
        self.start_turn(w, "p1")
        old = self.meta(s)
        old["id"] = "s-0000000000"
        old["server"]["start_time"] = "1"
        (self.state / old["id"]).mkdir()
        (self.state / old["id"] / "meta.json").write_text(json.dumps(old))
        r = json.loads(self.cli("list", "--all", "--json").stdout)
        self.assertEqual({x["id"]: x["status"] for x in r}, {old["id"]: "gone", s: "running"})

    def test_startup_dialog_is_needs_input(self):
        (self.fake / "dialog").write_text("Do you trust the files in this folder?\n> 1. Yes, proceed\n")
        s, _, _ = self.spawn("--", "x")
        time.sleep(0.5)
        r = self.cli("wait", s, "--json")
        self.assertEqual(r.returncode, 10, r.stderr)
        self.assertIn("startup dialog: Do you trust", json.loads(r.stdout)[0]["detail"])

    def screen(self, pane, text):
        """Replace what PANE shows (the tab's options stay)."""
        (self.fake / "scr").write_text(text)
        r = self.tm("respawn-pane", "-k", "-t", pane, "cat '%s'; exec sleep 600" % (self.fake / "scr"))
        self.assertEqual(r.returncode, 0, r.stderr)
        time.sleep(0.3)

    def test_not_started_child_asks_through_its_parent(self):
        # 2026-12-09: four children sat on Claude's trust prompt, `idle`, the
        # parent's card "none busy". `_startup` (the watcher's tick) writes
        # the ask on the tab: needs-input, kind startup, the mark.
        (self.fake / "dialog").write_text(SCREEN_TRUST)
        s, p, w = self.spawn("--", "x")
        time.sleep(0.5)
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        detail = "startup dialog: Quick safety check: Is this a project you created or one you trust?"
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail_kind"), self.opt(w, "@agent_detail")),
                         ("needs-input", "startup", detail))
        mark = self.opt(w, "@agent_kid_startup")
        self.assertRegex(mark, r"^\d+$")
        self.assertEqual(self.opt(w, "@agent_since"), "%s needs-input" % mark)
        # On the parent's card (kids_reconcile ran), and through wait/list.
        self.assertEqual(self.opt(self.pwin, "@agent_kids_ask"), "%s\tneeds-input\t%s" % (w, detail))
        r = self.cli("wait", s, "--json", AGENT_SPAWN_DIALOG_AFTER="1000")
        self.assertEqual(r.returncode, 10, r.stderr)
        self.assertEqual(json.loads(r.stdout)[0]["detail"], detail)
        r = json.loads(self.cli("list", "--json", AGENT_SPAWN_DIALOG_AFTER="1000").stdout)
        self.assertEqual((r[0]["status"], r[0]["detail"]), ("needs-input", detail))
        # Like any child's ask it wakes nobody: the card carries it.
        self.assertEqual(self.mcp.calls, [])
        # Asked again with the same screen: nothing written.
        log = (self.state / s / "events.log").read_text()
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.state / s / "events.log").read_text(), log)
        self.assertEqual(self.opt(w, "@agent_kid_startup"), mark)
        # The dialog answered, the box up, no turn yet: taken back (idle, the
        # ask's detail gone), checked again later.
        self.screen(p, SCREEN_CLAUDE_BOX)
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="1000").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail"), self.opt(w, "@agent_kid_startup")),
                         ("idle", "", ""))
        self.assertEqual(self.opt(self.pwin, "@agent_kids_ask"), "")
        # A box past NOT_STARTED_AFTER settles it: never asked again.
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="0").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("idle", "-"))
        self.screen(p, SCREEN_TRUST)
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "idle")

    def test_not_started_on_an_unknown_screen(self):
        # No known words: any screen that is no prompt box, past
        # NOT_STARTED_AFTER; never before (a slow boot).
        (self.fake / "screen").write_text("  Welcome to Grok CLI\n\n  Please paste your API key:\n")
        s, p, w = self.spawn("--", "x")
        time.sleep(0.5)
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="1000").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("idle", ""))
        self.assertEqual(self.cli("wait", s, "--timeout", "0.5", AGENT_SPAWN_NOT_STARTED_AFTER="1000").returncode, 75)
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="0").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail")),
                         ("needs-input", "not started: Please paste your API key:"))
        # The child's own first turn ends it: the hooks write running, and a
        # later check leaves the tab alone.
        self.start_turn(w, "p1")
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="0").returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "running")
        self.assertEqual(self.cli("wait", s, "--timeout", "0.5").returncode, 75)

    def test_not_started_never_paints_over_a_turn_or_an_answered_ask(self):
        (self.fake / "dialog").write_text(SCREEN_TRUST)
        s, p, w = self.spawn("--", "x")
        time.sleep(0.5)
        # Mack is at it (a seen ask: idle + @agent_pending): his.
        self.setw(w, **{"@agent_pending": "1"})
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "idle")
        self.tm("set-option", "-uw", "-t", w, "@agent_pending")
        # A turn that started after the read: the raise's own conditional
        # write (startup_write under RAISE_COND) lands nothing; with no turn
        # it lands.
        tm = AS.Tmux(self.socket)
        raise_cmds = ["set-option -w -t %s @agent_state needs-input" % w, "set-option -w -t %s @agent_kid_startup 7" % w]
        self.setw(w, **{"@agent_turn_start": int(time.time()), "@agent_state": "running"})
        self.assertFalse(AS.startup_write(tm, w, AS.RAISE_COND, raise_cmds, ("needs-input", "7")))
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("running", ""))
        self.tm("set-option", "-uw", "-t", w, "@agent_turn_start")
        self.setw(w, **{"@agent_state": "idle"})
        self.assertTrue(AS.startup_write(tm, w, AS.RAISE_COND, raise_cmds, ("needs-input", "7")))
        self.setw(w, **{"@agent_state": "idle"})
        self.tm("set-option", "-uw", "-t", w, "@agent_kid_startup")
        # A detached record, or an adopted idle tab: settled, nothing asked.
        m = self.meta(s)
        m["turns"][0]["idle_ok"] = True
        (self.state / s / "meta.json").write_text(json.dumps(m))
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("idle", "-"))

    def reconcile(self):
        bash = "/opt/homebrew/bin/bash" if os.access("/opt/homebrew/bin/bash", os.X_OK) else "bash"
        r = subprocess.run([bash, "-c", '. "$1" && kids_reconcile', "_", str(SCRIPTS / "agent-session-lib.sh")],
                           env=self.env, capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)

    def raised(self, screen=None):
        """A child on Claude's trust prompt, its ask raised: (sid, pane, win, mark)."""
        (self.fake / "dialog").write_text(screen or SCREEN_TRUST)
        s, p, w = self.spawn("--", "x")
        time.sleep(0.5)
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "needs-input")
        return s, p, w, self.opt(w, "@agent_kid_startup")

    def test_not_started_asks_only_while_counted(self):
        # The parent parked (its space hidden): the child is no longer
        # counted, so its ask would be a NEEDS YOU row of its own. Taken back
        # (idle, detail gone, mark unset), never raised while uncounted, and
        # raised again once it is counted.
        s, p, w, mark = self.raised()
        self.tm("set-option", "-t", "main", "@space_hidden", "1")
        self.reconcile()
        self.assertEqual(self.opt(w, "@agent_child"), "")
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail_kind"), self.opt(w, "@agent_detail"),
                          self.opt(w, "@agent_kid_startup")), ("idle", "", "", ""))
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "idle")
        self.assertIn("not counted", (self.state / s / "events.log").read_text())
        self.tm("set-option", "-u", "-t", "main", "@space_hidden")
        self.reconcile()
        self.assertEqual(self.opt(w, "@agent_child"), self.pwin)
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_state"), "needs-input")
        self.assertRegex(self.opt(w, "@agent_kid_startup"), r"^\d+$")
        # Orphaned (its parent's window closed): taken back the same way.
        self.tm("kill-window", "-t", self.pwin)
        self.reconcile()
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("idle", ""))

    def test_not_started_dead_harness_or_no_record_settles(self):
        # The harness exited (_exited's exit.json): settled, the ask taken back.
        s, p, w, mark = self.raised()
        (self.state / s / "exit.json").write_text(json.dumps({"at": int(time.time()), "status": 1}))
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail"), self.opt(w, "@agent_kid_startup")),
                         ("idle", "", "-"))
        # No record any more: settled on the window the watcher names (only
        # while it still carries the id), so the watcher stops forking.
        s, p, w, mark = self.raised()
        shutil.move(str(self.state / s), str(self.tmp / "gone"))
        self.assertEqual(self.cli("_startup", s, "@999").returncode, 0)     # another window: untouched
        self.assertEqual(self.opt(w, "@agent_state"), "needs-input")
        self.assertEqual(self.cli("_startup", s, w).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail_kind"), self.opt(w, "@agent_kid_startup")),
                         ("idle", "", "-"))

    def seen(self, w):
        """The watcher's seen-discharge of a needs-input Mack looked at."""
        t = int(time.time())
        self.setw(w, **{"@agent_state": "idle", "@agent_pending": t, "@agent_seen_at": t})

    def test_not_started_after_a_seen_discharge(self):
        s, p, w, mark = self.raised()
        detail = self.opt(w, "@agent_detail")
        self.seen(w)
        # Mack is at it: his, nothing written.
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_kid_startup")), ("idle", mark))
        # He left it unanswered (the gate stamp gone): asked again.
        self.tm("set-option", "-uw", "-t", w, "@agent_pending")
        time.sleep(1.1)
        self.assertEqual(self.cli("_startup", s).returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail")), ("needs-input", detail))
        mark2 = self.opt(w, "@agent_kid_startup")
        self.assertGreater(int(mark2), int(mark))
        # Seen again, then answered (a box): the mark goes with the ask's
        # detail; settled past NOT_STARTED_AFTER.
        self.seen(w)
        self.tm("set-option", "-uw", "-t", w, "@agent_pending")
        self.screen(p, SCREEN_CLAUDE_BOX)
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="1000").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail_kind"), self.opt(w, "@agent_detail"),
                          self.opt(w, "@agent_kid_startup")), ("idle", "", "", ""))
        self.setw(w, **{"@agent_kid_startup": mark2, "@agent_detail_kind": "startup", "@agent_detail": detail})
        self.assertEqual(self.cli("_startup", s, AGENT_SPAWN_NOT_STARTED_AFTER="0").returncode, 0)
        self.assertEqual((self.opt(w, "@agent_state"), self.opt(w, "@agent_detail_kind"), self.opt(w, "@agent_detail"),
                          self.opt(w, "@agent_kid_startup")), ("idle", "", "", "-"))

    def test_quiet_follow_up_and_turn_ids(self):
        s, p, w = self.spawn("--", "first")
        t1 = self.start_turn(w, "t1")
        self.end_turn(w, "t1", kind="loud")
        (self.state / s / "reply.md").write_text("first answer\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        self.assertEqual(self.cli("wait", s).returncode, 0)
        time.sleep(1.1)
        r = self.cli("send", s, "-", "--parent", self.ppane, "--json", input="and then?")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)["status"], "sent")
        call = self.mcp.calls[-1]
        self.assertEqual((call["name"], call["args"], call["pane"], call["auth"]),
                         ("message_agent", {"pane": p, "message": "and then?"}, self.ppane, "Bearer test-token"))
        self.assertEqual(len(self.meta(s)["turns"]), 2)
        # The message is in, the prompt not yet started: the old finish
        # must not count.
        self.assertEqual(self.cli("wait", s, "--timeout", "0.5").returncode, 75)
        # Started in the same second the old turn's end was stamped: ids say
        # it is not over (A13).
        t2 = self.start_turn(w, "t2")
        self.setw(w, **{"@agent_state": "idle", "@agent_turn_end": "%d t1 loud" % t2})
        self.assertEqual(self.cli("wait", s, "--timeout", "0.5").returncode, 75)
        # A quiet finish (prior_restore puts an OLD @agent_since back) ends it.
        bg = subprocess.Popen(["python3", str(SPAWN), "wait", s, "--json", "--timeout", "10"],
                              env=self.env, stdout=subprocess.PIPE, text=True)
        time.sleep(0.4)
        self.assertIsNone(bg.poll())
        (self.state / s / "reply.md").write_text("second answer\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        self.setw(w, **{"@agent_since": "%d done" % (t1 - 50)})
        self.end_turn(w, "t2", kind="quiet", state="done")
        out, _ = bg.communicate(timeout=15)
        self.assertEqual(bg.returncode, 0)
        r = json.loads(out)[0]
        self.assertEqual((r["status"], r["reply"], r["reply_source"]), ("done", "second answer\n", "reply"))
        self.assertEqual(self.opt(w, "@agent_spawn_result"), "read")
        # Turn 1's reply is still there by number.
        r = json.loads(self.cli("result", s, "--turn", "1", "--json").stdout)
        self.assertEqual(r["reply"], "first answer\n")
        # Without ids (`-`), epochs decide.
        s2, _, w2 = self.spawn("--", "x")
        ts = self.start_turn(w2, "-")
        self.setw(w2, **{"@agent_turn_origin": "user - -"})
        self.end_turn(w2, "-", epoch=ts)
        self.assertEqual(self.cli("wait", s2).returncode, 0)

    # --- result ---

    def test_result_sources(self):
        # report.json, written by the child itself (resolves its own window).
        s, p, w = self.spawn("--", "x")
        r = subprocess.run(["python3", str(SPAWN), "report", "--status", "blocked", "need", "the", "key"],
                           env=dict(self.env, TMUX_PANE=p), capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        r = json.loads(self.cli("result", s, "--json").stdout)
        self.assertEqual((r["reply_source"], r["reply"]), ("report", "[blocked] need the key"))
        self.assertEqual(set(r) >= {"id", "harness", "status", "state", "detail", "reply", "reply_source",
                                    "truncated", "session_id", "transcript", "pane", "window", "letter",
                                    "started", "ended", "turns"}, True)
        # A transcript, found through the harness's session record for the pane.
        s, p, w = self.spawn("--", "x")
        pid = self.tm("display-message", "-p", "-t", p, "#{pane_pid}").stdout.strip()
        tr = self.tmp / "conv.jsonl"
        shutil.copy(FIX / "claude.jsonl", tr)
        os.utime(tr, (time.time() - 100, time.time() - 100))     # written before this turn
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps(
            {"session_id": "sid-1", "transcript_path": str(tr), "env": {"tmux_pane": p}}))
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        r = json.loads(self.cli("result", s, "--json", "--max-chars", "10").stdout)
        self.assertEqual((r["reply_source"], r["session_id"], r["transcript"]), ("transcript", "sid-1", str(tr)))
        self.assertEqual(r["reply"], "Final part\n[truncated 32 chars]")
        self.assertTrue(r["truncated"])
        # Written before this turn started: returned, never frozen as its reply.
        self.assertFalse((self.state / s / "reply-1.md").exists())
        # Closed now: the result still reads (the snapshot it collected).
        self.tm("kill-window", "-t", w)
        r = json.loads(self.cli("result", s, "--json").stdout)
        self.assertEqual((r["status"], r["reply"]), ("done", "Final part A.\n\nFinal part B: ünïcode kept."))
        self.assertEqual(r["reply_source"], "transcript")
        # Nothing at all: the screen, flagged as such.
        (self.fake / "screen").write_text("fake screen text\n")
        s, p, w = self.spawn("--", "x")
        time.sleep(0.5)
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        r = json.loads(self.cli("result", s, "--json").stdout)
        self.assertEqual(r["reply_source"], "screen")
        self.assertIn("fake screen text", r["reply"])

    def test_result_appends_chezmoi_paths(self):
        # The child's chezmoi-guard records its pending dotfiles at Stop
        # (chezmoi-paths.json) instead of blocking; result tells the parent.
        s, p, w = self.spawn("--", "x")
        ts = self.start_turn(w, "c1")
        self.end_turn(w, "c1")
        (self.state / s / "reply.md").write_text("did it\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        rec = self.state / s / "chezmoi-paths.json"
        src = self.home / ".local/share/chezmoi"
        paths = [str(src / "dot_zshrc"), str(self.home / "notes.txt")]
        rec.write_text(json.dumps({"paths": paths, "exact": paths[:1], "at": ts}))
        r = json.loads(self.cli("result", s, "--json").stdout)
        self.assertEqual(r["reply"], "did it\n\nchezmoi paths touched (uncommitted): dot_zshrc, ~/notes.txt")
        self.assertEqual(r["chezmoi_paths"], ["dot_zshrc", "~/notes.txt"])
        out = self.cli("result", s).stdout
        self.assertIn("chezmoi paths touched (uncommitted): dot_zshrc, ~/notes.txt", out)
        # A record from before this turn started is not this turn's.
        rec.write_text(json.dumps({"paths": paths, "exact": [], "at": ts - 100}))
        r = json.loads(self.cli("result", s, "--json").stdout)
        self.assertEqual((r["reply"], r["chezmoi_paths"]), ("did it\n", []))

    def test_run_end_to_end_with_the_fake_harness(self):
        (self.fake / "auto").write_text("")
        r = self.cli("run", "--json", "--timeout", "20", "--", "do it")
        self.assertEqual(r.returncode, 0, r.stderr)
        res = json.loads(r.stdout)
        self.assertEqual((res["status"], res["reply_source"]), ("done", "reply"))
        self.assertEqual(res["reply"], "Fake reply for %s\n" % res["id"])
        self.assertEqual(self.opt(res["window"], "@agent_spawn_result"), "read")
        self.assertEqual(self.opt(res["window"], "@agent_spawn_mode"), "sync")
        self.assertFalse(self.meta(res["id"])["notify"])

    def test_exited_records_a_death_and_wakes_the_parent(self):
        s, p, w = self.spawn("--task", "Doomed", "--", "run the server")
        self.start_turn(w, "p1")
        r = self.cli("_exited", s, "143")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("killed by SIGTERM", r.stderr)               # said in the tab, too
        ex = json.loads((self.state / s / "exit.json").read_text())
        self.assertEqual((ex["status"], ex["signal"], ex["turn"]), (143, "SIGTERM", 1))
        # A bare zsh is no agent: send refuses rather than paste into it.
        r = self.cli("send", s, "are you there")
        self.assertEqual(r.returncode, 12)
        self.assertIn("died: killed by SIGTERM", r.stderr)
        self.assertRegex((self.state / s / "events.log").read_text(), r"\n\d+ died: killed by SIGTERM at ")
        for _ in range(100):
            if self.mcp.calls:
                break
            time.sleep(0.1)
        self.assertIn("%s (claude child %s) 'Doomed' died (killed by SIGTERM at " % (s, p),
                      self.mcp.calls[-1]["args"]["message"])
        r = self.cli("result", s)
        self.assertEqual(r.returncode, 11, r.stderr)
        self.assertRegex(r.stdout.splitlines()[0], r"^%s failed \(running\): died: killed by SIGTERM at " % s)
        # Gone from tmux later (the watcher collects the tab): still the death.
        self.tm("kill-window", "-t", w)
        self.assertIn("died: killed by SIGTERM", self.cli("result", s).stdout)
        # A clean exit after a finished turn is only logged: done, no wake.
        n = len(self.mcp.calls)
        s2, _, w2 = self.spawn("--", "quick")
        self.start_turn(w2, "p1")
        self.end_turn(w2, "p1")
        self.assertEqual(self.cli("_exited", s2, "0").returncode, 0)
        self.assertIn("harness exited (status 0) after turn 1 was done", (self.state / s2 / "events.log").read_text())
        self.assertEqual(self.cli("result", s2).returncode, 0)
        # ⌃Z (128 + SIGTSTP): zsh is back, but `fg` resumes the turn. No death.
        s3, _, w3 = self.spawn("--", "suspended")
        self.start_turn(w3, "p1")
        r = self.cli("_exited", s3, str(128 + int(signal.SIGTSTP)))
        self.assertIn("suspended (SIGTSTP)", r.stderr)
        self.assertFalse((self.state / s3 / "exit.json").exists())
        self.assertEqual(self.cli("wait", s3, "--timeout", "0.3").returncode, 75)
        time.sleep(0.5)
        self.assertEqual(len(self.mcp.calls), n)

    # --- agent sleep ---

    def test_sleep_is_no_death(self):
        # agent-sleep.sh sets @agent_asleep right before its SIGTERM: the
        # launch line's `_exited ID 143` then records nothing, wakes nobody.
        s, p, w = self.spawn("--task", "Sleeper", "--", "x")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        self.setw(w, **{"@agent_asleep": "%d claude sess-1" % int(time.time())})
        r = self.cli("_exited", s, "143")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.state / s / "exit.json").exists())
        self.assertIn("put to sleep", (self.state / s / "events.log").read_text())
        time.sleep(0.3)
        self.assertEqual(self.mcp.calls, [])
        # Read without waking: done, listed asleep.
        r = self.cli("result", s, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        res = json.loads(r.stdout)
        self.assertEqual((res["status"], res["asleep"]), ("done", True))
        [row] = [x for x in json.loads(self.cli("list", "--json").stdout) if x["id"] == s]
        self.assertTrue(row["asleep"])
        self.assertIn("done asleep", self.cli("list").stdout)
        # send goes through message_agent (which wakes the tab first).
        r = self.cli("send", s, "more please")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.mcp.calls[-1]["args"]["pane"], p)

    def test_a_stale_death_does_not_outlive_a_sleep(self):
        # exit.json from a death BEFORE the harness was relaunched, slept and
        # woken: the sleep (or the wake stamp) after it voids it.
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "p1", ts=int(time.time()) - 600)
        self.end_turn(w, "p1", epoch=int(time.time()) - 590)
        (self.state / s / "exit.json").write_text(json.dumps({"at": int(time.time()) - 300, "status": 143,
                                                              "signal": "SIGTERM", "turn": 1}))
        self.assertEqual(self.cli("send", s, "hi").returncode, 12)        # dead, as before
        for opt, val in (("@agent_asleep", "%d claude x" % (int(time.time()) - 100)),
                         ("@agent_woke", str(int(time.time()) - 50))):
            with self.subTest(opt):
                self.tm("set-option", "-uw", "-t", w, "@agent_asleep")
                self.setw(w, **{opt: val})
                r = self.cli("send", s, "hi")
                self.assertEqual(r.returncode, 0, r.stderr)

    def test_tail_is_the_launch_lines_exited_tail(self):
        s, p, w = self.spawn("--", "x")
        r = self.cli("_tail", s)
        self.assertEqual((r.returncode, r.stdout), (0, "; command '%s' _exited %s $?\n" % (self.bin / "agent-spawn", s)))
        self.assertEqual(r.stderr, "")
        # It is exactly what the launch line ends with.
        self.assertTrue(AS.launch_line({"id": "codex", "cmd": "codex", "model": "-m", "prompt": "--"}, "/t/task.md",
                                       on_exit=AS.exit_cmd("s-x")).endswith(AS.exit_tail("s-x")))
        for bad in ("s-nosuch0000", "not-an-id"):
            r = self.cli("_tail", bad)
            self.assertEqual((r.returncode, r.stdout), (1, ""))

    def test_cancel_closes_a_sleeping_child(self):
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        self.setw(w, **{"@agent_asleep": "%d claude sess-1" % int(time.time())})
        # Like a live child: cancel alone keeps the tab (asleep), no keys sent.
        r = self.cli("cancel", s, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout), {"id": s, "status": "cancelled", "closed": False, "asleep": True})
        self.assertFalse((self.fake / "closed.log").exists())
        self.assertIn(w, self.tm("list-windows", "-a", "-F", "#{window_id}").stdout.split())
        self.assertEqual(self.meta(s)["turns"][-1]["status"], "cancelled")
        # --close closes it through closed-tabs.
        r = self.cli("cancel", s, "--close", "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout), {"id": s, "status": "cancelled", "closed": True, "asleep": True})
        self.assertIn("close %s" % p, (self.fake / "closed.log").read_text())
        self.assertNotIn(w, self.tm("list-windows", "-a", "-F", "#{window_id}").stdout.split())

    def test_a_failed_send_takes_its_turn_back(self):
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        self.setw(w, **{"@agent_spawn_result": "read"})
        n = len(self.meta(s)["turns"])
        self.mcp.replies.append({"text": "pane is gone", "isError": True})
        r = self.cli("send", s, "more")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(len(self.meta(s)["turns"]), n)
        self.assertEqual(self.opt(w, "@agent_spawn_result"), "read")
        # The resend counts once.
        self.assertEqual(self.cli("send", s, "more").returncode, 0)
        self.assertEqual(len(self.meta(s)["turns"]), n + 1)
        self.assertEqual(self.meta(s)["turns"][-1]["status"], "pending")

    def test_a_send_that_may_have_landed_keeps_its_turn(self):
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        n = len(self.meta(s)["turns"])
        self.mcp.replies.append({"text": "NOT CONFIRMED in @a (m:1.0, pane %1): why. It may have been submitted", "isError": True})
        r = self.cli("send", s, "more", "--json")
        self.assertIn("NOT CONFIRMED in", json.loads(r.stdout)["detail"])
        self.assertEqual(len(self.meta(s)["turns"]), n + 1)

    def test_a_woken_harness_that_dies_is_recorded(self):
        # The sleep's own SIGTERM: no .woke, or one from an earlier wake.
        sleep_dir = self.home / ".local/state/agent-sleep"
        sleep_dir.mkdir(parents=True)
        woke = sleep_dir / "sess-1.json.woke"
        t = int(time.time())
        for stale in (False, True):
            with self.subTest(stale=stale):
                s, p, w = self.spawn("--", "x")
                self.setw(w, **{"@agent_asleep": "%d claude sess-1" % t})
                if stale:
                    woke.write_text("")
                    os.utime(woke, (t - 100, t - 100))
                self.assertEqual(self.cli("_exited", s, "143").returncode, 0)
                self.assertFalse((self.state / s / "exit.json").exists())
        # Woken (the .woke file at/after the marker), the marker still up: dead.
        s, p, w = self.spawn("--", "x")
        self.setw(w, **{"@agent_asleep": "%d claude sess-1" % t})
        os.utime(woke, (t + 1, t + 1))
        self.assertEqual(self.cli("_exited", s, "1").returncode, 0)
        self.assertEqual(json.loads((self.state / s / "exit.json").read_text())["status"], 1)

    # --- delivery ---

    def test_deliver_batches_per_parent_and_close_notices(self):
        kids = [self.spawn("--task", "job %d" % i, "--", "x") for i in range(2)]
        for s, p, w in kids:
            self.start_turn(w, "p1")
            self.end_turn(w, "p1")
        procs = [subprocess.Popen(["python3", str(SPAWN), "_deliver", s], env=dict(self.env, AGENT_SPAWN_BATCH_S="1"))
                 for s, _, _ in kids]
        for pr in procs:
            self.assertEqual(pr.wait(timeout=20), 0)
        self.assertEqual(len(self.mcp.calls), 1)
        c = self.mcp.calls[0]
        self.assertEqual((c["name"], c["args"]["pane"], c["auth"]), ("message_agent", self.ppane, "Bearer test-token"))
        self.assertIn(c["pane"], {kids[0][1], kids[1][1]})            # the child's pane (A10)
        for s, _, _ in kids:
            self.assertIn("[agent-spawn] %s (claude child " % s, c["args"]["message"])
            self.assertIn("finished (done). Run: agent-spawn result %s" % s, c["args"]["message"])
        # The same finish delivered twice (a Stop and the watcher's restore): once.
        self.cli("_deliver", kids[1][0])
        self.assertEqual(len(self.mcp.calls), 1)
        # Collected already: no wake.
        self.cli("result", kids[0][0])
        self.cli("_deliver", kids[0][0])
        self.assertEqual(len(self.mcp.calls), 1)
        # Closed: told when busy or unread, not when read, never with the parent.
        self.assertEqual(self.cli("_notify-closed", kids[0][0]).returncode, 0)
        self.assertEqual(len(self.mcp.calls), 1)
        self.tm("kill-window", "-t", kids[1][2])
        self.cli("_notify-closed", kids[1][0])
        self.assertEqual(len(self.mcp.calls), 2)
        self.assertIsNone(self.mcp.calls[-1]["pane"])          # no live child to attribute to
        self.assertIn("%s (claude child %s) 'job 1' closed" % (kids[1][0], kids[1][1]),
                      self.mcp.calls[-1]["args"]["message"])
        s, _, w = self.spawn("--", "busy one")
        self.start_turn(w, "p1")
        self.cli("_notify-closed", s, "--parent-closing")
        self.assertEqual(len(self.mcp.calls), 2)
        self.cli("_notify-closed", s)
        self.assertIn("while still working", self.mcp.calls[-1]["args"]["message"])

    def test_owner_list_whoami_cancel_close(self):
        s, p, w = self.spawn("--", "mine")
        op, ow = self.agent_window()
        os_, _, _ = self.spawn("--", "theirs", TMUX_PANE=op)
        for verb in (["send", s, "hi"], ["wait", s, "--timeout", "1"], ["result", s]):
            r = self.cli(*verb, TMUX_PANE=op)
            self.assertEqual(r.returncode, 13, verb)
            self.assertIn("not your child", r.stderr)
        mine = json.loads(self.cli("list", "--json").stdout)
        self.assertEqual([x["id"] for x in mine], [s])
        both = json.loads(self.cli("list", "--all", "--json").stdout)
        self.assertEqual({x["id"] for x in both}, {s, os_})
        who = json.loads(self.cli("whoami", "--json", TMUX_PANE=p).stdout)
        self.assertEqual((who["spawn_id"], who["parent"]["window"]), (s, self.pwin))
        self.assertIn("you are subagent %s of @a" % s, self.cli("whoami", TMUX_PANE=p).stdout)
        # Cancel: marked before the interrupt, so its turn end wakes nobody
        # and lights no ✓.
        self.start_turn(w, "p1")
        self.assertEqual(self.cli("cancel", s).returncode, 0)
        self.assertEqual(self.opt(w, "@agent_spawn_result"), "read")
        self.end_turn(w, "p1")
        self.assertEqual(self.cli("_deliver", s).returncode, 0)
        self.assertEqual(self.mcp.calls, [])
        r = self.cli("wait", s, "--json")
        self.assertEqual(r.returncode, 12)
        r = json.loads(r.stdout)[0]
        self.assertEqual((r["status"], r["reply"], r["reply_source"]), ("cancelled", "", "none"))  # never the screen
        self.assertEqual(self.cli("close", s).returncode, 0)
        self.assertIn("close %s" % p, (self.fake / "closed.log").read_text())
        self.assertEqual(self.cli("close", s).returncode, 12)
        # A child with children of its own closes as a family.
        s3, p3, w3 = self.spawn("--", "has kids")
        self.setw(w3, **{"@agent_kids_sub": "1 0"})
        self.assertEqual(self.cli("close", s3).returncode, 0)
        self.assertIn("close-family %s" % p3, (self.fake / "closed.log").read_text())

    def test_cancel_resends_escape_while_the_turn_runs(self):
        (self.fake / "esc").write_text("")
        s, p, w = self.spawn("--", "x")
        for _ in range(50):
            if (self.fake / ("autostart-" + s)).exists():
                break
            time.sleep(0.1)
        time.sleep(0.3)
        self.start_turn(w, "p1")
        r = self.cli("cancel", s, AGENT_SPAWN_CANCEL_WAIT="0.3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.fake / ("esc-" + s)).read_text().strip(), "2")   # one more, then it stopped
        self.assertEqual(self.opt(w, "@agent_state"), "idle")

    def test_stored_turn_reads_after_the_tab_is_gone(self):
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "t1")
        (self.state / s / "reply.md").write_text("kept\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        self.end_turn(w, "t1")
        self.assertEqual(self.cli("wait", s).returncode, 0)
        self.tm("kill-window", "-t", w)
        r = self.cli("result", s, "--turn", "1", "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)["reply"], "kept\n")
        self.assertEqual(self.cli("result", s).returncode, 0)
        # Nothing stored: gone.
        s2, _, w2 = self.spawn("--", "y")
        self.tm("kill-window", "-t", w2)
        self.assertEqual(self.cli("result", s2, "--turn", "1").returncode, 12)

    def test_reopened_parent_keeps_its_children_by_session(self):
        s, p, w = self.spawn("--", "x")
        m = self.meta(s)
        m["parent"]["session_id"] = "sid-parent"
        (self.state / s / "meta.json").write_text(json.dumps(m))
        # ⌘Z brought the parent back as a new window, same session.
        np_, nw = self.agent_window()
        pid = self.tm("display-message", "-p", "-t", np_, "#{pane_pid}").stdout.strip()
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps(
            {"session_id": "sid-parent", "env": {"tmux_pane": np_}}))
        r = self.cli("result", s, "--json", TMUX_PANE=np_)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.meta(s)["parent"]["window"], self.meta(s)["parent"]["pane"]), (nw, np_))
        # Another session in that new window is still refused.
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps(
            {"session_id": "sid-other", "env": {"tmux_pane": np_}}))
        m = self.meta(s)
        m["parent"]["window"] = self.pwin
        (self.state / s / "meta.json").write_text(json.dumps(m))
        self.assertEqual(self.cli("result", s, TMUX_PANE=np_).returncode, 13)

    def test_follow_up_without_send_is_its_own_turn(self):
        s, p, w = self.spawn("--", "first")
        self.start_turn(w, "t1")
        (self.state / s / "reply.md").write_text("one\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})      # U1 writes both with the end
        self.end_turn(w, "t1")
        self.assertEqual(json.loads(self.cli("wait", s, "--json").stdout)[0]["reply"], "one\n")
        # Already collected, nothing new: the old result after the grace.
        r = self.cli("wait", s, "--json", AGENT_SPAWN_FOLLOWUP_GRACE="0.5")
        self.assertEqual((r.returncode, json.loads(r.stdout)[0]["reply"]), (0, "one\n"))
        # A message_agent follow-up (no `send`): wait gives it the grace to start.
        bg = subprocess.Popen(["python3", str(SPAWN), "wait", s, "--json", "--timeout", "15"], env=dict(
            self.env, AGENT_SPAWN_FOLLOWUP_GRACE="10"), stdout=subprocess.PIPE, text=True)
        time.sleep(1.2)
        self.start_turn(w, "t2")
        time.sleep(0.3)
        (self.state / s / "reply.md").write_text("two\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        self.end_turn(w, "t2", kind="quiet")
        out, _ = bg.communicate(timeout=20)
        r = json.loads(out)[0]
        self.assertEqual((bg.returncode, r["reply"], r["reply_turn"]), (0, "two\n", 2))
        self.assertTrue(self.meta(s)["turns"][1]["implicit"])
        self.assertEqual(json.loads(self.cli("result", s, "--turn", "1", "--json").stdout)["reply"], "one\n")

    def test_outbox_retries_and_keeps_until_delivered(self):
        s, p, w = self.spawn("--", "x")
        self.start_turn(w, "p1")
        self.end_turn(w, "p1")
        self.mcp.replies[:] = [{"text": "pane %s has no agent session" % self.ppane, "isError": True}]
        self.assertEqual(self.cli("_deliver", s, AGENT_SPAWN_RETRY_S="0.1").returncode, 0)
        self.assertEqual(len(self.mcp.calls), 2)                # refused (isError), then delivered
        self.assertEqual(list((self.state / "_outbox").glob("*/*.json")), [])
        s2, _, w2 = self.spawn("--", "y")
        self.start_turn(w2, "p1")
        self.end_turn(w2, "p1")
        self.mcp.replies[:] = [{"text": "error: nope", "isError": True}] * 3
        self.cli("_deliver", s2, AGENT_SPAWN_RETRY_S="0.1")
        self.assertEqual(len(self.mcp.calls), 5)                # three tries, then dropped
        self.assertIn("dropped after 3 tries", (self.state / s2 / "events.log").read_text())
        self.assertEqual(list((self.state / "_outbox").glob("*/*.json")), [])
        # Success text is never read as a refusal, whatever the handle says.
        s3, _, w3 = self.spawn("--", "z")
        self.start_turn(w3, "p1")
        self.end_turn(w3, "p1")
        self.mcp.replies[:] = ["sent to @stash-refusal-toast (could not wait: cannot)"]
        self.cli("_deliver", s3, AGENT_SPAWN_RETRY_S="0.1")
        self.assertEqual(len(self.mcp.calls), 6)                # once
        self.assertEqual(list((self.state / "_outbox").glob("*/*.json")), [])
        # Perhaps delivered (a Codex parent): never sent a second time.
        s4, _, w4 = self.spawn("--", "q")
        self.start_turn(w4, "p1")
        self.end_turn(w4, "p1")
        self.mcp.replies[:] = [{"text": "NOT CONFIRMED in @a (m:1.0, pane %1): why. It may have been submitted", "isError": True}]
        self.cli("_deliver", s4, AGENT_SPAWN_RETRY_S="0.1")
        self.assertEqual(len(self.mcp.calls), 7)
        self.assertEqual(list((self.state / "_outbox").glob("*/*.json")), [])
        # Pasted but not submitted: it may sit in the parent's box, so once too.
        s5, _, w5 = self.spawn("--", "r")
        self.start_turn(w5, "p1")
        self.end_turn(w5, "p1")
        self.mcp.replies[:] = [{"text": "pasted into @a (m:1.0, pane %1) but NOT submitted: why. The text may be sitting in its prompt box.", "isError": True}]
        self.cli("_deliver", s5, AGENT_SPAWN_RETRY_S="0.1")
        self.assertEqual(len(self.mcp.calls), 8)
        self.assertEqual(list((self.state / "_outbox").glob("*/*.json")), [])

    def test_birth_failure_takes_the_window_back(self):
        fake = self.tmp / "tmux-fails-birth"
        write_exe(fake, '#!/bin/sh\ncase "$*" in *@agent_spawn_mode*) echo "no birth" >&2; exit 1 ;; esac\n'
                        'exec "%s" "$@"\n' % REAL_TMUX)
        before = self.tm("list-windows", "-a", "-F", "#{window_id}").stdout.split()
        r = self.cli("spawn", "--", "x", LAUNCH_TMUX_BIN=str(fake))
        self.assertEqual(r.returncode, 1)
        self.assertIn("could not mark", r.stderr)
        self.assertEqual(self.tm("list-windows", "-a", "-F", "#{window_id}").stdout.split(), before)

    # --- adopt / detach / spawn --resume ---

    def adopt(self, pane, *a, **env):
        r = self.cli("adopt", pane, "--json", *a, **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)

    def active(self, session):
        return self.tm("display-message", "-p", "-t", session + ":", "#{window_id}").stdout.strip()

    def test_adopt_moves_the_tab_beside_its_siblings_and_drops_its_letter(self):
        s1, p1, w1 = self.spawn("--", "first")
        self.tm("new-session", "-d", "-s", "work", "sleep 600")
        ap, aw = self.agent_window("work", **{"@agent_kind": "codex", "@agent_key": "d",
                                              "@agent_summary": "proj/Fix the parser"})
        now = int(time.time())
        self.start_turn(aw, "p1", ts=now - 30)
        self.end_turn(aw, "p1", epoch=now - 20)
        main_active, work_before = self.active("main"), self.tm("list-windows", "-t", "work", "-F", "#{window_id}").stdout.split()
        info = self.adopt(ap)
        sid = info["id"]
        self.assertEqual((info["pane"], info["window"], info["letter"], info["was_letter"], info["harness"], info["task"]),
                         (ap, aw, "-", "d", "codex", "Fix the parser"))
        self.assertTrue(info["moved"].startswith("moved from work:"), info)
        # Moved into the parent's space, right after its last child; no view moved.
        self.assertEqual(self.tm("list-windows", "-t", "main", "-F", "#{window_id}").stdout.split()[:3], [self.pwin, w1, aw])
        self.assertNotIn(aw, self.tm("list-windows", "-t", "work", "-F", "#{window_id}").stdout.split())
        self.assertEqual(len(work_before) - 1, len(self.tm("list-windows", "-t", "work", "-F", "#{window_id}").stdout.split()))
        self.assertEqual(self.active("main"), main_active)
        # A spawned child's window options; its letter gone; its finished turn
        # already collected (no ✓ for old news).
        want = {"@agent_parent": self.pwin, "@agent_parent_pane": self.ppane, "@agent_spawn_id": sid,
                "@agent_spawn_task": "Fix the parser", "@agent_spawn_mode": "async", "@agent_key": "",
                "@agent_spawn_result": "read", "@agent_child": self.pwin}
        self.assertEqual({k: self.opt(aw, k) for k in want}, want)
        self.assertEqual(self.opt(self.pwin, "@agent_kids"), "2 1")    # w1 starting, the adopted tab idle
        m = self.meta(sid)
        self.assertEqual((m["adopted"]["letter"], m["adopted"]["session"], m["child"]["window"], m["child"]["harness"]),
                         ("d", "work", aw, "codex"))
        self.assertEqual((m["turns"][0]["status"], m["turns"][0]["turn_start"]), ("done", now - 30))
        self.assertTrue(m["turns"][0]["collected"])
        self.assertEqual({x["id"] for x in json.loads(self.cli("list", "--json").stdout)}, {s1, sid})
        self.assertEqual(self.cli("result", sid).returncode, 0)
        # send / the wake / wait, exactly as on a spawned child.
        r = self.cli("send", sid, "next", "step")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.mcp.calls[-1]["name"], self.mcp.calls[-1]["args"]["pane"]), ("message_agent", ap))
        self.assertEqual(self.opt(aw, "@agent_spawn_result"), "")
        self.start_turn(aw, "p2")
        (self.state / sid / "reply.md").write_text("did the next step\n")
        self.setw(aw, **{"@agent_reply_at": int(time.time())})
        self.end_turn(aw, "p2")
        self.assertEqual(self.cli("_deliver", sid).returncode, 0)
        wake = self.mcp.calls[-1]
        self.assertEqual((wake["name"], wake["args"]["pane"]), ("message_agent", self.ppane))
        self.assertIn("[agent-spawn] %s (codex child %s) 'Fix the parser' finished (done)" % (sid, ap), wake["args"]["message"])
        r = self.cli("wait", sid, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)[0]["reply"], "did the next step\n")

    def test_adopt_a_working_tab_waits_for_its_turn(self):
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        self.start_turn(aw, "p1")
        sid = self.adopt(ap)["id"]
        self.assertEqual(self.opt(aw, "@agent_spawn_result"), "")
        self.assertEqual(self.opt(self.pwin, "@agent_kids"), "1 1")
        self.assertEqual(self.cli("wait", sid, "--timeout", "0.5").returncode, 75)
        (self.state / sid / "reply.md").write_text("finished it\n")
        self.setw(aw, **{"@agent_reply_at": int(time.time())})
        self.end_turn(aw, "p1")
        r = self.cli("wait", sid, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)[0]["reply"], "finished it\n")

    def test_adopt_an_idle_tab_that_never_ran_a_turn(self):
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        sid = self.adopt(ap)["id"]
        # Not `starting`: its parent is not held for a turn nobody asked for.
        self.assertLessEqual(int(self.opt(aw, "@agent_kid_since")), int(time.time()) - AS.KIDS_START_GRACE)
        self.assertEqual(self.opt(self.pwin, "@agent_kids"), "1 0")
        r = self.cli("wait", sid, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("no turn since it was adopted", json.loads(r.stdout)[0]["detail"])
        # Its answer to the note, in the very second it was adopted: no task
        # turn, nobody woken.
        note_at = self.meta(sid)["notice"]["at"]
        self.start_turn(aw, "n1", ts=note_at)
        self.setw(aw, **{"@agent_spawn_result": "ready"})
        self.end_turn(aw, "n1")
        n = len(self.mcp.calls)
        self.assertEqual(self.cli("_deliver", sid).returncode, 0)
        self.assertEqual((self.mcp.calls[n:], len(self.meta(sid)["turns"])), ([], 1))
        self.assertEqual(self.opt(aw, "@agent_spawn_result"), "read")

    def test_adopt_refusals(self):
        def agent(session="main", **o):
            return self.agent_window(session, **dict({"@agent_kind": "claude"}, **o))

        def refused(target, *a, **env):
            r = self.cli("adopt", target, *a, **env)
            self.assertEqual(r.returncode, 13, (target, a, r.stdout, r.stderr))
            return r.stderr
        self.assertIn("no such pane", refused("%999"))
        self.assertIn("is you", refused(self.ppane))
        sp = self.tm("new-window", "-d", "-t", "main", "-P", "-F", "#{pane_id}", "sleep 600").stdout.strip()
        self.assertIn("shell", refused(sp))
        hp, _ = self.agent_window(**{"@space_home": "1"})
        self.assertIn("home", refused(hp))
        for sess, word in (("stash", "parked"), ("agents", "hidden session")):
            self.tm("new-session", "-d", "-s", sess, "sleep 600")
            self.tm("set-option", "-t", sess, "@space_hidden", "1")
            xp, _ = self.agent_window(sess)
            self.assertIn(word, refused(xp))
        pp, _ = self.agent_window(**{"@agent_pinned": "1"})
        self.assertIn("pinned", refused(pp))
        kp_, _ = self.agent_window(**{"@agent_kept": str(int(time.time()))})
        self.assertIn("kept", refused(kp_))
        ap, _ = self.agent_window(**{"@agent_kind": "aider"})
        self.assertIn("no hooks", refused(ap))
        # Someone else's child: refused, --force re-parents (its old record detached).
        op, ow = agent()
        os_, cp, cw = self.spawn("--", "theirs", TMUX_PANE=op)
        self.assertIn("--force re-parents", refused(cp))
        self.assertEqual(self.opt(ow, "@agent_kids"), "1 1")
        info = self.adopt(cp, "--force")
        self.assertEqual(info["reparented_from"], os_)
        self.assertEqual((self.opt(cw, "@agent_parent"), self.opt(cw, "@agent_spawn_id")), (self.pwin, info["id"]))
        self.assertEqual(self.opt(ow, "@agent_kids"), "")
        self.assertTrue(self.meta(os_)["detached_at"])
        self.assertEqual(self.cli("result", os_, TMUX_PANE=op).returncode, 12)
        self.assertIn("already your child", refused(cp))
        self.assertIn("already your child", refused(cp, "--force"))
        # Your own ancestor: a cycle, refused even with --force.
        rp, rw = agent()
        bp, bw = agent(**{"@agent_parent": rw})
        self.assertIn("ancestor", refused(rp, TMUX_PANE=bp))
        self.assertIn("ancestor", refused(rp, "--force", TMUX_PANE=bp))
        # Depth: a child adopting a tab with children of its own makes 3.
        dp, dw = agent()
        agent(**{"@agent_parent": dw})
        self.assertIn("deep", refused(dp, TMUX_PANE=bp))
        fp, fw = agent()
        self.adopt(fp, TMUX_PANE=bp)                       # a grandchild of rw: fine
        # Fan-out: rw's family has bw and fw; 4 more is 6, the tab's own children count.
        for _ in range(3):
            agent(**{"@agent_parent": rw})
        gp, gw = agent()
        agent(**{"@agent_parent": gw})
        self.assertIn("live children", refused(gp, TMUX_PANE=rp))   # 5 + 1 + 1 = 7
        lp, _ = agent()
        self.adopt(lp, TMUX_PANE=rp)                       # 5 + 1 = 6: the limit, allowed
        mp, _ = agent()
        self.assertIn("live children", refused(mp, TMUX_PANE=rp))
        self.adopt(mp, "--force", TMUX_PANE=rp)
        # The parent: not an agent, a home.
        self.assertIn("not an agent window", refused(dp, "--parent", sp))
        self.assertIn("can't tell which agent", refused(dp, TMUX_PANE=sp))
        self.assertIn("home", refused(dp, TMUX_PANE=hp))

    def test_spawn_standalone_is_a_tab_of_its_own(self):
        r = self.cli("spawn", "--standalone", "--task", "Own work", "--", "do the other thing")
        self.assertEqual(r.returncode, 0, r.stderr)
        sid, pane, win, _ = r.stdout.split()
        for _ in range(50):
            if (self.fake / ("env-" + sid)).exists() or self.opt(win, "@agent_state"):
                break
            time.sleep(0.1)
        # An agent tab, linked to nobody.
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind")), ("idle", "claude"))
        for o in AS.CHILD_OPTS:
            self.assertEqual(self.opt(win, o), "", o)
        self.assertIn(self.opt(self.pwin, "@agent_kids"), ("", "0 0"))
        env = self.tm("show-environment", "-t", "main").stdout
        self.assertNotIn("AGENT_ROLE=child", env)
        body = (self.state / sid / "task.md").read_text()
        self.assertTrue(body.startswith("do the other thing\n"))
        self.assertNotIn("You are a subagent", body)
        self.assertIn("You are a standalone tab", body)
        m = self.meta(sid)
        self.assertEqual((m["standalone"], m["detached_by"], m["notify"]), (True, "parent", False))
        self.assertTrue(m["detached_at"])
        self.assertEqual(self.cli("wait", sid, "--timeout", "1").returncode, 12)

    def test_spawn_standalone_refusals(self):
        # A child makes no free tab, linked or not (its parent closed, it cut itself loose); one its parent cut loose may.
        sid, pane, win = self.spawn("--", "x")
        r = self.cli("spawn", "--standalone", "--parent", pane, "--", "y")
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("a subagent can't open a standalone tab", r.stderr)
        s2, p2, w2 = self.spawn("--", "x")
        self.tm("set-option", "-uw", "-t", w2, "@agent_parent")
        self.assertEqual(self.cli("spawn", "--standalone", "--", "y", TMUX_PANE=p2).returncode, 13)
        s3, p3, w3 = self.spawn("--", "x")
        self.assertEqual(self.cli("detach", s3, TMUX_PANE=p3).returncode, 0)
        self.assertEqual(self.cli("spawn", "--standalone", "--", "y", TMUX_PANE=p3).returncode, 13)
        self.assertEqual(self.cli("detach", sid).returncode, 0)
        r = self.cli("spawn", "--standalone", "--", "y", TMUX_PANE=pane)
        self.assertEqual(r.returncode, 0, r.stderr)
        for extra in (["--resume", "s"], ["--close-on-done"]):
            self.assertNotEqual(self.cli("spawn", "--standalone", *extra, "--", "y").returncode, 0)
        self.assertEqual(self.cli("run", "--standalone", "--", "y").returncode, 2)

    def test_a_child_cannot_pass_for_its_parent_when_it_detaches_itself(self):
        # Its own pane with --parent naming the parent's; its own environment with no pane at all.
        s1, p1, w1 = self.spawn("--", "x")
        self.assertEqual(self.cli("detach", s1, "--parent", self.ppane, TMUX_PANE=p1).returncode, 0)
        self.assertEqual(self.meta(s1)["detached_by"], "child")
        # A pane variable that names the parent, typed in the child's own pane: the terminal tells.
        s2, p2, w2 = self.spawn("--", "x")
        out = self.tmp / "forged"
        self.tm("respawn-pane", "-k", "-t", p2, "env TMUX_PANE=%s %s python3 %s detach %s > %s 2>&1; sleep 60" % (
            self.ppane, " ".join("%s=%s" % (k, AS.sq(v)) for k, v in self.env.items()
                                 if k.startswith(("AGENT_", "FAKE_", "TMUX_MCP", "TMUX_ASS")) or k in ("HOME", "PATH")),
            SPAWN, s2, out))
        for _ in range(100):
            if self.meta(s2).get("detached_by"):
                break
            time.sleep(0.1)
        self.assertEqual(self.meta(s2).get("detached_by"), "child", out.read_text() if out.exists() else "")
        # Nor does a child free one of its own.
        s4, p4, w4 = self.spawn("--", "x")
        r = self.cli("spawn", "--", "grandchild", TMUX_PANE=p4)
        self.assertEqual(r.returncode, 0, r.stderr)
        kid = r.stdout.split()[0]
        self.assertEqual(self.cli("detach", kid, TMUX_PANE=p4).returncode, 0)
        self.assertEqual(self.meta(kid)["detached_by"], "a held child")
        # Nor open a standalone tab in its parent's name.
        s3, p3, w3 = self.spawn("--", "x")
        self.assertEqual(self.cli("spawn", "--standalone", "--parent", self.ppane, "--", "y", TMUX_PANE=p3).returncode, 13)

    def test_an_adopted_tabs_older_records_point_at_the_new_one(self):
        s1, p1, w1 = self.spawn("--", "x")
        self.assertEqual(self.cli("detach", s1, "--quiet").returncode, 0)
        r = self.cli("adopt", p1, "--quiet")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.meta(s1)["next"], r.stdout.split()[0])
        # An orphan's record, never marked detached, too.
        s2, p2, w2 = self.spawn("--", "x")
        self.setw(w2, **{"@agent_kid_orphan": "1"})
        self.tm("set-option", "-uw", "-t", w2, "@agent_parent")
        self.tm("set-option", "-uw", "-t", w2, "@agent_child")
        r = self.cli("adopt", p2, "--quiet")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.meta(s2)["next"], r.stdout.split()[0])

    def test_detach_restores_a_standalone_agent(self):
        s, p, w = self.spawn("--", "middle")
        g, gp, gw = self.spawn("--", "grandchild", TMUX_PANE=p)
        self.start_turn(w, "t1")
        (self.state / s / "reply.md").write_text("first reply\n")
        self.setw(w, **{"@agent_reply_at": int(time.time())})
        self.end_turn(w, "t1")
        op, ow = self.agent_window()
        r = self.cli("detach", s, TMUX_PANE=op)
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("not your child", r.stderr)
        r = self.cli("detach", s, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout), {"id": s, "status": "detached", "pane": p, "window": w, "by": "parent",
                                                "parent": self.pwin, "note": "sent"})
        note = self.mcp.calls[-1]
        self.assertEqual((note["name"], note["args"]["pane"], note["pane"]), ("message_agent", p, self.ppane))
        self.assertIn("You are a standalone tab again", note["args"]["message"])
        for k in AS.CHILD_OPTS:
            self.assertEqual(self.opt(w, k), "", k)
        # The parent's counts at once; the grandchild stays the tab's child.
        self.assertEqual(self.opt(self.pwin, "@agent_kids"), "")
        self.assertEqual((self.opt(gw, "@agent_parent"), self.opt(gw, "@agent_child")), (w, w))
        self.assertEqual(self.opt(w, "@agent_kids"), "1 1")
        m = self.meta(s)
        self.assertEqual(m["detached_by"], "parent")
        self.assertEqual(json.loads(self.cli("list", "--json").stdout), [])
        self.assertTrue({x["id"]: x for x in json.loads(self.cli("list", "--all", "--json").stdout)}[s]["detached"])
        self.assertIn("detach", self.cli("list", "--all").stdout)
        # Its turn was still held open by its own (busy) grandchild when it
        # was detached: the record says detached (12), with the reply it had.
        r = self.cli("result", s, "--json")
        self.assertEqual(r.returncode, 12, r.stderr)
        self.assertEqual((json.loads(r.stdout)["status"], json.loads(r.stdout)["reply"]), ("detached", "first reply\n"))
        r = self.cli("send", s, "more")
        self.assertEqual(r.returncode, 12)
        self.assertIn("detached", r.stderr)
        self.assertIn("already detached", self.cli("detach", s).stderr)
        # A later turn wakes nobody.
        self.start_turn(w, "t2")
        self.end_turn(w, "t2")
        self.assertEqual(self.cli("_deliver", s).returncode, 0)
        self.assertEqual(self.cli("_notify-closed", s, "--busy").returncode, 0)
        self.assertEqual([c for c in self.mcp.calls if c["args"].get("pane") == self.ppane], [])
        # The child itself may detach (by its pane); a parent by pane too.
        s2, p2, w2 = self.spawn("--", "self")
        r = self.cli("detach", p2, "--json", TMUX_PANE=p2)
        self.assertEqual((r.returncode, json.loads(r.stdout)["by"]), (0, "child"), r.stderr)
        s3, p3, w3 = self.spawn("--", "by pane")
        self.assertEqual(self.cli("detach", p3).returncode, 0)
        self.assertEqual(self.opt(w3, "@agent_spawn_id"), "")
        self.assertIn("no agent-spawn child", self.cli("detach", op).stderr)
        # Detached, then adopted again: a new record.
        info = self.adopt(p3)
        self.assertNotEqual(info["id"], s3)
        self.assertEqual(self.opt(w3, "@agent_parent"), self.pwin)

    # --- adopt: views, the gap, the note; a wait cut short by a detach ---

    def control_client(self, session):
        """A real client (control mode) attached to SESSION: its name."""
        p = subprocess.Popen([REAL_TMUX, "-L", self.name, "-f", "/dev/null", "-C", "attach", "-t", session],
                             stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=self.base)

        def stop():
            p.kill()
            p.wait(timeout=5)
        self.addCleanup(stop)
        for _ in range(50):
            for line in self.tm("list-clients", "-F", "#{client_pid} #{client_name}").stdout.splitlines():
                pid, name = line.split(" ", 1)
                if pid == str(p.pid):
                    return name
            time.sleep(0.1)
        self.fail("no control client")

    def nav_hooks(self):
        nav = SCRIPTS / "executable_nav.sh"
        self.tm("set-hook", "-g", "client-session-changed[30]",
                "run-shell -b \"bash '%s' record client '#{hook_client}'\"" % nav)
        self.tm("set-hook", "-g", "session-window-changed[30]",
                "run-shell -b \"bash '%s' record session '#{hook_session}'\"" % nav)

    def nav(self, client):
        key = "".join(ch if ch.isalnum() else "_" for ch in client)
        time.sleep(1)                   # the hooks run in the background
        return self.tm("show-options", "-gqv", "@nav_" + key).stdout.strip()

    def client_on(self, client):
        for line in self.tm("list-clients", "-F", "#{client_name}\t#{session_name}\t#{window_id}").stdout.splitlines():
            n, sess, win = line.split("\t")
            if n == client:
                return sess, win
        return None

    def nav_record(self, client):
        subprocess.run(["bash", str(SCRIPTS / "executable_nav.sh"), "record", "client", client], env=self.env,
                       timeout=10, capture_output=True)

    def test_adopt_keeps_a_client_on_the_tab_it_is_looking_at(self):
        self.nav_hooks()
        # Across spaces: a client on work, looking at the tab.
        self.tm("new-session", "-d", "-s", "work", "sleep 600")
        w0 = self.active("work")
        ap, aw = self.agent_window("work", **{"@agent_kind": "claude"})
        self.tm("select-window", "-t", aw)
        c = self.control_client("work")
        self.nav_record(c)
        before = self.nav(c)
        self.assertEqual(before.split("|")[0].split(":")[1], aw, before)
        self.adopt(ap, "--quiet")
        self.assertEqual(self.client_on(c), ("main", aw))
        self.assertEqual(self.tm("list-windows", "-t", "main", "-F", "#{window_id}").stdout.split()[:2], [self.pwin, aw])
        after = self.nav(c)
        self.assertEqual(after.split("|")[0].split(":")[1], aw, after)   # the same window via main: no step
        self.assertNotIn(w0, after)                                       # tmux's bounce never recorded
        self.assertEqual(after.split("|")[1:], before.split("|")[1:])
        # Within a space: the tab is main's current window, and moves.
        self.tm("new-window", "-d", "-t", "main", "sleep 600")
        bp, bw = self.agent_window("main", **{"@agent_kind": "claude"})
        self.tm("select-window", "-t", bw)
        self.nav_record(c)
        before = self.nav(c)
        self.assertEqual(self.client_on(c), ("main", bw))
        self.adopt(bp, "--quiet")
        self.assertEqual(self.tm("list-windows", "-t", "main", "-F", "#{window_id}").stdout.split()[:3],
                         [self.pwin, aw, bw])
        self.assertEqual(self.client_on(c), ("main", bw))
        self.assertEqual(self.nav(c), before)
        # Nobody looking at it: the client stays where it is.
        self.tm("new-session", "-d", "-s", "other", "sleep 600")
        xp, xw = self.agent_window("other", **{"@agent_kind": "claude"})
        self.adopt(xp, "--quiet")
        self.assertEqual(self.client_on(c), ("main", bw))
        self.assertEqual(self.nav(c), before)

    def test_adopt_a_turn_ending_mid_adopt_still_wakes_the_parent(self):
        sess = "0e3c1f9a-3333-4222-8333-123456789abc"
        self.claude_session(sess, self.tmp)
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        pid = self.tm("display-message", "-p", "-t", ap, "#{pane_pid}").stdout.strip()
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps({"session_id": sess, "env": {"tmux_pane": ap}}))
        ts = self.start_turn(aw, "p1")
        # agent-spawn's first status read of the tab is followed, at once, by
        # the turn's end: its Stop then saw no @agent_spawn_id.
        wrapper = self.tmp / "gap.py"
        wrapper.write_text(
            "import importlib.machinery, importlib.util, os, subprocess, sys\n"
            "loader = importlib.machinery.SourceFileLoader('agent_spawn_gap', sys.argv[1])\n"
            "spec = importlib.util.spec_from_loader('agent_spawn_gap', loader)\n"
            "AS = importlib.util.module_from_spec(spec); loader.exec_module(AS)\n"
            "orig, done = AS.status_of, []\n"
            "def status_of(tm, win):\n"
            "    r = orig(tm, win)\n"
            "    if not done and win == os.environ['GAP_WIN']:\n"
            "        done.append(1)\n"
            "        subprocess.run(os.environ['GAP_CMD'], shell=True, check=True)\n"
            "    return r\n"
            "AS.status_of = status_of\n"
            "sys.exit(AS.main(sys.argv[2:]))\n")
        end = "tmux set-option -w -t %s @agent_state idle \\; set-option -w -t %s @agent_turn_end '%d p1 loud'" % (
            aw, aw, ts + 1)
        r = subprocess.run(["python3", str(wrapper), str(SPAWN), "adopt", ap, "--json"], capture_output=True, text=True,
                           env=dict(self.env, GAP_WIN=aw, GAP_CMD=end), timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        info = json.loads(r.stdout)
        self.assertEqual(info["note"], "after its turn (it just ended)")
        sid = info["id"]
        self.assertEqual((self.state / sid / "reply.md").read_text(), "Built.")
        self.assertRegex(self.opt(aw, "@agent_reply_at"), r"^\d+$")
        for _ in range(100):            # _deliver, detached: the wake, then the note
            if any(c["args"].get("pane") == ap for c in self.mcp.calls):
                break
            time.sleep(0.1)
        wakes = [c for c in self.mcp.calls if c["args"].get("pane") == self.ppane]
        self.assertEqual(len(wakes), 1, self.mcp.calls)
        self.assertIn("'%s' finished (done)" % info["task"], wakes[0]["args"]["message"])
        notes = [c for c in self.mcp.calls if c["args"].get("pane") == ap]
        self.assertEqual(len(notes), 1, self.mcp.calls)
        self.assertIn("You are now a subagent of @a", notes[0]["args"]["message"])
        self.assertEqual(json.loads(self.cli("result", sid, "--json").stdout)["reply"], "Built.")

    def test_the_adoption_note_is_no_task_turn(self):
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        now = int(time.time())
        self.start_turn(aw, "p1", ts=now - 30)
        self.end_turn(aw, "p1", epoch=now - 20)
        info = self.adopt(ap)
        sid = info["id"]
        self.assertEqual(info["note"], "sent")
        note = self.mcp.calls[-1]
        self.assertEqual((note["name"], note["args"]["pane"], note["pane"]), ("message_agent", ap, self.ppane))
        for want in ("You are now a subagent of @a (pane %s), as agent-spawn %s" % (self.ppane, sid),
                     "agent-needs-you", "don't commit"):
            self.assertIn(want, note["args"]["message"])
        frozen = (self.state / sid / "reply-1.md").read_text()
        # The tab answers the note: a turn, its Stop's reply.md, _deliver.
        self.start_turn(aw, "n1")
        r = self.cli("wait", sid, "--json", "--timeout", "5")
        self.assertEqual((r.returncode, json.loads(r.stdout)[0]["status"]), (0, "done"), r.stderr)
        (self.state / sid / "reply.md").write_text("Understood.\n")
        self.setw(aw, **{"@agent_reply_at": int(time.time()), "@agent_spawn_result": "ready"})
        self.end_turn(aw, "n1")
        n = len(self.mcp.calls)
        self.assertEqual(self.cli("_deliver", sid).returncode, 0)
        self.assertEqual(self.mcp.calls[n:], [])                        # nobody woken
        self.assertEqual(self.opt(aw, "@agent_spawn_result"), "read")    # no ✓
        m = self.meta(sid)
        self.assertEqual(len(m["turns"]), 1)
        self.assertTrue(m["notice"]["turn_start"])
        res = json.loads(self.cli("result", sid, "--json").stdout)
        self.assertEqual((res["status"], res["reply"]), ("done", frozen))
        # Real work after it is a turn of its own, and wakes the parent.
        self.assertEqual(self.cli("send", sid, "now", "the", "task").returncode, 0)
        later = int(time.time()) + 1
        self.start_turn(aw, "p2", ts=later)
        (self.state / sid / "reply.md").write_text("Task done.\n")
        self.setw(aw, **{"@agent_reply_at": later})
        self.end_turn(aw, "p2", epoch=later)
        self.assertEqual(self.cli("_deliver", sid).returncode, 0)
        self.assertEqual(self.mcp.calls[-1]["args"]["pane"], self.ppane)
        self.assertEqual(len(self.meta(sid)["turns"]), 2)
        self.assertEqual(json.loads(self.cli("result", sid, "--json").stdout)["reply"], "Task done.\n")
        # --quiet: no note; a tab detaching itself gets none either.
        bp, _ = self.agent_window(**{"@agent_kind": "claude"})
        n = len(self.mcp.calls)
        self.assertEqual(self.adopt(bp, "--quiet")["note"], "quiet")
        r = self.cli("detach", bp, "--json", TMUX_PANE=bp)
        self.assertEqual(json.loads(r.stdout)["note"], "not needed (it detached itself)")
        cp, _ = self.agent_window(**{"@agent_kind": "claude"})
        self.adopt(cp, "--quiet")
        r = self.cli("detach", cp, "--quiet", "--json")
        self.assertEqual(json.loads(r.stdout)["note"], "quiet")
        self.assertEqual(self.mcp.calls[n:], [])

    def test_a_wait_cut_short_by_a_detach_says_detached(self):
        s, p, w = self.spawn("--", "long job")
        self.start_turn(w, "t1")
        waiter = subprocess.Popen(["python3", str(SPAWN), "wait", s, "--timeout", "20"], env=self.env,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        time.sleep(1)
        self.assertEqual(self.cli("detach", s, "--quiet").returncode, 0)
        out, err = waiter.communicate(timeout=20)
        self.assertEqual(waiter.returncode, 12, err)
        self.assertTrue(out.startswith("%s detached: detached from its parent (parent)" % s), out)

    def test_close_family_takes_an_adopted_child(self):
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        self.tm("new-session", "-d", "-s", "work", "sleep 600")
        bp, bw = self.agent_window("work", **{"@agent_kind": "claude"})
        sid = self.adopt(ap)["id"]
        sid2 = self.adopt(bp)["id"]

        def family():
            r = subprocess.run(["bash", str(SCRIPTS / "executable_closed-tabs.sh"), "family", self.pwin],
                               env=self.env, capture_output=True, text=True, timeout=20)
            self.assertEqual(r.returncode, 0, r.stderr)
            return {f[0]: f for f in (l.split("\t") for l in r.stdout.splitlines())}
        fam = family()
        self.assertEqual(set(fam), {self.pwin, aw, bw})
        self.assertEqual((fam[aw][3], fam[aw][5], fam[bw][5]), (self.pwin, sid, sid2))
        self.assertEqual(self.cli("detach", sid).returncode, 0)
        self.assertEqual(set(family()), {self.pwin, bw})

    def claude_session(self, sid, cwd, first="Build the widget\nand test it"):
        d = self.home / ".claude/projects/-proj"
        d.mkdir(parents=True, exist_ok=True)
        (d / (sid + ".jsonl")).write_text(
            json.dumps({"type": "user", "cwd": str(cwd), "message": {"role": "user", "content": first}}) + "\n"
            + json.dumps({"type": "assistant", "cwd": str(cwd), "message": {"role": "assistant",
                                                                             "content": [{"type": "text", "text": "Built."}]}}) + "\n")

    def autostart(self, sid):
        for _ in range(50):
            f = self.fake / ("autostart-" + sid)
            if f.exists() and f.read_text().strip():
                return f.read_text().strip()
            time.sleep(0.1)
        self.fail("no autostart for " + sid)

    def test_spawn_resume(self):
        sess = "0e3c1f9a-1111-4222-8333-123456789abc"
        proj = self.tmp / "proj"
        proj.mkdir()
        self.claude_session(sess, proj)
        # No prompt: `claude --resume ID` in the session's own directory, nothing sent.
        r = self.cli("spawn", "--resume", sess, "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        info = json.loads(r.stdout)
        line = self.autostart(info["id"])
        self.assertIn("command claude --resume '%s'; command '%s' _exited %s $?" % (sess, self.bin / "agent-spawn", info["id"]), line)
        self.assertNotIn("--add-dir", line)
        self.assertNotIn("task brief", line)
        self.assertEqual(info["dir"], os.path.realpath(proj))
        self.assertEqual(self.tm("display-message", "-p", "-t", info["pane"], "#{pane_current_path}").stdout.strip(),
                         os.path.realpath(proj))
        self.assertEqual(self.opt(info["window"], "@agent_spawn_task"), "resumed: Build the widget")
        self.assertLessEqual(int(self.opt(info["window"], "@agent_kid_since")), int(time.time()) - AS.KIDS_START_GRACE)
        self.assertNotIn("[task from", (self.state / info["id"] / "task.md").read_text())
        m = self.meta(info["id"])
        self.assertEqual((m["resume"], m["child"]["session_id"]), (sess, sess))
        r = self.cli("wait", info["id"], "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        res = json.loads(r.stdout)[0]
        self.assertIn("no turn since it was resumed", res["detail"])
        self.assertEqual(res["reply"], "Built.")                       # the session's own last reply
        # A live child already resuming it: never twice.
        r = self.cli("spawn", "--resume", sess, "--", "go on")
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("already running", r.stderr)
        self.tm("kill-window", "-t", info["window"])
        # With a prompt: wrapped as any brief, the pointer after --resume.
        r = self.cli("spawn", "--resume", sess, "--json", "--", "now", "add", "docs")
        self.assertEqual(r.returncode, 0, r.stderr)
        info2 = json.loads(r.stdout)
        line = self.autostart(info2["id"])
        self.assertIn("command claude --resume '%s' '--add-dir=%s' -- " % (sess, self.state / info2["id"]), line)
        self.assertIn("Your task brief is in", line)
        self.assertNotIn("now add docs", line)
        self.assertTrue((self.state / info2["id"] / "task.md").read_text().startswith(
            "[task from @a · agent-spawn %s]\n\nnow add docs\n" % info2["id"]))
        self.assertEqual(self.opt(info2["window"], "@agent_spawn_task"), "now add docs")
        self.tm("kill-window", "-t", info2["window"])
        # A tab already running that session (its tracker record on a live pane).
        xp, _ = self.agent_window()
        pid = self.tm("display-message", "-p", "-t", xp, "#{pane_pid}").stdout.strip()
        (self.res / ("claude-%s.json" % pid)).write_text(json.dumps({"session_id": sess, "env": {"tmux_pane": xp}}))
        r = self.cli("spawn", "--resume", sess)
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("already running in pane %s" % xp, r.stderr)
        # Refusals and usage errors.
        for args, code, word in ((["--resume", "1111aaaa-0000-0000-0000-000000000000"], 13,
                                  "neither a Claude session (~/.claude/projects) nor a Codex session"),
                                 (["--resume", "1111aaaa-0000-0000-0000-000000000000", "--harness", "claude"], 13,
                                  "no Claude session"),
                                 (["--resume", sess, "--harness", "opencode"], 13, "Claude and Codex only"),
                                 (["--resume", sess, "--harness", "codex"], 13, "no Codex session"),
                                 (["--resume", sess, "--dir", str(self.tmp)], 2, "not session"),
                                 (["--resume", "../../etc"], 2, "not a Claude session id")):
            r = self.cli("spawn", *args)
            self.assertEqual(r.returncode, code, (args, r.stderr))
            self.assertIn(word, r.stderr)

    def codex_session(self, sid, cwd, first="Fix the parser\nthen test it", last_cwd=None, archived=False,
                      model="gpt-5.5-codex", effort="high"):
        """A Codex rollout under the fake HOME's ~/.codex/sessions (or
        archived_sessions), and its tab hooks trusted (codex_trust). Junk
        lines a real reader must skip: JSON that is no object, a null text,
        a payload that is no object. Two turn_contexts: the LAST one's model
        and effort count."""
        codex = self.home / ".codex"
        d = codex / ("archived_sessions" if archived else "sessions/2026/12/14")
        d.mkdir(parents=True, exist_ok=True)
        recs = [{"type": "session_meta", "payload": {"id": sid, "cwd": str(cwd)}},
                {"type": "turn_context", "payload": {"cwd": str(cwd), "model": "gpt-old", "effort": "low"}},
                [1, 2], "a string", None, 7,
                {"type": "response_item", "payload": "not an object"},
                {"type": "response_item", "payload": {"type": "message", "role": "user", "content": None}},
                {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": None}, "junk"]}},
                {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": "<environment_context>\n  <cwd>%s</cwd>\n</environment_context>" % cwd}]}},
                {"type": "response_item", "payload": {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": first}]}},
                {"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [
                    {"type": "output_text", "text": None}, {"type": "output_text", "text": "Parser fixed."}]}},
                {"type": "turn_context", "payload": {"cwd": str(last_cwd or cwd), "model": model, "effort": effort}},
                {"type": "event_msg", "payload": {"type": "task_complete", "last_agent_message": "Parser fixed."}}]
        (d / ("rollout-2026-12-14T10-00-00-%s.jsonl" % sid)).write_text("".join(json.dumps(r) + "\n" for r in recs))
        hp = codex / "hooks.json"
        hp.write_text(json.dumps({"hooks": {"Stop": [{"hooks": [{"command": "~/agent-tab-indicator.sh done codex"}]}]}}))
        (codex / "config.toml").write_text('[hooks.state."%s:stop:0:0"]\ntrusted_hash = "sha256:b"\n' % hp)

    CODEX_SHAPES = (
        # (shape, live): how `ps` shows a process naming `codex ... resume SID`.
        ("native", True),     # the native binary, a flag before `resume`
        ("node", True),       # node + the npm script, the wrapper's --no-daemon -c first
        ("wrapper", True),    # sh running ~/.local/bin/codex
        ("maxctx", True),     # python running codex-max-context.py launch
        ("images", False),    # `-i a.png resume ID`: images, no resume
        ("prompt", False),    # `codex fix resume ID`: a prompt
        ("grep", False),      # grep codex resume ID
        ("pgrep", False),     # pgrep -f codex resume ID
        ("claude", False),    # claude codex resume ID (a prompt that starts so)
    )

    def codex_argv(self, shape, sess):
        """A long-lived process (30 s) whose argv has SHAPE (CODEX_SHAPES):
        real interpreters under the names ps shows, never a real codex."""
        d = self.tmp / "shapes"
        if not d.exists():
            for sub in ("hosts", "npm", "wrap", "native"):
                (d / sub).mkdir(parents=True)
            py = os.path.realpath(sys.executable)
            for name in ("node",):
                os.symlink(py, d / "hosts" / name)
            for name in ("grep", "pgrep", "claude"):
                os.symlink("/bin/sh", d / "hosts" / name)
            os.symlink(py, d / "native/codex")
            (d / "npm/codex").write_text("import time; time.sleep(30)\n")
            # One-second naps: a killed shell leaves no 30 s orphan behind.
            (d / "wrap/codex").write_text("i=0; while [ $i -lt 30 ]; do sleep 1; i=$((i + 1)); done\n")
            (d / "codex-max-context.py").write_text("import time; time.sleep(30)\n")
        nap = "__import__('time').sleep(30)"
        return {"native": [str(d / "native/codex"), "-c", nap, "resume", sess],
                "node": [str(d / "hosts/node"), str(d / "npm/codex"), "--no-daemon", "-c", "model_context_window=1",
                         "resume", sess],
                "wrapper": ["/bin/sh", str(d / "wrap/codex"), "resume", sess],
                "maxctx": [os.path.realpath(sys.executable), str(d / "codex-max-context.py"), "launch", "-m", "x",
                           "resume", sess],
                "images": [str(d / "native/codex"), "-c", nap, "-i", "a.png", "resume", sess],
                "prompt": [str(d / "native/codex"), "-c", nap, "fix", "resume", sess],
                "grep": [str(d / "hosts/grep"), str(d / "wrap/codex"), "resume", sess],
                "pgrep": [str(d / "hosts/pgrep"), "-f", str(d / "wrap/codex"), "resume", sess],
                "claude": [str(d / "hosts/claude"), str(d / "wrap/codex"), "resume", sess]}[shape]

    def test_codex_resumed_ids_and_turn_context(self):
        s = "019b2c3d-3333-7222-8333-123456789abc"
        for argv, want in ((["/v/codex", "resume", s], [s]),
                           (["node", "/x/.bun/bin/codex", "--no-daemon", "-c", "resume", "resume", s, "hi"], [s]),
                           (["/bin/zsh", "/h/.local/bin/codex", "-m", "x", "resume", "--all", s], [s]),
                           (["/usr/bin/python3", "/s/codex-max-context.py", "launch", "-m", "x", "resume", "-m", "y", s],
                            [s]),
                           (["codex", "-i", "a.png", "b.png", "-m", "x", "resume", s], [s]),
                           (["codex", "-i", "a.png", "resume", s], []),            # images, all of them
                           (["/v/codex", "resume", "--last"], []),
                           (["/v/codex", "fix", "resume", s], []),                 # a prompt
                           (["/v/codex", "--", "resume", s], []),
                           (["python3", "-c", "x", "/x/codex", "resume", s], []),
                           (["python3", "/x/codex", "resume", s], []),             # python is no codex host
                           (["grep", "codex", "resume", s], []),
                           (["pgrep", "-f", "codex", "resume", s], []),
                           (["claude", "codex", "resume", s], []),
                           (["/bin/sh", "/s/codex-max-context.py", "launch", "resume", s], [])):
            with self.subTest(argv=argv):
                self.assertEqual(AS.codex_resumed_ids(argv), want)
        # The LAST turn_context's model and effort; junk lines skipped; a
        # malformed name is dropped, never passed to the shell line.
        self.codex_session(s, self.tmp)
        old = AS.HOME
        AS.HOME = str(self.home)
        try:
            with mock.patch.dict(os.environ, {"CODEX_HOME": str(self.home / ".codex")}):
                path = AS.codex_session_path(s)
                self.assertEqual(AS.codex_turn_context(path), ("gpt-5.5-codex", "high"))
                self.assertEqual(AS.codex_first_user_text(path), "Fix the parser\nthen test it")
                self.assertEqual(AS.read_codex(path), "Parser fixed.")
                self.codex_session(s, self.tmp, model="gpt; rm -rf ~", effort="High!")
                self.assertEqual(AS.codex_turn_context(path), ("", ""))
                self.codex_session(s, self.tmp, model=None, effort=None)
                self.assertEqual(AS.codex_turn_context(path), ("", ""))
                self.assertEqual(AS.codex_turn_context(str(self.tmp / "missing.jsonl")), ("", ""))
        finally:
            AS.HOME = old

    def test_spawn_resume_codex(self):
        sess = "019b2c3d-1111-7222-8333-123456789abc"
        proj, moved = self.tmp / "cproj", self.tmp / "cproj2"
        proj.mkdir()
        moved.mkdir()
        self.codex_session(sess, proj, last_cwd=moved)        # it last ran in cproj2
        env = {"CODEX_HOME": str(self.home / ".codex")}
        # No --harness: no Claude transcript, a Codex rollout: codex. No
        # prompt: `codex resume ID` through the wrapper's path (none here:
        # `command codex`), in the directory it last ran in, nothing sent.
        r = self.cli("spawn", "--resume", sess, "--json", **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        info = json.loads(r.stdout)
        self.assertEqual(info["harness"], "codex")
        line = self.autostart(info["id"])
        # The model and effort it last ran on (the LAST turn_context), as ⌘Z's
        # build_cmd passes them: never the config default.
        self.assertIn("command codex -m 'gpt-5.5-codex' -c 'model_reasoning_effort=high' resume '%s'; "
                      "command '%s' _exited %s $?" % (sess, self.bin / "agent-spawn", info["id"]), line)
        self.assertNotIn("task brief", line)
        self.assertEqual(info["dir"], os.path.realpath(moved))
        self.assertEqual(self.opt(info["window"], "@agent_kind"), "codex")
        self.assertEqual(self.opt(info["window"], "@agent_spawn_task"), "resumed: Fix the parser")
        self.assertTrue((self.state / info["id"] / "task.md").read_text().startswith("[Codex session %s resumed" % sess))
        m = self.meta(info["id"])
        self.assertEqual((m["resume"], m["child"]["session_id"], m["child"]["harness"], m["child"]["model"]),
                         (sess, sess, "codex", "gpt-5.5-codex"))
        self.assertTrue(m["child"]["transcript"].endswith("-%s.jsonl" % sess))
        r = self.cli("wait", info["id"], "--json", **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        res = json.loads(r.stdout)[0]
        self.assertIn("no turn since it was resumed", res["detail"])
        self.assertEqual(res["reply"], "Parser fixed.")                # the rollout's own last reply
        # A live child already resuming it: never twice.
        r = self.cli("spawn", "--resume", sess, "--harness", "codex", "--", "go on", **env)
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("already running", r.stderr)
        self.tm("kill-window", "-t", info["window"])
        # With a prompt and a model: global flags, then `resume ID`, then the pointer.
        r = self.cli("spawn", "--resume", sess, "--harness", "codex", "--model", "m9", "--json", "--",
                     "now", "add", "docs", **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        info2 = json.loads(r.stdout)
        line = self.autostart(info2["id"])
        self.assertIn("command codex -m 'm9' resume '%s' -- " % sess, line)    # --model wins, no effort
        self.assertNotIn("model_reasoning_effort", line)
        self.assertIn("Your task brief is in", line)
        self.assertNotIn("now add docs", line)
        self.tm("kill-window", "-t", info2["window"])
        # A tab already running it (the codex tracker's record on a live pane).
        xp, _ = self.agent_window(**{"@agent_kind": "codex"})
        pid = self.tm("display-message", "-p", "-t", xp, "#{pane_pid}").stdout.strip()
        rec = self.res / ("codex-%s.json" % pid)
        rec.write_text(json.dumps({"session_id": sess, "env": {"tmux_pane": xp}}))
        r = self.cli("spawn", "--resume", sess, **env)
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("already running in pane %s" % xp, r.stderr)
        rec.unlink()
        # A process started to resume it: `codex [flags] resume ID`, as ps
        # shows the wrapper's exec (node + the npm script, --no-daemon first).
        p = subprocess.Popen(self.codex_argv("node", sess))
        try:
            time.sleep(0.3)
            r = self.cli("spawn", "--resume", sess, **env)
            self.assertEqual(r.returncode, 13, r.stderr)
            self.assertIn("already running in pid %d" % p.pid, r.stderr)
        finally:
            p.kill()
            p.wait()
        # Refusals and usage errors. An id in neither store says so (and
        # where an archived Codex one is), not "no Claude session".
        gone = "019b2c3d-0000-7222-8333-000000000000"
        arch = "019b2c3d-9999-7222-8333-000000000000"
        self.codex_session(arch, proj, archived=True)
        for args, code, word in ((["--resume", gone, "--harness", "codex"], 13, "no Codex session"),
                                 (["--resume", gone], 13, "neither a Claude session (~/.claude/projects) nor a "
                                  "Codex session (~/.codex/sessions) has id " + gone),
                                 (["--resume", arch], 13, "it is archived: %s" % (self.home / ".codex/archived_sessions")),
                                 (["--resume", arch, "--harness", "codex"], 13, "unarchive it first"),
                                 (["--resume", "not-a-uuid-at-all", "--harness", "codex"], 2, "not a Codex session id"),
                                 (["--resume", sess, "--dir", str(proj)], 2, "not session"),
                                 (["--resume", sess, "--harness", "grok"], 13, "Claude and Codex only")):
            r = self.cli("spawn", *args, **env)
            self.assertEqual(r.returncode, code, (args, r.stderr))
            self.assertIn(word, r.stderr)
        shutil.rmtree(moved)
        r = self.cli("spawn", "--resume", sess, **env)
        self.assertEqual(r.returncode, 13, r.stderr)
        self.assertIn("directory %s is gone" % moved, r.stderr)

    def test_resume_never_twice_processes_and_the_lock(self):
        self.assertEqual(AS.resumed_ids(["claude", "--resume", "abc", "-r", "def", "--resume=ghi", "-r=jkl",
                                         "--resume", "--x", "-r"]), ["abc", "def", "ghi", "jkl"])
        self.assertEqual(AS.resumed_ids(["claude", "--resumeabc", "x--resume", "abc", "-rabc"]), [])
        sess = "0e3c1f9a-2222-4222-8333-123456789abc"
        proj = self.tmp / "proj"
        proj.mkdir()
        self.claude_session(sess, proj)
        self.assertEqual(self.cli("_session-live", sess).returncode, 1)
        # A process started to resume it, anywhere (exact words only).
        for argv, live in (([sess + "x"], False), (["--resume", sess + "x"], False), (["--resume", sess], True),
                           (["--resume=" + sess], True), (["-r", sess], True)):
            with self.subTest(argv=argv):
                p = subprocess.Popen(["python3", "-c", "import time; time.sleep(30)", *argv])
                try:
                    time.sleep(0.2)
                    r = self.cli("spawn", "--resume", sess)
                    if live:
                        self.assertEqual(r.returncode, 13, r.stderr)
                        self.assertIn("already running in pid %d" % p.pid, r.stderr)
                        r2 = self.cli("_session-live", sess)
                        self.assertEqual((r2.returncode, r2.stdout.split()[:2]), (0, ["pid", str(p.pid)]))
                    else:
                        self.assertEqual(r.returncode, 0, r.stderr)
                        self.tm("kill-window", "-t", r.stdout.split()[2])
                finally:
                    p.kill()
                    p.wait()
        # Two at once: the lock (held here as a racing spawn would) refuses.
        import fcntl
        with open(self.state / (".resume-%s.lock" % sess), "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.cli("spawn", "--resume", sess)
            self.assertEqual(r.returncode, 13, r.stderr)
            self.assertIn("being resumed right now", r.stderr)
        r = self.cli("spawn", "--resume", sess)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_session_live_shell_and_python_agree(self):
        """closed-tabs.sh's session_live (⌘Z's check, shell) and agent-spawn's
        running_session (`_session-live`) on the same fixtures."""
        closed = SCRIPTS / "executable_closed-tabs.sh"
        sess = "0e3c1f9a-4444-4222-8333-123456789abc"
        ap, aw = self.agent_window(**{"@agent_kind": "claude"})
        pane_pid = self.tm("display-message", "-p", "-t", ap, "#{pane_pid}").stdout.strip()
        dead = subprocess.Popen(["true"])
        dead.wait()
        fake_spawn = self.tmp / "agent-spawn"
        fake_spawn.write_text("import time; time.sleep(30)\n")

        def both():
            py = self.cli("_session-live", sess)
            sh = [subprocess.run([bash, str(closed), "session-live", sess], env=self.env, capture_output=True,
                                 text=True, timeout=20) for bash in ("/bin/bash", "bash")]
            return py, sh

        def record(pid, pane=ap, sid=sess):
            f = self.res / ("claude-%s.json" % pid)
            f.write_text(json.dumps({"session_id": sid, "env": {"tmux_pane": pane}}))
            return f

        cases = [("nothing", None, None, False),
                 ("tracker: its pid on the pane's tty", lambda: record(pane_pid), None, True),
                 ("tracker: another session's record", lambda: record(pane_pid, sid=sess[:-1] + "d"), None, False),
                 ("tracker: a stale record, its pid dead", lambda: record(dead.pid), None, False),
                 ("tracker: a live pid on another tty", lambda: record(os.getpid()), None, False),
                 ("tracker: a pane that is gone", lambda: record(pane_pid, pane="%999"), None, False)]
        for argv, live in (([sess + "x"], False), (["--resume", sess + "x"], False), (["x--resume", sess], False),
                           (["--resume", sess], True), (["--resume=" + sess], True), (["-r", sess], True),
                           (["-r=" + sess], True)):
            cases.append(("argv %s" % " ".join(argv), None, ["python3", "-c", "import time; time.sleep(30)", *argv],
                          live))
        cases.append(("argv of an agent-spawn command line", None,
                      ["python3", str(fake_spawn), "spawn", "--resume", sess], False))
        # Codex: `codex [flags] resume ID` as the wrapper -> node -> native
        # chain shows it, and the look-alikes that are no codex resume.
        for shape, live in self.CODEX_SHAPES:
            cases.append(("codex argv: %s" % shape, None, self.codex_argv(shape, sess), live))
        for name, setup, argv, live in cases:
            with self.subTest(name):
                f = setup() if setup else None
                p = subprocess.Popen(argv) if argv else None
                try:
                    if p:
                        time.sleep(0.3)
                    py, sh = both()
                    self.assertEqual(py.returncode, 0 if live else 1, py.stderr)
                    for r in sh:
                        self.assertEqual(r.returncode, py.returncode, r.stderr)
                        if live:      # the same place: "pane %N…" or "pid N…"
                            self.assertEqual(r.stdout.split()[:2], py.stdout.replace(",", " ").split()[:2])
                finally:
                    if p:
                        p.kill()
                        p.wait()
                    if f:
                        f.unlink()

    # --- the abby-delegate shim ---

    def test_abby_delegate_shim(self):
        (self.fake / "auto").write_text("")
        r = subprocess.run(["bash", str(SHIM), "spawn", "--", "do it"], env=self.env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        first, second = r.stdout.splitlines()
        pane, win, letter = first.split()
        self.assertEqual((pane[0], win[0], letter), ("%", "@", "-"))
        sid = second.split("id: ", 1)[1]
        self.assertEqual(self.opt(win, "@agent_spawn_id"), sid)
        r = subprocess.run(["bash", str(SHIM), "wait", pane, "--timeout", "20"], env=self.env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "state: done\n---\nFake reply for %s\n\n" % sid)
        r = subprocess.run(["bash", str(SHIM), "last", pane], env=self.env, capture_output=True, text=True)
        self.assertEqual(r.stdout.strip(), "Fake reply for %s" % sid)
        r = subprocess.run(["bash", str(SHIM), "list"], env=self.env, capture_output=True, text=True)
        self.assertIn(sid, r.stdout)
        r = subprocess.run(["bash", str(SHIM), "wait", self.ppane], env=self.env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("not an agent-spawn child", r.stderr)


if __name__ == "__main__":
    unittest.main()
