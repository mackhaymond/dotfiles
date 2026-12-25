#!/usr/bin/env bash
# agent-sleep — an idle agent tab's process ends, its tab stays, showing its
# last screen until Space Space (or `wake`) resumes it in place.
#
#   agent-sleep.sh sleep @W [--force-idle] [--dry-run]   by hand (a key); may be on screen
#                                                        exit 0 asleep, 3 refused, 1 failed
#   agent-sleep.sh wake @W [--wait] [--catch-up]         SIGUSR1 to its viewer; --wait: until
#                                                        it is back (90 s). 0 awake, 3 not asleep, 1 failed
#                                                        --catch-up: Mack's own wake (⌥W , or the phone;
#                                                        Space Space counts too): with @wake_catchup 1
#                                                        (off by default) a claude/abby tab resumes
#                                                        with "catch me up"
#   agent-sleep.sh sweep [--dry-run]                     the timer's pass (agent-refresh.sh
#                                                        check runs it too)
#   agent-sleep.sh restore                               after a tmux-resurrect restore
#   agent-sleep.sh list                                  one row per sleeping tab
#
# The verbs live in agent-refresh.sh (they share its guards, lock and journal
# rules); this only hands over. docs/agent-sleep.md has the rules in prose.
here=${BASH_SOURCE[0]%/*}
[ "$here" = "${BASH_SOURCE[0]}" ] && here=.
for f in "$here/agent-refresh.sh" "$here/executable_agent-refresh.sh" "$HOME/.config/tmux/scripts/agent-refresh.sh"; do
    [ -f "$f" ] && exec /bin/bash "$f" "$@"
done
echo "agent-sleep.sh: agent-refresh.sh not found" >&2
exit 1
