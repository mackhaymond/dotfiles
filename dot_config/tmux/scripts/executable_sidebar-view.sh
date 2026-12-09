#!/usr/bin/env bash
# sidebar-view.sh — which of its two views the agent sidebar draws (⌥V,
# spaces.conf's root M-v; the merged inbox plan, Mack 2026-12-04 1:36 PM):
#   inbox   by state: pins, NEEDS YOU, WORKING, OPEN, shells
#   spaces  by space, as before the inbox (current space first, shells under
#           their space); the old scope (@strip_scope, ⌥⇧V) still filters it
# One GLOBAL tmux option, @sidebar_view, read trimmed and in any case (the
# sidebar's rule, inbox-view-lib.sh). spaces.conf sets it to `inbox` at config
# load when it is unset, so a server starts in the inbox view; were it unset
# anyway, it reads as `spaces`.
#
#   sidebar-view.sh toggle [--client CLIENT]   inbox <-> spaces (unset → inbox)
#   sidebar-view.sh inbox|spaces [--client CLIENT]
#   sidebar-view.sh get                        print the view (unset: spaces)
#
# A change is one tmux call (the flip and the read-back in one command list,
# so two presses never both read the old value), then a toast `sidebar:
# <view>` on CLIENT through the server's @notify_sh, then the sidebar's focus
# notice (notifyutil), which makes every open sidebar redraw at once, as the
# scope toggle does. Quiet on stdout for everything but `get`; exit 0 (run-shell
# would show anything else in the pane's view mode), 2 on usage.
#
# Environment (tests): NOTIFY_SH (default: the server's @notify_sh),
# AGENT_FOCUS_NOTICE (the notice name; set but empty: none), SIDEBAR_VIEW_TMUX_BIN.

set -uo pipefail

TMUX_BIN="${SIDEBAR_VIEW_TMUX_BIN:-tmux}"
t() { "$TMUX_BIN" "$@"; }

usage() { echo "usage: sidebar-view.sh toggle|inbox|spaces [--client CLIENT] | get" >&2; exit 2; }

mode="${1:-}"
[ $# -gt 0 ] && shift
client=""
while [ $# -gt 0 ]; do
    case "$1" in
        --client) [ $# -ge 2 ] || usage; client="$2"; shift 2 ;;
        *) usage ;;
    esac
done

# The view rule is inbox-view-lib.sh's (the sidebar's own View::of): the
# option trimmed, in any case. `toggle` tests it as the same format the ⌥L/⌥H
# bindings in spaces.conf use.
INBOX_LIB="${BASH_SOURCE[0]%/*}/inbox-view-lib.sh"
[ -r "$INBOX_LIB" ] || INBOX_LIB="$HOME/.config/tmux/scripts/inbox-view-lib.sh"
# shellcheck source=inbox-view-lib.sh
. "$INBOX_LIB" 2>/dev/null || inbox_view_is() {   # the lib's rule, if it is missing
    local v="${1:-}"
    v="${v#"${v%%[![:space:]]*}"}"
    v="${v%"${v##*[![:space:]]}"}"
    case "$v" in [Ii][Nn][Bb][Oo][Xx]) return 0 ;; esac
    return 1
}

case "$mode" in
    get)
        v=$(t show -gqv @sidebar_view 2>/dev/null)
        inbox_view_is "$v" && echo inbox || echo spaces
        exit 0 ;;
    toggle) flip=(if -F "#{m/ri:^ *inbox *$,#{@sidebar_view}}" "set -g @sidebar_view spaces" "set -g @sidebar_view inbox") ;;
    inbox|spaces) flip=(set -g @sidebar_view "$mode") ;;
    *) usage ;;
esac

out=$(t "${flip[@]}" \; show -gqv @sidebar_view \; show -gqv @notify_sh 2>/dev/null)
view="${out%%$'\n'*}"
words="${out#*$'\n'}"
[ "$words" = "$out" ] && words=""
[ -n "$view" ] || exit 0                     # no server: nothing changed

n="${NOTIFY_SH:-$words}"
[ -n "$n" ] || n="$HOME/.config/tmux/scripts/notify.sh"
read -ra cmd <<<"$n"
if [ -x "${cmd[0]}" ] || { [ "${#cmd[@]}" -gt 1 ] && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
    "${cmd[@]}" ${client:+-c "$client"} -k info -- "sidebar: $view" </dev/null >/dev/null 2>&1
elif [ -f "${cmd[0]}" ]; then
    zsh -f "${cmd[0]}" ${client:+-c "$client"} -k info -- "sidebar: $view" </dev/null >/dev/null 2>&1
fi

name="${AGENT_FOCUS_NOTICE-com.mackhaymond.tmux.focus}"
if [ -n "$name" ] && command -v notifyutil >/dev/null 2>&1; then
    ( notifyutil -p "$name" </dev/null >/dev/null 2>&1 & )
fi
exit 0
