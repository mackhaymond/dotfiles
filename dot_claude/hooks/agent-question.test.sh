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

# Skipped: Claude is told so, and goes on.
start "$(payload AskUserQuestion "$ONE")"
check "skip: the request says it is taken" eq "$(jq -c .can_skip "$dir/request.json")" true
for bad in '{"skip":false}' '{"skip":"true"}' '{"skip":true,"answers":[]}' '{"skip":true,"updatedPermissions":[]}'; do
	answer "$bad"
	for _ in $(seq 60); do [ -e "$dir/answer.json" ] || [ -e "$dir/claimed" ] || break; sleep 0.05; done
	check "no skip, taken away: $bad" [ ! -e "$dir/answer.json" ]
done
check "no skip: nothing printed" silent
answer '{"skip":true}'
check "skip: ends" ended
check "skip: output" eq "$(decision)" '{"decision":{"behavior":"deny","message":"The user skipped this question."},"hookEventName":"PermissionRequest"}'
check "skip: spool clean" clean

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

# Plans: only what a paired phone signed behind Face ID, for this plan, now.
O=/usr/bin/openssl
export MOBILE_GATEWAY_STATE=$tmp/gateway
mkdir -p "$MOBILE_GATEWAY_STATE"
new_key() { # name -> $tmp/<name>.pem, prints the raw public point
	$O ecparam -name prime256v1 -genkey -noout -out "$tmp/$1.pem" 2>/dev/null
	$O ec -in "$tmp/$1.pem" -pubout -outform DER 2>/dev/null | tail -c 65 | base64
}
jq -n --arg c "$(new_key face)" --arg d "$(new_key plain)" --arg o "$(new_key old)" '{v:1,devices:[
	{id:"dev_1",name:"iPhone",device_key:$d,confirm_key:$c,created_at:1,revoked_at:null},
	{id:"dev_old",name:"Old",device_key:$d,confirm_key:$o,created_at:1,revoked_at:5}]}' >"$MOBILE_GATEWAY_STATE/devices.json"
hash() { $O dgst -sha256 -r | cut -d' ' -f1; }
PLANFILE=$tmp/plan.md
printf '# Do it\nthen “rest”\n' >"$PLANFILE"
PLAN=$(jq -nc --rawfile p "$PLANFILE" --arg f "$PLANFILE" '{plan:$p,planFilePath:$f}')
PLAN_HASH=$(hash <"$PLANFILE")
SHOWN_HASH=$(printf %s "$(cat "$PLANFILE")" | hash) # the phone's text: no line end after it
# body_of plan [extra object]: the body for the open request. sign body: the whole answer file.
# KEY, DEV, TS, NONCE, PREFIX, ROUTE change one thing about the signature.
body_of() { jq -nc --arg id "q${dir##*/}" --arg p "$1" --arg h "$PLAN_HASH" --arg s "$SHOWN_HASH" --argjson x "${2:-null}" '{prompt_id:$id,plan:$p,plan_sha256:$s,plan_source_sha256:$h} + ($x // {})'; }
sign() {
	local ts=${TS:-$(date +%s)} route=${ROUTE:-/v1/agents/%4013/answer} nonce=${NONCE:-$($O rand -hex 11)} sig
	sig=$(printf "${PREFIX-confirm\n}POST\n%s\n%s\n%s\n%s" "$route" "$ts" "$nonce" "$(printf %s "$1" | hash)" | $O dgst -sha256 -sign "$tmp/${KEY:-face}.pem" | base64)
	jq -nc --arg b "$1" --arg s "$sig" --arg t "$ts" --arg n "$nonce" --arg r "$route" --arg d "${DEV:-dev_1}" \
		'{plan:"approve",signed:{device:$d,method:"POST",path:$r,timestamp:$t,nonce:$n,body:$b,confirm_signature:$s}}'
}
refused() { # name, answer
	answer "$2"
	for _ in $(seq 100); do [ -e "$dir/answer.json" ] || [ -e "$dir/claimed" ] || break; sleep 0.05; done
	check "plan refused, still open: $1" running
	check "plan refused, nothing printed: $1" silent
	check "plan refused, taken away: $1" [ ! -e "$dir/claimed" ]
}
call p1 ExitPlanMode "$PLAN" >>"$T"

start "$(payload ExitPlanMode "$PLAN")"
good=$(sign "$(body_of approve)")
refused "unsigned" '{"plan":"approve"}'
refused "unsigned keep planning" '{"plan":"keep_planning","message":"x"}'
refused "another key" "$(KEY=old sign "$(body_of approve)")"
refused "the device key, which asks for no face" "$(KEY=plain sign "$(body_of approve)")"
refused "a request signature in place of a confirm one" "$(PREFIX='' sign "$(body_of approve)")"
refused "an unknown phone" "$(DEV=dev_9 sign "$(body_of approve)")"
refused "a revoked phone" "$(KEY=old DEV=dev_old sign "$(body_of approve)")"
refused "an old signature" "$(TS=$(($(date +%s) - 200)) sign "$(body_of approve)")"
refused "a signature of tomorrow" "$(TS=$(($(date +%s) + 86400)) sign "$(body_of approve)")"
refused "another route" "$(ROUTE=/v1/agents/%4013/message sign "$(body_of approve)")"
refused "a route with a second line" "$(ROUTE=$'/v1/agents/x/answer\n1' sign "$(body_of approve)")"
refused "another prompt" "$(sign "$(body_of approve '{"prompt_id":"q0000000000000000"}')")"
refused "another plan" "$(sign "$(body_of approve "{\"plan_source_sha256\":\"$(printf x | hash)\"}")")"
refused "a plan he was shown shortened" "$(sign "$(body_of approve "{\"plan_sha256\":\"$(printf x | hash)\"}")")"
refused "a plan he was shown no text of" "$(sign "$(body_of approve | jq -c 'del(.plan_sha256)')")"
check "a plan cannot be skipped: not offered" eq "$(jq -c .can_skip "$dir/request.json")" false
refused "a skip" '{"skip":true}'
refused "a signed skip" "$(sign "$(jq -nc --arg id "q${dir##*/}" --arg h "$PLAN_HASH" --arg s "$SHOWN_HASH" '{prompt_id:$id,skip:true,plan_sha256:$s,plan_source_sha256:$h}')")"
refused "any other word" "$(sign "$(body_of always)")"
refused "an approval with a message" "$(sign "$(body_of approve '{"message":"but"}')")"
refused "a body changed after signing" "$(sign "$(body_of keep_planning)" | jq -c --arg b "$(body_of approve)" '.signed.body = $b')"
refused "a time changed after signing" "$(jq -c '.signed.timestamp |= (tonumber + 1 | tostring)' <<<"$good")"
refused "a phone changed after signing" "$(jq -c '.signed.device = "dev_old"' <<<"$good")"
# A signed answer counts once, whatever came of it: this one is refused for want of the paired phones, and
# copied back once they are there again.
mv "$MOBILE_GATEWAY_STATE/devices.json" "$tmp/devices.keep"
once=$(sign "$(body_of approve)")
refused "no paired phones" "$once"
mv "$tmp/devices.keep" "$MOBILE_GATEWAY_STATE/devices.json"
refused "a copy of an answer that was here before" "$once"
# Only a file: a link or a pipe is not read, and not written to.
sign "$(body_of approve)" >"$tmp/target"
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
# request.json proves nothing: the plan is the one Claude gave the hook.
jq -c '.tool_input.plan = "# Something else"' "$dir/request.json" >"$tmp/r" && cat "$tmp/r" >"$dir/request.json"
answer "$(sign "$(body_of approve '{"message":null}' | jq -c 'del(.message)')")"
check "plan approve: ends" ended
check "plan approve: output" eq "$(decision)" "$(want --argjson i "$PLAN" '{hookEventName:"PermissionRequest",decision:{behavior:"allow",updatedInput:$i}}')"
check "plan approve: no permission update" eq "$(grep -ciE 'updatedPermissions|setMode|addRules' "$tmp/out")" 0
check "plan approve: spool clean" clean

start "$(payload ExitPlanMode "$PLAN")"
refused "the signed answer of an earlier dialog" "$good"
answer "$(sign "$(body_of keep_planning '{"message":"Smaller “steps”"}')")"
check "plan keep: ends" ended
check "plan keep: output" eq "$(decision)" "$(want '{hookEventName:"PermissionRequest",decision:{behavior:"deny",message:"Smaller “steps”"}}')"

start "$(payload ExitPlanMode "$PLAN")"
answer "$(sign "$(body_of keep_planning)")"
check "plan keep, no words: ends" ended
check "plan keep, no words: output" eq "$(jq -r '.hookSpecificOutput.decision | .behavior + " " + .message[:34]' "$tmp/out")" "deny The user wants to keep planning (a"

# Claude reads the plan's file again: another text there is not what was shown.
start "$(payload ExitPlanMode "$PLAN")"
echo '# Something else' >"$PLANFILE"
exec 5<"$(answer "$(sign "$(body_of approve)")"; ls "$dir"/answer.json "$dir"/claimed 2>/dev/null | head -1)"
quiet_end "plan file changed: only the Mac answers"
check "plan file changed: marked" eq "$(tail -n 1 <&5)" changed
exec 5<&-
start "$(payload ExitPlanMode "$PLAN")"
rm "$PLANFILE"
answer "$(sign "$(body_of approve)")"
quiet_end "plan file gone: only the Mac answers"

printf '# Do it\nthen “rest”\n' >"$PLANFILE"

# White space is what JavaScript's trim() takes: a message of nothing else is none, and the ends go.
nbsp=$'\xc2\xa0' bom=$'\xef\xbb\xbf' nel=$'\xc2\x85' zwsp=$'\xe2\x80\x8b' ideo=$'\xe3\x80\x80'
default=$(sed -n 's/.*else "\(The user wants to keep planning[^"]*\)".*/\1/p' "$hook")
check "the default words" [ -n "$default" ]
while IFS='|' read -r name said want; do
	start "$(payload ExitPlanMode "$PLAN")"
	answer "$(sign "$(body_of keep_planning "$(jq -nc --arg m "$said" '{message:$m}')")")"
	check "message, $name: ends" ended
	check "message, $name" eq "$(jq -r .hookSpecificOutput.decision.message "$tmp/out")" "$want"
done <<EOF2
only a BOM|$bom|$default
exotic spaces|$nbsp$ideo $bom|$default
NEL is no space there|$nel|$nel
nor is a zero-width one|$zwsp|$zwsp
trimmed|$ideo Smaller${nbsp}steps $bom|Smaller${nbsp}steps
EOF2

# What the gateway cuts is not approved here either; it can be sent back.
long() { # characters: a dialog with such a plan
	head -c "$1" /dev/zero | tr '\0' x >"$PLANFILE"
	LONG=$(jq -nc --rawfile p "$PLANFILE" --arg f "$PLANFILE" '{plan:$p,planFilePath:$f}')
	PLAN_HASH=$(hash <"$PLANFILE") SHOWN_HASH=$(hash <"$PLANFILE")
	call "l$1" ExitPlanMode "$LONG" >>"$T"
	start "$(payload ExitPlanMode "$LONG")"
}
keep_hashes="$PLAN_HASH $SHOWN_HASH"
long 24001
refused "a plan over the limit" "$(sign "$(body_of approve)")"
answer "$(sign "$(body_of keep_planning)")"
check "a plan over the limit goes back: ends" ended
check "a plan over the limit goes back" eq "$(jq -r .hookSpecificOutput.decision.behavior "$tmp/out")" deny
long 24000
answer "$(sign "$(body_of approve)")"
check "a plan at the limit: ends" ended
check "a plan at the limit: approved" eq "$(jq -r .hookSpecificOutput.decision.behavior "$tmp/out")" allow
read -r PLAN_HASH SHOWN_HASH <<<"$keep_hashes"

# Claude did not say which file the plan is in: it cannot be checked, so it is not approved; the dialog stays.
printf '# Do it\nthen “rest”\n' >"$PLANFILE"
for bare in "$(jq -c 'del(.planFilePath)' <<<"$PLAN")" "$(jq -c '.planFilePath = ""' <<<"$PLAN")"; do
	call "f${#bare}" ExitPlanMode "$bare" >>"$T"
	start "$(payload ExitPlanMode "$bare")"
	refused "no plan file" "$(sign "$(body_of approve)")"
	answer "$(sign "$(body_of keep_planning '{"message":"Go on"}')")"
	check "no plan file, sent back: ends" ended
	check "no plan file, sent back" eq "$(jq -r .hookSpecificOutput.decision.message "$tmp/out")" "Go on"
done

# No plan text: nothing is taken.
call p2 ExitPlanMode '{}' >>"$T"
start "$(payload ExitPlanMode '{}')"
refused "a plan without text" "$(sign "$(body_of approve)")"
kill -TERM "$pid" && ended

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

# `expires` is the time it ends, however long the wait.
AGENT_QUESTION_WAIT=3
start "$(payload AskUserQuestion "$ONE")"
expires=$(jq .expires "$dir/request.json")
quiet_end "its own time"
late=$(($(date +%s) - expires))
check "ends at expires, not before ($late s)" [ "$late" -ge 0 ]
check "ends at expires, not long after ($late s)" [ "$late" -le 5 ]
for w in 86370:86370 0086370:86370 1e9:570 -5:570 99999999999:570 :570; do
	AGENT_QUESTION_WAIT=${w%%:*}
	start "$(payload AskUserQuestion "$ONE")"
	check "AGENT_QUESTION_WAIT=${w%%:*}" eq "$(jq -c '[.expires - .created, (now - .created | . >= 0 and . < 30)]' "$dir/request.json")" "[${w##*:},true]"
	kill -TERM "$pid"
	ended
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
export TICKS=$tmp/ticks AGENT_QUESTION_WAIT=86370
check "the guard stops a fork" eq "$(BASH_ENV=$tmp/nofork /bin/bash -c 'kill -0 $$; x=$(echo forked); echo "<$x>"' 2>/dev/null | grep -c forked)" 0
export BASH_ENV=$tmp/nofork
start "$(payload AskUserQuestion "$ONE")"
unset BASH_ENV
echo '{"type":"assistant","message":{"content":[]}}' >>"$T" # the transcript grows meanwhile
for _ in $(seq 400); do [ "$(cat "$TICKS" 2>/dev/null || echo 0)" -lt 6 ] || break; sleep 0.05; done
check "waits without a fork" [ "$(cat "$TICKS")" -ge 6 ]
kill -TERM "$pid"
quiet_end "a wait of hours, ended"
unset AGENT_QUESTION_WAIT TICKS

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

# Its call is not in the transcript: Claude Code 2.1.358 may write it down only when the dialog is over. Answered all the same.
cp "$T" "$tmp/keep"
{ call z0 AskUserQuestion "$ONE" && result z0 && call z1 Bash '{}'; } >"$T"
start "$(payload AskUserQuestion "$ONE")"
check "no call yet: answerable" eq "$(jq -c '[.call,.can_answer,.can_skip]' "$dir/request.json")" '["",true,true]'
check "no call yet: how long the file was" eq "$(jq .transcript_size "$dir/request.json")" "$(($(wc -c <"$T")))"
result z1 >>"$T"
sleep 0.8
check "no call yet: the result of another one does not end it" running
answer '{"answers":[{"question":"Which snack?","labels":["Apple"]}]}'
check "no call yet: ends" ended
check "no call yet: output" eq "$(decision)" "$(allow "$ONE" '{"Which snack?":"Apple"}')"
check "no call yet: spool clean" clean

start "$(payload AskUserQuestion "$ONE")"
{ call z2 AskUserQuestion "$MULTI" && result z2 && call z3 Bash "$ONE" && result z3; } >>"$T"
sleep 0.8
check "no call yet: neither another question nor another tool ends it" running
{ call z4 AskUserQuestion "$ONE" && call z5 Bash '{}' && result z5; } >>"$T"
sleep 0.8
check "a late call: open until its own result" running
result z4 >>"$T"
quiet_end "a late call, answered at the Mac"

start "$(payload AskUserQuestion "$ONE")"
{ call z6 AskUserQuestion "$ONE" && result z6; } >>"$T"
quiet_end "a late call and its result at once"

start "$(payload ExitPlanMode "$PLAN")"
check "no call yet, a plan: answerable" eq "$(jq -c '[.call,.can_answer,.can_skip]' "$dir/request.json")" '["",true,false]'
{ call z7 ExitPlanMode "$PLAN" && result z7; } >>"$T"
quiet_end "a late plan, answered at the Mac"

# Calls that were left without a result are not this dialog's: a message of the user's or of Claude's
# follows, or they are from before this Claude started. Tools of the same message may take long before it.
at() { jq -c --arg t "$1" --arg m "$2" '. + {timestamp: $t} | .message.id = $m'; }
said() { jq -nc --arg t "$1" '{type:"user",message:{role:"user",content:$t}}'; }
session '{"kind":"interactive","tmux":"main:@1.%7","startedAt":1797000000000}'
found() { # name, call: with what is in the transcript now
	start "$(payload ExitPlanMode "$PLAN")"
	check "$1" eq "$(jq -r .call "$dir/request.json")" "$2"
	kill -TERM "$pid"
	ended
}
old=2026-12-01T10:00:00.123Z new=2026-12-20T10:00:00.123Z
{ call o1 ExitPlanMode "$PLAN" | at "$new" m1; said "go on"; } >"$T"
found "orphan: the user went on" ""
{ call o1 ExitPlanMode "$PLAN" | at "$new" m1; call o2 Bash '{}' | at "$new" m2; } >"$T"
found "orphan: Claude went on" ""
call o1 ExitPlanMode "$PLAN" | at "$old" m1 >"$T"
found "orphan: from before this Claude" ""
{ call o1 ExitPlanMode "$PLAN" | at "$old" m1; said "go on"; call o3 ExitPlanMode "$PLAN" | at "$new" m3; } >"$T"
found "orphan, then this one" o3
{ call o4 ExitPlanMode "$PLAN" | at "$new" m4; call o5 Bash '{}' | at "$new" m4; result o5; said note | jq -c '.isMeta = true'; } >"$T"
found "other tools of its message ran first" o4

# Closed on the Mac in a way that leaves no result in this transcript: it ends all the same.
call u1 AskUserQuestion "$ONE" >"$T"
S1='{"kind":"interactive","tmux":"main:@1.%7","sessionId":"aaaa-1","status":"waiting"}'
session "$S1"
start "$(payload AskUserQuestion "$ONE")"
session '{"kind":"interactive","tmux":"main:@1.%7","sessionId":"aaaa-1","status":"busy"}'
: >"$CLAUDE_CONFIG_DIR/sessions/$$.json" # caught in the middle of a write
sleep 0.35
session "$S1"
sleep 1.5
check "the same session: still open" running
session "${S1/aaaa-1/bbbb-2}"
quiet_end "another session"
session "$S1"
start "$(payload AskUserQuestion "$ONE")"
rm "$CLAUDE_CONFIG_DIR/sessions/$$.json"
quiet_end "no session file any more"
session "$S1"
start "$(payload AskUserQuestion "$ONE")"
echo '{"type":"attachment"}' >>"$T"
sleep 1.2
check "the transcript grew: still open" running
cp "$T" "$tmp/other" && mv "$tmp/other" "$T"
quiet_end "the transcript was replaced"
start "$(payload AskUserQuestion "$ONE")"
rm "$T"
quiet_end "the transcript is gone"
session '{"kind":"interactive","tmux":"main:@1.%7"}'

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
