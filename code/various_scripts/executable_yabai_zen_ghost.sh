#!/bin/bash

# Take Zen's "ghost" window off screen, so space switches stop pulling to Zen.
#
#   yabai_zen_ghost.sh            # one pass
#   yabai_zen_ghost.sh --settle   # passes over the next ~1.5s (bg), for the deactivate hook
#
# Zen 1.25b, whenever it is NOT the active app, keeps a 2x1-pixel untitled window
# (owner name "zen", lowercase; no AX role, so yabai cannot act on it through the
# usual commands) that is sticky on every space. It creates one 0.1-0.6s after it
# loses activation and destroys it ~0.3s after it is activated again (measured
# 2026-12-01). On every space switch macOS activates the owner of the topmost window
# on the new space -- the ghost -- so Zen came to the front, keyed its last-used
# window (main or school) and macOS swooshed there.
#
# Ordering it out through the scripting addition (SA opcode WINDOW_ORDER, out) removes
# it from every space. Verified live: with it ordered out, switching spaces stopped
# activating Zen. Zen makes a fresh one at its next deactivation, hence the hook.
#
# Triggers (yabairc): application_deactivated for Zen (--settle), and space_changed as
# a backstop. Common path: one query + one jq. Log: ~/Library/Logs/yabai/zen_ghost.log.

set -u

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"
export USER="${USER:-$(id -un)}"

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
# shellcheck source=/dev/null
. "$SCRIPT_DIR/yabai_common.sh"

# --settle: every 0.1s for up to 1.5s until a ghost has been ordered out (it shows up
# 0.1-0.6s after Zen deactivates; a space switch before that is unprotected), then one
# last look 0.5s later in case Zen orders it straight back in.
if [ "${1:-}" = "--settle" ]; then
  (
    i=0
    while [ "$i" -lt 15 ]; do
      sleep 0.1; i=$((i + 1))
      if "$0" --check; then sleep 0.5; "$0" --check; break; fi
    done
  ) >/dev/null 2>&1 &
  exit 0
fi

ghosts=$(yabai -m query --windows 2>/dev/null | jq -r '
  .[] | select(.app == "zen" and ."is-sticky" and .frame.w <= 4 and .frame.h <= 4) | .id' 2>/dev/null)
# Exit status (for --settle): 0 = ordered one out, 1 = nothing there.
[ -n "$ghosts" ] || exit 1

# SA message: int16 length (opcode + payload), opcode 0x10 WINDOW_ORDER, then
# u32 wid, i32 order (0 = out), u32 relative wid (0). One connection per message.
# shellcheck disable=SC2086  # one id per word
perl -e '
  use Socket;
  my $path = "/tmp/yabai-sa_$ENV{USER}.socket";
  for my $wid (@ARGV) {
    socket(my $s, PF_UNIX, SOCK_STREAM, 0) or exit 1;
    connect($s, pack_sockaddr_un($path)) or exit 1;
    my $p = pack("L<l<L<", $wid, 0, 0);
    syswrite($s, pack("s<", 1 + length($p)) . chr(0x10) . $p);
    my $ack; sysread($s, $ack, 1); close $s;
  }' $ghosts \
  && yabai_log zen_ghost "ordered-out $(echo $ghosts)" \
  || yabai_log zen_ghost "order-out-FAILED $(echo $ghosts)"
yabai_log_trim zen_ghost
exit 0
