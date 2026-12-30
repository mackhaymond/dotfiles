#!/bin/bash

# Entering a pinned app's home space and finding it EMPTY while that app is running
# with no visible window -> ask the app to show its window, as a Dock click would.
#
#   yabai_reopen_pin.sh        # from yabairc's space_changed signal (label reopen_pin)
#
# The case it exists for (2026-10-06): Claude Desktop's stealth update relaunch, when
# another app is fullscreen at that moment, logs "Other app is fullscreen, staying
# hidden to avoid Space switch", calls app.hide() and never shows its (born-hidden)
# window. yabai sees NO window at all, so no rule, sweep or restart can place it --
# `ai` is just empty and Claude looks gone. Its `app.on("activate")` handler -- fired by
# the reopen Apple event a Dock click sends -- calls show() on the hidden window, and
# a window shown while you are on `ai` lands on `ai`. Same for any pinned app whose
# window was closed (cmd+W) while it kept running: going to its space brings it back.
#
# Only the FOCUSED space, only when nothing visible is on it (a space with any window
# -- ChatGPT on `ai`, say -- is left alone), only apps already running (`tell
# application` would otherwise LAUNCH one), and only the first running app of that
# label in YABAI_PINNED_HOMES order (Claude before ChatGPT). Common path: one query.
#
# And only when that app has been running for MIN_APP_AGE seconds. A just-relaunched
# Claude has a level -1 window that yabai does not track yet, and an untracked window
# is not in `query --windows`: `ai` only LOOKS empty. Landing on it within seconds of
# the relaunch sent `reopen`, which activated Claude and pulled the user to whatever
# space that window was really on. The patched yabai's last adoption check for an app
# runs +30s after its launch (README, "Patched yabai"), so before that an empty space
# proves nothing and the run does nothing at all -- not even for the next app in the
# list, which would be reopened on the strength of the same unproven emptiness.

set -u

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
# shellcheck source=/dev/null
. "$SCRIPT_DIR/yabai_common.sh"

# WezTerm's home: where macOS puts you when the space you switched to is empty.
BOUNCE_LABEL=terminal
# Pid of the newest run that wants to bring you somewhere.
LATEST="$YABAI_STATE_DIR/reopen_latest"
mkdir -p "$YABAI_STATE_DIR" 2>/dev/null

focused_label() {
  yabai -m query --spaces --space 2>/dev/null | jq -r '.label // ""' 2>/dev/null
}

# Number of windows you would actually see on $label (empty when the query fails).
visible_windows() {
  yabai -m query --windows --space "$label" 2>/dev/null \
    | jq '[.[] | select((."is-hidden" | not) and (."is-minimized" | not))] | length' 2>/dev/null
}

# Clock with fractions: the hotkey that got you here was pressed ~0.2s before this ran.
now_s() { perl -MTime::HiRes=time -e 'printf "%.3f", time'; }

# Seconds since the last key press (JXA; 9999 when it cannot be read).
key_idle() {
  osascript -l JavaScript -e 'ObjC.import("CoreGraphics"); $.CGEventSourceSecondsSinceLastEventType(1, 10)' 2>/dev/null \
    | grep -E '^[0-9.e-]+$' || echo 9999
}

# The space the event is about, not the focused one: the bounce below can already have
# happened by the time this runs.
if [ -n "${YABAI_SPACE_INDEX:-}" ]; then
  label=$(yabai -m query --spaces --space "$YABAI_SPACE_INDEX" 2>/dev/null | jq -r '.label // ""' 2>/dev/null)
else
  label=$(focused_label)
fi
[ -n "$label" ] || exit 0

# Apps whose home is this label, in map order (wezterm-gui is the same app as WezTerm).
apps=$(printf '%s' "$YABAI_PINNED_HOMES" | tr '|' '\n' | awk -F: -v l="$label" '$2 == l && $1 != "wezterm-gui" { print $1 }')
[ -n "$apps" ] || exit 0

[ "$(visible_windows)" = 0 ] || exit 0

MIN_APP_AGE=35

while IFS= read -r app; do
  [ -n "$app" ] || continue
  # The pid of the FOREGROUND app with this name, empty when it is not running: answers
  # both "is it running" and "which process do I age". Not `lsappinfo info -app "$app"`:
  # that prints nothing when two registered apps share the name (Messages and its
  # background "Messages Assistant Extension"). `find` lists every match as
  # `ASN:0x0-0x17017-"Messages":`, several on one line, names with `_` for spaces -- so
  # only the ASNs are read.
  pid=
  for asn in $(lsappinfo find name="$app" 2>/dev/null | grep -oE 'ASN:0x[0-9a-f]+-0x[0-9a-f]+'); do
    info=$(lsappinfo info -only ApplicationType,pid "$asn" 2>/dev/null)
    case "$info" in *'"ApplicationType"="Foreground"'*) ;; *) continue ;; esac
    pid=$(printf '%s\n' "$info" | sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p' | head -n 1)
    [ -z "$pid" ] || break
  done
  [ -n "$pid" ] || continue
  # etime is [[dd-]hh:]mm:ss (same conversion as yabai_startup_reconcile.sh). An age
  # that cannot be read is treated as old, i.e. the pre-existing behaviour.
  age=$(ps -o etime= -p "$pid" 2>/dev/null | tr -d ' ' \
    | awk -F'[-:]' 'NF >= 2 { n = NF; t = $n + 60 * $(n - 1); if (n >= 3) t += 3600 * $(n - 2);
                              if (n >= 4) t += 86400 * $(n - 3); print t }')
  case "$age" in ''|*[!0-9]*) age=$MIN_APP_AGE ;; esac
  [ "$age" -ge "$MIN_APP_AGE" ] || exit 0
  # Where did the switch end up? Landing on an empty space, macOS usually activates WezTerm
  # and jumps to `terminal` ~0.13s later (Dock: "switching to space N for window ...
  # ordered on non-visible space", 2026-12-30). That is still a wish to be HERE. Any other
  # space means you were only passing through: leave it alone.
  # (An empty answer is a failed query: reopen, but do not move focus on it.)
  echo $$ >"$LATEST" 2>/dev/null
  started=$(now_s)
  sleep 0.3
  now=$(focused_label)
  case "$now" in "$label"|"$BOUNCE_LABEL"|"") ;; *) exit 0 ;; esac
  # Trim only here, on the one path that appends: the common path stays one query.
  yabai_log_trim reopen
  osascript -e "tell application \"$app\" to reopen" >/dev/null 2>&1 \
    && yabai_log reopen "reopen app=\"$app\" label=$label" \
    || yabai_log reopen "reopen-FAILED app=\"$app\" label=$label"
  # Bounced: the window opened on `terminal` and its rule sends it home, which left you on
  # `terminal`. Once it is home (up to ~3s) go there -- unless you moved on meanwhile: to
  # another space, to another empty one (a newer run owns $LATEST), or by pressing any key
  # since this run began (typing in WezTerm, or the terminal key itself).
  [ "$now" = "$BOUNCE_LABEL" ] && [ "$label" != "$BOUNCE_LABEL" ] || exit 0
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12; do
    sleep 0.2
    case "$(focused_label)" in "$BOUNCE_LABEL") ;; "") continue ;; *) exit 0 ;; esac
    case "$(visible_windows)" in ''|0) continue ;; esac
    [ "$(cat "$LATEST" 2>/dev/null)" = "$$" ] || exit 0
    awk -v idle="$(key_idle)" -v t0="$started" -v t1="$(now_s)" 'BEGIN { exit !(idle > t1 - t0) }' || exit 0
    yabai -m space --focus "$label" >/dev/null 2>&1
    exit 0
  done
  exit 0
done <<<"$apps"
exit 0
