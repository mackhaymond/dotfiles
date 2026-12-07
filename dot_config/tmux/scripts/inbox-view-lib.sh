# inbox-view-lib.sh — THE one answer, for every script, to "is the sidebar
# in the INBOX view?" (`@sidebar_view`, ⌥V, sidebar-view.sh; docs/nav.md
# "Keys in the inbox view"). Sourced, never run; bash 3.2.
#
#   inbox_view            status 0 while the view is the inbox: ONE tmux call
#   inbox_view_is VALUE   the same rule on a value already read
#   inbox_land [--client C] WINDOW...
#                         inbox-nav.sh land: before those tabs close or park,
#                         every client on one of them moves to its landing,
#                         C first (exit 0 landed, 1 a client was left to
#                         tmux, 2 not the inbox view). Prints the landings
#                         ("client US from US to" lines) for inbox_unland;
#                         nothing else. Callers ask inbox_view first, so the
#                         by-space view forks nothing more.
#   inbox_unland LANDINGS a client landed off a tab that is still on its bar
#                         after all (refused, failed) goes back to it.
#
# The rule is the sidebar's own (agent-ui `bands::View::of`): the global
# option, trimmed, in any case, says `inbox`; unset or anything else is the
# by-space view. The option is global, so every client has the same view.
# spaces.conf's ⌥L / ⌥H bindings test the same rule as a format
# (`#{m/ri:^ *inbox *$,#{@sidebar_view}}`), so a key press costs no fork.
#
# INBOX_VIEW_TMUX (tests): the tmux command (default `tmux`, which reaches
# $TMUX's server). INBOX_NAV_SH: inbox-nav.sh (default beside this file, the
# chezmoi source's executable_ name too, else ~/.config/tmux/scripts).

_INBOX_LIB_DIR="${BASH_SOURCE[0]%/*}"
[ "$_INBOX_LIB_DIR" = "${BASH_SOURCE[0]}" ] && _INBOX_LIB_DIR=.

inbox_nav_sh() {
    local f
    [ -n "${INBOX_NAV_SH:-}" ] && { printf '%s\n' "$INBOX_NAV_SH"; return; }
    for f in "$_INBOX_LIB_DIR/inbox-nav.sh" "$_INBOX_LIB_DIR/executable_inbox-nav.sh"; do
        [ -f "$f" ] && { printf '%s\n' "$f"; return; }
    done
    printf '%s\n' "$HOME/.config/tmux/scripts/inbox-nav.sh"
}

inbox_land() {
    bash "$(inbox_nav_sh)" land "$@" </dev/null 2>/dev/null
}

inbox_unland() {
    [ -n "${1:-}" ] || return 0
    bash "$(inbox_nav_sh)" unland "$1" </dev/null >/dev/null 2>&1
}

inbox_view_is() {
    local v="${1:-}"
    v="${v#"${v%%[![:space:]]*}"}"
    v="${v%"${v##*[![:space:]]}"}"
    case "$v" in
        [Ii][Nn][Bb][Oo][Xx]) return 0 ;;
    esac
    return 1
}

inbox_view() {
    inbox_view_is "$(${INBOX_VIEW_TMUX:-tmux} show -gqv @sidebar_view 2>/dev/null)"
}
