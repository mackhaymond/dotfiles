#!/usr/bin/env bash
# agent-launch.sh — ⌘E / ⌘⇧E: any installed coding agent in a new tab. Both
# open the launcher popup (`agent-ui launch`, spaces.conf: one row per
# installed agent, claude first and preselected; ⏎ or a letter picks); the
# popup hands every launch to this script, so what each agent is lives in ONE
# place: the AGENTS table below. Claude stays primary (⌘R too).
#
#   agent-launch.sh refresh                 record the installed set in the
#                                           global @launch_agents and its size
#                                           in @launch_count (config load;
#                                           every miss keeps it current)
#   agent-launch.sh list                    the installed rows: id letter command
#   agent-launch.sh table                   every row with its launch columns:
#                                           id letter command kind harness
#                                           prompt model installed(1|0)
#                                           (agent-spawn's harness table)
#   agent-launch.sh go LETTER CLIENT PANE   that agent in a new tab after PANE's
#                                           window, in PANE's folder (⌘E's
#                                           popup: ⏎ / a letter, as ⌘R);
#                                           refused, with a toast, in a hidden
#                                           session (@space_hidden), as ⌘R is;
#                                           claude from a desk tab (pane in
#                                           ~/desk) is desk-new.sh --switch,
#                                           as ⌘R there
#   agent-launch.sh pick [--print] [--after PID] LETTER CLIENT PANE
#                                           the same agent, ⌘⇧R's space picker
#                                           first (⌘⇧E's popup: space.sh
#                                           pick-tab agent, SPACE_LAUNCH=<id>:
#                                           the spaces, a typed folder, ^N).
#                                           --after: wait for PID (the
#                                           launcher, whose popup must close
#                                           before another can open). --print:
#                                           the display-popup argv, nothing
#                                           opened
#   agent-launch.sh open ID TARGET DIR      new-window -a -t TARGET -c DIR for
#                                           agent ID, born the agent's way;
#                                           prints the new window id (space.sh
#                                           new-tab calls this for SPACE_LAUNCH)
#   agent-launch.sh start [--switch] [--client CLIENT] [--prompt-file F]
#                         [--agent ID] SPACE DIR
#                                           THE DETACHED LAUNCH PATH (desk-new.sh,
#                                           later `route`): agent ID (default
#                                           claude) in a new tab at the END of
#                                           space SPACE (a name or $id; never a
#                                           hidden session), cwd DIR, in the
#                                           BACKGROUND: new-window -d, so no
#                                           client and not even SPACE's current
#                                           window moves. --switch: then switch
#                                           CLIENT (default: tmux's current
#                                           client) to it. Prints the new window
#                                           id. Exit 0 ok, 1 failed (said on
#                                           stderr), 2 usage. Works outside
#                                           tmux too (the notch): then the
#                                           default server.
#
# START'S PROMPT is handed over by FILE, never on a tmux or shell command line
# and never pasted: F is copied (0600) to PROMPT_DIR (the caller may delete F
# as soon as start returns; copies older than 30 days are pruned), and the
# tab's ZSH_AUTOSTART is `claude -- "$(<'COPY')"`: zsh reads the text when the
# tab starts, so it is the session's first prompt (Mack's own words, a user
# turn, its title), carried only in the agent's argv. An empty or blank F: no
# prompt. An agent whose prompt column (AGENT_ARGS) is - is refused a prompt.
# Its BIRTH: new-window -d does not make the new window the command list's
# target (checked on 3.7c: a bare `set -w` after it lands on the session's
# current window), so #{@agent_birth} is re-targeted: each `set -w`/`set -wF`
# in it gets `-t '@WID'`, the window id call 1's new-window printed, and a
# second tmux call runs it (`source-file` of a temp file: no run-shell -C, whose
# format pass would expand the birth's formats against the wrong window). Two
# calls, not one: `-t '$SID:{end}'` in the same list looked atomic, but
# source-file WAITs, so another client's new-window at the end of the space
# could slip in and take the birth (review, 2026-12-04); a window id can't be
# raced. Between the two calls the tab is a plain shell for a few ms.
#
# THE TABLE. One row per agent: id, its ⌘E letter (fixed, so muscle memory
# holds; a free letter is a new row), the command ZSH_AUTOSTART runs (.zshrc
# evals it in the tab's interactive zsh, so quitting it leaves a prompt, as a
# ⌘R tab), the @agent_kind it is born with, and its @agent_harness (the
# sidebar's logo, agent-ui model.rs HARNESSES; - for none).
#   kind set:  an agent the hooks know (claude, codex, opencode, grok, agy,
#              copilot; abby is claude on its own config dir). Born an agent
#              exactly as ⌘R's claude: `#{@agent_birth} KIND` in the
#              new-window's own command list (agent-birth.conf), so the
#              watcher and hooks take over. (agy is Google's Antigravity CLI,
#              which replaced the Gemini CLI.)
#   kind -:    no hooks (cursor-agent, aider). NOT born an
#              agent: the watcher knows no such process (AGENT_PAT), so a
#              birth would show an idle "New Session" agent for the 30 s
#              BIRTH GRACE and then collect it back into a shell. The tab is
#              a shell from the start (its row in the sidebar, its letter),
#              with @agent_harness set to the agent's id, which no GC touches
#              on a window with no agent state; the command unsets it again
#              when the agent exits, so the shell left behind is a plain one.
# AGENT_ARGS (below the table) is how agent-spawn (~/.local/bin) hands each
# agent a first prompt and a model; ⌘E uses neither:
#   prompt:  --        `CMD -- PROMPT` (the prompt after end-of-options)
#            pos       `CMD PROMPT` (abby: its wrapper passes argv to claude)
#            -i | --prompt   `CMD -i PROMPT`: that flag's value, the TUI
#                      with a first message (never -p: headless, which the
#                      hooks drop)
#            -         takes no prompt (hookless: agent-spawn refuses it)
#   model:   the flag that picks a model (--model | -m), - for none.
# Ollama is not a coding agent: not listed.
#
# INSTALLED means `command -v` finds the command's binary in tmux's PATH
# (tmux.conf.tmpl) plus the per-user dirs a login shell adds and tmux's PATH
# lacks (~/.grok/bin: grok's installer; the rest are already there). A pyenv
# shim (aider) counts as installed. Tests set LAUNCH_PATH (in place of tmux's
# PATH) and LAUNCH_HOME (in place of $HOME, for those dirs); only the check
# uses them.
#
# @launch_agents: "LETTER:ID:COMMAND ..." in table order, the installed ones
# only (`c:claude:claude a:abby:abby ... u:cursor:cursor-agent`), the popup's
# rows (agent-ui launch.rs parse_agents). @launch_count: how many, the
# popup's height (spaces.conf's User27 / User28). Each written only when it
# changed.
#
# Messages go to the client that pressed the key through notify.sh
# (@notify_sh; tests point it at a stand-in): `launch: agy not installed`
# (an agent gone since the last refresh: the popup still listed it),
# `launch: nothing on b`.

set -uo pipefail

TMUX_BIN="${LAUNCH_TMUX_BIN:-tmux}"
t() { "$TMUX_BIN" "$@"; }
US=$'\x1f'

AGENTS=(
  # id        letter  command        kind      harness
  "claude     c       claude         claude    -"
  "abby       a       abby           claude    abby"
  "codex      x       codex          codex     -"
  "opencode   o       opencode       opencode  -"
  "grok       g       grok           grok      -"
  "agy        y       agy            agy       -"
  "cursor     u       cursor-agent   -         cursor"
  "copilot    p       copilot        copilot   -"
  "aider      d       aider          -         aider"
)

# LAUNCH ARGS, per id (agent-spawn's `table` columns): how a first prompt and
# a model reach the agent. Its own table so the AGENTS rows keep their shape.
#   id        prompt    model
AGENT_ARGS=(
  "claude     --        --model"
  "abby       pos       --model"
  "codex      --        -m"
  "opencode   --prompt  -m"
  "grok       --        -m"
  "agy        -i        --model"
  "cursor     -         -"
  "copilot    -i        --model"
  "aider      -         -"
)

# args_of ID: "<prompt> <model>" for ID, "- -" when it has no row.
args_of() {
  local r id pf mf
  for r in "${AGENT_ARGS[@]}"; do
    read -r id pf mf <<<"$r"
    [[ "$id" == "$1" ]] && { printf '%s %s' "$pf" "$mf"; return 0; }
  done
  printf -- '- -'
}

DETECT_HOME="${LAUNCH_HOME:-$HOME}"
DETECT_PATH="${LAUNCH_PATH:-$PATH}:$DETECT_HOME/.grok/bin:$DETECT_HOME/.local/bin:$DETECT_HOME/.pyenv/shims:$DETECT_HOME/.bun/bin:$DETECT_HOME/.cargo/bin"

# row_by FIELD VALUE: the row whose FIELD (1 id, 2 letter) is VALUE, split into
# R_ID R_KEY R_CMD R_KIND R_HARNESS. Fails when there is none.
row_by() {
  local f="$1" v="$2" r id key cmd kind harness
  for r in "${AGENTS[@]}"; do
    read -r id key cmd kind harness <<<"$r"
    if { [[ "$f" == 1 && "$id" == "$v" ]] || [[ "$f" == 2 && "$key" == "$v" ]]; }; then
      R_ID="$id" R_KEY="$key" R_CMD="$cmd" R_KIND="$kind" R_HARNESS="$harness"
      return 0
    fi
  done
  return 1
}

installed() {
  local PATH="$DETECT_PATH"
  command -v "${1%% *}" >/dev/null 2>&1
}

# The installed set as @launch_agents spells it.
installed_set() {
  local r id key cmd kind harness out=""
  for r in "${AGENTS[@]}"; do
    read -r id key cmd kind harness <<<"$r"
    installed "$cmd" && out+="${out:+ }$key:$id:$cmd"
  done
  printf '%s' "$out"
}

cmd_refresh() {
  local now was n=0
  local -a words=()
  now="$(installed_set)"
  [[ -n "$now" ]] && read -ra words <<<"$now"
  n=${#words[@]}
  was="$(t show -gqv @launch_agents 2>/dev/null)"
  [[ "$now" == "$was" ]] || t set -g @launch_agents "$now" 2>/dev/null
  was="$(t show -gqv @launch_count 2>/dev/null)"
  [[ "$n" == "$was" ]] || t set -g @launch_count "$n" 2>/dev/null
  return 0
}

# table: every row (installed or not) with its launch columns, for agent-spawn
# (~/.local/bin), which starts a child agent with a first prompt and needs no
# fifth copy of this table: "id letter command kind harness prompt model
# installed(1|0)", one per line, in table order.
cmd_table() {
  local r id key cmd kind harness pflag mflag
  for r in "${AGENTS[@]}"; do
    read -r id key cmd kind harness <<<"$r"
    read -r pflag mflag <<<"$(args_of "$id")"
    if installed "$cmd"; then r=1; else r=0; fi
    printf '%s %s %s %s %s %s %s %s\n' "$id" "$key" "$cmd" "$kind" "$harness" "$pflag" "$mflag" "$r"
  done
  return 0
}

cmd_list() {
  local r id key cmd kind harness
  for r in "${AGENTS[@]}"; do
    read -r id key cmd kind harness <<<"$r"
    installed "$cmd" && printf '%s %s %s\n' "$id" "$key" "$cmd"
  done
  return 0
}

# say CLIENT KIND TEXT: "launch: TEXT" to CLIENT, through notify.sh.
say() {
  local client="$1" kind="$2" n
  local -a cmd
  shift 2
  # A command line, as tmux runs it ("zsh -f /path" in tests).
  n="$(t show -gqv @notify_sh 2>/dev/null)"
  [[ -n "$n" ]] || n="$HOME/.config/tmux/scripts/notify.sh"
  read -ra cmd <<<"$n"
  if [[ -x "${cmd[0]}" ]] || { ((${#cmd[@]} > 1)) && command -v "${cmd[0]}" >/dev/null 2>&1; }; then
    "${cmd[@]}" ${client:+-c "$client"} -k "$kind" -- "launch: $*"
  else
    t display-message ${client:+-c "$client"} -- "launch: $*" 2>/dev/null
  fi
  return 0
}

focus() { command -v notifyutil >/dev/null 2>&1 && notifyutil -p com.mackhaymond.tmux.focus >/dev/null 2>&1; return 0; }

# resolve LETTER CLIENT: the row for LETTER, installed, else say why and fail.
resolve() {
  local letter="$1" client="$2"
  if ! row_by 2 "$letter"; then
    say "$client" warn "nothing on $letter"
    return 1
  fi
  if ! installed "$R_CMD"; then
    say "$client" warn "$R_ID not installed"
    cmd_refresh
    return 1
  fi
  return 0
}

# open_window TARGET DIR: agent R_* in a new window after TARGET, at DIR; the
# new window id on stdout. One tmux call: the birth (or the hookless harness
# mark) rides the new-window's own command list, which makes the new window
# its target, so the tab is never drawn as anything else first.
open_window() {
  local target="$1" dir="$2" auto="$R_CMD"
  local -a cmd=(new-window -a -t "$target" -c "$dir" -P -F '#{window_id}')
  if [[ "$R_KIND" == - ]]; then
    auto="{ $R_CMD; } always { tmux set-option -uw -t \"\$TMUX_PANE\" @agent_harness 2>/dev/null; }"
    cmd+=(-e "ZSH_AUTOSTART=$auto" ";" set-option -w @agent_harness "$R_HARNESS")
  else
    cmd+=(-e "ZSH_AUTOSTART=$auto" ";" run-shell -C "#{?@agent_birth,#{@agent_birth} $R_KIND,}")
    [[ "$R_HARNESS" != - ]] && cmd+=(";" set-option -w @agent_harness "$R_HARNESS")
  fi
  local wid
  wid="$(t "${cmd[@]}" 2>/dev/null)"
  wid="${wid%%$'\n'*}"
  [[ "$wid" == @* ]] || return 1
  printf '%s\n' "$wid"
}

cmd_go() {
  local letter="${1:-}" client="${2:-}" pane="${3:-}" wid dir hidden pcwd new
  resolve "$letter" "$client" || return 0
  IFS="$US" read -r wid hidden pcwd dir <<<"$(t display-message -p -t "$pane" "#{window_id}${US}#{@space_hidden}${US}#{pane_current_path}${US}#{?@tab_dir,#{E:@tab_dir},#{pane_current_path}}" 2>/dev/null)"
  [[ "$wid" == @* ]] || { say "$client" warn "no tab to open beside"; return 0; }
  # A hidden session (@space_hidden: agents, stash, a popup's...) is no
  # space: no tab grows there (⌘R refuses the same, spaces.conf's prefix k;
  # the User27 binding refuses before the popup, this is the backstop).
  [[ "$hidden" == 1 ]] && { say "$client" warn "not a space · no new tab here"; return 0; }
  # Claude from a DESK tab (its pane in ~/desk or under it, the desk test;
  # DESK_DIR in tests, as desk-new.sh's): a new desk tab through
  # desk-new.sh (@desk_sh), exactly as ⌘R does there.
  local desk_dir="${DESK_DIR:-$HOME/desk}" desk
  local -a dcmd
  if [[ "$R_ID" == claude ]] && [[ "$pcwd" == "$desk_dir" || "$pcwd" == "$desk_dir"/* ]]; then
    desk="$(t show -gqv @desk_sh 2>/dev/null)"
    [[ -n "$desk" ]] || desk="$HOME/.config/tmux/scripts/desk-new.sh"
    read -ra dcmd <<<"$desk"
    if [[ ! -x "${dcmd[0]}" && -f "${dcmd[0]}" ]]; then dcmd=(bash "${dcmd[@]}"); fi
    "${dcmd[@]}" --switch ${client:+--client "$client"} </dev/null >/dev/null 2>&1
    focus
    return 0
  fi
  [[ -d "$dir" ]] || dir="$HOME"
  new="$(open_window "$wid" "$dir")" || { say "$client" error "could not open $R_ID"; return 0; }
  [[ -n "$client" ]] && t switch-client -c "$client" -t "$new" 2>/dev/null
  focus
}

# wait_gone PID: until PID has exited (at most 3 s), then a beat for tmux to
# close the popup it ran in (agent-ui diff's --after, the same numbers).
wait_gone() {
  local pid="$1" n=0
  [[ "$pid" =~ ^[0-9]+$ ]] || return 0
  while kill -0 "$pid" 2>/dev/null && ((n++ < 150)); do sleep 0.02; done
  sleep 0.06
}

# pick: ⌘⇧E's agent, then ⌘⇧R's own picker (spaces.conf's prefix K popup,
# plus SPACE_LAUNCH): space.sh new-tab hands any agent but claude back to
# `open`, so its birth stays this script's.
cmd_pick() {
  local dry=0 after=""
  while (($#)); do
    case "$1" in
      --print) dry=1; shift ;;
      --after) after="${2:-}"; shift; (($#)) && shift ;;
      *) break ;;
    esac
  done
  local letter="${1:-}" client="${2:-}" pane="${3:-}" spaces tty space_sh
  resolve "$letter" "$client" || return 0
  IFS="$US" read -r spaces tty space_sh <<<"$(t display-message -p ${client:+-c "$client"} "#{@spaces}${US}#{client_tty}${US}#{@space_sh}" 2>/dev/null)"
  if [[ "$spaces" != on ]]; then
    say "$client" warn "picking a space needs spaces on"
    return 0
  fi
  [[ -n "$space_sh" ]] || space_sh="$HOME/.config/tmux/scripts/space.sh"
  local -a cmd=(display-popup ${client:+-c "$client"} ${pane:+-t "$pane"} -E -w 80% -h 70%
    -x '#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}' -d '#{pane_current_path}'
    -e "SPACE_LAUNCH=$R_ID"
    "$space_sh pick-tab agent $(printf '%q' "${tty:-$client}")")
  ((dry)) && { printf '%s\n' "${cmd[@]}"; return 0; }
  [[ -n "$after" ]] && wait_gone "$after"
  # Never a nonzero exit or a word on stdout/stderr: run-shell -b would show
  # it in the pane's view mode ("... returned 1"), e.g. when the picker
  # itself fails (no fzf, a failed ^N clone) or a popup is still up.
  t "${cmd[@]}" >/dev/null 2>&1
  return 0
}

cmd_open() {
  local id="${1:-}" target="${2:-}" dir="${3:-$HOME}"
  row_by 1 "$id" || { echo "agent-launch: no agent '$id'" >&2; return 1; }
  open_window "$target" "$dir"
}

# ── start: the detached launch path ────────────────────────────────────────
PROMPT_DIR="${LAUNCH_PROMPT_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/agent-launch/prompts}"

# sq WORD: WORD single-quoted for a shell (or tmux) command line.
sq() { local s="${1//\'/\'\\\'\'}"; printf "'%s'" "$s"; }

start_err() { echo "agent-launch: start: $*" >&2; }

# keep_prompt FILE: a private copy of FILE in PROMPT_DIR; its path on stdout.
keep_prompt() {
  local dst
  (umask 077 && mkdir -p "$PROMPT_DIR") || return 1
  find "$PROMPT_DIR" -type f -mtime +30 -delete 2>/dev/null
  dst="$(umask 077 && mktemp "$PROMPT_DIR/$(date +%Y%m%d-%H%M%S)-XXXXXX")" || return 1
  cat -- "$1" >"$dst" || { rm -f -- "$dst"; return 1; }
  printf '%s' "$dst"
}

# prompt_auto PATH: the ZSH_AUTOSTART line that starts R_* with the text of
# PATH as its first prompt (AGENT_ARGS's prompt column). Fails for an agent
# that takes none.
prompt_auto() {
  local pf mf arg
  read -r pf mf <<<"$(args_of "$R_ID")"
  arg="\"\$(<$(sq "$1"))\""
  case "$pf" in
    -) return 1 ;;
    --) printf '%s -- %s' "$R_CMD" "$arg" ;;
    pos) printf '%s %s' "$R_CMD" "$arg" ;;
    *) printf '%s %s %s' "$R_CMD" "$pf" "$arg" ;;
  esac
}

cmd_start() {
  local switch=0 client="" pfile="" agent=claude
  while (($#)); do
    case "$1" in
      --switch) switch=1; shift ;;
      --detached) shift ;;   # the default; router.md's spelling
      --client|--prompt-file|--agent)
        (($# >= 2)) || { start_err "$1 needs a value"; return 2; }
        case "$1" in
          --client) client="$2" ;;
          --prompt-file) pfile="$2" ;;
          --agent) agent="$2" ;;
        esac
        shift 2 ;;
      --) shift; break ;;
      -*) start_err "unknown option $1"; return 2 ;;
      *) break ;;
    esac
  done
  (($# == 2)) && [[ -n "$1" && -n "$2" ]] || { start_err "usage: start [--switch] [--client CLIENT] [--prompt-file F] [--agent ID] SPACE DIR"; return 2; }
  local space="$1" dir="$2"
  row_by 1 "$agent" || { start_err "no agent '$agent'"; return 2; }
  # A hookless agent is not born an agent (the table's notes): not this path.
  [[ "$R_KIND" != - ]] || { start_err "$agent has no hooks"; return 1; }
  installed "$R_CMD" || { start_err "$agent not installed"; return 1; }
  # Absolute, not symlink-resolved: the title rule compares it with $HOME/desk.
  dir="$(cd -- "$dir" 2>/dev/null && pwd)" || { start_err "not a directory: $2"; return 1; }

  local q="$space" sid hid name
  [[ "$q" == \$* ]] || q="=$q"
  IFS="$US" read -r sid hid name <<<"$(t display-message -p -t "$q:" "#{session_id}${US}#{?#{||:#{==:#{@space_hidden},1},#{m:* #{session_name} *, #{@space_hidden_sessions} }},1,0}${US}#{session_name}" 2>/dev/null)"
  [[ "$sid" == \$* ]] || { start_err "no space '$space'"; return 1; }
  [[ "$hid" != 1 ]] || { start_err "'$name' is not a space (hidden session)"; return 1; }

  local auto="$R_CMD" kept
  if [[ -n "$pfile" ]]; then
    [[ -f "$pfile" && -r "$pfile" ]] || { start_err "cannot read prompt file: $pfile"; return 1; }
    # grep: 0 some text, 1 blank (no prompt), anything else an error (never
    # read as "blank": that would drop the prompt silently).
    grep -q '[^[:space:]]' -- "$pfile" 2>/dev/null
    case $? in
      0)
        kept="$(keep_prompt "$pfile")" || { start_err "cannot keep the prompt in $PROMPT_DIR"; return 1; }
        auto="$(prompt_auto "$kept")" || { rm -f -- "$kept"; start_err "$agent takes no launch prompt"; return 1; }
        ;;
      1) ;;
      *) start_err "cannot read prompt file: $pfile"; return 1 ;;
    esac
  fi

  # Call 1: the tab. Call 2 (below): its birth, aimed at its window ID.
  local birth bf wid
  birth="$(t show -gqv @agent_birth 2>/dev/null)"
  wid="$(t new-window -d -a -t "$sid:{end}" -c "$dir" -e "ZSH_AUTOSTART=$auto" -P -F '#{window_id}' 2>/dev/null)"
  wid="${wid%%$'\n'*}"
  [[ "$wid" == @* ]] || { start_err "could not open a tab in '$name'"; return 1; }
  if [[ -n "$birth" || "$R_HARNESS" != - ]]; then
    local tgt="'$wid'" berr
    if bf="$(mktemp "${TMPDIR:-/tmp}/agent-launch-birth.XXXXXX")"; then
      {
        if [[ -n "$birth" ]]; then
          birth="${birth//set -wF /set -wF -t $tgt }"
          birth="${birth//set -w /set -w -t $tgt }"
          printf '%s %s\n' "$birth" "$R_KIND"
        fi
        [[ "$R_HARNESS" == - ]] || printf 'set-option -w -t %s @agent_harness %s\n' "$tgt" "$R_HARNESS"
      } >"$bf"
      berr="$(t source-file "$bf" 2>&1)" || start_err "opened $wid, but its birth failed: ${berr:-?}"
      rm -f -- "$bf"
    else
      start_err "opened $wid, but no temp file for its birth"
    fi
  fi
  if ((switch)); then
    t switch-client ${client:+-c "$client"} -t "$sid:$wid" 2>/dev/null || start_err "opened $wid, but could not switch ${client:-the client} to it"
    focus
  fi
  printf '%s\n' "$wid"
}

[[ -n "${TMUX:-}${LAUNCH_TMUX_BIN:-}" ]] || [[ "${1:-}" == list || "${1:-}" == table || "${1:-}" == start ]] || {
  echo "agent-launch: not inside tmux" >&2
  exit 1
}

# refresh, go and pick are what tmux's run-shell runs: they always exit 0
# (run-shell -b shows a nonzero exit in the pane's view mode).
case "${1:-}" in
  refresh) cmd_refresh; exit 0 ;;
  list) cmd_list ;;
  table) cmd_table ;;
  go) shift; cmd_go "$@"; exit 0 ;;
  pick) shift; cmd_pick "$@"; exit 0 ;;
  open) shift; cmd_open "$@" ;;
  start) shift; cmd_start "$@" ;;
  *)
    echo "usage: agent-launch.sh refresh | list | table | go LETTER CLIENT PANE | pick [--print] [--after PID] LETTER CLIENT PANE | open ID TARGET DIR | start [--switch] [--client CLIENT] [--prompt-file F] [--agent ID] SPACE DIR" >&2
    exit 2
    ;;
esac
