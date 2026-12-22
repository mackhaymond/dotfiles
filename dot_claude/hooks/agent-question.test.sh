#!/usr/bin/env bash
# Tests of agent-question.sh: canned payloads, a temp XDG_STATE_HOME, no tmux and no Claude.
# Run: bash agent-question.test.sh   (AGENT_QUESTION_BASH=/bin/bash for macOS's bash 3.2)
here=$(cd "$(dirname "$0")" && pwd)
hook=$here/executable_agent-question.sh
[ -f "$hook" ] || hook=$here/agent-question.sh
shell=${AGENT_QUESTION_BASH:-bash}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/agent-question-test.XXXXXX") || exit 1
export XDG_STATE_HOME=$tmp/state TMUX_PANE=%7
unset TMUX
root=$XDG_STATE_HOME/agent-question
T=$tmp/session.jsonl
# The hook's `ps` says that this shell is a claude in the foreground of a terminal; everything else is real.
export CLAUDE_CONFIG_DIR=$tmp/claude FAKE_CLAUDE=$$ FAKE_ROW="$$ ttys001 claude"
mkdir -p "$CLAUDE_CONFIG_DIR/sessions" "$tmp/bin"
cat >"$tmp/bin/ps" <<'EOF2'
#!/bin/sh
for last; do :; done
[ "$last" = "$FAKE_CLAUDE" ] || exec /bin/ps "$@"
set -- $FAKE_ROW
echo "$FAKE_CLAUDE 1 $FAKE_CLAUDE $1 $2 $3"
EOF2
chmod +x "$tmp/bin/ps"
PATH=$tmp/bin:$PATH
session() { echo "$1" >"$CLAUDE_CONFIG_DIR/sessions/$$.json"; }
session '{"kind":"interactive","tmux":"main:@1.%7"}'
pass=0 fail=0
ok() { pass=$((pass + 1)); }
no() {
	fail=$((fail + 1))
	echo "FAIL: $1"
}
check() { # name, command…
	local name=$1
	shift
	if "$@"; then ok; else no "$name"; fi
}
eq() { [ "$1" = "$2" ] || { echo "  got:  $1" && echo "  want: $2" && return 1; }; }

SNACK='{"question":"Which snack?","header":"Snack","options":[{"label":"Apple","description":"a"},{"label":"Pear \"x\"","description":"b"}],"multiSelect":false}'
TOPS='{"question":"Which toppings?","header":"Toppings","options":[{"label":"Ham","description":"h"},{"label":"Corn","description":"c"}],"multiSelect":true}'
payload() { # tool, tool_input, extra
	local extra=${3:-}
	[ -n "$extra" ] || extra='{}'
	jq -nc --arg t "$1" --argjson i "$2" --argjson x "$extra" --arg p "$T" \
		'{session_id:"s1",transcript_path:$p,cwd:"/x",prompt_id:"p",permission_mode:"default",hook_event_name:"PermissionRequest",tool_name:$t,tool_input:$i} + $x'
}
call() { jq -nc --arg id "$1" --arg t "$2" --argjson i "$3" '{type:"assistant",message:{role:"assistant",content:[{type:"tool_use",id:$id,name:$t,input:$i}]}}'; }
result() { jq -nc --arg id "$1" '{type:"user",message:{role:"user",content:[{type:"tool_result",tool_use_id:$id,content:"x"}]}}'; }

pid='' dir=''
start() { # payload: runs the hook in the background, waits for its request
	rm -rf "$root"
	printf '%s\n' "$1" >"$tmp/in"
	"$shell" "$hook" <"$tmp/in" >"$tmp/out" &
	pid=$!
	local i
	for i in $(seq 100); do
		dir=$(echo "$root"/[0-9a-f]*)
		[ -f "$dir/request.json" ] && return 0
		sleep 0.05
	done
	no "no request appeared"
	return 1
}
answer() { printf '%s' "$1" >"$dir/.a.tmp" && mv "$dir/.a.tmp" "$dir/answer.json"; }
ended() { # within 5 s, exit 0
	local i
	for i in $(seq 100); do
		kill -0 "$pid" 2>/dev/null || { wait "$pid"; return; }
		sleep 0.05
	done
	kill -9 "$pid"
	return 1
}
clean() { [ -z "$(ls -A "$root" 2>/dev/null)" ]; }
silent() { [ ! -s "$tmp/out" ]; }
decision() { jq -cS .hookSpecificOutput "$tmp/out"; }
want() { jq -ncS "$@"; }
running() { kill -0 "$pid" 2>/dev/null; }
quiet_end() { # name
	check "$1: ends with 0" ended
	check "$1: no output" silent
	check "$1: spool clean" clean
}

ONE="{\"questions\":[$SNACK],\"metadata\":{\"k\":1}}"
MULTI="{\"questions\":[$TOPS]}"
TWO="{\"questions\":[$SNACK,$TOPS]}"
PLAN='{"plan":"# Do it\nthen rest","planFilePath":"/x/plan.md"}'
allow() { want --argjson i "$1" --argjson a "$2" '{hookEventName:"PermissionRequest",decision:{behavior:"allow",updatedInput:($i+{answers:$a})}}'; }

# An earlier, identical question that was answered long ago must not count.
{ call old AskUserQuestion "$ONE" && result old && call t1 AskUserQuestion "$ONE"; } >"$T"

start "$(payload AskUserQuestion "$ONE")"
check "request: fields" eq "$(jq -c '[.v,.id==($d|split("/")|last),.pane,.session_id,.tool_name,.tool_input==$i,(.expires-.created),.pid==$p,.call,.can_answer]' --arg d "$dir" --argjson i "$ONE" --argjson p "$pid" "$dir/request.json")" '[1,true,"%7","s1","AskUserQuestion",true,570,true,"t1",true]'
check "request: modes" eq "$(stat -f %Lp "$root" "$dir" "$dir/request.json" 2>/dev/null | tr '\n' ' ')" "700 700 600 "
sleep 0.5
check "waits" running
exec 5<"$(answer '{"answers":[{"question":"Which snack?","labels":["Pear \"x\""]}]}'; ls "$dir"/answer.json "$dir"/claimed 2>/dev/null | head -1)"
check "single: ends" ended
check "single: output" eq "$(decision)" "$(allow "$ONE" '{"Which snack?":"Pear \"x\""}')"
check "single: spool clean" clean
check "single: marked printed" eq "$(tail -n 1 <&5)" printed
exec 5<&-

start "$(payload AskUserQuestion "$ONE")"
answer '{"answers":[{"question":"Which snack?","labels":[],"other":"a fig, $(id) \"now\""}]}'
check "other: ends" ended
check "other: output" eq "$(decision)" "$(allow "$ONE" '{"Which snack?":"a fig, $(id) \"now\""}')"

call m1 AskUserQuestion "$MULTI" >>"$T"
start "$(payload AskUserQuestion "$MULTI")"
answer '{"answers":[{"question":"Which toppings?","labels":["Ham","Corn"]}]}'
check "multi: ends" ended
check "multi: output" eq "$(decision)" "$(allow "$MULTI" '{"Which toppings?":"Ham, Corn"}')"

call w1 AskUserQuestion "$TWO" >>"$T"
start "$(payload AskUserQuestion "$TWO")"
answer '{"answers":[{"question":"Which toppings?","labels":["Ham"],"other":"basil"},{"question":"Which snack?","labels":["Apple"]}]}'
check "two, multi + other: ends" ended
check "two, multi + other: output" eq "$(decision)" "$(allow "$TWO" '{"Which snack?":"Apple","Which toppings?":"Ham, basil"}')"

# Invalid answers: taken away, nothing printed, the question stays open and the next answer counts.
start "$(payload AskUserQuestion "$TWO")"
S='{"question":"Which snack?","labels":["Apple"]}' H='{"question":"Which toppings?","labels":["Ham"]}'
for bad in 'garbage' '{}' '[]' "{\"answers\":[$S]}" "{\"answers\":[$S,$S]}" "{\"answers\":[$S,$H,{\"question\":\"New?\",\"labels\":[\"x\"]}]}" \
	"{\"answers\":[$H,{\"question\":\"Which snack?\",\"labels\":[\"Fig\"]}]}" "{\"answers\":[$H,{\"question\":\"Which snack?\",\"labels\":[\"Apple\"],\"other\":\"x\"}]}" \
	"{\"answers\":[$S,{\"question\":\"Which toppings?\",\"labels\":[]}]}" "{\"answers\":[$S,{\"question\":\"Which toppings?\",\"labels\":[],\"other\":\"  \"}]}" '{"plan":"approve"}'; do
	answer "$bad"
	for _ in $(seq 60); do [ -e "$dir/answer.json" ] || [ -e "$dir/claimed" ] || break; sleep 0.05; done
	check "invalid is taken away: $bad" [ ! -e "$dir/answer.json" ]
done
check "invalid: still waiting" running
check "invalid: nothing printed" silent
answer "{\"answers\":[$S,$H]}"
check "after invalid: ends" ended
check "after invalid: output" eq "$(decision)" "$(allow "$TWO" '{"Which snack?":"Apple","Which toppings?":"Ham"}')"

# Plans.
call p1 ExitPlanMode "$PLAN" >>"$T"
start "$(payload ExitPlanMode "$PLAN")"
answer '{"plan":"approve"}'
check "plan approve: ends" ended
check "plan approve: output" eq "$(decision)" "$(want --argjson i "$PLAN" '{hookEventName:"PermissionRequest",decision:{behavior:"allow",updatedInput:$i}}')"
start "$(payload ExitPlanMode "$PLAN")"
answer '{"plan":"always"}'
sleep 0.8
check "plan: any other word is refused" silent
answer '{"plan":"keep_planning","message":"Smaller steps"}'
check "plan keep: ends" ended
check "plan keep: output" eq "$(decision)" "$(want '{hookEventName:"PermissionRequest",decision:{behavior:"deny",message:"Smaller steps"}}')"

# Answered at the Mac: the result of this call, of this tool, with these questions.
start "$(payload AskUserQuestion "$ONE")"
{ call b1 Bash '{"command":"ls"}' && result b1; } >>"$T"
{ call t9 AskUserQuestion "$MULTI" && result t9; } >>"$T"
sleep 0.9
check "another call's result does not count" running
result t1 >"$tmp/line"
head -c 40 "$tmp/line" >>"$T"
sleep 0.5
check "half a line does not count" running
tail -c +41 "$tmp/line" >>"$T"
quiet_end "answered at the Mac"

call t2 ExitPlanMode "$PLAN" >>"$T"
start "$(payload ExitPlanMode "$PLAN")"
result t2 >>"$T"
quiet_end "plan answered at the Mac"

call t3 AskUserQuestion "$ONE" >>"$T"
start "$(payload AskUserQuestion "$ONE")"
rm -rf "$dir"
quiet_end "cancelled by removing the directory"

start "$(payload AskUserQuestion "$ONE")"
kill -TERM "$pid"
quiet_end "SIGTERM (Esc at the Mac)"

export AGENT_QUESTION_WAIT=1
start "$(payload AskUserQuestion "$ONE")"
quiet_end "timeout"
unset AGENT_QUESTION_WAIT

# Its parent (Claude) dies.
rm -rf "$root"
payload AskUserQuestion "$ONE" >"$tmp/in"
sleep 1 &
gone=$!
echo '{"kind":"interactive","tmux":"main:@1.%7"}' >"$CLAUDE_CONFIG_DIR/sessions/$gone.json"
# Its ps row names that process as the claude above the hook, two shells up.
cat >"$tmp/bin/ps" <<'EOF2'
#!/bin/sh
for last; do :; done
case $last in
"$GONE") echo "$GONE 1 $GONE $GONE ttys001 2.1.354" ;;
"$FAKE_CLAUDE") echo "$FAKE_CLAUDE $GONE 5 6 ttys001 zsh" ;;
*) exec /bin/ps "$@" ;;
esac
EOF2
GONE=$gone "$shell" "$hook" <"$tmp/in" >"$tmp/out" &
pid=$!
for _ in $(seq 40); do [ -z "$(ls "$root" 2>/dev/null)" ] || break; sleep 0.02; done
check "Claude two shells up: found" [ -n "$(ls "$root")" ]
wait "$gone"
for _ in $(seq 60); do running || break; sleep 0.05; done
check "Claude gone: ends" eq "$(running && echo runs)" ""
check "Claude gone: spool clean" clean

cat >"$tmp/bin/ps" <<'EOF2'
#!/bin/sh
for last; do :; done
[ "$last" = "$FAKE_CLAUDE" ] || exec /bin/ps "$@"
set -- $FAKE_ROW
echo "$FAKE_CLAUDE 1 $FAKE_CLAUDE $1 $2 $3"
EOF2

# Its call is not in the transcript: shown, not answerable, and over with the next result.
cp "$T" "$tmp/keep"
call z1 Bash '{}' >"$T"
start "$(payload AskUserQuestion "$ONE")"
check "no call: not answerable" eq "$(jq -c '[.call,.can_answer]' "$dir/request.json")" '["",false]'
answer '{"answers":[{"question":"Which snack?","labels":["Apple"]}]}'
sleep 0.8
check "no call: an answer is not taken" [ -e "$dir/answer.json" ]
result z1 >>"$T"
quiet_end "no call: ends with any result"

# A long transcript: only its end is read.
{ head -c 30000000 /dev/zero | tr '\0' x; echo; call big AskUserQuestion "$ONE"; } >"$T"
start "$(payload AskUserQuestion "$ONE")"
check "long transcript: the call is found" eq "$(jq -r .call "$dir/request.json")" big
result big >>"$T"
quiet_end "long transcript: answered at the Mac"
mv "$tmp/keep" "$T"

# Fail-open: exit 0 at once, no output, no spool.
refuse() { # name, stdin
	rm -rf "$root"
	printf '%s' "$2" | "$shell" "$hook" >"$tmp/out"
	check "$1: exit 0" eq "$?" 0
	check "$1: no output" silent
	check "$1: no spool" clean
}
refuse "empty stdin" ''
refuse "garbage" 'not json "AskUserQuestion"'
refuse "another tool" "$(payload Bash '{"command":"echo \"AskUserQuestion\""}')"
refuse "no questions" "$(payload AskUserQuestion '{"questions":[]}')"
refuse "a shape it does not know" "$(payload AskUserQuestion '{"questions":[{"question":"Q?","options":["a","b"]}]}')"
refuse "two questions with one text" "$(payload AskUserQuestion "{\"questions\":[$SNACK,$SNACK]}")"
refuse "a subagent's question" "$(payload AskUserQuestion "$ONE" '{"agent_id":"a1"}')"
refuse "another event" "$(payload AskUserQuestion "$ONE" '{"hook_event_name":"PreToolUse"}')"
refuse "no transcript" "$(payload AskUserQuestion "$ONE" "{\"transcript_path\":\"$tmp/none.jsonl\"}")"
P=$(payload AskUserQuestion "$ONE")
session '{"kind":"print","tmux":"main:@1.%7"}'
refuse "claude -p" "$P"
session '{"kind":"interactive","tmux":"main:@1.%77"}'
refuse "a claude of another pane" "$P"
session '{"kind":"interactive"}'
refuse "a session that names no pane" "$P"
rm "$CLAUDE_CONFIG_DIR/sessions/$$.json"
refuse "no session file" "$P"
session '{"kind":"interactive","tmux":"main:@1.%7"}'
FAKE_ROW="0 ?? claude" refuse "a claude without a terminal" "$P"
FAKE_ROW="5 ttys001 claude" refuse "a claude in the background" "$P"
FAKE_ROW="$$ ttys001 zsh" refuse "no claude above" "$P"
TMUX_PANE='' refuse "outside tmux" "$(payload AskUserQuestion "$ONE")"
XDG_STATE_HOME=/dev/null refuse "a state dir it cannot write" "$(payload AskUserQuestion "$ONE")"
sh=$(command -v "$shell")
printf '%s' "$(payload AskUserQuestion "$ONE")" | PATH=/nonexistent "$sh" "$hook" >"$tmp/out"
check "nothing on PATH: exit 0" eq "$?" 0
check "nothing on PATH: no output" silent

rm -rf "$tmp"
echo "$pass passed, $fail failed"
[ "$fail" = 0 ]
