#!/bin/zsh -f
# conf-reload — prefix r: load ~/.config/tmux/tmux.conf again, and say how it
# went (notify.sh: a toast in the sidebar, else tmux's own message).
#
#   conf-reload.sh [CLIENT]
#
# "reloading tmux config…" at once, then "config reloaded", or the first error
# and how many more there are. The load runs as `tmux source-file` from the
# command line, not in the key's own queue, because only there does tmux hand
# back every error (checked on 3.8a, tests/test_key_feedback.py):
#   stdout  "FILE:LINE: syntax error" / "FILE:LINE: unknown command: X" (tmux
#           then ran NOTHING of that file), and "'CMD' returned N" for a
#           run-shell (without -b) that failed
#   stderr  an error of one command ("invalid option: X": no file or line; the
#           rest of the file still ran)
#   exit    1 or N after any of them, BUT back to 0 as soon as a later
#           run-shell works: 0 alone proves nothing, so the lines decide
# What a run-shell prints is on stdout too: only those two shapes are errors.
# A `run-shell -b` (or -bC) that fails is seen by nobody here, as ever.
#
# Two quick presses: the second waits for the first (a lock per tmux server,
# the kernel's, so a killed run never leaves it held) and then loads again,
# since the file may have been saved in between.
#
# Always exits 0 and prints nothing (it is a run-shell -b).

setopt no_bg_nice
client=${1:-}
here=${0:A:h}   # (in a function, $0 is the function's name)
conf=$HOME/.config/tmux/tmux.conf

say() {   # <notify.sh options...> -- TEXT
    local n
    for n in $here/notify.sh $here/executable_notify.sh; do [[ -f $n ]] && break; done
    zsh -f $n ${client:+-c} ${client:+$client} "$@" </dev/null >/dev/null 2>&1
}

main() {
    local lock=${TMPDIR:-/tmp}/tmux-conf-reload-$UID-${${(s:,:)TMUX}[2]:-0}.lock
    local dir rc first text
    local -a errs
    say -t 3 -- 'reloading tmux config…'
    if zmodload zsh/system 2>/dev/null && : >>$lock; then
        zsystem flock -t 60 $lock || { say -k warn -- 'the last reload is still running'; return; }
    fi
    dir=$(mktemp -d ${TMPDIR:-/tmp}/tmux-conf-reload.XXXXXX) || { say -k error -- 'config not reloaded: no temp folder'; return; }
    tmux source-file $conf </dev/null >$dir/out 2>$dir/err
    rc=$?
    errs=(${(f)"$(grep -E "^/[^:]*\.conf:[0-9]+: |^'.*' returned [0-9]+\$" $dir/out; cat $dir/err)"})
    rm -rf -- $dir
    if (( rc == 0 && ! $#errs )); then
        say -k ok -- 'config reloaded'
        return
    fi
    first=${errs[1]:-tmux source-file exited $rc}
    # FILE:LINE with the file's name alone (the sidebar is narrow).
    [[ $first == /*:<->:\ * ]] && first=${${first%%:*}:t}:${first#*:}
    (( $#errs > 1 )) && first+=" · +$(( $#errs - 1 )) more"
    # Literally: notify.sh expands formats and strftime in its text.
    text=${${first//\#/##}//\%/%%}
    say -k error -t 15 -- "config error: $text"
}

main
exit 0
