#!/usr/bin/env bash
# Claude Code PermissionRequest hook: lets a question (AskUserQuestion) or a plan (ExitPlanMode) be
# answered from the phone while the dialog on the Mac stays live. First answer wins.
# A plan is approved or sent back only by a request the phone signed behind Face ID for this very plan;
# this script checks that signature itself and believes nothing else in the answer file. It never answers
# with a permission rule or mode (`updatedPermissions`): there is no "always allow" here.
# Contract, files and the settings entry: README.md beside it (gateway/hooks/README.md in the mobile repo).
#
# FAILS OPEN: on anything unexpected it prints nothing and exits 0, and Claude behaves as without it.
# It never touches tmux, the screen or a key. Never in `claude -p`, a subagent, or outside a tmux pane.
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

# The paired phones and their public keys, where the gateway keeps them.
devices=${MOBILE_GATEWAY_STATE:-${HOME:-}/.local/state/mobile-gateway}/devices.json
openssl=/usr/bin/openssl # macOS's own, not one from $PATH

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

# How long it waits (s), from its start. The hook cannot see the `timeout` of its settings entry, so the entry
# gives both: this must stay 30 s below that one, so that it ends by itself and cleans up. Without the
# variable: 30 s below Claude Code's default timeout of 600 s.
wait_s=${AGENT_QUESTION_WAIT:-570}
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
session_file=${CLAUDE_CONFIG_DIR:-$HOME/.claude}/sessions/$claude.json
jq -e --arg pane ".$TMUX_PANE" '.kind == "interactive" and (.tmux | type == "string" and endswith($pane))' \
	"$session_file" >/dev/null || exit 0
# The session it is in now, as the file words it; '' when it does not. And when this Claude started (s).
session=$(jq -r '.sessionId | strings | select(test("\\A[A-Za-z0-9-]+\\z")) | "\"sessionId\":\"\(.)\""' "$session_file")
line=''
IFS= read -r line <"$session_file"
case $line in *"$session"*) ;; *) session='' ;; esac
claude_start=$(jq -r '.startedAt | numbers | . / 1000 | floor' "$session_file")
# When this hook started, beside its pid: a pid is used again. `lstart`, in UTC and in English.
pid_start=$(LC_ALL=C TZ=UTC0 /bin/ps -o lstart= -p "$$")

# jq: what JavaScript's trim() removes at both ends, no more and no less (jq's own \s is another set).
js_trim='def js_trim: "[\\t\\n\\x{b}\\f\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}]+" as $space
	| sub("\\A" + $space; "") | sub($space + "\\z"; "");'

# Line 1: the request. Line 2: the transcript. No output for any other tool or shape, and for a
# subagent's question (agent_id): its session file is another one, so an answer at the Mac would go
# unnoticed here.
out=$(printf '%s' "$input" | jq -cr --arg id "$id" --arg pane "$TMUX_PANE" --argjson pid "$$" --argjson wait "$wait_s" --argjson ran "$SECONDS" \
	--argjson claude "$claude" --arg pid_start "$pid_start" --arg session_file "$session_file" '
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
	| ((now | floor) - $ran) as $now # when this hook started: `expires` is when it ends
	| {v: 1, id: $id, pane: $pane, session_id: (.session_id // ""), tool_name, tool_input,
	   pid: $pid, pid_start: $pid_start, claude: $claude, session_file: $session_file,
	   created: $now, expires: ($now + $wait)},
	  .transcript_path') || exit 0
[ -n "$out" ] || exit 0
request=${out%%$'\n'*}
transcript=${out#*$'\n'}
case $request in *'"tool_name":"ExitPlanMode"'*) tool=ExitPlanMode ;; *) tool=AskUserQuestion ;; esac

# The transcript from here on. `tail` seeks on the shared fd 8 and leaves it at the end: the fd remembers
# the offset, and nothing before the last few KB is read (a transcript can be 150 MB). Unreadable = an
# answer at the Mac could not be noticed, so nothing is offered.
size=$(/usr/bin/stat -L -f %z "$transcript") # for the gateway, which looks later: the call can be there by then
case $size in '' | *[!0-9]*) size=null ;; esac
{ exec 8<"$transcript"; } || exit 0
tail -c 4096 <&8 >/dev/null || exit 0

# The id of this very call in the transcript lines on stdin: the last such one without a result; '' = not there.
# Not a call that was left without a result (Claude was killed): nothing follows the open call but results
# and notes, so one with another message of Claude's or the user's after it is not it, nor is one from
# before this Claude started. (Not by its age: other tools of the same message may have run for long.)
call_in() {
	local id
	id=$(jq -nrR --argjson r "$request" --argjson from "${claude_start:-0}" '
		def asked: [.questions[]?.question];
		def said: if type == "string" then true else any(.[]?; .type? == "text") and all(.[]?; .type? != "tool_result") end;
		reduce (inputs | fromjson? | objects | select(.isSidechain != true and (.message | type) == "object")) as $m ({open: [], done: []};
			(if $m.type == "assistant" and $m.message.id != .message then .message = $m.message.id | .open = []
			elif $m.type == "user" and $m.isMeta != true and ($m.message.content | said) then .open = []
			else . end)
			| ($m.timestamp? | if type == "string" then (sub("\\.[0-9]+"; "") | fromdateiso8601? // null) else null end) as $at
			| reduce ($m.message.content | arrays | .[] | objects) as $b (.;
				if $b.type == "tool_result" then .done += [$b.tool_use_id]
				elif $b.type == "tool_use" and $b.name == $r.tool_name and ($at == null or $at >= $from)
					and ($r.tool_name == "ExitPlanMode" or ($b.input | asked) == ($r.tool_input | asked)) then .open += [$b.id]
				else . end))
		| .open - .done | last // empty')
	case $id in *[!A-Za-z0-9_-]*) ;; *) printf %s "$id" ;; esac
}

# Is it there already, in the last 4 MB? Claude Code (2.1.358) may write its message down only when the dialog is
# over, the call just before its result: `answered_at_mac` finds it then, in what is new.
call=$(tail -c 4000000 "$transcript" | grep -e '"type":"assistant"' -e '"type":"user"' | call_in)

# Complete before it is visible: the readers see one rename.
mkdir -p "$root" && chmod 700 "$root" || exit 0
dir=$root/.$id.new
mkdir "$dir" || { dir='' && exit 0; }
printf '%s\n' "$request" | jq -c --arg call "$call" --arg transcript "$transcript" --argjson size "$size" \
	'. + {call: $call, transcript: $transcript, transcript_size: $size, can_answer: true, can_skip: (.tool_name == "AskUserQuestion")}' >"$dir/request.json" && mkfifo "$dir/tick" || finish
exec 9<>"$dir/tick" || finish # nobody writes to it: a read with a timeout is a sleep without a fork
# A second name for the transcript: the file at its path is still that one while both are the same.
ln "$transcript" "$dir/transcript"
mv "$dir" "$root/$id" || finish
dir=$root/$id

# Is Claude still in the session, and the transcript in its place, that this dialog belongs to? If not, it
# was closed in a way that leaves no result there (a plan approved with a cleared context goes on in a new
# session), or nobody would hear of it.
belongs() {
	local line=''
	IFS= read -r line <"$session_file"
	case $line in *"$session"*) ;; *) return 1 ;; esac
	[ -f "$session_file" ] && [ -f "$transcript" ] || return 1
	[ ! -e "$dir/transcript" ] || [ "$transcript" -ef "$dir/transcript" ]
}

# Was this very call answered at the Mac? Its result in a new line; with no id known yet, the call comes before it.
# One look at a new line is a builtin; only a call of this tool is looked at with jq, and only until it is known.
part=''
answered_at_mac() {
	local line full
	while IFS= read -r -u 8 line; do
		full=$part$line
		part=''
		if [ -z "$call" ]; then
			case $full in *'"type":"assistant"'* | *'"tool_use"'*) case $full in *'"name":"'"$tool"'"'*) call=$(printf '%s\n' "$full" | call_in) ;; esac ;; esac
		else
			case $full in *'"tool_result"'*) case $full in *"\"$call\""*) return 0 ;; esac ;; esac
		fi
	done
	part+=$line # a line still being written
	return 1
}

sha256() { # stdin -> hex
	local out
	out=$("$openssl" dgst -sha256 -r) && out=${out%% *} && [ "${#out}" = 64 ] && printf %s "$out"
}

# The plan as Claude gave it, in this process since the dialog opened: its hash, the file it came from, and
# the hash of what a phone shows of it when nothing in it was shortened or cut (LF line ends, no white space
# around it: shownPlan in gateway/src/adapters/questions.ts). A plan that is no text has no hash, and then no
# answer to it is taken. One longer than plan_max has no shown_hash, and is never approved from a phone.
plan_max=24000 # UTF-16 units; the gateway cuts there: PLAN_MAX in questions.ts, the same number (tested)
plan_hash='' shown_hash='' plan_file='' plan_text=''
case $request in *'"tool_name":"ExitPlanMode"'*)
	if printf '%s' "$request" | jq -e '.tool_input.plan | type == "string"' >/dev/null; then
		plan_hash=$(printf '%s' "$request" | jq -j '.tool_input.plan' | sha256)
		plan_text=$(printf '%s' "$request" | jq -j '.tool_input.plan')
		plan_file=$(printf '%s' "$request" | jq -r '.tool_input.planFilePath // "" | strings')
		shown=$(printf '%s' "$request" | jq -ce --argjson max "$plan_max" "$js_trim"'
			.tool_input.plan | gsub("\r\n?"; "\n") | js_trim
			| select(length > 0 and (explode | map(if . > 65535 then 2 else 1 end) | add) <= $max)') &&
			shown_hash=$(jq -j . <<<"$shown" | sha256)
	fi
	;;
esac

# Claude reads the plan's file again after this hook (its documentation, "ExitPlanMode"), whatever is
# answered here: so that file must still be the plan that was shown. Line ends at its end do not count.
# With no file named there is nothing to compare, and `decide` has refused the approval already.
plan_unchanged() { [ -n "$plan_file" ] && [ -f "$plan_file" ] && [ "$(cat <"$plan_file")" = "$plan_text" ]; }

# A file of ours in the spool, not a link or a pipe somebody put there.
regular() { [ -f "$1" ] && [ ! -L "$1" ]; }

# answer.json of a plan (stdin) -> the body the phone signed. Fails unless `signed` is a POST to an agent's
# /answer, of the last two minutes, whose confirm signature (the Secure Enclave key that asks for Face ID)
# is one of a paired phone that is not revoked. The signed text (docs/api.md, "Identity and signing"):
#   "confirm\nPOST\n<path>\n<timestamp>\n<nonce>\n<hex sha256 of the body>"
signed_body() {
	local answer path stamp nonce key signature body_hash pem
	answer=$(jq -ce '.signed | objects
		| select([.device, .method, .path, .timestamp, .nonce, .body, .confirm_signature] | all(type == "string"))
		| select(.method == "POST" and (.path | test("\\A/v1/agents/[A-Za-z0-9%@._~-]+/answer\\z"))
			and (.timestamp | test("\\A[0-9]{1,12}\\z")) and (.nonce | test("\\A[A-Za-z0-9_-]{22}\\z"))
			and (.confirm_signature | test("\\A[A-Za-z0-9+/]{1,200}={0,2}\\z")))
		| select((.timestamp | tonumber) - now | . > -120 and . < 120)') && [ -n "$answer" ] || return 1
	key=$(jq -r --argjson s "$answer" '[.devices[] | select(.id == $s.device and .revoked_at == null)]
		| select(length == 1) | .[0].confirm_key | strings | select(test("\\A[A-Za-z0-9+/]{87}=\\z"))' "$devices") && [ -n "$key" ] || return 1
	path=$(jq -r .path <<<"$answer") stamp=$(jq -r .timestamp <<<"$answer") nonce=$(jq -r .nonce <<<"$answer")
	signature=$(jq -r .confirm_signature <<<"$answer")
	body_hash=$(jq -j .body <<<"$answer" | sha256) || return 1
	# The raw P-256 point behind the fixed header of its DER form. Openssl refuses one not on the curve.
	pem=$({
		printf '\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00'
		printf %s "$key" | /usr/bin/base64 -D
	} | "$openssl" pkey -pubin -inform DER) && [ -n "$pem" ] || return 1
	printf 'confirm\nPOST\n%s\n%s\n%s\n%s' "$path" "$stamp" "$nonce" "$body_hash" |
		"$openssl" dgst -sha256 -verify <(printf '%s\n' "$pem") -signature <(printf %s "$signature" | /usr/bin/base64 -D) >/dev/null || return 1
	jq -ce '.body | fromjson | objects' <<<"$answer"
}

# answer.json (stdin) -> what Claude Code takes (verified on 2.1.354). Fails on anything not exactly allowed.
# The request is the one in memory: request.json is there for the gateway to read, and proves nothing.
#   {"answers":[{"question":<text>,"labels":[<label>…],"other":<text>?}…]}: every question once.
#   {"skip":true}: a question only (request.json says `can_skip`); Claude is told, and goes on.
# A plan: the signed body, {"prompt_id":"q<id>","plan":"approve"|"keep_planning","message":<text>?,
#   "plan_source_sha256":<hash of the plan as Claude gave it>, "plan_sha256":<hash of the text he was shown>}.
#   To approve, that text must be the plan itself (shown_hash) and Claude must have named the plan's file.
decide() {
	local answer
	answer=$(cat)
	case $request in *'"tool_name":"ExitPlanMode"'*)
		[ -n "$plan_hash" ] && answer=$(signed_body <<<"$answer") && [ -n "$answer" ] || return 1
		;;
	esac
	jq -ce --argjson r "$request" --arg hash "$plan_hash" --arg shown "$shown_hash" "$js_trim"'
		def text: type == "string" and (js_trim | length > 0);
		def bad: error("invalid");
		. as $a | $r.tool_input as $in
		| (if $r.tool_name == "ExitPlanMode" and ($a.prompt_id != "q" + $r.id or $a.plan_source_sha256 != $hash) then bad else . end)
		| (if $r.tool_name == "AskUserQuestion" and $a == {skip: true} then
			{behavior: "deny", message: "The user skipped this question."}
		elif $r.tool_name == "AskUserQuestion" then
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
		elif $a.plan == "approve" and $shown != "" and $a.plan_sha256 == $shown
			and ($in.planFilePath | text) and ($a | has("message") | not) then {behavior: "allow", updatedInput: $in}
		elif $a.plan == "keep_planning" then
			(if $a.message != null and ($a.message | type) != "string" then bad else . end)
			| {behavior: "deny", message: (if $a.message | text then $a.message | js_trim else "The user wants to keep planning (answered from their phone). Ask what to change before you call ExitPlanMode again." end)}
		else bad end)
		| {hookSpecificOutput: {hookEventName: "PermissionRequest", decision: .}}' <<<"$answer"
}

# The nonce of every plan answer that was claimed: each counts once, whatever came of it.
used_nonces=' '
fresh() { # answer: false when its nonce was here before, or it has none
	local nonce
	[ -n "$plan_hash" ] || return 0 # a question's answer is not signed
	nonce=$(jq -r '.signed.nonce | strings | select(test("\\A[A-Za-z0-9_-]{22}\\z"))' <<<"$1") && [ -n "$nonce" ] || return 1
	case $used_nonces in *" $nonce "*) return 1 ;; esac
	used_nonces+="$nonce "
}

missed=0 # ticks in a row that it did not belong; one can fall into a write of Claude's
while [ -d "$dir" ]; do # gone: the gateway cancelled it
	if answered_at_mac; then finish; fi
	if belongs; then missed=0; else missed=$((missed + 1)); fi
	[ "$missed" -lt 3 ] || finish
	if [ "$missed" = 0 ] && regular "$dir/answer.json"; then
		if answered_at_mac; then finish; fi
		# The claim: from here the gateway can no longer take the answer back. The word appended is read
		# by the gateway through the file it still holds open (README). "printed" is no more than that:
		# whether Claude took it, or the Mac was first, the gateway reads in the transcript.
		if mv "$dir/answer.json" "$dir/claimed"; then
			if ! regular "$dir/claimed"; then # swapped in between
				rm -rf -- "$dir/claimed"
				continue
			fi
			answer=$(cat <"$dir/claimed")
			if fresh "$answer" && decision=$(decide <<<"$answer") && [ -n "$decision" ]; then
				if answered_at_mac; then finish; fi
				# Not the plan that was shown any more: only the Mac can answer it now.
				case $request$decision in *'"tool_name":"ExitPlanMode"'*'"behavior":"allow"'*)
					if ! plan_unchanged; then
						regular "$dir/claimed" && printf '\nchanged\n' >>"$dir/claimed"
						finish
					fi
					;;
				esac
				printf '%s\n' "$decision" && regular "$dir/claimed" && printf '\nprinted\n' >>"$dir/claimed"
				finish
			fi
			regular "$dir/claimed" && printf '\nrejected\n' >>"$dir/claimed"
			rm -rf -- "$dir/claimed" # the question stays open
		fi
	fi
	[ "$SECONDS" -lt "$wait_s" ] || finish
	kill -0 "$claude" || finish # Claude is gone
	[ "$SECONDS" -lt 600 ] || tick=1 # a long wait: fewer wakeups, and still well within the gateway's 5 s
	read -r -t "$tick" -u 9 _
done
exit 0
