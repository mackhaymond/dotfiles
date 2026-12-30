"""Tests of the two LaunchAgent scripts, run in a temp home with a fake
`launchctl` first on PATH. The real launchctl is never called.

What matters most: core-services must never stop or reload a loaded service.
"""
import os
import plistlib
import re
import subprocess
import tempfile
import unittest

from support import REPO

LABELS = ["com.mackhaymond." + n for n in ("cswap-auto", "tmux-mcp", "tmux-pty-mcp")]
NEEDED = (".local/bin/cswap", ".bun/bin/bun", "code/tmux-mcp/src/server.ts", "code/tmux-pty-mcp/src/server.ts")
FAKE = """#!/bin/bash
echo "$*" >>"$FAKE_DIR/calls"
label=${2##*/}; label=${label%.plist}
case $1 in
    print) [ -e "$FAKE_DIR/broken" ] && exit 112; [ -e "$FAKE_DIR/loaded/$label" ] || exit 113 ;;
    bootstrap) label=${3##*/}; touch "$FAKE_DIR/loaded/${label%.plist}" ;;
    bootout) rm "$FAKE_DIR/loaded/$label" ;;
esac
"""


def render(name, home):
    """The template as chezmoi renders it on a Mac; just the forms these use."""
    with open(os.path.join(REPO, ".chezmoiscripts", name), encoding="utf-8") as f:
        text = f.read()
    text = re.sub(r'\n\{\{- if ne \.chezmoi\.os "darwin" \}\}.*?\{\{- end \}\}', "", text, flags=re.S)
    text = re.sub(r'\{\{ joinPath \.chezmoi\.homeDir "([^"]+)" \| quote \}\}', r'"%s/\1"' % home, text)
    text = text.replace("{{ .chezmoi.homeDir | quote }}", '"%s"' % home)
    text = text.replace("{{ .chezmoi.homeDir }}", home).replace("{{ .homebrew_prefix }}", "/opt/homebrew")
    assert "{{" not in text, "a template form this test does not render"
    return text


class Scripts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = os.path.join(tmp.name, "home")
        self.fake = os.path.join(tmp.name, "fake")
        self.agents = os.path.join(self.home, "Library/LaunchAgents")
        os.makedirs(os.path.join(self.fake, "loaded"))
        os.makedirs(self.home)
        launchctl = os.path.join(self.fake, "launchctl")
        with open(launchctl, "w") as f:
            f.write(FAKE)
        os.chmod(launchctl, 0o755)

    def run_script(self, name, code=0):
        """(output, the launchctl verbs other than print)."""
        calls = os.path.join(self.fake, "calls")
        open(calls, "w").close()
        env = {"PATH": self.fake + ":/usr/bin:/bin", "FAKE_DIR": self.fake, "HOME": self.home}
        p = subprocess.run(["/bin/bash"], input=render(name, self.home).encode(), env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(p.returncode, code, p.stdout.decode())
        with open(calls) as f:
            return p.stdout.decode(), [l.split()[0] for l in f if not l.startswith("print ")]

    def core(self, code=0):
        return self.run_script("run_onchange_after_core-services-launchagents.sh.tmpl", code)

    def test_core_does_nothing_when_launchctl_cannot_say(self):
        self.add_programs()
        open(os.path.join(self.fake, "broken"), "w").close()
        out, verbs = self.core(code=1)
        self.assertEqual((verbs, out.count("left alone")), ([], 3))
        self.assertFalse(os.path.exists(self.agents))

    def add_programs(self):
        for path in NEEDED:
            path = os.path.join(self.home, path)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            open(path, "w").close()

    def plist(self, label):
        return os.path.join(self.agents, label + ".plist")

    def edit(self, label, change, **how):
        with open(self.plist(label), "rb") as f:
            data = plistlib.load(f)
        change(data)
        with open(self.plist(label), "wb") as f:
            plistlib.dump(data, f, **how)

    def snapshot(self):
        return {n: (os.stat(self.plist(n[:-6])).st_mtime_ns, os.stat(self.plist(n[:-6])).st_ino)
                for n in os.listdir(self.agents)}

    def test_core_fresh_mac_loads_all_three_then_does_nothing(self):
        self.add_programs()
        _, verbs = self.core()
        self.assertEqual(verbs, ["bootstrap"] * 3)
        for label in LABELS:
            with open(self.plist(label), "rb") as f:
                self.assertEqual(plistlib.load(f)["Label"], label)
        before = self.snapshot()
        out, verbs = self.core()
        self.assertEqual((verbs, self.snapshot()), ([], before))
        self.assertEqual(out.count("up to date and loaded"), 3)

    def test_core_compares_parsed_plists_not_bytes(self):
        self.add_programs()
        self.core()

        def reverse(data):
            items = list(data.items())[::-1]
            data.clear()
            data.update(items)
        self.edit(LABELS[0], reverse, sort_keys=False)
        self.edit(LABELS[1], reverse, sort_keys=False, fmt=plistlib.FMT_BINARY)
        before = self.snapshot()
        out, verbs = self.core()
        self.assertEqual((verbs, self.snapshot()), ([], before), out)

    def test_core_never_reloads_a_loaded_service_that_differs(self):
        self.add_programs()
        self.core()
        for label in LABELS:
            self.edit(label, lambda d: d.update(ThrottleInterval=99))
        out, verbs = self.core()
        self.assertEqual(verbs, [])
        self.assertEqual(out.count("a manual reload is needed"), 3)

    def test_core_loads_only_the_one_that_is_not_loaded(self):
        self.add_programs()
        self.core()
        os.remove(os.path.join(self.fake, "loaded", LABELS[0]))
        before = self.snapshot()
        _, verbs = self.core()
        self.assertEqual((verbs, self.snapshot()), (["bootstrap"], before))

    def test_core_skips_a_service_whose_program_is_not_there(self):
        out, verbs = self.core()
        self.assertEqual((verbs, out.count("skipped")), ([], 3))
        self.assertFalse(os.path.exists(self.agents) and os.listdir(self.agents))

    def test_core_script_has_no_way_to_stop_a_service(self):
        script = render("run_onchange_after_core-services-launchagents.sh.tmpl", self.home)
        for line in script.splitlines():
            if re.search(r"bootout|kickstart|unload|kill", line):
                self.assertRegex(line, r"^#|^\s*echo ", line)

    def mac_state(self):
        return self.run_script("run_onchange_after_mac-state-launchagent.sh.tmpl")

    def test_mac_state_check_is_weekly_and_not_at_load(self):
        _, verbs = self.mac_state()
        self.assertEqual(verbs, ["bootout", "bootstrap"])
        with open(self.plist("com.mackhaymond.mac-state-check"), "rb") as f:
            data = plistlib.load(f)
        self.assertEqual(data["Label"], "com.mackhaymond.mac-state-check")
        self.assertEqual(data["StartCalendarInterval"], {"Weekday": 0, "Hour": 11, "Minute": 0})
        self.assertNotIn("RunAtLoad", data)
        self.assertEqual(data["ProgramArguments"], [self.home + "/.local/bin/mac-state", "check", "--notify"])
        self.assertEqual(self.mac_state()[1], [])

    def test_mac_state_removes_the_job_of_its_old_name(self):
        old = "com.mackhaymond.machine-check"
        self.mac_state()
        # Even when the new job needs nothing.
        for has_plist, loaded in ((True, True), (True, False), (False, True)):
            if has_plist:
                open(self.plist(old), "w").close()
            if loaded:
                open(os.path.join(self.fake, "loaded", old), "w").close()
            _, verbs = self.mac_state()
            self.assertEqual(verbs, ["bootout"])
            self.assertEqual(os.listdir(self.agents), ["com.mackhaymond.mac-state-check.plist"])
            self.assertEqual(os.listdir(os.path.join(self.fake, "loaded")), ["com.mackhaymond.mac-state-check"])
        self.assertEqual(self.mac_state()[1], [])


if __name__ == "__main__":
    unittest.main()
