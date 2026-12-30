"""Tests of the `machine` CLI's pure parts, on fixtures. No brew, launchctl,
defaults or chezmoi is run.

  /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/machine -v
"""
import contextlib
import importlib.machinery
import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_loader = importlib.machinery.SourceFileLoader(
    "machine_cli", os.path.join(REPO, "dot_local/bin/executable_machine"))
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("machine_cli", _loader))
_loader.exec_module(m)

OWNER = "someone"
TEMPLATE = """{{ if eq .chezmoi.os "darwin" -}}
tap "a/tap"
tap "{{ .github_username | lower }}/formulae"
# Alpha tool
brew "alpha"
# Beta tool (kept for its odd flags,
# see the wiki)
brew "beta", args: ["HEAD"]
# Hotkeys
brew "koekeishiya/formulae/skhd"
# machine-ignore: brew yabai
# yabai is not here on purpose: a patched keg.
# Modular tool
brew "modular"
brew "{{ .github_username | lower }}/formulae/macblock"
# Broken upstream:
# cask "x/y/broken"
# Drawing
cask "inkscape"
vscode "ms.python"
go "example.com/tool"
{{- end }}
"""
SAME_DUMP = """tap "a/tap"
tap "someone/formulae"
# Alpha tool
brew "alpha"
# Beta
brew "beta", args: ["HEAD"]
# Hotkeys
brew "koekeishiya/formulae/skhd"
# Modular tool
brew "modular"
brew "someone/formulae/macblock"
# Drawing
cask "inkscape"
vscode "ms.python"
"""


def entries(text):
    return m.parse_brewfile(text)[0]


def rewrite(dump, template=TEMPLATE, installed=(), skip=("go", "mas")):
    return m.rewrite_template(template, entries(dump), OWNER, installed, skip)


class Names(unittest.TestCase):
    def test_bare_and_full_names_are_one_package(self):
        for kind in ("brew", "cask"):
            self.assertTrue(m.same_name(kind, "koekeishiya/formulae/skhd", "skhd"))
            self.assertTrue(m.same_name(kind, "skhd", "koekeishiya/formulae/skhd"))

    def test_different_packages(self):
        self.assertFalse(m.same_name("brew", "skhd", "yabai"))
        self.assertFalse(m.same_name("brew", "a/tap/x", "b/tap/x"))
        self.assertFalse(m.same_name("brew", "python@3.12", "python@3.13"))

    def test_other_kinds_need_the_whole_name(self):
        self.assertFalse(m.same_name("tap", "a/tap", "tap"))
        self.assertFalse(m.same_name("npm", "@scope/pkg", "pkg"))

    def test_case_is_ignored(self):
        self.assertTrue(m.same_name("vscode", "MS.Python", "ms.python"))


class Brewfile(unittest.TestCase):
    def test_entries(self):
        got = entries('tap "a/b", "https://x.y/z.git", trusted: true\n# One\nbrew "c", link: true  # why\n'
                      '\nmas "Some App", id: 12\n# brew "off"\n')
        self.assertEqual([(e.kind, e.name) for e in got], [("tap", "a/b"), ("brew", "c"), ("mas", "Some App")])
        self.assertEqual(got[1].comments, ["# One"])
        self.assertEqual((got[1].line, got[1].trailing), ('brew "c", link: true', "  # why"))

    def test_ignore_lines(self):
        _, ignored = m.parse_brewfile('# machine-ignore: brew yabai\n#machine-ignore: mas "Some App"\n')
        self.assertEqual(ignored, [("brew", "yabai"), ("mas", "Some App")])

    def test_a_malformed_ignore_line_is_an_error(self):
        with self.assertRaises(m.CheckError):
            m.parse_brewfile("# machine-ignore: yabai\n")

    def compare(self, declared, dumped, installed=(), skip=()):
        want, ignored = m.parse_brewfile(declared)
        return m.compare_packages(want, ignored, entries(dumped), installed, skip)

    def test_drift_in_both_directions(self):
        self.assertEqual(self.compare('brew "a"\nbrew "b"\n', 'brew "b"\ncask "c"\n'),
                         ([("cask", "c")], [("brew", "a")]))

    def test_ignored_is_reported_neither_way(self):
        self.assertEqual(self.compare("# machine-ignore: brew yabai\n", 'brew "k/f/yabai"\n'), ([], []))
        self.assertEqual(self.compare('# machine-ignore: brew yabai\nbrew "k/f/yabai"\n', ""), ([], []))

    def test_a_declared_dependency_is_installed(self):
        self.assertEqual(self.compare('brew "zlib"\n', "", installed=[("brew", "zlib")]), ([], []))

    def test_a_kind_that_was_not_dumped_is_not_missing(self):
        self.assertEqual(self.compare('go "x"\nmas "Y", id: 1\n', "", skip={"go": "", "mas": ""}), ([], []))

    def test_uncheckable_kinds(self):
        got = m.uncheckable_kinds(entries('vscode "a.b"\nbrew "c"\n'), entries('brew "c"\n'), have_mas=False)
        self.assertEqual(set(got), {"go", "mas", "vscode"})
        self.assertNotIn("mas", m.uncheckable_kinds([], [], have_mas=True))


class Rewrite(unittest.TestCase):
    def test_no_drift_changes_nothing(self):
        self.assertEqual(rewrite(SAME_DUMP), (TEMPLATE, []))

    def test_new_entries_follow_their_predecessor(self):
        dump = SAME_DUMP.replace("# Beta\n", '# New tool\nbrew "new"\n# Beta\n') + 'npm "@s/p"\n'
        got, _ = rewrite(dump)
        self.assertEqual(got, TEMPLATE.replace("# Beta tool", '# New tool\nbrew "new"\n# Beta tool')
                         .replace("{{- end }}", 'npm "@s/p"\n{{- end }}'))

    def test_new_first_entry_goes_above_the_next_ones_comment(self):
        got, _ = rewrite(SAME_DUMP.replace("# Alpha tool\n", 'brew "aaa"\n# Alpha tool\n'))
        self.assertIn('brew "aaa"\n# Alpha tool\nbrew "alpha"\n', got)

    def test_removed_entry_takes_its_comment(self):
        got, notes = rewrite(SAME_DUMP.replace('brew "alpha"\n', ""))
        self.assertEqual(got, TEMPLATE.replace('# Alpha tool\nbrew "alpha"\n', ""))
        self.assertEqual(notes, [])

    def test_a_longer_comment_stays_whole_and_is_named(self):
        got, notes = rewrite(SAME_DUMP.replace('brew "modular"\n', "").replace('cask "inkscape"\n', ""))
        self.assertEqual(got, TEMPLATE.replace('brew "modular"\n', "").replace('cask "inkscape"\n', ""))
        self.assertEqual(len(notes), 2)
        self.assertIn("brew modular", notes[0])

    def test_a_lone_special_comment_stays(self):
        for comment in ("# machine-ignore: brew yabai\n", '# cask "off"\n'):
            template = TEMPLATE.replace("# Alpha tool\n", comment)
            got, _ = rewrite(SAME_DUMP.replace('brew "alpha"\n', ""), template=template)
            self.assertEqual(got, template.replace('brew "alpha"\n', ""))

    def test_removals_side_by_side_are_judged_on_the_original(self):
        # Once beta is gone its two lines touch alpha2's one: still one.
        template = TEMPLATE.replace("# Hotkeys\n", '# Second\nbrew "alpha2"\n# Hotkeys\n')
        got, notes = rewrite(SAME_DUMP.replace('brew "beta", args: ["HEAD"]\n', ""), template=template)
        self.assertEqual(got, TEMPLATE.replace('brew "beta", args: ["HEAD"]\n', ""))
        self.assertEqual(len(notes), 1)

    def test_options_the_dump_never_writes_survive(self):
        old = ('brew "alpha", restart_service: :always, link: :overwrite, conflicts_with: ["a", "b"], '
               'postinstall: "x, y"  # why\n')
        template = TEMPLATE.replace('brew "alpha"\n', old).replace(
            'cask "inkscape"\n', 'cask "inkscape", greedy: true\n')
        self.assertEqual(rewrite(SAME_DUMP, template=template)[0], template)
        got, _ = rewrite(SAME_DUMP.replace('brew "alpha"\n', 'brew "alpha", args: ["HEAD"], trusted: true\n')
                         .replace('cask "inkscape"\n', 'cask "inkscape", pin: true\n'), template=template)
        line = next(l for l in got.splitlines() if l.startswith('brew "alpha"'))
        for part in ('args: ["HEAD"]', "trusted: true", "restart_service: :always", "link: :overwrite",
                     'conflicts_with: ["a", "b"]', 'postinstall: "x, y"', "  # why"):
            self.assertIn(part, line)
        self.assertIn('cask "inkscape", pin: true, greedy: true\n', got)

    def test_an_option_that_is_gone_from_the_machine_goes(self):
        got, _ = rewrite(SAME_DUMP.replace(', args: ["HEAD"]', ""))
        self.assertEqual(got, TEMPLATE.replace(', args: ["HEAD"]', ""))

    def test_an_ignored_package_is_never_added(self):
        self.assertEqual(rewrite(SAME_DUMP + 'brew "k/formulae/yabai"\n')[0], TEMPLATE)

    def test_undumped_kinds_are_kept(self):
        self.assertIn('go "example.com/tool"', rewrite(SAME_DUMP)[0])
        got, _ = rewrite(SAME_DUMP.replace('vscode "ms.python"\n', ""), skip=("go", "mas", "vscode"))
        self.assertEqual(got, TEMPLATE)

    def test_a_declared_dependency_is_kept(self):
        dump = SAME_DUMP.replace('brew "alpha"\n', "")
        self.assertEqual(rewrite(dump, installed=[("brew", "alpha")])[0], TEMPLATE)

    def test_changed_options_follow_the_dump(self):
        got, _ = rewrite(SAME_DUMP.replace('tap "someone/formulae"', 'tap "someone/formulae", trusted: true')
                         .replace('"koekeishiya/formulae/skhd"', '"skhd"'))
        self.assertIn('tap "{{ .github_username | lower }}/formulae", trusted: true\n', got)
        self.assertIn('# Hotkeys\nbrew "skhd"\n', got)

    def test_own_tap_is_templated_in_new_entries(self):
        got, _ = rewrite(SAME_DUMP + 'cask "someone/formulae/awake"\n'
                         'tap "z/z", "https://github.com/Someone/homebrew-z"\n')
        self.assertIn('cask "{{ .github_username | lower }}/formulae/awake"\n', got)
        self.assertIn('"https://github.com/{{ .github_username | lower }}/homebrew-z"', got)
        self.assertNotIn("someone", got.lower())

    def test_another_name_that_starts_like_the_owner_is_not_templated(self):
        self.assertEqual(m.templated('brew "someone-else/x/y"', OWNER), 'brew "someone-else/x/y"')

    def test_a_second_rewrite_changes_nothing(self):
        dump = SAME_DUMP.replace('brew "alpha"\n', 'brew "zed"\n') + 'npm "p"\n'
        once, _ = rewrite(dump)
        self.assertEqual(rewrite(dump, template=once), (once, []))

    def test_refuses_a_template_it_does_not_understand(self):
        for bad in (TEMPLATE.replace("{{- end }}\n", ""), 'brew "a"\n', "",
                    TEMPLATE.replace('"alpha"', '"{{ .other }}"')):
            with self.assertRaises(m.CheckError):
                rewrite(SAME_DUMP, template=bad)


class Options(unittest.TestCase):
    def drift(self, declared, dumped, ignored=()):
        return m.option_drift(entries(declared), entries(dumped), ignored)

    def test_no_drift(self):
        for declared, dumped in (
                ('brew "a", args: ["HEAD", "with-x"]', "brew 'a', args: ['with-x','HEAD']"),
                ('brew "a"', 'brew "a", restart_service: :changed, trusted: true'),
                ('brew "a", link: :overwrite, postinstall: "x"', 'brew "a"'),
                ('cask "a", greedy: true', 'cask "a"'),
                ('tap "a/b", "https://github.com/A/homebrew-b.git"', 'tap "a/b", trusted: true'),
                ('uv "a", source: "x"', 'uv "a"'),
                ('brew "only-declared", pin: true', "")):
            self.assertEqual(self.drift(declared, dumped), [], declared)

    def test_drift(self):
        self.assertEqual(self.drift('tap "a/b"', 'tap "a/b", "https://x.y/z.git"'),
                         ['tap a/b: url is "https://x.y/z.git", declared not set'])
        self.assertEqual(self.drift('brew "t/t/a", args: ["HEAD"]\ncargo "c", source: "s"\n', 'brew "a", pin: true\ncargo "c"\n'),
                         ['brew t/t/a: args is not set, declared ["HEAD"]', "brew t/t/a: pin is true, declared not set",
                          'cargo c: source is not set, declared "s"'])
        self.assertEqual(self.drift('brew "a", link: true', 'brew "a", link: false'),
                         ["brew a: link is false, declared true"])

    def test_ignored_packages_are_left_out(self):
        self.assertEqual(self.drift('brew "a"', 'brew "a", pin: true', [("brew", "a")]), [])


class PackagesSection(unittest.TestCase):
    def section(self, brewfile, dump, skip):
        machine = mock.Mock(dumped=entries(dump), installed=[], skip=skip)
        with mock.patch.object(m, "read_text", lambda path: brewfile), \
                mock.patch.object(m, "Machine", lambda declared: machine):
            section, = m.run_checks([("Packages", m.check_packages)])
        return section

    def test_declared_but_uncheckable_is_an_error(self):
        skip = {"go": "why", "mas": "why"}
        section = self.section('go "x"\n', "", skip)
        self.assertEqual((m.exit_code([section]), len(section.errors), len(section.notes)), (2, 1, 1))
        section = self.section('brew "x"\n', 'brew "x"\n', skip)
        self.assertEqual((m.exit_code([section]), len(section.notes)), (0, 2))

    def test_option_drift_is_its_own_group(self):
        section = self.section('brew "x"\n', 'brew "x", pin: true\n', {})
        self.assertEqual(list(section.drift), ["declared differently"])
        self.assertIn("    brew x: pin is true, declared not set", m.render([section]))


class Defaults(unittest.TestCase):
    def test_parse(self):
        wanted, unread = m.parse_defaults(
            '# defaults write no no -int 1\n'
            'defaults write NSGlobalDomain KeyRepeat -int 2\n'
            'defaults write com.apple.dock autohide-delay -float 0.0  # now\n'
            'defaults write com.apple.finder ShowPathbar -bool true\n'
            'defaults write com.apple.screencapture location -string "$HOME/My Pictures"\n'
            'mkdir -p "$HOME/x"\n', "/Users/x")
        self.assertEqual(unread, [])
        self.assertEqual(wanted, {
            ("NSGlobalDomain", "KeyRepeat"): ("number", "2"),
            ("com.apple.dock", "autohide-delay"): ("number", "0.0"),
            ("com.apple.finder", "ShowPathbar"): ("bool", "true"),
            ("com.apple.screencapture", "location"): ("string", "/Users/x/My Pictures")})

    def test_lines_it_cannot_read_are_named(self):
        lines = ["defaults write d k -array a b", 'defaults write d k -string "$OTHER"', "defaults write d k v"]
        wanted, unread = m.parse_defaults("\n".join(lines), "/Users/x")
        self.assertEqual((wanted, unread), ({}, lines))

    def test_the_repos_own_script_parses_completely(self):
        with open(os.path.join(REPO, m.DEFAULTS_SCRIPT), encoding="utf-8") as f:
            text = f.read()
        wanted, unread = m.parse_defaults(text, "/Users/x")
        self.assertEqual(unread, [])
        self.assertEqual(len(wanted), sum(l.startswith("defaults write") for l in text.splitlines()))

    def test_compare(self):
        same = [("bool", "true", "1"), ("bool", "false", "0"), ("bool", "true", "YES"),
                ("number", "0.0", "0"), ("number", "0.5", "0.50"), ("number", "64", "64"),
                ("string", "Dark", "Dark"), ("string", "/Users/x/P", "~/P")]
        differs = [("bool", "true", "0"), ("bool", "false", "junk"), ("number", "2", "3"),
                   ("number", "0", "off"), ("string", "Dark", "dark"), ("string", "1", "1.0")]
        for case in same:
            self.assertTrue(m.setting_matches(*case, home="/Users/x"), case)
        for case in differs:
            self.assertFalse(m.setting_matches(*case, home="/Users/x"), case)


class Services(unittest.TestCase):
    TSV = "# label\tsource\tinstall\tremote\n\ncom.x.a\tchezmoi\tchezmoi\t-\ncom.x.b\t~/code/b\tmake install\tgit@h:b.git\n"

    def test_parse(self):
        a, b = m.parse_services(self.TSV)
        self.assertEqual((a.label, a.folder, a.remote), ("com.x.a", None, "-"))
        self.assertEqual((b.folder, b.install), (os.path.expanduser("~/code/b"), "make install"))
        self.assertIsNone(b.artifact)
        c, d = m.parse_services("c\t~/c\tmake\t-\t~/Applications/C.app\nd\tchezmoi\tmanual: open D once\t-\t-\n")
        self.assertEqual((c.artifact, c.manual), (os.path.expanduser("~/Applications/C.app"), None))
        self.assertEqual((d.artifact, d.manual), (None, "open D once"))

    def test_bad_lists(self):
        for bad in ("com.x.a chezmoi chezmoi -", "com.x.a\tchezmoi\tchezmoi", "com.x.a\t/abs\tmake\t-",
                    "com.x.a\tchezmoi\tchezmoi\t-\n" * 2, "com.x.a\tchezmoi\tchezmoi\t-\t/abs",
                    "com.x.a\tchezmoi\tchezmoi\t-\t", "com.x.a\tchezmoi\tmanual:\t-\t-"):
            with self.assertRaises(m.CheckError):
                m.parse_services(bad)

    def test_missing_program(self):
        self.assertEqual(m.missing_program({"ProgramArguments": ["/no/such/bin", "x"]}), "/no/such/bin")
        self.assertEqual(m.missing_program({"Program": "/no/such", "ProgramArguments": ["/bin/sh"]}), "/no/such")
        self.assertIsNone(m.missing_program({"ProgramArguments": ["/bin/sh", "/no/such"]}))
        self.assertIsNone(m.missing_program({"ProgramArguments": ["relative"]}))
        self.assertIsNone(m.missing_program({}))

    def test_only_113_means_not_loaded(self):
        for code, want in ((0, True), (113, False)):
            with mock.patch.object(m, "run", lambda cmd, c=code: (c, "", "")):
                self.assertIs(m.is_loaded("x"), want)
        for code in (1, 5, 112, 125):
            with mock.patch.object(m, "run", lambda cmd, c=code: (c, "", "")), \
                    self.assertRaises(m.CheckError):
                m.is_loaded("x")

    def test_install_steps(self):
        a, b = m.parse_services(self.TSV)
        script = ("set -o pipefail; chezmoi execute-template < '/s/run a.tmpl' | bash", None)
        clone = ("git clone -- git@h:b.git " + b.folder, None)
        self.assertEqual(m.install_steps(a, "/s/run a.tmpl"), [script])
        self.assertEqual(m.install_steps(b, None), [clone, ("make install", b.folder)])
        b.install = "chezmoi"
        self.assertEqual(m.install_steps(b, "/s/run a.tmpl"), [clone, script])
        b.remote = "-"
        with self.assertRaises(m.CheckError):
            m.install_steps(b, None)
        a.install = "~/.local/bin/tool --on"
        self.assertEqual(m.install_steps(a, None), [("~/.local/bin/tool --on", None)])

    def test_same_installer(self):
        services = m.parse_services(
            "a\t~/r\tmake a\t-\nb\t~/r/\tmake b\t-\nc\t~/q\tchezmoi\t-\nd\tchezmoi\tchezmoi\t-\n"
            "e\tchezmoi\ttool on\t-\nf\tchezmoi\ttool on\t-\ng\tchezmoi\tmanual: x\t-\nh\tchezmoi\tmanual: x\t-\n")
        got = m.same_installer(services, {"c": "/s/1", "d": "/s/1"})
        self.assertEqual({k: [s.label for s in v] for k, v in got.items()},
                         {"a": ["b"], "b": ["a"], "c": ["d"], "d": ["c"], "e": ["f"], "f": ["e"], "g": [], "h": []})

    def test_chezmoi_script_for(self):
        scripts = {"one": "# com.x.other\nLABEL=com.x.vitals\n", "two": "P=L/com.x.vitals-dog.plist\n"}
        self.assertEqual(m.chezmoi_script_for("com.x.vitals", scripts), "one")
        self.assertEqual(m.chezmoi_script_for("com.x.vitals-dog", scripts), "two")
        for label in ("com.x.other", "com.x"):
            with self.assertRaises(m.CheckError):
                m.chezmoi_script_for(label, scripts)


class InstallCommand(unittest.TestCase):
    """`services install` end to end in a temp folder, with launchctl faked."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.loaded, self.scripts = set(), {}
        # `chezmoi execute-template` that renders a script to itself.
        os.mkdir(self.path("bin"))
        with open(self.path("bin/chezmoi"), "w") as f:
            f.write("#!/bin/sh\ncat\n")
        os.chmod(self.path("bin/chezmoi"), 0o755)
        for patch in (mock.patch.object(m, "AGENTS_DIR", self.dir),
                      mock.patch.object(m, "HOME", self.dir),
                      mock.patch.object(m, "is_loaded", lambda label: label in self.loaded),
                      mock.patch.object(m, "chezmoi_scripts", lambda services: (self.scripts, {})),
                      mock.patch.dict(os.environ, PATH=self.path("bin") + ":" + os.environ["PATH"])):
            patch.start()
            self.addCleanup(patch.stop)

    def path(self, name):
        return os.path.join(self.dir, name)

    def touch(self, name):
        open(self.path(name), "w").close()

    def service(self, label, repo=None, makes=None, **kw):
        """A service whose installer leaves ran-<repo> and the plists of `makes`."""
        repo = repo or "repo-" + label
        os.makedirs(self.path(repo), exist_ok=True)
        plists = " ".join(self.path(l + ".plist") for l in makes or [label])
        s = m.Service(label, "~/" + repo, "echo x >>%s; touch %s" % (self.path("ran-" + repo), plists), "-")
        s.folder = self.path(repo)
        for key, value in kw.items():
            setattr(s, key, value)
        return s

    def install(self, services, label=None):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = m.install(services, mock.Mock(label=label, missing=label is None))
        return code, out.getvalue()

    def ran(self):
        return sorted(f for f in os.listdir(self.dir) if f.startswith("ran-"))

    def test_missing_installs_only_the_missing(self):
        self.touch("a.plist")
        code, out = self.install([self.service("a"), self.service("b"), self.service("c")])
        self.assertEqual((code, self.ran()), (0, ["ran-repo-b", "ran-repo-c"]))
        self.assertLess(out.index("c: echo"), out.index("b: installed"))

    def test_present_is_refused_with_the_reason(self):
        self.touch("a.plist")
        code, out = self.install([self.service("a")], "a")
        self.assertEqual((code, self.ran()), (1, []))
        self.assertIn("already installed", out)

    def test_running_without_a_plist_is_refused(self):
        self.loaded = {"a"}
        code, out = self.install([self.service("a")], "a")
        self.assertEqual((code, self.ran()), (1, []))
        self.assertIn("running although its plist is gone", out)

    def test_a_present_sibling_stops_the_shared_installer(self):
        a, b, other = self.service("a", "shared"), self.service("b", "shared"), self.service("c")
        for present in ("plist", "loaded"):
            if present == "plist":
                self.touch("b.plist")
            else:
                os.remove(self.path("b.plist"))
                self.loaded = {"b"}
            code, out = self.install([a, b], "a")
            self.assertEqual((code, self.ran()), (1, []), present)
            self.assertIn("its installer also handles b,", out)
            self.assertIn("(cd %s && %s)" % (self.path("shared"), a.install), out)
        # --missing skips it, installs the rest and still says it is not done.
        self.touch("b.plist")
        code, out = self.install([a, b, other])
        self.assertEqual((code, self.ran()), (1, ["ran-repo-c"]))
        self.assertIn("a: not installed", out)

    def test_a_sibling_of_the_same_chezmoi_script_counts(self):
        self.scripts = {"a": self.path("script"), "b": self.path("script")}
        a, b = (self.service(l, install="chezmoi") for l in "ab")
        self.loaded = {"b"}
        code, out = self.install([a, b], "a")
        self.assertEqual(code, 1)
        self.assertIn("its installer also handles b,", out)
        self.assertIn("chezmoi execute-template < " + self.path("script"), out)

    def test_missing_siblings_share_one_run(self):
        a, b = (self.service(l, "shared", makes=["a", "b"]) for l in "ab")
        self.assertEqual(self.install([a, b])[0], 0)
        with open(self.path("ran-shared")) as f:
            self.assertEqual(f.read(), "x\n")

    def test_an_existing_artifact_is_never_rebuilt(self):
        self.touch("App")
        a = self.service("a", "shared", artifact=self.path("App"))
        b = self.service("b", "shared")
        for label in "ab":
            code, out = self.install([a, b], label)
            self.assertEqual((code, self.ran()), (1, []))
            self.assertIn("~/App exists", out)
            self.assertIn("By hand", out)
        os.remove(self.path("App"))
        self.assertEqual(self.install([a], "a")[0], 0)

    def test_manual_is_printed_and_never_run(self):
        a = self.service("a", install="manual: touch it yourself", manual="touch it yourself")
        code, out = self.install([a, self.service("b")])
        self.assertEqual((code, self.ran()), (1, ["ran-repo-b"]))
        self.assertIn("a: to be done by hand: touch it yourself", out)

    def test_a_custom_command_of_a_chezmoi_service_runs_in_home(self):
        a = m.Service("a", "chezmoi", "pwd -P >where; touch a.plist", "-")
        self.assertEqual(self.install([a], "a")[0], 0)
        with open(self.path("where")) as f:
            self.assertEqual(f.read().strip(), os.path.realpath(self.dir))

    def test_every_clone_comes_before_a_shared_chezmoi_script(self):
        subprocess.run(["git", "init", "-q", self.path("origin")], check=True)
        with open(self.path("script"), "w") as f:
            f.write("cd %s && [ -d ca ] && [ -d cb ] && echo x >>ran-script && touch a.plist b.plist\n" % self.dir)
        self.scripts = {"a": self.path("script"), "b": self.path("script")}
        services = [self.service(l, install="chezmoi", remote=self.path("origin"),
                                 folder=self.path("c" + l)) for l in "ab"]
        code, out = self.install(services)
        self.assertEqual(code, 0, out)
        with open(self.path("ran-script")) as f:
            self.assertEqual(f.read(), "x\n")

    def test_a_failed_clone_stops_that_install(self):
        a = self.service("a", remote=self.path("nowhere"), folder=self.path("gone"))
        self.assertEqual((self.install([a], "a")[0], self.ran()), (1, []))

    def test_an_install_that_leaves_no_plist_fails(self):
        self.assertEqual(self.install([self.service("a", install="true")], "a")[0], 1)


class Report(unittest.TestCase):
    @staticmethod
    def drifting(section):
        section.add("installed, not declared", "brew x")

    @staticmethod
    def failing(section):
        raise m.CheckError("no brew")

    @staticmethod
    def crashing(section):
        raise KeyError("bug")

    def test_exit_codes(self):
        fine = ("ok", lambda s: None)
        for checks, want in (([fine], 0), ([fine, ("d", self.drifting)], 1),
                             ([("f", self.failing), ("d", self.drifting)], 2)):
            self.assertEqual(m.exit_code(m.run_checks(checks)), want)

    def test_a_failing_section_does_not_hide_the_others(self):
        text = m.render(m.run_checks([("F", self.failing), ("C", self.crashing), ("Packages", self.drifting)]))
        for part in ("F: could not check everything", "no brew", "KeyError", "Packages: 1 drift", "brew: x"):
            self.assertIn(part, text)

    def test_summary_names_drift_and_failures(self):
        drift, failed = ("Packages", self.drifting), ("Services", self.failing)
        for checks, want in (([drift], "Drift from the repo: Packages 1."),
                             ([failed], "Could not fully check: Services."),
                             ([drift, failed], "Drift from the repo: Packages 1. Could not fully check: Services.")):
            self.assertEqual(m.summary(m.run_checks(checks)), want + " Run `machine check`.")

    def test_notify_on_drift_and_on_a_failed_check(self):
        for check, calls in ((lambda s: None, 0), (self.failing, 1), (self.drifting, 1)):
            with mock.patch.object(m, "run_checks", lambda c=check: _sections(c)), \
                    mock.patch.object(m, "run") as run, contextlib.redirect_stdout(io.StringIO()):
                m.main(["check", "--notify"])
            self.assertEqual(run.call_count, calls)


_run_checks = m.run_checks


def _sections(check):
    return _run_checks([("S", check)])


if __name__ == "__main__":
    unittest.main()
