#!/usr/bin/env bash
# Agent tab watcher — presence daemon backing agent-tab-indicator.sh.
#
# Hooks give instant state transitions but can't cover two cases:
#   1. presence with no events yet (agent just launched, or hooks untrusted —
#      codex requires interactive trust approval for new hook entries), and
#   2. cleanup when the agent dies without firing SessionEnd (SIGKILL,
#      kill-pane SIGHUP, crash) — SessionEnd is best-effort for both agents
#      (codex additionally clamps its SessionEnd hook timeout to 3s).
#
# Every POLL_SECONDS this daemon matches agent processes to tmux windows by
# TTY and reconciles the per-window @agent_state option:
#   agent present + no state           → idle    (seed presence)
#   agent present + no @agent_kind     → its comm's kind (codex|claude|opencode|grok|copilot|agy)
#   no agent     + any state OR summary → unset @agent_state/@agent_summary (GC)
#   no agent     + fresh @agent_born    → left alone (BIRTH GRACE: a claude tab
#                                         marked an agent at creation, before
#                                         claude itself is running)
#   agent        + @agent_born          → unset @agent_born (it arrived)
# Hook-set states (running/needs-input/done) are never overridden while the
# agent lives, except by the agent's own record of the turn: a `running` its
# session/rollout says is over, and a codex `needs-input` or `running` whose
# rollout ended the turn after the state was stamped (see the reconcile).
# When such an ending closes a turn another agent started, the window gets
# back its saved prior state instead (AGENT-ORIGINATED TURNS); while the pause
# key's @agent_paused is set, every such ending writes `paused` (and nothing
# here ever moves a `paused` window: docs/agent-pause.md, "The paused state").
# A codex turn that ended on a usage limit is marked rate-limited (paused +
# @agent_limit), and agent-pause.py's limit-tick is kicked when a limit may
# have lifted (RATE-LIMITED AGENTS, below).
#
# It also makes tabs aware of background Claude WORKFLOWS. A backgrounded
# Workflow keeps running after the main turn's Stop fires (so the tab would
# otherwise read done/idle). There's no hook for it, but the workflow runtime
# writes a live dir subagents/workflows/wf_<id>/ and only writes the terminal
# state file workflows/wf_<id>.json at completion — so a workflow is in-flight
# iff its runtime dir exists without that completion file. Per claude window we
# map pane→pid→session (~/.claude/sessions/<pid>.json) and set a per-window
# @agent_workflow flag the formats render as a distinct blinking gear.
# (Workflows are a Claude feature; a codex pid has no ~/.claude/sessions
# file, so codex windows fall through the lookup naturally.)
#
# It also flags COMPUTER USE. cua-mcp-shim stamps every driver tool call into
# ~/Library/Application Support/CuaNotch/activity.json with the owning agent's pid, which is
# the same pane→pid map the workflow lookup already builds — so a window whose
# agent has driven an app within CUA_LIVE seconds gets a per-window @agent_cua
# flag, rendered as a blue robot. This is the tab-bar twin of CuaNotch's blue
# glow segment: same source of truth, same meaning, same hue.
#
# It also drives the running-state animation: while ANY window is in state
# running OR has @agent_workflow / @agent_cua set, the global @agent_blink
# option toggles each tick and the window formats alternate the glyph between
# its color and a dimmed copy of THE SAME hue (a brightness pulse, matching
# CuaNotch's breathing glow — never a hue swap, which would make a state look
# like a different state). Nothing running → no toggling, no redraws.
#
# Process matching is by `ps -o comm` basename — NOT #{pane_current_command}:
# tmux reads the kernel p_comm, which for Claude Code is the version-named
# binary ("2.1.170"), while ps comm reflects argv[0] ("claude"). The bare
# version-string pattern is kept as a fallback in case a Claude build stops
# setting its process title. Codex's npm wrapper spawns the native binary
# vendor/<triple>/bin/codex → comm basename "codex" (plus a "node" parent we
# don't match). OpenCode is one native process, comm "opencode", and counts
# only as its interactive TUI (opencode_tui_args: `opencode serve` is not an
# agent). Grok Build likewise: comm `grok` (or the real binary's
# `grok-macos-aarch64`; is_grok_comm), interactive TUI only (grok_tui_args:
# `grok -p`, `grok agent stdio`, `grok sessions` are not agents), its turn
# state from its own session records (grok_status). GitHub Copilot CLI (comm
# `copilot`) and agy (comm `agy`) count as their interactive TUIs only
# (copilot_tui_args, agy_tui_args); their states come from hooks, with
# backstops from their session's own store that the hooks name in
# @agent_record (copilot_tail: an Esc's persisted `abort`; agy_status: a
# tool approval wait, the background-task drain).
# Candidates come from
# `pgrep` (cheap), and each one's tty+comm from a single-pid ps, cached per
# pid — see PROCESS DISCOVERY in the loop.
#
# TICK TRACE (live measurement, no restart needed). If the file
#   ${TMPDIR:-/tmp}/agent-tab-watcher.$UID.trace
# EXISTS at the start of a tick, the tick appends one line to it:
#   <epoch> <tick_ms> <windows> <agents>
# epoch = integer seconds at tick start, tick_ms = wall time from the top of
# the tick to just before its sleep, windows = distinct windows reconciled
# (a window linked into two sessions counts once; idle fast-path windows
# count), agents = tty-owning agent processes seen. `: > that-file` to start, `rm` it to stop
# (it is never truncated or rotated by the watcher). Ticks that bail out on
# the failure path write no line. Needs $EPOCHREALTIME (bash 5); with tracing
# off the cost is one builtin file test per tick, no fork.
#
# AGENT EVENT LOG (the sidebar's "log" section reads it). Every time a tick
# reads a window's @agent_state as different from what the previous tick
# read, one line is appended to
#   ${TMPDIR:-/tmp}/agent-events.$UID.log     (a trailing / on TMPDIR is dropped)
# as US (\x1f) separated fields, newline-terminated:
#   epoch US window_id US session US window_index US state US prev_state US
#   detail_kind US title US detail
# epoch = integer seconds of the tick, state = the new @agent_state,
# prev_state = the last one read ("" for a window first seen with a state),
# title = @agent_summary, else the window name (the roster's fallback),
# detail_kind/detail = @agent_detail_kind/@agent_detail as read with it, both
# left EMPTY on an idle line (the discharge, the stuck-running reconcile and a
# bare SessionStart change only the state, so the detail still describes the
# event before). US, \n and \r are stripped from every value. Only non-empty
# states are logged: a window whose state is unset (GC) or that disappears
# writes nothing. It compares what tmux HOLDS, read once a tick, so a change
# the watcher makes itself (the idle seed, the seen-it discharge) is logged
# once, a tick later, like any other.
# RESTARTS (`prefix r`, ensure_watcher's reap) must not lose a transition
# that landed while no watcher ran: the first tick compares each window with
# the state of its NEWEST log line instead of logging nothing - but only
# while that line's session+index still match the window id in the read
# (ids restart from @0 with the tmux server). A window without such a line is
# a silent baseline.
# Capped: past EV_MAX (2000) lines the file is rewritten to its newest
# EV_KEEP (1000) via a temp file + mv in the same directory (stray temps are
# swept at startup). Only a regular file (or none) is ever written: a FIFO
# there would block the daemon, a symlink would redirect it. The watcher is
# the only writer; appends are builtin printf, no fork.
#
# AGENT SLOTS (@agent_slot, the number labels agent-ui's Option-W menu and
# sidebar show). Every ELIGIBLE window carries the window option @agent_slot,
# a decimal integer >= 1. Eligible = in the ACTIVE set (agent-jump's queue
# plus working, the menu's Active tab): @agent_state running, failed,
# needs-input or done, OR @agent_state is idle AND @agent_pending is an
# epoch no older than 600 s (an answered prompt: its turn resumes, the
# number stays; an older or junk stamp is unset by the tick), OR
# @agent_workflow set, OR @agent_cua set (so a done with a gear counts, as
# working) - AND at least one of the window's links in a session outside
# SLOT_EXCLUDE (agent-jump.sh's EXCLUDE, byte for byte: agents stash
# scratch btop-popup master). A seen done (idle, no pending), no state, or no agent
# at all is not active. A window linked into several sessions has one window
# option, so it holds one slot. The rules live in the SLOT CORE (agent-core-lib.sh,
# shared with agent-tab-indicator.sh): the hook STAMPS a window the
# moment it sets an active state (under the slot lock), and this tick is the
# backstop - it stamps what became active without a hook (a gear, a robot),
# releases, and repairs. Each tick, after the per-window reconcile (so its
# own writes - the stuck-running reconcile, the seen-it discharge, the GC
# - count at once):
#   - a slot on a window that is not eligible is unset (its agent went idle
#     or exited, it was parked into stash, ...). A closed window simply
#     leaves the read; its number is free from that tick on. A MISSING agent
#     pane releases nothing early: tmux-thumbs swaps the pane out for
#     seconds, so the state AND the @agent_workflow / @agent_cua flags are
#     held until the GC streak (GC_TICKS) expires, and only then dropped.
#   - eligible windows keep a VALID slot (^[1-9][0-9]{0,8}$: canonical
#     decimal, no sign, no leading zero) that no other eligible window
#     claims; on a duplicate the lower window id (numeric: @12 < @100) keeps
#     it.
#   - every other eligible window (none, junk, a duplicate's loser) gets the
#     LOWEST positive integer no eligible window holds, filled in order of
#     session name in BYTE order (LC_ALL=C: "Zeta" < "alpha"), then window
#     index, then window id. A linked window sorts by its byte-smallest
#     visible session and its index there.
# No other window's slot ever changes, so a closed agent leaves a gap and the
# ones above stay put; the next new agent fills the lowest gap. Stateless:
# whether anything needs doing is decided from the tick's one list-panes read
# (the slot and @agent_pending ride in it), fork-free, so the idle fast path
# needs nothing extra and a restart re-reads the slots tmux holds instead of
# renumbering. Only a tick that has something to write takes the slot lock,
# re-reads (one list-windows -a: a hook may have stamped since), decides
# again from that and writes in one tmux call; refresh-client -S stays its
# own call after it (a set on a window closed since the read fails, and a
# failure ends the rest of a tmux command list).
#
# Singleton + lifecycle: PID-file guard, exits when the tmux server goes
# away, writes only on change then refresh-client -S.
# Spawned from tmux.conf via `run-shell -b`. set -u/-e relaxed: a daemon
# must survive transient tmux command failures mid-loop.

# 1s: doubles as the blink interval for the running-glyph animation.
POLL_SECONDS=1
# Field separator for multi-field list-windows reads (see the states read).
US=$'\x1f'
# Tests only: exit after this many ticks (unset = run forever).
MAX_TICKS="${AGENT_TAB_WATCHER_MAX_TICKS:-}"

command -v tmux >/dev/null 2>&1 || exit 0
# Bash 4+ required (associative arrays here and in agent-session-lib.sh).
# Under macOS /bin/bash 3.2 `declare -A` fails and the loop would die
# mid-tick; leave before touching the pidfile or reaping anything.
[ "${BASH_VERSINFO[0]:-0}" -ge 4 ] || exit 0

# DEFAULT SERVER ONLY. The singleton below is per-USER (one pidfile, a pgrep
# sweep over every matching command line), but tmux.conf is loaded by every
# server — and agents here routinely start scratch servers with `tmux -L
# <name>` (notchlab, stashtest, ...) that source it. On 2026-10-01 a
# `tmux -L notchlab` test server's run-shell spawned a watcher that reaped the
# real one and then drove @agent_blink on the scratch server, so every working
# tab on the user's server sat frozen on plain blue (= idle). run-shell and the
# agent hooks both inherit TMUX="<socket>,<pid>,<session>"; anything not on the
# default socket leaves BEFORE touching the pidfile or killing anything. Empty
# TMUX means the tmux CLI targets the default server anyway, so that's allowed.
# The FULL path, not the basename: a server under a private TMUX_TMPDIR is also
# called "default" (how agents isolate tests), and it must not reap the real one.
# Same rule as kill-guard.sh / resurrect-save.sh.
_sock="${TMUX%%,*}"
if [ -n "$_sock" ]; then
    case "$_sock" in
        "/private/tmp/tmux-${UID:-$(id -u)}/default"|"/tmp/tmux-${UID:-$(id -u)}/default") ;;
        *) exit 0 ;;
    esac
fi

# Singleton: every tmux.conf reload (`prefix r`) re-runs the spawn line, so a
# plain check-then-write leaks daemons (a transiently-exiting watcher with an
# unconditional trap can delete a live sibling's pidfile, then the next reload
# finds none and starts another). Reap any prior instance, then claim the
# pidfile, and only clean it up on exit if it's still ours.
PIDFILE="${TMPDIR:-/tmp}/agent-tab-watcher.${UID:-$(id -u)}.pid"
SELF="$HOME/.config/tmux/scripts/agent-tab-watcher.sh"
# Per-tick mtime reference files (see CHANGE STAMPS below). Named with our
# own pid so cleanup() only ever removes this instance's set.
STAMPS="${TMPDIR:-/tmp}/agent-tab-watcher.${UID:-$(id -u)}.$$.stamp"
# The agent event log (see AGENT EVENT LOG); its rotation temps are
# "$EVLOG.<pid>.tmp", swept with the stamps below.
EVLOG="${TMPDIR:-/tmp}"
EVLOG="${EVLOG%/}/agent-events.${UID:-$(id -u)}.log"

# STATE NOTICE (see agent-tab-indicator.sh, which posts the same name): this
# tick wrote some window's agent options (@agent_state, or a flag-only one:
# @agent_cua, @agent_workflow, the kids options), so `agent-status serve`
# republishes (agent-state contract §5.3) and CuaNotch re-reads tmux.
notify_state() {
    local name="${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}"
    [ -n "$name" ] || return 0
    notifyutil -p "$name" >/dev/null 2>&1 || true
}

# THE PUBLISHER (agent-state contract §5.3). `agent-status serve` is the one
# writer of the derived options the tab bar draws (@agent_show / _loud /
# _tint / _motion / _glyph / _busy). tmux.conf starts it next to this
# watcher; each tick here keeps it alive: its serve.pid read and `kill -0`d
# with builtins (no fork while it is healthy), and if it is dead a new
# `serve` started detached, at most once per AS_RESPAWN_EVERY s (serve's own
# lock keeps it to one: a second copy exits 0 at once). AGENT_STATUS_BIN and
# AGENT_STATUS_DIR are the binary's own overrides (tests); its dir is
# ${XDG_STATE_HOME:-$HOME/.local/state}/agent-status otherwise.
# NO FALLBACK DERIVATION: with the publisher dead for AS_DOWN_TICKS ticks in
# a row (binary missing, or it will not stay up), the global
# @agent_status_down is set and every agent tab draws a red ! in its glyph
# slot (tmux.conf "PUBLISHER DOWN") instead of guessing; it is unset as soon
# as a publisher answers again. Written only when it changes (the tick's
# read carries the global).
AS_BIN="${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}"
AS_PIDFILE="${AGENT_STATUS_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/agent-status}/serve.pid"
AS_RESPAWN_EVERY=10
AS_DOWN_TICKS="${AGENT_TAB_WATCHER_STATUS_DOWN_TICKS:-20}"   # (tests shorten it)
as_live=0         # this tick: serve.pid names a live process
as_dead_ticks=0   # consecutive ticks without one
as_next_try=0     # epoch before which no respawn is tried
as_pid=""         # the last pid whose identity was checked ...
as_pid_ok=0       # ... and whether it is an `agent-status serve`
# A live pid is not a publisher (a stale serve.pid's number can be reused):
# a NEW pid value costs one `ps -o command=` to confirm it runs
# `agent-status serve`; the answer is cached for as long as the file names
# it, so a healthy publisher still costs no fork per tick.
as_check() {
    local pid="" now cmd
    { read -r pid < "$AS_PIDFILE"; } 2>/dev/null
    if [[ $pid =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null; then
        if [ "$pid" != "$as_pid" ]; then
            as_pid=$pid
            cmd=$(ps -o command= -p "$pid" 2>/dev/null)
            if [[ $cmd == *agent-status*" serve"* ]]; then as_pid_ok=1; else as_pid_ok=0; fi
        fi
        if [ "$as_pid_ok" = 1 ]; then
            as_live=1; as_dead_ticks=0
            return 0
        fi
    else
        as_pid=""; as_pid_ok=0
    fi
    as_live=0; as_dead_ticks=$((as_dead_ticks + 1))
    printf -v now '%(%s)T' -1
    if [ "$now" -ge "$as_next_try" ] && [ -x "$AS_BIN" ]; then
        as_next_try=$((now + AS_RESPAWN_EVERY))
        ( exec "$AS_BIN" serve </dev/null >/dev/null 2>&1 & )
    fi
    return 1
}
# as_flag SEEN: the @agent_status_down this tick's read saw; write the change.
as_flag() {
    local want=""
    [ "$as_dead_ticks" -ge "$AS_DOWN_TICKS" ] && want=1
    [ "$want" = "$1" ] && return 0
    if [ -n "$want" ]; then
        tmux set-option -g @agent_status_down 1 \; refresh-client -S >/dev/null 2>&1
    else
        tmux set-option -gu @agent_status_down \; refresh-client -S >/dev/null 2>&1
    fi
    return 0
}

# A PID IS NOT AN IDENTITY. cleanup() only unlinks the pidfile on a normal
# EXIT, so a SIGKILLed watcher leaves a live-looking pid behind — and pid
# churn on this machine is ~1000/10s, so the space wraps in ~15 minutes. By
# the next `prefix r` that number is very likely some unrelated process, and
# `kill -0` says only "a process exists", not "it is mine". This used to
# SIGTERM whatever answered. Exactly the hazard the -fx sweep below documents
# ("killing a bystander is not [harmless]") — the pidfile path just had no
# equivalent guard. One ps, at startup only; the loop never forks for this.
is_watcher_pid() {
    local cmd
    cmd="$(ps -o command= -p "$1" 2>/dev/null)"
    [ "$cmd" = "bash $SELF" ] || [ "$cmd" = "/bin/bash $SELF" ] || [ "$cmd" = "$SELF" ]
}

prev=$(cat "$PIDFILE" 2>/dev/null || true)
if [ -n "$prev" ] && [ "$prev" != "$$" ] && kill -0 "$prev" 2>/dev/null \
   && is_watcher_pid "$prev"; then
    kill "$prev" 2>/dev/null || true
fi
# Belt to the pidfile's braces: also sweep for stragglers whose pidfile we
# can't see (a respawn under a different TMPDIR, a cleaned tmp dir). Two live
# daemons would both toggle @agent_blink each second and the glyph would sit
# on one color — the exact symptom this daemon exists to produce. One pgrep at
# startup only; the loop below never forks for this.
#
# -fx (whole command line must match EXACTLY) is load-bearing: a substring
# `pgrep -f agent-tab-watcher` also matches any shell, editor or grep whose
# argv merely mentions this path, and we kill what we match. Missing a stray
# spawned some other way is harmless (the pidfile still covers the normal
# case); killing a bystander is not. ($SELF is defined with is_watcher_pid
# above, which applies the same exactness to the pidfile path.)
if command -v pgrep >/dev/null 2>&1; then
    for stray in $(pgrep -fx "bash $SELF" 2>/dev/null; pgrep -fx "/bin/bash $SELF" 2>/dev/null; pgrep -fx "$SELF" 2>/dev/null); do
        if [ "$stray" != "$$" ] && [ "$stray" != "$PPID" ]; then
            kill "$stray" 2>/dev/null || true
        fi
    done
fi
# ATOMIC WRITES ONLY. `echo $$ > "$PIDFILE"` is truncate-THEN-write, and in
# that window a reader sees an empty file: measured ~22% empty reads in a
# tight writer/reader loop. The pulse child reads this file every second and
# used to treat an empty read as "I've been superseded" and exit, which froze
# the pulse for good (~1-2 child deaths a day). A CLAIM (startup, or a tick
# that finds the file empty/missing) writes a sibling temp file and renames it
# over the pidfile: rename(2) within one directory is atomic, so a reader sees
# the old complete inode or the new complete one, never a half-written one.
# The per-tick restamp does not use this (see restamp_pidfile): an mv is a
# fork, and the loop runs 86400 times a day.
write_pidfile() {
    printf '%s\n' "$$" > "$PIDFILE.$$" 2>/dev/null \
        && mv -f "$PIDFILE.$$" "$PIDFILE" 2>/dev/null \
        || rm -f "$PIDFILE.$$" 2>/dev/null
}
write_pidfile
# Stamp sets left by instances that never ran cleanup() (SIGKILL). Every
# other instance has been reaped above, and a stamp that vanishes under a
# live reader only ever reads as "changed" (see changed_since). Startup only.
# Same for an event-log rotation temp a killed instance left mid-rewrite.
rm -f "${TMPDIR:-/tmp}/agent-tab-watcher.${UID:-$(id -u)}".*.stamp.* "$EVLOG".*.tmp 2>/dev/null
# Heartbeat restamp, builtin only. Called only when the file already reads
# exactly "$$" (ours), so this rewrites the IDENTICAL bytes in place: `1<>`
# opens read-write WITHOUT truncating, so a concurrent reader sees the same
# complete content before, during and after, and the write() still advances
# the mtime that ensure_watcher and the roster treat as the liveness clock.
restamp_pidfile() {
    printf '%s\n' "$$" 2>/dev/null 1<>"$PIDFILE" || write_pidfile
}
# Is $BLINK_PID still OUR running pulse child? Asked of bash's own job table,
# never of the pid alone: once the child dies and bash reaps it, that number
# is free for reuse (the pid space wraps in ~15 minutes here), and `kill -0`
# would happily answer for a stranger. `jobs -r` lists only async children
# this shell forked and has NOT yet reaped as dead - and an unreaped child's
# pid cannot be reused - so membership is proof of identity. (A comsub fork,
# so only where it is rare: cleanup, not the 1 Hz loop.)
blink_is_ours() {
    [ -n "${BLINK_PID:-}" ] || return 1
    case " $(jobs -rp 2>/dev/null | tr '\n' ' ') " in
        *" $BLINK_PID "*) return 0 ;;
    esac
    return 1
}
# Remove the pidfile on exit only if it's still ours. The signal traps must
# EXIT (a bare cleanup trap on TERM/INT/HUP would run the handler and then
# RESUME the loop — the daemon would survive `kill`, which is exactly how the
# old version leaked); routing signals through `exit 0` fires the EXIT trap.
# The pulse child is killed only after blink_is_ours re-verifies it: this used
# to `kill "$BLINK_PID"` unconditionally, and a child that had died earlier
# left a number that could, by now, be any unrelated process.
cleanup() {
    if blink_is_ours; then
        kill "$BLINK_PID" 2>/dev/null
    fi
    BLINK_PID=""
    [ "$(cat "$PIDFILE" 2>/dev/null)" = "$$" ] && rm -f "$PIDFILE"
    [ -e "$PIDFILE.$$" ] && rm -f "$PIDFILE.$$"
    # A TERM landing mid-section must not leave the slot lock to time out.
    declare -F slot_unlock >/dev/null && slot_unlock
    # Guarded: an empty $STAMPS would make this `rm -f .*` in the cwd.
    [ -n "${STAMPS:-}" ] && rm -f "$STAMPS".* 2>/dev/null
}
trap cleanup EXIT
trap 'exit 0' INT TERM HUP

is_agent_comm() {
    # ${1##*/}, not basename: this used to run for every tty-owning process
    # on every 1s tick (~60 fork+exec per tick, ~5M/day) — measured
    # 109ms/tick vs 9.5ms for the builtin. (Now it runs once per newly seen
    # pgrep candidate, but there is still no reason to fork for it.) ps
    # `comm` is never "/" or a trailing-slash path,
    # so the expansion is exactly equivalent here (and it doesn't choke on
    # comm values like "-zsh", which basename parses as an option).
    local base="${1##*/}"
    case "$base" in
        claude|codex|opencode|copilot|agy) return 0 ;;
    esac
    is_grok_comm "$base" && return 0
    # Claude's binary is version-named (e.g. "2.1.170") in case its
    # process-title rename ever stops applying. Anchored regex, digits-only
    # segments — a case glob like [0-9]*.[0-9]*.[0-9]* would also match
    # IP-like or suffixed names ("10.0.0.1", "1.2.3-beta").
    [[ "$base" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
}

# Grok Build's comm basename ($1, already basenamed): `grok` (~/.grok/bin/grok,
# the usual symlink) or the real binary's name when launched by its own path,
# `grok-macos-aarch64` (and ps/pgrep may hand back its 16-char p_comm,
# `grok-macos-aarch`, which the same shape covers). The platform word is
# spelled out so a `grok-mcp-server` is not a grok. Never `agent`: another
# symlink to the same binary, far too generic a name. Builtin regex.
is_grok_comm() {
    [[ "$1" =~ ^grok(-(macos|linux|windows)-[a-z0-9_]+)?$ ]]
}

# Claude Code's own view of whether the session is mid-turn, stored in the
# caller's `st` as "busy" | "idle" | "" (unknown/not a claude session).
# Assigned, not echoed: `st=$(session_status ...)` was a comsub, i.e. a fork
# per running claude window per tick, around a function that is otherwise
# all builtins.
#
# ~/.claude/sessions/<pid>.json carries a "status" field that Claude maintains
# itself, and it is the only GROUND TRUTH here — every other signal we have is
# an inference from hooks, and hooks only tell us about transitions they
# actually fire. Interrupting a turn with Esc fires NOTHING: no Stop, no
# StopFailure (there is no interrupt/abort event in the wired set at all), so
# @agent_state sat at `running` and the tab pulsed for a session doing nothing
# — reported from the field, reproduced with tab main:3 showing running while
# its session file read idle for 156s. Same stuck state arrives from a missed
# Stop, a hook that failed to run, or the deliberate SessionStart(compact)
# skip, so reconciling against status fixes the whole class rather than one
# cause. Builtin read, no fork; unknown values are left alone deliberately.
session_status() {
    local sf raw
    st=""
    [ -n "$1" ] || return 0
    sf="$HOME/.claude/sessions/$1.json"
    [ -f "$sf" ] || return 0
    raw="$(<"$sf")"
    [[ $raw =~ \"status\":\"([^\"]+)\" ]] && st="${BASH_REMATCH[1]}"
    return 0
}
# gate_status WIN PID: the same into `st`, for A DIALOG GONE only, whatever
# config dir the session runs with: ~/.claude, abby's ~/.claude-abby (its
# sessions/ is a link to the first, but need not stay one) or a `cswap run N`
# profile, ~/.claude-swap-backup/sessions/<N>-<email>. The newest file of that
# pid (an old one can outlive its process). Found once per window and pid,
# with builtins, and kept in GATE_SF. (session_status stays as it is: what it
# answers moves @agent_state.)
declare -A GATE_SF=()
gate_status() {
    local f best="" raw
    st=""
    [ -n "$2" ] || return 0
    best="${GATE_SF[$1]:-}"
    if [ "${best##*/}" != "$2.json" ] || [ ! -f "$best" ]; then
        best=""
        for f in "$HOME/.claude/sessions/$2.json" "$HOME/.claude-abby/sessions/$2.json" \
                 "$HOME"/.claude-swap-backup/sessions/*/sessions/"$2.json"; do
            [ -f "$f" ] || continue
            if [ -z "$best" ] || [ "$f" -nt "$best" ]; then best="$f"; fi
        done
        [ -n "$best" ] || return 0
        GATE_SF[$1]="$best"
    fi
    raw="$(<"$best")"
    [[ $raw =~ \"status\":\"([^\"]+)\" ]] && st="${BASH_REMATCH[1]}"
    return 0
}

# OpenCode's answer, from the status file its tmux-agent-state plugin keeps:
#   ${XDG_STATE_HOME:-$HOME/.local/state}/tmux-agent/opencode/<pid>.status
# one line, "busy" or "idle", written atomically (tmp + rename) on every
# session status change and removed (best effort) when the process exits.
# Into the caller's `st` like session_status: "busy" | "idle" | "" (no file,
# or anything else - left alone, the same conservative failure). Builtin read,
# no fork; the file is a few bytes.
OPENCODE_STATUS_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/tmux-agent/opencode"
opencode_status() {
    local sf raw
    st=""
    [ -n "$1" ] || return 0
    sf="$OPENCODE_STATUS_DIR/$1.status"
    [ -f "$sf" ] || return 0
    raw="$(<"$sf")"
    case "$raw" in busy|idle) st="$raw" ;; esac
    return 0
}

# Is this opencode command line ($1, `ps -o args=`) the interactive TUI? Only
# that is an agent. `opencode` with no subcommand, a project dir
# (`opencode ~/code/x`), -c/--continue, -s/--session <id>, --mini, `opencode
# pr <n>` (checks the PR out, then runs the TUI): yes. Every other subcommand
# - serve, web, acp, mcp ..., debug ..., run (one-shot), attach <url> (a TUI,
# but on a remote server whose plugin cannot report this pane, so it would
# sit `idle` forever), export, stats, models, ... - is a shell running a
# command, not an agent tab. The first bare word decides; options that take
# a value skip it (`opencode -m openai/gpt-5 serve` is still serve). ps
# joins argv with spaces, so a --prompt with spaces in it can shift that by
# a word - harmless unless its 2nd word is a subcommand name. Builtins only.
opencode_tui_args() {
    local -a a
    local i=1 w
    read -r -a a <<<"$1"
    while [ "$i" -lt "${#a[@]}" ]; do
        w="${a[i]}"
        case "$w" in
            --log-level|--port|--hostname|--mdns-domain|--cors|-m|--model|-s|--session|--prompt|--agent|--replay-limit)
                i=$((i + 2)); continue ;;
            --) return 0 ;;
            -*) i=$((i + 1)); continue ;;
            completion|acp|mcp|attach|run|debug|providers|auth|agent|upgrade|uninstall|serve|web|models|stats|export|import|github|session|plugin|plug|db)
                return 1 ;;
            *) return 0 ;;
        esac
    done
    return 0
}

# Is this copilot / agy command line ($1, `ps -o args=`) the interactive TUI?
# Same idea as opencode_tui_args (0 = the TUI, 1 = not). GitHub Copilot CLI
# (comm `copilot`: the Homebrew cask's single-executable binary, which runs
# the CLI under a restart supervisor of the same name): not with -p/--prompt
# (headless, also glued: -pTEXT), -h/--help, -v/--version, or a first bare
# word that is one of its subcommands (app, login, help, init, config,
# update, version, workflow, sessions, memories, plugin, mcp, skill,
# instruction, lsp, sandbox, completion). agy (Google's Antigravity CLI,
# comm `agy`, one native Go binary): not with -p/--print/--prompt (its
# -i/--prompt-interactive IS the TUI), -h/--help, --version, or a
# subcommand (acp, agent(s), changelog, help, install, mcp, mic-serve,
# models, plugin(s), remote-control, update); Go takes -flag and --flag
# alike. Options that take a value skip it; -i (an initial prompt, whose
# unquoted words follow in ps's argv) is the TUI outright. Builtins only.
copilot_tui_args() {
    local -a a
    local i=1 w
    read -r -a a <<<"$1"
    while [ "$i" -lt "${#a[@]}" ]; do
        w="${a[i]}"
        case "$w" in
            --) return 0 ;;
            # -i PROMPT: the TUI; ps lost the quoting, so the prompt's
            # words that follow must not read as a subcommand or a flag.
            -i|-i=*|--interactive|--interactive=*) return 0 ;;
            -p*|--prompt|--prompt=*|-h|--help|-v|--version) return 1 ;;
            --model|--reasoning-effort|--context|--auto-tier|--agent|-n|--name|--session-id|-C|--log-dir|--extension-sdk-path|--log-level|--stream|--output-format|--add-dir|--allow-tool|--deny-tool|--available-tools|--excluded-tools|--additional-mcp-config|--config-dir|--mode)
                i=$((i + 2)); continue ;;
            -*) i=$((i + 1)); continue ;;
            app|login|help|init|config|update|version|workflow|sessions|memories|plugin|mcp|skill|instruction|lsp|sandbox|completion)
                return 1 ;;
            *) return 0 ;;
        esac
    done
    return 0
}
agy_tui_args() {
    local -a a
    local i=1 w
    read -r -a a <<<"$1"
    while [ "$i" -lt "${#a[@]}" ]; do
        w="${a[i]}"
        case "$w" in
            --) return 0 ;;
            # -i PROMPT: the TUI (its prompt's words follow, unquoted).
            -i|-i=*|-prompt-interactive|-prompt-interactive=*|--prompt-interactive|--prompt-interactive=*)
                return 0 ;;
            -p|-p=*|-print|-print=*|--print|--print=*|-prompt|-prompt=*|--prompt|--prompt=*|-h|-help|--help|-version|--version)
                return 1 ;;
            -add-dir|--add-dir|-agent|--agent|-conversation|--conversation|-effort|--effort|-input-format|--input-format|-json-schema|--json-schema|-log-file|--log-file|-mode|--mode|-model|--model|-output-format|--output-format|-print-timeout|--print-timeout|-project|--project|-settings|--settings)
                i=$((i + 2)); continue ;;
            -*) i=$((i + 1)); continue ;;
            acp|agent|agents|changelog|help|install|mcp|mic-serve|models|plugin|plugins|remote-control|update)
                return 1 ;;
            *) return 0 ;;
        esac
    done
    return 0
}

# Is this grok command line ($1, `ps -o args=`) the interactive TUI? Same idea
# as opencode_tui_args, and the same rule agent-roster.py, agent-pause.py and
# agent-ui port. Returns 0 = the TUI; 1 = FIRMLY not: the argv has
# -p/--single/--prompt-file/--prompt-json (a headless single turn; -p also
# glued, `-phi`, `-p=hi`) or -h/--help/-v/--version (also as --help=/
# --version=, and any single-dash word starting -h/-v); 2 = PROBABLY not: the
# first bare word is a subcommand (grok_subcommand: `agent stdio|serve`,
# `leader ...`, `sessions`, `doctor`, ...). Probably, because ps joins argv
# with spaces and loses the quoting: `grok "help me fix X"` - a TUI with a
# prompt - reads `grok help me fix X`. So the caller asks grok_has_record
# before believing a 2, and keeps asking (GK_SOFT). Everything else -
# `grok`, `grok "fix x"`, -c, `-r ID`, `dashboard` - is the TUI. Options
# that take a value skip it (`--opt=value` is one word anyway); -r/--resume
# and -w/--worktree take an OPTIONAL one: the next word is their value unless
# it is an option or a subcommand (`grok -r sessions` is the sessions
# command). `--` only ends option scanning: the first bare word before it
# still decides (`grok mcp add x -- -y srv` is the mcp subcommand; `grok --
# mcp` the TUI with a prompt). A quoted prompt holding
# " -p " reads as headless - a shell, never a wrong agent. Builtins only.
grok_subcommand() {
    case "$1" in
        agent|leader|worker|clone|completions|doctor|du|disk-usage|export|help|inspect|login|logout|mcp|memory|models|plugin|sessions|setup|trace|update|usage|version|v|worktree|wrap)
            return 0 ;;
    esac
    return 1
}
grok_tui_args() {
    local -a a
    local i=1 w first=1 sub=0
    read -r -a a <<<"$1"
    while [ "$i" -lt "${#a[@]}" ]; do
        w="${a[i]}"
        case "$w" in
            --) break ;;
            # -p*/-h*/-v*: clap takes a short flag's value glued on (`-phi`,
            # `-p=hi`), and -h/-v cluster the same way.
            -p*|--single|--single=*|--prompt-file|--prompt-file=*|--prompt-json|--prompt-json=*|-h*|--help|--help=*|-v*|--version|--version=*)
                return 1 ;;
            --add-dir|--agent|--agents|--allow|--cwd|--debug-file|--deny|--disallowed-tools|--json-schema|--leader-socket|-m|--model|--max-turns|--output-format|--permission-mode|--reasoning-effort|--effort|--rules|-s|--session-id|--sandbox|--system-prompt-override|--system-prompt|--tools|--worktree-ref|--ref)
                i=$((i + 2)); continue ;;
            -r|--resume|-w|--worktree)
                i=$((i + 1))
                w="${a[i]:-}"
                if [ -n "$w" ] && [ "${w#-}" = "$w" ] && ! grok_subcommand "$w"; then
                    i=$((i + 1))
                fi
                continue ;;
            -*) i=$((i + 1)); continue ;;
        esac
        if [ "$first" = 1 ]; then
            first=0
            grok_subcommand "$w" && sub=1
        fi
        i=$((i + 1))
    done
    [ "$sub" = 1 ] && return 2
    return 0
}

# Grok's answer to session_status's question, into the caller's `st` the same
# way: "busy" | "idle" | "" (unknown - left alone). Grok keeps no per-pid
# status file, but two records it writes itself give the same ground truth:
#   $GROK_HOME/active_sessions.json  [{session_id, pid, pid_start, cwd, ...}]
#     (pid = the TUI's; /new and /resume rewrite it), and
#   $GROK_HOME/sessions/<cwd, URL-encoded>/<session_id>/events.jsonl
#     one event per line, {"ts":"…","type":"…",…}: turn_started opens a turn,
#     turn_ended{outcome: completed|error|cancelled} closes it (a cancelled
#     turn too, so an interrupt that fired no hook still ends here), and
#     NOTHING is written between a turn_ended and the next turn_started
#     (checked on a live session, 2026-11-02).
# So the file's LAST LINE decides: turn_ended is idle; turn_started or any
# in-turn event (phase_changed, loop_started, first_token, tool_*,
# permission_*, mcp_tool_call_*) is busy - which also answers a long turn
# whose turn_started is far back (3 of 9 turns in a live file ran 58-112 KB);
# the session-start events (the other mcp_*: servers starting before any
# turn) are "". Anything else - a type this does not know, a last line longer
# than the read - falls back to one awk pass over a bounded tail for the last
# turn_started/turn_ended, as codex_tail does; no marker there is "", the
# conservative failure. GROK_HOME (default ~/.grok) overrides the root (tests).
#
# FORK-LIGHT. Only called for a grok window that is `running` or whose idle
# pending stamp just expired - never for a settled idle/done one. The map is
# re-parsed (builtin) only when active_sessions.json or its directory moved
# (CHANGE STAMPS; the directory too because the file may be replaced by
# rename), and the session's events.jsonl is found once per session id by a
# glob (no need to re-encode the cwd). The tail is read per window like
# codex_tail_cached: reused while the file has not moved since the tick it
# was vouched for, one small `tail` (its only fork, ~2 ms) when it has. While
# a turn runs the file grows by ~17 KB a minute (phase_changed), so a running
# grok tab pays that one fork a tick, as a running codex tab does; a stuck
# one (the case this exists for) has a still file and pays nothing. The last
# line is cut out with the SHORTEST-suffix removal `%`, never `##*`: that one
# is quadratic (~1 ms on 4 KB here, against ~60 us). Entries no window asked
# for this tick are dropped at its end (GK_USED), the id->file map with the
# pid cache.
GROK_ROOT="${GROK_HOME:-$HOME/.grok}"
GROK_ACTIVE="$GROK_ROOT/active_sessions.json"
GROK_LAST_BYTES=4096      # the last line
GROK_SCAN_BYTES=65536     # the fallback scan
declare -A GK_SID=() GK_EV=()          # pid -> session id; session id -> events.jsonl
gk_map_tick=""                          # tick the map was last vouched for
declare -A GK_PATH=() GK_TICK=() GK_ST=() GK_USED=()
grok_tail() {
    local c p l
    st=""
    c=$(tail -c "$GROK_LAST_BYTES" "$1" 2>/dev/null) || return 0
    [ -n "$c" ] || return 0
    p="${c%$'\n'*}"                       # (the comsub dropped the final \n)
    if [ "$p" = "$c" ]; then l="$c"; else l="${c:${#p}+1}"; fi
    if [[ $l =~ ^\{(\"ts\":\"[^\"]*\",)?\"type\":\"([a-z_]+)\" ]]; then
        case "${BASH_REMATCH[2]}" in
            turn_ended) st=idle; return 0 ;;
            turn_started|phase_changed|loop_started|first_token|tool_*|permission_*|mcp_tool_call_*)
                st=busy; return 0 ;;
            mcp_*) return 0 ;;
        esac
    fi
    c=$(tail -c "$GROK_SCAN_BYTES" "$1" 2>/dev/null | awk '
        /^[{]("ts":"[^"]*",)?"type":"turn_started"/ { m = "busy" }
        /^[{]("ts":"[^"]*",)?"type":"turn_ended"/   { m = "idle" }
        END { printf "%s", m }')
    case "$c" in busy|idle) st="$c" ;; esac
    return 0
}
# The pid -> session id map from active_sessions.json, refreshed only when it
# (or its directory) moved since the tick it was last vouched for. Builtins.
grok_map() {
    local raw o sid
    local -a objs
    if [ -z "$gk_map_tick" ] || changed_since "$gk_map_tick" "$GROK_ACTIVE" "${GROK_ACTIVE%/*}"; then
        GK_SID=()
        if [ -f "$GROK_ACTIVE" ]; then
            raw="$(<"$GROK_ACTIVE")"
            IFS='}' read -r -d '' -a objs <<<"$raw"
            for o in "${objs[@]}"; do
                [[ $o =~ \"session_id\"[[:space:]]*:[[:space:]]*\"([^\"]+)\" ]] || continue
                sid="${BASH_REMATCH[1]}"
                [[ $o =~ \"pid\"[[:space:]]*:[[:space:]]*([0-9]+) ]] || continue
                GK_SID[${BASH_REMATCH[1]}]="$sid"
            done
        fi
    fi
    gk_map_tick=$tick_no
}
# Does grok pid $1 have a SESSION RECORD - is it a TUI whatever its argv
# looks like (grok_tui_args' 2)? grok-session-track.sh writes
#   ${TMPDIR}/tmux-assistant-resurrect/grok-<pid>.json
# at SessionStart (same dir resolution as its STATE_DIR), which no utility
# subcommand fires; active_sessions.json listing the pid says the same (but
# has been seen `[]` while a TUI ran, so the record comes first). A [ -f ]
# and grok_map: no fork.
GROK_REC_DIR="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}"
GROK_REC_DIR="${TMUX_ASSISTANT_RESURRECT_DIR:-${GROK_REC_DIR%/}/tmux-assistant-resurrect}"
declare -A GK_SOFT=()   # grok pid -> its tty, for a cached "probably not" (grok_tui_args 2)
grok_has_record() {
    [ -f "$GROK_REC_DIR/grok-$1.json" ] && return 0
    grok_map
    [ -n "${GK_SID[$1]:-}" ]
}
# grok_rec_sid PID: into sid the session_id of PID's session record, for a
# pid active_sessions.json does not list (it has been seen `[]` while a TUI
# ran). Builtin read, cached per pid while the record has not moved since the
# tick it was read (/new rewrites it); cleared with the pid cache.
declare -A GK_RSID=() GK_RTICK=()
grok_rec_sid() {
    local f="$GROK_REC_DIR/grok-$1.json" raw=""
    sid=""
    [ -f "$f" ] || return 0
    if [ -n "${GK_RTICK[$1]:-}" ] && ! changed_since "${GK_RTICK[$1]}" "$f"; then
        sid="${GK_RSID[$1]:-}"
        return 0
    fi
    IFS= read -r -d '' raw < "$f" 2>/dev/null || true
    [[ $raw =~ \"session_id\"[[:space:]]*:[[:space:]]*\"([^\"]+)\" ]] && sid="${BASH_REMATCH[1]}"
    GK_RSID[$1]="$sid"; GK_RTICK[$1]=$tick_no
    return 0
}
# grok_ev PID: into the caller's sid and ev the session id of grok PID's
# session and its events.jsonl (both "" when unknown; 1). Builtins and globs.
grok_ev() {
    local -a m
    sid=""; ev=""
    [ -n "$1" ] || return 1
    grok_map
    sid="${GK_SID[$1]:-}"
    [ -n "$sid" ] || grok_rec_sid "$1"
    [ -n "$sid" ] || return 1
    ev="${GK_EV[$sid]:-}"
    if [ -z "$ev" ] || [ ! -f "$ev" ]; then
        m=("$GROK_ROOT/sessions"/*/"$sid"/events.jsonl)
        ev="${m[0]}"
        [ -f "$ev" ] || { ev=""; return 1; }  # (an unmatched glob stays literal)
        GK_EV[$sid]="$ev"
    fi
    return 0
}
grok_status() {
    local pid="$1" w="$2" sid ev
    st=""
    grok_ev "$pid" || return 0
    GK_USED[$w]=1
    if [ "${GK_PATH[$w]:-}" = "$ev" ] && ! changed_since "${GK_TICK[$w]:-}" "$ev"; then
        st="${GK_ST[$w]}"
    else
        grok_tail "$ev"
        GK_PATH[$w]="$ev"; GK_ST[$w]="$st"
    fi
    GK_TICK[$w]=$tick_no
    return 0
}

# Codex's answer to the same question, from its rollout stream, into the
# caller's cx_mark = "started" | "complete" | "aborted" | "limit" (a
# task_complete whose error is usage_limit_exceeded: RATE-LIMITED AGENTS) |
# "" (unknown) and
# cx_ts = that event's own "timestamp", UTC to the second
# ("2026-10-04T21:53:53"; "" for a start, or a line whose head the tail cut).
# Codex has no ~/.claude/sessions equivalent and no pid→thread mapping we could
# follow, so agent-tab-indicator.sh stashes the thread's rollout_path in
# @agent_rollout (it already queries that row on every codex hook) and this
# reads the tail of it.
#
# The stream records turn boundaries explicitly: event_msg task_started opens a
# turn, task_complete closes it, and an INTERRUPT - Esc mid-turn, or Esc on an
# approval prompt - writes turn_aborted (reason "interrupted"). So the turn is
# live iff the most recent of the three is task_started — real state, not an
# inference from how recently the file was touched. Matched as the exact line
# shape codex 0.160 writes, checked against every rollout on disk (1661
# starts, 1468 completes, 138 aborts, all of this form):
#   {"timestamp":"2026-10-04T21:53:53.001Z","ordinal":594,"type":"event_msg",
#    "payload":{"type":"turn_aborted","turn_id":"…","reason":"interrupted",…}}
# "ordinal" is absent in older files; the key run from "type":"event_msg" on is
# the same everywhere. "timestamp" is always the line's first key, and it is
# used rather than payload.completed_at because 6 of the aborts (some as recent
# as 2026-10-05) and 21 of the completes carry no completed_at.
#
# A FAILED TURN (2026-12-14) has no event of its own either: it is a
# task_complete carrying an `error` object, which a finished turn never has
# (1893 task_completes on disk: 1849 without the key, 44 with it):
#   "payload":{"type":"task_complete",...,"last_agent_message":null,
#    "error":{"message":"Selected model is at capacity. Please try a different
#    model.","codex_error_info":"server_overloaded"},...}
# (rollout-2026-10-12T08-42-21-01a130c7…; also other, model_not_found,
# cyber_policy). usage_limit_exceeded stays the "limit" mark; any other error
# is "error", ended `failed` (its text: codex_limit_parse's CL_ETXT).
#
# A QUESTION TO MACK (request_user_input) writes no event_msg: the call is a
# response_item function_call, and its answer the function_call_output with
# the same call_id (rollout-2026-06-01T20-05-45-019e864b…, 03:08:58 the call,
# 03:10:44 the answer; 0.163+ adds "status"/"id" keys before "name" and
# "call_id", which the match below does not care about):
#   "payload":{"type":"function_call","name":"request_user_input",
#    "arguments":"{\"questions\":[{\"header\":…,\"question\":\"Which …?\",…",
#    "call_id":"call_CHeX…"}
# A call with no output and no turn end after it is an open question: the
# mark is "ask" (cx_ts the call's second, cx_txt its first question, cleaned).
# (`request_user_input_async` does not hold the turn: not matched.)
#   CODE MODE (codex 0.177.4, 2026-12-14; tests/fixtures/codex-0177): every
# tool runs inside a JavaScript `exec` cell, so a question is a
# response_item custom_tool_call "name":"exec" whose input CALLS it,
#   "input":"const r = await tools.message_user__request_user_input({\n
#    questions: [{\n header: \"Pick\",\n id: \"pick\",\n question: \"Pick
#    A or B?\",\n ..."
# and nothing else is written while it waits (no yield output, no event).
# The answer writes a retained_context "verified_answer" line, then the
# cell's custom_tool_call_output (same call_id) - "Script running with cell
# ID 3" when the cell yielded while Mack thought, then a `wait` call's
# function_call_output "Script completed". So the ask is open from the call
# until a verified_answer, the cell's own output that is not a yield, or a
# turn end (never another cell's output: review 2026-12-15). Only a real
# call counts (exec_asks: strings and comments blanked first). The
# question is the call's `question:` value (JS or JSON key form).
#
# Two more outputs: cx_last = the last timestamped line's second (a turn
# still writing after its Stop: A BLOCKED STOP), cx_txt = the ask's text.
# And two about the last task_started: cx_tid = its turn_id ("" when it fell
# out of the tail), cx_attr = 1 when it carries codex 0.177's
# "turn_attribution" (a turn a user or an agent started: every such turn
# has one; a COMPACTION's task_started has none - /compact runs as a turn of
# its own, task_started ... compacted ... task_complete, no prompt hook), 0
# when it has none, "" when NO task_started in the tail has one (a codex
# before 0.177 writes none at all: unknown, never "a compaction").
#
# Bounded tail, never the whole file: rollouts run to 27MB here (p90 791KB).
# 64KB holds the end of a turn with room to spare: across the 389 rollouts here
# that end between turns, the last turn end starts at most 29KB from EOF
# (measured 2026-10-08). If no marker falls in the
# tail the answer is "" and the caller does nothing, which is the same
# conservative failure as not looking at all.
#
# awk, NOT bash string ops. The obvious `${chunk##*"$marker"}` trick to find a
# last occurrence is O(n^2) on a 256KB string — it hung this function outright
# on the first large rollout it met. One linear pass instead; records are
# JSONL, one event per line, so the last line carrying any of the three
# markers decides. A truncated first line from the byte-oriented tail is
# harmless: at worst it is a marker with no timestamp, which never counts as
# "after" anything (cx_after).
CODEX_TAIL_BYTES=65536
codex_tail() {
    local rp="$1" out
    cx_mark=""; cx_ts=""; cx_last=""; cx_txt=""; cx_tid=""; cx_attr=""
    [ -n "$rp" ] && [ -f "$rp" ] || return 0
    # LC_ALL=C: the cleaner's class is bytes (a multibyte char is dropped,
    # never half-kept). Output "mark|ts|last|tid|attr|txt" (txt holds no '|',
    # and rides last).
    out=$(tail -c "$CODEX_TAIL_BYTES" "$rp" 2>/dev/null | LC_ALL=C awk '
        function ts(  t) {
            if (substr($0, 1, 14) != "{\"timestamp\":\"") return ""
            t = substr($0, 15, 19)
            return (t ~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]$/) ? t : ""
        }
        # One line, letters digits and ._:/@=+,()?!- only (safe inside a
        # single-quoted tmux argument), at most 80 characters.
        function clean(s) {
            gsub(/\\[nrt]/, " ", s); gsub(/[^A-Za-z0-9 ._:\/@=+,()?!-]/, "", s)
            gsub(/  +/, " ", s); sub(/^ /, "", s); sub(/ $/, "", s)
            if (length(s) > 80) s = substr(s, 1, 77) "..."
            return s
        }
        function cid() { return match($0, /"call_id":"[^"]*"/) ? substr($0, RSTART + 11, RLENGTH - 12) : "" }
        function answered() { ask = ""; m = "started"; t = "" }
        # The exec cell CALLS the tool: `tools.<ns>request_user_input(` in its
        # code, once JS strings ("...", the JSON-escaped \"...\"; single-quoted; backquoted)
        # and comments (/* */, // to the escaped \n) are blanked - a cell
        # that only mentions it ("// never call request_user_input(...)")
        # asks nothing. agent-state harness.rs strip_js is the same passes.
        function exec_asks(   p, s) {
            p = index($0, "\"input\":\""); if (!p) return 0
            s = substr($0, p + 9)
            gsub(/\\"([^\\]|\\[^"])*\\"/, "\"\"", s)
            gsub(/\047[^\047\\]*\047/, "\047\047", s)
            gsub(/`[^`]*`/, "``", s)
            gsub(/\/\*([^*]|\*[^\/])*\*\//, "", s)
            gsub(/\/\/([^\\]|\\[^n])*/, "", s)
            return match(s, /tools\.[A-Za-z0-9_]*request_user_input *\(/)
        }
        { l = ts(); if (l != "") last = l }
        index($0, "\"type\":\"session_meta\"") { meta = 1 }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"")  {
            m = "started"; t = ""; ask = ""; ay = 0
            tid = match($0, /"turn_id":"[^"]*"/) ? substr($0, RSTART + 11, RLENGTH - 12) : ""
            attr = index($0, "\"turn_attribution\":{") ? 1 : 0
            if (attr) anyattr = 1
        }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"") {
            m = (index($0, "\"codex_error_info\":\"usage_limit_exceeded\"") ? "limit" \
                 : (index($0, "\"error\":{") ? "error" : "complete")); t = ts(); ask = "" }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"turn_aborted\"")  { m = "aborted";  t = ts(); ask = "" }
        # A question: a top-level request_user_input call, or a code-mode
        # exec cell that calls it (not the _async one, which does not wait).
        (index($0, "\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",") \
          && index($0, "\"name\":\"request_user_input\"")) \
        || (index($0, "\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",") \
          && index($0, "\"name\":\"exec\"") && exec_asks()) {
            c = cid()
            if (c != "") {
                ask = c; at = ts(); q = ""
                if (match($0, /question(\\")? *: *\\"/)) {
                    q = substr($0, RSTART + RLENGTH, 600); e = index(q, "\\\""); if (e) q = substr(q, 1, e - 1)
                }
                aq = clean(q)
            }
            next
        }
        ask != "" && index($0, "\"type\":\"retained_context\",\"payload\":{\"type\":\"verified_answer\"") { answered(); next }
        ask != "" && (index($0, "\"type\":\"response_item\",\"payload\":{\"type\":\"function_call_output\"") \
                      || index($0, "\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\"")) {
            # Answered: the turn is live (whatever start fell out of the tail).
            # The cell itself yielding ("Script running", the question still
            # up) is not an answer; any other output of that cell is (an
            # error such as the Default mode "request_user_input is
            # unavailable"). Another cell output never closes this ask: a
            # yielded ask ends at its verified_answer (always written).
            if (cid() == ask && !index($0, "Script running with cell ID")) answered()
        }
        # NO MARKER AT ALL in a tail that is not the file start (no
        # session_meta, the first line; the first task_started follows it
        # within ~22 KB): a turn that has written more than the tail since
        # it started (624 of 856 real turns wrote > 64 KB) - still open.
        END { if (ask != "") { m = "ask"; t = at } else aq = ""
              if (m == "" && !meta && last != "") m = "started"
              if (!anyattr) attr = ""     # a codex that writes none (< 0.177): unknown
              printf "%s|%s|%s|%s|%s|%s", m, t, last, tid, attr, aq }
    ')
    IFS='|' read -r cx_mark cx_ts cx_last cx_tid cx_attr cx_txt <<<"$out" || true
    return 0
}
# codex_tail for window $1 (rollout $2), re-read only when it can have changed.
# A codex window sitting on an open prompt used to pay tail+awk (3 forks)
# every second for as long as it waited, on a file nobody was writing. The
# answer is a function of the file's bytes alone, so it is kept per window
# with the path and the tick it was last vouched for, and reused while the
# CHANGE STAMPS (below) say the file has not moved since: builtin -nt, and
# every doubt - an expired or missing stamp, a tie - reads as changed, i.e. a
# fresh read. A hit re-vouches at this tick: unchanged since stamp T means
# unchanged since this tick's later stamp too, and a write racing this look is
# newer than that stamp, so the next tick sees it. cx_after is NOT cached (the
# window's own stamp moves independently). An entry a tick does not touch -
# the window left running/needs-input, lost its agent, or is gone - is dropped
# at the end of that tick (CX_USED).
declare -A CX_PATH=() CX_TICK=() CX_MARK=() CX_TS=() CX_LAST=() CX_TXT=() CX_TID=() CX_ATTR=() CX_USED=()
# (A third argument names another reader with codex_tail's contract:
# copilot_tail, for a copilot window's events.jsonl. A window is one kind at a
# time, and its path is the cache key, so the two never answer for each other.
# cx_last / cx_txt / cx_tid / cx_attr are codex_tail's alone: "" from any
# other reader.)
codex_tail_cached() {
    local w="$1" rp="$2" fn="${3:-codex_tail}"
    CX_USED[$w]=1
    if [ "${CX_PATH[$w]:-}" = "$rp" ] && [ -f "$rp" ] \
       && ! changed_since "${CX_TICK[$w]:-}" "$rp"; then
        cx_mark="${CX_MARK[$w]}"; cx_ts="${CX_TS[$w]}"
        cx_last="${CX_LAST[$w]:-}"; cx_txt="${CX_TXT[$w]:-}"
        cx_tid="${CX_TID[$w]:-}"; cx_attr="${CX_ATTR[$w]:-}"
    else
        cx_last=""; cx_txt=""; cx_tid=""; cx_attr=""
        "$fn" "$rp"
        CX_PATH[$w]="$rp"; CX_MARK[$w]="$cx_mark"; CX_TS[$w]="$cx_ts"
        CX_LAST[$w]="$cx_last"; CX_TXT[$w]="$cx_txt"; CX_TID[$w]="$cx_tid"; CX_ATTR[$w]="$cx_attr"
    fi
    CX_TICK[$w]=$tick_no
}
# Did the turn end codex_tail found (cx_ts) land strictly AFTER this window's
# current state was stamped? @agent_since must describe the state as read
# ("<epoch> <state>"); a missing or mismatched stamp is "don't know" (the
# backstop restamps it this tick, so the next tick can answer). The epoch is
# rendered as the same UTC "YYYY-MM-DDTHH:MM:SS" and compared as a string,
# builtin only. Strictly after, to the second: an event in the stamp's own
# second could be the previous turn's end racing a new prompt (a queued
# message is submitted the instant a turn completes), and missing a real one
# only leaves the tab as it would have been without this check.
cx_after() {
    local e iso
    [ -n "$cx_ts" ] && [ "${since#* }" = "$state" ] || return 1
    e="${since%% *}"
    case "$e" in ''|*[!0-9]*) return 1 ;; esac
    TZ=UTC0 printf -v iso '%(%Y-%m-%dT%H:%M:%S)T' "$e" 2>/dev/null || return 1
    [[ "$cx_ts" > "$iso" ]]
}
# A CODEX BLOCKED STOP (2026-12-14): codex runs its Stop hooks in parallel,
# so when chezmoi-guard's Stop blocks, the indicator's has already written
# done (or idle, watched) for a turn that goes on - no task_complete, no new
# prompt event. cx_cont: the rollout says the turn is still OPEN (its last
# turn marker a task_started, or an open question) AND it wrote a line at
# least CX_CONT_GAP s after this done/idle state's stamp. A real Stop's
# task_complete follows it within the same moment; a stale rollout (an
# earlier thread killed mid-turn) has no line after the stamp. Same stamp
# rules as cx_after.
#   NOT A COMPACTION (2026-12-14). /compact runs as a turn of its own: a
# task_started with a NEW turn_id and no "turn_attribution" (every turn a
# user or an agent starts has one in 0.177), then compacted, then
# task_complete, and no prompt hook - so a /compact within CX_CONT_GAP..30 s
# of a Stop read as the blocked Stop's turn going on and revived the tab.
# A blocked Stop's turn is the SAME turn the Stop ended (@agent_turn_end's
# id). So an open turn counts only when it is that turn, or a new turn with
# an attribution (an agent-started turn no prompt hook announced); an
# unattributed new turn is codex's own housekeeping. When either id is
# unknown (the start fell out of the tail, a turn end with no id) the old
# rule stands.
CX_CONT_GAP=2
cx_cont() {
    local e iso te_id
    case "$cx_mark" in started|ask) ;; *) return 1 ;; esac
    [ -n "$cx_last" ] && [ "${since#* }" = "$state" ] || return 1
    te_id="${W_TEND[$win]:-}"; te_id="${te_id#* }"; te_id="${te_id%% *}"
    if [ -n "$cx_tid" ] && [ -n "$te_id" ] && [ "$te_id" != - ] \
       && [ "$cx_tid" != "$te_id" ] && [ "$cx_attr" = 0 ]; then
        return 1
    fi
    e="${since%% *}"
    case "$e" in ''|*[!0-9]*) return 1 ;; esac
    TZ=UTC0 printf -v iso '%(%Y-%m-%dT%H:%M:%S)T' "$((e + CX_CONT_GAP))" 2>/dev/null || return 1
    [[ ! "$cx_last" < "$iso" ]]
}

# COPILOT ESC MID-TURN (docs: "GitHub Copilot CLI"). Copilot fires no hook on
# an abort (agentStop is for a natural stop only), but its session store
# persists the turn's end: <COPILOT_HOME>/session-state/<sid>/events.jsonl,
# one JSON event per line, `{"type":"<t>","data":{...},"id":..,"timestamp":
# "2026-08-31T21:11:23.371Z","parentId":..}`. Its schema
# (schemas/session-events.schema.json, CLI 1.0.108) marks `session.idle`,
# `assistant.idle` and `agent.interrupted` ephemeral (never written) but
# persists `abort` {reason: user_initiated | remote_command | user_abort |
# autopilot_credit_limit} - followed at once by `assistant.turn_end` - and
# `session.error` {errorType, errorCode, message, eligibleForAutoSwitch}
# after a turn died on an error (81 quota_exceeded ones on disk, each after
# the turn's turn_end). copilot_tail FILE, codex_tail's contract (cx_mark,
# cx_ts = that event's own UTC second, the line's LAST "timestamp"):
#   started  the last turn marker is a user.message, assistant.turn_start /
#            message, tool.execution_start or session.compaction_start (the
#            turn goes on), or a session.error with eligibleForAutoSwitch
#            true (copilot asks Mack whether to switch models: still his turn)
#   aborted  an `abort`
#   errored  any other session.error
# Never `assistant.turn_end`: it closes every model round, mid-turn too. The
# caller acts only on an aborted/errored mark AFTER the state's stamp
# (cx_after), so a new prompt racing its own user.message write can never be
# taken for the previous turn's end. Same bounded tail (64 KB) and awk as
# codex_tail; cached by codex_tail_cached.
copilot_tail() {
    local rp="$1" out
    cx_mark=""; cx_ts=""
    [ -n "$rp" ] && [ -f "$rp" ] || return 0
    out=$(tail -c "$CODEX_TAIL_BYTES" "$rp" 2>/dev/null | awk '
        function ts(  s, t) {
            s = $0; t = ""
            while (match(s, /"timestamp":"[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]/)) {
                t = substr(s, RSTART + 13, 19); s = substr(s, RSTART + RLENGTH)
            }
            return t
        }
        /^[{]"type":"(user\.message|assistant\.turn_start|assistant\.message|tool\.execution_start|session\.compaction_start)"/ {
            m = "started"; t = ""; next }
        /^[{]"type":"abort"/ { m = "aborted"; t = ts(); next }
        /^[{]"type":"session\.error"/ {
            if (index($0, "\"eligibleForAutoSwitch\":true")) { m = "started"; t = "" }
            else { m = "errored"; t = ts() }
        }
        END { printf "%s %s", m, t }
    ')
    cx_mark="${out%% *}"; cx_ts="${out#* }"
    return 0
}

# AGY'S STEP STORE (docs: "Antigravity CLI"). agy keeps each conversation's
# trajectory in <root>/conversations/<id>.db (SQLite, WAL), table `steps`
# (idx, step_type, status, ..., step_payload) with an INDEXED integer status,
# CortexStepStatus (agy 1.5.4's descriptor): 0 UNSPECIFIED, 1 PENDING,
# 2 RUNNING, 3 DONE, 4 INVALID, 5 CLEARED, 6 CANCELED, 7 ERROR, 8 GENERATING,
# 9 WAITING ("Step is WAITING for user approval", its own tool template),
# 11 QUEUED, 12 INTERRUPTED. Rows are updated IN PLACE as a step moves (a
# background command's step reads RUNNING in transcript.jsonl, which only
# APPENDS a step once, at its first settle, and DONE / CANCELED here), and a
# step that never settled - two view_file calls Esc'd while asking - is a
# CANCELED row with no transcript line at all. So transcript.jsonl can never
# show a wait; this table does. agy_status WIN DB: one sqlite3 query, only
# for an agy window that is running or yellow, re-run only when the db or its
# -wal moved since the tick it was vouched for (changed_since: a step parked
# on an approval writes nothing, so a wait costs no fork after its first
# look), into ag_st:
#   waiting  a step is WAITING; ag_txt its toolSummary ("Run uv sync", from
#            the step payload's JSON args; "" when it has none)
#   busy     no wait, but a step PENDING / RUNNING / GENERATING / QUEUED -
#            a background command is a RUNNING step until it ends, EXCEPT a
#            server, watcher or follower nobody waits on (agy_server, below)
#   idle     nothing in flight
#   ""       unknown (no db, a failed or locked read)
# Every answer is cached until the db moves, a failed read too (a db that
# will not open must not fork sqlite3 every second). -readonly needs the
# live -shm agy keeps beside a db it has open; a closed db (no agent) is
# never asked about.
#   BYTES, NOT TEXT. step_payload is protobuf around the JSON args: what
# follows a value is binary, invalid UTF-8 and newlines included. So the
# query cuts each value at its closing quote INSIDE SQLite and hands it back
# as hex, one "status|step_type|hex(summary)|hex(command)" line per step in
# flight; the decode and every match below run under LC_ALL=C (a UTF-8
# locale - tmux's - fails a bash regex on such bytes outright).
read -r -d '' AGY_Q <<'SQL' || true
with x as (
  select idx, step_type, status, step_payload as p,
         instr(step_payload, cast('"toolSummary":"' as blob)) as ti,
         instr(step_payload, cast('"CommandLine":"' as blob)) as ci
  from steps where status in (1, 2, 8, 9, 11)),
y as (
  select idx, step_type, status,
         case when ti > 0 then substr(p, ti + 15, 240) end as ts,
         case when ci > 0 then substr(p, ci + 15, 400) end as cl
  from x)
select status || '|' || step_type || '|'
       || coalesce(hex(substr(ts, 1, instr(ts, cast('"' as blob)) - 1)), '') || '|'
       || coalesce(hex(substr(cl, 1, instr(cl, cast('"' as blob)) - 1)), '')
from y order by idx;
SQL
# A RUNNING command step that is a server, a watcher or a follower is not
# work the turn waits on (`npm run dev` stays RUNNING for as long as it
# serves): agent-bg-pending's PTY_SERVER_PATTERNS, the common part, matched
# on the command's last `&&` / `;` segment with leading VAR=value words
# dropped (Go's JSON writes & as &). A miss errs toward busy, which the
# hold's one-hour backstop bounds (AGY_HOLD_MAX, in the loop).
AGY_SERVER_RE='^((npm|pnpm|yarn|bun) (run |run-script )?([^ ]*:)?(dev|start|serve|preview|watch)([^a-z]|$)|(npx |bunx )?(vite( (dev|serve|preview)|$| -)|next (dev|start)|wrangler (pages )?dev|astro (dev|preview)|ng serve|hugo server|jekyll serve|tsx watch|cargo watch|ollama serve|rails (s|server)|mix phx\.server|webpack serve|tsc( .*)? (-w|--watch)( |$))|python[0-9.]* -m http\.server|php -S |(uvicorn|gunicorn|hypercorn|daphne|live-server|http-server|browser-sync|watchexec|nodemon|webpack-dev-server|fswatch|entr)( |$)|tail -[fF]|(node|tsx|ts-node|bun|deno run) ([^ ]*/)?server\.[cm]?[jt]s( |$))'
agy_server() {
    local c="$1"
    c="${c//\\u0026/"&"}"; c="${c##*&&}"; c="${c##*;}"   # ("&" quoted: bash 5.2's patsub_replacement)
    c="${c#"${c%%[! ]*}"}"
    while [[ $c =~ ^[A-Za-z_][A-Za-z0-9_]*=[^\ ]*\ +(.*)$ ]]; do c="${BASH_REMATCH[1]}"; done
    [[ $c =~ $AGY_SERVER_RE ]]
}
# agy_hex HEX: into hx the bytes HEX spells (builtin printf %b).
agy_hex() {
    local h="$1" e="" i
    for ((i = 0; i < ${#h}; i += 2)); do e+="\\x${h:i:2}"; done
    printf -v hx '%b' "$e"
}
declare -A AG_PATH=() AG_TICK=() AG_ST=() AG_TXT=() AG_USED=() AG_HOLD=()
# A held agy Stop's backstop, s (AG_HOLD: window -> the tick_now first seen
# held; lost with a watcher restart, which only restarts the hour).
AGY_HOLD_MAX="${AGENT_TAB_AGY_HOLD_MAX:-3600}"
case "$AGY_HOLD_MAX" in ''|*[!0-9]*) AGY_HOLD_MAX=3600 ;; esac
agy_status() {
    local w="$1" db="$2" out line s ty th tc hx busy=0 wait=0 txt=""
    local LC_ALL=C
    ag_st=""; ag_txt=""
    case "$db" in "$HOME"/.gemini/*/conversations/*.db) ;; *) return 0 ;; esac
    case "$db" in */../*) return 0 ;; esac
    [ -f "$db" ] || return 0
    AG_USED[$w]=1
    if [ "${AG_PATH[$w]:-}" = "$db" ] && ! changed_since "${AG_TICK[$w]:-}" "$db" "$db-wal"; then
        ag_st="${AG_ST[$w]}"; ag_txt="${AG_TXT[$w]}"
        AG_TICK[$w]=$tick_no
        return 0
    fi
    if out=$(sqlite3 -readonly -batch -noheader -cmd '.timeout 200' "$db" "$AGY_Q" 2>/dev/null); then
        while IFS='|' read -r s ty th tc; do
            case "$s" in
                9) if [ "$wait" = 0 ]; then
                       agy_hex "$th"
                       txt="${hx//[^A-Za-z0-9 ._\/:@=+,()-]/}"
                   fi
                   wait=1 ;;
                2) if [ -n "$tc" ]; then
                       agy_hex "$tc"
                       agy_server "$hx" && continue
                   fi
                   busy=1 ;;
                1|8|11) busy=1 ;;
            esac
        done <<<"$out"
        if [ "$wait" = 1 ]; then ag_st=waiting; ag_txt="${txt:0:80}"
        elif [ "$busy" = 1 ]; then ag_st=busy
        else ag_st=idle; fi
    fi
    AG_PATH[$w]="$db"; AG_ST[$w]="$ag_st"; AG_TXT[$w]="$ag_txt"; AG_TICK[$w]=$tick_no
    return 0
}

# ------------------------------------------------------ rate-limited agents
#
# RATE-LIMITED AGENTS (agent-tab-indicator.sh and the doc, same heading). The
# indicator marks a Claude usage limit from its StopFailure; this daemon does
# two things for the feature:
#   1. CODEX. Codex has no failure hook: a usage limit ends the turn with a
#      rollout event_msg task_complete whose error.codex_error_info is
#      usage_limit_exceeded (codex_tail's "limit" mark). Spotted where the
#      CODEX TURN ENDS reconcile looks (a running/needs-input window, the
#      event after the state's stamp), and also on a done/idle window whose
#      stamp is under LIMIT_FRESH_STAMP s old and the event not older than it
#      (cx_recent: codex may still run its Stop hook for the failed turn,
#      which paints done in the same second; a settled window reads nothing),
#      it is marked exactly as the indicator marks Claude (codex_limit_mark):
#      type codex, the reset parsed from the message's "try again at 6:32 PM."
#      (today, or tomorrow once past) or "try again at Oct 22nd, 2026 2:55
#      AM." (local time), else the last token_count's rate_limits reset (the
#      exhausted window's, else the later), else 0. Then agent-pause.py
#      limit-add W in the background.
#   2. THE RESUME TRIGGER. agent-pause.py keeps the global @agent_limit_due
#      (the earliest moment a limited agent could resume; unset when none
#      can), which rides in the tick's one list-panes read for free. While it
#      is set, `agent-pause.py limit-tick` is spawned in the background, at
#      most once per LIMIT_TICK_EVERY s, when: due <= now; or cswap's
#      sequence.json is newer than our mark (an account switch can lift a
#      limit early; builtin -nt, the mark is rewritten when it fires); or the
#      tick gap says the machine just slept (> LIMIT_WAKE_GAP s between
#      ticks; remembered until it fires). limit-tick takes its own lock.
# AGENT_LIMIT_PAUSE_PY / AGENT_LIMIT_SEQ_FILE override the paths, and
# AGENT_LIMIT_WAKE_GAP the wake gap, AGENT_LIMIT_TICK_EVERY the rate limit
# (tests).
LIMIT_PY="${AGENT_LIMIT_PAUSE_PY:-$HOME/.config/tmux/scripts/agent-pause.py}"
LIMIT_SEQ="${AGENT_LIMIT_SEQ_FILE:-$HOME/.claude-swap-backup/sequence.json}"
LIMIT_SEQ_MARK="${TMPDIR:-/tmp}"
LIMIT_SEQ_MARK="${LIMIT_SEQ_MARK%/}/agent-limit-seq.${UID:-$(id -u)}.mark"
LIMIT_TICK_EVERY="${AGENT_LIMIT_TICK_EVERY:-20}"   # (override: tests)
case "$LIMIT_TICK_EVERY" in ''|*[!0-9]*) LIMIT_TICK_EVERY=20 ;; esac
LIMIT_FRESH_STAMP=30   # a done/idle codex stamp younger than this is looked at (cx_recent)
LIMIT_WAKE_GAP="${AGENT_LIMIT_WAKE_GAP:-30}"   # (override: tests)
case "$LIMIT_WAKE_GAP" in ''|*[!0-9]*) LIMIT_WAKE_GAP=30 ;; esac
lim_last_spawn=0     # epoch of the last limit-tick spawn
lim_prev_tick=0      # the previous tick's tick_now (wake detection)
lim_wake=0           # a wake gap seen and not yet acted on
lim_due=""           # this tick's @agent_limit_due (the global, read with the rows)

# THE SHARED CORES (LIMIT CORE: limit_text, codex_reset_epoch,
# codex_limit_parse; SLOT CORE: the agent-slot rules and lock) live in
# agent-core-lib.sh, ONE copy sourced by this script and the indicator.
CORE_LIB="${BASH_SOURCE[0]%/*}/agent-core-lib.sh"
[ -r "$CORE_LIB" ] || CORE_LIB="$HOME/.config/tmux/scripts/agent-core-lib.sh"
. "$CORE_LIB"

# cx_recent: the codex turn end codex_tail found (cx_ts) is no older than
# this window's state stamp less 5 s - for a done/idle window, whose stamp a
# Stop hook for the very same turn may have written in the same second. A
# missing or mismatched stamp is "don't know" (no mark), as in cx_after.
cx_recent() {
    local e iso
    [ -n "$cx_ts" ] && [ "${since#* }" = "$state" ] || return 1
    e="${since%% *}"
    case "$e" in ''|*[!0-9]*) return 1 ;; esac
    TZ=UTC0 printf -v iso '%(%Y-%m-%dT%H:%M:%S)T' "$((e - 5))" 2>/dev/null || return 1
    [[ ! "$cx_ts" < "$iso" ]]
}

# limit_end_cmd WIN: into lim_cmd the tmux commands (" ; ..."-joined, ids and
# fixed words only) a watcher-written turn end adds to its own write: unset
# @agent_limit / @agent_limit_lifted when the tick read a limit, and
# @agent_paused while it still holds the limit's own E - then W_PAUSED is
# cleared, so this turn end is not ruled `paused` (the indicator's
# limit_end, for the watcher's un-stick, bg release and codex turn ends).
limit_end_cmd() {
    local w="$1" e=""
    lim_cmd=""
    [ -n "${W_LIMIT[$w]:-}" ] || return 0
    lim_cmd=" ; set-option -uw -t $w @agent_limit ; set-option -uw -t $w @agent_limit_lifted"
    read -r _ _ e _ <<<"${W_LIMIT[$w]}" || true
    if [ -n "${W_PAUSED[$w]:-}" ] && [[ $e =~ ^[0-9]{1,12}$ ]] && [ "${W_PAUSED[$w]}" = "$e" ]; then
        lim_cmd+=" ; set-option -uw -t $w @agent_paused ; set-option -uw -t $w @agent_pause_voided"
        W_PAUSED[$w]=""
    fi
    return 0
}

# limit_spawn ARGS...: agent-pause.py ARGS, detached (double fork: never in
# this daemon's job table), fire-and-forget; a missing script is no error.
limit_spawn() {
    [ -x "$LIMIT_PY" ] || return 0
    ( "$LIMIT_PY" "$@" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
    return 0
}

# codex_limit_mark WIN WAS ROLLOUT: mark a codex window rate-limited (the
# indicator's limit_mark, same list and order) from its rollout's last
# task_complete and token_count, over the state WAS the tick decided from
# (CONDITIONAL WRITES). Sets the caller's state etc. through cas_write.
# Returns 1 when nothing was written, 2 when the rollout did not parse as a
# usage limit after all (the caller then ends the turn as a plain complete).
codex_limit_mark() {
    local win="$1" was="${2//[^a-z-]/}" rp="$3" r tid e c o
    codex_limit_parse "$rp" "$tick_now"
    [ "$CL_HIT" = 1 ] || return 2
    r="$CL_R"; tid="$CL_TID"
    limit_text "$r" codex "$tick_now"
    e="$tick_now"
    c=""
    for o in @agent_pending @agent_held_detail @agent_quiet @agent_limit_lifted @agent_ask_from @agent_ask_bg \
             @agent_prompt_nonce @agent_prompt_input_hash @agent_prompt_open \
             @agent_pause_voided @agent_prior_state @agent_prior_since @agent_prior_detail_kind @agent_prior_detail; do
        c+="set-option -uw -t $win $o ; "
    done
    c+="set-option -w -t $win @agent_paused $e ; set-option -w -t $win @agent_limit '$r codex $e'"
    c+=" ; set-option -w -t $win @agent_detail_kind limit ; set-option -w -t $win @agent_detail '$LIM_TXT'"
    c+=" ; set-option -w -t $win @agent_turn_result '$tid limited $r'"
    c+=" ; set-option -w -t $win @agent_turn_end '$e $tid limited'"
    c+=" ; set-option -w -t $win @agent_since '$e paused' ; set-option -w -t $win @agent_state paused"
    cas_write "$win" "#{==:#{@agent_state},$was}" "$c" || return 1
    [ "$state" = paused ] || return 1
    limit_spawn limit-add "$win"
    codex_limit_hit "$win" "$r" "$tid" "$rp"   # agent-core-lib.sh: the account side
    return 0
}

# limit_trigger: the RESUME TRIGGER (item 2 above), once per tick after the
# window loop. Builtins only unless it fires.
limit_trigger() {
    local why=""
    [ "$lim_prev_tick" -gt 0 ] && [ $((tick_now - lim_prev_tick)) -gt "$LIMIT_WAKE_GAP" ] && lim_wake=1
    lim_prev_tick="$tick_now"
    [[ $lim_due =~ ^[0-9]{1,12}$ ]] || { lim_wake=0; return 0; }
    [ $((tick_now - lim_last_spawn)) -ge "$LIMIT_TICK_EVERY" ] || return 0
    if [ "$((10#$lim_due))" -le "$tick_now" ]; then
        why=due
    elif [ "$lim_wake" = 1 ]; then
        why=wake
    elif [ -e "$LIMIT_SEQ" ] && { [ ! -e "$LIMIT_SEQ_MARK" ] || [[ $LIMIT_SEQ -nt $LIMIT_SEQ_MARK ]]; }; then
        why=swap
    fi
    [ -n "$why" ] || return 0
    lim_last_spawn="$tick_now"
    lim_wake=0
    [ -e "$LIMIT_SEQ" ] && : > "$LIMIT_SEQ_MARK" 2>/dev/null
    limit_spawn limit-tick
    return 0
}

# Background-work detection — resolve_session_bases (the compaction-chain
# walk), notified_ids, session_has_running_subagent and
# session_has_running_workflow — lives in agent-session-lib.sh, SHARED with
# stash.sh so the tab bar's gear and the park/kill guard run the same rules
# and can never drift apart again (stash.sh once carried its own older
# copies; that drift is how a park killed two live reviewers on 2026-08-25).
# cua-notch's check-invariants pins those rules against the lib file. If the
# lib is missing, fail toward "no gear" — the tab loses its workflow glyph,
# an honest cosmetic loss; stash.sh's stub for the same functions fails the
# OPPOSITE way (toward "still running"), so a missing lib can never become
# a kill.
if ! . "$HOME/.config/tmux/scripts/agent-session-lib.sh" 2>/dev/null; then
    session_has_running_workflow() { return 1; }
    session_has_running_subagent() { return 1; }
    resolve_session_bases() { return 1; }   # subagent_running's gate
    # KIDS: no lib, no children (every child reads as a plain agent).
    declare -A KIDS_RUN=() KIDS_PAUSE=() K_EXIST=()
    KIDS_START_GRACE=60
    KIDS_CMD=()
    kids_reset() { :; }
    kids_row() { :; }
    kids_plan() { :; }
    kids_apply() { :; }
fi
# kids_apply's own STATE NOTICE is this loop's: posted once at the end of a
# tick that wrote anything (changed=1), after every write of it.
KIDS_NO_NOTICE=1

# Agent pids that have driven an app within CUA_LIVE seconds, space-delimited
# (" 123 456 "). Mirrors CuaNotch's own liveWindow so the tab and the notch
# light up and go dark together. Missing/garbage file → empty (never fatal).
ACTIVITY="$HOME/Library/Application Support/CuaNotch/activity.json"
# 60s, matching CuaNotch's liveWindow AND the shim's LOCK_TTL: a drive is in
# progress for as long as the shim holds its window lock, and an agent that
# thinks for 25s between two clicks is still driving. At 15 the tab glyph
# dropped out and came back on every model turn while the notch stayed lit —
# the two surfaces must light up and go dark together. Change both or neither.
CUA_LIVE=60
# The interpreter half: the live pid set straight from the file. Only ever
# called through refresh_cua_pids' gates below. Exit status is part of the
# answer: 0 = the set (possibly empty, " "), non-zero = NO answer (file
# unreadable/unparseable, or the interpreter itself failed - EAGAIN, jetsam
# under load), which the caller treats as empty for this tick only and never
# caches as "nobody" (see refresh_cua_pids).
live_cua_pids() {
    /usr/bin/python3 - "$ACTIVITY" "$CUA_LIVE" <<'PY' 2>/dev/null
import json, sys, time
try:
    with open(sys.argv[1]) as f:
        sessions = json.load(f).get("sessions", {}) or {}
except Exception:
    raise SystemExit(1)
now, live = time.time(), float(sys.argv[2])
pids = {int(d["agent_pid"]) for d in sessions.values()
        if isinstance(d, dict) and d.get("agent_pid")
        and now - float(d.get("ts") or 0) < live}
# Emit a SINGLE space when the set is empty, matching the early-return paths.
# " " + "" + " " gave two, and the consumer's `*" ${pid} "*` test matches that
# with an empty pid — so an unset pid would have read as "driving an app" if
# its [ -n "$pid" ] guard were ever dropped. Don't leave a guard load-bearing
# in a caller when the producer can just not lie.
print((" " + " ".join(str(p) for p in sorted(pids)) + " ") if pids else " ")
PY
}

# CHANGE STAMPS: "has this file changed since tick T?" without a fork.
# Bash cannot read an mtime without forking `stat` (~2-8 ms a call under
# this machine's load, and the session checks paid one per claude session
# per tick), but `[ a -nt b ]` compares two mtimes as a builtin. So every
# tick begins by writing an empty stamp file (builtin redirect), and "F
# changed since tick T began" is "F is NOT older than T's stamp". A ring of
# STAMP_RING files bounds the set; a stamp is valid for STAMP_RING - 1 ticks
# after its own, after which callers must recompute from scratch.
#
# Every doubt reads as CHANGED, i.e. as "do the full check, exactly as
# before": a missing stamp (unwritable TMPDIR, swept by a successor), an
# expired one, or a file whose mtime TIES the stamp (`! ref -nt f`, so any
# granularity - bash 5.1+ compares nanoseconds, older bash whole seconds -
# can only over-report). A file that does not exist is skipped: its parent
# directory's mtime is what records it appearing or disappearing.
#
# This assumes IN-PLACE writes (appends, truncate+write), which is how the
# transcripts the subagent gate watches are written. A file REPLACED by
# rename keeps its temp file's mtime, set at close - which can fall just
# before a stamp while the rename lands just after the look; activity.json
# is written exactly that way, so refresh_cua_pids adds a directory check.
STAMP_RING=10
tick_no=0
# changed_since T FILE...: true (0) if any existing FILE changed since tick
# T's stamp, or the stamp can't vouch for it.
changed_since() {
    local t="$1" ref f
    shift
    [ -n "$t" ] && [ $((tick_no - t)) -lt "$STAMP_RING" ] || return 0
    ref="$STAMPS.$((t % STAMP_RING))"
    [ -e "$ref" ] || return 0
    for f; do
        [ -e "$f" ] || continue
        [ "$ref" -nt "$f" ] || return 0
    done
    return 1
}

# Computer-use pids for this tick, into cua_pids (" 123 456 ", or a single
# space when none). Called once per tick, no comsub (a $(...) is a fork).
#
# Two gates before the interpreter (~22 ms at rest, far more under load):
#  1. The shim rewrites activity.json on every driver call, so every session
#     ts is <= its mtime: a file untouched for CUA_LIVE seconds cannot hold a
#     live session. This used to `stat` the file every tick; now it is only
#     stat'ed when no stamp can vouch (first tick, after a gap) or when the
#     file or its directory moved (see RENAMES), and cua_seen is advanced to
#     the first tick that sees a change - never earlier than the real mtime,
#     so the gate can only stay open a tick longer than the stat version,
#     never close early.
#  2. A live set only SHRINKS while the file is untouched (entries age out),
#     so once python has CLEANLY answered "nobody" for the current contents
#     (exit 0, " "), the answer stays "nobody" until the file changes again -
#     which spares the python run every second of the CUA_LIVE tail after
#     each drive. A failed run is never cached: it is " " for this tick and
#     python is asked again next tick, so a transient interpreter failure
#     costs one tick of glyph, not the rest of the 60 s window.
#
# RENAMES. Every writer of activity.json (cua-mcp-shim, cua_state_watch,
# arc-cdp-client) replaces it by rename, and the new file carries its temp
# file's mtime - set at close, which can land just before a tick's stamp
# while the rename lands just after that tick looked: the -nt test alone
# would then call the new file "unchanged" for good. A rename always bumps
# the DIRECTORY's mtime, so the file OR its directory moving gets one exact
# look: stat the file's inode and ns mtime and compare with the last ones
# seen (a rename is a new inode; an in-place write a new mtime). Not the
# directory alone as the change signal: CuaNotch renames agents.json and
# friends into it every 1-6 s (measured 2026-10-07, activity.json idle for
# 40 s meanwhile), which would hold the gate open and run python every
# tick. The stat is a fork, but only on a tick where something there moved,
# and python still runs only when activity.json itself is new.
cua_seen=0       # epoch at/after activity.json's last change
cua_tick=""      # tick that last looked at it
cua_none=0       # 1 = python cleanly said "nobody" and the file hasn't changed since
cua_id=""        # "<inode>.<ns mtime>" from the last exact look ("" = unknown)
refresh_cua_pids() {
    cua_pids=" "
    [ -f "$ACTIVITY" ] || return 0
    local st_out amt id
    if [ -n "$cua_tick" ] && [ $((tick_no - cua_tick)) -lt "$STAMP_RING" ] \
       && [ -e "$STAMPS.$((cua_tick % STAMP_RING))" ]; then
        if changed_since "$cua_tick" "$ACTIVITY" "${ACTIVITY%/*}"; then
            st_out=$(stat -f '%m %i.%Fm' "$ACTIVITY" 2>/dev/null)
            id="${st_out#* }"
            if [ -z "$st_out" ] || [ "$id" != "$cua_id" ]; then
                cua_seen=$tick_now; cua_none=0; cua_id="$id"
            fi
        fi
    else
        st_out=$(stat -f '%m %i.%Fm' "$ACTIVITY" 2>/dev/null)
        amt="${st_out%% *}"
        case "$amt" in ''|*[!0-9]*) amt=0 ;; esac   # digits only before $(( ))
        cua_seen=$amt; cua_none=0; cua_id="${st_out#* }"
    fi
    cua_tick=$tick_no
    [ $((tick_now - cua_seen)) -lt "$CUA_LIVE" ] || return 0
    [ "$cua_none" = 1 ] && return 0
    if ! cua_pids=$(live_cua_pids); then
        cua_pids=" "                       # no answer: empty now, ask again next tick
    elif [ "$cua_pids" = " " ]; then
        cua_none=1                         # a clean "nobody": holds until the file changes
    fi
    [ -n "$cua_pids" ] || cua_pids=" "
    return 0
}

# session_has_running_subagent, skipped when nothing it reads has changed.
# Its verdict is a function of the session's parent transcript, its
# subagents/ dir and every agent-*.jsonl and agent-*.meta.json in it (mtime,
# size, contents; a meta replaced by rename moves the dir) -
# plus the clock, which can only move a subagent OUT of the age window
# (running -> finished), never into it. So an unchanged input set keeps its
# verdict, and the STAMP_RING-tick expiry bounds how late an age-out is seen
# (seconds, on a one-hour backstop). Keyed by pid AND the resolved session
# path, so /clear or /resume (a new sessionId behind the same pid) is a
# fresh look. The rules themselves stay in agent-session-lib.sh; this only
# decides whether to ask. One stat fork per session per tick (~6 ms each
# here at load 200, 23 ms for a 312-transcript session) becomes a builtin
# -nt walk (~2.5 ms for those 312) while nothing moves.
declare -A SUB_KEY=() SUB_TICK=() SUB_V=()
subagent_running() {
    local pid="$1" key b v
    local -a watch=()
    resolve_session_bases "$pid" || return 1
    key="$SESSION_PROJ/${SESSION_BASES[*]}"
    if [ -n "${SUB_TICK[$pid]:-}" ] && [ "${SUB_KEY[$pid]:-}" = "$key" ]; then
        for b in "${SESSION_BASES[@]}"; do
            watch+=("$SESSION_PROJ/$b.jsonl" "$SESSION_PROJ/$b/subagents" \
                    "$SESSION_PROJ/$b/subagents"/agent-*.jsonl \
                    "$SESSION_PROJ/$b/subagents"/agent-*.meta.json)
        done
        if ! changed_since "${SUB_TICK[$pid]}" "${watch[@]}"; then
            return "${SUB_V[$pid]}"
        fi
    fi
    session_has_running_subagent "$pid"
    v=$?
    SUB_KEY[$pid]="$key"; SUB_TICK[$pid]=$tick_no; SUB_V[$pid]=$v
    return "$v"
}

# BACKGROUND TASKS HOLD A TAB RUNNING (Mack, 2026-10-14: "an agent ending
# generation ... but still waiting on something, e.g. a background test/build
# run ... treated the same as ... still having subagents"). A turn that ends
# with a background task it launched still out (a pty/run moved to the
# background, a Bash run_in_background) has not finished. The Stop hook
# already asks agent-bg-pending and leaves such a tab running, but Claude's
# own status then reads "shell" (a pending SUBAGENT keeps it "busy", which is
# why those always held), and the un-stick below idled the tab 3 s later.
# So a running claude window whose status reads idle/shell asks the same
# program - one algorithm for both surfaces, CuaNotch's - and a yes holds the
# tab running and lights the gear, as a subagent does. Only on that path, and
# cached: asked again when the parent transcript moves (the task's
# notification lands there) or once STAMP_RING ticks pass (its age backstop).
# A tab he paused (WIN's flag) is asked about without its open wakes: they are
# held until it goes on, so it has stopped.
BG_PENDING="$HOME/.local/bin/agent-bg-pending"
declare -A BG_KEY=() BG_TICK=() BG_V=()
bg_task_pending() {
    local pid="$1" tp raw cwd="" v key paused="${W_PAUSED[$2]:+1}"
    [ -x "$BG_PENDING" ] || return 1
    resolve_session_bases "$pid" || return 1
    tp="$SESSION_PROJ/${SESSION_BASES[0]}.jsonl"
    key="$paused $tp"
    if [ -n "${BG_TICK[$pid]:-}" ] && [ "${BG_KEY[$pid]:-}" = "$key" ] \
       && ! changed_since "${BG_TICK[$pid]}" "$tp"; then
        return "${BG_V[$pid]}"
    fi
    raw="$(<"$HOME/.claude/sessions/$pid.json")"
    [[ $raw =~ \"cwd\":\"([^\"]+)\" ]] && cwd="${BASH_REMATCH[1]}"
    AGENT_BG_PAUSED="$paused" "$BG_PENDING" "$tp" "${SESSION_BASES[0]}" "$cwd" >/dev/null 2>&1
    v=$?
    [ "$v" = 0 ] || v=1
    BG_KEY[$pid]="$key"; BG_TICK[$pid]=$tick_no; BG_V[$pid]=$v
    return "$v"
}

# CODEX BACKGROUND WORK HOLDS A TAB TOO (2026-12-14, codex 0.177.4). A codex
# turn can end with a background terminal still running (an exec_command
# that outlived its yield: the TUI's "1 background terminal running") or a
# spawned subagent still working - its own work, still out, exactly what
# holds a Claude tab. agent-core-lib.sh's codex_bg_scan reads both from the
# thread's rollout (the indicator's Stop asks the same function, so the
# hook and the tick agree): either one lights the gear in any state and
# holds a running tab (bg_held). Cached per window like codex_tail_cached:
# scanned again only when the rollout moved (a terminal's exit and a
# child's end are both written to it at once), at most every CB_EVERY ticks
# while it keeps moving (a live turn writes constantly).
# A child that ends without its parent's closing line changes only ITS OWN
# rollout (codex_kid_done reads it), so a hold with children out is also
# re-asked every CB_RECHECK ticks, moved or not. And no hold outlives
# CODEX_BG_HOLD_MAX s (as AGY_HOLD_MAX, an hour), counted from the held
# Stop's own turn end (@agent_turn_end's epoch; the first tick that saw the
# hold when that is unreadable): a dev server left in a background
# terminal, or a child whose rollout never closes, must not keep a tab
# `running` all day. CB_IDS: the live children's thread ids, for the
# routed-subagent gate (A ROUTED SUBAGENT'S GATE).
CB_EVERY=2
CB_RECHECK="${AGENT_TAB_CODEX_BG_RECHECK:-15}"
case "$CB_RECHECK" in ''|*[!0-9]*|0) CB_RECHECK=15 ;; esac
# kidgate_live WIN ROLLOUT CHILD: is CHILD (a routed subagent's thread, the
# asker of WIN's gate) still out? codex_bg_scan's answer, kept per window
# for CB_RECHECK ticks (KG_TICK/KG_IDS; dropped with the window's entries).
declare -A KG_TICK=() KG_IDS=() KG_USED=()
kidgate_live() {
    local w="$1" rp="$2" kid="$3"
    if [ -z "${KG_TICK[$w]:-}" ] || [ $((tick_no - KG_TICK[$w])) -ge "$CB_RECHECK" ]; then
        codex_bg_scan "$rp"
        KG_TICK[$w]=$tick_no; KG_IDS[$w]="$CB_KID_IDS"
    fi
    KG_USED[$w]=1
    [[ " ${KG_IDS[$w]} " == *" $kid "* ]]
}
# codex_turn_kids WIN ROLLOUT: does the LIVE turn have a subagent out? The
# gear only, as a Claude's background subagent lights it mid-turn. One scan
# per CB_RECHECK ticks while the rollout moves or a child is out (its end may
# be in its own rollout only), or on a new rollout (/new). Its own cache, never the gate's: a "none" from before the
# child was spawned would let kidgate_live drop that child's prompt.
declare -A TK_TICK=() TK_PATH=() TK_N=() TK_USED=()
codex_turn_kids() {
    local w="$1" rp="$2"
    TK_USED[$w]=1
    if [ "${TK_PATH[$w]:-}" != "$rp" ] \
       || { [ $((tick_no - ${TK_TICK[$w]:-0})) -ge "$CB_RECHECK" ] \
            && { [ "${TK_N[$w]:-0}" -gt 0 ] || changed_since "${TK_TICK[$w]}" "$rp"; }; }; then
        codex_bg_scan "$rp"
        TK_PATH[$w]="$rp"; TK_TICK[$w]=$tick_no; TK_N[$w]="$CB_KIDS"
    fi
    [ "${TK_N[$w]:-0}" -gt 0 ]
}
CODEX_BG_HOLD_MAX="${AGENT_TAB_CODEX_BG_HOLD_MAX:-3600}"
case "$CODEX_BG_HOLD_MAX" in ''|*[!0-9]*) CODEX_BG_HOLD_MAX=3600 ;; esac
declare -A CB_PATH=() CB_TICK=() CB_V=() CB_USED=() CB_IDS=() CB_KIDN=() CB_HOLD=()
codex_bg_cached() {
    local w="$1" rp="$2" since
    CB_USED[$w]=1
    since="${W_TEND[$w]:-}"; since="${since%% *}"
    case "$since" in ''|*[!0-9]*) since="${CB_HOLD[$w]:-$tick_now}" ;; esac
    CB_HOLD[$w]="$since"
    if [ $((tick_now - since)) -ge "$CODEX_BG_HOLD_MAX" ]; then
        CB_V[$w]=1; CB_IDS[$w]=""
        return 1
    fi
    if [ "${CB_PATH[$w]:-}" = "$rp" ] && [ -n "${CB_TICK[$w]:-}" ] \
       && { [ $((tick_no - CB_TICK[$w])) -lt "$CB_EVERY" ] \
            || { ! changed_since "${CB_TICK[$w]}" "$rp" \
                 && { [ "${CB_KIDN[$w]:-0}" = 0 ] || [ $((tick_no - CB_TICK[$w])) -lt "$CB_RECHECK" ]; }; }; }; then
        return "${CB_V[$w]}"
    fi
    codex_bg_scan "$rp"
    CB_PATH[$w]="$rp"; CB_TICK[$w]=$tick_no; CB_IDS[$w]="$CB_KID_IDS"; CB_KIDN[$w]="$CB_KIDS"
    if [ "$((CB_TERM + CB_KIDS))" -gt 0 ]; then CB_V[$w]=0; else CB_V[$w]=1; fi
    return "${CB_V[$w]}"
}

# GROK SUBAGENTS HOLD A TAB TOO (2026-11-09: tab I's Stop listed two running
# subagents in backgroundTasks, the indicator held it `running`, and 3 ticks
# later the un-stick read turn_ended in events.jsonl and idled it while both
# were still thinking - bg_held was never computed for grok). The same
# program answers for a grok session: `agent-bg-pending --grok-session <sid>
# [cwd]`, exit 0 (stdout the count) while a child subagent of that session is
# still out, 1 for none or unknown. A yes holds a running tab (bg_held) and
# lights the gear, as a Claude background subagent does. The sid is the one
# grok_status reads (grok_ev); cwd is the session folder's own name, decoded.
# Asked only for a session that has a subagents/ dir (none: no child was ever
# spawned, no fork), and cached per pid like bg_task_pending: asked again
# when its subagents/ dir, a child's dir or a child's meta.json moves (a
# child writes output.json as it completes and its meta's status changes),
# or once STAMP_RING ticks pass - a child that ends only in its own
# events.jsonl (a sibling session dir, not watched), the program's age
# backstop, and an answer a failed run got wrong are all seen within those
# ticks. NOT the parent's own events.jsonl: the verdict does not read it,
# and a mid-turn parent appends to it every tick, which forked this python
# (~30-175 ms) every second.
declare -A GB_KEY=() GB_TICK=() GB_V=()
grok_bg_pending() {
    local pid="$1" sid ev dir enc cwd v
    local -a watch
    [ -x "$BG_PENDING" ] || return 1
    grok_ev "$pid" || return 1
    dir="${ev%/events.jsonl}"
    [ -d "$dir/subagents" ] || return 1
    watch=("$dir/subagents" "$dir/subagents"/*/ "$dir/subagents"/*/meta.json)
    if [ -n "${GB_TICK[$pid]:-}" ] && [ "${GB_KEY[$pid]:-}" = "$dir" ] \
       && ! changed_since "${GB_TICK[$pid]}" "${watch[@]}"; then
        return "${GB_V[$pid]}"
    fi
    # The folder is the cwd percent-encoded ("%2FUsers%2Fx"): backslashes
    # doubled first, so %b can only expand the \xHH this makes.
    enc="${dir%/*}"; enc="${enc##*/}"
    enc="${enc//\\/\\\\}"
    printf -v cwd '%b' "${enc//%/\\x}"
    "$BG_PENDING" --grok-session "$sid" "$cwd" >/dev/null 2>&1
    v=$?
    [ "$v" = 0 ] || v=1
    GB_KEY[$pid]="$dir"; GB_TICK[$pid]=$tick_no; GB_V[$pid]=$v
    return "$v"
}

# STALE-SAVE CHIP. tmux-continuum once stopped autosaving for ~38 h without a
# sound (a stray `tmux -L` test server tripped its another-server check; see
# continuum-ensure.sh). So: when the newest snapshot - the mtime of the
# `last` target under @resurrect-dir, which resurrect-save.sh refreshes even
# on an unchanged save - is older than @resurrect-stale-minutes (default 60,
# four continuum intervals; 0 = off), the global @resurrect_stale holds its
# age ("75m", "3h", "2d") and stash-statusline.sh renders a red chip from it.
# Unset otherwise. resurrect-save.sh clears it the moment a save lands; this
# re-evaluates at most every STALE_EVERY seconds. It is DEFAULT-SERVER-ONLY by
# construction: a watcher on any other server exits at the top.
#
# Fork-free while healthy. The options are read ONCE (the first look, a full
# period after startup so tmux.conf has finished loading; `prefix r` respawns
# this daemon, so a changed option is picked up). After that, stale_lb is a
# LOWER bound on last's mtime: each look first asks the builtin `[ last -nt
# STAMP ]` against a stamp written at the previous look (epoch stale_x), and a
# yes moves the bound up to stale_x - a save every 15 min keeps the bound
# within one period of the truth with no fork at all. Only when the bound
# alone would say "stale" is there an exact `stat` (one fork a minute, and
# only while actually stale or on the first look). The stamp is written BEFORE
# that stat, so a save racing the two is seen by one or the other; every doubt
# (missing stamp, a tie) falls through to the stat, never to a false chip.
STALE_EVERY="${AGENT_TAB_WATCHER_STALE_EVERY:-60}"
STALE_STAMP="$STAMPS.save"     # under $STAMPS.*: cleanup() and the startup sweep take it
stale_due=""     # epoch of the next look ("" = not scheduled yet)
stale_opts=0     # 1 = options read
stale_dir=""     # resolved @resurrect-dir
stale_secs=3600  # threshold, seconds (0 = off)
stale_lb=0       # lower bound on last's mtime, epoch (0 = unknown)
stale_x=""       # epoch the stamp was written at ("" = no stamp)
stale_val="?"    # what @resurrect_stale holds as far as we know ("?" = unknown)
check_stale_save() {
    [ -n "$stale_due" ] || stale_due=$((tick_now + STALE_EVERY))
    # BACKWARD CLOCK JUMPS (NTP step, a manual set). A due time more than one
    # period ahead can only come from the old clock, and waiting for the new
    # one to catch up would mute the chip for the size of the jump - so look
    # now. Likewise a bound or stamp from the future: with stale_lb ahead of
    # the clock every age reads negative ("fresh") until the clock passes it,
    # and a save stamped by the new clock is never -nt a future stamp. Both
    # are dropped, so this look takes the exact stat and re-learns from it.
    # (Not exercised by the tests: tick_now is the builtin %(%s)T clock, which
    # the fake harness cannot move. A forward jump needs nothing: ages only
    # grow, and every "stale" verdict is confirmed by a stat first.)
    [ "$tick_now" -ge "$stale_due" ] || [ $((stale_due - tick_now)) -gt "$STALE_EVERY" ] || return 0
    stale_due=$((tick_now + STALE_EVERY))
    if [ "$stale_lb" -gt "$tick_now" ] || { [ -n "$stale_x" ] && [ "$stale_x" -gt "$tick_now" ]; }; then
        stale_lb=0; stale_x=""
    fi
    local opts mins last label="" mt age
    if [ "$stale_opts" = 0 ]; then
        opts=$(tmux display-message -p "#{@resurrect-dir}${US}#{@resurrect-stale-minutes}" 2>/dev/null) || return 0
        IFS="$US" read -r stale_dir mins <<<"$opts"
        stale_dir="${stale_dir:-$HOME/.tmux/resurrect}"
        stale_dir="${stale_dir//\$HOME/$HOME}"
        stale_dir="${stale_dir/#\~/$HOME}"
        case "$mins" in ''|*[!0-9]*) mins=60 ;; esac
        stale_secs=$((10#$mins * 60))
        stale_opts=1
    fi
    last="$stale_dir/last"
    # Off, or nothing to measure (never saved, or `last` dangles): no chip.
    if [ "$stale_secs" -gt 0 ] && [ -e "$last" ]; then
        if [ -n "$stale_x" ] && [ -e "$STALE_STAMP" ] && [ "$last" -nt "$STALE_STAMP" ]; then
            [ "$stale_x" -gt "$stale_lb" ] && stale_lb=$stale_x
            : > "$STALE_STAMP" 2>/dev/null && stale_x=$tick_now || stale_x=""
        fi
        age=$((tick_now - stale_lb))
        if [ "$age" -ge "$stale_secs" ]; then
            : > "$STALE_STAMP" 2>/dev/null && stale_x=$tick_now || stale_x=""
            mt=$(stat -L -f %m "$last" 2>/dev/null)
            case "$mt" in
                ''|*[!0-9]*) age=0 ;;                 # vanished mid-look: no verdict
                *) stale_lb=$mt; age=$((tick_now - mt)) ;;
            esac
        fi
        if [ "$age" -ge "$stale_secs" ]; then
            if [ "$age" -lt 7200 ]; then label="$((age / 60))m"
            elif [ "$age" -lt 172800 ]; then label="$((age / 3600))h"
            else label="$((age / 86400))d"; fi
        fi
    fi
    [ "$label" = "$stale_val" ] && return 0
    if [ -n "$label" ]; then
        tmux set-option -g @resurrect_stale "$label" 2>/dev/null || return 0
    else
        tmux set-option -gu @resurrect_stale 2>/dev/null || return 0
    fi
    stale_val="$label"
    changed=1
}

# A failed tmux command is NOT proof the server died — it can also be a
# transient hiccup (server mid-reload, EINTR, fd pressure). Exiting on the
# first one is how the daemon silently disappears after days of uptime, taking
# the blink, the workflow gear and the state GC with it and leaving no trace.
# Tolerate a short streak, and only quit once the server is confirmed gone.
FAIL_LIMIT=5
fail_streak=0
server_gone() { ! tmux list-sessions >/dev/null 2>&1; }

# Consecutive-idle counters for the stuck-`running` reconcile (and the codex
# turn-end reconcile beside it), carried across ticks as " @win=N @win=N "
# (see the hysteresis note in the loop).
idle_streak=" "
ag_streak=" "   # agy approval waits: "win=raise|clear=n", the same way (AGY APPROVAL WAITS)

# Is a window with this #{window_active_clients} ($1) in front of the user:
# active for a client AND WezTerm frontmost? The seen-it discharge's test, and
# the indicator's viewing_now. The frontmost lookup forks twice, so it runs at
# most once a tick (wez_front, reset per tick) and only when a watched window
# asks.
viewed_now() {
    case "$1" in ''|0|*[!0-9]*) return 1 ;; esac
    if [ -z "$wez_front" ]; then
        wez_front=no
        [ "$(lsappinfo info -only bundleid "$(lsappinfo front 2>/dev/null)" 2>/dev/null)" = \
          '"CFBundleIdentifier"="com.github.wez.wezterm"' ] && wez_front=yes
    fi
    [ "$wez_front" = yes ]
}

# CONDITIONAL WRITES (2026-10-22). Every state this loop writes is decided
# from the tick's ONE READ, and that read can be seconds old when the write
# lands: refresh_cua_pids, the windows before this one, this window's own
# viewed_now forks. A hook that moved the window in between was overwritten
# with no trace - Mack Cmd-Tabs back to a `done` tab as a prompt (typed, a
# message_agent, a task wake-up) sets `running`, and the seen-it discharge
# wrote idle over it with no @agent_pending, which the heartbeat never
# re-arms: the whole turn read idle, no pulse, its slot released. So each
# write is guarded IN tmux by the value it was decided from (if-shell -F runs
# no shell), and the same call reads the window back. The paused turn end is
# guarded on its state like the rest; its resume-flag re-check is a second
# if-shell INSIDE that guarded list, not a guard of its own.
# cas_write WIN COND CMDS: CMDS (a tmux command string, parsed by tmux: window
# ids, epochs and fixed words only - never user text, which goes through
# set-option -F copies) runs only while the format COND is true. Sets state,
# pending, since and W_PRIOR[WIN] to what the window holds AFTER the call,
# whichever writer won. Returns 1 only when tmux failed (nothing is known).
# fail_claim WIN TID: a codex turn's FAILURE is written once, by whichever of
# the watcher and the indicator's Stop gets there first (review 2026-12-15:
# both could read no failure and both page). Into fc_cond the if-shell -F
# condition "the turn is unclaimed" (@agent_fail_turn != TID) and fc_cmd the
# claim itself, for the same cas_write: tmux runs one command at a time, so
# the claim and the check are one step. The indicator claims the same way
# (its cx_failed). An unsafe or unknown TID claims nothing (fc_cond 1).
fail_claim() {
    fc_cond=1; fc_cmd=""
    [[ $2 =~ ^[A-Za-z0-9_.-]{1,128}$ ]] && [ "$2" != - ] || return 0
    fc_cond="#{!=:#{@agent_fail_turn},$2}"
    fc_cmd=" ; set-option -w -t $1 @agent_fail_turn $2 ; set-option -w -t $1 @agent_fail_by w"
}
cas_write() {
    local out p
    out=$(tmux if-shell -F -t "$1" "$2" "$3" \; \
          display-message -p -t "$1" "x${US}#{@agent_state}${US}#{@agent_pending}${US}#{@agent_since}${US}#{@agent_prior_state}" 2>/dev/null) || return 1
    case "$out" in "x$US"*) ;; *) return 1 ;; esac
    IFS="$US" read -r _ state pending since p <<<"$out" || true
    W_PRIOR[$1]="$p"
    return 0
}

# Consecutive agent-LESS ticks per window, same " @win=N " shape, for the GC
# below. A window is only garbage-collected after GC_TICKS ticks in a row
# without an agent pane. One tick is not enough: tmux-thumbs (prefix+Space)
# `swap-pane`s the active pane into a throwaway "[thumbs]" window for the
# seconds the picker is up, and a single-tick GC read that as "agent gone",
# wiped @agent_summary/@agent_state, and the tab label stayed blank until the
# next hook refreshed it. A real exit is still collected, just GC_TICKS later.
GC_TICKS=5
gc_streak=" "

# BIRTH GRACE. A claude tab is marked an agent the instant it is created
# (agent-birth.conf: @agent_state idle + @agent_born "<epoch>", in the
# new-window's own command list), seconds before claude itself is running in
# it - zsh has to start first. Without this the GC above would collect that
# window as an agent that died, and the tab would flicker shell -> agent. So a
# window holding a FRESH birth mark (an epoch less than BIRTH_GRACE seconds
# from now) and no agent pane yet is left alone: no GC streak at all. The first
# tick that sees its agent drops the mark (from then on it is an ordinary
# agent window), and a mark past the grace - claude never started, or exited
# before any tick saw it - is just another leftover: the GC streak starts and
# collects it with everything else, mark included. So a birth that never
# becomes an agent is a shell again after BIRTH_GRACE + GC_TICKS seconds.
BIRTH_GRACE=30
#
# AGENT SLEEP (agent-sleep.sh; docs/agent-tab-indicator.md). A window with
# @agent_asleep ("<epoch> <kind> <sid>") had its agent terminated on purpose:
# the pane runs the sleep viewer, and the tab must keep reading as the same
# idle agent (state, kind, since, title, detail, links, slot) until the wake's
# SessionStart unsets the marker. It is held like a fresh birth, for as long
# as the marker is set: no GC streak, no @agent_* unset, no NOT STARTED check.
# A stale marker (a wake that failed) is agent-sleep.sh sweep's to clear.
#
# THE WAKE, for every harness (asleep_woke). Not every woken harness fires a
# SessionStart: agy's is documented for a NEW conversation only (its
# `--conversation <id>` resume fires none), and a codex whose hooks were never
# approved fires nothing at all. So the watcher also ends the sleep: an agent
# process in a marked window that STARTED AFTER the marker's epoch is the
# woken one (sleep sets the marker before its SIGTERM, so the process being
# put to sleep always started before it, whatever its harness, and an agent
# the watcher sees there during the kill is that one: left alone). Then, in
# one conditional write, the marker goes and @agent_since is restamped
# "<now> idle" (the state stayed idle through the sleep, so nothing else would
# restamp it), the indicator's SessionStart rule. The restamp only while the
# state still reads idle; a turn already under way keeps its own stamp. One
# `ps -o etime=` per (window, pid) while a marker and an agent are both there
# (the kill's few seconds, the wake's first tick), remembered in SL_LOOKED;
# an answer ps cannot give is "can't tell": the marker stays (the engine's
# sweep and `wake --wait` unset it when they see the agent).
declare -A SL_LOOKED=()   # win -> "pid marker" already judged NOT the woken agent
# asleep_woke WIN PID MARKER STATE
asleep_woke() {
    local w="$1" p="$2" mk="$3" st="$4" e et d=0 h=0 m=0 s=0 secs cond
    [ "${SL_LOOKED[$w]:-}" != "$p $mk" ] || return 0
    e="${mk%% *}"
    [[ $e =~ ^[0-9]{1,12}$ ]] || { SL_LOOKED[$w]="$p $mk"; return 0; }
    et=$(ps -o etime= -p "$p" 2>/dev/null) || et=""
    et="${et//[[:space:]]/}"
    # [[dd-]hh:]mm:ss
    if [[ $et =~ ^(([0-9]+)-)?(([0-9]+):)?([0-9]+):([0-9]+)$ ]]; then
        d="${BASH_REMATCH[2]:-0}" h="${BASH_REMATCH[4]:-0}" m="${BASH_REMATCH[5]}" s="${BASH_REMATCH[6]}"
        secs=$(( 10#$d * 86400 + 10#$h * 3600 + 10#$m * 60 + 10#$s ))
    else
        SL_LOOKED[$w]="$p $mk"   # can't tell: never guessed
        return 0
    fi
    if [ $((tick_now - secs)) -le $((10#$e)) ]; then
        SL_LOOKED[$w]="$p $mk"   # started before the sleep: the agent being put to sleep
        return 0
    fi
    unset 'SL_LOOKED[$w]'
    # The marker as read, when it has the shape sleep writes (no format
    # characters); else any marker.
    if [[ $mk =~ ^[0-9]+\ [a-z]+\ [0-9A-Za-z_-]+$ ]]; then
        cond="#{==:#{@agent_asleep},$mk}"
    else
        cond="#{!=:#{@agent_asleep},}"
    fi
    # Two guarded writes (cas_write cannot say whether its condition held):
    # the restamp with the unset while the state reads idle, then the unset
    # alone, a no-op once the first has run. cas_write re-reads the loop's
    # state/pending/since after each.
    if [ "$st" = idle ]; then
        cas_write "$w" "#{&&:$cond,#{==:#{@agent_state},idle}}" \
            "set-option -w -t $w @agent_since '$tick_now idle' ; set-option -uw -t $w @agent_asleep" || true
    fi
    cas_write "$w" "$cond" "set-option -uw -t $w @agent_asleep" || true
    W_ASLEEP[$w]=""
    return 0
}
# birth_fresh EPOCH: digits only, within BIRTH_GRACE of tick_now either way (a
# mark from the future - a clock step - is not trusted beyond the grace).
birth_fresh() {
    [[ $1 =~ ^[0-9]{1,18}$ ]] || return 1
    local age=$((tick_now - 10#$1))
    [ "$age" -lt "$BIRTH_GRACE" ] && [ "$age" -gt "-$BIRTH_GRACE" ]
}

# Process discovery (see PROCESS DISCOVERY in the loop): the pgrep pattern
# (is_agent_comm's names, -x anchors it), the per-pid tty cache, and how
# often that cache is thrown away wholesale.
#
# ASSOCIATIVE ARRAYS for every per-tick lookup (bash 4+, which the lib's
# caches already require). These used to be space-joined strings probed
# with `case "$s" in *" ${key} "*`, a linear scan per probe; with ~165
# windows (most of them pty-MCP shells in `agents`) and four such probes
# per window that was quadratic, ~20 ms a tick at load 200.
AGENT_PAT='claude|codex|opencode|copilot|agy|grok(-(macos|linux|windows)-[a-z0-9_]+)?|[0-9]+\.[0-9]+\.[0-9]+'
declare -A PID_TTY=() PID_NEXT=() TTY_PID=()   # pid->tty|-, its rebuild, tty->lowest pid
# pid -> codex|claude|opencode|grok|copilot|agy, for agent pids only: written by the same single-pid ps
# that fills PID_TTY (no extra fork), dropped with it. A pid that leaves the
# pgrep set and comes back is ps'd again, so this is overwritten with it.
declare -A PID_KIND=()
pid_cache_age=0
PID_CACHE_TICKS=60
# Per-window fields of the tick's one tmux read (see the ONE READ note).
declare -A W_SEEN=() W_PID=() W_STATE=() W_WAC=() W_SINCE=() W_WF=() W_CUA=() W_ROLL=() W_SUM=() W_DET=()
declare -A W_DK=() W_DTXT=() W_SESS=() W_IDX=() W_NAME=()   # event-log fields
declare -A W_AK=()   # @agent_kind alone (W_DET is kind+detail kind, for the GC)
declare -A W_PEND=() # @agent_pending (agent slots: idle + pending is active)
declare -A W_BORN=() # @agent_born (BIRTH GRACE)
declare -A W_ASLEEP=() # @agent_asleep (AGENT SLEEP: held off the GC)
declare -A W_PRIOR=() # @agent_prior_state (AGENT-ORIGINATED TURNS)
declare -A W_QUIET=() # @agent_quiet: a quiet restore's one-shot log mark
declare -A W_KHOLD=() # @agent_kids_hold: the indicator held this Stop for busy children (KIDS)
declare -A W_KPAR=() W_KSINCE=() # @agent_parent / @agent_kid_since (KIDS: a never-started child's GC)
declare -A W_KCHILD=() # @agent_child: a live child finishes SEEN on every path (KIDS)
# EXTERNAL SUBAGENTS: @agent_spawn_id / @agent_spawn_mode (an agent-spawn
# child: ready + the parent's wake), @agent_turn_end / @agent_turn_start
# (whether a turn end here still has to be recorded: turn_end_cmd).
declare -A W_SPAWN=() W_SPMODE=() W_TEND=() W_TSTART=()
declare -A W_BGOWN=() # @agent_bg_owner: a Stop held for its own background work (CODEX BACKGROUND WORK)
declare -A W_GATE=()    # @agent_prompt_open: the gates that may still be open (PROMPT CORE)
declare -A GATE_GONE=() # per window: " <nonce> ..." of the gates the last tick found with no dialog up
declare -A GATE_UP=()   # per window: the same, of those listed at the last `waiting`
declare -A HELD_GONE=() # per window: ticks in a row a held Stop's seen gate has been gone, or "p<stamp>": nothing held under that stamp (held_end)
GATE_SHOWN=10           # s after which a gate no `waiting` was seen for counts as shown
# A new watcher's first tick doubts every gate it finds (GATES AT START);
# AGENT_TAB_WATCHER_GATES_KNOWN=1 (tests) takes them as they are.
gates_doubt=1
[ -z "${AGENT_TAB_WATCHER_GATES_KNOWN:-}" ] || gates_doubt=0
declare -A W_ASKFROM=() # @agent_ask_from: who asked (main or a routed codex subagent thread)
declare -A W_KSTARTUP=() # @agent_kid_startup: NOT STARTED's mark (startup_check)
declare -A W_PAUSED=() # @agent_paused: agent-pause.py's flag (docs/agent-pause.md)
declare -A W_ASKBG=()  # @agent_ask_bg: the indicator's ASKS WHILE WORK IS OUT raise
declare -A W_ASKSEEN=() W_ASKID=() # @agent_ask_seen / @agent_ask_id: agent-ask's ask is only marked by a look, once (see the discharge)
declare -A W_LIMIT=()  # @agent_limit: RATE-LIMITED AGENTS
declare -A W_REC=()    # @agent_record: copilot's events.jsonl / agy's conversation db (COPILOT AND AGY)
wins=()

# AGENT-ORIGINATED TURNS (agent-tab-indicator.sh, same heading; the doc's
# section of that name). A turn another agent started finishes QUIET: the
# window goes back to the attention state it had before that turn, saved by
# the indicator in @agent_prior_state/_since/_detail_kind/_detail, which are
# set ONLY while such a turn's finish is pending. The indicator's Stop does
# the restore itself, except when this watcher is the one ending the turn:
#   - a Stop held `running` by background work (BACKGROUND TASKS HOLD A TAB
#     RUNNING), released here when the work drains;
#   - a stuck `running` (Esc, a missed Stop) un-stuck from the session file /
#     OpenCode status / rollout;
#   - the CODEX TURN ENDS reconcile (task_complete would paint done).
# Each of those writes prior_restore's state instead of idle/done when the
# window holds a prior. Seen-it rules apply to what comes back, as the Stop
# path's prior_restore applies them (one of two places - change both): a
# done/needs-input restored while viewed lands as idle, stamped seen; red is
# never discharged by being watched; the saved stamp comes back when it still
# describes the restored state.
ORIGIN_OPTS=(@agent_turn_origin @agent_turn_result @agent_prior_state @agent_prior_since
             @agent_prior_detail_kind @agent_prior_detail @agent_inbound @agent_inbound_seen
             @agent_for_user @agent_awaiting @agent_quiet @agent_bg_owner @agent_paused
             @agent_pause_voided @agent_turn_start @agent_limit @agent_limit_lifted
             @agent_kids_hold @agent_turn_end @agent_reply_at @agent_spawn_result @agent_settle @agent_self_tab)
# (@agent_turn_end / @agent_reply_at / @agent_spawn_result: EXTERNAL
# SUBAGENTS, the indicator's option table; per session like the rest.
# @agent_settle: THE SETTLE VERDICT, the indicator's, per turn.)
# (@agent_limit / @agent_limit_lifted: RATE-LIMITED AGENTS, dropped with the
# session wherever @agent_paused is; so is @agent_pause_voided, the void's
# orphan mark - agent-tab-indicator.sh's option table.)
# prior_restore WIN WAC: one read of the saved fields, one write. Sets
# r_state (the state written) and r_since; returns 1 when nothing was
# written: the write failed, or the prior is gone since the tick's read (the
# indicator's quiet Stop restored it in between - the window is already
# right, and writing idle over it would undo that).
# The write also sets @agent_quiet "<from>", the one-shot mark that makes
# the next tick's event-log line read "↩ replied to @from" (see log_event).
#   The write is a cas_write (CONDITIONAL WRITES): it lands only while the
# window still holds the tick's state STATE and a prior. The detail is
# user text, so it is copied tmux-side (set-option -F), never spliced into
# the command string; it goes before the unsets it reads from. Whatever
# the window holds after the call - written here, or by the hook that won -
# comes back in r_state/r_since (and the caller's state/pending/since).
prior_restore() {
    local win="$1" wac="$2" was="${3//[^a-z-]/}" out x ps psince pdk pdt origin ofrom seen=0 c
    out=$(tmux display-message -p -t "$win" "x${US}#{@agent_prior_state}${US}#{@agent_prior_since}${US}#{@agent_prior_detail_kind}${US}#{@agent_turn_origin}${US}#{@agent_prior_detail}" 2>/dev/null || true)
    ps=""; psince=""; pdk=""; pdt=""; origin=""
    case "$out" in "x$US"*) IFS="$US" read -r x ps psince pdk origin pdt <<<"$out" || true ;; esac
    [ -n "$ps" ] || return 1
    read -r _ _ ofrom _ <<<"$origin" || true
    ofrom="${ofrom//[^A-Za-z0-9_.-]/}"
    case "$ps" in idle|done|needs-input|failed) ;; *) ps=idle ;; esac
    # (A live child's done comes back SEEN, viewed or not: KIDS.)
    case "$ps" in
        done) { [ -n "${W_KCHILD[$win]:-}" ] || viewed_now "$wac"; } && { ps=idle; seen=1; } ;;
        needs-input) viewed_now "$wac" && { ps=idle; seen=1; } ;;
    esac
    r_since="$tick_now $ps"
    if [[ $psince =~ ^[0-9]{1,18}\ (.+)$ ]] && [ "${BASH_REMATCH[1]}" = "$ps" ]; then
        r_since="$psince"
    fi
    if [ -n "$pdk" ]; then
        c="set-option -w -t $win -F @agent_detail_kind '#{@agent_prior_detail_kind}' ; set-option -w -t $win -F @agent_detail '#{@agent_prior_detail}'"
    else
        c="set-option -uw -t $win @agent_detail_kind ; set-option -uw -t $win @agent_detail"
    fi
    c+=" ; set-option -w -t $win @agent_state $ps ; set-option -w -t $win @agent_since '$r_since'"
    c+=" ; set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_prior_state"
    c+=" ; set-option -uw -t $win @agent_prior_since ; set-option -uw -t $win @agent_prior_detail_kind"
    c+=" ; set-option -uw -t $win @agent_prior_detail ; set-option -uw -t $win @agent_bg_owner ; set-option -uw -t $win @agent_kids_hold"
    c+=" ; set-option -uw -t $win @agent_ask_bg"   # it only ever describes a needs-input
    c+=" ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -uw -t $win @agent_prompt_open"   # the gate's identity goes with the gate
    [ "$seen" = 1 ] && c+=" ; set-option -w -t $win @agent_seen_at $tick_now"
    c+=" ; set-option -w -t $win @agent_quiet ${ofrom:--}"
    c+="${lim_cmd:-}"   # RATE-LIMITED AGENTS: a turn end ends the limit (limit_end_cmd)
    turn_end_cmd "$win" quiet   # EXTERNAL SUBAGENTS
    c+="$te_cmd"
    cas_write "$win" "#{&&:#{==:#{@agent_state},$was},#{!=:#{@agent_prior_state},}}" "$c" || return 1
    # Still a prior: the guard was false (a hook moved the state), nothing
    # written. Gone: restored - here, or by the indicator's quiet Stop.
    [ -z "${W_PRIOR[$win]:-}" ] || return 1
    r_state="$state"; r_since="$since"
    spawn_wake "$win"
}

# EXTERNAL SUBAGENTS (agent-tab-indicator.sh's section, docs §8). Every turn
# end this loop writes also records @agent_turn_end, the one turn-end signal
# agent-spawn's `wait` trusts - unless the turn's own Stop recorded it already
# (a held Stop, released here: its end, with the real turn id, is newer than
# the turn's @agent_turn_start). One written here has no turn id ("-": the
# wait falls back to the epoch). An agent-spawn child's turn end also says
# @agent_spawn_result ready, and an async one's wakes its parent.
# turn_end_cmd WIN VERDICT: te_cmd = the " ; ..." to append to a turn end's
# write (builtins only; the fields came with the tick's one read).
turn_end_cmd() {
    local w="$1" v="$2" te="${W_TEND[$1]:-}" ts="${W_TSTART[$1]:-}"
    te_cmd=""
    te="${te%% *}"
    case "$te" in ''|*[!0-9]*) te="" ;; esac
    case "$ts" in *[!0-9]*) ts="" ;; esac
    if [ -z "$te" ] || { [ -n "$ts" ] && [ "$((10#$te))" -le "$((10#$ts))" ]; }; then
        te_cmd=" ; set-option -w -t $w @agent_turn_end '$tick_now - $v'"
    fi
    [ -z "${W_SPAWN[$w]:-}" ] || [ "$v" = paused ] || te_cmd+=" ; set-option -w -t $w @agent_spawn_result ready"
}
# spawn_wake WIN: after a child's turn end landed, an ASYNC child wakes its
# parent (agent-spawn _deliver ID, detached like limit_spawn; it batches).
spawn_wake() {
    local id="${W_SPAWN[$1]:-}" bin="${AGENT_SPAWN_BIN:-$HOME/.local/bin/agent-spawn}"
    [ -n "$id" ] && [ "${W_SPMODE[$1]:-}" = async ] && [ -x "$bin" ] || return 0
    case "$id" in s-?*) case "${id#s-}" in *[!0-9A-Za-z]*) return 0 ;; esac ;; *) return 0 ;; esac
    ( "$bin" _deliver "$id" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
    return 0
}
# NOT STARTED (docs §8 "A child that never starts"; agent-spawn's own
# section). An agent-spawn child whose turn 1 never began (a startup dialog:
# trust, login, an update notice, a picker) fires no hook, so nothing else
# ever looks at it: it sat `idle`, its parent's card said "none busy", and
# the parent waited for a result that could not come (2026-12-09). Each tick
# asks, with builtins only, whether a child is still not started - no
# @agent_turn_start, its mark @agent_kid_startup not `-` (settled), and
# either the birth shape (no state, or idle with no @agent_pending: a seen
# ask Mack is answering is his) at least STARTUP_FIRST s past
# @agent_kid_since while it is COUNTED (@agent_child: its parent live, it
# visible; an uncounted child's ask would be a NEEDS YOU row of its own),
# or NOT STARTED's own raise (needs-input + a digit mark) - and then runs
# `agent-spawn _startup ID WIN` detached: at most once per STARTUP_EVERY s
# per window before a raise; while it asks, after STARTUP_EVERY_ASKED s,
# then double the gap per check up to STARTUP_EVERY_MAX (only a box or a
# new line can change it; its own first turn clears it through the hooks),
# but every STARTUP_EVERY s once it is no longer counted, so the ask is
# taken back soon. agent-spawn reads the screen and writes the ask, its
# update, its take-back or the `-` that ends the checks (a prompt box, an
# adopted idle tab, a later turn, a dead harness, no record). No fork at
# all while no child is waiting to start.
STARTUP_FIRST="${AGENT_STARTUP_FIRST:-5}"
STARTUP_EVERY="${AGENT_STARTUP_EVERY:-5}"
STARTUP_EVERY_ASKED="${AGENT_STARTUP_EVERY_ASKED:-20}"
STARTUP_EVERY_MAX="${AGENT_STARTUP_EVERY_MAX:-300}"
declare -A SU_LAST=() SU_GAP=()
startup_check() {
    local w="$1" st="$2" pend="$3" id="${W_SPAWN[$1]:-}" mk="${W_KSTARTUP[$1]:-}" ks="${W_KSINCE[$1]:-}" every grow=0
    local bin="${AGENT_SPAWN_BIN:-$HOME/.local/bin/agent-spawn}"
    [ -n "$id" ] && [ -z "${W_TSTART[$w]:-}" ] && [ "$mk" != - ] || return 0
    case "$id" in s-?*) case "${id#s-}" in *[!0-9A-Za-z]*) return 0 ;; esac ;; *) return 0 ;; esac
    if [ "$st" = needs-input ] && [[ $mk =~ ^[0-9]{1,18}$ ]]; then
        if [ -z "${W_KCHILD[$w]:-}" ]; then
            every="$STARTUP_EVERY"
        else
            every="${SU_GAP[$w]:-$STARTUP_EVERY_ASKED}"; grow=1
        fi
    elif [ -n "${W_KCHILD[$w]:-}" ] && { [ -z "$st" ] || { [ "$st" = idle ] && [ -z "$pend" ]; }; } \
         && [[ $ks =~ ^[0-9]{1,18}$ ]] && [ $((tick_now - 10#$ks)) -ge "$STARTUP_FIRST" ]; then
        every="$STARTUP_EVERY"; unset 'SU_GAP[$w]'
    else
        return 0
    fi
    [ $((tick_now - ${SU_LAST[$w]:-0})) -ge "$every" ] && [ -x "$bin" ] || return 0
    SU_LAST[$w]=$tick_now
    if [ "$grow" = 1 ]; then
        every=$((every * 2)); [ "$every" -le "$STARTUP_EVERY_MAX" ] || every="$STARTUP_EVERY_MAX"
        SU_GAP[$w]=$every
    fi
    ( "$bin" _startup "$id" "$w" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
    return 0
}
# kids_finish WIN WAC WAS: a Stop held for its children (@agent_kids_hold)
# whose last child stopped finishes now, as that Stop would have with
# nothing out - done, or idle and seen while Mack is looking at it, or (a
# live CHILD itself, an intermediate) idle and seen always - and nobody's
# work is out any more (@agent_bg_owner). Only over WAS, with lim_cmd.
kids_finish() {
    local win="$1" wac="$2" was="${3//[^a-z-]/}" kf=done kf_seen=""
    { [ -n "${W_KCHILD[$win]:-}" ] || viewed_now "$wac"; } \
        && { kf=idle; kf_seen=" ; set-option -w -t $win @agent_seen_at $tick_now"; }
    turn_end_cmd "$win" loud
    cas_write "$win" "#{==:#{@agent_state},$was}" \
        "set-option -w -t $win @agent_state $kf ; set-option -w -t $win @agent_since '$tick_now $kf' ; set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_bg_owner ; set-option -uw -t $win @agent_kids_hold ; set-option -uw -t $win @agent_ask_bg ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -uw -t $win @agent_prompt_open${kf_seen}${lim_cmd:-}${te_cmd}" \
        && [ "$state" = "$kf" ] && { changed=1; state_moved=1; spawn_wake "$win"; }
    return 0
}

# pause_finish WIN WAS: a turn end under the pause key's flag is `paused`
# (PAUSED, in the tick), only over WAS, with lim_cmd.
pause_finish() {
    local win="$1" was="${2//[^a-z-]/}"
    turn_end_cmd "$win" paused   # EXTERNAL SUBAGENTS
    cas_write "$win" "#{==:#{@agent_state},$was}" \
        "set-option -w -t $win @agent_state paused ; set-option -w -t $win @agent_since '$tick_now paused' ; set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_bg_owner ; set-option -uw -t $win @agent_kids_hold ; set-option -uw -t $win @agent_ask_bg ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -uw -t $win @agent_prompt_open${lim_cmd}${te_cmd} ; if-shell -F -t $win '#{?#{@agent_paused},0,1}' 'set-option -w -t $win @agent_state idle'" \
        && [ "$state" != "$was" ] && { changed=1; state_moved=1; }
    return 0
}
# held_end WIN WAC PID ST: a main-agent Stop held on a subagent's gate Mack had
# looked at (idle + @agent_pending + @agent_held_detail: the indicator's
# seen_sub_gate, or a look at a held needs-input), whose dialog is gone with no
# tool call to say so (No or Esc and the subagent ended, or was killed). What
# that gate's answer would have done, then what the drain does: `running` with
# the Stop's own detail; and with Claude idle (ST) and nothing out, the finish
# that Stop was held from - paused, the quiet restore, or done (seen: idle).
# One tick, so one notice. Returns 1, nothing written, when the window is not
# (or no longer) that, 2 when tmux failed; on 1 state, pending and since are
# the live window's, no longer the tick's (cas_write). The detail is user text: copied tmux-side.
held_end() {
    local win="$1" wac="$2" pid="$3" cs="$4" T=$'\t'
    cas_write "$win" "#{&&:#{==:#{@agent_state},idle},#{&&:#{==:#{@agent_pending},$pending},#{!=:#{@agent_held_detail},}}}" \
        "set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running' ; set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -w -t $win -F @agent_detail_kind '#{s/$T.*//:@agent_held_detail}' ; set-option -w -t $win -F @agent_detail '#{s/^[^$T]*$T//:@agent_held_detail}' ; set-option -uw -t $win @agent_held_detail" \
        || return 2
    [ "$state" = running ] && [ "$since" = "$tick_now running" ] || return 1
    changed=1; state_moved=1; blink_active=1
    if [ "$cs" = busy ] || [ "$bg_held" = 1 ] || bg_task_pending "$pid" "$win"; then return 0; fi
    limit_end_cmd "$win"
    if [ -n "${W_PAUSED[$win]:-}" ]; then
        pause_finish "$win" running
    elif [ -n "${W_PRIOR[$win]:-}" ]; then
        prior_restore "$win" "$wac" running || true
    else
        kids_finish "$win" "$wac" running
    fi
    return 0
}

# AGENT SLOTS (see the header). In the tick, the fold fills S_SLOT/S_VIS
# from the list-panes rows and the per-window loop S_ELIG (from the state
# and flags as the tick LEAVES them); reconcile_slots then says whether
# anything needs writing at all.

# Tick trace (see TICK TRACE in the header). Tested once per tick, builtin.
TRACE="${TMPDIR:-/tmp}/agent-tab-watcher.${UID:-$(id -u)}.trace"

# Agent event log (see AGENT EVENT LOG in the header; EVLOG is defined with
# the pidfile). EV_PREV holds last tick's read state per window that had one;
# ev_base=0 until the first tick has recorded it. ev_lines counts the file's
# lines (we are its only writer). EV_SEED/EV_SEED_AT: each window's newest
# logged state and "session US index", consulted by the first tick only.
EV_MAX="${AGENT_TAB_WATCHER_EVENTS_MAX:-2000}"     # test hooks, like STALE_EVERY
EV_KEEP="${AGENT_TAB_WATCHER_EVENTS_KEEP:-1000}"
declare -A EV_PREV=() EV_NEXT=() EV_SEED=() EV_SEED_AT=()
ev_base=0
ev_lines=0
EV_STRIP=$'\x1f\n\r'
# A regular file, or nothing yet: never a FIFO (an open would block the
# daemon), a symlink (writes redirected) or anything else.
ev_safe() { [ ! -L "$EVLOG" ] && { [ -f "$EVLOG" ] || [ ! -e "$EVLOG" ]; }; }
# Startup, once: the line count and the restart seed, from one builtin
# mapfile (<= EV_MAX lines). Only well-formed lines (8 separators) count
# toward the seed; a later line for the same window overwrites an earlier one.
if ev_safe && [ -f "$EVLOG" ]; then
    ev_all=()
    { mapfile -t ev_all < "$EVLOG"; } 2>/dev/null
    ev_lines=${#ev_all[@]}
    for ev_ln in "${ev_all[@]}"; do
        ev_f="${ev_ln//[!$US]/}"
        [ "${#ev_f}" = 8 ] || continue
        ev_r="${ev_ln#*$US}"
        ev_w="${ev_r%%$US*}"; ev_r="${ev_r#*$US}"
        case "$ev_w" in @*) ;; *) continue ;; esac
        ev_s="${ev_r%%$US*}"; ev_r="${ev_r#*$US}"
        ev_i="${ev_r%%$US*}"; ev_r="${ev_r#*$US}"
        EV_SEED[$ev_w]="${ev_r%%$US*}"; EV_SEED_AT[$ev_w]="$ev_s$US$ev_i"
    done
    unset ev_all ev_ln ev_f ev_r ev_w ev_s ev_i
fi
# log_event WIN STATE PREV: one line, fields from this tick's read. Builtins
# only except the rare cap rewrite (one mv per EV_MAX - EV_KEEP events).
log_event() {
    local f line="$tick_now" dk="${W_DK[$1]:-}" dt="${W_DTXT[$1]:-}" ev_all
    # Idle carries no event of its own (see the header): no stale detail.
    [ "$2" = idle ] && { dk=""; dt=""; }
    # A QUIET RESTORE (AGENT-ORIGINATED TURNS: @agent_quiet, set with it)
    # is logged as what it was, a reply to another agent, whatever state it
    # restored (idle included): detail_kind `quiet`, detail "↩ replied to
    # @from". The window's own restored detail is not this line's. A restore
    # never writes `running`: a running line with the mark means a new turn
    # began before the tick looked, and is logged as that turn.
    if [ -n "${W_QUIET[$1]:-}" ] && [ "$2" != running ]; then
        dk=quiet
        case "${W_QUIET[$1]}" in
            -) dt="↩ replied to another agent" ;;
            *) dt="↩ replied to @${W_QUIET[$1]}" ;;
        esac
    fi
    for f in "$1" "${W_SESS[$1]:-}" "${W_IDX[$1]:-}" "$2" "$3" \
             "$dk" "${W_SUM[$1]:-${W_NAME[$1]:-}}" "$dt"; do
        line+="$US${f//[$EV_STRIP]/}"
    done
    ev_safe || return 0
    { printf '%s\n' "$line" >> "$EVLOG"; } 2>/dev/null || return 0
    ev_lines=$((ev_lines + 1))
    [ "$ev_lines" -gt "$EV_MAX" ] || return 0
    ev_all=()
    { mapfile -t ev_all < "$EVLOG"; } 2>/dev/null || return 0
    ev_lines=${#ev_all[@]}
    [ "$ev_lines" -gt "$EV_KEEP" ] || return 0
    # rm first: a planted symlink at the temp path is unlinked, not followed.
    rm -f "$EVLOG.$$.tmp" 2>/dev/null
    if { printf '%s\n' "${ev_all[@]: -$EV_KEEP}" > "$EVLOG.$$.tmp"; } 2>/dev/null \
       && ev_safe && mv -f "$EVLOG.$$.tmp" "$EVLOG" 2>/dev/null; then
        ev_lines=$EV_KEEP
    else
        rm -f "$EVLOG.$$.tmp" 2>/dev/null
    fi
}

# THE PULSE HAS ITS OWN CLOCK. @agent_blink used to be toggled once per loop
# tick, so a pulse phase lasted POLL_SECONDS *plus the whole tick's work* -
# and that work was not small at the time: `ps -ax` alone was ~250ms
# whatever flags it got, the background-subagent scan ~450ms over 9 claude
# windows, and a cold compaction-lineage walk ~1.5s PER SESSION every 60s.
# Measured 2026-10-07: phases of 1.7s steady, with 4-6s spikes
# ("inconsistent and pretty long" - Mack). Those costs have since been cut,
# but no amount of trimming makes a reconcile loop that forks tmux and reads
# files a metronome, so the toggling moved into this child, which
# does nothing else: the loop only raises or lowers BLINK_FLAG (builtin
# redirect to raise, one rm on the falling edge), and the child flips the
# option every POLL_SECONDS while the flag exists.
#
# One actor still owns @agent_blink (rule 1 in the doc): the parent never
# toggles it any more, and the child retires itself the moment the parent is
# gone OR a different pid owns the pidfile - so a respawn can never leave two
# togglers cancelling each other out. The parent re-forks it on the next tick
# if it ever dies anyway (see the heartbeat), because nothing else would: a
# dead child is a pulse frozen at whatever phase it stopped on, until the next
# `prefix r`. It is a forked subshell, so it shares
# the parent's argv: the startup pgrep sweep in a successor kills it like
# any other straggler, and a `pgrep -f agent-tab-watcher` now legitimately
# shows TWO matches (the second with the first as its ppid).
BLINK_FLAG="${TMPDIR:-/tmp}/agent-tab-blink.${UID:-$(id -u)}"
rm -f "$BLINK_FLAG"
WATCHER_PID=$$
blink_loop() {
    # Belt-and-braces only: bash already resets caught traps in an `&`
    # subshell, so this child never inherits cleanup() (if it did, $$ - still
    # the PARENT's pid in a subshell - would read as "the pidfile is mine").
    # Explicit so the child's exit can never depend on that rule.
    trap - EXIT
    # The nap is `sleep & wait`, not a foreground sleep: bash defers a trapped
    # signal until the foreground command returns, so cleanup()'s TERM used to
    # sit pending for up to POLL_SECONDS while a successor's child was already
    # toggling. `wait` is interrupted by the trap at once (same one sleep fork
    # per beat); the trap reaps the orphaned nap with the kill builtin.
    local owner nap="" phase=0
    trap '[ -n "$nap" ] && kill "$nap" 2>/dev/null; exit 0' INT TERM HUP
    while :; do
        sleep "$POLL_SECONDS" & nap=$!
        wait "$nap" || exit 0
        nap=""
        kill -0 "$WATCHER_PID" 2>/dev/null || exit 0
        # Retire ONLY on positive evidence of a successor: a non-empty owner
        # that is not our parent. An empty or unreadable pidfile is not
        # evidence of anything (a tmp cleaner, a writer mid-swap) - it used to
        # be read as "superseded", and that one misread killed the pulse
        # permanently. It doesn't skip the beat either: the parent is alive
        # (kill -0 above), so keep pulsing; it re-claims the file next tick.
        owner=""
        read -r owner < "$PIDFILE" 2>/dev/null
        if [ -n "$owner" ] && [ "$owner" != "$WATCHER_PID" ]; then
            exit 0
        fi
        [ -e "$BLINK_FLAG" ] || continue
        # NO BEAT NOBODY SEES. tmux redraws EVERY client in full on ANY option
        # change, @user options included (3.7c options_push_changes ->
        # server_redraw_client), and a full redraw re-sends every sixel on
        # screen: with pdfpane's ~850 KB page up, this toggle alone pushed
        # ~850 KB/s into WezTerm and lagged Mack's typing (2026-12-03). So a
        # beat is skipped unless some client shows a status line (the pulse
        # lives there; the sidebar sets `status off` while it is open, and
        # draws its own clock) and no client shows a sixel viewer (@pdfpane /
        # @sidebar_compact on a pane of its window, the sidebar's compact
        # trigger). One call: "<status>:<1 per viewer pane>" per client.
        # Skipped beats leave @agent_blink as it was (a frozen phase is one
        # of the two colours, both legible).
        clients="$(tmux list-clients -F '#{status}:#{P:#{?#{m/ri:^(1|on|true|yes)$,#{@pdfpane}},1,}#{?#{m/ri:^(1|on|true|yes)$,#{@sidebar_compact}},1,}}' 2>/dev/null)"
        case "$clients" in
            *:*1*) continue ;;                      # a sixel viewer on screen
        esac
        shown=""
        while IFS= read -r line; do
            case "$line" in off:* | "") ;; *) shown=1 ;; esac
        done <<< "$clients"
        [ -n "$shown" ] || continue                 # no status line (or no client)
        # The phase lives here, not in a read of the option: this child is
        # its only writer (rule 1), so a show-options per beat was one tmux
        # fork a second for nothing.
        phase=$((1 - ${phase:-0}))
        tmux set-option -g @agent_blink "$phase" \; refresh-client -S 2>/dev/null
    done
}
blink_loop &
BLINK_PID=$!

while :; do
    # Tick trace: armed only if the file exists now (one stat, no fork) and
    # this bash has EPOCHREALTIME (bash 5; a bash 4 just never traces - 3.2
    # never gets this far, see the version check at the top).
    trace_t0=""
    if [ -e "$TRACE" ] && [ -n "${EPOCHREALTIME:-}" ]; then
        trace_t0=$EPOCHREALTIME
    fi
    n_windows=0
    # This tick's change stamp (see CHANGE STAMPS), written before anything
    # is read so a change racing the reads below is "since" it. Builtin.
    tick_no=$((tick_no + 1))
    : > "$STAMPS.$((tick_no % STAMP_RING))" 2>/dev/null

    # PROCESS DISCOVERY: agent TTYs, plus tty=pid for every agent pane —
    # claude pids feed the workflow lookup (codex pids simply miss in
    # ~/.claude/sessions and fall through), and both kinds feed the
    # computer-use pid match (@agent_cua), which is agent-agnostic.
    #
    # NOT `ps -ax`. That was one call per tick, but macOS ps gathers task
    # info for EVERY process whatever -o asks for: ~250 ms wall on a quiet
    # machine, 0.7-2.5 s under load, ~570 ms of CPU per call (measured
    # 2026-10-07, ~1700 processes). And `ps -p a,b,c` is no way out: with
    # more than one pid it takes the same all-process path (13 pids: ~1.3 s,
    # vs ~6 ms for one). What is cheap is pgrep (~40 ms wall, ~7 ms CPU: a
    # sysctl walk, no task info) and SINGLE-pid ps. So: pgrep for candidates,
    # then a single-pid ps per pid NOT SEEN BEFORE, all in parallel (13 new
    # pids: ~30 ms), and the answer cached per pid. Steady state is one pgrep
    # per tick.
    #
    # pgrep matches the basename of the same argv[0]-derived name ps prints
    # as comm (checked against every process on this machine: claude
    # matches as "claude" though its p_comm is "2.1.291", vendor/.../codex as
    # "codex", a path argv[0] by its basename) - but it is only a candidate
    # filter: each new pid's comm is re-checked with is_agent_comm, exactly
    # as before, and its tty must not be empty/"??". -a: pgrep otherwise
    # skips its own ancestors, and ps never did. -x + the alternation is
    # anchored as a whole (^(...)$), same shape as is_agent_comm.
    #
    # THE CACHE (PID_TTY[pid] = tty, "-" = not an agent / no tty) is rebuilt
    # from each tick's pgrep, so a pid drops out the tick it stops matching;
    # a stale entry would need an agent to die AND its pid to be reused by
    # another agent-named process within one tick (the pid space wraps in
    # ~15 min). A process's controlling tty and comm don't change under it
    # short of exec/setsid; as belt and braces the whole cache is dropped
    # every PID_CACHE_TICKS ticks (one cold refresh a minute, ~30 ms).
    #
    # FAILURE HANDLING. A failed or empty listing used to make has_agent=0 for
    # every window, the GC unset every @agent_* option, and the next good
    # tick reseeded them all to `idle` - which is TERMINAL for a mid-turn
    # agent, because the heartbeat only re-arms `running` from idle when
    # @agent_pending is set, and the GC had just cleared it. So a real error
    # skips the tick (fail_streak), like the tmux reads around it: pgrep
    # exit >= 2 (bad pattern / fatal; 127 = missing), or new candidates of
    # which ps could describe NONE (all exiting in the ~ms between the two is
    # possible but one skipped tick is cheap; a broken ps is not). pgrep exit
    # 1 is NOT a failure: it means zero agent processes, a normal state (the
    # GC_TICKS hysteresis still applies before any window is collected).
    # LC_ALL=C: under the UTF-8 locale tmux hands us, macOS pgrep exits 3
    # ("illegal byte sequence") if ANY process on the machine has a
    # non-UTF-8 argv[0] - agent or not - and every tick would then fail
    # until that process exits (reconcile and heartbeat both stop, and
    # ensure_watcher reaps and respawns into the same wall). The pattern is
    # ASCII, so the C locale matches exactly the same names.
    cand=$(LC_ALL=C pgrep -ax "$AGENT_PAT" 2>/dev/null)
    rc=$?
    if [ "$rc" -ge 2 ]; then
        fail_streak=$((fail_streak + 1))
        { [ "$fail_streak" -ge "$FAIL_LIMIT" ] && server_gone; } && exit 0
        sleep "$POLL_SECONDS"
        continue
    fi
    [ "$rc" = 0 ] || cand=""
    pid_cache_age=$((pid_cache_age + 1))
    if [ "$pid_cache_age" -ge "$PID_CACHE_TICKS" ]; then
        PID_TTY=(); PID_KIND=()
        GK_EV=(); GK_SOFT=()               # grok: session id -> events.jsonl; soft "no"s
        GK_RSID=(); GK_RTICK=()            # grok: pid -> its record's session id
        GB_KEY=(); GB_TICK=(); GB_V=()     # grok: pid -> its children-out verdict
        # The subagent verdict cache rides the same clock: dead pids drop
        # out, and every session gets one full look a minute regardless.
        SUB_KEY=(); SUB_TICK=(); SUB_V=()
        BG_KEY=(); BG_TICK=(); BG_V=()     # the background-task verdicts too
        pid_cache_age=0
    fi
    new_pids=""
    for pid in $cand; do
        [ -n "${PID_TTY[$pid]+x}" ] || new_pids="${new_pids} ${pid}"
    done
    if [ -n "$new_pids" ]; then
        # One write per ps (a ~30-byte line, under PIPE_BUF), so parallel
        # output never interleaves mid-line. The `&` jobs belong to this
        # comsub's subshell, never to the watcher's own job table.
        #
        # NO `wait` in here. The comsub already reads its pipe to EOF, and
        # every ps holds the write end until it exits, so all output is in
        # before $(...) returns (the subshell exits at once; its ps children
        # are reparented and reaped by launchd). And a bare `wait` here is a
        # trap: bash 5.3.9 makes the comsub inherit the parent's job table,
        # so `wait` tries the pulse child, gets "pid N is not a child of this
        # shell", and spins on that error forever - a wedged tick.
        ps_out=$(for pid in $new_pids; do ps -o tty=,pid=,comm= -p "$pid" 2>/dev/null & done)
        if [ -z "$ps_out" ]; then
            fail_streak=$((fail_streak + 1))
            { [ "$fail_streak" -ge "$FAIL_LIMIT" ] && server_gone; } && exit 0
            sleep "$POLL_SECONDS"
            continue
        fi
        while IFS=' ' read -r tty pid comm; do
            [ -n "$pid" ] || continue
            # An opencode pid is an agent only as the interactive TUI
            # (opencode_tui_args): `opencode serve` / `web` / `mcp ...` in a
            # shell tab is a command, not an agent. That needs its argv, so
            # one more single-pid ps - for a NEW opencode pid only (the
            # verdict is cached in PID_TTY like everything else here). A grok
            # pid the same, through grok_tui_args (`grok -p ...`, `grok agent
            # stdio`, `grok sessions` are commands) - except that its
            # subcommand-word "no" (2) holds only while the pid has no
            # session record (grok_has_record), and is remembered in GK_SOFT
            # so the pass below asks again each tick, without a fork.
            # An EMPTY answer is no verdict: it is not cached (a cached "-"
            # would hide a live TUI for up to PID_CACHE_TICKS, long enough for
            # the GC to collect its tab), so the pid counts as exited this
            # tick and is looked at again next tick; one that really exited
            # leaves the pgrep set anyway.
            agent_ok=0
            unset 'GK_SOFT[$pid]'
            if [ -n "$tty" ] && [ "$tty" != "??" ] && is_agent_comm "$comm"; then
                agent_ok=1
                if [ "${comm##*/}" = opencode ]; then
                    oc_args=$(ps -ww -o args= -p "$pid" 2>/dev/null)
                    [ -n "$oc_args" ] || continue
                    opencode_tui_args "$oc_args" || agent_ok=0
                elif [ "${comm##*/}" = copilot ] || [ "${comm##*/}" = agy ]; then
                    # copilot_tui_args / agy_tui_args: `copilot -p`, `agy
                    # plugin list` are commands, not agents.
                    oc_args=$(ps -ww -o args= -p "$pid" 2>/dev/null)
                    [ -n "$oc_args" ] || continue
                    if [ "${comm##*/}" = copilot ]; then
                        copilot_tui_args "$oc_args" || agent_ok=0
                    else
                        agy_tui_args "$oc_args" || agent_ok=0
                    fi
                elif is_grok_comm "${comm##*/}"; then
                    oc_args=$(ps -ww -o args= -p "$pid" 2>/dev/null)
                    [ -n "$oc_args" ] || continue
                    gk_rc=0
                    grok_tui_args "$oc_args" || gk_rc=$?
                    case "$gk_rc" in
                        0) ;;
                        2) grok_has_record "$pid" || { agent_ok=0; GK_SOFT[$pid]="$tty"; } ;;
                        *) agent_ok=0 ;;
                    esac
                fi
            fi
            if [ "$agent_ok" = 1 ]; then
                PID_TTY[$pid]="$tty"
                # is_agent_comm's names: codex, opencode, copilot, agy, grok,
                # else claude (incl. N.N.N).
                case "${comm##*/}" in
                    codex) PID_KIND[$pid]=codex ;;
                    opencode) PID_KIND[$pid]=opencode ;;
                    copilot) PID_KIND[$pid]=copilot ;;
                    agy) PID_KIND[$pid]=agy ;;
                    *) if is_grok_comm "${comm##*/}"; then PID_KIND[$pid]=grok
                       else PID_KIND[$pid]=claude; fi ;;
                esac
            else
                PID_TTY[$pid]=-
                unset 'PID_KIND[$pid]'
            fi
        done <<EOF
$ps_out
EOF
    fi
    # In pgrep's order: ascending pid. ps -ax sorted by tty, then pid, and
    # the tty->pid map below only ever keeps the FIRST pid seen on a tty, so
    # "first agent pane wins" still picks the lowest pid on it, as it did.
    TTY_PID=()
    PID_NEXT=()
    n_agents=0
    for pid in $cand; do
        [ -n "${PID_TTY[$pid]+x}" ] || continue   # exited between pgrep and its ps
        tty="${PID_TTY[$pid]}"
        # A grok whose argv read as a subcommand but that has since written
        # its session record (grok_has_record) was a TUI after all.
        if [ "$tty" = - ] && [ -n "${GK_SOFT[$pid]:-}" ] && grok_has_record "$pid"; then
            tty="${GK_SOFT[$pid]}"; PID_KIND[$pid]=grok
            unset 'GK_SOFT[$pid]'
        fi
        PID_NEXT[$pid]="$tty"
        [ "$tty" = - ] && continue
        [ -n "${TTY_PID[$tty]+x}" ] || TTY_PID[$tty]="$pid"
        n_agents=$((n_agents + 1))
    done
    PID_TTY=()
    for pid in "${!PID_NEXT[@]}"; do PID_TTY[$pid]="${PID_NEXT[$pid]}"; done

    # ONE READ. Every pane, carrying its window's fields, in a single tmux
    # call. This used to be six: list-panes for the ttys, then five
    # list-windows -a (state/clients/since, summary, workflow, cua, rollout),
    # each a fork+exec of tmux plus a full walk of the server - ~15 ms apiece
    # at load ~200 with 165 windows, i.e. ~75 ms of every tick for data one
    # call returns. User options resolve pane -> window -> global in a pane
    # format, and nothing sets @agent_* per pane, so these are exactly the
    # window values list-windows printed (diffed against the live server,
    # 2026-10-07: identical). Read AFTER discovery, as the states read always
    # was, so the gap between reading a state and acting on it stays short.
    #
    # Fields are split on US (\x1f), NOT on spaces. `read` collapses runs of
    # IFS whitespace, and \t counts as whitespace too, so with a space here an
    # EMPTY @agent_state vanished and the client count slid into `state`
    # (measured 2026-10-07: 104 of 115 windows, every tick). Both halves of
    # the watcher then misfired: an agent window with no state never got its
    # idle seed (state was "0"/"1", not empty), and every non-agent window read
    # as a stale agent and ran the 7-unset GC every GC_TICKS ticks, forever.
    # US is not whitespace, so `read` keeps empty fields, middle ones
    # included. Same idiom as stash.sh.
    #
    # The summary rides LAST: it is free text (spaces are fine; it never
    # holds a US), and as the final variable it would absorb any stray
    # separator rather than shift every field after it. A summary can
    # outlive @agent_state (a detached condenser may write one after the
    # agent died and the watcher GC'd its state), which is why the GC also
    # keys on it. @agent_since rides along: "<epoch> <state>", see the stamp
    # below. Rollout paths (see codex_tail) live under ~/.codex/sessions.
    # @agent_kind / @agent_detail_kind (the sidebar's fields, written by the
    # indicator) are bare tokens, read only so a window holding nothing else
    # still leaves the fast path and gets collected (@agent_detail always
    # travels with its kind, so it never decides that). Session, index, name
    # and @agent_detail ride along for the AGENT EVENT LOG only: free text,
    # but the indicator strips controls from the detail, and session/window
    # names hold no US in practice; the summary stays last regardless.
    # @agent_slot and @agent_pending (AGENT SLOTS) ride before them all:
    # digits only, and ahead of the free text a stray US in a detail can
    # never shift into them. So does @agent_born (BIRTH GRACE), digits too.
    #
    # A row only counts if it starts with a window id and carries a /dev/
    # tty, so a line that is not a pane row (a summary with an embedded
    # newline continues on its own line) can never be taken for a window.
    # @agent_prior_state (AGENT-ORIGINATED TURNS) is a bare state token, so it
    # rides with the digit fields, ahead of all free text.
    # So do @agent_limit ("R T E", bare tokens) and @agent_limit_due (RATE-
    # LIMITED AGENTS): a GLOBAL, which a pane format resolves through the
    # window to the global value - the resume trigger's input at no extra
    # fork, the same on every row.
    # DELEGATED CHILDREN (KIDS, agent-session-lib.sh) ride this read too:
    # the session's @space_hidden (a pane format resolves it through the
    # window to that row's session), @agent_parent / @agent_child /
    # @agent_kids, @agent_turn_start, @space_home, @agent_kids_hold,
    # @agent_kid_since and @agent_seen_at (ids, digits and flags) with the
    # bare tokens, and @agent_kids_ask
    # (it carries a child's detail: free text) just before the free text.
    # EXTERNAL SUBAGENTS add eight bare fields after @agent_seen_at:
    # @agent_kids_sub, @agent_key, the GLOBAL @agent_kids_any and
    # @agent_kid_orphan_at (kids_row's, see KIDS_FMT), @agent_spawn_id and @agent_spawn_mode (ids and words),
    # @agent_kid_startup (NOT STARTED's mark: `-` or digits),
    # and @agent_turn_end ("<epoch> <id> <verdict>": tokens and spaces).
    # THE PUBLISHER's four ride after @agent_kid_orphan_at, bare tokens all:
    # @agent_busy (kids_row's BUSY when the publisher is live), @agent_motion
    # (any set one keeps the chip pulse beating), the GLOBAL
    # @agent_status_down (as_flag writes only a change) and @agent_show
    # (kids_row's SHOW: a child the publisher calls needs-you asks).
    # @agent_ask_seen (a sanitized copy of a detail line) rides just before
    # @agent_detail: a raised ask's look writes once (the seen-it discharge).
    if ! rows=$(tmux list-panes -a -F "#{window_id}${US}#{pane_tty}${US}#{@agent_state}${US}#{window_active_clients}${US}#{@agent_since}${US}#{@agent_workflow}${US}#{@agent_cua}${US}#{@agent_rollout}${US}#{@agent_record}${US}#{@agent_kind}${US}#{@agent_detail_kind}${US}#{@agent_slot}${US}#{@agent_pending}${US}#{@agent_born}${US}#{@agent_asleep}${US}#{@agent_prior_state}${US}#{@agent_quiet}${US}#{@agent_paused}${US}#{@agent_ask_bg}${US}#{@agent_limit}${US}#{@agent_limit_due}${US}#{@space_hidden}${US}#{@agent_parent}${US}#{@agent_child}${US}#{@agent_kids}${US}#{@agent_turn_start}${US}#{@space_home}${US}#{@agent_kids_hold}${US}#{@agent_kid_since}${US}#{@agent_seen_at}${US}#{@agent_kids_sub}${US}#{@agent_key}${US}#{@agent_kids_any}${US}#{@agent_kid_orphan_at}${US}#{@agent_busy}${US}#{@agent_motion}${US}#{@agent_status_down}${US}#{@agent_show}${US}#{@agent_spawn_id}${US}#{@agent_spawn_mode}${US}#{@agent_kid_startup}${US}#{@agent_turn_end}${US}#{@agent_bg_owner}${US}#{@agent_ask_from}${US}#{@agent_prompt_open}${US}#{session_name}${US}#{window_index}${US}#{window_name}${US}#{@agent_kids_ask}${US}#{@agent_ask_id}${US}#{@agent_ask_seen}${US}#{@agent_detail}${US}#{@agent_summary}" 2>/dev/null); then
        fail_streak=$((fail_streak + 1))
        { [ "$fail_streak" -ge "$FAIL_LIMIT" ] && server_gone; } && exit 0
        sleep "$POLL_SECONDS"
        continue
    fi
    fail_streak=0

    # Fold pane rows into windows: the first row of a window records its
    # fields (a window's panes all carry the same ones; a window linked into
    # several sessions is listed once per link but reconciled ONCE - it used
    # to run twice, writes and all), and any agent pane maps the window to
    # its pid (first agent pane wins) for the workflow/cua/status lookups.
    #
    # THE IDLE FAST PATH. Most windows here are pty-MCP shells in `agents`
    # (146 of 165 at the last count) with no agent and no @agent_* option at
    # all. Such a window has nothing to seed, collect, stamp or clear, so it
    # is recorded as SEEN and nothing else, and the loop below skips it on
    # sight. This is decided by content, never by session name: an `agents`
    # pane that runs a headless `claude -p` has an agent pane (W_PID) and
    # gets the full path - seeded, stamped, and garbage-collected once it
    # exits, exactly like any other window.
    W_SEEN=(); W_PID=(); W_STATE=(); W_WAC=(); W_SINCE=(); W_WF=(); W_CUA=(); W_ROLL=(); W_REC=(); W_SUM=(); W_DET=()
    W_DK=(); W_DTXT=(); W_SESS=(); W_IDX=(); W_NAME=(); W_AK=()
    W_PEND=(); W_BORN=(); W_ASLEEP=(); W_PRIOR=(); W_QUIET=(); W_PAUSED=(); W_ASKBG=(); W_ASKSEEN=(); W_ASKID=(); W_LIMIT=(); W_KHOLD=(); W_KPAR=(); W_KSINCE=(); S_SLOT=(); S_VIS=(); S_ELIG=()
    W_KCHILD=(); W_SPAWN=(); W_SPMODE=(); W_TEND=(); W_BGOWN=(); W_ASKFROM=(); W_GATE=(); W_TSTART=(); W_KSTARTUP=()
    wins=()
    lim_due=""
    any_motion=0   # some window's published @agent_motion: the chip pulses
    as_seen=""     # the global @agent_status_down as read
    kids_reset
    while IFS="$US" read -r win tty state wac since wf_opt cua_opt roll rec akind dkind slot pend born asleep prior quiet paused askbg limit ldue khid kpar kchild kkids ktstart khome khold kksince kseen ksub kkey kany koat kbusy kmotion asdown kshow spid spmode kstartup tend bgown askfrom gopen sess widx wname kask askid askseen dtxt summary; do
        case "$win" in @*) ;; *) continue ;; esac
        case "$tty" in /dev/?*) ;; *) continue ;; esac
        [ -n "$lim_due" ] || lim_due="$ldue"
        [ -n "$as_seen" ] || as_seen="$asdown"
        [ -z "$kmotion" ] || any_motion=1
        # KIDS: every row of a window that has a state or a kid field (one
        # per link: kids_row ORs the links' visibility); the rest - the
        # `agents` shells - can be neither parent nor child.
        # Every row's window exists (K_EXIST: a parent missing from the
        # read is GONE, the orphan rule's at-once case). One builtin store.
        K_EXIST[$win]=1
        [ -z "$state$kpar$kchild$kkids$kask$kksince$ksub" ] \
            || kids_row "$win" "$khid" "$state" "$kpar" "$kchild" "$kkids" "$since" "$dtxt" "$kask" \
                        "$ktstart" "$pend" "$khome" "$kksince" "$kseen" "$ksub" "$kkey" "$kany" "$koat" "$kbusy" \
                        "$kshow" "$asleep"
        if [ -z "${W_SEEN[$win]+x}" ]; then
            W_SEEN[$win]=1
            wins+=("$win")
            # (@agent_parent too: a delegated tab whose claude never
            # started holds nothing else, and must still be collected.)
            if [ -n "${state}${since}${wf_opt}${cua_opt}${roll}${rec}${akind}${dkind}${born}${asleep}${prior}${paused}${limit}${summary}${kpar}" ]; then
                W_ASLEEP[$win]="$asleep"
                W_PRIOR[$win]="$prior"; W_QUIET[$win]="$quiet"; W_PAUSED[$win]="$paused"
                W_ASKBG[$win]="$askbg"; W_ASKSEEN[$win]="$askseen"; W_ASKID[$win]="$askid"; W_LIMIT[$win]="$limit"
                W_STATE[$win]="$state"; W_WAC[$win]="$wac"; W_SINCE[$win]="$since"
                W_WF[$win]="$wf_opt"; W_CUA[$win]="$cua_opt"; W_ROLL[$win]="$roll"; W_REC[$win]="$rec"
                W_SUM[$win]="$summary"; W_DET[$win]="${akind}${dkind}"; W_AK[$win]="$akind"
                W_DK[$win]="$dkind"; W_DTXT[$win]="$dtxt"
                W_SESS[$win]="$sess"; W_IDX[$win]="$widx"; W_NAME[$win]="$wname"
                W_PEND[$win]="$pend"; W_BORN[$win]="$born"
                W_KHOLD[$win]="$khold"; W_KPAR[$win]="$kpar"; W_KSINCE[$win]="$kksince"
                W_KCHILD[$win]="$kchild"; W_SPAWN[$win]="$spid"; W_SPMODE[$win]="$spmode"
                W_TEND[$win]="$tend"; W_BGOWN[$win]="$bgown"; W_ASKFROM[$win]="$askfrom"; W_GATE[$win]="$gopen"; W_TSTART[$win]="$ktstart"; W_KSTARTUP[$win]="$kstartup"
            fi
            # Not part of the fast-path test above: a window holding only a
            # slot (or only a pending stamp) has nothing for the loop to do,
            # and the slot pass after it releases the slot from here.
            [ -n "$slot" ] && S_SLOT[$win]="$slot"
        fi
        # Slot visibility (slot_vis): every row is one link of the window.
        # Hidden rows - most of them, the `agents` shells - skip the call.
        case "$SLOT_EXCLUDE" in
            *" $sess "*) ;;
            *) slot_vis "$win" "$sess" "$widx" ;;
        esac
        tty="${tty#/dev/}"
        if [ -n "${TTY_PID[$tty]+x}" ] && [ -z "${W_PID[$win]+x}" ]; then
            W_PID[$win]="${TTY_PID[$tty]}"
        fi
    done <<EOF
$rows
EOF

    # Not `now`: agent-session-lib.sh assigns a global of that name.
    printf -v tick_now '%(%s)T' -1
    # This tick's live driver pids, into cua_pids.
    refresh_cua_pids

    changed=0
    state_moved=0   # an @agent_state write this tick: post the STATE NOTICE
    # GATES AT START (PROMPT CORE). While no watcher ran, or one older than
    # the nonce did, a gate may have ended with nobody clearing its nonce. So
    # the first tick takes every published nonce back: it adds a `note~` entry
    # (open, which one is unknown) to each window that lists a gate. The gates
    # stay listed: one forgotten with its dialog still up would let the next
    # stand alone. The entry goes as any does (the session file, a turn's
    # end). No call when none is listed.
    if [ "$gates_doubt" = 1 ]; then
        gates_doubt=0
        for win in "${!W_GATE[@]}"; do
            [ -n "${W_GATE[$win]}" ] || continue
            prompt_add "$win" note~-
            tmux "${PA[@]}" 2>/dev/null && state_moved=1
        done
    fi
    any_workflow=0
    any_cua=0
    # DELEGATED CHILDREN (KIDS, agent-session-lib.sh): the derived options
    # from this tick's read, every tick, written in ONE tmux call and only
    # when something changed (a child that stopped asking clears its
    # parent's @agent_kids_ask here, within a tick). KIDS_RUN[P] (the
    # parent's live running children, as planned) is what the loop below
    # holds a parent's turn on. BUSY comes from the publisher's @agent_busy
    # (this read, no fork) while it is alive, else from a fresh agent-status
    # batch (THE PUBLISHER above; agent-session-lib.sh BUSY'S SOURCE).
    if as_check; then KIDS_BUSY_FROM=published; else KIDS_BUSY_FROM=batch; fi
    as_flag "$as_seen"
    kids_plan
    if [ "${#KIDS_CMD[@]}" -gt 0 ]; then
        kids_apply
        changed=1
    fi
    # Decided per window inside the loop, from the PARSED state. It used to be
    # a substring test on the raw list-windows output (`*" running"*`), which
    # silently depended on the separator being a space; a US separator would
    # have frozen every pulse at whatever phase it happened to be in.
    blink_active=0
    # Rebuilt each tick; a window that stops reading idle drops out, so the
    # streak only ever counts CONSECUTIVE observations. (Plain strings, not
    # arrays: they only ever hold the few windows mid-hysteresis.)
    idle_streak_next=" "
    ag_streak_next=" "
    gc_streak_next=" "
    wez_front=""   # per tick, computed at most once, only if a tinted tab is watched
    EV_NEXT=()
    for win in "${wins[@]}"; do
        n_windows=$((n_windows + 1))
        pid="${W_PID[$win]:-}"
        # The idle fast path (see the fold above): no agent pane and no
        # @agent_* option means every branch below is a no-op. No heartbeat
        # either - a window that does nothing cannot be the slow one.
        [ -n "$pid" ] || [ -n "${W_STATE[$win]+x}" ] || continue
        state="${W_STATE[$win]:-}"
        # Event log: the state as READ, before this tick touches it (see
        # AGENT EVENT LOG). A fast-path window has no state to log. The first
        # tick compares with the window's newest log line instead, and only
        # while that line's session+index still match this id (RESTARTS).
        if [ -n "$state" ]; then
            EV_NEXT[$win]="$state"
            if [ "$ev_base" = 1 ]; then
                [ "${EV_PREV[$win]:-}" != "$state" ] \
                    && log_event "$win" "$state" "${EV_PREV[$win]:-}"
            elif [ -n "${EV_SEED[$win]:-}" ] && [ "${EV_SEED[$win]}" != "$state" ] \
                 && [ "${EV_SEED_AT[$win]}" = "${W_SESS[$win]:-}$US${W_IDX[$win]:-}" ]; then
                log_event "$win" "$state" "${EV_SEED[$win]}"
            fi
        fi
        # The quiet-restore mark is one-shot: consumed by the read that saw
        # it (logged above if the state moved, which it does with it).
        if [ -n "${W_QUIET[$win]:-}" ]; then
            tmux set-option -uw -t "$win" @agent_quiet 2>/dev/null
        fi
        wac="${W_WAC[$win]:-}"
        since="${W_SINCE[$win]:-}"
        # MID-TICK HEARTBEAT. The heartbeat means "the loop is turning", and a
        # slow tick turns slowly but does turn. A slow per-window call makes
        # the tick's length scale with the window count: it happened with a
        # compaction-lineage walk (since removed) that grepped every
        # transcript in the project dir (643 MB, ~7 s per session) with a
        # cache that lived in this process, so the first tick after any
        # (re)start paid it for every claude window. Measured 2026-10-07:
        # first ticks past 35 s, so ensure_watcher's 30 s grace read a working
        # daemon as wedged, reaped it, and the respawn started cold again - a
        # restart every ~35 s with no reconcile ever finishing. Stamping once
        # per window that does any work (the idle fast path above skips this
        # too) keeps any such slow tick alive while a truly blocked call
        # (one window stuck > 30 s) still goes stale. Builtins only (read +
        # in-place printf): no fork. Only while we still own the file - never
        # stamp over a successor.
        read -r _owner < "$PIDFILE" 2>/dev/null || _owner=""
        [ "$_owner" = "$$" ] && restamp_pidfile
        # SEEN-IT, CONTINUOUSLY. The hook discharges a yellow/green that lands
        # while the user is sitting on the tab with WezTerm focused; this is
        # the other order - the tint landed while WezTerm was behind something,
        # and the user then Cmd-Tabbed back to it without changing tabs, so no
        # select-window hook ever fires. Same test (active for a client AND
        # WezTerm frontmost), same discharge as clear-current, once a second.
        # Red is left alone: a dead turn is not answered by being looked at.
        # The frontmost lookup forks twice, so it runs only when there is a
        # tinted, watched window to ask about - almost never.
        # A needs-input discharge stamps @agent_pending in the SAME tmux call
        # as the idle: idle + pending holds the window's slot (AGENT SLOTS),
        # and a hook stamping under the slot lock between two calls would
        # read bare idle and hand that number to someone else. Every discharge
        # also stamps @agent_seen_at in that call (CuaNotch's ack, see
        # seen_op in agent-tab-indicator.sh's set_state).
        # Each discharge is a cas_write (CONDITIONAL WRITES): it lands only
        # while the window still holds the state the tick read.
        pending="${W_PEND[$win]:-}"
        # A RAISED ASK (needs-input + @agent_ask_bg): a look ends it, below.
        # agent-ask's own (@agent_ask_id) is only MARKED, once: ask_look 2 =
        # marked already (@agent_ask_seen holds the shown line), so a tab he
        # sits on costs no viewed_now fork and no write per tick.
        ask_look=0
        if [ "$state" = needs-input ] && [ -n "${W_ASKBG[$win]:-}" ] && [ -n "${W_ASKID[$win]:-}" ]; then
            ask_look=1
            [ "${W_ASKSEEN[$win]:-}" = "${W_DTXT[$win]:-}" ] && ask_look=2
        fi
        case "$state" in
            done|needs-input)
                if [ "$ask_look" != 2 ] && viewed_now "$wac"; then
                    # A raised ask's shown line is kept as seen (copied
                    # tmux-side) only while the detail still IS the ask
                    # (kind `ask`, as the tick read it).
                    aseen=""
                    [ -n "${W_ASKBG[$win]:-}" ] && [ "${W_DK[$win]:-}" = ask ] \
                        && aseen="set-option -w -t $win -F @agent_ask_seen '#{@agent_detail}' ; "
                    if [ "$ask_look" = 1 ]; then
                        # agent-ask's: seen, still open (it waits for the
                        # phone, and takes a moved state as withdrawn).
                        cas_write "$win" "#{&&:#{==:#{@agent_state},needs-input},#{!=:#{@agent_ask_id},}}" \
                            "${aseen}set-option -w -t $win @agent_seen_at $tick_now" \
                            && state_moved=1
                    elif [ "$state" = needs-input ] && [ -n "${W_ASKBG[$win]:-}" ]; then
                        # ASKS WHILE WORK IS OUT (the indicator's section, A
                        # LOOK; clear-current's twin): seen, so it ends, in
                        # the state the window is really in - running while
                        # work is out or a turn runs over it, else idle.
                        ask_to=idle; ask_dk=""
                        [ -z "$aseen" ] || ask_dk=" ; set-option -w -t $win @agent_ask_open 1"
                        if [ -n "${W_WF[$win]:-}${W_BGOWN[$win]:-}" ] \
                           || [ "$("$AS_BIN" get "$win" --field turn.open 2>/dev/null)" = 1 ]; then
                            ask_to=running; ask_dk+=" ; set-option -uw -t $win @agent_detail_kind"
                        fi
                        cas_write "$win" "#{&&:#{==:#{@agent_state},needs-input},#{!=:#{@agent_ask_bg},}}" \
                            "${aseen}set-option -w -t $win @agent_state $ask_to ; set-option -w -t $win @agent_since '$tick_now $ask_to' ; set-option -w -t $win @agent_seen_at $tick_now ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_ask_bg$ask_dk" \
                            && [ "$state" = "$ask_to" ] && { changed=1; state_moved=1; }
                    elif [ "$state" = needs-input ] \
                        && [ "$("$AS_BIN" get "$win" --field show 2>/dev/null)" = working ]; then
                        # Answered already, its tool still running (Claude is
                        # busy again): clear-current's twin.
                        cas_write "$win" "#{&&:#{==:#{@agent_state},needs-input},#{==:#{@agent_ask_bg},}}" \
                            "set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running' ; set-option -w -t $win @agent_seen_at $tick_now ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_detail_kind" \
                            && [ "$state" = running ] && { changed=1; state_moved=1; }
                    elif [ "$state" = needs-input ]; then
                        # @agent_ask_from (the indicator's ASKER GATE) goes
                        # with the needs-input it described, as in set_state;
                        # so does @agent_ask_bg, whose line (if it was one)
                        # is seen now (aseen, above). @agent_prompt_nonce
                        # STAYS: the dialog is still up, only looked at.
                        cas_write "$win" "#{==:#{@agent_state},needs-input}" \
                            "${aseen}set-option -w -t $win @agent_state idle ; set-option -w -t $win @agent_pending $tick_now ; set-option -w -t $win @agent_seen_at $tick_now ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_ask_bg" \
                            && [ "$state" = idle ] && { changed=1; state_moved=1; }
                    else
                        cas_write "$win" "#{==:#{@agent_state},done}" \
                            "set-option -w -t $win @agent_state idle ; set-option -w -t $win @agent_seen_at $tick_now" \
                            && [ "$state" = idle ] && { changed=1; state_moved=1; }
                    fi
                fi ;;
        esac
        # ...and the attention state an agent-originated turn is holding for
        # its quiet restore (AGENT-ORIGINATED TURNS): seen the same way, so
        # the restore can't re-tint what Mack already looked at. Red is left
        # alone here too. Asks the front app only for a watched window.
        case "${W_PRIOR[$win]:-}" in
            done|needs-input)
                if viewed_now "$wac"; then
                    cas_write "$win" "#{==:#{@agent_prior_state},${W_PRIOR[$win]}}" \
                        "set-option -w -t $win @agent_prior_state idle ; set-option -w -t $win @agent_seen_at $tick_now" || true
                fi ;;
        esac
        has_agent=0; [ -n "$pid" ] && has_agent=1
        # BIRTH GRACE (see its note): a fresh mark with no agent yet holds the
        # window off the GC; the agent arriving retires the mark.
        born="${W_BORN[$win]:-}"
        birth_hold=0
        if [ -n "$born" ]; then
            if [ "$has_agent" = 1 ]; then
                tmux set-option -uw -t "$win" @agent_born 2>/dev/null
                born=""
            elif birth_fresh "$born"; then
                birth_hold=1
            fi
        fi
        # AGENT SLEEP (see its note): no agent on purpose, held off the GC.
        asleep_hold=0
        if [ "$has_agent" = 0 ] && [ -n "${W_ASLEEP[$win]:-}" ]; then
            birth_hold=1; asleep_hold=1
        elif [ "$has_agent" = 1 ] && [ -n "${W_ASLEEP[$win]:-}" ] && [ -n "$pid" ]; then
            asleep_woke "$win" "$pid" "${W_ASLEEP[$win]}" "$state"
        fi
        # NOT STARTED: a child that never began its turn 1 (startup_check).
        # Not a sleeping one: it started, and its viewer is no startup dialog.
        [ -z "${W_SPAWN[$win]:-}" ] || [ "$asleep_hold" = 1 ] || startup_check "$win" "$state" "$pending"
        # DELEGATED CHILDREN: a tab abby-delegate marked (@agent_parent) whose
        # claude has not started is held off the GC like a birth, for
        # KIDS_START_GRACE s from @agent_kid_since (the reconcile stamps it
        # the first time it sees the tab stateless - this very tick if the
        # read had none). Past that, a claude that never started is gone:
        # the GC below drops the mark, and the parent is not held for it.
        # A child born by agent-spawn is idle + @agent_born from its first
        # frame (targeted birth): idle and not started yet (kids_plan keeps
        # its @agent_kid_since exactly then) counts the same (A2).
        if [ "$has_agent" = 0 ] && [ -n "${W_KPAR[$win]:-}" ] \
           && { [ -z "$state" ] || { [ "$state" = idle ] && [ -n "${W_KSINCE[$win]:-}" ]; }; }; then
            ks="${W_KSINCE[$win]:-}"
            if ! [[ $ks =~ ^[0-9]{1,18}$ ]] || [ $((tick_now - 10#$ks)) -lt "$KIDS_START_GRACE" ]; then
                birth_hold=1
            fi
        fi
        # A leftover sidebar kind/detail is collectable exactly like a summary.
        # So is a leftover @agent_prior_state (AGENT-ORIGINATED TURNS).
        has_summary=0; [ -n "${W_SUM[$win]:-}${W_DET[$win]:-}${W_PRIOR[$win]:-}${W_PAUSED[$win]:-}${W_LIMIT[$win]:-}" ] && has_summary=1
        had_wf=0; [ -n "${W_WF[$win]:-}" ] && had_wf=1
        had_cua=0; [ -n "${W_CUA[$win]:-}" ] && had_cua=1

        # Background-workflow + computer-use detection (both need a live agent
        # and share the one pane→pid lookup; workflows are claude-only).
        wf=0
        cua=0
        bg_held=0
        if [ "$has_agent" = 1 ]; then
            # A workflow or a background subagent: one gear for both. The
            # subagent half goes through subagent_running's change gate.
            if [ -n "$pid" ] && { session_has_running_workflow "$pid" \
                                  || subagent_running "$pid"; }; then
                wf=1; any_workflow=1
            fi
            # A background task the ended turn is waiting on: gear on, and
            # bg_held keeps the un-stick below from idling the tab (see
            # BACKGROUND TASKS HOLD A TAB RUNNING).
            # Asked whatever wf says: a stale gear (the lib's verdict after a
            # crash and resume) must not stop a real task from holding.
            # Also asked for a raised ask (ASKS WHILE WORK IS OUT: needs-input
            # + @agent_ask_bg), so its gear - which a look reads as "the work
            # is still out" - stays true for a background task too.
            if { [ "$state" = running ] || { [ "$state" = needs-input ] && [ -n "${W_ASKBG[$win]:-}" ]; }; } \
               && [ -n "$pid" ] \
               && [ "${PID_KIND[$pid]:-}" = claude ]; then
                # Claude only: the session file and agent-bg-pending are
                # Claude's (codex, opencode, grok, copilot, agy never ask).
                st=""
                session_status "$pid"
                case "$st" in
                    idle|shell)
                        bg_task_pending "$pid" "$win" && { bg_held=1; wf=1; any_workflow=1; } ;;
                esac
            fi
            # GROK: a child subagent still out is the gear in any state and
            # holds a running tab against events.jsonl's turn_ended (GROK
            # SUBAGENTS HOLD A TAB TOO). Cached; no fork while nothing moves.
            if [ -n "$pid" ] && [ "${PID_KIND[$pid]:-}" = grok ] && grok_bg_pending "$pid"; then
                bg_held=1; wf=1; any_workflow=1
            fi
            # CODEX: a background terminal or a subagent still out (CODEX
            # BACKGROUND WORK HOLDS A TAB TOO), from the thread's rollout -
            # asked only of a window whose Stop was held for its own work
            # (@agent_bg_owner). A settled codex tab reads no extra rollout
            # tail; a live turn's is read every CB_RECHECK ticks for its
            # subagents (codex_turn_kids: the gear, never the hold).
            if [ -n "${W_BGOWN[$win]:-}" ] && [ -n "$pid" ] && [ "${PID_KIND[$pid]:-}" = codex ] \
               && [ -n "${W_ROLL[$win]:-}" ] \
               && codex_bg_cached "$win" "${W_ROLL[$win]}"; then
                bg_held=1; wf=1; any_workflow=1
            elif { [ "$state" = running ] || [ "$state" = needs-input ]; } \
               && [ -z "${W_BGOWN[$win]:-}" ] && [ -n "$pid" ] \
               && [ "${PID_KIND[$pid]:-}" = codex ] && [ -n "${W_ROLL[$win]:-}" ] \
               && codex_turn_kids "$win" "${W_ROLL[$win]}"; then
                wf=1; any_workflow=1
            fi
            # AGY: a Stop held `running` by fullyIdle false (its `done`
            # detail kept) lights the gear while its step store still has
            # something in flight (agy_status, cached; the release itself
            # is the reconcile's, below).
            if [ "$state" = running ] && [ -n "$pid" ] && [ "${PID_KIND[$pid]:-}" = agy ] \
               && [ "${W_DK[$win]:-}" = done ] && [ -n "${W_REC[$win]:-}" ]; then
                agy_status "$win" "${W_REC[$win]}"
                [ "$ag_st" = busy ] && { wf=1; any_workflow=1; }
            fi
            case "$cua_pids" in
                *" ${pid} "*) [ -n "$pid" ] && { cua=1; any_cua=1; } ;;
            esac
        else
            # NO AGENT PANE: hold both flags as they are until the GC below
            # collects the window (GC_TICKS agent-less ticks in a row), like
            # the state itself. tmux-thumbs (prefix+Space) swaps the agent
            # pane out for the seconds its picker is up; dropping the gear or
            # robot at once flickered it and, with the state idle, freed the
            # window's slot (AGENT SLOTS) - it came back with a new number.
            # Held flags keep pulsing (the blink child would otherwise freeze
            # them on one phase).
            wf=$had_wf; cua=$had_cua
            [ "$wf" = 1 ] && any_workflow=1
            [ "$cua" = 1 ] && any_cua=1
        fi
        # DELEGATED CHILDREN (KIDS): a parent with a busy live child is a
        # parent with work out, exactly like a background subagent: the gear
        # in any state, and a held `running` stays held (bg_held: the
        # un-stick below leaves it). Whether a held `running` was held FOR
        # the children is the indicator's @agent_kids_hold, stamped by the
        # Stop itself; the un-stick that fires once the last one is done
        # finishes such a turn as that Stop would have (done, below).
        # EXTERNAL SUBAGENTS: any live parent (KIDS_RUN/KIDS_PAUSE are per
        # subtree: an intermediate child is held for its grandchildren), and
        # PAUSED children hold it too - the gear stays, the turn stays out.
        k_run="${KIDS_RUN[$win]:-0}"; k_pause="${KIDS_PAUSE[$win]:-0}"
        if [ "$k_run" -gt 0 ] || [ "$k_pause" -gt 0 ]; then
            wf=1; any_workflow=1; bg_held=1
        fi
        # ALL KIDS PAUSED: nothing is written here. A Stop held for its
        # children (@agent_kids_hold) whose busy children are all paused
        # stays `running` (held: bg_held above), and agent-status's show
        # reads it `paused` (contract section 3, show rule 5; docs/agent-pause.md).
        # The PAUSED DRAIN that used to write raw `paused` over it is gone
        # (2026-12-05). A window a drain left `paused` (hold still set, no
        # pause flag of its own: nothing else writes that pair) goes back to
        # the held `running` once, so the KIDS release below can finish it.
        if [ "$state" = paused ] && [ -n "${W_KHOLD[$win]:-}" ] && [ -z "${W_PAUSED[$win]:-}" ]; then
            cas_write "$win" "#{&&:#{==:#{@agent_state},paused},#{&&:#{!=:#{@agent_kids_hold},},#{==:#{@agent_paused},}}}" \
                "set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running'" \
                && [ "$state" = running ] && { changed=1; state_moved=1; }
        fi
        if [ "$cua" = 1 ] && [ "$had_cua" = 0 ]; then
            tmux set-option -w -t "$win" @agent_cua 1 2>/dev/null && changed=1
        elif [ "$cua" = 0 ] && [ "$had_cua" = 1 ]; then
            tmux set-option -uw -t "$win" @agent_cua 2>/dev/null && changed=1
        fi
        if [ "$wf" = 1 ] && [ "$had_wf" = 0 ]; then
            tmux set-option -w -t "$win" @agent_workflow 1 2>/dev/null && changed=1
        elif [ "$wf" = 0 ] && [ "$had_wf" = 1 ]; then
            tmux set-option -uw -t "$win" @agent_workflow 2>/dev/null && changed=1
        fi

        # Un-stick a `running` tab whose session says it is idle (see
        # session_status). ONLY `running` is reconciled: the attention states
        # are "always asserted, discharged by focus" on purpose, and a session
        # sitting on an open permission gate also reads idle — clearing those
        # from here would silently drop live prompts, the one thing this
        # indicator must never do.
        #
        # HYSTERESIS, not a single reading. At turn start the hook and Claude's
        # own status write race, so one tick can legitimately see
        # state=running with a stale idle status. Acting on that would clear
        # the tab for the WHOLE turn — heartbeat re-arms running only from
        # running/needs-input, never from bare idle (a blocked Stop aside),
        # so nothing would put it back.
        # Three consecutive idle ticks costs 3s of latency on a fix for
        # a tab that was previously stuck for the rest of the session, and
        # makes the race require three impossible coincidences in a row.
        #
        # CODEX TURN ENDS, including needs-input. Esc on a codex approval
        # prompt, or Esc mid-turn, fires no hook either, so a codex tab sat
        # yellow (or pulsing) after the turn was gone. Its rollout says so: a
        # turn_aborted or task_complete whose own timestamp is AFTER the
        # window's stamp (cx_after) ended the turn this state belongs to. That
        # is the one ground truth that may clear needs-input: an open prompt is
        # still inside its turn, so it has no turn end after its stamp, and an
        # old turn end (before the stamp) is ignored. A turn end after the
        # stamp is written the way the indicator would have: task_complete is
        # its Stop (done, or idle while viewed_now; detail "done turn
        # finished", the Stop's own fallback text, since the reply itself would
        # need the indicator's jq sanitizer), turn_aborted its interrupt mode
        # (idle); both unset @agent_pending, and an abort unsets the detail as
        # SessionStart/clear_state do. One tmux call carries all of it plus the
        # @agent_since stamp. Codex agents only (PID_KIND, from the agent's
        # own comm, in both states), and the rollout is looked at only for a
        # window ALREADY running or needs-input - one bounded read when it
        # changes (codex_tail_cached), builtin -nt tests otherwise - and every
        # other window none. A running tab whose last turn end predates its
        # stamp, or whose agent is not codex, keeps the older rule (idle after
        # the streak, state only).
        #
        # OPENCODE: its plugin's status file (opencode_status) is the ground
        # truth, read the way Claude's session file is - `idle` for three
        # ticks in a row clears a stuck `running` to idle, state only (Esc
        # mid-turn, a missed session.idle, a plugin spawn that failed). Only
        # `running`: like Claude's, it is not trusted to clear needs-input.
        # An opencode pid never falls through to the Claude session file or a
        # (stale, earlier-codex) rollout.
        #
        # GROK: the same rule, its record read by grok_status (the last
        # turn_started/turn_ended in the session's events.jsonl, found through
        # active_sessions.json by pid). Only `running`, state only, three
        # ticks; never the Claude session file or a stale rollout either.
        # A child subagent still out (grok_bg_pending, bg_held) keeps the
        # tab running whatever events.jsonl says, as for Claude.
        #
        # COPILOT AND AGY: no per-pid status either; their session's own
        # store, which the indicator names in @agent_record, is read instead
        # (never the Claude session file or a stale codex rollout):
        #   COPILOT (copilot_tail on its events.jsonl): an `abort` (Esc
        #   mid-turn: agentStop is for a natural stop only) or a turn-ending
        #   `session.error` AFTER the state's stamp (cx_after) ends a running
        #   turn the way codex's turn_aborted does - the cx_full write, idle,
        #   detail dropped, three ticks; an abort also ends a needs-input
        #   (Esc on a permission prompt). Copilot's own failure hook usually
        #   got there first (failed / the limit mark): the write lands only
        #   over the state it read.
        #   AGY (agy_status on its conversation db): agy's Stop fires on every
        #   loop end, Esc included, so a plain running turn is never ended
        #   here. Two things the hooks cannot see: a step WAITING on a tool
        #   approval (agy has no permission event) raises needs-input with a
        #   `perm` detail, and a needs-input it raised goes back to running
        #   once no step waits (agy_act, two ticks each way); and a Stop with
        #   fullyIdle false (held `running`, its `done` detail kept) is
        #   released to idle once nothing is in flight, the bg-pending
        #   release's rule (three ticks).
        fin=""        # the state this agent's own record says, if it disagrees
        cx_full=0     # 1 = a codex turn end after the stamp: the full write
        cx_lim=0      # 1 = that turn end was a usage limit (RATE-LIMITED AGENTS)
        cx_err=0      # 1 = a done/idle codex window whose turn ended on an error
        cx_resume=0   # 1 = a done/idle codex window whose turn goes on (cx_cont)
        agy_act=""    # raise | clear: an agy approval wait (AGY'S STEP STORE),
                      # or a codex question (CODEX QUESTIONS, ask_dk ask)
        ask_dk=perm   # the detail kind agy_act raises / clears
        if [ "$has_agent" = 1 ]; then
            case "$state" in
                running)
                    st=""
                    if [ "${PID_KIND[$pid]:-}" = opencode ]; then
                        opencode_status "$pid"                      # opencode
                    elif [ "${PID_KIND[$pid]:-}" = grok ]; then
                        grok_status "$pid" "$win"                   # grok
                    elif [ "${PID_KIND[$pid]:-}" = copilot ]; then
                        case "${W_REC[$win]:-}" in
                            */session-state/*/events.jsonl)
                                codex_tail_cached "$win" "${W_REC[$win]}" copilot_tail
                                case "$cx_mark" in
                                    aborted|errored) cx_after && { cx_full=1; cx_mark=aborted; } ;;
                                esac ;;
                        esac
                    elif [ "${PID_KIND[$pid]:-}" = agy ]; then
                        if [ -n "${W_REC[$win]:-}" ]; then
                            agy_status "$win" "${W_REC[$win]}"
                            # A held Stop (its `done` detail): released when
                            # nothing is in flight, or once it has been held
                            # AGY_HOLD_MAX s (from the first tick that saw it
                            # held: every still-out is bounded twice, the
                            # server rule being the other bound).
                            if [ "${W_DK[$win]:-}" = done ]; then
                                [ -n "${AG_HOLD[$win]:-}" ] || AG_HOLD[$win]=$tick_now
                                [ "$ag_st" != busy ] || [ $((tick_now - AG_HOLD[$win])) -lt "$AGY_HOLD_MAX" ] \
                                    || ag_st=idle
                            else
                                unset 'AG_HOLD[$win]'
                            fi
                            case "$ag_st" in
                                waiting) agy_act=raise ;;
                                idle) [ "${W_DK[$win]:-}" = done ] && st=idle ;;
                            esac
                        fi
                    else
                        [ -n "$pid" ] && session_status "$pid"      # claude
                    fi
                    if [ -z "$st" ] && [ -n "${W_ROLL[$win]:-}" ] \
                       && [ "${PID_KIND[$pid]:-}" != opencode ] \
                       && [ "${PID_KIND[$pid]:-}" != grok ] \
                       && [ "${PID_KIND[$pid]:-}" != copilot ] \
                       && [ "${PID_KIND[$pid]:-}" != agy ]; then       # codex
                        codex_tail_cached "$win" "${W_ROLL[$win]}"
                        # The full turn-end write is for a CODEX agent only: a
                        # claude window with no session file and a stale
                        # rollout path (left by an earlier codex in the pane)
                        # keeps the older rule - idle, state only - never a
                        # codex "done" it did not have.
                        case "$cx_mark" in
                            ask)
                                # CODEX QUESTIONS: an open request_user_input
                                # is Mack's to answer - needs-input with an
                                # `ask` detail (its first question), raised as
                                # an agy approval wait is (two ticks, not
                                # while he is looking at the tab).
                                if [ "${PID_KIND[$pid]:-}" = codex ]; then
                                    agy_act=raise; ask_dk=ask; ag_txt="${cx_txt:-question}"
                                fi ;;
                            complete|aborted|limit|error)
                                if [ "$cx_mark" = complete ] \
                                   && [ -n "${W_KHOLD[$win]:-}${W_BGOWN[$win]:-}" ]; then
                                    # (CODEX BACKGROUND WORK: a Stop held for
                                    # its own terminals/subagents is the same:
                                    # @agent_bg_owner; its release, the KIDS
                                    # branch below, finishes it done.)
                                    # A codex PARENT's Stop held for its
                                    # children (EXTERNAL SUBAGENTS): its own
                                    # task_complete is that Stop, not the end
                                    # of the hold - the idle rule (bg_held
                                    # keeps it while they run; the KIDS
                                    # release finishes it).
                                    st=idle
                                elif [ "${PID_KIND[$pid]:-}" = codex ] && cx_after; then
                                    cx_full=1
                                    [ "$cx_mark" = limit ] && cx_lim=1
                                else
                                    st=idle
                                fi ;;
                        esac
                    fi
                    # "shell" is Claude Code's at-the-prompt status now (seen
                    # on every idle session, 2.1.278-2.1.284, 2026-09-29) -
                    # checking for "idle" alone left a tab that missed its Stop
                    # pinned at running. "waiting" (a gate on screen) and
                    # "busy" still never qualify.
                    case "$st" in idle|shell) [ "$bg_held" = 1 ] || fin=idle ;; esac
                    ;;
                needs-input)
                    if [ "${PID_KIND[$pid]:-}" = codex ] && [ -n "${W_ROLL[$win]:-}" ]; then
                        codex_tail_cached "$win" "${W_ROLL[$win]}"
                        # A ROUTED SUBAGENT'S GATE (CODEX SUBAGENTS ON THE
                        # PARENT'S TAB: @agent_ask_from is a child thread):
                        # the parent's turn ending while the child's prompt
                        # waits is not this gate's end - the indicator's Stop
                        # held it (sd_hold), and only the child's answer or
                        # its end clears it. Not finished here. (An Esc,
                        # turn_aborted, is Mack at the tab: it still ends it.)
                        # ...while that child is still out: its thread among
                        # codex_bg_scan's live children (a child that ended
                        # or failed, its own rollout closed, frees the gate;
                        # re-asked every CB_RECHECK ticks, kidgate_live).
                        cx_kidgate=0
                        case "${W_ASKFROM[$win]:-}" in
                            ''|main) ;;
                            *) case "$cx_mark" in
                                   complete|error) kidgate_live "$win" "${W_ROLL[$win]}" "${W_ASKFROM[$win]}" && cx_kidgate=1 ;;
                               esac ;;
                        esac
                        case "$cx_mark" in
                            complete|error) [ "$cx_kidgate" = 1 ] || { cx_after && cx_full=1; } ;;
                            aborted) cx_after && cx_full=1 ;;
                            limit) cx_after && cx_lim=1 ;;
                            started)
                                # CODEX QUESTIONS: the question this window
                                # raised (its `ask` detail; not a raised
                                # ask's, @agent_ask_bg) was answered and the
                                # turn goes on: back to running.
                                if [ "${W_DK[$win]:-}" = ask ] && [ -z "${W_ASKBG[$win]:-}" ]; then
                                    agy_act=clear; ask_dk=ask
                                fi ;;
                        esac
                    elif [ "${PID_KIND[$pid]:-}" = copilot ]; then
                        case "${W_REC[$win]:-}" in
                            */session-state/*/events.jsonl)
                                codex_tail_cached "$win" "${W_REC[$win]}" copilot_tail
                                [ "$cx_mark" = aborted ] && cx_after && cx_full=1 ;;
                        esac
                    elif [ "${PID_KIND[$pid]:-}" = agy ] && [ "${W_DK[$win]:-}" = perm ] \
                         && [ -n "${W_REC[$win]:-}" ]; then
                        agy_status "$win" "${W_REC[$win]}"
                        case "$ag_st" in busy|idle) agy_act=clear ;; esac
                    fi
                    ;;
                done|idle)
                    # A usage limit whose turn codex's own Stop hook already
                    # painted (done, or idle while viewed) in the same breath:
                    # see cx_recent. Only a codex window with a rollout whose
                    # stamp describes this state and is under
                    # LIMIT_FRESH_STAMP s old (the Stop that just landed), so
                    # a SETTLED done/idle window reads no rollout at all; a
                    # cached look (builtin -nt) unless the file moved.
                    # The same look finds a failed turn the Stop painted
                    # done (an `error` task_complete written after the hook
                    # ran: failed, cx_err) and a turn that goes on after a
                    # blocked Stop (A CODEX BLOCKED STOP: running, cx_resume;
                    # one still writing past this window is caught by the
                    # indicator's heartbeat at its next tool call).
                    cx_e="${since%% *}"
                    if [ "${PID_KIND[$pid]:-}" = codex ] && [ -n "${W_ROLL[$win]:-}" ] \
                       && [ "${since#* }" = "$state" ] && [[ $cx_e =~ ^[0-9]{1,12}$ ]] \
                       && [ $((tick_now - 10#$cx_e)) -le "$LIMIT_FRESH_STAMP" ]; then
                        codex_tail_cached "$win" "${W_ROLL[$win]}"
                        case "$cx_mark" in
                            limit) cx_recent && cx_lim=1 ;;
                            error) cx_recent && cx_err=1 ;;
                            started|ask) [ -z "${W_PAUSED[$win]:-}" ] && cx_cont && cx_resume=1 ;;
                        esac
                    fi
                    ;;
            esac
            if [ "$cx_lim" = 1 ]; then
                # RATE-LIMITED AGENTS: marked at once (the rollout's verdict is
                # final, no hysteresis), and nothing else ends this turn.
                # If the rollout does not parse as a limit after all (rc 2),
                # it is ended as the plain `complete` it also is, so the turn
                # can never wedge at running.
                cx_full=0
                cx_rc=0
                codex_limit_mark "$win" "$state" "${W_ROLL[$win]}" || cx_rc=$?
                if [ "$cx_rc" = 0 ]; then
                    changed=1; state_moved=1
                elif [ "$cx_rc" = 2 ]; then
                    case "$state" in
                        running|needs-input) cx_full=1; cx_mark=complete; fin=done ;;
                    esac
                fi
            elif [ "$cx_full" = 1 ]; then
                fin=idle
                [ "$cx_mark" = complete ] && fin=done
                # A turn that ended on an error (codex_tail's "error": a
                # task_complete with an `error` object) failed: red, with the
                # error's text, as Claude's StopFailure.
                [ "$cx_mark" = error ] && fin=failed
                # EXTERNAL SUBAGENTS: codex has no failure hook, so an
                # agent-spawn (or delegated) CODEX child's aborted turn - Esc,
                # or the error that ends a turn - is its failure, best effort:
                # the parent then hears of it (its ask, a failed result).
                if [ "$cx_mark" = aborted ] && [ "${PID_KIND[$pid]:-}" = codex ] \
                   && [ -n "${W_SPAWN[$win]:-}${W_KCHILD[$win]:-}" ]; then
                    fin=failed
                fi
            elif [ "$cx_err" = 1 ]; then
                # A FAILED CODEX TURN its Stop painted done/idle (see the
                # done|idle look): failed at once, the error's own text, the
                # turn end's verdict `failed` (the indicator's failed path:
                # loud, prior and holds dropped, a child's result ready).
                codex_limit_parse "${W_ROLL[$win]}" "$tick_now"
                # Once per turn: a failure already recorded for this turn
                # (the indicator's Stop, or an earlier tick, then Mack
                # looked and the tab went idle with a fresh stamp) is not
                # written, and paged, again.
                cx_te="${W_TEND[$win]:-}"; cx_te="${cx_te#* }"
                if [ "$CL_ERR" = 1 ] && [ "$cx_te" != "$CL_TID failed" ]; then
                    limit_end_cmd "$win"
                    cx_cmd="set-option -w -t $win @agent_state failed ; set-option -w -t $win @agent_since '$tick_now failed'"
                    for o in @agent_pending @agent_held_detail @agent_kids_hold @agent_ask_from @agent_ask_bg \
                             @agent_prompt_nonce @agent_prompt_input_hash @agent_prompt_open \
                             @agent_prior_state @agent_prior_since @agent_prior_detail_kind @agent_prior_detail; do
                        cx_cmd+=" ; set-option -uw -t $win $o"
                    done
                    cx_cmd+=" ; set-option -w -t $win @agent_detail_kind fail ; set-option -w -t $win @agent_detail '${CL_ETXT:-turn failed}'"
                    cx_cmd+=" ; set-option -w -t $win @agent_turn_result '$CL_TID loud' ; set-option -w -t $win @agent_turn_end '$tick_now $CL_TID failed'"
                    [ -z "${W_SPAWN[$win]:-}" ] || cx_cmd+=" ; set-option -w -t $win @agent_spawn_result ready"
                    cx_cmd+="$lim_cmd"
                    cas_was="$state"
                    fail_claim "$win" "$CL_TID"
                    cas_write "$win" "#{&&:#{==:#{@agent_state},$cas_was},$fc_cond}" "$cx_cmd$fc_cmd" \
                        && [ "$state" != "$cas_was" ] && { changed=1; state_moved=1; spawn_wake "$win"; }
                fi
            elif [ "$cx_resume" = 1 ] && [ -z "${W_PEND[$win]:-}" ]; then
                # A CODEX BLOCKED STOP (cx_cont): the turn goes on, so the
                # tab is running again - the indicator's heartbeat rule for
                # Claude's: the blocked Stop's turn end and a child's `ready`
                # are taken back, so the real Stop of the same turn is the
                # one that counts. Only over the state it was read as, and
                # never over idle + @agent_pending (a gate Mack focused: its
                # answer is the heartbeat's to re-arm, pending consumed).
                # A QUIET turn (`@agent_turn_result "<id> quiet …"`): its
                # Stop restored the prior; save it again, as the
                # heartbeat's prior_save does, so the real Stop restores it
                # once more - copied tmux-side (-F, no user text spliced),
                # in the same list. Idle after a paused quiet end keeps the
                # prior it has (or idle, none).
                cx_tr=$(tmux display-message -p -t "$win" '#{@agent_turn_result}' 2>/dev/null || true)
                cx_pc=""
                case "$cx_tr" in
                    *" quiet "*)
                        if [ "$state" = idle ] && [[ $cx_tr == *" paused" ]]; then
                            [ -n "${W_PRIOR[$win]:-}" ] || cx_pc="set-option -w -t $win @agent_prior_state idle ; set-option -uw -t $win @agent_prior_since ; set-option -uw -t $win @agent_prior_detail_kind ; set-option -uw -t $win @agent_prior_detail ; "
                        else
                            cx_pc="set-option -F -w -t $win @agent_prior_state '#{@agent_state}' ; set-option -F -w -t $win @agent_prior_since '#{@agent_since}' ; set-option -F -w -t $win @agent_prior_detail_kind '#{@agent_detail_kind}' ; set-option -F -w -t $win @agent_prior_detail '#{@agent_detail}' ; "
                        fi ;;
                esac
                cas_was="$state"
                cas_write "$win" "#{&&:#{==:#{@agent_state},$cas_was},#{==:#{@agent_pending},}}" \
                    "${cx_pc}set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running' ; set-option -uw -t $win @agent_turn_end ; set-option -uw -t $win @agent_turn_next ; set-option -uw -t $win @agent_spawn_result" \
                    && [ "$state" != "$cas_was" ] && { changed=1; state_moved=1; }
            fi
        fi
        if [ -n "$fin" ]; then
            n=0
            for kv in $idle_streak; do
                case "$kv" in "${win}="*) n="${kv#*=}"; break ;; esac
            done
            n=$((n + 1))
            if [ "$n" -ge 3 ]; then
                # RATE-LIMITED AGENTS: whatever this turn end writes, it is an
                # outcome, and any outcome but a rate limit ends the limit
                # (and the limit's own pause flag): lim_cmd rides in its write.
                limit_end_cmd "$win"
                if [ -n "${W_PAUSED[$win]:-}" ]; then
                    # PAUSED (docs/agent-pause.md, "The paused state"): this
                    # turn end - its background work drained, Esc, a missed
                    # Stop, a codex turn end - is `paused`, never idle, done
                    # or a restore. A saved prior stays for after the resume
                    # (the indicator's prior_save keeps it); nobody's work is
                    # out any more. One call. The flag was read at the tick's
                    # start; agent-pause.py may have cleared it for a resume
                    # since (flag off + paused -> idle, in one call), so the
                    # SAME command list re-checks it and lands on idle if it
                    # is gone - what that resume would have made of it. And
                    # the whole list lands only over the state this was
                    # decided from (CONDITIONAL WRITES, 2026-10-22): a gate
                    # that just landed keeps its yellow, since and pending.
                    pause_finish "$win" "$state"
                    fin="$state"
                elif [ -n "${W_PRIOR[$win]:-}" ] && ! { [ "$cx_full" = 1 ] && [ "$cx_mark" = error ]; }; then
                    # An agent-originated turn ended here (its work drained, Esc,
                    # a missed Stop, a codex turn end): restore, never tint.
                    # (Not a codex error: a failure is never quiet, as the
                    # indicator's failed path drops the prior.)
                    if prior_restore "$win" "$wac" "$state"; then
                        changed=1; state_moved=1; since="$r_since"; fin="$r_state"
                        W_PRIOR[$win]=""
                    else
                        fin="$state"   # nothing written: the window is as read
                    fi
                elif [ "$cx_full" = 1 ]; then
                    # The Stop path's viewing_now: a finish the user is
                    # looking at is not tinted. Nor a live CHILD's, ever
                    # (KIDS: its parent is the one that finishes).
                    cx_seen=0
                    [ "$fin" = done ] && { [ -n "${W_KCHILD[$win]:-}" ] || viewed_now "$wac"; } \
                        && { fin=idle; cx_seen=1; }
                    cx_cmd="set-option -w -t $win @agent_state $fin ; set-option -w -t $win @agent_since '$tick_now $fin' ; set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_ask_bg ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -uw -t $win @agent_prompt_open"
                    [ "$cx_seen" = 1 ] && cx_cmd+=" ; set-option -w -t $win @agent_seen_at $tick_now"
                    if [ "$cx_mark" = complete ]; then
                        cx_cmd+=" ; set-option -w -t $win @agent_detail_kind done ; set-option -w -t $win @agent_detail 'turn finished'"
                    elif [ "$cx_mark" = error ]; then
                        # Its text from the one extractor (agent-core-lib's
                        # codex_limit_parse), held to a quote-free charset.
                        codex_limit_parse "${W_ROLL[$win]}" "$tick_now"
                        cx_cmd+=" ; set-option -w -t $win @agent_detail_kind fail ; set-option -w -t $win @agent_detail '${CL_ETXT:-turn failed}'"
                        for o in @agent_prior_state @agent_prior_since @agent_prior_detail_kind @agent_prior_detail; do
                            cx_cmd+=" ; set-option -uw -t $win $o"
                        done
                    elif [ "$fin" = failed ]; then
                        cx_cmd+=" ; set-option -w -t $win @agent_detail_kind fail ; set-option -w -t $win @agent_detail 'turn aborted'"
                    else
                        cx_cmd+=" ; set-option -uw -t $win @agent_detail_kind ; set-option -uw -t $win @agent_detail"
                    fi
                    cx_cmd+="$lim_cmd"
                    if [ "$fin" = failed ]; then turn_end_cmd "$win" failed; else turn_end_cmd "$win" loud; fi
                    if [ "$cx_mark" = error ] && [ "${CL_TID:--}" != - ]; then
                        # A FAILED TURN IS PAGED ONCE (2026-12-14): this
                        # turn end names the failed turn, as the indicator's
                        # does, so codex's own Stop for it - which often
                        # lands after this - finds it recorded and writes
                        # nothing (the indicator's cx_failed check), and the
                        # done|idle look skips it (cx_err's check).
                        te_cmd=" ; set-option -w -t $win @agent_turn_result '$CL_TID loud' ; set-option -w -t $win @agent_turn_end '$tick_now $CL_TID failed'"
                        [ -z "${W_SPAWN[$win]:-}" ] || te_cmd+=" ; set-option -w -t $win @agent_spawn_result ready"
                    fi
                    cx_cmd+="$te_cmd"
                    # CONDITIONAL WRITES: only over the state this was decided from
                    # (and a failure only while its turn is unclaimed, fail_claim).
                    cas_was="$state"
                    fc_cond=1; fc_cmd=""
                    [ "$cx_mark" != error ] || fail_claim "$win" "${CL_TID:--}"
                    cas_write "$win" "#{&&:#{==:#{@agent_state},$cas_was},$fc_cond}" "$cx_cmd$fc_cmd" \
                        && [ "$state" != "$cas_was" ] && { changed=1; state_moved=1; spawn_wake "$win"; }
                    fin="$state"
                elif [ "$state" = running ] \
                     && { [ -n "${W_KHOLD[$win]:-}" ] \
                          || { [ "${W_BGOWN[$win]:-}" = user ] && [ "${PID_KIND[$pid]:-}" = codex ]; }; }; then
                    # CODEX BACKGROUND WORK: a codex Stop held for its own
                    # terminals/subagents finishes here too, `done`, once
                    # they are all gone - codex starts no wake-up turn when
                    # a terminal exits or a child ends (a Claude task's
                    # notification does), so this release IS the turn's end.
                    # (Mack's turn only: an agent-started one's, owner
                    # `agent`, releases as below, quietly.)
                    # DELEGATED CHILDREN (KIDS): the Stop was held `running`
                    # for live children (its reply already written as the
                    # `done` detail) and the last one has stopped: the turn
                    # finishes now, as that Stop would have with nothing out -
                    # done, or idle and seen while Mack is looking at it -
                    # and nobody's work is out any more (@agent_bg_owner).
                    # The gear went with the children above. Same
                    # CONDITIONAL WRITE as the release below (kids_finish;
                    # an intermediate CHILD finishes seen).
                    kids_finish "$win" "$wac" running
                    fin="$state"
                else
                    # The bg-pending release lands here (and in prior_restore):
                    # no background work is out any more, so nobody owns any
                    # (@agent_bg_owner, AGENT-ORIGINATED TURNS). Same call,
                    # and only over the `running` it was decided from
                    # (CONDITIONAL WRITES) - never over a gate that just landed.
                    turn_end_cmd "$win" loud   # EXTERNAL SUBAGENTS
                    cas_write "$win" "#{==:#{@agent_state},running}" \
                        "set-option -w -t $win @agent_state idle ; set-option -uw -t $win @agent_bg_owner ; set-option -uw -t $win @agent_kids_hold$lim_cmd$te_cmd" \
                        && [ "$state" = idle ] && { changed=1; state_moved=1; spawn_wake "$win"; }
                    fin="$state"
                fi
                state=$fin
            else
                idle_streak_next="${idle_streak_next}${win}=${n} "
            fi
        fi

        # AGY APPROVAL WAITS (AGY'S STEP STORE): a WAITING step raises
        # needs-input over the `running` it was read from, with a `perm`
        # detail (its toolSummary, else "tool approval") and the main agent
        # as the asker (only its own next tool call re-arms, as for a
        # Notification gate); a needs-input with a perm detail and no step
        # waiting any more (approved and running, or denied) goes back to
        # running, as the heartbeat would once the tool ends. Two consecutive
        # ticks either way (a wait that clears inside one tick is no wait),
        # each write conditional on the state it was decided from. Not raised
        # while Mack is looking at the tab (viewed_now): he is at the prompt,
        # and the seen-it discharge would only turn the yellow into idle +
        # pending a tick later; it stays running, and a look away raises it.
        # The detail rides in the command string, so ag_txt is held
        # (agy_status) to letters, digits, space and ._/:@=+,()- - no quote,
        # `#`, `;`, `$`, `\` or brace can reach tmux's parser.
        #   CODEX QUESTIONS (2026-12-14) ride the same two-tick raise/clear:
        # an open request_user_input in the rollout (codex_tail's "ask") is
        # a needs-input with an `ask` detail (ask_dk; its first question,
        # codex_tail's clean() charset, the same as ag_txt's) and asker main,
        # so the answer's own tool event re-arms it as a Claude
        # AskUserQuestion's does; the turn going on without one (started,
        # no question open) clears it. Codex fires no PermissionRequest for
        # a question, so this is the only way it reaches the tab.
        [ "$agy_act" = raise ] && viewed_now "$wac" && agy_act=""
        if [ -n "$agy_act" ]; then
            n=0
            for kv in $ag_streak; do
                case "$kv" in "${win}=${agy_act}="*) n="${kv##*=}"; break ;; esac
            done
            n=$((n + 1))
            if [ "$n" -ge 2 ]; then
                if [ "$agy_act" = raise ]; then
                    ag_d="${ag_txt:-tool approval}"
                    # No hook raised this one, so its nonce is minted here
                    # (PROMPT CORE); no input is known: its text is hashed.
                    prompt_add "$win" "main~w$(printf '%s' "$ag_d" | prompt_sha)"
                    pa_s=""
                    for o in "${PA[@]}"; do
                        case "$o" in
                            ';') pa_s+=" ;" ;;
                            *[\ \#]*) pa_s+=" \"$o\"" ;;
                            *) pa_s+=" $o" ;;
                        esac
                    done
                    cas_write "$win" "#{==:#{@agent_state},running}" \
                        "set-option -w -t $win @agent_state needs-input ; set-option -w -t $win @agent_since '$tick_now needs-input' ; set-option -w -t $win @agent_detail_kind $ask_dk ; set-option -w -t $win @agent_detail '$ag_d' ; set-option -w -t $win @agent_ask_from main ; set-option -uw -t $win @agent_ask_bg ;$pa_s" \
                        && [ "$state" = needs-input ] && { changed=1; state_moved=1; }
                else
                    cas_write "$win" "#{&&:#{==:#{@agent_state},needs-input},#{==:#{@agent_detail_kind},$ask_dk}}" \
                        "set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running' ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_ask_bg ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash ; set-option -uw -t $win @agent_prompt_open" \
                        && [ "$state" = running ] && { changed=1; state_moved=1; }
                fi
            else
                ag_streak_next="${ag_streak_next}${win}=${agy_act}=${n} "
            fi
        fi

        if [ "$has_agent" = 1 ] && [ -z "$state" ]; then
            # The seed never lands over a first hook's state (CONDITIONAL
            # WRITES); state is whatever the window holds after it.
            cas_write "$win" "#{==:#{@agent_state},}" "set-option -w -t $win @agent_state idle" \
                && [ "$state" = idle ] && { changed=1; state_moved=1; }
        elif [ "$has_agent" = 0 ] && [ "$birth_hold" = 0 ] \
             && { [ -n "$state" ] || [ "$has_summary" = 1 ] \
                  || [ "$wf$cua" != 00 ] || [ -n "$born" ] || [ -n "${W_KPAR[$win]:-}" ]; }; then
            # The held @agent_workflow / @agent_cua (see NO AGENT PANE above)
            # ride this streak too and go with the rest, as does an expired
            # birth mark (BIRTH GRACE).
            n=0
            for kv in $gc_streak; do
                case "$kv" in "${win}="*) n="${kv#*=}"; break ;; esac
            done
            n=$((n + 1))
            if [ "$n" -ge "$GC_TICKS" ]; then
                if [ "$wf$cua" != 00 ]; then
                    tmux set-option -uw -t "$win" @agent_workflow \; \
                         set-option -uw -t "$win" @agent_cua 2>/dev/null
                    wf=0; cua=0
                fi
                tmux set-option -uw -t "$win" @agent_state 2>/dev/null
                tmux set-option -uw -t "$win" @agent_summary 2>/dev/null
                tmux set-option -uw -t "$win" @agent_summary_cond 2>/dev/null
                # The condenser's paint() matches its key against this one, as
                # clear_state's unset makes it: left set, a worker still
                # running for the dead agent painted its title on the shell.
                tmux set-option -uw -t "$win" @agent_summary_key 2>/dev/null
                tmux set-option -uw -t "$win" @agent_pending 2>/dev/null
                tmux set-option -uw -t "$win" @agent_rollout \; \
                     set-option -uw -t "$win" @agent_record 2>/dev/null
                tmux set-option -uw -t "$win" @agent_session_id 2>/dev/null
                tmux set-option -uw -t "$win" @agent_owner_token 2>/dev/null
                tmux set-option -uw -t "$win" @agent_kind \; \
                     set-option -uw -t "$win" @agent_harness \; \
                     set-option -uw -t "$win" @agent_detail_kind \; \
                     set-option -uw -t "$win" @agent_detail \; \
                     set-option -uw -t "$win" @agent_born \; \
                     set-option -uw -t "$win" @agent_ask_from \; \
                     set-option -uw -t "$win" @agent_ask_bg \; \
                     set-option -uw -t "$win" @agent_prompt_nonce \; \
                     set-option -uw -t "$win" @agent_prompt_input_hash \; \
                     set-option -uw -t "$win" @agent_prompt_open \; \
                     set-option -uw -t "$win" @agent_ask_seen \; \
                     set-option -uw -t "$win" @agent_ask_open \; \
                     set-option -uw -t "$win" @agent_held_detail 2>/dev/null
                # The agent-origin bookkeeping goes with the session (one
                # call), as clear_state drops it.
                gc_cmd=()
                for o in "${ORIGIN_OPTS[@]}"; do
                    gc_cmd+=(${gc_cmd[0]+\;} set-option -uw -t "$win" "$o")
                done
                # DELEGATED CHILDREN: abby-delegate's mark belonged to the
                # claude that is gone; an agent Mack starts here next is
                # nobody's child (the next reconcile drops @agent_child).
                gc_cmd+=(\; set-option -uw -t "$win" @agent_parent \; set-option -uw -t "$win" @agent_parent_pane
                         \; set-option -uw -t "$win" @agent_kid_since)
                # EXTERNAL SUBAGENTS: agent-spawn's identity and an ex-child's
                # orphan label go too (the registry keeps the record). A
                # PARENT collected here has no state now: the next plans
                # orphan its children after KIDS_ORPHAN_GRACE (kids_plan).
                gc_cmd+=(\; set-option -uw -t "$win" @agent_kid_orphan \; set-option -uw -t "$win" @agent_kid_orphan_at
                         \; set-option -uw -t "$win" @agent_kid_startup
                         \; set-option -uw -t "$win" @agent_spawn_id
                         \; set-option -uw -t "$win" @agent_spawn_task \; set-option -uw -t "$win" @agent_spawn_mode)
                tmux "${gc_cmd[@]}" 2>/dev/null
                # A discharge, as clear_state's: the stamp outlives the unsets.
                if [ -n "$state" ]; then
                    tmux set-option -w -t "$win" @agent_seen_at "$tick_now" 2>/dev/null
                    state_moved=1
                fi
                changed=1
                state=""; pending=""
            else
                gc_streak_next="${gc_streak_next}${win}=${n} "
            fi
        fi

        [ "$state" = running ] && blink_active=1

        # @agent_since = "<epoch> <state>": when this window's state last
        # changed (the roster's elapsed column and the jump order read it).
        # The hook's set_state stamps its own transitions at write time (a
        # tick has taken 4-6s, so a done->running->done inside one tick would
        # otherwise keep the old stamp) and clear_state unsets it. This is
        # the BACKSTOP for everyone else: the seen-it discharge, the
        # stuck-running reconcile, the idle seed and the GC all change state,
        # and this one comparison against the stored value sees every one of
        # them within a tick (a hook stamp that already matches the live
        # state is left alone). It is
        # compared with what is STORED, not with last tick's memory, so a
        # `prefix r` or an ensure_watcher respawn neither restamps every
        # window nor loses a change made while no watcher was running. Up to
        # POLL_SECONDS late, which an elapsed column can't show anyway. Not a
        # rendered option, so it never sets `changed`.
        #
        # @agent_kind for a window whose agent has fired no hook yet. Codex's
        # first hook (SessionStart) waits for the first PROMPT, so a freshly
        # launched codex sat seeded `idle` with no kind - no ⬢ glyph in the
        # sidebar or menu - until then. The agent's own comm (PID_KIND) says
        # which it is, so a live agent window with no kind gets it here, riding
        # in the stamp's call: the idle seed always stamps, so a fresh window
        # pays no extra fork; a held state with no kind (rare: a seed from
        # before this existed) pays one call, once. A kind already set - always
        # by a hook - is never overwritten, and none is written without a live
        # agent, so the GC (which unsets it with the state) never races this.
        kind_cmd=()
        if [ -n "$state" ] && [ "$has_agent" = 1 ] && [ -z "${W_AK[$win]:-}" ] \
           && [ -n "${PID_KIND[$pid]:-}" ]; then
            kind_cmd=(set-option -w -t "$win" @agent_kind "${PID_KIND[$pid]}")
        fi
        if [ -z "$state" ]; then
            [ -n "$since" ] && tmux set-option -uw -t "$win" @agent_since 2>/dev/null
        elif [ "${since#* }" != "$state" ]; then
            tmux set-option -w -t "$win" @agent_since "$tick_now $state" \
                ${kind_cmd[0]+\;} "${kind_cmd[@]}" 2>/dev/null
        elif [ "${#kind_cmd[@]}" -gt 0 ]; then
            tmux "${kind_cmd[@]}" 2>/dev/null
        fi
        # EXPIRED PENDING. idle + @agent_pending holds the window's slot only
        # while the stamp is an epoch no older than SLOT_PENDING_TTL (600 s):
        # an approval answered with No/Esc fires no resume hook, so nothing
        # else would ever clear it. Past that (or junk) it is unset here,
        # once - it must not linger for the heartbeat's own 3600 s gate, which
        # it now never reaches. (A junk stamp's unset is not atomic with a
        # hook; an epoch's is, below.)
        #   A TURN STILL GOING (2026-10-22). The stamp also outlives a YES:
        # the approved tool - a 12-minute build - fires its PostToolUse only
        # when it finishes, so the heartbeat that would re-arm finds bare idle
        # and the rest of the turn read idle (no pulse, slot released) until
        # its Stop. So an expiring stamp whose agent's own record says busy
        # (Claude's session file, the OpenCode plugin's status, grok's
        # events.jsonl; codex has no
        # such record) becomes `running` instead, the way the heartbeat would
        # have made it; a turn that is over idles it again through the stuck-
        # running reconcile above. Both writes are conditional on the window
        # still holding this idle and this stamp (CONDITIONAL WRITES).
        #   A DIALOG STILL UP (2026-12-22): the ask is Mack's however long he
        # takes, so its stamp is RENEWED, never expired: once it is half its
        # life old, so no reader (they all count the 600 s themselves) sees
        # it lapse first. Only on Claude's own `waiting`: any other status is
        # no dialog, and an unknown one (no session file found) is bounded by
        # the plain expiry, or a dismissed dialog would ask for good. The
        # other harnesses have no such word and keep that expiry too.
        #   A DIALOG GONE. Claude's session file says `waiting` while one is
        # up: an open gate (PROMPT CORE) with any other status for two ticks
        # running is over, whatever hook never said so (No, Esc, a long
        # allowed tool), and its nonce goes, long before the stamp. Counted
        # per GATE, by its nonce, and only from a tick it was already listed
        # in and older than: a gate minted since has not been seen gone, and
        # stays. The status can also lag a new dialog (its hooks run first),
        # so it counts only for a gate that has been up at a `waiting` since
        # its mint (GATE_UP) or is GATE_SHOWN s old. An UNKNOWN status proves
        # nothing by itself: then only a gate SLOT_PENDING_TTL s old goes, and
        # not from a needs-input, which Mack has yet to look at. The @agent_prompt_*
        # options only; the stamp keeps its own rule. One builtin file read a
        # tick, only for a window with a gate; no fork but the one write and
        # its notice, when a gate is found gone.
        if [ -n "${W_GATE[$win]:-}" ] && [ "$has_agent" = 1 ] && [ "${W_AK[$win]:-}" = claude ]; then
            gate_status "$win" "$pid"
            gg_min=0
            if [ -z "$st" ] && [ "$state" != needs-input ]; then
                st=unknown; gg_min="$SLOT_PENDING_TTL"
            fi
            case "$st" in
                waiting|busy|idle|shell|unknown)
                    gg_seen=" "; gg_re=""; gg_up=" "
                    for gg_e in ${W_GATE[$win]}; do
                        gg_e="${gg_e##*.}"
                        [[ $gg_e =~ ^([0-9a-f]{16})@([0-9]{1,18})$ ]] || continue
                        [ "${BASH_REMATCH[2]}" -lt "$tick_now" ] \
                            && [ "$((tick_now - BASH_REMATCH[2]))" -ge "$gg_min" ] || continue
                        if [ "$st" = waiting ]; then
                            gg_up+="${BASH_REMATCH[1]} "
                            continue
                        fi
                        [[ ${GATE_UP[$win]:-} == *" ${BASH_REMATCH[1]} "* ]] \
                            || [ "$((tick_now - BASH_REMATCH[2]))" -ge "$GATE_SHOWN" ] || continue
                        case "${GATE_GONE[$win]:-}" in
                            *" ${BASH_REMATCH[1]} "*) gg_re+="|${BASH_REMATCH[1]}" ;;
                            *) gg_seen+="${BASH_REMATCH[1]} " ;;
                        esac
                    done
                    GATE_GONE[$win]="$gg_seen"
                    [ "$st" != waiting ] || GATE_UP[$win]="$gg_up"
                    if [ -n "$gg_re" ]; then
                        # (Not cas_write: that re-reads state and pending, and
                        # the rest of this tick is to see what it always saw.
                        # By nonce, so a gate minted meanwhile is safe.)
                        prompt_drop "$win" "[^ ]*[.](${gg_re#|})[^ ]*"
                        tmux "${PD[@]}" 2>/dev/null && state_moved=1
                    fi ;;
                *) unset 'GATE_GONE[$win]' ;;
            esac
        else
            unset 'GATE_GONE[$win]' 'GATE_UP[$win]' 'GATE_SF[$win]'
        fi
        if [ "$state" = idle ] && [ "$has_agent" = 1 ] && [ "${W_AK[$win]:-}" = claude ] \
           && [[ $pending =~ ^[0-9]{1,18}$ ]] && [ "$((tick_now - 10#$pending))" -gt "$((SLOT_PENDING_TTL / 2))" ]; then
            gate_status "$win" "$pid"
            if [ "$st" = waiting ]; then
                # The notice: agent-status is to know before the old one lapses.
                cas_write "$win" "#{&&:#{==:#{@agent_state},idle},#{==:#{@agent_pending},$pending}}" \
                    "set-option -w -t $win @agent_pending $tick_now" \
                    && [ "$pending" = "$tick_now" ] && state_moved=1
            fi
        fi
        # A HELD STOP WHOSE SEEN GATE IS GONE (held_end): no gate listed any
        # more and Claude at its prompt for three ticks (as the un-stick; the
        # subagent's hand-back starts a turn of its own meanwhile). Busy is
        # left to the heartbeat. Its status unknown: at the stamp's expiry,
        # below. (@agent_bg_owner is set by every held Stop and is in the
        # tick's read; held_end checks the stash itself, and a "no" stands
        # for as long as the stamp does: a Stop held later writes its own.)
        hg_n=0
        if [ "$state" = idle ] && [ "$has_agent" = 1 ] && [ "${W_AK[$win]:-}" = claude ] \
           && [ -n "${W_BGOWN[$win]:-}" ] && [ -z "${W_GATE[$win]:-}" ] && [[ $pending =~ ^[0-9]{1,18}$ ]]; then
            gate_status "$win" "$pid"
            case "${HELD_GONE[$win]:-0}" in
                "p$pending") hg_n="p$pending" ;;
                p*) case "$st" in idle|shell) hg_n=1 ;; esac ;;
                *) case "$st" in idle|shell) hg_n=$((${HELD_GONE[$win]:-0} + 1)) ;; esac ;;
            esac
            if [ "$hg_n" = 3 ]; then
                hg_n=0; hp="$pending"
                held_end "$win" "$wac" "$pid" "$st" || { [ "$?" = 1 ] && hg_n="p$hp"; }
            fi
        fi
        if [ "$hg_n" != 0 ]; then HELD_GONE[$win]=$hg_n; else unset 'HELD_GONE[$win]'; fi
        if [ "$state" = idle ] && [ -n "$pending" ] && ! slot_pending_fresh "$pending"; then
            st=""
            if [ "$has_agent" = 1 ] && [ -n "$pid" ]; then
                case "${PID_KIND[$pid]:-}" in
                    opencode) opencode_status "$pid" ;;
                    grok) grok_status "$pid" "$win" ;;
                    # agy: a step in flight (an approved command still
                    # running) is busy; a wait is not (the gate is Mack's).
                    agy) ag_st=""
                         [ -n "${W_REC[$win]:-}" ] && agy_status "$win" "${W_REC[$win]}"
                         [ "$ag_st" = busy ] && st=busy ;;
                    codex|copilot) ;;
                    *) session_status "$pid" ;;
                esac
            fi
            # hp: the stamp this tick found expired. A failed held_end leaves
            # the LIVE one in pending: a new dialog's is not to be expired.
            hg_n=0; hp="$pending"
            if [ "$has_agent" = 1 ] && [ "${W_AK[$win]:-}" = claude ] && [ -n "${W_BGOWN[$win]:-}" ] \
               && [[ $pending =~ ^[0-9]{1,18}$ ]]; then
                gate_status "$win" "$pid"
                held_end "$win" "$wac" "$pid" "$st" && hg_n=1
            fi
            if [ "$hg_n" = 1 ]; then
                :   # the held Stop's own finish, stamp and gate gone with it
            elif [ "$pending" != "$hp" ]; then
                :   # a hook wrote it meanwhile: not this tick's to expire
            elif [[ $pending =~ ^[0-9]{1,18}$ ]]; then
                # (The gate stays on @agent_prompt_open: nothing here says its
                # dialog closed, so a new one is not known to be alone.)
                cas_c="set-option -uw -t $win @agent_pending ; set-option -uw -t $win @agent_prompt_nonce ; set-option -uw -t $win @agent_prompt_input_hash"
                [ "$st" = busy ] \
                    && cas_c+=" ; set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$tick_now running'"
                cas_write "$win" "#{&&:#{==:#{@agent_state},idle},#{==:#{@agent_pending},$hp}}" "$cas_c" \
                    && [ "$state" = running ] && { changed=1; state_moved=1; blink_active=1; }
            else
                tmux set-option -uw -t "$win" @agent_pending 2>/dev/null
                pending=""
            fi
        fi
        # Slot eligibility (slot_active), from the window as this tick
        # LEAVES it: state, pending, and wf/cua - exactly what the flags now
        # hold (held while the pane is missing, dropped by the GC).
        slot_active "$state" "$pending" "${wf/0/}" "${cua/0/}" && S_ELIG[$win]=1
    done
    gc_streak="$gc_streak_next"
    # This tick's reads become the next tick's "previous" (a window gone from
    # the read, or now stateless, just drops out). The restart seed is done.
    EV_PREV=()
    for win in "${!EV_NEXT[@]}"; do EV_PREV[$win]="${EV_NEXT[$win]}"; done
    ev_base=1
    EV_SEED=(); EV_SEED_AT=()

    idle_streak="$idle_streak_next"
    ag_streak="$ag_streak_next"
    # Rollout answers no window asked for this tick are dropped (see
    # codex_tail_cached); a window that comes back reads afresh.
    for win in "${!CX_PATH[@]}"; do
        [ -n "${CX_USED[$win]:-}" ] && continue
        unset 'CX_PATH[$win]' 'CX_TICK[$win]' 'CX_MARK[$win]' 'CX_TS[$win]' 'CX_LAST[$win]' 'CX_TXT[$win]' \
              'CX_TID[$win]' 'CX_ATTR[$win]'
    done
    CX_USED=()
    # ...and codex_bg_cached's background-work answers.
    for win in "${!CB_PATH[@]}"; do
        [ -n "${CB_USED[$win]:-}" ] && continue
        unset 'CB_PATH[$win]' 'CB_TICK[$win]' 'CB_V[$win]' 'CB_IDS[$win]' 'CB_KIDN[$win]' 'CB_HOLD[$win]'
    done
    CB_USED=()
    # The gate's and the gear's own: a gate's first look is always fresh.
    for win in "${!KG_TICK[@]}"; do
        [ -n "${KG_USED[$win]:-}" ] || unset 'KG_TICK[$win]' 'KG_IDS[$win]'
    done
    KG_USED=()
    for win in "${!TK_TICK[@]}"; do
        [ -n "${TK_USED[$win]:-}" ] || unset 'TK_TICK[$win]' 'TK_PATH[$win]' 'TK_N[$win]'
    done
    TK_USED=()
    # The same for grok_status's per-window events answers.
    for win in "${!GK_PATH[@]}"; do
        [ -n "${GK_USED[$win]:-}" ] && continue
        unset 'GK_PATH[$win]' 'GK_TICK[$win]' 'GK_ST[$win]'
    done
    GK_USED=()
    # ...and agy_status's step-store answers (and a hold clock whose window
    # no longer reads its store).
    for win in "${!AG_HOLD[@]}"; do
        [ -n "${AG_USED[$win]:-}" ] || unset 'AG_HOLD[$win]'
    done
    for win in "${!AG_PATH[@]}"; do
        [ -n "${AG_USED[$win]:-}" ] && continue
        unset 'AG_PATH[$win]' 'AG_TICK[$win]' 'AG_ST[$win]' 'AG_TXT[$win]'
    done
    AG_USED=()

    # The stale-save chip (see STALE-SAVE CHIP): a builtin clock compare on
    # almost every tick, a look at most once per STALE_EVERY seconds.
    check_stale_save

    # Pulse while anything is running (set in the loop), has a workflow in
    # flight, or is driving an app. The toggling itself is blink_loop's job;
    # this only raises/lowers its flag (no fork unless it actually falls).
    [ "$any_workflow" = 1 ] && blink_active=1
    [ "$any_cua" = 1 ] && blink_active=1
    # The tab bar pulses on the publisher's @agent_motion (agent-status's
    # `working`: a held turn, a parent working through its kids, Claude's own
    # busy), which the terms above do not all see. Not while the publisher
    # is down: its @agent_motion is stale then (the tabs draw no pulse).
    [ "$any_motion" = 1 ] && [ "$as_dead_ticks" -lt "$AS_DOWN_TICKS" ] && blink_active=1
    if [ "$blink_active" = 1 ]; then
        [ -e "$BLINK_FLAG" ] || : > "$BLINK_FLAG"
    elif [ -e "$BLINK_FLAG" ]; then
        rm -f "$BLINK_FLAG"
    fi

    # Agent slots (see AGENT SLOTS). Decided from this tick's read, fork-free;
    # only when that says something must change: under the slot lock, one
    # fresh list-windows -a (a hook may have stamped since our read), decide
    # again from it, write in one call, unlock. A lock not won in ~1 s skips
    # this tick's writes (the next tick tries again).
    reconcile_slots
    if [ "${#slot_cmd[@]}" -gt 0 ] && slot_lock; then
        if slot_rows=$(tmux list-windows -a -F "$SLOT_FMT" 2>/dev/null); then
            slot_fold "$slot_rows"
            reconcile_slots
            [ "${#slot_cmd[@]}" -gt 0 ] && tmux "${slot_cmd[@]}" 2>/dev/null
        fi
        slot_unlock
    fi
    # Its own call, after the slots: a set on a window closed since the read
    # fails, and a failure ends the rest of a command list - the redraw for
    # this tick's state changes must not ride behind it. (Nor in front: with
    # no client attached refresh-client itself fails.)
    if [ "$changed" = 1 ]; then
        tmux refresh-client -S 2>/dev/null
    fi
    # After every write of the tick, @agent_since stamps included, so a reader
    # woken by it sees the whole tick (STATE NOTICE, agent-tab-indicator.sh).
    # On ANY write (changed), not only an @agent_state move: a flag-only
    # change (@agent_cua, @agent_workflow, the kids options) moves what
    # `agent-status serve` publishes too (agent-state contract §5.3).
    { [ "$state_moved" = 1 ] || [ "$changed" = 1 ]; } && notify_state
    # RATE-LIMITED AGENTS: the resume trigger (limit_trigger), after this
    # tick's writes so a limit-tick it spawns reads them.
    limit_trigger

    # HEARTBEAT. Being alive is not the same as turning: every check on this
    # daemon (the pidfile, ensure_watcher's kill -0 + ps) proves a PROCESS
    # exists, and none of them prove the LOOP is still going round. A tmux
    # call or the python in live_cua_pids wedging would leave a healthy-
    # looking watcher that has quietly stopped reconciling, and since the
    # working chip went pink↔blue a frozen blink renders as plain blue —
    # i.e. identical to idle, so the surface lies rather than merely going
    # quiet. Restamping the pidfile each tick makes the mtime a liveness
    # clock that ensure_watcher can test. The pulse child reads this file
    # every second, so it is never truncated: already ours → identical bytes
    # rewritten in place (restamp_pidfile, builtin, no fork); empty/missing →
    # re-claimed with the atomic temp+mv (write_pidfile, rare).
    #
    # Reading it back first also settles a race the startup guard can't: if
    # a newer instance has claimed the file, WE are the stale one and should
    # go, rather than both of us toggling @agent_blink and cancelling out.
    # Only a non-empty foreign pid counts as a successor.
    _owner=""
    read -r _owner < "$PIDFILE" 2>/dev/null
    if [ "$_owner" = "$$" ]; then
        restamp_pidfile
    elif [ -z "$_owner" ]; then
        write_pidfile
    else
        exit 0
    fi

    # PULSE CHILD WATCHDOG. Still ours past the check above, so the child has
    # no reason to be gone - but if it is (killed, or it misread the pidfile
    # under an older build), nothing else would ever restart it and the pulse
    # would sit frozen. kill -0 is a builtin; a pid can only be reused after
    # bash reaps it, and a reaped child fails this check within a second, long
    # before a ~15-minute pid wrap could hand that number to a stranger.
    if [ -z "${BLINK_PID:-}" ] || ! kill -0 "$BLINK_PID" 2>/dev/null; then
        BLINK_PID=""
        blink_loop &
        BLINK_PID=$!
    fi

    # Tick trace line: "<epoch> <tick_ms> <windows> <agents>". Digits-only
    # microseconds (EPOCHREALTIME's radix follows the locale: "." or ","),
    # and the file is re-tested so an `rm` mid-tick isn't undone by >>.
    if [ -n "$trace_t0" ] && [ -e "$TRACE" ]; then
        trace_t1=$EPOCHREALTIME
        printf '%s %d %d %d\n' "${trace_t0%%[.,]*}" \
            $(( (${trace_t1//[!0-9]/} - ${trace_t0//[!0-9]/}) / 1000 )) \
            "$n_windows" "$n_agents" >> "$TRACE" 2>/dev/null
    fi

    if [ -n "$MAX_TICKS" ]; then
        MAX_TICKS=$((MAX_TICKS - 1))
        [ "$MAX_TICKS" -gt 0 ] || exit 0
    fi
    sleep "$POLL_SECONDS"
done
