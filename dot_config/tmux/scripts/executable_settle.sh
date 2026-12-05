#!/usr/bin/env bash
# settle.sh — the inbox's two jump keys (spaces.conf's `jump` table; the
# merged inbox plan, 2026-12-04):
#
#   settle.sh settle --client CLIENT [--window WINDOW_ID]
#       ⌥W -: SETTLE the tab: an agent that is done with (idle, done or
#       failed, nothing of its own still out) closes into the ⌘Z backlog
#       through closed-tabs.sh's own close (close-family: with idle subagents
#       under it they go too, as one ⌘Z group; with none it is a plain
#       close) and a toast says `settled <title> · ⌘Z undoes`. The client
#       moves on FIRST, while still on the tab: to the next returned tab
#       (below), then the tab it just left is closed, so a close that takes a
#       while never pulls the client back from wherever Mack went meanwhile.
#       Nothing returned: closed in place, and tmux lands the client. The
#       state is read again right before the close, so an agent that just
#       took a message is not killed mid-turn. WINDOW_ID defaults to the
#       client's current window (the binding passes #{window_id}).
#   settle.sh next --client CLIENT
#       ⌥W .: jump to the next RETURNED agent, one that finished and has not
#       been looked at (state `done`), oldest first: the `done` rows of
#       `agent-jump.sh list`, in its order (no workflow out, not paused, never
#       a delegated child), the client's own window skipped. failed and
#       needs-input have their own keys (⌥S, prefix d). The move is
#       agent-jump.sh's `jump` (select, then switch, one command list; the
#       ⌥S chain is recorded, so prefix D comes back), which also handles a
#       tab in another space. None: a toast `nothing returned`.
#   settle.sh pick [--except WINDOW_ID]
#       print "<window_id>\t<session>" of the next returned tab, or nothing
#       (what `next` would jump to; for tests and other callers).
#
# Settle REFUSES, with a toast `settle: <why>` and nothing changed:
#   not a space          the tab is in a hidden session (stash, agents, ...)
#   home                 a space's home window (prefix Q closes the space)
#   not an agent tab     no @agent_state: a shell (closed the usual way, ⌘W)
#   needs you            needs-input / needs-permission: answer it first
#   paused               @agent_paused set, or state `paused` (prefix P resumes)
#   still working        running or anything else not finished; or, whatever
#                        the state says, work still out: @agent_workflow (a
#                        workflow / background subagent), @agent_cua (driving
#                        an app), @agent_pending (still starting)
#   pinned               @agent_pinned (prefix t unpins)
#   has running children a live subagent under it is busy. Decided from the
#                        LIVE family, never the derived @agent_kids /
#                        @agent_kids_sub (they lag): every window linked under
#                        this one, at any depth, in its session, the way
#                        closed-tabs.sh family_rows walks it (parent =
#                        @agent_child, else @agent_parent unless
#                        @agent_kid_orphan), which is exactly what
#                        close-family would close. Busy = closed-tabs' rule
#                        (running, paused, needs-*, @agent_pending) plus any
#                        state other than idle/done/failed/none, and the
#                        @agent_workflow / @agent_cua / @agent_paused flags.
#   split tab            more than one pane: a close takes one pane, so it
#                        would not settle the tab (close it the usual way)
# If the tab turned busy between the first read and the close (re-read right
# before it), the close is skipped and the toast says why, `… · not closed`.
#
# Always exits 0 and prints nothing for settle / next: run-shell shows a
# nonzero exit or any output in the pane's view mode; everything is said
# through notify.sh (never tmux display-message).
#
# Environment (tests): CLOSED_TABS_SH, AGENT_JUMP_SH (the scripts; default
# beside this one, else ~/.config/tmux/scripts), NOTIFY_SH (default: the
# server's @notify_sh), AGENT_FOCUS_NOTICE (the sidebar notice; set but empty:
# none), SETTLE_TMUX_BIN (in place of tmux).

set -uo pipefail

# A UTF-8 locale (agent-jump.sh's reason: a non-UTF-8 tmux client prints the
# US separator as `_`, and every split below would fail).
case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *)
        [ -n "${LC_ALL:-}" ] && export LC_COLLATE="$LC_ALL" LC_NUMERIC="$LC_ALL"
        unset LC_ALL; export LC_CTYPE=en_US.UTF-8 ;;
esac

US=$'\x1f'
TMUX_BIN="${SETTLE_TMUX_BIN:-tmux}"
t() { "$TMUX_BIN" "$@"; }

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
AGENT_JUMP_SH="${AGENT_JUMP_SH:-$(sibling agent-jump)}"

mode="${1:-}"
[ $# -gt 0 ] && shift
client="" win="" except=""
while [ $# -gt 0 ]; do
    case "$1" in
        --client) client="${2:-}"; shift 2 || break ;;
        --window) win="${2:-}"; shift 2 || break ;;
        --except) except="${2:-}"; shift 2 || break ;;
        *) echo "settle.sh: unknown argument $1" >&2; exit 2 ;;
    esac
done

# notify_sh: the command words, read from the server with the rest (one
# call), unless NOTIFY_SH says. Set by settle's / next's first read.
notify_words=""
say() {
    local kind="$1"; shift
    local text="${*//\#/##}"           # notify.sh expands formats: show a # as itself
    local n="${NOTIFY_SH:-$notify_words}"
    [ -n "$n" ] || n="$HOME/.config/tmux/scripts/notify.sh"
    local -a cmd
    read -ra cmd <<<"$n"
    if [ -x "${cmd[0]}" ] || { [ "${#cmd[@]}" -gt 1 ] && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
        "${cmd[@]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    elif [ -f "${cmd[0]}" ]; then
        zsh -f "${cmd[0]}" ${client:+-c "$client"} -k "$kind" -- "$text" </dev/null >/dev/null 2>&1
    else
        t display-message ${client:+-c "$client"} -- "$text" 2>/dev/null
    fi
    return 0
}

notice() {
    local name="${AGENT_FOCUS_NOTICE-com.mackhaymond.tmux.focus}"
    [ -n "$name" ] || return 0
    command -v notifyutil >/dev/null 2>&1 || return 0
    ( notifyutil -p "$name" </dev/null >/dev/null 2>&1 & )
}

# client_where: sets cur_win (the client's window) and notify_words; status 1
# when the client is not attached. One tmux call.
client_where() {
    local line
    line=$(t list-clients -F "#{client_name}${US}#{window_id}${US}#{@notify_sh}" 2>/dev/null |
           awk -F "$US" -v c="$client" '$1 == c { print; exit }')
    [ -n "$line" ] || return 1
    IFS="$US" read -r _ cur_win notify_words <<<"$line"
}

# pick_returned EXCEPT…: "<win>\t<session>" of the first `done` row of
# agent-jump.sh list whose window is none of EXCEPT. One tmux call (list's).
pick_returned() {
    bash "$AGENT_JUMP_SH" list 2>/dev/null |
        awk -F '\t' -v ex=" $* " '$4 == "done" && index(ex, " " $1 " ") == 0 { print $1 "\t" $2; exit }'
}

# go_next EXCEPT…: jump the client to the next returned tab. Status 1: none.
# A row whose window went between the list and the jump (agent-jump exit 3)
# is skipped once, by listing again.
go_next() {
    local tries=0 row nwin nsess rc skip="$*"
    while [ $tries -lt 2 ]; do
        row=$(pick_returned $skip)
        [ -n "$row" ] || return 1
        IFS=$'\t' read -r nwin nsess <<<"$row"
        bash "$AGENT_JUMP_SH" jump "$client" "$nwin" "$nsess" </dev/null >/dev/null 2>&1; rc=$?
        [ "$rc" -eq 3 ] || return 0       # 0 landed; 4 refused, 5 detached: said (or nobody to tell)
        skip="$skip $nwin"
        tries=$((tries + 1))
    done
    return 0
}

do_next() {
    [ -n "$client" ] || { echo "usage: settle.sh next --client CLIENT" >&2; exit 2; }
    client_where || exit 0                       # not attached: nobody to tell
    go_next "$cur_win" || say info "nothing returned"
    notice
}

# The window's own state and work-out flags, in this order (own_why's args).
SELF_FMT="#{@agent_state}${US}#{@agent_workflow}${US}#{@agent_cua}${US}#{@agent_paused}${US}#{?#{@agent_pending},1,}"

# own_why STATE WORKFLOW CUA PAUSED PENDING: why this agent cannot be settled
# on its own account (empty: it can).
own_why() {
    case "$1" in
        idle|done|failed) ;;
        "") echo "not an agent tab"; return ;;
        needs-*) echo "needs you"; return ;;
        paused) echo "paused"; return ;;
        *) echo "still working"; return ;;
    esac
    if [ -n "$4" ]; then echo "paused"
    elif [ -n "$2" ] || [ -n "$3" ] || [ -n "$5" ]; then echo "still working"
    fi
}

# kids_busy WIN: status 0 when a live subagent under WIN is busy. ONE
# list-windows -a; the family is walked as closed-tabs.sh family_rows walks it
# (a window's parent: @agent_child, else @agent_parent unless
# @agent_kid_orphan; its first row decides; children only in the root's
# session; at most 32 deep), so it judges exactly what close-family closes.
# Busy: family_rows' own rule (running, paused, needs-*, @agent_pending), any
# other state but idle/done/failed/none, and @agent_workflow / @agent_cua /
# @agent_paused.
kids_busy() {
    t list-windows -a -F "#{window_id}${US}#{@agent_child}${US}#{@agent_parent}${US}#{@agent_kid_orphan}${US}#{session_id}${US}#{@agent_state}${US}#{?#{@agent_pending},1,}${US}#{@agent_workflow}${US}#{@agent_cua}${US}#{@agent_paused}" 2>/dev/null |
        awk -F "$US" -v r="$1" '
            !($1 in seen) {
                seen[$1] = 1; sess[$1] = $5
                st = $6
                busy[$1] = (st != "" && st != "idle" && st != "done" && st != "failed") || $7 == "1" || $8 != "" || $9 != "" || $10 != ""
                p = $2; if (p == "" && $4 == "") p = $3
                if (p != "" && p != $1) { nk[p]++; kid[p, nk[p]] = $1 }
            }
            END {
                if (!(r in seen)) exit 1
                sp = 1; stk[1] = r; dep[1] = 0; done[r] = 1
                while (sp > 0) {
                    w = stk[sp]; d = dep[sp]; sp--
                    if (w != r && busy[w]) exit 0
                    if (d >= 32) continue
                    for (k = 1; k <= nk[w]; k++) {
                        c = kid[w, k]
                        if (!(c in done) && sess[c] == sess[r]) { done[c] = 1; stk[++sp] = c; dep[sp] = d + 1 }
                    }
                }
                exit 1
            }'
}

do_settle() {
    [ -n "$client" ] || { echo "usage: settle.sh settle --client CLIENT [--window WINDOW_ID]" >&2; exit 2; }
    if [ -z "$win" ]; then
        client_where || exit 0
        win="$cur_win"
    fi
    local info wid hidden home state wf cua paused pending pinned panes pane label
    info=$(t display-message -p -t "$win" "#{window_id}${US}#{@space_hidden}${US}#{@space_home}${US}${SELF_FMT}${US}#{@agent_pinned}${US}#{window_panes}${US}#{pane_id}${US}#{@notify_sh}${US}#{?#{n:#{@agent_summary}},#{@agent_summary},#{window_name}}" 2>/dev/null)
    IFS="$US" read -r wid hidden home state wf cua paused pending pinned panes pane notify_words label <<<"$info"
    # display-message against a dead target can succeed with an empty expansion.
    if [ -z "$wid" ] || [ "$wid" != "$win" ]; then
        say warn "settle: that tab is gone"; exit 0
    fi
    local why=""
    if [ "$hidden" = 1 ]; then why="not a space"
    elif [ -n "$home" ]; then why="home"
    elif [ -z "$state" ]; then why="not an agent tab"
    else
        why=$(own_why "$state" "$wf" "$cua" "$paused" "$pending")
        if [ -z "$why" ]; then
            if [ -n "$pinned" ]; then why="pinned"
            elif kids_busy "$wid"; then why="has running children"
            elif [[ "$panes" =~ ^[0-9]+$ ]] && [ "$panes" -gt 1 ]; then why="split tab · close it the usual way"
            fi
        fi
    fi
    if [ -n "$why" ]; then
        say warn "settle: $why"
        exit 0
    fi

    # Move on FIRST, while the client is still here, then close the tab it
    # left: the close takes a while (snapshot, session lookup), and a jump
    # after it could pull the client back from wherever Mack went meanwhile.
    # Nothing returned: close in place and tmux lands the client.
    local moved=0
    go_next "$wid" && moved=1

    # The last look: an idle agent that just took a message (or a workflow,
    # an app drive, a pause) is not killed mid-turn.
    local again
    IFS="$US" read -r again state wf cua paused pending <<<"$(t display-message -p -t "$wid" "#{window_id}${US}${SELF_FMT}" 2>/dev/null)"
    if [ "$again" != "$wid" ]; then
        say warn "settle: that tab is gone"; exit 0
    fi
    why=$(own_why "$state" "$wf" "$cua" "$paused" "$pending")
    [ -z "$why" ] && kids_busy "$wid" && why="has running children"
    if [ -n "$why" ]; then
        say warn "settle: $why · not closed"
        exit 0
    fi

    bash "$CLOSED_TABS_SH" close-family "$pane" </dev/null >/dev/null 2>&1
    if [ -n "$(t display-message -p -t "$wid" '#{window_id}' 2>/dev/null)" ]; then
        if [ "$moved" = 1 ]; then say error "settle: couldn't close $label · it is still open"
        else say error "settle: couldn't close $label"
        fi
        exit 0
    fi
    say ok "settled $label · ⌘Z undoes"
    notice
}

case "$mode" in
    settle) do_settle ;;
    next) do_next ;;
    pick) pick_returned $except ;;
    *) echo "usage: settle.sh settle --client CLIENT [--window WINDOW_ID] | next --client CLIENT | pick [--except WINDOW_ID]" >&2
       exit 2 ;;
esac
exit 0
