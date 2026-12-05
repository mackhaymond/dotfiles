"""The tab bar and the space bar draw what agent-status publishes.

agent-state contract §5.1 / §5.3: `agent-status serve` is the one writer of
@agent_tint / @agent_glyph / @agent_motion / @agent_show / @agent_loud /
@agent_busy, and tmux.conf.tmpl's @catppuccin_window_* formats and
spaces.conf's @space_* rollups only look those up. These tests hold the
formats to the crate (its own Tint/Glyph tables, read from verdict.rs, so a
value the crate gains with no colour here fails), run the real
`agent-status publish` end to end for each `show`, and check the publisher's
lifecycle: one `serve` per state dir, the notice-to-option latency, and the
watcher restarting a killed `serve` with no fork while it is healthy.

Every server is PRIVATE: TMUX/TMUX_PANE dropped, a private TMUX_TMPDIR,
`-L <unique> -f /dev/null`, killed by socket path in cleanup; agent-status
runs with AGENT_STATUS_TMUX_SOCKET, its own AGENT_STATUS_DIR, private
session/pause dirs and a unique (or empty) notice name. The live server and
the live publisher are never touched. Run with unittest or pytest.
"""
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
import uuid

import test_agent_jump_watcher as jw
from test_agent_kids_tabs import Server, load_tab_options

HERE = Path(__file__).resolve().parents[1]
TMUX_CONF = HERE / "tmux.conf.tmpl"
SPACES = HERE / "spaces.conf"
VERDICT_RS = HERE / "agent-state" / "src" / "verdict.rs"
LIB = HERE / "scripts" / "agent-session-lib.sh"
REAL_TMUX = shutil.which("tmux")
AGENT_STATUS = Path(os.environ.get("AGENT_STATUS_BIN")
                    or Path.home() / ".cache/agent-state/target/release/agent-status")
HAVE_AS = AGENT_STATUS.exists()

CRUST, LABEL, STOCK_DEF, STOCK_CUR = "#11111b", "#cdd6f4", "#313244", "#1e1e2e"
# The tab bar's half of the shared palette, per published value.
BODY = {"fail": "#f38ba8", "ask": "#f9e2af", "done": "#a6e3a1"}
GLYPH = {"gear": ("\U000F0493", "#94e2d5"), "limit": ("\U000F13AB", "#fab387"), "paused": ("\u23F8", "#7f6bff"),
         "cua": ("\U000F037D", "#89b4fa"), "ask": ("\u25C9", "#f9e2af")}
DIM = {"gear": "#659a91", "cua": "#5d7aaa"}      # the pulse partners
RAW = ("@agent_state", "@agent_workflow", "@agent_cua", "@agent_paused", "@agent_pending", "@agent_seen_at",
       "@agent_kids_hold", "@agent_limit", "@agent_ask_bg")


def crate_values(enum):
    """The strings agent-status publishes for `enum` (Tint / Glyph), read
    from verdict.rs's as_str: {variant: value}."""
    src = VERDICT_RS.read_text()
    m = re.search(r"^impl %s \{\n(.*?)^\}" % enum, src, re.M | re.S)
    assert m, enum
    vals = dict(re.findall(r'%s::(\w+) => "([^"]*)"' % enum, m.group(1)))
    assert vals, enum
    return vals


def status_env(socket, d, **extra):
    """agent-status on the private server at `socket`, its files under `d`."""
    d = Path(d)
    for n in ("status", "sessions", "pause"):
        (d / n).mkdir(parents=True, exist_ok=True)
    env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
    env.update(AGENT_STATUS_TMUX_SOCKET=socket, AGENT_STATUS_DIR=str(d / "status"),
               AGENT_STATUS_CLAUDE_SESSIONS=str(d / "sessions"), AGENT_PAUSE_STATE_DIR=str(d / "pause"),
               AGENT_STATUS_NOTICE="", AGENT_STATE_NOTICE="")
    env.update(extra)
    return env


def publish(socket, d):
    """One real `agent-status publish` on the private server at `socket`."""
    r = subprocess.run([str(AGENT_STATUS), "publish"], env=status_env(socket, d), capture_output=True, text=True,
                       timeout=30)
    if r.returncode:
        raise AssertionError("agent-status publish: %s" % r.stderr)


def fmt(name):
    m = re.search(r'^set -g @%s "(.*)"$' % re.escape(name), TMUX_CONF.read_text(), re.M)
    assert m, name
    return m.group(1)


FORMATS = ["catppuccin_window_%s_%s" % (w, k) for w in ("default", "current")
           for k in ("background", "color", "text")] + ["agent_kids_tab"]


@unittest.skipUnless(REAL_TMUX, "tmux executable required")
class FormatTableTests(unittest.TestCase):
    """Each published value renders its colour/glyph; the crate's tables and
    the conf's cannot drift (a new Tint/Glyph value fails here)."""

    def setUp(self):
        self.s = Server(self)
        load_tab_options(self.s)

    def render(self, name, **opts):
        w = self.s.window()
        self.s.set(w, **{k: v for k, v in opts.items() if v is not None})
        return self.s.tmux("display-message", "-p", "-t", w, "#{E:@%s}" % name)

    def test_the_tables_match_the_crate(self):
        self.assertEqual(set(crate_values("Tint").values()) - {""}, set(BODY))
        self.assertEqual(set(crate_values("Glyph").values()) - {""}, set(GLYPH))

    def test_every_tint_has_its_body_and_dark_ink(self):
        for tint in crate_values("Tint").values():
            for which, stock in (("default", STOCK_DEF), ("current", STOCK_CUR)):
                with self.subTest(tint=tint, which=which):
                    t = tint or None
                    self.assertEqual(self.render("catppuccin_window_%s_background" % which, **{"@agent_tint": t}),
                                     BODY.get(tint, stock))
                    chip = self.render("catppuccin_window_%s_color" % which, **{"@agent_tint": t})
                    self.assertEqual(chip, CRUST if tint else ("#89b4fa" if which == "default" else "#fab387"))
                    text = self.render("catppuccin_window_%s_text" % which,
                                       **{"@agent_tint": t, "@agent_show": "idle", "@agent_summary": "p/x"})
                    self.assertEqual(text, "#[fg=%s]p/x" % (CRUST if tint else LABEL))

    def test_every_glyph_has_its_mark(self):
        for glyph in crate_values("Glyph").values():
            for which in ("default", "current"):
                with self.subTest(glyph=glyph, which=which):
                    name = "catppuccin_window_%s_text" % which
                    base = {"@agent_glyph": glyph or None, "@agent_summary": "p/x"}
                    out = self.render(name, **base)
                    if not glyph:
                        self.assertEqual(out, "#[fg=%s]p/x" % LABEL)
                        continue
                    mark, hue = GLYPH[glyph]
                    # Steady at its own hue without motion (a quiet ask's
                    # gear does not pulse), crust on any tint or the stash tint.
                    self.assertEqual(out, "#[fg=%s]%s #[fg=%s]p/x" % (hue, mark, LABEL))
                    for dark in ({"@agent_tint": "ask"}, {"@agent_tint": "done"}, {"@stash_sel": "1"}):
                        self.assertEqual(self.render(name, **dict(base, **dark)),
                                         "#[fg=%s]%s #[fg=%s]p/x" % (CRUST, mark, CRUST))
                    # With motion, the gear and the mouse pulse hue <-> dim.
                    if glyph in DIM:
                        self.s.tmux("set", "-g", "@agent_blink", "1")
                        self.assertTrue(self.render(name, **dict(base, **{"@agent_motion": "1"}))
                                        .startswith("#[fg=%s]%s" % (hue, mark)))
                        self.s.tmux("set", "-g", "@agent_blink", "0")
                        self.assertTrue(self.render(name, **dict(base, **{"@agent_motion": "1"}))
                                        .startswith("#[fg=%s]%s" % (DIM[glyph], mark)))
                        self.s.tmux("set", "-gu", "@agent_blink")

    def test_motion_pulses_only_an_untinted_unselected_chip(self):
        self.s.tmux("set", "-g", "@agent_blink", "1")
        self.assertEqual(self.render("catppuccin_window_default_color", **{"@agent_motion": "1"}), "#f5c2e7")
        self.assertEqual(self.render("catppuccin_window_default_color"), "#89b4fa")
        self.assertEqual(self.render("catppuccin_window_default_color", **{"@agent_motion": "1",
                                                                            "@agent_tint": "ask"}), CRUST)
        self.assertEqual(self.render("catppuccin_window_current_color", **{"@agent_motion": "1"}), "#fab387")
        self.s.tmux("set", "-g", "@agent_blink", "0")
        self.assertEqual(self.render("catppuccin_window_default_color", **{"@agent_motion": "1"}), "#89b4fa")

    def test_the_slot_order_and_the_snooze_mark(self):
        name = "catppuccin_window_default_text"
        # The slot holds ONE mark: the published glyph, else 󰀠 (@snooze_back).
        out = self.render(name, **{"@agent_glyph": "paused", "@snooze_back": "1", "@agent_summary": "p/x"})
        self.assertEqual(out, "#[fg=#7f6bff]\u23F8 #[fg=#fab387]p/x")
        out = self.render(name, **{"@snooze_back": "1", "@agent_summary": "p/x"})
        self.assertEqual(out, "#[fg=#fab387]\U000F0020 #[fg=#fab387]p/x")

    def test_publisher_down_marks_every_agent_tab(self):
        self.s.tmux("set", "-g", "@agent_status_down", "1")
        for which in ("default", "current"):
            name = "catppuccin_window_%s_text" % which
            out = self.render(name, **{"@agent_state": "running", "@agent_glyph": "gear", "@agent_summary": "p/x"})
            self.assertEqual(out, "#[fg=#f38ba8]! #[fg=%s]p/x" % LABEL)
            # A plain shell (no @agent_state) is not an agent: unchanged.
            self.assertEqual(self.render(name, **{"@agent_summary": "zsh"}), "#[fg=%s]zsh" % LABEL)
        self.s.tmux("set", "-gu", "@agent_status_down")
        self.assertTrue(self.render("catppuccin_window_default_text", **{"@agent_state": "running",
                                                                         "@agent_glyph": "gear"})
                        .startswith("#[fg=#94e2d5]\U000F0493 "))

    def test_publisher_down_draws_nothing_status_like_but_the_mark(self):
        # Stale verdicts must not read as current: a stale ask tint, a stale
        # pulse and stale glyph all give way to stock + the red ! alone.
        self.s.tmux("set", "-g", "@agent_status_down", "1")
        self.s.tmux("set", "-g", "@agent_blink", "1")
        stale = {"@agent_state": "needs-input", "@agent_tint": "ask", "@agent_motion": "1",
                 "@agent_glyph": "gear", "@agent_summary": "p/x"}
        for which, stock, chip in (("default", STOCK_DEF, "#89b4fa"), ("current", STOCK_CUR, "#fab387")):
            with self.subTest(which=which):
                self.assertEqual(self.render("catppuccin_window_%s_background" % which, **stale), stock)
                self.assertEqual(self.render("catppuccin_window_%s_color" % which, **stale), chip)
                self.assertEqual(self.render("catppuccin_window_%s_text" % which, **stale),
                                 "#[fg=#f38ba8]! #[fg=%s]p/x" % LABEL)
        kids = dict(stale, **{"@agent_kids": "2 1"})
        self.assertIn("#[fg=#6c7086]", self.render("agent_kids_tab", **kids))     # grey, not crust ink
        # The stash tint is not a status: still drawn.
        self.assertEqual(self.render("catppuccin_window_default_background", **dict(stale, **{"@stash_sel": "1"})),
                         "#cba6f7")
        self.s.tmux("set", "-gu", "@agent_status_down")
        self.assertEqual(self.render("catppuccin_window_default_background", **stale), BODY["ask"])
        self.assertEqual(self.render("catppuccin_window_default_color", **stale), CRUST)

    def test_no_format_reads_a_raw_status_option(self):
        for name in FORMATS:
            f = fmt(name)
            with self.subTest(name=name):
                # The one @agent_state read left is the PUBLISHER DOWN marker's
                # "is this an agent tab" presence test.
                f = f.replace("#{&&:#{@agent_status_down},#{@agent_state}}", "")
                for raw in RAW:
                    self.assertNotIn("#{%s}" % raw, f)
                self.assertNotIn("needs-", f)
        text = SPACES.read_text()
        for opt in ("space_fail", "space_need", "space_done", "space_wf", "space_cua", "space_n_kids_busy"):
            line = re.search(r"^set -g @%s '(.*)'$" % opt, text, re.M).group(1)
            with self.subTest(opt=opt):
                for raw in RAW:
                    self.assertNotIn("#{%s}" % raw, line)


@unittest.skipUnless(REAL_TMUX and HAVE_AS, "tmux and a built agent-status required")
class EndToEndTests(unittest.TestCase):
    """Raw options -> the real `agent-status publish` -> the rendered tab, for
    every `show`, held to the crate's own verdicts (`get --field`)."""

    def setUp(self):
        self.s = Server(self)
        load_tab_options(self.s)

    def get(self, w, *fields):
        args = [str(AGENT_STATUS), "get", w]
        for f in fields:
            args += ["--field", f]
        r = subprocess.run(args, env=status_env(self.s.socket, self.s.dir), capture_output=True, text=True,
                           timeout=30)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return r.stdout.split("\n")[:len(fields)]

    def test_each_show_renders_the_crates_tint_and_glyph(self):
        now = int(time.time())
        cases = {
            "running": {"@agent_state": "running"},
            "failed": {"@agent_state": "failed"},
            "needs-input": {"@agent_state": "needs-input"},
            "done": {"@agent_state": "done"},
            "idle": {"@agent_state": "idle"},
            "paused": {"@agent_state": "paused"},
            "limited": {"@agent_state": "paused", "@agent_limit": "9 seven_day 1"},
            "workflow-done": {"@agent_state": "done", "@agent_workflow": "1"},
            # The deliberate differences from the old conditionals:
            "seen-gate": {"@agent_state": "idle", "@agent_pending": str(now)},      # needs-you, QUIET
            "done-flagged": {"@agent_state": "done", "@agent_paused": str(now)},     # paused
            "cua-tail": {"@agent_state": "idle", "@agent_cua": "1"},                 # not working
            "done-cua": {"@agent_state": "done", "@agent_cua": "1"},                 # done
        }
        wins = {}
        for name, opts in cases.items():
            st = opts["@agent_state"]
            wins[name] = self.s.window(name, **dict(opts, **{"@agent_since": "%d %s" % (now - 30, st),
                                                             "@agent_summary": "p/" + name}))
        publish(self.s.socket, self.s.dir)
        self.s.tmux("set", "-g", "@agent_blink", "1")
        got = {}
        for name, w in wins.items():
            show, tint, glyph, motion = self.get(w, "show", "tint", "glyph", "motion")
            got[name] = (show, tint, glyph, motion)
            with self.subTest(name=name):
                # The published options ARE the crate's verdicts.
                pub = [self.s.tmux("show", "-wqv", "-t", w, o) for o in ("@agent_show", "@agent_tint",
                                                                         "@agent_glyph", "@agent_motion")]
                self.assertEqual(pub, [show, tint, glyph, "1" if motion == "1" else ""])
                body = self.s.tmux("display", "-p", "-t", w, "#{E:@catppuccin_window_default_background}")
                self.assertEqual(body, BODY.get(tint, STOCK_DEF))
                chip = self.s.tmux("display", "-p", "-t", w, "#{E:@catppuccin_window_default_color}")
                self.assertEqual(chip, CRUST if tint else ("#f5c2e7" if motion == "1" else "#89b4fa"))
                text = self.s.tmux("display", "-p", "-t", w, "#{E:@catppuccin_window_default_text}")
                ink = CRUST if tint else LABEL
                if glyph:
                    mark, hue = GLYPH[glyph]
                    self.assertEqual(text, "#[fg=%s]%s #[fg=%s]p/%s" % (CRUST if tint else hue, mark, ink, name))
                else:
                    self.assertEqual(text, "#[fg=%s]p/%s" % (ink, name))
        self.assertEqual(got["running"], ("working", "", "", "1"))
        self.assertEqual(got["failed"][:3], ("failed", "fail", ""))
        self.assertEqual(got["needs-input"][:3], ("needs-you", "ask", ""))
        self.assertEqual(got["done"][:3], ("done", "done", ""))
        self.assertEqual(got["idle"], ("idle", "", "", "0"))
        self.assertEqual(got["paused"][:3], ("paused", "", "paused"))
        self.assertEqual(got["limited"][:3], ("limited", "", "limit"))
        self.assertEqual(got["workflow-done"], ("working", "", "gear", "1"))
        self.assertEqual(got["seen-gate"], ("needs-you", "", "ask", "0"))
        self.assertEqual(got["done-flagged"][:3], ("paused", "", "paused"))
        self.assertEqual(got["cua-tail"], ("idle", "", "", "0"))
        self.assertEqual(got["done-cua"][:3], ("done", "done", ""))

    def test_a_parent_takes_its_asking_childs_tint(self):
        now = int(time.time())
        p = self.s.window("p", **{"@agent_state": "done", "@agent_since": "%d done" % (now - 30)})
        k = self.s.window("k", **{"@agent_state": "failed", "@agent_since": "%d failed" % (now - 10),
                                  "@agent_child": p})
        self.s.tmux("set", "-w", "-t", p, "@agent_kids_ask", "%s\tfailed\tboom" % k)
        publish(self.s.socket, self.s.dir)
        self.assertEqual(self.s.tmux("show", "-wqv", "-t", p, "@agent_tint"), "fail")
        self.assertEqual(self.s.tmux("display", "-p", "-t", p, "#{E:@catppuccin_window_default_background}"),
                         BODY["fail"])


@unittest.skipUnless(REAL_TMUX, "tmux executable required")
class SpaceBarTests(unittest.TestCase):
    """spaces.conf's rollups read the same published options as the tabs."""

    def setUp(self):
        self.s = Server(self)
        lines = [l for l in SPACES.read_text().splitlines()
                 if re.match(r"^set -g @space_(fail|need|done|wf|cua|back|hot|dot|state|glyph|n_kids_busy) ", l)]
        self.assertEqual(len(lines), 11, lines)
        self.s.source("\n".join(lines))

    def ev(self, opt):
        return self.s.tmux("display", "-p", "-t", "s:", "#{E:@%s}" % opt)

    def test_the_dot_follows_the_tint(self):
        w = self.s.window("a")
        self.assertEqual(self.ev("space_state"), "")
        for tint, hue in (("fail", "#f38ba8"), ("ask", "#f9e2af"), ("done", "#a6e3a1")):
            self.s.set(w, **{"@agent_tint": tint})
            self.assertEqual(self.ev("space_state"), " #[fg=%s]\u25CF" % hue, tint)
        # A seen ask (needs-you, untinted, quiet ◉ on its tab) is still an
        # OPEN ASK: Mack's rule, it stays listed until he answers it, so the
        # space keeps its steady yellow dot (as "N needs you" and NEEDS YOU do).
        self.s.set(w, **{"@agent_tint": None, "@agent_glyph": "ask", "@agent_show": "needs-you"})
        self.assertEqual(self.ev("space_state"), " #[fg=#f9e2af]●")
        self.assertEqual(self.ev("space_hot"), "1")
        # Answered: gone.
        self.s.set(w, **{"@agent_glyph": None, "@agent_show": "working"})
        self.assertEqual(self.ev("space_state"), "")

    def test_publisher_down_empties_the_rollups(self):
        w = self.s.window("a", **{"@agent_tint": "fail", "@agent_show": "failed", "@agent_glyph": "gear"})
        self.s.window("b", **{"@agent_show": "needs-you", "@agent_glyph": "cua"})
        self.assertEqual(self.ev("space_state"), " #[fg=#f38ba8]●")
        self.assertTrue(self.ev("space_glyph"))
        self.s.tmux("set", "-g", "@agent_status_down", "1")
        for opt in ("space_fail", "space_need", "space_done", "space_wf", "space_cua", "space_hot",
                    "space_state", "space_glyph"):
            self.assertIn(self.ev(opt), ("", "0"), opt)
        # A snooze mark is not a status: still drawn.
        self.s.set(w, **{"@snooze_back": "1"})
        self.assertEqual(self.ev("space_state"), " #[fg=#fab387]\U000F0020")

    def test_the_glyph_follows_the_published_glyph(self):
        w = self.s.window("a")
        self.s.tmux("set", "-g", "@agent_blink", "1")
        self.s.set(w, **{"@agent_glyph": "cua"})
        self.assertEqual(self.ev("space_glyph"), " #[fg=#89b4fa]\U000F037D")
        self.s.set(w, **{"@agent_glyph": "gear"})
        self.assertEqual(self.ev("space_glyph"), " #[fg=#94e2d5]\U000F0493")
        # A raw @agent_cua (a tail after the turn) is not drawn.
        self.s.set(w, **{"@agent_glyph": None, "@agent_cua": "1", "@agent_workflow": "1"})
        self.assertEqual(self.ev("space_glyph"), "")

    def test_busy_children_are_the_published_busy(self):
        p = self.s.window("p")
        for busy in ("run", "ask", "paused", "starting", None):
            self.s.window("k", **{"@agent_child": p, "@agent_busy": busy, "@agent_state": "running"})
        self.assertEqual(self.ev("space_n_kids_busy"), "4")


@unittest.skipUnless(REAL_TMUX and HAVE_AS, "tmux and a built agent-status required")
class PublisherTests(unittest.TestCase):
    """`agent-status serve` on a private server: one per state dir, quick to
    follow the STATE NOTICE, and restarted by the watcher when killed."""

    def setUp(self):
        self.s = Server(self)
        self.notice = "com.example.test.agent-state." + uuid.uuid4().hex[:10]
        self.env = status_env(self.s.socket, self.s.dir, AGENT_STATE_NOTICE=self.notice)
        self.pidfile = self.s.dir / "status" / "serve.pid"
        self.procs = []
        self.addCleanup(self.reap)

    def reap(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
                p.wait(timeout=5)
        pid = self.live_pid()
        if pid:
            os.kill(pid, signal.SIGKILL)

    def live_pid(self):
        try:
            pid = int(self.pidfile.read_text().strip())
            os.kill(pid, 0)
            return pid
        except (OSError, ValueError):
            return None

    def serve(self, binary=AGENT_STATUS):
        p = subprocess.Popen([str(binary), "serve"], env=self.env, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
        self.procs.append(p)
        return p

    def wait(self, cond, timeout=5.0):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            v = cond()
            if v:
                return v
            time.sleep(0.02)
        return cond()

    def test_one_serve_per_state_dir(self):
        now = int(time.time())
        w = self.s.window("a", **{"@agent_state": "running", "@agent_since": "%d running" % now})
        first = self.serve()
        self.assertEqual(self.wait(self.live_pid), first.pid)
        self.assertEqual(self.wait(lambda: self.s.tmux("show", "-wqv", "-t", w, "@agent_show")), "working")
        second = self.serve()
        self.assertEqual(second.wait(timeout=5), 0)        # the lock is held: exits 0 at once
        self.assertIsNone(first.poll())
        self.assertEqual(self.live_pid(), first.pid)

    def test_the_notice_reaches_the_tab_in_well_under_a_second(self):
        now = int(time.time())
        w = self.s.window("a", **{"@agent_state": "idle", "@agent_since": "%d idle" % now})
        self.serve()
        self.assertEqual(self.wait(lambda: self.s.tmux("show", "-wqv", "-t", w, "@agent_show")), "idle")
        lat = []
        for st, show in (("running", "working"), ("done", "done"), ("needs-input", "needs-you"), ("idle", "idle"),
                         ("failed", "failed"), ("running", "working")):
            t0 = time.monotonic()
            self.s.tmux("set", "-w", "-t", w, "@agent_state", st, ";",
                        "set", "-w", "-t", w, "@agent_since", "%d %s" % (int(time.time()), st))
            subprocess.run(["notifyutil", "-p", self.notice], check=True, timeout=5)
            got = self.wait(lambda: self.s.tmux("show", "-wqv", "-t", w, "@agent_show") == show, timeout=3)
            lat.append(time.monotonic() - t0)
            self.assertTrue(got, st)
            time.sleep(0.1)
        print("\n[notice -> @agent_show] ms: %s" % [round(x * 1000) for x in lat])
        self.assertLess(max(lat), 1.0)

    def test_the_watcher_restarts_a_killed_serve(self):
        # The watcher on its fake tmux (test_agent_jump_watcher), the
        # publisher on the real private server. A private COPY of the binary,
        # so its argv names only this test's processes; a wrapper puts the
        # real tmux first on PATH (the watcher's PATH starts at the fake).
        f = jw.FakeEnv(windows={"@1": jw.W("main", 1)}, panes=[{"window": "@1", "tty": "/dev/ttys901"}])
        self.addCleanup(f.close)
        real = f.dir / "real" / "agent-status"
        real.parent.mkdir()
        shutil.copy(AGENT_STATUS, real)
        wrap = f.bin / "agent-status-wrap"
        wrap.write_text('#!/bin/sh\nPATH="%s:/usr/bin:/bin" exec "%s" "$@"\n' % (Path(REAL_TMUX).parent, real))
        wrap.chmod(0o755)
        mine = lambda: [int(x) for x in subprocess.run(["pgrep", "-f", "%s serve" % real], capture_output=True,
                                                         text=True).stdout.split()]
        self.addCleanup(lambda: [os.kill(p, signal.SIGKILL) for p in mine()])
        env = dict(f.env(AGENT_TAB_WATCHER_MAX_TICKS="6"),
                   **{k: v for k, v in self.env.items() if k.startswith("AGENT_STATUS_") or k in (
                      "AGENT_PAUSE_STATE_DIR", "AGENT_STATE_NOTICE")})
        env["AGENT_STATUS_BIN"] = str(wrap)
        # A publisher already up (tmux.conf's start): the watcher leaves it be.
        fp = self.serve(binary=wrap)
        first = fp.pid
        self.assertEqual(self.wait(self.live_pid), first)
        watcher = subprocess.Popen(["bash", str(f.scripts / "agent-tab-watcher.sh")], env=env,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        self.procs.append(watcher)
        time.sleep(1.5)
        self.assertEqual(mine(), [first])
        os.kill(first, signal.SIGKILL)
        fp.wait(timeout=5)                       # reaped: no zombie answering kill -0
        # The next tick finds it dead and starts one; only one runs.
        second = self.wait(lambda: self.live_pid() not in (None, first) and self.live_pid(), timeout=4)
        self.assertTrue(second, "no restart")
        time.sleep(1.2)
        self.assertEqual(mine(), [second])
        watcher.wait(timeout=30)
        # The watcher never flagged the publisher down (it came back at once).
        self.assertNotIn("@agent_status_down", f.read().get("globals", {}))


@unittest.skipUnless(shutil.which("bash"), "bash required")
class KidsBusySourceTests(unittest.TestCase):
    """agent-session-lib.sh: with KIDS_BUSY_FROM=published, BUSY is each
    row's @agent_busy (kids_row's 19th field) and agent-status is never run;
    the default `batch` still asks it fresh."""

    def plan(self, source):
        d = Path(tempfile.mkdtemp(prefix="kbs-"))
        self.addCleanup(shutil.rmtree, d, True)
        log = d / "as.log"
        stub = d / "agent-status"
        stub.write_text('#!/bin/sh\necho "$*" >> "%s"\nwhile read -r t v; do printf \'0\\tpaused\\tx\\n\'; done\n'
                        % log)
        stub.chmod(0o755)
        script = r'''
. "$1"
KIDS_BUSY_FROM="$2"
kids_reset
# kids_row WIN HIDDEN STATE PARENT CHILD KIDS SINCE DETAIL ASK TURN_START _ HOME KID_SINCE SEEN_AT SUB KEY ANY OAT BUSY
kids_row @1 "" running "" "" "" "1 running" "" "" 1 "" "" "" "" "" a "" "" run
kids_row @2 "" running @1 @1 "" "1 running" "" "" 1 "" "" "" "" "" "" "" "" run
kids_row @3 "" idle @1 @1 "" "1 idle" "" "" 1 "" "" "" "" "" "" "" "" ""
kids_row @4 "" paused @1 @1 "" "1 paused" "" "" 1 "" "" "" "" "" "" "" "" paused
K_EXIST[@1]=1; K_EXIST[@2]=1; K_EXIST[@3]=1; K_EXIST[@4]=1
kids_plan
printf '%s|%s|%s\n' "${KIDS_RUN[@1]}" "${KIDS_PAUSE[@1]}" "${KIDS_CMD[*]}"
'''
        bash = shutil.which("bash", path=jw.BASH_DIR) or shutil.which("bash")
        r = subprocess.run([bash, "-c", script, "_", str(LIB), source], capture_output=True, text=True,
                           env=dict(os.environ, AGENT_STATUS_BIN=str(stub)), timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), log.read_text() if log.exists() else ""

    def test_published_busy_needs_no_fork(self):
        out, calls = self.plan("published")
        run, paused, cmd = out.split("|")
        self.assertEqual((run, paused), ("1", "1"))
        self.assertIn("@agent_kids_sub 3 2", cmd)
        self.assertEqual(calls, "")

    def test_batch_still_asks_agent_status(self):
        out, calls = self.plan("batch")
        run, paused, cmd = out.split("|")
        self.assertEqual((run, paused), ("0", "3"))     # the stub says every child is paused
        self.assertEqual(calls.strip(), "batch")

    def bash(self, script, *args, **env):
        d = Path(tempfile.mkdtemp(prefix="kbs-"))
        self.addCleanup(shutil.rmtree, d, True)
        log = d / "as.log"
        stub = d / "agent-status"
        stub.write_text('#!/bin/sh\necho "$*" >> "%s"\nwhile read -r t v; do printf \'0\\trun\\tx\\n\'; done\n'
                        % log)
        stub.chmod(0o755)
        bash = shutil.which("bash", path=jw.BASH_DIR) or shutil.which("bash")
        r = subprocess.run([bash, "-c", script, "_", str(LIB), *args], capture_output=True, text=True,
                           env=dict(os.environ, AGENT_STATUS_BIN=str(stub), AGENT_STATE_NOTICE="", **env),
                           timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout, log.read_text() if log.exists() else ""

    def test_a_seen_gate_child_asks_its_root(self):
        # agent-status's kids.ask counts a child whose SHOW is needs-you (a
        # seen gate: idle + @agent_pending), so the root's ? mark must too.
        out, _ = self.bash(r'''
. "$1"
KIDS_BUSY_FROM=published
kids_reset
kids_row @1 "" running "" "" "" "1 running" "" "" 1 "" "" "" "" "" a "" "" run working
kids_row @2 "" idle @1 @1 "" "5 idle" "can I?" "" "" "" "" "" 9 "" "" "" "" ask needs-you
kids_row @3 "" idle @1 @1 "" "5 idle" "" "" "" "" "" "" "" "" "" "" "" "" idle
K_EXIST[@1]=1; K_EXIST[@2]=1; K_EXIST[@3]=1
kids_plan
printf '%s\n' "${KIDS_CMD[@]}"
''')
        args = out.split("\n")
        i = args.index("@agent_kids_ask")
        self.assertEqual(args[i - 1], "@1")
        self.assertEqual(args[i + 1], "@2\tneeds-input\tcan I?")

    def test_reconcile_asks_fresh_whatever_the_env_says(self):
        # kids_reconcile runs on a child's own event: the published busy may
        # predate it, so it forces batch even with KIDS_BUSY_FROM=published
        # inherited.
        out, calls = self.bash(r'''
. "$1"
US=$'\x1f'
row() { local IFS="$US"; printf '%s\n' "$*"; }
tmux() {
    case "$1" in
        list-windows)
            # KIDS_FMT: id hidden state parent child kids since tstart home kid_since seen_at sub key any oat show det ask
            row @1 "" running "" "" "" "1 running" 1 "" "" "" "" a "" "" working "" ""
            row @2 "" running @1 @1 "" "1 running" 1 "" "" "" "" "" "" "" idle "" "" ;;
        *) : ;;                      # the writes are not under test
    esac
}
kids_reconcile
echo "run=${KIDS_RUN[@1]}"
''', KIDS_BUSY_FROM="published")
        self.assertEqual(calls.strip(), "batch")
        self.assertIn("run=1", out)        # the stub's fresh verdict (run), not the published (none)


class WatcherPublisherTests(unittest.TestCase):
    """The watcher's side of the publisher: no stale pulse while it is down,
    and a pid that is not `agent-status serve` is not a publisher."""

    def watcher(self, ticks, down_ticks, status_dir, bin_=None, **opts):
        w = jw.W("main", 1, **dict({"@agent_state": "idle", "@agent_since": "%d idle" % (time.time() - 5),
                                    "@agent_kind": "claude"}, **opts))
        f = jw.FakeEnv(windows={"@1": w}, panes=[{"window": "@1", "tty": "/dev/ttys902"}])
        self.addCleanup(f.close)
        env = dict(AGENT_TAB_WATCHER_MAX_TICKS=str(ticks), AGENT_TAB_WATCHER_STATUS_DOWN_TICKS=str(down_ticks),
                   AGENT_STATUS_DIR=str(status_dir))
        if bin_:
            env["AGENT_STATUS_BIN"] = str(bin_)
        r = f.run("agent-tab-watcher.sh", timeout=30, **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        g = f.read()["globals"]
        # The pulse flag the tick raised (it outlives the run).
        g["blink-flag"] = Path("%s/agent-tab-blink.%d" % (f.tmp, os.getuid())).exists()
        return g

    def tmpdir(self):
        d = Path(tempfile.mkdtemp(prefix="wpub-"))
        self.addCleanup(shutil.rmtree, d, True)
        return d

    def test_down_flags_and_stops_the_stale_pulse(self):
        d = self.tmpdir()
        g = self.watcher(3, 1, d, bin_=d / "missing", **{"@agent_motion": "1"})
        self.assertEqual(g.get("@agent_status_down"), "1")
        self.assertFalse(g["blink-flag"])           # a stale @agent_motion raises no pulse
        # Control: not down yet, the same motion pulses.
        g = self.watcher(3, 100, d, bin_=d / "missing", **{"@agent_motion": "1"})
        self.assertNotIn("@agent_status_down", g)
        self.assertTrue(g["blink-flag"])

    def test_a_reused_pid_is_not_a_publisher(self):
        d = self.tmpdir()
        log = d / "spawned"
        respawn = d / "respawn"
        respawn.write_text('#!/bin/sh\necho "$*" >> %s\n' % log)
        respawn.chmod(0o755)
        # serve.pid names a live process that is NOT agent-status serve.
        other = subprocess.Popen(["sleep", "30"])
        self.addCleanup(other.kill)
        (d / "serve.pid").write_text("%d\n" % other.pid)
        g = self.watcher(2, 1, d, bin_=respawn)
        self.assertEqual(g.get("@agent_status_down"), "1")
        self.assertEqual(log.read_text().split(), ["serve"])          # and it tried to start one
        # Control: a live `.../agent-status serve` is one.
        fake = d / "bin" / "agent-status"
        fake.parent.mkdir()
        fake.write_text("#!/bin/sh\nwhile :; do sleep 1; done\n")
        fake.chmod(0o755)
        real = subprocess.Popen([str(fake), "serve"])
        self.addCleanup(real.kill)
        (d / "serve.pid").write_text("%d\n" % real.pid)
        log.unlink()
        time.sleep(0.2)
        g = self.watcher(2, 1, d, bin_=respawn)
        self.assertNotIn("@agent_status_down", g)
        self.assertFalse(log.exists())


class WatcherNoticeTests(unittest.TestCase):
    """The watcher posts the STATE NOTICE for a flag-only write too (contract
    §5.3 producer edit 1): an @agent_cua change moves what serve publishes."""

    def test_a_flag_only_change_posts_the_notice(self):
        from test_agent_state_notice import FAKE_LSAPPINFO, FAKE_NOTIFYUTIL, write_exe
        now = int(time.time())
        w = jw.W("main", 1, **{"@agent_state": "running", "@agent_since": "%d running" % (now - 5),
                               "@agent_kind": "claude", "@agent_cua": "1"})
        f = jw.FakeEnv(windows={"@1": w}, panes=[{"window": "@1", "tty": "/dev/ttys900"}])
        self.addCleanup(f.close)
        write_exe(f.bin / "notifyutil", FAKE_NOTIFYUTIL)
        write_exe(f.bin / "lsappinfo", FAKE_LSAPPINFO)
        log = f.dir / "notices.log"
        name = "com.example.test.agent-state." + uuid.uuid4().hex[:8]
        # No live driver: the watcher drops the stale @agent_cua (a flag-only
        # write, @agent_state untouched) and must say so.
        r = f.run("agent-tab-watcher.sh", timeout=20, AGENT_TAB_WATCHER_MAX_TICKS="1", AGENT_STATE_NOTICE=name,
                  NOTICE_LOG=str(log))
        self.assertEqual(r.returncode, 0, r.stderr)
        o = f.read()["windows"]["@1"]["opts"]
        self.assertEqual(o.get("@agent_state"), "running")
        self.assertNotIn("@agent_cua", o)
        self.assertEqual(log.read_text().splitlines() if log.exists() else [], ["-p " + name])


if __name__ == "__main__":
    unittest.main()
