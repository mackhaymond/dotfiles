"""Tests of the per-process disk-writes record (macOS's daily "disk writes" report ->
write_windows / disk_writers -> `api writers`, summary, report) and of the sampler's time budget.

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/mac-vitals -v

The disk-writes tests are black-box like test_api.py: `sample` runs with MAC_VITALS_DIAG_DIR
pointing at synthetic reports, never at /Library/Logs/DiagnosticReports. BudgetTest is the one
white-box class: it loads the script as a module to make a collector hang on purpose.
"""
import contextlib
import csv
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest

TZNAME = "America/Los_Angeles"
os.environ["TZ"] = TZNAME   # as test_api.py does: the CLI runs in this zone, so expected local times must too
time.tzset()
HERE = os.path.dirname(os.path.abspath(__file__))
PY = "/usr/bin/python3"
BIN = os.environ.get("MAC_VITALS_BIN") or os.path.normpath(
    os.path.join(HERE, "..", "..", "dot_local", "bin", "executable_mac-vitals"))
STEP = 10490000                 # "10.49 MB/step"
A0, A1 = 1796514691, 1796601091  # window A: 24 h, printed in -0800
B0, B1 = A1, A1 + 82851          # window B: starts where A ended, printed in -0500
CHROME = "Google Chrome Helper (Aperitif) (Chrome Helper (Aperitif))"

TMP = None
HOME = None


def setUpModule():
    global TMP, HOME
    TMP = tempfile.mkdtemp(prefix="mac-vitals-writers-")
    HOME = os.path.join(TMP, "home")
    os.mkdir(HOME)


def tearDownModule():
    shutil.rmtree(TMP, ignore_errors=True)


def cli(args, db, diag=None, timeout=180):
    e = dict(os.environ, TZ=TZNAME, HOME=HOME, MAC_VITALS_DB=db)
    e["MAC_VITALS_DIAG_DIR"] = diag or os.path.join(TMP, "no-such-folder")
    return subprocess.run([PY, BIN] + [str(a) for a in args], capture_output=True, text=True, timeout=timeout,
                          env=e, cwd=TMP)


def stamp(ts, hours):
    return time.strftime("%Y-%m-%d %H:%M:%S", time.gmtime(ts + hours * 3600)) + ".000 %+03d00" % hours


def report(folder, name, start, end, blocks, steps=None, lost=3, tz=-8, step="10.49 MB/step", age=3600):
    """Write a synthetic "disk writes" report shaped like the real ones; blocks = [(process, samples)]."""
    if steps is None:
        steps = sum(n for _, n in blocks)
    out = ["Date/Time:        " + stamp(start, tz), "End time:         " + stamp(end, tz),
           "OS Version:       macOS 26.6.2 (Build 25G83)", "Report Version:   72", "",
           "Event:            disk writes", "Signature:        com.apple.SystemStats.Daily.IO",
           "Duration:         %.2fs" % (end - start),
           "Duration Sampled: %.2fs (event starts 7.53s before samples, event ends 22.74s after samples)" % (end - start - 30),
           "Steps:            %d (%d samples lost, %s)" % (steps, lost, step), "",
           "Hardware model:   Mac16,8", "", "Binary Images:",
           "0\t\t\t<0048DB96-1737-3FC5-AF0C-AF784FA24A03>\t\t/usr/lib/libarchive.2.dylib",
           "6\tcom.apple.MobileSMS\t26.0 (1450.700.71)\t<03A0A208>\t\t/System/Applications/Messages.app/Contents/MacOS/Messages",
           ""]
    for i, (proc, n) in enumerate(blocks):
        out += ["", "Powerstats for:   " + proc, "UUID:             %d" % i, "Version:          1.26b (126.12.10)",
                'Resource Coalition: %d samples "app.example"(1024)' % n, "Num samples:      %d" % n,
                "Primary state:    %d samples state 0x17690" % n]
        out += ["%d %d %d + %d" % (k, n, 300 + k, 7196 + 13 * j) for j in range(40) for k in (0, 1)]
    path = os.path.join(folder, name)
    with open(path, "w") as fh:
        fh.write("\n".join(out) + "\n")
    os.utime(path, (time.time() - age, time.time() - age))
    return path


def query(db, sql, args=()):
    con = sqlite3.connect("file:%s?mode=ro" % db, uri=True)
    try:
        return con.execute(sql, args).fetchall()
    finally:
        con.close()


def sha(path):
    with open(path, "rb") as fh:
        return hashlib.sha256(fh.read()).hexdigest()


class Base(unittest.TestCase):
    maxDiff = None

    def run_cli(self, args, db, diag=None, rc=0):
        p = cli(args, db, diag)
        self.assertNotIn("Traceback", p.stderr, p.stderr[-2000:])
        self.assertEqual(p.returncode, rc, "exit code of %r\nstdout: %s\nstderr: %s" % (args, p.stdout[:600], p.stderr[-600:]))
        return p

    def api(self, *args, db, rc=0):
        doc = json.loads(self.run_cli(["api"] + list(args), db, rc=rc).stdout)
        self.assertEqual(doc.get("api_version"), 1)
        return doc

    def two_reports(self, folder):
        os.makedirs(folder, exist_ok=True)
        # node twice in one report, parenthesised names, a name that is a version
        report(folder, "disk writes_2026-12-06-155219_Mac.diag", A0, A1,
               [("node", 100), ("zen (Zen)", 30), (CHROME, 7), ("node", 50), ("2.1.345", 13)])
        report(folder, "disk writes_2026-12-07-145232_Mac.diag", B0, B1,
               [("bird", 60), ("zen (Zen)", 40)], lost=1, tz=-5)


class IngestTest(Base):
    def test_sample_takes_in_each_report_once(self):
        d = tempfile.mkdtemp(dir=TMP)
        db, diag = os.path.join(d, "v.db"), os.path.join(d, "diag")
        self.two_reports(diag)
        report(diag, "disk writes_2026-12-08-150000_Mac.diag", B1, B1 + 86400, [("late", 5)], age=0)  # still being written
        report(diag, "cpu_resource_2026-12-06-155219_Mac.diag", A0, A1, [("other-report", 9)])
        report(diag, "disk writes_2026-12-06-155219_Mac.txt", A0, A1, [("not-a-diag", 9)])
        with open(os.path.join(diag, "disk writes_2026-12-05-000000_Mac.diag"), "w") as fh:
            fh.write("Date/Time:        garbage\nnothing else\n")
        os.utime(fh.name, (time.time() - 5000, time.time() - 5000))

        p = self.run_cli(["sample"], db, diag)            # a new DB: the first sample backfills
        self.assertEqual(p.stderr.count("skipped"), 1, p.stderr)
        self.assertIn("disk writes_2026-12-05-000000_Mac.diag", p.stderr)
        self.assertEqual(query(db, "SELECT count(*), max(errors) FROM sample"), [(1, None)])
        wins = query(db, "SELECT ts, start_ts, file, steps, lost_steps, step_bytes, bytes, error FROM write_windows "
                         "WHERE error IS NULL ORDER BY ts")
        self.assertEqual(wins, [
            (A1, A0, "disk writes_2026-12-06-155219_Mac.diag", 200, 3, STEP, 200 * STEP, None),
            (B1, B0, "disk writes_2026-12-07-145232_Mac.diag", 100, 1, STEP, 100 * STEP, None)])
        bad = query(db, "SELECT file, start_ts, steps, bytes, error FROM write_windows WHERE error IS NOT NULL")
        self.assertEqual([r[:4] for r in bad], [("disk writes_2026-12-05-000000_Mac.diag", None, None, None)])
        self.assertTrue(bad[0][4])
        rows = query(db, "SELECT ts, name, steps, bytes FROM disk_writers ORDER BY ts, steps DESC")
        self.assertEqual(rows, [(A1, "node", 150, 150 * STEP), (A1, "zen (Zen)", 30, 30 * STEP),
                                (A1, "2.1.345", 13, 13 * STEP), (A1, CHROME, 7, 7 * STEP),
                                (B1, "bird", 60, 60 * STEP), (B1, "zen (Zen)", 40, 40 * STEP)])
        # the schema is readable through the door agents use
        got = self.api("sql", "SELECT name, sum(bytes) AS b FROM disk_writers GROUP BY name ORDER BY b DESC LIMIT 1", db=db)
        self.assertEqual(got["rows"], [{"name": "node", "b": 150 * STEP}])

        before = query(db, "SELECT * FROM write_windows ORDER BY file"), query(db, "SELECT * FROM disk_writers ORDER BY file, name")
        time.sleep(1.1)
        p = self.run_cli(["sample"], db, diag)            # again: nothing new, the bad report is not retried
        self.assertNotIn("skipped", p.stderr)
        self.assertEqual((query(db, "SELECT * FROM write_windows ORDER BY file"),
                          query(db, "SELECT * FROM disk_writers ORDER BY file, name")), before)

        # a report that appears later waits for the once-a-day check ...
        late = os.path.join(diag, "disk writes_2026-12-08-150000_Mac.diag")
        os.utime(late, (time.time() - 3600, time.time() - 3600))
        time.sleep(1.1)
        self.run_cli(["sample"], db, diag)
        self.assertEqual(query(db, "SELECT count(*) FROM disk_writers WHERE name = 'late'"), [(0,)])
        # ... and is taken in when that check is due
        con = sqlite3.connect(db)
        con.execute("UPDATE daily SET ts = ts - 86400")
        con.commit()
        con.close()
        time.sleep(1.1)
        self.run_cli(["sample"], db, diag)
        self.assertEqual(query(db, "SELECT ts, steps, bytes FROM disk_writers WHERE name = 'late'"),
                         [(B1 + 86400, 5, 5 * STEP)])
        self.assertEqual(query(db, "SELECT count(*) FROM write_windows"), [(4,)])
        self.assertEqual(query(db, "SELECT count(*), count(errors) FROM sample"), [(4, 0)])

    def test_other_step_units_and_no_lost_count(self):
        d = tempfile.mkdtemp(dir=TMP)
        db, diag = os.path.join(d, "v.db"), os.path.join(d, "diag")
        os.mkdir(diag)
        report(diag, "disk writes_a.diag", A0, A1, [("x", 4)], step="1.5 GB/step")
        path = report(diag, "disk writes_b.diag", B0, B1, [("y", 2)], step="512.00 KB/step")
        with open(path) as fh:
            text = fh.read().replace("(3 samples lost, ", "(")
        with open(path, "w") as fh:
            fh.write(text)
        os.utime(path, (time.time() - 900, time.time() - 900))
        self.run_cli(["sample"], db, diag)
        self.assertEqual(query(db, "SELECT name, bytes FROM disk_writers ORDER BY name"),
                         [("x", 4 * 1500000000), ("y", 2 * 512000)])
        self.assertEqual(query(db, "SELECT lost_steps, step_bytes FROM write_windows ORDER BY ts"),
                         [(3, 1500000000), (0, 512000)])

    def test_a_missing_or_unreadable_folder_costs_nothing(self):
        d = tempfile.mkdtemp(dir=TMP)
        db = os.path.join(d, "v.db")
        p = self.run_cli(["sample"], db, os.path.join(d, "nope"))
        self.assertEqual(p.stderr.strip(), "")
        not_a_dir = os.path.join(d, "file")
        open(not_a_dir, "w").close()
        time.sleep(1.1)
        p = self.run_cli(["sample"], db, not_a_dir)
        self.assertEqual(p.stderr.strip(), "")
        self.assertEqual(query(db, "SELECT count(*), count(errors) FROM sample"), [(2, 0)])
        self.assertEqual(query(db, "SELECT count(*) FROM write_windows"), [(0,)])


class ApiTest(Base):
    @classmethod
    def setUpClass(cls):
        d = tempfile.mkdtemp(dir=TMP)
        cls.db, diag = os.path.join(d, "v.db"), os.path.join(d, "diag")
        cls.two_reports(cls, diag)
        p = cli(["sample"], cls.db, diag)
        assert p.returncode == 0, p.stderr

    def test_totals_and_windows(self):
        doc = self.api("writers", db=self.db)
        self.assertEqual(doc["coverage"], {"windows": 2, "start_ts": A0, "end_ts": B1, "covered_s": B1 - A0})
        self.assertEqual(doc["bytes"], 300 * STEP)
        self.assertEqual([(p["name"], p["bytes"], p["windows"]) for p in doc["processes"]],
                         [("node", 150 * STEP, 1), ("zen (Zen)", 70 * STEP, 2), ("bird", 60 * STEP, 1),
                          ("2.1.345", 13 * STEP, 1), (CHROME, 7 * STEP, 1)])
        self.assertAlmostEqual(doc["processes"][0]["share_pct"], 50.0)
        self.assertAlmostEqual(sum(p["share_pct"] for p in doc["processes"]), 100.0)
        a, b = doc["windows"]
        self.assertEqual((a["ts"], a["start_ts"], a["bytes"], a["lost_bytes"]), (A1, A0, 200 * STEP, 3 * STEP))
        self.assertEqual((b["ts"], b["start_ts"], b["bytes"], b["lost_bytes"]), (B1, B0, 100 * STEP, 1 * STEP))
        self.assertEqual(a["processes"], [{"name": "node", "bytes": 150 * STEP}, {"name": "zen (Zen)", "bytes": 30 * STEP},
                                          {"name": "2.1.345", "bytes": 13 * STEP}, {"name": CHROME, "bytes": 7 * STEP}])
        self.assertEqual([p["name"] for p in b["processes"]], ["bird", "zen (Zen)"])
        self.assertNotIn("series", doc)

    def test_top_name_and_iso(self):
        doc = self.api("writers", "--top", "1", "--name", "zen (Zen)", "--iso", db=self.db)
        self.assertEqual([p["name"] for p in doc["processes"]], ["node"])
        self.assertEqual([[p["name"] for p in w["processes"]] for w in doc["windows"]], [["node"], ["bird"]])
        self.assertEqual(doc["bytes"], 300 * STEP)            # the total does not depend on --top
        self.assertEqual(doc["name"], "zen (Zen)")
        self.assertEqual([(s["ts"], s["bytes"]) for s in doc["series"]], [(A1, 30 * STEP), (B1, 40 * STEP)])
        for item in doc["windows"] + doc["series"]:
            self.assertRegex(item["time"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d-0[78]:00$")
        self.assertEqual(self.api("writers", "--name", "nobody", db=self.db)["series"], [])

    def test_range_selects_windows_by_their_end(self):
        doc = self.api("writers", "--since", A1 + 1, db=self.db)      # A ended a second before: only B
        self.assertEqual(doc["coverage"], {"windows": 1, "start_ts": B0, "end_ts": B1, "covered_s": B1 - B0})
        self.assertEqual([(p["name"], p["bytes"]) for p in doc["processes"]], [("bird", 60 * STEP), ("zen (Zen)", 40 * STEP)])
        self.assertAlmostEqual(doc["processes"][0]["share_pct"], 60.0)
        doc = self.api("writers", "--since", A1, "--until", B1, db=self.db)   # since inclusive, until exclusive: only A
        self.assertEqual([w["ts"] for w in doc["windows"]], [A1])
        self.assertEqual(doc["bytes"], 200 * STEP)
        doc = self.api("writers", "--since", B1 + 1, "--name", "node", db=self.db)
        self.assertEqual(doc["coverage"], {"windows": 0, "start_ts": None, "end_ts": None, "covered_s": None})
        self.assertIsNone(doc["bytes"])
        self.assertEqual((doc["processes"], doc["windows"], doc["series"]), ([], [], []))

    def test_bad_arguments(self):
        doc = self.api("writers", "--top", "0", db=self.db, rc=2)
        self.assertEqual(doc["error"]["code"], "bad_argument")
        doc = self.api("writers", "--limit", "3", db=self.db, rc=2)
        self.assertEqual(doc["error"]["code"], "bad_argument")

    def test_summary_report_schema_and_export(self):
        w = self.api("summary", db=self.db)["storage"]["writers"]
        self.assertEqual((w["windows"], w["start_ts"], w["end_ts"], w["covered_s"], w["bytes"]),
                         (2, A0, B1, B1 - A0, 300 * STEP))
        self.assertEqual([(p["name"], p["bytes"]) for p in w["processes"]][:2], [("node", 150 * STEP), ("zen (Zen)", 70 * STEP)])
        self.assertIsNone(self.api("summary", "--until", A1, db=self.db)["storage"]["writers"])
        out = self.run_cli(["report"], self.db).stdout
        self.assertIn("Biggest disk writers (3.1 GB in macOS's 2 daily reports", out)
        self.assertIn("%s → %s" % (time.strftime("%Y-%m-%d %H:%M", time.localtime(A0)),
                                   time.strftime("%Y-%m-%d %H:%M", time.localtime(B1))), out)
        tail = out[out.index("Biggest disk writers"):].splitlines()
        self.assertEqual(tail[1].split(), ["node", "1.6", "GB"])
        self.assertEqual(tail[2].split(), ["zen", "(Zen)", "0.7", "GB"])
        schema = self.api("schema", db=self.db)
        self.assertEqual([c["name"] for c in schema["tables"]["write_windows"]],
                         [r[1] for r in query(self.db, "PRAGMA table_info(write_windows)")])
        self.assertEqual([c["name"] for c in schema["tables"]["disk_writers"]],
                         [r[1] for r in query(self.db, "PRAGMA table_info(disk_writers)")])
        self.assertIn("writers", [r["name"] for r in schema["resources"]])
        self.assertIn("writers", schema["summary"]["storage"])
        rows = list(csv.reader(io.StringIO(self.run_cli(
            ["api", "export", "--table", "disk_writers", "--format", "csv"], self.db).stdout)))
        self.assertEqual(rows[0], ["ts", "file", "name", "steps", "bytes"])
        self.assertEqual(len(rows) - 1, 6)
        lines = self.run_cli(["api", "export", "--table", "write_windows", "--format", "jsonl", "--since", A1 + 1],
                             self.db).stdout.splitlines()
        self.assertEqual([json.loads(x)["ts"] for x in lines], [B1])

    def test_a_db_from_before_the_tables(self):
        db = os.path.join(tempfile.mkdtemp(dir=TMP), "old.db")
        subprocess.run([PY, os.path.join(HERE, "make_fixture.py"), db, "--days", "2", "--seed", "5"], check=True,
                       capture_output=True)
        self.assertEqual(query(db, "SELECT count(*) FROM sqlite_master WHERE name IN ('write_windows', 'disk_writers')"),
                         [(0,)])
        before = sha(db)
        doc = self.api("writers", "--name", "node", db=db)
        self.assertEqual((doc["bytes"], doc["processes"], doc["windows"], doc["series"]), (None, [], [], []))
        self.assertEqual(doc["coverage"]["windows"], 0)
        self.assertIsNone(self.api("summary", db=db)["storage"]["writers"])
        self.assertNotIn("Biggest disk writers", self.run_cli(["report"], db).stdout)
        out = self.run_cli(["api", "export", "--table", "disk_writers", "--format", "csv"], db).stdout
        self.assertEqual(out.strip(), "ts,file,name,steps,bytes")
        self.assertEqual(sha(db), before)


class BudgetTest(unittest.TestCase):
    """One sample's commands share a time budget; a ps that timed out gets one more try at the end."""

    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.mkdtemp(dir=TMP)
        old, dont = os.environ.get("MAC_VITALS_DB"), sys.dont_write_bytecode
        os.environ["MAC_VITALS_DB"] = os.path.join(cls.dir, "unit.db")   # the sidecar goes next to it
        sys.dont_write_bytecode = True                                    # no __pycache__ beside the source
        try:
            loader = importlib.machinery.SourceFileLoader("mac_vitals_under_test", BIN)
            cls.mv = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
            loader.exec_module(cls.mv)
        finally:
            sys.dont_write_bytecode = dont
            if old is None:
                del os.environ["MAC_VITALS_DB"]
            else:
                os.environ["MAC_VITALS_DB"] = old
        cls.saved = dict((k, getattr(cls.mv, k)) for k in ("procs", "thermal", "SAMPLE_BUDGET"))

    def tearDown(self):
        for k, v in self.saved.items():
            setattr(self.mv, k, v)
        self.mv._deadline = None

    def collect(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            row = self.mv.collect_sample()
        self.assertIsNone(self.mv._deadline, "the budget must end with the sample")
        return row

    def fake_ps(self, results, log):
        def procs(boot_ts, now):
            log.append("ps")
            r = results.pop(0)
            if isinstance(r, Exception):
                raise r
            return r

        def thermal():
            log.append("thermal")
            return 0
        self.mv.procs, self.mv.thermal = procs, thermal

    GOOD = {"claude_procs": 3, "top_procs": "{}", "top_cpu": None, "nprocs": 5}

    def timeout(self):
        return subprocess.TimeoutExpired(["/bin/ps"], 10)

    def test_run_is_capped_by_what_is_left(self):
        mv = self.mv
        self.assertEqual(mv.run("/bin/echo", "hi"), b"hi\n")           # no sample running: no budget
        self.assertLessEqual(mv.PS_TIMEOUT, mv.SAMPLE_BUDGET)
        self.assertLess(mv.SAMPLE_BUDGET, 60)
        mv._deadline = time.monotonic() + 1
        t = time.time()
        with self.assertRaises(subprocess.TimeoutExpired):
            mv.run("/bin/sleep", "20")
        self.assertLess(time.time() - t, 5)
        mv._deadline = time.monotonic() - 1
        t = time.time()
        with self.assertRaises(mv.BudgetSpent):
            mv.run("/bin/sleep", "20")
        self.assertLess(time.time() - t, 1)

    def test_a_timed_out_ps_is_retried_once_after_the_other_collectors(self):
        log = []
        self.fake_ps([self.timeout(), dict(self.GOOD)], log)
        row = self.collect()
        self.assertEqual(log, ["ps", "thermal", "ps"])
        self.assertEqual((row["claude_procs"], row["nprocs"]), (3, 5))
        self.assertNotIn("ps:", row["errors"] or "")
        self.assertIsNotNone(row["mem_used"])

    def test_a_ps_that_times_out_twice_is_one_error_and_the_row_survives(self):
        log = []
        self.fake_ps([self.timeout(), self.timeout(), dict(self.GOOD)], log)
        row = self.collect()
        self.assertEqual(log, ["ps", "thermal", "ps"])
        self.assertEqual(row["errors"].count("ps: "), 1)
        self.assertIn("timed out", row["errors"])
        self.assertNotIn("claude_procs", row)
        for k in ("ts", "boot_ts", "mem_used", "cpu_idle", "disk_used"):
            self.assertIsNotNone(row[k], k)

    def test_other_ps_failures_are_not_retried(self):
        log = []
        self.fake_ps([ValueError("bad ps line"), dict(self.GOOD)], log)
        row = self.collect()
        self.assertEqual(log, ["ps", "thermal"])
        self.assertIn("ps: bad ps line", row["errors"])

    def test_no_retry_when_the_budget_is_nearly_gone(self):
        log = []
        self.fake_ps([self.timeout(), dict(self.GOOD)], log)
        slow = self.mv.thermal

        def thermal():
            self.mv._deadline = time.monotonic() + self.mv.PS_RETRY_MIN - 1   # as if the collectors used it up
            return slow()
        self.mv.thermal = thermal
        row = self.collect()
        self.assertEqual(log, ["ps", "thermal"])
        self.assertEqual(row["errors"].count("ps: "), 1)

    def test_a_spent_budget_fails_fast_and_still_gives_a_row(self):
        self.mv.SAMPLE_BUDGET = 0
        t = time.time()
        row = self.collect()
        self.assertLess(time.time() - t, 3)
        for k in ("ts", "boot_ts", "ncpu", "cpu_idle", "disk_used"):      # read in-process: no command needed
            self.assertIsNotNone(row[k], k)
        for label in ("vm", "ps", "battery", "thermal"):
            self.assertIn("%s: not run" % label, row["errors"])
        self.assertEqual(row["errors"].count("ps: "), 1)
        self.assertNotIn("mem_used", row)


if __name__ == "__main__":
    unittest.main()
