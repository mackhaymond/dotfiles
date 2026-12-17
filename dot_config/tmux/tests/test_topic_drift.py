"""Topic drift retitle + custom-title (/rename) precedence for Claude tabs.

Two layers:
  * DriftAwkTests drive scripts/agent-topic-drift.awk directly with macOS
    /usr/bin/awk (BWK awk) under LC_ALL=C, exactly as the hook and an offline
    replay do.
  * DriftHookTests reuse test_codex_indicator's fake-tmux harness (isolated
    HOME/TMPDIR, no real tmux server, no model call: a fake copilot condenses
    and judges deterministically) to check what extract_summary /
    compose_summary / the condenser paint.
Run with pytest or unittest.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

import test_codex_indicator as ci

AWK_SOURCE = ci.SOURCE.parent / "agent-topic-drift.awk"
AWK = "/usr/bin/awk" if os.path.exists("/usr/bin/awk") else "awk"
TITLE = "Fix websocket reconnect bug"

ON_TOPIC = [
    "the websocket reconnect drops messages whenever the server restarts under load",
    "websocket reconnect should replay the dropped messages after the server restarts",
    "reconnect backoff for the websocket client loses messages during server restarts",
    "add a test that restarts the server and checks websocket messages survive reconnect",
    "the reconnect test still drops two websocket messages on the second server restart",
]
DRIFT = [
    "lowk can you look at the payment invoice generation pdf rendering margins",
    "the invoice pdf export has wrong margins and footers on every printed page",
    "invoice footers overlap the totals table when the pdf has many line items",
]


class DriftAwkTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="topic-drift-awk-")
        self.dir = Path(self.tmp.name)
        self.state = self.dir / "state"
        self.now = 10_000

    def tearDown(self):
        self.tmp.cleanup()

    def feed(self, prompt, title=TITLE, custom="", ai="", no_rename="", now=None, locale="C", **params):
        out = self.dir / "state.new"
        args = [AWK, "-v", "now=%d" % (self.now if now is None else now), "-v", "state_out=%s" % out]
        for k, v in params.items():
            args += ["-v", "%s=%s" % (k, v)]
        args += ["-f", str(AWK_SOURCE), str(self.state) if self.state.exists() else "/dev/null"]
        env = dict(os.environ, DRIFT_PROMPT=prompt, DRIFT_TITLE=title, DRIFT_CUSTOM=custom, DRIFT_AI=ai,
                   DRIFT_NO_RENAME=no_rename, LC_ALL=locale)
        r = subprocess.run(args, env=env, capture_output=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, b"")
        out.replace(self.state)
        return r.stdout.decode().strip()

    def fields(self):
        f = {}
        # Every byte the awk writes must be valid UTF-8 (strict decode).
        for line in self.state.read_bytes().decode("utf-8").splitlines():
            k, _, v = line.partition("\t")
            f.setdefault(k, []).append(v)
        return f

    def get(self, key):
        return self.fields().get(key, [""])[-1]

    def drift_to_retitle(self, **kw):
        """On-topic, then three drifted prompts: the third fires."""
        self.feed(ON_TOPIC[0], **kw)
        self.assertNotIn("RETITLE", self.feed(DRIFT[0], **kw))
        self.assertNotIn("RETITLE", self.feed(DRIFT[1], **kw))
        v = self.feed(DRIFT[2], **kw)
        self.assertIn("RETITLE", v)
        return v

    def test_defaults(self):
        src = AWK_SOURCE.read_text()
        for line in ('if (strikes_needed == "") strikes_needed = 3', 'if (cooldown == "") cooldown = 1200',
                     'if (drift_t == "") drift_t = 0.15', 'if (keep == "") keep = 6',
                     'if (min_turn == "") min_turn = 2', 'if (min_words == "") min_words = 4',
                     'if (max_chars == "") max_chars = 600', 'if (check_every == "") check_every = 4'):
            self.assertIn(line, src)

    def test_short_prompts_are_ignored(self):
        self.feed(ON_TOPIC[0])
        before = self.fields()
        for p in ["yes", "do it", "lgtm", "ok go ahead", "sounds good, thanks!", "yeah lowk just do that"]:
            self.assertTrue(self.feed(p).startswith("skip short"), p)
        after = self.fields()
        self.assertEqual(after["bag"], before["bag"])
        self.assertEqual(after["turns"], before["turns"])
        self.assertEqual(after["strikes"], ["0"])

    def test_on_topic_sequence_never_drifts(self):
        for p in ON_TOPIC * 2:
            self.assertNotIn("RETITLE", self.feed(p, check_every=99), p)
        self.assertEqual(self.get("retitle_raw"), "")
        self.assertEqual(self.get("strikes"), "0")
        self.assertLessEqual(len(self.fields()["bag"]), 6)

    def test_three_drifted_prompts_trigger(self):
        self.drift_to_retitle()
        raw = self.get("retitle_raw")
        self.assertEqual(raw, " | ".join(DRIFT))
        self.assertEqual(self.get("retitle_at"), str(self.now))
        self.assertEqual(self.get("strikes"), "0")
        self.assertNotIn("cand", self.fields())
        # The ring restarted from the drifted prompts: the new topic is now on topic.
        self.assertIn("on", self.feed("invoice pdf margins are still wrong on the footer pages"))
        self.assertEqual(self.get("retitle_raw"), raw)

    def test_pivot_phrase_alone_does_not_trigger(self):
        self.feed(ON_TOPIC[0])
        # A pivot phrase on an ON-topic prompt is no strike at all.
        self.assertTrue(self.feed("different topic but the websocket reconnect drops messages "
                                  "after server restarts").startswith("on"))
        self.assertEqual(self.get("strikes"), "0")
        v = self.feed("Switching gears: the invoice pdf export has wrong margins on printed footers")
        self.assertIn("strikes=2", v)
        self.assertNotIn("RETITLE", v)
        # ...but it is +1, so one more drifted prompt fires.
        self.assertIn("RETITLE", self.feed(DRIFT[2]))

    def test_on_topic_prompt_resets_strikes(self):
        self.feed(ON_TOPIC[0])
        self.feed(DRIFT[0])
        self.feed(DRIFT[1])
        self.assertEqual(self.get("strikes"), "2")
        self.feed(ON_TOPIC[1])
        self.assertEqual(self.get("strikes"), "0")
        self.assertNotIn("cand", self.fields())
        self.assertNotIn("RETITLE", self.feed(DRIFT[2]))

    def test_cooldown_blocks_then_allows(self):
        self.drift_to_retitle()
        first = self.get("retitle_raw")
        third = ["the kubernetes ingress controller rejects grpc traffic over http2 upstreams",
                 "grpc upstream health checks in the kubernetes ingress keep flapping hourly",
                 "kubernetes ingress annotations for grpc timeouts are ignored by nginx",
                 "nginx ingress grpc keepalive settings need tuning for long streams"]
        for p in third[:3]:   # 300 s apart: inside the 1200 s cooldown
            self.now += 300
            self.assertNotIn("RETITLE", self.feed(p))
        self.assertEqual(self.get("retitle_raw"), first)
        self.assertGreaterEqual(int(self.get("strikes")), 3)
        self.now += 400       # 1300 s since the last retitle
        self.assertIn("RETITLE", self.feed(third[3]))
        self.assertIn("kubernetes", self.get("retitle_raw"))
        self.assertEqual(self.get("retitle_at"), str(self.now))

    def test_first_substantive_prompt_never_triggers(self):
        v = self.feed("switching gears, totally unrelated: the invoice pdf export margins are wrong",
                      strikes_needed=1)
        self.assertNotIn("RETITLE", v)
        self.assertEqual(self.get("retitle_raw"), "")
        self.assertEqual(self.get("turns"), "1")

    def test_empty_bag_takes_first_prompt_on_topic(self):
        v = self.feed(DRIFT[0], title="")
        self.assertTrue(v.startswith("on"), v)
        self.assertEqual(self.get("strikes"), "0")

    def test_tag_slash_peer_and_continuation_prompts_skipped(self):
        self.feed(ON_TOPIC[0])
        before = self.state.read_text()
        for p in ["<task-notification><task-id>abc</task-id> the invoice pdf export finished rendering margins</task-notification>",
                  "<command-name>/rename</command-name> invoice pdf export margins footer pages",
                  "/rename invoice pdf export margins footer pages printed",
                  "  /compact invoice pdf export margins footer pages printed",
                  "\n\n\t  <task-notification>invoice pdf export margins footer pages printed</task-notification>",
                  "  /compact invoice pdf export margins footer pages printed",
                  "\r\n[message from @reviewer] invoice pdf export margins footer pages are wrong",
                  "[message from @reviewer] invoice pdf export margins footer pages are wrong",
                  # agent-pause.py's broadcasts (2 of the first 13 live retitles)
                  "[pause key] PAUSE NOW: Mack is shutting the laptop right now. Drop your work "
                  "at a clean point and write down where you are.",
                  "  [pause key] RESUME: Mack is back. Pick up where you paused, using the next "
                  "step you wrote down.",
                  "This session is being continued from a previous conversation that ran out of context. "
                  "The invoice pdf export margins footer pages summary follows"]:
            self.assertEqual(self.feed(p), "skip tag", repr(p))
        self.assertEqual(self.state.read_text(), before)

    def test_machine_made_turns_skipped(self):
        # Not Mack's goal: agent-spawn's task pointer and wakes, a subagent's
        # hand-back, the harness's Stop-hook feedback (2026-12-08: the
        # pointer named nine tabs "Agent spawn").
        self.feed(ON_TOPIC[0])
        before = self.state.read_text()
        for p in ["[task from @w · agent-spawn s-tpr57he3d1] Your task brief is in "
                  "/Users/x/.local/state/agent-spawn/s-tpr57he3d1/task.md: read that whole file first",
                  "[agent-spawn] s-tpr3n6e1fz (claude child %789) 'Invoice pdf margins' finished: read its reply",
                  "Another Claude session sent a message: <agent-message from=\"a47f\"> [Subagent hand-back] "
                  "the invoice pdf export margins footer pages are fixed",
                  "Stop hook feedback: chezmoi-guard: unfinished dotfile work in the invoice pdf export"]:
            self.assertEqual(self.feed(p), "skip tag", repr(p))
        self.assertEqual(self.state.read_text(), before)

    def test_task_carried_through(self):
        # task / task_at are the hook's (task_seen): every later run keeps them.
        self.feed(ON_TOPIC[0])
        with self.state.open("a") as f:
            f.write("task\tport the watcher to rust\ntask_at\t9000\n")
        self.feed(ON_TOPIC[1])
        self.drift_to_retitle(check_every=99)
        self.assertEqual(self.fields()["task"], ["port the watcher to rust"])
        self.assertEqual(self.fields()["task_at"], ["9000"])
        # A later append wins (last line), and is what the next run keeps.
        with self.state.open("a") as f:
            f.write("task\tinvoice margins\ntask_at\t9500\n")
        self.feed("yes")
        self.assertEqual(self.fields()["task"], ["invoice margins"])
        self.assertEqual(self.fields()["task_at"], ["9500"])

    def test_pasted_content_is_cut_before_tokenizing(self):
        self.feed(ON_TOPIC[0])
        paste = "kubernetes ingress grpc nginx upstream keepalive " * 20
        # A paste alone carries no goal.
        self.assertEqual(self.feed('<pasted_content id="1">' + paste + "</pasted_content>"), "skip tag")
        # Unterminated: runs to the end.
        v = self.feed("look at this <pasted_content>" + paste)
        self.assertTrue(v.startswith("skip short"), v)
        # The user's own words around a paste are what counts: on topic here.
        v = self.feed("<pasted_content>" + paste + "</pasted_content> the websocket reconnect still "
                      "drops messages after server restarts <pasted_content>" + paste)
        self.assertTrue(v.startswith("on"), v)
        self.assertNotIn("kubernet", " ".join(self.fields()["bag"]))

    def test_corrupt_state_tolerated(self):
        for junk in [b"garbage\x01\x02\n\n", b"v\t1\nturns\tabc\nstrikes\t-3\nbag\tUPPER Case!\ncand\tno-tab\n",
                     b"", b"\x00\xff\xfe binary"]:
            self.state.write_bytes(junk)
            v = self.feed(ON_TOPIC[0])
            self.assertTrue(v.startswith("on"), (junk, v))
            f = self.fields()
            self.assertEqual(f["v"], ["1"])
            self.assertTrue(f["turns"][0].isdigit())
            self.assertTrue(all(b and b == b.lower() for b in f.get("bag", [])), f)

    def test_title_seeds_bag_on_first_use(self):
        self.feed("yes")
        self.assertEqual(self.fields()["bag"], ["websocket reconnect"])

    def test_rename_reseeds_bag(self):
        self.feed(ON_TOPIC[0])
        self.feed(DRIFT[0])
        v = self.feed("yes", custom="invoice-pdf-margins")
        self.assertTrue(v.startswith("renamed"), v)
        self.assertEqual(self.fields()["bag"], ["invoice pdf margin"])
        self.assertEqual(self.get("seen_custom"), "invoice-pdf-margins")
        self.assertEqual(self.get("strikes"), "0")
        self.assertTrue(self.feed(DRIFT[1], custom="invoice-pdf-margins").startswith("on"))

    def test_regular_check_whatever_the_overlap(self):
        # Every prompt on topic: the judge still sees the label every 4th
        # substantive one, with the latest prompts, newest last.
        for p in ON_TOPIC[:3]:
            self.assertNotIn("RETITLE", self.feed(p))
        self.feed("yes")                       # not substantive: not counted
        bag = self.fields()["bag"]
        self.assertTrue(self.feed(ON_TOPIC[3]).endswith("RETITLE check"))
        self.assertEqual(self.get("retitle_raw"), " | ".join(ON_TOPIC[:4]))
        self.assertEqual(self.get("retitle_at"), str(self.now))
        self.assertEqual(self.get("since"), "")
        self.assertEqual(self.fields()["bag"][:len(bag)], bag)   # the detector goes on as it was
        # A real drift right after one is not held back by it.
        st = self.state.read_text()
        self.feed(DRIFT[0]); self.feed(DRIFT[1])
        self.assertTrue(self.feed(DRIFT[2]).endswith(" RETITLE"))
        self.state.write_text(st)
        # The cooldown holds it, then it comes with the last 6 only.
        for p in (ON_TOPIC * 2)[:5]:
            self.assertNotIn("RETITLE", self.feed(p))
        self.now += 1300
        self.assertIn("RETITLE check", self.feed("the websocket reconnect backoff now caps at thirty seconds"))
        raw = self.get("retitle_raw").split(" | ")
        self.assertEqual(len(raw), 6)
        self.assertEqual(raw[-1], "the websocket reconnect backoff now caps at thirty seconds")

    def test_no_regular_check_over_a_rename(self):
        for p in ON_TOPIC * 2:
            self.assertNotIn("RETITLE", self.feed(p, custom="websocket-reconnect"), p)
        # A title that turns out not to be a rename is forgotten.
        v = self.feed(ON_TOPIC[0], no_rename="1")
        self.assertIn("RETITLE check", v)
        self.assertNotIn("seen_custom", self.fields())
        self.assertNotIn("retitle_custom", self.fields())

    def test_retitle_records_custom_in_force(self):
        c = "websocket-reconnect"
        self.drift_to_retitle(custom=c)
        self.assertEqual(self.get("retitle_custom"), c)
        # The custom-title line fell out of the hook's tail (DRIFT_CUSTOM empty):
        # the one last seen is still the one in force.
        self.state.unlink()
        self.feed(ON_TOPIC[0], custom=c)
        self.feed(DRIFT[0])
        self.feed(DRIFT[1])
        self.assertIn("RETITLE", self.feed(DRIFT[2]))
        self.assertEqual(self.get("retitle_custom"), c)

    def test_seen_ai_kept(self):
        self.feed("yes", ai="Websocket reconnect fix")
        self.assertEqual(self.get("seen_ai"), "Websocket reconnect fix")
        self.feed("yes", ai="")
        self.assertEqual(self.get("seen_ai"), "Websocket reconnect fix")
        self.feed("yes", ai="Newer\ttitle")
        self.assertEqual(self.get("seen_ai"), "Newer title")

    def test_retitle_prev_carried_and_cleared(self):
        self.drift_to_retitle()
        with self.state.open("a") as f:
            f.write("retitle_prev\tWebsocket reconnect\n")   # what the hook appends
        self.feed(ON_TOPIC[0])
        self.assertEqual(self.get("retitle_prev"), "Websocket reconnect")
        self.now += 5000
        for p in ["kubernetes ingress controller rejects grpc traffic over http2 upstreams",
                  "grpc upstream health checks in the kubernetes ingress keep flapping hourly",
                  "kubernetes ingress annotations for grpc timeouts are ignored by nginx"]:
            if "RETITLE" in self.feed(p):
                break
        else:
            self.fail("no retitle")
        self.assertNotIn("retitle_prev", self.fields())

    # Multibyte characters straddling the byte cuts: 200 (candidate text), 300
    # (retitle_raw) and 600 (the tokenized head). Before the fix, macOS awk
    # exited 2 on such a cut and the prompt was silently dropped; a cut left
    # in retitle_raw broke sanitize_summary's tr ("Illegal byte sequence").
    # No spaces near the cut, so there is no word boundary to back off to.
    CHARS = ("\U0001F680", "—", "é")

    def test_utf8_straddling_200(self):
        for ch in self.CHARS:
            for offset in (197, 198, 199):
                with self.subTest(ch=ch, offset=offset):
                    self.state.unlink(missing_ok=True)
                    self.feed(ON_TOPIC[0])
                    self.assertIn("drift", self.feed(
                        "x" * offset + ch * 3 + " invoice pdf export margins footer pages printed"))
                    text = self.fields()["cand"][0].split("\t", 1)[1]    # strict UTF-8 decode
                    self.assertLessEqual(len(text.encode()), 200)
                    self.assertGreaterEqual(len(text.encode()), 196)     # a byte cut, not a back-off

    def test_utf8_straddling_cuts(self):
        for ch in self.CHARS:
            for l1 in range(110, 114):   # every alignment of a 2/3/4-byte char against the cuts
                with self.subTest(ch=ch, l1=l1):
                    self.state.unlink(missing_ok=True)
                    self.feed(ON_TOPIC[0])
                    p1 = (DRIFT[0] + " " + "q" * 300)[:l1]
                    p2 = ch * 120 + " invoice pdf export margins footer pages printed"
                    self.feed(p1)
                    self.feed(p2)
                    self.assertIn("RETITLE", self.feed(DRIFT[2]))
                    raw = self.get("retitle_raw")                        # strict UTF-8 decode
                    self.assertTrue(raw.startswith(p1 + " | " + ch))
                    self.assertLessEqual(len(raw.encode()), 620)
                    self.assertGreaterEqual(len(raw.encode()), 297)

    def test_utf8_straddling_600(self):
        for ch in self.CHARS:
            for offset in (597, 598, 599):
                with self.subTest(ch=ch, offset=offset):
                    self.state.unlink(missing_ok=True)
                    self.feed(ON_TOPIC[0])
                    v = self.feed("websocket reconnect messages server " + "x" * (offset - 36) + ch * 200)
                    self.assertTrue(v.startswith("on"), v)
                    self.assertEqual(self.get("turns"), "2")

    def test_paste_beyond_max_chars_does_not_count(self):
        self.feed(ON_TOPIC[0])
        log = "websocket reconnect server restart messages " * 14   # > max_chars (600)
        paste = log + " ".join("kubernetes%d ingress%d grpc%d" % (i, i, i) for i in range(400))
        self.assertTrue(self.feed(paste).startswith("on"))
        self.assertTrue(all(len(b) < 600 for b in self.fields()["bag"]))

    def test_tunables_override(self):
        self.feed(ON_TOPIC[0])
        self.assertIn("RETITLE", self.feed(DRIFT[0], strikes_needed=1))

    def test_hostile_text_stays_one_line(self):
        self.feed(ON_TOPIC[0])
        self.feed("invoice\tpdf\rexport \x1b[31m margins \\n footer\x07 pages printed wrong")
        self.feed("invoice pdf export margins footer pages printed wrong again today")
        for line in self.state.read_text().split("\n")[:-1]:
            self.assertEqual(line.count("\t"), 2 if line.startswith("cand\t") else 1, line)
            self.assertFalse(any(ord(c) < 32 and c != "\t" for c in line), line)


FAKE_COPILOT = r'''#!/usr/bin/env python3
import os,re,sys,time
from pathlib import Path
r=Path(os.environ['FAKE_CONDENSER'])
# The prompt arrives on stdin (the condenser pipes it to ai-exec, whose
# stub in test_codex_indicator hands it to this copilot); -p as a fallback.
p=sys.argv[sys.argv.index('-p')+1] if '-p' in sys.argv else sys.stdin.read()
def first(t,n): return ' '.join(re.findall(r'[A-Za-z0-9]+',t)[:n])
m=re.search(r'at most (\d+) characters',p)
if 'Current tab label: ' in p:
    kind='judge'
    prev=p.split('Current tab label: ',1)[1].split('\n',1)[0]
    msgs=p.split("The user's latest messages: ",1)[1].split('\n',1)[0]
    entry='JUDGE '+prev+' | '+msgs
    mode=(r/'judge').read_text().strip() if (r/'judge').exists() else 'same'
    ans={'same':prev,'same-lower':prev.lower()+'.','bad':'I think this is still the same work.'}.get(mode,'N '+first(msgs,2))
elif 'The user named this coding session: ' in p:
    kind='custom'
    name=p.split('The user named this coding session: ',1)[1].split('\n',1)[0]
    entry='CUSTOM '+name
    ans='I cannot shorten that.' if (r/'customfail').exists() else 'R '+first(name,2)
elif 'describes the job it is working on as: ' in p:
    kind='task'
    job=p.split('describes the job it is working on as: ',1)[1].split('\n',1)[0]
    entry='TASK '+job
    ans=(r/'taskanswer').read_text().strip() if (r/'taskanswer').exists() else 'T '+first(job,2)
else:
    kind='plain'
    entry=p.rsplit('Title: ',1)[1]
    ans='I cannot label that.' if (r/'plainfail').exists() else 'C '+first(entry,2)
    if (r/'plainanswer').exists(): ans=(r/'plainanswer').read_text().strip()
with (r/'budgets').open('a') as f: f.write(kind+' '+(m.group(1) if m else '-')+'\n')
with (r/'calls').open('a') as f: f.write(entry+'\n')
while (r/'block').exists(): time.sleep(.02)
print(ans)
'''


class DriftHookTests(ci.IndicatorIntegrationTests):
    SID = "c39610c8-da42-4152-8abd-8e50f3a23b27"

    def setUp(self):
        super().setUp()
        shutil.copyfile(AWK_SOURCE, self.root / "agent-topic-drift.awk")
        (self.bin / "copilot").write_text(FAKE_COPILOT)
        self.tp = self.root / "t.jsonl"
        self.tp.write_text("")
        self.drift_dir = self.root / ".cache/agent-tab/drift"
        self.env.pop("AGENT_TAB_GROUND", None)   # this fake's answers come from its input

    def lines(self, *objs):
        with self.tp.open("a") as f:
            for o in objs:
                f.write(json.dumps(o, separators=(",", ":")) + "\n")

    def ai(self, t):
        self.lines({"type": "ai-title", "aiTitle": t, "sessionId": self.SID})

    def custom(self, t):
        self.lines({"type": "custom-title", "customTitle": t, "sessionId": self.SID})

    def rename(self, t):
        """Mack's /rename, as Claude Code logs it: the title lines, then the
        local command and its output (captured 2026-12)."""
        self.custom(t)
        for c in ("<command-name>/rename</command-name>\n            <command-message>rename</command-message>"
                  "\n            <command-args></command-args>",
                  "<local-command-stdout>Session renamed to: " + t + "</local-command-stdout>"):
            self.lines({"type": "system", "subtype": "local_command", "content": c, "level": "info"})

    def pad(self, kb=80):
        """Push earlier title lines out of the hook's 64KB tail."""
        for _ in range(kb):
            self.lines({"type": "user", "message": {"content": "x" * 1000}})

    def claude(self, mode, **payload):
        payload.setdefault("transcript_path", str(self.tp))
        return self.hook(mode, sid=self.SID, agent="claude", **payload)

    def drift_state(self, **kv):
        self.drift_dir.mkdir(parents=True, exist_ok=True)
        body = "v\t1\nturns\t3\nstrikes\t0\nretitle_at\t1\n" + "".join("%s\t%s\n" % i for i in kv.items())
        (self.drift_dir / self.SID).write_text(body)

    def state_fields(self):
        f = {}
        for line in (self.drift_dir / self.SID).read_text().splitlines():
            k, _, v = line.partition("\t")
            f[k] = v
        return f

    def calls(self):
        p = self.cond / "calls"
        return p.read_text().splitlines() if p.exists() else []

    def judge(self, mode):
        (self.cond / "judge").write_text(mode)

    # --- custom-title (/rename) ---------------------------------------------

    def test_custom_title_beats_ai_title_and_fits_without_a_call(self):
        self.drift_state()
        self.ai("Claude app window space detection")
        self.rename("drift-detector-hook")
        self.ai("Claude app window space detection")  # re-appended later: still loses
        w = self.claude("done", last_assistant_message="ok")
        self.assertEqual(w["@agent_summary"], "project/drift detector hook")
        self.assertEqual(w["@agent_summary_cond"], "1")
        time.sleep(.3)
        self.assertEqual(self.calls(), [])

    def test_custom_title_display_rules(self):
        # Budget 20: what doesn't fit shows trimmed to 20 at once (never ending
        # on a word that leads nowhere), then the condenser's shortening.
        self.drift_state()
        self.rename("a-very-long-generated-session-name-here")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/a very long")
        self.assertEqual(self.summary_after("project/R a very"), "project/R a very")
        # Has spaces: words as typed, dash and all (40 chars).
        self.rename("Hand typed name with-dash and more words")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/Hand typed name")
        self.assertEqual(self.summary_after("project/R Hand typed"), "project/R Hand typed")
        self.rename("snake_case_name")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/snake case name")

    # --- title budget -------------------------------------------------------

    def set_width(self, value):
        state = json.loads(self.state.read_text())
        state["windows"][""] = {} if value is None else {"@sidebar_width": value}
        self.state.write_text(json.dumps(state))

    def budget(self, width, override=None):
        self.set_width(width)
        env = dict(self.env, TMUX="/fake/owned,12,0", TMUX_PANE="%42")
        env.pop("AGENT_TAB_TITLE_BUDGET", None)
        if override is not None:
            env["AGENT_TAB_TITLE_BUDGET"] = override
        r = subprocess.run(["bash", str(self.script), "title-budget", "claude"], text=True,
                           capture_output=True, env=env, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def test_title_budget_is_flat(self):
        # A flat 20, whatever the sidebar's width.
        for width in ("45", "30", "-45", "999", "", "abc", None):
            self.assertEqual(self.budget(width), "20", width)
        self.assertEqual(self.budget("45", override="18"), "18")
        self.assertEqual(self.budget("45", override="007"), "7")
        for bad in ("nope", "0", "-3", "4.5", ""):
            self.assertEqual(self.budget("45", override=bad), "20", bad)

    def cache_rows(self):
        p = self.root / ".cache/agent-tab/titles.tsv"
        return [l.split("\t") for l in p.read_text().splitlines()] if p.exists() else []

    def wait_rows(self, n=1):
        deadline = time.monotonic() + 10
        while len(self.cache_rows()) < n and time.monotonic() < deadline:
            time.sleep(.02)
        return self.cache_rows()

    def budgets(self):
        p = self.cond / "budgets"
        return p.read_text().split("\n")[:-1] if p.exists() else []

    def test_rename_that_fits_is_verbatim_without_a_call(self):
        self.drift_state()
        self.rename("drift-detector-hooks")   # 20 chars: just fits
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/drift detector hooks")
        rows = self.wait_rows()
        self.assertEqual([r[1] for r in rows], ["drift detector hooks"])
        self.assertEqual([r[3] for r in rows], ["b20"])   # made for this budget
        time.sleep(.2)
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.window()["@agent_summary"], "project/drift detector hooks")
        self.assertEqual(self.window()["@agent_summary_cond"], "1")

    def test_rename_too_long_is_condensed_to_budget(self):
        self.drift_state()
        self.rename("topic-drift-detector-hook-for-tab-titles")
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/topic drift detector")   # trimmed to 20 at once
        self.assertEqual(self.summary_after("project/R topic drift"), "project/R topic drift")
        self.assertEqual(self.calls(), ["CUSTOM topic drift detector hook for tab titles"])
        self.assertEqual(self.budgets(), ["custom 20"])
        self.assertEqual(self.window()["@agent_summary_cond"], "1")
        # Cached under its own key: the next event shows it with no call.
        self.set_label("project/something else")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/R topic drift")
        time.sleep(.2)
        self.assertEqual(len(self.calls()), 1)

    def test_stale_rename_worker_never_repaints_a_newer_rename(self):
        # Review repro (round 5): a long rename's worker is still waiting on
        # copilot when the user renames again to something short.
        self.drift_state()
        (self.cond / "block").touch()
        self.rename("topic-drift-detector-hook-for-tabs")   # 34 chars, too long: a model call (held)
        self.claude("done")
        self.wait_for("calls")
        self.rename("short-name")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/short name")
        self.wait_rows(1)                                   # its worker: fits, cached verbatim
        time.sleep(.3)
        self.assertEqual(self.window()["@agent_summary"], "project/short name")
        (self.cond / "block").unlink()                      # the old worker answers now
        rows = self.wait_rows(2)
        self.assertIn("R topic drift", [r[1] for r in rows])  # cached, for if it comes back
        time.sleep(.3)
        self.assertEqual(self.window()["@agent_summary"], "project/short name")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/short name")

    def test_stale_plain_worker_never_repaints_a_newer_title(self):
        self.drift_state()
        (self.cond / "block").touch()
        self.claude("running", prompt="investigate the flaky websocket reconnect test on ci")
        self.wait_for("calls")                              # the prompt's condense, held
        self.rename("ci-flake")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/ci flake")
        self.wait_rows(1)
        (self.cond / "block").unlink()
        self.wait_rows(2)
        time.sleep(.3)
        self.assertEqual(self.window()["@agent_summary"], "project/ci flake")

    def test_summary_key_follows_the_label(self):
        self.ai("Fix websocket reconnect bug")
        self.claude("done")
        self.summary_after("project/C Fix websocket")
        key = self.window().get("@agent_summary_key")
        self.assertTrue(key and len(key) == 16, key)
        # A cache hit re-asserts it; the New Session placeholder drops it.
        self.claude("done")
        self.assertEqual(self.window()["@agent_summary_key"], key)
        self.tp.write_text("")
        self.assertNotIn("@agent_summary_key", self.claude("idle", source="clear"))

    def test_rename_condense_failure_keeps_trimmed_title(self):
        (self.cond / "customfail").touch()
        self.drift_state()
        self.rename("topic-drift-detector-hook-for-tabs")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/topic drift detector")
        self.assertEqual(self.wait_rows()[-1][1], "")   # a negative row
        self.assertEqual(self.window()["@agent_summary"], "project/topic drift detector")
        # Backed off: the next event makes no new call.
        self.claude("done")
        time.sleep(.3)
        self.assertEqual(len(self.calls()), 1)
        self.assertEqual(self.window()["@agent_summary"], "project/topic drift detector")

    def test_plain_condense_uses_budget(self):
        # 7 words: cut to TITLE_WORDS (4), then to 20 characters on a word break.
        (self.cond / "plainanswer").write_text("Websocket reconnect bug client retry loop fix\n")
        self.ai("Fix websocket reconnect bug in the client retry loop")
        self.claude("done")
        self.assertEqual(self.summary_after("project/Websocket reconnect"),
                         "project/Websocket reconnect")
        self.assertEqual(self.budgets(), ["plain 20"])
        # The judge's new labels are held to it too.
        self.drift_state(retitle_raw="port the watcher to rust", retitle_prev="Space detection")
        self.judge("new")
        self.claude("done")
        self.assertEqual(self.summary_after("project/N port the"), "project/N port the")
        self.assertEqual(self.budgets(), ["plain 20", "judge 20"])

    def test_budget_env_override_reaches_the_worker(self):
        self.env["AGENT_TAB_TITLE_BUDGET"] = "12"
        (self.cond / "plainanswer").write_text("Websocket reconnect backoff fix\n")
        self.ai("Fix websocket reconnect bug")
        self.claude("done")
        self.assertEqual(self.summary_after("project/Websocket"), "project/Websocket")
        self.assertEqual(self.budgets(), ["plain 12"])

    def test_rows_of_another_budget_are_condensed_again(self):
        # A label is reused only under the budget it was made for: rows from
        # before the budget column (the old 24) are condensed once more, and
        # left in the file; a row for this budget is a hit with no call.
        raw = "Fix websocket reconnect bug"
        key = hashlib.sha256(raw.encode()).hexdigest()[:16]
        cache = self.root / ".cache/agent-tab/titles.tsv"
        cache.parent.mkdir(parents=True, exist_ok=True)
        cache.write_text(f"{key}\tOld websocket\t1\n{key}\tTwelve one\t2\tb12\n")
        self.ai(raw)
        self.claude("done")
        self.assertEqual(self.summary_after("project/C Fix websocket"), "project/C Fix websocket")
        self.assertEqual(self.calls(), ["Fix websocket reconnect bug"])
        rows = self.cache_rows()
        self.assertEqual(rows[:2], [[key, "Old websocket", "1"], [key, "Twelve one", "2", "b12"]])
        self.assertEqual([rows[-1][0], rows[-1][1], rows[-1][3]], [key, "C Fix websocket", "b20"])
        self.set_label("project/something else")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/C Fix websocket")
        time.sleep(.2)
        self.assertEqual(len(self.calls()), 1)

    def test_latest_custom_title_wins(self):
        self.drift_state()
        self.rename("first-name")
        self.rename("second-name")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/second name")

    def test_custom_title_untrusted_without_state(self):
        # SessionStart before any prompt: a custom-title can't be classified yet.
        self.ai("Claude app window space detection")
        self.rename("drift-detector-hook")
        self.claude("done")
        self.assertEqual(self.summary_after("project/C Claude app"), "project/C Claude app")

    def test_ai_title_still_used_without_custom(self):
        self.ai("Claude app window space detection")
        self.claude("done")
        self.assertEqual(self.summary_after("project/C Claude app"), "project/C Claude app")

    def test_tasks_launcher_slug_is_not_a_rename(self):
        # CuaNotch Tasks: launcher slug as custom-title at line 2, no ai-title.
        self.lines({"type": "permission-mode", "permissionMode": "default"})
        self.custom("check-five-variable-solu")
        w = self.claude("idle", source="startup")
        self.assertEqual(w["@agent_summary"], "project/New Session")
        self.claude("running", prompt="check the five variable solutions in the algebra worksheet")
        self.assertEqual(self.summary_after("project/C check the"), "project/C check the")
        self.assertEqual(self.state_fields()["rename_for"], "check-five-variable-solu")
        self.assertNotIn("rename_user", self.state_fields())
        self.assertEqual(self.claude("done")["@agent_summary"], "project/C check the")
        # A real /rename later is the user's.
        self.rename("algebra-worksheet")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/algebra worksheet")

    def set_label(self, label, cond="1"):
        state = json.loads(self.state.read_text())
        state["windows"]["@7"].update({"@agent_summary": label, "@agent_summary_cond": cond})
        self.state.write_text(json.dumps(state))

    def test_title_lines_outside_tail_fall_back_to_state(self):
        self.drift_state(seen_custom="drift-detector-hook")
        self.rename("drift-detector-hook")
        self.pad()
        self.assertEqual(self.claude("done")["@agent_summary"], "project/drift detector hook")
        # seen_ai: written by the running hook, read when the tail has no ai-title.
        (self.drift_dir / self.SID).unlink()
        self.tp.write_text("")
        self.ai("Claude app window space detection")
        self.claude("running", prompt="yes")
        self.assertEqual(self.state_fields()["seen_ai"], "Claude app window space detection")
        self.assertEqual(self.summary_after("project/C Claude app"), "project/C Claude app")
        self.pad()
        self.set_label("project/something else")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/C Claude app")   # cache hit

    # --- retitle ------------------------------------------------------------

    def test_retitle_without_prev_uses_plain_condense(self):
        self.ai("Claude app window space detection")
        self.rename("drift-detector-hook")
        self.drift_state(retitle_raw="port the watcher to rust", retitle_custom="drift-detector-hook",
                         seen_custom="drift-detector-hook")
        self.claude("done")
        self.assertEqual(self.summary_after("project/C port the"), "project/C port the")
        self.assertIn("port the watcher to rust", self.calls())

    def test_retitle_judge_keeps_label(self):
        self.ai("Claude app window space detection")
        self.drift_state(retitle_raw="port the watcher to rust", retitle_prev="Space detection")
        self.judge("same")
        w = self.claude("done")
        self.assertNotIn("port the watcher", w.get("@agent_summary", ""))   # never painted raw
        self.wait_for("calls")
        time.sleep(.3)
        self.assertEqual(self.calls(), ["JUDGE Space detection | port the watcher to rust"])
        self.assertEqual(self.summary_after("project/Space detection"), "project/Space detection")
        self.assertEqual(self.window()["@agent_summary_cond"], "1")
        # Cached under the composed input: later events make no new call.
        self.assertEqual(self.claude("idle", source="resume")["@agent_summary"], "project/Space detection")
        self.assertEqual(len(self.calls()), 1)

    def test_retitle_judge_names_new_task(self):
        self.drift_state(retitle_raw="port the watcher to rust", retitle_prev="Space detection")
        self.judge("new")
        self.claude("done")
        self.assertEqual(self.summary_after("project/N port the"), "project/N port the")

    def test_retitle_judge_keeps_label_valid_short_would_refuse(self):
        # A stored prev is always a CONDENSED label (raw stand-ins are never
        # recorded, see test_raw_label_gets_plain_condense), but a condensed
        # label can still fail valid_short: a 5-word /rename display.
        prev = "port tabs to rust now"[:20]   # 5 words, 20 chars
        self.drift_state(retitle_raw="also bump the tokio version in the watcher crate", retitle_prev=prev)
        self.judge("same-lower")   # case and a trailing period differ
        self.claude("done")
        self.assertEqual(self.summary_after("project/" + prev), "project/" + prev)

    def test_judge_cannot_keep_a_label_over_the_budget(self):
        # One from the old 32-character budget is shortened, never kept whole.
        prev = "vlt School-Sync Granola Email"
        self.drift_state(retitle_raw="the spark email draft loses its line breaks", retitle_prev=prev)
        self.judge("same")
        self.claude("done")
        self.assertEqual(self.summary_after("project/vlt School-Sync"), "project/vlt School-Sync")

    def test_judge_sees_every_prompt_not_the_first_200_characters(self):
        raw = " | ".join(DRIFT + ON_TOPIC[:2])
        self.assertGreater(len(raw), 350)
        self.drift_state(retitle_raw=raw, retitle_prev="Space detection")
        self.claude("done")
        self.wait_for("calls")
        self.assertEqual(self.calls(), ["JUDGE Space detection | " + raw])

    def test_first_option_that_fits_whole_is_taken(self):
        (self.cond / "plainanswer").write_text(
            "Websocket reconnect retry loop\n2. Kubernetes drops\n- Websocket reconnect\nReconnect bug\n")
        self.ai("Fix websocket reconnect bug in the client retry loop")
        self.claude("done")
        self.assertEqual(self.summary_after("project/Websocket reconnect"), "project/Websocket reconnect")
        self.assertEqual(self.wait_rows()[-1][1], "Websocket reconnect")

    def test_title_claude_code_wrote_itself_is_not_a_rename(self):
        # Live, 2026-12-16 (@l): resumed from sleep, Claude Code wrote Remote
        # Control's session title, made from one aside, as a custom-title. It
        # outranked the task, the retitle and the ai-title.
        self.ai("vlt and school-sync interactions")
        self.claude("running", prompt="yes")
        self.heartbeat('agent-time start "School-sync emails"')
        self.assertEqual(self.summary_after("project/School-sync emails"), "project/School-sync emails")
        self.custom("Costs on top of my $5")
        self.assertEqual(self.claude("idle", source="resume")["@agent_summary"], "project/School-sync emails")
        self.claude("running", prompt="yes")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/School-sync emails")
        f = self.state_fields()
        self.assertEqual(f["rename_for"], "Costs on top of my $5")
        self.assertNotIn("seen_custom", f)
        # Nor does one take the place of a name Mack did give.
        self.rename("grade-alerts")
        self.claude("running", prompt="yes")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/grade alerts")
        self.custom("Costs on top of my $5")
        self.claude("running", prompt="yes")
        self.pad()
        self.assertEqual(self.claude("done")["@agent_summary"], "project/grade alerts")
        self.assertEqual(self.state_fields()["seen_custom"], "grade-alerts")
        # Text that only quotes the record is none.
        self.lines({"type": "user", "message": {"content": "<local-command-stdout>Session renamed to: x</local-command-stdout>"}})
        self.custom("Another title")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/grade alerts")

    def test_rename_to_the_title_claude_code_had_made(self):
        # The memo says that title is no rename; then Mack types it himself.
        self.ai("vlt and school-sync interactions")
        self.claude("running", prompt="yes")
        self.custom("grade-alerts")
        self.claude("running", prompt="yes")
        self.assertNotIn("rename_user", self.state_fields())
        self.rename("grade-alerts")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/grade alerts")
        self.claude("running", prompt="yes")
        self.pad()
        self.assertEqual(self.claude("done")["@agent_summary"], "project/grade alerts")

    def test_no_regular_check_of_a_raw_label(self):
        # The condenser is down: the tab shows raw words. A check would put the
        # latest prompts in their place.
        self.ai("Fix websocket reconnect bug")
        self.drift_state(since="3", recent=ON_TOPIC[0])
        self.set_label("project/Fix websocket", cond="")
        self.claude("running", prompt=ON_TOPIC[1])
        f = self.state_fields()
        self.assertNotIn("retitle_raw", f)
        self.assertEqual((f["since"], f["turns"]), ("4", "4"))
        self.set_label("project/Websocket reconnect")
        self.claude("running", prompt=ON_TOPIC[2])
        f = self.state_fields()
        self.assertIn(ON_TOPIC[2][:40], f["retitle_raw"])
        # (The stub's answer to the first title may have landed over it.)
        self.assertIn(f["retitle_prev"], ("Websocket reconnect", "C Fix websocket"))

    def test_retitle_judge_garbage_keeps_old_label(self):
        self.set_label("project/Space detection")
        self.drift_state(retitle_raw="port the watcher to rust", retitle_prev="Space detection")
        self.judge("bad")
        self.claude("done")
        self.wait_for("calls")
        time.sleep(.5)
        self.assertEqual(self.window()["@agent_summary"], "project/Space detection")

    def test_rename_after_retitle_beats_retitle(self):
        self.drift_state(retitle_raw="port the watcher to rust", retitle_custom="drift-detector-hook",
                         retitle_prev="Space detection")
        self.rename("drift-detector-hook")
        self.rename("rust-watcher-port")
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/rust watcher port")
        self.assertEqual(w["@agent_summary_cond"], "1")
        # A rename with no custom at retitle time wins too.
        self.drift_state(retitle_raw="port the watcher to rust")
        self.assertEqual(self.claude("idle", source="resume")["@agent_summary"], "project/rust watcher port")

    def test_running_hook_drift_end_to_end(self):
        self.ai("Fix websocket reconnect bug")
        self.claude("running", prompt=ON_TOPIC[0])
        self.assertEqual(self.summary_after("project/C Fix websocket"), "project/C Fix websocket")
        self.assertIn("bag\twebsocket reconnect", (self.drift_dir / self.SID).read_text())
        (self.cond / "block").touch()
        self.judge("new")
        for p in DRIFT:
            self.claude("running", prompt=p)
        f = self.state_fields()
        self.assertTrue(f["retitle_raw"].startswith(DRIFT[0]))
        self.assertEqual(f["retitle_prev"], "C Fix websocket")
        deadline = time.monotonic() + 5
        while not any(c.startswith("JUDGE") for c in self.calls()) and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertTrue(any(c.startswith("JUDGE C Fix websocket | lowk can") for c in self.calls()), self.calls())
        # The old label stays up while the judge is out: no raw flash.
        self.assertEqual(self.window()["@agent_summary"], "project/C Fix websocket")
        self.assertEqual(self.window()["@agent_summary_cond"], "1")
        (self.cond / "block").unlink()
        self.assertEqual(self.summary_after("project/N lowk can"), "project/N lowk can")
        n = len(self.calls())
        self.assertEqual(self.claude("done")["@agent_summary"], "project/N lowk can")
        self.assertEqual(self.claude("idle", source="resume")["@agent_summary"], "project/N lowk can")
        self.assertEqual(len(self.calls()), n)

    def test_raw_label_gets_plain_condense(self):
        # The condenser is failing, so the tab shows a RAW stand-in
        # (@agent_summary_cond unset). A retitle must not hand that to the
        # judge's "keep it if it's the same work": no retitle_prev, plain prompt.
        (self.cond / "plainfail").touch()
        self.ai("Fix websocket reconnect bug")
        self.claude("running", prompt=ON_TOPIC[0])
        self.wait_for("calls")
        time.sleep(.3)
        self.assertNotEqual(self.window().get("@agent_summary_cond"), "1")
        for p in DRIFT:
            self.claude("running", prompt=p)
        f = self.state_fields()
        self.assertIn("retitle_raw", f)
        self.assertNotIn("retitle_prev", f)
        deadline = time.monotonic() + 20   # detached condenser; generous under a loaded machine
        while not any(c.startswith("lowk can") for c in self.calls()) and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertTrue(any(c.startswith("lowk can") for c in self.calls()), self.calls())
        self.assertFalse([c for c in self.calls() if c.startswith("JUDGE")])

    def test_retitle_prev_stored_sanitized(self):
        self.ai("Fix websocket reconnect bug")
        self.claude("running", prompt=ON_TOPIC[0])
        self.summary_after("project/C Fix websocket")
        self.claude("running", prompt=DRIFT[0])
        self.claude("running", prompt=DRIFT[1])
        self.set_label('project/Space "det"ection #1')   # each hook repaints; set just before the trigger
        self.claude("running", prompt=DRIFT[2])
        self.assertEqual(self.state_fields()["retitle_prev"], "Space detection 1")

    def test_tasks_slug_out_of_tail_at_first_running(self):
        # Long-lived Tasks session (live at ship time): the slug is outside the
        # 64KB tail when the drift state is first created, and re-appended later.
        self.custom("check-five-variable-solu")
        self.ai("Claude app window space detection")
        self.pad()
        self.claude("running", prompt="check the five variable solutions in the algebra worksheet")
        self.custom("check-five-variable-solu")   # Claude re-appends it
        self.claude("running", prompt="yes")
        self.assertEqual(self.state_fields()["rename_for"], "check-five-variable-solu")
        self.assertNotIn("rename_user", self.state_fields())
        w = self.claude("done")
        self.assertNotEqual(w.get("@agent_summary"), "project/check five variable",
                            "launcher slug shown as a rename")

    def test_hook_survives_utf8_straddling_prompt(self):
        self.ai("Fix websocket reconnect bug")
        self.claude("running", prompt=ON_TOPIC[0])
        for ch in ("\U0001F680", "—"):
            for offset in (598, 599):
                before = int(self.state_fields()["turns"])
                self.claude("running", prompt="websocket reconnect messages " + "x" * (offset - 29) + ch * 300)
                self.assertEqual(int(self.state_fields()["turns"]), before + 1, (ch, offset))

    def test_rename_reseeds_detector(self):
        self.ai("Fix websocket reconnect bug")
        self.claude("running", prompt=ON_TOPIC[0])
        self.rename("invoice-pdf-margins")
        self.claude("running", prompt="yes")
        st = (self.drift_dir / self.SID).read_text()
        self.assertIn("bag\tinvoice pdf margin\n", st)
        self.assertIn("seen_custom\tinvoice-pdf-margins\n", st)

    def test_bad_session_id_writes_no_state(self):
        self.hook("running", sid="../../etc/x", agent="claude", prompt=ON_TOPIC[0],
                  transcript_path=str(self.tp))
        self.assertFalse(self.drift_dir.exists() and any(self.drift_dir.iterdir()))

    def test_missing_detector_is_harmless(self):
        (self.root / "agent-topic-drift.awk").unlink()
        w = self.claude("running", prompt=ON_TOPIC[0])
        self.assertEqual(w["@agent_state"], "running")
        self.assertFalse(self.drift_dir.exists() and any(self.drift_dir.iterdir()))

    # --- task titles: the agent's own words for its job ---------------------

    def heartbeat(self, command=None, tool="Bash", agent_id=None, tool_input=None, _env=None, **extra):
        payload = {"transcript_path": str(self.tp)}
        if agent_id:
            payload["agent_id"] = agent_id
        payload.update(hook_event_name="PostToolUse", tool_name=tool,
                       tool_input=tool_input if tool_input is not None else {"command": command},
                       tool_response=extra.pop("tool_response", {"stdout": "x" * 20000}), **extra)
        return self.hook("heartbeat", sid=self.SID, agent="claude", _env=_env, **payload)

    def test_stated_task_beats_ai_title_verbatim_when_it_fits(self):
        self.ai("Agent-spawn task brief s-tpr3n6e1fz")
        self.drift_state(task="Websocket reconnect", task_at="5")
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/Websocket reconnect")   # 19 chars: stands in
        rows = self.wait_rows()
        self.assertEqual([r[1] for r in rows], ["Websocket reconnect"])         # cached as written
        time.sleep(.2)
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.window()["@agent_summary_cond"], "1")

    def test_long_stated_task_is_condensed_without_a_flash(self):
        self.set_label("project/Old label")
        self.drift_state(task="title generation rework (child) + settle-recommendation rule draft", task_at="5")
        (self.cond / "block").touch()
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/Old label")   # a condensed label stays up
        self.wait_for("calls")
        (self.cond / "block").unlink()
        self.assertEqual(self.summary_after("project/T title generation"), "project/T title generation")
        self.assertEqual(self.calls(), ["TASK title generation rework (child) + settle-recommendation rule draft"])
        self.assertEqual(self.budgets(), ["task 20"])
        # Cached: the next title event repaints it with no call.
        self.set_label("project/something else")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/T title generation")
        self.assertEqual(len(self.calls()), 1)

    def test_task_and_retitle_by_recency(self):
        # A retitle that fired after the task (Mack moved the conversation on) wins...
        self.drift_state(task="Websocket reconnect", task_at="100",
                         retitle_raw="port the watcher to rust", retitle_prev="Websocket reconnect")
        (self.drift_dir / self.SID).write_text((self.drift_dir / self.SID).read_text()
                                               .replace("retitle_at\t1\n", "retitle_at\t200\n"))
        self.judge("new")
        self.claude("done")
        self.assertEqual(self.summary_after("project/N port the"), "project/N port the")
        # ...and a task stated after the retitle wins back.
        with (self.drift_dir / self.SID).open("a") as f:
            f.write("task\tRust watcher port\ntask_at\t300\n")
        self.claude("done")
        self.assertEqual(self.summary_after("project/Rust watcher port"), "project/Rust watcher port")

    def test_user_rename_beats_stated_task(self):
        self.drift_state(task="Websocket reconnect", task_at="999999999999")
        self.rename("invoice-margins")
        w = self.claude("done")
        self.assertEqual(w["@agent_summary"], "project/invoice margins")

    def test_heartbeat_catches_agent_time_start(self):
        self.ai("Agent-spawn task brief")
        self.claude("running", prompt="[task from @w · agent-spawn s-abc] Your task brief is in /x/task.md: read it")
        self.assertIn("v\t1", (self.drift_dir / self.SID).read_text())
        self.set_label("project/Agent spawn")
        w = self.heartbeat('cd ~/x && agent-time start "Invoice pdf margins" --kind implement --size M')
        self.assertEqual(w["@agent_state"], "running")
        self.assertEqual(self.summary_after("project/Invoice pdf margins"), "project/Invoice pdf margins")
        f = self.state_fields()
        self.assertEqual(f["task"], "Invoice pdf margins")
        self.assertTrue(f["task_at"].isdigit())
        # Kept through the next prompt's detector run, and by every title event.
        self.claude("running", prompt="yes")
        self.assertEqual(self.state_fields()["task"], "Invoice pdf margins")
        self.assertEqual(self.claude("done")["@agent_summary"], "project/Invoice pdf margins")
        # A pty run counts too, single quotes too; a new task re-titles.
        self.claude("running", prompt="yes")
        self.heartbeat(tool="mcp__pty__run",
                       tool_input={"pty": "main", "command": "agent-time start 'Footer overlap' --kind other"})
        self.assertEqual(self.summary_after("project/Footer overlap"), "project/Footer overlap")

    def test_heartbeat_ignores_what_is_not_the_agents_job(self):
        self.claude("running", prompt=ON_TOPIC[0])
        self.summary_after("project/C the websocket")   # its condense is done painting
        time.sleep(.2)
        self.set_label("project/Websocket")
        before = (self.drift_dir / self.SID).read_text()
        self.heartbeat('agent-time start "Subagent unit"', agent_id="a47f31c9")         # a subagent's
        self.heartbeat(tool="Write", tool_input={"file_path": "/x/CLAUDE.md",
                                                 "content": 'run agent-time start "Docs example"'})
        self.heartbeat('grep -n "agent-time start" CLAUDE.md')                         # no task text
        self.heartbeat("grep -n agent-time CLAUDE.md",                                 # its OUTPUT quotes one
                       tool_response={"stdout": 'run `agent-time start "Docs example" --kind other`'})
        self.heartbeat("ls -la")                                                         # plain call
        self.assertEqual((self.drift_dir / self.SID).read_text(), before)
        self.assertEqual(self.window()["@agent_summary"], "project/Websocket")

    def real_heartbeat(self, command, tool="mcp__pty__run"):
        """A PostToolUse payload as Claude Code really sends it (captured
        2026-12-08): compact JSON, this key order, tool_input before
        tool_response, no agent_id for the main agent."""
        tool_input = {"command": command} if tool == "Bash" else {"pty": "main", "command": command}
        payload = {
            "session_id": self.SID, "transcript_path": str(self.tp), "cwd": "/work/project",
            "prompt_id": "ae4a3463-5487-4f43-8718-5fc67fa9e804", "permission_mode": "default",
            "effort": {"level": "medium"}, "hook_event_name": "PostToolUse", "tool_name": tool,
            "tool_input": tool_input,
            "tool_response": [{"type": "text", "text": "exit 0\n" + "x" * 20000}],
            "tool_use_id": "toolu_015GWG8V9cXGUk8vynXWWF25", "duration_ms": 27000,
        }
        env = dict(self.env, TMUX="/fake/owned,12,0", TMUX_PANE="%42")
        r = subprocess.run(["bash", str(self.script), "heartbeat", "claude"],
                           input=json.dumps(payload, separators=(",", ":")),
                           text=True, capture_output=True, env=env, cwd=self.root, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.window()

    def test_real_payload_task_is_caught(self):
        # Live, 2026-12-08 17:00: the orchestrator's own call. (Its `sleep 25;
        # grep` in the same call could never see the result: PostToolUse fires
        # when the call has returned.)
        self.claude("running", prompt=ON_TOPIC[0])
        self.summary_after("project/C the websocket")
        self.real_heartbeat('agent-time start "sweep follow-through: titles, settle rule, sidebar'
                            ' project line" --kind verify --size S 2>&1 | tail -1; sleep 25; tmux'
                            " display -p -t %3 '[#{@agent_summary}]'")
        self.assertEqual(self.state_fields()["task"],
                         "sweep follow-through: titles, settle rule, sidebar project line")
        # After a separator, in a subshell, single-quoted, from Bash: all count.
        for cmd, want in (("cd ~/x && agent-time start 'Footer overlap' --kind other", "Footer overlap"),
                          ("(cd ~/x; agent-time start \"Rust watcher port\")", "Rust watcher port"),
                          ("ls\nagent-time start \"Docs pass\" --size S", "Docs pass")):
            self.real_heartbeat(cmd, tool="Bash" if want == "Docs pass" else "mcp__pty__run")
            self.assertEqual(self.state_fields()["task"], want, cmd)

    def test_quoted_agent_time_start_is_not_a_stated_task(self):
        # Live, 2026-12-08 17:24: the orchestrator spawned a child whose brief,
        # a heredoc in the same pty command, quoted the CLAUDE.md template
        # `agent-time start "<what>"`; the tab read "tmux/<what>". Only a call
        # in command position, before any heredoc, states the agent's task.
        self.claude("running", prompt=ON_TOPIC[0])
        self.summary_after("project/C the websocket")
        time.sleep(.2)
        self.set_label("project/Websocket")
        before = (self.drift_dir / self.SID).read_text()
        for cmd in (
            "cd ~/x && agent-spawn spawn --parent %3 --task \"Titles\" - <<'EOF'\n"
            "Goal: when the tool call was `agent-time start \"<what>\"` (Bash or\n"
            "mcp__pty__run) it writes task/task_at.\nEOF",
            "cat > brief.md <<'EOF'\nagent-time start \"Docs example\" --kind other\nEOF",
            "echo 'run agent-time start \"Docs example\" first'",
            "printf '%s\\n' 'agent-time start \"<what>\"'",
        ):
            self.real_heartbeat(cmd)
        self.assertEqual((self.drift_dir / self.SID).read_text(), before)
        self.assertEqual(self.window()["@agent_summary"], "project/Websocket")

    def test_heartbeat_same_task_restated_is_a_no_op(self):
        self.claude("running", prompt=ON_TOPIC[0])
        self.summary_after("project/C the websocket")   # the prompt's condense is done
        self.heartbeat('agent-time start "Websocket reconnect"')
        self.wait_rows(2)                                # the task's worker cached it...
        self.summary_after("project/Websocket reconnect")
        time.sleep(.3)                                   # ...and is done painting
        st = (self.drift_dir / self.SID).read_text()
        n = len(json.loads(self.state.read_text())["calls"])
        self.heartbeat('agent-time start "Websocket reconnect"')
        self.assertEqual((self.drift_dir / self.SID).read_text(), st)
        calls = json.loads(self.state.read_text())["calls"][n:]
        self.assertFalse([c for c in calls if c[0] == "set-option"], calls)

    def test_plain_heartbeat_makes_no_new_tmux_calls(self):
        # The hot path: a plain tool call on a running claude window reads its
        # state and nothing else (the payload peek is the read builtin).
        self.claude("running", prompt=ON_TOPIC[0])
        n = len(json.loads(self.state.read_text())["calls"])
        self.heartbeat("ls -la " + "q" * 4000)
        # (the watcher watchdog's run-shell is every hook's, and async here)
        calls = [c for c in json.loads(self.state.read_text())["calls"][n:]
                 if not (c[0] == "run-shell" and "agent-tab-watcher.sh" in c[-1])]
        self.assertEqual([c[0] for c in calls], ["display-message", "show-options"], calls)

    def spawn_meta(self, task, sid="s-abc123"):
        d = self.root / ".local/state/agent-spawn" / sid
        d.mkdir(parents=True)
        (d / "meta.json").write_text(json.dumps({"task": task, "child": {"kind": "claude"}}))
        return {"AGENT_SPAWN_ID": sid}

    def test_spawned_child_titled_by_its_task_not_the_pointer(self):
        env = self.spawn_meta("Sweep: invoice pdf bugs and cleanup")
        self.ai("Agent-spawn task brief s-abc123")
        self.hook("running", sid=self.SID, agent="claude", transcript_path=str(self.tp), _env=env,
                  prompt="[task from @w · agent-spawn s-abc123] Your task brief is in /x/task.md")
        self.assertEqual(self.summary_after("project/T Sweep invoice"), "project/T Sweep invoice")
        self.assertEqual(self.calls(), ["TASK Sweep: invoice pdf bugs and cleanup"])
        # The agent's own stated task, later, wins over the spawn's.
        self.heartbeat('agent-time start "Invoice margins"', _env=env)
        self.assertEqual(self.summary_after("project/Invoice margins"), "project/Invoice margins")

    def test_spawned_child_of_another_harness_uses_its_task(self):
        env = self.spawn_meta("Footer overlap")
        self.hook("running", sid="sess-1", agent="copilot", prompt="[task from @w] Your task brief is in /x/task.md",
                  _env=dict(env, TMUX="/fake/owned,12,0", TMUX_PANE="%42", COPILOT_HOOK_DEPTH="1"))
        self.assertEqual(self.summary_after("project/Footer overlap"), "project/Footer overlap")
        # No env (an adopted tab, any other tab): the prompt as before.
        self.hook("running", sid="sess-1", agent="copilot", prompt="investigate the websocket reconnect drops",
                  _env={"TMUX": "/fake/owned,12,0", "TMUX_PANE": "%42", "COPILOT_HOOK_DEPTH": "1"})
        self.assertEqual(self.summary_after("project/C investigate the"), "project/C investigate the")

    def test_invented_words_are_refused(self):
        # The model's label must come from its input: "Kubernetes" was never said.
        self.set_label("project/Old label")
        (self.cond / "plainanswer").write_text("Kubernetes websocket fix\n")
        self.ai("Fix websocket reconnect bug")
        self.claude("done")
        self.assertEqual(self.wait_rows()[-1][1], "")   # a negative row
        time.sleep(.3)
        self.assertEqual(self.window()["@agent_summary"], "project/Old label")
        # An abbreviation of an input word, and generic label words, pass.
        (self.cond / "plainanswer").write_text("Websocket reconn bug\n")
        self.ai("Fix the websocket reconnect")
        self.claude("done")
        self.assertEqual(self.summary_after("project/Websocket reconn bug"), "project/Websocket reconn bug")

    def test_grounded_rules(self):
        def grounded(label, src):
            return subprocess.run(["bash", "-c", 'source <(sed -n "/^GROUND_GENERIC=/,/^}/p" "$0"); grounded "$1" "$2"',
                                   str(ci.SOURCE), label, src]).returncode == 0
        self.assertTrue(grounded("Window Mgmt", "Sweep: yabai and skhd window management"))   # abbreviation
        self.assertTrue(grounded("Vitals CLIs", "mac-vitals and the local CLI"))              # plural of an input word
        self.assertTrue(grounded("R topic drift", "topic-drift-detector-hook"))               # one letter passes
        self.assertTrue(grounded("Websocket bug fix", "the websocket drops"))                  # generic words
        self.assertFalse(grounded("Kubernetes deploy", "fix the websocket reconnect"))
        self.assertFalse(grounded("CUA overview", "images flashing in the overview"))
        # Text arrives through ENVIRON: newlines and backslashes are input, not awk syntax.
        self.assertTrue(grounded("Path fix", "C:\\new\\path\nsecond line"))
        self.assertTrue(grounded("Second line", "C:\\new\\path\nsecond line"))

    def test_session_start_gcs_old_state(self):
        self.drift_dir.mkdir(parents=True)
        old, new = self.drift_dir / "aaaa-old", self.drift_dir / "bbbb-new"
        old.write_text("v\t1\n")
        new.write_text("v\t1\n")
        t = time.time() - 40 * 86400
        os.utime(old, (t, t))
        self.claude("idle", source="startup")
        self.assertFalse(old.exists())
        self.assertTrue(new.exists())


# Keep the harness's own tests from running twice.
for _name in [n for n in dir(ci.IndicatorIntegrationTests) if n.startswith("test_")]:
    setattr(DriftHookTests, _name, None)


if __name__ == "__main__":
    unittest.main()
