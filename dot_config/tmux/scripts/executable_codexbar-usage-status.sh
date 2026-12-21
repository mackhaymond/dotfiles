#!/usr/bin/env bash

set -euo pipefail

# Not every caller hands this script a login PATH. UsageBar is a LaunchAgent
# and runs it under launchd's /usr/bin:/bin:/usr/sbin:/sbin, where codexbar,
# tmux and the Homebrew jq do not exist: every Codex fetch it started failed as
# "missing tool codexbar" and walked Codex's backoff ladder up to an hour, and
# none of the @codexbar_* options were read. Append (never prepend — a caller
# with a real PATH keeps its own precedence) the places those tools live.
for _bin in /opt/homebrew/bin /opt/homebrew/sbin /usr/local/bin "$HOME/.local/bin" "$HOME/.bun/bin"; do
  if [[ -d "$_bin" && ":${PATH:-}:" != *":${_bin}:"* ]]; then
    PATH="${PATH:+${PATH}:}${_bin}"
  fi
done
unset _bin
export PATH


CACHE_DIR="${HOME}/.cache/codexbar-tmux"
CACHE_FILE="${CACHE_DIR}/usage.json"
LOCKDIR="${CACHE_FILE}.lock"

# Rolling sample history for recent-rate pacing projection. Each line is
# {"t":epoch,"s":session_used,"w":weekly_used,"sr":session_resets_at,
# "wr":weekly_resets_at,"f":fable_used,"fr":fable_resets_at}. The
# "sr"/"wr"/"fr" fields let us discard samples that belong to a previous
# rolling window when projecting forward. Lines written before the fable
# module existed have no "f"/"fr" and are simply never selected for it.
#
# THIS FILE IS CLAUDE'S, AND ONLY CLAUDE'S. A second provider gets its own
# history file with the SAME short keys (history_file_for), rather than new
# letters on these lines: CuaNotch pins the s/w/f case block in
# pace_recent_rate against its own reader, and a per-provider FILE keeps that
# mapping — and every line already written — exactly as it is. Same reasoning
# for usage-raw.json. The whole cross-repo contract is spelled out above
# write_usage_cache.
HISTORY_FILE="${CACHE_DIR}/usage-history.jsonl"
HISTORY_MAX_LINES=120

# Claude's session/weekly utilization as Claude Code itself last saw it,
# written by codexbar-usage-live.sh from the status line (see that script),
# and a copy of the sample most recently folded into usage.json — a tick
# compares the two to catch a sample whose own --merge-live found the lock busy.
LIVE_SAMPLE_FILE="${CACHE_DIR}/claude-live.json"
LIVE_MERGED_MARKER="${CACHE_DIR}/claude-live.merged"
HISTORY_RECENT_WINDOW_SECONDS=1800

# claude-swap's own usage cache: every account's last good endpoint reading,
# which its cswap-auto LaunchAgent keeps current on its own poll (see
# adopt_cswap_claude). The marker carries the mtime of the version a tick last
# examined (`touch -r`), so a tick with nothing new costs one builtin -nt test.
CSWAP_USAGE_CACHE_FILE="${HOME}/.claude-swap-backup/cache/usage.json"
CSWAP_USAGE_CHECKED_MARKER="${CACHE_DIR}/cswap-usage.checked"

# Which Claude account is logged in (see "Which Claude account" below):
# ~/.claude.json's oauthAccount; claude-swap's slot table, read only for an
# alias; and the account the last tick saw, so a switch is noticed exactly once.
#
# ALWAYS $HOME/.claude.json, NEVER $CLAUDE_CONFIG_DIR's. The token this script
# fetches with is the DEFAULT login's (the Keychain service "Claude
# Code-credentials", unsuffixed), and the account has to be read from the file
# that goes with that token. `cswap run N` starts Claude with CLAUDE_CONFIG_DIR
# pointing at a profile dir whose settings.json is the shared one, so the Stop
# hook (codexbar-usage-push.sh) inherits it: honouring it here stamped the
# default account's numbers with the profile's account, flapped the switch
# marker on every turn, and cleared the backoff each time. The callers strip
# it too (env -u CLAUDE_CONFIG_DIR); this is the belt to their braces.
CLAUDE_GLOBAL_CONFIG="${HOME}/.claude.json"
CSWAP_SEQUENCE_FILE="${HOME}/.claude-swap-backup/sequence.json"
CLAUDE_ACCOUNT_MARKER="${CACHE_DIR}/claude-account"

CODEXBAR_TMP_FILES=()

cleanup_tmp_files() {
  local f
  for f in "${CODEXBAR_TMP_FILES[@]:-}"; do
    [[ -n "${f:-}" ]] && rm -f "$f" 2>/dev/null || true
  done
  CODEXBAR_TMP_FILES=()
}

trap 'cleanup_tmp_files' EXIT INT TERM HUP

# ONE `tmux show-options -g` per run, not one show-option per setting. Each
# run read ~14 @codexbar_* options with a fork apiece (in nested $()), plus the
# listing load_print_context takes anyway: a --tick with nothing due was 28
# tmux calls and ~0.33s of CPU, every status-interval (2026-10-22 review). So
# the listing is taken once, here, before the first option is read; its
# @codexbar_* values become TMUXOPT_<name> variables, and load_print_context's
# first call reuses the same listing. tmux quotes a listed value when it has to
# ("two words", '' for empty) and backslash-escapes the rest (\$, \t, \"); a
# value with any backslash is not decoded here but asked for directly, so the
# value read is always exactly the one show-option -gqv would give.
#   TMUX_OPTS_STATE 1: listed, 2: no tmux / no server (every option empty).
TMUX_OPTS_LISTING=''
TMUX_OPTS_STATE=2
TMUX_OPTS_CONSUMED=0
TMUX_OPT_ASK=$'\x1f'
read_tmux_opts_listing() {
  TMUX_OPTS_STATE=2 TMUX_OPTS_LISTING=''
  command -v tmux >/dev/null 2>&1 || return 0
  TMUX_OPTS_LISTING="$(tmux show-options -g 2>/dev/null)" || { TMUX_OPTS_LISTING=''; return 0; }
  TMUX_OPTS_STATE=1
  local line name val
  while IFS= read -r line; do
    case "$line" in @codexbar_*) ;; *) continue ;; esac
    name="${line%% *}" val=''
    [[ "$line" == *' '* ]] && val="${line#* }"
    case "$val" in
      *\\*) val="$TMUX_OPT_ASK" ;;
      \"*\") val="${val#\"}"; val="${val%\"}" ;;
      \'*\') val="${val#\'}"; val="${val%\'}" ;;
    esac
    printf -v "TMUXOPT_${name//[^A-Za-z0-9_]/_}" '%s' "$val"
  done <<<"$TMUX_OPTS_LISTING"
  return 0
}

tmux_opt_or_empty() {
  local opt_name="${1:-}"

  command -v tmux >/dev/null 2>&1 || { printf '%s' ""; return 0; }
  [[ -n "${opt_name:-}" ]] || { printf '%s' ""; return 0; }
  (( TMUX_OPTS_STATE == 2 )) && { printf '%s' ""; return 0; }

  case "$opt_name" in
    @codexbar_*)
      local var="TMUXOPT_${opt_name//[^A-Za-z0-9_]/_}"
      if [[ -z "${!var+x}" ]]; then
        printf '%s' ""   # not in the listing: unset
        return 0
      fi
      if [[ "${!var}" != "$TMUX_OPT_ASK" ]]; then
        printf '%s' "${!var}"
        return 0
      fi
      ;;
  esac

  tmux show-option -gqv "$opt_name" 2>/dev/null || true
}

read_tmux_opts_listing

opt_or_env_or_default() {
  local opt_name="${1:-}" env_name="${2:-}" default_value="${3:-}"

  local v
  v="$(tmux_opt_or_empty "$opt_name")"
  if [[ -n "${v:-}" ]]; then
    printf '%s' "$v"
    return 0
  fi

  if [[ -n "${env_name:-}" ]]; then
    v="${!env_name:-}"
    if [[ -n "${v:-}" ]]; then
      printf '%s' "$v"
      return 0
    fi
  fi

  printf '%s' "$default_value"
}

parse_int_with_default() {
  local raw="${1:-}" default_value="${2:-0}"

  if [[ "${raw:-}" =~ ^-?[0-9]+$ ]]; then
    printf '%s' "$raw"
  else
    printf '%s' "$default_value"
  fi

  return 0
}

clamp_int_range() {
  local raw="${1:-}" min="${2:-0}" max="${3:-0}"

  local v
  v="$(parse_int_with_default "$raw" "$min")"

  if (( v < min )); then
    v=$min
  elif (( v > max )); then
    v=$max
  fi

  printf '%s' "$v"
  return 0
}

CODEXBAR_USAGE_DEBUG="$(parse_int_with_default "$(opt_or_env_or_default '@codexbar_debug' 'CODEXBAR_USAGE_DEBUG' '0')" 0)"
USAGE_REFRESH_LOG_FILE="${CACHE_DIR}/usage-refresh.log"

STALE_AFTER_SECONDS="$(parse_int_with_default "$(opt_or_env_or_default '@codexbar_stale_after_seconds' 'CODEXBAR_USAGE_STALE_AFTER_SECONDS' '300')" 300)"

if (( CODEXBAR_USAGE_DEBUG == 0 && STALE_AFTER_SECONDS < 30 )); then
  STALE_AFTER_SECONDS=30
fi

# CLAUDE POLLS ON ITS OWN, SLOWER CLOCK. The usage endpoint answers about 28-30
# requests per rolling hour per account (claude_swap/poll_policy.py), and that
# budget is not ours alone: claude-swap's cswap-auto LaunchAgent polls the same
# account every 3-5 minutes. At the shared 120s this script spent ~30 of them
# an hour by itself, the two together ran past the cap, refreshes answered
# rate_limit_error, and the backoff ladder (300 -> 600 -> 1800s) held the bar
# still for up to half an hour. Claude no longer needs a fast poll to look
# fresh: Claude Code's per-turn numbers (merge_live_claude) and cswap's own
# readings (adopt_cswap_claude) both move updated_at for free. The poll is left
# with what only it supplies — the scoped cap, severities, the breakdown — and
# 15 minutes is plenty for those. Codex keeps @codexbar_stale_after_seconds.
#
# Resolved LAZILY, by claude_stale_after_seconds, and cached for the rest of
# the run: reading the option costs a `tmux show-option` fork plus subshells,
# and every script start — each --tick, each status-module render — would pay
# it up front, while only provider_refresh_due for claude ever needs it.
CLAUDE_STALE_AFTER_SECONDS=''
claude_stale_after_seconds() {
  [[ -n "$CLAUDE_STALE_AFTER_SECONDS" ]] && return 0
  CLAUDE_STALE_AFTER_SECONDS="$(parse_int_with_default "$(opt_or_env_or_default '@codexbar_claude_stale_after_seconds' 'CODEXBAR_CLAUDE_STALE_AFTER_SECONDS' '900')" 900)"
  if (( CODEXBAR_USAGE_DEBUG == 0 && CLAUDE_STALE_AFTER_SECONDS < 30 )); then
    CLAUDE_STALE_AFTER_SECONDS=30
  fi
  return 0
}

# CODEX'S TWO CLOCKS. Its endpoint fetch (CodexBar, below) used to run every
# @codexbar_stale_after_seconds (120 s) all day, Codex in use or not. Now only
# while Codex is in USE: a turn since the last fetch (codex_used_since), so the numbers can have moved. Otherwise it waits
# @codexbar_codex_stale_after_seconds. That idle clock stays under 15 min:
# CuaNotch calls a block older than 15 min stale (usageStaleAfter), and at
# 900 s its Codex card dimmed for a moment before every fetch; the fast clock
# is what its projection needs (3 samples in 30 min). The per-turn numbers in
# the rollouts' token_counts go to codex-pool.json (codex-pool sync, --tick,
# at most once a minute), which the Codex status module reads. Lazy, like
# Claude's.
CODEX_STALE_AFTER_SECONDS=''
codex_stale_after_seconds() {
  [[ -n "$CODEX_STALE_AFTER_SECONDS" ]] && return 0
  CODEX_STALE_AFTER_SECONDS="$(parse_int_with_default "$(opt_or_env_or_default '@codexbar_codex_stale_after_seconds' 'CODEXBAR_CODEX_STALE_AFTER_SECONDS' '780')" 780)"
  if (( CODEXBAR_USAGE_DEBUG == 0 && CODEX_STALE_AFTER_SECONDS < 30 )); then
    CODEX_STALE_AFTER_SECONDS=30
  fi
  return 0
}
# codex_used_since EPOCH: has a Codex turn reported usage since then? codex-pool
# sync keeps the newest rollout token_count's time (last_activity), resumed old
# threads included. Nothing bash 4 here: UsageBar runs this script with macOS's
# bash 3.2, where `printf %()T` plus set -u would end the whole refresh.
codex_used_since() {
  local last
  last="$(jq -r '(.last_activity // 0) | floor' "${CACHE_DIR}/codex-pool.json" 2>/dev/null || true)"
  [[ "$last" =~ ^[0-9]+$ ]] && (( last > $1 ))
}
CODEX_POOL_BIN="${CODEX_POOL_BIN:-$HOME/.local/bin/codex-pool}"
CODEX_POOL_SYNC_EVERY="${CODEX_POOL_SYNC_EVERY:-60}"
CODEX_POOL_SYNC_MARKER="${CODEX_POOL_SYNC_MARKER:-${CACHE_DIR}/codex-pool.synced}"
CODEX_POOL_IDLE_EVERY="${CODEX_POOL_IDLE_EVERY:-1800}"
CODEX_LIMIT_BIN="${CODEX_LIMIT_BIN:-$HOME/.local/bin/codex-limit}"
CODEX_POOL_STATE="${CODEX_POOL_HOME:-$HOME/.local/state/codex-pool}"

# codex_pool_news MARKER: 0 when something codex-pool reads may have changed
# since MARKER was written: a Codex is running (a codex-session-track record
# whose pid lives), or auth.json, the publisher's raw codex answer or a
# rollout of today or yesterday is newer. Builtins only (kill -0, -nt, globs,
# printf %()T): no fork.
codex_pool_news() {
  local m="$1" d rec pid f day today yday codex_home
  [[ -f "$m" ]] || return 0
  d="${TMUX_ASSISTANT_RESURRECT_DIR:-${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}}"
  d="${d%/}"; [[ "$d" == */tmux-assistant-resurrect ]] || d="$d/tmux-assistant-resurrect"
  for rec in "$d"/codex-*.json; do
    [[ -e "$rec" ]] || continue
    pid="${rec##*/codex-}"; pid="${pid%.json}"
    [[ "$pid" =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null && return 0
  done
  codex_home="${CODEX_HOME:-$HOME/.codex}"
  for f in "$codex_home/auth.json" "${CACHE_DIR}/usage-raw-codex.json"; do
    [[ "$f" -nt "$m" ]] && return 0
  done
  printf -v today '%(%s)T' -1
  for day in "$today" "$(( today - 86400 ))"; do
    printf -v day '%(%Y/%m/%d)T' "$day"
    for f in "$codex_home/sessions/$day"/rollout-*.jsonl; do
      [[ "$f" -nt "$m" ]] && return 0
    done
  done
  return 1
}

# --tick's share of codex-pool: `codex-pool sync --publish` in the background
# once CODEX_POOL_SYNC_EVERY s have passed since the last one (the marker's
# mtime; one stat a tick), and only when codex_pool_news says something
# changed; with no news at most every CODEX_POOL_IDLE_EVERY s (so the
# segment still hides once Codex has been idle 6 h). It reads only rollouts
# that changed and writes codex-pool.json plus the @codex_cli_* / @oai_*
# options (catppuccin-custom/codex_cli.sh, the sidebar). While a swap left
# idle Codex tabs on the old login (codex-pool's sweep.json), it also runs
# `codex-limit sweep`, which restarts them.
codex_pool_sync_if_due() {
  [[ -x "$CODEX_POOL_BIN" ]] || return 0
  provider_enabled codex || return 0
  local now ts=0
  now="$(now_epoch)"
  if [[ -f "$CODEX_POOL_SYNC_MARKER" ]]; then
    ts="$(stat -f %m "$CODEX_POOL_SYNC_MARKER" 2>/dev/null || stat -c %Y "$CODEX_POOL_SYNC_MARKER" 2>/dev/null || echo 0)"
  fi
  [[ "$ts" =~ ^[0-9]+$ ]] || ts=0
  (( now - ts >= CODEX_POOL_SYNC_EVERY || now < ts )) || return 0
  if (( now - ts < ${CODEX_POOL_IDLE_EVERY:-1800} && now >= ts )) && ! codex_pool_news "$CODEX_POOL_SYNC_MARKER"; then
    return 0
  fi
  : >"$CODEX_POOL_SYNC_MARKER" 2>/dev/null || return 0
  ( "$CODEX_POOL_BIN" sync --publish </dev/null >/dev/null 2>&1 & ) 2>/dev/null
  local lim="${CODEX_LIMIT_BIN:-$HOME/.local/bin/codex-limit}"
  if [[ -f "${CODEX_POOL_STATE:-$HOME/.local/state/codex-pool}/sweep.json" && -x "$lim" ]]; then
    ( "$lim" sweep </dev/null >/dev/null 2>&1 & ) 2>/dev/null
  fi
  return 0
}

WEB_TIMEOUT_SECONDS="$(clamp_int_range "$(opt_or_env_or_default '@codexbar_web_timeout' 'CODEXBAR_USAGE_WEB_TIMEOUT' '2')" 1 30)"
AUTH_REQUIRED_COLOR="$(opt_or_env_or_default '@codexbar_auth_required_color' 'CODEXBAR_USAGE_AUTH_REQUIRED_COLOR' '#cba6f7')"
AUTH_REQUIRED_TEXT="$(opt_or_env_or_default '@codexbar_auth_required_text' 'CODEXBAR_USAGE_AUTH_REQUIRED_TEXT' 'Need to log in')"

# The third window ("scoped") is whichever narrower cap the provider reports
# alongside its session and weekly ones. On Claude that is the model-scoped
# weekly limit under .limits[] with kind "weekly_scoped", matched by the
# scope's model display name, case-insensitively and by prefix, so a versioned
# name ("Fable 5.1") still matches. On Codex it is the reserve window in
# .usage.extraRateWindows[]. The KEY is structural ("scoped") and the NAME is
# whatever the provider calls it, published as <family>_label — the key used
# to be "fable", which named one provider's model in a slot the other provider
# fills with something else entirely.
SCOPED_MODEL_NAME="$(opt_or_env_or_default '@codexbar_scoped_model' 'CODEXBAR_USAGE_SCOPED_MODEL' '')"
if [[ -z "${SCOPED_MODEL_NAME:-}" ]]; then
  SCOPED_MODEL_NAME="$(opt_or_env_or_default '@codexbar_fable_model' 'CODEXBAR_USAGE_FABLE_MODEL' 'Fable')"
fi

# Width of the account label in front of the session module (S:), in cells,
# ellipsis included. 0 hides it.
ACCOUNT_LABEL_MAX="$(clamp_int_range "$(opt_or_env_or_default '@codexbar_account_label_max' 'CODEXBAR_USAGE_ACCOUNT_LABEL_MAX' '10')" 0 40)"

# ── Providers ───────────────────────────────────────────────────────────────
#
# TWO AXES, DELIBERATELY SEPARATE.
#
#   @codexbar_providers        which providers get FETCHED. Normally both:
#                              the numbers are cheap to hold and every reader
#                              downstream (the notch's panel, UsageBar's
#                              popover) wants them side by side.
#   @codexbar_display_provider which ONE of them the tmux status line renders.
#                              Three modules is already the whole right-hand
#                              side of the bar; six would be a second bar.
#
# The legacy single-valued @codexbar_provider still works and seeds both, so a
# config that predates this reads exactly as it did.
PROVIDER_PRIMARY='claude'   # whose numbers the TOP LEVEL of usage.json carries

provider_is_known() {
  case "${1:-}" in
    claude|codex) return 0 ;;
    *) return 1 ;;
  esac
}

provider_label_for() {
  case "${1:-}" in
    claude) printf '%s' 'Claude' ;;
    codex)  printf '%s' 'Codex' ;;
    *)      printf '%s' "${1:-}" ;;
  esac
}

# Accepts "claude codex", "claude,codex" or any mix; drops unknown names and
# duplicates while keeping the order the user wrote.
normalize_provider_list() {
  local raw="${1:-}" seen=' ' out='' p
  for p in ${raw//,/ }; do
    provider_is_known "$p" || continue
    [[ "$seen" == *" $p "* ]] && continue
    seen+="$p "
    out+="${out:+ }$p"
  done
  printf '%s' "$out"
}

# Only the legacy OPTION narrows the fetch set; the legacy ENV seeds the
# display provider alone. codexbar-usage-push.sh passes
# CODEXBAR_USAGE_PROVIDER=claude, meaning "display", and when its Stop hook
# found tmux unreachable (@codexbar_providers read empty) that env made the
# fetch set 'claude' only, so write_usage_cache dropped the Codex block from
# usage.json: CuaNotch and UsageBar lost the Codex numbers until the next run.
USAGE_PROVIDER_LEGACY_OPT="$(tmux_opt_or_empty '@codexbar_provider')"
USAGE_PROVIDER_LEGACY="${USAGE_PROVIDER_LEGACY_OPT:-${CODEXBAR_USAGE_PROVIDER:-}}"

USAGE_PROVIDERS="$(normalize_provider_list "$(opt_or_env_or_default '@codexbar_providers' 'CODEXBAR_USAGE_PROVIDERS' '')")"
if [[ -z "${USAGE_PROVIDERS:-}" ]]; then
  USAGE_PROVIDERS="$(normalize_provider_list "$USAGE_PROVIDER_LEGACY_OPT")"
fi
if [[ -z "${USAGE_PROVIDERS:-}" ]]; then
  USAGE_PROVIDERS='claude codex'
fi

provider_enabled() {
  local want="${1:-}" p
  for p in $USAGE_PROVIDERS; do
    [[ "$p" == "$want" ]] && return 0
  done
  return 1
}

DISPLAY_PROVIDER="$(opt_or_env_or_default '@codexbar_display_provider' 'CODEXBAR_USAGE_DISPLAY_PROVIDER' '')"
provider_is_known "$DISPLAY_PROVIDER" || DISPLAY_PROVIDER=''
if [[ -z "${DISPLAY_PROVIDER:-}" ]] && provider_is_known "$USAGE_PROVIDER_LEGACY"; then
  DISPLAY_PROVIDER="$USAGE_PROVIDER_LEGACY"
fi
if [[ -z "${DISPLAY_PROVIDER:-}" ]] || ! provider_enabled "$DISPLAY_PROVIDER"; then
  DISPLAY_PROVIDER="${USAGE_PROVIDERS%% *}"
fi

# Per-provider file layout. The PRIMARY provider keeps the unsuffixed names,
# because those three names are a cross-repo contract: CuaNotch and UsageBar
# both read them and neither writes them (dev/check-invariants §17 in cua-notch
# pins them against this script). A second provider gets suffixed files with
# identical INTERNAL shape — same short history keys, same fields — so every
# reader is one filename away from handling any number of providers.
history_file_for() {
  if [[ "${1:-}" == "$PROVIDER_PRIMARY" ]]; then
    printf '%s' "$HISTORY_FILE"
  else
    printf '%s' "${CACHE_DIR}/usage-history-${1}.jsonl"
  fi
}

raw_file_for() {
  if [[ "${1:-}" == "$PROVIDER_PRIMARY" ]]; then
    printf '%s' "${CACHE_DIR}/usage-raw.json"
  else
    printf '%s' "${CACHE_DIR}/usage-raw-${1}.json"
  fi
}

backoff_file_for() {
  printf '%s' "${CACHE_DIR}/refresh_backoff_${1}"
}

# Everything that is per-provider state — which history file pacing reads,
# which backoff ladder a failure arms, what the log line says — hangs off this
# one setter, so a caller switches providers in a single call and cannot half
# switch (the bug shape when three globals are set at three call sites).
ACTIVE_PROVIDER=''
ACTIVE_HISTORY_FILE="$HISTORY_FILE"
BACKOFF_FILE="$(backoff_file_for "$DISPLAY_PROVIDER")"

select_provider() {
  ACTIVE_PROVIDER="${1:-}"
  ACTIVE_HISTORY_FILE="$(history_file_for "$ACTIVE_PROVIDER")"
  BACKOFF_FILE="$(backoff_file_for "$ACTIVE_PROVIDER")"
}

select_provider "$DISPLAY_PROVIDER"

# ── Which Claude account ────────────────────────────────────────────────────
#
# Claude's numbers belong to ONE ACCOUNT, and the logged-in account can change
# under this script: claude-swap (cswap, driven every 60s by the cswap-auto
# LaunchAgent) fails over between accounts by rewriting the Keychain login
# "Claude Code-credentials" AND ~/.claude.json's oauthAccount in one
# transaction, under Claude Code's own credential and config locks
# (claude_swap/switcher.py, _perform_switch). /login rewrites the same key. So
# ~/.claude.json is the cheap, authoritative answer to "whose numbers are
# these": one ~6 ms jq read on every status refresh, never the ~0.15 s Python
# `cswap status`, and nothing at all to wait on when cswap is not installed.
#
# Before this, nothing that holds the numbers knew which account they were
# for, and a switch could leave the bar on the OLD account's usage:
#
#   usage.json      only re-fetched once fetched_at aged past the poll
#                   interval (@codexbar_stale_after_seconds then; Claude has
#                   @codexbar_claude_stale_after_seconds now), and not before the claude
#                   backoff ladder ran out — a ladder the old account's
#                   rate_limit_error had usually just armed at 5 minutes, and
#                   that climbs to an hour. The token itself was never the
#                   problem: every fetch re-reads it from the Keychain.
#   claude-live.json  Claude Code's per-turn numbers, merged by "same window:
#                   higher wins, else the later window wins". The old
#                   account's 90% outranks the new account's 3% whenever the
#                   two windows end within 10 minutes of each other or the old
#                   one ends later, and the reading sticks until that window
#                   ends — up to 7 days for the weekly one. An idle session
#                   also repaints its last (old-account) reading forever.
#
# Now: the Claude block records the account it was fetched for (`account`,
# `account_email`); a block for another account is due at once and is drawn
# as "--%" rather than as the new account's usage; the first tick to see a
# new account clears the claude backoff ladder, since that ladder was the old
# token's (the usage endpoint's budget is per token); the live sample is
# stamped with its account, and codexbar-usage-live.sh fences off the old
# account's windows so an idle session cannot write them back.
#
# The key is the lower-cased email plus "/<organization uuid>": cswap tells
# slots apart by both, and one email can hold two subscriptions. A missing or
# unreadable ~/.claude.json gives an empty key, and with no key nothing is
# keyed — the cache behaves exactly as it did before.
CLAUDE_ACCOUNT_KEY=''
CLAUDE_ACCOUNT_EMAIL=''
CLAUDE_ACCOUNT_ORG=''
CLAUDE_ACCOUNT_LOADED=0

# The jq program that turns ~/.claude.json into "key<US>email<US>org".
# codexbar-usage-live.sh computes the same key with the same expression;
# change both or neither.
CLAUDE_ACCOUNT_JQ='(.oauthAccount // {}) as $a
  | (($a.emailAddress // "") | tostring) as $e
  | (($a.organizationUuid // "") | tostring) as $o
  | [ (if $e == "" then "" else ($e | ascii_downcase) + (if $o == "" then "" else "/" + $o end) end),
      $e, $o ] | join("\u001f")'

# Always re-reads the file. refresh_one_provider calls it on both sides of a
# fetch to catch a switch that lands mid-request.
read_claude_account() {
  CLAUDE_ACCOUNT_KEY=''
  CLAUDE_ACCOUNT_EMAIL=''
  CLAUDE_ACCOUNT_ORG=''
  CLAUDE_ACCOUNT_LOADED=1
  [[ -f "$CLAUDE_GLOBAL_CONFIG" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0

  local line
  line="$(jq -r "$CLAUDE_ACCOUNT_JQ" "$CLAUDE_GLOBAL_CONFIG" 2>/dev/null || true)"
  [[ -n "${line:-}" ]] || return 0
  IFS=$'\x1f' read -r CLAUDE_ACCOUNT_KEY CLAUDE_ACCOUNT_EMAIL CLAUDE_ACCOUNT_ORG <<<"$line" || true
  return 0
}

# Once per process; every reader inside one tick agrees on one answer.
load_claude_account() {
  (( CLAUDE_ACCOUNT_LOADED == 1 )) && return 0
  read_claude_account
}

# The account Claude's block in usage.json was fetched for, in
# CLAUDE_BLOCK_ACCOUNT: empty for a block written before blocks were keyed,
# or when there is no block. Read once and remembered until write_usage_cache
# rewrites the file (it resets CLAUDE_BLOCK_ACCOUNT_LOADED), since a tick asks
# up to three times. A global, not stdout: a $(...) caller would cache in a
# subshell and remember nothing.
CLAUDE_BLOCK_ACCOUNT=''
CLAUDE_BLOCK_ACCOUNT_LOADED=0
load_claude_block_account() {
  (( CLAUDE_BLOCK_ACCOUNT_LOADED == 1 )) && return 0
  CLAUDE_BLOCK_ACCOUNT=''
  CLAUDE_BLOCK_ACCOUNT_LOADED=1
  [[ -f "$CACHE_FILE" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0
  CLAUDE_BLOCK_ACCOUNT="$(jq -r '.providers.claude.account // empty | strings' "$CACHE_FILE" 2>/dev/null || true)"
  return 0
}

# True when Claude's block holds ANOTHER account's numbers: both sides known
# and different. A block with no recorded account is not "another account" —
# it is what every cache looked like before this, and drawing it as "--%"
# until the first keyed fetch would blank the bar on upgrade for nothing.
claude_block_is_other_account() {
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_KEY" ]] || return 1
  load_claude_block_account
  [[ -n "$CLAUDE_BLOCK_ACCOUNT" && "$CLAUDE_BLOCK_ACCOUNT" != "$CLAUDE_ACCOUNT_KEY" ]]
}

# True when Claude's block should be re-fetched for the current account no
# matter how fresh it is: another account's, or not keyed yet.
claude_block_needs_account_refetch() {
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_KEY" ]] || return 1
  load_claude_block_account
  [[ "$CLAUDE_BLOCK_ACCOUNT" != "$CLAUDE_ACCOUNT_KEY" ]]
}

# A live sample is usable when it is stamped with the current account, or not
# stamped at all (written before stamping existed, or with no ~/.claude.json).
live_sample_is_current_account() {
  local sample="${1:-}" account
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_KEY" ]] || return 0
  account="$(printf '%s' "$sample" | jq -r '.account // empty | strings' 2>/dev/null || true)"
  [[ -z "${account:-}" || "$account" == "$CLAUDE_ACCOUNT_KEY" ]]
}

# The short name drawn in front of S:. The cswap alias for this account when
# one is set (sequence.json is cswap's own slot table, read directly — the
# same data `cswap list --json` prints, without starting Python), else the
# email's local part. Squeezed to [A-Za-z0-9._+-] — it lands in a tmux format,
# where ',', '#', '}' and '%' all mean something — and cut to
# ACCOUNT_LABEL_MAX cells with an ellipsis. Empty when there is no login, or
# the label is turned off.
claude_account_label() {
  (( ACCOUNT_LABEL_MAX > 0 )) || return 0
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_EMAIL" ]] || return 0

  local label='' alias=''
  if [[ -f "$CSWAP_SEQUENCE_FILE" ]] && command -v jq >/dev/null 2>&1; then
    alias="$(jq -r --arg e "$CLAUDE_ACCOUNT_EMAIL" --arg o "$CLAUDE_ACCOUNT_ORG" '
      [ (.accounts // {})[]? | objects
        | select(((.email // "") | tostring | ascii_downcase) == ($e | ascii_downcase))
        | select($o == "" or ((.organizationUuid // "") | tostring) == "" or .organizationUuid == $o)
        | (.alias // "") | strings | select(length > 0) ] | first // empty
    ' "$CSWAP_SEQUENCE_FILE" 2>/dev/null || true)"
    alias="$(printf '%s' "$alias" | tr ' ' '-' | LC_ALL=C tr -cd 'A-Za-z0-9._+-')"
  fi
  label="$alias"
  if [[ -z "$label" ]]; then
    label="$(printf '%s' "${CLAUDE_ACCOUNT_EMAIL%%@*}" | LC_ALL=C tr -cd 'A-Za-z0-9._+-')"
  fi
  [[ -n "$label" ]] || return 0

  if (( ${#label} > ACCOUNT_LABEL_MAX )); then
    if (( ACCOUNT_LABEL_MAX >= 2 )); then
      label="${label:0:$(( ACCOUNT_LABEL_MAX - 1 ))}…"
    else
      label="${label:0:$ACCOUNT_LABEL_MAX}"
    fi
  fi
  printf '%s' "$label"
}

# Notice a switch ONCE: the first caller to see an account other than the one
# recorded clears the claude backoff ladder (it was armed against the old
# token, and the new one has its own budget) and records the new account.
# The first sighting ever — a fresh install, or the upgrade to this — records
# and resets nothing. Racing callers both clearing the ladder is harmless.
note_claude_account_switch() {
  provider_enabled claude || return 0
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_KEY" ]] || return 0

  local previous=''
  previous="$(cat "$CLAUDE_ACCOUNT_MARKER" 2>/dev/null || true)"
  [[ "$previous" == "$CLAUDE_ACCOUNT_KEY" ]] && return 0

  mkdir -p "$CACHE_DIR" 2>/dev/null || return 0
  local tmp
  tmp="$(mktemp "${CLAUDE_ACCOUNT_MARKER}.tmp.XXXXXX" 2>/dev/null)" || return 0
  if printf '%s\n' "$CLAUDE_ACCOUNT_KEY" >"$tmp" 2>/dev/null && mv -f "$tmp" "$CLAUDE_ACCOUNT_MARKER" 2>/dev/null; then
    :
  else
    rm -f "$tmp" 2>/dev/null || true
    return 0
  fi

  [[ -n "$previous" ]] || return 0
  log_info "account[claude]: switched ${previous} -> ${CLAUDE_ACCOUNT_KEY}; clearing the claude backoff and re-fetching"
  rm -f "$(backoff_file_for claude)" 2>/dev/null || true
  return 0
}

USAGE_LOG_MAX_BYTES=$(( 256 * 1024 ))

rotate_log_if_oversized() {
  [[ -f "$USAGE_REFRESH_LOG_FILE" ]] || return 0

  local size
  size="$(stat -f %z "$USAGE_REFRESH_LOG_FILE" 2>/dev/null || stat -c %s "$USAGE_REFRESH_LOG_FILE" 2>/dev/null || echo 0)"
  [[ "$size" =~ ^[0-9]+$ ]] || return 0
  (( size > USAGE_LOG_MAX_BYTES )) || return 0

  mv -f "$USAGE_REFRESH_LOG_FILE" "${USAGE_REFRESH_LOG_FILE}.1" 2>/dev/null || true
}

log_line() {
  local level="${1:-INFO}" msg="${2:-}"
  mkdir -p "$CACHE_DIR" 2>/dev/null || true
  rotate_log_if_oversized
  printf '%s pid=%s [%s] %s\n' \
    "$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || date '+%Y-%m-%dT%H:%M:%S%z')" \
    "$$" "$level" "$msg" \
    >>"$USAGE_REFRESH_LOG_FILE" 2>/dev/null || true
}

log_info()  { log_line INFO  "${1:-}"; }
log_warn()  { log_line WARN  "${1:-}"; }
log_error() { log_line ERROR "${1:-}"; }

log_debug() {
  [[ -n "${CODEXBAR_USAGE_DEBUG:-}" && "${CODEXBAR_USAGE_DEBUG:-}" != "0" ]] || return 0
  log_line DEBUG "${1:-}"
}

truncate_msg() {
  local msg="${1:-}" max="${2:-200}"
  msg="${msg//$'\n'/\\n}"
  msg="${msg//$'\r'/}"
  if (( ${#msg} > max )); then
    msg="${msg:0:max}..."
  fi
  printf '%s' "$msg"
}

log_debug_trunc() { log_debug "$(truncate_msg "${1:-}" "${2:-200}")"; }
log_warn_trunc()  { log_warn  "$(truncate_msg "${1:-}" "${2:-200}")"; }
log_error_trunc() { log_error "$(truncate_msg "${1:-}" "${2:-200}")"; }

debug_flash_codex_icons() {
  (( CODEXBAR_USAGE_DEBUG != 0 )) || return 0
  command -v tmux >/dev/null 2>&1 || return 0

  local flash_color
  flash_color="$(tmux_opt_or_empty '@codexbar_debug_flash_color')"
  if [[ -z "${flash_color:-}" ]]; then
    flash_color='default'
  fi

  local prev_session prev_weekly prev_scoped nonce
  prev_session="$(tmux show-option -gqv @codex_session_color 2>/dev/null || true)"
  prev_weekly="$(tmux show-option -gqv @codex_weekly_color 2>/dev/null || true)"
  prev_scoped="$(tmux show-option -gqv @codex_scoped_color 2>/dev/null || true)"

  nonce="$(date +%s%N 2>/dev/null || date +%s)"

  tmux set-option -gq @codexbar_debug_flash_nonce "$nonce" >/dev/null 2>&1 || true
  tmux set-option -gq @codexbar_debug_flash_prev_session_color "$prev_session" >/dev/null 2>&1 || true
  tmux set-option -gq @codexbar_debug_flash_prev_weekly_color "$prev_weekly" >/dev/null 2>&1 || true
  tmux set-option -gq @codexbar_debug_flash_prev_scoped_color "$prev_scoped" >/dev/null 2>&1 || true

  tmux set-option -gq @codex_session_color "$flash_color" >/dev/null 2>&1 || true
  tmux set-option -gq @codex_weekly_color "$flash_color" >/dev/null 2>&1 || true
  tmux set-option -gq @codex_scoped_color "$flash_color" >/dev/null 2>&1 || true
  tmux refresh-client -S >/dev/null 2>&1 || true
  log_debug "flash: on color=${flash_color}"

  tmux run-shell -b "sleep 0.5; n=\$(tmux show-option -gqv @codexbar_debug_flash_nonce 2>/dev/null); [ \"\$n\" = \"$nonce\" ] || exit 0; fc='$flash_color'; cs=\$(tmux show-option -gqv @codex_session_color 2>/dev/null || true); cw=\$(tmux show-option -gqv @codex_weekly_color 2>/dev/null || true); csc=\$(tmux show-option -gqv @codex_scoped_color 2>/dev/null || true); s=\$(tmux show-option -gqv @codexbar_debug_flash_prev_session_color 2>/dev/null); w=\$(tmux show-option -gqv @codexbar_debug_flash_prev_weekly_color 2>/dev/null); f=\$(tmux show-option -gqv @codexbar_debug_flash_prev_scoped_color 2>/dev/null); if [ \"\$cs\" = \"\$fc\" ]; then if [ -n \"\$s\" ]; then tmux set-option -gq @codex_session_color \"\$s\"; else tmux set-option -gu @codex_session_color; fi; fi; if [ \"\$cw\" = \"\$fc\" ]; then if [ -n \"\$w\" ]; then tmux set-option -gq @codex_weekly_color \"\$w\"; else tmux set-option -gu @codex_weekly_color; fi; fi; if [ \"\$csc\" = \"\$fc\" ]; then if [ -n \"\$f\" ]; then tmux set-option -gq @codex_scoped_color \"\$f\"; else tmux set-option -gu @codex_scoped_color; fi; fi; tmux refresh-client -S;" >/dev/null 2>&1 || true
}

script_abs_path() {
  local script="$0"
  if [[ "$script" != /* ]]; then
    script="$(cd -- "$(dirname -- "$script")" && pwd)/$(basename -- "$script")"
  fi
  printf '%s' "$script"
}

debug_flash_loop_nonce_opt='@codexbar__debug_flash_loop_nonce'
debug_update_counter_opt='@codexbar__debug_update_counter'

debug_flash_loop_enabled() {
  (( CODEXBAR_USAGE_DEBUG != 0 )) || return 1
  command -v tmux >/dev/null 2>&1 || return 1
  (( STALE_AFTER_SECONDS > 0 )) || return 1
  return 0
}

schedule_debug_flash_tick() {
  local nonce="${1:-}" period="${2:-0}"

  [[ -n "${nonce:-}" ]] || return 0
  [[ "$period" =~ ^[0-9]+$ ]] || return 0
  (( period > 0 )) || return 0

  local script
  script="$(script_abs_path)"

  tmux run-shell -b "sleep $period; n=\$(tmux show-option -gqv $debug_flash_loop_nonce_opt 2>/dev/null || true); [ \"\$n\" = \"$nonce\" ] || exit 0; \"$script\" --debug-flash-tick \"$nonce\" >/dev/null 2>&1" >/dev/null 2>&1 || true
}

start_debug_flash_loop_if_needed() {
  command -v tmux >/dev/null 2>&1 || return 0

  if (( CODEXBAR_USAGE_DEBUG == 0 )); then
    return 0
  fi

  if ! debug_flash_loop_enabled; then
    tmux set-option -gu $debug_flash_loop_nonce_opt >/dev/null 2>&1 || true

    local prev_counter
    prev_counter="$(tmux show-option -gqv "$debug_update_counter_opt" 2>/dev/null || true)"
    if [[ -n "${prev_counter:-}" && "${prev_counter:-}" != "0" ]]; then
      tmux set-option -gq "$debug_update_counter_opt" 0 >/dev/null 2>&1 || true
    fi

    return 0
  fi

  local existing
  existing="$(tmux show-option -gqv $debug_flash_loop_nonce_opt 2>/dev/null || true)"
  [[ -n "${existing:-}" ]] && return 0

  local nonce
  nonce="$(date +%s%N 2>/dev/null || date +%s)"

  tmux set-option -gq $debug_flash_loop_nonce_opt "$nonce" >/dev/null 2>&1 || true
  log_debug "flash-loop: start nonce=${nonce} period=${STALE_AFTER_SECONDS}"

  schedule_debug_flash_tick "$nonce" "$STALE_AFTER_SECONDS"
}

debug_flash_tick() {
  local expected_nonce="${1:-}"

  command -v tmux >/dev/null 2>&1 || return 0
  [[ -n "${expected_nonce:-}" ]] || return 0

  local current
  current="$(tmux show-option -gqv $debug_flash_loop_nonce_opt 2>/dev/null || true)"
  [[ -n "${current:-}" && "$current" == "$expected_nonce" ]] || return 0

  if ! debug_flash_loop_enabled; then
    tmux set-option -gu $debug_flash_loop_nonce_opt >/dev/null 2>&1 || true
    log_debug "flash-loop: stop"
    return 0
  fi

  debug_flash_codex_icons
  schedule_debug_flash_tick "$expected_nonce" "$STALE_AFTER_SECONDS"
}

LOCK_STALE_SECONDS=120

# A status redraw fires --tick on tmux's status-interval (a few seconds). A gap
# between consecutive ticks far larger than that means the host was suspended
# (laptop sleep) or the client was detached; either way any refresh backoff
# armed beforehand is stale and no longer reflects current network health. Used
# to clear backoff once on resume so auto-refresh recovers without prefix+u.
WAKE_GAP_SECONDS=60

usage() {
  printf '%s\n' "Usage: $0 {session|weekly|scoped|--refresh|--publish|--merge-live|--tick|--auth-required|--login|--debug-flash-tick <nonce>}" >&2
}

now_epoch() {
  date +%s
}

# Backoff state to avoid spawning refresh every status tick when
# remote refresh keeps failing (battery/network friendly).
# Format: "fail_count next_allowed_epoch" (plain text, no jq required).
read_refresh_backoff() {
  local fail_count next_allowed

  if [[ -f "$BACKOFF_FILE" ]]; then
    read -r fail_count next_allowed <"$BACKOFF_FILE" 2>/dev/null || true
  fi

  if [[ -z "${fail_count:-}" || ! "$fail_count" =~ ^[0-9]+$ ]]; then
    fail_count=0
  fi
  if [[ -z "${next_allowed:-}" || ! "$next_allowed" =~ ^[0-9]+$ ]]; then
    next_allowed=0
  fi

  printf '%s %s\n' "$fail_count" "$next_allowed"
}

refresh_backoff_delay_seconds() {
  local fail_count="${1:-0}"
  if [[ -z "${fail_count:-}" || ! "$fail_count" =~ ^[0-9]+$ ]]; then
    fail_count=0
  fi

  case "$fail_count" in
    0|1) printf '%s' 60 ;;
    2)   printf '%s' 120 ;;
    3)   printf '%s' 300 ;;
    4)   printf '%s' 600 ;;
    5)   printf '%s' 1800 ;;
    *)   printf '%s' 3600 ;;
  esac
}

reset_refresh_backoff() {
  rm -f "$BACKOFF_FILE" 2>/dev/null || true
}

# $1 (optional): the lowest rung this failure may land on, for failures that
# are known to need more than the 60s first step.
record_refresh_backoff_failure() {
  mkdir -p "$CACHE_DIR" 2>/dev/null || true

  local fail_count next_allowed now delay min_rung="${1:-0}"
  read -r fail_count next_allowed < <(read_refresh_backoff)

  fail_count=$(( fail_count + 1 ))
  (( fail_count >= min_rung )) || fail_count=$min_rung
  delay="$(refresh_backoff_delay_seconds "$fail_count")"
  now="$(now_epoch)"
  next_allowed=$(( now + delay ))

  log_warn "backoff: fail_count=${fail_count} next_attempt_in=${delay}s provider=${ACTIVE_PROVIDER}"

  # Write atomically (mktemp + mv) so a concurrent reader in read_refresh_backoff
  # — which does not hold any lock — never observes a truncated/half-written
  # file and mis-evaluates the backoff gate. Mirrors the cache write below.
  umask 077
  local bo_tmp
  if bo_tmp="$(mktemp "${BACKOFF_FILE}.tmp.XXXXXX" 2>/dev/null)"; then
    if printf '%s %s\n' "$fail_count" "$next_allowed" >"$bo_tmp" 2>/dev/null \
       && mv -f "$bo_tmp" "$BACKOFF_FILE" 2>/dev/null; then
      :
    else
      rm -f "$bo_tmp" 2>/dev/null || true
      printf '%s %s\n' "$fail_count" "$next_allowed" >"$BACKOFF_FILE" 2>/dev/null || true
    fi
  else
    printf '%s %s\n' "$fail_count" "$next_allowed" >"$BACKOFF_FILE" 2>/dev/null || true
  fi
}

refresh_fail() {
  record_refresh_backoff_failure
  return 1
}

iso_utc_to_epoch() {
  local iso="${1:-}"
  [[ -n "$iso" ]] || return 1

  # Fractional seconds round to the nearest second, never truncate: the
  # endpoint says '…T17:59:59.9xx' for the window Claude Code's live sample
  # calls …T18:00:00, and truncating stored one window as both X-1 and X, so
  # pace_recent_rate saw only part of its history (2026-10-22). Same rule in
  # the jq `epoch` defs (POOL_PACE_JQ, adopt_cswap_claude).
  local round_up=0
  if [[ "$iso" =~ ^([0-9-]+T[0-9:]+)\.([0-9]+)(.*)$ ]]; then
    iso="${BASH_REMATCH[1]}${BASH_REMATCH[3]}"
    [[ "${BASH_REMATCH[2]:0:1}" == [5-9] ]] && round_up=1
  fi
  iso="${iso/+00:00/Z}"

  local epoch
  epoch="$(date -u -j -f '%Y-%m-%dT%H:%M:%SZ' "$iso" +%s 2>/dev/null || true)"
  if [[ -z "${epoch:-}" ]]; then
    if date -u -d "$iso" +%s >/dev/null 2>&1; then
      epoch="$(date -u -d "$iso" +%s 2>/dev/null || true)"
    fi
  fi

  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1
  printf '%s' "$(( epoch + round_up ))"
}

codex_reset_description_to_epoch() {
  local description="${1:-}" now="${2:-}" window_minutes="${3:-}"

  [[ -n "$description" ]] || return 1
  [[ "$now" =~ ^[0-9]+$ ]] || return 1

  # Normalize CodexBar/OpenAI copy like "Resets 7:38 PM". The app may use a
  # narrow no-break space before AM/PM, so collapse whitespace before parsing.
  description="${description#Resets }"
  description="$(printf '%s' "$description" | tr '\302\240\342\200\257' '   ' | awk '{gsub(/[[:space:]]+/, " "); sub(/^ /, ""); sub(/ $/, ""); print}')"

  local time_part
  time_part="$(printf '%s' "$description" | awk 'match($0, /[0-9]{1,2}:[0-9]{2} ?[AP]M/) { print substr($0, RSTART, RLENGTH); exit }')"
  [[ -n "${time_part:-}" ]] || return 1

  local today epoch
  today="$(date -r "$now" '+%Y-%m-%d' 2>/dev/null || date -d "@$now" '+%Y-%m-%d' 2>/dev/null || true)"
  [[ -n "${today:-}" ]] || return 1

  epoch="$(date -j -f '%Y-%m-%d %I:%M %p' "$today $time_part" +%s 2>/dev/null || true)"
  if [[ -z "${epoch:-}" ]]; then
    epoch="$(date -d "$today $time_part" +%s 2>/dev/null || true)"
  fi
  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1

  # If today's occurrence already passed, it is tomorrow's reset. Keep the
  # result bounded by the advertised window to avoid confusing weekly text with
  # a session reset.
  if (( epoch <= now )); then
    epoch=$(( epoch + 86400 ))
  fi

  if [[ "$window_minutes" =~ ^[0-9]+$ ]]; then
    local duration delta
    duration=$(( window_minutes * 60 ))
    delta=$(( epoch - now ))
    (( duration > 0 && delta <= duration )) || return 1
  fi

  printf '%s' "$epoch"
}

clamp_0_100_int() {
  local raw="$1" int

  if [[ "$raw" == *.* ]]; then
    int="${raw%%.*}"
  else
    int="$raw"
  fi

  if ! [[ "$int" =~ ^-?[0-9]+$ ]]; then
    return 1
  fi

  if (( int < 0 )); then
    int=0
  elif (( int > 100 )); then
    int=100
  fi

  printf '%s' "$int"
}

color_for_used_percent() {
  local used="$1"
  if (( used <= 49 )); then
    printf '%s' 'green'
  elif (( used <= 79 )); then
    printf '%s' 'yellow'
  else
    printf '%s' 'red'
  fi
}

# ── One-off usage events ────────────────────────────────────────────────────
#
# A provider sometimes changes what work costs for a while ("2x usage until
# Jan 3": the same work fills the limits half as fast). An even pace is even
# WORK, so while such an event covers only part of a window the straight line
# bends: an hour inside it should spend `cost` as many points as an hour
# outside. Nobody keeps the list: usage-events-sync.py finds the events on the
# providers' own pages (events_sync_if_due) and writes usage-events.json:
#
#   {events: [{provider, label, from, until, cost}]}   from/until ISO UTC ("...Z");
#   cost: points per unit of work against normal (0.5 = a 2x promotion)
#
# Everywhere the pace math took a length of time it takes the EFFORT of that
# span instead: effort(a,b) = (b - a) + sum of (cost - 1) x overlap. With no
# event near, or one covering the whole window, every answer is the plain one.
# Events for one provider must not overlap (a later one that does is dropped),
# and rows that do not parse are ignored. An event more than 8 days off cannot
# touch a window open now and is left out, so an old row is harmless.
#
# Published as `rates` [{from, until, cost, label}] on each <family>_pace, only
# when there are any: UsageBar and CuaNotch evaluate the same formula live.
#
# load_usage_rates PROVIDER NOW answers in USAGE_RATES_JSON and, for awk,
# USAGE_RATES ("from:until:cost ...").
USAGE_EVENTS_FILE="${CODEXBAR_USAGE_EVENTS_FILE:-${CACHE_DIR}/usage-events.json}"
USAGE_RATES_JSON='[]'
USAGE_RATES=''
load_usage_rates() {
  local provider="$1" now="$2" line
  USAGE_RATES_JSON='[]'
  USAGE_RATES=''
  [[ -f "$USAGE_EVENTS_FILE" && "$now" =~ ^[0-9]+$ ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0
  line="$(jq -r --arg p "$provider" --argjson now "$now" '
    [ (if type == "object" then .events else null end) | arrays | .[] | objects | select(.provider == $p)
      | {from: (.from | fromdateiso8601? // null), until: (.until | fromdateiso8601? // null),
         cost, label: (.label // "" | tostring)}
      | select(.from != null and .until != null and (.cost | type) == "number")
      | select(.from < .until and .cost > 0 and .cost <= 10)
      | select(.until > $now - 691200 and .from < $now + 691200) ]
    | sort_by(.from)
    | reduce .[] as $e ([]; if length > 0 and $e.from < .[-1].until then . else . + [$e] end)
    | tojson + "\u001f" + (map("\(.from):\(.until):\(.cost)") | join(" "))
  ' "$USAGE_EVENTS_FILE" 2>/dev/null || true)"
  [[ "$line" == '['*$'\x1f'* ]] || return 0
  USAGE_RATES_JSON="${line%%$'\x1f'*}"
  USAGE_RATES="${line#*$'\x1f'}"
}

# --tick's share: look for new events every 6 hours, in the background. The
# marker is touched here first, so a slow run is not started twice; the script
# back-dates it to retry sooner after a failure.
USAGE_EVENTS_SYNC_BIN="${HOME}/.config/tmux/scripts/usage-events-sync.py"
USAGE_EVENTS_SYNC_MARKER="${CACHE_DIR}/usage-events.synced"
events_sync_if_due() {
  [[ -x "$USAGE_EVENTS_SYNC_BIN" ]] || return 0
  local now ts=0
  now="$(now_epoch)"
  if [[ -f "$USAGE_EVENTS_SYNC_MARKER" ]]; then
    ts="$(stat -f %m "$USAGE_EVENTS_SYNC_MARKER" 2>/dev/null || stat -c %Y "$USAGE_EVENTS_SYNC_MARKER" 2>/dev/null || echo 0)"
  fi
  (( now - ts >= 21600 || now < ts )) || return 0
  : >"$USAGE_EVENTS_SYNC_MARKER" 2>/dev/null || return 0
  ( "$USAGE_EVENTS_SYNC_BIN" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
  return 0
}

# awk: effort(a, b), and advance(t, need): the moment `need` effort after t.
# Both read -v rates="$USAGE_RATES".
USAGE_EFFORT_AWK='
  function rates_load() { if (!rates_ok) { rates_n = split(rates, rates_rows, " "); rates_ok = 1 } }
  function effort(a, b,   i, x, f, u, e) {
    rates_load(); e = b - a
    for (i = 1; i <= rates_n; i++) {
      split(rates_rows[i], x, ":")
      f = x[1] + 0; if (f < a) f = a
      u = x[2] + 0; if (u > b) u = b
      if (u > f) e += (x[3] - 1) * (u - f)
    }
    return e
  }
  function advance(t, need,   i, x) {
    rates_load()
    for (i = 1; i <= rates_n; i++) {
      split(rates_rows[i], x, ":")
      if (x[2] + 0 <= t) continue
      if (x[1] + 0 > t) {
        if (need <= x[1] - t) return t + need
        need -= x[1] - t; t = x[1] + 0
      }
      if (need <= (x[2] - t) * x[3]) return t + need / x[3]
      need -= (x[2] - t) * x[3]; t = x[2] + 0
    }
    return t + need
  }
'

# Compute signed pacing delta in percentage points: actual_used% - expected_used%
# at the current point in the window. Positive => over pace, negative => under pace.
# Prints a signed integer like "+5" or "-3" on success; prints nothing when the
# pace is not computable (window not started, just-reset, missing fields, etc.).
pace_delta() {
  local actual_used_percent="$1" window_minutes="$2" resets_at="$3" now="$4"

  [[ "$actual_used_percent" =~ ^[0-9]+$ ]] || return 0
  [[ "$window_minutes" =~ ^[0-9]+$ ]] || return 0
  [[ "$resets_at" =~ ^[0-9]+$ ]] || return 0
  [[ "$now" =~ ^[0-9]+$ ]] || return 0

  local duration time_until_reset elapsed
  duration=$(( window_minutes * 60 ))
  (( duration > 0 )) || return 0

  time_until_reset=$(( resets_at - now ))

  (( time_until_reset > 0 )) || return 0

  if (( time_until_reset > duration )); then
    return 0
  fi

  elapsed=$(( duration - time_until_reset ))
  if (( elapsed < 0 )); then
    elapsed=0
  elif (( elapsed > duration )); then
    elapsed=$duration
  fi

  if (( elapsed == 0 && actual_used_percent > 0 )); then
    return 0
  fi

  awk -v a="$actual_used_percent" -v now="$now" -v reset="$resets_at" -v d="$duration" \
      -v rates="${USAGE_RATES:-}" "$USAGE_EFFORT_AWK"'BEGIN {
    if (d <= 0) { exit }
    expected = effort(reset - d, now) / effort(reset - d, reset) * 100
    delta = a - expected
    if (delta < 0) { sign = "-"; delta = -delta } else { sign = "+" }
    printf "%s%d", sign, int(delta + 0.5)
  }'
}

# Format the pacing delta as a status-bar suffix like " (+5%)" or " (-3%)".
# Prints nothing when pace_delta is not computable.
pace_suffix() {
  local delta
  delta="$(pace_delta "$@")"
  [[ -n "$delta" ]] || return 0
  printf ' (%s%%)' "$delta"
}

# Map a signed pacing delta (in percentage points) to a status-bar color.
# Thresholds: delta <= 5 green, <= 15 yellow, > 15 red.
# Returns 1 (and prints nothing) if the delta is not a parseable integer.
color_for_pace_delta() {
  local delta="$1"
  [[ "$delta" =~ ^[+-]?[0-9]+$ ]] || return 1

  if (( delta <= 5 )); then
    printf '%s' 'green'
  elif (( delta <= 15 )); then
    printf '%s' 'yellow'
  else
    printf '%s' 'red'
  fi
}

# Pure pace color for a usage window: pacing-delta-based when pacing math is
# computable, absolute-usage color otherwise (e.g., right after a reset, or when
# window/resets_at fields are missing). Published as <family>_pace_color.
pace_color_for_window() {
  local used="$1" window_minutes="$2" resets_at="$3" now="$4"

  local delta color
  delta="$(pace_delta "$used" "$window_minutes" "$resets_at" "$now")"
  if [[ -n "$delta" ]]; then
    if color="$(color_for_pace_delta "$delta")"; then
      printf '%s' "$color"
      return 0
    fi
  fi

  color_for_used_percent "$used"
}

# Level thresholds: how close the window is to running out, regardless of pace.
# Defaults match CuaNotch's warnPct/criticalPct so the two surfaces agree.
LEVEL_WARN_PERCENT="$(clamp_int_range "$(opt_or_env_or_default '@codexbar_warn_percent' 'CODEXBAR_USAGE_WARN_PERCENT' '80')" 1 100)"
LEVEL_CRITICAL_PERCENT="$(clamp_int_range "$(opt_or_env_or_default '@codexbar_critical_percent' 'CODEXBAR_USAGE_CRITICAL_PERCENT' '95')" 1 100)"

color_rank() {
  case "${1:-}" in
    red)    printf '%s' 2 ;;
    yellow) printf '%s' 1 ;;
    *)      printf '%s' 0 ;;
  esac
}

# Pick the status-bar color for a usage window: the worse of the pace color and
# the level band, with one escalation — ahead of pace AND near the end is red,
# because the lead no longer fits in what's left. 100% is always red: a +11%
# pace reads "a bit ahead", but there is nothing left to be ahead with.
color_for_window() {
  local used="$1" window_minutes="$2" resets_at="$3" now="$4"

  color_for_level_and_pace "$used" "$(pace_color_for_window "$used" "$window_minutes" "$resets_at" "$now")"
}

# The combining half of color_for_window, on its own so the pooled pace
# (render_provider_block) can feed it the pool's level and the pool's pace
# color through exactly the same bands and escalation.
color_for_level_and_pace() {
  local used="$1" pace_color="$2"

  local pace_rank level_rank=0 rank
  pace_rank="$(color_rank "$pace_color")"

  if [[ "$used" =~ ^[0-9]+$ ]]; then
    if (( used >= 100 || used >= LEVEL_CRITICAL_PERCENT )); then
      level_rank=2
    elif (( used >= LEVEL_WARN_PERCENT )); then
      level_rank=1
    fi
  fi

  rank=$(( pace_rank > level_rank ? pace_rank : level_rank ))
  if (( pace_rank >= 1 && level_rank >= 1 )); then
    rank=2
  fi

  case "$rank" in
    2) printf '%s' 'red' ;;
    1) printf '%s' 'yellow' ;;
    *) printf '%s' 'green' ;;
  esac
}

# When ONE provider was last FETCHED from its endpoint: the block's fetched_at,
# which only a successful fetch moves, falling back to updated_at for a block
# written before fetched_at existed. Not updated_at itself: Claude's updated_at
# also moves when Claude Code's live numbers are folded in (merge_live_claude),
# and gating the poll on that would stop fetching the things only the endpoint
# has (the scoped cap, severities, the breakdown) whenever a session is busy.
# Read from the file's own fields rather than its mtime, because usage.json is
# rewritten for reasons that are not "these numbers are new". 0 when the
# provider has no numbers yet, which reads as stale.
provider_updated_at() {
  local provider="${1:-}" ts=''
  [[ -f "$CACHE_FILE" ]] || { printf '%s' 0; return 0; }

  if command -v jq >/dev/null 2>&1; then
    # A cache written before the providers map existed IS the primary's block.
    ts="$(jq -r --arg p "$provider" --arg primary "$PROVIDER_PRIMARY" '
      ( .providers[$p].fetched_at
        // .providers[$p].updated_at
        // (if (has("providers") | not) and $p == $primary then .updated_at else null end)
        // 0 ) | floor
    ' "$CACHE_FILE" 2>/dev/null || true)"
  fi
  [[ "${ts:-}" =~ ^[0-9]+$ ]] || ts=0
  printf '%s' "$ts"
}

# True when this provider is worth a network call right now: its numbers are
# stale AND its own backoff ladder has run out.
#
# PER PROVIDER, NOT "OLDEST STALE + ANYONE ALLOWED". The gate used to take the
# oldest provider's updated_at for staleness and then ask whether ANY ladder
# was open. With Codex failing (stale for good) and Claude healthy (ladder
# open), that pair was true on every status tick, so every tick re-fetched
# Claude — five or six times inside ten seconds whenever its backoff cleared,
# until the endpoint answered rate_limit_error and armed the ladder again. The
# visible result was Claude's numbers sticking for minutes at a time, while
# the provider that was actually stale never got anything from it.
provider_refresh_due() {
  local provider="${1:-}" now="${2:-}" ts age fc na saved="$ACTIVE_PROVIDER" due=1
  [[ "$now" =~ ^[0-9]+$ ]] || now="$(now_epoch)"

  # Claude's poll interval is its own (CLAUDE_STALE_AFTER_SECONDS, above), and
  # so is Codex's (CODEX_STALE_AFTER_SECONDS, below).
  local stale_after="$STALE_AFTER_SECONDS"
  if [[ "$provider" == 'claude' ]]; then
    claude_stale_after_seconds
    stale_after="$CLAUDE_STALE_AFTER_SECONDS"
  elif [[ "$provider" == 'codex' ]]; then
    codex_stale_after_seconds
    stale_after="$CODEX_STALE_AFTER_SECONDS"
  fi

  ts="$(provider_updated_at "$provider")"
  age=$(( now - ts ))
  # Codex in use: the fast clock (CODEX'S TWO CLOCKS, above).
  if [[ "$provider" == 'codex' ]] && (( age < stale_after && age >= STALE_AFTER_SECONDS )) && codex_used_since "$ts"; then
    stale_after="$STALE_AFTER_SECONDS"
  fi
  # Claude's numbers are stale the moment they belong to another account,
  # however young (see "Which Claude account").
  local other_account=0
  if [[ "$provider" == 'claude' ]] && claude_block_needs_account_refetch; then
    other_account=1
  fi
  # A backward wall-clock step (e.g. NTP correction on wake) makes age
  # negative; treat that as stale so the recovery refresh isn't suppressed.
  if (( other_account == 1 || age < 0 || age >= stale_after )); then
    select_provider "$provider"
    read -r fc na < <(read_refresh_backoff)
    (( now >= na )) && due=0
    [[ -n "${saved:-}" ]] && select_provider "$saved"
  fi
  return $due
}

any_provider_refresh_due() {
  local now="${1:-}" p
  [[ "$now" =~ ^[0-9]+$ ]] || now="$(now_epoch)"
  for p in $USAGE_PROVIDERS; do
    provider_refresh_due "$p" "$now" && return 0
  done
  return 1
}

strip_legacy_label_prefix() {
  local v="${1:-}"

  v="${v#S:}"
  v="${v#W:}"

  if [[ "$v" == "--" ]]; then
    v="--%"
  fi

  printf '%s' "$v"
}

format_time_until_reset() {
  local resets_at_epoch="$1" now="$2"

  if [[ -z "${resets_at_epoch:-}" || ! "$resets_at_epoch" =~ ^[0-9]+$ ]]; then
    printf '%s' '--'
    return 0
  fi

  local delta_seconds
  delta_seconds=$(( resets_at_epoch - now ))
  if (( delta_seconds <= 0 )); then
    printf '%s' '--'
    return 0
  fi

  local total_minutes days hours minutes
  total_minutes=$(( delta_seconds / 60 ))
  if (( total_minutes <= 0 )); then
    printf '%s' '--'
    return 0
  fi

  days=$(( total_minutes / (60 * 24) ))
  hours=$(( (total_minutes / 60) % 24 ))
  minutes=$(( total_minutes % 60 ))

  if (( days >= 1 )); then
    printf '%sd%sh' "$days" "$hours"
  elif (( hours >= 1 )); then
    printf '%sh%sm' "$hours" "$minutes"
  else
    printf '%sm' "$minutes"
  fi
}

# Append a successful-refresh sample to the rolling history file. Called from
# refresh_cache after the cache file is committed. Best-effort: silently skips
# on any I/O failure rather than failing the refresh. Trims to the last
# HISTORY_MAX_LINES entries to bound disk usage and read cost.
append_usage_history() {
  local now="$1" session_used="$2" weekly_used="$3" session_resets="$4" weekly_resets="$5"
  local scoped_used="${6:-}" scoped_resets="${7:-}"

  [[ "$now" =~ ^[0-9]+$ ]] || return 0
  [[ -z "$session_used" || "$session_used" =~ ^[0-9]+$ ]] || return 0
  [[ -z "$weekly_used" || "$weekly_used" =~ ^[0-9]+$ ]] || return 0
  [[ -n "$session_used$weekly_used$scoped_used" ]] || return 0

  mkdir -p "$CACHE_DIR" 2>/dev/null || return 0

  local file="$ACTIVE_HISTORY_FILE"
  [[ -n "${file:-}" ]] || file="$HISTORY_FILE"

  local sr_json wr_json sc_json scr_json
  sr_json='null'
  wr_json='null'
  sc_json='null'
  scr_json='null'
  [[ "$session_resets" =~ ^[0-9]+$ ]] && sr_json="$session_resets"
  [[ "$weekly_resets"  =~ ^[0-9]+$ ]] && wr_json="$weekly_resets"
  [[ "$scoped_used"    =~ ^[0-9]+$ ]] && sc_json="$scoped_used"
  [[ "$scoped_resets"  =~ ^[0-9]+$ ]] && scr_json="$scoped_resets"

  umask 077
  printf '{"t":%s,"s":%s,"w":%s,"sr":%s,"wr":%s,"sc":%s,"scr":%s}\n' \
    "$now" "$(json_num_or_null "$session_used")" "$(json_num_or_null "$weekly_used")" "$sr_json" "$wr_json" "$sc_json" "$scr_json" \
    >>"$file" 2>/dev/null || return 0

  local line_count
  line_count="$(wc -l <"$file" 2>/dev/null | tr -d ' \t' || echo 0)"
  [[ "$line_count" =~ ^[0-9]+$ ]] || return 0
  if (( line_count > HISTORY_MAX_LINES )); then
    local tmp
    tmp="$(mktemp "${file}.trim.XXXXXX" 2>/dev/null)" || return 0
    if tail -n "$HISTORY_MAX_LINES" "$file" >"$tmp" 2>/dev/null; then
      mv -f "$tmp" "$file" 2>/dev/null || rm -f "$tmp" 2>/dev/null
    else
      rm -f "$tmp" 2>/dev/null
    fi
  fi
}

# Recent-rate (% per second) from the history file, scoped to the current
# rolling window. Picks samples with matching resets_at within the last
# window_seconds, then derives rate = du / effort (see "One-off usage
# events"; du / dt when no event is near) across the chronological
# earliest and latest sample in that slice. Requires at least 2 samples
# spanning at least min_span_seconds (guards against extrapolating from a
# single message). Empty stdout when not computable (no jq, no history,
# too few samples, too short a span, plateaued/decreased usage), so callers
# can cleanly fall back to a wider window or window-start extrapolation.
#
# Args: mode current_resets_at now window_seconds [min_span_seconds]
pace_recent_rate() {
  local mode="$1" current_resets_at="$2" now="$3"
  local window_seconds="${4:-1800}" min_span_seconds="${5:-0}"

  local history_file="$ACTIVE_HISTORY_FILE"
  [[ -n "${history_file:-}" ]] || history_file="$HISTORY_FILE"

  [[ -f "$history_file" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0
  [[ "$now" =~ ^[0-9]+$ ]] || return 0
  [[ "$current_resets_at" =~ ^[0-9]+$ ]] || return 0
  [[ "$window_seconds" =~ ^[0-9]+$ ]] || return 0

  local used_key resets_key
  case "$mode" in
    session) used_key='s'; resets_key='sr' ;;
    weekly)  used_key='w'; resets_key='wr' ;;
    scoped)  used_key='sc'; resets_key='scr' ;;
    *) return 0 ;;
  esac

  local cutoff samples
  cutoff=$(( now - window_seconds ))

  # The same window within 10 min, like every other resets_at comparison
  # here: history written before the rounding fix holds one window as both X
  # and X-1, and an exact match kept only the samples of whichever variant the
  # block carried that tick, so the ETA jumped between ticks (2026-10-22).
  samples="$(jq -c \
    --argjson c "$cutoff" \
    --argjson r "$current_resets_at" \
    --arg uk "$used_key" \
    --arg rk "$resets_key" \
    'select((.t // 0) >= $c and ((.[$rk] | numbers) as $x | (($x - $r) | fabs) <= 600)) | [.t, (.[$uk] // 0)]' \
    "$history_file" 2>/dev/null || true)"
  [[ -n "$samples" ]] || return 0

  awk -v min_span="$min_span_seconds" -v rates="${USAGE_RATES:-}" "$USAGE_EFFORT_AWK"'
    BEGIN { n = 0 }
    {
      line = $0
      gsub(/[\[\]]/, "", line)
      split(line, a, ",")
      t = a[1] + 0; u = a[2] + 0
      if (n == 0) { min_t = t; max_t = t; min_u = u; max_u = u }
      else {
        if (t < min_t) { min_t = t; min_u = u }
        if (t > max_t) { max_t = t; max_u = u }
      }
      n++
    }
    END {
      if (n < 2) exit
      dt = max_t - min_t
      du = max_u - min_u
      if (dt <= 0) exit
      if (dt < min_span) exit
      if (du <= 0) exit
      printf "%.10f", du / effort(min_t, max_t)
    }
  ' <<<"$samples"
}

# Project seconds-until-exhaust given current usage and window-elapsed time.
# Prefers a "recent rate" computed from the rolling history file (last ~30
# min of samples in the current window), so a recent burst is reflected in
# the ETA. Falls back to linear extrapolation from window start - rate =
# used / elapsed, eta = (100 - used) / rate - when the history doesn't yet
# have enough usable signal (just installed, just reset, plateaued, or
# decreased). The fallback path keeps a min-elapsed floor of ~1% of the
# window so a single early API ping right after a reset doesn't produce
# wildly noisy ETAs. Returns the integer second count on stdout; prints
# nothing (empty stdout) when the projection is not computable.
#
# Args: used window_minutes resets_at now [mode]
#   mode = "session", "weekly" or "scoped" - enables the recent-rate path.
#   Omit to force long-term-only behavior (used by tests).
pace_eta_seconds() {
  local used="$1" window_minutes="$2" resets_at="$3" now="$4" mode="${5:-}"

  [[ "$used" =~ ^[0-9]+$ ]] || return 0
  [[ "$window_minutes" =~ ^[0-9]+$ ]] || return 0
  [[ "$resets_at" =~ ^[0-9]+$ ]] || return 0
  [[ "$now" =~ ^[0-9]+$ ]] || return 0

  # Every rate below is points per second of EFFORT ("One-off usage events").
  # The print path reaches this without a render, so load them here.
  load_usage_rates "$ACTIVE_PROVIDER" "$now"

  local duration time_until_reset elapsed
  duration=$(( window_minutes * 60 ))
  (( duration > 0 )) || return 0

  time_until_reset=$(( resets_at - now ))
  (( time_until_reset > 0 )) || return 0
  (( time_until_reset <= duration )) || return 0

  elapsed=$(( duration - time_until_reset ))
  (( elapsed > 0 )) || return 0
  (( used > 0 )) || return 0

  if (( used >= 100 )); then
    printf '%s' 0
    return 0
  fi

  local rate=''
  if [[ -n "$mode" ]]; then
    local rate10 rate30 rate_long
    rate10="$(pace_recent_rate "$mode" "$resets_at" "$now" 600 180 2>/dev/null || true)"
    rate30="$(pace_recent_rate "$mode" "$resets_at" "$now" 1800 0 2>/dev/null || true)"

    rate_long=''
    local min_elapsed
    min_elapsed=$(( duration / 100 ))
    if (( min_elapsed < 60 )); then
      min_elapsed=60
    fi
    if (( elapsed >= min_elapsed )); then
      rate_long="$(awk -v u="$used" -v e="$elapsed" -v now="$now" -v rates="${USAGE_RATES:-}" "$USAGE_EFFORT_AWK"'BEGIN { printf "%.10f", u/effort(now - e, now) }')"
    fi

    rate="$(awk -v r10="${rate10:-0}" -v r30="${rate30:-0}" -v rL="${rate_long:-0}" '
      BEGIN {
        m = 0
        if (r10+0 > m) m = r10+0
        if (r30+0 > m) m = r30+0
        if (rL+0  > m) m = rL+0
        if (m > 0) printf "%.10f", m
      }
    ')"
  fi

  if [[ -z "${rate:-}" ]]; then
    local min_elapsed_fb
    min_elapsed_fb=$(( duration / 100 ))
    if (( min_elapsed_fb < 60 )); then
      min_elapsed_fb=60
    fi
    (( elapsed >= min_elapsed_fb )) || return 0
    rate="$(awk -v u="$used" -v e="$elapsed" -v now="$now" -v rates="${USAGE_RATES:-}" "$USAGE_EFFORT_AWK"'BEGIN { printf "%.10f", u/effort(now - e, now) }')"
    [[ -n "${rate:-}" ]] || return 0
  fi

  awk -v u="$used" -v r="$rate" -v now="$now" -v rates="${USAGE_RATES:-}" "$USAGE_EFFORT_AWK"'BEGIN {
    rem = 100 - u
    if (rem <= 0) { printf "%d", 0; exit }
    if (r <= 0) { exit }
    eta = advance(now, rem / r) - now
    if (eta < 0) eta = 0
    printf "%d", int(eta + 0.5)
  }'
}

# Render a positive integer second count as a compact duration: 45m, 1h30m,
# or 2d5h - matching format_time_until_reset's vocabulary so the two strings
# read consistently when shown side by side ("2h15m (1h30m)").
format_duration_compact() {
  local total_seconds="$1"

  [[ "$total_seconds" =~ ^[0-9]+$ ]] || return 1
  if (( total_seconds <= 0 )); then
    printf '%s' '0m'
    return 0
  fi

  local total_minutes days hours minutes
  total_minutes=$(( total_seconds / 60 ))
  if (( total_minutes <= 0 )); then
    printf '%s' '<1m'
    return 0
  fi

  days=$(( total_minutes / (60 * 24) ))
  hours=$(( (total_minutes / 60) % 24 ))
  minutes=$(( total_minutes % 60 ))

  if (( days >= 1 )); then
    printf '%dd%dh' "$days" "$hours"
  elif (( hours >= 1 )); then
    printf '%dh%dm' "$hours" "$minutes"
  else
    printf '%dm' "$minutes"
  fi
}

# Round an epoch to the nearest top-of-hour (1800s = 30min half-window).
# Used by the short-daytime renderers so projection times read cleanly as
# "6pm" instead of "6:47pm" - hour precision is plenty given the inherent
# uncertainty of pacing extrapolation.
round_epoch_to_hour() {
  local epoch="$1"
  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1
  printf '%s' $(( ((epoch + 1800) / 3600) * 3600 ))
}

# Render an epoch as a short calendar marker: "Mon 6pm". Local time, rounded
# to the nearest hour. Uses BSD `date -r` first, falls back to GNU `date -d
# @epoch`. AM/PM is lowercased, ":00" trimmed, internal padding collapsed.
# Returns empty on failure; callers must guard.
format_short_daytime() {
  local epoch="$1"

  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1
  epoch="$(round_epoch_to_hour "$epoch")" || return 1

  local raw
  raw="$(date -r "$epoch" "+%a %l:%M%p" 2>/dev/null || true)"
  if [[ -z "${raw:-}" ]]; then
    raw="$(date -d "@$epoch" "+%a %l:%M%p" 2>/dev/null || true)"
  fi
  [[ -n "${raw:-}" ]] || return 1

  printf '%s' "$raw" | awk '{
    gsub(/AM/, "am"); gsub(/PM/, "pm")
    sub(/:00/, "")
    gsub(/  +/, " ")
    sub(/^ +/, "")
    sub(/ +$/, "")
    print
  }'
}

# Render an epoch with month + day: "May 22 6pm". Rounded to the nearest
# hour. Used for projections beyond ~6 days where bare weekday names become
# ambiguous (weekdays repeat every 7 days). Same lowercase/`:00`-trim post-
# processing as format_short_daytime. Returns empty on failure.
format_short_daytime_with_date() {
  local epoch="$1"

  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1
  epoch="$(round_epoch_to_hour "$epoch")" || return 1

  local raw
  raw="$(date -r "$epoch" "+%b %e %l:%M%p" 2>/dev/null || true)"
  if [[ -z "${raw:-}" ]]; then
    raw="$(date -d "@$epoch" "+%b %e %l:%M%p" 2>/dev/null || true)"
  fi
  [[ -n "${raw:-}" ]] || return 1

  printf '%s' "$raw" | awk '{
    gsub(/AM/, "am"); gsub(/PM/, "pm")
    sub(/:00/, "")
    gsub(/  +/, " ")
    sub(/^ +/, "")
    sub(/ +$/, "")
    print
  }'
}

# Pick the most readable absolute-time format for a projected epoch based on
# how far in the future it is. Within 6 days: "Mon 5pm" (weekday is intuitive
# and unambiguous). Beyond 6 days: "May 22 5pm" (weekdays would repeat and
# become ambiguous, so we switch to month + day).
format_projected_daytime() {
  local epoch="$1" now="$2"

  [[ "$epoch" =~ ^[0-9]+$ ]] || return 1
  [[ "$now"   =~ ^[0-9]+$ ]] || return 1

  local delta
  delta=$(( epoch - now ))

  if (( delta < 6 * 86400 )); then
    format_short_daytime "$epoch"
  else
    format_short_daytime_with_date "$epoch"
  fi
}

# Compose the session reset-view string: "<time-until-reset> (<projected-eta>)".
# The parens echo the percent-view's pacing suffix idiom. Falls through to just
# the time-until-reset when the projection can't be computed (no usage yet,
# missing window/resets_at, just-reset, etc.). Caps absurd ETAs at 99h+ so a
# near-idle window doesn't render "(437h)".
format_session_reset_text() {
  local resets_at="$1" used="$2" window_minutes="$3" now="$4"

  local base
  base="$(format_time_until_reset "$resets_at" "$now")"

  # Guard against provider/schema mixups: a 5-hour session reset should never
  # render as a multi-day weekly reset. If the reset is farther out than the
  # advertised window, treat it as unavailable instead of showing nonsense.
  if [[ "$base" != "--" && "$window_minutes" =~ ^[0-9]+$ ]]; then
    local duration time_until
    duration=$(( window_minutes * 60 ))
    time_until=$(( resets_at - now ))
    if (( duration <= 0 || time_until > duration )); then
      base='--'
    fi
  fi

  printf '%s' "$base"

  [[ "$base" != "--" ]] || return 0

  local eta_seconds
  eta_seconds="$(pace_eta_seconds "$used" "$window_minutes" "$resets_at" "$now" "session")"
  [[ -n "${eta_seconds:-}" ]] || return 0
  [[ "$eta_seconds" =~ ^[0-9]+$ ]] || return 0

  local eta_text
  if (( eta_seconds > 99 * 3600 )); then
    eta_text='99h+'
  else
    eta_text="$(format_duration_compact "$eta_seconds")"
  fi
  [[ -n "${eta_text:-}" ]] || return 0

  printf ' (%s)' "$eta_text"
}

# Compose the weekly reset-view string:
#   "<reset-daytime> in <time-until-reset> (<projected-exhaust-daytime>)".
# When the reset day/time can't be rendered (no resets_at, far-past), fall
# back to just the duration. The projected-exhaust marker switches format
# based on how far out the projection lands (see format_projected_daytime):
# weekday name for the near term, month+day for projections that would
# otherwise be ambiguous as a bare weekday.
#
# $6, when given, is the reset to SHOW, and $1 stays the one the run-out
# projection is measured against. They differ for a pooled window: the level
# beside this view is the pool's, so the reset shown is the pool's (see "THE
# POOL RESET"), but the projection is the active account's own (its raw
# percent, its history-keyed rate, its elapsed share of its own window), and
# a projection is only comparable with the reset of the same scope. The
# projected time itself is absolute, so it reads correctly beside either.
format_weekly_reset_text() {
  local resets_at="$1" used="$2" window_minutes="$3" now="$4" mode="${5:-weekly}"
  local shown="${6:-$1}"

  local time_until reset_daytime
  time_until="$(format_time_until_reset "$shown" "$now")"

  if [[ "$time_until" != "--" && "$window_minutes" =~ ^[0-9]+$ ]]; then
    local duration delta
    duration=$(( window_minutes * 60 ))
    delta=$(( shown - now ))
    if (( duration <= 0 || delta > duration )); then
      time_until='--'
    fi
  fi

  reset_daytime=''
  if [[ "$shown" =~ ^[0-9]+$ ]] && (( shown > now )); then
    reset_daytime="$(format_short_daytime "$shown" 2>/dev/null || true)"
  fi

  if [[ -n "${reset_daytime:-}" && "$time_until" != "--" ]]; then
    printf '%s in %s' "$reset_daytime" "$time_until"
  else
    printf '%s' "$time_until"
  fi

  [[ "$time_until" != "--" ]] || return 0

  local eta_seconds
  eta_seconds="$(pace_eta_seconds "$used" "$window_minutes" "$resets_at" "$now" "$mode")"
  [[ -n "${eta_seconds:-}" ]] || return 0
  [[ "$eta_seconds" =~ ^[0-9]+$ ]] || return 0

  local eta_epoch eta_daytime
  eta_epoch=$(( now + eta_seconds ))
  eta_daytime="$(format_projected_daytime "$eta_epoch" "$now" 2>/dev/null || true)"
  [[ -n "${eta_daytime:-}" ]] || return 0

  printf ' (%s)' "$eta_daytime"
}

load_print_context() {
  PRINT_VIEW_BASELINE='percent'
  PRINT_PREVIEW_UNTIL='0'
  PRINT_VIEW_SCOPE='both'
  PRINT_DEBUG_COUNTER='0'
  # Whether the server listed its options at all, and whether the pace
  # numbers are among them: a restarted server has lost them, and
  # publish_pace_opts must not skip on its marker then. Read off this same
  # listing, so the check costs no fork of its own.
  PRINT_OPTS_LISTED=0
  PRINT_PACE_OPTS_SET=0

  command -v tmux >/dev/null 2>&1 || return 0

  # The first call takes the run's startup listing (read_tmux_opts_listing),
  # which costs no fork; a later one in the same run asks again, since the
  # view and preview options may have moved during a fetch.
  local opts
  if (( TMUX_OPTS_CONSUMED == 0 )); then
    TMUX_OPTS_CONSUMED=1
    opts="$TMUX_OPTS_LISTING"
  else
    opts="$(tmux show-options -g 2>/dev/null || true)"
  fi
  [[ -n "${opts:-}" ]] || return 0
  PRINT_OPTS_LISTED=1

  local line key val
  while IFS= read -r line; do
    # Every @codex_* option as the server holds it now (PRINTOPT_<name>), for
    # publish_to_tmux_opts' tick gate; decoded as read_tmux_opts_listing does.
    case "$line" in
      @codex_*)
        key="${line%% *}" val=''
        [[ "$line" == *' '* ]] && val="${line#* }"
        case "$val" in
          *\\*) val="$TMUX_OPT_ASK" ;;
          \"*\") val="${val#\"}"; val="${val%\"}" ;;
          \'*\') val="${val#\'}"; val="${val%\'}" ;;
        esac
        printf -v "PRINTOPT_${key//[^A-Za-z0-9_]/_}" '%s' "$val"
        ;;
    esac
    case "$line" in
      "@codex_weekly_used"|"@codex_weekly_used "*)
        PRINT_PACE_OPTS_SET=1
        ;;
      "@codexbar_view "*)
        val="${line#@codexbar_view }"
        val="${val#\"}"; val="${val%\"}"
        case "$val" in
          percent|reset) PRINT_VIEW_BASELINE="$val" ;;
        esac
        ;;
      "@codexbar_reset_preview_until "*)
        val="${line#@codexbar_reset_preview_until }"
        val="${val#\"}"; val="${val%\"}"
        PRINT_PREVIEW_UNTIL="$val"
        ;;
      "@codexbar_reset_view_scope "*)
        val="${line#@codexbar_reset_view_scope }"
        val="${val#\"}"; val="${val%\"}"
        case "$val" in
          session|weekly|both) PRINT_VIEW_SCOPE="$val" ;;
        esac
        ;;
      "$debug_update_counter_opt "*)
        val="${line#$debug_update_counter_opt }"
        val="${val#\"}"; val="${val%\"}"
        PRINT_DEBUG_COUNTER="$val"
        ;;
    esac
  done <<<"$opts"
}

effective_view_from_context() {
  local mode="${1:-}"

  local until now
  until="$(parse_int_with_default "$PRINT_PREVIEW_UNTIL" 0)"
  now="$(now_epoch)"

  local preview_active=0
  if (( until == -1 || until > now )); then
    preview_active=1
  fi

  if (( preview_active == 0 )); then
    printf '%s' "$PRINT_VIEW_BASELINE"
    return 0
  fi

  case "$PRINT_VIEW_SCOPE" in
    both)
      printf '%s' 'reset'
      ;;
    session)
      [[ "$mode" == 'session' ]] && printf '%s' 'reset' || printf '%s' "$PRINT_VIEW_BASELINE"
      ;;
    weekly)
      # the scoped window is a weekly-window limit, so it follows the weekly scope.
      [[ "$mode" == 'weekly' || "$mode" == 'scoped' ]] && printf '%s' 'reset' || printf '%s' "$PRINT_VIEW_BASELINE"
      ;;
  esac
}

# Load one provider's fields out of the cache. Defaults to the display
# provider; pass a name to read another block.
#
# THE SELECTOR IS A PREFIX, NOT A RESHAPE. `(.providers[$p] // …)` picks the
# block and the field list below is unchanged — same names, same order, same
# @tsv — because a provider block carries exactly the key names the top level
# does. That is also what keeps cua-notch's invariant check on this line
# meaningful: it reads the field list to learn which window families exist,
# and the families are a property of a block, not of the root.
load_cache_fields() {
  local provider="${1:-$DISPLAY_PROVIDER}"

  CACHE_STATE='ok'
  CACHE_SESSION_TEXT=''
  CACHE_WEEKLY_TEXT=''
  CACHE_SESSION_COLOR=''
  CACHE_WEEKLY_COLOR=''
  CACHE_SESSION_RESETS=''
  CACHE_WEEKLY_RESETS=''
  CACHE_SESSION_USED=''
  CACHE_WEEKLY_USED=''
  CACHE_SESSION_WINDOW_MINUTES=''
  CACHE_WEEKLY_WINDOW_MINUTES=''
  CACHE_SCOPED_TEXT=''
  CACHE_SCOPED_COLOR=''
  CACHE_SCOPED_RESETS=''
  CACHE_SCOPED_USED=''
  CACHE_SCOPED_WINDOW_MINUTES=''
  CACHE_SCOPED_LABEL=''
  CACHE_WEEKLY_POOL_RESETS=''
  CACHE_SCOPED_POOL_RESETS=''
  CACHE_SESSION_LIMIT=''
  CACHE_OTHER_ACCOUNT=0

  [[ -f "$CACHE_FILE" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0

  # Tab is IFS *whitespace*, so `IFS=$'\t' read` collapses runs of tabs and
  # drops empty fields, shifting every later field left. That happens for real:
  # the endpoint reports session_resets_at as null whenever no 5-hour window is
  # open, which slid the weekly reset into CACHE_SESSION_RESETS and pushed the
  # tail fields off the end. Use a non-whitespace separator (US, \037) so empty
  # fields survive; @tsv escapes any literal tab in a value, so this is lossless.
  #
  # The two trailing fields are the reset view's POOL RESET candidates (see
  # "THE POOL RESET" at POOL_PACE_JQ), for the weekly and scoped windows:
  # when <w>_pace is scope "pool", its horizon times ascending and then its
  # resets_at, space-separated; empty in account scope. pool_reset_at picks
  # the first one past now. They are APPENDED so every field before them
  # keeps its position, and they are computed in this same jq rather than a
  # second one, because this runs on every status tick. The candidates, not
  # the answer: "past now" needs now, and now is a `date` fork that only the
  # reset view pays (render_text_for_mode), not every tick.
  #
  # The last field, appended after those, is session_limit as "1" / "0" / ""
  # (see "WEEKLY-ONLY ACCOUNTS"). Spelled out with if/elif, not `//`, which
  # would turn false into "". Anything added later goes AFTER it.
  local parsed
  parsed="$(jq -r --arg p "$provider" --arg primary "$PROVIDER_PRIMARY" \
    'def pool_resets($pc): if ($pc | type) == "object" and $pc.scope == "pool" then ([ ($pc.horizons // []) | arrays | .[] | objects | .at | numbers ] | sort) + [ $pc.resets_at | numbers ] | map(tostring) | join(" ") else "" end;
    ((.providers[$p]? // (if $p == $primary then . else {} end)) // {}) | [.state//"ok", .session_text//"", .weekly_text//"", .session_color//"", .weekly_color//"", .session_resets_at//"", .weekly_resets_at//"", .session_used//"", .weekly_used//"", .session_window_minutes//"", .weekly_window_minutes//"", .scoped_text//"", .scoped_color//"", .scoped_resets_at//"", .scoped_used//"", .scoped_window_minutes//"", .scoped_label//"", pool_resets(.weekly_pace), pool_resets(.scoped_pace), (.session_limit | if . == false then "0" elif . == true then "1" else "" end)] | @tsv' \
    "$CACHE_FILE" 2>/dev/null | tr '\t' '\037' || true)"
  [[ -n "$parsed" ]] || return 0
  IFS=$'\037' read -r CACHE_STATE CACHE_SESSION_TEXT CACHE_WEEKLY_TEXT CACHE_SESSION_COLOR CACHE_WEEKLY_COLOR CACHE_SESSION_RESETS CACHE_WEEKLY_RESETS CACHE_SESSION_USED CACHE_WEEKLY_USED CACHE_SESSION_WINDOW_MINUTES CACHE_WEEKLY_WINDOW_MINUTES CACHE_SCOPED_TEXT CACHE_SCOPED_COLOR CACHE_SCOPED_RESETS CACHE_SCOPED_USED CACHE_SCOPED_WINDOW_MINUTES CACHE_SCOPED_LABEL CACHE_WEEKLY_POOL_RESETS CACHE_SCOPED_POOL_RESETS CACHE_SESSION_LIMIT <<<"$parsed"

  # Another account's numbers are not this account's usage. Draw them as
  # unknown, in gray, until a fetch (or a live sample) for the account that is
  # logged in now replaces them — normally the very next tick.
  if [[ "$provider" == 'claude' ]] && claude_block_is_other_account; then
    CACHE_OTHER_ACCOUNT=1
    CACHE_SESSION_LIMIT=''
    CACHE_SESSION_COLOR='brightblack'
    CACHE_WEEKLY_COLOR='brightblack'
    CACHE_SCOPED_COLOR='brightblack'
  fi
}

# The reset to show beside a pooled level: the first of load_cache_fields'
# pool candidates ($1, epochs ascending then resets_at) past $2, else the
# block's own reset ($3). In account scope the candidates are empty and this
# is just $3. Answers in POOL_RESET_SHOWN, not on stdout: builtins only, no
# $(…) subshell, since it runs in the status line's reset view.
POOL_RESET_SHOWN=''
pool_reset_at() {
  local candidates="$1" now="$2" t
  POOL_RESET_SHOWN="$3"
  for t in $candidates; do
    if [[ "$t" =~ ^[0-9]+$ ]] && (( t > now )); then
      POOL_RESET_SHOWN="$t"
      return 0
    fi
  done
}

render_text_for_mode() {
  local mode="$1" view="$2" debug_suffix="$3"
  local out=''

  if [[ "$CACHE_STATE" == "auth_required" ]]; then
    printf '%s%s' "$AUTH_REQUIRED_TEXT" "$debug_suffix"
    return 0
  fi

  if (( ${CACHE_OTHER_ACCOUNT:-0} == 1 )); then
    printf '%s%s' '--%' "$debug_suffix"
    return 0
  fi

  if [[ "$view" == "reset" ]]; then
    local now resets_at='' used='' window_minutes=''
    now="$(now_epoch)"
    case "$mode" in
      session)
        resets_at="$CACHE_SESSION_RESETS"
        used="$CACHE_SESSION_USED"
        window_minutes="$CACHE_SESSION_WINDOW_MINUTES"
        if [[ "$CACHE_SESSION_LIMIT" == 0 ]]; then
          # A weekly-only account: no session window, ever.
          out='n/a'
        elif [[ -z "$resets_at" && "$used" == "0" ]]; then
          # No 5-hour window open, so there is no reset to count down to.
          out='idle'
        else
          out="$(format_session_reset_text "$resets_at" "$used" "$window_minutes" "$now")"
        fi
        ;;
      # The weekly windows may be pooled: the level next door in the percent
      # view is then the pool's, so the reset shown is the pool's too, while
      # the run-out projection stays the active account's (used, resets_at
      # and the history are all its own; see format_weekly_reset_text).
      weekly)
        resets_at="$CACHE_WEEKLY_RESETS"
        used="$CACHE_WEEKLY_USED"
        window_minutes="$CACHE_WEEKLY_WINDOW_MINUTES"
        pool_reset_at "$CACHE_WEEKLY_POOL_RESETS" "$now" "$resets_at"
        out="$(format_weekly_reset_text "$resets_at" "$used" "$window_minutes" "$now" "weekly" "$POOL_RESET_SHOWN")"
        ;;
      scoped)
        resets_at="$CACHE_SCOPED_RESETS"
        used="$CACHE_SCOPED_USED"
        window_minutes="$CACHE_SCOPED_WINDOW_MINUTES"
        if [[ -z "$used" ]]; then
          # The provider reported no narrower scoped window at all.
          out='n/a'
        else
          pool_reset_at "$CACHE_SCOPED_POOL_RESETS" "$now" "$resets_at"
          out="$(format_weekly_reset_text "$resets_at" "$used" "$window_minutes" "$now" "scoped" "$POOL_RESET_SHOWN")"
        fi
        ;;
    esac
  else
    case "$mode" in
      session) out="$CACHE_SESSION_TEXT" ;;
      weekly)  out="$CACHE_WEEKLY_TEXT" ;;
      scoped)  out="$CACHE_SCOPED_TEXT" ;;
    esac
    if [[ -z "$out" ]]; then
      out="--%"
    else
      out="$(strip_legacy_label_prefix "$out")"
    fi
  fi

  printf '%s%s' "$out" "$debug_suffix"
}

# The status line renders ONE provider. Everything below is that provider's
# numbers; which provider it is comes from @codexbar_display_provider and is
# published alongside them as @codex_provider / @codex_provider_label, so a
# status-line format can say whose numbers these are without asking the
# option back.
#
# The @codex_fable_* options are still published as aliases of the scoped
# ones. A tmux server that has not re-sourced tmux.conf since the rename is
# still running the old module definitions, and a status line that silently
# empties is exactly the failure this rename was meant to stop having.
publish_text_and_alias() {
  local opt="${1:-}" alias_opt="${2:-}" value="${3:-}"

  tmux set-option -gq "$opt" "$value" >/dev/null 2>&1 || true
  [[ -n "${alias_opt:-}" ]] && tmux set-option -gq "$alias_opt" "$value" >/dev/null 2>&1 || true
  return 0
}

# "Fable" -> "F:", "gpt-reserve" -> "G:". Empty for an unnamed window, which
# leaves the module's own default in place rather than publishing a colon.
icon_for_label() {
  local label="${1:-}"
  [[ -n "${label:-}" ]] || { printf '%s' ''; return 0; }

  local first="${label:0:1}"
  [[ "$first" =~ ^[A-Za-z0-9]$ ]] || { printf '%s' ''; return 0; }

  printf '%s:' "$(printf '%s' "$first" | tr '[:lower:]' '[:upper:]')"
}

publish_to_tmux_opts() {
  command -v tmux >/dev/null 2>&1 || return 0

  load_print_context
  load_cache_fields "$DISPLAY_PROVIDER"

  local debug_suffix=''
  if (( CODEXBAR_USAGE_DEBUG != 0 )); then
    local c="$PRINT_DEBUG_COUNTER"
    [[ "$c" =~ ^[0-9]+$ ]] || c=0
    debug_suffix=" d${c}"
  fi

  local session_view weekly_view scoped_view session_text weekly_text scoped_text
  session_view="$(effective_view_from_context session)"
  weekly_view="$(effective_view_from_context weekly)"
  scoped_view="$(effective_view_from_context scoped)"
  session_text="$(render_text_for_mode session "$session_view" "$debug_suffix")"
  weekly_text="$(render_text_for_mode weekly  "$weekly_view"  "$debug_suffix")"
  scoped_text="$(render_text_for_mode scoped  "$scoped_view"  "$debug_suffix")"

  # Every value goes into ONE tmux invocation (set-option … \; set-option …),
  # instead of a fork apiece: 13 calls on every tick.
  local args=()
  opt_arg() { (( ${#args[@]} > 0 )) && args+=(';'); args+=(set-option -gq "$1" "$2"); }
  opt_arg @codex_session_text "$session_text"
  opt_arg @codex_weekly_text "$weekly_text"
  opt_arg @codex_scoped_text "$scoped_text"
  opt_arg @codex_fable_text "$scoped_text"

  opt_arg @codex_provider "$DISPLAY_PROVIDER"
  opt_arg @codex_provider_label "$(provider_label_for "$DISPLAY_PROVIDER")"
  opt_arg @codex_scoped_icon "$(icon_for_label "$CACHE_SCOPED_LABEL")"

  # Whose numbers these are: the codex_session module draws the label in
  # front of "S:" when it is non-empty (codex_weekly, in front of "W:", when
  # @codex_session_limit below is "0" and S is hidden). Claude only — Codex has no accounts
  # to switch between here — and always the account logged in NOW, even
  # while the block still holds the previous one's numbers (drawn "--%").
  local account_label='' account_email=''
  if [[ "$DISPLAY_PROVIDER" == 'claude' ]]; then
    load_claude_account
    account_label="$(claude_account_label)"
    account_email="$CLAUDE_ACCOUNT_EMAIL"
  fi
  opt_arg @codex_account_label "$account_label"
  opt_arg @codex_account "$account_email"

  # Whether the displayed account has a 5-hour session window: "1", "0"
  # (weekly-only: the status line hides the S module and draws the account
  # label on W), or "" when not known — no cache, a block from before the
  # field, another account's block (drawn "--%" until the new one's numbers
  # land), or a login needed — which keeps the S module as it always was.
  local session_limit_opt="$CACHE_SESSION_LIMIT"
  if [[ "$CACHE_STATE" == "auth_required" ]] || (( ${CACHE_OTHER_ACCOUNT:-0} == 1 )); then
    session_limit_opt=''
  fi
  opt_arg @codex_session_limit "$session_limit_opt"

  if [[ "$CACHE_STATE" == "auth_required" ]]; then
    opt_arg @codex_session_color "$AUTH_REQUIRED_COLOR"
    opt_arg @codex_weekly_color "$AUTH_REQUIRED_COLOR"
    opt_arg @codex_scoped_color "$AUTH_REQUIRED_COLOR"
    opt_arg @codex_fable_color "$AUTH_REQUIRED_COLOR"
  else
    if [[ -n "$CACHE_SESSION_COLOR" ]]; then
      opt_arg @codex_session_color "$CACHE_SESSION_COLOR"
    fi
    if [[ -n "$CACHE_WEEKLY_COLOR" ]]; then
      opt_arg @codex_weekly_color "$CACHE_WEEKLY_COLOR"
    fi
    if [[ -n "$CACHE_SCOPED_COLOR" ]]; then
      opt_arg @codex_scoped_color "$CACHE_SCOPED_COLOR"
      opt_arg @codex_fable_color "$CACHE_SCOPED_COLOR"
    fi
  fi

  # GATED ON THE TICK, like publish_pace_opts below, but against the server
  # itself: the tick skips the call when the option listing load_print_context
  # just read (PRINTOPT_*) already holds every one of these exact values.
  # Anything that moves a value — a cache rewrite, the reset view or its
  # preview (time-dependent text), an account switch — publishes, and so does
  # anything that changed the options under us: a restarted server, or a
  # re-sourced tmux.conf (it resets the colors to colour239). An unset option,
  # one whose listed form this cannot decode, no listing at all, and debug mode
  # all publish.
  local i unchanged=0
  if (( PACE_OPTS_GATED == 1 && CODEXBAR_USAGE_DEBUG == 0 && ${PRINT_OPTS_LISTED:-0} == 1 )); then
    unchanged=1
    for (( i = 0; i < ${#args[@]}; i += 5 )); do
      local var="PRINTOPT_${args[i+2]//[^A-Za-z0-9_]/_}"
      if [[ -z "${!var+x}" || "${!var}" != "${args[i+3]}" ]]; then
        unchanged=0
        break
      fi
    done
  fi
  (( unchanged == 1 )) || tmux "${args[@]}" >/dev/null 2>&1 || true

  publish_pace_opts || true
}

# Plain numbers for the display provider's windows, for readers that draw
# their own gauge (the agent sidebar) rather than the status-line text. Per
# window <w> in session, weekly, scoped:
#
#   @codex_<w>_used      the level drawn: <w>_pace.used — the pool's level
#                        (share of its capacity used) in pool scope, the
#                        account's own otherwise
#   @codex_<w>_expected  where pace says the level should be now:
#                        used − delta, clamped to 0..100
#   @codex_<w>_delta     signed pace delta, "+17" / "-4"
#   @codex_<w>_resets    the next reset (epoch) of whatever @codex_<w>_used
#                        measures: in pool scope the POOL reset (the first
#                        horizon past now, else <w>_pace.resets_at, else the
#                        block's; see "THE POOL RESET"), otherwise the
#                        logged-in account's own, as the block has it. "Now"
#                        is this publish: the options are only rewritten
#                        with the cache, so a pool reset that passes before
#                        the next rewrite stays until then
#   @codex_<w>_members   "slot:used:active:cap,..." ("1:90:0:90,2:32:1:100")
#                        in pool scope, cap being the member's limit (100
#                        minus its weekly reserve; 100 for no reserve and
#                        for a cache written before caps); empty in account
#                        scope
#
# Each is empty when not known, and all five are empty for a window with no
# data, one drawn as "idle", another account's block (drawn "--%"), or a
# block whose state is auth_required (drawn "Need to log in").
#
# ALL IN ONE tmux INVOCATION (set-option ... \; set-option ...): a reader
# polling between separate calls could pair a new `used` with an old
# `expected`. The text/color options above keep their own calls — readers of
# those pair nothing — and this costs the tick one jq and one tmux fork.
# Read with its own jq rather than through load_cache_fields: that line's
# field list is a contract of its own (see there).
#
# GATED ON THE TICK. The tick publishes every status-interval (seconds), but
# these values only change when usage.json is rewritten — and every render
# path that rewrites it publishes ungated right after. So, like
# adopt_cswap_claude, the tick compares usage.json against a marker stamped
# with the cache's own mtime (touch -r) at the last publish, and skips — no
# jq, no tmux — when nothing is newer. Two things change the values WITHOUT
# a rewrite, and both are checked fork-free: which provider is displayed and
# whether the block is another account's (a cswap switch draws "--%", and
# the numbers must empty at once), recorded as the marker's content; and a
# restarted tmux server, which has lost the options (load_print_context
# saw the listing without @codex_weekly_used). The one blind spot is the
# 1-second resolution of bash's -nt: a rewrite in the same second as the
# last publish's read, by a path that does not publish itself, waits for
# the next rewrite.
PACE_OPTS_MARKER="${CACHE_DIR}/pace-opts.published"
PACE_OPTS_GATED=0
publish_pace_opts() {
  command -v tmux >/dev/null 2>&1 || return 0
  command -v jq >/dev/null 2>&1 || return 0

  local state="${DISPLAY_PROVIDER}:${CACHE_OTHER_ACCOUNT:-0}"
  if (( PACE_OPTS_GATED == 1 )) \
     && [[ -f "$CACHE_FILE" && -f "$PACE_OPTS_MARKER" && ! "$CACHE_FILE" -nt "$PACE_OPTS_MARKER" ]] \
     && ! (( ${PRINT_OPTS_LISTED:-0} == 1 && ${PRINT_PACE_OPTS_SET:-0} == 0 )); then
    local recorded=''
    { IFS= read -r recorded <"$PACE_OPTS_MARKER"; } 2>/dev/null || true
    [[ "$recorded" == "$state" ]] && return 0
  fi

  # The cache's mtime is captured BEFORE it is read, and that — not the mtime
  # after the publish — is what the marker gets: a rewrite landing between
  # the read and the stamp is then newer than the marker, and the next tick
  # publishes it instead of taking it as already published.
  local stamp=''
  if [[ -f "$CACHE_FILE" ]]; then
    stamp="${PACE_OPTS_MARKER}.stamp.$$"
    CODEXBAR_TMP_FILES+=("$stamp")
    touch -r "$CACHE_FILE" "$stamp" 2>/dev/null || stamp=''
  fi

  local line='' now
  if [[ -f "$CACHE_FILE" && "${CACHE_OTHER_ACCOUNT:-0}" != 1 && "${CACHE_STATE:-ok}" != 'auth_required' ]]; then
    now="$(now_epoch)"
    [[ "$now" =~ ^[0-9]+$ ]] || now=0
    line="$(jq -r --arg p "$DISPLAY_PROVIDER" --arg primary "$PROVIDER_PRIMARY" --argjson now "$now" '
      def signed: if . >= 0 then "+\(.)" else "\(.)" end;
      # The pool reset (see "THE POOL RESET" at POOL_PACE_JQ): the first
      # horizon past $now, else the published resets_at when still ahead,
      # else the block reset passed in. A cache from before resets_at has
      # horizons, so it gets the pool reset too.
      def pool_reset($pc; $own):
        ([ ($pc.horizons // []) | arrays | .[] | objects | .at | numbers | select(. > $now) ] | min)
        // ($pc.resets_at | numbers | select(. > $now))
        // $own;
      ((.providers[$p]? // (if $p == $primary then . else {} end)) // {}) as $b
      | [ "session", "weekly", "scoped" ]
      | map(. as $k | ($b[$k + "_pace"]) as $pc
            | if ($pc | type) != "object" or ($pc.used | type) != "number"
                 or $b[$k + "_text"] == "idle"
              then ["", "", "", "", ""]
              else
                ($pc.delta | if type == "number" then . else null end) as $d
                | [ ($pc.used | tostring),
                    (if $d == null then "" else ([[($pc.used - $d), 0] | max, 100] | min | tostring) end),
                    (if $d == null then "" else ($d | signed) end),
                    ($b[$k + "_resets_at"]
                     | if $pc.scope == "pool" then pool_reset($pc; .) else . end
                     | if type == "number" then tostring else "" end),
                    (if $pc.scope == "pool"
                     then [ ($pc.members // [])[]
                            | "\(.slot // "")" + ":" + "\(.used)" + ":" + (if .active then "1" else "0" end)
                              + ":" + "\(.cap | if type == "number" then . else 100 end)" ]
                          | join(",")
                     else "" end) ]
              end)
      | add | join("\u001f")
    ' "$CACHE_FILE" 2>/dev/null || true)"
  fi

  # Fields by position; an empty line (no cache, another account's block, a
  # login needed) leaves every one empty, which is what gets published.
  local v=()
  IFS=$'\x1f' read -r -a v <<<"$line" || true
  local args=() w f n=0
  for w in session weekly scoped; do
    for f in used expected delta resets members; do
      (( ${#args[@]} > 0 )) && args+=(';')
      args+=(set-option -gq "@codex_${w}_${f}" "${v[$n]:-}")
      n=$(( n + 1 ))
    done
  done
  if tmux "${args[@]}" >/dev/null 2>&1 && [[ -n "$stamp" ]]; then
    # Stamped with the mtime captured above; a failed publish leaves the
    # marker as it was, and the next tick retries.
    { printf '%s\n' "$state" >"$PACE_OPTS_MARKER" && touch -r "$stamp" "$PACE_OPTS_MARKER"; } 2>/dev/null || true
  fi
  [[ -n "$stamp" ]] && rm -f "$stamp" 2>/dev/null
  return 0
}

print_value() {
  local mode="$1" view debug_suffix=''

  load_print_context
  load_cache_fields "$DISPLAY_PROVIDER"

  view="$(effective_view_from_context "$mode")"

  if (( CODEXBAR_USAGE_DEBUG != 0 )); then
    local c="$PRINT_DEBUG_COUNTER"
    [[ "$c" =~ ^[0-9]+$ ]] || c=0
    debug_suffix=" d${c}"
  fi

  if command -v tmux >/dev/null 2>&1; then
    if [[ "$CACHE_STATE" == "auth_required" ]]; then
      publish_text_and_alias @codex_session_color '' "$AUTH_REQUIRED_COLOR"
      publish_text_and_alias @codex_weekly_color  '' "$AUTH_REQUIRED_COLOR"
      publish_text_and_alias @codex_scoped_color  @codex_fable_color "$AUTH_REQUIRED_COLOR"
    else
      case "$mode" in
        session) [[ -n "$CACHE_SESSION_COLOR" ]] && publish_text_and_alias @codex_session_color '' "$CACHE_SESSION_COLOR" || true ;;
        weekly)  [[ -n "$CACHE_WEEKLY_COLOR" ]]  && publish_text_and_alias @codex_weekly_color  '' "$CACHE_WEEKLY_COLOR"  || true ;;
        scoped)  [[ -n "$CACHE_SCOPED_COLOR" ]]  && publish_text_and_alias @codex_scoped_color  @codex_fable_color "$CACHE_SCOPED_COLOR" || true ;;
      esac
    fi
  fi

  printf '%s\n' "$(render_text_for_mode "$mode" "$view" "$debug_suffix")"
}

lockdir_mtime_epoch() {
  local path="${1:-}"
  [[ -n "${path:-}" ]] || return 1

  local mtime
  mtime="$(stat -f %m "$path" 2>/dev/null || true)"
  if [[ "${mtime:-}" =~ ^[0-9]+$ ]]; then
    printf '%s' "$mtime"
    return 0
  fi

  mtime="$(stat -c %Y "$path" 2>/dev/null || true)"
  [[ "${mtime:-}" =~ ^[0-9]+$ ]] || return 1
  printf '%s' "$mtime"
}

clear_stale_lock_if_needed() {
  [[ -d "$LOCKDIR" ]] || return 0

  local started_at now age recorded_pid pid_alive
  recorded_pid="$(cat "$LOCKDIR/pid" 2>/dev/null || true)"
  pid_alive=0
  if [[ "${recorded_pid:-}" =~ ^[0-9]+$ ]] && (( recorded_pid > 0 )); then
    if kill -0 "$recorded_pid" 2>/dev/null; then
      pid_alive=1
    fi
  fi

  if [[ -f "$LOCKDIR/started_at" ]]; then
    started_at="$(cat "$LOCKDIR/started_at" 2>/dev/null || true)"
  else
    now="$(now_epoch)"
    local mtime
    mtime="$(lockdir_mtime_epoch "$LOCKDIR" 2>/dev/null || true)"
    if [[ "${mtime:-}" =~ ^[0-9]+$ ]]; then
      age=$(( now - mtime ))
      if (( age > 2 )); then
        rm -rf "$LOCKDIR" 2>/dev/null || true
      fi
    fi
    return 0
  fi

  now="$(now_epoch)"
  if [[ "$started_at" =~ ^[0-9]+$ ]]; then
    age=$(( now - started_at ))
  else
    rm -rf "$LOCKDIR" 2>/dev/null || true
    return 0
  fi

  if [[ "${recorded_pid:-}" =~ ^[0-9]+$ ]] && (( recorded_pid > 0 )) && (( pid_alive == 0 )); then
    log_warn "lock: clearing (recorded pid=${recorded_pid} not alive, age=${age})"
    rm -rf "$LOCKDIR" 2>/dev/null || true
    return 0
  fi

  if (( age > LOCK_STALE_SECONDS )); then
    if (( pid_alive == 1 )); then
      local cmdline
      cmdline="$(ps -p "$recorded_pid" -o command= 2>/dev/null || true)"
      if [[ "$cmdline" == *"codexbar-usage-status.sh"* ]]; then
        # Do not kill a live tmux run-shell worker just because wall-clock time
        # advanced past the stale threshold. After laptop sleep/wake, a valid
        # refresh can look "old" even though it was merely suspended; killing it
        # makes tmux report the background command as signal 9 / exit 137.
        log_warn "lock: worker still alive pid=${recorded_pid} age=${age}s; keeping lock"
        return 0
      else
        log_warn "lock: pid ${recorded_pid} reused by unrelated process; skipping kill"
        return 0
      fi
    fi
    rm -rf "$LOCKDIR" 2>/dev/null || true
  fi
}

try_acquire_lock() {
  local pid_value="${1:-STARTING}"

  # mkdir is the atomic acquisition primitive; do NOT clear before the first
  # attempt or a concurrent acquirer's live lock can be deleted out from under
  # it (clear-then-mkdir TOCTOU). Only on contention do we clear a genuinely
  # stale lock and retry once. Write pid before started_at so clear_stale_lock_
  # if_needed's pid-alive guard starts protecting the lock as early as possible.
  if mkdir "$LOCKDIR" 2>/dev/null; then
    printf '%s\n' "$pid_value" >"$LOCKDIR/pid" 2>/dev/null || { rm -rf "$LOCKDIR" 2>/dev/null || true; return 1; }
    printf '%s\n' "$(now_epoch)" >"$LOCKDIR/started_at" 2>/dev/null || { rm -rf "$LOCKDIR" 2>/dev/null || true; return 1; }
    return 0
  fi

  clear_stale_lock_if_needed
  mkdir "$LOCKDIR" 2>/dev/null || return 1
  printf '%s\n' "$pid_value" >"$LOCKDIR/pid" 2>/dev/null || { rm -rf "$LOCKDIR" 2>/dev/null || true; return 1; }
  printf '%s\n' "$(now_epoch)" >"$LOCKDIR/started_at" 2>/dev/null || { rm -rf "$LOCKDIR" 2>/dev/null || true; return 1; }
  return 0
}

# release_lock [owner]: removes the lock only while it is still ours, i.e. its
# pid file holds `owner` ($$ by default; spawn_background_refresh_locked's
# pre-spawn lock is "STARTING"). An unconditional rm let a worker whose lock a
# manual refresh had force-stolen delete the NEW holder's lock from its EXIT
# trap, so a tick's merge then read-modify-wrote usage.json alongside the
# manual fetch and could undo it. `--any` is the force-steal itself.
release_lock() {
  local owner="${1:-$$}"
  if [[ "$owner" != --any ]] && [[ "$(cat "$LOCKDIR/pid" 2>/dev/null || true)" != "$owner" ]]; then
    return 0
  fi
  rm -rf "$LOCKDIR" 2>/dev/null || true
}

spawn_background_refresh_locked() {
  local script="$0"
  if [[ "$script" != /* ]]; then
    script="$(cd -- "$(dirname -- "$script")" && pwd)/$(basename -- "$script")"
  fi

  if ! try_acquire_lock; then
    log_debug "spawn: skip (lock busy)"
    return 0
  fi

  if command -v tmux >/dev/null 2>&1; then
    log_debug "spawn: tmux run-shell -b"
    if tmux run-shell -b "CODEXBAR_USAGE_LOCK_HELD=1 CODEXBAR_USAGE_LOCKDIR=\"$LOCKDIR\" \"$script\" --refresh >/dev/null 2>&1" >/dev/null 2>&1; then
      log_debug "spawn: tmux ok"
      return 0
    fi

    log_debug "spawn: tmux failed"
    release_lock STARTING
    return 1
  fi

  log_debug "spawn: nohup"
  nohup env CODEXBAR_USAGE_LOCK_HELD=1 CODEXBAR_USAGE_LOCKDIR="$LOCKDIR" "$script" --refresh >/dev/null 2>&1 &
  local nohup_status=$?
  if (( nohup_status == 0 )); then
    log_debug "spawn: nohup ok"
    return 0
  fi

  log_debug "spawn: nohup failed status=${nohup_status}"
  release_lock STARTING
  return 1
}

ensure_codex_cli_in_path() {
  command -v codex >/dev/null 2>&1 && return 0

  local bin

  local had_nullglob=0
  if shopt -q nullglob; then
    had_nullglob=1
  fi
  shopt -s nullglob
  local candidate
  for candidate in "$HOME/.nvm/versions/node/"*/bin/codex; do
    if [[ -x "$candidate" ]]; then
      bin="${candidate%/codex}"
      PATH="$bin:$PATH"
      export PATH
      break
    fi
  done
  if (( had_nullglob == 0 )); then
    shopt -u nullglob
  fi

  command -v codex >/dev/null 2>&1 && return 0

  if [[ -x "$HOME/.bun/bin/codex" ]]; then
    PATH="$HOME/.bun/bin:$PATH"
    export PATH
    return 0
  fi

  if [[ -x "$HOME/.local/bin/codex" ]]; then
    PATH="$HOME/.local/bin:$PATH"
    export PATH
    return 0
  fi

  return 0
}

ensure_claude_cli_in_path() {
  command -v claude >/dev/null 2>&1 && return 0

  local candidate bin
  for candidate in \
    "$HOME/.local/bin/claude" \
    "$HOME/.bun/bin/claude" \
    "$HOME/.nvm/versions/node/"*/bin/claude; do
    if [[ -x "$candidate" ]]; then
      bin="${candidate%/claude}"
      PATH="$bin:$PATH"
      export PATH
      return 0
    fi
  done

  return 1
}

CLAUDE_OAUTH_KEYCHAIN_SERVICE='Claude Code-credentials'
CLAUDE_OAUTH_REFRESH_LOCKDIR="${CACHE_DIR}/oauth-refresh.lock"
CLAUDE_OAUTH_TOKEN_URL='https://platform.claude.com/v1/oauth/token'
CLAUDE_OAUTH_CLIENT_ID='9d1c250a-e61b-44d9-88ed-5944d1962f5e'
CLAUDE_OAUTH_REFRESH_REAUTH_REQUIRED=0

read_claude_oauth_keychain_blob() {
  command -v security >/dev/null 2>&1 || return 1

  local raw
  raw="$(security find-generic-password -s "$CLAUDE_OAUTH_KEYCHAIN_SERVICE" -w 2>/dev/null || true)"
  [[ -n "${raw:-}" ]] || return 1

  printf '%s' "$raw"
}

read_claude_oauth_access_token() {
  command -v jq >/dev/null 2>&1 || return 1

  local raw token
  raw="$(read_claude_oauth_keychain_blob 2>/dev/null || true)"
  [[ -n "${raw:-}" ]] || return 1

  token="$(printf '%s' "$raw" | jq -er '.claudeAiOauth.accessToken' 2>/dev/null || true)"
  [[ -n "${token:-}" && "$token" == sk-ant-* ]] || return 1

  printf '%s' "$token"
}

read_claude_oauth_refresh_token() {
  command -v jq >/dev/null 2>&1 || return 1

  local raw token
  raw="$(read_claude_oauth_keychain_blob 2>/dev/null || true)"
  [[ -n "${raw:-}" ]] || return 1

  token="$(printf '%s' "$raw" | jq -er '.claudeAiOauth.refreshToken' 2>/dev/null || true)"
  [[ -n "${token:-}" && "$token" == sk-ant-ort* ]] || return 1

  printf '%s' "$token"
}

# Returns 0 (true) when the keychain access token is missing an expiry, already
# expired, or within 120s of expiring. .claudeAiOauth.expiresAt is epoch ms.
claude_oauth_access_token_is_expired() {
  command -v jq >/dev/null 2>&1 || return 1

  local raw exp_ms now_ms
  raw="$(read_claude_oauth_keychain_blob 2>/dev/null || true)"
  [[ -n "${raw:-}" ]] || return 1

  exp_ms="$(printf '%s' "$raw" | jq -er '.claudeAiOauth.expiresAt' 2>/dev/null || true)"
  [[ "$exp_ms" =~ ^[0-9]+$ ]] || return 0   # unknown expiry -> assume it needs refreshing

  now_ms=$(( $(now_epoch) * 1000 ))
  (( exp_ms <= now_ms + 120000 ))
}

# Atomically updates the Claude Code keychain entry with new access/refresh tokens
# while preserving any other fields (subscriptionType, scopes, rateLimitTier, etc.).
# Verifies the refresh token in the keychain still matches `expected_old_refresh`
# right before writing - if Claude Code or another script already rotated it, we
# bail out (prevents overwriting a newer rotation with our own stale tokens).
write_claude_oauth_credentials() {
  local new_access="$1" new_refresh="$2" new_expires_at_ms="$3" expected_old_refresh="$4"

  command -v security >/dev/null 2>&1 || return 1
  command -v jq >/dev/null 2>&1 || return 1

  [[ -n "$new_access" && "$new_access" == sk-ant-oat* ]] || return 1
  [[ -n "$new_refresh" && "$new_refresh" == sk-ant-ort* ]] || return 1
  [[ "$new_expires_at_ms" =~ ^[0-9]+$ ]] || return 1

  local current_blob current_refresh updated_blob
  current_blob="$(read_claude_oauth_keychain_blob 2>/dev/null || true)"
  if [[ -z "${current_blob:-}" ]]; then
    log_warn "oauth-refresh: keychain blob unavailable for write-verify"
    return 1
  fi

  current_refresh="$(printf '%s' "$current_blob" | jq -er '.claudeAiOauth.refreshToken' 2>/dev/null || true)"
  if [[ "$current_refresh" != "$expected_old_refresh" ]]; then
    log_info "oauth-refresh: keychain rotated by another writer; skipping our write"
    return 2
  fi

  updated_blob="$(
    printf '%s' "$current_blob" | jq -c \
      --arg at "$new_access" \
      --arg rt "$new_refresh" \
      --argjson exp "$new_expires_at_ms" \
      '.claudeAiOauth.accessToken = $at
       | .claudeAiOauth.refreshToken = $rt
       | .claudeAiOauth.expiresAt = $exp' 2>/dev/null || true
  )"
  [[ -n "$updated_blob" ]] || { log_warn "oauth-refresh: jq merge failure"; return 1; }

  if ! security add-generic-password -U \
       -s "$CLAUDE_OAUTH_KEYCHAIN_SERVICE" \
       -a "$USER" \
       -w "$updated_blob" >/dev/null 2>&1; then
    log_warn "oauth-refresh: security write failed"
    return 1
  fi

  local verify_blob verify_refresh
  verify_blob="$(read_claude_oauth_keychain_blob 2>/dev/null || true)"
  verify_refresh="$(printf '%s' "$verify_blob" | jq -er '.claudeAiOauth.refreshToken' 2>/dev/null || true)"
  if [[ "$verify_refresh" != "$new_refresh" ]]; then
    log_warn "oauth-refresh: write verification failed (read-back mismatch)"
    return 1
  fi

  return 0
}

try_acquire_refresh_lock() {
  mkdir -p "$CACHE_DIR" 2>/dev/null || true

  if [[ -d "$CLAUDE_OAUTH_REFRESH_LOCKDIR" ]]; then
    local started
    started="$(cat "$CLAUDE_OAUTH_REFRESH_LOCKDIR/started_at" 2>/dev/null || echo 0)"
    # Guard arithmetic against a corrupt/partial lock file: a non-numeric token
    # in $(( )) is treated as a variable name and, under set -u, aborts the
    # whole script (and leaves the lock held). Treat garbage as "stale" (age
    # from epoch 0) so the rm below reclaims it.
    [[ "$started" =~ ^[0-9]+$ ]] || started=0
    local age=$(( $(now_epoch) - started ))
    if (( age > 60 )); then
      rm -rf "$CLAUDE_OAUTH_REFRESH_LOCKDIR" 2>/dev/null || true
    fi
  fi

  mkdir "$CLAUDE_OAUTH_REFRESH_LOCKDIR" 2>/dev/null || return 1
  printf '%s\n' "$(now_epoch)" >"$CLAUDE_OAUTH_REFRESH_LOCKDIR/started_at" 2>/dev/null || true
  return 0
}

release_refresh_lock() {
  rm -rf "$CLAUDE_OAUTH_REFRESH_LOCKDIR" 2>/dev/null || true
}

# True when the Keychain's refresh token is no longer `sent` (another writer
# rotated it), checked now and once more after a short wait for a write
# that is still in flight. CODEXBAR_OAUTH_ROTATION_WAIT (seconds) is for tests.
claude_oauth_refresh_token_rotated_from() {
  local sent="$1" now_refresh
  now_refresh="$(read_claude_oauth_refresh_token 2>/dev/null || true)"
  if [[ -n "$now_refresh" && "$now_refresh" != "$sent" ]]; then
    return 0
  fi
  sleep "${CODEXBAR_OAUTH_ROTATION_WAIT:-2}"
  now_refresh="$(read_claude_oauth_refresh_token 2>/dev/null || true)"
  [[ -n "$now_refresh" && "$now_refresh" != "$sent" ]]
}

# Returns 0 on success (new tokens in keychain ready to use), non-zero on failure.
# On success, the caller can re-read the access token from keychain and retry.
try_oauth_token_refresh() {
  command -v curl >/dev/null 2>&1 || return 1
  command -v jq >/dev/null 2>&1 || return 1

  if ! try_acquire_refresh_lock; then
    log_info "oauth-refresh: another instance is refreshing; skipping"
    return 1
  fi

  local current_refresh
  current_refresh="$(read_claude_oauth_refresh_token 2>/dev/null || true)"
  if [[ -z "${current_refresh:-}" ]]; then
    log_warn "oauth-refresh: no refresh token in keychain"
    release_refresh_lock
    return 1
  fi

  local body_file
  body_file="$(umask 077 && mktemp "${CACHE_DIR}/oauth.body.XXXXXX")" || { release_refresh_lock; return 1; }
  CODEXBAR_TMP_FILES+=("$body_file")

  {
    printf 'grant_type=refresh_token'
    printf '&client_id=%s' "$CLAUDE_OAUTH_CLIENT_ID"
    printf '&refresh_token='
    printf '%s' "$current_refresh"
  } >"$body_file" 2>/dev/null || { rm -f "$body_file"; release_refresh_lock; return 1; }

  local response rc
  response="$(curl -sS --max-time 10 \
    -X POST "$CLAUDE_OAUTH_TOKEN_URL" \
    -H 'Content-Type: application/x-www-form-urlencoded' \
    -H 'User-Agent: claude-cli/1.0' \
    --data-binary @"$body_file" 2>/dev/null)"
  rc=$?
  rm -f "$body_file" 2>/dev/null

  if (( rc != 0 )); then
    log_warn "oauth-refresh: curl failed rc=${rc}"
    release_refresh_lock
    return 1
  fi

  if printf '%s' "$response" | jq -e '.error' >/dev/null 2>&1; then
    local err_type err_msg
    err_type="$(printf '%s' "$response" | jq -r '
      (try .error.type catch null) //
      (if (.error | type) == "string" then .error else "unknown" end)
    ' 2>/dev/null)"
    err_msg="$(printf '%s' "$response" | jq -r '
      (try .error.message catch null) //
      .error_description //
      ""
    ' 2>/dev/null)"
    err_msg="${err_msg//$'\n'/ }"
    log_warn "oauth-refresh: endpoint returned error type=${err_type} msg=${err_msg}"
    case "$err_type" in
      invalid_grant|invalid_token|authentication_error)
        # Claude Code refreshes the same Keychain item without our lock, so
        # a refresh token it has just rotated is "not found or invalid" here
        # (10:15:31Z and 18:24:46Z, 2026-10-21/22). If the Keychain holds
        # another refresh token now, or a moment later once its write lands,
        # the login is fine and the caller retries with the new access token;
        # only the same credentials still in place mean "log in again".
        if claude_oauth_refresh_token_rotated_from "$current_refresh"; then
          log_info "oauth-refresh: lost the rotation race to another writer; using its tokens"
        else
          CLAUDE_OAUTH_REFRESH_REAUTH_REQUIRED=1
        fi
        ;;
    esac
    release_refresh_lock
    return 1
  fi

  local new_access new_refresh expires_in
  new_access="$(printf '%s' "$response" | jq -er '.access_token' 2>/dev/null || true)"
  new_refresh="$(printf '%s' "$response" | jq -er '.refresh_token' 2>/dev/null || true)"
  # A whole number or the default. `jq -er … || echo 28800` printed "null"
  # AND 28800 for a missing field, and the arithmetic below then died on
  # 'null: unbound variable' AFTER the endpoint had rotated the refresh token
  # and BEFORE the new pair was saved: both lost, the keychain left holding a
  # revoked token, every session on the account sent to /login.
  expires_in="$(printf '%s' "$response" | jq -r '.expires_in | numbers | floor' 2>/dev/null || true)"
  [[ "$expires_in" =~ ^[0-9]+$ ]] || expires_in=28800

  if [[ -z "$new_access" || "$new_access" != sk-ant-oat* ]] \
     || [[ -z "$new_refresh" || "$new_refresh" != sk-ant-ort* ]]; then
    log_warn "oauth-refresh: malformed response from token endpoint"
    release_refresh_lock
    return 1
  fi

  local new_expires_at_ms
  new_expires_at_ms=$(( ($(now_epoch) + expires_in) * 1000 ))

  local write_rc
  write_claude_oauth_credentials "$new_access" "$new_refresh" "$new_expires_at_ms" "$current_refresh"
  write_rc=$?
  release_refresh_lock

  if (( write_rc == 2 )); then
    return 0
  fi
  if (( write_rc != 0 )); then
    log_warn "oauth-refresh: keychain write failed; new tokens lost (will retry next failure)"
    return 1
  fi

  log_info "oauth-refresh: success (token rotated, expires in ${expires_in}s)"
  return 0
}

# One usage request. Sets CLAUDE_USAGE_RAW (the body; empty when curl failed)
# and CLAUDE_USAGE_STATUS (the HTTP status; "000" for no response, e.g. rc 28
# after @codexbar_web_timeout or rc 6; empty when unknown). Called directly,
# not in $(), so the caller sees both. The status exists so a token refresh is
# tried only on 401/403: every empty body used to rotate the shared Keychain
# tokens, so each timeout was one more chance to race Claude Code's own
# refresh (50 needless rotations in three days of logs, 2026-10-22).
CLAUDE_USAGE_RAW=''
CLAUDE_USAGE_STATUS=''
claude_usage_request() {
  local token="$1"
  CLAUDE_USAGE_RAW='' CLAUDE_USAGE_STATUS=''
  command -v curl >/dev/null 2>&1 || return 1

  local cfg result rc last
  cfg="$(umask 077 && mktemp "${CACHE_DIR}/curl.cfg.XXXXXX")" || return 1
  CODEXBAR_TMP_FILES+=("$cfg")

  {
    printf 'silent\n'
    printf 'show-error\n'
    printf 'max-time = %s\n' "$WEB_TIMEOUT_SECONDS"
    printf 'header = "Authorization: Bearer %s"\n' "$token"
    printf 'header = "anthropic-beta: oauth-2025-04-20"\n'
    printf 'header = "Content-Type: application/json"\n'
    printf 'write-out = "\\n%%{http_code}"\n'
    printf 'url = "https://api.anthropic.com/api/oauth/usage"\n'
  } >"$cfg" 2>/dev/null || { rm -f "$cfg" 2>/dev/null; return 1; }

  result="$(curl --config "$cfg" 2>/dev/null)"
  rc=$?
  rm -f "$cfg" 2>/dev/null
  last="${result##*$'\n'}"
  if [[ "$result" == *$'\n'* && "$last" =~ ^[0-9]{3}$ ]]; then
    CLAUDE_USAGE_STATUS="$last"
    result="${result%$'\n'*}"
  fi
  if (( rc != 0 )); then
    log_warn "refresh[claude]: usage request failed (curl rc=${rc} http=${CLAUDE_USAGE_STATUS:-?})"
    [[ -n "$CLAUDE_USAGE_STATUS" ]] || CLAUDE_USAGE_STATUS='000'
    return 1
  fi
  CLAUDE_USAGE_RAW="$result"
}

# The usage request was rejected for its credentials: a 401, a 403 that is not
# a permission_error, or an auth error in the body. A permission_error 403 (a
# scope or org-policy refusal) says nothing about the token's validity: a
# refresh rotated Claude Code's shared tokens on every fetch only to get the
# same 403 and report 'Need to log in' (2026-10-22). It stays a plain fetch
# failure for the backoff ladder, as before the status code was consulted.
claude_usage_auth_rejected() {
  [[ "$CLAUDE_USAGE_STATUS" == 401 ]] \
    || { [[ "$CLAUDE_USAGE_STATUS" == 403 ]] \
           && ! printf '%s' "$CLAUDE_USAGE_RAW" \
                | jq -e '(try .error.type catch null) == "permission_error"' >/dev/null 2>&1; } \
    || claude_oauth_response_is_auth_error "$CLAUDE_USAGE_RAW"
}

# One fetch's worth of output, in the shape every provider answers in. The
# three families are structural — session (the short rolling window), weekly,
# and scoped (whatever narrower cap the provider also enforces, if any) — and
# each carries the same five facts, so refresh_cache renders any provider
# through one code path.
FETCH_SESSION_USED=''
FETCH_WEEKLY_USED=''
FETCH_SCOPED_USED=''
FETCH_SESSION_WINDOW_MINUTES=''
FETCH_WEEKLY_WINDOW_MINUTES=''
FETCH_SCOPED_WINDOW_MINUTES=''
FETCH_SESSION_RESETS_AT=''
FETCH_WEEKLY_RESETS_AT=''
FETCH_SCOPED_RESETS_AT=''
FETCH_SESSION_LABEL='Session'
FETCH_WEEKLY_LABEL='Weekly'
FETCH_SCOPED_LABEL=''
FETCH_SESSION_SEVERITY='normal'
FETCH_WEEKLY_SEVERITY='normal'
FETCH_SCOPED_SEVERITY='normal'
FETCH_SESSION_LOCKED=0
FETCH_WEEKLY_LOCKED=0
FETCH_SCOPED_LOCKED=0
# What spent the window, as the provider itself breaks it down: a JSON array
# of {key, display_name, percent}. Published in the provider's block so a
# reader gets it without opening the raw file. "[]" where the provider has no
# such breakdown, which is every provider but Claude today.
FETCH_BREAKDOWN_JSON='[]'
FETCH_CREDITS_REMAINING='null'
FETCH_AUTH_REQUIRED=0
# The endpoint answered, but with rate_limit_error. Not a broken fetch: the
# budget is per account token and shared with every Claude Code session on it,
# so this happens under heavy use even at one request per poll interval.
FETCH_RATE_LIMITED=0

reset_fetch_outputs() {
  FETCH_SESSION_USED=''
  FETCH_WEEKLY_USED=''
  FETCH_SCOPED_USED=''
  FETCH_SESSION_WINDOW_MINUTES=''
  FETCH_WEEKLY_WINDOW_MINUTES=''
  FETCH_SCOPED_WINDOW_MINUTES=''
  FETCH_SESSION_RESETS_AT=''
  FETCH_WEEKLY_RESETS_AT=''
  FETCH_SCOPED_RESETS_AT=''
  # Whether the account has a session window: 1, 0 (weekly-only), or ''
  # (unknown). See "WEEKLY-ONLY ACCOUNTS".
  FETCH_SESSION_LIMIT=''
  FETCH_SESSION_LABEL='Session'
  FETCH_WEEKLY_LABEL='Weekly'
  FETCH_SCOPED_LABEL=''
  FETCH_SESSION_SEVERITY='normal'
  FETCH_WEEKLY_SEVERITY='normal'
  FETCH_SCOPED_SEVERITY='normal'
  FETCH_SESSION_LOCKED=0
  FETCH_WEEKLY_LOCKED=0
  FETCH_SCOPED_LOCKED=0
  FETCH_BREAKDOWN_JSON='[]'
  FETCH_CREDITS_REMAINING='null'
  FETCH_AUTH_REQUIRED=0
  FETCH_RATE_LIMITED=0
  CLAUDE_OAUTH_REFRESH_REAUTH_REQUIRED=0
}

# Persist a provider's raw payload next to the summary, for consumers that
# want more than the three percentages. Claude's keeps the unsuffixed name
# (usage-raw.json) because that name is part of the published contract.
persist_raw_payload() {
  local provider="${1:-}" payload="${2:-}"

  [[ -n "${provider:-}" && -n "${payload:-}" ]] || return 0

  local target tmp
  target="$(raw_file_for "$provider")"
  tmp="$(umask 077 && mktemp "${target}.tmp.XXXXXX" 2>/dev/null)" || return 0
  if printf '%s\n' "$payload" >"$tmp" 2>/dev/null; then
    mv -f "$tmp" "$target" 2>/dev/null || rm -f "$tmp" 2>/dev/null || true
  else
    rm -f "$tmp" 2>/dev/null || true
  fi
  return 0
}

fetch_via_codexbar_codex() {
  reset_fetch_outputs

  if ! command -v codexbar >/dev/null 2>&1; then
    log_warn "refresh[codex]: missing tool codexbar"
    return 1
  fi

  ensure_codex_cli_in_path

  # Scope the legacy approval-policy adapter to this usage probe. Preserve an
  # explicit executable override and leave the user's interactive CLI alone.
  local codex_cli codex_compat
  codex_cli="${CODEX_CLI_PATH:-$(command -v codex)}"
  codex_compat="${BASH_SOURCE[0]%/*}/codexbar-codex-compat.sh"

  local fetch_out fetch_err fetch_status stderr_file
  stderr_file="$(mktemp "${CACHE_DIR}/codexbar.stderr.XXXXXX")"
  CODEXBAR_TMP_FILES+=("$stderr_file")

  set +e
  fetch_out="$(CODEXBAR_CODEX_REAL_CLI="$codex_cli" CODEX_CLI_PATH="$codex_compat" codexbar --provider codex --format json --json-only --web-timeout "$WEB_TIMEOUT_SECONDS" 2>"$stderr_file")"
  local fetch_status=$?
  set -e
  fetch_err="$(cat "$stderr_file" 2>/dev/null || true)"

  if (( fetch_status != 0 )); then
    if [[ "$fetch_out" == *"Unknown option --json-only"* || "$fetch_err" == *"Unknown option --json-only"* ]]; then
      : >"$stderr_file" 2>/dev/null || true
      set +e
      fetch_out="$(CODEXBAR_CODEX_REAL_CLI="$codex_cli" CODEX_CLI_PATH="$codex_compat" codexbar --provider codex --format json --web-timeout "$WEB_TIMEOUT_SECONDS" 2>"$stderr_file")"
      fetch_status=$?
      set -e
      fetch_err="$(cat "$stderr_file" 2>/dev/null || true)"
    fi
  fi

  rm -f "$stderr_file" 2>/dev/null || true

  if (( fetch_status != 0 )); then
    log_warn_trunc "refresh[codex]: codexbar nonzero status=${fetch_status} err=${fetch_err} out=${fetch_out}" 300
    return 1
  fi

  local normalized session_limit weekly_limit session_raw weekly_raw
  if ! normalized="$(printf '%s' "$fetch_out" | jq -ser '[.[] | (if type=="array" then .[0] else . end)] | map(select(.usage?)) | .[0]' 2>/dev/null)"; then
    log_warn_trunc "refresh[codex]: jq parse failure (normalize) out=${fetch_out}" 300
    return 1
  fi

  # CodexBar has changed/expanded its JSON a few times. Do not trust field
  # names alone: select the 5-hour/session and 7-day/weekly limits by their
  # windowMinutes. Fall back to the ORIGINAL primary/secondary slots only
  # when their duration is unknown. Filtering null slots before indexing
  # promoted a weekly-only account's secondary into a fake session window.
  # An absent window is normal and stays null through cache and history.
  if ! session_limit="$(printf '%s' "$normalized" | jq -c '
    . as $root
    |
    [.usage.primary?, .usage.secondary?, .openaiDashboard.primaryLimit?, .openaiDashboard.secondaryLimit?]
    | map(select(type == "object" and (.usedPercent? != null)))
    | (map(select(((.windowMinutes? // 0) | tonumber) > 0 and ((.windowMinutes? // 0) | tonumber) <= 360)) | first)
      // (($root.usage.primary? // $root.openaiDashboard.primaryLimit?)
        | select(type == "object" and (.usedPercent? != null) and .windowMinutes? == null)) // null
  ' 2>/dev/null)"; then
    log_warn "refresh[codex]: jq parse failure (session limit)"
    return 1
  fi
  if ! weekly_limit="$(printf '%s' "$normalized" | jq -c '
    . as $root
    |
    [.usage.primary?, .usage.secondary?, .openaiDashboard.primaryLimit?, .openaiDashboard.secondaryLimit?]
    | map(select(type == "object" and (.usedPercent? != null)))
    | (map(select(((.windowMinutes? // 0) | tonumber) >= 1000)) | first)
      // (($root.usage.secondary? // $root.openaiDashboard.secondaryLimit?)
        | select(type == "object" and (.usedPercent? != null) and .windowMinutes? == null)) // null
  ' 2>/dev/null)"; then
    log_warn "refresh[codex]: jq parse failure (weekly limit)"
    return 1
  fi

  session_raw=''
  weekly_raw=''
  if [[ "$session_limit" != null ]] && ! session_raw="$(printf '%s' "$session_limit" | jq -er '.usedPercent | tonumber' 2>/dev/null)"; then
    log_warn "refresh[codex]: jq parse failure (session usedPercent)"
    return 1
  fi
  if [[ "$weekly_limit" != null ]] && ! weekly_raw="$(printf '%s' "$weekly_limit" | jq -er '.usedPercent | tonumber' 2>/dev/null)"; then
    log_warn "refresh[codex]: jq parse failure (weekly usedPercent)"
    return 1
  fi

  FETCH_SESSION_USED="$session_raw"
  FETCH_WEEKLY_USED="$weekly_raw"
  # No 5-hour window reported at all: a weekly-only account (today's Codex
  # plans), published as session_limit false.
  if [[ "$session_limit" == null ]]; then
    FETCH_SESSION_LIMIT=0
  else
    FETCH_SESSION_LIMIT=1
  fi
  FETCH_SESSION_WINDOW_MINUTES="$(printf '%s' "$session_limit" | jq -er '.windowMinutes // empty | tonumber' 2>/dev/null || true)"
  FETCH_WEEKLY_WINDOW_MINUTES="$(printf '%s' "$weekly_limit" | jq -er '.windowMinutes // empty | tonumber' 2>/dev/null || true)"
  # The long window is not a week on every plan (free: one day).
  case "${FETCH_WEEKLY_WINDOW_MINUTES%%.*}" in
    1440) FETCH_WEEKLY_LABEL='Daily' ;;
    4320[0-9]|44640) FETCH_WEEKLY_LABEL='Monthly' ;;
  esac

  local iso
  iso="$(printf '%s' "$session_limit" | jq -er -r '.resetsAt // empty | tostring' 2>/dev/null || true)"
  if [[ -n "${iso:-}" ]]; then
    FETCH_SESSION_RESETS_AT="$(iso_utc_to_epoch "$iso" 2>/dev/null || true)"
  fi
  if [[ -z "${FETCH_SESSION_RESETS_AT:-}" ]]; then
    local reset_description fetch_now
    reset_description="$(printf '%s' "$session_limit" | jq -er -r '.resetDescription // empty | tostring' 2>/dev/null || true)"
    fetch_now="$(now_epoch)"
    if [[ -n "${reset_description:-}" ]]; then
      FETCH_SESSION_RESETS_AT="$(codex_reset_description_to_epoch "$reset_description" "$fetch_now" "$FETCH_SESSION_WINDOW_MINUTES" 2>/dev/null || true)"
    fi
  fi
  iso="$(printf '%s' "$weekly_limit" | jq -er -r '.resetsAt // empty | tostring' 2>/dev/null || true)"
  if [[ -n "${iso:-}" ]]; then
    FETCH_WEEKLY_RESETS_AT="$(iso_utc_to_epoch "$iso" 2>/dev/null || true)"
  fi

  # Codex's third window. `tertiary` when the account has one; otherwise the
  # first extra rate window CodexBar reports (today: "gpt-reserve", a 7-day
  # reserve pool). Named by the provider, not by us — see SCOPED_MODEL_NAME.
  # Absent is normal and is not a failure: the block publishes scoped_used
  # null and the module renders "n/a".
  local scoped_limit
  scoped_limit="$(printf '%s' "$normalized" | jq -c '
    (.usage.tertiary? | select(type == "object" and (.usedPercent? != null)))
    // ([ .usage.extraRateWindows[]?
          | select((.window?.usedPercent? // null) != null)
          | (.window + {title: (.title // .id // "")}) ] | first)
    // empty
  ' 2>/dev/null || true)"

  if [[ -n "${scoped_limit:-}" ]]; then
    FETCH_SCOPED_USED="$(printf '%s' "$scoped_limit" | jq -er '.usedPercent | tonumber' 2>/dev/null || true)"
    if [[ -n "${FETCH_SCOPED_USED:-}" ]]; then
      FETCH_SCOPED_WINDOW_MINUTES="$(printf '%s' "$scoped_limit" | jq -er '.windowMinutes // empty | tonumber' 2>/dev/null || true)"
      FETCH_SCOPED_LABEL="$(printf '%s' "$scoped_limit" | jq -er -r '.title // empty' 2>/dev/null || true)"
      [[ -n "${FETCH_SCOPED_LABEL:-}" ]] || FETCH_SCOPED_LABEL='Reserve'

      iso="$(printf '%s' "$scoped_limit" | jq -er -r '.resetsAt // empty | tostring' 2>/dev/null || true)"
      if [[ -n "${iso:-}" ]]; then
        FETCH_SCOPED_RESETS_AT="$(iso_utc_to_epoch "$iso" 2>/dev/null || true)"
      fi
      if [[ -z "${FETCH_SCOPED_RESETS_AT:-}" ]]; then
        local scoped_description
        scoped_description="$(printf '%s' "$scoped_limit" | jq -er -r '.resetDescription // empty | tostring' 2>/dev/null || true)"
        if [[ -n "${scoped_description:-}" ]]; then
          FETCH_SCOPED_RESETS_AT="$(codex_reset_description_to_epoch "$scoped_description" "$(now_epoch)" "$FETCH_SCOPED_WINDOW_MINUTES" 2>/dev/null || true)"
        fi
      fi
    fi
  else
    log_debug "refresh[codex]: no tertiary or extra rate window reported"
  fi

  # The normalized object rather than the raw array: one provider payload per
  # file, the same shape Claude's raw file has.
  # Credits are an absolute balance, not another percentage window. Keep
  # missing/malformed data null; zero and negative balances are real readings.
  FETCH_CREDITS_REMAINING="$(printf '%s' "$normalized" | jq -c '
    (try .credits.remaining catch null) | if type == "number" then . else null end
  ')"
  persist_raw_payload codex "$normalized"

  return 0
}

claude_oauth_response_is_auth_error() {
  local response="$1"
  [[ -n "$response" ]] || return 1
  printf '%s' "$response" | jq -e '
    ((try .error.type catch null) == "authentication_error")
    or ((.error | type) == "string" and (.error == "invalid_token" or .error == "invalid_grant"))
  ' >/dev/null 2>&1
}

# A weekly-only answer (five_hour null): log what .limits[] holds, once per
# account (the marker keeps the account key), so whether the endpoint still
# lists a `session` limit for such an account is on record without logging
# it on every poll. The WARN line for a failed fetch truncates the payload
# before .limits[], and usage-raw.json keeps only the latest answer.
claude_log_weekly_only_limits() {
  local raw="${1:-}" marker="${CACHE_DIR}/claude-weekly-only.logged" key seen='' kinds
  load_claude_account
  key="${CLAUDE_ACCOUNT_KEY:-?}"
  { IFS= read -r seen <"$marker"; } 2>/dev/null || true
  [[ "$seen" == "$key" ]] && return 0
  kinds="$(printf '%s' "$raw" | jq -c '[ .limits[]? | objects
      | {kind, percent, is_active, resets_at} | with_entries(select(.value != null)) ]' 2>/dev/null || true)"
  log_info "$(truncate_msg "refresh[claude]: weekly-only answer (five_hour null) for ${key}; limits=${kinds:-?}" 600)"
  printf '%s\n' "$key" >"$marker" 2>/dev/null || true
  return 0
}

fetch_via_claude_oauth() {
  reset_fetch_outputs

  local token raw
  # Proactively refresh a known-expired/near-expired access token (common after
  # a long sleep) so the first post-wake attempt isn't wasted on an expired
  # token and a transient network blip can't push backoff to its ceiling.
  if claude_oauth_access_token_is_expired; then
    log_info "refresh[claude]: access token expired/near-expiry; refreshing proactively"
    try_oauth_token_refresh || true
  fi

  token="$(read_claude_oauth_access_token 2>/dev/null || true)"
  if [[ -z "${token:-}" ]]; then
    log_warn "refresh[claude]: keychain token unavailable"
    if (( CLAUDE_OAUTH_REFRESH_REAUTH_REQUIRED != 0 )) \
       || [[ -z "$(read_claude_oauth_refresh_token 2>/dev/null || true)" ]]; then
      FETCH_AUTH_REQUIRED=1
    fi
    return 1
  fi

  claude_usage_request "$token" || true
  raw="$CLAUDE_USAGE_RAW"

  # Only a request rejected for its credentials (claude_usage_auth_rejected:
  # 401, a non-permission 403, or an auth error in the body) is worth a token
  # refresh. A timeout, a network error or a 5xx is
  # a plain fetch failure for the backoff ladder: refreshing on those rotated
  # Claude Code's tokens for nothing (claude_usage_request).
  if claude_usage_auth_rejected; then
    log_info "refresh[claude]: auth rejected (http=${CLAUDE_USAGE_STATUS:-?}); attempting token refresh"
    local used_token="$token"
    try_oauth_token_refresh || true
    # Re-fetch whenever the Keychain now holds another access token: ours
    # from the refresh, or one Claude Code wrote meanwhile. The latter is the
    # race try_oauth_token_refresh loses with invalid_grant (10:15:31Z on
    # 2026-10-22, 'Need to log in' for a login that worked 74s later).
    token="$(read_claude_oauth_access_token 2>/dev/null || true)"
    if [[ -n "${token:-}" && "$token" != "$used_token" ]]; then
      claude_usage_request "$token" || true
      raw="$CLAUDE_USAGE_RAW"
    else
      raw=''
    fi

    if [[ -z "${raw:-}" ]]; then
      log_warn "refresh[claude]: no usable oauth response after refresh attempt"
      if (( CLAUDE_OAUTH_REFRESH_REAUTH_REQUIRED != 0 )) \
         || [[ -z "$(read_claude_oauth_refresh_token 2>/dev/null || true)" ]]; then
        FETCH_AUTH_REQUIRED=1
      fi
      return 1
    fi
    if claude_usage_auth_rejected; then
      log_warn "refresh[claude]: auth error persists after refresh attempt"
      FETCH_AUTH_REQUIRED=1
      return 1
    fi
  fi

  if [[ -z "${raw:-}" ]] || ! printf '%s' "$raw" | jq -e . >/dev/null 2>&1; then
    log_warn "refresh[claude]: empty/unparseable oauth response (http=${CLAUDE_USAGE_STATUS:-?}); not refreshing the token"
    return 1
  fi

  if printf '%s' "$raw" | jq -e '(try .error.type catch null) == "rate_limit_error"' >/dev/null 2>&1; then
    log_warn "refresh[claude]: rate limited by the usage endpoint"
    FETCH_RATE_LIMITED=1
    return 1
  fi

  # The weekly window is required; the 5-hour one is not. A weekly-only
  # account answers "five_hour": null (first seen 2026-11-02 on a slot that
  # cswap had already recorded without one), and gating on both failed every
  # fetch for it into the backoff ladder. See "WEEKLY-ONLY ACCOUNTS".
  if ! printf '%s' "$raw" | jq -e '(.seven_day | type) == "object"
                                   and ((.five_hour | type) == "object" or .five_hour == null)' >/dev/null 2>&1; then
    log_warn_trunc "refresh[claude]: missing usage fields out=${raw}" 300
    return 1
  fi

  # Persist the full endpoint response for consumers that want more than the
  # session/weekly percentages (the extra-usage fields, the per-limit detail).
  # Best-effort.
  persist_raw_payload claude "$raw"

  # A five_hour object with a null utilization AND no resets_at says no more
  # than a null five_hour does, and is read the same way (UsageBar's cswap
  # bridge agrees: cswap stores that as pct None and the bridge drops it).
  # {utilization: 0, resets_at: null} is the idle shape, and stays a limit.
  local session_raw='' weekly_raw session_iso=''
  if printf '%s' "$raw" | jq -e '(.five_hour | type) == "object"
        and ((.five_hour.utilization // null) != null or (.five_hour.resets_at // null) != null)' >/dev/null 2>&1; then
    if ! session_raw="$(printf '%s' "$raw" | jq -er '.five_hour.utilization' 2>/dev/null)"; then
      log_warn "refresh[claude]: missing five_hour.utilization"
      return 1
    fi
    session_iso="$(printf '%s' "$raw" | jq -er -r '.five_hour.resets_at // empty | tostring' 2>/dev/null || true)"
    FETCH_SESSION_LIMIT=1
  else
    # No five_hour. Should the endpoint ever move the session to .limits[]
    # only, take it from there; otherwise the account has no session limit.
    # Only a session entry that shows a WINDOW counts (a reset time, or usage
    # in it): a 0% entry with no reset is what an idle 5-hour account reports
    # beside a real five_hour object, so beside a null five_hour it proves
    # nothing and must not bring the row back.
    local session_entry
    session_entry="$(printf '%s' "$raw" | jq -c '
        [ .limits[]? | objects | select((.kind? // "") == "session")
          | select((.percent | type) == "number")
          | select(.percent > 0 or (.resets_at // null) != null) ] | first // empty' 2>/dev/null || true)"
    if [[ -n "${session_entry:-}" ]]; then
      session_raw="$(printf '%s' "$session_entry" | jq -er '.percent' 2>/dev/null || true)"
      session_iso="$(printf '%s' "$session_entry" | jq -er -r '.resets_at // empty | tostring' 2>/dev/null || true)"
      FETCH_SESSION_LIMIT=1
    else
      FETCH_SESSION_LIMIT=0
    fi
    claude_log_weekly_only_limits "$raw"
  fi
  if ! weekly_raw="$(printf '%s' "$raw" | jq -er '.seven_day.utilization' 2>/dev/null)"; then
    log_warn "refresh[claude]: missing seven_day.utilization"
    return 1
  fi

  FETCH_SESSION_USED="$session_raw"
  FETCH_WEEKLY_USED="$weekly_raw"
  if (( FETCH_SESSION_LIMIT == 1 )); then
    FETCH_SESSION_WINDOW_MINUTES=300
  fi
  FETCH_WEEKLY_WINDOW_MINUTES=10080

  local iso
  if [[ -n "${session_iso:-}" ]]; then
    FETCH_SESSION_RESETS_AT="$(iso_utc_to_epoch "$session_iso" 2>/dev/null || true)"
  fi
  iso="$(printf '%s' "$raw" | jq -er -r '.seven_day.resets_at // empty | tostring' 2>/dev/null || true)"
  if [[ -n "${iso:-}" ]]; then
    FETCH_WEEKLY_RESETS_AT="$(iso_utc_to_epoch "$iso" 2>/dev/null || true)"
  fi

  # Model-scoped weekly limit (Fable, by default). It lives only in .limits[];
  # there is no top-level seven_day_<model> key for it. Absent scope => module
  # renders "n/a" rather than failing the whole refresh.
  local scoped_limit
  scoped_limit="$(printf '%s' "$raw" | jq -c \
    --arg m "$SCOPED_MODEL_NAME" '
      [ .limits[]?
        | select((.kind? // "") == "weekly_scoped")
        | select(((.scope?.model?.display_name? // "") | ascii_downcase)
                 | startswith($m | ascii_downcase))
      ] | first // empty
    ' 2>/dev/null || true)"

  if [[ -n "${scoped_limit:-}" ]]; then
    FETCH_SCOPED_USED="$(printf '%s' "$scoped_limit" | jq -er '.percent | tonumber' 2>/dev/null || true)"
    if [[ -n "${FETCH_SCOPED_USED:-}" ]]; then
      FETCH_SCOPED_WINDOW_MINUTES=10080
      # The endpoint's own name for the window, not the option we matched on:
      # @codexbar_scoped_model matches by prefix, so "Fable" can select a limit
      # the endpoint calls "Fable 5.1", and the panel should say the latter.
      FETCH_SCOPED_LABEL="$(printf '%s' "$scoped_limit" | jq -er -r '.scope?.model?.display_name // empty' 2>/dev/null || true)"
      [[ -n "${FETCH_SCOPED_LABEL:-}" ]] || FETCH_SCOPED_LABEL="$SCOPED_MODEL_NAME"
      iso="$(printf '%s' "$scoped_limit" | jq -er -r '.resets_at // empty | tostring' 2>/dev/null || true)"
      if [[ -n "${iso:-}" ]]; then
        FETCH_SCOPED_RESETS_AT="$(iso_utc_to_epoch "$iso" 2>/dev/null || true)"
      fi
    fi
  else
    log_debug "refresh[claude]: no weekly_scoped limit for model=${SCOPED_MODEL_NAME}"
  fi

  # Severity and the locked flag, per family, straight from .limits[]. They
  # travel in the provider block so a reader has every fact about a window in
  # one file instead of reopening the raw payload for one boolean.
  local kinds=(session weekly_all weekly_scoped) families=(SESSION WEEKLY SCOPED)
  local i limit_entry severity locked
  for i in 0 1 2; do
    # A weekly-only account's session stays "normal", unlocked: whatever a
    # session entry says, it is not a window this account is held to.
    (( i == 0 && FETCH_SESSION_LIMIT == 0 )) && continue
    limit_entry="$(printf '%s' "$raw" | jq -c --arg k "${kinds[$i]}" \
      '[ .limits[]? | select((.kind? // "") == $k) ] | first // empty' 2>/dev/null || true)"
    [[ -n "${limit_entry:-}" ]] || continue

    severity="$(printf '%s' "$limit_entry" | jq -er -r '.severity // empty' 2>/dev/null || true)"
    [[ -n "${severity:-}" ]] || severity='normal'
    if printf '%s' "$limit_entry" | jq -e '(.locked_reason // null) != null' >/dev/null 2>&1; then
      locked=1
    else
      locked=0
    fi

    printf -v "FETCH_${families[$i]}_SEVERITY" '%s' "$severity"
    printf -v "FETCH_${families[$i]}_LOCKED" '%s' "$locked"
  done

  # What spent the week ("Claude Code 98%, Chats 1%").
  FETCH_BREAKDOWN_JSON="$(printf '%s' "$raw" | jq -c '
    [ .seven_day_breakdown?.rows[]?
      | select((.percent? // null) != null)
      | {key: (.key // ""), display_name: (.display_name // .key // ""), percent: .percent}
    ]' 2>/dev/null || true)"
  [[ -n "${FETCH_BREAKDOWN_JSON:-}" ]] || FETCH_BREAKDOWN_JSON='[]'

  return 0
}

cache_auth_required() {
  provider_enabled claude || return 1
  [[ -f "$CACHE_FILE" ]] || return 1
  command -v jq >/dev/null 2>&1 || return 1
  # The provider block is the authority; the top level is checked too so a
  # cache written before the providers map existed still answers.
  jq -e '((.providers.claude.state? // .state) == "auth_required")' "$CACHE_FILE" >/dev/null 2>&1
}

login_claude_oauth() {
  if ! ensure_claude_cli_in_path; then
    printf '%s\n' 'Claude CLI was not found. Install it, then press prefix + u again.' >&2
    printf '%s' 'Press Enter to close... '
    IFS= read -r _ || true
    return 1
  fi

  printf '%s\n\n' 'Opening Claude subscription login in your browser...'
  if ! env -u ANTHROPIC_API_KEY -u ANTHROPIC_AUTH_TOKEN claude auth login --claudeai; then
    printf '\n%s\n' 'Login was not completed.' >&2
    printf '%s' 'Press Enter to close... '
    IFS= read -r _ || true
    return 1
  fi

  reset_refresh_backoff
  CODEXBAR_USAGE_FORCE_REFRESH=1 refresh_cache || true
  publish_to_tmux_opts || true
  command -v tmux >/dev/null 2>&1 && tmux refresh-client -S >/dev/null 2>&1 || true

  if cache_auth_required; then
    printf '\n%s\n' 'Login finished, but usage could not be refreshed yet. The bar will retry automatically.'
    printf '%s' 'Press Enter to close... '
    IFS= read -r _ || true
  fi
}

# ── The published cache ─────────────────────────────────────────────────────
#
# usage.json is written HERE and nowhere else, and read by three programs that
# never write it: the tmux modules, UsageBar's menu bar popover, and CuaNotch's
# usage panel. That makes its shape a cross-repo contract, and cua-notch's
# dev/check-invariants pins four parts of it against this file on every commit.
#
#   {
#     "updated_at": …, "state": "ok",          ← the PRIMARY provider's block,
#     "session_used": …, "weekly_used": …,        flattened. Always Claude.
#     "scoped_used": …, … ,                       Does NOT follow the display
#     "schema": 2,                                option — a reader that wants
#     "primary_provider": "claude",               "the Claude numbers" can go
#     "display_provider": "claude",               on reading the root forever.
#     "providers": { "claude": {…}, "codex": {…} }
#   }
#
# A provider block carries the SAME key names as the root plus its own
# label/severity/locked/breakdown/file pointers, so a reader written against
# the root works against a block unchanged. Claude's block also says whose
# numbers they are — `account` (the key "Which Claude account" describes) and
# `account_email` — and a reader that wants to stay right across a cswap
# switch compares `account` with ~/.claude.json the same way this script does;
# a status patch leaves both alone, so a failed fetch never relabels the
# previous account's numbers as the new one's. A provider that is not configured
# has NO ENTRY — absence, not a state string, is how "draw nothing" is said.
#
# WEEKLY-ONLY ACCOUNTS. `session_limit` says whether the block's account HAS a
# 5-hour session window at all:
#   true   it does: session_* as always ("idle" between windows included)
#   false  it does not (Claude's endpoint answers "five_hour": null, or a
#          five_hour with utilization null and no resets_at; cswap's lastGood
#          has no five_hour, or one with pct null and no resets_at; Codex
#          reports no primary window). {utilization 0, resets_at null} is the
#          idle shape and stays true:
#          session_used/_window_minutes/_resets_at null, session_text "n/a",
#          session_color/_pace_color "brightblack", session_pace null,
#          severity "normal", locked false, history rows "s":null
#   null   not known (a block built from a live sample alone, or one written
#          before the field existed): draw as before
# A reader hides the session row on false only. Only the endpoint or cswap's
# reading decides false — never a live sample lacking five_hour, which is
# also what an idle account's sample looks like once its window closes.
#
# Merging, not replacing: a fetch failure for one provider must never blank
# another's numbers (the 2am bug), so each refresh merges its blocks over what
# is already on disk and a failed provider contributes only a state/checked_at
# patch.
enabled_providers_json() {
  local p out=''
  for p in $USAGE_PROVIDERS; do
    out+="${out:+,}\"${p}\""
  done
  printf '[%s]' "$out"
}

json_num_or_null() {
  if [[ "${1:-}" =~ ^[0-9]+$ ]]; then
    printf '%s' "$1"
  else
    printf '%s' 'null'
  fi
}

json_bool() {
  if [[ "${1:-0}" == "1" ]]; then
    printf '%s' 'true'
  else
    printf '%s' 'false'
  fi
}

# A minimal well-formed block for a provider that was attempted and did not
# answer. Merged OVER the existing one, so the last good numbers survive with
# an honest state and a fresh checked_at on top.
provider_status_patch() {
  local provider="${1:-}" state="${2:-error}" checked_at="${3:-0}"

  jq -nc \
    --arg provider "$provider" \
    --arg label "$(provider_label_for "$provider")" \
    --arg state "$state" \
    --argjson checked_at "$(json_num_or_null "$checked_at")" \
    --arg raw_file "$(basename "$(raw_file_for "$provider")")" \
    --arg history_file "$(basename "$(history_file_for "$provider")")" \
    '{provider: $provider, label: $label, state: $state, checked_at: $checked_at,
      raw_file: $raw_file, history_file: $history_file}' 2>/dev/null || true
}

# Merge provider blocks into usage.json and rewrite it atomically.
# $1: a JSON object of provider -> block (or patch).
write_usage_cache() {
  local blocks_json="${1:-}"
  [[ -n "${blocks_json:-}" ]] || blocks_json='{}'

  mkdir -p "$CACHE_DIR" 2>/dev/null || return 1
  command -v jq >/dev/null 2>&1 || return 1

  local prev='{}'
  if [[ -f "$CACHE_FILE" ]]; then
    prev="$(jq -c '.' "$CACHE_FILE" 2>/dev/null || true)"
    [[ -n "${prev:-}" ]] || prev='{}'
  fi

  local merged
  merged="$(jq -n \
    --argjson prev "$prev" \
    --argjson blocks "$blocks_json" \
    --argjson enabled "$(enabled_providers_json)" \
    --arg primary "$PROVIDER_PRIMARY" \
    --arg display "$DISPLAY_PROVIDER" \
    --arg primary_raw "$(basename "$(raw_file_for "$PROVIDER_PRIMARY")")" \
    --arg primary_history "$(basename "$(history_file_for "$PROVIDER_PRIMARY")")" '
      def strip_root: del(.providers, .schema, .primary_provider, .display_provider);
      # The third family used to be keyed on a model name. Carry a pre-rename
      # cache forward rather than dropping that window on the floor for the
      # first refresh after an upgrade.
      def unfable: with_entries(
        if (.key | startswith("fable_")) then .key |= sub("^fable_"; "scoped_") else . end);

      ($prev // {}) as $p
      # A cache written before the providers map existed IS the primary
      # provider, so seed it as that block. Without this, a first refresh in
      # which the primary fetch fails would merge its status patch onto
      # nothing and publish a block with no numbers — the upgrade itself
      # would look exactly like a wiped cache.
      | (if ($p | has("providers")) then $p.providers
         elif ($p | has("updated_at"))
         then {($primary): (($p | strip_root | unfable)
                            + {provider: $primary, label: "Claude",
                               raw_file: $primary_raw, history_file: $primary_history})}
         else {} end) as $seed
      # Merged key by key, so a status patch updates state/checked_at and
      # leaves the numbers beside it alone. Not `*`: that also merges INSIDE a
      # <family>_pace, and a field the new one no longer has (rates once the
      # event is over, a pool of two that became one account) stayed forever.
      # Only configured providers
      # survive the filter: a provider dropped from @codexbar_providers
      # should stop being drawn, not linger with month-old numbers.
      | (($seed + ($blocks | with_entries(.key as $k | .value |= (($seed[$k] // {}) + .))))
         | with_entries(select(.key as $k | $enabled | index($k)))
         | with_entries(.value |=
             ({updated_at: 0, checked_at: 0, state: "error", breakdown: []} * .))) as $providers
      | (if ($providers | has($primary))
         then $providers[$primary]
         else ($p | strip_root | unfable)
         end) as $root
      | (if ($root | type) == "object" and (($root | length) > 0)
         then $root
         else {updated_at: 0, state: "missing"}
         end)
        + {schema: 2, primary_provider: $primary, display_provider: $display,
           providers: $providers}
    ' 2>/dev/null || true)"
  [[ -n "${merged:-}" ]] || { log_error "cache: merge failed; leaving previous usage.json in place"; return 1; }

  umask 077
  local tmp
  tmp="$(mktemp "${CACHE_FILE}.tmp.XXXXXX")" || return 1
  if printf '%s\n' "$merged" >"$tmp" 2>/dev/null && mv -f "$tmp" "$CACHE_FILE" 2>/dev/null; then
    CLAUDE_BLOCK_ACCOUNT_LOADED=0   # the block may now be another account's
    return 0
  fi
  rm -f "$tmp" 2>/dev/null || true
  return 1
}

# A signed integer ("+5", "-3", "0") as a JSON number, else null.
json_int_or_null() {
  local v="${1:-}"
  v="${v#+}"
  if [[ "$v" =~ ^-?[0-9]+$ ]]; then
    printf '%s' "$v"
  else
    printf '%s' 'null'
  fi
}

# ── Pooled pace ─────────────────────────────────────────────────────────────
#
# WHY A POOL. claude-swap fails over between every Claude account it holds, so
# "is THIS account burning faster than its window allows" stopped being the
# question: running one account dry early just hands the work to the next.
# What matters is whether the quota of ALL the connected accounts lasts. So
# the pace of each weekly Claude window (weekly, scoped) — and the percent
# the bar draws — is computed over the pool. The 5-hour session is NOT: it
# is short enough that a stretch of work rarely spans two accounts' sessions,
# so it stays the active account's own (scope "account"). pool() below still
# knows a session's rules (idle roll); only the family map at its end skips it. The block's <family>_used stays
# the active account's own reading (the history, the live merge and the reset
# view key on it); the pooled level is <family>_pace.used and the text.
#
# CAPS: THE WEEKLY RESERVE. An account may keep the last part of its 7-day
# (all-models) window back: sequence.json's accounts["<n>"].weeklyReservePct,
# a number in [0, 50] (absent, null or anything else = no reserve; cswap
# reserve writes it). That account's cap is 100 − reserve, and the pool
# counts only up to the cap — cswap never fails over INTO an account inside
# its reserve, so those last points are not part of the budget. Two accounts
# at cap 90 and cap 100 are a 190-point week: "main at 90, second at 100 =
# done". The reserve is the weekly window's only: the scoped (model) weekly
# window and the session keep cap 100.
#
# THE MATH, generalising pace_delta exactly. For one window kind of length W,
# n members with used u_i, cap c_i and reset t_i, at `now` (the block's
# updated_at, as for pace_delta):
#
#   roll forward  a weekly or scoped window whose reset is already past has
#                 reset: u_i = 0, t_i += k*W until it is in the future (those
#                 run on a fixed weekly schedule). An idle session (0%, no
#                 reset) is a fresh one: u_i = 0, t_i = now + W — and so is a
#                 session whose reset has passed, since 5-hour windows are NOT
#                 on a fixed cycle: after one ends the account sits idle until
#                 it is next used, and the next window opens then.
#   capacity      C = Σ c_i, the whole pool's budget for one window
#   level         used = 100 · Σ min(u_i, c_i) / C, rounded half away from
#                 zero: the share of the capacity spent (a member past its
#                 cap — someone used the reserve by hand — counts as full)
#   base          Σ max(0, c_i − u_i), what the pool has left right now
#   horizons      one per distinct reset T, ascending:
#                   avail(T) = base + Σ_{j : t_j < T} c_j
#                 (a window that resets before T refills by its CAP, not 100)
#   delta         max over horizons with 0 < T − now ≤ W of
#                   100·(T − now)/W − 100·avail(T)/C
#                 (near a one-off usage event the first term is
#                 100·effort(now, T)/effort(T − W, T); see "One-off usage
#                 events")
#                 rounded half away from zero. Positive = over pace.
#
# With every cap 100, C = 100·n, the level is the members' mean and the
# delta's second term is avail(T)/n: exactly the pool before reserves. For
# n = 1 the single horizon gives 100·(t−now)/W − (100−u) = u − 100·elapsed/W,
# which is pace_delta. The one-account path still goes through pace_delta
# itself, guards and all, so nothing about it changes (no cap, no capacity).
#
# A worked example: account 1 at 90% with a 10% reserve (cap 90) resetting
# in ~4.04 days, account 2 at 32% (cap 100) in ~5.33 days, W = 7 days.
# C = 190; level 100·(90 + 32)/190 = 64.2 → 64. Horizon 1: avail 0 + 68 = 68,
# so 100·4.04/7 − 100·68/190 = 57.7 − 35.8 ≈ +22. Horizon 2: avail 68 + 90 =
# 158, 76.1 − 83.2 ≈ −7. Delta +22: the pool is ahead of pace, because
# account 1 is already at its cap with four days to its reset. (Without the
# reserve the same readings are level 61, delta +19.)
#
# MEMBERS are the slots in sequence.json's `sequence` that are not disabled.
# The ACTIVE one is matched to the logged-in account (email, case-insensitive,
# plus organization when both sides have one) and uses the numbers being
# rendered — fresher than cswap's copy, since live merges land between its
# polls. The others use cswap's lastGood (~/.claude-swap-backup/cache/
# usage.json), and are left out when that reading is more than 48 hours old,
# when it has no matching window (the scoped cap is matched by
# SCOPED_MODEL_NAME's prefix, as adopt_cswap_claude_locked matches it), or
# when a window with no reset is not at 0%. The pool needs the active member
# and at least one other; anything less is published as scope "account".
#
# PUBLISHED as <family>_pace on every block (the contract the notch and
# UsageBar read; they evaluate delta(now) live from the horizons, so the
# horizons are exact rather than rounded):
#
#   {scope: "pool"|"account", accounts: n, capacity: C (pool only),
#    window_minutes: W, used: <pool level>, resets_at: <epoch> (pool only),
#    horizons: [{at, avail}], delta: <int or null, at updated_at>,
#    members: [{slot, email, used, resets_at, active, as_of, cap (pool only)}]}
#
# A member's used is its own reading, not clamped to its cap (90% at cap 90
# reads 90, and 93% after a deliberate switch into the reserve reads 93).
# The scoped pool publishes capacity and caps too, all 100. Readers live-
# evaluating delta(now) take C = capacity when it is a number with
# 0 < C <= 100·accounts, else 100·accounts (a cache from before caps).
#
# THE POOL RESET. resets_at is min(t_i), the earliest member reset (each one
# already rolled forward, so it is past updated_at): the pool's next refill,
# and the first horizon's at. The block's <family>_resets_at stays the
# ACTIVE account's own reset (history keying, the live merge and alerts key
# on it), and in the pool case it is usually NOT the next refill: with slot 1
# at its cap resetting in 2 hours and the active slot 2 in 33, the level
# drops at slot 1's reset, so "resets in 33h" beside the pooled level was
# the wrong account's clock. So wherever the POOLED level is shown, the reset
# shown beside it is the pool's, read as: the first horizon at > now, else
# resets_at when > now, else the block's <family>_resets_at. Horizons first,
# so a reset that passes between two writes moves on to the next one, as
# delta(now) does. Scope "account" has no resets_at: its reset IS the block's.
# Per-account rows keep each member's own resets_at, and a run-out ETA made
# from the active account's own percent and rate keeps the active account's
# reset: a projection is compared with the reset of its own scope.
#
# The worked example above publishes, as weekly_pace:
#
#   {scope: "pool", accounts: 2, capacity: 190, window_minutes: 10080,
#    used: 64, resets_at: t1,
#    horizons: [{at: t1, avail: 68}, {at: t2, avail: 158}],
#    delta: 22, members: [{slot: "1", used: 90, cap: 90, active: false, …},
#                         {slot: "2", used: 32, cap: 100, active: true, …}]}
#
# (resets_at t1, ~4.04 days out: account 1 refills by 90 then, not account
# 2 at ~5.33 days.)
#
# and in the pool case <family>_text is the pool's level and delta,
# "64% (+22%)" (a pooled session reads "idle" when the active account is
# idle and the pooled level rounds to 0 — the apps' rule), <family>_pace_color
# is the pooled delta's color, and <family>_color runs the pooled level and
# pace through color_for_level_and_pace — red regardless when the ACTIVE
# account itself is at its cap or critical (pool_window_color): at 90 with a
# 10% reserve it is red, since cswap is about to leave it. @codexbar_pool_pace /
# CODEXBAR_USAGE_POOL_PACE = off puts everything back to one account (the
# pace objects are still published, as scope "account").
#
# ONE jq over both cswap files, read with --rawfile and parsed with fromjson?
# so a missing, torn or foreign-shaped file reads as empty instead of failing
# the render: cswap is optional, and this is on every render path. cswap
# itself is never run.
#
# Answers in globals (see render_provider_block on why not stdout):
# POOL_SLOT, the active member's slot ("" when not a member), and per family
# POOL_<FAMILY>_JSON (the pool object, "" when the pool does not apply),
# POOL_<FAMILY>_DELTA (signed, "+16"; "" when not computable),
# POOL_<FAMILY>_USED and POOL_<FAMILY>_CAP (the active member's cap, 100
# when unknown).
POOL_PACE_ENABLED=''
pool_pace_enabled() {
  if [[ -z "$POOL_PACE_ENABLED" ]]; then
    case "$(opt_or_env_or_default '@codexbar_pool_pace' 'CODEXBAR_USAGE_POOL_PACE' 'on')" in
      0|[Oo][Ff][Ff]|[Ff][Aa][Ll][Ss][Ee]|[Nn][Oo]|[Dd][Ii][Ss][Aa][Bb][Ll][Ee][Dd]) POOL_PACE_ENABLED=0 ;;
      *) POOL_PACE_ENABLED=1 ;;
    esac
  fi
  (( POOL_PACE_ENABLED == 1 ))
}

POOL_PACE_MAX_AGE_SECONDS=$(( 48 * 3600 ))

POOL_PACE_JQ='
  # Fractional seconds round to the nearest second (iso_utc_to_epoch).
  def epoch:
    if type == "number" then floor
    elif type == "string" then
      (if test("\\.[5-9]") then 1 else 0 end) as $up
      | (sub("\\.[0-9]+"; "") | sub("\\+00:00$"; "Z") | (fromdateiso8601? // null))
      | if . == null then null else . + $up end
    else null end;
  def lc: (. // "") | tostring | ascii_downcase;
  def obj: if type == "object" then . else {} end;
  # The same account: email equal ignoring case, organization equal when
  # both sides know it (one email can hold two subscriptions).
  def same_acct($a; $b):
    ($a.email | lc) as $x
    | $x != "" and $x == ($b.email | lc)
      and ((($a.organizationUuid // "") | tostring) as $p
           | (($b.organizationUuid // "") | tostring) as $q
           | $p == "" or $q == "" or $p == $q);
  def window($w):
    if ($w | type) == "object" and ($w.pct | type) == "number"
    then {used: ([[($w.pct | floor), 0] | max, 100] | min), resets_at: ($w.resets_at | epoch)}
    else null end;
  def pick($g; $kind):
    if $kind == "session" then window($g.five_hour)
    elif $kind == "weekly" then window($g.seven_day)
    else [ ($g.scoped // [])[]? | objects
           | select((.name | lc) | startswith($m | ascii_downcase))
           | window(.) | select(. != null) ] | first
    end;
  # The window open at $now, or null when the reading cannot be placed.
  # $fixed: the window runs on a fixed schedule (weekly, scoped) and a passed
  # reset is followed at once by the next window; otherwise (the 5-hour
  # session) a passed reset means idle, as if no window were open.
  def roll($W; $fixed):
    if .resets_at == null then
      (if .used == 0 then {used: 0, resets_at: ($now + $W)} else null end)
    elif .resets_at <= $now then
      (if $fixed
       then {used: 0, resets_at: (.resets_at + (((($now - .resets_at) / $W) | floor) + 1) * $W)}
       else {used: 0, resets_at: ($now + $W)} end)
    else . end;
  # Half away from zero, as pace_delta rounds. (0 - x, not -x: older jq has
  # no unary minus on an expression.)
  def round_away: if . < 0 then 0 - (((0 - .) + 0.5) | floor) else ((. + 0.5) | floor) end;
  def signed: if . == null then "" elif . >= 0 then "+\(.)" else "\(.)" end;
  # See "One-off usage events".
  def effort($a; $b):
    ($b - $a) + ([ $rates[] | ([.from, $a] | max) as $f | ([.until, $b] | min) as $u
                   | select($u > $f) | (.cost - 1) * ($u - $f) ] | add // 0);
  # A sequence.json account entry: its weekly cap, 100 minus its
  # weeklyReservePct. Only a whole number in [0, 50] counts as a reserve (cswap
  # accepts no other); absent, null, fractional, out of range or not a number
  # is no reserve (cap 100).
  def weekly_cap:
    (.weeklyReservePct // null) as $r
    | if ($r | type) == "number" and $r >= 0 and $r <= 50 and $r == ($r | floor)
      then 100 - $r else 100 end;

  ($seq | fromjson? // {} | obj) as $S
  | ($usage | fromjson? // {} | obj) as $U
  | ($S.accounts | obj) as $SA
  | ($U.accounts | obj) as $UA
  | {email: $email, organizationUuid: $org} as $me
  | [ ($S.sequence // [])[]? | tostring as $slot
      | ($SA[$slot] // null) | select(type == "object" and .disabled != true)
      | {slot: $slot, acct: .} ] as $members
  | ([ $members[] | select(same_acct(.acct; $me)) ] | first // null) as $active

  | def pool($kind):
      ($act[$kind] // {}) as $a
      | (if (($a.window // 0) | type) == "number" and $a.window > 0 then $a.window
         elif $kind == "session" then 300 else 10080 end) as $Wm
      | ($Wm * 60) as $W
      | ($kind != "session") as $fixed
      | if $active == null or ($a.used | type) != "number" then null else
          [ $members[]
            | . as $mem
            # The reserve is the 7-day all-models window only: every other
            # kind keeps a cap of 100.
            | (if $kind == "weekly" then ($mem.acct | weekly_cap) else 100 end) as $cap
            | if $mem.slot == $active.slot then
                ({used: $a.used, resets_at: $a.resets} | roll($W; $fixed)) as $r
                | select($r != null)
                | {slot: $mem.slot, email: ($mem.acct.email // null), used: $r.used,
                   resets_at: $r.resets_at, active: true, as_of: $now, cap: $cap}
              else
                ((($UA[$mem.slot] // null) | select(type == "object" and same_acct(.; $mem.acct)))
                  // ([ $UA[]? | objects | select(same_acct(.; $mem.acct)) ] | first)
                  // null) as $u
                | select($u != null and ($u.fetchedAt | type) == "number")
                | ($u.fetchedAt | floor) as $f
                | select($now - $f <= $max_age)
                | (pick(($u.lastGood | obj); $kind) // null)
                | select(. != null) | roll($W; $fixed) | select(. != null)
                | {slot: $mem.slot, email: ($mem.acct.email // $u.email // null), used,
                   resets_at, active: false, as_of: $f, cap: $cap}
              end ] as $ms
          | if ($ms | length) < 2 or ([ $ms[] | select(.active) ] | length) != 1 then null else
              ($ms | length) as $n
              | ([ $ms[].cap ] | add) as $C
              | ([ $ms[] | [.cap - .used, 0] | max ] | add) as $base
              | [ ([ $ms[].resets_at ] | unique)[] as $T
                  | {at: $T, avail: ($base + ([ $ms[] | select(.resets_at < $T) | .cap ] | add // 0))} ] as $hz
              # resets_at: the pool reset, the earliest member reset. Every
              # member reset was rolled forward above, so it is past $now.
              | {scope: "pool", accounts: $n, capacity: $C, window_minutes: $Wm,
                 used: (100 * ([ $ms[] | [.used, .cap] | min ] | add) / $C | round_away),
                 resets_at: ([ $ms[].resets_at ] | min),
                 horizons: $hz,
                 delta: ([ $hz[] | select(.at - $now > 0 and .at - $now <= $W)
                           | (100 * effort($now; .at) / effort(.at - $W; .at)) - (100 * .avail / $C) ]
                         | if length == 0 then null else (max | round_away) end),
                 members: $ms}
            end
        end;
    # Per family: the published object, the signed delta, the pooled level,
    # and the active member cap rounded up to a whole percent (used is a
    # whole percent, so used >= cap and used >= ceil(cap) agree), for
    # pool_window_color. The 5-hour session is never pooled (see "WHY A
    # POOL"): it stays the active account alone, so its slot is always empty.
    [ ($active.slot // "") ]
    + ([ "session", "weekly", "scoped" ]
       | map((if . == "session" then null else pool(.) end) as $p
             | if $p == null then ["", "", "", ""]
               else [($p | tojson), ($p.delta | signed), ($p.used | tostring),
                     ([ $p.members[] | select(.active) | .cap ] | first // 100
                      | (if . == floor then . else floor + 1 end) | tostring)] end)
       | add)
    | join("\u001f")
'

# $1 provider, $2 now (updated_at), then used / window minutes / resets_at
# for session, weekly and scoped, exactly as render_provider_block has them.
POOL_SLOT=''
POOL_SESSION_JSON='' POOL_SESSION_DELTA='' POOL_SESSION_USED='' POOL_SESSION_CAP=''
POOL_WEEKLY_JSON=''  POOL_WEEKLY_DELTA=''  POOL_WEEKLY_USED=''  POOL_WEEKLY_CAP=''
POOL_SCOPED_JSON=''  POOL_SCOPED_DELTA=''  POOL_SCOPED_USED=''  POOL_SCOPED_CAP=''
pool_pace_read() {
  local provider="$1" now="$2"
  POOL_SLOT=''
  POOL_SESSION_JSON='' POOL_SESSION_DELTA='' POOL_SESSION_USED='' POOL_SESSION_CAP=''
  POOL_WEEKLY_JSON=''  POOL_WEEKLY_DELTA=''  POOL_WEEKLY_USED=''  POOL_WEEKLY_CAP=''
  POOL_SCOPED_JSON=''  POOL_SCOPED_DELTA=''  POOL_SCOPED_USED=''  POOL_SCOPED_CAP=''

  [[ "$provider" == 'claude' ]] || return 0
  [[ "$now" =~ ^[0-9]+$ ]] || return 0
  # The files first: two builtin tests. pool_pace_enabled forks for
  # `tmux show-option`, which a machine without cswap should never pay.
  [[ -f "$CSWAP_SEQUENCE_FILE" && -f "$CSWAP_USAGE_CACHE_FILE" ]] || return 0
  pool_pace_enabled || return 0
  command -v jq >/dev/null 2>&1 || return 0
  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_EMAIL" ]] || return 0

  local act
  act="$(printf '{"session":{"used":%s,"window":%s,"resets":%s},"weekly":{"used":%s,"window":%s,"resets":%s},"scoped":{"used":%s,"window":%s,"resets":%s}}' \
    "$(json_num_or_null "$3")" "$(json_num_or_null "$4")" "$(json_num_or_null "$5")" \
    "$(json_num_or_null "$6")" "$(json_num_or_null "$7")" "$(json_num_or_null "$8")" \
    "$(json_num_or_null "$9")" "$(json_num_or_null "${10:-}")" "$(json_num_or_null "${11:-}")")"

  local line
  line="$(jq -nr \
    --rawfile seq "$CSWAP_SEQUENCE_FILE" --rawfile usage "$CSWAP_USAGE_CACHE_FILE" \
    --arg email "$CLAUDE_ACCOUNT_EMAIL" --arg org "$CLAUDE_ACCOUNT_ORG" \
    --arg m "$SCOPED_MODEL_NAME" --argjson now "$now" \
    --argjson max_age "$POOL_PACE_MAX_AGE_SECONDS" --argjson rates "$USAGE_RATES_JSON" --argjson act "$act" \
    "$POOL_PACE_JQ" 2>/dev/null || true)"
  [[ -n "${line:-}" ]] || return 0

  # One field per line position. The separator is a non-whitespace IFS
  # character, so an EMPTY field (a family the pool does not apply to) still
  # takes its own position instead of collapsing into the next.
  IFS=$'\x1f' read -r POOL_SLOT \
    POOL_SESSION_JSON POOL_SESSION_DELTA POOL_SESSION_USED POOL_SESSION_CAP \
    POOL_WEEKLY_JSON POOL_WEEKLY_DELTA POOL_WEEKLY_USED POOL_WEEKLY_CAP \
    POOL_SCOPED_JSON POOL_SCOPED_DELTA POOL_SCOPED_USED POOL_SCOPED_CAP <<<"$line" || true

  # Anything that is not an object from the program above is not trusted
  # into the block's --argjson (a bad one would fail the whole render). A
  # cap that is not a whole number falls back to 100, the no-reserve rule.
  [[ "$POOL_SESSION_JSON" == '{'* && "$POOL_SESSION_USED" =~ ^[0-9]+$ ]] || { POOL_SESSION_JSON=''; POOL_SESSION_DELTA=''; POOL_SESSION_USED=''; POOL_SESSION_CAP=''; }
  [[ "$POOL_WEEKLY_JSON" == '{'* && "$POOL_WEEKLY_USED" =~ ^[0-9]+$ ]]   || { POOL_WEEKLY_JSON='';  POOL_WEEKLY_DELTA='';  POOL_WEEKLY_USED='';  POOL_WEEKLY_CAP=''; }
  [[ "$POOL_SCOPED_JSON" == '{'* && "$POOL_SCOPED_USED" =~ ^[0-9]+$ ]]   || { POOL_SCOPED_JSON='';  POOL_SCOPED_DELTA='';  POOL_SCOPED_USED='';  POOL_SCOPED_CAP=''; }
  [[ -z "$POOL_SESSION_JSON" || "$POOL_SESSION_CAP" =~ ^[0-9]+$ ]] || POOL_SESSION_CAP=100
  [[ -z "$POOL_WEEKLY_JSON" || "$POOL_WEEKLY_CAP" =~ ^[0-9]+$ ]]   || POOL_WEEKLY_CAP=100
  [[ -z "$POOL_SCOPED_JSON" || "$POOL_SCOPED_CAP" =~ ^[0-9]+$ ]]   || POOL_SCOPED_CAP=100
  return 0
}

# A pooled window's <family>_color: the pool's level and pace through
# color_for_level_and_pace, EXCEPT that the active account at its cap (or past
# the critical level) is red whatever the pool says. The pool may have plenty
# left, but the login in use is blocked — or about to be — until cswap moves
# to another account, and that is what the next request runs into. The cap
# ($4, a whole percent; 100 when absent) is the active member's: 100 minus
# its weekly reserve, so an account that keeps 10% back is at its limit at 90.
pool_window_color() {
  local active_used="$1" pool_used="$2" pace_color="$3" active_cap="${4:-100}"
  [[ "$active_cap" =~ ^[0-9]+$ ]] || active_cap=100
  if [[ "$active_used" =~ ^[0-9]+$ ]] && (( active_used >= active_cap || active_used >= LEVEL_CRITICAL_PERCENT )); then
    printf '%s' 'red'
    return 0
  fi
  color_for_level_and_pace "$pool_used" "$pace_color"
}

# The pool's pace color: its delta's band, or its level's when the delta is
# not computable — the same fallback pace_color_for_window makes.
pool_pace_color() {
  local used="$1" delta="$2" color
  if [[ -n "$delta" ]] && color="$(color_for_pace_delta "$delta")"; then
    printf '%s' "$color"
    return 0
  fi
  color_for_used_percent "$used"
}

# Turn one fetch's FETCH_* outputs into a provider block.
#
# It ANSWERS IN GLOBALS, not on stdout, and that is deliberate: a caller that
# wrote `block="$(render_provider_block …)"` would run it in a subshell, and
# the RENDER_* values below — which the history sample and the log line are
# built from — would die with it. That bug is invisible in the cache (the
# block is correct) and shows up only as a history file that never grows and
# a projection that never appears.
RENDER_BLOCK=''
RENDER_SESSION_LIMIT='null'
RENDER_SESSION_USED=''
RENDER_WEEKLY_USED=''
RENDER_SCOPED_USED=''
RENDER_SESSION_RESETS=''
RENDER_WEEKLY_RESETS=''
RENDER_SCOPED_RESETS=''

render_provider_block() {
  local provider="$1" updated_at="$2"

  RENDER_BLOCK=''
  load_usage_rates "$provider" "$updated_at"
  # No session limit means no session numbers, whatever else filled them.
  if [[ "${FETCH_SESSION_LIMIT:-}" == 0 ]]; then
    FETCH_SESSION_USED=''
    FETCH_SESSION_WINDOW_MINUTES=''
    FETCH_SESSION_RESETS_AT=''
    FETCH_SESSION_SEVERITY='normal'
    FETCH_SESSION_LOCKED=0
  fi
  local session_used='' weekly_used='' scoped_used=''
  if [[ -n "${FETCH_SESSION_USED:-}" ]]; then
    session_used="$(clamp_0_100_int "$FETCH_SESSION_USED")" || return 1
  fi
  if [[ -n "${FETCH_WEEKLY_USED:-}" ]]; then
    weekly_used="$(clamp_0_100_int "$FETCH_WEEKLY_USED")" || return 1
  fi

  # A missing scoped window is normal (other providers, other plans); it
  # blanks that one module instead of failing the refresh.
  if [[ -n "${FETCH_SCOPED_USED:-}" ]]; then
    scoped_used="$(clamp_0_100_int "$FETCH_SCOPED_USED" || true)"
  fi
  [[ -n "$session_used$weekly_used$scoped_used" ]] || return 1

  local session_window="$FETCH_SESSION_WINDOW_MINUTES" weekly_window="$FETCH_WEEKLY_WINDOW_MINUTES"
  local scoped_window="$FETCH_SCOPED_WINDOW_MINUTES"
  local session_resets="$FETCH_SESSION_RESETS_AT" weekly_resets="$FETCH_WEEKLY_RESETS_AT"
  local scoped_resets="$FETCH_SCOPED_RESETS_AT"

  # The one-account deltas (pace_delta, guards and all): the text suffix and
  # the scope-"account" pace objects both come from these.
  local session_delta='' weekly_delta='' scoped_delta=''
  local session_text='n/a' weekly_text='n/a'
  local session_color='brightblack' weekly_color='brightblack'
  local session_pace_color='brightblack' weekly_pace_color='brightblack'
  if [[ -n "$session_used" ]]; then
    session_delta="$(pace_delta "$session_used" "$session_window" "$session_resets" "$updated_at")"
    session_text="${session_used}%${session_delta:+ (${session_delta}%)}"
    session_color="$(color_for_window "$session_used" "$session_window" "$session_resets" "$updated_at")"
    session_pace_color="$(pace_color_for_window "$session_used" "$session_window" "$session_resets" "$updated_at")"
  fi
  if [[ -n "$weekly_used" ]]; then
    weekly_delta="$(pace_delta "$weekly_used" "$weekly_window" "$weekly_resets" "$updated_at")"
    weekly_text="${weekly_used}%${weekly_delta:+ (${weekly_delta}%)}"
    weekly_color="$(color_for_window "$weekly_used" "$weekly_window" "$weekly_resets" "$updated_at")"
    weekly_pace_color="$(pace_color_for_window "$weekly_used" "$weekly_window" "$weekly_resets" "$updated_at")"
  fi

  local scoped_text='' scoped_color='' scoped_pace_color=''
  if [[ -n "${scoped_used:-}" ]]; then
    scoped_delta="$(pace_delta "$scoped_used" "$scoped_window" "$scoped_resets" "$updated_at")"
    scoped_text="${scoped_used}%${scoped_delta:+ (${scoped_delta}%)}"
    scoped_color="$(color_for_window "$scoped_used" "$scoped_window" "$scoped_resets" "$updated_at")"
    scoped_pace_color="$(pace_color_for_window "$scoped_used" "$scoped_window" "$scoped_resets" "$updated_at")"
  else
    scoped_text='n/a'
    scoped_color='brightblack'
    scoped_pace_color='brightblack'
  fi

  # Pooled pace (see "Pooled pace"): where the pool applies, the text is the
  # POOL's — its level (the share of its capacity used) and its delta — and so are
  # both colors. <family>_used stays the active account's own reading: the
  # history, the live merge and the reset view all key on it. Everything
  # else stays the one-account answer above.
  pool_pace_read "$provider" "$updated_at" \
    "$session_used" "$session_window" "$session_resets" \
    "$weekly_used" "$weekly_window" "$weekly_resets" \
    "$scoped_used" "$scoped_window" "$scoped_resets"
  if [[ -n "$POOL_SESSION_JSON" ]]; then
    session_text="${POOL_SESSION_USED}%${POOL_SESSION_DELTA:+ (${POOL_SESSION_DELTA}%)}"
    session_pace_color="$(pool_pace_color "$POOL_SESSION_USED" "$POOL_SESSION_DELTA")"
    session_color="$(pool_window_color "$session_used" "$POOL_SESSION_USED" "$session_pace_color" "$POOL_SESSION_CAP")"
  fi
  if [[ -n "$POOL_WEEKLY_JSON" ]]; then
    weekly_text="${POOL_WEEKLY_USED}%${POOL_WEEKLY_DELTA:+ (${POOL_WEEKLY_DELTA}%)}"
    weekly_pace_color="$(pool_pace_color "$POOL_WEEKLY_USED" "$POOL_WEEKLY_DELTA")"
    weekly_color="$(pool_window_color "$weekly_used" "$POOL_WEEKLY_USED" "$weekly_pace_color" "$POOL_WEEKLY_CAP")"
  fi
  if [[ -n "$POOL_SCOPED_JSON" ]]; then
    scoped_text="${POOL_SCOPED_USED}%${POOL_SCOPED_DELTA:+ (${POOL_SCOPED_DELTA}%)}"
    scoped_pace_color="$(pool_pace_color "$POOL_SCOPED_USED" "$POOL_SCOPED_DELTA")"
    scoped_color="$(pool_window_color "$scoped_used" "$POOL_SCOPED_USED" "$scoped_pace_color" "$POOL_SCOPED_CAP")"
  fi

  # Between 5-hour windows the endpoint reports utilization 0 with a null
  # resets_at — there is no window, so pacing is undefined and the reset time is
  # unknown. Say "idle" in gray instead of a bare green "0%", which is
  # indistinguishable from a live-but-unpaced reading or a stalled fetch.
  # With a pooled session the number is the pool's, so "idle" takes both: the
  # ACTIVE account idle (no window, or one whose reset has passed — the pool
  # counts that as idle too) AND the pooled level at 0. This is the apps'
  # own rule (activeIdle && pool.used <= 0), kept identical so the bar and
  # the apps never disagree. An idle account next to a busy one is a low
  # pooled number ("10% (-30%)"); next to one at 0% it is "idle".
  local session_idle=0
  if [[ -n "$POOL_SESSION_JSON" ]]; then
    local active_idle=0
    if [[ -z "${session_resets:-}" ]]; then
      (( session_used == 0 )) && active_idle=1
    elif [[ "$session_resets" =~ ^[0-9]+$ && "$updated_at" =~ ^[0-9]+$ ]] && (( session_resets <= updated_at )); then
      active_idle=1
    fi
    (( active_idle == 1 && POOL_SESSION_USED <= 0 )) && session_idle=1
  elif [[ -n "$session_used" && -z "${session_resets:-}" ]] && (( session_used == 0 )); then
    session_idle=1
  fi
  if (( session_idle == 1 )); then
    session_text='idle'
    session_color='brightblack'
    session_pace_color='brightblack'
  fi

  # session_limit (see "WEEKLY-ONLY ACCOUNTS"): what the endpoint or cswap
  # said; failing that, a session reading in hand is proof enough of a
  # window, and nothing at all is "not known" (null), never false.
  local session_limit='null'
  case "${FETCH_SESSION_LIMIT:-}" in
    0) session_limit='false' ;;
    1) session_limit='true' ;;
    *) [[ -n "$session_used" ]] && session_limit='true' ;;
  esac
  RENDER_SESSION_LIMIT="$session_limit"

  RENDER_SESSION_USED="$session_used"
  RENDER_WEEKLY_USED="$weekly_used"
  RENDER_SCOPED_USED="$scoped_used"
  RENDER_SESSION_RESETS="$session_resets"
  RENDER_WEEKLY_RESETS="$weekly_resets"
  RENDER_SCOPED_RESETS="$scoped_resets"

  local breakdown="$FETCH_BREAKDOWN_JSON"
  printf '%s' "$breakdown" | jq -e 'type == "array"' >/dev/null 2>&1 || breakdown='[]'

  # Whose numbers: see "Which Claude account". Null for Codex, and for Claude
  # when no account could be read.
  local account='' account_email=''
  if [[ "$provider" == 'claude' ]]; then
    load_claude_account
    account="$CLAUDE_ACCOUNT_KEY"
    account_email="$CLAUDE_ACCOUNT_EMAIL"
  fi

  RENDER_BLOCK="$(jq -nc \
    --arg provider "$provider" \
    --arg label "$(provider_label_for "$provider")" \
    --argjson updated_at "$(json_num_or_null "$updated_at")" \
    --argjson session_used "$(json_num_or_null "$session_used")" \
    --argjson weekly_used "$(json_num_or_null "$weekly_used")" \
    --argjson scoped_used "$(json_num_or_null "$scoped_used")" \
    --argjson session_window "$(json_num_or_null "$session_window")" \
    --argjson weekly_window "$(json_num_or_null "$weekly_window")" \
    --argjson scoped_window "$(json_num_or_null "$scoped_window")" \
    --argjson session_resets "$(json_num_or_null "$session_resets")" \
    --argjson weekly_resets "$(json_num_or_null "$weekly_resets")" \
    --argjson scoped_resets "$(json_num_or_null "$scoped_resets")" \
    --arg session_text "$session_text" \
    --arg weekly_text "$weekly_text" \
    --arg scoped_text "$scoped_text" \
    --arg session_color "$session_color" \
    --arg weekly_color "$weekly_color" \
    --arg scoped_color "$scoped_color" \
    --arg session_pace_color "$session_pace_color" \
    --arg weekly_pace_color "$weekly_pace_color" \
    --arg scoped_pace_color "$scoped_pace_color" \
    --arg session_label "$FETCH_SESSION_LABEL" \
    --arg weekly_label "$FETCH_WEEKLY_LABEL" \
    --arg scoped_label "$FETCH_SCOPED_LABEL" \
    --arg session_severity "$FETCH_SESSION_SEVERITY" \
    --arg weekly_severity "$FETCH_WEEKLY_SEVERITY" \
    --arg scoped_severity "$FETCH_SCOPED_SEVERITY" \
    --argjson session_locked "$(json_bool "$FETCH_SESSION_LOCKED")" \
    --argjson weekly_locked "$(json_bool "$FETCH_WEEKLY_LOCKED")" \
    --argjson scoped_locked "$(json_bool "$FETCH_SCOPED_LOCKED")" \
    --argjson breakdown "$breakdown" \
    --argjson credits_remaining "$FETCH_CREDITS_REMAINING" \
    --arg raw_file "$(basename "$(raw_file_for "$provider")")" \
    --arg history_file "$(basename "$(history_file_for "$provider")")" \
    --argjson fetched_at "$(json_num_or_null "${RENDER_FETCHED_AT:-$updated_at}")" \
    --argjson endpoint_at "$(json_num_or_null "${RENDER_ENDPOINT_AT:-${RENDER_FETCHED_AT:-$updated_at}}")" \
    --arg account "$account" \
    --arg account_email "$account_email" \
    --arg pool_slot "$POOL_SLOT" \
    --argjson session_pool "${POOL_SESSION_JSON:-null}" \
    --argjson weekly_pool "${POOL_WEEKLY_JSON:-null}" \
    --argjson scoped_pool "${POOL_SCOPED_JSON:-null}" \
    --argjson session_delta "$(json_int_or_null "$session_delta")" \
    --argjson weekly_delta "$(json_int_or_null "$weekly_delta")" \
    --argjson scoped_delta "$(json_int_or_null "$scoped_delta")" \
    --argjson session_limit "$session_limit" \
    --argjson rates "$USAGE_RATES_JSON" \
    '
     # <family>_pace: the pool object when the pool applies, else this
     # account alone (one horizon, the pace_delta delta). See "Pooled pace".
     # rates: the one-off usage events its readers must weigh, when any.
     def pace($pool; $used; $win; $resets; $delta):
       (if $pool != null then $pool
       elif $used == null then null
       else {scope: "account", accounts: 1, window_minutes: $win, used: $used,
             horizons: (if $resets == null then [] else [{at: $resets, avail: (100 - $used)}] end),
             delta: $delta,
             members: [{slot: (if $pool_slot == "" then null else $pool_slot end),
                        email: (if $account_email == "" then null else $account_email end),
                        used: $used, resets_at: $resets, active: true, as_of: $updated_at}]}
       end)
       | if type == "object" and ($rates | length) > 0 then . + {rates: $rates} else . end;
     {
       provider: $provider, label: $label, state: "ok",
       account: (if $account == "" then null else $account end),
       account_email: (if $account_email == "" then null else $account_email end),
       updated_at: $updated_at, checked_at: $updated_at,
       # updated_at: as of when the numbers are current (any source).
       # fetched_at: the last endpoint fetch, which the poll gates on.
       fetched_at: $fetched_at,
       # endpoint_at: the newest endpoint reading the numbers rest on, our
       # fetch or one adopted from claude-swap; live merges never move it.
       endpoint_at: $endpoint_at,

       session_used: $session_used, session_window_minutes: $session_window,
       session_resets_at: $session_resets, session_text: $session_text,
       session_color: $session_color, session_pace_color: $session_pace_color,
       session_label: $session_label,
       session_severity: $session_severity, session_locked: $session_locked,
       session_limit: $session_limit,

       weekly_used: $weekly_used, weekly_window_minutes: $weekly_window,
       weekly_resets_at: $weekly_resets, weekly_text: $weekly_text,
       weekly_color: $weekly_color, weekly_pace_color: $weekly_pace_color,
       weekly_label: $weekly_label,
       weekly_severity: $weekly_severity, weekly_locked: $weekly_locked,

       scoped_used: $scoped_used, scoped_window_minutes: $scoped_window,
       scoped_resets_at: $scoped_resets, scoped_text: $scoped_text,
       scoped_color: $scoped_color, scoped_pace_color: $scoped_pace_color,
       scoped_label: $scoped_label,
       scoped_severity: $scoped_severity, scoped_locked: $scoped_locked,

       session_pace: pace($session_pool; $session_used; $session_window; $session_resets; $session_delta),
       weekly_pace: pace($weekly_pool; $weekly_used; $weekly_window; $weekly_resets; $weekly_delta),
       scoped_pace: pace($scoped_pool; $scoped_used; $scoped_window; $scoped_resets; $scoped_delta),

       breakdown: $breakdown,
       credits_remaining: $credits_remaining,
       raw_file: $raw_file, history_file: $history_file,

       # Retained spellings from the first version of this file. Cheap to
       # keep, and something out there may still read them.
       session_windowMinutes: $session_window, session_resetsAt: $session_resets,
       weekly_windowMinutes: $weekly_window, weekly_resetsAt: $weekly_resets
     }' 2>/dev/null || true)"

  [[ -n "${RENDER_BLOCK:-}" ]] || return 1
  return 0
}

# ── Claude Code's live numbers ──────────────────────────────────────────────
#
# BEST OF BOTH. The endpoint is the only source of the scoped cap, the
# severities, the locked flags and the breakdown, and the only one that sees
# usage Claude Code cannot (claude.ai, the phone) — but it is a poll, and its
# budget is shared with every session. Claude Code's status line carries the
# session and weekly utilization off every API response, free and live after
# every turn. So the endpoint keeps its poll, the live sample fills the time
# between polls, and for each window the two are reconciled by one rule:
#
#   same window (resets_at within 10 min)  the HIGHER reading, EXCEPT that an
#                                          endpoint reading more than 10 min
#                                          newer than the live one's first
#                                          sighting wins even when lower
#   different windows                      the LATER window
#   a live reading whose window has passed ignored; an endpoint reading is
#                                          never dropped, it is what we have
#
# WHY HIGHER, AND WHY NOT ALWAYS. Idle sessions keep repainting the last
# rate_limits they saw, so the live feed on its own cannot tell a genuine drop
# from an idle session's stale, lower number: between the two, the higher one
# is the safe bet. But usage does NOT only rise inside a window — on
# 2026-10-09 the weekly utilization fell from 22% to 10% four days before its
# window ended — and "higher wins" then kept a 22% first seen 17 hours earlier
# over the endpoint's 10% until the window's end, a week at worst. The
# endpoint is the authority. So a live reading loses to an endpoint reading
# taken more than 10 minutes after the live value was FIRST seen (its `t`,
# which repaints do not move), and is then retired from the sample
# (retire_overridden_live_readings) so the sessions' current numbers can
# refill it.
#
# That exception must never let a STALE block value beat a NEW live reading.
# The endpoint side's time is $2 — our fetch's time (refresh_one_provider),
# cswap's floor(fetchedAt) (adopt_cswap_claude_locked), or the block's
# endpoint_at (merge_live_claude_locked: the newest of those two already in
# the block) — and none of those is ever later than now. A new live reading
# has t = the moment live.sh first saw it, and live.sh wakes --merge-live
# right then (the tick backstops a busy lock within seconds), so it is folded
# in while $2 <= now < t + 600 and higher wins. The only live reading the
# exception can beat is one first seen 10+ minutes before the endpoint reading
# in hand, which is exactly the stale case. (Not updated_at for the merge
# path: live five_hour readings and `seen` confirmations move it, so it would
# date the block's weekly figure later than any endpoint actually said it.)
# The override only acts when the endpoint side is LOWER, so a block figure
# that itself came from an earlier live reading (and so carries a borrowed
# endpoint time) never overrides: the sample holds that same reading or a
# newer, higher one.
#
# Applied to FETCH_SESSION_* / FETCH_WEEKLY_* in place. $1 is the sample JSON,
# $2 the time the endpoint-side FETCH_* values were read, $3 (default $2) the
# time the block is already current as of. LIVE_AS_OF becomes the newest
# first-seen time among the readings kept, never older than $3.
# LIVE_OVERRIDDEN is "" or a JSON object, keyed five_hour / seven_day, of the
# live readings the endpoint just overrode ({used, resets_at, t} exactly as in
# the sample, plus `by`, the endpoint's used); the caller retires them once
# the block is committed.
LIVE_AS_OF=0
LIVE_OVERRIDDEN=''
# The fetched_at render_provider_block stamps; empty means "this render IS a
# fetch" (fetched_at = updated_at).
RENDER_FETCHED_AT=''
# The endpoint_at it stamps: when the newest ENDPOINT reading behind the
# numbers was taken — our fetch's time, or claude-swap's fetchedAt for an
# adopted one — carried over unchanged by live merges. Empty means the same as
# fetched_at. It is the endpoint side's time in the override rule above, and
# the gate on adopting a cswap reading (adopt_cswap_claude_locked); updated_at
# would be wrong for both, since live readings and `seen` move it.
RENDER_ENDPOINT_AT=''
apply_claude_live_sample() {
  local sample="${1:-}" base_t="${2:-0}" floor_t="${3:-${2:-0}}" out
  [[ "$base_t" =~ ^[0-9]+$ ]] || base_t=0
  [[ "$floor_t" =~ ^[0-9]+$ ]] || floor_t="$base_t"
  LIVE_AS_OF="$floor_t"
  LIVE_OVERRIDDEN=''
  [[ -n "${sample:-}" ]] || return 0

  out="$(printf '%s' "$sample" | jq -r \
    --argjson now "$(now_epoch)" --argjson base_t "$base_t" --argjson floor_t "$floor_t" \
    --arg su "${FETCH_SESSION_USED:-}" --arg sr "${FETCH_SESSION_RESETS_AT:-}" \
    --arg wu "${FETCH_WEEKLY_USED:-}" --arg wr "${FETCH_WEEKLY_RESETS_AT:-}" \
    --arg slim "${FETCH_SESSION_LIMIT:-}" '
      def num($s): ($s | tonumber? // null);
      def api($u; $r):
        if num($u) == null then null
        else {used: num($u), resets_at: num($r), t: $base_t} end;
      def open($x):
        if ($x | type) == "object" and ($x.used | type) == "number"
           and ($x.resets_at // 0) > $now
        then $x else null end;
      # {v: the reading kept, over: the live reading the endpoint overrode}.
      def pick($a; $l):
        if $l == null then {v: $a}
        elif $a == null or $a.resets_at == null then {v: $l}
        elif (($a.resets_at - $l.resets_at) | fabs) <= 600 then
          (if $l.used <= $a.used then {v: $a}
           elif ($l.t | type) == "number" and $a.t > $l.t + 600 then
             {v: $a, over: ($l | {used, resets_at, t} + {by: $a.used})}
           else {v: $l} end)
        elif $l.resets_at > $a.resets_at then {v: $l}
        else {v: $a} end;
      # A block with NO session limit (the endpoint or cswap said so) takes
      # the weekly window alone: a live five_hour is not folded into it, and
      # its absence is no reason to drop the weekly reading.
      ($slim == "0") as $nolimit
      | (if $nolimit then {v: null} else pick(api($su; $sr); open(.five_hour)) end) as $ps
      | pick(api($wu; $wr); open(.seven_day)) as $pw
      | $ps.v as $s | $pw.v as $w
      | if ($s == null and ($nolimit | not)) or $w == null then empty else
          ({} + (if $ps.over then {five_hour: $ps.over} else {} end)
              + (if $pw.over then {seven_day: $pw.over} else {} end)) as $ov
          | [ ($s.used // ""), ($s.resets_at // ""), $w.used, ($w.resets_at // ""),
              ([$s.t, $w.t, $floor_t] | max),
              (if $ov == {} then "-" else ($ov | tojson) end) ]
          | map(tostring) | join("\u001f")
        end
    ' 2>/dev/null || true)"
  [[ -n "${out:-}" ]] || return 0

  # \x1f, not a space: session resets_at is EMPTY between 5-hour windows (the
  # endpoint answers five_hour 0% with resets_at null), and whitespace IFS
  # collapses an empty field — every later field then slid one place left:
  # weekly_used read the weekly resets epoch (clamped to 100%), weekly
  # resets_at read as_of, and the override list was lost. The same separator
  # as load_fetch_from_block and adopt_cswap_claude_locked.
  local su sr wu wr as_of ov
  IFS=$'\x1f' read -r su sr wu wr as_of ov <<<"$out" || true
  FETCH_SESSION_USED="$su"
  FETCH_SESSION_RESETS_AT="$sr"
  FETCH_WEEKLY_USED="$wu"
  FETCH_WEEKLY_RESETS_AT="$wr"
  [[ "$as_of" =~ ^[0-9]+$ ]] && LIVE_AS_OF="$as_of"
  [[ "${ov:-}" == '{'* ]] && LIVE_OVERRIDDEN="$ov"
  return 0
}

# Retire the live readings the endpoint overrode (LIVE_OVERRIDDEN, passed as
# $1) from claude-live.json. Caller holds the lock and has committed the
# block. Left in place, a retired reading would keep outranking every LOWER
# reading the sessions now report (live.sh's own merge is higher-wins too), so
# `seen` would never be stamped again and the sample could not move until the
# window ends. Dropping it lets the current numbers refill the window.
#
# The drop is recorded as `retired` ({w, u, r, a}: window key, used,
# resets_at, and the sample's account), and live.sh refuses that exact number
# for that window, for that account, until the window closes — kept across
# account switches, so A->B->A does not let A's idle sessions write it back.
# An idle session still holding the old rate_limits repaints it word for
# word, and without the record the very next repaint would put it straight
# back with a fresh t, where higher-wins would show it again until the next
# endpoint reading (10+ minutes) retired it again: a flap, forever. (live.sh
# also no longer lets a session that has not just called the API fill or
# raise a window; the record covers callers that cannot say.) A genuine
# reading that happens to equal the retired number is lost for as long as it
# holds — the endpoint still supplies it — and the next one past it is
# accepted.
#
# Read-modify-write, removing ONLY a window that still holds exactly the
# {used, resets_at, t} overridden. live.sh writes without the lock
# (mktemp+mv), so the file is re-read right before the mv and the write is
# abandoned if it moved; a write landing inside that last gap can still
# resurrect the old reading once (it keeps its old t), and the next override
# retires it again.
#
# LIVE_MERGED_MARKER: when it held the version just replaced (it was merged),
# it is moved to the new one, which differs only by readings the block
# already outranks; otherwise a newer sample is still waiting, and the tick's
# backstop must still see it.
retire_overridden_live_readings() {
  local overridden="${1:-}" before out new now line w used t by age
  [[ "$overridden" == '{'* && -f "$LIVE_SAMPLE_FILE" ]] || return 0
  before="$(cat "$LIVE_SAMPLE_FILE" 2>/dev/null || true)"
  [[ -n "${before:-}" ]] || return 0
  now="$(now_epoch)"

  # Line 1: the new sample; then w, used, t, by (\x1f-joined) per window
  # dropped. Nothing when no window still matches.
  out="$(printf '%s' "$before" | jq -r --argjson ov "$overridden" --argjson now "$now" '
      . as $s
      | [ $ov | to_entries[]
          | select(.key == "five_hour" or .key == "seven_day")
          | select(($s[.key] | type) == "object"
                   and $s[.key].used == .value.used
                   and $s[.key].resets_at == .value.resets_at
                   and $s[.key].t == .value.t) ] as $hit
      | if ($hit | length) == 0 then empty else
          (reduce $hit[] as $h ($s; del(.[$h.key]))
           | .retired = ([ (($s.retired // []) | if type == "array" then .[] else empty end)
                           | objects | select((.r | type) == "number" and .r > $now) ]
                         + [ $hit[] | {w: .key, u: .value.used, r: .value.resets_at,
                                       a: (($s.account // "") | tostring)} ]
                         | unique)
           | tojson),
          ($hit[] | [.key, .value.used, .value.t, .value.by]
                  | map(tostring) | join("\u001f"))
        end
    ' 2>/dev/null || true)"
  [[ -n "${out:-}" ]] || return 0
  new="${out%%$'\n'*}"
  [[ "$new" == '{'* ]] || return 0

  local tmp
  tmp="$(mktemp "${LIVE_SAMPLE_FILE}.tmp.XXXXXX" 2>/dev/null)" || return 0
  if ! printf '%s\n' "$new" >"$tmp" 2>/dev/null \
     || [[ "$(cat "$LIVE_SAMPLE_FILE" 2>/dev/null || true)" != "$before" ]] \
     || ! mv -f "$tmp" "$LIVE_SAMPLE_FILE" 2>/dev/null; then
    rm -f "$tmp" 2>/dev/null || true
    log_debug "live[claude]: sample moved under the retire; left for the next override"
    return 0
  fi
  if [[ -f "$LIVE_MERGED_MARKER" && "$(cat "$LIVE_MERGED_MARKER" 2>/dev/null || true)" == "$before" ]]; then
    printf '%s\n' "$new" >"$LIVE_MERGED_MARKER" 2>/dev/null || true
  fi

  while IFS=$'\x1f' read -r w used t by; do
    [[ -n "${w:-}" && "$t" =~ ^[0-9]+$ ]] || continue
    case "$w" in five_hour) w='session' ;; seven_day) w='weekly' ;; esac
    age=$(( now - t ))
    if (( age >= 3600 )); then age="$(( age / 3600 ))h"
    elif (( age >= 60 )); then age="$(( age / 60 ))m"
    else age="${age}s"; fi
    log_info "live[claude]: dropped stale ${w} ${used}% (first seen ${age} ago; endpoint says ${by}%)"
  done <<<"${out#*$'\n'}"
  return 0
}

# Reload a provider's FETCH_* from its block in usage.json, so the block can
# be re-rendered with some fields changed and everything else — the scoped
# cap, labels, severities, breakdown — exactly as the last fetch left it.
# Also sets BLOCK_STATE, BLOCK_UPDATED_AT, BLOCK_FETCHED_AT and
# BLOCK_ENDPOINT_AT (endpoint_at, else fetched_at for a block written before
# endpoint_at existed), and FETCH_SESSION_LIMIT from session_limit ('' when
# the block predates it).
BLOCK_STATE=''
BLOCK_UPDATED_AT=0
BLOCK_FETCHED_AT=0
BLOCK_ENDPOINT_AT=0
load_fetch_from_block() {
  local provider="$1" line
  reset_fetch_outputs
  [[ -f "$CACHE_FILE" ]] || return 1

  # \x1f, not a tab: tab is IFS whitespace, so `read` would merge the empty
  # fields a null scoped window produces and shift everything after them.
  line="$(jq -r --arg p "$provider" '
    .providers[$p] // empty
    # A weekly-only block (session_limit false) has no session numbers by
    # design; any other block without them is not one to re-render from.
    | select(.weekly_used != null and (.session_used != null or .session_limit == false))
    | [ .session_used, .weekly_used, .scoped_used,
        .session_window_minutes, .weekly_window_minutes, .scoped_window_minutes,
        .session_resets_at, .weekly_resets_at, .scoped_resets_at,
        .session_label, .weekly_label, .scoped_label,
        .session_severity, .weekly_severity, .scoped_severity,
        .session_locked, .weekly_locked, .scoped_locked,
        .state, (.updated_at // 0), (.fetched_at // .updated_at // 0),
        (.endpoint_at // .fetched_at // .updated_at // 0),
        .session_limit ]
    | map(if . == null then "" elif . == true then "1" elif . == false then "0"
          else tostring end)
    | join("\u001f")
  ' "$CACHE_FILE" 2>/dev/null || true)"
  [[ -n "${line:-}" ]] || return 1

  IFS=$'\x1f' read -r \
    FETCH_SESSION_USED FETCH_WEEKLY_USED FETCH_SCOPED_USED \
    FETCH_SESSION_WINDOW_MINUTES FETCH_WEEKLY_WINDOW_MINUTES FETCH_SCOPED_WINDOW_MINUTES \
    FETCH_SESSION_RESETS_AT FETCH_WEEKLY_RESETS_AT FETCH_SCOPED_RESETS_AT \
    FETCH_SESSION_LABEL FETCH_WEEKLY_LABEL FETCH_SCOPED_LABEL \
    FETCH_SESSION_SEVERITY FETCH_WEEKLY_SEVERITY FETCH_SCOPED_SEVERITY \
    FETCH_SESSION_LOCKED FETCH_WEEKLY_LOCKED FETCH_SCOPED_LOCKED \
    BLOCK_STATE BLOCK_UPDATED_AT BLOCK_FETCHED_AT BLOCK_ENDPOINT_AT \
    FETCH_SESSION_LIMIT <<<"$line"
  [[ "$FETCH_SESSION_LIMIT" == 0 || "$FETCH_SESSION_LIMIT" == 1 ]] || FETCH_SESSION_LIMIT=''

  [[ -n "${FETCH_SESSION_LABEL:-}" ]] || FETCH_SESSION_LABEL='Session'
  [[ -n "${FETCH_WEEKLY_LABEL:-}" ]] || FETCH_WEEKLY_LABEL='Weekly'
  local fam
  for fam in SESSION WEEKLY SCOPED; do
    local sev="FETCH_${fam}_SEVERITY" lck="FETCH_${fam}_LOCKED"
    [[ -n "${!sev:-}" ]] || printf -v "$sev" '%s' 'normal'
    [[ "${!lck:-}" == 1 ]] || printf -v "$lck" '%s' 0
  done
  [[ "$BLOCK_UPDATED_AT" =~ ^[0-9]+$ ]] || BLOCK_UPDATED_AT=0
  [[ "$BLOCK_FETCHED_AT" =~ ^[0-9]+$ ]] || BLOCK_FETCHED_AT="$BLOCK_UPDATED_AT"
  [[ "$BLOCK_ENDPOINT_AT" =~ ^[0-9]+$ ]] || BLOCK_ENDPOINT_AT="$BLOCK_FETCHED_AT"

  FETCH_BREAKDOWN_JSON="$(jq -c --arg p "$provider" '.providers[$p].breakdown // []' \
    "$CACHE_FILE" 2>/dev/null || true)"
  [[ -n "${FETCH_BREAKDOWN_JSON:-}" ]] || FETCH_BREAKDOWN_JSON='[]'
  return 0
}

# Fold the live sample into Claude's block in usage.json. Run by
# codexbar-usage-live.sh whenever it rewrites the sample (--merge-live) — new
# numbers, or the same numbers with a fresher `seen`, which confirms the block
# and moves its updated_at — and by the tick for a sample that arrived while
# the lock was busy (the marker comparison sees a `seen`-only rewrite as a
# change too). Never touches the
# network. Re-renders the block — text, colours and pace all follow the new
# numbers — and leaves fetched_at alone, so the endpoint poll keeps its own
# schedule for the things only it knows.
merge_live_claude() {
  provider_enabled claude || return 0
  [[ -f "$LIVE_SAMPLE_FILE" && -f "$CACHE_FILE" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 0

  # A refresh in flight folds the sample in itself; a sample that lands after
  # it read the file is still newer than the marker, and the next tick has it.
  if ! try_acquire_lock "$$"; then
    log_debug "live[claude]: lock busy"
    return 0
  fi

  local rc=0
  merge_live_claude_locked || rc=$?
  release_lock
  return $rc
}

merge_live_claude_locked() {
  local sample
  sample="$(cat "$LIVE_SAMPLE_FILE" 2>/dev/null || true)"
  [[ -n "${sample:-}" ]] || return 0
  # The marker records what is being folded in, BEFORE the fold: a sample
  # written meanwhile differs from it and the next tick picks it up.
  printf '%s\n' "$sample" >"$LIVE_MERGED_MARKER" 2>/dev/null || true

  # A sample stamped for another account is that account's usage.
  if ! live_sample_is_current_account "$sample"; then
    log_debug "live[claude]: sample is for another account; ignored"
    return 0
  fi

  select_provider claude
  if claude_block_is_other_account; then
    # The block holds the previous account's numbers, and NOTHING in it may
    # survive into this account's block — not the fetched numbers, not the
    # scoped cap, labels, severities or breakdown. Start from empty; the live
    # numbers alone make the block (scoped reads n/a), and fetched_at 0 keeps
    # the endpoint poll due so it fills in the rest.
    reset_fetch_outputs
    BLOCK_STATE=''
    BLOCK_UPDATED_AT=0
    BLOCK_FETCHED_AT=0
    BLOCK_ENDPOINT_AT=0
  else
    load_fetch_from_block claude || return 0
  fi

  local before after now seen
  before="$FETCH_SESSION_USED $FETCH_SESSION_RESETS_AT $FETCH_WEEKLY_USED $FETCH_WEEKLY_RESETS_AT"
  # The block's numbers are the endpoint's as of endpoint_at (or a live
  # reading's, which the override never touches; see apply_claude_live_sample),
  # and the block is current as of updated_at.
  apply_claude_live_sample "$sample" "$BLOCK_ENDPOINT_AT" "$BLOCK_UPDATED_AT"
  after="$FETCH_SESSION_USED $FETCH_SESSION_RESETS_AT $FETCH_WEEKLY_USED $FETCH_WEEKLY_RESETS_AT"
  now="$(now_epoch)"

  # Captured now: commit_claude_rerender does not touch it, but the retire
  # must see what THIS apply decided.
  local overridden="$LIVE_OVERRIDDEN"

  if [[ "$before" != "$after" ]]; then
    commit_claude_rerender "$LIVE_AS_OF" || return 1
    log_info "live[claude]: from Claude Code session=${RENDER_SESSION_USED:-n/a}% weekly=${RENDER_WEEKLY_USED}% (endpoint fetched $(( now - BLOCK_FETCHED_AT ))s ago)"
    retire_overridden_live_readings "$overridden" || true
    return 0
  fi

  # The block already shows the endpoint's number (a reading an earlier
  # override retired, written back by a live.sh that read the sample just
  # before): nothing to re-render, but the reading still goes. The `seen`
  # check below then fails on the stale window, as it should.
  retire_overridden_live_readings "$overridden" || true

  # SAME NUMBERS IS STILL NEWS. A session that repaints with exactly the
  # numbers the block already shows is saying "still this, as of now" — and
  # used to be dropped right here, so updated_at (the notch's "updated Xm ago")
  # aged through an afternoon of busy sessions all reporting the same 31%.
  # codexbar-usage-live.sh stamps the sample with `seen` (at most once a
  # minute when nothing else changed); when that is newer than the block and
  # BOTH open windows agree with the block, the block is re-rendered as of
  # `seen`. fetched_at stays put, so the poll's schedule is untouched.
  seen="$(live_sample_confirmed_at "$sample")" || return 0
  [[ "$seen" =~ ^[0-9]+$ ]] || return 0
  commit_claude_rerender "$seen" || return 1
  log_info "live[claude]: confirmed by Claude Code session=${RENDER_SESSION_USED:-n/a}% weekly=${RENDER_WEEKLY_USED}% (seen $(( now - seen ))s ago; endpoint fetched $(( now - BLOCK_FETCHED_AT ))s ago)"
  return 0
}

# Prints the sample's `seen` when it CONFIRMS the FETCH_* numbers loaded from
# the block, and fails otherwise. Confirming means: `seen` is newer than the
# block's updated_at (and not in the future), and the five_hour AND seven_day
# readings are both open and equal the block's used values for the same
# window (resets_at within the usual 10 minutes; used compared after the
# block's own truncation to an integer). One window agreeing proves nothing
# about the other. A LOWER live reading never confirms: the endpoint saw usage
# Claude Code did not (claude.ai, the phone, another machine), and the session
# repainting its older number is not evidence the endpoint's is still current.
# A block with no session limit (FETCH_SESSION_LIMIT 0) has no five_hour to
# agree with, and is confirmed by seven_day alone.
live_sample_confirmed_at() {
  local sample="${1:-}" out
  [[ -n "${sample:-}" ]] || return 1
  out="$(printf '%s' "$sample" | jq -r \
    --argjson now "$(now_epoch)" --argjson updated "${BLOCK_UPDATED_AT:-0}" \
    --arg su "${FETCH_SESSION_USED:-}" --arg sr "${FETCH_SESSION_RESETS_AT:-}" \
    --arg wu "${FETCH_WEEKLY_USED:-}" --arg wr "${FETCH_WEEKLY_RESETS_AT:-}" \
    --arg slim "${FETCH_SESSION_LIMIT:-}" '
      def num($s): ($s | tonumber? // null);
      def agrees($x; $u; $r):
        ($x | type) == "object"
        and ($x.used | type) == "number" and ($x.resets_at | type) == "number"
        and $x.resets_at > $now
        and num($u) != null and num($r) != null
        and ($x.used | floor) == (num($u) | floor)
        and (($x.resets_at - num($r)) | fabs) <= 600;
      (.seen // null) as $seen
      | if ($seen | type) == "number"
           and ($seen | floor) > $updated and ($seen | floor) <= $now
           and ($slim == "0" or agrees(.five_hour; $su; $sr))
           and agrees(.seven_day; $wu; $wr)
        then $seen | floor
        else empty end
    ' 2>/dev/null || true)"
  [[ "${out:-}" =~ ^[0-9]+$ ]] || return 1
  printf '%s' "$out"
}

# Re-render Claude's block from the FETCH_* in hand, as of $1, and commit it:
# usage.json, a history sample, the tmux options, a redraw. Shared by every
# path that refreshes the block WITHOUT a fetch (merge_live_claude_locked,
# adopt_cswap_claude_locked); each first loads the block (load_fetch_from_block,
# or the other-account reset) so BLOCK_STATE and BLOCK_FETCHED_AT are the
# block's. fetched_at is carried over, never moved: it means "our own endpoint
# poll", and only refresh_one_provider sets it.
#
# $2 is the block's new endpoint_at: an adoption passes cswap's fetchedAt; a
# live merge passes nothing and the block's own carries over.
commit_claude_rerender() {
  local as_of="${1:-0}" endpoint_at="${2:-$BLOCK_ENDPOINT_AT}"

  RENDER_FETCHED_AT="$BLOCK_FETCHED_AT"
  RENDER_ENDPOINT_AT="$endpoint_at"
  if ! render_provider_block claude "$as_of"; then
    RENDER_FETCHED_AT=''
    RENDER_ENDPOINT_AT=''
    return 1
  fi
  RENDER_FETCHED_AT=''
  RENDER_ENDPOINT_AT=''

  # Numbers from elsewhere do not clear a login problem — only our own fetch
  # proves OUR token works — but they do supersede an "error", which only ever
  # meant the numbers had stopped moving.
  if [[ "$BLOCK_STATE" == 'auth_required' ]]; then
    RENDER_BLOCK="$(printf '%s' "$RENDER_BLOCK" | jq -c '.state = "auth_required"' 2>/dev/null || printf '%s' "$RENDER_BLOCK")"
  fi

  local blocks
  blocks="$(jq -nc --argjson b "$RENDER_BLOCK" '{claude: $b}' 2>/dev/null || true)"
  [[ -n "${blocks:-}" ]] || return 1
  write_usage_cache "$blocks" || return 1

  append_usage_history "$as_of" "$RENDER_SESSION_USED" "$RENDER_WEEKLY_USED" \
    "$RENDER_SESSION_RESETS" "$RENDER_WEEKLY_RESETS" \
    "$RENDER_SCOPED_USED" "$RENDER_SCOPED_RESETS" || true

  publish_to_tmux_opts || true
  if command -v tmux >/dev/null 2>&1; then
    tmux refresh-client -S >/dev/null 2>&1 || true
  fi
  return 0
}

# ── claude-swap's readings ──────────────────────────────────────────────────
#
# claude-swap (cswap) polls the same usage endpoint for the same account — its
# cswap-auto LaunchAgent, every 3-5 minutes for the active account — and keeps
# every account's last good answer in ~/.claude-swap-backup/cache/usage.json
# (schemaVersion 2):
#
#   .accounts["<slot>"] = {email, organizationUuid, fetchedAt: <epoch float>,
#     lastGood: {five_hour: {pct, resets_at: "<ISO 8601, +00:00>"},
#                seven_day: {pct, resets_at},
#                scoped: [{name: "Fable", pct, resets_at}, ...]}, ...}
#
# That is the very reading our own fetch would have bought, already paid for
# out of the account's shared ~30/hour budget. Re-fetching it is what kept the
# two pollers over the cap. So the tick adopts it, for free, whenever it is
# newer than the block:
#
#   - the slot is matched by the SAME key as CLAUDE_ACCOUNT_KEY (lower-cased
#     email + "/<org uuid>"); another account's slot is never read
#   - only when fetchedAt is newer than the block's endpoint_at (the newest
#     endpoint reading it already has), seven_day exists, and its window and
#     five_hour's are still open (a five_hour with no resets_at is accepted
#     only at 0%: the endpoint's "between windows"). NO five_hour at all is a
#     weekly-only account, adopted as session_limit false (see "WEEKLY-ONLY
#     ACCOUNTS"); one with a five_hour is adopted as session_limit true
#   - it replaces the session and weekly used/resets_at, and the scoped cap
#     when cswap has one matching @codexbar_scoped_model by the fetch's own
#     rule (case-insensitive prefix); labels, severities, locked flags and the
#     breakdown stay as our last fetch left them — cswap keeps none of those
#   - endpoint_at becomes floor(fetchedAt), and so does updated_at unless it
#     is already later; fetched_at does NOT move, so our own poll (for
#     everything cswap does not keep) holds its schedule
#   - the live sample is then re-applied on top by the usual pick rules, so a
#     newer Claude Code reading is never pushed back down; a live reading
#     first seen 10+ minutes before cswap's fetch loses to it even when
#     higher, and is retired (see apply_claude_live_sample)
#
# Silent when the file is missing, unreadable, or holds nothing for this
# account: cswap is optional, and this is a bonus, not a source of truth.
adopt_cswap_claude() {
  provider_enabled claude || return 0
  [[ -f "$CSWAP_USAGE_CACHE_FILE" && -f "$CACHE_FILE" ]] || return 0
  # The tick runs every few seconds, cswap writes about once a minute. With
  # nothing new since the version last examined, this is the whole cost: one
  # builtin mtime comparison, no fork.
  if [[ -f "$CSWAP_USAGE_CHECKED_MARKER" && ! "$CSWAP_USAGE_CACHE_FILE" -nt "$CSWAP_USAGE_CHECKED_MARKER" ]]; then
    return 0
  fi
  command -v jq >/dev/null 2>&1 || return 0

  # Busy: a refresh or a live merge holds the lock. The marker has not moved,
  # so the next tick tries again.
  if ! try_acquire_lock "$$"; then
    log_debug "cswap[claude]: lock busy"
    return 0
  fi

  local rc=0
  adopt_cswap_claude_locked || rc=$?
  release_lock
  return $rc
}

adopt_cswap_claude_locked() {
  # Marked examined BEFORE the read, with the file's own mtime: a write that
  # lands while this runs leaves the file newer than the marker, and the next
  # tick reads it. Whatever this version holds, it is not read twice.
  touch -r "$CSWAP_USAGE_CACHE_FILE" "$CSWAP_USAGE_CHECKED_MARKER" 2>/dev/null || true

  load_claude_account
  [[ -n "$CLAUDE_ACCOUNT_KEY" ]] || return 0

  select_provider claude
  if claude_block_is_other_account; then
    # As in merge_live_claude_locked: nothing of the previous account's block
    # survives. The poll is due at once for a switched account anyway; this
    # only means the bar shows the new account's numbers before it lands.
    # The session window is set below, and only when cswap has one.
    reset_fetch_outputs
    FETCH_WEEKLY_WINDOW_MINUTES=10080
    BLOCK_STATE=''
    BLOCK_UPDATED_AT=0
    BLOCK_FETCHED_AT=0
    BLOCK_ENDPOINT_AT=0
  else
    load_fetch_from_block claude || return 0
  fi

  # GATED ON endpoint_at, NOT updated_at. Live merges and `seen` confirmations
  # move updated_at every minute or so while sessions are busy, and the marker
  # above was already moved: a cswap reading that landed just behind a live
  # merge used to fail `fetchedAt > updated_at` and was never looked at again —
  # and with it the scoped (Fable) cap, which only an endpoint reading carries.
  # endpoint_at moves only with endpoint readings (our fetch, an adoption), so
  # this admits exactly the readings newer than any the block already has.
  local now line
  now="$(now_epoch)"
  # resets_at is ISO 8601 with fractional seconds and "+00:00"; fromdateiso8601
  # takes neither, so both are normalised first (the jq twin of
  # iso_utc_to_epoch). \x1f-joined, like load_fetch_from_block, so empty
  # fields survive `read`.
  line="$(jq -r \
    --arg key "$CLAUDE_ACCOUNT_KEY" --arg m "$SCOPED_MODEL_NAME" \
    --argjson endpoint "$BLOCK_ENDPOINT_AT" --argjson now "$now" '
      def epoch:
        if type == "number" then floor
        elif type == "string" then
          (if test("\\.[5-9]") then 1 else 0 end) as $up
          | (sub("\\.[0-9]+"; "") | sub("\\+00:00$"; "Z") | (fromdateiso8601? // null))
          | if . == null then null else . + $up end
        else null end;
      # CLAUDE_ACCOUNT_JQ, applied to a cswap slot.
      def slot_key:
        ((.email // "") | tostring) as $e
        | ((.organizationUuid // "") | tostring) as $o
        | if $e == "" then "" else ($e | ascii_downcase) + (if $o == "" then "" else "/" + $o end) end;
      def window($w):
        if ($w | type) == "object" and ($w.pct | type) == "number"
        then {used: ($w.pct | floor), resets_at: ($w.resets_at | epoch)}
        else null end;

      [ (.accounts // {})[]? | objects | select(slot_key == $key) ] | first // empty
      | select((.fetchedAt | type) == "number")
      | (.fetchedAt | floor) as $fetched
      | select($fetched > $endpoint and $fetched <= $now)
      | (.lastGood // {}) as $g
      # No five_hour at all is a weekly-only account (cswap stores the window
      # only when the endpoint gave one; its "between windows" is {pct: 0}
      # with no reset, which is still a session limit, and stays "idle"). A
      # five_hour with a null pct and no reset is no window either, as the
      # fetch and the UsageBar cswap bridge read it.
      | ($g.five_hour == null
         or (($g.five_hour | type) == "object"
             and ($g.five_hour.pct // null) == null
             and ($g.five_hour.resets_at // null) == null)) as $nolimit
      | window($g.five_hour) as $s
      | window($g.seven_day) as $w
      | select(($s != null or $nolimit) and $w != null)
      | select(($w.resets_at // 0) > $now)
      | select($nolimit
               or ($s.resets_at != null and $s.resets_at > $now)
               or ($s.resets_at == null and $s.used == 0))
      | ([ ($g.scoped // [])[]? | objects
           | select(((.name // "") | tostring | ascii_downcase) | startswith($m | ascii_downcase))
           | select((.pct | type) == "number")
           | {name: (.name | tostring), used: (.pct | floor), resets_at: (.resets_at | epoch)}
           | select(.resets_at != null and .resets_at > $now) ] | first) as $sc
      | [ $fetched, ($s.used // ""), ($s.resets_at // ""), $w.used, $w.resets_at,
          ($sc.used // ""), ($sc.resets_at // ""), ($sc.name // ""),
          (if $nolimit then "0" else "1" end) ]
      | map(tostring) | join("\u001f")
    ' "$CSWAP_USAGE_CACHE_FILE" 2>/dev/null || true)"
  [[ -n "${line:-}" ]] || return 0

  local fetched su sr wu wr scu scr scn slim
  IFS=$'\x1f' read -r fetched su sr wu wr scu scr scn slim <<<"$line" || true
  [[ "$fetched" =~ ^[0-9]+$ && "$wu" =~ ^[0-9]+$ ]] || return 0
  case "$slim" in
    0) su='' sr='' ;;
    1) [[ "$su" =~ ^[0-9]+$ ]] || return 0 ;;
    *) return 0 ;;
  esac

  # cswap's reading decides whether the account has a session window at all
  # (see "WEEKLY-ONLY ACCOUNTS"), in both directions: a switch to a
  # weekly-only account hides the row, a switch back brings it back.
  FETCH_SESSION_LIMIT="$slim"
  if [[ "$slim" == 1 ]]; then
    [[ -n "${FETCH_SESSION_WINDOW_MINUTES:-}" ]] || FETCH_SESSION_WINDOW_MINUTES=300
  else
    FETCH_SESSION_WINDOW_MINUTES=''
  fi
  FETCH_SESSION_USED="$su"
  FETCH_SESSION_RESETS_AT="$sr"
  FETCH_WEEKLY_USED="$wu"
  FETCH_WEEKLY_RESETS_AT="$wr"
  if [[ "${scu:-}" =~ ^[0-9]+$ ]]; then
    FETCH_SCOPED_USED="$scu"
    FETCH_SCOPED_RESETS_AT="$scr"
    FETCH_SCOPED_WINDOW_MINUTES=10080
    # The endpoint's own name for the window, exactly as the fetch stores it.
    [[ -n "${scn:-}" ]] && FETCH_SCOPED_LABEL="$scn"
  fi

  local sample=''
  if [[ -f "$LIVE_SAMPLE_FILE" ]]; then
    sample="$(cat "$LIVE_SAMPLE_FILE" 2>/dev/null || true)"
    live_sample_is_current_account "$sample" || sample=''
  fi
  # updated_at never moves backwards: under the endpoint_at gate a cswap
  # reading can be older than a live merge the block already shows.
  local floor_t="$fetched"
  (( BLOCK_UPDATED_AT > floor_t )) && floor_t="$BLOCK_UPDATED_AT"
  apply_claude_live_sample "$sample" "$fetched" "$floor_t"
  local overridden="$LIVE_OVERRIDDEN"

  commit_claude_rerender "$LIVE_AS_OF" "$fetched" || return 1
  retire_overridden_live_readings "$overridden" || true

  local shown=''
  if [[ "$RENDER_SESSION_USED" != "$su" || "$RENDER_WEEKLY_USED" != "$wu" ]]; then
    shown="; Claude Code's live numbers outrank it: session=${RENDER_SESSION_USED:-n/a}% weekly=${RENDER_WEEKLY_USED}%"
  fi
  log_info "cswap[claude]: adopted session=${su:-n/a}% weekly=${wu}% scoped=${scu:-n/a}% (fetched $(( now - fetched ))s ago${shown})"
  return 0
}

# Fetch ONE provider. Leaves its block — or, on failure, its status patch —
# in RENDER_BLOCK (see render_provider_block on why this is not stdout) and
# returns 0 only when the provider actually produced numbers.
refresh_one_provider() {
  local provider="$1" now="$2"

  select_provider "$provider"
  RENDER_BLOCK=''

  local fetch_ok=0
  case "$provider" in
    claude)
      # The account is read on both sides of the fetch. The token comes from
      # the Keychain inside it, and cswap can swap both in between; numbers
      # that cannot be pinned to one account are dropped rather than stamped
      # with a guess. FAILURES TOO: a rate_limit_error or auth error answered
      # to the old token says nothing about the new one, and arming the
      # ladder for it would undo the reset note_claude_account_switch just
      # made — five minutes to an hour of the new account showing "--%". So a
      # switch during the fetch returns with no block, no patch and no
      # backoff, and the next tick fetches for the new account.
      local account_before fetched=0
      read_claude_account
      account_before="$CLAUDE_ACCOUNT_KEY"
      fetch_via_claude_oauth && fetched=1
      read_claude_account
      if [[ "$CLAUDE_ACCOUNT_KEY" != "$account_before" ]]; then
        log_info "refresh[claude]: account switched during the fetch (${account_before:-?} -> ${CLAUDE_ACCOUNT_KEY:-?}); discarding it"
        return 1
      fi
      if (( fetched == 1 )); then
        fetch_ok=1
      elif (( FETCH_RATE_LIMITED != 0 )); then
        # Throttled, not broken: leave the block (and its state) exactly as
        # the last good fetch wrote it, so readers show aging numbers rather
        # than an error, and start the ladder at 5 minutes — the 60s first
        # rung only ever bought another rate_limit_error.
        record_refresh_backoff_failure 3
        return 1
      elif (( FETCH_AUTH_REQUIRED != 0 )); then
        log_warn "refresh[claude]: authentication required"
        RENDER_BLOCK="$(provider_status_patch "$provider" auth_required "$now")"
      else
        RENDER_BLOCK="$(provider_status_patch "$provider" error "$now")"
      fi
      ;;
    codex)
      if fetch_via_codexbar_codex; then
        fetch_ok=1
      else
        RENDER_BLOCK="$(provider_status_patch "$provider" error "$now")"
      fi
      ;;
    *)
      log_debug "refresh: unknown provider ${provider}"
      return 1
      ;;
  esac

  if (( fetch_ok == 0 )); then
    record_refresh_backoff_failure
    return 1
  fi

  # The endpoint and Claude Code's live numbers are two views of the same
  # counters, reconciled by apply_claude_live_sample's rules (higher wins in a
  # window, unless the live reading is 10+ minutes older than this fetch).
  # Only a sample for the account just fetched (see "Which Claude account").
  # Any live reading this fetch overrode is retired by refresh_cache once the
  # block is written.
  LIVE_OVERRIDDEN=''
  if [[ "$provider" == 'claude' && -f "$LIVE_SAMPLE_FILE" ]]; then
    local live_sample
    live_sample="$(cat "$LIVE_SAMPLE_FILE" 2>/dev/null || true)"
    if live_sample_is_current_account "$live_sample"; then
      apply_claude_live_sample "$live_sample" "$now"
    fi
  fi
  RENDER_FETCHED_AT="$now"
  local rendered=0
  render_provider_block "$provider" "$now" && rendered=1
  RENDER_FETCHED_AT=''

  if (( rendered == 0 )); then
    log_warn "refresh[${provider}]: unusable numbers; keeping the previous block"
    RENDER_BLOCK="$(provider_status_patch "$provider" error "$now")"
    record_refresh_backoff_failure
    return 1
  fi

  append_usage_history "$now" "$RENDER_SESSION_USED" "$RENDER_WEEKLY_USED" \
    "$RENDER_SESSION_RESETS" "$RENDER_WEEKLY_RESETS" \
    "$RENDER_SCOPED_USED" "$RENDER_SCOPED_RESETS" || true

  log_info "refresh[${provider}]: success updated_at=${now} session=${RENDER_SESSION_USED:-n/a}% weekly=${RENDER_WEEKLY_USED}% scoped=${RENDER_SCOPED_USED:-n/a}%"
  reset_refresh_backoff
  return 0
}

refresh_cache() {
  mkdir -p "$CACHE_DIR"
  log_debug "refresh: start providers=[${USAGE_PROVIDERS}] display=${DISPLAY_PROVIDER}"

  if [[ "${CODEXBAR_USAGE_LOCK_HELD:-}" == "1" && "${CODEXBAR_USAGE_LOCKDIR:-}" == "$LOCKDIR" ]]; then
    # Ours only while it still holds the spawner's STARTING: a manual refresh
    # may have force-stolen it before this worker started, and writing our pid
    # over the thief's would make two holders (release_lock).
    if [[ "$(cat "$LOCKDIR/pid" 2>/dev/null || true)" != STARTING ]]; then
      log_debug "refresh: inherited lock was taken over; yielding"
      return 0
    fi
    log_debug "refresh: lock inherited"
    printf '%s\n' "$$" >"$LOCKDIR/pid" 2>/dev/null || true
    printf '%s\n' "$(now_epoch)" >"$LOCKDIR/started_at" 2>/dev/null || true
  else
    if ! try_acquire_lock "$$"; then
      # A user-initiated refresh (prefix+u sets CODEXBAR_USAGE_FORCE_REFRESH=1)
      # must always be honoured — it is the manual escape hatch. If a wedged or
      # suspended worker holds the lock, steal it. Auto-refresh
      # (spawn_background_refresh_locked) does not set the flag, so it still
      # yields on contention.
      if [[ "${CODEXBAR_USAGE_FORCE_REFRESH:-}" == "1" ]]; then
        log_warn "refresh: lock busy; force-stealing for manual refresh"
        release_lock --any
        if ! try_acquire_lock "$$"; then
          log_debug "refresh: lock still busy after steal"
          return 0
        fi
      else
        log_debug "refresh: lock busy"
        return 0
      fi
    fi
    log_debug "refresh: lock acquired"
  fi
  trap 'release_lock; cleanup_tmp_files' EXIT INT TERM HUP

  if ! command -v jq >/dev/null 2>&1; then
    log_debug "refresh: missing tool jq"
    refresh_fail
    return 1
  fi

  # Here too, not only on the tick: a refresh started by the Stop hook
  # (codexbar-usage-push.sh) can be the first to see a switch.
  note_claude_account_switch || true

  # Every configured provider, each behind its OWN backoff ladder: one that is
  # failing must neither be retried ahead of its ladder nor keep the others
  # off the network. A forced refresh (prefix+u, UsageBar's "Refresh now")
  # bypasses every ladder — it is the manual escape hatch.
  local blocks='{}' provider block any_ok=0 now fc na live_overridden=''
  for provider in $USAGE_PROVIDERS; do
    select_provider "$provider"
    now="$(now_epoch)"

    # An unforced refresh also leaves a provider alone while its numbers are
    # still fresh: this runs whenever SOME provider is due, and re-fetching
    # the healthy one on every such run is what got Claude rate-limited.
    # CODEXBAR_USAGE_EAGER_PROVIDERS names providers the caller KNOWS just
    # moved (codexbar-usage-push.sh after a Claude Code turn): for those,
    # freshness is waived and only the backoff ladder still applies.
    #
    # EXCEPT Claude. The push runs on every Claude Code Stop hook, and waiving
    # freshness there fetched Claude about once a minute while any session was
    # busy — on top of cswap's own polling of the same account, against the
    # endpoint's ~30-per-hour budget. That is what kept tripping
    # rate_limit_error and freezing the bar behind the backoff ladder
    # (2026-10-09: 32 Claude fetches in one hour). The turn that just ended has
    # already handed its numbers over through codexbar-usage-live.sh, and cswap
    # adoption covers the rest, so Claude's eager push gets the ordinary
    # CLAUDE_STALE_AFTER_SECONDS gate.
    local eager=" ${CODEXBAR_USAGE_EAGER_PROVIDERS:-} "
    eager="${eager//,/ }"
    if [[ "${CODEXBAR_USAGE_FORCE_REFRESH:-}" != "1" ]]; then
      if [[ "$provider" != 'claude' && "$eager" == *" ${provider} "* ]]; then
        read -r fc na < <(read_refresh_backoff)
        if (( now < na )); then
          log_debug "refresh[${provider}]: eager but in backoff until ${na} (fail_count=${fc})"
          continue
        fi
      elif ! provider_refresh_due "$provider" "$now"; then
        read -r fc na < <(read_refresh_backoff)
        log_debug "refresh[${provider}]: not due (updated_at=$(provider_updated_at "$provider") backoff_until=${na} fail_count=${fc})"
        continue
      fi
    fi

    if refresh_one_provider "$provider" "$now"; then
      any_ok=1
      if [[ "$provider" == 'claude' ]]; then
        live_overridden="$LIVE_OVERRIDDEN"
      fi
    fi
    block="$RENDER_BLOCK"
    [[ -n "${block:-}" ]] || continue

    blocks="$(jq -nc --argjson acc "$blocks" --arg p "$provider" --argjson b "$block" \
      '$acc + {($p): $b}' 2>/dev/null || printf '%s' "$blocks")"
  done

  if [[ "$blocks" == '{}' ]]; then
    log_debug "refresh: nothing written (every provider fresh, in backoff, or rate limited)"
    return 1
  fi

  write_usage_cache "$blocks" || return 1
  # Only now that the endpoint's number is in usage.json (still under the lock).
  retire_overridden_live_readings "$live_overridden" || true

  # The loop above left the LAST provider selected; the reset view projects the
  # displayed one from its own history and events.
  select_provider "$DISPLAY_PROVIDER"
  publish_to_tmux_opts || true

  if command -v tmux >/dev/null 2>&1; then
    local debug_opt
    debug_opt="$(tmux show-option -gqv @codexbar_debug 2>/dev/null || true)"

    if [[ "${debug_opt:-}" =~ ^[0-9]+$ ]] && (( debug_opt != 0 )); then
      local n
      n="$(tmux show-option -gqv "$debug_update_counter_opt" 2>/dev/null || true)"
      if ! [[ "${n:-}" =~ ^[0-9]+$ ]]; then
        n=0
      fi
      n=$(( n + 1 ))
      tmux set-option -gq "$debug_update_counter_opt" "$n" >/dev/null 2>&1 || true
    else
      tmux set-option -gq "$debug_update_counter_opt" 0 >/dev/null 2>&1 || true
    fi

    tmux refresh-client -S >/dev/null 2>&1 || true
  fi

  (( any_ok == 1 )) || return 1
  return 0
}

main() {
  local mode="${1:-}"

  case "$mode" in
    --refresh)
      refresh_cache || true
      publish_to_tmux_opts || true
      exit 0
      ;;
    --publish)
      publish_to_tmux_opts || true
      exit 0
      ;;
    --merge-live)
      merge_live_claude || true
      exit 0
      ;;
    --auth-required)
      cache_auth_required
      exit $?
      ;;
    --login)
      login_claude_oauth
      exit $?
      ;;
    --tick)
      # Debounce: the catppuccin modules all render in the same status tick, so
      # only the first --tick does work; the rest see a fresh marker and bail.
      local tick_marker="${CACHE_DIR}/last_tick"
      local tick_marker_age=999
      if [[ -f "$tick_marker" ]]; then
        local marker_ts
        marker_ts="$(stat -f %m "$tick_marker" 2>/dev/null || stat -c %Y "$tick_marker" 2>/dev/null || echo 0)"
        tick_marker_age=$(( $(now_epoch) - marker_ts ))
      fi
      if (( tick_marker_age < 2 )); then
        exit 0
      fi
      mkdir -p "$CACHE_DIR"

      # Wake / resume detection. Ticks normally arrive every status-interval
      # (a few seconds); a much larger gap means the machine was suspended
      # (laptop sleep). A refresh backoff is an absolute future epoch, so a
      # backoff armed before sleep keeps gating every post-wake auto-refresh
      # (for up to an hour) while only prefix+u — which bypasses backoff —
      # recovers it. Clear the backoff once on a detected wake so this tick can
      # attempt a refresh immediately. Fires only on a large gap, so
      # steady-state backoff behaviour is unchanged.
      if (( tick_marker_age >= WAKE_GAP_SECONDS )); then
        log_info "tick: wake/resume detected (gap=${tick_marker_age}s); resetting refresh backoff"
        # Every ladder, not just the displayed provider's: the one armed before
        # sleep is as likely to be the provider nobody is looking at.
        local wake_p
        for wake_p in $USAGE_PROVIDERS; do
          rm -f "$(backoff_file_for "$wake_p")" 2>/dev/null || true
        done
      fi

      : >"$tick_marker" 2>/dev/null || true

      # An account switch (cswap, /login) clears the claude backoff once, so
      # the refresh due below goes out on THIS tick for the new account.
      note_claude_account_switch || true

      # Best-effort reap of orphaned fetch temp files. The EXIT/INT/TERM/HUP
      # trap cannot run when a worker is SIGKILLed (tmux reports exit 137 /
      # signal 9 around sleep/wake), so tracked temp files can leak. Anything
      # older than 5 minutes is well past any live fetch (curl max-time <=30s).
      # The -name group MUST be parenthesized so -mmin/-delete apply to every
      # pattern, not just the last one.
      find "$CACHE_DIR" -maxdepth 1 -type f \
        \( -name 'codexbar.stderr.*' -o -name 'curl.cfg.*' -o -name 'oauth.body.*' \) \
        -mmin +5 -delete 2>/dev/null || true

      # Gated for this one call only (see publish_pace_opts): a render below
      # that rewrites the cache publishes ungated, as every render path does.
      PACE_OPTS_GATED=1
      publish_to_tmux_opts || true
      PACE_OPTS_GATED=0
      # claude-swap's latest reading for this account, when it is newer than
      # the block (see adopt_cswap_claude). Before the live backstop, so a
      # live sample waiting to be merged is folded on top of it, not under.
      adopt_cswap_claude || true
      # Backstop for a live sample whose own --merge-live found the lock busy.
      if [[ -f "$LIVE_SAMPLE_FILE" ]] && ! cmp -s "$LIVE_SAMPLE_FILE" "$LIVE_MERGED_MARKER"; then
        merge_live_claude || true
      fi
      # Codex's live numbers and account pool (codex-pool.json), once a minute.
      codex_pool_sync_if_due || true
      events_sync_if_due || true
      if any_provider_refresh_due "$(now_epoch)"; then
        spawn_background_refresh_locked || true
      fi
      exit 0
      ;;
    --debug-flash-tick)
      debug_flash_tick "${2:-}"
      exit 0
      ;;
    session|weekly|scoped)
      :
      ;;
    fable)
      # The third window's key before it was named structurally. Still
      # accepted so a status line from an un-reloaded tmux.conf keeps working.
      mode='scoped'
      ;;
    *)
      usage
      exit 2
      ;;
  esac

  start_debug_flash_loop_if_needed

  print_value "$mode"

  if any_provider_refresh_due "$(now_epoch)"; then
    mkdir -p "$CACHE_DIR"
    log_debug "stale: spawn refresh"
    spawn_background_refresh_locked || true
  fi
}

main "$@"
