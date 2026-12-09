#!/bin/bash

# Keep Granola's meeting "Nub" (the small floating recording widget) on the space of
# the meeting it is recording.
#
#   yabai_granola_nub.sh            # one pass: move the Nub to the meeting's space
#   yabai_granola_nub.sh --settle   # a pass now, then again at +3s and +11s (bg)
#
# Why not just leave it on every space, as Granola does (setVisibleOnAllWorkspaces)?
# After a space switch macOS activates the owner of the topmost window on the new
# space. The always-on-top Nub was topmost everywhere, so Granola became the front
# app, its main window took key, and macOS swooshed to `schedule` on nearly every
# space change (2026-12-01, Granola 7.891.1). yabairc's `granola_nub` rule makes it
# non-sticky, and pin_Granola skips it (title!=^Nub$ in yabai_pin_rules_add), so it
# stays wherever this script puts it. Verified live: a Nub sharing the Zoom meeting's
# space does NOT pull you away when you arrive there; Zoom stays in front.
#
# The meeting window is the first match, preferring the focused one, of:
#   zoom.us           title "Zoom Meeting" / "Zoom Webinar"
#   Microsoft Teams*  title containing "meeting" or "call"
#   Slack             title containing "huddle"
#   Webex*            title containing "meeting"
#   browsers          a Google Meet tab in front ("Meet - ..." / "Meet – ...")
# No meeting window -> the Nub is left where it is. A native-fullscreen meeting space
# refuses the move (yabai cannot move windows into one); that is logged, not retried.
#
# Triggers (yabairc, filtered in yabai to $YABAI_NUB_APPS_RE): window_created (with
# --settle: Granola shows the Nub a few seconds after the meeting window appears),
# window_title_changed (Zoom's window turns into "Zoom Meeting"; a Meet tab comes to
# the front) and window_focused (covers a meeting window sent to another space, which
# focus-follows). Common path: one query + one jq, no move.
# The title and focus triggers are ALSO filtered in yabai to $YABAI_NUB_TITLES_RE
# (yabairc), which must stay a superset of the meeting matchers below: add a matcher
# here and widen that regex too, or its title/focus events never reach this script.
# Log: ~/Library/Logs/yabai/granola_nub.log (moves and failures only).

set -u

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
# shellcheck source=/dev/null
. "$SCRIPT_DIR/yabai_common.sh"

if [ "${1:-}" = "--settle" ]; then
  ( for d in 0 3 8; do sleep "$d"; "$0"; done ) >/dev/null 2>&1 &
  exit 0
fi

wins=$(yabai -m query --windows 2>/dev/null) || exit 0

# "<nub id> <nub space> <meeting space>" -- empty when there is no Nub; the last field
# is empty when there is no meeting window.
read -r nub nub_space target <<<"$(jq -r --arg browsers "$YABAI_NUB_BROWSERS" '
  (map(select(.app == "Granola" and .title == "Nub")) | first) as $nub
  | if $nub == null then "" else
      ($browsers | split("|")) as $b
      | [ .[]
          | select(."is-minimized" | not)
          | select(
                (.app == "zoom.us" and (.title | test("^Zoom (Meeting|Webinar)")))
             or ((.app | test("^Microsoft Teams")) and (.title | test("meeting|call"; "i")))
             or (.app == "Slack" and (.title | test("huddle"; "i")))
             or ((.app | test("webex"; "i")) and (.title | test("meeting"; "i")))
             or ((.app as $a | $b | index($a)) != null and (.title | test("^Meet [-–] "))))
        ] as $m
      | (($m | map(select(."has-focus"))) + $m | first) as $hit
      | "\($nub.id) \($nub.space) \($hit.space // "")"
    end' <<<"$wins" 2>/dev/null)"

[ -n "${nub:-}" ] && [ -n "${target:-}" ] || exit 0
[ "$nub_space" = "$target" ] && exit 0

yabai_log_trim granola_nub
if yabai -m window "$nub" --space "$target" >/dev/null 2>&1; then
  yabai_log granola_nub "moved nub=$nub from=$nub_space to=$target"
else
  yabai_log granola_nub "move-FAILED nub=$nub from=$nub_space to=$target"
fi
exit 0
