"""DESK tabs: ⌥W / (spaces.conf's `jump` table) → scripts/desk-new.sh →
scripts/agent-launch.sh `start`, the detached launch path (docs/spaces.md
"Desk tabs: one-off asks").

Live, on test_spaces' harness (a PRIVATE `-L` server started with
`-f /dev/null`, spaces.conf sourced with @spaces on, one client attached from
a pty this process opens; never the user's server). No real agent ever runs:
the server's default-shell is /bin/sh and its default-command only records
the new pane's ZSH_AUTOSTART into the test's temp dir, then sleeps; `claude`
is "installed" only as a stub on a fake PATH (LAUNCH_PATH). The server's
global HOME is the temp dir, so ~/desk (desk-new.sh's default, and the title
rule's #{HOME}/desk) is a temp folder too. The autostart line itself is run
once by `zsh -f` with a stub `claude` that records its argv.
Run with unittest or pytest (set TMUX_TMPDIR to a short private dir).
"""
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import time
import unittest

import test_spaces as ts   # module only: the server harness
import test_codex_indicator as ci   # module only: the indicator's fake-tmux harness

HERE = ts.HERE
DESK = HERE / "scripts" / "executable_desk-new.sh"
LAUNCH = HERE / "scripts" / "executable_agent-launch.sh"
TMUX = ts.TMUX
ZSH = shutil.which("zsh")


class Shape(unittest.TestCase):
    def test_jump_slash_runs_desk_new_switched(self):
        lines = [l for l in ts.on_branch().splitlines() if l.startswith("bind -T jump / ")]
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("#{@desk_sh} --switch --client \"#{client_name}\"", lines[0])
        # Its output and exit code never reach run-shell -b's view mode.
        self.assertIn(">/dev/null 2>&1 || true", lines[0])


@unittest.skipUnless(TMUX, "tmux not installed")
class Desk(ts.Server):
    def source(self):
        # Before spaces.conf's first load: the fake PATH and HOME in the
        # global environment its run-shell jobs get, the scripts' source copies.
        if not hasattr(self, "fake"):
            base = os.path.realpath(self.tmp)
            self.base = base
            self.fake = os.path.join(base, "bin")
            self.fhome = os.path.join(base, "fhome")
            self.auto = os.path.join(base, "auto")
            self.proj = os.path.join(base, "my-project")
            # A quote in the copy's path: the autostart line must quote it
            # (agent-launch.sh's sq), which the background test runs.
            self.prompts = os.path.join(base, "it's prompts")
            self.desk = os.path.join(base, "desk")
            for d in (self.fake, self.fhome, self.auto, self.proj):
                os.makedirs(d)
            Path(self.fake, "claude").write_text("#!/bin/sh\nexit 0\n")
            os.chmod(os.path.join(self.fake, "claude"), 0o755)
            for k, v in (("LAUNCH_PATH", self.fake), ("LAUNCH_HOME", self.fhome),
                         ("LAUNCH_PROMPT_DIR", self.prompts), ("HOME", base)):
                self.t("set-environment", "-g", k, v)
            self.t("set", "-g", "@launch_sh", f"bash {LAUNCH}")
            self.t("set", "-g", "@desk_sh", f"bash {DESK}")
        super().source()

    def setUp(self):
        super().setUp()
        self.t("set", "-g", "default-shell", "/bin/sh")
        self.t("set", "-g", "default-command", f'printf %s "$ZSH_AUTOSTART" > {self.auto}/"$TMUX_PANE"; exec sleep 600')
        # The client sits in ANOTHER space; main's current window is noted.
        notes = os.path.join(self.base, "notes")
        os.makedirs(notes)
        self.new_session("notes", path=notes)
        self.wait_home("notes")
        self.attach("notes")
        self.main_cur = self.t("display", "-p", "-t", "=main:", "#{window_id}")

    FIELDS = ["window_id", "window_index", "window_active", "@agent_state", "@agent_kind", "@agent_born",
              "@agent_summary", "pane_id", "pane_start_path"]

    def rows(self, session="main"):
        out = self.t("list-windows", "-t", f"={session}:", "-F", "|".join("#{%s}" % f for f in self.FIELDS))
        return {r.split("|")[0]: dict(zip(self.FIELDS, r.split("|"))) for r in out.splitlines()}

    def desk_new(self, *args):
        env = dict(self.env, TMUX=f"{self.path},0,0", HOME=self.base, LAUNCH_PATH=self.fake,
                   LAUNCH_HOME=self.fhome, LAUNCH_PROMPT_DIR=self.prompts)
        return subprocess.run(["bash", str(DESK), *args], env=env, capture_output=True, text=True, timeout=20)

    def autostart(self, row):
        f = os.path.join(self.auto, row["pane_id"])
        self.wait(lambda: os.path.exists(f), True)
        time.sleep(0.05)
        return Path(f).read_text()

    def assert_desk_tab(self, wid):
        rows = self.rows()
        row = rows[wid]
        # At the END of main, born an agent, titled "new" (no "desk/", no
        # "New Session"), at ~/desk.
        self.assertEqual(max(int(r["window_index"]) for r in rows.values()), int(row["window_index"]))
        self.assertEqual((row["@agent_state"], row["@agent_kind"], row["@agent_summary"]), ("idle", "claude", "new"), row)
        self.assertRegex(row["@agent_born"], r"^\d+$")
        self.assertEqual(row["pane_start_path"], self.desk)
        return row

    def run_autostart(self, line, name="claude"):
        """LINE eval'd as .zshrc does (zsh -f), NAME a stub recording its
        argv: the argv list."""
        stubs = os.path.join(self.base, "stubs")
        os.makedirs(stubs, exist_ok=True)
        Path(stubs, name).write_text('#!/bin/sh\nfor a in "$@"; do printf "%s\\0" "$a"; done > "$OUT"\n')
        os.chmod(os.path.join(stubs, name), 0o755)
        out = os.path.join(self.base, "argv")
        env = {"PATH": f"{stubs}:/usr/bin:/bin", "HOME": self.base, "OUT": out, "AUTO": line}
        r = subprocess.run([ZSH, "-f", "-c", 'eval "$AUTO"'], env=env, capture_output=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return Path(out).read_bytes().split(b"\0")[:-1]

    def window_states(self):
        """{window id: @agent_state} of every window in every session."""
        out = self.t("list-windows", "-a", "-F", "#{window_id}|#{@agent_state}")
        return dict(l.split("|", 1) for l in out.splitlines())

    # ------------------------------------------------------------------
    @unittest.skipUnless(ZSH, "zsh not installed")
    def test_background_tab_takes_its_prompt_by_file_and_moves_nothing(self):
        prompt = "-find me a 2-bed in Westwood under $4k, 'garage' a \"must\"\n`date` $(id) ; | & \\n\ttab\n"
        pf = os.path.join(self.base, "ask.txt")
        Path(pf).write_text(prompt)
        before = self.on()
        states = self.window_states()
        r = self.desk_new("--prompt-file", pf)
        self.assertEqual(r.returncode, 0, r.stderr)
        wid = r.stdout.strip()
        self.assertRegex(wid, r"^@\d+$")
        self.assertEqual(r.stderr, "")
        row = self.assert_desk_tab(wid)
        self.assertTrue(os.path.isdir(self.desk))
        # No client switch, main's current window is still its own, and no
        # window but the new one was born (main's current one above all).
        self.assertEqual(self.on(), before)
        self.assertEqual(self.t("display", "-p", "-t", "=main:", "#{window_id}"), self.main_cur)
        self.assertEqual(self.window_states(), dict(states, **{wid: "idle"}))
        self.assertEqual(self.window_states()[self.main_cur], "")
        # The prompt went by file: the autostart names a private copy (its
        # path, with a quote in it, quoted), and the text is nowhere on the
        # tab's command line; run, it hands claude the text as one argument.
        auto = self.autostart(row)
        self.assertTrue(auto.startswith('claude -- "$(<'), auto)
        self.assertNotIn("Westwood", auto)
        (copy,) = [os.path.join(self.prompts, f) for f in os.listdir(self.prompts)]
        self.assertEqual(Path(copy).read_text(), prompt)
        self.assertEqual(stat.S_IMODE(os.stat(copy).st_mode), 0o600)
        # The caller's file may go at once: the tab reads the copy.
        os.unlink(pf)
        self.assertEqual(self.run_autostart(auto), [b"--", prompt.rstrip("\n").encode()])

    def test_concurrent_launches_each_birth_their_own_window(self):
        # Review 2026-12-04: a birth aimed at '$SID:{end}' could land on a
        # window another client added at the end in between. Three starts
        # into main at once, with plain new-windows racing them: each start's
        # window is born, nothing else is. The script's tmux is a wrapper that
        # adds an intruder at main's end right after each of its new-windows
        # (between start's two calls, every time), and more race from here.
        log = os.path.join(self.base, "intruders")
        wrap = os.path.join(self.base, "tmux-wrap")
        Path(wrap).write_text(
            "#!/bin/sh\n"
            f'out=$({TMUX} "$@"); rc=$?\n'
            f'case "$1" in new-window) {TMUX} new-window -d -a -t "=main:{{end}}" -P -F "#{{window_id}}" >> {log};; esac\n'
            '[ -n "$out" ] && printf "%s\\n" "$out"\nexit $rc\n')
        os.chmod(wrap, 0o755)
        env = dict(self.env, TMUX=f"{self.path},0,0", HOME=self.base, LAUNCH_PATH=self.fake,
                   LAUNCH_HOME=self.fhome, LAUNCH_PROMPT_DIR=self.prompts, LAUNCH_TMUX_BIN=wrap)
        os.makedirs(self.desk, exist_ok=True)
        states = self.window_states()
        procs = [subprocess.Popen(["bash", str(LAUNCH), "start", "main", self.desk if i % 2 else self.proj],
                                  env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                 for i in range(3)]
        intruders = [self.t("new-window", "-d", "-a", "-t", "=main:{end}", "-P", "-F", "#{window_id}")
                     for _ in range(3)]
        wids = []
        for p in procs:
            out, err = p.communicate(timeout=20)
            self.assertEqual(p.returncode, 0, err)
            wids.append(out.strip())
        self.assertEqual(len(set(wids)), 3, wids)
        intruders += Path(log).read_text().split()
        self.assertEqual(len(intruders), 6, intruders)
        want = dict(states, **{w: "idle" for w in wids}, **{w: "" for w in intruders})
        self.assertEqual(self.window_states(), want)
        rows = self.rows()
        for w in wids:
            self.assertEqual(rows[w]["@agent_kind"], "claude", rows[w])

    def test_switch_moves_the_named_client_and_no_prompt_is_plain_claude(self):
        r = self.desk_new("--switch", "--client", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        wid = r.stdout.strip()
        row = self.assert_desk_tab(wid)
        self.assertEqual(self.on(), f"main:{wid}")
        self.assertEqual(self.autostart(row), "claude")

    def test_agent_flag_and_the_default_agent(self):
        # --agent codex: a codex desk tab; no --agent: the DEFAULT agent
        # (@agent_default, resolved by agent-launch.sh start); --agent claude
        # wins over it. Each armed for the sweep (born/<wid>).
        Path(self.fake, "codex").write_text("#!/bin/sh\nexit 0\n")
        os.chmod(os.path.join(self.fake, "codex"), 0o755)
        Path(self.fake, "aider").write_text("#!/bin/sh\nexit 0\n")
        os.chmod(os.path.join(self.fake, "aider"), 0o755)
        codex_home = os.path.join(self.base, "codex-home")     # logged in
        os.makedirs(codex_home)
        Path(codex_home, "auth.json").write_text("{}")
        self.env["CODEX_HOME"] = codex_home
        state = os.path.join(self.base, "state")
        born = lambda w: os.path.exists(os.path.join(state, "tmux-desk", "born", w))
        self.env["XDG_STATE_HOME"] = state
        for args, default, kind in ((("--agent", "codex"), None, "codex"), ((), "codex", "codex"),
                                    (("--agent", "claude"), "codex", "claude"), ((), "", "claude")):
            if default is not None:
                self.t("set", "-g", "@agent_default", default)
            r = self.desk_new(*args)
            self.assertEqual(r.returncode, 0, r.stderr)
            wid = r.stdout.strip()
            row = self.rows()[wid]
            self.wait(lambda: self.rows()[wid]["@agent_kind"], kind)
            self.assertEqual(self.autostart(row), kind, args)
            self.assertEqual(row["pane_start_path"], self.desk)
            self.assertTrue(born(wid), args)
        self.assertNotEqual(self.desk_new("--agent").returncode, 0)
        # A hookless agent (route --agent aider): it opens, a marked shell at
        # ~/desk, never born, so not armed for the sweep.
        r = self.desk_new("--agent", "aider")
        self.assertEqual(r.returncode, 0, r.stderr)
        wid = r.stdout.strip()
        self.assertEqual(self.t("display", "-p", "-t", wid, "#{@agent_state}|#{@agent_harness}"), "|aider")
        self.assertFalse(born(wid))
        # With an ask (route --agent aider "text"): it opens all the same; the
        # text is typed in once aider is ready (agent-launch's type-when-ready).
        pf = os.path.join(self.base, "ask.txt")
        Path(pf).write_text("do it")
        r = self.desk_new("--agent", "aider", "--prompt-file", pf)
        self.assertEqual(r.returncode, 0, r.stderr)
        wid = r.stdout.strip()
        self.assertEqual(self.t("display", "-p", "-t", wid, "#{@agent_state}|#{@agent_harness}"), "|aider")

    @unittest.skipUnless(ZSH, "zsh not installed")
    def test_model_and_mode_go_through_to_the_agent_or_nothing_opens(self):
        Path(self.fake, "codex").write_text("#!/bin/sh\nexit 0\n")
        os.chmod(os.path.join(self.fake, "codex"), 0o755)
        pf = os.path.join(self.base, "ask.txt")
        Path(pf).write_text("find $(me) a scooter")
        # As the phone's gateway calls it: --prompt-file, --agent, then these.
        for args, name, want in (
                (("--prompt-file", pf, "--agent", "claude", "--model", "claude-opus-5-6[1m]", "--mode", "plan"), "claude",
                 [b"--model", b"claude-opus-5-6[1m]", b"--permission-mode", b"plan", b"--", b"find $(me) a scooter"]),
                (("--model", "opus"), "claude", [b"--model", b"opus"]),
                (("--mode", "auto"), "claude", [b"--permission-mode", b"auto"]),
                (("--agent", "codex", "--model", "gpt-5.6-sol"), "codex", [b"-m", b"gpt-5.6-sol"])):
            r = self.desk_new(*args)
            self.assertEqual((r.returncode, r.stderr), (0, ""), args)
            row = self.rows()[r.stdout.strip()]
            self.assertEqual(row["pane_start_path"], self.desk)
            self.assertEqual(self.run_autostart(self.autostart(row), name), want)
        before = self.window_states()
        for args, words in (
                (("--mode", "bypassPermissions"), "it skips the permission checks"),
                (("--mode", "BYPASS-permissions"), "it skips the permission checks"),
                (("--mode", "dontAsk"), "it skips the permission checks"),
                (("--dangerously-skip-permissions",), "usage: desk-new.sh"),
                (("--agent", "codex", "--mode", "plan"), "codex takes no --mode"),
                (("--agent", "nope", "--model", "opus"), "no agent 'nope'"),
                (("--model", "opus; rm -rf x"), "bad --model"), (("--model", "$(id)"), "bad --model"),
                (("--model", "a b"), "bad --model"), (("--model", "opus\nid"), "bad --model"),
                (("--model", ""), "bad --model"), (("--mode", ""), "bad --mode"),
                (("--mode", "plan; rm -rf x"), "bad --mode"), (("--mode", "plan\n"), "bad --mode"),
                (("--model",), "[--model M] [--mode M]"), (("--help",), "[--model M] [--mode M]")):
            r = self.desk_new(*args)
            self.assertEqual((r.returncode, r.stdout), (2, ""), (args, r.stderr))
            self.assertIn(words, r.stderr, args)
        self.assertEqual(self.window_states(), before)

    def test_option_w_slash_opens_a_desk_tab_and_switches(self):
        before = set(self.rows())
        self.key("M-w", "/")
        self.wait(lambda: len(set(self.rows()) - before), 1, timeout=6)
        wid = (set(self.rows()) - before).pop()
        self.assert_desk_tab(wid)
        self.wait(self.on, f"main:{wid}")

    def test_a_non_desk_start_keeps_its_project_title_and_bad_spaces_fail(self):
        env = dict(self.env, TMUX=f"{self.path},0,0", HOME=self.base, LAUNCH_PATH=self.fake,
                   LAUNCH_HOME=self.fhome, LAUNCH_PROMPT_DIR=self.prompts)
        run = lambda *a: subprocess.run(["bash", str(LAUNCH), "start", *a], env=env,
                                        capture_output=True, text=True, timeout=20)
        r = run("main", self.proj)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.rows()[r.stdout.strip()]["@agent_summary"], "my-project/New Session")
        n = len(self.rows())
        self.assertEqual(run("nosuch", self.proj).returncode, 1)
        self.t("new-session", "-d", "-s", "stash")   # a hidden session is never a space
        self.assertEqual(run("stash", self.proj).returncode, 1)
        self.assertEqual(run("main").returncode, 2)
        self.assertEqual(len(self.rows()), n)


class DeskTitle(unittest.TestCase):
    """agent-tab-indicator.sh on a desk tab, on test_codex_indicator's FAKE
    tmux harness (a JSON file for the server, a fake condenser that answers
    "Condensed title"; HOME is its temp root): no project in front of the
    label, and "new", never "New Session", before the first prompt."""
    setUp = ci.IndicatorIntegrationTests.setUp
    tearDown = ci.IndicatorIntegrationTests.tearDown
    bind = ci.IndicatorIntegrationTests.bind
    window = ci.IndicatorIntegrationTests.window
    wait_for = ci.IndicatorIntegrationTests.wait_for
    summary_after = ci.IndicatorIntegrationTests.summary_after

    def hook(self, mode, cwd, sid="aaaa", **payload):
        env = dict(self.env, TMUX="/fake/owned,12,0", TMUX_PANE="%42")
        r = subprocess.run(["bash", str(self.script), mode, "claude"], input=json.dumps(dict(session_id=sid, cwd=cwd, **payload)),
                           text=True, capture_output=True, env=env, cwd=self.root, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.window()

    def test_desk_placeholder_is_new_and_titles_have_no_project(self):
        desk = str(self.root / "desk")
        self.assertEqual(self.hook("idle", desk, source="startup")["@agent_summary"], "new")
        self.assertEqual(self.hook("idle", desk + "/2026-12-04-scooters", source="startup")["@agent_summary"], "new")
        self.hook("running", desk, prompt="find me scooter options under 800")
        self.wait_for("finished")
        self.assertEqual(self.summary_after("Condensed title"), "Condensed title")

    def test_a_slash_in_a_desk_title_never_reaches_the_label(self):
        # The sidebar splits a label at its first "/" (project/title), and a
        # desk label has no project: a "/" from a prompt or a model title
        # would read as one. sanitize_summary already maps every "/" to a
        # space before a label is stored (interim and condensed alike).
        desk = str(self.root / "desk")
        (self.bin / "copilot").write_text(ci.FAKE_COPILOT.replace("Condensed title", "TCP/IP w/ Sam"))
        (self.cond / "block").touch()
        w = self.hook("running", desk, prompt="TCP/IP setup for lunch w/ Sam")
        self.wait_for("started")
        self.assertNotIn("/", w["@agent_summary"])
        self.assertTrue(w["@agent_summary"].startswith("TCP IP setup"), w)
        (self.cond / "block").unlink()
        self.wait_for("finished")
        self.assertEqual(self.summary_after("TCP IP w Sam"), "TCP IP w Sam")

    def test_a_folder_merely_named_like_desk_keeps_its_project(self):
        self.assertEqual(self.hook("idle", str(self.root / "desktop"), source="startup")["@agent_summary"],
                         "desktop/New Session")


if __name__ == "__main__":
    unittest.main()
