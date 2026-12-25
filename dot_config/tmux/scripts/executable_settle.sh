#!/usr/bin/env bash
# settle.sh — the inbox's two jump keys (spaces.conf's `jump` table; the
# merged inbox plan, 2026-12-04):
#
#   settle.sh settle --client CLIENT [--window WINDOW_ID] [--let-go] [--anyway]
#       ⌥W -: SETTLE the tab: an agent that is done with (idle, done or
#       failed, nothing of its own still out), or a SHELL (below), closes
#       into the ⌘Z backlog
#       through closed-tabs.sh's own close (close-family: with idle subagents
#       under it they go too, as one ⌘Z group; with none it is a plain
#       close) and a toast says `settled <title> · ⌘Z undoes` (an agent never
#       asked anything: `closed <title> · never used, not kept`). The client
#       moves on FIRST, while still on the tab: to the next returned tab
#       (below), then the tab it just left is closed, so a close that takes a
#       while never pulls the client back from wherever Mack went meanwhile.
#       Nothing returned: closed in place, and tmux lands the client (in
#       the INBOX view the client lands first, as a hand close does there:
#       the tab it came from, else the next row; inbox-nav.sh land). The
#       state is read again right before the close, so an agent that just
#       took a message is not killed mid-turn. WINDOW_ID defaults to the
#       client's current window (the binding passes #{window_id}).
#   settle.sh settle --stay --window WINDOW_ID [--let-go] [--check]
#       An agent's own tab, settled because Mack told it to (~/.local/bin/
#       agent-tab). The same checks and close, but no client is moved on to a
#       returned tab (he may be anywhere) and no menu asks: what would ask is
#       refused, a kept tab unless --let-go. Unsent text in it, or in a
#       subagent tab closing with it, refuses too (here he did not press the
#       key himself). --check only asks: status 3 and the reason on stdout
#       when it would refuse, silent and 0 when not.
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
#   not an agent tab     agent-status has no record of a tab that carries
#                        @agent_state (a shell is not this: below)
#   has running children agent-status's `family_busy`: a subagent under it,
#                        at any depth, in its session (what close-family
#                        closes), is working, asking, paused or starting
#   <safe_to_close why>  agent-status's `safe_to_close` is false: "needs
#                        you", "still working: ...", "paused: prefix P
#                        resumes it", "rate-limited: ...", "just started"
#   agent-status unavailable   the binary is missing or failed: never a guess
#   pinned · prefix t unpins   @agent_pinned (pins are permanent on purpose)
#   split tab            more than one pane: a close takes one pane, so it
#                        would not settle the tab (close it the usual way)
# Both verdicts come from ONE `agent-status batch` (contract §3, §4).
# If the tab turned busy between the first read and the close (re-read right
# before it), the close is skipped and the toast says why, `… · not closed`.
#
# A KEPT tab (@agent_kept, kept.sh) that passes every check above ASKS
# instead of refusing (Mack, 2026-12-10: "how am I supposed to settle a kept
# tab if it won't let me?"): a menu on the client, "Kept: <title>", with
#   s  Let it go and settle   settle.sh again with --let-go
#   k  Keep it                nothing changes (Escape too)
# --let-go runs every check again (the menu may sit open a while) and only
# once the last look before the close passes lets the keep go, through
# kept.sh's own `unkeep` (pins.json sync, the notice, tick-next; its toast
# silenced by --print), so a refused settle never drops the keep. Only
# Mack's key in that menu passes --let-go. The menu cannot open (the client
# is gone): `settle: kept · prefix T lets it go`. (agent-tab passes --let-go
# too: Mack told that very tab to settle.)
#
# A SHELL settles too (Mack, 2026-12-12: "same settle keys should apply to
# shells as well"): a tab of a space with no @agent_state and no agent-status
# record, not a home, one pane. At its prompt (pane_current_command is a
# shell, and that shell itself holds the terminal: a running script shows
# as bash too) it closes like a done agent: same backlog, same move to the next
# returned tab, same toast. With a command in the foreground (nvim, a dev
# server, an agent still starting) it ASKS, as a kept tab does: a menu
# "Running: <command>", with
#   s  Settle anyway          settle.sh again with --anyway
#   k  Keep it                nothing changes (Escape too)
# and the menu unable to open: `settle: running <command> · ⌘W closes it`.
# The last look reads the command again: one started meanwhile is not killed
# without --anyway (`… · not closed`). A tab that still has subagent tabs
# linked under it (an agent that just exited) is refused: `settle: has
# subagent tabs · close it the usual way`.
#
# Always exits 0 and prints nothing for settle / next: run-shell shows a
# nonzero exit or any output in the pane's view mode; everything is said
# through notify.sh (never tmux display-message).
#
# Environment (tests): CLOSED_TABS_SH, AGENT_JUMP_SH, KEPT_SH (the scripts;
# default beside this one, else ~/.config/tmux/scripts), NOTIFY_SH (default: the
# server's @notify_sh), AGENT_FOCUS_NOTICE (the sidebar notice; set but empty:
# none), SETTLE_TMUX_BIN (in place of tmux), AGENT_STATUS_BIN (default
# ~/.local/bin/agent-status; it talks to $TMUX's server). kept.sh's own
# (KEPT_TMUX_BIN, KEPT_AGENT_UI, AGENT_UI_PINS, AGENT_STATE_NOTICE) pass
# through to it; with SETTLE_TMUX_BIN set and KEPT_TMUX_BIN not, kept.sh
# gets SETTLE_TMUX_BIN. The kept menu's item carries all of these into its
# run-shell.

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
SELF="$(cd "$HERE" && pwd)/${BASH_SOURCE[0]##*/}"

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
STASH_SH="${STASH_SH:-$(sibling stash)}"
AGENT_JUMP_SH="${AGENT_JUMP_SH:-$(sibling agent-jump)}"
KEPT_SH="${KEPT_SH:-$(sibling kept)}"
# inbox_view / inbox_land (the INBOX view's landing, below).
INBOX_LIB="$HERE/inbox-view-lib.sh"
[ -r "$INBOX_LIB" ] || INBOX_LIB="$HOME/.config/tmux/scripts/inbox-view-lib.sh"
# shellcheck source=inbox-view-lib.sh
. "$INBOX_LIB" 2>/dev/null || { inbox_view() { return 1; }; inbox_land() { return 2; }; inbox_unland() { return 0; }; }
INBOX_VIEW_TMUX="$TMUX_BIN"
# "parking…" on the tab's row while this works on it (tab-busy-lib.sh: the
# rules). Without the lib every action works, unmarked.
BUSY_LIB="$HERE/tab-busy-lib.sh"
[ -r "$BUSY_LIB" ] || BUSY_LIB="$HOME/.config/tmux/scripts/tab-busy-lib.sh"
# shellcheck source=tab-busy-lib.sh
. "$BUSY_LIB" 2>/dev/null || { busy_mark() { return 0; }; busy_clear() { return 0; }; }
BUSY_TMUX="$TMUX_BIN"

mode="${1:-}"
[ $# -gt 0 ] && shift
client="" win="" except="" let_go=0 anyway=0 stay=0 check=0
while [ $# -gt 0 ]; do
    case "$1" in
        --client) client="${2:-}"; shift 2 || break ;;
        --window) win="${2:-}"; shift 2 || break ;;
        --except) except="${2:-}"; shift 2 || break ;;
        --let-go) let_go=1; shift ;;
        --anyway) anyway=1; shift ;;
        --stay) stay=1; shift ;;
        --check) check=1; shift ;;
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
    return 1                              # every row tried went away: no move
}

do_next() {
    [ -n "$client" ] || { echo "usage: settle.sh next --client CLIENT" >&2; exit 2; }
    client_where || exit 0                       # not attached: nobody to tell
    go_next "$cur_win" || say info "nothing returned"
    notice
}

# status_why WIN: why agent-status says WIN cannot be settled (empty: it
# can). ONE batch: show (empty = no record), family_busy, safe_to_close.
status_why() {
    local out show fam safe
    out=$("${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}" batch 2>/dev/null <<<"$1 show
$1 family_busy
$1 safe_to_close") || { echo "agent-status unavailable"; return; }
    # Lines are CODE TAB VALUE TAB WHY; VALUE may be empty (tab is IFS
    # whitespace, so no `read` split).
    { read -r show; read -r fam; read -r safe; } <<<"$out"
    case "${show%%$'\t'*} ${fam%%$'\t'*} ${safe%%$'\t'*}" in
        [01]" "[01]" "[01]) ;;
        *) echo "agent-status unavailable"; return ;;
    esac
    show="${show#*$'\t'}"
    if [ -z "${show%%$'\t'*}" ]; then echo "not an agent tab"
    elif [ "${fam%%$'\t'*}" = 0 ]; then echo "has running children"
    elif [ "${safe%%$'\t'*}" = 1 ]; then echo "${safe##*$'\t'}"
    fi
}

# family_ids WIN: WIN and the subagent tabs that close with it.
family_ids() {
    printf '%s\n' "$1"
    bash "$CLOSED_TABS_SH" family "$1" 2>/dev/null </dev/null | awk -F '\t' -v w="$1" '$1 ~ /^@[0-9]+$/ && $1 != w { print $1 }'
}
# unsent WIN: why the composers of that family say no (empty: none does).
unsent() {
    local out
    # shellcheck disable=SC2046  # window ids: no spaces, no globs
    out=$(bash "$STASH_SH" composer $(family_ids "$1") 2>/dev/null </dev/null) && return 0
    printf '%s\n' "${out:-can't read the agent's composer}"
}

# sq: one shell word; tq: one double-quoted tmux word (kept.sh's own).
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
tq() {
    local s="$1"
    s="${s//\\/\\\\}"; s="${s//\"/\\\"}"; s="${s//\$/\\\$}"
    printf '"%s"' "$s"
}

# reenter: this copy again, with the overrides a run-shell would not have.
reenter() {
    local p="env" v set val
    for v in SETTLE_TMUX_BIN KEPT_TMUX_BIN KEPT_AGENT_UI KEPT_SH CLOSED_TABS_SH AGENT_JUMP_SH \
             AGENT_STATUS_BIN NOTIFY_SH AGENT_FOCUS_NOTICE AGENT_STATE_NOTICE AGENT_UI_PINS XDG_STATE_HOME; do
        eval "set=\${$v+x}"
        if [ -n "$set" ]; then eval "val=\$$v"; p="$p $v=$(sq "$val")"; fi
    done
    printf '%s bash %s' "$p" "$(sq "$SELF")"
}

# ask_menu WIN TITLE ITEM FLAG: ask on the client (kept.sh's menu style);
# `s` (ITEM) runs settle again with FLAG added to the ones this run has,
# `k` Keep it / Escape changes nothing. Status 1: the menu could not open.
ask_menu() {
    local cmd title flags="$4"
    [ "$let_go" = 1 ] && flags="$flags --let-go"
    [ "$anyway" = 1 ] && flags="$flags --anyway"
    cmd="run-shell -b $(tq "$(reenter) settle --client $(sq "$client") --window $(sq "$1") $flags >/dev/null 2>&1 || true")"
    title="#[align=centre] ${2//#/##} "
    t display-menu -c "$client" -b rounded -s 'bg=#1e1e2e,fg=#cdd6f4' -S 'fg=#fab387' \
        -H 'bg=#45475a,fg=#cdd6f4,bold' -T "$title" -x C -y C \
        "$3" s "$cmd" \
        "Keep it" k "" 2>/dev/null
}

# shell_busy PANE_PID CMD: what a shell tab has in its foreground, or nothing
# when it waits at its prompt: the pane's command is a shell by name AND the
# pane's own process holds the terminal (its process group is the foreground
# one). The name alone is not enough: a running `./deploy.sh` or a nested
# shell shows as bash / zsh too. ps unable to say: taken as busy.
shell_busy() {
    local tp="" pg=""
    case "${2#-}" in
        zsh | bash | sh | fish | dash | ksh | tcsh | csh | nu) ;;
        *) printf '%s\n' "${2:-something}"; return ;;
    esac
    read -r tp pg <<<"$(ps -o tpgid=,pgid= -p "$1" 2>/dev/null)"
    [ -n "$tp" ] && [ "$tp" = "$pg" ] || printf '%s\n' "$2"
}

# shell_kids WIN: status 0 when another tab is linked under WIN (an agent that
# just exited keeps its subagents linked for a few seconds; close-family
# would take them along, busy or not).
shell_kids() {
    [ "$(bash "$CLOSED_TABS_SH" family "$1" 2>/dev/null </dev/null | grep -c '^@[0-9]')" -gt 1 ]
}

# refuse KIND TEXT: do_settle's way out with the tab still there: its row is
# not "settling…" any more, the toast, done.
refuse() {
    busy_clear "$wid"
    say "$@"
    exit 0
}

# The tab's row says "settling…" from the moment the tab is known (its checks,
# the last look and the close take a second or two): cleared on every refusal
# (refuse), before a question is put to him, and at the end.
do_settle() {
    [ -n "$client" ] || { [ "$stay" = 1 ] && [ -n "$win" ]; } || { echo "usage: settle.sh settle --client CLIENT [--window WINDOW_ID] [--let-go]" >&2; exit 2; }
    if [ -z "$win" ]; then
        client_where || exit 0
        win="$cur_win"
    fi
    local info wid hidden home pinned kept panes pane astate pcmd ppid label running=""
    info=$(t display-message -p -t "$win" "#{window_id}${US}#{@space_hidden}${US}#{@space_home}${US}#{@agent_pinned}${US}#{@agent_kept}${US}#{window_panes}${US}#{pane_id}${US}#{@notify_sh}${US}#{@agent_state}${US}#{pane_current_command}${US}#{pane_pid}${US}#{?#{n:#{@agent_summary}},#{@agent_summary},#{window_name}}" 2>/dev/null)
    IFS="$US" read -r wid hidden home pinned kept panes pane notify_words astate pcmd ppid label <<<"$info"
    # display-message against a dead target can succeed with an empty expansion.
    if [ -z "$wid" ] || [ "$wid" != "$win" ]; then
        say warn "settle: that tab is gone"; exit 0
    fi
    [ "$check" = 1 ] || busy_mark settling "$wid"
    local why=""
    if [ "$hidden" = 1 ]; then why="not a space"
    elif [ -n "$home" ]; then why="home"
    else
        why=$(status_why "$wid")
        # A shell: no record and no @agent_state. It settles; a command in
        # its foreground is asked about (below).
        if [ "$why" = "not an agent tab" ] && [ -z "$astate" ]; then
            why=""
            if shell_kids "$wid"; then why="has subagent tabs · close it the usual way"
            else running=$(shell_busy "$ppid" "$pcmd")
            fi
        fi
        if [ -z "$why" ]; then
            # (The asks come last: they are the only ones Mack can lift
            # from here, so they ask only when nothing else refuses.)
            if [ -n "$pinned" ]; then why="pinned · prefix t unpins"
            elif [[ "$panes" =~ ^[0-9]+$ ]] && [ "$panes" -gt 1 ]; then why="split tab · close it the usual way"
            elif [ -n "$kept" ] && [ "$let_go" = 0 ]; then
                busy_clear "$wid"
                [ "$stay" = 0 ] && ask_menu "$wid" "Kept: $label" "Let it go and settle" --let-go && exit 0
                why="kept · prefix T lets it go"
            elif [ -n "$running" ] && [ "$anyway" = 0 ]; then
                busy_clear "$wid"
                [ "$stay" = 0 ] && ask_menu "$wid" "Running: $running" "Settle anyway" --anyway && exit 0
                why="running $running · ⌘W closes it"
            fi
        fi
    fi
    [ -n "$why" ] || [ "$stay" = 0 ] || why=$(unsent "$wid")
    if [ "$check" = 1 ]; then
        busy_clear "$wid"
        [ -z "$why" ] || { printf '%s\n' "$why"; exit 3; }
        exit 0
    fi
    [ -z "$why" ] || refuse warn "settle: $why"

    # Move on FIRST, while the client is still here, then close the tab it
    # left: the close takes a while (snapshot, session lookup), and a jump
    # after it could pull the client back from wherever Mack went meanwhile.
    # Nothing returned: close in place and tmux lands the client.
    local moved=0 now_id now_pinned now_kept now_state now_cmd now_pid now_run
    [ "$stay" = 0 ] && go_next "$wid" && moved=1
    # The last look: an idle agent that just took a message (or a workflow,
    # a pause, a busy subagent) is not killed mid-turn; nor a tab pinned or
    # kept meanwhile (a keep only --let-go, Mack's answer, lets go); nor a
    # shell that started a command meanwhile (only --anyway).
    IFS="$US" read -r now_id now_pinned now_kept now_state now_cmd now_pid <<<"$(t display-message -p -t "$wid" "#{window_id}${US}#{@agent_pinned}${US}#{@agent_kept}${US}#{@agent_state}${US}#{pane_current_command}${US}#{pane_pid}" 2>/dev/null)"
    [ "$now_id" = "$wid" ] || refuse warn "settle: that tab is gone"
    why=$(status_why "$wid")
    if [ "$why" = "not an agent tab" ] && [ -z "$now_state" ]; then
        why=""
        if shell_kids "$wid"; then why="has subagent tabs · close it the usual way"
        elif [ "$anyway" = 0 ]; then
            now_run=$(shell_busy "$now_pid" "$now_cmd")
            [ -z "$now_run" ] || why="running $now_run · ⌘W closes it"
        fi
    fi
    if [ -z "$why" ]; then
        if [ -n "$now_pinned" ]; then why="pinned · prefix t unpins"
        elif [ -n "$now_kept" ] && [ "$let_go" = 0 ]; then why="kept · prefix T lets it go"
        fi
    fi
    [ -n "$why" ] || [ "$stay" = 0 ] || why=$(unsent "$wid")
    [ -z "$why" ] || refuse warn "settle: $why · not closed"
    # --let-go: every check passed again, so the keep goes now (kept.sh's
    # own unkeep: pins.json, the notice, tick-next), never before.
    if [ -n "$now_kept" ]; then
        KEPT_TMUX_BIN="${KEPT_TMUX_BIN:-${SETTLE_TMUX_BIN:-}}" \
            bash "$KEPT_SH" unkeep "$wid" ${client:+--client "$client"} --print </dev/null >/dev/null 2>&1
        if [ -n "$(t display-message -p -t "$wid" '#{@agent_kept}' 2>/dev/null)" ]; then
            refuse error "settle: couldn't let $label go · not closed"
        fi
    fi

    # Nothing returned, in the INBOX view: a client on the tab (or on a
    # subagent closing with it) lands as a hand close does (inbox_land: the
    # tab it came from, else the next row of the inbox), not where tmux would
    # put it; AFTER the last look, so nobody is moved off a tab that stays.
    # A close that fails after all puts it back (inbox_unland). The by-space
    # view: as before.
    local landed=""
    if [ "$moved" = 0 ] && inbox_view; then
        # shellcheck disable=SC2046  # window ids: no spaces, no globs
        landed=$(inbox_land ${client:+--client "$client"} "$wid" $(bash "$CLOSED_TABS_SH" family "$wid" 2>/dev/null </dev/null | awk -F '\t' '$1 ~ /^@[0-9]+$/ { print $1 }'))
    fi

    # `not-kept`: an agent never asked anything is closed for good, no ⌘Z
    # entry (closed-tabs.sh NEVER USED).
    local told
    told=$(CLOSED_TABS_TELL=1 bash "$CLOSED_TABS_SH" close-family "$pane" </dev/null 2>/dev/null)
    inbox_unland "$landed"
    if [ -n "$(t display-message -p -t "$wid" '#{window_id}' 2>/dev/null)" ]; then
        [ "$moved" = 1 ] && refuse error "settle: couldn't close $label · it is still open"
        refuse error "settle: couldn't close $label"
    fi
    if [ "$told" = not-kept ]; then say ok "closed $label · never used, not kept"
    else say ok "settled $label · ⌘Z undoes"
    fi
    notice
}

case "$mode" in
    settle) do_settle ;;
    next) do_next ;;
    pick) pick_returned $except ;;
    *) echo "usage: settle.sh settle --client CLIENT [--window WINDOW_ID] [--let-go] [--anyway] | next --client CLIENT | pick [--except WINDOW_ID]" >&2
       exit 2 ;;
esac
exit 0
