"""The services list, what launchctl says, and the services section."""
import os
import unittest
from unittest import mock

from support import captured

import report
import services
from common import CheckError

TSV = ("# label\tsource\tinstall\tremote\n\n"
       "com.x.a\tchezmoi\tchezmoi\t-\n"
       "com.x.b\t~/code/b\tmake install\tgit@h:b.git\n")


class TheList(unittest.TestCase):
    def test_parse(self):
        a, b = services.parse_services(TSV)
        self.assertEqual((a.label, a.folder, a.remote), ("com.x.a", None, "-"))
        self.assertEqual((b.folder, b.install), (os.path.expanduser("~/code/b"), "make install"))
        self.assertIsNone(b.artifact)
        c, d = services.parse_services("c\t~/c\tmake\t-\t~/Applications/C.app\n"
                                       "d\tchezmoi\tmanual: open D once\t-\t-\n")
        self.assertEqual((c.artifact, c.manual), (os.path.expanduser("~/Applications/C.app"), None))
        self.assertEqual((d.artifact, d.manual), (None, "open D once"))

    def test_bad_lists(self):
        for bad in ("com.x.a chezmoi chezmoi -", "com.x.a\tchezmoi\tchezmoi", "com.x.a\t/abs\tmake\t-",
                    "com.x.a\tchezmoi\tchezmoi\t-\n" * 2, "com.x.a\tchezmoi\tchezmoi\t-\t/abs",
                    "com.x.a\tchezmoi\tchezmoi\t-\t", "com.x.a\tchezmoi\tmanual:\t-\t-"):
            with self.assertRaises(CheckError):
                services.parse_services(bad)


class LaunchAgents(unittest.TestCase):
    def test_missing_program(self):
        for plist, want in (({"ProgramArguments": ["/no/such/bin", "x"]}, "/no/such/bin"),
                            ({"Program": "/no/such", "ProgramArguments": ["/bin/sh"]}, "/no/such"),
                            ({"ProgramArguments": ["/bin/sh", "/no/such"]}, None),
                            ({"ProgramArguments": ["relative"]}, None), ({}, None)):
            self.assertEqual(services.missing_program(plist), want)

    def test_only_113_means_not_loaded(self):
        for code, want in ((0, True), (113, False)):
            with mock.patch.object(services, "run", lambda cmd, c=code: (c, "", "")):
                self.assertIs(services.is_loaded("x"), want)
        for code in (1, 5, 112, 125):
            with mock.patch.object(services, "run", lambda cmd, c=code: (c, "", "")), \
                    self.assertRaises(CheckError):
                services.is_loaded("x")


class Told(unittest.TestCase):
    """The section and the table, with two services from one repo and a plist
    that is not in the list."""
    LIST = "com.x.a\t~/r\tmake\t-\ncom.x.b\t~/r\tmake\t-\ncom.x.c\tchezmoi\tchezmoi\t-\n"

    def setUp(self):
        self.agent_issues = {"com.x.b": ["not loaded"]}
        self.repo_issue, self.work = "1 commit not pushed", "1 stash"
        for patch in (mock.patch.object(services, "read_services", lambda: services.parse_services(self.LIST)),
                      mock.patch.object(services, "live_labels", lambda: ["com.x.a", "com.x.new"]),
                      mock.patch.object(services, "agent_issues", lambda label: self.agent_issues.get(label, [])),
                      mock.patch.object(services.repos, "issue", lambda folder: self.tell(self.repo_issue)),
                      mock.patch.object(services.repos, "work_in_progress", lambda folder: self.tell(self.work))):
            patch.start()
            self.addCleanup(patch.stop)

    @staticmethod
    def tell(answer):
        if isinstance(answer, Exception):
            raise answer
        return answer

    def section(self):
        section, = report.run_checks([("Services", services.check)])
        return section

    def test_a_repos_trouble_is_said_once(self):
        self.assertEqual(self.section().drift, {
            "LaunchAgents": ["com.x.b: not loaded", "com.x.new: not in the services list"],
            "source repos": ["~/r: 1 commit not pushed"]})

    def test_the_table(self):
        with captured() as out:
            self.assertTrue(services.print_table())
        self.assertEqual([l.split(None, 2) for l in out.getvalue().splitlines()][1:], [
            ["com.x.a", "~/r", "1 commit not pushed"], ["com.x.b", "~/r", "not loaded, 1 commit not pushed"],
            ["com.x.c", "chezmoi", "ok"], ["com.x.new", "?", "not in the services list"]])

    def test_work_in_progress_is_a_note_and_never_drift(self):
        self.agent_issues, self.repo_issue = {"com.x.new": []}, None
        with mock.patch.object(services, "live_labels", lambda: []):
            for self.work, want in (("1 stash", "1 stash"), (CheckError("slow"), "could not look (slow)")):
                section = self.section()
                self.assertEqual(section.notes, ["only on this Mac: ~/r: " + want])
                self.assertEqual(report.exit_code([section]), 0)
                self.assertIn(section.notes[0], report.render([section]))
                self.assertEqual(report.as_json([section])["sections"][0]["notes"], section.notes)

    def test_a_check_that_fails_is_an_error(self):
        self.repo_issue = CheckError("slow")
        self.assertEqual((self.section().errors, report.exit_code([self.section()])), (["slow"], 2))
        with captured() as out:
            self.assertFalse(services.print_table())
        self.assertIn("mac-state: slow\n", out.getvalue())


if __name__ == "__main__":
    unittest.main()
