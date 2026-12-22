#!/usr/bin/env bash
# Claude Code PermissionRequest hook: lets a question (AskUserQuestion) or a plan (ExitPlanMode) be
# answered from the phone while the dialog on the Mac stays live. First answer wins.
# Contract, files and the settings entry: README.md, "agent-question.sh".
#
# FAILS OPEN: on anything unexpected it prints nothing and exits 0, and Claude behaves as without it.
# It never touches tmux, the screen or a key. Never in `claude -p`, a subagent, or outside a tmux pane.
#
# One tick: `[ -d ]`, a read at the transcript's end, `[ -e ]`, `kill -0`, a `read -t` that sleeps. All
# builtins: no fork while it waits.
exec 2>/dev/null
SECONDS=0
umask 077

dir='' # this request's spool directory; '' = nothing to clean up
finish() {
	[ -z "$dir" ] || rm -rf -- "$dir"
	exit 0
}
trap finish TERM INT HUP # Esc at the Mac
trap '' PIPE

input=$(cat)
case $input in *'"AskUserQuestion"'* | *'"ExitPlanMode"'*) ;; *) exit 0 ;; esac
case ${TMUX_PANE:-} in %[0-9]*) ;; *) exit 0 ;; esac
command -v jq >/dev/null || exit 0

state=${XDG_STATE_HOME:-}
if [ -z "$state" ]; then
	[ -n "${HOME:-}" ] || exit 0
	state=$HOME/.local/state
fi
root=$state/agent-question

wait_s=${AGENT_QUESTION_WAIT:-570} # below the hook timeout (600 s): it ends by itself, and cleans up
case $wait_s in '' | *[!0-9]*) wait_s=570 ;; esac
tick=0.3
[ "${BASH_VERSINFO[0]}" -ge 4 ] || tick=1 # macOS's own bash 3.2 has no fractions

if [ -n "${SRANDOM:-}" ]; then
	printf -v id '%08x%08x' "$SRANDOM" "$SRANDOM"
else
	id=$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')
fi
[ "${#id}" = 16 ] || exit 0

# The Claude that runs this hook: the first claude above, past any `sh -c` (its binary may be named by its
# version). Only one in the foreground of a terminal: what an agent's shell starts has none.
claude='' pid=$PPID
for _ in 1 2 3 4 5 6; do
	read -r _ parent pgid tpgid tty name <<<"$(ps -o pid=,ppid=,pgid=,tpgid=,tty=,ucomm= -p "$pid")"
	case ${name##*/} in
	claude | [0-9]*.[0-9]*.[0-9]*)
		[ "$tty" != '??' ] && [ "$pgid" = "$tpgid" ] && claude=$pid
		break
		;;
	esac
	case $parent in '' | 0 | 1 | *[!0-9]*) break ;; esac
	pid=$parent
done
[ -n "$claude" ] || exit 0
# Claude's own word: an interactive session (not `claude -p`), and in this very pane ("main:@8.%15"; a
# `claude -p` in an agent's shell inherits $TMUX_PANE).
jq -e --arg pane ".$TMUX_PANE" '.kind == "interactive" and (.tmux | type == "string" and endswith($pane))' \
	"${CLAUDE_CONFIG_DIR:-$HOME/.claude}/sessions/$claude.json" >/dev/null || exit 0

# Line 1: the request. Line 2: the transcript. No output for any other tool or shape, and for a
# subagent's question (agent_id): its session file is another one, so an answer at the Mac would go
# unnoticed here.
out=$(printf '%s' "$input" | jq -cr --arg id "$id" --arg pane "$TMUX_PANE" --argjson pid "$$" --argjson wait "$wait_s" '
	def text: type == "string" and length > 0;
	select(.hook_event_name == "PermissionRequest" and ((.agent_id // "") == ""))
	| select((.transcript_path | text) and (.transcript_path | contains("\n") | not))
	| select(
		if .tool_name == "AskUserQuestion" then
			(.tool_input.questions | type == "array" and length > 0 and all(.[];
				(.question | text) and (.options | type == "array" and length > 0 and all(.[]; .label | text))))
			and (.tool_input.questions | map(.question) | length == (unique | length))
		elif .tool_name == "ExitPlanMode" then (.tool_input | type == "object")
		else false end)
	| (now | floor) as $now
	| {v: 1, id: $id, pane: $pane, session_id: (.session_id // ""), tool_name, tool_input,
	   pid: $pid, created: $now, expires: ($now + $wait)},
	  .transcript_path') || exit 0
[ -n "$out" ] || exit 0
request=${out%%$'\n'*}
transcript=${out#*$'\n'}

# The transcript from here on. `tail` seeks on the shared fd 8 and leaves it at the end: the fd remembers
# the offset, and nothing before the last few KB is read (a transcript can be 150 MB). Unreadable = an
# answer at the Mac could not be noticed, so nothing is offered.
{ exec 8<"$transcript"; } || exit 0
tail -c 4096 <&8 >/dev/null || exit 0

# This call's id: the last such call without a result, in the last 4 MB (written a moment before the hook
# runs, or a moment after). Without it an answer at the Mac cannot be told from another result: the phone
# may show the question, not answer it.
call=''
for try in 1 2 3 4; do
	call=$(tail -c 4000000 "$transcript" | grep -e '"tool_use"' -e '"tool_result"' | jq -nrR --argjson r "$request" '
		def asked: [.questions[]?.question];
		reduce (inputs | fromjson? | .message?.content? | arrays | .[] | objects) as $b ({open: [], done: []};
			if $b.type == "tool_result" then .done += [$b.tool_use_id]
			elif $b.type == "tool_use" and $b.name == $r.tool_name
				and ($r.tool_name == "ExitPlanMode" or ($b.input | asked) == ($r.tool_input | asked)) then .open += [$b.id]
			else . end)
		| .open - .done | last // empty')
	case $call in '' | *[!A-Za-z0-9_-]*) call='' ;; *) break ;; esac
	[ "$try" = 4 ] || sleep 0.2
done

# Complete before it is visible: the readers see one rename.
mkdir -p "$root" && chmod 700 "$root" || exit 0
dir=$root/.$id.new
mkdir "$dir" || { dir='' && exit 0; }
printf '%s\n' "$request" | jq -c --arg call "$call" --arg transcript "$transcript" \
	'. + {call: $call, transcript: $transcript, can_answer: ($call != "")}' >"$dir/request.json" && mkfifo "$dir/tick" || finish
exec 9<>"$dir/tick" || finish # nobody writes to it: a read with a timeout is a sleep without a fork
mv "$dir" "$root/$id" || finish
dir=$root/$id

# Was this very call answered at the Mac? Its result in a new line; with no id known, any result ends it.
part=''
answered_at_mac() {
	local line full
	while IFS= read -r -u 8 line; do
		full=$part$line
		part=''
		case $full in *'"tool_result"'*) case $full in *"$call"*) return 0 ;; esac ;; esac
	done
	part+=$line # a line still being written
	return 1
}

# answer.json -> what Claude Code takes (verified on 2.1.354). Fails on anything not exactly allowed.
#   {"answers":[{"question":<text>,"labels":[<label>…],"other":<text>?}…]}: every question once.
#   {"plan":"approve"} | {"plan":"keep_planning","message":<text>?}
decide() {
	jq -ce --slurpfile req "$dir/request.json" '
		def text: type == "string" and (gsub("\\s"; "") | length > 0);
		def bad: error("invalid");
		. as $a | $req[0] as $r | $r.tool_input as $in
		| (if $r.tool_name == "AskUserQuestion" then
			(if ($a.answers | type) != "array" then bad else . end)
			| (if ($a.answers | map(.question) | sort) != ($in.questions | map(.question) | sort) then bad else . end)
			| reduce $in.questions[] as $q ({};
				first($a.answers[] | select(.question == $q.question)) as $x
				| ($x.labels // []) as $l
				| (if ($l | type) != "array" or ($l | length) != ($l | unique | length)
					or any($l[]; . as $one | all($q.options[]; .label != $one)) then bad else . end)
				| (if ($x | has("other")) and ($x.other | text | not) then bad else . end)
				| (if $x.other then [$x.other] else [] end) as $o
				| (if ($l + $o | length) == 0 then bad else . end)
				| (if $q.multiSelect != true and ($l + $o | length) != 1 then bad else . end)
				| .[$q.question] = ($l + $o | join(", "))) # one string, as the dialog on the Mac gives it
			| {behavior: "allow", updatedInput: ($in + {answers: .})}
		elif $a.plan == "approve" then {behavior: "allow", updatedInput: $in}
		elif $a.plan == "keep_planning" then
			(if ($a | has("message")) and ($a.message | text | not) then bad else . end)
			| {behavior: "deny", message: ($a.message // "The user wants to keep planning (answered from their phone). Ask what to change before you call ExitPlanMode again.")}
		else bad end)
		| {hookSpecificOutput: {hookEventName: "PermissionRequest", decision: .}}' "$dir/claimed"
}

while [ -d "$dir" ]; do # gone: the gateway cancelled it
	if answered_at_mac; then finish; fi
	if [ -n "$call" ] && [ -e "$dir/answer.json" ]; then
		if answered_at_mac; then finish; fi
		# The claim: from here the gateway can no longer take the answer back. The word appended is read
		# by the gateway through the file it still holds open (README). "printed" is no more than that:
		# whether Claude took it, or the Mac was first, the gateway reads in the transcript.
		if mv "$dir/answer.json" "$dir/claimed"; then
			if decision=$(decide) && [ -n "$decision" ]; then
				if answered_at_mac; then finish; fi
				printf '%s\n' "$decision" && printf '\nprinted\n' >>"$dir/claimed"
				finish
			fi
			printf '\nrejected\n' >>"$dir/claimed"
			rm -f "$dir/claimed" # the question stays open
		fi
	fi
	[ "$SECONDS" -lt "$wait_s" ] || finish
	kill -0 "$claude" || finish # Claude is gone
	read -r -t "$tick" -u 9 _
done
exit 0
