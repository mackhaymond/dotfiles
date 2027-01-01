# agent-core-lib.sh: the rules agent-tab-watcher.sh and agent-tab-indicator.sh
# share, in ONE copy both source (once, at start; never per tick), so the
# hook and the tick can never drift apart. Definitions and constants only.
# Each script finds it next to itself, else in ~/.config/tmux/scripts.

# PROMPT CORE. Which permission prompt an answer from elsewhere is for
# (docs/agent-tab-indicator.md, @agent_prompt_nonce).
#   @agent_prompt_open holds every gate that may still be open, newest first,
# one " <asker>~<hash>.<nonce>@<mint epoch>" each: dialogs queue, their hooks
# come in no documented order and name no call id, so with two open nobody can
# say which is on screen. The nonce is published only while exactly ONE is
# open. tmux itself edits the list and publishes from it, in one command list,
# so hooks running at once cannot lose each other's gate. Entries hold only
# [A-Za-z0-9_~.@-]: safe in a tmux format, a glob and a regex. A ` note~`
# entry is a dialog only a Notification reported: it counts, and its nonce
# (which names the entry, for prompt_drop) is never published.
# prompt_nonce: into PN a fresh 16 hex digits; SRANDOM is the kernel's
# generator read by bash itself, no fork (bash 5.1+; od for an older one).
prompt_nonce() {
    if [ -n "${SRANDOM:-}" ]; then
        printf -v PN '%08x%08x' "$SRANDOM" "$SRANDOM"
    else
        PN=$(od -An -N8 -tx1 /dev/urandom 2>/dev/null | tr -d ' \n' || true)
    fi
}
# prompt_sha: stdin's sha256, first 32 hex digits; nothing for no input.
prompt_sha() {
    local h
    h=$({ /sbin/sha256sum 2>/dev/null || /usr/bin/shasum -a 256 2>/dev/null; } || true)
    h="${h:0:32}"
    [ "$h" = e3b0c44298fc1c149afbf4c8996fb924 ] || printf '%s' "$h"
}
# prompt_publish WIN: into PP the tmux commands (argv) that set the nonce and
# hash from the list, or leave them unset. A `w` before a hash (the watcher's
# own raise) is dropped; a hash of `-` (none known) is not published.
prompt_publish() {
    PP=(set-option -uw -t "$1" @agent_prompt_nonce \; set-option -uw -t "$1" @agent_prompt_input_hash \;
        if-shell -F -t "$1" '#{?#{m:*~*~*,#{@agent_prompt_open}},0,#{?#{m:* note~*,#{@agent_prompt_open}},0,#{?#{@agent_prompt_open},1,0}}}'
        "set-option -w -F -t $1 @agent_prompt_nonce '#{s/@.*//:#{s/^.*[.]//:@agent_prompt_open}}' ; set-option -w -F -t $1 @agent_prompt_input_hash '#{s/^.*~w*//:#{s/[.].*//:@agent_prompt_open}}'" \;
        if-shell -F -t "$1" '#{m:*~-.*,#{@agent_prompt_open}}' "set-option -uw -t $1 @agent_prompt_input_hash")
}
# prompt_add WIN ASKER~HASH: into PA the commands that open a gate, with a
# fresh nonce and the time, and publish.
prompt_add() {
    local at PN
    printf -v at '%(%s)T' -1 2>/dev/null || at=$(date +%s)
    prompt_nonce
    prompt_publish "$1"
    PA=(set-option -w -F -t "$1" @agent_prompt_open " $2.$PN@$at#{@agent_prompt_open}" \; "${PP[@]}")
}
# prompt_drop WIN RE: into PD the commands that close every gate whose entry
# (less its leading space) RE matches, and publish.
prompt_drop() {
    prompt_publish "$1"
    PD=(set-option -w -F -t "$1" @agent_prompt_open "#{s/ $2//:@agent_prompt_open}" \; "${PP[@]}")
}

# LIMIT CORE. Bash-3-safe to define (the indicator may run under /bin/bash).
# limit_text R TYPE NOW: into LIM_TXT the sidebar line for a limit, e.g.
# "weekly limit · resets Tue 1:00 AM". The time follows the ONE date rule
# every surface shares (agent-pause.py fmt_local, agent-ui text::when), by
# calendar days in local time: the same day "5:31 PM", one to six days ahead
# "Tue 5:31 PM", anything else (a week or more on, or past) "Nov 2 5:31 PM".
# R 0 (unknown) is the label alone. Fixed words, digits, ':' and '·' only:
# safe in a tmux command string. Builtin clock, no fork; C locale names.
limit_text() {
    local r="$1" ty="$2" now="$3" lab when d0 d1 dk h m s k noon
    local LC_ALL=C
    case "$ty" in
        five_hour) lab="session limit" ;;
        seven_day) lab="weekly limit" ;;
        seven_day_opus) lab="Opus weekly limit" ;;
        seven_day_sonnet) lab="Sonnet weekly limit" ;;
        overage) lab="overage limit" ;;
        codex) lab="Codex limit" ;;
        grok) lab="Grok limit" ;;
        *) lab="usage limit" ;;
    esac
    if ! [[ $r =~ ^[1-9][0-9]{0,11}$ ]] || ! [[ $now =~ ^[0-9]{1,12}$ ]]; then
        LIM_TXT="$lab"
        return 0
    fi
    printf -v d0 '%(%Y%m%d)T' "$now"
    printf -v d1 '%(%Y%m%d)T' "$r"
    printf -v when '%(%l:%M %p)T' "$r"
    when="${when# }"
    if [ "$d0" = "$d1" ]; then
        LIM_TXT="$lab · resets $when"
        return 0
    fi
    # One to six calendar days ahead: step a day at a time from NOW's local
    # noon (a DST hour can never carry noon across a date).
    printf -v h '%(%H)T' "$now"; printf -v m '%(%M)T' "$now"; printf -v s '%(%S)T' "$now"
    noon=$((now - 10#$h * 3600 - 10#$m * 60 - 10#$s + 43200))
    for k in 1 2 3 4 5 6; do
        printf -v dk '%(%Y%m%d)T' "$((noon + k * 86400))"
        if [ "$dk" = "$d1" ]; then
            printf -v dk '%(%a)T' "$r"
            LIM_TXT="$lab · resets $dk $when"
            return 0
        fi
    done
    printf -v dk '%(%b %e)T' "$r"
    while [[ $dk == *"  "* ]]; do dk="${dk//  / }"; done
    LIM_TXT="$lab · resets $dk $when"
}
# codex_reset_epoch TEXT NOW: into CL_R the epoch of codex's "try again at"
# text, local time: "6:32 PM" (today, tomorrow if already past) or "Oct 22nd,
# 2026 2:55 AM". 0 when it does not parse. BSD date, on the marking path only.
codex_reset_epoch() {
    local t="$1" now="$2" d="" day mon ap
    local re1='^([0-9]{1,2}):([0-9]{2}) ?([AaPp][Mm])$'
    local re2='^([A-Z][a-z]{2})[a-z]* ([0-9]{1,2})(st|nd|rd|th)?,? ([0-9]{4}),? ([0-9]{1,2}):([0-9]{2}) ?([AaPp][Mm])$'
    CL_R=0
    t="${t%.}"
    if [[ $t =~ $re1 ]]; then
        printf -v day '%(%Y-%m-%d)T' "$now"
        t="$day ${BASH_REMATCH[1]}:${BASH_REMATCH[2]}:00 ${BASH_REMATCH[3]^^}"
        d=$(LC_ALL=C date -j -f '%Y-%m-%d %I:%M:%S %p' "$t" +%s 2>/dev/null) || d=""
        case "$d" in ''|*[!0-9]*) d="" ;; esac
        if [ -n "$d" ] && [ "$d" -le "$now" ]; then
            d=$(LC_ALL=C date -j -v+1d -f '%Y-%m-%d %I:%M:%S %p' "$t" +%s 2>/dev/null) || d=""
        fi
    elif [[ $t =~ $re2 ]]; then
        mon="${BASH_REMATCH[1]}"; day="${BASH_REMATCH[2]}"; ap="${BASH_REMATCH[7]^^}"
        d=$(LC_ALL=C date -j -f '%b %d %Y %I:%M:%S %p' \
            "$mon $day ${BASH_REMATCH[4]} ${BASH_REMATCH[5]}:${BASH_REMATCH[6]}:00 $ap" +%s 2>/dev/null) || d=""
    fi
    if [[ $d =~ ^[1-9][0-9]{0,11}$ ]]; then CL_R="$d"; fi
    return 0
}
# codex_error_text RAW: into CL_ETXT the sidebar line for a failed codex turn,
# from RAW = the task_complete's text from `"error":{` on (JSON-escaped).
# The message, or the inner API error's message when the message is itself
# an escaped JSON error (codex_error_info "other"); else the info key in
# words ("server overloaded"); else "turn failed". One line of letters,
# digits, space and ._:/@=+,()?!- only (no quote, '#', ';', '$', '\' or
# brace: safe inside a single-quoted tmux argument), at most 80 characters.
# Builtins only; Bash-3-safe.
codex_error_text() {
    local raw="$1" m="" LC_ALL=C
    local re_m='^"error":\{"message":"(([^"\\]|\\.)*)"' re_in='\\"message\\":\\"(([^\\]|\\[^"])*)\\"'
    local re_i='"codex_error_info":"([a-z_]{1,40})"'
    if [[ $raw =~ $re_m ]]; then
        m="${BASH_REMATCH[1]}"
        if [[ $m == '{\"'* ]] && [[ $m =~ $re_in ]]; then m="${BASH_REMATCH[1]}"; fi
    fi
    if [ -z "$m" ] && [[ $raw =~ $re_i ]]; then m="${BASH_REMATCH[1]//_/ }"; fi
    m="${m//\\n/ }"; m="${m//\\t/ }"; m="${m//\\\"/}"
    m="${m//[^A-Za-z0-9 ._:\/@=+,()?!-]/}"
    while [[ $m == *"  "* ]]; do m="${m//  / }"; done
    m="${m# }"; m="${m% }"
    if [ "${#m}" -gt 80 ]; then m="${m:0:77}..."; fi
    CL_ETXT="${m:-turn failed}"
}
# codex_limit_parse ROLLOUT NOW: the LAST task_complete in the rollout's tail
# (256 KB, never the whole file). CL_HIT 1 when it is a usage limit
# (error.codex_error_info usage_limit_exceeded) - tested on the WHOLE line,
# as codex_tail tests it, so a long final message can never make the two
# disagree; only the pieces read below are cut. CL_TID its turn_id ("-" when
# none), CL_R its reset: the "try again at" text (codex_reset_epoch, "today"
# meaning the day of the task_complete's own timestamp, else NOW's), else the
# last token_count's rate_limits reset - the window at used_percent >= 100,
# else the later - when still ahead of NOW, else 0. Safe under set -eu.
#   A FAILED TURN (any other `error` object on that task_complete; a finished
# turn has none): CL_ERR 1, CL_TID its turn, CL_ETXT the error's text
# (codex_error_text). Real shapes (2026-10/11 rollouts):
#   "error":{"message":"Selected model is at capacity. Please try a different
#    model.","codex_error_info":"server_overloaded"}
#   "error":{"message":"{\"type\":\"error\",\"status\":400,\"error\":{\"type\":
#    \"invalid_request_error\",\"message\":\"The 'gpt-6.1-sol' model is not
#    supported when using Codex with a ChatGPT account.\",\"code\":
#    \"model_not_found\"}}","codex_error_info":"other"}
codex_limit_parse() {
    local rp="$1" now="$2" out="" hit="" ts="" tid="" err="" tk="" msg="" ref o obj p pr re ru=0 rmax=0
    local re_tid='^"turn_id":"([A-Za-z0-9_.:-]{1,128})"' re_try='try again at ([A-Za-z0-9 ,:]{1,60})'
    local re_at='"resets_at":([0-9]{1,12})' re_pct='"used_percent":([0-9]+)'
    local re_ts='^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}$'
    CL_HIT=0; CL_TID="-"; CL_R=0; CL_ERR=0; CL_ETXT=""
    [ -n "$rp" ] && [ -f "$rp" ] || return 0
    out=$(tail -c 262144 "$rp" 2>/dev/null | awk '
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"") { tc = $0 }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"") && index($0, "\"resets_at\":") { tk = $0 }
        END {
            print (index(tc, "\"codex_error_info\":\"usage_limit_exceeded\"") ? 1 : 0)
            print ((substr(tc, 1, 14) == "{\"timestamp\":\"") ? substr(tc, 15, 19) : "")
            p = index(tc, "\"turn_id\":\""); print (p ? substr(tc, p, 200) : "")
            p = index(tc, "\"error\":{"); print (p ? substr(tc, p, 4096) : "")
            print substr(tk, 1, 8192)
        }' 2>/dev/null) || out=""
    { IFS= read -r hit; IFS= read -r ts; IFS= read -r tid; IFS= read -r err; IFS= read -r tk; } <<<"$out" || true
    if [ "$hit" != 1 ]; then
        if [[ $err == '"error":{'* ]]; then
            CL_ERR=1
            if [[ $tid =~ $re_tid ]]; then CL_TID="${BASH_REMATCH[1]}"; fi
            codex_error_text "$err"
        fi
        return 0
    fi
    CL_HIT=1
    if [[ $tid =~ $re_tid ]]; then CL_TID="${BASH_REMATCH[1]}"; fi
    if [[ $err =~ $re_try ]]; then msg="${BASH_REMATCH[1]% }"; fi
    ref="$now"
    if [[ $ts =~ $re_ts ]]; then
        o=$(TZ=UTC0 date -j -f '%Y-%m-%dT%H:%M:%S' "$ts" +%s 2>/dev/null) || o=""
        if [[ $o =~ ^[1-9][0-9]{0,11}$ ]]; then ref="$o"; fi
    fi
    codex_reset_epoch "$msg" "$ref"
    [ "$CL_R" = 0 ] || return 0
    for p in primary secondary; do
        re="\"$p\":\\{([^}]*)\\}"
        [[ $tk =~ $re ]] || continue
        obj="${BASH_REMATCH[1]}"
        [[ $obj =~ $re_at ]] || continue
        o="${BASH_REMATCH[1]}"
        if [ "$o" -gt "$rmax" ]; then rmax="$o"; fi
        pr=0
        if [[ $obj =~ $re_pct ]]; then pr="${BASH_REMATCH[1]}"; fi
        if [ "$pr" -ge 100 ] && [ "$o" -gt "$ru" ]; then ru="$o"; fi
    done
    if [ "$ru" -gt 0 ]; then CL_R="$ru"; else CL_R="$rmax"; fi
    if [ "$CL_R" -le "$now" ]; then CL_R=0; fi
    return 0
}

# CODEX BACKGROUND WORK (2026-12-14, codex 0.177.4; docs "Codex background
# work"). codex_bg_scan ROLLOUT: what a codex thread left running past its
# turn, from the rollout's tail (CODEX_BG_TAIL, never the whole file), into
# CB_TERM (background terminals still running) and CB_KIDS (spawned
# subagents still out). Both hold a codex tab `running` with its gear, the
# way agent-bg-pending's answer holds a Claude tab. Real shapes (a 0.177.4
# run, tests/fixtures/codex-0177/bg-terminal.jsonl, subagent.jsonl):
#   a terminal still running at its turn's end is reported in the turn's
#   world_state delta, {"full":false,"state":{"command_sessions":{"sessions":
#   {"77250":{"session_id":77250,"status":"Running",...}}}}}; a full
#   world_state (a turn's start) restates every live one; its exit writes
#   event_msg item_completed {"item":{"type":"CommandExecution",
#   "process_id":"77250",...,"status":"completed"}} AT ONCE (no turn needed),
#   and the next world_state says "Exited".
#   a subagent is event_msg item_completed {"item":{"type":"SubAgentActivity",
#   "kind":"started","agent_thread_id":"<child>",...}} in the PARENT's
#   rollout, and {"kind":"completed",...} when it ends (codex writes it as the
#   child finishes, outside any parent turn). "interacted" (a message between
#   the two) changes nothing; any other kind ends it. A child still "started"
#   there whose OWN rollout shows its last turn closed is done too
#   (codex_kid_done). CB_KID_IDS: the live children's thread ids.
# A session_meta line after the start (a resume: a new frontend, whose
# terminals and children are new) forgets both. Builtins + one tail + awk,
# plus one glob + tail + awk per child still out.
CODEX_BG_TAIL=262144
codex_bg_scan() {
    local rp="$1" out=""
    CB_TERM=0; CB_KIDS=0; CB_KID_IDS=""
    [ -n "$rp" ] && [ -f "$rp" ] || return 0
    out=$(tail -c "$CODEX_BG_TAIL" "$rp" 2>/dev/null | LC_ALL=C awk '
        function forget(a,   k) { for (k in a) delete a[k] }
        index($0, "\"type\":\"session_meta\"") { forget(term); forget(kid); next }
        index($0, "\"type\":\"world_state\"") {
            if (index($0, "\"full\":true")) forget(term)
            p = index($0, "\"command_sessions\":{\"sessions\":{")
            if (p) {
                s = substr($0, p + 32)
                while (match(s, /^[ ,]*"[0-9]+":\{[^}]*\}/)) {
                    one = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
                    match(one, /"[0-9]+"/); id = substr(one, RSTART + 1, RLENGTH - 2)
                    if (index(one, "\"status\":\"Running\"")) term[id] = 1; else delete term[id]
                }
            }
            next
        }
        index($0, "\"type\":\"item_completed\"") && index($0, "\"item\":{\"type\":\"CommandExecution\"") \
          && !index($0, "\"status\":\"in_progress\"") && match($0, /"process_id":"[0-9]+"/) {
            delete term[substr($0, RSTART + 14, RLENGTH - 15)]; next
        }
        index($0, "\"type\":\"item_completed\"") && index($0, "\"item\":{\"type\":\"SubAgentActivity\"") \
          && match($0, /"agent_thread_id":"[^"]+"/) {
            id = substr($0, RSTART + 19, RLENGTH - 20)
            if (index($0, "\"kind\":\"started\"")) kid[id] = 1
            else if (!index($0, "\"kind\":\"interacted\"")) delete kid[id]
        }
        END { t = 0; for (i in term) t++; printf "%d", t; for (i in kid) printf " %s", i; print "" }' 2>/dev/null) || out=""
    local id k
    case "$out" in [0-9]*) CB_TERM="${out%% *}" ;; *) return 0 ;; esac
    for id in ${out#"$CB_TERM"}; do
        case "$id" in *[!0-9a-fA-F-]*) continue ;; esac
        codex_kid_done "$id" && continue
        CB_KIDS=$((CB_KIDS + 1)); CB_KID_IDS+="${CB_KID_IDS:+ }$id"
    done
    return 0
}
# codex_kid_done THREAD: the child's OWN rollout shows its work over - its
# last turn marker is a task_complete or turn_aborted. Codex does not always
# write the parent's closing SubAgentActivity (review 2026-12-15, a real
# rollout-2026-08-19T17-54-53-01a01c05…: the parent took the child's
# wait_agent result and finished; no `completed` line), so without this a
# finished child would hold the tab for good. The child's file is found by
# its id (rollout-<time>-<id>.jsonl under ~/.codex/sessions, CODEX_HOME
# honoured; a builtin glob) and its last 64 KB read. No file, or no marker
# in the tail (a long turn), is NOT done: the hold's age cap (the watcher's
# CODEX_BG_HOLD_MAX) bounds that.
codex_kid_done() {
    local id="$1" f last
    local -a g
    g=("${CODEX_HOME:-$HOME/.codex}"/sessions/*/*/*/rollout-*-"$id".jsonl)
    f="${g[${#g[@]}-1]}"
    [ -f "$f" ] || return 1
    last=$(tail -c 65536 "$f" 2>/dev/null | LC_ALL=C awk '
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"") { m = "open" }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"") \
        || index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"turn_aborted\"") { m = "closed" }
        END { print m }' 2>/dev/null) || last=""
    [ "$last" = closed ]
}

# codex_limit_hit WIN RESETS_AT TURN_ID ROLLOUT: THE ONE PLACE a recognised
# Codex usage limit is announced, called once per limited turn by whichever
# writer marked it: the indicator's Stop (its limit_mark landed) or the
# watcher's codex_limit_mark (its cas_write landed). The marking itself
# (paused + @agent_limit, type codex) is already written when this runs;
# what follows here is the account side (swap / early reset), detached and
# fire-and-forget, so neither the hook nor the tick ever waits on it.
# RESETS_AT is epoch seconds (0 = unknown), TURN_ID the limited turn's
# (codex_limit_parse's CL_TID, "-" when none). Safe under set -eu.
#   The account side is codex-limit (dot_local/bin/executable_codex-limit):
# idempotent per (WIN, TURN_ID), its own lock, never blocks, exits 0. A
# missing script is no error. ($CODEX_LIMIT_BIN overrides the path: tests.)
codex_limit_hit() {
    local bin="${CODEX_LIMIT_BIN:-$HOME/.local/bin/codex-limit}"
    [ -x "$bin" ] && ( "$bin" hit "$1" "${2:-0}" "${3:--}" "${4:-}" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
    return 0
}

# SLOT CORE. Needs bash 4+ (associative arrays); under an older bash it is
# left undefined and the indicator's SLOT_OK stays 0.
if [ "${BASH_VERSINFO[0]:-0}" -ge 4 ]; then
# AGENT SLOTS: the sticky numbers agent-ui shows (docs/agent-tab-indicator.md,
# "Agent slots"). A window holds @agent_slot while it is ACTIVE and VISIBLE:
#   active  = @agent_state is running, failed, needs-input or done; OR
#             @agent_state is idle AND @agent_pending is an epoch no older
#             than 600 s (SLOT_PENDING_TTL: an answered prompt whose turn is
#             about to resume - bounded, because a "No"/Esc answer fires no
#             resume hook and the stamp would otherwise hold the number
#             forever; a junk or empty stamp never counts); OR
#             @agent_workflow is set; OR @agent_cua is set.
#   visible = linked into at least one session outside SLOT_EXCLUDE (which is
#             agent-jump.sh's EXCLUDE byte for byte).
# Numbers are taken lowest first and never move while held. Bash 4+.
SLOT_EXCLUDE=" agents stash scratch btop-popup master "
SLOT_US=$'\x1f'
# One `list-windows -a` row per window link, for slot_fold.
SLOT_FMT="#{window_id}${SLOT_US}#{session_name}${SLOT_US}#{window_index}${SLOT_US}#{@agent_slot}${SLOT_US}#{@agent_state}${SLOT_US}#{@agent_pending}${SLOT_US}#{@agent_workflow}${SLOT_US}#{@agent_cua}"
# S_SLOT = @agent_slot as read (set only), S_VIS = "session US index" of the
# byte-smallest visible link (set = visible), S_ELIG = active.
declare -A S_SLOT=() S_VIS=() S_ELIG=()
slot_cmd=()
slot_n=""
SLOT_PENDING_TTL=600
# slot_pending_fresh STAMP: an epoch (digits only, at most 18 of them) no
# older than SLOT_PENDING_TTL. Builtin clock, no fork (`date` under bash 3.2).
slot_pending_fresh() {
    local now
    [[ $1 =~ ^[0-9]{1,18}$ ]] || return 1
    printf -v now '%(%s)T' -1 2>/dev/null || now=$(date +%s)
    [ $((now - 10#$1)) -le "$SLOT_PENDING_TTL" ]
}
# slot_active STATE PENDING WORKFLOW CUA
slot_active() {
    case "$1" in
        running|failed|needs-input|done) return 0 ;;
        idle) slot_pending_fresh "$2" && return 0 ;;
    esac
    [ -n "$3$4" ]
}
# A valid slot: canonical decimal 1..999999999 (no sign, no leading zero).
slot_valid() { [[ $1 =~ ^[1-9][0-9]{0,8}$ ]]; }
# slot_vis WIN SESSION INDEX: one link of WIN. Keeps the byte-order smallest
# visible session (`[ \< ]` is strcmp whatever the locale; `[[ < ]]` would
# collate) and the lower index on a tie.
slot_vis() {
    local v
    case "$SLOT_EXCLUDE" in *" $2 "*) return 0 ;; esac
    v="${S_VIS[$1]:-}"
    if [ -z "$v" ] || [ "$2" \< "${v%%"$SLOT_US"*}" ] \
       || { [ "$2" = "${v%%"$SLOT_US"*}" ] && [ "$3" -lt "${v#*"$SLOT_US"}" ] 2>/dev/null; }; then
        S_VIS[$1]="$2$SLOT_US$3"
    fi
}
# slot_fold ROWS: a `list-windows -a -F "$SLOT_FMT"` read into S_*.
slot_fold() {
    local w sess idx slot st pend wf cua
    S_SLOT=(); S_VIS=(); S_ELIG=()
    while IFS="$SLOT_US" read -r w sess idx slot st pend wf cua; do
        case "$w" in @*) ;; *) continue ;; esac
        [ -n "$slot" ] && S_SLOT[$w]="$slot"
        slot_active "$st" "$pend" "$wf" "$cua" && S_ELIG[$w]=1
        slot_vis "$w" "$sess" "$idx"
    done <<<"$1"
}
# slot_after A B: does A fill after B? Session (bytes), index, window id.
slot_after() {
    local a="${S_VIS[$1]}" b="${S_VIS[$2]}" sa sb ia ib
    sa="${a%%"$SLOT_US"*}"; ia="${a#*"$SLOT_US"}"; sb="${b%%"$SLOT_US"*}"; ib="${b#*"$SLOT_US"}"
    [ "$sa" != "$sb" ] && { [ "$sa" \> "$sb" ]; return; }
    case "$ia$ib" in
        ''|*[!0-9]*) [ "$ia" != "$ib" ] && { [ "$ia" \> "$ib" ]; return; } ;;
        *) [ "$ia" != "$ib" ] && { [ "$ia" -gt "$ib" ]; return; } ;;
    esac
    [ "${1#@}" -gt "${2#@}" ] 2>/dev/null
}
# reconcile_slots: into slot_cmd, the tmux command list (empty = nothing to
# do) that makes every @agent_slot in S_* follow the rules: release a slot on
# a window that is not active+visible; keep a valid one no other claims (on a
# duplicate the lower window id, numerically, keeps it); give every other
# active+visible window the lowest number nobody holds, in slot_after order.
reconcile_slots() {
    local w v keep i j
    local -a need=()
    local -A held=()
    slot_cmd=()
    for w in "${!S_SLOT[@]}"; do
        [ -n "${S_ELIG[$w]:-}" ] && [ -n "${S_VIS[$w]:-}" ] && continue
        slot_cmd+=(${slot_cmd[0]+\;} set-option -uw -t "$w" @agent_slot)
    done
    for w in "${!S_ELIG[@]}"; do
        [ -n "${S_VIS[$w]:-}" ] || continue
        v="${S_SLOT[$w]:-}"
        if slot_valid "$v"; then
            keep="${held[$v]:-}"
            if [ -z "$keep" ]; then
                held[$v]=$w
            elif [ "${w#@}" -lt "${keep#@}" ] 2>/dev/null; then
                held[$v]=$w; need+=("$keep")
            else
                need+=("$w")
            fi
        else
            need+=("$w")
        fi
    done
    [ "${#need[@]}" -gt 0 ] || return 0
    for ((i = 1; i < ${#need[@]}; i++)); do
        w="${need[i]}"; j=$((i - 1))
        while [ "$j" -ge 0 ] && slot_after "${need[j]}" "$w"; do
            need[j+1]="${need[j]}"; j=$((j - 1))
        done
        need[j+1]="$w"
    done
    v=1
    for w in "${need[@]}"; do
        while [ -n "${held[$v]:-}" ]; do v=$((v + 1)); done
        held[$v]=$w
        slot_cmd+=(${slot_cmd[0]+\;} set-option -w -t "$w" @agent_slot "$v")
    done
}
# slot_take WIN: WIN is becoming active - into slot_n the lowest number no
# OTHER active+visible window holds, and into slot_cmd the unsets that free it
# on any window still carrying it stale (inactive or hidden, not yet released
# by a tick), so the number moves in the same command as the stamp.
slot_take() {
    local w v
    local -A held=()
    slot_cmd=()
    for w in "${!S_ELIG[@]}"; do
        [ "$w" != "$1" ] && [ -n "${S_VIS[$w]:-}" ] || continue
        v="${S_SLOT[$w]:-}"
        slot_valid "$v" && held[$v]=1
    done
    slot_n=1
    while [ -n "${held[$slot_n]:-}" ]; do slot_n=$((slot_n + 1)); done
    for w in "${!S_SLOT[@]}"; do
        [ "$w" != "$1" ] && [ "${S_SLOT[$w]}" = "$slot_n" ] || continue
        slot_cmd+=(\; set-option -uw -t "$w" @agent_slot)
    done
}
# THE SLOT LOCK: every read-decide-write of @agent_slot (a hook stamping its
# window, a watcher tick repairing) runs under it, so two writers can never
# hand out one number. A file created O_EXCL (noclobber, builtin) holding
# "<pid> <epoch>". NOT `tmux wait-for -L`: measured on tmux 3.7c, a waiter
# that is killed stays queued as a ghost that swallows a later -U, and a
# holder killed mid-section leaves the channel locked for good - every later
# hook and tick would block forever. Here a dead holder (kill -0) or a hold
# past SLOT_STALE seconds is broken by the next waiter. A LIVE holder is not
# waited out: a section takes milliseconds, so a waiter that sees the same
# live pid on SLOT_GIVEUP consecutive polls (~50-75 ms) gives up - the hook
# skips its stamp (the watcher's next tick stamps it), the watcher retries
# next tick. If a break ever races, the worst case is a duplicate, which the
# tick repairs.
SLOT_LOCK="${TMPDIR:-/tmp}"
SLOT_LOCK="${SLOT_LOCK%/}/agent-slot.${UID:-$(id -u)}.lock"
SLOT_STALE=2
SLOT_GIVEUP=3
slot_lock() {
    local i hp ht now last="" seen=0
    for ((i = 0; i < 40; i++)); do
        printf -v now '%(%s)T' -1
        if { set -C; printf '%s %s\n' "$$" "$now" > "$SLOT_LOCK"; } 2>/dev/null; then
            set +C
            return 0
        fi
        set +C
        hp=""; ht=""
        # stderr first: a lock released since the create is a missing file
        # (no message), and `|| true` keeps a set -e caller alive.
        read -r hp ht 2>/dev/null < "$SLOT_LOCK" || true
        case "$hp" in *[!0-9]*) hp="" ;; esac
        case "$ht" in ''|*[!0-9]*) ht="$now" ;; esac
        if { [ -n "$hp" ] && ! kill -0 "$hp" 2>/dev/null; } \
           || { [ -z "$hp" ] && [ "$i" -ge 8 ]; } \
           || [ $((now - 10#$ht)) -ge "$SLOT_STALE" ]; then
            rm -f "$SLOT_LOCK" 2>/dev/null
            last=""; seen=0
            continue
        fi
        if [ -n "$hp" ]; then
            if [ "$hp" = "$last" ]; then seen=$((seen + 1)); else last=$hp; seen=1; fi
            [ "$seen" -ge "$SLOT_GIVEUP" ] && return 1
        fi
        sleep 0.025 2>/dev/null
    done
    return 1
}
# Release only our own hold (a breaker may have taken it from a stalled us).
slot_unlock() {
    local hp=""
    read -r hp _ 2>/dev/null < "$SLOT_LOCK" || true
    [ "$hp" != "$$" ] || rm -f "$SLOT_LOCK" 2>/dev/null
    return 0
}
fi
