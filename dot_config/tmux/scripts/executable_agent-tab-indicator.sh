#!/usr/bin/env bash
# Agent tab indicator v2 — drive per-window tmux options from AI-agent
# lifecycle hooks so the Catppuccin tab bar reflects agent state.
#
# Options written (window scope; unset = no agent in window):
#   @agent_state    idle | running | needs-input | failed | done | paused
#                   (paused: stopped by the pause key while @agent_paused is
#                   set - see AGENT-ORIGINATED TURNS and docs/agent-pause.md)
#                   REPALETTED 2026-08-21 (Mack's call): yellow means
#                   SOMETHING IS WAITING ON YOU — approvals and questions
#                   alike, one state — and red means SOMETHING BROKE. Red used
#                   to mean "wants your consent", which fired many times an
#                   hour; a color that constant is wallpaper, not an alarm.
#                   Failures are rare, so red is worth something again.
#                   It also deleted the hardest thing here: approvals and
#                   questions come through the same events and only one of the
#                   two events describing a gate can name which it is, which
#                   painted a question red twice in two days. Nothing left to
#                   tell apart. `needs-approval` is retired as a STATE (it
#                   survives only as the mode name settings.json passes).
#                   Both tinted states want dark text — match them together,
#                   never by listing one.
#   @agent_summary  "<project>/<ultra-short title>" shown as the tab name;
#                   project = basename of the agent's cwd, title = the
#                   conversation title condensed to its 2-4 identifying
#                   words (at most 20 characters: TITLE BUDGET) by a
#                   cached background copilot/haiku call
#                   (interim: the raw title until the condensation lands).
#                   A DESK tab (cwd ~/desk or below) has no project: its
#                   label is the bare title, and "new" until it has one
#                   (project_name, is_desk_cwd)
#   @agent_summary_cond  1 while @agent_summary holds a condensed label, unset
#                   while it holds raw stand-in text — see compose_summary
#   @agent_summary_key  the condense key the label should come from; a
#                   detached worker paints only while it is still its own —
#                   see compose_summary's SUMMARY KEY
#   @agent_pending  epoch stamp: a needs-input window the user focused (went
#                   to answer its prompt). The next heartbeat consumes it to
#                   restore `running` when the answered turn resumes; every
#                   other lifecycle mode clears it so it can't go stale.
#   @agent_ask_from WHO the window's needs-input is waiting for: the
#                   PermissionRequest payload's agent_id (a subagent's gate)
#                   or "main". Written with needs-input by the
#                   PermissionRequest (never its Notification twin), unset
#                   in the same command list by any set_state that leaves
#                   needs-input (and by clear_state / the watcher's
#                   discharge and GC). Read by the heartbeat - a tool call
#                   by anyone else must not re-arm `running` over a gate
#                   still on screen - and by Stop, which leaves a subagent's
#                   gate standing (ASKER GATE, see heartbeat and done).
#                   Unset while needs-input = no asker: the old rule, any
#                   tool call re-arms.
#   @agent_prompt_nonce  16 hex digits: the identity of the ONE open gate,
#                   minted by the needs-approval event that raised it
#                   (prompt_mint; never by its Notification twin). A look
#                   keeps it (the dialog is still up: idle +
#                   @agent_pending); unset when the gate ends, and while
#                   more than one is open. An answer sent from elsewhere
#                   (the phone) names it, so it can't land on another prompt
#                   with the same text. A reader must also require
#                   needs-input, or idle + @agent_pending.
#   @agent_prompt_input_hash  the first 32 hex digits of the sha256 of that
#                   gate's tool_input (gate_hash); never the input itself.
#   @agent_prompt_open  the gates that may still be open, newest first
#                   (agent-core-lib.sh, PROMPT CORE).
#   @agent_ask_bg   "1": this needs-input is a turn that ENDED asking Mack
#                   while its background work is still out (ASKS WHILE WORK
#                   IS OUT, in done). Written with that needs-input (asker
#                   "main", detail kind ask), unset by every write that
#                   leaves needs-input (set_state, clear_state, the
#                   watcher's GC). Nothing Mack did not type ends it
#                   (2026-12-05): a look only marks it seen
#                   (@agent_ask_seen, @agent_seen_at), and a wake-up's or
#                   peer's turn, any tool call and that turn's Stop leave
#                   it standing (running arm, heartbeat, done's ask_open).
#   @agent_kind    claude | codex | opencode | grok | copilot | agy — which agent's hooks drive this
#                   window; written with any state/detail write a hook makes
#   @agent_record  copilot/agy only: the main session's own on-disk store the
#                   watcher reads (copilot's session-state events.jsonl, agy's
#                   conversations/<id>.db); rewritten by every main-agent
#                   SessionStart and turn start (copilot: every
#                   sessionStart / userPromptSubmitted; agy: SessionStart
#                   and a turn's first PreInvocation), unset by
#                   clear_state and the watcher GC. Never @agent_rollout,
#                   which agent-ui and resurrect read as a codex rollout.
#   @agent_harness  abby | unset — the launcher behind that kind when it is not
#                   the agent itself (THE HARNESS: a claude hook with
#                   CLAUDE_CONFIG_DIR .../.claude-abby). Written or unset in the
#                   same command list as every @agent_kind write (kind_add),
#                   unset with it by clear_state and the watcher GC. Readers:
#                   harness = @agent_harness if set, else @agent_kind.
#   @agent_detail_kind  perm | ask | fail | done | run — what the last event
#                   was about (see DETAIL_JQ); @agent_detail = one sanitized
#                   line for it (≤80 chars). Both written in set_state's
#                   command list, unset by SessionStart and clear_state, never
#                   touched by the heartbeat. Not rendered in the tab bar —
#                   they feed the sidebar (`list-windows -F '#{@agent_detail}'`).
#   @agent_born     epoch: set (with idle, kind, since and a "New Session"
#                   summary) by agent-birth.conf in the new-window that opens
#                   a claude tab, so the tab is an agent before claude runs.
#                   The watcher honours it as a grace and drops it once the
#                   agent shows up; clear_state unsets it.
#   @agent_limit    "<resets_at> <type> <since>": the window is RATE-LIMITED
#                   (a paused agent with a reason; RATE-LIMITED AGENTS below).
#   @agent_limit_lifted  "<epoch>": that limit has passed, the agent waits
#                   for Mack (written by agent-pause.py's limit-tick).
#   @agent_slot     the window's sticky agent number (agent-ui's number keys).
#                   Stamped by set_state, under the slot lock and in the
#                   state's own tmux call, when a window ENTERS the Active
#                   set without a valid one; released and repaired only by
#                   agent-tab-watcher.sh. Rules: SLOT CORE (agent-core-lib.sh,
#                   shared with the watcher) and docs/agent-tab-indicator.md.
#
# Rendering happens entirely in tmux.conf: the Catppuccin window formats
# read these options via #{?…} conditionals (background tint per state,
# glyph, summary-with-#W-fallback). Catppuccin bakes its window formats
# ONCE at load from GLOBAL options, so per-window @catppuccin_* overrides
# can't work — per-window state must flow through user options like these.
#
# Callers:
#   Claude Code hooks (~/.claude/settings.json) and Codex hooks
#   (~/.codex/hooks.json) invoke:  agent-tab-indicator.sh <mode> <agent>
#   with the hook's JSON payload on stdin. Claude uses inherited terminal
#   identity; Codex resolves a verified frontend/thread binding because its
#   hooks may run in a shared daemon. OpenCode has no hooks: its plugin
#   (~/.config/opencode/plugins/tmux-agent-state.js) runs inside the TUI's
#   own process and calls this with `<mode> opencode` and a Claude-shaped
#   payload, using the same inherited TMUX_PANE identity as Claude. Grok
#   Build's hooks (~/.grok/hooks/tmux-agent.json) call `<mode> grok` from
#   the TUI's own children, the same inherited identity; its payload quirks
#   are handled under GROK below (normalized right after stdin is read).
#   GitHub Copilot CLI (~/.copilot/hooks/tmux-agent.json) and Google's
#   Antigravity CLI, agy (~/.gemini/config/plugins/tmux-agent/hooks.json),
#   call `<mode> copilot` / `<mode> agy` the same way, from children of the
#   TUI; their camelCase payloads are rewritten into the Claude shape right
#   after stdin is read (COPILOT AND AGY, below).
#
#   tmux after-select-window hook invokes:  agent-tab-indicator.sh clear-current
#   (no stdin, no TMUX_PANE → operates on the now-active window).
#
#   agent-tab-watcher.sh (companion daemon) seeds `idle` for hook-less
#   agents and garbage-collects state when the agent process dies — this
#   script never has to handle crashed/killed agents.
#
# Modes:
#   idle         SessionStart        → mark present (skipped for compact
#                                      restarts); a fresh session with no title
#                                      yet shows "<project>/New Session";
#                                      unsets @agent_asleep (AGENT SLEEP: the
#                                      agent is back)
#   running      UserPromptSubmit    → turn started; claude: topic-drift check
#                                      (agent-topic-drift.awk); refresh
#                                      @agent_summary
#   heartbeat    PostToolUse         → re-arm running mid-turn: from failed
#                                      only for a main-agent tool call, from
#                                      needs-input only when the tool call is
#                                      the asker's own (@agent_ask_from)
#                                      and never over a raised ask, or
#                                      from idle when
#                                      @agent_pending marks an answered
#                                      permission prompt — from bare
#                                      idle/done only when another Stop hook
#                                      blocked that stop (A BLOCKED STOP), so
#                                      a late tool call can't resurrect a
#                                      finished tab; never parses stdin —
#                                      payloads can be huge (a peek at its
#                                      first 8 KB, never while running)
#   needs-approval  PermissionRequest, and Notification(permission_prompt)
#                → sets needs-input (YELLOW). Both events describe the SAME
#                                      gate: PermissionRequest is structural
#                                      (always fires, carries the tool name),
#                                      the Notification is the "look over
#                                      here" that Claude suppresses while the
#                                      terminal is focused, and it names
#                                      nothing. That asymmetry is why sorting
#                                      approvals from questions kept failing,
#                                      and why they no longer are: one state,
#                                      and the tab name says which session.
#   subagent-stop  SubagentStop        → the asking subagent's end ends its
#                                      gate (ASKER GATE); else inert
#   failed       StopFailure         → the TURN ITSELF died (529, overloaded).
#                                      Red. Nothing is waiting on an answer;
#                                      something broke. Asserted like the
#                                      other attention state (focus ≠ fixed)
#                                      and discharged by the focus hook.
#                                      EXCEPT error == rate_limit (a usage
#                                      limit): `paused` + @agent_limit, see
#                                      RATE-LIMITED AGENTS.
#   done         Stop                → turn finished; refresh @agent_summary;
#                                      not tinted if a client is watching it;
#                                      a turn ANOTHER AGENT started finishes
#                                      quiet (AGENT-ORIGINATED TURNS below);
#                                      a SUBAGENT's open gate stands through
#                                      it (ASKER GATE)
#   interrupt    a turn cancelled    → codex/opencode/grok/agy (Grok's
#                                      StopCancelled, agy's USER_CANCELED
#                                      Stop): idle, label kept; a
#                                      grok cancel by the runtime finishes
#                                      as `done` (see GROK)
#   settle       Notification(idle_prompt), grok → running → idle ONLY, the
#                                      backstop for a turn end no Stop
#                                      reported, once running has stood
#                                      50 s; inert in every other state
#   clear        SessionEnd          → remove state (skipped for clear/resume,
#                                      which are followed by a new SessionStart,
#                                      and for a window with @agent_asleep: the
#                                      sleep's kill, the tab stays the agent)
#   recheck      by hand              → judge a claude tab's label now
#   clear-current  focus hook        → attention states → idle once seen;
#                                      needs-input also stamps @agent_pending
#                                      so the answered turn resumes as running
#
# "Seen-it" semantics: a tinted tab discharges to idle when you focus it
# (clear-current); `done` additionally isn't tinted if its window is already
# being watched. needs-input and failed always tint, so neither a prompt nor
# a dead turn is ever lost.
# Answering a permission prompt usually REQUIRES focusing the window, and the
# focus discharge destroys needs-input before any heartbeat can re-arm from
# it — so heartbeat's needs-input path alone left the tab idle for the rest
# of the turn (user-reported desync). The @agent_pending stamp bridges the
# gap: focus-discharge of needs-input stamps it, the next heartbeat that finds
# the dialog gone consumes it and restores running.

set -euo pipefail

command -v tmux >/dev/null 2>&1 || exit 0

mode="${1:-}"
agent="${2:-}"
# UserPromptSubmit's stdout is CONTEXT for the model (Claude adds plain text
# to the prompt; both Claude and Codex read hookSpecificOutput JSON). The only
# thing this hook may ever print there is the agent-origin additionalContext
# (see AGENT-ORIGINATED TURNS), written explicitly to fd 3. Everything else -
# a stray tmux message, a helper's echo - goes to /dev/null.
if [ "$mode" = running ]; then
    exec 3>&1 1>/dev/null
fi
# The sidebar detail the next set_state writes (see set_state/take_detail).
dkind=""
dtext=""
# set_state's @agent_pending op ("set" | "unset" | "") and its "wrote" flag.
pend_op=""
ss_wrote=0
# set_state's discharge flag: 1 stamps @agent_seen_at (see set_state).
seen_op=""
# set_state's @agent_since override ("<epoch> <state>", used only when the
# state changes; a quiet finish restores the stamp the window had) and extra
# tmux commands to run in the SAME command list (ss_add). Both consumed.
ss_since=""
ss_extra=()
# owner_current's answer for this process ("" = not asked yet, 1, 0). See
# owner_current.
OWNER_MEMO=""

JQ="$(command -v jq || true)"
# Codex hooks run in a shared app-server. Its inherited TMUX_PANE belongs to
# whoever originally started the daemon, not necessarily this conversation.
# Resolve the exact client/thread binding before any tmux reads or mutations.
payload=""
# CODEX SUBAGENTS ON THE PARENT'S TAB (2026-12-14). A codex subagent is a
# thread of its own inside the same frontend (spawn_agent; threads.thread_source
# `subagent`, thread_spawn_edges child -> parent), and its hooks carry ITS
# thread id as session_id, which no terminal is bound to. Most of its events
# are not the tab's (its Stop is not the main turn's end), but its approval
# prompt IS shown in the main TUI and blocks on Mack: as a Claude subagent's
# PermissionRequest does, it raises the PARENT's tab needs-input with the
# subagent as the asker (@agent_ask_from <child thread id>), and only that
# subagent's next tool call (heartbeat) or its end (subagent-stop) re-arms
# it. CX_SUB = the subagent's thread id when this hook is one routed so.
# CXSUB_DIR marks a child with a gate open, so a subagent's ordinary tool
# calls (the heartbeat) pay nothing beyond the failed resolve they always
# paid: only a marked child's are routed.
CX_SUB=""
CXSUB_DIR="${TMPDIR:-/tmp}"; CXSUB_DIR="${CXSUB_DIR%/}/agent-tab-cxsub.${UID:-0}"
# CODEX: A STOP THE INBOX CONTINUES (the done mode). HOOK_T0: this hook's
# start, s; a deferred re-run carries its first run's (AGENT_TAB_CX_T0).
printf -v HOOK_T0 '%(%s)T' -1 2>/dev/null || HOOK_T0=$(date +%s)
case "${AGENT_TAB_CX_T0:-}" in ''|*[!0-9]*) ;; *) HOOK_T0="$AGENT_TAB_CX_T0" ;; esac
CX_INBOX_WAIT=3
CX_INBOX_STALE=600
# cx_inbox_cont THREAD T0: 0 = codex-inbox blocked this Stop (THREAD's
# .continuing touched at or after T0, and not stale); 2 = not decided yet
# (a message waiting for the inbox, *.msg or one it is claiming, or an
# older fresh marker it may be about to remove); 1 = no continuation. The
# root is codex-inbox's: $CODEX_INBOX_DIR, else
# ${XDG_STATE_HOME:-~/.local/state}/tmux-mcp/codex-inbox. Builtins, plus one
# stat when a marker exists.
cx_inbox_cont() {
    local sid="$1" t0="$2" d m now
    local -a msgs
    case "$sid" in ''|*[!A-Za-z0-9_-]*) return 1 ;; esac
    d="${CODEX_INBOX_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/tmux-mcp/codex-inbox}/$sid"
    [ -d "$d" ] || return 1
    if [ -f "$d/.continuing" ]; then
        m=$(stat -f %m "$d/.continuing" 2>/dev/null || true)
        printf -v now '%(%s)T' -1 2>/dev/null || now=$(date +%s)
        case "$m" in
            ''|*[!0-9]*) ;;
            *) if [ $((now - m)) -lt "$CX_INBOX_STALE" ]; then
                   [ "$m" -ge "$t0" ] && return 0
                   return 2
               fi ;;
        esac
    fi
    msgs=("$d"/[0-9]*.msg "$d"/[0-9]*.msg.claimed.*)
    local f
    for f in "${msgs[@]}"; do [ -e "$f" ] && return 2; done
    return 1
}
# cx_inbox_defer: the undecided case. A detached job polls cx_inbox_cont
# every 0.2 s for CX_INBOX_WAIT s: blocked -> nothing to write; no
# continuation (or still undecided at the end) -> this same Stop again, with
# its payload, AGENT_TAB_CX_INBOX_DONE set (no second deferral) and this
# run's start as its T0.
cx_inbox_defer() {
    local tmp self="${BASH_SOURCE[0]}"
    tmp=$(mktemp "${TMPDIR:-/tmp}/agent-tab-cxstop.XXXXXX" 2>/dev/null) || return 0
    printf '%s' "$payload" > "$tmp" 2>/dev/null || { rm -f "$tmp"; return 0; }
    (
        n=$((CX_INBOX_WAIT * 5)); rc=2
        while [ "$n" -gt 0 ]; do
            sleep 0.2; n=$((n - 1))
            rc=0; cx_inbox_cont "$AGENT_TAB_OWNER_SESSION" "$HOOK_T0" || rc=$?
            [ "$rc" = 2 ] || break
        done
        if [ "$rc" != 0 ]; then
            AGENT_TAB_CX_INBOX_DONE=1 AGENT_TAB_CX_T0="$HOOK_T0" bash "$self" "$mode" "$agent" < "$tmp"
        fi
        rm -f "$tmp"
    ) </dev/null >/dev/null 2>&1 &
    disown 2>/dev/null || true
    return 0
}
cx_parent_of() {
    local c="$1" db="$HOME/.codex/state_5.sqlite"
    case "$c" in ''|*[!0-9a-fA-F-]*) return 1 ;; esac
    [ -f "$db" ] && command -v sqlite3 >/dev/null 2>&1 || return 1
    sqlite3 -readonly "$db" "select parent_thread_id from thread_spawn_edges where child_thread_id='$c' limit 1" 2>/dev/null
}
if [ "$agent" = codex ]; then
    [ -n "$JQ" ] || exit 0
    payload=$(cat 2>/dev/null || true)
    cx_aid=$("$JQ" -r '.agent_id // empty' <<<"$payload" 2>/dev/null || true)
    owner_sid=$("$JQ" -r '.session_id // empty' <<<"$payload" 2>/dev/null || true)
    if [ -n "$cx_aid" ]; then
        # A subagent named by agent_id under the parent's session_id (the
        # Claude shape): only its end is the tab's business.
        [ "$mode" = subagent-stop ] || exit 0
        CX_SUB="${cx_aid//[^A-Za-z0-9_.-]/}"
    fi
    owner=$("$HOME/.local/bin/codex-terminal-owner" resolve "$owner_sid" 2>/dev/null || true)
    if [ "$("$JQ" -r '.status // empty' <<<"$owner" 2>/dev/null || true)" != bound ]; then
        # Not a bound thread: a subagent's own hook, routed to its parent's
        # binding for a gate (needs-approval), that gate's answer (a marked
        # child's heartbeat) or its end (subagent-stop); anything else, and
        # a thread with no parent, is dropped as before.
        case "$mode" in
            needs-approval|subagent-stop) ;;
            heartbeat) [ -n "$owner_sid" ] && [ -f "$CXSUB_DIR/$owner_sid" ] || exit 0 ;;
            *) exit 0 ;;
        esac
        [ -z "$CX_SUB" ] || exit 0
        cx_par=$(cx_parent_of "$owner_sid") || exit 0
        case "$cx_par" in ''|*[!0-9a-fA-F-]*) exit 0 ;; esac
        owner=$("$HOME/.local/bin/codex-terminal-owner" resolve "$cx_par" 2>/dev/null || true)
        [ "$("$JQ" -r '.status // empty' <<<"$owner" 2>/dev/null || true)" = bound ] || exit 0
        CX_SUB="${owner_sid//[^A-Za-z0-9_.-]/}"
        owner_sid="$cx_par"
    fi
    export AGENT_TAB_SOCKET=$("$JQ" -r '.tmux_socket' <<<"$owner")
    export TMUX_PANE=$("$JQ" -r '.pane' <<<"$owner")
    export TMUX="$AGENT_TAB_SOCKET,0,0"
    export AGENT_TAB_OWNER_SESSION="$owner_sid"
    export AGENT_TAB_OWNER_TOKEN=$("$JQ" -r '.token' <<<"$owner")
    export AGENT_TAB_OWNER_BINDING=$("$JQ" -r '.binding_id' <<<"$owner")
    # The resolved record itself, for the detached condenser (owner_current).
    export AGENT_TAB_OWNER_RECORD=$("$JQ" -c . <<<"$owner")
    reconcile_binding=$("$JQ" -r '.terminal_binding_id // empty' <<<"$payload" 2>/dev/null || true)
    [ -z "$reconcile_binding" ] || [ "$reconcile_binding" = "$AGENT_TAB_OWNER_BINDING" ] || exit 0
    # This resolve IS owner_current's answer for this hook: the binding and
    # token it would compare were just copied out of this same bound record.
    # Re-resolving cost ~150 ms each (python + a ps ancestor walk + tmux), and
    # a no-op heartbeat paid it three times, on every codex tool call, which
    # codex blocks on (2026-10-22).
    OWNER_MEMO=1
fi
# A FOREIGN AGENT'S TOOL SHELL (2026-10-22). A claude (or opencode) started by
# another agent's tool call - codex's shell running `claude -p "..."` -
# inherits that agent's TMUX_PANE, and its hooks then drive the PARENT's tab:
# SessionStart repainted codex's running window as an idle claude "New
# Session" and dropped its owner binding, SessionEnd's clear_state wiped it,
# and codex's next hook (sid mismatch) cleared it again - the codex turn read
# idle until its Stop. Codex marks its tool shells with these two; the
# OpenCode plugin's PARENT_AGENT_ENV skips on the same pair (not on
# AGENT_PTY: a pty-MCP shell owns its own pane, and a headless claude there
# paints it). Claude-in-Claude is caught after the pane lookup (nested_agent).
# A grok, copilot or agy in codex's tool shell is the same case.
case "$agent" in
    claude|opencode|grok|copilot|agy) [ -z "${CODEX_THREAD_ID:-}${CODEX_SANDBOX:-}" ] || exit 0 ;;
esac
# COPILOT AND AGY ARE NEVER HEADLESS HERE. ai-exec (the title condenser's,
# closed-tabs', stash's and chezmoi-commit's model calls) runs `copilot` with
# its prompt piped in and CUA_NOTCH_IGNORE=1; that run's hooks fire like a
# TUI's and must not paint whatever pane its caller sat in. (The rest - `-p`,
# no tty - is checked after the pane lookup: HEADLESS COPILOT/AGY.)
case "$agent" in
    copilot|agy) [ "${CUA_NOTCH_IGNORE:-}" != 1 ] || exit 0 ;;
esac
# COPILOT RUNNING CLAUDE'S HOOKS. Copilot CLI also runs the hooks of a repo's
# .claude/settings.json(.local) as its own; those call `<mode> claude` with a
# Copilot payload. Copilot sets COPILOT_HOOK_DEPTH in every command hook's
# environment and Claude never does: drop them, as GROK_HOOK_EVENT below.
[ "$agent" != claude ] || [ -z "${COPILOT_HOOK_DEPTH:-}" ] || exit 0
# GROK RUNNING CLAUDE'S HOOKS. Grok Build runs every ~/.claude/settings.json
# hook too while its [compat.claude] hooks are on (the default; dot_zshenv
# turns them off with GROK_CLAUDE_HOOKS_ENABLED=0). Those call `<mode> claude`
# with a Grok payload, which double-paints the tab next to Grok's own
# `<mode> grok` hooks and labels it a claude. Grok's runner sets
# GROK_HOOK_EVENT in every hook's environment, Claude never does: drop them.
[ "$agent" != claude ] || [ -z "${GROK_HOOK_EVENT:-}" ] || exit 0
[ -n "${TMUX:-}" ] || exit 0

# THE HARNESS (@agent_harness). abby (~/.local/bin/abby: Claude Code on
# abliteration.ai) is plain `claude` run with CLAUDE_CONFIG_DIR=~/.claude-abby,
# so its hooks arrive as `<mode> claude`. A claude hook whose config dir's
# basename is .claude-abby (trailing slashes stripped) marks the window
# @agent_harness abby; every other kind-writing hook unsets it, so a pane that
# goes from abby to plain claude (or codex) is corrected. Builtins only: this
# runs on every hook, heartbeat included.
HARNESS=""
if [ "$agent" = claude ] && [ -n "${CLAUDE_CONFIG_DIR:-}" ]; then
    harness_dir="$CLAUDE_CONFIG_DIR"
    while [ "$harness_dir" != "${harness_dir%/}" ]; do harness_dir="${harness_dir%/}"; done
    [ "${harness_dir##*/}" != .claude-abby ] || HARNESS=abby
fi

# kind_add WIN: append @agent_kind (and @agent_harness: set, or unset) to the
# CALLER's `cmd` (non-empty: these ride its command list after a `;`), for a
# hook from a known agent. One place for the pair, so the two never part.
kind_add() {
    case "$agent" in
        claude|codex|opencode|grok|copilot|agy)
            cmd+=(\; set-option -w -t "$1" @agent_kind "$agent")
            if [ -n "$HARNESS" ]; then
                cmd+=(\; set-option -w -t "$1" @agent_harness "$HARNESS")
            else
                cmd+=(\; set-option -uw -t "$1" @agent_harness)
            fi ;;
    esac
}

# Detached condensers inherit the explicit socket too; a pane/window id by
# itself is not unique across tmux servers.
tmux() {
    if [ -n "${AGENT_TAB_SOCKET:-}" ]; then
        command tmux -S "$AGENT_TAB_SOCKET" "$@"
    else
        command tmux "$@"
    fi
}

# STATE NOTICE. A write that changes a window's @agent_state posts the Darwin
# notification com.mackhaymond.tmux.agent-state (no payload; it means
# "re-read"). CuaNotch listens and re-checks its tmux rows against tmux, so a
# tab cleared here (a visit, an ⌥S landing, the watcher's discharge) clears
# in the notch at the same moment: for tmux rows, tmux's verdict wins. The
# watcher posts the same name. AGENT_STATE_NOTICE overrides the name; set it
# empty to post nothing (tests).
notify_state() {
    local name="${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}"
    [ -n "$name" ] || return 0
    notifyutil -p "$name" >/dev/null 2>&1 || true
}

# owns_window, answered once per window per process: compose_summary asks
# before it writes anything (the SUMMARY KEY rides in tmux calls that bypass
# set_summary), and set_summary's own check then costs a codex hook nothing
# more. A process is one hook event, or one worker whose first ask is at
# paint time, so the answer can't go stale in between.
OWN_MEMO=""
owns_window_once() {
    case "$OWN_MEMO" in
        "$1:1") return 0 ;;
        "$1:0") return 1 ;;
    esac
    if owns_window "$1"; then OWN_MEMO="$1:1"; return 0; fi
    OWN_MEMO="$1:0"
    return 1
}

owns_window() {
    [ -z "${AGENT_TAB_OWNER_SESSION:-}" ] && return 0
    [ "$(tmux show-options -wqv -t "$1" @agent_session_id 2>/dev/null)" = "$AGENT_TAB_OWNER_SESSION" ] &&
        [ "$(tmux show-options -wqv -t "$1" @agent_owner_token 2>/dev/null)" = "$AGENT_TAB_OWNER_TOKEN" ] &&
        owner_current
}

# Memoized per process like owns_window_once (OWNER_MEMO; the codex hook seeds
# it from its own resolve): one hook event is one answer, and the detached
# condenser's first ask is at paint time.
owner_current() {
    [ -z "${AGENT_TAB_OWNER_SESSION:-}" ] && return 0
    case "$OWNER_MEMO" in
        1) return 0 ;;
        0) return 1 ;;
    esac
    if owner_resolve; then OWNER_MEMO=1; return 0; fi
    OWNER_MEMO=0
    return 1
}

owner_resolve() {
    local current status
    current=$("$HOME/.local/bin/codex-terminal-owner" resolve "$AGENT_TAB_OWNER_SESSION" 2>/dev/null || true)
    status=$("$JQ" -r '.status // empty' <<<"$current" 2>/dev/null || true)
    if [ "$status" = bound ]; then
        [ "$("$JQ" -r '.binding_id // empty' <<<"$current" 2>/dev/null)" = "$AGENT_TAB_OWNER_BINDING" ] &&
            [ "$("$JQ" -r '.token // empty' <<<"$current" 2>/dev/null)" = "$AGENT_TAB_OWNER_TOKEN" ]
        return
    fi
    # A direct binding (direct_owner) is found by walking up from the hook to
    # its Codex frontend. The detached condenser is a tmux-server child with
    # no such ancestor, so resolve says unbound there and every condensed
    # title was dropped. It carries the record the hook resolved instead:
    # `valid` re-derives the token from that frontend's pid+start, socket and
    # pane and checks the process is still alive on that pane's tty, so a
    # stale condenser cannot vouch for a window another session now owns.
    case "$mode" in condense-locked) ;; *) return 1 ;; esac
    [ -n "${AGENT_TAB_OWNER_RECORD:-}" ] || return 1
    "$HOME/.local/bin/codex-terminal-owner" valid "$AGENT_TAB_OWNER_SESSION" "$AGENT_TAB_OWNER_TOKEN" \
        <<<"$AGENT_TAB_OWNER_RECORD" >/dev/null 2>&1
}
# Shared with CuaNotch's cua-notch-agent-hook: the one implementation of "is
# background work from this session still out?". See its header.
BG_PENDING="$HOME/.local/bin/agent-bg-pending"
# ...and of "does the turn that just ended ask Mack for something?" (cua-notch
# 547f0e7; its header has the contract). See ASKS WHILE WORK IS OUT in done.
TURN_ASKS="$HOME/.local/bin/agent-turn-asks"
# The Stop hook's synchronous --marker-only call: SIGTERMed past this (s).
# The ONLY call: there is no detached full (model) run any more (EXPLICIT
# ONLY, in ASKS WHILE WORK IS OUT).
ASK_SYNC_BUDGET=0.3

# Watchdog for the companion daemon. agent-tab-watcher.sh is spawned exactly
# once, from tmux.conf, so if it ever dies mid-session (stray pkill, OOM, a
# tmux hiccup) everything it drives silently stops — no blink (the glyph
# freezes on the @agent_blink=unset color), no workflow gear, no presence
# seeding, no GC — until the next `prefix r`, and nothing surfaces the failure.
# Hooks fire constantly, so re-assert it here. Respawn goes through the tmux
# server so the daemon outlives this short-lived hook process. PIDFILE path
# must match the watcher's.
#
# NO FORKS WHEN HEALTHY (2026-10-22). The checks below cost a ps, a date and a
# stat on every hook - every tool call - where this header used to promise
# none. Only a TURNING watcher restamps its pidfile (each tick, and never over
# a successor's), so "the pidfile changed after a moment we know is under 30 s
# ago" proves the whole chain - alive, ours, not wedged - with builtins:
# $SEEN holds the epoch it was last written at (by the slow path below, once
# it has proved a beat), and `-nt` compares the two mtimes. Past 30 s, or
# with no tick since, the slow path runs exactly as before and rewrites the
# mark. So a busy turn pays the forks about once per 30 s, not per tool call.
ensure_watcher() {
    local pidfile seen_mark seen="" pid="" now beat
    pidfile="${TMPDIR:-/tmp}/agent-tab-watcher.${UID:-$(id -u)}.pid"
    seen_mark="${pidfile%.pid}.hookseen"
    printf -v now '%(%s)T' -1 2>/dev/null || now=$(date +%s 2>/dev/null || echo 0)
    # The group: a missing mark is a failed redirect, which bash reports
    # before a 2>/dev/null on the command itself would take effect.
    { read -r seen < "$seen_mark"; } 2>/dev/null || seen=""
    case "$seen" in ''|*[!0-9]*) seen=0 ;; esac
    if [ $((now - seen)) -lt 30 ] && [ "$pidfile" -nt "$seen_mark" ]; then
        return 0
    fi
    if [ -f "$pidfile" ]; then
        read -r pid < "$pidfile" 2>/dev/null || pid=""
    fi
    # `kill -0` alone answers "some process exists", not "the watcher is
    # alive": the daemon only unlinks its pidfile on a clean EXIT, and pids
    # here wrap in ~15 min, so a stale file usually points at an unrelated
    # live process. That reads as HEALTHY and the watchdog never fires —
    # the one failure it exists to catch, silently. Confirm identity before
    # believing it (one ps, on the slow path only - see NO FORKS WHEN HEALTHY).
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
        case "$(ps -o command= -p "$pid" 2>/dev/null)" in
            *"/agent-tab-watcher.sh")
                # ...and that it is still TURNING, not merely resident. The
                # daemon restamps this file every tick, so a stale mtime means
                # a wedged loop: alive to every liveness test we have, but no
                # longer reconciling, and invisible because a frozen blink now
                # renders as plain blue (= idle). 30s is 30 ticks of grace.
                # Kill it so the respawn below isn't refused by the singleton.
                beat=$(stat -f %m "$pidfile" 2>/dev/null || echo 0)
                if [ $((now - beat)) -lt 30 ]; then
                    # The mark for the fast path: written now, so a pidfile
                    # newer than it is a beat inside the next 30 s.
                    printf '%s\n' "$now" 2>/dev/null > "$seen_mark" || true
                    return 0
                fi
                # TERM then CONT: a wedge that is STOPPED rather than blocked
                # leaves the TERM merely pending, so it would sit there
                # holding the singleton while the respawn piles a second
                # daemon on top — two of them toggle @agent_blink per tick
                # and cancel out, which is the exact symptom this file exists
                # to avoid. CONT wakes it to process the pending signal.
                kill "$pid" 2>/dev/null || true
                kill -CONT "$pid" 2>/dev/null || true
                ;;
        esac
    fi
    tmux run-shell -b "bash $HOME/.config/tmux/scripts/agent-tab-watcher.sh" 2>/dev/null || true
}
ensure_watcher

# ------------------------------------------------------------ agent slots
# set_state STAMPS a window's @agent_slot the moment it puts the window in
# the Active set (see SLOT CORE and slot_stamp), so a new agent has its
# number before the watcher's next tick. The core needs bash 4+: under an
# older bash the hook leaves all of it to the watcher's tick.
SLOT_OK=0
slot_locked=0
[ "${BASH_VERSINFO[0]:-0}" -lt 4 ] || SLOT_OK=1
# THE SHARED CORES (LIMIT CORE: limit_text, codex_reset_epoch,
# codex_limit_parse; SLOT CORE: the agent-slot rules and lock) live in
# agent-core-lib.sh, ONE copy sourced by this script and the watcher.
CORE_LIB="${BASH_SOURCE[0]%/*}/agent-core-lib.sh"
[ -r "$CORE_LIB" ] || CORE_LIB="$HOME/.config/tmux/scripts/agent-core-lib.sh"
. "$CORE_LIB"

# ---------------------------------------------------------------- helpers

window_state() {
    tmux show-options -wqv -t "$1" @agent_state 2>/dev/null || true
}

# Is the user actually LOOKING at the agent's window? $watched is its
# #{window_active_clients}, read by the caller (the hook body). A watched window in a WezTerm that is behind Slack is not being
# seen, and until 2026-08-25 `done` skipped its tint on the watched test
# alone - the one case where a finish could be missed with no colour ever
# shown. Now both: the window is active for a client AND WezTerm is
# frontmost. Two lsappinfo forks, ~11ms, and only on the events that would
# tint. Mack's ask: a yellow or green that lands while he is sitting on that
# tab with WezTerm focused clears at once.
watched=0
MASTER=""   # THE MASTER: set by the same read
viewing_now() {
    [ "$watched" -gt 0 ] || return 1
    [ "$(lsappinfo info -only bundleid "$(lsappinfo front 2>/dev/null)" 2>/dev/null)" = \
      '"CFBundleIdentifier"="com.github.wez.wezterm"' ]
}


set_state() {
    # Write + redraw only on change; heartbeat fires on every tool call and
    # must not churn the status line. Writes are best-effort: the window can
    # close between the read and the write, and a failed write must not make
    # the hook exit nonzero (codex treats hook exit status as a gate).
    #
    # @agent_since ("<epoch> <state>", the roster's elapsed column and the
    # jump order) is stamped HERE, at the transition, not only by the
    # watcher: the watcher compares once per tick, and a tick can take 4-6s,
    # so done->running->done inside one tick kept the OLD stamp. The watcher
    # still stamps as the backstop for writers that bypass this function; a
    # stamp written here already matches the live state, so it leaves it be.
    # Change-only like the state write, so the no-op heartbeat stays fork-free.
    # ONE tmux invocation for both: the server runs a command list as a unit,
    # so the watcher's snapshot can't land between them and restamp the new
    # state against a stale stamp (and it saves a fork).
    #
    # The globals dkind/dtext (set by take_detail, or dkind=- to unset) are
    # the @agent_detail_kind / @agent_detail for the event that caused this
    # transition; empty dkind leaves them. CONSUMED here (reset on entry), so
    # a detail is written by exactly the one set_state its mode meant it for.
    # Globals rather than arguments so every call site keeps the plain
    # `set_state "$win" <state>` shape — cua-notch's dev/check-invariants pins
    # `        set_state "$win" failed` verbatim (its failure-state agree).
    # They ride in the SAME command list, unconditionally (an unchanged state
    # can still carry a new detail: a second gate, a new question), so a
    # reader never pairs a new state with the previous event's detail.
    # @agent_kind rides along on any write made by an agent hook. The
    # heartbeat sets no detail, so its no-change call stays fork-free.
    # The detail is never rendered by the status line: no refresh for it.
    #
    # pend_op (global, consumed like dkind): "set" stamps @agent_pending,
    # "unset" removes it, IN this command list. idle + pending holds the
    # window's agent slot, so the pair must never be seen half-written: a
    # stamp under the slot lock in between would read bare idle and give the
    # number away. ss_wrote=1 says this call reached the write (callers fall
    # back to their own pending write when it did not, as before).
    #
    # A change INTO the Active set stamps @agent_slot here (slot_stamp), in
    # the same command list, when the window has no valid one.
    #
    # seen_op (global, consumed like dkind): 1 = this write DISCHARGES the
    # window (the user saw it: viewing_now, clear-current), so it stamps
    # @agent_seen_at "<epoch>" in the same command list and posts the STATE
    # NOTICE even when the state itself was already idle (the hooks race).
    # CuaNotch's contract: never unset, always the latest discharge; it acks
    # a done/input row whose stamp is no earlier than 1 s before the row's -
    # an input row only once the state itself reads idle/unset (or running,
    # for an ask): TmuxSeen.swift tmuxTruthAcks. A seen_at stamped on a
    # window that STAYS needs-input (a raised ask's look) acks nothing there.
    #
    # ss_since / ss_extra (globals, consumed like dkind): the AGENT-ORIGINATED
    # TURNS bookkeeping (@agent_turn_origin, @agent_turn_result, the
    # @agent_prior_* save/restore, @agent_inbound) rides in this same command
    # list, so the notch never reads a turn result ahead of the state it
    # describes, and a restored state never pairs with a fresh stamp.
    local win="$1" new="$2" dk="$dkind" dt="$dtext" po="$pend_op" so="$seen_op" cur ts
    local sv="$ss_since"
    local -a cmd=() ex=(${ss_extra[@]+"${ss_extra[@]}"})
    dkind=""; dtext=""; pend_op=""; seen_op=""; ss_wrote=0; ss_since=""; ss_extra=()
    cur=$(window_state "$win")
    # A call that would write nothing returns BEFORE the ownership check:
    # owns_window is two show-options plus (codex) an owner resolve, and an
    # unchanged running->running heartbeat must not pay for a no-op.
    [ "$cur" != "$new" ] || [ -n "$dk$po$so" ] || [ "${#ex[@]}" -gt 0 ] || return 0
    owns_window "$win" || return 0
    if [ "$cur" != "$new" ]; then
        printf -v ts '%(%s)T' -1 2>/dev/null || ts=$(date +%s)
        cmd=(set-option -w -t "$win" @agent_state "$new" \;
             set-option -w -t "$win" @agent_since "${sv:-$ts $new}")
        # Leaving needs-input answers its gate: who asked goes with it, in
        # the same command (ASKER GATE, heartbeat). One place, so every way
        # out (a prompt, a discharge, Stop, a failure, a restore) drops it.
        # So does @agent_ask_bg (ASKS WHILE WORK IS OUT): it only ever
        # describes the needs-input it was raised with.
        [ "$cur" != needs-input ] || cmd+=(\; set-option -uw -t "$win" @agent_ask_from \;
                                          set-option -uw -t "$win" @agent_ask_bg)
    fi
    # The gate's identity (prompt_mint) goes when the gate does. idle +
    # @agent_pending is a gate Mack only LOOKED at, its dialog still up: a
    # look never changes the nonce. A gate's own mint rides in ss_extra,
    # after this.
    case "$cur:$new:$po" in
        *:needs-input:*|*:idle:set) ;;
        needs-input:*|idle:*)
            cmd+=(${cmd[0]+\;} set-option -uw -t "$win" @agent_prompt_nonce \;
                  set-option -uw -t "$win" @agent_prompt_input_hash) ;;
    esac
    # ...and a turn that ended or began closes the gates it had open
    # (gate_drop, set per mode): all of them, or all but a subagent's.
    case "$gate_drop" in
        all) cmd+=(${cmd[0]+\;} set-option -uw -t "$win" @agent_prompt_open) ;;
        main)
            cmd+=(${cmd[0]+\;} if-shell -F -t "$win" '#{@agent_prompt_open}'
                  "set-option -w -F -t $win @agent_prompt_open '#{s/ (main|note)~[^ ]*//:@agent_prompt_open}'")
            # (A gate that stands through it: needs-input, or a seen one, "set".)
            if [ "$new" = needs-input ] || [ "$po" = set ]; then
                local PP
                prompt_publish "$win"
                cmd+=(\; "${PP[@]}")
            fi ;;
    esac
    if [ "$dk" = - ]; then
        cmd+=(${cmd[0]+\;} set-option -uw -t "$win" @agent_detail_kind \;
              set-option -uw -t "$win" @agent_detail)
    elif [ -n "$dk" ]; then
        cmd+=(${cmd[0]+\;} set-option -w -t "$win" @agent_detail_kind "$dk" \;
              set-option -w -t "$win" @agent_detail "$dt")
    fi
    local pts=""   # the pending stamp this call writes (slot_active reads it)
    case "$po" in
        set) printf -v pts '%(%s)T' -1 2>/dev/null || pts=$(date +%s)
             cmd+=(${cmd[0]+\;} set-option -w -t "$win" @agent_pending "$pts") ;;
        unset) cmd+=(${cmd[0]+\;} set-option -uw -t "$win" @agent_pending) ;;
    esac
    if [ "$so" = 1 ]; then
        [ -n "${ts:-}" ] || { printf -v ts '%(%s)T' -1 2>/dev/null || ts=$(date +%s); }
        cmd+=(${cmd[0]+\;} set-option -w -t "$win" @agent_seen_at "$ts")
    fi
    [ "${#ex[@]}" -gt 0 ] && cmd+=(${cmd[0]+\;} "${ex[@]}")
    [ "${#cmd[@]}" -gt 0 ] || return 0
    kind_add "$win"
    slot_locked=0
    if [ "$SLOT_OK" = 1 ] && { [ "$cur" != "$new" ] || [ "$po" = set ]; } \
       && slot_active "$new" "$pts" "" ""; then
        slot_stamp "$win"
    fi
    tmux "${cmd[@]}" 2>/dev/null || true
    if [ "$slot_locked" = 1 ]; then
        slot_unlock
        slot_locked=0
        trap - INT TERM HUP
    fi
    ss_wrote=1
    # Every write here can move a verdict agent-status publishes, a
    # same-state one too (@agent_ask_bg/_from, @agent_detail_kind,
    # @agent_pending, @agent_turn_*), and serve re-derives only on the
    # notice: post it whenever the list was non-empty (it was, to get here).
    # Before the status line's redraw: the sidebar waits on this one.
    notify_state
    [ "$cur" = "$new" ] || tmux refresh-client -S 2>/dev/null || true
    # DELEGATED CHILDREN: a child's state moved, so its parent's @agent_kids /
    # @agent_kids_ask may have - reconciled now, not a watcher tick later.
    # KIDS_PARENT is read with the hook body's `watched` (never by the
    # heartbeat, which stays fork-free; the watcher's tick covers it).
    [ "$cur" = "$new" ] || [ -z "${KIDS_PARENT:-}" ] || kids_now
    return 0
}

# slot_stamp WIN, from set_state: WIN is entering the Active set. Appends
# `@agent_slot N` (plus the unsets that move N off any window still carrying
# it stale) to set_state's cmd, so the number lands in the SAME tmux call as
# the state. A cheap look first, no lock, no list: a window that already has a
# valid slot keeps it (that is what makes it sticky), and one whose session is
# hidden is left to the watcher (which finds a visible link if it has one).
# Otherwise the slot lock (SLOT CORE) is taken and held until set_state has
# written: one list-windows -a, the lowest number no other active window
# holds. A lock not won in ~1 s skips the stamp; the watcher's tick does it.
slot_stamp() {
    local w="$1" pre s sess rows
    pre=$(tmux display-message -p -t "$w" "#{@agent_slot}${SLOT_US}#{session_name}" 2>/dev/null || true)
    s="${pre%%"$SLOT_US"*}"
    slot_valid "$s" && return 0
    sess=""
    case "$pre" in *"$SLOT_US"*) sess="${pre#*"$SLOT_US"}" ;; esac
    case "$SLOT_EXCLUDE" in *" $sess "*) return 0 ;; esac
    slot_lock || return 0
    slot_locked=1
    # A signal mid-section exits through the unlock (set_state clears this).
    trap 'slot_unlock; exit 0' INT TERM HUP
    rows=$(tmux list-windows -a -F "$SLOT_FMT" 2>/dev/null || true)
    slot_fold "$rows"
    [ -n "${S_VIS[$w]:-}" ] || return 0           # gone, or hidden everywhere
    slot_valid "${S_SLOT[$w]:-}" && return 0      # stamped since the look
    slot_take "$w"
    cmd+=(\; set-option -w -t "$w" @agent_slot "$slot_n" "${slot_cmd[@]}")
}

clear_state() {
    local win="$1"
    local cur
    cur=$(window_state "$win")
    tmux set-option -uw -t "$win" @agent_state 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_summary 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_summary_cond \; \
         set-option -uw -t "$win" @agent_summary_key 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_pending 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_rollout \; \
         set-option -uw -t "$win" @agent_record 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_session_id 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_owner_token 2>/dev/null || true
    tmux set-option -uw -t "$win" @agent_since 2>/dev/null || true
    # The sidebar's per-window fields (see set_state), one call for all three,
    # plus the birth mark (agent-birth.conf): an agent that came and went
    # before the watcher ever saw it must not leave the window held.
    tmux set-option -uw -t "$win" @agent_kind \; \
         set-option -uw -t "$win" @agent_harness \; \
         set-option -uw -t "$win" @agent_detail_kind \; \
         set-option -uw -t "$win" @agent_detail \; \
         set-option -uw -t "$win" @agent_born \; \
         set-option -uw -t "$win" @agent_ask_from \; \
         set-option -uw -t "$win" @agent_ask_bg \; \
         set-option -uw -t "$win" @agent_prompt_nonce \; \
         set-option -uw -t "$win" @agent_prompt_input_hash \; \
         set-option -uw -t "$win" @agent_prompt_open \; \
         set-option -uw -t "$win" @agent_ask_seen \; \
         set-option -uw -t "$win" @agent_ask_open \; \
         set-option -uw -t "$win" @agent_progress \; \
         set-option -uw -t "$win" @agent_progress_eta \; \
         set-option -uw -t "$win" @agent_progress_seed \; \
         set-option -uw -t "$win" @agent_held_detail 2>/dev/null || true
    # AGENT-ORIGINATED TURNS: the session is gone, and so is every turn,
    # message and flag that belonged to it (one call).
    local -a ocmd=()
    local o
    for o in "${ORIGIN_OPTS[@]}"; do
        ocmd+=(${ocmd[0]+\;} set-option -uw -t "$win" "$o")
    done
    tmux "${ocmd[@]}" 2>/dev/null || true
    if [ -n "$cur" ]; then
        # A discharge too (see seen_op in set_state): @agent_seen_at is the
        # one mark that survives the unsets, and is never unset itself.
        tmux set-option -w -t "$win" @agent_seen_at "$(now_epoch)" 2>/dev/null || true
        tmux refresh-client -S 2>/dev/null || true
        notify_state
    fi
}

clear_pending() {
    # Its gate goes too, unless one stands (needs-input: a subagent's, held).
    tmux set-option -uw -t "$1" @agent_pending \; \
         if-shell -F -t "$1" '#{!=:#{@agent_state},needs-input}' \
             "set-option -uw -t $1 @agent_prompt_nonce ; set-option -uw -t $1 @agent_prompt_input_hash" 2>/dev/null || true
}

# HELD DETAIL (ASKER GATE, see done): a main-agent Stop that a subagent's
# open gate holds keeps the gate's perm/ask detail on screen, and stashes
# the detail it would have written - the reply's first line, or an agent
# turn's notify_user reason - as "<kind>\t<text>" in @agent_held_detail
# (sanitized text never holds a tab). The heartbeat that ends that gate
# (the asker's re-arm, or consuming the seen gate's @agent_pending) takes
# it back into dkind/dtext for its set_state, so the window lands exactly
# where the held Stop would have left it. Unset by the next prompt, Stop,
# failure, SessionStart and clear_state; one show-options, on those two
# rare heartbeat paths only.
held_detail_take() {
    local hd
    hd=$(tmux show-options -wqv -t "$1" @agent_held_detail 2>/dev/null || true)
    [ -n "$hd" ] || return 0
    dkind="${hd%%$'\t'*}"; dtext=""
    case "$hd" in *$'\t'*) dtext="${hd#*$'\t'}" ;; esac
    ss_add set-option -uw -t "$1" @agent_held_detail
}

# ------------------------------------------------- agent-originated turns
#
# AGENT-ORIGINATED TURNS (docs/agent-tab-indicator.md, same heading). When a
# turn was started by another agent (tmux-mcp's message_agent) rather than by
# Mack, its finish is QUIET: the window goes back to exactly the attention
# state it had before that turn (an unseen green stays green, idle stays
# idle), no done tint. Loud instead when the agent flagged Mack
# (@agent_for_user, notify_user), when the turn failed, or when the turn's
# origin is unknown. Options, all window-scope:
#   @agent_inbound      written by tmux-mcp at delivery: "<epoch> <sha1> <from>
#                       <for>" entries joined by "|", newest last. A prompt is
#                       AGENT-VERIFIED iff an entry no older than 180 s has
#                       sha1(trimmed prompt) or the prompt opens with
#                       "[message from @<from>]"; the match is removed. A
#                       channel delivery (<channel source="…inbox">) is
#                       judged by its content (CHAN_JQ).
#                       for=user (a reply to a message Mack's own turn sent)
#                       counts as Mack's.
#   @agent_turn_origin  "<user|agent> <turn_id> <from|->", per turn.
#   @agent_turn_result  "<turn_id> loud" | "<turn_id> quiet <restored_state>"
#                       at Stop (CuaNotch's hook reads it).
#   @agent_prior_state / _since / _detail_kind / _detail   the attention state
#                       saved when an agent turn began; restored on a quiet
#                       finish, by this hook or (bg-held, Esc, codex turn end)
#                       by the watcher. Set only while an agent-origin turn's
#                       finish is pending.
#   @agent_inbound_seen verified messages that arrived MID-turn, same format,
#                       for Claude's split case (an unseen prompt_id at Stop).
#   @agent_for_user     "<epoch> <reason>", set by notify_user /
#                       agent-notify-user.sh; cleared when an agent turn starts.
#   @agent_awaiting     tmux-mcp's own (on a sender's window), unset with the
#                       session.
#   @agent_quiet        "<from|->": one-shot mark set with a quiet restore;
#                       the watcher logs that transition as "↩ replied to
#                       @from" (detail_kind `quiet`) and unsets it.
#   @agent_bg_owner     user | agent: whose turn's background work is still
#                       out. Set by a Stop HELD running for it (loud turn ->
#                       user, quiet -> agent; sticky toward user), unset by
#                       any Stop that is not held and by the watcher's
#                       release when the work drains. A wake-up (the work
#                       reporting back) inherits THIS origin, not whatever
#                       turn ran in between.
#   @agent_kids_hold    "1": this Stop was held for busy DELEGATED CHILDREN
#                       (done); the watcher finishes it `done` when they are.
#                       Unset by any other Stop, a prompt, a non-compact
#                       SessionStart, a failure, clear_state, every watcher
#                       turn end and the GC.
#   @agent_paused       "<epoch>": agent-pause.py's flag (docs/agent-pause.md,
#                       "The paused state"), set before its PAUSE goes out and
#                       unset before the RESUME. While it is set, a turn end
#                       that would write done or idle, or a quiet restore,
#                       writes @agent_state `paused` and @agent_turn_result
#                       "<id> paused". Dropped with the session.
#   @agent_pause_voided "<epoch>": that flag is an orphan. agent-pause.py's
#                       void forgot the saved set without messaging anyone,
#                       so no RESUME will ever clear it; the agent stays
#                       paused until Mack's OWN prompt into it (the `running`
#                       arm's PAUSE VOIDED: the rate limit's l_mack test),
#                       which unsets both in the running write. Wake-ups,
#                       task-notifications and peers leave both: those turns
#                       end `paused`. Cleared with the flag everywhere else
#                       (the pause key's mark_paused, a fresh session, a
#                       limit taking the flag over, the session's end).
#   @agent_turn_start   "<epoch>": when the last REAL prompt (not a harness
#                       wake-up, TURN_JQ's "sys") started a turn. The --since
#                       of ASKS WHILE WORK IS OUT: an agent-needs-you marker
#                       older than it belongs to an earlier turn, and one
#                       written in a woken turn after it still counts.
#   @agent_limit / @agent_limit_lifted   RATE-LIMITED AGENTS (below): dropped
#                       wherever @agent_paused is, plus by a successful Stop.
#   @agent_turn_end     "<epoch> <turn_id|-> <loud|quiet|paused|limited|failed>":
#                       EVERY turn end, written in the same command list as
#                       @agent_turn_result (turn_result_add), plus an
#                       interrupt (loud, or quiet/paused as it restored) and
#                       the watcher's turn ends that no Stop recorded. The
#                       only turn-end signal agent-spawn's `wait` trusts: a
#                       quiet finish restores @agent_since, so the old
#                       since-based wait hung on it (EXTERNAL SUBAGENTS).
#   @agent_turn_next    "<epoch> <turn_id>": that turn end's Stop saw a prompt
#                       still waiting in Claude's queue, so the next turn
#                       starts at once (STOP SETTLE, queue_waiting). Written
#                       beside @agent_turn_end, cleared by every other turn
#                       end; agent-state reads it for STOP_SETTLE s only.
#   @agent_reply_at     "<epoch>" of the last reply.md write (EXTERNAL
#                       SUBAGENTS, child_reply).
#   @agent_spawn_result "ready": a child's turn ended and its parent has not
#                       collected it (agent-spawn result/wait set `read`,
#                       send clears it).
#   @agent_settle       "settle" | "park" | "snooze <epoch>": the agent SAID it
#                       is safe to settle (a bold SAFE TO SETTLE line ENDING
#                       its final reply, ~/.claude/CLAUDE.md) and what it
#                       recommends (THE SETTLE VERDICT, settle_publish). Set
#                       or unset by every Stop, unset at any turn start, with
#                       the session and by stash.sh's park / unpark / wake;
#                       never on a tab child. The sidebar's
#                       inbox shelf lists it (SETTLE) while the status
#                       library's safe_to_close also holds.
#   @agent_self_tab     agent-tab's arm (~/.local/bin): an interrupt drops it,
#                       and so does the end of the session.
ORIGIN_OPTS=(@agent_turn_origin @agent_turn_result @agent_prior_state @agent_prior_since
             @agent_prior_detail_kind @agent_prior_detail @agent_inbound @agent_inbound_seen
             @agent_for_user @agent_awaiting @agent_quiet @agent_bg_owner @agent_paused
             @agent_pause_voided @agent_turn_start @agent_limit @agent_limit_lifted
             @agent_kids_hold @agent_turn_end @agent_turn_next @agent_reply_at @agent_spawn_result
             @agent_settle @agent_self_tab)
PRIOR_OPTS=(@agent_prior_state @agent_prior_since @agent_prior_detail_kind @agent_prior_detail)
INBOUND_TTL=180
# How long after an agent's send_keys a prompt still counts as typed by it.
KEYED_TTL=60
US=$'\x1f'

# gate_drop: which open gates (PROMPT CORE) set_state closes: none until the
# mode is final (set after the harness rewrites of it, below).
gate_drop=""

# ss_add CMD...: one more tmux command for the next set_state's command list.
ss_add() {
    [ "${#ss_extra[@]}" -eq 0 ] || ss_extra+=(\;)
    ss_extra+=("$@")
}
# turn_result_add WIN TID REST [VERDICT]: @agent_turn_result "<TID> <REST>"
# and, in the same command list, @agent_turn_end "<epoch> <TID> <VERDICT>"
# (default: REST's first word - loud, quiet or paused).
turn_result_add() {
    local e v="${4:-${3%% *}}"
    printf -v e '%(%s)T' -1 2>/dev/null || e=$(now_epoch)
    ss_add set-option -w -t "$1" @agent_turn_result "$2 $3"
    ss_add set-option -w -t "$1" @agent_turn_end "$e $2 $v"
    # STOP SETTLE (queue_waiting): this turn end names the next turn as
    # already queued, in the same command list; every other turn end clears
    # a stale one.
    if [ "${s_next:-0}" = 1 ]; then
        ss_add set-option -w -t "$1" @agent_turn_next "$e $2"
    else
        ss_add set-option -uw -t "$1" @agent_turn_next
    fi
}

# STOP SETTLE (2026-12-08; agent-state record.rs STOP_SETTLE). A subagent's
# hand-back or <task-notification>, a peer's message or a prompt Mack typed
# can be waiting in Claude's queue when a turn ends: Claude starts the next
# turn from it at once (0.01-2 s later in 119 of 128 such Stops over 7
# days), but agent-bg-pending (and the lib's notified_ids) already count a
# queued notification as delivered, so this Stop said "nothing out" and the
# tab flashed done / NEEDS YOU until the next turn's UserPromptSubmit landed
# ~0.3 s later - or never, when that prompt's hook ran as Mack queued it
# (window @76, 2026-12-08 09:44:10: idle for a 24 s turn). queue_waiting TP:
# true when the transcript holds a queue-operation enqueue from the last
# QUEUE_FRESH s that nothing has consumed yet. Consumed = a dequeue (pops the
# oldest), a remove, or a user record / queued_command attachment whose text
# contains the item's opening (Claude does not always write the dequeue).
# The 9 of 128 queued Stops with no next turn were all items 59-491 s old
# that nothing ever consumed; the real ones were 0-50 s old (p90 11 s).
# A wrong yes costs a finish up to STOP_SETTLE s; agent-state bounds it.
# Claude only (its transcript); one bounded tail and one jq per Stop.
QUEUE_FRESH=45
QUEUE_JQ='
def ep: try (sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601) catch null;
def key: tostring | sub("^\\s+"; "") | .[0:200];
def txt: if type == "string" then .
         elif type == "array" then [.[] | select(type == "object" and .type == "text") | (.text // "" | tostring)] | join("\n")
         else "" end;
def take($t; $fallback):
  ($t | tostring) as $s
  | (first(range(length) as $i | .[$i].k as $k | select($k != "" and ($s | contains($k))) | $i) // null) as $j
  | if $j != null then del(.[$j]) elif $fallback then .[1:] else . end;
reduce (inputs | fromjson? | objects) as $r ([];
  if $r.type == "queue-operation" then
    if $r.operation == "enqueue" then . + [{t: ($r.timestamp // "" | ep), k: ($r.content // "" | key)}]
    elif $r.operation == "dequeue" then .[1:]
    elif $r.operation == "remove" then take($r.content // ""; true)
    else . end
  elif $r.type == "attachment" then
    (if ($r.attachment | type) == "object" and $r.attachment.type == "queued_command"
     then take($r.attachment.prompt // ""; false) else . end)
  elif $r.type == "user" and ($r.isSidechain | not) then take(($r.message.content // "") | txt; false)
  else . end)
| map(select(.t != null and ($now - .t) < $fresh and ($now - .t) > -60)) | length'
queue_waiting() {
    local tp="$1" now n
    [ -n "$tp" ] && [ -f "$tp" ] && [ -n "$JQ" ] || return 1
    printf -v now '%(%s)T' -1 2>/dev/null || now=$(now_epoch)
    n=$(tail -c 262144 "$tp" 2>/dev/null \
        | LC_ALL=C grep -aE '"type":"(queue-operation|queued_command|user)"' \
        | LC_ALL=C grep -av '^{"type":"api-request' \
        | "$JQ" -Rn --argjson now "$now" --argjson fresh "$QUEUE_FRESH" "$QUEUE_JQ" 2>/dev/null || true)
    case "$n" in ''|0|*[!0-9]*) return 1 ;; esac
    return 0
}
prior_unset() {
    local o
    for o in "${PRIOR_OPTS[@]}"; do ss_add set-option -uw -t "$1" "$o"; done
}

# origin_read WIN: everything the origin logic needs in ONE tmux call. The
# leading "x" is a sentinel: a read that did not come back from a format
# expansion (a failed call) leaves every field empty, which classifies as an
# unknown origin, i.e. LOUD. Free text rides last (details are sanitized to
# one control-free line; the for_user reason, written by tmux-mcp, last of
# all so a stray separator in it can only shorten itself).
origin_read() {
    local out x
    O_ORIGIN=""; O_STATE=""; O_SINCE=""; O_DK=""; O_PSTATE=""; O_PSINCE=""; O_PDK=""
    O_INB=""; O_SEEN=""; O_DT=""; O_PDT=""; O_FORUSER=""; O_RESULT=""; O_BGOWN=""; O_PAUSED=""
    O_OKIND=""; O_OTID=""; O_OFROM=""
    # ASKS WHILE WORK IS OUT's two ride along: @agent_turn_start (digits)
    # with the bare tokens, @agent_ask_seen (a sanitized line) with the
    # details.
    O_TSTART=""; O_ASKSEEN=""
    # RATE-LIMITED AGENTS: @agent_limit ("R T E", bare tokens) and the lifted
    # stamp ride with the other bare fields.
    O_LIMIT=""; O_LIFTED=""
    # PAUSE VOIDED (@agent_pause_voided, an epoch) is one more bare field.
    O_VOIDED=""
    # @agent_turn_end ("<epoch> <id> <verdict>", bare tokens): child_reply's
    # once-per-turn check.
    O_TEND=""
    # @agent_keyed ("<epoch> <from>", bare tokens): tmux-mcp's send_keys.
    O_KEYED=""
    # @agent_sched_next (epoch): when this session's next schedule fires.
    O_SCHED=""
    out=$(tmux display-message -p -t "$1" "x${US}#{@agent_turn_origin}${US}#{@agent_state}${US}#{@agent_since}${US}#{@agent_detail_kind}${US}#{@agent_prior_state}${US}#{@agent_prior_since}${US}#{@agent_prior_detail_kind}${US}#{@agent_turn_result}${US}#{@agent_bg_owner}${US}#{@agent_paused}${US}#{@agent_turn_start}${US}#{@agent_limit}${US}#{@agent_limit_lifted}${US}#{@agent_pause_voided}${US}#{@agent_turn_end}${US}#{@agent_inbound}${US}#{@agent_inbound_seen}${US}#{@agent_detail}${US}#{@agent_prior_detail}${US}#{@agent_ask_seen}${US}#{@agent_keyed}${US}#{@agent_sched_next}${US}#{@agent_for_user}" 2>/dev/null || true)
    case "$out" in "x$US"*) ;; *) return 0 ;; esac
    IFS="$US" read -r x O_ORIGIN O_STATE O_SINCE O_DK O_PSTATE O_PSINCE O_PDK O_RESULT O_BGOWN O_PAUSED O_TSTART O_LIMIT O_LIFTED O_VOIDED O_TEND O_INB O_SEEN O_DT O_PDT O_ASKSEEN O_KEYED O_SCHED O_FORUSER <<<"$out" || true
    case "$O_TSTART" in *[!0-9]*) O_TSTART="" ;; esac
    case "$O_SCHED" in *[!0-9]*) O_SCHED="" ;; esac
    case "$O_BGOWN" in user|agent) ;; *) O_BGOWN="" ;; esac
    O_OKIND=""; O_OTID=""; O_OFROM=""
    read -r O_OKIND O_OTID O_OFROM _ <<<"$O_ORIGIN" || true
    case "$O_OKIND" in user|agent) ;; *) O_OKIND=""; O_OTID=""; O_OFROM="" ;; esac
    O_OFROM="${O_OFROM//[^A-Za-z0-9_.-]/}"
}

# The one jq for a turn event: line 1 the turn id (Claude prompt_id, Codex
# turn_id, Grok promptId - Grok has no snake alias for it - "-" when absent
# or not a plain token), line 2 the sender handle when
# the prompt opens with "[message from @h]" (after leading whitespace), line 3
# "sys" when the prompt is harness-injected - a <task-notification> (a
# background task/agent reporting back; it fires UserPromptSubmit with a new
# prompt_id) or a subagent hand-back - which neither starts a turn of its own
# origin nor upgrades one: it inherits. Bounded slice before the regex.
# Line 2 reads a channel-wrapped prompt's content (CHAN_JQ's unchan, below:
# run as "$TRIM_JQ$CHAN_JQ$TURN_JQ"); line 3 the prompt as it came.
# Line 4: the payload's `source` (Claude 2.1.311: user | sdk | system |
# loop_wakeup | schedule_wakeup | poll_event; absent on older CLIs), held to
# [a-z_]. Read ONLY by RATE-LIMITED AGENTS' hold (a loop/schedule wake-up or
# a poll event is not Mack); the origin rules above still classify by the
# prompt alone, exactly as before. `system` is never a wake-up by itself:
# native auto-continuation arrives as `system`. Line 5: transcript_path.
TURN_JQ='
(.prompt_id // .turn_id // .promptId // "" | tostring | .[0:128]
 | if test("^[A-Za-z0-9_.:-]+$") then . else "-" end),
(.prompt // "" | tostring | .[0:600]
 | (((unchan | capture("^[ \\t\\r\\n]*\\[message from @(?<h>[^\\]\\s|]{1,64})\\]")) // {h: ""}).h),
   (if test("^[ \\t\\r\\n]*(<task-notification>|(Another Claude session sent a message:\\s*)?<agent-message )")
    then "sys" else "" end)),
(.source // "" | tostring | .[0:32] | gsub("[^a-z_]"; "")),
(.transcript_path // "" | tostring | gsub("[\\r\\n]"; " "))'

# Trim leading/trailing space, tab, CR, LF (the set tmux-mcp trims before it
# hashes) in LINEAR time: explode + two early-exit scans. A regex rtrim is
# quadratic on long whitespace runs (see DETAIL_JQ's note on bounding).
TRIM_JQ='
def ws: . == 32 or . == 9 or . == 13 or . == 10;
def trimws: tostring | explode as $c | ($c | length) as $n
  | (first(range(0; $n) | select($c[.] | ws | not)) // $n) as $a
  | (first(range($n - 1; $a - 1; -1) | select($c[.] | ws | not)) // ($a - 1)) as $b
  | $c[$a:$b + 1] | implode;
'

# CHANNEL DELIVERY. tmux-mcp can deliver a message as a Claude Code channel
# event (sessions launched with claude-channels.sh's --channels flag) instead
# of pasting it: the prompt the hooks see is then the content wrapped as
#   <channel source="inbox" from="spike" pane="%12">
#   [message from @handle] the text
#   </channel>
# (source may be "plugin:tmux-channel:inbox"; attribute order and extras
# vary). unchan turns such a prompt into its inner content, trimmed, so the
# prefix match (TURN_JQ), the hash (prompt_sha1) and the split case read a
# channel delivery exactly like a pasted one. Only a prompt that OPENS with a
# <channel> tag whose source is exactly "inbox" or "plugin:tmux-channel:inbox"
# is touched (\A, not ^: jq's ^ also matches after any newline); every other
# prompt, another plugin's channel included, passes unchanged. Without the
# closing tag (TURN_JQ's 600-char slice of a long one) only the opening tag
# goes. Needs TRIM_JQ's trimws.
CHAN_JQ='
def chanwrapped: test("\\A[ \\t\\r\\n]*<channel(\\s[^>]*)?\\ssource=\"(plugin:tmux-channel:)?inbox\"[^>]*>");
def unchan:
  if chanwrapped
  then sub("\\A[ \\t\\r\\n]*<channel[^>]*>"; "") | trimws
       | if endswith("</channel>") then .[0:-10] | trimws else . end
  else . end;
'

# sha1 hex of stdin, or nothing. openssl is a C binary (~5 ms); shasum is
# perl (~40 ms), the fallback.
sha1_stdin() {
    local out
    if command -v openssl >/dev/null 2>&1; then
        out=$(openssl dgst -sha1 -r 2>/dev/null) || out=""
    else
        out=$(shasum -a 1 2>/dev/null) || out=""
    fi
    out="${out%% *}"
    [[ $out =~ ^[0-9a-f]{40}$ ]] && printf '%s' "$out"
    return 0
}

# prompt_sha1 raw|lf: sha1 of the payload's FULL prompt, trimmed (tmux-mcp
# hashes the full trimmed UTF-8 body it delivered). jq -j writes the exact
# trimmed string, no newline added, straight into the hash: no $(...) ever
# holds the text, so nothing is stripped. `lf` first turns CRLF and CR into
# LF (split/join: linear, unlike gsub). Only computed when a fresh inbound
# entry exists, so an ordinary prompt never pays for it. A channel delivery
# hashes its content, unwrapped (CHAN_JQ): what tmux-mcp hashed.
prompt_sha1() {
    local s f='.prompt // "" | tostring'
    [ "$1" = lf ] && f="$f"' | split("\r\n") | join("\n") | split("\r") | join("\n")'
    s=$("$JQ" -j "$TRIM_JQ$CHAN_JQ$f"' | unchan | trimws' <<<"$payload" 2>/dev/null | sha1_stdin) || s=""
    printf '%s' "$s"
}

# seen_for SHA: the <for> of an @agent_inbound_seen entry with that hash.
seen_for() {
    local e ep sh fr fo
    local -a ents=()
    IFS='|' read -ra ents <<<"$O_SEEN" || true
    for e in ${ents[@]+"${ents[@]}"}; do
        read -r ep sh fr fo _ <<<"$e" || true
        [ "$sh" = "$1" ] && { printf '%s' "${fo:-agent}"; return 0; }
    done
    return 0
}

# split_classify ID TRANSCRIPT: the origin of a Claude turn whose Stop carries
# a prompt_id no UserPromptSubmit announced. Two ways that happens:
#   * the SPLIT case: a prompt queued while the model wrote its final text
#     runs as its own turn with a new id and no UserPromptSubmit;
#   * a harness wake-up (a background task reporting back) that skipped the
#     hook.
# The transcript's `user` row carrying that promptId says which: Claude
# records origin.kind ("human" for typed/queued prompts, "task-notification"
# for injected ones; promptSource typed|queued|system, isMeta). A human row is
# classified by @agent_inbound_seen's hash (its <for>) or the
# "[message from @" opener; anything else INHERITS the current origin. A
# channel delivery's row (CHAN_JQ: whatever origin Claude records for it) is
# classified the same way, by its unwrapped content. Only
# the last 1 MB is read (a grep for the id first, so jq sees only that turn's
# rows). Prints agent | user | mack | inherit; nothing found prints user
# (LOUD). `mack` is a human row that is neither a verified message nor a
# "[message from @" one: MACK's own typed/queued prompt (callers that only
# want loud/quiet read it as user; done also ends a raised ask on it),
# followed by the epoch its row says he sent it at, when it says one. It is
# printed, not set as a global: callers run this in $(...).
split_classify() {
    local id="$1" tp="$2" out kind pre txt h fo
    out=$(tail -c 1048576 "$tp" 2>/dev/null | grep -F "\"promptId\":\"$id\"" \
        | "$JQ" -Rrn --arg id "$id" "$TRIM_JQ$CHAN_JQ"'
            first(inputs | fromjson? | objects
              | select(.type == "user" and .promptId == $id)
              | . as $r | ($r.message.content) as $c
              | (if ($c | type) == "string" then $c
                 elif ($c | type) == "array" then
                   ([$c[] | select(type == "object" and .type == "text") | .text] | if length > 0 then join("\n") else empty end)
                 else empty end) as $raw
              | ($raw | unchan) as $t
              | (if ($r.origin.kind // "") == "human" or ($r.promptSource // "") == "typed"
                    or ($r.promptSource // "") == "queued" or ($raw | chanwrapped) then "human" else "sys" end)
                + "\t" + ($t | trimws | if startswith("[message from @") then "P" else "-" end)
                + (($r.timestamp // "") | tostring | sub("\\.[0-9]+"; "") | try (fromdateiso8601 | tostring) catch "")
                + "\t" + ($t | trimws))' 2>/dev/null || true)
    if [ -z "$out" ]; then printf user; return 0; fi
    kind="${out%%$'\t'*}"; out="${out#*$'\t'}"
    pre="${out%%$'\t'*}"; txt="${out#*$'\t'}"
    if [ "$kind" != human ]; then printf inherit; return 0; fi
    if [ -n "$O_SEEN" ]; then
        # As typed, then with CR/CRLF line ends as LF (see prompt_sha1).
        local t2="${txt//$'\r\n'/$'\n'}"
        t2="${t2//$'\r'/$'\n'}"
        for t2 in "$txt" "$t2"; do
            h=$(printf '%s' "$t2" | sha1_stdin)
            [ -n "$h" ] || continue
            fo=$(seen_for "$h")
            case "$fo" in user) printf user; return 0 ;; agent) printf agent; return 0 ;; esac
        done
    fi
    case "$pre" in P*) printf agent ;; *) printf 'mack %s' "${pre#-}" ;; esac
}

# prior_save WIN: queue (ss_add) the save of WIN's current attention state as
# the prior an agent-originated turn's quiet finish restores. A window still
# `running` (a Stop held by background work) is not a state to come back to:
#   - a prior an earlier agent turn saved (and maybe Mack has since seen and
#     clear-current downgraded) stays as it is;
#   - else Mack's own turn that already ENDED loud and is only held for its
#     background work: a green he has not seen yet, so the prior is `done`
#     (that turn's done detail if the window still shows it);
#   - else idle.
prior_save() {
    local win="$1"
    # ACROSS A PAUSE. A paused Stop keeps the prior an agent turn saved (an
    # unseen green from before the pause), and agent-pause.py turns `paused`
    # back to idle at the resume. So the turn after it - the RESUME, or any
    # ping while still paused - must not save `paused` or that idle over it:
    # keep the existing prior, so the RESUME's quiet finish brings the green
    # back. `paused` itself is never a state to come back to (it would outlive
    # the resume).
    if [ "$O_STATE" = paused ] || { [ "$O_STATE" = idle ] && [[ $O_RESULT == *" paused" ]]; }; then
        if [ -z "$O_PSTATE" ]; then
            ss_add set-option -w -t "$win" @agent_prior_state idle
            ss_add set-option -uw -t "$win" @agent_prior_since
            ss_add set-option -uw -t "$win" @agent_prior_detail_kind
            ss_add set-option -uw -t "$win" @agent_prior_detail
        fi
        return 0
    fi
    case "$O_STATE" in
        running|"")
            # Held for Mack's background work: @agent_bg_owner says so. The
            # verdict test is the fallback for a window marked before that
            # option existed; it matches any `loud` (a Claude split turn's
            # loud Stop carries a newer id than the origin's), which is safe
            # because a new agent turn cannot start while a USER turn is
            # still in flight - a ping then joins that turn instead.
            if [ -n "$O_PSTATE" ]; then
                :
            elif [ "$O_STATE" = running ] && { [ "$O_BGOWN" = user ] || \
               { [ -z "$O_BGOWN" ] && [ "$O_OKIND" = user ] && [[ $O_RESULT == *" loud" ]]; }; }; then
                local now
                printf -v now '%(%s)T' -1 2>/dev/null || now=$(now_epoch)
                ss_add set-option -w -t "$win" @agent_prior_state done
                ss_add set-option -w -t "$win" @agent_prior_since "$now done"
                if [ "$O_DK" = done ]; then
                    ss_add set-option -w -t "$win" @agent_prior_detail_kind done
                    ss_add set-option -w -t "$win" @agent_prior_detail "$O_DT"
                else
                    ss_add set-option -uw -t "$win" @agent_prior_detail_kind
                    ss_add set-option -uw -t "$win" @agent_prior_detail
                fi
            else
                ss_add set-option -w -t "$win" @agent_prior_state idle
            fi ;;
        *)
            ss_add set-option -w -t "$win" @agent_prior_state "$O_STATE"
            if [ -n "$O_SINCE" ]; then ss_add set-option -w -t "$win" @agent_prior_since "$O_SINCE"
            else ss_add set-option -uw -t "$win" @agent_prior_since; fi
            if [ -n "$O_DK" ]; then
                ss_add set-option -w -t "$win" @agent_prior_detail_kind "$O_DK"
                ss_add set-option -w -t "$win" @agent_prior_detail "$O_DT"
            else
                ss_add set-option -uw -t "$win" @agent_prior_detail_kind
                ss_add set-option -uw -t "$win" @agent_prior_detail
            fi ;;
    esac
}

# prior_restore WIN: set up the next set_state to put WIN back to the saved
# prior attention state (quiet finish). Seen-it rules apply to what comes
# back: a done or needs-input restored while Mack is looking (viewing_now)
# lands as idle, stamped seen, exactly as a watched Stop would; red is never
# discharged by being watched. The stamp the window had comes back with it
# when it still describes that state. Sets R_STATE.
prior_restore() {
    local win="$1" ps="${O_PSTATE:-idle}"
    case "$ps" in idle|done|needs-input|failed) ;; *) ps=idle ;; esac
    case "$ps" in
        done|needs-input) if viewing_now; then ps=idle; seen_op=1; fi ;;
    esac
    ss_since=""
    if [[ $O_PSINCE =~ ^[0-9]{1,18}\ (.+)$ ]] && [ "${BASH_REMATCH[1]}" = "$ps" ]; then
        ss_since="$O_PSINCE"
    fi
    if [ -n "$O_PDK" ]; then dkind="$O_PDK"; dtext="$O_PDT"; else dkind=-; dtext=""; fi
    pend_op=unset
    prior_unset "$win"
    R_STATE="$ps"
}

# stop_fields: S_ID (the turn id, as TURN_JQ's line 1) and S_TP (Claude's
# transcript_path) from the payload, one jq. Grok's transcript_path is its
# own updates.jsonl, not a Claude transcript: S_TP stays empty for grok, so
# no Claude transcript reader (the rate-limit tail, split_classify) gets it.
stop_fields() {
    local out=""
    s_id=-; s_tp=""
    if [ -n "$JQ" ] && [ -n "$payload" ]; then
        out=$("$JQ" -r '(.prompt_id // .turn_id // .promptId // "" | tostring | .[0:128]
                         | if test("^[A-Za-z0-9_.:-]+$") then . else "-" end),
                        (.transcript_path // "" | tostring | gsub("[\\r\\n]"; " "))' \
              <<<"$payload" 2>/dev/null || true)
    fi
    { IFS= read -r s_id; IFS= read -r s_tp; } <<<"$out" || true
    [ -n "$s_id" ] || s_id=-
    case "$agent" in grok|copilot|agy) s_tp="" ;; esac
}

# THE SETTLE VERDICT (@agent_settle, see ORIGIN_OPTS): this Stop's final
# reply (the payload's last_assistant_message: Claude from 2.1.294, codex,
# and copilot / agy as their Stops normalize it) read by snooze-recommend.py
# `settle` (its parser, the snooze menu's own; one python run, and only when
# the payload holds the words at all). Its answer set, or the option unset,
# in this Stop's command list. A TAB CHILD (@agent_parent, @agent_child,
# agent-spawn's id) reports to its parent, never to Mack: always unset.
SETTLE_PY="${AGENT_SETTLE_PY:-$HOME/.config/tmux/scripts/snooze-recommend.py}"
settle_publish() {
    local v="" msg
    if [ -z "$KIDS_PARENT$KIDS_CHILD$KIDS_SPAWN" ] && [ -n "$JQ" ] && [ -f "$SETTLE_PY" ] \
       && [[ $payload == *[Ss][Aa][Ff][Ee]" "[Tt][Oo]" "[Ss][Ee][Tt][Tt][Ll][Ee]* ]]; then
        msg=$("$JQ" -r '.last_assistant_message // empty | tostring' <<<"$payload" 2>/dev/null || true)
        if [ -n "$msg" ]; then
            v=$(python3 "$SETTLE_PY" settle --at "$(now_epoch)" <<<"$msg" 2>/dev/null | head -n 1 || true)
        fi
    fi
    case "$v" in
        settle|park|"snooze "[0-9]*) ss_add set-option -w -t "$win" @agent_settle "$v" ;;
        *) ss_add set-option -uw -t "$win" @agent_settle ;;
    esac
}

# A for_user reason as a sidebar detail: DETAIL_JQ's own sanitizer.
reason_detail() {
    local r="$1"
    case "$r" in [0-9]*" "*) r="${r#* }" ;; esac
    printf '%s' "$r" | "$JQ" -Rr "$DETAIL_JQ"'clean' 2>/dev/null | head -n 1 || true
}

# ------------------------------------------------- asks while work is out
#
# ASKS WHILE WORK IS OUT (2026-10-22; docs/agent-tab-indicator.md, same
# heading). A Stop with background work still out stays `running` (see done),
# so a turn that ended ASKING Mack something hid behind the spinner. At such
# a Stop the one decider both surfaces share, agent-turn-asks, is asked
# synchronously, `--marker-only --since @agent_turn_start`, SIGTERMed at
# ASK_SYNC_BUDGET (300 ms): the agent's own `agent-needs-you` marker, which
# it must write right before ending its turn.
#   EXPLICIT ONLY (2026-10-26, Mack's call): that marker is the ONLY way in.
# The detached full run (agent-turn-asks' copilot MODEL BACKSTOP, guessing
# from the last message) is gone: it raised needs-input far too often. No
# marker = the Stop stays `running`, nothing ask-related written.
# A yes RAISES: needs-input, @agent_detail_kind ask, @agent_detail the line,
# @agent_ask_from main, @agent_ask_bg 1. Unless Mack is
# looking (the Stop stays running, stamped seen) or the line is the one he
# already saw (@agent_ask_seen, below): then nothing ask-related is written.
#   IT STANDS UNTIL MACK SEES IT: a turn he did not type (running arm), any
# tool call (heartbeat) and that turn's Stop (done's ask_open) all leave it
# standing; his look, his typed prompt or a newer ask ends it.
#   A LOOK (clear-current, the watcher's viewed-discharge) ENDS IT, like any
# other attention state (Mack, 2026-12-22: "me going to it doesn't clear the
# needs you"; from 2026-12-05 to then a look only marked it seen). In one
# command list: the shown line into @agent_ask_seen (while its kind is still
# `ask`), so a later Stop with the same marker does not raise it again,
# @agent_seen_at, and the state the window is really in: `running` while its
# work is out or a turn runs over the ask, else idle.
#   SEEN IS NOT ANSWERED: that look also sets @agent_ask_open 1 (kind `ask`),
# until his own prompt (a queued one too), a newer raised ask or the session's
# end. It leaves NEEDS YOU but keeps the ask's yellow in the sidebar and the
# tab bar (Mack, 2026-12-22: "it doesn't need to yell at me but it should stay
# colored until i've answered it"). Colour only: no verdict reads it.
#   EXCEPT agent-ask's (@agent_ask_id): that command is blocked until he
# answers on the phone, and reads a state that moved as the ask withdrawn. A
# look only marks it seen, once. @agent_ask_seen is unset by a real prompt (Mack
# replied), a SessionStart, clear_state and the GC.

# ask_detail LINE: the decider's line as a sidebar detail (DETAIL_JQ clean).
ask_detail() {
    local d=""
    [ -z "$1" ] || d=$(printf '%s' "$1" | "$JQ" -Rr "$DETAIL_JQ"'clean' 2>/dev/null | head -n 1 || true)
    printf '%s' "${d:-needs your input}"
}

# ccpage_note: on Mack's own prompt to a Claude tab that has shown a ccpage
# page (the pane option @ccpage_session, set by ccpage's first show), tell
# the model whether that PDF pane is up beside it right now, as one line of
# prompt context on fd 3 (`ccpage status --hook`: open / hidden / closed, and
# where replies belong in each case). Mack, 2026-12-09: "I need agents to
# know if ccpage is currently open or not" (a study tab answered a plan in
# the terminal with its pane open beside it; he had to say "render it").
# Nothing for a tab that never used ccpage (one tmux read, no python).
# SIGTERMed after 2 s; any failure prints nothing.
ccpage_note() {
    local cc="${CCPAGE_BIN:-$HOME/.local/bin/ccpage}" out pid wd line="" sid
    [ -n "$pane" ] && [ -x "$cc" ] || return 0
    # The session by name: from a hook ccpage can't resolve it (its own way
    # is the pty window's @pty_claude_sid; here it fell back to "pane-N",
    # a doc that doesn't exist, and said nothing: 2026-12-09).
    sid=$(tmux show-options -pqv -t "$pane" @ccpage_session 2>/dev/null || true)
    case "$sid" in ''|*[!A-Za-z0-9._-]*) return 0 ;; esac
    out=$(mktemp "${TMPDIR:-/tmp}/agent-tab-ccpage.XXXXXX" 2>/dev/null) || return 0
    "$cc" --session "$sid" status --hook --pane "$pane" </dev/null >"$out" 2>/dev/null &
    pid=$!
    ( sleep 3; kill -TERM "$pid" ) </dev/null >/dev/null 2>&1 &
    wd=$!
    local rc=0
    wait "$pid" 2>/dev/null || rc=$?
    kill "$wd" 2>/dev/null || true
    IFS= read -r line < "$out" 2>/dev/null || true
    rm -f "$out" 2>/dev/null || true
    # The breadcrumb (pane option @ccpage_note = "<epoch> <exit> <state>"):
    # what the last prompt was told, for "did the agent know?" afterwards.
    local word="${line#ccpage pane: }"
    tmux set-option -p -t "$pane" @ccpage_note "$(now_epoch) $rc ${word%%[ .]*}" 2>/dev/null || true
    # JSON, as the origin context and the other hooks print it (plain text
    # from this hook never reached the model: 2026-12-09, two prompts).
    case "$line" in
        'ccpage pane: '*)
            [ -n "$JQ" ] || return 0
            "$JQ" -cn --arg c "$line" \
                '{hookSpecificOutput:{hookEventName:"UserPromptSubmit",additionalContext:$c}}' >&3 2>/dev/null || true ;;
    esac
}

# ask_run BUDGET ARGS... < STDIN: agent-turn-asks ARGS with this stdin,
# SIGTERMed after BUDGET seconds (never KILL). Sets ask_rc (its exit status,
# 2 when it is missing, 143 when stopped) and ask_line (its first line).
# The watchdog writes nowhere a hook's reader waits on, and its orphaned
# sleep (when the decider ends first) holds no pipe.
ask_run() {
    local budget="$1" out pid wd
    shift
    ask_rc=2; ask_line=""
    [ -x "$TURN_ASKS" ] || return 0
    out=$(mktemp "${TMPDIR:-/tmp}/agent-tab-ask.XXXXXX" 2>/dev/null) || return 0
    # `<&0`: an async command's stdin is /dev/null unless it names one.
    "$TURN_ASKS" "$@" <&0 >"$out" 2>/dev/null &
    pid=$!
    ( sleep "$budget"; kill -TERM "$pid" ) </dev/null >/dev/null 2>&1 &
    wd=$!
    ask_rc=0
    wait "$pid" 2>/dev/null || ask_rc=$?
    kill "$wd" 2>/dev/null || true
    IFS= read -r ask_line < "$out" 2>/dev/null || true
    rm -f "$out" 2>/dev/null || true
}

# ask_seen_same CLEAN: CLEAN (an ask_detail line) is the ask Mack already
# saw on the window: origin_read's @agent_ask_seen (written only as a cleaned
# line, so no second sanitizer fork).
ask_seen_same() {
    [ -n "$O_ASKSEEN" ] && [ "$O_ASKSEEN" = "$1" ]
}

# ask_raise WIN CLEAN: queue the raise for set_state (the caller writes
# needs-input next). Not a gate: nothing answers it by key, so a gate's
# nonce it stands in for goes.
ask_raise() {
    dkind=ask; dtext="$2"
    ss_add set-option -uw -t "$1" @agent_prompt_nonce
    ss_add set-option -uw -t "$1" @agent_prompt_input_hash
    ss_add set-option -w -t "$1" @agent_ask_from main
    ss_add set-option -w -t "$1" @agent_ask_bg 1
    ss_add set-option -uw -t "$1" @agent_ask_open
}

# ------------------------------------------------------ rate-limited agents
#
# RATE-LIMITED AGENTS (2026-10-26; docs/agent-tab-indicator.md, same heading).
# A usage limit ends a Claude turn with StopFailure error == "rate_limit", not
# with Stop. That used to land as `failed` (red, top of NEEDS YOU) although
# nothing broke: the agent only has to wait. Now it is a PAUSED agent with a
# reason, not a second state machine:
#   @agent_paused E, @agent_limit "R T E", @agent_detail_kind limit,
#   @agent_detail "<text>", @agent_turn_result "<id> limited R",
#   @agent_since "E paused", @agent_state paused (last)
# in ONE tmux command list, in that order (CuaNotch reads @agent_limit and the
# state in one format), then the STATE NOTICE, then agent-pause.py limit-add W
# in the background (its limited.json resume engine; fire-and-forget, a
# missing or failing script costs nothing here). R = resets_at (epoch s, 0 =
# unknown: a model limit, never auto-resumed), T = five_hour | seven_day |
# seven_day_opus | seven_day_sonnet | overage | model | codex | grok, E = when
# it was marked. Idempotent: queued task-notifications each hit the limit
# again and re-mark, which only refreshes E.
#   GROK sends StopFailure error rate_limit for a usage limit (429) AND for a
# capacity error (503/529), and neither carries a reset time: its
# error_details tell them apart (see failed). A 429 marks type `grok`, R 0
# (the free tier resets over a rolling 24 h, never auto-resumed); capacity is
# an ordinary red failure.
#   A prompt while @agent_limit is set (running): a wake-up, task-notification
# or peer message while @agent_paused is still set and now < R is HELD - the
# hook writes nothing, so the tab stays paused without a running flicker.
# Anything else runs, LOUD (the resumed work is Mack's own, even when our
# RESUME comes through tmux-mcp), with the ordinary `run` detail, and unsets
# @agent_paused in the same command list (Mack's prompt, a native
# auto-continuation after R that limit-tick never beat, our RESUME) - except
# a pause-key stamp set on the window while it was working. @agent_limit stays
# until the turn's outcome: ANY outcome but a rate limit drops it (limit_end:
# a Stop, another failure, an interrupt; the watcher's turn ends likewise),
# a rate_limit StopFailure re-marks. A held prompt is one the harness sent
# (task-notification, peer, or a `source` of loop_wakeup / schedule_wakeup /
# poll_event). Codex has no failure hook: its Stop reads the rollout here,
# and the watcher is the backstop (agent-tab-watcher.sh, same heading).
# AGENT_LIMIT_PAUSE_PY overrides agent-pause.py's path (tests).
LIMIT_PY="${AGENT_LIMIT_PAUSE_PY:-$HOME/.config/tmux/scripts/agent-pause.py}"

# limit_type RAW R E: into LIM_TY the @agent_limit type for a transcript's
# rateLimitType. seven_day_overage_included (and any other seven_day_*) is
# weekly; an unknown one is guessed from how far out the reset is: a session
# (five_hour) limit only when the reset is under 5 h away AND the account
# still has a session window - the global @codex_session_limit is not "0"
# (unset = unknown: assume it has one). A weekly-only account (five_hour
# null) near its weekly reset is a weekly limit, never a "session limit".
# One show-options, on this rare path only.
limit_type() {
    case "$1" in
        five_hour|seven_day|seven_day_opus|seven_day_sonnet|overage|model|codex|grok) LIM_TY="$1" ;;
        seven_day_*) LIM_TY=seven_day ;;
        *) LIM_TY=seven_day
           if [ $(($2 - $3)) -lt 18000 ] && \
              [ "$(tmux show-options -gqv @codex_session_limit 2>/dev/null || true)" != 0 ]; then
               LIM_TY=five_hour
           fi ;;
    esac
}

# limit_add WIN: agent-pause.py limit-add WIN, owned by the tmux server (a
# hook's process group may be reaped once it returns, as spawn_condense notes).
limit_add() {
    local launch
    [ -x "$LIMIT_PY" ] || return 0
    printf -v launch '%q ' env "HOME=$HOME" "PATH=$PATH" "TMPDIR=${TMPDIR:-/tmp}" \
        "$LIMIT_PY" limit-add "$1"
    launch+=' >/dev/null 2>&1'
    tmux run-shell -b "$launch" >/dev/null 2>&1 || true
}

# limit_mark WIN R TYPE TEXT TURN_ID: the marking (see the section header).
# The marking list is one tmux call, preceded in that same call by the
# housekeeping any turn end does: a stale @agent_pending, a held Stop's stash,
# a quiet-restore mark and a lifted stamp go, as does the prior an agent
# turn saved (the turn after a limit is Mack's own, so nothing is restored),
# and the asker of a needs-input this leaves. So does a void's orphan mark
# (@agent_pause_voided): the flag is the limit's now, and resumes with it.
limit_mark() {
    local win="$1" r="$2" ty="$3" txt="$4" tid="$5" e cur o
    local -a cmd=()
    owns_window "$win" || return 0
    printf -v e '%(%s)T' -1 2>/dev/null || e=$(now_epoch)
    cur=$(window_state "$win")
    for o in @agent_pending @agent_held_detail @agent_quiet @agent_limit_lifted @agent_pause_voided \
             @agent_prompt_nonce @agent_prompt_input_hash @agent_prompt_open "${PRIOR_OPTS[@]}"; do
        cmd+=(${cmd[0]+\;} set-option -uw -t "$win" "$o")
    done
    [ "$cur" != needs-input ] || cmd+=(\; set-option -uw -t "$win" @agent_ask_from \;
                                       set-option -uw -t "$win" @agent_ask_bg)
    kind_add "$win"
    cmd+=(\; set-option -w -t "$win" @agent_paused "$e"
          \; set-option -w -t "$win" @agent_limit "$r $ty $e"
          \; set-option -w -t "$win" @agent_detail_kind limit
          \; set-option -w -t "$win" @agent_detail "$txt"
          \; set-option -w -t "$win" @agent_turn_result "$tid limited $r"
          \; set-option -w -t "$win" @agent_turn_end "$e $tid limited"
          \; set-option -w -t "$win" @agent_since "$e paused"
          \; set-option -w -t "$win" @agent_state paused)
    tmux "${cmd[@]}" 2>/dev/null || true
    [ "$cur" = paused ] || tmux refresh-client -S 2>/dev/null || true
    notify_state
    limit_add "$win"
}

# limit_end WIN LIMIT LIFTED PAUSED: ANY turn outcome but a rate limit ends
# the limit (a Stop, a failure, an interrupt; the watcher's un-stick too).
# Queues (ss_add, the outcome's own command list) the unset of @agent_limit
# and @agent_limit_lifted when either is set, and of @agent_paused while it
# still holds the limit's own E (a pause-key stamp is left for the pause
# key). LIM_UNPAUSED=1 when it dropped @agent_paused (and with it any
# @agent_pause_voided), so the caller treats the window as not paused.
limit_end() {
    local win="$1" lim="$2" lifted="$3" paused="$4" r="" t="" e=""
    LIM_UNPAUSED=0
    [ -n "$lim$lifted" ] || return 0
    ss_add set-option -uw -t "$win" @agent_limit
    ss_add set-option -uw -t "$win" @agent_limit_lifted
    read -r r t e _ <<<"$lim" || true
    if [ -n "$paused" ] && [ -n "$e" ] && [ "$paused" = "$e" ]; then
        ss_add set-option -uw -t "$win" @agent_paused
        ss_add set-option -uw -t "$win" @agent_pause_voided
        LIM_UNPAUSED=1
    fi
    return 0
}

# kind_limit KIND TEXT NOW: is this copilot / agy turn failure a USAGE LIMIT
# (RATE-LIMITED AGENTS)? 0 = yes, with KL_R (resets_at, 0 = unknown) and
# KL_TXT (the sidebar line); 1 = an ordinary failure. Builtins only. The
# words are the CLIs' own:
#   COPILOT (1.0.108 runtime strings; the 402 one seen 81 times in
#   ~/.copilot/session-state): "You have exceeded your monthly quota" (402,
#   errorType quota, errorCode quota_exceeded), "You've reached your weekly
#   rate limit.", "You've hit your session rate limit.", "You've hit the rate
#   limit for this model.", "You've hit your rate limit.", "You've run out of
#   your included AI credits for the month.", "You've reached your additional
#   usage limit for your plan.", "You've reached the spending limit for this
#   session.", "You've used all your Copilot Free chat requests for the
#   month."; a reset as "(current limit resets in ~N <unit>)" when it says.
#   AGY (Google's API through agy, seen in a transcript ERROR_MESSAGE): "API
#   error (attempt 1): RESOURCE_EXHAUSTED (code 429): You have exhausted your
#   capacity on this model. Resets in 0s." - the reset a Go duration. A 503 /
#   UNAVAILABLE / overloaded model is a failure, never a limit.
# A STATED reset under KL_SOON s ("Resets in 0s": the quota is already back,
# the turn died on a momentary 429) is NOT a limit: a paused tab with
# nothing to wait for would never resume on its own, so it is the plain red
# failure Mack retries. No reset stated at all is a limit with resets_at 0.
KL_SOON=60
kind_limit() {
    local k="$1" t="${2,,}" now="$3" lab="" secs=0 n u stated=0
    local re_w='resets? in ~?([0-9]+) ?(seconds?|secs?|minutes?|mins?|hours?|hrs?|days?)([^a-z]|$)'
    local re_g='resets? in ~?(([0-9]+)h)?(([0-9]+)m)?(([0-9]+)(\.[0-9]+)?s)?'
    KL_R=0; KL_TXT=""
    if [ "$k" = copilot ]; then
        case "$t" in
            *"weekly rate limit"*|*weekly_rate_limited*) lab="Copilot weekly limit" ;;
            *"session rate limit"*|*session_quota_exceeded*|*"spending limit for this session"*)
                lab="Copilot session limit" ;;
            *"rate limit for this model"*|*model_rate_limited*) lab="Copilot model limit · /model to switch" ;;
            *"monthly quota"*|*quota_exceeded*|*"included ai credits"*|*"free chat requests"*)
                lab="Copilot monthly quota" ;;
            *"additional usage limit"*|*"spending limit"*|*"ai credits"*) lab="Copilot credit limit" ;;
            *"hit your rate limit"*|*rate_limited*|*"rate limit"*|*"usage limit"*|*quota*) lab="Copilot limit" ;;
        esac
    else
        case "$t" in
            *unavailable*|*overload*|*"code 503"*|*"code 529"*) ;;
            *resource_exhausted*|*"code 429"*|*"exhausted your"*|*quota*|*"rate limit"*|*rate_limit*|*"usage limit"*)
                lab="agy limit"
                case "$t" in *"on this model"*) lab="agy model limit" ;; esac ;;
        esac
    fi
    [ -n "$lab" ] || return 1
    if [[ $t =~ $re_w ]]; then
        stated=1
        n=$((10#${BASH_REMATCH[1]})); u="${BASH_REMATCH[2]}"
        case "$u" in s*) secs=$n ;; m*) secs=$((n * 60)) ;; h*) secs=$((n * 3600)) ;; d*) secs=$((n * 86400)) ;; esac
    elif [[ $t =~ $re_g ]]; then
        [ -z "${BASH_REMATCH[1]}${BASH_REMATCH[3]}${BASH_REMATCH[5]}" ] || stated=1
        secs=$(( 10#${BASH_REMATCH[2]:-0} * 3600 + 10#${BASH_REMATCH[4]:-0} * 60 + 10#${BASH_REMATCH[6]:-0} ))
        [ -z "${BASH_REMATCH[7]}" ] || secs=$((secs + 1))   # a fraction rounds up
    fi
    [ "$stated" = 0 ] || [ "$secs" -ge "$KL_SOON" ] || return 1
    if [ "$secs" -gt 0 ] && [[ $now =~ ^[0-9]{1,12}$ ]]; then
        KL_R=$((now + secs))
        limit_text "$KL_R" "$k" "$now"
        KL_TXT="$lab${LIM_TXT#usage limit}"
    else
        KL_TXT="$lab"
    fi
    return 0
}

# LIMIT_JQ: the last main-thread rate_limit record of a transcript tail
# (lines already narrowed by grep): resetsAt (0 = none), rateLimitType,
# apiError, and its text, sanitized (DETAIL_JQ's clean). One line each.
LIMIT_JQ='
  [inputs | fromjson? | objects
   | select((.isSidechain // false) != true and .isApiErrorMessage == true and .error == "rate_limit")]
  | (last // {}) as $r
  | ($r.quotaLimits.resetsAt // $r.apiErrorParams.rate_limit_info.resetsAt // 0
     | if type == "number" then floor elif type == "string" then (tonumber? // 0) else 0 end),
    ($r.quotaLimits.rateLimitType // $r.apiErrorParams.rate_limit_info.rateLimitType // ""
     | tostring | gsub("[^a-z_]"; "") | .[0:40]),
    ($r.apiError // "" | tostring | gsub("[^A-Za-z0-9_]"; "") | .[0:60]),
    ($r.message.content // ""
     | if type == "string" then . elif type == "array" then
         [.[] | select(type == "object" and .type == "text") | .text] | join(" ")
       else "" end | clean)'




sanitize_summary() {
    # One line, no format-significant characters, bounded length. The value
    # lands in window-status-format via #{@agent_summary}; '#' starts a
    # format/style token and '%' is a strftime metacharacter under #{T:…}, so
    # strip both defensively even though the current render path is bare.
    # '/' becomes a space so the only slash in a tab name is the deliberate
    # "<project>/" separator — a model title or project basename can't add
    # its own (it would read as a second path segment).
    # $1 overrides the 60-char bound: a title is display text, but a prompt is
    # the condenser's *input* and wants more of the sentence (extract_summary).
    local max="${1:-60}"
    tr '\n\t/' '   ' | tr -d '#"%' | sed -e 's/  */ /g' -e 's/^ //' -e 's/ $//' | cut -c1-"$max"
}

# sanitize_summary for a model's several options: one per line, kept apart.
sanitize_lines() {
    tr '\t/' '  ' | tr -d '#"%' | sed -e 's/  */ /g' -e 's/^ //' -e 's/ $//'
}

# $3=1 marks <summary> as a condensed (model-written) label; 0/absent marks it
# as raw stand-in text. Recorded in @agent_summary_cond so compose_summary can
# refuse to downgrade a finished label back to raw text on a later turn. The
# flag is written before the no-change short-circuit: re-asserting the same
# string must still correct the flag.
# $4: the condense key this label answers (@agent_summary_key, see
# compose_summary's SUMMARY KEY), "-" to unset it, empty to leave it. It
# rides in the flag's tmux call: no extra fork.
set_summary() {
    local win="$1" summary="$2" cond="${3:-0}" key="${4:-}" cur
    local -a kc=()
    [ -z "$MASTER" ] || return 0
    owns_window_once "$win" || return 0
    [ -n "$summary" ] || return 0
    case "$key" in
        "") ;;
        -) kc=(\; set-option -uw -t "$win" @agent_summary_key) ;;
        *) kc=(\; set-option -w -t "$win" @agent_summary_key "$key") ;;
    esac
    if [ "$cond" = 1 ]; then
        tmux set-option -w -t "$win" @agent_summary_cond 1 ${kc[@]+"${kc[@]}"} 2>/dev/null || true
    else
        tmux set-option -uw -t "$win" @agent_summary_cond ${kc[@]+"${kc[@]}"} 2>/dev/null || true
    fi
    cur=$(tmux show-options -wqv -t "$win" @agent_summary 2>/dev/null || true)
    [ "$cur" = "$summary" ] && return 0
    tmux set-option -w -t "$win" @agent_summary "$summary" 2>/dev/null || true
    tmux refresh-client -S 2>/dev/null || true
}

# --- summary composition: @agent_summary = "<project>/<ultra-short title>" -

# Cache rows are TAB-separated: <key> <short> <epoch> <budget>. A row with an
# empty <short> is a NEGATIVE entry (a failed/garbage condense) used to back
# off retries for NEG_TTL seconds instead of re-calling the model every turn.
# <budget> is "b<TITLE_BUDGET>" when the row was written: a label is reused
# only under the budget it was made for, so a budget change re-condenses each
# title once, the next time its tab shows it (the old label stays on screen
# until then; nothing is deleted). Rows from before the column (made for the
# old 24-character budget) have no <budget> and are never reused.
CACHE="$HOME/.cache/agent-tab/titles.tsv"
NEG_TTL=600

# Condenser backends. Every condense is one ai-exec call (the fallback door
# closed-tabs.sh and chezmoi-commit use too): copilot first, then codex, then
# claude haiku, each only when the one before fails or is usage-limited
# (ai-exec remembers codex's reset time and skips it until then). 2026-10-28:
# copilot ran out of its monthly quota and, with copilot as the only backend,
# every condense failed and tabs sat on raw prompt words for the rest of the
# month. Copilot's `--model` takes only `auto` on this account (CLI 1.0.102
# refused every named id), so that is the default; AGENT_TAB_CONDENSE_MODEL
# overrides it.
CONDENSE_ORDER="${AGENT_TAB_CONDENSE_ORDER:-copilot,codex,claude}"
CONDENSE_MODEL="${AGENT_TAB_CONDENSE_MODEL:-auto}"
CONDENSE_CODEX_MODEL=gpt-6-luna
CONDENSE_CLAUDE_MODEL=haiku
# The whole chain, not each leg: a quota-dead copilot answers in ~3 s.
CONDENSE_TIMEOUT=120

ai_exec_bin() {
    command -v ai-exec 2>/dev/null || { [ -x "$HOME/.local/bin/ai-exec" ] && echo "$HOME/.local/bin/ai-exec"; }
}

now_epoch() { date +%s 2>/dev/null || echo 0; }

title_key() {
    printf '%s' "$1" | /usr/bin/shasum -a 256 | cut -c1-16
}

# Last non-empty short for a title_key made for this TITLE BUDGET (skips
# negative rows and other budgets' rows; last writer wins).
cached_short_key() {
    [ -f "$CACHE" ] || return 0
    awk -F'\t' -v k="$1" -v g="b$TITLE_BUDGET" \
        '$1==k && $2!="" && $4==g{v=$2} END{if(v!="")print v}' "$CACHE" 2>/dev/null || true
}

# True if the most recent row for this key is a negative within NEG_TTL —
# i.e. we failed to condense recently and shouldn't retry the model yet.
negative_fresh() {
    [ -f "$CACHE" ] || return 1
    awk -F'\t' -v k="$1" -v now="$(now_epoch)" -v ttl="$NEG_TTL" \
        '$1==k{s=$2;ts=$3} END{exit !(s=="" && ts!="" && (now-ts)<ttl)}' \
        "$CACHE" 2>/dev/null
}

cache_put() {
    mkdir -p "$(dirname "$CACHE")" 2>/dev/null || true
    printf '%s\t%s\t%s\tb%s\n' "$1" "$2" "$(now_epoch)" "$TITLE_BUDGET" >> "$CACHE" 2>/dev/null || true
}

# Trim to <=N chars (default: the TITLE BUDGET) on whole-word boundaries
# (never mid-word unless the first word alone is longer than N). A cut never
# ends on a word that was leading somewhere ("Costs on top of").
fit_words() {
    local s="$1" n="${2:-$TITLE_BUDGET}" cut=0
    while [ "${s% *}" != "$s" ]; do
        if [ "${#s}" -le "$n" ]; then
            [ "$cut" = 1 ] || break
            case "${s##* }" in
                a|an|the|and|or|of|on|in|to|for|with|from|by|at|vs|my|your|our|'&'|-|+) ;;
                *) break ;;
            esac
        fi
        s="${s% *}"; cut=1
    done
    printf '%s' "$s" | cut -c1-"$n"
}

# TITLE BUDGET: the most characters a label (the part after `project/`) may
# have, and the most words (TITLE_WORDS). A flat 20, two to four words: what
# every place that shows a label on ONE line has room for (an OPEN row with
# its family chip and space, the shelf's NEXT / PARKED / CLOSED, a working
# card beside its ETR and %), so none of them ever ends it in "…" (Mack,
# 2026-12-16: "MUST be short enough to fit without a ..."). It was 32 from
# 2026-12-08, when cards learned to wrap: the one-line rows still cut it.
# agent-ui's `names_of_the_budget_are_never_cut` test holds its side of this;
# change the two together. AGENT_TAB_TITLE_BUDGET overrides
# it (tests); a value that is not an integer from 1 to 9999 is ignored. Pure shell:
# no tmux call, so the hook's hot path (the stand-ins in compose_summary) can
# read it too.
TITLE_BUDGET_DEFAULT=20
TITLE_WORDS=4
TITLE_BUDGET=$TITLE_BUDGET_DEFAULT
if [[ ${AGENT_TAB_TITLE_BUDGET:-} =~ ^[0-9]{1,4}$ ]] && [ "$((10#$AGENT_TAB_TITLE_BUDGET))" -ge 1 ]; then
    TITLE_BUDGET=$((10#$AGENT_TAB_TITLE_BUDGET))
fi
title_budget() { printf '%s' "$TITLE_BUDGET"; }

# A /rename title as words: Claude's generated names are kebab slugs, so a
# space-free one with -/_ reads as words; anything with a space is shown as
# typed.
custom_words() {
    local s="$1"
    case "$s" in
        *" "*) ;;
        *[-_]*)
            s="${s//[-_]/ }"
            while [[ $s == *"  "* ]]; do s="${s//  / }"; done
            s="${s# }"; s="${s% }"
            ;;
    esac
    printf '%s' "${s:-$1}"
}

# Gate model output before caching: accept only title-like text (1 to
# TITLE_WORDS words, <= $2 chars — default the title budget — has a letter,
# no colon / sentence-final punctuation, not an apology / refusal /
# auth-error / first-person reply). This is what stops copilot error strings
# ("Credit balance is too…") from poisoning the cache.
valid_short() {
    local s="$1" max="${2:-$TITLE_BUDGET}" lc wc
    [ -n "$s" ] || return 1
    [ "${#s}" -le "$max" ] || return 1
    case "$s" in *:*|*.|*!|*\?) return 1 ;; esac
    case "$s" in *[A-Za-z]*) ;; *) return 1 ;; esac
    wc=$(printf '%s' "$s" | wc -w | tr -d ' ')
    [ "$wc" -ge 1 ] && [ "$wc" -le "$TITLE_WORDS" ] || return 1
    # Refusal/error preambles START with these — anchor to the front so a
    # legit title that merely CONTAINS a word like "login" or "error"
    # ("Add login flow", "Error boundary component") isn't rejected. Errors
    # with a colon ("Error: …") are already caught by the *:* rule above.
    lc=$(printf '%s' "$s" | tr '[:upper:]' '[:lower:]')
    case "$lc" in
        "i "*|"i'"*|sorry*|apolog*|please*|unable*|"sure,"*|"here "* \
        |"credit balance"*|"not authenticated"*) return 1 ;;
    esac
    return 0
}

# grounded LABEL INPUT: every word of a model's NEW label must come from its
# input — the word itself, an abbreviation of an input word (its letters in
# order, same first letter: "Mgmt" from "management", "CLIs" from "CLIs"),
# or one of the generic label words below that a condenser may add ("fix",
# "cleanup", "review"). A word found nowhere is the model's invention: a
# name, acronym or product that would make the tab read as some other job.
# Single characters are let through (nothing to invent in one letter).
# A refused label is a failed condense (negative cache, the old label
# stays). Detached worker only (one awk). AGENT_TAB_GROUND=0 turns it off:
# for test harnesses whose fake condenser answers a fixed label (the real
# tmux server's run-shell never carries it: spawn_condense's env list is
# explicit).
GROUND_GENERIC=" fix fixes bug bugs cleanup refactor review reviews sweep setup prep plan planning test tests testing doc docs design debug debugging rework audit notes study research port migration support tweaks polish update updates overhaul redesign build check checks triage analysis feature features ideas questions work and the for of to in on with a an vs new "
grounded() {
    [ "${AGENT_TAB_GROUND:-1}" != 0 ] || return 0
    # Text through ENVIRON, never -v (which processes backslash escapes).
    G_LABEL="$1" G_SRC="$2" G_GEN="$GROUND_GENERIC" LC_ALL=C awk '
    function subseq(a, b,    i, k, la) {
        la = length(a); k = 1
        for (i = 1; i <= length(b) && k <= la; i++) if (substr(b, i, 1) == substr(a, k, 1)) k++
        return k > la
    }
    function found(x,    j) {
        for (j = 1; j <= n; j++)
            if (substr(w[j], 1, 1) == substr(x, 1, 1) && subseq(x, w[j])) return 1
        return 0
    }
    BEGIN {
        gen = ENVIRON["G_GEN"]
        s = tolower(ENVIRON["G_SRC"]); gsub(/[^a-z0-9]+/, " ", s); n = split(s, w, " ")
        t = tolower(ENVIRON["G_LABEL"]); gsub(/[^a-z0-9]+/, " ", t); m = split(t, lw, " ")
        for (i = 1; i <= m; i++) {
            x = lw[i]
            if (length(x) < 2 || index(gen, " " x " ") || found(x)) continue
            if (x ~ /s$/ && length(x) > 2 && found(substr(x, 1, length(x) - 1))) continue
            exit 1
        }
        exit 0
    }' 2>/dev/null
}

# reworded OLD NEW [half]: NEW only says OLD in other words ("Thailand trip" /
# "Thailand beach trip", "mobile gateway issue" / "mobile gateway"): more than
# half the words of each are in the other, a plural s aside. Mack finds a tab
# by its label, so that is never worth a change. Half is not enough ("voice
# core" and "voice Mac" are two different tabs), except with `half`: while the
# label is a first guess, one vote changes it, and most of those half matches
# are synonyms ("Cloudflare transfer" / "Cloudflare migration").
reworded() {
    RW_OLD="$1" RW_NEW="$2" RW_HALF="${3:+1}" LC_ALL=C awk '
    function set(s, a,    i, n, w) {
        s = tolower(s); gsub(/[^a-z0-9\200-\377]+/, " ", s); n = split(s, w, " "); s = 0
        for (i = 1; i <= n; i++) { sub(/s$/, "", w[i]); if (w[i] != "" && !(w[i] in a)) { a[w[i]] = 1; s++ } }
        return s
    }
    BEGIN {
        o = set(ENVIRON["RW_OLD"], A); n = set(ENVIRON["RW_NEW"], B)
        for (x in A) if (x in B) both++
        both = both * 2 + ENVIRON["RW_HALF"]
        exit !(o && n && both > o && both > n)
    }' 2>/dev/null
}

agent_cwd() {
    # The hook payload's cwd, falling back to the agent pane's current path,
    # into AGENT_CWD: a variable, not stdout, so a caller pays no subshell of
    # its own (this runs on every compose).
    local payload="$1"
    AGENT_CWD=""
    if [ -n "$JQ" ] && [ -n "$payload" ]; then
        AGENT_CWD=$("$JQ" -r '.cwd // empty' <<<"$payload" 2>/dev/null || true)
    fi
    if [ -z "$AGENT_CWD" ] && [ -n "${pane:-}" ]; then
        AGENT_CWD=$(tmux display-message -p -t "$pane" '#{pane_current_path}' 2>/dev/null || true)
    fi
}

is_desk_cwd() {
    # A DESK tab (desk-new.sh, ⌥W /): cwd ~/desk or a folder under it. The
    # same test as agent-birth.conf's placeholder; keep the two in step.
    case "$1" in
        "$HOME/desk"|"$HOME/desk/"*) return 0 ;;
    esac
    return 1
}

project_name() {
    # Basename of the hook payload's cwd (HOME → "~"), falling back to the
    # agent pane's current path. Empty for a desk tab: its label is the
    # bare title, no "desk/" (and no "~/") in front.
    agent_cwd "$1"
    project_of_cwd "$AGENT_CWD"
}

project_of_cwd() {
    # project_name for a cwd already resolved (SessionStart resolves it once).
    local cwd="$1"
    [ -n "$cwd" ] || return 0
    is_desk_cwd "$cwd" && return 0
    if [ "$cwd" = "$HOME" ]; then
        printf '~'
    else
        basename "$cwd" | sanitize_summary | cut -c1-20
    fi
}

compose_summary() {
    # Set "<project>/<short>" immediately from cache when we've condensed
    # this title before; otherwise show "<project>/<raw>" as an interim and
    # condense in a detached child (an LLM call must never block a hook).
    # $2 is extract_summary's tagged "<src>\t<title>" (bare text = final;
    # retitle is "retitle\t<label>\t<brief>").
    local win="$1" tagged="$2" payload="$3" proj short src raw prev="" kin
    [ -n "$tagged" ] && [ -z "$MASTER" ] || return 0
    case "$tagged" in
        *$'\t'*) src="${tagged%%$'\t'*}"; raw="${tagged#*$'\t'}" ;;
        *)       src="final"; raw="$tagged" ;;
    esac
    # retitle carries "<label on screen when it fired>\t<the brief>"; no label
    # when what was on screen was raw words or the placeholder.
    if [ "$src" = retitle ]; then
        prev="${raw%%$'\t'*}"; raw="${raw#*$'\t'}"
    fi
    [ -n "$raw" ] || return 0
    # The condense input, which is also the cache key: a retitle is judged
    # against the label it may keep, so the same brief under another label is
    # a different question.
    kin="$raw"
    [ "$src" != retitle ] || kin="retitle"$'\n'"$prev"$'\n'"$raw"
    [ "$src" != custom ] || kin="custom"$'\n'"$raw"
    [ "$src" != task ] || kin="task"$'\n'"$raw"
    # SUMMARY KEY. The window remembers which condense its label should come
    # from (@agent_summary_key = this kin's title_key), written with every
    # final paint (set_summary's 4th argument, in the flag's tmux call) and
    # with every worker spawn (in the run-shell's own call): no extra fork. A
    # worker paints only while the key is still its own, so a slow worker for
    # an older title (a long /rename, then a short one before copilot
    # answered) can't repaint the newer one for a turn.
    local key
    # Nothing below may touch a window this hook can't prove it owns (the key
    # writes ride outside set_summary). Memoized: set_summary reuses it.
    owns_window_once "$win" || return 0
    key=$(title_key "$kin")
    proj=$(project_name "$payload")
    # A custom title (/rename) is the user's own naming, but Claude's
    # generated names run long ("topic-drift-detector-hook-for-tab-titles"),
    # and the sidebar clips whatever doesn't fit its card. So it is shown as
    # written when it fits the title budget, else shortened by the condenser
    # to fit — keyed apart from every other source ("custom\n<title>"), so a
    # rename never shares a cache row with the same text as a prompt. Until
    # the worker answers (or if it fails), the words trimmed to the budget stand in.
    # Marked condensed (1) either way, so no raw stand-in repaints over it.
    if [ "$src" = custom ]; then
        short=$(cached_short_key "$key")
        if [ -n "$short" ]; then
            set_summary "$win" "${proj:+$proj/}$short" 1 "$key"
            return 0
        fi
        set_summary "$win" "${proj:+$proj/}$(fit_words "$(custom_words "$raw")")" 1
        spawn_condense "$win" "$proj" "$raw" "" custom "$key"
        return 0
    fi
    # A spawned tab's task (spawn_task) is its parent's own sentence about the
    # job: shown as written when it fits the budget (the
    # worker checks, no model call), else condensed, keyed apart
    # ("task\n<what>"). Over a label already condensed nothing stands in: the
    # old label stays until the new one is ready, so the tab changes once.
    # Over a placeholder or raw text, the words trimmed to the budget do (raw: the
    # worker's label replaces them).
    if [ "$src" = task ]; then
        short=$(cached_short_key "$key")
        if [ -n "$short" ]; then
            set_summary "$win" "${proj:+$proj/}$short" 1 "$key"
            return 0
        fi
        if [ "$(tmux show-options -wqv -t "$win" @agent_summary_cond 2>/dev/null || true)" != 1 ]; then
            set_summary "$win" "${proj:+$proj/}$(fit_words "$raw")"
        fi
        spawn_condense "$win" "$proj" "$raw" "" task "$key"
        return 0
    fi
    short=$(cached_short_key "$key")
    if [ -n "$short" ]; then
        set_summary "$win" "${proj:+$proj/}$short" 1 "$key"
        return 0
    fi
    # Raw text is only ever a stand-in for the label the condenser is about to
    # write, so don't paint it over a label already condensed for this window.
    # Both sources get condensed (see $src below), so the second one to arrive
    # would otherwise flash the untrimmed title for a second or two mid-turn —
    # which reads as the tab breaking, not refining. With no condenser (or a
    # failing one) the flag never gets set and raw text still shows through.
    # A retitle never paints raw at all: the judge's likeliest answer is "keep
    # the label", which is what is on screen.
    # Unless there is no label yet and the agent has said what its job is:
    # those words beat the prompt's first ones if no condenser answers.
    local stand="$raw"
    if [ "$src" = retitle ]; then
        stand=""
        case "$prev|$raw" in
            "|"*"$JOBS_ARE"*) stand="${raw#*"$JOBS_ARE"}"; stand="${stand%% || *}"; stand="${stand##* | }" ;;
        esac
    fi
    if [ -n "$stand" ] &&
       [ "$(tmux show-options -wqv -t "$win" @agent_summary_cond 2>/dev/null || true)" != 1 ]; then
        set_summary "$win" "${proj:+$proj/}$(fit_words "$stand")"
    fi
    # $src is condensed either way. The agent writes its own title only at the
    # END of the first turn, so gating on `final` meant a whole turn of raw
    # prompt text in the tab; condensing the `interim` prompt names the tab
    # from the moment the first message is sent, for one extra call per
    # session (the real title hashes to a different key). The cache read above
    # keeps repeats — and every later turn — free.
    [ "$src" = retitle ] || src=""
    spawn_condense "$win" "$proj" "$raw" "$prev" "$src" "$key"
}

# spawn_condense WIN PROJ RAW PREV KIND KEY: the detached condense worker (see
# the condense mode; KIND is "", custom, task or retitle). KEY (the SUMMARY KEY) is stored
# on the window in the same tmux call that launches the worker.
spawn_condense() {
    [ -n "$(ai_exec_bin)" ] || return 0
    local -a pre=()
    [ -z "${6:-}" ] || pre=(set-option -w -t "$1" @agent_summary_key "$6" \;)
    # Hooks may have their whole process group reaped after returning. Ask
    # the tmux server to own this background job instead, carrying the exact
    # socket/session identity rather than the server's launch environment.
    # The title budget's override rides along (the worker reads the budget).
    local launch
    printf -v launch '%q ' env "HOME=$HOME" "PATH=$PATH" "TMPDIR=${TMPDIR:-/tmp}" \
        "TMUX=${TMUX:-}" "TMUX_PANE=${TMUX_PANE:-}" \
        "AGENT_TAB_SOCKET=${AGENT_TAB_SOCKET:-}" \
        "AGENT_TAB_OWNER_SESSION=${AGENT_TAB_OWNER_SESSION:-}" \
        "AGENT_TAB_OWNER_TOKEN=${AGENT_TAB_OWNER_TOKEN:-}" \
        "AGENT_TAB_OWNER_BINDING=${AGENT_TAB_OWNER_BINDING:-}" \
        "AGENT_TAB_OWNER_RECORD=${AGENT_TAB_OWNER_RECORD:-}" \
        "AGENT_TAB_CONDENSE_MODEL=$CONDENSE_MODEL" \
        "AGENT_TAB_CONDENSE_ORDER=$CONDENSE_ORDER" \
        "AGENT_TAB_TITLE_BUDGET=${AGENT_TAB_TITLE_BUDGET:-}" \
        bash "$0" condense "$1" "$2" "$3" "$4" "$5"
    launch+=' >/dev/null 2>&1'
    tmux ${pre[@]+"${pre[@]}"} run-shell -b "$launch" >/dev/null 2>&1 || true
}

# --- claude title sources + topic drift --------------------------------------
#
# Claude writes {"type":"ai-title"} once, at the end of the first turn, and
# re-appends the SAME line every turn: it practically never retitles (1 of
# ~300 sessions ever did). So a tab named on turn one keeps that name while
# the conversation moves on. Two ways out, both read per event:
#   * /rename appends {"type":"custom-title","customTitle":…} (with no args,
#     Claude generates a fresh kebab-case name). The user's own naming.
#   * TOPIC DRIFT: on every UserPromptSubmit, agent-topic-drift.awk compares
#     the prompt's content words with a bag of recent on-topic prompts (pure
#     lexical, no model call). That is only a PRE-FILTER — same-task
#     follow-ups often share no words — so when it fires it records the
#     conversation in short as `retitle_raw` in ~/.cache/agent-tab/drift/<sid>, the
#     hook records the label then on screen as `retitle_prev`, and the
#     condenser JUDGES: keep that label, or name what the tab is for now (one
#     cached call per trigger, see the condense mode).
# The detector is its own file so an offline calibration replay runs the
# exact same code; its header documents the model and the state format.

DRIFT_DIR="$HOME/.cache/agent-tab/drift"
case "${BASH_SOURCE[0]}" in
    */*) DRIFT_AWK="${BASH_SOURCE[0]%/*}/agent-topic-drift.awk" ;;
    *)   DRIFT_AWK="./agent-topic-drift.awk" ;;
esac
DRIFT_AWK="${AGENT_TAB_DRIFT_AWK:-$DRIFT_AWK}"

# claude_fields PAYLOAD: one jq for every payload field the claude title path
# needs. Sets P_SID (validated [0-9a-fA-F-], else empty), P_TP (transcript
# path), P_STITLE (session_title), P_PROMPT (first 1200 chars, one line).
# Memoized: the running hook fills these before extract_summary's subshell.
P_DONE=0; P_SID=""; P_TP=""; P_STITLE=""; P_PROMPT=""
claude_fields() {
    [ "$P_DONE" = 1 ] && return 0
    P_DONE=1
    local out
    out=$("$JQ" -r 'def one: tostring | gsub("[\\r\\n\\t]"; " ");
        (.session_id // "" | one), (.transcript_path // "" | one),
        (.session_title // "" | one), (.prompt // "" | tostring | .[0:1200] | one)' \
        <<<"$1" 2>/dev/null || true)
    { IFS= read -r P_SID; IFS= read -r P_TP; IFS= read -r P_STITLE; IFS= read -r P_PROMPT; } <<<"$out" || true
    case "$P_SID" in *[!0-9a-fA-F-]*) P_SID="" ;; esac
}

# claude_titles: CT_AI / CT_CUSTOM / CT_RENAME = the LAST ai-title, custom-title
# and /rename record (user_rename) in the transcript's last 64KB, from one tail + one grep + one jq (the ai-title-only
# read it replaces was four forks). Both lines are re-appended over time, but
# NOT reliably within 64KB of the end: measured, 41 prompts in 10 of 59
# sessions had their last title line further back (up to 1.5MB). So an empty
# answer here is "not in the tail", not "none" — extract_summary falls back to
# the drift state's seen_custom / seen_ai. Memoized like claude_fields (needs
# it first).
CT_DONE=0; CT_AI=""; CT_CUSTOM=""; CT_RENAME=""
claude_titles() {
    [ "$CT_DONE" = 1 ] && return 0
    CT_DONE=1
    { [ -n "$P_TP" ] && [ -f "$P_TP" ]; } || return 0
    local out
    out=$(tail -c 65536 "$P_TP" 2>/dev/null | grep -E '"type":"(ai|custom)-title"|Session renamed to: ' \
        | "$JQ" -Rrn 'def one: tostring | gsub("[\\r\\n\\t]"; " ");
            reduce (inputs | fromjson? | objects) as $o ({a: "", c: "", r: ""};
              if $o.type == "ai-title" then .a = ($o.aiTitle // "" | one)
              elif $o.type == "custom-title" then .c = ($o.customTitle // "" | one)
              elif $o.type == "system" and $o.subtype == "local_command" then
                .r = (($o.content | strings
                       | capture("^<local-command-stdout>Session renamed to: (?<t>.*)</local-command-stdout>"; "s").t
                       | one) // .r)
              else . end) | .a, .c, .r' 2>/dev/null || true)
    { IFS= read -r CT_AI; IFS= read -r CT_CUSTOM; IFS= read -r CT_RENAME; } <<<"$out" || true
}

# agent_titles: claude_titles for claude; for codex (TOPIC DRIFT AND JOBS
# FOR CODEX, 2026-12-14) CT_AI = threads.name, the model-written
# thread title (codex writes it once, after the first turn: the ai-title's
# counterpart), from ~/.codex/state_5.sqlite; CT_CUSTOM stays "" (codex
# keeps no separate user rename). One sqlite3, memoized the same way.
agent_titles() {
    if [ "$agent" != codex ]; then claude_titles; return 0; fi
    [ "$CT_DONE" = 1 ] && return 0
    CT_DONE=1
    local db="$HOME/.codex/state_5.sqlite"
    [ -n "$P_SID" ] && [ -f "$db" ] && command -v sqlite3 >/dev/null 2>&1 || return 0
    CT_AI=$(sqlite3 -readonly "$db" "select coalesce(name,'') from threads where id='$P_SID'" 2>/dev/null || true)
    CT_AI="${CT_AI//[$'\t\r\n']/ }"
}

# drift_read: this session's drift state (format: agent-topic-drift.awk's
# header) into DR_OK (1 = a state exists), DR_RAW / DR_CUSTOM / DR_PREV
# (retitle_raw / _custom / _prev), DR_SEEN_CUSTOM, DR_RN_FOR / DR_RN_USER
# (rename_for / rename_user: user_rename's memo), DR_SEEN_AI, DR_JOB (the last
# job the agent said it took on, see task_seen), DR_TASK (a state from before
# 2026-12-31 only: the `task` that titled the tab, until drift_update's next run
# turns it into a job). Builtins only — it runs on every claude event.
drift_read() {
    DR_OK=0; DR_RAW=""; DR_CUSTOM=""; DR_PREV=""; DR_SEEN_CUSTOM=""; DR_SEEN_AI=""
    DR_RN_FOR=""; DR_RN_USER=""
    DR_JOB=""; DR_TASK=""
    local rt_at=0
    { [ -n "$P_SID" ] && [ -f "$DRIFT_DIR/$P_SID" ]; } || return 0
    local k v
    while IFS=$'\t' read -r k v || [ -n "$k" ]; do
        case "$k" in
            v) [ "$v" != 1 ] || DR_OK=1 ;;
            job) DR_JOB="$v" ;;
            retitle_at) if [[ $v =~ ^[0-9]{1,12}$ ]]; then rt_at=$((10#$v)); fi ;;
            task) DR_JOB="$v"; DR_TASK="$v" ;;
            task_at) if [[ $v =~ ^[0-9]{1,12}$ ]] && [ "$((10#$v))" -lt "$rt_at" ]; then DR_TASK=""; fi ;;
            retitle_raw) DR_RAW="$v" ;;
            retitle_custom) DR_CUSTOM="$v" ;;
            retitle_prev) DR_PREV="$v" ;;
            rename_for) DR_RN_FOR="$v"; DR_RN_USER="" ;;
            rename_user) DR_RN_USER="$v" ;;
            seen_custom) DR_SEEN_CUSTOM="$v" ;;
            seen_ai) DR_SEEN_AI="$v" ;;
        esac
    done < "$DRIFT_DIR/$P_SID" 2>/dev/null || true
}

# user_rename: UR_TITLE = the name Mack last gave this session with /rename, ""
# for none. A custom-title line is NOT that by itself: Claude Code writes the
# same line on its own (Remote Control's session title after a resume, /branch's
# "<prompt> (Branch)", a launcher's slug, agent-spawn's task), and only
# /rename also logs a local command saying "Session renamed to: <title>".
# Until 2026-12-16 any custom-title that came after the first counted: a woken
# tab on vlt's emails read "Costs on top of my $5", a title made hours before
# from one aside, and as "Mack's own name" it outranked everything. So the
# record is looked for: ONE grep over the transcript per new custom title, the
# answer kept in the drift state (rename_for: the custom title it was for,
# rename_user: the name, if any). A record in the tail is the last there is:
# it needs no grep, and it beats a memo that says none (/rename to the very
# title Claude Code had made, or a look between its two lines). Claude only; needs drift_read and
# claude_titles first.
UR_TITLE=""; UR_FOR=""
user_rename() {
    UR_TITLE=""; UR_FOR=""
    [ "$agent" = claude ] || return 0
    # (No custom-title in the tail: the one last looked at, if any.)
    UR_FOR="${CT_CUSTOM:-${DR_RN_FOR:-${DR_SEEN_CUSTOM:-$CT_RENAME}}}"
    [ -n "$UR_FOR" ] || return 0
    if [ "$UR_FOR" = "$DR_RN_FOR" ] && [ "${CT_RENAME:-$DR_RN_USER}" = "$DR_RN_USER" ]; then
        UR_TITLE="$DR_RN_USER"; return 0
    fi
    { [ -n "$P_TP" ] && [ -f "$P_TP" ]; } || { UR_FOR=""; return 0; }
    UR_TITLE="$CT_RENAME"
    [ -n "$UR_TITLE" ] || UR_TITLE=$(LC_ALL=C grep -F 'Session renamed to: ' "$P_TP" 2>/dev/null \
        | "$JQ" -Rrn 'reduce (inputs | fromjson? | objects
                | select(.type == "system" and .subtype == "local_command") | .content | strings
                | capture("^<local-command-stdout>Session renamed to: (?<t>.*)</local-command-stdout>"; "s").t
              ) as $t (""; $t) | gsub("[\\r\\n\\t]"; " ")' 2>/dev/null || true)
    if [ "$DR_OK" = 1 ]; then
        rename_memo >> "$DRIFT_DIR/$P_SID" 2>/dev/null || true
    fi
    DR_RN_FOR="$UR_FOR"; DR_RN_USER="$UR_TITLE"
}

# user_rename's answer as the drift state's lines.
rename_memo() {
    [ -n "$UR_FOR" ] || return 0
    printf 'rename_for\t%s\n' "$UR_FOR"
    [ -z "$UR_TITLE" ] || printf 'rename_user\t%s\n' "$UR_TITLE"
}

# drift_update PAYLOAD [JOB [FORCE]]: feed this prompt (running), or the job the agent
# just took on (task_seen), to the detector and replace the session's state atomically (tmp + mv). Cost on top of the hook: the awk
# and the mv (claude_fields' jq replaces reads extract_summary made anyway);
# once per new custom title, user_rename's grep|jq; and only on a prompt that
# fires a retitle, one tmux call plus
# a sanitize: the condensed label on screen then is what the condenser judges
# against (retitle_prev, appended to the new state here — the awk carries it
# through later runs).
# LC_ALL=C: macOS awk byte-slices with substr but decodes UTF-8 in tolower/
# match, and exits 2 on a cut that split a character (the prompt was then
# silently dropped). Best-effort throughout: the caller adds `|| true`, and
# any failure leaves the old state (or none) in place — never the hook's
# state write.
drift_update() {
    local payload="$1" job="${2:-}" force="${3:-}" spawn=""
    [ -z "$MASTER" ] || return 0
    { [ "$agent" = claude ] || [ "$agent" = codex ]; } || return 0
    { [ -n "$JQ" ] && [ -n "$payload" ] && [ -r "$DRIFT_AWK" ]; } || return 0
    claude_fields "$payload"
    [ -n "$P_SID" ] || return 0
    # A codex subagent's prompt is not the tab's conversation.
    [ -z "$CX_SUB" ] || return 0
    agent_titles
    drift_read
    user_rename
    local f="$DRIFT_DIR/$P_SID" in=/dev/null tmp now verdict="" prev none="" every="" ab=/usr/bin/awk
    [ -n "$UR_TITLE" ] || none=1
    ! spawn_task || spawn="$SP_TASK"
    [ -x "$ab" ] || ab="awk"
    [ -d "$DRIFT_DIR" ] || mkdir -p "$DRIFT_DIR" 2>/dev/null || return 0
    tmp="$f.tmp.$$"
    [ ! -f "$f" ] || in="$f"
    printf -v now '%(%s)T' -1 2>/dev/null || now=$(now_epoch)
    while :; do
        verdict=$(LC_ALL=C DRIFT_PROMPT="$P_PROMPT" DRIFT_TITLE="${UR_TITLE:-${CT_AI:-$P_STITLE}}" \
            DRIFT_CUSTOM="$UR_TITLE" DRIFT_AI="$CT_AI" DRIFT_NO_RENAME="$none" \
            DRIFT_JOB="$job" DRIFT_SPAWN="$spawn" DRIFT_FORCE="$force" \
            "$ab" -v now="$now" -v state_out="$tmp" -v check_every="$every" -f "$DRIFT_AWK" "$in" 2>/dev/null) \
            || { verdict=""; rm -f "$tmp" 2>/dev/null || true; }
        # A regular check needs a label to question. With none yet (the
        # condenser is down: the tab shows raw words) it could only push aside
        # a better title, so this prompt is counted without one.
        [ -z "$every" ] || break
        case "$verdict" in *"RETITLE check"*) ;; *) break ;; esac
        [ "$(tmux show-options -wqv -t "$win" @agent_summary_cond 2>/dev/null || true)" != 1 ] || break
        every=999999999
    done
    if [ -s "$tmp" ]; then
        # (The awk keeps only its own keys.)
        rename_memo >> "$tmp" 2>/dev/null || true
        case "$verdict" in
            *RETITLE*)
                # Only a CONDENSED label is worth judging against: a raw
                # stand-in (@agent_summary_cond unset) handed to "keep it if
                # it's the same work" would be locked in. One tmux call, two
                # reads; -q prints nothing for an unset option, so exactly
                # "1\n<label>" means condensed and set.
                prev=$(tmux show-options -wqv -t "$win" @agent_summary_cond \; \
                            show-options -wqv -t "$win" @agent_summary 2>/dev/null || true)
                case "$prev" in
                    1$'\n'?*) prev="${prev#1$'\n'}" ;;
                    *) prev="" ;;
                esac
                case "$prev" in */*) prev="${prev#*/}" ;; esac
                # The birth/SessionStart placeholder names nothing to keep.
                [ "$prev" != "New Session" ] || prev=""
                # Sanitized once here; extract_summary uses it as stored.
                [ -z "$prev" ] || prev=$(printf '%s' "$prev" | sanitize_summary || true)
                [ -z "$prev" ] || printf 'retitle_prev\t%s\n' "$prev" >> "$tmp" 2>/dev/null || true
                ;;
        esac
        mv -f "$tmp" "$f" 2>/dev/null || rm -f "$tmp" 2>/dev/null || true
    else
        rm -f "$tmp" 2>/dev/null || true
    fi
}

# --- what the tab is for: jobs and spawn tasks -------------------------------
#
# The label is a sign on a door: the one BIG THING a tab is for ("voice core",
# "phone battery"), not the step it is on. Mack, 2026-12-31: the titles
# "change too frequently" and "they're targeting the wrong thing ... it should
# shift only if that big idea changes substantially". From 2026-12-08 until
# then every `agent-time start "<what>"` BECAME the title: a tab that built the
# phone app for a week was renamed by each of its seven jobs. Now a job is
# EVIDENCE:
#   * agent-time start "<what>" — CLAUDE.md asks every agent to describe any
#     task over a few minutes this way. task_seen catches the call in the
#     heartbeat (PostToolUse) the call itself fires and hands it to the
#     detector, which adds it to the session's jobs and asks the judge
#     (drift_update, `job`). Claude and codex.
#   * an agent-spawn child's task (spawn_task): the parent's own name for
#     the job, in meta.json; any harness. It titles the child until a job or
#     a drift asks the judge, and stands for its first message (which is only
#     agent-spawn's pointer to a brief) in what the judge reads.
# Precedence (extract_summary): a user's rename > a retitle that fired after it
# > the spawn task > the ai-title > the prompt.

# spawn_task: SP_TASK = the task agent-spawn gave this child, when this hook
# runs in one (AGENT_SPAWN_ID in its env, agent-spawn's new-window -e; an
# adopted tab has none, and its title is its own). One jq, at title events
# of spawned children only. Returns 1 with no task.
SP_DONE=0; SP_TASK=""
spawn_task() {
    if [ "$SP_DONE" != 1 ]; then
        SP_DONE=1
        local id="${AGENT_SPAWN_ID:-}" f
        case "$id" in
            s-?*) case "${id#s-}" in *[!0-9A-Za-z]*) id="" ;; esac ;;
            *) id="" ;;
        esac
        f="${AGENT_SPAWN_DIR:-${AGENT_SPAWN_STATE:-$HOME/.local/state/agent-spawn}}/$id/meta.json"
        if [ -n "$id" ] && [ -n "$JQ" ] && [ -f "$f" ]; then
            SP_TASK=$("$JQ" -r '.task // "" | tostring | gsub("[\\r\\n\\t]"; " ") | .[0:200]' \
                "$f" 2>/dev/null || true)
        fi
    fi
    [ -n "$SP_TASK" ]
}

# task_seen HEAD (heartbeat, claude): HEAD is the PostToolUse payload's first
# TASK_PEEK bytes, read by the heartbeat with the read builtin (no fork; ~0.6
# ms of one-byte reads). A plain tool call ends at the first test below. Only
# a main-agent Bash / pty run whose command RUNS `agent-time start "<what>"`
# (or '<what>'; command position, before any heredoc) goes on: <what> joins the
# session's jobs (in an existing drift state; none yet = no prompt yet, nothing
# to title), and the judge is asked whether the label still says what the tab
# is for — the forks of a prompt's title event, once per job. The same job
# restated changes nothing. Values come from the payload's JSON text as
# is: the patterns admit no quote or backslash, so they re-embed safely.
TASK_PEEK=1536
task_seen() {
    local h="$1" pre desc sid tp="" cwd="" f mini
    # Only what the agent RAN counts: a short command's output (a grep of
    # CLAUDE.md, which quotes `agent-time start "<what>"`) is in the peek too.
    h="${h%%'"tool_response"'*}"
    [[ $h == *'agent-time start'* ]] || return 0
    pre="${h%%'"hook_event_name"'*}"
    [[ $pre != *'"agent_id"'* ]] || return 0
    # (Codex names its shell tools Bash in hooks, shell / exec_command /
    # local_shell / shell_command / unified_exec in its own tool names, with
    # the command under "command" or "cmd".)
    local re_tool='"tool_name"[[:space:]]*:[[:space:]]*"(Bash|mcp__pty__run|shell|exec_command|local_shell|shell_command|unified_exec)"'
    # Only a call in COMMAND POSITION states the task: first in the command,
    # or after ; & | ( { or a newline (JSON \n). Text that merely quotes it
    # (a brief in a heredoc, an echo, markdown `agent-time start "<what>"`)
    # does not: live 2026-12-08, a spawn whose heredoc brief quoted the
    # CLAUDE.md template retitled the orchestrator "tmux/<what>". A heredoc
    # body is cut off (cmd, below) — it is text however its lines start.
    local re_at='("(command|cmd)"[[:space:]]*:[[:space:]]*"|[;&|({]|\\n)[[:space:]]*agent-time start[[:space:]]+'
    local re_dq="$re_at"'\\"([^\\"]{3,200})\\"'
    local re_sq="$re_at""'([^'\\\\\"]{3,200})'"
    local re_sid='"session_id"[[:space:]]*:[[:space:]]*"([0-9a-fA-F-]{8,64})"'
    local re_tp='"transcript_path"[[:space:]]*:[[:space:]]*"([^"\\]*)"'
    local re_cwd='"cwd"[[:space:]]*:[[:space:]]*"([^"\\]*)"'
    local cmd="${h%%'<<'*}"
    [[ $h =~ $re_tool ]] || return 0
    # (group 1 the position, 2 the key name inside it, 3 <what>)
    if [[ $cmd =~ $re_dq ]] || [[ $cmd =~ $re_sq ]]; then desc="${BASH_REMATCH[3]}"; else return 0; fi
    # A template's placeholder is never a task.
    [[ $desc != '<'*'>' ]] || return 0
    [[ $h =~ $re_sid ]] || return 0
    sid="${BASH_REMATCH[1]}"
    if [[ $h =~ $re_tp ]]; then tp="${BASH_REMATCH[1]}"; fi
    if [[ $h =~ $re_cwd ]]; then cwd="${BASH_REMATCH[1]}"; fi
    desc="${desc//[$'\t\r\n']/ }"
    f="$DRIFT_DIR/$sid"
    [ -f "$f" ] || return 0
    P_SID="$sid"
    drift_read
    [ "$DR_OK" = 1 ] || return 0
    [ "$DR_JOB" != "$desc" ] || return 0
    printf -v mini '{"session_id":"%s","transcript_path":"%s","cwd":"%s"}' "$sid" "$tp" "$cwd"
    drift_update "$mini" "$desc" || return 0
    compose_summary "$win" "$(extract_summary "$mini")" "$mini"
}

# Conversation title, best source first. Emits "<src>\t<title>", where <src>
# distinguishes the agent's own conversation title (`final`) from the turn's
# prompt standing in until that title exists (`interim`) — both condense, the
# prompt at a longer bound — a user-blessed /rename title (`custom`), which
# compose_summary shows as written when it fits the title budget and has the
# condenser shorten when it doesn't, and a drift retitle, emitted as
# "retitle\t<label on screen when it fired>\t<the brief>" for the condenser
# to judge. Empty output = no title at all.
# A tab is a safe delimiter: sanitize_summary maps tabs to spaces.
#   claude: Mack's /rename, if there is one, against a drift retitle
#           by recency: the rename wins unless a retitle fired after it (the
#           retitle records the custom-title in force when it fired; a
#           different one now means the user renamed since). Otherwise the
#           retitle if there is one, else an agent-spawn
#           child's task (`task`), else the latest ai-title, else
#           session_title, else the turn's prompt. Title lines missing from
#           the 64KB tail fall back to the drift state's.
#           A custom-title is a user rename only with /rename's own record
#           behind it (user_rename); with no drift state yet (a SessionStart
#           before the first prompt) that is not looked for.
#   codex:  threads.name from ~/.codex/state_5.sqlite keyed by session_id
#           (0.148 moved thread metadata off session_index.jsonl), else
#           threads.title (first user message), else the prompt.
#   opencode: the payload's session_title unless it is OpenCode's
#           "New session - <date>" placeholder, else the prompt.
#   grok:   summary.json beside the payload's transcript_path (the session
#           dir; updates.jsonl itself is never read): generated_title, a
#           user rename (`custom`) when title_is_manual, else the prompt.
#   copilot, agy: the prompt (COPILOT AND AGY).
# Pieces of agent-topic-drift.awk's brief.
JOBS_ARE="Jobs the agent took on, oldest first: "
FIRST_GUESS="The current label is a first guess"
# own_label CUSTOM LABEL: LABEL is how compose_summary shows the /rename title
# CUSTOM: as words, cut to the budget, or shortened by the condenser.
own_label() {
    local c w
    c=$(printf '%s' "$1" | sanitize_summary || true)
    w=$(custom_words "$c")
    [ "$w" = "$2" ] || [ "$(fit_words "$w")" = "$2" ] ||
        [ "$(cached_short_key "$(title_key "custom"$'\n'"$c")")" = "$2" ]
}
OWN_LABEL="The user gave the tab its current label himself."
extract_summary() {
    local payload="$1" title="" src="final" prev=""
    [ -n "$JQ" ] || return 0
    [ -n "$payload" ] || return 0
    # A codex subagent's hook routed to its parent's tab never titles it.
    [ -z "$CX_SUB" ] || return 0

    case "$agent" in
        claude)
            claude_fields "$payload"
            claude_titles
            drift_read
            [ "$DR_OK" != 1 ] || user_rename
            local cust="$UR_TITLE" ai="${CT_AI:-$DR_SEEN_AI}"
            if [ -n "$cust" ] && { [ -z "$DR_RAW" ] || [ "$cust" != "$DR_CUSTOM" ]; }; then
                title="$cust"; src="custom"
            elif [ -n "$DR_TASK" ]; then
                title="$DR_TASK"; src="task"
            elif [ -n "$DR_RAW" ]; then
                title="$DR_RAW"; src="retitle"
                # retitle_prev was sanitized when drift_update stored it; a tab
                # (only a corrupt file could hold one) would break the format.
                prev="${DR_PREV//$'\t'/ }"
                # The judge asks more before it drops a name Mack gave.
                if [ -n "$cust" ] && [ -n "$prev" ] && own_label "$cust" "$prev"; then
                    title="$title || $OWN_LABEL"
                fi
            elif spawn_task; then
                title="$SP_TASK"; src="task"
            elif [ -n "$ai" ]; then
                title="$ai"
            elif [ -n "$P_STITLE" ]; then
                title="$P_STITLE"
            else
                title="$P_PROMPT"; src="interim"
            fi
            ;;
        codex)
            # codex ≥0.148 keeps thread metadata in sqlite (session_index.jsonl
            # is no longer written): threads.name is the model-written thread
            # title (lands after the first turn), threads.title is the first
            # user message — a prompt-grade stand-in, so it condenses like one.
            # TOPIC DRIFT AND JOBS FOR CODEX (2026-12-14): the same
            # drift state as claude's (drift_update, task_seen) ranks first -
            # the retitle, then a spawned child's task - before the thread's
            # own titles. threads.name is written ONCE (after the first
            # turn), so without this a codex tab kept its first topic all
            # day.
            local session_id db="$HOME/.codex/state_5.sqlite"
            claude_fields "$payload"
            session_id="$P_SID"
            drift_read
            if [ -n "$DR_TASK" ]; then
                title="$DR_TASK"; src="task"
            elif [ -n "$DR_RAW" ]; then
                title="$DR_RAW"; src="retitle"
                prev="${DR_PREV//$'\t'/ }"
            elif spawn_task; then
                title="$SP_TASK"; src="task"
            elif [ -n "$session_id" ] && [ -f "$db" ] && command -v sqlite3 >/dev/null 2>&1; then
                agent_titles
                title="$CT_AI"
                if [ -z "$title" ]; then
                    title=$(sqlite3 -readonly "$db" \
                        "select title from threads where id='$session_id'" \
                        2>/dev/null || true)
                    [ -n "$title" ] && src="interim"
                fi
            fi
            if [ -z "$title" ]; then
                title=$("$JQ" -r '.prompt // empty' <<<"$payload" 2>/dev/null || true)
                src="interim"
            fi
            ;;
        opencode)
            # The plugin sends the session's title (OpenCode generates it
            # after the first turn) and the turn's prompt. Until then the
            # title is OpenCode's placeholder "New session - <ISO date>"
            # ("Child session - …" for subagents), which names nothing: skip
            # it (the plugin already does; this is the backstop).
            title=$("$JQ" -r '.session_title // empty | tostring
                | if test("^(New|Child) session - [0-9]{4}-") then "" else . end' \
                <<<"$payload" 2>/dev/null || true)
            if [ -z "$title" ]; then
                title=$("$JQ" -r '.prompt // empty' <<<"$payload" 2>/dev/null || true)
                src="interim"
            fi
            ;;
        grok)
            # Grok writes its title into the session dir's summary.json
            # (generated_title; /rename sets title_is_manual). transcript_path
            # is that dir's updates.jsonl - ACP updates, not a Claude
            # transcript - so only its dirname is used. Two jq, no tail.
            local g_tp="" g_prompt="" g_out="" g_src=""
            g_out=$("$JQ" -r 'def one: tostring | gsub("[\\r\\n\\t]"; " ");
                (.transcript_path // "" | one), (.prompt // "" | tostring | .[0:1200] | one)' \
                <<<"$payload" 2>/dev/null || true)
            { IFS= read -r g_tp; IFS= read -r g_prompt; } <<<"$g_out" || true
            case "$g_tp" in
                /*/*)
                    if [ -f "${g_tp%/*}/summary.json" ]; then
                        g_out=$("$JQ" -r 'def one: tostring | gsub("[\\r\\n\\t]"; " ");
                            (if .title_is_manual == true then "custom" else "final" end),
                            (.generated_title // "" | one)' "${g_tp%/*}/summary.json" 2>/dev/null || true)
                        { IFS= read -r g_src; IFS= read -r title; } <<<"$g_out" || true
                        [ -z "$title" ] || src="$g_src"
                    fi ;;
            esac
            if [ -z "$title" ]; then
                title="$g_prompt"; src="interim"
            fi
            ;;
        copilot|agy)
            # Neither hook payload carries a title: the prompt, condensed
            # like any prompt (agy sends it with every event as
            # lastUserInput, copilot only with the prompt itself).
            title=$("$JQ" -r '.prompt // empty | tostring' <<<"$payload" 2>/dev/null || true)
            src="interim"
            ;;
    esac
    # A spawned child of another harness: its prompt, and any title made from
    # it, is agent-spawn's pointer to task.md, never the job. The spawn's task
    # beats all but the user's own rename (claude's chain places it itself).
    if [ "$agent" != claude ] && [ "$src" != custom ] && [ "$src" != retitle ] && spawn_task; then
        title="$SP_TASK"; src="task"
    fi

    # An agent-written title is already short and is displayed as-is if the
    # condense fails; a prompt is a whole sentence whose first 60 chars can cut
    # off the identifying words the condenser exists to find, so give it room.
    # Display is unaffected — compose_summary trims to the TITLE BUDGET either way.
    # A task is the parent's sentence about the job: condenser input too.
    # The judge reads the whole brief (agent-topic-drift.awk caps its parts).
    if [ "$src" = "retitle" ]; then
        title=$(printf '%s' "$title" | sanitize_summary 3600 || true)
    elif [ "$src" = "interim" ] || [ "$src" = "task" ]; then
        title=$(printf '%s' "$title" | sanitize_summary 200 || true)
    else
        title=$(printf '%s' "$title" | sanitize_summary || true)
    fi
    [ -n "$title" ] || return 0
    if [ "$src" = "retitle" ]; then
        printf '%s\t%s\t%s' "$src" "$prev" "$title"
    else
        printf '%s\t%s' "$src" "$title"
    fi
}

# --- sidebar detail: @agent_detail_kind + @agent_detail ---------------------
#
# What the event that set the state was ABOUT, for a sidebar to show next to
# it. Kinds: perm (a permission gate: tool + the identifying part of its
# input), ask (AskUserQuestion: the first question), fail (StopFailure: the
# error), done (Stop: first line of the final assistant message), run
# (UserPromptSubmit: first line of the prompt). Written with the state in one
# tmux command list by set_state; unset by SessionStart and clear_state.
#
# The text is untrusted (a prompt, a model reply, a tool input), and it only
# ever reaches tmux as a set-option ARGV element: set-option stores it
# verbatim and `#{@agent_detail}` expands it without re-parsing formats inside
# it (verified on a scratch server, tmux 3.7c). The sanitizer still matches
# @agent_summary's — one line, no '#', '"', '%', no control characters,
# whitespace collapsed — plus one tmux-argv rule: an argument ENDING in ';'
# terminates the command list (tmux strips it, and turns a trailing '\;' into
# ';'), so trailing semicolons are dropped. Invisible/bidi controls (zero-
# widths, LRE..RLO, LRI..PDI, BOM, ALM) become spaces, so a payload can't
# reorder or hide sidebar text. Bounded to 80 characters with a trailing '…'.
# Done in jq, which the payload already needs: it slices by code point (a
# byte cut can split a UTF-8 sequence) and the whole extraction is ONE fork
# per event.
# EVERY value is sliced BEFORE any per-character work: str caps at 4000 code
# points, clean at 1000. Unbounded, explode|map|implode|gsub was quadratic in
# the input — a 152 KB heredoc Bash command took 16 s, 1 MB over five
# minutes — and PermissionRequest/UserPromptSubmit block the user's dialog /
# prompt (codex kills a hook at 10 s, losing the state write with it). Bounded,
# the cost is jq's linear parse of the payload, which this hook already pays
# in its other jq reads; a jq failure yields no output and take_detail falls
# back to the bare kind, so a detail problem can never cost the state write.
# Output: "<kind>\t<text>" — or "note\t<text>" for a Notification that names
# no tool (see needs-approval).
DETAIL_JQ='
def invisible: (. >= 8203 and . <= 8207) or (. >= 8234 and . <= 8238)
  or (. >= 8288 and . <= 8297) or . == 65279 or . == 1564 or . == 8232 or . == 8233;
def clean:
  tostring | .[0:1000] | explode
  | map(if . < 32 or (. >= 127 and . < 160) or invisible then 32
        elif . == 34 or . == 35 or . == 37 then empty else . end)
  | implode | gsub("\\s+"; " ") | sub("^[ ;]+"; "") | sub("[ ;]+$"; "")
  | if length > 80 then (.[0:79] | sub("[ ;]+$"; "")) + "…" else . end;
def str: (if type == "string" then . elif type == "array" then .[0:200] | map(tostring) | join(" ")
          elif . == null then "" else tostring end) | .[0:4000];
def firstline: str | split("\n") | map(select(test("\\S"))) | (first // "");
def rel($cwd): (env.HOME // "") as $h
  | if $cwd != "" and startswith($cwd + "/") then .[($cwd | length) + 1:]
    elif $h != "" and startswith($h + "/") then "~/" + .[($h | length) + 1:]
    else . end;
def toolarg($cwd):
  if type != "object" then str
  elif (.command // .cmd) != null then (.command // .cmd) | str
  elif .file_path != null then .file_path | str | rel($cwd)
  elif .notebook_path != null then .notebook_path | str | rel($cwd)
  elif .url != null then .url | str | sub("^[A-Za-z][A-Za-z0-9+.-]*://"; "") | sub("^www\\."; "")
  elif .pattern != null then .pattern | str
  elif .path != null then .path | str | rel($cwd)
  elif .query != null then .query | str
  elif .description != null then .description | str
  elif .skill != null then .skill | str
  elif .prompt != null then .prompt | firstline
  else [.[] | select(type == "string" and . != "")] | (first // "") end;
def detail($mode):
  (.cwd // "" | str) as $cwd
  | if $mode == "running" then "run\t" + (.prompt | firstline | clean)
    elif $mode == "needs-approval" then
      (.tool_name // "" | str) as $tool
      | if $tool == "AskUserQuestion" then
          "ask\t" + (((try .tool_input.questions[0].question catch null)
                      // (try .tool_input.question catch null) // "") | firstline | clean)
        elif $tool != "" then
          "perm\t" + ([$tool, (.tool_input | toolarg($cwd))] | map(select(. != "")) | join(" ") | clean)
        else
          "note\t" + (.message // "" | str
                      | (capture("permission to use (?<t>.+)$").t // .) | clean)
        end
    elif $mode == "failed" then
      "fail\t" + ([(.error | if type == "object" then (.message // .type // "") else str end),
                   (.error_details // .errorDetails | str)]
                  | map(select(. != "")) | join(": ") | firstline | clean)
    elif $mode == "done" then "done\t" + (.last_assistant_message | firstline | clean)
    else empty end;
'

# Emits "<kind>\t<text>" for $1 from the global $payload (empty on no jq/
# payload; the caller then falls back to the mode's bare kind). Claude's Stop
# payload carries last_assistant_message (captured from 2.1.294; codex sends
# the same field); an older Claude without it gets the transcript tail that
# extract_summary already reads — bounded to 64KB, only on that fallback.
detail_for() {
    local mode="$1" out="" tp
    if [ -n "$JQ" ] && [ -n "$payload" ]; then
        out=$("$JQ" -r --arg mode "$mode" "$DETAIL_JQ"'detail($mode)' <<<"$payload" 2>/dev/null || true)
    fi
    if [ "$mode" = done ] && [ "$agent" = claude ] && [ -n "$JQ" ] && [ -z "${out#*$'\t'}" ]; then
        tp=$("$JQ" -r '.transcript_path // empty' <<<"$payload" 2>/dev/null || true)
        if [ -n "$tp" ] && [ -f "$tp" ]; then
            out=$(tail -c 65536 "$tp" 2>/dev/null | grep -F '"type":"assistant"' \
                | "$JQ" -Rrn "$DETAIL_JQ"'[inputs | fromjson?
                    | [.message.content[]? | select(.type? == "text") | .text]
                    | select(length > 0) | join("\n")]
                  | {last_assistant_message: (last // "")} | detail("done")' 2>/dev/null || true)
        fi
    fi
    printf '%s' "$out"
}

# Sets globals dkind/dtext for set_state: detail_for's answer, else $2 (the
# mode's kind) with empty text; empty text falls back to $3.
take_detail() {
    local out
    out=$(detail_for "$1")
    if [ -n "$out" ]; then
        dkind="${out%%$'\t'*}"; dtext="${out#*$'\t'}"
    else
        dkind="$2"; dtext=""
    fi
    [ -n "$dtext" ] || dtext="${3:-}"
}

# gate_hash < PAYLOAD: the hash naming what a gate asks: the WHOLE tool_input
# (@agent_detail shows one field of it, cut to 80), less what the tool call
# that answers it may add or drop: a question's answers, a command's
# description. Into GH; empty for no input. Three forks (the $( ), one jq, one
# sha256sum), on gates only.
GATE_JQ='.tool_input // empty
  | if type != "object" then . elif (.questions | type) == "array" then {questions}
    elif has("command") then del(.description) else . end'
gate_hash() {
    GH=""
    [ -n "$JQ" ] && [ -n "$1" ] || return 0
    if [ -x /sbin/sha256sum ]; then
        GH=$("$JQ" -cj "$GATE_JQ" 2>/dev/null <<<"$1" | /sbin/sha256sum 2>/dev/null || true)
    else
        GH=$("$JQ" -cj "$GATE_JQ" 2>/dev/null <<<"$1" | /usr/bin/shasum -a 256 2>/dev/null || true)
    fi
    GH="${GH:0:32}"
    [ "$GH" != e3b0c44298fc1c149afbf4c8996fb924 ] || GH=""   # of nothing
}
# prompt_mint WIN ASKER: queue (ss_add) the gate the caller is about to write
# (agent-core-lib.sh, PROMPT CORE).
prompt_mint() {
    local PA PP GH
    gate_hash "$payload"
    prompt_add "$1" "${2//./_}~${GH:--}"
    ss_add "${PA[@]}"
}
# gate_twin LIST KIND DETAIL (the window's @agent_prompt_open and detail): is Claude's permission Notification ($dtext, its tool's name
# or its whole message) the second half of the newest gate's
# PermissionRequest? Only soon after it was minted (Claude sends it ~6 s into
# a dialog; GATE_TWIN_MAX leaves a loaded Mac 4 s more) and only when it does
# not name something else: a sandbox dialog says "A sandboxed command needs
# network access", and has no PermissionRequest at all. Else it is a dialog
# of its own, and nobody can say it is that gate. No fork.
GATE_TWIN_MAX=10
gate_twin() {
    local e="${1# }" kind="$2" det="$3" tool now
    e="${e%% *}"
    case "$e" in ""|note~*) return 1 ;; esac
    printf -v now '%(%s)T' -1 2>/dev/null || now=$(now_epoch)
    [[ ${e##*@} =~ ^[0-9]{1,18}$ ]] && [ "$((now - ${e##*@}))" -le "$GATE_TWIN_MAX" ] || return 1
    tool="${det%% *}"
    [ "$kind" != ask ] || tool=AskUserQuestion
    case "$dtext" in
        # Claude's words for a dialog it does not name.
        # (2.1.357 dropped the "to use X" from the permission one.)
        ""|"Claude needs your input"|"Claude Code needs your input"|"Claude needs your permission to use"|"Claude needs your permission") return 0 ;;
        "Claude Code needs your approval for the plan") [ "$tool" = ExitPlanMode ]; return ;;
    esac
    # Its own name for a tool is not always the payload's.
    case "$tool:$dtext" in
        "$tool:$tool"|Edit:Update|Edit:Create|MultiEdit:Update|Write:Create|WebFetch:Fetch|"WebSearch:Web Search"|\
        "NotebookEdit:Edit Notebook"|mcp__*:*"(MCP)") return 0 ;;
    esac
    return 1
}
# gate_answered WIN ASKER LIST PAYLOAD: ASKER's tool call ended. If it is a
# gate on LIST (@agent_prompt_open as just read), that one is closed, and a
# lone one left is published. Found by its hash, the oldest when two are the
# same; an agent whose heartbeats name no input closes all of its asker's.
# The watcher's own raise (`w`: no input known) goes with any call of its
# asker.
# Into gate_left: LIST without what this call closed; gate_hit=1 if it closed one.
gate_answered() {
    local w="$1" who="${2//./_}" list="$3" re="" PP PD GH e
    local -a es
    gate_left="$list"; gate_hit=0
    [[ $list == *" $who~"* ]] || return 0
    case "$agent" in
        claude|codex)
            gate_hash "$4"
            if [ -n "$GH" ] && [[ $list == *" $who~$GH."* ]]; then
                re="${list##* $who~$GH.}"          # the oldest is the last
                re="$who~$GH[.]${re%%[!0-9a-f]*}[^ ]*"
            elif [[ $list == *" $who~w"* ]]; then
                re="$who~w[^ ]*"
            fi ;;
        *) re="$who~[^ ]*" ;;
    esac
    [ -n "$re" ] || return 0
    gate_left=""; gate_hit=1
    read -r -a es <<<"$list" || true
    for e in ${es[@]+"${es[@]}"}; do
        [[ $e =~ ^$re$ ]] || gate_left+=" $e"
    done
    prompt_drop "$w" "$re"
    tmux "${PD[@]}" 2>/dev/null || true
}
# claude_status WIN: into CS what Claude's own session file says of the window
# (busy | idle | shell | waiting: a dialog is up), as agent-status reads it;
# "" when unknown. ~15 ms; given up after 1 s (its own tmux timeout is 5), so a
# stuck tmux never holds a hook on it. No `timeout` command: macOS has none.
# Given up, it is killed: a read that timed out returns over 128, and $! is
# the substitution's own process (exec) in bash 5; an older bash leaves it to
# its own timeout.
claude_status() {
    local rc=0
    CS=""
    IFS= read -r -t 1 CS < <(exec "${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}" get "$1" --field harness_record.status </dev/null 2>/dev/null) || rc=$?
    if [ "$rc" -gt 128 ] && [ "${BASH_VERSINFO[0]}" -ge 5 ]; then kill "$!" 2>/dev/null || true; fi
}
# gate_age ENTRY: into GA the seconds since that @agent_prompt_open entry was
# minted; 0 for one that names no time.
gate_age() {
    GA=0
    [[ ${1##*@} =~ ^[0-9]{1,18}$ ]] || return 0
    GA=$(( $(now_epoch) - 10#${1##*@} ))
}
# seen_gate_up WIN ASKER LIST: ASKER's tool call ended on a window whose gate
# Mack has looked at (idle + @agent_pending); LIST is @agent_prompt_open before
# it, gate_left/gate_hit what gate_answered made of it. Is a dialog still up?
#   CLAUDE. ANOTHER agent's gate still listed is up: this call says nothing
# about it (the watcher takes one off within two ticks of its dialog going with
# no hook: No, Esc). For SLOT_PENDING_TTL s, that is: the watcher may not find
# this Claude's status, so past that only a `waiting` holds. The asker's OWN gate that this call did not close is
# either still up beside it (parallel tool calls) or over with nothing to
# match: denied and the turn goes on, or allowed with its input changed on the
# way. So is a `note~` entry, which names no asker, and a gate no longer
# listed. Those are for Claude's own status: `waiting` is a dialog; anything
# else, unknown too, is not, and the asker's gates are closed (ss_add: in the
# caller's `running` write). Its status can lag a new dialog, whose hooks run
# first, so a gate under GATE_YOUNG s old is up whatever it says. Not asked
# when this call closed the last gate: its answer is proof enough.
#   THE OTHERS: nothing takes a denied gate off their list, so an old one
# proves nothing: the ASKER GATE's rule instead, only the newest gate's asker.
GATE_YOUNG=3
seen_gate_up() {
    local who="${2//./_}" e mine=0 CS GA PP PD
    local -a es
    if [ "$agent" != claude ]; then
        e="${3# }"; e="${e%% *}"
        case "$e" in ""|note~*|"$who"~*) return 1 ;; esac
        return 0
    fi
    read -r -a es <<<"$gate_left" || true
    for e in ${es[@]+"${es[@]}"}; do
        case "$e" in
            note~*) ;;
            "$who"~*)
                mine=1
                gate_age "$e"
                [ "$GA" -ge "$GATE_YOUNG" ] || return 0 ;;
            *)
                gate_age "$e"
                [ "$GA" -ge "$SLOT_PENDING_TTL" ] || return 0 ;;
        esac
    done
    [ "$gate_hit" = 0 ] || [ -n "$gate_left" ] || return 1
    claude_status "$1"
    [ "$CS" != waiting ] || return 0
    if [ "$mine" = 1 ]; then
        prompt_drop "$1" "$who~[^ ]*"
        ss_add "${PD[@]}"
    fi
    return 1
}
# seen_sub_gate WIN: is a SUBAGENT's gate up on this idle window, Mack having
# looked at it (idle + @agent_pending)? The seen half of the ASKER GATE for the
# main agent's Stop and for a turn he did not start, which must not end it.
# Claude only (a denied gate stays on the others' lists). One tmux read; the
# status only with such a gate listed: a denied one not yet taken off is over,
# and with the status unknown so is one past SLOT_PENDING_TTL s.
seen_sub_gate() {
    local row pend open e sub=0 CS GA
    local -a es
    [ "$agent" = claude ] || return 1
    row=$(tmux display-message -p -t "$1" "#{@agent_pending}${US}#{@agent_prompt_open}" 2>/dev/null || true)
    pend="${row%%"$US"*}"; open="${row#*"$US"}"
    slot_pending_fresh "$pend" || return 1
    read -r -a es <<<"$open" || true
    for e in ${es[@]+"${es[@]}"}; do
        case "$e" in
            main~*|note~*) ;;
            *)
                gate_age "$e"
                if [ "$GA" -lt "$SLOT_PENDING_TTL" ]; then sub=2; elif [ "$sub" = 0 ]; then sub=1; fi ;;
        esac
    done
    [ "$sub" != 0 ] || return 1
    claude_status "$1"
    case "$CS" in
        waiting) return 0 ;;
        "") [ "$sub" = 2 ] ;;
        *) return 1 ;;
    esac
}

# ------------------------------------------------------------ entry modes

# Focus hook: attention discharged for the window the user just selected.
# The after-select-window hook passes the selected #{window_id} as $2 —
# an untargeted display-message resolves to the most-recently-active
# CLIENT, which can be a different one when several clients are attached.
if [ "$mode" = "clear-current" ]; then
    win="${2:-}"
    if [ -z "$win" ]; then
        win=$(tmux display-message -p '#{window_id}' 2>/dev/null || true)
    fi
    [ -n "$win" ] || exit 0
    cc_state=$(window_state "$win")
    # ASKS WHILE WORK IS OUT's one read (see below), taken before the prior's
    # seen_at stamp next, which would otherwise read as this ask seen.
    cc_ab=""; cc_dk=""; cc_id=""; cc_wf=""; cc_bo=""; cc_as=""; cc_dt=""; cc_rest=""
    case "$cc_state" in
        needs-*) cc_rest=$(tmux display-message -p -t "$win" "#{@agent_ask_bg}${US}#{@agent_detail_kind}${US}#{@agent_ask_id}${US}#{@agent_workflow}${US}#{@agent_bg_owner}${US}#{@agent_ask_seen}${US}#{@agent_detail}" 2>/dev/null || true) ;;
    esac
    if [[ $cc_rest == *"$US"*"$US"*"$US"*"$US"*"$US"*"$US"* ]]; then
        IFS="$US" read -r cc_ab cc_dk cc_id cc_wf cc_bo cc_as cc_dt <<<"$cc_rest" || true
    fi
    # AGENT-ORIGINATED TURNS: while an agent-started turn runs, the window
    # holds the attention state it had before (@agent_prior_state) for a quiet
    # finish to restore. Mack has now looked at the window, so that state is
    # seen: downgrade a saved done/needs-input/failed to idle (stamped seen),
    # or the quiet restore would re-tint something he already looked at. One
    # extra read, only for a window that is mid-turn or idle (prior is never
    # set otherwise).
    # A `paused` window can hold one too (kept across the pause for after the
    # resume); `paused` itself is never discharged by a look.
    case "$cc_state" in
        running|idle|paused|needs-*)
            case "$(tmux show-options -wqv -t "$win" @agent_prior_state 2>/dev/null || true)" in
                done|needs-input|failed)
                    tmux set-option -w -t "$win" @agent_prior_state idle \; \
                         set-option -w -t "$win" @agent_seen_at "$(now_epoch)" 2>/dev/null || true
                    ;;
            esac ;;
    esac
    # ASKS WHILE WORK IS OUT (see its section, A LOOK): a raised ask
    # (@agent_ask_bg, any non-empty value) is seen now, which ends it. The
    # line is a -F copy, tmux-side: only a window id and epochs reach tmux's
    # parser. No @agent_pending: its turn is over, or already running.
    # agent-ask's own (@agent_ask_id) is only marked, once per ask.
    # (One read, above, before the prior's own seen_at stamp.)
    if [ -n "$cc_ab" ]; then
        if [ -n "$cc_id" ]; then
            [ "$cc_as" != "$cc_dt" ] || exit 0
            tmux if-shell -F -t "$win" '#{&&:#{==:#{@agent_state},needs-input},#{!=:#{@agent_ask_id},}}' \
                "set-option -w -t $win -F @agent_ask_seen '#{@agent_detail}' ; set-option -w -t $win @agent_seen_at $(now_epoch)" 2>/dev/null || true
            notify_state
            exit 0
        fi
        cc_to=idle; cc_cmd=""
        [ "$cc_dk" != ask ] || cc_cmd="set-option -w -t $win -F @agent_ask_seen '#{@agent_detail}' ; set-option -w -t $win @agent_ask_open 1 ; "
        # Work out: the gear, or the Stop's own hold (the gear is the
        # watcher's, a tick behind). Neither: a woken turn may still be
        # running over the ask, which only agent-status can tell.
        if [ -n "$cc_wf$cc_bo" ] \
           || [ "$("${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}" get "$win" --field turn.open 2>/dev/null || true)" = 1 ]; then
            cc_to=running; cc_cmd+="set-option -uw -t $win @agent_detail_kind ; "
        fi
        # Not set_state: his prompt or a permission gate may land during that
        # question, and neither may be written over. Guarded in tmux, on the
        # ask still being up (the watcher's cas_write, the same list).
        cc_now=$(now_epoch)
        tmux if-shell -F -t "$win" '#{&&:#{==:#{@agent_state},needs-input},#{&&:#{!=:#{@agent_ask_bg},},#{==:#{@agent_ask_id},}}}' \
            "${cc_cmd}set-option -w -t $win @agent_state $cc_to ; set-option -w -t $win @agent_since '$cc_now $cc_to' ; set-option -w -t $win @agent_seen_at $cc_now ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_ask_bg" 2>/dev/null || true
        notify_state
        tmux refresh-client -S 2>/dev/null || true
        exit 0
    fi
    case "$cc_state" in
        needs-*)
            # The user came to answer the prompt. Discharge the tint, but
            # stamp @agent_pending so the next heartbeat can restore
            # `running` once the answered turn resumes — the discharge
            # happens BEFORE any post-answer heartbeat, so heartbeat's own
            # needs-input re-arm can never fire in this flow. The stamp rides
            # in set_state's own command (pend_op): idle + pending keeps the
            # window's agent slot (for up to 600 s, see SLOT CORE), and must
            # never be seen half-written.
            #   Answered already (approved from elsewhere, its tool still
            # running: agent-status sees Claude busy again): it is `running`,
            # and a pending stamp would put it back in NEEDS YOU.
            if [ "$("${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}" get "$win" --field show 2>/dev/null || true)" = working ]; then
                cc_now=$(now_epoch)
                tmux if-shell -F -t "$win" '#{&&:#{==:#{@agent_state},needs-input},#{==:#{@agent_ask_bg},}}' \
                    "set-option -w -t $win @agent_state running ; set-option -w -t $win @agent_since '$cc_now running' ; set-option -w -t $win @agent_seen_at $cc_now ; set-option -uw -t $win @agent_ask_from ; set-option -uw -t $win @agent_detail_kind" 2>/dev/null || true
                notify_state
                exit 0
            fi
            pend_op=set; seen_op=1
            set_state "$win" idle
            [ "$ss_wrote" = 1 ] || tmux set-option -w -t "$win" @agent_pending "$(now_epoch)" 2>/dev/null || true
            ;;
        # A seen FAILED gets no pending: a dead turn never resumes (no
        # heartbeat follows it; a new prompt sets running by itself), and the
        # stamp would only hold the window's agent slot for nothing.
        failed|done) seen_op=1; set_state "$win" idle ;;
    esac
    exit 0
fi

# Detached condenser (spawned by compose_summary): distill the raw title to
# its 2-4 identifying words with a one-shot copilot/haiku call, cache it,
# update the tab. argv: condense <window_id> <project> <raw-title> <prev> <kind>.
# <kind> retitle (argv 6): <raw-title> is the brief (the conversation in
# short, agent-topic-drift.awk's brief()) and <prev> the label on screen when
# it fired, "" for none worth keeping. The model JUDGES: the label back
# unchanged unless the big thing the tab is for has been replaced. Cached
# under the composed input, so it is one call per trigger.
# <kind> custom (argv 6): a /rename title, shown verbatim when it fits the
# title budget (no model call), else shortened to fit it. Every new label is
# held to the budget (TITLE_BUDGET, 32) and to TITLE_WORDS, in the
# prompt and in valid_short. Never invoked by hooks directly, so a slow/failed model
# call only delays the title swap.
if [ "$mode" = "title-budget" ]; then
    title_budget; echo
    exit 0
fi

if [ "$mode" = "condense" ] || [ "$mode" = "condense-locked" ]; then
    win="${2:-}"; proj="${3:-}"; raw="${4:-}"; prev="${5:-}"; kind="${6:-}"
    { [ -n "$win" ] && [ -n "$raw" ]; } || exit 0
    [ "$kind" = retitle ] || prev=""
    kin="$raw"   # = compose_summary's
    [ "$kind" != retitle ] || kin="retitle"$'\n'"$prev"$'\n'"$raw"
    [ "$kind" != custom ] || kin="custom"$'\n'"$raw"
    [ "$kind" != task ] || kin="task"$'\n'"$raw"
    key=$(title_key "$kin")
    if [ "$mode" = "condense" ]; then
        # A mkdir lock survives SIGKILL and then rejects this title forever.
        # Keep the advisory-lock inode permanently; the kernel releases its
        # lock when the worker exits, even if no shell trap can run. The new
        # suffix also bypasses orphaned legacy .lock directories safely.
        exec python3 - "${TMPDIR:-/tmp}/agent-tab-condense.$key.flock" "$0" "$win" "$proj" "$raw" "$prev" "$kind" <<'PYLOCK'
import fcntl
import os
import sys

fd = os.open(sys.argv[1], os.O_CREAT | os.O_RDWR, 0o600)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit(0)
os.set_inheritable(fd, True)
os.execvp("bash", ["bash", sys.argv[2], "condense-locked"] + sys.argv[3:])
PYLOCK
    fi
    # Each worker owns its stderr file. A killed worker may leave diagnostics,
    # but no stale directory can block the next attempt.
    WORK=$(mktemp -d "${TMPDIR:-/tmp}/agent-tab-condense.$key.XXXXXX") || exit 0
    trap 'rm -rf "$WORK" 2>/dev/null' EXIT
    trap 'exit 0' INT TERM
    # SUMMARY KEY (compose_summary): paint only while the window still wants
    # this condense. One show-options, in the detached worker only.
    paint() {
        [ "$(tmux show-options -wqv -t "$win" @agent_summary_key 2>/dev/null || true)" = "$key" ] || return 0
        set_summary "$win" "${proj:+$proj/}$1" 1
    }

    short=$(cached_short_key "$key")
    if [ -z "$short" ]; then
        # Back off if a recent attempt for this title failed, so a persistent
        # copilot error (not logged in, out of credit) isn't re-run every turn.
        negative_fresh "$key" && exit 0
        budget=$(title_budget)
        raw="${raw% || Judged by hand at *}"      # (only there for the key)

        if [ "$kind" = custom ] || [ "$kind" = task ]; then
            disp="$raw"
            [ "$kind" != custom ] || disp=$(custom_words "$raw")
            if [ "${#disp}" -le "$budget" ]; then
                # It fits: the user's (or the parent agent's) own words, no model call.
                cache_put "$key" "$disp"
                paint "$disp"
                exit 0
            fi
        fi

        # gtimeout is coreutils' name when /usr/bin/timeout is absent (macOS).
        TO=$(command -v timeout || command -v gtimeout || true)
        if [ "$kind" = custom ]; then
            PROMPT="The user named this coding session: $disp
Shorten it to a tab label of at most $budget characters (1-$TITLE_WORDS words) that keeps its meaning and its most distinctive words. Output 3 options, best first, one per line, each at most $budget characters including spaces - count them, a longer one is thrown away. No numbering, punctuation, quotes, or explanation."
        elif [ "$kind" = task ]; then
            PROMPT="An AI coding agent was given this job: $raw
Name that job in a tab label of at most $budget characters (2-$TITLE_WORDS words), built from the MOST SPECIFIC, distinctive words of that description: the concrete subject, target, feature, file, or tech. Use its own words or plain short forms of them; never add a name, acronym, or product it does not mention. DROP generic filler (task, work, session, various, stuff, changes, update, improve). Output 3 options, best first, one per line, each at most $budget characters including spaces - count them, a longer one is thrown away. No numbering, punctuation, quotes, or explanation."
        else
            # A SIGN ON A DOOR. Someone finds a tab among many by its label, so
            # it names the one big thing the tab is for and stays put; the step
            # it is on is in the sidebar's second line. Tuned 2026-12-31 on
            # replayed conversations (docs/agent-tab-indicator.md, "Renames and
            # topic drift").
            form="FOR: <what the tab is for, in one phrase>
and then "
            if [ "$kind" = retitle ]; then facts="${raw// || /$'\n'}"; else facts="First message or title: $raw"; fi
            PROMPT="Someone runs many AI agent tabs side by side and finds each one by its label. The label names the BIG THING the tab is for, like a sign on a door: \"invoice export\", \"payroll iPad app\", \"Lisbon trip\", \"kitchen remodel\". It is broad enough to hold the whole conversation, and narrow enough to tell the tab from one on a neighbouring part of the same project. It never names the step, bug, question, request or feature being handled this minute.

Folder (shown before the label, so do not repeat it; a label that only says the folder again says nothing): ${proj:-none}
$facts
"
            # A PINNED TAB is one Mack keeps: "pinned because they are some big
            # thing". (Read here, not in the key: pinning asks nothing new.)
            pinned=""
            [ -z "$(tmux show-options -wqv -t "$win" @agent_pinned 2>/dev/null || true)" ] || pinned="
The user pinned this tab: they keep it for something large and long-running, such as a role they hold, a job search, a term's classes, a trip or a whole product. Name that whole thing. A single email, draft, form, quote, person, company, address or event handled in it is not it, even when the latest messages are all about that, and a label that names one has to change.
"
            PROMPT+="$pinned"
            if [ -n "$prev" ]; then
                PROMPT+="Current tab label: $prev

"
                # A label from a larger budget can't be kept as it is.
                if [ "${#prev}" -le "$budget" ]; then
                    PROMPT+="First say in one phrase what the tab is for as a whole, from its start to now: the first message and the jobs count as much as the latest messages. Then compare the label with that phrase.
KEEP the label when it names that thing, even if you could word it better: people find the tab by it, so a change costs them. More features, bugs, reviews, releases, follow-ups, questions, errands and side requests under the same big thing are no reason to change it, and neither is one message about something else.
CHANGE it when it does not name that thing: the tab has moved on to a different subject (a whole new job, or most of the latest messages), or the label names only one step or detail of it, or it is so broad or vague that someone who knows this work would not know which tab it is. If it is said above to be a first guess, also change it when a clearly better name exists. If it is said above that the user gave it himself, change it only for a plainly different subject.

"
                    form="FOR: <the phrase>
VERDICT: KEEP or CHANGE
and then, only after CHANGE, new labels: "
                else
                    PROMPT+="If that still names the big thing, shorten it to at most $budget characters, keeping its most distinctive words. Otherwise give it new labels.

"
                fi
            else
                PROMPT+="
Give the tab its label.

"
            fi
            PROMPT+="A label is 2-$TITLE_WORDS words (one only for a name that says it all) and at most $budget characters, uses words from the text above (never a name it does not mention), keeps real names, is the name the user once gave the tab if one is said above and still fits the whole, says the subject rather than the activity, and is still true if the tab goes on with this for a week.

Answer with exactly this, no explanation:
${form}3 options, best first, one per line, each at most $budget characters including spaces - count them, a longer one is thrown away. No numbering, punctuation or quotes."
        fi
        # ai-exec runs copilot -> codex -> claude (CONDENSE_ORDER) and exits 0
        # if any of them answered; the answer is in -o. The codex flags pass
        # through verbatim (as closed-tabs.sh's): --ephemeral keeps it out of
        # codex's thread history, --ignore-user-config skips MCP servers and
        # notify, hooks off so the call never shows up as an agent in a tab or
        # the notch. ai-exec runs the claude/copilot legs with no user settings
        # and CUA_NOTCH_IGNORE=1 for the same reason. Every leg runs in the
        # empty $WORK, read-only; the prompt goes in on stdin. Capture the exit
        # code explicitly: `|| true` would accept a failed chain.
        aiexec=$(ai_exec_bin)
        # ask: one model call for $PROMPT, the answer into $out.
        ask() {
            out=""
            rm -f "$WORK/out"
            [ -n "$aiexec" ] && printf '%s' "$PROMPT" | (
                cd "$WORK" || exit 1
                unset TMUX TMUX_PANE
                AI_EXEC_ORDER="$CONDENSE_ORDER" exec ${TO:+"$TO" "$CONDENSE_TIMEOUT"} \
                    "$aiexec" exec -m "$CONDENSE_CODEX_MODEL" -c model_reasoning_effort=low \
                    --ephemeral --skip-git-repo-check --ignore-user-config --ignore-rules \
                    --disable hooks -s read-only -o "$WORK/out" \
                    --claude-model "$CONDENSE_CLAUDE_MODEL" --copilot-model "$CONDENSE_MODEL" -
            ) >/dev/null 2>&1 && [ -s "$WORK/out" ] || return 1
            out=$(cat "$WORK/out")
        }
        # says_folder LABEL: it only repeats the folder name in front of it.
        says_folder() {
            local a="${1//[^[:alnum:]]/}" b="${proj//[^[:alnum:]]/}"
            [ "${a,,}" = "${b,,}" ]
        }
        # answer: the label $out gives, into $short ("" for none that will do).
        # `|| true` on every grep: with set -e + pipefail an answer that is
        # empty or only newlines makes grep exit 1 and kills the script before
        # the negative cache entry below is written, so nothing throttles the
        # next attempt and the condenser respawns in a loop (silently: the
        # child is detached to /dev/null).
        answer() {
            local line verdict keepable=""
            short=""
            [ -z "$prev" ] || [ "${#prev}" -gt "$budget" ] || keepable=1
            # (A label named from its content opens with FOR: / VERDICT: lines.)
            verdict=$(printf '%s\n' "$out" | grep -m1 -iE '^[[:space:]*]*VERDICT:' || true)
            out=$(printf '%s\n' "$out" | grep -viE '^[[:space:]*]*(FOR|VERDICT):' || true)
            line=$(printf '%s' "$out" | grep -m1 . | sanitize_summary || true)
            line="${line%.}"
            if [ -n "$keepable" ] && { [[ ${verdict^^} == *KEEP* ]] || [ "${line,,}" = "${prev,,}" ]; }; then
                # Keep the label exactly, even one valid_short would refuse
                # as a new answer (a 5-word /rename).
                short="$prev"
                return 0
            fi
            # The first option that is a label and fits WHOLE: a cut label
            # loses the word that said what it was about.
            while IFS= read -r line; do
                [[ ! $line =~ ^([-*•]|[0-9]{1,2}[.\)])[[:space:]]+(.*)$ ]] || line="${BASH_REMATCH[2]}"
                if valid_short "$line" "$budget" && grounded "$line" "$prev $proj $raw" && ! says_folder "$line"; then
                    short="$line"
                    break
                fi
            done < <(printf '%s\n' "$out" | grep . | head -6 | sanitize_lines || true)
            # None does: the first one's words that fit.
            if [ -z "$short" ]; then
                short=$(printf '%s\n' "$out" | grep -m1 . | sanitize_summary | cut -d" " -f1-"$TITLE_WORDS" || true)
                short=$(fit_words "$short" "$budget")
                valid_short "$short" "$budget" || short=""
                [ -z "$short" ] || grounded "$short" "$prev $proj $raw" || short=""
                [ -z "$short" ] || ! says_folder "$short" || short=""
            fi
            if [ -n "$keepable" ] && [ -n "$short" ] && reworded "$prev" "$short" ${guess:+half}; then short="$prev"; fi
        }
        # A SETTLED label (no longer the first guess) takes a second look
        # before it goes, at the two names themselves: the judge alone swapped
        # "phone battery" for "mobile battery life" on two votes out of two.
        # Anything but MISLEADS (no answer too) keeps it. The likeliest
        # verdict costs one call, a change two.
        settled=""; guess=""
        [[ $raw != *"$FIRST_GUESS"* ]] || guess=1
        [ -z "$prev" ] || [ "${#prev}" -gt "$budget" ] || [ -n "$guess" ] || settled=1
        short=""
        ! ask || answer
        if [ -n "$settled" ] && [ -n "$short" ] && [ "$short" != "$prev" ]; then
            PROMPT="Someone runs many AI agent tabs side by side and finds each one by its label. This is one of them:
${raw// || /$'\n'}
$pinned
It has been labelled \"$prev\" for a while, and the user knows it by that. \"$short\" is proposed instead.
Answer LEADS when the user, thinking of what this tab is for as a whole, would still find it under \"$prev\": also when \"$short\" is worded better, more exact or more complete.
Answer MISLEADS when \"$prev\" names a different subject than what the tab is now for, or only one step, errand, person or item within it.
Answer with that one word."
            ask || out=""
            [[ ${out^^} =~ ^[^A-Z]*MISLEADS ]] || short="$prev"
        fi

        if [ -n "$short" ]; then
            cache_put "$key" "$short"
        else
            cache_put "$key" ""   # negative entry → NEG_TTL backoff
            exit 0
        fi
    fi
    [ -n "$short" ] || exit 0
    paint "$short"
    exit 0
fi

# Everything below is an agent hook: resolve the agent's window from the
# pane the hook inherited. No TMUX_PANE = the hook has no pane identity
# (a ChatGPT-app codex thread, a background worker with a scrubbed env).
# The old fallback resolved an untargeted display-message to the *currently
# active* window, which painted a foreign agent's state and title onto
# whatever tab the user happened to be looking at. No pane, no tab.
pane="${TMUX_PANE:-}"
[ -n "$pane" ] || exit 0
win=$(tmux display-message -p -t "$pane" '#{window_id}' 2>/dev/null || true)
[ -n "$win" ] || exit 0

# AGY'S PreInvocation runs before EVERY model call and agy's loop waits on
# it: on a window already running (every call of a turn but its first) it
# is a no-op (COPILOT AND AGY), decided here with one show-options, before
# the ps walks and jq. The small payload is read in-process so agy never
# writes into a closed pipe. EXCEPT on a window a Stop holds `running` for
# background tasks (fullyIdle false: its `done` detail kept): there the next
# PreInvocation starts a NEW turn (Mack's prompt, or agy waking on a
# finished task) and takes the full running mode - its origin, @thread_at,
# @agent_turn_start and a `run` detail, so the watcher's drain release can
# never idle it. One more show-options, only on a running window.
agy_fast_exit() {
    [ "$(window_state "$win")" = running ] || return 1
    [ "$(tmux show-options -wqv -t "$win" @agent_detail_kind 2>/dev/null || true)" != done ]
}
if [ "$agent" = agy ] && [ "$mode" = running ] && agy_fast_exit; then
    IFS= read -r -d '' _ || true
    exit 0
fi

if [ "$agent" = codex ]; then
    # Ownership may have changed since resolve (or while a detached title
    # condenser was working). Never let an old hook reclaim the window.
    # owner_current is this hook's own resolve (OWNER_MEMO), not a second one.
    owner_current || exit 0
    previous_sid=$(tmux show-options -wqv -t "$win" @agent_session_id 2>/dev/null || true)
    # AGENT SLEEP: a sleeping codex tab woken by `codex resume <thread>` is
    # the SAME thread back (the marker's sid) under a new frontend: no
    # session switch, whatever @agent_session_id says (its old owner binding
    # may be gone with the old frontend). Its title, links and detail stay;
    # the idle mode below unsets the marker.
    if [ "$previous_sid" != "$AGENT_TAB_OWNER_SESSION" ]; then
        cx_asleep=$(tmux show-options -wqv -t "$win" @agent_asleep 2>/dev/null || true)
        cx_asleep_sid=""
        [ -z "$cx_asleep" ] || read -r _ _ cx_asleep_sid _ <<<"$cx_asleep"
        if [ -z "$cx_asleep_sid" ] || [ "$cx_asleep_sid" != "$AGENT_TAB_OWNER_SESSION" ]; then
            clear_state "$win"
        fi
    fi
    tmux set-option -w -t "$win" @agent_session_id "$AGENT_TAB_OWNER_SESSION" \; \
         set-option -w -t "$win" @agent_owner_token "$AGENT_TAB_OWNER_TOKEN" 2>/dev/null || exit 0
fi

# Claude-in-Claude (see A FOREIGN AGENT'S TOOL SHELL above): a `claude -p`
# run from another Claude's Bash tool carries no codex marker, so ask the
# process tree. nested_agent: walking up from this hook, is there an agent
# (claude/codex/opencode/grok, or a native claude's version-number comm, as the
# watcher's AGENT_PAT) ABOVE a non-agent that is itself above the hook's own
# agent? That is agent -> tool shell -> agent: this hook's claude was started
# by another agent, whose tab TMUX_PANE names. An agent's direct agent parent
# (no shell between) is not a nesting. One single-pid ps per ancestor (four or
# five, ~4 ms each), never the whole process table: listing and parsing 2,300
# processes was ~125 ms of the ~280 ms between Mack's Enter and the tab
# reading "working" (2026-12-22). On the lifecycle events only:
# the heartbeat (every tool call) skips it - from a nested claude it is inert
# anyway, since the parent's window is running while its tool runs. Any ps
# failure reads as not nested (the old behavior).
# Copilot CLI (comm `copilot`; its restart supervisor and the CLI under it
# are both `copilot`, agent over agent, no nesting) and agy are agents too.
# NA_SELF: the first agent pid the walk met (the hook's own agent), for
# HEADLESS COPILOT/AGY below.
NA_SELF=""
nested_agent() {
    local row ppid comm p seen=0 gap=0 n=0
    p="$PPID"
    while [ -n "$p" ] && [ "$p" -gt 1 ] 2>/dev/null && [ "$n" -lt 64 ]; do
        n=$((n + 1))
        row=$(ps -o ppid=,comm= -p "$p" 2>/dev/null) || return 1
        read -r ppid comm <<<"$row" || true
        comm="${comm##*/}"
        if [[ $comm =~ ^(claude|codex|opencode|copilot|agy|grok(-(macos|linux|windows)-[a-z0-9_]+)?|[0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
            [ "$gap" = 1 ] && return 0
            [ "$seen" = 1 ] || NA_SELF="$p"
            seen=1
        elif [ "$seen" = 1 ]; then
            gap=1
        fi
        p="$ppid"
    done
    return 1
}
# Grok's comm is `grok` (a launch through its real path: grok-macos-aarch64;
# never its `agent` symlink, too generic), and a grok run from another
# agent's tool shell is the same nesting.
case "$agent" in
    claude|grok|copilot|agy)
        if [ "$mode" != heartbeat ] && nested_agent; then
            exit 0
        fi ;;
esac
# HEADLESS COPILOT/AGY. `copilot -p "..."` and `agy -p "..."` fire every
# lifecycle hook a TUI does (SessionStart, the prompt, Stop, and for copilot
# a SessionEnd per turn), from whatever pane they were typed in: a shell tab
# would flash an agent's states. The hook's own agent (NA_SELF, its comm the
# hook's kind) must look like a TUI: a controlling tty (ai-exec's setsid'd
# legs have none) and no headless flag (-p/--prompt, agy's --print too, a
# value glued on or not). One more single-pid ps, lifecycle events only. No
# agent found above the hook (a hook run by hand, a ps failure): left as is.
if [ "$mode" != heartbeat ] && [ -n "$NA_SELF" ]; then
    case "$agent" in
        copilot|agy)
            hl_tty=""; hl_comm=""
            read -r hl_tty hl_comm <<<"$(ps -ww -o tty=,comm= -p "$NA_SELF" 2>/dev/null || true)" || true
            if [ "${hl_comm##*/}" = "$agent" ]; then
                case "$hl_tty" in ''|'??'|'?') exit 0 ;; esac
                hl_args=$(ps -ww -o args= -p "$NA_SELF" 2>/dev/null || true)
                hl_av=()
                read -r -a hl_av <<<"$hl_args" || true
                # Flags only, up to the first positional word (ps lost the
                # quoting: what follows may be prompt text, `-p` included).
                # An option that takes a value skips it; -i (an initial
                # prompt, then the TUI) ends the scan as a TUI.
                hl_i=1
                while [ "$hl_i" -lt "${#hl_av[@]}" ]; do
                    hl_w="${hl_av[hl_i]}"
                    case "$hl_w" in
                        --) break ;;
                        -i|-i=*|--interactive|--interactive=*|-prompt-interactive|-prompt-interactive=*|--prompt-interactive|--prompt-interactive=*)
                            break ;;
                        -p|-p=*|--prompt|--prompt=*|-print|-print=*|--print|--print=*|-prompt|-prompt=*) exit 0 ;;
                        -*=*) hl_i=$((hl_i + 1)) ;;
                        --model|--reasoning-effort|--context|--auto-tier|--agent|-n|--name|--session-id|-C|--log-dir|--extension-sdk-path|--log-level|--stream|--output-format|--add-dir|--allow-tool|--deny-tool|--available-tools|--excluded-tools|--additional-mcp-config|--config-dir|-model|-agent|-add-dir|-conversation|--conversation|-effort|--effort|-input-format|--input-format|-json-schema|--json-schema|-log-file|--log-file|-mode|--mode|-output-format|-print-timeout|--print-timeout|-project|--project|-settings|--settings)
                            hl_i=$((hl_i + 2)) ;;
                        # copilot's -p with its value glued on (clap: -pTEXT);
                        # agy's Go flags have no such form.
                        -p*) [ "$agent" != copilot ] || exit 0; hl_i=$((hl_i + 1)) ;;
                        -*) hl_i=$((hl_i + 1)) ;;
                        *) break ;;
                    esac
                done
            fi ;;
    esac
fi

# Claude heartbeat is the hot path (every tool call): don't wait on stdin — the
# payload includes tool_response, which can be megabytes. A backgrounded
# drain consumes the pipe so the writer never sees EPIPE (codex's tolerance
# for a hook that abandons its stdin is undocumented), without blocking us.
# Only re-arm running from running/needs-input — a late PostToolUse landing
# after Stop's `done` must NOT resurrect a finished tab (one whose stop was
# blocked is not finished: A BLOCKED STOP below). Codex reads its
# payload earlier to validate session ownership and reject subagents.
# The drain's `<&0` is load-bearing: without job control, bash points an
# async command's stdin at /dev/null unless it names one itself, so the bare
# `( cat & )` that stood here until 2026-10-21 drained nothing at all (the
# writer got its EPIPE after all; Claude shrugs it off).
#
# ASKER GATE (2026-10-21). PostToolUse fires for EVERY agent in the session,
# subagents included, and this branch exits before the subagent guard below
# ever sees the payload. So a background subagent's tool calls re-armed
# `running` over the main agent's open AskUserQuestion (live: window @15
# went needs-input/ask at 09:37, `running` at 09:37:55 with @agent_workflow
# set and the question still on screen; the tab and sidebar said "working" -
# CuaNotch too, but via its own hook, which this does not reach). The fix
# is bounded to needs-input, the rare state: there the
# heartbeat peeks at the payload and re-arms only for the agent that asked
# (@agent_ask_from, written by needs-approval: the PermissionRequest's
# agent_id, or "main"). The asker's own next tool call is the gate
# answering - an approved tool's PostToolUse, or AskUserQuestion's own.
# A subagent's gate is NOT re-armed by the main agent either: a background
# subagent can sit on its prompt while main keeps working (nor ended by
# main's Stop: see done). A gate with NO recorded asker (raised by the
# Notification alone, or yellow since before this) keeps the old rule - any
# tool call re-arms - since a gate nobody can end would stand yellow until
# the next prompt; CuaNotch's hook (0083845) rules the same way.
#   WHO: Claude Code builds every hook payload as {...base, hook_event_name,
# tool_name, tool_input, tool_response, ...} (2.1.306's wu(): session_id,
# transcript_path, cwd, scratchpad_dir, prompt_id, permission_mode,
# agent_id, agent_type, effort), and JSON.stringify keeps that insertion
# order, so a subagent's top-level agent_id sits in the first few hundred
# bytes, BEFORE "hook_event_name" and long before the megabytes of
# tool_response. jq can't parse a truncated document, so: `head -c 8192`,
# keep what precedes the first "hook_event_name", and match the key there.
# Cutting at hook_event_name is what makes the match the top-level key: a
# tool_input or tool_response OBJECT with its own "agent_id" key (an MCP
# tool's argument, say) comes after it; inside a JSON string every quote
# is escaped (\"agent_id\"), which the pattern can't match anyway. No
# agent_id = the main agent. Codex rejects subagent payloads up top and
# OpenCode sends none, so both are always "main" and behave as before.
# The payload is read only when the window is needs-input with an asker,
# failed, or (claude) done/idle. Ending a held gate, and consuming a fresh
# @agent_pending, add one show-options (HELD DETAIL).
#   FAILED IS MAIN'S (2026-10-22). A StopFailure (529) kills the MAIN turn;
# background subagents keep working, and their PostToolUse (and
# PostToolUseFailure, wired to heartbeat) re-armed `running` over the red
# within seconds, so the failure was never seen - the same clobbering the
# asker gate stops for needs-input. So `failed` re-arms only for a main-agent
# tool call (same 8 KB peek); a new prompt or the wake-up turn clears it as
# before.
#   A running window is left alone without a set_state: nothing would be
# written, and the hot path skips even the call's state re-read.
#   GROK names a subagent by subagentType (no agent_id), and its key order is
# not Claude's, so the 8 KB cut proves nothing there: a grok payload is
# parsed whole (GROK_SUB_JQ), on these two rare states only.
GROK_SUB_JQ='.subagentType // "" | tostring | .[0:64]'
#   COPILOT names a subagent's tool call by agentId (camelCase, the native
# payload) and puts it after its own keys: parsed whole the same way. AGY
# runs a subagent as a conversation of its own: its hook args carry
# parentConversationId (and a rootConversationId that is not its own
# conversationId), and the subagent is named by its conversationId.
COPILOT_SUB_JQ='.agentId // .agent_id // "" | tostring | .[0:64]'
AGY_SUB_JQ='(.conversationId // "" | tostring) as $c
  | if ((.parentConversationId // "" | tostring) != "")
       or ((.rootConversationId // "" | tostring) as $r | $r != "" and $r != $c)
    then (if $c == "" then "subagent" else $c end) else "" end | .[0:64]'
# settle's floor: seconds a turn must have been running before Grok's
# idle_prompt may end it (see settle).
SETTLE_MIN=50
hb_who() {
    hb_from=main
    # CODEX: a subagent's hook was routed here by its thread id (CX_SUB,
    # CODEX SUBAGENTS ON THE PARENT'S TAB); every other codex hook is main's.
    if [ "$agent" = codex ]; then hb_from="${CX_SUB:-main}"; return 0; fi
    if [ "$agent" = grok ] || [ "$agent" = copilot ] || [ "$agent" = agy ]; then
        [ -n "$JQ" ] || return 0
        hb_sub="$GROK_SUB_JQ"
        [ "$agent" != copilot ] || hb_sub="$COPILOT_SUB_JQ"
        [ "$agent" != agy ] || hb_sub="$AGY_SUB_JQ"
        hb_from=$("$JQ" -r "$hb_sub" 2>/dev/null || true)
        hb_from="${hb_from//[^A-Za-z0-9_.-]/}"
        hb_from="${hb_from:-main}"
        return 0
    fi
    hb_head=$(head -c 8192 2>/dev/null || true)
    hb_cut='"hook_event_name"'
    hb_head=${hb_head%%"$hb_cut"*}
    hb_re='"agent_id"[[:space:]]*:[[:space:]]*"([^"]*)"'
    if [[ $hb_head =~ $hb_re ]]; then
        hb_from="${BASH_REMATCH[1]//[^A-Za-z0-9_.-]/}"
        hb_from="${hb_from:-main}"
    fi
}
#   A BLOCKED STOP (2026-11-25). Stop hooks run in parallel, so when another
# one blocks the stop (chezmoi-guard's "unfinished dotfile work"; 56 of 1612
# turns in 14 days, up to 220 s), this script has already written done (or
# idle, watched) for a turn that goes on: "finished", still working. No prompt
# event follows a block, so the continuation's first tool call re-arms
# `running` - the main agent's only, claude's only, and only when the
# transcript says the turn is still open: the last of its turn marks is the
# harness's own "Stop hook feedback" record, with no turn_duration (a real
# end) and no interrupt after it. That keeps the rule above: a late tool event
# after a real Stop still resurrects nothing. A quiet turn's Stop restored its
# prior and dropped it, so it is saved again for the Stop that really ends the
# turn (not when a permission gate comes before any tool call: that path ends
# as a plain needs-input). The blocked Stop's turn end and a child's `ready`
# are taken back with it, or the real Stop, same turn id, would leave the
# child's reply.md at the pre-block text (child_reply). Costs a tail, on a
# main-agent tool call in a done/idle window only.
# hb_head must hold the payload's head (hb_who).
STOP_MARKS='"role":"user","content":"Stop hook feedback:|"type":"system","subtype":"turn_duration"|"type":"text","text":"\[Request interrupted by user'
stop_blocked() {
    local tp_re='"transcript_path"[[:space:]]*:[[:space:]]*"([^"]*)"' last
    [[ $hb_head =~ $tp_re ]] || return 1
    [ -f "${BASH_REMATCH[1]}" ] || return 1
    # api-request records repeat the conversation unescaped: not turn marks.
    last=$(tail -c 262144 "${BASH_REMATCH[1]}" 2>/dev/null \
           | LC_ALL=C grep -aE "$STOP_MARKS" | LC_ALL=C grep -av '"type":"api-request' \
           | tail -n 1 || true)
    case "$last" in
        *'"content":"Stop hook feedback:'*) return 0 ;;
    esac
    return 1
}
#   CODEX (2026-12-14): its Stop hooks run in parallel too, and a blocked
# Stop writes no record of its own - the turn simply has no turn end yet. So
# codex_stop_blocked asks the window's rollout (@agent_rollout, which the
# prompt hook pointed at this thread): the last of its turn markers
# (event_msg task_started / task_complete / turn_aborted) is a task_started,
# i.e. the turn this tool call belongs to never ended. A late tool event
# after a real Stop finds that Stop's task_complete. One show-options and a
# bounded tail, on a codex tool call in a done/idle window only (the
# watcher catches a continuation that writes in its first 30 s without one).
#   A tail with NO turn marker at all is an open turn too, unless it is the
# file's start (its session_meta line; the first task_started follows within
# ~22 KB): most real turns write more than the 64 KB tail before their end
# (624 of 856), so their task_started is long out of it. The tool call that
# fired this heartbeat is the live evidence.
codex_stop_blocked() {
    local rp last
    rp=$(tmux show-options -wqv -t "$win" @agent_rollout 2>/dev/null || true)
    [ -n "$rp" ] && [ -f "$rp" ] || return 1
    last=$(tail -c 65536 "$rp" 2>/dev/null | LC_ALL=C awk '
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"") { m = "open" }
        index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"") \
          || index($0, "\"type\":\"event_msg\",\"payload\":{\"type\":\"turn_aborted\"") { m = "end" }
        index($0, "\"type\":\"session_meta\"") { meta = 1 }
        NF { any = 1 }
        END { if (m == "" && any && !meta) m = "open"; print m }' || true)
    [ "$last" = open ]
}
if [ "$mode" = "heartbeat" ]; then
    hb_state=$(window_state "$win")
    # The open gates (hb_gate, PROMPT CORE; the line with a leading space)
    # come with the one option each state where a gate can be up needs anyway
    # (hb_opt: who asked, or the pending stamp), in one tmux call: with none
    # listed this hook forks exactly what it did before gates had names, and
    # stdin is left to the peeks below. A running window's are not looked at
    # (the hot path): a gate answered while the tab already reads running
    # stays listed until the watcher or the turn's end.
    hb_opt=""; hb_gate=""; hb_from=main
    gate_left=""; gate_hit=0   # gate_answered's, for seen_gate_up
    case "$hb_state" in
        needs-*) hb_opt=@agent_ask_from ;;
        idle) hb_opt=@agent_pending ;;
    esac
    if [ -n "$hb_opt" ]; then
        hb_opt=$(tmux show-options -wqv -t "$win" "$hb_opt" \; \
                      show-options -wqv -t "$win" @agent_prompt_open 2>/dev/null || true)
        case "$hb_opt" in
            *$'\n'*) hb_gate="${hb_opt#*$'\n'}"; hb_opt="${hb_opt%%$'\n'*}" ;;
            " "*) hb_gate="$hb_opt"; hb_opt="" ;;
        esac
    fi
    if [ -n "$hb_gate" ]; then
        # One cat; then, for the asker's own call only, gate_hash's three and
        # the one tmux write that closes the gate.
        if [ "$agent" = codex ]; then hb_all="$payload"; else hb_all=$(cat 2>/dev/null || true); fi
        if [ "$agent" = claude ]; then
            # hb_who's rule, with no fork: agent_id is in the payload's head.
            hb_from=main
            hb_gtop="${hb_all:0:8192}"; hb_gtop="${hb_gtop%%'"hook_event_name"'*}"
            hb_re='"agent_id"[[:space:]]*:[[:space:]]*"([^"]*)"'
            if [[ $hb_gtop =~ $hb_re ]]; then
                hb_from="${BASH_REMATCH[1]//[^A-Za-z0-9_.-]/}"
                hb_from="${hb_from:-main}"
            fi
        else
            hb_who <<<"$hb_all"
        fi
        gate_answered "$win" "$hb_from" "$hb_gate" "$hb_all"
        # What is read below is a claude payload's head (8 KB at most), any
        # other's whole.
        case "$agent" in
            codex) ;;
            claude) exec 0<<<"${hb_all:0:8192}" ;;
            *) exec 0<<<"$hb_all" ;;
        esac
    fi
    hb_blocked=0
    hb_ok=1
    # A codex subagent routed here (CODEX SUBAGENTS ON THE PARENT'S TAB): its
    # tool call answers ITS gate and nothing else - not main's failed, not a
    # done/idle turn end, not a running main turn. Its marker goes either way
    # (the call that answered, or the gate is gone).
    if [ -n "$CX_SUB" ]; then
        rm -f "$CXSUB_DIR/$CX_SUB" 2>/dev/null || true
        case "$hb_state" in needs-*|idle) ;; *) exit 0 ;; esac
    fi
    case "$hb_state" in
        needs-*)
            hb_ask="$hb_opt"   # @agent_ask_from
            # A RAISED ASK (@agent_ask_bg, asker "main"; see the running
            # arm) is Mack's to answer: no tool call re-arms over it, the
            # main agent's included (a woken turn's own work). One more
            # read, for a main asker only.
            if [ "$hb_ask" = main ] \
               && [ -n "$(tmux show-options -wqv -t "$win" @agent_ask_bg 2>/dev/null || true)" ]; then
                hb_ok=0
            elif [ -n "$hb_ask" ]; then
                hb_who
                [ "$hb_from" = "$hb_ask" ] || hb_ok=0
            fi
            ;;
        failed)
            hb_who
            [ "$hb_from" = main ] || hb_ok=0
            ;;
        "done"|idle)
            if [ "$agent" = claude ]; then
                hb_head=""
                hb_who
                if [ "$hb_from" = main ] && stop_blocked; then hb_blocked=1; fi
            elif [ "$agent" = codex ] && [ -z "$CX_SUB" ]; then
                # (main's own tool call: a routed subagent's never says
                # main's turn goes on)
                if codex_stop_blocked; then hb_blocked=1; fi
            fi
            ;;
    esac
    # JOBS (task_seen): when nothing above read the payload, peek at
    # its head with the read builtin (no fork) for `agent-time start`.
    if [ "$agent" = claude ] && [ -z "${hb_head+x}" ]; then
        hb_peek=""
        IFS= read -r -N "$TASK_PEEK" -t 1 hb_peek 2>/dev/null || true
        task_seen "$hb_peek" || true
    elif [ "$agent" = codex ] && [ -z "$CX_SUB" ]; then
        # Codex's payload is in memory already (the owner resolve read it).
        task_seen "${payload:0:$TASK_PEEK}" || true
    fi
    [ "$agent" = codex ] || ( cat <&0 >/dev/null 2>&1 & ) 2>/dev/null
    case "$hb_state" in
        running) ;;
        failed) if [ "$hb_ok" = 1 ]; then set_state "$win" running; fi ;;
        needs-*)
            if [ "$hb_ok" = 1 ]; then
                # A subagent's gate the main agent's Stop held (see done):
                # its answer lands the window where that Stop would have,
                # running with the Stop's own detail.
                case "${hb_ask:-main}" in main) ;; *) held_detail_take "$win" ;; esac
                set_state "$win" running
            fi ;;
        idle)
            # idle + @agent_pending = a permission prompt Mack looked at.
            # Until 2026-12-22 the next tool call, anyone's, was taken for
            # its answered turn resuming; a subagent's put `running` over a
            # dialog still on screen, and the phone had nothing to answer.
            # So the stamp stands while a dialog is up (seen_gate_up), and
            # hb_blocked with it: this is no blocked Stop. Else the turn is
            # resuming (see clear-current). Single-use and age-gated, so a
            # stray late tool call can't resurrect a tab that merely sat
            # idle; bare idle (no stamp) stays inert as before.
            # The consume rides in set_state's command (pend_op): running and
            # the unset land together, so the window's agent slot (held by
            # idle + pending) is never seen free in between.
            pend="$hb_opt"   # @agent_pending
            if [ -n "$pend" ]; then
                case "$pend" in *[!0-9]*) pend=0 ;; esac
                if [ "$(( $(now_epoch) - pend ))" -ge 3600 ]; then
                    clear_pending "$win"
                elif seen_gate_up "$win" "$hb_from" "$hb_gate"; then
                    hb_blocked=0
                else
                    pend_op=unset
                    held_detail_take "$win"   # a held Stop's, if its gate was seen
                    set_state "$win" running
                    [ "$ss_wrote" = 1 ] || clear_pending "$win"
                fi
            fi
            ;;
    esac
    if [ "$hb_blocked" = 1 ] && [ "$ss_wrote" != 1 ]; then
        origin_read "$win"
        case "$O_STATE" in
            "done"|idle)
                case "$O_RESULT" in *" quiet "*) prior_save "$win" ;; esac
                ss_add set-option -uw -t "$win" @agent_turn_end
                ss_add set-option -uw -t "$win" @agent_turn_next
                ss_add set-option -uw -t "$win" @agent_spawn_result
                set_state "$win" running ;;
        esac
    fi
    exit 0
fi

[ "$agent" = codex ] || payload=$(cat 2>/dev/null || true)

# COPILOT AND AGY (docs/agent-tab-indicator.md, "GitHub Copilot CLI" and
# "Antigravity CLI"). Both send camelCase payloads with none of Claude's snake
# keys, so ONE jq rewrites the payload into the Claude shape everything below
# reads (session_id, cwd, source, prompt, tool_name, tool_input, agent_id,
# message, error, last_assistant_message), and says what the event is for
# this window (line 1: keep | drop | done | interrupt | failed):
#   COPILOT (native events, ~/.copilot/hooks/tmux-agent.json): sessionId,
#     cwd (the SDK's workingDirectory too), source startup|resume|new (new:
#     /new or /clear, read as startup), toolName/toolArgs (its native tool
#     names shown as Claude's: bash -> Bash, view -> Read, ...), agentId on a
#     subagent's event (inert below, as Claude's agent_id), a Notification's
#     notification_type + message (elicitation_dialog, the ask_user question,
#     becomes an AskUserQuestion: the `ask` detail), errorOccurred's error
#     {message} + recoverable + errorContext: only an unrecoverable model or
#     system error ends the turn (`failed`); a retried call or a failed tool
#     (reported to the model, the turn goes on) is dropped.
#   AGY (~/.gemini/config/plugins/tmux-agent/hooks.json): conversationId,
#     cwd (else workspacePaths[0]), lastUserInput as the prompt (the text
#     inside its <USER_REQUEST>...</USER_REQUEST>; what follows, such as
#     <ADDITIONAL_METADATA>, dropped), toolCall {name, args}, Stop's
#     finalModelOutput as the reply. A SUBAGENT runs as a conversation of
#     its own whose hook args carry parentConversationId (AGY_SUB_JQ): its
#     conversationId becomes agent_id, so the subagent guard below drops its
#     SessionStart, PreInvocation and Stop like Claude's agent_id. PreInvocation
#     runs before EVERY model call of a turn and is wired to `running`: on a
#     window that is already running it is a no-op (the turn's first call
#     started it). Stop's terminationReason: USER_CANCELED -> interrupt,
#     ERROR -> failed (its error), anything else (NO_TOOL_CALL, the MAX_*
#     limits, a terminal step) -> done. fullyIdle false (background tasks
#     still out) HOLDS the tab `running` (directive donebg: done mode's
#     bg_pending); agy sends no event when they drain, so the watcher
#     releases it from the conversation's own step store (agy_status).
#   THE RECORD (@agent_record, for the watcher): the main session's own
#     store, rewritten by every main-agent SessionStart and turn start
#     (idle, running; riding the state's command list): copilot's
#     <COPILOT_HOME>/session-state/<sid>/events.jsonl (Esc mid-turn: its
#     persisted `abort`), agy's <root>/conversations/<id>.db next to the
#     brain/ its transcriptPath names (live step statuses: WAITING = a tool
#     awaiting approval, and the background-task drain). Line 4 of the jq
#     output: the main session's id, "" for a subagent's event.
#   USAGE LIMITS (failed): copilot's errorOccurred error text and agy's Stop
#     ERROR text are read for a usage limit (kind_limit) and marked like
#     Claude's (RATE-LIMITED AGENTS), types copilot / agy.
#   Their transcripts (copilot's session-state events.jsonl, agy's
#     brain/<id>/.system_generated/logs/transcript.jsonl) are never a Claude
#     transcript: transcript_path is emptied, so no Claude reader (stop_fields,
#     detail_for, the background check, the ask) ever sees one. A Stop's
#     last_assistant_message (copilot sends none; agy's finalModelOutput,
#     when absent) is read here from that CLI's own record, bounded, and only
#     after the turn's own user row: copilot's last assistant.message after
#     the last user.message, agy's last PLANNER_RESPONSE after the last
#     USER_INPUT.
#   No turn ids: TURN_JQ reads "-" for both, so a Stop always matches the
#     turn its prompt started (@agent_turn_origin "<kind> - <from>").
CP_NORM_JQ='
def s: if type == "string" then . elif . == null then "" else tostring end;
def tname: {bash: "Bash", powershell: "PowerShell", view: "Read", edit: "Edit", create: "Write",
            glob: "Glob", grep: "Grep", web_fetch: "WebFetch", task: "Task", ask_user: "AskUserQuestion"}[.] // .;
(.notification_type // .notificationType // "" | s) as $nt
| (.error | if type == "object" then (.message // .name // "") else . end | s | .[0:2000]) as $err
| (.errorContext // .error_context // "" | s) as $ectx
| (.recoverable == true) as $rec
| {session_id: (.session_id // .sessionId // "" | s),
   cwd: (.cwd // .workingDirectory // .working_directory // "" | s),
   source: (.source // "" | s | if . == "new" then "startup" else . end),
   prompt: (.prompt // null),
   tool_name: (.tool_name // .toolName // null | if . == null then null else (s | tname) end),
   tool_input: (.tool_input // .toolArgs // .tool_args // null
                | if type == "string" then (fromjson? // .) else . end),
   agent_id: (.agent_id // .agentId // null),
   notification_type: $nt, message: (.message // null), reason: (.reason // null),
   error: (if $err == "" then null else $err end),
   transcript_path: ""}
  + (if $nt == "elicitation_dialog"
     then {tool_name: "AskUserQuestion", tool_input: {question: (.message // .title // "" | s)}} else {} end)
| (if $mode == "failed" and ($rec or ($ectx != "" and $ectx != "model_call" and $ectx != "system"))
   then "drop" else "keep" end) as $d
| $d, tojson, "",
  (if .agent_id == null then (.session_id | gsub("[^0-9A-Za-z-]"; "") | .[0:64]) else "" end)'
AGY_NORM_JQ='
def s: if type == "string" then . elif . == null then "" else tostring end;
(.terminationReason // .termination_reason // "" | s) as $tr
| (if has("fullyIdle") then .fullyIdle else .fully_idle end) as $fi   # (`//` drops a false)
| (.transcriptPath // "" | s | gsub("[\\r\\n]"; " ")) as $tp
| (.error // "" | if type == "object" then (.message // "") else . end | s | .[0:2000]) as $err
| ('"$AGY_SUB_JQ"') as $sub
| {session_id: (.conversationId // .conversation_id // "" | s),
   cwd: (.cwd // (.workspacePaths // [] | if type == "array" then .[0] else null end) // "" | s),
   source: "startup",
   prompt: (.lastUserInput // null
            | if type == "string" then
                (.[0:200000]
                 | if test("<USER_REQUEST>") then
                     (capture("<USER_REQUEST>\\s*(?<r>[\\s\\S]*?)\\s*(?:</USER_REQUEST>|\\z)").r // .)
                   else . end
                 | .[0:20000])
              else . end),
   tool_name: (.toolCall.name? // null),
   tool_input: (.toolCall.args? // null),
   agent_id: (if $sub == "" then null else $sub end),
   last_assistant_message: (.finalModelOutput // null | if type == "string" and test("\\S") then .[0:$cap] else null end),
   error: (if $err == "" then null else $err end),
   transcript_path: ""}
| (if $mode != "done" then "keep"
   elif $tr == "USER_CANCELED" then "interrupt"
   elif $tr == "ERROR" then "failed"
   elif $fi == false then "donebg"
   else "done" end), tojson, $tp,
  (if $sub == "" then (.session_id | gsub("[^0-9A-Za-z-]"; "") | .[0:64]) else "" end)'
# The reply these CLIs' Stops are given is capped at 4000 code points (only
# its first line is shown); an agent-spawn child's (AGENT_SPAWN_ID in its env,
# agent-spawn's new-window -e: the `watched` read comes later) is kept whole
# up to the copilot tail's own 256 KiB, for its reply.md (EXTERNAL SUBAGENTS).
# An ADOPTED child (agent-spawn adopt) has no AGENT_SPAWN_ID in its env: at a
# Stop its window's @agent_spawn_id decides (one read, copilot/agy Stops only).
REPLY_CAP=4000
if [ -n "${AGENT_SPAWN_ID:-}" ]; then
    REPLY_CAP=262144
elif [ "$mode" = done ] && { [ "$agent" = copilot ] || [ "$agent" = agy ]; }; then
    case "$(tmux show-options -wqv -t "$win" @agent_spawn_id 2>/dev/null)" in s-?*) REPLY_CAP=262144 ;; esac
fi
cp_tp=""
agy_bg=0   # 1 = an agy Stop with fullyIdle false (background tasks still out)
if { [ "$agent" = copilot ] || [ "$agent" = agy ]; } && [ -n "$JQ" ] && [ -n "$payload" ]; then
    if [ "$agent" = copilot ]; then
        cp_out=$("$JQ" -r --arg mode "$mode" "$CP_NORM_JQ" <<<"$payload" 2>/dev/null || true)
    else
        cp_out=$("$JQ" -r --arg mode "$mode" --argjson cap "$REPLY_CAP" "$AGY_NORM_JQ" <<<"$payload" 2>/dev/null || true)
    fi
    cp_dir=""; cp_new=""; cp_sid=""
    { IFS= read -r cp_dir; IFS= read -r cp_new; IFS= read -r cp_tp; IFS= read -r cp_sid; } <<<"$cp_out" || true
    # A payload jq can't read is no event this script understands.
    [ -n "$cp_new" ] || exit 0
    payload="$cp_new"
    case "$cp_dir" in
        drop) exit 0 ;;
        interrupt|failed|done) mode="$cp_dir" ;;
        donebg) mode=done; agy_bg=1 ;;
    esac
    if [ "$agent" = agy ] && [ "$mode" = running ] && agy_fast_exit; then
        exit 0
    fi
    # THE RECORD (see above): the main session's own store, for the watcher,
    # in the state's command list (ss_add: no fork of its own). Rewritten by
    # every main-agent SessionStart and turn start (copilot's every
    # sessionStart / userPromptSubmitted; agy's SessionStart and a turn's
    # first PreInvocation), only as a path of the expected shape (the id held
    # to a UUID's charset by the jq).
    if [ -n "$cp_sid" ] && { [ "$mode" = running ] || [ "$mode" = idle ]; }; then
        cp_rec=""
        if [ "$agent" = copilot ]; then
            cp_rec="${COPILOT_HOME:-$HOME/.copilot}/session-state/$cp_sid/events.jsonl"
        else
            case "$cp_tp" in
                "$HOME"/.gemini/*/brain/"$cp_sid"/.system_generated/logs/transcript.jsonl)
                    case "$cp_tp" in */../*) ;; *)
                        cp_rec="${cp_tp%/brain/*}/conversations/$cp_sid.db" ;;
                    esac ;;
            esac
        fi
        [ -z "$cp_rec" ] || ss_add set-option -w -t "$win" @agent_record "$cp_rec"
    fi
    # The Stop's reply, from the CLI's own record (bounded tail, one grep, one
    # jq; Stops only). copilot: <COPILOT_HOME>/session-state/<sid>/events.jsonl
    # (sid held to a UUID's charset). agy: its transcriptPath, only under
    # ~/.gemini and named transcript.jsonl.
    # agy's Stop carries the reply itself (finalModelOutput, already in the
    # payload): its transcript is read only without one. Only a reply AFTER
    # the turn's own user row (copilot's last user.message, agy's last
    # USER_INPUT) counts: none in the tail is no reply ("turn finished"),
    # never the previous turn's.
    if [ "$mode" = done ] && { [ "$agent" = copilot ] || [ -z "$("$JQ" -r '.last_assistant_message // empty' <<<"$payload" 2>/dev/null || true)" ]; }; then
        cp_file=""; cp_pat=""; cp_upat=""; cp_lam=""
        if [ "$agent" = copilot ]; then
            cp_sid=$("$JQ" -r '.session_id' <<<"$payload" 2>/dev/null || true)
            case "$cp_sid" in ''|*[!0-9A-Za-z-]*) ;; *)
                cp_file="${COPILOT_HOME:-$HOME/.copilot}/session-state/$cp_sid/events.jsonl"
                cp_pat='"type":"assistant.message"'; cp_upat='"type":"user.message"'
                cp_get='.data.content' ;;
            esac
        else
            case "$cp_tp" in
                "$HOME"/.gemini/*/transcript.jsonl)
                    case "$cp_tp" in */../*) ;; *)
                        cp_file="$cp_tp"
                        cp_pat='"type":"PLANNER_RESPONSE"'; cp_upat='"type":"USER_INPUT"'
                        cp_get='.content' ;;
                    esac ;;
            esac
        fi
        if [ -n "$cp_file" ] && [ -f "$cp_file" ]; then
            cp_u="${cp_upat#*:}"; cp_u="${cp_u//\"/}"
            cp_lam=$(tail -c 262144 "$cp_file" 2>/dev/null | grep -F -e "$cp_pat" -e "$cp_upat" \
                | "$JQ" -Rrn --arg u "$cp_u" --argjson cap "$REPLY_CAP" 'def reply: '"$cp_get"';
                    reduce (inputs | fromjson? | objects) as $r ({seen: false, m: ""};
                      if ($r.type // "") == $u then {seen: true, m: ""}
                      elif .seen and (($r | reply) | type == "string" and test("\\S")) then .m = ($r | reply)
                      else . end) | .m | .[0:$cap]' \
                2>/dev/null || true)
        fi
        if [ -n "$cp_lam" ]; then
            payload=$("$JQ" -c --arg m "$cp_lam" '.last_assistant_message = $m' <<<"$payload" 2>/dev/null || printf '%s' "$payload")
        fi
    fi
fi

# GROK (payload quirks; the rest of this file reads it as Claude-shaped -
# Grok sends Claude's snake keys as aliases of its camelCase ones):
#   * a subagent's event carries subagentType, not agent_id: inert for the
#     main tab exactly like Claude's agent_id events (the guard below), its
#     permission prompt excepted (the asker is then its subagentType);
#   * Grok runs one more Stop when the session closes, reason
#     channel_closed | shutdown; a real turn end says end_turn. Only that
#     one is a finish: a Stop with any other reason is inert;
#   * the turn id is promptId (TURN_JQ, stop_fields);
#   * SessionStart's source is new | load (idle maps them);
#   * transcript_path is Grok's updates.jsonl, never a Claude transcript:
#     no Claude transcript reader is given it (stop_fields, done, the
#     summary's grok branch);
#   * StopCancelled and StopFailure are reported OFF the turn loop, so one
#     can land after the NEXT prompt: a cancel or failure naming a turn
#     other than the window's current one is that older turn's, and inert -
#     whatever the newer turn shows now (running, its permission prompt,
#     its finish, its own failure);
#   * StopCancelled with cancelledBy runtime (max_turns, no_progress,
#     hook_stopped) is a turn that ended on its own, not one Mack stopped: it
#     finishes as a Stop does (done, or idle while he is looking), never
#     quietly idle. user - and unknown, which Grok says to treat as unknown -
#     stay the interrupt.
if [ "$agent" = grok ] && [ -n "$JQ" ] && [ -n "$payload" ]; then
    gk=$("$JQ" -r '('"$GROK_SUB_JQ"' | gsub("[\\r\\n]"; " ")),
                   (.reason // "" | tostring | .[0:32] | gsub("[\\r\\n]"; " ")),
                   (.cancelledBy // .cancelled_by // "" | tostring | .[0:32] | gsub("[\\r\\n]"; " "))' \
         <<<"$payload" 2>/dev/null || true)
    gk_sub=""; gk_reason=""; gk_by=""
    { IFS= read -r gk_sub; IFS= read -r gk_reason; IFS= read -r gk_by; } <<<"$gk" || true
    [ -z "$gk_sub" ] || [ "$mode" = needs-approval ] || exit 0
    [ "$mode" != done ] || [ -z "$gk_reason" ] || [ "$gk_reason" = end_turn ] || exit 0
    case "$mode" in
        interrupt|failed)
            stop_fields
            origin_read "$win"
            if [ "$s_id" != - ] && [ -n "$O_OKIND" ] && [ -n "$O_OTID" ] && [ "$O_OTID" != - ] \
               && [ "$s_id" != "$O_OTID" ]; then
                case "$O_STATE" in running|needs-input|done|failed) exit 0 ;; esac
            fi ;;
    esac
    if [ "$mode" = interrupt ] && [ "$gk_by" = runtime ]; then
        mode=done
    fi
fi

# The mode is final here (Copilot, agy and Grok turn one event into another
# above). A turn's end closes the main agent's gates (gate_drop); a
# subagent's own can outlive it.
case "$mode" in
    done|failed|settle|running) gate_drop=main ;;   # running: all, for Mack's own prompt
    idle|interrupt) gate_drop=all ;;
esac

# subagent-stop (ASKER GATE): the asking subagent ENDING ends its gate, the
# way its own next tool call would - for the case that fires no heartbeat:
# it was denied and simply finished (an approved tool that FAILED fires
# PostToolUseFailure, which is wired to heartbeat). Mode for SubagentStop,
# wired in ~/.claude/settings.json (see the doc's Asker gate). Only a
# needs-input whose recorded
# asker is this agent_id moves, to `running` - the state a held Stop stands
# on, or main's turn still going - with a held Stop's stash (HELD DETAIL).
# Never a heartbeat: from failed or idle + pending it would claim a turn.
if [ "$mode" = subagent-stop ]; then
    # CODEX: the subagent's thread id, routed here at the top (CX_SUB); its
    # gate marker goes with it.
    if [ "$agent" = codex ]; then
        sa_id="$CX_SUB"
        [ -z "$sa_id" ] || rm -f "$CXSUB_DIR/$sa_id" 2>/dev/null || true
    else
        [ "$agent" = claude ] && [ -n "$JQ" ] && [ -n "$payload" ] || exit 0
        sa_id=$("$JQ" -r '.agent_id // empty' <<<"$payload" 2>/dev/null || true)
    fi
    sa_id="${sa_id//[^A-Za-z0-9_.-]/}"
    [ -n "$sa_id" ] || exit 0
    # Its gates (PROMPT CORE; the line with a leading space) are closed,
    # whatever the window shows. The state and the list in one tmux call.
    sa_state=$(tmux show-options -wqv -t "$win" @agent_state \; \
                    show-options -wqv -t "$win" @agent_prompt_open 2>/dev/null || true)
    if [[ $sa_state == *" ${sa_id//./_}~"* ]]; then
        prompt_drop "$win" "${sa_id//./_}~[^ ]*"
        tmux "${PD[@]}" 2>/dev/null || true
    fi
    [ "${sa_state%%$'\n'*}" = needs-input ] || exit 0
    [ "$(tmux show-options -wqv -t "$win" @agent_ask_from 2>/dev/null || true)" = "$sa_id" ] || exit 0
    held_detail_take "$win"
    set_state "$win" running
    exit 0
fi

# Hooks also fire inside subagent contexts (payload carries agent_id); a
# subagent's Stop/heartbeat/turn events must not flip the main agent's tab.
# EXCEPT its PermissionRequest: a subagent's approval prompt is shown in the
# main session and blocks on the user exactly like the main agent's own, so
# it is the tab's needs-input. Dropping it left the tab on the Notification
# half of the same gate, which Claude sends seconds later (CuaNotch, which
# takes the PermissionRequest, went yellow ~5 s before the tab and
# Option-S, 2026-10-09).
if [ -n "$JQ" ] && [ -n "$payload" ] && [ "$mode" != needs-approval ]; then
    if [ -n "$("$JQ" -r '.agent_id // empty' <<<"$payload" 2>/dev/null || true)" ]; then
        exit 0
    fi
fi

if [ "$agent" != codex ] && owns_window "$win"; then
    # A new Claude/OpenCode session in the same window invalidates detached
    # Codex title writers even if the previous frontend has not exited yet.
    # owns_window: a hook carrying a Codex owner binding it cannot prove (a
    # leaked condenser environment) must leave the window alone entirely.
    tmux set-option -uw -t "$win" @agent_session_id \; \
         set-option -uw -t "$win" @agent_owner_token 2>/dev/null || true
fi

# Codex background threads (subagents, review/guardian workers, the Memory
# Writing Agent) fire the same hooks as the interactive thread, from the same
# process — same TMUX_PANE — under their own session_id. Under codex 0.147 the
# memory writer's UserPromptSubmit repainted the user's tab title ("Memory
# Writing"); 0.148 stopped hooking memory workers, but subagent threads remain.
# Two guards: the thread registry marks non-user threads (thread_source), and
# the memory writer's prompt opener is recognizable even before a row exists.
# A session with no row yet is presumed interactive (rows land within the
# first turn, and a wrong "interactive" guess only refreshes the tab early).
if [ "$agent" = codex ] && [ -n "$JQ" ] && [ -n "$payload" ]; then
    # Also by its cwd: codex 0.162's memory agent runs in ~/.codex/memories
    # and fires UserPromptSubmit too (seen in the agent-origin spike); it
    # must never touch the tab or the agent-origin bookkeeping. Same one jq.
    cx_head=$("$JQ" -r '(.cwd // "" | tostring | gsub("[\\r\\n]"; " ")),
                        (.prompt // "" | tostring | .[0:40] | gsub("[\\r\\n]"; " "))' \
              <<<"$payload" 2>/dev/null || true)
    case "${cx_head%%$'\n'*}" in
        "$HOME/.codex/memories"|"$HOME/.codex/memories/"*) exit 0 ;;
    esac
    case "${cx_head#*$'\n'}" in
        "You are a Memory Writing Agent"*) exit 0 ;;
    esac
    csid=$("$JQ" -r '.session_id // empty' <<<"$payload" 2>/dev/null || true)
    case "$csid" in *[!0-9a-fA-F-]*) csid="" ;; esac
    cdb="$HOME/.codex/state_5.sqlite"
    if [ -n "$csid" ] && [ -f "$cdb" ] && command -v sqlite3 >/dev/null 2>&1; then
        # Same one query also yields rollout_path, which the WATCHER needs to
        # tell a live codex turn from an interrupted one (codex fires no hook
        # on abort either, so `running` sticks exactly as it did for claude).
        # Claude publishes a status field in ~/.claude/sessions/<pid>.json;
        # codex has no such file and no pid→thread mapping the watcher could
        # follow, so the hook — which knows session_id — stashes the path here
        # for it. Tab-separated: rollout paths contain no tabs.
        crow=$(sqlite3 -readonly -separator "$(printf '\t')" "$cdb" \
            "select coalesce(thread_source,''),coalesce(rollout_path,'') from threads where id='$csid'" \
            2>/dev/null || true)
        tsrc="${crow%%	*}"
        croll="${crow#*	}"
        # A subagent routed to its parent's tab (CODEX SUBAGENTS ON THE
        # PARENT'S TAB) passes; its rollout is not the tab's.
        case "$tsrc" in ''|user) : ;; subagent) [ -n "$CX_SUB" ] || exit 0; croll="" ;; *) exit 0 ;; esac
        if [ -n "$croll" ] && [ "$croll" != "$crow" ]; then
            tmux set-option -w -t "$win" @agent_rollout "$croll" 2>/dev/null || true
        fi
    fi
fi

# Is the agent's own window currently being viewed by ≥1 client? window
# scope, so it's robust to multiple attached clients AND to detached sessions
# (an untargeted display-message would resolve to some other client's window;
# #{window_active} is 1 even for zero-client sessions — neither is correct).
#   DELEGATED CHILDREN (KIDS, agent-session-lib.sh) ride the same read, so
# they cost no fork: @agent_parent (abby-delegate's mark: this window is a
# child), @agent_child (the watcher's verdict that its parent is live) and
# @agent_kids ("<total> <busy>": this window is a live root parent).
#   EXTERNAL SUBAGENTS (agent-spawn) ride it too: @agent_kids_sub (a live
# parent at any depth: an intermediate's Stop is held for its own subtree),
# @agent_spawn_id (this window is agent-spawn's child: its Stop writes
# reply.md) and @agent_spawn_mode (async: its finish wakes the parent).
#   THE MASTER (docs/master.md) too: @agent_master, Mack's one master tab. It
# never asks for him: a finish there is always a seen one (idle, never done),
# a usage limit is an ordinary failure (no pause, no resume, no toast), and
# its name is fixed (compose_summary, set_summary, drift_update do nothing).
watched=$(tmux display-message -p -t "$win" "#{window_active_clients}${US}#{@agent_parent}${US}#{@agent_child}${US}#{@agent_kids}${US}#{@agent_kids_sub}${US}#{@agent_spawn_id}${US}#{@agent_spawn_mode}${US}#{@agent_master}" 2>/dev/null || true)
KIDS_PARENT=""; KIDS_CHILD=""; KIDS_KIDS=""; KIDS_SUB=""; KIDS_SPAWN=""; KIDS_SPAWN_MODE=""
case "$watched" in
    *"$US"*"$US"*"$US"*"$US"*"$US"*"$US"*)
        IFS="$US" read -r watched KIDS_PARENT KIDS_CHILD KIDS_KIDS KIDS_SUB KIDS_SPAWN KIDS_SPAWN_MODE MASTER <<<"$watched" || true ;;
esac
case "$watched" in ''|*[!0-9]*) watched=0 ;; esac
# The spawn id names a registry dir (~/.local/state/agent-spawn/<id>): held
# to `s-` + letters and digits, else it is no child of agent-spawn's.
case "$KIDS_SPAWN" in
    s-?*) case "${KIDS_SPAWN#s-}" in *[!0-9A-Za-z]*) KIDS_SPAWN="" ;; esac ;;
    *) KIDS_SPAWN="" ;;
esac
# The reconcile (kids_reconcile) runs only on a child's - or a parent's -
# state change, from set_state / clear: the lib is sourced for those windows
# alone, and only under bash 4+ (associative arrays). No lib: no reconcile,
# the watcher's tick still does it.
KIDS_OK=0
if [ -n "$KIDS_PARENT$KIDS_KIDS$KIDS_SUB" ] && [ "${BASH_VERSINFO[0]:-0}" -ge 4 ] \
   && . "$HOME/.config/tmux/scripts/agent-session-lib.sh" 2>/dev/null; then
    KIDS_OK=1
fi
# kids_now: reconcile the derived options at once (one list-windows -a, at
# most one write) so the parent moves with its child instead of a tick later.
kids_now() {
    [ "$KIDS_OK" = 1 ] || return 0
    kids_reconcile 2>/dev/null || true
    tmux refresh-client -S 2>/dev/null || true
}

# EXTERNAL SUBAGENTS (docs/agent-tab-indicator.md §8). A window agent-spawn
# opened carries @agent_spawn_id (KIDS_SPAWN, from the read above); its
# registry dir is $AGENT_SPAWN_DIR/<id> (else $AGENT_SPAWN_STATE/<id>, else
# ~/.local/state/agent-spawn/<id>, as agent-spawn and tmux-mcp resolve it;
# created by agent-spawn: never here). agent-spawn's per-turn reply-<n>.md
# snapshots are its own; only reply.md is written here.
#   child_reply WIN: at a Stop, the turn's final message (the payload's
#     last_assistant_message, whole, up to 1 MiB) into <dir>/reply.md, mode
#     0600, atomically (tmp + mv), and @agent_reply_at in the Stop's own
#     command list. ONCE PER TURN: a Stop whose turn id the window's
#     @agent_turn_end already names (O_TEND, origin_read) wrote it already.
#     Held Stops write it too (the reply is final; the turn ends later).
#   spawn_ready WIN: @agent_spawn_result ready, in the command list of a turn
#     end that leaves the window not running (a done/idle/failed finish; not
#     a held Stop, not paused); spawn_deliver, after that write, wakes the
#     parent for an async child (agent-spawn _deliver ID, detached through
#     tmux run-shell -b, as limit_add: the hook's process group may be reaped).
# Children only, Stops and failures only: no heartbeat cost.
AGENT_SPAWN_DIR="${AGENT_SPAWN_DIR:-${AGENT_SPAWN_STATE:-$HOME/.local/state/agent-spawn}}"
AGENT_SPAWN_BIN="${AGENT_SPAWN_BIN:-$HOME/.local/bin/agent-spawn}"
spawn_go=0
child_reply() {
    local win="$1" dir tmp e te_id=""
    [ -n "$KIDS_SPAWN" ] && [ -n "$JQ" ] && [ -n "$payload" ] || return 0
    dir="$AGENT_SPAWN_DIR/$KIDS_SPAWN"
    [ -d "$dir" ] || return 0
    read -r _ te_id _ <<<"$O_TEND" || true
    [ "$s_id" != - ] && [ "$te_id" = "$s_id" ] && return 0
    tmp="$dir/.reply.$$"
    if ( umask 077; "$JQ" -j '.last_assistant_message // ""
                             | if type == "string" then . else tostring end | .[0:1048576]' \
             <<<"$payload" > "$tmp" ) 2>/dev/null \
       && mv -f "$tmp" "$dir/reply.md" 2>/dev/null; then
        printf -v e '%(%s)T' -1 2>/dev/null || e=$(now_epoch)
        ss_add set-option -w -t "$win" @agent_reply_at "$e"
    else
        rm -f "$tmp" 2>/dev/null || true
    fi
}
spawn_ready() {
    [ -n "$KIDS_SPAWN" ] || return 0
    ss_add set-option -w -t "$1" @agent_spawn_result ready
    spawn_go=1
}
spawn_deliver() {
    local launch
    [ "$spawn_go" = 1 ] && [ "$KIDS_SPAWN_MODE" = async ] && [ -x "$AGENT_SPAWN_BIN" ] || return 0
    spawn_go=0
    printf -v launch '%q ' env "HOME=$HOME" "PATH=$PATH" "TMPDIR=${TMPDIR:-/tmp}" \
        "AGENT_SPAWN_DIR=$AGENT_SPAWN_DIR" "$AGENT_SPAWN_BIN" _deliver "$KIDS_SPAWN"
    launch+=' >/dev/null 2>&1'
    tmux run-shell -b "$launch" >/dev/null 2>&1 || true
}
# ...and is the user actually LOOKING? See viewing_now (with the helpers).

case "$mode" in
    interrupt)
        # The terminal bridge observes turn/completed with interrupted status;
        # the OpenCode plugin sees the turn end in MessageAbortedError (Esc).
        # Grok's StopCancelled (Ctrl+C, a declined permission) likewise, and
        # agy's Stop with terminationReason USER_CANCELED (COPILOT AND AGY).
        # Keep the conversation label, but discharge working/attention state.
        case "$agent" in codex|opencode|grok|agy) ;; *) exit 0 ;; esac
        # An interrupted agent-originated turn ends like a quiet one: back to
        # the attention state the window had before it (AGENT-ORIGINATED
        # TURNS), seen-it rules included.
        origin_read "$win"
        # RATE-LIMITED AGENTS: an interrupted turn is an outcome; it ends the
        # limit (and the limit's own pause flag) like a Stop does.
        limit_end "$win" "$O_LIMIT" "$O_LIFTED" "$O_PAUSED"
        [ "$LIM_UNPAUSED" = 0 ] || O_PAUSED=""
        # EXTERNAL SUBAGENTS: an interrupt ends the turn too (@agent_turn_end;
        # no @agent_turn_result is written for it, as before), so a `wait`
        # on an Esc'd child returns.
        stop_fields
        # Mack stopped the turn that was going to settle or park itself.
        ss_add set-option -uw -t "$win" @agent_self_tab
        # An interrupt's turn end never names a queued next turn (STOP SETTLE).
        ss_add set-option -uw -t "$win" @agent_turn_next
        if [ -n "$O_PAUSED" ]; then
            # Paused beats idle and the restore; flag re-checked in the same
            # command list, as the Stop does.
            ss_add if-shell -F -t "$win" '#{?#{@agent_paused},0,1}' \
                "set-option -w -t $win @agent_state idle"
            printf -v it_e '%(%s)T' -1 2>/dev/null || it_e=$(now_epoch)
            ss_add set-option -w -t "$win" @agent_turn_end "$it_e $s_id paused"
            set_state "$win" paused
        elif [ -n "$O_PSTATE" ]; then
            prior_restore "$win"
            printf -v it_e '%(%s)T' -1 2>/dev/null || it_e=$(now_epoch)
            ss_add set-option -w -t "$win" @agent_turn_end "$it_e $s_id quiet"
            spawn_ready "$win"
            set_state "$win" "$R_STATE"
        else
            printf -v it_e '%(%s)T' -1 2>/dev/null || it_e=$(now_epoch)
            ss_add set-option -w -t "$win" @agent_turn_end "$it_e $s_id loud"
            spawn_ready "$win"
            set_state "$win" idle
        fi
        spawn_deliver
        clear_pending "$win"
        ;;
    settle)
        # Grok's idle_prompt Notification: the TUI is sitting at its prompt.
        # The backstop for a turn end no Stop reported, so it moves ONLY a
        # running window, to idle: done, needs-input, failed and paused all
        # say more than this event can, and a Stop held `running` for
        # background work (@agent_bg_owner) is still waiting on that work.
        # Nor a turn that started under SETTLE_MIN seconds ago (@agent_since):
        # the Notification is queued, and one from the idle spell BEFORE a
        # prompt can land after that prompt's running.
        # A window @agent_paused flags lands `paused`, as an interrupted turn
        # does (and with the same in-list re-check of the flag), never idle.
        # One read; the label and detail stay.
        st_rd=$(tmux display-message -p -t "$win" "x#{@agent_state}${US}#{@agent_bg_owner}${US}#{@agent_paused}${US}#{@agent_since}" 2>/dev/null || true)
        case "$st_rd" in "xrunning$US$US"*) ;; *) exit 0 ;; esac
        st_paused="${st_rd#"xrunning$US$US"}"
        st_since="${st_paused#*"$US"}"; st_paused="${st_paused%%"$US"*}"
        st_since="${st_since%% *}"
        printf -v st_now '%(%s)T' -1 2>/dev/null || st_now=$(now_epoch)
        [[ $st_since =~ ^[0-9]{1,12}$ ]] && [ $((st_now - 10#$st_since)) -ge "$SETTLE_MIN" ] || exit 0
        if [ -n "$st_paused" ]; then
            ss_add if-shell -F -t "$win" '#{?#{@agent_paused},0,1}' \
                "set-option -w -t $win @agent_state idle"
            set_state "$win" paused
            clear_pending "$win"
            exit 0
        fi
        set_state "$win" idle
        clear_pending "$win"
        ;;
    reconcile)
        # A new thread's id reaches the terminal bridge after its first hook.
        # Recover the title/presence without downgrading a newer event's state.
        if [ -z "$(window_state "$win")" ]; then
            if [ "$("$JQ" -r '.hook_event_name // empty' <<<"$payload")" = UserPromptSubmit ]; then
                set_state "$win" running
            else
                set_state "$win" idle
            fi
        fi
        compose_summary "$win" "$(extract_summary "$payload")" "$payload"
        ;;
    idle)
        # SessionStart with source=compact fires mid-turn after auto-compaction;
        # don't downgrade a running turn.
        src=""
        if [ -n "$JQ" ] && [ -n "$payload" ]; then
            src=$("$JQ" -r '.source // empty' <<<"$payload" 2>/dev/null || true)
            [ "$src" = "compact" ] && exit 0
        fi
        # Grok's sources: new (a fresh session, /new) is a startup, load
        # (-c, -r, /resume) a resume.
        if [ "$agent" = grok ]; then
            case "$src" in new) src=startup ;; load) src=resume ;; esac
        fi
        # AGENT SLEEP: the start of a window carrying @agent_asleep is the
        # wake, i.e. the slept conversation resumed in its own tab, whatever
        # source the harness names: OpenCode's plugin says `startup` for every
        # launch (`opencode -s <id>` too), copilot `resume`, agy none at all.
        # Read as resume, so the tab keeps its title (no "New Session"
        # placeholder) like any resume. The marker itself goes below.
        was_asleep=$(tmux show-options -wqv -t "$win" @agent_asleep 2>/dev/null || true)
        [ -z "$was_asleep" ] || src=resume
        dkind=-   # SessionStart: a new conversation has no detail yet
        prior_unset "$win"   # no turn is in flight in a fresh/resumed session
        # A fresh conversation (/clear, a new start) is not the paused one:
        # agent-pause.py would find that target gone at the resume and never
        # clear its flag, and every later Stop here would end `paused`. Drop
        # it. Not on `resume` (a tmux restore resumes the paused session
        # itself) and not on `compact` (skipped above).
        # A fresh conversation is not the rate-limited one either (RATE-LIMITED
        # AGENTS): its limit goes with the flag, as does a void's orphan mark.
        case "$src" in
            clear|startup) ss_add set-option -uw -t "$win" @agent_paused
                           ss_add set-option -uw -t "$win" @agent_pause_voided
                           ss_add set-option -uw -t "$win" @agent_limit
                           ss_add set-option -uw -t "$win" @agent_limit_lifted ;;
        esac
        ss_add set-option -uw -t "$win" @agent_held_detail   # HELD DETAIL
        ss_add set-option -uw -t "$win" @agent_kids_hold     # DELEGATED CHILDREN
        # AGENT SLEEP: an agent starting in this window (the woken resume, or
        # any other start there) means it is no longer asleep. Unconditional:
        # unsetting an unset option is a no-op, and it rides set_state's list.
        # A tab that WAS asleep kept @agent_state=idle through the sleep, so
        # set_state sees no change and would leave its hours-old @agent_since:
        # the wake restamps it, or the next sweep sleeps it straight again.
        # Every hooked harness's SessionStart lands here (claude and abby,
        # codex, opencode's plugin start, grok, copilot, agy's new
        # conversation); a resume that fires none (agy) is the watcher's
        # (asleep_woke).
        if [ -n "$was_asleep" ]; then
            ss_add set-option -w -t "$win" @agent_since "$(date +%s) idle"
        fi
        ss_add set-option -uw -t "$win" @agent_asleep
        # ASKS WHILE WORK IS OUT: a new or resumed session (compact exited
        # above) has seen no ask of its own yet.
        ss_add set-option -uw -t "$win" @agent_ask_seen
        ss_add set-option -uw -t "$win" @agent_ask_open
        # Nor any schedule: the next Stop lists its own.
        ss_add set-option -uw -t "$win" @agent_sched_next
        # Nor does an arm to settle the last conversation close this one.
        ss_add set-option -uw -t "$win" @agent_self_tab
        set_state "$win" idle
        clear_pending "$win"
        # Drift state is per session and only ever read for the live one:
        # drop what no session has touched in 30 days (best-effort).
        if [ "$agent" = claude ] && [ -d "$DRIFT_DIR" ]; then
            find "$DRIFT_DIR" -type f -mtime +30 -delete 2>/dev/null || true
        fi
        summary=$(extract_summary "$payload")
        if [ -n "$summary" ]; then
            compose_summary "$win" "$summary" "$payload"
        else
            # A fresh conversation (/clear, new startup) has no title yet —
            # show "<project>/New Session" as a placeholder until the first
            # turn generates a real title (set directly, not condensed). resume
            # keeps whatever title it had: that's still the right conversation.
            case "$src" in
                clear|startup)
                    # "-": no condense owns this label, so no worker still out
                    # for the previous conversation may paint over it. A desk
                    # tab reads "new" (agent-birth.conf's placeholder too).
                    agent_cwd "$payload"
                    if is_desk_cwd "$AGENT_CWD"; then
                        set_summary "$win" "new" 0 -
                    else
                        proj=$(project_of_cwd "$AGENT_CWD")
                        set_summary "$win" "${proj:+$proj/}New Session" 0 -
                    fi
                    ;;
            esac
        fi
        ;;
    running)
        # AGENT-ORIGINATED TURNS: who started this turn? See the section's
        # header for the options and docs/agent-tab-indicator.md for the
        # rules. One tmux read + one jq always; the prompt hash (jq|openssl)
        # only when a fresh @agent_inbound entry exists to match it against.
        origin_read "$win"
        ctx_from=""
        if [ -n "$JQ" ] && [ -n "$payload" ]; then
            tj=$("$JQ" -r "$TRIM_JQ$CHAN_JQ$TURN_JQ" <<<"$payload" 2>/dev/null || true)
        else
            tj=""
        fi
        t_src=""; t_tp=""
        { IFS= read -r t_id; IFS= read -r t_pre; IFS= read -r t_sys; IFS= read -r t_src; IFS= read -r t_tp; } <<<"$tj" || true
        printf -v t_now0 '%(%s)T' -1 2>/dev/null || t_now0=$(now_epoch)
        # A scheduled prompt while a pause is saved: agent-gate.sh (running
        # beside this hook) blocks it and keeps it for the resume, so no turn
        # starts and no Stop would ever end a `running` written here.
        t_pd="${AGENT_PAUSE_STATE_DIR:-$HOME/.local/state/agent-pause}"
        t_hold=0
        [ -s "$t_pd/holding" ] || { [ -e "$t_pd/holding" ] && [ -e "$t_pd/paused.json" ]; } && t_hold=1
        # SCHEDULED PROMPTS: 2.1.358 sends no `source`, so a cron or /loop
        # wake-up would pass for Mack's own prompt (p_mack, below). The gate
        # knows one by the transcript's fire record. His prompts must not wait
        # for that: more than one look only while a pause holds, or when a
        # schedule the last Stop listed is due (@agent_sched_next).
        if [ "$agent" = claude ] && [ -z "$t_src" ] && [ "$t_sys" != sys ] && [ -z "$t_pre" ]; then
            t_look=1
            if [ -n "$O_SCHED" ] && [ "$((t_now0 + 2))" -ge "$O_SCHED" ]; then
                t_look=3   # once: the next Stop writes the next one
                ss_add set-option -uw -t "$win" @agent_sched_next
            fi
            [ "$t_hold" = 0 ] || t_look=10
            [ ! -s "$t_pd/holding" ] || t_look=3
            # (grep -c, not -q: under pipefail a tail cut short is a failure.)
            if [ "$t_look" -gt 1 ] || tail -n 40 "$t_tp" 2>/dev/null | grep -c '"scheduled_task_fire"' >/dev/null; then
                /bin/sh "${AGENT_GATE_SH:-$HOME/.claude/hooks/agent-gate.sh}" scheduled "$t_look" \
                    <<<"$payload" 2>/dev/null && t_src=schedule_wakeup
            fi
        fi
        case "$t_hold$t_src" in 1loop_wakeup|1schedule_wakeup) [ "$agent" != claude ] || exit 0 ;; esac
        [ -n "$t_id" ] || t_id=-
        printf -v t_now '%(%s)T' -1 2>/dev/null || t_now=$(now_epoch)
        # Match the prompt against the pending inbound messages.
        v_ok=0; v_for=""; v_from=""; v_sha=""
        inb_keep=""; inb_changed=0
        ents=()
        IFS='|' read -ra ents <<<"$O_INB" || true
        fresh=()
        for i in ${ents[@]+"${!ents[@]}"}; do
            read -r ep sh fr fo _ <<<"${ents[i]}" || true
            if [[ $ep =~ ^[0-9]{1,18}$ ]] && [[ $sh =~ ^[0-9a-f]{40}$ ]] \
               && [ $((t_now - 10#$ep)) -le "$INBOUND_TTL" ] && [ $((10#$ep - t_now)) -le 60 ]; then
                fresh+=("$i")
            fi
        done
        m=-1
        if [ "${#fresh[@]}" -gt 0 ] && [ "$t_sys" != sys ]; then
            p_sha=$(prompt_sha1 raw)
            for i in "${fresh[@]}"; do
                read -r ep sh fr fo _ <<<"${ents[i]}" || true
                if [ -n "$p_sha" ] && [ "$sh" = "$p_sha" ]; then m=$i; break; fi
            done
            # tmux's paste-buffer (without -r) turns LF into CR, so a
            # multi-line message can reach the prompt with CR or CRLF line
            # ends while tmux-mcp hashed it with LF: try that form too, only
            # when the raw hash missed.
            if [ "$m" -lt 0 ]; then
                p_sha2=$(prompt_sha1 lf)
                if [ -n "$p_sha2" ] && [ "$p_sha2" != "$p_sha" ]; then
                    for i in "${fresh[@]}"; do
                        read -r ep sh fr fo _ <<<"${ents[i]}" || true
                        if [ "$sh" = "$p_sha2" ]; then m=$i; p_sha=$p_sha2; break; fi
                    done
                fi
            fi
            if [ "$m" -lt 0 ] && [ -n "$t_pre" ]; then
                for i in "${fresh[@]}"; do
                    read -r ep sh fr fo _ <<<"${ents[i]}" || true
                    if [ "$fr" = "$t_pre" ]; then m=$i; break; fi
                done
            fi
            if [ "$m" -ge 0 ]; then
                read -r ep sh fr fo _ <<<"${ents[m]}" || true
                # The handle reaches tmux argv (and the event log) only as
                # [A-Za-z0-9_.-]: tmux-mcp writes it, but a trailing `;` in
                # an argv element would end the command list.
                v_from="${fr//[^A-Za-z0-9_.-]/}"
                v_ok=1; v_from="${v_from:--}"; v_for="${fo:-agent}"; v_sha="${p_sha:-$sh}"
                [ "$v_for" = user ] || v_for=agent
            fi
        fi
        # KEYED BY AN AGENT (2026-12-20): tmux-mcp's send_keys typed into this
        # box within KEYED_TTL (@agent_keyed "<epoch> <from>"). No hash can
        # follow keys typed one name at a time or over several calls, so any
        # prompt no stamp matched is that agent's, whatever its text. Used
        # up here (k_used); a stale one goes too.
        k_used=0
        if [ -n "$O_KEYED" ]; then
            read -r k_ep k_fr _ <<<"$O_KEYED" || true
            k_used=1
            if [ "$v_ok" = 0 ] && [ "$t_sys" != sys ] && [[ $k_ep =~ ^[0-9]{1,18}$ ]] \
               && [ $((t_now - 10#$k_ep)) -le "$KEYED_TTL" ] && [ $((10#$k_ep - t_now)) -le 60 ]; then
                k_fr="${k_fr//[^A-Za-z0-9_.-]/}"
                v_ok=1; v_from="${k_fr:--}"; v_for=agent; v_sha=$(prompt_sha1 raw); v_sha="${v_sha:-$(printf '0%.0s' {1..40})}"
            fi
        fi
        # Keep every other FRESH entry; the match and anything stale go.
        if [ "${#ents[@]}" -gt 0 ]; then
            for i in "${!ents[@]}"; do
                [ "$i" = "$m" ] && continue
                case " ${fresh[*]-} " in *" $i "*) inb_keep="${inb_keep:+$inb_keep|}${ents[i]}" ;; esac
            done
            [ "$inb_keep" = "$O_INB" ] || inb_changed=1
        fi
        agent_msg=0
        [ "$v_ok" = 1 ] && [ "$v_for" = agent ] && agent_msg=1
        # Mack's own prompt: not a verified agent message, not a harness
        # wake-up (TURN_JQ's "sys"), and not a /loop or scheduled wake-up or
        # a poll event (its source line) - those are the harness, never Mack.
        # Not `system` as a whole: native auto-continuation is `system`.
        # Nor a prompt that opens "[message from @h]" (t_pre) at all: a peer's
        # whose @agent_inbound entry is stale or missing goes unverified, and
        # must never pass for Mack's.
        # Read by the rate limit's hold and by PAUSE VOIDED, both below.
        p_mack=0
        [ "$agent_msg" = 0 ] && [ "$t_sys" != sys ] && [ -z "$t_pre" ] && p_mack=1
        case "$t_src" in loop_wakeup|schedule_wakeup|poll_event) p_mack=0 ;; esac
        [ "$p_mack" = 0 ] || gate_drop=all   # he typed: no dialog is up
        # @thread_at: when MACK last prompted this window himself (the
        # sidebar's dormant spaces and idle fold, and the Threads spec, read
        # it). Only p_mack's prompt stamps it - a peer's message_agent or a
        # harness wake-up never does - in set_state's one command list
        # below (ss_add: no extra tmux call, no fork). Nor a `system`
        # source (native auto-continuation: Mack typed nothing), for the
        # stamp only - p_mack itself still counts it. Never unset: it is
        # the window's, whatever conversation runs in it.
        if [ "$p_mack" = 1 ] && [ "$t_src" != system ]; then
            ss_add set-option -w -t "$win" @thread_at "$t_now"
        fi
        # RATE-LIMITED AGENTS (see its section): a prompt into a limited
        # window. Held (nothing written: the tab stays paused, no running
        # flicker) while the limit's pause still stands and the reset is
        # ahead - a wake-up, a task-notification or a peer's ping, each of
        # which hits the limit again and re-marks. Mack's own prompt is never
        # held. Otherwise this turn RESUMES the limited work (lim_resume):
        # Mack's, so loud below whoever sent it, and @agent_paused goes (see
        # below for the one stamp kept). @agent_limit itself stays until
        # the outcome (Stop clears, a rate_limit StopFailure re-marks).
        lim_resume=0
        if [ -n "$O_LIMIT" ]; then
            l_r=""; l_t=""; l_e=""
            read -r l_r l_t l_e _ <<<"$O_LIMIT" || true
            [[ $l_r =~ ^[0-9]{1,12}$ ]] || l_r=0
            # A wake-up (task-notification, /loop, schedule, poll event) is
            # held like a peer: only p_mack's prompt is never held.
            l_mack="$p_mack"
            if [ "$l_mack" = 0 ] && [ -n "$O_PAUSED" ] && [ "$((10#$l_r))" -gt 0 ] \
               && [ "$t_now" -lt "$((10#$l_r))" ]; then
                exit 0
            fi
            lim_resume=1
            # Not held: @agent_paused goes in the same command list as the
            # running write, or the clean Stop that follows would read it and
            # end the turn `paused` instead of loud. The one stamp kept: the
            # pause key's own on a window that was WORKING when it was set
            # (newer than the limit's E, state not paused) - its PAUSE can
            # arrive as this very prompt. A void's orphan mark goes with the
            # flag (PAUSE VOIDED).
            if [ -n "$O_PAUSED" ]; then
                if [ "$l_mack" = 1 ] || [ "$O_STATE" = paused ] || [ "$O_PAUSED" = "$l_e" ] \
                   || ! [[ $O_PAUSED =~ ^[0-9]{1,12}$ && $l_e =~ ^[0-9]{1,12}$ ]] \
                   || [ "$((10#$O_PAUSED))" -le "$((10#$l_e))" ]; then
                    ss_add set-option -uw -t "$win" @agent_paused
                    ss_add set-option -uw -t "$win" @agent_pause_voided
                    O_VOIDED=""
                fi
            fi
        fi
        # PAUSE VOIDED (@agent_pause_voided): agent-pause.py's void forgot the
        # saved set, so this window's paused flag is an orphan no RESUME will
        # ever clear. Mack's own prompt ends it: both go in the same command
        # list as the running write, or the clean Stop that follows would read
        # the flag and end the turn `paused` instead of done. A wake-up, a
        # task-notification or a peer leaves both, and its turn ends paused,
        # exactly as under a live pause. The mark is re-checked in the write
        # itself: a press's mark_paused (flag fresh, mark gone) can land
        # between origin_read and it, and that flag is the new pause's.
        if [ -n "$O_VOIDED" ] && [ "$p_mack" = 1 ]; then
            ss_add if-shell -F -t "$win" '#{@agent_pause_voided}' \
                "set-option -uw -t $win @agent_paused ; set-option -uw -t $win @agent_pause_voided"
        fi
        # New turn or the running one? By id; an agent without turn ids
        # (OpenCode, "-") starts a new turn whenever it is not mid-turn.
        t_new=0
        if [ -z "$O_OKIND" ] || [ "$O_OTID" != "$t_id" ]; then
            t_new=1
        elif [ "$t_id" = - ]; then
            case "$O_STATE" in running|needs-input) ;; *) t_new=1 ;; esac
        fi
        if [ "$t_new" = 1 ]; then
            if [ "$lim_resume" = 1 ]; then
                # The turn after a limit picks up MACK's work: loud, prior
                # dropped, no "started by another agent" context - even for
                # agent-pause.py's RESUME, which tmux-mcp stamps for=agent
                # (the manual pause's RESUME precedent, next arm but one).
                ss_add set-option -w -t "$win" @agent_turn_origin "user $t_id -"
                prior_unset "$win"
            elif [ "$t_sys" = sys ] && [ -n "${O_BGOWN:-$O_OKIND}" ]; then
                # A harness wake-up (a background task or subagent reporting
                # back) continues the work of the turn that launched it:
                # INHERIT its origin. That is @agent_bg_owner when a held Stop
                # recorded whose work is out - an agent turn may have run in
                # between, and Mack's own background result must still be
                # loud - else the current origin. A quiet turn's background
                # work stays quiet; Mack's stays loud.
                t_inh="${O_BGOWN:-$O_OKIND}"
                if [ "$t_inh" = user ]; then
                    ss_add set-option -w -t "$win" @agent_turn_origin "user $t_id -"
                    prior_unset "$win"
                else
                    t_ifrom=-
                    [ "$O_OKIND" = agent ] && t_ifrom="${O_OFROM:--}"
                    ss_add set-option -w -t "$win" @agent_turn_origin "agent $t_id $t_ifrom"
                    # An agent turn whose quiet finish already restored
                    # (prior consumed) is waking up for its background work:
                    # the window's state now is again the one to come back to.
                    if [ -z "$O_PSTATE" ]; then
                        case "$O_STATE" in running|"") ;; *) prior_save "$win" ;; esac
                    fi
                fi
            elif [ "$agent_msg" = 1 ] && [[ $O_RESULT == *" paused" ]] && [ "$O_OKIND" = user ]; then
                # The RESUME (or a ping) after a pause that stopped MACK's
                # own turn: tmux-mcp stamps agent-pause.py's messages
                # for=agent, but the work this turn picks up is his, and he
                # must hear when it finishes. Loud, prior dropped. (A pause
                # that stopped an agent-started turn keeps that turn's quiet
                # finish and its prior: the next arm.)
                ss_add set-option -w -t "$win" @agent_turn_origin "user $t_id -"
                prior_unset "$win"
            elif [ "$agent_msg" = 1 ]; then
                ss_add set-option -w -t "$win" @agent_turn_origin "agent $t_id $v_from"
                prior_save "$win"   # the attention state to come back to
                ss_add set-option -uw -t "$win" @agent_for_user
                ctx_from="$v_from"
            else
                ss_add set-option -w -t "$win" @agent_turn_origin "user $t_id -"
                prior_unset "$win"
            fi
        else
            # Same turn. Mack typing into an agent's turn makes it his
            # (upgrade only, never back); a harness wake-up changes nothing.
            # So does a turn resuming limited work (RATE-LIMITED AGENTS).
            if [ "$O_OKIND" = agent ] && { [ "$lim_resume" = 1 ] || \
               { [ "$agent_msg" = 0 ] && [ "$t_sys" != sys ]; }; }; then
                ss_add set-option -w -t "$win" @agent_turn_origin "user $O_OTID -"
                prior_unset "$win"
            fi
            # A verified message mid-turn may yet run as its own turn (Claude's
            # split case): remember it, with its <for>, for that Stop.
            if [ "$v_ok" = 1 ]; then
                # Oldest first, at most 8 with this one.
                ents=()
                IFS='|' read -ra ents <<<"$O_SEEN" || true
                n=${#ents[@]}
                [ "$n" -gt 7 ] && ents=("${ents[@]:$((n - 7))}")
                seen_new=""
                for e in ${ents[@]+"${ents[@]}"}; do seen_new="${seen_new:+$seen_new|}$e"; done
                seen_new="${seen_new:+$seen_new|}$t_now $v_sha $v_from $v_for"
                ss_add set-option -w -t "$win" @agent_inbound_seen "$seen_new"
            fi
        fi
        [ "$k_used" = 1 ] && ss_add set-option -uw -t "$win" @agent_keyed
        if [ "$inb_changed" = 1 ]; then
            if [ -n "$inb_keep" ]; then ss_add set-option -w -t "$win" @agent_inbound "$inb_keep"
            else ss_add set-option -uw -t "$win" @agent_inbound; fi
        fi
        # A quiet restore's log mark never outlives it into a new turn (no
        # watcher tick in between, or a deploy window): free, same call.
        ss_add set-option -uw -t "$win" @agent_quiet
        # Mack has spoken: a held Stop's stash (HELD DETAIL) is history.
        ss_add set-option -uw -t "$win" @agent_held_detail
        # DELEGATED CHILDREN: a new turn is not the held one; its own Stop
        # decides again whether children hold it (@agent_kids_hold).
        ss_add set-option -uw -t "$win" @agent_kids_hold
        # THE SETTLE VERDICT was the last turn's word: ANY turn start drops
        # it, a harness wake-up's included (one that ends by interrupt has no
        # Stop to say again); a turn that ends normally republishes it.
        ss_add set-option -uw -t "$win" @agent_settle
        # ASKS WHILE WORK IS OUT: a REAL prompt (not a harness wake-up, the
        # same "sys" test as the origin above) starts the turn an ask is
        # scoped to (agent-turn-asks --since: a peer's message counts, as
        # its transcript rule does). Mack's own prompt also answers whatever
        # ask he saw: the next one raises even if it reads the same. Only
        # p_mack's prompt is Mack replying (2026-12-05): a verified agent
        # message is not, nor an unverified "[message from @h]" one (a
        # peer's or the progress relay's channel message), which would
        # otherwise make the open ask he saw read unseen again.
        if [ "$t_sys" != sys ]; then
            ss_add set-option -w -t "$win" @agent_turn_start "$t_now"
            if [ "$p_mack" = 1 ]; then
                ss_add set-option -uw -t "$win" @agent_ask_seen
                # (Not a native auto-continuation: he typed nothing.)
                [ "$t_src" = system ] || ss_add set-option -uw -t "$win" @agent_ask_open
            fi
            # PROGRESS (@agent_progress, "<pct> <epoch> <turn_start> <until>
            # <label>", the agent's own % done toward handing back): Mack's
            # own prompt is a new ask, so the last number goes, in this same
            # command list. A peer's message, a harness wake-up and the
            # native auto-continuation (Mack typed nothing: @thread_at's
            # test) keep it: the work it measures is still the same. So does
            # Mack's prompt while background work is still out
            # (@agent_workflow, @agent_pending: a "thanks" answered in one
            # line with no tool call would leave a working row with no
            # number, and nothing to hang a reminder on, 2026-12-04): the
            # number ages to stale by itself and the next report replaces
            # it. Decided inside the command list, on the window as it is
            # then: no extra read. Its ETR deadline (@agent_progress_eta)
            # goes with it, and so does the seed's mark
            # (@agent_progress_seed: tmux-mcp writes a new seed for the new
            # job itself, after this).
            if [ "$p_mack" = 1 ] && [ "$t_src" != system ]; then
                ss_add if-shell -F -t "$win" '#{&&:#{==:#{@agent_workflow},},#{==:#{@agent_pending},}}' \
                    "set-option -uw -t $win @agent_progress ; set-option -uw -t $win @agent_progress_eta ; set-option -uw -t $win @agent_progress_seed"
            fi
        fi
        # ASKER GATE (see heartbeat and Stop), 2026-12-04: a turn Mack did
        # not start himself (a subagent's hand-back, a <task-notification>,
        # a peer's message) says nothing about a SUBAGENT's open permission
        # gate: that dialog is still on screen waiting for him. Agent T went
        # needs-input on a subagent's gate at 16:48, a second subagent's
        # hand-back turned it `running` at 16:54 and it never came up as
        # NEEDS YOU. So a needs-input whose asker is a subagent stands
        # (detail and asker kept); the turn's bookkeeping above still lands
        # in the same command list. The asker's own PostToolUse re-arms
        # `running` as before. Mack's own prompt still leaves it.
        #   A RAISED ASK (@agent_ask_bg, ASKS WHILE WORK IS OUT) stands the
        # same way, 2026-12-05: its asker is "main", but it is a question to
        # MACK, and a wake-up, a hand-back or a peer's (or the progress
        # relay's) message answers nothing - the window @2 lost "Desk
        # section: ..." to a relay message 5 s after raising it. Only Mack's
        # own prompt (p_mack) or a newer ask ends it (heartbeat and done
        # keep it too). A main PERMISSION gate still goes: that turn moved on.
        #   A subagent's gate he has LOOKED at stands too (seen_sub_gate), as
        # the idle + @agent_pending it is, the stamp renewed.
        gate_holds=0
        if [ "$p_mack" != 1 ]; then
            case "$(window_state "$win")" in
                needs-input)
                    case "$(tmux show-options -wqv -t "$win" @agent_ask_from 2>/dev/null || true)" in
                        ''|main) [ -z "$(tmux show-options -wqv -t "$win" @agent_ask_bg 2>/dev/null || true)" ] \
                                     || gate_holds=1 ;;
                        *) gate_holds=1 ;;
                    esac ;;
                idle) if seen_sub_gate "$win"; then gate_holds=2; fi ;;
            esac
        fi
        if [ "$gate_holds" = 1 ]; then
            set_state "$win" needs-input
        elif [ "$gate_holds" = 2 ]; then
            pend_op=set
            set_state "$win" idle
        else
            take_detail running run
            set_state "$win" running
        fi
        if [ -n "$ctx_from" ] && [ "$ss_wrote" = 1 ]; then
            # The model is told why nobody will be watching for its finish,
            # and how to flag Mack when it should. A handle reaches the JSON
            # only as [A-Za-z0-9_.-].
            ctx_h="${ctx_from//[^A-Za-z0-9_.-]/}"
            if [ -n "$ctx_h" ] && [ "$ctx_h" != - ]; then ctx_who="@$ctx_h"; else ctx_who="another agent"; fi
            printf '{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"%s"}}\n' \
                "This turn was started by a message from $ctx_who, not by Mack. Mack will not be notified when you finish — his tab stays as it was. If your result needs Mack's own attention or a decision from him, call the tmux MCP tool \`notify_user\` with a one-line reason before you finish (fallback: run \`~/.config/tmux/scripts/agent-notify-user.sh \\\"<reason>\\\"\`). Don't use it for routine replies to $ctx_who." >&3 2>/dev/null || true
        elif [ "$p_mack" = 1 ] && { [ "$agent" = claude ] || [ "$agent" = codex ]; }; then
            # (JSON hook context; the JSON above and this line never print
            # together.) CODEX takes the same hookSpecificOutput
            # additionalContext from its UserPromptSubmit hook as a developer
            # message (the origin line above, seen in a 0.171 rollout:
            # rollout-2026-12-03T09-16-08-01a23ce8…, 2026-12-14).
            ccpage_note || true
        fi
        [ "$gate_holds" = 2 ] || clear_pending "$win"
        # After the state write (it is what the user is waiting to see),
        # before the summary (which reads what the detector just decided).
        drift_update "$payload" || true
        compose_summary "$win" "$(extract_summary "$payload")" "$payload"
        ;;
    needs-approval)
        # MODE NAME IS HISTORICAL — it is the argument ~/.claude/settings.json
        # passes, and it now means "blocked on the user", approval or question
        # alike. Always assert: focusing a window is not answering its prompt.
        # The focus hook (clear-current) discharges attention states → idle
        # once seen, so a prompt is never silently lost by switching away.
        # Approvals and questions are ONE yellow state since 2026-08-21.
        # They arrive through the same events, and of the two events that
        # describe a single gate only one can name which kind it is — so
        # telling them apart painted a question red twice in two days. There
        # is nothing left to get wrong: both mean "waiting on you", and the
        # tab name still says which session.
        #
        # EXCEPT when the prompt lands in front of the user's eyes: the
        # window active in a client and WezTerm frontmost. Then it is
        # discharged exactly as clear-current would a moment later - idle,
        # with @agent_pending stamped so the heartbeat re-arms `running`
        # once the answered turn resumes. Switching away first still gets
        # the yellow, so a prompt is never silently lost.
        #
        # Detail: PermissionRequest names the tool (perm, or ask for
        # AskUserQuestion); the Notification half of the same gate names
        # nothing ("note"), so it must not overwrite the richer detail its
        # twin already wrote — one extra read, only on that event. If it lands
        # first, its "needs your permission to use <Tool>" stands in until the
        # PermissionRequest replaces it.
        #
        # ASKER GATE (see heartbeat): record whose gate this is, in the
        # state's own command list - the PermissionRequest's agent_id (a
        # subagent's prompt, let through the subagent guard above), else
        # "main". ONLY the PermissionRequest writes it. The Notification twin
        # (the "note" detail) never names an agent - Claude builds it without
        # one, whoever asked - so it leaves @agent_ask_from exactly as it is:
        # after its PermissionRequest, that one's asker stands; landing first,
        # the gate has no asker (the old any-tool-call rule) until the
        # PermissionRequest arrives and records it. Hooks here are never
        # dropped for arriving late, so the twin that loses the ordering race
        # still lands its write.
        take_detail needs-approval perm
        ask_from=""
        # GROK has no PermissionRequest: its permission Notification (a
        # "note", naming no tool) is the whole gate, and the only event that
        # can name the asker (its subagentType, else main). So it records
        # one, or any agent's tool call would re-arm over the open prompt.
        if [ "$dkind" != note ] || [ "$agent" = grok ]; then
            ask_from=main
            if [ -n "$JQ" ] && [ -n "$payload" ]; then
                # Grok's subagent is its subagentType (GROK, hb_who).
                if [ "$agent" = grok ]; then
                    ask_from=$("$JQ" -r "$GROK_SUB_JQ" <<<"$payload" 2>/dev/null || true)
                elif [ "$agent" = codex ]; then
                    # A routed subagent's gate (CODEX SUBAGENTS ON THE
                    # PARENT'S TAB): marked, so its answer's tool call
                    # reaches this tab too.
                    ask_from="$CX_SUB"
                    if [ -n "$CX_SUB" ]; then
                        mkdir -p "$CXSUB_DIR" 2>/dev/null && : > "$CXSUB_DIR/$CX_SUB" 2>/dev/null || true
                    fi
                else
                    ask_from=$("$JQ" -r '.agent_id // empty' <<<"$payload" 2>/dev/null || true)
                fi
                # Same charset the heartbeat compares in; also keeps a
                # trailing ';' out of tmux argv.
                ask_from="${ask_from//[^A-Za-z0-9_.-]/}"
                ask_from="${ask_from:-main}"
            fi
            prompt_mint "$win" "$ask_from"   # looked at or not
        fi
        na_note=""
        if [ "$dkind" = note ]; then
            # The kind, and all gate_twin needs, in one tmux call: a line for
            # each option that is set. The list's has a leading space; with
            # no list only the first line (the kind) matters: a state in its
            # place, the kind unset, reads as no kind.
            na_o=$(tmux show-options -wqv -t "$win" @agent_detail_kind \; \
                        show-options -wqv -t "$win" @agent_prompt_open \; \
                        show-options -wqv -t "$win" @agent_state \; \
                        show-options -wqv -t "$win" @agent_detail 2>/dev/null || true)
            na_kind="${na_o%%$'\n'*}"; na_gate=""; na_state=""; na_det=""
            case "$na_kind" in " "*) na_kind=""; na_o=$'\n'"$na_o" ;; esac
            case "$na_o" in
                *$'\n '*)
                    na_o="${na_o#*$'\n'}"; na_gate="${na_o%%$'\n'*}"
                    na_o="${na_o#*$'\n'}"; na_state="${na_o%%$'\n'*}"; na_det="${na_o#*$'\n'}" ;;
            esac
            [ "$agent" = grok ] || na_note="$na_state+"
            # (A raised ask's `ask` - ASKS WHILE WORK IS OUT - is no twin of
            # this gate: the gate replaces it, detail and asker both; the
            # asker stays unknown until its PermissionRequest lands.)
            case "$na_kind" in
                perm) dkind="" ;;
                ask)
                    dkind=""
                    if [ -n "$(tmux show-options -wqv -t "$win" @agent_ask_bg 2>/dev/null || true)" ]; then
                        dkind=perm
                        ss_add set-option -uw -t "$win" @agent_ask_from
                    fi ;;
                *) dkind=perm ;;
            esac
        fi
        na_view=0
        if viewing_now; then na_view=1; fi
        # A Notification that RAISES the gate, not the twin of one standing:
        # a dialog with no PermissionRequest (a sandbox network request), or
        # one looked at and left. Which is unknown, so no nonce names it, and
        # it counts as open (`note~`). On a gate standing, or one Mack is
        # looking at (idle), its twin changes nothing; one that comes late or
        # names something else is no twin (gate_twin): the gate may have been
        # denied, which fires no hook, and this be the next dialog.
        na_new=0
        case "$na_note:$na_view" in
            :*) ;;
            needs-input+:*|idle+:1) gate_twin "$na_gate" "$na_kind" "$na_det" || na_new=1 ;;
            *) na_new=1 ;;
        esac
        if [ "$na_new" = 1 ]; then
            prompt_add "$win" note~-
            ss_add "${PA[@]}"
        fi
        if [ "$na_view" = 1 ]; then
            pend_op=set; seen_op=1   # in the state's own command, as clear-current
            # Mack is looking at the window: a done/needs-input saved for an
            # agent turn's quiet restore is seen now too (AGENT-ORIGINATED
            # TURNS; red is not discharged by being watched).
            case "$(tmux show-options -wqv -t "$win" @agent_prior_state 2>/dev/null || true)" in
                done|needs-input) ss_add set-option -w -t "$win" @agent_prior_state idle ;;
            esac
            set_state "$win" idle
            [ "$ss_wrote" = 1 ] || tmux set-option -w -t "$win" @agent_pending "$(now_epoch)" 2>/dev/null || true
        else
            # (A discharged prompt needs no asker: idle + @agent_pending is
            # consumed by whichever heartbeat comes first, as before.)
            [ -z "$ask_from" ] || ss_add set-option -w -t "$win" @agent_ask_from "$ask_from"
            # A gate replaces a raised ask (ASKS WHILE WORK IS OUT) standing
            # on this needs-input: it is no longer that ask.
            ss_add set-option -uw -t "$win" @agent_ask_bg
            set_state "$win" needs-input
        fi
        ;;
    failed)
        # The turn itself died (529, overloaded). RED, and red now means
        # exactly this — nothing is waiting on an answer, something broke.
        # Loud in any turn, agent-originated included: a failure is never
        # quiet (AGENT-ORIGINATED TURNS). The turn result and the dropped
        # prior ride in the state's own command list.
        stop_fields
        # RATE-LIMITED AGENTS: a usage limit is not a failure. The payload
        # names the error but carries no reset time; the transcript's last
        # main-thread rate_limit record does (tail -n 200, grep-narrowed:
        # transcripts run to hundreds of MB). A model limit (Fable's
        # model_requires_usage_credits) or a record with no resetsAt is type
        # `model`, R 0: only Mack can fix it, in his own words.
        # COPILOT and AGY (kind_limit): their failure's own text says so
        # (copilot's errorOccurred error, agy's Stop ERROR error); the
        # payload is already the rewritten one, its `error` that text.
        if { [ "$agent" = copilot ] || [ "$agent" = agy ]; } && [ -n "$JQ" ] && [ -n "$payload" ]; then
            kl_t=$("$JQ" -r '.error // "" | tostring | .[0:2000] | gsub("[\\r\\n\\t]"; " ")' <<<"$payload" 2>/dev/null || true)
            printf -v kl_now '%(%s)T' -1 2>/dev/null || kl_now=$(now_epoch)
            if [ -n "$kl_t" ] && kind_limit "$agent" "$kl_t" "$kl_now"; then
                limit_mark "$win" "$KL_R" "$agent" "$KL_TXT" "$s_id"
                exit 0
            fi
        fi
        if [ -n "$JQ" ] && [ -n "$payload" ]; then
            lm_head=$("$JQ" -r '(.error | if type == "object" then (.type // .error // "") else (. // "") end
                                 | tostring | .[0:40] | gsub("[\\r\\n]"; " ")),
                                (.last_assistant_message // "" | tostring | .[0:600] | gsub("[\\r\\n]"; " "))' \
                      <<<"$payload" 2>/dev/null || true)
            lm_err="${lm_head%%$'\n'*}"
            if [ "$lm_err" = rate_limit ] && [ "$agent" = grok ]; then
                # GROK (see RATE-LIMITED AGENTS): rate_limit is a usage limit
                # only when its text says so. errorDetails is optional, so the
                # final message (the "Turn failed: ..." line) is read too.
                # Grok's own usage-limit words ("status 429", free-usage,
                # "rolling 24-hour") decide outright; otherwise a capacity
                # error (503, 529, "capacity", "overloaded") is the red
                # failure below, a bare 429 / usage limit / quota is the
                # limit, and text that says neither is a failure too.
                lm_det=$("$JQ" -r '[.error_details, .errorDetails,
                                    (.error | if type == "object" then (.message // null) else null end),
                                    .last_assistant_message, .lastAssistantMessage]
                                   | map(select(. != null) | tostring | .[0:2000]) | join(" ")
                                   | ascii_downcase | gsub("[\\r\\n]"; " ")' <<<"$payload" 2>/dev/null || true)
                lm_own='status 429|free-usage|rolling 24'
                lm_cap='(^|[^0-9])(503|529)([^0-9]|$)|capacity|overload'
                lm_use='(^|[^0-9])429([^0-9]|$)|usage[ _-]?limit|quota'
                if [[ $lm_det =~ $lm_own ]] || { ! [[ $lm_det =~ $lm_cap ]] && [[ $lm_det =~ $lm_use ]]; }; then
                    limit_mark "$win" 0 grok "Grok limit · resets over 24h" "$s_id"
                    exit 0
                fi
            elif [ "$lm_err" = rate_limit ] && [ -z "$MASTER" ]; then
                lm_lam=""
                case "$lm_head" in *$'\n'*) lm_lam="${lm_head#*$'\n'}" ;; esac
                lm_r=0; lm_raw=""; lm_api=""; lm_text=""
                if [ -n "$s_tp" ] && [ -f "$s_tp" ]; then
                    lm_out=$(tail -n 200 "$s_tp" 2>/dev/null | grep -F '"rate_limit"' \
                        | "$JQ" -Rrn "$DETAIL_JQ$LIMIT_JQ" 2>/dev/null || true)
                    { IFS= read -r lm_r; IFS= read -r lm_raw; IFS= read -r lm_api; IFS= read -r lm_text; } <<<"$lm_out" || true
                fi
                [ -n "$lm_text" ] || lm_text=$(printf '%s' "$lm_lam" | "$JQ" -Rr "$DETAIL_JQ"'clean' 2>/dev/null | head -n 1 || true)
                printf -v lm_now '%(%s)T' -1 2>/dev/null || lm_now=$(now_epoch)
                if [ "$lm_api" = model_requires_usage_credits ] || ! [[ $lm_r =~ ^[1-9][0-9]{0,11}$ ]]; then
                    lm_r=0; LIM_TY=model
                    # "You've reached your Fable limit. Run /usage-credits to
                    # continue or switch models with /model." -> "Fable limit
                    # · /model to switch"; any other wording stands as written.
                    lm_re='reached your ([A-Za-z0-9][A-Za-z0-9 ._-]{0,30}) limit'
                    if [[ $lm_text =~ $lm_re ]]; then
                        LIM_TXT="${BASH_REMATCH[1]} limit · /model to switch"
                    elif [ "$lm_api" = model_requires_usage_credits ]; then
                        LIM_TXT="model limit · /model to switch"
                    else
                        LIM_TXT="${lm_text:-usage limit}"
                    fi
                else
                    limit_type "$lm_raw" "$lm_r" "$lm_now"
                    limit_text "$lm_r" "$LIM_TY" "$lm_now"
                fi
                limit_mark "$win" "$lm_r" "$LIM_TY" "$LIM_TXT" "$s_id"
                exit 0
            fi
        fi
        # Any other failure is an outcome: it ends a limit the window still
        # carries (a resumed turn that died, or a failure while still
        # limited), with the limit's own pause flag. One read, failures only.
        lf=$(tmux display-message -p -t "$win" "x#{@agent_limit}${US}#{@agent_limit_lifted}${US}#{@agent_paused}" 2>/dev/null || true)
        case "$lf" in
            "x"*"$US"*"$US"*)
                lf="${lf#x}"
                lf_lim="${lf%%"$US"*}"; lf="${lf#*"$US"}"
                limit_end "$win" "$lf_lim" "${lf%%"$US"*}" "${lf#*"$US"}" ;;
        esac
        turn_result_add "$win" "$s_id" loud failed
        prior_unset "$win"
        ss_add set-option -uw -t "$win" @agent_held_detail   # HELD DETAIL
        ss_add set-option -uw -t "$win" @agent_kids_hold     # DELEGATED CHILDREN
        spawn_ready "$win"                                   # EXTERNAL SUBAGENTS
        take_detail failed fail "turn failed"
        set_state "$win" failed
        spawn_deliver
        ;;
    done)
        # CODEX: A STOP THE INBOX CONTINUES (2026-12-15, U1's codex-inbox).
        # When a peer's message is waiting at a turn's end, codex-inbox
        # answers this same Stop with decision "block": the turn goes on
        # (no task_complete). It runs in ANOTHER hooks.json group
        # (codex-progress-hook), maybe in parallel, so its answer may not be
        # on disk yet. cx_inbox_cont says: 0 this Stop was blocked (its
        # .continuing marker touched since this hook began) - the turn goes
        # on: no done, no page; 2 undecided (messages waiting, or an older
        # marker the inbox may be about to remove); 1 no inbox continuation.
        # Undecided: this hook writes nothing now and re-runs itself,
        # detached, once the inbox has decided (at most CX_INBOX_WAIT s, the
        # inbox's own 2 s budget plus slack), with the same payload.
        if [ "$agent" = codex ] && [ -z "$CX_SUB" ] && [ -z "${AGENT_TAB_CX_INBOX_DONE:-}" ]; then
            cx_ic=0; cx_inbox_cont "$AGENT_TAB_OWNER_SESSION" "$HOOK_T0" || cx_ic=$?
            case "$cx_ic" in
                0) exit 0 ;;
                2) cx_inbox_defer; exit 0 ;;
            esac
        fi
        # When the session's next schedule fires (0: it did not say), for the
        # next prompt's SCHEDULED PROMPTS look. In the Stop's own command list.
        if [ "$agent" = claude ]; then
            t_sn=""
            [[ $payload != *'"session_crons"'* || $payload == *'"session_crons":[]'* ]] || [ -z "$JQ" ] \
                || t_sn=$("$JQ" -r '[.session_crons[] | .next_fire_at // 0] | select(. != []) | min / 1000 | floor' <<<"$payload" 2>/dev/null || true)
            case "$t_sn" in
                ''|*[!0-9]*) ss_add set-option -uw -t "$win" @agent_sched_next ;;
                *) ss_add set-option -w -t "$win" @agent_sched_next "$t_sn" ;;
            esac
        fi
        # A turn that ended WAITING on work it launched has not finished, and
        # this tab must not say it has. Mack's call, 2026-08-21, after the tab
        # went green while CuaNotch went amber for the same session at the same
        # moment: a pending background agent or a live workflow keeps the tab
        # running. The rule lives in agent-bg-pending, which the notch's hook
        # calls too — a duplicated ALGORITHM is not something check-invariants
        # can compare the way it compares duplicated constants, so there is
        # exactly one copy of it and two callers.
        bg_pending=0
        if [ "$agent" = grok ]; then
            # GROK says so in the Stop itself: backgroundTasks lists what is
            # in flight. The same program judges it (--grok-stop, the payload
            # on stdin), so the notch and this tab agree: a shell or subagent
            # is out; a MONITOR is not (nobody waits on it - a lone one held
            # the tab running for good when this counted `length`), nor an
            # entry whose status says it ended, nor sessionCrons. Without
            # the program: the old count, monitors left out.
            if [ -n "$payload" ] && [ -x "$BG_PENDING" ]; then
                "$BG_PENDING" --grok-stop <<<"$payload" >/dev/null 2>&1 && bg_pending=1
            elif [ -n "$JQ" ] && [ -n "$payload" ]; then
                bg_n=$("$JQ" -r '(.backgroundTasks // .background_tasks // [])
                                 | if type == "array" then map(select((type == "object" and (.type | ascii_downcase? // "") == "monitor") | not)) | length
                                   elif type == "object" then length else 0 end' \
                       <<<"$payload" 2>/dev/null || true)
                case "$bg_n" in ''|0|*[!0-9]*) ;; *) bg_pending=1 ;; esac
            fi
        elif [ "$agent" = agy ]; then
            # AGY says so in the Stop too: fullyIdle false = background tasks
            # still out (COPILOT AND AGY's donebg). Held `running`; the
            # watcher releases it once the conversation's step store shows
            # nothing in flight (agy_status), or the next Stop lands.
            bg_pending=$agy_bg
        elif [ "$agent" = codex ]; then
            # CODEX BACKGROUND WORK (agent-core-lib.sh codex_bg_scan): a
            # background terminal still running or a spawned subagent still
            # out, read from this thread's rollout - the same function the
            # watcher's hold and release ask. Held `running` with the gear;
            # the watcher finishes it `done` once both are gone (codex
            # starts no wake-up turn for them). One show-options, a tail
            # and an awk, on codex Stops only.
            cb_roll=$(tmux show-options -wqv -t "$win" @agent_rollout 2>/dev/null || true)
            codex_bg_scan "$cb_roll"
            [ "$((CB_TERM + CB_KIDS))" -eq 0 ] || bg_pending=1
        elif [ "$agent" != copilot ] \
             && [ -n "$JQ" ] && [ -n "$payload" ] && [ -x "$BG_PENDING" ]; then
            # (copilot: no transcript_path, so no background check - skip
            # the three reads, COPILOT AND AGY.)
            bg_tp=$("$JQ" -r '.transcript_path // empty' <<<"$payload" 2>/dev/null || true)
            bg_sid=$("$JQ" -r '.session_id // empty' <<<"$payload" 2>/dev/null || true)
            bg_cwd=$("$JQ" -r '.cwd // empty' <<<"$payload" 2>/dev/null || true)
            if [ -n "$bg_tp" ] && "$BG_PENDING" "$bg_tp" "$bg_sid" "$bg_cwd"; then
                bg_pending=1
            fi
        fi
        # DELEGATED CHILDREN (KIDS, agent-session-lib.sh): a BUSY live child
        # of this window (running, asking, paused, or not started yet) is its
        # work still out, the same as a background subagent's - held
        # `running` with its gear, through the same branches below
        # (@agent_bg_owner, the ask check, a quiet turn's prior), and
        # stamped @agent_kids_hold so the watcher finishes it (done) once the
        # last one is done. Asked only of a window with @agent_kids set (it
        # came with the `watched` read: a plain agent pays nothing), and then
        # on the children as they are NOW: one kids_reconcile (a
        # list-windows -a), because two children's reconciles racing can
        # leave @agent_kids stale. Its write, if any, fixes that too. A
        # failed read falls back to the option.
        # EXTERNAL SUBAGENTS: any live parent, an INTERMEDIATE child included
        # (@agent_kids_sub, its own subtree), not only a root. Children that
        # are all paused hold it too; the watcher then drains it to `paused`.
        kids_hold=0
        if [ -n "$KIDS_KIDS$KIDS_SUB" ]; then
            kids_busy_n="${KIDS_SUB#* }"
            [ -n "$KIDS_SUB" ] || kids_busy_n="${KIDS_KIDS#* }"
            if [ "$KIDS_OK" = 1 ] && kids_reconcile 2>/dev/null; then
                kids_busy_n=$(( ${KIDS_RUN[$win]:-0} + ${KIDS_PAUSE[$win]:-0} ))
            fi
            case "$kids_busy_n" in ''|0|*[!0-9]*) ;; *) kids_hold=1; bg_pending=1 ;; esac
        fi
        # ASKER GATE (see heartbeat), 2026-10-21: the MAIN agent's reply
        # ending says nothing about a SUBAGENT's gate - a background one can
        # still be waiting on Mack after it - so a needs-input whose asker is
        # a subagent id stands through this Stop (CuaNotch 0083845 keeps its
        # row `input` the same way). It is held exactly like background work,
        # because that is what it is: an asking subagent is work still out.
        # So the Stop takes the bg_pending branches below (turn result,
        # @agent_bg_owner, a quiet turn's prior kept) with the state that
        # holds being the gate (sd_hold) instead of `running`, and the gate's
        # perm/ask detail kept instead of the reply's. When the subagent's
        # gate is answered its own heartbeat re-arms `running`, which is the
        # state this Stop would have held anyway, and the existing drain
        # takes it from there: the watcher's release when the work is gone,
        # or the wake-up turn's own Stop. Two reads, on Stop only.
        #   A RAISED ASK still open (@agent_ask_bg: a wake-up's or a peer's
        # turn ran over it, see the running arm) stands through this Stop
        # too (ask_open): with work still out it is held like the gate
        # above, without it the turn ends needs-input with the ask's detail
        # - never done/idle, which would drop Mack's question. Not counted
        # as work out (bg_pending stays the agent's own).
        #   A subagent's gate he has LOOKED at is held the same way, as the
        # idle + @agent_pending it is (sd_hold idle, 2026-12-22): exactly what
        # a look right after a held Stop leaves.
        sd_hold=running
        ask_open=0
        case "$(window_state "$win")" in
            needs-input)
                case "$(tmux show-options -wqv -t "$win" @agent_ask_from 2>/dev/null || true)" in
                    ''|main) [ -z "$(tmux show-options -wqv -t "$win" @agent_ask_bg 2>/dev/null || true)" ] \
                                 || { sd_hold=needs-input; ask_open=1; } ;;
                    *) sd_hold=needs-input; bg_pending=1 ;;
                esac ;;
            idle) if seen_sub_gate "$win"; then sd_hold=idle; bg_pending=1; fi ;;
        esac
        # Any stash of an earlier held Stop is this Stop's to replace.
        ss_add set-option -uw -t "$win" @agent_held_detail
        # set_state for a Stop held by background work: `running`, or the
        # standing subagent gate with its own detail - this Stop's detail
        # (its reply, or a notify_user reason) stashed for when the gate
        # ends (HELD DETAIL, see held_detail_take).
        set_held() {
            if [ "$sd_hold" != running ]; then
                [ -z "$dkind" ] || ss_add set-option -w -t "$win" @agent_held_detail "$dkind"$'\t'"$dtext"
                dkind=""; dtext=""
            fi
            [ "$sd_hold" != idle ] || pend_op=set
            set_state "$win" "$sd_hold"
        }
        # ask_newer: this Stop's marker line (ask_clean) over an OPEN raised
        # ask (ask_open), work out or not: raised in its place. A different
        # line is a new event with its own @agent_since (needs-input ->
        # needs-input writes none), so a look at the old one does not count
        # as seeing it. In front of Mack's eyes it is seen as it lands (A
        # LOOK): the NEW line becomes @agent_ask_seen, seen_at stamped, and
        # the Stop is an ordinary seen one, held or idle.
        ask_newer() {
            if viewing_now; then
                seen_op=1
                ss_add set-option -w -t "$win" @agent_ask_seen "$ask_clean"
                ss_add set-option -w -t "$win" @agent_ask_open 1
                if [ "$bg_pending" -eq 1 ]; then set_state "$win" running; else set_state "$win" idle; fi
                return 0
            fi
            if [ "$ask_clean" != "$O_DT" ]; then
                ss_add set-option -w -t "$win" @agent_since "$(now_epoch) needs-input"
            fi
            ask_raise "$win" "$ask_clean"
            set_state "$win" needs-input
        }
        # The detail is the Stop's either way: even a turn held `running` by
        # background work has a final message worth showing.
        take_detail done done "turn finished"
        # AGENT-ORIGINATED TURNS: loud or quiet? The Stop carries the id of
        # the turn's UserPromptSubmit; an id nobody announced is Claude's
        # split case or a harness wake-up, settled from the transcript row.
        origin_read "$win"
        stop_fields
        # STOP SETTLE: is the next turn already queued? (turn_result_add
        # writes the answer beside @agent_turn_end.) Not over a pause flag:
        # that turn end is `paused` whatever follows.
        s_next=0
        if [ "$agent" = claude ] && [ "$s_id" != - ] && [ -z "$O_PAUSED" ] && queue_waiting "$s_tp"; then
            s_next=1
        fi
        # RATE-LIMITED AGENTS: a turn that finished is past its limit. The
        # limit and its lifted stamp go in this Stop's command list; so does
        # @agent_paused while it is still the limit's own (a held wake-up
        # whose turn got through after all - a cswap switch lifted the limit
        # early): that pause was the limit's, so this finish is an ordinary
        # one, not `paused`. A manual pause stamped since stands.
        # A Stop for the very turn the limit was marked from (codex may run
        # its Stop hook for the failed turn after the watcher marked it) is
        # that limit, not a finish: left alone.
        if [ -n "$O_LIMIT" ] && [ "$s_id" != - ] && [[ $O_RESULT == "$s_id limited "* ]]; then
            exit 0
        fi
        # CODEX has no failure hook, but runs its Stop for a turn that ended
        # on a usage limit: the rollout's last task_complete, for THIS turn,
        # says so (usage_limit_exceeded). Marked here, so the verdict lands
        # with the Stop (CuaNotch reads @agent_turn_result within 2 s); the
        # watcher's rollout reconcile stays the backstop for a task_complete
        # written after this hook ran. One show-options and a bounded tail
        # (codex_limit_parse), on codex Stops only.
        # The same read finds a FAILED codex turn (any other `error` on this
        # turn's task_complete: server_overloaded, model_not_found, ...):
        # cx_failed, ended below as the failed mode ends Claude's StopFailure.
        cx_failed=0
        if [ "$agent" = codex ] && [ "$s_id" != - ]; then
            cx_roll=$(tmux show-options -wqv -t "$win" @agent_rollout 2>/dev/null || true)
            if [ -n "$cx_roll" ]; then
                printf -v lm_now '%(%s)T' -1 2>/dev/null || lm_now=$(now_epoch)
                codex_limit_parse "$cx_roll" "$lm_now"
                if [ "$CL_HIT" = 1 ] && [ "$CL_TID" = "$s_id" ]; then
                    limit_text "$CL_R" codex "$lm_now"
                    limit_mark "$win" "$CL_R" codex "$LIM_TXT" "$s_id"
                    codex_limit_hit "$win" "$CL_R" "$s_id" "$cx_roll"   # agent-core-lib.sh: the account side
                    exit 0
                fi
                [ "$CL_ERR" = 1 ] && [ "$CL_TID" = "$s_id" ] && cx_failed=1
            fi
            # A FAILED TURN IS PAGED ONCE (2026-12-14): the watcher can have
            # ended this very turn `failed` from the rollout before codex ran
            # this Stop (its turn end names the turn: "<e> <id> failed").
            # Recorded already: nothing to write, nothing to page again.
            if [ "${O_TEND#* }" = "$s_id failed" ]; then
                exit 0
            fi
            # ...and at the SAME moment (review 2026-12-15): both may have
            # read no failure yet. The failure is CLAIMED in one tmux call,
            # compare-and-set on @agent_fail_turn (the watcher's failed
            # writes carry the same condition and set it in their own
            # if-shell): the server runs one command at a time, so exactly
            # one writer finds the turn unclaimed; @agent_fail_by says who.
            if [ "$cx_failed" = 1 ]; then
                [[ $s_id =~ ^[A-Za-z0-9_.-]{1,128}$ ]] || exit 0
                cx_by=$(tmux if-shell -F -t "$win" "#{!=:#{@agent_fail_turn},$s_id}" \
                            "set-option -w -t $win @agent_fail_turn $s_id ; set-option -w -t $win @agent_fail_by i$$" \; \
                            display-message -p -t "$win" 'x#{@agent_fail_by}' 2>/dev/null || true)
                [ "$cx_by" = "xi$$" ] || exit 0
            fi
        fi
        limit_end "$win" "$O_LIMIT" "$O_LIFTED" "$O_PAUSED"
        [ "$LIM_UNPAUSED" = 0 ] || O_PAUSED=""
        if [ "$cx_failed" = 1 ]; then
            # The failed mode's write (loud, prior and holds dropped, a
            # child's result ready), the error's text as the detail
            # (codex_error_text's charset).
            turn_result_add "$win" "$s_id" loud failed
            prior_unset "$win"
            ss_add set-option -uw -t "$win" @agent_kids_hold     # DELEGATED CHILDREN
            spawn_ready "$win"                                   # EXTERNAL SUBAGENTS
            dkind=fail; dtext="${CL_ETXT:-turn failed}"
            set_state "$win" failed
            spawn_deliver
            exit 0
        fi
        # THE SETTLE VERDICT (@agent_settle): this reply's, set or unset in
        # this Stop's command list, whichever way the Stop goes below (held,
        # quiet, paused or loud: the sidebar gates it on safe_to_close).
        settle_publish
        # EXTERNAL SUBAGENTS: an agent-spawn child's reply.md (see child_reply).
        child_reply "$win"
        s_cls=user; s_unseen=0
        if [ -n "$O_OKIND" ] && [ "$s_id" = "$O_OTID" ]; then
            s_cls="$O_OKIND"
        else
            s_unseen=1
            if [ "$agent" = claude ] && [ "$s_id" != - ] && [ -n "$s_tp" ] && [ -f "$s_tp" ] && [ -n "$JQ" ]; then
                s_cls=$(split_classify "$s_id" "$s_tp")
                # A wake-up continues the current turn's origin (unknown:
                # loud). Record it, so the next event of this turn agrees.
                if [ "$s_cls" = inherit ]; then
                    # From whoever's background work is out, as in running.
                    s_cls="${O_BGOWN:-${O_OKIND:-user}}"
                    if [ -n "$O_BGOWN$O_OKIND" ]; then
                        s_ifrom=-
                        [ "$s_cls" = agent ] && [ "$O_OKIND" = agent ] && s_ifrom="${O_OFROM:--}"
                        ss_add set-option -w -t "$win" @agent_turn_origin "$s_cls $s_id $s_ifrom"
                    fi
                fi
            fi
        fi
        # SPLIT CASE, MACK'S PROMPT (split_classify `mack`): a prompt he
        # queued ran as this turn with no UserPromptSubmit, so the running
        # arm never saw him answer, nor stamped @thread_at: stamped here with
        # the time he sent it, not now (agent-tab asks "did he type since?").
        # It answers an open raised ask here: the Stop is an ordinary
        # one again (sd_hold running; leaving needs-input drops ask_bg and
        # ask_from in set_state), and the line he saw is forgotten, as his prompt would have done. The ask check is skipped
        # for this Stop (ask_skip): @agent_turn_start was never moved for
        # this prompt, so --since would find the marker he just answered,
        # and it moves now for the Stops after it. (An ask he only LOOKED at
        # is closed already: its line stays in @agent_ask_seen, which keeps
        # the same marker quiet, and a new question still raises.)
        ask_skip=0
        if [[ $s_cls == mack* ]]; then
            s_sent="${s_cls#mack}"; s_sent="${s_sent# }"
            s_cls=user
            ss_add set-option -uw -t "$win" @agent_ask_open
            [[ $s_sent =~ ^[0-9]{10}$ ]] && ss_add set-option -w -t "$win" @thread_at "$s_sent"
            if [ "$ask_open" = 1 ]; then
                ask_open=0; sd_hold=running; ask_skip=1
                ss_add set-option -uw -t "$win" @agent_ask_seen
                ss_add set-option -w -t "$win" @agent_turn_start "$(now_epoch)"
            fi
        fi
        s_quiet=0
        if [ "$s_cls" = agent ]; then
            if [ -n "$O_FORUSER" ]; then
                # The agent flagged Mack (notify_user): a normal loud finish,
                # with its reason as the detail.
                r=$(reason_detail "$O_FORUSER")
                [ -z "$r" ] || { dkind=done; dtext="$r"; }
            else
                s_quiet=1
            fi
        fi
        # ASKS WHILE WORK IS OUT (see its section): a Stop held `running` by
        # background work asks the decider whether the turn asked Mack. Its
        # marker is the agent saying so outright, so it makes even an
        # agent-started turn loud (as notify_user does). EXPLICIT ONLY: no
        # marker, no ask - nothing guesses from the reply any more. A
        # subagent's standing gate (sd_hold) or a pause already decides what
        # the window shows: not asked there. Nor for grok: the decider reads
        # Claude transcripts, and Grok's transcript_path is not one.
        # An open raised ask (ask_open) is asked again, work out or not: a
        # NEWER ask replaces it (ask_newer). Not after Mack's split-case
        # answer (ask_skip, above).
        ask_hit=0; ask_line=""; ask_clean=""
        if { { [ "$bg_pending" -eq 1 ] && [ "$sd_hold" = running ]; } || [ "$ask_open" = 1 ]; } \
           && [ "$ask_skip" = 0 ] && [ -z "$O_PAUSED" ] && [ -n "$JQ" ] \
           && [ "$agent" != grok ] && [ "$agent" != copilot ] && [ "$agent" != agy ]; then
            ask_since="$O_TSTART"
            ask_run "$ASK_SYNC_BUDGET" --marker-only ${ask_since:+--since "$ask_since"} <<<"$payload"
            if [ "$ask_rc" = 0 ]; then
                # Sanitized once; every use below takes this.
                ask_clean=$(ask_detail "$ask_line")
                # The question Mack already saw (@agent_ask_seen; a marker
                # stands through the agent's woken turns): no re-ping, and
                # nothing ask-related written - this Stop is as if unasked.
                if ! ask_seen_same "$ask_clean"; then
                    ask_hit=1; s_quiet=0
                fi
            fi
        fi
        # @agent_bg_owner: a Stop HELD for background work records whose work
        # it is (quiet -> agent, loud -> user; never user -> agent, so Mack's
        # work out under an agent turn keeps its claim); a Stop that is not
        # held clears it - nothing of this turn is out any more.
        if [ "$bg_pending" -eq 1 ]; then
            s_own=user
            [ "$s_quiet" = 1 ] && [ "$O_BGOWN" != user ] && s_own=agent
            ss_add set-option -w -t "$win" @agent_bg_owner "$s_own"
        else
            ss_add set-option -uw -t "$win" @agent_bg_owner
        fi
        # @agent_kids_hold: this Stop is held FOR its children (see KIDS
        # above), in the held state's own command list; every other Stop
        # clears it. The watcher's finish reads it, not its own memory.
        if [ "$kids_hold" = 1 ]; then
            ss_add set-option -w -t "$win" @agent_kids_hold 1
        else
            ss_add set-option -uw -t "$win" @agent_kids_hold
        fi
        # PAUSED (docs/agent-pause.md, "The paused state"): agent-pause.py
        # flagged this window before its PAUSE went out, so this turn end -
        # loud, quiet or flagged for Mack alike - is `paused`: not done, no
        # green, no restore. The PAUSE itself usually arrives as an agent
        # message (often queued mid-turn), and paused beats the quiet finish.
        # Held by background work: still running, and the watcher writes
        # paused when it drains. The prior an agent turn saved is KEPT for
        # after the resume (see prior_save); the log mark never applies.
        if [ -n "$O_PAUSED" ]; then
            turn_result_add "$win" "$s_id" paused
            ss_add set-option -uw -t "$win" @agent_quiet
            if [ "$bg_pending" -eq 1 ]; then
                set_held
            elif [ "$ask_open" = 1 ]; then
                # A raised ask still open (ASKS WHILE WORK IS OUT): only Mack
                # answers it, and a PAUSE is not him. Stay needs-input with
                # the ask line, ask_bg/ask_from/ask_seen untouched; the
                # @agent_paused flag stays too, so RESUME still finds it (it
                # only turns `paused` into idle, never needs-input).
                dkind=""; dtext=""
                set_state "$win" needs-input
            else
                pend_op=unset
                # The flag was read above; agent-pause.py may have cleared it
                # for a resume since (it unsets the flag and turns `paused`
                # into idle in one call). Re-checked INSIDE this command
                # list, which tmux runs as a unit: flag gone -> idle, exactly
                # what the resume would have made of it. Only a window id
                # and fixed words go through if-shell's re-parse.
                ss_add if-shell -F -t "$win" '#{?#{@agent_paused},0,1}' \
                    "set-option -w -t $win @agent_state idle"
                set_state "$win" paused
            fi
            compose_summary "$win" "$(extract_summary "$payload")" "$payload"
            exit 0
        fi
        if [ "$s_quiet" = 1 ]; then
            if [ "$bg_pending" -eq 1 ]; then
                # Held running for its background work, prior kept: the
                # watcher restores it when the work drains (or a wake-up
                # turn's own quiet Stop does).
                # (A seen gate, sd_hold idle, is recorded as the gate it is:
                # "quiet idle" would read as finished.)
                turn_result_add "$win" "$s_id" "quiet ${sd_hold/idle/needs-input}"
                set_held
            elif [ "$ask_open" = 1 ] || { [ "$s_unseen" = 1 ] && [ -z "$O_PSTATE" ]; }; then
                # A split-case turn that never went `running`: there is
                # nothing to restore - leave the window exactly as it is.
                # So for a raised ask still open: the needs-input it stands
                # on IS where this turn leaves it (its prior, if any, is
                # older than the ask: dropped).
                dkind=""; dtext=""
                [ "$ask_open" = 0 ] || prior_unset "$win"
                cur_st=$(window_state "$win")
                turn_result_add "$win" "$s_id" "quiet ${cur_st:-idle}"
                [ "$cur_st" = running ] || spawn_ready "$win"
                set_state "$win" "${cur_st:-idle}"
            else
                prior_restore "$win"
                # EXTERNAL SUBAGENTS: the quiet follow-up a parent sent ends
                # here with the prior's own @agent_since - @agent_turn_end
                # is what says the turn is over (the abby-delegate wait hang).
                turn_result_add "$win" "$s_id" "quiet $R_STATE"
                spawn_ready "$win"
                # The watcher's event log describes this transition as the
                # reply it was ("↩ replied to @from"), not as a fresh finish
                # carrying the restored detail; it consumes the mark.
                ss_add set-option -w -t "$win" @agent_quiet "${O_OFROM:--}"
                set_state "$win" "$R_STATE"
            fi
            spawn_deliver
            compose_summary "$win" "$(extract_summary "$payload")" "$payload"
            exit 0
        fi
        turn_result_add "$win" "$s_id" loud
        ss_add set-option -uw -t "$win" @agent_quiet   # never logged as a reply
        prior_unset "$win"
        if [ "$bg_pending" -eq 1 ]; then
            if [ "$ask_hit" = 1 ] && [ "$ask_open" = 1 ]; then
                ask_newer
            elif [ "$ask_hit" = 1 ] && viewing_now; then
                # In front of his eyes: seen as it lands (still running).
                seen_op=1
                ss_add set-option -w -t "$win" @agent_ask_seen "$ask_clean"
                ss_add set-option -w -t "$win" @agent_ask_open 1
                set_held
            elif [ "$ask_hit" = 1 ]; then
                ask_raise "$win" "$ask_clean"
                set_state "$win" needs-input
            else
                set_held
            fi
            compose_summary "$win" "$(extract_summary "$payload")" "$payload"
            exit 0
        fi
        # Don't tint a window the user is looking at — they saw it finish.
        # Watched AND WezTerm frontmost (see viewing_now): a watched window
        # in a backgrounded terminal was the one way to miss a finish.
        # DELEGATED CHILDREN: a live child (@agent_child) finishes the same
        # way, as SEEN - idle, @agent_seen_at stamped, its `done` detail
        # kept - never an unseen green and never a finish of its own (the
        # notch acks it like any seen finish): its parent is the one that
        # finishes, once its last running child stops. THE MASTER likewise.
        spawn_ready "$win"                                   # EXTERNAL SUBAGENTS
        if [ "$ask_open" = 1 ] && [ "$ask_hit" = 1 ]; then
            ask_newer       # a newer ask from this turn replaces it
        elif [ "$ask_open" = 1 ]; then
            # A raised ask still open (see sd_hold): this turn ends on it,
            # its detail kept.
            dkind=""; dtext=""
            set_state "$win" needs-input
        elif [ -n "$KIDS_CHILD$MASTER" ] || viewing_now; then
            seen_op=1
            set_state "$win" idle
        else
            set_state "$win" "done"
        fi
        spawn_deliver
        clear_pending "$win"
        compose_summary "$win" "$(extract_summary "$payload")" "$payload"
        ;;
    recheck)
        # Judge this tab's label now (by hand, to run the tabs through new
        # rules, say). Claude tabs, and only one with a drift state: with no
        # notes on the conversation there is nothing to judge by. stdin: a
        # payload with session_id, transcript_path and cwd; TMUX_PANE: the
        # tab's pane. Its state and everything else about it stay as they are.
        [ "$agent" = claude ] || exit 0
        [ -z "$KIDS_SPAWN" ] || export AGENT_SPAWN_ID="$KIDS_SPAWN"
        drift_update "$payload" "" 1 || true
        compose_summary "$win" "$(extract_summary "$payload")" "$payload"
        ;;
    clear)
        # SessionEnd reasons clear/resume are immediately followed by a new
        # SessionStart in the same pane — clearing would just flicker.
        if [ -n "$JQ" ] && [ -n "$payload" ]; then
            reason=$("$JQ" -r '.reason // empty' <<<"$payload" 2>/dev/null || true)
            case "$reason" in clear|resume) exit 0 ;; esac
        fi
        # AGENT SLEEP (agent-sleep.sh, docs/agent-tab-indicator.md): sleep set @agent_asleep
        # on this window BEFORE it SIGTERMed the agent, so this SessionEnd is
        # the sleep, not an exit. The tab must keep reading as the same idle
        # agent (its state, kind, since, title, detail, parent/spawn links):
        # nothing is cleared and no reconcile runs. The agent's next
        # SessionStart (the wake) unsets the marker (idle, below). $win is the
        # dying agent's own pane's window, the one the marker is on.
        if [ -n "$(tmux show-options -wqv -t "$win" @agent_asleep 2>/dev/null || true)" ]; then
            exit 0
        fi
        clear_state "$win"
        # DELEGATED CHILDREN: a child that ended leaves its parent's counts
        # and drops its link (the agent it named is gone; an agent started
        # here next is nobody's child), and with it agent-spawn's identity
        # and an ex-child's orphan label (EXTERNAL SUBAGENTS: the registry
        # keeps the record). A parent that ended has no state now, so the
        # reconcile below starts its children's orphan grace (kids_plan:
        # orphaned for good once it stays stateless KIDS_ORPHAN_GRACE s). A
        # SessionEnd for /clear or --resume exited above: both keep them.
        # (Not in clear_state: codex's session switch runs that on a
        # child's first hook, and the identity must survive it.) One call,
        # whoever ended: SessionEnd is rare, and an orphan's label is not in
        # the `watched` read.
        tmux set-option -uw -t "$win" @agent_parent \; \
             set-option -uw -t "$win" @agent_parent_pane \; \
             set-option -uw -t "$win" @agent_kid_since \; \
             set-option -uw -t "$win" @agent_kid_orphan \; \
             set-option -uw -t "$win" @agent_kid_orphan_at \; \
             set-option -uw -t "$win" @agent_kid_startup \; \
             set-option -uw -t "$win" @agent_spawn_id \; \
             set-option -uw -t "$win" @agent_spawn_task \; \
             set-option -uw -t "$win" @agent_spawn_mode 2>/dev/null || true
        kids_now
        ;;
    *)
        echo "Usage: agent-tab-indicator.sh <idle|running|heartbeat|needs-approval|subagent-stop|failed|done|interrupt|settle|recheck|reconcile|clear|clear-current> [claude|codex|opencode|grok|copilot|agy]" >&2
        # exit 0, not 1: codex treats a hook's exit status as a GATE (see the
        # header), so a typo'd mode in hooks.json would block every codex
        # event rather than just failing to paint a tab. A silently inert
        # indicator is a far better failure than a wedged agent; the usage
        # line still goes to stderr for anyone running this by hand.
        exit 0
        ;;
esac
