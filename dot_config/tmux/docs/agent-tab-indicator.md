# Agent tab indicator

Each tmux tab (window) reflects the state of the AI agent (Claude Code,
Codex CLI, OpenCode, Grok Build, GitHub Copilot CLI or Google's Antigravity
CLI, agy) running inside it, rendered through the
Catppuccin status bar:

For Codex 0.160 and newer shared-server launches, see
[Codex terminal ownership](codex-terminal-ownership.md). Hooks use a verified
thread-to-client binding; the server's inherited `TMUX_PANE` is not authoritative.

Each tab carries **three independent channels**:

| Channel | Surface | Says |
|---|---|---|
| **number chip** | `@catppuccin_window_*_color` | *motion* — is this window in flight? |
| **tab body** | `@catppuccin_window_*_background` | *attention tier* — does it want you? |
| **glyph slot** | `@catppuccin_window_*_text` | *the exception* — a job the chip can't describe |

**One source (2026-12-05).** The formats never derive status from the raw
options any more. `agent-status serve` (the agent-state crate, contract
§5.1/§5.3) publishes per window `@agent_tint` (`fail` / `ask` / `done`: the
body), `@agent_motion` (`1`: the chip pulses), `@agent_glyph` (`gear` /
`limit` / `paused` / `cua` / `ask`: the slot), plus `@agent_show`,
`@agent_loud` and `@agent_busy`; the tab formats, spaces.conf's rollups and
the space picker only look those up, so the tab bar, the sidebar and the
pause toast cannot disagree. The states below are agent-status's `show`
values; the rows name the raw trigger only for orientation. Behaviour that
moved to the shared rule: a needs-you Mack has already seen (a seen gate, a
seen raised ask) stays needs-you but QUIET (stock body, a still yellow `◉`
`#f9e2af` in the slot, no pulse); `done` with the pause key's flag is
`paused` (`⏸`, not green); a held turn (a blocked Stop, Claude's own busy
status) is `working` (pulses); a `@agent_cua` left over after the turn ended
is ignored (no mouse, no pulse; `done` + that tail is plain done); a parent
whose busy children are all paused shows `⏸`; an asking child tints its
parent without dropping the parent's own mark. A seen ask is still an OPEN
ask everywhere else (Mack's rule: it stays listed until he answers, seeing
it only makes it quiet): the space's dot (`@space_need` counts `@agent_show`
needs-you), "N needs you" in the space picker and NEEDS YOU all keep it, and
a child at a seen gate asks its root (`@agent_kids_ask`, the `?` mark) as
agent-status's `kids.ask` does. The tab bar only RENDERS: the
publisher's lifecycle and latency are in §2 ("The publisher").

**Publisher down.** No fallback derivation: if no `agent-status serve` has
been alive for ~20 s (binary missing, or it will not stay up) the watcher
sets the global `@agent_status_down`, and every agent tab (`@agent_state`
set) draws stock (no tint, no chip pulse, crust ink off) with a red `!` in
its glyph slot in place of any status mark; the space rollups (dot, glyph)
go blank and the watcher stops raising the pulse for `@agent_motion`. Stale
verdicts must not read as current. The flag clears as soon as a publisher
answers. Plain shells are unaffected; the stash tint and the snooze mark
are not statuses and stay.

State by state (unselected tab):

| State | Trigger | Chip | Body | Glyph |
|---|---|---|---|---|
| *(none)* | no agent process in the window | blue, solid | stock | — |
| `idle` | agent open, not working | blue, solid | stock | — |
| `working` | agent mid-turn, a held turn, or own background work / busy children out | **pink `#f5c2e7` ↔ blue `#89b4fa`, 1 s** | stock | — |
| `running` + cua | agent driving an app | **pink ↔ blue** | stock | blue `󰍽` pulsing |
| *background workflow* | a Claude Workflow, or a background subagent (the Agent tool), still running after the turn ended | **pink ↔ blue** | stock (green "done" tint suppressed — it isn't really finished) | teal `󰒓` pulsing |
| `needs-you`, loud | waiting on you: a permission gate or a question (`needs-approval` survives only as the hook MODE name) | crust (yellow digit) | yellow `#f9e2af` | — |
| `needs-you`, seen | the same ask after Mack looked at it (a seen gate: idle + `@agent_pending`) | blue, solid | stock | yellow `◉` `#f9e2af`, still |
| `failed` | the turn itself died (`StopFailure`: 529, overloaded) | crust (red digit) | red `#f38ba8` | — |
| `done` | turn finished | crust (green digit) | green `#a6e3a1` | — |
| `paused` | a turn end while the pause key's `@agent_paused` is set (see "Paused" in §6); also `done`/`idle` still carrying that flag, and a parent whose busy children are all paused | blue, solid | stock | electric violet `⏸` `#7f6bff`, still |
| `limited`: `paused` (or `idle`) + `@agent_limit` | **rate-limited**: a usage limit ended the turn (Claude `StopFailure` `rate_limit`, a Codex `usage_limit_exceeded`), or that limit has lifted and the agent waits for Mack (`@agent_limit_lifted`); see §7 | blue, solid | stock | peach `󱎫` `#fab387`, still (one colour for limited and lifted) |
| *back from a snooze* | any tab (agent or not) its alarm woke (`@snooze_back`, set by `stash.sh wake` / `closed-tabs.sh wake`), until a client lands on it; see docs/spaces.md "Back from a snooze" | — (its state's) | stock | peach `󰀠` `#fab387`, still, lowest in the slot; label peach too on an untinted tab |
| any | agent has a conversation title | — | — | tab name = `project/short-title`, else `#W` |

**The selected tab never pulses**: solid peach `#fab387` for every ambient state (idle/running/cua/workflow). You are looking at it — the terminal itself is the progress indicator. Attention states still force the chip to crust even when selected, because the digit's fg *is* the bright body tint and needs a dark chip to read; focusing a prompt is not answering it.

**Priorities.** Chip: attention (any `@agent_tint`) beats motion — a permission prompt raised mid-workflow is a yellow tab with a *still* chip. A turn that ended with work out is `working`, never `done`, so it pulses like any other in-flight window. Glyph (`@agent_glyph`, agent-status's order): `󰒓` workflow > `󱎫` rate limit > `⏸` paused > `󰍽` cua > `◉` seen ask, then `󰀠` back from a snooze > nothing; a gear or mouse pulses only with `@agent_motion` (`󰀠` is not an attention tier: no tint, no pulse, never NEEDS YOU or the glow); on a tinted tab the glyph goes crust and stops pulsing (teal on yellow is unreadable, and a tab at maximum urgency doesn't need a second animation).

**The glyph slot is exclusive, and the gear wins on purpose.** A session that is both driving an app *and* running a background workflow shows only the gear. That asymmetry with CuaNotch is deliberate — in the notch a workflow is an *overlay* that composes with the state, so its popup row renders both (blue dot + teal gear, "done ⚙ workflow"), and a tab has one 2-cell slot. The gear is the one that must survive: it is the **only** carrier of "a fleet is still out", and it outlives the turn, so without it a finished-looking tab silently hides live work. The mouse is a *refinement* of a signal already on screen — cua only happens mid-turn, so the chip is already pulsing "in flight"; suppressing the mouse costs detail, suppressing the gear would cost the fact. Rendering both (4 cells) was considered and rejected: it doubles the width jitter for a rare combination, and the notch popup is the disclosure surface for exactly this (glow = urgency, tab/wings = roster, popup = detail).

There is deliberately **no "an agent lives here" marker** — the old mauve `󰚩` robot is gone, and so is the `●` that marked attention states (the body tint already says it, in three distinguishable hues; the same dot on all three added nothing but 2 cells). An idle agent tab is just a stock blue tab; presence stays legible from the tab *name*, which reads `project/short-title` for agent windows and `#W` (zsh, nvim…) for everything else.

Blue is both catppuccin's resting chip accent and the computer-use hue. On the chip blue reads as "at rest", so the pink↔blue pulse reads as working↔resting rather than as a third state — and computer use moves to the `󰍽` glyph. Glyphs still never blink between two hues (they'd read as another state mid-pulse); only the chip does, and only because its second hue means "nothing happening".

Tabs are **not** width-stabilised: the glyph slot's 2 cells appear and vanish with the workflow/cua flags. Those flip once per workflow rather than once per turn, so reserving a blank on every agent window would pad the common case to pay for the rare one.

**Seen-it semantics:** focusing a tinted tab discharges it to `idle`
(`after-select-window` → `clear-current`). And a `done` or `needs-input`
that lands while you are *looking at that tab* — its window active for a
client (`#{window_active_clients}` > 0) **and** WezTerm frontmost
(`lsappinfo`) — never tints at all (2026-08-25, Mack's ask): the hook
discharges it on arrival, and the watcher re-checks once a second for the
other order (tint landed while WezTerm was behind something, then you
Cmd-Tabbed back without changing tabs, which fires no select hook). A
discharged `needs-input` stamps `@agent_pending` exactly as `clear-current`
does, so the heartbeat re-arms `running` when the answered turn resumes (and
only then: see **A seen gate** under **Asker gate**).
Before this, `done` skipped its tint on the watched test alone — a watched
window in a backgrounded terminal was the one way to miss a finish — and
`needs-input` was always asserted. Switching away before the prompt lands
still gets the yellow. Red is never discharged by the *watched-on-arrival*
test — a dead turn is not answered by being looked at — but focusing the tab
(`clear-current`, `needs-*|failed`) does discharge it like any other tint.

## Architecture

Two per-window tmux user options are the single source of truth:

- `@agent_state` — `idle | running | needs-input | failed | done | paused` (unset = no agent)
- `@agent_since` — `"<epoch> <state>"`: when the state last changed. Stamped by the hook's `set_state` at the transition itself, in the same tmux command list as `@agent_state` so the watcher can never snapshot one without the other (and unset by `clear_state`), because a watcher tick can take 4–6 s and a `done→running→done` inside one tick otherwise kept the old stamp. The watcher stays the backstop for every other writer (seen-it discharge, stuck-running reconcile, idle seed, GC): it compares the live state with the stored stamp each tick, leaves a matching stamp alone, so restarts lose nothing; unset with the state. Read by `agent-jump.sh` (oldest-first order) and the `prefix e` roster's elapsed column.
- `@agent_summary` — short conversation title
- `@agent_workflow` — `1` while a background Claude Workflow is in flight (else unset); set by the watcher, orthogonal to `@agent_state`
- `@agent_cua` — `1` while the agent is driving an app through cua-driver (lingers up to `CUA_LIVE`, 60 s); set by the watcher
- `@agent_rollout` — codex only: the thread's rollout path, stashed by the indicator so the watcher can tell a live turn from an interrupted one
- `@agent_kind` — `claude | codex | opencode | grok | copilot | agy`: whose hooks drive the window. Written by any indicator hook that writes state or detail (in the same command list), unset with the state by `clear_state` and the watcher GC. Never written by the focus hook or a no-op heartbeat. Before any hook has fired (Codex's first hook waits for the first prompt), the watcher seeds it from the agent process's own comm; it never overwrites a kind that is already set (see the watcher section).
- `@agent_harness` — `abby` or unset: the launcher behind `@agent_kind` when it isn't the agent itself. **abby** (`~/.local/bin/abby`, Claude Code on abliteration.ai) execs plain `claude` with `CLAUDE_CONFIG_DIR=~/.claude-abby`, so its hooks arrive as `<mode> claude` and `@agent_kind` reads `claude`. A claude hook whose `CLAUDE_CONFIG_DIR` has the basename `.claude-abby` (trailing `/` stripped; abby sets the absolute `$HOME/.claude-abby`) writes `@agent_harness abby`; every other hook that writes `@agent_kind` (plain claude, a `cswap run N` profile dir, codex, opencode, grok) unsets it, so a window whose pane goes from abby to plain claude is corrected by its next hook. Read from the hook's environment with bash builtins, and written or unset in the SAME command list as every `@agent_kind` write (`kind_add`): no extra tmux call or fork. Unset with `@agent_kind` by `clear_state` and the watcher GC. Neither agent-birth.conf nor the watcher's comm seed writes it (both see only `claude`), so a fresh abby tab reads `claude` until its `SessionStart` hook (1-3 s). Readers' contract (the sidebar's harness logo): harness = `@agent_harness` if non-empty, else `@agent_kind`, else unknown.
- `@agent_ask_from` — who a `needs-input` is waiting for: the `PermissionRequest` payload's `agent_id` (a subagent's gate) or `main`. Written by `needs-approval` for a `PermissionRequest` (never its `Notification` twin) in the same command list as the state; unset in `set_state`'s command list by any write that *leaves* `needs-input`, by `clear_state`, and by the watcher's viewed discharge and GC. Read by the heartbeat and by `Stop` (see **Asker gate**). Unset while `needs-input` (a gate raised by the `Notification` alone, a window that went yellow before 2026-10-21, a quiet restore) means *no asker*: the old rule, any tool call re-arms.
- `@agent_prompt_nonce`, `@agent_prompt_input_hash` — **which gate this is** (2026-12-21), for an answer sent from somewhere else (the phone's Allow / Deny): the state's stamp and detail move when Mack looks at the tab, and two gates can show the same 80-character detail. **A reader must require all three**: the nonce, and `needs-input`, or idle with `@agent_pending`. No nonce means "can't say which prompt is up": refuse, never guess. The nonce is 16 hex digits (two `$SRANDOM`, no fork; `od` on `/dev/urandom` under bash < 5.1); the hash is the first 32 hex digits of the sha256 of the gate's `tool_input` (compact jq; less a question's `answers` and a command's `description`, which the answering tool call may add or drop), never the input itself; unset when there is no input. Minted by `prompt_mint` in every `needs-approval` that raises a gate (a `PermissionRequest` of any harness, AskUserQuestion included, and grok's permission `Notification`), and by the watcher for the asks no hook raises (agy's approvals, Codex's questions: the hash is of the detail text). **A look keeps them** (idle + `@agent_pending`, the dialog still up). Unset by any other write that leaves the gate, a raised ask (`ask_raise`), a rate limit, `clear_pending`, `clear_state`, the watcher's turn ends and GC, and, for Claude, once its session file (`~/.claude`, `~/.claude-abby` or a `cswap run` profile) has said anything but `waiting` for two ticks (No, Esc, a long allowed tool); counted per gate, from a tick later than its mint, and only once a `waiting` was seen since that mint or it is 10 s old (the file can lag a new dialog). A `cswap run N` profile is `~/.claude-swap-backup/sessions/<N>-<email>/`, with its own `sessions/<pid>.json` (claude_swap/session.py); the directory exists only once `cswap run` has been used. An expiring or consumed `@agent_pending` takes them with it (a Claude dialog still up does not expire, its stamp is renewed: see **Agent slots**): the nonce follows the existing states and never changes them. **Reader:** `agent-ui answer <@id> allow|deny --nonce <value>` (answer.rs) sends only while the window's nonce is that value: read first, then compared again by tmux in the one `if-shell` that carries the keys, beside `@agent_since` and `@agent_detail`. Another nonce, none on the window, or an empty value: exit 3 (`not the prompt you answered · look again`), nothing sent. **A nonce answers once**: that same command first adds it to `@agent_prompt_nonce_spent` (agent-ui's own window option: the last ~8 answered, `.<nonce>.` each) and refuses one already there (exit 3, `that prompt was already answered`). The nonce itself is not unset: its gate stays in `@agent_prompt_open` until the tool ends, and the next `prompt_publish` would bring it back. Any other refusal (tmux not answering too) is exit 1, usage 2 (a build without the flag also says 2). Without `--nonce` it is not looked at.
- `@agent_prompt_open` — every gate that may still be open, newest first, one ` <asker>~<hash>.<nonce>@<mint epoch>` each (PROMPT CORE in agent-core-lib.sh). Dialogs queue (parallel tool calls, a subagent's beside the main agent's), Claude's docs promise no order for their hooks, and a `PermissionRequest` carries no `tool_use_id`; so the nonce is published **only while exactly one gate is open**. tmux edits the list and publishes from it in one command list, so hooks landing at once lose nothing. A gate leaves the list when its asker's tool call with the same input ends (the heartbeat), its subagent stops, the turn ends (the main agent's; a subagent's outlives it), Mack prompts, or the watcher sees no dialog. A gate answered No that lets the turn go on fires no hook: until the watcher's look, the next one has no nonce. A `Notification` that raises a gate itself (a sandbox network request has no `PermissionRequest`; or the twin of a gate Mack looked at and left within 6 s) counts as a `note~` entry: open, never published. Over a gate already open, a `Notification` is that gate's twin only within 10 s of its mint (`GATE_TWIN_MAX`; Claude sends it ~6 s in) and when it names the same tool, or none; else (`gate_twin`) it is a `note~` entry too: the gate may have been denied, which fires no hook, and this be the next dialog. **After applying a change to these scripts, restart the watcher right away**: `tmux run-shell -b "bash ~/.config/tmux/scripts/agent-tab-watcher.sh"` (it ends the old one). A watcher older than the nonce leaves it standing when it moves a window; so a new watcher's first tick takes every published nonce back, by adding a `note~` entry to each window that lists a gate (the gates stay listed, so none of them, and no later one, can be taken for the only one). **Cost:** a hook adds no fork while no gate is listed: a heartbeat, a permission `Notification` and a `SubagentStop` read the list in a tmux call they already made. With one listed, a heartbeat adds a `cat`, and the asker's own call a jq, a sha256sum and at most one tmux write; a `PermissionRequest` adds the jq and the sha256sum; a `Notification` that is no twin adds none (its entry rides in the state's write).
- `@agent_self_tab` — `"<nonce> <settle|park|snooze> <epoch|-> <thread_at>"`: Mack told this agent to settle, park or snooze its own tab, and `agent-tab` (`~/.local/bin`, 2026-12-22; its header is the contract) armed it. Its worker acts once the turn is over, and drops it when Mack typed since (`@thread_at` at or after the arm), on `agent-tab cancel`, a failed turn, or a turn stopped without a Stop (Esc). Set by agent-tab; also unset by the `interrupt` arm, a non-compact `SessionStart` and the session's end.
- `@agent_held_detail` — `"<kind>\t<text>"`: the detail a main-agent `Stop` would have written while a subagent's gate held the window at `needs-input`; written back by the heartbeat (or `subagent-stop`) that ends that gate. Unset by the next prompt, Stop, failure, SessionStart, `clear_state` and the watcher GC (see **Asker gate**).
- `@agent_ask_bg`, `@agent_ask_seen`, `@agent_turn_start` — **Asks while work is out** (2026-10-22). A `Stop` held `running` by background work (agent-bg-pending) asks cua-notch's `~/.local/bin/agent-turn-asks` whether the turn ended asking Mack, synchronously and ONLY for the agent's own marker: `--marker-only --since @agent_turn_start`, SIGTERMed at 300 ms. **Explicit only** (2026-10-26, Mack's call): to be shown as needing him while its work is still out, the agent must run `agent-needs-you "<what>"` right before it ends its turn. There is no model guess any more: the detached full run (agent-turn-asks' copilot model backstop, which judged the last message and raised `needs-input` far too often) is gone, with its `ask-bg` worker, the `@agent_ask_line` stage and `AGENT_TAB_ASK_BG_TIMEOUT`. No marker = the Stop stays `running` and nothing ask-related is written. A marker makes even an agent-started turn loud (as `notify_user` does); a subagent's standing gate or a pause skips all of it. A yes **raises**: `@agent_state needs-input`, `@agent_detail_kind ask`, `@agent_detail` the line (DETAIL_JQ-sanitized), `@agent_ask_from main`, `@agent_ask_bg 1` — in `set_state`'s one command list. **It stands until Mack sees it**: it stays `needs-input`, with its `ask` detail, on every surface until he looks at the tab, types into it (a prompt that is not a wake-up, a hand-back, a task-notification or a peer's/relay's message) or the agent raises a newer one. A turn he did not type runs over it without leaving it (the `running` arm holds it like a subagent's gate), no tool call re-arms it (the heartbeat, the main agent's own included), and that turn's `Stop` ends on it (`ask_open`: held with work out, else `needs-input` instead of done/idle; a newer marker line replaces it with its own `@agent_since`). A **pause** is not him either: a paused `Stop` (the pause key's PAUSE turn, or the woken turn it lands in) keeps the open ask `needs-input` instead of writing `paused`, with `@agent_paused` left set, so RESUME (which only turns a `paused` state idle) finds it and its own turn and `Stop` end on the ask too. A rate limit still replaces it (`limit_mark` writes `paused` with the limit line). Not raised, and nothing ask-related written, when the line equals `@agent_ask_seen` (both sides through the same sanitizer), or while Mack is looking (then the Stop stays `running`, stamped seen, and the line becomes `@agent_ask_seen`). A **look** (`clear-current`, as the focus hook and agent-jump call it, and the watcher's viewed-discharge) **ends it** (Mack, 2026-12-22; from 2026-12-05 to then a look only marked it seen, and a tab he had visited stayed stuck in NEEDS YOU): in one command list it copies `@agent_detail` into `@agent_ask_seen` (only while `@agent_detail_kind` is `ask`), stamps `@agent_seen_at E`, and writes the state the window is really in: `running` while its work is out (`@agent_workflow`, `@agent_bg_owner`) or a turn runs over the ask (agent-status `turn.open`), else `idle`, with no `@agent_pending`. **Except `agent-ask`'s** (`@agent_ask_id`, below): its command is still blocked on the answer and reads a moved state as the ask withdrawn, so a look only marks that one seen, once per ask (guarded in tmux by `needs-input` + `@agent_ask_id`). agent-ui's `answer` (allow/deny) also runs `clear-current`, but only on a `perm` gate, which never carries `@agent_ask_bg`. A seen ask is not re-raised by a later `Stop` with the same line. `@agent_ask_bg` is unset by every write that leaves `needs-input` (`set_state`, `clear_state`, the watcher's discharges, codex turn ends, paused, restores), by a permission gate that lands on it (the gate replaces the ask; a `Notification` twin there writes `perm` and drops the `main` asker), and by the GC; agent-pause.py never counts a `needs-input` window as working, gear or not; the watcher asks agent-bg-pending for a raised ask too, so its gear (`@agent_workflow`) stays true for a background task. `@agent_turn_start` ("<epoch>") is stamped by every prompt that is not a harness wake-up (TURN_JQ's `sys`); **`agent-ask`** (`~/.local/bin`, 2026-12-22; the question tool of the harnesses without one) raises the same ask in the MIDDLE of a turn, while it waits for the phone's answer: from `running` (or idle / done with no `@agent_pending`; over anything else it waits its turn), in one guarded list with `@agent_ask_bg 1`, so tool calls, looks and a `Stop` leave it standing (a look marks it seen). `@agent_ask_id` holds its request's id: the raise and the take-back compare it in the same tmux command, and a second `agent-ask` waits for the first. When the question ends it restores what it replaced (kept in `@agent_ask_was`, `@agent_ask_was_prior`), or what a `Stop` that ended on the open ask would have written (done, paused, a quiet turn's prior, or running while its background work is out); a detached child does so if it was killed. Mack typing into the tab ends the question (exit 4). `@agent_ask_seen` is unset by Mack's own prompt (not a wake-up, not a verified peer message), a non-compact `SessionStart`, `clear_state` and the GC. agent-ui files such a window under NEEDS YOU (`needs-input` beats in-flight) as `◉ asks · ⚙` (`⚙ N` once a writer puts the count in `@agent_ask_bg`'s second word).
- `@agent_ask_open` — **Seen, not answered** (2026-12-22, Mack: "it doesn't need to yell at me but it should stay colored until i've answered it"). `1` from the look that ended a raised ask (the indicator's `clear-current`, a Stop's ask while he is viewing, the watcher's viewed discharge) until his own prompt (one he typed mid-turn too), a newer raised ask, a new session or the GC. Colour only: the library carries it as `owed`, no verdict reads it. The sidebar draws the row where it is (working, open) in the ask's yellow, `asked`, never folded, first in OPEN; the tab bar's label is yellow. NEEDS YOU never lists it. A permission gate he only looked at is not this: it stays `idle` + `@agent_pending`.
- `@thread_at` — `<epoch>`: when **Mack** last prompted this window himself (2026-11-10). (A prompt he queued that ran as its own turn with no UserPromptSubmit is stamped by that turn's `Stop`, with the time he sent it.) Stamped by `running` (UserPromptSubmit) only when the origin classifier's `p_mack` holds: not a verified peer message (`@agent_inbound` match), no `[message from @h]` opener at all, not a harness wake-up (TURN_JQ's `sys`: a `<task-notification>` or a hand-back), and not a `loop_wakeup` / `schedule_wakeup` / `poll_event` source; nor, for this stamp only, a `system` source (native auto-continuation: Mack typed nothing; `p_mack` itself still counts it). A mid-turn prompt of his restamps it. Written with `ss_add`, so it rides `set_state`'s one command list (no extra tmux call, no fork). Never unset by the indicator, `clear_state` or the GC: it belongs to the window, whatever conversation runs in it (a restore or an older window simply has none). Readers: agent-ui's sidebar (a space's last prompt = the max over its agent windows; a dormant space folds to its header, a long-idle agent into the `+K idle` line; a window WITHOUT a stamp counts from its `@agent_since` while it is `idle` (a prompt would have moved it to running since, so that is never older than the real last prompt; a restore restamps it), else as fresh, never dormant or stale; see `agent-ui/src/sidebar/layout.rs`, "Dormant spaces"), and the Threads spec, which reuses exactly this name and meaning.
- `@agent_parent`, `@agent_parent_pane` (written by abby-delegate), the derived `@agent_child`, `@agent_kids`, `@agent_kids_ask` (written only by the kids reconcile, with `@agent_kid_since` on a not-yet-started child) and `@agent_kids_hold` (a Stop held for them) — abby's delegated children, see §8.
- `@agent_asleep` — `"<epoch> <kind> <sid>"`: the tab is **asleep** (agent-sleep.sh, 2026-12-13). Its agent process was terminated to free memory (by the sweep after `@sleep_idle` s idle, or ⌥W `,`); the window, its position, letter, pin and scrollback stay, and its pane shows the sleep viewer (a snapshot of the last screen, "Space Space to wake"); waking resumes the same conversation in that pane. Set by agent-sleep.sh BEFORE its SIGTERM; unset by the next `SessionStart` in the window (the `idle` mode: the wake, or any agent started there) or by sleep giving up. While it is set the tab reads as the same idle agent: the SessionEnd `clear` skips `clear_state` and the parent/spawn unsets entirely, and the watcher holds the window like a fresh birth (no GC streak, no `@agent_*` unset, no NOT STARTED check) for as long as the marker stands. The sleep record (`$XDG_STATE_HOME/agent-sleep/<sid>.json`: kind, sid, cmd, cwd, snapshot, title, the saved window options) is what closed-tabs.sh `close` (⌘W, settle, a park's `close --pin`) uses for the ⌘Z entry, since no process is there to ask; stash.sh classifies a sleeping tab `pin`. Persisted across a tmux restart (resurrect-save.sh `PERSIST_WIN_OPTS`); `agent-sleep.sh restore` re-applies the rest. The tab bar draws a dim `󰒲` after the label (`@agent_asleep_tab` in tmux.conf); agent-status keeps `show=idle` and adds `asleep`.
- `@agent_slot` — decimal integer ≥ 1: the window's sticky number in agent-ui's Option-W menu and sidebar. Held only while the window is in the Active set and visible. Stamped by the indicator's `set_state` when a window enters the Active set, and by the watcher as the backstop; released and repaired only by the watcher (see "Agent slots" in the watcher section).
- `@agent_detail_kind` + `@agent_detail` — what the event that set the state was *about*, for the sidebar (not rendered in the tab bar):

  | Kind | Event | `@agent_detail` |
  |---|---|---|
  | `run` | `UserPromptSubmit` | first non-empty line of the prompt |
  | `perm` | `PermissionRequest` (and `Notification`/`permission_prompt`) | tool name + its most identifying input: `command`, `file_path` (cwd-relative, else `~/…`), `url` (scheme/`www.` stripped), `pattern`, `path`, `query`, `description`… — e.g. `Bash git push origin main`, `Edit scripts/foo.py`, `WebFetch example.com` |
  | `ask` | `PermissionRequest` with `tool_name=AskUserQuestion` | the first question's text |
  | `fail` | `StopFailure` | `<error>: <error_details>` (either half), else `turn failed` |
  | `limit` | `StopFailure` with `error` `rate_limit` (Grok: only a usage limit, not capacity); the watcher's Codex `usage_limit_exceeded` | `weekly limit · resets Tue 1:00 AM`, `session limit · resets 3:30 PM`, `Codex limit · resets Oct 31 11:10 PM`, `Fable limit · /model to switch`, `Grok limit · resets over 24h` (see §7) |
  | `done` | `Stop` | first non-empty line of `last_assistant_message` (Claude, verified 2.1.294; Codex sends the same field); Claude without the field falls back to the last assistant text in the transcript's last 64 KB; else `turn finished` |

  Both are written by `set_state` in the **same tmux command list** as `@agent_state`/`@agent_since`, even when the state itself is unchanged, so a reader never pairs a new state with an older event's detail. Unset by `SessionStart` (except `source=compact`, which fires mid-turn), by `clear_state`, and by the watcher GC; the watcher's codex turn-end reconcile also writes them (`done`/`turn finished`, or unset after an abort; see the watcher section); never touched by the heartbeat (it stays fork-free) or the focus discharge — except the heartbeat that ends a subagent's gate a main-agent `Stop` was held on, which writes that Stop's stashed detail (`@agent_held_detail`, see **Asker gate**). A `Notification` names no tool, so it never overwrites a `perm`/`ask` its `PermissionRequest` twin already wrote (one extra `show-options`, only on that event); landing first, it stands in as `perm <Tool>` parsed from "…permission to use <Tool>". The detail of a `Stop` held `running` by background work is still `done`. Text is untrusted and sanitized in the same jq call that extracts it (one fork per event): one line, no `#` `"` `%`, no control characters (C0, DEL, C1, U+2028/9) and no invisible/bidi controls (U+200B–200F, U+202A–202E, U+2060–2069, U+FEFF, U+061C), whitespace collapsed, leading/trailing `;`/space dropped (a tmux argv element ending in `;` terminates the command list), ≤ 80 code points with a trailing `…` when cut. Every value is sliced (4000, then 1000 code points) *before* any per-character work: unbounded, the sanitizer was quadratic (a 152 KB heredoc took 16 s), which blocks a permission dialog or prompt submission and gets a Codex hook killed at its 10 s timeout, state write included; bounded, a 1 MB payload costs ~20 ms of jq, and a jq failure yields the bare kind, never a lost state write. The detail rides in globals (`dkind`/`dtext`, consumed by the next `set_state`), so every call site stays `set_state "$win" <state>` — cua-notch's `dev/check-invariants` pins `        set_state "$win" failed` verbatim. Values reach tmux only as `set-option` argv: stored verbatim, and `list-windows -F '#{@agent_detail}'` expands them without re-parsing formats inside (checked on a scratch tmux 3.7c server).

**External reader: CuaNotch's tmux-seen ack** (cua-notch 2b0a2ec). When an
agent finishes or asks while the user is looking at its tab, the indicator's
`viewing_now` branch writes `idle` instead of tinting. CuaNotch then
acknowledges its own row at the same moment instead of after its flare grace,
by reading `#{@agent_state} #{@agent_pending} #{@agent_detail_kind}
#{pane_pid} #{@agent_since}` for the row's pane. It relies on these values
staying as they are:
- `@agent_detail_kind` `done` with `@agent_since` `"<epoch> idle"` for a seen
  finish;
- `perm`/`ask`/`note` with `@agent_pending` set for a seen question.

Renaming a detail kind or changing the `@agent_since` format breaks that ack
silently: CuaNotch just falls back to its flare-and-poll. Tell the CuaNotch
team first.

**tmux is the truth for tmux rows, all the time** (agreed 2026-10-13). That
ack only looked within seconds of a transition, so a tab cleared later (a
visit, an ⌥S landing, the watcher's discharge) stayed lit in the notch, and the
notch's ⌥S then found tmux's queue empty and did nothing. Two marks now carry
tmux's verdict:
- **STATE NOTICE.** Every write that changes a window's `@agent_state` posts
  the Darwin notification `com.mackhaymond.tmux.agent-state` (no payload; it
  means "re-read"). The indicator posts from `set_state`/`clear_state`, and the
  watcher posts once per tick after all of that tick's writes. A no-op
  heartbeat posts nothing. `AGENT_STATE_NOTICE` overrides the name, and an
  empty value turns the notice off; the tests set it empty in
  `tests/conftest.py`.
- **`@agent_seen_at "<epoch>"`.** It is stamped in the same tmux command as
  every **discharge**, meaning the user saw the window. That covers the
  `viewing_now` idle of done and needs-approval, `clear-current` (focus, visit,
  `agent-jump.sh jump`), `clear_state`, the watcher's viewed discharge and codex
  viewed done→idle, and its GC. It is never unset, so it outlives
  `clear_state`'s unsets. Non-discharge idles never stamp it: SessionStart, the
  codex interrupt, and the watcher's running→idle un-stick. A missed Stop must
  not read as seen.

CuaNotch reconciles on the notice (debounced), on wake and unlock, at launch,
and on an ⌥S press it can't explain (cua-notch b8d191a). It acks a done or
input row whose pane is idle or unset, according to when `@agent_seen_at` falls
against the row's `state_ts`:
- **a later second:** acked, whatever the kind;
- **the same second, or the second before:** acked only if `@agent_detail_kind`
  names this event (`done` for a done row, `perm`/`ask`/`note` for an input
  row). A gate seen a moment before an unseen finish must not ack the finish.
  That also means a `clear_state` within about 1 s of the event can't ack,
  because it unsets the kind.

Changing the stamp's units (whole epoch seconds) or the detail kinds breaks
this. Tell the CuaNotch team first.

Three components maintain and render them:

### 1. `scripts/agent-tab-indicator.sh` (event-driven)

Invoked as `agent-tab-indicator.sh <mode> <agent>` with the hook's JSON
payload on stdin. Hook processes are children of the agent, so
`TMUX_PANE` identifies the agent's window. Wired into:

**Claude Code** (`~/.claude/settings.json`):

| Hook | Mode |
|---|---|
| `SessionStart` | `idle` (skips `source=compact` — fires mid-turn; a fresh session shows `project/New Session` until the first turn titles it) |
| `UserPromptSubmit` | `running` |
| `PostToolUse`, `PostToolUseFailure` | `heartbeat` (re-arms `running` *only* from `running`/`failed`/`needs-input`, or idle + `@agent_pending`, so a late tool call can't resurrect a finished tab — never from `paused`; from `done`/bare idle only for a claude main-agent tool call whose transcript's last turn mark is "Stop hook feedback", i.e. another Stop hook blocked that stop and the turn went on (**A BLOCKED STOP** in the script); from `needs-input` only for the agent that asked, from `failed` only for the main agent — see **Asker gate** below; never parses stdin — `tool_response` can be huge — and peeks at its first 8 KB only while the window is `needs-input`, `failed` or, for claude, `done`/idle) |
| `PermissionRequest`, `Notification` (matcher `permission_prompt`) | `needs-approval` → `needs-input` (yellow: approvals and questions are one state since 2026-08-21) |
| `SubagentStop` | `subagent-stop` (the asking subagent's end ends its gate; see **Asker gate**) |
| `StopFailure` | `failed` (red) — except `error` `rate_limit`, which marks the window **rate-limited** (`paused` + `@agent_limit`, §7) |
| `Stop` | `done` |
| `SessionEnd` | `clear` (skips reasons `clear`/`resume` — a new SessionStart follows — and any window carrying `@agent_asleep`: that SessionEnd is the sleep's SIGTERM, so `clear_state`, the parent/spawn unsets and the kids reconcile are all skipped and the tab stays the same idle agent) |

Note: only `permission_prompt` notifications tint the tab — Claude's
`idle_prompt` (fired after ~60 s of waiting) is deliberately *not* wired, so
a finished tab stays `done`/green rather than escalating to yellow.

**One gate, one color** (fixed 2026-08-19): `PermissionRequest` and
`Notification`/`permission_prompt` describe the *same* permission gate —
the first is structural (always fires, carries the tool name), the second is
the "look over here" that Claude suppresses while the terminal is focused.
They used to map to `needs-approval` and `needs-input` respectively, so one
gate painted red or amber depending on which event landed first and on whether
you happened to be looking at the window. A permission gate is unambiguously an
approval, so both are red now. The downgrade guard stays: red must still win
when two asks are somehow live at once.

**But `PermissionRequest` is not only about permission** (fixed 2026-08-20,
user-reported: a tab went red "when it asked a question"). Claude Code routes
**`AskUserQuestion`** through the same structural event — captured from a
scratch session driven into a question:

```
mode=needs-approval  evt=PermissionRequest  tool=AskUserQuestion
```

So the previous day's rule was right about the *events* and wrong about the
*tool*. `tool_name` is what separates "approve this action" from "answer this
question": a question has no side effect and carries no risk, it wants a
choice. Painting it red spends the loudest signal on the least urgent thing,
which teaches you to discount red. `is_question_payload` routes
`AskUserQuestion` to yellow `needs-input`; everything else stays red, and a
question still loses to a standing gate.

(Superseded twice since: approvals and questions became ONE yellow state on
2026-08-21, and a failed turn (`StopFailure`) is `failed`, red — red means
*something broke* — never yellow. A usage limit is not a failure at all: it is
the rate-limited `paused`, §7.)

`QUESTION_TOOLS` is deliberately the same identifier used in
`~/.local/bin/cua-notch-agent-hook`, which makes the identical distinction: it
is the grep handle tying the two surfaces together, and a future ask-shaped
tool must be added to **both**. A tool absent from the set defaults to red,
which is the safe direction. The Notification branch is gated the same way even
though no question arrives that way today — matching on the message with
spacing stripped, since Claude renders the tool into prose as "Ask User
Question" and a literal camel-case match would silently fail.

**Codex** (`~/.codex/hooks.json` — native hooks; the legacy `notify` slot
stays untouched for SkyComputerUseClient): `SessionStart` (matcher
`startup|resume`) → `idle`, `UserPromptSubmit` → `running`, `PostToolUse` →
`heartbeat`, `PermissionRequest` → `needs-approval`, `Stop` → `done`,
`SessionEnd` → `clear` (best-effort — codex clamps its SessionEnd hook
timeout to 3s; the watcher still backstops cleanup). **Codex requires
interactive trust approval for new or edited hook entries** — run `codex`
and accept the "Hooks need review" prompt (or `/hooks` in the TUI). Until
approved the hooks silently don't fire (even under `codex exec`) and codex
windows only get watcher-driven `idle` presence. Codex 0.148 hook events:
PreToolUse, PermissionRequest, PostToolUse, PreCompact, PostCompact,
SessionStart, SessionEnd, UserPromptSubmit, SubagentStart, SubagentStop,
Stop — no `Notification`/`StopFailure` hooks. The gaps are covered from the
rollout instead (2026-12-14): a `request_user_input` function_call with no
`function_call_output` yet raises `needs-input` (detail kind `ask`, the
question as detail) after two watcher ticks and clears when answered; a
`task_complete` carrying `"error":{…}` is `failed` (detail = the error
message; the Stop hook does it at once, the watcher backstops a Stop that
landed first); a Stop that another hook blocked (no `task_complete`, the
turn's lines go on) re-arms `running` at the next PostToolUse or watcher
tick. A UserPromptSubmit hook's `additionalContext` reaches codex as a
developer message, so the ccpage pane line is given to codex too.

**OpenCode** (`~/.config/opencode/plugins/tmux-agent-state.js`, auto-loaded
from the plugins directory; OpenCode has no shell hooks). The plugin turns
OpenCode's events into `agent-tab-indicator.sh <mode> opencode` calls with a
Claude-shaped payload on stdin (`session_id`, `cwd`, `prompt`, `tool_name`,
`tool_input`, `last_assistant_message`, `error`, `session_title`, `source`),
so everything downstream (detail kinds, slots, the condenser) is shared:

| OpenCode event | Mode |
|---|---|
| plugin start; a new root `session.created` (no turn running) | `idle` (`source: startup` → `project/New Session`) |
| `chat.message` (root session) | `running`, `prompt` = the message's text parts |
| `session.status` busy/retry for a root with no turn yet | `running` (no prompt) |
| `tool.execute.after` (any session) | `heartbeat`, at most one per 2 s |
| `permission.asked` (any session, shown on the root's tab) | `needs-approval`, `tool_name` = the permission (`Bash`, `Edit`, …), `tool_input` = `command`/`file_path`/`pattern` → `perm` detail |
| `question.asked` (any session) | `needs-approval` with `tool_name: AskUserQuestion` and the questions → `ask` detail |
| `permission.replied`, `question.replied`, `question.rejected` | `heartbeat` (unthrottled; re-arms `running`) |
| root idle (`session.status` idle / `session.idle`, once per turn) | `done` with the last assistant message's text; `interrupt` if the turn ended in `MessageAbortedError` (Esc); nothing after a `failed`, and nothing while another root's turn still runs in the pane |
| `session.error` (root, not an abort) | `failed`, `error` = the error's message |
| `session.updated` (root) with a new real title | `reconcile` |
| plugin `dispose` (quit, SIGHUP/TERM/INT) | `clear` (synchronous, after the in-flight call lands or 1.5 s; nothing is sent after it) |

- **Where it runs.** Verified on 1.18.18: the full TUI loads server plugins in
  a *worker thread* of the opencode process itself, which inherits `TMUX` and
  `TMUX_PANE`, so the plugin addresses its pane exactly as a Claude hook does
  and `process.pid` is the `opencode` process. That worker gets no process
  `exit` event; `dispose` runs on quit and on SIGHUP/SIGTERM/SIGINT. That
  worker is the ONLY place the plugin acts. Every main-thread load stays
  inert: `serve`, `web`, `acp` and the like cannot know which pane they serve,
  and `opencode run "…"` is usually another agent's tool call carrying THAT
  agent's `TMUX_PANE` (it used to repaint the parent's tab: title, kind,
  running, done, clear). A TUI launched from an agent's tool shell is inert
  too: `CLAUDECODE`, `CODEX_THREAD_ID`, `CODEX_SANDBOX`, `AGENT_PTY` or
  `AGENT_SHELL` in its environment means the pane is the parent's. A TUI
  started with `--port` that other clients attach to would paint their
  sessions on its own tab; nobody does that today.
- **One tab, several sessions.** `/new` while a turn runs, then a prompt,
  gives the pane two running root sessions. The pane stays `running` until
  the LAST of them ends; only that one paints `done`/`interrupt`.
- **Never blocks.** Hooks queue work and return. Indicator calls (~300 ms each)
  run one at a time through one promise chain, and the turn bookkeeping runs
  inside that chain in event order, so a `running` can never land after the
  `done` that followed it and a quick next prompt is not swallowed by the
  previous turn's end. The last assistant message is fetched when the idle
  event arrives (not when its job runs), so it is that turn's reply.
- **Subagents.** Child sessions (`parentID`) never move the tab, except their
  permission/question gates (shown on the root's tab, like Claude's subagent
  `PermissionRequest`). Unknown sessions are looked up once via the SDK.
- **Esc.** OpenCode emits `session.error` `MessageAbortedError` and then goes
  idle: that turn ends as `interrupt` (idle, label kept, pending cleared), the
  same mode the Codex bridge uses, never as a green `done` or a red `failed`.
- **Owner bindings.** The plugin strips `AGENT_TAB_SOCKET`/`AGENT_TAB_OWNER_*`
  from the indicator's environment. Like a Claude hook, an `opencode` hook
  unsets a previous Codex frontend's `@agent_session_id`/`@agent_owner_token`
  on the window (only when `owns_window` passes, so a leaked condenser
  environment still leaves the window untouched).
- **Status file** (ground truth for the watcher's stuck-`running` reconcile):
  `${XDG_STATE_HOME:-~/.local/state}/tmux-agent/opencode/<pid>.status`, one
  line `busy` or `idle`, written atomically (tmp + rename) whenever any
  session's `session.status` flips between busy/retry and idle (a
  `chat.message` marks its session busy at once), and removed on `dispose`
  or process exit. A SIGKILLed opencode leaves it behind; the pid is dead.
- Overrides for tests: `TMUX_AGENT_INDICATOR` (the script the plugin runs
  with bash), `TMUX_AGENT_HEARTBEAT_MS` (the throttle).

**Grok Build** (`~/.grok/hooks/tmux-agent.json`, chezmoi source
`dot_grok/hooks/tmux-agent.json`; Grok never writes that folder, unlike
`~/.grok/config.toml`, which it rewrites itself). Every entry calls
`agent-tab-indicator.sh <mode> grok` with an explicit `timeout` (10 s, 5 s for
the heartbeat, `settle`, `clear` and the session tracker):

| Grok event | Mode |
|---|---|
| `SessionStart` | `grok-session-track.sh start` (the resurrect record, below), then `idle`; Grok's sources `new` (a start, `/new`) and `load` (`-c`, `-r`, `/resume`) are read as `startup` and `resume` |
| `UserPromptSubmit` | `running` |
| `PostToolUse`, `PostToolUseFailure` | `heartbeat` |
| `Notification` matcher `permission_prompt` | `needs-approval` → `needs-input` (Grok has no `PermissionRequest` event: this is its only gate signal) |
| `Notification` matcher `idle_prompt` | `settle` (below) |
| `Stop` | `done`, only for `reason` `end_turn` (or none) |
| `StopFailure` | `failed`, or the rate-limited mark (§7) |
| `StopCancelled` | `interrupt` |
| `SessionEnd` | `grok-session-track.sh end`, then `clear` |

- **Where it runs.** Grok's default (shell-route) runner starts each hook as a
  child of the TUI, which inherits `TMUX` and `TMUX_PANE`, so the pane is
  addressed exactly as a Claude hook's. Leader mode (`--leader`, `[cli]
  use_leader=true`) runs hooks in a shared leader with the wrong `TMUX_PANE`,
  Codex's daemon problem: unsupported. The foreign-tool-shell guards cover
  grok too: a hook with `CODEX_THREAD_ID`/`CODEX_SANDBOX` exits, and
  `nested_agent` knows Grok's comm (agent → tool shell → grok is another
  agent's run, whose tab `TMUX_PANE` names).
- **Grok would also run Claude's hooks.** Its `[compat.claude] hooks` is on
  by default and runs every `~/.claude/settings.json` hook: those call
  `<mode> claude` with a Grok payload (a double paint, labelled claude),
  `agent-gate.sh` blocks Grok over Claude's weekly reserve, and the resurrect
  plugin files the session as a `claude-<pid>.json`. `dot_zshenv` exports
  `GROK_CLAUDE_HOOKS_ENABLED=0`. The safety net if compat is ever back on
  (a grok started from an environment without that export): Grok's runner
  sets `GROK_HOOK_EVENT` in every hook's environment and Claude never does,
  so a `<mode> claude` call that has it exits 0 at once. `GROK_CLAUDE_HOOKS_ENABLED=0
  grok inspect` in a trusted folder lists only the tmux-agent hooks.
- **The payload** carries Claude's snake keys as aliases of Grok's camelCase
  ones, so the script reads it as Claude-shaped, with these exceptions
  (normalized right after stdin is read, the `GROK` block):
  - the turn id is `promptId` (no snake alias): `TURN_JQ` and `stop_fields`
    read `.prompt_id // .turn_id // .promptId`;
  - a subagent is named by `subagentType`, never `agent_id`. Its events are
    inert for the main tab like Claude's `agent_id` ones, except
    `needs-approval`, whose asker (`@agent_ask_from`) is the
    `subagentType`. Grok's key order is not Claude's, so the heartbeat's
    8 KB cut proves nothing: on a grok window that is `needs-input` with an
    asker, or `failed`, the heartbeat parses the whole payload
    (`GROK_SUB_JQ`, in `hb_who`), on those two rare states only (see
    **Asker gate**);
  - Grok runs one more `Stop` when the session closes, `reason`
    `channel_closed` or `shutdown`: only `end_turn` (or no reason) is a
    finish, any other reason is inert;
  - `transcript_path` is Grok's own `updates.jsonl` (ACP updates), never a
    Claude transcript. No Claude transcript reader is given it: `stop_fields`
    leaves it empty for grok (no rate-limit tail, no `split_classify`), the
    background check reads the Stop's own `backgroundTasks` (below), and the
    held Stop's ask check (`agent-needs-you`, **Asks while work is out**) is
    skipped for grok;
  - `StopCancelled` and `StopFailure` are reported OFF the turn loop, so one
    can land after the NEXT prompt: a cancel or failure whose turn id is not
    the running turn's (`@agent_turn_origin`) while the window is `running`
    is that older turn's, and inert;
  - a `StopCancelled` whose `cancelledBy` is not `user` (`max_turns`,
    `no_progress`, `hook_stopped`) is a turn that ended on its own, not one
    Mack stopped: it finishes as a `Stop` does (`done`, or idle while he is
    looking), never quietly idle. Mack's own cancel (Ctrl+C, a declined
    permission) is `interrupt`: idle, label kept, as for Codex and OpenCode;
  - the failure detail reads `error_details // errorDetails`.
- **Background work.** A Grok `Stop` lists what is in flight in
  `backgroundTasks` (or `background_tasks`), and agent-bg-pending judges it:
  `--grok-stop`, the payload on stdin, exit 0 + the count when something is
  out. A shell or subagent is out; a **monitor** is not (nobody waits on it),
  nor an entry whose status says it ended, nor `sessionCrons`. The notch hook
  asks the same, so both surfaces agree. Out holds the tab `running` exactly
  as the Claude verdict does (`@agent_bg_owner`, the watcher's release).
  (Until 2026-11-09 the indicator counted the list's `length`, so a lone
  monitor held a grok tab forever; without the program it still counts, monitors
  left out.)
- **Subagents out after the turn** (2026-11-09, tab I idled while two
  subagents thought). Once the turn has ended the session's `events.jsonl`
  ends in `turn_ended`, which the watcher's un-stick reads as idle. So for a
  grok window the watcher also asks `agent-bg-pending --grok-session <sid>
  <cwd>` (the sid `grok_status` resolves; cwd decoded from the session
  folder's name): exit 0 = a child subagent still out, which holds a
  `running` tab (`bg_held`) and lights the gear in any state, as a Claude
  background subagent does. Asked only when the session has a `subagents/`
  dir, and cached like the Claude ask: again when `subagents/`, a child's
  dir or its `meta.json` moves, or every `STAMP_RING` ticks
  (`grok_bg_pending`). Not on the parent's own `events.jsonl`: the verdict
  does not read it, and a mid-turn parent appends to it every tick.
- **`settle`** (Grok's `idle_prompt`: the TUI sits at its prompt). The
  backstop for a turn end no `Stop` reported. It moves ONLY a `running`
  window, to idle (`clear_pending` too; label and detail stay): `done`,
  `needs-input`, `failed` and `paused` all say more than this event can, a
  window with `@agent_bg_owner` is a Stop held for background work, and a
  turn that started under `SETTLE_MIN` (50 s, by `@agent_since`) is left
  alone, because the Notification is queued and one from the idle spell
  BEFORE a prompt can land after that prompt's `running`. One
  `display-message`. Claude's `idle_prompt` stays unwired (see the note
  under the Claude table).
- **Title**: Grok's own `summary.json` (see **Summary sources** below).
- **The resurrect record.** `scripts/grok-session-track.sh` is the grok twin
  of tmux-assistant-resurrect's `claude-session-track.sh`: on `SessionStart`
  it (re)writes `$STATE_DIR/grok-<pid>.json` (`$TMUX_ASSISTANT_RESURRECT_DIR`,
  else `${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/tmux-assistant-resurrect`), the
  payload plus `tool: "grok"`, `ppid`, `timestamp` and `env.tmux_pane` (and
  the `@assistant-resurrect-capture-env` variables), the same shape as a
  `claude-<pid>.json`. The pid is the grok TUI, found walking up at most three
  parents to a grok comm; anything else (a hook run by hand, Claude's compat
  runner) writes nothing. `/new` and `/resume` start a new session id in the
  same process and the record follows it; `SessionEnd` removes it only when
  the session it ends is the recorded one (renamed aside first, put back with
  `mv -n`, so a late end of the old session never deletes the new one's
  record). Subagent sessions are ignored. Readers: the watcher (below),
  assistant-save.sh, closed-tabs.sh, tmux-mcp, agent-pause.py and
  agent-ui's pins. Only a TUI fires `SessionStart`, which is why a record
  marks a pid as a TUI whatever its argv looks like.
- **Resurrect and ⌘Z.** tmux-assistant-resurrect knows claude, codex and
  opencode only, so the grok rows are local: assistant-save.sh adds one per
  pane running a Grok TUI (its session id from `~/.grok/active_sessions.json`
  by pid, else the record, else a UUID given to `-r`/`-s`; its cwd the
  session's own), assistant-restore.sh resumes it as `~/.grok/bin/grok
  [options] -r <sid>` (`command grok` without that link: the installer puts
  nothing on PATH), dropping the flags that would fight `-r` (`-r`/`-w` with
  their optional value, `-c`, `-s`, `--cwd`, `--worktree-ref`/`--ref`, a
  relative `--add-dir`, `--fork-session`, `--restore-code`), and
  closed-tabs.sh reopens a grok tab the same way with `@agent_birth grok`.
  **assistant-restore.sh restores into the default server only** (2026-10-08
  and again 2026-11-02: a subagent's test server started without `-f
  /dev/null`, continuum restored the real snapshot into it, and every live
  Claude session was resumed a second time there): `#{socket_path}`,
  resolved, must be `/private/tmp/tmux-$UID/default` (deliberately not under `$TMUX_TMPDIR`,
  where agents' private servers live), else it logs `not the default server:
  …, restore skipped` and exits 0; `RESURRECT_SAVE_ALLOW_SOCKET=<that exact
  socket>` opts a test harness in (resurrect-save.sh's `socket_ok` rule).

Tests: `tests/test_grok_indicator.py` (payloads, guards, `settle`, the limit
split on a private server), `tests/test_grok_watcher.py` (the TUI rule,
`grok_status`), `tests/test_grok_resurrect.py` (the record, save rows,
restore lines, the socket guard, closed-tabs).

**GitHub Copilot CLI** (2026-11-10; CLI 1.0.108, `@agent_kind copilot`,
glyph U+10C108). Hooks in `~/.copilot/hooks/tmux-agent.json` (chezmoi source
`private_dot_copilot/hooks/tmux-agent.json`; `.chezmoiignore` ignores the
rest of `~/.copilot`, which Copilot writes, and herdr's own
`herdr-agent-state.sh` lives beside ours). Copilot loads every
`~/.copilot/hooks/*.json` (and `$COPILOT_HOME/hooks`) on top of the inline
`hooks` of `~/.copilot/settings.json`, which it rewrites itself, so ours is
a file of its own. Format `{"version": 1, "hooks": {event: [entries]}}`, each
entry `{"type": "command", "bash": ..., "timeoutSec": N}` (10 s; 5 s for the
heartbeat and `clear`). Reference:
<https://docs.github.com/en/copilot/reference/hooks-configuration> and the
CLI page <https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-hooks-reference>;
payload types in the CLI's own `copilot-sdk/types.d.ts`.

| Copilot event (native, camelCase) | Mode |
|---|---|
| `sessionStart` (source `startup`, `resume`, `new` = `/new`/`/clear`, read as startup) | `idle` |
| `userPromptSubmitted` | `running` |
| `postToolUse`, `postToolUseFailure` | `heartbeat` |
| `notification` matcher `permission_prompt` | `needs-approval` → `needs-input` (the `note` detail: Copilot's message) |
| `notification` matcher `elicitation_dialog` (its `ask_user` question) | `needs-approval` as an `AskUserQuestion`: the `ask` detail |
| `agentStop` (main agent only; `stopReason` is always `end_turn`) | `done` |
| `errorOccurred` | `failed`, only when `recoverable` is false and `errorContext` is `model_call` or `system`; a retried call or a failed tool is dropped |
| `sessionEnd` (`user_exit`, also on `/clear`, then a `sessionStart`) | `clear` |

- **Payload.** The native (camelCase) event names select the native payload:
  `sessionId`, `timestamp` (ms), `cwd`, `toolName`/`toolArgs`, `prompt`,
  `agentId` inside a subagent, a notification's `notification_type`,
  `message`, `title`. The COPILOT AND AGY block rewrites it into the Claude
  shape right after stdin is read (one jq), native tool names shown as
  Claude's (`bash` → `Bash`, `view` → `Read`, `edit` → `Edit`, `create` →
  `Write`, `web_fetch` → `WebFetch`), so the detail kinds, slots, origin and
  condenser are shared. A subagent's events (`agentId`) are inert for the tab,
  its gate excepted, as Claude's `agent_id`; the heartbeat parses the whole
  payload for `agentId` on the two rare states (`COPILOT_SUB_JQ`, **Asker gate**).
- **The reply.** `agentStop` carries no message: the `done` detail is the
  last non-blank `assistant.message` content AFTER the last `user.message` in
  `~/.copilot/session-state/<sessionId>/events.jsonl` (256 KB tail, Stop
  only); no reply after it is `turn finished`, never the previous turn's.
  Copilot's `transcriptPath` is never given to a Claude reader (no
  rate-limit tail, background check or ask).
- **Where it runs.** Command hooks run as children of the CLI, which inherits
  `TMUX`/`TMUX_PANE`. Guards: `CUA_NOTCH_IGNORE=1` (every ai-exec leg, the
  condenser's own copilot call included) exits at once; HEADLESS COPILOT/AGY
  drops a hook whose copilot ancestor has no tty or runs `-p`/`--prompt`
  (flags only up to the first positional word, a value-taking option's value
  skipped, and `-i` ends the scan as a TUI: `ps` loses the quoting, so
  `copilot -i "fix the -p flag"` must not read as headless); a copilot in
  another agent's tool shell is `nested_agent`'s nesting. The watcher's
  `copilot_tui_args` reads `-i` the same way.
- **Copilot would also run Claude's hooks.** It reads a repo's
  `.claude/settings.json` and `.claude/settings.local.json` hooks too, which
  call `<mode> claude` with a Copilot payload. Copilot sets
  `COPILOT_HOOK_DEPTH` in every command hook's environment and Claude never
  does, so a `<mode> claude` call with it exits 0 (the `GROK_HOOK_EVENT` rule).
- **The record** (`@agent_record`, 2026-11-10). The hook names the main
  session's own store for the watcher: `<COPILOT_HOME>/session-state/<sid>/events.jsonl`,
  written in the state's command list by `sessionStart` and
  `userPromptSubmitted` (a subagent's event never), unset by `clear` and the
  GC. Not `@agent_rollout`: agent-ui and resurrect read that as a codex
  rollout.
- **Esc mid-turn** (the watcher, `copilot_tail`). `agentStop` fires only on a
  natural stop and no abort hook exists, but the session store PERSISTS the
  turn's end. The CLI's own schema (`schemas/session-events.schema.json`,
  1.0.108) marks `session.idle`, `assistant.idle` and `agent.interrupted`
  ephemeral, never written, while `abort` (`reason` `user_initiated` |
  `remote_command` | `user_abort` | `autopilot_credit_limit`) is written,
  followed at once by `assistant.turn_end` (on disk: two Ctrl-C'd condenser
  runs, `{"type":"abort","data":{"reason":"user_initiated"},…,"timestamp":…}`),
  and so is `session.error` after a turn that died (81 `quota_exceeded`
  ones, each after the turn's `turn_end`). So a `running` copilot window
  whose events.jsonl's last turn marker is an `abort` or a `session.error`
  (not one with `eligibleForAutoSwitch` true: copilot is asking whether to
  switch models) stamped AFTER the state's `@agent_since` is ended the way a
  codex `turn_aborted` is (the `cx_full` write: idle, detail dropped, three
  ticks, conditional on the state read); a `needs-input` with an `abort` after
  its stamp too (Esc on the permission prompt). The turn markers are
  `user.message`, `assistant.turn_start`/`assistant.message`,
  `tool.execution_start` and `session.compaction_start`, never
  `assistant.turn_end` (it closes every model round). Bounded tail (64 KB),
  cached by mtime like codex's rollout look: a window that is not running or
  yellow, or whose file has not moved, costs no fork. The presence tracker
  `noteTurnStarted`/`noteSessionIdle` in the CLI's bundle is Windows-only
  (taskbar `tasks.json`), and `inuse.<pid>.lock` names the CLI child, not
  the supervisor pid the watcher sees: neither is used.
- **Usage limits** (§7). `errorOccurred` for an unrecoverable model/system
  error whose text is a Copilot limit marks the rate-limited pause, type
  `copilot` (`kind_limit`): "You have exceeded your monthly quota" (the 402
  seen on disk) → `Copilot monthly quota`; "weekly rate limit" → `Copilot
  weekly limit`; "session rate limit" → `Copilot session limit`; "rate limit
  for this model" → `Copilot model limit · /model to switch`; included AI
  credits / Copilot Free requests → `Copilot monthly quota`; additional
  usage / spending limit → `Copilot credit limit`; any other rate limit or
  quota → `Copilot limit`. A "(current limit resets in ~N hours)" is the
  reset; otherwise `resets_at` 0 (Mack resumes it). Any other failure stays
  red.
- **Not supported (gaps).** A denied permission ends the turn with no hook:
  the yellow stands until the tab is focused unless an `abort` was written
  (Esc). `permissionRequest` is not wired (it fires before the permission
  service decides, so it would yellow auto-approved tools). A recoverable
  rate limit (copilot's own retry, or its "Switch to the auto model?"
  question) is not marked: the hook drops recoverable errors. No
  background-work hold, no CuaNotch hook. (Its resurrect row, ⌘Z reopen and
  pause target: docs/resurrect-cadence.md "Copilot and agy sessions".)
- **Unverified (no live copilot session was driven).** Whether `agentStop`
  still fires after an unrecoverable `errorOccurred`: if it does, its `done`
  overwrites the red `failed` a moment later. And `notification` is
  fire-and-forget (async): a `permission_prompt` can land after the tool
  was answered and its `postToolUse` re-armed `running`, painting a late
  yellow that stands until the tab is focused or the next tool call.
- **Title**: the prompt, condensed.

**Antigravity CLI** (agy, 2026-11-10; agy 1.5.4, `@agent_kind agy`, glyph
U+10C118). Google's agy has lifecycle hooks (documented in the binary
itself: the `hooks.json` and plugin guides). They live in a plugin of our
own, `~/.gemini/config/plugins/tmux-agent/` (`plugin.json` + `hooks.json`,
chezmoi source `dot_gemini/config/plugins/tmux-agent/`): `~/.gemini/config` is
agy's user customization root, and its `hooks.json` there is herdr's (herdr
rewrites it), while agy never writes into a plugin's folder (a plugin's
on/off lives in `~/.gemini/config/config.json`). `agy plugin list` shows
`tmux-agent (enabled)`, 1 hook; `agy plugin validate <dir> --strict` passes.
Hook format: `{"<hook name>": {event: [handlers]}}`, `PostToolUse` grouped
under a `matcher`, each handler `{"type": "command", "command": ..., "timeout":
N}` run by `sh -c` in the plugin folder; every hook must print a JSON object,
so each command ends `>/dev/null 2>&1; echo '{}'` (`{"decision":"allow"}` for
`Stop`).

| agy event | Mode |
|---|---|
| `SessionStart` (a new conversation; no source: read as startup) | `idle` |
| `PreInvocation` (before EVERY model call of a turn) | `running`; a no-op on a window already `running` |
| `PostToolUse` (matcher `*`) | `heartbeat` |
| `Stop`, `terminationReason` `NO_TOOL_CALL`, `MAX_*`, `TERMINAL_*`, `INJECTED_RESPONSE` | `done`; held `running` when `fullyIdle` is false |
| `Stop`, `USER_CANCELED` (Esc) | `interrupt` |
| `Stop`, `ERROR` | `failed` (its `error`); a usage limit is the rate-limited mark (§7) |

- **Payload** (protojson camelCase; the binary's `HookArgsCommon`):
  `conversationId`, `workspacePaths`, `transcriptPath`,
  `artifactDirectoryPath`, `executionId`, `modelName`, `lastUserInput`
  (with every event: the prompt is the text inside its
  `<USER_REQUEST>…</USER_REQUEST>`, an `<ADDITIONAL_METADATA>` tail dropped),
  `agentName`, `parentConversationId`, `rootConversationId`,
  `callerContext`, `hookEventName`, `cwd`; plus `toolCall {id, name, args}`,
  `stepIdx`, `invocationNum`/`initialNumSteps` (PreInvocation),
  `executionNum`, `terminationReason`, `fullyIdle`, `finalModelOutput`
  (Stop). Rewritten into the Claude shape like Copilot's.
- **Subagents** run as conversations of their own and fire the same hooks
  from the same process: their args carry `parentConversationId` (and a
  `rootConversationId` that is not their own id). `AGY_SUB_JQ` makes their
  `conversationId` the payload's `agent_id`, so the subagent guard drops
  their SessionStart, PreInvocation and Stop (no idle mid-turn, no retitle
  with the subagent's task, no false `done`), and the heartbeat's asker
  rules see them (a subagent's tool call never re-arms a `failed` turn).
- **The reply**: the Stop's own `finalModelOutput`; without one, the last
  `PLANNER_RESPONSE` content AFTER the last `USER_INPUT` of `transcriptPath`
  (`~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`;
  only a path under `~/.gemini` named `transcript.jsonl` is read), else
  `turn finished`.
- **Cost.** PreInvocation blocks agy's loop before every model call: the
  no-op on a running window is decided right after the pane lookup, with two
  `show-options` (`@agent_state`, then `@agent_detail_kind`; no ps walk, no
  jq; the payload is read in-process). Not on a window a Stop holds for
  background tasks (detail kind `done`): its next PreInvocation is a NEW
  turn (Mack's prompt, or agy waking on a finished task) and takes the full
  running mode, so its origin, `@thread_at`, `@agent_turn_start` and `run`
  detail are written and the watcher's drain release cannot idle it.
- **Where it runs.** Hooks are children of the agy process and inherit
  `TMUX_PANE` (herdr's agy hook relies on the same inheritance). The same
  guards as Copilot's: `CUA_NOTCH_IGNORE`, HEADLESS (no tty, `-p`/`--print`/
  `--prompt` among the flags; `-i`/`--prompt-interactive` is the TUI),
  `nested_agent`.
- **The record** (`@agent_record`, 2026-11-10): the conversation's step
  store, `<root>/conversations/<id>.db` beside the `brain/` its
  `transcriptPath` names (only a transcript path under `~/.gemini` of that
  exact shape), rewritten by every main-conversation SessionStart and turn
  start (a turn's first PreInvocation), unset by the GC.
- **The step store** (the watcher, `agy_status`). agy keeps each
  conversation's trajectory in that SQLite db (WAL), table `steps` with an
  indexed integer `status`, `CortexStepStatus` from the binary's own
  descriptor: 0 UNSPECIFIED, 1 PENDING, 2 RUNNING, 3 DONE, 4 INVALID, 5
  CLEARED, 6 CANCELED, 7 ERROR, 8 GENERATING, **9 WAITING** ("Step is
  WAITING for user approval", agy's own tool template), 11 QUEUED, 12
  INTERRUPTED. Rows change IN PLACE: background commands that read `RUNNING`
  in transcript.jsonl read DONE / CANCELED here, and two view_file calls
  cancelled while a denied read was being asked about are CANCELED rows with
  no transcript line at all. **transcript.jsonl can never show a wait**:
  agy appends a step to it once (`AppendStepToTranscript`), when it first
  settles; every transcript on disk has each step_index exactly once and only
  DONE / RUNNING / ERROR statuses (a denied permission is its final ERROR
  line). One `sqlite3 -readonly` query, one `status|step_type|hex(toolSummary)|hex(CommandLine)`
  line per step in flight: `step_payload` is protobuf around the JSON args,
  so the bytes after a value are binary (invalid UTF-8, newlines), and each
  value is cut at its closing quote inside SQLite and returned as hex; the
  decode (builtin `printf %b`) and every match run under `LC_ALL=C` (under
  tmux's UTF-8 locale a bash regex fails outright on such bytes). Only for
  an agy window that is `running` (or yellow with a `perm` detail), re-run
  only when the db or its `-wal` moved (a step parked on an approval writes
  nothing: a wait costs one look); every answer is cached that way, a failed
  read too, so a db that will not open never forks sqlite3 every tick.
  `-readonly` relies on the live `-shm` agy keeps beside an open db; a
  failed or locked read is unknown and changes nothing.
- **Tool approvals → yellow.** A WAITING step for two ticks raises
  `needs-input` over the `running` it was read from, detail `perm` (the
  step's toolSummary, e.g. `Run uv sync`, held to letters, digits and
  `._/:@=+,()-`; else `tool approval`), asker `main`; not while Mack is
  looking at the tab (he is at the prompt). A `needs-input` with a `perm`
  detail and no step waiting for two ticks (approved and running, or denied)
  goes back to `running`. Esc on the prompt is the Stop's `USER_CANCELED`.
- **Background tasks.** A Stop with `fullyIdle` false is held `running`
  (done mode's `bg_pending`, its reply kept as the `done` detail,
  `@agent_bg_owner` as for Claude); the watcher lights the gear while the
  store has a step in flight and releases the hold to idle (state only,
  three ticks: the bg-pending release) once nothing is PENDING / RUNNING /
  GENERATING / WAITING / QUEUED. Bounded twice, as agent-bg-pending bounds
  every still-out: a RUNNING command that is a server, watcher or follower
  (`npm run dev`, `vite`, `next dev`, `python -m http.server`, `tail -f`,
  `nodemon`, ...: agent-bg-pending's PTY_SERVER_PATTERNS, the common part,
  matched on the command's last `&&`/`;` segment, `VAR=value` words dropped,
  Go's `&` read as `&`) is not work the turn waits on; and the hold
  ends after `AGY_HOLD_MAX` (3600 s; `AGENT_TAB_AGY_HOLD_MAX`) from the first
  tick that saw it held, whatever still reads RUNNING (the clock lives in
  the watcher: a restart only restarts the hour). A plain running turn is never ended from
  the store (between model calls every step can read DONE; agy's Stop fires
  on every loop end, Esc included). An expired `@agent_pending` whose store
  shows a step in flight (an approved command still running) re-arms
  `running`, as Claude's session file does.
- **Usage limits** (§7): a Stop `ERROR` whose text is Google's quota
  ("RESOURCE_EXHAUSTED (code 429): You have exhausted your capacity on this
  model. Resets in 1h2m5s." - the shape of the one on disk) marks the
  rate-limited pause, type `agy`, detail `agy model limit` (`agy limit`
  without "on this model"), the Go-duration reset as `resets_at`; no reset
  stated: `resets_at` 0. A STATED reset under a minute (`KL_SOON`: "Resets in
  0s", the very one on disk) is not a limit: the quota is already back and a
  paused tab would have nothing to wait for and never resume, so it is the
  red `failed` Mack retries (copilot's "resets in ~N" follows the same rule).
  UNAVAILABLE / 503 / overloaded stays red.
- **Not supported (gaps).** A subagent's own approval waits (its
  conversation is another db) and question prompts other than tool approvals
  are not seen. Unverified live (no agy session was driven): that a waiting
  step's row is written while it waits (the in-place updates and the
  CANCELED never-transcribed rows say the table holds unsettled steps; the
  status of a row during the wait itself was not observed), and that a
  background task's step stays RUNNING until the task ends rather than only
  being settled at shutdown. If either is wrong the tab simply behaves as
  before (pulsing; a held Stop then waits for the next Stop or Esc). No
  CuaNotch hook. (Resurrect row, ⌘Z reopen, pause: docs/resurrect-cadence.md
  "Copilot and agy sessions".)
- **Title**: the prompt, condensed.

Taught about copilot and agy since (2026-11-10, docs/resurrect-cadence.md
"Copilot and agy sessions"): a session record (`copilot-agy-session-track.sh`,
one more line in each hooks file), assistant-save/restore and closed-tabs
(resumed with `--resume <id>` / `--conversation <id>`, ⌘Z born with its
kind), `agent-pause.py` (records, `AGENT_CMD`/`cmd_kind`, the command
fallback in a window of that kind), agent-ui's
`actions.rs` (`is_agent_comm`/`comm_kind`; a `copilot`/`agy` comm counts only
in a window of its kind), the menu's kind glyph (the AgentMarks logo), the
insight engine and the activity blurb (skipped: no Claude reader for their
transcripts), and tmux-mcp (records, the marked-tab fallback, a prompt-box
reader for the draft guard). Still not: CuaNotch's hook, rate-limit marks.

Tests: `tests/test_copilot_agy_indicator.py` (payload rewrite, modes, guards,
the replies, subagents, argv, the record, the limit marks, agy's held
Stop), `tests/test_copilot_agy_watcher.py` (comm detection, the TUI rules,
kind seeding; copilot's abort / session.error turn ends on an events.jsonl in
copilot's own line shape; agy's approval waits and bg release on a live WAL
db with the real `steps` schema, held open by a writer as agy holds it).

Subagent-context events (payload has `agent_id`) are ignored so a
subagent's Stop can't flip the main agent's tab — except its
`PermissionRequest`, which blocks on the user like the main agent's own and
is the tab's `needs-input`.

**Asker gate** (2026-10-21). The heartbeat used to exit before that subagent
guard ever saw a payload, so a *background* subagent's tool calls re-armed
`running` over the main agent's open question: window @15 went
`needs-input`/`ask` at 09:37 and `running` at 09:37:55, `@agent_workflow` set,
the question still on screen, and the tab and sidebar said "working". (CuaNotch
said so too, but through its own hook: `cua-notch-agent-hook` maps every
`PostToolUse` to `working` with no `agent_id` check, and its tmux reconcile
only *acknowledges* rows, so this fix does not reach the notch.) Now:

- `needs-approval` records the asker in `@agent_ask_from` on a
  `PermissionRequest`: the payload's `agent_id`, else `main`. The
  `Notification` twin never carries an `agent_id` (Claude builds it with no
  agent context, whoever asked), so it never touches `@agent_ask_from`: after
  its `PermissionRequest`, that one's asker stands; landing first, the gate
  has no asker until the `PermissionRequest` lands on the standing gate and
  records it (nothing here drops a late hook, so the twin that loses the
  ordering race still writes). A discharged (viewed) prompt writes no asker.
- While the window is `needs-input` **with an asker**, the heartbeat re-arms
  `running` only for a tool call by that same agent (the gate answered: the
  approved tool's own `PostToolUse`, or `AskUserQuestion`'s). Another
  subagent's tool calls, and the main agent's for a subagent's gate (a
  background subagent can sit on its prompt while main keeps working), leave
  it yellow. With **no asker** (a `Notification`-only gate, a pre-deploy
  window) the old rule stands, any tool call re-arms: a gate nobody can end
  would stay yellow until the next prompt. CuaNotch's hook rules the same way
  (cua-notch 0083845).
- **The main agent's `Stop` leaves a subagent's gate standing** (asker set and
  not `main`). An asking subagent is background work still out, so the Stop
  takes its background-held branches — `@agent_turn_result`,
  `@agent_bg_owner`, a quiet turn's prior kept — with the gate (state and
  `perm`/`ask` detail) held where `running` would be. The detail the Stop
  would have written (its reply's first line, or an agent-originated turn's
  `notify_user` reason) is stashed as `"<kind>\t<text>"` in
  `@agent_held_detail`. The heartbeat that ends the gate — the asker's own,
  or the one that consumes the seen gate's `@agent_pending` — re-arms the
  `running` that Stop would have held *with that detail*, unsetting the
  stash in the same command, and the existing drain takes over (the watcher's
  release, or the wake-up turn's own Stop). The stash is unset by the next
  prompt, Stop, failure, SessionStart, `clear_state` and the watcher GC.
  Matches CuaNotch, which keeps its row `input`. A `StopFailure` still goes
  red; a new prompt always ends the gate.
- **The two gate ends with no `PostToolUse`** are wired (both are in
  `~/.claude/settings.json`): an approved tool that *fails* fires
  `PostToolUseFailure`, which goes to `heartbeat` like any tool call (same
  base fields, `agent_id` ahead of `hook_event_name`); a subagent that is
  denied and simply finishes fires `SubagentStop`, whose `subagent-stop`
  mode ends a needs-input whose asker is that `agent_id` (only that: from
  `failed` or idle + pending it is inert, since a subagent ending is not the
  main turn resuming). CuaNotch ends the gate at `SubagentStop` too.
- **How the heartbeat knows who.** It still never waits on or parses the
  whole payload. Claude Code (2.1.306, `wu()` in the bundle) builds every hook
  payload as `{session_id, transcript_path, cwd, scratchpad_dir, prompt_id,
  permission_mode, agent_id, agent_type, effort, hook_event_name, tool_name,
  tool_input, tool_response, …}`, and `JSON.stringify` keeps that insertion
  order, so a subagent's top-level `agent_id` sits in the first few hundred
  bytes. The heartbeat reads `head -c 8192`, keeps what precedes the first
  `"hook_event_name"`, and regex-matches `"agent_id": "<id>"` there (jq can't
  parse a truncated document). Cutting at `hook_event_name` makes it the
  top-level key: a `tool_input`/`tool_response` object with its own
  `agent_id` comes later, and inside a JSON string every quote is escaped, so
  quoted text can't match. No match = `main`. The order was read from the
  2.1.306 bundle itself; `test_agent_ask_from` builds its payloads in that
  order, so it assumes it rather than checking Claude. If a future Claude
  moved `agent_id` after `hook_event_name`, every heartbeat would read as
  `main`: the main agent's gates keep working, subagent heartbeats clobber
  them again as before the fix, and a subagent's own gate waits for a
  focus, its `SubagentStop` or the next prompt. Re-check the
  bundle's `wu()` after a Claude upgrade that touches hooks.
- **Cost.** The `running`/`failed` heartbeat runs the same commands as
  before (one `show-options`, the drain), with no payload read. The
  `needs-input` branch adds one `show-options`, plus one `head` when the gate
  has an asker; ending a held gate adds one more (`@agent_held_detail`), as
  does consuming a fresh `@agent_pending` (plus one `agent-status`, median
  15 ms and 27 ms at worst over 60 runs, given up after 1 s, when Claude's
  status has to decide). The drain is now
  `( cat <&0 >/dev/null & )` (same forks): without job control bash gives an
  async command `/dev/null` as stdin unless it names one, so the old bare
  `( cat & )` never drained anything and the writer took an EPIPE on any
  payload past the 64 KB pipe buffer.
- **A seen gate** (idle + `@agent_pending`; 2026-12-22). A look is not an
  answer: the dialog is still up and the phone can still answer it. The first
  heartbeat, whoever's, used to consume the stamp, so a subagent's tool call
  put `running` over an open prompt and the phone had nothing to show. Now
  (`seen_gate_up`) the stamp stands, nothing written, while a dialog is up.
  For Claude:
  - the call that closes the last gate (the gated tool's own `PostToolUse`)
    re-arms `running` at once;
  - another agent's gate still on `@agent_prompt_open` holds (past 600 s only
    while Claude's status says `waiting`);
  - the asker's own gate the call did not match (a parallel call of its, or
    the gate was denied and the turn goes on, or the tool ran with a changed
    input), a `note~` entry, or no gate listed: Claude's own status decides
    (`claude_status`: `agent-status get --field harness_record.status`).
    `waiting` holds; anything else, or no answer in 1 s, closes the asker's
    gates and re-arms. Under `GATE_YOUNG` (3) s old the asker's gate holds
    regardless: the status can lag a new dialog.

  The main agent's `Stop`, and a turn Mack did not start, leave a subagent's
  seen gate standing too (`seen_sub_gate`), as they do its unseen one: idle +
  `@agent_pending`, the stamp renewed, the Stop's detail in
  `@agent_held_detail`. That gate can also end with no tool call and no new
  turn (No or Esc and the subagent ended or was killed). The watcher then
  delivers the held Stop itself (`held_end`): no gate listed and Claude at its
  prompt for three ticks, or, its status unknown, at the stamp's expiry. It
  ends as that Stop would have (done, idle and seen, the quiet restore, or
  paused) with the Stop's own detail; with work still out, or Claude busy at
  the expiry, it goes back to the held `running`. Known limit: `held_end`
  knows its write landed by reading back `running` with this second's
  `@agent_since`, so a hook that writes `running` in that same second is taken
  for it, and that new turn could be finished as the held Stop. For the other
  harnesses nothing takes a denied gate off the list, so an old entry proves
  nothing: only a call by the newest gate's asker consumes the stamp, the same
  rule as for `needs-input`.
  The backstop is agent-status: a raw `running`
  that Claude's `waiting` outlives by 2 s still shows the ask (A3 in
  `agent-state/src/record.rs`, `lost_gate`), with the gate's own detail, but
  with no nonce, so it can be seen from the phone and not answered there.
- **Unchanged:** `running`/`failed` → `running` from anyone (`failed`: the main
  agent's calls only). Codex
  drops subagent payloads up front and OpenCode sends no `agent_id`, so both
  are always `main` and behave exactly as before. Grok's asker is its
  `subagentType`, read from the whole payload (see **Grok Build** above).
  One asker is tracked: if a
  second gate opens while one stands, the later one owns the re-arm.

Codex background threads
(subagents, review/guardian workers, the Memory Writing Agent) fire the
same hooks from the same process — the script drops events whose
`session_id` maps to a non-`user` `thread_source` in
`~/.codex/state_5.sqlite`, plus any prompt opening with "You are a Memory
Writing Agent" (codex 0.147's memory writer repainted tabs as "Memory
Writing" through exactly that hole). Hooks that arrive with no `TMUX_PANE`
are dropped outright — the old active-window fallback let pane-less codex
contexts (ChatGPT-app threads) paint whatever tab the user was looking at.

**Summary sources** (best first): Claude — a `/rename` title or a topic-drift
retitle, whichever is more recent (see "Renames and topic drift" below), then
an agent-spawn child's task, then
the last `ai-title` entry in the transcript tail (`transcript_path` from the
payload), else `session_title`, else the submitted prompt; any other harness
in an agent-spawn child — its spawn task, unless the user renamed it; Codex — `threads.name` from
`~/.codex/state_5.sqlite` keyed by `session_id` (0.148 stopped writing
`session_index.jsonl`), else `threads.title` (the first user message,
treated as interim), else the prompt; OpenCode — the payload's
`session_title` unless it is OpenCode's placeholder `New session - <ISO date>`
(`Child session - …` for subagents), else the prompt (interim); Grok —
`summary.json` in the session directory (the directory of the payload's
`transcript_path`; `updates.jsonl` itself is never read): its
`generated_title`, a `custom` title when `title_is_manual` (a `/rename`),
else the prompt (interim). Two jq, no tail.
Sanitized (no `#`/`"`/`%`, one line, ≤60 chars). `extract_summary` tags its
output `final\t<title>` (the agent's own conversation title),
`interim\t<title>` (prompt-grade text: the prompt standing in until that title
exists; kept to 200 chars because it is the condenser's input),
`custom\t<title>` (a `/rename`: shown as written when it fits the title
budget, else shortened to fit by the condenser, see "Renames and topic
drift"), `task\t<what>` (an agent-spawn child's task, the same way; 200 chars,
condenser input) or `retitle\t<label>\t<brief>` (the conversation in short, for
the condenser to judge the label on screen when it fired; the label is empty
when that was raw words or the placeholder).

**What a label says** (2026-12-31). It is a sign on a door: the one BIG THING
the tab is for, which stays put while the tab works on it. Mack: the titles
"change too frequently … they're targeting the wrong thing … I want them to say
what is the big thing this tab is doing … it should shift only if that big idea
changes substantially"; his own examples are his renames `voice core`,
`voice Mac`, `voice mobile`. What a tab does this minute is already in the
sidebar's second line. Until then the plain prompt asked for the "MOST
SPECIFIC, distinctive words", every stated job replaced the title, and the
judge was asked what the session is about "now". All three prompts that name a
tab from its content now share one definition (the condense mode's PROMPT).

**Tab name format**: `project/short-title`. Project is the basename of the
hook's `cwd` (`~` for `$HOME`). The raw title is condensed to its 2–4 most
identifying words by a detached `copilot -p …` call (answer on stdout, stats
footer on stderr; a plain text prompt grants no tool permissions) and cached
in `~/.cache/agent-tab/titles.tsv` keyed by title hash. The model's output is
**validated** before caching (1–4 words, within the title budget below, no
colon/sentence punctuation, not an apology/refusal/auth-error) so error
strings can't poison the cache; a failed/rejected condense writes a negative
row that backs off retries for `NEG_TTL` (600 s) instead of re-calling every
turn. Until the condensation lands (or if `copilot` fails), the tab shows
`project/<raw title>` (word-trimmed to the title budget) as an interim.

**Title budget** (2026-12-16: a flat 20). A label (the part after
`project/`) is at most `TITLE_BUDGET` = 20 characters and `TITLE_WORDS` = 4
words: what every sidebar row that shows a label on ONE line has room for at
Mack's 44 columns (24 beside a viewer), so none of them ends it in `…` (Mack: "MUST be short enough
to fit without a ..."). agent-ui holds the other side: its rows drop their
extras (a second pair, `+K`, the keys hint's words) before they cut a name, and
its test `names_of_the_budget_are_never_cut` fails if one does; change the two
together. It was 32 from 2026-12-08 (cards wrap, the one-line rows did not),
and before that derived from `@sidebar_width`. `AGENT_TAB_TITLE_BUDGET` overrides
it (tests; anything but an integer from 1 to 9999 is ignored). It is plain shell, no
tmux call, so the hook's stand-ins (`fit_words` with no length) and the
detached condense worker read the same number. Every NEW label is held to
it: the prompts ask for three options of at most N characters, one per line,
and the worker takes the first that is a valid, grounded label and fits WHOLE;
only when none does is the first one trimmed by `fit_words` (whole words, never
ending on a connector: not "Costs on top of"). `agent-tab-indicator.sh title-budget` prints the current value; like
every mode it needs `$TMUX` (run it from inside tmux), and prints nothing
outside.

Cache rows carry the budget they were made for as a 4th column (`b20`), and
`cached_short_key` reuses only a row of the current budget. So a budget
change re-condenses each title once, lazily: the next event that shows a
cached title misses and spawns the worker, while the old label stays on screen
(a condensed label is never painted over with raw text; a `/rename` shows its
words trimmed to the new budget until the answer lands). A task or rename
that now fits is cached as written with no model call. The rows made for the
old 24 (three columns) were left in `titles.tsv`, never reused; nothing is
deleted. Negative rows back off whatever their budget.

**Condenser lifetime and locking.** Title jobs run through `tmux run-shell -b`,
so hook process-group cleanup cannot kill them. The launch carries shell-quoted
terminal ownership and runtime settings; job output stays off the user’s pane.
For a Codex direct binding that includes the resolved owner record
(`AGENT_TAB_OWNER_RECORD`): the job cannot re-resolve one from outside the
frontend's process tree, so `owner_current` has `codex-terminal-owner valid`
check that record instead (see codex-terminal-ownership.md).
A per-title `.flock` file uses an OS advisory lock held through the worker’s
lifetime. The kernel releases it on exit, including SIGKILL; the file remains
and is never unlinked. Old `.lock` directories are ignored, so an abandoned
worker cannot permanently block that title. Each worker has a separate temporary
stderr file for model-error handling.

**Cache by source text.** Both the interim prompt and the agent's final title
can be condensed, so the first turn can acquire a short label before the agent
names the conversation. A changed title has a separate cache key; repeated
hooks reuse cached labels. Raw text never overwrites an already condensed
label while a newer title is being shortened.

**Only the newest condense paints** (2026-10-21). Workers are detached and a
copilot call takes seconds, so an older one can finish after a newer title
has taken over: rename to a long name, then to a short one before the first
call returns, and the long name's shortening used to land on top and stay
for a turn. Every title the hook resolves has a condense key (the cache key:
`title_key` of the condense input), and the window remembers the one its
label should come from in `@agent_summary_key`. It is written with every
final paint (a cache hit: in `set_summary`'s flag call) and with every worker
spawn (in the `run-shell`'s own tmux call), so it costs the hook no fork; the
`New Session` placeholder unsets it, and `clear_state` unsets it with the
summary. A worker paints only while the key is still its own (one
`show-options`, in the worker); otherwise its answer is just cached. The same
holds for plain, judge and rename workers.

**Backends: one `ai-exec` call** (2026-10-28). The condenser no longer calls
`copilot` itself: the worker pipes the prompt to `ai-exec` (the fallback door
closed-tabs.sh and chezmoi-commit use) with `AI_EXEC_ORDER=copilot,codex,claude`
(`$AGENT_TAB_CONDENSE_ORDER`): copilot on `auto` (`$AGENT_TAB_CONDENSE_MODEL`;
CLI 1.0.102 refuses every named id on this account), then codex on
`gpt-6-luna` at low effort (`--ephemeral --ignore-user-config --disable hooks`,
read-only, so it never shows up as an agent), then claude `haiku`. Each leg
runs only when the one before fails; ai-exec skips codex until its usage-limit
reset, and logs every fallback to `~/.local/state/ai-exec/log`. All legs run
in an empty temp dir with the answer read from `-o`, under one 120 s timeout
for the whole chain. Why: with copilot as the only backend, its monthly quota
running out ("You have exceeded your monthly quota") failed every condense,
and tabs sat on raw prompt words for the rest of the month. A quota-dead
copilot costs each condense ~2 s before the next leg; the worker is detached,
so no hook waits on it.

**Renames and topic drift** (Claude only; 2026-10-16). Claude writes its
`{"type":"ai-title"}` line once, at the end of the first turn, and re-appends
the *same* line every turn after; across ~300 sessions on disk exactly one
ever changed it. So a tab named "parser fix" on turn one stays "parser fix"
through the afternoon the session spends porting the watcher to Rust. Two
ways out, both read on every event:

- **`/rename`** appends `{"type":"custom-title","customTitle":…}` (with no
  argument Claude generates a fresh kebab-case name from the conversation).
  One `tail | grep | jq` over the transcript's last 64 KB takes the last of
  both title types (three forks, down from the old four). Neither line is
  reliably in that tail: measured over real sessions, 41 prompts in 10 of 59
  sessions had their last title line further back (up to 1.5 MB), and reading
  "not in the tail" as "no title" made the tab flap. So the drift state
  remembers the last of each it saw (`seen_custom`, `seen_ai`) and an empty
  tail falls back to those.
  A custom title is read as words (a space-free name with `-`/`_`:
  `topic-drift-detector` → `topic drift detector`) and is shown as written
  when it fits the title budget; Claude's own generated names often don't
  ("topic-drift-detector-hook-for-tab-titles"), and a rename the sidebar
  clips mid-word is no better than the title it replaced (Mack, 2026-10-21:
  "make an AI title that is short enough to actually fit, regardless of what
  Claude renames it to"). So the custom branch looks up its own cache key
  (`custom\n<title>`, never shared with the same text as a prompt); on a hit
  it shows that, on a miss it shows the words trimmed to the budget at once and
  spawns the worker in custom mode. The worker reads the budget: a title that
  fits is cached verbatim with no model call; a longer one gets one call ("The
  user named this coding session: … Shorten it to a tab label of at most N
  characters (1-4 words) that keeps its meaning and its most distinctive
  words"), validated at N and cached; a failure writes the negative row and
  leaves the trimmed title up. Same flock, negative cache and window
  ownership as every condense. Marked condensed (`@agent_summary_cond 1`)
  throughout, so no raw stand-in ever repaints over it. A rename cached
  under one title budget is condensed again under another. **But
  only a rename the user made counts.** Claude Code writes `custom-title`
  lines by itself too (seen right after a resume with Remote Control on: one
  session became "Costs on top of my $5", a piece of a prompt, and kept it),
  and CuaNotch's Tasks launcher writes its slug as one. A real `/rename` also
  logs a `system`/`local_command` record, `Session renamed to: <title>`, so
  `user_rename` looks for the last of those: one `grep | jq` over the whole
  transcript (~1 s on a 128 MB one, the largest on disk) per NEW custom title,
  remembered in the drift state (`rename_for`, the custom title it was looked
  up for; `rename_user`, the answer); a record in the 64 KB tail needs no grep
  and beats that memory. No record: the title is ignored and the
  ai-title / `session_title` / prompt path names the tab. With no drift state
  yet (a SessionStart before the first prompt) it is not looked for.
- **Topic drift**: `UserPromptSubmit` (mode `running`, after the state write)
  runs `scripts/agent-topic-drift.awk` on the prompt — a lexical
  **pre-filter**, then a model **judge** on the few prompts it lets through.
  Calibrated over 117 real sessions, the lexical gate alone fired on ~10 per
  100 prompts at 2 strikes and ~5 at 3, and many of those were the same task
  in words that don't overlap (email proofing rounds, "pause before I close my
  laptop"). Lexical overlap can't tell those apart; the condenser can.

  The gate: `<pasted_content …>…</pasted_content>` blocks are cut out first
  (an unterminated one runs to the end; a paste is material, not the goal),
  then the prompt's first 600 bytes become a set of content words —
  lowercased, split on non-alphanumerics, tokens under 3 characters, numbers
  and a generous stopword list dropped (English function words *and* the
  casual filler prompts are made of: lowk, idk, gonna, pls, thing, stuff,
  actually, want, make, look, fix, add, bug…; a filler word left in matches
  across unrelated topics and pads drift alike), crude suffix stemming. Most
  prompts carry no topic at all ("yes", "do it", "lgtm"): fewer than 4
  content words is skipped, and so is anything that isn't the user's own goal
  text, checked after a left trim (pasted blocks often start with
  whitespace): `<…` system tags (`<task-notification>`), `/…` slash commands,
  `[message from @…` peer agents, `[pause key] …` broadcasts from
  agent-pause.py (2 of the first 13 live retitles were "PAUSE NOW" /
  "RESUME"), "This session is being continued from a
  previous conversation…" compaction continuations, machine-made turns
  (agent-spawn's `[task from @…` pointer and `[agent-spawn] …` wakes, a
  subagent hand-back "Another Claude session sent a message: …", the
  harness's "Stop hook feedback: …"), and a paste with nothing
  else. The rest is compared with a **bag**: the union of the last 6 on-topic
  prompts' words, seeded with the title's words the first time a session is
  seen (an empty bag takes the first prompt as on topic). Overlap = shared
  words ÷ the prompt's words. At ≥ 0.15 the prompt is on topic and joins the
  bag; below, it is a strike and a candidate, +1 strike if that drifted
  prompt also has a pivot phrase ("switching gears", "unrelated", "new task",
  "on another note"…) — never enough alone. **Three** strikes, past the first
  substantive prompt and at least **1200 s** after the last drift (`drift_at`), fire: the
  judge is asked, and the bag restarts from the candidate prompts' words. An on-topic prompt clears the strikes, so a
  tangent never retitles; strikes keep accumulating (capped) through the
  cooldown, so a real shift fires the moment it ends. All of these are `-v`
  tunables with the defaults inside the awk (`drift_t` 0.15, `strikes_needed`
  3, `keep` 6, `cooldown` 1200, `min_turn` 2, `min_words` 4, `max_chars`
  600, `check_every` 4). It is its own file, BWK-awk clean (macOS `/usr/bin/awk`, which the
  hook pins), so an offline replay over old transcripts calibrates the exact
  code. **It runs under `LC_ALL=C`**: macOS awk slices *bytes* with `substr`
  but decodes UTF-8 in `tolower`/`match` under a UTF-8 locale, and exits 2 on
  a cut that split a character — the prompt was silently dropped. Every cut
  also drops a trailing incomplete UTF-8 sequence, so what it writes is always
  valid UTF-8 (`sanitize_summary`'s `tr` fails on anything else and the
  summary came out empty).

  The regular check (2026-12-16): the bag moves along with the conversation,
  so a session that walks away from its label one shared word at a time, or
  whose label was bad from the start, never strikes. So every 4 substantive
  prompts (`since`), on topic or not and at most once per 1200 s, the judge is
  asked anyway. Never over
  a `/rename` (only real drift questions that), nor over a raw stand-in label
  (the condenser is down: the prompts would only push aside a better title).

  The judge: when the awk's verdict line says `RETITLE`, the hook reads the
  label on screen (`@agent_summary` minus `project/`, with
  `@agent_summary_cond` in the same tmux call, only then) and, if it is a
  *condensed* label, appends it sanitized to the new state as `retitle_prev`.
  A raw stand-in is never recorded: "keep it" would lock it in. What the judge
  reads is the **brief** (`retitle_raw`, the awk's `brief()`; ≤ ~3.4 KB on one
  line, ` || ` between its parts): the first message (300 bytes; a short question
  counts, and so does a paste when it is all there was), the ai-title, a `/rename`
  the tab drifted from, the jobs the agent took on (the first and the last 5, 160
  bytes each), up to 6 messages from in between (`past`, 100 bytes each, spread
  evenly: a tab pinned for months is not its last six errands) and the last 6
  messages. The latest messages alone, which is all it saw until
  2026-12-31, can't say whether the big thing changed. It answers in three
  parts: `FOR:` one phrase for what the tab is for as a whole, `VERDICT:` KEEP or
  CHANGE of the label against that phrase, then new labels. (Without the phrase
  first, the small model kept labels that had nothing to do with the
  conversation.) Features, bugs, reviews, errands and one message about
  something else are no reason to change; a different subject, a label that
  names one step, or one too vague to recognize are. It is told when the label
  is a name Mack gave. A label over the budget can't be kept as it is, only
  shortened. With no label to keep it just names the tab.

  A **pinned** tab (`@agent_pinned`, read by the worker, so pinning alone asks
  nothing) is said to be one: Mack pins what is "some big thing", so the label is
  the role, the job search or the term's classes, never the one email or person
  in the latest messages. The brief also names what he once called the tab
  (a /rename it drifted from), and that name wins while it still fits. A label
  that only repeats the folder is passed over.

  By hand: `agent-tab-indicator.sh recheck claude` with `{session_id,
  transcript_path, cwd}` on stdin and `TMUX_PANE` set to the tab's pane judges
  that tab now, asked again even if nothing was said since, and touches nothing
  of it but `@agent_summary*`. A tab with no drift state is left alone.

  Three guards around it. **First guess**: the label begins as a guess from the
  first message, so for the first two judges (`asked`) the brief says so and one
  vote changes it; that is where most changes happen, minutes in. **The two names**:
  after that the label is settled, and a CHANGE gets a second question, about the
  names: would Mack still find the tab under the old one (LEADS), or does it name
  something else or only a step (MISLEADS)? Anything but MISLEADS keeps it. The
  judge alone had swapped "phone battery" for "mobile battery life". A "keep" or an
  unusable answer keeps it. **Rewording** (`reworded`): a new label that shares
  more than half its words with the old one, both ways, says the same thing
  ("mobile gateway issue" / "mobile gateway") and never replaces it. Half
  is enough only against a first guess ("Cloudflare transfer" / "Cloudflare
  migration"), where one vote decides; for a settled label it is not ("voice
  core" / "voice Mac"). The answer is cached under the composed input (label +
  brief), so it is one call per trigger and every later event re-displays it
  for free. "Same" comes back as the old label — accepted as-is (case and a
  trailing period aside) even when `valid_short` would refuse it as a new
  answer. A new label goes through `valid_short` as usual, and a refused answer
  leaves the old label up: a retitle never paints raw text, because the
  likeliest verdict is "keep".

  Measured on 2026-12-31 by replaying 26 real conversations (their first 80
  prompts and jobs) through both versions with the model that answers live
  (codex `gpt-6-luna`, low): the old rules changed the label 47 times, these 18
  (no change at all in 13 of the 26). The tab that
  built the harness (7 jobs) went through ten labels then and has one now,
  "agent harness".

  State lives in `~/.cache/agent-tab/drift/<session_id>` (id validated
  `[0-9a-fA-F-]`, else no state), `key<TAB>value` lines behind a `v 1` header
  (format: the awk's header) — a missing header reads as fresh, a bad line is
  dropped — written to a temp file and `mv`ed into place. `SessionStart`
  deletes files untouched for 30 days. Added cost per `running` hook: the awk
  and the `mv` (the one jq that now reads every payload field the title path
  needs replaces reads `extract_summary` made anyway) — measured +1–7 ms on a
  ~355 ms hook. Once per new custom title, `user_rename`'s `grep | jq`; on a
  trigger only, one tmux call and one sanitize
  for `retitle_prev`. Other events pay nothing beyond a builtin read of the
  state file. A detector failure (missing file, awk error) leaves the old
  state, and never costs the hook's state write.

**Which one wins is recency.** When a retitle fires, the custom title in force
at that moment is recorded beside it (`retitle_custom`; the last one seen if
its line is out of the tail). At read time a user custom title that differs
from it means the user renamed *after* the retitle, so it wins; otherwise the
retitle goes to the judge, and without one the user custom title, then
ai-title, `session_title`, prompt as before. Because the retitle lives in the
state file, every later event (`done`, `idle` on resume) picks it up from the
cache with no new call, and while the judge is out the old label stays up. A
rename also reseeds the bag from the new name (the detector notices the custom
title changed since it last looked), so the detector anchors to the user's own
naming. One blind spot: re-running `/rename` with the *same* name it had
before a retitle is indistinguishable from no rename, so the retitle keeps the
tab. Tests: `tests/test_topic_drift.py`.

**Jobs: the agent's own words, as evidence** (2026-12-08; evidence only since
2026-12-31). Everything above reads what the *user* typed, and only at a title
event (a prompt, a finish). An agent-spawn child's only prompt is a pointer
("[task from @w · agent-spawn s-…] Your task brief is in …/task.md"), so Claude
named it "Agent-spawn task brief" and nine tabs read `<project>/Agent spawn` for
their whole run. The agent states each job in its own words (CLAUDE.md asks
every agent to run `agent-time start "<what>"` at the start of any task over a
few minutes). From 2026-12-08 that job BECAME the title, which is why titles
kept moving: the tab that built the phone app was renamed by each of its seven
jobs. Now each new job joins the session's jobs and asks the judge.

- **Caught in the heartbeat the call fires.** For a claude window whose
  payload nothing else read (the running state: almost every tool call), the
  heartbeat reads the payload's first 1536 bytes with the `read` builtin
  (`TASK_PEEK`): no fork, ~0.6 ms of one-byte reads (bash reads a pipe a byte
  at a time; 8 KB measured 3.4 ms). `task_seen` stops at a bash pattern test
  unless the head holds `agent-time start`, then needs a main-agent (no
  `agent_id` before `hook_event_name`) `Bash` or `mcp__pty__run` call whose
  command has `agent-time start "<what>"` or `'<what>'` (3–200 chars, no quote
  or backslash) in command position: first in the command or after `;` `&`
  `|` `(` `{` or a newline, before any `<<` (a heredoc body is text), and not
  a bare `<placeholder>`. Live on 2026-12-08 the first version took any
  mention: the orchestrator spawned a child with its brief in a heredoc, the
  brief quoted the CLAUDE.md template, and the tab read `tmux/<what>`. The
  real payload (Claude Code 2026-12) is compact JSON in the order
  `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode`,
  `effort`, `hook_event_name`, `tool_name`, `tool_input`, `tool_response`,
  `tool_use_id`, `duration_ms`, so the command sits a few hundred bytes in,
  well inside the peek. PostToolUse fires when the call has returned: a
  check in the same call (`agent-time start …; sleep 25; grep task …`) can
  never see the result; look from the next call. `<what>` goes through the same
  awk as a prompt does (`drift_update PAYLOAD JOB`; a run with no prompt), which
  adds it to the state's `job` lines and fires a retitle, whatever the cooldown
  (over a `/rename` it is only noted), and the title is re-composed from a mini
  payload rebuilt from the head. A state from before 2026-12-31 has one `task`
  line: it titles the tab as it did until the next prompt or job, which turns
  it into a job and has the judge look at the label on screen, so the upgrade
  itself renames nothing. Measured on the
  harness: a plain tool call runs 3 subshells and 3 external commands before
  and after; an `agent-time start` call pays a prompt's title forks, once per
  job (the same job restated is a no-op). No state yet means no
  prompt yet: nothing to title.
- **An agent-spawn child's task** (`spawn_task`): with `AGENT_SPAWN_ID` in the
  hook's env (agent-spawn's `new-window -e`; an adopted tab has none, and its
  title is its own), `meta.json`'s `task`, the parent's own name for the job.
  One jq, at title events of spawned children only. Any harness: for copilot,
  agy, codex, opencode and grok it beats every source except a user rename
  and (codex) the judge's label.
- **Precedence** (claude): a user's rename (unless a retitle fired after it,
  as before) > a retitle > the spawn task > ai-title > `session_title` >
  prompt. For a spawned child the brief starts from its spawn task instead of
  its first message and ai-title, which are only the pointer.
- **Display of a spawn task**: `custom`'s rules under its own key (`task\n<what>`): shown as
  written when it fits the title budget (no model call), else one condense
  ("An AI coding agent was given this job: … Name that job
  in a tab label of at most N characters … never add a name, acronym, or
  product it does not mention"). Over a label already condensed nothing stands
  in while the worker runs (the tab changes once); over a placeholder or raw
  text the words trimmed to the budget do.

**Grounded labels.** Every NEW model label (plain, judge, rename, task; not a
judge's "keep") must come from its input: each word is an input word, an
abbreviation of one (its letters in order, same first letter: "Mgmt" from
"management"), a plural of one, a single character, or one of a short list of
generic label words a condenser may add (fix, cleanup, review, sweep, prep…,
`GROUND_GENERIC`). Anything else is the model's invention (a name or acronym
that would make the tab read as another job): the condense fails (negative
row, old label stays). One awk in the detached worker, text through
`ENVIRON`. `AGENT_TAB_GROUND=0` turns it off for test harnesses whose fake
condenser answers a fixed label; the real `run-shell` never carries it.

### 2. `scripts/agent-tab-watcher.sh` (presence daemon)

Singleton, spawned from tmux.conf, polls every 1 s. The pulse is NOT
driven by that loop any more (2026-10-07): a tick is 1 s of sleep *plus* its
work (`ps -ax` ~250 ms, then a per-file subagent scan ~450 ms and a cold
compaction-lineage walk ~1.5 s per session every 60 s — both since cut, see
"No compaction lineage walk" below), so per-tick toggling gave 1.7 s phases
with 4–6 s spikes. A forked child, `blink_loop`, owns
`@agent_blink` and flips it every second while the loop's flag file
(`$TMPDIR/agent-tab-blink.$UID`) exists; the loop only raises or lowers the
flag (any window `running`, a workflow, or cua). The child exits as soon as
the parent is gone or a *different, non-empty* pid owns the pidfile. An empty
or unreadable pidfile is neither a reason to exit nor to skip the beat — the
parent is alive, so the child keeps pulsing (an empty read used to mean
"exit", and the truncate-then-write restamp made ~1–2 children a day misread
themselves as superseded and freeze the pulse for good). The parent re-forks
the child on any tick that finds it dead (`kill -0`), and on exit kills it
only after checking bash's job table (`jobs -rp`) that `BLINK_PID` is still
its own unreaped child — a bare `kill "$BLINK_PID"` could SIGTERM an unrelated
process once a dead child's pid was reused. The child naps with
`sleep & wait`, not a foreground `sleep`, so that kill lands at once instead
of pending until the nap ends (bash defers trapped signals during a
foreground command); its trap reaps the nap. So there is still exactly one
toggler, and it cannot silently stay dead. The singleton guard is
ownership-aware: each start reaps any prior instance (by PID file, plus a
`pgrep` sweep for stragglers whose PID file was lost — two live daemons would
both toggle `@agent_blink` per tick and cancel each other out) and only clears
the PID file if it still owns it, and signal traps route through `exit` so
`kill` actually stops the daemon — every `prefix r` reload converges back to
one watcher (the naive check-then-write version leaked a daemon per reload). It
matches agent processes to windows by TTY (`ps -o comm` basename
`claude`/`codex`/`opencode`, a grok one (`is_grok_comm`, see "Grok" below),
plus the bare `N.N.N` pattern — Claude's binary is
version-named and `#{pane_current_command}` reports that, so formats can't
detect presence). Reconciles:

**Ahead of the hooks (2026-12-22).** Claude writes `busy` / `waiting` /
`idle` / `shell` to `~/.claude/sessions/<pid>.json` ~10 ms after the change;
its hook writes the raw tmux state 0.3-1.5 s later, or not at all (Esc; a gate
answered over a long tool). `serve` watches those files (kqueue, no polling:
agent-state/src/watch.rs) and posts the agent-state notice when a status
flips, so it and every sidebar derive again at once. Two rules read a flip at
least a second newer than the raw state: `needs-input` + `busy` is answered
(`A5`, not a raised ask), `running` + `idle`/`shell` is a turn stopped with no
Stop (`A6`). Codex, OpenCode, Copilot and agy have no such file: their hooks
are what there is.

**The publisher (2026-12-05).** `agent-status serve` is what the tab bar
draws from (see "One source" at the top). tmux.conf starts it next to the
watcher (`run-shell -b`, a no-op if `~/.local/bin/agent-status` is missing);
`serve` is a singleton by itself (`serve.lock` under
`~/.local/state/agent-status/`, a second start exits 0 at once) and writes
`serve.pid`. The watcher checks that pid with `kill -0` each tick (a builtin
`read`, no fork while it is healthy; a NEW pid value costs one
`ps -o command=` to confirm it really is `agent-status serve`, cached while
the file names it, so a reused pid is not mistaken for a publisher) and
restarts a dead one at most every
10 s (`AS_RESPAWN_EVERY`); after 20 ticks with none alive it sets the global
`@agent_status_down` (the red `!`), cleared on the first tick one answers.
`serve` re-derives only on the STATE NOTICE (25 ms debounce; measured
notice-to-`@agent_show` ~130-165 ms on a private server, the setter's own
tmux calls included); its 2 s / 30 s timeouts re-check time-based rules
from its last snapshot without reading tmux, so a raw `@agent_*` write
that posts no notice stays undrawn until the next notice. For that the
watcher now posts the notice on any tick that wrote an option
(`changed`), not only on a state move (a dropped `@agent_cua`, a cleared
hold), the indicator's `set_state` on every write it makes (a same-state
`@agent_ask_bg` / `@agent_detail_kind` / `@agent_pending` /
`@agent_turn_*` write moves verdicts too), agent-pause.py after its orphan
put-back, `space.sh sync` when `@space_hidden` moves, and `kids_apply`
after every kids write (the watcher sets
`KIDS_NO_NOTICE`, its own end-of-tick notice covers it). The watcher's
per-tick read also carries `@agent_busy` (fed to the kids lib as each row's
BUSY when the publisher is alive, `KIDS_BUSY_FROM=published`; else a fresh
`agent-status batch` as before; `kids_reconcile` always asks fresh) and
`@agent_motion` (raises the blink flag, so a held turn or busy children
pulse). Derived options are not in resurrect's `PERSIST_WIN_OPTS`: a
restore starts clean and the first publish fills them.

- agent present, no state → seed `idle`
- agent present, no `@agent_kind` → the agent's comm (`codex`, `opencode`,
  `grok`, else `claude`; see "Kind at launch" below)
- state `running` but the session says otherwise → back to `idle` (see below)
- codex `needs-input`/`running` whose rollout ended the turn after the state
  was stamped → `idle` or `done` (see "Codex turn ends" below)
- no agent, state **or** summary set → unset both options (covers SIGKILL,
  `kill-pane`, crashes — SessionEnd is best-effort and codex has none; the
  summary is read separately so an orphaned title written by a slow
  condenser after the agent died is still reaped). Collected only after
  `GC_TICKS` agent-less ticks in a row; `@agent_workflow`/`@agent_cua` are
  held until then too and dropped with the rest (see "Agent slots")
- no agent yet, fresh `@agent_born` → left alone; agent present + `@agent_born`
  → the mark is dropped (see "Born an agent" below)
- no agent, `@agent_asleep` set → left alone, every tick the marker stands
  (AGENT SLEEP: the agent was terminated on purpose and the tab must keep
  reading as that idle agent; a wake that failed is `agent-sleep.sh sweep`'s
  to clear). The marker rides the tick's one `list-panes` read.
- agent present, `@agent_asleep` set → `asleep_woke`: if the agent's process
  started AFTER the marker's epoch (`ps -o etime=`), it is the woken one, so
  the marker is unset and, if the tab still reads `idle`, `@agent_since` is
  restamped `"<now> idle"` (both guarded on that exact marker, in a
  `cas_write`). This is the every-harness wake: agy's `--conversation`
  resume fires no SessionStart, and a hook-less Codex (hooks not trusted)
  fires none either. A process older than the marker is the one the sleep is
  killing, and one ps cannot date wakes nothing; both are cached per pid and
  marker so ps runs once. The SessionStart path below usually wins the race.

Every harness's own hooks honor the marker the same way (round 2): its
SessionStart (`idle <kind>`: claude, abby, codex, opencode, grok, copilot,
agy) unsets the marker and restamps the idle clock only when the marker was
set, and reads the start as a resume, so the title stays (OpenCode's plugin
always says `startup`); its SessionEnd (`clear <kind>`) leaves every
`@agent_*` option alone while the marker is set. Codex's owner binding does
not clear the tab on the wake's session switch when the marker's sid is the
new owner session.

**Born an agent** (2026-10-15, Mack: "make sure new agent tabs aren't briefly
new shells, they go right being agents"). A claude tab is a plain zsh that
`.zshrc` turns into claude (`ZSH_AUTOSTART`), so for the 1–3 s before
claude's `SessionStart` hook nothing marked it: it counted as a shell (the
⌥N shell numbering, the sidebar's SHELLS, the tab name `zsh`), then flipped.
Now every place that opens one (`prefix k` / `C-k` in tmux.conf and
spaces.conf, `claude-dir-picker.sh`, `closed-tabs.sh` reopening a claude/codex
tab) follows its `new-window` with `run-shell -C "#{@agent_birth} <kind>"` in
the SAME command list. `@agent_birth` (agent-birth.conf) sets what
`SessionStart` would set first — `@agent_state idle`, `@agent_since`,
`@agent_kind`, the `<project>/New Session` summary (closed-tabs then puts the
tab's old name back) — plus `@agent_born <epoch>`. tmux runs a command list as
a unit and draws after it, so no client ever sees the window as a shell.
It is an option run through `run-shell -C`, not a `command-alias`: tmux parses
a whole config file before running any of it and expands aliases while
parsing, so an alias would be unknown to tmux.conf's own `bind` lines on a cold
start, and one unknown command fails the entire file.

The mark exists for the GC above, which would otherwise collect the window as
an agent that died (no claude process yet). `BIRTH_GRACE` (30 s): while the
mark is that fresh and no agent pane is found, the window gets no GC streak at
all. The first tick that finds the agent unsets the mark, and from then on it
is an ordinary agent window (quitting claude clears it through `SessionEnd` as
before; `clear_state` unsets the mark too). If claude never starts, the mark
expires and the window is collected like any leftover — a shell again after
`BIRTH_GRACE` + `GC_TICKS` seconds. Tests: `tests/test_agent_birth.py`.

Hook-set states are never overridden while the agent lives, except by the
agent's own record of its turn (the two reconciles below):

**Stuck `running`** (fixed 2026-08-20, reported from the field: a tab pulsing
for a session that wasn't doing anything, "when I hit esc a few times to
interrupt"). **Interrupting a turn fires no hook at all** — there is no
interrupt/abort event in the wired set, and Esc produces neither `Stop` nor
`StopFailure` — so `@agent_state` stayed `running` and the tab pulsed until the
*next* completed turn. The same stuck state arrives from a missed `Stop`, a
hook that failed to run, or the deliberate `SessionStart(compact)` skip.

Rather than hunt the cause, the watcher reconciles against ground truth:
`~/.claude/sessions/<pid>.json` carries a **`status`** field (`busy` | `idle`)
that Claude Code maintains itself. A `running` window whose session reads
`idle` goes back to `idle`. Notes:

- **Only `running`.** Attention states are "always asserted, discharged by
  focus" by design, and a session sitting on an open permission gate *also*
  reads `idle` — clearing those from here would silently drop live prompts,
  which is the one thing this indicator must never do. Verified: `needs-approval`,
  `needs-input` and `done` all survive on an idle session.
- **Three consecutive idle ticks, not one.** At turn start the hook and
  Claude's own status write race, so a single tick can legitimately see
  `running` against a stale `idle`. Acting on that would clear the tab for the
  *whole* turn, because `heartbeat` re-arms `running` only from
  `running`/`needs-input` — never from bare `idle` — so nothing would put it
  back. 3 s of latency on a tab that used to stay stuck indefinitely.
- **Codex too, by a different route** (added 2026-08-20). Confirmed the same
  bug there by experiment: interrupting a streaming codex turn left the tab at
  `running` for 12 s+ while the pane read "Conversation interrupted" — codex
  fires no hook on abort either. It has no `~/.claude/sessions` equivalent and
  no pid→thread mapping the watcher could follow, so the signal comes from its
  **rollout stream**, which records turn boundaries explicitly: `task_started`
  opens a turn, `task_complete` closes it, and an interrupt writes
  `turn_aborted` (51/41/8 across the on-disk corpus). Live iff the most recent
  of the three is `task_started`. `agent-tab-indicator.sh` stashes the thread's
  `rollout_path` in `@agent_rollout` — it already reads that row on every codex
  hook to check `thread_source`, so the path costs one extra column — and the
  watcher tails **64 KB** of it, never the whole file (rollouts reach 27 MB
  here; p90 791 KB; across the 389 rollouts that end between turns, the last
  turn end starts at most 29 KB from EOF). Unknown status values and a
  missing/unset path are deliberate no-ops. (256 KB until 2026-10-08.)
- **The last-marker scan is `awk`, not bash string ops.** The obvious
  `${chunk##*"$marker"}` idiom for finding a last occurrence is O(n²) on a
  256 KB string and hung the function outright on the first large rollout it
  met. One linear pass instead: 13 ms on a 6.4 MB file.
- **Cost.** The rollout is looked at only for a window *already* showing
  `running` (or a codex `needs-input`, below), and READ only when it changed:
  the last answer is cached per window with its path and reused while the
  change stamps (builtin `-nt`; every doubt reads as changed) say the file has
  not moved. A live turn, which writes constantly, still pays about one read
  per tick; an open prompt, which writes nothing, pays one read in all. The
  entry is dropped on any tick the window does not ask (it left those states,
  lost its agent, or closed). Claude's path stays fork-free. Known
limitation: a one-shot `claude -p` exits right after `Stop`, so its `done`
tint is GC'd within ~1 s. Per-window state also means two agents in one
window share a single state (last writer wins).

**Codex turn ends** (2026-10-08). Esc on a codex approval prompt, or Esc
mid-turn, fires no hook, so the tab stayed yellow after the prompt was gone
(and a `running` tab waited for the rule above). The rollout records it:
`turn_aborted` (reason `interrupted`) or `task_complete`. A codex window
(by the agent's comm, in both states, never by `@agent_rollout` alone: a
claude window can carry a stale path left by an earlier codex in the pane)
in `needs-input` or
`running` whose **last** turn marker is one of those two, timestamped
**strictly after** the state's `@agent_since` stamp, ended the turn that state
belongs to, so the watcher writes what the indicator would have:

- `task_complete` = its `Stop`: `done` (`idle` if the window is viewed with
  WezTerm frontmost, the Stop path's `viewing_now`), detail `done` /
  `turn finished` (the Stop's fallback text: the reply itself would need the
  indicator's jq sanitizer).
- `turn_aborted` = its `interrupt` mode: `idle`, with the detail unset as
  `SessionStart` and `clear_state` do.
- Both unset `@agent_pending` and restamp `@agent_since`, all in **one tmux
  call**. The event log records the transition once, a tick later, like any
  watcher write.

An open prompt is still inside its turn, so it has no turn end after its
stamp; an older turn end (before the stamp, or in the stamp's own second,
where a queued message can race the previous turn's end) is ignored, and a
stamp that does not describe the current state is "don't know" for that
tick. Same three-tick hysteresis as above, so a `Stop` hook or the terminal
bridge's `interrupt` normally lands first. A `running` tab whose last turn
end predates its stamp, or whose agent is not codex, keeps the older rule
(`idle` after the streak, state only). Exact line shape matched (codex 0.160, every rollout on disk):
`{"timestamp":"2026-10-04T21:53:53.001Z","ordinal":594,"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"…","reason":"interrupted",…}}`,
with `"ordinal"` absent in older files. The line's own `timestamp` is
compared rather than `payload.completed_at`, which 6 of 138 aborts and 21 of
1468 completes lack. There is no rollout error event to map to `failed`:
none appears anywhere on disk, so none is inferred.

**Kind at launch** (2026-10-08). Codex's first hook (`SessionStart`) waits
for the first prompt, so a freshly started codex was seeded `idle` with no
`@agent_kind` and showed no ⬢ in the sidebar or menu. Discovery already runs
one single-pid `ps` per new agent pid; it now also records that pid's kind
(comm `codex`, `opencode`, `copilot`, `agy`, a grok comm, else `claude`). A live agent window with a state and no kind
gets it, riding in the `@agent_since` stamp's tmux call (the idle seed always
stamps, so a fresh window costs no extra fork; a held state without a kind
pays one call, once). A kind already set is never overwritten, and none is
written without a live agent, so it cannot race the GC that unsets it.

**Copilot and agy** (2026-11-10). Presence and kind only. Comms `copilot`
(the Homebrew cask's single-executable `copilot`, which runs the CLI under a
restart supervisor of the same comm, both on the pane's tty: the lowest pid
wins, as ever) and `agy` (one native Go binary) are in `is_agent_comm` and
`AGENT_PAT`, and count only as their TUIs, on one more single-pid `ps -ww -o
args=` for a new pid (`copilot_tui_args`, `agy_tui_args`): not with
`-p`/`--prompt` (also glued, `-pTEXT`; agy's `--print` too; agy's
`-i`/`--prompt-interactive` IS the TUI), `-h`/`--help`, `-v`/`--version`, or
a first bare word that is one of their subcommands (copilot: `app login help
init config update version workflow sessions memories plugin mcp skill
instruction lsp sandbox completion`; agy: `acp agent agents changelog help
install mcp mic-serve models plugin plugins remote-control update`), options
with a value skipped. A born `copilot`/`agy` tab (⌘E) therefore keeps its
birth, and an unhooked one is seeded `idle` with its kind. Neither keeps a
per-pid status record, so they never fall through to the Claude session file
or a stale codex rollout; their backstops read the session's own store, which
the hooks name in `@agent_record` (read with the tick's one `list-panes`):
copilot's events.jsonl (`copilot_tail`: an Esc's persisted `abort`, a
turn-ending `session.error`) and agy's conversation db (`agy_status`: tool
approval waits → `needs-input`, the background-task drain of a held Stop).
See "GitHub Copilot CLI" and "Antigravity CLI" above.

**Grok** (2026-11-02). Presence, kind and turn state, as OpenCode has them:

- **Identity** (`is_grok_comm`, builtin regex
  `^grok(-(macos|linux|windows)-[a-z0-9_]+)?$`): comm basename `grok` (the
  `~/.grok/bin/grok` symlink) or the real binary's own name when it is
  launched by its path, `grok-macos-aarch64` (ps/pgrep may hand back its
  16-char p_comm, `grok-macos-aarch`, which the same shape covers). The
  platform word is spelled out so `grok-mcp-server` is not a grok. Never
  `agent`: another symlink to the same binary, far too generic a name.
  `AGENT_PAT` (the tick's pgrep) carries the same alternative.
- **Only the TUI is an agent** (`grok_tui_args`, on one more single-pid `ps
  -ww -o args=` for a NEW grok pid, as for opencode). Firmly not (cached like
  any verdict): `-p`/`--single`/`--prompt-file`/`--prompt-json` (a headless
  turn) and `-h`/`--help`/`-v`/`--version` (also `--help=…`/`--version=…`, and
  any single-dash word starting `-p`, `-h` or `-v`: clap takes a glued value,
  `-phi`, `-p=hi`). Probably not: the first bare word is a non-TUI
  subcommand (`agent leader worker clone completions doctor du disk-usage
  export help inspect login logout mcp memory models plugin sessions setup
  trace update usage version v worktree wrap`). Options that take a value
  skip it; `-r`/`--resume` and `-w`/`--worktree` take an OPTIONAL one (the
  next word, unless it is an option or a subcommand: `grok -r sessions` is
  the sessions command); `--` only ends the scan (a subcommand word before
  it still decides; words after it are prompt text). Everything else
  (`grok`, `grok "fix x"`, `-c`, `-r ID`, `dashboard`) is the TUI.
- **"Probably"**, because `ps` joins argv with spaces and loses the quoting:
  `grok "help me fix X"` reads `grok help me fix X`. So a subcommand-word no
  holds only while the pid has no SESSION RECORD (`grok_has_record`: its
  `grok-<pid>.json` where grok-session-track.sh writes it,
  `$TMUX_ASSISTANT_RESURRECT_DIR`, else
  `${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/tmux-assistant-resurrect`; else
  `~/.grok/active_sessions.json` listing the pid; the record first, since that
  map has been seen `[]` while a TUI ran). Such a no is remembered in
  `GK_SOFT` and asked again every tick with a `[ -f ]`, no fork, so a record
  written later makes it an agent without another `ps`. A headless flag stays
  a no whatever a record says. The same rule is ported to agent-pause.py,
  agent-ui (`actions.rs`, on the real argv), assistant-save.sh and
  closed-tabs.sh.
- **Ground truth** (`grok_status`, Claude's session-file question answered
  from Grok's own records). `active_sessions.json` (`[{session_id, pid,
  pid_start, cwd, opened_at}]`; `/new` and `/resume` rewrite it) maps the
  pid to its session, re-parsed (builtin) only when it or its directory
  moved; the session's `~/.grok/sessions/<cwd, URL-encoded>/<sid>/events.jsonl`
  is found once per id by a glob. Its LAST LINE decides (`GROK_LAST_BYTES`,
  4096): `turn_ended` (outcome `completed`, `error` or `cancelled`, so an
  interrupt that fired no hook still ends here) is idle; `turn_started` or
  any in-turn event (`phase_changed`, `loop_started`, `first_token`,
  `tool_*`, `permission_*`, `mcp_tool_call_*`) is busy; the session-start
  `mcp_*` events are unknown. Anything else falls back to one awk over the
  last 64 KB (`GROK_SCAN_BYTES`) for the last `turn_started`/`turn_ended`;
  none is unknown. Nothing is written between a `turn_ended` and the next
  `turn_started` (checked on a live session). `GROK_HOME` (default
  `~/.grok`) moves the root (tests).
- **Used** where OpenCode's status file is: the stuck-`running` reconcile
  (only `running`, state only, three ticks; a grok pid never falls through
  to the Claude session file or a stale rollout; `needs-input` is never
  cleared), and the expiring `@agent_pending` of an answered prompt, which
  becomes `running` while the record says busy. Asked only for a grok window
  that is `running` or whose pending stamp just expired; cached per window
  and read again only when the file moved (CHANGE STAMPS). While a turn
  runs the file grows by ~17 KB a minute, so a running grok tab pays one
  small `tail` a tick, as a running codex tab does; a stuck one pays
  nothing. Entries no window asked for are dropped at the tick's end.

**Agent slots** (2026-10-10). The number labels in agent-ui's Option-W menu
and sidebar are sticky: they are taken lowest first, and while an agent stays
Active its number never changes. When it leaves, its number is freed and every
other agent keeps its own. agent-ui reads the per-window option `@agent_slot`
(decimal, ≥ 1). For an agent that has not been stamped yet, agent-ui computes
the same assignment itself, so the rule below is a contract. Change every
side or none.

Two writers share one implementation, the **SLOT CORE** in
`scripts/agent-core-lib.sh`, which `agent-tab-watcher.sh` and
`agent-tab-indicator.sh` both source.

- **Eligible** means the window is in the **Active** set:
  - `@agent_state` is `running`, `failed`, `needs-input` or `done`;
  - or `@agent_state` is idle AND `@agent_pending` is an epoch no older than
    600 s (`SLOT_PENDING_TTL`);
  - or `@agent_workflow` is set;
  - or `@agent_cua` is set.

  This is agent-jump's queue plus working, i.e. the menu's Active tab, so a
  `done` with a gear counts, as working. Idle with pending is an answered
  prompt: clear-current discharges `needs-input` to idle and stamps
  `@agent_pending`, and the heartbeat turns it back into `running`. The agent
  keeps its number through that.

  The 600 s bound exists because the stamp clears only on the next prompt,
  SessionStart or SessionEnd. An approval answered with No or Esc fires no
  resume hook, so without the bound an idle agent would hold its number
  indefinitely. A Claude dialog still up is the exception: the watcher renews
  its stamp once it is 300 s old, for as long as Claude's session file says
  `waiting`, so it stays a seen ask, answerable from the phone. A session file
  the watcher cannot find renews nothing: the stamp expires, and a gate past
  600 s is taken off the list (never from an unseen `needs-input`). Past 600 s, or for a stamp that is not plain digits (at most
  18 of them), the window is not Active, and the watcher unsets the stamp
  itself so it does not linger. The heartbeat's own 3600 s re-arm gate is
  unchanged, but the stamp no longer lives that long.

  A seen `failed` gets no pending at all: a dead turn never resumes, and a
  new prompt sets `running` by itself. A seen `done` (idle, no pending), no
  state, and no agent are not Active either.

  The window must also have at least one link in a session outside
  agent-jump.sh's `EXCLUDE` (`agents stash scratch btop-popup`). The core
  keeps that list as `SLOT_EXCLUDE`, and the test pins it to agent-jump's byte
  for byte. A window linked into several sessions has one window option, so it
  holds one slot.
- **Stamped at the source.** When `set_state` puts a window into the Active
  set, the hook stamps the number in the same tmux call as the state write.
  This applies to any state change into `running`, `needs-input`, `failed` or
  `done`, and to idle with a pending stamp.
  - A cheap look comes first: one `display-message`, no lock and no list. A
    window that already holds a valid slot keeps it, and that is what makes it
    sticky. A window whose session is hidden is left to the watcher.
  - Otherwise the hook takes the slot lock and does one `list-windows -a`.
    It then takes the lowest number that no *other* Active, visible window
    holds.
  - If a window that is no longer Active still carries that number (the tick
    has not released it yet), the unset rides in the same call. The number
    moves in one step, and two windows never both carry it.

  The `@agent_pending` writes moved into `set_state`'s command list for the
  same reason (`pend_op`): clear-current's idle + pending and the heartbeat's
  running + unset each land as a unit. A stamp in between would read bare idle
  and give the number away.
- **The watcher is the backstop.** It stamps windows that became Active
  without a hook (a gear, a robot), releases slots, and repairs. It decides
  from the tick's one `list-panes` read, which carries `#{@agent_slot}` and
  `#{@agent_pending}` ahead of the free-text fields. That decision is
  fork-free. It is judged *after* the reconcile, so the tick's own writes
  count at once: the stuck-`running` reconcile, the seen-it discharge (now
  idle + pending in one call), and the GC. Only when something must change
  does the tick take the lock and re-read (`list-windows -a`: a hook may have
  stamped since). It then decides again from that read and writes in one
  call.
- **The slot lock** is a file, `$TMPDIR/agent-slot.$UID.lock`, created O_EXCL
  (noclobber, a builtin) and holding `<pid> <epoch>`.
  - **Not `tmux wait-for -L`.** Measured on tmux 3.7c on a private server: a
    waiter that is killed stays queued as a ghost, and the ghost swallows the
    next `-U`. After one killed waiter, "unlock, then lock" never acquired
    again. A holder killed mid-section leaves the channel locked for good, and
    every later hook and tick would block.
  - **Stale holds.** A dead holder (`kill -0`) or a hold older than 2 s
    (`SLOT_STALE`) is broken by the next waiter.
  - **No queueing behind a live holder.** A section takes milliseconds, so a
    waiter that sees the same live holder pid on 3 consecutive polls
    (`SLOT_GIVEUP`, 25 ms apart) gives up. The hook skips its stamp, and the
    watcher's next tick stamps the window. The watcher also retries next tick.
    Measured on a private 175-window server: a hook blocked by a live holder
    took 125–129 ms. An unblocked stamping hook took 76–77 ms, and the
    previous ~1 s wait made the blocked hook take 1.30 s.
  - **Release.** Holders release on every path, signals included: the hook
    traps INT, TERM and HUP while it holds the lock, and the watcher's
    cleanup releases it.
  - **Worst case.** A racing break can at worst produce a duplicate, which the
    tick repairs.
- **Release.** A window that holds a slot but is not eligible has it unset.
  That happens when the agent goes idle (a seen `done`), when it exits, and
  when the window is parked into `stash`. A closed window just leaves the
  read, and its number is free from that tick on. No other window's slot
  changes. If 1–4 are held and 3 finishes and goes idle, 1, 2 and 4 stay where
  they are, and the next window to become Active takes 3.
- **A missing agent pane releases nothing early.** tmux-thumbs (prefix+Space)
  swaps the agent pane out for the seconds its picker is up. This used to
  force `@agent_workflow`/`@agent_cua` off at once, which flickered the gear
  and, with the state idle, freed the slot. The agent came back with a new
  number. Now both flags are held, like the state, until the GC streak
  (`GC_TICKS`) expires, and only the GC drops them. A one-tick flicker of the
  workflow/subagent detection *with* the pane present is not debounced.
- **Keep.** An eligible window keeps a valid slot that no other eligible
  window claims. Valid means `^[1-9][0-9]{0,8}$`, canonical decimal, so `0`,
  `-1`, `x` and `007` are junk. When two windows claim the same slot (after a
  restore, for example), the lower window id keeps it. Ids compare as numbers,
  so `@12` beats `@100`.
- **Assign (the watcher).** Every other eligible window gets the lowest
  positive integer that no eligible window holds. That covers a window with no
  slot, one with junk, and the loser of a duplicate.
  - When several need a slot in one tick, they are filled in this order:
    session name in **byte** order (as under `LC_ALL=C`, so `Zeta` comes
    before `alpha`), then window index, then window id.
  - A linked window sorts by its byte-smallest visible session and its index
    in that session.
  - The compare is bash's `[ \> ]` `test` builtin, which uses strcmp whatever
    the locale. `[[ > ]]` would collate by tmux's UTF-8 locale.
- **Stateless and restart-safe.** Every decision comes from what tmux holds.
  A window that holds only a slot is skipped by the reconcile loop's fast
  path, and its slot is released from the read. A restart re-reads the slots
  and never renumbers them.
- **Writes only on change.** A steady tick does not write, lock or fork. The
  slot writes are one call. `refresh-client -S` for the tick's state changes
  is its own call *after* that one. A set on a window closed since the read
  fails, and a failure ends the rest of a tmux command list, so the redraw
  must not ride behind it. It cannot go in front either: with no client
  attached, refresh-client itself fails.

Tests: `tests/test_agent_slots.py`, which also exercises the hook.

**Liveness.** The daemon is the single point of failure for the blink, the
workflow gear and the GC, and its death is silent — a frozen pulse is the only
tell, and it is now easy to *miss*: `@agent_blink` unset renders as the second
color of each pair, and for the chip that is plain blue — i.e. a dead watcher
makes every running tab look idle rather than looking broken. (A workflow gear
freezes on dim teal.) That is why the guards below matter more than they used
to: the surface no longer reports the failure, so something else has to.

**Heartbeat.** Being alive is not the same as turning. Every liveness test
here — the pidfile, `ensure_watcher`'s `kill -0`, the `ps` identity check —
proves a *process* exists; none prove the *loop* is still going round, and a
tmux call or the `live_cua_pids` python wedging would leave a healthy-looking
daemon that quietly stopped reconciling. So the loop restamps its pidfile every
tick, making the mtime a liveness clock. **It is never truncated**:
`echo $$ > pidfile` truncates first, and a reader in that window sees an empty
file (~22% of reads in a tight loop) — which is exactly what killed the pulse
child above. A *claim* (startup, or a tick that finds the file empty/missing)
writes a sibling temp file and `mv -f`s it over (atomic rename). The per-tick
*restamp*, when the file already reads our pid, rewrites those identical bytes
in place with `printf … 1<>pidfile` (open without truncation; builtin, no fork
— an `mv` every second would be ~86k forks a day): readers see the same
complete content throughout, and the write still advances the mtime that
`ensure_watcher` and the roster read;
`ensure_watcher` treats a stamp older than **30 s** as a wedge and reaps the
daemon before respawning. The kill is `TERM` then `CONT`, because a wedge that
is *stopped* rather than blocked leaves the TERM merely pending — it would hold
the singleton while the respawn stacked a second daemon on top, and two
daemons toggling `@agent_blink` per tick cancel each other out. The loop also
re-reads the pidfile each tick and exits if a newer instance has claimed it,
which settles the same race from the other side. Verified end to end: a
`SIGSTOP`ped watcher is reaped and replaced on the next hook event, and a
healthy one is left alone across repeated hooks.

**Two rules if you add another guard here.** Both were learned by getting them
wrong first, on this daemon and on CuaNotch's probe queue the same evening:

1. *A liveness guard must settle who wins, not merely detect and restart.* Both
   first attempts created a second actor without retiring the first — here, a
   respawn stacked on a stopped-but-unreaped daemon (two of them toggle
   `@agent_blink` per tick and cancel out); there, a released in-flight flag
   while the blocked worker was still alive to wake up and publish a stale
   snapshot over a fresher one. The naive insurance converts a stuck-and-
   obvious failure into a subtly-wrong-and-invisible one, which is strictly
   worse than the bug it was written to fix.
2. *Validate with a forced failure, not with reasoning.* Reasoning about the
   happy path is what produced the bug, so it cannot be what confirms the fix.
   `SIGSTOP` the watcher, wait out the grace, fire a hook, and check that the
   old pid is gone AND that exactly one successor exists — then check that a
   healthy watcher survives repeated hooks unchanged. Rule 1's failure is
   invisible to any test that only asserts "something is running afterwards".

More generally: every move of work off a visible path — the fork reductions
above, a background probe queue — converts a loud failure into a quiet one, and
correctness on the happy path is exactly what those failures preserve. Budget a
heartbeat or a timeout on the new path as part of the move, not later.

Two further guards: it no longer
exits on the first failed tmux command (a transient failure is not a dead
server — it tolerates a streak and quits only once `tmux list-sessions`
confirms the server is gone), and `agent-tab-indicator.sh` re-asserts it on
every hook invocation (PID-file + `kill -0`; respawn via `tmux run-shell -b`
so it lands under the server, not under the hook process). So a death now
self-heals at the next agent event instead of persisting until `prefix r`.

**Background-workflow awareness** (Claude workflows here; codex's background
terminals and subagents light the same gear, see "Codex: background work
holds the tab"): a
backgrounded Workflow keeps running after the main turn's `Stop` fires, and
there's no hook for it. But the Workflow runtime writes a live dir
`~/.claude/projects/<proj>/<session>/subagents/workflows/wf_<id>/` and only
writes the completion file `…/workflows/wf_<id>.json` when it finishes — so a
workflow is in flight iff its runtime dir exists *without* that completion
file. Each tick the watcher maps each claude window pane → pid →
`~/.claude/sessions/<pid>.json` → sessionId/cwd → that session's workflow
dirs, and sets/clears the per-window `@agent_workflow` flag. The blink driver
also toggles while any workflow is in flight, not just while a window is
`running`.

**Background subagents wear the same gear** (2026-08-25). The Agent tool runs
in the background too, and a turn that ended with three reviewers still out
is in exactly the position of one with a fleet out. A subagent's transcript
`…/subagents/agent-<id>.jsonl` has no completion file, and its own tail cannot
be trusted: 2.1.245 writes `stop_reason: null` on the final record, and "last
record is an assistant text block" misfires on the text-then-tool_use gap,
which scales with the tool call's payload (23% of measured gaps beat 5s, the
worst 86s — an opus review of cua-notch v0.4.0 caught seven live agents
reading as finished). The **parent** knows: when a background agent finishes
the harness appends a `<task-notification>` naming its `<task-id>` to the
parent transcript, promptly — the same witness `agent-bg-pending` uses for the
session's state. So a subagent is finished when its parent was notified about
it *since its transcript last moved* (a resumed agent moves again and is
running again), or when its last record is the user's interrupt marker (the
parent is never notified for an Esc); otherwise it is running, for at most the
workflows' one-hour backstop. The parent transcript is read incrementally
(bytes appended since the last look) and the interrupt verdict is cached by
mtime+size. CuaNotch's `tallyNotifications`/`subagentInterrupted` apply the
same three rules; `check-invariants` pins the tag, the marker, the tail
budget and the hour.

**The subagent's own meta comes first** (2026-11-09, Claude Code 2.1.319).
Beside each transcript sits `agent-<id>.meta.json` (`requestShape`
`background`|`foreground`, and `"finished": true` once done). A FOREGROUND
(synchronous) Agent call is never sent a `<task-notification>`, so the rules
above held every finished one running for the hour: tab B sat `running`
with the gear after its turn ended. Now `"finished": true` (JSON true, at a
key position) → finished; anything else (no meta, `finished` absent or
false, a meta that is not a whole JSON object (torn) or is over
`SUBAGENT_META_MAX`) keeps the rules above. **`requestShape` is not
trusted**: Claude Code moves a running foreground call to the background
(ctrl+b, its 120 s auto-background timer, a queued message) without
rewriting it, so "foreground, not finished" can be a live agent; reading
it as finished dropped the gear and let stash.sh's park guard SIGTERM one.
The metas ride the same one `stat`; the verdict is a builtin read cached
by the meta's mtime+size (`subagent_meta_done`). Pinned with
agent-bg-pending's `_meta_done` and CuaNotch (`SUBAGENT_META_MAX`, the
`"finished"` read).
A Monitor is never background work on any of these paths: the lib reads
only subagent transcripts and workflows, and agent-bg-pending's task
detector counts only a moved MCP call or a Bash `run_in_background`.

**Cost: one `stat` per session.** Sessions carry dozens of subagent
transcripts, so the subagent check stats the parent transcript and every
`agent-*.jsonl` in ONE `stat -f '%m %z %N'` call per session, reads the
parent's notifications at most once, and forks `tail` only for a file whose
mtime+size changed; the workflow check forks nothing unless a runtime dir
lacks its completion file. The parent is read by a python that seeks to its
last offset itself (BSD `tail -c +N` took 3.2 s on a 41 MB parent) and is
the first non-shim `python3` on PATH (the pyenv shim the watcher inherits
costs ~260 ms per call; re-resolved if it vanishes).

The **first** read of a parent is bounded, not from byte 0: a notice older
than now − 1 h − grace can never finish an in-window subagent, so it starts
at the last assistant record stamped before that minus an hour. Assistant
records are the anchor because transcript timestamps are not in file order —
a queued `<task-notification>` is stamped when queued and written later
(trailing by up to 70 min; hook attachments by up to 78 h), and an assistant
record is stamped when its streaming started but written when it ended, so a
notice written just before one can carry a later stamp (worst seen across 198
parents on 2026-10-07: 788 s). Hence the hour of slack. No anchor found → it reads everything.
Bounded and full reads gave identical answers for every live session.

Transcript text is untrusted: notification ids must be `[A-Za-z0-9_-]+` and
epochs all digits before anything reaches `$(( ))` — a crafted
`<task-id>abc=a[$(cmd)]</task-id>` used to run `cmd` through bash
arithmetic (fixed 2026-10-07; the unit test reproduces it).

Measured 2026-10-07 at load average ~200, both checks, all 14 live sessions:
cold (first tick) 213–279 ms total, warm 138–151 ms. The parts: a session
with no `subagents/` dir costs under 1 ms, and one whose dir holds only
stale transcripts still pays its one `stat` (5–15 ms at that load). A
session with in-window subagents also pays a python run (~20 ms startup at
best) on its first read and whenever its parent has grown: 40–90 ms cold,
5–45 ms warm.

**No compaction lineage walk** (removed 2026-10-07). On 2026-08-25 a
compacted session's `subagents/` had moved under a new sessionId while
`~/.claude/sessions/<pid>.json` still reported the old one, so the guards
looked in an empty dir and a park SIGTERMed two live reviewers.
`resolve_session_bases` then grew a transitive walk that grepped every
transcript in the project for an `"isCompactSummary":true` record naming the
old transcript — 643 MB, ~8 s per session, cached only 60 s, which made
watcher ticks take tens of seconds. Measured 2026-10-07 across all 1.9 GB of
`~/.claude/projects`: 6 transcripts carry a compaction summary and every one
references only itself — current Claude Code compacts in place, so the
sessions file's id is authoritative and the walk is gone. If Claude Code ever
reverts to new-id compaction, that tab loses its gear and `stash.sh`'s park
guard can't see that session's subagents; the signature is a compaction
summary naming a *different* `<sid>.jsonl`.

**Staleness rule** (changed 2026-08-19): a runtime dir counts as live iff one
of its transcripts (`agent-*.jsonl` / `journal.jsonl`) moved in the **last
hour** — a plain age test, deliberately. mtime is the only liveness signal
there is, and it lies in both directions, so the hour is a compromise between
two opposite failures:

- The old floor was 600 s, which darkened the gear on workflows that were
  still running — transcripts go quiet during API backoff, a tool with no
  timeout, or a subagent sitting on a permission gate. Worst quiet gap measured
  on this machine: **394 s**, so 600 s was a near miss. An hour gives 9× that.
- Anchoring "live" to the session's own start instead (transcript newer than
  `~/.claude/sessions/<pid>.json`'s birth time) was tried and reverted: it
  short-circuits permanently for any dir created during the session, so one
  crashed run would pin the gear until the agent process died. That is not
  merely a stray glyph — `done` + workflow renders the tab **untinted** by
  design, so a pinned gear suppresses that window's green for the rest of the
  session, and every later finished turn reads as still-working. It fails in
  the direction that hides work, which is the exact signal the gear exists to
  protect. A bounded 1 h wrong beats an unbounded one, and a plain age test
  self-heals without depending on how Claude Code happens to renew session
  files.

CuaNotch's `runningWorkflows()` carries the identical rule — **this is one of
two places**, alongside `session_has_running_workflow`; change them together or
the tab and the notch disagree about the same workflow.

> **Copy across surfaces, point within one.** A rule the tab bar and CuaNotch
> both enforce is stated *in full on both sides*, on purpose: whoever edits
> CuaNotch.swift's color block needs the rule in front of them, not a pointer
> into another repo they won't open. What keeps those copies honest is the
> marker — every one says "this is one of two places, change both" and names
> its twin. Don't "fix" that duplication by collapsing it to a pointer.
> Duplication *within* one document is the opposite case: collapse it. The
> approval-routing rule rotted in two spots (2026-08-20) precisely because
> those restatements were incidental — a wiring bullet that happened to mention
> the mapping — with no marker and no owner.
>
> Honest caveat on that reasoning: the marked copies have not rotted, but they
> are *days* old, and line 436 rotted in about one. So this is a design intent,
> not a track record — and when the markers were audited (2026-08-20) two of
> four were missing on the CuaNotch side, including one written two hours
> earlier by the person then arguing markers were doing the work. The marker is
> not a property these pairs *have*; it is one somebody has to remember. If a
> future audit finds them rotted anyway, the answer is probably a check that
> fails loudly — a test asserting the two constants match — rather than more
> prose.

One divergence is inherent and not a staleness-rule regression: the tab reaches
a session only through `~/.claude/sessions/<pid>.json` (pane → pid → sid/cwd),
so if that file is missing or lacks `sessionId`/`cwd` — pty wrapper, pid churn
— `session_has_running_workflow` returns "no workflow" and the tab goes
gear-dark while the notch still shows teal (it takes sid and cwd straight from
`agents.json` and never needs the pid mapping). Accepted: the tab has no other
route from a pane to a session.

### 3. Rendering (`tmux.conf`, Catppuccin v0.2.0)

Catppuccin builds `window-status-format` **once at load** from **global**
options — per-window `@catppuccin_*` overrides are impossible. Instead the
global `@catppuccin_window_default_background` / `_current_background`
options are set to a `#{?…}` lookup of the published `#{@agent_tint}`
(fail red, ask yellow, done green, else stock; `@stash_sel` and
`@agent_child` first).
Catppuccin pastes that string into all four tab segments that use
`$background` (number fg, middle-sep bg, text bg, right-sep fg), so the
whole tab tints consistently at render time. Constraints: the expression
must be space-free and quote-free (catppuccin's option reader splits on
spaces and strips quotes); tmux expands conditionals inside `#[…]` style
blocks (verified on tmux 3.6b).

Side effect of `fill=number`: the window NUMBER's fg is that same
expression, which would render a pastel digit on the blue/orange accent
(WCAG contrast 1.2–1.7 — illegible). The companion
`@catppuccin_window_*_color` conditionals darken the accent to crust
`#11111b` under any `@agent_tint` so the state-colored digit reads against it
(the one dark-ink test, `#{||:#{@stash_sel},#{@agent_tint}}`, is shared by
the chip, the glyphs, the label and the `↳N` mark).

`@catppuccin_window_*_color` is also the number chip's *background*, which is
what makes it the motion channel: `_default_color` resolves to
`#{?#{@agent_blink},#f5c2e7,#89b4fa}` whenever the window is in flight
(`@agent_motion`, agent-status's `working`), and to plain `#89b4fa`
otherwise. The watcher keeps `@agent_blink` toggling while any window has
`@agent_motion` (its per-tick read carries it). `_current_color` has no blink branch at all — that is the whole
implementation of "the selected tab never pulses". Both keep the crust
override on attention states, which is checked *first* so attention beats
motion. Contrast holds on both phases: the unselected digit is surface0
`#313244` on pink (8.2:1) and on blue (6.5:1).

**Why pink and not mauve** (changed 2026-08-19): the first cut pulsed mauve
`#cba6f7` ↔ blue and read as too subtle — mauve and blue have near-identical
relative luminance (0.467 vs 0.449) and sit in the same blue-violet family, so
the pulse moved *hue only*. Pink is L 0.638: a 1.42:1 brightness step on top of
a ~100° hue swing, so the chip visibly lightens as well as shifts. It is also
the only mocha hue still free — lavender/sky/sapphire are the blue family
(mauve's failure, worse) and rosewater/flamingo/maroon are the red family.
Pink sits 27° from needs-approval red `#f38ba8`, which sounds close but cannot
collide: attention states force the chip to crust, so a red chip and a pink
chip never exist on the same surface (and pink is far lighter, 0.638 vs 0.404).

The text options add the exception glyph, one `#{==:#{@agent_glyph},…}`
chain (teal `󰒓` gear, peach `󱎫` limit, violet `⏸` paused, blue `󰍽` cua,
yellow `◉` ask, then peach `󰀠` back from a snooze, nothing otherwise; crust
and unpulsed on a tinted tab; red `!` instead while `@agent_status_down`), a readable
fg on bright backgrounds (crust `#11111b`; peach `#fab387` instead of
`#cdd6f4` on an untinted tab with `@snooze_back`, so the mark reads even
when a hotter glyph holds the slot), and the summary with `#W` fallback:
`#{?#{n:#{@agent_summary}},#{@agent_summary},#W}`. The summary is
pre-shortened by the indicator script, so there is no render-side
truncation.

`rename-window` is deliberately **not** used for titles: it disables
`automatic-rename` per window and tmux-resurrect persists both the stale
name and that flag across restores. User options aren't saved by resurrect,
so stale summaries simply vanish.

### 4. Tick cost (2026-10-07)

A tick is one `LC_ALL=C pgrep -ax "$AGENT_PAT"` (claude, codex, opencode,
the grok forms, `N.N.N`; a new pid gets one single-pid `ps` for its tty,
cached per pid, and an opencode or grok pid one more for its argv), one `tmux list-panes -a` read
(US-separated, summary last), then the per-window loop. Windows with no
agent pane and no `@agent_*` option take a fast path with no writes. The
subagent verdict is reused until its inputs change, as judged by per-tick
stamp files (`agent-tab-watcher.$UID.$$.stamp.N`, removed on exit).
Measured live: first tick after a restart ~250 ms, steady ~100 ms with
~175 windows and ~13 agents. It was tens of seconds before the lineage scan
was dropped, and 279 ms average just after. Agent slots (2026-10-10) added two fields to the read and a builtin pass.
On a private benchmark server with 175 windows and 20 agent panes, 10 of
them Active, I ran 40 ticks per run, with before and after interleaved.
Median steady tick: before 46–47 ms, after 48–49 ms. That difference is
inside the run-to-run noise. The first tick, which stamped all 10 slots
under the lock with one extra `list-windows -a`, took 140 ms after against
114 ms before. On the hook side, a state change into the Active set costs
+6–8 ms when the window already has its number (one `display-message`).
When it has to stamp, it costs +19–26 ms (that read, the lock, one
`list-windows -a` and an `rm`), against a 50–53 ms hook before. A
heartbeat with no change is unaffected (25–28 ms both).
Delegated children (2026-11-17, §8) add ten fields to the same read and
a builtin pass, about 0.5 ms a tick; external subagents (2026-11-24, §8) seven
more, no fork. A tick forks only when a derived option changes, and then only
once (plus a child's detached `agent-spawn _deliver` at its turn end).

### 5. Agent event log (the sidebar's "log" section)

The watcher appends one line to `${TMPDIR:-/tmp}/agent-events.$UID.log` (a
trailing `/` on `TMPDIR` is dropped) whenever a tick **reads** a window's
`@agent_state` as different from what the previous tick read. Fields are
separated by US (`\x1f`), and each line ends in `\n`:

| # | Field | Value |
|---|-------|-------|
| 1 | `epoch` | integer seconds of the tick |
| 2 | `window_id` | e.g. `@123` |
| 3 | `session` | `#{session_name}` (first link, for a linked window) |
| 4 | `window_index` | `#{window_index}` |
| 5 | `state` | the new `@agent_state` |
| 6 | `prev_state` | the state the previous tick read (empty for a window first seen with a state) |
| 7 | `detail_kind` | `@agent_detail_kind` (empty on an `idle` line) |
| 8 | `title` | `@agent_summary`, else the window name (the roster's fallback) |
| 9 | `detail` | `@agent_detail` (empty on an `idle` line) |

An `idle` line always has empty detail fields, except a quiet restore's
(detail_kind `quiet`, "↩ replied to @<from>"; see "Agent-originated turns").
The seen-it discharge, the
stuck-`running` reconcile and a bare `SessionStart` change only the state, so
the window still holds the previous event's detail. Without blanking, an idle
line would repeat it ("idle, 3 tasks filed").

US, `\n` and `\r` are stripped from every value. All the fields come from the
tick's one `list-panes` read. Session, index, name and detail were added to that
read for this log: there is no extra tmux call, and the idle fast path is
unchanged.

What gets logged:

- **Restarts don't lose a transition.** A `prefix r` or ensure_watcher reap
  could otherwise drop a change made while no watcher ran. To prevent that, the
  watcher reads the file once at startup, and the first tick compares each
  window with the state on its newest log line. That only applies while the
  line's session and index still match the window id in the read, because ids
  restart from `@0` with the tmux server. A window with no such line is a
  silent baseline, so a restart never replays every window.
- **Only non-empty new states are logged.** A window whose state is unset (GC,
  `clear`) or that disappears writes nothing. If it later gets a state again,
  that line has an empty `prev_state`.
- **What the log compares is what tmux holds.** A change the watcher makes
  itself (the idle seed, the seen-it discharge, the stuck-`running` reconcile)
  is logged once, on the tick after it lands. A state that flips and flips back
  within one tick is not seen at all.

**Cap.** When an append takes the file past 2000 lines, it is rewritten to its
newest 1000 lines. The write goes to a temp file in the same directory and is
then `mv`'d into place. The watcher counts lines in memory, because it is the
only writer, so the cap check costs nothing per tick. A temp file left behind
by a killed instance (`agent-events.$UID.log.<pid>.tmp`) is swept at startup.
The thresholds are `AGENT_TAB_WATCHER_EVENTS_MAX` / `_KEEP` (test hooks).

**Only a regular file is written.** If the log path is anything else, nothing
is logged: a FIFO would block the daemon on `open`, and a symlink would
redirect its writes. A missing file is fine; the next append creates it.

Tests: `tests/test_agent_events_log.py`.

### 6. Agent-originated turns (quiet finish)

Mack's ask (2026-10-19): when an agent sits finished and *another agent*
messages it (tmux-mcp's `message_agent`), it works, and it finishes, he must
not be told. No green tab, no NEEDS YOU row, no notch glow: he did nothing,
and the work was for the other agent. He hears about it only when the agent
has something specifically for him. The shared contract lives with the
change (tmux-mcp writes the inbound side, the indicator decides, CuaNotch's
`cua-notch-agent-hook` reads the verdict).

**Quiet means invisible.** A quiet finish puts the window back to exactly the
attention state it had before the agent-started turn: an unseen green from
Mack's own earlier turn stays green (with its old `@agent_since` and detail),
an idle tab goes back to idle. The pulse while the agent works is still
shown; that is motion, not a notification. The only other trace is the
watcher's event-log line.

**Loud anyway** when:
- the turn's origin is Mack's, or unknown (no recorded origin, a failed
  classification): the safe direction;
- the agent called `notify_user` (tmux MCP) or
  `~/.config/tmux/scripts/agent-notify-user.sh "<reason>"` during the turn:
  a normal `done`, with the reason as the sidebar detail;
- the turn failed (`StopFailure`, red);
- it asks for permission or a question mid-turn: that is `needs-input` as
  always, only Mack can answer.

**Options** (window scope, on the agent's window):

| Option | Writer | Value |
|---|---|---|
| `@agent_inbound` | tmux-mcp, at delivery, before the Enter | `<epoch> <sha1> <from> <for>` entries joined by `\|`, newest last, ≤ 8 |
| `@agent_awaiting` | tmux-mcp, on a *sender* whose turn is Mack's | `<pane>=<epoch>` entries, 2 h |
| `@agent_for_user` | `notify_user` / `agent-notify-user.sh` | `<epoch> <reason>` (one line, no `\|` `#`, ≤ 200 chars) |
| `@agent_turn_origin` | indicator, UserPromptSubmit | `<user\|agent> <turn_id> <from\|->` |
| `@agent_turn_result` | indicator, Stop / StopFailure; the watcher's Codex limit | `<turn_id> loud`, `<turn_id> quiet <restored_state>`, `<turn_id> paused`, or `<turn_id> limited <resets_at>` (§7) |
| `@agent_paused` | agent-pause.py (docs/agent-pause.md); a rate-limit mark (§7) | `<epoch>`: turn ends write `paused` (see "Paused" below) |
| `@agent_pause_voided` | agent-pause.py `void` | `<epoch>`: the flag above is an orphan (its saved set was voided); Mack's own prompt unsets both (see "Paused" below) |
| `@agent_limit`, `@agent_limit_lifted` | a rate-limit mark (§7); agent-pause.py's limit-tick (lifted) | `"<resets_at> <type> <since>"`; `<epoch>` |
| `@agent_prior_state`, `_since`, `_detail_kind`, `_detail` | indicator, at an agent turn's start | the attention state to restore |
| `@agent_inbound_seen` | indicator, mid-turn | verified mid-turn messages, inbound's format, ≤ 8 |
| `@agent_quiet` | a quiet restore (indicator or watcher), consumed by the watcher | `<from\|->`: the next event-log line is the reply; also dropped by the next prompt and by a loud Stop |
| `@agent_bg_owner` | a Stop held `running` for background work | `user` (a loud turn) or `agent` (a quiet one), sticky toward `user`; unset by a Stop that is not held and by the watcher's release when the work drains |

**`agent-notify-user.sh` finds the agent's window, not its shell's.** Native
Bash is deny-listed here; agents run commands through the pty MCP server,
whose shells live in the hidden `agents` session, so `$TMUX_PANE` is usually
the pty's pane. The CLI takes `$TMUX_PANE`'s window only if it has
`@agent_state`; else the pty window's `@pty_claude_pid` (the pty server's tag
for the agent that owns it) → that pid's tty → the pane on it; else the
first ancestor of the CLI whose tty is an agent window's pane (native Bash, a
Codex tool shell; a Codex thread id resolves through `codex-terminal-owner`
first). No agent window found: exit 1, "Mack was NOT notified", nothing set.

**The event log names a quiet restore as what it was.** A restore would
otherwise log as `running → done` with the restored (earlier) detail: a
fresh-looking finish. So every quiet restore sets `@agent_quiet <from>` in
its own command, and the watcher's next read logs that transition with
detail_kind `quiet` and detail `↩ replied to @<from>` (an idle restore
included; a `running` line with the mark is a new turn, logged as that), then
unsets the mark. The window's own detail options keep the restored detail.
agent-ui parses any detail_kind; its sidebar layout does not draw the event
log at all today, and `agent-ui dump` prints a log line as `time glyph title
state`, so a quiet line reads like any other line for that state there until
agent-ui learns the kind (`LogEntry::new` in `agent-ui/src/view.rs`, and the
dump loop in `agent-ui/src/main.rs`).

`turn_id` is Claude's `prompt_id` or Codex's `turn_id` (both are on the
UserPromptSubmit and on the Stop of the same turn), `-` when the agent sends
none (OpenCode). `<restored_state>` is the tab state the restore actually
wrote after the seen-it rules (below), so CuaNotch can tell a green Mack
already saw from one he has not; a quiet Stop held running by background
work says `running`. The prior options exist **only** while an agent-started
turn's finish is pending: they are unset on every consumption (a quiet
restore, a loud finish, a red one), on an upgrade to Mack's, on a Mack turn,
on `SessionStart`, and with the session (`clear_state`, the watcher GC, which
drop every option in the table).

**Classifying a prompt** (`running` mode). A prompt is *agent-verified* iff
an `@agent_inbound` entry no older than 180 s has the prompt's hash or its
`from` matches the prompt's `[message from @<from>]` opener. The hash is
sha1 of the whole prompt trimmed of space, tab, CR and LF at both ends,
exactly what tmux-mcp hashes; tmux's `paste-buffer` without `-r` turns LF
into CR, so a miss is retried with CR/CRLF folded to LF. A channel delivery
(a session launched with `claude-channels.sh`'s `--channels` flag gets the
message as `<channel source="inbox" …>` + content + `</channel>`; source
`inbox` or `plugin:tmux-channel:inbox`, nothing else) is judged
by its content: `CHAN_JQ`'s `unchan` unwraps it before the hash, the opener
match and the split case; any other prompt is untouched. The matched entry
is removed, and stale ones with it. `for=user` (one-hop: A, in a turn Mack
started, messaged B; B's reply to A within 2 h) counts as Mack's. Then:

- **New turn** (no origin, or the origin's turn id differs; for an agent
  without ids, whenever the window is not mid-turn): an agent message (for
  `agent`) makes the origin `agent`, saves the window's state, since and
  detail as the prior, and clears `@agent_for_user`. A window still `running`
  from a background-held Stop is not a state to restore: a prior an earlier
  agent turn saved stays (Mack may have seen it since); else, if the work out
  is Mack's (`@agent_bg_owner` `user`; for windows marked before that option,
  origin `user` with a `loud` result, any id, since a Claude split turn's loud
  Stop carries a newer id than the origin), the prior is `done` (an unseen
  green, with that turn's done detail when the window still shows it); else
  `idle`. It also
  and prints the `additionalContext` JSON telling the model that Mack won't
  be notified and how to flag him. Anything else makes it `user` and drops
  any prior.
- **ccpage pane state** (`ccpage_note`, 2026-12-09): on Mack's own prompt to
  a Claude tab whose pane has `@ccpage_session` (ccpage showed a page there),
  the hook prints one plain line of context from `ccpage status --hook`
  (`ccpage pane: open beside this tab (…)` / `hidden` / `closed`, and where
  replies belong). Never with the JSON above, never for another harness,
  stopped after 2 s, only a line starting `ccpage pane: ` is passed on
  (`tests/test_ccpage_note.py`).
- **Same turn**: a non-agent prompt upgrades an `agent` origin to `user`
  (never back). A verified message, either `for`, is appended to
  `@agent_inbound_seen` for the split case.
- **Harness wake-ups inherit.** A background task or subagent reporting back
  arrives as a `<task-notification>` (or "Another Claude session sent a
  message: <agent-message …") prompt with a new `prompt_id`, and DOES fire
  UserPromptSubmit (the event log shows `run <task-notification>` details).
  It inherits the origin of the turn whose work is out: `@agent_bg_owner`
  when a held Stop recorded it (an agent turn may have run in between, and
  Mack's own background result must still be loud), else the current origin,
  under the new id; an agent inheritance leaves the prior alone. So a quiet
  turn's background work stays quiet and Mack's stays loud. When an
  agent turn's quiet finish already consumed its prior, the wake-up saves the
  window's current state as a new one (else its quiet Stop would restore idle
  over an unseen green). It never upgrades a turn. Sender handles reach tmux
  (origin, seen list, the log mark) only as `[A-Za-z0-9_.-]`.

The hook's stdout is model context for UserPromptSubmit, so `running` mode
sends everything to `/dev/null` and writes only that JSON, to the saved
stdout. Cost per prompt: one more tmux read (`display-message`, every field
in one call) and one jq (turn id, opener, wake-up test); the hash
(`jq -j … | openssl dgst -sha1`) runs only when a fresh inbound entry exists.
Measured 2026-10-19 on a private server, 15 hooks per run, two interleaved
runs: `running` 136–146 ms before, 146–148 ms after; `done` 80–81 ms before,
92 ms after (its tmux read and jq); an agent-message `running` with the hash
~173 ms, two setup tmux calls included.

**Deciding at Stop** (`done` mode, one tmux read + one jq). The Stop's id
equal to the origin's turn id: the origin decides. An id nobody announced is
Claude's **split case** (a prompt queued while the model wrote its final
text runs as its own turn, new id, no UserPromptSubmit) or a wake-up that
skipped the hook. The transcript's `user` row with that `promptId` settles it
(last 1 MB only, grepped for the id first): Claude records `origin.kind`
(`human` for typed and queued prompts, `task-notification` for injected ones)
and `promptSource` (`typed`/`queued`/`system`). A human row is agent iff its
hash is in `@agent_inbound_seen` (whose `for` wins) or it opens with
`[message from @`; a non-human row inherits the current origin; no row is
loud. Codex never splits, so an unseen Codex id is loud.

A quiet Stop restores the prior (or, for a split turn with no prior, leaves
the window exactly as it is), writes `@agent_turn_result <id> quiet <state>`
in the same tmux command list as the state, and unsets the prior. **Seen-it
rules apply to what comes back:** a `done`/`needs-input` restored while
`viewing_now` lands as `idle`, stamped `@agent_seen_at`, as a watched Stop
would; red is never discharged by being watched. A quiet Stop held `running`
by background work keeps the prior for whoever ends it.

**Mack looking during the turn discharges the prior.** `clear-current`
(focus) turns a saved `done`/`needs-input`/`failed` into `idle` and stamps
`@agent_seen_at`; a `needs-approval` landing while viewed, and the watcher's
once-a-second seen-it check, do the same for `done`/`needs-input`. Otherwise
the quiet restore would re-tint something he already saw.

**Every writer that can end a turn respects it.** The watcher, when it is the
one ending an agent-started turn, restores the prior (one read, one write)
instead of writing `idle`/`done`: the bg-pending release (BACKGROUND TASKS
HOLD A TAB RUNNING), the stuck-`running` un-stick (Esc, a missed Stop;
Claude's session file, OpenCode's status file, a rollout), and the Codex
turn-end reconcile (`task_complete` would paint `done`). Its `prior_restore`
applies the same seen-it rules as the indicator's (one of two places, change
both), and writes nothing when the prior is gone by its own re-read (the
indicator's quiet Stop restored in between; idle over that would undo it). The Codex bridge's `interrupt` mode restores the prior too, and
OpenCode's root-idle `done` goes through the indicator's Stop path. Codex's
internal threads stay out by the existing filter, which now also drops any
event whose `cwd` is `~/.codex/memories` (codex 0.162's memory agent fires
UserPromptSubmit).

**Paused (the pause key).** agent-pause.py sets `@agent_paused <epoch>` on
each target window before its PAUSE goes out, and before a RESUME it unsets
the flag and turns `paused` back to `idle` itself (docs/agent-pause.md, "The
paused state", is the contract). While the flag is set:

- Every turn end that would write `done` or `idle`, or do a quiet restore,
  writes `paused` and `@agent_turn_result <id> paused` (CuaNotch's hook maps
  that to no notification): the Stop, whatever its origin or
  `@agent_for_user` flag; the Codex/OpenCode `interrupt`; and the watcher's
  turn ends (stuck-`running` un-stick, bg-pending release, Codex turn end).
  Paused beats the quiet finish. The PAUSE itself arrives through
  `message_agent`, often queued mid-turn, so the first Stop after the flag
  gives `paused`; a brief `paused → running → paused` is possible and fine.
- `needs-input` and `failed` are written as always.
- A Stop held by background work stays `running` (result `<id> paused`, the
  usual `@agent_bg_owner`); the watcher writes `paused` when the work drains.
- Nothing else moves a `paused` window: not focus (`clear-current`), not the
  watcher's seen-it discharge, idle seed or reconciles, flag or no flag.
  Paused is not in the Active set, so the watcher releases its slot.
- `clear_state` and the watcher GC drop `@agent_paused` with the session, and
  so does a `SessionStart` with source `clear` or `startup`: a fresh
  conversation is not the paused one, and agent-pause.py, finding that target
  gone at the resume, would never clear the flag (every later Stop would end
  `paused`). Not on `resume` (a tmux restore resumes the paused session
  itself) or `compact`. `@agent_pause_voided` goes with it everywhere
  (`ORIGIN_OPTS`, both scripts).
- **A voided pause** (`agent-pause.py void`, docs/agent-pause.md "Dismiss and
  void") leaves the flag and the `paused` state and adds
  `@agent_pause_voided`: no RESUME will ever clear that flag. Mack's own
  prompt does: the `running` write's command list unsets both, so the clean
  Stop after it ends `done` (loud), not `paused`. "Mack's own" is `p_mack`,
  the test §7's hold uses: not a verified agent message nor any prompt
  opening `[message from @h]` (an unverified one too), not TURN_JQ's `sys`
  (task-notification, subagent hand-back), not a `source` of `loop_wakeup`,
  `schedule_wakeup` or `poll_event`. Every other prompt leaves both and its
  turn ends `paused`. The unset is `if-shell -F '#{@agent_pause_voided}'`
  in the write: a press's `mark_paused` (fresh flag, mark gone) landing
  after the read keeps its flag. Without the mark nothing changes: a prompt into a
  live pause's window ends `paused` as before.
- **The flag is re-checked in the write itself.** The indicator reads it with
  the origin and the watcher at the tick's start; agent-pause.py's resume
  (flag off and `paused` → `idle`, one call) can land in between. So every
  `paused` write ends its own tmux command list with
  `if-shell -F '#{?#{@agent_paused},0,1}' 'set-option … @agent_state idle'`:
  tmux runs the list as a unit, and a flag gone by then lands on `idle`,
  what the resume would have made of it. Only a window id and fixed words
  pass through if-shell's re-parse.

Bookkeeping across a pause: `@agent_quiet` is never set by a paused end (no
"↩ replied" line for a pause). `@agent_bg_owner` follows the usual held/not
held rule. The prior an agent turn saved is **kept** through the pause: an
unseen green from before the pause comes back after the resume. The next
agent turn (the RESUME, or a ping while still paused) keeps that prior
instead of saving `paused` or the resume's `idle` (`prior_save`: state
`paused`, or `idle` with a last result `<id> paused`), so the RESUME's quiet
finish restores it. A look at the paused tab (`clear-current`, or the
watcher's viewed check) downgrades that saved prior to idle like any other
seen prior. A turn Mack types after the resume is his: loud, prior dropped.

**Resuming Mack's own work is loud.** tmux-mcp stamps agent-pause.py's
messages `for=agent` (no sender pane), so the RESUME would start an
agent-origin turn and its finish would be quiet, even when the work it picks
up is the task Mack started and the pause interrupted. So a new turn from a
verified agent message, when the last `@agent_turn_result` ends in ` paused`
and the paused turn's origin (still in `@agent_turn_origin`) is `user`, is
recorded as `user`: loud, prior dropped, no "Mack won't be notified" context.
A pause that stopped an agent-started turn keeps that turn's quiet finish and
its prior. A ping while Mack's paused turn is still paused counts as his too
(it ends `paused` while the flag is set).
`paused` itself is never saved as a prior. Tests: `tests/test_agent_paused.py`
(hook, watcher, and the tab glyph rendered from `tmux.conf.tmpl` on a private
server).

Known limits: tmux-mcp may append an inbound entry in the milliseconds
between the hook's read and its rewrite of `@agent_inbound`; that entry is
lost and its message classifies as Mack's (loud), the safe direction. A
split-case prompt whose transcript row has scrolled past the last 1 MB reads
as loud. Typing `[message from @x]` by hand mid-turn in a split turn reads as
an agent message (the opener test the contract allows).

Tests: `tests/test_agent_origin.py` (a real private tmux server for the
indicator, the watcher's fake harness for its restores).

### 7. Rate-limited agents

A usage limit ends a Claude turn with `StopFailure` (`error` `rate_limit`),
not `Stop`. That used to land as `failed`: red, top of NEEDS YOU, red in
CuaNotch, and never resumed, although nothing broke. Since 2026-10-26 a
rate-limited agent is a **`paused` agent with a reason**, not a second state
machine: every surface already keeps `paused` out of NEEDS YOU, releases its
slot and never discharges it on focus. agent-pause.py owns the resume
(`limited.json`, `limit-add` / `limit-tick` / `limit-resume`,
docs/agent-pause.md); this page covers the tab side.

**Options** (window scope unless noted):

| Option | Value |
|---|---|
| `@agent_limit` | `"<resets_at> <type> <since>"`. `resets_at` is epoch seconds, `0` when unknown (a model limit). `type` is `five_hour`, `seven_day`, `seven_day_opus`, `seven_day_sonnet`, `overage`, `model`, `codex`, `grok`, `copilot` or `agy` (`seven_day_overage_included` and other `seven_day_*` are written `seven_day`; an unknown type is guessed, see **Weekly-only plans** below). `since` is when it was marked, the same epoch as the mark's `@agent_paused`. Its presence means rate-limited. |
| `@agent_limit_lifted` | `<epoch>`: the limit has passed but the agent waits for Mack (auto-resume off or deferred); written by limit-tick. |
| `@agent_detail_kind` `limit` + `@agent_detail` | `weekly limit · resets Tue 1:00 AM`; `session limit · resets 3:30 PM` (the same day); `Codex limit · resets Oct 31 11:10 PM` (a week or more out); `Opus weekly limit` / `Sonnet weekly limit` / `overage limit`; for a model limit, the agent's own words: `Fable limit · /model to switch` from "You've reached your Fable limit…", else the message itself (cleaned like any detail), else `usage limit`; a Grok usage limit is always `Grok limit · resets over 24h`. Times follow the ONE date rule every surface shares (agent-pause.py `fmt_local`, agent-ui `text::when`), by calendar days in local time: the same day `5:31 PM`, one to six days ahead `Tue 5:31 PM`, anything else (a week or more on, or past) `Nov 2 5:31 PM`; C-locale names. |
| `@agent_turn_result` | `<turn_id> limited <resets_at>`: the cross-surface verdict (no red flare, no notify). |
| `@agent_limit_due` (global) | the earliest moment any limited agent could resume, or unset; agent-pause.py keeps it, the watcher reads it. |
| `@agent_limit_autoresume` (global) | `on`/`off`, Mack's setting, read by agent-pause.py. |

**The mark** (indicator `failed` mode, main agent only: a payload with an
`agent_id` is a subagent's and exits as before). The payload names the error
but carries no reset, so the hook reads the transcript's last main-thread
(`isSidechain` not true) record with `isApiErrorMessage` and `error`
`rate_limit` — `tail -n 200`, `grep -F '"rate_limit"'`, one jq, never the
whole file — for `quotaLimits.resetsAt` (else
`apiErrorParams.rate_limit_info.resetsAt`), `quotaLimits.rateLimitType` and
`apiError`. `apiError` `model_requires_usage_credits`, or no `resetsAt`, is
type `model`, `resets_at` 0. Then ONE tmux command list: housekeeping unsets
first (`@agent_pending`, `@agent_held_detail`, `@agent_quiet`,
`@agent_limit_lifted`, the four `@agent_prior_*` — the turn after a limit is
Mack's, so nothing is restored — and `@agent_ask_from`/`@agent_ask_bg` when
leaving `needs-input`), `@agent_kind` with `@agent_harness` (set or unset),
then in this order:

1. `@agent_paused E`
2. `@agent_limit "R T E"`
3. `@agent_detail_kind limit`
4. `@agent_detail "<text>"`
5. `@agent_turn_result "<id> limited R"`
6. `@agent_since "E paused"`
7. `@agent_state paused` (last)

then the STATE NOTICE, then `agent-pause.py limit-add <window_id>` through
`tmux run-shell -b` (fire-and-forget: a missing or failing script costs
nothing; `AGENT_LIMIT_PAUSE_PY` overrides the path). The mark is
**idempotent**: queued task-notifications each start a turn that hits the
limit again, and each re-mark writes the same `R` and `T` with a fresh `E`
(limit-add merges and keeps its attempt count). For a Claude agent,
limit-add then answers Claude's own `/rate-limit-options` dialog, which the
limit opens over the prompt box (docs/agent-pause.md, "The limit dialog").
Every other `StopFailure` error is `failed`, exactly as before.

**Weekly-only plans** (2026-11-02). Mack's Claude plan may have no 5-hour
session window at all: codexbar-usage-status.sh then publishes usage.json
`session_limit: false` and the global `@codex_session_limit` `"0"` (`"1"`:
the active account has a session window; `""`: unknown, read as having one).
`limit_type` used to guess an unknown `rateLimitType` from the reset alone
(6 h or less: `five_hour`), so a weekly-only account near its weekly reset
read `session limit`. Now the guess is `five_hour` only when the reset is
under 5 h away (18000 s) AND `@codex_session_limit` is not `"0"`; anything
else is `seven_day`. One `show-options`, on that rare path only. A known
`rateLimitType` is taken as is.

**Grok** sends `StopFailure` `error` `rate_limit` for a usage limit (429)
AND for a capacity error (503/529), and neither carries a reset time. So
for grok the `failed` mode reads the text instead of the transcript (no
Claude transcript exists): `error_details`/`errorDetails`, the error's
`message`, and the final message (the "Turn failed: …" line; `errorDetails`
is optional), lowercased. Grok's own usage-limit words (`status 429`,
`free-usage`, `rolling 24`) decide outright; otherwise a capacity error
(`503`, `529`, `capacity`, `overload`) is the red `failed`, a bare `429`,
`usage limit` or `quota` is the limit, and text that says neither is a
failure too. A limit is the same marking list as Claude's with type `grok`,
`resets_at` 0 (the free tier resets over a rolling 24 h: never auto-resumed,
only Mack resumes it) and the detail `Grok limit · resets over 24h`, then
`limit-add`.

**Copilot and agy** (2026-11-10) have no `rate_limit` error code in their
hooks: the `failed` mode reads the failure's own text (`kind_limit`, before
the Claude/Grok branch): copilot's `errorOccurred` error (only an
unrecoverable `model_call`/`system` one reaches `failed`), agy's Stop
`ERROR` error. The words, labels and reset parsing are under "GitHub
Copilot CLI" and "Antigravity CLI" above; a limit is the same marking list
with type `copilot` / `agy`, `resets_at` from the text ("resets in ~3 hours";
agy's Go duration "Resets in 1h2m5s") or 0 when none is stated (a stated
reset under a minute is the plain red failure), the detail the label alone or
`<label> · resets <when>` (limit_text's date rule, its "usage limit" label
swapped for the CLI's), then `limit-add`. Anything else stays the red
`failed`. agent-pause.py's `cswap_blind` counts both kinds (no cswap
switch frees them); its `limit_host` (the wake check's DNS look) and
`limit_merge`'s no-account rule still name grok alone, so a copilot / agy
target carries a Claude account and is DNS-checked against Anthropic's
host. With `resets_at` 0 nothing auto-resumes them either way.

**A prompt while `@agent_limit` is set** (`running` mode):

- **Held** while `@agent_paused` is still set, `resets_at` > 0 and now is
  before it, unless Mack typed the prompt: a task-notification, a harness
  wake-up or a peer's ping writes NOTHING (the tab stays `paused`, no
  running flicker; that turn hits the limit and re-marks). Mack typed = not
  a harness wake-up (TURN_JQ's `sys`), not a verified agent message, and not
  a UserPromptSubmit whose `source` (Claude 2.1.311) is `loop_wakeup`,
  `schedule_wakeup` or `poll_event`. Not `system` as a whole: native
  auto-continuation arrives as `system`. Claude 2.1.358 sends no `source`
  (found 2026-12-26: a cron passed for Mack typing), so without one the hook
  looks for the `scheduled_task_fire` record Claude writes to the transcript
  just before (`agent-gate.sh scheduled`) and takes a match as
  `schedule_wakeup`. One look, so a typed prompt never waits; up to 3, 0.15 s
  apart, once `@agent_sched_next` is due (the epoch of the session's next
  schedule, from each Stop's `session_crons`; unset with none, once used, and by
  a new session), and up to 10 while a pause holds. The `source` is read for this hold
  only; the origin rules (§6) classify by the prompt exactly as before.
- Otherwise the turn **resumes the limited work**: `running`, with the
  ordinary `run` detail (never a stale `limit`), and **loud**: the origin is
  `user` and any prior is dropped, whoever sent it — including
  agent-pause.py's RESUME, which tmux-mcp stamps `for=agent` (the manual
  pause's "resuming Mack's own work is loud", §6) and a native
  auto-continuation. No "Mack won't be notified" context is printed.
- `@agent_paused` is unset in the same command list as the `running` write
  by every prompt that is not held: Mack's, our RESUME (limit-tick has
  usually unset it already), and a native auto-continuation that arrives
  after the reset while the flag still stands because limit-tick never ran.
  Otherwise the clean `Stop` that follows would read the flag and end the
  turn `paused` instead of loud. The one stamp kept is the pause key's own,
  set while the window was working (newer than the limit's `E`, state not
  `paused`): its PAUSE may be this very prompt. `@agent_pause_voided` goes
  with the flag whenever it does (a limit mark already drops it: the flag is
  the limit's from then on).
- `@agent_limit` is **kept** until the turn's outcome.

**Outcomes.** ANY turn outcome but a rate limit ends the limit: it unsets
`@agent_limit` and `@agent_limit_lifted` in the outcome's own command list,
and `@agent_paused` too while it is still the limit's `E`, with any
`@agent_pause_voided` (`limit_end` in the indicator, `limit_end_cmd` in the
watcher). That is a successful `Stop` (a
held wake-up whose turn got through after all, say after a cswap switch, is
then an ordinary finish, not `paused`), a non-`rate_limit` `StopFailure`
(`failed`), the codex/OpenCode `interrupt` (Esc), and every watcher turn end
(the stuck-`running` un-stick, the bg-pending release, a codex turn end, a
quiet restore, a paused end). So a peer's message after it classifies
normally again (agent, quiet, with its context). A pause-key stamp stands.
A `Stop` whose
id is the limited turn's own (`@agent_turn_result` `<id> limited …`: codex
may run its Stop hook for the failed turn after the watcher marked it) changes
nothing. A `rate_limit` `StopFailure` re-marks. `SessionStart` `clear`/`startup`, `clear_state`
(SessionEnd) and the watcher GC drop both options wherever they drop
`@agent_paused` (`ORIGIN_OPTS`, both scripts); `resume`/`compact` keep them.
The heartbeat never re-arms from `paused`, and the watcher never moves a
`paused` window.

**Codex** has no failure hook, but it runs its `Stop` for a turn that ended on
a usage limit. So the indicator's `done` mode, for codex, first reads the
window's `@agent_rollout` tail (`codex_limit_parse`, 256 KB): when the last
`task_complete` is a `usage_limit_exceeded` for THIS turn (its `turn_id` is
the Stop's), the Stop marks the limit (the same list as Claude's, type
`codex`) instead of writing `done`, so the `limited` verdict lands with the
Stop (CuaNotch reads `@agent_turn_result` within 2 s of it). One
`show-options` plus a tail and an awk, on codex Stops only. A later Stop
carrying the limited turn's own id changes nothing. The watcher is the
backstop, for a `task_complete` written after the hook ran or a Stop that
never came: its rollout look (`codex_tail`) marks
a `task_complete` whose `error.codex_error_info` is `usage_limit_exceeded` as
`limit`. On a codex window that is `running` or `needs-input` with that event
after its stamp (`cx_after`), or `done`/`idle` with a stamp under 30 s old
and the event no more than 5 s before it (`cx_recent`: codex's own Stop hook
may have painted the failed turn `done` in the same second; a settled
`done`/`idle` window still reads no rollout), the watcher writes the same marking list
(type `codex`, the task's `turn_id`) as one guarded `cas_write`, then spawns
`agent-pause.py limit-add W`. `resets_at` comes from the message's
`try again at 6:32 PM.` (the day of the `task_complete`'s own timestamp, or
the next day once that time is past it - never "today" as of whenever the
look happens) or `try again at Oct 22nd, 2026 2:55 AM.` (local time, BSD
`date`); else from the last `token_count` carrying
`rate_limits.primary/secondary.resets_at` (the window at `used_percent` ≥
100, else the later, and only if still ahead); else 0. No hysteresis: the
rollout's verdict is final. The limit test is the SAME in `codex_tail` and
`codex_limit_parse`: `"codex_error_info":"usage_limit_exceeded"` anywhere in
the whole `task_complete` line (a 9000-character final message once pushed it
past a cut and wedged the turn at `running`); only the pieces read after it
are cut. Should a mark still find no limit, the turn ends as the plain
`complete` it also is.

**Codex failed turns** (2026-12-14). Any other `task_complete` carrying
`"error":{"message":…,"codex_error_info":…}` (seen on disk: `other`,
`model_not_found`, `cyber_policy`, `server_overloaded`; there is no separate
error event) is a FAILED turn. `codex_limit_parse` sets `CL_ERR=1` and
`CL_ETXT` (`codex_error_text`, agent-core-lib.sh: the message, the inner
`message` of a JSON-in-a-string API error, else the info with `_` as space;
charset-filtered, ≤ 80 characters). The Stop for that turn (same `turn_id`)
writes `failed`, detail kind `fail`, the text as detail, `@agent_turn_result
<id> loud failed`. The watcher's `codex_tail` marks it `error`: `running`/
`needs-input` with it after the stamp, or a fresh `done`/`idle` (`cx_recent`,
the same 30 s / 5 s window as the limit) turn `failed` the same way
(`@agent_turn_end <now> <id> failed`).

**Codex questions** (2026-12-14). `request_user_input` (a top-level function
tool in 0.171; real calls seen in rollout-2026-06-01T20-05-45-019e864b…) is
`function_call` `"name":"request_user_input"`; its answer is the
`function_call_output` with the same `call_id`. `codex_tail` reports an
unanswered one as mark `ask` (with the `question` text). On a `running`
window two ticks in a row raise `needs-input`, detail kind `ask`, the
question as detail, `@agent_ask_from main` (the agy raise, `ask_dk=ask`);
the answer (mark back to `started`) clears it to `running` after two ticks,
only while the detail kind is still `ask` and no `@agent_ask_bg` is set.
CODE MODE (0.177.4, 2026-12-14): every tool runs inside a JavaScript `exec`
cell, so a question is a `custom_tool_call` `"name":"exec"` whose input calls
`tools.<name>request_user_input (` (`tools.message_user__request_user_input({questions:
[{question: "…"}]})`; only in Plan mode). The call must be real code: the
input is read with its strings (`"…"`, `'…'`, `` `…` ``) and comments (`//`,
`/* */`) blanked first, so a mention such as `// never call
request_user_input(...)` is no ask (review 2026-12-15). Nothing else is
written while it waits. It counts as an open ask until a `retained_context`
`verified_answer`, the cell's own `custom_tool_call_output` that is not a
yield (`Script running with cell ID …` keeps it open), or a turn marker.
Another cell's output saying `Script completed` is not its answer (it was,
before 2026-12-15, and closed asks still open). The question text is the call's `question:` value. Same rule in
agent-state (`rollout_scan`). Checked against a real run (fixtures
`tests/fixtures/codex-0177/exec-ask-*.jsonl`).

**Codex: a failed turn pages once** (2026-12-14). The watcher can read the
failed `task_complete` before codex runs the Stop hook. Its turn end then
names the turn (`@agent_turn_end <now> <id> failed`, `@agent_turn_result <id>
loud`), the same as the indicator writes. The indicator's codex Stop exits
without writing when `@agent_turn_end` already says `<its turn id> failed`,
and the watcher skips a turn the Stop already recorded. Both can read "not
recorded" at the same moment, so the failure is also CLAIMED (review
2026-12-15): compare-and-set on `@agent_fail_turn` (`@agent_fail_by` `w` or
`i<pid>`). The watcher's failed writes run in its `cas_write` only while
`@agent_fail_turn` is not the turn and set it in the same if-shell
(`fail_claim`); the indicator claims in one if-shell before its write and
exits if another writer holds it. tmux runs one command at a time, so
exactly one writes `failed` and pages.

**Codex: background work holds the tab** (2026-12-14). A codex turn can end
with a background terminal still running (`exec_command` that outlived its
yield: the TUI's "1 background terminal running") or a spawned subagent
still working. `codex_bg_scan` (agent-core-lib.sh, one tail + awk over the
last 256 KB) counts both from the rollout:
- terminals (`CB_TERM`): a `world_state` `command_sessions` entry with
  `"status":"Running"`, until an `item_completed` `CommandExecution` with the
  same `process_id` (written the moment it exits) or a `world_state` that
  says otherwise. A full `world_state` restates the set.
- subagents (`CB_KIDS`): `item_completed` `SubAgentActivity` `kind:"started"`
  until the same `agent_thread_id` with another kind (`completed`;
  `interacted` changes nothing).
- a later `session_meta` (a resume) clears both.
The codex Stop holds the tab `running` with `@agent_bg_owner` when either
count is not zero (the Claude bg_pending path). Each tick the watcher asks
the same function (`codex_bg_cached`: rescans only when the rollout moved,
at most every 2 ticks), lights the gear and keeps the hold. A child also
counts as ended when its OWN rollout (`rollout-*-<thread>.jsonl` under
`$CODEX_HOME/sessions`) shows its last turn closed (`codex_kid_done`):
codex does not always write the parent's closing `SubAgentActivity`
(rollout-2026-08-19T17-54-53-01a01c05…). With children out the scan is
repeated every `CB_RECHECK` ticks (15; `AGENT_TAB_CODEX_BG_RECHECK`) even
when the parent's rollout is still. No hold outlives
`AGENT_TAB_CODEX_BG_HOLD_MAX` s (3600, as AGY_HOLD_MAX), counted from the
held Stop's `@agent_turn_end` epoch. Codex starts no
wake-up turn when the work ends, so when both counts reach zero the watcher
finishes a user-owned hold as `done` (the KIDS release, `kids_finish`). An
agent-owned hold releases to idle as Claude's does. Real fixtures:
`bg-terminal-*.jsonl`, `subagent-*.jsonl`.

During a LIVE turn (no held Stop) a codex subagent lights the gear too, as a
Claude's does, and holds nothing (`codex_turn_kids`, one scan per
`CB_RECHECK` ticks, since a live rollout never stops moving). A background
terminal alone does not, as a Claude's background shell does not mid-turn.

**Codex: subagents on the parent's tab** (2026-12-14). A codex subagent is
its own thread (`threads.thread_source = subagent`, `thread_spawn_edges`
child → parent), and its hooks carry its own thread id, which no terminal
is bound to. Its approval prompt shows in the main TUI and waits on Mack,
so the indicator routes it: a `needs-approval` from an unbound thread whose
parent is bound raises the PARENT's tab `needs-input` with `@agent_ask_from
<child thread id>` (`CX_SUB`). It also drops a marker in
`$TMPDIR/agent-tab-cxsub.$UID/`. Only that child's next tool call (a
marked child's heartbeat) or its end (`subagent-stop`) re-arms `running`.
Other subagent events are inert as before: their Stop, their prompts, other
children's tool calls. They never set `@agent_rollout` or the title. The
child's work keeps the parent's gear through `CB_KIDS` above. The parent's
turn ending while the child's prompt waits does not end the gate: the
indicator's Stop holds it (sd_hold), and the watcher's codex needs-input
reconcile skips its turn-end finish while `@agent_ask_from` is a child that
`codex_bg_scan` still counts as live (`kidgate_live`, list-panes now carries
`@agent_ask_from`). A child that ended or crashed, its rollout closed, frees
it; an Esc (`turn_aborted`) still ends it. A crashed child leaves its marker
behind: it only routes that thread's later calls, which are inert unless the
tab is in that child's own gate, and the next one removes it.

**Codex: a Stop the inbox continues** (2026-12-15). When a peer's message
is waiting at a turn's end, `codex-inbox` answers the Stop with decision
`block` and the turn goes on; it marks this with
`<root>/<thread>/.continuing` (root `$CODEX_INBOX_DIR`, else
`${XDG_STATE_HOME:-~/.local/state}/tmux-mcp/codex-inbox`; stale after 10
minutes). The indicator's codex Stop (`cx_inbox_cont`): a fresh marker
touched since the hook began means blocked, so it writes nothing (no `done`,
no page). codex-inbox runs in another hooks.json group, possibly in
parallel, so its answer may not be on disk yet: while a message waits for it
(`*.msg`, or one being claimed) or an older fresh marker exists, the Stop is
undecided, writes nothing, and a detached job re-checks every 0.2 s for up
to 3 s, then runs the same Stop again (`AGENT_TAB_CX_INBOX_DONE`) unless the
inbox blocked it. The watcher and agent-state agree as they do for any
blocked Stop: no `task_complete` is written, so the rollout's turn stays
open (`cx_cont`, A1).

**Codex: /compact is not the turn going on** (2026-12-14). `/compact` runs
as a turn of its own: `task_started` with a NEW `turn_id` and no
`turn_attribution`, then `compacted`, then `task_complete`, with no prompt
hook. A /compact within 30 s of a Stop used to read as that Stop being
blocked (`cx_cont`, A1) and revived the tab. Every turn a user or an agent
starts carries `"turn_attribution":{…}` in 0.177. So `codex_tail` also
reports the last `task_started`'s `turn_id` and whether it has an
attribution. An open turn revives a `done` tab only when it is the turn
`@agent_turn_end` names, or an attributed one. When either id is unknown,
the old rule applies. agent-state does the same: `HarnessRec.turn_id` /
`turn_attributed` from `rollout_scan`, applied in record.rs's
`h_busy_fresh`. Real fixtures: `compact-*.jsonl`. `/review` (checked live
on 0.177.4, 2026-12-15) is NOT unattributed: its `task_started` carries a
`turn_attribution` (`turn_trigger` null), and the review itself runs in a
child thread (`source: {subagent: review}`). A scan of every 0.177 rollout
on this machine found no unattributed turn other than compaction (fixture
`review-parent.jsonl`).

**Codex: topic drift and jobs** (2026-12-14). Codex prompts feed
the same drift detector as Claude's (`drift_update`; `agent_titles` gives
it `threads.name` as the ai-title, and there is no custom title).
`task_seen` also reads codex's PostToolUse (tool names `Bash`, `shell`,
`exec_command`, `local_shell`, `shell_command`, `unified_exec`; key
`command` or `cmd`). The codex title follows Claude's order: the
retitle, then the spawn task, then `threads.name`, then `threads.title`, then
the prompt. Before this, a codex tab kept `threads.name`, which codex writes
once, all day.
Not checked live: whether code mode's nested shell calls reach PostToolUse
with one of those tool names.

**Codex blocked Stop** (2026-12-14). A Stop another hook blocked leaves the
turn open: no `task_complete`. The heartbeat on a `done`/`idle` codex window
reads the rollout tail (`codex_stop_blocked`: the last turn marker is
`task_started`) and re-arms `running` the way Claude's `stop_blocked` does.
The watcher backstops a turn that goes on without a tool call: a fresh
`done`/`idle` (stamp ≤ 30 s, not paused) whose rollout's last turn marker is
`task_started` and whose last line is ≥ 2 s after the stamp (`cx_cont`)
goes back to `running` (not over idle + `@agent_pending`, a gate Mack
focused; after a quiet turn's Stop it saves the restored state as the
prior again, as the heartbeat's `prior_save` does). A tail with NO turn
marker at all counts as an open turn unless it holds the file's start
(`session_meta`): 624 of 856 real turns wrote more than the 64 KB tail
between task_started and task_complete. All three readers (watcher
`codex_tail`, indicator `codex_stop_blocked`, agent-state
`rollout_status`) use that rule. A failure is written once per turn: the
watcher skips a turn whose `@agent_turn_end` already says `<id> failed`.
agent-state's codex H (`codex-<pid>.json` records from
codex-session-track, the rollout's turn markers) feeds rule A1 the same
way, and agent-ui reads the same H (`records_for`). A codex record counts
only for its own server (`env.tmux_socket`), written after that server
started, and only as proof of life when its pid is alive AND started at
the record's `frontend_start`; a record that does not prove life is
"unknown", never "gone" (sleep falls back to the pane's foreground
command).

**The resume trigger** (watcher, each tick). `#{@agent_limit_due}` rides in the
tick's one `list-panes` read (a global, resolved through the window), so it
costs no fork. While it is set, the watcher spawns `agent-pause.py
limit-tick` detached, at most once per 20 s, when:

- `@agent_limit_due` ≤ now;
- `~/.claude-swap-backup/sequence.json` is newer than its mark
  (`$TMPDIR/agent-limit-seq.$UID.mark`, a builtin `-nt`; rewritten when it
  fires): cswap switched accounts, which can lift a limit early (agent-pause.py's
  "Pool-aware resume" also moves `@agent_limit_due` up to the moment another
  pooled account frees it);
- the previous tick was more than 30 s ago (the machine slept); remembered
  until it fires.

limit-tick takes its own lock and decides eligibility (grace, wake, autoresume)
itself. Overrides for tests: `AGENT_LIMIT_PAUSE_PY`, `AGENT_LIMIT_SEQ_FILE`,
`AGENT_LIMIT_WAKE_GAP`, `AGENT_LIMIT_TICK_EVERY`.

**The tab.** A `paused` OR `idle` window with `@agent_limit` shows `󱎫` in
peach `#fab387` in the glyph slot instead of the violet `⏸`, limited and
lifted alike, still, with the pause's priority (the gear still wins; stash
selection turns it crust). Idle is the engine's own paused → idle at its
RESUME when that paste is held behind a draft or never lands; the sidebar
counts `@agent_limit` + paused|idle as limited, and the tab matches. Nothing
for running, failed, done or needs-input. Body and chip stay stock. Colour and glyph are defined ONCE,
in `tmux.conf.tmpl`'s `set -g @agent_limit_fg "#fab387"` and
`set -g @agent_limit_glyph "󱎫"`, which the two `_text` formats read as
`#{@agent_limit_fg}` / `#{@agent_limit_glyph}`; CuaNotch's
`dev/check-invariants` §65 keeps its palette in step with that line.

**Shared code.** The detail formatter (`limit_text`) and the Codex rollout
reader (`codex_reset_epoch`, `codex_limit_parse`) are the LIMIT CORE in
`scripts/agent-core-lib.sh`, sourced by both scripts.

Not handled here: the `Notification` `quota_auto_resume_stale` ("treat as due
now") is not wired to this script; the watcher's wake trigger covers the
same slept-through-the-reset case.

Tests: `tests/test_agent_limit.py` (the indicator on a private tmux server;
the watcher's Codex marking, GC and trigger on the fake harness; the glyph
rendered from `tmux.conf.tmpl`).

### 8. External subagents (agent-spawn; abby-delegate since 2026-11-17)

Any live agent tab can open CHILD agent tabs of any hooked harness:
`agent-spawn` (and the tmux-mcp `spawn_subagent` tool that wraps it; abby's
`abby-delegate` is a shim over it). The child opens in the background right
after its parent in the parent's space, born an agent by one targeted tmux
call (`@agent_state idle`, `@agent_born`, `@agent_kind`, `@agent_harness`)
that also writes the raw link `@agent_parent` (the parent's window id) and
`@agent_parent_pane`, and agent-spawn's identity: `@agent_spawn_id` (the
registry id, `s-…`; its dir `~/.local/state/agent-spawn/<id>/`),
`@agent_kid_since` (the not-started clock, stamped at birth; kept until the
child starts),
`@agent_spawn_task` (one title line) and `@agent_spawn_mode` (`async` |
`sync`). Mack's direction (2026-11-23): children behave like native
subagents of the parent. They have their own hooks and `@agent_state`, but no
finish of their own, no NEEDS YOU card of their own (an ask shows on the
parent), and no pool letter.

**The contract** (agent-ui, CuaNotch, agent-spawn and tmux-mcp read it; fields
are append-only, don't rename or reformat):

- **Live parent.** A child's `@agent_parent` P is live when all of these
  hold: window P exists; P is not the child itself; P has a non-empty
  `@agent_state`; P is no space's home window (`@space_home`); and at least
  one session P is linked into has no `@space_hidden`. The CHILD must be
  visible the same way: a parked child is a plain agent and is not counted.
  A parked (hidden) parent or one in a home window is not live; its children
  are plain agents while it stays so.
- **Orphans.** A parent whose AGENT IS GONE orphans its children for good:
  at once when its window closed (it is missing from the read), and when the
  window is there with no `@agent_state` (its SessionEnd's `clear_state`,
  the watcher's GC) only once it has stayed so for `KIDS_ORPHAN_GRACE` (5 s)
  from the first reconcile that saw it. That first sighting is
  `@agent_kid_orphan_at` `"<epoch>"` on the child, unset if the parent gets a
  state back: a codex session switch (`/new`: `clear_state`, then the new
  state after the hook's own reads) keeps its children. Then the reconcile
  writes
  `@agent_kid_orphan` = the old parent's letter (`@agent_key`), else its
  window id, and in the same list unsets `@agent_parent`,
  `@agent_parent_pane`, `@agent_child` and `@agent_kid_since`. An agent
  started in that window later adopts nobody. The child keeps its
  `@agent_spawn_*` identity (`agent-spawn result` still finds it). A
  SessionEnd for `/clear` or `--resume` exits before `clear_state`, so the
  children stay linked through both.
- **Busy child.** Its turn is not over: `@agent_state` `running`,
  `needs-input` or `paused`; `idle` with `@agent_pending` (a gate Mack is
  answering); or NOT STARTED - no `@agent_state` (abby-delegate's untargeted
  birth, before SessionStart), or `idle` with no `@agent_turn_start` (a
  targeted birth, or the harness up with its first prompt not in) - either
  one for at most `KIDS_START_GRACE` (60 s) from `@agent_kid_since`. The
  reconcile stamps that epoch the first time it sees the tab not started,
  keeps it, and drops it once the tab starts or loses its mark. A child that
  never starts stops holding the parent after 60 s; the watcher holds it off
  its GC (born mark or not) for the same grace, then collects it. `failed`
  and a finished `idle`/`done` are not busy. For the HOLD only, busy splits
  into paused and not paused (`KIDS_RUN` / `KIDS_PAUSE` in the lib); the
  counts below include both, as before.
- **A child that never starts** (NOT STARTED, 2026-12-09). Its brief is its
  launch argument, so its turn 1 starts by itself once the harness is up; a
  startup dialog (trust, login, an update notice, a picker) holds it before
  any hook fires. On 2026-12-09 four Claude children sat on "Is this a
  project you trust?": `idle`, the parent's card "4 children, none busy", no
  NEEDS YOU, and their parent waiting for results. Now the watcher's tick
  (`startup_check`, builtins only) runs `agent-spawn _startup ID WIN`,
  detached, for an agent-spawn child with no `@agent_turn_start` and
  `@agent_kid_startup` not `-`, when it is either still in its birth shape
  (no state, or `idle` without `@agent_pending`) `STARTUP_FIRST` (5) s past
  `@agent_kid_since` AND counted (`@agent_child`: its parent live, it
  visible; an uncounted child's ask would be a NEEDS YOU row of its own),
  or NOT STARTED's own ask. At most every `STARTUP_EVERY` (5) s per window
  before a raise; while it asks, `STARTUP_EVERY_ASKED` (20) s, then the gap
  doubles per check up to `STARTUP_EVERY_MAX` (300 s); every 5 s once the
  asking child is no longer counted, so the ask is taken back soon. No fork
  while no child is waiting to start. `_startup` reads the
  screen (`capture-pane`): a known dialog (agent-spawn's `DIALOG_RE`) 5 s
  (`DIALOG_AFTER`) after the spawn, or any screen that is no prompt box 30 s
  (`AGENT_SPAWN_NOT_STARTED_AFTER`) after it (a blank or loading screen only
  after 60 s), is an ask: one conditional write (the tab still unstarted,
  no `@agent_pending`, counted) of `@agent_state needs-input`,
  `@agent_since`, `@agent_detail_kind startup` (agent-status reads it as a
  plain ask, kind `ask`: "needs you: question", never a permission prompt,
  so no allow/deny keys and no PERMISSION in the overview), `@agent_detail`
  "startup dialog: <its question>"
  or "not started: <first screen line>", and `@agent_kid_startup` = that
  epoch, then `kids_reconcile` and the STATE NOTICE. The usual machinery
  does the rest: the root's `@agent_kids_ask` and NEEDS YOU row (the child
  has no card of its own), the busy count (an ask is busy, so the parent
  stays held), and `agent-spawn wait`/`list`/`result` (`needs-input`, exit
  10; wait also reads the screen itself, so it never hangs on the watcher).
  Like any child's ask it wakes nobody. A prompt box counts as started-up:
  the harness's own submit, or wait's `GRACE` "not started" failure, decides
  (a box 30 s on settles the tab: `-`). It clears by itself: the child's
  first UserPromptSubmit writes `running` (the mark is never asked about
  again once `@agent_turn_start` is set); a box on screen again takes the
  ask back (`idle`, detail unset, the mark unset so the clock restarts), and
  so does the child no longer being counted (its parent parked, exited or
  gone: raised again once it is counted). Mack looking at it discharges it
  to `idle` + `@agent_pending` as any gate, and `_startup` leaves it be while
  that stamp stands; once the stamp is gone it is asked again (a new mark),
  and a box then drops the mark together with the ask's `startup` detail
  (`-` past 30 s). An adopted idle tab, a resumed one with no prompt, a later
  turn, a dead harness, and a tab whose record is gone or not on this server
  (`_startup` settles the WIN the watcher named, while it still carries the
  id) are settled `-` on the first look, an ask of ours taken back with it.
  Detach, SessionEnd and the GC unset the mark with the rest of the child
  set.
- **Grandchildren resolve to the ROOT** for `@agent_kids` / `@agent_kids_ask`
  (a loop, or a chain past 32, has no root and is counted nowhere).
- **Derived options**, written only by the reconcile. Readers trust these and
  never `@agent_parent`:
  - child: `@agent_child` = P (its IMMEDIATE parent), set only while P is
    live and the child visible;
  - root: `@agent_kids` = `"<total> <busy>"` over all its live descendants;
    unset with none;
  - root: `@agent_kids_ask` = `"<child id>\t<child state>\t<child
    @agent_detail>"` for the descendant in `needs-input` or `failed` that
    ranks first: UNSEEN before seen (seen = its `@agent_seen_at` is at or
    after the epoch of its `@agent_since`), then `failed` before
    `needs-input`, then the oldest `@agent_since`, then the lowest window id;
  - EVERY live parent, intermediates included: `@agent_kids_sub` =
    `"<total> <busy>"` over its OWN subtree (on a root it equals
    `@agent_kids`). It holds an intermediate's Stop and lights its gear;
  - ex-child: `@agent_kid_orphan` (above);
  - global: `@agent_kids_any` = `1` while any window carries an
    `@agent_parent` link, unset when none does - the guard of the
    `window-unlinked[3]` hook below.
- **Turn ends** (indicator + watcher, every agent, not only children):
  `@agent_turn_end` = `"<epoch> <turn_id|-> <verdict>"`, verdict `loud`,
  `quiet`, `paused`, `limited` or `failed`. The indicator writes it in the
  same command list as every `@agent_turn_result` (`turn_result_add`), plus
  for an interrupt (`loud`, or `quiet`/`paused` as it restored); a held
  Stop's end has state `running`, so a waiter keeps waiting. The watcher
  writes `"<epoch> - <verdict>"` with every turn end it makes (the release,
  the KIDS finish, a prior restore, paused, a codex rollout end, the codex
  limit mark) unless the window's `@agent_turn_end` is already newer than its
  `@agent_turn_start` (a held Stop recorded it, with its real turn id). It is
  the only turn-end signal `agent-spawn wait` trusts: a quiet follow-up
  restores the prior `@agent_since`, so the old since-based wait hung on it.
- **Children's results.** On an agent-spawn child (`@agent_spawn_id`):
  - every Stop (held ones too) writes the turn's final message, the payload's
    `last_assistant_message` up to 1 MiB, to `<dir>/reply.md` (mode 0600,
    tmp + mv) and sets `@agent_reply_at` = that epoch in the Stop's own list.
    Once per turn: a Stop whose turn id `@agent_turn_end` already names
    writes nothing. The dir is agent-spawn's (never created here);
    `$AGENT_SPAWN_DIR` (else `$AGENT_SPAWN_STATE`) overrides the base; agent-spawn's own `reply-<n>.md` snapshots are not written here. copilot/agy replies (read from
    their own records) keep up to 256 KiB instead of 4000 code points when
    the hook's env has `AGENT_SPAWN_ID`;
  - a turn end that leaves it not `running` and not `paused` (a done/idle
    finish, a quiet restore, a failure, an interrupt, the watcher's turn
    ends) also sets `@agent_spawn_result ready`, and for `@agent_spawn_mode
    async` runs `agent-spawn _deliver <id>` detached (the indicator through
    `tmux run-shell -b`, the watcher by a double fork), which wakes the
    parent. `reply.md` is current only when `@agent_reply_at` is at or after
    the turn's start: a turn the watcher ended without a Stop leaves the
    previous one there.
- **Per-session options.** `@agent_turn_end`, `@agent_reply_at` and
  `@agent_spawn_result` are in both `ORIGIN_OPTS` (indicator, watcher), so
  `clear_state` and the GC drop them. `@agent_kids_hold` (`1`, on a parent
  whose Stop was held for busy children) is unset by any other Stop, a
  prompt, a non-compact SessionStart, a failure, `clear_state`, every watcher
  turn end and the GC.
- **The link goes with the child's agent.** A child's SessionEnd and the
  watcher's GC unset `@agent_parent`, `@agent_parent_pane`,
  `@agent_kid_since`, `@agent_kid_orphan`, `@agent_kid_orphan_at`, `@agent_spawn_id`,
  `@agent_spawn_task` and `@agent_spawn_mode` (not `clear_state`: codex runs
  it on a session switch, a child's first hook included). Nothing else
  unsets them: closed-tabs, stash, snooze and restore open NEW windows.
- **Letters.** A child is skipped by the letter allocator (agent-ui
  `menu/letters.rs` `of_view`), like a home: `@agent_child`, or the raw
  `@agent_parent` (from birth, before the first reconcile, and while its
  parent is parked) or `@agent_spawn_id` (agent-ui's snapshot carries those
  two last, for this filter only). It is reached through its parent (the
  nested rows, the agent menu, the parent's ask). A key it still carries is
  free and is unset once another window takes it. An agent-spawn orphan keeps
  its spawn id, so it stays unlettered; an abby-era ex-child is lettered
  again.
- The parent's own `@agent_state` is never written for a child; surfacing
  an ask is the readers' job.
- **Adopted, detached and resumed children** (2026-12-07). `agent-spawn
  adopt PANE` makes an existing agent tab a child: it writes the same
  window options a spawn's birth does (`@agent_parent`,
  `@agent_parent_pane`, `@agent_spawn_id`, `@agent_spawn_task`,
  `@agent_spawn_mode async`) plus a registry record, unsets the tab's
  `@agent_key` at once (the allocator alone would leave a stale key until
  another window took the letter), moves it with `move-window -d` right
  after the parent's last child in the parent's space (a client that was
  looking at it is put back on it in the same tmux command list, so it
  follows the tab and nav.sh records no visit; no other view moves), and runs
  `kids_reconcile`. Nothing else is special: every reader above sees a
  spawned child. Two writes keep it honest: a tab adopted between turns
  gets `@agent_spawn_result read` (its old finish is not a new ✓), and one
  that never ran a turn gets `@agent_kid_since` back-dated past
  `KIDS_START_GRACE`, so it is not `starting` and does not hold the parent.
  `agent-spawn detach ID|PANE` unsets the whole child set (`@agent_parent`,
  `@agent_parent_pane`, `@agent_child`, `@agent_kid_since`,
  `@agent_kid_orphan`, `@agent_kid_orphan_at`, `@agent_spawn_id`,
  `@agent_spawn_task`, `@agent_spawn_mode`, `@agent_spawn_result`,
  `@agent_reply_at`) in one command and reconciles: the parent's counts drop
  at once, the allocator letters the tab again on its next pass, and its own
  children keep their `@agent_parent` (their window). With no spawn id the
  indicator's Stop writes no `reply.md` and runs no `_deliver`, so the old
  parent is never woken again; the record is marked detached. `agent-spawn
  spawn --resume SID` is a spawn whose launch line is `claude --resume SID`
  (no brief unless a prompt is given): the same birth.

**The reconcile** is `kids_*` in `scripts/agent-session-lib.sh`: fold rows
(`kids_row`), plan the writes (`kids_plan`), apply them (`kids_apply`, ONE
`\;`-chained tmux command list of argv, only the writes that change
something). It runs in four places:

- **The watcher, every tick.** Its one `list-panes -a` read carries the
  fields (`@space_hidden`, `@space_home`, `@agent_parent`, `@agent_child`,
  `@agent_kids`, `@agent_turn_start`, `@agent_kids_hold`, `@agent_kid_since`,
  `@agent_seen_at`, `@agent_kids_sub`, `@agent_key`, the global
  `@agent_kids_any`, `@agent_kid_orphan_at`, `@agent_spawn_id`, `@agent_spawn_mode`,
  `@agent_turn_end`, `@agent_kids_ask`), so it costs no fork unless it
  writes (~0.5 ms a tick with nobody delegating, ~1 ms with five children,
  measured 2026-11-17).
- **The indicator, on a child's state change** (`set_state` when the state
  moves, and `clear`). The kid fields ride the hook's existing
  `#{window_active_clients}` read, widened (no extra fork) to
  `@agent_parent`, `@agent_child`, `@agent_kids`, `@agent_kids_sub`,
  `@agent_spawn_id` and `@agent_spawn_mode`. The lib is sourced only for a
  window with a kid field, under bash 4. A parent's `clear` reconciles too:
  its children are orphaned at once. The heartbeat never reconciles.
- **The indicator, on a parent's Stop**, only for a window with
  `@agent_kids` or `@agent_kids_sub`: one `kids_reconcile`, so the hold is
  decided on the subtree as it is now.
- **The `window-unlinked[3]` hook** (tmux.conf.tmpl), so a window killed
  outright reconciles at once rather than a tick later. Guarded in the
  format, so it forks nothing while nobody delegates (the reconcile needs
  bash 4; an older `bash` on the server's PATH does nothing):

  ```
  set-hook -g 'window-unlinked[3]' { if -F '#{@agent_kids_any}' { run-shell -b "bash -c '[ \"\${BASH_VERSINFO[0]}\" -ge 4 ] && . \"\$HOME/.config/tmux/scripts/agent-session-lib.sh\" && kids_reconcile'" } }
  ```

**Behaviour.**

| Where | What |
|---|---|
| Parent's `Stop` (indicator, `done`) | A busy live descendant in its own subtree (from the re-read; `@agent_kids_sub`, else `@agent_kids`, if the read fails) is work still out. The Stop is held `running` through the usual branches (`@agent_bg_owner`, the ask check, a quiet turn's prior kept), stamps `@agent_kids_hold 1`, and its reply is the `done` detail. An INTERMEDIATE child is held for its grandchildren the same way. A parent that Stops right after spawning is held (not-started children are busy for the grace). |
| Watcher, a parent with busy children | `@agent_workflow` (the gear) and `bg_held` while any descendant is busy, paused ones included, so the un-stick does not idle it. A codex parent's own `task_complete` under `@agent_kids_hold` is that Stop, not the hold's end. |
| All busy children paused | Nothing is written: the held (`@agent_kids_hold`) parent stays `running` (`bg_held`), and agent-status shows it `paused` (contract §3, show rule 5, loud and quiet turns alike), `working` again once a child runs; finished (below) when none is busy. The watcher's PAUSED DRAIN, which wrote raw `paused` over it, is gone (2026-12-05); a `paused` one left (the hold set, no `@agent_paused` of its own) is put back to the held `running` once (conditional write). |
| Watcher, the last busy child is done | The un-stick (three ticks) finishes the held parent: `done`, or `idle` + `@agent_seen_at` while Mack looks or when the parent is itself a live child; unsets `@agent_bg_owner`, `@agent_kids_hold`, `@agent_pending`, `@agent_ask_bg`; keeps the held Stop's detail; records the turn end (and, on a child, ready + wake). Paused and quiet-prior turns end the usual way. Without the mark the bare idle release stands. |
| Child's finish, every path | SEEN, never an unseen green: the indicator's Stop (`@agent_child` → the `viewing_now` branch), and the watcher's codex/rollout finish, its prior restore of a `done`, and its KIDS finish. CuaNotch acks it like any seen finish. Its `needs-input` and `failed` are written as usual and surface on the root. |
| Codex child's aborted turn (watcher) | Codex fires no failure hook: a rollout `turn_aborted` after the state's stamp on a codex agent-spawn or delegated child is written `failed` (detail `fail` "turn aborted", verdict `failed`), best effort. |
| Parent's agent exits | SessionEnd (not `/clear`, `--resume`) or the GC clears its state; the reconcile (at once from the indicator's `clear`) stamps `@agent_kid_orphan_at` on its children and orphans them once the parent has stayed stateless 5 s (the watcher's ticks). A parent window that closed orphans them at once. |
| Window killed outright | `window-unlinked[3]` reconciles at once (guarded by `@agent_kids_any`); the watcher's tick otherwise. |
| Letters (agent-ui) | Children get none, from birth (raw link or spawn id); abby-era orphans do. An adopted tab's key is unset by `adopt`; a detached tab is lettered again. |
| `agent-spawn adopt` / `detach` | Adopt writes the birth's options on an existing agent tab and moves it beside the parent's children; detach unsets them all. Both reconcile at once (counts, `↳N`, chip, NEEDS YOU routing, close-family and park/snooze follow the options). |
| Tab bar (`tmux.conf.tmpl`) | A child (`@agent_child`) is NOT DRAWN: after tpm, catppuccin's built `window-status-format` is kept in `@agent_tab_default` and wrapped to render nothing for a child; its index still exists. It is drawn only while it is the current window (`window-status-current-format`, `@agent_tab_current`, is never wrapped, so a jump onto a child's ask lands on a highlighted tab) or under the stash range tint (`@stash_sel`); then it is the plain tab with a grey `↳`. The parent's tab ends with ` ↳N` (`@agent_kids_tab`): N = the total of `@agent_kids_sub`, else `@agent_kids`, and ` ↳N?` while `@agent_kids_ask` is set; the mark adds no tint and never pulses (crust ink on a tinted body, grey otherwise). A parent with `@agent_kids_ask`, its own state not `needs-*`/`failed`, still renders as the child's state (red for `failed`, else yellow). The `@catppuccin_window_*` formats keep their structure (cua-notch `check-invariants` §65). |
| NEEDS YOU / ⌥S (`agent-jump.sh list`, agent-ui `model::needs_order`) | Every live child in `needs-input`/`failed` is one row with its own id, session, index, stamp and state and the ROOT's label. |
| Restore, ⌘Z, stash, snooze | They open new windows, so a reopened child or parent comes back plain (the registry keeps the history). Parking a parent makes it not live (its children plain, not orphaned) while parked in place. |
| Pause (`agent-pause.py`) | A child is paused like any working agent; a parent held only by children is not a target, and shows `paused` while they all are (above). |

Tests: `tests/test_agent_kids.py`. The reconcile, the indicator on a parent
and on a child and the hook line run on private tmux servers; the watcher
and the needs-you list on the fake harness. The tab formats, the wrapper
and a real catppuccin render are `tests/test_agent_kids_tabs.py`.

### Stop settle: no done flash between two turns (2026-12-08)

Mack: "when an agent has a sub-agent that finishes, it pastes some text into
my chat and then ends generation for a very brief moment. It shows as NEEDS
YOU / done in the sidebar before going back to still working". Two causes,
both a Stop that says "finished" for an agent that is not:

- **A queued wake.** A subagent's hand-back or `<task-notification>` (or a
  peer's message, or a prompt Mack queued) waits in Claude's queue when the
  turn ends; Claude starts the next turn from it 0.01-2 s later. But
  agent-bg-pending (and the lib's `notified_ids`) count a queued
  notification as delivered, so the Stop wrote `done` and the tab was
  NEEDS YOU until the next UserPromptSubmit (~0.3 s, or never when that
  prompt's hook already ran as Mack queued it). The Stop now reads the
  transcript's queue (`queue_waiting`: an enqueue from the last
  `QUEUE_FRESH` = 45 s that no dequeue, remove, user record or
  `queued_command` attachment consumed) and writes `@agent_turn_next
  "<TE epoch> <turn id>"` beside `@agent_turn_end` (`turn_result_add`;
  every other turn end clears it). agent-state keeps that turn open for
  `STOP_SETTLE` = 5 s after TE (record.rs): by then the next turn's
  UserPromptSubmit or Claude's own busy (A1's 3 s rule) carries it.
- **A held Stop before the gear.** A Stop that held `running` for
  background work (`@agent_bg_owner`) closed the turn, but the watcher asks
  agent-bg-pending for the gear only on a later tick, once Claude reads
  idle; between the two the verdicts read done. agent-state now counts such
  a Stop as own work out for `STOP_SETTLE` s, until the gear lands.

Cost: a wrong marker (7% of queued Stops over 7 days: an old enqueue nothing
consumed) or work that drained within 5 s delays that finish by at most 5 s.
A Stop with nothing queued and nothing held is finished at once, as before.
Tests: `agent-state/tests/rules.rs` `pipeline_stop_settle_no_false_done`,
`tests/test_stop_settle.py`.

### The settle verdict: `@agent_settle` (2026-12-09)

Every agent ends a finished piece of work with one bold line
(`~/.claude/CLAUDE.md`, "Say when you're safe to settle"): **SAFE TO
SETTLE**, **SAFE TO SETTLE, RECOMMEND PARK** or **SAFE TO SETTLE, RECOMMEND
SNOOZE UNTIL \<date\>**. The Stop publishes what that line said, so the
sidebar's inbox shelf (agent-ui `layout/shelf.rs`, SETTLE) can list it with
no parsing of its own:

- **`@agent_settle`** = `settle` | `park` | `snooze <epoch>`. Written by the
  `done` arm's `settle_publish`, in the Stop's own command list, on every
  Stop (held, quiet, paused or loud alike): the payload's
  `last_assistant_message` read by `snooze-recommend.py settle` (the snooze
  menu's parser, `settle_verdict`). The verdict must END the reply: its
  last non-empty line, when that is a **bold** SAFE TO SETTLE line, decides
  (`final_line`; a reason after the bold part on that line changes
  nothing); such a line mid-reply with more after it, a code block
  included, is none. (The snooze menu's `recommended` keeps its looser
  rule.) RECOMMEND SNOOZE UNTIL a date that does not read, or has passed,
  is a plain `settle`. A Stop without such a line unsets it.
- **Unset** at ANY turn start (the `running` arm, a harness wake-up's
  included: one that ends by interrupt has no Stop to say again), with the
  session (`ORIGIN_OPTS` in the indicator's `clear_state` and the watcher's
  GC), when the tab is parked, snoozed, unparked or woken (stash.sh
  `park_one`, `do_unstash_many`, `do_wake`: acted on), and always on a TAB
  CHILD (`@agent_parent`, `@agent_child` or an agent-spawn id): a child
  reports to its parent, never to Mack.
- **Expired:** agent-ui reads `snooze <epoch>` whose time has come as a
  plain settle (`Agent::settles(now)`), never "snooze till now".
- **Cost:** one python run per Stop, and only when the payload holds the
  words "safe to settle" at all (a bash glob first); nothing per sidebar
  refresh (agent-ui reads the option in its one snapshot).
- **Harnesses:** whichever Stop payload carries `last_assistant_message`:
  Claude (from 2.1.294) and abby, Codex, and Copilot / agy as their Stops
  normalize it. An older Claude without the field (the transcript-tail
  fallback of `detail_for`) and Grok / OpenCode publish nothing. Copilot /
  agy normalize only the first `REPLY_CAP` = 4000 bytes of a reply (all of
  it for an agent-spawn child), so a longer reply's closing line is cut and
  publishes nothing.
- **Display gate:** the shelf lists a tab only while agent-state's
  `safe_to_close` also holds (idle or done, nothing out), so a stale verdict
  on a tab that has work out again never shows.

Tests: `tests/test_agent_settle.py` (the hook), `tests/test_snooze_recommend.py`
`test_settle_verdict` / `test_settle_verdict_ends_the_reply` /
`test_settle_verb` (the parser), `tests/test_stash_snooze.py`
`test_park_snooze_unpark_and_wake_drop_the_settle_verdict`.

## Troubleshooting

- **How long is a tick?** `: > "$TMPDIR/agent-tab-watcher.$(id -u).trace"`
  makes the watcher append `<epoch> <tick_ms> <windows> <agents>` per tick;
  `rm` the file to stop. No restart is needed, and when the file is absent
  the cost is one builtin file test. Failed ticks write no line.

- **Tab stuck in a state, running tabs never pulse (they just look idle) / the
  workflow gear never appears** → the watcher is dead. All three symptoms have
  one cause. Check the **pidfile**, not a process count:
  `PF="${TMPDIR:-/tmp}/agent-tab-watcher.$(id -u).pid"; kill -0 "$(cat $PF)" &&
  echo "heartbeat $(( $(date +%s) - $(stat -f %m $PF) ))s old"` — under ~2 s
  means the loop is *turning*, not merely resident.
  **Do not count `pgrep -f agent-tab-watcher` and conclude there are two
  daemons.** A forked subshell inherits its parent's argv, so every command
  substitution in the loop appears as an extra match while it runs — which
  reads as a singleton failure that isn't one (caught doing exactly this on
  2026-08-20: the "second daemon" had the first as its ppid and `ps` showed it
  as a bare `(bash)`). Match count is *correlated* with daemon count, not equal
  to it. If you must look at processes, discard any whose `ps -o ppid=` is the
  watcher. Since 2026-10-07 there is also one LEGITIMATE second match:
  `blink_loop`, the pulse child, whose ppid is the watcher. Any agent hook now respawns it
  automatically (see *Liveness* above); to force it, `tmux run-shell -b "bash
  ~/.config/tmux/scripts/agent-tab-watcher.sh"` or reload with `prefix r`.
  Confirm it is driving the animation: `for i in 1 2 3 4; do tmux show -gv
  @agent_blink; sleep 0.5; done` should print alternating pairs — sampling on a
  whole-second boundary reads the same value twice and looks stuck.
- **Codex tabs only ever show idle** → hook trust not granted; run `codex`
  and approve, or check `[hooks.state]` entries in `~/.codex/config.toml`.
  (Installing the entries reserialized `hooks.json` — whitespace/`\/`
  escaping changed but existing groups kept their content and indices, so
  established trust hashes should survive; if codex unexpectedly re-prompts
  for chezmoi-guard/NotchBar, re-approving once is safe. Pre-merge backup:
  `~/.codex/hooks.json.bak-agent-tab`.)
- **Grok tab shows nothing, or reads `claude`** → check the hooks Grok
  loads: `GROK_CLAUDE_HOOKS_ENABLED=0 grok inspect` in a trusted folder should
  list the tmux-agent hooks and no `global/settings` ones. A grok started from
  a shell without that export (dot_zshenv) also runs Claude's hooks; the
  indicator ignores those (`GROK_HOOK_EVENT`), but agent-gate.sh does not.
  A grok TUI the watcher does not see (the GC clears its tab within seconds):
  `ps -ww -o comm=,args= -p <pid>` against the TUI rule in "Grok" above, and
  whether its `grok-<pid>.json` record exists.
- **No summary on a fresh Claude session** → no `ai-title` yet; the first
  prompt is used as fallback, the real title appears on later events.
- **Tabs keep the long raw title (renamer never shortens them)** → the
  condense is failing, not lagging. Check for negative rows piling up:
  `awk -F'\t' '$2==""' ~/.cache/agent-tab/titles.tsv | tail`. Then run one by
  hand — it prints copilot's own error:
  `bash ~/.config/tmux/scripts/agent-tab-indicator.sh condense @1 proj "some test title"`
  and `copilot -p hi --model "$AGENT_TAB_CONDENSE_MODEL"`. A dead pin
  self-heals onto the default model (see *Model pin* above); `rm
  $TMPDIR/agent-tab-model-unavailable.$UID` forces an immediate re-probe.
  Purge stale negatives with
  `awk -F'\t' '$2!=""' titles.tsv > t && mv t titles.tsv`.
- **Wrong/garbled tab title stuck** → a bad condense may be cached. Clear it
  with `rm ~/.cache/agent-tab/titles.tsv` (rebuilds on the next agent event);
  a single bad title backs off for 600 s on its own (`NEG_TTL`).
- **Inspect state**: `tmux list-windows -a -F '#{window_id} #{@agent_state} #{@agent_summary}'`
- All files are chezmoi-managed: edit the **source** under
  `~/.local/share/chezmoi/dot_config/tmux/…`, then `chezmoi apply`. Note the
  scripts are `executable_*.sh` and the rendering lives in `tmux.conf.tmpl`
  (a chezmoi *template*) — use `chezmoi source-path <deployed-file>` to find
  the source for any of them. (`~/.claude/settings.json` and
  `~/.codex/hooks.json` are *not* chezmoi-managed; Grok's
  `~/.grok/hooks/tmux-agent.json` is, as `dot_grok/hooks/tmux-agent.json`.)
