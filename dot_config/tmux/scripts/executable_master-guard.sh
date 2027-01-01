#!/usr/bin/env bash
# master-guard.sh: which files the master agent may not read (docs/master.md).
#
# The PreToolUse hook of Read, Grep and Glob in master/settings.json, the event
# on stdin. Exit 2 refuses the call, with the reason on stderr.
#
# It refuses what a plain `Read(~/...)` or `Read(~/.../**)` denial closes, by
# WHICH file it is and not by how it is spelled. Claude matches its rules
# against the path as text, and one file has many (a symlink, another case,
# /System/Volumes/Data). Grep is refused over a folder that holds a closed one
# too. What cannot be checked as it stands is refused: claude trims a path, so
# blanks around it and control characters would name another file to it than to
# this.
#
# The denials are the ones claude itself was started with: the settings.json
# master.sh writes at each launch (ours and Mack's).

set -uo pipefail

SETTINGS="${XDG_STATE_HOME:-$HOME/.local/state}/tmux-master/settings.json"

refuse() { echo "master: $1" >&2; exit 2; }

# within PATH FOLDER: PATH is FOLDER or lies under it, whatever either is called.
within() {
  local at="$1"
  until [[ "${at:-/}" -ef "$2" ]]; do
    [[ -n "$at" ]] || return 1
    at="${at%/*}"
  done
}

# One line each: the tool, its folder, the path, the pattern (Glob's), then
# every closed path, without its ~/.
got="$(jq -r --slurpfile s "$SETTINGS" '
    def clean: gsub("^[\\s\\p{Z}\\x{feff}]+|[\\s\\p{Z}\\x{feff}]+$"; "") | if test("\\p{Cc}") then error else . end;
    .tool_name, .cwd // "/", ((.tool_input.file_path // .tool_input.path // "") | clean | if . == "" then "." else . end),
    (if .tool_name == "Glob" then .tool_input.pattern // "" | clean else "" end),
    ($s[0].permissions.deny[] | capture("^Read\\(~/(?<p>[^*?\\[]+?)(/\\*\\*)?\\)$").p)' 2>/dev/null)" \
  && [[ -n "$got" ]] || refuse "the path could not be checked"
{ read -r tool; read -r dir; IFS= read -r path; IFS= read -r pattern; } <<<"$got"

case "$path" in "~" | "~/"*) path="$HOME${path#\~}" ;; /*) ;; *) path="$dir/$path" ;; esac
case "$pattern" in /* | "~"* | *..*) refuse "give the folder as path, and a pattern inside it" ;; esac
[[ "$path" == /.vol/* ]] && refuse "not a path to read by"
real="$(/bin/realpath -q "$path" 2>/dev/null)" || refuse "no such file or folder"
# The data volume's root is another file than /, and holds all that / does.
[[ "$tool" == Grep ]] && case "$real" in
  /System | /System/Volumes | /System/Volumes/Data) refuse "search a folder inside it" ;;
esac

while read -r closed; do
  closed="$HOME/$closed"
  [[ -e "$closed" ]] || continue
  within "$real" "$closed" && refuse "this path is closed to agents"
  [[ "$tool" == Grep ]] && within "$closed" "$real" && refuse "this folder holds files closed to agents: search a folder inside it"
done < <(tail -n +5 <<<"$got")
exit 0
