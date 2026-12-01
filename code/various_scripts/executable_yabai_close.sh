#!/bin/bash

# cmd+W in the single-window pinned apps (Karabiner, see karabiner-base.json): close
# the focused window as usual, unless it is a pinned app's last window on its home
# space -- then do nothing.
#
#   yabai_close.sh
#
# Pinned = yabai_is_pinned_at (yabai_common.sh), as for cmd+M (yabai_minimize.sh), plus
# one more condition: no OTHER visible standard window of the same app is on that
# space. So a Spark compose window, a second Todoist window, a settings window, still
# close with cmd+W; only the window that keeps the space occupied is protected.
#
# Karabiner swallowed the key, so the "close as usual" path re-sends cmd+W to the front
# app through Hammerspoon (a CGEvent, which Karabiner does not see, so no loop). That
# keeps each app's own meaning of cmd+W instead of a blunt `window --close`.
# If a query fails there is no telling, so it re-sends (the app's normal behavior).
#
# NOT bound for apps where cmd+W closes a tab rather than the window: Arc/Zen (tabs),
# WezTerm (closes a tmux window, wezterm.lua) and the `agent` apps.

set -u

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"

# shellcheck source=/dev/null  # required sibling: yabai_is_pinned_at
. "$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)/yabai_common.sh"

pass_through() {
  /opt/homebrew/bin/hs -c 'hs.eventtap.keyStroke({"cmd"}, "w", 0)' >/dev/null 2>&1
  exit 0
}

# "<id>|<space>|<app>". Split by hand, not with `read`: that would trim an app name's
# outer spaces into a pinned one.
info=$(yabai -m query --windows --window 2>/dev/null | jq -r '
  select(type == "object") | "\(.id)|\(.space)|\(.app)"' 2>/dev/null)
id=${info%%|*}; rest=${info#*|}
space=${rest%%|*}; app=${rest#*|}
case "$id" in ''|*[!0-9]*) pass_through ;; esac
case "$space" in ''|*[!0-9]*) pass_through ;; esac

# The leading "=" tells an unlabeled space from no answer.
label=$(yabai -m query --spaces --space "$space" 2>/dev/null | jq -r '
  select(type == "object") | "=\(.label // "")"' 2>/dev/null)
case "$label" in =*) label=${label#=} ;; *) pass_through ;; esac

yabai_is_pinned_at "$app" "$label" || pass_through

# Other visible standard windows of this app on the same space?
others=$(yabai -m query --windows --space "$space" 2>/dev/null | jq -r --arg app "$app" --argjson id "$id" '
  [ .[] | select(.app == $app and .id != $id and .subrole == "AXStandardWindow"
                 and (."is-minimized" | not) and (."is-hidden" | not)) ] | length' 2>/dev/null)
case "$others" in ''|*[!0-9]*) exit 0 ;; esac
[ "$others" -gt 0 ] && pass_through
exit 0
