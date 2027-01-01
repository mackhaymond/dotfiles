"""SPACES (docs/spaces.md): spaces.conf + scripts/space.sh.

Real tmux, never the live server: each test gets its own `-L` socket started
with `-f /dev/null`, sets what tmux.conf would set before the source-file
(@space_hidden_sessions, @spaces, and @space_sh pointed at the chezmoi source
copy of the script), sources spaces.conf, and attaches one client from a
pseudo-terminal this process opens itself (pty.fork). Keys are delivered with
`send-keys -K -c <client>`, i.e. through the client's key tables exactly as
typed; mouse clicks are SGR mouse reports written into the client's terminal.
The registry and every other state file live in the test's temp dir
(@space_registry, and XDG_STATE_HOME in the server's environment); tabs a
close would hand to closed-tabs.sh go to @space_closer instead (none, or a
recorder). The script is only ever run with TMUX pointing at the test server.
Teardown kills the client, kill-servers the socket and removes its file.
Run with unittest or pytest.
"""
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unittest
import uuid

HERE = Path(__file__).resolve().parents[1]
CONF = HERE / "tmux.conf.tmpl"
SPACES = HERE / "spaces.conf"
SCRIPT = HERE / "scripts" / "executable_space.sh"
DASH = HERE / "scripts" / "executable_space-dash.sh"
NOTIFY = HERE / "scripts" / "executable_notify.sh"
STASH = HERE / "scripts" / "executable_stash.sh"
CLOSED = HERE / "scripts" / "executable_closed-tabs.sh"
STASH_ROOT_CONF = HERE / "scripts" / "stash-root-keys.conf"
WEZTERM =HERE.parent / "wezterm" / "wezterm.lua.tmpl"
TMUX = shutil.which("tmux")
HIDDEN = "agents stash scratch btop-popup pending master"
COLS, ROWS = 140, 20
# agent-status's outputs: writing these is not a raw status change.
PUBLISHED = ("@agent_show", "@agent_loud", "@agent_tint", "@agent_motion", "@agent_glyph", "@agent_busy",
             "@agent_blink", "@agent_status_down")


def conf_line(prefix):
    """The one tmux.conf.tmpl line starting with `prefix`, with the lines it
    continues onto (a trailing backslash) joined back on by newlines."""
    lines = CONF.read_text().splitlines()
    hits = [i for i, l in enumerate(lines) if l.startswith(prefix)]
    assert len(hits) == 1, (prefix, [lines[i] for i in hits])
    i = hits[0]
    out = [lines[i]]
    while out[-1].endswith("\\"):
        i += 1
        out.append(lines[i])
    return "\n".join(out)


# tmux.conf lines spaces.conf rebinds when on and restores verbatim when off.
TODAY_BINDS = [conf_line(p) for p in ("bind c ", "bind C-t ", "bind R ", "bind k ", "bind K ", "bind C-k ", "bind x ", "bind C-l ")]
# The session picker and the Option-W menu: tmux.conf binds them on every
# load; spaces.conf unbinds the picker / gives M-w to the agent leader when on,
# and leaves them alone when off (prefix r re-runs tmux.conf first).
PICKER_BINDS = [conf_line(p) for p in ("bind-key a ", "bind-key C-a ", "bind-key -n M-w ")]


def else_branch():
    text = SPACES.read_text()
    return text[text.index("\n%else\n"):text.index("\n%endif")]


def on_branch():
    text = SPACES.read_text()
    return text[text.index('\n%if "#{==:#{@spaces},on}"\n'):text.index("\n%else\n")]


# The one place off differs from a pre-spaces server: prefix M-1..9 select
# window N, and WezTerm's digit chords (User0..26, one private sequence each)
# do what their keys did before spaces.
OFF_META = [l for l in else_branch().splitlines()
            if re.match(r'bind -N "Select window \d" M-\d |bind -n User\d+ ', l)]
# And ⌘⇧B (User29, the sidebar width), bound above the %if in both modes: its
# no-agent-ui line, as the test servers point @space_agent_ui at nothing.
SIDEBAR_KEYS = [l for l in SPACES.read_text().split('\n%if "#{==:#{@spaces},on}"\n')[0].splitlines()
                if l.startswith("bind -n User29 ")]
# WezTerm's digit chords: row (CTRL C-N to the pane, ALT M-N to the pane, CMD
# space; all three window N when off) -> sequence.
# This space's chip, as text: █⌘N name (󰋜 while on its home), then the
# powerline edge.
CHIP_RE = "█⌘(\\d) ([\\w-]+)(?: 󰋜)?\ue0b0"
CHORD = {(row, n): f"\x1b[91{r}{n}~" for r, row in ((1, "CTRL"), (2, "ALT"), (3, "CMD")) for n in range(1, 10)}


class ConfigShape(unittest.TestCase):
    def test_else_branch_restores_todays_rebound_keys_verbatim(self):
        text = else_branch() + "\n"
        for b in TODAY_BINDS:
            self.assertIn("\n" + b + "\n", text)   # whole lines (bind K spans two)

    def test_shift_tab_keys_ask_which_space_when_on(self):
        # CMD+SHIFT+T / CMD+SHIFT+R: the space picker in a popup, opened as
        # Option-N's is; tmux.conf's own C-t / K are gone from the on branch.
        on = on_branch().splitlines()
        popup = ("bind {key} run-shell -C \"display-popup -c '#{{client_tty}}' -E -w 80% -h 70% -x '##{{E:@popup_x}}' "
                 "-d '##{{pane_current_path}}' \\\"#{{@space_sh}} pick-tab {kind} '#{{client_tty}}'\\\"\"")
        self.assertIn(popup.format(key="C-t", kind="shell"), on)
        self.assertIn(popup.format(key="K", kind="agent"), on)
        self.assertEqual([l for l in on if l.startswith(("bind C-t ", "bind K "))],
                         [popup.format(key="C-t", kind="shell"), popup.format(key="K", kind="agent")])
        # The off copies are tmux.conf's: $HOME and claude-dir-picker.
        self.assertIn("claude-dir-picker.sh", conf_line("bind K "))
        self.assertTrue(conf_line("bind C-t ").endswith('-c "#{HOME}"'))

    def test_flag_and_hidden_list_live_in_tmux_conf(self):
        text = CONF.read_text()
        self.assertRegex(text, r"(?m)^set -g @spaces (on|off)$")
        self.assertIn(f"set -g @space_hidden_sessions '{HIDDEN}'", text)
        self.assertNotIn("@space_hidden_sessions '", SPACES.read_text())
        # Sourced last, after the flag is set (parse-time %if).
        last = [l for l in text.splitlines() if l.strip() and not l.startswith("#")][-1]
        self.assertEqual(last, 'source-file -F "#{d:current_file}/spaces.conf"')

    def test_no_shell_commands_in_status_formats(self):
        for l in on_branch().splitlines():
            if l.startswith("set -g") and ("status-format" in l or "@space_" in l):
                self.assertNotIn("#(", l)

    def test_hook_slots_do_not_collide_with_tmux_conf(self):
        ours = set(re.findall(r"set-hook -g '([a-z-]+\[\d+\])'", SPACES.read_text()))
        theirs = set(re.findall(r"set-hook -g '?([a-z-]+(?:\[\d+\])?)", CONF.read_text()))
        theirs = {t if "[" in t else t + "[0]" for t in theirs}
        self.assertTrue(ours)
        self.assertFalse(ours & theirs, ours & theirs)
        self.assertFalse(any(o.endswith("[90]") for o in ours))  # tmux-mcp's poke hooks

    def test_else_unbinds_every_root_key_the_on_branch_binds(self):
        user = {f"User{i}" for i in range(27)}
        meta = {f"M-{n}" for n in range(1, 10)}
        on = set(re.findall(r"^bind -n (\S+)", on_branch(), re.M)) - {"MouseDown1Status"}
        off = set(re.findall(r"^unbind -q -n (\S+)", else_branch(), re.M))
        on_unbound = set(re.findall(r"^unbind -q -n (\S+)", on_branch(), re.M))
        # M-w: tmux.conf's menu comes back on reload (PICKER_BINDS). M-f: the
        # leader's first key, unbound in both modes so a reload drops it.
        # M-1..9: Option-N was "shell N"; now it is the pane's in both modes,
        # unbound in both so a reload from an older spaces.conf drops it.
        self.assertEqual(on - user - {"M-w"}, off - {"M-f"} - meta)
        self.assertEqual(on_unbound, {"M-f"} | meta)
        self.assertTrue(meta <= off)
        self.assertFalse(on & (meta | {"M-f"}))
        # The WezTerm chords are bound in both branches (off: the old thing).
        self.assertEqual(on & user, user)
        self.assertEqual(set(re.findall(r"^bind -n (User\d+) ", else_branch(), re.M)), user)
        # OPT+N (User9..17) is M-N to the pane in BOTH modes, the same lines.
        opt = [f"bind -n User{n + 8} send-keys M-{n}" for n in range(1, 10)]
        for branch in (on_branch(), else_branch()):
            self.assertEqual([l for l in branch.splitlines() if re.match(r"bind -n User(9|1[0-7]) ", l)], opt)
        # Pinned agent N is ⌥W then N: the jump table's digits, the letters' pattern.
        pin = [f'bind -T jump {n} {{ set -g @space_pin_n {n} ; run-shell -C "#{{E:@space_pin_go}}" ; '
               f'run-shell -b "notifyutil -p com.mackhaymond.tmux.focus" }}' for n in range(1, 10)]
        self.assertEqual([l for l in on_branch().splitlines() if re.match(r"bind -T jump [1-9] ", l)], pin)
        # 0 is no pin: with - and = beside it, it is one of the three "done
        # with this tab" keys (0 snooze, - settle, = park).
        [zero] = [l for l in on_branch().splitlines() if re.match(r"bind -T jump 0 ", l)]
        self.assertIn("snooze.sh menu", zero)
        # ⌥W then a capital: that agent's diff, the letter lowercased into the
        # same @space_jump_key; all 26, nothing else in capitals.
        diff = [f'bind -T jump {c.upper()} {{ set -g @space_jump_key {c} ; run-shell -C "#{{E:@space_diff_go}}" ; '
                f'run-shell -b "notifyutil -p com.mackhaymond.tmux.focus" }}' for c in "abcdefghijklmnopqrstuvwxyz"]
        self.assertEqual([l for l in on_branch().splitlines() if re.match(r"bind -T jump [A-Z] ", l)], diff)
        for opt in ("@space_diff_hit", "@space_diff", "@space_diff_go"):
            self.assertIn(f"\nset -gu {opt}\n", else_branch())

    def test_user_keys_match_wezterm_and_are_set_in_both_modes(self):
        head = SPACES.read_text().split('\n%if "#{==:#{@spaces},on}"\n')[0]
        got = dict(re.findall(r'^set -s user-keys\[(\d+)\] "\\e(\[\d+~)"$', head, re.M))
        want = {str(i): CHORD[(row, n)][1:] for i, (row, n) in
                enumerate((row, n) for row in ("CTRL", "ALT", "CMD") for n in range(1, 10))}
        # User27 / User28: CMD+E / CMD+SHIFT+E, the agent launcher popup
        # (agent-ui launch; ⌘⇧E with --pick-space).
        want["27"] = "[9140~"
        want["28"] = "[9141~"
        # User29: CMD+SHIFT+B, the sidebar width cycle (agent-ui sidebar-mode).
        want["29"] = "[9142~"
        self.assertEqual(got, want)
        self.assertRegex(WEZTERM.read_text(), r'key = "e",\s*mods = "CMD",\s*action = wezterm\.action\.SendString\("\\x1b\[9140~"\)')
        self.assertRegex(WEZTERM.read_text(), r'key = "E",\s*mods = "CMD",\s*action = wezterm\.action\.SendString\("\\x1b\[9141~"\)')
        self.assertRegex(WEZTERM.read_text(), r'key = "B",\s*mods = "CMD",\s*action = wezterm\.action\.SendString\("\\x1b\[9142~"\)')

    def test_user29_is_bound_in_both_modes(self):
        # ⌘⇧B is the sidebar's, which is there with spaces off too: bound
        # above the %if (fallback notice, then agent-ui when it is there at
        # load), touched by neither branch.
        head = SPACES.read_text().split('\n%if "#{==:#{@spaces},on}"\n')[0]
        binds = [l.strip() for l in head.splitlines() if l.strip().startswith("bind -n User29 ")]
        self.assertEqual(len(binds), 2, binds)
        self.assertIn("sidebar: agent-ui is not installed", binds[0])
        self.assertEqual(binds[1], "bind -n User29 run-shell -b \"'#{@space_agent_ui}' sidebar-mode cycle --client '#{client_tty}' >/dev/null 2>&1; true\"")
        self.assertNotIn("User29", on_branch())
        self.assertNotIn("User29", else_branch())

    def test_no_meta_j_k(self):
        # Claude Code binds meta+j (app:toggleTerminal); next/prev use M-l/M-h.
        self.assertNotRegex(on_branch(), r"(?m)^bind -n M-[jk] ")

    def test_jump_binds_every_stash_root_key(self):
        # A key `jump` misses falls back to root, where prefix v's
        # stash-root-keys.conf binds these while a selection exists (or stale
        # after one): ⌥W then Enter typed \r into the pane, or parked the
        # selection. Each must be bound in `jump`, so it never gets there.
        keys = re.search(r'(?m)^STASH_ROOT_KEYS="([^"]*)"$', STASH.read_text()).group(1).split()
        self.assertIn("Enter", keys)
        jump = set(re.findall(r"^bind -T jump (\S+) ", on_branch(), re.M))
        self.assertEqual(set(keys) - jump, set())
        # ⌥W ; (the overflow keys' table jump2) falls back to root the same way.
        jump2 = set(re.findall(r"^bind -T jump2 (\S+) ", on_branch(), re.M))
        self.assertEqual(set(keys) - jump2, set())
        # ⌘E is a popup (agent-ui launch), which takes every key while up: no
        # `launch` table left for a key to fall through.
        self.assertNotRegex(SPACES.read_text(), r"(?m)^\s*bind -T launch ")

    def test_off_binds_prefix_meta_digits_to_windows(self):
        self.assertEqual([l.split()[5] for l in OFF_META if l.startswith("bind -N")], [f"M-{n}" for n in range(1, 10)])

    def test_digit_chords_per_mode(self):
        # Spaces on: CMD+N (User18..26) is space N's home, the very command of
        # prefix N; CTRL+N (User0..8) is C-N to the pane; nothing is "agent N"
        # (prefix M-N unbound). Off: CTRL+N and CMD+N select window N, as
        # before spaces, and prefix M-N too.
        on, off = on_branch().splitlines(), else_branch().splitlines()
        cmd = lambda lines, k: next(l.split(" ", 3)[3] for l in lines if l.startswith(f"bind -n User{k} "))
        for n in range(1, 10):
            space = next(l for l in on if l.startswith(f'bind -N "Go to space {n}" {n} '))
            self.assertEqual(cmd(on, n + 17), space.split(f'"Go to space {n}" {n} ', 1)[1])
            self.assertIn(f"@space_index}},{n}", cmd(on, n + 17))
            self.assertEqual(cmd(on, n - 1), f"send-keys C-{n}")
            self.assertIn(f"unbind -q M-{n}", on)
            self.assertFalse([l for l in on if re.match(rf"bind (-N \"[^\"]*\" )?M-{n} ", l)])
            for k in (n - 1, n + 17):
                self.assertEqual(cmd(off, k), f"select-window -t :={n}")
            self.assertIn(f'bind -N "Select window {n}" M-{n} select-window -t :={n}', off)
        self.assertNotRegex(SPACES.read_text(), r"space_sh\} agent |Go to agent")
        self.assertNotIn("\n    agent)", SCRIPT.read_text())

    def test_wezterm_digit_rows(self):
        # CTRL+N → \e[911N~ (C-N), ALT+N → \e[912N~ (M-N), CMD+N → \e[913N~
        # (space): one sequence per chord, sent whatever @spaces says, no
        # prefix, no bare ESC N. The mixed chords do nothing.
        text = WEZTERM.read_text()
        loop = text[text.rindex("for i = 1, 9 do"):]
        self.assertIn('{ { "CTRL", "1" }, { "ALT", "2" }, { "CMD", "3" } }', loop)
        self.assertIn('SendString("\\x1b[91" .. row[2] .. d .. "~")', loop)
        self.assertIn('{ "CMD|ALT", "CMD|CTRL", "CTRL|ALT", "CMD|SHIFT" }', loop)
        self.assertIn("wezterm.action.Nop", loop)
        self.assertNotIn('mods = "CTRL" }', loop)   # no prefix (C-s) sent

    def test_script_refuses_without_tmux(self):
        env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        for args in (["sync"], ["close", "$1"], ["move-to", "@1", "$1"], ["shell", "1", "$0"], ["revive", "x", "/tmp"]):
            r = subprocess.run(["bash", str(SCRIPT), *args], env=env, capture_output=True, text=True, timeout=10)
            self.assertEqual(r.returncode, 3, args)
            self.assertIn("refusing", r.stderr)


class DashHints(unittest.TestCase):
    """The home dashboard's key hints, drawn by `space-dash.sh --once` against
    a tmux stand-in (SPACE_TMUX_BIN) that answers its one read with a canned
    pane of a given width and N idle agents: no server at all."""

    FULL1 = "⌘1-9 space · ⌥W letter jump · ⌥W digit pin · ⌥W ⇧letter diff · ⌥` agent↔shell"
    FULL2 = "⌘T new shell · ⌘R new agent · ⌘⇧T/R in a space · ⌥N new space · prefix v select tabs · prefix Q close space"

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="dash-hints-")
        cls.fake = os.path.join(cls.tmp, "tmux")
        Path(cls.fake).write_text(
            "#!/bin/sh\n"
            '[ "$1" = display-message ] || exit 0\n'
            "U=$(printf '\\037')\n"
            "printf 'S%s%%1%sproj%s/nonexistent%s#cba6f7%s⌘2%s%s%s9%s0%s0\\n' "
            '"$U" "$U" "$U" "$U" "$U" "$U" "$FAKE_W" "$U" "$U" "$U"\n'
            "i=0; while [ $i -lt $FAKE_AGENTS ]; do\n"
            "  printf 'W%sa%sidle%s%s%s%sagent %s%s%s\\n' \"$U\" \"$U\" \"$U\" \"$U\" \"$U\" \"$U\" $i \"$U\" \"$U\"\n"
            "  i=$((i + 1)); done\n")
        os.chmod(cls.fake, 0o755)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def frame(self, width, agents):
        env = dict(os.environ, SPACE_TMUX_BIN=self.fake, TMUX="/nonexistent,0,0", TMUX_PANE="%1",
                   FAKE_W=str(width), FAKE_AGENTS=str(agents), LC_ALL="en_US.UTF-8")
        r = subprocess.run(["bash", str(DASH), "--once"], env=env, capture_output=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", r.stdout.decode()).replace("\r", "")
        lines = out.rstrip("\n").split("\n")
        self.assertEqual(len(lines), 9, lines)                             # the 9-row pane, filled
        for line in lines:
            self.assertLessEqual(len(line), width, line)                  # nothing past the edge
        return lines

    @staticmethod
    def hints(line):
        return line.strip().split(" · ") if line.strip() else []

    def test_one_row_when_everything_fits(self):
        lines = self.frame(220, 1)
        self.assertEqual(lines[-1], "  " + self.FULL1 + " · " + self.FULL2)
        self.assertIn("agent 0", lines[-5])
        self.assertEqual(lines[-2], "")

    def test_two_rows_when_it_does_not_and_an_agent_row_is_spare(self):
        for agents in (0, 1, 3):
            lines = self.frame(140, agents)
            self.assertEqual(lines[-2:], ["  " + self.FULL1, "  " + self.FULL2], agents)
        self.assertEqual(self.frame(140, 0)[4], "  no agents here · ⌘R starts one")

    def test_narrow_drops_whole_hints_least_important_first(self):
        all_hints = self.hints(self.FULL1) + self.hints(self.FULL2)
        # Four agents fill every row: one hint row, dropped by priority.
        expect = {
            160: ["⌘1-9 space", "⌥W letter jump", "⌥W digit pin", "⌥` agent↔shell", "⌘T new shell",
                  "⌘R new agent", "⌥N new space", "prefix v select tabs", "prefix Q close space"],
            120: ["⌘1-9 space", "⌥W letter jump", "⌥` agent↔shell", "⌘T new shell", "⌘R new agent",
                  "⌥N new space", "prefix Q close space"],
            60: ["⌘1-9 space", "⌥W letter jump", "⌘T new shell", "⌘R new agent"],
            30: ["⌘1-9 space", "⌥W letter jump"],
            16: ["⌥W letter jump"],
            10: [],
        }
        for width, want in expect.items():
            lines = self.frame(width, 4)
            self.assertEqual(sum(l.startswith("  ○") for l in lines), 4, width)   # all four agents still shown
            self.assertTrue(lines[-2].startswith("  ○"), width)            # and the hint is one row
            got = self.hints(lines[-1])
            self.assertEqual(got, want, width)
            self.assertNotIn("…", lines[-1], width)                        # never cut mid-hint
            self.assertEqual(got, [h for h in all_hints if h in got], width)   # display order kept
        # Two rows: each row drops its own, the same way.
        lines = self.frame(60, 1)
        self.assertEqual(self.hints(lines[-2]), ["⌘1-9 space", "⌥W letter jump", "⌥` agent↔shell"])
        self.assertEqual(self.hints(lines[-1]), ["⌘T new shell", "⌘R new agent", "⌥N new space"])
        # Narrower always keeps a subset of what wider kept.
        prev = set(all_hints)
        for width in range(200, 8, -3):
            got = set(self.hints(self.frame(width, 4)[-1]))
            self.assertLessEqual(got, prev, width)
            prev = got


class Server(unittest.TestCase):
    """A -L test server with spaces.conf sourced and one attached client."""
    flag = "on"

    def setUp(self):
        self.sock = "spaces-test-" + uuid.uuid4().hex[:12]
        self.tmp = tempfile.mkdtemp(prefix="spaces-test-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.env["TERM"] = "xterm-256color"
        self.env["XDG_STATE_HOME"] = os.path.join(self.tmp, "state")   # notify.sh's log too
        self.env["AGENT_FOCUS_NOTICE"] = ""                             # notify.sh posts nothing
        self.env["AGENT_STATE_NOTICE"] = ""                             # nor space.sh's state notice
        self.home_dir = os.path.realpath(self.tmp)
        self.registry = os.path.join(self.tmp, "spaces.tsv")
        self.path = None
        self.child = None
        self.addCleanup(self.reap)
        self.t("new-session", "-d", "-s", "main", "-x", str(COLS), "-y", str(ROWS), "-c", self.env["HOME"])
        self.path = self.t("display", "-p", "#{socket_path}")
        self.t("set", "-g", "exit-empty", "off")
        self.t("set", "-g", "base-index", "1")
        self.t("set", "-g", "renumber-windows", "on")
        self.t("set", "-g", "mouse", "on")
        self.t("set", "-g", "status-left", "")
        self.t("set", "-g", "status-right", "RIGHT")
        self.t("move-window", "-s", "main:0", "-t", "main:1")
        self.t("set", "-g", "@space_hidden_sessions", HIDDEN)
        self.t("set", "-g", "@space_sh", f"bash {SCRIPT}")
        self.t("set", "-g", "@space_dash", f"bash {DASH}")
        self.t("set", "-g", "@space_agent_ui", os.path.join(self.tmp, "no-agent-ui"))   # never the real one
        self.t("set", "-g", "@notify_sh", f"zsh -f {NOTIFY}")                          # the source copy
        self.t("set", "-g", "@space_registry", self.registry)
        self.t("set", "-g", "@space_closer", "none")
        self.t("set", "-g", "@space_catalog_sync", "off")                              # never npm from a test
        self.t("set", "-g", "@spaces", self.flag)
        self.source()
        if self.flag == "on":
            self.wait_home("main")

    # -- harness ---------------------------------------------------------
    def t(self, *args, check=True):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, timeout=10)
        if check and r.returncode:
            raise AssertionError(f"tmux {args}: {r.stderr}")
        if self.path and args and args[0] in ("set", "set-option") and any(
                isinstance(a, str) and a.startswith("@agent_") and a not in PUBLISHED for a in args[1:]):
            self.publish()
        return r.stdout.strip()

    def publish(self):
        """The bar draws agent-status's published @agent_tint/@agent_glyph/
        @agent_busy (contract §5.3), so a raw @agent_* write is followed by
        one real `agent-status publish` on this private server, as the live
        STATE NOTICE would. No built binary: the test is skipped, loudly (a
        silent no-op would leave every status assertion to fail)."""
        import test_agent_tab_publish as tab_publish
        if not tab_publish.HAVE_AS:
            self.skipTest("a built agent-status is required to draw agent status (%s)" % tab_publish.AGENT_STATUS)
        tab_publish.publish(self.path, os.path.join(self.tmp, "agent-status"))

    def source(self):
        self.t("source-file", str(SPACES))

    def script_env(self):
        return dict(self.env, TMUX=f"{self.path},0,0")

    def script(self, *args, **kw):
        return subprocess.run(["bash", str(SCRIPT), *args], env=self.script_env(), capture_output=True,
                              text=True, timeout=20, **kw)

    def homes(self, session):
        return self.t("list-windows", "-t", session, "-F", "#{?#{@space_home},#{window_id},}").split()

    def dash_panes(self, session):
        """The dashboard panes of `session` (its home window's top pane)."""
        return self.t("list-panes", "-s", "-t", session, "-f", "#{@space_dash_pane}", "-F", "#{pane_id}").split()

    def wait_home(self, session):
        """Until `session` has its home (the sync runs in the background)."""
        self.wait(lambda: len(self.homes(session)), 1)
        return self.homes(session)[0]

    def attach(self, session="main"):
        pid, fd = pty.fork()
        if pid == 0:
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
                os.execvpe(TMUX, [TMUX, "-L", self.sock, "-f", "/dev/null", "attach", "-t", session], self.env)
            finally:
                os._exit(127)
        self.child, self.fd = pid, fd
        self.drawn_at = time.monotonic()      # when the client last drew anything

        def drain():
            while True:
                try:
                    if not os.read(fd, 65536):
                        return
                    self.drawn_at = time.monotonic()
                except OSError:
                    return
        threading.Thread(target=drain, daemon=True).start()
        for _ in range(100):
            c = self.t("list-clients", "-F", "#{client_name}")
            if c:
                self.client = c.splitlines()[0]
                return
            time.sleep(0.05)
        self.fail("test client never attached")

    def reap(self):
        if self.child:
            try:
                os.kill(self.child, signal.SIGTERM)
                os.waitpid(self.child, 0)
            except OSError:
                pass
            try:
                os.close(self.fd)
            except OSError:
                pass
        subprocess.run([TMUX, "-L", self.sock, "kill-server"], env=self.env, capture_output=True, timeout=10)
        if self.path:
            Path(self.path).unlink(missing_ok=True)

    def new_session(self, name, path=None):
        args = ["new-session", "-d", "-s", name]
        if path:
            args += ["-c", path]
        self.t(*args)

    def new_window(self, session, state="", path="#{session_path}"):
        args = ["new-window", "-d", "-t", f"{session}:", "-P", "-F", "#{window_id}", "-c", path]
        wid = self.t(*args)
        if state:
            self.t("set", "-w", "-t", wid, "@agent_state", state)
        return wid

    def wait(self, fn, want, timeout=4.0):
        deadline = time.time() + timeout
        got = fn()
        while got != want and time.time() < deadline:
            time.sleep(0.03)
            got = fn()
        self.assertEqual(got, want)

    def server_procs(self):
        """{pid: command line} of every process under THIS server.

        A machine-wide `pgrep -f "space.sh sync"` also sees the processes of
        every other test server running at the same time (pytest -n)."""
        server = self.t("display", "-p", "#{pid}")
        rows = subprocess.run(["ps", "-Ao", "pid=,ppid=,command="], capture_output=True, text=True).stdout
        kids, cmd = {}, {}
        for row in rows.splitlines():
            parts = row.split(None, 2)
            if len(parts) < 2:
                continue
            kids.setdefault(parts[1], []).append(parts[0])
            cmd[parts[0]] = parts[2] if len(parts) > 2 else ""
        todo, seen = [server], set()
        while todo:
            pid = todo.pop()
            for kid in kids.get(pid, ()):
                if kid not in seen:
                    seen.add(kid)
                    todo.append(kid)
        return {p: cmd[p] for p in seen}

    def syncs_running(self):
        """Whether any `space.sh sync` this server set off (every one comes
        from its `run-shell -b`) is still alive."""
        return any(f"{SCRIPT} sync" in c for c in self.server_procs().values())

    def fzf_running(self):
        return any(c.split(None, 1)[0].endswith("fzf") for c in self.server_procs().values() if c)

    def fzf_up(self):
        """Until a popup's fzf runs under this server, plus a moment for it
        to take the terminal: a fixed sleep is too short under load."""
        self.wait(self.fzf_running, True, timeout=10)
        time.sleep(0.3)
        self.drawn_quiet()

    def drawn_quiet(self, quiet=0.4, timeout=6.0):
        """Until the client has drawn nothing for QUIET seconds: fzf done
        filtering what was typed (and its preview), so an Enter picks what
        the query matches, not what the list showed before. Under load
        (pytest -n) a fixed sleep after typing is not enough."""
        deadline = time.monotonic() + timeout
        while time.monotonic() - self.drawn_at < quiet and time.monotonic() < deadline:
            time.sleep(0.05)

    def key(self, *keys):
        """The keys on the test client, as if typed. tmux 3.8's `send-keys
        -K` waits for the command the key is bound to (one that opens a
        popup: until the popup closes), where 3.7's returned at once; one
        still out after a moment is in its binding, left running and reaped
        at teardown."""
        p = subprocess.Popen([TMUX, "-L", self.sock, "-f", "/dev/null", "send-keys", "-K", "-c", self.client, *keys],
                             env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        try:
            _, err = p.communicate(timeout=0.5)
        except subprocess.TimeoutExpired:
            if not hasattr(self, "held_keys"):
                self.held_keys = []
                self.addCleanup(self.release_keys)
            self.held_keys.append(p)
            return
        if p.returncode:
            raise AssertionError(f"tmux send-keys {keys}: {err}")

    def release_keys(self):
        for p in getattr(self, "held_keys", ()):
            if p.poll() is None:
                p.kill()
            p.wait()

    def on(self, fmt="#{session_name}:#{window_id}"):
        # list-clients expands each row in THAT client's session/window.
        # (`display -c CLIENT -p` does not: -c only picks where to display, and
        # the format target is tmux's "current" session, often the newest.)
        rows = self.t("list-clients", "-F", "#{client_name}\t" + fmt).splitlines()
        return next(r.split("\t", 1)[1] for r in rows if r.startswith(self.client + "\t"))

    def snapshot(self):
        return (self.t("list-keys"), self.t("list-keys", "-N", "-a"), self.t("show", "-g", "status"),
                self.t("show", "-g", "status-format"))


@unittest.skipUnless(TMUX, "tmux not installed")
class FlagOff(Server):
    flag = "off"

    def test_off_and_on_off_round_trip_leave_todays_keys_and_status(self):
        # A fresh server plus tmux.conf's own bindings is "today", plus the one
        # deliberate change: prefix M-1..9 select window N (WezTerm's CMD+N);
        # and ⌘⇧B (SIDEBAR_KEYS), which is not a spaces key at all.
        today_conf = os.path.join(self.tmp, "today.conf")
        Path(today_conf).write_text("\n".join(TODAY_BINDS + PICKER_BINDS) + "\n")
        base_conf = os.path.join(self.tmp, "base.conf")
        Path(base_conf).write_text("\n".join(TODAY_BINDS + PICKER_BINDS + OFF_META + SIDEBAR_KEYS) + "\n")
        self.t("source-file", today_conf)
        # setUp already sourced spaces.conf with @spaces off, before TODAY_BINDS;
        # re-source to be in tmux.conf's order (binds, then spaces.conf).
        self.source()
        off = self.snapshot()
        other = "spaces-test-" + uuid.uuid4().hex[:12]
        try:
            ref = subprocess.run([TMUX, "-L", other, "-f", "/dev/null", "new-session", "-d", "-x", "80", "-y", "20"],
                                 env=self.env, capture_output=True, text=True, timeout=10)
            self.assertEqual(ref.returncode, 0, ref.stderr)
            run = lambda *a: subprocess.run([TMUX, "-L", other, *a], env=self.env, capture_output=True,
                                            text=True, timeout=10).stdout.strip()
            run("source-file", base_conf)
            baseline = (run("list-keys"), run("list-keys", "-N", "-a"), run("show", "-g", "status"),
                        run("show", "-g", "status-format"))
            sp = run("display", "-p", "#{socket_path}")
        finally:
            subprocess.run([TMUX, "-L", other, "kill-server"], env=self.env, capture_output=True, timeout=10)
        if sp:
            Path(sp).unlink(missing_ok=True)
        self.assertEqual(off, baseline)

        self.t("set", "-g", "@spaces", "on")
        self.source()
        on = self.snapshot()
        self.assertNotEqual(on[0], baseline[0])
        self.assertEqual(self.t("show", "-gv", "status"), "on")                # ONE status line
        self.assertEqual(len(self.t("show", "-g", "status-format").splitlines()),
                         len(baseline[3].splitlines()))                        # no stray line 1 override
        self.assertNotIn("status-format[1] \"#[align=left]#{?#{@space_hidden}", self.t("show", "-g", "status-format"))
        self.assertEqual(self.t("list-keys", "-T", "prefix", "a", check=False), "")    # picker gone
        self.assertEqual(self.t("list-keys", "-T", "prefix", "C-a", check=False), "")
        bound = lambda table, key="M-1": next(l for l in self.t("list-keys", "-T", table).splitlines()
                                              if re.match(rf"bind-key +-T {table} +{key} ", l))
        self.assertEqual(self.t("list-keys", "-T", "prefix", "M-1", check=False), "")  # no agent N
        self.assertIn("@space_home", bound("root", "User18"))                          # CMD+1: space 1's home
        self.assertIn("send-keys C-1", bound("root", "User0"))                         # CTRL+1: the pane's
        self.assertEqual(self.t("list-keys", "-T", "root", "M-1", check=False), "")   # Option-1: the pane's
        self.assertIn("send-keys M-1", bound("root", "User9"))                         # OPT+1 too
        self.assertIn("@space_pin_n 1", bound("jump", "1"))                            # ⌥W 1: pin 1
        self.assertIn("pin toggle", self.t("show", "-gv", "@space_pin"))               # prefix t: pin this tab
        self.assertIn("@space_home", bound("prefix", "1"))                             # prefix 1 (⌘1's twin)
        self.assertIn(" pick-tab shell ", bound("prefix", "C-t"))   # CMD+SHIFT+T: which space?
        self.assertIn(" pick-tab agent ", bound("prefix", "K"))     # CMD+SHIFT+R

        self.t("set", "-g", "@spaces", "off")
        self.t("source-file", today_conf)   # prefix r re-runs tmux.conf, then spaces.conf
        self.source()
        self.assertEqual(self.snapshot(), baseline)

    def test_session_module_only_while_spaces_are_off(self):
        # tmux.conf's module list for catppuccin's status-right: the space tab
        # names the session while spaces are on, so its module goes.
        f = os.path.join(self.tmp, "modules.conf")
        Path(f).write_text(conf_line("set -gF @catppuccin_status_modules_right ") + "\n")
        mods = lambda: self.t("show", "-gv", "@catppuccin_status_modules_right").split()
        self.t("source-file", f)
        # codex_cli (the Codex CLI's own usage) sits with the other codex
        # modules, in both: only `session` comes and goes.
        self.assertEqual(mods(), ["directory", "codex_session", "codex_weekly", "codex_scoped", "codex_cli", "session"])
        self.t("set", "-g", "@spaces", "on")
        self.t("source-file", f)
        self.assertEqual(mods(), ["directory", "codex_session", "codex_weekly", "codex_scoped", "codex_cli"])

    def test_wezterm_chords_do_the_old_thing_when_off(self):
        # Written into the client's terminal, as WezTerm sends them.
        w1 = self.t("display", "-t", "main:1", "-p", "#{window_id}")
        w2 = self.t("new-window", "-d", "-t", "main:", "-P", "-F", "#{window_id}")
        w3 = self.t("new-window", "-d", "-t", "main:", "-P", "-F", "#{window_id}", "cat -v")
        self.attach()
        os.write(self.fd, CHORD[("CMD", 2)].encode())             # CMD+2: window 2
        self.wait(lambda: self.on("#{window_id}"), w2)
        os.write(self.fd, CHORD[("CTRL", 3)].encode())            # CTRL+3: window 3
        self.wait(lambda: self.on("#{window_id}"), w3)
        os.write(self.fd, CHORD[("ALT", 1)].encode())             # OPT+1: M-1 to the pane
        self.wait(lambda: "^[1" in self.t("capture-pane", "-p", "-t", w3), True)
        self.assertEqual(self.on("#{window_id}"), w3)
        os.write(self.fd, CHORD[("CTRL", 1)].encode())
        self.wait(lambda: self.on("#{window_id}"), w1)

    def test_hidden_marker_is_set_even_when_off(self):
        self.new_session("agents", "/")
        self.wait(lambda: self.t("show", "-t", "agents", "-v", "@space_hidden"), "1")

    def test_off_never_runs_the_sidebar_repair(self):
        log = os.path.join(self.tmp, "agent-ui.log")
        f = os.path.join(self.tmp, "agent-ui")
        Path(f).write_text(f'#!/bin/sh\necho "$*" >> {log}\n')
        os.chmod(f, 0o755)
        self.t("set", "-g", "@space_agent_ui", f)
        self.source()
        self.assertNotIn("run-shell", self.t("show-hooks", "-g", "client-attached[21]", check=False))
        self.assertFalse(os.path.exists(log))

    def test_off_has_no_jump_key_and_keeps_the_status_line(self):
        self.assertEqual(self.t("list-keys", "-T", "root", "M-f", check=False), "")
        self.assertNotIn("jump", self.t("list-keys", "-T", "root", "M-w", check=False))
        self.assertEqual(self.t("list-keys", "-T", "jump", check=False), "")
        self.t("set", "-g", "@sidebar_open", "1")
        self.source()
        self.assertEqual(self.t("show", "-gv", "status"), "on")

    def test_no_home_windows_or_registry_when_off(self):
        self.new_session("proj", "/usr")
        self.wait(lambda: self.t("show", "-t", "proj", "-qv", "@space_index"), "2")
        r = self.script("sync", "load")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.t("list-windows", "-a", "-F", "#{@space_home}").split(), [])
        self.assertFalse(os.path.exists(self.registry))


@unittest.skipUnless(TMUX, "tmux not installed")
class Spaces(Server):
    def setUp(self):
        super().setUp()
        self.proj = os.path.join(self.tmp, "my.proj")
        os.mkdir(self.proj)
        self.proj = os.path.realpath(self.proj)
        self.new_session("agents", "/")
        self.new_session("proj", self.proj)
        self.new_session("scratch", self.proj)
        self.new_session("zed", "/usr")
        # A session's first shell became its home (shell 1): wait for that
        # before adding windows, or the sync would insert a new one instead.
        for s in ("proj", "zed"):
            self.wait_home(s)
        # main: 1 home shell, 2 agent(running), 3 shell, 4 agent(needs-input), 5 agent(idle)
        self.M1 = self.t("display", "-t", "main:1", "-p", "#{window_id}")
        self.assertEqual(self.homes("main"), [self.M1])
        self.M2 = self.new_window("main", "running")
        self.M3 = self.new_window("main")
        self.M4 = self.new_window("main", "needs-input")
        self.M5 = self.new_window("main", "idle")
        self.P1 = self.t("display", "-t", "proj:", "-p", "#{window_id}")
        self.P2 = self.new_window("proj", "done")
        for _ in range(3):
            self.new_window("agents")
        self.wait(self.indexes, "main=1 proj=2 zed=3")
        self.attach()
        self.t("select-window", "-t", "main:1")

    def indexes(self):
        rows = self.t("list-sessions", "-F", "#{session_name}=#{@space_index}#{?#{@space_hidden},H,}")
        return " ".join(sorted(r for r in rows.split() if not r.endswith("H")))

    def registered(self):
        try:
            return [l.split("\t") for l in Path(self.registry).read_text().splitlines()]
        except FileNotFoundError:
            return []

    # -- hidden + numbering ----------------------------------------------
    def test_hidden_sessions_marked_and_unnumbered(self):
        for s in ("agents", "scratch"):
            self.assertEqual(self.t("show", "-t", s, "-v", "@space_hidden"), "1")
            self.assertEqual(self.t("show", "-t", s, "-qv", "@space_index"), "")
        for s in ("main", "proj", "zed"):
            self.assertEqual(self.t("show", "-t", s, "-qv", "@space_hidden"), "")

    def test_close_and_rename_renumber(self):
        self.t("kill-session", "-t", "proj")
        self.wait(self.indexes, "main=1 zed=2")
        self.t("rename-session", "-t", "zed", "stash")   # renamed INTO the hidden list
        self.wait(self.indexes, "main=1")
        self.t("rename-session", "-t", "stash", "zz")
        self.wait(self.indexes, "main=1 zz=2")

    def test_main_is_first_even_when_created_later(self):
        self.t("rename-session", "-t", "main", "old")
        self.new_session("main")
        self.wait(self.indexes, "main=1 old=2 proj=3 zed=4")

    # -- home -----------------------------------------------------------------
    def test_every_space_has_one_home_shell_at_its_lowest_window(self):
        for s in ("main", "proj", "zed"):
            rows = self.t("list-windows", "-t", s, "-F", "#{@space_home}|#{window_name}").splitlines()
            self.assertEqual(rows[0], "1|home", s)
            self.assertEqual([r for r in rows if r.startswith("1|")], [rows[0]], s)
            # remain-on-exit is the home PANE's, not the window's; above it,
            # the dashboard pane.
            self.wait(lambda: self.t("list-panes", "-t", f"{s}:^", "-F", "#{@space_home_pane}|#{@space_dash_pane}|#{remain-on-exit}").split(),
                      ["|1|on", "1||on"])
            self.assertEqual(self.t("show", "-wqv", "-t", f"{s}:^", "remain-on-exit"), "")
        for s in ("agents", "scratch"):
            self.assertEqual(self.homes(s), [], s)

    def test_closing_the_last_tab_keeps_the_space_and_lands_on_home(self):
        self.t("switch-client", "-c", self.client, "-t", "zed")
        home = self.homes("zed")[0]
        w = self.new_window("zed")
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}"), w)
        self.t("kill-window", "-t", w)
        self.wait(lambda: self.on(), f"zed:{home}")
        time.sleep(0.3)
        self.assertIn("zed", self.t("list-sessions", "-F", "#{session_name}").split())

    def test_home_shell_exit_respawns_in_place(self):
        self.t("send-keys", "-t", self.M1, "exit", "Enter")
        self.wait(lambda: self.t("display", "-t", self.M1, "-p", "#{pane_dead}"), "0")
        time.sleep(0.5)
        self.wait(lambda: self.t("display", "-t", self.M1, "-p", "#{pane_dead}|#{@space_home}|#{window_index}"), "0|1|1")

    def test_x_and_cmd_shift_w_refuse_on_home(self):
        self.key("C-b", "x")
        time.sleep(0.2)
        self.key("y")
        self.key("C-b", "C-l")
        time.sleep(0.5)
        self.assertEqual(self.homes("main"), [self.M1])
        self.assertEqual(self.t("display", "-t", self.M1, "-p", "#{pane_dead}"), "0")

    def test_cmd_opt_t_on_home_only_adds_a_tab(self):
        # CMD+OPT+T (prefix R) replaces the tab, as tmux.conf's; on home it
        # only adds one (home stays), as C-k does. tmux.conf's kill-window
        # would kill home past closed-tabs.sh.
        wins = lambda: self.t("list-windows", "-t", "main", "-F", "#{window_id}").split()
        before = wins()
        home_panes = self.t("list-panes", "-t", self.M1, "-F", "#{pane_id}")
        self.key("C-b", "R")
        self.wait(lambda: len(wins()), len(before) + 1)
        new = [w for w in wins() if w not in before]
        self.wait(self.on, f"main:{new[0]}")
        time.sleep(0.3)
        self.assertEqual(self.homes("main"), [self.M1])
        self.assertEqual(self.t("list-panes", "-t", self.M1, "-F", "#{pane_id}"), home_panes)
        # Any other tab: replaced in place, as with spaces off.
        self.t("select-window", "-t", self.M3)
        self.wait(self.on, f"main:{self.M3}")
        before = wins()
        self.key("C-b", "R")
        self.wait(lambda: self.M3 in wins(), False)
        self.assertEqual(len(wins()), len(before))
        self.assertEqual(self.homes("main"), [self.M1])

    def test_a_split_inside_home_is_an_ordinary_pane(self):
        home_pane = self.t("display", "-t", self.M1, "-p", "#{pane_id}")
        split = self.t("split-window", "-d", "-t", self.M1, "-P", "-F", "#{pane_id}")
        self.assertEqual(self.t("display", "-t", split, "-p", "#{@space_home_pane}|#{remain-on-exit}"), "|off")
        # Its shell exiting closes it (no remain-on-exit, no respawn); the
        # home pane stays, untouched.
        self.t("send-keys", "-t", split, "exit", "Enter")
        shells = lambda f: self.t("list-panes", "-t", self.M1, "-f", "#{!:#{@space_dash_pane}}", "-F", f)
        self.wait(lambda: shells("#{pane_id}"), home_pane)
        time.sleep(0.5)
        self.assertEqual(shells("#{pane_id}|#{pane_dead}"), f"{home_pane}|0")

    def test_x_and_cmd_shift_w_refuse_only_on_the_home_pane(self):
        keys = self.t("list-keys", "-T", "prefix").splitlines()
        for k in ("x", "C-l"):
            line = next(l for l in keys if re.match(rf"bind-key +-T prefix +{k} ", l))
            # Behind the master tab's own guard (docs/master.md), the home pane's is the first.
            self.assertRegex(line, r'prefix +\S+ +if-shell -F "#\{@agent_master\}" \{ [^{}]*(?:#\{[^{}]*\}[^{}]*)* \} '
                                   r'\{ if-shell -F "#\{\|\|:#\{@space_home_pane\},#\{@space_dash_pane\}\}"')

    def test_home_moves_back_in_front_when_a_window_lands_before_it(self):
        w = self.t("new-window", "-d", "-b", "-t", self.M1, "-P", "-F", "#{window_id}")   # as closed-tabs reopens
        self.wait(lambda: self.t("display", "-t", "main:^", "-p", "#{window_id}"), self.M1)
        self.assertEqual(self.t("display", "-t", w, "-p", "#{window_index}"), "2")
        self.t("select-window", "-t", w)
        self.wait(self.on, f"main:{w}")
        self.key("C-b", "1"); self.wait(self.on, f"main:{self.M1}")                  # ⌘1 = home

    def test_window_hooks_sync_only_for_a_space_whatever_the_client_is_on(self):
        log = os.path.join(self.tmp, "calls.log")
        wrap = os.path.join(self.tmp, "wrap.sh")
        Path(wrap).write_text(f'echo "$*" >> {log}\nexec bash {SCRIPT} "$@"\n')
        self.t("set", "-g", "@space_sh", f"bash {wrap}")
        self.t("switch-client", "-c", self.client, "-t", "agents")    # the client is in a hidden session
        self.wait(lambda: self.on("#{session_name}"), "agents")
        a = self.t("list-windows", "-t", "agents", "-F", "#{window_id}").split()[-1]
        self.t("kill-window", "-t", a)                                # agents churn: no sync
        time.sleep(0.6)
        self.assertFalse(os.path.exists(log) and "sync" in Path(log).read_text())
        self.t("kill-window", "-t", self.P1)                          # a space's home: repaired
        self.wait(lambda: len(self.homes("proj")), 1)
        self.assertIn("sync", Path(log).read_text())

    def test_killed_home_comes_back_at_the_space_folder(self):
        self.t("kill-window", "-t", self.P1)
        self.wait(lambda: len(self.homes("proj")), 1)
        new = self.homes("proj")[0]
        self.assertNotEqual(new, self.P1)
        self.wait(lambda: self.t("display", "-t", new, "-p", "#{window_index}|#{pane_current_path}"), f"1|{self.proj}")

    # -- close a space --------------------------------------------------------
    def test_close_prompt_counts_agents_and_shells(self):
        self.assertEqual(self.t("display", "-t", "main:", "-p", "#{E:@space_close_prompt}"),
                         "close space main: 3 agents, 2 shells?")
        self.assertEqual(self.t("display", "-t", "proj:", "-p", "#{E:@space_close_prompt}"),
                         "close space proj: 1 agent, 1 shell?")

    def test_close_key_closes_through_the_closer_and_unregisters(self):
        log = os.path.join(self.tmp, "closed.log")
        rec = os.path.join(self.tmp, "rec.sh")
        Path(rec).write_text(f'echo "$1" >> {log}\ntmux kill-pane -t "$1"\n')
        self.t("set", "-g", "@space_closer", f"bash {rec}")
        self.wait(lambda: len(self.dash_panes("proj")), 1)
        panes = sorted(self.t("list-panes", "-s", "-t", "proj", "-f", "#{!:#{@space_dash_pane}}", "-F", "#{pane_id}").split())   # no dashboard
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "proj", "zed"])
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.wait(lambda: self.on("#{session_name}"), "proj")
        names = lambda: self.t("list-sessions", "-F", "#{session_name}").split()
        for _ in range(5):
            self.key("C-b", "Q")
            time.sleep(0.3)
            self.key("y")
            time.sleep(0.5)
            if "proj" not in names():
                break
        self.wait(lambda: "proj" in names(), False)
        self.assertEqual(self.on("#{session_name}"), "main")          # the client moved, not detached
        self.assertEqual(sorted(Path(log).read_text().split()), panes)
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "zed"])
        self.wait(self.indexes, "main=1 zed=2")

    def busy(self, session="proj"):
        return self.t("list-windows", "-t", session, "-F", "|#{@tab_busy}").replace("|", "").split("\n")

    def test_close_marks_every_tab_and_says_so_before_the_work(self):
        # The closer (a recorder) runs after the marks, inherits their owner,
        # and finds every tab of the space "closing".
        seen = os.path.join(self.tmp, "seen")
        rec = os.path.join(self.tmp, "rec.sh")
        Path(rec).write_text(f'echo "$TAB_BUSY_OWNED|$(tmux list-windows -t proj -F "#{{@tab_busy}}" | cut -d" " -f1 | tr "\\n" ,)" >> {seen}\n')
        self.t("set", "-g", "@space_closer", f"bash {rec}")
        n = len(self.busy())
        self.assertGreater(n, 1)
        r = self.script("close", self.sid("proj"), self.client)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertEqual(set(Path(seen).read_text().splitlines()), {"1|" + "closing," * n})
        self.assertEqual([x[2] for x in self.said()][-2:], ["space: closing proj…", "space: closed proj"])

    def test_a_close_refused_by_a_busy_registry_clears_the_marks_and_never_opens_view_mode(self):
        # A live lock (kept fresh: an old one is taken over).
        lock = self.registry + ".lock"
        def take():   # a background sync may hold it for a moment
            try:
                os.mkdir(lock)
                return True
            except FileExistsError:
                return False
        self.wait(take, True)
        stop = threading.Event()

        def keep():
            while not stop.wait(1):
                os.utime(lock)
        threading.Thread(target=keep, daemon=True).start()
        self.addCleanup(stop.set)
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.wait(lambda: self.on("#{session_name}"), "proj")
        self.key("C-b", "Q")
        time.sleep(0.3)
        self.key("y")
        self.wait(lambda: {b.split(" ")[0] for b in self.busy()}, {"closing"})
        self.wait(lambda: (self.said() or [[""] * 3])[-1][2], "space: registry busy, try again", timeout=25)
        self.wait(lambda: set(self.busy()), {""})
        time.sleep(0.3)
        self.assertEqual(self.t("list-panes", "-a", "-f", "#{pane_in_mode}", "-F", "#{pane_id}"), "")
        self.assertIn("proj", self.t("list-sessions", "-F", "#{session_name}").split())

    def test_close_refuses_main_and_hidden(self):
        sid = self.t("display", "-t", "main", "-p", "#{session_id}")
        self.assertNotEqual(self.script("close", sid, self.client).returncode, 0)
        sid = self.t("display", "-t", "scratch", "-p", "#{session_id}")
        self.assertNotEqual(self.script("close", sid, self.client).returncode, 0)
        self.key("C-b", "Q")
        time.sleep(0.3)
        self.key("y")
        time.sleep(0.3)
        self.assertEqual(set(self.t("list-sessions", "-F", "#{session_name}").split()),
                         {"main", "agents", "proj", "scratch", "zed"})

    # -- registry -------------------------------------------------------------
    def test_registry_recreates_missing_spaces_with_folder_and_order(self):
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "proj", "zed"])
        gone = os.path.realpath(os.path.join(self.tmp, "gone"))
        os.mkdir(gone)
        Path(self.registry).write_text(
            f"main\t{self.env['HOME']}\ngone\t{gone}\nzed\t{self.home_dir}\nproj\t{self.proj}\n")
        r = self.script("sync", "load")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.t("list-windows", "-t", "gone", "-F", "#{@space_home}|#{window_name}", check=False), "1|home")
        self.assertEqual(self.t("display", "-t", "gone", "-p", "#{session_path}"), gone)
        self.assertEqual(self.t("display", "-t", "zed", "-p", "#{session_path}"), self.home_dir)  # registry's folder
        self.wait(self.indexes, "gone=2 main=1 proj=4 zed=3")
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.wait(lambda: re.findall(CHIP_RE, self.status()[1]), [("4", "proj")])

    def test_renamed_space_keeps_its_place_in_the_registry(self):
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "proj", "zed"])
        self.t("rename-session", "-t", "proj", "pro2")
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "pro2", "zed"])
        self.assertEqual(self.registered()[1][2], "#cba6f7")                  # and its colour
        self.assertEqual(self.t("show", "-t", "pro2", "-qv", "@space_color"), "#cba6f7")

    # -- colours --------------------------------------------------------------
    def colors(self):
        rows = self.t("list-sessions", "-F", "#{session_name}=#{@space_color}")
        return dict(r.split("=", 1) for r in rows.split())

    def test_each_space_gets_a_stable_colour_kept_in_the_registry(self):
        # main is lavender; the others the least-used palette colour, in order.
        self.wait(self.registered, [["main", self.env["HOME"], "#b4befe"], ["proj", self.proj, "#cba6f7"],
                                    ["zed", "/usr", "#94e2d5"]])
        self.wait(self.colors, {"main": "#b4befe", "proj": "#cba6f7", "zed": "#94e2d5",
                                "agents": "", "scratch": ""})   # hidden: none
        self.new_session("n4", "/usr")
        self.wait(lambda: self.colors().get("n4"), "#f5c2e7")
        # A freed colour is the next one handed out.
        self.assertEqual(self.script("close", self.sid("proj"), self.client).returncode, 0)
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "zed", "n4"])
        self.new_session("n5", "/usr")
        self.wait(lambda: self.colors().get("n5"), "#cba6f7")
        self.assertEqual(self.colors()["zed"], "#94e2d5")                    # nobody else moved

    def test_colours_survive_a_restart_and_old_lines_get_one(self):
        self.wait(lambda: [r[0] for r in self.registered()], ["main", "proj", "zed"])
        gone = os.path.realpath(os.path.join(self.tmp, "gone"))
        os.mkdir(gone)
        # gone: a colour from the registry (a restart); zed: a line from before
        # the colour column; main: a wrong colour (main's is fixed).
        Path(self.registry).write_text(
            f"main\t{self.env['HOME']}\t#f5e0dc\nproj\t{self.proj}\t#cba6f7\ngone\t{gone}\t#74c7ec\nzed\t/usr\n")
        self.assertEqual(self.script("sync", "load").returncode, 0)
        self.wait(lambda: self.colors().get("gone"), "#74c7ec")
        self.wait(lambda: [r[2] for r in self.registered()], ["#b4befe", "#cba6f7", "#74c7ec", "#94e2d5"])
        self.wait(self.colors, {"main": "#b4befe", "proj": "#cba6f7", "gone": "#74c7ec", "zed": "#94e2d5",
                                "agents": "", "scratch": ""})

    # -- the home dashboard ---------------------------------------------------
    def dash(self, session):
        self.wait(lambda: len(self.dash_panes(session)), 1)
        return self.dash_panes(session)[0]

    def dash_text(self, pane):
        return self.t("capture-pane", "-p", "-t", pane)

    def test_home_is_a_dashboard_above_the_home_shell(self):
        for s in ("main", "proj", "zed"):
            d = self.dash(s)
            home = self.homes(s)[0]
            self.wait(lambda: self.t("display", "-t", d, "-p", "#{pane_height}"), "9")
            rows = self.t("list-panes", "-t", home, "-F",
                          "#{pane_id}|#{@space_dash_pane}|#{@space_home_pane}|#{pane_active}|#{pane_top}|#{pane_height}|#{pane_title}").splitlines()
            self.assertEqual(len(rows), 2, s)
            self.assertEqual(rows[0].split("|")[:7], [d, "1", "", "0", "0", "9", "space-dash"], s)  # top, 9 rows
            # (kept at 9 when the window is resized: the dashboard resizes itself)
            self.assertEqual(rows[1].split("|")[1:4], ["", "1", "1"], s)    # the shell: focused
            self.assertIn("space-dash", self.t("display", "-t", d, "-p", "#{pane_start_command}"))
            self.assertEqual(self.t("show", "-p", "-t", d, "-v", "remain-on-exit"), "on")
        # Not a shell, not a tab: shells and the close prompt count windows.
        self.assertEqual(self.t("display", "-t", "main:", "-p", "#{E:@space_close_prompt}"),
                         "close space main: 3 agents, 2 shells?")
        self.assertEqual(self.shell_tabs(), ["·"])                      # M3 (home has no tab)
        # Its content: the name (large), key, folder, git, agents, counts, hint.
        d = self.dash("main")
        self.t("set", "-w", "-t", self.M4, "@agent_summary", "tmux/fix the bar")
        self.t("set", "-w", "-t", self.M4, "@agent_key", "q")
        self.new_session("stash", "/")
        self.t("move-window", "-s", self.M3, "-t", "stash:")          # parked from main
        self.t("set", "-w", "-t", self.M3, "@stash_origin", "main")
        self.t("respawn-pane", "-k", "-t", d, f"bash {DASH}")          # a fresh draw (no notice needed)
        self.wait(lambda: "◉ q  tmux/fix the bar" in self.dash_text(d), True, timeout=6)
        text = self.dash_text(d)
        self.assertIn("█▄█", text)                                      # "main", large: half blocks
        self.assertIn("⌘1  ~", text)
        self.assertIn("3 agents · 1 shell · 1 parked", text)
        self.assertIn("◐  ", text)                                     # running (no letter yet)
        self.assertIn("○  ", text)                                     # idle
        self.assertNotRegex(text, r"[◐○◉✓✕] ⌘")                          # agents have no number
        # The status is agent-status's @agent_show: a pause flag on an idle
        # agent publishes paused (no fold of its own here) ...
        self.t("set", "-w", "-t", self.M5, "@agent_paused", str(int(time.time())))
        self.t("respawn-pane", "-k", "-t", d, f"bash {DASH}")
        self.wait(lambda: "⏸  " in self.dash_text(d), True, timeout=6)
        self.assertNotIn("○  ", self.dash_text(d))
        # ... and while the publisher is down, no status at all (no stale
        # guess), the agents still listed.
        self.t("set", "-g", "@agent_status_down", "1")
        self.t("respawn-pane", "-k", "-t", d, f"bash {DASH}")
        self.wait(lambda: re.search(r"[◐○◉✓✕⏸]", self.dash_text(d)) is None
                  and "q  tmux/fix the bar" in self.dash_text(d), True, timeout=6)
        self.assertIn("3 agents · 1 shell · 1 parked", self.dash_text(d))
        self.t("set", "-gu", "@agent_status_down")
        # The hints: two rows (3 agents leave one spare, and 140 columns fit
        # neither all of them on one row nor need any dropped from a row).
        self.assertIn("  ⌘1-9 space · ⌥W letter jump · ⌥W digit pin · ⌥W ⇧letter diff · ⌥` agent↔shell\n", text)
        self.assertIn("  ⌘T new shell · ⌘R new agent · ⌘⇧T/R in a space · ⌥N new space · prefix v select tabs"
                      " · prefix Q close space", text)
        self.assertNotIn("⌘N home", text)

    def test_dashboard_never_takes_the_focus(self):
        d = self.dash("main")
        shell = self.t("list-panes", "-t", self.M1, "-f", "#{@space_home_pane}", "-F", "#{pane_id}")
        self.t("select-pane", "-t", d)
        self.wait(lambda: self.t("display", "-t", self.M1, "-p", "#{pane_id}"), shell)
        self.key("C-b", "Up")                                           # select-pane -U from the shell
        time.sleep(0.3)
        self.assertEqual(self.t("display", "-t", self.M1, "-p", "#{pane_id}"), shell)
        # A split closing does not leave it focused either.
        split = self.t("split-window", "-t", shell, "-P", "-F", "#{pane_id}")
        self.t("kill-pane", "-t", split)
        self.wait(lambda: self.t("display", "-t", self.M1, "-p", "#{pane_id}"), shell)
        # x / C-l refuse it like the home shell.
        self.key("C-b", "x")
        time.sleep(0.2)
        self.key("y")
        time.sleep(0.4)
        self.assertEqual(self.dash_panes("main"), [d])

    def test_dashboard_respawns_and_sync_never_adds_a_second(self):
        d = self.dash("proj")
        self.t("respawn-pane", "-k", "-t", d, "exit 0")                 # its process ends
        self.wait(lambda: "space-dash" in self.t("display", "-t", d, "-p", "#{pane_start_command}"), True)
        self.wait(lambda: self.t("display", "-t", d, "-p", "#{pane_dead}"), "0")
        for _ in range(3):
            self.assertEqual(self.script("sync").returncode, 0)
        self.assertEqual(self.dash_panes("proj"), [d])
        self.assertEqual(len(self.t("list-panes", "-t", self.P1).splitlines()), 2)

    def test_dashboard_whose_pane_is_gone_exits(self):
        # Its pane (or server) gone without the SIGHUP reaching it: it must
        # not linger as an orphan.
        env = dict(self.script_env(), TMUX_PANE="%999")
        r = subprocess.run(["bash", str(DASH)], env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
        self.assertEqual(r.returncode, 0)

    def test_a_failing_command_never_puts_a_dashboard_in_an_agent_window(self):
        # A tmux command list stops at its first failing command (a pane that
        # vanished between sync's read and its write). A tmux stand-in makes
        # EVERY multi-command call fail that way, first thing.
        wrap = os.path.join(self.tmp, "tmux-failing")
        Path(wrap).write_text("#!/bin/sh\n"
                              'for a in "$@"; do [ "$a" = ";" ] && exec ' + TMUX + ' kill-pane -t %99999 \\; "$@"; done\n'
                              "exec " + TMUX + ' "$@"\n')
        os.chmod(wrap, 0o755)
        env = dict(self.script_env(), SPACE_TMUX_BIN=wrap)
        subprocess.run([wrap, "set", "-g", "@probe_a", "1", ";", "set", "-g", "@probe_b", "1"], env=env, capture_output=True)
        self.assertEqual(self.t("show", "-gqv", "@probe_b"), "")         # the stand-in does fail them
        # A space whose only window is an agent, its home gone: sync must
        # make a new home (lowest) and put the dashboard THERE.
        self.new_session("ag", "/usr")
        home = self.wait_home("ag")
        self.dash("ag")
        self.t("set", "-g", "@space_sh", "true")                         # no hook syncs meanwhile
        self.wait(self.syncs_running, False, timeout=10)                 # nor any still in flight
        A = self.new_window("ag", "running")
        self.t("kill-window", "-t", home)
        self.assertEqual(self.t("display", "-t", "ag:^", "-p", "#{window_id}"), A)   # the agent is lowest
        r = subprocess.run(["bash", str(SCRIPT), "sync"], env=env, capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.t("set", "-g", "@space_sh", f"bash {SCRIPT}")
        self.assertEqual(self.t("list-panes", "-t", A, "-F", "x#{@space_dash_pane}").split(), ["x"])   # one pane, no dashboard
        new = self.homes("ag")
        self.assertEqual(len(new), 1)
        self.assertEqual(self.t("display", "-t", "ag:^", "-p", "#{window_id}"), new[0])    # the home made anyway
        self.assertEqual(len(self.dash_panes("ag")), 1)
        # Wherever a dashboard is, it is in a home.
        self.assertEqual(set(self.t("list-panes", "-a", "-f", "#{@space_dash_pane}", "-F", "#{@space_home}").split()), {"1"})

    def test_sync_adds_the_dashboard_to_an_old_home_once(self):
        # A home from before the dashboard: one pane.
        d = self.dash("zed")
        self.t("kill-pane", "-t", d)
        home = self.homes("zed")[0]
        # (a sync still running from setUp's window hooks may already be adding
        # it back: that is fine, the point is that it never adds two)
        runs =[subprocess.Popen(["bash", str(SCRIPT), "sync"], env=self.script_env()) for _ in range(3)]
        for r in runs:
            r.wait(timeout=20)                                          # three at once: the lock
        self.wait(lambda: len(self.dash_panes("zed")), 1)
        self.assertEqual(len(self.t("list-panes", "-t", home).splitlines()), 2)
        self.assertEqual(self.t("list-panes", "-t", home, "-F", "#{pane_top}:#{@space_dash_pane}|#{@space_home_pane}").split(),
                         ["0:1|", "10:|1"])                             # dashboard on top, shell below
        self.assertEqual(self.t("display", "-t", home, "-p", "#{@space_home_pane}"), "1")   # focus on the shell

    def test_a_restored_home_window_gets_its_dashboard_back_not_a_second_shell(self):
        # What resurrect brings back: a window NAMED home, its old dashboard a
        # plain shell that kept only its title, the shell below; no options.
        self.new_session("rest", "/usr")
        self.wait_home("rest")
        home = self.homes("rest")[0]
        old = self.dash("rest")
        self.t("set", "-wu", "-t", home, "@space_home")
        self.t("set", "-pu", "-t", old, "@space_dash_pane")
        self.t("respawn-pane", "-k", "-t", old)                         # a shell now, title kept
        self.t("select-pane", "-t", old, "-T", "space-dash")
        shell = self.t("list-panes", "-t", home, "-f", "#{@space_home_pane}", "-F", "#{pane_id}")
        self.t("set", "-pu", "-t", shell, "@space_home_pane")
        self.assertEqual(self.script("sync").returncode, 0)
        self.wait(lambda: self.dash_panes("rest"), [old])
        self.assertIn("space-dash", self.t("display", "-t", old, "-p", "#{pane_start_command}"))
        self.assertEqual(self.t("list-panes", "-t", home, "-f", "#{@space_home_pane}", "-F", "#{pane_id}"), shell)
        self.assertEqual(len(self.t("list-panes", "-t", home).splitlines()), 2)

    # -- the sidebar's status line -------------------------------------------
    def test_reload_keeps_the_status_line_off_while_a_sidebar_is_open(self):
        f = os.path.join(self.tmp, "agent-ui-alive")                   # its repair finds them alive
        Path(f).write_text("#!/bin/sh\nexit 0\n")
        os.chmod(f, 0o755)
        self.t("set", "-g", "@space_agent_ui", f)
        self.t("set", "-g", "@sidebar_open", "2")
        self.source()
        self.assertEqual(self.t("show", "-gv", "status"), "off")
        self.t("set", "-g", "@sidebar_open", "0")
        self.source()
        self.assertEqual(self.t("show", "-gv", "status"), "on")
        self.t("set", "-g", "@sidebar_open", "1")
        self.t("set", "-g", "@spaces", "off")
        self.source()
        self.assertEqual(self.t("show", "-gv", "status"), "on")          # off: always on

    def fake_agent_ui(self):
        """A stand-in agent-ui: logs its arguments, and `sidebar --repair`
        does what the real one does with no sidebar alive (count 0, line on)."""
        log = os.path.join(self.tmp, "agent-ui.log")
        f = os.path.join(self.tmp, "agent-ui")
        Path(f).write_text(f'#!/bin/sh\necho "$*" >> {log}\n'
                           'tmux set -g @sidebar_open 0 \\; set -g status on\necho 0\n')
        os.chmod(f, 0o755)
        self.t("set", "-g", "@space_agent_ui", f)
        return lambda: Path(log).read_text().splitlines() if os.path.exists(log) else []

    def test_a_stale_sidebar_count_is_repaired_before_the_gate(self):
        calls = self.fake_agent_ui()
        self.t("set", "-g", "@sidebar_open", "2")      # sidebars that died by SIGKILL
        self.t("set", "-g", "status", "off")
        self.source()
        self.assertEqual(calls(), ["sidebar --repair"])
        self.assertEqual(self.t("show", "-gv", "@sidebar_open"), "0")
        self.assertEqual(self.t("show", "-gv", "status"), "on")

    def test_no_agent_ui_binary_means_no_sidebar(self):
        self.t("set", "-g", "@space_agent_ui", os.path.join(self.tmp, "missing"))
        self.t("set", "-g", "@sidebar_open", "2")
        self.source()
        self.assertEqual(self.t("show", "-gqv", "@sidebar_open"), "")
        self.assertEqual(self.t("show", "-gv", "status"), "on")

    def test_a_client_attaching_repairs_the_sidebar_count(self):
        calls = self.fake_agent_ui()
        self.source()
        self.assertEqual(calls(), ["sidebar --repair"])                   # the load
        self.t("set", "-g", "@sidebar_open", "1")
        os.kill(self.child, signal.SIGTERM)
        os.waitpid(self.child, 0)
        self.child = None
        self.attach()
        self.wait(calls, ["sidebar --repair"] * 2)                        # client-attached[21]
        self.wait(lambda: self.t("show", "-gv", "@sidebar_open"), "0")

    # -- prefix t: pin this tab in the sidebar ------------------------------------
    def test_prefix_t_pins_the_current_tab_through_agent_ui(self):
        calls = self.fake_agent_ui()
        self.source()                                                     # (its load's repair)
        wid = self.new_window("main", "idle")
        self.t("select-window", "-t", wid)
        self.wait(self.on, f"main:{wid}")
        before = len(calls())
        self.key("C-b", "t")
        self.wait(lambda: calls()[before:], [f"pin toggle --window {wid} --client {self.client}"])
        self.assertNotIn("clock-mode", self.t("list-keys", "-T", "prefix", "t"))
        # No binary: refused aloud (notify.sh), never tmux's clock. (The
        # stand-in's `echo 0` left run-shell's view mode up: dismissed.)
        if self.on("m=#{pane_mode}") != "m=":
            self.t("send-keys", "-t", wid, "-X", "cancel")
        self.t("set", "-g", "@space_agent_ui", os.path.join(self.tmp, "missing"))
        self.key("C-b", "t")
        time.sleep(0.2)
        self.assertNotEqual(self.on("m=#{pane_mode}"), "m=clock-mode")

    # -- Option-W: jump to an agent by its letter -------------------------------
    def table(self):
        return self.on("#{client_key_table}")

    def test_option_w_jumps_to_the_agent_with_that_letter_in_any_space(self):
        self.t("set", "-w", "-t", self.P2, "@agent_key", "p")
        self.t("set", "-w", "-t", self.M5, "@agent_key", "m")
        hid = self.t("list-windows", "-t", "agents", "-F", "#{window_id}").split()[0]
        self.t("set", "-w", "-t", hid, "@agent_key", "h")               # in a hidden session: never
        self.assertEqual(self.t("list-keys", "-T", "root", "M-f", check=False), "")  # back to the pane
        self.key("M-w")
        self.wait(self.table, "jump")
        self.key("p")
        self.wait(self.on, f"proj:{self.P2}")                            # across spaces
        self.assertEqual(self.table(), "root")
        self.key("M-w", "m")
        self.wait(self.on, f"main:{self.M5}")
        here = self.on()
        for k in ("h", "z"):                                             # hidden, unknown: stays
            self.key("M-w", k)
            time.sleep(0.3)
            self.assertEqual(self.on(), here)
            self.assertEqual(self.table(), "root")

    def said(self):
        """notify.sh's log as [kind, client, text] rows."""
        log = os.path.join(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        return [l.split("\t")[1:] for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []

    def test_option_w_jumps_to_a_lettered_shell_never_to_a_home(self):
        # Non-home shells draw letters from the agents' pool (@agent_key).
        Z2 = self.new_window("zed")
        self.t("set", "-w", "-t", self.M3, "@agent_key", "k")
        self.t("set", "-w", "-t", Z2, "@agent_key", "s")
        self.t("set", "-w", "-t", self.M1, "@agent_key", "j")            # stale key on a home
        self.t("set", "-w", "-t", self.P1, "@agent_key", "x")
        self.key("M-w", "s")
        self.wait(self.on, f"zed:{Z2}")                                  # a shell in another space
        self.key("M-w", "k")
        self.wait(self.on, f"main:{self.M3}")
        for k in ("j", "x"):                                             # homes: never a target
            self.key("M-w", k)
            time.sleep(0.3)
            self.assertEqual(self.on(), f"main:{self.M3}")
            self.assertEqual(self.table(), "root")
        self.wait(lambda: ["warn", self.client, "jump: nothing on x"] in self.said(), True)
        self.assertIn(["warn", self.client, "jump: nothing on j"], self.said())
        # A home and a shell share a letter: the shell wins, wherever it is.
        self.t("set", "-w", "-t", Z2, "@agent_key", "j")
        self.key("M-w", "j")
        self.wait(self.on, f"zed:{Z2}")

    def test_option_w_capital_shows_that_agents_diff_and_stays(self):
        # ⌥W ⇧P: `agent-ui diff <P's window> --client <tty>` (the stand-in
        # logs it); the client stays put. A shell's letter, a hidden
        # session's, or nobody's: "diff: no agent on x", agent-ui never runs.
        calls = self.fake_agent_ui()
        self.source()                                                    # (its load's repair)
        before = len(calls())
        self.t("set", "-w", "-t", self.P2, "@agent_key", "p")            # an agent, another space
        self.t("set", "-w", "-t", self.M3, "@agent_key", "k")            # a shell
        hid = self.t("list-windows", "-t", "agents", "-F", "#{window_id}").split()[0]
        self.t("set", "-w", "-t", hid, "@agent_key", "h")
        self.t("set", "-w", "-t", hid, "@agent_state", "idle")           # an agent, but hidden
        here = self.on()
        self.key("M-w", "P")
        self.wait(lambda: calls()[before:], [f"diff {self.P2} --client {self.client}"])
        self.assertEqual(self.on(), here)
        self.assertEqual(self.table(), "root")
        for k in ("K", "H", "Z"):
            self.key("M-w", k)
            self.wait(self.table, "root")
        for k in ("k", "h", "z"):
            self.wait(lambda: ["warn", self.client, f"diff: no agent on {k}"] in self.said(), True)
        self.assertEqual(calls()[before:], [f"diff {self.P2} --client {self.client}"])
        self.assertEqual(self.on(), here)
        # No binary: said, not run.
        self.t("set", "-g", "@space_agent_ui", os.path.join(self.tmp, "missing"))
        self.key("M-w", "P")
        self.wait(lambda: ["warn", self.client, "diff: agent-ui is not installed"] in self.said(), True)

    def test_option_w_escape_or_another_key_cancels_and_is_swallowed(self):
        w = self.new_window("main", path=self.env["HOME"])
        self.t("respawn-pane", "-k", "-t", w, "cat -v")
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}"), w)
        self.t("set", "-w", "-t", self.M5, "@agent_key", "m")
        self.key("M-w")
        self.wait(self.table, "jump")
        self.key("Escape")
        self.wait(self.table, "root")
        self.key("M-w", "5")                                             # not a letter: cancels
        self.wait(self.table, "root")
        self.key("M-w", "M")                                             # uppercase: a diff, never typed
        self.wait(self.table, "root")
        self.key("M-w", ",")                                             # bound nowhere: dropped, never typed
        self.wait(self.table, "root")
        self.key("m")                                                    # jump mode is over: typed
        self.wait(lambda: "m" in self.t("capture-pane", "-p", "-t", w), True)
        text = self.t("capture-pane", "-p", "-t", w)
        self.assertNotIn("5", text)
        self.assertNotIn("M", text)
        self.assertNotIn(",", text)
        self.assertEqual(self.on("#{window_id}"), w)

    def test_option_w_survives_mouse_motion_and_c_s_still_arms_the_prefix(self):
        # No `Any` in `jump`: it matched mouse motion before tmux's rule that
        # keeps motion from leaving a table, and a Claude pane tracks all
        # motion (DEC 1003), so ⌥W, a trackpad nudge, then a letter typed the
        # letter into the pane. It swallowed C-s too (tmux.conf's root-bound
        # prefix), so ⌥W then a CMD chord typed the chord's key.
        self.assertEqual(self.t("list-keys", "-T", "jump", "Any", check=False), "")
        w = self.new_window("main", path=self.env["HOME"])
        self.t("respawn-pane", "-k", "-t", w, "printf '\\033[?1003h\\033[?1006h'; exec cat -v")
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}"), w)
        self.wait(lambda: self.t("display", "-p", "-t", w, "#{mouse_all_flag}"), "1")
        self.t("set", "-w", "-t", self.M5, "@agent_key", "m")
        self.key("M-w")
        self.wait(self.table, "jump")
        os.write(self.fd, b"\x1b[<35;6;6M")                              # one cell of pointer motion
        self.wait(lambda: "<35;" in self.t("capture-pane", "-p", "-t", w), True)   # the pane's
        self.assertEqual(self.table(), "jump")
        self.key("m")
        self.wait(self.on, f"main:{self.M5}")
        self.assertNotIn("m", self.t("capture-pane", "-p", "-t", w).replace("<35;6;6M", ""))
        # tmux.conf's prefix: None as the option, C-s a root binding.
        self.t("set", "-g", "prefix", "None")
        self.t("bind", "-n", "C-s", "switch-client", "-T", "prefix")
        self.key("M-w")
        self.wait(self.table, "jump")
        self.key("C-s")
        self.wait(self.table, "prefix")

    def test_option_w_then_a_stash_root_key_types_nothing(self):
        # stash-root-keys.conf binds Enter / Space / C-c in ROOT while a
        # prefix v selection exists (or stale, after one whose tabs were closed
        # by hand), guarded: with no selection in this session they
        # `send-keys` the key to the pane. Missed in `jump`, ⌥W then Enter
        # would reach that root binding and submit a Claude prompt; ⌥W then
        # C-c would interrupt its turn. Byte-exact: a raw pane writing a file.
        self.t("source-file", str(STASH_ROOT_CONF))
        self.assertEqual(self.t("show", "-gqv", "@stash_live"), "")      # no selection here
        out = os.path.join(self.tmp, "typed")
        w = self.new_window("main", path=self.env["HOME"])
        self.t("respawn-pane", "-k", "-t", w, f"stty raw -echo; exec cat > {out}")
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}"), w)
        self.wait(lambda: os.path.exists(out), True)
        time.sleep(0.2)                                                  # stty has run
        for k in ("Enter", "Space", "C-c", "Escape"):
            self.key("M-w")
            self.wait(self.table, "jump")
            self.key(k)
            self.wait(self.table, "root")
        self.key("m")                                                    # root's guard: typed
        self.wait(lambda: Path(out).read_bytes(), b"m")

    # -- the prefix: a root binding, so pressing it can post a notice ---------
    def test_prefix_as_a_root_binding_keeps_every_prefix_use(self):
        lines = [conf_line("set -g prefix "), conf_line("bind -n C-s ")]
        self.assertEqual(lines[0], "set -g prefix None")
        self.assertIn("switch-client -T prefix", lines[1])
        self.assertIn('notifyutil -p com.mackhaymond.tmux.focus', lines[1])
        f = os.path.join(self.tmp, "prefix.conf")
        Path(f).write_text("\n".join(lines + [
            "bind C-s set -g @saved 1",                                  # stands in for the resurrect save
            "bind -r Up set -gF @ups '#{@ups}x'"]) + "\n")
        self.t("source-file", f)
        C_S = b"\x13"
        os.write(self.fd, C_S)
        self.wait(self.table, "prefix")
        self.assertEqual(self.on("#{client_prefix}"), "1")              # the chip still sees it
        os.write(self.fd, b"3")                                          # prefix 3: space 3
        self.wait(lambda: self.on("#{session_name}"), "zed")
        os.write(self.fd, C_S); time.sleep(0.15); os.write(self.fd, C_S)  # C-s C-s
        self.wait(lambda: self.t("show", "-gqv", "@saved"), "1")
        os.write(self.fd, C_S); time.sleep(0.15)
        os.write(self.fd, b"\x1b[A"); time.sleep(0.15); os.write(self.fd, b"\x1b[A")   # repeat
        self.wait(lambda: self.t("show", "-gqv", "@ups"), "xx")
        self.assertEqual(self.table(), "prefix")
        time.sleep(0.7)                                                  # past repeat-time
        self.wait(self.table, "root")
        self.t("copy-mode", "-t", "zed:")                                # from copy mode too
        self.wait(lambda: self.on("#{pane_in_mode}"), "1")
        os.write(self.fd, C_S)
        self.wait(self.table, "prefix")
        os.write(self.fd, b"1")
        self.wait(lambda: self.on("#{session_name}"), "main")

    # -- status ------------------------------------------------------------
    def status(self):
        """The one status line as this client expands it: (raw, text)."""
        raw = self.on("#{T:status-format[0]}")
        return raw, re.sub(r"#\[[^\]]*\]", "", raw)

    def here(self):
        """The raw segment drawing this space's tab (up to the first alert)."""
        raw, _ = self.status()
        return raw[raw.index("#[range=session|"):].split("#[norange default]")[0]

    def alerts(self):
        """[(state colour, N)] of the other-space alert chips, left to right."""
        return [(dot, n) for _, n, dot in self.alert_chips()]

    def alert_chips(self):
        """[(space colour, N, state colour)]: ⌘N in its space's colour, ● in the state's."""
        return re.findall(r"#\[fg=(#\w+)\]⌘(\d+)#\[fg=(#\w+)\]●", self.status()[0])

    def sid(self, name):
        return self.t("display", "-t", name, "-p", "#{session_id}")

    def test_one_line_this_space_alerts_shells_status_right(self):
        raw, text = self.status()
        self.assertEqual(re.findall(CHIP_RE, text), [("1", "main")])            # this space only
        self.assertIn(f"range=session|{self.sid('main')}]", raw)
        for other in ("zed", "agents", "scratch", "stash"):                     # no tab, no alert
            self.assertNotIn(other, text)
        self.assertNotIn(f"range=session|{self.sid('zed')}]", raw)
        self.assertNotIn(f"range=session|{self.sid('agents')}]", raw)
        self.assertIn("⌘2●", text)                                              # proj: done
        self.assertNotIn("proj", text)
        self.assertEqual(self.shell_tabs(), ["·"])                  # shells: window 3 only, no letter yet
        self.assertIn("⌘1 main 󰋜", text)                            # on home: the mark, in the chip
        self.assertEqual(text.count("󰋜"), 1)                         # ...and home has no tab
        self.assertIn("range=window|3", raw)
        self.assertNotIn("range=window|1]", raw)
        self.assertIn("[+]", text)
        self.assertIn("range=user|space-new", raw)
        self.assertTrue(text.rstrip().endswith("RIGHT"))
        self.assertIn("align=right", raw)
        self.assertLess(text.index("⌘1"), text.index("⌘2●"))
        self.assertLess(text.index("⌘2●"), text.index("█·█"))

    def shell_tabs(self):
        """The shell tabs' letters (· for none yet), left to right."""
        return re.findall(r"█(\S)█ ", self.status()[1])

    def test_shell_tabs_show_their_letter_and_the_chip_marks_home(self):
        S2 = self.new_window("main")
        self.t("set", "-w", "-t", self.M3, "@agent_key", "k")
        self.t("set", "-w", "-t", self.M1, "@agent_key", "j")      # stale key on home: still no tab
        self.assertEqual(self.shell_tabs(), ["k", "·"])
        raw, _ = self.status()
        self.assertIn(f"range=window|{self.t('display', '-t', S2, '-p', '#{window_index}')}]", raw)
        self.assertIn("⌘1 main 󰋜", self.here())                     # on home
        self.t("select-window", "-t", self.M3)
        self.wait(lambda: "󰋜" in self.status()[1], False)          # off home: no mark anywhere
        self.assertIn("bold]⌘1 main#[", self.here())
        self.assertIn("#[fg=#1e1e2e,bg=#fab387]k", self.status()[0])  # the window you are on: peach
        self.t("select-window", "-t", self.M2)                       # on an agent: no mark either
        self.wait(lambda: "󰋜" in self.status()[1], False)
        self.assertEqual(self.shell_tabs(), ["k", "·"])

    def state(self):
        """The raw tail after this space's chip: its rollup ● and glyph."""
        raw, _ = self.status()
        return raw[raw.index("#[range=session|"):].split("#[norange default]")[1].split("#[range=")[0]

    def test_a_tab_back_from_a_snooze_is_peach_and_below_the_hot_states(self):
        back = "\U000F0020"                                       # nf-md-alarm
        # A shell back from a snooze: a peach 󰀠 and a peach label on its tab.
        self.t("set", "-w", "-t", self.M3, "@snooze_back", "1700000000")
        raw, _ = self.status()
        self.assertIn(f"█ #[fg=#fab387]{back} #[fg=#fab387]", raw)
        self.assertEqual(self.shell_tabs(), ["·"])
        # This space's chip: needs-input (M4) is hotter, so its ● and no 󰀠;
        # once nothing is hot, the peach 󰀠 after the edge.
        self.assertIn("#[fg=#f9e2af]●", self.state())
        self.assertNotIn(back, self.state())
        self.t("set", "-w", "-t", self.M4, "@agent_state", "idle")
        self.assertIn(f" #[fg=#fab387]{back}", self.state())
        self.assertNotIn("●", self.state())
        # Other spaces: zed (nothing hot) with a back tab is ⌘3󰀠, ⌘3 in its
        # colour; proj (done) keeps its ●; a hidden session never shows.
        Z = self.new_window("zed")
        self.t("set", "-w", "-t", Z, "@snooze_back", "1")
        self.t("set", "-w", "-t", self.P1, "@snooze_back", "1")
        self.t("set", "-w", "-t", self.new_window("agents"), "@snooze_back", "1")
        raw, text = self.status()
        self.assertEqual(re.findall(rf"#\[fg=(#\w+)\]⌘(\d+)#\[fg=#fab387\]{back}", raw), [("#94e2d5", "3")])
        self.assertEqual(self.alerts(), [("#a6e3a1", "2")])
        self.assertNotIn("agents", text)
        self.assertEqual(text.count(back), 3)                    # the shell, the chip, zed
        # A subagent (@agent_child) never holds its space's mark: nobody
        # lands on a kid (the wakes mark a family's root only anyway).
        self.t("set", "-w", "-t", Z, "@agent_child", self.P1)
        self.assertEqual(re.findall(rf"⌘(\d+)#\[fg=#fab387\]{back}", self.status()[0]), [])
        # Landing on nothing clears nothing here: that is tmux.conf's hooks
        # (test_snooze.BackMark); this line only draws the option.

    def test_this_space_chip_is_its_colour_and_the_rollup_follows_it(self):
        # A solid chip in the space's colour, bold crust text, a powerline edge.
        self.assertIn("#[fg=#b4befe,bg=default]█#[fg=#11111b,bg=#b4befe,bold]⌘1 main 󰋜#[fg=#b4befe,bg=default,nobold]",
                      self.here())                                # main: lavender, on its home
        self.assertIn("#[fg=#f9e2af]●", self.state())             # needs-input beats running
        self.t("set", "-w", "-t", self.M4, "@agent_state", "idle")
        self.assertNotIn("●", self.state())                       # quiet: no dot
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.wait(lambda: "⌘2 proj" in self.status()[1], True)
        self.assertIn("bg=#cba6f7,bold]⌘2 proj", self.here())     # proj: the first palette colour
        self.assertIn("#[fg=#a6e3a1]●", self.state())             # done
        self.t("set", "-w", "-t", self.P1, "@agent_state", "failed")
        self.assertIn("#[fg=#f38ba8]●", self.state())             # failed beats done
        self.t("set", "-w", "-t", self.P1, "@agent_workflow", "1")
        self.assertIn("󰒓", self.state())
        # Set off from the shells: edge, state, a two-cell gap.
        self.assertTrue(self.status()[1].startswith("█⌘2 proj 󰋜 ● 󰒓   [+]"), self.status()[1])   # P1 is an agent now

    def test_prefix_turns_the_chip_red(self):
        self.t("set", "-w", "-t", self.M4, "@agent_state", "idle")
        self.key("C-b")
        self.wait(lambda: "#[fg=#f38ba8,bg=default]█#[fg=#11111b,bg=#f38ba8,bold]⌘1 main" in self.here(), True)
        self.key("Escape")
        self.wait(lambda: "#[fg=#b4befe,bg=default]█#[fg=#11111b,bg=#b4befe,bold]⌘1 main" in self.here(), True)

    def test_alert_number_in_its_space_colour_dot_in_the_state_colour(self):
        Z = self.new_window("zed", "needs-input")
        self.assertEqual(self.alert_chips(), [("#cba6f7", "2", "#a6e3a1"), ("#94e2d5", "3", "#f9e2af")])
        self.t("set", "-w", "-t", Z, "@agent_state", "failed")
        self.assertEqual(self.alert_chips()[1], ("#94e2d5", "3", "#f38ba8"))

    def test_hidden_session_name_turns_red_on_prefix(self):
        self.t("switch-client", "-c", self.client, "-t", "agents")
        self.wait(lambda: self.status()[1].startswith("[agents]"), True)
        self.assertIn("#[fg=#6c7086][agents]", self.status()[0])
        self.key("C-b")
        self.wait(lambda: "#[fg=#11111b,bg=#f38ba8][agents]" in self.status()[0], True)
        self.key("Escape")

    def test_spaces_past_nine_have_no_key(self):
        for i in range(4, 11):
            self.new_session(f"s{i}", "/usr")
        self.wait(lambda: self.t("show", "-t", "s10", "-qv", "@space_index"), "10")
        self.wait(lambda: self.t("show", "-t", "s9", "-qv", "@space_key"), "⌘9")
        self.assertEqual(self.t("show", "-t", "s10", "-qv", "@space_key"), "")
        self.new_window("s10", "needs-input")
        self.wait(lambda: "s10●" in self.status()[1], True)              # alert: the name, no key
        self.t("switch-client", "-c", self.client, "-t", "s10")
        self.wait(lambda: self.status()[1].startswith("█s10 󰋜\ue0b0"), True)   # the name alone, no ⌘10

    def test_alerts_only_for_other_spaces_that_need_you(self):
        self.assertEqual(self.alerts(), [("#a6e3a1", "2")])     # proj done; main (here) never
        Z = self.new_window("zed", "running")
        self.assertEqual(self.alerts(), [("#a6e3a1", "2")])     # in flight: no alert
        self.t("set", "-w", "-t", Z, "@agent_state", "idle")
        self.assertEqual(self.alerts(), [("#a6e3a1", "2")])     # idle: none
        self.t("set", "-w", "-t", Z, "@agent_state", "needs-input")
        self.assertEqual(self.alerts(), [("#a6e3a1", "2"), ("#f9e2af", "3")])
        self.t("set", "-w", "-t", Z, "@agent_state", "failed")
        self.assertEqual(self.alerts(), [("#a6e3a1", "2"), ("#f38ba8", "3")])
        self.t("set", "-w", "-t", self.P2, "@agent_workflow", "1")   # done + workflow: not done
        self.assertEqual(self.alerts(), [("#f38ba8", "3")])
        for w in self.t("list-windows", "-t", "agents", "-F", "#{window_id}").split():
            self.t("set", "-w", "-t", w, "@agent_state", "needs-input")   # hidden: never
        self.assertEqual(self.alerts(), [("#f38ba8", "3")])
        self.t("switch-client", "-c", self.client, "-t", "zed")
        self.wait(self.alerts, [("#f9e2af", "1")])               # main needs-input, now elsewhere

    def test_a_hidden_flag_move_posts_the_state_notice(self):
        # agent-status leaves hidden sessions out of the rollups, so sync's
        # @space_hidden write is a state change: one STATE NOTICE, and none
        # when nothing moved.
        fake = Path(self.tmp) / "fakebin"
        fake.mkdir()
        log = Path(self.tmp) / "notices"
        (fake / "notifyutil").write_text('#!/bin/sh\necho "$*" >> %s\n' % log)
        (fake / "notifyutil").chmod(0o755)
        env = dict(self.script_env(), PATH="%s:%s" % (fake, self.env["PATH"]),
                   AGENT_STATE_NOTICE="com.example.test.space-state")
        run = lambda: subprocess.run(["bash", str(SCRIPT), "sync"], env=env, capture_output=True, text=True,
                                     timeout=20)
        # (A hook's own sync, still in flight from setUp, may put the flag
        # back first: then ours had nothing to move. Try again.)
        for _ in range(10):
            self.t("set", "-u", "-t", "agents", "@space_hidden")
            self.assertEqual(run().returncode, 0)
            self.assertEqual(self.t("show", "-t", "agents", "-qv", "@space_hidden"), "1")
            if log.exists():
                break
            time.sleep(0.3)
        self.assertIn("-p com.example.test.space-state", log.read_text().splitlines())
        log.unlink()
        self.assertEqual(run().returncode, 0)
        self.assertNotIn("-p com.example.test.space-state",
                         log.read_text().splitlines() if log.exists() else [])

    def test_hidden_session_shows_its_name_and_alerts_but_no_shells(self):
        self.t("switch-client", "-c", self.client, "-t", "agents")
        self.wait(lambda: self.status()[1].startswith("[agents]"), True)
        raw, text = self.status()
        self.assertNotIn("█", text)   # nothing looped in a hidden session
        self.assertEqual(self.alerts(), [("#f9e2af", "1"), ("#a6e3a1", "2")])

    def test_rendered_on_a_real_client(self):
        """The line as drawn: a viewer server runs a nested client in a pane."""
        view = "spaces-view-" + uuid.uuid4().hex[:12]
        run = lambda *a: subprocess.run([TMUX, "-L", view, "-f", "/dev/null", *a], env=self.env,
                                        capture_output=True, text=True, timeout=10).stdout
        try:
            run("new-session", "-d", "-x", str(COLS), "-y", "10",
                f"env -u TMUX TERM=xterm-256color {TMUX} -L {self.sock} attach -t main")
            sp = run("display", "-p", "#{socket_path}").strip()
            deadline, lines = time.time() + 5, []
            while time.time() < deadline:
                lines = run("capture-pane", "-p").rstrip("\n").split("\n")
                if "[+]" in lines[-1]:
                    break
                time.sleep(0.1)
            self.assertRegex(lines[-1], r"^█⌘1 main 󰋜\ue0b0 ●  ⌘2● █·█ ~█ \[\+\] +RIGHT$")
            self.assertNotIn("[+]", lines[-2])   # one status line
        finally:
            run("kill-server")
            if "sp" in locals() and sp:
                Path(sp).unlink(missing_ok=True)

    # -- keys ----------------------------------------------------------------
    def test_prefix_digit_goes_to_space_n(self):
        self.key("C-b", "2"); self.wait(lambda: self.on("#{session_name}"), "proj")
        self.key("C-b", "3"); self.wait(lambda: self.on("#{session_name}"), "zed")
        self.key("C-b", "1"); self.wait(lambda: self.on("#{session_name}"), "main")
        self.key("C-b", "7"); time.sleep(0.2)
        self.assertEqual(self.on("#{session_name}"), "main")

    def test_prefix_digit_lands_on_that_spaces_home(self):
        # A space IS its home: never the window last active there.
        ZH = self.homes("zed")[0]
        self.t("select-window", "-t", self.P2)                           # proj's current: an agent
        self.assertEqual(self.t("display", "-t", "proj:", "-p", "#{window_id}"), self.P2)
        self.key("C-b", "2"); self.wait(self.on, f"proj:{self.P1}")
        Z2 = self.new_window("zed")
        self.t("select-window", "-t", Z2)                                # zed's current: a shell
        self.key("C-b", "3"); self.wait(self.on, f"zed:{ZH}")
        # The space you are already in: back to its home too.
        self.t("select-window", "-t", Z2)
        self.wait(self.on, f"zed:{Z2}")
        self.key("C-b", "3"); self.wait(self.on, f"zed:{ZH}")
        self.t("select-window", "-t", self.M4)                           # main's current: an agent
        self.key("C-b", "1"); self.wait(self.on, f"main:{self.M1}")
        # The target, expanded as the binding does: $S:@home, and with no
        # home (sync never leaves one missing for long, so this reads the
        # format rather than racing a sync) the bare session.
        line = next(l for l in on_branch().splitlines() if l.startswith('bind -N "Go to space 1" 1 '))
        target = re.search(r"switch-client -t '(.*?)',run-shell", line).group(1)
        self.assertEqual(self.t("display", "-p", target), f"{self.sid('main')}:{self.M1}")
        self.t("set", "-wu", "-t", self.M1, "@space_home")
        self.assertEqual(self.t("display", "-p", target), self.sid("main"))

    def test_prefix_meta_digit_is_no_longer_agent_n(self):
        # ⌘N's old "agent N" (prefix M-N) is gone: unbound, nothing moves.
        for n in range(1, 10):
            self.assertEqual(self.t("list-keys", "-T", "prefix", f"M-{n}", check=False), "")
        start = self.on()
        self.key("C-b", "M-1"); time.sleep(0.3)
        self.assertEqual(self.on(), start)

    def cat_window(self):
        """A shell window of main running `cat -v`, selected: shows what reaches the pane."""
        w = self.new_window("main", path=self.env["HOME"])
        self.t("respawn-pane", "-k", "-t", w, "cat -v")
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}"), w)
        return w

    def notified(self):
        """notify.sh's log, as (kind, client, text) lists."""
        log = os.path.join(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        return [l.split("\t")[1:] for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []

    def test_meta_digit_reaches_the_pane(self):
        # Option-1..9 were "shell N"; with spaces on they are the pane's again.
        for n in range(1, 10):
            self.assertEqual(self.t("list-keys", "-T", "root", f"M-{n}", check=False), "")
        w = self.cat_window()
        self.key("M-2")
        self.wait(lambda: "^[2" in self.t("capture-pane", "-p", "-t", w), True)
        self.assertEqual(self.on(), f"main:{w}")

    def pin(self, wid, key, state="idle"):
        """A pinned agent holding ⌥W `key` (what the sidebar would store)."""
        self.t("set", "-w", "-t", wid, "@agent_state", state)
        self.t("set", "-w", "-t", wid, "@agent_pinned", "1700000000")
        self.t("set", "-w", "-t", wid, "@pin_key", str(key))

    def test_option_w_digit_goes_to_pinned_agent_n(self):
        # ⌥W then N: the pinned agent whose @pin_key is N (the agent sidebar
        # keeps them 1..N), in ANY space; the digit never reaches the pane.
        w = self.cat_window()
        self.pin(self.P2, 1)
        self.pin(self.M2, 2, "running")
        self.key("M-w", "1"); self.wait(self.on, f"proj:{self.P2}")      # another space
        self.wait(self.table, "root")
        self.key("M-w", "2"); self.wait(self.on, f"main:{self.M2}")
        self.assertNotIn("1", self.t("capture-pane", "-p", "-t", w))
        # A miss stays, says so, and leaves the table.
        self.key("M-w", "7"); time.sleep(0.3)
        self.assertEqual((self.on(), self.table()), (f"main:{self.M2}", "root"))
        self.wait(lambda: ["warn", self.client, "no pin 7"] in self.notified(), True)

    def test_option_w_digit_needs_a_live_pinned_agent_outside_hidden_sessions(self):
        # A hidden session's window never matches (the stash, agents, ...).
        start = self.on()
        self.wait(lambda: self.t("show", "-t", "agents", "-v", "@space_hidden"), "1")    # (the fixture's)
        hid = self.new_window("agents")
        self.pin(hid, 3)
        self.key("M-w", "3"); time.sleep(0.3)
        self.assertEqual(self.on(), start)
        self.wait(lambda: ["warn", self.client, "no pin 3"] in self.notified(), True)
        # A stale key: the agent exited (no state), or the pin is gone.
        self.pin(self.M2, 4)
        self.t("set", "-wu", "-t", self.M2, "@agent_state")
        self.pin(self.M5, 5)
        self.t("set", "-wu", "-t", self.M5, "@agent_pinned")
        for k in ("4", "5"):
            self.key("M-w", k); time.sleep(0.3)
            self.assertEqual(self.on(), start)
        # A miss runs `agent-ui pin renumber` (a gap no sidebar repaired).
        calls = self.fake_agent_ui()
        self.key("M-w", "6")
        self.wait(lambda: "pin renumber" in calls(), True)

    def chord(self, row, n):
        """A WezTerm digit chord, written into the client's terminal."""
        os.write(self.fd, CHORD[(row, n)].encode())

    def test_wezterm_chords_are_exact_keys(self):
        w = self.cat_window()
        self.chord("ALT", 2)                                            # OPT+2: M-2 to the pane
        self.wait(lambda: "^[2" in self.t("capture-pane", "-p", "-t", w), True)
        self.assertEqual(self.on(), f"main:{w}")
        # CTRL+N is the pane's: C-N in a terminal's bytes (C-1 is "1", C-3
        # ESC), never a space. cat -v shows ESC as ^[.
        self.chord("CTRL", 1); self.chord("CTRL", 3); self.chord("CTRL", 9)
        self.wait(lambda: "1^[9" in self.t("capture-pane", "-p", "-t", w), True)
        self.assertEqual(self.on(), f"main:{w}")
        self.chord("CMD", 1); self.wait(self.on, f"main:{self.M1}")     # CMD+1, already here: home
        self.t("select-window", "-t", self.P2)
        self.chord("CMD", 2); self.wait(self.on, f"proj:{self.P1}")     # its home, not its last window
        self.chord("CMD", 1); self.wait(lambda: self.on("#{session_name}"), "main")
        self.chord("CMD", 7); time.sleep(0.3)                           # no space 7: stays
        self.assertEqual(self.on("#{session_name}"), "main")
        # ...and says so through notify.sh, to this client (its log line:
        # epoch, kind, client, text).
        log = os.path.join(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        said = lambda: [l.split("\t")[1:] for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []
        self.wait(lambda: ["warn", self.client, "no space 7"] in said(), True)
        self.t("copy-mode", "-t", self.M1)                              # also from copy mode
        self.wait(lambda: self.on("#{pane_in_mode}"), "1")
        self.chord("CMD", 3); self.wait(lambda: self.on("#{session_name}"), "zed")

    def test_next_prev_are_kind_aware(self):
        # The spaces view's ⌥L/⌥H. The default view is the inbox (spaces.conf,
        # 2026-12-08), where they step the inbox's rows (test_inbox_keys.py).
        self.t("set", "-g", "@sidebar_view", "spaces")
        self.key("M-l"); self.wait(self.on, f"main:{self.M3}")   # from the home shell: next shell
        self.key("M-l"); self.wait(self.on, f"main:{self.M1}")   # wraps, agents skipped
        self.key("M-h"); self.wait(self.on, f"main:{self.M3}")
        self.t("select-window", "-t", self.M2)
        self.key("M-l"); self.wait(self.on, f"main:{self.M4}")   # from an agent: next agent
        self.key("M-l"); self.wait(self.on, f"main:{self.M5}")
        self.key("M-l"); self.wait(self.on, f"main:{self.M2}")   # wraps, shells skipped
        self.key("M-h"); self.wait(self.on, f"main:{self.M5}")

    def test_toggle_agent_and_last_shell(self):
        self.t("select-window", "-t", self.M3)
        self.t("select-window", "-t", self.M4)
        self.key("M-`"); self.wait(self.on, f"main:{self.M3}")   # last shell, not shell 1
        self.key("M-`"); self.wait(self.on, f"main:{self.M4}")   # back to last agent
        self.t("kill-window", "-t", self.M3)
        self.t("select-window", "-t", self.M4)
        self.key("M-`"); self.wait(self.on, f"main:{self.M1}")   # remembered shell gone: home

    def test_toggle_from_an_agent_lands_on_home_when_it_is_the_only_shell(self):
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.t("select-window", "-t", self.P2)
        self.wait(lambda: self.on("#{window_id}"), self.P2)
        self.key("M-`")
        self.wait(lambda: self.on("#{window_id}"), self.P1)
        self.assertEqual(self.t("list-windows", "-t", "proj", "-F", "#{?#{@agent_state},a,s}").split(), ["s", "a"])

    def test_move_tab_to_another_space(self):
        self.t("select-window", "-t", self.M3)
        self.wait(lambda: self.on("#{window_id}"), self.M3)
        where = lambda: self.t("display", "-t", self.M3, "-p", "#{session_name}")
        for _ in range(5):
            self.key("M-m")
            time.sleep(0.4)
            self.key("3")                                  # zed's number in the menu
            time.sleep(0.4)
            if where() == "zed":
                break
        self.wait(where, "zed")
        self.assertEqual(self.t("display", "-t", "zed:{end}", "-p", "#{window_id}"), self.M3)  # at the end
        self.assertEqual(self.on("#{session_name}"), "main")                                 # you stay here
        # Home never moves; the script refuses it too.
        sid = self.t("display", "-t", "zed", "-p", "#{session_id}")
        self.assertNotEqual(self.script("move-to", self.M1, sid, self.client).returncode, 0)
        self.assertEqual(self.homes("main"), [self.M1])

    def test_new_window_keys_use_this_tabs_folder(self):
        # Even in a project space, CMD+T opens where this tab is, not the
        # space's folder (that is the SHIFT row: C-t asks which space,
        # test_new_tab_*).
        sub = os.path.join(self.proj, "sub")
        os.makedirs(sub, exist_ok=True)
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.t("send-keys", "-t", self.P1, f"cd {sub}", "Enter")
        self.wait(lambda: self.on("#{pane_current_path}"), sub)
        self.key("C-b", "c")
        self.wait(lambda: self.on("#{window_id}") != self.P1 and self.on("#{pane_current_path}"), sub)
        # The same in main.
        self.t("switch-client", "-c", self.client, "-t", "main")
        self.t("send-keys", "-t", self.M1, f"cd {self.home_dir}", "Enter")
        self.wait(lambda: self.t("display", "-t", self.M1, "-p", "#{pane_current_path}"), self.home_dir)
        self.key("C-b", "c")
        self.wait(lambda: self.on("#{pane_current_path}"), self.home_dir)

    def test_popup_keys_open_in_a_folder_with_a_quote(self):
        # Option-N, CMD+SHIFT+T and CMD+SHIFT+R open their popup through
        # run-shell -C, which parses the expanded string as a command: a
        # '#{pane_current_path}' with an apostrophe in it broke the quoting
        # ("too many arguments", no popup). ##{...} lets display-popup expand
        # it itself. A recorder stands in for space.sh: its folder and words.
        d = os.path.join(self.home_dir, "Mack's notes")
        os.mkdir(d)
        log = os.path.join(self.tmp, "space-sh.log")
        rec = os.path.join(self.tmp, "space-sh-rec.sh")
        Path(rec).write_text(f'printf "%s|%s\\n" "$PWD" "$*" >> {log}\n')
        w = self.new_window("main", path=d)
        self.t("select-window", "-t", w)
        self.wait(lambda: self.on("#{window_id}|#{pane_current_path}"), f"{w}|{d}")
        self.t("set", "-g", "@space_sh", f"bash {rec}")
        calls = lambda: [l.split("|", 1) for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []
        for keys, word in ((("C-b", "C-t"), "pick-tab shell "), (("C-b", "K"), "pick-tab agent "), (("M-n",), "new-space ")):
            self.key(*keys)
            self.wait(lambda: [p for p, a in calls() if a.startswith(word)], [d])
            time.sleep(0.5)                                                  # -E: the popup closes

    def test_open_dir_creates_reuses_and_switches(self):
        newdir = os.path.join(self.tmp, "a b.c")
        os.mkdir(newdir)
        self.assertEqual(self.script("open-dir", newdir, self.client).returncode, 0)
        # (its symlinks resolved: the temp dir is under /var -> /private/var)
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"a-b-c|{os.path.realpath(newdir)}")
        self.wait(lambda: self.t("show", "-t", "a-b-c", "-qv", "@space_index"), "4")
        self.wait(lambda: self.t("list-windows", "-t", "a-b-c", "-F", "#{@space_home}"), "1")  # one window: home
        self.script("open-dir", self.proj, self.client)
        self.wait(lambda: self.on("#{session_name}"), "proj")     # same folder: reuse
        other = os.path.join(self.tmp, "x", "proj")
        os.makedirs(other)
        self.script("open-dir", other, self.client)
        self.wait(lambda: self.on("#{session_name}"), "proj-2")   # name taken: suffix

    def test_open_dir_makes_relative_paths_absolute(self):
        os.mkdir(os.path.join(self.tmp, "rel"))
        self.script("open-dir", "rel", self.client, cwd=self.tmp)
        self.wait(lambda: self.on("#{session_name}|#{session_path}"),
                  f"rel|{os.path.realpath(os.path.join(self.tmp, 'rel'))}")
        # "." from inside a space's folder reuses that space, not a new "-" one.
        self.script("open-dir", ".", self.client, cwd=self.proj)
        self.wait(lambda: self.on("#{session_name}"), "proj")

    def test_open_dir_never_takes_a_hidden_name(self):
        for name in ("stash", "pending"):
            d = os.path.join(self.tmp, name)
            os.mkdir(d)
            self.script("open-dir", d, self.client)
            self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"{name}-2|{os.path.realpath(d)}")
            self.wait(lambda: self.on("#{@space_hidden}|#{?#{@space_index},n,}"), "|n")
        names = self.t("list-sessions", "-F", "#{session_name}").split()
        self.assertNotIn("stash", names)
        self.assertNotIn("pending", names)

    # -- new tab in a chosen space (CMD+SHIFT+T / CMD+SHIFT+R) ----------------
    def no_real_shells(self):
        """New windows run a recorder, never zsh (ZSH_AUTOSTART=claude would
        start a real claude): it writes what the window was told to autostart
        into autostart.<pane id>, then sleeps."""
        self.t("set", "-g", "default-shell", "/bin/sh")
        self.t("set", "-g", "default-command",
               f'echo "${{ZSH_AUTOSTART:-none}}" > {self.tmp}/autostart.$TMUX_PANE; exec sleep 600')

    def autostart(self, wid):
        pane = self.t("display", "-t", wid, "-p", "#{pane_id}")
        f = os.path.join(self.tmp, "autostart." + pane)
        self.wait(lambda: os.path.exists(f) and Path(f).read_text().strip() != "", True)
        return Path(f).read_text().strip()

    def windows(self, session):
        """[(window_id, a|s, home?, folder)] of `session`, in tab order."""
        rows = self.t("list-windows", "-t", session, "-F",
                      "#{window_id}|#{?#{@agent_state},a,s}|#{@space_home}|#{pane_current_path}")
        return [tuple(r.split("|")) for r in rows.splitlines()]

    def test_new_tab_shell_goes_at_the_end_of_that_space_at_its_folder(self):
        self.no_real_shells()
        before = self.windows("proj")
        name = self.t("display", "-t", "proj", "-p", "#{session_name}|#{@space_index}")
        r = self.script("new-tab", "shell", self.sid("proj"), self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        after = self.windows("proj")
        self.assertEqual(after[:-1], before)                               # nothing else moved
        wid, kind, home, path = after[-1]
        self.assertEqual((kind, home, path), ("s", "", self.proj))         # a shell, at the space folder
        self.assertEqual(self.autostart(wid), "none")
        self.wait(lambda: self.on("#{session_name}:#{window_id}"), f"proj:{wid}")   # client went there
        self.assertEqual(self.t("display", "-t", "proj", "-p", "#{session_name}|#{@space_index}"), name)

    def test_new_tab_agent_is_an_agent_from_birth(self):
        self.no_real_shells()
        before = [w[0] for w in self.windows("zed")]
        # A bare N, as move-to takes.
        r = self.script("new-tab", "agent", self.sid("zed").lstrip("$"), self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        new = [w for w in self.windows("zed") if w[0] not in before]
        self.assertEqual(len(new), 1, new)
        wid, kind, home, path = new[0]
        self.assertEqual(self.windows("zed")[-1][0], wid)                  # at the end
        self.assertEqual((kind, path), ("a", "/usr"))
        self.assertEqual(self.t("display", "-t", wid, "-p", "#{@agent_state}|#{@agent_kind}|#{@agent_summary}"),
                         "idle|claude|usr/New Session")
        self.assertEqual(self.autostart(wid), "claude")
        self.wait(lambda: self.on("#{session_name}:#{window_id}"), f"zed:{wid}")

    def test_new_tab_shell_in_a_new_folder_lands_on_its_home(self):
        self.no_real_shells()
        d = os.path.join(self.home_dir, "fresh")
        os.mkdir(d)
        r = self.script("new-tab", "shell", d, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"fresh|{d}")
        self.wait_home("fresh")
        time.sleep(0.3)                                                     # any late sync
        wins = self.windows("fresh")
        self.assertEqual([(k, h) for _, k, h, _ in wins], [("s", "1")])     # home only, no extra shell
        self.assertEqual(self.on("#{window_id}"), wins[0][0])
        # Again: the space exists now, so a new shell at its end.
        r = self.script("new-tab", "shell", d + "/", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        wins = self.windows("fresh")
        self.assertEqual([(k, h) for _, k, h, _ in wins], [("s", "1"), ("s", "")])
        self.wait(lambda: self.on("#{window_id}"), wins[-1][0])
        self.assertEqual(len([s for s in self.t("list-sessions", "-F", "#{session_path}").split() if s == d]), 1)

    def test_new_tab_agent_in_a_new_folder_adds_it_beside_home(self):
        self.no_real_shells()
        d = os.path.join(self.home_dir, "fresh2")
        os.mkdir(d)
        r = self.script("new-tab", "agent", d, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}"), "fresh2")
        self.script("sync")
        time.sleep(0.3)
        wins = self.windows("fresh2")
        self.assertEqual([(k, h, p) for _, k, h, p in wins], [("s", "1", d), ("a", "", d)])   # home + the agent
        self.assertEqual(self.on("#{window_id}"), wins[1][0])
        self.assertEqual(self.autostart(wins[1][0]), "claude")

    def test_new_tab_agent_in_a_new_folder_while_a_restore_is_pending(self):
        # A pending restore makes every sync non-structural (no home is made):
        # the new space's shell must still be home before the agent lands, so
        # the sync after the restore adds only its dashboard, never a 2nd home.
        self.no_real_shells()
        self.t("set", "-g", "@space_restore_pending", str(int(time.time())))
        # setUp's syncs read the options before the flag and may still be
        # queued on the registry lock (they would run structurally): let them
        # drain, until the lock has been free for a while.
        lock, free, deadline = self.registry + ".lock", 0, time.time() + 10
        while free < 10 and time.time() < deadline:
            free = 0 if os.path.exists(lock) else free + 1
            time.sleep(0.05)
        self.assertEqual(free, 10)
        d = os.path.join(self.home_dir, "fresh3")
        os.mkdir(d)
        r = self.script("new-tab", "agent", d, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}"), "fresh3")
        time.sleep(0.3)
        shape = lambda: [(k, h) for _, k, h, _ in self.windows("fresh3")]
        self.assertEqual(shape(), [("s", "1"), ("a", "")])
        self.assertEqual(self.dash_panes("fresh3"), [])                     # nothing structural yet
        self.t("set", "-g", "@space_restore_pending", "done")
        self.assertEqual(self.script("sync").returncode, 0)
        self.wait(lambda: len(self.dash_panes("fresh3")), 1)
        time.sleep(0.3)
        self.assertEqual(shape(), [("s", "1"), ("a", "")])

    def test_open_dir_reuses_a_space_at_root(self):
        # "/" stays "/" when trailing slashes are dropped (it once became "",
        # so every "/" made space, space-2, ...). agents (hidden) is at / too.
        for _ in range(2):
            self.assertEqual(self.script("open-dir", "/", self.client).returncode, 0)
            self.wait(lambda: self.on("#{session_path}|#{@space_hidden}"), "/|")
        at_root = [r for r in self.t("list-sessions", "-F", "#{session_path}|#{@space_hidden}|#{session_name}").splitlines()
                   if r.startswith("/|") and r.split("|")[1] != "1"]
        self.assertEqual(len(at_root), 1, at_root)
        r = self.script("new-tab", "shell", "/", self.client)               # the same space
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.on("#{session_name}"), at_root[0].split("|")[2])

    def test_new_tab_reuses_the_space_on_that_folder(self):
        self.no_real_shells()
        sessions = self.t("list-sessions", "-F", "#{session_id}")
        n = len(self.windows("proj"))
        r = self.script("new-tab", "agent", self.proj, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.t("list-sessions", "-F", "#{session_id}"), sessions)
        wins = self.windows("proj")
        self.assertEqual(len(wins), n + 1)
        self.assertEqual(wins[-1][1], "a")
        self.wait(lambda: self.on("#{session_name}:#{window_id}"), f"proj:{wins[-1][0]}")

    def test_new_tab_refuses_a_hidden_session(self):
        self.no_real_shells()
        here = self.on()
        for target in (self.sid("agents"), self.sid("scratch")):
            before = self.t("list-windows", "-a", "-F", "#{window_id}")
            for kind in ("shell", "agent"):
                r = self.script("new-tab", kind, target, self.client)
                self.assertNotEqual(r.returncode, 0, (kind, target))
            self.assertEqual(self.t("list-windows", "-a", "-F", "#{window_id}"), before)
        self.assertNotEqual(self.script("new-tab", "shell", "$999", self.client).returncode, 0)
        self.assertNotEqual(self.script("new-tab", "bogus", self.sid("proj"), self.client).returncode, 0)
        self.assertEqual(self.on(), here)

    def popup_keys(self, key, *typed):
        """Press prefix KEY, then type into the popup it opens (the client's
        terminal is the popup's while it is up)."""
        self.wait(self.fzf_running, False, timeout=10)                     # the last popup's is gone
        self.key("C-b", key)
        self.fzf_up()
        for s in typed:
            os.write(self.fd, s.encode())
            time.sleep(0.4)
            self.drawn_quiet()

    @unittest.skipUnless(shutil.which("fzf"), "fzf not installed")
    def test_shift_tab_popup_picks_a_space_or_a_typed_folder(self):
        self.no_real_shells()
        self.t("set-environment", "-g", "_ZO_DATA_DIR", self.tmp)          # an empty zoxide
        n = len(self.windows("zed"))
        self.popup_keys("C-t", "zed", "\r")                                 # CMD+SHIFT+T, "zed"
        self.wait(lambda: len(self.windows("zed")), n + 1, timeout=6)
        wid, kind, _, path = self.windows("zed")[-1]
        self.assertEqual((kind, path), ("s", "/usr"))
        self.wait(lambda: self.on("#{session_name}:#{window_id}"), f"zed:{wid}")
        d = os.path.join(self.home_dir, "typed")
        os.mkdir(d)
        self.popup_keys("K", d, "\r")                                       # CMD+SHIFT+R, a typed folder
        self.wait(lambda: self.on("#{session_name}"), "typed", timeout=15)  # a new space: slow under load
        self.wait(lambda: [k for _, k, _, _ in self.windows("typed")], ["s", "a"])
        before = self.t("list-windows", "-a", "-F", "#{window_id}")
        self.popup_keys("C-t", "proj", "\x1b")                              # esc: nothing
        time.sleep(0.5)
        self.assertEqual(self.t("list-windows", "-a", "-F", "#{window_id}"), before)
        self.assertEqual(self.on("#{session_name}"), "typed")

    def test_pick_tab_preview_lists_a_space_and_a_folder(self):
        self.t("set", "-w", "-t", self.M4, "@agent_key", "d")
        self.t("set", "-w", "-t", self.M4, "@agent_summary", "my.proj/Fix it")
        r = self.script("preview-tab", "s:" + self.sid("main").lstrip("$"))
        self.assertEqual(r.returncode, 0, r.stderr)
        shells, agents = r.stdout.split("\nagents\n")
        self.assertEqual(shells.splitlines()[1:], [l for l in shells.splitlines() if l.startswith("  ")])
        self.assertEqual(len(shells.strip().splitlines()), 3)              # header, home, M3
        self.assertTrue(shells.splitlines()[1].startswith("     home "))     # home: no number, no letter
        self.assertRegex(shells.splitlines()[2], r"^  ·  \S")               # M3: no letter yet
        self.assertNotRegex(shells, r"(?m)^  \d  ")                         # no ordinals
        self.t("set", "-w", "-t", self.M3, "@agent_key", "k")
        r = self.script("preview-tab", "s:" + self.sid("main").lstrip("$"))
        self.assertRegex(r.stdout.split("\nagents\n")[0].splitlines()[2], r"^  k  \S")
        # An overflow key (past the 26 letters) is two cells, the columns kept.
        self.t("set", "-w", "-t", self.M3, "@agent_key", ";s")
        r = self.script("preview-tab", "s:" + self.sid("main").lstrip("$"))
        self.assertRegex(r.stdout.split("\nagents\n")[0].splitlines()[2], r"^  ;s \S")
        self.assertIn("  d  my.proj/Fix it  (needs-you)", agents)     # the published @agent_show
        self.assertEqual(len(agents.strip().splitlines()), 3)
        # The publisher down: no status rather than a stale one.
        self.t("set", "-g", "@agent_status_down", "1")
        r = self.script("preview-tab", "s:" + self.sid("main").lstrip("$"))
        self.assertIn("  d  my.proj/Fix it\n", r.stdout)
        self.assertNotIn("(", r.stdout.split("\nagents\n")[1])
        self.t("set", "-gu", "@agent_status_down")
        Path(self.proj, "README").write_text("")
        r = self.script("preview-tab", "d:" + self.proj)
        self.assertEqual(r.stdout.strip(), "README")

    def test_agent_keys_do_nothing_in_hidden_sessions(self):
        self.t("switch-client", "-c", self.client, "-t", "agents")
        self.wait(lambda: self.on("#{session_name}"), "agents")
        here = self.on()
        windows = self.t("list-windows", "-t", "agents", "-F", "#{window_id}")
        for k in (("M-l",), ("M-h",), ("M-`",), ("M-m",)):
            self.key(*k)
        time.sleep(0.5)
        self.assertEqual(self.on(), here)
        self.assertEqual(self.t("list-windows", "-t", "agents", "-F", "#{window_id}"), windows)
        # The script refuses too (any other caller), and creates no shell in
        # a hidden session that has none.
        self.new_session("stash", self.proj)
        sid = self.t("display", "-t", "stash", "-p", "#{session_id}")
        self.wait(lambda: self.t("show", "-t", "stash", "-qv", "@space_hidden"), "1")
        self.t("set", "-w", "-t", "stash:", "@agent_state", "idle")   # agent only: toggle would add a shell
        before = self.t("list-windows", "-t", "stash", "-F", "#{window_id}")
        for args in (["toggle", sid], ["shell", "1", sid], ["next", sid]):
            r = self.script(*args, self.client)
            self.assertNotEqual(r.returncode, 0, args)
        self.assertEqual(self.t("list-windows", "-t", "stash", "-F", "#{window_id}"), before)
        self.assertEqual(self.homes("stash"), [])
        self.assertEqual(self.on(), here)

    def test_stash_selection_shows_every_window_with_the_tint(self):
        # Stand-ins for catppuccin's tab formats, with the same @stash_sel test.
        self.t("set", "-g", "window-status-format", "#[bg=#{?#{@stash_sel},#cba6f7,#313244}]W#I")
        self.t("set", "-g", "window-status-current-format", "#[bg=#{?#{@stash_sel},#cba6f7,#1e1e2e}]C#I")
        stash = HERE / "scripts" / "executable_stash.sh"
        run = lambda *a: subprocess.run(["bash", str(stash), *a], env=self.script_env(),
                                        capture_output=True, timeout=20)
        self.t("select-window", "-t", self.M2)                     # an agent: no shell tab
        self.assertNotIn("C2", self.status()[1])
        run("sel-start", "here", self.M2)                          # = prefix v
        self.wait(lambda: " W1C2W3W4W5RIGHT" in self.status()[1], True)   # every window, agents too
        self.assertNotIn("[+]", self.status()[1])
        self.assertTrue(self.status()[1].startswith("█⌘1 main\ue0b0"))   # this space's tab stays (on M2: no home mark)
        self.assertEqual(self.status()[0].count("bg=#cba6f7"), 1)   # (fg=: proj's colour)
        self.assertIn("range=window|2", self.status()[0])
        run("sel-move", "right", self.M2)                          # = l
        self.wait(lambda: self.status()[0].count("bg=#cba6f7"), 2)
        run("sel-cancel")
        self.wait(lambda: "[+]" in self.status()[1], True)         # back to shells only
        self.assertEqual(self.shell_tabs(), ["·"])                 # M3; home has no tab

    # -- mouse ---------------------------------------------------------------
    def click(self, x, y):
        """Left click at 0-based cell (x, y) of the client, as an SGR report."""
        os.write(self.fd, f"\x1b[<0;{x + 1};{y + 1}M\x1b[<0;{x + 1};{y + 1}m".encode())

    def test_click_plus_opens_shell_and_an_alert_switches(self):
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.wait(lambda: self.on("#{session_name}"), "proj")
        _, text = self.status()
        plus = text.index("[+]")
        before = len(self.t("list-windows", "-t", "proj").splitlines())
        self.click(plus + 1, ROWS - 1)
        self.wait(lambda: len(self.t("list-windows", "-t", "proj").splitlines()), before + 1)
        self.wait(lambda: self.on("#{pane_current_path}"), self.proj)
        Z = self.new_window("zed", "needs-input")                 # zed now needs you
        self.t("select-window", "-t", Z)                          # ...and it is zed's current window
        ZH = self.homes("zed")[0]
        self.wait(lambda: "⌘3●" in self.status()[1], True)
        _, text = self.status()
        time.sleep(0.6)   # past double-click-time, so this is a fresh single click
        self.click(text.index("⌘3●"), ROWS - 1)
        self.wait(self.on, f"zed:{ZH}")                           # an alert: that space's HOME

    def test_clicking_a_shell_tab_selects_it_and_the_chip_goes_home(self):
        self.t("set", "-w", "-t", self.M3, "@agent_key", "k")
        self.wait(lambda: "█k█" in self.status()[1], True)
        _, text = self.status()
        self.click(text.index("█k█") + 1, ROWS - 1)               # a shell tab: that window
        self.wait(self.on, f"main:{self.M3}")
        _, text = self.status()
        self.assertNotIn("󰋜", text)
        time.sleep(0.6)
        self.click(text.index("⌘1") + 1, ROWS - 1)                # this space's chip: home
        self.wait(self.on, f"main:{self.M1}")
        self.t("switch-client", "-c", self.client, "-t", "proj")
        self.t("select-window", "-t", self.P2)                    # proj's current: an agent
        self.wait(self.on, f"proj:{self.P2}")
        _, text = self.status()
        time.sleep(0.6)
        self.click(text.index("⌘2") + 1, ROWS - 1)                # proj's own chip, from P2: home
        self.wait(self.on, f"proj:{self.P1}")


ANSI = re.compile(r"\x1b\[[0-9;]*m")


@unittest.skipUnless(TMUX, "tmux not installed")
class Create(Server):
    """The pickers' ^N (space.sh create, new-hint, enter-key, new-key) and
    pending spaces (ask-claude, pending-open/-go, adopt-pending). HOME is a
    temp dir, for the script and in the server's global environment (popups,
    run-shell jobs, new shells), so ~/code/projects is never the real one;
    zoxide is a stub that logs; new windows run a recorder, never zsh or
    claude; @space_catalog_sync is off (Server)."""

    def setUp(self):
        super().setUp()
        self.home = os.path.join(self.home_dir, "home")
        self.projects = os.path.join(self.home, "code", "projects")
        os.makedirs(os.path.join(self.projects, "cs35l"))
        os.symlink(self.projects, os.path.join(self.home, "projects"))   # as on Mack's machine
        self.bin = os.path.join(self.tmp, "bin")
        os.mkdir(self.bin)
        self.zlog = os.path.join(self.tmp, "zoxide.log")
        self.zlist = os.path.join(self.tmp, "zoxide.list")
        z = Path(self.bin, "zoxide")
        z.write_text(f'#!/bin/sh\nif [ "$1" = query ]; then cat "{self.zlist}" 2>/dev/null; else echo "$*" >> "{self.zlog}"; fi\n')
        z.chmod(0o755)
        self.t("set-environment", "-g", "HOME", self.home)
        self.t("set-environment", "-g", "PATH", self.bin + os.pathsep + self.env["PATH"])   # the stub zoxide
        self.t("set-environment", "-g", "_ZO_DATA_DIR", self.tmp)
        self.t("set", "-g", "default-shell", "/bin/sh")
        self.t("set", "-g", "default-command",
               f'echo "${{ZSH_AUTOSTART:-none}}" > {self.tmp}/autostart.$TMUX_PANE; exec sleep 600')
        self.new_session("zed", "/usr")
        self.wait_home("zed")
        self.attach()

    def run_sh(self, *args, cwd=None, **env):
        e = dict(self.script_env(), HOME=self.home, PATH=self.bin + os.pathsep + self.env["PATH"], **env)
        return subprocess.run(["bash", str(SCRIPT), *args], env=e, cwd=cwd or self.home, capture_output=True,
                              text=True, timeout=30)

    def hint(self, q, mode="space", cat="on", matches="0", cwd=None, row="", **env):
        r = self.run_sh("new-hint", mode, cat, q, row, cwd=cwd, FZF_MATCH_COUNT=matches, **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def said(self):
        log = os.path.join(self.env["XDG_STATE_HOME"], "tmux-notify", "log")
        return [l.split("\t")[1:] for l in Path(log).read_text().splitlines()] if os.path.exists(log) else []

    def autostart(self, wid):
        pane = self.t("display", "-t", wid, "-p", "#{pane_id}")
        f = os.path.join(self.tmp, "autostart." + pane)
        self.wait(lambda: os.path.exists(f) and Path(f).read_text().strip() != "", True)
        return Path(f).read_text().strip()

    def registry_names(self):
        try:
            return [l.split("\t")[0] for l in Path(self.registry).read_text().splitlines()]
        except FileNotFoundError:
            return []

    def sopt(self, session, opt):
        rows = self.t("list-sessions", "-F", "#{session_name}|#{" + opt + "}").splitlines()
        return next((r.split("|", 1)[1] for r in rows if r.split("|", 1)[0] == session), None)

    def index_of(self, session):
        return self.sopt(session, "@space_index")

    # -- the header ------------------------------------------------------------
    def test_new_hint_says_in_words_what_ctrl_n_will_do(self):
        plain = lambda q, **kw: ANSI.sub("", self.hint(q, **kw)).splitlines()
        os.makedirs(os.path.join(self.projects, "Foo"))
        cases = {
            "newapp": "^N Create a new project newapp in ~/code/projects · git init",
            "My App": "^N Create a new project My-App in ~/code/projects · git init",
            "cs35l/assign4": "^N New folder assign4 inside cs35l (~/code/projects/cs35l) → space cs35l-assign4",
            "~/code/tool": "^N New folder tool in ~/code",
            "owner/repo": "^N Can't create: ~/code/projects/owner/repo — parent ~/code/projects/owner doesn't exist",
            "gh:owner/repo": "^N Clone gh:owner/repo into ~/code/projects/repo",
            "github.com/me/dots": "^N Clone github.com/me/dots into ~/code/projects/dots",
            "https://example.com/a/thing.git": "^N Clone https://example.com/a/thing.git into ~/code/projects/thing",
            "git@github.com:me/dots.git": "^N Clone git@github.com:me/dots.git into ~/code/projects/dots",
            "foo": "^N Open ~/code/projects/Foo (exists) as a new space Foo",      # APFS: any case
            "nope/x/y": "^N Can't create: ~/code/projects/nope/x/y — parent ~/code/projects/nope/x doesn't exist",
            ".hidden": "^N Can't create: a name can't start with '.': .hidden",
            "-x": "^N Can't create: a name can't start with '-': -x",
            "a..b": "^N Can't create: a name can't contain '..': a..b",
            "!!!": "^N Can't create: no usable name in '!!!'",
            "x" * 65: "^N Can't create: a name is at most 64 characters: " + "x" * 65,
            "make me a todo app": "^N Ask Claude (a claude in a popup, holding the next space number)"
                                  " · ⌥⏎ folder make-me-a-todo-app",
        }
        for q, want in cases.items():
            self.assertEqual(plain(q)[1], want, q)
        # A bare a/b under an existing project is a folder there, never a clone.
        self.assertEqual(plain("cs35l/notes")[1].split()[1], "New")
        # Line 1 is enter: nothing to open keeps the popup, a match opens it.
        self.assertEqual(plain("zzz")[0], "⏎ no such folder · ^N creates it")
        self.assertEqual(plain("zzz", matches="2")[0], "⏎ open the highlighted folder")
        self.assertEqual(plain("~/code/projects/cs35l")[0], "⏎ Open ~/code/projects/cs35l")
        self.assertEqual(plain("set up a rust cli")[0], "⏎ Ask Claude: set up a rust cli")
        # A sentence beats fuzzy matches, unless the highlighted row IS its slug.
        self.assertEqual(plain("make me a todo app", matches="2", row="~/code/projects/todo")[0],
                         "⏎ Ask Claude: make me a todo app")
        self.assertEqual(plain("make me a todo app", matches="1", row="~/x/make-me-a-todo-app")[0],
                         "⏎ open the highlighted folder")
        self.assertEqual(plain("zzz", mode="agent")[1], "^N Create a new project zzz in ~/code/projects · git init"
                         " · then a new claude tab there")
        # The agent the picker resolved (⌘⇧E x's SPACE_LAUNCH, or the
        # default; picker_binds' SPACE_ASK_AGENT for a sentence): named.
        self.assertEqual(plain("zzz", mode="agent", SPACE_LAUNCH="codex")[1],
                         "^N Create a new project zzz in ~/code/projects · git init · then a new codex tab there")
        self.assertEqual(plain("set up a rust cli", SPACE_ASK_AGENT="codex")[0], "⏎ Ask codex: set up a rust cli")
        self.assertEqual(plain("make me a todo app", SPACE_ASK_AGENT="codex")[1],
                         "^N Ask codex (a codex in a popup, holding the next space number) · ⌥⏎ folder make-me-a-todo-app")
        # Colour: the verb bold and green, the name bold, the place dim.
        raw = self.hint("newapp").splitlines()[1]
        self.assertIn("\x1b[1;38;2;166;227;161mCreate\x1b[0m", raw)
        self.assertIn("\x1b[1mnewapp\x1b[0m", raw)
        self.assertIn("\x1b[1;38;2;243;139;168mCan't create", self.hint("nope/x/y"))
        # "sync catalog" only when the catalog's repo is there and the option is on.
        repo = os.path.join(self.projects, "mackhaymond.co")
        os.makedirs(repo)
        Path(repo, "package.json").write_text("{}")
        self.assertTrue(plain("newapp")[1].endswith("· git init · sync catalog"))
        self.assertTrue(plain("gh:owner/repo")[1].endswith("· sync catalog"))
        self.assertFalse(plain("newapp", cat="off")[1].endswith("sync catalog"))
        self.assertFalse(plain("cs35l/assign4")[1].endswith("sync catalog"))      # not a direct child
        # A folder that already has a space: its name.
        self.assertEqual(plain("/usr")[1], "^N Open space zed (/usr exists)")
        self.assertEqual(plain("~")[1], "^N Open space main (~ exists)")

    def test_is_english_heuristic(self):
        table = {
            # requests
            "make me a todo app": True, "clone my dotfiles": True, "set up a rust cli": True,
            "make foo": True, "set up foo": True, "spin up a server": True, "build me a cli": True,
            "start a new blog": True, "new rust cli": True, "rust cli with clap": True, "My Cool App Idea": True,
            # names: two-word nouns, a non-verb start, one word, paths, URLs
            "set theory": False, "build tools": False, "new project": False, "start page": False,
            "data structures notes": False, "add ons": False, "set up": False, "my project": False,
            "foo": False, "owner/repo": False, "cs35l/assign4": False,
            "~/code/a b c d": False, "./x y z w": False, "https://x.com/a b c d": False, "": False, "   ": False,
        }
        for q, want in table.items():
            self.assertEqual(self.run_sh("is-english", q).returncode == 0, want, q)

    def test_enter_never_creates_and_ctrl_n_does(self):
        def key(which, q, matches="0", mode="space", row=""):
            r = self.run_sh(which, mode, self.client, q, row, FZF_MATCH_COUNT=matches)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.strip()
        ask = f"become:bash {SCRIPT} ask-claude {self.client} {{q}} >&2"
        self.assertEqual(key("enter-key", "zzz", matches="1"), "accept")              # a row: open it
        self.assertEqual(key("enter-key", "zzz"), "")                                   # nothing: stay
        self.assertEqual(key("enter-key", "~/code"), "accept")                          # a typed folder
        self.assertEqual(key("enter-key", "make a new app"), ask)
        # A sentence wins over fuzzy matches, unless the row is exactly its slug
        # (⌥N rows are ~-paths; pick-tab rows "KEY<TAB>label").
        self.assertEqual(key("enter-key", "make a new app", matches="3", row="~/code/projects/app"), ask)
        self.assertEqual(key("enter-key", "make a new app", matches="1", row="~/code/make-a-new-app"), "accept")
        self.assertEqual(key("enter-key", "make a new app", matches="1",
                             row="d:/x/make-a-new-app\t~/x/make-a-new-app"), "accept")
        self.assertEqual(key("enter-key", "make a new app", matches="1",
                             row="s:4\t⌘4  make-a-new-app  ~/q"), "accept")
        self.assertEqual(key("new-key", "zzz", mode="agent"),
                         f"become:bash {SCRIPT} create {{q}} {self.client} agent >&2")
        self.assertEqual(key("new-key", "nope/x/y"), "")                                # refused: stay
        self.assertEqual(key("new-key", "make a new app"), ask)
        # ⌥⏎: a folder named after the text, sentence or not.
        self.assertEqual(key("alt-key", "data structures notes extra"),
                         f"become:bash {SCRIPT} create --name {{q}} {self.client} space >&2")
        self.assertEqual(key("alt-key", "!!!"), "")
        self.assertFalse(os.path.exists(os.path.join(self.projects, "zzz")))

    def test_alt_enter_makes_a_folder_from_a_sentence(self):
        r = self.run_sh("create", "--name", "make me a todo app", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.projects, "make-me-a-todo-app")
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"make-me-a-todo-app|{d}")
        self.assertTrue(os.path.isdir(os.path.join(d, ".git")))
        # --name never clones or follows a path.
        r = self.run_sh("create", "--name", "gh:a/b", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(os.path.join(self.projects, "ghab")))

    @unittest.skipUnless(shutil.which("fzf"), "fzf not installed")
    def test_option_n_popup_enter_stays_ctrl_n_creates(self):
        self.key("M-n")                                                                # ⌥N
        self.fzf_up()
        os.write(self.fd, b"e2eproj")
        time.sleep(0.6)
        os.write(self.fd, b"\r")                                                       # nothing matches: stays
        time.sleep(0.8)
        self.assertEqual(self.on("#{session_name}"), "main")
        self.assertFalse(os.path.exists(os.path.join(self.projects, "e2eproj")))
        os.write(self.fd, b"\x0e")                                                     # ^N
        self.wait(lambda: self.on("#{session_name}"), "e2eproj", timeout=8)
        self.assertTrue(os.path.isdir(os.path.join(self.projects, "e2eproj", ".git")))

    @unittest.skipUnless(shutil.which("fzf"), "fzf not installed")
    def test_a_sentence_in_the_popup_opens_a_pending_claude_in_a_new_popup(self):
        self.key("C-b", "C-t")                                                         # ⌘⇧T: the same
        self.fzf_up()
        os.write(self.fd, b"make me a todo app")
        time.sleep(0.6)
        os.write(self.fd, b"\r")
        self.wait(lambda: len(self.nested()), 1, timeout=8)                           # the claude popup
        wid = self.t("list-windows", "-t", "=pending", "-F", "#{window_id}")
        self.assertEqual(self.wopt(wid, "@pending_request"), "make me a todo app")
        self.assertTrue(self.autostart(wid).startswith("claude "))                     # the recorder, not claude
        self.t("send-keys", "-K", "-c", self.nested()[0], "M-n")
        self.wait(lambda: self.nested(), [], timeout=6)
        self.assertEqual(self.on("#{session_name}"), "main")

    # -- create -------------------------------------------------------------------
    def test_create_a_project_git_inits_adds_zoxide_and_opens_its_space(self):
        r = self.run_sh("create", "My App", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.projects, "My-App")
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"My-App|{d}")
        self.assertEqual(os.listdir(d), [".git"])                                       # no README, no stubs
        git = lambda *a: subprocess.run(["git", "-C", d, *a], capture_output=True, text=True)
        self.assertEqual(git("symbolic-ref", "HEAD").stdout.strip(), "refs/heads/main")
        self.assertNotEqual(git("rev-parse", "--verify", "HEAD").returncode, 0)         # no commit
        self.assertEqual(Path(self.zlog).read_text().split(), ["add", "--", d])
        self.wait(lambda: self.index_of("My-App"), "3")

    def test_create_a_folder_inside_a_project_names_its_space_parent_basename(self):
        r = self.run_sh("create", "cs35l/assign4", self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.projects, "cs35l", "assign4")
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"cs35l-assign4|{d}")
        self.assertEqual(os.listdir(d), [])                                             # not a project: no git
        # . is the popup's folder (the tab's).
        r = self.run_sh("create", "./notes", self.client, cwd=d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}"), "assign4-notes")
        # Opening an existing nested folder names it the same way.
        os.makedirs(os.path.join(self.projects, "cs35l", "assign5"))
        self.run_sh("open-dir", os.path.join(self.projects, "cs35l", "assign5"), self.client)
        self.wait(lambda: self.on("#{session_name}"), "cs35l-assign5")

    def test_create_refuses_a_missing_parent_and_bad_names(self):
        here = self.on()
        for q in ("nope/x/y", ".hidden", "a..b", "-x", "!!!", "y" * 65, "~bob/x"):
            r = self.run_sh("create", q, self.client)
            self.assertNotEqual(r.returncode, 0, q)
        self.assertEqual(sorted(os.listdir(self.projects)), ["cs35l"])
        self.assertFalse(os.path.exists(os.path.join(self.projects, "nope")))
        self.assertEqual(self.on(), here)
        self.wait(lambda: any(k == "warn" and "can't create" in t for k, _, t, *x in self.said()), True)
        self.assertFalse(os.path.exists(self.zlog))

    def test_the_popup_says_opening_while_a_space_is_made(self):
        d = os.path.join(self.projects, "Foo")
        os.makedirs(d)
        for args in (("open-dir", d, self.client), ("new-tab", "shell", d, self.client)):
            # A terminal for stderr, as the popup's.
            m, s = pty.openpty()
            try:
                r = subprocess.run(["bash", str(SCRIPT), *args], stdout=subprocess.PIPE, stderr=s, timeout=20,
                                   env=dict(self.script_env(), HOME=self.home, PATH=self.bin + os.pathsep + self.env["PATH"]))
                self.assertEqual((r.returncode, r.stdout), (0, b""))
                self.assertIn("opening Foo…", os.read(m, 4096).decode())
            finally:
                os.close(m)
                os.close(s)
            self.wait(lambda: self.on("#{session_name}"), "Foo")

    def test_create_on_an_existing_folder_just_opens_it(self):
        d = os.path.join(self.projects, "Foo")
        os.makedirs(d)
        r = self.run_sh("create", "foo", self.client)                                  # another case
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"Foo|{d}")
        self.assertEqual(os.listdir(d), [])                                             # no git init
        self.assertFalse(os.path.exists(self.zlog))                                     # nothing new
        self.run_sh("create", "Foo", self.client)
        self.assertEqual(self.t("list-sessions", "-F", "#{session_path}").split().count(d), 1)

    def test_create_clones_a_url_and_a_failed_clone_leaves_nothing(self):
        src = os.path.join(self.tmp, "src")
        g = lambda *a, cwd=src: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *a], cwd=cwd,
                                                capture_output=True, text=True, env=dict(self.env, HOME=self.home))
        os.mkdir(src)
        g("init", "-q", "-b", "main")
        Path(src, "README").write_text("hi\n")
        g("add", "README")
        g("commit", "-q", "-m", "one")
        bare = os.path.join(self.tmp, "remote.git")
        g("clone", "-q", "--bare", src, bare, cwd=self.tmp)
        r = self.run_sh("create", "file://" + bare, self.client, GIT_CONFIG_NOSYSTEM="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.projects, "remote")
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"remote|{d}")
        self.assertEqual(Path(d, "README").read_text(), "hi\n")
        # git's own progress reaches the popup's terminal, and then nothing
        # more is said here: "opening" is for a terminal only.
        self.assertIn("cloning file://", r.stderr)
        self.assertIn("Cloning into", r.stderr)
        self.assertNotIn("opening", r.stderr)
        self.assertEqual(Path(self.zlog).read_text().split(), ["add", "--", d])
        r = self.run_sh("create", "file://" + os.path.join(self.tmp, "missing.git"), self.client)
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(os.path.exists(os.path.join(self.projects, "missing")))
        # git's own reason (its fatal: line), and no temp folder left behind.
        self.wait(lambda: any(k == "error" and "clone of" in t and "fatal:" in t
                              for k, _, t, *x in self.said()), True)
        self.assertEqual(sorted(os.listdir(self.projects)), ["cs35l", "remote"])
        # A clone whose target appeared meanwhile never replaces or deletes it:
        # the existing folder is opened.
        Path(d, "mine").write_text("keep\n")
        r = self.run_sh("create", "file://" + bare, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Path(d, "mine").read_text(), "keep\n")
        self.assertEqual(sorted(os.listdir(self.projects)), ["cs35l", "remote"])

    def test_an_interrupted_clone_leaves_no_temp_folder(self):
        # ^C in the popup on a slow clone: SIGINT to git and space.sh at once.
        slow = os.path.join(self.tmp, "slowbin")
        os.mkdir(slow)
        g = Path(slow, "git")
        g.write_text('#!/bin/sh\n[ "$1" = clone ] || exit 1\n'
                     'for a; do t="$a"; done\nmkdir -p "$t/.git" && echo partial > "$t/x"\nexec sleep 30\n')
        g.chmod(0o755)
        e = dict(self.script_env(), HOME=self.home, PATH=os.pathsep.join([slow, self.bin, self.env["PATH"]]))
        p = subprocess.Popen(["bash", str(SCRIPT), "create", "https://example.com/u/slowrepo.git", self.client],
                             env=e, cwd=self.home, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True)
        self.addCleanup(lambda: p.poll() is None and os.killpg(p.pid, signal.SIGKILL))
        self.wait(lambda: any(n.startswith(".slowrepo.clone-") for n in os.listdir(self.projects)), True)
        os.killpg(p.pid, signal.SIGINT)
        p.wait(timeout=10)
        self.assertEqual(sorted(os.listdir(self.projects)), ["cs35l"])

    def test_create_from_pick_tab_opens_the_tab_there(self):
        r = self.run_sh("create", "tabproj", self.client, "agent")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.on("#{session_name}"), "tabproj")
        rows = self.t("list-windows", "-t", "=tabproj", "-F", "#{window_id}|#{?#{@agent_state},a,s}|#{@space_home}")
        wins = [r.split("|") for r in rows.splitlines()]
        self.assertEqual([(k, h) for _, k, h in wins], [("s", "1"), ("a", "")])          # home + the claude tab
        self.assertEqual(self.autostart(wins[1][0]), "claude")
        self.assertEqual(self.on("#{window_id}"), wins[1][0])

    def test_projects_symlink_is_one_folder(self):
        x = os.path.join(self.projects, "x")
        os.mkdir(x)
        via = os.path.join(self.home, "projects", "x")
        self.run_sh("open-dir", via, self.client)
        self.wait(lambda: self.on("#{session_name}|#{session_path}"), f"x|{x}")
        sessions = self.t("list-sessions", "-F", "#{session_id}")
        self.run_sh("open-dir", x, self.client)
        self.run_sh("new-tab", "shell", via, self.client)
        self.assertEqual(self.t("list-sessions", "-F", "#{session_id}"), sessions)       # reused, never x-2
        # The pickers' candidates: one row however zoxide spells it.
        Path(self.zlist).write_text(f"{via}\n{x}\n{self.home}/projects\n{self.projects}\n")
        r = self.run_sh("candidates", x)
        self.assertEqual(r.stdout.split(), [x, self.projects])

    def test_catalog_sync_never_runs_with_the_option_off(self):
        repo = os.path.join(self.projects, "mackhaymond.co")
        os.makedirs(repo)
        marker = os.path.join(self.tmp, "catalog-ran")
        Path(repo, "package.json").write_text(
            '{"name": "fake", "private": true, "scripts": {"catalog:sync": "echo ran > %s"}}' % marker)
        state = os.path.join(self.env["XDG_STATE_HOME"], "tmux-spaces")
        self.assertEqual(self.run_sh("create", "offproj", self.client).returncode, 0)
        time.sleep(1.0)
        self.assertFalse(os.path.exists(marker))
        self.assertFalse(os.path.exists(os.path.join(state, "catalog-sync.log")))
        if not shutil.which("npm"):
            return
        # On: one background run, in the (fake) catalog repo, logged.
        self.t("set", "-g", "@space_catalog_sync", "on")
        self.assertEqual(self.run_sh("create", "onproj", self.client).returncode, 0)
        self.wait(lambda: os.path.exists(marker), True, timeout=20)
        self.wait(lambda: os.path.exists(os.path.join(state, "catalog-sync.lock")), False, timeout=10)
        self.assertIn("catalog:sync", Path(state, "catalog-sync.log").read_text())
        # A lock whose owner is alive: the run is left to it (the mark stays);
        # one whose owner is dead is taken over.
        os.remove(marker)
        lock = os.path.join(state, "catalog-sync.lock")
        os.mkdir(lock)
        Path(lock, "pid").write_text(f"{os.getpid()}\n")
        r = self.run_sh("catalog-sync", self.client, repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(marker))
        self.assertTrue(os.path.exists(os.path.join(state, "catalog-sync.pending")))
        dead = subprocess.Popen(["true"])
        dead.wait()
        Path(lock, "pid").write_text(f"{dead.pid}\n")
        r = self.run_sh("catalog-sync", self.client, repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.exists(marker))
        self.assertFalse(os.path.exists(lock))

    def test_registry_lock_breaks_a_stale_lock_and_keeps_a_fresh_one(self):
        lock = self.registry + ".lock"

        def drain():   # the server's own syncs (setUp's, and any the sync below set off) are done
            self.wait(self.syncs_running, False, timeout=10)
            self.wait(lambda: os.path.exists(lock), False, timeout=10)
        drain()
        # A live holder's lock: a waiter (past its first break check) leaves
        # it alone, and gets it once the holder lets go.
        os.mkdir(lock)
        Path(lock, "owner").write_text("live\n")
        p = subprocess.Popen(["bash", str(SCRIPT), "sync"], env=self.script_env(),
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: p.poll() is None and p.kill())
        time.sleep(1.5)
        self.assertEqual(Path(lock, "owner").read_text(), "live\n")
        self.assertEqual([f for f in os.listdir(self.tmp) if ".lock.stale." in f], [])
        shutil.rmtree(lock)
        self.assertEqual(p.wait(timeout=15), 0)
        drain()
        # A crashed holder's (older than 15 s): broken, and the sync runs.
        os.mkdir(lock)
        Path(lock, "owner").write_text("dead\n")
        os.utime(lock, (time.time() - 60, time.time() - 60))
        t0 = time.time()
        self.assertEqual(self.script("sync").returncode, 0)
        self.assertLess(time.time() - t0, 8)
        self.assertFalse(os.path.exists(lock))
        self.assertEqual([f for f in os.listdir(self.tmp) if ".lock.stale." in f], [])

    @unittest.skipUnless(shutil.which("npm"), "npm not installed")
    def test_catalog_sync_toast_follows_the_last_run(self):
        # The first run fails and leaves a pending mark (a creation while it
        # ran); the second, in the same lock hold, works: no failure toast.
        repo = os.path.join(self.projects, "mackhaymond.co")
        os.makedirs(repo)
        state = os.path.join(self.env["XDG_STATE_HOME"], "tmux-spaces")
        once = os.path.join(self.tmp, "failed-once")
        Path(repo, "sync.sh").write_text(
            f'[ -e "{once}" ] && exit 0\n: > "{once}"; : > "{state}/catalog-sync.pending"; exit 1\n')
        Path(repo, "package.json").write_text(
            '{"name": "fake", "private": true, "scripts": {"catalog:sync": "sh sync.sh"}}')
        r = self.run_sh("catalog-sync", self.client, repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.exists(once))
        self.assertEqual(Path(state, "catalog-sync.log").read_text().count("== "), 2)   # both ran
        self.assertFalse([s for s in self.said() if "catalog sync failed" in " ".join(s)])

    # -- pending spaces ---------------------------------------------------------------
    def ask(self, text="make me a todo app"):
        r = self.run_sh("ask-claude", "--no-popup", self.client, text)
        self.assertEqual(r.returncode, 0, r.stderr)
        wid = r.stdout.strip()
        self.assertRegex(wid, r"^@\d+$")
        return wid

    def wopt(self, wid, opt):
        return self.t("display", "-t", wid, "-p", "#{" + opt + "}")

    def open_popup(self, wid):
        """pending-open for real: display-popup waits until its popup closes,
        so it runs in the background (killed at teardown if still up)."""
        e = dict(self.script_env(), HOME=self.home, PATH=self.bin + os.pathsep + self.env["PATH"])
        p = subprocess.Popen(["bash", str(SCRIPT), "pending-open", wid, self.client], env=e, cwd=self.home,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: p.poll() is None and p.kill())
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        return p

    def nested(self):
        """Clients attached to the pending session (a pending popup's)."""
        rows = self.t("list-clients", "-F", "#{client_name}|#{session_name}").splitlines()
        return [r.split("|")[0] for r in rows if r.split("|")[1] == "pending"]

    def test_ask_claude_holds_the_next_space_number(self):
        wid = self.ask()
        self.assertEqual(self.wopt(wid, "session_name"), "pending")
        self.wait(lambda: self.sopt("pending", "@space_hidden"), "1")
        self.assertEqual(self.wopt(wid, "@agent_state"), "idle")                      # an agent from birth
        self.assertEqual(self.wopt(wid, "@pending_request"), "make me a todo app")
        self.assertEqual(self.wopt(wid, "@pending_client"), self.client)
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")                       # main 1, zed 2
        self.assertRegex(self.wopt(wid, "@pending_color"), r"^#[0-9a-f]{6}$")
        self.assertIn(f"pending:{wid}", self.registry_names())
        self.assertEqual(self.wopt(wid, "pane_current_path"), os.path.realpath(self.home))
        auto = self.autostart(wid)
        self.assertTrue(auto.startswith('claude "$(bash '), auto)                      # claude, never run here
        self.assertIn("pending-prompt", auto)
        pane = self.wopt(wid, "pane_id")
        prompt = self.run_sh("pending-prompt", pane).stdout
        self.assertIn("«make me a todo app»", prompt)
        self.assertIn(f"space.sh adopt-pending {wid} <dir>", prompt)
        self.assertIn(f"as space 3", prompt)
        self.assertIn(self.client, prompt)
        # A space made meanwhile goes after it.
        other = os.path.join(self.home_dir, "other")
        os.mkdir(other)
        self.run_sh("open-dir", other, self.client)
        self.wait(lambda: self.index_of("other"), "4")
        self.assertEqual(self.wopt(wid, "@pending_space"), "3")

    def test_ask_starts_spacelaunch_else_the_default_agent(self):
        # SPACE_LAUNCH=codex (⌘⇧E x's picker, route --agent): a codex holds
        # the number, its line from agent-launch.sh's prompt column, born
        # codex. @agent_default codex does the same with no SPACE_LAUNCH; a
        # hookless SPACE_LAUNCH (aider) falls back to the default (claude).
        # (The default must be installed: a codex stub on the PATH.)
        # agent-launch.sh: this checkout's (spaces.conf's default is the
        # installed copy).
        Path(self.bin, "codex").write_text("#!/bin/sh\nexit 0\n")
        os.chmod(os.path.join(self.bin, "codex"), 0o755)
        self.t("set", "-g", "@launch_sh", "bash %s" % (HERE / "scripts" / "executable_agent-launch.sh"))
        codex_home = os.path.join(self.tmp, "codex-home")       # logged in
        os.makedirs(codex_home)
        Path(codex_home, "auth.json").write_text("{}")
        for env, opt, want in (({"SPACE_LAUNCH": "codex"}, None, "codex"), ({}, "codex", "codex"),
                               ({"SPACE_LAUNCH": "aider"}, "", "claude")):
            if opt is not None:
                self.t("set", "-g", "@agent_default", opt)
            r = self.run_sh("ask-claude", "--no-popup", self.client, "make me a todo app", CODEX_HOME=codex_home, **env)
            self.assertEqual(r.returncode, 0, r.stderr)
            wid = r.stdout.strip()
            auto = self.autostart(wid)
            if want == "codex":
                self.assertTrue(auto.startswith('codex -- "$(bash '), auto)
            else:
                self.assertTrue(auto.startswith('claude "$(bash '), auto)
            self.assertIn("pending-prompt", auto)
            self.assertTrue(auto.endswith("&& exit"), auto)
            self.wait(lambda: self.wopt(wid, "@agent_kind"), want)

    def test_pending_popup_argv_and_hiding_it_keeps_claude(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        r = self.run_sh("pending-open", "--print", wid, self.client)
        self.assertEqual(r.returncode, 0, r.stderr)
        argv = r.stdout.splitlines()
        self.assertEqual(argv[:9], ["display-popup", "-c", self.client, "-E", "-w", "70%", "-h", "60%", "-x"])
        self.assertEqual(argv[9], "#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}")
        self.assertEqual(argv[10:13], ["-d", self.home, "-T"])
        self.assertIn("space 3", argv[13])
        self.assertEqual(argv[14], f"bash {SCRIPT} popup-attach {wid} {self.client} {self.path}")
        self.assertEqual(self.nested(), [])
        # Open for real: a second client, on that window, a known viewer;
        # Option-N in it detaches.
        popup = self.open_popup(wid)
        inner = self.nested()[0]
        self.wait(lambda: self.t("list-clients", "-F", "#{client_name}|#{window_id}").count(f"{inner}|{wid}"), 1)
        self.assertEqual(self.t("show", "-gqv", "@pending_viewers"), f"{inner}>{self.client}")   # (padded with spaces)
        self.t("send-keys", "-K", "-c", inner, "M-n")
        self.wait(lambda: self.nested(), [], timeout=6)
        self.wait(lambda: popup.poll() is not None, True)                             # the popup closed
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")
        self.assertEqual(self.wopt(wid, "window_id"), wid)                            # claude still there
        self.assertEqual(self.wopt(wid, "@pending_space"), "3")
        self.assertIn(f"pending:{wid}", self.registry_names())

    def test_leaving_pending_from_inside_the_popup_takes_the_outer_client(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        popup = self.open_popup(wid)
        inner = self.nested()[0]
        # ⌥W x / ⌘N inside the popup: the nested client switches away...
        self.t("switch-client", "-c", inner, "-t", "zed")
        # ...so the popup closes and the real client goes there instead.
        self.wait(lambda: popup.poll() is not None, True, timeout=6)
        self.wait(lambda: self.on("#{session_name}"), "zed")
        self.assertEqual(self.wopt(wid, "@pending_space"), "3")                      # claude still pending

    def test_option_n_never_detaches_a_real_client_in_pending(self):
        wid = self.ask()
        self.t("switch-client", "-c", self.client, "-t", wid)
        self.wait(lambda: self.on("#{session_name}"), "pending")
        self.key("M-n")                                                                # the picker, not a detach
        time.sleep(0.8)
        self.assertIn(self.client, self.t("list-clients", "-F", "#{client_name}").split())
        os.write(self.fd, b"\x1b")                                                     # close the picker

    def test_a_stale_viewer_token_never_detaches_a_real_client(self):
        # A token left by a popup that died before its del, naming the tty a
        # real client got next: a space switch must not detach that client.
        self.t("set", "-g", "@pending_viewers", f" {self.client}>/dev/no-such-outer ")
        self.t("switch-client", "-c", self.client, "-t", "zed")
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")              # dropped
        self.assertIn(self.client, self.t("list-clients", "-F", "#{client_name}").split())
        self.assertEqual(self.on("#{session_name}"), "zed")

    def test_a_stale_viewer_token_is_dropped_when_its_client_goes_to_pending(self):
        # The same stale token, but the real client switches into `pending`:
        # it is dropped there too, so a later Option-N cannot detach it.
        wid = self.ask()
        self.t("set", "-g", "@pending_viewers", f" {self.client}>/dev/no-such-outer ")
        self.t("switch-client", "-c", self.client, "-t", wid)
        self.wait(lambda: self.on("#{session_name}"), "pending")
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")              # dropped
        self.assertIn(self.client, self.t("list-clients", "-F", "#{client_name}").split())

    def test_any_switch_prunes_a_token_whose_popup_was_killed(self):
        # A popup SIGKILLed (no EXIT trap): its token names a tty that never
        # comes back and an outer client that is gone. The next switch of any
        # client drops it, so @pending_viewers is unset again.
        self.t("set", "-g", "@pending_viewers", " /dev/gone1>/dev/gone2 ")
        self.t("switch-client", "-c", self.client, "-t", "zed")
        self.wait(lambda: self.t("show", "-gv", "@pending_viewers", check=False), "")
        self.assertEqual(self.on("#{session_name}"), "zed")

    def test_option_n_never_detaches_a_real_client_holding_a_stale_token(self):
        # A stale token naming the tty a new real client got: Option-N before
        # any switch opens the picker, never detaches that client.
        self.t("set", "-g", "@pending_viewers", f" {self.client}>/dev/no-such-outer ")
        self.key("M-n")
        time.sleep(0.8)
        self.assertIn(self.client, self.t("list-clients", "-F", "#{client_name}").split())
        os.write(self.fd, b"\x1b")                                                     # close the picker

    def test_a_popup_killed_with_its_outer_client_drops_its_token(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        popup = self.open_popup(wid)
        inner = self.nested()[0]
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), f"{inner}>{self.client}")
        self.t("detach-client", "-t", self.client)                                     # its tab closed
        self.wait(lambda: popup.poll() is not None, True, timeout=6)
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")
        self.assertEqual(self.wopt(wid, "@pending_space"), "3")                      # claude still pending

    def test_viewers_prune_drops_dead_tokens_only(self):
        self.t("set", "-g", "@pending_viewers",
               f" /dev/gone1>/dev/gone2 {self.client}>{self.client} /dev/notyet>{self.client} ")
        self.assertEqual(self.run_sh("viewers-prune").returncode, 0)
        # outer gone: dropped; nested a client but not a popup's: dropped; a
        # popup between its add and its attach (not a client yet): kept.
        self.assertEqual(self.t("show", "-gqv", "@pending_viewers"), f"/dev/notyet>{self.client}")
        self.t("set", "-g", "@pending_viewers", " /dev/gone1>/dev/gone2 ")
        self.run_sh("viewers-prune")
        self.assertEqual(self.t("show", "-gv", "@pending_viewers", check=False), "")  # unset

    def test_a_pinned_pending_claude_opens_by_its_pin_digit(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        self.t("set", "-w", "-t", wid, "@agent_pinned", "1")
        self.t("set", "-w", "-t", wid, "@pin_key", "1")
        self.key("M-w", "1")                                                           # ⌥W 1
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        self.assertEqual(self.on("#{session_name}"), "main")
        self.assertNotIn(["warn", self.client, "no pin 1"], self.said())

    def test_needs_you_jump_opens_a_pending_claude_in_its_popup(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        self.t("set", "-w", "-t", wid, "@agent_state", "needs-input")
        jump = HERE / "scripts" / "executable_agent-jump.sh"
        # agent-jump asks agent-status, which it finds under $HOME: this HOME is
        # the test's own, so name the real binary.
        import test_agent_tab_publish as tab_publish
        if not tab_publish.HAVE_AS:
            self.skipTest("a built agent-status is required (%s)" % tab_publish.AGENT_STATUS)
        run = lambda *a: subprocess.run(["bash", str(jump), *a],
                                        env=dict(self.script_env(), HOME=self.home,
                                                 AGENT_STATUS_BIN=str(tab_publish.AGENT_STATUS)),
                                        capture_output=True, text=True, timeout=20)
        self.assertIn(wid, run("list").stdout)                                         # still in NEEDS YOU
        self.assertEqual(run("next", self.client).returncode, 0)
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        self.assertEqual(self.on("#{session_name}"), "main")                          # never INTO pending
        self.t("send-keys", "-K", "-c", self.nested()[0], "M-n")
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")
        self.assertEqual(run("goto", self.client, wid).returncode, 0)
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        self.assertEqual(self.on("#{session_name}"), "main")

    def test_a_trailing_semicolon_in_a_request_is_kept(self):
        wid = self.ask("make me a todo app;")
        self.assertEqual(self.wopt(wid, "@pending_request"), "make me a todo app;")

    def test_a_popup_that_cannot_open_says_where_claude_is(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        r = self.run_sh("pending-popup", wid, "/dev/no-such-client", "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("claude is working on space 3 — ⌘3 to open", [t for k, c, t, *x in self.said()])

    def test_cmd_n_on_a_pending_number_reopens_its_popup(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        self.key("C-b", "3")                                                           # ⌘3
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        self.t("send-keys", "-K", "-c", self.nested()[0], "M-n")
        self.wait(lambda: self.nested(), [], timeout=6)
        self.wait(lambda: self.t("show", "-gqv", "@pending_viewers"), "")              # popup gone
        self.key("C-b", "8")                                                           # nothing there
        self.wait(lambda: ["warn", self.client, "no space 8"] in self.said(), True)
        # Its ⌥W letter (the sidebar gives it one) opens the popup as well.
        self.t("set", "-w", "-t", wid, "@agent_key", "q")
        self.key("M-w", "q")
        self.wait(lambda: len(self.nested()), 1, timeout=6)
        self.assertEqual(self.on("#{session_name}"), "main")                          # the client stays put

    def test_adopt_pending_lands_the_space_at_its_number_and_moves_claude(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        other = os.path.join(self.home_dir, "other")
        os.mkdir(other)
        self.run_sh("open-dir", other, self.client)
        self.wait(lambda: self.index_of("other"), "4")
        here = self.on()
        d = os.path.join(self.projects, "todo")
        os.mkdir(d)
        r = self.run_sh("adopt-pending", wid, d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), f"space 3: todo ({d})")
        self.wait(lambda: self.index_of("todo"), "3")
        self.assertEqual(self.index_of("other"), "4")
        self.assertEqual(self.wopt(wid, "session_name"), "todo")
        self.assertEqual(self.wopt(wid, "@pending_space") + self.wopt(wid, "@pending_request"), "")
        rows = self.t("list-windows", "-t", "=todo", "-F", "#{window_id}|#{@space_home}")
        wins = [r.split("|") for r in rows.splitlines()]
        self.assertEqual([h for _, h in wins], ["1", ""])                              # home, then claude
        self.assertEqual(wins[1][0], wid)
        self.assertNotIn(f"pending:{wid}", self.registry_names())
        self.assertEqual(self.registry_names().index("todo"), self.registry_names().index("other") - 1)
        self.assertEqual(self.on(), here)                                              # no popup: no switch
        self.wait(lambda: ["ok", self.client, "space 3 ready: todo"] in self.said(), True)
        self.assertNotEqual(self.run_sh("adopt-pending", wid, d).returncode, 0)        # not pending any more
        # claude stays in ~ (where it was born): CMD+T / CMD+R on its tab open
        # in the project, not ~ (Mack, 2026-10-27).
        born = self.wopt(wid, "pane_current_path")
        self.assertNotEqual(born, d)
        self.assertEqual(self.wopt(wid, "@tab_cwd_from"), born)
        self.t("switch-client", "-c", self.client, "-t", wid)
        for k in ("c", "k"):
            self.t("select-window", "-t", wid)
            self.wait(lambda: self.on("#{window_id}"), wid)
            self.key("C-b", k)
            self.wait(lambda: self.on("#{window_id}") != wid and self.on("#{pane_current_path}"), d)
        # Once its pane leaves that folder, the pane's own folder wins again.
        self.t("set", "-w", "-t", wid, "@tab_cwd_from", "/nowhere")
        self.t("select-window", "-t", wid)
        self.wait(lambda: self.on("#{window_id}"), wid)
        self.key("C-b", "c")
        self.wait(lambda: self.on("#{window_id}") != wid and self.on("#{pane_current_path}"), born)

    def test_adopt_pending_never_shows_its_number_twice(self):
        # The sidebar draws a space for a session with @space_index N and one
        # for a pending window with @pending_space N: never both at once. A
        # tmux stand-in for adopt-pending and every sync it sets off snapshots
        # both (s<index> per visible session, w<number> per window) after each
        # of their tmux calls.
        snaps = os.path.join(self.tmp, "snaps.log")
        wrap = os.path.join(self.tmp, "tmux-snap")
        Path(wrap).write_text(
            "#!/bin/sh\n"
            f'"{TMUX}" "$@"; rc=$?\n'
            f"s=$('{TMUX}' list-sessions -F '#{{?#{{@space_hidden}},,s#{{@space_index}}}}' \\; "
            f"list-windows -a -F 'w#{{@pending_space}}' 2>/dev/null | tr '\\n' ' ')\n"
            f"printf '%s\\n' \"$s\" >> '{snaps}'\n"
            "exit $rc\n")
        os.chmod(wrap, 0o755)
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        self.t("set", "-g", "@space_sh", f"SPACE_TMUX_BIN={wrap} bash {SCRIPT}")      # the syncs too
        d = os.path.join(self.projects, "todo")
        os.mkdir(d)
        r = self.run_sh("adopt-pending", wid, d, SPACE_TMUX_BIN=wrap)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: self.wopt(wid, "session_name"), "todo")
        self.wait(self.syncs_running, False, timeout=10)                             # every sync it set off
        self.t("set", "-g", "@space_sh", f"bash {SCRIPT}")
        snap = [(set(w[1:] for w in l.split() if w[:1] == "s" and w[1:]), set(w[1:] for w in l.split() if w[:1] == "w" and w[1:]))
                for l in Path(snaps).read_text().splitlines()]
        self.assertIn(({"1", "2"}, {"3"}), snap)                                     # held,
        self.assertIn(({"1", "2", "3"}, set()), snap)                                # then a space
        for spaces, held in snap:
            self.assertEqual(spaces & held, set(), snap)

    def test_adopt_pending_with_its_popup_open_takes_the_client_there(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        self.open_popup(wid)
        d = os.path.join(self.projects, "seen")
        os.mkdir(d)
        self.assertEqual(self.run_sh("adopt-pending", wid, d).returncode, 0)
        self.wait(lambda: self.nested(), [], timeout=6)                                # the popup closed
        self.wait(lambda: self.on("#{session_name}:#{window_id}"), f"seen:{wid}")
        # Reusing a space: it keeps its number, the reservation goes.
        wid2 = self.ask("clone the thing for zed")
        self.wait(lambda: self.wopt(wid2, "@pending_space"), "4")
        self.assertEqual(self.run_sh("adopt-pending", wid2, "/usr").returncode, 0)
        self.assertEqual(self.wopt(wid2, "session_name"), "zed")
        self.assertEqual(self.index_of("zed"), "2")
        self.assertNotIn(f"pending:{wid2}", self.registry_names())

    def test_a_claude_that_quits_while_pending_frees_its_number(self):
        wid = self.ask()
        self.wait(lambda: self.wopt(wid, "@pending_space"), "3")
        other = os.path.join(self.home_dir, "other")
        os.mkdir(other)
        self.run_sh("open-dir", other, self.client)
        self.wait(lambda: self.index_of("other"), "4")
        self.t("kill-window", "-t", wid)                                               # claude quit, shell exited
        self.wait(lambda: f"pending:{wid}" in self.registry_names(), False)
        self.wait(lambda: self.index_of("other"), "3")


# -- snoozed tabs bring their space back (docs/spaces.md) ----------------------
class ReviveBase(Server):
    """A space `proj` (and `zed`), real closed-tabs.sh / stash.sh / space.sh.

    The scripts run with HOME in the temp dir (nothing of the real ~ is read or
    written: stash.sh's log is STASH_LOG, its describe is off, ai-exec is a
    stub that fails, closed-tabs.sh's state is XDG_STATE_HOME), stash.sh and
    snooze.sh stand-ins where a script only notifies them, and the panes are a
    bare zsh (ZDOTDIR in the temp dir)."""

    def setUp(self):
        super().setUp()
        self.t("set-environment", "-g", "ZDOTDIR", self.tmp)
        self.t("set", "-g", "default-shell", "/bin/zsh")
        bin_ = Path(self.tmp, "bin")
        bin_.mkdir()
        (bin_ / "ai-exec").write_text("#!/bin/sh\nexit 1\n")             # describe never leaves
        (bin_ / "ai-exec").chmod(0o755)
        (bin_ / "python3").symlink_to(os.path.realpath(sys.executable))   # no pyenv shim with HOME here
        noop = Path(self.tmp, "noop.sh")
        noop.write_text("#!/bin/sh\nexit 0\n")
        noagent = Path(self.tmp, "closed-stub.sh")                        # stash.sh's: no agent anywhere
        noagent.write_text("#!/bin/sh\necho 'closed-tabs: not stashed — no agent in this pane' >&2\nexit 3\n")
        stash_self = Path(self.tmp, "stash-self")
        stash_self.write_text(f'#!/bin/sh\nexec bash "{STASH}" "$@"\n')
        stash_self.chmod(0o755)
        Path(self.tmp, "logs").mkdir()
        Path(self.tmp, "ard").mkdir()
        self.extra = dict(
            HOME=self.tmp, TMPDIR=self.tmp + "/", PATH=f"{bin_}:{self.env.get('PATH', '/usr/bin:/bin')}",
            NOTIFY_SH=os.path.join(self.tmp, "no-notify"), NOTIFY_TMUX="true",
            STASH_SH=str(noop), SNOOZE_SH=str(noop), CLOSED_TABS_SH=str(noagent), STASH_SELF=str(stash_self),
            STASH_LOG=os.path.join(self.tmp, "logs", "stash.log"), STASH_NO_DESCRIBE="1",
            TMUX_ASSISTANT_RESURRECT_DIR=os.path.join(self.tmp, "ard"))
        self.proj = os.path.realpath(os.path.join(self.tmp, "proj"))
        os.mkdir(self.proj)
        self.new_session("proj", self.proj)
        self.new_session("zed", "/usr")
        if self.flag == "on":
            for s in ("proj", "zed"):
                self.wait_home(s)
            self.wait(lambda: [r[0] for r in self.registered()], ["main", "proj", "zed"])

    def script_env(self):
        return dict(super().script_env(), **self.extra)

    def bare_env(self):
        """As launchd runs snooze.sh's wake-due: `env -i`, no TMUX, no locale;
        a `tmux` on PATH that reaches this server by its socket."""
        bare = Path(self.tmp, "bare-bin")
        bare.mkdir(exist_ok=True)
        (bare / "tmux").write_text(f'#!/bin/sh\nexec "{TMUX}" -S "{self.path}" "$@"\n')
        (bare / "tmux").chmod(0o755)
        env = {k: v for k, v in self.extra.items() if k != "PATH"}
        env.update(PATH=f"{bare}:{self.tmp}/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
                   XDG_STATE_HOME=self.env["XDG_STATE_HOME"])
        return ["env", "-i", *(f"{k}={v}" for k, v in env.items())]

    def run_sh(self, script, *args, rc=0, bare=False, shell="bash"):
        cmd = [shell, str(script), *args]
        r = subprocess.run([*self.bare_env(), *cmd] if bare else cmd, env=None if bare else self.script_env(),
                           capture_output=True, text=True, timeout=60)
        if rc is not None:
            self.assertEqual(r.returncode, rc, (args, r.stdout, r.stderr))
        return r.stdout

    def registered(self):
        try:
            return [l.split("\t") for l in Path(self.registry).read_text().splitlines()]
        except FileNotFoundError:
            return []

    def sessions(self):
        return self.t("list-sessions", "-F", "#{session_name}").split()

    def opt(self, target, name, w=True):
        return self.t("show", "-wqv" if w else "-qv", "-t", target, name)

    def entries(self):
        p = Path(self.env["XDG_STATE_HOME"], "tmux-closed-tabs", "history.jsonl")
        return [json.loads(l) for l in p.read_text().splitlines() if l.strip()] if p.exists() else []

    def tab(self, session="proj"):
        w = self.new_window(session)
        p = self.t("display", "-p", "-t", w, "#{pane_id}")
        self.wait(lambda: bool(self.t("capture-pane", "-p", "-t", p).strip()), True, timeout=10)
        return w, p

    def closed_entry(self, session="proj"):
        """A tab of SESSION closed through closed-tabs.sh, then snoozed."""
        _, p = self.tab(session)
        self.run_sh(CLOSED, "close", p)
        e = self.entries()[-1]
        self.run_sh(CLOSED, "snooze", str(int(time.time()) + 3600), e["id"])
        return e

    def close_space(self, name):
        sid = self.t("display", "-p", "-t", f"={name}:", "#{session_id}")
        r = self.script("close", sid, "")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.wait(lambda: name in self.sessions(), False)
        self.wait(lambda: name in [r[0] for r in self.registered()], False)

    def assert_revived(self, name, folder, color, index, tabs):
        """NAME is a visible space again: at FOLDER, in COLOR, numbered INDEX
        (the end), its home + dashboard in front, and TABS other windows."""
        self.assertEqual(self.sessions().count(name), 1, self.sessions())
        self.assertEqual(self.opt(f"={name}:", "@space_hidden", w=False), "")
        self.assertEqual(self.t("display", "-p", "-t", f"={name}:", "#{session_path}"), folder)
        home = self.wait_home(name)
        self.assertEqual(self.t("display", "-p", "-t", f"={name}:^", "#{window_id}"), home)
        self.wait(lambda: len(self.dash_panes(name)), 1)
        rows = self.t("list-windows", "-t", f"={name}", "-F", "#{window_id}").split()
        self.assertEqual(len(rows), 1 + tabs, rows)
        self.assertEqual(self.homes(name), [home])                            # no stray second shell
        self.wait(lambda: self.opt(f"={name}:", "@space_color", w=False), color)
        self.wait(lambda: self.opt(f"={name}:", "@space_index", w=False), index)
        self.assertEqual(self.registered()[-1], [name, folder, color])        # the end of the order


@unittest.skipUnless(TMUX and shutil.which("jq") and os.path.exists("/bin/zsh"), "tmux / jq / zsh missing")
class SnoozeRevivesItsSpace(ReviveBase):
    def test_a_snoozed_entry_wakes_into_its_closed_space_made_again_from_launchd(self):
        e = self.closed_entry()
        self.assertEqual((e["session"], e["space_dir"], e["space_color"]), ("proj", self.proj, "#cba6f7"))
        self.close_space("proj")
        # proj's colour goes to the next space: the revived one must get its
        # own back, not the usual pick (which would now be pink).
        self.new_session("n4", "/usr")
        self.wait(lambda: self.opt("=n4:", "@space_color", w=False), "#cba6f7")
        # space.sh refuses an empty $TMUX: the wake sets it for that call. And
        # macOS's bash 3.2 (closed-tabs.sh must stay 3.2-safe).
        out = self.run_sh(CLOSED, "wake", e["id"], bare=True, shell="/bin/bash")
        self.assertTrue(out.endswith("\tproj\n"), out)
        self.assert_revived("proj", self.proj, "#cba6f7", index="4", tabs=1)
        self.assertEqual(self.opt("=n4:", "@space_index", w=False), "3")      # nobody renumbered
        self.assertEqual(self.entries(), [])

    def test_two_snoozed_windows_of_a_closed_space_wake_into_one(self):
        when = str(int(time.time()) + 3600)
        w1, _ = self.tab()
        w2, _ = self.tab()
        for w in (w1, w2):
            self.assertEqual(self.run_sh(STASH, "snooze", when, w), f"w:{w}\n")
        self.assertEqual((self.opt(w1, "@stash_origin_dir"), self.opt(w1, "@stash_origin_color")),
                         (self.proj, "#cba6f7"))
        self.close_space("proj")
        # As launchd runs it: no $TMUX (stash.sh derives it for space.sh from
        # its own server's socket_path), no locale, macOS's bash 3.2.
        out = self.run_sh(STASH, "wake", w1, w2, bare=True, shell="/bin/bash")
        self.assertEqual([l.split("\t")[1] for l in out.splitlines()], ["proj", "proj"], out)
        self.assert_revived("proj", self.proj, "#cba6f7", index="3", tabs=2)
        for w in (w1, w2):
            self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), "proj")
            for o in ("@stash_origin", "@stash_origin_dir", "@stash_origin_color", "@stash_wake"):
                self.assertEqual(self.opt(w, o), "", o)
        self.assertEqual(self.t("display", "-p", "-t", "=proj:", "#{session_attached}"), "0")   # nobody moved there

    def test_a_space_still_registered_is_made_again_in_place(self):
        # Registered with no session, NOT closed (a restart's restore still
        # pending; within the first 90 s a killed session's row stays): made
        # again in its own row, number and colour, never moved to the end.
        self.t("set", "-g", "@space_restore_pending", str(int(time.time())))
        self.t("kill-session", "-t", "=proj")
        self.wait(lambda: "proj" in self.sessions(), False)
        self.assertEqual([r[0] for r in self.registered()], ["main", "proj", "zed"])
        r = self.script("revive", "proj", self.proj, "#f5e0dc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.t("display", "-p", "-t", r.stdout.strip(), "#{session_name}"), "proj")
        self.assertEqual(self.registered(), [["main", self.env["HOME"], "#b4befe"], ["proj", self.proj, "#cba6f7"],
                                             ["zed", "/usr", "#94e2d5"]])
        self.wait(lambda: (self.opt("=proj:", "@space_index", w=False), self.opt("=zed:", "@space_index", w=False)),
                  ("2", "3"))
        self.wait(lambda: self.opt("=proj:", "@space_color", w=False), "#cba6f7")
        self.assertEqual(self.homes("proj"), [self.t("display", "-p", "-t", "=proj:^", "#{window_id}")])

    def on_session(self):
        return self.t("display", "-p", "-c", self.client, "#{client_session}")

    def snoozed_window(self):
        w, _ = self.tab()
        self.run_sh(STASH, "snooze", str(int(time.time()) + 3600), w)
        return w

    def test_a_snoozed_window_unparked_by_hand_brings_its_space_back(self):
        self.attach()
        w = self.snoozed_window()
        self.close_space("proj")
        self.run_sh(STASH, "unstash", w, self.client, shell="/bin/bash")
        self.assert_revived("proj", self.proj, "#cba6f7", index="3", tabs=1)
        self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), "proj")
        self.wait(self.on_session, "proj")                                    # and you are taken there
        self.assertEqual(self.t("display", "-p", "-t", "=proj:", "#{window_id}"), w)
        for o in ("@stash_origin", "@stash_origin_dir", "@stash_origin_color", "@stash_wake"):
            self.assertEqual(self.opt(w, o), "", o)

    def test_a_snoozed_entry_reopened_by_hand_brings_its_space_back(self):
        notes = Path(self.tmp, "notes.log")
        Path(self.extra["NOTIFY_SH"]).write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> "{notes}"\n')
        Path(self.extra["NOTIFY_SH"]).chmod(0o755)
        self.attach()
        e = self.closed_entry()
        self.close_space("proj")
        self.run_sh(CLOSED, "reopen", "main", self.client, e["id"], shell="/bin/bash")
        self.assert_revived("proj", self.proj, "#cba6f7", index="3", tabs=1)
        self.wait(self.on_session, "proj")
        [tab] = set(self.t("list-windows", "-t", "=proj", "-F", "#{window_id}").split()) - set(self.homes("proj"))
        self.assertEqual(self.t("display", "-p", "-t", "=proj:", "#{window_id}"), tab)
        self.assertEqual(self.entries(), [])
        self.assertNotIn("is gone", notes.read_text() if notes.exists() else "")

    def test_the_picker_brings_both_kinds_back_into_one_space(self):
        # ⌘Z's ⏎ on a snoozed entry and a snoozed window of one closed space.
        self.extra["STASH_SH"] = self.extra["STASH_SELF"]
        self.attach()
        w = self.snoozed_window()
        e = self.closed_entry()
        self.close_space("proj")
        self.run_sh(CLOSED, "pick-act", "", "main", self.client, "p:" + e["id"], "w:" + w)
        self.assert_revived("proj", self.proj, "#cba6f7", index="3", tabs=2)
        self.wait(self.on_session, "proj")

    def test_by_hand_only_what_is_still_snoozed_revives(self):
        # A plain stashed window, an unsnoozed one, a pinned entry, an
        # unsnoozed one and a backlog one: where you are, as before.
        self.attach()
        plain, _ = self.tab()
        self.run_sh(STASH, "stash", plain)
        off = self.snoozed_window()
        self.run_sh(STASH, "set-wake", "", off)
        pinned, backlog = self.closed_entry(), self.closed_entry()
        self.run_sh(CLOSED, "unsnooze", pinned["id"])
        self.run_sh(CLOSED, "unpin", backlog["id"])
        self.close_space("proj")
        for w in (plain, off):
            self.run_sh(STASH, "unstash-many", "-c", self.client, w)
            self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), "main")
        for e in (pinned, backlog):
            self.run_sh(CLOSED, "reopen", "main", self.client, e["id"])
        self.assertNotIn("proj", self.sessions())
        self.assertEqual(self.on_session(), "main")
        self.assertNotIn(pinned["id"], [e["id"] for e in self.entries()])
        self.assertNotIn(backlog["id"], [e["id"] for e in self.entries()])

    def test_by_hand_nothing_is_revived_while_a_restore_is_pending(self):
        self.attach()
        for pending, want in ((str(int(time.time())), "main"), ("done", "proj")):
            with self.subTest(pending=pending):
                w = self.snoozed_window()
                e = self.closed_entry()
                self.close_space("proj")
                self.t("set", "-g", "@space_restore_pending", pending)
                self.run_sh(STASH, "unstash-many", "-c", self.client, w)
                self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), want)
                self.assertEqual("proj" in self.sessions(), want == "proj")
                self.run_sh(CLOSED, "reopen", "main", self.client, e["id"])
                self.assertEqual("proj" in self.sessions(), want == "proj")
                self.assertEqual(self.entries(), [])
                self.wait(self.on_session, want)
                self.t("set", "-gu", "@space_restore_pending")
                if want == "main":
                    self.new_session("proj", self.proj)
                    self.wait_home("proj")
                    self.wait(lambda: "proj" in [r[0] for r in self.registered()], True)

    def test_a_space_being_closed_takes_no_tab(self):
        # Mid-close (prefix Q's closers at work): the tab would go down with
        # the session. Every way back lands in main instead, and revive says no.
        self.attach()
        hand, woken = self.snoozed_window(), self.snoozed_window()
        e1, e2 = self.closed_entry(), self.closed_entry()
        self.t("set", "-t", "=proj:", "@space_closing", "1")
        before = self.t("list-windows", "-t", "=proj", "-F", "#{window_id}")
        self.run_sh(STASH, "unstash-many", "-c", self.client, hand)
        self.assertTrue(self.run_sh(STASH, "wake", woken).endswith("\tmain\n"))
        self.run_sh(CLOSED, "reopen", "main", self.client, e1["id"])
        self.assertTrue(self.run_sh(CLOSED, "wake", e2["id"]).endswith("\tmain\n"))
        for w in (hand, woken):
            self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), "main")
        self.assertEqual(self.entries(), [])
        self.assertEqual(self.t("list-windows", "-t", "=proj", "-F", "#{window_id}"), before)
        self.assertEqual(self.on_session(), "main")

    def test_revive_refuses_a_closing_space(self):
        sessions = self.sessions()
        self.t("set", "-t", "=proj:", "@space_closing", "1")
        for name in ("proj", "elsewhere"):                   # by its name, then by its folder
            r = self.script("revive", name, self.proj, "#cba6f7")
            self.assertEqual((r.returncode, r.stdout), (1, ""), name)
        self.assertEqual(self.sessions(), sessions)
        self.t("set", "-u", "-t", "=proj:", "@space_closing")
        self.assertEqual(self.script("revive", "elsewhere", self.proj).stdout.strip(),
                         self.t("display", "-p", "-t", "=proj:", "#{session_id}"))

    def test_by_hand_with_the_folder_gone_lands_where_you_are(self):
        self.attach()
        w = self.snoozed_window()
        e = self.closed_entry()
        self.close_space("proj")
        shutil.rmtree(self.proj)
        self.run_sh(STASH, "unstash-many", "-c", self.client, w)
        self.run_sh(CLOSED, "reopen", "main", self.client, e["id"])
        self.assertNotIn("proj", self.sessions())
        self.assertEqual(self.t("display", "-p", "-t", w, "#{session_name}"), "main")
        self.assertEqual(self.on_session(), "main")
        self.assertEqual(self.opt(w, "@stash_wake"), "")

    def test_its_name_taken_by_another_folder_takes_the_tab(self):
        w, _ = self.tab()
        self.run_sh(STASH, "snooze", str(int(time.time()) + 3600), w)
        e = self.closed_entry()
        self.close_space("proj")
        other = os.path.realpath(os.path.join(self.tmp, "other"))
        os.mkdir(other)
        self.new_session("proj", other)
        self.wait_home("proj")
        self.assertTrue(self.run_sh(STASH, "wake", w).endswith("\tproj\n"))
        self.assertTrue(self.run_sh(CLOSED, "wake", e["id"]).endswith("\tproj\n"))
        self.assertEqual(self.sessions().count("proj"), 1)
        self.assertEqual(self.t("display", "-p", "-t", "=proj:", "#{session_path}"), other)
        self.assertEqual(len(self.t("list-windows", "-t", "=proj", "-F", "#{window_id}").split()), 3)

    def test_a_space_already_on_its_folder_takes_the_tab(self):
        e = self.closed_entry()
        self.close_space("proj")
        self.new_session("mine", self.proj)
        self.wait_home("mine")
        self.assertTrue(self.run_sh(CLOSED, "wake", e["id"]).endswith("\tmine\n"))
        self.assertNotIn("proj", self.sessions())

    def test_no_recorded_folder_or_a_gone_one_lands_in_main(self):
        # A window parked by an older stash.sh (no folder), an entry from
        # before space_dir, and one whose folder has gone since: main.
        w, _ = self.tab()
        self.run_sh(STASH, "snooze", str(int(time.time()) + 3600), w)
        self.t("set", "-wu", "-t", w, "@stash_origin_dir")
        old = self.closed_entry()
        gone = self.closed_entry()
        hist = Path(self.env["XDG_STATE_HOME"], "tmux-closed-tabs", "history.jsonl")
        rows = []
        for e in self.entries():
            if e["id"] == old["id"]:
                del e["space_dir"]
            if e["id"] == gone["id"]:
                e["space_dir"] = os.path.join(self.tmp, "no-such-folder")
            rows.append(json.dumps(e))
        hist.write_text("\n".join(rows) + "\n")
        self.close_space("proj")
        self.assertTrue(self.run_sh(STASH, "wake", w).endswith("\tmain\n"))
        out = self.run_sh(CLOSED, "wake", old["id"], gone["id"])
        self.assertEqual([l.split("\t")[1] for l in out.splitlines()], ["main", "main"], out)
        self.assertNotIn("proj", self.sessions())

    def test_revive_directly(self):
        # A hidden name is never made: the folder's own name instead. Not a
        # folder: status 1, nothing printed, nothing made.
        x = os.path.realpath(os.path.join(self.tmp, "x"))
        os.mkdir(x)
        before = self.sessions()
        r = self.script("revive", "agents", os.path.join(self.tmp, "nope"))
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertEqual(self.sessions(), before)
        r = self.script("revive", "agents", x, "#f5e0dc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.t("display", "-p", "-t", r.stdout.strip(), "#{session_name}"), "x")
        self.assertEqual(self.opt("=x:", "@space_hidden", w=False), "")
        self.wait(lambda: self.opt("=x:", "@space_color", w=False), "#f5e0dc")
        # Again: the same session, by its folder.
        self.assertEqual(self.script("revive", "agents", x).stdout, r.stdout)
        self.assertEqual(self.sessions().count("x"), 1)


@unittest.skipUnless(TMUX and shutil.which("jq") and os.path.exists("/bin/zsh"), "tmux / jq / zsh missing")
class SnoozeRevivesItsSpaceOff(ReviveBase):
    flag = "off"

    def test_spaces_off_just_makes_the_session_again(self):
        e = self.closed_entry()
        self.assertEqual(e["space_dir"], self.proj)
        self.assertNotIn("space_color", e)                                    # no colours when off
        self.t("kill-session", "-t", "=proj")
        out = self.run_sh(CLOSED, "wake", e["id"])
        self.assertTrue(out.endswith("\tproj\n"), out)
        self.assertEqual(self.t("display", "-p", "-t", "=proj:", "#{session_path}"), self.proj)
        self.assertEqual(len(self.t("list-windows", "-t", "=proj", "-F", "#{window_id}").split()), 2)
        self.assertEqual(self.homes("proj"), [])
        self.assertEqual(self.registered(), [])


if __name__ == "__main__":
    unittest.main()
