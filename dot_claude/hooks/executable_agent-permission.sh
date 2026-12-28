#!/usr/bin/env bash
# Claude Code PermissionRequest hook: shows the phone what a permission prompt is for, and lets it be denied
# with a note. The main agent's dialog on the Mac is live meanwhile, and the first answer wins. A subagent's is drawn
# only when this hook has ended, so there it ends at once, a process of its own stays with the request, and there is no note.
# It can ONLY print a deny with a message. It never lets a call through, and never answers with a permission
# rule, a mode or another input: nothing in this file makes such an answer (tested).
# Contract, files and the settings entry: README.md beside it (gateway/hooks/README.md in the mobile repo).
#
# FAILS OPEN: on anything unexpected it prints nothing and exits 0, and Claude behaves as without it.
# It never touches tmux, the screen or a key. Never in `claude -p` or outside a tmux pane. Questions and
# plans are agent-question.sh's.
#
# One tick: `[ -d ]`, a read at the transcript's end, a read of Claude's session file, `[ -f ]`, `[ -ef ]`,
# `kill -0`, a `read -t` that sleeps. All builtins: no fork while it waits, which can be for hours (tested).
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

openssl=/usr/bin/openssl # macOS's own, not one from $PATH

input=$(cat)
case ${TMUX_PANE:-} in %[0-9]*) ;; *) exit 0 ;; esac
command -v jq >/dev/null || exit 0

# A SUBAGENT'S REQUEST. Claude Code (seen in 2.1.358) draws its dialog only when this hook has ended: one that waited for
# the dialog's answer would wait for ever, and the tab would show nothing. So the hook ends as soon as the request is there, and prints nothing.
# This script, run once more as `keep <the hook's parent>`, makes the request, waits and cleans up in its place, away from Claude's pipes and
# in a process group of its own. Nobody hears it, so it takes no note (`can_note`).
can_note=true above=$PPID
if [ "${1:-}" = keep ]; then
	can_note=false above=$2
	exec </dev/null
else
	case $input in *'"agent_id"'*)
		if printf '%s' "$input" | jq -e '(.agent_id // "") != ""' >/dev/null; then
			keeper=''
			trap '[ -z "$keeper" ] || kill "$keeper"; exit 0' TERM INT HUP
			# Its fd 3 is this pipe: closed once the request is there, or it has ended without one.
			exec 7< <(
				set -m # a process group for it
				"$BASH" "$0" keep "$PPID" <<<"$input" 3>&1 >/dev/null 2>&1 &
				echo "$!"
			)
			read -r -t 2 -u 7 keeper
			read -r -t 5 -u 7 _ # no longer: the dialog waits for this
			exit 0
		fi
		;;
	esac
fi

state=${XDG_STATE_HOME:-}
if [ -z "$state" ]; then
	[ -n "${HOME:-}" ] || exit 0
	state=$HOME/.local/state
fi
root=$state/agent-permission

# How long it waits (s), from its start. The hook cannot see the `timeout` of its settings entry, so the entry
# gives both: this must stay 30 s below that one, so that it ends by itself and cleans up. Without the
# variable: 30 s below Claude Code's default timeout of 600 s.
wait_s=${AGENT_PERMISSION_WAIT:-570}
case $wait_s in *[!0-9]* | ????????*) wait_s=570 ;; esac
wait_s=$((10#$wait_s))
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
claude='' pid=$above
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
# `claude -p` in an agent's shell inherits $TMUX_PANE). Then when this Claude started (s), and the session it
# is in now, as the file words it; '' when it does not.
session_file=${CLAUDE_CONFIG_DIR:-$HOME/.claude}/sessions/$claude.json
facts=$(jq -r --arg pane ".$TMUX_PANE" 'select(.kind == "interactive" and (.tmux | type == "string" and endswith($pane)))
	| "\(.startedAt | if type == "number" then . / 1000 | floor else 0 end) \(.sessionId
		| if type == "string" and test("\\A[A-Za-z0-9-]+\\z") then "\"sessionId\":\"\(.)\"" else "" end)"' "$session_file")
[ -n "$facts" ] || exit 0
claude_start=${facts%% *} session=${facts#* }
line=''
IFS= read -r line <"$session_file"
case $line in *"$session"*) ;; *) session='' ;; esac
# When this hook started, beside its pid: a pid is used again. `lstart`, in UTC and in English.
pid_start=$(LC_ALL=C TZ=UTC0 /bin/ps -o lstart= -p "$$")

# A request it knows, or no output. The call's session file: a subagent has its own, in a folder beside the main
# one named by the session ("<session>/subagents/agent-<id>.jsonl"). Nothing after the "=": not known.
out=$(printf '%s' "$input" | jq -r '
	def text: type == "string" and length > 0 and (contains("\n") | not);
	select(.hook_event_name == "PermissionRequest" and (.tool_input | type == "object")
		and (.tool_name | text and . != "AskUserQuestion" and . != "ExitPlanMode"))
	| .tool_name, ((.agent_id // "") | if . == "" then "main" elif type == "string" and test("\\A[A-Za-z0-9_-]+\\z") then . else "other" end), "=" + if (.transcript_path | text | not) then ""
		elif (.agent_id // "") == "" then .transcript_path
		elif ([.agent_id, .session_id] | all(type == "string" and test("\\A[A-Za-z0-9_-]+\\z"))) then
			(.transcript_path | sub("/[^/]*\\z"; "")) + "/\(.session_id)/subagents/agent-\(.agent_id).jsonl"
		else "" end') || exit 0
[ -n "$out" ] || exit 0
tool=${out%%$'\n'*} agent=${out#*$'\n'}
agent=${agent%%$'\n'*} transcript=${out#*$'\n'=}

# The transcript from here on. `tail` seeks on the shared fd 8 and leaves it at the end: the fd remembers
# the offset, and nothing before the last few KB is read (a transcript can be 150 MB). Unreadable: the
# request is offered all the same, and ends by the other rules.
if [ -z "$transcript" ] || ! [ -f "$transcript" ] || ! { exec 8<"$transcript"; } || ! tail -c 4096 <&8 >/dev/null; then
	transcript=''
fi

mkdir -p "$root" && chmod 700 "$root" || exit 0

# The calls of this tool with this input in the transcript lines on stdin, by id: with this very input; else one whose
# every argument the request has too, as it is: Claude fills in defaults there, and takes nothing away. First what was said right before ('""' = no such call).
# "$1" = open: only those without a result in the agent's newest message, and since this Claude started.
calls_in() {
	jq -nrR --slurpfile payload <(printf '%s' "$input") --argjson from "${claude_start:-0}" --arg open "$1" '
		$payload[0] as $r | $r.tool_input as $in | (($r.agent_id // "") != "") as $sub
		| def bare: if has("command") then del(.description) else . end; # as the hash below has it
		def same: type == "object" and (bare as $i | ($in | bare) as $in
			| (($i | length) > 0 or ($in | length) == 0) and all($i | keys_unsorted[]; . as $k | ($in | has($k)) and $in[$k] == $i[$k]));
		def his: if type == "string" then true else any(.[]?; .type? == "text") and all(.[]?; .type? != "tool_result") end;
		reduce (inputs | fromjson? | objects | select((.message | type) == "object" and ($sub or .isSidechain != true))) as $m ({open: [], done: [], said: ""};
			(if $open == "" then .
			elif $m.type == "assistant" and $m.message.id != .message then .message = $m.message.id | .open = []
			elif $m.type == "user" and $m.isMeta != true and ($m.message.content | his) then .open = [] | .said = ""
			else . end)
			| ($m.timestamp? | if type == "string" then (sub("\\.[0-9]+"; "") | fromdateiso8601? // null) else null end) as $at
			| reduce ($m.message.content | arrays | .[] | objects) as $b (.;
				if $b.type == "tool_result" then .done += [$b.tool_use_id]
				elif $b.type == "text" and $m.type == "assistant" and ($b.text | type) == "string" and $b.text != "" then .said = $b.text[0:400]
				elif $b.type == "tool_use" and $m.type == "assistant" and $b.name == $r.tool_name and ($at == null or $at >= $from) and ($b.input | same) then
					.open += [{id: $b.id, input: $b.input, said}]
				else . end))
		| . as $all | (.open | map(select(.id as $id | $all.done | index([$id]) | not))) as $open
		| ($open | map(select(.input == $in))) as $exact
		| (if ($exact | length) > 0 then $exact else $open end) as $hits
		| ($hits[0].said // "" | tojson), ($hits[].id | strings | select(test("\\A[A-Za-z0-9_-]+\\z")))'
}

# Is the call in the transcript already? Not with Claude Code 2.1.358: it writes a message down when its dialog is
# over, together with the result (`answered_at_mac` looks for it from then on). So one look, and what the agent said
# last is this call's only when the call is there: else it is of the turn before. `mine`: the ids of the calls that are, or
# could be, this one, a space on each side.
call='' mine=' ' said='""'
if [ -n "$transcript" ]; then
	found=$(tail -c 1000000 "$transcript" | grep -e '"type":"assistant"' -e '"type":"user"' | calls_in open)
	case $found in
	*$'\n'*)
		said=${found%%$'\n'*} mine=" ${found#*$'\n'} "
		mine=${mine//$'\n'/ }
		call=${mine# } call=${call% }
		case $call in *' '*) call='' ;; esac # which of them?
		;;
	esac
fi

# The whole input by its hash, as the Mac's sidebar hashes the input of the gate it shows (`gate_hash` in
# agent-tab-indicator.sh, its first 32 digits): how the gateway tells two inputs with one beginning apart.
input_hash=$(printf '%s' "$input" | jq -cj '.tool_input | if (.questions | type) == "array" then {questions} elif has("command") then del(.description) else . end' |
	"$openssl" dgst -sha256 -r)
input_hash=${input_hash:0:32}
case $input_hash in *[!0-9a-f]*) input_hash='' ;; esac

# Complete before it is visible: the readers see one rename. Long texts are cut (slices: no work per character on
# an input of any size).
dir=$root/.$id.new
mkdir "$dir" || { dir='' && exit 0; }
printf '%s' "$input" | jq -c --arg id "$id" --arg pane "$TMUX_PANE" --argjson pid "$$" --argjson wait "$wait_s" --argjson ran "$SECONDS" \
	--argjson claude "$claude" --arg pid_start "$pid_start" --arg session_file "$session_file" --arg call "$call" \
	--arg transcript "$transcript" --argjson said "$said" --arg hash "$input_hash" --argjson can_note "$can_note" '
	def cap: if type == "string" then .[0:20000] elif type == "array" then map(cap) elif type == "object" then map_values(cap) else . end;
	((now | floor) - $ran) as $now # when this hook started: `expires` is when it ends
	| {v: 1, id: $id, pane: $pane, session_id: (.session_id // ""), tool_name, tool_input: (.tool_input | cap),
	   cwd: (.cwd // ""), input_hash: $hash, pid: $pid, pid_start: $pid_start, claude: $claude, session_file: $session_file,
	   created: $now, expires: ($now + $wait), call: $call, transcript: $transcript, $can_note}
	+ (if (.agent_id // "") == "" then {} else {agent_id} end)
	+ (if any(.tool_input | .. | strings; length > 20000) then {input_cut: true} else {} end)
	+ (if $said == "" then {} else {said: $said} end)' >"$dir/request.json" && [ -s "$dir/request.json" ] && mkfifo "$dir/tick" || finish
[ -z "$input_hash" ] || : >"$dir/equal-${TMUX_PANE#%}-$agent-$input_hash" # how others see an equal one, without a fork
exec 9<>"$dir/tick" || finish # a read with a timeout is a sleep without a fork; the gateway ends it with a line once its answer is there
# A second name for the transcript: the file at its path is still that one while both are the same.
[ -z "$transcript" ] || ln "$transcript" "$dir/transcript"
mv "$dir" "$root/$id" || finish
dir=$root/$id
[ "$can_note" = true ] || exec 3>&- # the hook of a subagent's request can end now

# Is Claude still in the session, and the transcript in its place, that this dialog belongs to? If not, it
# was closed in a way that leaves no result there.
belongs() {
	local line=''
	IFS= read -r line <"$session_file"
	case $line in *"$session"*) ;; *) return 1 ;; esac
	[ -f "$session_file" ] || return 1
	[ -n "$transcript" ] || return 0
	[ -f "$transcript" ] || return 1
	[ ! -e "$dir/transcript" ] || [ "$transcript" -ef "$dir/transcript" ]
}

# Is this dialog over? The result of a call with this input is in a new line, which comes with or after the call itself.
# Two equal calls are two dialogs with a hook each, and nothing says which hook is whose: so as many results as there were
# equal requests of this agent at one time in this pane (`most`). One look at a new line is a builtin; only a call of this tool is
# looked at with jq.
part='' most=1 over=0
answered_at_mac() {
	local line full id
	set -- "$root"/[0-9a-f]*/"equal-${TMUX_PANE#%}-$agent-$input_hash"
	[ "$#" -le "$most" ] || most=$#
	while IFS= read -r -u 8 line; do
		full=$part$line
		part=''
		case $full in
		*'"tool_use"'*)
			case $full in
			*'"name":"'"$tool"'"'*)
				id=$(printf '%s\n' "$full" | calls_in '')
				case $id in *$'\n'*) id=" ${id#*$'\n'} " && mine+="${id//$'\n'/ }" ;; esac
				;;
			esac
			;;
		*'"type":"user"'*'"tool_result"'* | *'"tool_result"'*'"type":"user"'*)
			for id in $mine; do
				case $full in *"\"$id\""*) over=$((over + 1)) && mine=${mine// $id / } ;; esac
			done
			;;
		esac
	done
	part+=$line # a line still being written
	[ "$over" -ge "$most" ]
}

# A file of ours in the spool, not a link or a pipe somebody put there.
regular() { [ -f "$1" ] && [ ! -L "$1" ]; }

# answer.json (stdin) -> what Claude Code takes: exactly {"deny":true,"message":<1 to 4000 characters>}, and
# nothing else ever. White space at the ends goes, as JavaScript's trim() has it (jq's own \s is another set).
decide() {
	jq -ce '
		"[\\t\\n\\x{b}\\f\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}]+" as $space
		| if type == "object" and keys == ["deny", "message"] and .deny == true and (.message | type == "string" and length <= 5000)
			then .message | sub("\\A" + $space; "") | sub($space + "\\z"; "") else "" end
		| if length > 0 and length <= 4000 then . else error("invalid") end
		| {hookSpecificOutput: {hookEventName: "PermissionRequest", decision: {behavior: "deny", message: .}}}'
}

missed=0 # ticks in a row that it did not belong; one can fall into a write of Claude's
while [ -d "$dir" ]; do # gone: the gateway cancelled it
	if answered_at_mac; then finish; fi
	if belongs; then missed=0; else missed=$((missed + 1)); fi
	[ "$missed" -lt 3 ] || finish
	if [ "$missed" = 0 ] && regular "$dir/answer.json"; then
		# The claim: from here the gateway can no longer take the answer back. The word appended is read
		# by the gateway through the file it still holds open (README). "printed" is no more than that:
		# whether Claude took it, or the Mac was first, the gateway reads in the transcript.
		if mv "$dir/answer.json" "$dir/claimed"; then
			if ! regular "$dir/claimed"; then # swapped in between
				rm -rf -- "$dir/claimed"
				continue
			fi
			if [ "$can_note" = true ] && decision=$(decide <"$dir/claimed") && [ -n "$decision" ]; then
				if answered_at_mac; then finish; fi
				printf '%s\n' "$decision" && regular "$dir/claimed" && printf '\nprinted\n' >>"$dir/claimed"
				finish
			fi
			regular "$dir/claimed" && printf '\nrejected\n' >>"$dir/claimed"
			rm -rf -- "$dir/claimed" # the request stays open
		fi
	fi
	[ "$SECONDS" -lt "$wait_s" ] || finish
	kill -0 "$claude" || finish # Claude is gone
	[ "$SECONDS" -lt 600 ] || tick=1 # a long wait: fewer wakeups, and still well within the gateway's 5 s
	read -r -t "$tick" -u 9 _
done
exit 0
