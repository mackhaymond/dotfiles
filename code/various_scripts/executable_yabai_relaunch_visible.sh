#!/bin/bash

# An app quitting to install its own update -> have the relaunched copy show its window
# in the BACKGROUND, instead of staying windowless until somebody goes looking for it.
#
#   yabai_relaunch_visible.sh Claude|Granola   # yabairc, application_terminated signals
#
# Both apps leave a note for their next launch when they quit for an update, and the new
# process reads it (and deletes it) to decide whether to show its window:
#   - Claude:  "Window was not visible, staying hidden" / "Other app is fullscreen,
#              staying hidden to avoid Space switch" (WezTerm filling the screen counts as
#              fullscreen). 13 of the 15 updates of December 2026 ended that way, and a
#              hidden relaunch makes the next one hidden too. Otherwise: showInactive() at
#              window level -1, on its old space if the note names one (only when it was
#              visible), else on the current space, from where its pin rule sends it home.
#   - Granola: windowVisible -> showInactive(), else no window.
# A pinned app with no window leaves its home space empty, and going to an empty space is
# what "flashes" (measured 2026-12-30): macOS activates WezTerm and jumps to `terminal`,
# then yabai_reopen_pin.sh has the app open its window there. So correct the note: visible,
# nothing fullscreen. Except while a native-fullscreen space is on screen: then the guard is
# right (a window shown there can switch Space), so the note stays as it is. Neither value makes the app activate; Granola's "windowFocused" (which
# would) is left as the app wrote it. So are appHidden/windowMinimized (Claude) and
# activationPolicy accessory (Granola): the app then stays out of sight, by its own choice.
#
# Timing: the updater swaps the bundle between quit and relaunch, ~1s. Too late or no note
# = nothing happens, and yabai_reopen_pin.sh is still there. The edit is one in-place write
# that never creates the file (open "+<") and never shortens it, so a note the new process
# has already deleted is not brought back, and a reader sees the old text or the new.
# A normal quit is not touched: Granola writes no note, Claude's says userQuit/navOnly.
#
# Log: ~/Library/Logs/yabai/relaunch.log.

set -u

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"

SUPPORT="${YABAI_APP_SUPPORT_DIR:-$HOME/Library/Application Support}"
case "${1:-}" in
  Claude)  note="$SUPPORT/Claude/stealth-relaunch" ;;
  Granola) note="$SUPPORT/Granola/installing-update.txt" ;;
  *) echo "usage: $0 Claude|Granola" >&2; exit 64 ;;
esac
[ -f "$note" ] || exit 0

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
# shellcheck source=/dev/null
. "$SCRIPT_DIR/yabai_common.sh"

if [ "$(yabai -m query --spaces 2>/dev/null \
        | jq 'any(.[]; ."is-visible" and ."is-native-fullscreen")' 2>/dev/null)" = true ]; then
  yabai_log relaunch "$1 note: left alone (a fullscreen space is on screen)"
  exit 0
fi

# Plain text substitution, not a JSON round trip: inside a JSON string these quotes would
# be escaped, so the patterns only match real keys. `true ` and `null` (both apps test
# `=== true`) keep the length, so a reader can never get a cut-off note.
result=$(perl -e '
  open(my $f, "+<", $ARGV[0]) or do { print "gone"; exit };
  binmode $f; local $/; my $old = <$f>; my $new = $old;
  if ($old =~ /"(?:userQuit|navOnly)"\s*:\s*true/) { print "skipped (not an update relaunch)"; exit }
  $new =~ s/"windowVisible"(\s*):(\s*)false/"windowVisible"$1:$2true /;
  $new =~ s/"otherAppFullScreen"(\s*):(\s*)true/"otherAppFullScreen"$1:$2null/;
  if ($new eq $old) { print "already-visible"; exit }
  sysseek($f, 0, 0); print syswrite($f, $new) == length($new) ? "corrected" : "write-FAILED";
' "$note" 2>/dev/null)

yabai_log_trim relaunch
yabai_log relaunch "$1 note: ${result:-perl-FAILED}"
exit 0
