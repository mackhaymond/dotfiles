"""AGENT SLEEP, the bash side (docs/agent-tab-indicator.md `@agent_asleep`).

A sleeping agent tab (@agent_asleep "<epoch> <kind> <sid>") has no agent
process - its pane runs the sleep viewer - yet must keep reading as the same
idle agent, and closing or parking it must keep its conversation:

  * the indicator: SessionEnd (`clear`) on a marked window wipes nothing; the
    next SessionStart (`idle`) unsets the marker;
  * the watcher: a marked window with no agent is never garbage-collected;
  * closed-tabs.sh `close` / `close --pin`: the ⌘Z entry's tool, session id,
    command, cwd and preview come from the sleep record, which goes after;
  * stash.sh: a marked window classifies as `pin` (never park + freeze), and
    `check` on it passes while its record is there.

Harnesses are the existing ones: test_agent_origin's private-server indicator
harness, test_agent_jump_watcher's fake-tmux watcher harness,
test_closed_tabs_pin's ServerBase (private server, fake agent plugin) and
test_stash_freeze's Base (private server, temp HOME/XDG_STATE_HOME). Every
server is `tmux -L <unique> -f /dev/null`, killed in cleanup. No real agent
or agent-sleep.sh runs. Run with unittest or pytest.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import unittest

import test_agent_jump_watcher as jw
import test_agent_origin as ao
import test_closed_tabs_pin as ctp
import test_stash_freeze as sf

SID = "0f1e2d3c-4b5a-6978-8a9b-acbdcedf0011"


def marker(sid=SID, kind="claude", at=None):
    return "%d %s %s" % (at or int(time.time()) - 600, kind, sid)


# --- the indicator ------------------------------------------------------------

class IndicatorSleep(ao.OriginHarness):
    def seed_idle_agent(self):
        """An idle claude with a title, a parent link and a spawn id."""
        self.hook("idle", "claude", payload={"session_id": "s1", "cwd": str(self.root),
                                              "source": "startup", "hook_event_name": "SessionStart"})
        self.set_opt("@agent_summary", "proj/Sleepy work")
        self.set_opt("@agent_parent", "@99")
        self.set_opt("@agent_spawn_id", "s-abc123")
        self.set_opt("@agent_since", "1700000000 idle")

    KEEP = ("@agent_state", "@agent_kind", "@agent_since", "@agent_summary", "@agent_parent",
            "@agent_spawn_id", "@agent_asleep")

    def test_session_end_on_a_sleeping_tab_clears_nothing(self):
        self.seed_idle_agent()
        self.set_opt("@agent_asleep", marker())
        before = {k: self.opt(k) for k in self.KEEP}
        self.hook("clear", "claude", payload={"session_id": "s1", "reason": "other",
                                               "hook_event_name": "SessionEnd"})
        self.assertEqual({k: self.opt(k) for k in self.KEEP}, before)
        self.assertEqual(before["@agent_state"], "idle")
        self.assertFalse(self.has("@agent_seen_at"))   # not even clear_state's discharge stamp

    def test_session_end_without_the_marker_still_clears(self):
        # The contrast: the same SessionEnd on an awake tab is the exit it always was.
        self.seed_idle_agent()
        self.hook("clear", "claude", payload={"session_id": "s1", "reason": "other",
                                               "hook_event_name": "SessionEnd"})
        for k in ("@agent_state", "@agent_kind", "@agent_summary", "@agent_parent", "@agent_spawn_id"):
            self.assertFalse(self.has(k), k)

    def test_session_start_unsets_the_marker(self):
        for source in ("resume", "startup"):
            with self.subTest(source):
                self.seed_idle_agent()
                self.set_opt("@agent_asleep", marker())
                self.hook("idle", "claude", payload={"session_id": "s1", "cwd": str(self.root),
                                                      "source": source, "hook_event_name": "SessionStart"})
                self.assertFalse(self.has("@agent_asleep"))
                self.assertEqual(self.opt("@agent_state"), "idle")

    def test_the_wake_restamps_the_idle_clock(self):
        # The tab kept @agent_state=idle through its sleep, so the state does
        # not change on the wake: the marker alone says to restamp @agent_since
        # (else the next sweep would put it straight back to sleep).
        self.seed_idle_agent()
        self.set_opt("@agent_asleep", marker())
        t0 = int(time.time())
        self.hook("idle", "claude", payload={"session_id": "s1", "cwd": str(self.root),
                                              "source": "resume", "hook_event_name": "SessionStart"})
        epoch, word = self.opt("@agent_since").split()
        self.assertEqual(word, "idle")
        self.assertGreaterEqual(int(epoch), t0)
        # An awake idle tab's SessionStart (no marker) leaves its stamp alone.
        self.set_opt("@agent_since", "1700000000 idle")
        self.hook("idle", "claude", payload={"session_id": "s1", "cwd": str(self.root),
                                              "source": "resume", "hook_event_name": "SessionStart"})
        self.assertEqual(self.opt("@agent_since"), "1700000000 idle")

    def test_compact_session_start_is_still_skipped(self):
        # compact fires mid-turn; it never reaches the idle path (nor the unset).
        self.seed_idle_agent()
        self.set_opt("@agent_asleep", marker())
        self.hook("idle", "claude", payload={"session_id": "s1", "cwd": str(self.root),
                                              "source": "compact", "hook_event_name": "SessionStart"})
        self.assertTrue(self.has("@agent_asleep"))


# --- the watcher --------------------------------------------------------------

class WatcherHoldsSleepers(unittest.TestCase):
    """agent-tab-watcher.sh (GC_TICKS is 5): a marked, agent-less window."""

    def env_for(self, tty="/dev/ttys950", **extra):
        since = int(time.time()) - 7200
        opts = {"@agent_state": "idle", "@agent_kind": "claude", "@agent_since": f"{since} idle",
                "@agent_summary": "proj/Sleepy work", "@agent_pinned": "1700000000",
                "@agent_asleep": marker()}
        opts.update(extra)
        self.opts0 = {k: v for k, v in opts.items() if v is not None}
        self.f = jw.FakeEnv(windows={"@1": jw.W("main", 1, **self.opts0), "@2": jw.W("main", 2)},
                            panes=[{"window": "@1", "tty": tty}, {"window": "@2", "tty": "/dev/ttys901"}])
        self.addCleanup(self.f.close)

    def run_ticks(self, n):
        r = self.f.run("agent-tab-watcher.sh", timeout=30, AGENT_TAB_WATCHER_MAX_TICKS=str(n))
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.f.read()["windows"]["@1"].get("opts", {})

    def test_a_sleeping_tab_is_never_collected(self):
        self.env_for()
        opts = self.run_ticks(8)   # well past GC_TICKS agent-less ticks
        for k, v in self.opts0.items():
            self.assertEqual(opts.get(k), v, k)

    def test_without_the_marker_it_is_collected(self):
        self.env_for(**{"@agent_asleep": None})
        opts = self.run_ticks(7)
        for k in ("@agent_state", "@agent_kind", "@agent_summary", "@agent_since"):
            self.assertNotIn(k, opts)

    def test_a_woken_agent_is_an_ordinary_agent(self):
        # jw.DEFAULT_PROCS: claude 4242 on ttys900. The marker is the
        # indicator's to unset (SessionStart); the watcher never touches it.
        self.env_for(tty="/dev/ttys900")
        opts = self.run_ticks(2)
        self.assertEqual(opts.get("@agent_state"), "idle")
        self.assertEqual(opts.get("@agent_asleep"), self.opts0["@agent_asleep"])


# --- closed-tabs.sh -----------------------------------------------------------

@unittest.skipUnless(ctp.TMUX and shutil.which("jq"), "tmux / jq not installed")
class CloseASleepingTab(ctp.ServerBase):
    CMD = "command claude --model 'opus' --resume '%s'" % SID

    def sleeping_tab(self, record=True, sid=SID):
        """A window whose pane runs a stand-in for the viewer (no agent the
        fake plugin would recognise), marked asleep, titled; with its sleep
        record and snapshot unless record=False."""
        pane = self.t("new-window", "-d", "-t", "=main:", "-P", "-F", "#{pane_id}", "sleep 600")
        self.t("set", "-w", "-t", pane, "@agent_asleep", marker(sid))
        self.t("set", "-w", "-t", pane, "@agent_state", "idle")
        self.t("set", "-w", "-t", pane, "@agent_summary", "proj/Sleepy work")
        self.sdir = Path(self.tmp, "state", "agent-sleep")
        self.sdir.mkdir(parents=True, exist_ok=True)
        self.rcwd = Path(self.tmp, "proj")
        self.rcwd.mkdir(exist_ok=True)
        self.snap = self.sdir / f"{sid}.ansi"
        self.rec = self.sdir / f"{sid}.json"
        if record:
            self.snap.write_text("\x1b[1mthe last screen\x1b[0m\n> \n\n\n")
            self.rec.write_text(json.dumps({"sid": sid, "kind": "claude", "cmd": self.CMD, "cwd": str(self.rcwd),
                                            "snapshot": str(self.snap), "title": "proj/Sleepy work",
                                            "window": "@9", "opts": {}}))
            self.rec.chmod(0o600)
        return pane

    def assert_entry(self, e):
        self.assertEqual(e["tool"], "claude")
        self.assertEqual(e["session_id"], SID)
        self.assertEqual(e["cmd"], self.CMD)
        self.assertEqual(e["cwd"], str(self.rcwd))
        self.assertEqual(e["label"], "proj/Sleepy work")
        # The preview is the sleep snapshot, trailing blank rows dropped.
        self.assertEqual((self.previews / f"{e['id']}.ansi").read_text(), "\x1b[1mthe last screen\x1b[0m\n> \n")
        self.assertFalse(self.rec.exists())
        self.assertFalse(self.snap.exists())

    def test_close_takes_the_conversation_from_the_record(self):
        pane = self.sleeping_tab()
        self.run_script("close", pane)
        self.assertNotIn(pane, self.panes())
        [e] = self.entries()
        self.assertNotIn("pinned", e)
        self.assert_entry(e)

    def test_close_pin_takes_it_too(self):
        pane = self.sleeping_tab()
        r = self.run_script("close", "--pin", pane)
        self.assertNotIn(pane, self.panes())
        [e] = self.entries()
        self.assertTrue(e["pinned"])
        self.assertEqual(r.stdout.strip(), e["id"])
        self.assert_entry(e)

    def test_close_pin_without_a_record_refuses(self):
        pane = self.sleeping_tab(record=False)
        r = self.run_script("close", "--pin", pane, rc=3)
        self.assertIn("sleep record", r.stderr)
        self.assertIn(pane, self.panes())
        self.assertEqual(self.entries(), [])

    def test_plain_close_without_a_record_keeps_the_marker_sid(self):
        pane = self.sleeping_tab(record=False)
        self.run_script("close", pane)
        [e] = self.entries()
        self.assertEqual((e["tool"], e["session_id"]), ("claude", SID))
        self.assertIn("--resume '%s'" % SID, e["cmd"])

    def test_a_live_agent_in_a_marked_tab_is_an_ordinary_agent(self):
        # Woken, its SessionStart not in yet: the marker is still set but an
        # agent runs (the fake plugin's `sleep 6001` = claude, its own sid).
        # The close takes THAT agent's session (found while it lived, so it
        # was looked up and SIGTERMed like any), and leaves the sleep record
        # and snapshot to agent-sleep.sh sweep.
        for pin in (True, False):
            with self.subTest(pin=pin):
                self.sleeping_tab()
                live = "22222222-3333-4444-5555-666666666666"
                pane = self.agent_tab(sid=live)
                self.t("set", "-w", "-t", pane, "@agent_asleep", marker())
                self.run_script("close", *(["--pin"] if pin else []), pane)
                self.assertNotIn(pane, self.panes())
                e = self.entries()[-1]
                self.assertEqual(e["tool"], "claude")
                if pin:
                    self.assertEqual(e["session_id"], live)
                    self.assertIn("--resume '%s'" % live, e["cmd"])
                else:
                    # A plain close resolves after the kill (the fake then
                    # finds nothing): never the marker's sid.
                    self.assertEqual(e["session_id"], "")
                self.assertTrue(self.rec.exists())
                self.assertTrue(self.snap.exists())

    def test_a_record_for_another_sid_is_not_used(self):
        pane = self.sleeping_tab()
        self.rec.write_text(json.dumps({"sid": "someone-else", "kind": "claude", "cmd": "command claude --resume x"}))
        r = self.run_script("close", "--pin", pane, rc=3)
        self.assertIn("sleep record", r.stderr)


# --- stash.sh -----------------------------------------------------------------

# agent-status stand-in: every `safe_to_close` holds ("asleep: resumable"), no
# `show=` matches (the window has a record).
FAKE_STATUS = r'''#!/bin/bash
while read -r w q; do
    case "$q" in safe_to_close) printf '0\tasleep: resumable\n' ;; *) printf '1\tidle\n' ;; esac
done
'''


@unittest.skipUnless(sf.TMUX and shutil.which("jq"), "tmux / jq not installed")
class StashASleepingTab(sf.Base):
    def setUp(self):
        super().setUp()
        st = Path(self.tmp, "agent-status")
        st.write_text(FAKE_STATUS); st.chmod(0o755)
        self.env["AGENT_STATUS_BIN"] = str(st)

    def sleeping(self, record=True):
        w = self.new_window()
        self.t("set", "-w", "-t", w, "@agent_asleep", marker())
        self.t("set", "-w", "-t", w, "@agent_state", "idle")
        if record:
            d = Path(self.tmp, "state", "agent-sleep"); d.mkdir(parents=True, exist_ok=True)
            (d / f"{SID}.json").write_text(json.dumps({"sid": SID, "kind": "claude", "cmd": "command claude --resume x",
                                                       "cwd": self.tmp}))
        return w

    def test_classify_is_pin(self):
        w = self.sleeping()
        out = self.source(f'classify_window "{w}"; printf "%s|%s|%s|%s" "$CL_KIND" "$CL_AGENT" "$CL_PANE" "$CL_WHY"')
        self.assertEqual(out, f"pin|claude|{self.pane(w)}|")

    def live_claude(self):
        """A window whose pane IS a process named claude (a sleep)."""
        fake = Path(self.tmp, "fakebin", "claude")
        fake.parent.mkdir(exist_ok=True)
        if not fake.exists():
            fake.symlink_to(shutil.which("sleep"))
        w = self.t("new-window", "-d", "-t", "main:", "-P", "-F", "#{window_id}", f"exec '{fake}' 600")
        time.sleep(0.2)
        return w

    def test_a_marked_tab_with_a_live_agent_is_classified_by_its_agent(self):
        # A marked tab whose claude is back: the agent guards run (agent_guard),
        # not the sleeping shortcut. The composer guard is the one that shows
        # it: this fake claude draws no prompt box, which the guard reads as a
        # draft it cannot rule out, so it refuses (the shortcut would pin).
        w = self.live_claude()
        self.t("set", "-w", "-t", w, "@agent_asleep", marker())
        out = self.source(f'classify_window "{w}"; printf "%s|%s" "$CL_KIND" "$CL_WHY"')
        self.assertEqual(out, "refuse|unsent text in the agent's composer")
        sleeping = self.sleeping(record=False)
        self.assertEqual(self.source(f'classify_window "{sleeping}"; printf "%s|%s" "$CL_KIND" "$CL_AGENT"'),
                         "pin|claude")

    def test_pane_has_agent(self):
        live, viewer = self.live_claude(), self.sleeping(record=False)
        out = self.source(f'pane_has_agent "{self.pane(live)}" && echo live; '
                          f'pane_has_agent "{self.pane(viewer)}" || echo viewer')
        self.assertEqual(out.split(), ["live", "viewer"])

    def test_pin_dry_why_reads_the_record(self):
        real = dict(CLOSED_TABS_SH=str(sf.HERE / "scripts" / "executable_closed-tabs.sh"))
        w = self.sleeping()
        self.assertEqual(self.source(f'pin_dry_why "{self.pane(w)}"', env=real), "")
        (Path(self.tmp, "state", "agent-sleep") / f"{SID}.json").unlink()
        self.assertIn("sleep record", self.source(f'pin_dry_why "{self.pane(w)}"', env=real))

    def test_check_passes(self):
        self.keep_one()
        w = self.sleeping()
        r = subprocess.run(["bash", str(sf.STASH), "check", w], capture_output=True, text=True, timeout=60,
                           env=dict(self.script_env(), CLOSED_TABS_SH=str(sf.HERE / "scripts" / "executable_closed-tabs.sh")))
        self.assertEqual((r.returncode, r.stdout.strip()), (0, ""), r.stderr)


if __name__ == "__main__":
    unittest.main()
