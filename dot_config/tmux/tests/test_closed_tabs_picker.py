"""closed-tabs.sh's picker, DRIVEN: the real fzf in a pane of a private tmux
server, keys typed into it with send-keys, and the history checked for which
entry the key acted on.

The bug it pins (2026-11-13): with `load:pos(2)`, a typed filter left the
cursor on its SECOND match, so ⏎ / ⌃x / ⌃z acted on a row nobody picked (⌃x
forgot the wrong entry). Now the list loads with the cursor on its first row
(line 2 on the Stashed · Snoozed tab, under its first heading; line 1 on the
Backlog tab, which has none) and any query change, or a reload landing with a
query, puts it on the top match.

The tabs: ⇥ / ⇧⇥ switch Backlog ↔ Stashed · Snoozed (prompt, header and rows),
dropping the query and the pick; ⌃s reloads the tab it was pressed on.

The server is test_closed_tabs_pin's ServerBase (`-L closed-pin-<uuid>`,
`-f /dev/null`, its own TMUX_TMPDIR, killed in teardown); the picker's own
hand-off (`tmux run-shell -b … pick-act`) runs on that server with the test's
history, stash.sh and snooze.sh fakes. The rows are labelled so the two
"alpha" matches tie on fzf's score and length and rank by list order.
"""
import re
import shutil
import time
import unittest

from test_closed_tabs_pin import SCRIPT, TMUX, ServerBase, entry


@unittest.skipUnless(TMUX and shutil.which("jq") and shutil.which("fzf"), "tmux / jq / fzf not installed")
class DrivenPicker(ServerBase):
    def setUp(self):
        super().setUp()
        now = int(time.time())
        # Oldest first in the file; the Backlog lists them newest first:
        # beta zzz, alpha aaa, alpha bbb.
        self.write(entry("bbb", now - 120, label="alpha bbb", cwd=self.tmp),
                   entry("aaa", now - 60, label="alpha aaa", cwd=self.tmp),
                   entry("zzz", now - 10, label="beta zzz", cwd=self.tmp))

    def wait(self, f, what, timeout=8.0):
        end = time.time() + timeout
        while True:
            v = f()
            if v:
                return v
            if time.time() > end:
                self.fail(f"timed out waiting for {what}; screen:\n{self.screen()}")
            time.sleep(0.05)

    def screen(self):
        return self.t("capture-pane", "-p", "-t", self.pane)

    def open_picker(self, *args):
        self.pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}",
                           f"bash '{SCRIPT}' pick {' '.join(args)} main ''; exec sleep 600")
        self.wait(lambda: "Backlog" in self.screen(), "the picker")

    def type_(self, text, matches):
        self.t("send-keys", "-t", self.pane, "-l", text)
        self.wait(lambda: f" {matches}/" in self.screen(), f"{matches} matches for {text!r}")

    def key(self, k):
        self.t("send-keys", "-t", self.pane, k)

    def ids(self):
        return sorted(e["id"] for e in self.entries())

    def test_ctrl_x_after_a_filter_forgets_the_top_match(self):
        self.open_picker()
        self.type_("alpha", 2)
        self.key("C-x")
        self.wait(lambda: self.ids() != ["aaa", "bbb", "zzz"], "the forget")
        self.assertEqual(self.ids(), ["bbb", "zzz"])

    def test_enter_with_no_query_takes_the_first_row_under_the_heading(self):
        self.open_picker()
        count = lambda: len(self.t("list-windows", "-t", "=main", "-F", "#{window_id}").split())
        before = count()                                             # the picker's own window included
        self.key("Enter")
        # The entry leaves the history before its window is made: wait for both.
        self.wait(lambda: self.ids() != ["aaa", "bbb", "zzz"], "the reopen")
        self.assertEqual(self.ids(), ["aaa", "bbb"])                 # zzz, the newest close
        self.wait(lambda: count() == before + 1, "the reopened window")

    def test_a_reload_with_a_query_keeps_the_cursor_on_the_top_match(self):
        self.open_picker()
        self.type_("alpha", 2)
        self.key("C-s")                                  # pins "alpha aaa", reloads the Backlog tab
        self.wait(lambda: any(e.get("pinned") for e in self.entries()), "the pin")
        self.assertEqual([e["id"] for e in self.entries() if e.get("pinned")], ["aaa"])
        # The reloaded tab: aaa, now stashed, has left it; the query stayed
        # and its one match, bbb, is the cursor's row; the counts followed.
        self.wait(lambda: " 1/2 " in self.screen(), "the reloaded Backlog (two rows)")
        self.assertTrue(self.prompt().startswith("backlog > alpha"), self.screen())
        self.assertIn("Backlog 2 ", self.screen())
        self.assertIn("Snoozed 1\n", self.screen())
        self.key("Enter")
        self.wait(lambda: len(self.entries()) == 2, "the reopen")
        self.assertEqual(self.ids(), ["aaa", "zzz"])

    def prompt(self):
        """The prompt and its query: the row under the tab bar and the keys,
        without the match count at its right end."""
        return re.sub(r"\s+(\S )?\d+/\d+ \(\d+\)$", "", self.screen().split("\n")[2].rstrip())

    def test_tab_switches_tabs_and_drops_the_query_and_the_pick(self):
        es = self.entries()                                     # bbb, aaa, zzz: aaa stashed
        self.write(es[0], dict(es[1], pinned=True, stashed_ts=int(time.time())), es[2])
        self.open_picker()
        self.assertEqual(self.prompt().rstrip(), "backlog >")
        self.assertIn("Backlog 2 ", self.screen())
        self.assertIn("󰒲 Stashed · 󰀠 Snoozed 1", self.screen())
        self.assertIn("⌃x forget", self.screen())
        self.type_("beta", 1)
        self.key("S-Down")                                                       # picks beta zzz
        self.wait(lambda: " 1/2 (1)" in self.screen(), "the pick")
        # Until a reload lands fzf keeps the old rows up (spinner in the info
        # line): wait for the new rows themselves.
        shelf = lambda s: "alpha aaa" in s and "beta zzz" not in s and " 2/2 (0)" in s
        backlog = lambda s: "beta zzz" in s and "alpha aaa" not in s and " 2/2 (0)" in s
        self.key("Tab")
        self.wait(lambda: shelf(self.screen()), "the Stashed tab: a heading and aaa, nothing picked")
        self.assertEqual(self.prompt().rstrip(), "stashed >")                     # the query is gone
        self.assertIn("󰒲 Stashed\n", self.screen())                              # its section heading
        self.assertIn("⌃x → backlog", self.screen())
        self.key("BTab")
        self.wait(lambda: backlog(self.screen()), "back on the Backlog tab")
        self.assertEqual(self.prompt().rstrip(), "backlog >")
        self.preview("aaa", "SNAPSHOT OF AAA\n")
        self.key("Tab")
        self.wait(lambda: shelf(self.screen()), "the Stashed tab again")
        # The load bind puts the cursor on line 2 a moment after the rows
        # land; aaa's snapshot in the preview says it is there.
        self.wait(lambda: "SNAPSHOT OF AAA" in self.screen(), "the cursor on aaa")
        # ⏎ with no query: the first row under the heading, aaa.
        self.key("Enter")
        self.wait(lambda: len(self.entries()) == 2, "the reopen")
        self.assertEqual(self.ids(), ["bbb", "zzz"])

    def test_stashed_opens_on_the_shelf_and_enter_takes_its_first_row(self):
        es = self.entries()
        self.write(es[0], dict(es[1], pinned=True, stashed_ts=int(time.time())), es[2])
        self.preview("aaa", "SNAPSHOT OF AAA\n")
        self.open_picker("--stashed")
        self.assertEqual(self.prompt().rstrip(), "stashed >")
        self.wait(lambda: "SNAPSHOT OF AAA" in self.screen(), "the cursor on aaa, under the heading")
        self.key("Enter")
        self.wait(lambda: len(self.entries()) == 2, "the reopen")
        self.assertEqual(self.ids(), ["bbb", "zzz"])

    def test_an_empty_backlog_opens_on_the_shelf(self):
        es = self.entries()
        self.write(*(dict(e, pinned=True, stashed_ts=e["ts"]) for e in es))
        self.open_picker()
        self.assertEqual(self.prompt().rstrip(), "stashed >")
        self.assertIn("Backlog 0 ", self.screen())
        self.assertIn("Snoozed 3", self.screen())


if __name__ == "__main__":
    unittest.main()
