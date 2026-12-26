#!/bin/sh
# Claude Code gate against unattended usage burn.
# Usage: agent-gate.sh pre-tool|prompt|wake-hold|scheduled [looks]
#
# wake-hold: the DarkWake hold (1.) ONLY, then exit 0 with nothing on
#    stdout. Codex's PreToolUse registers this mode (~/.codex/hooks.json,
#    dot_codex/modify_hooks.json.tmpl, timeout 86400): Codex awaits a
#    PreToolUse hook before the tool runs, so the hold pauses it the same
#    way; an empty stdout is Codex's "no decision", and a timeout or any
#    failure lets the tool run (the default on_failure). The weekly reserve
#    (2.) is Claude's account check and never runs for Codex. The registered
#    command skips this script within 10 s of an awake check (its zsh
#    fast path, GATE in that template), so pmset runs rarely.
#
# 1. DarkWake hold (pre-tool only). With the lid closed macOS DarkWakes every
#    few minutes for ~9 s; agents mid-task re-sent their whole ~450k-token
#    context on each one (2026-10-11: 29% of a week in 15 awake minutes).
#    While the system lacks the Graphics capability (DarkWake), wait here
#    instead: the agent sleeps with the Mac and resumes on a real wake.
#    Not every DarkWake is a nap: with the lid shut and a hold on, the Mac can
#    drop to DarkWake and stay there, up and online, all night (2026-12-16: a
#    call lit the screen, and an agent sat in this loop from 00:09 to 10:59).
#    So a DarkWake that is being held up (held_up) does not wait.
# 2. Weekly reserve. Stop work on the main account at RESERVE_PCT weekly so the
#    rest stays usable from the phone. `touch ~/.claude/reserve-override`
#    bypasses it until the next weekly reset.
# 3. Paused hold (prompt only). While the pause key holds (paused.json and
#    holding both there: agent-pause.py's holding()), a prompt the SCHEDULER sends (a cron, a /loop or ScheduleWakeup
#    wake-up: scheduled(), below) is stopped before it costs anything and kept in
#    held/; `agent-pause.py` hands it to the agent once Mack resumes or voids
#    (docs/agent-pause.md, "Scheduled runs and snoozes wait"). 2026-12-26: a
#    daily run fired in a lid-shut DarkWake of a paused night.
#
# Fails OPEN: any unreadable input lets Claude run. Never SIGSTOPs anything.
PAUSE_DIR=${AGENT_PAUSE_STATE_DIR:-$HOME/.local/state/agent-pause}
holding() {
	# With text in it: a pause with nobody working, which saves no set.
	[ -n "${TMUX_PANE:-}" ] && { [ -s "$PAUSE_DIR/holding" ] ||
		{ [ -e "$PAUSE_DIR/holding" ] && [ -e "$PAUSE_DIR/paused.json" ]; }; }
}

# Did the scheduler send this prompt ($payload)? The hook's `source` would say
# (schedule_wakeup | loop_wakeup), but 2.1.358 leaves it out of the payload.
# What every version does (89 of 89 fires, 2.1.318-2.1.358) is write a
# scheduled_task_fire record to the transcript ~10 ms earlier, with the
# prompt's first 200 characters (UTF-16 units; all of a shorter one): a fresh
# one that is this prompt, or a full 200 that it starts with, is it. The record is on disk ~10 ms after we start (measured), later on a busy
# Mac: $1 = how many looks, 0.15 s apart.
scheduled() {
	case $payload in
	# A quote inside the prompt's own text is escaped, so it can't fake this.
	*'"source":"schedule_wakeup"'* | *'"source":"loop_wakeup"'* | \
		*'"source": "schedule_wakeup"'* | *'"source": "loop_wakeup"'*) return 0 ;;
	esac
	tp=$(printf '%s\n' "$payload" | jq -r '.transcript_path // empty' 2>/dev/null)
	[ -n "$tp" ] || return 1
	n=0
	while [ $n -lt "$1" ]; do
		[ ! -f "$tp" ] || { printf '%s\n' "$payload" && tail -n 40 "$tp"; } 2>/dev/null | jq -Rne '
			(input | fromjson | .prompt // "") as $p
			| [inputs | fromjson? | select(type == "object" and .subtype == "scheduled_task_fire")
			   | select((.timestamp | sub("[.][0-9]+Z$"; "Z") | fromdateiso8601) > now - 60)
			   | .prompt // "" | . as $f | select($f != "")
			   | select($p == $f or (([$f | explode[] | if . > 65535 then 2 else 1 end] | add) >= 200
			                         and ($p | startswith($f | rtrimstr("\ufffd")))))]
			| length > 0' >/dev/null 2>&1 && return 0
		n=$((n + 1))
		[ $n -ge "$1" ] || sleep 0.15
	done
	return 1
}

# For the tab hook, which runs beside this one: exit 0 = the scheduler sent
# this prompt, not Mack. While a pause holds, `prompt` is then blocking it.
if [ "${1:-}" = scheduled ]; then
	payload=$(cat 2>/dev/null)
	scheduled "${2:-1}"
	exit
fi

if [ "${1:-}" = prompt ] && holding; then
	payload=$(cat 2>/dev/null)
	# With nobody working the pause may be on while Mack still types.
	looks=10
	[ ! -s "$PAUSE_DIR/holding" ] || looks=3
	if scheduled $looks; then
		# Line 1 "<epoch> <pane>", then the payload. Written whole, then named.
		held=$PAUSE_DIR/held/$(date +%s).$$
		if mkdir -p "$PAUSE_DIR/held" 2>/dev/null &&
			(umask 077 && printf '%s %s\n%s\n' "$(date +%s)" "$TMUX_PANE" "$payload" >"$held.tmp") 2>/dev/null &&
			mv "$held.tmp" "$held.held" 2>/dev/null; then
			# Resumed in between: the release may have looked already. Whoever
			# takes the file runs it: we do (rm worked) or the release did.
			if [ -e "$PAUSE_DIR/holding" ] || ! rm "$held.held" 2>/dev/null; then
				printf '{"decision":"block","reason":"Agents are paused: this scheduled run is held and starts when Mack resumes."}\n'
				exit 0
			fi
		fi
	fi
else
	cat >/dev/null 2>&1
fi

MAIN=mackhaymond@gmail.com
RESERVE_PCT=90
LIVE=$HOME/.cache/codexbar-tmux/claude-live.json
OVERRIDE=$HOME/.claude/reserve-override

dark_wake() {
	caps=$(pmset -g systemstate 2>/dev/null) || return 1
	case $caps in *"System Capabilities"*) ;; *) return 1 ;; esac
	case $caps in *Graphics*) return 1 ;; esac
	return 0
}

# Is something keeping the Mac up through this DarkWake? Either sleep is off
# outright (SleepDisabled: Awake's lid protection, Amphetamine's Power
# Protect), on any power source, or Awake or a `caffeinate -s` holds
# PreventSystemSleep on AC. On battery macOS ignores that assertion (it stays
# listed while the Mac naps), so there it counts for nothing. Only those two
# holders: system ones take it for seconds at a time. Unreadable: not held up.
held_up() {
	pmset -g 2>/dev/null | grep -Eq '^[[:space:]]*SleepDisabled[[:space:]]+1[[:space:]]*$' && return 0
	pmset -g batt 2>/dev/null | grep -q "drawing from 'AC Power'" || return 1
	pmset -g assertions 2>/dev/null | grep -Eq '^[[:space:]]*pid [0-9]+\((Awake|caffeinate)\):.* PreventSystemSleep named:'
}

case ${1:-} in
pre-tool | wake-hold)
	while dark_wake && ! held_up; do sleep "${AGENT_GATE_POLL_S:-5}"; done
	;;
esac
[ "${1:-}" != wake-hold ] || exit 0

acct=$(plutil -extract oauthAccount.emailAddress raw -o - "${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json" 2>/dev/null) || exit 0
[ "$acct" = "$MAIN" ] || exit 0
live_acct=$(plutil -extract account raw -o - "$LIVE" 2>/dev/null) || exit 0
[ "${live_acct%%/*}" = "$MAIN" ] || exit 0
used=$(plutil -extract seven_day.used raw -o - "$LIVE" 2>/dev/null) || exit 0
resets=$(plutil -extract seven_day.resets_at raw -o - "$LIVE" 2>/dev/null) || exit 0
used=${used%%.*}
case $used$resets in '' | *[!0-9]*) exit 0 ;; esac
[ "$(date +%s)" -lt "$resets" ] || exit 0
[ "$used" -ge "$RESERVE_PCT" ] || exit 0
if [ -f "$OVERRIDE" ] && [ "$(stat -f %m "$OVERRIDE")" -ge $((resets - 604800)) ]; then
	exit 0
fi

# 4. An agent-spawn CHILD stopped by the reserve (2026-11-25): nobody is
#    watching its tab, so say why on the tab itself - `failed` with the
#    reason, which agent-spawn wait reports and the parent's ask surfaces
#    (docs/agent-tab-indicator.md §8). Only a child: its window has the raw
#    link @agent_parent, or its @agent_spawn_id is this env's AGENT_SPAWN_ID
#    (an orphaned child keeps its spawn id). Fail-open: no tmux, no pane, any
#    error - the block below still stands.
#    The indicator's own hook for this same UserPromptSubmit / PreToolUse
#    runs in PARALLEL and writes `running` (and the blocked prompt's
#    @agent_turn_start), which can land after the mark. So the mark is
#    re-asserted once, 2 s later, by a detached tmux job (it outlives this
#    hook): only if the tab still reads `running` and its @agent_turn_start
#    is no later than this block (+1 s), i.e. no real turn has started since.
mark_child_failed() {
	[ -n "${TMUX_PANE:-}" ] || return 0
	command -v tmux >/dev/null 2>&1 || return 0
	row=$(tmux display-message -p -t "$TMUX_PANE" '#{window_id}	#{@agent_parent}	#{@agent_spawn_id}	#{socket_path}' 2>/dev/null) || return 0
	win=${row%%	*}
	rest=${row#*	}
	parent=${rest%%	*}
	rest=${rest#*	}
	spawn=${rest%%	*}
	sock=${rest#*	}
	case $win in @[0-9]*) ;; *) return 0 ;; esac
	if [ -z "$parent" ]; then
		[ -n "${AGENT_SPAWN_ID:-}" ] && [ "$spawn" = "$AGENT_SPAWN_ID" ] || return 0
	fi
	now=$(date +%s)
	tmux set-option -w -t "$win" @agent_state failed \; \
		set-option -w -t "$win" @agent_detail 'weekly reserve' \; \
		set-option -w -t "$win" @agent_since "$now failed" 2>/dev/null || true
	# The re-assert. No '#' in it (run-shell expands formats) and an explicit
	# socket (a job may not inherit $TMUX); a quote in the path: skip it.
	case $sock in /*) ;; *) return 0 ;; esac
	case $sock in *"'"*) return 0 ;; esac
	tm="tmux -S '$sock'"
	tmux run-shell -b -t "$TMUX_PANE" "sleep 2; s=\$($tm show-options -wqv -t $win @agent_state); t=\$($tm show-options -wqv -t $win @agent_turn_start); t=\${t%%[!0-9]*}; [ \"\$s\" = running ] && [ \"\${t:-0}\" -le $((now + 1)) ] && $tm set-option -w -t $win @agent_state failed \\; set-option -w -t $win @agent_detail 'weekly reserve' \\; set-option -w -t $win @agent_since '$now failed'; true" 2>/dev/null || true
}
mark_child_failed

printf '{"continue":false,"stopReason":"Weekly reserve: %s is at %s%% (reserve starts at %s%%). touch ~/.claude/reserve-override to keep going until the reset."}\n' \
	"$MAIN" "$used" "$RESERVE_PCT"
