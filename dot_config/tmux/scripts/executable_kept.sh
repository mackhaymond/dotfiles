#!/usr/bin/env bash
# kept.sh — KEPT tabs: kept for a while, asked about after a few days.
#
# Mack, 2026-12-06: pinned-permanently and kept-for-a-while "should literally
# just be two different sections where the kept for a bit ones prompt after a
# number of days like you still need this". A tab is a PIN (prefix t,
# agent-ui pin, permanent) or KEPT (this script), never both.
#
#   kept.sh keep    WIN [--client C] [--print]   keep it (a pin is unpinned first)
#   kept.sh unkeep  WIN [--client C] [--print]   let it go: an ordinary tab again (never closed)
#   kept.sh toggle  WIN [--client C] [--print] [--no-ask]
#                   prefix T / the agent menu's Space k: keep, or unkeep a
#                   kept tab; on an ASKING tab (and a client, no --no-ask)
#                   its question's menu instead
#   kept.sh confirm WIN [--client C] [--print]   "Keep N more days": kept again from now
#   kept.sh pin     WIN [--client C]             "Pin permanently": unkeep, then agent-ui pin on
#   kept.sh menu    WIN --client C               the question: a display-menu "Still need <title>?"
#                                                (Keep N more days / Let it go / Pin permanently;
#                                                keys k / l / p)
#   kept.sh tick                                 the timer (snooze.sh wake-due runs it when due)
#   kept.sh next                                 print tick-next (empty: none)
#   kept.sh asking  WIN                          exit 0 when WIN asks now (tests, callers)
#
# THE OPTIONS. Window: @agent_kept = the epoch it was kept or last confirmed;
# @agent_kept_asked = the @agent_kept value the tick last toasted for (one
# toast per asking episode). Global: @kept_ask_days (whole days, default 3;
# 0 = never asks; anything else = the default; agent-ui's view.rs
# `kept_ask_after` reads it the same way).
#
# ASKING: kept, @kept_ask_days > 0, and now - @agent_kept >= that many days.
# By age alone: no agent status is read anywhere here. @agent_state is read
# only to tell an agent from a shell.
#
# WHAT IT REFUSES (keep), with a toast `keep: <why>` (exit 1): a gone tab, a
# parked one (the stash), a hidden session's (agents, scratch,
# btop-popup, pending, @space_hidden), a space's home, a shell (no
# @agent_state), a delegated child (@agent_child).
#
# PROTECTION while kept is a pin's: settle.sh asks first (its menu's "Let
# it go and settle" runs `unkeep` here, then closes), desk-sweep.sh never
# closes it, review leaves it, and agent-ui's pins.json keeps it (its `kept`
# array) across a restore or a ⌘Z reopen. Every change runs `agent-ui pin
# sync` (the file follows at once, sidebar or not) and posts the agent-state
# notice (every sidebar redraws).
#
# THE TICK (`tick`): every kept agent tab (not pinned, not parked, not in a
# hidden session) that asks and has not been asked about this episode
# (@agent_kept_asked != @agent_kept) gets @agent_kept_asked set and ONE toast
# (notify.sh, every sidebar: "Still need <title>? It has been kept N days";
# a click opens its menu). It never enters NEEDS YOU and never touches
# @agent_state; an unanswered tab just keeps asking (the sidebar's row stays
# highlighted), never toasted again until it is kept again. The keep is
# read again right before it asks (an answer in between wins). A kept window
# whose agent is gone (no @agent_state, a shell in its pane) loses its keep
# and its asked mark: a new agent there starts unkept. Then it writes
# tick-next: the earliest moment a kept tab not asked yet will ask, at most an
# hour away. The tick rides snooze.sh's LaunchAgent (`wake-due`, every 60 s),
# which only looks once the directory tmux-kept exists (`keep` makes it) and
# reads tick-next with builtins, as it does the desk sweep's.
#
# Always exits 0 and prints nothing (but `next`, `asking`, --print, and a
# refusal's exit 1): run-shell would show output or a failure in the pane.
#
# Environment (tests): KEPT_NOW (a fixed now), KEPT_TMUX_BIN (in place of
# tmux), KEPT_AGENT_UI (the agent-ui binary; default the server's
# @space_agent_ui, else ~/.local/bin/agent-ui), NOTIFY_SH (default the
# server's @notify_sh), AGENT_STATE_NOTICE (the sidebar notice; set but empty:
# none), XDG_STATE_HOME, AGENT_UI_PINS (agent-ui's state file; a private
# server needs it to sync at all). The menu's items carry these into their
# run-shell.
#
# Bash 3.2 (launchd runs /bin/bash): no associative arrays, no ${x,,}.

set -uo pipefail

case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *)
        [ -n "${LC_ALL:-}" ] && export LC_COLLATE="$LC_ALL" LC_NUMERIC="$LC_ALL"
        unset LC_ALL; export LC_CTYPE=en_US.UTF-8 ;;
esac

US=$'\x1f'
TMUX_BIN="${KEPT_TMUX_BIN:-tmux}"
t() { "$TMUX_BIN" "$@"; }

HERE="${BASH_SOURCE[0]%/*}"
[ "$HERE" = "${BASH_SOURCE[0]}" ] && HERE=.
SELF="$(cd "$HERE" && pwd)/${BASH_SOURCE[0]##*/}"

sibling() {
    local f
    for f in "$HERE/$1.sh" "$HERE/executable_$1.sh" "$HOME/.config/tmux/scripts/$1.sh"; do
        [ -f "$f" ] && { printf '%s\n' "$f"; return; }
    done
    printf '%s\n' "$HOME/.config/tmux/scripts/$1.sh"
}

STATE_HOME="${XDG_STATE_HOME:-$HOME/.local/state}"
KDIR="$STATE_HOME/tmux-kept"
NEXT_FILE="$KDIR/tick-next"
DAY=86400
HIDDEN=" agents scratch btop-popup pending master stash "

if [ -n "${KEPT_NOW:-}" ]; then NOW="$KEPT_NOW"; else NOW=$(date +%s); fi

is_num() { case "$1" in '' | *[!0-9]*) return 1 ;; *) return 0 ;; esac; }

# ask_days RAW: @kept_ask_days → whole days (digits, else 3).
ask_days() {
    if is_num "$1" && [ "${#1}" -le 5 ]; then printf '%s\n' "$((10#$1))"; else echo 3; fi
}

mode="${1:-}"
[ $# -gt 0 ] && shift
win="" client="" print=0 no_ask=0
while [ $# -gt 0 ]; do
    case "$1" in
        --client) client="${2:-}"; shift 2 || break ;;
        --print) print=1; shift ;;
        --no-ask) no_ask=1; shift ;;
        -*) echo "kept.sh: unknown argument $1" >&2; exit 2 ;;
        *) [ -z "$win" ] && win="$1" || { echo "kept.sh: one window only" >&2; exit 2; }; shift ;;
    esac
done

notify_words="" agent_ui_opt=""

# say KIND TEXT: through notify.sh on the client (none: every sidebar), or
# on stdout with --print.
say() {
    local kind="$1"; shift
    if [ "$print" = 1 ]; then printf '%s\n' "$*"; return 0; fi
    local text="${*//\#/##}"
    local n="${NOTIFY_SH:-$notify_words}"
    [ -n "$n" ] || n=$(t show -gqv @notify_sh 2>/dev/null)
    [ -n "$n" ] || n=$(sibling notify)
    local -a cmd
    read -ra cmd <<<"$n"
    if [ -x "${cmd[0]}" ]; then
        "${cmd[@]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    elif [ -f "${cmd[0]}" ]; then
        zsh -f "${cmd[0]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    fi
    return 0
}

notice() {
    local name="${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}"
    [ -n "$name" ] || return 0
    command -v notifyutil >/dev/null 2>&1 || return 0
    notifyutil -p "$name" </dev/null >/dev/null 2>&1
    return 0
}

agent_ui() {
    local b="${KEPT_AGENT_UI:-$agent_ui_opt}"
    [ -n "$b" ] || b=$(t show -gqv @space_agent_ui 2>/dev/null)
    [ -n "$b" ] || b="$HOME/.local/bin/agent-ui"
    printf '%s\n' "$b"
}

# sync: agent-ui's pins.json follows now (its `kept` array).
sync() {
    local b; b=$(agent_ui)
    [ -x "$b" ] && "$b" pin sync </dev/null >/dev/null 2>&1
    return 0
}

# arm_next [DUE]: tick-next = the earliest of what is there, DUE and an
# hour from now (so a lowered @kept_ask_days is seen within the hour, even
# after the first keep). Every change runs it.
arm_next() {
    mkdir -p "$KDIR" 2>/dev/null || return 0
    local cur="" want=$((NOW + 3600))
    if [ -n "${1:-}" ] && [ "$1" -lt "$want" ]; then want=$1; fi
    [ -f "$NEXT_FILE" ] && read -r cur <"$NEXT_FILE" 2>/dev/null
    if ! is_num "$cur" || [ "$want" -lt "$cur" ]; then
        printf '%s\n' "$want" >"$NEXT_FILE.$$" && mv -f "$NEXT_FILE.$$" "$NEXT_FILE"
    fi
}

# read_win: W_* for $win (one tmux call). Status 1: gone.
read_win() {
    local fmt="#{window_id}${US}#{session_name}${US}#{@space_hidden}${US}#{@space_home}${US}#{@agent_state}${US}#{@agent_pinned}${US}#{@agent_kept}${US}#{@agent_kept_asked}${US}#{@agent_child}${US}#{@kept_ask_days}${US}#{@notify_sh}${US}#{@space_agent_ui}${US}#{?#{n:#{@agent_summary}},#{@agent_summary},#{window_name}}"
    local line
    line=$(t display-message -p -t "$win" "$fmt" 2>/dev/null) || return 1
    IFS="$US" read -r W_ID W_SESS W_HIDDEN W_HOME W_STATE W_PINNED W_KEPT W_ASKED W_CHILD W_DAYS notify_words agent_ui_opt W_LABEL <<<"$line"
    [ -n "$W_ID" ] && [ "$W_ID" = "$win" ] || return 1
    DAYS=$(ask_days "$W_DAYS")
}

# asks: the window read asks now.
asks() {
    [ -n "$W_KEPT" ] && [ -z "$W_PINNED" ] && [ "$DAYS" -gt 0 ] || return 1
    is_num "$W_KEPT" || return 0
    [ $((NOW - 10#$W_KEPT)) -ge $((DAYS * DAY)) ]
}

# why_not: why the window read cannot be kept (empty: it can).
why_not() {
    if [ "$W_SESS" = stash ]; then echo "a parked tab is never kept · unpark it first"
    elif [ "$W_HIDDEN" = 1 ] || case "$HIDDEN" in *" $W_SESS "*) true ;; *) false ;; esac; then
        echo "$W_SESS is not a space · only a space's agents are kept"
    elif [ -n "$W_HOME" ]; then echo "a space's home is never kept"
    elif [ -z "$W_STATE" ]; then echo "only agents are kept"
    elif [ -n "$W_CHILD" ]; then echo "a delegated child folds under its parent"
    fi
}

need_win() {
    [ -n "$win" ] || { echo "usage: kept.sh $mode WIN [--client C]" >&2; exit 2; }
    read_win || { say warn "keep: that tab is gone"; exit 1; }
}

in_days() { if [ "$1" = 1 ]; then echo "1 day"; else echo "$1 days"; fi; }
more_days() { if [ "$1" = 1 ]; then echo "1 more day"; else echo "$1 more days"; fi; }

do_keep() {
    need_win
    local why; why=$(why_not)
    [ -z "$why" ] || { say warn "keep: $why"; exit 1; }
    if [ -n "$W_PINNED" ]; then
        # A pin is never kept too: unpinned first (its digit and its
        # pins.json entry with it), by agent-ui when it is there.
        local b; b=$(agent_ui)
        if [ -x "$b" ]; then "$b" pin off --window "$win" </dev/null >/dev/null 2>&1
        else t set-option -q -wu -t "$win" @agent_pinned \; set-option -q -wu -t "$win" @pin_key 2>/dev/null
        fi
    fi
    t set-option -w -t "$win" @agent_kept "$NOW" \; set-option -q -wu -t "$win" @agent_kept_asked 2>/dev/null
    sync; notice
    if [ "$DAYS" -gt 0 ]; then arm_next $((NOW + DAYS * DAY)); else arm_next; fi
    if [ "$DAYS" -gt 0 ]; then say ok "kept $W_LABEL · asks in $(in_days "$DAYS")"
    else say ok "kept $W_LABEL"
    fi
}

do_unkeep() {
    need_win
    if [ -z "$W_KEPT" ]; then say info "$W_LABEL is not kept"; return 0; fi
    t set-option -q -wu -t "$win" @agent_kept \; set-option -q -wu -t "$win" @agent_kept_asked 2>/dev/null
    sync; notice; arm_next
    say ok "let go of $W_LABEL · an ordinary tab again"
}

do_confirm() {
    need_win
    if [ -z "$W_KEPT" ]; then say info "$W_LABEL is not kept"; return 0; fi
    t set-option -w -t "$win" @agent_kept "$NOW" \; set-option -q -wu -t "$win" @agent_kept_asked 2>/dev/null
    sync; notice
    if [ "$DAYS" -gt 0 ]; then arm_next $((NOW + DAYS * DAY)); else arm_next; fi
    say ok "keeping $W_LABEL $(more_days "$DAYS")"
}

do_pin() {
    need_win
    local b; b=$(agent_ui)
    [ -x "$b" ] || { say warn "pin: agent-ui is not installed"; exit 1; }
    # (agent-ui's pin clears @agent_kept itself; done here too, so the
    # order never shows both.)
    t set-option -q -wu -t "$win" @agent_kept \; set-option -q -wu -t "$win" @agent_kept_asked 2>/dev/null
    "$b" pin on --window "$win" ${client:+--client "$client"} </dev/null >/dev/null 2>&1
    sync; notice; arm_next
}

do_toggle() {
    need_win
    if [ -n "$W_KEPT" ] && [ -z "$W_PINNED" ]; then
        if asks && [ "$no_ask" = 0 ] && [ -n "$client" ]; then do_menu; return; fi
        do_unkeep
    else
        do_keep
    fi
}

sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
tq() {
    local s="$1"
    s="${s//\\/\\\\}"; s="${s//\"/\\\"}"; s="${s//\$/\\\$}"
    printf '"%s"' "$s"
}

# reenter: this copy again, with the overrides a run-shell would not have.
reenter() {
    local p="env XDG_STATE_HOME=$(sq "$STATE_HOME")" v set val
    for v in KEPT_TMUX_BIN KEPT_AGENT_UI NOTIFY_SH AGENT_STATE_NOTICE AGENT_UI_PINS AGENT_FOCUS_NOTICE; do
        eval "set=\${$v+x}"
        if [ -n "$set" ]; then eval "val=\$$v"; p="$p $v=$(sq "$val")"; fi
    done
    printf '%s /bin/bash %s' "$p" "$(sq "$SELF")"
}

do_menu() {
    [ -n "$win" ] && [ -n "$client" ] || { echo "usage: kept.sh menu WIN --client C" >&2; exit 2; }
    [ -n "${W_ID:-}" ] || read_win || { say warn "keep: that tab is gone"; exit 1; }
    local pre item title
    pre="$(reenter)"
    item() { printf 'run-shell -b %s' "$(tq "$pre $1 $(sq "$win") --client $(sq "$client") >/dev/null 2>&1 || true")"; }
    title="#[align=centre] Still need ${W_LABEL//#/##}? "
    t display-menu -c "$client" -b rounded -s 'bg=#1e1e2e,fg=#cdd6f4' -S 'fg=#fab387' \
        -H 'bg=#45475a,fg=#cdd6f4,bold' -T "$title" -x C -y C \
        "Keep $(more_days "$DAYS")" k "$(item confirm)" \
        "Let it go" l "$(item unkeep)" \
        "Pin permanently" p "$(item pin)" 2>/dev/null
    return 0
}

do_asking() {
    [ -n "$win" ] || exit 2
    read_win || exit 1
    asks
}

do_tick() {
    mkdir -p "$KDIR" 2>/dev/null || exit 0
    local lock="$KDIR/tick.lock"
    if ! mkdir "$lock" 2>/dev/null; then
        # (A lock older than 5 min is a dead tick's.)
        if [ -n "$(find "$lock" -maxdepth 0 -mmin +5 2>/dev/null)" ]; then rmdir "$lock" 2>/dev/null; mkdir "$lock" 2>/dev/null || exit 0
        else exit 0
        fi
    fi
    local fmt="#{window_id}${US}#{session_name}${US}#{@space_hidden}${US}#{@space_home}${US}#{@agent_state}${US}#{@agent_pinned}${US}#{@agent_kept}${US}#{@agent_kept_asked}${US}#{@agent_child}${US}#{pane_current_command}${US}#{?#{n:#{@agent_summary}},#{@agent_summary},#{window_name}}"
    local out days next=$((NOW + 3600)) asked=0 cleared=0 seen=" " cur
    # (No server, or it did not answer: look again in a minute.)
    if ! out=$(t list-windows -a -F "$fmt" 2>/dev/null); then
        printf '%s\n' $((NOW + 60)) >"$NEXT_FILE"; rmdir "$lock" 2>/dev/null; exit 0
    fi
    days=$(ask_days "$(t show -gqv @kept_ask_days 2>/dev/null)")
    notify_words=$(t show -gqv @notify_sh 2>/dev/null)
    local W_ID W_SESS W_HIDDEN W_HOME W_STATE W_PINNED W_KEPT W_ASKED W_CHILD W_CMD W_LABEL due n
    while IFS="$US" read -r W_ID W_SESS W_HIDDEN W_HOME W_STATE W_PINNED W_KEPT W_ASKED W_CHILD W_CMD W_LABEL; do
        [ -n "$W_KEPT" ] && [ -z "$W_PINNED" ] || continue
        # The agent is gone: no @agent_state and a shell in the pane (the
        # agent exited to it). No kept tab any more, so a new agent there
        # starts unkept (the sidebar's sync does the same; this is the
        # backstop when no sidebar runs). @agent_state tells agent from
        # shell only.
        if [ -z "$W_STATE" ]; then
            case "${W_CMD#-}" in
                zsh | bash | sh | fish | dash | ksh | tcsh | csh)
                    t set-option -q -wu -t "$W_ID" @agent_kept \; set-option -q -wu -t "$W_ID" @agent_kept_asked 2>/dev/null
                    cleared=$((cleared + 1)) ;;
            esac
            continue
        fi
        DAYS=$days
        [ -z "$(why_not)" ] || continue
        # (A linked window once: its first copy that passes, not its first.)
        case "$seen" in *" $W_ID "*) continue ;; esac
        seen="$seen$W_ID "
        [ "$days" -gt 0 ] || continue
        if ! asks; then
            due=$((10#$W_KEPT + days * DAY))
            [ "$due" -lt "$next" ] && next=$due
            continue
        fi
        [ "$W_ASKED" = "$W_KEPT" ] && continue              # asked this episode
        # (Answered, unkept or gone since the list: nothing to ask.)
        cur=$(t display-message -p -t "$W_ID" "#{window_id}${US}#{@agent_kept}" 2>/dev/null)
        [ "$cur" = "$W_ID$US$W_KEPT" ] || continue
        t set-option -w -t "$W_ID" @agent_kept_asked "$W_KEPT" 2>/dev/null || continue
        asked=$((asked + 1))
        n=0; is_num "$W_KEPT" && n=$(( (NOW - 10#$W_KEPT) / DAY ))
        toast "$W_ID" "Still need $W_LABEL? It has been kept $(in_days "$n")"
    done <<<"$out"
    printf '%s\n' "$next" >"$NEXT_FILE.$$" && mv -f "$NEXT_FILE.$$" "$NEXT_FILE"
    rmdir "$lock" 2>/dev/null
    [ "$cleared" -gt 0 ] && sync
    [ $((asked + cleared)) -gt 0 ] && notice
    return 0
}

# toast WIN TEXT: one quiet toast in every sidebar; a click opens WIN's menu.
toast() {
    local n="${NOTIFY_SH:-$notify_words}" text="${2//\#/##}"
    [ -n "$n" ] || n=$(sibling notify)
    local -a cmd
    read -ra cmd <<<"$n"
    local action
    action="$(reenter) menu $(sq "$1") --client {client}"
    if [ -x "${cmd[0]}" ]; then
        "${cmd[@]}" -k info -T "Kept tab" -t 30 -a "$action" -- "$text" </dev/null >/dev/null 2>&1
    elif [ -f "${cmd[0]}" ]; then
        zsh -f "${cmd[0]}" -k info -T "Kept tab" -t 30 -a "$action" -- "$text" </dev/null >/dev/null 2>&1
    fi
    return 0
}

case "$mode" in
    keep) do_keep ;;
    unkeep) do_unkeep ;;
    toggle) do_toggle ;;
    confirm) do_confirm ;;
    pin) do_pin ;;
    menu) do_menu ;;
    asking) do_asking; exit $? ;;
    tick) do_tick ;;
    next) [ -f "$NEXT_FILE" ] && cat "$NEXT_FILE" ;;
    *) echo "usage: kept.sh keep|unkeep|toggle|confirm|pin|menu|asking WIN [--client C] [--print] [--no-ask] | tick | next" >&2
       exit 2 ;;
esac
exit 0
