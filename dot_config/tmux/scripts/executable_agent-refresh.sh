#!/usr/bin/env bash
# agent-refresh — restart idle, outdated Claude Code tabs IN PLACE, in the
# background, so they come back on the newest installed version.
#
#   agent-refresh.sh check               the timer tick (LaunchAgent
#                                        com.mackhaymond.tmux-agent-refresh,
#                                        every 600 s)
#   agent-refresh.sh --dry-run           every agent: versions, idle time, and
#                                        the resume line or why it is skipped;
#                                        changes nothing, writes nothing
#   agent-refresh.sh once @W [--force-idle] [--dry-run]
#                                        one window by hand; --force-idle skips
#                                        only the 2 h rule
#   agent-refresh.sh sleep @W [--force-idle] [--dry-run] | wake @W [--wait] [--catch-up]
#                    | sweep [--dry-run] | restore | list
#                                        agent sleep (agent-sleep.sh is these
#                                        verbs; docs/agent-sleep.md)
#   agent-refresh.sh _catchup <record>  (private: a woken sleep's line asks
#                                        it for the catch-up prompt, below)
#   agent-refresh.sh _draft_back <record>
#                                        (private: a woken sleep's line runs
#                                        it) its draft back into the composer
#   agent-refresh.sh _codex_draft read|put %P PID FILE
#                                        (private: codex-limit's restart) a
#                                        codex's draft out to / back from FILE
#   agent-refresh.sh _codex_draft send %P PID FILE
#                                        (private: tmux-mcp) FILE's text sent
#                                        through a codex's composer that holds
#                                        a draft, and the draft put back
#
# docs/agent-refresh.md has the rules in prose. In short: a visible, one-pane,
# non-home claude tab (no abby), on neither side of a delegation, that
# agent-status shows `idle` (so already seen) and safe to close (status_ok),
# for 2 h+ by an `<epoch> idle` @agent_since (past the 1 h
# prompt-cache TTL: a resume then costs nothing extra), not on screen, running
# an older version than ~/.local/bin/claude links to (or launched without
# tmux-mcp's channel, which the resume adds), with nothing inside the
# process that a restart would lose, and that `stash.sh check` would park.
# At most 3 per tick, one after another, longest idle first; none on battery
# under 40%.
#
# A CODEX tab passes the same window rules (row_ok) and is outdated when its
# process started before the installed codex package was written
# (codex_installed). It is restarted as a codex sleep woken at once
# (judge_codex, codex_restart: the sleep's own guards and resume command; a
# draft carried only past DRAFT_IDLE, as a Claude Code restart's), not by the
# journal below; a failure leaves it asleep with its viewer up, recorded and
# not retried on that version.
#
# A RESTART IS: write a journal record, look again, SIGTERM (never -9), wait for
# the pane's own shell to be at its prompt, type the resume command there (off
# screen only), wait for the NEW process of that conversation on the new version
# and for its SessionStart, then put back the window options
# SessionEnd/SessionStart wiped or restamped: above all @agent_since, which
# keeps its OLD epoch, so the agent's age and the review popup's 8 h clock do
# not reset. If anything moved on meanwhile (Mack used the tab), those options
# are left alone.
#
# NOTHING HERE WAITS FOREVER: every tmux, python, jq, stash.sh, closed-tabs.sh
# and notify call is bounded (`bounded`), a watchdog ends a tick after 8 min,
# and a lock older than 15 min is taken over. A stall between the kill and the
# typing leaves the journal, and the next tick goes on from it.
#
# REFUSALS are not reimplemented here: `stash.sh check` runs the deep guards
# (busy, caffeinate, composer, workflow, subagent, cua), closed-tabs.sh builds
# the resume command (agent_snapshot / agent_session / build_cmd, as
# stash.sh's pin_dry_why does), and agent-bg-pending's detectors answer for
# background tasks. What is added here is what only a restart loses without a trace: an
# armed ScheduleWakeup, a cron, a Monitor, and the model it is on (HELPER scan).
#
# A DRAFT (text typed, not sent) refuses a tab idle under 8 h (DRAFT_IDLE;
# --force-idle does not touch that rule). Past it, the draft is carried over:
# read whole right before the kill (read_draft; refused if it cannot be: a
# pasted-text or image chip, a composer not fully read), kept in the journal
# and in drafts/, and pasted back, never sent, into the new composer (put_back)
# once it is idle, off screen, empty and in bracketed paste. Tried once; if it
# cannot be, the file stays and Mack is told where. A SLEEP (claude, abby,
# codex) carries a draft over on its own idle rule: read the same way before
# the kill, kept in drafts/ and the sleep record, and pasted back by
# `_draft_back`, which the sleep's typed line starts right before the resume
# (on screen too: he just woke it). CODEX's screen cannot prove a draft whole
# (a pasted tab shows as a space, trailing blanks and wrapped vs typed line
# breaks look alike, a tall draft scrolls under its `›`;
# tests/fixtures/codex-screens), so its draft goes through Codex's own Ctrl+G
# and codex-editor, byte for byte, both ways (codex_read_draft,
# codex_put_draft); a codex started without codex-editor as its $VISUAL still
# refuses one. Other harnesses (opencode, grok, copilot, agy) refuse a draft.
#
# CRASH RECOVERY: the journal is written before the kill and removed once the
# agent is verified back, so a tick that died (logout, a reboot, a kill) is
# finished by the next one: the resume is typed at most ONCE more; after that
# the resume command goes to Mack in a toast. A failed (window, session,
# version) is recorded and never tried again.
#
# State: ${XDG_STATE_HOME:-~/.local/state}/agent-refresh/ — journal/*.json
# (restarts in flight), archive/*.json (given up on), toasts/ (failures Mack may
# not have seen), drafts/ (drafts carried over and not yet back; 30 days;
# a sleep's, sleep-<sid>-<epoch>.txt, handed-<sid>-<epoch>.txt once Mack is
# told, 30 days from then: draft_take),
# resized (a window being read for its draft, and its size before), failed,
# log (bounded), lock/, launchd.log.
#
# Environment (tests): AGENT_REFRESH_NOW (a fixed "now"; the age rules only),
# AGENT_REFRESH_ALLOW_SOCKET (the one other server it may run on, its exact
# socket path), AGENT_REFRESH_MCP_URLS (set = this list, even empty),
# AGENT_REFRESH_EXIT_TICKS / _BACK_TICKS (0.25 s each), _DRAFT_TICKS (0.5 s
# each), _TMUX_TIMEOUT,
# _TICK_MAX (s), _PMSET (a stand-in for pmset), STASH_SH, CLOSED_TABS_SH, NOTIFY_SH, SAVE_SOON_SH,
# AGENT_BG_PENDING, AGENT_PAUSE_STATE_DIR, AGENT_STATE_NOTICE, XDG_STATE_HOME;
# sleep: AGENT_SLEEP_VIEWER (the viewer program, else ~/.local/bin/agent-ui),
# AGENT_SLEEP_SYSCTL (a stand-in for sysctl, the memory pressure),
# AGENT_SPAWN_BIN (agent-spawn, for a subagent's exit tail),
# AGENT_SLEEP_DRAFT_TICKS (0.5 s each: how long `_draft_back` waits).
#
# Bash 3.2 (launchd runs /bin/bash): no associative arrays. closed-tabs.sh and
# stash.sh run under the `bash` on PATH (the LaunchAgent's has Homebrew's).
# `check` always exits 0; `once`: 0 restarted, 3 refused, 1 failed.
# shellcheck disable=SC2154  # the j_* are j_load's, by eval
set -uo pipefail

# A UTF-8 locale, always (as review-nudge.sh): launchd gives none, and a tmux
# client without one prints \x1f, tabs and non-ASCII as "_".
case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8*|*[Uu][Tt][Ff]8*) ;;
    *)
        if [ -n "${LC_ALL:-}" ]; then export LC_ALL=en_US.UTF-8
        elif [ -n "${LC_CTYPE:-}" ]; then export LC_CTYPE=en_US.UTF-8
        else export LANG=en_US.UTF-8
        fi ;;
esac
# The per-process session records (closed-tabs.sh's source) live under TMPDIR.
if [ -z "${TMPDIR:-}" ]; then
    TMPDIR=$(getconf DARWIN_USER_TEMP_DIR 2>/dev/null) && [ -n "$TMPDIR" ] && export TMPDIR || unset TMPDIR
fi

# `_ready TTY PID` (run by tmux inside type_line, right after its C-c): waits for
# PID, a shell, to be reading a fresh prompt: it holds its terminal and its line
# editor has it (-icanon; zsh and readline take it only while they read a line,
# not during precmd). Twice in a row, up to 5 s.
if [ "${1:-}" = _ready ]; then
    i=0 ok=0
    sleep 0.3
    while [ "$i" -lt 50 ]; do
        if [ "$(/bin/ps -o tpgid= -p "$3" 2>/dev/null | tr -d ' ')" = "$3" ] \
            && /bin/stty -f "$2" -a 2>/dev/null | grep -q '[[:space:]]-icanon'; then ok=$((ok + 1)); else ok=0; fi
        [ "$ok" -ge 2 ] && exit 0
        sleep 0.1; i=$((i + 1))
    done
    exit 1
fi
# `_draft_back <record>` (started by a woken sleep's own line, just before its
# resume: docs/agent-sleep.md "Drafts"): first out of the shell's job and off
# its terminal (a session of its own, no controlling tty: nothing of it is on
# the pane's terminal or in its process group), then run below (draft_back).
if [ "${1:-}" = _draft_back ] && [ -z "${AGENT_SLEEP_DETACHED:-}" ]; then
    export AGENT_SLEEP_DETACHED=1
    PERL_BADLANG=0 exec perl -MPOSIX -e 'exit 0 if fork; POSIX::setsid(); exec @ARGV; exit 127' /bin/bash "${BASH_SOURCE[0]}" "$@"
fi

# bounded SECONDS CMD...: CMD, its whole process group killed (124) when it
# takes longer. No stdin. (macOS has no timeout(1).)
bounded() {
    PERL_BADLANG=0 perl -e 'my $t = shift; my $p = fork; exit 127 unless defined $p;
        if (!$p) { setpgrp(0, 0); open STDIN, "<", "/dev/null"; exec @ARGV; exit 127 }
        $SIG{ALRM} = sub { kill "KILL", -$p; waitpid $p, 0; exit 124 };
        alarm $t; waitpid $p, 0; exit($? & 127 ? 128 + ($? & 127) : $? >> 8)' "$@"
}
tmux() { bounded "${AGENT_REFRESH_TMUX_TIMEOUT:-10}" tmux "$@"; }

MIN_IDLE=7200        # s idle before a restart (past the 1 h prompt cache)
DRAFT_IDLE=28800     # s idle past which a draft is carried over, not refused
DRAFT_COLS=3000      # the window's size while the draft is read (the TUI
DRAFT_ROWS=200       # hard-wraps it); a line half that wide may be wrapped
DRAFT_TICKS=${AGENT_REFRESH_DRAFT_TICKS:-40}  # 0.5 s each: 20 s for the new composer
DRAFT_DAYS=30        # drafts/ files kept
MIN_INSTALL_AGE=600  # s since the installed binary was written
CODEX_INSTALL_AGE=${AGENT_REFRESH_CODEX_INSTALL_AGE:-$MIN_INSTALL_AGE}   # the same, codex's package (tests: 0)
MAX_PER_TICK=3
MIN_BATTERY=40       # %: below it on battery a tick begins no restart (`once` does)
EXIT_TICKS=${AGENT_REFRESH_EXIT_TICKS:-120}   # 0.25 s each: 30 s to exit, at a prompt
BACK_TICKS=${AGENT_REFRESH_BACK_TICKS:-360}   # 90 s to come back
TICK_MAX=${AGENT_REFRESH_TICK_MAX:-480}       # s: the watchdog ends the tick
TICK_START_MAX=200   # s into a tick: no further restart is begun
LOCK_MAX=900         # s: an older lock's holder is hung, and ended
JOURNAL_GIVE_UP=1800 # s after which a resume that still cannot be typed is handed to Mack

US=$'\x1f'
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/agent-refresh"
JOURNAL="$STATE_DIR/journal"
ARCHIVE="$STATE_DIR/archive"
FAILED="$STATE_DIR/failed"
CODEX_INSTALLS="$STATE_DIR/codex-installs"
LOGFILE="$STATE_DIR/log"
LOCK="$STATE_DIR/lock"
TOASTS="$STATE_DIR/toasts"
DRAFTS="$STATE_DIR/drafts"

# What a restart may lose from the window: SessionEnd's clear_state unsets
# @agent_since, _summary*, _detail* and _harness (agent-tab-indicator.sh), and
# SessionStart restamps since and the summary. @agent_pinned and @review_kept
# are touched by neither today; they are here in case that changes.
# @agent_progress (the agent's own % done) is unset by clear_state too, and
# only the agent's next report would bring it back; @agent_progress_eta (its
# ETR deadline) rides with it, and @agent_progress_seed (it is tmux-mcp's
# seed, not a report) too.
SAVE_OPTS="@agent_since @agent_summary @agent_summary_cond @agent_summary_key @agent_detail @agent_detail_kind @agent_harness @agent_pinned @review_kept @agent_progress @agent_progress_eta @agent_progress_seed"
# A sleep keeps these too: the tab must still read as the same idle agent while
# no process is there (the indicator's SessionEnd skips its clear for a tab
# with the marker; these are the backstop).
SLEEP_OPTS="@agent_state @agent_kind @agent_session_id @agent_kept"
MODE=refresh   # sleep: row_ok, judge_process and last_look apply sleep's rules

dry=0 force_idle=0 verb="" only="" c_draft="" wait_back=0 box_kind="" catch_up=0
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run|-n) dry=1 ;;
        --force-idle) force_idle=1 ;;
        --wait) wait_back=1 ;;
        --catch-up) catch_up=1 ;;
        check|sweep|restore|list) verb=$1 ;;
        once|sleep|wake|_draft_back|_catchup) verb=$1; only="${2:-}"; [ $# -gt 1 ] && shift ;;
        # `box <pane> <kind>`: stash.sh's park guard (box_read).
        box) verb=box; only="${2:-}"; box_kind="${3:-}"; [ $# -gt 1 ] && shift $(($# - 1)) ;;
        # `_codex_draft read|put <pane> <codex pid> <file>` (private:
        # codex-limit's restart carries a limited codex's draft over with
        # codex_read_draft / codex_put_draft; the caller holds the lock), and
        # `_codex_draft send` (tmux-mcp: codex_send; it takes the lock itself).
        _codex_draft) verb=_codex_draft; cdx_op="${2:-}"; cdx_pane="${3:-}"; cdx_pid="${4:-}"; cdx_file="${5:-}"; break ;;
        -h|--help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "agent-refresh.sh: unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done
[ -z "$verb" ] && [ "$dry" = 1 ] && verb=check
if [ -z "$verb" ]; then
    echo "usage: agent-refresh.sh check | --dry-run | once @W [--force-idle] [--dry-run]" >&2
    echo "       agent-refresh.sh sleep @W [--force-idle] [--dry-run] | wake @W [--wait] [--catch-up] | sweep [--dry-run] | restore | list" >&2
    exit 2
fi
case "$verb" in
    once|sleep|wake)
        case "$only" in
            @*[!0-9]*|@|'') echo "agent-refresh.sh: $verb needs a window id (@12)" >&2; exit 2 ;;
            @*) ;;
            *) echo "agent-refresh.sh: $verb needs a window id (@12)" >&2; exit 2 ;;
        esac ;;
esac

now() { if [ -n "${AGENT_REFRESH_NOW:-}" ]; then printf '%s' "$AGENT_REFRESH_NOW"; else date +%s; fi; }

# The decision: printed on a dry run (and by `once`), logged otherwise.
say() {
    if [ "$dry" = 1 ]; then printf '%s\n' "$*"; return 0; fi
    case "$verb" in once|sleep|wake|restore) printf '%s\n' "$*" ;; esac
    mkdir -p "${LOGFILE%/*}" 2>/dev/null
    printf '%s  %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >>"$LOGFILE" 2>/dev/null
    local n
    n=$(wc -l <"$LOGFILE" 2>/dev/null | tr -d ' ')
    if [ "${n:-0}" -gt 1000 ] 2>/dev/null; then
        tail -n 500 "$LOGFILE" >"$LOGFILE.$$" 2>/dev/null && mv -f "$LOGFILE.$$" "$LOGFILE"
    fi
    return 0
}

# The scripts beside this one (installed: stash.sh; in the chezmoi source:
# executable_stash.sh).
here=${BASH_SOURCE[0]%/*}
[ "$here" = "${BASH_SOURCE[0]}" ] && here=.
here=$(cd "$here" 2>/dev/null && pwd) || here="$HOME/.config/tmux/scripts"
SELF=$here/${BASH_SOURCE[0]##*/}   # this script, as type_line and a sleep's line run it
sibling() {
    local n
    for n in "$here/$1" "$here/executable_$1" "$HOME/.config/tmux/scripts/$1"; do
        [ -f "$n" ] && { printf '%s\n' "$n"; return 0; }
    done
    printf '%s\n' "$here/$1"
}
STASH_SH="${STASH_SH:-$(sibling stash.sh)}"
CLOSED_TABS_SH="${CLOSED_TABS_SH:-$(sibling closed-tabs.sh)}"
NOTIFY_SH="${NOTIFY_SH:-$(sibling notify.sh)}"
SAVE_SOON_SH="${SAVE_SOON_SH:-$(sibling resurrect-save-soon.sh)}"
BG_PENDING="${AGENT_BG_PENDING:-$HOME/.local/bin/agent-bg-pending}"
export STASH_SH CLOSED_TABS_SH

# "parking…" on the tab's row while this works on it (tab-busy-lib.sh: the
# rules). Without the lib every action works, unmarked.
BUSY_LIB="$here/tab-busy-lib.sh"
[ -r "$BUSY_LIB" ] || BUSY_LIB="$HOME/.config/tmux/scripts/tab-busy-lib.sh"
# shellcheck source=tab-busy-lib.sh
. "$BUSY_LIB" 2>/dev/null || { busy_mark() { return 0; }; busy_clear() { return 0; }; }

# The sidebar and the notch redraw on this notice (agent-tab-indicator.sh's
# notify_state posts the same one). In the background: notifyutil lives on for
# ~110 ms after it has delivered.
state_notice() {
    local notice="${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}"
    [ -n "$notice" ] && ( notifyutil -p "$notice" </dev/null >/dev/null 2>&1 & )
    return 0
}

squote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# --- HELPER -------------------------------------------------------------------
# The JSON work. `sessions`: one US-separated row per readable
# ~/.claude/sessions file. `scan`: what a restart would lose (below). `tick`: a
# line per reason nothing may restart now. `bg`: agent-bg-pending's own
# detectors, called directly: its exit status cannot say "I failed" (an
# exception exits 1, "nothing is out"), so here one is exit 2. `setmodel CMD
# MODEL`: the resume command with exactly that --model ("" keeps its own), a
# versioned Claude id as its tier name (opus, not claude-opus-5-5). `jset FILE k v...`: write/merge a journal
# record atomically. `jload FILE`: its fields as shell assignments (j_<key>; the
# saved options are in j_opts, "name US value" RS-separated).
#
# scan <transcript> <process start epoch> <now>: exit 0 = nothing armed (stdout:
# the model this process's last main-thread reply was asked of, or nothing), 3 =
# something is (its line on stdout), anything else = could not tell. As the transcripts record it
# (2.1.300-2.1.330):
#   ScheduleWakeup  tool_result's toolUseResult.scheduledFor (ms); {"stop":
#                   true} answers with "stopped": true and cancels them all;
#   CronCreate      toolUseResult.id, "nextFireAt"; gone once a CronDelete of
#                   that id did not fail. Crons outlive a process (--resume
#                   brings unexpired ones back), so one counts whoever made
#                   it, for 8 days (they expire after 7), or while its next
#                   fire is still ahead. A resume does not bring all back: one
#                   made before a CronList (toolUseResult.jobs) that does not
#                   name it is gone;
#   Monitor         toolUseResult.taskId, timeoutMs, persistent; over with a
#                   <task-notification> for that id that carries a <status>
#                   (one without is an event), a TaskStop of it, or its
#                   timeout. It dies with its process, so only one started in
#                   this process's lifetime counts;
#   artifact watch  a publish's toolUseResult.liveSubscription, or an
#                   ArtifactComments watch; over when stopped or said not to
#                   have resumed. --resume brings most back, not all, so one
#                   counts for 7 days, whichever process made it.
# THE MODEL is the last assistant record's requestedModel (never a sidechain's
# or a <synthetic> one, nor an earlier process's). A last turn run under a skill
# (attributionSkill) may be on the skill's model, and a /model after the last
# reply shows in no reply yet: both refuse.
# A call whose result is missing or unreadable counts as armed (an error result
# arms nothing). api-request-* records repeat old calls with no timestamp and
# are skipped, as is anything but the harness's own records (text a model or a
# command printed is no notification). Lines are prefiltered as bytes: these
# files reach 108 MB.
helper() {
    bounded 60 python3 -I -c '
import glob, json, os, re, sys, tempfile, time
HOME = os.path.expanduser("~")
US = "\x1f"

def epoch(ts):
    from datetime import datetime, timezone
    try:
        return datetime.strptime(ts[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=timezone.utc).timestamp()
    except (TypeError, ValueError):
        return None

def num(v):
    return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None

def sessions(root=None):
    # root: a Claude Code config dir (abby: ~/.claude-abby); its sessions
    # and its projects (the transcripts --resume looks in).
    root = root or os.path.join(HOME, ".claude")
    for f in sorted(glob.glob(os.path.join(root, "sessions/*.json"))):
        try:
            d = json.load(open(f))
            m = re.search(r":(@\d+)\.(%\d+)$", d.get("tmux") or "")
            if not m:
                continue
            sid, cwd = d["sessionId"], d["cwd"]
            if not re.match(r"^[A-Za-z0-9_-]+$", sid):
                continue
            proj = re.sub(r"[^a-zA-Z0-9]", "-", cwd)
            tp = os.path.join(root, "projects", proj, sid + ".jsonl")
            row = [d["pid"], sid, d.get("version") or "", d.get("status") or "", m.group(1), m.group(2), cwd,
                   int(d.get("startedAt") or 0) // 1000, d.get("procStart") or "", tp if os.path.isfile(tp) else ""]
            row = [str(x) for x in row]
            if any(re.search(r"[\x00-\x1f\x7f]", x) for x in row):
                continue
            print(US.join(row))
        except Exception:
            continue

def scan(path, start, now):
    start, now = float(start), float(now)
    KEYS = (b"\"ScheduleWakeup\"", b"\"CronCreate\"", b"\"CronDelete\"", b"\"CronList\"", b"\"Monitor\"", b"\"TaskStop\"",
            b"\"KillShell\"", b"\"ArtifactComments\"", b"\"liveSubscription\"", b"Artifact comment monitor for ")
    NAMES = {"ScheduleWakeup", "CronCreate", "CronDelete", "CronList", "Monitor", "TaskStop", "KillShell", "ArtifactComments"}
    watches = {}          # artifact id -> epoch
    art = lambda url: url.rstrip("/").rsplit("/", 1)[-1] if isinstance(url, str) else "?"
    pending = {}          # tool_use id -> (name, input, epoch)
    pend_b = []           # the same ids, bytes
    wake = 0.0
    model, skill, turn, switched = "", False, False, False
    crons, monitors = {}, {}
    listed = {}           # tool_use id of a CronList -> the crons known when it was called
    notice = re.compile(r"<task-id>([^<]+)</task-id>")

    def notices(text):
        if not isinstance(text, str) or not text.lstrip().startswith("<task-notification>"):
            return
        for part in text.split("<task-notification>")[1:]:
            part = part.split("<event>", 1)[0]
            m = notice.search(part)
            s = re.search(r"<status>([^<]*)</status>", part)
            if m and s and s.group(1) not in ("running", "pending"):
                monitors.pop(m.group(1), None)

    def use(b, ts):
        i, name = b.get("id"), b.get("name")
        if name in NAMES and isinstance(i, str) and i not in pending:
            pending[i] = (name, b.get("input") if isinstance(b.get("input"), dict) else {}, ts)
            pend_b.append(i.encode())
            if name == "CronList":
                listed[i] = set(crons)

    def result(b, tur):
        nonlocal wake
        i = b.get("tool_use_id")
        if i not in pending:
            return
        name, inp, ts = pending.pop(i)
        pend_b.remove(i.encode())
        known = listed.pop(i, set())
        if b.get("is_error"):
            return
        tur = tur if isinstance(tur, dict) else {}
        text = json.dumps(b.get("content"))
        if name == "ScheduleWakeup":
            if tur.get("stopped") or inp.get("stop"):
                wake = 0.0
                return
            at = num(tur.get("scheduledFor"))
            if at:
                wake = max(wake, at / 1000)
            else:
                wake = max(wake, (ts if ts is not None else now) + (num(inp.get("delaySeconds")) or 3600) + 120)
        elif name == "CronCreate":
            cid = tur.get("id")
            if not cid:
                m = re.search(r"(?:job|task) ([0-9a-f]{6,})", text)
                cid = m.group(1) if m else i
            fire = num(tur.get("nextFireAt"))
            crons[cid] = (ts, fire / 1000 if fire else None)
        elif name == "CronDelete":
            crons.pop(tur.get("id") or inp.get("id"), None)
        elif name == "CronList":
            jobs = tur.get("jobs")
            if isinstance(jobs, list) and all(isinstance(j, dict) and j.get("id") for j in jobs):
                for cid in known - {j["id"] for j in jobs}:
                    crons.pop(cid, None)
        elif name == "Monitor":
            tid = tur.get("taskId")
            if not tid:
                m = re.search(r"Monitor started \(task ([A-Za-z0-9_-]+)", text)
                tid = m.group(1) if m else i
            t = num(tur.get("timeoutMs"))
            monitors[tid] = (ts, None if tur.get("persistent") or not t else t / 1000)
        elif name in ("TaskStop", "KillShell"):
            for k in ("task_id", "shell_id"):
                monitors.pop(inp.get(k), None)
        elif name == "ArtifactComments" and inp.get("action") == "watch" and inp.get("url"):
            if inp.get("on") is False:
                watches.pop(art(inp["url"]), None)
            else:
                watches[art(inp["url"])] = ts

    with open(path, "rb") as f:
        for line in f:
            if line.startswith(b"{\"type\":\"api-request"):
                continue
            reply = b"\"requestedModel\"" in line or b"\"attributionSkill\"" in line
            prompt = b"\"user\"" in line and b"\"tool_result\"" not in line
            slash = b"<command-name>/model<" in line
            if not (reply or prompt or slash or any(k in line for k in KEYS) or (pend_b and any(p in line for p in pend_b))
                    or (monitors and b"<task-id>" in line)):
                continue
            try:
                d = json.loads(line)
            except ValueError:
                # A torn last line (being written), or a corrupt one: a call in
                # it cannot be read.
                print("unreadable transcript line")
                return 3
            t = d.get("type") if isinstance(d, dict) else None
            ts = epoch(d.get("timestamp")) if t else None
            if slash and t in ("user", "system"):
                switched = True
            if t == "assistant" and reply and not d.get("isSidechain") and (ts or 0) >= start:
                if turn:
                    skill = turn = False
                skill = skill or bool(d.get("attributionSkill"))
                m = d.get("requestedModel")
                if isinstance(m, str) and m != "<synthetic>" and (d.get("message") or {}).get("model") != "<synthetic>":
                    model, switched = m, False
            elif t == "user" and prompt and not d.get("isMeta"):
                turn = True
            if t == "system" and d.get("subtype") == "informational":
                m = re.match(r"Artifact comment monitor for (\S+) didn.t resume", str(d.get("content")))
                if m:
                    watches.pop(art(m.group(1)), None)
            tur = d.get("toolUseResult") if t == "user" else None
            if isinstance(tur, dict) and tur.get("liveSubscription"):
                watches[art(tur.get("url"))] = ts
            if t == "queue-operation":
                notices(d.get("content"))
            elif t == "attachment":
                a = d.get("attachment")
                notices(a.get("prompt") if isinstance(a, dict) else None)
            if t not in ("assistant", "user"):
                continue
            c = (d.get("message") or {}).get("content")
            if isinstance(c, str):
                if t == "user":
                    notices(c)
                continue
            for b in c if isinstance(c, list) else []:
                if not isinstance(b, dict):
                    continue
                if t == "assistant" and b.get("type") == "tool_use":
                    use(b, ts)
                elif t == "user" and b.get("type") == "tool_result":
                    result(b, d.get("toolUseResult"))
                elif t == "user" and b.get("type") == "text":
                    notices(b.get("text"))
    # A call that never got a result.
    for name, inp, ts in pending.values():
        if name == "ScheduleWakeup" and not inp.get("stop"):
            wake = max(wake, (ts if ts is not None else now) + (num(inp.get("delaySeconds")) or 3600) + 120)
        elif name == "CronCreate":
            crons["?%d" % len(crons)] = (ts, None)
        elif name == "Monitor":
            monitors["?%d" % len(monitors)] = (ts, None)
    if wake > now:
        print("a wakeup is scheduled in %dm" % max(1, (wake - now) // 60))
        return 3
    for ts, fire in crons.values():
        if ts is None or now - ts < 8 * 86400 or (fire or 0) > now:
            print("a scheduled job (cron) is set")
            return 3
    for ts in watches.values():
        if ts is None or now - ts < 7 * 86400:
            print("it watches an artifact for comments")
            return 3
    for ts, limit in monitors.values():
        if ts is not None and ts < start - 1:
            continue
        if ts is not None and limit is not None and ts + limit + 60 < now:
            continue
        print("a Monitor is still running")
        return 3
    if switched:
        print("/model was used since its last reply")
        return 3
    if skill:
        print("its last turn ran under a skill")
        return 3
    if re.match(r"^claude-[a-z0-9.-]+(\[1m\])?$", model):
        print(model)
    return 0

def tier(model):
    # A versioned id as its tier name, which Claude Code resolves to the newest
    # version it knows: a restart onto a new version must not keep the old model.
    return re.sub(r"^claude-(opus|sonnet|haiku|fable)-[0-9][0-9-]*(\[1m\])?$", r"\1\2", model)

def setmodel(cmd, model):
    import shlex
    q = lambda w: "\x27" + w.replace("\x27", "\x27\"\x27\"\x27") + "\x27"
    words, out, own, i = shlex.split(cmd), [], "", 0
    at = words.index("command")
    while i < len(words):
        w = words[i]
        if i > at and w == "--model":
            own, i = words[i + 1], i + 2
            continue
        if i > at and w.startswith("--model="):
            own, i = w[8:], i + 1
            continue
        if i < at:
            k, v = w.split("=", 1)
            out.append(k + "=" + q(v))
        elif w in ("command", "claude", "--resume"):
            out.append(w)
        else:
            out.append(q(w))
        i += 1
    if "opusplan" in own:
        print("it is on opusplan")
        return 3
    if not (model or own):
        print("no model known for its resume")
        return 3
    n = out.index("--resume")
    print(" ".join(out[:n] + ["--model", q(tier(model or own))] + out[n:]))

def bg(prog, path, sid, start):
    from importlib.machinery import SourceFileLoader
    import types
    sys.dont_write_bytecode = True
    try:
        if not os.access(prog, os.X_OK):
            return 2
        m = types.ModuleType("agent_bg_pending")
        m.__file__ = prog
        SourceFileLoader("agent_bg_pending", prog).exec_module(m)
        start = float(start)
        proj, chain = bg_chain(m, path)
        # Its own detectors read a file or a tmux they cannot reach as "none".
        if not start or chain[:1] != [sid] or m._pty_windows() is None or m._pty_procs(set()) is None:
            return 2
        for c in chain:
            open(os.path.join(proj, c + ".jsonl"), "rb").close()
        out = (m.agents_pending(path, start, True) or m.tasks_pending(path, proj, chain, start, True)
               or m.subagents_pending(proj, chain, start, start) or m.workflow_pending(proj, chain, start, start)
               or m.ptys_pending(set(chain), start, True, proj, chain)
               # What a wake listens to, even where nothing of it is work (a log
               # follower). (getattr: a CuaNotch from before 2027-01-02.)
               or getattr(m, "pty_wake_open", lambda sids: False)(set(chain)))
        return 3 if out else 0
    except BaseException:
        return 2

# agent-bg-pending walks a transcript compaction chain only under a path with
# /.claude/projects/ in it (its _session_chain; any other layout is "no
# subagents", which bg() above must refuse). Another Claude Code config dir
# (abby: ~/.claude-abby/projects, its own real dir) is walked by the module
# itself, through a link of that shape to the real project dir: its own rules,
# nothing copied here. proj is the real dir again for the detectors.
def bg_chain(m, path):
    import shutil, tempfile
    proj = os.path.dirname(path)
    if "/.claude/projects/" in proj + "/" or os.path.basename(os.path.dirname(proj)) != "projects":
        return m._session_chain(path)
    tmp = tempfile.mkdtemp(prefix="agent-refresh-bg.")
    try:
        link = os.path.join(tmp, ".claude", "projects", os.path.basename(proj))
        os.makedirs(os.path.dirname(link))
        os.symlink(proj, link)
        _, chain = m._session_chain(os.path.join(link, os.path.basename(path)))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return proj, chain

def tick():
    out = pause_why() + claude_why(os.path.join(HOME, ".claude"))
    print("; ".join(out))

# Sleep: the pause part for every harness (`pausetick`), the Claude Code part
# per config dir (`claudetick ROOT`: ~/.claude, abby ~/.claude-abby), for its
# claude or abby tabs only.
def pausetick():
    print("; ".join(pause_why()))

def claudetick(root):
    print("; ".join(claude_why(root)))

def pause_why():
    out = []
    base = os.environ.get("AGENT_PAUSE_STATE_DIR") or os.path.join(HOME, ".local/state/agent-pause")
    p = os.path.join(base, "paused.json")
    try:
        if os.path.exists(p) and json.load(open(p)).get("targets"):
            out.append("agents are paused (agent-pause)")
    except Exception:
        out.append("agent-pause state unreadable")
    p = os.path.join(base, "progress.json")
    try:
        d = json.load(open(p))
        if d.get("mode") == "pause" and not d.get("done") and time.time() - os.stat(p).st_mtime < 600:
            out.append("agents are being paused (agent-pause)")
    except Exception:
        pass
    return out

def claude_why(root):
    out = []
    # Without it, resuming a big old session stops at a dialog. (~/.claude
    # keeps it in ~/.claude.json; any other config dir inside itself.)
    std = os.path.realpath(root) == os.path.realpath(os.path.join(HOME, ".claude"))
    cfg = os.path.join(HOME, ".claude.json") if std else os.path.join(root, ".claude.json")
    try:
        ok = json.load(open(cfg)).get("resumeReturnDismissed") is True
    except Exception:
        ok = False
    if not ok:
        out.append("Claude Code would ask how to resume (resumeReturnDismissed is not true)")
    try:
        if "opusplan" in str(json.load(open(os.path.join(root, "settings.json"))).get("model")):
            out.append("the default model is opusplan")
    except Exception:
        pass
    return out

def jset(path, *kv):
    try:
        d = json.load(open(path))
    except Exception:
        d = {}
    for k, v in zip(kv[::2], kv[1::2]):
        d[k] = v
    tmp = "%s.%d" % (path, os.getpid())
    with open(tmp, "w") as f:
        json.dump(d, f, indent=1)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)

def jload(path):
    import shlex
    try:
        d = json.load(open(path))
        opts = "\x1e".join(k[4:] + US + v for k, v in d.items() if k.startswith("opt:"))
        keys = ("window pane pane_pid pid sid cwd cmd line from to title ts server phase typed told "
                "draft draft_file draft_done why").split()
        out = ["j_%s=%s" % (k, shlex.quote(str(d.get(k, "")))) for k in keys]
        print("\n".join(out + ["j_opts=" + shlex.quote(opts)]))
    except Exception:
        return 1

# A sleep record (agent-sleep/<sid>.json, 0600): `sset FILE k v...` merges
# (opt:<name> into "opts", the NUMS as integers, "" as null), `sload FILE
# FIELDS` prints them as x_<field> assignments, the saved options in x_opts
# ("name US value", RS-separated, as jload).
NUMS = {"slept_at", "idle_since", "rss_kb", "cols", "rows", "typed", "woke_seen", "failed_at"}
def sset(path, *kv):
    try:
        d = json.load(open(path))
    except Exception:
        d = {}
    d.setdefault("opts", {})
    for k, v in zip(kv[::2], kv[1::2]):
        if k.startswith("opt:"):
            d["opts"][k[4:]] = v
        elif k in NUMS:
            try:
                d[k] = int(v)
            except ValueError:
                d[k] = None
        else:
            d[k] = v
    tmp = "%s.%d" % (path, os.getpid())
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        json.dump(d, f, indent=1)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)

def sload(path, fields):
    import shlex
    try:
        d = json.load(open(path))
        opts = d.get("opts") or {}
        out = ["x_%s=%s" % (k, shlex.quote("" if d.get(k) is None else str(d.get(k)))) for k in fields.split()]
        out.append("x_opts=" + shlex.quote("\x1e".join(k + US + str(v) for k, v in opts.items())))
        print("\n".join(out))
    except Exception:
        return 1

def _guard_sset(path, *kv):
    # Never made anew by a partial write (a wake racing the record removal).
    if not os.path.exists(path) and "sid" not in kv[::2]:
        return 1
    return sset(path, *kv)

# `box KIND CAPTURE CURSOR`: is the composer of a codex, opencode, grok,
# copilot or agy TUI empty? CAPTURE is a `capture-pane -e -p` file, CURSOR
# "#{cursor_x},#{cursor_y},#{cursor_flag},#{pane_in_mode}". Exit 0 empty, 3 a
# draft, 2 cannot tell (why on stdout): never guessed empty. A port, rule for
# rule, of tmux-mcp src/server.ts (its "draft hold", 2026-12-13): undim 3929,
# codexBox 4214, opencodeBox 4286, grokBox 4440 (styledScreen 4388), ruledBox
# 4510, readBox 4557. (Claude and abby: stash.sh has_unsent_input.)
ESC_RE = re.compile(r"\x1b\[([0-9;:]*)m|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[\[?][0-9;:?]*[ -/]*[@-~]|\x1b[@-_]")
NO_BOX = "no prompt box on screen (a dialog or menu may be up)"
NO_CURSOR = "the prompt box does not have the cursor (a dialog or menu may be up)"
RULE_RE = re.compile(r"^─{4,}")

def strip_ansi(s):
    s = re.sub(r"\x1b\][^\x07\x1b]*(\x07|\x1b\\)", "", s)
    s = re.sub(r"\x1b[\[?][0-9;:?]*[ -/]*[@-~]", "", s)
    return re.sub(r"\x1b[@-_]", "", s).replace("\r", "")

def undim(line, grey=False):
    out, dim, ghost, last = [], False, False, 0
    hidden = lambda: dim or (grey and ghost)
    for m in ESC_RE.finditer(line):
        if not hidden():
            out.append(line[last:m.start()])
        last = m.end()
        if m.group(1) is None:
            continue
        ps = ["0"] if m.group(1) == "" else m.group(1).split(";")
        i = 0
        while i < len(ps):
            colon = ":" in ps[i]
            h = ps[i].split(":")[0]
            c = int(h) if h.isdigit() else 0
            if c in (38, 48, 58):
                if c == 38:
                    sub = ps[i].split(":")
                    if colon:
                        ghost = len(sub) > 2 and sub[1] == "5" and sub[2] == "8"
                    else:
                        ghost = ps[i + 1:i + 2] == ["5"] and ps[i + 2:i + 3] == ["8"]
                if not colon:
                    nxt = ps[i + 1] if i + 1 < len(ps) else ""
                    i += 2 if nxt == "5" else 4 if nxt == "2" else 0
            elif c == 2:
                dim = True
            elif c == 22:
                dim = False
            elif c == 0:
                dim = ghost = False
            elif c == 90:
                ghost = True
            elif 30 <= c <= 37 or c == 39 or 91 <= c <= 97:
                ghost = False
            i += 1
    if not hidden():
        out.append(line[last:])
    return "".join(out).replace("\xa0", " ").replace("\r", "")

def cursor(s):
    p = s.strip().split(",")
    if len(p) < 2 or not p[0].isdigit() or not p[1].isdigit():
        return None
    return {"x": int(p[0]), "y": int(p[1]), "visible": p[2:3] == ["1"], "inMode": p[3:4] == ["1"]}

def codex_box(plain, allt, c):
    # No frame: empty is the dim placeholder alone on the last `›` row (drawn
    # only while the whole composer is empty), the row under it blank, and the
    # cursor on that row. On real Codex 0.171 screens
    # (tests/fixtures/codex-screens) the @ and / popups and the update dialog
    # mark their selected row with `›` too, so only the cursor says that row is
    # the composer. Anything else with text on the last `›` row: a draft (a
    # popup row read so only ever refuses).
    for i in range(len(plain) - 1, -1, -1):
        if not re.match(r"^›(\s|$)", plain[i]):
            continue
        if plain[i][1:].strip() != "":
            return ("draft", "")
        if allt[i][1:].strip() == "":
            return ("unknown", NO_BOX)
        if not c:
            return ("unknown", "could not read the cursor")
        if c["inMode"]:
            return ("unknown", "the pane is in copy mode")
        if not c["visible"] or c["y"] != i:
            return ("unknown", NO_CURSOR)
        # (Codex 0.177 frames the composer: a rule right above and right
        # below the placeholder row is that frame, not more composer.)
        framed = (i > 0 and i + 1 < len(allt) and RULE_RE.match(allt[i - 1].strip())
                  and RULE_RE.match(allt[i + 1].strip()))
        if i + 1 < len(allt) and allt[i + 1].strip() != "" and not framed:
            return ("unknown", "its composer is taller than its placeholder row")
        return ("empty", "")
    return ("unknown", NO_BOX)

OC_BOTTOM = re.compile(r"^( *)╹(▀{4,})")
OC_PLACEHOLDER = re.compile(r"^(Ask anything|Run a command)\b")
OC_PROMPT_UI = [re.compile(r"^△\s+(Permission required|Always allow|Reject permission)\b"),
                re.compile(r"\bAllow once\s+Allow always\s+Reject\b"),
                re.compile(r"^Tell OpenCode what to do differently\b"),
                re.compile(r"^\d+\.\s+(\[[ ✓]\]\s+)?Type your own answer\b")]

def opencode_box(lines, cur):
    if not cur:
        return ("unknown", "could not read the cursor")
    if cur["inMode"]:
        return ("unknown", "the pane is in copy mode")
    for l in lines:
        s = re.sub(r"^[\s┃│▌▐|]+", "", l).rstrip()
        if any(r.search(s) for r in OC_PROMPT_UI):
            return ("unknown", "a permission or question prompt is up")
    for b in range(len(lines) - 1, 0, -1):
        m = OC_BOTTOM.match(lines[b])
        if not m:
            continue
        col, width = len(m.group(1)), len(m.group(2))
        inner = lambda l: l[col + 1:col + 1 + width]
        barred = lambda l: l[col:col + 1] == "┃" and l[:col].strip() == ""
        top = b
        while top > 0 and barred(lines[top - 1]):
            top -= 1
        status = b - 1
        if status - top < 1:
            return ("unknown", NO_BOX)
        if not cur["visible"] or cur["y"] < top or cur["y"] >= status:
            return ("unknown", NO_CURSOR)
        rows = [inner(l).rstrip() for l in lines[top:status]]
        body = "\n".join(rows).strip()
        if not body:
            return ("empty", "")
        after = inner(lines[status])
        input_col = col + 1 + (len(after) - len(after.lstrip()))
        at = next((k for k, r in enumerate(rows) if r.strip()), -1)
        if OC_PLACEHOLDER.match(body) and cur["y"] == top + at and cur["x"] == input_col:
            return ("empty", "")
        return ("draft", "")
    return ("unknown", NO_BOX)

def palette_rgb(n):
    if 232 <= n <= 255:
        v = 8 + 10 * (n - 232)
        return "%d,%d,%d" % (v, v, v)
    if 16 <= n <= 231:
        c = [(n - 16) // 36, (n - 16) // 6 % 6, (n - 16) % 6]
        return ",".join(str(55 + 40 * x if x else 0) for x in c)
    return "?"

def styled_screen(raw):
    lines, inks = [], []
    for line in raw.split("\n"):
        fg, dim, text, ink, last = "", False, [], [], 0
        def put(s):
            for ch in s:
                if ch == "\r":
                    continue
                text.append(" " if ch == "\xa0" else ch)
                ink.append((fg, dim))
        for m in ESC_RE.finditer(line):
            put(line[last:m.start()])
            last = m.end()
            if m.group(1) is None:
                continue
            ps = ["0"] if m.group(1) == "" else m.group(1).split(";")
            i = 0
            while i < len(ps):
                sub = ps[i].split(":")
                c = int(sub[0]) if sub[0].isdigit() else 0
                if c in (38, 48, 58):
                    v = "?"
                    nx = lambda k: ps[i + k] if i + k < len(ps) else ""
                    if len(sub) > 1:
                        v = ",".join(sub[-3:]) if sub[1] == "2" else palette_rgb(int(sub[2])) if sub[1] == "5" and sub[2:3] and sub[2].isdigit() else "?"
                    elif nx(1) == "2":
                        v = ",".join(ps[i + 2:i + 5]); i += 4
                    elif nx(1) == "5":
                        v = palette_rgb(int(nx(2))) if nx(2).isdigit() else "?"; i += 2
                    if c == 38:
                        fg = v
                elif c == 0:
                    fg, dim = "", False
                elif c == 39:
                    fg = ""
                elif c == 2:
                    dim = True
                elif c == 22:
                    dim = False
                elif 30 <= c <= 37 or 90 <= c <= 97:
                    fg = "?"
                i += 1
        put(line[last:])
        lines.append("".join(text))
        inks.append(ink)
    return lines, inks

def grey_level(fg):
    try:
        c = [float(x) for x in fg.split(",")]
    except ValueError:
        return None
    if len(c) != 3:
        return None
    return sum(c) / 3 if max(c) - min(c) <= 8 else None

GROK_BOTTOM = re.compile(r"^( *)╰─.*╯\s*$")
GROK_CHIP = re.compile(r"\[(Pasted: \d+ lines?|Image #\d+)\]")
SCROLL = re.compile(r"[▁-█▐▌]")

def grok_box(lines, cur, inks):
    if not cur:
        return ("unknown", "could not read the cursor")
    if cur["inMode"]:
        return ("unknown", "the pane is in copy mode")
    for b in range(len(lines) - 1, 0, -1):
        m = GROK_BOTTOM.match(lines[b])
        if not m:
            continue
        col = len(m.group(1))
        right = lines[b].rfind("╯")
        barred = lambda l: l[col:col + 1] == "│" and l[:col].strip() == ""
        top = b - 1
        while top >= 0 and barred(lines[top]):
            top -= 1
        if top < 0 or lines[top][col:col + 1] != "╭" or top + 1 >= b:
            return ("unknown", NO_BOX)
        if not cur["visible"] or cur["y"] <= top or cur["y"] >= b or cur["x"] <= col or cur["x"] >= right:
            return ("unknown", NO_CURSOR)
        bars = []
        for l in lines[top + 1:b]:
            r = l.rfind("│")
            bars.append(r if r > col else len(l))
        rows = [re.sub(r"\s*[▁-█▐▌]?\s*$", "", l[col + 1:bars[k]]) for k, l in enumerate(lines[top + 1:b])]
        first = rows[0].lstrip()
        if first.startswith("!"):
            return ("unknown", "the prompt box is in shell mode")
        if not first.startswith("❯"):
            return ("unknown", NO_BOX)
        off = rows[0].find("❯") + 2
        more = [r if r[:off].strip() else r[off:] for r in rows[1:]]
        body = "\n".join([first[1:]] + more).strip()
        if not body:
            return ("empty", "")
        start = col + 1 + off
        if cur["y"] == top + 1 and cur["x"] == start and not GROK_CHIP.search(body):
            y0 = top + 1
            pi = bars[0] - 1
            pad = grey_level(inks[y0][pi][0]) if 0 <= pi < len(lines[y0]) and lines[y0][pi] == " " and pi < len(inks[y0]) else None
            def ghost(k):
                g = grey_level(k[0])
                return k[1] or (pad is not None and g is not None and abs(g - pad) >= 48)
            ok = True
            for y in range(y0, b):
                for x in range(start, bars[y - y0]):
                    ch = lines[y][x] if x < len(lines[y]) else " "
                    if ch != " " and not SCROLL.match(ch) and not (x < len(inks[y]) and ghost(inks[y][x])):
                        ok = False
                        break
                if not ok:
                    break
            if ok:
                return ("empty", "")
        return ("draft", "")
    return ("unknown", NO_BOX)

def ruled_box(raw, prompt, cur):
    if not cur:
        return ("unknown", "could not read the cursor")
    if cur["inMode"]:
        return ("unknown", "the pane is in copy mode")
    plain = [strip_ansi(l).replace("\xa0", " ") for l in raw]
    is_rule = lambda l: bool(RULE_RE.match(l.strip()))
    for i in range(len(plain) - 2, 0, -1):
        if not (plain[i] == prompt or plain[i].startswith(prompt + " ")) or not is_rule(plain[i - 1]):
            continue
        j = i + 1
        while j < len(plain) and not is_rule(plain[j]):
            j += 1
        if j >= len(plain):
            continue
        if not cur["visible"] or cur["y"] < i or cur["y"] >= j:
            return ("unknown", NO_CURSOR)
        rows = [undim(l, True) for l in raw[i:j]]
        body = "\n".join([rows[0].lstrip()[len(prompt):]] + rows[1:]).strip()
        return ("draft", "") if body else ("empty", "")
    return ("unknown", NO_BOX)

def box(kind, path, cur):
    try:
        raw = open(path, encoding="utf-8", errors="replace").read()
    except OSError:
        print("its screen could not be read")
        return 2
    if raw.endswith("\n"):
        raw = raw[:-1]
    lines, c = raw.split("\n"), cursor(cur)
    if kind == "codex":
        st, why = codex_box([undim(l) for l in lines], [strip_ansi(l).replace("\xa0", " ") for l in lines], c)
    elif kind == "opencode":
        st, why = opencode_box([strip_ansi(l).replace("\xa0", " ") for l in lines], c)
    elif kind == "grok":
        sl, si = styled_screen(raw)
        st, why = grok_box(sl, c, si)
    elif kind in ("copilot", "agy"):
        st, why = ruled_box(lines, "❯" if kind == "copilot" else ">", c)
    else:
        print("no composer reader for %s" % kind)
        return 2
    if st == "empty":
        return 0
    if st == "draft":
        return 3
    print(why)
    return 2

# `codexsame CAPTURE DUMP`: what Ctrl+G handed codex-editor (DUMP) is the
# composer on screen (CAPTURE, as box reads it): the top row of the composer
# (the last `›` row; in a tall draft the top visible one, its `↑` off) is in
# it, blanks run together (a tab shows as blanks). A paste chip comes out
# expanded: the text before it must be there, the dump at least as long as
# the chips on that row say, and no chip left in it unexpanded. An image
# placeholder anywhere: no (the image would not come back). 0 = yes, 1 = no.
def codexsame(path, dump):
    try:
        raw = open(path, encoding="utf-8", errors="replace").read()
        text = open(dump, encoding="utf-8", errors="replace").read()
    except OSError:
        return 1
    norm = lambda s: re.sub(r"\s+", " ", s).strip()
    if re.search(r"\[Image\b", text) or re.search(r"\[Pasted Content", text) or not norm(text):
        return 1
    for l in reversed(raw.rstrip("\n").split("\n")):
        p = undim(l)
        if not re.match(r"^›(\s|$)", p):
            continue
        row = norm(re.sub(r"[↑↓]\s*$", "", p[1:].rstrip()))
        if not row or "[Image" in row:
            return 1
        if "[Pasted Content" in row:
            chips = [int(n) for n in re.findall(r"\[Pasted Content (\d+) chars?\]", row)]
            if not chips or len(text) < sum(chips):
                return 1
            row = norm(row.split("[Pasted Content", 1)[0])
        return 0 if row in norm(text) else 1
    return 1

# `codexpop CAPTURE`: 0 = no popup (a / @ or $ menu) over the composer, so Enter
# submits it; 1 = one is up (Enter would pick from it), or no composer. As
# tmux-mcp codexPopup reads it (its rows, or its key hint, right above the top
# rule of the frame, dim text kept); a composer taller than the screen shows none.
POPUP = [re.compile(r"\besc close\b"), re.compile(r"^[›\s]\s*/[\w-]+\s{2,}\S")]
def codexpop(path):
    raw = open(path, encoding="utf-8", errors="replace").read().rstrip("\n").split("\n")
    allt = [strip_ansi(l).replace("\xa0", " ") for l in raw]
    for i in range(len(allt) - 1, -1, -1):
        if not re.match(r"^›(\s|$)", allt[i]):
            continue
        if i == 0 or not RULE_RE.match(allt[i - 1].strip()):
            return 0
        for k in range(i - 2, max(i - 16, -1), -1):
            if allt[k].strip() == "":
                break
            if any(r.search(allt[k]) for r in POPUP):
                return 1
        return 0
    return 1

# `trimsplit FILE BODY TAIL`: the text of FILE with its trailing whitespace off
# (BODY: what Codex keeps of an editor file, by the White_Space of Rust trim_end)
# and that whitespace (TAIL), byte for byte.
def trimsplit(path, body, tail):
    s = open(path, "rb").read().decode("utf-8", "surrogateescape")
    ws = "\t\n\x0b\x0c\r \x85\xa0                　"
    b = s.rstrip(ws)
    os.umask(0o077)
    open(body, "wb").write(b.encode("utf-8", "surrogateescape"))
    open(tail, "wb").write(s[len(b):].encode("utf-8", "surrogateescape"))

# `codexlook LOOK MESSAGE`: LOOK is "x,y" (the cursor) and the capture taken
# with it. Out: that "x,y", then x and the text in the composer. 0 = that text is
# MESSAGE alone (a tall one: its end, what fits), 4 = a popup is up over it (an
# Enter would pick from it), 1 = anything else, 2 = no composer. Blanks are not
# compared, nor a word joiner (codex_send adds one; it shows as nothing).
def codexlook(path, msg):
    at, raw = (open(path, encoding="utf-8", errors="replace").read().split("\n", 1) + [""])[:2]
    rows = raw.rstrip("\n").split("\n")
    top = next((i for i in range(len(rows) - 1, -1, -1) if re.match(r"^›(\s|$)", strip_ansi(rows[i]))), None)
    if top is None:
        return 2
    end = next((i for i in range(top + 1, len(rows)) if RULE_RE.match(strip_ansi(rows[i]).strip())), None)
    if end is None:   # no frame: up to the last blank row (the status line is under it)
        end = next((i for i in range(len(rows) - 1, top, -1) if not strip_ansi(rows[i]).strip()), len(rows))
    bare = lambda t: re.sub(r"[\s\u2060]+", "", t)
    text = bare("".join(re.sub(r"\s[↑↓]\s*$", "", undim(l)) for l in rows[top:end])[1:])
    print(at)
    print(at.split(",")[0], text)
    with tempfile.NamedTemporaryFile("w", encoding="utf-8") as f:
        f.write(raw); f.flush()
        if codexpop(f.name):
            return 4
    want = bare(open(msg, encoding="utf-8", errors="replace").read())
    return 0 if text and want.endswith(text) else 1

# `codexsaid PID ROLLOUT SINCE MESSAGE`: 0 = the session of the codex PID (its
# codex-session-track record rollout, or ROLLOUT, the window option) has a user
# message since SINCE that holds MESSAGE. Looks for up to 3 s.
def codexsaid(pid, rollout, since, msg):
    d = os.environ.get("TMUX_ASSISTANT_RESURRECT_DIR") or os.path.join(
        os.environ.get("XDG_RUNTIME_DIR") or os.environ.get("TMPDIR") or "/tmp", "tmux-assistant-resurrect")
    files = {rollout}
    try:
        files.add(json.load(open(os.path.join(d, "codex-%s.json" % pid))).get("transcript_path"))
    except (OSError, ValueError, AttributeError):
        pass
    want = open(msg, encoding="utf-8", errors="replace").read().strip()
    for n in range(10):
        time.sleep(0.3 if n else 0)
        for f in files:
            try:
                with open(f or "", "rb") as h:
                    h.seek(max(0, os.path.getsize(f) - 2000000))
                    lines = h.read().decode("utf-8", "replace").split("\n")
            except OSError:
                continue
            for l in lines:
                try:
                    j = json.loads(l)
                    p = j["payload"]
                    if (epoch(j["timestamp"]) or 0) < float(since):
                        continue
                    said = p.get("message") if p.get("type") == "user_message" else \
                        "\n".join(c.get("text", "") for c in p["content"]) if p.get("role") == "user" else ""
                except (ValueError, KeyError, TypeError, AttributeError):
                    continue
                if want and want in (said or ""):
                    return 0
    return 1

sys.exit({"sessions": sessions, "scan": scan, "tick": tick, "pausetick": pausetick, "claudetick": claudetick, "bg": bg,
          "setmodel": setmodel, "jset": jset, "jload": jload, "sset": _guard_sset, "sload": sload,
          "box": box, "codexsame": codexsame, "codexpop": codexpop, "codexlook": codexlook, "codexsaid": codexsaid, "trimsplit": trimsplit}[sys.argv[1]](*sys.argv[2:]) or 0)
' "$@"
}

# `box_read <pane> <kind>`: the composer of a codex, opencode, grok, copilot or
# agy TUI, read from its screen (helper box). 0 empty, 3 a draft, 2 cannot
# tell (why on stdout): never guessed empty. Any tmux server (it reads one
# pane): the `box` verb runs it for stash.sh's park guard before the server
# rule below.
box_read() {   # <pane> <kind>
    local tmp cur out rc
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-sleep-box.XXXXXX") || { echo "its screen could not be read"; return 2; }
    cur=$(tmux display-message -p -t "$1" '#{cursor_x},#{cursor_y},#{cursor_flag},#{pane_in_mode}' 2>/dev/null) \
        && tmux capture-pane -e -p -t "$1" >"$tmp" 2>/dev/null || { rm -f "$tmp"; echo "its screen could not be captured"; return 2; }
    out=$(helper box "$2" "$tmp" "$cur" 2>/dev/null); rc=$?
    rm -f "$tmp"
    [ -n "$out" ] && printf '%s\n' "$out"
    case "$rc" in 0|3) return "$rc" ;; esac
    return 2
}
if [ "$verb" = box ]; then
    case "$only" in %*[!0-9]*|%|'') echo "agent-refresh.sh: box needs a pane id (%12) and a kind" >&2; exit 2 ;; %*) ;; *) echo "agent-refresh.sh: box needs a pane id (%12) and a kind" >&2; exit 2 ;; esac
    box_read "$only" "$box_kind"
    exit $?
fi

# --- the server ----------------------------------------------------------------
# Only ever the default server, by exact path (assistant-restore.sh's rule and
# reasons): a private test server, under any TMUX_TMPDIR, is never it.
resolved_path() {
    local d
    d="$(cd -P "${1%/*}" 2>/dev/null && pwd -P)" || return 1
    printf '%s/%s' "$d" "${1##*/}"
}
server=$(tmux list-windows -a -F "#{socket_path}${US}#{start_time}" 2>/dev/null | head -1)
# (A sleep verb's 3 is a refusal, or "not asleep", only: no server is 1.)
if [ -z "$server" ]; then
    say "skip: no tmux server"
    case "$verb" in once|_codex_draft) exit 3 ;; sleep|wake) exit 1 ;; esac
    exit 0
fi
SOCKET=${server%%"$US"*}
SERVER_START=${server#*"$US"}
sock_real="$(resolved_path "$SOCKET")" || sock_real=""
default_real="$(resolved_path "/private/tmp/tmux-$UID/default")" || default_real="/private/tmp/tmux-$UID/default"
allow_real=""
[ -n "${AGENT_REFRESH_ALLOW_SOCKET:-}" ] && allow_real="$(resolved_path "$AGENT_REFRESH_ALLOW_SOCKET")"
if [ -z "$sock_real" ] || { [ "$sock_real" != "$default_real" ] && [ "$sock_real" != "$allow_real" ]; }; then
    say "skip: not the default tmux server: ${SOCKET:-?}"
    case "$verb" in once|_codex_draft) exit 3 ;; sleep|wake) exit 1 ;; esac
    exit 0
fi

# --- windows ---------------------------------------------------------------------
# One row per window (its active pane's fields: a candidate has one pane).
# Free text last. No state here: that is agent-status's (status_ok). FAMILY:
# either side of a delegation (the links, not their state).
FAMILY="#{?#{||:#{@agent_child},#{@agent_parent}},delegated-child,#{?#{@agent_kids},delegating,}}"
HIDDEN="#{?#{||:#{@space_hidden},#{m:* #{session_name} *, stash agents scratch btop-popup pending master #{@space_hidden_sessions} }},1,0}"
# Sleep's family sides (docs/agent-sleep.md "Families"): a CHILD has a link
# up or an agent-spawn id, a PARENT children of its own (or under a child).
SIDES="#{?#{||:#{@agent_child},#{||:#{@agent_parent},#{@agent_spawn_id}}},1,}${US}#{?#{||:#{@agent_kids},#{@agent_kids_sub}},1,}${US}#{@agent_spawn_id}"
ROW_FMT="#{window_id}${US}#{session_name}${US}${HIDDEN}${US}#{@space_home}${US}#{window_panes}${US}#{window_linked_sessions}${US}#{window_active_clients}${US}#{pane_id}${US}#{pane_pid}${US}#{pane_tty}${US}#{@agent_kind}${US}#{@agent_harness}${US}#{@agent_since}${US}#{@agent_key}${US}${FAMILY}${US}#{@agent_asleep}${US}#{@agent_woke}${US}${SIDES}${US}#{?#{@agent_summary},#{@agent_summary},#{window_name}}"

all_rows() { tmux list-windows -a -F "$ROW_FMT" 2>/dev/null; }
row_of() { all_rows | awk -F"$US" -v w="$1" '$1 == w { print; exit }'; }
parse_row() {
    IFS="$US" read -r r_win r_sess r_hidden r_home r_panes r_linked r_clients r_pane r_ppid _ r_kind r_harness r_since r_key r_family r_asleep r_woke r_child r_parent r_spawn r_title <<<"$1"
    # The kind sleep knows it as (closed-tabs.sh's tool name; abby is its
    # own: a claude kind with @agent_harness abby).
    r_skind=$r_kind
    [ "$r_kind" = claude ] && [ "$r_harness" = abby ] && r_skind=abby
    # Sleep dates idle time by the epoch of any stamp, whatever its word, as
    # long as agent-status shows idle, or by the last wake (@agent_woke, the
    # engine's own stamp) when that is later (docs/agent-sleep.md).
    r_sepoch=${r_since%% *}
    case "$r_sepoch" in ''|*[!0-9]*) r_sepoch="" ;; *) r_sepoch=$((10#$r_sepoch)) ;; esac
    case "$r_woke" in ''|*[!0-9]*) ;; *) [ -n "$r_sepoch" ] && [ "$((10#$r_woke))" -gt "$r_sepoch" ] && r_sepoch=$((10#$r_woke)) ;; esac
    r_sidle=""
    [ -n "$r_sepoch" ] && r_sidle=$(( $(now) - r_sepoch ))
    # Idle since when: only an `<epoch> idle` stamp dates it (a timestamp
    # read, not a state: whether it shows idle is agent-status's). Any other
    # stamp (`<epoch> done` left by a done put back, a running one) gives no
    # epoch, so it is refused as "idle since when is unknown"
    # (docs/agent-refresh.md rule 3).
    case "$r_since" in *' idle') r_epoch=${r_since%% *} ;; *) r_epoch="" ;; esac
    case "$r_epoch" in ''|*[!0-9]*) r_epoch="" ;; *) r_epoch=$((10#$r_epoch)) ;; esac
    r_idle=""
    [ -n "$r_epoch" ] && r_idle=$(( $(now) - r_epoch ))
    return 0
}

WHY=""
no() { WHY="$*"; return 1; }

# The window's state is agent-status's (agent-state contract section 3), never
# read here: it must SHOW idle (seen, nothing asked, not paused or limited,
# nothing running) and be safe_to_close --deep (nothing of its own or of its
# subagents out, no pause set holding it, no caffeinate child). One batch for
# both. Missing, failing or slow: refused, never guessed safe.
AS="${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}"
status_line() {   # <batch line> -> st_code st_value st_why
    st_code=${1%%$'\t'*}; st_why=${1#*$'\t'}; st_value=${st_why%%$'\t'*}; st_why=${st_why#*$'\t'}
}
status_ok() {   # <window>
    local out
    # shellcheck disable=SC2016  # the inner sh expands them
    out=$(bounded 20 sh -c 'printf "%s show=idle\n%s safe_to_close\n" "$1" "$1" | "$2" batch --deep' _ "$1" "$AS" 2>/dev/null) \
        && case "$out" in *$'\n'*) ;; *) false ;; esac || { no "agent-status unavailable"; return 1; }
    status_line "${out%%$'\n'*}"
    case "$st_code" in 0) ;; 1) no "state ${st_value:-unset}"; return 1 ;; *) no "agent-status: $st_why"; return 1 ;; esac
    status_line "${out#*$'\n'}"
    case "$st_code" in 0) ;; 1) no "$st_why"; return 1 ;; *) no "agent-status: $st_why"; return 1 ;; esac
}
# Shows idle now (the draft path's last re-check, seconds after last_look's
# row_ok; no --deep). 1 = WHY: shows something else, or agent-status could
# not say (2 broken source, 3 window gone, a timeout): never acted on.
still_idle() {   # <window>
    local out rc
    out=$(bounded 20 "$AS" check "$1" show=idle 2>/dev/null); rc=$?
    case "$rc" in
        0) return 0 ;;
        1) no "it was just used (shows ${out%%$'\t'*})"; return 1 ;;
        *) no "agent-status could not say (exit $rc)"; return 1 ;;
    esac
}

# The cheap rules on the parsed row, then agent-status.
row_ok() {
    [ "$r_hidden" = 0 ] || { no "in a hidden space ($r_sess)"; return 1; }
    [ -z "$r_home" ] || { no "a home tab"; return 1; }
    [ "$r_panes" = 1 ] || { no "split tab"; return 1; }
    [ "${r_linked:-1}" -le 1 ] 2>/dev/null || { no "linked into several sessions"; return 1; }
    if [ "$MODE" = sleep ]; then
        # Every harness the workspace knows (docs/agent-sleep.md "Harnesses");
        # a family member by its own rules (sleep_status).
        case "$r_skind" in
            claude|abby|codex|opencode|grok|copilot|agy) ;;
            '') no "no agent"; return 1 ;;
            *) no "not an agent sleep knows (${r_skind})"; return 1 ;;
        esac
        case "$r_harness" in ''|claude|abby|"$r_kind") ;; *) no "harness $r_harness"; return 1 ;; esac
    else
        # Claude Code, and codex (judge_codex: a sleep and an at-once wake).
        case "$r_kind" in claude|codex) ;; *) no "not Claude Code or codex (${r_kind:-no agent})"; return 1 ;; esac
        case "$r_harness" in ''|"$r_kind") ;; *) no "harness $r_harness"; return 1 ;; esac
        [ -z "$r_family" ] || { no "$r_family"; return 1; }
    fi
    # Asleep (agent-sleep): no process to restart, and nothing to sleep again.
    [ -z "$r_asleep" ] || { no "asleep"; return 1; }
    if [ "$MODE" = sleep ]; then
        # By hand (`sleep @W`, a key) it may be the tab Mack is looking at.
        [ "${r_clients:-1}" = 0 ] || [ "$verb" = sleep ] || { no "on screen"; return 1; }
        [ -n "$r_sepoch" ] || { no "idle since when is unknown"; return 1; }
        if [ "$force_idle" = 0 ] && [ "$r_sidle" -lt "$SLEEP_MIN" ]; then
            no "idle under $(fmt_secs "$SLEEP_MIN")${PRESSED:+ (memory pressure)}"; return 1
        fi
        sleep_status "$r_win"
        return
    else
        [ "${r_clients:-1}" = 0 ] || { no "on screen"; return 1; }
        [ -n "$r_epoch" ] || { no "idle since when is unknown"; return 1; }
        if [ "$force_idle" = 0 ] && [ "$r_idle" -lt "$MIN_IDLE" ]; then
            no "idle under $((MIN_IDLE / 3600))h"; return 1
        fi
    fi
    status_ok "$r_win"
}
# Sleep's state rules, ONE agent-status batch (--deep): show=idle and
# safe_to_close as status_ok, and the family's (docs/agent-sleep.md
# "Families"): a child only once its spawn's turn is final and done
# (final_for_spawn), a parent only while no child of its family is busy
# (family_busy 0). Never derived here; missing or odd: refused. (r_child,
# r_parent: parse_row.)
sleep_status() {   # <window>
    local out l n=0 lines
    lines=$(printf '%s show=idle\n%s safe_to_close\n%s final_for_spawn\n%s family_busy\n' "$1" "$1" "$1" "$1")
    # shellcheck disable=SC2016  # the inner sh expands them
    out=$(bounded 20 sh -c 'printf "%s\n" "$1" | "$2" batch --deep' _ "$lines" "$AS" 2>/dev/null) \
        && [ "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" -ge 4 ] || { no "agent-status unavailable"; return 1; }
    while IFS= read -r l; do
        n=$((n + 1))
        status_line "$l"
        case "$n" in
            1) case "$st_code" in 0) ;; 1) no "state ${st_value:-unset}"; return 1 ;; *) no "agent-status: $st_why"; return 1 ;; esac ;;
            2) case "$st_code" in 0) ;; 1) no "$st_why"; return 1 ;; *) no "agent-status: $st_why"; return 1 ;; esac ;;
            3) [ -z "$r_child" ] && continue
               case "$st_code" in 0|1) ;; *) no "agent-status: $st_why"; return 1 ;; esac
               [ "$st_value" = "done" ] || { no "a subagent whose job is not over (final_for_spawn ${st_value:-null}${st_why:+: $st_why})"; return 1; } ;;
            4) [ -z "$r_parent" ] && continue
               case "$st_code" in 0|1) ;; *) no "agent-status: $st_why"; return 1 ;; esac
               [ "$st_value" = 0 ] || { no "a parent with a busy subagent (${st_why:-family_busy})"; return 1; } ;;
        esac
    done <<<"$out"
    return 0
}
fmt_secs() { if [ $(($1 % 3600)) = 0 ]; then printf '%dh' $(($1 / 3600)); else printf '%dm' $(($1 / 60)); fi; }

# --- processes -----------------------------------------------------------------
# The same process the sessions file was written by (not a reused pid): alive,
# with that start time (ps lstart; Claude Code writes it in UTC, local time is
# accepted too), and under <pane pid>.
same_proc() {   # <pid> <procStart>
    kill -0 "$1" 2>/dev/null || return 1
    [ -n "$2" ] || return 1
    local a b s
    # shellcheck disable=SC2086  # word-split on purpose: lstart's runs of blanks
    s=$(echo $2)
    # shellcheck disable=SC2046
    a=$(echo $(LC_ALL=C TZ=UTC0 ps -o lstart= -p "$1" 2>/dev/null))
    # shellcheck disable=SC2046
    b=$(echo $(LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null))
    [ "$a" = "$s" ] || [ "$b" = "$s" ]
}
under() {   # <pid> <ancestor>
    local p="$1" n=0
    while [ -n "$p" ] && [ "$p" != 0 ] && [ "$p" != 1 ] && [ "$n" -lt 30 ]; do
        [ "$p" = "$2" ] && return 0
        p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' ')
        n=$((n + 1))
    done
    return 1
}
# The one registered Claude Code of <window>, under <pane pid> → s_*; 1 = none,
# 2 = more than one, 3 = could not ask (never to be read as none).
session_in() {   # <window> <pane pid> [config dir: abby's]
    local rows pid sid ver status win cwd started pstart tp n=0
    s_pid="" s_sid="" s_ver="" s_status="" s_cwd="" s_started="" s_pstart="" s_tp="" s_tool=claude
    rows=$(helper sessions ${3:+"$3"} 2>/dev/null) || return 3
    while IFS="$US" read -r pid sid ver status win _ cwd started pstart tp; do
        [ "$win" = "$1" ] || continue
        same_proc "$pid" "$pstart" && under "$pid" "$2" || continue
        n=$((n + 1))
        s_pid=$pid s_sid=$sid s_ver=$ver s_status=$status s_cwd=$cwd s_started=$started s_pstart=$pstart s_tp=$tp
    done <<<"$rows"
    [ "$n" = 0 ] && return 1
    [ "$n" -gt 1 ] && return 2
    return 0
}
# Is <sid> held by any live Claude Code process? 0 yes, 1 no, 3 could not ask.
# With a kind (sleep): abby's config dir for abby; for the other harnesses, no
# registry to ask: any process whose argv names the id as a word (a resume's
# own `resume <sid>`, `-r <sid>`…; an opencode, whose title hides its argv,
# reads as not live).
sid_live() {   # <sid> [kind]
    local rows pid sid pstart
    case "${2:-claude}" in
        claude|abby) ;;
        *)  rows=$(ps -A -ww -o command= 2>/dev/null) || return 3
            case $'\n'"$(printf '%s\n' "$rows" | tr '\t=' '  ' | sed 's/$/ /')" in *" $1 "*) return 0 ;; esac
            return 1 ;;
    esac
    rows=$(helper sessions "$(kind_root "${2:-claude}")" 2>/dev/null) || return 3
    while IFS="$US" read -r pid sid _ _ _ _ _ _ pstart _; do
        [ "$sid" = "$1" ] && same_proc "$pid" "$pstart" && return 0
    done <<<"$rows"
    return 1
}
# A Claude Code kind's config dir (sessions, projects, settings).
kind_root() { case "$1" in abby) printf '%s' "$HOME/.claude-abby" ;; *) printf '%s' "$HOME/.claude" ;; esac; }
# closed-tabs.sh's name for the tool a sleep kind runs.
kind_tool() { case "$1" in abby) printf claude ;; *) printf '%s' "$1" ;; esac; }

# The one agent of <kind> in the pane (sleep) → s_* as session_in sets them
# (s_tool: the tool found; s_ver, s_started, s_tp: Claude Code only). claude
# and abby: their sessions files (session_in). The other harnesses have no
# registry of their own: closed-tabs.sh's lookup of the pane (resume_cmd: the
# process on its terminal, and its session from sources tied to that process
# only) → s_pid, s_sid (may be empty: not resolved yet), s_cwd, s_pstart (its
# lstart), and L_cmd, its resume command. 0 = an agent is there (another
# tool: s_tool says), 1 = none, 2 = two, 3 = could not ask.
agent_now() {   # <window> <pane> <pane pid> <kind>
    local out tool apid sid cmd cwd live tty
    s_live=""
    case "$4" in
        claude) session_in "$1" "$3"; return ;;
        abby) session_in "$1" "$3" "$HOME/.claude-abby"; return ;;
    esac
    s_pid="" s_sid="" s_ver="" s_status="" s_cwd="" s_started="" s_pstart="" s_tp="" s_tool="" L_cmd=""
    out=$(resume_cmd "$2") || return 3
    case "$out" in *"$US"*) ;; *) return 3 ;; esac
    IFS="$US" read -r tool apid sid cmd cwd live tty _ <<<"$out"
    [ -n "$tool" ] || return 1
    case "$apid" in ''|*[!0-9]*) return 3 ;; esac
    under "$apid" "$3" || return 1
    s_tool=$tool s_pid=$apid s_sid=$sid s_cwd=$cwd s_status=idle s_pstart=$(lstart "$apid") L_cmd=$cmd
    # s_live: the session it has open now (live_sid); a sleep needs s_sid too.
    s_live=$(live_sid "$tool" "$apid" "$tty" "$live")
    [ -n "$s_pstart" ] || return 1
    return 0
}
pane_shell() {   # <pane pid>: the shell's name, if it is one we can type to
    local w
    w=$(ps -o command= -p "$1" 2>/dev/null)
    w=${w%% *}; w=${w##*/}; w=${w#-}
    case "$w" in zsh|bash) printf '%s' "$w"; return 0 ;; esac
    printf '%s' "${w:-gone}"
    return 1
}
ps_num() { ps -o "$1=" -p "$2" 2>/dev/null | tr -d ' '; }
# The pane is still this window's, its process still that shell, and the shell is
# at a prompt: it holds its terminal and its line editor reads it (-icanon).
# → p_tty
at_prompt() {   # <pane> <pane pid> <window>
    local out
    out=$(tmux display-message -p -t "$1" "#{pane_pid}${US}#{window_id}${US}#{pane_dead}${US}#{pane_tty}" 2>/dev/null)
    case "$out" in "$2${US}$3${US}0${US}"/dev/*) p_tty=${out##*"$US"} ;; *) return 1 ;; esac
    pane_shell "$2" >/dev/null || return 1
    [ "$(ps_num tpgid "$2")" = "$2" ] && /bin/stty -f "$p_tty" -a 2>/dev/null | grep -q '[[:space:]]-icanon'
}

# --- versions ------------------------------------------------------------------
plain_version() {
    [[ $1 =~ ^[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}$ ]]
}
older() {   # <a> <b>: a < b
    local a b i x y
    IFS=. read -r -a a <<<"$1"
    IFS=. read -r -a b <<<"$2"
    for i in 0 1 2; do
        x=$((10#${a[i]})) y=$((10#${b[i]}))
        [ "$x" -lt "$y" ] && return 0
        [ "$x" -gt "$y" ] && return 1
    done
    return 1
}
# The installed version → INSTALLED; else 1 with WHY.
installed() {
    local link="$HOME/.local/bin/claude" t mt
    INSTALLED=""
    [ -L "$link" ] || { no "$link is no symlink"; return 1; }
    t=$(readlink "$link")
    case "$t" in /*) ;; *) t="$HOME/.local/bin/$t" ;; esac
    { [ -f "$t" ] && [ -x "$t" ]; } || { no "installed claude is not executable: $t"; return 1; }
    plain_version "${t##*/}" || { no "installed version unreadable: ${t##*/}"; return 1; }
    mt=$(stat -L -f %m "$t" 2>/dev/null)
    case "$mt" in ''|*[!0-9]*) no "installed claude cannot be read"; return 1 ;; esac
    [ $(( $(date +%s) - mt )) -gt "$MIN_INSTALL_AGE" ] || { no "installed ${t##*/} is under $((MIN_INSTALL_AGE / 60)) min old"; return 1; }
    INSTALLED=${t##*/}
}
# The installed codex package (bun's global install; AGENT_REFRESH_CODEX_PKG:
# its package.json, tests) → CODEX_INSTALLED (its version), CODEX_MTIME (when
# it was written: a codex started before runs an older one); else 1 with
# CODEX_WHY. Never fatal: Claude Code tabs go on without it.
codex_installed() {
    local p=${AGENT_REFRESH_CODEX_PKG:-$HOME/.bun/install/global/node_modules/@openai/codex/package.json} v mt
    CODEX_INSTALLED="" CODEX_MTIME="" CODEX_WHY=""
    [ -f "$p" ] || { CODEX_WHY="no installed codex package ($p)"; return 1; }
    v=$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$p" 2>/dev/null | head -n 1)
    plain_version "$v" || { CODEX_WHY="installed codex version unreadable: ${v:-none}"; return 1; }
    mt=$(stat -f %m "$p" 2>/dev/null)
    case "$mt" in ''|*[!0-9]*) CODEX_WHY="installed codex cannot be read"; return 1 ;; esac
    # Every install seen, "<mtime> <version>" (CODEX_INSTALLS): what a codex
    # started at a given time runs (judge_codex). Not by a dry run.
    if [ "$dry" = 0 ] && [ "$(tail -n 1 "$CODEX_INSTALLS" 2>/dev/null)" != "$mt $v" ]; then
        mkdir -p "$STATE_DIR" && printf '%s %s\n' "$mt" "$v" >>"$CODEX_INSTALLS"
        [ "$(wc -l <"$CODEX_INSTALLS" | tr -d ' ')" -le 200 ] \
            || { tail -n 100 "$CODEX_INSTALLS" >"$CODEX_INSTALLS.$$" && mv -f "$CODEX_INSTALLS.$$" "$CODEX_INSTALLS"; }
    fi
    [ $(( $(date +%s) - mt )) -ge "$CODEX_INSTALL_AGE" ] || { CODEX_WHY="installed codex $v is under $((CODEX_INSTALL_AGE / 60)) min old"; return 1; }
    CODEX_INSTALLED=$v CODEX_MTIME=$mt
}

# --- the tmux channel ------------------------------------------------------------
# A tab launched before tmux-mcp's channel (claude-channels.sh) is a candidate
# like an outdated one: its resume command (closed-tabs.sh's channels_q) adds
# the flag. No lib (CLAUDE_CHANNELS_LIB, for tests; tests' fake HOME has none):
# no such candidates.
CHANNEL_ENTRY="plugin:tmux-channel@tmux-mcp"
channel_on() {
    if [ -z "${CLAUDE_CHANNELS_ARG+x}" ]; then
        # shellcheck disable=SC1090
        . "${CLAUDE_CHANNELS_LIB:-$HOME/.config/tmux/scripts/claude-channels.sh}" 2>/dev/null || CLAUDE_CHANNELS_ARG=""
    fi
    case "${CLAUDE_CHANNELS_ARG:-}" in *"$CHANNEL_ENTRY"*) return 0 ;; esac
    return 1
}
# Its argv names the channel. Unreadable counts as having it (never a restart
# on a guess).
has_channel() {   # <pid>
    local a
    a=$(ps -ww -o command= -p "$1" 2>/dev/null) && [ -n "$a" ] || return 0
    case "$a" in *"$CHANNEL_ENTRY"*) return 0 ;; esac
    return 1
}

# --- the resume command ----------------------------------------------------------
# closed-tabs.sh's own lookup, read-only in a subshell that has sourced it
# (stash.sh's pin_dry_why does exactly this; `pinned-json` is a harmless verb
# on the way in). Prints "<tool> US <pid> US <sid> US <cmd> US <cwd>".
# Every harness exactly as `close --pin` resolves it (do_close): only sources
# tied to this process (agent_session with opencode's DB-by-cwd fallback off;
# codex's thread from codex_tied_sid, the plugin's cli_args when only that
# found it), the session's own cwd when it has one (grok, copilot, agy),
# else the pane's.
resume_cmd() {   # <pane>
    # shellcheck disable=SC2016  # the inner bash expands it
    bounded 30 bash -c '
        source "$1" pinned-json >/dev/null 2>&1 || exit 1
        set +e
        for f in agent_snapshot agent_session build_cmd; do declare -F "$f" >/dev/null || exit 1; done
        info=$(tmux display-message -p -t "$2" "#{pane_id}|#{pane_pid}|#{pane_tty}|#{pane_current_path}" 2>/dev/null)
        IFS="|" read -r pane_id pane_pid pane_tty cwd <<<"$info"
        [ -n "$pane_id" ] || exit 1
        tool="" apid="" args="" copy="" sid="" cli_args="" model="" env_json="" scwd="" cmd=""
        snap=$(agent_snapshot "$pane_pid" "$pane_tty")
        [ -n "$snap" ] && IFS=$'"'\\x1f'"' read -r tool apid args copy <<<"$snap"
        if [ -n "$tool" ]; then
            sess=$(agent_session "$tool" "$apid" "$args" "$cwd" "$copy" 0)
            [ -n "$sess" ] && IFS=$'"'\\x1f'"' read -r sid cli_args model env_json scwd <<<"$sess"
            if [ "$tool" = codex ]; then
                tied=""
                declare -F codex_tied_sid >/dev/null && tied=$(codex_tied_sid "$apid" "$pane_id" "$pane_tty")
                if [ -n "$tied" ] && [ -z "$sid" ]; then
                    cli_args="" model="" env_json="{}"
                    declare -F plugin_cli_args >/dev/null && cli_args=$(plugin_cli_args codex "$args")
                fi
                sid=$tied
            fi
            [ -n "$scwd" ] && [ -d "$scwd" ] && cwd=$scwd
            cmd=$(build_cmd "$tool" "$sid" "$cli_args" "$model" "$env_json")
        fi
        [ -n "$copy" ] && [ -d "$copy" ] && rm -rf "$copy"
        # codex: its tracker record alone (live_sid: the other harnesses).
        live=""
        [ "$tool" = codex ] && declare -F codex_tied_sid >/dev/null \
            && live=$(CODEX_TIED_SOURCES=tracker codex_tied_sid "$apid" "$pane_id" "$pane_tty")
        printf "%s\x1f%s\x1f%s\x1f%s\x1f%s\x1f%s\x1f%s\n" "$tool" "$apid" "$sid" "${cmd:-}" "$cwd" "$live" "$pane_tty"
    ' _ "$CLOSED_TABS_SH" "$1" 2>/dev/null
}
# The session a non-Claude harness has OPEN now, from the one source of each
# that follows a switch inside its TUI (/new, /resume), → stdout; nothing when
# it has none, or two. close --pin's lookup (resume_cmd) also falls back to
# what the agent was LAUNCHED on (argv) or to a record refiled only at a
# session's start or stop: right for reopening a closed tab, wrong for a tab
# that will be resumed in place. A sleep needs both to agree.
#   codex:    the thread Codex's own log says is on screen, else
#             codex-session-track's record (resume_cmd's 6th field), which
#             follows a /new or /resume from that thread's first prompt on.
#   grok:     ~/.grok/active_sessions.json's entry for the pid, which grok
#             itself rewrites on /new and /resume.
#   copilot:  the CLI's own session-state/<id>/inuse.<pid>.lock, held by a
#             copilot process on the pane's terminal (the Homebrew build runs
#             the CLI under a supervisor of the same name) for the session it
#             has open; exactly one.
#   agy:      the presence/<id>.lock the agy process holds open (lsof), the
#             conversation it has open; exactly one.
#   opencode: none. Its tracker plugin writes the last session with ANY event
#             (a subagent's child session too), and opening another session
#             in the TUI writes nothing: refused.
live_sid() {   # <tool> <pid> <pane tty> <codex tracker sid>
    local pids f q ids=""
    case "$1" in
        codex) printf '%s' "$4" ;;
        grok)
            f="${GROK_HOME:-$HOME/.grok}/active_sessions.json"
            [ -s "$f" ] || return 0
            jq -r --arg pid "$2" '(if type == "array" then . else [] end)
                | map(select((.pid | tostring) == $pid)) | last // {} | .session_id // empty' "$f" 2>/dev/null ;;
        copilot)
            pids=" $(ps -t "${3#/dev/}" -o pid=,command= 2>/dev/null \
                | awk '{ a = $2; sub(/.*\//, "", a); if (a == "copilot") printf "%s ", $1 }')"
            for f in "${COPILOT_HOME:-$HOME/.copilot}"/session-state/*/inuse.*.lock; do
                [ -e "$f" ] || continue
                q=${f##*/inuse.}; q=${q%.lock}
                case "$pids" in *" $q "*) ;; *) continue ;; esac
                f=${f%/inuse.*}; f=${f##*/}
                case " $ids " in *" $f "*) ;; *) ids="$ids${ids:+ }$f" ;; esac
            done
            case "$ids" in *' '*|'') ;; *) printf '%s' "$ids" ;; esac ;;
        agy)
            ids=$(lsof -a -p "$2" -Fn 2>/dev/null \
                | sed -n 's#^n.*/antigravity-cli/presence/\([0-9A-Fa-f-]*\)\.lock$#\1#p' | sort -u)
            case "$ids" in *[[:space:]]*|'') ;; *) printf '%s' "$ids" ;; esac ;;
    esac
}
# Text typed but not sent? stash.sh's own test (its `count` verb runs on the
# way in, harmlessly). 0 = yes, or cannot tell.
has_unsent() {   # <pane>
    # shellcheck disable=SC2016
    bounded 20 bash -c 'source "$1" count >/dev/null 2>&1; declare -F has_unsent_input >/dev/null || exit 0; has_unsent_input "$2"' \
        _ "$STASH_SH" "$1" 2>/dev/null
    case $? in 1) return 1 ;; *) return 0 ;; esac
}
# The composer of a codex, opencode, grok, copilot or agy TUI read EMPTY from
# the screen (helper box: tmux-mcp's per-harness readers). 1 = WHY: a draft,
# or it cannot be told (never guessed empty).
box_empty() {   # <pane> <kind>
    local out rc
    out=$(box_read "$1" "$2"); rc=$?
    case "$rc" in
        0) return 0 ;;
        3) no "unsent text in the agent's composer"; return 1 ;;
        *) no "can't read $2's composer${out:+: $out}"; return 1 ;;
    esac
}
# "draft": all but the composer (STASH_CHECK_ALLOW_DRAFT, `check` only).
stash_check() {   # <window> [draft]: silent 0 = clear; else WHY
    local out rc
    if [ "${2:-}" = draft ]; then
        out=$(bounded 60 env STASH_CHECK_ALLOW_DRAFT=1 bash "$STASH_SH" check "$1" 2>/dev/null); rc=$?
    else
        out=$(bounded 60 bash "$STASH_SH" check "$1" 2>/dev/null); rc=$?
    fi
    [ "$rc" = 0 ] && [ -z "$out" ] && return 0
    out=${out%%$'\n'*}
    no "stash: ${out:-check failed ($rc)}"
}

# --- MCP -----------------------------------------------------------------------
# Claude Code connects to its HTTP MCP servers once, at startup: a resume while
# one is down comes up without those tools (assistant-restore.sh). Loopback
# servers only; one try each. Prints the ones that do not answer.
mcp_down() {
    local urls u down=""
    if [ -n "${AGENT_REFRESH_MCP_URLS+x}" ]; then urls=$AGENT_REFRESH_MCP_URLS
    elif [ -f "$HOME/.claude.json" ]; then
        urls="$(bounded 10 jq -r '(.mcpServers // {})[] | select(.type == "http" or .type == "sse") | .url // empty
            | select(test("^https?://(127\\.0\\.0\\.1|localhost|\\[::1\\])[:/]"))' "$HOME/.claude.json" 2>/dev/null | tr '\n' ' ')"
    else urls=""
    fi
    for u in $urls; do
        [ "$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 "$u" 2>/dev/null)" = 000 ] && down="$down $u"
    done
    printf '%s' "${down# }"
}

# On battery below MIN_BATTERY: the charge, else nothing. No battery, or no
# answer, is not low.
low_battery() {
    bounded 10 "${AGENT_REFRESH_PMSET:-/usr/bin/pmset}" -g batt 2>/dev/null | awk -v min="$MIN_BATTERY" '
        /Battery Power/ { b = 1 }
        match($0, /[0-9]+%/) { p = substr($0, RSTART, RLENGTH - 1); got = 1 }
        END { if (b && got && p + 0 < min) print p }'
}

# --- one window, all the rules --------------------------------------------------
failed_before() { grep -qF -- "$1 $2 $3 " "$FAILED" 2>/dev/null; }
record_failed() {   # <window> <sid> <version> <why>
    mkdir -p "$STATE_DIR"
    printf '%s %s %s %s %s\n' "$1" "$2" "$3" "$(date +%s)" "$4" >>"$FAILED"
    if [ "$(wc -l <"$FAILED" | tr -d ' ')" -gt 400 ]; then
        tail -n 200 "$FAILED" >"$FAILED.$$" && mv -f "$FAILED.$$" "$FAILED"
    fi
}
journal_of() { printf '%s/%s.json' "$JOURNAL" "${1#@}"; }

# The parsed row's window, judged to the end: 0 = restart it, with c_cmd
# and s_* (c_draft: its draft is carried over); 1 = WHY. s_ver is set as soon
# as it is known.
judge() {
    local out tool apid sid rc tp shell model
    c_cmd="" c_draft="" c_why=""
    s_ver=""
    row_ok; rc=$?
    [ "$rc" = 0 ] || [ "$dry" = 1 ] || return 1
    if [ "$r_kind" = codex ]; then
        [ "$rc" = 0 ] || return 1
        judge_codex; return
    fi
    local row_why=$WHY
    session_in "$r_win" "$r_ppid"; local srch=$?
    [ "$rc" = 0 ] || { WHY=$row_why; return 1; }
    case "$srch" in
        1) no "no registered Claude Code process"; return 1 ;;
        2) no "two Claude Code processes"; return 1 ;;
        3) no "the session files could not be read"; return 1 ;;
    esac
    plain_version "$s_ver" || { no "running version unreadable: ${s_ver:-none}"; return 1; }
    if older "$s_ver" "$INSTALLED"; then
        c_why=version
    elif [ "$s_ver" = "$INSTALLED" ] && channel_on && ! has_channel "$s_pid"; then
        # Exactly the installed version: never onto an older one (a rolled-back
        # link, a tab from another, newer binary). Cheap refusal first for one
        # with a --channels of its own: the resume would keep it and add none.
        case " $(ps -ww -o command= -p "$s_pid" 2>/dev/null)" in
            *" --channels"*) no "launched with a --channels of its own"; return 1 ;;
        esac
        c_why=channel
    else
        no "up to date"; return 1
    fi
    case "$s_status" in idle|shell) ;; *) no "session status ${s_status:-unknown}"; return 1 ;; esac
    failed_before "$r_win" "$s_sid" "$INSTALLED" && { no "failed before on $INSTALLED (not retried)"; return 1; }
    [ -e "$(journal_of "$r_win")" ] && { no "a restart is already in flight"; return 1; }
    judge_process || return 1
    if [ "$c_why" = channel ]; then
        case "$c_cmd" in *"$CHANNEL_ENTRY"*) ;; *) no "its resume would not add the channel"; return 1 ;; esac
    fi
    return 0
}
# A codex tab past row_ok's refresh rules (off screen, idle MIN_IDLE, no
# family, agent-status idle and safe to close): outdated when its process
# started before the installed codex package was written AND the install it
# started on (codex_installed's record of every install seen) was another
# version (codex keeps no version of its own anywhere this can read, and a
# resume names no version either). Then a codex sleep's whole judge (sleep_judge, MODE=sleep: its
# composer read empty, its session tied to what is on screen, its own resume
# command): a draft refuses, as it does a codex sleep. 0 with
# s_*, c_cmd; 1 = WHY. The restart itself is codex_restart.
judge_codex() {
    local st rc m=$MODE started
    [ -n "$CODEX_INSTALLED" ] || { no "${CODEX_WHY:-no installed codex}"; return 1; }
    agent_now "$r_win" "$r_pane" "$r_ppid" codex
    case $? in
        0) ;;
        1) no "no codex process in the pane"; return 1 ;;
        2) no "two codex processes"; return 1 ;;
        *) no "its process could not be looked up"; return 1 ;;
    esac
    [ "$s_tool" = codex ] || { no "no codex found in the pane (${s_tool:-none})"; return 1; }
    # shellcheck disable=SC2086  # lstart's words
    st=$(LC_ALL=C date -j -f '%a %b %d %T %Y' "$(echo $s_pstart)" +%s 2>/dev/null)
    case "$st" in ''|*[!0-9]*) no "its start time is unreadable: ${s_pstart:-none}"; return 1 ;; esac
    s_ver="started $(date -r "$st" '+%Y-%m-%d %H:%M')"
    [ "$st" -lt "$CODEX_MTIME" ] || { no "up to date (codex $CODEX_INSTALLED, installed $(date -r "$CODEX_MTIME" '+%Y-%m-%d %H:%M'))"; return 1; }
    # What it runs: the last install seen (CODEX_INSTALLS) written before it
    # started. None seen that early: unknown, and never a restart on a guess;
    # the same version (a reinstall): up to date.
    started=$(sort -n "$CODEX_INSTALLS" 2>/dev/null | awk -v s="$st" '$1 ~ /^[0-9]+$/ && $1 <= s { v = $2 } END { print v }')
    [ -n "$started" ] || { no "its codex version is unknown (it started before any codex install agent-refresh has seen)"; return 1; }
    s_ver="codex $started"
    [ "$started" != "$CODEX_INSTALLED" ] || { no "up to date (codex $started, reinstalled since it started)"; return 1; }
    started=$s_ver
    c_why=version
    failed_before "$r_win" "$s_sid" "codex-$CODEX_INSTALLED" && { no "failed before on codex $CODEX_INSTALLED (not retried)"; return 1; }
    [ -e "$(journal_of "$r_win")" ] && { no "a restart is already in flight"; return 1; }
    [ -n "${SLEEP_MIN:-}" ] || sleep_min
    MODE=sleep
    sleep_judge; rc=$?
    MODE=$m
    s_ver=$started c_why=version
    [ "$rc" = 0 ] || return 1
    # A draft rides along as a Claude Code restart's does: once idle DRAFT_IDLE
    # (never --force-idle), read through codex-editor (sleep_keep_draft).
    if [ -n "$c_draft" ] && [ "${r_idle:-0}" -lt "$DRAFT_IDLE" ] 2>/dev/null; then
        no "unsent text in the agent's composer"; return 1
    fi
    return 0
}
# Restart the judged codex (judge_codex): put to sleep (sleep_one, its record
# and viewer, the kill, its line typed) and woken at once the way `wake` does
# it (the viewer signalled; this tick holds the lock, which sleep_wake would
# let go of), then up to 60 s for the new process of that session. 0 done, 3
# refused at the last moment (WHY), 1 failed: recorded (not retried on this
# version) and left asleep, its viewer up, for Mack or the sweep.
codex_restart() {
    local rc m=$MODE rec="$SLEEP_DIR/$s_sid.json" sid=$s_sid i=0 old=$s_pid
    MODE=sleep
    sleep_one; rc=$?
    MODE=$m
    case "$rc" in
        0) ;;
        3) return 3 ;;
        *) record_failed "$r_win" "$sid" "codex-$CODEX_INSTALLED" "its sleep did not settle"
           say "restart $r_win ($r_title): its sleep did not settle (rc $rc); the sleep sweep has it"
           return 1 ;;
    esac
    x_load "$rec" && viewer_in "$x_pane_pid" "$rec" || {
        record_failed "$r_win" "$sid" "codex-$CODEX_INSTALLED" "no viewer to wake"
        say "restart $r_win ($r_title): asleep, but no viewer to wake; the sleep sweep has it"
        return 1
    }
    woke_stamp
    xset "$rec" woke_seen "$(date +%s)"
    if ! kill -USR1 -- "-$VPID" 2>/dev/null && ! kill -USR1 "$VPID" 2>/dev/null && kill -0 "$VPID" 2>/dev/null; then
        record_failed "$r_win" "$sid" "codex-$CODEX_INSTALLED" "its viewer could not be signalled"
        say "restart $r_win ($r_title): asleep, its viewer could not be signalled"
        return 1
    fi
    while [ "$i" -lt 60 ]; do
        sleep 1
        i=$((i + 1))
        agent_now "$x_window" "$x_pane" "$x_pane_pid" codex || continue
        [ "$s_pid" != "$old" ] && x_ours || continue
        unmark; [ -f "$rec" ] && sleep_drop "$rec"
        say "restarted $x_window ($x_title): codex → $CODEX_INSTALLED, pid $old → $s_pid, session $sid"
        return 0
    done
    record_failed "$r_win" "$sid" "codex-$CODEX_INSTALLED" "not back after 60s"
    say "restart $x_window ($x_title): woken, not back after 60s; the sleep sweep has it"
    return 1
}
# What a restart and a sleep both judge once the window's one Claude Code is
# known (s_*): the pane, the process, what only it holds, the resume command
# (→ c_cmd; c_draft: its draft is carried over). MODE=sleep: claude's, abby's
# and codex's (the other harnesses refuse on a draft).
judge_process() {
    local rc
    JP_TD="" JP_PIDS=""
    judge_process_; rc=$?
    if [ -n "$JP_TD" ]; then
        # shellcheck disable=SC2086  # the pids, word-split
        wait $JP_PIDS 2>/dev/null
        rm -rf "$JP_TD"
    fi
    return "$rc"
}
judge_process_() {
    local out tool apid sid rc tp shell model
    [ -d "$s_cwd" ] || { no "its directory is gone: $s_cwd"; return 1; }

    # The agent must be the pane shell's foreground job: with no shell under it
    # the pane dies with it, and a suspended one has no prompt to return to.
    shell=$(pane_shell "$r_ppid") || { no "the pane runs $shell, not a shell"; return 1; }
    { [ "$(ps_num tpgid "$r_ppid")" != "$r_ppid" ] && [ "$(ps_num pgid "$s_pid")" = "$(ps_num tpgid "$r_ppid")" ]; } \
        || { no "not its shell's foreground job"; return 1; }

    # A Claude Code sleep by hand (a key: Mack waits on it): the three reads
    # further down run beside the stash check, and are judged in the same order.
    tp=$s_tp
    if [ "$verb" = sleep ] && [ -n "$tp" ] && { [ "$r_skind" = claude ] || [ "$r_skind" = abby ]; } \
        && JP_TD=$(mktemp -d "${TMPDIR:-/tmp}/agent-refresh-judge.XXXXXX" 2>/dev/null); then
        { helper scan "$tp" "${s_started:-0}" "$(now)" >"$JP_TD/scan" 2>/dev/null; echo $? >"$JP_TD/scan.rc"; } &
        JP_PIDS=$!
        { helper bg "$BG_PENDING" "$tp" "$s_sid" "${s_started:-0}" >/dev/null 2>&1; echo $? >"$JP_TD/bg.rc"; } &
        JP_PIDS="$JP_PIDS $!"
        { resume_cmd "$r_pane" >"$JP_TD/cmd" 2>/dev/null; } &
        JP_PIDS="$JP_PIDS $!"
    else
        JP_TD=""
    fi

    if ! stash_check "$r_win"; then
        # A draft is carried over: by a restart once idle long enough (never
        # --force-idle), by a Claude Code (claude, abby) or codex sleep on its
        # own idle rule (a codex refresh is a codex sleep: judge_codex holds it
        # to the restart's DRAFT_IDLE). Every other guard still holds. Codex's
        # is read through its editor (codex_read_draft), so only a codex
        # started with codex-editor as its $VISUAL carries one.
        case "$MODE:$r_skind" in refresh:claude|sleep:claude|sleep:abby|sleep:codex) ;; *) return 1 ;; esac
        case "$WHY" in *"unsent text in the agent's composer"*) ;; *) return 1 ;; esac
        [ "$MODE" = sleep ] || [ "$r_idle" -ge "$DRAFT_IDLE" ] || return 1
        if [ "$r_skind" = codex ]; then codex_editor_on "$s_pid" || return 1; fi
        stash_check "$r_win" draft || return 1
        c_draft=1
    fi

    # Sleep, a harness other than Claude Code (agent_now found it, s_*, L_cmd):
    # its composer read empty (stash.sh reads Claude's only), and its resume
    # command its own, ending in the session it was tied to. It has no
    # in-process timers we know of (ScheduleWakeup, crons, Monitors are Claude
    # Code's), so no scan.
    case "$MODE:$r_skind" in
        sleep:claude|sleep:abby|refresh:*) ;;
        *)
            if [ -n "$c_draft" ]; then
                # (codex: its draft, read at the kill by codex_read_draft.)
                box_read "$r_pane" "$r_skind" >/dev/null
                [ $? = 3 ] || { no "its composer changed while it was judged"; return 1; }
            else
                box_empty "$r_pane" "$r_skind" || return 1
            fi
            if [ "$r_skind" = codex ]; then
                local nt
                nt=$(codex_bg_terms "$s_pid" "$(tmux display-message -p -t "$r_pane" '#{pane_tty}' 2>/dev/null)")
                [ "$nt" = 0 ] || { no "background work still out ($nt codex background terminal(s) running)"; return 1; }
            fi
            [ "$s_tool" = "$r_skind" ] || { no "no $r_skind found in the pane"; return 1; }
            [ -n "$s_sid" ] || { no "couldn't tie its $r_skind session to this tab"; return 1; }
            # The session it would resume is the one it has open (live_sid), not
            # the one it was launched on before a /new or /resume.
            [ -n "$s_live" ] && [ "$s_live" = "$s_sid" ] \
                || { no "can't tie its $r_skind session to what is on screen (${s_live:-no live source}; lookup $s_sid)"; return 1; }
            c_cmd=$L_cmd
            case "$r_skind:$c_cmd" in
                codex:*" resume '$s_sid'"|opencode:*" -s '$s_sid'"|grok:*" -r '$s_sid'"|copilot:*" --resume '$s_sid'"|agy:*" --conversation '$s_sid'") ;;
                *) no "no resume command of $r_skind's own: ${c_cmd:-none}"; return 1 ;;
            esac
            case "$c_cmd$s_cwd" in *[[:cntrl:]]*) no "control characters in the resume command"; return 1 ;; esac
            return 0 ;;
    esac

    [ -n "$tp" ] || { no "its transcript is not under its directory (--resume would miss it)"; return 1; }
    if [ -n "$JP_TD" ]; then
        # shellcheck disable=SC2086
        wait $JP_PIDS 2>/dev/null
        out=$(cat "$JP_TD/scan" 2>/dev/null); rc=$(cat "$JP_TD/scan.rc" 2>/dev/null)
    else
        out=$(helper scan "$tp" "${s_started:-0}" "$(now)" 2>/dev/null); rc=$?
    fi
    case "$rc" in
        0) model=$out ;;
        3) no "$out"; return 1 ;;
        *) no "transcript could not be read"; return 1 ;;
    esac
    # What this process started and never saw finish, however quiet.
    if [ -n "$JP_TD" ]; then rc=$(cat "$JP_TD/bg.rc" 2>/dev/null)
    else helper bg "$BG_PENDING" "$tp" "$s_sid" "${s_started:-0}" >/dev/null 2>&1; rc=$?
    fi
    case "$rc" in
        0) ;;
        3) no "background work still out"; return 1 ;;
        *) no "agent-bg-pending could not be asked"; return 1 ;;
    esac

    # Resolved BEFORE the kill: Claude Code deletes its own records as it exits.
    if [ -n "$JP_TD" ]; then out=$(cat "$JP_TD/cmd" 2>/dev/null)
    else out=$(resume_cmd "$r_pane")
    fi
    IFS="$US" read -r tool apid sid c_cmd _ <<<"$out"
    [ "$tool" = claude ] || { no "no agent found in the pane"; return 1; }
    [ "$apid" = "$s_pid" ] || { no "the pane's agent is pid ${apid:-?}, its session file says $s_pid"; return 1; }
    [ "$sid" = "$s_sid" ] || { no "session ids disagree (${sid:-none} / $s_sid)"; return 1; }
    # abby (sleep only): closed-tabs.sh resumes it through abby, which
    # rebuilds its settings, model, effort and gateway guard itself (no
    # --model of ours, no flags to check).
    if [ "$MODE:$r_skind" = sleep:abby ]; then
        case "$c_cmd" in
            *"command abby --resume '$sid'"|*"command abby "*" --resume '$sid'") ;;
            *) no "no resume command of abby's own: ${c_cmd:-none}"; return 1 ;;
        esac
        case "$c_cmd$s_cwd" in *[[:cntrl:]]*) no "control characters in the resume command"; return 1 ;; esac
        return 0
    fi
    case "$c_cmd" in
        *"command claude "*" --resume '$sid'"|*"command claude --resume '$sid'") ;;
        *) no "no resume command of Claude Code's own"; return 1 ;;
    esac
    case "$c_cmd" in
        *"'-c'"*|*"'--continue'"*|*"'--fork-session'"*|*"'--session-id"*|*"'-w'"*|*"'--worktree"*|*"'--tmux"*|*"'-p'"*|*"'--print'"*|*"'--from-pr"*)
            no "launched with a flag that does not go with --resume: $c_cmd"; return 1 ;;
    esac
    # Its --model is the one it STARTED on; the resume gets the one it is on,
    # by tier name, so it comes back on that tier's newest version.
    c_cmd=$(helper setmodel "$c_cmd" "$model" 2>/dev/null); rc=$?
    case "$rc" in
        0) ;;
        3) no "$c_cmd"; return 1 ;;
        *) no "its model could not be set"; return 1 ;;
    esac
    case "$c_cmd$s_cwd" in *[[:cntrl:]]*) no "control characters in the resume command"; return 1 ;; esac
    return 0
}
# The leading space keeps it out of the shell's history.
resume_line() { printf ' clear; cd %s && %s' "$(squote "$1")" "$2"; }

# --- the restart ------------------------------------------------------------------
# A toast waits in toasts/ (one file each, the title on its first line) until a
# client was active within 10 min, is posted once, and is done: posted to
# nobody, and again, it would only push others out of notify.sh's few records.
post_toast() {   # <file>
    local h='#' title text kind=error ttl=3600 a t seen=""
    t=$(date +%s)
    while IFS= read -r a; do
        case "$a" in ''|*[!0-9]*) continue ;; esac
        [ $((t - a)) -lt 600 ] && seen=1
    done < <(tmux list-clients -F '#{client_activity}' 2>/dev/null)
    [ -n "$seen" ] || return 0
    { IFS= read -r title; IFS= read -r text; } <"$1"
    case "$title" in *restarting|*asleep) kind=warn ttl=120 ;; esac
    text=${text//$h/$h$h}   # notify.sh expands formats; ours never means one
    if [ -x "$NOTIFY_SH" ]; then
        bounded 10 "$NOTIFY_SH" -c '*' -k "$kind" -t "$ttl" -T "$title" -- "$text" >/dev/null 2>&1
    else
        bounded 10 zsh -f "$NOTIFY_SH" -c '*' -k "$kind" -t "$ttl" -T "$title" -- "$text" >/dev/null 2>&1
    fi
    rm -f "$1"
}
toast() {   # <title> <text> [file name]
    local f
    mkdir -p "$TOASTS"
    f="$TOASTS/${3:-$(date +%s)-$$-$RANDOM}"
    printf '%s\n%s\n' "$1" "$(printf '%s' "$2" | tr '\n' ' ')" >"$f" && post_toast "$f"
}
pending_toasts() {
    local f
    for f in "$TOASTS"/*; do [ -f "$f" ] && post_toast "$f"; done
    return 0
}

j_load() {   # <journal> → j_*; 1 = unreadable, 3 = could not ask
    local f out rc
    for f in window pane pane_pid pid sid cwd cmd line from to title ts server phase typed told draft draft_file draft_done why opts; do eval "j_$f=''"; done
    out=$(helper jload "$1" 2>/dev/null); rc=$?
    [ "$rc" -le 1 ] || return 3
    eval "$out"
    [ -n "$j_window" ] && [ -n "$j_pane" ] && [ -n "$j_pane_pid" ] && [ -n "$j_pid" ] && [ -n "$j_sid" ] && [ -n "$j_line" ]
}
# Gone for certain (a tmux that does not answer says nothing).
pane_gone() {
    local out
    out=$(tmux list-panes -a -F '#{pane_id}' 2>/dev/null) && [ -n "$out" ] || return 1
    case $'\n'"$out"$'\n' in *$'\n'"$j_pane"$'\n'*) return 1 ;; esac
    return 0
}
# The Claude Code in the window (s_*) is this journal's conversation: its id, or
# (a compaction gives a new one) started to resume that id.
ours() {
    [ "$s_sid" = "$j_sid" ] && return 0
    case "$(ps -ww -o command= -p "$s_pid" 2>/dev/null)" in *"--resume $j_sid"*|*"--resume=$j_sid"*) return 0 ;; esac
    return 1
}

# Gave up on the loaded journal: the record is kept in archive/, the (window,
# session, version) never tried again, and Mack told, with the command that
# brings it back by hand ("running": it is still or again up, no command).
fail() {   # <journal> <why> [running]
    rm -f "$TOASTS/restarting-${j_window#@}"
    record_failed "$j_window" "$j_sid" "$j_to" "$2"
    helper jset "$1" failed "$2" 2>/dev/null
    mkdir -p "$ARCHIVE"
    mv -f "$1" "$ARCHIVE/${j_window#@}-$(date +%s).json"
    # shellcheck disable=SC2012  # our own names
    ls -t "$ARCHIVE" 2>/dev/null | tail -n +51 | while IFS= read -r f; do rm -f "$ARCHIVE/$f"; done
    say "FAILED $j_window ($j_title): $2"
    if [ -n "${3:-}" ]; then toast "Agent restart" "$j_title: $2.$(draft_note)"
    else toast "Agent restart failed" "$j_title: $2.$(draft_note) Bring it back: cd $(squote "$j_cwd") && $j_cmd"; fi
}
# Where the loaded journal's draft waits, if it never went back.
draft_note() {
    [ -n "$j_draft_file" ] && [ -f "$j_draft_file" ] || return 0
    case "$j_draft_done" in back|handed) return 0 ;; esac
    printf ' Its unsent draft is in %s.' "$j_draft_file"
}

# Put the saved options back, if the tab is exactly as the restart left it:
# idle, no turn since (@agent_turn_start is unset by SessionEnd and set by
# every turn), its idle stamp the SessionStart's own (or already the old one).
# 0 put back (look again), 1 settled or moved on, 2 tmux did not answer.
restore_opts() {   # (s_started: the new process's start)
    local o v st turn since epoch old="" cur set=()
    while IFS= read -r -d $'\x1e' o; do
        v=${o#*"$US"}; o=${o%%"$US"*}
        [ -n "$v" ] || continue
        [ "$o" = @agent_since ] && old=$v
        # An argument ending in ; would end the tmux command.
        case "$v" in *';') v="${v%;}\\;" ;; esac
        [ "${#set[@]}" -gt 0 ] && set+=(';')
        set+=(set-option -w -t "$j_window" -- "$o" "$v")
    done < <(printf '%s\x1e' "$j_opts")
    cur=$(tmux display-message -p -t "$j_window" "#{@agent_state}${US}#{@agent_turn_start}${US}#{@agent_since}" 2>/dev/null) || return 2
    IFS="$US" read -r st turn since <<<"$cur"
    epoch=${since%% *}
    case "$epoch" in ''|*[!0-9]*) epoch=0 ;; esac
    if [ "$st" != idle ] || [ -n "$turn" ] || [ "$epoch" = 0 ] || [ $((epoch - s_started)) -gt "$RESTAMP_MAX" ]; then
        say "$j_window moved on (state ${st:-unset}): its options are left alone"
        return 1
    fi
    [ "${#set[@]}" -gt 0 ] || return 1
    tmux "${set[@]}" 2>/dev/null || return 2
    [ "$since" != "$old" ]   # 1 = it was already there: settled
}
RESTAMP_MAX=90   # s between a resumed process's start and its SessionStart

# --- the draft ---------------------------------------------------------------------
# The composer is stash.sh's claude_box, read from a `capture-pane -e` capture
# with its dim runs (a prompt suggestion) dropped: "❯ " opens its first row,
# two blanks indent the rest. box_rows: its rows, from a capture file; 2 = no
# box on screen, anything else = could not tell.
box_rows() {   # <capture file>
    # shellcheck disable=SC2016
    bounded 20 bash -c 'source "$1" count >/dev/null 2>&1; declare -F claude_box >/dev/null || exit 9; claude_box <"$2"' \
        _ "$STASH_SH" "$1" 2>/dev/null
}
# The draft in those rows (stdin), as printed by `composer_lines`: the prompt
# off, two leading blanks off the later rows only where both are there (so
# another indent never eats a typed character), trailing blanks off, blank rows
# at either end dropped. Exit 3: empty; 4: a placeholder chip, any `[… #N…]`
# (pasted or truncated text, an image, a guide: its content is not on screen);
# 5: a line long enough to have been wrapped.
composer_lines() {   # <max line length>
    awk -v max="$1" '
        { line[NR] = $0 }
        END {
            n = 0
            for (i = 1; i <= NR; i++) {
                s = line[i]
                if (i == 1) sub(/^❯ ?/, "", s)
                else sub(/^  /, "", s)
                sub(/[ \t]+$/, "", s)
                out[++n] = s
            }
            a = 1; while (a <= n && out[a] == "") a++
            b = n; while (b >= a && out[b] == "") b--
            if (a > b) exit 3
            for (i = a; i <= b; i++) {
                if (out[i] ~ /\[[^]]* #[0-9]/) exit 4
                if (length(out[i]) >= max) exit 5
            }
            for (i = a; i <= b; i++) print out[i]
        }'
}
# The window resized to read a draft, and its size before: "<window> <width>
# <height> <server start>" in SIZED from before the resize until it is put
# back, so a tick that died in between (even by SIGKILL) is undone by the next
# (unsize, from unlock and after the lock). resize-window pins window-size to
# manual, and with no client on its session unsetting that alone leaves it at
# the new size: it is resized back first.
SIZED="$STATE_DIR/resized"
size_up() {   # <window>
    local wh
    wh=$(tmux display-message -p -t "$1" '#{window_width} #{window_height}' 2>/dev/null) || return 1
    case "$wh" in *' '*) ;; *) return 1 ;; esac
    case "$wh" in *[!0-9\ ]*) return 1 ;; esac
    mkdir -p "$STATE_DIR" && printf '%s %s %s\n' "$1" "$wh" "$SERVER_START" >"$SIZED" || return 1
    tmux resize-window -t "$1" -x "$DRAFT_COLS" -y "$DRAFT_ROWS" >/dev/null 2>&1
}
unsize() {
    local w x y srv out
    [ -f "$SIZED" ] || return 0
    read -r w x y srv <"$SIZED"
    if [ "$srv" != "$SERVER_START" ]; then rm -f "$SIZED"; return 0; fi   # another server's window
    if tmux resize-window -t "$w" -x "$x" -y "$y" >/dev/null 2>&1 \
            && tmux set-option -uw -t "$w" window-size >/dev/null 2>&1; then
        rm -f "$SIZED"; return 0
    fi
    # Gone for certain: nothing to put back. (A tmux that does not answer: later.)
    out=$(tmux list-windows -a -F '#{window_id}' 2>/dev/null) && [ -n "$out" ] || return 0
    case $'\n'"$out"$'\n' in *$'\n'"$w"$'\n'*) ;; *) rm -f "$SIZED" ;; esac
    return 0
}
# How wide the widest rule in a capture file is (in ─).
rule_width() {   # <capture file>
    awk '{ n = gsub(/─/, ""); if (n > m) m = n } END { print m + 0 }' "$1"
}
# Read the draft whole → DRAFT; 1 = WHY. The window (off screen) is made wide
# and tall first, as stash.sh's snapshot_pane does: the TUI hard-wraps the
# composer, so at its own width a long line would come back broken in two.
# Accepted once the TUI has redrawn at that width (its rules nearly that wide)
# and the box reads the same twice (only the box: a status line may tick).
read_draft() {   # <window> <pane>
    local cur="" prev i=0 rc box="" tmp wide=0
    DRAFT=""
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-refresh-draft.XXXXXX") || { no "its draft could not be read"; return 1; }
    if ! size_up "$1"; then
        unsize; rm -f "$tmp"; no "its window could not be resized to read the draft"; return 1
    fi
    sleep 0.6
    while :; do
        prev=$cur
        if ! tmux capture-pane -ep -t "$2" >"$tmp" 2>/dev/null; then cur=""; rc=9; break; fi
        box=$(box_rows "$tmp"); rc=$?
        wide=$(rule_width "$tmp")
        cur="$rc $wide"$'\n'"$box"
        [ "$cur" = "$prev" ] && break
        i=$((i + 1))
        [ "$i" -lt 8 ] || { rc=8; break; }
        sleep 0.3
    done
    unsize
    rm -f "$tmp"
    if [ "$rc" = 0 ] && [ "$wide" -lt $((DRAFT_COLS * 9 / 10)) ]; then rc=7; fi
    case "$rc" in
        0) DRAFT=$(printf '%s\n' "$box" | composer_lines $((DRAFT_COLS / 2))); rc=$? ;;
    esac
    case "$rc" in
        0) return 0 ;;
        2) no "its composer is not on screen whole, or not at its plain prompt" ;;
        3) no "its composer read empty after all" ;;
        4) no "its draft holds a placeholder (pasted text, an image), which would be lost" ;;
        5) no "its draft has a line too long to read back whole" ;;
        7) no "it did not redraw wide enough to read the draft whole" ;;
        8) no "its composer did not settle" ;;
        *) no "its draft could not be read" ;;
    esac
    DRAFT=""
    return 1
}
# Right before the kill (c_draft): read the draft and keep it, in drafts/ and
# in the journal. 1 = WHY. (restart looks once more after this, last.)
keep_draft() {   # <journal> <window> <pane>
    local f
    read_draft "$2" "$3" || return 1
    f="$DRAFTS/${2#@}-$(date +%s).txt"
    if ! { mkdir -p "$DRAFTS" && ( umask 077; printf '%s\n' "$DRAFT" >"$f" ) \
            && helper jset "$1" draft "$DRAFT" draft_file "$f" draft_done "" && j_load "$1"; }; then
        rm -f "$f"; no "its draft could not be saved"; return 1
    fi
}
# The draft could not go back: its file stays, and Mack is told where. Never
# tried again (the journal says so).
hand_over() {   # <journal> <why>
    helper jset "$1" draft_done handed >/dev/null 2>&1
    j_draft_done=handed
    say "$j_window: its draft was not put back ($2); it is in $j_draft_file"
    toast "Agent restart" "$j_title: its unsent draft could not be put back ($2). It is in $j_draft_file"
}
# The composer's rows now (undimmed), or nothing.
box_now() {   # <pane>
    local tmp
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-refresh-draft.XXXXXX") || return 1
    tmux capture-pane -ep -t "$1" >"$tmp" 2>/dev/null && box_rows "$tmp"
    rm -f "$tmp"
}
# The loaded journal's draft is in the pane's composer: its first line's start
# (or, with "chip", Claude Code's chip for a long paste).
draft_shows() {   # <pane> [chip]
    local first cap
    first=$(printf '%s\n' "$j_draft" | awk 'NF { sub(/^[[:space:]]+/, ""); print; exit }')
    first=${first:0:20}
    [ -n "$first" ] || return 1
    cap=$(box_now "$1")
    case "$cap" in *"$first"*) return 0 ;; esac
    [ -n "${2:-}" ] && case "$cap" in *"[Pasted text #"*) return 0 ;; esac
    return 1
}
# Put the loaded journal's draft back into the new composer, ONCE: off screen,
# idle, the composer read empty (has_unsent: 1; 0 is "or cannot tell"), and in
# bracketed paste, without which a newline in it would send it. One tmux
# command list that checks screen and paste mode again, then pastes (-p), and
# never Enter. 0 always: a draft never fails a restart.
put_back() {   # <journal>
    local i=0 why="" out w st on flag turn since buf="agent-refresh-draft-$$" d
    [ -n "$j_draft" ] || return 0
    case "$j_draft_done" in
        back|handed) return 0 ;;
        pasting) hand_over "$1" "a tick ended while it was being put back"; return 0 ;;
    esac
    while :; do
        out=$(tmux display-message -p -t "$j_pane" "#{window_id}${US}#{@agent_state}${US}#{window_active_clients}${US}#{bracket_paste_flag}${US}#{@agent_turn_start}${US}#{@agent_since}" 2>/dev/null)
        IFS="$US" read -r w st on flag turn since <<<"$out"
        since=${since%% *}
        case "$since" in ''|*[!0-9]*) since=0 ;; esac
        if [ "$w" != "$j_window" ]; then why="tmux did not answer"
        elif [ "$on" != 0 ]; then why="its tab is on screen"; break
        elif [ -n "$st" ] && [ "$st" != idle ]; then why="it was in use first (state $st)"; break
        # (A later tick's recovery, above all: a turn since the restart, or an
        # idle stamp past the SessionStart's own, as restore_opts reads it.)
        elif [ -n "$turn" ] || { [ "${s_started:-0}" -gt 0 ] 2>/dev/null && [ $((since - s_started)) -gt "$RESTAMP_MAX" ]; }; then
            why="it was used since the restart"; break
        elif [ -z "$st" ]; then why="it did not come back idle"
        elif [ "$flag" != 1 ]; then why="Claude Code had no bracketed paste on"
        elif has_unsent "$j_pane"; then why="its new composer did not read empty"
        else why=""; break
        fi
        i=$((i + 1))
        [ "$i" -lt "$DRAFT_TICKS" ] || break
        sleep 0.5
    done
    [ -z "$why" ] || { hand_over "$1" "$why"; return 0; }
    # From here on it may be in: never pasted twice.
    helper jset "$1" draft_done pasting >/dev/null 2>&1 || { hand_over "$1" "its journal could not be written"; return 0; }
    j_draft_done=pasting
    d=$j_draft
    # An argument ending in ; would end the tmux command (restore_opts).
    case "$d" in *';') d="${d%;}\\;" ;; esac
    tmux set-buffer -b "$buf" -- "$d" ';' \
        if-shell -F -t "$j_pane" "#{&&:#{==:#{window_active_clients},0},#{bracket_paste_flag}}" \
        "paste-buffer -p -d -b $buf -t $j_pane" >/dev/null 2>&1
    # Pasting deletes the buffer.
    if tmux show-buffer -b "$buf" >/dev/null 2>&1; then
        tmux delete-buffer -b "$buf" >/dev/null 2>&1
        hand_over "$1" "its tab came on screen, or bracketed paste went off"
        return 0
    fi
    # Back: the composer holds text, and its first line (or Claude Code's chip
    # for a long paste) is in it.
    for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
        sleep 0.25
        draft_shows "$j_pane" chip || continue
        has_unsent "$j_pane" || continue
        helper jset "$1" draft_done back >/dev/null 2>&1
        j_draft_done=back
        rm -f "$j_draft_file"
        say "$j_window: draft put back"
        return 0
    done
    hand_over "$1" "it did not show in the new composer"
    return 0
}

# --- codex's draft, through its editor ------------------------------------------
# Codex's screen cannot prove a draft whole (tabs show as blanks, trailing
# blanks and wrapped vs typed line breaks look alike, a tall draft scrolls:
# tests/fixtures/codex-screens), but its Ctrl+G hands the composer, byte for
# byte, to $VISUAL, and the codex wrapper makes that codex-editor
# (dot_local/bin): Mack's own editor, unless a request for the pane's terminal
# waits in CODEX_EDITOR_DIR. Then it copies the composer out (dump) or a file
# in (load) and exits at once; Codex reads the file back with its trailing
# whitespace trimmed (so a dump leaves the composer as it was, bar trailing
# blanks, and a load is followed by a paste of those). Proven on Codex 0.177.4.
# Codex's background terminals (its footer's `1 background terminal running`)
# each run on a pty of their own: a child of codex on ANOTHER terminal than
# the pane's (its MCP servers and helpers share the pane's). Codex stops them
# as it exits, so a sleep or a restart would end them, as a kill would end a
# Claude Code's background Bash (helper bg). Seen on Codex 0.177.4. → the count.
codex_bg_terms() {   # <pid> <pane tty>
    ps -A -o ppid= -o tty= 2>/dev/null | awk -v p="$1" -v t="${2#/dev/}" \
        '$1 == p && $2 != t && $2 ~ /^ttys?[0-9]+$/ { n++ } END { print n + 0 }'
}
CODEX_EDITOR_DIR=${CODEX_EDITOR_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/codex-editor}
CODEX_EDITOR_TICKS=${AGENT_REFRESH_CODEX_EDITOR_TICKS:-50}   # 0.1 s each: 5 s for Ctrl+G to come back
CODEX_SETTLE_TICKS=${AGENT_REFRESH_CODEX_SETTLE_TICKS:-150}  # 15 s for one that changes the composer, once it is under way
STTY=${AGENT_REFRESH_STTY:-/bin/stty}   # (type_line's, for a codex's raw terminal)
case "$STTY" in /*[!/A-Za-z0-9._-]*|'') STTY=/bin/stty ;; /*) ;; *) STTY=/bin/stty ;; esac   # (a tmux command: no blanks, quotes or #)
# The codex <pid> runs with codex-editor as its $VISUAL (an executable one).
# 1 = WHY.
codex_editor_on() {   # <pid>
    local env v
    env=" $(ps eww -o command= -p "$1" 2>/dev/null) "
    v=""
    if [[ "$env" =~ \ VISUAL=([^ ]*/codex-editor)\  ]]; then v=${BASH_REMATCH[1]}; fi
    [ -n "$v" ] && [ -x "$v" ] && return 0
    no "unsent text in the agent's composer, and its codex was not started with codex-editor as its editor (Ctrl+G), so it cannot be read whole"
}
# A request for codex-editor (dot_local/bin/codex-editor, its header): <req>
# holds <verb> <path>, for the codex <pid>, good for <secs>. 1 = not written.
codex_editor_ask() {   # <req> <verb> <path> <pid> <secs>
    { ( umask 077; mkdir -p "$CODEX_EDITOR_DIR" \
          && printf '%s\n%s\n%s\n%s\n' "$2" "$3" "$4" "$(( $(date +%s) + $5 ))" >"$1.$$" ) \
        && mv -f "$1.$$" "$1"; } || { rm -f "$1.$$"; return 1; }
}
# Ask the pane's codex-editor (for the codex <pid>) to <verb> <path> and press
# Ctrl+G in the pane, in ONE tmux command list, only while it is still that
# shell's pane and not in copy mode; then up to CODEX_EDITOR_TICKS for <wait
# file>. 1 = WHY. A Ctrl+G not pressed takes its request back. One pressed and
# not answered in time may still land (the codex busy): its request becomes a
# noop for 30 s, so a late Ctrl+G opens no editor and moves no text, and one
# codex-editor took too late has its output waited for and dropped (one that
# changes the composer is waited for longer, and counts; ED_TAKEN=1: it was
# taken and never answered, so nobody may do it a second time). What a
# call leaves in CODEX_EDITOR_DIR (outputs, copies) goes after 10 min.
# A codex just resumed draws its composer up to a second before it takes a
# Ctrl+G: one pressed then is dropped, never late (0.177.4, measured). So a load
# (the put-back into a fresh one) still not taken is pressed again every 1.2 s;
# then a noop, good for 3 s, waits for a press that does land late, which would
# open Mack's editor.
codex_editor_call() {   # <pane> <pane pid> <pid> <verb> <path> <wait file>
    local tty k req i=0 n=20 again=0 mk="agent-refresh-ctrlg-$$"
    ED_TAKEN=""
    tty=$(tmux display-message -p -t "$1" "#{pane_tty}" 2>/dev/null)
    k=${tty#/dev/}
    case "$k" in ''|*[!A-Za-z0-9]*) no "its terminal could not be read"; return 1 ;; esac
    find "$CODEX_EDITOR_DIR" -maxdepth 1 -type f \( -name 'out-*' -o -name 'put-*' -o -name '*.req.*' \) \
        -mmin +10 -delete 2>/dev/null
    req="$CODEX_EDITOR_DIR/$k.req"
    rm -f "$6"
    codex_editor_ask "$req" "$4" "$5" "$3" $((CODEX_EDITOR_TICKS / 10 + 5)) || { no "codex-editor could not be asked"; return 1; }
    # Pressing deletes the marker buffer.
    tmux set-buffer -b "$mk" x ';' \
        if-shell -F -t "$1" "#{&&:#{==:#{pane_pid},$2},#{==:#{pane_in_mode},0}}" \
        "send-keys -t $1 C-g ; delete-buffer -b $mk" >/dev/null 2>&1
    if tmux show-buffer -b "$mk" >/dev/null 2>&1; then
        tmux delete-buffer -b "$mk" >/dev/null 2>&1
        mv "$req" "$req.back.$$" 2>/dev/null && rm -f "$req.back.$$"
        no "Ctrl+G could not be pressed in it (its tab changed, or its pane is in copy mode)"; return 1
    fi
    while [ ! -e "$6" ]; do
        i=$((i + 1))
        if [ "$i" -gt "$CODEX_EDITOR_TICKS" ]; then
            if mv "$req" "$req.back.$$" 2>/dev/null; then
                rm -f "$req.back.$$"
                codex_editor_ask "$req" noop / "$3" 30
            else
                # Taken just now: let it finish, and drop what it left. One
                # that changes the composer is never dropped: its answer counts.
                [ "$4" = dump ] || n=$CODEX_SETTLE_TICKS
                i=0
                while [ "$i" -lt "$n" ] && [ ! -e "$6" ]; do sleep 0.1; i=$((i + 1)); done
                if [ "$4" != dump ]; then [ -e "$6" ] && return 0; ED_TAKEN=1; fi
                rm -f "$6"
            fi
            no "Ctrl+G did not hand its composer over"; return 1
        fi
        if [ "$4" = load ] && [ $((i % 12)) = 0 ] && [ -e "$req" ]; then
            again=1
            tmux if-shell -F -t "$1" "#{&&:#{==:#{pane_pid},$2},#{==:#{pane_in_mode},0}}" "send-keys -t $1 C-g" >/dev/null 2>&1
        fi
        sleep 0.1
    done
    [ "$again" = 0 ] || codex_editor_ask "$req" noop / "$3" 3
    return 0
}
# After a Ctrl+G codex-editor answered: the codex <pid> back from it (no
# codex-editor under it any more, bracketed paste on again: Codex turns it off
# while its editor runs, Codex 0.177.4), twice running, up to 3 s, or <ticks>
# of 0.1 s. 1 = WHY.
codex_editor_back() {   # <pane> <pid> [ticks]
    local i=0 ok=0
    while [ "$ok" -lt 2 ]; do
        [ "$i" -lt "${3:-30}" ] || { no "its codex did not come back from Ctrl+G"; return 1; }
        if [ "$(tmux display-message -p -t "$1" '#{bracket_paste_flag}' 2>/dev/null)" = 1 ] \
            && ! ps -A -o ppid= -o command= 2>/dev/null | awk -v p="$2" \
                '$1 == p && /codex-editor/ { f = 1 } END { exit !f }'; then
            ok=$((ok + 1))
        else
            ok=0
        fi
        sleep 0.1; i=$((i + 1))
    done
    return 0
}
# The codex in <pane> (its process <pid>, the pane's shell <pane pid>): its
# composer, byte for byte, into <file> (0600). Its composer must read as a
# draft right before, and what came out must be that composer (codexsame).
# Codex trims the trailing blanks of what its editor hands back: they are
# pasted back at once, so the composer is as it was whatever comes next (a
# sleep refused after this read leaves Mack's text untouched). 1 = WHY.
codex_read_draft() {   # <pane> <pane pid> <pid> <file>
    local tmp rc out
    codex_editor_on "$3" || return 1
    box_read "$1" codex >/dev/null; rc=$?
    case "$rc" in
        3) ;;
        0) no "its composer read empty after all"; return 1 ;;
        *) no "its composer could not be read"; return 1 ;;
    esac
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-refresh-draft.XXXXXX") || { no "its draft could not be read"; return 1; }
    if ! tmux capture-pane -e -p -t "$1" >"$tmp" 2>/dev/null; then rm -f "$tmp"; no "its screen could not be captured"; return 1; fi
    # Out to codex-editor's own folder first: a dump that lands after this gave
    # up is never a stray draft.
    out="$CODEX_EDITOR_DIR/out-$$-$RANDOM"
    if ! codex_editor_call "$1" "$2" "$3" dump "$out" "$out"; then rm -f "$tmp"; return 1; fi
    if ! codex_editor_back "$1" "$3"; then rm -f "$tmp" "$out"; return 1; fi
    if ! helper trimsplit "$out" "$out.body" "$out.tail" >/dev/null 2>&1; then
        rm -f "$tmp" "$out" "$out.body" "$out.tail"; no "its draft could not be read"; return 1
    fi
    if [ -s "$out.tail" ] && ! paste_file "$1" "$2" "$out.tail"; then
        rm -f "$tmp" "$out" "$out.body" "$out.tail"; no "the trailing blanks Ctrl+G took off its draft could not be put back"; return 1
    fi
    rm -f "$out.body" "$out.tail"
    if ! helper codexsame "$tmp" "$out" >/dev/null 2>&1; then
        rm -f "$tmp" "$out"; no "what Ctrl+G gave is not the composer on its screen (or holds an image)"; return 1
    fi
    rm -f "$tmp"
    if ! { chmod 600 "$out" && mv -f "$out" "$4"; }; then rm -f "$out"; no "its draft could not be saved"; return 1; fi
    return 0
}
# A file into a tmux pane as one bracketed paste (never Enter), only while it
# is still that shell's pane in bracketed paste. 1 = it was not pasted.
paste_file() {   # <pane> <pane pid> <file>
    local buf="agent-refresh-paste-$$"
    tmux load-buffer -b "$buf" "$3" ';' \
        if-shell -F -t "$1" "#{&&:#{==:#{pane_pid},$2},#{bracket_paste_flag}}" \
        "paste-buffer -p -d -b $buf -t $1" >/dev/null 2>&1
    # Pasting deletes the buffer.
    if tmux show-buffer -b "$buf" >/dev/null 2>&1; then
        tmux delete-buffer -b "$buf" >/dev/null 2>&1
        return 1
    fi
    return 0
}
# The draft in <file> into a woken codex's EMPTY composer (its process <pid>),
# exactly: through codex-editor (load; then a dump to see it whole; then its
# trailing whitespace, which Codex trims from an editor file, pasted once the
# codex is back from its editor), or, a codex without codex-editor, one
# bracketed paste (a long one shows as Codex's `[Pasted Content N chars]`
# chip, which expands to the same text). Then the composer must read as a
# draft. Text typed in since the composer read empty is never written over:
# codex-editor keeps it (its trailing blanks pasted back here) and this fails
# with the draft still in <file>. PUT_LOADED=1: it went into the composer, or may
# have (said even when this fails after it). 1 = WHY.
codex_put_draft() {   # <pane> <pane pid> <pid> <file>
    local base="$CODEX_EDITOR_DIR/put-$$-$RANDOM" rc
    local body="$base.body" tail="$base.tail" chk="$base.check"
    if codex_editor_on "$3" && ( umask 077; mkdir -p "$CODEX_EDITOR_DIR" ) \
            && helper trimsplit "$4" "$body" "$tail" >/dev/null 2>&1 && [ -s "$body" ]; then
        if ! codex_editor_call "$1" "$2" "$3" load "$body" "$body.loaded"; then
            PUT_LOADED=$ED_TAKEN; rm -f "$base".*; return 1
        fi
        [ -e "$body.busy" ] || PUT_LOADED=1
        if ! codex_editor_back "$1" "$3" "$CODEX_SETTLE_TICKS"; then rm -f "$base".*; return 1; fi
        if [ -e "$body.busy" ]; then
            if helper trimsplit "$body.busy" "$base.theirs" "$base.theirtail" >/dev/null 2>&1 && [ -s "$base.theirtail" ]; then
                paste_file "$1" "$2" "$base.theirtail"
            fi
            rm -f "$base".*; no "something was typed in it first"; return 1
        fi
        # (A draft that ends in an `@name`, or is a `/command`, has opened its
        # menu, and no Ctrl+G lands then: seen on the screen instead.)
        if codex_popup "$1"; then
            if ! { tmux capture-pane -e -p -t "$1" >"$chk" 2>/dev/null && helper codexsame "$chk" "$body" >/dev/null 2>&1; }; then
                rm -f "$base".*; no "it did not show in the composer whole"; return 1
            fi
        elif ! { codex_editor_call "$1" "$2" "$3" dump "$chk" "$chk" && codex_editor_back "$1" "$3" && cmp -s "$chk" "$body"; }; then
            rm -f "$base".*; no "it did not show in the composer whole"; return 1
        fi
        if [ -s "$tail" ] && ! paste_file "$1" "$2" "$tail"; then
            rm -f "$base".*; no "its trailing blanks could not be pasted after it"; return 1
        fi
        rm -f "$base".*
    else
        rm -f "$base".*
        paste_file "$1" "$2" "$4" || { no "its tab changed, or bracketed paste went off"; return 1; }
    fi
    for rc in 1 2 3 4 5 6 7 8 9 10 11 12; do
        sleep 0.25
        box_read "$1" codex >/dev/null
        [ $? = 3 ] && return 0
    done
    no "it did not show in the composer"
}

# --- a message through a composer that holds a draft ---------------------------
# tmux-mcp delivers to a Codex through its queue or its hook, which leave the
# composer alone. After an interrupt (Esc) Codex holds its queue until the next
# prompt is SUBMITTED, so a message can then only go in through the composer,
# where Mack's half-typed draft is. codex_send takes the draft out and puts the
# message in (one Ctrl+G, codex-editor `swap`), sees that the composer holds
# the message and nothing else (`take`: what Mack typed meanwhile joins his
# draft, bar a key pressed in the 10-20 ms Codex's editor runs, which Codex
# drops), presses Enter only while its cursor is where it was then (a key typed
# in between: `take` again), sees it go, and puts the draft back (it works while
# the turn runs; what he typed since stays after it). The draft waits in
# drafts/send-<epoch>-<pid>.draft from the moment it leaves the composer until
# it is back: if it cannot go back, or this ends early (send_over, on exit), it
# is renamed handed-codex-<epoch>-<pid>.txt and Mack is told where; one left by
# a kill -9 or a reboot is handed over by the next tick (send_strays).
SEND_DRAFT=""
SEND_STRAY=120   # s: a send takes seconds; its file this old has no sender
# <file.draft> <why>: handed over (SEND_KEPT), and Mack told once. An empty one: gone.
send_hand() {
    local n=${1##*/send-}
    SEND_KEPT=""
    [ -s "$1" ] || { rm -f "$1"; return 0; }
    SEND_KEPT="$DRAFTS/handed-codex-${n%.draft}.txt"
    mv "$1" "$SEND_KEPT" 2>/dev/null || SEND_KEPT=$1
    touch "$SEND_KEPT" 2>/dev/null
    say "a codex's draft was not put back after a message ($2); it is in $SEND_KEPT"
    toast "Codex draft" "A Codex tab's unsent draft could not be put back after a message was delivered ($2). It is in $SEND_KEPT"
}
send_over() {
    [ -n "$SEND_DRAFT" ] || return 0
    if [ -f "$SEND_DRAFT" ]; then
        send_hand "$SEND_DRAFT" "it was cut short"
        [ -z "$SEND_KEPT" ] || printf 'it was cut short; its draft is in %s\n' "$SEND_KEPT" >&9
    fi
    rm -f "${SEND_DRAFT%.draft}" "${SEND_DRAFT%.draft}".*
    SEND_DRAFT=""
}
send_strays() {   # (under the lock: no send is running)
    local f mt
    for f in "$DRAFTS"/send-*; do
        [ -f "$f" ] || continue
        mt=$(stat -f %m "$f" 2>/dev/null) || continue
        [ $(( $(date +%s) - mt )) -ge "$SEND_STRAY" ] || continue
        case "$f" in *.draft) send_hand "$f" "its delivery was cut short" ;; *) rm -f "$f" ;; esac
    done
    return 0
}
# One swap/take/edit and the codex back from it: MARK, its answer. 1 = no
# answer (WHY). Codex takes no Ctrl+G while a menu is open over its composer
# (0.177.4: Mack typing an `@name` just now): a blank pasted after it closes it,
# and is taken off what comes out (unblank).
codex_edit_call() {   # <pane> <pane pid> <pid> <verb> <path>
    local sp=""
    MARK=""
    if [ "$4" != swap ] && codex_popup "$1"; then
        printf ' ' >"$5.sp"; paste_file "$1" "$2" "$5.sp" && sp=1; rm -f "$5.sp"; sleep 0.3
    fi
    codex_editor_call "$1" "$2" "$3" "$4" "$5" "$5.mark" || return 1
    IFS= read -r MARK <"$5.mark"
    rm -f "$5.mark"
    [ -z "$sp" ] || { unblank "$5.more"; unblank "$5.now"; }
    codex_editor_back "$1" "$3" "$CODEX_SETTLE_TICKS"
}
unblank() {   # <file>: one blank off its end
    [ "$(tail -c 1 "$1" 2>/dev/null; echo .)" = " ." ] || return 0
    if [ "$(wc -c <"$1")" -gt 1 ]; then head -c "$(( $(wc -c <"$1") - 1 ))" "$1" >"$1.u" && mv -f "$1.u" "$1"; else : >"$1"; fi
}
codex_popup() {   # <pane>: 0 = a popup is up (or the screen could not be read)
    local tmp rc
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-refresh-pop.XXXXXX") || return 0
    tmux capture-pane -e -p -t "$1" >"$tmp" 2>/dev/null && helper codexpop "$tmp" >/dev/null 2>&1; rc=$?
    rm -f "$tmp"
    [ "$rc" != 0 ]
}
# The composer's trailing whitespace back, as <file> (what it held) had it:
# Codex trims it off whatever its editor hands back.
codex_tail() {   # <pane> <pane pid> <file>
    local rc=0
    helper trimsplit "$3" "$3.b" "$3.t" >/dev/null 2>&1 || rc=1
    [ "$rc" = 0 ] && [ -s "$3.t" ] && { paste_file "$1" "$2" "$3.t" || rc=1; }
    rm -f "$3.b" "$3.t"
    return "$rc"
}
# <find file> ("" = in front) in the composer replaced by <text file>, the new
# text's trailing blanks included, and seen on the screen. 1 = WHY.
codex_edit() {   # <pane> <pane pid> <pid> <find file> <text file>
    local b="$CODEX_EDITOR_DIR/put-$$-$RANDOM" rc=1
    if { [ -z "$4" ] || cp "$4" "$b.find"; } && cp "$5" "$b" \
            && codex_edit_call "$1" "$2" "$3" edit "$b"; then
        if [ "$MARK" != ok ]; then
            codex_tail "$1" "$2" "$b.was"
            no "${MARK#no }"
        elif grep -q '[^[:space:]]' "$b.now" \
                && { ! tmux capture-pane -e -p -t "$1" >"$b.scr" 2>/dev/null || ! helper codexsame "$b.scr" "$b.now" >/dev/null 2>&1; }; then
            no "it did not show in the composer"
        elif ! codex_tail "$1" "$2" "$b.now"; then
            no "its trailing blanks could not be pasted after it"
        else
            rc=0
        fi
    fi
    rm -f "$b" "$b".*
    return "$rc"
}
# The draft in <file> back into the composer after a send. Three tries: a
# dialog (an approval, a question) keeps Ctrl+G from landing. 1 = WHY.
codex_draft_home() {   # <pane> <pane pid> <pid> <file>
    local i rc
    for i in 1 2 3; do
        [ "$i" = 1 ] || sleep 2
        box_read "$1" codex >/dev/null; rc=$?
        case "$rc" in
            0)  PUT_LOADED=""
                codex_put_draft "$1" "$2" "$3" "$4" && return 0
                # It went in, but could not be seen whole: never a second copy.
                [ -n "$PUT_LOADED" ] && return 1 ;;
            3)  codex_edit "$1" "$2" "$3" "" "$4" && return 0
                [ "$MARK" = ok ] || [ -n "$ED_TAKEN" ] && return 1 ;;
            *)  no "its composer could not be read" ;;
        esac
    done
    return 1
}
# What was typed after the message joins the draft.
send_more() { cat "$1.more" >>"$1.draft"; rm -f "$1.more"; }   # <message file>
# The composer now, against <message file> (helper codexlook, its codes): LOOK_AT,
# the cursor, read in one tmux command with the screen; LOOK, what it shows.
codex_look() {   # <pane> <message file>
    local out rc
    LOOK="" LOOK_AT=""
    tmux display-message -p -t "$1" '#{cursor_x},#{cursor_y}' ';' capture-pane -e -p -t "$1" >"$2.look" 2>/dev/null || return 2
    out=$(helper codexlook "$2.look" "$2" 2>/dev/null); rc=$?
    rm -f "$2.look"
    LOOK_AT=${out%%$'\n'*}
    case "$LOOK_AT" in *[!0-9,]*|'') return 2 ;; esac
    LOOK=${out#*$'\n'}
    return "$rc"
}
# <message file> sent through the composer of the codex <pid> in <pane>, whose
# draft stays Mack's. On stdout as it happens, for a caller that stops waiting:
# `enter <epoch>` right before the Enter, `sent <epoch>` once it went. 0: sent,
# the draft back. 4: sent, the draft in SEND_KEPT (WHY). 3: nothing sent, the
# composer as it was (WHY). 5: not known to be sent (WHY, and `unconfirmed` on
# stdout when it may have been); the draft is back, or in SEND_KEPT.
codex_send() {   # <pane> <pane pid> <pid> <message file>
    local p rc i mk cond t0 last="" why="" gone="" sent=""
    SEND_KEPT=""
    codex_editor_on "$3" || return 3
    [ "$(tmux display-message -p -t "$1" '#{pane_tty}' 2>/dev/null)" = "/dev/$(ps_num tty "$3")" ] \
        || { no "that codex is not on this pane's terminal"; return 3; }
    box_read "$1" codex >/dev/null; rc=$?
    case "$rc" in
        3) ;;
        0) no "its composer read empty after all"; return 3 ;;
        *) no "its composer could not be read"; return 3 ;;
    esac
    codex_popup "$1" && { no "a popup is open over its composer"; return 3; }
    # An image's chip on the screen: refused before any key (one scrolled out
    # of sight, or a paste that does not expand: codex-editor refuses it).
    tmux capture-pane -p -t "$1" 2>/dev/null | awk '/^›/ { t = "" } { t = t $0 "\n" } END { exit !(t ~ /\[Image/) }' \
        && { no "its draft holds an image, which would not come back"; return 3; }
    p="$DRAFTS/send-$(date +%s)-$$"
    if ! { ( umask 077; mkdir -p "$DRAFTS" "$CODEX_EDITOR_DIR" ) && helper trimsplit "$4" "$p" "$p.tail" && [ -s "$p" ]; } >/dev/null 2>&1; then
        rm -f "$p" "$p".*; no "the message could not be read"; return 3
    fi
    rm -f "$p.tail"
    # A menu opens over a composer that is a `/command`, or whose last word
    # holds an @ or a $ (Enter would pick from it, and no Ctrl+G lands). The
    # first is refused; after the second goes a blank and a word joiner
    # (U+2060: no whitespace, so Codex keeps it, and it shows as nothing).
    case "$(head -c 1 "$p")" in /) rm -f "$p"; no "the message is a slash command"; return 3 ;; esac
    case "$(tail -c 200 "$p" | tr '\t\r' '\n\n' | tail -n 1 | sed 's/.* //')" in *[@$]*) printf ' \342\201\240' >>"$p" ;; esac
    SEND_DRAFT="$p.draft"
    t0=$(date +%s)
    codex_edit_call "$1" "$2" "$3" swap "$p"
    case "$MARK" in
        ok) ;;
        '') # No answer. Nothing saved: nothing taken out, or ever will be.
            if [ ! -e "$p.draft" ]; then SEND_DRAFT=""; rm -f "$p" "$p".*; return 3; fi
            send_hand "$p.draft" "${WHY:-no answer from its editor}"; SEND_DRAFT=""; rm -f "$p" "$p".*; return 5 ;;
        *)  no "${MARK#no }"
            [ -f "$p.draft" ] && codex_tail "$1" "$2" "$p.draft"
            SEND_DRAFT=""; rm -f "$p" "$p".*; return 3 ;;
    esac
    # The message and nothing else in the composer (`take`, then its look), then
    # Enter, only while the cursor has not moved since that look: a key typed in
    # between is never sent with the message. A look that cannot be matched to
    # the message counts once it is the same after two takes. The marker buffer
    # goes with the key: still there = not pressed.
    mk="agent-refresh-enter-$$"
    cond="#{&&:#{==:#{pane_pid},$2},#{&&:#{==:#{pane_in_mode},0},#{bracket_paste_flag}}}"
    rc=1
    for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16; do
        codex_edit_call "$1" "$2" "$3" take "$p" || break
        case "$MARK" in
            ok) ;;
            more) last=""
                  if [ -s "$p.more" ]; then no "someone keeps typing in its composer"; else no "a popup is open over the message"; fi
                  send_more "$p"; continue ;;
            *) no "its composer does not hold the message"; break ;;
        esac
        codex_look "$1" "$p"
        case $? in
            0) ;;
            1) no "its composer does not show the message alone"
               [ "$LOOK" = "$last" ] || { last=$LOOK; continue; } ;;
            4) no "a popup is open over the message"; last=""; continue ;;
            *) no "its screen could not be read"; continue ;;
        esac
        printf 'enter %s\n' "$(date +%s)"
        tmux set-buffer -b "$mk" x ';' \
            if-shell -F -t "$1" "#{&&:$cond,#{==:#{cursor_x}/#{cursor_y},${LOOK_AT%,*}/${LOOK_AT#*,}}}" \
            "send-keys -t $1 Enter ; delete-buffer -b $mk" >/dev/null 2>&1
        if tmux show-buffer -b "$mk" >/dev/null 2>&1; then
            tmux delete-buffer -b "$mk" >/dev/null 2>&1
            last=""; no "someone keeps typing in its composer"
            [ "$(tmux display-message -p -t "$1" "$cond" 2>/dev/null)" = 1 ] && continue
            no "Enter could not be pressed in it (its tab changed, or its pane is in copy mode)"; break
        fi
        rc=0
        break
    done
    if [ "$rc" = 0 ]; then
        # Gone? An empty composer. Text in it that stays: what Mack typed since,
        # unless it is still the message (`take` tells).
        for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
            sleep 0.15
            box_read "$1" codex >/dev/null; rc=$?
            [ "$rc" = 0 ] && break
        done
        if [ "$rc" != 0 ]; then
            if codex_edit_call "$1" "$2" "$3" take "$p"; then
                case "$MARK" in
                    ok|more)
                        [ "$MARK" = more ] && send_more "$p"
                        no "Enter did not send it" ;;
                    no) codex_tail "$1" "$2" "$p.was"; rc=0 ;;
                    *) no "${MARK#no }" ;;
                esac
            else
                # A dialog took the screen (the turn it started asks something),
                # or Codex does not answer: sent as far as can be seen.
                rc=0
            fi
        fi
        [ "$rc" = 0 ] && sent=1
    elif [ "$MARK" = no ]; then
        # The message is not in the composer, and no key of ours sent it. An
        # empty one: Mack's own Enter, or he cleared it (Ctrl+C, Ctrl+U).
        if grep -q '[^[:space:]]' "$p.was" 2>/dev/null; then codex_tail "$1" "$2" "$p.was"; else gone=1; fi
    fi
    if [ -z "$sent$gone" ]; then
        # Undone: the message out, the draft back in its place. Three tries, as
        # codex_draft_home: never again once codex-editor answered or took it.
        why=${WHY:-it could not be sent}
        for i in 1 2 3; do
            [ "$i" = 1 ] || sleep 2
            if codex_edit "$1" "$2" "$3" "$p" "$p.draft"; then
                SEND_DRAFT=""; rm -f "$p" "$p".*; WHY=$why; return 3
            fi
            [ -z "$MARK$ED_TAKEN" ] || break
        done
        case "$MARK" in
            ok) ;;
            *"is not in it") gone=1 ;;
            *) gone=2 ;;   # (not known: no second text goes in then)
        esac
    fi
    # Not in the composer, or not known to be: the session says if it went.
    if [ -n "$gone" ] && helper codexsaid "$3" "$(tmux show-options -wqv -t "$1" @agent_rollout 2>/dev/null)" "$t0" "$p" 2>/dev/null; then
        sent=1
    fi
    [ -n "$sent" ] && printf 'sent %s\n' "$(date +%s)"
    rc=0
    if [ -s "$p.draft" ]; then
        if { [ -n "$sent" ] || [ "$gone" = 1 ]; } && codex_draft_home "$1" "$2" "$3" "$p.draft"; then rm -f "$p.draft"
        else i=${WHY:-its composer could not be read}; send_hand "$p.draft" "$i"; WHY=$i rc=4
        fi
    fi
    if [ -z "$sent" ]; then
        rc=5 WHY=${why:-the message left its composer, by an Enter or a clear that was not this one, and its session does not show it}
        [ -n "$gone" ] && echo unconfirmed
    fi
    SEND_DRAFT=""
    rm -f "$p" "$p".*
    return "$rc"
}

# The conversation is back in a new process (s_*): put the options back, close the journal.
finish() {   # <journal>
    local i=0
    while [ "$i" -lt 40 ] && [ -z "$(tmux show-options -wqv -t "$j_window" @agent_state 2>/dev/null)" ]; do
        sleep 0.25; i=$((i + 1))
    done
    # The SessionStart hook can come after the watcher's own seed, and repaints
    # the summary a beat after the state: put them back until they stay.
    for i in 1 2 3; do
        sleep 2
        restore_opts
        case $? in
            1) break ;;
            2) say "$j_window is back, but tmux did not answer; the next tick puts its options back"; return 2 ;;
        esac
    done
    put_back "$1"
    state_notice
    # Read here, not with has_channel: a process gone since it registered (it
    # died on startup) is a failure, not a success.
    if [ "$j_why" = channel ]; then
        case "$(ps -ww -o command= -p "$s_pid" 2>/dev/null)" in
            *"$CHANNEL_ENTRY"*) ;;
            "") fail "$1" "it came back and then exited"; return 1 ;;
            *)
                [ "$s_sid" = "$j_sid" ] || record_failed "$j_window" "$s_sid" "$j_to" "same, under its new session id"
                fail "$1" "it came back without tmux-mcp's channel" running
                return 1 ;;
        esac
    fi
    if plain_version "$s_ver" && ! older "$s_ver" "$j_to"; then
        rm -f "$1" "$TOASTS/restarting-${j_window#@}"
        say "restarted $j_window ($j_title): $j_from → $s_ver${j_why:+ ($j_why)}, session $s_sid"
        return 0
    fi
    [ "$s_sid" = "$j_sid" ] || record_failed "$j_window" "$s_sid" "$j_to" "same, under its new session id"
    fail "$1" "it came back on ${s_ver:-an unknown version}, not $j_to" running
    return 1
}

# Type the resume into the shell at its prompt, in ONE tmux command list: only
# while the window is off screen and the pane still that shell's; C-c (zsh's vi
# mode makes C-u no line-kill, and runs text in vicmd as commands: C-c always
# gives a fresh insert-mode prompt), then, once that prompt is read (_ready), the
# line and Enter. 1 = not typed, or tmux did not answer: the journal stays.
# "any": on screen too (a sleep by hand: Mack asked for it in that tab).
type_line() {   # [any] (p_tty from at_prompt)
    local buf="agent-refresh-$$" self=$SELF h='#' rc
    local cond="#{&&:#{==:#{window_active_clients},0},#{==:#{pane_pid},$j_pane_pid}}"
    [ "${1:-}" = any ] && cond="#{==:#{pane_pid},$j_pane_pid}"
    self=${self//$h/$h$h}
    # A codex ended by SIGTERM leaves its terminal raw (-isig -icanon -opost
    # -icrnl: Codex 0.177.4 does not restore it), and Mack's zsh then never
    # runs a typed line (its C-c is no interrupt, nothing reaches accept-line).
    # Sane modes back first, for a codex's pane only (the shell's line editor
    # sets its own again at the C-c's fresh prompt), inside the guard: never
    # on a terminal the guard turned away.
    local sane=""
    case "${x_kind:-}:${p_tty:-}" in
        codex:/dev/*[!/A-Za-z0-9]*) ;;
        codex:/dev/?*) sane="run-shell \"$STTY -f $p_tty sane >/dev/null 2>&1\" ; " ;;
    esac
    tmux set-buffer -b "$buf" -- "$j_line" ';' \
        if-shell -F -t "$j_pane" "$cond" \
        "${sane}copy-mode -q -t $j_pane ; send-keys -t $j_pane C-c ; if-shell \"/bin/bash '$self' _ready $p_tty $j_pane_pid\" \"paste-buffer -d -r -b $buf -t $j_pane ; send-keys -t $j_pane Enter\"" \
        >/dev/null 2>&1
    rc=$?
    # Pasting deletes the buffer.
    tmux show-buffer -b "$buf" >/dev/null 2>&1 && { tmux delete-buffer -b "$buf" 2>/dev/null; return 1; }
    [ "$rc" = 0 ]
}

# The loaded journal's agent was told to end: wait for the prompt, type, wait
# for a NEW agent. 0 back, 1 failed, 2 not settled (the next tick goes on; NOTYPE
# says why it could not be typed, if that is why).
NOTYPE=""
bring_back() {   # <journal>
    local i=0 ok=0 rc on
    NOTYPE=""
    while [ "$ok" -lt 3 ]; do
        if [ "$i" -ge "$EXIT_TICKS" ]; then
            NOTYPE="its pane is not at a prompt"
            kill -0 "$j_pid" 2>/dev/null && NOTYPE="it has not exited"
            say "$j_window: after $((EXIT_TICKS / 4))s $NOTYPE (pid $j_pid); the next tick looks again"
            return 2
        fi
        if kill -0 "$j_pid" 2>/dev/null; then ok=0
        elif at_prompt "$j_pane" "$j_pane_pid" "$j_window"; then ok=$((ok + 1))
        else
            ok=0
            pane_gone && { fail "$1" "its tab closed when the agent exited"; return 1; }
        fi
        sleep 0.25; i=$((i + 1))
    done
    if ! type_line; then
        NOTYPE="its prompt did not answer"
        on=$(tmux display-message -p -t "$j_pane" '#{window_active_clients}' 2>/dev/null)
        case "$on" in
            ''|0|*[!0-9]*) ;;
            *)  NOTYPE="its tab is on screen"
                # He is looking at a bare shell: say so, once.
                if [ -z "$j_told" ] && helper jset "$1" told 1; then
                    toast "Agent restarting" "$j_title is being restarted on $j_to and reopens when you leave its tab. Or now: cd $(squote "$j_cwd") && $j_cmd" "restarting-${j_window#@}"
                fi ;;
        esac
        say "$j_window: not typed, $NOTYPE; the next tick looks again"
        return 2
    fi
    helper jset "$1" typed "$((${j_typed:-0} + 1))"
    i=0
    while [ "$i" -lt "$BACK_TICKS" ]; do
        session_in "$j_window" "$j_pane_pid"; rc=$?
        if [ "$rc" = 0 ] && [ "$s_pid" != "$j_pid" ]; then
            ours || { fail "$1" "another Claude Code session is in its tab"; return 1; }
            finish "$1"; return $?
        fi
        sleep 0.5; i=$((i + 2))
    done
    if [ "$rc" != 3 ] && at_prompt "$j_pane" "$j_pane_pid" "$j_window"; then
        fail "$1" "the resume did not start"
        return 1
    fi
    say "$j_window: still starting after $((BACK_TICKS / 4))s; the next tick looks again"
    return 2
}

# Right before the signal: the deep guards again, then the cheap facts and the
# composer, read fresh (a draft carried over, c_draft: a restart's still idle
# long enough).
# 1 = WHY.
last_look() {   # <window> <pane> <pane pid> <pid> <procStart> <sid>
    WHY=""
    stash_check "$1" ${c_draft:+draft} || return 1
    parse_row "$(row_of "$1")"
    [ "$r_win" = "$1" ] && [ "$r_pane" = "$2" ] || { no "the tab changed"; return 1; }
    row_ok || return 1
    if [ "$MODE" = sleep ]; then
        agent_now "$1" "$2" "$3" "$r_skind" && [ "$s_pid" = "$4" ] && [ "$s_sid" = "$6" ] || { no "its session changed"; return 1; }
        case "$r_skind" in claude|abby) ;; *) [ "$s_live" = "$6" ] || { no "its session changed"; return 1; } ;; esac
    else
        session_in "$1" "$3" && [ "$s_pid" = "$4" ] && [ "$s_sid" = "$6" ] || { no "its session changed"; return 1; }
    fi
    case "$s_status" in idle|shell) ;; *) no "session status $s_status"; return 1 ;; esac
    if [ -n "$c_draft" ]; then
        # (A sleep carries it over on its own idle rule: row_ok's.)
        [ "$MODE" = sleep ] || [ "$r_idle" -ge "$DRAFT_IDLE" ] || { no "unsent text in the agent's composer"; return 1; }
    else
        case "$MODE:$r_skind" in
            sleep:claude|sleep:abby|refresh:*) has_unsent "$2" && { no "unsent text in the agent's composer"; return 1; } ;;
            *) box_empty "$2" "$r_skind" || return 1 ;;
        esac
    fi
    if [ "$r_skind" = codex ]; then
        local nt
        nt=$(codex_bg_terms "$4" "$(tmux display-message -p -t "$2" '#{pane_tty}' 2>/dev/null)")
        [ "$nt" = 0 ] || { no "background work still out ($nt codex background terminal(s) running)"; return 1; }
    fi
    # The state: row_ok's agent-status batch above, moments ago (no second call).
    local on
    on=$(tmux display-message -p -t "$2" "#{window_active_clients}${US}#{window_id}" 2>/dev/null)
    # (A sleep by hand may be on screen: only the window must still be it.)
    [ "$MODE" = sleep ] && [ "$verb" = sleep ] && case "$on" in *"$US"*) on="0$US${on#*"$US"}" ;; esac
    [ "$on" = "0${US}$1" ] && same_proc "$4" "$5" || { no "it was just used"; return 1; }
}

# last_look for a sleep by hand, moments after its judge: the composer, the
# tab, its state and the process, read fresh. 1 = WHY.
last_look_hand() {   # <window> <pane> <pid> <procStart> <pane pid> <sid>
    local on
    WHY=""
    # Its own busy/idle (a turn a channel message started shows there first).
    agent_now "$1" "$2" "$5" "$r_skind" && [ "$s_pid" = "$3" ] && [ "$s_sid" = "$6" ] || { no "its session changed"; return 1; }
    case "$r_skind" in claude|abby) ;; *) [ "$s_live" = "$6" ] || { no "its session changed"; return 1; } ;; esac
    case "$s_status" in idle|shell) ;; *) no "session status $s_status"; return 1 ;; esac
    case "$r_skind" in
        claude|abby) has_unsent "$2" && { no "unsent text in the agent's composer"; return 1; } ;;
        *) box_empty "$2" "$r_skind" || return 1 ;;
    esac
    if [ "$r_skind" = codex ]; then
        on=$(codex_bg_terms "$3" "$(tmux display-message -p -t "$2" '#{pane_tty}' 2>/dev/null)")
        [ "$on" = 0 ] || { no "background work still out ($on codex background terminal(s) running)"; return 1; }
    fi
    on=$(tmux display-message -p -t "$2" "#{window_id}${US}#{@agent_state}" 2>/dev/null)
    case "$on" in
        "$1$US"running|"$1$US"needs-input) no "it is working"; return 1 ;;
        "$1$US"*) ;;
        *) no "the tab changed"; return 1 ;;
    esac
    same_proc "$3" "$4" || { no "it was just used"; return 1; }
}

# Restart the judged window (r_*, s_*, c_cmd). 3 = refused at the last moment.
restart() {
    local j win=$r_win pid=$s_pid o v fmt="" vals kv=()
    j=$(journal_of "$win")
    mkdir -p "$JOURNAL"
    # All or nothing: a read that failed must not pass for an unset option.
    for o in $SAVE_OPTS; do fmt="$fmt#{$o}$US"; done
    vals=$(tmux display-message -p -t "$win" "${fmt}end" 2>/dev/null) \
        || { no "its options could not be read"; return 3; }
    for o in $SAVE_OPTS; do
        case "$vals" in *"$US"*) ;; *) no "its options could not be read"; return 3 ;; esac
        v=${vals%%"$US"*}; vals=${vals#*"$US"}
        [ -n "$v" ] && kv+=("opt:$o" "$v")
    done
    [ "$vals" = end ] || { no "its options could not be read"; return 3; }
    # "killing" from before the last look: nothing but the kill comes after it.
    if ! { helper jset "$j" phase killing ts "$(date +%s)" server "$SERVER_START" window "$win" pane "$r_pane" pane_pid "$r_ppid" \
            pid "$pid" sid "$s_sid" cwd "$s_cwd" cmd "$c_cmd" line "$(resume_line "$s_cwd" "$c_cmd")" from "$s_ver" to "$INSTALLED" \
            why "$c_why" title "$r_title" ${kv[@]+"${kv[@]}"} && j_load "$j"; }; then
        rm -f "$j"; no "could not write the journal"; return 3
    fi
    if ! last_look "$win" "$r_pane" "$r_ppid" "$pid" "$s_pstart" "$s_sid"; then
        rm -f "$j"; no "changed at the last moment: $WHY"; return 3
    fi
    # The draft, read and kept right before the kill (off screen: nothing in
    # between is Mack's); then, since that took a second or two, the cheap
    # facts once more, LAST, with nothing but the kill after them.
    if [ -n "$c_draft" ]; then
        if ! keep_draft "$j" "$win" "$r_pane"; then
            rm -f "$j"; no "its draft cannot be carried over: $WHY"; return 3
        fi
        if ! still_idle "$win" \
            || ! { [ "$(tmux display-message -p -t "$r_pane" "#{window_active_clients}${US}#{window_id}" 2>/dev/null)" = "0${US}$win" ] \
                   && same_proc "$pid" "$s_pstart" || no "it was just used"; }; then
            rm -f "$j" "$j_draft_file"; no "changed at the last moment: $WHY"; return 3
        fi
    fi
    kill -TERM "$pid" 2>/dev/null
    helper jset "$j" phase signalled
    say "restarting $win ($j_title): $j_from → $j_to${j_why:+ ($j_why)}, pid $pid, session $j_sid${j_draft_file:+, its draft kept in $j_draft_file}"
    bring_back "$j"
}

# --- recovery ---------------------------------------------------------------------
# The loaded journal's resume cannot be typed now: later, or, 30 min (wall time)
# after the kill, over to Mack. Only ever after trying: a lid-close ages it too.
stuck() {   # <journal> <age> <why>
    if [ "$2" -ge "$JOURNAL_GIVE_UP" ]; then fail "$1" "$3"
    else say "recovery: $j_window waits: $3"; fi
}
recover() {
    local j age here_rc live_rc
    for j in "$JOURNAL"/*.json; do
        [ -f "$j" ] || continue
        j_load "$j"
        case $? in 0) ;; 3) say "recovery: ${j##*/} could not be read; later"; continue ;; *)
            mkdir -p "$ARCHIVE"; mv -f "$j" "$ARCHIVE/unreadable-$(date +%s).json"
            say "recovery: unreadable journal ${j##*/} archived"
            continue ;;
        esac
        case "$j_ts" in ''|*[!0-9]*) j_ts=0 ;; esac
        age=$(( $(date +%s) - j_ts ))
        s_pid="" here_rc=1
        # (After a new tmux server every pane id means something else.)
        if [ "$j_server" = "$SERVER_START" ]; then session_in "$j_window" "$j_pane_pid"; here_rc=$?; fi
        sid_live "$j_sid"; live_rc=$?
        if [ "$here_rc" = 3 ] || [ "$live_rc" = 3 ]; then
            # Which is not "none": nothing is typed.
            say "recovery: the session files could not be read; $j_window later"
        elif [ "$here_rc" = 2 ]; then
            stuck "$j" "$age" "two Claude Code processes are in its tab"
        elif [ -n "$s_pid" ] && [ "$s_pid" = "$j_pid" ]; then
            if [ "$j_phase" != signalled ]; then
                # Its draft file goes only if the draft is to be seen still in
                # its own composer (the kill may have landed after all).
                if [ -n "$(draft_note)" ]; then
                    if draft_shows "$j_pane"; then rm -f "$j_draft_file"
                    else hand_over "$j" "the restart was cut short and it is not in the composer"; fi
                fi
                rm -f "$j"
                say "recovery: $j_window was never signalled; nothing to do"
            elif [ "$age" -ge 120 ]; then
                fail "$j" "it did not exit on SIGTERM (still running)" running
            fi
        elif [ -n "$s_pid" ] && ours; then
            say "recovery: $j_window is back"
            finish "$j"
        elif [ "$live_rc" = 0 ]; then
            rm -f "$j" "$TOASTS/restarting-${j_window#@}"
            say "recovery: $j_window's session is running elsewhere"
            [ -n "$(draft_note)" ] && toast "Agent restart" "$j_title is running elsewhere.$(draft_note)"
        elif [ -n "$s_pid" ]; then
            fail "$j" "another Claude Code session is in its tab"
        elif [ "$j_server" != "$SERVER_START" ]; then
            fail "$j" "tmux restarted in the middle of it"
        elif pane_gone; then
            fail "$j" "its tab is gone"
        elif ! at_prompt "$j_pane" "$j_pane_pid" "$j_window"; then
            stuck "$j" "$age" "its pane is not at a prompt"
        elif [ "${j_typed:-0}" -ge 2 ]; then
            fail "$j" "the resume did not start, twice"
        # Not while it would come up toolless (and never on screen: type_line).
        elif [ -n "$(mcp_down)" ]; then
            stuck "$j" "$age" "MCP is down"
        else
            say "recovery: typing $j_window's resume"
            bring_back "$j"
            [ $? = 2 ] && [ -n "$NOTYPE" ] && stuck "$j" "$age" "$NOTYPE"
        fi
    done
}

# --- the lock ---------------------------------------------------------------------
LOCKED=0
# shellcheck disable=SC2046,SC2005  # word-split on purpose: one blank each
lstart() { echo $(LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null); }
# The lock's holder is alive and IS an agent-refresh: the recorded start time
# and a command line that says so (never a reused pid).
holder_ours() {   # <pid> <lstart>
    [ -n "$2" ] && kill -0 "$1" 2>/dev/null && [ "$(lstart "$1")" = "$2" ] || return 1
    # codex-limit's restart takes this lock too (dot_local/bin/codex-limit:
    # refresh_lock), so a sleep, a refresh and a limit restart never meet in
    # one tab.
    case "$(ps -ww -o command= -p "$1" 2>/dev/null)" in *agent-refresh.sh*|*codex-limit*) return 0 ;; esac
    return 1
}
lock() {
    local pid="" start="" mt age i aside mpid="" mstart="" mmt
    mkdir -p "$STATE_DIR"
    if ! mkdir "$LOCK" 2>/dev/null; then
        # The pid before the mtime: a lock retaken in between then shows the
        # new mtime with the old pid, which the check after the mv catches.
        [ -f "$LOCK/pid" ] && { read -r pid; read -r start; } <"$LOCK/pid"
        mt=$(stat -f %m "$LOCK" 2>/dev/null) || return 1
        age=$(( $(date +%s) - mt ))
        case "$pid" in
            ''|*[!0-9]*)
                # No pid yet: being taken right now, or left by a crash.
                [ "$age" -gt 10 ] || return 1 ;;
            *)
                if holder_ours "$pid" "$start"; then
                    [ "$age" -gt "$LOCK_MAX" ] || return 1
                    # Hung past its own watchdog: ended (its journal stays).
                    say "lock held ${age}s by $pid: ending it"
                    kill -TERM "$pid" 2>/dev/null
                    for i in 1 2 3 4 5 6; do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
                    holder_ours "$pid" "$start" && kill -KILL "$pid" 2>/dev/null
                fi ;;
        esac
        # Stale: renamed first, so of two breakers only one takes it. (A holder
        # that just ended may have removed it itself.) Then the renamed dir must
        # be the one judged stale (same pid, start and mtime; mv keeps the
        # mtime): another breaker may have broken it and taken a fresh one
        # between our look and our mv. That live lock goes back, and this tick
        # stands down.
        aside="$LOCK.stale.$$"
        if mv "$LOCK" "$aside" 2>/dev/null; then
            [ -f "$aside/pid" ] && { read -r mpid; read -r mstart; } <"$aside/pid"
            mmt=$(stat -f %m "$aside" 2>/dev/null)
            if [ "$mpid" != "$pid" ] || [ "$mstart" != "$start" ] || [ "$mmt" != "$mt" ]; then
                # macOS mv has no atomic rename-unless-exists: should a third
                # tick mkdir the lock between this test and the mv, the
                # put-back nests inside that new lock, and its unlock's rm -rf
                # removes it with the lock.
                [ -e "$LOCK" ] || mv "$aside" "$LOCK" 2>/dev/null
                rm -rf "$aside"
                return 1
            fi
            rm -rf "$aside"
        fi
        mkdir "$LOCK" 2>/dev/null || return 1
    fi
    # Our pid, noclobber: a failed write means the dir we made was moved
    # aside meanwhile (gone, or replaced by another tick's lock, its pid file
    # not ours to overwrite). This tick stands down; nothing here is ours to
    # remove.
    local wrote
    set -C
    printf '%s\n%s\n' $$ "$(lstart $$)" >"$LOCK/pid" 2>/dev/null
    wrote=$?
    set +C
    [ "$wrote" = 0 ] || return 1
    LOCKED=1
    trap unlock EXIT
    trap 'exit 1' INT TERM HUP
    # The watchdog: one process, ours alone (it acts only while still our child).
    PERL_BADLANG=0 perl -e 'my ($t, $p) = @ARGV; sleep $t; kill "TERM", $p if getppid == $p;
        sleep 15; kill "KILL", $p if getppid == $p' "$TICK_MAX" $$ >/dev/null 2>&1 </dev/null &
    WATCHDOG=$!
}
# By hand (sleep, restore): a few seconds' grace for a tick that holds it.
lock_wait() {   # <seconds>
    local i=0
    until lock; do
        i=$((i + 1))
        [ "$i" -lt $(($1 * 2)) ] || return 1
        sleep 0.5
    done
}
unlock() {
    [ "$LOCKED" = 1 ] || return 0
    unsize
    kill "$WATCHDOG" 2>/dev/null
    local pid=""
    [ -f "$LOCK/pid" ] && read -r pid <"$LOCK/pid"
    [ "$pid" = $$ ] && rm -rf "$LOCK"
    LOCKED=0
}

# --- main ---------------------------------------------------------------------------
fmt_idle() {
    case "${1:-}" in
        ''|*[!0-9]*) printf '?' ;;
        *) if [ "$1" -ge 86400 ]; then printf '%dd%02dh' $(($1 / 86400)) $(($1 % 86400 / 3600))
           else printf '%dh%02dm' $(($1 / 3600)) $(($1 % 3600 / 60)); fi ;;
    esac
}
describe() { printf '%s %s [%s] "%s"' "$r_win" "${r_key:--}" "$r_sess" "$r_title"; }

# Nothing restarts this tick: `check` is done (0), `once` refused (3). A
# `check` holding the lock still runs the sleep sweep: its own rules decide
# (battery and the installed version are refresh's alone).
stop() {
    say "skip: $*"
    [ "$verb" = once ] && exit 3
    [ "$verb" = check ] && [ "$LOCKED" = 1 ] && sleep_sweep
    exit 0
}

# --- sleep ---------------------------------------------------------------------------
# Agent sleep (docs/agent-sleep.md): an idle agent tab's PROCESS ends, its tab
# stays. Every harness the workspace knows (claude, abby, codex, opencode, grok,
# copilot, agy), each only where its session, composer and return can all be
# read (agent_now, box_empty). Refresh's first half (judge_process, the record,
# last_look, SIGTERM, the shell back at its prompt), then one line typed there:
#   <viewer> sleep-view --record <rec> && touch <rec>.woke && cd <cwd> && <resume>
# (a subagent's: `&& { <resume>; <agent-spawn's exit tail>; }`). The viewer
# shows the last screen until Space Space (or `wake`: SIGUSR1), and exits 0:
# the shell runs the rest, the resume. Window option @agent_asleep = "<epoch>
# <kind> <sid>" marks it from before the kill until the agent is back (the
# indicator's start hooks unset it; so do `wake --wait` and the sweep).
# The record agent-sleep/<sid>.json (0600) is the journal: written before the
# kill, removed once the woken agent is seen. Keyed by session id, since
# window ids change over a tmux restart (`restore`). A claude, abby or codex
# draft rides along (sleep_keep_draft) and goes back after the wake (draft_back).
SLEEP_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/agent-sleep"
SLEEP_LOG="$SLEEP_DIR/log"
VIEWER="${AGENT_SLEEP_VIEWER:-$HOME/.local/bin/agent-ui}"
SLEEP_IDLE=7200      # s idle before a sweep sleeps a tab (global option @sleep_idle)
SLEEP_PRESSED=1800   # s, under memory pressure (kern.memorystatus_vm_pressure_level >= 2)
SLEEP_MAX=4          # sleeps per sweep
SLEEP_START_MAX=300  # s into a tick: no further sleep is begun
WAKE_GRACE=90        # s a wake has to bring the agent back
VIEWER_TICKS=40      # 0.25 s each: the viewer up once its line is typed
FAILED_DAYS=7        # a given-up record (its resume command) is kept so long
WAKE_LOCK=${AGENT_SLEEP_WAKE_LOCK:-45}            # s `wake` waits for the lock before typing
SERVER_SETTLE=${AGENT_SLEEP_SERVER_SETTLE:-600}   # s a new server is given for `restore`
X_FIELDS="sid kind window pane pane_pid pid pstart server cwd cmd tail spawn line slept_at idle_since rss_kb title cols rows snapshot phase typed told woke_seen failed failed_at draft draft_file draft_done catchup"
DRAFT_BACK_TICKS=${AGENT_SLEEP_DRAFT_TICKS:-180}  # 0.5 s each: 90 s for a woken composer
SPAWN_BIN="${AGENT_SPAWN_BIN:-$HOME/.local/bin/agent-spawn}"

x_load() {   # <record> → x_*; 1 = unreadable or incomplete, 3 = could not ask
    local f out rc
    for f in $X_FIELDS opts; do eval "x_$f=''"; done
    out=$(helper sload "$1" "$X_FIELDS" 2>/dev/null); rc=$?
    [ "$rc" -le 1 ] || return 3
    [ "$rc" = 0 ] || return 1
    eval "$out"
    [ -n "$x_sid" ] && [ -n "$x_window" ] && [ -n "$x_pane" ] && [ -n "$x_line" ]
}
xset() { helper sset "$@" >/dev/null 2>&1; }   # <record> k v...: merged (never made anew)

# The idle a sweep needs → SLEEP_MIN (PRESSED: lowered by memory pressure).
sleep_min() {
    local v p
    PRESSED=""
    v=$(tmux show-options -gqv @sleep_idle 2>/dev/null)
    case "$v" in ''|*[!0-9]*) v=$SLEEP_IDLE ;; esac
    p=$(bounded 5 "${AGENT_SLEEP_SYSCTL:-/usr/sbin/sysctl}" -n kern.memorystatus_vm_pressure_level 2>/dev/null | tr -d ' \n')
    case "$p" in ''|*[!0-9]*) p=0 ;; esac
    if [ "$p" -ge 2 ] && [ "$v" -gt "$SLEEP_PRESSED" ]; then v=$SLEEP_PRESSED PRESSED=1; fi
    SLEEP_MIN=$v
}

# No viewer, no sleep: the kill would leave a bare shell. Asked once a run.
VIEWER_OK=""
viewer_ok() {
    if [ -z "$VIEWER_OK" ]; then
        if [ -x "$VIEWER" ] && bounded 5 "$VIEWER" sleep-view --help >/dev/null 2>&1; then VIEWER_OK=1; else VIEWER_OK=0; fi
    fi
    [ "$VIEWER_OK" = 1 ] || { no "no sleep viewer ($VIEWER sleep-view)"; return 1; }
}
# The leading space keeps it out of the shell's history (as resume_line). The
# viewer exits 0 only for a wake, so `<record>.woke` (its mtime) says one
# happened: the sweep tells a failed wake from a viewer that died that way.
# No `clear`: the viewer leaves a clean screen that says "waking <title>…".
# A subagent's resume carries agent-spawn's exit tail (spawn_tail) in one
# group with it, `{ <resume>; <tail>; }`: the tail gets the resume's own $?
# (a woken child that later really exits is recorded), and a viewer that
# ends any other way (exit 1) runs neither.
# A carried-over draft (any 5th argument): `_draft_back` is started, detached,
# right before the resume, and pastes the draft into its composer once it is
# up (draft_back). It is the line's own: nothing of ours runs at a Space Space.
#   ... && cd <cwd> && ( /bin/bash <this script> _draft_back <rec> </dev/null >/dev/null 2>&1 & ) && <resume>
# (a subshell's `&`: no job, so no job-control line from zsh or bash; it
# exits 0 at once, so the resume still runs only after a good cd.)
sleep_line() {   # <record> <cwd> <resume> [tail] [draft] [kind]
    printf ' %s sleep-view --record %s && touch %s && cd %s && %s%s' "$(squote "$VIEWER")" "$(squote "$1")" \
        "$(squote "$1.woke")" "$(squote "$2")" "$(draft_run "$1" "${5:-}")" "$(resume_run "$3" "${4:-}" "$1" "${6:-}")"
}
# `wake` with no viewer up: the sleep line's tail, its `touch <record>.woke`
# included (a wake happened: the sweep's grace, agent-spawn's `_exited`).
wake_line() {   # <record> <cwd> <resume> [tail] [draft] [kind]
    printf ' touch %s && clear && cd %s && %s%s' "$(squote "$1.woke")" "$(squote "$2")" \
        "$(draft_run "$1" "${5:-}")" "$(resume_run "$3" "${4:-}" "$1" "${6:-}")"
}
draft_run() {   # <record> [draft]
    [ -n "${2:-}" ] || return 0
    printf '( /bin/bash %s _draft_back %s </dev/null >/dev/null 2>&1 & ) && ' "$(squote "$SELF")" "$(squote "$1")"
}
# CATCH-UP (the catch-up skill): with `tmux set -g @wake_catchup 1` (off by
# default: he wants a woken tab quiet) a claude or abby tab Mack woke himself
# resumes with a first message, `catch me up (…)`. Which wake it was is only
# known when it happens, so the line asks `_catchup <record>` then, and adds
# the prompt only when that prints one: `_ar_cu=$(…) && <resume> ${_ar_cu:+"$_ar_cu"}`
# (one word or none, in zsh and bash; the assignment's status is 0, so the
# chain is unbroken). Never for a subagent (its line carries a tail: it is
# woken to take work) or another harness.
resume_run() {   # <resume> [tail] [record] [kind]
    if [ -n "${2:-}" ]; then printf '{ %s; %s; }' "$1" "$2"; return 0; fi
    case "${4:-}" in
        claude|abby)
            [ -n "${3:-}" ] || { printf '%s' "$1"; return 0; }
            printf '_ar_cu=$(/bin/bash %s _catchup %s 2>/dev/null </dev/null || :) && %s ${_ar_cu:+"$_ar_cu"}' \
                "$(squote "$SELF")" "$(squote "$3")" "$1" ;;
        *) printf '%s' "$1" ;;
    esac
}
# `_catchup <record>`: the prompt, when this wake was Mack's own: Space Space
# or Enter in the viewer (nothing wrote woke_seen), or `wake --catch-up` (his
# ⌥W , and the phone app's Wake: catchup 1). Any other `wake` (a message_agent or agent-spawn send to
# the tab, a restart's sleep-and-wake) writes woke_seen and no catchup, so it
# resumes with nothing typed. Only with @wake_catchup 1, whichever way he woke
# it; a snooze's own catch-up is closed-tabs.sh's (@auto_catchup).
CATCHUP_WAKE_PROMPT='catch me up (sent automatically: this tab just woke from sleep)'
sleep_catchup() {   # <record>
    [ -f "$1" ] || return 0
    x_load "$1" || return 0
    case "$x_kind" in claude|abby) ;; *) return 0 ;; esac
    [ -z "$x_tail" ] || return 0
    # A draft carried over to be pasted back: Mack had something of his own
    # to say, and a turn the catch-up started would make draft_back hand it
    # over ("it was in use first") instead of pasting it.
    [ -n "$x_draft_file" ] && [ -z "$x_draft_done" ] && return 0
    [ "$(tmux show-options -gqv @wake_catchup 2>/dev/null)" = 1 ] || return 0
    if [ -z "$x_woke_seen" ] || [ "$x_catchup" = 1 ]; then printf '%s' "$CATCHUP_WAKE_PROMPT"; fi
    return 0
}
# The shell snippet agent-spawn's launch line ends with, for spawn <id>
# (`agent-spawn _tail ID`; one that does not answer, or answers oddly: built
# here the way its launch_line builds it) → TAIL, without a leading `;`.
# 1 = WHY: no id of agent-spawn's shape, or no agent-spawn to record it.
spawn_tail() {   # <spawn id>
    local out t
    TAIL=""
    case "$1" in s-*) ;; *) no "a subagent with no agent-spawn id (its exit could not be recorded)"; return 1 ;; esac
    case "${1#s-}" in ''|*[!a-z0-9]*) no "a subagent with an odd agent-spawn id: $1"; return 1 ;; esac
    [ -x "$SPAWN_BIN" ] || { no "no agent-spawn ($SPAWN_BIN): a woken subagent's exit could not be recorded"; return 1; }
    out=$(bounded 10 "$SPAWN_BIN" _tail "$1" 2>/dev/null) || out=""
    t=$out
    while :; do case "$t" in ' '*|';'*) t=${t#?} ;; *) break ;; esac; done
    while :; do case "$t" in *' '|*';') t=${t%?} ;; *) break ;; esac; done
    case "$t" in *[[:cntrl:]]*) t="" ;; *_exited*"$1"*) ;; *) t="" ;; esac
    [ -n "$t" ] || t="command $(squote "$SPAWN_BIN") _exited $(squote "$1") \$?"
    TAIL=$t
}
# A session id that may become a path: no slash, no leading dot, no "..".
sid_ok() {
    case "$1" in [A-Za-z0-9]*) ;; *) return 1 ;; esac
    case "$1" in *[!A-Za-z0-9_-]*) return 1 ;; esac
}
# A wake was seen in the loaded record's window: @agent_woke dates its idle
# clock from now (parse_row), whatever SessionStart did or did not restamp.
woke_stamp() { tmux set-option -w -t "$x_window" @agent_woke "$(date +%s)" >/dev/null 2>&1; return 0; }
# Every process on a terminal but <pane pid> (its shell), one "<pid> <lstart>"
# line each (the start time: a reused pid is another process).
tty_procs() {   # <pane tty> <pane pid>
    local t=${1#/dev/} out
    case "$t" in ''|*/*|*[!A-Za-z0-9]*) return 1 ;; esac
    out=$(LC_ALL=C ps -t "$t" -o pid= -o lstart= 2>/dev/null) || return 1
    printf '%s\n' "$out" | awk -v sh="$2" '$1 != sh && $1 ~ /^[0-9]+$/ { p = $1; $1 = ""; sub(/^ +/, ""); print p " " $0 }'
}
# T_PROCS's processes still on T_TTY: their pids, space-separated.
tty_left() {
    local now line out=""
    [ -n "${T_PROCS:-}" ] || return 0
    now=$(tty_procs "$T_TTY" "$x_pane_pid") || return 0
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        printf '%s\n' "$now" | grep -Fxq -- "$line" && out="$out${out:+ }${line%% *}"
    done <<<"$T_PROCS"
    printf '%s' "$out"
}
# <pid> and every process under it, one pid a line.
tree_pids() {
    ps -A -o pid= -o ppid= 2>/dev/null | awk -v root="$1" '
        { kids[$2] = kids[$2] " " $1 }
        END {
            q[++e] = root
            for (s = 1; s <= e; s++) { print q[s]; n = split(kids[q[s]], c, " "); for (j = 1; j <= n; j++) q[++e] = c[j] }
        }'
}
# KB resident in <pid> and everything under it.
tree_rss() {
    ps -A -o pid= -o ppid= -o rss= 2>/dev/null | awk -v root="$1" '
        { pp[$1] = $2; rs[$1] = $3 }
        END {
            for (p in pp) {
                q = p; n = 0
                while (q != "" && q + 0 > 1 && n < 30) { if (q + 0 == root + 0) { s += rs[p]; break } q = pp[q]; n++ }
            }
            print s + 0 }'
}
# The pane shell's foreground job is the viewer (of that record, if named): →
# VPID, its process group.
viewer_in() {   # <pane pid> [record]
    local fg cmd
    VPID=""
    fg=$(ps_num tpgid "$1")
    case "$fg" in ''|*[!0-9]*|0) return 1 ;; esac
    [ "$fg" != "$1" ] || return 1
    cmd=$(ps -ww -o command= -p "$fg" 2>/dev/null)
    case "$cmd" in *" sleep-view "*|*" sleep-view") ;; *) return 1 ;; esac
    [ -z "${2:-}" ] || case "$cmd" in *"$2"*) ;; *) return 1 ;; esac
    VPID=$fg
}
# An argv that names the loaded record's session as a word (`--resume <sid>`,
# `resume <sid>`, `-r <sid>`, `--conversation=<sid>`…).
names_sid() {   # <argv>
    case " $(printf '%s' "$1" | tr '\t=' '  ') " in *" $x_sid "*) return 0 ;; esac
    return 1
}
# The agent agent_now found (s_*) is the loaded record's conversation, back:
# of its kind (abby and claude both run claude) and its session id, or, a
# compaction or a /new giving a new id, launched to resume that id. Only an
# opencode (its title hides its argv) whose session is not resolved yet, under
# a new pid, after a wake was issued (woke_seen, or <record>.woke since the
# sleep), counts as the line's own resume: any other unresolved agent may be
# one Mack started by hand, and taking it for ours would drop the record.
x_ours() {
    local wk
    [ "$s_tool" = "$(kind_tool "${x_kind:-claude}")" ] || return 1
    [ -n "$s_sid" ] && [ "$s_sid" = "$x_sid" ] && return 0
    names_sid "$(ps -ww -o command= -p "$s_pid" 2>/dev/null)" && return 0
    [ "${x_kind:-}" = opencode ] && [ -z "$s_sid" ] && [ "$s_pid" != "$x_pid" ] || return 1
    [ -n "$x_woke_seen" ] && return 0
    wk=$(stat -f %m "$SLEEP_DIR/$x_sid.json.woke" 2>/dev/null) || return 1
    [ "$wk" -ge "${x_slept_at:-0}" ] 2>/dev/null
}
# The loaded record's marker off its tab, if it is still that one.
unmark() {
    local mk
    mk=$(tmux show-options -wqv -t "$x_window" @agent_asleep 2>/dev/null) || return 0
    case "$mk" in *" $x_sid") tmux set-option -uw -t "$x_window" @agent_asleep >/dev/null 2>&1 ;; esac
    return 0
}
sleep_drop() {   # <record>: it and its snapshot gone
    rm -f "$1" "$1.woke"
    case "$x_snapshot" in "$SLEEP_DIR"/*) rm -f "$x_snapshot" ;; esac
    rm -f "$TOASTS/asleep-${x_window#@}"
}
# The loaded record's saved draft, gone: only ever while its agent is still
# alive, the draft still in its own composer (a sleep undone before or despite
# the kill). Never for a woken tab: that file is draft_back's.
drop_draft() {
    case "$x_draft_file" in "$DRAFTS"/sleep-*.txt) rm -f "$x_draft_file" ;; esac
    x_draft_file=""
}
# Where the loaded record's draft waits, if it never went back.
sleep_draft_note() {
    [ -n "$x_draft_file" ] && [ -f "$x_draft_file" ] || return 0
    [ "$x_draft_done" = back ] && return 0
    printf ' Its unsent draft is in %s.' "$x_draft_file"
}
# A sleep's draft file goes through three names in drafts/:
#   sleep-<sid>-<epoch>.txt         its record's, waiting for the wake
#   sleep-<sid>-<epoch>.txt.taking  claimed by draft_back (mtime: the claim)
#   handed-<sid>-<epoch>.txt        Mack's: he was told where it is (mtime:
#                                   then; pruned DRAFT_DAYS after)
# A rename moves it on, so of two takers (draft_back, a sweep) only one has it,
# and nothing is ever pasted or told twice.
ORPHAN_GRACE=180   # s a waiting file outlives its record before it is handed over
TAKING_MAX=300     # s a claim may stand (draft_back gives up within ~2 min)
# <file> → handed-<…>.txt, touched: TAKEN. 1 = it was not there (taken).
draft_take() {   # <file>
    local core=${1##*/}
    core=${core%.taking}; core=${core#sleep-}
    TAKEN="$DRAFTS/handed-$core"
    mv "$1" "$TAKEN" 2>/dev/null || return 1
    touch "$TAKEN" 2>/dev/null
    return 0
}
draft_told() {   # <file> <why> [title]
    say "${3:-a sleeping tab}: its draft was not put back ($2); it is in $1"
    if [ -n "${3:-}" ]; then toast "Agent wake" "$3: its unsent draft could not be put back ($2). It is in $1"
    else toast "Agent wake" "A sleeping tab's unsent draft could not be put back ($2). It is in $1"; fi
}
# The loaded record's draft, still waiting in its own file (no draft_back has
# it, never handed over): handed over now (the caller tells Mack). 1 = none.
hand_pending() {   # <record>
    case "$x_draft_file" in "$DRAFTS"/sleep-*.txt) ;; *) return 1 ;; esac
    [ -f "$x_draft_file" ] && [ -z "$x_draft_done" ] || return 1
    draft_take "$x_draft_file" || return 1
    x_draft_file=$TAKEN x_draft_done=handed
    [ -f "$1" ] && xset "$1" draft_file "$TAKEN" draft_done handed
    return 0
}
# sleep_drop for a tab that will not wake through its line (its conversation
# resumed another way, its tab closed): a draft still waiting is handed over
# and told. Just after a wake (a draft_back may be about to claim it) it is
# only touched: draft_strays hands it over once ORPHAN_GRACE has passed.
sleep_drop_told() {   # <record> <why>
    local wk
    case "$x_draft_file" in "$DRAFTS"/sleep-*.txt) ;; *) sleep_drop "$1"; return 0 ;; esac
    if [ -f "$x_draft_file" ] && [ -z "$x_draft_done" ]; then
        wk=$x_woke_seen
        [ -z "$wk" ] && wk=$(stat -f %m "$1.woke" 2>/dev/null)
        case "$wk" in ''|*[!0-9]*) wk=0 ;; esac
        if [ $(( $(date +%s) - wk )) -lt "$ORPHAN_GRACE" ]; then touch "$x_draft_file"
        elif hand_pending "$1"; then draft_told "$x_draft_file" "$2" "$x_title"
        fi
    fi
    sleep_drop "$1"
}
# Drafts no record or draft_back holds any longer, handed over and told once
# (never pasted): a waiting file whose record is gone past ORPHAN_GRACE
# (closed-tabs.sh removes the record of an asleep tab it closes), and a claim
# past TAKING_MAX (its draft_back died: a reboot, a logout).
draft_strays() {
    local f s mt now why title r
    now=$(date +%s)
    for f in "$DRAFTS"/sleep-*.txt "$DRAFTS"/sleep-*.txt.taking; do
        [ -f "$f" ] || continue
        mt=$(stat -f %m "$f" 2>/dev/null) || continue
        s=${f##*/sleep-}; s=${s%.taking}; s=${s%-*}
        r="$SLEEP_DIR/$s.json"
        case "$f" in
            *.taking) [ $((now - mt)) -ge "$TAKING_MAX" ] || continue
                      why="its wake was cut short" ;;
            *)  [ -e "$r" ] && continue
                [ $((now - mt)) -ge "$ORPHAN_GRACE" ] || continue
                why="its tab was closed, or resumed another way, while asleep" ;;
        esac
        title=""
        [ -e "$r" ] && x_load "$r" && [ "$x_draft_file" = "${f%.taking}" ] && title=$x_title
        draft_take "$f" || continue
        [ -n "$title" ] && xset "$r" draft_file "$TAKEN" draft_done handed
        draft_told "$TAKEN" "$why" "$title"
    done
    return 0
}
# The saved options back (the backstop for a SessionEnd that cleared them),
# while the tab is still asleep: the guard and the writes are ONE tmux command
# (if-shell -F on the marker), so a woken agent whose start unset the marker
# in between never has its fresh @agent_since or state overwritten.
put_opts() {
    local o v cmds=""
    case "$x_window" in @*[!0-9]*|@|'') return 0 ;; @*) ;; *) return 0 ;; esac
    while IFS= read -r -d $'\x1e' o; do
        v=${o#*"$US"}; o=${o%%"$US"*}
        [ -n "$o" ] && [ -n "$v" ] || continue
        case "$o" in @[A-Za-z0-9_]*) ;; *) continue ;; esac
        case "$o" in *[!A-Za-z0-9_@-]*) continue ;; esac
        cmds="$cmds${cmds:+ ; }set-option -w -t $x_window -- $o $(tq "$v")"
    done < <(printf '%s\x1e' "$x_opts")
    [ -n "$cmds" ] && tmux if-shell -F -t "$x_window" '#{@agent_asleep}' "$cmds" >/dev/null 2>&1
    return 0
}
# One word for tmux's command parser (a command string, as if-shell takes):
# double-quoted, its \ " $ escaped (a ; or # inside quotes is plain text), and
# a leading ~, which tmux expands even there: put_opts turned the label
# `~/class planning` into `/Users/…/class planning` (2026-12-16).
tq() {
    local s=$1
    s=${s//\\/\\\\}; s=${s//\"/\\\"}; s=${s//\$/\\\$}
    case "$s" in '~'*) s="\\$s" ;; esac
    printf '"%s"' "$s"
}
# Given up on the loaded record: the marker goes, the record stays (with its
# resume command, FAILED_DAYS), and Mack is told how to bring it back.
sleep_fail() {   # <record> <why> [title] [running]
    unmark
    rm -f "$TOASTS/asleep-${x_window#@}" "$1.woke"
    xset "$1" failed "$2" failed_at "$(date +%s)"
    # Never retyped: a draft still waiting is Mack's now (the toast says where).
    hand_pending "$1"
    say "FAILED $x_window ($x_title): $2"
    if [ -n "${4:-}" ]; then toast "${3:-Agent sleep failed}" "$x_title: $2.$(sleep_draft_note)"
    else toast "${3:-Agent sleep failed}" "$x_title: $2.$(sleep_draft_note) Bring it back: cd $(squote "$x_cwd") && $x_cmd"; fi
}

# The parsed row's window, judged for sleep (contract rule 8): 0 with c_cmd and
# s_*; 1 = WHY. The window rules are row_ok's (MODE=sleep), the process's
# judge_process's: refresh's own guards, minus its version rule.
sleep_judge() {
    local rc
    c_cmd="" c_draft="" c_why="" c_tail=""
    viewer_ok || return 1
    row_ok || return 1
    case "$r_skind" in claude|abby) kind_tick "$r_skind" || return 1 ;; esac
    agent_now "$r_win" "$r_pane" "$r_ppid" "$r_skind"; rc=$?
    case "$r_skind:$rc" in
        claude:1|abby:1) no "no registered Claude Code process"; return 1 ;;
        *:1) no "no $r_skind process in the pane"; return 1 ;;
        *:2) no "two Claude Code processes"; return 1 ;;
        claude:3|abby:3) no "the session files could not be read"; return 1 ;;
        *:3) no "its process could not be looked up"; return 1 ;;
    esac
    case "$s_status" in idle|shell) ;; *) no "session status ${s_status:-unknown}"; return 1 ;; esac
    [ -e "$(journal_of "$r_win")" ] && { no "an agent-refresh restart is in flight"; return 1; }
    # A subagent's typed line ends with agent-spawn's exit tail (sleep_line).
    if [ -n "$r_child" ]; then spawn_tail "$r_spawn" || return 1; c_tail=$TAIL; fi
    JUDGED_AT=""
    judge_process || return 1
    JUDGED_AT=$SECONDS
}
# Claude Code's own reasons no tab of that config dir may sleep now (helper
# claudetick: a resume that would stop at a dialog, opusplan), asked once a
# run per kind. 1 = WHY.
KT_claude="" KT_abby="" KT_claude_done="" KT_abby_done=""
kind_tick() {   # <claude|abby>
    local why
    if [ "$1" = abby ]; then
        [ -n "$KT_abby_done" ] || { KT_abby=$(helper claudetick "$HOME/.claude-abby" 2>/dev/null) || KT_abby="its own checks failed"; KT_abby_done=1; }
        why=$KT_abby
    else
        [ -n "$KT_claude_done" ] || { KT_claude=$(helper claudetick "$HOME/.claude" 2>/dev/null) || KT_claude="its own checks failed"; KT_claude_done=1; }
        why=$KT_claude
    fi
    [ -z "$why" ] || { no "$why"; return 1; }
}

# A sleep's draft (c_draft), read whole (read_draft) and kept: in
# drafts/sleep-<sid>-<epoch>.txt (0600) and in the record (draft, draft_file;
# draft_done: "back" once pasted, "handed" once given up on). → x_*; 1 = WHY.
sleep_keep_draft() {   # <record> <window> <pane>
    local f
    f="$DRAFTS/sleep-$x_sid-$(date +%s).txt"
    # codex: through its editor, byte for byte (the file is the draft; the
    # record's copy is for reading only: $(…) drops trailing newlines).
    if [ "$x_kind" = codex ]; then
        ( umask 077; mkdir -p "$DRAFTS" ) || { no "its draft could not be saved"; return 1; }
        codex_read_draft "$3" "$x_pane_pid" "$x_pid" "$f" || return 1
        DRAFT=$(cat "$f")
        if ! { xset "$1" draft "$DRAFT" draft_file "$f" draft_done "" && x_load "$1" && [ "$x_draft_file" = "$f" ]; }; then
            rm -f "$f"; no "its draft could not be saved"; return 1
        fi
        return 0
    fi
    read_draft "$2" "$3" || return 1
    if ! { ( umask 077; mkdir -p "$DRAFTS" && printf '%s\n' "$DRAFT" >"$f" ) \
            && xset "$1" draft "$DRAFT" draft_file "$f" draft_done "" && x_load "$1" && [ "$x_draft_file" = "$f" ]; }; then
        rm -f "$f"; no "its draft could not be saved"; return 1
    fi
}

# Put the judged window to sleep (r_*, s_*, c_cmd). 0 asleep, 3 refused at the
# last moment (WHY), 1 failed, 2 left half done for the sweep.
sleep_one() {
    local win=$r_win pid=$s_pid rec snap o v fmt="" vals kv=() wh rss now
    sid_ok "$s_sid" || { no "its session id cannot name a record: $s_sid"; return 3; }
    rec="$SLEEP_DIR/$s_sid.json" snap="$SLEEP_DIR/$s_sid.ansi"
    rm -f "$rec.woke"
    ( umask 077; mkdir -p "$SLEEP_DIR" ) || { no "$SLEEP_DIR could not be made"; return 3; }
    # All or nothing, as restart(): a read that failed is no unset option.
    for o in $SAVE_OPTS $SLEEP_OPTS; do fmt="$fmt#{$o}$US"; done
    vals=$(tmux display-message -p -t "$win" "${fmt}#{pane_width} #{pane_height}${US}end" 2>/dev/null) \
        || { no "its options could not be read"; return 3; }
    for o in $SAVE_OPTS $SLEEP_OPTS; do
        case "$vals" in *"$US"*) ;; *) no "its options could not be read"; return 3 ;; esac
        v=${vals%%"$US"*}; vals=${vals#*"$US"}
        [ -n "$v" ] && kv+=("opt:$o" "$v")
    done
    wh=${vals%%"$US"*}; vals=${vals#*"$US"}
    [ "$vals" = end ] || { no "its options could not be read"; return 3; }
    case "$wh" in [0-9]*' '[0-9]*) ;; *) no "its size could not be read"; return 3 ;; esac
    rss=$(tree_rss "$pid")
    rm -f "$rec" "$snap"
    # The visible screen as it is, before the kill: the viewer's preview.
    if ! ( umask 077; tmux capture-pane -e -p -t "$r_pane" >"$snap" ) 2>/dev/null || [ ! -s "$snap" ]; then
        rm -f "$snap"; no "its screen could not be captured"; return 3
    fi
    now=$(date +%s)
    if ! { helper sset "$rec" sid "$s_sid" kind "$r_skind" window "$win" pane "$r_pane" pane_pid "$r_ppid" pid "$pid" \
            pstart "$s_pstart" server "$SERVER_START" cwd "$s_cwd" cmd "$c_cmd" tail "$c_tail" spawn "${c_tail:+$r_spawn}" \
            line "$(sleep_line "$rec" "$s_cwd" "$c_cmd" "$c_tail" "$c_draft" "$r_skind")" \
            slept_at "$now" idle_since "$r_sepoch" rss_kb "$rss" title "$r_title" cols "${wh% *}" rows "${wh#* }" \
            snapshot "$snap" phase killing typed 0 told "" woke_seen "" failed "" failed_at "" ${kv[@]+"${kv[@]}"} >/dev/null 2>&1 \
            && x_load "$rec"; }; then
        rm -f "$rec" "$snap"; no "its record could not be written"; return 3
    fi
    # By hand (a key: Mack waits on it), the judge having ended under 2 s ago:
    # only the cheap facts again. A full last_look's first read is itself
    # further from the signal than that judge was. (A draft: the full one; the
    # light one refuses on a composer with text.)
    if [ "$verb" = sleep ] && [ -z "$c_draft" ] && [ -n "${JUDGED_AT:-}" ] && [ $((SECONDS - JUDGED_AT)) -le 1 ]; then
        last_look_hand "$win" "$r_pane" "$pid" "$s_pstart" "$r_ppid" "$s_sid"
    else
        last_look "$win" "$r_pane" "$r_ppid" "$pid" "$s_pstart" "$s_sid"
    fi || { rm -f "$rec" "$snap"; no "changed at the last moment: $WHY"; return 3; }
    # What the kill must end: every process on its terminal but the shell, all
    # of them the agent or under it (copilot's Homebrew build runs its CLI
    # under a supervisor; a child left on the terminal would draw over the
    # viewer). Anything else there (a job of the shell's) would outlive it.
    T_TTY=$(tmux display-message -p -t "$r_pane" '#{pane_tty}' 2>/dev/null)
    T_PROCS=$(tty_procs "$T_TTY" "$r_ppid") || { rm -f "$rec" "$snap"; no "its terminal's processes could not be listed"; return 3; }
    local tree line foreign=""
    tree=" $(tree_pids "$pid" | tr '\n' ' ') "
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        case "$tree" in *" ${line%% *} "*) ;; *) foreign="$foreign ${line%% *}" ;; esac
    done <<<"$T_PROCS"
    [ -z "$foreign" ] || { rm -f "$rec" "$snap"; no "other processes on its terminal (pid$foreign)"; return 3; }
    # Its draft (c_draft: claude, abby, codex), read whole and kept in drafts/
    # and the record (claude's: the window made wide for a second or two, on
    # screen too: the snapshot above is at its own size; codex's: one Ctrl+G
    # through codex-editor); then, since that took a while, the cheap facts
    # once more, as restart() does.
    if [ -n "$c_draft" ]; then
        if ! sleep_keep_draft "$rec" "$win" "$r_pane"; then
            rm -f "$rec" "$snap"; no "its draft cannot be carried over: $WHY"; return 3
        fi
        local on
        on=$(tmux display-message -p -t "$r_pane" "#{window_active_clients}${US}#{window_id}" 2>/dev/null)
        [ "$verb" = sleep ] && case "$on" in *"$US"*) on="0$US${on#*"$US"}" ;; esac
        if ! still_idle "$win" || ! { [ "$on" = "0${US}$win" ] && same_proc "$pid" "$s_pstart" || no "it was just used"; }; then
            rm -f "$rec" "$snap" "$x_draft_file"; no "changed at the last moment: $WHY"; return 3
        fi
    fi
    # The marker after the last look (agent-status reads a marked tab as asleep,
    # which would answer that look for it), and nothing but the kill after it.
    if ! tmux set-option -w -t "$win" @agent_asleep "$now $r_skind $s_sid" >/dev/null 2>&1; then
        rm -f "$rec" "$snap"; drop_draft; no "its marker could not be set"; return 3
    fi
    # SIGTERM for every harness, as closed-tabs.sh's close sends it (never -9).
    kill -TERM "$pid" 2>/dev/null
    state_notice      # (its SessionEnd hook posts nothing for a marked tab)
    xset "$rec" phase signalled
    say "sleeping $win ($x_title): $x_kind, pid $pid, session $x_sid, $((rss / 1024)) MB${x_draft_file:+, its draft kept in $x_draft_file}"
    sleep_settle "$rec"
}
# The loaded record's agent was told to end: every process the kill was for
# gone from its terminal (T_PROCS), its shell's prompt, the options, the line,
# the viewer. 0 asleep, 1 failed, 2 left for the sweep.
sleep_settle() {   # <record>
    local i=0 ok=0 any="" on left max=$EXIT_TICKS need=3 nap=0.25 vmax=$VIEWER_TICKS
    j_window=$x_window j_pane=$x_pane j_pane_pid=$x_pane_pid j_line=$x_line j_sid=$x_sid
    # By hand: on screen too, and Mack waits on it: 0.1 s a look (twice the
    # looks: about as long a wait), the prompt read twice running (type_line's
    # own _ready is what gates the typing).
    [ "$verb" = sleep ] && any=any need=2 nap=0.1 max=$((EXIT_TICKS * 2))
    while [ "$ok" -lt "$need" ]; do
        if [ "$i" -ge "$max" ]; then
            left=$(tty_left)
            if kill -0 "$x_pid" 2>/dev/null; then
                # It ignores (or is slow to take) SIGTERM: undone here, never
                # -9 and never typed, so the tab is not shown asleep (and
                # every wake failing) while its agent runs. Nothing to tell.
                put_opts; unmark; sleep_drop "$1"; drop_draft
                say "$x_window: it did not exit on SIGTERM in $((EXIT_TICKS / 4))s (pid $x_pid); left awake, marker and record removed"
                return 1
            elif [ -n "$left" ]; then
                # The agent ended, something it ran did not: never typed over.
                # Given up with its resume command (the record stays).
                put_opts
                sleep_fail "$1" "processes still on its terminal after SIGTERM (pid $left)"
                return 1
            fi
            say "$x_window: its pane is not at a prompt after $((EXIT_TICKS / 4))s; the sweep looks again"
            return 2
        fi
        if kill -0 "$x_pid" 2>/dev/null || [ -n "$(tty_left)" ]; then ok=0
        elif at_prompt "$x_pane" "$x_pane_pid" "$x_window"; then ok=$((ok + 1))
        else
            ok=0
            pane_gone && { sleep_fail "$1" "its tab closed when the agent exited"; return 1; }
        fi
        sleep "$nap"; i=$((i + 1))
    done
    put_opts
    if ! type_line $any; then
        on=$(tmux display-message -p -t "$x_pane" '#{window_active_clients}' 2>/dev/null)
        case "$on" in
            ''|0|*[!0-9]*) say "$x_window: its line was not typed; the sweep types it" ;;
            *)  say "$x_window: on screen, its line was not typed; the sweep types it off screen"
                if [ -z "$x_told" ] && xset "$1" told 1; then
                    toast "Agent asleep" "$x_title is asleep; its preview shows when you leave its tab. Or wake it now: cd $(squote "$x_cwd") && $x_cmd" "asleep-${x_window#@}"
                fi ;;
        esac
        return 2
    fi
    xset "$1" typed "$(( ${x_typed:-0} + 1 ))" phase asleep
    i=0
    until viewer_in "$x_pane_pid" "$1"; do
        i=$((i + 1))
        [ "$i" -lt "$vmax" ] || { say "$x_window: its viewer did not show; the sweep looks again"; return 1; }
        sleep 0.25
    done
    # Asleep to look at: by hand, the row stops saying "sleeping…" now, not
    # after the repaint below.
    [ "$verb" = sleep ] && busy_clear "$x_window"
    state_notice
    # Hooks repaint late (finish()): the options once more.
    sleep 2
    put_opts
    say "asleep: $x_window ($x_title), session $x_sid, freed $((x_rss_kb / 1024)) MB"
    return 0
}

# One record against its tab now, under the lock (the sweep): awake → removed;
# the viewer up → nothing; a shell at its prompt → the line typed again, once;
# a wake that brought nothing back, or a line that cannot be typed for 30 min
# → given up (sleep_fail).
sleep_check() {   # <record> (x_*, the window that carries its marker)
    local rc now age wk fg
    now=$(date +%s)
    age=$(( now - ${x_slept_at:-0} ))
    # When a wake was seen: `wake` writes woke_seen; Space Space leaves only
    # <record>.woke (sleep_line).
    wk=$x_woke_seen
    [ -z "$wk" ] && [ -e "$1.woke" ] && wk=$(stat -f %m "$1.woke" 2>/dev/null)
    case "$wk" in *[!0-9]*) wk="" ;; esac
    j_window=$x_window j_pane=$x_pane j_pane_pid=$x_pane_pid j_line=$x_line j_sid=$x_sid
    agent_now "$x_window" "$x_pane" "$x_pane_pid" "${x_kind:-claude}"; rc=$?
    case "$rc" in
        3) say "$x_window: its agent could not be looked up; later"; return 0 ;;
        2) say "$x_window: two Claude Code processes in its tab; later"; return 0 ;;
    esac
    if [ "$rc" = 0 ]; then
        if [ "$s_pid" = "$x_pid" ]; then
            # The process the sleep was for: never signalled (a tick that died
            # before the kill), or not exiting.
            # (A draft it was to carry is still in its composer: the file goes.)
            if [ "$x_phase" = killing ]; then
                unmark; sleep_drop "$1"; drop_draft; say "$x_window was never signalled; awake as it was"
            elif [ "$age" -ge 120 ]; then
                drop_draft
                [ -z "$x_draft" ] || xset "$1" draft "" draft_file "" draft_done ""
                sleep_fail "$1" "it did not exit on SIGTERM (still running)" "" running
            fi
            return 0
        fi
        if x_ours; then
            woke_stamp; unmark; sleep_drop "$1"; say "$x_window ($x_title) is awake: record removed"
            return 0
        fi
        unmark
        xset "$1" failed "another agent session is in its tab" failed_at "$now"
        say "$x_window: another agent session is in its tab (${s_tool:-?} ${s_sid:-?}); its record is kept"
        return 0
    fi
    if viewer_in "$x_pane_pid" "$1"; then
        [ -z "$x_woke_seen" ] || xset "$1" woke_seen ""
        rm -f "$1.woke"
        return 0
    fi
    if ! at_prompt "$x_pane" "$x_pane_pid" "$x_window"; then
        # Something runs there: the resume starting (a wake), or not ours. A
        # resume of this conversation still starting is never failed.
        fg=$(ps_num tpgid "$x_pane_pid")
        names_sid "$(ps -ww -o command= -p "${fg:-0}" 2>/dev/null)" && return 0
        if [ "${x_typed:-0}" = 0 ]; then
            [ "$age" -ge "$JOURNAL_GIVE_UP" ] && sleep_fail "$1" "its pane is not at a prompt"
        elif [ -z "$wk" ]; then xset "$1" woke_seen "$now"
        elif [ $((now - wk)) -ge "$WAKE_GRACE" ]; then sleep_fail "$1" "it did not come back from its wake" "Agent wake failed"
        fi
        return 0
    fi
    if [ -n "$wk" ]; then
        # Woken (never re-slept): it failed once its grace is past.
        [ $((now - wk)) -ge "$WAKE_GRACE" ] && sleep_fail "$1" "its wake did not bring it back" "Agent wake failed"
        return 0
    fi
    [ "${x_typed:-0}" -ge 2 ] && { sleep_fail "$1" "it did not stay asleep (its viewer ended twice)"; return 0; }
    if type_line; then
        xset "$1" typed "$(( ${x_typed:-0} + 1 ))" phase asleep
        rm -f "$TOASTS/asleep-${x_window#@}"
        say "$x_window ($x_title): its sleep line typed (again)"
        return 0
    fi
    # On screen, or tmux did not answer: later. A kill never typed is given up
    # after 30 min, as refresh's journal is.
    if [ "${x_typed:-0}" = 0 ] && [ "$age" -ge "$JOURNAL_GIVE_UP" ]; then sleep_fail "$1" "its tab stayed on screen"; fi
    return 0
}
# Every record against the tabs, cheap with none.
sleep_tidy() {
    local f marks m mw mp mpp now rc
    draft_strays
    # A wake's stamp outliving its record (closed-tabs.sh removes only the
    # .json and .ansi).
    for f in "$SLEEP_DIR"/*.json.woke; do
        [ -e "$f" ] && [ ! -e "${f%.woke}" ] && rm -f "$f"
    done
    set -- "$SLEEP_DIR"/*.json
    [ -e "$1" ] || return 0
    marks=$(tmux list-windows -a -F "#{window_id}${US}#{pane_id}${US}#{pane_pid}${US}#{@agent_asleep}" 2>/dev/null) && [ -n "$marks" ] || return 0
    now=$(date +%s)
    for f; do
        x_load "$f"
        case $? in
            0) ;;
            3) continue ;;
            *) say "unreadable sleep record ${f##*/}: removed"; rm -f "$f"; continue ;;
        esac
        m=$(printf '%s\n' "$marks" | awk -F"$US" -v s="$x_sid" '{ n = split($4, a, " "); if (n >= 3 && a[3] == s) { print; exit } }')
        if [ -z "$m" ]; then
            # Its tab woke (the indicator cleared the marker) or closed; a given-up
            # one is kept a while for its resume command. One from before a
            # tmux restart that no restore marked again (the server up 10 min):
            # given up, never silently dropped, unless its conversation runs.
            sid_live "$x_sid" "${x_kind:-claude}"; rc=$?
            if [ "$rc" = 3 ]; then continue
            elif [ "$rc" = 0 ]; then
                sleep_drop_told "$f" "its conversation was resumed another way"
                say "$x_sid ($x_title): running again: record removed"
            elif [ -z "$x_failed" ] && [ "$x_server" != "$SERVER_START" ]; then
                [ $((now - SERVER_START)) -ge "$SERVER_SETTLE" ] 2>/dev/null \
                    && sleep_fail "$f" "tmux restarted and its tab did not come back asleep"
            elif [ -z "$x_failed" ]; then
                sleep_drop_told "$f" "its tab was closed, or resumed another way, while asleep"
                say "$x_sid ($x_title): no tab asleep with it: record removed"
            elif [ $((now - ${x_failed_at:-0})) -ge $((FAILED_DAYS * 86400)) ]; then sleep_drop "$f"; fi
            continue
        fi
        [ -z "$x_failed" ] || continue
        IFS="$US" read -r mw mp mpp _ <<<"$m"
        if [ "$mw $mp $mpp $x_server" != "$x_window $x_pane $x_pane_pid $SERVER_START" ]; then
            xset "$f" window "$mw" pane "$mp" pane_pid "$mpp" server "$SERVER_START"
            x_window=$mw x_pane=$mp x_pane_pid=$mpp x_server=$SERVER_START
        fi
        sleep_check "$f"
    done
}
# The agent tabs a sweep may sleep (all: every agent, for --dry-run), longest
# idle first (by any stamp's epoch).
sleep_rows() {   # <all_rows output> [all]
    printf '%s\n' "$1" | awk -F"$US" -v OFS="$US" -v all="${2:-}" '
        (all != "" ? ($11 != "" && $3 == 0) : ($11 ~ /^(claude|codex|opencode|grok|copilot|agy)$/ && $3 == 0 && $16 == "")) {
            if (seen[$1]++) next
            t = ($13 ~ /^[0-9]+( |$)/) ? $13 + 0 : 9999999999
            if (t != 9999999999 && $17 ~ /^[0-9]+$/ && $17 + 0 > t) t = $17 + 0   # @agent_woke
            print t, $0 }' | sort -t"$US" -k1,1n -s | sed "s/^[0-9]*$US//"
}
# The timer's sweep (under the lock): tidy, then up to SLEEP_MAX sleeps.
sleep_sweep() {
    local why rows row rc n=0 tried=0 skipped="" mcp_checked=0 down w ppid mk sid
    MODE=sleep LOGFILE=$SLEEP_LOG
    send_strays
    sleep_tidy
    why=$(helper pausetick 2>/dev/null) || why="its own checks failed"
    [ -n "$why" ] && { say "sweep: skip: $why"; return 0; }
    viewer_ok || { say "sweep: skip: $WHY"; return 0; }
    rows=$(all_rows) && [ -n "$rows" ] || { say "sweep: skip: tmux did not answer"; return 0; }
    # A marker with no record and no viewer: nothing will wake it; cleared.
    while IFS="$US" read -r w ppid mk; do
        [ -n "$w" ] || continue
        sid=${mk##* }
        sid_ok "$sid" && [ -f "$SLEEP_DIR/$sid.json" ] && continue
        viewer_in "$ppid" && continue
        tmux set-option -uw -t "$w" @agent_asleep >/dev/null 2>&1
        say "$w: marked asleep with no record and no viewer: marker cleared"
    done < <(printf '%s\n' "$rows" | awk -F"$US" -v OFS="$US" '$16 != "" && !seen[$1]++ { print $1, $9, $16 }')
    sleep_min
    while IFS= read -r row <&4; do
        [ -n "$row" ] || continue
        # (Nor one the watchdog could cut short: a sleep takes up to ~45 s.)
        [ "$n" -lt "$SLEEP_MAX" ] && [ "$SECONDS" -lt "$SLEEP_START_MAX" ] && [ "$SECONDS" -lt $((TICK_MAX - 90)) ] || break
        parse_row "$row"
        # (A sleep above took seconds: judge what is there now.)
        [ "$tried" -gt 0 ] && parse_row "$(row_of "${row%%"$US"*}")"
        if ! sleep_judge; then skipped="$skipped; $r_win ${r_key:--}: $WHY"; continue; fi
        if [ "$mcp_checked" = 0 ]; then
            down=$(mcp_down); mcp_checked=1
            [ -z "$down" ] || { say "sweep: skip: MCP down: $down"; break; }
        fi
        tried=$((tried + 1))
        sleep_one; rc=$?
        case "$rc" in
            0) n=$((n + 1)) ;;
            3) skipped="$skipped; $r_win ${r_key:--}: $WHY" ;;
        esac
    done 4<<<"$(sleep_rows "$rows")"
    say "sweep: $n asleep${skipped:+$skipped}"
    return 0
}
sleep_sweep_dry() {
    local why down rows row n=0
    why=$(helper pausetick 2>/dev/null) || why="its own checks failed"
    down=$(mcp_down)
    for why in "$why" "${down:+MCP down: $down}"; do
        [ -n "$why" ] && echo "nothing would sleep now: $why"
    done
    sleep_min
    echo "idle needed: $(fmt_secs "$SLEEP_MIN")${PRESSED:+ (memory pressure)}"
    rows=$(all_rows)
    while IFS= read -r row; do
        [ -n "$row" ] || continue
        parse_row "$row"
        printf '%s  idle %s\n' "$(describe)" "$(fmt_idle "$r_sidle")"
        if sleep_judge; then
            n=$((n + 1))
            if [ "$n" -gt "$SLEEP_MAX" ]; then printf '    would sleep on a later tick (max %s each):\n' "$SLEEP_MAX"
            else printf '    WOULD SLEEP:\n'; fi
            printf '    %s\n' "$(sleep_line "$SLEEP_DIR/$s_sid.json" "$s_cwd" "$c_cmd" "$c_tail" "$c_draft" "$r_skind")"
            [ -n "$c_draft" ] && printf '    and the unsent draft in its composer is carried over\n'
        else
            printf '    skip: %s\n' "$WHY"
        fi
    done <<<"$(sleep_rows "$rows" all)"
}
# `sleep @W`, by hand: on screen allowed; --force-idle skips only the idle rule.
sleep_hand() {
    local why row rc
    if [ "$dry" = 0 ]; then
        lock_wait 5 || { say "refused $only: another agent-refresh or agent-sleep is running"; return 3; }
    fi
    why=$(helper pausetick 2>/dev/null) || why="its own checks failed"
    [ -n "$why" ] && { say "refused $only: $why"; return 3; }
    sleep_min
    row=$(row_of "$only")
    # (A failure, not a refusal: 3 is only ever a reason not to sleep it.)
    [ -n "$row" ] || { say "failed $only: no such window"; return 1; }
    parse_row "$row"
    sleep_judge || { say "refused $only: $WHY"; return 3; }
    if [ "$dry" = 1 ]; then
        printf '%s  idle %s\n    WOULD SLEEP:\n    %s\n' "$(describe)" "$(fmt_idle "$r_sidle")" \
            "$(sleep_line "$SLEEP_DIR/$s_sid.json" "$s_cwd" "$c_cmd" "$c_tail" "$c_draft" "$r_skind")"
        [ -n "$c_draft" ] && printf '    and the unsent draft in its composer is carried over\n'
        return 0
    fi
    sleep_one; rc=$?
    case "$rc" in
        0) return 0 ;;
        3) say "refused $only: $WHY"; return 3 ;;
    esac
    return 1
}
# `wake @W [--wait] [--catch-up]`: SIGUSR1 to the viewer in its pane (with none, and the
# shell at its prompt, the resume itself is typed). --wait: until a NEW process
# of that conversation registers in the window (never the corpse's pid), up to
# 90 s. 0 awake (or woken), 3 not asleep, 1 failed.
sleep_wake() {
    local out w pane ppid mk sid rec i rc f mkind t0=$SECONDS left
    out=$(tmux display-message -p -t "$only" "#{window_id}${US}#{pane_id}${US}#{pane_pid}${US}#{@agent_asleep}" 2>/dev/null)
    IFS="$US" read -r w pane ppid mk <<<"$out"
    # Exit 3 is "not asleep" only; no such window (or no answer) is a failure.
    [ "$w" = "$only" ] || { say "failed: no window $only"; return 1; }
    [ -n "$mk" ] || { say "not asleep: $only"; return 3; }
    sid=${mk##* }
    mkind=$(printf '%s' "$mk" | awk '{ print $2 }')
    sid_ok "$sid" || { say "$only: its marker is unreadable: $mk"; return 1; }
    rec="$SLEEP_DIR/$sid.json"
    wake_load() {
        x_load "$rec" || { for f in $X_FIELDS opts; do eval "x_$f=''"; done; }
        x_sid=$sid x_window=$w x_pane=$pane x_pane_pid=$ppid j_sid=$sid
        [ -n "$x_kind" ] || x_kind=${mkind:-claude}
    }
    wake_load
    # Anything but the signal is typed into the pane: under the lock, so a
    # sleep still settling (or the sweep's re-type) never types there too.
    # Under it, the viewer may be up after all. The first line goes out now
    # (a caller with a deadline of its own sees the wake is under way), and
    # the lock's wait counts against --wait's own.
    if ! viewer_in "$ppid"; then
        say "waking $only (${x_title:-$sid}): no viewer up; waiting for the lock to type its resume"
        lock_wait "$WAKE_LOCK" || { say "$only: busy (another agent-refresh or agent-sleep is running); try again"; return 1; }
        wake_load
    fi
    # Mack's own wake (⌥W , or the phone): the line's `_catchup` then sends the
    # catch-up, if @wake_catchup is on.
    # Any other wake clears a mark an earlier one left.
    if [ -f "$rec" ]; then
        if [ "$catch_up" = 1 ]; then xset "$rec" catchup 1; elif [ -n "$x_catchup" ]; then xset "$rec" catchup ""; fi
    fi
    if viewer_in "$ppid"; then
        woke_stamp
        [ -f "$rec" ] && xset "$rec" woke_seen "$(date +%s)"
        # Gone in between (it exited by itself): woken all the same.
        if ! kill -USR1 -- "-$VPID" 2>/dev/null && ! kill -USR1 "$VPID" 2>/dev/null && kill -0 "$VPID" 2>/dev/null; then
            say "$only: its viewer could not be signalled"; return 1
        fi
        say "waking $only (${x_title:-$sid})"
    else
        agent_now "$w" "$pane" "$ppid" "$x_kind"; rc=$?
        if [ "$rc" = 0 ] && [ "$s_pid" != "$x_pid" ] && x_ours; then
            woke_stamp; unmark; [ -f "$rec" ] && sleep_drop "$rec"
            say "$only is awake"
            return 0
        fi
        # No viewer (killed, never shown): the resume itself, at its prompt
        # (a subagent's with its exit tail).
        if [ -n "$x_cmd" ] && [ -n "$x_cwd" ] && [ "$rc" = 1 ] && at_prompt "$pane" "$ppid" "$w"; then
            j_pane=$pane j_pane_pid=$ppid j_line=$(wake_line "$rec" "$x_cwd" "$x_cmd" "$x_tail" "$([ -n "$x_draft_done" ] || printf '%s' "$x_draft_file")" "$x_kind")
            woke_stamp
            xset "$rec" woke_seen "$(date +%s)"
            type_line any || { say "$only: its resume could not be typed"; return 1; }
            say "waking $only ($x_title): no viewer in its pane, its resume typed"
        else
            say "$only: no viewer in its pane, and nothing to type its resume into"
            return 1
        fi
    fi
    unlock   # (the wait needs no lock)
    [ "$wait_back" = 1 ] || return 0
    # BACK_TICKS (0.25 s each) from the start of this wake, the lock's wait
    # included. Claude Code by its sessions file (0.5 s); the others by
    # closed-tabs.sh's lookup, a fork of its own (1 s).
    while :; do
        agent_now "$w" "$pane" "$ppid" "$x_kind"; rc=$?
        if [ "$rc" = 0 ] && [ "$s_pid" != "$x_pid" ] && x_ours; then
            woke_stamp; unmark; [ -f "$rec" ] && sleep_drop "$rec"
            say "$only is awake: pid $s_pid"
            return 0
        fi
        left=$(( BACK_TICKS / 4 - (SECONDS - t0) ))
        [ "$left" -gt 0 ] || break
        case "$x_kind" in claude|abby) sleep 0.5 ;; *) sleep 1 ;; esac
    done
    say "$only: not back after $((BACK_TICKS / 4))s"
    return 1
}
# After a tmux-resurrect restore: every marked tab whose record is known (by
# session id: window ids changed) gets its line again, at its shell's prompt,
# off screen. Up to 20 s for shells still starting; the rest is the sweep's.
sleep_restore() {
    local marks todo left m w pane ppid mk sid rec n=0 i=0
    lock_wait 60 || { say "restore: another agent-refresh is running"; return 1; }
    marks=$(tmux list-windows -a -F "#{window_id}${US}#{pane_id}${US}#{pane_pid}${US}#{@agent_asleep}" 2>/dev/null) \
        || { say "restore: tmux did not answer"; return 1; }
    todo=$(printf '%s\n' "$marks" | awk -F"$US" '$4 != "" && !seen[$1]++')
    while [ -n "$todo" ]; do
        left=""
        while IFS= read -r m; do
            [ -n "$m" ] || continue
            IFS="$US" read -r w pane ppid mk <<<"$m"
            sid=${mk##* }
            sid_ok "$sid" || continue
            rec="$SLEEP_DIR/$sid.json"
            x_load "$rec" || { say "restore: $w has no readable sleep record ($sid)"; continue; }
            [ -z "$x_failed" ] || continue
            if [ "$x_window $x_pane $x_pane_pid $x_server" != "$w $pane $ppid $SERVER_START" ]; then
                xset "$rec" window "$w" pane "$pane" pane_pid "$ppid" server "$SERVER_START"
                x_window=$w x_pane=$pane x_pane_pid=$ppid
            fi
            j_window=$w j_pane=$pane j_pane_pid=$ppid j_line=$x_line j_sid=$sid
            agent_now "$w" "$pane" "$ppid" "${x_kind:-claude}"; [ $? = 1 ] || continue   # an agent there (or cannot tell): the sweep's
            # Only the marker outlives a tmux restart (resurrect's
            # PERSIST_WIN_OPTS): the rest of the idle agent's options come
            # from the record, before anything is typed.
            put_opts
            viewer_in "$ppid" "$rec" && continue
            if at_prompt "$pane" "$ppid" "$w" && type_line; then
                # A fresh start: the sweep's one re-type is still to come.
                xset "$rec" typed 1 woke_seen "" told "" phase asleep
                rm -f "$rec.woke"
                n=$((n + 1))
                say "restore: $w ($x_title) asleep again"
            else
                left="$left$m"$'\n'
            fi
        done <<<"$todo"
        todo=$left
        [ -n "$todo" ] || break
        i=$((i + 1))
        [ "$i" -lt 40 ] || break
        sleep 0.5
    done
    [ -n "$todo" ] && say "restore: not at a prompt or on screen, left to the sweep: $(printf '%s' "$todo" | cut -d"$US" -f1 | tr '\n' ' ')"
    say "restore: $n asleep again"
    return 0
}
# One row per sleeping tab: window, letter, session, asleep since, MB, title.
sleep_list() {
    local marks w key mk sid at mb
    marks=$(tmux list-windows -a -F "#{window_id}${US}#{@agent_key}${US}#{@agent_asleep}" 2>/dev/null) || return 1
    while IFS="$US" read -r w key mk; do
        [ -n "$mk" ] || continue
        sid=${mk##* } at=${mk%% *}
        x_load "$SLEEP_DIR/$sid.json"
        case "$at" in ''|*[!0-9]*) at="?" ;; *) at=$(date -r "$at" '+%Y-%m-%d %H:%M') ;; esac
        case "$x_rss_kb" in ''|*[!0-9]*) mb="?" ;; *) mb=$((x_rss_kb / 1024)) ;; esac
        printf '%s\t%s\t%s\t%s\t%s MB\t%s\n' "$w" "${key:--}" "$sid" "$at" "$mb" "$x_title"
    done < <(printf '%s\n' "$marks" | awk -F"$US" '!seen[$1]++')
    return 0
}
# `_draft_back <record>`: a woken Claude Code's (or codex's: codex_put_draft,
# its composer read by the codex reader) draft back into its composer, ONCE. Started (detached, at the top) by the sleep's own line right before the
# resume, however the wake came (Space Space, `wake`, the no-viewer line).
# Takes no lock (a tick may hold it for minutes). The draft file is claimed
# first by renaming it (.taking): of two starts only one has it, and a draft
# handed over or put back is never tried again. Then, up to 90 s: the same
# pane, the conversation back in a new process, idle, no turn begun, bracketed
# paste on and the composer read EMPTY (has_unsent: 1). On screen is fine: he
# just woke it. One tmux command list checks the pane and paste mode again and
# pastes (-p), never Enter; it must show. Anything else: the file is handed
# over (drafts/handed-…) and Mack is told once where. Always 0.
draft_back() {   # <record>
    local rec=$1 f take why="" i=0 out w pp st flag turn typed=0 d buf="agent-sleep-draft-$$" t0
    t0=$(date +%s)   # the wake: this starts right before the resume
    MODE=sleep LOGFILE=$SLEEP_LOG
    case "$rec" in "$SLEEP_DIR"/*.json) ;; *) return 0 ;; esac
    x_load "$rec" || return 0
    case "$x_kind" in claude|abby|codex) ;; *) return 0 ;; esac
    f=$x_draft_file
    [ -n "$x_draft" ] && [ -n "$f" ] || return 0
    case "$f" in "$DRAFTS"/sleep-*.txt) ;; *) return 0 ;; esac
    case "$x_draft_done" in back|handed) return 0 ;; esac
    take="$f.taking"
    # Touched first: the claim's mtime is its own (draft_strays' TAKING_MAX).
    if ! { touch -c "$f" 2>/dev/null && [ -f "$f" ] && mv "$f" "$take" 2>/dev/null; }; then
        say "$x_window ($x_title): its draft is not this wake's to put back (claimed or handed over already)"
        return 0
    fi
    j_draft=$x_draft
    while :; do
        out=$(tmux display-message -p -t "$x_pane" "#{window_id}${US}#{pane_pid}${US}#{@agent_state}${US}#{bracket_paste_flag}${US}#{@agent_turn_start}" 2>/dev/null)
        IFS="$US" read -r w pp st flag turn <<<"$out"
        # (@agent_turn_start: the epoch of the last turn's start; it outlives
        # the turn, and a marked tab's SessionEnd leaves it be.)
        turn=${turn%% *}
        case "$turn" in ''|*[!0-9]*) turn=0 ;; esac
        if [ -z "$out" ]; then why="tmux did not answer"
        elif [ "$w $pp" != "$x_window $x_pane_pid" ]; then why="its tab changed"; break
        elif [ -n "$st" ] && [ "$st" != idle ]; then why="it was in use first (state $st)"; break
        elif [ "$turn" -ge "$t0" ]; then why="it was in use first"; break
        elif ! { agent_now "$x_window" "$x_pane" "$x_pane_pid" "$x_kind" && [ "$s_pid" != "$x_pid" ] && x_ours; }; then
            why="it did not come back"
        elif [ -z "$st" ]; then why="it did not come back idle"
        elif [ "$flag" != 1 ]; then
            if [ "$x_kind" = codex ]; then why="codex had no bracketed paste on"; else why="Claude Code had no bracketed paste on"; fi
        elif [ "$x_kind" = codex ]; then
            # Its composer as the codex reader reads it: empty, or text read
            # twice running (typed in first); unreadable (not drawn yet) waits.
            box_read "$x_pane" codex >/dev/null
            case $? in
                0) why=""; break ;;
                3) typed=$((typed + 1))
                   [ "$typed" -lt 2 ] || { why="something was typed in it first"; break; }
                   why="its composer did not read empty" ;;
                *) typed=0; why="its composer could not be read" ;;
            esac
        elif has_unsent "$x_pane"; then
            # Text in a composer read whole, twice running: typed in first (a
            # box not drawn yet reads as nothing, and is waited for).
            if [ -n "$(box_now "$x_pane" | composer_lines 1000000 2>/dev/null)" ]; then
                typed=$((typed + 1))
                [ "$typed" -lt 2 ] || { why="something was typed in it first"; break; }
            else typed=0
            fi
            why="its composer did not read empty"
        else why=""; break
        fi
        i=$((i + 1))
        # (And 90 s of wall time: hung reads never stretch a claim.)
        [ "$i" -lt "$DRAFT_BACK_TICKS" ] && [ $(( $(date +%s) - t0 )) -lt 90 ] || break
        sleep 0.5
    done
    [ -z "$why" ] || { draft_handed "$rec" "$take" "$why"; return 0; }
    # Still ours (a sweep hands over only a claim past TAKING_MAX).
    [ -f "$take" ] || { say "$x_window ($x_title): its draft was handed over meanwhile; not pasted"; return 0; }
    if [ "$x_kind" = codex ]; then
        # The file is the draft, byte for byte (codex_put_draft).
        if ! codex_put_draft "$x_pane" "$x_pane_pid" "$s_pid" "$take"; then
            draft_handed "$rec" "$take" "$WHY"
            return 0
        fi
        rm -f "$take"
        [ -f "$rec" ] && xset "$rec" draft_done back
        say "$x_window ($x_title): its draft put back after its wake"
        return 0
    fi
    d=$x_draft
    # An argument ending in ; would end the tmux command (restore_opts).
    case "$d" in *';') d="${d%;}\\;" ;; esac
    tmux set-buffer -b "$buf" -- "$d" ';' \
        if-shell -F -t "$x_pane" "#{&&:#{==:#{pane_pid},$x_pane_pid},#{bracket_paste_flag}}" \
        "paste-buffer -p -d -b $buf -t $x_pane" >/dev/null 2>&1
    # Pasting deletes the buffer.
    if tmux show-buffer -b "$buf" >/dev/null 2>&1; then
        tmux delete-buffer -b "$buf" >/dev/null 2>&1
        draft_handed "$rec" "$take" "its tab changed, or bracketed paste went off"
        return 0
    fi
    for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
        sleep 0.25
        draft_shows "$x_pane" chip || continue
        has_unsent "$x_pane" || continue
        rm -f "$take"
        [ -f "$rec" ] && xset "$rec" draft_done back
        say "$x_window ($x_title): its draft put back after its wake"
        return 0
    done
    draft_handed "$rec" "$take" "it did not show in the composer"
    return 0
}
# draft_back's claim given up: handed over (handed-…, touched) and told once.
# Gone meanwhile: a sweep handed it over already, and told.
draft_handed() {   # <record> <claimed file> <why>
    draft_take "$2" || { say "$x_window ($x_title): its draft was handed over meanwhile"; return 0; }
    [ -f "$1" ] && xset "$1" draft_file "$TAKEN" draft_done handed
    draft_told "$TAKEN" "$3" "$x_title"
}
sleep_main() {
    local rc
    MODE=sleep LOGFILE=$SLEEP_LOG
    case "$verb" in
        list) sleep_list ;;
        # By hand, the row says "waking…" / "sleeping…" before anything else
        # (the lock alone can take seconds). A wake that went through leaves
        # its mark: the sidebar drops it once @agent_asleep is gone (the
        # agent's SessionStart), and it expires by itself if it never is.
        wake)
            busy_mark waking "$only"
            sleep_wake; rc=$?
            [ "$rc" = 0 ] || busy_clear "$only"
            return "$rc" ;;
        restore) sleep_restore ;;
        sleep)
            [ "$dry" = 1 ] || busy_mark sleeping "$only"
            sleep_hand; rc=$?
            [ "$dry" = 1 ] || busy_clear "$only"
            return "$rc" ;;
        sweep)
            if [ "$dry" = 1 ]; then sleep_sweep_dry; return 0; fi
            lock || { say "sweep: skip: another agent-refresh is running"; return 0; }
            pending_toasts
            sleep_sweep ;;
    esac
}
case "$verb" in
    sleep|wake|sweep|restore|list) sleep_main; exit $? ;;
    _draft_back) draft_back "$only"; exit 0 ;;
    _catchup) sleep_catchup "$only"; exit 0 ;;
    _codex_draft)
        # 0 done; 3 not (WHY on stdout: the draft stays in the composer, or
        # in <file> for put); 2 bad arguments. send: codex_send's codes and
        # lines, WHY (and the file its draft is in) the last one.
        case "$cdx_op:$cdx_pane:$cdx_pid" in
            read:%[0-9]*:[0-9]*|put:%[0-9]*:[0-9]*|send:%[0-9]*:[0-9]*) ;;
            *) echo "agent-refresh.sh: _codex_draft read|put|send <pane> <codex pid> <file>" >&2; exit 2 ;;
        esac
        case "$cdx_pane$cdx_pid" in *[!%0-9]*) echo "agent-refresh.sh: _codex_draft: bad pane or pid" >&2; exit 2 ;; esac
        [ -n "$cdx_file" ] || exit 2
        cdx_ppid=$(tmux display-message -p -t "$cdx_pane" '#{pane_pid}' 2>/dev/null)
        case "$cdx_ppid" in ''|*[!0-9]*) echo "its pane is gone"; exit 3 ;; esac
        if [ "$cdx_op" = send ]; then
            # Its own lock: never while a sleep, a refresh or codex-limit's
            # restart is at a tab (the lock's other holders), nor on a tab one
            # of them left half done.
            lock_wait "${AGENT_REFRESH_SEND_LOCK_WAIT:-5}" || { echo "agent-refresh is at work on a tab (its lock is held)"; exit 3; }
            exec 9>&1   # (the trap may run inside a call whose stdout goes elsewhere)
            trap 'send_over; unlock' EXIT
            cdx_win=$(tmux display-message -p -t "$cdx_pane" '#{window_id}' 2>/dev/null)
            if [ -e "$(journal_of "${cdx_win:-@none}")" ]; then echo "agent-refresh is restarting it"; exit 3; fi
            [ -z "$(tmux show-options -wqv -t "$cdx_pane" @agent_asleep 2>/dev/null)" ] || { echo "it is asleep"; exit 3; }
            codex_send "$cdx_pane" "$cdx_ppid" "$cdx_pid" "$cdx_file"; rc=$?
            case "$rc" in
                0) say "send: $cdx_pane: a message sent through its composer, its draft put back" ;;
                4) printf '%s; its draft is in %s\n' "$WHY" "$SEND_KEPT" ;;
                *) printf '%s%s\n' "$WHY" "${SEND_KEPT:+; its draft is in $SEND_KEPT}"
                   say "send: $cdx_pane: not sent ($rc): $WHY" ;;
            esac
            exit "$rc"
        fi
        if [ "$cdx_op" = read ]; then
            codex_read_draft "$cdx_pane" "$cdx_ppid" "$cdx_pid" "$cdx_file" || { printf '%s\n' "$WHY"; exit 3; }
        else
            [ -s "$cdx_file" ] || { echo "no draft in $cdx_file"; exit 3; }
            codex_put_draft "$cdx_pane" "$cdx_ppid" "$cdx_pid" "$cdx_file" || { printf '%s\n' "$WHY"; exit 3; }
        fi
        exit 0 ;;
esac
# Drafts kept DRAFT_DAYS (a sleep's handed-… one from when Mack was told). A
# sleep's still waiting (sleep-…, never pruned) is handed over by the sweep
# once nothing holds it (draft_strays).
prune_drafts() {
    find "$DRAFTS" -name '*.txt' ! -name 'sleep-*' -mtime +"$DRAFT_DAYS" -delete 2>/dev/null
    return 0
}
if [ "$dry" = 0 ]; then
    lock || stop "another agent-refresh is running"
    prune_drafts
    send_strays
    unsize   # a window a dead tick left resized
    [ "$verb" = check ] && { pending_toasts; recover; }
fi
installed || stop "$WHY"
codex_installed
paused=$(helper tick 2>/dev/null) || paused="its own checks failed"
[ -n "$paused" ] && [ "$dry" = 0 ] && stop "$paused"
# (After `recover`: a tab a restart already took down always comes back.)
low=""
if [ "$verb" = check ]; then
    low=$(low_battery)
    [ -n "$low" ] && low="on battery at $low% (under $MIN_BATTERY%)"
    [ -n "$low" ] && [ "$dry" = 0 ] && stop "$low"
fi

# The agents, longest idle first (a window with no idle stamp sorts last).
agents=$(all_rows | awk -F"$US" -v OFS="$US" -v only="$only" '
    only != "" ? $1 == only : ($11 != "" && $3 == 0) {
        if (seen[$1]++) next
        t = ($13 ~ / idle$/) ? $13 + 0 : 9999999999
        print t, $0 }' | sort -t"$US" -k1,1n -s)
agents=$(printf '%s\n' "$agents" | sed "s/^[0-9]*$US//")

if [ "$dry" = 1 ]; then
    down=$(mcp_down)
    for why in "$paused" "$low" "${down:+MCP down: $down}"; do
        [ -n "$why" ] && echo "nothing would restart now: $why"
    done
    echo "installed: $INSTALLED"
    n=0
    while IFS= read -r row; do
        [ -n "$row" ] || continue
        parse_row "$row"
        judge; rc=$?
        to=$INSTALLED
        [ "$r_kind" = codex ] && to="codex ${CODEX_INSTALLED:-?}"
        printf '%s  %s → %s  idle %s\n' "$(describe)" "${s_ver:-?}" "$to" "$(fmt_idle "$r_idle")"
        if [ "$rc" = 0 ]; then
            n=$((n + 1))
            if [ "$verb" = check ] && [ "$n" -gt "$MAX_PER_TICK" ]; then printf '    would restart on a later tick (max %s each):\n' "$MAX_PER_TICK"
            else printf '    WOULD RESTART:\n'; fi
            printf '    %s\n' "$(resume_line "$s_cwd" "$c_cmd")"
            [ -n "$c_draft" ] && printf '    and the unsent draft in its composer is carried over (idle over %sh)\n' $((DRAFT_IDLE / 3600))
        else
            printf '    skip: %s\n' "$WHY"
        fi
    done <<<"$agents"
    exit 0
fi

[ "$verb" = once ] && [ -z "$agents" ] && stop "no window $only"

# A save taken in the gap has the tab as a shell: save again now that it is an
# agent (resurrect's fingerprint holds the foreground command). Waited for: it
# debounces 5 s, and launchd ends a job's leftovers.
save_soon() { [ -f "$SAVE_SOON_SH" ] && bounded 60 bash "$SAVE_SOON_SH" >/dev/null 2>&1; return 0; }

done_n=0 tried=0 skipped="" mcp_checked=0
while IFS= read -r row <&3; do
    [ -n "$row" ] || continue
    [ "$tried" -lt "$MAX_PER_TICK" ] && [ "$SECONDS" -lt "$TICK_START_MAX" ] || break
    parse_row "$row"
    # (A restart above may have taken minutes: judge what is there now.)
    [ "$tried" -gt 0 ] && parse_row "$(row_of "${row%%"$US"*}")"
    if ! judge; then
        skipped="$skipped; $r_win ${r_key:--}: $WHY"
        [ "$verb" = once ] && { say "refused $r_win: $WHY"; exit 3; }
        continue
    fi
    if [ "$mcp_checked" = 0 ]; then
        down=$(mcp_down); mcp_checked=1
        [ -z "$down" ] || stop "MCP down: $down"
    fi
    if [ "$r_kind" = codex ]; then codex_restart; else restart; fi; rc=$?
    case "$rc" in
        0) done_n=$((done_n + 1)); tried=$((tried + 1)); save_soon ;;
        3) skipped="$skipped; ${row%%"$US"*}: $WHY" ;;
        *) tried=$((tried + 1)) ;;
    esac
    if [ "$verb" = once ]; then
        [ "$rc" = 3 ] && { say "refused ${row%%"$US"*}: $WHY"; exit 3; }
        [ "$rc" = 0 ] && exit 0
        exit 1
    fi
done 3<<<"$agents"
say "tick: $done_n restarted${skipped:+$skipped}"
[ "$verb" = check ] && sleep_sweep
exit 0
