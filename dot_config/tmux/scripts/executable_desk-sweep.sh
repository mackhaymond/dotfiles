#!/usr/bin/env bash
# desk-sweep.sh — idle DESK tabs close themselves (Mack, 2026-12-05: desk tabs
# are "ultra-short-lived unless pinned"; "yes idle desk tabs close
# themselves"). A desk tab idle for @desk_idle_close seconds (default 7200,
# 2 h) is closed into the ⌘Z backlog through closed-tabs.sh's plain `close`
# (a described entry with its conversation), so ⌘Z brings it back.
#
#   desk-sweep.sh run [--dry-run]   one sweep: record the desk (seen.json),
#                                   close what is due (at most 3), one log line
#                                   per close, ONE quiet toast ("closed 2 idle
#                                   desk tabs · ⌘Z"), write sweep-next.
#                                   --dry-run writes, closes and says nothing:
#                                   it prints the would-close lines.
#   desk-sweep.sh --dry-run         the same as `run --dry-run`
#   desk-sweep.sh list              every desk tab, one line each, read-only:
#                                   <window>\t<would-close|kept>\t<idle>\t<why>\t<title>
#   desk-sweep.sh arm [SECONDS] [--born WINDOW]
#                                   look again within SECONDS (default 600):
#                                   sweep-next = the earlier of its value and
#                                   now + SECONDS. --born: WINDOW was just
#                                   opened by Mack (desk-new.sh, after every
#                                   birth): a marker born/<WINDOW> (its pane
#                                   pid) that the next sweep reads as touched
#                                   and removes
#   desk-sweep.sh next              print sweep-next (empty: none)
#
# WHAT A DESK TAB IS — the sidebar's `Agent::is_desk` (agent-ui view.rs),
# derived the same way: a window of session `main` with an @agent_state, not
# a space's home (@space_home), not pinned (@agent_pinned), not KEPT
# (@agent_kept, kept.sh: kept tabs are protected as pins are), not a child
# (agent-status family.parent), whose pane's current path is ~/desk or under
# it (text compare, a trailing / aside; ~/desktop is not under ~/desk).
# Anything else is not listed and never touched.
#
# THE SWEEP'S OWN RECORD, seen.json: every desk tab of the last sweep, keyed
# by window id + pane pid, with `first` (the sweep that first saw it as a
# desk tab), `viewed` (the latest sweep at which some attached client had
# it on screen) and `touched` (below; once set, kept), plus `last_sweep`
# (that sweep's time). A window not in the previous record, or with another pane
# pid, is NEW: reopened by ⌘Z, woken from a snooze, unstashed, restored,
# cd'd into ~/desk. Windows that are no longer desk tabs leave the record.
# NO seen.json (the first sweep after this is turned on, or one that could
# not be read): that sweep only records, and closes nothing.
#
# IDLE SINCE = the latest of @agent_since, @agent_seen_at, @thread_at,
# @agent_turn_start, @agent_turn_end (each its first word, numbers only),
# `first` and `viewed`. So nothing that just came back closes sooner than the
# limit after the sweep first saw it, a quiet (agent-origin) finish counts
# from its turn end, and a tab on screen at a sweep counts from then.
# TOUCHED: Mack looked at or prompted it. A window is touched when the
# record says so (`touched`, kept once set), when it was `viewed`, when an
# @agent_seen_at, @thread_at or @agent_turn_start is later than `first`,
# when it is NEW and such a stamp is later than the PREVIOUS sweep
# (`last_sweep` in seen.json: a quick tab he opened, asked, read and left
# before any sweep saw it), when it is NEW with no previous sweep time and
# its @thread_at or @agent_turn_start is under 2 h old, or when desk-new.sh
# marked it born (arm --born).
# UNTOUCHED ("not looked at since it came back": a restore, a wake nobody
# has looked at): it closes only @desk_unseen_close seconds (default 86400,
# 24 h; not a number: never) after `first`. Not forever: a reply nobody has
# read is swept after 24 h.
#
# KEPT (never closed), in this order; `list` shows the reason:
#   no record / agent-status unavailable   (any error: a keep, never a guess)
#   first sweep: recording only            (no seen.json yet)
#   pins unreadable      agent-ui's pins.json is there but unreadable: ALL kept
#   pinned / kept        its agent_session_id, or an id its pane's process
#                        was started to resume (`--resume X`, `-r X`,
#                        `--resume=X`, as agent-ui pins.rs reads argv), is
#                        in pins.json's `pins` / `kept` (a KEPT tab's, not
#                        put back yet; a missing file is none)
#   not resumable        no agent_session_id: ⌘Z could not bring it back
#   split tab · copy mode
#   on screen            some attached client has it on screen
#   clients unreadable   list-clients failed: ALL kept this sweep
#   back from a snooze   @snooze_back
#   failed / needs you / working: … / rate-limited / paused / reply not seen
#                        yet      agent-status's `show` (only `idle` closes)
#   dialog on screen     agent-status's `dialog`
#   has subagents · subagents busy    family.children / kids.total, family_busy
#   <safe_to_close why>  agent-status's `safe_to_close` false (and --deep,
#                        right before the close: Claude holding caffeinate)
#   not looked at since it came back, closes in …    (the 24 h rule)
#   idle 1h12m of 2h     not idle long enough yet
#   text in the prompt box · no prompt box    the draft guard: the screen's
#                        Claude box (a `❯` line framed by `─` rules, dim text
#                        = the placeholder = empty), as tmux-mcp reads it.
#                        Codex, OpenCode, Grok, Copilot, agy (@agent_kind):
#                        their composer through agent-refresh.sh's `box`
#                        verb (harness_box); one it cannot read is kept, as
#                        is any other kind (no box we know).
#
# SAFETY. Nothing at all while @desk_idle_close is 0 / not a number (off),
# tmux is unreachable, or a restart's restore is pending
# (@space_restore_pending an epoch under 15 min old, or anything but `done`).
# Right before each close: the row, pins.json, agent-status (+ --deep), the
# prompt box and, LAST, the attached clients are read again; any change
# keeps it. At most 3 closes per sweep (the rest a minute later). A lock dir
# holding the sweeper's pid (stale only when that pid is dead; by age, over
# 15 min, only when the pid file is missing or unreadable). Every tmux call
# (and agent-status, which talks to tmux) has a 20 s timeout: a wedged
# server ends the sweep as "tmux unreachable", everything kept. Only
# session `main`.
# LIMITS: a look shorter than the gap between sweeps (up to 10 min) is not
# seen unless it stamped @agent_seen_at; about a second passes between the
# last check and the kill; a tab parked and unparked within one sweep gap
# keeps its old clock (it needs a stamp from stash.sh, a later change).
#
# THE TIMER rides snooze's: the LaunchAgent com.mackhaymond.tmux-snooze runs
# `snooze.sh wake-due` every 60 s; its builtins-only fast path, only once
# the desk is ARMED (the state dir tmux-desk exists: `arm` makes it,
# desk-new.sh runs that at every birth; no dir = never due), reads
# sweep-next here and, when it is due, malformed or missing, starts `desk-sweep.sh run`
# inside that tick, under a cap (launchd kills what a job leaves behind). Every sweep writes sweep-next: while any desk tab exists, at most
# 10 min away (sooner when a kept tab is due sooner; a minute when closes
# were capped); with none, or the sweep off, an hour.
#
# State: ${XDG_STATE_HOME:-~/.local/state}/tmux-desk/ — sweep-next, seen.json
# (0600), sweep.log (one line per close: time, closed, window, idle seconds,
# title; failures; skips), sweep.lock/.
#
# Environment (tests): DESK_SWEEP_NOW (a fixed "now"), DESK_TMUX_TIMEOUT
# (seconds, default 20), DESK_DIR (in place of
# ~/desk), DESK_SPACE (in place of main), CLOSED_TABS_SH, NOTIFY_SH (default:
# the server's @notify_sh), AGENT_STATUS_BIN (default
# ~/.local/bin/agent-status; it talks to $TMUX's server), AGENT_UI_PINS (as
# agent-ui reads it), XDG_STATE_HOME.
#
# Bash 3.2 (launchd runs /bin/bash): no associative arrays, no mapfile, no
# printf %(…)T. jq reads and writes the JSON; perl reads the prompt box.
set -uo pipefail

# A UTF-8 locale (settle.sh's reason: a non-UTF-8 tmux client prints the US
# separator as `_`, and every split below would fail). launchd gives none.
case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *)
        [ -n "${LC_ALL:-}" ] && export LC_COLLATE="$LC_ALL" LC_NUMERIC="$LC_ALL"
        unset LC_ALL; export LC_CTYPE=en_US.UTF-8 ;;
esac

US=$'\x1f'
TAB=$'\t'
DEFAULT_LIMIT=7200
DEFAULT_UNSEEN=86400
MAX_CLOSES=3
RECHECK=600          # while any desk tab exists: look again within 10 min
HEARTBEAT=3600       # no desk tab (or off): look again in an hour
CAPPED=60            # closes capped: the rest in a minute
LOCK_STALE=900

DESK_SPACE="${DESK_SPACE:-main}"
DESK_DIR="${DESK_DIR:-$HOME/desk}"
STATE_HOME="${XDG_STATE_HOME:-$HOME/.local/state}"
STATE_DIR="$STATE_HOME/tmux-desk"
NEXT_FILE="$STATE_DIR/sweep-next"
SEEN_FILE="$STATE_DIR/seen.json"
LOG_FILE="$STATE_DIR/sweep.log"
LOCK="$STATE_DIR/sweep.lock"
AGENT_STATUS="${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}"
PINS_FILE="${AGENT_UI_PINS:-$STATE_HOME/agent-ui/pins.json}"

TMUX_TIMEOUT="${DESK_TMUX_TIMEOUT:-20}"
# with_timeout SECONDS CMD…: CMD, killed by SIGALRM (status 142) after
# SECONDS: perl's alarm survives its exec (macOS has no coreutils timeout).
with_timeout() { perl -e 'alarm shift @ARGV; exec { $ARGV[0] } @ARGV; exit 127' "$@"; }
# Every tmux call: a wedged server ends the call, never the sweep's wait.
t() { with_timeout "$TMUX_TIMEOUT" tmux "$@"; }

HERE="${BASH_SOURCE[0]%/*}"
[ "$HERE" = "${BASH_SOURCE[0]}" ] && HERE=.
# sibling NAME: NAME.sh beside this script (the chezmoi source spells it
# executable_NAME.sh), else the installed one.
sibling() {
    local f
    for f in "$HERE/$1.sh" "$HERE/executable_$1.sh" "$HOME/.config/tmux/scripts/$1.sh"; do
        [ -f "$f" ] && { printf '%s\n' "$f"; return; }
    done
    printf '%s\n' "$HOME/.config/tmux/scripts/$1.sh"
}
CLOSED_TABS_SH="${CLOSED_TABS_SH:-$(sibling closed-tabs)}"

if [ -n "${DESK_SWEEP_NOW:-}" ]; then NOW="$DESK_SWEEP_NOW"; else NOW=$(date +%s); fi

is_num() { case "$1" in '' | *[!0-9]*) return 1 ;; esac; return 0; }
# num WORDS: the first word as a number, or empty.
num() { local w="${1%% *}"; is_num "$w" && printf '%s' "$((10#$w))"; }

# dur SECONDS: 2h / 2h05m / 45m / 30s.
dur() {
    local s="$1"
    is_num "$s" || { printf '?'; return; }
    if [ "$s" -ge 3600 ] && [ $((s % 3600 / 60)) = 0 ]; then printf '%dh' $((s / 3600))
    elif [ "$s" -ge 3600 ]; then printf '%dh%02dm' $((s / 3600)) $((s % 3600 / 60))
    elif [ "$s" -ge 60 ]; then printf '%dm' $((s / 60))
    else printf '%ds' "$s"
    fi
}

one_line() { local s="${1//$TAB/ }"; s="${s//$'\n'/ }"; printf '%s' "${s//$'\r'/ }"; }

log() {
    mkdir -p "$STATE_DIR" 2>/dev/null
    printf '%s\t%s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >>"$LOG_FILE" 2>/dev/null
}

write_next() {   # <epoch>
    mkdir -p "$STATE_DIR" 2>/dev/null || return 0
    printf '%s\n' "$1" >"$NEXT_FILE.tmp.$$" 2>/dev/null && mv -f "$NEXT_FILE.tmp.$$" "$NEXT_FILE"
}

read_next() {
    local v=""
    [ -f "$NEXT_FILE" ] && read -r v <"$NEXT_FILE" 2>/dev/null
    is_num "$v" && printf '%s\n' "$v"
    return 0
}

# The lock: a dir holding the sweeper's pid. Stale only when that pid is
# dead; its age (over LOCK_STALE) counts only when the pid file is missing
# or unreadable (a sweeper that died between the mkdir and the write).
lock_take() {
    mkdir -p "$STATE_DIR" 2>/dev/null
    if mkdir "$LOCK" 2>/dev/null; then printf '%s\n' "$$" >"$LOCK/pid"; return 0; fi
    local pid="" m stale=0
    [ -f "$LOCK/pid" ] && read -r pid <"$LOCK/pid" 2>/dev/null
    if is_num "$pid"; then
        kill -0 "$pid" 2>/dev/null || stale=1
    else
        m=$(stat -f %m "$LOCK" 2>/dev/null || stat -c %Y "$LOCK" 2>/dev/null)
        is_num "$m" && [ $(($(date +%s) - m)) -gt "$LOCK_STALE" ] && stale=1
    fi
    [ "$stale" = 1 ] || return 1
    mv "$LOCK" "$LOCK.stale.$$" 2>/dev/null && rm -rf "$LOCK.stale.$$"
    mkdir "$LOCK" 2>/dev/null || return 1
    printf '%s\n' "$$" >"$LOCK/pid"
}
lock_drop() {
    local pid=""
    [ -f "$LOCK/pid" ] && read -r pid <"$LOCK/pid" 2>/dev/null
    [ "$pid" = "$$" ] && rm -rf "$LOCK"
    return 0
}

# in_desk PATH: PATH is DESK_DIR or a folder under it (textual).
in_desk() {
    local p="$1" root="${DESK_DIR%/}"
    while [ "${p%/}" != "$p" ]; do p="${p%/}"; done
    [ -n "$root" ] || return 1
    [ "$p" = "$root" ] && return 0
    case "$p" in "$root"/*) return 0 ;; esac
    return 1
}

# read_limits: LIMIT (@desk_idle_close, default 7200; 0 / not a number: off,
# status 1, OFF_WHY) and UNSEEN (@desk_unseen_close, default 86400; not a
# positive number: empty = never).
read_limits() {
    local v u
    v=$(t show -gqv @desk_idle_close 2>/dev/null)
    u=$(t show -gqv @desk_unseen_close 2>/dev/null)
    [ -n "$u" ] || u=$DEFAULT_UNSEEN
    UNSEEN=""
    is_num "$u" && [ "$((10#$u))" -gt 0 ] && UNSEEN=$((10#$u))
    [ -n "$v" ] || v=$DEFAULT_LIMIT
    if ! is_num "$v"; then LIMIT=0; OFF_WHY="@desk_idle_close is not a number"; return 1; fi
    LIMIT=$((10#$v))
    [ "$LIMIT" -gt 0 ] || { OFF_WHY="off (@desk_idle_close 0)"; return 1; }
    return 0
}

# restore_pending: status 0 when a restart's restore is (or may be) running.
restore_pending() {
    local p
    p=$(t show -gqv @space_restore_pending 2>/dev/null)
    case "$p" in
        '' | done) return 1 ;;
        *[!0-9]*) return 0 ;;
    esac
    [ $((NOW - p)) -lt 900 ]
}

WFMT="#{window_id}${US}#{@agent_state}${US}#{@agent_pinned}${US}#{@agent_kept}${US}#{@space_home}${US}#{@snooze_back}${US}#{window_panes}${US}#{pane_id}${US}#{pane_pid}${US}#{pane_in_mode}${US}#{@agent_since}${US}#{@agent_seen_at}${US}#{@thread_at}${US}#{@agent_turn_start}${US}#{@agent_turn_end}${US}#{@agent_kind}${US}#{pane_current_path}${US}#{?#{n:#{@agent_summary}},#{@agent_summary},#{window_name}}"

# windows: main's rows (WFMT). Status 1: tmux unreachable or no main.
windows() { t list-windows -t "=$DESK_SPACE:" -F "$WFMT" 2>/dev/null; }

# read_viewed: VIEWED " @1 @7 " (every attached client's current window),
# VIEW_OK 0 when list-clients failed.
read_viewed() {
    local out
    if out=$(t list-clients -F '#{window_id}' 2>/dev/null); then
        VIEW_OK=1 VIEWED=" $(printf '%s' "$out" | tr '\n' ' ') "
    else
        VIEW_OK=0 VIEWED=" "
    fi
}

# read_pins: PINS " sid sid " and KEPTS (its `kept` array: kept.sh's KEPT
# tabs) from agent-ui's pins.json; PINS_BAD 1 when the file is there but
# cannot be read (or is a newer format). Missing: none.
read_pins() {
    local out
    PINS=" " KEPTS=" " PINS_BAD=0
    [ -e "$PINS_FILE" ] || return 0
    command -v jq >/dev/null 2>&1 || { PINS_BAD=1; return 0; }
    out=$(jq -r 'if type == "object" and ((.version // 1) | type) == "number" and (.version // 1) <= 1
                    and ((.pins // []) | type) == "array" and ((.kept // []) | type) == "array"
                 then ((.pins // [])[] | .sid | strings | "p " + .), ((.kept // [])[] | .sid | strings | "k " + .)
                 else error("unreadable") end' "$PINS_FILE" </dev/null 2>/dev/null) || { PINS_BAD=1; return 0; }
    PINS=" $(printf '%s\n' "$out" | sed -n 's/^p //p' | tr '\n' ' ') "
    KEPTS=" $(printf '%s\n' "$out" | sed -n 's/^k //p' | tr '\n' ' ') "
}

# resume_ids PANE_PID: the session ids the pane's processes (it and every
# descendant) were started to resume, one per line: the value after
# `--resume` / `-r`, or glued `--resume=X` / `-r=X`, never a value that is
# itself a flag (agent-ui pins.rs `resumed_ids`). One `ps` per process.
PS_ROWS=""
resume_ids() {
    [ -n "$PS_ROWS" ] || PS_ROWS=$(ps -Ao pid=,ppid=,args= 2>/dev/null)
    printf '%s\n' "$PS_ROWS" | awk -v root="$1" '
        { pid[NR] = $1; ppid[NR] = $2; line[NR] = $0 }
        END {
            want[root] = 1; grew = 1
            while (grew) { grew = 0
                for (i = 1; i <= NR; i++) if ((ppid[i] in want) && !(pid[i] in want)) { want[pid[i]] = 1; grew = 1 } }
            for (i = 1; i <= NR; i++) {
                if (!(pid[i] in want)) continue
                n = split(line[i], a, /[ \t]+/)
                for (j = 1; j <= n; j++) {
                    if ((a[j] == "--resume" || a[j] == "-r") && j < n && a[j + 1] != "" && substr(a[j + 1], 1, 1) != "-") print a[j + 1]
                    else if (a[j] ~ /^(--resume|-r)=./) { v = a[j]; sub(/^[^=]*=/, "", v); if (substr(v, 1, 1) != "-") print v }
                }
            }
        }'
}

# pinned_tab SID [SET]: status 0 when SID, or an id the pane (W_PPID)
# resumed, is in SET (default PINS; KEPTS for the kept tabs).
pinned_tab() {
    local set="${2:-$PINS}"
    [ "$set" != " " ] || return 1
    case "$set" in *" $1 "*) return 0 ;; esac
    local id
    for id in $(resume_ids "$W_PPID"); do
        case "$set" in *" $id "*) return 0 ;; esac
    done
    return 1
}

# read_record: PREV, the previous sweep's record as
# "win\tpid\tfirst\tviewed\ttouched" lines (viewed `-` for none, touched 1/0),
# PREV_SWEEP its `last_sweep` (empty: none); FIRST_RUN 1 when there is no
# record (or it cannot be read).
read_record() {
    local out
    PREV="" PREV_SWEEP="" FIRST_RUN=0
    if [ ! -f "$SEEN_FILE" ] || ! command -v jq >/dev/null 2>&1; then FIRST_RUN=1; return 0; fi
    out=$(jq -r 'if .version == 1 and (.desk | type) == "array"
                 then (["#", (.last_sweep // "-" | tostring)] | @tsv),
                      (.desk[] | [.win, (.pid | tostring), (.first | tostring),
                                  (if .viewed == null then "-" else (.viewed | tostring) end),
                                  (if .touched == true then "1" else "0" end)] | @tsv)
                 else error("unreadable") end' "$SEEN_FILE" </dev/null 2>/dev/null) || { FIRST_RUN=1; return 0; }
    PREV_SWEEP="${out%%$'\n'*}"
    PREV_SWEEP="${PREV_SWEEP#\#$TAB}"
    is_num "$PREV_SWEEP" || PREV_SWEEP=""
    case "$out" in *$'\n'*) PREV="${out#*$'\n'}" ;; esac
    return 0
}

# write_record LINES: seen.json (0600, temp file + rename) from
# "win\tpid\tfirst\tviewed\ttouched" lines, last_sweep = now.
write_record() {
    mkdir -p "$STATE_DIR" 2>/dev/null || return 0
    command -v jq >/dev/null 2>&1 || return 0
    local tmp="$SEEN_FILE.tmp.$$"
    if ( umask 077; printf '%s' "$1" | jq -R -s --argjson now "$NOW" '{version: 1, last_sweep: $now,
            desk: [split("\n")[] | select(length > 0) | split("\t")
                   | {win: .[0], pid: (.[1] | tonumber), first: (.[2] | tonumber),
                      viewed: (if (.[3] // "-") == "-" or .[3] == "" then null else (.[3] | tonumber) end),
                      touched: ((.[4] // "0") == "1")}]}' >"$tmp" ) 2>/dev/null
    then mv -f "$tmp" "$SEEN_FILE"
    else rm -f "$tmp"
    fi
}

# row_fields ROW: sets W_* from one WFMT row.
row_fields() {
    IFS="$US" read -r W_ID W_STATE W_PINNED W_KEPT W_HOME W_BACK W_PANES W_PANE W_PPID W_MODE W_SINCE W_SEEN W_THREAD W_TSTART W_TEND W_KIND W_PATH W_TITLE <<<"$1"
    W_TITLE=$(one_line "$W_TITLE")
}

# raw_desk: the row (row_fields) passes the tmux half of the desk test.
raw_desk() {
    [ -n "$W_STATE" ] && [ -z "$W_HOME" ] && [ -z "$W_PINNED" ] && [ -z "$W_KEPT" ] && in_desk "$W_PATH"
}

# rec_lookup: R_FIRST / R_VIEWED / R_TOUCHED for the row in W_* from PREV
# (same window AND same pane pid; else NEW: first = now), viewed = now when
# on screen, touched as the header's TOUCHED says.
rec_lookup() {
    local w p f v tc x new=1 seen thread tstart
    R_FIRST="" R_VIEWED="" R_TOUCHED=0
    while IFS="$TAB" read -r w p f v tc; do
        [ "$w" = "$W_ID" ] && [ "$p" = "$W_PPID" ] || continue
        if is_num "$f"; then R_FIRST=$f; new=0; fi
        is_num "$v" && R_VIEWED=$v
        [ "$tc" = 1 ] && R_TOUCHED=1
        break
    done <<EOF
$PREV
EOF
    [ -n "$R_FIRST" ] || R_FIRST=$NOW
    case "$VIEWED" in *" $W_ID "*) R_VIEWED=$NOW ;; esac
    [ -n "$R_VIEWED" ] && R_TOUCHED=1
    seen=$(num "$W_SEEN") thread=$(num "$W_THREAD") tstart=$(num "$W_TSTART")
    for x in "$seen" "$thread" "$tstart"; do
        is_num "$x" && [ "$x" -gt "$R_FIRST" ] && R_TOUCHED=1
    done
    if [ "$new" = 1 ]; then
        if [ -n "$PREV_SWEEP" ]; then
            # NEW: a look or a prompt since the previous sweep was his.
            for x in "$seen" "$thread" "$tstart"; do
                is_num "$x" && [ "$x" -gt "$PREV_SWEEP" ] && R_TOUCHED=1
            done
        else
            # No previous sweep time: a prompt in the last 2 h.
            for x in "$thread" "$tstart"; do
                is_num "$x" && [ $((NOW - x)) -le 7200 ] && R_TOUCHED=1
            done
        fi
    fi
    # Born by desk-new.sh (arm --born): his, if it is that same pane.
    if [ -f "$STATE_DIR/born/$W_ID" ]; then
        x=""
        read -r x <"$STATE_DIR/born/$W_ID" 2>/dev/null
        { [ -z "$x" ] || [ "$x" = "$W_PPID" ]; } && R_TOUCHED=1
    fi
    return 0
}

# The draft guard, tmux-mcp's (src/server.ts undim + claudeBoxAt): on
# `capture-pane -e` lines with SGR-dim text dropped, the bottom-most line
# starting `❯` under a rule (a trimmed line starting with 4+ `─`) and above
# another; its text (the `❯` line's rest and the lines between) trimmed:
# empty / draft. No such box: none.
read -r -d '' DRAFT_PL <<'PL'
use strict; use warnings;
sub undim {
    my ($line) = @_;
    my ($out, $dim, $last) = ("", 0, 0);
    while ($line =~ /\e\[([0-9;:]*)m|\e\][^\a\e]*(?:\a|\e\\)|\e[\[\?][0-9;:?]*[ -\/]*[@-~]|\e[@-_]/g) {
        my ($s, $e, $p) = ($-[0], $+[0], $1);
        $out .= substr($line, $last, $s - $last) unless $dim;
        $last = $e;
        next unless defined $p;
        my @ps = $p eq "" ? ("0") : split(/;/, $p, -1);
        for (my $i = 0; $i < @ps; $i++) {
            my $colon = index($ps[$i], ":") >= 0;
            my ($c) = split(/:/, $ps[$i]);
            $c = (defined $c && $c =~ /^\d+$/) ? $c + 0 : 0;
            if ($c == 38 || $c == 48 || $c == 58) {
                if (!$colon) { my $n = $ps[$i + 1] // ""; $i += $n eq "5" ? 2 : $n eq "2" ? 4 : 0; }
            } elsif ($c == 2) { $dim = 1 } elsif ($c == 22 || $c == 0) { $dim = 0 }
        }
    }
    $out .= substr($line, $last) unless $dim;
    $out =~ s/\x{a0}/ /g; $out =~ s/\r//g;
    return $out;
}
sub trim { my $s = shift; $s =~ s/^\s+|\s+$//g; return $s }
my @l = map { chomp; undim($_) } <STDIN>;
my $rule = qr/^\x{2500}{4,}/;
for (my $i = $#l - 1; $i >= 1; $i--) {
    next unless $l[$i] =~ /^\x{276F}/ && trim($l[$i - 1]) =~ $rule;
    my $j = $i + 1;
    $j++ while $j < @l && trim($l[$j]) !~ $rule;
    next if $j >= @l;
    my $body = trim(join("\n", substr($l[$i], 1), @l[$i + 1 .. $j - 1]));
    print $body eq "" ? "empty\n" : "draft\n";
    exit 0;
}
print "none\n";
PL

# box_state PANE [KIND]: empty / draft / none (also none when it cannot be
# read). KIND is the window's @agent_kind: claude (abby too: Claude Code's
# box) is read above; codex, opencode, grok, copilot and agy by agent-refresh's
# composer readers (harness_box); anything else has no box we know: none.
box_state() {
    local cap
    case "${2:-claude}" in
        claude | abby) ;;
        codex | opencode | grok | copilot | agy) harness_box "$1" "$2"; return ;;
        *) echo none; return ;;
    esac
    cap=$(t capture-pane -p -e -t "$1" 2>/dev/null) || { echo none; return; }
    printf '%s\n' "$cap" | perl -CSD -e "$DRAFT_PL" 2>/dev/null || echo none
}

# harness_box PANE KIND: a non-Claude TUI's composer through agent-refresh.sh's
# `box <pane> <kind>` verb (box_read: tmux-mcp's per-harness readers, ported;
# it reads that one pane and exits before any of that script's server code).
# Its exits: 0 empty, 3 a draft, 2 (or anything else) cannot tell. Only a
# definite 0 is empty; a 3 is a draft; ANY other outcome (no such script, a
# reader that cannot tell, a timeout) is none, so the tab is KEPT.
# AGENT_REFRESH_SH: tests.
REFRESH_SH="${AGENT_REFRESH_SH:-$(sibling agent-refresh)}"
harness_box() {
    local rc
    [ -f "$REFRESH_SH" ] || { echo none; return; }
    with_timeout 30 bash "$REFRESH_SH" box "$1" "$2" </dev/null >/dev/null 2>&1
    rc=$?
    case "$rc" in 0) echo empty ;; 3) echo draft ;; *) echo none ;; esac
}

# judge [deep]: the verdict for the row in W_* (raw_desk true; R_* set).
# Sets J_DESK (0: not a desk tab after all: a child), J_CLOSE (1 = close),
# J_WHY, J_IDLE (seconds, or empty), J_DUE (when to look again).
judge() {
    local deep="${1:-}" out rc show show_why safe safe_why fam dialog kids children parent sid asleep alive
    J_DESK=1 J_CLOSE=0 J_WHY="" J_IDLE="" J_DUE=$((NOW + RECHECK))
    out=$(with_timeout "$TMUX_TIMEOUT" "$AGENT_STATUS" get "$W_ID" --field show --field show.why --field safe_to_close \
        --field safe_to_close.why --field family_busy --field dialog --field kids.total \
        --field family.children --field family.parent --field agent_session_id \
        --field asleep --field alive </dev/null 2>/dev/null)
    rc=$?
    if [ "$rc" = 1 ]; then J_WHY="no record"; return; fi
    if [ "$rc" != 0 ]; then J_WHY="agent-status unavailable"; return; fi
    # (sid: agent_session_id, which agent-status fills from the sleep marker
    # for a sleeping tab, so the "not resumable" rule holds for one too.)
    { read -r show; read -r show_why; read -r safe; read -r safe_why; read -r fam; read -r dialog
      read -r kids; read -r children; read -r parent; read -r sid; read -r asleep; read -r alive; } <<<"$out"
    case "$safe$fam$dialog" in [01][01][01]) ;; *) J_WHY="agent-status unavailable"; return ;; esac
    if [ -n "$parent" ]; then J_DESK=0; J_WHY="a subagent"; return; fi
    if [ "$FIRST_RUN" = 1 ]; then J_WHY="first sweep: recording only"; return; fi
    if [ "$PINS_BAD" = 1 ]; then J_WHY="pins unreadable"; return; fi
    if [ -z "$sid" ]; then J_WHY="not resumable"; return; fi
    if pinned_tab "$sid"; then J_WHY="pinned"; return; fi
    if pinned_tab "$sid" "$KEPTS"; then J_WHY="kept"; return; fi
    if ! is_num "$W_PANES" || [ "$W_PANES" != 1 ]; then J_WHY="split tab"; return; fi
    if [ "$W_MODE" != 0 ]; then J_WHY="copy mode"; return; fi
    if [ "$VIEW_OK" != 1 ]; then J_WHY="clients unreadable"; return; fi
    case "$VIEWED" in *" $W_ID "*) J_WHY="on screen"; return ;; esac
    if [ -n "$W_BACK" ]; then J_WHY="back from a snooze"; return; fi
    case "$show" in
        idle) ;;
        failed) J_WHY="failed"; return ;;
        needs-you) J_WHY="needs you"; return ;;
        working) J_WHY="working: $show_why"; return ;;
        limited) J_WHY="rate-limited"; return ;;
        paused) J_WHY="paused"; return ;;
        done) J_WHY="reply not seen yet"; return ;;
        *) J_WHY="state ${show:-unknown}"; return ;;
    esac
    if [ "$dialog" = 1 ]; then J_WHY="dialog on screen"; return; fi
    if { [ -n "$children" ] && [ "$children" != "[]" ]; } || ! is_num "$kids" || [ "$kids" -gt 0 ]; then
        J_WHY="has subagents"; return
    fi
    if [ "$fam" = 1 ]; then J_WHY="subagents busy"; return; fi
    if [ "$safe" != 1 ]; then J_WHY="${safe_why:-not safe to close}"; return; fi
    if [ "$deep" = deep ]; then
        out=$(with_timeout "$TMUX_TIMEOUT" "$AGENT_STATUS" check "$W_ID" safe_to_close --deep </dev/null 2>/dev/null)
        rc=$?
        if [ "$rc" != 0 ]; then
            if [ "$rc" = 1 ]; then J_WHY="${out#*$TAB}"; else J_WHY="agent-status unavailable"; fi
            [ -n "$J_WHY" ] || J_WHY="not safe to close"
            return
        fi
    fi

    # Idle since: the latest stamp.
    local since=$R_FIRST x
    for x in "$(num "$W_SINCE")" "$(num "$W_SEEN")" "$(num "$W_THREAD")" "$(num "$W_TSTART")" \
             "$(num "$W_TEND")" "$R_VIEWED"; do
        is_num "$x" && [ "$x" -gt "$since" ] && since=$x
    done
    J_IDLE=$((NOW - since))
    [ "$J_IDLE" -ge 0 ] || J_IDLE=0
    local due=$((since + LIMIT))
    if [ "$R_TOUCHED" = 0 ]; then
        if [ -z "$UNSEEN" ]; then J_WHY="not looked at since it came back"; return; fi
        [ $((R_FIRST + UNSEEN)) -gt "$due" ] && due=$((R_FIRST + UNSEEN))
        if [ "$NOW" -lt "$due" ]; then
            J_DUE=$due
            J_WHY="not looked at since it came back, closes in $(dur $((due - NOW)))"
            return
        fi
    fi
    if [ "$NOW" -lt "$due" ]; then
        J_DUE=$due
        J_WHY="idle $(dur "$J_IDLE") of $(dur "$LIMIT")"
        return
    fi
    # AGENT SLEEP (agent-sleep.sh): a sleeping tab (agent-status `asleep` set,
    # no live agent: `alive` not 1) shows the sleep viewer, which has no
    # prompt box, and holds no draft (a draft a claude, abby or codex sleep
    # carried waits in agent-refresh's drafts/, and is handed to Mack with a
    # toast once its record goes: draft_strays). Its box is not read: the
    # usual rules above close it, and closed-tabs.sh takes its conversation
    # from the sleep record. One whose agent is back (alive) gets the box
    # check like any.
    if [ -n "$asleep" ] && [ "$alive" != 1 ]; then
        J_CLOSE=1 J_WHY="idle $(dur "$J_IDLE")"
        return
    fi
    case "$(box_state "$W_PANE" "$W_KIND")" in
        empty) ;;
        draft) J_WHY="text in the prompt box"; return ;;
        *) J_WHY="no prompt box"; return ;;
    esac
    J_CLOSE=1 J_WHY="idle $(dur "$J_IDLE")"
}

# fresh_row WIN: main's row of WIN now (empty: gone).
fresh_row() {
    windows | while IFS= read -r r; do
        [ "${r%%$US*}" = "$1" ] && { printf '%s\n' "$r"; break; }
    done
}

# notify TEXT: one quiet toast on every client, through notify.sh.
notify() {
    local n="${NOTIFY_SH:-}" text="${1//\#/##}"
    [ -n "$n" ] || n=$(t show -gqv @notify_sh 2>/dev/null)
    [ -n "$n" ] || n=$(sibling notify)
    local -a cmd
    read -ra cmd <<<"$n"
    if [ -x "${cmd[0]}" ] || { [ "${#cmd[@]}" -gt 1 ] && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
        "${cmd[@]}" -c '*' -k info -- "$text" </dev/null >/dev/null 2>&1
    elif [ -f "${cmd[0]}" ]; then
        zsh -f "${cmd[0]}" -c '*' -k info -- "$text" </dev/null >/dev/null 2>&1
    fi
    return 0
}

# survey: judge every desk tab of main in ROWS; one line each:
# due \t window \t would-close|kept \t idle \t why \t pid \t first \t viewed \t touched \t title
# (no field but the title is empty, `-` for none: tab is IFS whitespace, so
# `read` would merge an empty field away).
survey() {
    local r verdict
    while IFS= read -r r; do
        [ -n "$r" ] || continue
        row_fields "$r"
        raw_desk || continue
        rec_lookup
        judge
        [ "$J_DESK" = 1 ] || continue
        if [ "$J_CLOSE" = 1 ]; then verdict=would-close; else verdict=kept; fi
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$J_DUE" "$W_ID" "$verdict" "$(dur "${J_IDLE:-?}")" \
            "$(one_line "${J_WHY:--}")" "$W_PPID" "$R_FIRST" "${R_VIEWED:--}" "$R_TOUCHED" "$W_TITLE"
    done <<EOF
$ROWS
EOF
}

# show_lines: survey lines as `list` prints them.
show_lines() { awk -F '\t' -v OFS='\t' 'NF { print $2, $3, $4, $5, $10 }'; }

# prepare: everything a survey reads. Status 1 (said on stderr when VERBOSE):
# tmux unreachable.
prepare() {
    ROWS=$(windows) || return 1
    read_record
    read_pins
    read_viewed
    return 0
}

do_list() {
    prepare || { echo "desk-sweep: tmux unreachable (or no session $DESK_SPACE)" >&2; return 0; }
    restore_pending && echo "desk-sweep: restore pending: no sweep now" >&2
    local off=0
    if ! read_limits; then
        off=1
        echo "desk-sweep: $OFF_WHY: nothing would close" >&2
        LIMIT=$DEFAULT_LIMIT
    fi
    survey | awk -F '\t' -v OFS='\t' -v off="$off" 'NF && off && $3 == "would-close" { $3 = "kept"; $5 = "sweep off" } { print }' |
        show_lines
    return 0
}

do_run() {
    local dry="$1"
    if [ "$dry" = 0 ]; then
        lock_take || { log "sweep: another sweep holds the lock, skipped"; return 0; }
        trap 'lock_drop' EXIT
    fi
    if ! prepare; then
        if [ "$dry" = 1 ]; then echo "desk-sweep: tmux unreachable (or no session $DESK_SPACE)" >&2
        else log "sweep: tmux unreachable (or no session $DESK_SPACE), nothing done"
        fi
        return 0        # sweep-next stays due: the next tick tries again
    fi
    if restore_pending; then
        if [ "$dry" = 1 ]; then echo "desk-sweep: restore pending: no sweep now" >&2
        else log "sweep: restore pending, deferred"
        fi
        return 0
    fi
    if ! read_limits; then
        if [ "$dry" = 1 ]; then echo "desk-sweep: $OFF_WHY: nothing would close" >&2
        else write_next $((NOW + HEARTBEAT))
        fi
        return 0
    fi
    local listing next="" seen=0 todo="" rec="" due wid verdict idle why pid first viewed touched title
    listing=$(survey)
    while IFS="$TAB" read -r due wid verdict idle why pid first viewed touched title; do
        [ -n "$wid" ] || continue
        seen=$((seen + 1))
        rec="$rec$wid$TAB$pid$TAB$first$TAB$viewed$TAB$touched"$'\n'
        if [ "$verdict" = would-close ]; then todo="$todo $wid"
        elif [ -z "$next" ] || [ "$due" -lt "$next" ]; then next=$due
        fi
    done <<EOF
$listing
EOF
    if [ "$dry" = 1 ]; then
        printf '%s\n' "$listing" | awk -F '\t' '$3 == "would-close"' | show_lines
        return 0
    fi
    [ "$FIRST_RUN" = 1 ] && log "sweep: first sweep, recording $seen desk tabs, closing nothing"
    write_record "$rec"
    PREV="$rec" PREV_SWEEP=$NOW
    # Born markers: read into the record now (touched sticks there); gone.
    # One that never became a desk tab goes after a day.
    if [ -d "$STATE_DIR/born" ]; then
        while IFS="$TAB" read -r due wid verdict idle why pid first viewed touched title; do
            [ -n "$wid" ] && rm -f "$STATE_DIR/born/$wid"
        done <<EOF
$listing
EOF
        find "$STATE_DIR/born" -type f -mmin +1440 -delete 2>/dev/null
    fi
    local closed=0 capped=0 r gone=""
    for wid in $todo; do
        if [ "$closed" -ge "$MAX_CLOSES" ]; then capped=1; break; fi
        # The last look, right before the close: everything read again, the
        # clients last of all.
        r=$(fresh_row "$wid")
        [ -n "$r" ] || continue
        row_fields "$r"
        raw_desk || continue
        read_pins
        rec_lookup
        judge deep
        if [ "$J_DESK" = 1 ] && [ "$J_CLOSE" = 1 ]; then
            read_viewed
            if [ "$VIEW_OK" != 1 ]; then J_CLOSE=0 J_WHY="clients unreadable"
            else case "$VIEWED" in *" $wid "*) J_CLOSE=0 J_WHY="on screen" ;; esac
            fi
        fi
        if [ "$J_DESK" != 1 ] || [ "$J_CLOSE" != 1 ]; then
            log "kept${TAB}${wid}${TAB}${J_IDLE}${TAB}${J_WHY} (changed since the survey)"
            continue
        fi
        bash "$CLOSED_TABS_SH" close "$W_PANE" </dev/null >/dev/null 2>&1
        if [ -n "$(fresh_row "$wid")" ]; then
            log "failed${TAB}${wid}${TAB}${J_IDLE}${TAB}${W_TITLE}"
        else
            closed=$((closed + 1))
            gone="$gone $wid"
            log "closed${TAB}${wid}${TAB}${J_IDLE}${TAB}${W_TITLE}"
        fi
    done
    # The closed ones leave the record now (a reopen is a new window anyway).
    if [ -n "$gone" ]; then
        local keep="" line
        while IFS= read -r line; do
            [ -n "$line" ] || continue
            case "$gone " in *" ${line%%$TAB*} "*) continue ;; esac
            keep="$keep$line"$'\n'
        done <<EOF
$rec
EOF
        write_record "$keep"
    fi
    if [ "$closed" -eq 1 ]; then notify "closed 1 idle desk tab · ⌘Z"
    elif [ "$closed" -gt 1 ]; then notify "closed $closed idle desk tabs · ⌘Z"
    fi
    # sweep-next: with desk tabs left, at most RECHECK away (sooner when one
    # is due sooner, CAPPED when closes were capped); none: the heartbeat.
    if [ $((seen - closed)) -gt 0 ]; then
        { [ -z "$next" ] || [ "$next" -gt $((NOW + RECHECK)) ]; } && next=$((NOW + RECHECK))
        [ "$capped" = 1 ] && [ "$next" -gt $((NOW + CAPPED)) ] && next=$((NOW + CAPPED))
        [ "$next" -gt "$NOW" ] || next=$((NOW + CAPPED))
    else
        next=$((NOW + HEARTBEAT))
    fi
    write_next "$next"
    return 0
}

do_arm() {
    local secs="$RECHECK" born="" cur want pid=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --born) [ -n "${2:-}" ] || { echo "usage: desk-sweep.sh arm [SECONDS] [--born WINDOW]" >&2; return 2; }
                    born="$2"; shift 2 ;;
            *) is_num "$1" || { echo "usage: desk-sweep.sh arm [SECONDS] [--born WINDOW]" >&2; return 2; }
               secs="$1"; shift ;;
        esac
    done
    case "$born" in '' | @[0-9]*) ;; *) echo "desk-sweep: --born wants a window id (@N)" >&2; return 2 ;; esac
    mkdir -p "$STATE_DIR" 2>/dev/null
    if [ -n "$born" ]; then
        # The born marker: its pane pid (empty when tmux will not say: any pane).
        pid=$(t display -p -t "$born" '#{pane_pid}' 2>/dev/null)
        is_num "$pid" || pid=""
        mkdir -p "$STATE_DIR/born" 2>/dev/null &&
            printf '%s\n' "$pid" >"$STATE_DIR/born/$born.tmp.$$" 2>/dev/null &&
            mv -f "$STATE_DIR/born/$born.tmp.$$" "$STATE_DIR/born/$born"
    fi
    want=$((NOW + secs))
    cur=$(read_next)
    if [ -z "$cur" ] || [ "$want" -lt "$cur" ]; then write_next "$want"; fi
    return 0
}

case "${1:-}" in
    run)
        case "${2:-}" in
            '') do_run 0 ;;
            --dry-run) do_run 1 ;;
            *) echo "usage: desk-sweep.sh run [--dry-run]" >&2; exit 2 ;;
        esac ;;
    --dry-run) do_run 1 ;;
    list) do_list ;;
    arm) shift; do_arm "$@"; exit $? ;;
    next) read_next ;;
    *) sed -n '/^#   desk-sweep.sh run/,/^#   desk-sweep.sh next/p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac
exit 0
