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
# WHOSE MARK. Every action on a tab writes the same option, and so do the
# sidebar and the sleep viewer (agent-ui, "waking <epoch>"), so:
#   - The newer mark wins: it is what he did last. Two exceptions, for an
#     action that is about to be refused because another is running. A live
#     mark with the SAME verb stays the first one's (a double press), and
#     "sleeping" never replaces any live mark. (Live: younger than BUSY_TTL. A
#     "waking" on a tab that is not asleep is a finished wake's leftover, and
#     counts as none.)
#   - busy_clear takes away only what this process wrote, while it is still
#     exactly that: a mark somebody else has put there since stays, a window
#     this process did not mark is left alone, and nothing older is put back
#     (its action may be over).
# So mark and clear in one process (a subshell's mark is not its parent's).
# Both are one tmux call per window that tests and writes: no gap between.
#
# ONE OWNER: the outermost script that marks a window owns its mark. busy_mark
# exports TAB_BUSY_OWNED=1 and the windows, TAB_BUSY_WINS; in a child process
# both functions leave those windows alone (snooze → stash → closed-tabs stays
# "snoozing" throughout, cleared by snooze alone) and work for any other (the
# subagent tabs stash.sh finds). TAB_BUSY_OWNED without the list: all of them.
# Work handed to the tmux server (run-shell) inherits neither.
#
# Never fails and prints nothing: feedback must not break the action. WIN is a
# window id (@12); anything else is skipped.
# BUSY_TMUX: the tmux command (default `tmux`); AGENT_FOCUS_NOTICE: the
# sidebar's notice name, as notify.sh (set but empty: post nothing).

BUSY_TTL=45

# What a parent process marked. Read once, at source time: our own export
# below must not turn this script's own clear into a no-op.
_busy_parent="${TAB_BUSY_OWNED:-}"
_busy_parent_wins="${TAB_BUSY_WINS:-}"
# What this process wrote: "<win>=<value>;" each, the last one of a window
# counts ("" = cleared).
_busy_mine=";"

_busy_notice() {
    local name="${AGENT_FOCUS_NOTICE-com.mackhaymond.tmux.focus}"
    [ -n "$name" ] && command -v notifyutil >/dev/null 2>&1 || return 0
    ( notifyutil -p "$name" </dev/null >/dev/null 2>&1 & )
    return 0
}

# _busy_ours WIN: a window id, and not one a parent process marked.
_busy_ours() {
    case "$1" in @*[!0-9]*|@) return 1 ;; @*) ;; *) return 1 ;; esac
    [ -n "$_busy_parent" ] || return 0
    [ -n "$_busy_parent_wins" ] || return 1
    case " $_busy_parent_wins " in *" $1 "*) return 1 ;; esac
    return 0
}

busy_mark() {   # <verb> <win>...
    local verb="${1:-}" w now keep any=""
    [ "$#" -gt 1 ] || return 0
    shift
    now=$(date +%s)
    # keep: a live mark that stays (WHOSE MARK above).
    keep="#{m:$verb *,#{@tab_busy}}"
    [ "$verb" = sleeping ] && keep=1
    keep="#{&&:$keep,#{e|>:#{s/^[a-z]* //:@tab_busy},$((now - BUSY_TTL))}}"
    keep="#{&&:$keep,#{!:#{&&:#{m:waking *,#{@tab_busy}},#{==:#{@agent_asleep},}}}}"
    # One call per window: in a joined command list the first window that is
    # gone would drop the marks of all the others.
    for w in "$@"; do
        _busy_ours "$w" || continue
        export TAB_BUSY_OWNED=1 TAB_BUSY_WINS="${TAB_BUSY_WINS:-} $w"
        [ "$("${BUSY_TMUX:-tmux}" if-shell -F -t "$w" "#{!:$keep}" \
            "set-option -w -t $w @tab_busy '$verb $now' ; display-message -p 1" 2>/dev/null </dev/null)" = 1 ] || continue
        _busy_mine="$_busy_mine$w=$verb $now;"
        any=1
    done
    [ -n "$any" ] && _busy_notice
    return 0
}

busy_clear() {   # <win>...
    local w mine any=""
    for w in "$@"; do
        _busy_ours "$w" || continue
        case "$_busy_mine" in *";$w="*) ;; *) continue ;; esac
        mine="${_busy_mine##*";$w="}"; mine="${mine%%;*}"
        [ -n "$mine" ] || continue
        _busy_mine="$_busy_mine$w=;"
        "${BUSY_TMUX:-tmux}" if-shell -F -t "$w" "#{==:#{@tab_busy},$mine}" \
            "set-option -uw -t $w @tab_busy" >/dev/null 2>&1 </dev/null && any=1
    done
    [ -n "$any" ] && _busy_notice
    return 0
}
