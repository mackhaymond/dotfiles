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


class NoReboot(unittest.TestCase):
    """DHCP_REPLIES_DROPPED / MAC_*: the no-reboot rungs, the pre-fix snapshot, healed.log."""

    def _only(self, *ids):
        if ONLY and not any(i in ONLY for i in ids):
            self.skipTest("NFT_ONLY")

    def test_rearm_skipped_after_release_renew(self):
        self._only("DHCP_REPLIES_DROPPED", "DHCP_REPLIES_DROPPED_flapping")
        r = run(S.DHCP_FLAPPING, "yes")
        self.assertIn("restart the DHCP client from scratch (asks first)", r.fix_headers(), r.describe())
        nones = [l for l in r.dryrun_lines() if "ipconfig set en0 NONE" in l]
        self.assertEqual(len(nones), 1, "release+renew and the re-arm both dropped the address" + r.describe())

    def test_rearm_runs_with_an_address(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND, "yes")
        lines = r.dryrun_lines()
        i = [k for k, l in enumerate(lines) if "ipconfig set en0 NONE" in l]
        j = [k for k, l in enumerate(lines) if "ipconfig set en0 DHCP" in l]
        self.assertTrue(i and j and i[0] < j[0], r.describe())

    def test_static_skipped_without_a_reply(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND, "yes")
        self.assertIn("temporary static IP copied from the router's last answer (asks first)", r.fix_headers())
        self.assertFalse([l for l in r.dryrun_lines() if "-setmanual" in l], r.describe())
        # MAC_INBOUND keeps its address: that guard is what stops it here.
        self.assertIn("the Mac still holds an address on en0", r.report(), r.describe())

    def test_ne_reset_not_applicable_without_extensions(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND_NO_NE, "yes")
        self.assertIn("restart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin)", r.fix_headers(), r.describe())
        self.assertFalse([l for l in r.dryrun_lines() if re.search(r"\] restart (com|io)\.\S+ \(launchd ", l)], r.describe())
        self.assertIn("no running network extension with a launchd job", r.report(), r.describe())
        self.assertEqual(r.unmatched(), [], r.describe())

    def test_ne_reset_kickstarts_the_running_job_not_an_idle_old_one(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND, "yes")
        ks = [l for l in r.dryrun_lines() if "kickstart -k system/NetworkExtension.com.adguard" in l]
        self.assertEqual(len(ks), 1, r.describe())
        self.assertIn(".2.20.5.2645", ks[0], r.describe())

    def test_static_copies_the_ring_ack_when_the_address_is_gone(self):
        self._only("MAC_INBOUND_DROPPED", "MAC_INBOUND_DROPPED_ring")
        r = run(S.MAC_ADDR_LOST_RING, "yes")
        self.assertEqual(r.first_verdict(), "MAC_INBOUND_DROPPED", r.describe())
        sm = [l for l in r.dryrun_lines() if "-setmanual" in l]
        self.assertEqual(len(sm), 1, r.describe())
        self.assertRegex(sm[0], r"-setmanual Wi-Fi 10\.20\.3\.37 255\.255\.254\.0 10\.20\.2\.1\s*$", r.describe())

    def test_static_skipped_when_the_address_is_gone_and_nothing_was_captured(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_ADDR_LOST, "yes")
        self.assertEqual(r.first_verdict(), "MAC_INBOUND_DROPPED", r.describe())
        self.assertIn("temporary static IP copied from the router's last answer (asks first)", r.fix_headers(), r.describe())
        self.assertFalse([l for l in r.dryrun_lines() if "-setmanual" in l], r.describe())
        self.assertIn("no answer from the router to this Mac was captured", r.report(), r.describe())
        self.assertNotIn("the Mac still holds an address", r.report(), r.describe())

    def test_no_reboot_rungs_before_the_reboot_tell(self):
        self._only("MAC_INBOUND_DROPPED")
        h = run(S.MAC_INBOUND, "yes").fix_headers()
        last = h.index("last resort: tell you to restart the Mac")
        for d in ("restart configd", "restart every network extension", "take the network interface down"):
            self.assertTrue(any(x.startswith(d) and h.index(x) < last for x in h), "%s not before the reboot tell: %r" % (d, h))

    def test_reboot_tell_is_last_resort(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND, "yes")
        self.assertRegex(r.out, r"(?i)only as a last resort", r.describe())
        self.assertNotRegex(r.out, r"(?i)needed a reboot every time|only a reboot cure|reboot cures it", r.describe())

    def test_prefix_snapshot_in_report(self):
        self._only("MAC_INBOUND_DROPPED")
        rep = run(S.MAC_INBOUND, "yes").report()
        self.assertIn("##### BEFORE the first fix", rep)
        self.assertIn("##### NOW (after the fixes)", rep)
        self.assertRegex(rep, r"taken .* for MAC_INBOUND_DROPPED, before any fix")
        for want in ("### ifconfig -v en0", "### UDP port 68 sockets", "### sysctl net.cfil", "### scutil --nwi",
                     "### IPConfiguration log"):
            self.assertIn(want, rep)

    def test_healed_log_records_the_rung(self):
        self._only("LINK_WIFI_OFF", "healed")
        r = nft.run(S.WIFI_OFF_HEALS, assume="yes", dryrun=False)
        self.assertEqual(r.rc, 0, r.describe())
        self.assertIn("what fixed it: turn Wi-Fi on", r.out, r.describe())
        with open(os.path.join(r.state_dir, "healed.log")) as fh:
            rows = [l.rstrip("\n").split("\t") for l in fh]
        self.assertEqual(len(rows), 1, rows)
        self.assertRegex(rows[0][0], r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d$")
        self.assertEqual(rows[0][1:], ["LINK_WIFI_OFF", "LINK_WIFI_OFF", "link_fix_power_on", "turn Wi-Fi on"])

    def test_no_healed_log_in_dry_run(self):
        self._only("LINK_WIFI_OFF", "healed")
        r = nft.run(S.WIFI_OFF_HEALS, assume="yes")
        self.assertFalse(os.path.exists(os.path.join(r.state_dir, "healed.log")), r.describe())

    def test_postmortem_lists_healed_log(self):
        import subprocess
        import tempfile
        d = tempfile.mkdtemp(prefix="nft-healed-")
        with open(os.path.join(d, "healed.log"), "w") as fh:
            fh.write("2026-12-11 09:14:02\tMAC_INBOUND_DROPPED\tMAC_INBOUND_DROPPED\tdhcp_fix_restart_configd\trestart configd, macOS's network configuration service (asks; admin)\n")
            fh.write("2026-12-12 07:02:40\tMAC_INBOUND_DROPPED\tMAC_PROBES_NOT_SENT\tic_fix_ne_reset\trestart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin)\n")
        p = subprocess.run([nft.BASH, "-c", 'RUN_DIR=$(mktemp -d); STATE_DIR=$1; source "$NETFIX_LIB/common.sh"; '
                            'source "$NETFIX_LIB/90-evidence.sh"; ev_pm_healed', "x", d],
                           capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "NETFIX_LIB": nft.LIB,
                                                                "HOME": d, "TMPDIR": d + "/"}, timeout=30)
        self.assertIn("What fixed it before", p.stdout, p.stderr)
        self.assertIn("2026-12-11 09:14  MAC_INBOUND_DROPPED ← restart configd", p.stdout)
        self.assertNotIn("09:14  MAC_INBOUND_DROPPED ← restart configd, macOS's network configuration service (asks; admin) (by then", p.stdout)
        self.assertIn("2026-12-12 07:02  MAC_INBOUND_DROPPED ← restart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin) (by then MAC_PROBES_NOT_SENT)", p.stdout)

    # ── review round 2 ───────────────────────────────────────────────────────
    def test_static_skipped_while_the_mac_holds_an_address(self):
        self._only("MAC_INBOUND_DROPPED", "MAC_INBOUND_DROPPED_ring")
        r = run(S.MAC_INBOUND_RING, "yes")
        self.assertIn("temporary static IP copied from the router's last answer (asks first)", r.fix_headers(), r.describe())
        self.assertFalse([l for l in r.dryrun_lines() if "-setmanual" in l], r.describe())
        self.assertIn("the Mac still holds an address on en0", r.report(), r.describe())

    def test_rearm_skipped_on_a_manual_service(self):
        self._only("MAC_INBOUND_DROPPED")
        r = run(S.MAC_INBOUND_MANUAL, "yes")
        self.assertEqual(r.first_verdict(), "MAC_INBOUND_DROPPED", r.describe())
        self.assertIn("restart the DHCP client from scratch (asks first)", r.fix_headers(), r.describe())
        self.assertFalse([l for l in r.dryrun_lines() if "ipconfig set en0" in l], r.describe())
        self.assertIn("is set up by hand", r.report(), r.describe())

    def test_shared_rungs_run_once_when_the_code_flips(self):
        self._only("MAC_INBOUND_DROPPED", "MAC_PROBES_NOT_SENT")
        r = run(S.MAC_CODE_FLIPS, "yes")
        self.assertEqual(r.first_verdict(), "MAC_INBOUND_DROPPED", r.describe())
        self.assertRegex(r.out, r"(?m)^Now: .*\[MAC_PROBES_NOT_SENT\]\s*$", r.describe())
        h = r.fix_headers()
        for x in set(h):
            self.assertEqual(h.count(x), 1, "%r ran %d times: %r%s" % (x, h.count(x), h, r.describe()))
        for w in (r"sudo ipconfig set en0 NONE", r"sudo ifconfig en0 down", r"sudo killall -TERM configd",
                  r"kickstart -k system/NetworkExtension\.com\.adguard"):
            self.assertEqual(len([l for l in r.dryrun_lines() if re.search(w, l)]), 1, "%r%s" % (w, r.describe()))
        self.assertIn("last resort: tell you to restart the Mac", h, r.describe())
        self.assertEqual(r.rc, 1, r.describe())

    def test_static_undone_when_it_did_not_help(self):
        self._only("DHCP_REPLIES_DROPPED", "static-undo")
        r = nft.run(S.INCIDENT3_STATIC_FAKE_SUDO, assume="yes", dryrun=False, timeout=420)
        self.assertNotEqual(r.rc, "TIMEOUT", r.describe())
        sudo = [" ".join(c["argv"]) for c in r.calls("sudo")]
        self.assertTrue(any(s.startswith("networksetup -setmanual Wi-Fi 10.20.3.37") for s in sudo), r.describe())
        self.assertIn("networksetup -setdhcp Wi-Fi", sudo, r.describe())
        self.assertIn("temporary static IP didn't bring the network back; undoing it", r.out, r.describe())
        self.assertIn("temporary static IP is undone", r.out, r.describe())
        todo = r.out.split("For you to do:")[-1]
        self.assertNotIn("A TEMPORARY static IP (", todo, r.describe())
        self.assertFalse(os.path.exists(os.path.join(r.state_dir, "static-ip.saved")), r.describe())
        self.assertFalse(os.path.exists(os.path.join(r.state_dir, "healed.log")), r.describe())

    def test_static_kept_when_the_next_fault_is_dns(self):
        self._only("DHCP_REPLIES_DROPPED", "static-undo")
        r = nft.run(S.INCIDENT3_STATIC_THEN_DNS, assume="yes", dryrun=False, timeout=420)
        self.assertNotEqual(r.rc, "TIMEOUT", r.describe())
        sudo = [" ".join(c["argv"]) for c in r.calls("sudo")]
        self.assertTrue(any(s.startswith("networksetup -setmanual Wi-Fi 10.20.3.37") for s in sudo), r.describe())
        self.assertNotIn("networksetup -setdhcp Wi-Fi", sudo, r.describe())
        self.assertNotIn("undoing it", r.out, r.describe())
        self.assertRegex(r.out, r"(?m)^Now: .*\[DNS_BAD_SERVERS\]\s*$", r.describe())
        self.assertIn("keeping the change (dhcp__static_undo)", r.report(), r.describe())
        # The DNS ladder runs next, and the static IP's undo note stays for Mack.
        self.assertTrue([h for h in r.fix_headers() if "DNS" in h], r.describe())
        self.assertIn("A TEMPORARY static IP (", r.out.split("For you to do:")[-1], r.describe())


def _ne_harness(case):
    """ic_fix_ne_reset / _ic_ne_procs with every tool stubbed as a bash function."""
    import subprocess
    import tempfile
    d = tempfile.mkdtemp(prefix="nft-ne-")
    new = {"com.adguard.mac.adguard.network-extension": 24017, "com.cisco.anyconnect.macos.acsockext": 25102,
           "io.tailscale.ipn.macsys.network-extension": 26230}
    if case == "stuck":   # Tailscale's provider ignores the restart: same pid
        new["io.tailscale.ipn.macsys.network-extension"] = 16230
    after = "".join("%d %s\n" % (new[b], S._NE_BIN % (u, b, b)) for _p, u, b in S._NE)
    for name, text in (("before", S.NE_PROCS), ("after", after), ("launchctl", S.LAUNCHCTL_SYSTEM)):
        with open(os.path.join(d, name), "w") as fh:
            fh.write(text)
    script = r'''
set -uo pipefail
RUN_DIR=$(mktemp -d); NETFIX_MODE=fix NETFIX_DRYRUN=0 NETFIX_ASSUME=yes
source "$NETFIX_LIB/common.sh"
for m in "$NETFIX_LIB"/[0-9]*.sh; do source "$m"; done
T=$1
systemextensionsctl() { cat "$NFT_FIXTURES/healthy/sysext.txt"; }
sudo() { [[ $1 == -n ]] && shift; "$@"; }
launchctl() {
  case $1 in
    print) cat "$T/launchctl" ;;
    kickstart) echo "kickstart $*" >> "$T/kicked"; : > "$T/kicked-flag" ;;
  esac
}
pgrep() { if [[ -e $T/kicked-flag ]]; then cat "$T/after"; else cat "$T/before"; fi; }
_ic_ag_pids() { echo 12136; }
_ic_ag_wait_connected() { return 0; }
if [[ $2 == procs ]]; then _ic_ne_procs; exit 0; fi
ic_fix_ne_reset; echo "RC=$?"
cat "$T/kicked" 2>/dev/null
'''
    p = subprocess.run([nft.BASH, "-c", script, "x", d, case], capture_output=True, text=True, timeout=60, env={
        "PATH": "/usr/bin:/bin", "NETFIX_LIB": nft.LIB, "HOME": d, "TMPDIR": d + "/", "NO_COLOR": "1",
        "NFT_FIXTURES": nft.FIXTURES, "NETFIX_NE_WAIT": "2"})
    return p


class NetworkExtensionReset(unittest.TestCase):
    """ic_fix_ne_reset: launchctl kickstart -k per provider, proven by a new pid for each."""

    def test_procs_ignore_processes_that_only_name_the_path(self):
        p = _ne_harness("procs")
        self.assertEqual(p.stdout.split("\n")[:3], ["14017 com.adguard.mac.adguard.network-extension",
                                                    "15102 com.cisco.anyconnect.macos.acsockext",
                                                    "16230 io.tailscale.ipn.macsys.network-extension"], p.stdout + p.stderr)
        self.assertNotRegex(p.stdout, r"\b77[78]\b")

    def test_all_restarted(self):
        p = _ne_harness("ok")
        self.assertIn("RC=0", p.stdout, p.stdout + p.stderr)
        for b, v in S.NE_LABELS.items():
            self.assertIn("kickstart kickstart -k system/NetworkExtension.%s.%s" % (b, v), p.stdout)
        self.assertIn("every network extension runs as a new process", p.stdout)
        self.assertIn("AdGuard protection is back on", p.stdout)

    def test_a_provider_that_keeps_its_pid_is_a_failure(self):
        p = _ne_harness("stuck")
        self.assertIn("RC=3", p.stdout, p.stdout + p.stderr)
        self.assertRegex(p.stdout, r"not restarted after 2 s: io\.tailscale\.ipn\.macsys\.network-extension \(still pid 16230\)")
        self.assertNotIn("runs as a new process", p.stdout)
        self.assertNotIn("AdGuard protection is back on", p.stdout)


class WatchProbe(unittest.TestCase):
    """95-watch: ~12 s into an outage, ignored DHCP answers in the ring save the IPConfiguration log once."""

    def _probe(self, end_ago, last_ipconf=None, last_probe=None):
        import subprocess
        import tempfile
        d = tempfile.mkdtemp(prefix="nft-wprobe-")
        os.makedirs(os.path.join(d, "watch", "ring"))
        with open(os.path.join(d, "watch", "ring", "r-20261210-150300-en0.pcap"), "wb") as fh:
            fh.write(S._ring_now(end_ago=end_ago)())
        with open(os.path.join(d, "watch", "mac"), "w") as fh:
            fh.write("02:00:5e:00:00:01")
        for name, v in (("last-ipconf", last_ipconf), ("last-probe", last_probe)):
            if v:
                with open(os.path.join(d, "watch", name), "w") as fh:
                    fh.write(str(v))
        script = r'''
set -uo pipefail
RUN_DIR=$(mktemp -d); NETFIX_MODE=check
source "$NETFIX_LIB/common.sh"
for m in "$NETFIX_LIB"/20-dhcp.sh "$NETFIX_LIB"/95-watch.sh; do source "$m"; done
log() { echo "2026-12-10 15:20:01.000 Db configd[345:1] [com.apple.IPConfiguration:Server] en0: ignoring ACK (stub)"; }
W_IFC=en0 W_STATE=linklocal W_BAD_SINCE=$(( $(date +%s) - 12 ))
watch__dhcp_probe
echo "IPCONF=$W_IPCONF"
'''
        p = subprocess.run([nft.BASH, "-c", script], capture_output=True, text=True, timeout=60, env={
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "NETFIX_LIB": nft.LIB, "HOME": d, "TMPDIR": d + "/",
            "NETFIX_WATCH_DIR": os.path.join(d, "watch"), "NETFIX_WATCH_NOTIFY": "/bin/echo"})
        return d, p

    def test_ignored_answers_save_the_log_and_notify(self):
        d, p = self._probe(end_ago=10)
        m = re.search(r"IPCONF=(\S+)", p.stdout)
        self.assertTrue(m, p.stdout + p.stderr)
        with open(m.group(1)) as fh:
            text = fh.read()
        self.assertIn("class=DHCP_REPLIES_DROPPED", text)
        self.assertIn("ignoring ACK (stub)", text)
        self.assertIn("ignoring the router's DHCP answers", p.stdout)
        self.assertTrue(os.path.exists(os.path.join(d, "watch", "last-ipconf")))
        # Its own notification stamp: the incident's notification (last-notify) stays free.
        self.assertTrue(os.path.exists(os.path.join(d, "watch", "last-notify-probe")))
        self.assertFalse(os.path.exists(os.path.join(d, "watch", "last-notify")))

    def test_rate_limited(self):
        import time
        d, p = self._probe(end_ago=10, last_ipconf=int(time.time()) - 60)
        self.assertIn("IPCONF=\n", p.stdout, p.stderr)
        self.assertFalse(os.path.isdir(os.path.join(d, "watch", "ipconf")))

    def test_every_attempt_is_rate_limited(self):
        import time
        d, p = self._probe(end_ago=10, last_probe=int(time.time()) - 120)   # a quiet probe 2 min ago
        self.assertIn("IPCONF=\n", p.stdout, p.stderr)
        self.assertFalse(os.path.isdir(os.path.join(d, "watch", "ipconf")))

    def test_nothing_when_the_ring_is_quiet(self):
        d, p = self._probe(end_ago=900)   # the ignored answers are 15+ min old
        self.assertIn("IPCONF=\n", p.stdout, p.stderr)
        self.assertTrue(os.path.exists(os.path.join(d, "watch", "last-probe")), "a quiet probe must stamp last-probe too")


class Coverage(unittest.TestCase):
    def test_every_code_has_a_scenario(self):
        have = {f["code"] for f in S.FAULTS} | set(S.THEORY_ONLY)
        missing = [c for c in nft.known_codes() if c not in have]
        self.assertEqual(missing, [], "verdict codes without a test scenario")


if __name__ == "__main__":
    unittest.main()
