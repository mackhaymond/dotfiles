"""codex-pool, codex-limit and the Codex limit rules in agent-pause.py
(docs/agent-pause.md, "Codex tabs").

Everything runs on fake logins in a scratch CODEX_HOME (fake JWTs, never a
real token), a scratch state dir and a fake `tmux` that logs its arguments.
The status-module test uses a private tmux server (`tmux -L`, -f /dev/null,
killed in tearDown). Run with unittest or pytest.
"""
import base64
import contextlib
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]   # the chezmoi source
POOL = ROOT / "dot_local/bin/executable_codex-pool"
LIMIT = ROOT / "dot_local/bin/executable_codex-limit"
SCRIPTS = HERE.parent / "scripts"
MODULE = HERE.parent / "catppuccin-custom/executable_codex_cli.sh"
NOW = 1797300000   # 2026-12-14


def b64(obj):
    return base64.urlsafe_b64encode(json.dumps(obj).encode()).decode().rstrip("=")


def fake_auth(email, acct, user, plan="plus", secret="x"):
    claims = {"email": email, "https://api.openai.com/auth": {
        "chatgpt_account_id": acct, "chatgpt_user_id": user, "chatgpt_plan_type": plan}}
    idt = "%s.%s.sig" % (b64({"alg": "none"}), b64(claims))
    return json.dumps({"OPENAI_API_KEY": None, "auth_mode": "chatgpt", "last_refresh": "2026-12-14T00:00:00Z",
                       "tokens": {"id_token": idt, "access_token": "at-" + secret, "refresh_token": "rt-" + secret,
                                  "account_id": acct}})


def token_line(ts, windows, reached=None):
    rl = {"limit_id": "codex", "primary": None, "secondary": None, "credits": None,
          "plan_type": "plus", "rate_limit_reached_type": reached}
    for slot, (used, mins, resets) in zip(("primary", "secondary"), windows):
        rl[slot] = {"used_percent": used, "window_minutes": mins, "resets_at": resets}
    iso = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(ts))
    return json.dumps({"timestamp": iso, "type": "event_msg",
                       "payload": {"type": "token_count", "info": None, "rate_limits": rl}})


class Env:
    """A scratch world: CODEX_HOME, state, cache, sessions, fake tmux."""

    def __init__(self):
        self.root = Path(tempfile.mkdtemp(prefix="codex-pool-test-"))
        self.codex_home = self.root / "codex"
        self.state = self.root / "state"
        self.out = self.root / "codex-pool.json"
        self.sessions = self.codex_home / "sessions"
        self.records = self.root / "tmux-assistant-resurrect"
        for d in (self.codex_home, self.sessions, self.records):
            d.mkdir(parents=True)
        self.tmux_log = self.root / "tmux.log"
        self.tmux = self.root / "faketmux"
        # logs its arguments; prints tmux-out/<verb> when that file exists
        (self.root / "tmux-out").mkdir()
        self.tmux.write_text("#!/bin/sh\nprintf '%%s\\n' \"$*\" >> %s\nf=%s/tmux-out/$1\n"
                             "[ -f \"$f\" ] && cat \"$f\"\nexit 0\n" % (self.tmux_log, self.root))
        self.tmux.chmod(0o755)
        self.ap_log = self.root / "agent-pause.log"
        self.ap = self.root / "agent-pause.py"
        self.ap.write_text("#!/bin/sh\necho \"$*\" >> %s\n" % self.ap_log)
        self.ap.chmod(0o755)
        self.env = dict(os.environ, CODEX_HOME=str(self.codex_home), CODEX_POOL_HOME=str(self.state),
                        CODEX_POOL_OUT=str(self.out), CODEX_POOL_USAGE=str(self.root / "usage.json"),
                        CODEX_POOL_RAW=str(self.root / "usage-raw-codex.json"),
                        CODEX_POOL_SESSIONS=str(self.sessions), CODEX_POOL_TMUX="none",
                        CODEX_POOL_CODEXBAR=str(self.root / "no-codexbar"),
                        TMUX_ASSISTANT_RESURRECT_DIR=str(self.records), CODEX_POOL_NOW=str(NOW),
                        CODEX_LIMIT_POOL=str(POOL), CODEX_LIMIT_TMUX=str(self.tmux),
                        CODEX_LIMIT_AGENT_PAUSE=str(self.ap), CODEX_LIMIT_NOTIFY="/usr/bin/true",
                        # agent-refresh's lock and journal (codex-limit takes that lock): scratch
                        XDG_STATE_HOME=str(self.root / "xdg"))
        self.env.pop("TMUX", None)

    def login(self, email, acct, user, plan="plus", secret="x"):
        (self.codex_home / "auth.json").write_text(fake_auth(email, acct, user, plan, secret))
        os.chmod(self.codex_home / "auth.json", 0o600)

    def live(self):
        return (self.codex_home / "auth.json").read_text()

    def pool(self, *args, check=True):
        r = subprocess.run([sys.executable, str(POOL), *args], env=self.env, capture_output=True, text=True,
                           timeout=60)
        if check and r.returncode not in (0, 3):
            raise AssertionError("codex-pool %s: rc %d\n%s%s" % (args, r.returncode, r.stdout, r.stderr))
        return r

    def limit(self, *args):
        return subprocess.run([sys.executable, str(LIMIT), *args], env=self.env, capture_output=True,
                              text=True, timeout=60)

    def view(self):
        return json.loads(self.out.read_text())

    def state_json(self):
        return json.loads((self.state / "pool.json").read_text())

    def put_state(self, p):
        self.state.mkdir(parents=True, exist_ok=True)
        (self.state / "pool.json").write_text(json.dumps(p))

    def codexbar(self, used=10, mins=1440):
        """A fake codexbar answering one usage reading; logs its calls."""
        cb = self.root / "codexbar"
        ans = [{"usage": {"primary": {"usedPercent": used, "windowMinutes": mins,
                                      "resetsAt": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(NOW + 7200))}}}]
        cb.write_text("#!/bin/sh\necho call >> %s/codexbar.calls\ncat <<'EOF'\n%s\nEOF\n"
                      % (self.root, json.dumps(ans)))
        cb.chmod(0o755)
        self.env["CODEX_POOL_CODEXBAR"] = str(cb)
        return self.root / "codexbar.calls"

    def rollout(self, name, lines, day=NOW):
        sub = self.sessions / time.strftime("%Y/%m/%d", time.localtime(day))
        sub.mkdir(parents=True, exist_ok=True)
        p = sub / ("rollout-%s.jsonl" % name)
        with open(p, "a") as f:
            for l in lines:
                f.write(l + "\n")
        os.utime(p, (NOW, NOW))
        return p

    def cleanup(self):
        shutil.rmtree(self.root, ignore_errors=True)


def load(path, name):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class PoolTests(unittest.TestCase):
    def setUp(self):
        self.w = Env()

    def tearDown(self):
        self.w.cleanup()

    def test_one_login_has_nothing_to_swap(self):
        self.w.login("a@example.com", "acct-a", "user-a")
        r = self.w.pool("add", "main")
        self.assertIn("saved 'main'", r.stdout)
        r = self.w.pool("next", "--no-fetch")
        self.assertEqual(r.returncode, 3)
        self.assertIn("only one Codex login", r.stdout)
        self.assertIn("nothing to swap", self.w.pool("list").stdout)

    def test_profiles_are_private_and_never_print_tokens(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="SECRETA")
        self.w.pool("add", "main")
        prof = self.w.state / "profiles/main.json"
        self.assertEqual(stat.S_IMODE(prof.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE((self.w.state / "profiles").stat().st_mode), 0o700)
        out = self.w.pool("list").stdout + self.w.pool("list", "--json").stdout + self.w.out.read_text()
        self.assertNotIn("SECRETA", out)
        self.assertIn("a@example.com", out)

    def test_use_swaps_atomically_and_keeps_the_old_login(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A1")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B1")
        self.w.pool("add", "b")
        # A's tokens rotate while it is live; the swap away must keep them.
        self.w.pool("use", "a")
        self.w.login("a@example.com", "acct-a", "user-a", secret="A2")
        self.w.pool("use", "b")
        self.assertIn("B1", self.w.live())
        self.assertIn("A2", (self.w.state / "profiles/a.json").read_text())
        self.assertEqual(stat.S_IMODE((self.w.codex_home / "auth.json").stat().st_mode), 0o600)
        backups = list((self.w.state / "backups").iterdir())
        self.assertTrue(any("A2" in b.read_text() for b in backups))
        self.assertEqual([p.name for p in self.w.codex_home.iterdir() if p.name.startswith(".codex-pool")], [])

    def test_an_unsaved_live_login_is_saved_before_a_swap(self):
        self.w.login("b@example.com", "acct-b", "user-b", secret="B1")
        self.w.pool("add", "b")
        self.w.login("c@example.com", "acct-c", "user-c", secret="C1")   # `codex login` by hand
        r = self.w.pool("use", "b")
        self.assertIn("saved the live login as 'c'", r.stdout)
        self.assertIn("C1", (self.w.state / "profiles/c.json").read_text())
        self.assertIn("B1", self.w.live())

    def test_next_picks_the_most_room_and_honours_the_reserve(self):
        for n, s in (("a", "A"), ("b", "B"), ("c", "C")):
            self.w.login("%s@example.com" % n, "acct-" + n, "user-" + n, secret=s)
            self.w.pool("add", n)
        self.w.pool("use", "a")
        p = json.loads((self.w.state / "pool.json").read_text())
        keys = {n: p["profiles"][n]["key"] for n in "abc"}
        for n, used in (("a", 100), ("b", 40), ("c", 90)):
            p["readings"][keys[n]] = {"windows": {"10080": {"used": used, "resets_at": NOW + 86400}},
                                      "as_of": NOW - 60, "source": "endpoint"}
        p["profiles"]["b"]["reserve"] = 65   # b's cap 35: 40 is inside it
        (self.w.state / "pool.json").write_text(json.dumps(p))
        r = self.w.pool("next", "--auto", "--no-fetch", "--json")
        res = json.loads(r.stdout)
        self.assertEqual(res["to"], "c")
        self.assertIn("C", self.w.live())
        self.w.pool("use", "a")
        r = self.w.pool("use", "b", check=False)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("reserve", r.stderr)
        self.assertEqual(self.w.pool("use", "b", "--allow-reserve").returncode, 0)

    def test_a_reset_window_counts_as_empty(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B")
        self.w.pool("add", "b")
        self.w.pool("use", "a")
        p = json.loads((self.w.state / "pool.json").read_text())
        kb = p["profiles"]["b"]["key"]
        p["readings"][kb] = {"windows": {"300": {"used": 100, "resets_at": NOW - 10}}, "as_of": NOW - 3600}
        (self.w.state / "pool.json").write_text(json.dumps(p))
        res = json.loads(self.w.pool("next", "--auto", "--no-fetch", "--json").stdout)
        self.assertEqual(res["to"], "b")

    def test_sync_reads_rollout_rate_limits_and_publishes(self):
        self.w.login("a@example.com", "acct-a", "user-a")
        self.w.rollout("one", [token_line(NOW - 30, [(23, 300, NOW + 3600), (40, 10080, NOW + 3 * 86400)])])
        self.w.pool("sync")
        v = self.w.view()
        a = v["accounts"][0]
        self.assertTrue(a["active"])
        self.assertEqual([w["used"] for w in a["windows"]], [23, 40])
        self.assertEqual(a["source"], "rollout")
        self.assertTrue(v["display"]["show"])
        self.assertTrue(v["display"]["text"].startswith("5h 23% 7d 40% ("), v["display"]["text"])
        self.assertEqual(v["display"]["color"], "green")
        # Only appended lines are news: a second sync with nothing new changes nothing.
        before = (self.w.state / "pool.json").read_text()
        self.w.pool("sync")
        self.assertEqual(json.loads(before)["readings"], json.loads((self.w.state / "pool.json").read_text())["readings"])

    def test_sync_publishes_tmux_options(self):
        self.w.login("a@example.com", "acct-a", "user-a")
        self.w.rollout("one", [token_line(NOW - 30, [(85, 1440, NOW + 3600)])])
        env = dict(self.w.env, CODEX_POOL_TMUX=str(self.w.tmux))
        subprocess.run([sys.executable, str(POOL), "sync"], env=env, check=True, capture_output=True)
        log = self.w.tmux_log.read_text()
        self.assertIn("@codex_cli_text 1d 85%", log)
        self.assertIn("@codex_cli_color red", log)
        self.assertIn("@codex_cli_show 1", log)
        # The sidebar's set (agent-ui): a 1-day window is "weekly"; no 5 h window -> "".
        self.assertIn("@oai_weekly_used 85", log)
        self.assertIn("@oai_weekly_resets %d" % (NOW + 3600), log)
        self.assertIn("@oai_weekly_expected 96", log)   # 23 of 24 h gone
        self.assertIn("@oai_session_used  ;", log)   # set to ""
        self.assertIn("@oai_at %d" % (NOW - 30), log)
        self.assertIn("@oai_stale 0", log)
        self.assertIn("@oai_show 1", log)

    def test_idle_codex_is_hidden(self):
        self.w.login("a@example.com", "acct-a", "user-a")
        self.w.rollout("old", [token_line(NOW - 7 * 3600, [(5, 1440, NOW + 3600)])])
        self.w.pool("sync")
        self.assertFalse(self.w.view()["display"]["show"])

    def test_a_reading_is_attributed_by_its_window(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B")
        self.w.pool("add", "b")
        self.w.pool("use", "a")
        p = json.loads((self.w.state / "pool.json").read_text())
        ka, kb = p["profiles"]["a"]["key"], p["profiles"]["b"]["key"]
        p["readings"][kb] = {"windows": {"1440": {"used": 30, "resets_at": NOW + 5000}}, "as_of": NOW - 9000}
        p["switched_at"] = NOW - 7200
        (self.w.state / "pool.json").write_text(json.dumps(p))
        # A tab still on b reports b's window while a is live.
        self.w.rollout("b-tab", [token_line(NOW - 20, [(55, 1440, NOW + 5010)])])
        self.w.pool("sync")
        p = json.loads((self.w.state / "pool.json").read_text())
        self.assertEqual(p["readings"][kb]["windows"]["1440"]["used"], 55)
        self.assertNotIn(ka, p["readings"])

    def test_usage_json_endpoint_reading_by_email(self):
        self.w.login("a@example.com", "acct-a", "user-a")
        (self.w.root / "usage.json").write_text(json.dumps({"providers": {"codex": {
            "state": "ok", "fetched_at": NOW - 10, "session_used": None, "weekly_used": 7,
            "weekly_window_minutes": 1440, "weekly_resets_at": NOW + 4000}}}))
        (self.w.root / "usage-raw-codex.json").write_text(json.dumps({"usage": {"accountEmail": "a@example.com"}}))
        self.w.pool("sync")
        a = self.w.view()["accounts"][0]
        self.assertEqual(a["source"], "endpoint")
        self.assertEqual(a["endpoint_at"], NOW - 10)
        self.assertEqual(a["windows"][0]["used"], 7)

    def test_two_logins_pool_the_long_window(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B")
        self.w.pool("add", "b")
        p = json.loads((self.w.state / "pool.json").read_text())
        for n, used in (("a", 80), ("b", 20)):
            p["readings"][p["profiles"][n]["key"]] = {
                "windows": {"10080": {"used": used, "resets_at": NOW + 3 * 86400}}, "as_of": NOW - 60}
        (self.w.state / "pool.json").write_text(json.dumps(p))
        self.w.pool("sync")
        v = self.w.view()
        self.assertEqual(v["pool"]["used"], 50.0)
        self.assertTrue(v["display"]["text"].startswith("7d 50%"), v["display"]["text"])

    # -- review round: one test per finding ---------------------------------
    def test_add_never_puts_a_login_over_another_saved_one(self):
        """(1) `add a` while b is live and saved: refused, both files kept."""
        self.w.login("a@example.com", "acct-a", "user-a", secret="A1")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B1")
        self.w.pool("add", "b")
        r = self.w.pool("add", "a", check=False)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("already holds another login", r.stderr)
        self.assertIn("A1", (self.w.state / "profiles/a.json").read_text())
        self.assertIn("B1", (self.w.state / "profiles/b.json").read_text())
        p = self.w.state_json()
        self.assertEqual(sorted(p["profiles"]), ["a", "b"])
        self.assertNotEqual(p["profiles"]["a"]["key"], p["profiles"]["b"]["key"])

    def test_history_keeps_every_tab_on_its_login_across_switches(self):
        """(4) Two switches in a row: a process is judged by the login live
        when it started, not by "the one before the last switch"."""
        for n in "abc":
            self.w.login("%s@example.com" % n, "acct-" + n, "user-" + n, secret=n.upper())
            self.w.pool("add", n)
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 100)
        self.w.pool("use", "a")
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 200)
        self.w.pool("use", "b")
        p = self.w.state_json()
        k = {n: p["profiles"][n]["key"] for n in "abc"}
        cp = load(POOL, "codex_pool_hist")
        self.assertEqual(cp.account_at(p, NOW + 50), k["c"])
        self.assertEqual(cp.account_at(p, NOW + 150), k["a"])   # prev_live would say a too, but:
        self.assertEqual(cp.account_at(p, NOW + 250), k["b"])
        self.assertEqual(cp.account_at(p, NOW - 10 ** 6), k["a"])   # before any switch: the first login
        # A login changed by hand (`codex login`) dates from the file's mtime.
        self.w.login("d@example.com", "acct-d", "user-d", secret="D")
        os.utime(self.w.codex_home / "auth.json", (NOW + 300, NOW + 300))
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 400)
        self.w.pool("sync")
        h = self.w.state_json()["history"]
        self.assertEqual(h[-1][0], NOW + 300)
        self.assertEqual(cp.account_at(self.w.state_json(), NOW + 350), h[-1][1])
        self.assertEqual(cp.account_at(self.w.state_json(), NOW + 290), k["b"])

    def test_usage_json_with_a_shared_email_goes_to_the_live_login(self):
        """(5) Two logins, one email: the endpoint reading is the live one's."""
        self.w.login("same@example.com", "acct-1", "user-1", secret="P")
        self.w.pool("add", "personal")
        self.w.login("same@example.com", "acct-2", "user-1", plan="team", secret="T")
        self.w.pool("add", "team")
        (self.w.root / "usage.json").write_text(json.dumps({"providers": {"codex": {
            "state": "ok", "fetched_at": NOW + 10, "weekly_used": 33,
            "weekly_window_minutes": 10080, "weekly_resets_at": NOW + 86400}}}))
        (self.w.root / "usage-raw-codex.json").write_text(json.dumps({"usage": {"accountEmail": "same@example.com"}}))
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 20)
        self.w.pool("sync")
        p = self.w.state_json()
        team, personal = p["profiles"]["team"]["key"], p["profiles"]["personal"]["key"]
        self.assertEqual(p["readings"][team]["windows"]["10080"]["used"], 33)
        self.assertNotIn(personal, p["readings"])

    def test_a_refresh_write_back_right_after_a_switch_is_undone(self):
        """(9) A Codex on a writes a's refreshed tokens over the file just
        after the swap to b: b is put back, a's new tokens kept. Later, a
        hand `codex login` as a is left alone."""
        self.w.login("a@example.com", "acct-a", "user-a", secret="A1")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B1")
        self.w.pool("add", "b")
        self.w.pool("use", "a")
        self.w.pool("use", "b")
        self.w.login("a@example.com", "acct-a", "user-a", secret="A3")   # the write-back
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 30)
        self.w.pool("sync")
        self.assertIn("B1", self.w.live())
        self.assertIn("A3", (self.w.state / "profiles/a.json").read_text())
        self.assertIn("undid a write-back", (self.w.state / "log").read_text())
        self.w.login("a@example.com", "acct-a", "user-a", secret="A4")
        self.w.env["CODEX_POOL_NOW"] = str(NOW + 1000)
        self.w.pool("sync")
        self.assertIn("A4", self.w.live())

    def test_fetch_never_refreshes_a_login_a_running_codex_is_on(self):
        """(9) The saved login a running process is on is not fetched (its
        refresh token would be spent under it)."""
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B")
        self.w.pool("add", "b")
        calls = self.w.codexbar()
        p = self.w.state_json()
        ka, kb = p["profiles"]["a"]["key"], p["profiles"]["b"]["key"]
        p["history"] = [[0, ka], [9999999999, kb]]   # this test process started on a
        self.w.put_state(p)
        (self.w.records / ("codex-%d.json" % os.getpid())).write_text(json.dumps({"session_id": "s"}))
        self.w.pool("next", "--dry-run")
        self.assertFalse(calls.exists())
        self.assertIn("skipped, a running Codex is on it", (self.w.state / "log").read_text())
        (self.w.records / ("codex-%d.json" % os.getpid())).unlink()
        self.w.pool("next", "--dry-run")
        self.assertTrue(calls.exists())

    def test_a_swap_that_does_not_read_back_restores_the_old_login(self):
        """switch_to: the new file is read back; a mismatch puts the old
        bytes back and refuses."""
        self.w.login("a@example.com", "acct-a", "user-a", secret="A1")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B1")
        self.w.pool("add", "b")
        self.w.pool("use", "a")
        driver = self.w.root / "driver.py"
        driver.write_text(r'''
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("cp", sys.argv[1])
spec = importlib.util.spec_from_loader("cp", loader)
cp = importlib.util.module_from_spec(spec)
loader.exec_module(cp)
real, n = cp.read_live, [0]
def flaky():
    n[0] += 1
    raw, ident = real()
    return (raw, None) if n[0] >= 2 else (raw, ident)   # the read-back fails
cp.read_live = flaky
p = cp.load_pool()
try:
    cp.switch_to(p, "b", "test")
except SystemExit as e:
    print("refused:", e)
''')
        r = subprocess.run([sys.executable, str(driver), str(POOL)], env=self.w.env, capture_output=True,
                           text=True, timeout=30)
        self.assertIn("old one is restored", r.stdout, r.stderr)
        self.assertIn("A1", self.w.live())
        self.assertEqual(stat.S_IMODE((self.w.codex_home / "auth.json").stat().st_mode), 0o600)


class LimitTests(unittest.TestCase):
    def setUp(self):
        self.w = Env()

    def tearDown(self):
        self.w.cleanup()

    def two(self, live="a"):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        self.w.login("b@example.com", "acct-b", "user-b", secret="B")
        self.w.pool("add", "b")
        self.w.pool("use", live)
        p = json.loads((self.w.state / "pool.json").read_text())
        p["switched_at"] = NOW - 7200
        p["readings"][p["profiles"]["b"]["key"]] = {
            "windows": {"10080": {"used": 10, "resets_at": NOW + 86400}}, "as_of": NOW - 600, "source": "endpoint"}
        (self.w.state / "pool.json").write_text(json.dumps(p))
        return p

    def test_hit_swaps_to_a_login_with_room_and_hands_over(self):
        self.two()
        r = self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("B", self.w.live())
        v = self.w.view()
        self.assertEqual(v["tabs"]["@7"]["account"], json.loads((self.w.state / "pool.json").read_text())
                         ["profiles"]["a"]["key"])
        a = next(x for x in v["accounts"] if x["name"] == "a")
        self.assertEqual(a["room"], 0.0)
        self.assertEqual(self.w.ap_log.read_text().split("\n")[:2], ["limit-add @7", "limit-tick"])

    def test_hit_is_once_per_turn(self):
        self.two()
        self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.w.pool("use", "a")
        self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertIn("A", self.w.live())   # the second hit of that turn did nothing

    def test_hit_with_one_login_waits(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        r = self.w.limit("hit", "@7", str(NOW + 3600), "t", "")
        self.assertEqual(r.returncode, 0)
        self.assertIn("A", self.w.live())
        log = (self.w.state / "log").read_text()
        self.assertIn("no swap: only one Codex login", log)
        self.assertIn("limit-tick", self.w.ap_log.read_text())

    def test_hit_reads_the_rollout_it_is_given(self):
        self.w.login("a@example.com", "acct-a", "user-a", secret="A")
        self.w.pool("add", "a")
        ro = self.w.rollout("lim", [token_line(NOW - 5, [(100, 1440, NOW + 3600)], reached="primary")])
        self.w.limit("hit", "@3", str(NOW + 3600), "t", str(ro))
        a = self.w.view()["accounts"][0]
        self.assertEqual(a["windows"][0]["used"], 100)
        self.assertEqual(a["free_at"], NOW + 3600)
        self.assertEqual(self.w.view()["display"]["color"], "red")

    def test_a_hook_never_fails(self):
        r = self.w.limit("hit")
        self.assertEqual(r.returncode, 0)

    def test_a_busy_pool_still_exits_0_and_the_tick_adopts_the_tab(self):
        """(3) A hit that cannot get the pool lock exits 0 and still hands
        the tab to agent-pause; the next tick adopts the limited window."""
        import fcntl
        self.two()
        self.w.env["CODEX_LIMIT_LOCK_WAIT"] = "0.5"
        with open(self.w.state / "lock", "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("limit-add @7", self.w.ap_log.read_text())
        self.assertNotIn("@7", self.w.state_json()["tabs"])
        self.assertIn("A", self.w.live())
        (self.w.root / "tmux-out/list-windows").write_text("@7\t%d codex %d\n@8\t\n" % (NOW + 3600, NOW - 60))
        r = self.w.limit("tick")
        self.assertEqual(r.returncode, 0, r.stderr)
        p = self.w.state_json()
        self.assertEqual(p["tabs"]["@7"]["account"], p["profiles"]["a"]["key"])
        self.assertEqual(p["tabs"]["@7"]["since"], NOW - 60)
        self.assertIn("B", self.w.live())
        self.assertIn("tick: adopted @7", (self.w.state / "log").read_text())

    def test_a_refusal_inside_the_pool_never_escapes_a_hit(self):
        """(3) codex-pool's SystemExit (here: the saved login to swap to is
        corrupt) is logged; the hook exits 0 and hands over anyway."""
        self.two()
        (self.w.state / "profiles/b.json").write_text("{not json")
        r = self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("A", self.w.live())
        self.assertIn("limit-add @7", self.w.ap_log.read_text())
        self.assertIn("does not parse", (self.w.state / "log").read_text())

    def test_a_hit_fetches_a_saved_login_with_no_reading_and_picks_it(self):
        """(7) b has no reading: the hit fetches it (codexbar, private copy),
        sees room, and swaps to it."""
        self.two()
        p = self.w.state_json()
        p["readings"].pop(p["profiles"]["b"]["key"])
        self.w.put_state(p)
        calls = self.w.codexbar(used=10)
        r = self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(calls.exists())
        self.assertIn("B", self.w.live())
        p = self.w.state_json()
        self.assertEqual(p["readings"][p["profiles"]["b"]["key"]]["source"], "endpoint")

    def test_a_login_codexbar_cannot_read_is_still_tried_last(self):
        """(7) The fetch fails (no codexbar): with no other login with room,
        the unread one is picked rather than waiting hours."""
        self.two()
        p = self.w.state_json()
        p["readings"].pop(p["profiles"]["b"]["key"])
        self.w.put_state(p)
        self.w.limit("hit", "@7", str(NOW + 3600), "turn-1", "")
        self.assertIn("B", self.w.live())
        self.assertIn("no usage reading yet", (self.w.state / "log").read_text())

    def test_the_early_poll_backs_off(self):
        """(8) 300 s for the first 30 min of a wait, then 1800 s, doubled on
        battery, and never while the publisher's own reading is younger."""
        os.environ["CODEX_LIMIT_POOL"] = str(POOL)
        cl = load(LIMIT, "codex_limit_backoff")
        t = NOW
        try:
            for batt, waited, last, ep, want in (
                    ("0", 600, t - 400, 0, True), ("0", 600, t - 200, 0, False),
                    ("0", 4000, t - 400, 0, False), ("0", 4000, t - 1900, 0, True),
                    ("1", 4000, t - 1900, 0, False), ("1", 4000, t - 3700, 0, True),
                    ("0", 600, t - 4000, t - 100, False)):
                os.environ["CODEX_LIMIT_ON_BATTERY"] = batt
                p = {"readings": {"L": {"endpoint_at": ep}}, "early_polled": last}
                with self.subTest(batt=batt, waited=waited, last=t - last, ep=ep):
                    self.assertEqual(cl.early_poll_due(p, "L", waited, t), want)
        finally:
            os.environ.pop("CODEX_LIMIT_ON_BATTERY", None)


# The fake Codex: a bash script whose interpreter is a copy of bash named
# `codex`, so ps shows the process as codex (codex-limit kills only a codex
# or node on the pane's terminal). It registers like codex-session-track,
# draws a real Codex 0.177.4 screen (fixtures/codex-screens; the file
# `screen` names it and the cursor) and waits on a builtin (no child).
FAKE_CODEX = r'''#!@BASH@
sid="${@: -1}"
# The real one registers at its first PROMPT: `unprompted` beside its log, the
# sessions whose next start never does.
if ! grep -qx "$sid" "$FAKE_CODEX_LOG.unprompted" 2>/dev/null; then
printf '{"session_id":"%s","cwd":"%s","env":{"tmux_pane":"%s"}}' "$sid" "$PWD" "$TMUX_PANE" \
    > "$TMUX_ASSISTANT_RESURRECT_DIR/codex-$$.json"
fi
echo "start $$ $*" >> "$FAKE_CODEX_LOG"
# as Codex 0.177.4 leaves it when SIGTERMed: a raw terminal
[ -f "$FAKE_CODEX_RAW" ] && /bin/stty raw -echo
if [ -f "$FAKE_CODEX_SCREEN" ]; then
    { read -r fx; read -r cur; } < "$FAKE_CODEX_SCREEN"
    printf '\033[H\033[2J%s\033[%sH' "$(cat "$fx")" "$cur"
fi
# wait on a fifo, not the terminal (bash's read would set its own modes)
f="$TMUX_ASSISTANT_RESURRECT_DIR/.fifo-$$"; mkfifo "$f"; exec 3<>"$f"; rm -f "$f"
read -r -t 600 -u 3 _
'''
FIXTURES = HERE / "fixtures/codex-screens"


def real_tmux():
    for c in ("/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", shutil.which("tmux")):
        if c and os.path.exists(c):
            return c
    return "tmux"


class RestartTests(unittest.TestCase):
    """codex-limit restart on a private tmux server with a fake codex."""

    def setUp(self):
        self.w = Env()
        self.sock = "u3rs%d" % os.getpid()
        root = self.w.root
        (root / "bin").mkdir()
        shutil.copy("/bin/bash", root / "bin/codex")
        self.fake = root / "fakecodex"
        self.fake.write_text(FAKE_CODEX.replace("@BASH@", str(root / "bin/codex")))
        self.fake.chmod(0o755)
        self.flog = root / "fake.log"
        self.screen = root / "screen"
        # every tmux, codex-limit's and agent-refresh.sh's, reaches the private server
        (root / "shim").mkdir()
        ft = root / "shim/tmux"
        ft.write_text("#!/bin/sh\nexec %s -L %s \"$@\"\n" % (real_tmux(), self.sock))
        ft.chmod(0o755)
        self.env = dict(self.w.env, TMUX_TMPDIR=str(root), CODEX_LIMIT_TMUX=str(ft),
                        PATH="%s:%s" % (root / "shim", os.environ.get("PATH", "")),
                        CLOSED_TABS_SH=str(root / "none.sh"), CODEX_LIMIT_CODEX_BIN=str(self.fake),
                        CODEX_LIMIT_BOX="empty", FAKE_CODEX_LOG=str(self.flog),
                        # its `_ready` (and anything else of agent-refresh.sh) from
                        # this tree, never the installed copy under ~/.config
                        AGENT_REFRESH_SH=str(SCRIPTS / "executable_agent-refresh.sh"),
                        CODEX_LIMIT_SCRIPTS=str(root / "no-scripts"))
        self.env.pop("CODEX_POOL_NOW", None)
        self.addCleanup(self.w.cleanup)
        self.addCleanup(subprocess.run, ["tmux", "-L", self.sock, "kill-server"], env=self.env, capture_output=True)
        self.tmux("-f", "/dev/null", "new-session", "-d", "-x", "200", "-y", "40",
                  "-e", "TMUX_ASSISTANT_RESURRECT_DIR=%s" % self.w.records,
                  "-e", "FAKE_CODEX_LOG=%s" % self.flog, "-e", "FAKE_CODEX_SCREEN=%s" % self.screen,
                  "-e", "FAKE_CODEX_RAW=%s" % (root / "raw"),
                  "-e", "PS1=$ ", "-c", str(root), "/bin/sh")
        self.win = self.tmux("display-message", "-p", "#{window_id}").strip()
        self.pane = self.tmux("display-message", "-p", "#{pane_id}").strip()
        self.assertEqual(self.tmux("display-message", "-p", "#{pane_height}").strip(), "40")
        # agent-refresh.sh (the composer reader, _codex_draft) may act on this server
        self.env["AGENT_REFRESH_ALLOW_SOCKET"] = self.tmux("display-message", "-p", "#{socket_path}").strip()
        time.sleep(0.3)

    def tmux(self, *args):
        return subprocess.run(["tmux", "-L", self.sock, *args], env=self.env, capture_output=True, text=True,
                              check=True).stdout

    def starts(self):
        return [l.split() for l in self.flog.read_text().splitlines()] if self.flog.exists() else []

    def start(self, fixture="177-empty"):
        """Run the fake codex in the pane, drawing that real Codex screen."""
        cur = json.loads((FIXTURES / "cursors.json").read_text())[fixture].split(",")
        self.screen.write_text("%s\n%d;%d\n" % (FIXTURES / (fixture + ".ansi"), int(cur[1]) + 1, int(cur[0]) + 1))
        n = len(self.starts())
        self.tmux("send-keys", "-l", "%s resume sess-1" % self.fake)
        self.tmux("send-keys", "Enter")
        for _ in range(50):
            if len(self.starts()) > n:
                break
            time.sleep(0.1)
        time.sleep(0.3)
        return int(self.starts()[-1][1])

    def tearDown(self):
        # (the server and the scratch dir go in the cleanups, even when setUp fails)
        for s in self.starts():
            try:
                os.kill(int(s[1]), 15)
            except (OSError, ValueError):
                pass

    def run_limit(self, *args, env=None):
        return subprocess.run([sys.executable, str(LIMIT), *args], env=env or self.env, capture_output=True,
                              text=True, timeout=200)

    def alive(self, pid):
        try:
            os.kill(pid, 0)
            return True
        except OSError:
            return False

    def test_restart_sees_a_resumed_codex_that_has_not_registered(self):
        """Codex runs its SessionStart hooks at the first prompt, not at launch
        (0.177.4 and 0.178.0, live): a resumed tab nobody has typed in has no
        record. Its `resume <sid>` on the pane's terminal is it."""
        first = self.start()
        Path(str(self.flog) + ".unprompted").write_text("sess-1\n")
        t0 = time.time()
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertLess(time.time() - t0, 30)
        starts = self.starts()
        self.assertEqual((len(starts), starts[1][2:]), (2, ["resume", "sess-1"]))
        self.assertIn("(pid %d -> %s)" % (first, starts[1][1]), r.stdout)

    def test_resumed_pid_is_the_resume_we_typed_only(self):
        cl = load(LIMIT, "codex_limit_resumed")
        info = {"pane": "%9", "tty": "/dev/ttys900"}
        argv = {11: "codex --no-daemon resume sess-1", 12: "node codex.js resume sess-1", 13: "codex --no-daemon resume sess-10",
                14: "codex --no-daemon", 15: "codex resume sess-1"}
        rec = lambda sid, pane="%9": {"session_id": sid, "env": {"tmux_pane": pane}}
        node, native = (12, "node"), (11, "codex")
        for procs, recs, old, want in (
                ([(1, "zsh"), node, native], {}, None, 11),                 # the native child, not its launcher
                ([(1, "zsh"), node, native], {}, 11, 12),
                ([native], {}, 11, None),                                   # the old one, not gone yet
                ([(13, "codex"), (14, "codex")], {}, None, None),           # another session's, or none
                ([(14, "codex")], {14: rec("sess-1")}, None, 14),           # registered
                ([native], {11: rec("sess-2")}, None, None),                # has moved on
                ([native], {11: rec("sess-2", "%3")}, None, 11)):           # (a reused pid's old record)
            with self.subTest(procs=procs, recs=recs, old=old), \
                    mock.patch.object(cl.cp, "codex_records", lambda: list(recs.items())), \
                    mock.patch.object(cl, "tty_procs", lambda tty: procs), \
                    mock.patch.object(cl.subprocess, "run",
                                      lambda a, **k: subprocess.CompletedProcess(a, 0, argv[int(a[-1])], "")):
                self.assertEqual(cl.resumed_pid(info, old, "sess-1"), want)

    def test_a_codex_that_never_comes_back_says_where_the_draft_is(self):
        cl = load(LIMIT, "codex_limit_kept")
        d = self.w.root / "kept.txt"
        d.write_text("mine")
        said = []
        with mock.patch.object(cl, "REGISTER_WAIT", 1), mock.patch.object(cl, "resumed_pid", lambda *a: None), \
                mock.patch.object(cl, "notify", lambda t, k="info": said.append((t, k))), \
                mock.patch.object(cl, "log", lambda m: None):
            rc, why = cl.wait_back({"pane": "%9", "tty": "/dev/ttys900"}, 1, "sess-1", "@9", str(d))
        self.assertEqual((rc, len(said), said[0][1]), (1, 1, "error"))
        self.assertIn(str(d), said[0][0])
        self.assertIn("did not come back", why)
        self.assertTrue(d.exists())

    def test_restart_resumes_the_same_session_in_place(self):
        first = self.start()
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        starts = self.starts()
        self.assertEqual(len(starts), 2)
        self.assertNotEqual(int(starts[1][1]), first)
        self.assertEqual(starts[1][2:], ["resume", "sess-1"])
        self.assertFalse((self.w.state / "restarts.json").exists()
                         and json.loads((self.w.state / "restarts.json").read_text()))

    def test_if_stale_leaves_a_tab_already_on_the_live_login(self):
        self.start()
        self.w.out.write_text(json.dumps({"switched_at": int(time.time()) - 3600}))
        r = self.run_limit("restart", self.win, "--wait", "--if-stale")
        self.assertEqual(r.returncode, 0)
        self.assertIn("already on the live login", r.stdout)
        self.assertEqual(len(self.starts()), 1)

    def test_a_draft_refuses(self):
        self.start()
        env = dict(self.env)
        env.pop("CODEX_LIMIT_BOX")
        env["AGENT_REFRESH_SH"] = str(self.w.root / "box.sh")
        (self.w.root / "box.sh").write_text("exit 3\n")
        r = self.run_limit("restart", self.win, env=env)
        self.assertEqual(r.returncode, 3)
        self.assertIn("unsent text", r.stdout)

    def test_real_codex_177_screens_through_the_composer_reader(self):
        """(11) A real 0.177.4 screen, read by agent-refresh.sh's box reader
        (no CODEX_LIMIT_BOX bypass): a draft refuses; the empty composer
        restarts, and --wait returns once the new codex drew its framed
        composer."""
        env = dict(self.env, AGENT_REFRESH_SH=str(SCRIPTS / "executable_agent-refresh.sh"))
        env.pop("CODEX_LIMIT_BOX")
        pid = self.start("177-one")
        r = self.run_limit("restart", self.win, "--wait", env=env)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("unsent text", r.stdout)
        self.assertTrue(self.alive(pid))
        os.kill(pid, 15)
        time.sleep(0.5)
        self.start("177-empty")
        r = self.run_limit("restart", self.win, "--wait", env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("->", r.stdout)
        self.assertEqual(len(self.starts()), 3)

    def test_wait_holds_until_the_composer_is_drawn(self):
        """(11) Registered but no composer on screen: --wait does not call
        it done (the RESUME would land in a half-drawn TUI)."""
        self.start()
        self.screen.write_text("/nonexistent\n1;1\n")   # the resumed codex draws nothing
        env = dict(self.env, CODEX_LIMIT_READY_WAIT="3")
        r = self.run_limit("restart", self.win, "--wait", env=env)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("composer was not drawn", r.stdout)

    def test_a_restart_cut_short_resumes_from_the_journal(self):
        """(2) The kill happened, the resume was never typed (a timeout, a
        tmux error): the tab sits at its shell. The next restart types the
        resume from the journal; with no journal it refuses."""
        pid = self.start()
        os.kill(pid, 15)
        for _ in range(30):
            if not self.alive(pid):
                break
            time.sleep(0.1)
        time.sleep(0.3)
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 3)
        self.assertIn("no codex process", r.stdout)
        line = " clear; cd %s && %s resume sess-1" % (self.w.root, self.fake)
        (self.w.state / "restarts.json").write_text(json.dumps(
            {self.win: {"sid": "sess-1", "line": line, "pane": self.pane, "at": int(time.time())}}))
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("journal", (self.w.state / "log").read_text())
        self.assertEqual(len(self.starts()), 2)
        self.assertEqual(json.loads((self.w.state / "restarts.json").read_text()), {})

    def test_the_journal_is_written_before_the_kill(self):
        """(2) The resume line is on disk before codex is killed."""
        self.start()
        env = dict(self.env, CODEX_LIMIT_TMUX=str(self.w.root / "flaky-tmux"))
        # a tmux whose typing fails: the kill happens, the typing does not
        (self.w.root / "flaky-tmux").write_text(
            "#!/bin/sh\n[ \"$1\" = set-buffer ] && exit 1\nexec %s -L %s \"$@\"\n" % (real_tmux(), self.sock))
        (self.w.root / "flaky-tmux").chmod(0o755)
        r = self.run_limit("restart", self.win, env=env)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the next restart types it", r.stdout)
        j = json.loads((self.w.state / "restarts.json").read_text())
        self.assertEqual(j[self.win]["sid"], "sess-1")
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(len(self.starts()), 2)

    def test_a_stale_record_never_kills_another_process(self):
        """(6) A record whose pid now belongs to another process (not on the
        pane's terminal, not codex) is ignored: nothing is killed."""
        other = subprocess.Popen(["sleep", "60"])
        try:
            (self.w.records / ("codex-%d.json" % other.pid)).write_text(json.dumps(
                {"session_id": "sess-x", "cwd": str(self.w.root), "env": {"tmux_pane": self.pane}}))
            r = self.run_limit("restart", self.win)
            self.assertEqual(r.returncode, 3)
            self.assertIn("no codex process", r.stdout)
            self.assertIsNone(other.poll())
        finally:
            other.kill()
            other.wait()

    def test_no_restart_when_the_live_login_has_no_room(self):
        """(12) The live login is out too: restarting would only cost the
        tab its state."""
        pid = self.start()
        self.w.out.write_text(json.dumps({"accounts": [{"active": True, "room": 0.0}]}))
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 3)
        self.assertIn("no room", r.stdout)
        self.assertTrue(self.alive(pid))

    # -- whole-change review round --------------------------------------------
    def hold_refresh_lock(self, name="agent-refresh.sh"):
        """agent-refresh's lock held by a live process named like `name`."""
        holder = subprocess.Popen(["/bin/bash", "-c", "sleep 60; :", name])   # (`; :`: no exec)
        self.addCleanup(lambda: (holder.kill(), holder.wait()))
        time.sleep(0.2)
        start = " ".join(subprocess.run(["ps", "-o", "lstart=", "-p", str(holder.pid)], capture_output=True,
                                        text=True, env=dict(os.environ, LC_ALL="C")).stdout.split())
        lock = self.w.root / "xdg/agent-refresh/lock"
        lock.mkdir(parents=True)
        (lock / "pid").write_text("%d\n%s\n" % (holder.pid, start))
        return holder, lock

    def test_agent_refresh_s_lock_keeps_a_restart_out(self):
        """(R2) A sleep or refresh holds agent-refresh's lock: no restart;
        the sweep spends no try on it."""
        pid = self.start()
        self.hold_refresh_lock()
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 3)
        self.assertIn("busy: agent-refresh holds its lock", r.stdout)
        self.assertTrue(self.alive(pid))
        self.sweep_world("idle")
        self.run_limit("sweep")
        self.assertEqual(json.loads((self.w.state / "sweep.json").read_text())["wins"][self.win]["tries"], 0)
        self.assertEqual(len(self.starts()), 1)

    def test_a_dead_holder_s_lock_is_taken_and_given_back(self):
        """(R2) A lock left by a dead process is broken (as agent-refresh's
        lock() breaks one); after the restart no lock is left."""
        self.start()
        lock = self.w.root / "xdg/agent-refresh/lock"
        lock.mkdir(parents=True)
        (lock / "pid").write_text("999999\nMon Jan  1 00:00:00 2024\n")
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse(lock.exists())

    def test_agent_refresh_counts_codex_limit_as_a_live_holder(self):
        """(R2) agent-refresh.sh's holder_ours: a codex-limit holding the lock
        is not broken as stale."""
        holder, _ = self.hold_refresh_lock("codex-limit")
        start = (self.w.root / "xdg/agent-refresh/lock/pid").read_text().split("\n")[1]
        r = status_like(SCRIPTS / "executable_agent-refresh.sh", ["lstart", "holder_ours"],
                        'holder_ours %d "%s" && echo ours' % (holder.pid, start))
        self.assertEqual(r.stdout.strip(), "ours", r.stderr)

    def test_a_tab_agent_refresh_is_at_is_left_alone(self):
        """(R2) Asleep, or in agent-refresh's journal: refused, untouched."""
        pid = self.start()
        self.tmux("set-option", "-w", "-t", self.win, "@agent_asleep", "1")
        r = self.run_limit("restart", self.win)
        self.assertEqual(r.returncode, 3)
        self.assertIn("asleep", r.stdout)
        self.tmux("set-option", "-uw", "-t", self.win, "@agent_asleep")
        j = self.w.root / "xdg/agent-refresh/journal"
        j.mkdir(parents=True)
        (j / (self.win.lstrip("@") + ".json")).write_text("{}")
        r = self.run_limit("restart", self.win)
        self.assertEqual(r.returncode, 3)
        self.assertIn("agent-refresh is restarting it", r.stdout)
        self.assertTrue(self.alive(pid))

    def test_a_raw_terminal_is_made_sane_before_the_resume(self):
        """(R3) Codex ended by SIGTERM leaves its terminal raw; the resume
        puts sane modes back first, inside the same guarded tmux command."""
        # Mack's shell: zsh, vi mode (bash would put the modes back itself on
        # a signal death and hide the bug); a word typed that is no command is
        # logged by command_not_found_handler.
        root = self.w.root
        nf = root / "notfound"
        self.tmux("send-keys", "-t", self.pane, " exec /bin/zsh -f", "Enter")
        time.sleep(0.5)
        self.tmux("send-keys", "-t", self.pane, "-l",
                  " PS1='%% '; bindkey -v; command_not_found_handler() { print -r -- \"$1\" >> %s; return 127 };"
                  " : > %s/zsh-up" % (nf, root))
        self.tmux("send-keys", "-t", self.pane, "Enter")
        for _ in range(50):
            if (root / "zsh-up").exists():
                break
            time.sleep(0.1)
        (root / "raw").write_text("")
        self.start()
        tty = self.tmux("display-message", "-p", "#{pane_tty}").strip()
        self.assertIn("-isig", subprocess.run(["/bin/stty", "-f", tty, "-a"], capture_output=True,
                                              text=True).stdout)
        (root / "raw").unlink()   # the resumed one leaves its terminal alone
        r = self.run_limit("restart", self.win, "--wait")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(len(self.starts()), 2)
        self.assertFalse(nf.exists() and nf.read_text(), "typed into a raw terminal: %r"
                         % (nf.read_text() if nf.exists() else ""))

    def draft_stub(self, readable=True):
        """agent-refresh.sh as far as codex-limit uses it: `box` (a draft
        until it is read out), `_codex_draft` (logged), `_ready` (the real one)."""
        root = self.w.root
        (root / "draft-in-box").write_text("")
        if not readable:
            (root / "draft-unreadable").write_text("")
        stub = root / "ar-stub.sh"
        stub.write_text(r'''#!/bin/sh
R=%s
case "$1" in
  box) [ -f "$R/draft-in-box" ] && exit 3; exit 0 ;;
  _codex_draft)
    echo "$2 $3 $4" >> "$R/draft.log"
    case "$2" in
      read) [ -f "$R/draft-unreadable" ] && { echo "its codex was not started with codex-editor"; exit 3; }
            printf 'half a\n  thought\t' > "$5"; rm -f "$R/draft-in-box" ;;
      put) cat "$5" > "$R/draft-back" ;;
    esac
    exit 0 ;;
  _ready) exec /bin/bash %s _ready "$2" "$3" ;;
esac
exit 2
''' % (root, SCRIPTS / "executable_agent-refresh.sh"))
        stub.chmod(0o755)
        env = dict(self.env, AGENT_REFRESH_SH=str(stub))
        env.pop("CODEX_LIMIT_BOX")
        return env

    def test_a_limited_tab_s_draft_rides_along(self):
        """(R4) A draft no longer refuses: read exactly (agent-refresh.sh
        _codex_draft read, before the kill), the tab restarted, the draft put
        back into the new composer (put, to the NEW process)."""
        old = self.start()
        env = self.draft_stub()
        r = self.run_limit("restart", self.win, env=env)   # (no --wait: a draft waits anyway)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("its draft is back", r.stdout)
        new = int(self.starts()[-1][1])
        log = (self.w.root / "draft.log").read_text().splitlines()
        self.assertEqual([l.split()[0] for l in log], ["read", "put"])
        self.assertEqual((log[0].split()[2], log[1].split()[2]), (str(old), str(new)))
        self.assertEqual((self.w.root / "draft-back").read_text(), "half a\n  thought\t")
        self.assertEqual(list((self.w.state / "drafts").iterdir()), [])

    def test_a_draft_that_cannot_be_read_whole_refuses(self):
        """(R4) No exact read (a codex without codex-editor): refused, the
        tab untouched."""
        pid = self.start()
        r = self.run_limit("restart", self.win, env=self.draft_stub(readable=False))
        self.assertEqual(r.returncode, 3)
        self.assertIn("cannot be carried over exactly: its codex was not started with codex-editor", r.stdout)
        self.assertTrue(self.alive(pid))
        self.assertEqual(len(self.starts()), 1)

    def test_agent_refresh_s_codex_draft_entry_point(self):
        """(R4) The real agent-refresh.sh `_codex_draft`: a codex without
        codex-editor cannot be read (3, why); bad arguments are 2."""
        pid = self.start("177-one")
        ar = str(SCRIPTS / "executable_agent-refresh.sh")
        r = subprocess.run(["bash", ar, "_codex_draft", "read", self.pane, str(pid), str(self.w.root / "d.txt")],
                           env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("not started with codex-editor", r.stdout)
        self.assertFalse((self.w.root / "d.txt").exists())
        r = subprocess.run(["bash", ar, "_codex_draft", "steal", self.pane, str(pid), "x"], env=self.env,
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 2)

    def test_a_thread_on_screen_its_record_does_not_name_is_refused(self):
        """A /new or /resume with no prompt yet, by Codex's own log
        (codex-terminal-owner screen): a restart would bring back the old one."""
        pid = self.start()
        home = self.w.root / "h"
        (home / ".local/bin").mkdir(parents=True)
        own = home / ".local/bin/codex-terminal-owner"
        own.write_text('#!/bin/sh\n[ "$1 $2" = "screen %d" ] && echo sess-2\n' % pid)
        own.chmod(0o755)
        r = self.run_limit("restart", self.win, "--wait", env=dict(self.env, HOME=str(home)))
        self.assertEqual((r.returncode, "another thread is on its screen" in r.stdout), (3, True), r.stdout + r.stderr)
        self.assertTrue(self.alive(pid))

    def test_the_sweep_carries_a_draft_too(self):
        """(R4) The idle sweep restarts a tab with a draft the same way."""
        self.start()
        self.sweep_world("idle")
        r = self.run_limit("sweep", env=self.draft_stub())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(self.starts()), 2)
        self.assertEqual((self.w.root / "draft-back").read_text(), "half a\n  thought\t")
        self.assertFalse((self.w.state / "sweep.json").exists())

    def sweep_world(self, state):
        p = {"profiles": {}, "readings": {}, "rollouts": {}, "tabs": {}, "live": "K-B",
             "history": [[0, "K-A"], [int(time.time()) + 10 ** 6, "K-B"]]}   # the tab started on K-A
        self.w.put_state(p)
        self.tmux("set-option", "-w", "-t", self.win, "@agent_state", state)
        (self.w.state / "sweep.json").write_text(json.dumps({"at": int(time.time()), "to": "b", "wins": {}}))

    def test_sweep_restarts_an_idle_tab_left_on_the_old_login(self):
        """(10) After a swap an idle Codex on the old login is restarted on
        the new one; the sweep is then done."""
        self.start()
        self.sweep_world("idle")
        r = self.run_limit("sweep")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(self.starts()), 2)
        self.assertFalse((self.w.state / "sweep.json").exists())

    def test_sweep_leaves_a_working_tab_for_later(self):
        """(10) A running tab is not touched (no try spent); the sweep stays
        pending for the next run."""
        self.start()
        self.sweep_world("running")
        self.run_limit("sweep")
        self.assertEqual(len(self.starts()), 1)
        st = json.loads((self.w.state / "sweep.json").read_text())
        self.assertEqual(st["wins"][self.win]["tries"], 0)

    def test_sweep_gives_up_after_two_tries(self):
        """(10) Refused twice (a draft): no third try."""
        self.start()
        self.sweep_world("idle")
        env = dict(self.env, AGENT_REFRESH_SH=str(self.w.root / "box.sh"))
        env.pop("CODEX_LIMIT_BOX")
        (self.w.root / "box.sh").write_text("exit 3\n")
        self.run_limit("sweep", env=env)
        st = json.loads((self.w.state / "sweep.json").read_text())
        st["wins"][self.win]["at"] -= 120   # the spacing passed
        (self.w.state / "sweep.json").write_text(json.dumps(st))
        self.run_limit("sweep", env=env)
        self.assertFalse((self.w.state / "sweep.json").exists())
        self.assertEqual(len(self.starts()), 1)
        self.assertEqual((self.w.state / "log").read_text().count("sweep %s" % self.win), 2)


class ComposerTests(unittest.TestCase):
    """composer_ready on real Codex screens (fixtures/codex-screens)."""

    @classmethod
    def setUpClass(cls):
        os.environ.setdefault("CODEX_LIMIT_POOL", str(POOL))
        cls.CL = load(LIMIT, "codex_limit_composer")

    def screen(self, name):
        return (FIXTURES / (name + ".ansi")).read_text()

    def test_framed_177_composer(self):
        for name in ("177-empty", "177-one", "177-multi", "177-chip"):
            with self.subTest(name):
                self.assertTrue(self.CL.composer_ready(self.screen(name)))

    def test_banner_without_composer_is_not_ready(self):
        s = self.screen("177-empty").split("\n")
        self.assertFalse(self.CL.composer_ready("\n".join(s[:30])))
        # one rule only (the bottom one not drawn yet)
        self.assertFalse(self.CL.composer_ready("\n".join(s[:36])))

    def test_unframed_0171_composer_needs_the_cursor(self):
        cur = json.loads((FIXTURES / "cursors.json").read_text())["empty"].split(",")
        self.assertTrue(self.CL.composer_ready(self.screen("empty"), int(cur[1])))
        self.assertFalse(self.CL.composer_ready(self.screen("empty"), 0))


class AgentPauseCodexTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.AP = load(SCRIPTS / "executable_agent-pause.py", "agent_pause_codex_test")

    def view(self, live="L", tabs=None, room=50, endpoint_at=None, others=()):
        accts = [{"key": live, "saved": True, "room": room, "endpoint_at": endpoint_at, "free_at": None}]
        accts += list(others)
        return {"live": live, "accounts": accts, "tabs": tabs or {}}

    def t(self, **kw):
        d = {"window_id": "@7", "type": "codex", "kind": "codex", "resets_at": NOW + 7200, "since": NOW - 600}
        d.update(kw)
        return d

    def test_pool_when_another_login_is_live_with_room(self):
        v = self.view(tabs={"@7": {"account": "OLD"}})
        self.assertEqual(self.AP.codex_eligible(self.t(), NOW, v), "pool")
        self.assertEqual(self.AP.limit_eligible(self.t(), NOW, 0, {"codex_pool": v}, None), "pool")

    def test_no_room_no_lift(self):
        v = self.view(tabs={"@7": {"account": "OLD"}}, room=1)
        self.assertEqual(self.AP.codex_eligible(self.t(), NOW, v), "")

    def test_early_needs_an_endpoint_reading_after_the_limit(self):
        tab = {"@7": {"account": "L"}}
        self.assertEqual(self.AP.codex_eligible(self.t(), NOW, self.view(tabs=tab, endpoint_at=NOW - 900)), "")
        self.assertEqual(self.AP.codex_eligible(self.t(), NOW, self.view(tabs=tab, endpoint_at=NOW - 60)), "early")
        # not right before the reset: the clock has that
        self.assertEqual(self.AP.codex_eligible(self.t(resets_at=NOW + 30), NOW,
                                                self.view(tabs=tab, endpoint_at=NOW - 60)), "")

    def test_clock_still_applies(self):
        v = self.view(tabs={"@7": {"account": "L"}}, room=0)
        t = self.t(resets_at=NOW - self.AP.LIMIT_GRACE - 1)
        self.assertEqual(self.AP.limit_eligible(t, NOW, 0, {"codex_pool": v}, None), "reset")

    def test_due_polls_while_its_login_is_live_and_at_a_saved_reset(self):
        other = {"key": "B", "saved": True, "room": 0, "free_at": NOW + 100}
        v = self.view(tabs={"@7": {"account": "L"}}, room=0, others=[other])
        self.assertEqual(self.AP.codex_due(self.t(), NOW, v), NOW + 100 + self.AP.POOL_GRACE)
        other["free_at"] = NOW + 9999
        self.assertEqual(self.AP.codex_due(self.t(), NOW, v), NOW + self.AP.LIMIT_EARLY_POLL)

    def test_due_backs_off_after_half_an_hour(self):
        """(8) The engine wakes every 300 s only for the first 30 min."""
        v = self.view(tabs={"@7": {"account": "L"}}, room=0)
        self.assertEqual(self.AP.codex_due(self.t(since=NOW - 4000), NOW, v), NOW + self.AP.CODEX_POLL_SLOW)
        self.assertEqual(self.AP.CODEX_POLL_SLOW, 1800)

    def test_restart_timeout_outlasts_a_whole_restart(self):
        """(2) codex-limit restart can take ~370 s (10 lock + 30 composer read
        + 90 draft read + 30 resume line + 30 exit + 60 register + 30 composer
        + 90 draft back): the engine must not kill it midway."""
        self.assertGreater(self.AP.CODEX_TIMEOUT, 10 + 30 + 90 + 30 + 30 + 60 + 30 + 90 + 60)

    def test_no_reset_time_counts_only_for_codex(self):
        """A grok (or any non-Codex) target with resets_at 0 is left out, as
        before, even with a pool moment for its window."""
        g = dict(self.t(resets_at=0), type="grok", kind="grok")
        self.assertIsNone(self.AP.limit_due_at([g], True, NOW, None, (), {"@7": NOW + 300}))

    def test_due_counts_for_a_codex_limit_with_no_reset_time(self):
        at = self.AP.limit_due_at([self.t(resets_at=0)], True, NOW, None, (), {"@7": NOW + 300})
        self.assertEqual(at, NOW + 300)

    def test_codex_targets_carry_no_cswap_account(self):
        d = {"targets": []}
        t, _ = self.AP.limit_merge(d, dict(self.t(), session_id="s1", label="x"), "claude@x/org")
        self.assertIsNone(t.get("account"))


STATUS = SCRIPTS / "executable_codexbar-usage-status.sh"


def status_functions(names, body, shell=None, **env):
    """Define `names` from the status script (cut with awk), then run body."""
    cut = ''.join("eval \"$(awk '/^%s\\(\\) {/{f=1} f{print} f&&/^}/{exit}' \"$STATUS\")\"\n" % n for n in names)
    script = ('set -euo pipefail\nnow_epoch() { date +%s; }\nopt_or_env_or_default() { v="${!2:-}"; '
              'printf "%s" "${v:-$3}"; }\nCODEXBAR_USAGE_DEBUG=0\n' + cut + body)
    full = dict(os.environ, STATUS=str(STATUS), **env)
    full.pop("TMUX", None)
    # the script's own bash (`env bash`: 4+, for printf %()T), not macOS's 3.2
    return subprocess.run([shell or shutil.which("bash") or "/bin/bash", "-c", script], capture_output=True, text=True,
                          timeout=20, env=full)


def status_like(script, names, body, **env):
    """Define `names` from any bash script (cut with awk), then run body."""
    cut = ''.join("eval \"$(awk '/^%s\\(\\) {/{f=1} f{print} f&&/^}/{exit}' \"$SCRIPT\")\"\n" % n for n in names)
    full = dict(os.environ, SCRIPT=str(script), **env)
    full.pop("TMUX", None)
    return subprocess.run([shutil.which("bash") or "/bin/bash", "-c", cut + body], capture_output=True, text=True,
                          timeout=20, env=full)


class PublisherTests(unittest.TestCase):
    def test_codex_idle_clock_stays_under_cuanotchs_stale_mark(self):
        r = status_functions(["parse_int_with_default", "codex_stale_after_seconds"],
                             'CODEX_STALE_AFTER_SECONDS=""; codex_stale_after_seconds; echo "$CODEX_STALE_AFTER_SECONDS"')
        self.assertEqual(r.stdout.strip(), "780", r.stderr)
        r = status_functions(["parse_int_with_default", "codex_stale_after_seconds"],
                             'CODEX_STALE_AFTER_SECONDS=""; codex_stale_after_seconds; echo "$CODEX_STALE_AFTER_SECONDS"',
                             CODEXBAR_CODEX_STALE_AFTER_SECONDS="5")
        self.assertEqual(r.stdout.strip(), "30")

    def test_codex_in_use_polls_on_the_fast_clock(self):
        """A turn since the last endpoint answer: due at 120 s; none: not
        before the idle clock. Under macOS's own bash 3.2 too (UsageBar's)."""
        d = Path(tempfile.mkdtemp(prefix="codex-fast-clock-"))
        try:
            body = ('CODEX_STALE_AFTER_SECONDS=""; STALE_AFTER_SECONDS=120; ACTIVE_PROVIDER=claude; CACHE_DIR="$D"\n'
                    'provider_updated_at() { echo "$AT"; }\n'
                    'select_provider() { :; }\nread_refresh_backoff() { echo 0 0; }\n'
                    'provider_refresh_due codex && echo due || echo no')
            fns = ["parse_int_with_default", "codex_stale_after_seconds", "codex_used_since", "provider_refresh_due"]
            for shell in (shutil.which("bash"), "/bin/bash"):
                for used, age, want in ((True, 60, "no"), (True, 130, "due"), (False, 130, "no"),
                                        (None, 130, "no"), (False, 700, "no"), (False, 790, "due")):
                    with self.subTest(shell=shell, used=used, age=age):
                        at = int(time.time()) - age
                        pool = d / "codex-pool.json"
                        if used is None:
                            pool.unlink()
                        else:
                            pool.write_text(json.dumps({"last_activity": at + (20.5 if used else -600)}))
                        r = status_functions(fns, body, shell=shell, D=str(d), AT=str(at))
                        self.assertEqual((r.stdout.strip(), r.stderr), (want, ""))
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_the_tick_syncs_codex_pool_at_most_once_a_minute(self):
        d = Path(tempfile.mkdtemp(prefix="codex-sync-tick-"))
        try:
            stub = d / "codex-pool"
            stub.write_text("#!/bin/sh\necho \"$*\" >> %s/calls\n" % d)
            stub.chmod(0o755)
            body = ('USAGE_PROVIDERS="claude codex"; CODEX_POOL_BIN=%s; CODEX_POOL_SYNC_EVERY=60; '
                    'CODEX_POOL_SYNC_MARKER=%s/marker; codex_pool_sync_if_due; codex_pool_sync_if_due; sleep 0.5'
                    % (stub, d))
            r = status_functions(["provider_enabled", "codex_pool_sync_if_due"], body)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((d / "calls").read_text().splitlines(), ["sync --publish"])
            r = status_functions(["provider_enabled", "codex_pool_sync_if_due"],
                                 body.replace('"claude codex"', '"claude"'))
            self.assertEqual((d / "calls").read_text().splitlines(), ["sync --publish"])
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_the_tick_skips_sync_when_nothing_codex_changed(self):
        """(8) No Codex running and nothing newer than the last sync: no
        Python, no tmux, until 30 min passed; a new rollout line, a running
        Codex or a pending sweep wake it."""
        d = Path(tempfile.mkdtemp(prefix="codex-sync-news-"))
        try:
            recs = d / "tmux-assistant-resurrect"
            for sub in (recs, d / "codex/sessions", d / "state"):
                sub.mkdir(parents=True)
            for n in ("codex-pool", "codex-limit"):
                (d / n).write_text("#!/bin/sh\necho \"%s $*\" >> %s/calls\n" % (n, d))
                (d / n).chmod(0o755)
            marker = d / "marker"
            body = ('USAGE_PROVIDERS="codex"; CACHE_DIR=%s; CODEX_POOL_BIN=%s/codex-pool; '
                    'CODEX_LIMIT_BIN=%s/codex-limit; CODEX_POOL_STATE=%s/state; CODEX_POOL_SYNC_EVERY=60; '
                    'CODEX_POOL_IDLE_EVERY=1800; CODEX_POOL_SYNC_MARKER=%s; codex_pool_sync_if_due; sleep 0.5'
                    % (d, d, d, d, marker))
            env = dict(CODEX_HOME=str(d / "codex"), TMUX_ASSISTANT_RESURRECT_DIR=str(recs))
            names = ["provider_enabled", "codex_pool_news", "codex_pool_sync_if_due"]

            def run(age):
                marker.write_text("")
                os.utime(marker, (time.time() - age, time.time() - age))
                r = status_functions(names, body, **env)
                self.assertEqual(r.returncode, 0, r.stderr)
                calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
                with contextlib.suppress(OSError):
                    (d / "calls").unlink()
                return calls

            self.assertEqual(run(120), [])                       # no news
            self.assertEqual(run(2000), ["codex-pool sync --publish"])   # the idle floor
            day = d / "codex/sessions" / time.strftime("%Y/%m/%d")
            day.mkdir(parents=True)
            (day / "rollout-x.jsonl").write_text("{}\n")
            self.assertEqual(run(120), ["codex-pool sync --publish"])     # a rollout moved
            os.utime(day / "rollout-x.jsonl", (time.time() - 3600, time.time() - 3600))
            self.assertEqual(run(120), [])
            (recs / ("codex-%d.json" % os.getpid())).write_text("{}")   # a Codex runs
            calls = run(120)
            self.assertEqual(calls, ["codex-pool sync --publish"])
            (d / "state/sweep.json").write_text("{}")
            self.assertEqual(sorted(run(120)), ["codex-limit sweep", "codex-pool sync --publish"])
        finally:
            shutil.rmtree(d, ignore_errors=True)


class StatusModuleTests(unittest.TestCase):
    """codex_cli.sh renders the published options on a private tmux server."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="codex-cli-mod-"))
        self.sock = "u3cx%d" % os.getpid()
        self.env = dict(os.environ, TMUX_TMPDIR=str(self.root))
        self.env.pop("TMUX", None)
        subprocess.run(["tmux", "-L", self.sock, "-f", "/dev/null", "new-session", "-d", "-x", "200", "-y", "10"],
                       env=self.env, check=True)

    def tearDown(self):
        subprocess.run(["tmux", "-L", self.sock, "kill-server"], env=self.env, capture_output=True)
        shutil.rmtree(self.root, ignore_errors=True)

    def render(self):
        stubs = r'''
tmux_batch_setup_status_module() { :; }
run_tmux_batch_commands() { :; }
get_tmux_batch_option() { printf '%s' "${2%%#(*}"; }
build_status_module() { printf '#[fg=%s]%s %s' "$3" "$2" "$4"; }
source "$1"
show_codex_cli 0
'''
        mod = subprocess.run(["bash", "-c", stubs, "_", str(MODULE)], capture_output=True, text=True,
                             check=True).stdout
        return subprocess.run(["tmux", "-L", self.sock, "display-message", "-p", mod], env=self.env,
                              capture_output=True, text=True, check=True).stdout.rstrip("\n")

    def test_hidden_until_shown_then_renders_text_and_colour(self):
        self.assertEqual(self.render(), "")
        w = Env()
        try:
            w.login("a@example.com", "acct-a", "user-a")
            w.rollout("one", [token_line(NOW - 30, [(62, 1440, NOW + 3600)])])
            ft = w.root / "privtmux"
            ft.write_text("#!/bin/sh\nexec tmux -L %s \"$@\"\n" % self.sock)
            ft.chmod(0o755)
            env = dict(w.env, CODEX_POOL_TMUX=str(ft), TMUX_TMPDIR=str(self.root))
            subprocess.run([sys.executable, str(POOL), "sync"], env=env, check=True, capture_output=True)
        finally:
            w.cleanup()
        out = self.render()
        self.assertIn("1d 62% (", out)
        self.assertIn("#[fg=yellow]", out)
        self.assertIn("\U0010C101", out)


class UsageEventPaceTests(unittest.TestCase):
    """codex-pool's own pace weighs the usage events the publisher lists."""

    def pace(self, usage):
        code = ("import importlib.machinery, importlib.util, sys\n"
                "l = importlib.machinery.SourceFileLoader('cp', sys.argv[1])\n"
                "m = importlib.util.module_from_spec(importlib.util.spec_from_loader('cp', l)); l.exec_module(m)\n"
                "print(m.pace(40, 10080, 1000000 + 302400, 1000000, m.usage_rates()))")
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "usage.json"
            path.write_text(usage)
            r = subprocess.run([sys.executable, "-B", "-c", code, str(POOL)], capture_output=True, text=True,
                               timeout=30, env=dict(os.environ, CODEX_POOL_USAGE=str(path), CODEX_POOL_HOME=d))
        self.assertEqual(r.returncode, 0, r.stderr)
        return int(r.stdout)

    def test_pace(self):
        def usage(rates):
            return json.dumps({"providers": {"codex": {"session_pace": None, "weekly_pace": {"rates": rates}}}})
        self.assertEqual(self.pace(usage([{"from": 1, "until": 1000000, "cost": 0.5}])), 7)
        for plain in ("", "{}", usage([]), usage(None), usage([{"from": 1}]), usage([3])):
            self.assertEqual(self.pace(plain), -10, plain)


if __name__ == "__main__":
    unittest.main()
