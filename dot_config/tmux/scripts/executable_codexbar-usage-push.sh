#!/bin/bash
#
# codexbar-usage-push.sh — refresh the usage cache because something just
# USED some, instead of waiting for the poll.
#
# Fired by a Claude Code Stop hook: a turn ended, so the numbers moved. The
# tmux tick keeps polling on @codexbar_stale_after_seconds for everything
# this can't see (the claude.ai app, a phone); this makes the common case —
# a Claude Code session finishing a turn — show up in seconds instead of
# ~2 minutes.
#
# THE WHOLE POINT IS THE COALESCING. With five or six sessions running, Stop
# fires in clusters, and the underlying script's --refresh is neither
# rate-limited nor debounced (it only yields when its lock is *currently*
# held). So this holds its own lock and promises two things:
#
#   1. At most one fetch per MIN_GAP seconds, however many Stops arrive.
#   2. No Stop is lost: one that arrives while a fetch is in flight leaves a
#      pending marker, and the holder runs exactly one trailing fetch after
#      the current one — so a session that finished mid-fetch is counted now,
#      not at the next poll.
#
# It also honours the script's backoff file, which --refresh itself does not.

export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin:${PATH:-}"

SRC="$HOME/.config/tmux/scripts/codexbar-usage-status.sh"
CACHE_DIR="$HOME/.cache/codexbar-tmux"
CACHE_FILE="$CACHE_DIR/usage.json"
LOCK="$CACHE_DIR/push.lock"
PENDING="$CACHE_DIR/push.pending"
# Seconds between fetches, whatever the Stop rate. Was 20: the usage
# endpoint's budget is per account token and shared with every Claude Code
# session on it, and under heavy use a fetch every 20s answered
# rate_limit_error often enough to hold the numbers still for minutes.
MIN_GAP=60
LOCK_STALE=120    # a holder older than this is dead; take the lock
# A LIVE holder past this is hung (a fetch stuck on codexbar or the Keychain)
# and loses the lock anyway. A pass re-stamps started_at, then sleeps at most
# MIN_GAP and runs one --refresh, which the status script itself bounds by its
# own LOCK_STALE_SECONDS (120 s: past that it calls a --refresh run dead).
# Twice that pass (360 s) leaves room even if a re-stamp were missed.
FETCH_MAX=120
LOCK_MAX=$(( 2 * (MIN_GAP + FETCH_MAX) ))

[[ -x "$SRC" ]] || exit 0
mkdir -p "$CACHE_DIR" 2>/dev/null || exit 0

now() { date +%s; }

# Whatever the tmux status line is configured for — with the same fallback
# the app uses, NOT the script's own default of codex: both providers share
# one usage.json, and guessing wrong would label Codex numbers as Claude.
provider() {
  local p
  p="$(tmux show-option -gqv @codexbar_provider 2>/dev/null || true)"
  printf '%s' "${p:-claude}"
}

dir_mtime() { stat -f %m "$1" 2>/dev/null || stat -c %Y "$1" 2>/dev/null; }

# stamp: the lock holds our pid (written first, with a builtin, so the
# pid-alive guard protects it as early as possible) and when this pass began.
# The pid is written noclobber: a pid file already there means this is no
# longer the dir we made (moved aside and replaced), and it is not ours to
# overwrite.
stamp() {
  local rc
  set -C
  printf '%s\n' "$$" >"$LOCK/pid" 2>/dev/null
  rc=$?
  set +C
  (( rc == 0 )) || return 1
  printf '%s\n' "$(now)" >"$LOCK/started_at" 2>/dev/null || return 1
}

# is_stale DIR: is the lock in DIR abandoned? Modelled on the status script's
# clear_stale_lock_if_needed.
#   - pid recorded and alive: live while started_at is under LOCK_MAX (a
#     holder's pass can sleep MIN_GAP and fetch, past LOCK_STALE), unless the
#     pid was reused by an unrelated process past LOCK_STALE. Past LOCK_MAX
#     it is hung and the lock is taken; it is not signalled: TERM would end
#     only this wrapper, not the stuck --refresh under it, and the status
#     script's own lock already keeps a second --refresh from fetching
#     alongside that one. Its release cannot remove the new holder's lock.
#   - pid recorded and dead: stale (a killed session mid-fetch).
#   - nothing recorded yet: an acquirer between its mkdir and its writes. The
#     dir's own mtime (set by that mkdir) decides, with a 2 s grace. Reading
#     a missing started_at as 0 broke exactly these live locks.
#   - started_at but no pid (a lock from before pids): age past LOCK_STALE.
is_stale() {
  local dir="$1" pid started mtime
  pid="$(cat "$dir/pid" 2>/dev/null || true)"
  started="$(cat "$dir/started_at" 2>/dev/null || true)"
  if [[ "$pid" =~ ^[0-9]+$ ]] && (( pid > 0 )); then
    kill -0 "$pid" 2>/dev/null || return 0
    [[ "$started" =~ ^[0-9]+$ ]] || return 1        # between its two writes
    (( $(now) - started > LOCK_MAX )) && return 0
    (( $(now) - started > LOCK_STALE )) || return 1
    [[ "$(ps -p "$pid" -o command= 2>/dev/null)" == *codexbar-usage-push* ]] && return 1
    return 0
  fi
  if [[ "$started" =~ ^[0-9]+$ ]]; then
    (( $(now) - started > LOCK_STALE ))
    return
  fi
  mtime="$(dir_mtime "$dir")"
  [[ "$mtime" =~ ^[0-9]+$ ]] || return 1
  (( $(now) - mtime > 2 ))
}

acquire() {
  # A failed stamp removes the lock only if it holds our pid (release): it may
  # have been moved aside and replaced by now. An empty dir left behind goes
  # stale on its mtime.
  if mkdir "$LOCK" 2>/dev/null; then
    stamp || { release; return 1; }
    return 0
  fi
  # Someone holds it. Dead holder or live one?
  is_stale "$LOCK" || return 1
  # Break it by moving it aside, then judge what was MOVED: another breaker
  # may have replaced the stale lock with its own fresh one between our look
  # and our mv. If what we moved is live, put it back and stand down.
  local aside="$LOCK.stale.$$"
  mv "$LOCK" "$aside" 2>/dev/null || return 1
  if ! is_stale "$aside"; then
    # macOS mv has no atomic rename-unless-exists: should a third process
    # mkdir the lock between this test and the mv, the put-back nests inside
    # that new lock, and its holder's rm -rf removes it with the lock.
    [[ -e "$LOCK" ]] || mv "$aside" "$LOCK" 2>/dev/null
    rm -rf "$aside" 2>/dev/null
    return 1
  fi
  rm -rf "$aside" 2>/dev/null
  mkdir "$LOCK" 2>/dev/null || return 1
  stamp || { release; return 1; }
  return 0
}

# release: remove the lock only while it is still ours. Unconditional removal
# let a holder whose lock had been broken delete the new holder's lock.
release() {
  [[ "$(cat "$LOCK/pid" 2>/dev/null || true)" == "$$" ]] && rm -rf "$LOCK" 2>/dev/null
  return 0
}

if ! acquire; then
  # A fetch is in flight. Leave word that another Stop happened during it so
  # the holder runs one more; then get out of Claude Code's way.
  touch "$PENDING" 2>/dev/null
  exit 0
fi
# This is a short-lived script, not a persistent shell: an EXIT trap here
# fires when THIS process ends, which is the right moment.
trap release EXIT

PROVIDER="$(provider)"

for pass in 1 2; do
  rm -f "$PENDING"
  # Each pass is a fresh start for the staleness clock.
  [[ "$(cat "$LOCK/pid" 2>/dev/null || true)" == "$$" ]] &&
    printf '%s\n' "$(now)" >"$LOCK/started_at" 2>/dev/null

  # The script's backoff: "fail_count next_allowed". It is written on failure
  # and cleared on success or by prefix+u, and --refresh ignores it — so it
  # is checked here, the way the script's own --tick path would.
  backoff="$CACHE_DIR/refresh_backoff_$PROVIDER"
  if [[ -f "$backoff" ]]; then
    read -r _ next_allowed <"$backoff" 2>/dev/null || next_allowed=0
    [[ "$next_allowed" =~ ^[0-9]+$ ]] || next_allowed=0
    (( $(now) < next_allowed )) && exit 0
  fi

  # Rate limit by waiting out the remainder of the gap rather than dropping
  # the event: while we sleep, further Stops fold into the pending marker,
  # and the fetch that follows counts all of them.
  updated=0
  if [[ -f "$CACHE_FILE" ]] && command -v jq >/dev/null 2>&1; then
    updated="$(jq -r '.updated_at // 0' "$CACHE_FILE" 2>/dev/null || echo 0)"
    [[ "$updated" =~ ^[0-9]+$ ]] || updated=0
  fi
  age=$(( $(now) - updated ))
  if (( age >= 0 && age < MIN_GAP )); then
    sleep $(( MIN_GAP - age ))
    rm -f "$PENDING"
  fi

  # EAGER: an unforced --refresh skips providers whose numbers are younger
  # than the poll interval, which is exactly when this runs; this provider
  # just moved, so waive that for it (its backoff still applies).
  # Without CLAUDE_CONFIG_DIR: a `cswap run N` session hands this hook its
  # profile dir, but the refresh fetches with the DEFAULT login's token and
  # must name the account from the default ~/.claude.json to match it.
  env -u CLAUDE_CONFIG_DIR \
    CODEXBAR_USAGE_PROVIDER="$PROVIDER" CODEXBAR_USAGE_EAGER_PROVIDERS="$PROVIDER" \
    "$SRC" --refresh >/dev/null 2>&1 || true
  # --refresh already publishes the tmux user options; this makes the status
  # line redraw now rather than at its next status-interval.
  tmux refresh-client -S >/dev/null 2>&1 || true

  # A Stop landed while that fetch ran. Its usage may or may not have made it
  # into the response we just got, so go once more — once, not a loop.
  [[ -e "$PENDING" ]] || break
done
exit 0
