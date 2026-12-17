#!/usr/bin/env bash
set -euo pipefail

get_tmux_opt() {
  local opt_name="${1:?}"
  local default_value="${2-}"

  local value
  value="$(tmux show-option -gqv "$opt_name" 2>/dev/null || true)"
  if [[ -z "$value" ]]; then
    value="$default_value"
  fi
  printf '%s' "$value"
}

parse_reset_seconds() {
  local raw
  raw="$(get_tmux_opt "@codexbar_reset_view_seconds" "3")"

  if [[ ! "$raw" =~ ^-?[0-9]+$ ]]; then
    raw="3"
  fi

  local n
  n="$raw"

  if (( n < 0 )); then
    n=0
  fi

  if (( n > 3600 )); then
    n=3600
  fi

  printf '%s' "$n"
}

gen_nonce() {
  if command -v uuidgen >/dev/null 2>&1; then
    uuidgen
    return 0
  fi

  local candidate
  candidate="$(date +%s%N 2>/dev/null || true)"
  if [[ -n "$candidate" && "$candidate" != *N* && "$candidate" =~ ^[0-9]+$ ]]; then
    printf '%s' "$candidate"
    return 0
  fi

  date +%s
}

shell_quote() {
  printf '%q' "${1:-}"
}

# The status line is off while the agent sidebar is open, and the sidebar draws
# the usage itself: `refresh-client -S` does nothing there, the sidebar's focus
# notice does. AGENT_FOCUS_NOTICE names it, as in notify.sh (empty: none).
FOCUS_NOTICE="${AGENT_FOCUS_NOTICE-com.mackhaymond.tmux.focus}"
# The same as a shell word list, for the run-shell jobs below.
FOCUS_CMD=":"
[[ -z "$FOCUS_NOTICE" ]] || printf -v FOCUS_CMD 'notifyutil -p %q </dev/null >/dev/null 2>&1' "$FOCUS_NOTICE"

redraw() {
  tmux refresh-client -S >/dev/null 2>&1 || true
  [[ -z "$FOCUS_NOTICE" ]] || { notifyutil -p "$FOCUS_NOTICE" </dev/null >/dev/null 2>&1 & }
}

refresh_usage_in_background() {
  local status_script="${1:?}" seconds="${2:-0}" nonce="${3:-}"

  local status_script_q nonce_q
  status_script_q="$(shell_quote "$status_script")"
  nonce_q="$(shell_quote "$nonce")"

  # Never run CodexBar's network/API refresh in the foreground from a tmux key
  # binding. `run-shell` without `-b` blocks the tmux server until the command
  # exits, so a slow CodexBar request makes the whole session feel frozen. If
  # the refresh completes while the same preview is still active, extend that
  # preview long enough for fresh reset data to be visible. Do not re-open an
  # already-expired preview; that feels like prefix+u fired by itself.
  if (( seconds > 0 )); then
    tmux run-shell -b "CODEXBAR_USAGE_FORCE_REFRESH=1 bash $status_script_q --refresh >/dev/null 2>&1 || true; n=\$(tmux show-option -gqv @codexbar_reset_preview_nonce 2>/dev/null || true); preview_until=\$(tmux show-option -gqv @codexbar_reset_preview_until 2>/dev/null || echo 0); now=\$(date +%s); if [ \"\$n\" = $nonce_q ] && { [ \"\$preview_until\" = -1 ] || [ \"\${preview_until:-0}\" -gt \"\$now\" ] 2>/dev/null; }; then until=\$(( now + $seconds )); tmux set-option -gq @codexbar_reset_preview_until \"\$until\" >/dev/null 2>&1 || true; bash $status_script_q --publish >/dev/null 2>&1 || true; tmux refresh-client -S >/dev/null 2>&1 || true; $FOCUS_CMD || true; fi" >/dev/null 2>&1 || true
  else
    tmux run-shell -b "CODEXBAR_USAGE_FORCE_REFRESH=1 bash $status_script_q --refresh >/dev/null 2>&1 || true; bash $status_script_q --publish >/dev/null 2>&1 || true; tmux refresh-client -S >/dev/null 2>&1 || true; $FOCUS_CMD || true" >/dev/null 2>&1 || true
  fi
}

main() {
  local seconds script_dir status_script
  seconds="$(parse_reset_seconds)"
  script_dir="$(cd -- "$(dirname -- "$0")" && pwd)"
  status_script="$script_dir/codexbar-usage-status.sh"

  # When the usage provider has explicitly reported an authentication failure,
  # prefix+u becomes the recovery action. Keep the normal reset-time preview
  # behavior for every other state.
  if bash "$status_script" --auth-required >/dev/null 2>&1; then
    local login_command
    printf -v login_command 'bash %q --login' "$status_script"
    # -x: centred on the whole WezTerm row while a sidebar sits beside the
    # client (tmux.conf.tmpl's @popup_x); tmux's own centre without it.
    tmux display-popup -E -w 80% -h 70% -x '#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}' "$login_command"
    return 0
  fi

  if (( seconds == 0 )); then
    local current
    current="$(get_tmux_opt "@codexbar_reset_preview_until" "0")"

    if [[ "$current" == "-1" ]]; then
      tmux set-option -gq "@codexbar_reset_preview_until" "0" >/dev/null 2>&1 || true
    else
      tmux set-option -gq "@codexbar_reset_preview_until" "-1" >/dev/null 2>&1 || true
    fi

    bash "$status_script" --publish >/dev/null 2>&1 || true
    redraw
    refresh_usage_in_background "$status_script" 0 ""
    return 0
  fi

  local now until nonce
  now="$(date +%s)"
  until=$(( now + seconds ))
  nonce="$(gen_nonce)"

  tmux set-option -gq "@codexbar_reset_preview_until" "$until" >/dev/null 2>&1 || true
  tmux set-option -gq "@codexbar_reset_preview_nonce" "$nonce" >/dev/null 2>&1 || true

  bash "$status_script" --publish >/dev/null 2>&1 || true
  redraw
  refresh_usage_in_background "$status_script" "$seconds" "$nonce"

  local status_script_q nonce_q
  status_script_q="$(shell_quote "$status_script")"
  nonce_q="$(shell_quote "$nonce")"
  tmux run-shell -b "sleep $seconds; n=\$(tmux show-option -gqv @codexbar_reset_preview_nonce 2>/dev/null); preview_until=\$(tmux show-option -gqv @codexbar_reset_preview_until 2>/dev/null || echo 0); now=\$(date +%s); if [ \"\$n\" = $nonce_q ] && [ \"\${preview_until:-0}\" -le \"\$now\" ] 2>/dev/null; then tmux set-option -gq @codexbar_reset_preview_nonce '' >/dev/null 2>&1 || true; bash $status_script_q --publish >/dev/null 2>&1 || true; tmux refresh-client -S >/dev/null 2>&1; $FOCUS_CMD; fi; exit 0" >/dev/null 2>&1 || true

}

main "$@"
