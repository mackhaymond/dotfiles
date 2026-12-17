# shellcheck shell=bash
# tab-busy-lib.sh — "I heard you": the mark a tab wears while a script works
# on it, so a key or click shows something at once instead of a second of
# nothing and then a tab that vanished (2026-12-17). Sourced, bash 3.2.
#
#   @tab_busy   window option, "<verb> <epoch s>", verb one of:
#               parking snoozing closing settling sleeping waking moving opening
#               The agent sidebar (agent-ui) draws it on the tab's row, over
#               the agent's own state: a spinner and "parking…". It ignores
#               an unknown verb, and any mark older than BUSY_TTL seconds
#               (view.rs BUSY_TTL: keep the two the same), so a script that
#               died never leaves a row busy for good.
#
#   busy_mark VERB WIN...   mark the windows, redraw the sidebars
#   busy_clear WIN...       unmark them (a window that is gone is fine)
#
# The rule for callers: mark as the FIRST thing after the target is known,
# before any check, lock or fork; clear on EVERY way out on which the tab may
# still exist (a refusal, a failure, a split tab that stays, a tab parked as a
# window: window options travel with it into the stash). The easy way to get
# that right is to wrap the whole call: busy_mark, the work, busy_clear.
#
# ONE OWNER: the outermost script that marks owns the mark. busy_mark exports
# TAB_BUSY_OWNED=1, and in a child process that inherits it both functions do
# nothing (snooze → stash → closed-tabs stays "snoozing" throughout, cleared
# by snooze alone). Work handed to the tmux server (run-shell) does not
# inherit it.
#
# Never fails and prints nothing: feedback must not break the action.
# BUSY_TMUX: the tmux command (default `tmux`); AGENT_FOCUS_NOTICE: the
# sidebar's notice name, as notify.sh (set but empty: post nothing).

# shellcheck disable=SC2034  # read by the test that compares it to agent-ui's
BUSY_TTL=45

# Owned by a parent process already? Read once, at source time: our own
# export below must not turn this script's own clear into a no-op.
_busy_parent="${TAB_BUSY_OWNED:-}"

_busy_notice() {
    local name="${AGENT_FOCUS_NOTICE-com.mackhaymond.tmux.focus}"
    [ -n "$name" ] && command -v notifyutil >/dev/null 2>&1 || return 0
    ( notifyutil -p "$name" </dev/null >/dev/null 2>&1 & )
    return 0
}

busy_mark() {   # <verb> <win>...
    [ -z "$_busy_parent" ] || return 0
    local verb="${1:-}" w now any=""
    [ "$#" -gt 1 ] || return 0
    shift
    export TAB_BUSY_OWNED=1
    now=$(date +%s)
    # One call per window: in a joined command list the first window that is
    # gone would drop the marks of all the others.
    for w in "$@"; do
        [ -n "$w" ] || continue
        "${BUSY_TMUX:-tmux}" set-option -w -t "$w" @tab_busy "$verb $now" >/dev/null 2>&1 </dev/null && any=1
    done
    [ -n "$any" ] && _busy_notice
    return 0
}

busy_clear() {   # <win>...
    [ -z "$_busy_parent" ] || return 0
    local w any=""
    for w in "$@"; do
        [ -n "$w" ] || continue
        "${BUSY_TMUX:-tmux}" set-option -uw -t "$w" @tab_busy >/dev/null 2>&1 </dev/null && any=1
    done
    [ -n "$any" ] && _busy_notice
    return 0
}
