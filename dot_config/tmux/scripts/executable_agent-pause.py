#!/usr/bin/env python3
"""agent-pause.py: prefix P, the pause key (docs/agent-pause.md).

Before the laptop lid closes, one press tells every agent that is actually
WORKING to stop at a safe point, and remembers exactly which ones it told.
The next press tells exactly that saved set to resume. Not a fresh scan:
agents finish while the lid is shut and states move on, and a RESUME must
reach the agents that were paused, not whatever happens to be running now.

    agent-pause.py key <client_name>      the key: ask first (Space = yes), then toggle
    agent-pause.py toggle <client_name>   pause, or resume a saved set, without asking
    agent-pause.py resume <client_name>   resume a saved set, never pause (the sidebar)
    agent-pause.py stop-kids <window>     run by a paused PARENT: pass the PAUSE on to its
                                          subagents' tabs (EXTERNAL SUBAGENTS below)
    agent-pause.py dismiss [client_name]  turn off the notch's "all paused" glow; stays paused
    agent-pause.py void [client_name]     forget the pause, message nobody; they stay paused
    agent-pause.py status                 print the saved set, or "not paused"
    agent-pause.py dry-run                print who WOULD be paused/resumed; sends nothing
    agent-pause.py watch pause|resume [--demo] [--press <id>]
                                          the popup's view (see FEEDBACK below);
                                          --demo plays it with fake agents;
                                          --press: follow that press's delivery
                                          (progress.json) first

Rate-limited agents (RATE LIMITS below; docs "Rate-limited agents"):
    agent-pause.py limit-add <window>     remember a window the indicator marked @agent_limit
    agent-pause.py limit-tick             resume the limited agents whose limit has lifted
    agent-pause.py limit-auto on|off|toggle
                                          @agent_limit_autoresume (Mack's setting)
    agent-pause.py limit-resume [--force] <window>
                                          resume one limited agent now (the sidebar click)

WHO IS PAUSED (Mack's correction: idle agents are never messaged) is not
decided here: `agent-status list --json` (AGENT_STATUS_BIN, the one status
service; its contract section 3) says, per window, `pausable` and why: a turn
running (a blocked Stop and an approved gate's tool included) or the agent's
OWN background work out or a subagent's tab working, and no open ask (a PAUSE
would answer it), not rate-limited, not another agent's subagent. A finished
turn's cua linger is not work. The popup's "stopped ✓" is its
`stopped_for_pause`. No agent-status, no verdict: a press refuses with a
reason and the popup claims no stop; nothing falls back to guessing.

EXTERNAL SUBAGENTS (Mack, 2027-01-01: stopping them "is their parent's job")
are no targets: not in the box's list, the count or the toast. agent-status
calls one `paused_by_parent` when its parent gets the PAUSE. That PAUSE carries
the one command that passes it on (stop-kids), and the parent counts as stopped
only once they have (agent-status reads `kids` for that). They are saved beside
the targets (`kids`), flagged @agent_paused like them (their turns must end
`paused`, or a finish would wake the parent), and the RESUME goes to them
directly.

THE AGENT PANE in a window is the one tmux-mcp itself knows as an agent: a
live claude-<pid>.json / codex-<pid>.json / opencode-<pid>.json /
grok-<pid>.json / copilot-<pid>.json / agy-<pid>.json record in
tmux-assistant-resurrect's dir whose env.tmux_pane names it (the same lookup
as tmux-mcp's readAgents, same dir search order; an opencode, grok, copilot or
agy record counts only for the interactive TUI, never `opencode serve`,
`attach`, a headless `grok -p`, `copilot -p` or `agy --print`).
message_agent refuses any pane without one, so picking by anything else would
only pick panes that cannot be reached. A window with no record falls back to
the pane whose command looks like an agent (claude, codex, Claude's
version-named binary, or opencode / grok / copilot / agy in a window marked
@agent_kind opencode / grok / copilot / agy, which tmux-mcp also accepts
without a record); other such deliveries will most
likely be refused and are reported as failures, never dropped silently.

Pausing an OpenCode agent is the same text message as for the others, typed
into its prompt by message_agent: no signal, nothing that could suspend or
kill the TUI. tmux-mcp holds it behind a draft like any other.

DELIVERY goes through tmux-mcp's message_agent (MCP over HTTP, bearer token
from its state dir), not a raw paste: its draft guard HOLDS a message while
the target's prompt box has a half-typed draft or a dialog, and delivers it
once the box is clear. "held" therefore counts as delivered.

This file is the keybind path: it never exits non-zero and never prints in
toggle mode (run-shell would open a view pane over Mack's window); every
outcome is a notify.sh message on the pressing client (a sidebar toast, else
a display-message) and a line in the log.
"""
import concurrent.futures
import contextlib
import fcntl
import itertools
import http.client
import json
import os
import re
import shlex
import socket
import subprocess
import sys
import tempfile
import threading
import time
import typing
import urllib.error
import urllib.request
from datetime import datetime
from pathlib import Path

HOME = Path.home()
STATE_DIR = Path(os.environ.get("AGENT_PAUSE_STATE_DIR") or HOME / ".local/state/agent-pause")
STATE = STATE_DIR / "paused.json"
LAST = STATE_DIR / "paused.last.json"
LOG = STATE_DIR / "log"
LOCK = STATE_DIR / "lock"
PROGRESS = STATE_DIR / "progress.json"
HOLDING = STATE_DIR / "holding"          # nothing starts itself meanwhile (holding())
HOLD_GRACE = 600                         # s a press with nobody working outlasts his typing (hold_tick)
HELD_DIR = STATE_DIR / "held"            # scheduled runs agent-gate.sh kept (release_held)
VIEW = STATE_DIR / "view.pid"            # the open PAUSE popup's watch pid (pause_view_open)
MCP_URL = os.environ.get("TMUX_MCP_URL") or (
    "http://127.0.0.1:%s/mcp" % (os.environ.get("TMUX_MCP_PORT") or "7998"))
TOKEN_FILE = Path(os.environ.get("TMUX_MCP_TOKEN_FILE") or HOME / ".local/state/tmux-mcp/token")
KICK = "launchctl kickstart -k gui/%d/com.mackhaymond.tmux-mcp" % os.getuid()
# Per message_agent call. Generous: tmux-mcp may queue several deliveries to
# one pane behind each other, and a timeout only makes the result "unknown".
CALL_TIMEOUT = float(os.environ.get("AGENT_PAUSE_CALL_TIMEOUT") or 60)
# A saved agent a resume misses (gone, or refused) stays saved for the next
# press, until it has missed MISS_DROP times AND its first miss is MISS_AGE s
# old; then it is dropped, so one closed or always-refusing agent cannot hold
# the toggle in resume mode forever. Both, not either: two quick presses right
# after a resurrect restore must not drop an agent whose SessionStart hook
# simply has not rewritten its record yet.
MISS_DROP, MISS_AGE = 2, 60

PAUSE_MSG = (
    "[pause key] PAUSE NOW: Mack is shutting the laptop right now. Drop your work "
    "immediately: don't finish the task, the step or the current thought. Clean up "
    "only what would be left broken, and fast: if you are mid-edit, finish or undo "
    "that one edit so no file is half-written; stop dev servers and long jobs you "
    "started (kill_pty). Stop running subagents/workflows FIRST, outright "
    "(TaskStop), and only then kill_pty their shells: a live subagent recreates a "
    "killed shell and starts its next command in it, and cancelling its call does "
    "not stop a command already running there. Note where each was so a RESUME "
    "can restart it. Start "
    "nothing else: no new edits, tests, builds, commits or pushes. Then reply in "
    "2-3 lines with where you stopped and what's next, and stay stopped. Do not "
    "continue for any reason until a RESUME message arrives.")
RESUME_MSG = (
    "[pause key] RESUME: Mack is back. Pick up where you paused, using the next "
    "steps you noted, and restart any servers, jobs or subagents you stopped if "
    "you still need them.")
# To a parent with subagents' tabs at work, on top of the above.
PAUSE_KIDS_MSG = (
    " You also have external subagents (their own tabs) still working: %s. Stopping "
    "them is your job, nobody else tells them. Do it first, in one shell command: "
    "`%s stop-kids %s` (with the pty tool, pty name \"pause\" if your shell is busy). "
    "It passes this PAUSE on to each and prints who got it; if one FAILED, send it "
    "the PAUSE with message_agent, urgent. Don't cancel or close them: they are "
    "resumed when you are.")
RESUME_KIDS_MSG = (
    " Your external subagents get this RESUME from the same key press: don't restart "
    "them. If one stays stopped, tell it to go on.")

# Mack's master agent (docs/master.md) is no worker: it answers him, in its own
# session alone. A pause never reaches it, nor would he want it to: he may ask
# it about the paused ones.
MASTER = "master"
# Sessions that only park or mirror windows (agent-jump.sh's EXCLUDE): a
# window linked into one of these AND a real session is shown by the real one.
EXCLUDE = {"agents", "stash", "scratch", "btop-popup", MASTER}
# Claude Code's kernel p_comm is its version ("2.1.170"); see the watcher's
# AGENT_PAT. Only the fallback for a pane with no session record. An
# `opencode` pane counts only in a window the watcher or plugin marked
# @agent_kind opencode (scan): pane_current_command can't tell the TUI from
# `opencode serve` / `attach`, and the kind is set for the TUI alone (same
# rule as tmux-mcp's isOpencodeTab). Grok's pane_current_command is its
# p_comm cut to 15 (`grok-macos-aarc`), so past the platform word (which
# the cut always keeps) it is a PREFIX match, and like opencode it counts
# only in an @agent_kind grok window (`grok -p` and `grok sessions` look the
# same there).
GROK_CMD = re.compile(r"^grok(-(macos|linux|windows)-.*)?$")
GROK_PROG = re.compile(r"^grok(-(macos|linux|windows)-[a-z0-9_]+)?$")   # argv0 basename, uncut
# GitHub Copilot CLI (`copilot`) and Antigravity CLI (`agy`): their comms are
# their names, and like opencode/grok they count only in a window marked with
# their kind (`copilot -p`, `agy --print` share the comm).
AGENT_CMD = re.compile(r"^(claude|codex|opencode|copilot|agy|[0-9]+\.[0-9]+\.[0-9]+)$|" + GROK_CMD.pattern)
# The kinds whose comm alone does not prove an agent (pick_agent_pane).
MARKED_KINDS = ("opencode", "grok", "copilot", "agy")

# opencode_tui_args in agent-tab-watcher.sh, ported: is this opencode command
# line the interactive TUI? The first bare word after the program decides;
# options that take a value skip it. `attach` is a TUI on a remote server
# whose plugin cannot report this pane, so like serve/web/mcp/... it is not
# an agent here either.
OPENCODE_VALUE_OPTS = {"--log-level", "--port", "--hostname", "--mdns-domain", "--cors", "-m",
                       "--model", "-s", "--session", "--prompt", "--agent", "--replay-limit"}
OPENCODE_NOT_TUI = {"completion", "acp", "mcp", "attach", "run", "debug", "providers", "auth",
                    "agent", "upgrade", "uninstall", "serve", "web", "models", "stats", "export",
                    "import", "github", "session", "plugin", "plug", "db"}


def opencode_tui_args(args):
    a = args.split()
    i = 1
    while i < len(a):
        w = a[i]
        if w in OPENCODE_VALUE_OPTS:
            i += 2
        elif w == "--":
            return True
        elif w.startswith("-"):
            i += 1
        else:
            return w not in OPENCODE_NOT_TUI
    return True


# The Grok TUI rule (grok_tui_args in agent-tab-watcher.sh, and agent-ui's
# actions.rs, ported identically): a headless turn (-p/--single/--prompt-*),
# a help/version flag, or a first bare word naming a non-TUI subcommand is
# not an agent; everything else (`grok`, `grok "fix x"`, `grok -c`,
# `grok -r ID`, `grok dashboard`) is the interactive TUI. Options in
# GROK_VALUE_OPTS take a value; -r/--resume and -w/--worktree take an
# optional one (a following word that is not a subcommand). `ps -o args`
# loses the quoting, so `grok "help me fix X"` reads as `grok help me fix X`:
# a subcommand word is only "not a TUI" while the pid has no session record
# (`recorded`: grok-session-track writes one at SessionStart, which utility
# subcommands never fire). The flags stay a firm no.
GROK_VALUE_OPTS = {"--add-dir", "--agent", "--agents", "--allow", "--cwd", "--debug-file", "--deny",
                   "--disallowed-tools", "--json-schema", "--leader-socket", "-m", "--model",
                   "--max-turns", "--output-format", "--permission-mode", "--reasoning-effort",
                   "--effort", "--rules", "-s", "--session-id", "--sandbox",
                   "--system-prompt-override", "--system-prompt", "--tools", "--worktree-ref", "--ref"}
GROK_OPTIONAL_VALUE = {"-r", "--resume", "-w", "--worktree"}
GROK_HEADLESS = {"-p", "--single", "--prompt-file", "--prompt-json", "-h", "--help", "-v", "--version"}
GROK_NOT_TUI = {"agent", "leader", "worker", "clone", "completions", "doctor", "du", "disk-usage",
                "export", "help", "inspect", "login", "logout", "mcp", "memory", "models", "plugin",
                "sessions", "setup", "trace", "update", "usage", "version", "v", "worktree", "wrap"}


def grok_tui_args(args, recorded=False):
    a = args.split()
    i, first = 1, None
    while i < len(a):
        w = a[i]
        if w == "--":
            break
        if w.startswith("-"):
            name = w.split("=", 1)[0] if w.startswith("--") else w
            # A glued short flag (`-phi`, `-p=hi`, `-hx`) is still -p/-h/-v.
            if name in GROK_HEADLESS or (not w.startswith("--") and w[1:2] in ("p", "h", "v")):
                return False
            if name in GROK_VALUE_OPTS and "=" not in w:
                i += 2
                continue
            if name in GROK_OPTIONAL_VALUE and "=" not in w and i + 1 < len(a) \
                    and not a[i + 1].startswith("-") and a[i + 1] not in GROK_NOT_TUI:
                i += 2
                continue
        elif first is None:
            first = w
        i += 1
    return recorded or first not in GROK_NOT_TUI


# copilot_tui_args / agy_tui_args in agent-tab-watcher.sh, ported: is this
# `ps -o args` line the CLI's interactive TUI? -i/--interactive (copilot),
# -i/--prompt-interactive (agy) and `--` end the scan as the TUI (ps lost the
# quoting of the prompt after them); a headless flag, help or version, or a
# first bare word naming a subcommand is not. Options in *_VALUE_OPTS skip
# their value. agy's are Go flags: one dash or two.
COPILOT_VALUE_OPTS = {"--model", "--reasoning-effort", "--context", "--auto-tier", "--agent", "-n", "--name",
                      "--session-id", "-C", "--log-dir", "--extension-sdk-path", "--log-level", "--stream",
                      "--output-format", "--add-dir", "--allow-tool", "--deny-tool", "--available-tools",
                      "--excluded-tools", "--additional-mcp-config", "--config-dir", "--mode"}
COPILOT_NOT_TUI = {"app", "login", "help", "init", "config", "update", "version", "workflow", "sessions",
                   "memories", "plugin", "mcp", "skill", "instruction", "lsp", "sandbox", "completion"}
AGY_VALUE_OPTS = {d + o for d in ("-", "--") for o in (
    "add-dir", "agent", "conversation", "effort", "input-format", "json-schema", "log-file", "mode", "model",
    "output-format", "print-timeout", "project", "settings")}
AGY_NOT_TUI = {"acp", "agent", "agents", "changelog", "help", "install", "mcp", "mic-serve", "models", "plugin",
               "plugins", "remote-control", "update"}


def copilot_tui_args(args):
    a = args.split()
    i = 1
    while i < len(a):
        w = a[i]
        if w == "--" or w in ("-i", "--interactive") or w.startswith(("-i=", "--interactive=")):
            return True
        if w.startswith("-p") or w in ("--prompt", "-h", "--help", "-v", "--version") or w.startswith("--prompt="):
            return False
        if w in COPILOT_VALUE_OPTS:
            i += 2
        elif w.startswith("-"):
            i += 1
        else:
            return w not in COPILOT_NOT_TUI
    return True


def agy_tui_args(args):
    a = args.split()
    i = 1
    while i < len(a):
        w = a[i]
        name = w.split("=", 1)[0]
        if w == "--" or name in ("-i", "-prompt-interactive", "--prompt-interactive"):
            return True
        if name in ("-p", "-print", "--print", "-prompt", "--prompt") \
                or w in ("-h", "-help", "--help", "-version", "--version"):
            return False
        if w in AGY_VALUE_OPTS:
            i += 2
        elif w.startswith("-"):
            i += 1
        else:
            return w not in AGY_NOT_TUI
    return True


def proc_args(pid):
    """`ps -o args=` for one pid, "" when it can't be read."""
    try:
        return subprocess.run(["ps", "-ww", "-o", "args=", "-p", str(pid)], capture_output=True,
                              text=True, timeout=5).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def cmd_kind(cmd):
    """The agent kind a pane_current_command (an AGENT_CMD match) names."""
    if GROK_CMD.match(cmd):
        return "grok"
    return cmd if cmd in ("codex", "opencode", "copilot", "agy") else "claude"
US = "\x1f"
# @agent_summary is free text, so it goes LAST and the split is bounded.
# @agent_limit is "<resets_at> <type> <since>" (RATE LIMITS): no separator in it.
# @agent_child: an external subagent's live parent (saved with the target).
PANE_FIELDS = ("pane_id", "window_id", "session_name", "window_index", "pane_index",
               "pane_pid", "pane_current_command", "pane_active", "@agent_state",
               "@agent_kind", "@agent_paused", "@agent_limit", "@agent_limit_lifted",
               "@agent_pause_voided", "@agent_child", "@agent_summary")
PANE_FMT = US.join("#{%s}" % f for f in PANE_FIELDS)
DISPLAY_MS = "6000"
# Messages go through notify.sh: a toast in the agent-ui sidebar when one
# shows the client (a display-message would bring the hidden status line
# back), tmux's own message otherwise.
NOTIFY = Path(os.environ.get("AGENT_PAUSE_NOTIFY") or HOME / ".config/tmux/scripts/notify.sh")


# ---------------------------------------------------------------- tmux

def tmux(*args, check=True):
    r = subprocess.run(["tmux", *args], capture_output=True, text=True, timeout=10)
    if check and r.returncode:
        raise RuntimeError("tmux %s: %s" % (args[0], r.stderr.strip() or r.returncode))
    return r.stdout


class StatusUnavailable(RuntimeError):
    """agent-status is missing or failed: no verdict, so nothing is guessed."""


def agent_status(*args, stdin=None):
    """The status service's stdout; StatusUnavailable on any failure."""
    binary = os.environ.get("AGENT_STATUS_BIN") or str(HOME / ".local/bin/agent-status")
    try:
        r = subprocess.run([binary, *args], input=stdin, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError) as e:
        raise StatusUnavailable("agent-status unavailable (%s)" % e)
    if r.returncode:
        why = (r.stderr.strip().splitlines() or ["exit %d" % r.returncode])[-1]
        raise StatusUnavailable("agent-status failed (%s)" % why)
    return r.stdout


def list_panes():
    """{pane_id: row}, one row per pane. A window linked into several
    sessions lists its panes once per link; the location kept is the one in a
    real session (not EXCLUDE), else the first seen."""
    out = {}
    for line in tmux("list-panes", "-a", "-F", PANE_FMT).splitlines():
        parts = line.split(US, len(PANE_FIELDS) - 1)
        if len(parts) != len(PANE_FIELDS) or not parts[0].startswith("%"):
            continue
        row = dict(zip((f.lstrip("@") for f in PANE_FIELDS), parts))
        row["location"] = "%s:%s.%s" % (row["session_name"], row["window_index"], row["pane_index"])
        prev = out.get(row["pane_id"])
        if prev is None or (prev["session_name"] in EXCLUDE and row["session_name"] not in EXCLUDE):
            out[row["pane_id"]] = row
    return out


def display(client, msg, kind="info"):
    """One line on the pressing client: notify.sh (a sidebar toast, or the
    display-message line when no sidebar shows that client). Both expand
    formats, so every '#' in the text is doubled. A vanished client falls
    back to none (notify: every sidebar, else tmux's current client); no
    notify.sh, the plain display-message; nothing at all is fine (the log
    has it). Never raises: it runs after a press has done its work, and a
    tmux or notify.sh timeout here must not turn that press into an error or
    skip what follows it (a resume's limit half)."""
    try:
        _display(client, msg.replace("#", "##"), kind)
    except (OSError, subprocess.SubprocessError):
        pass


def _display(client, msg, kind):
    if os.access(NOTIFY, os.X_OK):
        if client:
            names = subprocess.run(["tmux", "list-clients", "-F", "#{client_name}"],
                                   capture_output=True, text=True, timeout=10).stdout.split("\n")
            if client not in names:
                client = ""
        cmd = [str(NOTIFY)] + (["-c", client] if client else [])
        subprocess.run(cmd + ["-k", kind, "-t", str(int(DISPLAY_MS) / 1000), "--", msg],
                       capture_output=True, timeout=10)
        return
    if client:
        r = subprocess.run(["tmux", "display-message", "-c", client, "-d", DISPLAY_MS, msg],
                           capture_output=True, timeout=10)
        if r.returncode == 0:
            return
    subprocess.run(["tmux", "display-message", "-d", DISPLAY_MS, msg], capture_output=True, timeout=10)


def set_paused_option(n):
    """@agents_paused (global): the count while paused, unset otherwise. For a
    status indicator; nothing renders it yet. Cosmetic, so it never raises: a
    tmux timeout here must not cost the press its outcome."""
    try:
        if n:
            tmux("set-option", "-g", "@agents_paused", str(n), check=False)
        else:
            tmux("set-option", "-gu", "@agents_paused", check=False)
    except (OSError, subprocess.SubprocessError):
        pass


def mark_paused(panes, on, repause=False, stamp=None, unless_limited=False):
    """The per-agent PAUSED flag (docs/agent-pause.md, "The paused state"):
    @agent_paused = <epoch> on each pane's window, which tells the tab hooks
    to end its turn as @agent_state `paused` instead of done or a quiet
    restore. Set BEFORE the PAUSE goes out (the reply's Stop can land within
    seconds) and cleared BEFORE the RESUME (that turn must end normally);
    the misses are put back afterwards. Clearing also turns a window still
    sitting in `paused` back to idle (the RESUME's prompt makes it running);
    repause (a RESUME that was refused) undoes that. One tmux call per pane:
    tmux abandons the rest of a command list at the first error, so one
    closed pane must not cost the others their flag. Cosmetic, so it never
    raises. stamp: the value to write instead of now. A rate-limited
    window's flag must be its @agent_limit's <since>: the indicator clears
    the flag on the turn's outcome only when the two match (RATE LIMITS).
    Either way a void's orphan mark (@agent_pause_voided, void_pause) goes:
    the flag is this press's, or nobody's, from now on. unless_limited
    (clearing only): leave a window that carries @agent_limit alone, tested
    by tmux in the same call - the indicator may have marked it limited
    since we looked, and its flag is then the limit's <since>."""
    panes = [p for p in dict.fromkeys(panes) if p]
    if not panes:
        return
    try:
        for p in panes:
            if on:
                cmds = ["set-option", "-w", "-t", p, "@agent_paused", str(int(stamp or time.time())), ";",
                        "set-option", "-wu", "-t", p, "@agent_pause_voided"]
                if repause:
                    cmds += [";", "if-shell", "-F", "-t", p, "#{==:#{@agent_state},idle}",
                             "set-option -w -t %s @agent_state paused" % p]
            elif unless_limited:
                cmds = ["if-shell", "-F", "-t", p,
                        "#{&&:#{==:#{@agent_state},paused},#{?#{@agent_limit},0,1}}",
                        "set-option -w -t %s @agent_state idle" % p, ";",
                        "if-shell", "-F", "-t", p, "#{?#{@agent_limit},0,1}",
                        "set-option -wu -t %s @agent_paused ; set-option -wu -t %s @agent_pause_voided"
                        % (p, p)]
            else:
                cmds = ["set-option", "-wu", "-t", p, "@agent_paused", ";",
                        "set-option", "-wu", "-t", p, "@agent_pause_voided", ";",
                        "if-shell", "-F", "-t", p, "#{==:#{@agent_state},paused}",
                        "set-option -w -t %s @agent_state idle" % p]
            tmux(*cmds, check=False)
    except (OSError, subprocess.SubprocessError):
        pass
    # The flag moves verdicts (agent-status publishes from it): say so.
    post_state_change()


def server_started():
    """When this tmux server started (epoch seconds)."""
    return float(tmux("display-message", "-p", "#{start_time}").strip())


def pause_flag(target):
    """What the key did to this window's (or pane's) agent: "on" (paused),
    "voided" (paused, but no RESUME will come) or ""."""
    flags = tmux("display-message", "-p", "-t", target, "#{@agent_paused}" + US + "#{@agent_pause_voided}", check=False)
    flagged, _, voided_at = flags.strip("\n").partition(US)
    return "voided" if flagged and voided_at else "on" if flagged else ""


# ------------------------------------------------------ agent identity

def resurrect_dir():
    """tmux-assistant-resurrect's pid -> session record dir, searched in
    tmux-mcp's resurrectDir() order so both see the same records."""
    cands = []
    for var in ("TMUX_ASSISTANT_RESURRECT_DIR",):
        if os.environ.get(var):
            cands.append(Path(os.environ[var]))
    for var in ("XDG_RUNTIME_DIR", "TMPDIR"):
        if os.environ.get(var):
            cands.append(Path(os.environ[var]) / "tmux-assistant-resurrect")
    for c in cands:
        if c.is_dir():
            return c
    if sys.platform == "darwin":
        try:
            t = subprocess.run(["getconf", "DARWIN_USER_TEMP_DIR"], capture_output=True,
                               text=True, timeout=5).stdout.strip()
            if t and (Path(t) / "tmux-assistant-resurrect").is_dir():
                return Path(t) / "tmux-assistant-resurrect"
        except (OSError, subprocess.SubprocessError):
            pass
    p = Path("/tmp/tmux-assistant-resurrect")
    return p if p.is_dir() else None


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except PermissionError:
        return True
    except (OSError, OverflowError):
        return False


def stamp(s):
    try:
        return datetime.fromisoformat(str(s).replace("Z", "+00:00")).timestamp()
    except ValueError:
        return 0.0


def claude_session_id(pid):
    """~/.claude/sessions/<pid>.json's sessionId (agent-session-lib.sh's
    convention), or "" when the file is missing or belongs to another pid."""
    try:
        d = json.loads((HOME / ".claude" / "sessions" / ("%d.json" % pid)).read_text())
    except (OSError, ValueError):
        return ""
    if not isinstance(d, dict) or d.get("pid") not in (None, pid):
        return ""
    sid = d.get("sessionId")
    return sid if isinstance(sid, str) else ""


def agent_records():
    """{pane_id: {kind, pid, session_id}} from live session records; newest
    record wins per pane, like tmux-mcp. A claude record's session id is
    replaced by the sessions file's when that is readable (it follows /clear
    and compaction; the record is only rewritten on SessionStart)."""
    d = resurrect_dir()
    out = {}
    if d is None:
        return out
    try:
        names = os.listdir(d)
    except OSError:
        return out
    for name in names:
        m = re.match(r"^(claude|codex|opencode|grok|copilot|agy)-(\d+)\.json$", name)
        if not m:
            continue
        kind, pid = m.group(1), int(m.group(2))
        if not alive(pid):
            continue
        try:
            j = json.loads((d / name).read_text())
        except (OSError, ValueError):
            continue
        if not isinstance(j, dict):
            continue
        pane = (j.get("env") or {}).get("tmux_pane") if isinstance(j.get("env"), dict) else None
        sid = j.get("session_id")
        if not pane or not sid:
            continue
        sid = str(sid)
        # Grok's compat Claude hooks (tmux-mcp readAgents' guard, ported): the
        # resurrect plugin files a Grok session as claude-<pid>.json, carrying
        # Grok's camelCase payload twins (`hookEventName`) that no Claude
        # payload has. The hook names the pid it finds walking up from itself,
        # so a `grok -p` in a Claude tab's Bash tool overwrites THAT Claude's
        # record. The pid decides: a grok process makes it the grok record it
        # really is (filter and all); anything else stays the Claude it is,
        # the record's session id unknown (Claude's own sessions file, below,
        # can still name it).
        args = None
        if kind == "claude" and (j.get("tool") == "grok" or "hookEventName" in j):
            args = proc_args(pid)
            if GROK_PROG.match(os.path.basename(args.split()[0]) if args else ""):
                kind = "grok"
            else:
                sid = ""
        # The resurrect plugin's OpenCode plugin can run in `opencode serve`
        # (or an attach client) too: only the TUI is an agent. Likewise
        # grok-session-track's records for a headless `grok -p` turn (this
        # record is the session record, so only the flags can say no). An argv
        # we cannot read keeps the record (a missed pause is the worse failure).
        if kind == "opencode":
            args = proc_args(pid)
            if args and not opencode_tui_args(args):
                continue
        elif kind == "grok":
            args = proc_args(pid) if args is None else args
            if args and not grok_tui_args(args, recorded=True):
                continue
        elif kind in ("copilot", "agy"):
            # copilot-agy-session-track.sh writes for the TUI alone; the argv
            # is checked again in case the pid was reused.
            args = proc_args(pid)
            prog = os.path.basename(args.split()[0]) if args else kind
            if prog != kind or (args and not (copilot_tui_args if kind == "copilot" else agy_tui_args)(args)):
                continue
        rec = {"kind": kind, "pid": pid, "session_id": sid, "stamp": stamp(j.get("timestamp"))}
        if kind == "claude":
            rec["session_id"] = claude_session_id(pid) or rec["session_id"]
        prev = out.get(pane)
        if prev is None or rec["stamp"] >= prev["stamp"]:
            out[pane] = rec
    return out


# ------------------------------------------------------------- scanning

@contextlib.contextmanager
def readable_list():
    """A list without the fields asked for is no answer: StatusUnavailable."""
    try:
        yield
    except (ValueError, KeyError, TypeError) as e:
        raise StatusUnavailable("agent-status gave no readable list (%s)" % e)


def status_agents():
    """{window_id: record} from one `agent-status list --json`."""
    with readable_list():
        return {a["window_id"]: a for a in json.loads(agent_status("list", "--json"))["agents"]}


def to_stop(agents):
    """{window_id: why} of every agent with something a PAUSE stops: the key
    tells it (`pausable`) or its parent does (`paused_by_parent`)."""
    return {w: v["why"] for w, a in agents.items() for v in (a["v"]["pausable"], a["v"]["paused_by_parent"])
            if v["value"] is True}


def family_line(window_id, agents):
    """window_id, its parent, its parent's parent, ... (loop-safe)."""
    line = []
    while window_id and window_id not in line:
        line.append(window_id)
        window_id = agents[window_id]["family"]["parent"] if window_id in agents else None
    return line


def batch_verdicts(targets, verdict):
    """One `agent-status batch` asking VERDICT of each target -> [True | False
    | None (no such window) | "error: why" (any other code-2 line: an unknown
    verdict, a bad line, a missing answer)], in order. StatusUnavailable when
    the call itself fails."""
    out = agent_status("batch", stdin="".join("%s %s\n" % (t, verdict) for t in targets))
    res = []
    for line in out.splitlines()[:len(targets)]:
        code, _value, why = (line.split("\t", 2) + ["", ""])[:3]
        res.append(True if code == "0" else False if code == "1"
                   else None if why.startswith("no such window") else "error: " + why)
    return res + ["error: no answer"] * (len(targets) - len(res))


def pause_stops(panes):
    """{pane_id: True (stopped_for_pause) | False (still working) | None (no
    such window)} from one `agent-status batch`. A pane agent-status could
    not answer for (the call failed, or an error line) is left out, so its
    row reads UNKNOWN and never counts as a stop or as gone."""
    panes = [p for p in dict.fromkeys(panes) if p and p.startswith("%")]
    if not panes:
        return {}
    try:
        res = batch_verdicts(panes, "stopped_for_pause")
    except StatusUnavailable:
        return {}
    return {p: v for p, v in zip(panes, res) if not isinstance(v, str)}


def label_of(row):
    return (row["agent_summary"].strip() or row["pane_current_command"] or row["pane_id"])


def window_rows(panes):
    """{window_id: [rows by pane_index]}; window options are the same on
    every pane of a window, so rows[0] answers for all of them."""
    windows = {}
    for row in panes.values():
        windows.setdefault(row["window_id"], []).append(row)
    for rows in windows.values():
        rows.sort(key=lambda r: int(r["pane_index"] or 0))
    return windows


def pick_agent_pane(rows, recs):
    """The agent pane among one window's rows -> (row, "record" | "command"),
    or (None, "") when there is none we could message (see THE AGENT PANE)."""
    if not rows:
        return None, ""
    kind = rows[0]["agent_kind"]
    with_rec = [r for r in rows if r["pane_id"] in recs]
    if with_rec:
        with_rec.sort(key=lambda r: (recs[r["pane_id"]]["kind"] != kind if kind else False,
                                     r["pane_active"] != "1"))
        return with_rec[0], "record"
    cmd = [r for r in rows if AGENT_CMD.match(r["pane_current_command"])
           and (cmd_kind(r["pane_current_command"]) not in MARKED_KINDS
                or cmd_kind(r["pane_current_command"]) == kind)]
    cmd.sort(key=lambda r: (cmd_kind(r["pane_current_command"]) != kind if kind else False,
                            r["pane_active"] != "1"))
    return (cmd[0], "command") if cmd else (None, "")


def agent_target(pick, head, recs):
    """A saved target's identity (target_in, limit-add): enough for locate()."""
    rec = recs.get(pick["pane_id"], {})
    return {
        "pane_id": pick["pane_id"],
        "window_id": head["window_id"],
        "location": pick["location"],
        "label": label_of(pick),
        "kind": rec.get("kind") or head["agent_kind"] or cmd_kind(pick["pane_current_command"]),
        "session_id": rec.get("session_id", ""),
        "pid": rec.get("pid"),
        "pane_pid": pick["pane_pid"],   # the pane's identity when there is no session id (locate)
        "pane_cmd": pick["pane_current_command"],   # ... with the agent it ran then
    }


def target_in(rows, recs, why):
    """The saved target for the agent in one window's rows, or None when no
    pane there is one we could message."""
    pick, how = pick_agent_pane(rows, recs)
    if pick is None:
        return None
    head = rows[0]
    t = dict(agent_target(pick, head, recs), why=why, found_by=how)
    if head.get("agent_child"):
        t["parent"] = head["agent_child"]   # an external subagent's live parent
    if head.get("agent_pause_voided") and head["agent_paused"].isdigit():
        # Still paused from a voided set (its own work is still out): a PAUSE
        # this agent does not take must leave it so (unmark_missed).
        t["orphan_flag"] = head["agent_paused"]
    return t


class Plan(typing.NamedTuple):
    """Who a PAUSE goes to (plan_pause)."""
    targets: list        # the key tells them, and counts them
    kids: list           # subagents the targets stop: saved targets with `parent` and `root`
    below: list          # {parent, label} of those, and of one with no agent pane yet (pause_text)
    unidentified: list   # something to stop, but no pane we could message
    idle: list           # the other agent windows, with agent-status's why (dry-run)


def plan_pause(asked=None):
    """The cheap half of a pause, its one look at tmux, the records and
    agent-status. The key runs it for the box and again as the PAUSE goes out:
    meanwhile an agent finished, got a dialog, or started a subagent. asked
    (the window ids the box stood for) then keeps it to them and the families
    below them.

    A subagent is its parent's to stop only if that parent is told itself. Else
    (a dialog, no pane to message) it is a target like any agent."""
    panes, recs, agents = list_panes(), agent_records(), status_agents()
    windows, plan = window_rows(panes), Plan([], [], [], [], [])
    with readable_list():
        stop, line = to_stop(agents), {w: family_line(w, agents) for w in windows}
        root = {}   # of each agent that is told: the target at the top of its family
        for w in sorted(windows, key=lambda w: len(line[w])):   # parents first
            rows = windows[w]
            if w not in agents and not any(r["pane_id"] in recs for r in rows):
                continue   # not an agent window at all
            if all(r["session_name"] == MASTER for r in rows):
                continue
            head = {"window_id": w, "location": rows[0]["location"], "label": label_of(rows[0])}
            if w not in stop:
                plan.idle.append(dict(head, state=agents[w]["v"]["pausable"]["why"] if w in agents
                                      else "no agent state"))
                continue
            t, parent = target_in(rows, recs, stop[w]), agents[w]["family"]["parent"]
            if parent in root and agents[w]["v"]["paused_by_parent"]["value"] is True:
                plan.below.append({"parent": parent, "label": head["label"]})
                if t:
                    root[w] = root[parent]
                    plan.kids.append(dict(t, parent=parent, root=root[w]))
            elif asked is not None and set(asked).isdisjoint(line[w]):
                continue
            elif t:
                root[w] = w
                plan.targets.append(dict(t, result="sending", detail=""))
            else:
                plan.unidentified.append(dict(head, why=stop[w]))
    return plan


def locate(t, panes, recs):
    """Where a saved target lives now -> (pane_id | None, note). Its own pane
    if it still exists and (when a session id was saved) still runs that
    session; else a pane now running that session (a tmux-resurrect restore
    renumbers panes); else gone.

    With no session id (the command fallback: an opencode TUI with no
    record) the pane id alone is not identity: a server restored by
    tmux-resurrect numbers panes from %0 again, so the saved %7 can be
    another agent, which got the RESUME while the paused one was dropped
    (2026-10-22). Such a pane counts only while its pane_pid is the saved
    one. A target saved before pane_pid was recorded has none to compare
    and keeps the old trust.

    pane_pid is the SHELL's pid when the agent was started from one, so it
    survives Mack quitting that agent and starting another in the same
    pane (2026-10-22 review). So the pane must also still run the same kind
    of agent (pane_current_command, as saved, else the target's kind) and
    carry no session record: a record there means another, identified agent
    lives in it now. A record with no session id (a Claude whose record
    Grok's compat hooks overwrote) identifies nobody else; and a record that
    names the target's own pid (live: records count only while their pid
    is) IS that agent, with or without a session id by now.

    A subagent is often paused as it starts, before its first record (a Codex
    writes none until its first prompt). Its tab was made for it alone, so the
    same shell under the same parent is enough."""
    sid = t.get("session_id") or ""
    pane = t.get("pane_id")
    note = "pane gone"
    if pane in panes:
        if not sid:
            rec = recs.get(pane, {})
            if t.get("pid") and rec.get("pid") == t.get("pid"):
                return pane, ""   # the same live pid there (a record lives only with it)
            row = panes[pane]
            saved = t.get("pane_pid")
            if is_kid(t) and saved and row["pane_pid"] == saved and row["agent_child"] == t["parent"]:
                return pane, ""
            cmd = row.get("pane_current_command") or ""
            kind = cmd_kind(t["pane_cmd"]) if t.get("pane_cmd") else t.get("kind")
            same = (not saved or row.get("pane_pid") == saved) \
                and not recs.get(pane, {}).get("session_id") \
                and bool(AGENT_CMD.match(cmd)) and (not kind or cmd_kind(cmd) == kind)
            if same:
                return pane, ""
            return None, "pane now runs something else"
        cur = recs.get(pane, {}).get("session_id")
        if cur == sid:
            return pane, ""
        note = "pane now runs another session" if cur else "pane no longer runs that agent"
    if sid:
        for p, rec in recs.items():
            if p in panes and rec.get("session_id") == sid:
                return p, "moved from %s" % pane
    return None, note


# ------------------------------------------------------------- MCP client

class McpError(Exception):
    """tmux-mcp said no (bad token, an HTTP error status, a refused tool)."""


class McpUnreachable(McpError):
    """Nothing could be sent: the connection itself was refused. The only case
    where kickstarting tmux-mcp is the right advice."""


class McpUncertain(McpError):
    """The request may have been delivered, but no usable reply came back (a
    timeout, a reset, a malformed response). tmux-mcp never aborts a
    message_agent when its client goes away, so for a tool call this means
    "probably reached": the target is saved, because a stray RESUME is
    harmless and a paused agent nobody resumes is not. Never answered with a
    kickstart: that would drop the messages tmux-mcp is holding."""


class Mcp:
    """The smallest Streamable-HTTP MCP client that can call one tool: one
    session for all calls, responses as JSON or SSE. Thread-safe for call()."""

    def __init__(self, url, token):
        self.url, self.token = url, token
        self.sid = None
        self.version = "2025-06-18"
        self.ids = itertools.count(1)
        self.id_lock = threading.Lock()

    def _headers(self):
        h = {"Content-Type": "application/json",
             "Accept": "application/json, text/event-stream",
             "Authorization": "Bearer " + self.token}
        if self.sid:
            h["mcp-session-id"] = self.sid
            h["mcp-protocol-version"] = self.version
        return h

    def _send(self, payload, timeout, method="POST"):
        data = json.dumps(payload).encode() if payload is not None else None
        req = urllib.request.Request(self.url, data=data, method=method, headers=self._headers())
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.headers, r.read().decode("utf-8", "replace")
        except urllib.error.HTTPError as e:
            if e.code == 401:
                raise McpError("tmux-mcp rejected the token (%s)" % TOKEN_FILE)
            raise McpError("tmux-mcp HTTP %d" % e.code)
        except urllib.error.URLError as e:
            # urllib wraps errors from connecting and sending; only a refused
            # or impossible connection proves nothing went out.
            if isinstance(e.reason, (ConnectionRefusedError, FileNotFoundError, socket.gaierror)):
                raise McpUnreachable("tmux-mcp unreachable (%s), fix: %s" % (e.reason, KICK))
            raise McpUncertain("no reply from tmux-mcp (%s)" % (e.reason,))
        except (OSError, http.client.HTTPException) as e:
            # Raised from reading the response (timeout, reset, IncompleteRead,
            # BadStatusLine, RemoteDisconnected...): the request was written.
            raise McpUncertain("no reply from tmux-mcp (%s: %s)" % (type(e).__name__, e))

    @staticmethod
    def _response(body, want):
        """The JSON-RPC response with id `want`, from a JSON or SSE body."""
        docs = []
        s = body.strip()
        if s.startswith("{") or s.startswith("["):
            try:
                docs.append(json.loads(s))
            except ValueError:
                pass
        else:
            data = []
            # Not splitlines(): it also splits on U+2028/U+0085/\x1c-\x1e,
            # which JSON.stringify leaves raw inside strings.
            for line in body.replace("\r\n", "\n").split("\n") + [""]:
                if line.startswith("data:"):
                    data.append(line[5:].lstrip())
                elif not line.rstrip("\r") and data:   # not strip(): it eats U+0085 etc.
                    try:
                        docs.append(json.loads("\n".join(data)))
                    except ValueError:
                        pass
                    data = []
        for d in docs:
            for m in (d if isinstance(d, list) else [d]):
                if isinstance(m, dict) and m.get("id") == want and ("result" in m or "error" in m):
                    return m
        raise McpUncertain("tmux-mcp sent no response to request %s" % want)

    def _next_id(self):
        with self.id_lock:
            return next(self.ids)

    def open(self):
        rid = self._next_id()
        headers, body = self._send({
            "jsonrpc": "2.0", "id": rid, "method": "initialize",
            "params": {"protocolVersion": self.version, "capabilities": {},
                       "clientInfo": {"name": "agent-pause", "version": "1"}}}, 10)
        m = self._response(body, rid)
        if "error" in m:
            raise McpError("tmux-mcp initialize failed: %s" % m["error"].get("message"))
        self.sid = headers.get("mcp-session-id")
        if not self.sid:
            raise McpError("tmux-mcp gave no session id")
        self.version = (m.get("result") or {}).get("protocolVersion") or self.version
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"}, 10)

    def call(self, name, args, timeout=None):
        timeout = timeout or CALL_TIMEOUT
        rid = self._next_id()
        _, body = self._send({"jsonrpc": "2.0", "id": rid, "method": "tools/call",
                              "params": {"name": name, "arguments": args}}, timeout)
        return self._response(body, rid)

    def close(self):
        if not self.sid:
            return
        try:
            self._send(None, 5, method="DELETE")
        except McpError:
            pass
        self.sid = None


def classify(resp):
    """message_agent's reply -> (status, detail): sent | held | failed."""
    if "error" in resp:
        return "failed", str((resp["error"] or {}).get("message") or "error")
    res = resp.get("result") or {}
    text = " ".join(c.get("text", "") for c in res.get("content") or []
                    if isinstance(c, dict) and c.get("type") == "text").strip()
    first = text.split("\n")[0] if text else ""
    if first.startswith("NOT CONFIRMED in "):   # (isError, but probably submitted)
        return "unknown", first
    if res.get("isError"):
        return "failed", first or "error"
    if first.startswith("held for"):
        return "held", first
    if first.startswith("sent to"):
        # tmux-mcp checks that a Claude took a channel message (its
        # transcript shows the <channel> event, 2026-12-10); "not confirmed"
        # = it had no transcript to check, so it may not have landed.
        if "not confirmed" in first:
            return "unknown", first
        return "sent", first
    return "failed", first or "empty reply"


REACHED = ("sent", "held", "unknown")   # "unknown" = no reply, probably delivered


def held_reason(detail):
    """tmux-mcp's why from a held reply ("held for @x (loc, pane %N): <why>.
    It will be delivered…") -> "<why>", or a generic one. The sidebar reads
    the same format (8a0b766), so it stays tmux-mcp's verbatim text."""
    m = re.match(r"held for \S+ \([^)]*\): (.*)$", detail or "", re.S)
    why = m.group(1).split(" It will be delivered")[0].strip().rstrip(".") if m else ""
    return why or "its prompt box is not free: look at its tab"


def deliver(mcp, jobs, msg, on_result=None, urgent=False):
    """jobs [(key, pane_id)] -> {key: (status, detail)}, concurrently (each
    delivery spends ~400 ms in tmux-mcp's draft guard); msg is the text, or a
    function key -> text. Never raises: every
    job gets a status - sent | held | failed | unknown (see McpUncertain;
    anything unexpected counts as unknown too, since it may have gone out).
    on_result(key, (status, detail)) is called as each one lands (progress).
    urgent (the PAUSE; Mack: "pause should override that hold"): tmux-mcp
    sends it along with a half-written draft, behind a note, instead of
    holding it until the box clears; to a Claude it first interrupts a
    running turn and Escapes a menu or dialog, and only one Escape does not
    clear (or the limit dialog, answered here) still holds it."""
    args = {"raw": True}
    if urgent:
        args["urgent"] = True

    def one(key, pane):
        try:
            text = msg(key) if callable(msg) else msg
            return classify(mcp.call("message_agent", dict(args, message=text, pane=pane)))
        except McpUncertain as e:
            return "unknown", str(e)
        except McpError as e:
            return "failed", str(e)
        except Exception as e:
            return "unknown", "%s: %s" % (type(e).__name__, e)
    out = {}
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=min(8, max(1, len(jobs)))) as ex:
            futs = {ex.submit(one, key, pane): key for key, pane in jobs}
            for f in concurrent.futures.as_completed(futs):
                out[futs[f]] = f.result()
                if on_result:
                    try:
                        on_result(futs[f], out[futs[f]])
                    except Exception:
                        pass   # progress is display only
    except Exception as e:   # e.g. no threads: whatever did not report may have gone out
        for key, _ in jobs:
            out.setdefault(key, ("unknown", "%s: %s" % (type(e).__name__, e)))
    return out


def open_mcp():
    try:
        token = TOKEN_FILE.read_text().strip()
    except OSError:
        raise McpError("tmux-mcp token missing (%s): is tmux-mcp installed and running?" % TOKEN_FILE)
    if not token:
        raise McpError("tmux-mcp token empty (%s)" % TOKEN_FILE)
    m = Mcp(MCP_URL, token)
    try:
        m.open()
    except BaseException:
        m.close()   # initialize may have left a session behind
        raise
    return m


# ---------------------------------------------------------------- state

def now_iso():
    return datetime.now().astimezone().isoformat(timespec="seconds")


def load_state():
    try:
        d = json.loads(STATE.read_text())
    except FileNotFoundError:
        return None
    except (OSError, ValueError) as e:
        log({"mode": "warn", "message": "unreadable %s: %s" % (STATE, e)})
        return None
    return d if isinstance(d, dict) and isinstance(d.get("targets"), list) else None


def saved_agents(st):
    """Every agent a saved set holds: its targets and the subagents they stop."""
    return st["targets"] + (st.get("kids") or [])


def is_kid(t):
    """A saved subagent its parent stops, not a target of the key's own."""
    return "root" in t


def tops(targets):
    """The ones Mack is told of and counts: all but the parents' subagents."""
    return [t for t in targets if not is_kid(t)]


def write_json(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=str(path.parent), prefix="." + path.name + ".")
    try:
        with os.fdopen(fd, "w") as f:
            json.dump(obj, f, indent=2)
            f.write("\n")
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


@contextlib.contextmanager
def file_lock(path, wait=0):
    """The flock on path, waiting up to `wait` s for a holder; yields whether
    it got it."""
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    with open(path, "a") as f:
        deadline = time.time() + wait
        while True:
            try:
                fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                held = True
            except OSError:
                held = False
            if held or time.time() >= deadline:
                break
            time.sleep(0.1)
        yield held


def log(entry):
    try:
        STATE_DIR.mkdir(parents=True, exist_ok=True)
        if LOG.exists() and LOG.stat().st_size > 1_000_000:
            os.replace(LOG, LOG.with_name("log.1"))
        with open(LOG, "a") as f:
            f.write(json.dumps(dict({"ts": now_iso()}, **entry)) + "\n")
    except OSError:
        pass


def short(label, n=18):
    return label if len(label) <= n else label[:n - 1] + "…"


def names(items, n=4):
    shown = ", ".join(short(t["label"]) for t in items[:n])
    return shown + (" +%d" % (len(items) - n) if len(items) > n else "")


# -------------------------------------------------- external subagents
# The PAUSE a parent passes on to its subagents' tabs (EXTERNAL SUBAGENTS in
# the header; docs/agent-pause.md). plan_pause decides who they are.

def pause_text(window_id, below):
    """The PAUSE for one agent: with the command that stops its own
    subagents when it has any among `below`."""
    mine = [k for k in below if k["parent"] == window_id]
    if not mine:
        return PAUSE_MSG
    return PAUSE_MSG + PAUSE_KIDS_MSG % (names(mine, len(mine)), shlex.quote(os.path.abspath(__file__)),
                                         shlex.quote(window_id))


def tellers(window_id, agents):
    """{window id of each subagent at work under `window_id`: the window id of
    who has to tell it}, the nearest agent above it that is told itself. One
    with a dialog is passed over, so what it left running is not missed. Not
    those the key tells itself (PROGRESS)."""
    prog = read_progress() or {}
    by_key = {t.get("window_id") for t in prog.get("targets") or [] if t.get("result") in ("sending", *REACHED)} \
        if prog.get("mode") == "pause" else set()
    stop = to_stop(agents)
    lines = {w: family_line(w, agents)[1:] for w in stop if w not in by_key}
    return {w: next(x for x in line if x == window_id or x in stop)
            for w, line in lines.items() if window_id in line}


def kids_to_stop(window_id, agents):
    """Who works under `window_id` now -> (kids, below): the saved targets it
    has to tell itself, one we cannot message already `failed`; and everyone
    below it, for the kids' own PAUSE (pause_text)."""
    windows, recs = window_rows(list_panes()), agent_records()
    with readable_list():
        below = [{"window_id": w, "parent": p, "label": agents[w]["label"] or w}
                 for w, p in tellers(window_id, agents).items()]
    return [target_in(windows.get(k["window_id"], []), recs, "") or dict(k, result="failed", detail="no agent pane")
            for k in below if k["parent"] == window_id], below


def stop_kids(window_id):
    """`stop-kids`, run by the parent in `window_id` as its PAUSE told it to:
    the PAUSE to each of its subagents still at work, one that started after
    the press too. After a void as well: the family stays paused then.
    -> (lines to print, all reached?)."""
    over = ["this pause is over: nothing sent"], True
    flag = pause_flag(window_id)
    if not flag:
        return over
    agents = status_agents()
    kids, below = kids_to_stop(window_id, agents)
    if not kids:
        return ["none of your subagents is still working"], True
    send, error = [k for k in kids if k.get("pane_id")], ""
    try:
        mcp = open_mcp()
    except McpError as e:
        for k in send:
            k["result"], k["detail"] = "failed", str(e)
    else:
        with contextlib.closing(mcp):
            # Started after the press, so without its flag. Looked up before the
            # parent's: a resume in between would make all of them late.
            late = [k for k in send if pause_flag(k["pane_id"]) != flag]
            if not pause_flag(window_id):   # resumed while this got ready
                return over
            mark_paused([k["pane_id"] for k in late], True)
            res = deliver(mcp, [(k["window_id"], k["pane_id"]) for k in send],
                          lambda w: pause_text(w, below), urgent=True)
            for k in send:
                k["result"], k["detail"] = res.get(k["window_id"], ("unknown", "no result"))
            unmark_missed([k for k in late if k["result"] not in REACHED])
            reached = [k for k in send if k["result"] in REACHED]
            late = [k for k in late if k["result"] in REACHED]
            if late or pause_flag(window_id) != flag:
                error = settle_kids(mcp, family_line(window_id, agents), reached, late)
    log({"mode": "stop-kids", "window": window_id, "targets": kids, "error": error})
    lines = ["PAUSE %s: %s" % (k["result"], k["label"]) if k["result"] in REACHED else
             "PAUSE FAILED: %s (%s, %s)" % (k["label"], k["window_id"], k["detail"]) for k in kids]
    return lines + ([error] if error else []), not error and all(k["result"] in REACHED for k in kids)


# s stop-kids waits for the press that told its parent to finish (one
# unanswered delivery takes CALL_TIMEOUT).
SETTLE_WAIT = 90


def settle_kids(mcp, line, reached, late):
    """Bring the subagents stop_kids reached in line with the pause as it is
    now, under the press lock. It holds: the late ones join the saved set, or
    no RESUME would find them. It was voided: all stay paused, as orphans. It
    was resumed: all go on. line: the parent and who is above it
    (family_line). -> an error, or ""."""
    window_id = line[0]
    with file_lock(LOCK, SETTLE_WAIT) as held:
        if not held:
            return "NOT SAVED (the pause key is busy): send a RESUME yourself, later, to %s" % names(late or reached)
        st, flag = load_state(), pause_flag(window_id)
        if st and flag == "on":
            # The parent may be late itself and not saved yet: look above it.
            roots = {t["window_id"]: t.get("root") or t["window_id"] for t in saved_agents(st)}
            root = next((roots[w] for w in line if w in roots), window_id)
            for k in late:
                k.pop("orphan_flag", None)
            write_json(STATE, dict(st, kids=(st.get("kids") or []) + [dict(k, parent=window_id, root=root) for k in late]))
            post_state_change()
        elif flag == "voided":
            mark_voided([k["pane_id"] for k in reached])
        else:
            mark_paused([k["pane_id"] for k in reached], False, unless_limited=True)
            deliver(mcp, [(k["window_id"], k["pane_id"]) for k in reached], RESUME_MSG)
    return ""


# ---------------------------------------------------------------- modes

# PROGRESS (progress.json): what the press in flight is doing, for the popup
# that opens BEFORE delivery starts (Mack: it must appear at once, not after
# the seconds tmux-mcp takes). One record per press, rewritten as each result
# lands: {press, mode, done, outcome, message, targets[] with "result"}, the
# result "sending" until that target's delivery returns. Display data, but for
# stop-kids, which reads whom the key tells itself (tellers): paused.json
# alone still decides the toggle, and is written only once
# a pause has reached someone, so a pause in flight (lock held) or one that
# reached nobody never reads as "a resumable set exists". outcome, set with
# done: paused | failed (pause), resumed | not_resumed | failed (resume).

def new_press():
    return "%d-%d" % (int(time.time() * 1000), os.getpid())


class Progress:
    """Writes progress.json for one press; thread-safe (results land from the
    delivery threads)."""

    # The sidebar reads the file on the STATE NOTICE, so each write posts it:
    # at once, then at most every NOTICE_EVERY seconds (results can land
    # together), the last one of a burst by a timer, the final write always.
    NOTICE_EVERY = 0.15

    def __init__(self, press, mode, targets, extra=()):
        self.press, self.mode, self.targets, self.extra = press, mode, targets, list(extra)
        self.lock = threading.Lock()
        self.notice_lock = threading.Lock()
        self.noticed, self.notice_timer = 0.0, None
        self.write()

    def notice(self, final=False):
        with self.notice_lock:
            wait = self.noticed + self.NOTICE_EVERY - time.monotonic()
            if not final and wait > 0:
                if self.notice_timer is None:
                    self.notice_timer = threading.Timer(wait, self.late_notice)
                    self.notice_timer.daemon = True
                    self.notice_timer.start()
                return
            if self.notice_timer is not None:
                self.notice_timer.cancel()
                self.notice_timer = None
            self.noticed = time.monotonic()
        post_state_change()

    def late_notice(self):
        with self.notice_lock:
            if self.notice_timer is None:
                return   # overtaken by the final one
            self.notice_timer = None
            self.noticed = time.monotonic()
        post_state_change()

    def write(self, done=False, outcome="", message=""):
        everyone = self.targets + self.extra
        with self.lock:
            try:
                write_json(PROGRESS, {"press": self.press, "mode": self.mode, "done": done,
                                      "outcome": outcome, "message": message,
                                      "targets": tops(everyone) or everyone})
            except OSError:
                return   # display data only: never let it cost a delivery
        self.notice(final=done)

    def result(self, i, res):
        with self.lock:
            self.targets[i]["result"], self.targets[i]["detail"] = res
        self.write()


def read_progress():
    try:
        d = json.loads(PROGRESS.read_text())
    except (OSError, ValueError):
        return None
    return d if isinstance(d, dict) else None


def noid_text(unidentified):
    return (" · %d working window%s had no agent pane: %s" % (
        len(unidentified), "" if len(unidentified) == 1 else "s", names(unidentified))
        if unidentified else "")


def unmark_missed(missed):
    """Undo mark_paused for those a PAUSE did not reach. One marked
    rate-limited during the delivery keeps the limit's flag (unless_limited:
    tmux tests it in the same call)."""
    mark_paused([t["pane_id"] for t in missed if not t.get("orphan_flag")], False, unless_limited=True)
    # A voided set's agent this PAUSE missed was paused before the press and
    # stays so: its own flag back, an orphan again (void_pause) - unless it
    # was marked limited meanwhile, whose <since> must stand (RATE LIMITS).
    # One call per pane, the test in it, as everywhere.
    orphans = [t for t in missed if t.get("orphan_flag")]
    for t in orphans:
        p = t["pane_id"]
        try:
            tmux("if-shell", "-F", "-t", p, "#{?#{@agent_limit},0,1}",
                 "set-option -w -t %s @agent_paused %d ; set-option -w -t %s @agent_pause_voided %d"
                 % (p, int(t["orphan_flag"]), p, int(time.time())), check=False)
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
    if orphans:
        # After mark_paused's notice (and mark_paused([]) posts none): the
        # put-back flag is a paused verdict again.
        post_state_change()


def finish_pause(client, prog, plan):
    """The slow half: deliver PAUSE to the plan's targets, write paused.json
    (those it reached, and their kids) and the final progress. The kids are
    flagged with the targets, but told by their parents. -> (message line,
    paused?)."""
    targets, kids, unidentified = plan.targets, plan.kids, plan.unidentified
    entry = {"mode": "pause", "client": client, "unidentified": unidentified}
    noid = noid_text(unidentified)
    try:
        mcp = open_mcp()
    except McpError as e:
        for t in targets:
            t["result"], t["detail"] = "failed", str(e)
        msg = "⏸ pause failed, nothing sent: %s" % e
        prog.write(True, "failed", msg)
        log(dict(entry, message=msg, targets=targets))
        return msg, False
    mark_paused([t["pane_id"] for t in [*targets, *kids]], True)
    try:
        res = deliver(mcp, [(i, t["pane_id"]) for i, t in enumerate(targets)],
                      lambda i: pause_text(targets[i]["window_id"], plan.below),
                      on_result=prog.result, urgent=True)
    finally:
        mcp.close()
    for i, t in enumerate(targets):
        # A job with no result at all may still have gone out: unknown.
        t["result"], t["detail"] = res.get(i, ("unknown", "no result"))
    ok = [t for t in targets if t["result"] in REACHED]
    bad = [t for t in targets if t["result"] not in REACHED]
    # A parent that was not told stops nobody: its subagents are missed too.
    reached = {t["window_id"] for t in ok}
    missed = bad + [k for k in kids if k["root"] not in reached]
    kids = [k for k in kids if k["root"] in reached]
    unmark_missed(missed)
    for t in [*targets, *kids]:
        t.pop("orphan_flag", None)
    held = [t for t in ok if t["result"] == "held"]
    unsure = [t for t in ok if t["result"] == "unknown"]
    if not ok:
        msg = "⏸ pause failed: no agent took the message (%s: %s)%s" % (
            short(bad[0]["label"]), bad[0]["detail"], noid)
        prog.write(True, "failed", msg)
        log(dict(entry, message=msg, targets=targets))
        return msg, False
    # paused.json BEFORE the final progress: the popup reads it on "done".
    write_json(STATE, {"version": 1, "paused_at": now_iso(), "targets": ok, "kids": kids,
                       "failed": bad, "unidentified": unidentified})
    HOLDING.write_text("")   # empty: held with the set, not alone
    set_paused_option(len(ok))
    # "pausing": the PAUSE was delivered, nobody has stopped yet (the popup
    # counts the stops, from agent-status's stopped_for_pause).
    msg = "⏸ pausing %d agent%s: %s" % (len(ok), "" if len(ok) == 1 else "s", names(ok))
    if held:
        # Said by name, with tmux-mcp's reason: the PAUSE is urgent, so a
        # draft no longer holds it - what does is a dialog or no prompt box,
        # and the agent keeps working until Mack deals with it (2026-10-21:
        # one waited 6 min while the banner said "still working").
        msg += " · WAITING on %s" % "; ".join(
            "%s (%s)" % (short(t["label"]), held_reason(t.get("detail", ""))) for t in held)
    if unsure:
        msg += " · %d unconfirmed (no reply; saved anyway)" % len(unsure)
    if bad:
        msg += " · FAILED %d: %s" % (len(bad), names(bad))
    # tmux-mcp's "(channel down: pasted instead; …)": a Claude launched with
    # the channel lost its connection, so it got a paste (2026-12-04: one
    # sat held 41 s). Its tab wants a restart.
    # "(channel down: claude did not take the channel event, so it was resent
    # by paste; …)": the channel went out but the Claude never took it (a
    # deaf channel, 2026-12-09 17:53: the PAUSE vanished while "sent"), so
    # tmux-mcp pasted the same PAUSE once. Delivered, and said so.
    resent = [t for t in targets if "resent by paste" in (t.get("detail") or "")]
    down = [t for t in targets if "channel down" in (t.get("detail") or "") and t not in resent]
    if resent:
        msg += " · channel dead, resent by paste: %s" % names(resent)
    if down:
        msg += " · channel down: %s" % names(down)
    msg += noid
    prog.write(True, "paused", msg)
    log(dict(entry, message=msg, targets=targets, kids=kids))
    return msg, True


def plan_resume(st):
    """The cheap half of a resume: where each saved agent is now, the
    subagents their parents stopped (is_kid) included. -> (live, gone), copies
    of the saved targets with resume_pane/note."""
    panes, recs = list_panes(), agent_records()
    live, gone = [], []
    for t in saved_agents(st):
        pane, note = locate(t, panes, recs)
        t = dict(t, resume_pane=pane, resume_note=note)
        if pane and limit_handover(panes[pane]):
            # Rate-limited since the pause (its reply's turn hit the limit): a
            # RESUME would only spend a turn on the same error. limited.json
            # takes it over (finish_resume) and it stays paused.
            lim = parse_limit(panes[pane]["agent_limit"])
            t["limit_since"] = lim[2] if lim else 0
            t["result"] = "limited"
            t["detail"] = ("rate-limited until %s" % fmt_local(lim[0]) if lim and lim[0]
                           else "rate-limited (no reset time: only Mack can move it on)")
            live.append(t)
        elif pane:
            t["result"], t["detail"] = "sending", ""
            live.append(t)
        else:
            t["result"], t["detail"] = "gone", note
            gone.append(t)
    return live, gone


def do_resume(client, st):
    """A whole resume (Enter in the PAUSE popup). -> (message, "resume" | None)."""
    live, gone = plan_resume(st)
    msg, reached = finish_resume(client, Progress(new_press(), "resume", live, gone), st, live, gone)
    return msg, ("resume" if reached else None)


def resume_line(ok, handed, bad, gone, dropped, keep):
    """A resume's message line: who was resumed, and what became of the rest. Pure."""
    if ok:
        msg = "▶ resumed %d agent%s: %s" % (len(ok), "" if len(ok) == 1 else "s", names(ok))
    elif handed:
        msg = "▶ nothing resumed"
    else:
        msg = "▶ resume reached no agents"
    if handed:
        msg += " · " + "; ".join("%s %s" % (short(t["label"]), t["detail"]) for t in handed[:4])
    unsure = [t for t in ok if t["result"] == "unknown"]
    if unsure:
        msg += " · %d unconfirmed (no reply)" % len(unsure)
    if gone:
        msg += " · gone %d: %s" % (len(gone), names(gone))
    if dropped:
        msg += " · %d dropped after %d misses" % (len(dropped), max(t["miss_count"] for t in dropped))
    if bad:
        msg += " · FAILED %d: %s" % (len(bad), names(bad))
    if keep:
        msg += " · %d still paused — press prefix P again to retry" % len(keep)
    return msg


def finish_resume(client, prog, st, live, gone):
    """The slow half of a resume. -> (message line, reached anyone?)."""
    saved = st["targets"]
    entry = {"mode": "resume", "client": client, "paused_at": st.get("paused_at")}
    # A rate-limited target (plan_resume) gets no RESUME and keeps its flag.
    sendable = [(i, t) for i, t in enumerate(live) if t["result"] != "limited"]
    if sendable:
        try:
            mcp = open_mcp()
        except McpError as e:
            # Nothing was sent: keep the saved set so the next press retries.
            for t in live:
                t["result"], t["detail"] = "failed", str(e)
            msg = "▶ resume failed, still paused (%d): %s" % (len(saved), e)
            prog.write(True, "failed", msg)
            log(dict(entry, message=msg, targets=live + gone))
            return msg, False
        mark_paused([t["resume_pane"] for _, t in sendable], False)
    # A gone agent is no longer in its old pane (closed, or the pane now runs
    # another session: /clear, another /resume, a restart). If that pane is
    # still there its flag must go, or every later Stop in it reads paused.
    # The agent itself stays saved for a retry, wherever it turns up.
    closed = []
    if gone:
        try:
            alive = set(list_panes())
            # One whose tab is closed was its parent's to close: nothing to
            # retry. Not after a restart of tmux, when no old pane is there.
            if server_started() <= stamp(st.get("paused_at")):
                closed = [t for t in gone if is_kid(t) and t.get("pane_id") not in alive]
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError):
            alive = set()
        mark_paused([t.get("pane_id") for t in gone if t.get("pane_id") in alive], False)
    if sendable:
        try:
            parents = {t["parent"] for _, t in sendable if is_kid(t)}
            res = deliver(mcp, [(i, t["resume_pane"]) for i, t in sendable],
                          lambda i: RESUME_MSG + (RESUME_KIDS_MSG if live[i]["window_id"] in parents else ""),
                          on_result=prog.result)
        finally:
            mcp.close()
        for i, t in sendable:
            t["result"], t["detail"] = res.get(i, ("unknown", "no result"))
    ok = [t for t in live if t["result"] in REACHED]
    handed = [t for t in live if t["result"] == "limited"]
    bad = [t for t in live if t["result"] not in REACHED and t["result"] != "limited"]
    # The limited ones leave the saved set and keep their flag, rewritten to
    # their limit's <since> (the indicator clears only that value on the
    # turn's outcome). limited.json resumes them once their limit lifts: the
    # merge, and the LIMIT text for any that already has, run once the
    # pause lock is released (limit_after_press), so no press waits on them.
    for t in handed:
        if t.get("limit_since"):
            mark_paused([t["resume_pane"]], True, stamp=t["limit_since"])
    LIMIT_LATER.append({"handed": [t["resume_pane"] for t in handed], "resumed_any": bool(ok),
                        "paused_at": st.get("paused_at")})
    # Only the agents the RESUME reached leave the saved set, so a resume that
    # reached nobody can never turn into a fresh pause. A miss (failed or
    # gone) is kept until it has missed MISS_DROP times AND for MISS_AGE s
    # (see the constants), then dropped so it cannot wedge resume mode.
    now = time.time()
    # A subagent missed here is one of the key's own from now on: its parent
    # may be running again.
    missed = bad + [t for t in gone if t not in closed]
    for t in missed:
        t.pop("root", None)
        t["miss_count"] = int(t.get("miss_count") or 0) + 1
        t["first_miss_at"] = float(t.get("first_miss_at") or now)
    dropped = [t for t in missed
               if t["miss_count"] >= MISS_DROP and now - t["first_miss_at"] >= MISS_AGE]
    for t in dropped:
        t["dropped"] = True
        t["detail"] += " (missed %d times: dropped)" % t["miss_count"]
    keep = [t for t in missed if not t.get("dropped")]
    # A refused RESUME leaves that agent paused: its flag goes back on (a gone
    # one has no pane to flag; a dropped one is no longer paused at all).
    mark_paused([t["resume_pane"] for t in bad if not t.get("dropped")], True, repause=True)
    attempts = int(st.get("resume_attempts") or 0) + 1
    end_hold()   # Mack is back, whoever this resume missed
    # What Mack is told (LAST is the popup's) leaves out the subagents, their
    # parents' business, unless only they were reached. The log has everyone.
    shown = tops if tops(ok + handed) else list
    write_json(LAST, dict(st, resumed_at=now_iso(), resume=shown(live) + tops(gone),
                          still_paused=len(keep), resume_attempts=attempts))
    if keep:
        strip = ("resume_pane", "resume_note", "result", "detail")
        write_json(STATE, dict(st, resume_attempts=attempts, kids=[],
                               targets=[{k: v for k, v in t.items() if k not in strip} for t in keep]))
    else:
        try:
            STATE.unlink()
        except FileNotFoundError:
            pass
    set_paused_option(len(keep))
    msg = resume_line(shown(ok), shown(handed), bad, tops(gone), dropped, keep)
    # Nobody reached: the open popup shows NOT RESUMED, never a green claim.
    # A hand-over to limited.json is not a failure: they left the saved set.
    prog.write(True, "resumed" if ok or handed else "not_resumed", msg)
    log(dict(entry, message=msg, targets=live + gone))
    return msg, bool(ok or handed)


def toggle(client, resume_only=False, expect=None, asked=None):
    """The key. Under the lock: the cheap plan, progress.json, the popup
    (launched, not waited for), then delivery and the final state. A second
    press while this one delivers finds the lock held ("busy"), so it can
    never read a half-made pause as a resumable set. resume_only (the
    sidebar's click, `resume`): with no saved set it does nothing, so a click
    on a banner that just went stale can never turn into a fresh pause.
    expect ("pause" | "resume" | "none", from press_key): what Mack was asked.
    If the saved set appeared or went meanwhile (another client paused or
    resumed), nothing is sent, so a yes to PAUSE never RESUMEs. asked: the
    window ids the box stood for. The count can shrink from what Mack said yes
    to, and one that went idle meanwhile gets nothing; only within a family may
    the PAUSE move to another agent (plan_pause)."""
    popup = None
    with file_lock(LOCK) as held:
        if not held:
            display(client, "⏸ pause key busy — the last press is still sending", "warn")
            log({"mode": "busy", "client": client})
            return
        st = load_state()
        press = new_press()
        saved = bool(st and st["targets"])
        # Looked at only when a PAUSE could follow.
        plan = None if saved or resume_only or expect == "resume" else plan_pause(asked)
        found = "resume" if saved else "pause" if plan and plan.targets else "none"
        if expect and expect != found:
            msg = "⏸ agents changed while asking — nothing done, press again"
            log({"mode": "stale", "client": client, "asked": expect, "message": msg})
        elif saved:
            live, gone = plan_resume(st)
            prog = Progress(press, "resume", live, gone)
            popup = open_popup(client, "resume", press)
            msg = finished(prog, lambda: finish_resume(client, prog, st, live, gone))
        elif resume_only:
            msg = "▶ nothing is paused — nothing to resume"
            if held_alone():
                end_hold()
                msg = "▶ snoozes and scheduled runs are on again"
            log({"mode": "resume", "client": client, "message": msg, "targets": []})
        elif plan.targets:
            prog = Progress(press, "pause", plan.targets,
                            [dict(u, result="unidentified") for u in plan.unidentified])
            popup = open_popup(client, "pause", press)
            msg = finished(prog, lambda: finish_pause(client, prog, plan))
        else:
            if held_alone():
                end_hold()
                msg = "▶ snoozes and scheduled runs are on again"
            else:
                HOLDING.write_text("%d\n" % time.time())
                msg = ("⏸ no agents are working. Snoozes and scheduled runs wait until you're back"
                       " (press again to undo)")
            msg += noid_text(plan.unidentified)
            log({"mode": "pause", "client": client, "unidentified": plan.unidentified,
                 "message": msg, "targets": []})
    # The line too whenever the popup is NOT still up: it never opened, or
    # Mack pressed Esc while it was sending - then nothing else would tell him.
    if not popup_still_up(popup):
        display(client, msg, "warn" if "WAITING on " in msg else "info")
    # Then a resume's limit half (RATE LIMITS), outside the lock (a pause
    # press meanwhile is not turned away as busy) and after the resume's own
    # toast (its staggers must not hold that up): its outcome, a toast of its own.
    tail = limit_after_press()
    if tail:
        display(client, tail.lstrip(" ·"))
    start_release(client)


# The key asks first (Mack, 2026-11-23): Space goes ahead, any other key
# cancels. A popup and not a menu (a menu ignores keys it has no item for) or
# confirm-before (it draws on the status line, which is off with the sidebar).
# dash, stty and dd rather than this file: the box must be up at once, and a
# Space typed before it reads is kept (stty does not flush). Only an exit of
# ASK_YES is a yes, so a popup that never opened, was killed, or lost its
# client sends nothing.
ASK_YES = 42
ASK_ROWS = 6
ASK_WIDTH = 46
ASK_SH = ("printf '\\033[?25l'; printf '%%s' \"$1\"; stty raw -echo; "
          "k=$(dd bs=1 count=1 2>/dev/null; echo .); "
          "[ \"$k\" = ' .' ] && exit %d; exit 0" % ASK_YES)


def ask_lines(mode, targets):
    """The confirm box's rows: who, then the keys. Pure."""
    def clean(s):
        return "".join(c if c.isprintable() else " " for c in s)
    who = [fit(clean(t["label"]), ASK_WIDTH - 6) for t in targets[:ASK_ROWS]]
    if len(targets) > ASK_ROWS:
        who.append("+%d more" % (len(targets) - ASK_ROWS))
    return ([""] + ["  " + w for w in who] + [""]
            + ["  \x1b[1mspace\x1b[0m %s  \x1b[2m·  any other key cancels\x1b[0m" % mode])


def ask(client, mode, targets):
    """Show the box on client and wait for one key -> (yes, error text)."""
    if not client:
        return False, "no client to ask on"
    lines = ask_lines(mode, targets)
    n = len(targets)
    # A status message showing on the client blanks a popup (open_popup).
    subprocess.run(["tmux", "display-message", "-c", client, "-d", "1", ""],
                   capture_output=True, timeout=10)
    time.sleep(0.05)
    r = subprocess.run(["tmux", "display-popup", "-c", client, "-E", "-b", "rounded",
                        "-w", str(ASK_WIDTH), "-h", str(len(lines) + 3),
                        "-x", "#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}", "-y", "C",
                        "-s", "bg=#1e1e2e,fg=#cdd6f4",
                        "-S", "fg=%s" % (PEACH if mode == "pause" else GREEN),
                        "-T", " %s %d agent%s? " % (mode, n, "" if n == 1 else "s"),
                        "/bin/dash", "-c", ASK_SH, "dash", "\r\n".join(lines)],
                       stdin=subprocess.DEVNULL, capture_output=True, text=True)
    return r.returncode == ASK_YES, r.stderr.strip()


def press_key(client):
    """prefix P: ask, then toggle. The lock is NOT held while the box is up,
    so an unanswered one blocks nothing; toggle looks again, at what was asked
    alone."""
    st, asked = load_state(), None
    if st and st["targets"]:
        mode, targets = "resume", st["targets"]
    else:
        plan = plan_pause()
        targets = plan.targets
        asked = [t["window_id"] for t in targets + plan.unidentified]
        mode = "pause" if targets else "none"
    if mode != "none":
        yes, err = ask(client, mode, targets)
        if not yes:
            log({"mode": "cancel", "client": client, "asked": mode, "detail": err})
            if err:
                display(client, "⏸ could not ask (%s) — nothing done" % err, "warn")
            return
    toggle(client, expect=mode, asked=asked)


def finished(prog, finish):
    """Run a press's slow half. If it raises, mark the press done first, so
    the open popup stops spinning "sending" and shows the error (a pause
    whose paused.json did get written still counts as paused), then let the
    error reach main's handler (log + message line)."""
    try:
        return finish()[0]
    except BaseException as e:
        err = "pause key error: %s: %s (log: %s)" % (type(e).__name__, e, LOG)
        outcome = "paused" if prog.mode == "pause" and load_state() else "failed"
        prog.write(True, outcome, err)
        raise


# ------------------------------------------------- dismiss and void
# After the lid opens, or when a pause never settles (Mack, 2026-10-21 and
# 11-25): the notch's ring, cyan or still violet, can be DISMISSED without
# resuming anyone - the saved set, the sidebar's banner and every paused row
# stay - and the whole pause can be VOIDED: the set is forgotten and nobody is messaged, so the next press is a fresh PAUSE,
# never a RESUME of them. The agents themselves stay paused (Mack,
# 2026-10-28: a void cancels the resume, not the pause): @agent_paused and the
# `paused` state are left, and @agent_pause_voided marks the flag an orphan
# that only Mack's own prompt into that window ends (the tab hook's PAUSE
# VOIDED). Both run under the toggle's lock, so they never interleave with a
# press.

def under_lock(client, fn):
    """fn() under the press lock -> its message, or the "busy" line."""
    with file_lock(LOCK) as held:
        return fn() if held else "⏸ pause key busy — the last press is still sending"


def post_state_change():
    """The STATE NOTICE: agent-status serve republishes on it (the tab bar,
    the spaces), and the sidebar and CuaNotch redraw instead of their next
    poll. $AGENT_STATE_NOTICE names it (empty: post nothing), as in every
    other writer, so a test can isolate it."""
    name = os.environ.get("AGENT_STATE_NOTICE", "com.mackhaymond.tmux.agent-state")
    if not name:
        return
    try:
        subprocess.run(["notifyutil", "-p", name], capture_output=True, timeout=5)
    except (OSError, subprocess.SubprocessError):
        pass


def dismiss_glow(client):
    """Turn off the notch's pause ring, the violet pulse of a pause that never
    settles as well as the cyan "all paused": `glow_dismissed_at` in
    paused.json, until the set is resumed, voided or replaced. Nothing else
    changes. -> message."""
    def run():
        st = load_state()
        if not st or not st["targets"]:
            return "⏸ nothing is paused — no glow to dismiss"
        if not st.get("glow_dismissed_at"):
            write_json(STATE, dict(st, glow_dismissed_at=now_iso()))
            post_state_change()
        log({"mode": "dismiss", "client": client, "paused_at": st.get("paused_at")})
        return "⏸ glow dismissed — %d still paused (prefix P resumes)" % len(st["targets"])
    return under_lock(client, run)


def mark_voided(panes):
    """@agent_pause_voided = <epoch> on each pane's window that still carries
    the pause key's flag (docs/agent-pause.md, "Dismiss and void"): that flag
    is an orphan now, which no RESUME will ever clear, so the tab hook drops
    both on Mack's own next prompt there. Never on a rate-limited window: its
    flag is the limit's (RATE LIMITS), resumed by limited.json. The test is
    tmux's own, in the same call as the write. One call per pane, as
    mark_paused; cosmetic, so it never raises."""
    now = str(int(time.time()))
    try:
        for p in [p for p in dict.fromkeys(panes) if p]:
            tmux("if-shell", "-F", "-t", p, "#{?#{@agent_limit},0,#{?#{@agent_paused},1,0}}",
                 "set-option -w -t %s @agent_pause_voided %s" % (p, now), check=False)
    except (OSError, subprocess.SubprocessError):
        pass


def void_pause(client):
    """Forget the saved set without messaging anyone: paused.json goes, the
    record is kept in paused.last.json as `voided_at`, and the next press is
    a fresh PAUSE. The agents stay PAUSED: no @agent_paused or @agent_state
    is touched, so every surface still shows them paused; each flagged window
    gets @agent_pause_voided (mark_voided) instead, which Mack's own prompt
    there ends. -> message, or None when an open PAUSE popup will say it:
    its VOIDED view. A line then would be a tmux message wherever no sidebar
    shows the client, and tmux 3.7c draws no popup frame under one (see
    open_popup), so VOIDED (3 s) would never show behind the 6 s line
    (2026-10-22 review)."""
    def run():
        st = load_state()
        if not st or not st["targets"]:
            if held_alone():
                end_hold()
                return "▶ snoozes and scheduled runs are on again"
            return "⏸ nothing is paused — nothing to void"
        try:
            panes, recs = list_panes(), agent_records()
            found = [locate(t, panes, recs) for t in saved_agents(st)]
        except (OSError, RuntimeError, subprocess.SubprocessError):
            panes, found = None, []
        # Where each agent is now, else its old pane while that is still
        # there (a flagged window whose record is gone is still paused). An
        # old pane that now runs ANOTHER agent (locate's "another session" /
        # "something else") is not the paused one: its flag goes, as the
        # resume clears a gone target's pane, or that unrelated conversation
        # would show paused for good. Never a limited one's: that flag is
        # its own limit's.
        where, others, subs = [], [], set()
        if panes is not None:
            for t, (p, note) in zip(saved_agents(st), found):
                old = t.get("pane_id") if t.get("pane_id") in panes else None
                if p:
                    where.append(p)
                elif old and ("another session" in note or "something else" in note):
                    others.append(old)
                elif old:
                    where.append(old)
                if is_kid(t):
                    subs.add(p or old)
        mark_paused(others, False, unless_limited=True)
        mark_voided(where)
        # still_paused: the windows still flagged (a limited one too: it
        # stays paused, by its limit). Unknown (tmux failed): all of them.
        if panes is None:
            n = len(st["targets"])
        else:
            n = len({panes[p]["window_id"] for p in where if panes[p]["agent_paused"] and p not in subs})
        write_json(LAST, dict(st, voided_at=now_iso(), still_paused=n))
        end_hold()
        try:
            STATE.unlink()
        except FileNotFoundError:
            pass
        set_paused_option(0)
        post_state_change()
        msg = "⏸ pause voided: %d agent%s paused, won't be resumed" % (
            n, " stays" if n == 1 else "s stay")
        log({"mode": "void", "client": client, "paused_at": st.get("paused_at"), "message": msg,
             "still_paused": n, "targets": st["targets"]})
        return None if pause_view_open() else msg
    return under_lock(client, run)


# ----------------------------------------- scheduled runs held by a pause

# HOLDING: nothing starts itself (docs/agent-pause.md, "Scheduled runs and
# snoozes wait"). agent-gate.sh, agent-tab-indicator.sh and snooze.sh ask the
# same two files. On from the PAUSE to the first resume that got its messages
# out (Mack is back, even if one agent was missed and stays saved) or a void.
def holding():
    return HOLDING.exists() and (STATE.exists() or held_alone())


# A press with nobody working saves no set (every reader takes an empty one
# for "not paused"), but the lid is about to shut all the same: HOLDING holds
# by itself then, with the press's epoch in it. No banner says it is on, so it
# must end without Mack: hold_tick, on the snooze timer's minute.
def held_alone():
    """The epoch of a press that holds with no saved set, else 0."""
    try:
        return int(HOLDING.read_text().strip() or 0)
    except (OSError, ValueError):
        return 0


def hold_tick():
    """End a hold with no saved set once Mack is back at the Mac: he used its
    keyboard, mouse or trackpad since the last wake, or, if it never slept,
    HOLD_GRACE after the press. Never "the lid is open" or "a full wake"
    (plugging in a dock wakes it fully with the lid shut, 2026-12-26
    16:27:43). Not before tmux is up and restored: a restart's held runs would
    find no tab."""
    since = held_alone()
    idle = hid_idle() if since else None
    if idle is None:
        return
    now, wake = time.time(), sysctl_time("kern.waketime")
    boot, slept = sysctl_time("kern.boottime"), sysctl_time("kern.sleeptime")
    if max(wake, boot, slept) >= since:
        # The idle count may stand still in a sleep, so it is held against
        # the time awake, never turned into a clock time.
        if slept > wake or idle >= now - max(wake, boot) - 2:
            return
    elif now - idle < since + HOLD_GRACE:
        return
    try:
        pend = tmux("show-options", "-gqv", "@space_restore_pending").strip()
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return
    if pend.isdigit() and now - int(pend) < 900:
        return

    def run():
        if held_alone() == since:   # not a press's since
            end_hold()
            log({"mode": "hold-end", "since": since, "message": "Mack is back"})
    under_lock("", run)
    start_release("", in_tmux=True)   # launchd kills what its tick leaves behind


def hid_idle():
    """Seconds since the last keyboard, mouse or trackpad use; None unknown.
    AGENT_PAUSE_IDLE replaces the look (tests)."""
    v = os.environ.get("AGENT_PAUSE_IDLE")
    if v:
        return float(v)
    try:
        out = subprocess.run(["/usr/sbin/ioreg", "-r", "-c", "IOHIDSystem", "-d", "1", "-w", "0"],
                             capture_output=True, text=True, timeout=5).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    m = re.search(r'"HIDIdleTime"\s*=\s*(\d+)', out)
    return int(m.group(1)) / 1e9 if m else None


def end_hold():
    try:
        HOLDING.unlink()
    except FileNotFoundError:
        pass


def start_release(client, in_tmux=False):
    """The held runs, handed over by a process of its own: a press never waits
    on their deliveries, and neither the popup closing nor CuaNotch's deadline
    on a void can cut them short. It toasts the outcome itself."""
    try:
        if holding() or not HELD_DIR.is_dir() or not any(HELD_DIR.glob("*.[ht]*")):
            return
        cmd = [sys.executable, os.path.abspath(__file__), "release-held", "--toast", client or ""]
        if in_tmux:
            tmux("run-shell", "-b", "AGENT_PAUSE_STATE_DIR=%s %s"
                 % (shlex.quote(str(STATE_DIR)), shlex.join(cmd)))
            return
        subprocess.Popen(cmd,
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, start_new_session=True)
    except Exception as e:
        log({"mode": "warn", "message": "release held: %s: %s" % (type(e).__name__, e)})


def read_held():
    """{(session id, prompt): [run]} of agent-gate.sh's held/*.held: "<epoch>
    <pane>", then the hook's payload. A .taken is a release that died: back
    to .held first (held.lock is ours, so nobody is on it). It may have been
    delivered already: twice beats never. One that cannot be read is put
    aside as .bad."""
    for f in HELD_DIR.glob("*.taken"):
        os.rename(f, f.with_suffix(".held"))
    runs = {}
    for f in sorted(HELD_DIR.glob("*.held")):
        try:
            head, body = f.read_text().split("\n", 1)
            d = json.loads(body)
            run = {"path": f, "at": int(head.split()[0]), "prompt": str(d["prompt"])}
            runs.setdefault((str(d["session_id"]), run["prompt"]), []).append(run)
        except FileNotFoundError:
            pass   # the gate took it back
        except (OSError, ValueError, KeyError, TypeError, IndexError) as e:
            log({"mode": "warn", "message": "unreadable held run %s: %s" % (f, e)})
            try:
                os.rename(f, f.with_suffix(".bad"))
            except OSError:
                pass
    return runs


def move_held(group, suffix):
    """Rename a group's files (None: delete them) -> the runs that were there."""
    done = []
    for r in group:
        try:
            if suffix:
                to = r["path"].with_suffix(suffix)
                os.rename(r["path"], to)
                r["path"] = to
            else:
                r["path"].unlink()
            done.append(r)
        except OSError:
            pass
    return done


def held_message(run, times):
    when = datetime.fromtimestamp(run["at"]).strftime("%b %-d, %-I:%M %p")
    return ("[pause key] Your own scheduled prompt fired %s while Mack had the agents paused, "
            "so it was held. The pause is over: run it now%s. The prompt:\n\n%s"
            % ("%d times (last %s)" % (times, when) if times > 1 else when,
               ", once" if times > 1 else "", run["prompt"]))


# A session with no live record is given this long to come up (a restore after
# a restart rewrites the records one by one) before its held run is dropped.
GONE_WAIT = float(os.environ.get("AGENT_PAUSE_GONE_WAIT") or 90)


def release_held(wait=False):
    """Hand the held runs to their agents, found by session id. The same
    prompt held several times runs once. Each is claimed (.taken) just before
    it goes out, and a new pause stops the rest. One that could not be
    delivered stays for the next press or `release-held`. wait: for a release
    already running, which read held/ before what this one is for came in.
    -> the toast's words."""
    if holding() or not HELD_DIR.is_dir():
        return ""
    sent, gone, kept, err, mcp = 0, 0, 0, "", None
    with open(STATE_DIR / "held.lock", "a") as lf:
        try:
            fcntl.flock(lf.fileno(), fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        except OSError:
            return "another release is running: try again in a minute"
        runs, deadline = read_held(), time.time() + GONE_WAIT
        try:
            while runs and not holding():
                panes = {r["session_id"]: p for p, r in agent_records().items() if r["kind"] == "claude"}
                late = time.time() >= deadline
                for key in [k for k in runs if k[0] in panes or late]:
                    if holding():
                        break
                    group, pane = move_held(runs.pop(key), ".taken"), panes.get(key[0])
                    if not group:
                        continue
                    if not pane:
                        result, detail = "gone", "no live tab runs this session"
                    else:
                        try:
                            mcp = mcp or open_mcp()
                            result, detail = deliver(mcp, [(0, pane)], held_message(group[-1], len(group)))[0]
                        except McpError as e:
                            result, detail = "failed", str(e)
                    log({"mode": "release-held", "session_id": key[0], "pane": pane, "times": len(group),
                         "result": result, "detail": detail, "prompt": key[1][:200]})
                    if result in REACHED:
                        sent += 1
                        move_held(group, None)
                    elif result == "gone":
                        gone += 1
                        move_held(group, None)
                    else:
                        kept, err = kept + 1, detail
                        move_held(group, ".held")
                if runs and not late:
                    time.sleep(min(2, max(0.05, deadline - time.time())))
        finally:
            if mcp:
                mcp.close()
    said = []
    if sent:
        said.append("▶ started %d scheduled run%s held by the pause" % (sent, "" if sent == 1 else "s"))
    if gone:
        said.append("%d held run%s dropped: its session is gone" % (gone, "" if gone == 1 else "s"))
    if kept:
        said.append("%d held run%s not delivered (%s), kept for the next press"
                    % (kept, "" if kept == 1 else "s", err))
    return " · ".join(said)


def release_toast(client):
    said = release_held(wait=True)
    # A toast can hide an open popup's last view (void_pause): let it go first.
    end = time.time() + 15
    while said and pause_view_open() and time.time() < end:
        time.sleep(0.5)
    if said:
        display(client, said)


# --------------------------------------------------------- rate limits
# RATE LIMITS (docs/agent-pause.md, "Rate-limited agents"). An agent whose
# turn hit a usage limit is a PAUSED agent with a reason, not a second state
# machine: the tab indicator (the watcher, for codex) writes @agent_paused,
# @agent_limit "<resets_at> <type> <since>" and @agent_state paused, then
# runs `limit-add <window>` in the background. limited.json is that set,
# apart from the pause key's paused.json. `limit-tick`, which the watcher
# spawns when @agent_limit_due comes, cswap switches account or the machine
# wakes, sends each one LIMIT_RESUME_MSG once its limit has lifted.
#
# Its own lock (limit.lock), never the pause key's: a press must not wait
# behind a staggered delivery, and nothing here ever holds both. A toggle's
# resume only decides, under the pause lock, which saved targets are handed
# over; the merge and any LIMIT text run after it lets go (limit_after_press).
# Nor is the pause lock ever probed: the key takes it LOCK_NB, so even a brief
# hold here would turn Mack's press away as busy. A press in flight is read
# from progress.json instead (pause_in_flight).

LIMITED = STATE_DIR / "limited.json"
LIMIT_LOCK = STATE_DIR / "limit.lock"
# codexbar-usage-status.sh's published cache (its "The published cache"):
# the root is Claude's block, with `account`, `updated_at` (epoch s; moves
# with any reading), `fetched_at` (our own endpoint fetch only) and, per
# window family (session / weekly / scoped), `<family>_used` (percent, or
# null) and `<family>_locked`.
USAGE = HOME / ".cache/codexbar-tmux/usage.json"
SWAP_SEQ = HOME / ".claude-swap-backup/sequence.json"   # cswap rewrites it on a switch
LIMIT_RESUME_MSG = (
    "[limit] Your usage limit has reset. Continue the task you were working on when the "
    "limit was reached; do not repeat work that is already complete.")
# s after resets_at before the wall-clock rule fires: Claude's own
# auto-continue comes at reset + 30-90 s, and it must win (no double prompt).
LIMIT_GRACE = 120
WAKE_GRACE = 30          # s after a wake or boot: the network is still coming up
DNS_TIMEOUT = 2.0
LIMIT_MAX_ATTEMPTS = 3   # RESUMEs before a target waits for Mack (lifted, one notify)
LIMIT_BACKOFF = 120      # s after attempt n before the next: LIMIT_BACKOFF * 2**(n-1)
LIMIT_RETRY = 60         # s to the next tick when something due could not be acted on
LIMIT_STAGGER = float(os.environ.get("AGENT_PAUSE_LIMIT_STAGGER") or 5)
# A RESUME tmux-mcp HELD (a draft or dialog in the box) sits in its per-pane
# queue, undeduplicated, until the box clears or for up to 2 h (its
# HOLD_MAX_MS). It counts as reached and is never sent again while a copy may
# be waiting; one still not landed after LIMIT_HELD_LIFT s is lifted (one
# notify) for Mack instead.
LIMIT_HELD_MAX = 2 * 3600
LIMIT_HELD_LIFT = 600
# A re-mark more than this long after our last RESUME is a new limit episode,
# not that RESUME's false lift (which re-marks within minutes): its attempt
# count starts over.
LIMIT_EPISODE_GAP = 900
# A cswap switch lands before usage.json describes the new account (the
# publisher catches up on its status tick, every 15 s), so the watcher's one
# tick on the switch sees nothing yet. While a switch is newer than a
# target's since and usage.json is not, look again every LIMIT_SWITCH_POLL s,
# for at most LIMIT_SWITCH_WAIT s after the switch.
LIMIT_SWITCH_POLL = 20
LIMIT_SWITCH_WAIT = 300
# While the limited account is the one in use, the tick re-reads it this
# often for an early reset (early_eligible): Anthropic sometimes resets a
# window hours before its resets_at, and no clock, switch or pool moment
# fires for that.
LIMIT_EARLY_POLL = 300
SCOPED_TYPES = ("seven_day_opus", "seven_day_sonnet")
# THE POOL (docs/agent-pause.md, "Pool-aware resume"). cswap pools Claude
# accounts; codexbar-usage-status.sh publishes each one's window under
# usage.json `<family>_pace.members` ({slot, used, cap, resets_at, as_of}).
# A target limited on account A is free once the account Claude uses NOW
# (sequence.json's activeAccountNumber: usage.json's `account` lags) is
# another one with headroom: its window reset POOL_GRACE s ago (no fresh
# reading needed: a reset is a reset), or a trusted reading taken after the
# limit shows it POOL_MIN_HEADROOM points under its cap (100 minus its
# weeklyReservePct; 100 for an account Mack chose inside its reserve).
POOL_GRACE = 90          # s after a member's reset: cswap's 60 s tick has re-read it
POOL_MIN_HEADROOM = 2    # points under the effective cap
USAGE_FRESH = 1800       # s: an older reading (or usage.json) proves nothing
USAGE_DEAD = 7 * 86400   # s: a usage.json this old is ignored, today's rules only
SWITCH_SETTLE = 45       # s after a switch: Claude Code's keychain cache (~30 s)
SWAP_STATE = HOME / ".claude-swap-backup/autoswitch_state.json"   # cswap's reserveOverride
# The limit dialog (Claude's /rate-limit-options, opened by the limit itself
# when no native auto-continue armed): tmux-mcp's answer_limit_dialog
# recognises it and presses one key. At limit-add, "wait" arms Claude's own
# wait for the reset (auto-resume on) and "dismiss" closes it (off); right
# before a RESUME it is always "dismiss" (limit_send). Its reply's first line:
# "answered: …", "no dialog", "unknown: …" (some other screen: send
# nothing) or "not answered: …"; a missing tool or a refusal falls back to
# plain delivery (tmux-mcp's draft guard holds a RESUME behind a dialog).
DIALOG_TOOL = "answer_limit_dialog"
DIALOG_WAIT, DIALOG_DISMISS = "wait", "dismiss"
DIALOG_TIMEOUT = 30
DIALOG_DELAY = float(os.environ.get("AGENT_PAUSE_DIALOG_DELAY") or 2)   # s: it opens after StopFailure
# A resume press's limit half, queued under the pause lock by finish_resume
# and run by limit_after_press once the lock is released.
LIMIT_LATER = []


def clock():
    """Now, for the limit engine. AGENT_PAUSE_NOW (epoch s) fixes it (tests)."""
    try:
        return float(os.environ.get("AGENT_PAUSE_NOW") or time.time())
    except ValueError:
        return time.time()


def sysctl_time(key):
    """A kern.*time value (epoch s), 0 when it cannot be read. Full path: the
    snooze timer's PATH has no /usr/sbin. AGENT_PAUSE_TIMES, "key=epoch …",
    replaces them all (tests)."""
    v = os.environ.get("AGENT_PAUSE_TIMES")
    if v:
        return float(dict(x.split("=") for x in v.split()).get(key, 0))
    try:
        out = subprocess.run(["/usr/sbin/sysctl", "-n", key], capture_output=True, text=True,
                             timeout=5).stdout
    except (OSError, subprocess.SubprocessError):
        return 0.0
    m = re.search(r"\bsec\s*=\s*(\d+)", out)
    return float(m.group(1)) if m else 0.0


def last_wake():
    """The last wake or boot (epoch s): the later of kern.waketime and
    kern.boottime, the pair the sidebar reads for "ready to resume". 0 when
    neither can be read. AGENT_PAUSE_WAKETIME replaces both (tests)."""
    v = os.environ.get("AGENT_PAUSE_WAKETIME")
    if v:
        try:
            return float(v)
        except ValueError:
            return 0.0
    best = 0.0
    for key in ("kern.waketime", "kern.boottime"):
        try:   # "{ sec = 1761500000, usec = 0 } Sun Oct 26 ..."
            out = subprocess.run(["sysctl", "-n", key], capture_output=True, text=True,
                                 timeout=5).stdout
        except (OSError, subprocess.SubprocessError):
            continue
        m = re.search(r"\bsec\s*=\s*(\d+)", out)
        if m:
            best = max(best, float(m.group(1)))
    return best


def resolves(host):
    """Does `host` resolve within DNS_TIMEOUT? getaddrinfo has no timeout of
    its own, so it runs in a daemon thread that is abandoned if slow.
    AGENT_PAUSE_DNS: "ok", "fail", or a comma list of the hosts that resolve
    (tests)."""
    v = os.environ.get("AGENT_PAUSE_DNS")
    if v:
        return v == "ok" or host in v.split(",")
    box = []

    def look():
        try:
            socket.getaddrinfo(host, 443, proto=socket.IPPROTO_TCP)
            box.append(True)
        except (OSError, UnicodeError):
            pass
    th = threading.Thread(target=look, daemon=True)
    th.start()
    th.join(DNS_TIMEOUT)
    return bool(box)


# The kinds whose limits are no Claude account's (their own type, set by the
# indicator's kind_limit): no cswap account is ever stored on them, and their
# wake check asks their own provider's host.
OWN_LIMIT_KINDS = ("grok", "copilot", "agy")
LIMIT_HOSTS = {"grok": "api.x.ai", "copilot": "api.githubcopilot.com", "agy": "cloudcode-pa.googleapis.com",
               "codex": "chatgpt.com"}


def own_limit(t):
    """A target whose limit no Claude account holds (grok, copilot, agy, by
    kind or by limit type). Pure."""
    return any(k in (t.get("type"), t.get("kind")) for k in OWN_LIMIT_KINDS)


def limit_host(t):
    for k in (*OWN_LIMIT_KINDS, "codex"):
        if k in (t.get("type"), t.get("kind")):
            return LIMIT_HOSTS[k]
    return "api.anthropic.com"


def cswap_blind(t):
    """A target no cswap switch can free: codex, grok, copilot or agy (cswap
    swaps Claude accounts only). Pure."""
    return t.get("type") == "codex" or any(k in (t.get("type"), t.get("kind")) for k in ("grok", "copilot", "agy"))


# CODEX (docs/agent-pause.md, "Codex tabs"). cswap never frees a codex limit,
# but codex-pool does: codex-limit hit (from the indicator/watcher) records
# the login the tab ran on in codex-pool.json `tabs[<window>].account` and
# swaps the live login when another saved one has room. A codex target is then
# "pool" once the live login is not its own and has room (limit_send restarts
# the tab on it first: a running Codex never re-reads auth.json), and "early"
# when its own login is live and an ENDPOINT reading taken after the limit
# shows room before resets_at. codex-limit tick (run by limit-tick while a
# codex target waits) keeps codex-pool.json fresh, swaps when a saved login
# came free, and polls the endpoint for the early case (every 300 s for the
# first 30 min of a wait, then every 30 min, doubled on battery).
CODEX_POOL_JSON = Path(os.environ.get("AGENT_PAUSE_CODEX_POOL") or HOME / ".cache/codexbar-tmux/codex-pool.json")
CODEX_LIMIT = os.environ.get("AGENT_PAUSE_CODEX_LIMIT") or str(HOME / ".local/bin/codex-limit")
# s: a restart waits up to 10 s for agent-refresh's lock, reads the composer
# (30 s) and builds the resume line (30 s), waits 30 s for the exit, 60 s for
# the new process and 30 s for its composer, plus its tmux calls: ~190 s at
# worst, ~370 s with a draft carried (up to 90 s each to read it and put it
# back). Killing it midway could leave the tab at a bare shell (codex-limit
# types the resume itself on the next try then, from its journal), so the
# timeout is well past that.
CODEX_TIMEOUT = 600
CODEX_POLL_SLOW = 1800   # s: the early poll's interval once a wait passed 30 min


def is_codex(t):
    return t.get("type") == "codex" or t.get("kind") == "codex"


def codex_live(cpv):
    """codex-pool.json's entry for the live login, or {}. Pure."""
    live = cpv.get("live")
    return next((a for a in cpv.get("accounts") or [] if isinstance(a, dict) and a.get("key") == live and live), {})


def codex_tab_account(t, cpv):
    tab = (cpv.get("tabs") or {}).get(t.get("window_id")) or {}
    return tab.get("account") if isinstance(tab, dict) else None


def codex_eligible(t, now, cpv):
    """"pool" (another login is live and has room), "early" (its own login is
    live and an endpoint reading after the limit shows room, before
    resets_at), or "". Pure."""
    acct, live = codex_tab_account(t, cpv), cpv.get("live")
    a = codex_live(cpv)
    if not acct or not live or not a or not is_num(a.get("room")) or a["room"] < POOL_MIN_HEADROOM:
        return ""
    if acct != live:
        return "pool"
    ep, resets = num(a.get("endpoint_at")), int(num(t.get("resets_at")))
    if ep > num(t.get("since")) and now - ep <= USAGE_FRESH and (resets <= 0 or now < resets - LIMIT_MATCH):
        return "early"
    return ""


def codex_due(t, now, cpv):
    """The next moment codex-limit tick may free this target: while its login
    is live, every LIMIT_EARLY_POLL s for the first 30 min of the wait, then
    every CODEX_POLL_SLOW s (the early poll backs off the same way in
    codex-limit), and at a saved login's window reset (the earliest such +
    POOL_GRACE). None when nothing is known. Pure."""
    if t.get("lifted_at"):
        return None
    acct, live = codex_tab_account(t, cpv), cpv.get("live")
    if not acct or not live:
        return None
    if acct != live:
        return now
    waited = now - num(t.get("since") or now)
    at = [now + (LIMIT_EARLY_POLL if waited < 1800 else CODEX_POLL_SLOW)]
    for a in cpv.get("accounts") or []:
        if isinstance(a, dict) and a.get("saved") and a.get("key") != live and is_num(a.get("free_at")) \
                and a["free_at"] + POOL_GRACE > now:
            at.append(a["free_at"] + POOL_GRACE)
    return min(at)


def codex_run(*args, timeout=CODEX_TIMEOUT):
    """codex-limit ARGS -> (rc, first line). A missing script is (127, why)."""
    if not os.access(CODEX_LIMIT, os.X_OK):
        return 127, "no %s" % CODEX_LIMIT
    try:
        r = subprocess.run([CODEX_LIMIT, *args], capture_output=True, text=True, timeout=timeout,
                           stdin=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError) as e:
        return 1, "%s: %s" % (type(e).__name__, e)
    return r.returncode, (r.stdout.strip().splitlines() or [""])[-1]


def parse_limit(v):
    """@agent_limit "<resets_at> <type> <since>" -> (resets_at, type, since), or
    None. resets_at 0: unknown (a model limit, never auto-resumed). Pure."""
    parts = (v or "").split()
    if len(parts) != 3:
        return None
    try:
        return int(float(parts[0])), parts[1], int(float(parts[2]))
    except ValueError:
        return None


def fmt_local(ts):
    """A time as Mack reads it, the one format on every surface (toasts,
    refusals, the log, status/dry-run), by calendar days in local time:
    today "5:31 PM", the next six days "Tue 5:31 PM", anything else (a week
    or more on, or past) "Nov 2 5:31 PM". A bare weekday for a reset 6 days
    and 20 hours out read as today. No leading zeros."""
    if not ts:
        return "unknown"
    dt = datetime.fromtimestamp(ts)
    hm = "%d:%02d %s" % (dt.hour % 12 or 12, dt.minute, "AM" if dt.hour < 12 else "PM")
    days = (dt.date() - datetime.fromtimestamp(clock()).date()).days
    if days == 0:
        return hm
    if 1 <= days <= 6:
        return "%s %s" % (dt.strftime("%a"), hm)
    return "%s %d %s" % (dt.strftime("%b"), dt.day, hm)


def num(v):
    try:
        return float(v or 0)
    except (TypeError, ValueError):
        return 0.0


def read_json(path):
    try:
        d = json.loads(path.read_text())
    except (OSError, ValueError):
        return None
    return d if isinstance(d, dict) else None


def swap_facts():
    """-> (sequence.json's mtime or 0, usage.json's root or {})."""
    try:
        seq = SWAP_SEQ.stat().st_mtime
    except OSError:
        seq = 0.0
    usage = read_json(USAGE) or {}
    # codex-pool's view rides along under its own key (never a root field
    # of usage.json's): the codex rules read it (codex_eligible, codex_due).
    usage["codex_pool"] = read_json(CODEX_POOL_JSON) or {}
    return seq, usage


def is_num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def limit_family(typ, usage):
    """The usage.json window family a limit of this type counts against:
    "session" (five_hour), "scoped" (seven_day_opus/sonnet, while usage.json
    has a scoped reading), else "weekly". Pure."""
    if typ == "five_hour":
        return "session"
    if typ in SCOPED_TYPES and is_num(usage.get("scoped_used")):
        return "scoped"
    return "weekly"   # seven_day, overage, anything else, or no scoped reading


def swap_state(now=None):
    """cswap's own word on the pool -> {active, slots, reserve, mtime,
    override}: active the slot Claude uses now ("" unknown), slots {n:
    "<email>/<organizationUuid>"} (limited.json's `account` format),
    reserve {n: weeklyReservePct}, sequence.json's mtime, and override the
    slot Mack chose inside its weekly reserve while that still holds
    (autoswitch_state.json reserveOverride: account, until) or ""."""
    now = clock() if now is None else now
    seq = read_json(SWAP_SEQ) or {}
    try:
        mtime = SWAP_SEQ.stat().st_mtime
    except OSError:
        mtime = 0.0
    accts = seq.get("accounts") if isinstance(seq.get("accounts"), dict) else {}
    slots, reserve = {}, {}
    for n, a in accts.items():
        if isinstance(a, dict):
            if a.get("email") and a.get("organizationUuid"):
                slots[str(n)] = "%s/%s" % (a["email"], a["organizationUuid"])
            if is_num(a.get("weeklyReservePct")):
                reserve[str(n)] = float(a["weeklyReservePct"])
    act = seq.get("activeAccountNumber")
    active = str(act) if is_num(act) or (isinstance(act, str) and act.isdigit()) else ""
    ov = (read_json(SWAP_STATE) or {}).get("reserveOverride")
    override = ""
    if isinstance(ov, dict) and ov.get("account") is not None and is_num(ov.get("until")) \
            and now < ov["until"] and str(ov["account"]) == active:
        override = active
    return {"active": active, "slots": slots, "reserve": reserve, "mtime": mtime, "override": override}


def current_account(usage, sw):
    """The account Claude uses now, as limited.json stores it: cswap's
    active slot (sequence.json, the ground truth), else usage.json's
    `account` (it lags a switch). Pure."""
    return (sw or {}).get("slots", {}).get((sw or {}).get("active")) or usage.get("account")


LIMIT_MATCH = 120   # s: a limit's resets_at and its account's published reset agree within this


def limit_account(t, usage, sw):
    """The account a just-marked limit was hit on. Claude keeps the old
    account's cached token for ~30 s after a cswap switch (SWITCH_SETTLE),
    so the slot active now may not be it: first the slot whose pooled
    member for the limit's window resets when the limit does (within
    LIMIT_MATCH s); else, for a limit hit inside the settle window, not the
    new active slot (usage.json's lagging `account` if it is another one,
    or the only other slot; unknown otherwise: None); else the active
    slot (current_account). Pure."""
    slots, active = (sw or {}).get("slots", {}), (sw or {}).get("active")
    resets = num(t.get("resets_at"))
    if resets > 0:
        fam = limit_family(t.get("type"), usage)
        block = usage.get(fam + "_pace") if isinstance(usage.get(fam + "_pace"), dict) else {}
        hits = {str(m.get("slot")) for m in block.get("members") or []
                if isinstance(m, dict) and is_num(m.get("resets_at"))
                and abs(m["resets_at"] - resets) <= LIMIT_MATCH and str(m.get("slot")) in slots}
        if len(hits) == 1:
            return slots[hits.pop()]
    if active and num(t.get("since")) < num((sw or {}).get("mtime")) + SWITCH_SETTLE:
        others = [a for n, a in slots.items() if n != active]
        if usage.get("account") in others:
            return usage["account"]
        return others[0] if len(others) == 1 else None
    return current_account(usage, sw)


def pool_member(usage, fam, slot):
    """The `<fam>_pace` member for that slot ({slot, used, cap, resets_at,
    as_of}) and its block's window_minutes -> (member or None, minutes). Pure."""
    block = usage.get(fam + "_pace")
    if not isinstance(block, dict) or not slot:
        return None, 0
    for m in block.get("members") or []:
        if isinstance(m, dict) and str(m.get("slot")) == str(slot):
            return m, num(block.get("window_minutes"))
    return None, num(block.get("window_minutes"))


def usage_trusted(usage, now):
    """Are usage.json's readings worth anything? Not in the publisher's
    error state, and written within USAGE_FRESH s. Pure."""
    return usage.get("state") != "error" and now - num(usage.get("updated_at")) <= USAGE_FRESH


def eff_cap(fam, slot, usage, sw):
    """The most of a window an account may use: weekly, 100 minus its
    weeklyReservePct (sequence.json, else the member's published cap), and
    100 for the active slot Mack chose inside its reserve (cswap will not
    leave it); 100 for the other families. Pure."""
    if fam != "weekly":
        return 100.0
    if slot and slot == sw.get("override"):
        return 100.0
    if slot in sw.get("reserve", {}):
        return 100.0 - sw["reserve"][slot]
    m, _ = pool_member(usage, fam, slot)
    return float(m["cap"]) if m and is_num(m.get("cap")) else 100.0


def member_free(m, minutes, fam, now, since, trusted, cap):
    """Is this pool member's window free for a target limited at `since`?
    Free: no such window (session, used and resets_at both null: a
    weekly-only account); or it reset POOL_GRACE s ago and the reading is
    from that window (as_of within window_minutes of the reset: it has reset
    since, stale data or not); or a trusted reading taken after the limit
    shows used <= cap - POOL_MIN_HEADROOM. A missing member is not free. Pure."""
    if not m:
        return False
    used, resets, as_of = m.get("used"), m.get("resets_at"), m.get("as_of")
    if fam == "session" and used is None and resets is None:
        return True
    if is_num(resets) and now >= resets + POOL_GRACE and is_num(as_of) \
            and as_of >= resets - minutes * 60:
        return True
    return (trusted and is_num(used) and is_num(as_of) and now - as_of <= USAGE_FRESH
            and as_of > since and used <= cap - POOL_MIN_HEADROOM)


def pool_families(t, usage, slot):
    """The windows the active slot must have free for this target: weekly
    always (a five_hour target too: a free 5 h window on an exhausted week
    is no headroom); session when that slot has a session reading; scoped
    for an opus/sonnet limit when it has a scoped one. The publisher never
    pools the session window (session_pace is null, or holds one slot), so
    a slot with no session member has no session window to judge: a
    weekly-only account is judged on its weekly member alone. Pure."""
    fams = ["weekly"]
    s, _ = pool_member(usage, "session", slot)
    if s and (s.get("used") is not None or s.get("resets_at") is not None):
        fams.append("session")
    if t.get("type") in SCOPED_TYPES and pool_member(usage, "scoped", slot)[0]:
        fams.append("scoped")
    return fams


def pool_ready(t, usage, sw, now):
    """Can the pool rule judge this target at all? A Claude target with a
    reset and an account, a usage.json from a pool-aware publisher that is
    not dead, and cswap's active slot known. Pure."""
    return (not cswap_blind(t) and int(num(t.get("resets_at"))) > 0 and bool(t.get("account"))
            and isinstance(usage.get("weekly_pace"), dict)
            and now - num(usage.get("updated_at")) <= USAGE_DEAD and bool(sw and sw.get("active")))


def pool_eligible(t, now, usage, sw):
    """"pool" when the account Claude uses now is not the limited one and
    has every window the target needs free (member_free), else "". The
    limited account's own reset stays the clock rule's (LIMIT_GRACE: Claude's
    native continue goes first), and a switch younger than SWITCH_SETTLE s
    has not reached Claude yet. Codex and grok never (cswap_blind). Pure."""
    if not pool_ready(t, usage, sw, now):
        return ""
    active = sw["active"]
    if sw["slots"].get(active) == t.get("account") or now < sw["mtime"] + SWITCH_SETTLE:
        return ""
    return "pool" if slot_free(t, usage, sw, active, now) else ""


def own_slot_free(t, usage, sw, slot, now):
    """Does the limited account's own slot show room again, before its
    reset? Stricter than slot_free: every family the target needs
    (pool_families, plus the limit's own family: a five_hour limit is never
    freed by its slot's week alone) must have a member with a number for
    `used`, at least POOL_MIN_HEADROOM under its effective cap, from an
    ENDPOINT reading taken after the limit: usage.json's root describes this
    account and its `endpoint_at` is after `since` and within USAGE_FRESH.
    Not the member's `as_of`: for the active slot the publisher stamps it
    with the render time, which live merges and same-numbers confirmations
    move with no new reading (a pre-limit 98% would pass). No reset
    shortcut and no weekly-only pass: before resets_at only a reading can
    prove room. Pure."""
    if not usage_trusted(usage, now) or usage.get("account") != t.get("account"):
        return False
    since, ep = num(t.get("since")), num(usage.get("endpoint_at"))
    if not (ep > since and now - ep <= USAGE_FRESH):
        return False
    fams = set(pool_families(t, usage, slot)) | {limit_family(t.get("type"), usage)}
    for fam in fams:
        m, _ = pool_member(usage, fam, slot)
        if not (m and is_num(m.get("used"))
                and m["used"] <= eff_cap(fam, slot, usage, sw) - POOL_MIN_HEADROOM):
            return False
    return True


def early_eligible(t, now, usage, sw):
    """"early" when the account the limit was hit on is the one Claude uses
    now and a fresh reading shows its window has room again before
    resets_at: Anthropic reset the limit early (2026-12-07: weekly read 0%
    at 10:58 AM, resets_at still 5 PM, and nothing fired). Only BEFORE
    resets_at, so it never races Claude's native auto-continue (the clock
    rule's LIMIT_GRACE covers the reset itself), and not inside
    SWITCH_SETTLE of a switch back to it (Claude may still hold the other
    account's token). Not within LIMIT_MATCH of resets_at either: the
    publisher rolls a member to 0 at ITS reset, which may sit up to
    LIMIT_MATCH s off the limit's. Never an opus/sonnet limit: the
    publisher's scoped window is another model's (Fable), so no reading
    describes the window that was hit. Codex and grok never (pool_ready).
    Pure."""
    if not pool_ready(t, usage, sw, now) or t.get("type") in SCOPED_TYPES:
        return ""
    active = sw["active"]
    if sw["slots"].get(active) != t.get("account") or now < sw["mtime"] + SWITCH_SETTLE:
        return ""
    if now >= int(num(t.get("resets_at"))) - LIMIT_MATCH:
        return ""
    return "early" if own_slot_free(t, usage, sw, active, now) else ""


def slot_free(t, usage, sw, slot, now):
    """Does `slot` have every window this target needs free (pool_families,
    member_free)? A five_hour target is not judged on the active slot's
    week alone before usage.json has been written since the switch: until
    then its session_pace still describes the old slot, so a missing session
    member there proves nothing (as window_free wants a fetch since the
    switch). Pure."""
    trusted, since = usage_trusted(usage, now), num(t.get("since"))
    fams = pool_families(t, usage, slot)
    if (t.get("type") == "five_hour" and "session" not in fams and slot == sw.get("active")
            and num(usage.get("updated_at")) <= num(sw.get("mtime"))):
        return False
    for fam in fams:
        m, minutes = pool_member(usage, fam, slot)
        if not member_free(m, minutes, fam, now, since, trusted, eff_cap(fam, slot, usage, sw)):
            return False
    return True


def pool_due(t, now, usage, sw):
    """The next moment the pool could free this target, or None: the
    earliest member reset + POOL_GRACE still ahead (weekly members, session
    ones too for a five_hour limit, scoped ones for an opus/sonnet one), not
    the limited account's own (the
    clock rule has that); the end of SWITCH_SETTLE after a switch away from
    it; and, while another slot has every window the target needs free
    (slot_free) but is not active, a poll every LIMIT_SWITCH_POLL s (cswap
    should switch to it within a minute; its sequence.json trigger ticks
    too) for at most LIMIT_SWITCH_WAIT s after a stable anchor: the limit,
    the last switch, or that slot's weekly reset, whichever is latest (never
    the reading's as_of, which cswap moves on every re-read: a cswap that
    will not switch, autoswitch off or a reserve override, then got a tick
    every 20 s until the reset). NOT
    the publisher's horizons: avail(T) counts resets strictly before T, so
    its first horizon with headroom is the reset AFTER the one that frees
    the pool. Pure."""
    if t.get("lifted_at") or not pool_ready(t, usage, sw, now):
        return None
    mine = next((n for n, a in sw["slots"].items() if a == t.get("account")), None)
    fams = (["weekly"] + (["session"] if t.get("type") == "five_hour" else [])
            + (["scoped"] if t.get("type") in SCOPED_TYPES else []))
    at = []
    for fam in fams:
        block = usage.get(fam + "_pace") if isinstance(usage.get(fam + "_pace"), dict) else {}
        for m in block.get("members") or []:
            r = m.get("resets_at") if isinstance(m, dict) else None
            if is_num(r) and r > now - POOL_GRACE and str(m.get("slot")) != mine:
                at.append(r + POOL_GRACE)
    active = sw["active"]
    if sw["slots"].get(active) != t.get("account") and now < sw["mtime"] + SWITCH_SETTLE:
        at.append(sw["mtime"] + SWITCH_SETTLE)
    if (sw["slots"].get(active) == t.get("account") and t.get("type") not in SCOPED_TYPES
            and now < num(t.get("resets_at")) - LIMIT_MATCH):
        # The limited account is in use: re-read it every LIMIT_EARLY_POLL s
        # for an early reset (early_eligible), never sooner than a switch
        # back to it has settled.
        at.append(max(now + LIMIT_EARLY_POLL, sw["mtime"] + SWITCH_SETTLE))
    for n in sw["slots"]:
        if n in (active, mine) or not slot_free(t, usage, sw, n, now):
            continue
        m, _ = pool_member(usage, "weekly", n)
        r = num((m or {}).get("resets_at"))
        anchor = max(num(t.get("since")), num(sw["mtime"]), r + POOL_GRACE if r and now >= r + POOL_GRACE else 0)
        if now < anchor + LIMIT_SWITCH_WAIT:
            at.append(now + LIMIT_SWITCH_POLL)
    return min(at) if at else None


def window_free(fam, seq_mtime, usage, sw=None):
    """Is that window free on the account usage.json now describes? Its
    `<fam>_locked` is false AND either its `<fam>_used` is a number under its
    cap, or (no reading) our own fetch landed after the switch. The locked
    flags alone prove nothing right after a switch: adopting cswap's reading
    resets them to false and leaves fetched_at behind, so a switch to an
    exhausted account would pass. The cap: under 100 from an old publisher
    (no `<fam>_pace`); from a pool-aware one, POOL_MIN_HEADROOM under the
    described member's effective cap (eff_cap: a weekly reserve is not
    headroom). Pure."""
    if usage.get(fam + "_locked") is not False:
        return False
    used = usage.get(fam + "_used")
    if is_num(used):
        block = usage.get(fam + "_pace")
        if not isinstance(block, dict):
            return used < 100
        act = (sw or {}).get("active")
        m = (pool_member(usage, fam, act)[0] if act else None) or next(
            (x for x in block.get("members") or [] if isinstance(x, dict) and x.get("active")), None)
        slot = str(m.get("slot")) if m else ""
        cap = eff_cap(fam, slot, usage, sw or {}) if slot else 100.0
        return used <= cap - POOL_MIN_HEADROOM
    return num(usage.get("fetched_at")) > seq_mtime


def swap_freed(t, seq_mtime, usage, sw=None):
    """Did a cswap switch free this target? All four: a switch after it was
    marked (sequence.json newer than `since`), usage.json written after that
    switch (and not in the publisher's error state), another account than
    the one it hit the limit on, and that account's matching window free
    (window_free; for a five_hour limit its weekly window too, cap and all:
    a weekly-only account has no session reading, which proves nothing). A
    false lift re-marks it with a new `since`, so only a NEWER switch can
    free it again. Pure."""
    acct = usage.get("account")
    fam = limit_family(t.get("type"), usage)
    return (not cswap_blind(t) and seq_mtime > num(t.get("since"))
            and num(usage.get("updated_at")) > seq_mtime and usage.get("state") != "error"
            and bool(acct) and bool(t.get("account")) and acct != t.get("account")
            and window_free(fam, seq_mtime, usage, sw)
            and (fam != "session" or window_free("weekly", seq_mtime, usage, sw)))


def switch_settling(t, now, seq_mtime, usage):
    """Is a cswap switch that may free this target still waiting on
    usage.json? The switch is newer than its since, usage.json not newer
    than the switch, and the switch under LIMIT_SWITCH_WAIT s old (a
    usage.json that never settles stops the polling). Regardless of
    auto-resume: with it off, the tick must still see the lift to mark it.
    Not for a target already waiting for Mack, a codex or grok one or a
    model limit (none is freed by a switch). Pure."""
    return (not t.get("lifted_at") and not cswap_blind(t)
            and int(num(t.get("resets_at"))) > 0
            and seq_mtime > num(t.get("since")) and num(usage.get("updated_at")) <= seq_mtime
            and now < seq_mtime + LIMIT_SWITCH_WAIT)


def limit_eligible(t, now, seq_mtime, usage, sw=None):
    """Has this target's limit lifted? -> "lifted" (it was, and nothing has
    re-marked it since), "reset" (resets_at + LIMIT_GRACE has passed),
    "pool" (pool_eligible: another account Claude uses now has headroom;
    sw from swap_state, None skips it), "early" (early_eligible: the limited
    account, in use, shows room before its reset), "switch" (swap_freed), or "" (not
    yet). resets_at 0 is never eligible by the clock (a grok limit has none:
    rolling 24 h); codex by codex_eligible ("pool", "early") or the clock.
    Pure."""
    resets = int(num(t.get("resets_at")))
    if t.get("lifted_at"):
        return "lifted"
    if is_codex(t):
        c = codex_eligible(t, now, usage.get("codex_pool") or {})
        if c:
            return c
    if resets <= 0:
        return ""
    if now >= resets + LIMIT_GRACE:
        return "reset"
    if sw and pool_eligible(t, now, usage, sw):
        return "pool"
    if sw and early_eligible(t, now, usage, sw):
        return "early"
    return "switch" if swap_freed(t, seq_mtime, usage, sw) else ""


def capped(t):
    return int(num(t.get("attempts"))) >= LIMIT_MAX_ATTEMPTS


def backoff_until(t):
    """The earliest next RESUME after `attempts` of them. Pure."""
    n = int(num(t.get("attempts")))
    return num(t.get("last_attempt")) + (LIMIT_BACKOFF * 2 ** (n - 1) if n > 0 else 0)


def held_pending(t, now):
    """May a RESUME tmux-mcp held for this target still be queued? Pure."""
    return bool(t.get("held_at")) and now - num(t["held_at"]) < LIMIT_HELD_MAX


def held_stuck(t, row, now):
    """A RESUME that went out held (or with no reply) and has not landed:
    LIMIT_HELD_LIFT s on, the window is neither running nor paused again.
    It is lifted for Mack, never resent. Pure."""
    return (t.get("last_result") in ("held", "unknown") and not t.get("lifted_at")
            and bool(row) and row["agent_state"] != "running" and not row["agent_paused"]
            and now - num(t.get("last_attempt")) >= LIMIT_HELD_LIFT)


def limit_due_at(targets, auto, now, actionable=None, eligible=(), pool_at=None):
    """The earliest moment limit-tick could act on any target (epoch s), or
    None. Not counted: a target waiting for Mack (lifted with auto-resume off
    or past the cap), one with resets_at 0 and nothing lifted, and, when
    `actionable` (a set of window ids) is given, one not actionable now (its
    RESUME's turn running, Mack moved it on): only a re-mark changes that,
    and limit-add recomputes then. A target in `eligible` (window ids whose
    limit has lifted already, e.g. by a switch) waits only for its backoff,
    never for its reset; one whose held RESUME may still be queued waits for
    that to expire. pool_at {window id: moment} (pool_due) can bring a
    target's own reset forward, and is the only moment a CODEX target with
    resets_at 0 is counted at. Pure."""
    best = None
    pool_at = pool_at or {}
    for t in targets:
        wid = t.get("window_id")
        if actionable is not None and wid not in actionable:
            continue
        if t.get("lifted_at"):
            if not auto or capped(t):
                continue
            at = backoff_until(t)
        elif wid in eligible:
            at = backoff_until(t)
        elif int(num(t.get("resets_at"))) <= 0:
            # Codex only: its pool may free it (codex_due). Every other kind
            # with no reset time is left out, as it always was.
            if not is_codex(t) or pool_at.get(wid) is None:
                continue
            at = max(pool_at[wid], backoff_until(t))
        else:
            own = int(num(t["resets_at"])) + LIMIT_GRACE
            if pool_at.get(wid) is not None:
                own = min(own, pool_at[wid])
            at = max(own, backoff_until(t))
        if held_pending(t, now):
            at = max(at, num(t["held_at"]) + LIMIT_HELD_MAX)
        best = at if best is None else min(best, at)
    return best


def limit_actionable(row, loose=False):
    """May the engine message this window now? Only while it is paused, in
    the paused set (@agent_paused) and still limited. loose (Mack's own
    limit-resume): limited and not running is enough, so an agent left idle
    by a RESUME that never landed can still be resumed by hand. Pure."""
    if loose:
        return bool(row and row["agent_limit"] and row["agent_state"] != "running")
    return bool(row and row["agent_state"] == "paused" and row["agent_paused"] and row["agent_limit"])


def limit_handover(row):
    """Does a toggle's resume hand this saved target to limited.json instead
    of sending it the pause RESUME? Only while it is limited and NOT running:
    one running a [limit] turn is resumed like any running target, or its
    Stop would clear the limit and leave it paused in neither set. Pure."""
    return bool(row["agent_limit"]) and row["agent_state"] != "running"


def pause_in_flight():
    """Is a pause press delivering right now? Its paused.json is written only
    after delivery, so progress.json says it: mode pause, not done, and its
    toggle still alive (a killed one never holds this)."""
    prog = read_progress()
    return bool(prog and prog.get("mode") == "pause" and not prog.get("done")
                and press_alive(prog.get("press")) and press_age(prog.get("press")) < PRESS_MAX_AGE)


PRESS_MAX_AGE = 600   # s: no press delivers this long; an older "in flight" is a reused pid


def press_age(press):
    """Seconds since a press began (real time, not clock()): its id's
    "<ms>-" stamp, else progress.json's write time; 0 when neither reads."""
    try:
        return time.time() - int(str(press).split("-", 1)[0]) / 1000.0
    except ValueError:
        try:
            return time.time() - PROGRESS.stat().st_mtime
        except OSError:
            return 0.0


def manual_pause_active(allow=None):
    """A manual pause the limit engine must not cut across: a pause press in
    flight, or a saved set in paused.json. allow: True ignores the saved set
    (Mack's own limit-resume); a paused_at string ignores only that set (a
    resume's leftover misses)."""
    if pause_in_flight():
        return True
    if allow is True:
        return False
    if held_alone():
        return True
    st = load_state()
    return bool(st and st["targets"]) and (allow is None or st.get("paused_at") != allow)


def limit_autoresume():
    """@agent_limit_autoresume (global; agent-pause.conf sets it on). On
    unless it says off."""
    try:
        v = tmux("show-options", "-gqv", "@agent_limit_autoresume", check=False)
    except (OSError, subprocess.SubprocessError):
        v = ""
    return v.strip().lower() not in ("off", "0", "false", "no")


def set_global(opt, val):
    """A global option, or unset with val None. Cosmetic: never raises."""
    try:
        if val is None:
            tmux("set-option", "-gu", opt, check=False)
        else:
            tmux("set-option", "-g", opt, str(val), check=False)
    except (OSError, subprocess.SubprocessError):
        pass


def set_window_opt(target, opt, val):
    """A window option on the window of `target` (a pane id), or unset with
    val None. Cosmetic: never raises."""
    try:
        if val is None:
            tmux("set-option", "-wu", "-t", target, opt, check=False)
        else:
            tmux("set-option", "-w", "-t", target, opt, str(val), check=False)
    except (OSError, subprocess.SubprocessError):
        pass


def limit_lock(wait):
    """limit.lock, held for as long as limited.json is read, changed and
    written. Waits up to `wait` s for a holder; yields whether it got it."""
    return file_lock(LIMIT_LOCK, wait)


def load_limited():
    try:
        d = json.loads(LIMITED.read_text())
    except FileNotFoundError:
        d = None
    except (OSError, ValueError) as e:
        log({"mode": "warn", "message": "unreadable %s: %s" % (LIMITED, e)})
        d = None
    if not (isinstance(d, dict) and isinstance(d.get("targets"), list)):
        d = {"version": 1, "targets": []}
    return d


def save_limited(d):
    write_json(LIMITED, dict(d, version=1))


def limit_where(t, panes, recs, wins):
    """Where a limited target is now -> (row, pane to message). The pane is
    located like a paused one (locate: the session id, after a restore too);
    when it cannot be (a record lagging), the saved window still answers for
    the options, with no pane to message: (row, None). (None, None): gone."""
    pane, _note = locate(t, panes, recs)
    if pane:
        row = panes[pane]
        t.update(pane_id=pane, window_id=row["window_id"], location=row["location"])
        return row, pane
    rows = wins.get(t.get("window_id"))
    return (rows[0] if rows else None), None


def limit_target(w, panes, recs):
    """A limited window `w` (window id, or one of its panes) as a target ->
    (target, row) or (None, why)."""
    wid = panes[w]["window_id"] if w in panes else w
    rows = window_rows(panes).get(wid)
    if not rows:
        return None, "no window %s" % w
    head = rows[0]
    lim = parse_limit(head["agent_limit"])
    if not lim:
        return None, "%s is not rate-limited (no @agent_limit)" % w
    pick, _how = pick_agent_pane(rows, recs)
    t = agent_target(pick or head, head, recs)
    t.update(resets_at=lim[0], type=lim[1], since=lim[2])
    return t, (pick or head)


def limit_renew(old, resets, typ, since, account):
    """A stored target's limit from a (re-)mark. A re-mark updates resets_at,
    type, since and account and keeps attempts (each RESUME counted itself
    when it went out). A re-mark with a new since is a new limit: no longer
    lifted, its RESUME (if any) spent. One more than LIMIT_EPISODE_GAP after
    our last RESUME is not that RESUME's false lift but a new episode, so the
    attempt count starts over: a cap reached hours ago must not cap it.
    Any re-mark also drops held_at: a turn has run since, so the held copy
    has landed (or is no reason to hold back a new episode's resume).
    account: the account at mark time; None keeps the stored one.
    -> renewed?"""
    renewed = old.get("since") != since or old.get("resets_at") != resets
    last = num(old.get("last_attempt")) or num(old.get("resumed_at"))
    if renewed and last and since > last + LIMIT_EPISODE_GAP:
        old["attempts"] = 0
        for k in ("last_result", "last_attempt"):
            old.pop(k, None)
    old.update(resets_at=resets, type=typ, since=since)
    if account:
        old["account"] = account
    if renewed:
        for k in ("lifted_at", "resumed_at", "held_at"):
            old.pop(k, None)
    return renewed


def limit_merge(d, t, account):
    """Merge one marked target into limited.json's set, by window or session,
    renewing its limit (limit_renew). Any other entry for the same window or
    session is pruned: its episode has ended, this mark replaced it. An entry
    whose window now runs ANOTHER session starts over as a new target.
    A grok, copilot or agy target never carries a cswap account: those are
    Claude's, and no switch frees their limits (own_limit, cswap_blind).
    -> (the stored target, renewed?)."""
    if own_limit(t) or is_codex(t):
        account = None   # a codex tab's login lives in codex-pool.json (codex_tab_account)
    sid = t["session_id"]
    matches = [o for o in d["targets"]
               if o.get("window_id") == t["window_id"] or (sid and o.get("session_id") == sid)]
    old = next((o for o in matches if sid and o.get("session_id") == sid), matches[0] if matches else None)
    gone = {id(o) for o in matches if o is not old}
    if old is not None and sid and old.get("session_id") and old["session_id"] != sid:
        gone.add(id(old))   # another agent in that window: a new target
        old = None
    d["targets"] = [o for o in d["targets"] if id(o) not in gone]
    if old is None:
        t = dict(t, attempts=0) if own_limit(t) else dict(t, account=account, attempts=0)
        d["targets"].append(t)
        return t, True
    lim = (t.pop("resets_at"), t.pop("type"), t.pop("since"))
    old.update(t)   # where it lives now
    if own_limit(old):
        old.pop("account", None)
    return old, limit_renew(old, *lim, account)


def limit_sync(t, row, usage, sw):
    """The live @agent_limit on its window wins over the stored one, so a
    limit-add that never ran cannot leave a stale since (the cswap rule and
    the flag stamp both read it). The stored account stays: it is the one
    the limit was hit on. Only a target that has none gets one, judged for
    the live mark as limit-add would (limit_account: never the slot it
    ruled out; never for a grok, copilot or agy one: limit_merge). -> renewed?"""
    lim = parse_limit(row["agent_limit"]) if row else None
    if not lim or (lim[0], lim[1], lim[2]) == (t.get("resets_at"), t.get("type"), t.get("since")):
        return False
    keep = t.get("account") or own_limit(t) or is_codex(t)
    account = None if keep else limit_account(dict(t, resets_at=lim[0], type=lim[1], since=lim[2]), usage, sw)
    renewed = limit_renew(t, lim[0], lim[1], lim[2], account)
    if renewed and row["agent_limit_lifted"]:
        set_window_opt(row["pane_id"], "@agent_limit_lifted", None)
    return renewed


def limit_add_locked(w, panes, recs, d):
    """limit-add with limit.lock held and limited.json loaded -> (message,
    target or None). Saves the file and recomputes @agent_limit_due."""
    t, row = limit_target(w, panes, recs)
    if t is None:
        return row, None
    t, renewed = limit_merge(d, t, limit_account(t, swap_facts()[1], swap_state()))
    if renewed and row["agent_limit_lifted"]:
        set_window_opt(t["pane_id"], "@agent_limit_lifted", None)
    save_limited(d)
    limit_recompute(d, floor=clock())   # already due: the next tick, at once
    return "limited: %s until %s (%s)" % (short(t["label"]), fmt_local(t["resets_at"]), t["type"]), t


def limit_add(w):
    """`limit-add W`: the indicator just marked W. Waits for a tick in flight
    (it is a background job; a lost add would leave the agent unresumed).
    Then, for a Claude agent, the dialog pass (limit_dialog_pass)."""
    t = None
    with limit_lock(180) as held:
        if not held:
            msg = "limit-add %s: limit.lock busy for 180 s, not added" % w
        else:
            msg, t = limit_add_locked(w, list_panes(), agent_records(), load_limited())
    log({"mode": "limit-add", "window": w, "message": msg})
    if t is not None and t.get("kind") == "claude":
        limit_dialog_pass(t)
    return msg


def dialog_reply(resp):
    """answer_limit_dialog's reply -> (status, first line): answered | none
    (no dialog) | unknown (some other screen: send nothing) | refused (a
    "not answered", an error, or no such tool: deliver as before)."""
    if "error" in resp:
        return "refused", str((resp["error"] or {}).get("message") or "error")
    res = resp.get("result") or {}
    text = " ".join(c.get("text", "") for c in res.get("content") or []
                    if isinstance(c, dict) and c.get("type") == "text").strip()
    first = text.split("\n")[0].strip() if text else ""
    if res.get("isError"):
        return "refused", first or "error"
    for prefix, status in (("answered", "answered"), ("no dialog", "none"), ("unknown", "unknown")):
        if first.startswith(prefix):
            return status, first
    return "refused", first or "empty reply"


def limit_dialog(mcp, t, pane, choice=None):
    """Answer Claude's limit dialog in `pane` if it is up: DIALOG_WAIT with
    auto-resume on, DIALOG_DISMISS off. Recorded in t["dialog"] {at,
    choice, result} and logged. A call with no usable reply is "unknown"
    (a key may have gone in: look again before sending). -> (status, detail)."""
    choice = choice or (DIALOG_WAIT if limit_autoresume() else DIALOG_DISMISS)
    try:
        res = dialog_reply(mcp.call(DIALOG_TOOL, {"pane": pane, "choice": choice}, timeout=DIALOG_TIMEOUT))
    except McpUncertain as e:
        res = ("unknown", str(e))
    except McpError as e:
        res = ("refused", str(e))
    except Exception as e:
        res = ("unknown", "%s: %s" % (type(e).__name__, e))
    t["dialog"] = {"at": clock(), "choice": choice, "result": res[0]}
    log({"mode": "limit-dialog", "window": t.get("window_id"), "label": t.get("label"),
         "choice": choice, "result": res[0], "detail": res[1]})
    return res


def limit_dialog_pass(t):
    """limit-add's dialog pass, after limit.lock is released: the dialog
    opens just after the StopFailure that marked the window, so wait
    DIALOG_DELAY s, answer it, and record the answer in limited.json.
    Never raises (limit-add has done its job)."""
    try:
        time.sleep(DIALOG_DELAY)
        mcp = open_mcp()
        try:
            res = limit_dialog(mcp, t, t["pane_id"])
        finally:
            mcp.close()
        with limit_lock(30) as held:
            if held:
                d = load_limited()
                for o in d["targets"]:
                    if o.get("window_id") == t.get("window_id"):
                        o["dialog"] = t["dialog"]
                save_limited(d)
        return res
    except Exception as e:
        log({"mode": "limit-dialog", "window": t.get("window_id"),
             "result": "skipped", "detail": "%s: %s" % (type(e).__name__, e)})
        return None


def limit_recompute(d, floor=None):
    """@agent_limit_due from limited.json as it stands: the earliest moment
    anything could be done, unset when nothing can. A moment that has passed
    (something due could not be acted on) becomes `floor` (default: now +
    LIMIT_RETRY), so the watcher does not respawn a tick every 20 s. Reads
    tmux afresh: a delivery just changed the windows it judges."""
    try:
        panes, recs = list_panes(), agent_records()
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return None   # leave the option as it is
    wins = window_rows(panes)
    now = clock()
    seq_mtime, usage = swap_facts()
    sw = swap_state(now)
    # extra: moments limit_due_at does not know of (they need the window rows).
    actionable, eligible, extra, pool_at = set(), set(), [], {}
    for t in d["targets"]:
        row, _pane = limit_where(dict(t), panes, recs, wins)   # a copy: judged, not moved
        if limit_actionable(row):
            actionable.add(t.get("window_id"))
            if limit_eligible(t, now, seq_mtime, usage, sw):
                eligible.add(t.get("window_id"))
                continue
            p = (codex_due(t, now, usage.get("codex_pool") or {}) if is_codex(t)
                 else pool_due(t, now, usage, sw))
            if p is not None:
                pool_at[t.get("window_id")] = p
            if switch_settling(t, now, seq_mtime, usage):
                extra.append(now + LIMIT_SWITCH_POLL)   # usage.json has not caught up yet
        elif (t.get("last_result") in ("held", "unknown") and not t.get("lifted_at") and row
              and row["agent_state"] != "running" and not row["agent_paused"]):
            extra.append(num(t.get("last_attempt")) + LIMIT_HELD_LIFT)   # held_stuck's moment
    at = limit_due_at(d["targets"], limit_autoresume(), now, actionable, eligible, pool_at)
    if extra:
        at = min(extra) if at is None else min(at, min(extra))
    if at is not None and at <= now:
        at = floor if floor is not None else now + LIMIT_RETRY
    set_global("@agent_limit_due", None if at is None else int(at))
    return at


LIMIT_REACHED = ("sent", "held", "unknown")   # as REACHED: a held RESUME will be delivered


def limit_send(mcp, t, pane):
    """LIMIT_RESUME_MSG to one limited target, recorded in t. @agent_paused
    goes first (as finish_resume does: the v1.1 hold rule then lets the paste
    make it running, @agent_limit kept until the turn's outcome). Never
    urgent: a half-typed draft must hold it.
      sent / unknown: reached.
      held: reached too, and the flag stays off. tmux-mcp delivers it once the
        box clears; it is never sent again while a copy may be queued
        (held_pending), and one that has not landed LIMIT_HELD_LIFT s on is
        lifted for Mack (held_stuck).
      refused / failed: the flag goes back on, stamped with the limit's own
        since (the indicator clears only that value), retried after the
        backoff.
      dialog: a Claude agent's screen shows something the dialog pass could
        not read (limit_dialog "unknown"): nothing is sent, the flag never
        went off, retried after the backoff (past the cap: Mack, told why).
    First, for a Claude agent, its limit dialog is answered (limit_dialog):
    a RESUME pasted at it would be held behind it at best. Always dismissed
    here, auto-resume or not: the RESUME follows at once, and "Wait here"
    would arm Claude's own continue for a moment already past, racing it
    into a duplicate (limit-add's pass is the one that may choose wait).
    -> (status, detail)."""
    dia = None
    if t.get("kind") == "claude":
        dia = limit_dialog(mcp, t, pane, DIALOG_DISMISS)
        if dia[0] == "unknown":
            res = ("dialog", dia[1])
    elif is_codex(t):
        # A Codex process keeps the login it started with: one that started
        # before the last codex-pool switch is restarted in place on the live
        # login first (codex-limit restart --if-stale; nothing to do when it
        # is already on it). Refused or failed: no RESUME, retried after the
        # backoff like a refused delivery.
        rc, line = codex_run("restart", pane, "--wait", "--if-stale")
        if rc == 127:
            pass   # no codex-limit: deliver as before
        elif rc != 0:
            dia, res = ("restart",), ("refused", "codex restart: %s" % line)
        else:
            log({"mode": "limit-send", "window": t.get("window_id"), "codex": line})
    if not (dia and dia[0] in ("unknown", "restart")):
        mark_paused([pane], False)
        res = deliver(mcp, [(0, pane)], LIMIT_RESUME_MSG).get(0, ("unknown", "no result"))
    at = clock()
    t["attempts"] = int(num(t.get("attempts"))) + 1
    t["last_attempt"] = at
    t["last_result"] = res[0]
    t.pop("held_why", None)
    if res[0] in LIMIT_REACHED:
        t["resumed_at"] = at
        if res[0] == "held":
            t["held_at"] = at
            t["held_why"] = held_reason(res[1])   # stuck_text says what holds it
        elif res[0] == "sent":
            t.pop("held_at", None)   # pasted: the box was clear, nothing older waits in it
        t.pop("lifted_at", None)
        set_window_opt(pane, "@agent_limit_lifted", None)
    elif res[0] != "dialog":
        mark_paused([pane], True, repause=True, stamp=t.get("since"))
    log({"mode": "limit-send", "window": t.get("window_id"), "label": t.get("label"),
         "attempt": t["attempts"], "result": res[0], "detail": res[1]})
    return res


def limit_lift(t, pane, notify=True, text=None):
    """Its limit has lifted but it waits for Mack (auto-resume off, past the
    cap, or a RESUME that never landed): @agent_limit_lifted on the window,
    lifted_at in the file, and one notify.sh per lift (lifted_at keeps it
    from repeating). text: the toast, when the usual one would mislead."""
    if t.get("lifted_at"):
        return
    at = clock()
    t["lifted_at"] = at
    set_window_opt(pane, "@agent_limit_lifted", int(at))
    if notify:
        if not text and t.get("last_result") == "dialog":
            text = stuck_text(t)
        display("", text or "limit lifted · resume? %s" % short(t.get("label", "?")))


def stuck_text(t):
    """held_stuck's toast: say why, so Mack clears the box instead of
    clicking resume (that would queue a second copy behind the first). A
    hold tmux-mcp blamed on a dialog (the limit dialog by name, or "no
    prompt box … a dialog") says so, never "a draft"."""
    label = short(t.get("label", "?"))
    why = (t.get("held_why") or "").lower()
    if t.get("last_result") == "dialog" or (t.get("last_result") == "held" and "limit dialog" in why):
        return "limit lifted · %s's limit dialog is open" % label
    if t.get("last_result") == "held" and "dialog" in why:
        return "limit lifted · a dialog is open in %s's tab" % label
    if t.get("last_result") == "held":
        return "limit lifted · a resume is waiting behind a draft in %s's box" % label
    return "limit lifted · %s's resume got no reply: resume?" % label


def limit_recheck(pane, allow=None, loose=False):
    """Right before each delivery: "ok", "skip" (no longer actionable), or
    "stop" (a manual pause began, or a pause press is delivering: the rest
    waits for its resume). allow: see manual_pause_active; loose: see
    limit_actionable."""
    if manual_pause_active(allow):
        return "stop"
    try:
        row = list_panes().get(pane)
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return "skip"
    return "ok" if limit_actionable(row, loose) else "skip"


def limit_deliver(d, sends, allow=None, loose=False, stagger_first=False):
    """sends [(target, pane)], LIMIT_RESUME_MSG to each, >= LIMIT_STAGGER s
    apart, each re-checked first; limited.json saved after every attempt.
    -> (reached [targets], failed [targets], stopped?, error or "")."""
    sent, failed = [], []
    if not sends:
        return sent, failed, False, ""
    try:
        mcp = open_mcp()
    except McpError as e:
        return sent, failed, False, str(e)   # nothing went out: no attempt counted
    try:
        for i, (t, pane) in enumerate(sends):
            if i or stagger_first:
                time.sleep(LIMIT_STAGGER)
            verdict = limit_recheck(pane, allow, loose)
            if verdict == "stop":
                return sent, failed, True, ""
            if verdict == "skip":
                continue
            res = limit_send(mcp, t, pane)
            (sent if res[0] in LIMIT_REACHED else failed).append(t)
            save_limited(d)
    finally:
        mcp.close()
    return sent, failed, False, ""


def limit_tick():
    """`limit-tick` (the watcher; flock-guarded here as well). -> its line."""
    with limit_lock(0) as held:
        if not held:
            msg = "limit-tick: another limit run holds limit.lock"
        else:
            msg = _limit_tick()
    log({"mode": "limit-tick", "message": msg})
    return msg


def _limit_tick():
    d = load_limited()
    if not d["targets"]:
        set_global("@agent_limit_due", None)
        return "nothing rate-limited"
    now = clock()
    panes, recs = list_panes(), agent_records()
    wins = window_rows(panes)
    # Drop what has moved on: a window gone, or @agent_limit cleared (a Stop
    # after its RESUME or the native auto-continue, or Mack's own prompt).
    keep, dropped, where = [], [], {}
    if any(is_codex(t) for t in d["targets"]):
        # codex-pool.json fresh, a swap to a login that came free, the early
        # poll (CODEX above). Before swap_facts, which reads its result.
        rc, line = codex_run("tick", timeout=90)
        if rc not in (0, 127):
            log({"mode": "limit-tick", "message": "codex-limit tick: rc %s %s" % (rc, line)})
    seq_mtime, usage = swap_facts()
    sw = swap_state(now)
    for t in d["targets"]:
        row, pane = limit_where(t, panes, recs, wins)
        if row is None or not row["agent_limit"]:
            dropped.append(t)
        else:
            limit_sync(t, row, usage, sw)   # the live mark wins
            keep.append(t)
            where[id(t)] = (row, pane)
    d["targets"] = keep
    note = " · dropped %d: %s" % (len(dropped), names(dropped)) if dropped else ""
    save_limited(d)

    def done(msg, floor=None):
        limit_recompute(d, floor)
        post_state_change()
        return msg + note

    if not keep:
        return done("nothing rate-limited")
    if manual_pause_active():
        # Deferred: the toggle's resume takes the lifted ones along.
        return done("deferred: a manual pause is active, or a pause press is sending")
    wake = last_wake()
    if now - wake < WAKE_GRACE:
        return done("waking: %ds since the last wake" % (now - wake), wake + WAKE_GRACE)
    due, offline, hosts, lifted = [], [], {}, []
    for t in keep:
        row, pane = where[id(t)]
        if held_stuck(t, row, now):
            # Its held (or unanswered) RESUME never landed: Mack, not a resend.
            limit_lift(t, pane or row["pane_id"], text=stuck_text(t))
            lifted.append(t)
            continue
        if pane is None or not limit_actionable(row) or not limit_eligible(t, now, seq_mtime, usage, sw):
            continue
        h = limit_host(t)
        if h not in hosts:
            hosts[h] = resolves(h)
        (due if hosts[h] else offline).append((t, pane))
    auto = limit_autoresume()
    sends = []
    for t, pane in due:
        if not auto or capped(t):
            if not t.get("lifted_at"):
                limit_lift(t, pane)
                lifted.append(t)
        elif now >= backoff_until(t) and not held_pending(t, now):
            sends.append((t, pane))
    if lifted:
        save_limited(d)
    sent, failed, stopped, err = limit_deliver(d, sends)
    msg = "limit-tick: %d rate-limited" % len(keep)
    if sent:
        msg += " · resumed %d: %s" % (len(sent), names(sent))
    if failed:
        msg += " · not taken %d (retry): %s" % (len(failed), names(failed))
    if lifted:
        msg += " · lifted %d (waiting for Mack): %s" % (len(lifted), names(lifted))
    if offline:
        msg += " · offline: %s unresolved" % ", ".join(sorted(h for h, ok in hosts.items() if not ok))
    if stopped:
        msg += " · stopped: a manual pause began"
    if err:
        msg += " · tmux-mcp: %s" % err
    return done(msg)


def limit_auto(arg):
    """`limit-auto on|off|toggle` -> its line. The live global only;
    agent-pause.conf holds the default. Turned on with lifted targets, the
    watcher's next tick resumes them (@agent_limit_due = now)."""
    on = {"on": True, "off": False, "toggle": not limit_autoresume()}[arg]
    set_global("@agent_limit_autoresume", "on" if on else "off")
    if on and any(t.get("lifted_at") and not capped(t) for t in load_limited()["targets"]):
        set_global("@agent_limit_due", int(clock()))
    post_state_change()
    msg = "rate-limit auto-resume %s" % ("on" if on else "off")
    log({"mode": "limit-auto", "message": msg})
    return msg


def limit_resume(w, force=False):
    """`limit-resume [--force] W`: Mack's click on a limited card. Refused
    while the limit holds ("rate-limited until <t>") unless it is eligible
    (either rule, or lifted), resets_at is 0 (a model limit: only Mack can
    judge it) or --force. No wake or DNS grace, no manual-pause deferral:
    Mack asked. -> (ok, message)."""
    with limit_lock(10) as held:
        if not held:
            return False, "rate limit: busy, another limit run is sending; try again"
        panes, recs = list_panes(), agent_records()
        d = load_limited()
        t = next((x for x in d["targets"] if w in (x.get("window_id"), x.get("pane_id"))), None)
        if t is None:
            msg, t = limit_add_locked(w, panes, recs, d)   # marked, but its limit-add never ran
            if t is None:
                return False, msg
        row, pane = limit_where(t, panes, recs, window_rows(panes))
        if row is None or not row["agent_limit"]:
            return False, "%s is not rate-limited any more" % short(t.get("label", w))
        if row["agent_state"] == "running":
            return False, "%s is already running" % short(t.get("label", w))
        if pane is None:
            return False, "%s: no agent pane to message" % short(t.get("label", w))
        seq_mtime, usage = swap_facts()
        sw = swap_state()
        limit_sync(t, row, usage, sw)
        if held_pending(t, clock()) and not force:
            # tmux-mcp queues, undeduplicated: a click would add a second copy.
            return False, "a resume is already waiting behind the %s in %s's box" % (
                "dialog" if "dialog" in (t.get("held_why") or "") else "draft", short(t.get("label", w)))
        resets = int(num(t.get("resets_at")))
        if not (force or resets <= 0 or limit_eligible(t, clock(), seq_mtime, usage, sw)):
            if clock() >= resets:   # just reset: Claude's own auto-continue goes first
                return False, "limit just reset · auto-continue first, try after %s" % fmt_local(
                    resets + LIMIT_GRACE)
            return False, "rate-limited until %s" % fmt_local(resets)
        # Loose: limited and not running is enough (an agent a lost RESUME
        # left idle, flag off). Only a pause press in flight stops it.
        sent, failed, _stopped, err = limit_deliver(d, [(t, pane)], allow=True, loose=True)
        save_limited(d)
        limit_recompute(d)
        post_state_change()
    if err:
        return False, "resume failed: %s" % err
    if sent:
        return True, "▶ resumed %s (rate limit)" % short(t.get("label", w))
    if failed:
        return False, "%s did not take it (%s): still paused" % (short(t.get("label", w)),
                                                                t.get("last_result", "failed"))
    return False, "%s is no longer paused by the limit" % short(t.get("label", w))


def limit_after_press():
    """A resume press's limit half (LIMIT_LATER), run once the pause lock is
    released (toggle, locked_resume): a pause press meanwhile is not turned
    away as busy. -> a " · ..." tail for the toast."""
    jobs, LIMIT_LATER[:] = list(LIMIT_LATER), []
    tail = "".join(limit_after_resume(job) for job in jobs)
    if tail:
        log({"mode": "limit-after-resume", "message": tail.lstrip(" ·")})
    return tail


def limit_after_resume(job):
    """After a toggle's RESUMEs (job from finish_resume): first the saved
    targets it handed over are merged into limited.json (the indicator's own
    limit-add normally got there first; the merge is idempotent). Then the
    limited agents whose limit has lifted (lifted, or eligible by either
    rule) get LIMIT_RESUME_MSG, staggered after the RESUMEs (auto-resume on,
    not past the cap, no held copy queued), or are marked lifted with no
    message (off). No wake/DNS grace: Mack pressed resume. paused.json may
    still hold this resume's misses, which do not stop it; a new pause (in
    flight or saved) does. -> a " · ..." tail. Never raises: the press has
    already written its state."""
    try:
        if not job["handed"] and not load_limited()["targets"]:
            return ""
        with limit_lock(30) as held:
            if not held:   # a tick is sending: let the watcher's next one look
                set_global("@agent_limit_due", int(clock()))
                log({"mode": "warn", "message": "limit after resume: limit.lock busy"})
                return ""
            d = load_limited()
            panes, recs = list_panes(), agent_records()
            for p in job["handed"]:
                if p in panes:
                    limit_add_locked(p, panes, recs, d)
            wins = window_rows(panes)
            now, auto = clock(), limit_autoresume()
            seq_mtime, usage = swap_facts()
            sw = swap_state(now)
            sends, lifted = [], []
            for t in d["targets"]:
                row, pane = limit_where(t, panes, recs, wins)
                if row is not None:
                    limit_sync(t, row, usage, sw)
                if pane is None or not limit_actionable(row) or not limit_eligible(t, now, seq_mtime, usage, sw):
                    continue
                if auto and not capped(t):
                    if not held_pending(t, now):
                        sends.append((t, pane))
                elif not t.get("lifted_at"):
                    limit_lift(t, pane, notify=False)   # the toast says it
                    lifted.append(t)
            save_limited(d)
            sent, failed, _stopped, err = limit_deliver(d, sends, allow=job["paused_at"],
                                                        stagger_first=job["resumed_any"])
            limit_recompute(d)
        tail = ""
        if sent:
            tail += " · limit lifted, resumed %d: %s" % (len(sent), names(sent))
        if failed or err:
            tail += " · limit-resume not taken %d%s" % (len(failed), ": " + err if err else "")
        if lifted:
            tail += " · limit lifted %d (auto-resume off): %s" % (len(lifted), names(lifted))
        return tail
    except Exception as e:
        log({"mode": "warn", "message": "limit after resume: %s: %s" % (type(e).__name__, e)})
        return ""


def limited_lines(eligibility=False):
    """status / dry-run: the limited set, one line per target."""
    targets = load_limited()["targets"]
    if not targets:
        return []
    out = ["rate-limited: %d agent%s (auto-resume %s)" % (
        len(targets), "" if len(targets) == 1 else "s", "on" if limit_autoresume() else "off")]
    seq_mtime, usage = swap_facts()
    sw = swap_state()
    for t in targets:
        resets = int(num(t.get("resets_at")))
        when = ("lifted" if t.get("lifted_at") else "resets %s" % fmt_local(resets) if resets
                else "resets unknown (only Mack)")
        why = limit_eligible(t, clock(), seq_mtime, usage, sw) if eligibility else ""
        out.append("  %-6s %-6s %-18s %-24s attempts %d  %s%s" % (
            t.get("window_id", ""), t.get("kind", ""), t.get("type", ""), when,
            int(num(t.get("attempts"))), t.get("label", ""),
            "  [eligible: %s]" % why if why else ""))
    return out


# ------------------------------------------------------------- feedback
# A display-message line is too easy to miss with the lid half shut (Mack's
# call), so a press with anyone to message opens a big border-less popup
# running `watch <mode> --press <id>`, AT ONCE, before delivery: rows read
# "sending…" until progress.json fills them in, then a block-letter banner
# (PAUSING → SAFE TO CLOSE, RESUMED, or the peach NOT PAUSED / NOT RESUMED
# when nobody was reached) over one live row per agent. display-message is
# the fallback for no client or a popup that will not open.

PEACH, GREEN, INK = "#fab387", "#a6e3a1", "#11111b"
LAVENDER = "#b4befe"                          # neutral: VOIDED (not a resume, not a failure)
OVERRIDES = ("AGENT_PAUSE_STATE_DIR", "TMUX_MCP_URL", "TMUX_MCP_PORT", "TMUX_MCP_TOKEN_FILE",
             "TMUX_ASSISTANT_RESURRECT_DIR")


def popup_cmd(mode, press=None):
    """The shell command the popup runs. The popup's environment is the tmux
    server's, not ours, so our overrides ride along explicitly (Enter in the
    popup resumes, which needs the same state dir, tmux-mcp and records).
    Paths and a URL only: the token itself never goes on a command line."""
    import shlex
    env = ["%s=%s" % (k, os.environ[k]) for k in OVERRIDES if os.environ.get(k)]
    return "exec %s%s %s watch %s%s" % (
        ("env %s " % " ".join(shlex.quote(e) for e in env)) if env else "",
        shlex.quote(sys.executable), shlex.quote(str(Path(__file__).resolve())), mode,
        " --press %s" % shlex.quote(press) if press else "")


def popup_size(cw, ch):
    """~70% x 60% of the client, but never smaller than 60x16 (or the whole
    client when it is smaller than that). Pure."""
    return (min(cw, max(60, round(cw * 0.7))), min(ch, max(16, round(ch * 0.6))))


def _span(lo_hi_list):
    return min(a for a, _ in lo_hi_list), max(b for _, b in lo_hi_list)


def popup_geometry(cw, ch, client_tty, wez):
    """-> (w, h, x, y) for display-popup on a cw x ch client. Pure.

    WezTerm can hold Mack's sidebar as a native split BESIDE the tmux pane
    (wezterm.lua's strip), and a tmux popup centres on the tmux client only,
    so it sat off-centre in the window. WezTerm has no floating panes, so the
    popup is shifted instead: its centre goes to the centre of the WezTerm
    TAB (the bounding box of every pane in the tab holding this client's tty,
    from `wezterm cli list`), as far as it can while staying inside the
    client; the width shrinks to keep that centre where it can (to 70% of the
    tab, but no wider than twice the room on the nearer side), never below the
    usual minimum. x is the left column; y is "C", or, when panes are stacked
    vertically too, a number that tmux 3.7c reads as the popup's BOTTOM row
    (measured: -y N puts the top at N - h). Anything unexpected - no wezterm
    data, tty not found, odd JSON - gives the plain centred popup."""
    w, h = popup_size(cw, ch)
    try:
        me = next(p for p in wez if isinstance(p, dict) and p.get("tty_name") == client_tty)
        tab = [p for p in wez if isinstance(p, dict)
               and p.get("window_id") == me["window_id"] and p.get("tab_id") == me["tab_id"]]
        ml, mt = int(me["left_col"]), int(me["top_row"])
        left, right = _span([(int(p["left_col"]), int(p["left_col"]) + int(p["size"]["cols"])) for p in tab])
        top, bottom = _span([(int(p["top_row"]), int(p["top_row"]) + int(p["size"]["rows"])) for p in tab])
    except (StopIteration, KeyError, TypeError, ValueError):
        return w, h, "C", "C"

    def place(span_lo, span_hi, mine, size, pct, minimum):
        cx = (span_lo + span_hi) / 2.0 - mine        # tab centre, client coords
        want = min(round((span_hi - span_lo) * pct), int(2 * min(cx, size - cx)))
        n = min(size, max(want, min(minimum, size)))
        return n, int(max(0, min(size - n, round(cx - n / 2.0))))

    x, y = "C", "C"
    if (left, right) != (ml, ml + cw):           # panes beside the client
        w, x = place(left, right, ml, cw, 0.7, 60)
    if (top, bottom) != (mt, mt + ch):           # panes above/below it
        h, t = place(top, bottom, mt, ch, 0.6, 16)
        y = t + h                                # tmux's numeric -y is the bottom
    return w, h, x, y


WEZTERM_APP = "/Applications/WezTerm.app/Contents/MacOS/wezterm"


def wezterm_panes():
    """`wezterm cli list --format json`, or None. AGENT_PAUSE_WEZTERM=off
    skips it; a path there is read instead of running the CLI (tests: the real
    CLI is never run from them). Half a second at most: the popup is waiting."""
    import shutil
    src = os.environ.get("AGENT_PAUSE_WEZTERM", "")
    try:
        if src == "off":
            return None
        if src:
            return json.loads(Path(src).read_text())
        exe = shutil.which("wezterm") or (WEZTERM_APP if os.access(WEZTERM_APP, os.X_OK) else None)
        if not exe:
            return None
        # --no-auto-start: with no GUI to find (ssh, WezTerm quit, a stale
        # socket) plain `cli list` would spawn a wezterm-mux-server daemon.
        r = subprocess.run([exe, "cli", "--no-auto-start", "list", "--format", "json"],
                           capture_output=True, text=True, timeout=0.5)
        return json.loads(r.stdout) if r.returncode == 0 else None
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def popup_enabled():
    """The popup is opt-in (Mack, 2026-10-19): the sidebar's pause banner
    and CuaNotch's glow are the status, and a press with the popup off says
    its outcome as a toast. On with the tmux option `@agent_pause_popup on`
    (agent-pause.conf); AGENT_PAUSE_POPUP overrides it (tests)."""
    v = os.environ.get("AGENT_PAUSE_POPUP")
    if v is None:
        try:
            v = tmux("show-options", "-gqv", "@agent_pause_popup", check=False)
        except (OSError, subprocess.SubprocessError):
            v = ""
    return v.strip().lower() in ("on", "1", "true", "yes")


def open_popup(client, mode, press):
    """Launch the popup for this press and return its process, without
    waiting: display-popup blocks until the popup closes, and the popup must
    be up while delivery runs. Its own session, so it outlives the toggle.
    Big, border-less, on a solid tint; positioned by popup_geometry."""
    if not client or not popup_enabled():
        return None
    bg = PEACH if mode == "pause" else GREEN
    try:
        q = subprocess.run(["tmux", "display-message", "-p", "-c", client,
                            "#{client_width} #{client_height} #{client_tty}"],
                           capture_output=True, text=True, timeout=10)
        cw, ch, tty = q.stdout.split()
        w, h, x, y = popup_geometry(int(cw), int(ch), tty, wezterm_panes() or [])
        log({"mode": "popup", "client": client, "press": press, "geometry": [w, h, x, y]})
        # tmux 3.7c draws almost nothing of a popup's content while a status
        # message is up on that client (measured: two rows, until the message
        # expires), so replace any message with an empty 1 ms one first.
        subprocess.run(["tmux", "display-message", "-c", client, "-d", "1", ""],
                       capture_output=True, timeout=10)
        time.sleep(0.1)
        return subprocess.Popen(["tmux", "display-popup", "-c", client, "-E", "-B",
                                 "-w", str(w), "-h", str(h), "-x", str(x), "-y", str(y),
                                 "-s", "bg=%s,fg=%s" % (bg, INK), popup_cmd(mode, press)],
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, start_new_session=True)
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def popup_still_up(p):
    """Is that popup on screen now? A failed display-popup exits at once
    (given 0.3 s to do so); one Mack closed has exited too (0). Only a
    running one counts: anything else and the toggle shows the line."""
    if p is None:
        return False
    try:
        p.wait(timeout=0.3)
        return False
    except subprocess.TimeoutExpired:
        return True


def pause_view_open():
    """Is a PAUSE popup's view up now? watch keeps its pid in view.pid for
    as long as it runs; a stale file (a killed view) names a dead pid."""
    try:
        return alive(int(VIEW.read_text().split()[0]))
    except (OSError, ValueError, IndexError):
        return False


def press_alive(press):
    """Is the toggle that owns this press id ("<ms>-<pid>") still running?
    An id it cannot parse counts as alive."""
    try:
        return alive(int(str(press).rsplit("-", 1)[1]))
    except (IndexError, ValueError):
        return True


# ---------------------------------------------------------------- watch
# The popup's view. build_frame is PURE (targets + statuses + size → lines)
# so it is unit-tested without a terminal, and so is the key handling
# (on_key, state_gone). watch() polls tmux once a second (the PAUSE popup is
# what Mack closes the lid on and it stays up across sleep, so it must never
# spin), paints with plain ANSI (alternate screen, truecolor fill of every
# cell, so the tint can change live without touching the popup's style) and
# restores the terminal on any exit.
#
# PAUSE popup keys: Enter resumes everyone right there (the toggle's own
# resume, under the same lock) and shows RESUMED; Esc closes it and leaves
# the saved set for prefix P; every other key is ignored, so a stray press
# on wake cannot dismiss it. A popup killed under us (SIGHUP) is an Esc. If
# the saved set changes while it is open (prefix P from another client), it
# shows that resume's RESUMED view and closes itself - unless the resume
# reached nobody, in which case it stays paused with a note. A resume only
# removes the agents it reached, so a retry set can remain (do_resume).

# A 5-row block font, just the letters the banners need.
FONT = {
    "P": ["████ ", "█   █", "████ ", "█    ", "█    "],
    "A": [" ███ ", "█   █", "█████", "█   █", "█   █"],
    "U": ["█   █", "█   █", "█   █", "█   █", " ███ "],
    "S": [" ████", "█    ", " ███ ", "    █", "████ "],
    "I": ["█████", "  █  ", "  █  ", "  █  ", "█████"],
    "N": ["█   █", "██  █", "█ █ █", "█  ██", "█   █"],
    "G": [" ████", "█    ", "█  ██", "█   █", " ████"],
    "F": ["█████", "█    ", "████ ", "█    ", "█    "],
    "E": ["█████", "█    ", "████ ", "█    ", "█████"],
    "T": ["█████", "  █  ", "  █  ", "  █  ", "  █  "],
    "O": [" ███ ", "█   █", "█   █", "█   █", " ███ "],
    "C": [" ████", "█    ", "█    ", "█    ", " ████"],
    "L": ["█    ", "█    ", "█    ", "█    ", "█████"],
    "R": ["████ ", "█   █", "████ ", "█  █ ", "█   █"],
    "M": ["█   █", "██ ██", "█ █ █", "█   █", "█   █"],
    "D": ["████ ", "█   █", "█   █", "█   █", "████ "],
    "V": ["█   █", "█   █", "█   █", " █ █ ", "  █  "],
    " ": ["   "] * 5,
}

PAUSING, HELD, STOPPED = "pausing…", "held (draft in box)", "stopped ✓"
RESUMED, WORKING, UNCONFIRMED = "resumed ✓", "working", "sent (no reply)"
FAILED, GONE, NOT_SENT = "failed", "gone", "not messaged (no agent pane)"
UNKNOWN = "status unknown (agent-status failed)"   # never a stop it cannot vouch for
SENDING = "sending…"                          # delivery in flight (progress.json)
LIMITED_ROW = "rate-limited (left paused)"    # handed to limited.json, no RESUME (RATE LIMITS)
SENDING_FOOT = "sending… Enter works once every agent has it   ·   Esc  close"
SETTLED = {STOPPED, FAILED, GONE, NOT_SENT}   # a pause row that needs nothing more
STILL_AFTER = 180                             # s before "still working: …"
RESUME_CLOSE = 4                              # s the prefix-P RESUMED popup stays up
RESUMED_AFTER_PAUSE = 3                       # s the RESUMED view stays after Enter / a remote resume
PAUSE_FOOT = "⏎ Enter  resume all now   ·   Esc  close (resume later with prefix P)"
# A spinner while anything is still stopping, so the view reads as loading
# rather than frozen. It repaints at SPIN_HZ only until the banner flips (then
# back to one tick a second for the sleep); tmux is still polled once a second.
SPINNER, SPIN_HZ = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏", 8


def block(text):
    rows = ["", "", "", "", ""]
    for i, ch in enumerate(text):
        glyph = FONT.get(ch, FONT[" "])
        for r in range(5):
            rows[r] += ("" if i == 0 else " ") + glyph[r]
    return rows


def banner_lines(text, cols):
    """The banner as block letters if it fits, one word per block row if
    that fits, else plain text."""
    whole = block(text)
    if len(whole[0]) <= cols - 2:
        return whole
    words = text.split()
    blocks = [block(w) for w in words]
    if all(len(b[0]) <= cols - 2 for b in blocks):
        out = []
        for i, b in enumerate(blocks):
            out += ([""] if i else []) + b
        return out
    return [text]


def pause_status(t, stop):
    """One pause row's status from its saved result and its window's
    stopped_for_pause now (pause_stops: True, False, None = gone; UNKNOWN when
    agent-status failed)."""
    if t.get("result") == "failed":
        return FAILED
    if t.get("result") == "unidentified":
        return NOT_SENT
    if stop == UNKNOWN:
        return UNKNOWN
    if stop is None:
        return GONE
    if not stop:
        return HELD if t.get("result") == "held" else PAUSING
    return STOPPED


def resume_status(t, row):
    if t.get("result") in ("gone", "failed"):
        return GONE if t["result"] == "gone" else FAILED
    if t.get("result") == "limited":
        return LIMITED_ROW
    if row is not None and row["agent_state"] == "running":
        return WORKING
    return {"held": HELD, "unknown": UNCONFIRMED}.get(t.get("result"), RESUMED)


def fit(s, n):
    return s if len(s) <= n else (s[:max(0, n - 1)] + "…" if n > 0 else "")


def build_frame(mode, items, cols, rows, elapsed, close_in=None, note="", spin=0, sending=False):
    """-> (background hex, exactly `rows` lines of exactly `cols` chars).
    mode: pause | resume | dropped (NOT RESUMED) | notpaused (NOT PAUSED) |
    voided (VOIDED: the saved set was voided under an open PAUSE view);
    items: [(label, location, status)]; close_in: a brief view's countdown
    (s); note: one extra line; spin: the spinner frame for rows still in
    flight; sending: delivery is still running (rows read SENDING until their
    result lands). Pure."""
    cols, rows = max(cols, 10), max(rows, 3)
    statuses = [s for _, _, s in items]
    sp = SPINNER[spin % len(SPINNER)]
    landed = sum(s != SENDING for s in statuses)
    plural = "" if len(items) == 1 else "s"
    if mode == "pause" and sending:
        title, bg, waiting = "PAUSING", PEACH, []
        sub = "%s sending PAUSE to %d agent%s… %d of %d done · %d:%02d" % (
            sp, len(items), plural, landed, len(items), elapsed // 60, elapsed % 60)
        items = [(l, loc, s if s in SETTLED else sp + " " + s) for l, loc, s in items]
        foot = SENDING_FOOT
    elif mode == "pause":
        done = all(s in SETTLED for s in statuses)
        title, bg = ("SAFE TO CLOSE", GREEN) if done else ("PAUSING", PEACH)
        waiting = [lab for lab, _, s in items if s not in SETTLED]
        stopped = sum(s == STOPPED for s in statuses)
        sub = ("✓ all %d stopped — safe to close the lid" % len(items) if done and stopped == len(items)
               else "✓ nothing still working — safe to close the lid" if done
               else "%s stopping all agents… %d of %d stopped" % (sp, stopped, len(items)))
        items = [(l, loc, s if s in SETTLED else sp + " " + s) for l, loc, s in items]
        sub += " · %d:%02d" % (elapsed // 60, elapsed % 60)
        foot = PAUSE_FOOT
    elif mode == "notpaused":   # a pause that reached nobody: nothing is saved
        title, bg, waiting = "NOT PAUSED", PEACH, []
        sub = "the PAUSE reached no agent — nothing is paused"
        foot = "any key to close"
    elif mode == "dropped":   # a resume that reached nobody: never green
        title, bg, waiting = "NOT RESUMED", PEACH, []
        sub = "no paused agent could be reached"
        left = 0 if close_in is None else int(close_in)
        foot = "closes in %ds · any key to close" % max(0, left)
    elif mode == "voided":    # the pause was voided: neither a resume nor a failure
        title, bg, waiting = "VOIDED", LAVENDER, []
        sub = "⏸ pause voided — agents stay paused, won't be resumed"
        left = 0 if close_in is None else int(close_in)
        foot = "closes in %ds · any key to close" % max(0, left)
    elif sending:             # resume, delivery still running
        title, bg, waiting = "RESUMED", GREEN, []
        sub = "%s sending RESUME to %d agent%s… %d of %d done" % (sp, len(items), plural, landed, len(items))
        foot = SENDING_FOOT
    else:
        title, bg, waiting = "RESUMED", GREEN, []
        ok = sum(s in (RESUMED, WORKING, HELD, UNCONFIRMED) for s in statuses)
        sub = "%d of %d agents told to pick up where they left off" % (ok, len(items))
        left = RESUME_CLOSE - int(elapsed) if close_in is None else int(close_in)
        foot = "closes in %ds · any key to close" % max(0, left)
    if mode != "pause":
        items = [(l, loc, sp + " " + s if s == SENDING else s) for l, loc, s in items]
    body = banner_lines(title, cols) + ["", fit(sub, cols - 2)]
    body += ([fit(note, cols - 2)] if note else []) + [""]
    # Item rows, left-aligned as one block that is centred as a whole.
    show_loc = cols >= 70
    lw = min(max([len(l) for l, _, _ in items] + [5]), 36 if show_loc else max(8, cols - 26))
    item_lines = []
    for lab, loc, st in items:
        line = fit(lab, lw).ljust(lw) + ("  " + fit(loc, 16).ljust(16) if show_loc else "") + "  " + st
        item_lines.append(fit(line, cols - 2))
    room = rows - 2 - len(body) - (2 if (mode == "pause" and waiting and elapsed >= STILL_AFTER) else 0)
    if len(item_lines) > max(room, 1):
        keep = max(room - 1, 0)
        item_lines = item_lines[:keep] + ["+%d more" % (len(items) - keep)]
    width = max([len(l) for l in item_lines] + [0])
    body += [l.ljust(width) for l in item_lines]
    if mode == "pause" and waiting and elapsed >= STILL_AFTER:
        body += ["", fit("still working: %s — close anyway or wait" % ", ".join(waiting), cols - 2)]
    body = body[:rows - 1]
    top = max(0, (rows - 1 - len(body)) // 2)
    lines = [""] * top + body
    lines += [""] * (rows - 1 - len(lines))
    lines.append(fit(foot, cols))
    return bg, [fit(l.center(cols), cols).ljust(cols) for l in lines]


def watch_items(mode, demo, t0):
    """-> a function returning the current [(label, location, status)]."""
    if demo:
        fake = [("tmux/Pause Resume Agents", "main:3.1"), ("cua-notch/1Password Sign-ins", "cua-notch:2.1"),
                ("math_econ_sched/Granola", "schedule:3.1"), ("tmux/Tmux Agent Sidebar", "main:2.1")]

        def demo_items():
            el = time.time() - t0
            if mode == "resume":
                return [(l, loc, RESUMED if i != 2 else WORKING) for i, (l, loc) in enumerate(fake)]
            return [(l, loc, STOPPED if el > 2 * (i + 1) else (HELD if i == 1 else PAUSING))
                    for i, (l, loc) in enumerate(fake)]
        return demo_items
    if mode == "pause":
        st = load_state() or {"targets": []}
        targets = list(st["targets"]) + list(st.get("failed") or []) + [
            dict(u, result="unidentified") for u in st.get("unidentified") or []]
    else:
        targets = last_resume().get("resume") or []
    prog, seen = {"mode": mode, "targets": targets}, {"v": {}}

    def items():
        seen["v"] = row_looks(prog, seen["v"])
        return progress_items(prog, seen["v"])
    return items


def row_looks(prog, prev):
    """What progress_items reads for prog's rows, polled once a second:
    pause_stops() for a pause (one agent-status fork), list_panes() for a
    resume (prev when tmux fails: one failed read is not "gone")."""
    if prog.get("mode") == "pause":
        return pause_stops([t.get("pane_id") for t in prog.get("targets") or []])
    try:
        return list_panes()
    except Exception:
        return prev


def paint(bg, lines):
    r, g, b = (int(bg[i:i + 2], 16) for i in (1, 3, 5))
    ink = tuple(int(INK[i:i + 2], 16) for i in (1, 3, 5))
    out = ["\x1b[48;2;%d;%d;%dm\x1b[38;2;%d;%d;%dm" % (r, g, b, *ink)]
    for i, line in enumerate(lines):
        out.append("\x1b[%d;1H%s" % (i + 1, line))
    sys.stdout.write("".join(out))
    sys.stdout.flush()


def on_key(phase, data):
    """A key read in the popup -> "resume" | "close" | None (ignored). phase:
    "pause" (the PAUSE view) or "resumed" (the RESUMED view). Pure.
    A lone ESC byte is Esc; anything longer that starts with ESC is an arrow,
    function key or focus report and is ignored like any other stray key."""
    if not data:
        return None
    if phase == "sending":   # delivery in flight: Enter would race it
        return "close" if data == b"\x1b" else None
    if phase != "pause":     # resumed / dropped / notpaused: any key closes
        return "close"
    if data in (b"\r", b"\n", b"\r\n"):
        return "resume"
    if data == b"\x1b":
        return "close"
    return None


def baseline(st):
    """What a PAUSE popup remembers about the saved set it shows: which pause
    it is and how many resume attempts it has seen. Pure."""
    st = st or {}
    return (st.get("paused_at"), int(st.get("resume_attempts") or 0))


def state_gone(base, st):
    """Has the saved set this PAUSE popup shows changed under it: resumed
    (wholly, or partly - a retry set can remain) from another client, or
    replaced by a newer pause? Pure."""
    return not st or not st.get("targets") or baseline(st) != base


def last_resume():
    """paused.last.json, or {}."""
    try:
        d = json.loads(LAST.read_text())
    except (OSError, ValueError):
        return {}
    return d if isinstance(d, dict) else {}


def resume_note(last):
    """The RESUMED view's extra line when a retry set remains. Pure."""
    n = int(last.get("still_paused") or 0)
    return "%d still paused — press prefix P again to retry" % n if n else ""


def resume_reached(last):
    """Did that resume reach anyone? A target handed to limited.json counts:
    it left the saved set, nothing failed. Pure."""
    return any(t.get("result") in REACHED + ("limited",) for t in last.get("resume") or [])


def voided(last, base):
    """Was the pause this popup shows (baseline `base`) voided, not resumed?
    void_pause writes paused.last.json from paused.json itself, so it
    carries that pause's paused_at and no `resume` at all. Pure."""
    return bool(last.get("voided_at")) and base is not None and last.get("paused_at") == base[0]


def dropped_note(last):
    """The NOT RESUMED view's line: a resume that reached nobody and dropped
    what was left. Pure."""
    n = sum(1 for t in last.get("resume") or [] if t.get("dropped"))
    return "dropped %d unreachable agent%s, nothing resumed" % (n, "" if n == 1 else "s")


def locked_resume(wait=3.0):
    """Enter in the PAUSE popup: the toggle's own resume, under the same lock
    (waiting up to `wait` s for a press in flight). -> (ok, message)."""
    with file_lock(LOCK, wait) as held:
        if not held:
            return False, "pause key busy — press Enter again"
        st = load_state()
        if not st or not st["targets"]:
            return True, "already resumed"
        msg, popup = do_resume("popup", st)
    start_release("")
    return popup is not None, msg + limit_after_press()   # outside the lock (RATE LIMITS)


def progress_items(prog, seen):
    """progress.json's rows -> [(label, location, status)]: SENDING until a
    row's result lands, then the mode's own status. seen: list_panes() for a
    resume, pause_stops() for a pause. Pure."""
    out = []
    for t in prog.get("targets") or []:
        if t.get("result") == "sending":
            st = SENDING
        elif prog.get("mode") == "resume":
            st = resume_status(t, seen.get(t.get("resume_pane")))
        else:
            st = pause_status(t, seen.get(t.get("pane_id"), UNKNOWN))
        out.append((t.get("label", "?"), t.get("location", ""), st))
    return out


def after_sending(prog):
    """The view a finished press's popup moves to. Pure.
      pause:  paused -> "pause" (the live view)   failed -> "notpaused"
      resume: resumed -> "resumed"   not_resumed / failed -> "dropped" (NOT RESUMED)"""
    if prog.get("mode") == "resume":
        return "resumed" if prog.get("outcome") == "resumed" else "dropped"
    return "pause" if prog.get("outcome") == "paused" else "notpaused"


def watch(mode, demo=False, press=None):
    import select
    import shutil
    import signal
    import termios
    import tty
    t0 = time.time()
    # With a press id the popup opened before delivery: "sending" until that
    # press's progress.json says done (see after_sending).
    sending = bool(press) and not demo
    phase = "sending" if sending else ("pause" if mode == "pause" else "resumed")
    items_now = watch_items(mode, demo, t0)
    close_at = None if (mode == "pause" or sending) else t0 + RESUME_CLOSE
    first = None if (demo or mode != "pause" or sending) else load_state()
    base = baseline(first) if first else None   # None: nothing to watch for
    note = "" if (demo or mode == "pause" or sending) else resume_note(last_resume())
    panes_seen = {}
    fd = sys.stdin.fileno()
    saved = termios.tcgetattr(fd) if os.isatty(fd) else None
    flag = {"dirty": True}

    def bye(*_):   # the popup closed under us, ^C: the same as Esc
        raise SystemExit(0)
    for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, bye)
    signal.signal(signal.SIGWINCH, lambda *_: flag.update(dirty=True))

    def to_resumed(now):
        nonlocal phase, items_now, close_at, items, note
        phase, close_at = "resumed", now + RESUMED_AFTER_PAUSE
        items_now = watch_items("resume", demo, now)
        items = items_now()
        note = "" if demo else resume_note(last_resume())
        flag["dirty"] = True

    def changed(now, why):
        """The saved set changed under the PAUSE view. Decided by whether that
        resume REACHED anyone, never by whether paused.json is gone: it is
        also removed when a resume reached nobody and dropped the last misses.
          reached someone          -> RESUMED (with the retry count, if any)
          nobody, a set remains    -> stay paused, re-reading the set
          nobody, nothing remains  -> NOT RESUMED (peach), then close
          voided (CuaNotch, the sidebar: `agent-pause.py void`) -> VOIDED,
            then close. Its paused.last.json has no `resume`, so it used to
            read as a resume that reached nobody (2026-10-22)."""
        nonlocal base, items_now, items, note, phase, close_at
        st, last = load_state(), last_resume()
        if not (st and st.get("targets")) and voided(last, base):
            phase, close_at = "voided", now + RESUMED_AFTER_PAUSE
            note = ""
        elif resume_reached(last):
            to_resumed(now)
        elif st and st.get("targets"):
            base = baseline(st)
            items_now = watch_items("pause", demo, t0)
            items = items_now()
            note = why
        else:
            phase, close_at = "dropped", now + RESUMED_AFTER_PAUSE
            items_now = watch_items("resume", demo, now)
            items = items_now()
            note = dropped_note(last)
        flag["dirty"] = True

    def sent(now, prog=None):
        """This press's delivery is done (or its record was replaced by a
        later press, which only happens after ours finished): move on."""
        nonlocal phase, items_now, items, note, close_at, base
        prog = prog or read_progress()
        if not prog or prog.get("press") != press:
            prog = {"mode": mode, "outcome": "paused" if mode == "pause" else "resumed"}
            if mode == "pause" and not load_state():
                prog["outcome"] = "failed"
        nxt = after_sending(prog)
        msg = (prog.get("message") or "").lstrip("⏸▶ ")
        if nxt == "pause":
            phase = "pause"
            st = load_state()
            base = baseline(st) if st else None
            items_now = watch_items("pause", demo, t0)
            items = items_now()
        elif nxt == "resumed":
            to_resumed(now)
            close_at = now + RESUME_CLOSE
        else:   # notpaused (any key) / dropped (closes itself)
            phase, note = nxt, msg
            close_at = None if nxt == "notpaused" else now + RESUME_CLOSE
            items = progress_items(prog, panes_seen) if prog.get("targets") else items
        flag["dirty"] = True

    # A PAUSE view says so in view.pid, so a void elsewhere leaves the
    # telling to its VOIDED view (void_pause, pause_view_open).
    me = str(os.getpid())
    if mode == "pause" and not demo:
        try:
            STATE_DIR.mkdir(parents=True, exist_ok=True)
            VIEW.write_text(me + "\n")
        except OSError:
            pass
    sys.stdout.write("\x1b[?1049h\x1b[?25l")
    try:
        if saved is not None:
            tty.setcbreak(fd)
        items, polled = None, 0.0
        while True:
            now = time.time()
            if phase == "sending":
                # progress.json every frame (a small file); the rows' looks
                # and whether the toggle is still alive, once a second.
                dead = False
                prog = read_progress()
                if now - polled >= 1:
                    polled = now
                    panes_seen = row_looks(prog or {"mode": mode}, panes_seen)
                    dead = not press_alive(press)
                if prog and prog.get("press") == press and not prog.get("done"):
                    if dead and not (read_progress() or {}).get("done"):
                        # Killed without marking done (finished() covers any
                        # exception): never spin "sending" forever.
                        sent(now, dict(prog, done=True, message="the pause key crashed: see %s" % LOG,
                                       outcome="paused" if mode == "pause" and load_state() else "failed"))
                    else:
                        items = progress_items(prog, panes_seen)
                else:
                    sent(now)
                flag["dirty"] = True
            # One tick a second at most: this view sits open across a sleep.
            elif items is None or now - polled >= 1:
                polled = now
                if phase == "pause" and base is not None and state_gone(base, load_state()):
                    changed(now, "a resume from another client reached nobody — still paused")
                elif phase in ("pause", "resumed"):
                    items = items_now()
                flag["dirty"] = True
            if flag["dirty"]:
                flag["dirty"] = False
                size = shutil.get_terminal_size((80, 24))
                view = {"resumed": "resume", "sending": mode}.get(phase, phase)
                paint(*build_frame(view, items or [], size.columns,
                                   size.lines, int(now - t0),
                                   close_in=None if close_at is None else close_at - now + 0.999,
                                   note=note, spin=int((now - t0) * SPIN_HZ),
                                   sending=phase == "sending"))
            if close_at is not None and now >= close_at:
                return
            wait = 1.0 if close_at is None else max(0.05, min(1.0, close_at - now))
            if phase == "sending" or (phase == "pause" and items
                                      and any(s not in SETTLED for _, _, s in items)):
                wait, flag["dirty"] = min(wait, 1.0 / SPIN_HZ), True   # spinner frame
            ready, _, _ = select.select([fd], [], [], wait)
            if not ready:
                continue
            act = on_key(phase, os.read(fd, 64))
            if act == "close":
                return
            if act == "resume":
                if demo:
                    to_resumed(time.time())
                    continue
                note = "resuming…"
                size = shutil.get_terminal_size((80, 24))
                paint(*build_frame("pause", items, size.columns, size.lines, int(now - t0), note=note))
                ok, msg = locked_resume()
                if ok or (base is not None and state_gone(base, load_state())):
                    changed(time.time(), msg)   # same rule as a resume from elsewhere
                else:
                    note = msg                  # busy, or tmux-mcp down: nothing changed
                flag["dirty"] = True
    finally:
        try:
            if VIEW.read_text().strip() == me:   # never a later view's
                VIEW.unlink()
        except OSError:
            pass
        if saved is not None:
            termios.tcsetattr(fd, termios.TCSADRAIN, saved)
        sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
        sys.stdout.flush()


def fmt_target(t, extra=""):
    sid = (t.get("session_id") or "")[:8]
    return "  %-6s %-22s %-6s %-16s %s%s%s" % (
        t["pane_id"], t["location"], t.get("kind", ""), t.get("why", ""), t["label"],
        "  sid " + sid if sid else "", extra)


def status():
    st = load_state()
    if not st or not st["targets"]:
        print("not paused" + (" (snoozes and scheduled runs held since %s)"
                              % time.strftime("%-I:%M %p", time.localtime(held_alone())) if held_alone() else ""))
    else:
        print("paused since %s: %d agent%s" % (st.get("paused_at"), len(st["targets"]),
                                              "" if len(st["targets"]) == 1 else "s"))
        for t in st["targets"]:
            print(fmt_target(t, "  [%s]" % t.get("result", "")))
        for t in st.get("kids") or []:
            print(fmt_target(t, "  [its parent stops it]"))
        for t in st.get("failed") or []:
            print(fmt_target(t, "  [FAILED at pause: %s]" % t.get("detail", "")))
    for line in limited_lines():
        print(line)


def dry_run():
    """Reads tmux and the session records; writes nothing, sends nothing,
    takes no lock and opens no MCP connection."""
    panes = list_panes()
    recs = agent_records()
    st = load_state()
    if st and st["targets"]:
        print("mode: RESUME (a saved set from %s)" % st.get("paused_at"))
        for t in saved_agents(st):
            pane, note = locate(t, panes, recs)
            if pane and limit_handover(panes[pane]):
                note = "rate-limited: no RESUME, handed to limited.json"
            print(fmt_target(t, "  -> %s%s" % (pane or "GONE", " (%s)" % note if note else "")))
        for line in limited_lines(eligibility=True):
            print(line)
        print("nothing sent (dry run)")
        return
    plan = plan_pause()
    print("mode: PAUSE (no saved set)")
    print("would pause %d:" % len(plan.targets))
    for t in plan.targets:
        print(fmt_target(t, "" if t["found_by"] == "record" else "  (no session record: tmux-mcp will likely refuse)"))
    if plan.kids:
        print("stopped by their parents (%d):" % len(plan.kids))
        for t in plan.kids:
            print(fmt_target(t))
    if plan.unidentified:
        print("working but no agent pane found (%d):" % len(plan.unidentified))
        for u in plan.unidentified:
            print("  %-6s %-22s %-6s %-16s %s" % (u["window_id"], u["location"], "", u["why"], u["label"]))
    print("skipped, not working (%d):" % len(plan.idle))
    for u in plan.idle:
        print("  %-6s %-22s %-6s %-16s %s" % (u["window_id"], u["location"], "", u["state"], u["label"]))
    for line in limited_lines(eligibility=True):
        print(line)
    print("nothing sent (dry run)")


def main(argv):
    cmd = argv[1] if len(argv) > 1 else ""
    if cmd in ("key", "toggle", "resume"):
        client = argv[2] if len(argv) > 2 else ""
        try:
            if cmd == "key":
                press_key(client)
            else:
                toggle(client, resume_only=(cmd == "resume"))
        except Exception as e:   # the keybind path never fails silently
            refused = isinstance(e, StatusUnavailable)   # no verdict: refuse, never guess
            msg = ("⏸ nothing paused: %s" % e if refused
                   else "⏸ pause key error: %s: %s" % (type(e).__name__, e))
            log({"mode": "refused" if refused else "error", "client": client, "message": msg})
            try:
                display(client, msg, "error")
            except Exception:
                pass
        return 0
    if cmd in ("dismiss", "void"):
        client = argv[2] if len(argv) > 2 else ""
        try:
            msg = (dismiss_glow if cmd == "dismiss" else void_pause)(client)
        except Exception as e:   # the click/key path never fails silently
            msg = "⏸ pause key error: %s: %s" % (type(e).__name__, e)
            log({"mode": "error", "client": client, "message": msg})
        try:
            if msg:   # None: an open PAUSE popup shows the void itself
                display(client, msg)
        except Exception:
            pass
        if cmd == "void":
            start_release(client)
        return 0
    if cmd == "stop-kids" and len(argv) == 3:   # a paused parent's own shell: it prints
        try:
            lines, ok = stop_kids(argv[2])
        except Exception as e:
            log({"mode": "error", "message": "stop-kids: %s: %s" % (type(e).__name__, e)})
            lines, ok = ["FAILED: %s" % e], False
        print("\n".join(lines))
        return 0 if ok else 1
    if cmd == "release-held":   # by hand, after a release that could not deliver
        if argv[2:3] == ["--toast"]:   # start_release
            try:
                release_toast(argv[3] if len(argv) > 3 else "")
            except Exception as e:
                log({"mode": "error", "message": "release held: %s: %s" % (type(e).__name__, e)})
        else:
            print(release_held() or "nothing held (or agents are still paused)")
        return 0
    # The rate-limit commands run from hooks, the watcher and sidebar clicks
    # (run-shell -b), so like the key they never print and never exit
    # non-zero: the log has every outcome, and a click's refusal is a toast.
    if cmd in ("limit-add", "limit-tick", "limit-auto", "limit-resume"):
        rest = argv[2:]
        try:
            if cmd == "limit-add" and len(rest) == 1:
                limit_add(rest[0])
            elif cmd == "limit-tick" and not rest:
                limit_tick()
            elif cmd == "limit-auto" and rest in (["on"], ["off"], ["toggle"]):
                display("", limit_auto(rest[0]))
            elif cmd == "limit-resume" and [a for a in rest if a != "--force"]:
                w = [a for a in rest if a != "--force"][0]
                ok, msg = limit_resume(w, force="--force" in rest)
                log({"mode": "limit-resume", "window": w, "force": "--force" in rest, "ok": ok,
                     "message": msg})
                display("", msg, "info" if ok else "warn")
            else:
                sys.stderr.write("usage: agent-pause.py limit-add <window> | limit-tick"
                                 " | limit-auto on|off|toggle | limit-resume [--force] <window>\n")
                return 2
        except Exception as e:
            msg = "rate limit error (%s): %s: %s" % (cmd, type(e).__name__, e)
            log({"mode": "error", "message": msg})
            if cmd in ("limit-auto", "limit-resume"):   # Mack's own action: say so
                try:
                    display("", msg, "error")
                except Exception:
                    pass
        return 0
    if cmd == "hold-tick":   # snooze.sh wake-due, each minute of such a hold
        try:
            hold_tick()
        except Exception as e:
            log({"mode": "error", "message": "hold tick: %s: %s" % (type(e).__name__, e)})
        return 0
    if cmd == "status":
        status()
        return 0
    if cmd == "dry-run":
        try:
            dry_run()
        except StatusUnavailable as e:
            print("cannot tell who is working: %s" % e)
            return 1
        return 0
    if cmd == "watch" and len(argv) > 2 and argv[2] in ("pause", "resume"):
        try:
            rest = argv[3:]
            press = rest[rest.index("--press") + 1] if "--press" in rest[:-1] else None
            watch(argv[2], demo="--demo" in rest, press=press)
        except Exception as e:   # a crash would just blink the popup shut
            log({"mode": "error", "message": "watch: %s: %s" % (type(e).__name__, e)})
            print("pause key: the %s view failed (%s: %s); the agents were messaged anyway.\n"
                  "Details in %s. Any key to close." % (argv[2], type(e).__name__, e, LOG))
            sys.stdout.flush()
            import select
            select.select([sys.stdin], [], [], 30)
        return 0
    sys.stderr.write("usage: agent-pause.py key|toggle|resume <client_name> | stop-kids <window> | dismiss|void [client_name]"
                     " | status | dry-run | release-held | hold-tick"
                     " | watch pause|resume [--demo] [--press <id>]"
                     " | limit-add <window> | limit-tick | limit-auto on|off|toggle"
                     " | limit-resume [--force] <window>\n")
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
