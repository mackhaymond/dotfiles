"""The report's forms, and the command line around it."""
import importlib.machinery
import importlib.util
import json
import os
import unittest
from unittest import mock

from support import REPO, captured

import installs
import report
from common import CheckError


def fine(section):
    section.notes.append("by the way")


def drifting(section):
    section.add_package("installed, not declared", ("brew", "x"))


def failing(section):
    raise CheckError("no brew")


def crashing(section):
    raise KeyError("bug")


class Report(unittest.TestCase):
    def test_exit_codes(self):
        for checks, want in (([fine], 0), ([fine, drifting], 1), ([failing, drifting], 2)):
            self.assertEqual(report.exit_code(report.run_checks([("n", c) for c in checks])), want)

    def test_a_failing_section_does_not_hide_the_others(self):
        text = report.render(report.run_checks([("F", failing), ("C", crashing), ("P", drifting), ("O", fine)]))
        self.assertEqual(text.splitlines(), [
            "F: could not check everything", "  ! no brew",
            "C: could not check everything", "  ! KeyError: 'bug'",
            "P: 1 drift", "  installed, not declared (1)", "    brew: x",
            "O: ok", "  (by the way)"])

    def test_summary_names_drift_and_failures(self):
        drift, failed = ("Packages", drifting), ("Services", failing)
        for checks, want in (([drift], "Drift from the repo: Packages 1."),
                             ([failed], "Could not fully check: Services."),
                             ([drift, failed], "Drift from the repo: Packages 1. Could not fully check: Services.")):
            self.assertEqual(report.summary(report.run_checks(checks)), want + " Run `mac-state check`.")


class CommandLine(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        loader = importlib.machinery.SourceFileLoader("cli", os.path.join(REPO, "dot_local/bin/executable_mac-state"))
        cls.cli = importlib.util.module_from_spec(importlib.util.spec_from_loader("cli", loader))
        loader.exec_module(cls.cli)

    def main(self, *argv):
        with captured() as out:
            return self.cli.main(list(argv)), out.getvalue()

    def test_notify_on_drift_and_on_a_failed_check(self):
        for check, code, calls in ((fine, 0, 0), (failing, 2, 1), (drifting, 1, 1)):
            with mock.patch.object(self.cli, "CHECKS", [("S", check)]), mock.patch.object(self.cli, "run") as run:
                self.assertEqual(self.main("check", "--notify")[0], code)
            self.assertEqual(run.call_count, calls)

    def test_json(self):
        with mock.patch.object(self.cli, "CHECKS", [("S", drifting)]):
            code, out = self.main("check", "--json")
        self.assertEqual((code, json.loads(out)), (1, {"exit": 1, "sections": [
            {"name": "S", "drift": {"installed, not declared": ["brew x"]}, "errors": [], "notes": []}]}))

    def test_install_takes_one_label_or_missing(self):
        with mock.patch.object(installs, "install", return_value=True) as install, \
                mock.patch.object(self.cli.services, "read_services", lambda: []):
            for argv, label in ((["a"], "a"), (["--missing"], None)):
                self.assertEqual(self.main("services", "install", *argv)[0], 0)
                install.assert_called_with([], label)
            install.reset_mock()
            for argv in ([], ["a", "--missing"]):
                with self.assertRaises(SystemExit) as caught:
                    self.main("services", "install", *argv)
                self.assertEqual(caught.exception.code, 2)
            install.assert_not_called()

    def test_an_error_is_one_line_and_exit_2(self):
        with mock.patch.object(self.cli.packages, "snapshot", side_effect=CheckError("no brew")):
            self.assertEqual(self.main("snapshot"), (2, "mac-state: no brew\n"))


if __name__ == "__main__":
    unittest.main()
