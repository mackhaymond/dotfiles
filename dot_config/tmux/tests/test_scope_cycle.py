"""Option-V (spaces.conf's M-V): the agent sidebar's scope is a CYCLE,
this space -> active -> all spaces -> this space, persisted in the global
@strip_scope (agent-ui's Scope::flipped cycles the same). Unset counts as
"space" while spaces are on; an unknown value goes back to "space".

Drives the real binding on test_spaces' private `-L` server (spaces.conf
sourced, one attached client, killed in cleanup). Run with unittest or
pytest.
"""
import os
from pathlib import Path
import unittest

import test_spaces as ts


@unittest.skipUnless(ts.TMUX, "tmux not installed")
class ScopeCycle(ts.Server):
    def setUp(self):
        super().setUp()
        self.t("set", "-g", "@sidebar_view", "spaces")   # the config's default is the inbox

    def said(self):
        log = os.path.join(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        return [l.split("\t")[3] for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []

    def scope(self):
        return self.t("show", "-gqv", "@strip_scope")

    def test_option_v_cycles_three_scopes(self):
        self.attach()
        self.assertEqual(self.scope(), "")
        for want in ["active", "all", "space", "active"]:
            self.key("M-V")
            self.wait(self.scope, want)

    def test_unknown_value_goes_back_to_this_space(self):
        self.attach()
        self.t("set", "-g", "@strip_scope", "junk")
        self.key("M-V")
        self.wait(self.scope, "space")

    def test_the_inbox_view_has_no_scope_and_says_so(self):
        self.attach()
        self.t("set", "-g", "@strip_scope", "active")
        self.t("set", "-g", "@sidebar_view", " Inbox ")
        self.key("M-V")
        self.wait(self.said, ["scope only applies to the spaces view · ⌥V switches"])
        self.assertEqual(self.scope(), "active")
        self.t("set", "-g", "@sidebar_view", "spaces")
        self.key("M-V")
        self.wait(self.scope, "all")
        self.wait(lambda: self.said()[1:], ["sidebar: all spaces"])


if __name__ == "__main__":
    unittest.main()
