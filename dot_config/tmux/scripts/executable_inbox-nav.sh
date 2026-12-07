#!/usr/bin/env bash
# inbox-nav.sh — where the keys go in the sidebar's INBOX view (@sidebar_view
# inbox, ⌥V; docs/nav.md "Keys in the inbox view"). The inbox lists every
# space's agents in one list by state, so the keys that walk or leave a tab
# follow THAT list there, not one space's window order. In the by-space view
# nothing here runs: every caller asks first (inbox-view-lib.sh's
# inbox_view, or the same rule as a format in spaces.conf) and keeps today's
# behaviour otherwise.
#
#   inbox-nav.sh land [--client CLIENT] [--skip "<window_id>..."] <window_id>...
#       (--skip: tabs closing later, landed on by nobody, whose clients this
#       call leaves where they are)
#       Before those tabs close or park (closed-tabs.sh close --ask-space /
#       close-family --ask-space, stash.sh's park, snooze and range close,
#       settle.sh with nothing returned): every client ON one of them moves
#       first, so tmux never picks its landing (the session's last window,
#       often its home). A client on any other tab is never moved. CLIENT
#       (the one that pressed the key) goes first; each client's window is
#       read again right before it moves (landing one client can move
#       another on the same session off the tab already). Prints one line
#       per client moved, "client US from US to", for `unland`. The
#       landing, per client:
#         1. the tab it was on before this one: nav.sh's double-tap target
#            (`nav.sh last --skip <the windows> --quiet`: <prev>, else back's
#            end, skipping dead, hidden and closing tabs), moved there and
#            recorded as ONE ordinary move;
#         2. no usable history: the next row after the closing tab in the
#            sidebar's own list (`agent-ui order`), skipping the closing
#            ones; else the row before it;
#         3. neither (the tab is no row: a folded subagent; no agent-ui):
#            left to tmux, as in the by-space view.
#       Exit 0: the inbox view, every client on those tabs landed (or none
#       was on them); 1: the inbox view, but a client could not be landed
#       (3. above); 2: not the inbox view, nothing done.
#   inbox-nav.sh unland LANDINGS
#       `land`'s lines: a client landed off a tab that then stayed on its
#       bar (the close or park was refused, or failed) goes back to it, if
#       it is still where it was landed. Callers run it after their kills.
#   inbox-nav.sh step next|prev <client>
#       ⌥L / ⌥H: the next / previous row of `agent-ui order` from the
#       client's window, wrapping at the ends, switching space as needed. A
#       window that is no row (a home, a parked or folded tab) starts from the
#       first / last row. ONE agent-ui call per press. Nothing listed: a
#       toast.
#   inbox-nav.sh pick <client> <window_id>...
#       print the window step 2 would land the client on (tests), nothing
#       moved.
#
# Always exits 0 for step (run-shell would show anything else in the pane).
# Toasts go through notify.sh (the server's @notify_sh), never display-message.
#
# Environment (tests): NAV_SH (nav.sh; default beside this one, else
# ~/.config/tmux/scripts), INBOX_AGENT_UI (agent-ui; default the server's
# @space_agent_ui, else ~/.local/bin/agent-ui), NOTIFY_SH, INBOX_NAV_TMUX (in
# place of tmux; it reaches $TMUX's server).

set -uo pipefail

case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *) unset LC_ALL; export LC_CTYPE=en_US.UTF-8 ;;
esac

US=$'\x1f'
TMUX_BIN="${INBOX_NAV_TMUX:-tmux}"
t() { "$TMUX_BIN" "$@"; }
HIDDEN='#{?#{||:#{@space_hidden},#{m:* #{session_name} *, #{@space_hidden_sessions} }},1,0}'

HERE="${BASH_SOURCE[0]%/*}"
[ "$HERE" = "${BASH_SOURCE[0]}" ] && HERE=.
sibling() {
    local f
    for f in "$HERE/$1" "$HERE/executable_$1" "$HOME/.config/tmux/scripts/$1"; do
        [ -f "$f" ] && { printf '%s\n' "$f"; return; }
    done
    printf '%s\n' "$HOME/.config/tmux/scripts/$1"
}
NAV_SH="${NAV_SH:-$(sibling nav.sh)}"
LIB="$(sibling inbox-view-lib.sh)"
# shellcheck source=inbox-view-lib.sh
. "$LIB" 2>/dev/null || inbox_view_is() { [ "${1:-}" = inbox ]; }

# The server's view, agent-ui, notify.sh and its clients, in ONE tmux call:
# VIEW, AGENT_UI, NOTIFY_WORDS, and CLIENTS = "name US tty US window_id US
# session_id US hidden" lines.
VIEW="" AGENT_UI="" NOTIFY_WORDS="" CLIENTS=""
read_server() {
    local out
    out=$(t display-message -p "#{@sidebar_view}${US}#{@space_agent_ui}${US}#{@notify_sh}" \; \
            list-clients -F "#{client_name}${US}#{client_tty}${US}#{window_id}${US}#{session_id}${US}${HIDDEN}" 2>/dev/null) || return 1
    IFS="$US" read -r VIEW AGENT_UI NOTIFY_WORDS <<<"${out%%$'\n'*}"
    CLIENTS="${out#*$'\n'}"
    [ "$CLIENTS" = "$out" ] && CLIENTS=""
    AGENT_UI="${INBOX_AGENT_UI:-${AGENT_UI:-$HOME/.local/bin/agent-ui}}"
    return 0
}

say() {
    local client="$1" kind="$2" text="${3//\#/##}"
    local n="${NOTIFY_SH:-$NOTIFY_WORDS}"
    [ -n "$n" ] || n="$HOME/.config/tmux/scripts/notify.sh"
    local -a cmd
    read -ra cmd <<<"$n"
    if [ -x "${cmd[0]}" ] || { [ "${#cmd[@]}" -gt 1 ] && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
        "${cmd[@]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    elif [ -f "${cmd[0]}" ]; then
        zsh -f "${cmd[0]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    fi
    return 0
}

# order TTY: the sidebar's rows for that client, one window id a line.
# Capped (perl's alarm, the repo's idiom; INBOX_ORDER_CAP seconds, default
# 1): a hung agent-ui prints nothing, so the landing falls through to tmux's
# own and a key press does nothing, rather than hold a close.
order() {
    [ -x "$AGENT_UI" ] || return 1
    /usr/bin/perl -e 'alarm shift; exec @ARGV' "${INBOX_ORDER_CAP:-1}" "$AGENT_UI" order --client "$1" 2>/dev/null
}

# where_now NAME: sets HERE_TTY HERE_WIN HERE_SID HERE_HIDDEN for that client
# as it is NOW (one tmux call); status 1 when it is not attached.
where_now() {
    local line
    line=$(t list-clients -F "#{client_name}${US}#{client_tty}${US}#{window_id}${US}#{session_id}${US}${HIDDEN}" 2>/dev/null |
           awk -F "$US" -v c="$1" '$1 == c { print; exit }')
    [ -n "$line" ] || return 1
    IFS="$US" read -r _ HERE_TTY HERE_WIN HERE_SID HERE_HIDDEN <<<"$line"
}

# go CLIENT CLIENT_SESSION_ID WINDOW_ID: the client onto that window, select
# first, then switch (nav.sh's order), the switch only across sessions: ONE
# tmux call, so the hooks record one ordinary move.
go() {
    t select-window -t "$3" \; \
        if-shell -F -t "$3" "#{!=:#{session_id},$2}" "switch-client -c '$1' -t '$3'" 2>/dev/null
}

# fallback_row ROWS CUR SKIP: the row after CUR not in SKIP (" @1 @2 "),
# else the closest one before it; nothing when CUR is no row.
fallback_row() {
    awk -v cur="$2" -v skip="$3" '
        { row[NR] = $0; if ($0 == cur) at = NR }
        END {
            if (!at) exit
            for (i = at + 1; i <= NR; i++) if (index(skip, " " row[i] " ") == 0) { print row[i]; exit }
            for (i = at - 1; i >= 1; i--) if (index(skip, " " row[i] " ") == 0) { print row[i]; exit }
        }' <<<"$1"
}

# land_client NAME TTY WINDOW SESSION SKIP: rules 1-3 (header). 0 landed.
land_client() {
    local name="$1" tty="$2" win="$3" sid="$4" skip="$5" rc row
    bash "$NAV_SH" last "$name" --skip "$skip" --quiet </dev/null >/dev/null 2>&1; rc=$?
    [ "$rc" -eq 0 ] && return 0
    row=$(fallback_row "$(order "$tty")" "$win" " $skip ")
    [ -n "$row" ] || return 1
    go "$name" "$sid" "$row" && return 0
    return 1
}

do_land() {
    local first="" also=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --client) first="${2:-}"; shift; [ $# -gt 0 ] && shift ;;
            --skip) also="${2:-}"; shift; [ $# -gt 0 ] && shift ;;
            *) break ;;
        esac
    done
    [ $# -gt 0 ] || { echo "usage: inbox-nav.sh land [--client CLIENT] [--skip \"<window_id>...\"] <window_id>..." >&2; exit 2; }
    # Clients on the given windows move; the landing avoids them and the
    # --skip ones (closing later: stash.sh lands one window at a time).
    local wins=" $* " skip="$* $also" name names="" status=0 from
    read_server || exit 2
    inbox_view_is "$VIEW" || exit 2
    # The pressing client first, then the others in tmux's order.
    [ -n "$first" ] && names="$first"
    while IFS="$US" read -r name _; do
        [ -n "$name" ] && [ "$name" != "$first" ] && names="$names${names:+$'\n'}$name"
    done <<<"$CLIENTS"
    while IFS= read -r name; do
        [ -n "$name" ] || continue
        # Where it is NOW, not where the one listing saw it: landing another
        # client on the same session moves this one too (one current window
        # per session), so it may be off the closing tabs already.
        where_now "$name" || continue
        [ "$HERE_HIDDEN" != 1 ] || continue
        case "$wins" in *" $HERE_WIN "*) ;; *) continue ;; esac
        from="$HERE_WIN"
        if land_client "$name" "$HERE_TTY" "$HERE_WIN" "$HERE_SID" "$skip" && where_now "$name"; then
            # What `unland` needs to put it back should the tab survive.
            printf '%s%s%s%s%s\n' "$name" "$US" "$from" "$US" "$HERE_WIN"
        else
            status=1
        fi
    done <<<"$names"
    exit "$status"
}

# unland LANDINGS: `land`'s output lines ("client US from US to"); each
# client whose FROM tab is still on a bar (alive, not in a hidden session:
# the close or park was refused, or failed) and that is still where it was
# landed goes back to it, one ordinary move. A client that moved on since,
# or a tab that is gone or parked, is left alone.
do_unland() {
    local name from to info alive hid
    while IFS="$US" read -r name from to; do
        [ -n "$name" ] && [ -n "$from" ] || continue
        info=$(t display-message -p -t "$from" "#{window_id}${US}${HIDDEN}${US}#{session_id}" 2>/dev/null)
        IFS="$US" read -r alive hid _ <<<"$info"
        [ "$alive" = "$from" ] && [ "$hid" = 0 ] || continue
        where_now "$name" || continue
        [ "$HERE_WIN" = "$to" ] || continue
        go "$name" "$HERE_SID" "$from"
    done <<<"${1:-}"
    exit 0
}

do_pick() {
    local client="${1:-}"
    [ -n "$client" ] && [ $# -ge 2 ] || { echo "usage: inbox-nav.sh pick <client> <window_id>..." >&2; exit 2; }
    shift
    local skip="$*" name tty win sid hidden
    read_server || exit 1
    while IFS="$US" read -r name tty win sid hidden; do
        [ "$name" = "$client" ] || continue
        fallback_row "$(order "$tty")" "$win" " $skip "
        exit 0
    done <<<"$CLIENTS"
    exit 1
}

do_step() {
    local dir="${1:-}" client="${2:-}"
    case "$dir" in next | prev) ;; *) echo "usage: inbox-nav.sh step next|prev <client>" >&2; exit 2 ;; esac
    [ -n "$client" ] || { echo "usage: inbox-nav.sh step next|prev <client>" >&2; exit 2; }
    local name tty win sid hidden me="" rows target
    read_server || exit 0
    while IFS="$US" read -r name tty win sid hidden; do
        [ "$name" = "$client" ] && { me=1; break; }
    done <<<"$CLIENTS"
    [ -n "$me" ] || exit 0                       # not attached: nobody to move
    if [ ! -x "$AGENT_UI" ]; then
        say "$client" warn "inbox: agent-ui is not installed"
        exit 0
    fi
    rows=$(order "$tty")
    if [ -z "$rows" ]; then
        say "$client" info "inbox: nothing listed"
        exit 0
    fi
    target=$(awk -v cur="$win" -v dir="$dir" '
        { row[NR] = $0; if ($0 == cur) at = NR }
        END {
            if (dir == "next") i = at ? (at % NR) + 1 : 1
            else i = at ? ((at + NR - 2) % NR) + 1 : NR
            print row[i]
        }' <<<"$rows")
    if [ -z "$target" ] || [ "$target" = "$win" ]; then
        say "$client" info "inbox: the only row"
        exit 0
    fi
    go "$client" "$sid" "$target"
    exit 0
}

mode="${1:-}"
[ $# -gt 0 ] && shift
case "$mode" in
    land) do_land "$@" ;;
    unland) do_unland "$@" ;;
    step) do_step "$@" ;;
    pick) do_pick "$@" ;;
    *) echo "usage: inbox-nav.sh land [--client CLIENT] <window_id>... | unland LANDINGS | step next|prev <client> | pick <client> <window_id>..." >&2
       exit 2 ;;
esac
exit 0
