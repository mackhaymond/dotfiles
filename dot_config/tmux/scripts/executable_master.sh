#!/usr/bin/env bash
# master.sh: Mack's one permanent "master" agent tab (docs/master.md).
#
# A lean Claude Code session that knows about all his other agents. It looks
# things up, acts on his tabs through his gateway ("its hands", below), and hands
# work to other tabs.
# It lives alone in the hidden tmux session `master`, in one window named
# "master" that carries @agent_master 1.
#
#   master.sh go CLIENT   show it on CLIENT, creating or resuming it if it is
#                         missing; when CLIENT is on it already, back to the
#                         tab he came from (nav.sh's history, which a visit
#                         here never touches). ⌥W ⌥W
#   master.sh show CLIENT the same, but CLIENT on it already stays there (the
#                         sidebar's row: a double click must not undo itself)
#   master.sh ensure      create or resume it in the background, move nobody
#                         (tmux.conf's post-restore hook)
#   master.sh window      print its window id, or exit 1
#   master.sh command     print the claude command line it would run
#   internal: run (the window's own process), make (create it, under the lock),
#             started (claude's SessionStart hook), and its hands: shim, prompt,
#             report, permit
#
# What it may not read is master-guard.sh's, and its shell master-shell.sh's.
#
# Needs $TMUX, like space.sh: a plain `tmux` outside one would reach the
# default server, whichever the caller meant. From outside, use
# `tmux run-shell`.
#
# STATE: ~/.local/state/tmux-master/
#   session        the conversation's id; the SessionStart hook keeps it
#                  current (a /clear in the tab is a new one)
#   started        touched by that hook: how `run` tells a claude that came up
#                  from one that did not
#   settings.json  what claude is given: master/settings.json plus Mack's look
#                  (theme, vim mode, ...), his denials and what he has told auto
#                  mode, taken from ~/.claude/settings.json at each launch
#   voice.md       with VOICE, what it is told besides master/instructions.md
#   create.lock    one creation at a time: the kernel's lock (lockf), so a holder
#                  that dies leaves nothing behind
#   log            launches and failed resumes
#
# THE PROCESS. The window runs `master.sh run` itself, not a zsh that starts
# claude: faster, and there is no shell to be left at. claude is its child, in
# a process group of its own (set -m), so tmux and `ps` see `claude` in front.
# claude quit (/exit, ⌃C ⌃C) comes straight back on the same conversation, as
# a home shell does; one that dies within QUICK s waits for Enter instead. No
# key ends `run` itself: the session would go with it, and his client too.

set -uo pipefail

MODEL=claude-sonnet-5-6
EFFORT=low
# The built-in tools. settings.json's PreToolUse hook holds the MCP ones, and all
# of it again for subagents.
TOOLS=Read,Grep,Glob,Agent,WebSearch,WebFetch

# 1: what he says to his phone comes in here too, as a channel event (docs/master.md,
# "His voice"). The window has to be made anew after a change: its loop has read this.
VOICE="${MASTER_VOICE:-1}"

SESS=master
DIR="${MASTER_DIR:-$HOME/master}"
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/tmux-master"
QUICK=10
# The gateway's side of its hands: shim.ts and hook.ts. Only here, for the hooks and mcp.json alike.
HANDS="${MASTER_HANDS:-$HOME/code/projects/mobile/gateway/src/master}"
NEW=3   # s. ⌥W ⌥W again this soon after the tab was made is impatience, not "back"

SELF="${BASH_SOURCE[0]}"
HERE="$(cd "$(dirname "$SELF")" && pwd)"
SELF="$HERE/${SELF##*/}"
PATH="$PATH:$HOME/.local/bin:/opt/homebrew/bin:$HOME/.bun/bin"   # a server started bare still finds claude, jq and bun
FILES="$(cd "$HERE/../master" 2>/dev/null && pwd)" || FILES="$HERE/../master"

usage() { sed -n '9,22s/^# \{0,1\}//p' "$SELF" >&2; exit 2; }
log() { mkdir -p "$STATE" && printf '%s %s\n' "$(date '+%F %T')" "$*" >>"$STATE/log"; }

# sibling NAME: a script beside this one, deployed or in the chezmoi source.
sibling() {
  local f
  for f in "$HERE/$1" "$HERE/executable_$1"; do
    [[ -f "$f" ]] && { printf '%s' "$f"; return 0; }
  done
  return 1
}

say() {  # CLIENT TEXT
  local n
  n="$(sibling notify.sh)" && zsh -f "$n" ${1:+-c "$1"} -k warn -- "$2"
  return 0
}

focus() { command -v notifyutil >/dev/null 2>&1 && notifyutil -p com.mackhaymond.tmux.focus >/dev/null 2>&1; return 0; }

find_window() {
  local w
  w="$(tmux list-windows -t "=$SESS:" -F '#{?#{@agent_master},#{window_id},}' 2>/dev/null | grep -m1 '^@')"
  [[ -n "$w" ]] && printf '%s\n' "$w"
}

# create: the tab, in one tmux command list, so nothing ever draws it as a
# plain shell or a visible space. Born an agent, as every claude tab is
# (agent-birth.conf's options, each aimed at the window: with -d the new one is
# not the list's target). No progress and no goal estimates are asked of it.
create() {
  local run wid now
  now="$(date +%s)"
  local -a mk
  mkdir -p "$DIR" || return 1
  printf -v run 'exec bash %q run' "$SELF"
  if tmux has-session -t "=$SESS" 2>/dev/null; then
    mk=(new-window -t "=$SESS:" -n "$SESS" -c "$DIR")
  else
    mk=(new-session -d -s "$SESS" -n "$SESS" -c "$DIR")
  fi
  wid="$(tmux "${mk[@]}" -P -F '#{window_id}' "$run" \
    \; set-option -t "=$SESS:" @space_hidden 1 \
    \; set-option -t "=$SESS:" detach-on-destroy off \
    \; set-option -w -t "=$SESS:" @agent_state idle \
    \; set-option -w -t "=$SESS:" @agent_born "$now" \
    \; set-option -w -t "=$SESS:" @agent_since "$now idle" \
    \; set-option -w -t "=$SESS:" @agent_kind claude \
    \; set-option -w -t "=$SESS:" @agent_master 1 \
    \; set-option -w -t "=$SESS:" @master_new "$now" \
    \; set-option -w -t "=$SESS:" @agent_summary "$SESS" \
    \; set-option -w -t "=$SESS:" @agent_progress_auto 0 \
    \; set-option -w -t "=$SESS:" @agent_estimates 0 \
    \; set-option -w -t "=$SESS:" automatic-rename off \
    \; set-option -w -t "=$SESS:" allow-rename off 2>/dev/null)"
  [[ "${wid%%$'\n'*}" == @* ]]
}

# ensure: CREATED is set when this call made it.
ensure() {
  CREATED=
  find_window >/dev/null && return 0
  mkdir -p "$STATE" || return 1
  CREATED="$(/usr/bin/lockf -k -s -t 5 "$STATE/create.lock" bash "$SELF" make)"
}
cmd_make() { find_window >/dev/null || { create && echo 1; }; }

# on_his_server: the default one, as assistant-restore.sh's guard (and its
# opt-in for tests). A test server that restores his real snapshot by accident
# must not resume his master a second time.
on_his_server() {
  local sock
  sock="$(/bin/realpath -q "$(tmux display-message -p '#{socket_path}' 2>/dev/null)")" || return 1
  [[ "$sock" == "/private/tmp/tmux-$UID/default" || "$sock" == "$(/bin/realpath -q "${RESURRECT_SAVE_ALLOW_SOCKET:-/nowhere}")" ]]
}

# is_new: made, or first shown by the press that made it, less than NEW s ago.
is_new() {
  local at
  at="$(tmux display-message -p -t "=$SESS:" '#{@master_new}' 2>/dev/null)"
  [[ "$at" =~ ^[0-9]+$ ]] && (($(date +%s) - at < NEW))
}

cmd_go() {  # CLIENT [stay]
  local client="${1:-}" stay="${2:-}" on nav s
  [[ -n "$client" ]] || usage
  on="$(tmux list-clients -F '#{client_name} #{session_name}' 2>/dev/null | awk -v c="$client" '$1 == c { print $2; exit }')"
  [[ -n "$on" ]] || { echo "master.sh: no client $client" >&2; return 1; }
  if [[ "$on" == "$SESS" ]]; then
    [[ -n "$stay" ]] || is_new && return 0
    nav="$(sibling nav.sh)" && bash "$nav" last "$client" --quiet && { focus; return 0; }
    # Nowhere on record (he attached straight onto it): main, else any space.
    s="$(tmux list-sessions -F '#{?#{@space_hidden},,#{?#{==:#{session_name},main},0,1} #{session_id}}' 2>/dev/null | sort | awk 'NF == 2 { print $2; exit }')"
    [[ -n "$s" ]] && tmux switch-client -c "$client" -t "$s:"
    focus
    return 0
  fi
  if ! ensure; then
    say "$client" "master: the tab could not be started"
    return 1
  fi
  # One command list: a second press never finds him here and the time not set.
  tmux switch-client -c "$client" -t "=$SESS:" \
    ${CREATED:+\; set-option -w -t "=$SESS:" @master_new "$(date +%s)"}
  focus
}

# ── the claude inside ───────────────────────────────────────────────────────

# His look, his denials and what he has told auto mode, with ours. Read live, so
# that what he closes to every agent (a path, a tool) is closed here too, and auto
# mode judges this shell as it does theirs: --setting-sources "" drops his settings
# whole.
write_settings() {
  local mine="$FILES/settings.json" his="$HOME/.claude/settings.json" tmp="$STATE/settings.json.$$" voice=/dev/null
  mkdir -p "$STATE"
  [[ -r "$his" ]] || his=/dev/null
  ((VOICE)) && voice="$FILES/voice-settings.json"
  jq -n --slurpfile m "$mine" --slurpfile h "$his" --slurpfile v "$voice" '
    ($h[0] // {}) as $h | ($v[0] // {}) as $v
    | ($m[0] * $v | .permissions.allow = $m[0].permissions.allow + [$v.permissions.allow[]?]) as $m
    | ($h | with_entries(select(.key | IN("theme", "tui", "editorMode", "syntaxHighlightingDisabled")))) + $m
    | .env = (($h.env // {} | with_entries(select(.key == "CLAUDE_CODE_TMUX_TRUECOLOR"))) + ($m.env // {}))
    | .permissions.deny = ($m.permissions.deny + [$h.permissions.deny[]?] | unique)
    | ($h.autoMode | objects // {}) as $his
    | .autoMode = $his + ($m.autoMode | with_entries(($his[.key] | arrays // []) as $rules | .value = $rules + (.value - $rules)))
  ' >"$tmp" && mv "$tmp" "$STATE/settings.json" || { rm -f "$tmp"; return 1; }
}

# write_told: what it is told with VOICE: the page, how his voice comes in, and the
# gateway's own rules for it, which have their one source there. When it gives none
# (slow after a reboot, or not there) the last ones it gave. 1: there never were any.
write_told() {
  local rules last="$STATE/voice-rules"
  if rules="$(within 2 bun "$HANDS/voice-rules.ts" 2>/dev/null </dev/null)" && [[ -n "$rules" ]]; then
    printf '%s\n' "$rules" >"$last.$$" && mv "$last.$$" "$last"
  else
    log "no voice rules from $HANDS"
    rules="$(cat "$last" 2>/dev/null)" && [[ -n "$rules" ]] || return 1
  fi
  { cat "$FILES/instructions.md" "$FILES/voice.md" && printf '\n%s\n' "$rules"; } >"$STATE/voice.md"
}

# claude_args: ARGS, everything but which conversation.
claude_args() {
  local told="$FILES/instructions.md"
  local -a mcp=(--strict-mcp-config --mcp-config "$FILES/mcp.json")
  if ((VOICE)); then
    told="$STATE/voice.md"
    # A strict claude takes no channel. What else could come in then is closed in
    # voice-settings.json.
    mcp=(--mcp-config "$FILES/mcp.json" "$FILES/voice-mcp.json" --channels=plugin:tmux-channel@tmux-mcp)
  fi
  ARGS=(--model "$MODEL" --effort "$EFFORT" --name "$SESS"
    --setting-sources "" --settings "$STATE/settings.json"
    "${mcp[@]}" --no-chrome
    --tools "$TOOLS" --permission-mode auto      # a resumed conversation has the mode it had, whatever the settings say
    --append-system-prompt-file "$told" --system-prompt-snapshot off)
}

saved_sid() {
  local s
  s="$(cat "$STATE/session" 2>/dev/null)"
  [[ "$s" =~ ^[0-9a-f-]{36}$ ]] && printf '%s' "$s"
}

# which_conversation [new]: CONV, --resume when the saved one has a transcript,
# else a new one under a fresh id (a session nobody ever prompted leaves none).
which_conversation() {
  local sid
  sid="$(saved_sid)"
  if [[ -z "${1:-}" && -n "$sid" ]] && compgen -G "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects/*/$sid.jsonl" >/dev/null; then
    CONV=(--resume "$sid")
  else
    sid="$(uuidgen | tr 'A-F' 'a-f')"
    CONV=(--session-id "$sid")
  fi
}

# claude_here: claude in front, as a job (set -m, around it alone: every other
# child would try for the terminal too). ⌃Z suspends it and there is no shell
# here to `fg` from, so it comes straight back. In functions, not in cmd_run's
# loop: bash leaves the loop a job is stopped in.
claude_here() {
  local rc
  set -m
  claude "${ARGS[@]}" "${CONV[@]}"
  fg_again $?
  rc=$?
  set +m
  [[ -t 0 ]] && stty sane   # one that was killed leaves raw mode, in which Enter is no newline
  return $rc
}
fg_again() {  # RC
  [[ -n "$(jobs -s)" ]] || return "$1"
  fg %% >/dev/null
  fg_again $?
}

# enter: wait for Enter. ⌃C and ⌃D are no answer; a terminal that is gone is.
enter() {
  until read -r _; do [[ -t 0 ]] || exit 1; sleep 0.1; done
}

cmd_run() {
  local began rc fresh= asked=$VOICE
  trap : INT QUIT     # not '': claude would inherit that
  mkdir -p "$DIR" "$STATE" && cd "$DIR" || exit 1
  # No "trust this folder?" here (claude-trust's header), and claude runs an
  # MCP server's headersHelper only in a trusted folder.
  command -v claude-trust >/dev/null 2>&1 && claude-trust "$DIR" >/dev/null 2>&1
  export MASTER_SCRIPTS="$HERE"   # where settings.json's hooks find these scripts
  while :; do
    # Without the rules for it, his voice stays out of this start: with no channel
    # the gateway has its own process answer him.
    VOICE=$asked
    ((VOICE)) && { write_told || VOICE=0; }
    if ! write_settings; then
      printf 'master: no settings for claude: %s or ~/.claude/settings.json cannot be read (the line above says which).\nEnter tries again.\n' "$FILES/settings.json"
      enter
      continue
    fi
    claude_args
    which_conversation $fresh
    fresh=
    rm -f "$STATE/started"
    log "start ${CONV[*]}"
    began=$SECONDS
    claude_here
    rc=$?
    # claude itself said no (1..125) before its SessionStart: perhaps the
    # transcript is no good, so a new conversation once. The saved id stays
    # until that one is really up (`started`): when claude refuses every start,
    # the conversation is fine and is tried again.
    if [[ "${CONV[0]}" == --resume && ! -e "$STATE/started" ]] && ((rc > 0 && rc < 126)); then
      log "resume of ${CONV[1]} failed (exit $rc): starting a new conversation"
      cp -f "$STATE/session" "$STATE/session.failed" 2>/dev/null
      fresh=new
      continue
    fi
    if ((SECONDS - began < QUICK)); then
      log "claude ended after $((SECONDS - began)) s (exit $rc)"
      printf '\nmaster: claude ended (exit %s). Enter starts it again.\n' "$rc"
      enter
    fi
  done
}

# started (SessionStart hook, the event on stdin): this is the conversation to
# come back to. The label again too: a claude that ended took it with it.
cmd_started() {
  local sid
  sid="$(jq -r '.session_id // empty' 2>/dev/null)"
  [[ "$sid" =~ ^[0-9a-f-]{36}$ ]] || exit 0
  mkdir -p "$STATE"
  printf '%s\n' "$sid" >"$STATE/session.$$" && mv "$STATE/session.$$" "$STATE/session"
  : >"$STATE/started"
  [[ -n "${TMUX_PANE:-}" ]] && tmux set-option -w -t "$TMUX_PANE" @agent_summary "$SESS" 2>/dev/null
  exit 0
}

# ── its hands ───────────────────────────────────────────────────────────────
# The gateway alone decides whether the tab may act, by what these hooks tell
# it. Without it (or bun, or its files) a prompt goes through as ever and a call
# is refused.

# within SECONDS COMMAND...: for so long at most. (macOS has no `timeout`. The
# alarm outlives the exec.)
within() { /usr/bin/perl -MTime::HiRes=alarm -e 'alarm shift; exec @ARGV; exit 127' "$@"; }

# hook_ts SECONDS: the gateway's hook, the event on stdin. It has a longer limit
# of its own, and he waits for this one.
hook_ts() { within "$1" bun "$HANDS/hook.ts"; }

# prompt (UserPromptSubmit): the gateway first, because the indicator takes away
# the marks by which it sees that another agent wrote this. What both have to say
# to the model is made one answer: claude reads no more than one.
# What he spoke (exit 3) goes on at once, because he waits: the gateway has seen all
# it needs, and of that prompt the indicator has nothing to say. It marks the row beside.
cmd_prompt() {
  local event said rc out="$STATE/said.$$"
  event="$(cat)"
  said="$(hook_ts 0.5 <<<"$event" 2>/dev/null)"
  rc=$?
  if ((VOICE && rc == 3)); then
    AGENT_TAB_SPOKEN=1 bash "$HERE/agent-tab-indicator.sh" running claude <<<"$event" >/dev/null 2>&1 &
    exit 0
  fi
  ((rc == 0)) || said=
  # To a file: a child that the indicator leaves behind would hold a pipe open.
  mkdir -p "$STATE"
  bash "$HERE/agent-tab-indicator.sh" running claude <<<"$event" >"$out"
  [[ -n "$said" ]] && printf '%s\n' "$said" >>"$out"
  jq -cs '.[0] * {hookSpecificOutput: {additionalContext: map(.hookSpecificOutput.additionalContext) | join("\n\n")}}' "$out" 2>/dev/null || cat "$out"
  rm -f "$out"
  exit 0
}

# report: the turn or the session began or ended. Nothing waits for an answer.
cmd_report() { hook_ts 0.5 >/dev/null 2>&1; exit 0; }

# permit (PreToolUse of the hands, and by master-shell.sh of the shell): exit 2, and no
# other, refuses a call, so whatever goes wrong here must end in it. A subagent is
# refused here already. (With VOICE he waits for each call: no jq for an event without
# that name anywhere. A quote in a text has a backslash before it, so none can hide it
# or pass for it.)
cmd_permit() {
  local event why
  event="$(cat)"
  ((VOICE)) && [[ "$event" == '{'* && "$event" != *'"agent_id"'* ]] || jq -e '.agent_id == null' <<<"$event" >/dev/null 2>&1 || { echo "master: a subagent only looks things up. Nothing was done." >&2; exit 2; }
  why="$(hook_ts 2 <<<"$event" 2>&1 >/dev/null)" && exit 0
  (($? == 2)) && [[ -n "$why" ]] || why="master: the gateway on this Mac could not be asked. Nothing was done."
  echo "$why" >&2
  exit 2
}

cmd_command() {
  claude_args
  which_conversation
  printf 'claude'
  printf ' %q' "${ARGS[@]}" "${CONV[@]}"
  printf '\n'
}

mode="${1:-}"
(($#)) && shift
case "$mode" in
  started) cmd_started ;;
  command) cmd_command ;;
  shim) exec bun "$HANDS/shim.ts" "$@" ;;   # the MCP servers in master/mcp.json and voice-mcp.json
  prompt | report | permit) "cmd_$mode" ;;
  go | show | ensure | make | window | run)
    [[ -n "${TMUX:-}" ]] || { echo "master.sh: not inside tmux" >&2; exit 1; }
    case "$mode" in
      go) cmd_go "${1:-}" ;;
      show) cmd_go "${1:-}" stay ;;
      ensure) on_his_server && ensure ;;
      make) cmd_make ;;
      window) find_window ;;
      run) cmd_run ;;
    esac ;;
  *) usage ;;
esac
