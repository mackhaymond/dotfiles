#!/usr/bin/env bash
# appshot.sh — ChatGPT-style "Appshots" for Mack's agent tabs.
#
# Both ⌘ keys pressed together (Karabiner chord -> F17 -> skhdrc bind) runs this.
# It captures the FRONTMOST window
# (image + the text its accessibility tree exposes), then hands it to an agent:
#
#   * the agent tab in WezTerm's current tmux window, if Mack typed into that
#     tmux client in the last APPSHOT_RECENT seconds (default 60), like
#     Appshots' "chat used in the last 60 s" rule;
#   * otherwise a NEW desk tab (desk-new.sh), once its prompt box is up.
#
# Either way the PNG's path is bracket-pasted into the agent's prompt box,
# where Claude Code turns it into an [Image #N] attachment, followed by a
# pointer to the window-text file. Nothing is submitted: Mack types the
# question and presses Enter. WezTerm is then brought to the front on that tab.
#
# Capture needs Screen Recording. Karabiner's shell has none, so the script
# re-runs itself under `tmux run-shell`, whose processes inherit WezTerm's
# grant. The window text needs Accessibility (cua-ax, read-only, --no-wake).
#
# Files: $APPSHOT_DIR (default ~/.cache/appshots), pruned after 7 days.
#   appshot.sh            capture + route (what the key runs)
#   appshot.sh --no-send  capture only; print the PNG path (for testing)

set -uo pipefail
export PATH="/opt/homebrew/bin:$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"

SELF="$HOME/.config/tmux/scripts/appshot.sh"
SCRIPTS="$HOME/.config/tmux/scripts"
DIR="${APPSHOT_DIR:-$HOME/.cache/appshots}"
RECENT="${APPSHOT_RECENT:-60}"
TERM_BUNDLE='com.github.wez.wezterm'

send=1
[[ "${1:-}" == --no-send ]] && send=0

now_ms() { if [[ -n "${EPOCHREALTIME:-}" ]]; then local t="${EPOCHREALTIME/./}"; echo "${t:0:13}"; else perl -MTime::HiRes=time -e "printf q(%d), time*1000"; fi; }
T0="${APPSHOT_T0:-$(now_ms)}"
# mark LABEL: ms since the key press, to $DIR/timing.log (one line per shot).
marks=""
mark() { marks+=" $1=$(($(now_ms) - T0))"; }

# Outside tmux (Karabiner): hop into the tmux server for its TCC grants.
if [[ -z "${TMUX:-}" && -z "${APPSHOT_INNER:-}" ]]; then
  arg=""; ((send)) || arg=" --no-send"
  exec tmux run-shell -b "APPSHOT_T0=$T0 APPSHOT_INNER=1 '$SELF'$arg"
fi

say() { # say KIND TEXT
  "$SCRIPTS/notify.sh" -c "${client:-*}" -k "$1" -T Appshot -- "$2" >/dev/null 2>&1 \
    || echo "appshot: $2" >&2
}

mkdir -p -- "$DIR" || exit 1
find "$DIR" -type f -mtime +7 -delete 2>/dev/null

# --- which tmux client, and was it in use just now -------------------------
client="" cact=0
while IFS='|' read -r name act; do
  ((act > cact)) && { client="$name"; cact="$act"; }
done < <(tmux list-clients -F '#{client_name}|#{client_activity}' 2>/dev/null)

# --- the frontmost window ---------------------------------------------------
mark start
front="$(cua-ax front 2>/dev/null)"
bundle="$(jq -r '.bundle_id // empty' <<<"$front")"
pid="$(jq -r '.pid // empty' <<<"$front")"
if [[ -z "$pid" ]]; then say error "no frontmost app"; exit 1; fi
if [[ "$bundle" == "$TERM_BUNDLE" ]]; then
  say warn "focus the window you want to shoot first (WezTerm is in front)"
  exit 1
fi

win="$(yabai -m query --windows --window 2>/dev/null)"
wid="$(jq -r 'select(.pid == '"$pid"') | .id // empty' <<<"$win" 2>/dev/null)"
ywin="$wid" # set only when yabai's focused window IS the shot window (its frame is usable)
if [[ -z "$wid" ]]; then # yabai doesn't manage it: ask AX for the app's key window
  wid="$(cua-ax focus --pid "$pid" 2>/dev/null | jq -r '.focused_window.window_id // .main_window.window_id // empty')"
fi
app="$(jq -r '.name // "app"' <<<"$front")"
title="$([[ -n "$ywin" ]] && jq -r '.title // empty' <<<"$win" 2>/dev/null)"
[[ -n "$wid" ]] || { say error "can't find $app's window"; exit 1; }

stamp="$(date +%Y%m%d-%H%M%S)"
slug="$(tr -cs '[:alnum:]' '-' <<<"$app" | sed 's/-*$//' | tr '[:upper:]' '[:lower:]')"
png="$DIR/$stamp-$slug.png"
txt="$DIR/$stamp-$slug.txt"

if ! screencapture -x -o -l "$wid" "$png" 2>/dev/null || [[ ! -s "$png" ]]; then
  say error "capture failed (Screen Recording for WezTerm?)"; exit 1
fi
mark captured

# Window text + blank check in the BACKGROUND, started while the window is still
# on screen (AX reads current-Space windows best) and finished long before Mack
# presses Enter: the paste no longer waits on it (an Electron tree took ~0.6 s).
(
  if [[ "$(cua-ax image-stats --path "$png" 2>/dev/null | jq -r .blank)" == true ]]; then
    say warn "$app's window came out blank (Screen Recording?) — sending anyway"
  fi
  {
    printf 'Appshot of %s%s — %s\n\n' "$app" "${title:+ \"$title\"}" "$(date '+%Y-%m-%d %H:%M')"
    cua-ax tree --pid "$pid" --window-id "$wid" --max-elements 3000 --no-wake 2>/dev/null \
      | jq -r '.elements[]? | select(.offscreen == null)
               | [.label, .value] | map(select(type == "string" and length > 0)) | .[]' 2>/dev/null \
      | awk '!seen[$0]++' | head -c 60000
  } >"$txt.part" && mv -f -- "$txt.part" "$txt"
) &
textjob=$!

if ((!send)); then wait "$textjob"; printf '%s\n' "$png"; exit 0; fi

# Everything above is what must happen BEFORE the switch (the window has to be
# on screen to shoot). Everything slow-but-optional (blank check, AX text) runs
# AFTER WezTerm is in front, so the switch lands ~250 ms after the press.

# Bring WezTerm forward: ONE yabai call focusing WezTerm's window on the
# `terminal` space (the scripting addition switches the space with no swoosh).
# Not `open -b`: activating WezTerm across Spaces let Zen's ghost window
# re-activate Zen and bounce Mack back to the space he shot from.
wez="$(yabai -m query --windows --space terminal 2>/dev/null \
       | jq -c '[.[] | select(.app | test("^(WezTerm|wezterm-gui)$"))] | .[0] // empty')"
wz="$(jq -r '.id // empty' <<<"$wez" 2>/dev/null)"

# The fly-in (Hammerspoon appshotFly in init.lua): the shot lifts off the window
# with a white glow and shrinks into the prompt box at the bottom of WezTerm.
# Backgrounded, so it plays while the space switches. Only with yabai's frame
# for the shot window (the AX fallback has none). APPSHOT_ANIM=0 turns it off.
if [[ "${APPSHOT_ANIM:-1}" == 1 && -n "$wez" && -n "$ywin" ]]; then
  fly="$(jq -rn --argjson a "$(jq -c .frame <<<"$win")" --argjson b "$(jq -c .frame <<<"$wez")" \
        '[$a.x, $a.y, $a.w, $a.h, $b.x + $b.w*0.25, $b.y + $b.h - 150, $b.w*0.5, 110]
         | map(floor | tostring) | join(",")' 2>/dev/null)"
  [[ -n "$fly" ]] && { hs -c "appshotFly('$png',$fly)" >/dev/null 2>&1 & }
fi

# `window --focus` alone did NOT leave the shot's space (2026-12-04): focus the
# space first (as hyper+` does), then key WezTerm's window on it.
front_term() {
  local err
  err="$(yabai -m space --focus terminal 2>&1)" || marks+=" spacefocus_err=${err// /_}"
  if [[ -n "$wz" ]]; then
    err="$(yabai -m window --focus "$wz" 2>&1)" || marks+=" winfocus_err=${err// /_}"
  else
    open -b "$TERM_BUNDLE"
  fi
}

# --- route ------------------------------------------------------------------
now="$(date +%s)" target="" new=0
if [[ -n "$client" ]] && ((now - cact <= RECENT)); then
  cw="$(tmux display -p -c "$client" '#{window_id}|#{@agent_state}' 2>/dev/null)"
  [[ -n "${cw#*|}" ]] && target="${cw%%|*}"
fi
if [[ -z "$target" ]]; then
  dargs=(--switch); [[ -n "$client" ]] && dargs+=(--client "$client")
  target="$("$SCRIPTS/desk-new.sh" "${dargs[@]}" 2>/dev/null)"
  [[ "$target" == @* ]] || { say error "couldn't open a desk tab (shot saved: $png)"; exit 1; }
  new=1
else
  tmux switch-client -c "$client" -t "$target" 2>/dev/null
fi
front_term
mark fronted


if ((new)); then
  # Wait for the prompt box: the agent is born and its TUI footer has drawn
  # (not a dialog such as folder trust, whose "❯ Yes" would also match ❯).
  ready=0
  for _ in $(seq 1 150); do
    st="$(tmux show -wqv -t "$target" @agent_state 2>/dev/null)"
    if [[ -n "$st" ]] && tmux capture-pane -p -t "$target" 2>/dev/null \
         | grep -q -e '-- INSERT --' -e '? for shortcuts' -e '⏵⏵'; then
      ready=1; break
    fi
    sleep 0.1
  done
  ((ready)) || { say warn "desk tab not ready; shot saved: $png"; exit 1; }
  sleep 0.2
fi

# Paste right away. The text file is still being written by the background job
# started at capture time; it is complete long before Mack presses Enter.
pane="$(tmux display -p -t "$target" '#{pane_id}')"
paste() { tmux set-buffer -b appshot -- "$1" && tmux paste-buffer -p -d -b appshot -t "$pane"; }
paste "$png"
sleep 0.08 # a separate paste, so Claude Code sees the path alone and makes it [Image #N]
paste " (window text: $txt) "
mark pasted
echo "$(date +%H:%M:%S) $app$marks" >>"$DIR/timing.log"
# Keep the text job alive: tmux run-shell kills what is left when this exits
# (the .txt stopped at its 50-byte header). The paste is already done.
wait "$textjob" 2>/dev/null
say ok "$app → $(tmux display -p -t "$target" '#{?@agent_key,#{@agent_key},#{window_name}}')"
