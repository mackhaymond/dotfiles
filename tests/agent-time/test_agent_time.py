"""Tests of agent-time (dot_local/bin/executable_agent-time).

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/agent-time -v

Every CLI call runs in a subprocess with a scratch AGENT_TIME_DIR, scratch
progress/compliance logs, a fake clock (AGENT_TIME_NOW), a fixed identity
(AGENT_TIME_SELF) and a fixed sleep list (AGENT_TIME_SLEEP), so nothing
touches tmux, mac-vitals or the live logs. HOME points at an empty dir.
"""
import importlib.machinery
import importlib.util
import json
import math
import os
import stat
import subprocess
import sys
import tempfile
import unittest

BIN = os.environ.get("AGENT_TIME_BIN") or os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "..", "dot_local", "bin", "executable_agent-time")
T = 1_800_000_000  # a fixed "now" base


def load_module():
    loader = importlib.machinery.SourceFileLoader("agent_time", BIN)
    spec = importlib.util.spec_from_loader("agent_time", loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


AT = load_module()


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        d = self.tmp.name
        self.state = os.path.join(d, "state")
        self.plog = os.path.join(d, "progress", "log.jsonl")
        self.clog = os.path.join(d, "progress", "compliance.jsonl")
        os.makedirs(os.path.dirname(self.plog))
        os.makedirs(os.path.join(d, "home"))
        self.home = os.path.join(d, "home")
        self.me = {"win": "@1", "sid": "S1", "harness": "claude"}
        self.sleep = []

    def tearDown(self):
        self.tmp.cleanup()

    def run_at(self, *args, at=0, me=None, expect=0):
        env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": self.home,
               "AGENT_TIME_DIR": self.state, "AGENT_PROGRESS_LOG": self.plog,
               "AGENT_PROGRESS_COMPLIANCE": self.clog, "AGENT_TIME_NOW": str(T + at),
               "AGENT_TIME_SELF": json.dumps(self.me if me is None else me),
               "AGENT_TIME_SLEEP": json.dumps(self.sleep)}
        r = subprocess.run([sys.executable, "-I", BIN, *args], env=env, capture_output=True, text=True, timeout=60)
        if expect is not None:
            self.assertEqual(r.returncode, expect, f"{args}: {r.stdout}\n{r.stderr}")
        return r

    def j(self, *args, **kw):
        return json.loads(self.run_at(*args, "--json", **kw).stdout)

    def events(self):
        with open(os.path.join(self.state, "tasks.jsonl")) as f:
            return [json.loads(x) for x in f if x.strip()]

    def add(self, path, rows):
        with open(path, "a") as f:
            for r in rows:
                f.write(json.dumps(r) + "\n")

    def turn(self, s, e, mack=True, bg=0, sid="S1"):
        self.add(self.clog, [{"ts": T + e, "sid": sid, "agent_id": None, "mack": mack, "turn_s": e - s, "bg": bg,
                              "calls": 5}])


class Prior(Base):
    def test_empty_state_reproduces_the_skill_prior(self):
        p = self.j("estimate", "--kind", "implement", "--size", "M", "--level", "unit")["estimate"]
        self.assertAlmostEqual(p["p50"], 10 * math.exp(0.25), delta=0.2)
        self.assertLess(p["p25"], p["p50"])
        self.assertLess(p["p75"], p["p90"])
        self.assertEqual(p["support"], 0)
        p = self.j("estimate", "--size", "L", "--agents", "4")["estimate"]  # a job
        self.assertAlmostEqual(p["p50"], 75, delta=1)

    def test_calls_pick_the_size(self):
        a = self.j("estimate", "--calls", "100", "--level", "unit")
        self.assertEqual(a["features"]["size"], "L")

    def test_usage_errors(self):
        self.run_at("estimate", "--kind", "nonsense", expect=2)
        self.run_at("done", expect=1)  # nothing open
        self.run_at("etr", "--pct", "150", expect=2)


class Flow(Base):
    def test_start_etr_done_wall_clock(self):
        self.me = {"harness": "claude"}  # no tab, no session: wall-clock
        s = self.j("start", "port", "the", "thing", "--kind", "implement", "--size", "M", "--level", "unit")
        tid = s["id"]
        e = self.j("etr", tid, "--pct", "50", at=300)
        self.assertGreater(e["etr"], 0)
        self.assertAlmostEqual(e["elapsed"], 5, delta=0.01)
        d = self.j("done", tid, at=600)
        self.assertEqual(d["active_s"], 600)
        self.assertEqual(d["measure"], "wall")
        self.assertEqual(d["checks"][0]["actual_rem"], 5.0)
        self.run_at("done", tid, at=700, expect=1)  # already done
        mode = stat.S_IMODE(os.stat(os.path.join(self.state, "tasks.jsonl")).st_mode)
        self.assertEqual(mode, 0o600)

    def test_estimates_adapt_to_records(self):
        self.me = {"harness": "claude"}
        before = self.j("estimate", "--kind", "review", "--size", "S", "--level", "unit")["estimate"]["p50"]
        t = 0
        for _ in range(8):
            tid = self.j("start", "r", "--kind", "review", "--size", "S", "--level", "unit", at=t)["id"]
            t += 30 * 60
            self.j("done", tid, at=t)
        after = self.j("estimate", "--kind", "review", "--size", "S", "--level", "unit", at=t)["estimate"]
        self.assertGreater(after["p50"], before * 2.5)  # moved hard toward 30 min ...
        self.assertLess(after["p50"], 30)               # ... but still shrunk to the prior
        self.assertGreater(after["support"], 7)
        # an unrelated bucket moves less
        other = self.j("estimate", "--kind", "implement", "--size", "XL", "--level", "unit", at=t)["estimate"]["p50"]
        self.assertLess(other / (45 * math.exp(0.25)), after["p50"] / before)

    def test_abandoned_and_stale_never_train(self):
        self.me = {"harness": "claude"}
        tid = self.j("start", "x", "--kind", "verify", "--size", "XS", "--level", "unit")["id"]
        self.run_at("abandon", tid, "--reason", "Mack changed the ask", at=5000)
        self.j("start", "y", "--kind", "verify", "--size", "XS", "--level", "unit", at=6000)
        p = self.j("estimate", "--kind", "verify", "--size", "XS", "--level", "unit", at=6000 + 25 * 3600)["estimate"]
        self.assertEqual(p["support"], 0)
        out = self.run_at("stats", at=6000 + 25 * 3600).stdout
        self.assertIn("1 abandoned, 1 stale", out)
        self.run_at("done", at=6000 + 25 * 3600, expect=1)  # the stale one is not "open"


class Linking(Base):
    def test_subagent_and_tab_child_link_to_the_open_job(self):
        job = self.j("start", "the job", "--size", "M", "--agents", "2")
        self.assertEqual(job["level"], "job")
        sub = self.j("start", "unit A", "--kind", "implement", "--size", "S",
                     me={"win": "@1", "sid": "S1", "harness": "claude", "agent_id": "a1"}, at=10)
        self.assertEqual((sub["level"], sub["parent"]), ("unit", job["id"]))
        kid = self.j("start", "child task", "--kind", "research", "--size", "S",
                     me={"win": "@7", "sid": "S7", "harness": "codex", "parent_win": "@1"}, at=20)
        self.assertEqual((kid["level"], kid["parent"]), ("unit", job["id"]))
        orch = self.j("start", "unit B", "--parent", job["id"], "--kind", "review", "--size", "S", at=30)
        # the subagent's done finds its own task by agent_id, not the job
        d = self.j("done", me={"win": "@1", "sid": "S1", "harness": "claude", "agent_id": "a1"}, at=400)
        self.assertEqual(d["id"], sub["id"])
        self.assertEqual(d["measure"], "wall")
        # finishing the job drops its still-open units
        self.j("done", job["id"], at=900)
        ev = {(e["id"], e["ev"]) for e in self.events()}
        self.assertIn((kid["id"], "abandon"), ev)
        self.assertIn((orch["id"], "abandon"), ev)


class Measuring(Base):
    def test_waiting_on_mack_is_excluded_wakes_and_subagents_count(self):
        # turn 1 (Mack) 0-300, Mack away 300-3600, turn 2 (Mack) 3600-3900
        # dispatches a background subagent, a wake starts turn 3 at 4000, it
        # runs to 4200. Every turn line carries bg>=1 (as live ones do).
        self.turn(0, 300, bg=1)
        self.turn(3600, 3900, bg=2)
        self.turn(4000, 4200, mack=False, bg=1)
        tid = self.j("start", "j", "--size", "M", at=10)["id"]
        d = self.j("done", tid, at=4200)
        self.assertEqual(d["measure"], "turns")
        self.assertEqual(d["active_s"], 290 + 300 + 100 + 200)
        self.assertEqual(d["wait_s"], 4190 - 890)

    def test_a_peer_message_after_hours_idle_does_not_vouch_for_them(self):
        self.turn(0, 300)
        self.turn(8 * 3600, 8 * 3600 + 60, mack=False)  # a peer pings it 8 h later
        tid = self.j("start", "j", "--size", "S", at=0)["id"]
        d = self.j("done", tid, at=8 * 3600 + 60)
        self.assertEqual(d["active_s"], 360)

    def test_a_tab_childs_reports_vouch_for_the_parents_idle_gap(self):
        self.turn(0, 300)
        self.turn(7200, 7260, mack=False)  # the child finishing wakes it 2 h later
        job = self.j("start", "j", "--size", "L", at=0)["id"]
        kid = {"win": "@9", "sid": "S9", "harness": "claude", "parent_win": "@1"}
        self.assertEqual(self.j("start", "c", "--size", "M", at=310, me=kid)["parent"], job)
        self.add(self.plog, [{"ts": T + 6000, "win": "@9", "sid": "S9", "pct": 90, "etr": 3, "label": "x"}])
        d = self.j("done", job, at=7260)
        self.assertEqual(d["active_s"], 6000 + 60)

    def test_subagent_work_inside_a_mack_gap_counts(self):
        # Turn 1 ends with a subagent out (it runs 200-1500); Mack answers at 3600.
        self.turn(0, 300, bg=1)
        self.turn(3600, 3700, bg=1)
        self.add(self.clog, [{"ts": T + 1500, "sid": "S1", "agent_id": "k1", "turn_s": 1300}])
        self.add(self.clog, [{"ts": T + 1500, "sid": "OTHER", "agent_id": "k9", "turn_s": 1500}])  # another session
        tid = self.j("start", "j", "--size", "M", at=0)["id"]
        d = self.j("done", tid, at=3700)
        self.assertEqual(d["active_s"], 300 + 1200 + 100)

    def test_a_progress_report_inside_a_gap_extends_the_work(self):
        # An Esc-interrupted turn writes no Stop line; its reports still show work.
        self.turn(0, 300)
        self.turn(3600, 3900)
        self.add(self.plog, [{"ts": T + 1000, "win": "@1", "sid": "S1", "pct": 40, "etr": 20, "label": "x"}])
        tid = self.j("start", "j", "--size", "M", at=0)["id"]
        d = self.j("done", tid, at=3900)
        self.assertEqual(d["active_s"], 300 + 700 + 300)
        self.assertEqual(len(d["reports"]), 1)
        self.assertEqual(d["reports"][0]["etr"], 20)
        self.assertAlmostEqual(d["reports"][0]["actual_rem"], 5.0, delta=0.01)  # 1300 - 1000 s active

    def test_current_turn_without_stop_line(self):
        self.turn(0, 300)
        me = dict(self.me, turn_start=T + 2000)
        tid = self.j("start", "j", "--size", "S", at=100, me=me)["id"]
        d = self.j("done", tid, at=2600, me=me)
        self.assertEqual(d["active_s"], 200 + 600)  # 100-300, then the current turn 2000-2600

    def test_sleep_is_subtracted(self):
        self.me = {"harness": "claude"}
        self.sleep = [[T + 100, T + 250]]
        tid = self.j("start", "u", "--level", "unit", "--size", "S")["id"]
        d = self.j("done", tid, at=600)
        self.assertEqual((d["active_s"], d["sleep_s"]), (450, 150))


class ReviewRegressions(Base):
    """One test per finding of the first review (2026-12-08)."""

    def test_start_outside_a_known_turn_keeps_its_first_stretch(self):
        # the turn that ran `start` was Esc-interrupted (no Stop line)
        self.turn(3600, 3900)
        self.add(self.plog, [{"ts": T + 500, "win": "@1", "sid": "S1", "pct": 20, "etr": 9, "label": "x"}])
        tid = self.j("start", "j", "--size", "S", at=0)["id"]
        self.assertEqual(self.j("done", tid, at=3900)["active_s"], 800)

    def test_current_turn_starting_right_after_a_stop_is_kept(self):
        self.turn(0, 1000)
        me = dict(self.me, turn_start=T + 1003)
        tid = self.j("start", "j", "--size", "S", at=0, me=me)["id"]
        self.assertEqual(self.j("done", tid, at=2000, me=me)["active_s"], 1997)

    def test_remaining_never_collapses_far_past_the_model(self):
        mu, sd = math.log(1.9), 0.6
        prev = 0
        for e in (100, 150, 200, 400, 5000):
            r = AT.remaining(mu, sd, e, None, 1.0)[2]
            self.assertGreater(r, max(prev, 5))
            prev = r

    def test_bare_etr_and_done_mean_the_job_not_a_declared_unit(self):
        job = self.j("start", "the job", "--size", "L")["id"]
        unit = self.j("start", "u", "--parent", job, "--kind", "verify", "--size", "XS", at=5)["id"]
        self.assertEqual(self.j("etr", "--pct", "50", at=60)["id"], job)
        self.j("done", unit, at=70)
        self.assertEqual(self.j("done", at=80)["id"], job)

    def test_backfill_etr_uses_the_next_stop_and_mack_handback(self):
        self.add(self.plog, [{"ts": T + 100, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True},
                             {"ts": T + 50, "win": "@1", "sid": "S1", "pct": 10, "etr": 60}])
        self.add(self.clog, [{"ts": T + 700, "sid": "S1", "agent_id": "k1", "turn_s": 650},
                             {"ts": T + 9000, "sid": "S1", "agent_id": "k1", "turn_s": 100}])
        self.turn(0, 300, bg=1)                       # kids out; a wake follows
        self.turn(700, 1200, mack=False, bg=1)        # the hand-back: Mack speaks next
        self.turn(5000, 5100, mack=True, bg=1)
        root = os.path.join(self.tmp.name, "empty")
        os.makedirs(root)
        self.run_at("backfill", "--since", "2020-01-01", "--root", root)
        with open(os.path.join(self.state, "backfill.jsonl")) as f:
            rows = sorted((r["who"], r["actual"]) for r in map(json.loads, f))
        self.assertEqual(rows, [("main", round(1150 / 60, 2)), ("sub", 10.0)])

    def test_a_declared_subagent_is_not_also_trained_from_its_transcript(self):
        root = os.path.join(self.tmp.name, "projects")
        sub = os.path.join(root, "p", "s", "subagents")
        os.makedirs(sub)
        from datetime import datetime, timezone
        iso = lambda s: datetime.fromtimestamp(T + s, timezone.utc).isoformat().replace("+00:00", "Z")
        lines = [{"type": "user", "timestamp": iso(0), "message": {"content": "go"}}] + [
            {"type": "assistant", "timestamp": iso(10 + 10 * i), "message": {"content": [{"type": "tool_use", "name": "Read"}]}}
            for i in range(12)]
        self.add(os.path.join(sub, "agent-a1.jsonl"), lines)
        self.run_at("backfill", "--since", "2020-01-01", "--root", root)
        kw = ("estimate", "--kind", "other", "--size", "S", "--level", "unit")
        self.assertGreater(self.j(*kw)["estimate"]["support"], 0)
        sa = {"win": "@1", "sid": "S1", "harness": "claude", "agent_id": "a1"}
        tid = self.j("start", "x", "--kind", "verify", "--size", "XS", me=sa)["id"]
        self.j("done", tid, at=120, me=sa)
        self.assertEqual(self.j(*kw, at=120)["estimate"]["support"], 0)

    def test_an_overnight_job_with_checkpoints_still_closes(self):
        tid = self.j("start", "j", "--size", "XL", me={"harness": "claude"})["id"]
        for h in range(1, 30, 6):
            self.j("etr", tid, "--pct", str(h * 3), at=h * 3600, me={"harness": "claude"})
        d = self.j("done", tid, at=30 * 3600, me={"harness": "claude"})
        self.assertEqual(d["active_s"], 30 * 3600)
        # and a truly stale one can still be closed by its id
        t2 = self.j("start", "k", "--size", "S", at=31 * 3600, me={"harness": "claude"})["id"]
        self.run_at("etr", t2, "--pct", "10", at=56 * 3600, expect=1)  # stale: no etr
        self.j("done", t2, at=56 * 3600, me={"harness": "claude"})

    def test_nested_units_link_and_orphan_close(self):
        job = self.j("start", "job", "--size", "L")["id"]
        child_me = {"win": "@7", "sid": "S7", "harness": "claude", "parent_win": "@1"}
        child = self.j("start", "child", "--size", "M", at=5, me=child_me)
        self.assertEqual(child["parent"], job)
        gsub = self.j("start", "grandchild", "--size", "S", at=10, me=dict(child_me, agent_id="g1"))
        self.assertEqual(gsub["parent"], child["id"])
        self.run_at("abandon", job, at=20)
        ev = {(e["id"], e["ev"]) for e in self.events()}
        self.assertIn((gsub["id"], "abandon"), ev)


class Auto(Base):
    """Jobs and units the progress hooks open and close (tmux-mcp writes
    auto_open / auto_close lines into tasks.jsonl)."""

    def hook(self, **ev):
        os.makedirs(self.state, exist_ok=True)
        ev["ts"] = T + ev["ts"]
        self.add(os.path.join(self.state, "tasks.jsonl"), [ev])

    def test_hook_job_is_described_by_start_and_closed_by_macks_next_prompt(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.turn(0, 900)
        s = self.j("start", "port the thing", "--kind", "implement", "--size", "M", at=5,
                   me={"harness": "claude", "sid": "S1"})
        self.assertEqual((s["id"], s["auto"]), ("aJ1", True))  # described, not a second job
        e = self.j("etr", "--pct", "50", "--sid", "S1", "--typed", "30", at=400, me={})
        self.assertEqual(e["id"], "aJ1")
        self.assertEqual(self.events()[-1]["typed"], 30)
        self.hook(ev="auto_open", id="aJ2", ts=3600, level="job", sid="S1")  # Mack's next prompt
        out = self.run_at("list", "--all", at=3601).stdout
        self.assertRegex(out, r"aJ1\s+done")
        self.assertRegex(out, r"aJ2\s+open")
        done = [x for x in self.events() if x["ev"] == "done" and x["id"] == "aJ1"][0]
        self.assertEqual((done["active_s"], done["auto"], done["trivial"]), (900, True, False))
        self.assertEqual(done["checks"][0]["typed"], 30)
        p = self.j("estimate", "--kind", "implement", "--size", "M", at=3601)["estimate"]
        self.assertGreater(p["support"], 0.9)  # a described job counts in full
        self.assertIn("(1 closed by the hooks)", self.run_at("stats", at=3601).stdout)

    def test_a_few_seconds_of_chat_is_trivial(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.turn(0, 20)
        self.hook(ev="auto_open", id="aJ2", ts=300, level="job", sid="S1")
        self.assertRegex(self.run_at("list", "--all", at=301).stdout, r"aJ1\s+trivial")
        self.assertEqual(self.j("estimate", at=301)["estimate"]["support"], 0)

    def test_undescribed_job_trains_at_half_weight_and_is_no_forecast(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.turn(0, 1200)
        self.hook(ev="auto_open", id="aJ2", ts=2000, level="job", sid="S1")
        p = self.j("estimate", at=2001)["estimate"]  # job, size and kind unknown
        self.assertAlmostEqual(p["support"], AT.AUTO_W, delta=0.01)
        self.assertNotIn("start estimates:", self.run_at("stats", at=2001).stdout)

    def test_idle_auto_job_closes_at_its_last_work(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.turn(0, 600)
        out = self.run_at("list", "--all", at=4 * 3600).stdout
        self.assertRegex(out, r"aJ1\s+done")
        done = [x for x in self.events() if x["ev"] == "done"][0]
        self.assertEqual((done["active_s"], done["why"], done["ts"]), (600, "idle", T + 600))

    def test_subagent_unit_from_hooks(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        sa = {"sid": "S1", "agent_id": "k1", "harness": "claude"}
        s = self.j("start", "review unit A", "--kind", "review", "--size", "S", at=20, me=sa)
        self.assertEqual((s["id"], s["parent"], s["level"]), ("aU1", "aJ1", "unit"))
        self.hook(ev="auto_close", ts=610, sid="S1", agent_id="k1", calls=40, desc="Review unit A")
        self.hook(ev="auto_open", id="aU2", ts=700, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="Review unit A", round=2)
        self.hook(ev="auto_close", ts=760, sid="S1", agent_id="k1", calls=5, desc="Review unit A")
        self.run_at("list", at=800)
        done = {x["id"]: x for x in self.events() if x["ev"] == "done"}
        self.assertEqual(done["aU1"]["active_s"], 600)
        self.assertEqual(done["aU1"]["features"]["size"], "S")  # its own description wins
        self.assertEqual(done["aU2"]["features"]["kind"], "review")  # classified from the description
        self.assertEqual((done["aU2"]["features"]["size"], done["aU2"]["features"]["round"]), ("XS", 2))
        self.assertIn("R=followup", AT.keys_for_features("unit", done["aU2"]["features"]))

    def test_explicit_done_wins_over_the_hooks(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        me = {"harness": "claude", "sid": "S1"}
        self.j("start", "x", "--size", "S", at=1, me=me)
        d = self.j("done", at=300, me=me)
        self.assertEqual(d["id"], "aJ1")
        self.hook(ev="auto_open", id="aJ2", ts=900, level="job", sid="S1")
        self.run_at("list", at=901)
        self.assertEqual(sum(1 for x in self.events() if x["ev"] == "done" and x["id"] == "aJ1"), 1)

    def test_typed_etr_from_the_tool_log(self):
        # the progress tool logs etr = the one it USED; etr_typed = the agent's own
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid="S1")
        self.turn(0, 1200)
        self.add(self.plog, [
            {"ts": T + 100, "win": "@1", "sid": "S1", "pct": 10, "etr": 18, "etr_typed": 60, "etr_src": "model"},
            {"ts": T + 200, "win": "@1", "sid": "S1", "pct": 20, "etr": 15, "etr_typed": None, "etr_src": "model"},
            {"ts": T + 300, "win": "@1", "sid": "S1", "pct": 30, "etr": 40}])  # an old line: etr was typed
        self.hook(ev="auto_open", id="aJ2", ts=2000, level="job", sid="S1")
        self.run_at("list", at=2001)
        done = [x for x in self.events() if x["ev"] == "done"][0]
        self.assertEqual([r["etr"] for r in done["reports"]], [60, 40])

    def test_fit_is_cached(self):
        self.j("estimate", "--size", "S")
        self.assertTrue(os.path.exists(os.path.join(self.state, "model-cache.json")))
        self.j("estimate", "--size", "S")


class Etr(Base):
    def test_remaining_shape(self):
        mu, sd = math.log(10), 0.6
        r0, _, _ = AT.remaining(mu, sd, 0, None, 1.0)
        self.assertAlmostEqual(r0, 10, delta=0.01)
        r5, _, _ = AT.remaining(mu, sd, 5, None, 1.0)
        self.assertLess(r5, r0)
        # past the median, the conditional median stays positive and grows with elapsed
        r20, _, _ = AT.remaining(mu, sd, 20, None, 1.0)
        r40, _, _ = AT.remaining(mu, sd, 40, None, 1.0)
        self.assertGreater(r20, 0.5)
        self.assertGreater(r40, r20)
        # late in the task, pace dominates
        r, raw, _ = AT.remaining(mu, sd, 30, 90, 1.0)
        self.assertLess(r, 8)
        r2, raw2, _ = AT.remaining(mu, sd, 30, 90, 2.0)
        self.assertAlmostEqual(r2, 2 * raw2, delta=1e-9)
        self.assertAlmostEqual(raw, raw2, delta=1e-9)

    def test_correction_learns_from_checkpoints(self):
        self.me = {"harness": "claude"}
        t = 0
        corrs = []
        for _ in range(10):
            tid = self.j("start", "u", "--kind", "implement", "--size", "XS", "--level", "unit", at=t)["id"]
            e = self.j("etr", tid, "--pct", "10", at=t + 30)
            corrs.append(e["corr"])
            t += 40 * 60  # always much longer than predicted
            self.j("done", tid, at=t)
        self.assertEqual(corrs[0], 1.0)
        # The start estimate learns too (each record is 40 min), so the
        # correction only has to cover what the model has not caught up on.
        self.assertGreater(corrs[-1], 1.5)
        last = self.j("start", "u", "--kind", "implement", "--size", "XS", "--level", "unit", at=t)
        self.assertGreater(last["estimate"]["p50"], 3 * 1.5 * math.exp(0.25))
        self.assertIn("etr correction (from 10 checkpoints)", self.run_at("stats", at=t).stdout)


class Backfill(Base):
    def test_transcripts_and_typed_etr_pairs(self):
        root = os.path.join(self.tmp.name, "projects")
        sub = os.path.join(root, "proj", "sess", "subagents")
        os.makedirs(sub)

        def iso(s):
            from datetime import datetime, timezone
            return datetime.fromtimestamp(T + s, timezone.utc).isoformat().replace("+00:00", "Z")

        lines = [{"type": "user", "timestamp": iso(0), "message": {"content": "do it"}}]
        for i in range(40):
            lines.append({"type": "assistant", "timestamp": iso(10 + i * 15),
                          "message": {"content": [{"type": "tool_use", "name": "Edit"}]}})
        lines.append({"type": "user", "timestamp": iso(2000), "message": {"content": "round two"}})
        lines.append({"type": "assistant", "timestamp": iso(2100), "message": {"content": [{"type": "tool_use", "name": "Edit"}]}})
        self.add(os.path.join(sub, "agent-1.jsonl"), lines)
        with open(os.path.join(sub, "agent-1.meta.json"), "w") as f:
            json.dump({"description": "Implement unit A", "agentType": "general-purpose", "model": "claude-opus-5-5"}, f)
        self.add(self.plog, [{"ts": T + 100, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])
        self.add(self.clog, [{"ts": T + 700, "sid": "S1", "agent_id": "k1", "turn_s": 700}])
        self.run_at("backfill", "--since", "2020-01-01", "--root", root)
        with open(os.path.join(self.state, "backfill.jsonl")) as f:
            rows = [json.loads(x) for x in f]
        tr = [r for r in rows if r["src"] == "transcript"]
        self.assertEqual(len(tr), 1)
        self.assertEqual((tr[0]["kind"], tr[0]["size"], tr[0]["calls"], tr[0]["model"]), ("implement", "M", 40, "opus"))
        self.assertAlmostEqual(tr[0]["minutes"], (10 + 39 * 15) / 60, delta=0.02)  # first round only
        et = [r for r in rows if r["src"] == "etr"]
        self.assertEqual(et, [{"src": "etr", "ts": T + 100, "who": "sub", "pct": 30, "pred": 20, "actual": 10.0}])
        p = self.j("estimate", "--kind", "implement", "--size", "M", "--level", "unit")["estimate"]
        self.assertGreater(p["support"], 0.2)
        self.assertIn("typed ETRs: 1 reports", self.run_at("stats").stdout)


if __name__ == "__main__":
    unittest.main()
