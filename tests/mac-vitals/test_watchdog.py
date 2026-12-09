"""Tests for `mac-vitals watchdog` (the hourly "has the sampler stopped?" alert).

Self-contained: each test builds a tiny scratch DB and points the CLI at it
with MAC_VITALS_DB, which also keeps the watchdog from kicking the real
LaunchAgent. MAC_VITALS_NOTIFY_CMD replaces the real notification with a
script that appends its arguments to a file.

    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/mac-vitals
"""
import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
BIN = os.environ.get("MAC_VITALS_BIN") or os.path.join(HERE, "..", "..", "dot_local", "bin", "executable_mac-vitals")
PY = "/usr/bin/python3"


class Watchdog(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="mv-watchdog-")
        self.db = os.path.join(self.tmp, "v.db")
        self.sent = os.path.join(self.tmp, "sent.txt")
        self.hook = os.path.join(self.tmp, "hook.sh")
        with open(self.hook, "w") as fh:
            fh.write('#!/bin/sh\nprintf "%%s|%%s\\n" "$1" "$2" >> "%s"\n' % self.sent)
        os.chmod(self.hook, 0o755)
        self.state = os.path.join(self.tmp, "watchdog.json")

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def make(self, rows):
        con = sqlite3.connect(self.db)
        con.execute("CREATE TABLE IF NOT EXISTS sample (ts INTEGER PRIMARY KEY, boot_ts INTEGER, errors TEXT)")
        con.execute("DELETE FROM sample")
        con.executemany("INSERT INTO sample (ts, boot_ts, errors) VALUES (?, 1, ?)", rows)
        con.commit()
        con.close()

    def run_dog(self, *args):
        e = dict(os.environ, MAC_VITALS_DB=self.db, MAC_VITALS_NOTIFY_CMD=self.hook, HOME=self.tmp, TZ="America/Los_Angeles")
        t0 = time.time()
        p = subprocess.run([PY, BIN, "watchdog"] + list(args), capture_output=True, text=True, timeout=60, env=e)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertNotIn("Traceback", p.stderr)
        self.assertLess(time.time() - t0, 10, "the watchdog must not wait or kick launchd on a scratch DB")
        return p.stdout.strip()

    def notices(self):
        if not os.path.exists(self.sent):
            return []
        with open(self.sent) as fh:
            return [line.rstrip("\n") for line in fh]

    def test_healthy_is_silent_and_leaves_no_state(self):
        now = int(time.time())
        self.make([(now - 600, None), (now - 300, None), (now - 5, None)])
        self.assertEqual(self.run_dog(), "watchdog: ok")
        self.assertEqual(self.notices(), [])
        self.assertFalse(os.path.exists(self.state))

    def test_stale_notifies_once_then_daily_then_on_recovery(self):
        now = int(time.time())
        self.make([(now - 3 * 3600, None)])
        out = self.run_dog()
        self.assertIn("no sample for 3 hours", out)
        self.assertEqual(len(self.notices()), 1)
        self.assertTrue(self.notices()[0].startswith("mac-vitals stopped recording|no sample for 3 hours"))
        with open(self.state) as fh:
            st = json.load(fh)
        self.assertTrue(st["problem"] and st["notified"] and st["since"])

        self.run_dog()                                   # an hour later: still down, no second alert
        self.assertEqual(len(self.notices()), 1)

        st["notified"] -= 25 * 3600                      # a day later: one reminder
        st["since"] -= 25 * 3600
        with open(self.state, "w") as fh:
            json.dump(st, fh)
        self.run_dog()
        self.assertEqual(len(self.notices()), 2)
        with open(self.state) as fh:
            self.assertEqual(json.load(fh)["since"], st["since"], "the outage start must survive a reminder")

        self.make([(now - 3 * 3600, None), (int(time.time()) - 2, None)])   # recording again
        self.assertEqual(self.run_dog(), "watchdog: ok")
        self.assertEqual(len(self.notices()), 3)
        self.assertTrue(self.notices()[2].startswith("mac-vitals is recording again|It was down for"))
        self.assertFalse(os.path.exists(self.state))
        self.run_dog()
        self.assertEqual(len(self.notices()), 3)

    def test_just_inside_the_stale_limit_is_healthy(self):
        self.make([(int(time.time()) - 20 * 60, None)])
        self.assertEqual(self.run_dog(), "watchdog: ok")
        self.assertEqual(self.notices(), [])

    def test_an_hour_of_partial_samples_notifies(self):
        now = int(time.time())
        self.make([(now - 300 * i - 5, "battery failed: boom") for i in range(12)])
        self.assertIn("missing data", self.run_dog())
        self.assertEqual(len(self.notices()), 1)
        self.assertIn("battery failed: boom", self.notices()[0])

    def test_some_partial_samples_do_not_notify(self):
        now = int(time.time())
        self.make([(now - 300 * i - 5, None if i == 6 else "battery failed: boom") for i in range(12)])
        self.assertEqual(self.run_dog(), "watchdog: ok")
        self.assertEqual(self.notices(), [])

    def test_missing_or_empty_database_notifies(self):
        self.assertIn("cannot read the database", self.run_dog())
        self.assertEqual(len(self.notices()), 1)
        self.make([])
        self.assertIn("no samples have been recorded", self.run_dog())

    def test_dry_run_changes_nothing(self):
        self.make([(int(time.time()) - 3 * 3600, None)])
        out = self.run_dog("--dry-run")
        self.assertIn("no sample for 3 hours", out)
        self.assertIn("would notify", out)
        self.assertEqual(self.notices(), [])
        self.assertFalse(os.path.exists(self.state))

    def test_failed_notification_is_retried_next_run(self):
        with open(self.hook, "w") as fh:
            fh.write("#!/bin/sh\nexit 0\n")
        os.remove(self.hook)                              # the channel is broken
        self.make([(int(time.time()) - 3 * 3600, None)])
        self.run_dog()
        with open(self.hook, "w") as fh:
            fh.write('#!/bin/sh\nprintf "%%s|%%s\\n" "$1" "$2" >> "%s"\n' % self.sent)
        os.chmod(self.hook, 0o755)
        self.run_dog()
        self.assertEqual(len(self.notices()), 1)

    def test_help(self):
        self.assertIn("usage: mac-vitals watchdog [--dry-run | --test]", self.run_dog("--help"))


def load_module():
    """The CLI as a module (its __main__ guard keeps it from running), for the parts a scratch DB can't reach."""
    import importlib.machinery
    import importlib.util
    loader = importlib.machinery.SourceFileLoader("mac_vitals_under_test", BIN)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class Internals(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.mv = load_module()

    def test_sleep_during_the_recheck_is_detected(self):
        # 2026-12-05 08:39: the watchdog ran in a dark wake, the Mac slept during its 45 s wait, and it
        # alerted although the sampler was fine; a run that slept is not judged
        w = self.mv.WATCH_RECHECK_S
        self.assertFalse(self.mv.slept_during(1000, 1000, w + 1))
        self.assertTrue(self.mv.slept_during(1000, 1000, w + 3600), "the wall clock ran on while asleep")
        self.assertTrue(self.mv.slept_during(1000, 2000, w + 1), "a new wake time")
        self.assertFalse(self.mv.slept_during(None, None, w + 1))

    def test_last_wake_is_a_recent_past_time(self):
        w = self.mv.last_wake()
        self.assertIsNotNone(w)
        self.assertLessEqual(w, time.time())
        self.assertGreater(w, time.time() - 400 * 86400)

    def test_sysctls_are_read_in_process(self):
        # sysctl_num/sysctl_time/swap_used fall back to forking sysctl(8); the point is not to need it
        raw = self.mv.sysctl_raw
        self.assertEqual(len(raw("kern.boottime")), 16)
        self.assertEqual(len(raw("kern.waketime")), 16)
        self.assertEqual(len(raw("vm.swapusage")), 32)
        self.assertEqual(len(raw("hw.memsize")), 8)
        for n in ("hw.ncpu", "hw.perflevel1.logicalcpu", "kern.memorystatus_vm_pressure_level"):
            self.assertEqual(len(raw(n)), 4, n)
        with self.assertRaises(OSError):
            raw("no.such.sysctl")
        out = subprocess.run(["/usr/sbin/sysctl", "-n", "vm.swapusage"], capture_output=True, text=True).stdout
        mb = float(out.split("used = ")[1].split("M")[0])
        self.assertAlmostEqual(self.mv.swap_used() / 2 ** 20, mb, delta=1)


if __name__ == "__main__":
    unittest.main()
