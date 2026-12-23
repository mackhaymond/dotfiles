#!/usr/bin/env bash
# desk-new.sh — a new DESK tab: an agent tab (the default agent: Claude
# unless @agent_default says otherwise) at the end of space `main`, cwd
# ~/desk (made if missing), for Mack's one-off, mostly non-coding asks
# (~/desk/CLAUDE.md says what desk tabs are and where their outputs go).
# "Desk" is derived, never stored: a tab is a desk tab because its cwd is
# ~/desk or under it (the title rule: agent-birth.conf, agent-tab-indicator.sh
# is_desk_cwd), so restore, park and refresh keep it one for free.
#
#   desk-new.sh [--switch] [--client CLIENT] [--prompt-file F | --draft-file F]
#               [--agent ID] [--model M] [--mode M]
#
#   --switch       switch CLIENT (default: tmux's current client) to the new
#                  tab; without it the tab opens in the BACKGROUND and nothing
#                  moves (not even main's current window)
#   --agent        the harness (agent-launch.sh's table: claude, codex, ...);
#                  without it the DEFAULT agent (@agent_default, unset =
#                  claude: agent-launch.sh's `start` resolves it). Its
#                  instructions: ~/desk/CLAUDE.md, and AGENTS.md (a link to
#                  it) for Codex and the rest
#   --prompt-file  F's text is the session's first prompt, read from the file
#                  (agent-launch.sh start: never on a command line, never
#                  pasted; F may be deleted as soon as this returns)
#   --draft-file   F's text is in the prompt box from the start, unsent
#                  (agent-launch.sh START'S DRAFT: claude only)
#   --model, --mode  the model and the permission mode it starts with: handed
#                  to agent-launch.sh's `start`, which checks them (its header,
#                  START'S MODEL AND MODE; a mode that skips the permission
#                  checks is refused)
#
# ⌥W / (spaces.conf's `jump` table) runs `desk-new.sh --switch --client
# <client>`. The launch itself is agent-launch.sh's `start`, the one detached
# launch path (desk and the router share it). Prints the new window id.
# Exit 0 ok, 1 failed, 2 usage; with --client a failure is also said to that
# client through notify.sh (a key binding shows no stderr).
#
# Tests: DESK_DIR (in place of ~/desk), DESK_SPACE (in place of main),
# DESK_TMUX_BIN (in place of tmux).

set -uo pipefail

DESK_DIR="${DESK_DIR:-$HOME/desk}"
DESK_SPACE="${DESK_SPACE:-main}"
TMUX_BIN="${DESK_TMUX_BIN:-tmux}"
t() { "$TMUX_BIN" "$@"; }

usage() { echo "usage: desk-new.sh [--switch] [--client CLIENT] [--prompt-file F | --draft-file F] [--agent ID] [--model M] [--mode M]" >&2; exit 2; }

switch=0 client="" pfile="" agent=""
settings=()   # --model / --mode as given, an empty value too: `start` judges it
while (($#)); do
  case "$1" in
    --switch) switch=1; shift ;;
    --client|--prompt-file|--draft-file|--agent|--model|--mode)
      (($# >= 2)) || usage
      case "$1" in
        --model|--mode) settings+=("$1" "$2") ;;
        --client) client="$2" ;;
        --prompt-file) pfile="$2" ;;
        --draft-file) settings+=("$1" "$2") ;;
        --agent) agent="$2" ;;
      esac
      shift 2 ;;
    *) usage ;;
  esac
done

# say TEXT: "desk: TEXT" on stderr, and to CLIENT through notify.sh.
say() {
  echo "desk: $*" >&2
  [[ -n "$client" ]] || return 0
  local n
  local -a cmd
  n="$(t show -gqv @notify_sh 2>/dev/null)"
  [[ -n "$n" ]] || n="$HOME/.config/tmux/scripts/notify.sh"
  read -ra cmd <<<"$n"
  if [[ -x "${cmd[0]}" ]] || { ((${#cmd[@]} > 1)) && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
    "${cmd[@]}" -c "$client" -k error -- "desk: $*" >/dev/null 2>&1
  else
    t display-message -c "$client" -- "desk: $*" 2>/dev/null
  fi
  return 0
}

mkdir -p -- "$DESK_DIR" 2>/dev/null || { say "cannot make $DESK_DIR"; exit 1; }

# agent-launch.sh as the server knows it (@launch_sh, a command line: "bash
# /path" in tests), else the installed copy.
launch="$(t show -gqv @launch_sh 2>/dev/null)"
[[ -n "$launch" ]] || launch="$HOME/.config/tmux/scripts/agent-launch.sh"
read -ra launch_cmd <<<"$launch"

args=(start)
((switch)) && args+=(--switch)
[[ -n "$client" ]] && args+=(--client "$client")
[[ -n "$pfile" ]] && args+=(--prompt-file "$pfile")
[[ -n "$agent" ]] && args+=(--agent "$agent")
((${#settings[@]})) && args+=("${settings[@]}")
args+=(-- "$DESK_SPACE" "$DESK_DIR")

err="$(mktemp "${TMPDIR:-/tmp}/desk-new.XXXXXX")" || err=/dev/null
wid="$(LAUNCH_TMUX_BIN="$TMUX_BIN" "${launch_cmd[@]}" "${args[@]}" 2>"$err")"
rc=$?
msg="$( [[ "$err" == /dev/null ]] || cat -- "$err")"
[[ "$err" == /dev/null ]] || rm -f -- "$err"
if ((rc != 0)) || [[ "$wid" != @* ]]; then
  msg="${msg#agent-launch: start: }"
  say "${msg:-could not open a desk tab}"
  ((rc == 2)) && exit 2
  exit 1
fi
# A switch that failed after the tab opened: the tab is there, say why.
[[ -z "$msg" ]] || say "${msg#agent-launch: start: }"
# The idle-close timer (desk-sweep.sh): look at the desk within 10 minutes,
# so a desk tab's clock is running from its birth, and mark it born (Mack
# opened it: the 2 h rule, never the 24 h one for tabs nobody looked at).
# Quick: one tmux read, two small files. DESK_SWEEP_SH: tests.
sweep="${DESK_SWEEP_SH:-}"
if [[ -z "$sweep" ]]; then
  here="${BASH_SOURCE[0]%/*}"
  for sweep in "$here/desk-sweep.sh" "$here/executable_desk-sweep.sh" "$HOME/.config/tmux/scripts/desk-sweep.sh"; do
    [[ -f "$sweep" ]] && break
  done
fi
# Not a tab known to be unborn (no @agent_state after `start`'s birth): a
# hookless agent (--agent cursor) is a plain marked shell the sweep never
# closes. A window that cannot be read is armed, as always (display-message
# answers for another window when WID is gone: its id is checked).
if [[ -f "$sweep" && "$(t display-message -p -t "$wid" '#{window_id}:#{?@agent_state,1,0}' 2>/dev/null)" != "$wid:0" ]]; then
  bash "$sweep" arm --born "$wid" </dev/null >/dev/null 2>&1
fi
printf '%s\n' "$wid"
