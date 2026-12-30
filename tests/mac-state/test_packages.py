"""The packages section and `snapshot --write`, with Homebrew faked."""
import os
import tempfile
import unittest
from unittest import mock

from support import OWNER, SAME_DUMP, TEMPLATE, captured, installed

import packages
import report
from common import CheckError


class Check(unittest.TestCase):
    def section(self, brewfile, dump, unchecked=(), folders=()):
        with mock.patch.object(packages, "read_text", lambda path: brewfile), \
                mock.patch.object(packages, "uv_tools_from_folders", lambda: list(folders)), \
                mock.patch.object(packages, "read_installed", lambda declared: installed(dump, (), unchecked)):
            section, = report.run_checks([("Packages", packages.check)])
        return section

    def test_only_a_declared_kind_must_be_checkable(self):
        section = self.section('go "x"\n', "", ["go", "mas"])
        self.assertEqual((report.exit_code([section]), len(section.errors), len(section.notes)), (2, 1, 1))
        section = self.section('brew "x"\n', 'brew "x"\n', ["go", "mas"])
        self.assertEqual((report.exit_code([section]), len(section.notes)), (0, 2))

    def test_the_three_groups(self):
        section = self.section('brew "x"\nbrew "y"\n', 'brew "x", pin: true\ncask "z"\n')
        self.assertEqual(section.drift, {packages.UNDECLARED: ["cask z"], packages.MISSING: ["brew y"],
                                         packages.DIFFERENT: ["brew x: pin is true, declared not set"]})
        text = report.render([section])
        for line in ("    cask: z", "    brew: y", "    brew x: pin is true, declared not set"):
            self.assertIn(line + "\n", text + "\n")


    def test_a_uv_tool_from_a_folder_is_drift_unless_ignored(self):
        with tempfile.TemporaryDirectory() as home, mock.patch.dict(os.environ, HOME=home):
            for tool, source in (("mine", 'directory = "%s/code/mine"' % home), ("public", 'specifier = "==1"')):
                os.makedirs(os.path.join(home, ".local/share/uv/tools", tool))
                with open(os.path.join(home, ".local/share/uv/tools", tool, "uv-receipt.toml"), "w") as f:
                    f.write('[tool]\nrequirements = [{ name = "%s", %s }]\nentrypoints = [\n'
                            '    { name = "%s", install-path = "/bin/x", from = "%s" },\n]\n' % (tool, source, tool, tool))
            folders = packages.uv_tools_from_folders()
            self.assertEqual(folders, [("mine", home + "/code/mine")])
            dump = 'uv "mine"\nuv "public"\n'
            section = self.section(dump, dump, folders=folders)
            self.assertEqual(section.drift, {packages.DIFFERENT: [
                "uv mine: installed from ~/code/mine, which a Brewfile cannot say"]})
            section = self.section('# mac-state-ignore: uv mine\nuv "public"\n', dump, folders=folders)
            self.assertEqual(section.drift, {})


class ReadInstalled(unittest.TestCase):
    def read(self, declared, dump):
        """(the Installed, the brew commands that ran)."""
        calls = []

        def run(cmd, timeout, env):
            calls.append(cmd[1:3])
            if cmd[1] == "list":
                return 0, "zlib\nt/t/a\n", ""
            with open(cmd[-1][len("--file="):], "w") as f:
                f.write(dump)
            return 0, "", ""
        with mock.patch.object(packages, "run", run):
            return packages.read_installed(installed(declared).dumped), calls

    def test_brew_list_is_asked_only_for_a_kind_with_something_missing(self):
        here, calls = self.read('brew "a"\ncask "c"\n', 'brew "t/t/a"\ncask "c"\n')
        self.assertEqual((here.listed, calls), ([], [["bundle", "dump"]]))
        here, calls = self.read('brew "zlib"\ncask "c"\n', 'cask "c"\n')
        self.assertEqual(here.listed, [("brew", "zlib"), ("brew", "t/t/a")])
        self.assertEqual(calls, [["bundle", "dump"], ["list", "--formula"]])

    def test_a_failure_says_brews_own_error(self):
        for err, want in (("noise\nError: no tap\nhint\n", "Error: no tap"), ("a\nb\n", "b"), ("", "no message")):
            with mock.patch.object(packages, "run", lambda *a, e=err, **kw: (1, "", e)), \
                    self.assertRaises(CheckError) as caught:
                packages.read_installed([])
            self.assertEqual(str(caught.exception), "`brew bundle dump` failed: " + want)


class Snapshot(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.template = os.path.join(self.dir, "Brewfile.tmpl")
        with open(self.template, "w") as f:
            f.write(TEMPLATE)

    def snapshot(self, write, meanwhile=lambda: None):
        def read_installed(declared):
            meanwhile()
            return installed(SAME_DUMP + 'npm "p"\n', (), ["go", "mas"])
        with mock.patch.object(packages, "chezmoi_source", lambda: self.dir), \
                mock.patch.object(packages, "run", lambda cmd: (0, OWNER + "\n", "")), \
                mock.patch.object(packages, "read_installed", read_installed), captured() as out:
            packages.snapshot(write)
        return out.getvalue()

    def assertLeft(self, text):
        with open(self.template) as f:
            self.assertEqual(f.read(), text)
        self.assertEqual(os.listdir(self.dir), ["Brewfile.tmpl"])

    def test_without_write_it_only_shows_the_diff(self):
        self.assertIn('\n+npm "p"\n', self.snapshot(write=False))
        self.assertLeft(TEMPLATE)

    def test_write(self):
        self.snapshot(write=True)
        self.assertLeft(TEMPLATE.replace("{{- end }}", 'npm "p"\n{{- end }}'))
        self.assertIn("already matches", self.snapshot(write=True))

    def test_an_edit_made_meanwhile_is_not_overwritten(self):
        def edit():
            with open(self.template, "a") as f:
                f.write("# someone else\n")
        with self.assertRaises(CheckError):
            self.snapshot(write=True, meanwhile=edit)
        self.assertLeft(TEMPLATE + "# someone else\n")


if __name__ == "__main__":
    unittest.main()
