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
import pathlib
import stat
import subprocess
import sys
import tempfile
import time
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

    # AGENT_TIME_WINDOWS: "" = unknown (never closes a task for a missing
    # window; no tmux). None = unset: the CLI runs `tmux` from PATH (only with
    # a fake tmux first on PATH, see extra_env).
    windows = ""
    # Set (a list of [start, end]): the awake clock is known and stopped in
    # these naps. None: no such clock (then only mac-vitals knows of sleep).
    naps = None
    boot = 0  # when the machine booted, as that clock's other half says

    def run_at(self, *args, at=0, me=None, expect=0, log=True, extra_env=None):
        if args and args[0] == "etr" and log:
            args = args + ("--log",)  # as the progress tool calls it
        env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": self.home,
               "AGENT_SPAWN_DIR": os.path.join(self.tmp.name, "spawn"),
               "AGENT_TIME_DIR": self.state, "AGENT_PROGRESS_LOG": self.plog,
               "AGENT_PROGRESS_COMPLIANCE": self.clog, "AGENT_TIME_NOW": str(T + at),
               "AGENT_TIME_SELF": json.dumps(self.me if me is None else me),
               "AGENT_TIME_SLEEP": json.dumps(self.sleep),
               "AGENT_TIME_PAUSE_LOG": os.path.join(self.tmp.name, "pause", "log"),
               "AGENT_TIME_PROJECTS": os.path.join(self.tmp.name, "projects")}
        env["AGENT_TIME_SYNC"] = "1"  # (a report's checkpoint is written before the command returns)
        if self.naps is not None:
            up = at - self.boot - sum(min(b, at) - a for a, b in self.naps if self.boot <= a < at)
            env["AGENT_TIME_AWAKE"] = json.dumps([up, T + self.boot])
        if self.windows is not None:
            env["AGENT_TIME_WINDOWS"] = self.windows
        for k, v in (extra_env or {}).items():
            if v is None:
                env.pop(k, None)  # None: unset (e.g. AGENT_TIME_SLEEP, to reach the real lookup)
            else:
                env[k] = v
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

    def hook(self, **ev):
        """A line the progress hooks (or an earlier run) wrote to tasks.jsonl."""
        os.makedirs(self.state, exist_ok=True)
        ev["ts"] = T + ev["ts"]
        self.add(os.path.join(self.state, "tasks.jsonl"), [ev])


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

    def test_fmt_min_rounds_before_picking_the_unit(self):
        self.assertEqual(AT.fmt_min(0.4), "<1m")
        self.assertEqual(AT.fmt_min(59.4), "59m")
        self.assertEqual(AT.fmt_min(59.6), "1h")  # was "60m"
        self.assertEqual(AT.fmt_min(90), "1h30")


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
        # a tab child's task is its whole job (job-level priors), linked to the parent's
        self.assertEqual((kid["level"], kid["parent"], kid["tab_child"]), ("job", job["id"], True))
        orch = self.j("start", "unit B", "--parent", job["id"], "--kind", "review", "--size", "S", at=30)
        # the subagent's done finds its own task by agent_id, not the job
        d = self.j("done", me={"win": "@1", "sid": "S1", "harness": "claude", "agent_id": "a1"}, at=400)
        self.assertEqual(d["id"], sub["id"])
        self.assertEqual(d["measure"], "wall")
        # finishing the job drops its still-open units, not the tab child's own task
        self.j("done", job["id"], at=900)
        ev = {(e["id"], e["ev"]) for e in self.events()}
        self.assertNotIn((kid["id"], "abandon"), ev)
        self.assertIn((orch["id"], "abandon"), ev)

    def test_agents_and_job_priors_for_a_tab_child(self):
        self.j("start", "the job", "--size", "M")
        kid = self.j("start", "child task", "--kind", "verify", "--size", "S", "--agents", "3",
                     me={"win": "@7", "sid": "S7", "harness": "claude", "parent_win": "@1"}, at=20)
        self.assertAlmostEqual(kid["estimate"]["p50"], 10, delta=1.5)  # job S, not unit S (~3m)
        lab = [e for e in self.events() if e.get("id") == kid["id"]][0]
        self.assertEqual(lab["features"]["agents"], "3-5")
        out = self.run_at("start", "plain", "--size", "S", at=30,
                          me={"win": "@8", "sid": "S8", "harness": "claude", "parent_win": "@1"}).stdout
        self.assertRegex(out, r"^t[0-9a-f]+ \(tab child's job under t[0-9a-f]+\): ~")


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
        # (the child reports every 20 min, as a working agent does: signs of
        # life further apart than WAKE_GAP_MAX_S are not one stretch of work)
        self.add(self.plog, [{"ts": T + x, "win": "@9", "sid": "S9", "pct": 90, "etr": 3, "label": "x"}
                             for x in (1500, 2700, 3900, 5100, 6000)])
        d = self.j("done", job, at=7260)
        self.assertEqual(d["active_s"], 6000 + 60)

    def test_one_report_after_a_silent_night_vouches_for_minutes_not_the_night(self):
        # Turn 1 ends at 300; nothing until a report at 10 h (before the next
        # turn line's start, as a restamped turn clock leaves it); a wake 2 min on.
        self.turn(0, 300)
        self.turn(36000 + 120, 36000 + 600, mack=False)
        tid = self.j("start", "j", "--size", "M", at=0)["id"]
        self.add(self.plog, [{"ts": T + 36000, "win": "@1", "sid": "S1", "pct": 70, "etr": 5, "label": "x"},
                             {"ts": T + 36060, "win": "@1", "sid": "S1", "pct": 75, "etr": 5, "label": "x"}])
        d = self.j("done", tid, at=36600)
        # 300 + (36060-36000) + the wake's turn 480; not the 10 h before the first report
        self.assertEqual(d["active_s"], 300 + 60 + 480)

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
        # the parent's job ending leaves the tab child's task (and its subagent) alone ...
        self.run_at("abandon", job, at=20)
        ev = {(e["id"], e["ev"]) for e in self.events()}
        self.assertNotIn((gsub["id"], "abandon"), ev)
        # ... the child's own end drops its subagent's open unit
        self.run_at("abandon", child["id"], at=30)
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
        self.assertAlmostEqual(r0, 10 * math.exp(sd * sd / 2), delta=0.01)  # the mean
        r5, _, _ = AT.remaining(mu, sd, 5, None, 1.0)
        self.assertLess(r5, r0)
        # past the median, the conditional mean stays positive and grows with elapsed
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
        # correction only has to cover what the model has not caught up on;
        # it never leaves CORR_BAND.
        self.assertGreater(corrs[-1], 1.3)
        self.assertLessEqual(corrs[-1], AT.CORR_BAND[1])
        last = self.j("start", "u", "--kind", "implement", "--size", "XS", "--level", "unit", at=t)
        self.assertGreater(last["estimate"]["p50"], 3 * 1.5 * math.exp(0.25))
        self.assertIn("etr correction (from 10 checkpoints)", self.run_at("stats", at=t).stdout)

    def test_correction_ignores_trivial_short_old_and_manual_checkpoints(self):
        # The live x0.77 (2026-12-08): last reports at 95% seconds before done,
        # a 61 s task closed right after a shell query, and checkpoints of the
        # old formula. None of those may teach it.
        self.me = {"harness": "claude"}
        t = 0
        for _ in range(6):
            tid = self.j("start", "u", "--kind", "verify", "--size", "M", "--level", "unit", at=t)["id"]
            self.j("etr", tid, "--pct", "50", at=t + 30)   # predicts ~10 min, ends at 61 s
            self.j("done", tid, at=t + 61)
            t += 3600
        # an old-formula checkpoint (no v): never counts
        tid = self.j("start", "u", "--kind", "verify", "--size", "M", "--level", "unit", at=t)["id"]
        self.add(os.path.join(self.state, "tasks.jsonl"),
                 [{"ev": "etr", "id": tid, "ts": T + t + 60, "pct": 50, "pred": 30, "raw": 30}])
        self.j("done", tid, at=t + 600)
        # a manual query (no --log) is no checkpoint
        tid = self.j("start", "u", "--kind", "verify", "--size", "M", "--level", "unit", at=t + 700)["id"]
        self.run_at("etr", tid, "--pct", "50", at=t + 760, log=False)
        d = self.j("done", tid, at=t + 1400)
        self.assertEqual(d["checks"], [])
        e = self.j("start", "u2", "--kind", "verify", "--size", "M", "--level", "unit", at=t + 1500)
        self.assertEqual(self.j("etr", e["id"], "--pct", "10", at=t + 1510)["corr"], 1.0)

    def test_correction_shrinks_hard_with_few_tasks_and_is_banded(self):
        self.assertEqual(AT.etr_correction({})[0], 1.0)
        mk = lambda i, a, p: {"status": "done", "ts": T, "end": {"active_s": 600, "checks": [
            {"v": AT.ETR_V, "raw": p, "actual_rem": a}]}}
        os.environ["AGENT_TIME_NOW"] = str(T)
        try:
            two = {i: mk(i, 1.0, 20.0) for i in range(2)}  # 20x too long, twice
            c2 = AT.etr_correction(two)[0]
            self.assertGreater(c2, 0.67)
            self.assertLess(c2, 1.0)
            many = {i: mk(i, 1.0, 50.0) for i in range(200)}
            self.assertEqual(AT.etr_correction(many)[0], AT.CORR_BAND[0])
        finally:
            del os.environ["AGENT_TIME_NOW"]

    def test_pace_dominates_as_the_task_proceeds(self):
        """T1 of the 2026-12-08 live test: a size-S job (prior ~3.4 min) that
        really took 9.4 min. Pace from the task's start must carry it."""
        mu, sd = math.log(3.4), 0.59
        for el, pct in ((1.77, 20), (3.88, 45), (4.95, 60), (7.57, 80), (9.67, 95)):
            pace = el * (100 - pct) / pct
            r = AT.remaining(mu, sd, el, pct, 1.0)[0]
            if pct >= 20 and el >= 2:
                self.assertGreaterEqual(r, pace / AT.PACE_FLOOR_X - 1e-9)
            if pct >= 40:
                self.assertGreater(AT.pace_weight(pct, 0, el, 0), 0.75)
        # at 95% it falls toward pace, not a prior
        r95 = AT.remaining(mu, sd, 9.67, 95, 1.0)[0]
        self.assertLess(abs(math.log(r95 / (9.67 * 5 / 95))), math.log(1.3))
        # past the median the model term cannot collapse
        self.assertGreater(AT.cond_mean_remaining(mu, sd, 4.95), AT.cond_mean_remaining(mu, sd, 3.88) * 0.9)
        self.assertGreater(AT.cond_mean_remaining(mu, sd, 20), AT.cond_mean_remaining(mu, sd, 6))

    def test_after_a_re_plan_the_pace_restarts_from_the_drop(self):
        # T4-D: 74% -> 30% at 4.65 min, then 45% at 5.72 min: ~4 min by rate, not ~1.
        self.hook = Auto.hook.__get__(self)
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        kw = dict(me={})
        for at, pct in ((5, 5), (66, 40), (130, 60), (279, 74), (279.5, 30)):
            self.j("etr", "--pct", str(pct), "--sid", "S1", at=at, **kw)
        e = self.j("etr", "--pct", "45", "--sid", "S1", at=343, **kw)
        ev = [x for x in self.events() if x["ev"] == "etr"][-1]
        self.assertEqual(ev["p0"], 30)
        self.assertGreater(e["etr"], 3)
        self.assertEqual(e["kind"], "model+pace")


class Continuity(Base):
    """2026-12-08: job continuity, pace inside the task, waiting on children,
    the typed anchor. Hook events as in Auto."""

    hook = Auto.hook
    P50 = 25.0  # an undescribed job's prior median (S=job:?), no records

    def etr(self, pct, at, *extra):
        return self.j("etr", "--pct", str(pct), "--sid", "S1", "--win", "@1", *extra, at=at, me={})

    def last_etr_event(self):
        return [x for x in self.events() if x["ev"] == "etr"][-1]

    def spawn_meta(self, sid_, meta):
        d = os.path.join(self.tmp.name, "spawn", sid_)
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "meta.json")
        with open(p, "w") as f:
            json.dump(meta, f)
        os.utime(p, (T, T))

    def test_observed_case_a_follow_up_mid_task_no_longer_says_3m(self):
        # 12:24 live: the job opened at Mack's follow-up, the first report
        # already said 50%, then 52% and 55% within a minute. The old pace
        # (elapsed 0.7 min x 45/55) said ~3m.
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(50, 11)
        self.etr(52, 44)
        e = self.etr(52, 44)
        self.assertAlmostEqual(e["etr"], self.P50 * 0.48, delta=0.2)  # joined: median total x (100-P)/100
        self.assertEqual(e["kind"], "prior")
        e = self.etr(55, 68)  # 5 points in ~1 min from the join: pace starts to count
        self.assertGreater(e["etr"], 8)
        self.assertEqual(e["kind"], "model+pace")
        ev = self.last_etr_event()
        self.assertEqual((ev["p0"], ev.get("joined")), (50, True))
        # the old rule (pace = elapsed x (100-P)/P over the whole 1.1 min,
        # trusting 55%) said ~3m; pace from the join (5 points in ~1 min) is ~8.6
        self.assertGreater(e["etr"], 2.5 * 3)

    def test_pace_uses_progress_seen_inside_the_task(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(5, 10)  # 10 s in: too little time for pace
        self.assertEqual(self.last_etr_event()["model"], self.last_etr_event()["raw"])
        e = self.etr(55, 20 * 60)
        ev = self.last_etr_event()
        self.assertEqual((ev["p0"], ev["e0"]), (0, 0))  # tracked from its start: pace from the start
        self.assertNotEqual(ev["model"], ev["raw"])
        self.assertNotIn("joined", ev)
        mu = math.log(self.P50)
        sd = [x for x in self.events() if x["ev"] == "label"][-1]["est"]["sigma"]
        want = AT.remaining(mu, sd, 20, 55, 1.0, p0=0, e0=0)[0]
        self.assertAlmostEqual(e["etr"], want, delta=0.1)
        # a re-plan (pct drops) re-bases the pace
        self.etr(20, 21 * 60)
        self.etr(22, 22 * 60)
        self.assertEqual(self.last_etr_event()["p0"], 20)

    def test_until_with_a_subagent_out_adds_its_etr_and_our_share(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.add(self.plog, [{"ts": T + 600, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])
        e = self.etr(40, 660, "--until", "70")
        own = self.P50 * 0.6                   # joined at 40%
        self.assertAlmostEqual(e["own"], own, delta=0.2)
        self.assertEqual(e["kids"], [{"who": "aU1", "rem": 19.0}])
        self.assertAlmostEqual(e["etr"], 19 + own * 30 / 60, delta=0.2)
        # the child's ETR runs down; a stale one (past KID_FRESH_S) says nothing
        e2 = self.etr(40, 660 + int(2.5 * 3600), "--until", "70")
        self.assertNotIn("kids", e2)

    def test_tab_child_in_the_registry_counts_by_its_window(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.spawn_meta("s-kid1", {"parent": {"session_id": "S1", "window": "@1"}, "child": {"window": "@9"},
                                   "turns": [{"n": 1, "sent_at": T, "status": "running"}]})
        self.spawn_meta("s-kid2", {"parent": {"session_id": "S1"}, "child": {"window": "@8"},
                                   "turns": [{"n": 1, "sent_at": T, "status": "done"}]})
        self.add(self.plog, [{"ts": T + 300, "win": "@9", "sid": "", "pct": 60, "etr": 30, "label": "x"},
                             {"ts": T + 300, "win": "@8", "sid": "", "pct": 99, "etr": 50, "label": "y"}])
        e = self.etr(50, 360, "--until", "90")
        self.assertEqual(e["kids"], [{"who": "s-kid1", "rem": 29.0}])
        self.assertAlmostEqual(e["etr"], 29 + self.P50 * 0.5 * 10 / 50, delta=0.2)

    def test_hook_tagged_tab_child_links_to_the_parent_job_and_outlives_it(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", spawn="s-kid1", parent_sid="S1", win="@9")
        tasks = None
        out = self.run_at("list", at=6).stdout
        self.assertRegex(out, r"aK\s+open\s+job .*@9 <- aJ")
        self.add(self.plog, [{"ts": T + 300, "win": "@9", "sid": "S9", "pct": 60, "etr": 30, "label": "x"}])
        self.assertEqual(self.etr(50, 360)["kids"], [{"who": "aK", "rem": 29.0}])
        # the child's own `agent-time etr` finds its task
        self.assertEqual(self.j("etr", "--pct", "70", "--sid", "S9", at=400, me={})["id"], "aK")
        # Mack's next prompt in the parent tab closes the parent's job, not the child's task
        self.hook(ev="auto_open", id="aJ2", ts=1000, level="job", sid="S1")
        self.run_at("list", at=1001)
        self.assertNotIn(("aK", "abandon"), {(x["id"], x["ev"]) for x in self.events()})
        # its own session's next prompt does
        self.hook(ev="auto_open", id="aK2", ts=2000, level="job", sid="S9", spawn="s-kid1", parent_sid="S1")
        self.run_at("list", at=2001)
        done = {x["id"]: x for x in self.events() if x["ev"] == "done"}
        self.assertIn("aK", done)
        self.assertRegex(self.run_at("list", at=2002).stdout, r"aK2\s+open\s+job .*<- aJ2")
        del tasks

    def test_spawn_id_alone_is_resolved_from_the_registry(self):
        self.spawn_meta("s-kid3", {"parent": {"session_id": "S1", "window": "@1"}, "child": {"window": "@9"},
                                   "turns": [{"n": 1, "sent_at": T, "status": "running"}]})
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", spawn="s-kid3")
        self.assertRegex(self.run_at("list", at=6).stdout, r"aK\s+open\s+job .*@9 <- aJ")

    def test_auto_continue_keeps_the_job_open(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_continue", ts=600, sid="S1", why=["tab-kids"])
        self.assertRegex(self.run_at("list", "--all", at=700).stdout, r"aJ\s+open")

    def test_the_job_learns_its_window_once(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(10, 30)
        self.etr(12, 60)
        labels = [x for x in self.events() if x["ev"] == "label" and x.get("win")]
        self.assertEqual([x["win"] for x in labels], ["@1"])

    def test_a_tab_childs_start_finds_the_parent_job_by_its_session(self):
        os.makedirs(os.path.join(self.home, ".claude", "sessions"))
        with open(os.path.join(self.home, ".claude", "sessions", "1.json"), "w") as f:
            json.dump({"sessionId": "S1", "tmux": "main:@1.0", "updatedAt": 1}, f)
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        kid = self.j("start", "deck", "--size", "M", at=10,
                     me={"win": "@7", "sid": "S7", "harness": "claude", "parent_win": "@1"})
        self.assertEqual((kid["parent"], kid["level"]), ("aJ", "job"))

    def test_typed_etr_is_a_sanity_anchor(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        e = self.etr(50, 30, "--typed", "100")      # agent-time says 12.5: under a quarter of 100
        self.assertAlmostEqual(e["etr"], math.sqrt(12.5 * 100), delta=0.2)
        self.assertTrue(e["blend"])
        ev = self.last_etr_event()
        self.assertEqual((ev["typed"], ev["agent_time"], ev["blend"]), (100, 12.5, True))
        self.assertEqual(e["kind"], "blend")
        e = self.etr(50, 40, "--typed", "30")       # inside x4: agent-time's own
        self.assertAlmostEqual(e["etr"], 12.5, delta=0.2)
        self.assertNotIn("blend", e)
        self.assertNotEqual(e["kind"], "blend")
        self.assertEqual(self.last_etr_event()["typed"], 30)

    def test_a_query_from_a_shell_is_no_checkpoint(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        n = len(self.events())
        r = self.j("etr", "--pct", "40", "--sid", "S1", at=300, me={}, log=False)
        self.assertEqual(r["id"], "aJ")
        self.assertEqual(len(self.events()), n)
        self.etr(40, 310)
        self.assertEqual([x["ev"] for x in self.events()[n:]], ["label", "label", "etr"])  # window, est, checkpoint

    # ── when a tab's task ends (2026-12-08: tab children never closed) ──

    def done_of(self, tid):
        d = [x for x in self.events() if x["ev"] == "done" and x["id"] == tid]
        return d[-1] if d else None

    def test_a_stop_with_nothing_out_closes_the_job_at_the_stop(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(10, 60)
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.run_at("list", at=700)
        self.assertIsNone(self.done_of("aJ"))  # inside the grace: a follow-up may still continue it
        self.assertRegex(self.run_at("list", at=700).stdout, r"aJ\s+open")
        self.run_at("list", at=600 + AT.END_GRACE_S + 1)
        d = self.done_of("aJ")
        self.assertEqual((d["ts"], d["why"]), (T + 600, "stop"))

    def test_macks_next_prompt_after_a_stop_closes_it_at_the_stop(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.hook(ev="auto_open", id="aJ2", ts=700, level="job", sid="S1")
        self.run_at("list", at=701)
        d = self.done_of("aJ")
        self.assertEqual((d["ts"], d["why"]), (T + 600, "stop"))

    def test_a_follow_up_inside_the_grace_continues_the_same_task(self):
        # a wake, a peer's message, or Mack typing "and also ..." after the stop
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.hook(ev="auto_reopen", id="aR", ts=900, sid="S1")
        self.run_at("list", at=600 + AT.END_GRACE_S + 60)
        self.assertIsNone(self.done_of("aJ"))
        self.assertNotIn("aR", {x.get("id") for x in self.events() if x["ev"] == "done"})
        self.hook(ev="auto_end", ts=1500, sid="S1", why="stop")
        self.run_at("list", at=1500 + AT.END_GRACE_S + 1)
        self.assertEqual(self.done_of("aJ")["ts"], T + 1500)

    def test_a_follow_up_after_the_grace_is_round_two_with_the_same_links(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", parent_sid="S1", win="@9")
        self.hook(ev="auto_end", ts=600, sid="S9", why="stop")
        self.run_at("list", at=600 + AT.END_GRACE_S + 1)
        self.assertEqual(self.done_of("aK")["why"], "stop")
        self.hook(ev="auto_reopen", id="aK2", ts=2000, sid="S9")  # the parent's follow-up
        out = self.run_at("list", at=2001).stdout
        self.assertRegex(out, r"aK2\s+open\s+job .*@9 <- aJ")
        self.assertEqual(self.j("etr", "--pct", "20", "--sid", "S9", at=2100, me={})["id"], "aK2")
        lab = self.run_at("show", "aK2", at=2101, expect=None).stdout
        self.assertNotIn("Traceback", lab)

    def test_session_end_closes_now(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(30, 300)
        self.hook(ev="auto_end", ts=400, sid="S1", why="session end")
        self.run_at("list", at=401)
        self.assertEqual(self.done_of("aJ")["why"], "session end")

    def test_a_gone_window_closes_its_task_at_its_last_sign_of_life(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.etr(30, 300)
        self.hook(ev="auto_open", id="aL", ts=450, level="job", sid="S2", win="@2")  # a tab known live
        late = 300 + AT.WINDOW_GONE_MIN_S + 60
        self.run_at("list", at=late)
        self.assertIsNone(self.done_of("aJ"))  # unknown windows: nothing closes
        self.windows = json.dumps(["@1", "@2"])
        self.run_at("list", at=late)
        self.assertIsNone(self.done_of("aJ"))  # still there
        self.windows = json.dumps(["@7"])
        self.run_at("list", at=late)
        self.assertIsNone(self.done_of("aJ"))  # a list without the live @2 is not Mack's server: trusted never
        self.windows = json.dumps([])
        self.run_at("list", at=late)
        self.assertIsNone(self.done_of("aJ"))  # empty: never
        self.windows = json.dumps(["@2"])
        self.run_at("list", at=300 + 30)
        self.assertIsNone(self.done_of("aJ"))  # gone, but reported 30 s ago: wait
        self.run_at("etr", "--pct", "50", "--sid", "S9", at=late, me={}, expect=1)  # etr never runs the pass
        self.assertIsNone(self.done_of("aJ"))
        self.run_at("list", at=late)
        d = self.done_of("aJ")
        self.assertEqual((d["ts"], d["why"]), (T + 300, "window gone"))
        self.assertIsNone(self.done_of("aL"))

    def test_the_window_list_comes_from_the_default_server_whatever_the_env(self):
        # A subagent with a private test server: $TMUX / $TMUX_TMPDIR point
        # elsewhere. The CLI must ask the default socket, without them.
        fake = os.path.join(self.tmp.name, "fakebin")
        os.makedirs(fake)
        rec = os.path.join(self.tmp.name, "tmux-args")
        with open(os.path.join(fake, "tmux"), "w") as f:
            f.write(f'#!/bin/sh\necho "$@ TMUX=${{TMUX:-}} TMUX_TMPDIR=${{TMUX_TMPDIR:-}}" >> {rec}\necho @2\n')
        os.chmod(os.path.join(fake, "tmux"), 0o755)
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aL", ts=400, level="job", sid="S2", win="@2")
        self.windows = None
        env = {"PATH": fake + ":" + os.environ.get("PATH", "/usr/bin:/bin"),
               "TMUX": "/tmp/private/x,1,0", "TMUX_TMPDIR": "/tmp/private"}
        self.run_at("list", at=500, extra_env=env)
        with open(rec) as f:
            call = f.read().strip()
        self.assertEqual(call, f"-S /private/tmp/tmux-{os.getuid()}/default list-windows -a -F #{{window_id}} "
                               "TMUX= TMUX_TMPDIR=")
        self.assertEqual(self.done_of("aJ")["why"], "window gone")

    def test_a_finished_tab_child_closes_only_through_its_end_and_grace(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.spawn_meta("s-kid5", {"parent": {"session_id": "S1", "window": "@1"}, "child": {"window": "@9"},
                                   "turns": [{"n": 1, "sent_at": T, "status": "done", "turn_end": T + 300}]})
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", spawn="s-kid5")
        self.run_at("list", at=300 + 3600)
        self.assertIsNone(self.done_of("aK"))  # the registry alone never closes it
        self.hook(ev="auto_end", ts=300, sid="S9", why="stop")
        self.run_at("list", at=300 + AT.WINDOW_GONE_MIN_S + 1)
        self.assertIsNone(self.done_of("aK"))  # inside the grace: a parent follow-up continues it
        self.run_at("list", at=300 + AT.END_GRACE_S + 1)
        d = self.done_of("aK")
        self.assertEqual((d["ts"], d["why"]), (T + 300, "child finished"))
        self.assertIsNone(self.done_of("aJ"))

    def test_a_peer_message_reopens_a_child_whose_registry_still_says_done(self):
        self.spawn_meta("s-kid6", {"parent": {"session_id": "S1"}, "child": {"window": "@9"},
                                   "turns": [{"n": 1, "sent_at": T, "status": "done", "turn_end": T + 300}]})
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", spawn="s-kid6")
        self.hook(ev="auto_end", ts=300, sid="S9", why="stop")
        self.hook(ev="auto_reopen", id="aR", ts=400, sid="S9", why=["prompt"])
        self.run_at("list", at=400 + AT.END_GRACE_S + 60)
        self.assertIsNone(self.done_of("aK"))

    # ── round 3: the reopen is decided by time, not by line order ──

    def test_a_wake_long_after_the_stop_is_round_two_even_if_nobody_ran_agent_time(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.hook(ev="auto_reopen", id="aR", ts=600 + 900, sid="S1", why=["prompt"])
        out = self.run_at("list", at=1501).stdout
        self.assertRegex(out, r"aR\s+open")
        d = self.done_of("aJ")
        self.assertEqual((d["ts"], d["why"]), (T + 600, "stop"))

    def test_a_lazy_done_written_after_an_in_grace_reopen_is_void(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.hook(ev="auto_reopen", id="aR", ts=700, sid="S1", why=["prompt"])
        self.hook(ev="done", id="aJ", ts=600, why="stop", active_s=600, trivial=False)  # the race
        self.assertRegex(self.run_at("list", at=800).stdout, r"aJ\s+open")
        self.assertEqual(self.j("etr", "--pct", "60", "--sid", "S1", at=900, me={})["id"], "aJ")
        # and the same when the done line came first
        self.hook(ev="auto_open", id="bJ", ts=0, level="job", sid="S2")
        self.hook(ev="auto_end", ts=600, sid="S2", why="stop")
        self.hook(ev="done", id="bJ", ts=600, why="stop", active_s=600, trivial=False)
        self.hook(ev="auto_reopen", id="bR", ts=700, sid="S2", why=["prompt"])
        self.assertRegex(self.run_at("list", at=800).stdout, r"bJ\s+open")

    def test_work_after_the_stop_without_a_reopen_cancels_the_end(self):
        # tmux-mcp restarted: the hooks forgot the end, the woken agent works
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.add(self.plog, [{"ts": T + 700, "sid": "S1", "pct": 70, "label": "x"}])
        self.run_at("list", at=600 + AT.END_GRACE_S + 1)
        self.assertIsNone(self.done_of("aJ"))
        self.assertEqual([x["why"] for x in self.events() if x["ev"] == "auto_reopen"], [["life"]])
        self.assertRegex(self.run_at("list", at=600 + AT.END_GRACE_S + 2).stdout, r"aJ\s+open")

    def test_a_report_long_after_the_stop_opens_round_two_and_lands_on_it(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        e = self.etr(30, 600 + 900)
        self.assertNotEqual(e["id"], "aJ")
        self.run_at("list", at=1600)
        self.assertEqual(self.done_of("aJ")["ts"], T + 600)
        # inside the grace the report just continues it
        self.hook(ev="auto_open", id="bJ", ts=0, level="job", sid="S2")
        self.hook(ev="auto_end", ts=600, sid="S2", why="stop")
        self.assertEqual(self.j("etr", "--pct", "40", "--sid", "S2", at=700, me={})["id"], "bJ")

    def test_a_background_task_finishing_continues_the_task_and_its_wait_is_not_work(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.run_at("list", at=600 + AT.END_GRACE_S + 1)  # closed at the stop meanwhile
        self.hook(ev="auto_reopen", id="aR", ts=2600, sid="S1", why=["bg"])  # a 2000 s sleep finished
        self.assertRegex(self.run_at("list", at=2601).stdout, r"aJ\s+open")
        d = self.j("done", "aJ", at=2700, me={"harness": "claude"})
        self.assertEqual(d["active_s"], 700)  # 0-600 and 2600-2700

    def test_a_session_resumed_in_another_window_moves_its_task(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aL", ts=0, level="job", sid="S2", win="@2")
        self.etr(10, 60)
        self.j("etr", "--pct", "20", "--sid", "S1", "--win", "@5", at=300, me={})
        wins = [x["win"] for x in self.events() if x["ev"] == "label" and x["id"] == "aJ" and x.get("win")]
        self.assertEqual(wins[-1], "@5")
        self.j("etr", "--pct", "20", "--sid", "S2", "--win", "@2", at=500, me={})
        self.windows = json.dumps(["@2", "@5"])
        self.run_at("list", at=550)
        self.assertIsNone(self.done_of("aJ"))

    def test_the_pace_floor_holds_after_the_correction_and_a_blend(self):
        mu, sd = math.log(3), 0.6
        fl = AT.pace_floor(50, 0, 10, 0)
        self.assertAlmostEqual(fl, 10 / 1.5, delta=1e-9)
        self.assertGreaterEqual(AT.remaining(mu, sd, 10, 50, 0.5)[0], fl - 1e-9)
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.etr(5, 10)
        e = self.etr(50, 600, "--typed", "0.1")
        self.assertTrue(e.get("blend"))
        self.assertGreaterEqual(e["etr"], 6.6)

    def test_a_bare_query_writes_nothing_not_even_a_lazy_close(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_end", ts=600, sid="S1", why="stop")
        self.hook(ev="auto_open", id="bJ", ts=0, level="job", sid="S2")
        n = len(self.events())
        self.run_at("etr", "--pct", "40", "--sid", "S2", at=600 + AT.END_GRACE_S + 60, me={}, log=False)
        self.assertEqual(len(self.events()), n)

    def test_checkpoints_waiting_on_children_do_not_teach_the_correction(self):
        os.environ["AGENT_TIME_NOW"] = str(T)
        try:
            mk = lambda kids: {"status": "done", "ts": T, "end": {"active_s": 600, "checks": [
                {"v": AT.ETR_V, "raw": 2.0, "actual_rem": 30.0, "kids": kids}]}}
            self.assertEqual(AT.etr_correction({i: mk(True) for i in range(50)})[0], 1.0)
            self.assertGreater(AT.etr_correction({i: mk(False) for i in range(50)})[0], 1.0)
        finally:
            del os.environ["AGENT_TIME_NOW"]

    def test_a_finished_child_no_longer_holds_the_parent_and_has_no_floor(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", parent_sid="S1", win="@9")
        self.hook(ev="auto_open", id="aL", ts=6, level="job", sid="S8", parent_sid="S1", win="@8")
        self.add(self.plog, [{"ts": T + 300, "win": "@9", "sid": "S9", "pct": 90, "etr": 0.5, "label": "x"},
                             {"ts": T + 300, "win": "@8", "sid": "S8", "pct": 60, "etr": 20, "label": "y"}])
        e = self.etr(50, 360)
        self.assertEqual(sorted((k["who"], k["rem"]) for k in e["kids"]), [("aK", 0.0), ("aL", 19.0)])
        self.hook(ev="auto_end", ts=400, sid="S8", why="stop")
        e = self.etr(50, 420)
        self.assertEqual([k["who"] for k in e["kids"]], ["aK"])


class SilentChildren(Base):
    """2026-12-17: a subagent that never calls progress() logged no ETR, so it
    dropped out of its parent's remaining time. An open child with no logged
    ETR at all now counts by its own model estimate (conditioned on its active
    time, no pct: model only); children that log one are unchanged."""

    hook = Auto.hook
    etr = Continuity.etr
    last_etr_event = Continuity.last_etr_event

    def setUp(self):
        super().setUp()
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")

    def unit(self, aid, tid, ts=10):
        self.hook(ev="auto_open", id=tid, ts=ts, level="unit", sid="S1", agent_id=aid,
                  agent_type="general-purpose", desc="", round=1)

    def own_model_etr(self, tid, at):
        # the child's own answer with no pct: what it would say if it reported
        return self.j("etr", tid, at=at, me={}, log=False)["etr"]

    def test_remaining_with_no_pct_is_the_model_alone(self):
        for el in (0.0, 3.0, 400.0):
            r, raw, model = AT.remaining(math.log(10), 0.9, el, None, 1.3)
            self.assertAlmostEqual(raw, model)
            self.assertAlmostEqual(model, max(AT.cond_mean_remaining(math.log(10), 0.9, el), 0.05))
            self.assertAlmostEqual(r, raw * 1.3)

    def test_a_silent_running_subagent_counts_by_its_own_estimate(self):
        self.unit("k1", "aU1")
        want = self.own_model_etr("aU1", 600)
        self.assertGreater(want, 0)
        n = len(self.events())
        e = self.etr(40, 600, "--until", "70")
        [k] = e["kids"]
        self.assertEqual((k["who"], k.get("model")), ("aU1", True))
        self.assertAlmostEqual(k["rem"], want, delta=0.11)
        self.assertAlmostEqual(e["etr"], max(e["own"], k["rem"] + e["own"] * 30 / 60), delta=0.2)
        ev = self.last_etr_event()
        self.assertEqual(ev["kids"][0]["model"], True)
        # the parent's report writes nothing for the child (no label with an est)
        self.assertEqual([x for x in self.events()[n:] if x.get("id") == "aU1"], [])
        # a bare query writes nothing at all
        n = len(self.events())
        self.run_at("etr", "--pct", "40", "--sid", "S1", at=620, me={}, log=False)
        self.assertEqual(len(self.events()), n)

    def test_a_child_that_logs_an_etr_is_unchanged(self):
        self.unit("k1", "aU1")
        self.unit("k2", "aU2")
        self.add(self.plog, [{"ts": T + 600, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])
        e = self.etr(40, 660, "--until", "70")
        kids = {k["who"]: k for k in e["kids"]}
        self.assertEqual(kids["aU1"], {"who": "aU1", "rem": 19.0})  # its own number, run down; no model mark
        self.assertTrue(kids["aU2"]["model"])                        # the silent one beside it

    def test_a_stale_logged_etr_still_says_nothing(self):
        self.unit("k1", "aU1")
        self.add(self.plog, [{"ts": T + 600, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])
        e = self.etr(40, 660 + int(2.5 * 3600), "--until", "70")
        self.assertNotIn("kids", e)  # not replaced by a model guess

    def test_a_finished_child_contributes_nothing(self):
        self.unit("k1", "aU1")
        self.assertEqual([k["who"] for k in self.etr(40, 300)["kids"]], ["aU1"])
        self.hook(ev="auto_close", ts=400, sid="S1", agent_id="k1", calls=20)
        self.run_at("list", at=401)
        e = self.etr(40, 600, "--until", "70")
        self.assertNotIn("kids", e)

    def test_a_silent_child_with_no_usable_estimate_does_not_crash(self):
        self.unit("k1", "aU1")
        self.hook(ev="label", id="aU1", ts=11, est={"p50": 5})  # no mu/sigma
        e = self.etr(40, 600, "--until", "70")
        self.assertNotIn("kids", e)  # says nothing, as before; the parent still answers
        self.assertGreater(e["etr"], 0)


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


def iso_local(s):
    from datetime import datetime, timezone, timedelta
    return datetime.fromtimestamp(T + s, timezone(timedelta(hours=-8))).isoformat()


class SleepAndPause(Base):
    """2026-12-09: a job 12h41 old and a tab child 10h37 old on 1h estimates,
    the lid shut for ~10 h of it and the agents paused by the pause key."""

    def pause(self, a, b=None, sids=("S1",), mode="resume"):
        p = os.path.join(self.tmp.name, "pause", "log")
        os.makedirs(os.path.dirname(p), exist_ok=True)
        tg = [{"session_id": s, "window_id": "@" + s[1:], "result": "sent"} for s in sids]
        rows = [{"ts": iso_local(a), "mode": "pause", "targets": tg}]
        if b is not None:
            rows.append({"ts": iso_local(b), "mode": mode, "paused_at": iso_local(a), "targets": tg})
        self.add(p, rows)

    def fake_mac_vitals(self, gaps):
        d = os.path.join(self.home, ".local", "bin")
        os.makedirs(d, exist_ok=True)
        body = json.dumps({"events": [{"type": "gap", "start": T + a, "end": T + b} for a, b in gaps]})
        p = os.path.join(d, "mac-vitals")
        with open(p, "w") as f:
            f.write("#!/bin/sh\ncat <<'EOF'\n" + body + "\nEOF\n")
        os.chmod(p, 0o755)

    def test_sleep_is_found_without_mac_vitals_on_path(self):
        # tmux-mcp runs agent-time with PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:...
        # (no ~/.local/bin): mac-vitals must still be found. Two chained gaps
        # (a dark wake's sample at 5000): the lead only before the first.
        self.fake_mac_vitals([(1000, 5000), (5000, 9000)])
        env = {"AGENT_TIME_SLEEP": None, "PATH": "/usr/bin:/bin"}
        self.me = {"harness": "claude"}
        tid = self.j("start", "u", "--level", "unit", "--size", "S", extra_env=env)["id"]
        d = self.j("done", tid, at=10000, extra_env=env)
        self.assertEqual(d["sleep_s"], 9000 - 1000 - AT.SLEEP_LEAD_S)
        self.assertEqual(d["active_s"], 10000 - d["sleep_s"])

    def test_one_etr_asks_mac_vitals_once(self):
        # A stopped unit two days back (its revive window asks for sleep in
        # load_tasks), then measure asks again: one call covers both (each
        # ~55 ms of a 450 ms budget). (The live miss, 2026-12-21, was the
        # cache ending at the exact now() while the clock moves on; the
        # frozen test clock cannot show that one: now() + 60 covers it.)
        self.fake_mac_vitals([(1000, 5000)])
        p = os.path.join(self.home, ".local", "bin", "mac-vitals")
        count = os.path.join(self.tmp.name, "mv-calls")
        with open(p) as f:
            body = f.read()
        with open(p, "w") as f:
            f.write(body.replace("#!/bin/sh\n", f"#!/bin/sh\necho x >> '{count}'\n", 1))
        D = 2 * 86400
        self.hook(ev="auto_open", id="aU0", ts=0, level="unit", sid="S0", agent_id="k0", agent_type="x", desc="", round=1)
        self.hook(ev="abandon", id="aU0", ts=100, reason="stopped: quiet", stopped=True)
        self.hook(ev="auto_open", id="aJ", ts=D, level="job", sid="S1", win="@1")
        self.j("etr", "--pct", "40", "--sid", "S1", "--win", "@1", at=D + 300, me={},
               extra_env={"AGENT_TIME_SLEEP": None, "PATH": "/usr/bin:/bin"})
        with open(count) as f:
            self.assertEqual(len(f.read().split()), 1)

    def test_a_paused_night_is_not_work(self):
        # A tab child's turn the PAUSE (at 1700) never ended: its turn line
        # runs 0-37700 across the night; mac-vitals saw no sleep (the lid
        # stayed open). RESUME at 37000. A subagent of it, opened at 100,
        # stopped at 37500, is measured by wall clock.
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aU1", ts=100, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.hook(ev="auto_close", ts=37500, sid="S1", agent_id="k1", calls=30)
        self.turn(0, 37700)
        self.pause(1700, 37000)
        e = self.j("etr", "--pct", "80", "--sid", "S1", "--win", "@1", at=37600, me={})
        self.assertAlmostEqual(e["elapsed"], (1700 + 600) / 60, delta=0.1)  # not ~10 h
        self.hook(ev="auto_end", ts=37700, sid="S1", why="session end")
        self.run_at("list", at=37701)
        done = {x["id"]: x for x in self.events() if x["ev"] == "done"}
        self.assertEqual((done["aJ"]["active_s"], done["aJ"]["pause_s"]), (2400, 35300))
        self.assertEqual((done["aU1"]["active_s"], done["aU1"]["pause_s"]), (37400 - 35300, 35300))

    def test_list_age_counts_awake_unpaused_time(self):
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", win="@1", desc="x", features={"size": "S"})
        self.turn(0, 600)
        self.pause(600, 30600)
        self.sleep = [[T + 1000, T + 20000]]
        out = self.run_at("list", at=31200).stdout
        # 31200 s wall; awake and unpaused: 0-600 and 30600-31200 = 20m
        self.assertRegex(out, r"tJ\s+open .* 20m \(8h40 wall\) ago")
        # a pause never resumed (voided) ends at the session's next sign of work
        self.pause(40000)
        self.add(self.plog, [{"ts": T + 43000, "win": "@1", "sid": "S1", "pct": 5, "etr": 9, "label": "x"}])
        # 0-600, 30600-40000, 43000-43600 = 10600 s
        self.assertRegex(self.run_at("list", at=43600).stdout, r"tJ\s+open .* 2h57 \(12h07 wall\) ago")

    def test_a_childs_etr_does_not_run_down_or_go_stale_while_asleep(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.add(self.plog, [{"ts": T + 600, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])
        self.sleep = [[T + 700, T + 700 + 8 * 3600]]
        e = self.j("etr", "--pct", "40", "--sid", "S1", "--until", "70", at=700 + 8 * 3600 + 60, me={})
        self.assertEqual(e["kids"], [{"who": "aU1", "rem": 17.3}])  # 160 awake s since, not 8 h


class StoppedSubagents(Base):
    """2026-12-09: a reviewer killed at a pause (TaskStop: no SubagentStop)
    was still an open unit 10 h later, holding up its parent's numbers."""

    def transcript(self, aid, mtime, sid="S1"):
        d = os.path.join(self.tmp.name, "projects", "-proj", sid, "subagents")
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, f"agent-{aid}.jsonl")
        with open(p, "a") as f:
            f.write("{}\n")
        os.utime(p, (T + mtime, T + mtime))
        return p

    def setUp(self):
        super().setUp()
        # (an explicit job: an auto one would close as idle over the long gaps here)
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", desc="x", features={"size": "M"})
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="Review the diff", round=1)
        self.add(self.plog, [{"ts": T + 300, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 10, "relayed": True}])

    def ev_of(self, tid):
        return [x for x in self.events() if x.get("id") == tid and x["ev"] in ("done", "abandon")]

    def test_a_quiet_subagent_is_abandoned_as_stopped(self):
        self.transcript("k1", 320)
        self.run_at("list", at=320 + AT.UNIT_QUIET_S + 60)
        [ab] = self.ev_of("aU1")
        self.assertEqual((ab["ev"], ab["stopped"], ab["ts"]), ("abandon", True, T + 320))
        # no longer one of the parent's children, and never a training record
        e = self.j("etr", "--pct", "50", "--sid", "S1", "--until", "80", at=320 + AT.UNIT_QUIET_S + 120, me={})
        self.assertNotIn("kids", e)
        self.assertEqual(self.j("estimate", "--level", "unit", at=4000)["estimate"]["support"], 0)

    def test_a_slow_subagent_writing_its_transcript_stays_open(self):
        self.transcript("k1", 320 + AT.UNIT_QUIET_S)  # still writing: a long tool call's result just landed
        self.run_at("list", at=320 + AT.UNIT_QUIET_S + 60)
        self.assertEqual(self.ev_of("aU1"), [])
        # quiet only while the lid was shut: still open
        self.transcript("k1", 400)
        self.sleep = [[T + 500, T + 500 + 10 * 3600]]
        self.run_at("list", at=500 + 10 * 3600 + 60)
        self.assertEqual(self.ev_of("aU1"), [])

    def test_a_weekend_asleep_does_not_run_out_the_revive_window(self):
        # Seen last at 320, the lid shut 400 .. 400+30 h, then a long quiet
        # nested wait: abandoned as stopped (ts 320, >24 h of wall time ago).
        # When its transcript is written again it is revived, as within a day.
        z = 400 + 30 * 3600
        self.transcript("k1", 320)
        self.sleep = [[T + 400, T + z]]
        self.run_at("list", at=z + AT.UNIT_QUIET_S + 60)
        [ab] = self.ev_of("aU1")
        self.assertEqual((ab["ev"], ab["stopped"], ab["ts"]), ("abandon", True, T + 320))
        self.transcript("k1", z + AT.UNIT_QUIET_S + 600)
        self.hook(ev="etr", id="tJ", ts=z + 100, etr=30, pct=40)  # the parent reported after waking
        self.run_at("etr", "--pct", "50", "--sid", "S1", "--until", "80", at=z + AT.UNIT_QUIET_S + 700, me={})
        self.assertTrue(any(x["ev"] == "revive" and x["id"] == "aU1" for x in self.events()))

    def test_without_a_transcript_the_bound_is_longer(self):
        self.run_at("list", at=300 + AT.UNIT_QUIET_S + 60)
        self.assertEqual(self.ev_of("aU1"), [])
        self.run_at("list", at=300 + AT.UNIT_QUIET_NOTX_S + 60)
        self.assertEqual(self.ev_of("aU1")[0]["ev"], "abandon")

    def test_the_reporting_subagent_is_never_closed_under_itself(self):
        self.transcript("k1", 300)
        e = self.j("etr", "--pct", "60", "--sid", "S1", "--agent-id", "k1", at=300 + AT.UNIT_QUIET_S + 60, me={})
        self.assertEqual(e["id"], "aU1")

    def test_a_late_subagentstop_revives_and_measures_it(self):
        self.transcript("k1", 320)
        self.run_at("list", at=320 + AT.UNIT_QUIET_S + 60)
        self.hook(ev="auto_close", ts=320 + AT.UNIT_QUIET_S + 100, sid="S1", agent_id="k1", calls=20)
        self.run_at("list", at=320 + AT.UNIT_QUIET_S + 200)
        evs = self.ev_of("aU1")
        self.assertEqual([x["ev"] for x in evs], ["abandon", "done"])
        self.assertEqual(evs[1]["active_s"], 320 + AT.UNIT_QUIET_S + 100 - 10)

    def test_a_round_resumed_without_a_stop_was_stopped_not_finished(self):
        # killed at 22:22, resumed (SendMessage: round 2) 10 h later
        self.hook(ev="auto_open", id="aU2", ts=36000, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="Review the diff", round=2)
        self.hook(ev="auto_close", ts=36300, sid="S1", agent_id="k1", calls=10)
        self.run_at("list", at=36400)
        self.assertEqual([x["ev"] for x in self.ev_of("aU1")], ["abandon"])
        self.assertEqual(self.ev_of("aU1")[0]["reason"], "stopped: resumed without a SubagentStop")
        self.assertEqual(self.ev_of("aU2")[0]["active_s"], 300)  # the resumed round is measured

    def test_an_old_done_of_a_resumed_round_is_voided(self):
        # what the live log holds: the killed round measured as 10 h of work
        self.hook(ev="auto_open", id="aU2", ts=36000, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="Review the diff", round=2)
        self.hook(ev="done", id="aU1", ts=36000, auto=True, why="resumed", active_s=35990, trivial=False)
        self.run_at("list", at=36100)
        self.assertEqual([x["ev"] for x in self.ev_of("aU1")], ["done", "abandon"])
        self.assertEqual(self.j("estimate", "--level", "unit", at=36200)["estimate"]["support"], 0)


class OneJobPerTab(Base):
    """2026-12-08: the orchestrator tab @2 ran `agent-time start` for each new
    ask inside one long job; ten jobs were open at once in one tab."""

    def test_start_while_a_described_job_is_open_closes_it_first(self):
        me = {"harness": "claude", "sid": "S1", "win": "@1"}
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.turn(0, 2000)
        self.assertEqual(self.j("start", "first ask", "--size", "S", at=5, me=me)["id"], "aJ")
        self.hook(ev="auto_open", id="aU1", ts=100, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.hook(ev="auto_continue", ts=900, sid="S1", why=["subagents"])  # Mack's next ask, mid-task
        b = self.j("start", "second ask", "--size", "S", at=1000, me=me)
        self.assertNotEqual(b["id"], "aJ")
        out = self.run_at("list", "--all", at=1001).stdout
        self.assertRegex(out, r"aJ\s+done")
        self.assertEqual(len([ln for ln in out.splitlines() if " open " in ln and " job " in ln]), 1)
        done = [x for x in self.events() if x["ev"] == "done" and x["id"] == "aJ"][0]
        self.assertEqual((done["why"], done["ts"], done["active_s"]), ("next task", T + 1000, 1000))
        # its subagent still out now belongs to the new job (its ETR waits on it)
        self.assertRegex(out, rf"aU1\s+open .*<- {b['id']}")
        self.assertNotIn(("aU1", "abandon"), {(x.get("id"), x["ev"]) for x in self.events()})
        self.assertEqual(self.j("etr", "--pct", "10", "--sid", "S1", at=1100, me={})["id"], b["id"])

    def test_a_stacked_log_resolves_at_load(self):
        for i, at in enumerate((0, 600, 1200)):
            self.hook(ev="start", id=f"t{i}", ts=at, level="job", sid="S1", win="@1", desc=f"ask {i}",
                      features={"size": "S"})
        self.turn(0, 1500)
        out = self.run_at("list", at=1300).stdout
        self.assertEqual([ln.split()[0] for ln in out.splitlines()], ["t2"])
        done = {x["id"]: x for x in self.events() if x["ev"] == "done"}
        self.assertEqual((done["t0"]["ts"], done["t1"]["ts"]), (T + 600, T + 1200))

    def test_old_lazy_closes_of_stacked_jobs_are_redone(self):
        # The live log of 2026-12-09: every stacked job was closed at the
        # tab's last stop, each "done" with hours of the later tasks in it.
        for i, at in enumerate((0, 600)):
            self.hook(ev="start", id=f"t{i}", ts=at, level="job", sid="S1", win="@1", desc=f"ask {i}",
                      features={"size": "S"})
        self.turn(0, 1500)
        for i in range(2):
            self.hook(ev="done", id=f"t{i}", ts=1500, auto=True, why="stop", active_s=1500 - 600 * i, trivial=False)
        self.run_at("list", at=1600)
        tasks = None
        os.environ["AGENT_TIME_DIR"], old = self.state, os.environ.get("AGENT_TIME_DIR")
        try:
            os.environ["AGENT_TIME_SLEEP"] = ""
            tasks = AT.load_tasks(finalize_budget=0)
        finally:
            os.environ.pop("AGENT_TIME_SLEEP", None)
            if old is None:
                os.environ.pop("AGENT_TIME_DIR")
            else:
                os.environ["AGENT_TIME_DIR"] = old
        self.assertEqual((tasks["t0"]["end"]["why"], tasks["t0"]["end"]["active_s"]), ("next task", 600))
        self.assertEqual((tasks["t1"]["end"]["why"], tasks["t1"]["end"]["active_s"]), ("stop", 900))

    def test_other_tabs_jobs_are_untouched(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", parent_sid="S1", win="@9")
        self.j("start", "x", "--size", "S", at=10, me={"harness": "claude", "sid": "S1"})
        self.j("start", "y", "--size", "S", at=20, me={"harness": "claude", "sid": "S1"})
        self.assertRegex(self.run_at("list", at=30).stdout, r"aK\s+open")


class ReviewRound1(Base):
    """One test per finding of the review of the sleep/pause/stopped/stacked
    fixes (2026-12-10)."""

    pause = SleepAndPause.pause
    transcript = StoppedSubagents.transcript

    def pause_rows(self, rows):
        p = os.path.join(self.tmp.name, "pause", "log")
        os.makedirs(os.path.dirname(p), exist_ok=True)
        self.add(p, rows)

    def done_of(self, tid):
        return [x for x in self.events() if x["ev"] == "done" and x["id"] == tid][-1]

    # 1. pause matching
    def test_a_resume_naming_nobody_ends_no_pause_and_a_late_stamp_still_matches(self):
        tg = [{"session_id": "S1", "window_id": "@1", "result": "sent"}]
        self.pause_rows([
            {"ts": iso_local(1000), "mode": "pause", "targets": tg},
            {"ts": iso_local(3000), "mode": "resume", "message": "nothing is paused", "targets": []},
            # paused_at stamped a second after the pause line's ts
            {"ts": iso_local(30000), "mode": "resume", "paused_at": iso_local(1001), "targets": tg}])
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", win="@1", desc="x", features={"size": "S"})
        self.turn(0, 31000)  # one turn line across it all: only the pause cuts it
        self.hook(ev="auto_end", ts=31000, sid="S1", why="session end")
        self.run_at("list", at=31001)
        d = self.done_of("tJ")
        self.assertEqual((d["active_s"], d["pause_s"]), (1000 + 1000, 29000))

    def test_wake_turns_end_a_pause_nobody_resumed(self):
        # the reviewer's scenario: no RESUME line for this press (a later
        # "nothing to resume" one); 4 h of real turns after it
        tg = [{"session_id": "S1", "window_id": "@1", "result": "sent"}]
        self.pause_rows([{"ts": iso_local(1000), "mode": "pause", "targets": tg},
                         {"ts": iso_local(40000), "mode": "resume", "targets": []}])
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", win="@1", desc="x", features={"size": "S"})
        self.turn(0, 1100)
        self.turn(20000, 34400, mack=False)
        self.hook(ev="auto_end", ts=34400, sid="S1", why="session end")
        self.run_at("list", at=34401)
        d = self.done_of("tJ")
        self.assertEqual((d["active_s"], d["pause_s"]), (1100 + 14400, 0))

    def test_a_window_only_pause_never_resumed_is_not_forever(self):
        self.pause_rows([{"ts": iso_local(100), "mode": "pause",
                          "targets": [{"window_id": "@5", "result": "sent"}]}])
        me = {"win": "@5", "harness": "claude"}  # no session known
        tid = self.j("start", "x", "--size", "S", at=0, me=me)["id"]
        d = self.j("done", tid, at=3600, me=me)
        self.assertEqual((d["active_s"], d["pause_s"]), (3600, 0))

    # 2. a tab child's next job stays a tab child's
    def test_a_tab_childs_new_job_survives_the_parents_close(self):
        kid = {"win": "@9", "sid": "S9", "harness": "claude"}  # no parent_win known to it
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aK", ts=5, level="job", sid="S9", parent_sid="S1", win="@9")
        self.assertEqual(self.j("start", "a", "--size", "S", at=10, me=kid)["id"], "aK")
        self.hook(ev="auto_continue", ts=300, sid="S9", why=["mid-turn"])  # a new ask reaches the child
        b = self.j("start", "b", "--size", "S", at=310, me=kid)["id"]
        self.assertNotEqual(b, "aK")
        self.hook(ev="auto_open", id="aJ2", ts=1000, level="job", sid="S1")  # the parent's job closes
        out = self.run_at("list", at=1001).stdout
        self.assertNotIn((b, "abandon"), {(x.get("id"), x["ev"]) for x in self.events()})
        self.assertRegex(out, rf"{b}\s+open\s+job .*<- aJ")

    # 3. a repeated start describes the job again unless Mack asked since
    def test_a_repeated_start_relabels_without_a_new_prompt(self):
        me = {"harness": "claude", "sid": "S1", "win": "@1"}
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.turn(0, 2000)
        self.assertEqual(self.j("start", "A", "--size", "S", at=5, me=me)["id"], "aJ")
        self.j("etr", "--pct", "30", "--sid", "S1", "--win", "@1", at=600, me={})
        again = self.j("start", "A, sized properly", "--kind", "implement", "--size", "M", at=900, me=me)
        self.assertEqual((again["id"], again["relabeled"]), ("aJ", True))
        self.assertNotIn(("aJ", "done"), {(x.get("id"), x["ev"]) for x in self.events()})
        e = self.j("etr", "--pct", "40", "--sid", "S1", "--win", "@1", at=1200, me={})
        self.assertEqual(e["id"], "aJ")
        self.assertAlmostEqual(e["elapsed"], 20.0, delta=0.1)  # its elapsed time kept
        self.assertRegex(self.run_at("list", at=1201).stdout, r"aJ\s+open\s+job\s+implement\s+M\s.*A, sized properly")
        # an old log's raw repeated start is an alias of the job it relabeled
        self.hook(ev="start", id="tOld", ts=1300, level="job", sid="S1", win="@1", desc="A again",
                  features={"size": "M"})
        self.assertEqual(self.j("etr", "tOld", "--pct", "50", at=1400, me={})["id"], "aJ")
        self.assertEqual(self.run_at("list", at=1401).stdout.count(" open "), 1)

    # 4. a report revives a unit abandoned as stopped
    def test_a_quiet_subagents_own_report_revives_it(self):
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", desc="x", features={"size": "M"})
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.transcript("k1", 20)
        self.run_at("list", at=20 + AT.UNIT_QUIET_S + 60)
        self.assertEqual([x["ev"] for x in self.events() if x.get("id") == "aU1"], ["auto_open", "abandon"])
        e = self.j("etr", "--pct", "60", "--sid", "S1", "--agent-id", "k1", at=2000, me={})
        self.assertEqual(e["id"], "aU1")
        self.assertIn(("aU1", "revive"), {(x.get("id"), x["ev"]) for x in self.events()})
        self.hook(ev="auto_close", ts=2400, sid="S1", agent_id="k1", calls=20)
        self.run_at("list", at=2401)
        self.assertEqual(self.done_of("aU1")["active_s"], 2390)  # its whole span

    def test_a_relayed_report_in_the_log_revives_it_too(self):
        self.hook(ev="start", id="tJ", ts=0, level="job", sid="S1", desc="x", features={"size": "M"})
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.run_at("list", at=10 + AT.UNIT_QUIET_NOTX_S + 60)
        self.add(self.plog, [{"ts": T + AT.UNIT_QUIET_NOTX_S + 100, "sid": "S1", "agent_id": "k1", "pct": 70,
                              "etr": 3, "relayed": True}])
        out = self.run_at("list", at=AT.UNIT_QUIET_NOTX_S + 200).stdout
        self.assertRegex(out, r"aU1\s+open")
        e = self.j("etr", "--pct", "50", "--sid", "S1", "--until", "80", at=AT.UNIT_QUIET_NOTX_S + 220, me={})
        self.assertEqual([k["who"] for k in e["kids"]], ["aU1"])

    # 5. a slow mac-vitals costs one short wait per run, on the etr path
    def test_a_hung_mac_vitals_is_asked_once_and_briefly(self):
        d = os.path.join(self.home, ".local", "bin")
        os.makedirs(d, exist_ok=True)
        count = os.path.join(self.tmp.name, "mv-calls")
        with open(os.path.join(d, "mac-vitals"), "w") as f:
            f.write(f"#!/bin/sh\necho x >> '{count}'\nexec sleep 3\n")
        os.chmod(os.path.join(d, "mac-vitals"), 0o755)
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        for k in ("k1", "k2", "k3"):
            self.hook(ev="auto_open", id="aU" + k, ts=10, level="unit", sid="S1", agent_id=k,
                      agent_type="general-purpose", desc="", round=1)
            self.add(self.plog, [{"ts": T + 300, "sid": "S1", "agent_id": k, "pct": 30, "etr": 9, "relayed": True}])
        import time as _t
        t0 = _t.monotonic()
        e = self.j("etr", "--pct", "40", "--sid", "S1", "--until", "70", at=400, me={},
                   extra_env={"AGENT_TIME_SLEEP": None, "PATH": "/usr/bin:/bin"})
        took = _t.monotonic() - t0
        self.assertEqual(len(e["kids"]), 3)  # answered, with no sleep known
        with open(count) as f:
            self.assertEqual(len(f.read().split()), 1)
        self.assertLess(took, 1.5)


class Codex(Base):
    """Codex tabs: the hooks stamp harness "codex" on their lines (tmux-mcp,
    codex-progress-hook); a thread the hooks never saw is measured from its
    rollout. Lines without a harness stay Claude's."""
    THREAD = "01a23cf1-1748-7341-979b-df9195afa70d"

    def loaded(self, **env):
        keep = dict(os.environ)
        os.environ.update({"AGENT_TIME_DIR": self.state, "AGENT_PROGRESS_LOG": self.plog,
                           "AGENT_PROGRESS_COMPLIANCE": self.clog, "AGENT_TIME_NOW": str(T + 5000),
                           "AGENT_TIME_SLEEP": "[]", "AGENT_TIME_WINDOWS": "",
                           "AGENT_TIME_PAUSE_LOG": os.path.join(self.tmp.name, "pause", "log"),
                           "CODEX_HOME": os.path.join(self.tmp.name, "codex"), **env})
        try:
            AT._RJ.clear()
            AT._CODEX_TURNS.clear()
            return AT.load_tasks(finalize_budget=0)
        finally:
            os.environ.clear()
            os.environ.update(keep)

    def test_codex_lines_carry_their_harness_old_lines_stay_claude(self):
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid=self.THREAD, harness="codex")
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid=self.THREAD, agent_id="k1", round=1,
                  harness="codex")
        self.hook(ev="auto_open", id="aJ2", ts=0, level="job", sid="S2")
        self.hook(ev="auto_open", id="aU2", ts=10, level="unit", sid="S2", agent_id="k2", round=1)
        t = self.loaded()
        self.assertEqual(t["aJ1"]["features"].get("harness"), "codex")
        self.assertEqual(t["aU1"]["features"]["harness"], "codex")
        self.assertNotIn("harness", t["aJ2"]["features"])
        self.assertEqual(t["aU2"]["features"]["harness"], "claude")
        self.assertIn("H=codex", AT.task_keys(t["aJ1"]))

    def rollout(self, rows):
        d = os.path.join(self.tmp.name, "codex", "sessions", "2026", "12", "03")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, f"rollout-2026-12-03T09-26-02-{self.THREAD}.jsonl"), "w") as f:
            for r in rows:
                f.write(json.dumps(r) + "\n")

    @staticmethod
    def iso(at):
        import datetime
        return datetime.datetime.fromtimestamp(T + at, datetime.timezone.utc).isoformat().replace("+00:00", "Z")

    def ev(self, at, kind, **pl):
        return {"timestamp": self.iso(at), "type": "event_msg", "payload": {"type": kind, **pl}}

    def user(self, at, text):
        return {"timestamp": self.iso(at), "type": "response_item",
                "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}}

    def test_rollout_turns_when_the_hooks_saw_nothing(self):
        self.rollout([
            {"timestamp": self.iso(0), "type": "session_meta", "payload": {"id": self.THREAD}},
            self.ev(0, "task_started", turn_id="u1", turn_attribution={"turn_trigger": "user"}),
            self.user(1, "<environment_context>x</environment_context>"),
            self.user(1, "fix the thing"),
            self.ev(300, "task_complete", turn_id="u1", completed_at=T + 300),
            self.ev(400, "task_started", turn_id="u2", turn_attribution={"turn_trigger": "queue"}),
            self.ev(460, "task_complete", turn_id="u2", completed_at=T + 460),
            self.ev(470, "task_started", turn_id="q2", turn_attribution={"turn_trigger": "queue"}),
            self.user(471, "[message from @peer] queued"),
            self.ev(480, "task_complete", turn_id="q2", completed_at=T + 480),
            self.ev(485, "task_started", turn_id="x2", turn_attribution={"turn_trigger": "exec"}),
            self.ev(490, "task_complete", turn_id="x2", completed_at=T + 490),
            self.ev(500, "task_started", turn_id="u3", turn_attribution={"turn_trigger": "user"}),
            self.user(501, "[message from @peer] hi"),
            self.ev(520, "turn_aborted", turn_id="u3", reason="interrupted"),
            self.ev(600, "task_started", turn_id="u4", turn_attribution={"turn_trigger": "user"}),
            self.user(601, "go on"),
            self.ev(700, "token_count"),  # interrupted, never closed: ends at its last line
        ])
        os.environ["CODEX_HOME"] = os.path.join(self.tmp.name, "codex")
        try:
            AT._CODEX_TURNS.clear()
            AT._RJ.clear()
            turns = AT.session_turns(self.THREAD)
        finally:
            del os.environ["CODEX_HOME"]
        self.assertEqual([(x["s"] - T, x["e"] - T, x["mack"]) for x in turns],
                         # a queued turn is Mack's unless its message is a peer's; exec is not his
                         [(0, 300, True), (400, 460, True), (470, 480, False), (485, 490, False),
                          (500, 520, False), (600, 700, True)])
        # a hook-seen thread: the compliance lines win, the rollout is not read
        self.turn(0, 900, sid=self.THREAD)
        os.environ.update(CODEX_HOME=os.path.join(self.tmp.name, "codex"), AGENT_PROGRESS_COMPLIANCE=self.clog)
        try:
            AT._RJ.clear()
            self.assertEqual([(x["s"] - T, x["e"] - T) for x in AT.session_turns(self.THREAD)], [(0, 900)])
            # a Claude (v4) id never looks for a rollout
            self.assertIsNone(AT.codex_rollout("2f1c7e4a-0b8e-4c1d-9a1e-3b6f5d2c1a00"))
        finally:
            del os.environ["CODEX_HOME"], os.environ["AGENT_PROGRESS_COMPLIANCE"]

    def test_the_etr_log_cutoff_does_not_turn_the_rollout_on(self):
        # The hooks saw this thread once, long ago (a compliance row before
        # the etr's cutoff); since then only its rollout has turns. As
        # without the cutoff, the compliance row keeps the rollout out.
        self.rollout([self.ev(60000, "task_started", turn_id="u1", turn_attribution={"turn_trigger": "user"}),
                      self.user(60001, "go"), self.ev(60600, "task_complete", turn_id="u1", completed_at=T + 60600)])
        self.turn(0, 100, sid=self.THREAD)
        os.environ.update(CODEX_HOME=os.path.join(self.tmp.name, "codex"), AGENT_PROGRESS_COMPLIANCE=self.clog)
        try:
            AT._RJ.clear()
            AT._CODEX_TURNS.clear()
            AT.LOG_SINCE[0] = T + 50000
            self.assertEqual([(x["s"] - T, x["e"] - T) for x in AT.session_turns(self.THREAD)], [(0, 100)])
            self.assertIsNone(AT.LOG_SINCE[0])  # read whole from here on
            # a new thread the log never named: its rollout, the cutoff kept
            new = "01a23cf1-1748-7341-979b-000000000000"
            AT.LOG_SINCE[0] = T + 50000
            self.assertEqual(AT.session_turns(new), [])  # (no rollout of it either)
            self.assertEqual(AT.LOG_SINCE[0], T + 50000)
        finally:
            AT.LOG_SINCE[0] = None
            AT._RJ.clear()
            del os.environ["CODEX_HOME"], os.environ["AGENT_PROGRESS_COMPLIANCE"]

    def test_codex_job_measured_from_its_rollout(self):
        self.rollout([
            self.ev(0, "task_started", turn_id="u1", turn_attribution={"turn_trigger": "user"}),
            self.user(1, "fix the thing"),
            self.ev(600, "task_complete", turn_id="u1", completed_at=T + 600),
        ])
        self.hook(ev="auto_open", id="aJ1", ts=0, level="job", sid=self.THREAD, harness="codex")
        self.hook(ev="auto_open", id="aJ2", ts=3600, level="job", sid=self.THREAD, harness="codex")
        self.run_at("list", "--all", at=3601, extra_env={"CODEX_HOME": os.path.join(self.tmp.name, "codex")})
        done = [x for x in self.events() if x["ev"] == "done" and x["id"] == "aJ1"][0]
        self.assertEqual((done["active_s"], done["measure"]), (600, "turns"))


class ExplainedEtr(Base):
    """2026-12-21: a bare `etr` printed "14" and the agent asking could not
    tell what it was (which task, from what), and the parent's own work
    after its subagent returned was not in it. Now: the number on stdout,
    one basis line on stderr, and the measured tail after children."""

    hook = Auto.hook
    P50 = Continuity.P50
    etr = Continuity.etr
    last_etr_event = Continuity.last_etr_event

    def child_out(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.hook(ev="auto_open", id="aU1", ts=10, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="Fix the findings", round=1)
        self.add(self.plog, [{"ts": T + 600, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 20, "relayed": True}])

    def bare(self, *extra, at=660):
        return self.run_at("etr", "--pct", "40", "--sid", "S1", "--win", "@1", *extra, at=at, me={}, log=False)

    def test_bare_etr_keeps_the_number_on_stdout_and_says_what_it_is_on_stderr(self):
        self.child_out()
        r = self.bare()
        self.assertRegex(r.stdout, r"^\d+\n$")
        self.assertIn("agent-time: ~", r.stderr)
        self.assertIn("job aJ", r.stderr)
        self.assertIn('"Fix the findings"', r.stderr)
        self.assertIn("own work after it returns", r.stderr)
        self.assertIn("no kind/size", r.stderr)
        self.assertEqual(self.bare("--quiet").stderr, "")
        self.assertEqual(self.bare("--json").stderr, "")
        self.assertEqual(self.bare("--log").stderr, "")

    def test_json_carries_the_basis(self):
        self.child_out()
        e = self.etr(40, 660)
        self.assertIn("job aJ", e["basis"])
        self.assertTrue(e["unsized"])
        self.assertIn("after_kids", e)
        self.assertAlmostEqual(self.last_etr_event()["after_kids"], e["after_kids"], delta=0.06)

    def test_no_until_counts_all_our_own_remaining_after_the_child(self):
        self.child_out()
        e = self.etr(40, 660)
        own = self.P50 * 0.6  # joined at 40%
        self.assertAlmostEqual(e["after_kids"], own, delta=0.2)
        self.assertAlmostEqual(e["etr"], 19 + own, delta=0.2)
        self.assertEqual(e["kind"], "children")
        self.assertIn("own remaining, which mostly comes after its children", e["basis"])

    def test_the_measured_tail_is_a_floor_under_our_own_remaining(self):
        for i in range(AT.TAIL_MIN_N):
            base = -200000 + i * 5000
            self.hook(ev="auto_open", id=f"aH{i}", ts=base, level="job", sid=f"H{i}")
            self.hook(ev="done", id=f"aH{i}", ts=base + 3600, auto=True, why="stop", active_s=3600, trivial=False,
                      tail_s=1800 + i)
        self.child_out()
        e = self.etr(40, 660)  # own is 15: the 30 min tail is more
        self.assertAlmostEqual(e["after_kids"], 30.06, delta=0.05)  # median of 1800..1807 s
        self.assertAlmostEqual(e["etr"], 19 + 30.06, delta=0.1)
        self.assertIn(f"median tail of {AT.TAIL_MIN_N} finished jobs", e["basis"])

    def test_until_keeps_its_formula(self):
        self.child_out()
        e = self.etr(40, 660, "--until", "70")
        own = self.P50 * 0.6
        self.assertAlmostEqual(e["etr"], 19 + own * 30 / 60, delta=0.2)

    def test_a_described_job_with_a_subagent_out_gets_no_describe_hint(self):
        self.child_out()
        self.run_at("start", "the thing", "--kind", "implement", "--size", "S", "--sid", "S1", "--win", "@1",
                    at=650, me={})
        r = self.bare()
        self.assertNotIn("for a sharper number", r.stderr)
        self.assertNotIn("has no", r.stderr)
        self.assertFalse(self.etr(40, 670)["unsized"])

    def test_the_basis_says_when_our_own_remaining_sets_the_number(self):
        self.child_out()
        self.add(self.plog, [{"ts": T + 650, "sid": "S1", "agent_id": "k1", "pct": 99, "etr": 0, "relayed": True}])
        e = self.etr(5, 660)  # the child is about to land: the number is our own remaining
        self.assertNotEqual(e["kind"], "children")
        self.assertIn("it is due now, so the number is this job's own remaining work", e["basis"])
        self.assertNotIn("after it returns", e["basis"])  # (no contradiction: the share is not added)

    def test_with_until_a_child_still_out_is_not_called_due(self):
        self.child_out()
        e = self.etr(10, 660, "--until", "90")  # own 22.5, share 2.5: 19 + 2.5 < own
        self.assertNotEqual(e["kind"], "children")
        self.assertIn("own remaining work is longer than that", e["basis"])
        self.assertNotIn("due now", e["basis"])

    def test_a_described_task_is_not_unsized(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.assertTrue(self.etr(10, 60)["unsized"])
        self.run_at("start", "the thing", "--kind", "implement", "--size", "S", "--sid", "S1", "--win", "@1",
                    at=70, me={})
        e = self.etr(20, 120)
        self.assertFalse(e["unsized"])
        self.assertNotIn("has no", e["basis"])


    def test_the_basis_counts_macks_asks_since_the_job_opened(self):
        # his prompts that continued the running job: said, not predicted
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.assertEqual(self.etr(10, 60)["asks"], 0)
        self.hook(ev="auto_continue", ts=300, sid="S1", why=["working"])
        self.hook(ev="auto_continue", ts=500, sid="S2", why=["working"])  # another tab's
        e = self.etr(30, 600)
        self.assertEqual(e["asks"], 1)
        self.assertIn("Mack added 1 ask since it opened (the last 5m ago)", e["basis"])
        self.assertIn("Mack added 1 ask", self.bare(at=600).stderr)


class Milestones(Base):
    """2026-12-21: "when is build 11 on the phone?" A tab names what it is
    working toward; earlier ones of the series are the measured basis."""

    def ms(self, *args, at=0, me=None, expect=0):
        return self.run_at("milestone", *args, at=at, me=me, expect=expect)

    def for_(self, name, at, me=None, expect=0):
        return self.run_at("etr", "--for", name, at=at, me=me, log=False, expect=expect)

    def test_series_drop_numbers_and_punctuation(self):
        self.assertEqual(AT.series_of("Build 11"), "build")
        self.assertEqual(AT.series_of("build #10"), "build")
        self.assertEqual(AT.series_of("phone build 9 (TestFlight)"), "phone build testflight")
        self.assertEqual(AT.series_of("11"), "11")

    def test_a_series_answers_from_its_earlier_milestones(self):
        self.ms("build 9", at=0)
        self.ms("build 10", at=1800)    # finishes build 9: 30 min
        r = self.ms("build 11", at=4800)  # finishes build 10: 50 min
        self.assertIn("milestone 'build 10' done: 50m active", r.stderr)
        self.assertIn("series 'build'", r.stdout)
        self.assertIn("this tab's 2 earlier ones", r.stdout)
        j = json.loads(self.run_at("etr", "--for", "build 11", "--json", at=5400, log=False).stdout)
        self.assertEqual((j["n"], j["elapsed"], j["series"]), (2, 10.0, "build"))
        mu = (math.log(30) + math.log(50)) / 2
        self.assertLess(j["etr"], 60)
        self.assertGreater(j["etr"], math.exp(mu) - 10 - 15)
        r = self.for_("build 11", at=5400)
        self.assertRegex(r.stdout, r"^\d+\n$")
        self.assertIn("from this tab's 2 earlier 'build' milestones", r.stderr)
        # a series name finds the open one too
        self.assertEqual(self.for_("build", at=5400).stdout, r.stdout)

    def test_done_drop_list_and_the_first_of_a_series(self):
        r = self.for_("deploy 1", at=0, expect=1)
        self.assertIn("no milestone 'deploy 1'", r.stderr)
        self.ms("deploy 1", at=0)
        r = self.for_("deploy 1", at=600)
        self.assertIn("a guess: no earlier 'deploy' milestone has finished", r.stderr)
        self.assertIn("done: 20m active", self.ms("--done", at=1200).stdout)
        self.assertIn("is done, 20m active", self.for_("deploy 1", at=1300, expect=1).stderr)
        self.ms("deploy 2", at=1400)
        self.assertIn("dropped", self.ms("--drop", at=1500).stdout)
        self.ms("--done", at=1600, expect=1)  # nothing open
        out = self.ms("--list", at=1700).stdout
        self.assertRegex(out, r"done\s+'deploy 1'\s+20m active")
        self.assertRegex(out, r"dropped\s+'deploy 2'")
        # a dropped one is no history: deploy 3's basis is deploy 1 alone
        self.ms("deploy 3", at=1800)
        self.assertIn("every tab's 1 earlier 'deploy' milestone ", self.for_("deploy 3", at=1900).stderr)
        self.assertIn("'deploy 3' open", self.ms(at=1950).stdout)

    def test_tabs_keep_their_own_but_share_history(self):
        other = {"win": "@2", "sid": "S2", "harness": "claude"}
        self.ms("build 1", at=0)
        self.ms("build 2", at=1200)
        self.for_("build 2", at=1300, me=other, expect=1)  # not that tab's
        r = self.ms("build 1", at=1300, me=other)
        self.assertIn("every tab's 1 earlier one", r.stdout)
        self.assertIn("open", self.ms(at=1400).stdout)  # @1's build 2 is still open
        self.assertIn("'build 2'", self.ms(at=1400).stdout)

    def test_only_the_main_agent_of_a_tab_writes_its_milestones(self):
        self.ms("build 1", at=0)
        sub = {**self.me, "agent_id": "k1"}
        r = self.ms("build 2", at=60, me=sub, expect=2)
        self.assertIn("a subagent cannot", r.stderr)
        self.ms("--done", at=60, me=sub, expect=2)
        self.assertIn("'build 1' open", self.ms(at=70).stdout)  # untouched
        self.for_("build 1", at=80, me=sub)                    # reading is fine
        r = self.ms("x 1", at=90, me={"harness": "claude"}, expect=2)
        self.assertIn("no tab", r.stderr)

    def test_a_week_old_open_milestone_is_not_answered_from(self):
        self.ms("build 1", at=0)
        r = self.for_("build 1", at=AT.MILESTONE_TTL_S + 60, expect=1)
        self.assertIn("no milestone 'build 1'", r.stderr)

    def test_a_restarted_server_reusing_a_window_id_is_another_tab(self):
        self.ms("build 1", at=0)  # @1, S1
        new = {"win": "@1", "sid": "S9", "harness": "claude"}
        self.assertIn("no open milestone", self.ms(at=60, me=new).stdout)
        self.ms("build 7", at=60, me=new)  # does not finish S1's build 1
        self.assertIn("'build 1' open", self.ms(at=70).stdout)

    def test_two_samples_quote_their_own_range(self):
        self.assertEqual(AT.quartiles([20.0, 100.0]), [40.0, 60.0, 80.0])
        self.assertEqual(AT.quartiles([7.0]), [7.0, 7.0, 7.0])

    def test_a_damaged_milestone_log_never_costs_an_etr(self):
        Auto.hook(self, ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        os.makedirs(self.state, exist_ok=True)
        with open(os.path.join(self.state, "milestones.jsonl"), "w") as f:
            f.write('{"ev": "m_start", "id": [1], "ts": null}\n{"ev": "m_start", "id": "m1", "ts": 5, "name": 3}\n'
                    'not json\n[1, 2]\n')
        e = self.j("etr", "--pct", "20", at=300)
        self.assertIn("job aJ", e["basis"])
        self.assertIn("no milestones", self.ms("--list", at=300).stdout)
        # a done row without its measurement (hand-edited) is listed, not a crash
        with open(os.path.join(self.state, "milestones.jsonl"), "a") as f:
            f.write(json.dumps({"ev": "m_start", "id": "m2", "ts": T, "name": "b 1", "series": "b",
                                "sid": "S1", "win": "@1"}) + "\n" + json.dumps({"ev": "m_done", "id": "m2", "ts": T + 9}) + "\n")
        self.assertIn("done, not measured", self.ms("--list", at=400).stdout)
        self.assertIn("is done", self.for_("b 1", at=400, expect=1).stderr)

    def test_the_current_turn_counts_toward_a_milestone(self):
        # turn 1 [0, 300] (Mack's), a 20 min wait, then the current turn from 1500, no Stop yet
        self.turn(0, 300)
        self.ms("build 1", at=10)
        me = {**self.me, "turn_start": T + 1500}
        r = self.ms("build 2", at=2700, me=me)
        self.assertIn("'build 1' done: 25m active", r.stderr)  # 290 s + 1200 s, not the wait

    def test_milestones_stay_out_of_the_task_log_and_show_in_a_bare_etr(self):
        Auto.hook(self, ev="auto_open", id="aJ", ts=0, level="job", sid="S1")
        self.ms("ship it 1", at=10)
        r = self.run_at("etr", "--pct", "20", at=300, log=False)
        self.assertIn("for milestone 'ship it 1': agent-time etr --for 'ship it 1'", r.stderr)
        self.assertFalse(any(x["ev"].startswith("m_") for x in self.events()))


class Goals(Base):
    """2026-12-22: the formula read a tab's 11 h job as 6 h more. The main
    agent estimates its current goal instead; agent-time counts it down,
    sets it against history and scores it."""

    WHO = ("--sid", "S1", "--win", "@1")

    def goal(self, *args, at=0, me=None, expect=0, **kw):
        return self.run_at("goal", *args, at=at, me=me, expect=expect, **kw)

    def est(self, name, mins, at=0, worst=None, why=None, last="done", **kw):
        extra = ("--why", why) if why else ()
        parts = [60] * (mins // 60) + ([mins % 60] if mins % 60 else [])  # (an own step over an hour is refused)
        return self.goal(name, *[x for n in parts for x in ("--step", f"work={n}")], "--worst", str(worst or mins * 2), *extra,
                         "--last", last, at=at, **kw)

    def q(self, at, turn=None, log=False, extra=(), **kw):
        """etr as tmux-mcp asks it."""
        ts = ("--turn-start", str(T + turn)) if turn is not None else ()
        return self.j("etr", *self.WHO, *ts, *extra, at=at, me={}, log=log, **kw)

    def rows(self):
        try:
            with open(os.path.join(self.state, "milestones.jsonl")) as f:
                return [json.loads(x) for x in f if x.strip()]
        except FileNotFoundError:
            return []

    def seed(self, *rows):
        os.makedirs(self.state, exist_ok=True)
        self.add(os.path.join(self.state, "milestones.jsonl"), rows)

    def past(self, name, mins, est=None, sid="S1", at=-90000):
        """A finished goal (est: minutes it was estimated at) or milestone."""
        i = "m%08x" % (len(self.rows()) + 1)
        end = {"ev": "m_done", "id": i, "ts": T + at + mins * 60, "active_s": mins * 60}
        rows = [{"ev": "m_start", "id": i, "ts": T + at, "name": name, "series": AT.series_of(name), "sid": sid,
                 "win": "@1" if sid == "S1" else "@2"}]
        if est:
            rows.append({"ev": "m_est", "id": i, "ts": T + at, "likely": est, "worst": est * 1.5})
            end["scores"] = [{"est_ts": T + at, "likely": est, "worst": est * 1.5, "actual": mins}]
        self.seed(*rows, end)

    # ── the form ──

    def test_steps_add_up_and_a_parallel_group_takes_its_longest(self):
        ps = AT.parse_steps(["a=b=10", "+x=4", "+ [sub] review the diff=12.5", "[sub] c=3"])
        self.assertEqual([(s["what"], s["min"], s["par"], s["sub"]) for s in ps],
                         [("a=b", 10, False, False), ("x", 4, True, False), ("review the diff", 12.5, True, True),
                          ("c", 3, False, True)])
        self.assertEqual(AT.steps_total(ps), 15.5)
        self.assertEqual(AT.steps_total(AT.parse_steps(["+a=5", "+b=7"])), 7)  # nothing before it to run beside
        r = self.goal("X", "--step", "a=30", "--step", "+b=35", "--worst", "60")
        self.assertIn('goal "X": ~35m left (worst 1h)', r.stdout)
        self.assertIn("history: ", r.stdout)
        self.assertIn("track record: none yet", r.stdout)

    def test_a_wrong_form_is_refused_with_the_fix_and_records_nothing(self):
        for args, say in ((("X",), "at least one step"),
                          (("X", "--step", "a=5"), "--worst"),
                          (("X", "--step", "a", "--worst", "5"), "<what>=<minutes>"),
                          (("X", "--step", "=5", "--worst", "5"), "<what>=<minutes>"),
                          (("X", "--step", "a=0", "--worst", "5"), "positive"),
                          (("X", "--step", "a=nan", "--worst", "5"), "positive"),
                          (("X", "--step", "a=inf", "--worst", "5"), "positive"),
                          (("X", "--step", "a=10", "--worst", "5"), "raise it to 10"),
                          (("X", "--step", "a=0.5", "--worst", "5"), "1 to 1440"),
                          (("X", "--step", "a=1441", "--worst", "1500"), "1 to 1440"),
                          (("X", "--step", "a=5", "--worst", "nan"), "--worst"),
                          ((" ", "--step", "a=5", "--worst", "5"), "name the goal"),
                          (("--step", "a=5", "--worst", "5"), "name the goal"),
                          (("--keep", " "), "say why")):
            r = self.goal(*args, expect=2)
            self.assertIn(say, r.stderr, args)
            self.assertNotIn("Traceback", r.stderr)
        self.assertEqual(self.rows(), [])
        self.goal("X", "--step", "a=5", "--worst", "5", me={"harness": "claude"}, expect=2)  # no tab
        # the name may come last, and an unknown option is still an error
        self.goal("--step", "a=5", "--worst", "5", "ship", "it")
        self.assertEqual(self.rows()[0]["name"], "ship it")
        self.goal("X", "--step", "a=5", "--nope", expect=2)
        self.run_at("stats", "extra", expect=2)

    def test_a_subagent_reads_the_goal_and_never_writes_it(self):
        self.est("X", 20)
        sub = {**self.me, "agent_id": "k1"}
        before = self.rows()
        for args in (("Y", "--step", "a=5", "--worst", "9"), ("--keep", "fine"), ("--end",), ("--reopen",)):
            self.goal(*args, at=60, me=sub, expect=2)
        self.assertEqual(self.rows(), before)
        self.assertIn('goal "X": ~19m left', self.goal(at=60, me=sub).stdout)

    # ── the countdown ──

    def test_the_clock_never_raises_it_and_it_goes_over_rather_than_up(self):
        # Mack's turn [0, 600]; k1 runs [300, 1500]; his ask lands at 1200
        # (k1 still out: no stop line for the gap before it yet) and its
        # turn ends at 1320; k1's return wakes a turn [1510, 1800]; k2 runs
        # [1700, 3100]; an ask at 2400 to 2500; k2 wakes the last turn at 3110.
        lines = {600: (0, 600, True, None), 1320: (1200, 1320, True, None), 1500: (300, 1500, False, "k1"),
                 1800: (1510, 1800, False, None), 2500: (2400, 2500, True, None), 3100: (1700, 3100, False, "k2")}
        starts = [0, 1200, 1510, 2400, 3110]
        self.est("X", 50, at=60, me={**self.me, "turn_start": T})
        said = []
        for at in range(120, 4201, 60):
            for e in [e for e in sorted(lines) if e <= at]:
                s, _, mack, kid = lines.pop(e)
                self.add(self.clog, [{"ts": T + e, "sid": "S1", "agent_id": kid, "mack": mack, "turn_s": e - s}])
            said.append((at, self.q(at, turn=max(s for s in starts if s <= at))))
        for (_, a), (at, b) in zip(said, said[1:]):
            self.assertLessEqual(b["etr"], a["etr"], at)
            self.assertGreaterEqual(b["over"], a["over"], at)
        # It was at work throughout, so every minute counts (the one between
        # the last look and an ask landing only once the subagent in it stops).
        for at, a in said:
            left = 50 - (at - 60) / 60
            self.assertAlmostEqual(a["etr"], max(left, 0), delta=1.1)
            self.assertAlmostEqual(a["over"], max(-left, 0), delta=1.1)
            self.assertAlmostEqual(a["deadline"], T + 60 + 3000, delta=62)
        self.assertAlmostEqual(said[-1][1]["over"], 19.0, delta=0.3)  # (4200 - 60) / 60 - 50: none lost in the end
        self.assertIn("past your estimate", said[-1][1]["basis"])

    def test_the_answer_has_the_agreed_shape(self):
        self.est("Ship the fix", 30, at=100, worst=45)
        e = self.q(700)
        self.assertEqual(set(e), {"id", "kind", "etr", "deadline", "goal", "goal_at", "est_at", "over", "worst", "basis"})
        self.assertEqual((e["kind"], e["goal"], e["goal_at"], e["est_at"], e["etr"], e["over"], e["worst"]),
                         ("goal", "Ship the fix", T + 100, T + 100, 20.0, 0, 45))
        self.assertEqual((e["id"], e["deadline"]), (self.rows()[0]["id"], T + 1900))
        self.assertIsInstance(e["deadline"], int)
        r = self.run_at("etr", at=700, log=False)  # a bare one: the number, and what it is
        self.assertEqual(r.stdout, "20\n")
        self.assertIn("left on goal 'Ship the fix'", r.stderr)
        self.assertEqual(self.run_at("etr", at=9000, log=False).stdout, "1\n")
        self.assertEqual(json.loads(self.goal("--json", at=700).stdout)["etr"], 20.0)

    def test_waiting_on_mack_sleep_and_pauses_do_not_count(self):
        self.est("X", 60, at=0)
        self.turn(0, 600)
        self.assertEqual(self.q(4200, turn=3600)["etr"], 40.0)  # 10 min + 10 min, not the 50 between
        # asleep [4800, 40000] in the middle of that turn
        self.sleep = [[T + 4800, T + 40000]]
        self.assertEqual(self.q(40600, turn=3600)["etr"], 20.0)
        # the sleep lookup fails: what was known of it still holds
        e = self.q(40660, turn=3600, extra_env={"AGENT_TIME_SLEEP": None, "PATH": "/usr/bin:/bin"})
        self.assertEqual(e["etr"], 19.0)

    def test_a_pause_does_not_count(self):
        self.est("X", 60, at=0)
        self.turn(0, 600)
        SleepAndPause.pause(self, 590)
        a = self.q(1200)
        self.assertEqual(a["etr"], 50.0)
        self.assertEqual(self.q(3000)["etr"], 50.0)

    # ── estimating again ──

    def test_a_re_estimate_that_grows_needs_a_why(self):
        self.est("Ship it", 30)
        n = len(self.rows())
        r = self.est("ship  IT", 40, at=1200, expect=3)  # 10 left
        self.assertIn("10m left", r.stderr)
        self.assertIn("--why", r.stderr)
        self.assertEqual(len(self.rows()), n)
        self.est("ship it", 40, at=1200, why="   ", expect=3)
        self.assertEqual(self.q(1200)["etr"], 10.0)
        self.est("ship it", 15, at=1200)                  # 5 over it: allowed
        self.est("ship it", 40, at=1200, why="the review found a race")
        rows = self.rows()
        self.assertEqual([r["ev"] for r in rows], ["m_start", "m_est", "m_est", "m_est"])
        self.assertEqual(len({r["id"] for r in rows}), 1)
        self.assertEqual(rows[-1]["why"], "the review found a race")
        e = self.q(1260)
        self.assertEqual((e["etr"], e["goal_at"], e["est_at"]), (39.0, T, T + 1200))
        # overdue counts as nothing left
        self.est("ship it", 6, at=9000, expect=3)
        self.est("ship it", 5, at=9000)
        # 20% of a long one is more than 5 min
        self.est("Long", 100, at=9100)
        self.est("Long", 119, at=9100)
        self.est("Long", 150, at=9100, expect=3)

    def test_another_name_closes_the_open_goal_and_says_so(self):
        self.est("One", 20)
        r = self.est("Two", 10, at=2100)
        self.assertIn('closed "One" as done: estimated 20m, took 35m', r.stdout)
        r = self.goal("Three", "--step", "a=5", "--worst", "9", "--last", "dropped", at=2700)
        self.assertIn('closed "Two" as dropped', r.stdout)
        self.assertEqual([x["ev"] for x in self.rows()],
                         ["m_start", "m_est", "m_done", "m_start", "m_est", "m_drop", "m_start", "m_est"])
        self.assertEqual(self.q(2700)["goal"], "Three")
        self.assertIn("1 scored goal)", self.goal("--brief", at=2700).stdout)  # the dropped one is not

    def test_a_new_name_must_say_what_became_of_the_open_goal(self):
        self.est("on TestFlight", 20)
        n = len(self.rows())
        r = self.goal("bug fixed, on TestFlight", "--step", "a=15", "--worst", "30", "--why", "a bug", at=900, expect=3)
        self.assertIn("--last renamed", r.stderr)
        self.assertEqual(len(self.rows()), n)
        self.est("bug fixed, on TestFlight", 25, at=900, why="a bug", last="renamed")
        self.assertEqual([x["ev"] for x in self.rows()], ["m_start", "m_est", "m_est"])
        e = self.q(960)
        self.assertEqual((e["goal"], e["goal_at"], e["etr"]), ("bug fixed, on TestFlight", T, 24.0))
        self.est("bug fixed, on TestFlight", 26, at=1000)  # found by its new name
        # finished: scored over the whole of it, against the first estimate
        self.est("next", 5, at=2400)
        d = [x for x in self.rows() if x["ev"] == "m_done"][0]
        self.assertEqual((d["scores"][0]["likely"], d["scores"][0]["actual"]), (20, 40.0))
        # raising it still needs its reason
        self.assertIn("more than", self.est("next, more", 60, at=2460, last="renamed", expect=3).stderr)

    def test_renamed_reopens_a_goal_its_turns_end_had_closed(self):
        ME = {**self.me, "turn_start": T + 3000}
        self.est("hover fixed", 30)
        self.turn(0, 600)
        self.goal("--end", "--sid", "S1", "--at", str(T + 600), at=606, me={})
        self.assertIn('"hover fixed" was closed as done when its turn ended', self.goal("--brief", at=3000).stdout)
        n = len(self.rows())
        # refused (it grew, no reason): nothing reopened
        self.est("cause found, hover fixed", 90, at=3300, last="renamed", me=ME, expect=3)
        self.assertEqual(len(self.rows()), n)
        self.est("cause found, hover fixed", 15, at=3300, last="renamed", me=ME)
        self.assertEqual([x["ev"] for x in self.rows()[n:]], ["m_reopen", "m_est"])
        self.assertEqual(self.rows()[n]["ts"], T + 3000)
        self.assertEqual(self.q(3360, turn=3000)["goal"], "cause found, hover fixed")
        # scored over both turns, the wait between them not counted
        self.turn(3000, 3900)
        self.goal("--end", "--sid", "S1", "--at", str(T + 3900), at=3906, me={})
        s = self.rows()[-1]["scores"][0]
        self.assertEqual((s["likely"], s["actual"]), (30, 25.0))

    def test_the_track_record_tells_goals_done_alone_from_those_with_subagents(self):
        for i in range(3):
            self.turn(i * 3600, i * 3600 + 600)
            self.est(f"solo {'abc'[i]}", 20, at=i * 3600)
            self.goal("--end", "--sid", "S1", "--at", str(T + i * 3600 + 600), at=i * 3600 + 606, me={})
        self.assertNotIn("done alone", self.goal("--brief", at=10000).stdout)
        for i in range(3, 6):
            self.turn(i * 3600, i * 3600 + 900)
            self.goal(f"wave {'abcdef'[i]}", "--step", "[sub] build it=10", "--worst", "30", "--why", "x", at=i * 3600)
            self.goal("--end", "--sid", "S1", "--at", str(T + i * 3600 + 900), at=i * 3600 + 906, me={})
        self.assertIn("goals done alone took x0.50 of the estimate, with subagents x1.50",
                      self.goal("--brief", at=30000).stdout)

    def test_renamed_in_a_turn_with_no_start_of_its_own_counts_no_wait(self):
        self.est("X", 30)
        self.turn(0, 600)
        self.goal("--end", "--sid", "S1", "--at", str(T + 600), at=606, me={})
        self.est("X, more", 10, at=7860, last="renamed", me={**self.me, "turn_start": T})
        self.assertEqual(self.rows()[-2]["ts"], T + 7860)
        self.goal("--end", "--sid", "S1", "--at", str(T + 7870), at=7900, me={})
        self.assertLess(self.rows()[-1]["scores"][0]["actual"], 12)

    def test_renamed_does_not_reopen_a_goal_the_agent_finished_or_another_tabs(self):
        self.est("One", 20)
        self.goal("--end", "--sid", "S2", "--at", str(T + 600), at=606, me={})
        self.est("Two", 10, at=900, last="done")
        self.goal("Three", "--step", "a=5", "--worst", "9", "--last", "dropped", at=1000)
        self.goal("--end", "--sid", "S1", "--at", str(T + 1300), at=1306, me={})
        self.assertNotIn("was closed as done", self.goal("--brief", at=1400, me={"sid": "S2", "win": "@9"}).stdout)
        self.est("Four", 10, at=1500)  # says nothing: a goal of its own
        self.assertEqual([x["ev"] for x in self.rows()][-2:], ["m_start", "m_est"])

    def test_an_estimate_can_be_put_on_an_open_milestone(self):
        self.run_at("milestone", "build 3", at=0)
        self.est("Build 3", 20, at=600)
        e = self.q(660)
        self.assertEqual((e["goal"], e["goal_at"], e["etr"]), ("build 3", T, 19.0))
        # a plain `milestone` still closes it, and scores it
        self.run_at("milestone", "build 4", at=1800)
        d = [x for x in self.rows() if x["ev"] == "m_done"][0]
        self.assertEqual(d["active_s"], 1800)
        self.assertEqual(d["scores"], [{"est_ts": T + 600, "likely": 20, "worst": 40, "actual": 20}])
        self.assertIn("no estimated goal open", self.goal(at=1810).stdout)

    def test_an_ask_without_the_turns_start_leaves_no_trace(self):
        self.est("X", 20)
        seen = os.path.join(self.state, "goal-seen")

        def files():
            return {f: pathlib.Path(seen, f).read_text() for f in os.listdir(seen)}
        before = files()
        self.run_at("etr", "--json", "--sid", self.me["sid"], at=3000)
        self.run_at("goal", "--brief", "--sid", self.me["sid"], at=3000)
        self.assertEqual(files(), before)

    def test_an_open_question_is_not_work(self):
        self.est("X", 60)
        def ask(what, at):
            with open(self.clog, "a") as f:
                f.write(json.dumps({"ts": T + at, "sid": self.me["sid"], "agent_id": None, "ask": what}) + "\n")
        ask("open", 600)
        self.assertEqual(self.q(1200)["etr"], 50.0)  # held while it is open
        self.assertEqual(self.q(30000)["etr"], 50.0)
        ask("answered", 30000)
        self.assertEqual(self.q(30300)["etr"], 45.0)
        ask("open", 30600)  # its answer never seen: the turn's end closes it
        with open(self.clog, "a") as f:
            f.write(json.dumps({"ts": T + 30900, "sid": self.me["sid"], "agent_id": None, "turn_s": 30900, "mack": True}) + "\n")
        self.assertEqual([x[1] - x[0] for x in self.asks(31000)], [29400, 300])

    def asks(self, at):
        old = os.environ.get("AGENT_PROGRESS_COMPLIANCE")
        os.environ["AGENT_PROGRESS_COMPLIANCE"] = self.clog
        try:
            return AT.ask_intervals(self.me["sid"], T, T + at)
        finally:
            os.environ.pop("AGENT_PROGRESS_COMPLIANCE") if old is None else os.environ.update(AGENT_PROGRESS_COMPLIANCE=old)

    def test_keep(self):
        self.assertIn("no estimated goal", self.goal("--keep", "same", expect=3).stderr)
        self.est("X", 20)
        self.assertIn("~10m left", self.goal("--keep", "one more test", at=600).stdout)
        e = self.q(660)
        self.assertEqual((e["etr"], e["est_at"]), (9.0, T + 600))  # affirmed, not restarted
        self.assertIn("over your estimate", self.goal("--keep", "nearly", at=1500, expect=3).stderr)
        self.assertEqual([x["ev"] for x in self.rows()], ["m_start", "m_est", "m_keep"])

    # ── history ──

    def test_history_of_the_series_is_shown_and_far_off_it_needs_a_why(self):
        self.past("build 1", 30, est=30)
        self.assertIn("no two finished goals", self.est("build 2", 200).stdout)  # one is no history
        self.goal("other", "--step", "a=5", "--worst", "9", "--last", "dropped", at=1)
        self.past("build 1", 50, est=30)
        n = len(self.rows())
        r = self.est("build 3", 90, at=2, expect=3)
        self.assertIn("this tab's 2 finished 'build' goals took 35m-45m (median 40m)", r.stderr)
        self.assertIn("2x above", r.stderr)
        self.assertIn("2x below", self.est("build 3", 15, at=2, expect=3).stderr)
        self.assertEqual(len(self.rows()), n)          # nothing recorded ...
        self.assertEqual(self.q(3)["goal"], "other")   # ... and nothing closed
        self.assertIn("median 40m", self.est("build 3", 80, at=2).stdout)
        # what is left late in a goal is judged with the time it already had
        self.est("build 3", 10, at=2 + 30 * 60)
        self.est("build 4", 90, at=9000, why="a new target")
        self.assertEqual(self.rows()[-1]["why"], "a new target")

    def test_the_goal_being_closed_counts_as_history(self):
        self.past("build 1", 30, est=30)
        self.est("build 2", 30, at=0)
        self.assertIn("this tab's 2 finished", self.est("build 3", 200, at=1800, expect=3).stderr)
        self.assertEqual(self.q(1800)["goal"], "build 2")

    def test_every_tabs_history_when_its_own_is_short(self):
        self.past("build 1", 30, est=30, sid="S2")
        self.past("build 2", 30, est=30, sid="S2")
        self.assertIn("every tab's 2 finished", self.est("build 3", 90, expect=3).stderr)

    def test_subagent_steps_are_checked_against_measured_runs(self):
        r = self.goal("X", "--step", "[sub] review the diff=300", "--worst", "400", expect=3)
        self.assertIn('"review the diff" at 5h is outside what review subagents take', r.stderr)
        self.assertEqual(self.rows(), [])
        r = self.goal("X", "--step", "[sub] review the diff=8", "--step", "write it=60", "--worst", "400")
        self.assertIn("history: subagent runs, p10-p90: review ", r.stdout)
        self.goal("Y", "--step", "[sub] review the diff=300", "--worst", "400", "--why", "the whole repo", "--last", "done", at=60)

    def test_an_own_step_over_an_hour_must_be_split(self):
        self.est("before", 20)
        n = len(self.rows())
        lazy = ("build 26 on the phone", "--step", "everything=300", "--step", "test=5", "--worst", "400", "--last", "done")
        r = self.goal(*lazy, at=60, expect=3)
        self.assertIn('step "everything" is 5h: split it', r.stderr)
        self.assertNotIn('step "test"', r.stderr)
        self.assertEqual(len(self.rows()), n)
        self.assertEqual(self.q(60)["goal"], "before")
        self.goal(*lazy, "--why", "one long render", at=60)
        self.goal("Z", "--step", "a=60", "--worst", "90", "--last", "done", at=70)

    def test_a_milestone_nobody_estimated_is_no_history_for_a_goal(self):
        self.past("build 12", 888)
        self.past("build 26", 540, at=-40000)
        self.assertIn("no two finished goals", self.est("build 27", 35).stdout)
        self.assertNotIn("--series NAME", self.goal("--brief").stdout)
        # (etr --for goes on counting them)
        self.assertIn("this tab's 2 earlier 'build'", self.run_at("etr", "--for", "build 27", at=60, log=False).stderr)
        self.past("build 28", 30, est=30)
        self.past("build 29", 40, est=30)
        self.assertIn("this tab's 2 finished 'build' goals", self.est("build 30", 200, at=1, expect=3).stderr)

    def test_series_connects_a_goal_to_its_history(self):
        self.past("build 1", 30, est=30)
        self.past("build 2", 40, est=30)
        r = self.goal("26 on the phone", "--series", "Build", "--step", "a=60", "--step", "b=60", "--worst", "200",
                      expect=3)
        self.assertIn("2 finished 'build' goals", r.stderr)
        self.assertIn("no two finished", self.est("26 on the phone", 30).stdout)
        # on the goal already open it moves that goal to the series
        self.goal("26 on the phone", "--series", "build", "--step", "a=30", "--worst", "50")
        self.run_at("milestone", "--done", at=1800)
        self.assertIn('"build" median 30m of 3', self.goal("--brief", at=1900).stdout)

    def test_the_brief_names_the_open_milestone_and_the_tabs_series(self):
        self.run_at("milestone", "build 26", at=0)
        for n, k in enumerate(("deploy", "review", "tests", "docs")):
            self.past(f"{k} 1", 20 + n, est=20, at=-90000 + n * 5000)
        self.past("other 1", 20, est=20, sid="S2")
        b = self.goal("--brief", at=60).stdout
        self.assertIn('open milestone: "build 26" - use that name to estimate it', b)
        self.assertIn('(--series NAME): "docs" median 23m of 1, "tests" median 22m of 1, "review" median 21m of 1\n', b)
        self.assertLessEqual(len(b), AT.GOAL_BRIEF_MAX + 1)
        self.assertIn("waiting on Mack", b)
        self.est("build 26", 20, at=60)
        self.assertNotIn("open milestone", self.goal("--brief", at=70).stdout)

    # ── the job's end ──

    def test_end_closes_an_estimated_goal_at_the_stop_and_reopen_undoes_it(self):
        self.est("X", 30)
        self.turn(0, 1200)
        self.goal("--end", *self.WHO[:2], "--at", str(T + 1200), at=1260, me={})
        d = self.rows()[-1]
        self.assertEqual((d["ev"], d["why"], d["ts"], d["active_s"]), ("m_done", "job end", T + 1200, 1200))
        self.assertEqual(d["scores"][0]["actual"], 20)
        self.assertIn("no estimated goal", self.goal(at=1300).stdout)
        n = len(self.rows())
        self.goal("--end", "--sid", "S1", "--at", str(T + 1200), at=1300, me={})  # twice: nothing
        self.assertEqual(len(self.rows()), n)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 1200), at=3000, me={})
        # the time it was closed is not counted, by a turn of Mack's or without one known
        self.assertEqual(self.q(3060, turn=3000)["etr"], 9.0)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 1200), at=3100, me={})  # open already: nothing
        self.assertEqual(self.rows()[-1]["ev"], "m_reopen")
        # a late --end for the stop before the reopen closes nothing
        self.goal("--end", "--sid", "S1", "--at", str(T + 1200), at=3120, me={})
        self.assertEqual(self.q(3120, turn=3000)["etr"], 8.0)
        self.goal("--end", "--sid", "S1", "--at", str(T + 3120), at=3130, me={})
        self.assertEqual(self.rows()[-1]["ev"], "m_done")

    def test_a_wake_shorter_than_the_reopen_took_still_ends_the_goal(self):
        self.est("X", 30)
        self.turn(0, 600)
        self.goal("--end", "--sid", "S1", "--at", str(T + 600), at=606, me={})
        # woken at 1000, stopped at 1002; the reopen only ran at 1004
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 600), "--at", str(T + 1000), at=1004, me={})
        self.assertEqual((self.rows()[-1]["ev"], self.rows()[-1]["ts"]), ("m_reopen", T + 1000))
        self.goal("--end", "--sid", "S1", "--at", str(T + 1002), at=1008, me={})
        self.assertEqual((self.rows()[-1]["ev"], self.rows()[-1]["ts"]), ("m_done", T + 1002))
        # never before the end it undoes, nor in the future
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 1002), "--at", str(T + 5), at=1100, me={})
        self.assertEqual(self.rows()[-1]["ts"], T + 1002)

    def test_end_leaves_plain_milestones_other_tabs_and_later_goals(self):
        self.run_at("milestone", "build 1", at=0)
        self.goal("--end", "--sid", "S1", "--at", str(T + 60), at=70, me={})
        self.assertEqual(len(self.rows()), 1)
        self.est("X", 30, at=100)
        n = len(self.rows())
        self.goal("--end", "--sid", "S2", "--at", str(T + 200), at=210, me={})
        self.goal("--end", "--sid", "S1", "--at", str(T + 90), at=210, me={})  # it began after that stop
        self.assertEqual(len(self.rows()), n)

    def test_reopen_only_what_the_job_end_closed_last(self):
        self.goal("--reopen", "--sid", "S1", me={})
        self.est("X", 30)
        self.run_at("milestone", "--done", at=600)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 600), at=610, me={})  # the agent finished it itself
        self.assertEqual(self.rows()[-1]["ev"], "m_done")
        self.est("Y", 30, at=700)
        self.goal("--end", "--sid", "S1", "--at", str(T + 1000), at=1010, me={})
        self.est("Z", 30, at=1100)
        self.run_at("milestone", "--drop", at=1200)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 1000), at=1300, me={})  # Z came after Y
        self.assertEqual(self.rows()[-1]["ev"], "m_drop")

    def test_reopen_names_the_end_it_undoes(self):
        # job 1 (goal X) ends at 600; job 2, no goal, ends at 900; a peer reopens job 2
        self.est("X", 30)
        self.goal("--end", "--sid", "S1", "--at", str(T + 600.4), at=610, me={})
        n = len(self.rows())
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 900), at=1000, me={})
        self.goal("--reopen", "--sid", "S1", at=1000, me={})
        self.assertEqual(len(self.rows()), n)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 602), at=1000, me={})
        self.assertEqual(self.rows()[-1]["ev"], "m_reopen")

    def test_the_time_its_job_was_ended_never_counts(self):
        self.est("X", 40)
        self.turn(0, 1200)
        self.goal("--end", "--sid", "S1", "--at", str(T + 1200), at=1210, me={})
        # a child's return wakes it 5 min later (a gap measure() calls work)
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 1200), at=1500, me={})
        self.assertEqual(self.q(1560, turn=1500)["etr"], 19.0)
        self.turn(1500, 1800, mack=False)
        self.assertEqual(self.q(1860, turn=1500)["etr"], 14.0)
        self.goal("--end", "--sid", "S1", "--at", str(T + 1800), at=1870, me={})
        self.assertEqual(self.rows()[-1]["scores"][0]["actual"], 25)

    # ── clocks, turns and pauses the logs know late or not at all ──

    def test_a_turn_that_ended_long_before_the_goal_is_not_still_running(self):
        # Mack's last prompt at 0; its turn ends at 600; wake-ups carry on to
        # 3 h and on. @agent_turn_start stays 0 all along.
        self.turn(0, 600)
        for s in range(900, 11400, 900):
            self.turn(s, s + 600, mack=False)
        self.est("X", 30, at=10800, me={**self.me, "turn_start": T})
        self.goal("--end", "--sid", "S1", "--at", str(T + 11400), at=11410, me={})
        self.goal("--reopen", "--sid", "S1", "--ended", str(T + 11400), at=18000, me={})
        self.assertEqual(self.q(18060, turn=0)["etr"], 19.0)

    def test_sleep_is_known_the_moment_it_wakes(self):
        # mac-vitals has no sample since the wake: it knows nothing yet
        self.naps = [[660, 30000]]
        self.est("X", 60)
        self.assertEqual(self.q(600, turn=0)["etr"], 50.0)
        self.assertEqual(self.q(30030, turn=0)["etr"], 48.5)  # 10 min, 60 s before the nap, 30 s after
        # ... then it does (a little off, as its samples are): not taken twice
        self.sleep = [[T + 700, T + 30000]]
        self.assertEqual(self.q(30090, turn=0)["etr"], 47.5)
        self.turn(0, 30120)
        self.goal("--end", "--sid", "S1", "--at", str(T + 30120), at=30125, me={})
        self.assertEqual(self.rows()[-1]["scores"][0]["actual"], 13.0)

    def test_a_nap_before_macks_prompt_does_not_eat_the_turn(self):
        self.naps = [[1000, 30000]]
        self.est("X", 60)
        self.turn(0, 600)
        self.assertEqual(self.q(600, turn=0)["etr"], 50.0)
        self.assertEqual(self.q(30600, turn=30300)["etr"], 45.0)  # his prompt at 30300, first look 5 min on

    def test_without_the_pair_of_clocks_mac_vitals_says(self):
        self.naps, self.sleep = [], [[T + 700, T + 5000]]
        self.est("X", 60)
        self.assertEqual(self.q(600, turn=0)["etr"], 50.0)
        self.boot = 5100  # rebooted: the clock went back
        self.assertAlmostEqual(self.q(5300, turn=0)["etr"], 60 - 1000 / 60, delta=0.06)
        self.boot = 6000  # rebooted, and up longer than the last look's clock said
        self.assertAlmostEqual(self.q(6900, turn=0)["etr"], 60 - 2600 / 60, delta=0.06)

    def test_the_real_clocks_are_read(self):
        c = AT.awake_clock()
        if sys.platform == "darwin":
            self.assertGreater(c[0], 0)
            self.assertLess(c[1], AT.time.time())
        old = getattr(AT.time, "CLOCK_UPTIME_RAW", None)
        if old is not None:
            del AT.time.CLOCK_UPTIME_RAW
            try:
                self.assertIsNone(AT.awake_clock())
            finally:
                AT.time.CLOCK_UPTIME_RAW = old

    def test_a_pause_never_resumed_ends_at_the_next_turn(self):
        self.est("X", 60)
        self.turn(0, 650)
        SleepAndPause.pause(self, 600)
        self.assertAlmostEqual(self.q(3000, turn=0)["etr"], 60 - 650 / 60, delta=0.06)
        # Mack simply prompts it at 3600, no resume key
        self.assertAlmostEqual(self.q(4200, turn=3600)["etr"], 60 - 1250 / 60, delta=0.06)
        self.turn(3600, 4800)
        self.assertAlmostEqual(self.q(4860, turn=3600)["etr"], 60 - 1910 / 60, delta=0.06)

    def test_a_prompt_soon_after_the_pause_counts_once_it_is_no_pause_reply(self):
        self.est("X", 60)
        self.turn(0, 650)
        SleepAndPause.pause(self, 600)
        a = [self.q(at, turn=900) for at in range(960, 1500, 60)]
        self.turn(900, 1500)
        a += [self.q(at, turn=900) for at in range(1500, 1800, 60)]
        for x, y in zip(a, a[1:]):
            self.assertLessEqual(y["etr"], x["etr"])
        self.assertAlmostEqual(a[5]["etr"], 60 - (650 + 360) / 60, delta=0.06)  # at 1260

    def test_the_clock_never_raises_it_across_a_sleep_a_pause_and_an_end(self):
        self.naps = [[1230, 9030]]
        self.est("X", 200, me={**self.me, "turn_start": T})
        turns = {600: (0, 600, True), 9600: (900, 9600, True), 12600: (11400, 12600, True),
                 14400: (13800, 14400, False), 16500: (15000, 16500, True)}
        starts = [0, 900, 11400, 15000]  # (a wake does not restamp it)
        said = []
        for at in list(range(60, 1201, 60)) + list(range(9060, 12601, 60)) + list(range(13860, 18001, 60)):
            for e in [e for e in sorted(turns) if e <= at]:
                self.turn(*turns.pop(e)[:2], mack=e != 14400)
            if at == 9300:
                self.sleep = [[T + 1500, T + 9000]]  # mac-vitals has it only now
                SleepAndPause.pause(self, 9290)      # paused, never resumed; prompted at 11400
            said.append((at, self.q(at, turn=max(s for s in starts if s <= at))))
            if at == 12600:
                self.goal("--end", "--sid", "S1", "--at", str(T + 12600), at=12606, me={})
                self.goal("--reopen", "--sid", "S1", "--ended", str(T + 12600), at=13800, me={})
        for (_, a), (at, b) in zip(said, said[1:]):
            self.assertLessEqual(b["etr"], a["etr"], at)
            self.assertGreaterEqual(b["over"], a["over"], at)
        # 0-1230, 9030-9600, 11400-12600 and 13800-18000 were work (less the
        # minute between the last look and each of his two prompts)
        self.assertAlmostEqual(said[-1][1]["etr"], 200 - (1230 + 570 + 1200 + 4200 - 120) / 60, delta=0.2)

    # ── scores ──

    def test_every_estimate_is_scored_and_the_first_one_is_the_record(self):
        self.est("X", 10)
        self.est("X", 30, at=600, why="more to it")
        self.est("X", 5, at=1770)
        self.run_at("milestone", "--done", at=1800)
        d = self.rows()[-1]
        # (the last one was half a minute before the end: not scored)
        self.assertEqual([(s["likely"], s["actual"]) for s in d["scores"]], [(10, 30), (30, 20)])
        ms = {d["id"]: {**self.rows()[0], "status": "done", "end": d}}
        self.assertEqual(AT.track_record(ms, self.me)[0], [d["scores"][0]])
        out = self.run_at("stats", at=1900).stdout
        self.assertIn("goal estimates: 1 goals; median actual/estimate x3.00, 0% within 2x, 0% under worst", out)

    def test_the_track_record_is_the_tabs_own_from_three(self):
        for n in range(2):
            self.past(f"a {n}", 20, est=10)
        for n in range(3):
            self.past(f"b {n}", 10, est=10, sid="S2")
        self.assertIn("every tab's 5 scored goals): median actual/estimate x1.00, 100% within 2x, 60% under worst",
                      self.goal("--brief").stdout)
        self.past("c", 20, est=10)
        self.assertIn("this tab's 3 scored goals): median actual/estimate x2.00", self.goal("--brief").stdout)

    def test_the_brief_fits_and_says_what_to_do(self):
        b = self.goal("--brief").stdout
        for x in ("agent-time goal \"<what", "--worst", "[sub]", "open goal: none", "track record: none yet",
                  "review ", "2/3", "waiting on Mack"):
            self.assertIn(x, b)
        for n in range(7):
            self.past("a very long goal name that goes on and on " * 2 + str(n), 25, est=20, at=-90000 + n)
        self.est("the goal " * 13, 25, why="x")
        b = self.goal("--brief", at=60).stdout
        self.assertLessEqual(len(b), AT.GOAL_BRIEF_MAX + 1)
        self.assertIn("20m->25m", b)
        self.assertIn("~24m left", b)
        self.assertIn("waiting on Mack", b)
        self.assertEqual(len([x for x in self.rows() if x["ev"] == "m_start"]), 8)  # a brief writes nothing

    # ── etr with and without one ──

    def test_without_an_estimated_goal_etr_is_as_before(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        a = self.q(600, extra=("--pct", "20"))
        self.assertEqual((a["id"], a["kind"]), ("aJ", "prior"))
        self.assertNotIn("goal", a)
        self.assertEqual(self.q(600, extra=("--pct", "20", "--job")), a)
        self.run_at("milestone", "build 1", at=0)
        b = self.q(600, extra=("--pct", "20"))
        self.assertEqual({k: v for k, v in b.items() if k != "basis"}, {k: v for k, v in a.items() if k != "basis"})

    def test_a_goal_answers_for_the_main_agent_only_and_the_checkpoint_goes_on(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aU", ts=10, level="unit", sid="S1", agent_id="k1", desc="", round=1)
        want = self.q(600, extra=("--pct", "20", "--typed", "500"))["etr"]
        self.est("X", 20)
        e = self.q(600, extra=("--pct", "20", "--typed", "500"), log=True)
        self.assertEqual((e["kind"], e["etr"]), ("goal", 10.0))
        c = [x for x in self.events() if x["ev"] == "etr"]
        self.assertEqual(len(c), 1)
        self.assertEqual((c[0]["id"], c[0]["goal"], c[0]["typed"]), ("aJ", e["id"], 500))
        self.assertAlmostEqual(c[0]["pred"], want, delta=0.06)  # the formula's, never the goal's
        self.assertEqual(self.q(600, extra=("--job",))["id"], "aJ")
        self.assertEqual(self.j("etr", "aJ", at=600, log=False)["id"], "aJ")
        self.assertEqual(self.q(600, extra=("--agent-id", "k1"))["id"], "aU")
        self.assertEqual(json.loads(self.run_at("etr", "--for", "X", "--json", at=600, log=False).stdout)["kind"],
                         "milestone")

    def test_a_goal_answers_with_no_job_open(self):
        self.est("X", 20)
        r = self.run_at("etr", "--json", *self.WHO, at=60, me={}, log=True)
        self.assertEqual((json.loads(r.stdout)["etr"], r.stderr), (19.0, ""))

    def test_a_report_is_answered_before_its_checkpoint_is_written(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.est("X", 20)
        e = self.q(60, log=True, extra=("--pct", "20"), extra_env={"AGENT_TIME_SYNC": None})
        self.assertEqual(e["etr"], 19.0)
        for _ in range(200):
            c = [x for x in self.events() if x["ev"] == "etr"]
            if c:
                break
            time.sleep(0.05)
        self.assertEqual([x.get("goal") for x in c], [e["id"]])

    def test_a_goal_that_cannot_be_measured_says_so(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", win="@1")
        a = self.j("etr", "--win", "@1", at=60, me={}, log=False)
        self.assertNotIn("goal_error", a)
        self.seed({"ev": "m_start", "id": "m1", "ts": T, "name": "b", "series": "b", "sid": 5, "win": "@1"},
                  {"ev": "m_est", "id": "m1", "ts": T, "likely": 9, "worst": 9})
        b = self.j("etr", "--win", "@1", at=60, me={}, log=True)
        self.assertEqual((b["id"], b["goal_error"], b["etr"]), ("aJ", True, a["etr"]))
        self.assertEqual(len([x for x in self.events() if x["ev"] == "etr"]), 1)

    def test_a_jobs_answer_says_when_it_opened(self):
        self.hook(ev="auto_open", id="aJ", ts=30, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aU", ts=40, level="unit", sid="S1", agent_id="k1", desc="", round=1)
        self.assertEqual(self.q(600)["job_at"], T + 30)
        self.assertNotIn("job_at", self.q(600, extra=("--agent-id", "k1")))
        self.est("X", 20, at=60)
        self.assertNotIn("job_at", self.q(600))

    def test_a_bare_goal_answer_never_opens_the_task_log(self):
        self.est("X", 20)
        os.mkfifo(os.path.join(self.state, "tasks.jsonl"))  # (reading it would hang)
        self.assertEqual(self.q(60)["etr"], 19.0)

    def test_another_session_on_a_reused_window_has_no_goal(self):
        self.est("X", 20)
        self.hook(ev="auto_open", id="aN", ts=0, level="job", sid="S9", win="@1")
        e = self.j("etr", "--sid", "S9", "--win", "@1", at=60, me={}, log=False)
        self.assertEqual(e["id"], "aN")
        # the same session in another window keeps it, its running turn counted
        self.turn(0, 300)
        e = self.j("etr", "--sid", "S1", "--win", "@5", "--turn-start", str(T + 900), at=960, me={}, log=False)
        self.assertEqual(e["etr"], 14.0)

    def test_a_damaged_log_crashes_no_reader_and_loses_no_new_row(self):
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        start = {"ev": "m_start", "id": "m1", "ts": T, "name": "b 1", "series": "b", "sid": "S1", "win": "@1"}
        self.seed({**start, "id": "../../x", "ts": T - 9}, {"ev": "m_est", "id": "../../x", "ts": T - 9, "likely": 9, "worst": 9},
                  {"ev": "m_done", "id": "../../x", "ts": T - 8, "active_s": "?", "scores": [3, {"likely": "a"}, {}]},
                  start, {"ev": "m_est", "id": "m1", "ts": T}, {"ev": "m_est", "id": "m1", "ts": T, "likely": True, "worst": 5},
                  {"ev": "m_est", "id": "m1", "ts": float("nan"), "likely": 5, "worst": 5},
                  {"ev": "m_est", "id": "m1", "ts": T, "likely": 10 ** 400, "worst": 5},
                  {"ev": "m_est", "id": "m9", "ts": T, "likely": 5, "worst": 5}, {"ev": "m_keep", "id": None, "ts": T},
                  {"ev": "m_reopen", "id": "m1", "ts": T}, {"ev": "m_reopen", "id": "../../x", "ts": T})
        self.assertEqual(self.q(60)["id"], "aJ")  # no usable estimate: no goal
        for args in ((), ("--brief",), ("--json",)):
            self.assertNotIn("Traceback", self.goal(*args, at=60).stderr)
        self.run_at("stats", at=60)
        self.run_at("milestone", "--list", at=60)
        with open(os.path.join(self.state, "milestones.jsonl"), "a") as f:
            f.write('{"ev": "m_est", "id": "m1", "li')  # cut off mid-write
        self.est("b 1", 20, at=60)
        self.assertEqual(self.q(120)["etr"], 19.0)
        # its record of what was seen is damaged: the logs alone, no crash
        for text in ("{", "[]", '{"work": [[1]], "sleep": 3}'):
            with open(os.path.join(self.state, "goal-seen", "m1.json"), "w") as f:
                f.write(text)
            self.assertEqual(self.q(180)["etr"], 18.0)

    def test_parallel_commands_leave_one_goal_open(self):
        env = {**os.environ, "HOME": self.home, "AGENT_TIME_DIR": self.state, "AGENT_PROGRESS_LOG": self.plog,
               "AGENT_PROGRESS_COMPLIANCE": self.clog, "AGENT_TIME_NOW": str(T), "AGENT_TIME_SLEEP": "",
               "AGENT_TIME_SELF": json.dumps(self.me), "AGENT_TIME_WINDOWS": "",
               "AGENT_TIME_PAUSE_LOG": os.path.join(self.tmp.name, "nolog")}
        ps = [subprocess.Popen([sys.executable, "-I", BIN, "goal", f"g {'abcdef'[n]}", "--step", "a=5", "--worst", "9",
                                "--last", "done"],
                               env=env, stdout=subprocess.DEVNULL) for n in range(6)]
        self.assertEqual([p.wait(60) for p in ps], [0] * 6)
        ev = [x["ev"] for x in self.rows()]
        self.assertEqual((ev.count("m_start"), ev.count("m_est"), ev.count("m_done")), (6, 6, 5))


class StalePct(Base):
    """2026-12-22: tmux-mcp's auto refresh passed K's last reported 76%,
    made at 15:25, all night; read as current, the pace term grew K's ETR
    with the clock to 8h50 by 01:00 while the model said a minute. --pct-at
    says when the pct was reported: its pace is aged by the work since, and
    a spent one says nothing."""

    def setUp(self):
        super().setUp()
        self.hook(ev="auto_open", id="aJ", ts=0, level="job", sid="S1", win="@1")
        self.turn(0, 50000)  # one turn line across it all: every second is active

    def reports(self, *rows):
        """Its own reports, as the progress tool logs them."""
        for pct, at in rows:
            self.run_at("etr", "--pct", str(pct), "--sid", "S1", "--win", "@1", at=at, me={})

    def q(self, pct, at, pct_at=None):
        extra = ("--pct-at", str(T + pct_at)) if pct_at is not None else ()
        return self.j("etr", "--pct", str(pct), "--sid", "S1", "--win", "@1", *extra, at=at, me={}, log=False)

    def test_a_frozen_pct_no_longer_grows_the_etr_with_the_clock(self):
        self.reports((10, 600), (40, 3600), (76, 7200))
        # (as read now: a fresh 76% at each moment grows with the clock)
        frozen = [self.q(76, at, pct_at=at)["etr"] for at in (20000, 30000, 40000)]
        self.assertGreater(frozen[2], frozen[0] * 1.5)
        # the pace (38 min left at 2 h) is long spent: the model alone, as
        # with no pct at all
        for at in (20000, 30000, 40000):
            aged = self.q(76, at, pct_at=7200)
            alone = self.j("etr", "--sid", "S1", "--win", "@1", at=at, me={}, log=False)
            self.assertEqual((aged["etr"], aged["kind"]), (alone["etr"], alone["kind"]))
            self.assertLess(aged["etr"], self.q(76, at, pct_at=at)["etr"])

    def test_a_pace_still_running_is_counted_down_and_a_fresh_one_is_now(self):
        # 40% at 60 min: 90 min left by pace then; 10 min later, 80 by pace
        # (not 105, as a 40% read at 70 min would say)
        self.reports((10, 600), (40, 3600))
        old = self.q(40, 4200, pct_at=4200)
        aged = self.q(40, 4200, pct_at=3600)
        self.assertLess(aged["etr"], old["etr"])
        self.assertIn(aged["kind"], ("pace", "model+pace"))
        # a reading under a minute old is a reading now
        self.assertEqual(self.q(40, 4200, pct_at=4170)["etr"], old["etr"])

    def test_a_query_with_the_last_reported_pct_is_that_reading(self):
        # tmux-mcp's seed over a report carries the 76% on with no time: the
        # task's own record says when it was reported. Another pct, or a
        # report (--log), is a reading now.
        self.reports((10, 600), (40, 3600), (76, 7200))
        for at in (20000, 40000):
            self.assertEqual(self.q(76, at)["etr"], self.q(76, at, pct_at=7200)["etr"])
        self.assertNotEqual(self.q(80, 40000)["etr"], self.q(80, 40000, pct_at=7200)["etr"])

    def test_the_latest_report_of_that_pct_counts_even_one_with_no_check(self):
        # 76% at 60 min, again at 90 (the reviewer's case): the 90-min one,
        # as tmux-mcp's first refresh passes it, so the row does not jump
        self.reports((10, 600), (40, 1800), (76, 3600), (76, 5400))
        self.assertEqual(self.q(76, 5700)["etr"], self.q(76, 5700, pct_at=5400)["etr"])
        # a report whose agent-time timed out: its progress-log line only
        # (etr_src kept), no check; still the reading's time
        self.add(self.plog, [{"ts": T + 6000, "win": "@1", "sid": "S1", "pct": 85, "etr": 9, "etr_src": "kept"}])
        self.assertEqual(self.q(85, 30000)["etr"], self.q(85, 30000, pct_at=6000)["etr"])
        # (long spent by 30000: the model alone, as with no pct)
        alone = self.j("etr", "--sid", "S1", "--win", "@1", at=30000, me={}, log=False)
        self.assertEqual(self.q(85, 30000)["etr"], alone["etr"])


class EtrLogCutoff(Base):
    """2026-12-21: the progress tool's etr read the whole progress and
    compliance logs (~27k rows) and scanned the progress log once per open
    subagent, and missed its 450 ms (a refused report). It now reads them
    from LOG_SINCE_MARGIN_S before the oldest task it may measure; the
    answers must not change."""

    pause = SleepAndPause.pause
    DAY = 3 * 86400  # the job opens this long after the old rows

    def test_a_pause_from_before_the_cutoff_still_ends_where_it_did(self):
        # Paused at 0, never resumed; the session worked again at 600-700
        # (that ends the pause). Days later a job opens and its first turn
        # is still running: only a report at DAY+500 is in the logs since.
        # Read from the cutoff alone, the pause would run to DAY+500 and eat
        # the job's first 500 s.
        D = self.DAY
        self.turn(600, 700)
        self.hook(ev="auto_open", id="aJ", ts=D, level="job", sid="S1", win="@1")
        self.add(self.plog, [{"ts": T + D + 500, "win": "@1", "sid": "S1", "pct": 20}])
        base = self.j("etr", "--pct", "50", "--sid", "S1", "--win", "@1", at=D + 600, me={})
        self.pause(0)
        e = self.j("etr", "--pct", "50", "--sid", "S1", "--win", "@1", at=D + 600, me={})
        self.assertAlmostEqual(base["elapsed"], 10.0, delta=0.1)
        self.assertEqual(e["elapsed"], base["elapsed"])

    def test_old_rows_change_nothing(self):
        # Rows of a long-finished session, days before the open job: the
        # answer with them is the answer without them.
        D = self.DAY
        self.hook(ev="auto_open", id="aJ", ts=D, level="job", sid="S1", win="@1")
        self.hook(ev="auto_open", id="aU1", ts=D + 100, level="unit", sid="S1", agent_id="k1",
                  agent_type="general-purpose", desc="", round=1)
        self.add(self.plog, [{"ts": T + D + 300, "sid": "S1", "agent_id": "k1", "pct": 30, "etr": 6, "relayed": True}])
        self.turn(D, D + 400)
        a = self.j("etr", "--pct", "40", "--sid", "S1", "--win", "@1", at=D + 600, me={}, log=False)
        self.add(self.clog, [{"ts": T + x, "sid": "OLD", "agent_id": None, "turn_s": 50} for x in range(100, 5000, 100)])
        self.add(self.plog, [{"ts": T + x, "sid": "OLD", "win": "@9", "pct": 10, "etr": 3} for x in range(100, 5000, 100)])
        b = self.j("etr", "--pct", "40", "--sid", "S1", "--win", "@1", at=D + 600, me={}, log=False)
        self.assertEqual({k: v for k, v in a.items() if k != "basis"}, {k: v for k, v in b.items() if k != "basis"})
        self.assertEqual(len(b["kids"]), 1)

    def test_read_from_skips_only_rows_it_can_date(self):
        p = os.path.join(self.tmp.name, "x.jsonl")
        with open(p, "w") as f:
            f.write('{"ts":100,"a":1}\n{"ts": 200.5, "a":2}\n{"a":3,"ts":50}\nnot json\n{"ts":300}\n')
        self.assertEqual([r.get("a") for r in AT._read_jsonl(p, since=150)], [2, 3, None])
        self.assertEqual(len(AT._read_jsonl(p)), 4)

    def test_progress_rows_by_task_match_a_full_scan(self):
        rows = [{"ts": 10, "win": "@1", "sid": "S1"}, {"ts": 11, "sid": "S1", "relayed": True},
                {"ts": 12, "sid": "S1", "win": "@2"}, {"ts": 13, "agent_id": "k1", "sid": "S1"},
                {"ts": "x", "win": "@1"}, {"ts": 14, "win": "@1"}, {"ts": 15, "sid": "S1"}]
        old = AT.read_jsonl
        AT.read_jsonl = lambda path: rows
        AT._PIDX.clear()
        try:
            got = lambda task, a=0, b=99: [r["ts"] for r in AT.task_reports(task, a, b)]
            self.assertEqual(got({"win": "@1", "sid": "S1"}), [10, 12, 14, 15])
            self.assertEqual(got({"win": "@1"}), [10, 14])
            self.assertEqual(got({"sid": "S1"}), [10, 12, 15])
            self.assertEqual(got({"agent_id": "k1", "win": "@1"}), [13])
            self.assertEqual(got({"win": "@1", "sid": "S1"}, 11, 14), [12, 14])
        finally:
            AT.read_jsonl = old
            AT._PIDX.clear()


class Tails(unittest.TestCase):
    def task(self, id_, status="done", level="job", parent=None, **end):
        return {"id": id_, "status": status, "level": level, "parent": parent, "end": end or None}

    def tasks(self, *ts):
        return {t["id"]: t for t in ts}

    def test_tail_s_wins_then_the_wall_gap_clipped_and_waits_on_mack_skipped(self):
        ts = self.tasks(
            self.task("j1", ts=1000, active_s=600, tail_s=60),
            self.task("c1", level="unit", parent="j1", ts=500),
            self.task("j2", ts=1000, active_s=100, why="stop"),        # gap 400 s, clipped to its 100 s active
            self.task("c2", level="unit", parent="j2", ts=600),
            self.task("j3", ts=9000, active_s=900, why="next prompt"),  # waiting on Mack: skipped
            self.task("c3", level="unit", parent="j3", ts=600),
            self.task("j4", ts=1000, active_s=600, why="stop"),        # no children: not a sample
        )
        med, n = AT.tail_stats(ts)
        self.assertEqual(n, 2)
        self.assertAlmostEqual(med, (1.0 + 100 / 60) / 2)

    def test_a_child_closing_after_its_parent_is_no_sample(self):
        ts = self.tasks(self.task("j1", ts=1000, active_s=600, why="stop"),
                        self.task("c1", level="unit", parent="j1", ts=1200))
        self.assertEqual(AT.tail_stats(ts), (0.0, 0))

    def test_job_tail_s_is_active_time_after_the_last_child(self):
        ts = self.tasks(self.task("j1", status="open", end=None),
                        self.task("c1", level="unit", parent="j1", ts=T + 400),
                        self.task("c2", level="unit", parent="j1", ts=T + 700))
        ts["j1"]["end"] = None
        m = {"active_s": 900.0, "iv": [(T, T + 500), (T + 600, T + 1000)]}
        self.assertEqual(AT.job_tail_s(ts["j1"], ts, m), 300.0)  # 900 active, 600 of it by T+700
        self.assertIsNone(AT.job_tail_s(ts["c1"], ts, m))  # a unit has no tail

    def test_a_child_closed_but_not_yet_written_done_counts_at_its_close(self):
        # finalize measures the parent (opened first) before its child in one pass
        ts = self.tasks(self.task("j1", status="closing", end=None),
                        self.task("c1", level="unit", parent="j1", ts=T + 100),
                        {"id": "c2", "status": "closing", "level": "unit", "parent": "j1", "end": None,
                         "close": {"ts": T + 700, "why": "stop"}})
        ts["j1"]["end"] = None
        self.assertEqual(AT.last_child_end(ts["j1"], ts), T + 700)


if __name__ == "__main__":
    unittest.main()
