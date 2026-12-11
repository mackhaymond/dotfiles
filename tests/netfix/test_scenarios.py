"""netfix end to end against shimmed tools: the healthy Mac, one scenario per
verdict code (scenarios.FAULTS), the 8 Dec 2026 incident and its capture.

Each fault is run three ways, and each run is shared by the tests that read it:
  --check            → exit 1, the verdict, the "why", the would-try list, a
                       report, and no state-changing tool call at all
  --dry-run --yes    → the fix ladder in priority order, no sudo, no real change
  --dry-run (no tty) → confirm() says no: the disruptive steps are skipped

    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/netfix -v
    NFT_ONLY=DHCP_REPLIES_DROPPED,HTTP_TLS /usr/bin/python3 -m unittest test_scenarios   # a subset
"""
import os
import re
import unittest

import nft
import scenarios as S

_RUNS = {}


def run(scen, mode):
    key = (scen.name, mode)
    if key not in _RUNS:
        if mode == "check":
            _RUNS[key] = nft.run(scen, "--check", dryrun=False)
        elif mode == "yes":
            _RUNS[key] = nft.run(scen, assume="yes")
        elif mode == "no":
            _RUNS[key] = nft.run(scen)
        elif mode == "fix-check-v":
            _RUNS[key] = nft.run(scen, "--check", "-v", dryrun=False)
    return _RUNS[key]


ONLY = [c for c in os.environ.get("NFT_ONLY", "").split(",") if c]
JOBS = int(os.environ.get("NFT_JOBS", "2"))


def setUpModule():
    """Start every run the tests will read, JOBS at a time (each is a subprocess)."""
    from concurrent.futures import ThreadPoolExecutor
    todo = [(S.HEALTHY, "fix-check-v"), (S.HEALTHY, "yes")]
    for f in S.FAULTS:
        if not ONLY or f["code"] in ONLY or f.get("id") in ONLY:
            todo += [(f["scen"], m) for m in ("check", "yes", "no")]
    with ThreadPoolExecutor(max_workers=JOBS) as ex:
        list(ex.map(lambda a: run(*a), todo))


class Healthy(unittest.TestCase):
    def test_check_passes(self):
        r = run(S.HEALTHY, "fix-check-v")
        self.assertEqual(r.rc, 0, r.describe())
        self.assertIn("everything works", r.out, r.describe())
        self.assertEqual(r.first_verdict(), "", r.describe())

    def test_all_tools_were_shimmed(self):
        r = run(S.HEALTHY, "fix-check-v")
        self.assertGreater(len(r.calls()), 20, "the shims saw almost nothing: is NETFIX_PATH_PREPEND honoured?" + r.describe())
        self.assertEqual(r.unmatched(), [], "harness gap: calls with no fixture" + r.describe())

    def test_check_changes_nothing(self):
        r = run(S.HEALTHY, "fix-check-v")
        self.assertEqual(nft.mutating_calls(r), [])
        self.assertEqual(nft.sudo_calls(r), [])

    def test_check_never_calls_sudo(self):
        # The driver's start-up probe `sudo -n true` (sets NETFIX_SUDO_CACHED,
        # never prompts) is the only sudo; with sudo not cached, no check
        # may run sudo at all, not even `sudo -n`.
        r = run(S.HEALTHY, "fix-check-v")
        calls = [" ".join(c["argv"]) for c in r.calls("sudo")]
        self.assertEqual(calls[1:], [], "a check ran sudo")
        self.assertIn(calls[:1], ([], ["-n true"]))

    def test_healthy_check_is_quick(self):
        r = run(S.HEALTHY, "fix-check-v")
        self.assertLess(r.elapsed, 25, "healthy --check took %.1f s against instant shims" % r.elapsed)

    def test_fix_mode_does_nothing_when_healthy(self):
        r = run(S.HEALTHY, "yes")
        self.assertEqual(r.rc, 0, r.describe())
        self.assertEqual(r.dryrun_lines(), [], r.describe())
        self.assertEqual(r.fix_headers(), [], r.describe())

    def test_no_report_when_healthy(self):
        self.assertEqual(run(S.HEALTHY, "fix-check-v").reports(), [])

    def test_report_flag_writes_report(self):
        r = nft.run(S.HEALTHY, "--check", "--report", dryrun=False)
        self.assertEqual(r.rc, 0, r.describe())
        rep = r.report()
        self.assertIn("Verdict: healthy", rep)
        self.assertIn("── transcript", rep)
        self.assertIn("── facts", rep)
        self.assertRegex(rep, r"(?m)^ipv4=10\.20\.3\.37$")
        self.assertRegex(rep, r"(?m)^gateway=10\.20\.2\.1$")
        for ev in nft.registry()["evidence"]:
            self.assertIn("── " + ev["title"], rep, "evidence section missing")
        self.assertEqual(nft.mutating_calls(r), [], "evidence collection changed state")

    def test_force_dry_run_runs_generic_fixes(self):
        r = nft.run(S.HEALTHY, "--force", assume="yes")
        anys = [f["desc"] for f in nft.ladder("ANY")]
        self.assertEqual(r.fix_headers()[:len(anys)], anys, r.describe())
        self.assertEqual(nft.sudo_calls(r), [])
        self.assertEqual(nft.mutating_calls(r), [])


class CLI(unittest.TestCase):
    def test_list_lists_everything(self):
        r = nft.run(S.HEALTHY, "--list", dryrun=False)
        self.assertEqual(r.rc, 0, r.describe())
        reg = nft.registry()
        for c in reg["checks"]:
            self.assertRegex(r.out, r"(?m)^\s+%d\s+%s\s" % (c["order"], re.escape(c["name"])))
        for f in reg["fixes"]:
            self.assertRegex(r.out, r"(?m)^\s+%s\s+%d\s+%s$" % (re.escape(f["code"]), f["prio"], re.escape(f["desc"])))
        for c in reg["commands"]:
            self.assertRegex(r.out, r"(?m)^\s+--%s\s" % re.escape(c["name"]))
        self.assertEqual(r.calls(), [], "--list ran tools")

    def test_unknown_option(self):
        r = nft.run(S.HEALTHY, "--no-such-thing", dryrun=False)
        self.assertEqual(r.rc, 2)

    def test_help(self):
        r = nft.run(S.HEALTHY, "--help", dryrun=False)
        self.assertEqual(r.rc, 0)
        self.assertIn("--check", r.out)

    def test_history_lists_reports(self):
        f = S.FAULTS[0]
        r = run(f["scen"], "check")
        self.assertTrue(r.reports())


class Incident3(unittest.TestCase):
    """8 Dec 2026: 169.254 address; router answers every Discover; Mac ignores."""

    def test_pcap_command_on_real_capture(self):
        pcap = os.path.join(nft.FIXTURES, "wtf_12-8-26.pcapng")
        r = nft.run(S.HEALTHY, "--pcap", pcap, dryrun=False)
        self.assertIn("DHCP_REPLIES_DROPPED", r.out + r.err, r.describe())
        self.assertIn("10.20.3.37", r.out, r.describe())
        self.assertRegex(r.out, r"(?i)02:00:5e:00:00:fe|10\.20\.2\.1", r.describe())
        self.assertEqual(nft.mutating_calls(r), [])

    def test_pcap_command_with_mac(self):
        pcap = os.path.join(nft.FIXTURES, "wtf_12-8-26.pcapng")
        r = nft.run(S.HEALTHY, "--pcap", pcap, "--mac", "02:00:5e:00:00:01", dryrun=False)
        self.assertIn("DHCP_REPLIES_DROPPED", r.out + r.err, r.describe())

    def test_pcap_command_synthetic(self):
        for name, code in [("ok", "DHCP_OK"), ("no_offer", "DHCP_NO_OFFER"), ("nak", "DHCP_NAK"),
                           ("conflict", "DHCP_IP_CONFLICT"), ("ack_ignored", "DHCP_REPLIES_DROPPED"),
                           ("late_rediscover", "DHCP_OK")]:
            with self.subTest(pcap=name):
                r = nft.run(S.HEALTHY, "--pcap", os.path.join(nft.FIXTURES, "dhcp", name + ".pcap"), dryrun=False)
                self.assertIn(code, r.out + r.err, r.describe())

    def test_not_blamed_on_router(self):
        r = run(S.INCIDENT3, "check")
        self.assertEqual(r.first_verdict(), "DHCP_REPLIES_DROPPED", r.describe())
        self.assertNotRegex(r.broken_line(), r"(?i)reboot the router|router is down|router.*(dead|hung)")

    def test_ladder_order(self):
        r = run(S.INCIDENT3, "yes")
        h = r.fix_headers()
        # AdGuard (prime suspect, 18) before the Wi-Fi toggle (20); Cisco 35; static 40.
        want = [r"(?i)^renew", r"(?i)release and renew", r"(?i)adguard", r"(?i)wi-?fi off and on|toggle",
                r"(?i)cisco", r"(?i)static IP"]
        pos = []
        for w in want:
            idx = [i for i, x in enumerate(h) if re.search(w, x)]
            self.assertTrue(idx, "no fix matching %r in the ladder %r" % (w, h))
            pos.append(idx[0])
        self.assertEqual(pos, sorted(pos), "ladder out of order: %r" % h)

    def test_static_needs_confirm(self):
        yes = "\n".join(run(S.INCIDENT3, "yes").dryrun_lines())
        no = "\n".join(run(S.INCIDENT3, "no").dryrun_lines())
        self.assertRegex(yes, r"networksetup -setmanual Wi-Fi 10\.20\.3\.37 255\.255\.254\.0 10\.20\.2\.1")
        self.assertNotRegex(no, r"-setmanual")

    def test_restart_adguard_in_dry_run(self):
        yes = "\n".join(run(S.INCIDENT3, "yes").dryrun_lines())
        self.assertRegex(yes, r"(?i)adguard")

    def test_postmortem_overnight(self):
        scen = S.HEALTHY.override("incident3-postmortem", rules={
            "log": [R_ for R_ in [S.R(r"configd", file=S.I3 + "configd_overnight.log")]],
        })
        r = nft.run(scen, "--postmortem", "2026-12-08 00:20 to 2026-12-08 08:20", dryrun=False, timeout=240)
        self.assertNotEqual(r.rc, "TIMEOUT", r.describe())
        self.assertRegex(r.out, r"no server", r.describe())
        self.assertRegex(r.out, r"169\.254\.13\.155", r.describe())
        self.assertEqual(nft.mutating_calls(r), [])


def _make_fault_tests(f):
    code, scen = f["code"], f["scen"]

    def t_check(self):
        r = run(scen, "check")
        self.assertEqual(r.rc, 1, r.describe())
        self.assertEqual(r.first_verdict(), code, r.describe())
        for w in f["why"]:
            self.assertRegex(r.broken_line(), w, r.describe())
        self.assertEqual(r.dryrun_lines(), [])
        self.assertEqual(nft.mutating_calls(r), [], "check mode changed state")
        self.assertEqual(nft.sudo_calls(r), [])
        would = re.findall(r"(?m)^  • (.*)$", r.out.split("Fixes netfix would try:")[-1].split("collecting evidence")[0])
        self.assertEqual(would, [x["desc"] for x in nft.ladder(code)], r.describe())

    def t_report(self):
        r = run(scen, "check")
        rep = r.report()
        self.assertTrue(rep, "no report written" + r.describe())
        self.assertIn("Verdict: " + code, rep)
        self.assertIn("── transcript", rep)
        self.assertIn("VERDICT " + code, rep)
        self.assertIn("── facts", rep)
        if f.get("facts", True):
            self.assertRegex(rep, r"(?m)^\w+=", "no facts in the report")

    def t_ladder(self):
        r = run(scen, "yes")
        self.assertEqual(r.rc, 1, "dry run claims it fixed something" + r.describe())
        self.assertEqual(r.first_verdict(), code, r.describe())
        want = [x["desc"] for x in nft.ladder(code)]
        got = [h for h in r.fix_headers() if h in want]
        self.assertEqual(got, want[:len(got)], r.describe())
        self.assertEqual(got, want, "not every fix was tried" + r.describe())
        self.assertEqual(nft.sudo_calls(r), [], "dry run ran sudo")
        self.assertEqual(nft.mutating_calls(r), [], "dry run changed state")
        lad = {x["func"]: x["desc"] for x in nft.ladder(code)}
        for fn in f.get("ladder_has", ()):
            self.assertIn(fn, lad, "%s not registered for %s" % (fn, code))
            self.assertIn(lad[fn], r.fix_headers(), r.describe())
        for w in f["yes_only"]:
            self.assertTrue(any(re.search(w, l) for l in r.dryrun_lines()), "missing dry-run step %r%s" % (w, r.describe()))

    def t_confirm_no(self):
        y, n = run(scen, "yes"), run(scen, "no")
        self.assertEqual(n.first_verdict(), code, n.describe())
        self.assertEqual(nft.sudo_calls(n), [])
        self.assertEqual(nft.mutating_calls(n), [])
        self.assertLessEqual(len(n.dryrun_lines()), len(y.dryrun_lines()))
        for w in f["yes_only"]:
            if w in f.get("no_confirm", ()):
                continue   # a restart-level change: runs without asking
            self.assertFalse(any(re.search(w, l) for l in n.dryrun_lines()),
                             "%r ran without confirmation%s" % (w, n.describe()))

    def t_unmatched(self):
        r = run(scen, "check")
        self.assertEqual(r.unmatched(), [], "harness gap" + r.describe())

    tid = f.get("id", code)
    return {"test_%s_1check" % tid: t_check, "test_%s_2report" % tid: t_report,
            "test_%s_3ladder" % tid: t_ladder, "test_%s_4confirm_no" % tid: t_confirm_no,
            "test_%s_5fixtures" % tid: t_unmatched}


class Faults(unittest.TestCase):
    pass


for _f in S.FAULTS:
    if ONLY and _f["code"] not in ONLY and _f.get("id") not in ONLY:
        continue
    for _n, _t in _make_fault_tests(_f).items():
        setattr(Faults, _n, _t)


class NotBlamed(unittest.TestCase):
    """Evidence that looks Mac-side but proves nothing must not blame the Mac."""


def _make_not_blamed_test(n):
    def t(self):
        r = run(n["scen"], "check")
        self.assertNotIn(r.first_verdict(), n["not_codes"], r.describe())
        if n.get("healthy"):
            self.assertEqual(r.rc, 0, r.describe())
            self.assertEqual(r.first_verdict(), "", r.describe())
        for w in n.get("want", ()):
            self.assertRegex(r.out, w, r.describe())
    return t


for _n in S.NOT_BLAMED:
    if ONLY and _n["id"] not in ONLY:
        continue
    setattr(NotBlamed, "test_" + _n["id"].replace("-", "_"), _make_not_blamed_test(_n))


class Coverage(unittest.TestCase):
    def test_every_code_has_a_scenario(self):
        have = {f["code"] for f in S.FAULTS} | set(S.THEORY_ONLY)
        missing = [c for c in nft.known_codes() if c not in have]
        self.assertEqual(missing, [], "verdict codes without a test scenario")


if __name__ == "__main__":
    unittest.main()
