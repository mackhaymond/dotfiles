#!/bin/zsh
# usage: probe_input.sh <app> <input-query> [launch-query]   warm deep link via ECP /input
H=http://192.168.3.19:8060
APP=$1; IQ=$2; LQ=$3
LOG=${0:h}/probe.log
ts() { date +%H:%M:%S; }
sample() {
  local a p
  a=$(curl -s -m2 $H/query/active-app | grep -o '<app [^>]*>[^<]*' | sed 's/ type=[^ ]*//;s/ version="[^"]*"//')
  p=$(curl -s -m2 $H/query/media-player | tr -d '\n\t' | grep -oE 'player state="[a-z]+"|plugin id="[^"]*"|<is_live[^<]*<|<position>[^<]*|<duration>[^<]*' | tr '\n' ' ')
  echo "$(ts) $a | $p"
}
{
echo "=== $(ts) WARM launch/$APP?$LQ then input?$IQ"
curl -s -m4 -o /dev/null -w "launch http %{http_code}\n" -d '' "$H/launch/$APP${LQ:+?$LQ}"
sleep 13; sample
curl -s -m4 -o /dev/null -w "input http %{http_code}\n" -d '' "$H/input?$IQ"
end=$((SECONDS+16)); while (( SECONDS < end )); do sample; sleep 2; done
echo "--- restore"
~/.local/bin/tv --json --tv 192.168.3.19 b
} 2>&1 | tee -a $LOG
