"""closed-tabs.sh: the stash as a pinned shelf inside the closed-tabs history.

An entry with "pinned": true (+ "stashed_ts") is stashed: prune never ages it
out or counts it against MAX_ENTRIES, a bare `reopen` skips it, `forget`
unpins it rather than deleting it, `pin`/`unpin` move it on and off the shelf,
`pinned-json` lists the shelf, and the picker has two tabs: Backlog (the
default) and Stashed · Snoozed, whose Stashed section lists pinned entries +
the stash session's live windows (from `stash.sh rows`); ⇥ / ⇧⇥ switch them
through `pick-tab`. `close --pin` resolves the agent's session id BEFORE the kill and
refuses (exit 3, nothing killed) with no agent or no id.

Two harnesses:
  * No server: a `tmux` on PATH that only records its arguments, for
    everything that is history bookkeeping and picker rows.
  * A PRIVATE tmux server (`-L closed-pin-<uuid>`, `-f /dev/null`, its own
    TMUX_TMPDIR, killed in teardown) for close --pin, reopen and the live
    window preview.
stash.sh is always a fake (STASH_SH) that logs its arguments and answers
`rows` from a file. The agent detection and session lookup are fakes too
(lib-detect.sh / save-assistant-sessions.sh under the test's HOME): a `sleep
6001` is "claude", and its session id is only found while its pane is still
on the server, so an entry with an id proves the lookup ran before the kill.
`sleep 6002` is opencode and `sleep 6003` / `fakecodex` codex, whose fakes
also answer from the cwd-and-recency fallbacks the real plugin has: a pinned
close must refuse those and take only sources tied to the process.
HOME, XDG_STATE_HOME and TMPDIR are the test's temp dir. Run with unittest or
pytest.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

HERE = Path(__file__).resolve().parents[1]
SCRIPT = Path(os.environ.get("CLOSED_TABS_UNDER_TEST", HERE / "scripts" / "executable_closed-tabs.sh"))
TMUX = shutil.which("tmux")
ANSI = re.compile(r"\x1b\[[0-9;:?]*[A-Za-z]")
DAY = 86400

LIB_DETECT = r"""
detect_tool() {
    case "$1" in
    *"sleep 6001"*|fakeclaude*) echo claude ;;
    *"sleep 6002"*) echo opencode ;;
    *"sleep 6003"*|*fakecodex*) echo codex ;;
    esac
}
posix_quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
"""
# The plugin's emit_session, faked. The session id is in the state-file copy,
# but only handed out while the agent's pane still exists: a lookup after the
# kill finds nothing. Where the real one falls back to sources NOT tied to the
# process, so does this: opencode's DB-by-cwd (only with its 6th argument 1)
# answers "ses_db_other", codex's thread-DB heuristic "thread-from-db" (unless
# FAKE_CODEX_DB=0); like the real one, it never reads codex-<pid>.json.
SAVE = r"""
SESSION_FLAGS_FALLBACK_claude=""
extract_cli_args() { echo "--fake-args"; }
emit_session() {
    local tool="$2" apid="$3" db="${6:-1}" sid=""
    if tmux list-panes -a -F '#{pane_pid}' 2>/dev/null | grep -qx "$apid"; then
        case "$tool" in
        claude|opencode) sid=$(jq -r '.session_id // empty' "$STATE_DIR/$tool-$apid.json" 2>/dev/null) ;;
        esac
    fi
    [ -z "$sid" ] && [ "$tool" = opencode ] && [ "$db" = 1 ] && sid=ses_db_other
    [ "$tool" = codex ] && [ "${FAKE_CODEX_DB:-1}" = 1 ] && sid=thread-from-db
    [ -n "$sid" ] || return 0
    jq -cn --arg s "$sid" '{session_id: $s, cli_args: "", model: "", env: {}}' >"$PARTS_FILE"
}
"""
CODEX_SID = "01a19d8a-4290-7533-9bb9-afeaca0210bf"


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="closed-pin-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.bin = Path(self.tmp, "bin")
        self.bin.mkdir()
        (self.bin / "ai-exec").write_text("#!/bin/sh\nexit 1\n")      # describe never leaves
        (self.bin / "ai-exec").chmod(0o755)
        self.state = Path(self.tmp, "state", "tmux-closed-tabs")
        self.previews = self.state / "previews"
        self.previews.mkdir(parents=True)
        self.hist = self.state / "history.jsonl"
        self.stash_log = Path(self.tmp, "stash.log")
        self.stash_rows = Path(self.tmp, "stash.rows")
        self.stash = Path(self.tmp, "stash.sh")
        self.stash.write_text(
            "#!/bin/bash\n"
            f'printf "%s\\n" "$*" >> "{self.stash_log}"\n'
            f'case "$1" in\n'
            f'rows) cat "{self.stash_rows}" 2>/dev/null ;;\n'
            # stash.sh's own preview: the live pane, or nothing for a gone window.
            f'preview) [ -n "$2" ] && tmux capture-pane -ep -t "$2" 2>/dev/null ;;\n'
            # `composer`: empty, unless the test wrote why it is not.
            f'composer) [ -s "{self.tmp}/composer.why" ] && {{ cat "{self.tmp}/composer.why"; exit 3; }} ;;\n'
            f'esac\n'
            "exit 0\n")
        # snooze.sh, faked the same way: every call logged with the
        # CLOSED_TABS_SH it was handed.
        self.snooze_log = Path(self.tmp, "snooze.log")
        self.snooze = Path(self.tmp, "snooze.sh")
        self.snooze.write_text(
            "#!/bin/bash\n"
            f'printf "%s | %s\\n" "$*" "$CLOSED_TABS_SH" >> "{self.snooze_log}"\n'
            "exit 0\n")
        self.env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.env.update(HOME=self.tmp, TMPDIR=self.tmp + "/", XDG_STATE_HOME=os.path.join(self.tmp, "state"),
                        PATH=f"{self.bin}:{self.env.get('PATH', '/usr/bin:/bin')}",
                        NOTIFY_SH=os.path.join(self.tmp, "no-notify"), NOTIFY_TMUX="true",
                        STASH_SH=str(self.stash), SNOOZE_SH=str(self.snooze),
                        TMUX_ASSISTANT_RESURRECT_DIR=os.path.join(self.tmp, "ard"))
        Path(self.tmp, "ard").mkdir()

    # -- helpers ---------------------------------------------------------
    def run_script(self, *args, rc=0, shell="bash"):
        r = subprocess.run([shell, str(SCRIPT), *args], env=self.script_env(), capture_output=True,
                           text=True, timeout=30)
        if rc is not None:
            self.assertEqual(r.returncode, rc, (args, r.stdout, r.stderr))
        return r

    def script_env(self):
        return self.env

    def write(self, *entries):
        self.hist.write_text("".join(json.dumps(e) + "\n" for e in entries))

    def entries(self):
        if not self.hist.exists():
            return []
        return [json.loads(l) for l in self.hist.read_text().splitlines() if l.strip()]

    def ids(self):
        return [e["id"] for e in self.entries()]

    def fake_fzf(self):
        """Put an fzf on PATH that records its arguments (NUL-separated: the
        header has a newline in it) and swallows the rows; `fzf_call` reads
        them back after a `pick`."""
        self.fzf_args = Path(self.tmp, "fzf.args")
        (self.bin / "fzf").write_text(f'#!/bin/sh\nprintf "%s\\0" "$@" > "{self.fzf_args}"\ncat >/dev/null\n')
        (self.bin / "fzf").chmod(0o755)

    def fzf_call(self, *pick_args):
        """`pick <args>` with the fake fzf: {"prompt", "header" (ANSI-free),
        "binds" (every --bind value), "argv"}."""
        self.run_script("pick", *pick_args)
        argv = self.fzf_args.read_text().split("\0")[:-1]
        val = lambda flag: argv[argv.index(flag) + 1]
        prompt = next(a.split("=", 1)[1] for a in argv if a.startswith("--prompt="))
        binds = [argv[i + 1] for i, a in enumerate(argv) if a == "--bind"]
        return {"prompt": prompt, "header": ANSI.sub("", val("--header")), "binds": binds, "argv": argv}

    def preview(self, id_, text="screen\n", age=0):
        p = self.previews / f"{id_}.ansi"
        p.write_text(text)
        if age:
            t = time.time() - age
            os.utime(p, (t, t))
        return p

    def stash_calls(self, want=None, timeout=5.0):
        """The fake stash.sh's calls; with `want`, wait until that line is there."""
        end = time.time() + timeout
        while True:
            calls = self.stash_log.read_text().splitlines() if self.stash_log.exists() else []
            if want is None or want in calls:
                return calls
            if time.time() > end:
                self.fail(f"stash.sh never got {want!r}: {calls}")
            time.sleep(0.05)

    def snooze_calls(self, want=None, timeout=5.0):
        """The fake snooze.sh's calls ("<args> | <CLOSED_TABS_SH>"); with
        `want` (the args), wait until such a call is there."""
        end = time.time() + timeout
        while True:
            calls = self.snooze_log.read_text().splitlines() if self.snooze_log.exists() else []
            if want is None or any(c.split(" | ")[0] == want for c in calls):
                return calls
            if time.time() > end:
                self.fail(f"snooze.sh never got {want!r}: {calls}")
            time.sleep(0.05)


def entry(id_, ts, **kw):
    e = {"id": id_, "ts": ts, "session": "main", "tmux_session": "$0", "session_created": "",
         "index": 1, "cwd": "/", "label": f"tab {id_}", "tool": "", "session_id": "", "cmd": ""}
    e.update(kw)
    return e


@unittest.skipUnless(shutil.which("jq"), "jq not installed")
class Bookkeeping(Base):
    """History and picker logic; tmux is a recorder, no server."""

    def setUp(self):
        super().setUp()
        self.tmux_log = Path(self.tmp, "tmux.log")
        (self.bin / "tmux").write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> "{self.tmux_log}"\nexit 0\n')
        (self.bin / "tmux").chmod(0o755)
        self.now = int(time.time())

    def prune(self):
        self.run_script("pick-popup", "main", "")

    def test_prune_ages_out_only_unpinned_entries(self):
        old = self.now - 40 * DAY
        self.write(entry("a", old), entry("b", old, pinned=True, stashed_ts=old), entry("c", self.now))
        pa, pb = self.preview("a", age=3600), self.preview("b", age=3600)
        self.prune()
        self.assertEqual(self.ids(), ["b", "c"])
        self.assertFalse(pa.exists())
        self.assertTrue(pb.exists())

    def test_the_cap_counts_unpinned_entries_only(self):
        pinned = [entry(f"p{i}", self.now - 10, pinned=True, stashed_ts=self.now) for i in range(3)]
        unpinned = [entry(f"u{i}", self.now - 5) for i in range(405)]
        # Pinned ones at the very start (the oldest lines) and in the middle.
        self.write(pinned[0], pinned[1], *unpinned[:200], pinned[2], *unpinned[200:])
        self.prune()
        ids = self.ids()
        self.assertEqual(len(ids), 403)
        self.assertEqual([i for i in ids if i.startswith("p")], ["p0", "p1", "p2"])
        self.assertEqual([i for i in ids if i.startswith("u")], [f"u{i}" for i in range(5, 405)])
        self.assertEqual(ids[:2], ["p0", "p1"])                # pinned ones stay where they were

    def test_pin_and_unpin(self):
        self.write(entry("a", self.now - 100), entry("b", self.now - 50), entry("c", self.now - 10))
        self.run_script("pin", "a")
        a = self.entries()[0]
        self.assertTrue(a["pinned"])
        self.assertAlmostEqual(a["stashed_ts"], self.now, delta=5)
        self.stash_calls("publish-count")
        self.stash_log.unlink()
        # Unpinned: back in the backlog as its newest entry, its clock restarted.
        self.run_script("unpin", "a")
        es = self.entries()
        self.assertEqual([e["id"] for e in es], ["b", "c", "a"])
        self.assertNotIn("pinned", es[2])
        self.assertNotIn("stashed_ts", es[2])
        self.assertGreaterEqual(es[2]["ts"], self.now)
        self.stash_calls("publish-count")
        # Unpinning an unpinned entry changes nothing (and publishes nothing).
        self.stash_log.unlink()
        self.run_script("unpin", "b")
        self.assertEqual(self.ids(), ["b", "c", "a"])
        time.sleep(0.3)
        self.assertEqual(self.stash_calls(), [])
        # No such entry: an error.
        self.run_script("pin", "nope", rc=1)

    def test_forget_unpins_a_pinned_entry_and_deletes_an_unpinned_one(self):
        self.write(entry("a", self.now - 100, pinned=True, stashed_ts=self.now - 100),
                   entry("b", self.now - 50), entry("c", self.now - 10))
        pa, pb, pc = self.preview("a"), self.preview("b"), self.preview("c")
        self.run_script("forget", "a", "b")
        es = self.entries()
        self.assertEqual([e["id"] for e in es], ["c", "a"])
        self.assertNotIn("pinned", es[1])
        self.assertTrue(pa.exists())             # still an entry: keeps its snapshot
        self.assertFalse(pb.exists())
        self.assertTrue(pc.exists())
        self.stash_calls("publish-count")
        # Forgetting it again, now in the backlog, deletes it.
        self.run_script("forget", "a")
        self.assertEqual(self.ids(), ["c"])
        self.assertFalse(pa.exists())

    def test_subagents_are_never_rows(self):
        """2026-12-18: no subagent is an item. One that closed on its own has
        no row, is not counted and never fills the cap; a family's members
        fold into their root's row; a child stashed by hand keeps its row."""
        n = self.now
        self.write(entry("par", n - 500, group="g1", group_ord=0),
                   entry("k1", n - 500, group="g1", group_ord=1, spawn_id="s-aaa1"),
                   entry("k2", n - 500, group="g1", group_ord=2, spawn_id="s-aaa2"),
                   entry("lone", n - 300, spawn_id="s-bbb1", parent_sid="sid-x"),
                   entry("plain", n - 200),
                   entry("orph", n - 100, group="g2", group_ord=1, spawn_id="s-ccc1"),     # its root is gone
                   entry("sp", n - 50, pinned=True, stashed_ts=n - 50, group="g3", group_ord=0),
                   entry("sk", n - 50, pinned=True, stashed_ts=n - 50, group="g3", group_ord=1, spawn_id="s-ddd1"),
                   entry("hand", n - 40, pinned=True, stashed_ts=n - 40, spawn_id="s-eee1"))
        rows = self.rows()
        self.assertEqual([r[0] for r in rows], ["b:orph", "b:plain", "b:par"])
        self.assertIn("+2 subagents", rows[2][1])
        self.assertNotIn("subagent", rows[1][1])
        shelf = self.rows("--tab", "shelf")
        self.assertEqual([r[0] for r in shelf], ["-", "p:hand", "p:sp"])
        self.assertIn("+1 subagent", shelf[2][1])
        self.assertNotIn("+1 subagents", shelf[2][1])
        # The tab bar counts rows.
        self.fake_fzf()
        hdr = self.fzf_call("main", "")["header"]
        self.assertIn("Backlog 3", hdr)
        self.assertIn("Snoozed 2", hdr)
        # The cap: lone subagents neither count nor go.
        kids = [entry(f"c{i}", n - 5, spawn_id=f"s-k{i}") for i in range(50)]
        self.write(*kids, *[entry(f"u{i}", n - 5) for i in range(400)])
        self.prune()
        self.assertEqual(len(self.ids()), 450)
        self.write(*kids, *[entry(f"u{i}", n - 5) for i in range(402)])
        self.prune()
        ids = self.ids()
        self.assertEqual(len([i for i in ids if i.startswith("c")]), 50)
        self.assertEqual([i for i in ids if i.startswith("u")], [f"u{i}" for i in range(2, 402)])

    def test_pinned_json(self):
        self.assertEqual(json.loads(self.run_script("pinned-json").stdout), [])
        self.write(entry("a", 1, pinned=True, stashed_ts=self.now - 100), entry("b", 2),
                   entry("c", 3, pinned=True, stashed_ts=self.now - 10))
        out = json.loads(self.run_script("pinned-json").stdout)
        self.assertEqual([e["id"] for e in out], ["c", "a"])
        self.assertTrue(all(e["pinned"] for e in out))

    def rows(self, *args):
        out = self.run_script("pick-rows", *args).stdout
        return [ANSI.sub("", l).split("\t") for l in out.split("\0")[:-1]]

    def test_picker_rows_per_tab(self):
        self.write(entry("old", self.now - 7200), entry("pin1", self.now - 3 * DAY, pinned=True,
                                                         stashed_ts=self.now - 2 * 3600, tool="claude"),
                   entry("new", self.now - 60),
                   entry("pin2", self.now - 100, pinned=True, stashed_ts=self.now - 30, tool="codex"))
        self.stash_rows.write_text(
            "usage: stash.sh …\n"                                              # not a row
            f"@7\x1fproj\x1fdev server\x1f{self.now - 3600}\x1ffrozen\x1f/tmp/web\n"
            f"@9\x1fmain\x1f\x1f{self.now - 5 * 60}\x1fidle\x1f/tmp/x\n")
        # The shelf tab: the Stashed section, its heading on top.
        rows = self.rows("--tab", "shelf")
        self.assertEqual([r[0] for r in rows], ["-", "p:pin2", "w:@9", "w:@7", "p:pin1"])
        self.assertIn("Stashed", rows[0][1])
        # Ages: a stashed row from when it was stashed.
        self.assertTrue(rows[1][1].startswith("just now"), rows[1])
        self.assertTrue(rows[3][1].startswith("1h ago"), rows[3])
        self.assertTrue(rows[4][1].startswith("2h ago"), rows[4])
        self.assertIn("frozen", rows[3][1])
        self.assertIn("dev server", rows[3][1])
        self.assertIn("from proj", rows[3][1])
        self.assertIn("shell in x", rows[2][1])
        # Two lines: when, title and where; then what it is and its description.
        self.assertEqual([l.split() for l in rows[3][1].split("\n")],
                         [["1h", "ago", "dev", "server", "/tmp/web"], ["frozen", "from", "proj"]])
        # --stashed is the shelf tab's old name.
        self.assertEqual(self.rows("--stashed"), rows)
        # The backlog tab (the default): unpinned only, newest closed first,
        # aged from the close, no heading (the tab bar names it) and no
        # stash.sh call at all.
        self.stash_log.unlink(missing_ok=True)
        backlog = self.rows()
        self.assertEqual([r[0] for r in backlog], ["b:new", "b:old"])
        self.assertTrue(backlog[0][1].startswith("1m ago"), backlog[0])
        self.assertEqual(self.rows("--tab", "backlog"), backlog)
        self.assertEqual(self.stash_calls(), [])
        # No stash windows and nothing pinned: an empty shelf, no heading.
        self.stash_rows.unlink()
        self.write(entry("x", self.now))
        self.assertEqual([r[0] for r in self.rows()], ["b:x"])
        self.assertEqual(self.rows("--tab", "shelf"), [])
        self.assertEqual(self.rows("--stashed"), [])
        # Nothing at all.
        self.write()
        self.assertEqual(self.rows(), [])

    def pick_tab(self, prompt, *args, rc=0):
        env = dict(self.env, FZF_PROMPT=prompt)
        r = subprocess.run(["bash", str(SCRIPT), "pick-tab", *args], env=env, capture_output=True,
                           text=True, timeout=30)
        self.assertEqual(r.returncode, rc, (args, r.stdout, r.stderr))
        return ANSI.sub("", r.stdout)

    def test_pick_tab_switches_and_refreshes(self):
        self.write(entry("a", self.now - 50), entry("b", self.now - 40),
                   entry("p", self.now, pinned=True, stashed_ts=self.now),
                   entry("s", self.now, pinned=True, stashed_ts=self.now, wake_at=self.now + 600))
        self.stash_rows.write_text(f"@7\x1fproj\x1fweb\x1f{self.now}\x1ffrozen\x1f/tmp\n")
        reload = lambda tab: f"pick-rows --tab {tab})"
        # ⇥ on the backlog: the shelf, with its prompt, the two-line header
        # (tab bar with both counts, then the shelf's keys), the pick and the
        # query dropped, its rows reloaded through this same copy.
        out = self.pick_tab("backlog > ", "other")
        self.assertTrue(out.startswith("change-prompt(stashed > )+change-header("), out)
        bar, hint = out.split("change-header(", 1)[1].split(")+", 1)[0].split("\n")
        self.assertIn("Backlog 2", bar)
        self.assertIn("󰒲 Stashed · 󰀠 Snoozed 3", bar)                  # 2 pinned + 1 window
        self.assertLess(bar.index("Backlog"), bar.index("Stashed"))      # Backlog is the first tab
        self.assertIn("⌃s unstash", hint)
        self.assertIn("⌃x → backlog", hint)
        self.assertIn("⇥ Backlog", hint)
        for action in ("+clear-query", "+deselect-all"):
            self.assertIn(action, out)
        self.assertIn(f"bash '{SCRIPT}' {reload('shelf')}", out)
        self.assertIn(f"XDG_STATE_HOME='{self.env['XDG_STATE_HOME']}'", out)
        self.assertTrue(out.rstrip("\n").endswith(reload("shelf")), out)
        # ⇥ (or ⇧⇥) on the shelf: back to the backlog.
        out = self.pick_tab("stashed > ", "other")
        self.assertTrue(out.startswith("change-prompt(backlog > )+"), out)
        self.assertIn("⌃x forget", out)
        self.assertIn("⇥ Stashed", out)
        self.assertTrue(out.rstrip("\n").endswith(reload("backlog")), out)
        # No prompt known (fzf too old to export it): taken as the backlog.
        self.assertIn(reload("shelf"), self.pick_tab("", "other"))
        # A named tab.
        self.assertIn(reload("backlog"), self.pick_tab("stashed > ", "backlog"))
        # same (after ⌃s): the current tab reloaded and the counts redone, the
        # prompt, the query and the tab left as they are.
        self.write(entry("a", self.now - 50), entry("b", self.now - 40, pinned=True, stashed_ts=self.now),
                   entry("p", self.now, pinned=True, stashed_ts=self.now),
                   entry("s", self.now, pinned=True, stashed_ts=self.now, wake_at=self.now + 600))
        out = self.pick_tab("stashed > ", "same")
        self.assertTrue(out.startswith("change-header("), out)
        self.assertNotIn("change-prompt", out)
        self.assertNotIn("clear-query", out)
        self.assertIn("Backlog 1", out)
        self.assertIn("Snoozed 4", out)
        self.assertTrue(out.rstrip("\n").endswith(reload("shelf")), out)
        self.assertTrue(self.pick_tab("backlog > ", "same").rstrip("\n").endswith(reload("backlog")))
        # Anything else: refused.
        self.pick_tab("backlog > ", "sideways", rc=2)

    def test_suspended_and_pending_windows_read_as_such(self):
        self.stash_rows.write_text(
            f"@11\x1fproj\x1fOld agent\x1f{self.now - 3600}\x1fsuspended\x1f/tmp/a\n"
            f"@12\x1fwork\x1fresumer\x1f{self.now - 60}\x1fpending\x1f/tmp/b\n"
            f"@13\x1fproj\x1fodd\x1f{self.now - 7200}\x1fsomething-new\x1f/tmp/c\n")
        rows = self.rows("--stashed")
        self.assertEqual([r[0] for r in rows], ["-", "r:@12", "w:@11", "w:@13"])
        pending, suspended, odd = rows[1][1], rows[2][1], rows[3][1]
        self.assertIn("pending", pending)
        self.assertIn("resumer", pending)
        self.assertIn("resuming · on the bar in work", pending)
        self.assertIn("suspended", suspended)
        self.assertIn("from proj", suspended)
        self.assertNotIn("idle", odd)                  # an unknown state is not dressed up as idle
        self.assertIn("something", odd)

    def test_pick_act(self):
        self.write(entry("a", self.now - 100), entry("b", self.now - 50, pinned=True, stashed_ts=self.now))
        # ⌃s toggles: a backlog entry is pinned, a stashed one unpinned, a window left alone.
        self.run_script("pick-act", "ctrl-s", "", "", "b:a", "p:b", "w:@3", "-")
        es = {e["id"]: e for e in self.entries()}
        self.assertTrue(es["a"].get("pinned"))
        self.assertNotIn("pinned", es["b"])
        self.stash_calls("publish-count")
        self.assertNotIn("kill-many @3", self.stash_calls())
        # ⌃x: a stashed entry drops to the backlog, a backlog one is forgotten,
        # a window is discarded through stash.sh.
        self.stash_log.unlink()
        self.run_script("pick-act", "ctrl-x", "$1", "/dev/ttys999", "p:a", "b:b", "w:@3", "w:@4")
        es = self.entries()
        self.assertEqual([e["id"] for e in es], ["a"])
        self.assertNotIn("pinned", es[0])
        self.stash_calls("kill-many @3 @4")
        # ⏎ on windows: each handed to stash.sh unstash with the client.
        self.stash_log.unlink()
        self.run_script("pick-act", "", "$1", "/dev/ttys999", "w:@3", "w:@4")
        calls = self.stash_calls("unstash @4 /dev/ttys999")
        self.assertIn("unstash @3 /dev/ttys999", calls)

    def test_pick_act_on_a_pending_window(self):
        notes = Path(self.tmp, "notes.log")
        Path(self.env["NOTIFY_SH"]).write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> "{notes}"\n')
        Path(self.env["NOTIFY_SH"]).chmod(0o755)
        # ⌃x: on the bar already — left for closing there, and said so; the
        # parked window beside it is still discarded.
        self.run_script("pick-act", "ctrl-x", "", "/dev/ttys999", "r:@5", "w:@6")
        calls = self.stash_calls("kill-many @6")
        self.assertFalse([c for c in calls if "@5" in c], calls)
        self.assertIn("already back on the bar", notes.read_text())
        # ⌃s: nothing at all.
        self.stash_log.unlink()
        self.run_script("pick-act", "ctrl-s", "", "", "r:@5")
        time.sleep(0.2)
        self.assertEqual(self.stash_calls(), [])
        # ⏎: its resume, through stash.sh unstash.
        self.run_script("pick-act", "", "", "/dev/ttys999", "r:@5")
        self.stash_calls("unstash @5 /dev/ttys999")

    def test_preview_keys(self):
        self.preview("a", "the screen\n")
        self.assertEqual(self.run_script("preview", "p:a").stdout, "the screen\n")
        self.assertEqual(self.run_script("preview", "b:a").stdout, "the screen\n")
        self.assertEqual(self.run_script("preview", "a").stdout, "the screen\n")
        self.assertEqual(self.run_script("preview", "-").stdout, "")
        self.assertEqual(self.run_script("preview", "b:zz").stdout, "(no snapshot)\n")

    def test_each_tab_has_its_own_header(self):
        self.fake_fzf()
        self.write(entry("a", self.now, pinned=True, stashed_ts=self.now), entry("b", self.now),
                   entry("c", self.now))
        backlog, shelf = self.fzf_call("$1", ""), self.fzf_call("--stashed", "$1", "")
        self.assertEqual(backlog["prompt"], "backlog > ")
        self.assertEqual(shelf["prompt"], "stashed > ")
        for call in (backlog, shelf):
            bar, hint = call["header"].split("\n")
            self.assertIn(" Backlog 2", bar)
            self.assertIn("󰒲 Stashed · 󰀠 Snoozed 1", bar)
            self.assertIn("⏎ restore", hint)
            self.assertIn("⇧↑/⇧↓ several", hint)
            self.assertNotIn("Tab", hint)
        bhint, shint = backlog["header"].split("\n")[1], shelf["header"].split("\n")[1]
        self.assertIn("⌃x forget", bhint)
        self.assertIn("⌃s stash ", bhint)
        self.assertIn("⇥ Stashed", bhint)
        self.assertNotIn("forget", shint)
        self.assertIn("⌃x → backlog", shint)
        self.assertIn("⌃s unstash", shint)
        self.assertIn("⇥ Backlog", shint)
        # The active tab is drawn in reverse video, the other dim.
        self.run_script("pick", "$1", "")
        raw = self.fzf_args.read_text().split("\0")
        bar = raw[raw.index("--header") + 1].split("\n")[0]
        self.assertLess(bar.index("\x1b[1;7m"), bar.index("Backlog"))
        self.assertLess(bar.index("\x1b[2m"), bar.index("Stashed"))
        self.assertGreater(bar.index("\x1b[2m"), bar.index("Backlog"))

    def test_tab_switches_tabs_and_no_longer_multi_selects(self):
        self.fake_fzf()
        self.write(entry("b", self.now))
        binds = self.fzf_call("$1", "")["binds"]
        tab = [b for b in binds if b.startswith(("tab:", "btab:"))]
        self.assertEqual(len(tab), 2, binds)
        for b in tab:
            self.assertIn(":transform:", b)
            self.assertTrue(b.endswith(f"bash '{SCRIPT}' pick-tab other"), b)
        self.assertIn("shift-down:toggle+down,shift-up:toggle+up,ctrl-a:select-all,ctrl-d:deselect-all", binds)
        # ⌃s reloads the CURRENT tab, through pick-tab same.
        [ctrl_s] = [b for b in binds if b.startswith("ctrl-s:")]
        self.assertTrue(ctrl_s.endswith("+deselect-all+transform:" + f"XDG_STATE_HOME='{self.env['XDG_STATE_HOME']}'"
                                        f" STASH_SH='{self.stash}' SNOOZE_SH='{self.snooze}' bash '{SCRIPT}' pick-tab same"),
                        ctrl_s)
        # The cursor: the top match with a query; else the first row, which
        # is line 2 under the shelf's first heading, line 1 on the backlog.
        [load] = [b for b in binds if b.startswith("load:")]
        sh = load.split(":", 2)[2]
        for prompt, query, want in (("backlog > ", "", "first"), ("stashed > ", "", "pos(2)"),
                                    ("stashed > ", "x", "first"), ("backlog > ", "x", "first")):
            with self.subTest(prompt=prompt, query=query):
                r = subprocess.run(["sh", "-c", sh], env=dict(self.env, FZF_PROMPT=prompt, FZF_QUERY=query),
                                   capture_output=True, text=True)
                self.assertEqual(r.stdout.strip(), want)

    @unittest.skipUnless(shutil.which("fzf"), "fzf not installed")
    def test_the_real_fzf_takes_the_rows_and_flags(self):
        # The picker's own argv, filtering instead of drawing: every flag and
        # colour is one this fzf knows, a two-line row is ONE item, the text
        # of either line finds it, and only its key comes back.
        self.fake_fzf()
        self.write(entry("a", self.now, desc="fix the flux capacitor"), entry("b", self.now))
        argv = self.fzf_call("$1", "")["argv"]
        rows = self.run_script("pick-rows").stdout
        for query, want in (("flux", "b:a"), ("tab", "b:b b:a")):
            r = subprocess.run([shutil.which("fzf"), *argv, "--filter", query], input=rows,
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stderr, "")
            self.assertEqual(sorted(r.stdout.split()), sorted(want.split()))

    def test_a_wide_screen_is_fitted_to_the_preview(self):
        bg, off = "\x1b[48;5;237m", "\x1b[0m"
        self.preview("a", "─" * 200 + "\n" + "── title " + "─" * 191 + "\n" + bg + "> hi" + " " * 196 + off + "\n"
                     + "word " * 30 + "\nshort   \n\n" + bg + "   " + off + "\n")
        self.env["FZF_PREVIEW_COLUMNS"] = "80"
        out = self.run_script("preview", "b:a").stdout.splitlines()
        self.assertEqual(out[0], "─" * 80)
        self.assertEqual(out[1], "── title " + "─" * 71)
        self.assertEqual(out[2], bg + "> hi" + off)             # the padding went, its colour ends
        self.assertEqual(out[3], ("word " * 30).rstrip())       # words are left to wrap
        self.assertEqual(out[4:], ["short   "])                 # fits: untouched; blank rows dropped
        # The agent's scrollbar goes; a table's own border, on few rows, stays;
        # a status line's wide gap closes just enough to fit.
        rows = ["row %d" % i for i in range(5)] + ["✅ ok"] + ["left" + " " * 80 + "right"]
        self.preview("s", "".join(r.ljust(99 - r.count("✅")) + "│\n" for r in rows) + "│ a │\n")
        out = self.run_script("preview", "b:s").stdout.splitlines()
        self.assertEqual([l.rstrip() for l in out[:6]], rows[:6])
        self.assertEqual(out[6], "left" + " " * 71 + "right")
        self.assertEqual(out[7], "│ a │")
        # No fzf around it: the screen as it is.
        del self.env["FZF_PREVIEW_COLUMNS"]
        self.assertEqual(self.run_script("preview", "a").stdout.splitlines()[0], "─" * 200)

    def test_the_picker_opens_on_a_tab_with_rows(self):
        self.fake_fzf()

        def prompt(*args):
            return self.fzf_call(*args, "$1", "")["prompt"]
        # Both tabs have rows: Backlog by default, the shelf with --stashed.
        self.write(entry("b", self.now), entry("p", self.now, pinned=True, stashed_ts=self.now))
        self.assertEqual(prompt(), "backlog > ")
        self.assertEqual(prompt("--stashed"), "stashed > ")
        # An empty backlog gives way to the shelf, and the reverse.
        self.write(entry("p", self.now, pinned=True, stashed_ts=self.now))
        self.assertEqual(prompt(), "stashed > ")
        self.write()
        self.stash_rows.write_text(f"@7\x1fproj\x1fweb\x1f{self.now}\x1ffrozen\x1f/tmp\n")
        self.assertEqual(prompt(), "stashed > ")                  # a stash window alone counts
        self.stash_rows.unlink()
        self.write(entry("b", self.now))
        self.assertEqual(prompt("--stashed"), "backlog > ")
        # Both empty: the tab asked for.
        self.write()
        self.assertEqual(prompt(), "backlog > ")
        self.assertEqual(prompt("--stashed"), "stashed > ")

    def popups(self):
        return [l for l in (self.tmux_log.read_text().splitlines() if self.tmux_log.exists() else [])
                if l.startswith("display-popup")]

    def test_pick_popup_stashed(self):
        self.write(entry("a", self.now))
        # Nothing pinned, no stash windows: --stashed has nothing to show.
        self.run_script("pick-popup", "--stashed", "$1", "/dev/ttys999")
        self.assertEqual(self.popups(), [])
        self.run_script("pick-popup", "$1", "/dev/ttys999")
        [p] = self.popups()
        self.assertIn(" pick '$1' '/dev/ttys999'", p)
        self.assertIn(f"STASH_SH='{self.stash}'", p)
        self.assertIn("-w 100% -h 100%", p)               # the whole client
        self.tmux_log.unlink()
        # A stash window alone is enough, for both.
        self.write()
        self.stash_rows.write_text(f"@7\x1fproj\x1fweb\x1f{self.now}\x1ffrozen\x1f/tmp\n")
        self.run_script("pick-popup", "$1", "/dev/ttys999", "--stashed")
        [p] = self.popups()
        self.assertIn(" pick --stashed '$1' '/dev/ttys999'", p)
        # A pinned entry too.
        self.stash_rows.unlink()
        self.tmux_log.unlink()
        self.write(entry("a", self.now, pinned=True, stashed_ts=self.now))
        self.run_script("pick-popup", "--stashed", "$1", "")
        self.assertEqual(len(self.popups()), 1)


class ServerBase(Base):
    """A private tmux server and the fake agent plugin (no tests of its own;
    test_closed_tabs_snooze.py builds on it too)."""

    def setUp(self):
        super().setUp()
        self.sock = "closed-pin-" + uuid.uuid4().hex[:12]
        sockdir = tempfile.mkdtemp(prefix="cpn-", dir="/private/tmp")   # short: sun_path
        self.addCleanup(shutil.rmtree, sockdir, True)
        self.env.update(TERM="xterm-256color", TMUX_TMPDIR=sockdir)
        self.addCleanup(self.kill_server)
        self.t("new-session", "-d", "-s", "main", "-x", "120", "-y", "38", "sleep 600")
        for opt, val in (("exit-empty", "off"), ("default-shell", "/bin/sh")):
            self.t("set", "-g", opt, val)
        self.path = self.t("display", "-p", "#{socket_path}")
        plug = Path(self.tmp, ".config", "tmux", "plugins", "tmux-assistant-resurrect", "scripts")
        plug.mkdir(parents=True)
        (plug / "lib-detect.sh").write_text(LIB_DETECT)
        (plug / "save-assistant-sessions.sh").write_text(SAVE)

    def kill_server(self):
        subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "kill-server"], env=self.env,
                       capture_output=True, timeout=10)

    def t(self, *args):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, (args, r.stderr))
        return r.stdout.strip()

    def script_env(self):
        return dict(self.env, TMUX=f"{self.path},0,0")

    def panes(self):
        return self.t("list-panes", "-a", "-F", "#{pane_id}").split()

    def agent_tab(self, sid="11111111-2222-3333-4444-555555555555"):
        pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}", "exec sleep 6001")
        pid = self.t("display", "-p", "-t", pane, "#{pane_pid}")
        if sid:
            Path(self.tmp, "ard", f"claude-{pid}.json").write_text(json.dumps({"session_id": sid}))
        return pane


@unittest.skipUnless(TMUX and shutil.which("jq"), "tmux / jq not installed")
class OnAServer(ServerBase):
    """close --pin, reopen and the live preview against a private tmux server."""

    def test_close_pin_resolves_the_session_before_the_kill(self):
        pane = self.agent_tab()
        self.run_script("close", "--pin", pane)
        self.assertNotIn(pane, self.panes())
        [e] = self.entries()
        self.assertTrue(e["pinned"])
        self.assertAlmostEqual(e["stashed_ts"], e["ts"], delta=1)
        self.assertEqual(e["tool"], "claude")
        self.assertEqual(e["session_id"], "11111111-2222-3333-4444-555555555555")
        self.assertIn("--resume '11111111-2222-3333-4444-555555555555'", e["cmd"])
        self.assertTrue((self.previews / f"{e['id']}.ansi").exists())
        self.stash_calls("publish-count")

    def test_no_describe_is_a_close_like_any_other(self):
        # route --undo closes a tab that is seconds old: the same entry, minus
        # the detached label job (which this harness cannot observe: its
        # ai-exec never answers). Before the flag, the word was taken as the pane.
        pane = self.agent_tab()
        self.run_script("close", "--no-describe", pane)
        self.assertNotIn(pane, self.panes())
        [e] = self.entries()
        self.assertEqual(e["tool"], "claude")
        self.assertNotIn("pinned", e)
        pane = self.agent_tab()
        self.run_script("close", "--pin", "--no-describe", pane)
        self.assertNotIn(pane, self.panes())
        self.assertEqual(len(self.entries()), 2)

    def test_a_plain_close_still_resolves_after_the_kill(self):
        # The contrast that makes the test above mean something: the fake only
        # answers while the pane lives, and a plain close asks after the kill.
        pane = self.agent_tab()
        self.run_script("close", pane)
        [e] = self.entries()
        self.assertEqual((e["tool"], e["session_id"]), ("claude", ""))
        self.assertNotIn("pinned", e)
        time.sleep(0.3)
        self.assertNotIn("publish-count", self.stash_calls())

    # -- never used: an agent nobody asked anything is closed, not kept --------
    def fresh_tab(self, name="fakeclaude", args="--noprofile --norc"):
        # A shell waiting at its prompt under an agent's argv: options only.
        pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}",
                      f"exec bash -c 'exec -a {name} bash {args}'")
        end = time.time() + 5
        while name not in subprocess.run(["ps", "-o", "args=", "-p", self.t("display", "-p", "-t", pane, "#{pane_pid}")],
                                         capture_output=True, text=True).stdout.split(" ")[0]:
            self.assertLess(time.time(), end, "the fake agent never started")
            time.sleep(0.05)
        return pane

    def close_told(self, pane, *args):
        r = subprocess.run(["bash", str(SCRIPT), *(args or ("close",)), pane], capture_output=True, text=True,
                           env=dict(self.script_env(), CLOSED_TABS_TELL="1"), timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn(pane, self.panes())
        return r.stdout.strip()

    def test_an_agent_never_asked_anything_is_not_recorded(self):
        for args in (("close",), ("close-family",)):
            with self.subTest(args=args):
                self.assertEqual(self.close_told(self.fresh_tab(), *args), "not-kept")
                self.assertEqual(self.entries(), [])
                self.assertEqual(list(self.previews.iterdir()), [])
        # Without CLOSED_TABS_TELL a key binding's close prints nothing.
        self.assertEqual(self.run_script("close", self.fresh_tab()).stdout, "")
        self.assertEqual(self.entries(), [])

    def test_an_unused_agent_that_has_not_drawn_its_box_is_not_recorded(self):
        Path(self.tmp, "composer.why").write_text("can't find the agent to read its composer\n")
        self.assertEqual(self.close_told(self.fresh_tab()), "not-kept")
        self.assertEqual(self.entries(), [])

    def test_anything_that_says_it_was_used_is_recorded(self):
        def stamped(opt):
            def f(pane):
                self.t("set", "-w", "-t", pane, opt, "1798241654")
            return f
        cases = [("prompted", {}, stamped("@agent_turn_start"), None),
                 ("his prompt", {}, stamped("@thread_at"), None),
                 ("a finished turn", {}, stamped("@agent_turn_end"), None),
                 ("a subagent", {}, lambda p: self.t("set", "-w", "-t", p, "@agent_spawn_id", "s-abc"), None),
                 ("resumed", {"args": "--noprofile --norc --resume 11111111-2222-3333-4444-555555555555"}, None, None),
                 ("a launch prompt", {"args": "--noprofile fix"}, None, None),
                 ("a draft", {}, None, "unsent text in the agent's composer\n")]
        for n, (what, kw, act, why) in enumerate(cases, 1):
            with self.subTest(what=what):
                w = Path(self.tmp, "composer.why")
                w.write_text(why or "")
                if "resume" in kw.get("args", "") or "fix" in kw.get("args", ""):
                    pane = self.argv_tab(kw["args"])
                else:
                    pane = self.fresh_tab(**kw)
                if act:
                    act(pane)
                self.assertEqual(self.close_told(pane), "")
                self.assertEqual(len(self.entries()), n)

    def argv_tab(self, args):
        # perl keeps running whatever its argv says; $0 is what ps shows.
        pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}",
                      f"exec perl -e '$0 = \"fakeclaude {args}\"; sleep 600'")
        end = time.time() + 5
        while not subprocess.run(["ps", "-o", "args=", "-p", self.t("display", "-p", "-t", pane, "#{pane_pid}")],
                                 capture_output=True, text=True).stdout.startswith("fakeclaude"):
            self.assertLess(time.time(), end, "the fake agent never started")
            time.sleep(0.05)
        return pane

    def test_a_conversation_opened_inside_it_is_recorded(self):
        # codex's lookup names a thread; with text in its rollout, it was used.
        self.assertEqual(self.close_told(self.fresh_tab("fakecodex")), "not-kept")
        roll = Path(self.tmp, ".codex", "sessions", "rollout-1-thread-from-db.jsonl")
        roll.parent.mkdir(parents=True)
        roll.write_text(json.dumps({"type": "response_item", "payload": {
            "type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello"}]}}) + "\n")
        self.assertEqual(self.close_told(self.fresh_tab("fakecodex")), "")
        [e] = self.entries()
        self.assertEqual(e["session_id"], "thread-from-db")

    def test_pin_and_no_describe_always_record(self):
        pane = self.fresh_tab()
        pid = self.t("display", "-p", "-t", pane, "#{pane_pid}")
        Path(self.tmp, "ard", f"claude-{pid}.json").write_text(json.dumps({"session_id": "abc"}))
        self.run_script("close", "--pin", pane)
        self.run_script("close", "--no-describe", self.fresh_tab())
        self.assertEqual(len(self.entries()), 2)

    def test_close_pin_refuses_without_an_agent_or_a_session_id(self):
        shell = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}", "sleep 600")
        nosid = self.agent_tab(sid=None)
        for pane, why in ((shell, "no agent"), (nosid, "session id")):
            with self.subTest(why):
                r = self.run_script("close", "--pin", pane, rc=3)
                self.assertIn(why, r.stderr)
                self.assertIn(pane, self.panes())
        self.assertEqual(self.entries(), [])
        time.sleep(0.2)
        self.assertEqual(list(self.previews.iterdir()), [])
        self.assertEqual(self.stash_calls(), [])

    # -- pinning only takes a session tied to this very process ----------
    def tab(self, command):
        pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}", command)
        return pane, self.t("display", "-p", "-t", pane, "#{pane_pid}")

    def refused(self, pane):
        n = len(self.entries())
        r = self.run_script("close", "--pin", pane, rc=3)
        self.assertIn("couldn't tie the session to this tab", r.stderr)
        self.assertIn(pane, self.panes())
        self.assertEqual(len(self.entries()), n)

    def pinned(self, pane):
        self.run_script("close", "--pin", pane)
        self.assertNotIn(pane, self.panes())
        e = self.entries()[-1]
        self.assertTrue(e["pinned"])
        return e

    def test_opencode_pins_only_from_argv_or_its_state_file(self):
        # A plain close takes the DB's newest session in the cwd (the fake's
        # stand-in for another opencode in the same directory) ...
        pane, _ = self.tab("exec sleep 6002")
        self.run_script("close", pane)
        self.assertEqual(self.entries()[0]["session_id"], "ses_db_other")
        self.hist.unlink()
        # ... a pinned one never does.
        pane, pid = self.tab("exec sleep 6002")
        self.refused(pane)
        Path(self.tmp, "ard", f"opencode-{pid}.json").write_text(json.dumps({"session_id": "ses_mine"}))
        e = self.pinned(pane)
        self.assertEqual((e["tool"], e["session_id"]), ("opencode", "ses_mine"))
        self.assertIn("-s 'ses_mine'", e["cmd"])

    def tracker(self, pid, pane, **over):
        start = " ".join(subprocess.run(["ps", "-p", pid, "-o", "lstart="], capture_output=True,
                                        text=True).stdout.split())
        rec = dict(session_id=CODEX_SID, ppid=int(pid), frontend_start=start,
                   env=dict(tmux_pane=pane, tmux_socket=self.path))
        rec.update(over)
        Path(self.tmp, "ard", f"codex-{pid}.json").write_text(json.dumps(rec))

    def test_codex_pins_only_a_thread_tied_to_the_process(self):
        # The plugin's answer here is its cwd/recency heuristic: a plain close
        # takes it, a pinned close refuses it.
        pane, _ = self.tab("exec sleep 6003")
        self.run_script("close", pane)
        self.assertEqual(self.entries()[0]["session_id"], "thread-from-db")
        self.hist.unlink()
        pane, pid = self.tab("exec sleep 6003")
        self.refused(pane)
        # A tracker record that is not this process's on this pane: refused.
        other = self.t("display", "-p", "-t", "=main:", "#{pane_id}")
        for bad in (dict(env=dict(tmux_pane=other, tmux_socket=self.path)),
                    dict(env=dict(tmux_pane=pane, tmux_socket="/elsewhere/default")),
                    dict(frontend_start="Thu Jan 1 00:00:00 2026"),          # a reused pid
                    dict(ppid=1)):
            with self.subTest(bad=bad):
                self.tracker(pid, pane, **bad)
                self.refused(pane)
        # The real one: its thread, not the heuristic's.
        self.tracker(pid, pane)
        e = self.pinned(pane)
        self.assertEqual((e["tool"], e["session_id"]), ("codex", CODEX_SID))
        self.assertIn(f"resume '{CODEX_SID}'", e["cmd"])

    def test_a_codex_pin_resumes_on_the_model_and_effort_it_last_ran_on(self):
        # Its rollout's last turn_context, not the config default: a pin (a
        # park, a snooze) brings it back as it was.
        d = Path(self.tmp, ".codex", "sessions", "2026", "12", "01")
        d.mkdir(parents=True)
        (d / f"rollout-2026-12-01T00-00-00-{CODEX_SID}.jsonl").write_text("".join(
            json.dumps(x, separators=(",", ":")) + "\n" for x in (
                {"type": "session_meta", "payload": {"id": CODEX_SID}},
                {"type": "turn_context", "payload": {"model": "gpt-6-luna", "effort": "low"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-sol", "effort": "high"}})))
        pane, pid = self.tab("exec sleep 6003")
        self.tracker(pid, pane)
        e = self.pinned(pane)
        self.assertTrue(e["cmd"].endswith(f" -m 'gpt-6.1-sol' -c 'model_reasoning_effort=high' resume '{CODEX_SID}'"),
                        e["cmd"])

    def test_codex_tied_by_session_tags_or_argv(self):
        tags = Path(self.tmp, ".codex", "session-tags.jsonl")
        tags.parent.mkdir()
        pane, pid = self.tab("exec sleep 6003")
        tags.write_text(json.dumps({"pid": int(pid) + 100000, "session": "not-mine"}) + "\n"
                        + json.dumps({"pid": int(pid), "session": "tagged-thread"}) + "\n")
        self.assertEqual(self.pinned(pane)["session_id"], "tagged-thread")
        # Launched as `codex resume <uuid>`, and the plugin found nothing at
        # all: the argv's thread, with the plugin's cli_args.
        self.env["FAKE_CODEX_DB"] = "0"
        pane, _ = self.tab(f"exec perl -e 'sleep 600' fakecodex resume {CODEX_SID}")
        e = self.pinned(pane)
        self.assertEqual(e["session_id"], CODEX_SID)
        self.assertIn("--fake-args", e["cmd"])
        # A uuid in argv that is not a `resume` operand ties nothing.
        pane, _ = self.tab(f"exec perl -e 'sleep 600' fakecodex --note {CODEX_SID}")
        self.refused(pane)

    def windows(self):
        return self.t("list-windows", "-t", "=main", "-F", "#{window_id}").split()

    def test_bare_reopen_skips_pinned_entries(self):
        now = int(time.time())
        self.write(entry("a", now - 100, cwd=self.tmp), entry("p", now - 10, cwd=self.tmp,
                                                               pinned=True, stashed_ts=now - 10))
        before = self.windows()
        self.run_script("reopen", "main", "")
        self.assertEqual(len(self.windows()), len(before) + 1)
        self.assertEqual(self.ids(), ["p"])
        # Nothing unpinned left: a bare reopen leaves the shelf alone.
        self.run_script("reopen", "main", "")
        self.assertEqual(self.ids(), ["p"])
        self.assertEqual(len(self.windows()), len(before) + 1)
        self.assertEqual(self.stash_calls(), [])
        # By id, a stashed one comes back and leaves the store.
        self.run_script("reopen", "main", "", "p")
        self.assertEqual(self.ids(), [])
        self.assertEqual(len(self.windows()), len(before) + 2)
        self.stash_calls("publish-count")

    def test_bare_reopen_skips_a_lone_subagent(self):
        now = int(time.time())
        self.write(entry("a", now - 100, cwd=self.tmp), entry("kid", now - 10, cwd=self.tmp, spawn_id="s-abc1"))
        before = self.windows()
        self.run_script("reopen", "main", "")
        self.assertEqual(self.ids(), ["kid"])
        self.assertEqual(len(self.windows()), len(before) + 1)
        # Only subagents left: nothing to reopen.
        self.run_script("reopen", "main", "")
        self.assertEqual(self.ids(), ["kid"])
        self.assertEqual(len(self.windows()), len(before) + 1)

    def test_reopen_never_starts_a_claude_session_twice(self):
        # closed-tabs.sh's own session_live (never agent-spawn's Python: ⌘Z
        # can't wait for its start-up): here a process resuming it.
        # tests/test_agent_spawn.py holds the two to the same answers.
        live = "0e3c1f9a-1111-4222-8333-123456789abc"
        calls = Path(self.tmp, "agent-spawn-calls")
        stub = Path(self.tmp, "agent-spawn")
        stub.write_text('#!/bin/sh\necho "$*" >> "%s"\nexit 1\n' % calls)
        stub.chmod(0o755)
        self.env["AGENT_SPAWN_BIN"] = str(stub)
        now = int(time.time())
        before = self.windows()
        rec = entry("c", now, cwd=self.tmp, tool="claude", session_id=live, cmd="claude --resume " + live)
        self.write(rec)
        p = subprocess.Popen(["python3", "-c", "import time; time.sleep(60)", "--resume", live])
        try:
            time.sleep(0.3)
            self.run_script("reopen", "main", "")
            self.assertEqual(self.windows(), before)
            self.assertEqual(self.ids(), ["c"])                 # kept in the history
        finally:
            p.kill()
            p.wait()
        # Not live any more: it comes back as ever.
        self.run_script("reopen", "main", "")
        self.assertEqual(len(self.windows()), len(before) + 1)
        self.assertEqual(self.ids(), [])
        self.assertNotIn("_session-live", calls.read_text() if calls.exists() else "")

    def test_reopen_never_starts_a_codex_session_twice(self):
        # Codex resumes by a positional: `codex [options] resume [options]
        # SID`, read only where codex is the command (itself, or run by node,
        # bun, a shell, or python on codex-max-context.py launch), as
        # agent-spawn's codex_resumed_ids reads it.
        live = "0e3c1f9a-5555-4222-8333-123456789abc"
        sleeper = Path(self.tmp, "bin-codex")
        sleeper.mkdir()
        for name in ("codex", "codex.js", "codex-max-context.py"):
            Path(sleeper, name).write_text("import time; time.sleep(60)\n")
        code = "__import__('time').sleep(60)"
        cx, mcx = str(Path(sleeper, "codex")), str(Path(sleeper, "codex-max-context.py"))
        cases = (
            (("codex", "-c", code, "resume", live), True),          # codex itself (-c takes a value)
            (("/opt/bin/codex", "-u", "-c", code, "-m", "x", "resume", "--all", live), True),
            (("node", cx, "resume", live), True),
            (("node", cx, "-m", "gpt-x", "-i", "a.png", "b.png", "--x", "resume", live, "a", "prompt"), True),
            (("node", cx, "-i", "a.png", "resume", live), False),   # -i takes every word up to an option
            (("bun", cx, "resume", live), True),
            (("sh", cx, "--profile", "p", "resume", live), True),
            (("python3", mcx, "launch", "resume", live), True),
            (("pgrep", "-c", code, "-f", "codex", "resume", live), False),
            (("grep", "-c", code, "codex", "resume", live), False),
            (("claude", "-c", code, "codex", "resume", live), False),
            (("node", cx, "exec", "resume", live), False),          # not codex's first positional
            (("node", cx, "resume", "--last"), False),
            (("node", cx, "-m", "resume", live), False),            # `resume` is -m's value
            (("node", cx, "resume", "--", live), False),
            (("node", cx, "resume", live + "x"), False),
            (("python3", mcx, "check", "resume", live), False),
        )
        for argv, want in cases:
            with self.subTest(argv=argv):
                p = subprocess.Popen(list(argv), executable=sys.executable)
                try:
                    time.sleep(0.3)
                    r = subprocess.run(["bash", str(SCRIPT), "session-live", live], env=self.script_env(),
                                       capture_output=True, text=True, timeout=20)
                    self.assertEqual(r.returncode, 0 if want else 1, r.stdout + r.stderr)
                    if want:
                        self.assertEqual(r.stdout.split()[:2], ["pid", str(p.pid)])
                finally:
                    p.kill()
                    p.wait()
        # ⌘Z's reopen: refused while it runs, the entry kept. (Its command a
        # fake: never a real codex.)
        fake = Path(self.bin, "codex")
        fake.write_text("#!/bin/sh\nexec sleep 60\n")
        fake.chmod(0o755)
        before = self.windows()
        self.write(entry("x", int(time.time()), cwd=self.tmp, tool="codex", session_id=live,
                         cmd="'%s' resume '%s'" % (fake, live)))
        p = subprocess.Popen(["node", cx, "resume", live], executable=sys.executable)
        try:
            time.sleep(0.3)
            self.run_script("reopen", "main", "")
            self.assertEqual((self.windows(), self.ids()), (before, ["x"]))
        finally:
            p.kill()
            p.wait()
        self.run_script("reopen", "main", "")
        self.assertEqual((len(self.windows()), self.ids()), (len(before) + 1, []))

    def test_a_window_rows_preview_comes_from_stash_sh(self):
        win = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{window_id}",
                     "printf 'live-screen-marker\\n'; exec sleep 600")

        def preview(key):
            end = time.time() + 5
            while True:
                out = self.run_script("preview", key).stdout
                if "live-screen-marker" in out or time.time() > end:
                    return out
                time.sleep(0.05)
        for key in (f"w:{win}", f"r:{win}"):
            out = preview(key)
            self.assertIn("live-screen-marker", out)
            self.assertTrue(out.endswith("live-screen-marker\n"), repr(out[-80:]))   # blank rows trimmed
        self.assertIn(f"preview {win}", self.stash_calls())     # stash.sh's (a snapshot for a suspended one)
        self.assertEqual(self.run_script("preview", "w:@9999").stdout, "(gone)\n")
        # No stash.sh: the live pane itself.
        self.env["STASH_SH"] = os.path.join(self.tmp, "no-stash.sh")
        self.assertTrue(preview(f"w:{win}").endswith("live-screen-marker\n"))

    # -- a reopen never lands in a hidden session ------------------------
    def hidden(self, name, how="option"):
        self.t("new-session", "-d", "-s", name, "sleep 600")
        if how == "option":
            self.t("set", "-t", name, "@space_hidden", "1")
        return self.t("display", "-p", "-t", f"={name}:", "#{session_id}")

    def reopened_in(self, rec, sess, tty):
        self.write(rec)
        self.run_script("reopen", sess, tty)
        self.assertEqual(self.entries(), [])
        # The newest window on the server is the reopened one.
        rows = self.t("list-windows", "-a", "-F", "#{window_id} #{session_name}").splitlines()
        return max(rows, key=lambda r: int(r.split()[0][1:])).split()[1]

    def test_reopen_never_lands_in_a_hidden_session(self):
        now = int(time.time())
        agents = self.hidden("agents")
        self.hidden("stash", how="name")                   # hidden by name alone
        self.t("set", "-g", "@space_hidden_sessions", "agents stash scratch")
        gone = entry("g", now, session="vanished", cwd=self.tmp)
        # No session and no client given (the sidebar, run-shell -b): main,
        # never tmux's "best" session.
        self.assertEqual(self.reopened_in(gone, "", ""), "main")
        # The client's session names a hidden one: main.
        self.assertEqual(self.reopened_in(gone, agents, ""), "main")
        # The entry's own session exists but is hidden (closed out of the stash
        # before origins were recorded): not back into it.
        self.assertEqual(self.reopened_in(entry("s", now, session="stash", cwd=self.tmp), "", ""), "main")
        # A visible client session is used as before.
        self.t("new-session", "-d", "-s", "proj", "sleep 600")
        proj = self.t("display", "-p", "-t", "=proj:", "#{session_id}")
        self.assertEqual(self.reopened_in(gone, proj, ""), "proj")

    def test_reopen_falls_back_to_the_clients_session_by_its_tty(self):
        now = int(time.time())
        agents = self.hidden("agents")
        self.t("new-session", "-d", "-s", "proj", "sleep 600")
        # A real client, attached to proj from a pane of a hidden host session.
        attach = f"env -u TMUX -u TMUX_PANE tmux -L {self.sock} -f /dev/null attach -t proj"
        self.t("new-session", "-d", "-s", "host", "-x", "120", "-y", "40", attach)
        self.t("set", "-t", "host", "@space_hidden", "1")
        end = time.time() + 5
        while not self.t("list-clients", "-F", "#{client_tty}") and time.time() < end:
            time.sleep(0.05)
        tty = self.t("list-clients", "-F", "#{client_tty}")
        self.assertTrue(tty)
        gone = entry("g", now, session="vanished", cwd=self.tmp)
        self.assertEqual(self.reopened_in(gone, "", tty), "proj")
        self.assertEqual(self.reopened_in(gone, agents, tty), "proj")

    def test_a_window_closed_out_of_the_stash_is_recorded_under_its_origin(self):
        self.t("new-session", "-d", "-s", "proj", "sleep 600")
        self.hidden("stash", how="name")
        pane = self.t("new-window", "-d", "-t", "=stash:", "-P", "-F", "#{pane_id}", "sleep 600")
        self.t("set", "-w", "-t", pane, "@stash_origin", "proj")
        self.run_script("close", pane)
        [e] = self.entries()
        self.assertEqual((e["session"], e["tmux_session"]), ("proj", ""))
        self.assertEqual(self.reopened_in(e, "", ""), "proj")


if __name__ == "__main__":
    unittest.main()
