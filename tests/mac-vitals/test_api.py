"""Black-box tests of the mac-vitals CLI and its `api`, written to CONTRACT.md v1.

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/mac-vitals -v

MAC_VITALS_BIN picks the CLI under test (default: the chezmoi source file).
Every call runs in a subprocess with MAC_VITALS_DB pointing at a scratch DB,
TZ pinned to America/Los_Angeles and HOME pointing at an empty temp dir, so a
CLI that ignored MAC_VITALS_DB could still not reach the live database.

Where the contract leaves a choice open the test says so in a comment tagged
AMBIGUOUS and either accepts both readings or names the reading it asserts.
"""
import csv
import hashlib
import io
import json
import math
import os
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import unittest

TZNAME = "America/Los_Angeles"
os.environ["TZ"] = TZNAME
time.tzset()

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import make_fixture as mf  # noqa: E402

PY = "/usr/bin/python3"
BIN = os.environ.get("MAC_VITALS_BIN") or os.path.normpath(
    os.path.join(HERE, "..", "..", "dot_local", "bin", "executable_mac-vitals"))
END = 1795000000          # fixed end of the main fixture (2026-11-18 in Los Angeles; spans the Nov 1 DST change)
U32 = 2 ** 32
GB = 1024 ** 3
PAGE = 16384
MEM = 51539607552
AGGS = ("avg", "min", "max", "sum", "last", "p50", "p90", "p95", "p99", "count")
UNITS = {"bytes", "seconds", "unix", "percent", "count", "W", "mW", "celsius", "load", "bool", "level", "ticks",
         "text", "json",
         # added by rulings after v1: energy, and the v3 battery columns
         "Wh", "mA", "mV", "mAh"}
GAUGES = ["mem_used", "mem_app", "mem_wired", "mem_compressed", "mem_cached", "swap_used", "pressure", "load1",
          "load5", "load15", "gpu_util", "gpu_mem_inuse", "gpu_mem_alloc", "disk_used", "disk_total", "batt_pct",
          "batt_cycles", "batt_temp_c", "on_ac", "sys_power_mw", "adapter_w", "claude_procs", "nprocs",
          "user_idle_s", "lid_closed", "thermal"]
DERIVED_GAUGES = ["disk_free", "batt_health_pct", "present", "mem_used_pct", "power_now_w"]
RATES = ["cpu_busy_cores", "cpu_busy_pct", "p_busy_cores", "e_busy_cores", "power_w", "swapout_bytes_per_h"]
TOTALS = ["swapout_bytes", "swapin_bytes", "io_read_bytes", "io_written_bytes", "net_in_bytes", "net_out_bytes",
          "energy_wh", "awake_s", "present_s"]
ALL_METRICS = GAUGES + DERIVED_GAUGES + RATES + TOTALS
RESOURCES = ["schema", "status", "latest", "metrics", "series", "summary", "procs", "apps", "writers", "events",
             "samples", "daily", "smart", "notes", "sql", "export"]
DIST_KEYS = {"avg", "p50", "p90", "p95", "p99", "max"}
# one valid invocation of every JSON resource
EVERY = [["schema"], ["status"], ["latest"], ["metrics"], ["series", "--metrics", "mem_used,cpu_busy_cores"],
         ["summary"], ["procs", "--by", "mem"], ["procs", "--by", "cpu"], ["apps"], ["writers"], ["events"], ["samples"],
         ["daily"], ["smart"], ["notes"], ["sql", "SELECT count(*) AS c FROM sample"]]

TMP = None      # module temp dir
FIX = None      # main fixture (60 days, seed 1, fixed END); never written to
TRUTH = None
FRESH = None    # 3-day fixture ending a minute ago
FAKE_HOME = None


def setUpModule():
    global TMP, FIX, TRUTH, FRESH, FAKE_HOME
    TMP = tempfile.mkdtemp(prefix="mac-vitals-test-")
    FAKE_HOME = os.path.join(TMP, "home")
    os.mkdir(FAKE_HOME)
    # `sample` takes in macOS's "disk writes" reports: keep every run here off the real folder (test_writers.py covers it)
    os.environ["MAC_VITALS_DIAG_DIR"] = os.path.join(TMP, "no-diag-reports")
    FIX = os.path.join(TMP, "fixture.db")
    FRESH = os.path.join(TMP, "fresh.db")
    gen = os.path.join(HERE, "make_fixture.py")
    subprocess.run([PY, gen, FIX, "--days", "60", "--seed", "1", "--end", str(END)], check=True,
                   capture_output=True)
    subprocess.run([PY, gen, FRESH, "--days", "3", "--seed", "3", "--end", str(int(time.time()) - 60)],
                   check=True, capture_output=True)
    with open(FIX + ".truth.json") as fh:
        TRUTH = json.load(fh)


def tearDownModule():
    shutil.rmtree(TMP, ignore_errors=True)


# ------------------------------------------------------------------ helpers

def cli(args, db, timeout=120, env=None):
    e = dict(os.environ)
    e["TZ"] = TZNAME
    e["HOME"] = FAKE_HOME
    e.pop("MAC_VITALS_DB", None)
    if db is not None:
        e["MAC_VITALS_DB"] = db
    e.update(env or {})
    return subprocess.run([PY, BIN] + [str(a) for a in args], capture_output=True, text=True, timeout=timeout,
                          env=e, cwd=TMP)


def sha(path):
    with open(path, "rb") as fh:
        return hashlib.sha256(fh.read()).hexdigest()


def copy_db(src, name):
    dst = os.path.join(tempfile.mkdtemp(dir=TMP), name)
    shutil.copyfile(src, dst)
    return dst


def scratch(name="mini.db"):
    return os.path.join(tempfile.mkdtemp(dir=TMP), name)


def make_db(path, samples=(), daily=(), smart=(), notes=(), note_table=True):
    """A hand-built DB with the real schema; unspecified sample columns are NULL."""
    db = sqlite3.connect(path)
    db.executescript(mf.SCHEMA)
    if not note_table:
        db.execute("DROP TABLE note")
    for r in samples:
        full = dict.fromkeys(mf.COLS)
        full.update(r)
        for k in mf.JSON_COLS:
            if full[k] is not None and not isinstance(full[k], str):
                full[k] = json.dumps(full[k])
        db.execute("INSERT INTO sample VALUES (%s)" % ",".join("?" * len(mf.COLS)), [full[k] for k in mf.COLS])
    db.executemany("INSERT INTO daily VALUES (?,?,?,?,?,?,?,?,?,?,?)", daily)
    db.executemany("INSERT INTO smart VALUES (?,?,?,?,?,?,?,?)", smart)
    if note_table:
        db.executemany("INSERT INTO note VALUES (?,?,?)", notes)
    db.commit()
    db.close()
    return path


def S(ts, boot_ts, **kw):
    r = {"ts": ts, "boot_ts": boot_ts, "ncpu": 14, "mem_total": MEM, "n_ecores": 4}
    r.update(kw)
    return r


def query(path, sql, args=()):
    db = sqlite3.connect("file:%s?mode=ro" % path, uri=True)
    db.row_factory = sqlite3.Row
    try:
        return db.execute(sql, args).fetchall()
    finally:
        db.close()


def local(y, mo, d, h=0, mi=0, s=0):
    return int(time.mktime((y, mo, d, h, mi, s, 0, 0, -1)))


def local_midnight(ts):
    lt = time.localtime(ts)
    return int(time.mktime((lt.tm_year, lt.tm_mon, lt.tm_mday, 0, 0, 0, 0, 0, -1)))


T0 = local(2026, 11, 10, 10)   # base time of the hand-built DBs (no DST change nearby)


def strict_constant(name):
    raise ValueError("non-standard JSON constant %s" % name)


class Base(unittest.TestCase):
    maxDiff = None

    def run_cli(self, args, db, rc=0, **kw):
        p = cli(args, db, **kw)
        self.assertNotIn("Traceback", p.stderr, "traceback from %r:\n%s" % (args, p.stderr[-2000:]))
        self.assertNotIn("Traceback", p.stdout, "traceback on stdout from %r" % (args,))
        allowed = rc if isinstance(rc, tuple) else (rc,)
        self.assertIn(p.returncode, allowed, "exit code of %r\nstdout: %s\nstderr: %s" % (
            args, p.stdout[:600], p.stderr[-600:]))
        return p

    def api(self, *args, db=None, rc=0):
        """Run `api ...` and return the one JSON document it must print."""
        p = self.run_cli(["api"] + list(args), FIX if db is None else db, rc=rc)
        try:
            doc = json.loads(p.stdout, parse_constant=strict_constant)   # NaN / Infinity are not JSON
        except ValueError:
            self.fail("stdout of api %r is not one JSON document: %r" % (args, p.stdout[:400]))
        self.assertIsInstance(doc, dict)
        self.assertEqual(doc.get("api_version"), 1)
        if p.returncode == 0:
            self.assertNotIn("error", doc)
        return doc

    def api_err(self, *args, code, db=None, rc=None):
        # ruling: bad_argument / unknown_resource / unknown_metric exit 2; no_db / sql_error / not_read_only exit 1
        if rc is None:
            rc = 2 if code in ("bad_argument", "unknown_resource", "unknown_metric") else 1
        doc = self.api(*args, db=db, rc=rc)
        self.assertGreaterEqual(set(doc), {"api_version", "error"}, "error envelope of api %r: %r" % (args, doc))
        self.assertEqual(doc["error"].get("code"), code, "api %r -> %r" % (args, doc))
        self.assertIsInstance(doc["error"].get("message"), str)
        self.assertTrue(doc["error"]["message"])
        return doc

    def near(self, a, b, rel=1e-6, abs_=1e-6, msg=None):
        self.assertIsNotNone(a, msg)
        self.assertIsInstance(a, (int, float), msg)
        self.assertNotIsInstance(a, bool, msg)
        self.assertTrue(math.isclose(a, b, rel_tol=rel, abs_tol=abs_), "%s: got %r, expected %r" % (msg or "", a, b))

    def check_tz(self, doc):
        """`tz` names the local zone: a string, or an object describing it (shape is not fixed)."""
        tz = doc.get("tz")
        self.assertTrue(tz, "envelope has no tz")
        if isinstance(tz, dict):
            if "offset_s" in tz:
                self.assertEqual(tz["offset_s"], time.localtime(doc["generated_at"]).tm_gmtoff)
            if "name" in tz:
                self.assertEqual(tz["name"], TZNAME)
        else:
            self.assertIsInstance(tz, str)

    def null_dist(self, got):
        self.assertIsInstance(got, dict)
        for k in DIST_KEYS:
            self.assertIn(k, got)
            self.assertIsNone(got[k], k)

    def check_dist(self, got, values, name=""):
        """`dist` object against the raw values. Percentile method is not fixed by
        the contract, so pXX only has to lie between the two neighbouring order statistics."""
        self.assertIsInstance(got, dict, name)
        self.assertGreaterEqual(set(got), DIST_KEYS, name)
        vals = sorted(v for v in values if v is not None)
        if not vals:
            self.null_dist(got)
            return
        self.near(got["avg"], sum(vals) / float(len(vals)), msg=name + ".avg")
        self.near(got["max"], vals[-1], msg=name + ".max")
        for q in (50, 90, 95, 99):
            pos = q / 100.0 * (len(vals) - 1)
            lo, hi = vals[int(math.floor(pos))], vals[int(math.ceil(pos))]
            v = got["p%d" % q]
            self.assertIsNotNone(v, "%s.p%d" % (name, q))
            tol = 1e-6 * max(1.0, abs(hi))
            self.assertTrue(lo - tol <= v <= hi + tol, "%s.p%d = %r not in [%r, %r]" % (name, q, v, lo, hi))

    def pct_either(self, got, hits, n_known, n_all, name=""):
        # AMBIGUOUS: "percent of samples" when the column is NULL in some samples; either denominator passes.
        opts = [100.0 * hits / d for d in (n_known, n_all) if d]
        self.assertTrue(any(math.isclose(got, o, rel_tol=1e-6, abs_tol=1e-6) for o in opts),
                        "%s: got %r, expected one of %r" % (name, got, opts))

    def points(self, *args, db=None):
        doc = self.api("series", *args, db=db)
        return doc, {p["ts"]: p for p in doc["points"]}


def intervals(path, since=None, until=None):
    """ts -> derived interval values (the fixture generator's own reading of the contract)."""
    rows = query(path, "SELECT * FROM sample ORDER BY ts")
    out = {}
    for a, b in zip(rows, rows[1:]):
        if (since is None or b["ts"] >= since) and (until is None or b["ts"] < until):
            v = mf.interval_values(a, b)
            if v:
                out[b["ts"]] = v
    return out


# ------------------------------------------------------------- hand-built DBs

B1, B2 = T0 - 5000, T0 + 550


def counter_rows():
    """Seven samples exercising every counter rule; expected values are in CountersTest."""
    c0 = [[1000, 500, 50000, 0] for _ in range(14)]
    c0[0][0] = U32 - 50        # core 0 user wraps
    c0[6][2] = U32 - 100       # core 6 idle wraps
    c1 = []
    for j, (u, s, i, n) in enumerate(c0):
        if j < 4:
            d = (10000, 5000, 15000, 0)        # each E-core 50 % busy
        elif j in (4, 5):
            d = (20000, 10000, 0, 0)           # two P-cores flat out
        else:
            d = (0, 0, 30000, 0)               # the rest idle
        c1.append([(u + d[0]) % U32, (s + d[1]) % U32, (i + d[2]) % U32, n])
    small = [[10, 10, 100, 0] for _ in range(14)]
    return [
        # on AC at both ends: 30 readings averaging 20 W in; into the battery, the mean of the endpoints'
        # V x I: (12 V x 0.5 A + 13 V x 1 A) / 2 = 9.5 W -> 10.5 W. batt_raw_mah (+600 mAh would be 90 W)
        # and batt_power_acc (100 W) are not used here
        S(T0, B1, swapouts=100, swapins=10, io_read=1000, io_written=5000, net_in=100, net_out=50,
          power_in_acc=1000000, power_in_acc_n=100, batt_raw_mah=5000, batt_mv=12000, batt_ma=500,
          power_in_mw=50000, batt_power_acc=0, batt_power_acc_n=100, batt_dis_acc=0, batt_dis_acc_n=0, cpu_user=1000, cpu_sys=500, cpu_idle=U32 - 1000, cpu_nice=0,
          core_ticks=c0, user_idle_s=10.0, disk_total=1000, disk_used=400, batt_nominal=5000, batt_design=6250,
          mem_used=MEM // 2, on_ac=1),
        S(T0 + 300, B1, swapouts=110, swapins=13, io_read=1500, io_written=6000, net_in=400, net_out=250,
          power_in_acc=1600000, power_in_acc_n=130, batt_raw_mah=5600, batt_mv=13000, batt_ma=1000,
          power_in_mw=20000, batt_power_acc=3000000, batt_power_acc_n=130, batt_dis_acc=900000, batt_dis_acc_n=9, cpu_user=31000, cpu_sys=12500, cpu_idle=377000, cpu_nice=0,
          core_ticks=c1, user_idle_s=299.9, disk_total=1000, disk_used=450, mem_used=MEM // 4, on_ac=1),
        # reboot between two samples 300 s apart: every counter restarted lower; not an interval
        S(T0 + 600, B2, swapouts=5, swapins=1, io_read=10, io_written=100, net_in=10, net_out=5,
          power_in_acc=500, power_in_acc_n=1, batt_raw_mah=5000, batt_mv=12000, batt_ma=0, power_in_mw=9000,
          cpu_user=10, cpu_sys=10, cpu_idle=100, cpu_nice=0, core_ticks=small, user_idle_s=300.0, on_ac=1),
        # same boot: a negative delta counts 0, NULLs give null (no battery voltage -> no power)
        S(T0 + 900, B2, swapouts=3, swapins=1, io_read=None, io_written=600, net_in=None, net_out=25,
          power_in_acc=5000, power_in_acc_n=31, batt_raw_mah=5000, batt_mv=None, batt_ma=100, power_in_mw=9000,
          user_idle_s=None, on_ac=1),
        # 1200 s later (> 3 x 300): a gap, deltas across it are excluded. Now on battery; power_in_mw is stale
        S(T0 + 2100, B2, swapouts=1000, swapins=1, io_read=100, io_written=10600, net_in=5000, net_out=1025,
          power_in_acc=10000, power_in_acc_n=50, batt_raw_mah=4000, batt_mv=11000, batt_ma=-1500,
          power_in_mw=7777, cpu_user=1000, cpu_sys=1000, cpu_idle=100000, cpu_nice=0, user_idle_s=5000.0,
          on_ac=0),
        # 600 s later: a missed sample, still one interval. On battery at both ends: the input counts 0
        # whatever the accumulator did; 250 mAh left the pack at a mean 12 V = 3 Wh in 1/6 h = 18 W
        S(T0 + 2700, B2, swapouts=1010, swapins=4, io_read=350, io_written=10900, net_in=5500, net_out=1125,
          power_in_acc=10999, power_in_acc_n=53, batt_raw_mah=3750, batt_mv=13000, batt_ma=-1000,
          power_in_mw=None, batt_dis_acc=6000000, batt_dis_acc_n=60, cpu_user=43000, cpu_sys=43000, cpu_idle=856000, cpu_nice=0, user_idle_s=1.0,
          on_ac=0),
        # exactly 900 s later: still an interval. Plugged in during it (one end on battery, so the charge
        # counter is used): 90 readings averaging 40 W in, 500 mAh went into the pack at 13 V = 6.5 Wh
        # in 1/4 h = 26 W, so the system used 14 W
        S(T0 + 3600, B2, swapouts=1011, swapins=4, io_read=350, io_written=10901, net_in=5501, net_out=1126,
          power_in_acc=3610999, power_in_acc_n=143, batt_raw_mah=4250, batt_mv=13000, batt_ma=2000,
          power_in_mw=40000, cpu_user=43000, cpu_sys=43000, cpu_idle=2116000, cpu_nice=0, user_idle_s=2.0,
          on_ac=1),
    ]


def weights(path):
    """ts -> seconds a sample stands for: 300, or the time since the previous sample of the same
    boot when that is under 300 s."""
    out, prev = {}, None
    for r in query(path, "SELECT ts, boot_ts FROM sample ORDER BY ts"):
        w = 300
        if prev is not None and prev["boot_ts"] is not None and prev["boot_ts"] == r["boot_ts"] \
                and r["ts"] - prev["ts"] < 300:
            w = r["ts"] - prev["ts"]
        out[r["ts"]] = w
        prev = r
    return out


def agg_rows():
    """10:00-11:55 (24 samples) and 15:00-15:55 (12 samples) local; mem_used NULL in the 6th."""
    rows = []
    stamps = [T0 + 300 * i for i in range(24)] + [T0 + 5 * 3600 + 300 * i for i in range(12)]
    for i, ts in enumerate(stamps):
        rows.append(S(ts, T0 - 100, mem_used=None if i == 5 else (i + 1) * GB, load1=i * 0.5,
                      user_idle_s=10.0 if i % 2 == 0 else 1000.0))
    return rows


# ------------------------------------------------------------------- envelope

class EnvelopeTest(Base):
    def test_success_envelope_on_every_resource(self):
        now = time.time()
        for args in EVERY:
            with self.subTest(resource=args[0]):
                doc = self.api(*args)
                for k in ("api_version", "generated_at", "db", "range", "tz"):
                    self.assertIn(k, doc)
                self.check_tz(doc)
                self.assertIsInstance(doc["generated_at"], int)
                self.assertLess(abs(doc["generated_at"] - now), 120)
                self.assertEqual(os.path.realpath(doc["db"]), os.path.realpath(FIX))
                self.assertEqual(doc["range"], {"since": None, "until": None})

    def test_range_is_echoed_as_unix(self):
        for res in (["samples"], ["summary"], ["events"], ["daily"], ["series", "--metrics", "load1"]):
            with self.subTest(resource=res[0]):
                doc = self.api(*(res + ["--since", "1794000000", "--until", "1794500000"]))
                self.assertEqual(doc["range"], {"since": 1794000000, "until": 1794500000})

    def test_pretty_indents_and_plain_is_compact_single_document(self):
        plain = self.run_cli(["api", "metrics"], FIX).stdout
        pretty = self.run_cli(["api", "metrics", "--pretty"], FIX).stdout
        a, b = json.loads(plain), json.loads(pretty)
        a.pop("generated_at"), b.pop("generated_at")
        self.assertEqual(a, b)
        self.assertIn("\n ", pretty)
        self.assertGreater(len(pretty.splitlines()), len(plain.splitlines()))

    def test_api_reads_never_write(self):
        db = copy_db(FIX, "ro.db")
        d = os.path.dirname(db)
        before = sha(db)
        for args in EVERY + [["export", "--table", "sample", "--format", "csv", "--days", "1"]]:
            self.run_cli(["api"] + args, db)
        self.assertEqual(sha(db), before)
        self.assertEqual(os.listdir(d), ["ro.db"], "an api read left files next to the DB")

    def test_api_works_on_a_read_only_file(self):
        db = copy_db(FIX, "locked.db")
        os.chmod(db, stat.S_IRUSR)
        os.chmod(os.path.dirname(db), stat.S_IRUSR | stat.S_IXUSR)
        try:
            self.assertEqual(self.api("status", db=db)["samples"], TRUTH["samples"])
            self.assertEqual(self.api("summary", db=db)["coverage"]["samples"], TRUTH["samples"])
        finally:
            os.chmod(os.path.dirname(db), stat.S_IRWXU)


class ErrorTest(Base):
    def test_unknown_resource(self):
        self.api_err("nosuch", code="unknown_resource")

    def test_api_without_resource_is_an_error_envelope(self):
        doc = self.api(rc=2)
        self.assertIn("error", doc)
        self.assertIn(doc["error"]["code"], ("bad_argument", "unknown_resource"))

    def test_missing_db_is_no_db_and_is_not_created(self):
        d = tempfile.mkdtemp(dir=TMP)
        for path in (os.path.join(d, "absent.db"), os.path.join(d, "no", "such", "dir", "x.db")):
            for args in EVERY:
                if args[0] in ("schema", "metrics"):   # static resources may answer without a DB
                    continue
                with self.subTest(resource=args[0], path=os.path.basename(path)):
                    self.api_err(*args, code="no_db", db=path)
                    self.assertFalse(os.path.exists(path), "api created the DB")
        self.assertEqual(os.listdir(d), [])

    def test_missing_db_export_is_no_db(self):
        path = os.path.join(tempfile.mkdtemp(dir=TMP), "absent.db")
        self.api_err("export", "--table", "sample", "--format", "csv", code="no_db", db=path)
        self.assertFalse(os.path.exists(path))

    def test_bad_arguments(self):
        cases = [
            ["samples", "--since", "notatime"], ["samples", "--until", "12:99"], ["samples", "--days", "x"],
            ["samples", "--limit", "many"], ["samples", "--order", "sideways"], ["samples", "--cols", "ts,nope"],
            ["series"], ["series", "--metrics", "mem_used", "--bucket", "1m"],
            ["series", "--metrics", "mem_used", "--bucket", "soon"],
            ["series", "--metrics", "mem_used:median"], ["series", "--metrics", "mem_used", "--agg", "median"],
            ["procs", "--by", "smell"], ["export", "--table", "nosuch", "--format", "csv"],
            ["export", "--table", "sample", "--format", "xml"], ["export", "--format", "csv"], ["sql"],
            ["summary", "--frobnicate"],
            # review rulings: values that overflow or are not finite
            ["samples", "--days", "inf"], ["samples", "--days", "nan"], ["samples", "--days", "1e400"],
            ["summary", "--days", "inf"], ["samples", "--since", "99999999999999999999"],
            ["samples", "--until", "99999999999999999999"],
            ["series", "--metrics", "mem_used", "--bucket", "100000000000d"],
            ["samples", "--limit", "99999999999999999999999"],
            # rulings: --days together with --since; a range option on an unranged resource
            ["samples", "--days", "2", "--since", "1794000000"],
            ["status", "--days", "2"], ["schema", "--since", "1d"], ["latest", "--until", "1d"],
            ["metrics", "--days", "1"],
        ]
        for args in cases:
            with self.subTest(args=" ".join(args)):
                self.api_err(*args, code="bad_argument")

    def test_unknown_metric(self):
        self.api_err("series", "--metrics", "mem_used,flux_capacitor", code="unknown_metric")

    def test_db_without_any_table_is_clean(self):
        path = scratch("blank.db")
        sqlite3.connect(path).close()
        open(path, "ab").close()
        for args in EVERY:
            with self.subTest(resource=args[0]):
                self.api(*args, db=path, rc=(0, 1))   # empty result or clean error; never a traceback


# -------------------------------------------------------------- range parsing

class RangeTest(Base):
    def ts_of(self, *args, db=None):
        doc = self.api("samples", "--cols", "ts", "--limit", "100000", *args, db=db)
        self.assertFalse(doc["truncated"])
        return doc, [r["ts"] for r in doc["rows"]]

    def test_unix_since_inclusive_until_exclusive(self):
        all_ts = [r["ts"] for r in query(FIX, "SELECT ts FROM sample ORDER BY ts")]
        a, b = all_ts[4000], all_ts[4100]
        doc, got = self.ts_of("--since", a, "--until", b)
        self.assertEqual(got, all_ts[4000:4100])          # a is in, b is out
        self.assertEqual(doc["range"], {"since": a, "until": b})
        _, got = self.ts_of("--since", a + 1, "--until", b + 1)
        self.assertEqual(got, all_ts[4001:4101])
        _, got = self.ts_of("--until", all_ts[10])
        self.assertEqual(got, all_ts[:10])
        _, got = self.ts_of("--since", all_ts[-10])
        self.assertEqual(got, all_ts[-10:])

    def test_iso_date_and_datetime_are_local(self):
        a, b = local(2026, 11, 10), local(2026, 11, 11)
        want = [r["ts"] for r in query(FIX, "SELECT ts FROM sample WHERE ts >= ? AND ts < ? ORDER BY ts", (a, b))]
        self.assertGreater(len(want), 50)
        doc, got = self.ts_of("--since", "2026-11-10", "--until", "2026-11-11")
        self.assertEqual(doc["range"], {"since": a, "until": b})
        self.assertEqual(got, want)
        a2, b2 = local(2026, 11, 10, 14, 30), local(2026, 11, 10, 18, 5)
        doc, got = self.ts_of("--since", "2026-11-10T14:30", "--until", "2026-11-10T18:05")
        self.assertEqual(doc["range"], {"since": a2, "until": b2})
        self.assertEqual(got, [t for t in want if a2 <= t < b2])

    def test_iso_date_in_daylight_time(self):
        # 2026-10-15 is PDT (UTC-7); the main fixture's END is PST (UTC-8)
        doc = self.api("samples", "--cols", "ts", "--since", "2026-10-15", "--until", "2026-10-16T00:00")
        self.assertEqual(doc["range"], {"since": local(2026, 10, 15), "until": local(2026, 10, 16)})
        self.assertEqual(local(2026, 10, 16) - local(2026, 10, 15), 86400)
        self.assertEqual(local(2026, 10, 15) % 86400, 7 * 3600)

    def test_relative_ages(self):
        for spec, secs in (("30m", 1800), ("24h", 86400), ("7d", 7 * 86400), ("4w", 28 * 86400), ("1d", 86400)):
            with self.subTest(spec=spec):
                now = int(time.time())
                doc, got = self.ts_of("--since", spec, db=FRESH)
                self.assertIsNone(doc["range"]["until"])
                self.assertLessEqual(abs(doc["range"]["since"] - (now - secs)), 5)
                self.assertTrue(all(t >= doc["range"]["since"] for t in got))
                want = [r["ts"] for r in query(FRESH, "SELECT ts FROM sample WHERE ts >= ? ORDER BY ts",
                                               (doc["range"]["since"],))]
                self.assertEqual(got, want)
        # an age works for --until too: 3 days ago .. 1 day ago
        doc, got = self.ts_of("--since", "3d", "--until", "1d", db=FRESH)
        self.assertLessEqual(abs(doc["range"]["until"] - (int(time.time()) - 86400)), 5)
        self.assertTrue(got and all(doc["range"]["since"] <= t < doc["range"]["until"] for t in got))

    def test_days_equals_since_nd(self):
        a = self.api("samples", "--cols", "ts", "--days", "2", db=FRESH)
        b = self.api("samples", "--cols", "ts", "--since", "2d", db=FRESH)
        self.assertLessEqual(abs(a["range"]["since"] - (int(time.time()) - 2 * 86400)), 5)
        self.assertLessEqual(abs(a["range"]["since"] - b["range"]["since"]), 3)
        self.assertEqual(a["rows"], b["rows"])
        self.assertGreater(len(a["rows"]), 20)

    def test_empty_range_is_an_empty_result(self):
        doc, got = self.ts_of("--since", END + 1000)
        self.assertEqual(got, [])
        self.assertEqual(self.api("series", "--metrics", "mem_used", "--since", END + 1000)["points"], [])
        self.assertEqual(self.api("events", "--since", END + 1000)["events"], [])
        s = self.api("summary", "--since", END + 1000)
        self.assertEqual(s["coverage"]["samples"], 0)
        for k in ("panics", "jetsams", "crashes", "resource_diags", "shutdown_stalls"):
            self.assertIsNone(s["stability"][k], k)     # ruling: null when no daily row is in range
        self.assertIsNone(s["presence"]["present_pct"])
        self.assertIsNone(s["network"]["in_bytes"])

    def test_range_applies_to_every_table_resource(self):
        a, b = local(2026, 10, 20), local(2026, 10, 30)
        for res, table in (("daily", "daily"), ("smart", "smart"), ("notes", "note")):
            with self.subTest(resource=res):
                want = [r["ts"] for r in query(FIX, "SELECT ts FROM %s WHERE ts >= ? AND ts < ? ORDER BY ts" % table,
                                               (a, b))]
                got = [r["ts"] for r in self.api(res, "--since", "2026-10-20", "--until", "2026-10-30")["rows"]]
                self.assertEqual(got, want)
        ev = self.api("events", "--since", a, "--until", b)["events"]
        self.assertTrue(ev)
        for e in ev:
            if e["type"] == "gap":      # ruling: a gap is listed when it overlaps the range
                self.assertTrue(e["start"] < b and e["end"] > a, e)
            else:
                self.assertTrue(a <= e["ts"] < b, "event outside the range: %r" % (e,))


# ----------------------------------------------------------- schema / metrics

class SchemaTest(Base):
    def test_schema_shape(self):
        doc = self.api("schema")
        self.assertEqual(doc["interval_s"], 300)
        self.assertGreaterEqual(set(doc["tables"]), {"sample", "smart", "daily", "note"})
        for table, cols in doc["tables"].items():
            for c in cols:
                with self.subTest(table=table, column=c.get("name")):
                    self.assertGreaterEqual(set(c), {"name", "type", "unit", "kind", "description"})
                    if c["name"] in mf.V3_COLS:       # mA, mV, mAh are not in the v1 unit list
                        self.assertTrue(isinstance(c["unit"], str) and c["unit"])
                    else:
                        self.assertIn(c["unit"], UNITS)
                    self.assertTrue(c["description"])
        names = lambda t: [c["name"] for c in doc["tables"][t]]
        # the contract's columns, in order; the CLI may append more
        self.assertEqual(names("sample")[:len(mf.CONTRACT_COLS)], mf.CONTRACT_COLS)
        self.assertEqual(names("smart"), ["ts", "written_bytes", "read_bytes", "power_on_hours", "power_cycles",
                                          "pct_used", "unsafe_shutdowns", "temp_c"])
        self.assertEqual(names("daily"), ["ts", "boot_ts", "sleeps", "dark_wakes", "user_wakes", "panics", "jetsams",
                                          "crashes", "resource_diags", "shutdown_stalls", "new_reports"])
        self.assertEqual(names("note"), ["ts", "text", "source"])
        unit = {c["name"]: c["unit"] for c in doc["tables"]["sample"]}
        for col, u in (("ts", "unix"), ("boot_ts", "unix"), ("mem_used", "bytes"), ("load1", "load"),
                       ("cpu_idle", "ticks"), ("gpu_util", "percent"), ("batt_pct", "percent"), ("on_ac", "bool"),
                       ("batt_temp_c", "celsius"), ("top_procs", "json"), ("core_ticks", "json"),
                       ("top_cpu", "json"), ("errors", "text"), ("front_app", "text"), ("user_idle_s", "seconds"),
                       ("lid_closed", "bool"), ("sys_power_mw", "mW"), ("adapter_w", "W"), ("net_in", "bytes"),
                       ("pressure", "level"), ("thermal", "level"), ("claude_procs", "count")):
            self.assertEqual(unit[col], u, col)
        self.assertEqual({c["name"]: c["unit"] for c in doc["tables"]["smart"]}["temp_c"], "celsius")
        self.assertEqual({c["name"]: c["unit"] for c in doc["tables"]["daily"]}["new_reports"], "json")
        res = {r["name"]: r for r in doc["resources"]}
        self.assertGreaterEqual(set(res), set(RESOURCES))
        for r in doc["resources"]:
            self.assertGreaterEqual(set(r), {"name", "description", "options"})
            self.assertIsInstance(r["options"], list)

    def test_metric_catalog(self):
        doc = self.api("metrics")
        mets = {m["name"]: m for m in doc["metrics"]}
        self.assertEqual(len(mets), len(doc["metrics"]), "duplicate metric names")
        self.assertGreaterEqual(set(mets), set(ALL_METRICS))
        for m in doc["metrics"]:
            with self.subTest(metric=m["name"]):
                self.assertGreaterEqual(set(m), {"name", "unit", "kind", "default_agg", "source", "description"})
                self.assertIn(m["source"], ("column", "derived"))
                self.assertIn(m["default_agg"], AGGS)
                self.assertIsInstance(m["unit"], str)
                self.assertTrue(m["unit"] and m["description"])
        for n in GAUGES:
            self.assertEqual((mets[n]["kind"], mets[n]["default_agg"], mets[n]["source"]), ("gauge", "avg", "column"), n)
        for n in DERIVED_GAUGES:
            self.assertEqual((mets[n]["kind"], mets[n]["default_agg"], mets[n]["source"]), ("gauge", "avg", "derived"), n)
        for n in RATES:
            self.assertEqual((mets[n]["kind"], mets[n]["default_agg"], mets[n]["source"]), ("rate", "avg", "derived"), n)
        for n in TOTALS:
            self.assertEqual((mets[n]["kind"], mets[n]["default_agg"], mets[n]["source"]), ("total", "sum", "derived"), n)
        for n, u in (("mem_used", "bytes"), ("disk_free", "bytes"), ("swapout_bytes", "bytes"),
                     ("net_in_bytes", "bytes"), ("batt_pct", "percent"), ("batt_health_pct", "percent"),
                     ("mem_used_pct", "percent"), ("cpu_busy_pct", "percent"), ("gpu_util", "percent"),
                     ("power_w", "W"), ("power_now_w", "W"), ("adapter_w", "W"), ("sys_power_mw", "mW"), ("batt_temp_c", "celsius"),
                     ("load1", "load"), ("user_idle_s", "seconds"), ("awake_s", "seconds"),
                     ("present_s", "seconds"), ("on_ac", "bool"), ("lid_closed", "bool"), ("thermal", "level"),
                     ("pressure", "level"), ("claude_procs", "count"), ("nprocs", "count")):
            self.assertEqual(mets[n]["unit"], u, n)

    def test_schema_metrics_equal_api_metrics(self):
        self.assertEqual(self.api("schema")["metrics"], self.api("metrics")["metrics"])

    def test_every_metric_is_servable(self):
        doc = self.api("series", "--metrics", ",".join(ALL_METRICS), "--bucket", "1d", "--since", "2026-11-10")
        self.assertEqual(doc["specs"], ALL_METRICS)
        self.assertGreaterEqual(set(doc["metrics"]), set(ALL_METRICS))
        for p in doc["points"]:
            self.assertGreaterEqual(set(p), {"ts", "n"} | set(ALL_METRICS))


# --------------------------------------------------------------------- status

class StatusTest(Base):
    def test_status_on_old_fixture(self):
        doc = self.api("status")
        self.assertIs(doc["healthy"], False)          # last sample is weeks old
        self.assertEqual(doc["samples"], TRUTH["samples"])
        self.assertEqual(doc["first_ts"], TRUTH["first_ts"])
        self.assertEqual(doc["last_ts"], END)
        self.assertLess(abs(doc["age_s"] - (time.time() - END)), 120)
        self.assertEqual(doc["stale_after_s"], 3 * 300 + 600)
        self.assertEqual(doc["interval_s"], 300)
        self.assertEqual(doc["db_bytes"], os.path.getsize(FIX))
        self.assertEqual(doc["last_error"]["ts"], TRUTH["partial_ts"][-1])
        want = query(FIX, "SELECT errors FROM sample WHERE ts = ?", (TRUTH["partial_ts"][-1],))[0][0]
        self.assertEqual(doc["last_error"]["errors"], want)
        self.assertGreaterEqual(set(doc["last_error"]), {"ts", "errors"})
        ld = doc["launchd"]
        self.assertGreaterEqual(set(ld), {"label", "loaded", "last_exit"})
        self.assertEqual(ld["label"], "com.mackhaymond.mac-vitals")
        self.assertIn(type(ld["loaded"]), (bool, type(None)))
        self.assertIn(type(ld["last_exit"]), (int, type(None)))

    def test_status_healthy_when_fresh(self):
        doc = self.api("status", db=FRESH)
        self.assertIs(doc["healthy"], True)
        self.assertLess(doc["age_s"], 600)

    def test_status_boundary_of_stale(self):
        for age, healthy in ((1400, True), (1700, False)):
            with self.subTest(age=age):
                db = make_db(scratch(), [S(int(time.time()) - age, 1)])
                self.assertIs(self.api("status", db=db)["healthy"], healthy)

    def test_status_just_after_a_wake(self):
        now = int(time.time())
        db = make_db(scratch(), [S(now - 3 * 3600, 1)])
        e = dict(os.environ, TZ=TZNAME, HOME=FAKE_HOME, MAC_VITALS_DB=db)
        for woke_ago, just in ((60, True), (3600, False)):
            with self.subTest(woke_ago=woke_ago):
                e["MAC_VITALS_WAKE_TS"] = str(now - woke_ago)
                p = subprocess.run([PY, BIN, "api", "status"], capture_output=True, text=True, env=e, timeout=60)
                doc = json.loads(p.stdout)
                self.assertIs(doc["healthy"], False)
                self.assertIs(doc["just_woke"], just)
                self.assertEqual(doc["woke_ts"], now - woke_ago)
                text = subprocess.run([PY, BIN, "status"], capture_output=True, text=True, env=e, timeout=60).stdout
                self.assertEqual("first sample since then is not due yet" in text, just, text)
                self.assertEqual("looks dead" in text, not just, text)
        e["MAC_VITALS_WAKE_TS"] = str(now - 4 * 3600)            # woke before the last sample: just stale
        self.assertIs(json.loads(subprocess.run([PY, BIN, "api", "status"], capture_output=True, text=True,
                                                env=e, timeout=60).stdout)["just_woke"], False)

    def test_status_empty_db(self):
        doc = self.api("status", db=make_db(scratch()))
        self.assertIs(doc["healthy"], False)
        self.assertEqual(doc["samples"], 0)
        for k in ("first_ts", "last_ts", "age_s", "last_error"):
            self.assertIsNone(doc[k], k)


# --------------------------------------------------------------------- latest

class LatestTest(Base):
    INTERVAL_METRICS = RATES + [t for t in TOTALS if t not in ("awake_s", "present_s")]

    def test_latest_sample_and_derived(self):
        doc = self.api("latest")
        raw = query(FIX, "SELECT * FROM sample ORDER BY ts DESC LIMIT 2")
        last, prev = raw[0], raw[1]
        s = doc["sample"]
        self.assertGreaterEqual(set(s), set(mf.COLS))
        for k in mf.COLS:
            want = json.loads(last[k]) if k in mf.JSON_COLS and last[k] is not None else last[k]
            self.assertEqual(s[k], want, k)
        self.assertIsInstance(s["top_procs"], dict)
        self.assertIsInstance(s["core_ticks"], list)
        self.assertIsInstance(s["top_cpu"], dict)
        d = doc["derived"]
        self.assertGreaterEqual(set(d), set(DERIVED_GAUGES + RATES + TOTALS))
        v = mf.interval_values(prev, last)
        self.assertTrue(v)
        for k in self.INTERVAL_METRICS:
            self.near(d[k], v[k], msg=k)
        self.near(d["disk_free"], last["disk_total"] - last["disk_used"])
        self.near(d["batt_health_pct"], 100.0 * last["batt_nominal"] / last["batt_design"])
        self.near(d["mem_used_pct"], 100.0 * last["mem_used"] / last["mem_total"])
        self.near(d["power_now_w"], mf.power_now_w(last))
        self.assertEqual(d["present"], 1 if last["user_idle_s"] < 300 else 0)
        self.assertEqual(d["awake_s"], 300)

    def test_latest_without_a_valid_interval(self):
        db = make_db(scratch(), [S(T0, 1, mem_used=GB, disk_total=100, disk_used=40, swapouts=5, io_written=9)])
        doc = self.api("latest", db=db)
        self.assertEqual(doc["sample"]["ts"], T0)
        for k in self.INTERVAL_METRICS:
            self.assertIsNone(doc["derived"][k], k)     # null, not 0
        self.assertEqual(doc["derived"]["disk_free"], 60)
        self.assertIsNone(doc["derived"]["present"])    # idle unknown
        self.assertIsNone(doc["derived"]["batt_health_pct"])

    def test_latest_empty_db(self):
        doc = self.api("latest", db=make_db(scratch()))
        self.assertIsNone(doc["sample"])


# --------------------------------------------------------------------- series

class SeriesShapeTest(Base):
    @classmethod
    def setUpClass(cls):
        cls.db = make_db(scratch("agg.db"), agg_rows())
        cls.rows = agg_rows()

    def test_raw(self):
        doc, pts = self.points("--metrics", "mem_used,load1:max", "--bucket", "raw", db=self.db)
        self.assertIsNone(doc["bucket_s"])
        self.assertEqual(doc["specs"], ["mem_used", "load1:max"])
        self.assertEqual([p["ts"] for p in doc["points"]], [r["ts"] for r in self.rows])
        for r in self.rows:
            p = pts[r["ts"]]
            self.assertGreaterEqual(set(p), {"ts", "n", "mem_used", "load1:max"})
            self.assertEqual(p["n"], 1)
            self.assertEqual(p["mem_used"], r["mem_used"])        # includes the null
            self.near(p["load1:max"], r["load1"])
        m = doc["metrics"]["mem_used"]
        self.assertEqual((m["unit"], m["kind"], m["default_agg"]), ("bytes", "gauge", "avg"))
        self.assertGreaterEqual(set(doc["metrics"]), {"mem_used", "load1"})

    def test_hour_buckets_every_aggregation(self):
        specs = ["mem_used"] + ["mem_used:%s" % a for a in AGGS] + ["load1:sum", "load1"]
        doc, pts = self.points("--metrics", ",".join(specs), "--bucket", "1h", db=self.db)
        self.assertEqual(doc["bucket_s"], 3600)
        self.assertEqual(doc["specs"], specs)
        groups = {}
        for r in self.rows:
            groups.setdefault(r["ts"] - r["ts"] % 3600, []).append(r)
        # 10:00, 11:00 and 15:00 only: the empty 12:00-14:00 buckets are omitted
        self.assertEqual([p["ts"] for p in doc["points"]], sorted(groups))
        self.assertEqual(sorted(groups), [T0, T0 + 3600, T0 + 5 * 3600])
        for ts, rs in groups.items():
            p = pts[ts]
            self.assertGreaterEqual(set(p), {"ts", "n"} | set(specs))
            self.assertEqual(p["n"], 12)
            vals = [r["mem_used"] for r in rs if r["mem_used"] is not None]
            avg = sum(vals) / float(len(vals))
            self.near(p["mem_used"], avg, msg="default agg of a gauge is avg, NULLs skipped")
            self.near(p["mem_used:avg"], avg)
            self.assertEqual(p["mem_used:min"], min(vals))
            self.assertEqual(p["mem_used:max"], max(vals))
            self.assertEqual(p["mem_used:sum"], sum(vals))
            self.assertEqual(p["mem_used:last"], vals[-1])
            # `count` counts values (non-null); `n` counts samples
            self.assertEqual(p["mem_used:count"], len(vals))
            sv = sorted(vals)
            for q in (50, 90, 95, 99):
                pos = q / 100.0 * (len(sv) - 1)
                lo, hi = sv[int(math.floor(pos))], sv[int(math.ceil(pos))]
                self.assertTrue(lo <= p["mem_used:p%d" % q] <= hi, "p%d %r not in [%r,%r]" % (
                    q, p["mem_used:p%d" % q], lo, hi))
            self.near(p["load1:sum"], sum(r["load1"] for r in rs))
            self.near(p["load1"], sum(r["load1"] for r in rs) / 12.0)

    def test_agg_option_is_the_fallback_for_bare_specs(self):
        doc, pts = self.points("--metrics", "mem_used,load1:min,awake_s", "--agg", "max", "--bucket", "1h",
                               db=self.db)
        p = pts[T0 + 3600]
        self.assertGreaterEqual(set(p), {"ts", "n", "mem_used", "load1:min", "awake_s"})
        self.assertEqual(p["mem_used"], 24 * GB)       # --agg max
        self.near(p["load1:min"], 6.0)                 # per-spec wins
        self.assertEqual(p["awake_s"], 300)            # --agg max over 300-per-sample
        doc, pts = self.points("--metrics", "awake_s,present_s", "--bucket", "1h", db=self.db)
        self.assertEqual(pts[T0 + 3600]["awake_s"], 3600)    # totals default to sum
        self.assertEqual(pts[T0 + 3600]["present_s"], 1800)

    def test_custom_bucket_sizes(self):
        for spec, secs in (("5m", 300), ("10m", 600), ("15m", 900), ("2h", 7200), ("6h", 21600), ("1d", 86400)):
            with self.subTest(bucket=spec):
                doc, pts = self.points("--metrics", "load1:count", "--bucket", spec, db=self.db)
                self.assertEqual(doc["bucket_s"], secs)
                self.assertEqual(sum(p["n"] for p in doc["points"]), len(self.rows))
                self.assertEqual(sum(p["load1:count"] for p in doc["points"]), len(self.rows))
                ts = [p["ts"] for p in doc["points"]]
                self.assertEqual(ts, sorted(set(ts)))

    def test_six_hour_buckets_align_to_local_time(self):
        doc, pts = self.points("--metrics", "load1", "--bucket", "6h", db=self.db)
        midnight = local(2026, 11, 10)
        # 10:00-11:55 is in the 06:00 bucket, 15:00-15:55 in the 12:00 one (UTC alignment would merge them)
        self.assertEqual([(p["ts"], p["n"]) for p in doc["points"]],
                         [(midnight + 6 * 3600, 24), (midnight + 12 * 3600, 12)])

    def test_ten_minute_bucket_alignment(self):
        doc, pts = self.points("--metrics", "load1:last", "--bucket", "10m", "--until", T0 + 1200, db=self.db)
        self.assertEqual([(p["ts"], p["n"]) for p in doc["points"]], [(T0, 2), (T0 + 600, 2)])
        self.near(pts[T0]["load1:last"], 0.5)

    def test_auto_bucket(self):
        allowed = (300, 900, 3600, 21600, 86400)
        doc = self.api("series", "--metrics", "mem_used")              # default bucket is auto
        self.assertIn(doc["bucket_s"], allowed)
        self.assertLessEqual(len(doc["points"]), 300)
        self.assertGreater(len(doc["points"]), 20)
        self.assertEqual(sum(p["n"] for p in doc["points"]), TRUTH["samples"])
        explicit = self.api("series", "--metrics", "mem_used", "--bucket", "auto")
        self.assertEqual(explicit["bucket_s"], doc["bucket_s"])
        self.assertEqual(explicit["points"], doc["points"])
        for days in ("1", "3"):
            d = self.api("series", "--metrics", "mem_used", "--days", days, db=FRESH)
            self.assertIn(d["bucket_s"], allowed)
            self.assertLessEqual(len(d["points"]), 300)
            self.assertTrue(d["points"])
        small = self.api("series", "--metrics", "mem_used", db=self.db)
        self.assertIn(small["bucket_s"], allowed)
        self.assertEqual(sum(p["n"] for p in small["points"]), len(self.rows))

    def test_duplicate_metric_with_two_aggs_and_meta(self):
        doc = self.api("series", "--metrics", "swapout_bytes,swapout_bytes:max,cpu_busy_cores:p95", "--bucket", "1d",
                       "--since", "2026-11-12")
        self.assertEqual(doc["specs"], ["swapout_bytes", "swapout_bytes:max", "cpu_busy_cores:p95"])
        self.assertGreaterEqual(set(doc["metrics"]), {"swapout_bytes", "cpu_busy_cores"})
        m = doc["metrics"]["swapout_bytes"]
        self.assertEqual((m["unit"], m["kind"], m["default_agg"]), ("bytes", "total", "sum"))
        self.assertEqual(doc["metrics"]["cpu_busy_cores"]["kind"], "rate")
        self.assertEqual(doc["metrics"]["cpu_busy_cores"]["default_agg"], "avg")


class AutoLadderTest(Base):
    """`--bucket auto` picks from 5m/15m/1h/6h/1d/7d/30d so that there are never more than 300 points."""

    LADDER = (300, 900, 3600, 21600, 86400, 7 * 86400, 30 * 86400)

    def sparse(self, days, per_day=1):
        start = local(2020, 1, 1, 12)
        rows = [S(start + d * 86400 + k * 3600, 1, load1=1.0) for d in range(days) for k in range(per_day)]
        return make_db(scratch("long-%d.db" % days), rows), len(rows)

    def test_long_spans(self):
        # one sample a day: every rung up to 1d gives one point per sample, so 1500 days needs 7d
        # and 6000 days needs 30d; 250 days fits at any rung (which one is not pinned)
        for days, want in ((250, None), (1500, 7 * 86400), (6000, 30 * 86400)):
            with self.subTest(days=days):
                db, n = self.sparse(days)
                for args in ([], ["--bucket", "auto"]):
                    doc = self.api("series", "--metrics", "load1:count", *args, db=db)
                    self.assertIn(doc["bucket_s"], self.LADDER)
                    self.assertLessEqual(len(doc["points"]), 300)
                    if want:
                        self.assertEqual(doc["bucket_s"], want)      # the finest rung that fits
                    self.assertEqual(sum(p["n"] for p in doc["points"]), n)
                    ts = [p["ts"] for p in doc["points"]]
                    self.assertEqual(ts, sorted(set(ts)))
                    self.assertLessEqual(ts[0], local(2020, 1, 1, 12))
                # the range narrows the choice again
                doc = self.api("series", "--metrics", "load1", "--since", "2020-01-01", "--until", "2020-03-01",
                               db=db)
                self.assertLessEqual(doc["bucket_s"], 86400)
                self.assertEqual(sum(p["n"] for p in doc["points"]), 60)

    def test_explicit_week_and_month_buckets(self):
        db, n = self.sparse(400)
        for spec, secs in (("7d", 7 * 86400), ("30d", 30 * 86400)):
            with self.subTest(bucket=spec):
                doc = self.api("series", "--metrics", "load1", "--bucket", spec, db=db)
                self.assertEqual(doc["bucket_s"], secs)
                self.assertEqual(sum(p["n"] for p in doc["points"]), n)
                self.assertLessEqual(len(doc["points"]), 400 * 86400 // secs + 2)

    def test_main_fixture_still_at_most_300(self):
        doc = self.api("series", "--metrics", "mem_used")
        self.assertIn(doc["bucket_s"], self.LADDER)
        self.assertLessEqual(len(doc["points"]), 300)


def wall_bucket_start(ts, hours):
    """Start of the `hours`-wide local wall-clock bucket holding ts, found by walking the local
    day hour by hour (so it never borrows the sample's own UTC offset)."""
    lt = time.localtime(ts)
    want = lt.tm_hour - lt.tm_hour % hours
    midnight = int(time.mktime((lt.tm_year, lt.tm_mon, lt.tm_mday, 0, 0, 0, 0, 0, -1)))
    for j in range(27):                       # a local day has 23, 24 or 25 hours
        c = time.localtime(midnight + j * 3600)
        if (c.tm_year, c.tm_mon, c.tm_mday) == (lt.tm_year, lt.tm_mon, lt.tm_mday) and c.tm_hour >= want:
            return midnight + j * 3600
    raise AssertionError("no bucket start for %d" % ts)


class DstBucketTest(Base):
    """Sub-day buckets around the 2026-11-01 (25 h) and 2027-03-14 (23 h) days in Los Angeles."""

    @classmethod
    def setUpClass(cls):
        cls.spans = {"fall-back": (local(2026, 10, 31), local(2026, 11, 3)),
                     "spring-forward": (local(2027, 3, 13), local(2027, 3, 16))}
        rows = []
        for a, b in cls.spans.values():
            rows += [S(t, 1, load1=1.0) for t in range(a + 120, b, 300)]
        cls.rows = rows
        cls.db = make_db(scratch("dst.db"), rows)

    def test_the_two_days_are_25_and_23_hours(self):
        self.assertEqual(local(2026, 11, 2) - local(2026, 11, 1), 25 * 3600)
        self.assertEqual(local(2027, 3, 15) - local(2027, 3, 14), 23 * 3600)

    def test_sub_day_buckets_follow_the_wall_clock(self):
        for label, (a, b) in self.spans.items():
            for hours in (2, 6, 12):
                with self.subTest(change=label, bucket="%dh" % hours):
                    doc = self.api("series", "--metrics", "load1:count", "--bucket", "%dh" % hours,
                                   "--since", a, "--until", b, db=self.db)
                    self.assertEqual(doc["bucket_s"], hours * 3600)
                    want = {}
                    for r in self.rows:
                        if a <= r["ts"] < b:
                            s = wall_bucket_start(r["ts"], hours)
                            self.assertLessEqual(s, r["ts"])
                            want[s] = want.get(s, 0) + 1
                    got = [(p["ts"], p["n"]) for p in doc["points"]]
                    ts = [t for t, _ in got]
                    self.assertTrue(all(x < y for x, y in zip(ts, ts[1:])), "points not strictly ascending")
                    self.assertEqual(sum(n for _, n in got), sum(want.values()))
                    for t in ts:      # starts on a local wall-clock multiple (03:00 stands in for the missing 02:00)
                        lt = time.localtime(t)
                        self.assertEqual((lt.tm_min, lt.tm_sec), (0, 0), time.strftime("%F %T %Z", lt))
                        if not (label == "spring-forward" and hours == 2 and (lt.tm_mday, lt.tm_hour) == (14, 3)):
                            self.assertEqual(lt.tm_hour % hours, 0, time.strftime("%F %T %Z", lt))
                    # every bucket's ts is <= every sample in it: n samples lie in [ts, next ts)
                    edges = ts + [b]
                    for (t, n), nxt in zip(got, edges[1:]):
                        inside = sum(1 for r in self.rows if t <= r["ts"] < nxt and a <= r["ts"] < b)
                        self.assertEqual(n, inside, "bucket %s holds samples outside [ts, next ts)" %
                                         time.strftime("%F %T %Z", time.localtime(t)))
                    self.assertEqual(got, sorted(want.items()))


class OddBucketTest(Base):
    """Sub-day sizes that do not divide a day: right across the 23-hour day, or refused."""

    def test_across_spring_forward(self):
        a, b = local(2027, 3, 13), local(2027, 3, 16)
        rows = [S(t, 1, load1=1.0) for t in range(a + 120, b, 300)]
        db = make_db(scratch("odd.db"), rows)
        for spec, secs in (("5h", 18000), ("7h", 25200), ("9h", 32400), ("90m", 5400), ("45m", 2700),
                           ("35m", 2100)):
            with self.subTest(bucket=spec):
                doc = self.api("series", "--metrics", "load1:count", "--bucket", spec, db=db, rc=(0, 2))
                if "error" in doc:
                    self.assertEqual(doc["error"]["code"], "bad_argument")
                    continue
                self.assertEqual(doc["bucket_s"], secs)
                ts = [p["ts"] for p in doc["points"]]
                self.assertTrue(all(x < y for x, y in zip(ts, ts[1:])), "points not strictly ascending")
                self.assertEqual(sum(p["n"] for p in doc["points"]), len(rows))
                self.assertLessEqual(ts[0], rows[0]["ts"])
                for p, nxt in zip(doc["points"], ts[1:] + [b]):
                    inside = sum(1 for r in rows if p["ts"] <= r["ts"] < nxt)
                    self.assertEqual(p["n"], inside, "bucket at %s holds samples outside [ts, next ts)" %
                                     time.strftime("%F %T %Z", time.localtime(p["ts"])))
                    self.assertLessEqual(nxt - p["ts"], secs + 3600)      # no bucket longer than its size (+DST)


class SeriesFixtureTest(Base):
    def test_daily_buckets_are_local_calendar_days_across_dst(self):
        specs = "awake_s,swapout_bytes,net_in_bytes,io_written_bytes,energy_wh,present_s,mem_used:max"
        doc, pts = self.points("--metrics", specs, "--bucket", "1d")
        self.assertEqual(doc["bucket_s"], 86400)
        rows = query(FIX, "SELECT ts, mem_used FROM sample ORDER BY ts")
        want_n, want_max, want_awake = {}, {}, {}
        w = weights(FIX)
        for r in rows:
            day = local_midnight(r["ts"])
            want_n[day] = want_n.get(day, 0) + 1
            want_awake[day] = want_awake.get(day, 0) + w[r["ts"]]
            if r["mem_used"] is not None:
                want_max[day] = max(want_max.get(day, 0), r["mem_used"])
        self.assertEqual([p["ts"] for p in doc["points"]], sorted(want_n))   # off days are simply absent
        for p in doc["points"]:
            lt = time.localtime(p["ts"])
            self.assertEqual((lt.tm_hour, lt.tm_min, lt.tm_sec), (0, 0, 0))
            self.assertEqual(p["n"], want_n[p["ts"]])
            self.assertEqual(p["awake_s"], want_awake[p["ts"]])
            self.assertEqual(p["mem_used:max"], want_max[p["ts"]])
        nov1, nov2 = local(2026, 11, 1), local(2026, 11, 2)
        self.assertEqual(nov2 - nov1, 25 * 3600)     # the day the clocks go back
        self.assertIn(nov1, pts)
        self.assertIn(nov2, pts)
        # interval totals land on the later sample's ts, so the daily sums add up to the all-time totals
        tot = TRUTH["totals"]
        add = lambda k: sum(p[k] for p in doc["points"] if p[k] is not None)
        self.assertEqual(add("swapout_bytes"), tot["swapout_bytes"])
        self.assertEqual(add("net_in_bytes"), tot["net_in_bytes"])
        self.assertEqual(add("io_written_bytes"), tot["io_written_bytes"])
        self.assertEqual(add("present_s"), TRUTH["present_s"])
        self.near(add("energy_wh"), tot["energy_wh"], rel=1e-6)   # see test_energy_uses_interval_duration

    def test_gap_and_boot_rules_change_the_totals(self):
        # guard: in this fixture ignoring the rules really gives different numbers
        naive = TRUTH["naive_totals_ignoring_gap_and_boot_rules"]
        self.assertGreater(naive["net_in_bytes"], TRUTH["totals"]["net_in_bytes"] * 1.02)
        self.assertGreater(naive["io_written_bytes"], TRUTH["totals"]["io_written_bytes"] * 1.02)
        doc = self.api("series", "--metrics", "net_in_bytes,io_written_bytes", "--bucket", "raw")
        self.assertEqual(sum(p["net_in_bytes"] or 0 for p in doc["points"]), TRUTH["totals"]["net_in_bytes"])
        self.assertEqual(sum(p["io_written_bytes"] or 0 for p in doc["points"]), TRUTH["totals"]["io_written_bytes"])

    def test_raw_interval_metrics_match_reference_everywhere(self):
        specs = RATES + ["swapout_bytes", "swapin_bytes", "io_read_bytes", "io_written_bytes", "net_in_bytes",
                         "net_out_bytes", "energy_wh"]
        doc, pts = self.points("--metrics", ",".join(specs), "--bucket", "raw")
        ref = intervals(FIX)
        self.assertEqual(len(doc["points"]), TRUTH["samples"])
        self.assertEqual(len(ref), TRUTH["intervals"])
        bad = []
        for p in doc["points"]:
            v = ref.get(p["ts"], {})
            for k in specs:
                want, got = v.get(k), p[k]
                if (want is None) != (got is None) or (want is not None and not math.isclose(
                        got, want, rel_tol=1e-6, abs_tol=1e-6)):
                    bad.append((p["ts"], k, got, want))
        self.assertEqual(bad[:8], [], "%d mismatching (ts, metric, got, expected)" % len(bad))

    def test_tick_wrap_inside_a_boot(self):
        wraps = TRUTH["tick_wraps"]
        self.assertGreaterEqual(len(wraps["aggregate_ts"]), 2)
        self.assertGreaterEqual(len(wraps["core"]), 2)
        ref = intervals(FIX)
        doc, pts = self.points("--metrics", "cpu_busy_cores,p_busy_cores,e_busy_cores,cpu_busy_pct", "--bucket",
                               "raw")
        for ts in wraps["aggregate_ts"]:
            self.near(pts[ts]["cpu_busy_cores"], ref[ts]["cpu_busy_cores"], msg="aggregate wrap at %d" % ts)
        for ts, core in wraps["core"]:
            self.near(pts[ts]["p_busy_cores"], ref[ts]["p_busy_cores"], msg="core %d wrap at %d" % (core, ts))
            self.near(pts[ts]["e_busy_cores"], ref[ts]["e_busy_cores"], msg="core %d wrap at %d" % (core, ts))
        for p in doc["points"]:
            if p["cpu_busy_cores"] is not None:
                self.assertTrue(-1e-9 <= p["cpu_busy_cores"] <= 14 + 1e-9, p)
                self.assertTrue(-1e-9 <= p["cpu_busy_pct"] <= 100 + 1e-9, p)
            if p["p_busy_cores"] is not None:
                self.assertTrue(-1e-9 <= p["p_busy_cores"] <= 10 + 1e-9, p)
                self.assertTrue(-1e-9 <= p["e_busy_cores"] <= 4 + 1e-9, p)

    def test_gauges_and_derived_gauges_raw(self):
        a, b = local(2026, 11, 12), local(2026, 11, 13)
        specs = GAUGES + DERIVED_GAUGES + ["awake_s", "present_s"]
        doc, pts = self.points("--metrics", ",".join(specs), "--bucket", "raw", "--since", a, "--until", b)
        rows = query(FIX, "SELECT * FROM sample WHERE ts >= ? AND ts < ? ORDER BY ts", (a, b))
        w = weights(FIX)
        self.assertGreater(len(rows), 100)
        self.assertEqual([p["ts"] for p in doc["points"]], [r["ts"] for r in rows])
        for r in rows:
            p = pts[r["ts"]]
            for g in GAUGES:
                if r[g] is None:
                    self.assertIsNone(p[g], g)
                else:
                    self.near(p[g], r[g], msg=g)
            self.near(p["disk_free"], r["disk_total"] - r["disk_used"])
            self.near(p["mem_used_pct"], 100.0 * r["mem_used"] / r["mem_total"])
            self.near(p["batt_health_pct"], 100.0 * r["batt_nominal"] / r["batt_design"])
            self.assertEqual(p["present"], 1 if r["user_idle_s"] < 300 else 0)
            self.assertEqual(p["present_s"], w[r["ts"]] if r["user_idle_s"] < 300 else 0)
            self.assertEqual(p["awake_s"], w[r["ts"]])
            self.near(p["power_now_w"], mf.power_now_w(r), msg="power_now_w")

    def test_partial_samples_give_nulls_not_zeros(self):
        errs = {r["ts"]: r for r in query(FIX, "SELECT * FROM sample WHERE errors IS NOT NULL")}
        specs = ["mem_used", "gpu_util", "batt_pct", "on_ac", "swap_used", "user_idle_s", "present", "mem_used_pct",
                 "batt_health_pct", "sys_power_mw", "claude_procs"]
        doc, pts = self.points("--metrics", ",".join(specs), "--bucket", "raw")
        checked = 0
        for ts, r in errs.items():
            for k in ("mem_used", "gpu_util", "batt_pct", "on_ac", "swap_used", "user_idle_s", "sys_power_mw",
                      "claude_procs"):
                if r[k] is None:
                    self.assertIsNone(pts[ts][k], "%s at partial sample %d" % (k, ts))
                    checked += 1
            if r["mem_used"] is None:
                self.assertIsNone(pts[ts]["mem_used_pct"])
            if r["user_idle_s"] is None:
                self.assertIsNone(pts[ts]["present"])
            if r["batt_nominal"] is None:
                self.assertIsNone(pts[ts]["batt_health_pct"])
        self.assertGreaterEqual(checked, 8)

    def test_rows_with_only_the_old_power_columns_have_null_power(self):
        a = query(FIX, "SELECT min(ts) FROM sample WHERE n_ecores IS NOT NULL")[0][0]
        b = query(FIX, "SELECT min(ts) FROM sample WHERE batt_mv IS NOT NULL")[0][0]
        rows = query(FIX, "SELECT * FROM sample WHERE ts >= ? AND ts < ?", (a, b))
        self.assertGreater(len(rows), 1000)
        self.assertGreater(sum(1 for r in rows if r["power_acc"] is not None and r["sys_power_mw"]), 1000)
        doc = self.api("series", "--metrics", "power_w,energy_wh,power_now_w,p_busy_cores,net_in_bytes",
                       "--bucket", "raw", "--since", a, "--until", b)
        self.assertEqual(len(doc["points"]), len(rows))
        for p in doc["points"]:
            for k in ("power_w", "energy_wh", "power_now_w"):
                self.assertIsNone(p[k], k)
        self.assertGreater(sum(1 for p in doc["points"] if p["p_busy_cores"] is not None), 1000)
        s = self.api("summary", "--since", a, "--until", b)
        self.null_dist(s["power"]["watts"])
        self.assertIsNone(s["power"]["energy_wh"])

    def test_v1_rows_have_null_v2_metrics(self):
        until = query(FIX, "SELECT min(ts) FROM sample WHERE n_ecores IS NOT NULL")[0][0]
        doc = self.api("series", "--metrics", "p_busy_cores,e_busy_cores,power_w,net_in_bytes,energy_wh,present,"
                       "user_idle_s,gpu_mem_inuse,cpu_busy_cores,swapout_bytes,mem_used", "--bucket", "raw",
                       "--until", until)
        self.assertEqual(len(doc["points"]), TRUTH["v1_samples"])
        have_cpu = 0
        for p in doc["points"]:
            for k in ("p_busy_cores", "e_busy_cores", "power_w", "net_in_bytes", "energy_wh", "present",
                      "user_idle_s", "gpu_mem_inuse"):
                self.assertIsNone(p[k], k)
            self.assertIsNotNone(p["mem_used"])
            have_cpu += p["cpu_busy_cores"] is not None
        self.assertGreater(have_cpu, TRUTH["v1_samples"] * 0.9)    # aggregate ticks are v1 columns
        day = self.api("series", "--metrics", "power_w,net_in_bytes,p_busy_cores:max", "--bucket", "1d",
                       "--until", until)
        for p in day["points"]:
            self.assertIsNone(p["power_w"])
            self.assertIsNone(p["p_busy_cores:max"])


class CountersTest(Base):
    """The seven hand-built samples of counter_rows()."""

    @classmethod
    def setUpClass(cls):
        cls.db = make_db(scratch("counters.db"), counter_rows())
        cls.ts = [T0, T0 + 300, T0 + 600, T0 + 900, T0 + 2100, T0 + 2700, T0 + 3600]

    def col(self, metric, **kw):
        doc, pts = self.points("--metrics", metric, "--bucket", "raw", db=self.db, **kw)
        self.assertEqual([p["ts"] for p in doc["points"]], self.ts)
        return [pts[t][metric] for t in self.ts]

    def expect(self, metric, want):
        got = self.col(metric)
        for t, g, w in zip(self.ts, got, want):
            if w is None:
                self.assertIsNone(g, "%s at T0+%d should be null, got %r" % (metric, t - T0, g))
            else:
                self.near(g, w, msg="%s at T0+%d" % (metric, t - T0))

    def test_swapout_bytes(self):
        # first sample: no predecessor; +10 pages; boot reset; negative delta -> 0; gap; +10 pages; +1 page
        self.expect("swapout_bytes", [None, 10 * PAGE, None, 0, None, 10 * PAGE, PAGE])

    def test_swapin_bytes(self):
        self.expect("swapin_bytes", [None, 3 * PAGE, None, 0, None, 3 * PAGE, 0])

    def test_io_bytes(self):
        self.expect("io_written_bytes", [None, 1000, None, 500, None, 300, 1])
        self.expect("io_read_bytes", [None, 500, None, None, None, 250, 0])     # NULL operand -> null

    def test_net_bytes(self):
        self.expect("net_in_bytes", [None, 300, None, None, None, 500, 1])
        self.expect("net_out_bytes", [None, 200, None, 20, None, 100, 1])

    def test_cpu_tick_wrap_and_missing(self):
        # idle counter wraps past 2**32 between the first two samples: 42000 busy of 420000 ticks on 14 cores
        self.expect("cpu_busy_cores", [None, 1.4, None, None, None, 1.4, 0.0])
        self.expect("cpu_busy_pct", [None, 10.0, None, None, None, 10.0, 0.0])

    def test_core_ticks_split_e_and_p(self):
        # cores 0..3 are E (each 50 % busy, core 0's user counter wraps); P-cores 4,5 flat out; core 6 idle wraps
        self.expect("e_busy_cores", [None, 2.0, None, None, None, None, None])
        self.expect("p_busy_cores", [None, 2.0, None, None, None, None, None])

    def test_power(self):
        # 20 W in minus the endpoints' mean V x I of 9.5 W; null without a battery voltage; 18 W off the
        # battery (input counted as 0 although the accumulator moved); 40 W in minus 26 W of charging
        self.expect("power_w", [None, 10.5, None, None, None, 18.0, 14.0])

    def ac_pair(self, ma, d_acc=300000, d_n=30, **second):
        """Two samples on AC 300 s apart: `d_acc` mW-readings over `d_n` readings in, `ma` mA at 12 V into the pack."""
        b = dict(on_ac=1, power_in_acc=d_acc, power_in_acc_n=d_n, batt_raw_mah=4000, batt_mv=12000, batt_ma=ma)
        b.update(second)
        db = make_db(scratch(), [
            S(T0, 1, on_ac=1, power_in_acc=0, power_in_acc_n=0, batt_raw_mah=4000, batt_mv=12000, batt_ma=ma),
            S(T0 + 300, 1, **b)])
        doc, pts = self.points("--metrics", "power_w,energy_wh", "--bucket", "raw", db=db)
        return pts[T0 + 300]["power_w"], pts[T0 + 300]["energy_wh"], db

    def test_both_on_ac_uses_endpoint_volts_times_amps(self):
        # 10 W in, 0.5 A at 12 V into the pack at both ends -> 4 W; a wild batt_raw_mah jump changes nothing
        w, wh, _ = self.ac_pair(500, batt_raw_mah=4900)
        self.near(w, 4.0)
        self.near(wh, 4.0 * 300 / 3600)
        # endpoints differ: 0.5 A at 12 V and 1 A at 13 V -> mean 9.5 W into the pack, 10 W in -> 0.5 W
        db = make_db(scratch(), [
            S(T0, 1, on_ac=1, power_in_acc=0, power_in_acc_n=0, batt_raw_mah=4000, batt_mv=12000, batt_ma=500),
            S(T0 + 300, 1, on_ac=1, power_in_acc=300000, power_in_acc_n=30, batt_raw_mah=4000, batt_mv=13000,
              batt_ma=1000)])
        doc, pts = self.points("--metrics", "power_w", "--bucket", "raw", db=db)
        self.near(pts[T0 + 300]["power_w"], 0.5)

    def test_negative_within_one_watt_reads_zero(self):
        # 10 W in, 0.85 A x 12 V = 10.2 W into the pack: -0.2 W is gauge noise
        w, wh, db = self.ac_pair(850)
        self.assertEqual(w, 0)
        self.assertEqual(wh, 0)
        self.assertEqual(self.api("summary", db=db)["power"]["energy_wh"], 0)
        # the same on the battery side of the rule: unplugged at the end, 71 mAh in at 12 V = 10.22 W
        db = make_db(scratch(), [
            S(T0, 1, on_ac=1, power_in_acc=0, power_in_acc_n=0, batt_raw_mah=4000, batt_mv=12000, batt_ma=0),
            S(T0 + 300, 1, on_ac=0, power_in_acc=300000, power_in_acc_n=30, batt_raw_mah=4071, batt_mv=12000,
              batt_ma=0)])
        doc, pts = self.points("--metrics", "power_w", "--bucket", "raw", db=db)
        self.assertEqual(pts[T0 + 300]["power_w"], 0)

    def test_negative_beyond_one_watt_is_null(self):
        # 10 W in, 1 A x 12 V = 12 W into the pack: -2 W is a bad reading, not a zero
        w, wh, db = self.ac_pair(1000)
        self.assertIsNone(w)
        self.assertIsNone(wh)
        s = self.api("summary", db=db)["power"]
        self.null_dist(s["watts"])
        self.assertIsNone(s["energy_wh"])
        # charge-counter side: 90 mAh in at 12 V in 5 minutes = 12.96 W against 10 W in
        db = make_db(scratch(), [
            S(T0, 1, on_ac=0, power_in_acc=0, power_in_acc_n=0, batt_raw_mah=4000, batt_mv=12000, batt_ma=0),
            S(T0 + 300, 1, on_ac=1, power_in_acc=300000, power_in_acc_n=30, batt_raw_mah=4090, batt_mv=12000,
              batt_ma=0)])
        doc, pts = self.points("--metrics", "power_w", "--bucket", "raw", db=db)
        self.assertIsNone(pts[T0 + 300]["power_w"])

    def test_input_accumulator_that_did_not_advance_on_ac_is_null(self):
        w, wh, _ = self.ac_pair(100, d_acc=0, d_n=0)
        self.assertIsNone(w)
        self.assertIsNone(wh)
        w, _, _ = self.ac_pair(100, d_acc=300000, d_n=0)
        self.assertIsNone(w)

    def test_unused_accumulators_do_not_matter(self):
        # same interval with and without batt_power_acc / batt_dis_acc: identical answer
        a, _, _ = self.ac_pair(500)
        db = make_db(scratch(), [
            S(T0, 1, on_ac=1, power_in_acc=0, power_in_acc_n=0, batt_raw_mah=4000, batt_mv=12000, batt_ma=500,
              batt_power_acc=0, batt_power_acc_n=0, batt_dis_acc=0, batt_dis_acc_n=0, sys_power_mw=99000,
              power_acc=0, power_acc_n=0),
            S(T0 + 300, 1, on_ac=1, power_in_acc=300000, power_in_acc_n=30, batt_raw_mah=4000, batt_mv=12000,
              batt_ma=500, batt_power_acc=900000, batt_power_acc_n=30, batt_dis_acc=1500000, batt_dis_acc_n=30,
              sys_power_mw=99000, power_acc=2970000, power_acc_n=30)])
        doc, pts = self.points("--metrics", "power_w", "--bucket", "raw", db=db)
        self.near(pts[T0 + 300]["power_w"], a)
        self.near(a, 4.0)

    def test_power_now(self):
        # (50000 - 12000 x 500 / 1000) / 1000; (20000 - 13000) / 1000; 0 mA; no voltage; on battery the
        # input counts as 0 whether power_in_mw is stale (7777) or NULL: 16.5 and 13.0; charging
        self.expect("power_now_w", [44.0, 7.0, 9.0, None, 16.5, 13.0, 14.0])

    def test_power_now_null_inputs(self):
        db = make_db(scratch(), [
            S(T0, 1, on_ac=0, power_in_mw=None, batt_mv=12000, batt_ma=-2000),      # on battery: input is 0
            S(T0 + 300, 1, on_ac=1, power_in_mw=None, batt_mv=12000, batt_ma=500),  # on AC the input is needed
            S(T0 + 600, 1, on_ac=None, power_in_mw=30000, batt_mv=12000, batt_ma=500),
            S(T0 + 900, 1, on_ac=0, power_in_mw=30000, batt_mv=12000, batt_ma=None)])
        doc, pts = self.points("--metrics", "power_now_w", "--bucket", "raw", db=db)
        self.near(pts[T0]["power_now_w"], 24.0)
        for t in (T0 + 300, T0 + 600, T0 + 900):
            self.assertIsNone(pts[t]["power_now_w"])

    def test_old_power_columns_alone_give_null(self):
        db = make_db(scratch(), [
            S(T0, 1, on_ac=1, sys_power_mw=30000, power_acc=1000000, power_acc_n=100),
            S(T0 + 300, 1, on_ac=1, sys_power_mw=31000, power_acc=1900000, power_acc_n=130)])
        doc, pts = self.points("--metrics", "power_w,energy_wh,power_now_w", "--bucket", "raw", db=db)
        for t in (T0, T0 + 300):
            for k in ("power_w", "energy_wh", "power_now_w"):
                self.assertIsNone(pts[t][k], k)
        s = self.api("summary", db=db)["power"]
        self.null_dist(s["watts"])
        self.assertIsNone(s["energy_wh"])

    def test_energy_uses_interval_duration(self):
        # AMBIGUOUS-ish: "energy_wh (power_w x interval hours)"; asserted reading: the interval's own length
        # (18 W over the 600 s interval = 3 Wh, 14 W over 900 s = 3.5 Wh).
        self.expect("energy_wh", [None, 10.5 * 300 / 3600, None, None, None, 3.0, 3.5])

    def test_swapout_rate_per_hour(self):
        self.expect("swapout_bytes_per_h", [None, 10 * PAGE * 12, None, 0, None, 10 * PAGE * 6, PAGE * 4])

    def test_presence_and_awake(self):
        self.expect("awake_s", [300] * 7)
        self.assertEqual(self.col("present"), [1, 1, 0, None, 0, 1, 1])     # idle < 300 s; 300.0 is away
        got = self.col("present_s")
        self.assertEqual([got[i] for i in (0, 1, 2, 4, 5, 6)], [300, 300, 0, 0, 300, 300])

    def test_bucket_sums(self):
        doc, pts = self.points("--metrics", "swapout_bytes,io_written_bytes,net_in_bytes,awake_s,power_w,"
                               "cpu_busy_cores:max,swapout_bytes:count", "--bucket", "1d", db=self.db)
        self.assertEqual(len(doc["points"]), 1)
        p = doc["points"][0]
        self.assertEqual(p["ts"], local(2026, 11, 10))
        self.assertEqual(p["n"], 7)
        self.assertEqual(p["swapout_bytes"], 21 * PAGE)
        self.assertEqual(p["io_written_bytes"], 1801)
        self.assertEqual(p["net_in_bytes"], 801)
        self.assertEqual(p["awake_s"], 2100)
        self.near(p["power_w"], (10.5 + 18.0 + 14.0) / 3)
        self.near(p["cpu_busy_cores:max"], 1.4)
        self.assertEqual(p["swapout_bytes:count"], 4)

    def test_interval_belongs_to_later_sample_even_at_range_start(self):
        # the sample at T0+300 is in range; its predecessor (T0) is not, but the interval is still its own
        doc, pts = self.points("--metrics", "swapout_bytes,power_w", "--bucket", "raw", "--since", T0 + 300,
                               "--until", T0 + 600, db=self.db)
        self.assertEqual([p["ts"] for p in doc["points"]], [T0 + 300])
        self.assertEqual(pts[T0 + 300]["swapout_bytes"], 10 * PAGE)
        self.near(pts[T0 + 300]["power_w"], 10.5)

    def test_summary_totals(self):
        s = self.api("summary", db=self.db)
        self.assertEqual(s["coverage"]["samples"], 7)
        self.assertEqual(s["coverage"]["awake_s"], 2100)
        self.assertEqual(s["coverage"]["boots"], 2)
        self.assertEqual(s["coverage"]["first_ts"], T0)
        self.assertEqual(s["coverage"]["last_ts"], T0 + 3600)
        self.assertEqual(s["memory"]["swapout_bytes"], 21 * PAGE)
        self.assertEqual(s["storage"]["written_bytes"], 1801)
        self.assertEqual(s["storage"]["read_bytes"], 750)
        self.assertEqual((s["network"]["in_bytes"], s["network"]["out_bytes"]), (801, 321))
        self.near(s["power"]["energy_wh"], 10.5 * 300 / 3600 + 3.0 + 3.5)
        self.near(s["power"]["watts"]["avg"], (10.5 + 18.0 + 14.0) / 3)
        self.near(s["power"]["watts"]["max"], 18.0)
        self.near(s["power"]["watts_on_battery_avg"], 18.0)     # by the later sample's on_ac
        self.near(s["power"]["watts_on_ac_avg"], (10.5 + 14.0) / 2)
        self.near(s["cpu"]["busy_cores"]["max"], 1.4)
        self.near(s["cpu"]["busy_cores"]["avg"], (1.4 + 1.4 + 0.0) / 3)
        self.near(s["cpu"]["p_busy_cores"]["avg"], 2.0)
        self.near(s["cpu"]["e_busy_cores"]["max"], 2.0)
        self.assertEqual(s["presence"]["present_s"], 1200)
        self.assertEqual(s["presence"]["known_s"], 1800)            # idle is NULL in one of the seven
        self.near(s["presence"]["present_known_pct"], 100.0 * 1200 / 1800)
        self.near(s["presence"]["present_pct"], 100.0 * 1200 / 2100)
        self.assertIsNone(s["coverage"]["awake_h_per_day"])         # ruling: null when the span is under a day

    def test_events(self):
        ev = self.api("events", db=self.db)["events"]
        self.assertEqual(sorted(e["ts"] for e in ev if e["type"] == "boot"), [B1, B2])
        gaps = [e for e in ev if e["type"] == "gap"]
        self.assertEqual(len(gaps), 1)        # 1200 s is a gap; 600 s and exactly 900 s are not
        self.assertEqual((gaps[0]["start"], gaps[0]["end"], gaps[0]["duration_s"]), (T0 + 900, T0 + 2100, 1200))


class WeightingTest(Base):
    """A sample stands for 300 s, or for ts - prev_ts when the previous sample of the same boot is closer."""

    @classmethod
    def setUpClass(cls):
        t = T0
        cls.rows = [
            S(t, 1, user_idle_s=5.0, front_app="WezTerm"),          # 300
            S(t + 7, 1, user_idle_s=2.0, front_app="Zen"),          # 7
            S(t + 21, 1, user_idle_s=900.0, front_app="Zen"),       # 14, away
            S(t + 321, 1, user_idle_s=None, front_app="Zen"),       # 300, idle unknown
            S(t + 400, 2, user_idle_s=1.0, front_app="Zen"),        # 300: 79 s later but another boot
            S(t + 699, 2, user_idle_s=1.0, front_app="WezTerm"),    # 299
        ]
        cls.db = make_db(scratch("weights.db"), cls.rows)
        cls.w = [300, 7, 14, 300, 300, 299]

    def test_the_ruling_example(self):
        db = make_db(scratch(), self.rows[:4])
        s = self.api("summary", db=db)
        self.assertEqual(s["coverage"]["awake_s"], 300 + 7 + 14 + 300)
        self.assertEqual(s["coverage"]["samples"], 4)

    def test_summary(self):
        s = self.api("summary", db=self.db)
        self.assertEqual(s["coverage"]["awake_s"], sum(self.w))
        self.assertEqual(s["presence"]["present_s"], 300 + 7 + 300 + 299)
        self.assertEqual(s["presence"]["known_s"], sum(self.w) - 300)
        self.near(s["presence"]["present_pct"], 100.0 * 906 / sum(self.w))
        self.near(s["presence"]["present_known_pct"], 100.0 * 906 / (sum(self.w) - 300))
        self.assertEqual({a["app"]: a["seconds"] for a in s["presence"]["front_apps"]},
                         {"WezTerm": 599, "Zen": 307})

    def test_apps(self):
        doc = self.api("apps", db=self.db)
        self.assertEqual(doc["present_s"], 906)
        self.assertEqual([(a["app"], a["seconds"]) for a in doc["apps"]], [("WezTerm", 599), ("Zen", 307)])
        self.near(doc["apps"][0]["share_pct"], 100.0 * 599 / 906, abs_=1e-3)

    def test_series(self):
        doc, pts = self.points("--metrics", "awake_s,present_s", "--bucket", "raw", db=self.db)
        self.assertEqual([p["awake_s"] for p in doc["points"]], self.w)
        self.assertEqual([p["present_s"] for p in doc["points"]], [300, 7, 0, None, 300, 299])
        doc, pts = self.points("--metrics", "awake_s,present_s", "--bucket", "1d", db=self.db)
        self.assertEqual((doc["points"][0]["n"], doc["points"][0]["awake_s"], doc["points"][0]["present_s"]),
                         (6, sum(self.w), 906))

    def test_range_start_uses_the_sample_before_the_range(self):
        # the first sample in range is 14 s after one outside it: it still weighs 14 s
        s = self.api("summary", "--since", T0 + 21, "--until", T0 + 322, db=self.db)
        self.assertEqual(s["coverage"]["samples"], 2)
        self.assertEqual(s["coverage"]["awake_s"], 14 + 300)

    def test_other_percentages_stay_per_sample(self):
        rows = [S(T0, 1, mem_used=30 * GB, on_ac=1, pressure=2), S(T0 + 7, 1, mem_used=30 * GB, on_ac=1, pressure=2),
                S(T0 + 21, 1, mem_used=30 * GB, on_ac=1, pressure=2), S(T0 + 321, 1, mem_used=10 * GB, on_ac=0,
                                                                        pressure=1)]
        s = self.api("summary", db=make_db(scratch(), rows))
        self.near(s["memory"]["over_pct"]["24"], 75.0)
        self.near(s["battery"]["on_ac_pct"], 75.0)
        self.near(s["memory"]["pressure_warn_pct"], 75.0)

    def test_fixture_has_off_schedule_samples(self):
        self.assertGreaterEqual(TRUTH["off_schedule_samples"], 10)
        w = weights(FIX)
        self.assertEqual(sum(w.values()), TRUTH["awake_s"])
        self.assertEqual(sum(1 for v in w.values() if v < 300), TRUTH["off_schedule_samples"])
        doc = self.api("series", "--metrics", "awake_s,present_s", "--bucket", "raw")
        self.assertEqual({p["ts"]: p["awake_s"] for p in doc["points"]}, w)
        self.assertEqual(sum(p["present_s"] or 0 for p in doc["points"]), TRUTH["present_s"])


ISO_RE = __import__("re").compile(r"^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)([+-])(\d\d):?(\d\d)$")


class IsoTest(Base):
    """--iso adds `time` (local ISO 8601 with UTC offset) beside every `ts`."""

    @classmethod
    def setUpClass(cls):
        cls.spans = {"fall-back": (local(2026, 10, 31, 22), local(2026, 11, 1, 6)),
                     "spring-forward": (local(2027, 3, 13, 22), local(2027, 3, 14, 6))}
        rows = []
        for a, b in cls.spans.values():
            rows += [S(t, 1, load1=1.0) for t in range(a + 120, b, 300)]
        cls.db = make_db(scratch("iso.db"), rows)

    def check(self, ts, text):
        self.assertIsInstance(text, str)
        m = ISO_RE.match(text)
        self.assertTrue(m, "not ISO 8601 with an offset: %r" % (text,))
        lt = time.localtime(ts)
        self.assertEqual(tuple(int(x) for x in m.groups()[:6]),
                         (lt.tm_year, lt.tm_mon, lt.tm_mday, lt.tm_hour, lt.tm_min, lt.tm_sec), text)
        off = (1 if m.group(7) == "+" else -1) * (int(m.group(8)) * 3600 + int(m.group(9)) * 60)
        self.assertEqual(off, lt.tm_gmtoff, "%r for ts %d" % (text, ts))
        return off

    def test_samples_on_both_sides_of_each_dst_change(self):
        for label, (a, b) in self.spans.items():
            with self.subTest(change=label):
                doc = self.api("samples", "--iso", "--cols", "ts,load1", "--since", a, "--until", b, db=self.db)
                self.assertEqual(len(doc["rows"]), (b - a) // 300)      # 9 real hours in autumn, 7 in spring
                offs = [self.check(r["ts"], r["time"]) for r in doc["rows"]]
                self.assertEqual(set(offs), {-7 * 3600, -8 * 3600})
                self.assertEqual(offs, sorted(offs, reverse=(label == "fall-back")))
                if label == "fall-back":      # 01:30 happens twice; the offset tells them apart
                    twice = [r["time"] for r in doc["rows"] if r["time"].startswith("2026-11-01T01:32:00")]
                    self.assertEqual(len(twice), 2)
                    self.assertNotEqual(twice[0], twice[1])

    def test_series_points(self):
        for label, (a, b) in self.spans.items():
            for bucket in ("raw", "1h", "2h"):
                with self.subTest(change=label, bucket=bucket):
                    doc = self.api("series", "--iso", "--metrics", "load1", "--bucket", bucket, "--since", a,
                                   "--until", b, db=self.db)
                    self.assertTrue(doc["points"])
                    offs = {self.check(p["ts"], p["time"]) for p in doc["points"]}
                    self.assertEqual(offs, {-7 * 3600, -8 * 3600})

    def test_every_listed_resource(self):
        cases = [(["samples", "--limit", "50"], "rows"), (["events"], "events"), (["daily"], "rows"),
                 (["smart"], "rows"), (["notes"], "rows"), (["procs", "--by", "mem", "--name", "nvim"], "series"),
                 (["procs", "--by", "cpu", "--name", "claude"], "series"),
                 (["series", "--metrics", "mem_used", "--bucket", "1d"], "points")]
        for args, key in cases:
            with self.subTest(resource=" ".join(args[:3])):
                plain = self.api(*args)
                doc = self.api(*(args + ["--iso"]))
                self.assertTrue(doc[key])
                self.assertEqual(len(doc[key]), len(plain[key]))
                for item, bare in zip(doc[key], plain[key]):
                    self.check(item["ts"], item["time"])
                    self.assertNotIn("time", bare)
                    self.assertEqual({k: v for k, v in item.items() if k != "time"}, bare)
        # the main fixture spans the Nov 1 change: both offsets show up
        offs = {self.check(r["ts"], r["time"]) for r in self.api("daily", "--iso")["rows"]}
        self.assertEqual(offs, {-7 * 3600, -8 * 3600})

    def test_latest(self):
        doc = self.api("latest", "--iso")
        self.check(doc["sample"]["ts"], doc["sample"]["time"])
        self.assertNotIn("time", self.api("latest")["sample"])

    def test_tz_in_every_envelope(self):
        for args in EVERY:
            with self.subTest(resource=args[0]):
                doc = self.api(*args)
                self.check_tz(doc)
        self.check_tz(self.api("status", db=make_db(scratch())))


class NullToleranceTest(Base):
    def test_rows_with_only_ts(self):
        rows = [{"ts": T0 + 300 * i} for i in range(6)]
        db = make_db(scratch("nulls.db"), rows)
        for args in EVERY + [["series", "--metrics", ",".join(ALL_METRICS), "--bucket", "raw"],
                             ["procs", "--by", "mem", "--name", "claude"],
                             ["export", "--table", "sample", "--format", "jsonl"]]:
            with self.subTest(resource=" ".join(args[:3])):
                self.run_cli(["api"] + args, db)
        doc, pts = self.points("--metrics", ",".join(ALL_METRICS), "--bucket", "raw", db=db)
        self.assertEqual(len(doc["points"]), 6)
        for p in doc["points"]:
            for m in ALL_METRICS:
                if m != "awake_s":
                    self.assertIsNone(p[m], m)
            self.assertEqual(p["awake_s"], 300)
        s = self.api("summary", db=db)
        self.assertEqual(s["coverage"]["samples"], 6)
        self.assertIsNone(s["presence"]["present_known_pct"])       # no idle reading at all
        self.assertIn(s["presence"]["known_s"], (0, None))
        self.assertIsNone(s["coverage"]["awake_h_per_day"])
        self.null_dist(s["memory"]["used"])
        self.run_cli(["report"], copy_db(db, "nulls-report.db"))

    def test_garbage_in_json_columns_is_survivable(self):
        rows = [S(T0, 1, top_procs={"a": 5}, top_cpu={"a": 1.0}, core_ticks=[[1, 1, 1, 0]] * 14),
                S(T0 + 300, 1, top_procs="{not json", top_cpu="[]", core_ticks="nope"),
                S(T0 + 600, 1, top_procs={"a": 7}, top_cpu=None, core_ticks=[[2, 2, 2, 0]] * 3)]
        db = make_db(scratch("garbage.db"), rows)
        for args in (["summary"], ["latest"], ["samples"], ["procs", "--by", "mem"], ["procs", "--by", "cpu"],
                     ["series", "--metrics", "p_busy_cores,cpu_busy_cores", "--bucket", "raw"]):
            with self.subTest(resource=args[0]):
                self.api(*args, db=db)


# -------------------------------------------------------------------- summary

class SummaryTest(Base):
    @classmethod
    def setUpClass(cls):
        cls.rows = query(FIX, "SELECT * FROM sample ORDER BY ts")
        cls.iv = intervals(FIX)

    def col(self, k):
        return [r[k] for r in self.rows]

    def ivals(self, k):
        return [v[k] for v in self.iv.values() if k in v]

    def summary(self):
        if not hasattr(SummaryTest, "_doc"):
            SummaryTest._doc = self.api("summary")
        return SummaryTest._doc

    def test_top_level_shape(self):
        s = self.summary()
        for k in ("coverage", "presence", "memory", "cpu", "gpu", "power", "storage", "network", "battery",
                  "stability", "processes"):
            self.assertIn(k, s)
        self.assertGreaterEqual(set(s["coverage"]), {"first_ts", "last_ts", "samples", "awake_s", "span_days",
                                              "awake_h_per_day", "boots"})
        self.assertGreaterEqual(set(s["presence"]), {"present_s", "present_pct", "lid_closed_pct", "front_apps"})
        self.assertGreaterEqual(set(s["memory"]), {"total", "used", "over_pct", "swap_used", "swapout_bytes",
                                            "swapout_bytes_per_awake_h", "pressure_warn_pct",
                                            "pressure_critical_pct"})
        self.assertGreaterEqual(set(s["cpu"]), {"ncpu", "n_pcores", "n_ecores", "busy_cores", "p_busy_cores",
                                         "e_busy_cores", "p_over_8_pct", "load1", "thermal_moderate_pct",
                                         "thermal_heavy_pct", "by_process"})
        self.assertGreaterEqual(set(s["gpu"]), {"util", "over_50_pct", "mem_inuse"})
        self.assertGreaterEqual(set(s["power"]), {"watts", "watts_on_battery_avg", "watts_on_ac_avg", "energy_wh"})
        self.assertGreaterEqual(set(s["storage"]), {"disk_total", "disk_used", "disk_free", "growth_bytes_per_month",
                                             "months_until_full", "written_bytes", "read_bytes", "ssd"})
        self.assertGreaterEqual(set(s["storage"]["ssd"]), {"ts", "written_bytes", "read_bytes", "pct_used",
                                                    "power_on_hours", "power_cycles", "unsafe_shutdowns",
                                                    "written_bytes_per_day"})
        self.assertGreaterEqual(set(s["network"]), {"in_bytes", "out_bytes"})
        self.assertGreaterEqual(set(s["battery"]), {"cycles", "health_pct", "cycles_in_range", "cycles_per_day",
                                             "on_ac_pct", "temp_c"})
        self.assertGreaterEqual(set(s["stability"]), {"panics", "jetsams", "crashes", "resource_diags", "shutdown_stalls",
                                               "sleeps", "partial_samples"})
        self.assertGreaterEqual(set(s["processes"]), {"by_memory", "claude_procs"})
        self.assertGreaterEqual(set(s["memory"]["over_pct"]), {"24", "32", "40"})

    def test_coverage(self):
        c = self.summary()["coverage"]
        self.assertEqual(c["first_ts"], TRUTH["first_ts"])
        self.assertEqual(c["last_ts"], TRUTH["last_ts"])
        self.assertEqual(c["samples"], TRUTH["samples"])
        self.assertEqual(c["awake_s"], TRUTH["awake_s"])
        self.assertEqual(c["awake_s"], sum(weights(FIX).values()))
        self.assertLess(c["awake_s"], TRUTH["samples"] * 300)       # the off-schedule samples weigh less
        self.assertEqual(c["boots"], TRUTH["boots"])
        self.near(c["span_days"], TRUTH["span_days"], rel=1e-4)
        self.near(c["awake_h_per_day"], TRUTH["awake_s"] / 3600.0 / TRUTH["span_days"], rel=1e-4)

    def test_presence(self):
        p = self.summary()["presence"]
        self.assertEqual(p["present_s"], TRUTH["present_s"])
        self.near(p["present_pct"], 100.0 * TRUTH["present_s"] / TRUTH["awake_s"], msg="present_pct")
        # v1 rows and one partial sample have no idle reading: known_s is smaller than awake_s
        self.assertEqual(p["known_s"], TRUTH["known_s"])
        self.assertLess(p["known_s"], TRUTH["awake_s"] - 300 * 1000)
        self.near(p["present_known_pct"], TRUTH["present_known_pct"], msg="present_known_pct")
        self.near(p["present_known_pct"], 100.0 * p["present_s"] / p["known_s"])
        self.assertGreater(p["present_known_pct"], p["present_pct"])
        lid = [x for x in self.col("lid_closed") if x is not None]
        self.pct_either(p["lid_closed_pct"], sum(1 for x in lid if x == 1), len(lid), len(self.rows),
                        "lid_closed_pct")
        want = sorted(TRUTH["front_apps"].items(), key=lambda kv: -kv[1])[:15]
        self.assertEqual([(a["app"], a["seconds"]) for a in p["front_apps"]], want)
        for a in p["front_apps"]:
            self.assertGreaterEqual(set(a), {"app", "seconds"})

    def test_memory(self):
        m = self.summary()["memory"]
        used = [x for x in self.col("mem_used") if x is not None]
        self.assertEqual(m["total"], MEM)
        self.check_dist(m["used"], used, "memory.used")
        self.check_dist(m["swap_used"], self.col("swap_used"), "memory.swap_used")
        for g in (24, 32, 40):
            self.pct_either(m["over_pct"][str(g)], sum(1 for x in used if x > g * GB), len(used), len(self.rows),
                            "over_pct[%d]" % g)
        self.assertEqual(m["swapout_bytes"], TRUTH["totals"]["swapout_bytes"])
        self.check_dist(m["swapout_bytes_per_awake_h"], self.ivals("swapout_bytes_per_h"), "swapout per awake h")
        pr = [x for x in self.col("pressure") if x is not None]
        self.pct_either(m["pressure_warn_pct"], sum(1 for x in pr if x == 2), len(pr), len(self.rows), "warn")
        self.pct_either(m["pressure_critical_pct"], sum(1 for x in pr if x >= 4), len(pr), len(self.rows), "crit")
        self.assertGreater(m["pressure_warn_pct"], 0)
        self.assertGreater(m["pressure_critical_pct"], 0)

    def test_cpu(self):
        c = self.summary()["cpu"]
        self.assertEqual((c["ncpu"], c["n_pcores"], c["n_ecores"]), (14, 10, 4))
        self.check_dist(c["busy_cores"], self.ivals("cpu_busy_cores"), "cpu.busy_cores")
        self.check_dist(c["p_busy_cores"], self.ivals("p_busy_cores"), "cpu.p_busy_cores")
        self.check_dist(c["e_busy_cores"], self.ivals("e_busy_cores"), "cpu.e_busy_cores")
        self.near(c["p_over_8_pct"], TRUTH["cpu"]["p_over_8_pct"], msg="p_over_8_pct (of intervals with core data)")
        self.assertGreater(c["p_over_8_pct"], 0.5)
        self.check_dist(c["load1"], self.col("load1"), "cpu.load1")
        th = [x for x in self.col("thermal") if x is not None]
        self.pct_either(c["thermal_moderate_pct"], sum(1 for x in th if x >= 1), len(th), len(self.rows), "moderate")
        self.pct_either(c["thermal_heavy_pct"], sum(1 for x in th if x >= 2), len(th), len(self.rows), "heavy")
        want = sorted(TRUTH["cpu"]["by_process_cpu_seconds"].items(), key=lambda kv: -kv[1])[:15]
        self.assertEqual([p["name"] for p in c["by_process"]], [k for k, _ in want])
        for p, (k, v) in zip(c["by_process"], want):
            self.assertGreaterEqual(set(p), {"name", "cpu_seconds"})
            self.near(p["cpu_seconds"], v, rel=1e-6, abs_=0.5, msg=k)

    def test_gpu(self):
        g = self.summary()["gpu"]
        util = [x for x in self.col("gpu_util") if x is not None]
        self.check_dist(g["util"], util, "gpu.util")
        self.pct_either(g["over_50_pct"], sum(1 for x in util if x > 50), len(util), len(self.rows), "over_50")
        self.check_dist(g["mem_inuse"], self.col("gpu_mem_inuse"), "gpu.mem_inuse")

    def test_power(self):
        p = self.summary()["power"]
        self.check_dist(p["watts"], self.ivals("power_w"), "power.watts")
        self.near(p["watts_on_ac_avg"], TRUTH["power"]["watts_on_ac_avg"], msg="on AC (later sample's on_ac)")
        self.near(p["watts_on_battery_avg"], TRUTH["power"]["watts_on_battery_avg"], msg="on battery")
        self.near(p["energy_wh"], TRUTH["totals"]["energy_wh"], rel=1e-6, msg="energy_wh")

    def test_storage(self):
        s = self.summary()["storage"]
        t = TRUTH["storage"]
        self.assertEqual(s["disk_total"], t["disk_total"])
        self.assertEqual(s["disk_used"], t["disk_used_last"])
        self.assertEqual(s["disk_free"], t["disk_total"] - t["disk_used_last"])
        self.assertEqual(s["written_bytes"], TRUTH["totals"]["io_written_bytes"])
        self.assertEqual(s["read_bytes"], TRUTH["totals"]["io_read_bytes"])
        # method (endpoints or a fit) is not fixed: only the order of magnitude is checked here,
        # the exact two-point case is in StorageGrowthTest
        ref = t["growth_bytes_per_month_endpoints"]
        self.assertTrue(0.5 * ref <= s["growth_bytes_per_month"] <= 2 * ref, s["growth_bytes_per_month"])
        self.near(s["months_until_full"], s["disk_free"] / s["growth_bytes_per_month"], rel=1e-3)
        last = t["smart_latest_all_time"]
        for k in ("ts", "written_bytes", "read_bytes", "pct_used", "power_on_hours", "power_cycles",
                  "unsafe_shutdowns"):
            self.assertEqual(s["ssd"][k], last[k], k)
        sm = query(FIX, "SELECT ts, written_bytes FROM smart ORDER BY ts")
        rate = (sm[-1][1] - sm[0][1]) / ((sm[-1][0] - sm[0][0]) / 86400.0)
        self.near(s["ssd"]["written_bytes_per_day"], rate, rel=0.02)

    def test_network(self):
        n = self.summary()["network"]
        self.assertEqual(n["in_bytes"], TRUTH["totals"]["net_in_bytes"])
        self.assertEqual(n["out_bytes"], TRUTH["totals"]["net_out_bytes"])

    def test_battery(self):
        b = self.summary()["battery"]
        t = TRUTH["battery"]
        self.assertEqual(b["cycles"], t["cycles_last"])
        self.near(b["health_pct"], t["health_pct_last"])
        self.assertEqual(b["cycles_in_range"], t["cycles_last"] - t["cycles_first"])
        self.near(b["cycles_per_day"], (t["cycles_last"] - t["cycles_first"]) / TRUTH["span_days"], rel=1e-3)
        ac = [x for x in self.col("on_ac") if x is not None]
        self.pct_either(b["on_ac_pct"], sum(ac), len(ac), len(self.rows), "on_ac_pct")
        self.check_dist(b["temp_c"], self.col("batt_temp_c"), "battery.temp_c")

    def test_stability(self):
        s = self.summary()["stability"]
        t = TRUTH["stability"]
        for k in ("panics", "jetsams", "crashes", "resource_diags", "shutdown_stalls"):
            self.assertEqual(s[k], t[k], k)
        self.assertGreaterEqual(t["panics"], 1)
        self.assertEqual(s["partial_samples"], TRUTH["partial_samples"])
        # daily.sleeps counts since boot, so the total is the highest value seen per boot, summed
        self.assertEqual(s["sleeps"], t["sleeps"])

    def test_processes(self):
        p = self.summary()["processes"]
        self.check_dist(p["claude_procs"], self.col("claude_procs"), "claude_procs")
        t = TRUTH["memory"]["by_process"]
        self.assertTrue(0 < len(p["by_memory"]) <= 15)
        rank = [e["avg_rss"] * e["samples"] for e in p["by_memory"]]      # ruling: ranked by avg_rss x samples
        self.assertEqual(rank, sorted(rank, reverse=True))
        want = sorted(t, key=lambda k: -t[k]["sum_rss"])[:15]
        self.assertEqual([e["name"] for e in p["by_memory"]], want)
        for e in p["by_memory"]:
            self.assertGreaterEqual(set(e), {"name", "avg_rss", "max_rss", "samples"})
            self.assertEqual(e["max_rss"], t[e["name"]]["max_rss"], e["name"])
            self.assertEqual(e["samples"], t[e["name"]]["samples"], e["name"])
            # avg over the samples where the process was in the top 10 (the entry carries that count)
            self.near(e["avg_rss"], t[e["name"]]["avg_rss"], rel=1e-6, msg="avg_rss of " + e["name"])

    def test_ranged_summary_across_a_boot_and_a_gap(self):
        boot = TRUTH["boot_ts"][3]
        a, b = boot - 2 * 86400, boot + 3 * 86400
        t = mf.compute_truth(FIX, a, b)
        self.assertGreaterEqual(t["boots"], 2)
        self.assertGreaterEqual(t["gaps"], 3)
        s = self.api("summary", "--since", a, "--until", b)
        self.assertEqual(s["range"], {"since": a, "until": b})
        self.assertEqual(s["coverage"]["samples"], t["samples"])
        self.assertEqual(s["coverage"]["first_ts"], t["first_ts"])
        self.assertEqual(s["coverage"]["last_ts"], t["last_ts"])
        self.assertEqual(s["coverage"]["boots"], t["boots"])
        self.assertEqual(s["presence"]["present_s"], t["present_s"])
        self.assertEqual(s["presence"]["known_s"], t["known_s"])
        self.near(s["presence"]["present_known_pct"], t["present_known_pct"])
        self.assertEqual(s["coverage"]["awake_s"], t["awake_s"])
        self.near(s["coverage"]["awake_h_per_day"], t["awake_s"] / 3600.0 / t["span_days"], rel=1e-4)
        self.near(s["presence"]["present_pct"], 100.0 * t["present_s"] / t["awake_s"])
        self.assertEqual(s["memory"]["swapout_bytes"], t["totals"]["swapout_bytes"])
        self.assertEqual(s["network"]["in_bytes"], t["totals"]["net_in_bytes"])
        self.assertEqual(s["network"]["out_bytes"], t["totals"]["net_out_bytes"])
        self.assertEqual(s["storage"]["written_bytes"], t["totals"]["io_written_bytes"])
        self.near(s["power"]["energy_wh"], t["totals"]["energy_wh"], rel=1e-6)
        self.near(s["cpu"]["busy_cores"]["avg"], t["cpu"]["busy_cores"]["avg"])
        self.near(s["cpu"]["busy_cores"]["max"], t["cpu"]["busy_cores"]["max"])
        self.near(s["memory"]["used"]["max"], t["memory"]["used"]["max"])
        self.assertEqual(s["stability"]["partial_samples"], t["partial_samples"])
        self.assertEqual(s["stability"]["crashes"], t["stability"]["crashes"])
        self.assertEqual(s["stability"]["sleeps"], t["stability"]["sleeps"])
        self.assertEqual(s["battery"]["cycles_in_range"], t["battery"]["cycles_last"] - t["battery"]["cycles_first"])
        # the SSD block is the latest smart row whatever the range
        self.assertEqual(s["storage"]["ssd"]["ts"], TRUTH["storage"]["smart_latest_all_time"]["ts"])

    def test_summary_of_empty_range_and_empty_db(self):
        for label, kw in (("empty range", {"args": ["--since", END + 5000], "db": FIX}),
                          ("empty db", {"args": [], "db": make_db(scratch())})):
            with self.subTest(case=label):
                s = self.api("summary", *kw["args"], db=kw["db"])
                self.assertEqual(s["coverage"]["samples"], 0)
                self.assertIsNone(s["coverage"]["first_ts"])
                self.null_dist(s["memory"]["used"])
                self.null_dist(s["cpu"]["busy_cores"])
                self.assertEqual(s["presence"]["front_apps"], [])
                self.assertEqual(s["cpu"]["by_process"], [])
                self.assertEqual(s["processes"]["by_memory"], [])
                self.assertIsNone(s["storage"]["growth_bytes_per_month"])
                self.assertIsNone(s["storage"]["months_until_full"])
                self.assertIsNone(s["coverage"]["awake_h_per_day"])
                self.assertIsNone(s["presence"]["present_known_pct"])
                if label == "empty db":
                    self.assertIsNone(s["storage"]["ssd"])


class SleepsTest(Base):
    """summary.stability.sleeps = sleeps that happened within the range."""

    @classmethod
    def setUpClass(cls):
        d = 86400
        cls.t = [T0 + i * d for i in range(6)]
        t = cls.t
        b1, b2 = t[0] - 50, t[2] + 100      # both boots begin after recording did (first sample: t[0] - 60)
        daily = [  # ts, boot_ts, sleeps, dark, user, panics, jetsams, crashes, diags, stalls, reports
            (t[0], b1, 5, 0, 0, 0, 0, 0, 0, 0, "[]"), (t[1], b1, 9, 0, 0, 0, 0, 0, 0, 0, "[]"),
            (t[2], b1, 12, 0, 0, 0, 0, 0, 0, 0, "[]"), (t[3], b2, 2, 0, 0, 0, 0, 0, 0, 0, "[]"),
            (t[4], b2, None, 0, 0, 0, 0, 0, 0, 0, "[]"), (t[5], b2, 6, 0, 0, 0, 0, 0, 0, 0, "[]")]
        samples = [S(t[0] - 60, b1 - 1000, mem_used=GB)] + [S(x[0], x[1], mem_used=GB) for x in daily]
        cls.db = make_db(scratch("sleeps.db"), samples, daily=daily)

    def sleeps(self, *args):
        return self.api("summary", *args, db=self.db)["stability"]["sleeps"]

    def test_all_time(self):
        self.assertEqual(self.sleeps(), 12 + 6)

    def test_range_starting_mid_boot(self):
        t = self.t
        # starts after the first row of boot 100 (5 sleeps already counted) and ends before boot 200's last row
        self.assertEqual(self.sleeps("--since", t[1], "--until", t[4]), (12 - 5) + 2)
        self.assertEqual(self.sleeps("--since", t[1] + 1, "--until", t[3]), 12 - 9)
        self.assertEqual(self.sleeps("--since", t[4], "--until", t[5] + 1), 6 - 2)
        self.assertEqual(self.sleeps("--since", t[2], "--until", t[2] + 1), 12 - 9)
        self.assertEqual(self.sleeps("--since", t[0], "--until", t[0] + 1), 5)

    def predating(self, daily_sleeps):
        """4 hours of samples under a boot that started 5 days before recording did."""
        boot = T0 - 5 * 86400
        samples = [S(T0 + 300 * i, boot, mem_used=GB) for i in range(48)]
        daily = [(T0 + 300 * i, boot, n, 0, 0, 0, 0, 0, 0, 0, "[]") for i, n in daily_sleeps]
        return make_db(scratch("predating.db"), samples, daily=daily)

    def test_sleeps_before_recording_are_not_counted(self):
        # one daily row, sleeps=896 since a boot five days before the first sample: none of them are ours
        db = self.predating([(0, 896)])
        self.assertEqual(self.api("summary", db=db)["stability"]["sleeps"], 0)
        self.assertEqual(mf.compute_truth(db)["stability"]["sleeps"], 0)

    def test_boot_predating_recording_counts_from_its_first_daily_row(self):
        db = self.predating([(0, 896), (20, 898), (40, 903)])
        sl = lambda *a: self.api("summary", *a, db=db)["stability"]["sleeps"]
        self.assertEqual(sl(), 903 - 896)
        # a range that begins after the first daily row uses the last row before the range, as usual
        self.assertEqual(sl("--since", T0 + 300 * 10), 903 - 896)
        self.assertEqual(sl("--since", T0 + 300 * 21), 903 - 898)
        self.assertEqual(sl("--until", T0 + 300 * 30), 898 - 896)
        self.assertIsNone(sl("--since", T0 + 300 * 41))
        for a, b in ((None, None), (T0 + 300 * 10, None), (None, T0 + 300 * 30)):
            self.assertEqual(mf.compute_truth(db, a, b)["stability"]["sleeps"],
                             sl(*(["--since", a] if a else []), *(["--until", b] if b else [])))

    def test_mixed_boots(self):
        # boot A predates recording (baseline = its first daily row), boot B starts later (baseline 0)
        boot_a, boot_b = T0 - 86400, T0 + 2 * 86400 - 100
        days = [T0 + i * 86400 for i in range(4)]
        daily = [(days[0], boot_a, 50, 0, 0, 0, 0, 0, 0, 0, "[]"), (days[1], boot_a, 57, 0, 0, 0, 0, 0, 0, 0, "[]"),
                 (days[2], boot_b, 3, 0, 0, 0, 0, 0, 0, 0, "[]"), (days[3], boot_b, 8, 0, 0, 0, 0, 0, 0, 0, "[]")]
        db = make_db(scratch("mixed.db"), [S(x[0], x[1], mem_used=GB) for x in daily], daily=daily)
        self.assertEqual(self.api("summary", db=db)["stability"]["sleeps"], (57 - 50) + 8)
        self.assertEqual(self.api("summary", "--since", days[1], db=db)["stability"]["sleeps"], (57 - 50) + 8)
        self.assertEqual(self.api("summary", "--since", days[3], db=db)["stability"]["sleeps"], 8 - 3)

    def test_no_daily_row_in_range_is_null(self):
        self.assertIsNone(self.sleeps("--since", self.t[1] + 10, "--until", self.t[1] + 20))
        self.assertIsNone(self.sleeps("--since", self.t[5] + 10))

    def test_fixture_range_starting_mid_boot(self):
        a = TRUTH["boot_ts"][1] + 3 * 86400       # three days into the second boot
        b = TRUTH["boot_ts"][3] + 2 * 86400
        t = mf.compute_truth(FIX, a, b)
        allt = TRUTH["stability"]["sleeps"]
        self.assertTrue(0 < t["stability"]["sleeps"] < allt)
        self.assertEqual(self.api("summary", "--since", a, "--until", b)["stability"]["sleeps"],
                         t["stability"]["sleeps"])
        # adjacent ranges partition the all-time count
        cut = [None, a, b, None]
        parts = [mf.compute_truth(FIX, x, y)["stability"]["sleeps"] for x, y in zip(cut, cut[1:])]
        self.assertEqual(sum(parts), allt)


class StorageGrowthTest(Base):
    def growth(self, days, used0, used1, total=1000 * GB):
        db = make_db(scratch(), [S(T0 - int(days * 86400), 1, disk_total=total, disk_used=used0),
                                 S(T0, 1, disk_total=total, disk_used=used1)])
        return self.api("summary", db=db)["storage"]

    def test_under_seven_days_is_null(self):
        s = self.growth(6.5, 100 * GB, 110 * GB)
        self.assertIsNone(s["growth_bytes_per_month"])
        self.assertIsNone(s["months_until_full"])

    def test_seven_to_fourteen_days_growth_only(self):
        s = self.growth(8, 100 * GB, 108 * GB)
        self.near(s["growth_bytes_per_month"], 30 * GB, rel=1e-6)     # two points: any method gives 1 GB/day
        self.assertIsNone(s["months_until_full"])

    def test_fourteen_days_and_positive_growth(self):
        s = self.growth(20, 100 * GB, 120 * GB)
        self.near(s["growth_bytes_per_month"], 30 * GB, rel=1e-6)
        self.near(s["months_until_full"], 880.0 / 30, rel=1e-6)
        self.assertEqual(s["disk_free"], 880 * GB)

    def test_thresholds_are_6_9_and_13_9_days(self):
        for days, growth, months in ((6.85, False, False), (6.95, True, False), (13.85, True, False),
                                     (13.95, True, True)):
            with self.subTest(days=days):
                s = self.growth(days, 100 * GB, 100 * GB + int(days * GB))
                if growth:
                    self.near(s["growth_bytes_per_month"], 30 * GB, rel=1e-4)
                else:
                    self.assertIsNone(s["growth_bytes_per_month"])
                if months:
                    self.near(s["months_until_full"], s["disk_free"] / float(s["growth_bytes_per_month"]), rel=1e-6)
                else:
                    self.assertIsNone(s["months_until_full"])

    def test_since_7d_and_14d_on_continuous_data(self):
        # a sample every 5 minutes for 15 days up to a minute ago, the disk filling by exactly 1 GB a day
        end = int(time.time()) - 60
        n = 15 * 288
        rows = [S(end - (n - i) * 300, 1, disk_total=1000 * GB, disk_used=100 * GB + i * GB // 288)
                for i in range(n + 1)]
        db = make_db(scratch("continuous.db"), rows)
        s7 = self.api("summary", "--since", "7d", db=db)
        self.assertTrue(6.99 <= s7["coverage"]["span_days"] <= 7.0, s7["coverage"]["span_days"])
        self.near(s7["storage"]["growth_bytes_per_month"], 30 * GB, rel=1e-3)
        self.assertIsNone(s7["storage"]["months_until_full"])
        s14 = self.api("summary", "--since", "14d", db=db)
        self.assertTrue(13.99 <= s14["coverage"]["span_days"] <= 14.0)
        self.near(s14["storage"]["growth_bytes_per_month"], 30 * GB, rel=1e-3)
        self.near(s14["storage"]["months_until_full"], s14["storage"]["disk_free"] / (30.0 * GB), rel=1e-3)
        s6 = self.api("summary", "--days", "6", db=db)
        self.assertIsNone(s6["storage"]["growth_bytes_per_month"])
        s13 = self.api("summary", "--since", "13d", db=db)
        self.assertIsNotNone(s13["storage"]["growth_bytes_per_month"])
        self.assertIsNone(s13["storage"]["months_until_full"])

    def test_shrinking_disk_has_no_time_to_full(self):
        s = self.growth(20, 120 * GB, 100 * GB)
        self.near(s["growth_bytes_per_month"], -30 * GB, rel=1e-6)
        self.assertIsNone(s["months_until_full"])


class V1OnlyTest(Base):
    """A DB whose every row predates the v2 columns (they exist but are NULL)."""

    @classmethod
    def setUpClass(cls):
        cls.db = copy_db(FIX, "v1.db")
        db = sqlite3.connect(cls.db)
        cut = db.execute("SELECT min(ts) FROM sample WHERE n_ecores IS NOT NULL").fetchone()[0]
        db.execute("DELETE FROM sample WHERE ts >= ?", (cut,))
        db.execute("DELETE FROM daily WHERE ts >= ?", (cut,))
        db.execute("DELETE FROM smart WHERE ts >= ?", (cut,))
        db.execute("DROP TABLE note")       # old DBs have no note table either
        db.commit()
        db.execute("VACUUM")
        db.close()
        cls.cut = cut
        cls.truth = mf.compute_truth(cls.db)

    def test_every_resource_answers(self):
        for args in EVERY:
            with self.subTest(resource=args[0]):
                # notes: "missing optional table is a clean error or an empty result"
                doc = self.api(*args, db=self.db, rc=(0, 1) if args[0] == "notes" else 0)
                if args[0] == "notes" and "rows" in doc:
                    self.assertEqual(doc["rows"], [])

    def test_summary(self):
        s = self.api("summary", db=self.db)
        t = self.truth
        self.assertEqual(s["coverage"]["samples"], t["samples"])
        self.assertEqual(s["coverage"]["boots"], 1)
        self.near(s["cpu"]["busy_cores"]["avg"], t["cpu"]["busy_cores"]["avg"])      # includes a tick wrap
        self.near(s["cpu"]["busy_cores"]["max"], t["cpu"]["busy_cores"]["max"])
        self.assertTrue(t["tick_wraps"]["aggregate_ts"])
        self.null_dist(s["cpu"]["p_busy_cores"])
        self.null_dist(s["cpu"]["e_busy_cores"])
        self.null_dist(s["power"]["watts"])
        self.assertIsNone(s["power"]["watts_on_battery_avg"])
        self.null_dist(s["gpu"]["mem_inuse"])
        self.assertIsNotNone(s["gpu"]["util"]["avg"])
        self.assertEqual(s["presence"]["front_apps"], [])
        self.assertEqual(s["cpu"]["by_process"], [])
        self.assertEqual(s["memory"]["swapout_bytes"], t["totals"]["swapout_bytes"])
        self.assertEqual(s["storage"]["written_bytes"], t["totals"]["io_written_bytes"])
        self.assertTrue(s["processes"]["by_memory"])

    def test_totals_with_no_data_are_null_not_zero(self):
        # "missing values null, never 0-as-missing": net counters and the power gauge were never recorded
        s = self.api("summary", db=self.db)
        self.assertIsNone(s["network"]["in_bytes"])
        self.assertIsNone(s["network"]["out_bytes"])
        self.assertIsNone(s["power"]["energy_wh"])

    def test_other_resources(self):
        self.assertEqual(self.api("procs", "--by", "cpu", db=self.db)["processes"], [])
        apps = self.api("apps", db=self.db)
        self.assertEqual(apps["apps"], [])
        self.assertIsNone(apps["present_s"])
        d = self.api("latest", db=self.db)["derived"]
        self.assertIsNone(d["p_busy_cores"])
        self.assertIsNone(d["power_w"])
        self.assertIsNone(d["present"])
        self.assertIsNotNone(d["cpu_busy_cores"])
        ev = self.api("events", db=self.db)["events"]
        self.assertEqual([e for e in ev if e["type"] == "note"], [])
        self.assertEqual(len([e for e in ev if e["type"] == "gap"]), self.truth["gaps"])

    def test_human_report_and_status(self):
        db = copy_db(self.db, "v1-report.db")
        self.assertTrue(self.run_cli(["report"], db).stdout.strip())
        self.run_cli(["status"], db)

    def test_note_add_creates_the_table(self):
        db = copy_db(self.db, "v1-note.db")
        self.run_cli(["note", "add", "first note", "--at", str(self.cut - 1000)], db)
        rows = self.api("notes", db=db)["rows"]
        self.assertEqual([(r["ts"], r["text"]) for r in rows], [(self.cut - 1000, "first note")])


# ------------------------------------------------------------- procs and apps

class ProcsTest(Base):
    def test_by_mem(self):
        doc = self.api("procs", "--by", "mem", "--top", "1000")
        self.assertEqual(doc["by"], "mem")
        t = TRUTH["memory"]["by_process"]
        self.assertEqual({p["name"] for p in doc["processes"]}, set(t))
        for p in doc["processes"]:
            self.assertGreaterEqual(set(p), {"name", "avg_rss", "max_rss", "samples"})
            self.assertEqual(p["samples"], t[p["name"]]["samples"], p["name"])
            self.assertEqual(p["max_rss"], t[p["name"]]["max_rss"], p["name"])
            self.near(p["avg_rss"], t[p["name"]]["avg_rss"], msg=p["name"])
        self.assertNotIn("series", doc)

    def test_by_cpu_and_share(self):
        doc = self.api("procs", "--by", "cpu", "--top", "1000")
        self.assertEqual(doc["by"], "cpu")
        t = TRUTH["cpu"]["by_process_cpu_seconds"]
        total = sum(t.values())
        self.assertEqual([p["name"] for p in doc["processes"]], [k for k, _ in sorted(t.items(), key=lambda kv: -kv[1])])
        for p in doc["processes"]:
            self.assertGreaterEqual(set(p), {"name", "cpu_seconds", "share_pct"})
            self.near(p["cpu_seconds"], t[p["name"]], abs_=0.5, msg=p["name"])
            self.near(p["share_pct"], 100.0 * t[p["name"]] / total, abs_=1e-3, msg="share of " + p["name"])
        self.near(sum(p["share_pct"] for p in doc["processes"]), 100.0, abs_=0.01)

    def test_top(self):
        for by in ("mem", "cpu"):
            doc = self.api("procs", "--by", by, "--top", "3")
            self.assertEqual(len(doc["processes"]), 3)
            full = self.api("procs", "--by", by, "--top", "1000")["processes"]
            self.assertEqual(doc["processes"], full[:3])

    def test_name_series_mem(self):
        doc = self.api("procs", "--by", "mem", "--name", "nvim")
        want = []
        for r in query(FIX, "SELECT ts, top_procs FROM sample WHERE top_procs IS NOT NULL ORDER BY ts"):
            d = json.loads(r["top_procs"])
            if "nvim" in d:
                want.append({"ts": r["ts"], "value": d["nvim"]})
        self.assertEqual(len(want), TRUTH["memory"]["by_process"]["nvim"]["samples"])
        self.assertEqual(doc["series"], want)

    def test_name_series_cpu_and_range(self):
        a, b = local(2026, 11, 5), local(2026, 11, 9)
        doc = self.api("procs", "--by", "cpu", "--name", "claude", "--since", a, "--until", b)
        want, total = [], {}
        for r in query(FIX, "SELECT ts, top_cpu FROM sample WHERE top_cpu IS NOT NULL AND ts >= ? AND ts < ? "
                            "ORDER BY ts", (a, b)):
            d = json.loads(r["top_cpu"])
            for k, v in d.items():
                total[k] = total.get(k, 0.0) + v
            if "claude" in d:
                want.append((r["ts"], d["claude"]))
        self.assertGreater(len(want), 100)
        self.assertEqual([s["ts"] for s in doc["series"]], [t for t, _ in want])
        for s, (_, v) in zip(doc["series"], want):
            self.near(s["value"], v)
        got = {p["name"]: p["cpu_seconds"] for p in doc["processes"]}
        for name, v in got.items():
            self.near(v, total[name], abs_=0.5, msg=name)

    def test_unknown_name_is_an_empty_series(self):
        doc = self.api("procs", "--by", "mem", "--name", "no-such-process")
        self.assertEqual(doc["series"], [])


class AppsTest(Base):
    def test_apps(self):
        doc = self.api("apps", "--top", "1000")
        self.assertEqual(doc["present_s"], TRUTH["present_s"])
        want = sorted(TRUTH["front_apps"].items(), key=lambda kv: -kv[1])
        self.assertEqual([(a["app"], a["seconds"]) for a in doc["apps"]], want)
        self.assertNotIn("loginwindow", [a["app"] for a in doc["apps"]])     # only counted while present
        for a in doc["apps"]:
            self.assertGreaterEqual(set(a), {"app", "seconds", "share_pct"})
            self.near(a["share_pct"], 100.0 * a["seconds"] / TRUTH["present_s"], abs_=1e-3)

    def test_top_and_range(self):
        self.assertEqual(len(self.api("apps", "--top", "2")["apps"]), 2)
        a, b = local(2026, 11, 5), local(2026, 11, 9)
        t = mf.compute_truth(FIX, a, b)
        doc = self.api("apps", "--since", "2026-11-05", "--until", "2026-11-09", "--top", "1000")
        self.assertEqual(doc["present_s"], t["present_s"])
        self.assertEqual({x["app"]: x["seconds"] for x in doc["apps"]}, t["front_apps"])


# --------------------------------------------------------------------- events

class EventsTest(Base):
    @classmethod
    def setUpClass(cls):
        cls.doc = None

    def events(self):
        if EventsTest.doc is None:
            EventsTest.doc = self.api("events")
        return EventsTest.doc["events"]

    def of(self, typ):
        return [e for e in self.events() if e["type"] == typ]

    def test_ascending_and_types(self):
        ev = self.events()
        self.assertEqual([e["ts"] for e in ev], sorted(e["ts"] for e in ev))
        self.assertEqual({e["type"] for e in ev}, {"boot", "gap", "report", "partial_sample", "note"})
        for e in ev:
            self.assertIsInstance(e["ts"], int)

    def test_boots(self):
        self.assertEqual(sorted(e["ts"] for e in self.of("boot")), TRUTH["boot_ts"])
        for e in self.of("boot"):
            self.assertEqual(e.get("boot_ts", e["ts"]), e["ts"])

    def test_gaps(self):
        got = sorted((e["start"], e["end"], e["duration_s"]) for e in self.of("gap"))
        want = sorted((g["start"], g["end"], g["duration_s"]) for g in TRUTH["gap_list"])
        self.assertEqual(got, want)
        self.assertGreater(min(d for _, _, d in got), 900)
        self.assertIn(1200, [d for _, _, d in got])                  # three missed samples is a gap
        self.assertGreater(max(d for _, _, d in got), 2 * 86400)     # the off periods
        for e in self.of("gap"):
            self.assertEqual(e["ts"], e["start"])

    def test_reports(self):
        got = sorted((e["ts"], e["name"], e["kind"]) for e in self.of("report"))
        want = sorted((r["ts"], r["name"], r["kind"]) for r in TRUTH["stability"]["report_list"])
        self.assertEqual(got, want)
        self.assertEqual({k for _, _, k in got}, {"panic", "jetsam", "crash", "diag", "stall", "other"})

    def test_partial_samples(self):
        got = self.of("partial_sample")
        self.assertEqual([e["ts"] for e in got], TRUTH["partial_ts"])
        for e in got:
            want = query(FIX, "SELECT errors FROM sample WHERE ts = ?", (e["ts"],))[0][0]
            self.assertEqual(e["errors"], want)

    def test_notes(self):
        got = [(e["ts"], e["text"], e["source"]) for e in self.of("note")]
        self.assertEqual(got, [(n["ts"], n["text"], n["source"]) for n in TRUTH["note_list"]])

    def test_types_filter(self):
        ev = self.api("events", "--types", "boot,gap")["events"]
        self.assertEqual({e["type"] for e in ev}, {"boot", "gap"})
        self.assertEqual(len(ev), TRUTH["boots"] + TRUTH["gaps"])
        ev = self.api("events", "--types", "note")["events"]
        self.assertEqual(len(ev), TRUTH["notes"])

    def test_range(self):
        a, b = TRUTH["boot_ts"][2] - 86400, TRUTH["boot_ts"][2] + 86400
        ev = self.api("events", "--since", a, "--until", b)["events"]
        self.assertTrue(all(a <= e["ts"] < b for e in ev if e["type"] != "gap"))
        gaps = sorted((g["start"], g["end"]) for g in TRUTH["gap_list"] if g["start"] < b and g["end"] > a)
        self.assertEqual(sorted((e["start"], e["end"]) for e in ev if e["type"] == "gap"), gaps)
        self.assertEqual([e["ts"] for e in ev if e["type"] == "boot"], [TRUTH["boot_ts"][2]])
        want = [e for e in self.events() if a <= e["ts"] < b and e["type"] in ("report", "partial_sample", "note")]
        self.assertEqual([e for e in ev if e["type"] in ("report", "partial_sample", "note")], want)


# ------------------------------------------------- samples / tables / sql / export

class SamplesTest(Base):
    def test_default_limit_order_and_decoding(self):
        doc = self.api("samples")
        self.assertEqual(doc["columns"], mf.COLS)
        self.assertEqual(len(doc["rows"]), 1000)
        self.assertIs(doc["truncated"], True)
        ts = [r["ts"] for r in doc["rows"]]
        self.assertEqual(ts, sorted(ts))
        self.assertEqual(ts[0], TRUTH["first_ts"])
        raw = query(FIX, "SELECT * FROM sample ORDER BY ts LIMIT 1000")
        for i in (0, 1, 500, 999):
            for k in mf.COLS:
                want = json.loads(raw[i][k]) if k in mf.JSON_COLS and raw[i][k] is not None else raw[i][k]
                self.assertEqual(doc["rows"][i][k], want, k)

    def test_desc_limit_cols(self):
        doc = self.api("samples", "--order", "desc", "--limit", "5", "--cols", "ts,mem_used,top_procs,core_ticks")
        self.assertEqual(doc["columns"], ["ts", "mem_used", "top_procs", "core_ticks"])
        self.assertIs(doc["truncated"], True)
        raw = query(FIX, "SELECT ts, mem_used, top_procs, core_ticks FROM sample ORDER BY ts DESC LIMIT 5")
        self.assertEqual([r["ts"] for r in doc["rows"]], [r["ts"] for r in raw])
        self.assertEqual(doc["rows"][0]["ts"], END)
        for got, r in zip(doc["rows"], raw):
            self.assertGreaterEqual(set(got), {"ts", "mem_used", "top_procs", "core_ticks"})
            self.assertEqual(got["top_procs"], json.loads(r["top_procs"]))
            self.assertEqual(got["core_ticks"], json.loads(r["core_ticks"]))

    def test_not_truncated(self):
        doc = self.api("samples", "--since", "2026-11-17", "--cols", "ts")
        n = query(FIX, "SELECT count(*) FROM sample WHERE ts >= ?", (local(2026, 11, 17),))[0][0]
        self.assertEqual(len(doc["rows"]), n)
        self.assertIs(doc["truncated"], False)
        exact = self.api("samples", "--since", "2026-11-17", "--cols", "ts", "--limit", str(n))
        self.assertEqual(len(exact["rows"]), n)
        self.assertIs(exact["truncated"], False)
        big = self.api("samples", "--limit", "100000", "--cols", "ts")
        self.assertEqual(len(big["rows"]), TRUTH["samples"])
        self.assertIs(big["truncated"], False)


class TablesTest(Base):
    def check(self, res, table):
        doc = self.api(res)
        raw = query(FIX, "SELECT * FROM %s ORDER BY ts" % table)
        self.assertEqual(len(doc["rows"]), len(raw))
        self.assertEqual([r["ts"] for r in doc["rows"]], [r["ts"] for r in raw])
        for got, r in zip(doc["rows"], raw):
            self.assertGreaterEqual(set(got), set(r.keys()))
            for k in r.keys():
                if k == "new_reports":      # ruling: decoded to an array
                    self.assertEqual(got[k], json.loads(r[k]))
                else:
                    self.assertEqual(got[k], r[k], k)
        return doc

    def test_daily(self):
        self.assertEqual(len(self.check("daily", "daily")["rows"]), TRUTH["stability"]["daily_rows"])

    def test_smart(self):
        doc = self.check("smart", "smart")
        w = [r["written_bytes"] for r in doc["rows"]]
        self.assertEqual(w, sorted(w))

    def test_notes(self):
        doc = self.check("notes", "note")
        self.assertEqual(len(doc["rows"]), 5)


class SqlTest(Base):
    def test_select(self):
        doc = self.api("sql", "SELECT count(*) AS c, max(ts) AS last FROM sample")
        self.assertEqual(doc["columns"], ["c", "last"])
        self.assertEqual(doc["rows"], [{"c": TRUTH["samples"], "last": END}])
        self.assertIs(doc["truncated"], False)

    def test_with_lowercase_whitespace_and_trailing_semicolon(self):
        doc = self.api("sql", "WITH t AS (SELECT ts FROM note ORDER BY ts) SELECT count(*) AS n FROM t")
        self.assertEqual(doc["rows"], [{"n": 5}])
        doc = self.api("sql", "  \n select ts, text from note order by ts desc limit 2 ; ")
        self.assertEqual(doc["columns"], ["ts", "text"])
        self.assertEqual(len(doc["rows"]), 2)
        doc = self.api("sql", "/* why */ -- note\nSELECT 7 AS n")     # ruling: leading comments allowed
        self.assertEqual(doc["rows"], [{"n": 7}])
        doc = self.api("sql", "SELECT 'a;b' AS s")           # a semicolon inside a string is not a second statement
        self.assertEqual(doc["rows"], [{"s": "a;b"}])

    def test_limit(self):
        doc = self.api("sql", "SELECT ts FROM sample ORDER BY ts", "--limit", "3")
        self.assertEqual(len(doc["rows"]), 3)
        self.assertIs(doc["truncated"], True)
        self.assertEqual(doc["rows"][0], {"ts": TRUTH["first_ts"]})
        doc = self.api("sql", "SELECT ts FROM note", "--limit", "5")
        self.assertIs(doc["truncated"], False)
        doc = self.api("sql", "SELECT ts FROM sample")       # default limit is 10000, above the fixture's size
        self.assertEqual(len(doc["rows"]), TRUTH["samples"])
        self.assertIs(doc["truncated"], False)

    def test_default_limit_is_10000(self):
        doc = self.api("sql", "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x < 10050) "
                       "SELECT x FROM c")
        self.assertEqual(len(doc["rows"]), 10000)
        self.assertIs(doc["truncated"], True)

    def test_writes_are_rejected_and_change_nothing(self):
        db = copy_db(FIX, "sql.db")
        d = os.path.dirname(db)
        before = sha(db)
        other = os.path.join(d, "attached.db")
        rejected = [
            "INSERT INTO note VALUES (1, 'x', 'y')",
            "DELETE FROM sample",
            "UPDATE sample SET mem_used = 0",
            "DROP TABLE daily",
            "CREATE TABLE evil (x)",
            "ALTER TABLE note ADD COLUMN extra TEXT",
            "REPLACE INTO note VALUES (1, 'x', 'y')",
            "PRAGMA journal_mode=WAL",
            "PRAGMA user_version = 5",
            "pragma writable_schema = 1",
            "VACUUM",
            "ATTACH DATABASE '%s' AS other" % other,
            "SELECT 1; DELETE FROM sample",
            "SELECT 1; SELECT 2",
            "SELECT 1;\nDROP TABLE note;",
            "BEGIN; DELETE FROM note; COMMIT",
            "/* SELECT */ DELETE FROM note",
            "-- SELECT\nDELETE FROM note",
            "WITH t AS (SELECT 1) DELETE FROM note",
            "WITH t AS (SELECT 1) INSERT INTO note SELECT 1, 'x', 'y' FROM t",
        ]
        for stmt in rejected:
            with self.subTest(sql=stmt):
                self.api_err("sql", stmt, code="not_read_only")
        doc = self.api("sql", "", rc=(1, 2))            # nothing to run: either code is a clean refusal
        self.assertIn(doc["error"]["code"], ("not_read_only", "bad_argument"))
        self.assertEqual(sha(db), before)
        self.assertEqual(os.listdir(d), ["sql.db"])
        self.assertEqual(query(db, "PRAGMA user_version")[0][0], 0)
        self.assertEqual(query(db, "SELECT count(*) FROM note")[0][0], 5)

    def test_dedup_does_not_steal_a_real_column_name(self):
        doc = self.api("sql", "select 1 a, 2 a, 3 a_2")
        cols = doc["columns"]
        self.assertEqual(len(cols), 3)
        self.assertEqual(len(set(cols)), 3, cols)
        self.assertEqual((cols[0], cols[2]), ("a", "a_2"))      # the real a_2 keeps its name
        self.assertEqual([doc["rows"][0][c] for c in cols], [1, 2, 3])
        doc = self.api("sql", "select 1 a_2, 2 a, 3 a")
        self.assertEqual(len(set(doc["columns"])), 3, doc["columns"])
        self.assertEqual(doc["columns"][:2], ["a_2", "a"])
        self.assertEqual([doc["rows"][0][c] for c in doc["columns"]], [1, 2, 3])

    def test_duplicate_column_names_get_suffixes(self):
        doc = self.api("sql", "SELECT 1 AS a, 2 AS a, 3 AS a, 4 AS b")
        self.assertEqual(doc["columns"], ["a", "a_2", "a_3", "b"])
        self.assertEqual(doc["rows"], [{"a": 1, "a_2": 2, "a_3": 3, "b": 4}])
        doc = self.api("sql", "SELECT s.ts, d.ts FROM sample s JOIN daily d ON d.ts = s.ts ORDER BY 1 LIMIT 2")
        self.assertEqual(doc["columns"], ["ts", "ts_2"])
        for r in doc["rows"]:
            self.assertEqual(r["ts"], r["ts_2"])

    def test_non_finite_numbers_are_null(self):
        doc = self.api("sql", "SELECT 1e999 AS x, -1e999 AS y, 1.5 AS z")
        self.assertEqual(doc["rows"], [{"x": None, "y": None, "z": 1.5}])
        # a non-finite value stored in a sample must not leak into any resource either
        db = make_db(scratch("inf.db"), [S(T0, 1, load1=float("inf"), batt_temp_c=float("-inf"), mem_used=GB),
                                         S(T0 + 300, 1, load1=2.0, batt_temp_c=30.0, mem_used=GB)])
        for args in (["samples"], ["latest"], ["summary"], ["series", "--metrics", "load1,load1:max,batt_temp_c",
                                                           "--bucket", "raw"],
                     ["series", "--metrics", "load1,load1:sum", "--bucket", "1d"]):
            with self.subTest(resource=" ".join(args[:1])):
                self.api(*args, db=db)       # the helper parses strictly

    def test_sql_errors(self):
        for stmt in ("SELECT * FROM no_such_table", "SELECT FROM WHERE", "SELECT no_such_fn(1)"):
            with self.subTest(sql=stmt):
                self.api_err("sql", stmt, code="sql_error")


class ExportTest(Base):
    def export(self, *args, db=None, rc=0):
        return self.run_cli(["api", "export"] + list(args), FIX if db is None else db, rc=rc).stdout

    def test_csv_sample(self):
        a, b = local(2026, 11, 14), local(2026, 11, 16)
        out = self.export("--table", "sample", "--format", "csv", "--since", "2026-11-14", "--until", "2026-11-16")
        rows = list(csv.reader(io.StringIO(out)))
        raw = query(FIX, "SELECT * FROM sample WHERE ts >= ? AND ts < ? ORDER BY ts", (a, b))
        self.assertEqual(rows[0], mf.COLS)
        self.assertEqual(len(rows) - 1, len(raw))
        for line, r in zip(rows[1:], raw):
            rec = dict(zip(rows[0], line))
            self.assertEqual(int(rec["ts"]), r["ts"])
            self.assertEqual(int(rec["mem_used"]), r["mem_used"])
            self.assertEqual(rec["front_app"], r["front_app"])
            self.assertEqual(rec["adapter_w"], "" if r["adapter_w"] is None else str(r["adapter_w"]))
            self.assertEqual(json.loads(rec["top_procs"]), json.loads(r["top_procs"]))
            self.near(float(rec["load1"]), r["load1"])

    def test_csv_all_rows_and_other_tables(self):
        out = self.export("--table", "sample", "--format", "csv")
        rows = list(csv.reader(io.StringIO(out)))
        self.assertEqual(len(rows) - 1, TRUTH["samples"])
        self.assertEqual([int(r[0]) for r in rows[1:]], [r[0] for r in query(FIX, "SELECT ts FROM sample ORDER BY ts")])
        for table, n in (("daily", TRUTH["stability"]["daily_rows"]), ("smart", TRUTH["storage"]["smart_rows"]),
                         ("note", 5)):
            with self.subTest(table=table):
                rows = list(csv.reader(io.StringIO(self.export("--table", table, "--format", "csv"))))
                self.assertEqual(rows[0], [c[1] for c in query(FIX, "PRAGMA table_info(%s)" % table)])
                self.assertEqual(len(rows) - 1, n)

    def test_jsonl(self):
        out = self.export("--table", "smart", "--format", "jsonl")
        lines = [json.loads(x) for x in out.splitlines() if x.strip()]
        raw = [dict(r) for r in query(FIX, "SELECT * FROM smart ORDER BY ts")]
        self.assertEqual(lines, raw)
        out = self.export("--table", "sample", "--format", "jsonl", "--days", "1", db=FRESH)
        lines = [json.loads(x) for x in out.splitlines() if x.strip()]
        self.assertGreater(len(lines), 20)
        since = int(time.time()) - 86400
        for rec in lines:
            self.assertGreaterEqual(set(rec), set(mf.COLS))
            self.assertGreaterEqual(rec["ts"], since - 5)
        out = self.export("--table", "note", "--format", "jsonl")
        self.assertEqual([json.loads(x) for x in out.splitlines() if x.strip()], TRUTH["note_list"])

    def test_export_empty_db(self):
        db = make_db(scratch())
        out = self.export("--table", "sample", "--format", "csv", db=db)
        self.assertEqual(list(csv.reader(io.StringIO(out))), [mf.COLS])
        self.assertEqual(self.export("--table", "daily", "--format", "jsonl", db=db).strip(), "")


class EmptyDbTest(Base):
    def test_every_resource_on_an_empty_db(self):
        db = make_db(scratch("empty.db"))
        before = sha(db)
        self.assertEqual(self.api("series", "--metrics", "mem_used,swapout_bytes", db=db)["points"], [])
        self.assertEqual(self.api("samples", db=db)["rows"], [])
        self.assertIs(self.api("samples", db=db)["truncated"], False)
        for res in ("daily", "smart", "notes"):
            self.assertEqual(self.api(res, db=db)["rows"], [])
        self.assertEqual(self.api("events", db=db)["events"], [])
        self.assertEqual(self.api("procs", "--by", "mem", db=db)["processes"], [])
        self.assertEqual(self.api("procs", "--by", "cpu", db=db)["processes"], [])
        apps = self.api("apps", db=db)
        self.assertEqual(apps["apps"], [])
        self.assertIsNone(apps["present_s"])        # ruling: a total with no data is null
        self.assertEqual(self.api("sql", "SELECT count(*) AS c FROM sample", db=db)["rows"], [{"c": 0}])
        self.assertGreaterEqual(set(self.api("schema", db=db)["tables"]), {"sample", "smart", "daily", "note"})
        self.assertEqual(sha(db), before)


# ---------------------------------------------------------------- write paths

class NoteTest(Base):
    def test_add_with_at_and_source(self):
        db = copy_db(FIX, "note.db")
        n0 = query(db, "SELECT count(*) FROM sample")[0][0]
        self.run_cli(["note", "add", "installed 64 GB build", "--at", "1794000000", "--source", "test"], db)
        rows = self.api("notes", db=db)["rows"]
        self.assertEqual(len(rows), 6)
        self.assertIn({"ts": 1794000000, "text": "installed 64 GB build", "source": "test"}, rows)
        self.assertEqual([r["ts"] for r in rows], sorted(r["ts"] for r in rows))
        ev = self.api("events", "--types", "note", db=db)["events"]
        mine = [e for e in ev if e["ts"] == 1794000000]
        self.assertEqual(len(mine), 1)
        self.assertEqual((mine[0]["type"], mine[0]["text"], mine[0]["source"]), ("note", "installed 64 GB build", "test"))
        self.assertEqual(query(db, "SELECT count(*) FROM sample")[0][0], n0)
        got = self.api("notes", "--since", "1794000000", "--until", "1794000001", db=db)["rows"]
        self.assertEqual([r["text"] for r in got], ["installed 64 GB build"])

    def test_add_defaults_to_now(self):
        db = copy_db(FIX, "note-now.db")
        t = int(time.time())
        self.run_cli(["note", "add", "caf\u00e9 \u2615 \"quoted\", with a comma"], db)
        rows = self.api("notes", "--since", str(t - 5), db=db)["rows"]
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["text"], "caf\u00e9 \u2615 \"quoted\", with a comma")
        self.assertLessEqual(abs(rows[0]["ts"] - t), 10)
        self.assertEqual(rows[0]["source"], "cli")      # ruling: default source
        self.assertIsInstance(rows[0]["ts"], int)

    def test_at_accepts_iso_and_relative(self):
        db = copy_db(FIX, "note-at.db")
        self.run_cli(["note", "add", "iso", "--at", "2026-11-10T14:30"], db)
        self.run_cli(["note", "add", "rel", "--at", "2h"], db)
        rows = {r["text"]: r["ts"] for r in self.api("notes", db=db)["rows"]}
        self.assertEqual(rows["iso"], local(2026, 11, 10, 14, 30))
        self.assertLessEqual(abs(rows["rel"] - (int(time.time()) - 7200)), 10)

    def test_bad_usage(self):
        db = copy_db(FIX, "note-bad.db")
        before = query(db, "SELECT count(*) FROM note")[0][0]
        self.run_cli(["note", "add"], db, rc=2)
        self.run_cli(["note"], db, rc=2)
        self.run_cli(["note", "add", "x", "--at", "whenever"], db, rc=2)
        self.assertEqual(query(db, "SELECT count(*) FROM note")[0][0], before)

    def test_note_in_csv_export(self):
        db = copy_db(FIX, "note-csv.db")
        text = "line with, comma and \"quotes\""
        self.run_cli(["note", "add", text, "--at", "1794000005", "--source", "t"], db)
        out = self.run_cli(["api", "export", "--table", "note", "--format", "csv"], db).stdout
        rows = list(csv.reader(io.StringIO(out)))
        self.assertIn(["1794000005", text, "t"], rows)


class SampleTest(Base):
    def test_sample_adds_exactly_one_row_quickly(self):
        db = copy_db(FRESH, "live.db")     # recent daily/smart rows, so the once-a-day extras are not due
        d = os.path.dirname(db)
        count = lambda t: query(db, "SELECT count(*) FROM %s" % t)[0][0]
        n0, daily0, smart0, notes0 = count("sample"), count("daily"), count("smart"), count("note")
        old = [tuple(r) for r in query(db, "SELECT * FROM sample ORDER BY ts")]
        elapsed = []
        for k in range(3):
            if k:
                time.sleep(1.1)            # ts is the primary key, in whole seconds
            t = time.time()
            p = self.run_cli(["sample"], db, timeout=120)
            elapsed.append(time.time() - t)
            self.assertEqual(p.stdout.strip(), "")
            self.assertEqual(count("sample"), n0 + k + 1, "sample must add exactly one row")
        self.assertLess(min(elapsed), 1.0, "sample took %s s" % ", ".join("%.2f" % e for e in elapsed))
        self.assertEqual((count("daily"), count("smart"), count("note")), (daily0, smart0, notes0))
        self.assertEqual([tuple(r) for r in query(db, "SELECT * FROM sample ORDER BY ts")][:n0], old)
        new = query(db, "SELECT * FROM sample ORDER BY ts DESC LIMIT 1")[0]
        self.assertLess(abs(new["ts"] - time.time()), 30)
        for k in ("boot_ts", "ncpu", "mem_total", "mem_used", "cpu_idle", "core_ticks", "n_ecores", "top_procs",
                  "disk_used", "swapouts"):
            self.assertIsNotNone(new[k], "%s missing in a real sample (errors: %s)" % (k, new["errors"]))
        self.assertEqual(new["mem_total"] % PAGE, 0)
        # the in-process sysctl reads agree with sysctl(8)
        sc = lambda n: subprocess.run(["/usr/sbin/sysctl", "-n", n], capture_output=True, text=True).stdout.strip()
        self.assertEqual(new["ncpu"], int(sc("hw.ncpu")))
        self.assertEqual(new["mem_total"], int(sc("hw.memsize")))
        self.assertEqual(new["n_ecores"], int(sc("hw.perflevel1.logicalcpu")))
        self.assertEqual(new["boot_ts"], int(sc("kern.boottime").split("sec = ")[1].split(",")[0]))
        self.assertIn(new["pressure"], (1, 2, 4))
        self.assertGreaterEqual(new["swap_used"], 0)
        # the second and third samples are an interval with the first, so top_cpu is there
        self.assertIsNotNone(new["top_cpu"], "top_cpu missing on a follow-up sample (errors: %s)" % new["errors"])
        # the sidecar lives next to the DB in use, not in the default directory
        self.assertIn("prev_cpu.json", os.listdir(d))
        self.assertFalse(os.path.exists(os.path.join(FAKE_HOME, ".local", "share", "mac-vitals")),
                         "sample wrote under the default directory although MAC_VITALS_DB was set")
        st = self.api("status", db=db)
        self.assertIs(st["healthy"], True)
        self.assertEqual(st["last_ts"], new["ts"])
        self.assertEqual(self.api("latest", db=db)["sample"]["ts"], new["ts"])

    def test_two_concurrent_samples_never_store_a_partial_row(self):
        db = copy_db(FRESH, "race.db")
        d = os.path.dirname(db)
        e = dict(os.environ, TZ=TZNAME, HOME=FAKE_HOME, MAC_VITALS_DB=db)
        n0 = query(db, "SELECT count(*) FROM sample")[0][0]
        last = query(db, "SELECT max(ts) FROM sample")[0][0]
        for k in range(4):
            if k:
                time.sleep(1.1)
            n = query(db, "SELECT count(*) FROM sample")[0][0]
            procs = [subprocess.Popen([PY, BIN, "sample"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e,
                                      cwd=TMP) for _ in range(2)]
            for p in procs:
                out, err = p.communicate(timeout=120)
                self.assertEqual(p.returncode, 0, "concurrent sample failed: %s" % err.decode()[-600:])
                self.assertNotIn("Traceback", err.decode())
            self.assertIn(query(db, "SELECT count(*) FROM sample")[0][0] - n, (1, 2))
        new = query(db, "SELECT * FROM sample WHERE ts > ? ORDER BY ts", (last,))
        self.assertGreaterEqual(len(new), 4)
        for r in new:
            self.assertIsNone(r["errors"], "partial row from a concurrent sample: %s" % r["errors"])
            for col in ("top_procs", "claude_procs", "nprocs", "mem_used", "core_ticks"):
                self.assertIsNotNone(r[col], col)
        with open(os.path.join(d, "prev_cpu.json")) as fh:
            self.assertIn("procs", json.load(fh))
        self.assertEqual([f for f in os.listdir(d) if "tmp" in f], [], "sidecar temp file left behind")

    def test_a_blocked_reader_does_not_cost_a_sample(self):
        # an export whose consumer is slow holds its read open; the 5-minute sampler must still get its row in
        db = os.path.join(tempfile.mkdtemp(dir=TMP), "busy.db")
        subprocess.run([PY, os.path.join(HERE, "make_fixture.py"), db, "--days", "25", "--seed", "4",
                        "--end", str(int(time.time()) - 60)], check=True, capture_output=True)
        os.remove(db + ".truth.json")
        n0 = query(db, "SELECT count(*) FROM sample")[0][0]
        self.assertGreater(os.path.getsize(db), 3 << 20)
        e = dict(os.environ, TZ=TZNAME, HOME=FAKE_HOME, MAC_VITALS_DB=db)
        reader = subprocess.Popen([PY, BIN, "api", "export", "--table", "sample", "--format", "csv"],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e, cwd=TMP)
        try:
            time.sleep(1.0)                       # nobody reads: the export fills the pipe and blocks
            self.assertIsNone(reader.poll(), "export finished without anyone reading its output")
            t = time.time()
            p = cli(["sample"], db, timeout=60)
            took = time.time() - t
            self.assertEqual(p.returncode, 0, "sample failed while a reader was open: %s" % p.stderr[-500:])
            self.assertNotIn("Traceback", p.stderr)
            self.assertLess(took, 5.0, "sample waited %.1f s behind a reader" % took)
            self.assertEqual(query(db, "SELECT count(*) FROM sample")[0][0], n0 + 1)
            self.assertLess(abs(query(db, "SELECT max(ts) FROM sample")[0][0] - time.time()), 30)
            out, err = reader.communicate(timeout=60)      # now drain it: the export itself still completes
            self.assertEqual(reader.returncode, 0, err.decode()[-500:])
            self.assertIn(len(out.decode().splitlines()) - 1, (n0, n0 + 1))
        finally:
            if reader.poll() is None:
                reader.kill()
                reader.communicate()

    def test_sample_creates_a_missing_db_with_the_full_schema(self):
        db = scratch("new.db")
        self.run_cli(["sample"], db, timeout=180)
        self.assertEqual(query(db, "SELECT count(*) FROM sample")[0][0], 1)
        cols = [c[1] for c in query(db, "PRAGMA table_info(sample)")]
        self.assertEqual(cols[:len(mf.CONTRACT_COLS)], mf.CONTRACT_COLS)
        self.assertEqual([c[1] for c in query(db, "PRAGMA table_info(note)")], ["ts", "text", "source"])
        self.assertEqual(self.api("status", db=db)["samples"], 1)
        self.assertEqual(self.api("schema", db=db)["tables"]["sample"][0]["name"], "ts")


# ------------------------------------------------------------- human commands

class HumanTest(Base):
    def test_report(self):
        db = copy_db(FIX, "report.db")
        for args in ([], ["--since", "2026-11-01", "--until", "2026-11-10"], ["--until", "2026-10-01T12:00"]):
            with self.subTest(args=" ".join(args)):
                out = self.run_cli(["report"] + args, db).stdout
                self.assertGreater(len(out.splitlines()), 10)
                self.assertIn("Memory", out)
        fresh = copy_db(FRESH, "r.db")
        for args in (["--days", "2"], ["--since", "36h"], ["--since", "1d", "--until", "30m"]):
            with self.subTest(args=" ".join(args)):
                self.assertGreater(len(self.run_cli(["report"] + args, fresh).stdout.splitlines()), 10)

    def test_report_with_no_samples_in_range_or_db(self):
        self.run_cli(["report", "--since", str(END + 5000)], copy_db(FIX, "report-empty.db"))
        self.run_cli(["report"], make_db(scratch()))

    def test_report_on_a_corrupt_row_fails_in_one_line(self):
        for col, val in (("mem_used", "garbage"), ("load1", "n/a"), ("cpu_idle", "x")):
            with self.subTest(column=col):
                db = copy_db(FIX, "corrupt.db")
                con = sqlite3.connect(db)
                ts = con.execute("SELECT ts FROM sample ORDER BY ts LIMIT 1 OFFSET 5000").fetchone()[0]
                con.execute("UPDATE sample SET %s = ? WHERE ts = ?" % col, (val, ts))
                con.commit()
                con.close()
                p = cli(["report"], db)
                self.assertNotIn("Traceback", p.stderr + p.stdout)
                if col == "mem_used":       # the ruling's case: a string in a numeric gauge is a failure
                    self.assertNotEqual(p.returncode, 0, "report succeeded on a corrupt row: %s" % p.stdout[:200])
                # other columns: either the value is skipped (exit 0, a full report) or it fails the same way
                if p.returncode != 0:
                    self.assertEqual(len(p.stderr.strip().splitlines()), 1, "stderr: %r" % p.stderr[-600:])
                    self.assertEqual(p.stdout.strip(), "", "partial report printed before the error")
                else:
                    self.assertIn("Memory", p.stdout)
                # the api answers with a clean envelope either way
                doc = self.api("summary", db=db, rc=(0, 1))
                if "error" in doc:
                    self.assertEqual(doc["error"]["code"], "internal")

    def test_report_bad_range_is_bad_usage(self):
        p = self.run_cli(["report", "--since", "notatime"], copy_db(FIX, "report-bad.db"), rc=2)
        self.assertTrue(p.stdout or p.stderr)

    def test_status(self):
        out = self.run_cli(["status"], copy_db(FRESH, "status.db")).stdout
        self.assertIn("samples", out)

    def test_note_help(self):
        for args in (["note", "--help"], ["note", "-h"]):
            with self.subTest(args=" ".join(args)):
                db = copy_db(FIX, "note-help.db")
                p = self.run_cli(args, db)
                self.assertIn("note add", p.stdout + p.stderr)
                self.assertEqual(query(db, "SELECT count(*) FROM note")[0][0], 5)

    def test_report_shows_disk_in_decimal_units(self):
        out = self.run_cli(["report"], copy_db(FIX, "report-units.db")).stdout
        st = TRUTH["storage"]

        def forms(nbytes, base):
            gb, tb = nbytes / float(base ** 3), nbytes / float(base ** 4)
            return {"%.1f GB" % gb, "%.0f GB" % gb, "{:,.0f} GB".format(gb), "{:,.1f} GB".format(gb),
                    "%.1f TB" % tb, "%.2f TB" % tb, "%.3f TB" % tb}
        for label, nbytes in (("used", st["disk_used_last"]), ("total", st["disk_total"])):
            with self.subTest(value=label):
                self.assertTrue(any(f in out for f in forms(nbytes, 1000)),
                                "disk %s (%d bytes) not shown in decimal units:\n%s" % (label, nbytes, out[:3000]))
                binary = forms(nbytes, 1024) - forms(nbytes, 1000)
                self.assertFalse([f for f in binary if f in out], "disk %s shown in binary units" % label)

    def test_help(self):
        for flag in ("help", "--help", "-h"):
            with self.subTest(flag=flag):
                out = self.run_cli([flag], FIX).stdout
                for word in ("sample", "report", "status", "tui", "note", "api"):
                    self.assertIn(word, out)

    def test_unknown_command_is_bad_usage(self):
        self.run_cli(["frobnicate"], FIX, rc=2)

    def test_tui_execs_the_sibling_and_passes_args(self):
        d = tempfile.mkdtemp(dir=TMP)
        main = os.path.join(d, "mac-vitals")
        shutil.copyfile(BIN, main)
        os.chmod(main, 0o755)
        stub = os.path.join(d, "mac-vitals-tui")
        with open(stub, "w") as fh:
            fh.write("#!/bin/sh\necho \"TUI-STUB db=$MAC_VITALS_DB args=$*\"\n")
        os.chmod(stub, 0o755)
        e = dict(os.environ, TZ=TZNAME, HOME=FAKE_HOME, MAC_VITALS_DB=FIX, PATH="/usr/bin:/bin")
        p = subprocess.run([PY, main, "tui", "--days", "3", "--foo"], capture_output=True, text=True, env=e,
                           timeout=30)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(p.stdout.strip(), "TUI-STUB db=%s args=--days 3 --foo" % FIX)
        # sibling absent: found on PATH instead
        other = tempfile.mkdtemp(dir=TMP)
        shutil.move(stub, os.path.join(other, "mac-vitals-tui"))
        e["PATH"] = other + ":/usr/bin:/bin"
        p = subprocess.run([PY, main, "tui", "x"], capture_output=True, text=True, env=e, timeout=30)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(p.stdout.strip(), "TUI-STUB db=%s args=x" % FIX)


class NoOrphansTest(Base):
    def test_killing_summary_leaves_no_child_processes(self):
        e = dict(os.environ, TZ=TZNAME, HOME=FAKE_HOME, MAC_VITALS_DB=FIX)
        for delay in (0.05, 0.15, 0.3):
            with self.subTest(delay=delay):
                p = subprocess.Popen([PY, BIN, "api", "summary"], stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL, env=e, cwd=TMP, start_new_session=True)
                pgid = p.pid          # its own session and process group: any child lands in it
                try:
                    time.sleep(delay)
                    p.kill()
                    p.wait(timeout=10)
                    time.sleep(0.3)
                    try:
                        os.killpg(pgid, 0)
                        alive = True
                    except ProcessLookupError:
                        alive = False
                    if alive:
                        left = subprocess.run(["/bin/ps", "-o", "pid=,command=", "-g", str(pgid)],
                                              capture_output=True, text=True).stdout
                        self.fail("processes left in the killed summary's group:\n%s" % left)
                finally:
                    try:
                        os.killpg(pgid, 9)
                    except OSError:
                        pass


class FixtureSelfTest(unittest.TestCase):
    """The generator itself: deterministic, and it contains what its docstring promises."""

    def test_deterministic(self):
        a, b = os.path.join(TMP, "det-a.db"), os.path.join(TMP, "det-b.db")
        gen = os.path.join(HERE, "make_fixture.py")
        for path in (a, b):
            p = subprocess.run([PY, gen, path, "--days", "12", "--seed", "5", "--end", str(END)],
                               capture_output=True, text=True, env=dict(os.environ, TZ="Asia/Tokyo"))
            self.assertEqual(p.returncode, 0, p.stderr)
            self.assertEqual(len(p.stdout.strip().splitlines()), 1)
        dump = lambda path: "\n".join(sqlite3.connect(path).iterdump())
        self.assertEqual(dump(a), dump(b))
        with open(a + ".truth.json") as fa, open(b + ".truth.json") as fb:
            self.assertEqual(fa.read(), fb.read())
        c = os.path.join(TMP, "det-c.db")
        subprocess.run([PY, gen, c, "--days", "12", "--seed", "6", "--end", str(END)], check=True,
                       capture_output=True)
        self.assertNotEqual(dump(a), dump(c))

    def test_unused_accumulators_would_change_power(self):
        # guard: reading the battery term from batt_power_acc would move power_w by about 25 W
        rows = query(FIX, "SELECT * FROM sample WHERE batt_power_acc_n IS NOT NULL ORDER BY ts")
        off = n = 0
        for a, b in zip(rows, rows[1:]):
            dt = b["ts"] - a["ts"]
            if a["boot_ts"] == b["boot_ts"] and 0 < dt <= 900 and a["on_ac"] == 1 and b["on_ac"] == 1 \
                    and a["batt_ma"] is not None and b["batt_ma"] is not None \
                    and b["batt_power_acc_n"] > a["batt_power_acc_n"]:
                alt = (b["batt_power_acc"] - a["batt_power_acc"]) / float(b["batt_power_acc_n"] - a["batt_power_acc_n"])
                real = (a["batt_mv"] * a["batt_ma"] + b["batt_mv"] * b["batt_ma"]) / 2.0 / 1000.0
                n += 1
                off += alt / 1000.0 - real / 1000.0 > 5.0
        self.assertGreater(n, 4000)
        self.assertGreater(off, 0.95 * n)
        self.assertGreater(query(FIX, "SELECT max(batt_dis_acc_n) FROM sample")[0][0], 0)

    def test_contents(self):
        t = TRUTH
        self.assertEqual(t["last_ts"], END)
        self.assertGreater(t["samples"], 8000)
        self.assertEqual(t["boots"], 7)
        self.assertGreater(t["gaps"], 100)
        self.assertEqual(t["partial_samples"], 10)
        self.assertGreater(t["v1_samples"], 1000)
        self.assertGreater(t["cpu"]["p_over_8_intervals"], 10)
        self.assertLess(t["cpu"]["busy_cores"]["p50"], 4)
        self.assertGreater(t["memory"]["used"]["min"], 20 * GB)
        self.assertLess(t["memory"]["used"]["max"], 45 * GB)
        self.assertGreater(t["memory"]["swap_used"]["max"], 6 * GB)
        self.assertEqual(sorted(t["stability"]["report_kinds"]), ["crash", "diag", "jetsam", "other", "panic", "stall"])
        rows = query(FIX, "SELECT * FROM sample ORDER BY ts")
        self.assertEqual([c[1] for c in query(FIX, "PRAGMA table_info(sample)")], mf.COLS)
        for a, b in zip(rows, rows[1:]):
            if a["boot_ts"] != b["boot_ts"] or b["ts"] - a["ts"] > 900:
                self.assertIsNone(b["top_cpu"])
            if a["boot_ts"] != b["boot_ts"]:      # every cumulative counter restarts at a boot
                for k in ("swapouts", "io_written", "io_read", "net_in", "power_acc", "power_acc_n", "pageins",
                          "power_in_acc", "power_in_acc_n", "batt_power_acc", "batt_power_acc_n"):
                    if a[k] is not None and b[k] is not None:
                        self.assertLess(b[k], a[k], k)
        for r in rows:
            if r["mem_used"] is not None:
                self.assertEqual(r["mem_used"], r["mem_app"] + r["mem_wired"] + r["mem_compressed"])
        smart = query(FIX, "SELECT * FROM smart ORDER BY ts")
        for a, b in zip(smart, smart[1:]):
            self.assertGreaterEqual(b["written_bytes"], a["written_bytes"])
            self.assertGreaterEqual(b["read_bytes"], a["read_bytes"])
        for r in query(FIX, "SELECT * FROM daily"):
            kinds = [mf.report_kind(n) for n in json.loads(r["new_reports"])]
            self.assertEqual((r["panics"], r["jetsams"], r["crashes"], r["resource_diags"], r["shutdown_stalls"]),
                             tuple(kinds.count(k) for k in ("panic", "jetsam", "crash", "diag", "stall")))


if __name__ == "__main__":
    unittest.main()
