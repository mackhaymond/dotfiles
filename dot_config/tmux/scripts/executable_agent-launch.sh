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
#                                           any agent with hooks from a desk
#                                           tab (pane in ~/desk) is
#                                           desk-new.sh --switch --agent ID,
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
#   agent-launch.sh default [TARGET]        the DEFAULT agent's id (below), as
#                                           TARGET (a pane) reads it; none: -g
#   agent-launch.sh go-default [--replace] CLIENT PANE
#                                           `go` with the default agent's
#                                           letter (⌘R / ⌘⌥R when the default
#                                           is not claude). --replace: then
#                                           close PANE's window, unless it is
#                                           a space's home (⌘⌥R: prefix C-k);
#                                           never through the desk
#   agent-launch.sh autostart ID [WORD]     "KIND<US>HARNESS<US>LINE": the
#                                           ZSH_AUTOSTART line that starts
#                                           agent ID, with the shell word WORD
#                                           (verbatim, e.g. "$(cmd)") as its
#                                           first prompt (the prompt column);
#                                           exit 1 for an agent with no hooks
#                                           or no prompt (space.sh ask-claude)
#   agent-launch.sh start [--switch] [--client CLIENT] [--prompt-file F | --draft-file F]
#                         [--agent ID] [--model M] [--mode M] SPACE DIR
#                                           THE DETACHED LAUNCH PATH (desk-new.sh,
#                                           later `route`): agent ID (default:
#                                           the DEFAULT agent) in a new tab at the END of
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
#                                           default server. A hookless agent
#                                           opens unborn (a harness-marked
#                                           shell, as `go`), and no prompt.
#                                           --model / --mode: START'S MODEL AND
#                                           MODE, below; refused (2) when ID
#                                           does not take them.
#
# START'S MODEL AND MODE (the phone app picks them, through its gateway, which
# looks for the two flags in the usage lines here and in desk-new.sh). --model
# goes to the agent's model flag (AGENT_ARGS), --mode to its permission-mode
# flag (START_MODES), each value one single-quoted word on the ZSH_AUTOSTART
# line. A model is letters, digits and . _ : / [ ] - (80 at most, a letter or
# digit first); a mode is one of the agent's row in START_MODES, spelled so. A
# mode that skips the permission checks (bypassPermissions, dontAsk,
# autopilot, ...) is in no row and always refused. Nothing opens on a refusal.
#
# START'S PROMPT is handed over by FILE, never on a tmux or shell command line
# and never pasted: F is copied (0600) to PROMPT_DIR (the caller may delete F
# as soon as start returns; copies older than 30 days are pruned), and the
# tab's ZSH_AUTOSTART is `claude -- "$(<'COPY')"`: zsh reads the text when the
# tab starts, so it is the session's first prompt (Mack's own words, a user
# turn, its title), carried only in the agent's argv. An empty or blank F: no
# prompt. An agent whose prompt column (AGENT_ARGS) is - is refused a prompt.
# START'S DRAFT (--draft-file F, claude only): F's text, one line of at most
# DRAFT_MAX bytes, is typed into the new tab the moment it exists, before any
# client can be on it: the first input claude reads, so it is in the box from
# its first frame, unsent, and what Mack types meanwhile lands after it (an
# appshot pasted once the box was up landed inside his words, 2026-12-23).
# Not claude's --prefill: it drops the prefill when anything was typed before
# its box was up. DRAFT_MAX: until claude reads it the text waits in the
# terminal's own line buffer (1024 bytes on macOS), which his words share.
# Its BIRTH: new-window -d does not make the new window the command list's
# target (checked on 3.7c: a bare `set -w` after it lands on the session's
# current window), so #{@agent_birth} is re-targeted: each `set -w`/`set -wF`
# in it gets `-t '@WID'`, the window id call 1's new-window printed, and a
# second tmux call runs it (`source-file -`: no run-shell -C, whose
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
# THE DEFAULT AGENT: the global tmux option @agent_default, an id of the
# table (claude, codex, ...), is what every "start the agent" path starts when
# none is named: ⌘R / ⌘⌥R (spaces.conf, tmux.conf: their in-tmux claude list
# while @agent_default_claude says so, else `go-default`), ⌘⇧R's picker and
# its ^N ask (space.sh), desk tabs (desk-new.sh, through `start`) and route.
# Unset or empty: claude, exactly as before. Resolved HERE only (default_id):
# an id with no row, no hooks (cursor, aider: nothing could be born or
# prompted) or not installed falls back to claude, with a word on stderr.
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

# START MODES, per id: the flag `start --mode` uses and the only values it
# takes. Never a value that skips the permission checks. No row: no --mode
# (codex has no one flag for it; grok has --permission-mode, but an
# always-approve in its own config is not overridden by it: it stays armed
# under plan and wins over auto, so a mode picked here would not restrict).
#   id        flag               values
START_MODES=(
  "claude     --permission-mode  manual acceptEdits plan auto"
  "abby       --permission-mode  manual acceptEdits plan auto"
  "agy        --mode             accept-edits plan auto"
  "copilot    --mode             interactive plan"
)

# HOOKLESS LAUNCH PROMPTS (`start --prompt-file`, so route --agent and
# desk-new --agent): how an agent with no hooks (AGENT_ARGS prompt -, which
# agent-spawn keeps refusing) still gets a desk tab's first prompt.
#   argv   on its command line after `--` (cursor-agent: its positional
#          prompt starts the interactive TUI with it)
#   type   no flag starts its TUI with a message (aider's --message runs it
#          headless and exits), so it is typed in once the agent is ready
#          (one line only: several would be submitted one by one, so a
#          multi-line prompt is refused before anything opens):
#          `type-when-ready` (below) waits for the agent in front, its screen
#          still for 2 s and its last line matching READY, then pastes the
#          text (bracketed) and presses Enter.
#   id       how    READY (an ERE on the last non-blank screen line)
HOOKLESS_PROMPT=(
  "cursor    argv   -"
  "aider     type   >[[:space:]]*$"
)

# hookless_prompt ID: "<how> <ready>" for ID, nothing (exit 1) when it has none.
hookless_prompt() {
  local r id how ready
  for r in "${HOOKLESS_PROMPT[@]}"; do
    read -r id how ready <<<"$r"
    [[ "$id" == "$1" ]] && { printf '%s %s' "$how" "$ready"; return 0; }
  done
  return 1
}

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

# ready ID: a cheap check that agent ID can work at all, never running it:
# codex needs its login (auth.json under ${CODEX_HOME:-~/.codex}). Agents with
# no such check: ready.
ready() {
  case "$1" in
    codex) [[ -f "${CODEX_HOME:-$DETECT_HOME/.codex}/auth.json" ]] ;;
    *) return 0 ;;
  esac
}

# default_id [TARGET]: the DEFAULT agent's id on stdout (the header's THE
# DEFAULT AGENT), never empty: claude when @agent_default is unset or empty,
# or names no row, a hookless one, one not installed or one not ready (logged
# out); those say so on stderr. TARGET (a pane, or `$SID:`): the option as a
# format there resolves it, pane → window → session → global, exactly as
# ⌘R's binding reads it; none: the global value only (`set -g`).
# Run it in $( ): row_by sets the R_* globals.
default_id() {
  local want
  if [[ -n "${1:-}" ]]; then
    want="$(t display-message -p -t "$1" '#{@agent_default}' 2>/dev/null)"
  else
    want="$(t show -gqv @agent_default 2>/dev/null)"
  fi
  default_from "$want"
}
# default_from WANT: default_id for an option value already read (`start`
# reads it with the rest of what it needs, in one tmux call).
default_from() {
  local want="${1//[[:space:]]/}"
  if [[ -z "$want" || "$want" == claude ]]; then printf 'claude\n'; return 0; fi
  if ! row_by 1 "$want"; then
    echo "agent-launch: @agent_default '$want' is no agent here; claude instead" >&2
  elif [[ "$R_KIND" == - ]]; then
    echo "agent-launch: @agent_default '$want' has no hooks; claude instead" >&2
  elif ! installed "$R_CMD"; then
    echo "agent-launch: @agent_default '$want' is not installed; claude instead" >&2
  elif ! ready "$R_ID"; then
    echo "agent-launch: @agent_default '$want' is not logged in; claude instead" >&2
  else
    printf '%s\n' "$R_ID"; return 0
  fi
  printf 'claude\n'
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
  local letter="${1:-}" client="${2:-}" pane="${3:-}" wid dir hidden pcwd new desk
  resolve "$letter" "$client" || return 0
  IFS="$US" read -r wid hidden pcwd desk dir <<<"$(t display-message -p -t "$pane" "#{window_id}${US}#{@space_hidden}${US}#{pane_current_path}${US}#{@desk_sh}${US}#{?@tab_dir,#{E:@tab_dir},#{pane_current_path}}" 2>/dev/null)"
  [[ "$wid" == @* ]] || { say "$client" warn "no tab to open beside"; return 0; }
  # A hidden session (@space_hidden: agents, stash, a popup's...) is no
  # space: no tab grows there (⌘R refuses the same, spaces.conf's prefix k;
  # the User27 binding refuses before the popup, this is the backstop).
  # Not for go-default (GO_DEFAULT): ⌘R / ⌘⌥R's own lists never refused
  # here (spaces.conf's k refuses before it runs; C-k and the spaces-off
  # keys never did), and go-default keeps their behaviour.
  ((GO_DEFAULT == 0)) && [[ "$hidden" == 1 ]] && { say "$client" warn "not a space · no new tab here"; return 0; }
  # Any agent with hooks from a DESK tab (its pane in ~/desk or under it, the
  # desk test; DESK_DIR in tests, as desk-new.sh's): a new desk tab of that
  # agent through desk-new.sh --agent (@desk_sh), exactly as ⌘R does there,
  # so it is born at the end of main and its desk-sweep timer armed. A
  # hookless one (cursor, aider: never born, nothing the sweep would close) opens beside, as
  # anywhere. Not for --replace (⌘⌥R): that one replaces THIS tab in place.
  local desk_dir="${DESK_DIR:-$HOME/desk}"
  local -a dcmd
  if ((GO_REPLACE == 0)) && [[ "$R_KIND" != - ]] && [[ "$pcwd" == "$desk_dir" || "$pcwd" == "$desk_dir"/* ]]; then
    [[ -n "$desk" ]] || desk="$HOME/.config/tmux/scripts/desk-new.sh"
    read -ra dcmd <<<"$desk"
    if [[ ! -x "${dcmd[0]}" && -f "${dcmd[0]}" ]]; then dcmd=(bash "${dcmd[@]}"); fi
    "${dcmd[@]}" --switch ${client:+--client "$client"} --agent "$R_ID" </dev/null >/dev/null 2>&1
    focus
    return 0
  fi
  [[ -d "$dir" ]] || dir="$HOME"
  new="$(open_window "$wid" "$dir")" || { say "$client" error "could not open $R_ID"; return 0; }
  [[ -n "$client" ]] && t switch-client -c "$client" -t "$new" 2>/dev/null
  # ⌘⌥R: the new tab takes this one's place; a space's home stays (as
  # spaces.conf's own C-k list: home only gets a tab beside it).
  if ((GO_REPLACE)) && [[ "$(t display-message -p -t "$wid" '#{@space_home}' 2>/dev/null)" != 1 ]]; then
    t kill-window -t "$wid" 2>/dev/null
  fi
  focus
}
GO_REPLACE=0 GO_DEFAULT=0

# go-default [--replace] CLIENT PANE: `go` with the DEFAULT agent's letter,
# @agent_default read at PANE as the key's binding reads it. A fallback
# (default_id's word on stderr) is said to CLIENT, then claude opens anyway.
cmd_go_default() {
  GO_DEFAULT=1
  [[ "${1:-}" == --replace ]] && { GO_REPLACE=1; shift; }
  local client="${1:-}" pane="${2:-}" id why
  why="$(mktemp "${TMPDIR:-/tmp}/agent-launch-default.XXXXXX" 2>/dev/null)" || why=/dev/null
  id="$(default_id "$pane" 2>"$why")"
  if [[ "$why" != /dev/null ]]; then
    [[ -s "$why" ]] && say "$client" warn "$(sed -n '1s/^agent-launch: //p' "$why")"
    rm -f -- "$why"
  fi
  row_by 1 "$id" || { say "$client" warn "no agent '$id'"; return 0; }
  cmd_go "$R_KEY" "$client" "$pane"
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
  # tmux opens no popup over one that is already up (or a menu), and says
  # nothing: the mark, removed by the popup's own command, tells the two apart.
  local mark
  mark="$(mktemp "${TMPDIR:-/tmp}/agent-launch-pick.XXXXXX" 2>/dev/null)" || mark=""
  [[ -z "$mark" ]] || cmd[${#cmd[@]}-1]="rm -f -- $(printf '%q' "$mark"); ${cmd[${#cmd[@]}-1]}"
  # Never a nonzero exit or a word on stdout/stderr: run-shell -b would show
  # it in the pane's view mode ("... returned 1"), e.g. when the picker
  # itself fails (no fzf, a failed ^N clone) or a popup is still up.
  t "${cmd[@]}" >/dev/null 2>&1
  if [[ -n "$mark" && -e "$mark" ]]; then
    sleep 0.1   # a client that left as it opened: its command may be just starting
    [[ -e "$mark" ]] && say "$client" warn "the space picker could not open for $R_ID (another popup or menu is up?)"
    rm -f -- "$mark"
  fi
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
  prompt_word "\"\$(<$(sq "$1"))\""
}

# prompt_word WORD: the same, with the shell word WORD (already quoted for
# the shell, put in verbatim) as the prompt.
prompt_word() {
  local pf mf arg="$1"
  read -r pf mf <<<"$(args_of "$R_ID")"
  case "$pf" in
    -) return 1 ;;
    --) printf '%s -- %s' "$R_CMD" "$arg" ;;
    pos) printf '%s %s' "$R_CMD" "$arg" ;;
    *) printf '%s %s %s' "$R_CMD" "$pf" "$arg" ;;
  esac
}

# autostart ID [WORD]: "KIND<US>HARNESS<US>LINE" for agent ID (the header's
# list). Only an agent with hooks (one a birth can take over); with WORD,
# only one that takes a launch prompt.
cmd_autostart() {
  local id="${1:-}" line
  row_by 1 "$id" || { echo "agent-launch: no agent '$id'" >&2; return 1; }
  [[ "$R_KIND" != - ]] || { echo "agent-launch: $id has no hooks" >&2; return 1; }
  if (($# >= 2)); then
    line="$(prompt_word "$2")" || { echo "agent-launch: $id takes no launch prompt" >&2; return 1; }
  else
    line="$R_CMD"
  fi
  printf '%s%s%s%s%s\n' "$R_KIND" "$US" "$R_HARNESS" "$US" "$line"
}

# model_args ID MODEL / mode_args ID MODE: " FLAG 'VALUE'" for agent ID's
# command line (START'S MODEL AND MODE), or the reason on stderr and exit 1.
# Quoted because zsh evals the line: a bare [1m] would be a glob.
model_args() {
  local LC_ALL=C mf   # C: [A-Za-z] is ASCII only
  read -r _ mf <<<"$(args_of "$1")"
  [[ "$mf" != - ]] || { start_err "$1 takes no --model"; return 1; }
  if [[ "$2" != [A-Za-z0-9]* || "$2" == *[!][A-Za-z0-9._:/-]* ]] || ((${#2} > 80)); then
    start_err "bad --model $(printf '%q' "$2") (letters, digits and . _ : / [ ] - only, 80 at most)"
    return 1
  fi
  printf ' %s %s' "$mf" "$(sq "$2")"
}
mode_args() {
  local LC_ALL=C r id flag vals v
  # Said on its own, whoever the agent is; the list below would refuse it too.
  case "$(printf '%s' "$2" | tr '[:upper:]' '[:lower:]' | tr -cd '[:alnum:]')" in
    *bypass*|*danger*|*skip*|*dontask*|*neverask*|*yolo*|*autopilot*|*fullaccess*|never)
      start_err "refused --mode $(printf '%q' "$2"): it skips the permission checks"
      return 1 ;;
  esac
  for r in "${START_MODES[@]}"; do
    read -r id flag vals <<<"$r"
    [[ "$id" == "$1" ]] || continue
    for v in $vals; do
      [[ "$2" == "$v" ]] && { printf ' %s %s' "$flag" "$(sq "$v")"; return 0; }
    done
    start_err "bad --mode $(printf '%q' "$2") ($1 takes: $vals)"
    return 1
  done
  start_err "$1 takes no --mode"
  return 1
}

# draft_text FILE: FILE's text when it can be START'S DRAFT for R_ID, else the
# reason on stderr and exit 1.
DRAFT_MAX=600
draft_text() {
  local text
  [[ "$R_ID" == claude ]] || { start_err "$R_ID takes no --draft-file"; return 1; }
  [[ -f "$1" && -r "$1" ]] || { start_err "cannot read draft file: $1"; return 1; }
  text="$(<"$1")"
  if (($(wc -c <"$1") > DRAFT_MAX)) || [[ -z "$text" || "$text" == *[[:cntrl:]]* ]]; then
    start_err "a draft is one line of text, $DRAFT_MAX bytes at most"
    return 1
  fi
  printf '%s' "$text"
}

cmd_start() {
  local switch=0 client="" pfile="" dfile="" draft="" agent="" model="" mode="" has_model=0 has_mode=0 extra
  while (($#)); do
    case "$1" in
      --switch) switch=1; shift ;;
      --detached) shift ;;   # the default; router.md's spelling
      --client|--prompt-file|--draft-file|--agent|--model|--mode)
        (($# >= 2)) || { start_err "$1 needs a value"; return 2; }
        case "$1" in
          --client) client="$2" ;;
          --prompt-file) pfile="$2" ;;
          --draft-file) dfile="$2" ;;
          --agent) agent="$2" ;;
          --model) model="$2" has_model=1 ;;
          --mode) mode="$2" has_mode=1 ;;
        esac
        shift 2 ;;
      --) shift; break ;;
      -*) start_err "unknown option $1"; return 2 ;;
      *) break ;;
    esac
  done
  (($# == 2)) && [[ -n "$1" && -n "$2" ]] || { start_err "usage: start [--switch] [--client CLIENT] [--prompt-file F | --draft-file F] [--agent ID] [--model M] [--mode M] SPACE DIR"; return 2; }
  local space="$1" dir="$2"
  [[ -z "$agent" ]] || row_by 1 "$agent" || { start_err "no agent '$agent'"; return 2; }

  # One read for all of it (a key is waiting on the switch below): the space,
  # @agent_default as it reads it, and the birth (last: it may hold anything).
  local q="$space" sid hid name want birth
  [[ "$q" == \$* ]] || q="=$q"
  IFS="$US" read -r sid hid name want birth <<<"$(t display-message -p -t "$q:" "#{session_id}${US}#{?#{||:#{==:#{@space_hidden},1},#{m:* #{session_name} *, #{@space_hidden_sessions} }},1,0}${US}#{session_name}${US}#{@agent_default}${US}#{@agent_birth}" 2>/dev/null)"
  [[ "$sid" == \$* ]] || { start_err "no space '$space'"; return 1; }
  [[ "$hid" != 1 ]] || { start_err "'$name' is not a space (hidden session)"; return 1; }

  # No --agent: the DEFAULT agent, as SPACE reads @agent_default (a fallback
  # says why on stderr, then goes on).
  [[ -n "$agent" ]] || agent="$(default_from "$want")"
  row_by 1 "$agent" || { start_err "no agent '$agent'"; return 2; }
  installed "$R_CMD" || { start_err "$agent not installed"; return 1; }
  # On R_CMD: every launch line below is built from it.
  if ((has_model)); then extra="$(model_args "$agent" "$model")" || return 2; R_CMD+="$extra"; fi
  if ((has_mode)); then extra="$(mode_args "$agent" "$mode")" || return 2; R_CMD+="$extra"; fi
  # Absolute, not symlink-resolved: the title rule compares it with $HOME/desk.
  dir="$(cd -- "$dir" 2>/dev/null && pwd)" || { start_err "not a directory: $2"; return 1; }

  # A hookless agent (cursor, aider: the table's notes) is not born an
  # agent: a shell tab marked with its harness, as `go` opens one (its line
  # unsets the mark when it exits). Its launch prompt goes the HOOKLESS
  # LAUNCH PROMPTS way: on its command line, or typed once it is ready.
  local auto="$R_CMD" kept typed="" ready=""
  local unmark='tmux set-option -uw -t "$TMUX_PANE" @agent_harness 2>/dev/null'
  [[ "$R_KIND" != - ]] || auto="{ $R_CMD; } always { $unmark; }"
  [[ -z "$pfile" || -z "$dfile" ]] || { start_err "one of --prompt-file, --draft-file"; return 2; }
  if [[ -n "$dfile" ]]; then draft="$(draft_text "$dfile")" || return 2; fi
  if [[ -n "$pfile" ]]; then
    [[ -f "$pfile" && -r "$pfile" ]] || { start_err "cannot read prompt file: $pfile"; return 1; }
    # grep: 0 some text, 1 blank (no prompt), anything else an error (never
    # read as "blank": that would drop the prompt silently).
    grep -q '[^[:space:]]' -- "$pfile" 2>/dev/null
    case $? in
      0)
        local hp how
        if [[ "$R_KIND" == - ]]; then
          hp="$(hookless_prompt "$agent")" || { start_err "$agent takes no launch prompt"; return 1; }
          read -r how ready <<<"$hp"
          # Typed in, a prompt of several lines would go in as several
          # prompts (aider submits each line it is given: no multi-line paste
          # without its { } block), so only a one-line prompt is typed.
          if [[ "$how" == type ]] && (($(grep -c '[^[:space:]]' -- "$pfile" 2>/dev/null || echo 2) > 1)); then
            start_err "$agent takes a one-line launch prompt only (typed in, each line would be sent on its own)"
            return 1
          fi
        fi
        kept="$(keep_prompt "$pfile")" || { start_err "cannot keep the prompt in $PROMPT_DIR"; return 1; }
        if [[ "$R_KIND" != - ]]; then
          auto="$(prompt_auto "$kept")" || { rm -f -- "$kept"; start_err "$agent takes no launch prompt"; return 1; }
        elif [[ "$how" == argv ]]; then
          auto="{ $R_CMD -- \"\$(<$(sq "$kept"))\"; } always { $unmark; }"
        else
          typed="$kept"
        fi
        ;;
      1) ;;
      *) start_err "cannot read prompt file: $pfile"; return 1 ;;
    esac
  fi

  # Call 1: the tab. Call 2 (below): its birth, aimed at its window ID. The
  # switch is last, so the client lands on a tab already born.
  local body="" wid
  [[ "$R_KIND" != - ]] || birth=""
  wid="$(t new-window -d -a -t "$sid:{end}" -c "$dir" -e "ZSH_AUTOSTART=$auto" -P -F '#{window_id}' 2>/dev/null)"
  wid="${wid%%$'\n'*}"
  [[ "$wid" == @* ]] || { start_err "could not open a tab in '$name'"; return 1; }
  # At once: its input before anyone's (START'S DRAFT). Lost: route pastes it.
  [[ -z "$draft" ]] || t send-keys -t "$wid" -l -- "$draft " 2>/dev/null || start_err "opened $wid, but its draft was not typed"
  if [[ -n "$birth" || "$R_HARNESS" != - ]]; then
    local tgt="'$wid'" berr
    if [[ -n "$birth" ]]; then
      birth="${birth//set -wF /set -wF -t $tgt }"
      birth="${birth//set -w /set -w -t $tgt }"
      body="$birth $R_KIND"$'\n'
    fi
    [[ "$R_HARNESS" == - ]] || body+="set-option -w -t $tgt @agent_harness $R_HARNESS"$'\n'
    # `-`: from stdin, no temp file. The switch is its own call, below: in one
    # with this, tmux's errors come back in any order, and whose is whose is lost.
    berr="$(printf '%s' "$body" | t source-file - 2>&1)" ||
      start_err "opened $wid, but its birth failed: ${berr:-?}"
  fi
  # A typed launch prompt: a detached helper waits for the agent, then types
  # it (it outlives this call; route returns at once, as for any launch).
  if [[ -n "$typed" ]]; then
    nohup bash "${BASH_SOURCE[0]}" type-when-ready ${client:+--client "$client"} "$wid" "$typed" "$ready" \
      </dev/null >/dev/null 2>&1 &
    disown 2>/dev/null || true
  fi
  if ((switch)); then
    t switch-client ${client:+-c "$client"} -t "$sid:$wid" 2>/dev/null || start_err "opened $wid, but could not switch ${client:-the client} to it"
    focus
  fi
  printf '%s\n' "$wid"
}

# type-when-ready [--client C] WID FILE [READY]: start's helper for a
# hookless agent with a typed launch prompt (HOOKLESS LAUNCH PROMPTS). Polls
# window WID every LAUNCH_TYPE_POLL_S (0.5) for up to LAUNCH_TYPE_WAIT_S (90):
# once a non-shell holds its pane's foreground, the screen has not changed
# for LAUNCH_TYPE_STILL (4) polls in a row and its last non-blank line matches
# READY (an ERE; - or empty: any), FILE is pasted there bracketed and Enter
# pressed, and FILE is removed. The window gone: gives up silently. Never
# ready in time: a warn toast, FILE kept (its path in the toast). Exit 0
# typed, 1 not.
cmd_type_when_ready() {
  local client=""
  [[ "${1:-}" == --client ]] && { client="${2:-}"; shift 2; }
  local wid="${1:-}" file="${2:-}" ready="${3:-}"
  [[ "$wid" == @* && -f "$file" ]] || { echo "agent-launch: type-when-ready: usage: type-when-ready [--client C] WID FILE [READY]" >&2; return 2; }
  [[ "$ready" == - ]] && ready=""
  local wait="${LAUNCH_TYPE_WAIT_S:-90}" poll="${LAUNCH_TYPE_POLL_S:-0.5}" need="${LAUNCH_TYPE_STILL:-4}"
  local start=$SECONDS prev="" still=0 info pane cmd snap last buf
  while ((SECONDS - start < ${wait%.*})); do
    info="$(t display-message -p -t "$wid" "#{pane_id}${US}#{pane_current_command}" 2>/dev/null)" || return 1
    IFS="$US" read -r pane cmd <<<"$info"
    [[ "$pane" == %* ]] || return 1
    case "$cmd" in
      zsh|-zsh|bash|-bash|sh|-sh|fish|login|"") prev=""; still=0 ;;
      *)
        snap="$(t capture-pane -p -t "$pane" 2>/dev/null)" || return 1
        if [[ -n "$prev" && "$snap" == "$prev" ]]; then still=$((still + 1)); else still=0; fi
        prev="$snap"
        if ((still >= need)); then
          last="$(printf '%s\n' "$snap" | grep -v '^[[:space:]]*$' | tail -n 1)"
          if [[ -z "$ready" ]] || printf '%s\n' "$last" | grep -Eq -- "$ready"; then
            buf="agentlaunch-$$"
            # Its one line, without the blank lines or spaces around it.
            local text
            text="$(<"$file")"
            text="${text#"${text%%[![:space:]]*}"}"
            text="${text%"${text##*[![:space:]]}"}"
            printf '%s' "$text" | t load-buffer -b "$buf" - 2>/dev/null || return 1
            t paste-buffer -p -d -b "$buf" -t "$pane" 2>/dev/null || { t delete-buffer -b "$buf" 2>/dev/null; return 1; }
            sleep 0.3
            t send-keys -t "$pane" Enter 2>/dev/null
            rm -f -- "$file"
            return 0
          fi
        fi
        ;;
    esac
    sleep "$poll"
  done
  say "$client" warn "the agent in $wid was not ready in ${wait}s: its first prompt was not typed (kept in $file)"
  return 1
}

[[ -n "${TMUX:-}${LAUNCH_TMUX_BIN:-}" ]] || [[ "${1:-}" == list || "${1:-}" == table || "${1:-}" == start || "${1:-}" == default || "${1:-}" == autostart || "${1:-}" == type-when-ready ]] || {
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
  go-default) shift; cmd_go_default "$@"; exit 0 ;;
  pick) shift; cmd_pick "$@"; exit 0 ;;
  open) shift; cmd_open "$@" ;;
  default) shift; default_id "${1:-}" ;;
  autostart) shift; cmd_autostart "$@" ;;
  start) shift; cmd_start "$@" ;;
  type-when-ready) shift; cmd_type_when_ready "$@" ;;
  *)
    echo "usage: agent-launch.sh refresh | list | table | default [TARGET] | go LETTER CLIENT PANE | go-default [--replace] CLIENT PANE | pick [--print] [--after PID] LETTER CLIENT PANE | open ID TARGET DIR | autostart ID [WORD] | start [--switch] [--client CLIENT] [--prompt-file F | --draft-file F] [--agent ID] [--model M] [--mode M] SPACE DIR | type-when-ready [--client C] WID FILE [READY]" >&2
    exit 2
    ;;
esac
