#!/usr/bin/env bash
# Tests of agent-permission.sh: canned payloads, a temp XDG_STATE_HOME, no tmux and no Claude.
# Run: bash agent-permission.test.sh   (AGENT_PERMISSION_BASH=/bin/bash for macOS's bash 3.2)
here=$(cd "$(dirname "$0")" && pwd)
hook=$here/executable_agent-permission.sh
[ -f "$hook" ] || hook=$here/agent-permission.sh
shell=${AGENT_PERMISSION_BASH:-${AGENT_QUESTION_BASH:-bash}} # (one variable runs both on another bash)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/agent-permission-test.XXXXXX") || exit 1
export XDG_STATE_HOME=$tmp/state TMUX_PANE=%7
unset TMUX
root=$XDG_STATE_HOME/agent-permission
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

payload() { # tool, tool_input, extra
	local extra=${3:-}
	[ -n "$extra" ] || extra='{}'
	jq -nc --arg t "$1" --argjson i "$2" --argjson x "$extra" --arg p "$T" \
		'{session_id:"s1",transcript_path:$p,cwd:"/x",prompt_id:"p",permission_mode:"default",hook_event_name:"PermissionRequest",tool_name:$t,tool_input:$i} + $x'
}
call() { jq -nc --arg id "$1" --arg t "$2" --argjson i "$3" '{type:"assistant",message:{role:"assistant",content:[{type:"tool_use",id:$id,name:$t,input:$i}]}}'; }
result() { jq -nc --arg id "$1" '{type:"user",message:{role:"user",content:[{type:"tool_result",tool_use_id:$id,content:"x"}]}}'; }
words() { jq -nc --arg t "$1" '{type:"assistant",message:{role:"assistant",content:[{type:"text",text:$t}]}}'; }
his() { jq -nc --arg t "$1" '{type:"user",message:{role:"user",content:$t}}'; }
at() { jq -c --arg t "$1" --arg m "$2" '. + {timestamp: $t} | .message.id = $m'; }

pid='' dir=''
start() { # payload: runs the hook in the background, waits for its request
	rm -rf "$root"
	printf '%s\n' "$1" >"$tmp/in"
	"$shell" "$hook" <"$tmp/in" >"$tmp/out" &
	pid=$!
	local i
	for i in $(seq 400); do
		dir=$(echo "$root"/[0-9a-f]*)
		[ -f "$dir/request.json" ] && return 0
		sleep 0.05
	done
	no "no request appeared"
	return 1
}
answer() { printf '%s' "$1" >"$dir/.a.tmp" && mv "$dir/.a.tmp" "$dir/answer.json"; }
ended() { # exit 0, within 20 s (a busy Mac is slow)
	local i
	for i in $(seq 400); do
		kill -0 "$pid" 2>/dev/null || { wait "$pid"; return; }
		sleep 0.05
	done
	kill -9 "$pid"
	return 1
}
clean() { [ -z "$(ls -A "$root" 2>/dev/null)" ]; }
silent() { [ ! -s "$tmp/out" ]; }
running() { kill -0 "$pid" 2>/dev/null; }
quiet_end() { # name
	check "$1: ends with 0" ended
	check "$1: no output" silent
	check "$1: spool clean" clean
}
stop() { kill -TERM "$pid" && ended; }
field() { jq -c "$1" "$dir/request.json"; }
# A subagent's request. The hook runs as Claude runs it: until it has exited and nobody holds its stdout or stderr (`cat` ends).
# `pid` is then the process that stays with the request.
now_ms() { perl -MTime::HiRes=time -e 'printf "%d", time * 1000'; }
kept() { # payload
	rm -rf "$root"
	printf '%s\n' "$1" >"$tmp/in"
	local began
	began=$(now_ms)
	"$shell" "$hook" <"$tmp/in" 2>&1 | cat >"$tmp/out"
	code=${PIPESTATUS[0]} took=$(($(now_ms) - began))
	dir=$(echo "$root"/[0-9a-f]*)
	pid=$(jq .pid "$dir/request.json" 2>/dev/null)
	[ -n "$pid" ] || { no "no request beside the ended hook" && pid=999999; }
}
kept_end() { # name
	local i
	for i in $(seq 400); do running || break; sleep 0.05; done
	check "$1: its process ends" eq "$(running && echo runs)" ''
	check "$1: nothing of it is left" eq "$(pgrep -g "$pid")" ''
	check "$1: no output" silent
	check "$1: spool clean" clean
}

LS='{"command":"ls -la","description":"List the files"}'
{ his "look around"; words "Earlier words."; call t0 Bash '{"command":"pwd"}'; result t0; words "I will list the files."; call t1 Bash "$LS"; } >"$T"

start "$(payload Bash "$LS")"
check "request: fields" eq "$(jq -c '[.v,.id==($d|split("/")|last),.pane,.session_id,.tool_name,.tool_input==$i,.cwd,(.expires-.created),.pid==$p,.call,.can_note,.said,has("agent_id"),has("input_cut")]' --arg d "$dir" --argjson i "$LS" --argjson p "$pid" "$dir/request.json")" '[1,true,"%7","s1","Bash",true,"/x",570,true,"t1",true,"I will list the files.",false,false]'
check "request: modes" eq "$(stat -f %Lp "$root" "$dir" "$dir/request.json" 2>/dev/null | tr '\n' ' ')" "700 700 600 "
check "request: the hash, as the sidebar makes it (without the description)" eq "$(jq -r .input_hash "$dir/request.json")" "$(printf '%s' '{"command":"ls -la"}' | /usr/bin/openssl dgst -sha256 -r | cut -c1-32)"
sleep 0.5
check "waits" running

# Only a deny with words. Everything else is taken away, and the request stays open.
for bad in 'garbage' '{}' '[]' '{"deny":true}' '{"deny":true,"message":""}' '{"deny":true,"message":" \n "}' '{"deny":false,"message":"x"}' '{"deny":"true","message":"x"}' \
	'{"deny":true,"message":5}' '{"allow":true}' '{"behavior":"allow"}' '{"allow":true,"message":"x"}' '{"deny":true,"message":"x","updatedPermissions":[]}' \
	'{"deny":true,"message":"x","updatedInput":{}}' '{"deny":true,"message":"x","behavior":"allow"}' "{\"deny\":true,\"message\":\"$(head -c 4001 /dev/zero | tr '\0' x)\"}"; do
	answer "$bad"
	for _ in $(seq 100); do [ -e "$dir/answer.json" ] || [ -e "$dir/claimed" ] || break; sleep 0.05; done
	check "refused, taken away: ${bad:0:60}" [ ! -e "$dir/answer.json" ]
done
check "refused: still waiting" running
check "refused: nothing printed" silent
# Only a file: a link or a pipe is not read, and not written to.
echo '{"deny":true,"message":"x"}' >"$tmp/target"
cp "$tmp/target" "$tmp/target.keep"
ln -s "$tmp/target" "$dir/answer.json"
sleep 0.9
check "a link is no answer: still open" running
check "a link is no answer: not written to" cmp -s "$tmp/target" "$tmp/target.keep"
rm "$dir/answer.json"
mkfifo "$dir/answer.json"
sleep 0.9
check "a pipe is no answer: left alone" [ -p "$dir/answer.json" ]
check "a pipe is no answer: silent" silent
rm "$dir/answer.json"

exec 5<"$(answer '{"deny":true,"message":"  Use $(id) \"rg\" instead.\nNot `ls` \n"}'; ls "$dir"/answer.json "$dir"/claimed 2>/dev/null | head -1)"
check "note: ends" ended
check "note: output" eq "$(jq -cS . "$tmp/out")" '{"hookSpecificOutput":{"decision":{"behavior":"deny","message":"Use $(id) \"rg\" instead.\nNot `ls`"},"hookEventName":"PermissionRequest"}}'
check "note: spool clean" clean
check "note: marked printed" eq "$(tail -n 1 <&5)" printed
exec 5<&-
check "no other answer is in the file" eq "$(grep -ciE '"allow"|updatedPermissions|updatedInput|setMode|addRules' "$hook")" 0

# Its result in the transcript: answered at the Mac.
start "$(payload Bash "$LS")"
{ call b1 Read '{"file_path":"/x/a"}' && result b1; } >>"$T"
sleep 0.9
check "another call's result does not count" running
result t1 >"$tmp/line"
head -c 40 "$tmp/line" >>"$T"
sleep 0.5
check "half a line does not count" running
tail -c +41 "$tmp/line" >>"$T"
quiet_end "answered at the Mac"

# Claude may have filled in a default; another call of the same tool is not it.
{ his go; words "Two edits."; call e1 Edit '{"file_path":"/x/a","old_string":"a","new_string":"b"}'; call e2 Edit '{"file_path":"/x/a","old_string":"c","new_string":"d"}'; } >"$T"
start "$(payload Edit '{"file_path":"/x/a","old_string":"a","new_string":"b","replace_all":false}')"
check "the call with this input" eq "$(field '[.call,.said]')" '["e1","Two edits."]'
stop

# Not found: offered all the same, no other result ends it, and it takes a note. What was said before is of another turn.
{ his go; words "Now this."; call z1 Bash '{"command":"other"}'; } >"$T"
start "$(payload Bash "$LS")"
check "no call: offered" eq "$(field '[.call,.can_note,.said]')" '["",true,null]'
result z1 >>"$T"
sleep 0.9
check "no call: another result does not end it" running
answer '{"deny":true,"message":"no"}'
check "no call: a note is taken" ended
check "no call: the note" eq "$(jq -r .hookSpecificOutput.decision.message "$tmp/out")" no
# As Claude Code 2.1.358 does it: the call is written down when the dialog is over, just before its result.
start "$(payload Bash "$LS")"
{ call z2 Bash '{"command":"ls -la /"}'; result z2; call z3 Read "$LS"; result z3; } >>"$T"
sleep 0.9
check "a later call: another input or tool is not it" running
call z4 Bash "$LS" >>"$T"
sleep 0.9
check "a later call: no result yet" running
result z4 >>"$T"
quiet_end "a later call, and its result"
start "$(payload Edit '{"file_path":"/x/a","old_string":"a","new_string":"b","replace_all":false}')"
{ call z5 Edit '{"file_path":"/x/a","old_string":"a","new_string":"b"}'; result z5; } >>"$T"
quiet_end "a later call without the defaults"
start "$(payload Read '{"file_path":"/x/a"}')"
{ call z6 Read '{"file_path":"/x/a","offset":5,"limit":9}'; result z6; call z7 Read '{}'; result z7; } >>"$T"
sleep 0.9
check "a call with more arguments than the request is not it" running
{ call z8 Read '{"file_path":"/x/a"}'; result z8; } >>"$T"
quiet_end "a later call, no more and no less"
start "$(payload Bash "$LS")"
{ call z9 Bash '{"command":"ls -la","timeout":9}'; result z9; } >>"$T"
sleep 0.9
check "a command with a timeout is not the one without" running
{ call y1 Bash '{"command":"ls -la","description":"In other words"}'; result y1; } >>"$T"
quiet_end "a command is the same with another description"
start "$(payload Bash "$LS" "{\"transcript_path\":\"$tmp/none.jsonl\"}")"
check "no transcript: offered" eq "$(field '[.call,.transcript,has("said")]')" '["","",false]'
sleep 0.9
check "no transcript: waits" running
stop

# Calls that were left without a result are not this one, and words of an earlier turn are not its words.
session '{"kind":"interactive","tmux":"main:@1.%7","startedAt":1797000000000}'
old=2026-12-01T10:00:00.123Z new=2026-12-20T10:00:00.123Z
found() { # name, [call, said]
	start "$(payload Bash "$LS")"
	check "$1" eq "$(field '[.call,.said]')" "$2"
	stop
}
{ words "Old." | at "$new" m1; call o1 Bash "$LS" | at "$new" m1; his "go on"; } >"$T"
found "orphan: the user went on" '["",null]'
{ call o1 Bash "$LS" | at "$new" m1; call o2 Read '{}' | at "$new" m2; } >"$T"
found "orphan: Claude went on" '["",null]'
call o1 Bash "$LS" | at "$old" m1 >"$T"
found "orphan: from before this Claude" '["",null]'
{ words "Both." | at "$new" m4; call o4 Bash "$LS" | at "$new" m4; call o5 Read '{}' | at "$new" m4; result o5; his note | jq -c '.isMeta = true'; } >"$T"
found "other tools of its message ran first" '["o4","Both."]'
session '{"kind":"interactive","tmux":"main:@1.%7"}'

# A subagent's: its call is in its own session file.
mkdir -p "$tmp/s1/subagents"
SUB=$tmp/s1/subagents/agent-a1b2.jsonl
{ words "Sub words."; call k1 Bash "$LS"; } | jq -c '.isSidechain = true' >"$SUB"
call m1 Task '{"prompt":"x"}' >"$T"
SUBS=$(payload Bash "$LS" '{"agent_id":"a1b2","agent_type":"general"}')
kept "$SUBS"
check "subagent: the hook exits with 0" eq "$code" 0
check "subagent: and at once ($took ms)" [ "$took" -le 3000 ] # some 0.2 s; a busy Mac is slow
check "subagent: it prints nothing" silent
check "subagent: its own file" eq "$(jq -c '[.agent_id,.call,.said,.transcript==$t]' --arg t "$SUB" "$dir/request.json")" '["a1b2","k1","Sub words.",true]'
check "subagent: takes no note" eq "$(field .can_note)" false
check "subagent: the process that stays is the one it names" eq "$(field .pid_start)" "$(LC_ALL=C TZ=UTC0 /bin/ps -o lstart= -p "$pid" | jq -R .)"
check "subagent: in a process group of its own" eq "$(/bin/ps -o pgid= -p "$pid" | tr -d ' ')" "$pid"
check "subagent: that is all there is" eq "$(pgrep -g "$pid")" "$pid"
result m1 >>"$T"
sleep 0.6
check "subagent: the main file says nothing of it" running
# A note that comes all the same is refused, not lost: Claude would never hear of it.
exec 5<"$(answer '{"deny":true,"message":"no"}'; ls "$dir"/answer.json "$dir"/claimed 2>/dev/null | head -1)"
for _ in $(seq 100); do [ -e "$dir/answer.json" ] || [ -e "$dir/claimed" ] || break; sleep 0.05; done
check "subagent: a note is refused" eq "$(tail -n 1 <&5)" rejected
exec 5<&-
check "subagent: and the request stays" running
result k1 >>"$SUB"
kept_end "subagent: answered at the Mac"
kept "$SUBS" # (its call has a result now, so this is the next one, not written down yet)
{ call k2 Bash "$LS"; result k2; } | jq -c '.isSidechain = true' >>"$SUB"
kept_end "subagent: a later call, and its result"
kept "$SUBS"
rm -rf "$dir"
kept_end "subagent: cancelled by removing the directory"
kept "$SUBS"
kill -TERM "$pid"
kept_end "subagent: SIGTERM"
AGENT_PERMISSION_WAIT=3 kept "$SUBS"
check "subagent: its time" eq "$(field '.expires - .created')" 3
expires=$(field .expires)
kept_end "subagent: its own time"
check "subagent: not before it" [ "$(date +%s)" -ge "$expires" ]
kept "$(payload Bash "$LS" '{"agent_id":"../../x"}')"
check "a strange agent id names no file" eq "$(field '[.transcript,.call]')" '["",""]'
kill -TERM "$pid"
kept_end "a strange agent id"
kept "$(payload Bash "$LS" '{"agent_id":7}')"
check "an agent id that is no text: a subagent's too" eq "$(field .can_note)" false
kill -TERM "$pid"
kept_end "an agent id that is no text"
start "$(payload mcp__x__y '{"agent_id":"a1b2"}')"
check "an argument of that name makes no subagent" eq "$(field '[.can_note,.pid]')" "[true,$pid]"
stop
# Called off while the request is being made: nothing comes of it. (A slow jq holds it up.)
printf '#!/bin/sh\nsleep 0.3\nexec %s "$@"\n' "$(command -v jq)" >"$tmp/bin/jq" && chmod +x "$tmp/bin/jq"
cp "$hook" "$tmp/called-off.sh"
rm -rf "$root"
printf '%s\n' "$SUBS" >"$tmp/in"
"$shell" "$tmp/called-off.sh" <"$tmp/in" >"$tmp/out" &
pid=$!
sleep 0.9
kill -TERM "$pid"
check "subagent, called off early: exits with 0" ended
for _ in $(seq 100); do pgrep -f "$tmp/called-off.sh" >/dev/null || break; sleep 0.05; done
check "subagent, called off early: nothing is left" eq "$(pgrep -f "$tmp/called-off.sh")" ''
check "subagent, called off early: spool clean" clean
rm "$tmp/bin/jq"

{ his go; call t1 Bash "$LS"; } >"$T"
start "$(payload Bash "$LS")"
rm -rf "$dir"
quiet_end "cancelled by removing the directory"
start "$(payload Bash "$LS")"
kill -TERM "$pid"
quiet_end "SIGTERM (Esc at the Mac)"

# A huge input stays cheap, is cut, and is told apart by its hash.
{ head -c 3000000 /dev/zero | tr '\0' ' '; echo x; } >"$tmp/big"
jq -nc --rawfile c "$tmp/big" --arg p "$T" '{session_id:"s1",transcript_path:$p,cwd:"/x",hook_event_name:"PermissionRequest",tool_name:"Bash",tool_input:{command:("cat <<X\n" + $c),nested:[{a:$c}]}}' >"$tmp/huge"
began=$SECONDS
rm -rf "$root"
"$shell" "$hook" <"$tmp/huge" >"$tmp/out" &
pid=$!
for _ in $(seq 400); do dir=$(echo "$root"/[0-9a-f]*); [ -f "$dir/request.json" ] && break; sleep 0.05; done
check "huge: in time ($((SECONDS - began)) s)" [ "$((SECONDS - began))" -le 15 ]
check "huge: cut, and it says so" eq "$(field '[(.tool_input.command|length),(.tool_input.nested[0].a|length),.input_cut,(.input_hash|length)]')" '[20000,20000,true,32]'
check "huge: a small file" [ "$(stat -f %z "$dir/request.json" 2>/dev/null || stat -c %s "$dir/request.json")" -lt 50000 ]
stop

export AGENT_PERMISSION_WAIT=1
rm -rf "$root"
payload Bash "$LS" >"$tmp/in"
"$shell" "$hook" <"$tmp/in" >"$tmp/out" &
pid=$! # (not `start`: on a busy Mac that second is over once the request is made, and it is gone before a look at it)
quiet_end "timeout"
AGENT_PERMISSION_WAIT=3
start "$(payload Bash "$LS")"
expires=$(jq .expires "$dir/request.json")
quiet_end "its own time"
late=$(($(date +%s) - expires))
check "ends at expires, not before ($late s)" [ "$late" -ge 0 ]
check "ends at expires, not long after ($late s)" [ "$late" -le 5 ]
for w in 86370:86370 0086370:86370 1e9:570 -5:570 99999999999:570 :570; do
	AGENT_PERMISSION_WAIT=${w%%:*}
	start "$(payload Bash "$LS")"
	check "AGENT_PERMISSION_WAIT=${w%%:*}" eq "$(jq -c '[.expires - .created, (now - .created | . >= 0 and . < 30)]' "$dir/request.json")" "[${w##*:},true]"
	stop
done

# A wait of hours: from its first tick on this hook cannot fork, and it goes on ticking all the same.
cat >"$tmp/nofork" <<'EOF2'
keep=$(ulimit -S -u) ticks=0
kill() {
	ulimit -S -u 1
	ticks=$((ticks + 1))
	echo "$ticks" >"$TICKS"
	builtin kill "$@"
}
rm() {
	ulimit -S -u "$keep"
	command rm "$@"
}
EOF2
export TICKS=$tmp/ticks AGENT_PERMISSION_WAIT=86370
check "the guard stops a fork" eq "$(BASH_ENV=$tmp/nofork /bin/bash -c 'kill -0 $$; x=$(echo forked); echo "<$x>"' 2>/dev/null | grep -c forked)" 0
export BASH_ENV=$tmp/nofork
start "$(payload Bash "$LS")"
unset BASH_ENV
echo '{"type":"assistant","message":{"content":[]}}' >>"$T" # the transcript grows meanwhile
for _ in $(seq 400); do [ "$(cat "$TICKS" 2>/dev/null || echo 0)" -lt 6 ] || break; sleep 0.05; done
check "waits without a fork" [ "$(cat "$TICKS")" -ge 6 ]
kill -TERM "$pid"
quiet_end "a wait of hours, ended"
rm -f "$TICKS"
export BASH_ENV=$tmp/nofork
kept "$SUBS"
unset BASH_ENV
for _ in $(seq 400); do [ "$(cat "$TICKS" 2>/dev/null || echo 0)" -lt 6 ] || break; sleep 0.05; done
check "subagent: waits without a fork" [ "$(cat "$TICKS")" -ge 6 ]
check "subagent: for hours" eq "$(field '.expires - .created')" 86370
kill -TERM "$pid"
kept_end "subagent: a wait of hours, ended"
unset AGENT_PERMISSION_WAIT TICKS

# Its parent (Claude) dies.
rm -rf "$root"
payload Bash "$LS" >"$tmp/in"
sleep 2 &
gone=$!
echo '{"kind":"interactive","tmux":"main:@1.%7"}' >"$CLAUDE_CONFIG_DIR/sessions/$gone.json"
# Its ps row names that process as the claude above the hook, two shells up.
cat >"$tmp/bin/ps" <<'EOF2'
#!/bin/sh
for last; do :; done
case $last in
"$GONE") echo "$GONE 1 $GONE $GONE ttys001 2.1.358" ;;
"$FAKE_CLAUDE") echo "$FAKE_CLAUDE $GONE 5 6 ttys001 zsh" ;;
*) exec /bin/ps "$@" ;;
esac
EOF2
GONE=$gone "$shell" "$hook" <"$tmp/in" >"$tmp/out" &
pid=$!
for _ in $(seq 100); do [ -z "$(ls "$root" 2>/dev/null)" ] || break; sleep 0.02; done
check "Claude two shells up: found" [ -n "$(ls "$root")" ]
wait "$gone"
for _ in $(seq 100); do running || break; sleep 0.05; done
check "Claude gone: ends" eq "$(running && echo runs)" ""
check "Claude gone: spool clean" clean
sleep 3 &
gone=$!
echo '{"kind":"interactive","tmux":"main:@1.%7"}' >"$CLAUDE_CONFIG_DIR/sessions/$gone.json"
GONE=$gone kept "$SUBS"
check "subagent: Claude is the one above the hook that has ended" eq "$(field .claude)" "$gone"
check "subagent: Claude there: waits" running
wait "$gone"
kept_end "subagent: Claude gone"
cat >"$tmp/bin/ps" <<'EOF2'
#!/bin/sh
for last; do :; done
[ "$last" = "$FAKE_CLAUDE" ] || exec /bin/ps "$@"
set -- $FAKE_ROW
echo "$FAKE_CLAUDE 1 $FAKE_CLAUDE $1 $2 $3"
EOF2

# In another session, or without its files: it ends.
{ his go; call u1 Bash "$LS"; } >"$T"
S1='{"kind":"interactive","tmux":"main:@1.%7","sessionId":"aaaa-1","status":"waiting"}'
session "$S1"
start "$(payload Bash "$LS")"
: >"$CLAUDE_CONFIG_DIR/sessions/$$.json" # caught in the middle of a write
sleep 0.35
session "$S1"
sleep 1.5
check "the same session: still open" running
session "${S1/aaaa-1/bbbb-2}"
quiet_end "another session"
session "$S1"
start "$(payload Bash "$LS")"
rm "$CLAUDE_CONFIG_DIR/sessions/$$.json"
quiet_end "no session file any more"
session "$S1"
start "$(payload Bash "$LS")"
cp "$T" "$tmp/other" && mv "$tmp/other" "$T"
quiet_end "the transcript was replaced"
session '{"kind":"interactive","tmux":"main:@1.%7"}'

# Fail-open: exit 0 at once, no output, no spool.
refuse() { # name, stdin
	rm -rf "$root"
	printf '%s' "$2" | "$shell" "$hook" >"$tmp/out"
	check "$1: exit 0" eq "$?" 0
	check "$1: no output" silent
	check "$1: no spool" clean
}
refuse "empty stdin" ''
refuse "garbage" 'not json'
refuse "a question" "$(payload AskUserQuestion '{"questions":[]}')"
refuse "a plan" "$(payload ExitPlanMode '{"plan":"x"}')"
refuse "no tool name" "$(payload '' '{}')"
refuse "an input that is no object" "$(payload Bash '"ls"')"
refuse "another event" "$(payload Bash "$LS" '{"hook_event_name":"PreToolUse"}')"
P=$(payload Bash "$LS")
session '{"kind":"print","tmux":"main:@1.%7"}'
refuse "claude -p" "$P"
session '{"kind":"interactive","tmux":"main:@1.%77"}'
refuse "a claude of another pane" "$P"
session '{"kind":"interactive"}'
refuse "a session that names no pane" "$P"
rm "$CLAUDE_CONFIG_DIR/sessions/$$.json"
refuse "no session file" "$P"
session '{"kind":"interactive","tmux":"main:@1.%7"}'
FAKE_ROW="0 ?? claude" refuse "a subagent of a claude without a terminal" "$SUBS"
refuse "a subagent's question" "$(payload AskUserQuestion '{"questions":[]}' '{"agent_id":"a1b2"}')"
FAKE_ROW="0 ?? claude" refuse "a claude without a terminal" "$P"
FAKE_ROW="5 ttys001 claude" refuse "a claude in the background" "$P"
FAKE_ROW="$$ ttys001 zsh" refuse "no claude above" "$P"
TMUX_PANE='' refuse "outside tmux" "$P"
XDG_STATE_HOME=/dev/null refuse "a state dir it cannot write" "$P"
sh=$(command -v "$shell")
printf '%s' "$P" | PATH=/nonexistent "$sh" "$hook" >"$tmp/out"
check "nothing on PATH: exit 0" eq "$?" 0
check "nothing on PATH: no output" silent
printf '%s' "$SUBS" | PATH=/nonexistent "$sh" "$hook" >"$tmp/out"
check "nothing on PATH, a subagent: exit 0" eq "$?" 0
check "nothing on PATH, a subagent: no output" silent

# Two equal calls, two dialogs. Whose hook is whose nobody can tell: neither ends before both are over.
twins() { # name, the calls are there before
	rm -rf "$root"
	his go >"$T"
	[ -z "$2" ] || { call w1 Bash "$LS" m9; call w2 Bash "$LS" m9; } >>"$T"
	payload Bash "$LS" >"$tmp/in"
	"$shell" "$hook" <"$tmp/in" >"$tmp/out1" &
	local one=$! two i
	"$shell" "$hook" <"$tmp/in" >"$tmp/out2" &
	two=$!
	for i in $(seq 400); do
		[ "$(cat "$root"/[0-9a-f]*/request.json 2>/dev/null | wc -l)" -eq 2 ] && break
		sleep 0.05
	done
	sleep 1.2 # both saw the other
	[ -n "$2" ] || call w1 Bash "$LS" m9 >>"$T"
	result w1 >>"$T"
	sleep 1.2
	pid=$one
	check "$1: one result does not end the first" running
	pid=$two
	check "$1: nor the second" running
	if [ -n "$3" ]; then # the first took a note: its own result is not the other's
		dir=$(grep -l "\"pid\":$one," "$root"/[0-9a-f]*/request.json)
		dir=${dir%/request.json}
		answer '{"deny":true,"message":"no"}'
		pid=$one
		check "$1: a note" ended
		sleep 1.2
		pid=$two
		check "$1: the other one stays" running
	fi
	[ -n "$2" ] || call w2 Bash "$LS" m9 >>"$T"
	result w2 >>"$T"
	pid=$one
	[ -n "$3" ] || check "$1: both results end the first" ended
	pid=$two
	check "$1: and the second" ended
	check "$1: spool clean" clean
}
twins "two equal calls" '' ''
# Another agent's equal request in the same pane has its results in another file: it is not counted.
his go >"$T"
his go | jq -c '.isSidechain = true' >"$SUB"
start "$(payload Bash "$LS")"
main=$pid
payload Bash "$LS" '{"agent_id":"a1b2"}' >"$tmp/in2"
"$shell" "$hook" <"$tmp/in2" >"$tmp/out2"
pid=$(jq 'select(.agent_id).pid' "$root"/[0-9a-f]*/request.json)
check "a name for each agent" eq "$(cd "$root" && ls -d */equal-* | cut -d/ -f2 | cut -d- -f1-3 | sort | tr '\n' ' ')" "equal-7-a1b2 equal-7-main "
sleep 1.2
{ call s1 Bash "$LS"; result s1; } | jq -c '.isSidechain = true' >>"$SUB"
for _ in $(seq 400); do running || break; sleep 0.05; done
check "a subagent's equal request: its own result ends it" eq "$(running && echo runs)" ''
sleep 0.6
pid=$main
check "a subagent's equal request: the main one stays" running
{ call s2 Bash "$LS"; result s2; } >>"$T"
quiet_end "a subagent's equal request: and ends with its own"
twins "two equal calls, one with a note" '' note
twins "two equal calls, in the transcript before" there ''

# The very input counts before one that only does not differ.
{ his go; call v1 Bash '{"command":"ls -la","description":"List the files","timeout":9}' m9; call v2 Bash "$LS" m9; } >"$T"
start "$(payload Bash "$LS")"
check "the very input first" eq "$(field .call)" '"v2"'
stop
{ his go; call v1 Bash '{"command":"ls -la","timeout":9}' m9; call v2 Bash '{"command":"ls -la","timeout":8}' m9; } >"$T"
start "$(payload Bash "$LS")"
check "two that could be it: neither" eq "$(field .call)" '""'
stop
rm -rf "$tmp"
echo "$pass passed, $fail failed"
[ "$fail" = 0 ]
