"""Static safety rules for every netfix module (grep/parse based) and the
common.sh helpers. Contract: dot_local/lib/netfix/common.sh header.

    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/netfix -v
"""
import os
import re
import shutil
import subprocess
import time
import unittest

import nft

SHELLCHECK = shutil.which("shellcheck", path="/opt/homebrew/bin:/usr/local/bin:" + os.environ.get("PATH", ""))


def code_lines(path):
    """(lineno, text) with comments stripped and backslash-continued lines joined."""
    with open(path) as fh:
        raw = fh.read().splitlines()
    out, buf, start = [], "", None
    for i, line in enumerate(raw, 1):
        s = line
        if re.match(r"^\s*#", s):
            s = ""
        else:
            s = re.sub(r"(^|\s)#[^'\"]*$", r"\1", s)  # trailing comment without quotes after it
        if start is None:
            start = i
        if s.endswith("\\"):
            buf += s[:-1] + " "
            continue
        buf += s
        out.append((start, buf))
        buf, start = "", None
    if buf:
        out.append((start, buf))
    return out


def strip_strings(s):
    s = re.sub(r'"(\\.|[^"\\])*"', '""', s)
    s = re.sub(r"'[^']*'", "''", s)
    return s


class Modules(unittest.TestCase):
    def setUp(self):
        self.mods = nft.modules()
        self.assertTrue(self.mods, "no modules in %s" % nft.LIB)

    def test_bash_syntax(self):
        for m in self.mods + [os.path.join(nft.LIB, "common.sh"), nft.DRIVER]:
            with self.subTest(module=os.path.basename(m)):
                p = subprocess.run([nft.BASH, "-n", m], capture_output=True, text=True)
                self.assertEqual(p.returncode, 0, p.stderr)

    @unittest.skipUnless(SHELLCHECK, "shellcheck not installed")
    def test_shellcheck(self):
        for m in self.mods:
            with self.subTest(module=os.path.basename(m)):
                p = subprocess.run([SHELLCHECK, "-s", "bash", "-S", "warning", "-x", m],
                                   capture_output=True, text=True, cwd=nft.LIB)
                self.assertEqual(p.returncode, 0, p.stdout + p.stderr)

    def test_no_kill_9(self):
        pat = re.compile(r"\b(kill|pkill|killall)\b[^|;&]*\s-(9|KILL|SIGKILL|s\s+KILL)\b")
        for m in self.mods:
            with open(m) as fh:
                raw = fh.read().splitlines()
            for n, line in code_lines(m):
                # A watchdog escalating TERM->KILL on its OWN child CLI process
                # (tcpdump, a timed-out tool) is allowed when marked on that line.
                if "nf:own-child" in raw[n - 1]:
                    continue
                with self.subTest(at="%s:%d" % (os.path.basename(m), n)):
                    self.assertIsNone(pat.search(strip_strings(line)), line.strip())

    def test_no_absolute_tool_paths(self):
        # Tools by bare name so the PATH shims work (common.sh rule).
        # Only paths in command position count (a comparison like
        # [[ $p != /usr/bin/python3 ]] is fine).
        pat = re.compile(r"(^\s*|[;&|(]\s*|\$\(\s*|\bbg_timeout\s+\S+\s+|\bchange\s+\"\"\s+(sudo\s+)?"
                         r"|\bsudo\s+|\bexec\s+|\bwait_until\s+\S+\s+|\bcommand\s+)"
                         r"/(usr/sbin|sbin|usr/bin|bin|usr/libexec)/[A-Za-z]")
        for m in self.mods:
            for n, line in code_lines(m):
                if pat.search(strip_strings(line)):
                    with self.subTest(at="%s:%d" % (os.path.basename(m), n)):
                        self.fail("absolute tool path: " + line.strip())

    def test_sudo_only_via_change(self):
        # `sudo` as a command only as `change "…" sudo …`; need_sudo before it.
        for m in self.mods:
            for n, line in code_lines(m):
                s = strip_strings(line)
                if not re.search(r"(^|[\s;&|(`])sudo\b", s):
                    continue
                if re.search(r"\bchange\s+(\"\"|''|\$\w+|\"\$\w+\")\s+(bg_timeout\s+\d+\s+)?sudo\b", s):
                    continue
                # Read-only probes that never prompt (the driver itself runs
                # `sudo -n true` to set NETFIX_SUDO_CACHED): `sudo -n true`,
                # `sudo -n pfctl [-a X] -s…`.
                rest = re.sub(r"(^|[\s;&|(`])sudo -n (true\b|pfctl (-a \S+ )?-s\w*)", " ", s)
                if not re.search(r"(^|[\s;&|(`])sudo\b", rest):
                    continue
                with self.subTest(at="%s:%d" % (os.path.basename(m), n)):
                    self.fail("sudo outside change/need_sudo: " + line.strip())

    def test_need_sudo_before_sudo_change(self):
        # A function that runs `change … sudo` must call need_sudo first, or
        # every function that calls it must (one level up).
        for m in self.mods:
            with open(m) as fh:
                text = fh.read()
            funcs = {fm.group(1): fm.group(2)
                     for fm in re.finditer(r"^(\w+)\(\)\s*\{(.*?)^\}", text, re.M | re.S)}
            for name, body in funcs.items():
                # `sudo -n` can't prompt, so it needs no need_sudo.
                first_change = re.search(r"\bchange\s+(\"[^\"]*\"|'[^']*'|\S+)\s+(\\\s*\n\s*)?(bg_timeout\s+\d+\s+)?sudo\b(?! -n\b)", body)
                if not first_change:
                    continue
                ns = re.search(r"\bneed_sudo\b|\bsudo -n true\b", body)   # or only when sudo is already cached
                if ns and ns.start() < first_change.start():
                    continue
                callers = {c: b for c, b in funcs.items() if c != name and re.search(r"\b%s\b" % name, b)}
                ok = bool(callers) and all(
                    re.search(r"\bneed_sudo\b", b) and re.search(r"\bneed_sudo\b", b).start() < re.search(r"\b%s\b" % name, b).start()
                    for b in callers.values())
                with self.subTest(func=name, module=os.path.basename(m)):
                    self.assertTrue(ok, "%s runs `change … sudo` without need_sudo before it (callers: %s)"
                                    % (name, ", ".join(callers) or "none"))

    def test_verdict_codes_known(self):
        known = set(nft.known_codes())
        self.assertGreater(len(known), 40, "couldn't parse common.sh's code list")
        for m in self.mods:
            for n, line in code_lines(m):
                for code in re.findall(r"\bverdict\s+\"?([A-Z][A-Z0-9_]+)\b", line):
                    with self.subTest(at="%s:%d" % (os.path.basename(m), n), code=code):
                        self.assertIn(code, known)

    def test_registry_loads(self):
        reg = nft.registry()
        self.assertEqual(reg["loadfail"], [], reg["stderr"])
        self.assertEqual(reg["stderr"].strip(), "", "sourcing the modules printed errors")

    def test_registered_functions_exist(self):
        reg = nft.registry()
        for kind in ("checks", "fixes", "evidence", "commands"):
            for item in reg[kind]:
                with self.subTest(kind=kind, func=item["func"]):
                    self.assertIn(item["func"], reg["funcs"])

    def test_fix_codes_known(self):
        known = set(nft.known_codes()) | {"ANY"}
        for f in nft.registry()["fixes"]:
            with self.subTest(fix=f["func"], code=f["code"]):
                self.assertIn(f["code"], known)

    def test_check_orders_unique(self):
        seen = {}
        for c in nft.registry()["checks"]:
            with self.subTest(check=c["name"]):
                self.assertNotIn(c["order"], seen, "order %d used by %s and %s" % (c["order"], seen.get(c["order"]), c["func"]))
            seen[c["order"]] = c["func"]

    def test_every_code_raised_by_some_module(self):
        # Coverage of the contract: each listed code appears in some module's
        # code (verdict CODE, or a classifier that feeds `verdict "$code"`).
        # The scenario tests prove each one fires at run time.
        text = "\n".join(l for m in self.mods for _, l in code_lines(m))
        missing = [c for c in nft.known_codes() if not re.search(r"\b%s\b" % c, text)]
        self.assertEqual(missing, [], "listed in common.sh but no module raises them")

    def test_every_code_has_a_fix(self):
        codes = {f["code"] for f in nft.registry()["fixes"]}
        missing = [c for c in nft.known_codes() if c not in codes]
        self.assertEqual(missing, [], "verdict codes with no fix registered")


class CommonHelpers(unittest.TestCase):
    def sh(self, body, timeout=30):
        script = 'set -uo pipefail; RUN_DIR=$(mktemp -d); source "%s/common.sh"; %s' % (nft.LIB, body)
        t0 = time.time()
        p = subprocess.run([nft.BASH, "-c", script], capture_output=True, text=True, timeout=timeout,
                           env={"PATH": "/usr/bin:/bin", "HOME": "/tmp", "NO_COLOR": "1"})
        return p, time.time() - t0

    def test_bg_timeout_fast_command_returns_fast(self):
        p, dt = self.sh('x=$(bg_timeout 5 echo hi); echo "[$x]"')
        self.assertIn("[hi]", p.stdout)
        self.assertLess(dt, 1.5, "$(bg_timeout 5 echo hi) waited for the timeout")

    def test_bg_timeout_times_out_with_124(self):
        p, dt = self.sh('bg_timeout 1 sleep 5; echo "rc=$?"')
        self.assertIn("rc=124", p.stdout)
        self.assertLess(dt, 4)

    def test_bg_timeout_passes_status(self):
        p, _ = self.sh('bg_timeout 3 sh -c "exit 7"; echo "rc=$?"')
        self.assertIn("rc=7", p.stdout)

    def test_change_refuses_in_check_mode(self):
        p, _ = self.sh('NETFIX_MODE=check; change "touch it" touch "$RUN_DIR/x"; echo "rc=$?"; ls "$RUN_DIR"')
        self.assertIn("rc=1", p.stdout)
        self.assertNotIn("\nx\n", "\n" + p.stdout)

    def test_change_dry_run_prints(self):
        p, _ = self.sh('NETFIX_MODE=fix NETFIX_DRYRUN=1; change "touch it" touch "$RUN_DIR/x"; echo "rc=$?"; [[ -e $RUN_DIR/x ]] && echo EXISTS')
        self.assertIn("[dry-run] touch it: touch", p.stdout)
        self.assertIn("rc=0", p.stdout)
        self.assertNotIn("EXISTS", p.stdout)

    def test_confirm_assume(self):
        p, _ = self.sh('NETFIX_ASSUME=yes; confirm "q" && echo Y; NETFIX_ASSUME=no; confirm "q" || echo N; NETFIX_ASSUME=; confirm "q" </dev/null || echo N2')
        self.assertEqual(p.stdout.split(), ["Y", "N", "N2"])


if __name__ == "__main__":
    unittest.main()
