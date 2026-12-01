#!/bin/zsh
# usage: probe.sh <app> <query-string-or-empty> [watch_seconds] [keys...]
# Launches app with deep-link params, samples active-app + media-player, then restores Bloomberg.
H=http://192.168.3.19:8060
APP=$1; Q=$2; W=${3:-18}; shift 3 2>/dev/null
LOG=${0:h}/probe.log
ts() { date +%H:%M:%S; }
sample() {
  local a p
  a=$(curl -s -m2 $H/query/active-app | grep -o '<app [^>]*>[^<]*' | sed 's/ type=[^ ]*//;s/ version="[^"]*"//')
  p=$(curl -s -m2 $H/query/media-player | tr -d '\n\t' | sed -E 's/.*<player state="([^"]*)".*/state=\1 &/' | grep -oE 'state=[a-z]+|plugin id="[^"]*"|<is_live[^<]*<|<position>[^<]*|<duration>[^<]*|container="[^"]*"' | tr '\n' ' ')
  echo "$(ts) $a | $p"
}
{
echo "=== $(ts) launch/$APP?$Q  keys:$*"
curl -s -m4 -o /dev/null -w "launch http %{http_code}\n" -d '' "$H/launch/$APP${Q:+?$Q}"
end=$((SECONDS+W))
while (( SECONDS < end )); do sample; sleep 2; done
if (( $# )); then
  for k in "$@"; do
    if [[ $k == <-> ]]; then sleep $k; else curl -s -m2 -d '' "$H/keypress/$k"; sleep 0.5; fi
  done
  echo "$(ts) keys sent"
  end=$((SECONDS+10)); while (( SECONDS < end )); do sample; sleep 2; done
fi
echo "--- restore"
~/.local/bin/tv --json --tv 192.168.3.19 b
} 2>&1 | tee -a $LOG
