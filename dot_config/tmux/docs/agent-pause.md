# Pause key (`prefix P`)

Before Mack closes the laptop, `prefix P` tells every agent that is **actually
working** to drop its work now and clean up, and saves exactly which agents it told.
Pressing `prefix P` again tells **that saved set** to resume. It does not scan
again, because by then states have moved on: some paused agents went idle and
some idle agents started up. Idle agents are never messaged (Mack's
correction), so a fresh scan would resume the wrong set.

| piece | source (chezmoi) |
|---|---|
| binding | `dot_config/tmux/agent-pause.conf` (sourced from `tmux.conf.tmpl`) |
| script | `dot_config/tmux/scripts/executable_agent-pause.py` (python3, stdlib only) |
| tests | `dot_config/tmux/tests/test_agent_pause.py` |
| who is working | `dot_config/tmux/agent-state` (bin `agent-status`) |

## It asks first

`prefix P` runs `agent-pause.py key`, which opens a small box naming the
agents: **Space** goes ahead, **any other key cancels** (Mack, 2026-11-23).
Both presses ask, the pause and the resume. With nobody working and nothing
saved there is nothing to ask, so it only says so. The lock is not held while
the box is up. `toggle(expect=…)` re-checks afterwards, so a yes to "pause"
never resumes a set another client saved meanwhile (`stale` in the log; a
cancel is `cancel`). Only the box's own exit code 42 counts as a yes: a popup
that failed to open or lost its client sends nothing. The sidebar's click
(`resume`), the notch and the opt-in popup's Enter do not ask.

## Who it pauses

The script does not decide who is working. It asks agent-status
(`AGENT_STATUS_BIN`, else `~/.local/bin/agent-status`) for two verdicts:

- **`pausable`**: who gets the PAUSE. Read from `agent-status list --json` for
  the box, and again after the yes, for the box's agents and their families. A window with a dialog on screen (a permission
  prompt, a question) is never pausable, because the PAUSE would answer it.
  An ask the agent raised with `agent-needs-you` puts nothing on screen, so
  it does not block a pause, and it stays open through one: needs-you shows
  above paused.
- **`stopped_for_pause`**: whether a saved target has stopped (the popup's
  `stopped ✓`, the sidebar's stopping/safe phases). A dialog counts as
  stopped, unless a child it was to stop still works.

If agent-status is missing or fails, the press refuses (`⏸ nothing paused:
agent-status …`) and the popup shows `status unknown (agent-status failed)`
rather than a stop. Nothing falls back to reading window options. The rules
themselves (working, dialog, pausable, stopped_for_pause) are in
`agent-state/src/verdict.rs`, specified in the agent-state contract §3
(`~/.claude/projects/-Users-mackhaymond--config-tmux/pause-interrupt/audit/contract.md`).
`dry-run` prints each skipped window with agent-status's reason.

**The agent pane** in a pausable window is the one tmux-mcp recognises as an
agent: the pane named by `env.tmux_pane` in a live `<kind>-<pid>.json`
record (claude, codex, opencode, grok, copilot, agy) in
tmux-assistant-resurrect's directory, found as tmux-mcp's `readAgents` finds
it. Opencode, grok, copilot and agy records count only for the interactive
TUI, never a server or headless run (`grok -p`, `copilot -p`, `agy
--print`). A `claude-<pid>.json` written by Grok's compat hooks
(`"tool":"grok"` or a camelCase `hookEventName`) is a grok record only when
its pid is a grok process. With no record, the script falls back to a pane
whose command looks like an agent (`AGENT_CMD`; opencode, grok, copilot and
agy only in a window whose `@agent_kind` names that kind, `MARKED_KINDS`).
tmux-mcp may refuse such a delivery, and it then shows as a failure. A
pausable window with no agent pane is reported as "no agent pane" on the
key's message line and in `dry-run`. Every kind gets the same text message;
no signal is ever sent.

### External subagents

Stopping a child tab opened by `agent-spawn` is its parent's job (Mack,
2027-01-01), so the key neither lists, counts nor messages one whose parent
gets the PAUSE. agent-status decides which (`family_pause`): the parent is
`pausable` ("1 subagent to stop") and the child is `paused_by_parent`, at every
level of a family, a child that is still starting included. A parent that gets
no PAUSE (a dialog, rate-limited, asleep, gone, in another session, no pane to
message) stops nobody, so its child is then a target like any agent.

`plan_pause` reads this twice: for the confirm box, and again as the PAUSE goes
out. The second look keeps to the agents in the box and their families, so a
child whose parent got a dialog meanwhile is told itself, and nobody outside
the box is ever paused.

The press flags the children `@agent_paused` with the targets: their turns must
end `paused`, or a finish would wake the paused parent. They are saved in
`paused.json` under `kids` (with `parent` and `root`, the target at the top).
If the PAUSE misses the target, its children are unflagged again.

The parent's PAUSE ends with one command, `agent-pause.py stop-kids <its
window>`. It sends the PAUSE, urgent, to each of the parent's children still at
work, and prints who got it. A child with children of its own gets the same
instruction; one with a dialog is passed over, and what runs below it is told
directly. A child that started after the press is flagged and added to `kids`.
Once the pause is over the command sends nothing, and if the pause ends while it
sends, it sends the RESUME after it. After a void it still sends the PAUSE: the
family stays paused.

A parent that takes the PAUSE but cannot run a turn (its account's weekly
reserve is used up, the API is down) never runs the command. The banner then
stays on "pausing"; its children have to be stopped by hand.

"Safe to close" waits for the children too: a target is `stopped_for_pause`
only once none of its `kids` works (`hold_for_saved_kids`), also when it got a
dialog or hit its limit before it could stop them. A child that only waits on
Mack counts as stopped.

The RESUME goes to the children directly, uncounted, and the parent's RESUME
says so. A child it misses becomes a target of the next press, with the same
retries as any other. Only one whose tab was closed is dropped at once: that
was its parent's business.

## Messages and delivery

Delivery goes through tmux-mcp's `message_agent` tool, with `raw: true` and its
own `[pause key]` prefix. The script talks MCP Streamable HTTP to
`http://127.0.0.1:7998/mcp`, with the bearer token read from
`~/.local/state/tmux-mcp/token`. The token never goes on a command line or into
a log. Every call shares one session, deliveries run concurrently, and the
session is closed (`DELETE`) at the end.

tmux-mcp has a **draft guard**: if a target's prompt box holds a half-typed
draft or a dialog, the message is held and delivered once the box is clear. A
held message therefore counts as delivered.

**The PAUSE overrides the draft hold** (Mack, 2026-10-21: "pause should
override that hold", after one PAUSE waited 6 minutes behind a draft). It goes
out with `urgent: true` (tmux-mcp 5b96c99): a draft no longer holds it, it is
sent along with the draft behind a note telling the agent that text was an
unsent draft, not a request, and it is submitted. Nothing is lost, since the
draft stays in that agent's conversation. A dialog (a permission prompt, a
menu) still holds it, because an Enter there would answer the dialog; such a
hold shows in the toast as `WAITING on <agent> (<tmux-mcp's reason>)` and as its own row in the sidebar (8a0b766). The RESUME is not
urgent and waits for a clear box as before.

- **PAUSE**: urgent. The lid is closing now, so drop the work immediately
  rather than finishing the task or step (Mack's call). Clean up only what
  would be left broken: finish or undo the one edit in flight so no file is
  half-written, stop your own dev servers and long jobs, and stop subagents and
  workflows now. A message reaches a subagent only after its current tool call,
  so stop it outright (TaskStop) FIRST and only then kill its pty (a live
  subagent re-creates a killed shell), noting where it was for the RESUME.
  Start nothing else (no edits, tests, builds, commits or pushes), reply in
  2-3 lines with where you stopped and what's next, and stay stopped until
  RESUME.
- **RESUME**: pick up from the noted next steps, and restart anything you
  stopped if you still need it.

### "Sent" means the agent took it (2026-12-10)

**Incident, 2026-12-09 17:53.** A press logged the PAUSE to `@child-startup-dialog-agent`
(%3) as `sent … via channel (interrupted its running turn)`. The interrupt
landed (the transcript has `[Request interrupted by user]` at 17:53:23.567), but
the PAUSE text never reached the model: no `<channel>` event at all, so its two
background subagents kept running and Mack had to type `pause pause pause`. The
`c` that resumed the agent at 17:55:21 was typed at the keyboard (`promptSource:
"typed"`, `origin: human`; tmux-mcp pasted nothing into %3 that minute), not a
mangled PAUSE. Cause: that tab's channel had been deaf since 15:45. The Mac
hibernated at 1 % battery (15:39); on waking, Claude's end of the channel's
event stream timed out, its two reconnects got the MCP SDK's `409 Conflict`
(tmux-mcp still held the old stream), and Claude gave up on the stream for good
(its MCP log: `SSE GET-stream reconnection exhausted; leaving transport up`).
tmux-mcp still saw the old stream as open, so for 15 hours every message to %3
(13 progress relays, this PAUSE, the next morning's RESUME) went "via channel"
into nothing and was reported sent. The interrupt-then-notify order was not at
fault: earlier PAUSEs to the same tab went through the same path fine.

**Fix, in tmux-mcp (one place, for every message, not only the pause key's):**

- A second GET on a channel session replaces the stream tmux-mcp holds instead
  of getting a 409, since Claude reopens its stream only after losing it. A
  wake like 15:45's now reconnects on the first try.
- Every channel send waits for Claude's own record of it: the session
  transcript gains a `queue-operation` enqueue of the `<channel>` event (Claude
  writes it on receipt, busy or idle: 824 of 824 deliveries over a week, all
  within 0.66 s, p99 26 ms). Only that agent's OWN transcript counts (its
  pid's current session per Claude's `~/.claude/sessions/<pid>.json`, which
  follows `/clear`): this key sends the identical PAUSE to every working
  agent at once, so a neighbour's copy in the same project folder must never
  vouch for a deaf one. Not there within 3 s (polled every 50 ms on the
  monotonic clock, so a lid closing mid-wait does not spend it; a normal send
  costs about one poll): the connection is closed as a zombie and
  the same message is **pasted once** (with the urgent Escape already done).
  The reply's first line then carries `channel down: claude did not take the
  channel event, so it was resent by paste; …`, and the toast says
  `channel dead, resent by paste: <agent>`. A Claude that was in fact still
  listening sees its stream end, reopens it and is re-adopted, so the next
  message goes by channel again.
- A Claude with no transcript to read (no registry entry, no path on its
  record) cannot be checked: the message goes
  by channel as before and the reply says `not confirmed: …`, which this
  script counts as *unknown* (`n unconfirmed`), never plain sent.

RESUME takes the same path, so it gets the same check. It cannot become two
turns unless Claude takes the channel event more than 3 s late and the paste
too, a case not seen in a week of deliveries. A tab whose channel is dead keeps
getting pastes (`channel down`) until it is restarted; %3 needed one.

## The popup (opt-in)

**Off by default** (Mack, 2026-10-19). The status lives in the sidebar's pause
banner (see "In the sidebar") and CuaNotch's pulsing "all paused" glow, and a
press says its outcome as a toast (`notify.sh`). Turn the popup back on with
`set -g @agent_pause_popup on` in `agent-pause.conf` (`AGENT_PAUSE_POPUP`
overrides it; the tests use that). Everything below describes it when on.

A line at the bottom of the screen is too easy to miss with the lid half
shut (Mack's call at the time), so with the popup on, any press with someone
to message opens a big popup on the client that pressed the key. It is border-less, about 70% wide and 60%
tall, never smaller than 60x16 (or the whole client when that is smaller), on
a solid tint with dark text.

**It opens at once, before delivery.** Under the lock, the toggle:

1. makes the cheap plan (reads tmux and the session records);
2. writes `progress.json`, with every target's result set to `sending`;
3. launches the popup with `Popen(..., start_new_session=True)`, without
   waiting (display-popup blocks until the popup closes, and the popup must
   outlive the toggle);
4. delivers, rewriting `progress.json` as each result lands;
5. writes the final state, then releases the lock.

The popup is `agent-pause.py watch pause|resume --press <id>`. While its press
is in flight it shows rows reading `<spinner> sending…` and the line
`sending PAUSE to N agents… K of N done`. **Enter is ignored while it is
sending**, so it cannot race the delivery; the footer says so. Esc still
closes it, and then the toggle also shows the outcome as a message line once
delivery ends. Whenever the popup is not still up when delivery finishes, the
line is shown, so an Esc'd popup never hides a failed pause. When
`progress.json` says done, the popup moves to the view for the outcome:

| press | outcome | view |
|---|---|---|
| pause | reached anyone (`paused.json` written) | the live PAUSE view below |
| pause | reached nobody (no `paused.json`) | peach **NOT PAUSED**, "nothing is paused", plus the error; stays up until any key |
| resume | reached anyone | green **RESUMED** with the results; closes after 4 s |
| resume | reached nobody, or tmux-mcp down | peach **NOT RESUMED** with the message line (what is still paused, what was dropped); closes after 4 s |

A second press while delivery runs finds the lock held and shows "busy". It is
never read as a resume, because `paused.json` does not exist until the pause
has reached someone.

**The popup never spins forever.** If the slow half of a press raises (for
example, `paused.json` cannot be written), `finished()` first marks the press
done with the error and then re-raises it to the usual handler (log plus line).
The popup then shows NOT PAUSED / NOT RESUMED with that error. A pause whose
`paused.json` did get written still counts as paused. If the toggle process
dies without marking the press done, the popup notices within a second (the
press id is `<ms>-<pid>`) and shows "the pause key crashed: see …/log".

**Position: centred on the WezTerm window, not just the tmux client.** Mack's
WezTerm can hold the sidebar as a native split beside the tmux pane (the strip
in `wezterm.lua`). A tmux popup centres on the tmux client only, so it looked
off-centre, and WezTerm has no floating panes. So `popup_geometry` shifts the
popup instead:

- It runs `wezterm cli --no-auto-start list --format json` (0.5 s timeout;
  `wezterm` from PATH, else `/Applications/WezTerm.app/Contents/MacOS/wezterm`)
  and finds the pane whose `tty_name` is the client's `#{client_tty}`.
  `--no-auto-start` matters: without a GUI to find (ssh, WezTerm quit, a stale
  socket), plain `cli list` would spawn a wezterm-mux-server daemon.
- It takes the bounding box of every pane in that tab and puts the popup's
  centre at the tab's centre, as far as it can while staying inside the
  client.
- The width becomes 70% of the tab, but no wider than twice the room on the
  nearer side of that centre, and never below the usual minimum.
- `-x` is the left column. Vertical centring is `-y C`, unless panes are
  stacked vertically too; then the same maths runs, giving a numeric `-y`,
  which tmux 3.7c reads as the popup's **bottom** row (measured: `-y N` puts
  the top at `N - h`).
- If there is no wezterm, it is slow, the tty isn't found, or the data is odd,
  you get the plain centred popup. Nothing is cached.
- Each press logs its `geometry` in a `popup` log line.

- **PAUSE popup** (peach `#fab387`). A block-letter **PAUSING** banner sits
  over one live row per agent: its label, its location, and one of
  `pausing…`, `held (draft in box)`, `stopped ✓`, `failed`, `gone`,
  `not messaged (no agent pane)`, or `status unknown (agent-status failed)`.
  Once a second one `agent-status batch` asks each row's `stopped_for_pause`.
  When every row is stopped, failed, gone or not messaged, the banner flips
  to **SAFE TO CLOSE** and the tint turns green; an unknown row holds it.
  The time since the press is shown. After 3 minutes with agents still
  pausing, a line reads `still working: <names> — close anyway or wait`. This
  is the popup Mack closes the lid on, and it stays open across the sleep
  (one tick a second, never a spin). The footer reads
  `⏎ Enter  resume all now   ·   Esc  close (resume later with prefix P)`.
  - **Enter** resumes right there: the same resume code as the toggle, under
    the same lock. If the resume reached anyone, it shows the RESUMED view for
    3 s (or until any key), with `N still paused — press prefix P again to
    retry` when a retry set remains. If it reached nobody, the popup stays on
    the PAUSE view with that line, and Enter retries.
  - **Esc** closes the popup. The saved set stays, so `prefix P` resumes it
    later. A popup killed under it (SIGHUP) counts as Esc.
  - **Every other key is ignored**, so a stray press on wake cannot dismiss
    it. That includes escape sequences such as arrows and focus reports.
  - **If the saved set changes while the popup is open** (someone pressed
    `prefix P` on another client), the popup notices by comparing `paused_at`
    and `resume_attempts`.
  - **After Enter, or after such a change, the popup decides by whether that
    resume reached anyone**, never by whether `paused.json` still exists. The
    file is also removed when a resume reached nobody and dropped the last
    misses.
    - Reached someone: it shows the RESUMED view, partial result included, and
      closes itself.
    - Reached nobody, but a retry set remains: it stays paused with a note.
    - Reached nobody and nothing remains: it shows a peach (never green) **NOT
      RESUMED** view, `dropped N unreachable agents, nothing resumed`, and
      closes after 3 s or on any key.
- **RESUMED popup** (green `#a6e3a1`). This is what `prefix P` shows when it
  resumes: a **RESUMED** banner and rows reading `resumed ✓`, `working` (once
  `@agent_state` is running again), `held (draft in box)`, `sent (no reply)`,
  `gone` or `failed`, plus the retry line when some agents are still paused.
  It closes by itself after 4 s, or on any key. A resume that reached nobody
  shows the peach NOT RESUMED view instead, so nothing claims a resume that
  did not happen.

The one-line `display-message` is now only the fallback: no client name, a
popup that would not open, or a press that sent nothing ("nothing paused",
tmux-mcp down, "busy").

tmux 3.7c quirk: while a status message is showing on a client, a popup opened
on it draws almost none of its content until the message expires. So
`open_popup` first replaces any message with an empty 1 ms one. The test
`test_prefix_p_resume_popup_closes_by_itself` covers this.

Preview without sending anything: `agent-pause.py watch pause --demo` (or
`watch resume --demo`) in any terminal plays the view with fake agents.

## State

Everything lives in `~/.local/state/agent-pause/` (override:
`AGENT_PAUSE_STATE_DIR`).

| file | contents |
|---|---|
| `paused.json` | while paused: `paused_at`, `kids` (children their parents stop: the same entry plus `parent` and `root`, see "External subagents") and `targets`, one entry per agent the PAUSE reached (`pane_id`, `window_id`, `location`, `label` (= `@agent_summary`), `kind`, `session_id`, `pid`, `pane_pid`, `pane_cmd`, `why` (agent-status's), `result`, `parent` for a child, and after a resume miss `miss_count` and `first_miss_at`). Also `resume_attempts`, plus `failed` and `unidentified` (kept for the record). Written atomically. |
| `paused.last.json` | the latest resume attempt: the saved state it started from, plus `resumed_at`, `resume` (every target's result), `still_paused` (how many stayed in `paused.json`) and `resume_attempts` |
| `progress.json` | the press in flight, or the last one, for the popup: `press`, `mode`, `done`, `outcome` (`paused`/`failed`, or `resumed`/`not_resumed`/`failed`), `message`, and `targets` with `result` (`sending` until it lands). Display data: the toggle never reads it, only `stop-kids` does (whom the key tells itself). |
| `log` | one JSON line per press (mode, the message shown, every target and its result), plus a `popup` line with the geometry. Rolled to `log.1` at 1 MB. |
| `lock` | `flock`ed for the whole press |
| `view.pid` | the open PAUSE popup's pid, while it is up |
| `limited.json` | the rate-limited set (see "Rate-limited agents"): `targets`, one per limited agent window (`pane_id`, `window_id`, `session_id`, `kind`, `label`, `resets_at`, `type`, `since`, `account` (never on a grok target), `attempts`, and once they happen `lifted_at`, `resumed_at`, `last_attempt`, `last_result`; plus `location`, `pane_pid` and `pane_cmd` for `locate`; `held_at` while a held RESUME may still be queued in tmux-mcp, with `held_why`, tmux-mcp's reason; `dialog` `{at, choice, result}`, the last answer to Claude's limit dialog). Written atomically. Separate from `paused.json`: a limited agent is never in the pause key's saved set. |
| `limit.lock` | `flock`ed while `limited.json` is read, changed and written (`limit-add`, `limit-tick`, `limit-resume`, and a resume press's limit half, after it has released the pause lock). Never the same lock as the pause key's, and never held together with it. |

The tmux global option `@agents_paused` holds the number of agents still saved
while paused, and is unset once none are left.

## The paused state

`paused` is an agent state, alongside idle, running, needs-input, failed and
done. Mack's rule (2026-10-19): a paused agent is not done, it is stopped for a
while. So there is no green, no NEEDS YOU row, no notification and no notch
glow for a single agent. The one loud signal is **all paused**, shown once the
whole saved set has stopped and kept until the resume.

| piece | writer | meaning |
|---|---|---|
| `@agent_paused` (window) = `<epoch>` | agent-pause.py sets it on every target and its `kids` BEFORE the PAUSE goes out (a reply's Stop can land within seconds), then unsets it on the targets the PAUSE did not reach. It unsets it BEFORE the RESUME, and sets it back on a refused RESUME. The watcher GC and `clear_state` drop it with the session. | this agent is in the saved paused set |
| `@agent_state` = `paused` | the tab hook: wherever a turn end would write `done` or `idle`, or do a quiet restore, while `@agent_paused` is set. `needs-input` and `failed` are written as always: only Mack can answer, and a failure must show. | the agent has stopped for the pause |
| `paused` → `idle` | agent-pause.py, when it clears the flag for a resume (the RESUME's prompt then makes it `running`); back to `paused` if that RESUME is refused | |

Surfaces read these options through agent-status, which folds them into
its `show` verdict (contract §3), published as `@agent_show paused` and the
`⏸` glyph. It also shows `paused` for a flagged window whose turn has ended
as `done` or `idle`, so a tile is right before the hook writes `paused`.

- `paused` is not working and not attention. It never appears in NEEDS YOU,
  ⌥S or agent-jump, and it gets no done notification and no per-agent glow.
- The watcher's reconciles (the seen-it discharge, the stuck-`running`
  reconcile, the idle seed) leave `paused` alone.
- **Display:** `⏸` in violet `#7f6bff` on the tab, the sidebar tile, the
  agent menu, the space dashboard and CuaNotch's row. It is the same colour on
  every surface (cua-notch `dev/check-invariants` §65 enforces it), and the
  sidebar's banners use it too (a dimmer `#6c5bd9` while pausing or
  resuming). Keep it away from CuaNotch's backup-running violet: `#9d6bff`
  was 2.8° from it, so the two rings looked the same.
- agent-pause.py posts `notifyutil -p com.mackhaymond.tmux.agent-state`
  (`$AGENT_STATE_NOTICE`) after setting or clearing the flag, so agent-status
  republishes and the sidebar and CuaNotch redraw at once.
- **All paused** = `paused.json` lists targets and every one of their
  windows is `stopped_for_pause` or gone (the sidebar's safe and ready
  phases).
- **The notch, two phases** (Mack, 2026-10-19: "pulse while it's pausing and
  some strong solid glow of another color when it's done"; cua-notch
  fffa8f1). **Pausing** (a pause press in flight, or a saved target still
  working): violet `#7f6bff` pulsing hard, near-off to full every 1.7 s and
  swelling at the peak. **All paused**: a strong, steady electric cyan
  `#00d9ff` ring at that peak reach (white `#ffffff` first; Mack: "solid white
  is no good", and he picked cyan; cua-notch f01c127), held until
  `paused.json` goes away (the resume, wakes included). A resume press in
  flight shows neither. The cyan is the cue that the lid can close. The
  sidebar matches: dim violet banners while pausing or resuming, cyan for
  safe to close and ready.
- **Paused beats a quiet finish.** The PAUSE arrives through
  `message_agent`, so the tab hook may classify that turn as agent-started
  (`agent-tab-indicator.md` §6). `paused` wins over the quiet restore.

## Scheduled runs and snoozes wait

**Incident, 2026-12-26.** A pause was saved at 8:33 PM and the lid shut. In the
morning's DarkWakes a snoozed tab came back (its catch-up prompt began a turn)
and an idle agent's daily cron fired. Neither was in the paused set, so nothing
stopped them: both began a turn, hung in the DarkWake hold, and were running
when Mack opened the lid. So from the PAUSE until Mack is back (`holding` and
`paused.json` both exist), nothing starts itself:

- **Snoozes** (`snooze.sh wake-due`): the timer's tick does nothing. The alarms
  stay due, and the first tick after the hold (under a minute) takes them.
- **Scheduled prompts** (a cron, a `/loop` or ScheduleWakeup wake-up, known by
  the `scheduled_task_fire` record Claude writes to the transcript just before:
  2.1.358's hook payload carries no `source`):
  `agent-gate.sh prompt` blocks the prompt before any request is made and keeps
  it in `held/<epoch>.<pid>.held` (line 1 `<epoch> <pane>`, then the payload).
  The tab hook asks the same script (`agent-gate.sh scheduled`) and writes
  nothing for it, so the tab stays idle.

`holding` goes at the first resume that got its messages out (even one that
missed an agent and keeps it saved) or a void. Then `start_release` hands the
held runs over in a process of its own (`release-held --toast`), so no press,
popup or notch click waits on it or cuts it short: one message per agent and
prompt, however many times it fired, found by session id. Each is claimed
(`.taken`) just before it goes out, a claim a dead release left is taken up by
the next one, and a new pause stops the rest. A session with no live tab gets
90 s to come up, then loses its run; an agent that could not be reached keeps it
for the next press, or `agent-pause.py release-held`. A toast says either.

**With nobody working** the press saves no set (every reader takes an empty one
for "not paused") but holds all the same: `holding` then has the press's epoch
in it, and any text in it holds without `paused.json`. The rate-limit engine's
auto-resume waits too. No banner shows such a hold, so it ends without Mack: at
the next press with nobody working, a `resume` or a void, or by itself once he
is back. For that `snooze.sh wake-due` runs `agent-pause.py hold-tick` each
minute of it, which asks when the keyboard, mouse or trackpad was last used
(`HIDIdleTime`): since the last wake, or, if the Mac never slept, over 10 min
after the press. Not whether the lid is open or the wake a full one: plugging
in a dock wakes it fully with the lid shut. It waits for tmux and a restart's
restore. Its release goes through `tmux run-shell`: launchd kills whatever a
tick leaves behind. A press that pauses agents takes the hold over.

Not held: a Claude outside tmux, Codex.

## Dismiss and void (after the lid opens)

Mack, 2026-10-21: on opening the laptop he may not want everyone back yet, but
also doesn't want the notch shouting cyan. So the paused set now has two more
ways out besides the resume:

| action | what changes | what stays | how |
|---|---|---|---|
| **dismiss** the glow | paused.json gains `glow_dismissed_at`; the notch's ring goes dark in both phases (the violet pulse and the cyan) | the saved set, `@agent_paused`, the `paused` rows (notch menu, tabs, sidebar cards) and the sidebar's banner | `agent-pause.py dismiss [client]`; a click on the notch while it shows the violet pulse or the cyan ring |
| **void** the pause | paused.json is removed (recorded in paused.last.json as `voided_at`, `still_paused` = the windows still flagged); each target window still carrying the flag gets `@agent_pause_voided <epoch>` (not a rate-limited one: its flag is the limit's); no RESUME is sent to anyone, and the next prefix P is a fresh PAUSE | the agents stay PAUSED: `@agent_paused`, `@agent_state paused` and every paused row (tabs, sidebar cards, the notch) until Mack's own prompt into that window | `agent-pause.py void [client]`; the sidebar banner's void action (confirmed); the notch menu's "Void pause" |
| **resume** | as always | | prefix P; a click on the banner; the notch menu's "Resume" |

- The dismissal lasts until the set is resumed, voided or replaced by a new
  pause. The violet pulse can be dismissed too (Mack, 2026-11-25: "in the
  event of a failure of pause, I want to be able to make the glow stop while
  leaving current paused agents paused"; before, one agent that never stopped
  left only a void). It needs a saved set: while the press is still sending
  there is nothing to dismiss. A dismissed set stays dark even if a target
  starts working again. Both commands take the press lock and post
  `com.mackhaymond.tmux.agent-state`, so the sidebar and the notch redraw at
  once.
- **Where the actions live.** Sidebar (720b0f1): a plain click on the
  settled banner resumes; its `✕ void` chip (just `✕` at 34 columns) arms on
  the first click (red "void? click again") and voids on a second click
  0.7–3 s later; a dismissed glow shows as a dim "glow off". CuaNotch
  (cua-notch 160164e): a click on the notch while the cyan ring or the violet
  pulse is the TOP glow dismisses it (a failure, question, finished agent or
  ask on top keeps its click); the menu's "Paused (N)" row has Resume and a two-press Void
  (0.7–4 s).
- **The banner stays until resume or void.** It shows whenever paused.json
  lists targets, dismissed or not. A void removes paused.json, so the banner,
  the notch's ring and its "Paused (N)" group go; the agents' paused rows do
  not (the notch tells a void from a resume by paused.last.json's
  `voided_at`, and acknowledges no row), while nothing is sent to the agents.
- **A void forgets the resume, not the pause** (Mack, 2026-10-28: "voiding a
  pause keeps agents that were paused marked as paused, it just voids the
  desire to resume"). Before, a void cleared every flag and turned `paused`
  windows `idle`. Now the flag stays, marked an orphan by
  `@agent_pause_voided`: no saved set will ever RESUME it. What ends a voided
  agent's pause:
  - **Mack's own prompt into that window.** The tab hook's UserPromptSubmit
    unsets `@agent_paused` and `@agent_pause_voided` in the same command list
    as its `running` write, so the clean Stop that follows ends `done`
    (loud), not `paused`. "Mack's own" is the rate-limit hold's test: not a
    verified agent/peer message nor any prompt opening `[message from @h]`,
    not a harness wake-up (task-notification, subagent hand-back), not a
    `source` of `loop_wakeup` / `schedule_wakeup` / `poll_event`. The unset
    re-checks the mark in the write itself (`if-shell`), so a press's fresh
    flag landing after the hook's read stands.
  - Wake-ups, task-notifications and peer messages do **not** end it: those
    turns end `paused`, as under a live pause.
  - A fresh PAUSE or RESUME of that window (`mark_paused`, either way: the
    flag is that press's, or nobody's), a fresh session (`/clear`, startup),
    the session's end and the watcher's GC drop the mark with the flag; a
    usage limit marking the window takes the flag over and drops it too.
  - Without the mark, a live pause's flag is still the pause key's alone:
    Mack typing into a paused agent whose set is saved leaves it paused.
  - A target whose old pane now runs ANOTHER agent (locate's "another
    session" / "something else", as the resume calls it gone) is not the
    paused one: void clears that pane's flag (and a `paused` there goes
    `idle`) instead of marking it, unless that window is rate-limited.
  - A fresh PAUSE that misses a voided agent still busy with a workflow puts
    its old stamp and the mark back; neither that nor clearing a plain miss
    touches a window marked rate-limited during the delivery (tmux tests
    `@agent_limit` in the same call).

## In the sidebar

Mack closes the popup (Esc) or a tab and still wants to see where the pause
stands, so the sidebar (agent-ui) shows it too. It reads the files above and
judges each target's window with the agent-state library's
`stopped_for_pause`, run on its own snapshot. Phases, first match wins:

| phase | when | shows |
|---|---|---|
| resuming | `progress.json`: `mode` resume, `done` false | resuming N agents… |
| pausing (sending) | `progress.json`: `mode` pause, `done` false | pausing, sending to N agents (K of N done; K = targets whose `result` is no longer `sending`) |
| ready to resume | `paused.json` has targets AND the last wake (`sysctl kern.waketime`) is after `paused_at` | N agents paused, prefix P (or a click) resumes; their labels |
| pausing (stopping) | `paused.json` has targets and a target window is not yet `stopped_for_pause` | pausing, K of N stopped; who is still working, and apart from them the ones whose PAUSE tmux-mcp holds, with its reason |
| safe to close | `paused.json` has targets, all stopped, no wake since `paused_at` | paused, safe to close |
| (nothing) | no `paused.json` and no press in flight | nothing |

A target's window is its `window_id`; after a resurrect restore that may be
gone (the script itself re-finds agents by session id), and a gone window
counts as stopped. A click resumes with `agent-pause.py resume
<client_name>`, never `toggle`: `resume` does nothing when no set is saved, so
a click on a stale banner cannot start a pause. Both files are written
atomically (temp file + rename).

The sidebar's own refinements (agent-ui `src/sidebar/pause.rs`, 41d6932):

- A boot after `paused_at` (`kern.boottime`) counts as a wake, so after a
  reboot it says ready, never safe to close.
- If the tmux server started after `paused_at`, every saved `window_id`
  counts as gone (a new server reuses `@N` ids).
- A press is in flight only while `done` is false, its `<ms>-<pid>` process
  lives, it began after the last boot and less than 20 minutes ago, so a
  toggle killed mid-delivery never holds the banner.
- A pause's `unidentified` rows and a resume's `gone` rows are left out of N.
- Only safe to close and ready are clickable.

**The toggle rule:** if `paused.json` exists and lists at least one target, the
press resumes. Otherwise it pauses.

- **Pause with nothing working:** no state is written and nothing is sent. The
  line says "no agents are working — nothing paused".
- **Pause:** agents the message *reached* are saved. Reached means *sent*,
  *held*, or *unknown*. Unknown means the request went out but no usable reply
  came back (a timeout, a reset, a malformed response). tmux-mcp never aborts
  a delivery when its client disconnects, so an unknown agent was probably
  paused. Saving it costs at most one stray RESUME; not saving it would leave
  an agent paused that nobody resumes. If every delivery *failed* (refused or
  an error reply), no state is written, so the next press tries a pause again.
  The state is written from whatever results exist, even if delivery hit
  something unexpected partway.
- **Resume:** for each saved agent, the script uses its old pane if that pane
  still exists and still runs the saved session id. Otherwise it looks for the
  pane now running that session id (a tmux-resurrect restore renumbers panes).
  If neither exists, the agent is reported as *gone*. The session id comes from
  `~/.claude/sessions/<pid>.json` for claude (the convention in
  `agent-session-lib.sh`) and from the record itself for codex, opencode and
  grok (grok-session-track.sh rewrites a grok record on `/new` and
  `/resume`). A target saved with no session id keeps its old pane while
  that pane's live record names the target's own pid, with or without a
  session id by now: that record IS the agent (records count only while
  their pid lives). Otherwise `locate`'s same-pane check stands (same
  `pane_pid`, the same kind of agent command), with only a record that HAS
  a session id counting as another agent living there; a record without
  one (a Claude whose record Grok's compat hooks overwrote) identifies
  nobody else.
- **Only reached agents leave the saved set.** After a resume, agents that were
  sent, held or unknown move to `paused.last.json`. Every **miss**, whether the
  agent failed or is gone, stays in `paused.json`, with a `miss_count` and a
  `first_miss_at`. The line then says `N still paused — press prefix P again
  to retry`, `@agents_paused` holds N, and the next press resumes again rather
  than starting a fresh pause.
- **When a miss is dropped.** An agent is dropped only when it has missed **at
  least 2 times AND its first miss is at least 60 s old** (`MISS_DROP`,
  `MISS_AGE`). The line then says "dropped after N misses". The count alone
  would let two quick presses right after a resurrect restore drop an agent
  whose SessionStart hook has not rewritten its record yet. The age alone would
  drop an agent on its very first retry after a long sleep. With both rules, an
  agent that tmux-mcp always refuses, or one that is really closed, cannot hold
  the toggle in resume mode forever. `paused.json` is removed, and
  `@agents_paused` unset, only once nothing is left.

## Rate-limited agents

When a turn hits a usage limit, the agent is a **paused agent with a
reason**, not a second state machine. It keeps every paused behaviour: no
NEEDS YOU row, no notification, its slot released. What it adds is a way
back: once the limit lifts, this script sends it the limit's own resume
text. The design contract is the "Rate-limited agents" contract (v1.1); this
section covers the script's half of it, the resume engine.

**Who marks it.** The tab indicator (StopFailure `rate_limit`; for codex, the
watcher's rollout reconcile; for grok, a `rate_limit` whose text says usage
limit, 429, not capacity) writes, in one tmux list, `@agent_paused`,
`@agent_limit "<resets_at> <type> <since>"`, the detail, the turn result and
`@agent_state paused` last, then runs `agent-pause.py limit-add <window_id>`
in the background. The indicator and agent-tab-watcher.sh are owned by
@tmux-agent-sidebar, and so is the watcher's trigger for `limit-tick`: it
spawns one when `@agent_limit_due` comes, when `sequence.json` changes (a
cswap switch), or on wake, at most once per 20 s.

| option | meaning |
|---|---|
| `@agent_limit` (window) | `"<resets_at> <type> <since>"`. `resets_at` is epoch s, or 0 when unknown (a model/Fable limit, and every Grok limit: its free tier resets over a rolling 24 h). `type` is `five_hour`, `seven_day`, `seven_day_opus`, `seven_day_sonnet`, `model`, `overage`, `codex` or `grok` (an unknown Claude type is `five_hour` only when the reset is under 5 h away and the account has a session window, `@codex_session_limit` not `"0"`; see agent-tab-indicator.md §7, "Weekly-only plans"). `since` is when it was marked. Its presence means rate-limited; a Stop (success) clears it. |
| `@agent_limit_lifted` (window) | `<epoch>`: the limit has lifted but the agent waits for Mack (auto-resume off, or past the attempt cap). Set by `limit-tick`; unset when a limit RESUME gets through or a re-mark starts a new limit. |
| `@agent_limit_autoresume` (global) | `on` (agent-pause.conf's default) or `off`. Mack's setting. |
| `@agent_limit_due` (global) | the earliest epoch at which `limit-tick` could act on anyone, or unset when nothing can happen without Mack (or nothing is limited). Kept by this script, read by the watcher. |

### The commands

- **`limit-add W`** (`W` a window id, or one of its panes). Reads the
  window's `@agent_limit`, its agent pane and session id (picked as for a
  pause target), its label, and `account`, the account the limit was hit
  on (`limit_account`, as `<email>/<organizationUuid>`). Claude keeps the
  old account's cached token for ~30 s after a cswap switch, so the slot
  active now may not be it. In order:
  1. the one slot whose pooled member for the limit's window family (see
     [Pool-aware resume](#pool-aware-resume)) resets within `LIMIT_MATCH`
     (120 s) of the limit's `resets_at`;
  2. for a limit marked within `SWITCH_SETTLE` (45 s) of a switch, never the
     new active slot: usage.json's lagging root `account` if it names
     another slot, else the only other slot, else unknown (none stored, so
     until a re-mark fills it neither the pool nor the switch rule can free
     it: the clock or Mack);
  3. otherwise cswap's active slot (`sequence.json`'s
     `activeAccountNumber`), else usage.json's root `account` (which lags a
     switch).

  A grok target never gets one: no cswap switch frees it. The merge
  is idempotent, by window or session id: a re-mark (queued task
  notifications each hit the limit again) updates `resets_at`, `type`,
  `since` and `account` and keeps `attempts`. A re-mark with a new `since`
  is a new limit, so `lifted_at` and `resumed_at` go and
  `@agent_limit_lifted` is unset. A re-mark more than 15 min after our last
  RESUME is a **new episode**, not that RESUME's false lift (which re-marks
  within minutes): `attempts` starts over and `last_result` goes, so a cap
  reached hours ago cannot cap the next limit. Any other entry for the same
  window or session is pruned (its episode has ended), and an entry whose
  window now runs another session starts over as a new target. A window
  without `@agent_limit` is not added. It waits up to 180 s for `limit.lock`
  (a background job; a lost add would leave the agent unresumed). Then it
  recomputes `@agent_limit_due`, and for a Claude agent, once the lock is
  released, answers Claude's limit dialog ([The limit
  dialog](#the-limit-dialog)).
- **`limit-tick`**. One pass over `limited.json` (details below). If another
  run holds `limit.lock`, it does nothing.
- **`limit-auto on|off|toggle`**. Sets the live global
  `@agent_limit_autoresume` (agent-pause.conf holds the default). Turned on
  while lifted targets exist, it sets `@agent_limit_due` to now so the
  watcher's next tick resumes them. Says the result as a toast.
- **`limit-resume [--force] W`**. Mack's manual resume of one limited window
  (the sidebar's click on a limited card). Refused with the toast
  `rate-limited until <local time>` unless the target is eligible by any
  rule below, or lifted, or `resets_at` is 0 (only Mack can judge a model
  limit), or `--force`. A click in the 120 s just after the reset gets
  `limit just reset · auto-continue first, try after <t>`. It skips the wake
  and network graces and the saved-set deferral (Mack asked); only a pause
  press still delivering stops it. It refuses a window that is already
  running, and otherwise needs only `@agent_limit` (not `@agent_paused` or
  `paused`), so an agent left idle by a RESUME that never landed can still
  be resumed by hand. While a held RESUME may still be queued for it, it
  refuses with `a resume is already waiting behind the draft in <label>'s
  box` (`behind the dialog` when tmux-mcp's hold reason, `held_why`, names a
  dialog) unless `--force`: tmux-mcp would queue a second copy behind the
  first. It delivers the same way as the tick.

All four are hook, watcher and click paths: like the key, they never print
and always exit 0. Every outcome is in the log, and Mack's own actions
(`limit-auto`, `limit-resume`) also get a toast.

### limit-tick

For each target in `limited.json`:

1. **Drop it** if its window is gone, or no longer carries `@agent_limit`:
   a Stop after its RESUME (or after Claude's native auto-continue) cleared
   it, or Mack moved it on. A target is found the way the pause key finds a
   saved one (`locate`: by session id, so a resurrect restore is followed).
   The window's live `@agent_limit` then wins over the stored one (the same
   renewal as a re-mark), so a `limit-add` that never ran cannot leave a
   stale `since` for the cswap rule or the flag stamp. The stored `account`
   stays (it is the one the limit was hit on). A target that has none gets
   one on a renewal, judged for the live mark exactly as `limit-add` would
   (`limit_account`, so never the slot it ruled out); never a grok one.
2. **Actionable only while** the window has `@agent_state paused` AND
   `@agent_paused` AND `@agent_limit`. A running window (its RESUME's turn,
   or a prompt Mack typed) is skipped but kept: that turn's outcome decides,
   a Stop drops it, a fresh limit re-marks it.
3. **Eligible when** any of (checked in this order, `limit_eligible`'s
   answer `reset`, `pool` or `switch`):
   - **the clock:** `now >= resets_at + 120`. The 120 s grace lets Claude's
     native auto-continue (reset + 30-90 s) go first, so there is never a
     double prompt; or
   - **the pool frees it:** the account Claude uses NOW is another pooled
     account with every window the target needs free (see [Pool-aware
     resume](#pool-aware-resume)); or
   - **its own account reset early:** the account the limit was hit on is
     the one Claude uses now, and a fresh reading shows room before
     `resets_at` (`early`, see [Early reset](#early-reset)); or
   - **a cswap switch freed it**, which needs all four of:
     - `~/.claude-swap-backup/sequence.json`'s mtime is newer than the
       target's `since`;
     - `~/.cache/codexbar-tmux/usage.json`'s `updated_at` is newer than that
       mtime (the numbers are the new account's), and usage.json is not in
       the publisher's error state (`state` `error`);
     - usage.json's root `account` differs from the target's `account`;
     - the matching window is free on that account. The family is
       `five_hour` → `session`; `seven_day_opus` / `seven_day_sonnet` →
       `scoped` (or `weekly` while `scoped_used` is null); `seven_day`,
       `overage` and anything else → `weekly`. Free means `<family>_locked`
       is `false` AND either `<family>_used` is a number under its cap, or (no
       reading) usage.json's `fetched_at` is newer than the switch. The cap:
       under 100 from an old publisher (no `<family>_pace` block); from a
       pool-aware one, `used <= cap - 2` (`POOL_MIN_HEADROOM`) with the cap
       the effective one (`eff_cap`, below: a weekly reserve is not
       headroom) of cswap's active slot's member, else the member marked
       `active`, else 100. The flag
       alone proves nothing: right after a switch the publisher adopts
       cswap's reading with every `*_locked` reset to false and `fetched_at`
       left behind, so a switch to an exhausted account would pass. A
       `session`-family (`five_hour`) target also needs the `weekly` window
       free by the same test, cap and all: a free 5-hour window on an
       exhausted week is no headroom, and a weekly-only account has no
       session reading, which proves nothing.

   `resets_at` 0 is **never** eligible by itself (every Grok limit: only
   Mack resumes it). `grok` targets go by the clock only, and none of
   cswap's rules apply to `codex` (`cswap_blind`: cswap swaps Claude
   accounts); codex has its own pool and early rules (*Codex tabs* below).
   A target already lifted stays eligible until a re-mark. `dry-run` names
   the rule (`reset`, `pool`, `early`, `switch`, `lifted`).
4. **Graces.** The whole tick waits while `now - kern.waketime < 30 s` (the
   later of `kern.waketime` and `kern.boottime`, as the sidebar reads them):
   the network is still coming up. A target is skipped unless its host
   resolves (`api.anthropic.com`, `chatgpt.com` for codex, `api.x.ai` for
   grok), checked with `getaddrinfo` in a thread with a 2 s timeout.
5. **A manual pause defers everything.** While `paused.json` lists targets,
   or a pause press is still delivering (its `paused.json` is written only
   afterwards, so `progress.json` says it: mode `pause`, `done` false, its
   toggle alive, and the press younger than 10 min by its id's millisecond
   stamp, so a record left behind whose pid was reused never stalls it),
   the tick acts on nobody; the toggle's resume takes the
   lifted ones along (below). The pause lock itself is never probed: the key
   takes it non-blocking, so even a brief hold would turn Mack's press away
   as busy.
6. **Auto-resume off** (or past the attempt cap): `@agent_limit_lifted
   <epoch>` on the window, `lifted_at` in the file, and one notify.sh toast,
   `limit lifted · resume? <label>`, once per lift. No message is sent.
7. **Auto-resume on:** each eligible target, at least 5 s apart:
   1. re-checked right before its delivery: still actionable, `paused.json`
      still empty and no pause press delivering. If a manual pause began,
      the tick **stops** there and the rest wait for its resume;
   2. for a Claude agent, its limit dialog dismissed first ([The limit
      dialog](#the-limit-dialog)): a RESUME pasted at it would be held behind
      it at best. If that look cannot tell what the screen is (`unknown`),
      nothing is sent and the flag never goes off: result `dialog`, an
      attempt counted, retried after the backoff;
   3. `@agent_paused` unset (as for a pause RESUME; `@agent_limit` stays, so
      the paste makes it running and the turn's outcome decides);
   4. the message, through tmux-mcp's `message_agent`, **not urgent** (a
      half-typed draft holds it, like the pause RESUME):
      `[limit] Your usage limit has reset. Continue the task you were
      working on when the limit was reached; do not repeat work that is
      already complete.` (the native auto-continue's own words);
   5. **sent, held or no reply** counts as reached: `resumed_at`,
      `@agent_limit_lifted` cleared, the flag left off. A **held** one sits
      in tmux-mcp's per-pane queue, with no dedupe, until the box clears or
      for up to 2 h, so it is never sent again while a copy may be queued
      (`held_at`, and `held_why`, tmux-mcp's reason). `held_at` goes on any re-mark (a turn has run since, so
      the copy has landed) and after a later `sent`. If a held (or
      unanswered) RESUME has not landed 10 min on (the window neither
      running nor paused again), it is lifted for Mack, never resent, with
      one toast that says why: `limit lifted · a resume is waiting behind a
      draft in <label>'s box`; when the reason names Claude's limit dialog,
      `limit lifted · <label>'s limit dialog is open`; another dialog, `limit
      lifted · a dialog is open in <label>'s tab`; unanswered, `<label>'s
      resume got no reply: resume?`. A target lifted past the cap after a
      `dialog` result says the limit dialog one too;
   6. on a **refusal**, `@agent_paused` goes back on (and `idle` back to
      `paused`), stamped with the limit's own `since`, never now: the
      indicator clears the flag on the turn's outcome only when it equals
      that value. Retried after the backoff;
   7. `attempts` + 1, `last_attempt`, `last_result`.
8. Finally `@agent_limit_due` is recomputed.

**Attempts, backoff and the cap.** Each RESUME that goes out counts one
attempt, whatever its result. The next one waits `120 s × 2^(attempts-1)`
after the last. After 3 the target is treated as auto-resume off: lifted, one
toast, and it waits for Mack (`limit-resume`, which still counts). If
tmux-mcp cannot be reached at all, nothing went out and no attempt is
counted. A new episode (a re-mark more than 15 min after the last RESUME)
starts the count over.

**No false-lift loop.** If a RESUME's turn hits the limit again (the switch
landed on an account that is out too), the indicator re-marks it with a new
`since`. The switch that freed it last time is now older than `since`, so
only a newer switch, or the wall-clock reset, can free it again.

**`@agent_limit_due`** is the minimum, over the actionable targets, of
`max(min(resets_at + 120, the pool's moment), last_attempt + backoff)`
(the pool's moment, `pool_due`, see [Pool-aware
resume](#pool-aware-resume); without one, just the reset), or the backoff
alone for a target whose limit has already lifted (eligible now, e.g. freed
by a switch or the pool, or lifted while auto-resume is on): a refused retry
of a switch-freed agent must not wait for a reset days away. A target with a held copy possibly
queued waits until that copy would expire, and a held RESUME still not
landed counts its 10 min check. A target waiting for Mack, a `resets_at` 0
target, and one that is not actionable (running) do not count.
If that moment has already passed after a tick (something was due but could
not be acted on: offline, deferred, refused), it becomes now + 60 s, or the
end of the wake grace, so the watcher does not respawn a tick every 20 s.
Unset when nothing counts.

**A switch waits for usage.json.** The watcher runs one tick when
`sequence.json` changes, but usage.json describes the new account only after
the publisher's next status tick (every 15 s), so that tick sees `updated_at`
not newer than the switch and cannot free anyone. While a switch is newer
than an actionable target's `since` and usage.json is not newer than the
switch, that target's due is at most now + 20 s, so the watcher keeps
calling until usage.json catches up; for at most 5 min after the switch, so a
usage.json that never settles stops the polling (back to the normal due).
This holds with auto-resume off too (the tick must still see the lift to mark
it), but not for a target already waiting for Mack, a codex or grok target
or a model limit, none of which a switch frees.

**Times** read the same on every surface (toasts, refusals, the log,
status/dry-run), by calendar days in local time: today `5:31 PM`, the next six
days `Tue 5:31 PM`, anything else, a week or more on or in the past, `Nov 2
5:31 PM`. No leading zeros. (A bare weekday for a reset 6 days 20 h out read
as today.)

### Pool-aware resume

cswap pools Mack's Claude accounts, and a limit hit on account A is over for
the agent as soon as Claude runs on another account with room: it need not
wait for A's own reset, nor for a switch the tick happened to see. The
switch rule above only looks at usage.json's root (the one account it
describes, which lags a switch); the pool rule reads every member.

- **The data.** codexbar-usage-status.sh publishes, per window family
  (`weekly`, `session`, `scoped`), usage.json `<family>_pace` with
  `window_minutes` and `members` (`{slot, used, cap, resets_at, as_of}`,
  one per cswap account). `swap_state` reads cswap's own word:
  `~/.claude-swap-backup/sequence.json`'s `activeAccountNumber` (the slot
  Claude uses NOW), its `accounts` (slot → `<email>/<organizationUuid>`,
  limited.json's `account` format, and each one's `weeklyReservePct`) and
  mtime, and `autoswitch_state.json`'s `reserveOverride` `{account, until}`
  while it still holds and names the active slot (Mack chose that account
  inside its weekly reserve).
- **Effective cap** (`eff_cap`): weekly, `100 − weeklyReservePct` (from
  sequence.json, else the member's published `cap`), and 100 for the
  override slot, which cswap will not leave; 100 for the other families.
- **Judged at all** (`pool_ready`): a Claude target (not codex or grok)
  with a reset time and an `account`, a usage.json from a pool-aware
  publisher (it has `weekly_pace`) written within `USAGE_DEAD` (7 days), and
  cswap's active slot known.
- **Eligible, `pool`** (`pool_eligible`): the active slot is not the
  account the limit was hit on, the switch to it is at least `SWITCH_SETTLE`
  (45 s) old (Claude Code caches the keychain for ~30 s, so a younger switch
  has not reached it), and every window the target needs is free on that
  slot (`slot_free`, the same check `pool_due` puts any other slot
  through). Needed (`pool_families`): weekly always, a `five_hour` target
  included (a free 5-hour window on an exhausted week is no headroom);
  session only when that slot has a session member with data (`used` or
  `resets_at`); scoped for an opus/sonnet limit when it has a scoped member.
  The publisher never pools the session window (`session_pace` is null, or
  holds one slot), so a slot with no session member has no session window
  to judge: a weekly-only account is judged on its weekly member alone,
  against its reserve cap. Except right after a switch: until usage.json has
  been written since it (`updated_at` > sequence.json's mtime),
  `session_pace` still describes the old slot, so a missing session member
  on the active slot proves nothing, and a `five_hour` target is not freed
  on that slot's week alone (a weekly target is unaffected). The limited
  account's OWN reset stays the clock rule's (reset + 120 s: Claude's native
  continue goes first).
- **A member is free** (`member_free`) when:
  - its family is session and both `used` and `resets_at` are null: a
    weekly-only account, which has no session window to exhaust (usage.json
    `session_limit: false`, agent-tab-indicator.md §7 "Weekly-only plans");
  - or its window reset at least `POOL_GRACE` (90 s: cswap's 60 s tick has
    re-read it) ago and its reading is from that window (`as_of` within
    `window_minutes` before the reset): a reset is a reset, stale reading or
    not;
  - or a trusted reading taken after the limit shows room: usage.json not in
    the publisher's error state and written within `USAGE_FRESH` (1800 s),
    the member's `as_of` within 1800 s and later than the target's `since`,
    and `used <= cap − 2` (`POOL_MIN_HEADROOM`).

  A missing member is not free.
- **When to look again** (`pool_due`, folded into `@agent_limit_due`; not
  for a lifted target): the earliest member reset + `POOL_GRACE` still
  ahead (weekly members, session ones too for a `five_hour` limit, scoped
  ones for a `seven_day_opus` / `seven_day_sonnet` one), never
  the limited account's own (the clock rule has it); the end of
  `SWITCH_SETTLE` after a switch away from it; and, while another slot that
  is not active has every window the target needs free (`slot_free`), a
  poll every 20 s (`LIMIT_SWITCH_POLL`: cswap should switch to it within a
  minute, and its `sequence.json` trigger ticks too) for at most 5 min
  (`LIMIT_SWITCH_WAIT`) after a stable anchor: the latest of the target's
  `since`, the last switch (sequence.json's mtime), and that slot's weekly
  reset + 90 s once it has passed. Never the reading's `as_of`, which cswap
  moves on every re-read: a cswap that will not switch (autoswitch off, a
  reserve override) then got a tick every 20 s until the reset. Past the
  5 min the due falls back to the reset times. Not the publisher's horizons: `avail(T)` counts resets strictly before T,
  so its first horizon with headroom is the reset AFTER the one that frees
  the pool.

The pool rule runs wherever eligibility is asked: `limit-tick`,
`limit-resume`, the resume press's limit half, `@agent_limit_due` and
`dry-run`.

### Early reset

Anthropic sometimes resets a window hours before its `resets_at`
(2026-12-07: all four agents were weekly-limited on account 1, which read 0%
at 10:58 AM while `resets_at` still said 5:00 PM). Account 1 was still the
active one, so no switch happened, the pool rule skips the limited account
itself, and the clock said 5:02 PM. Nothing fired. The early rule covers it:

- **Eligible, `early`** (`early_eligible`): `pool_ready`; the active slot
  IS the account the limit was hit on, and any switch to it is at least
  `SWITCH_SETTLE` old; `now < resets_at − LIMIT_MATCH` (at the reset the
  clock rule waits its 120 s so Claude's native auto-continue goes first,
  and the publisher rolls a member to 0 at ITS reset, which may sit up to
  `LIMIT_MATCH` off the limit's); not a `seven_day_opus` /
  `seven_day_sonnet` limit (the publisher's scoped window is another
  model's, Fable, so no reading describes the window that was hit); and
  `own_slot_free`: usage.json is trusted, its root `account` IS the limited
  account, and its `endpoint_at` is after the target's `since` and within
  `USAGE_FRESH`; and every family the target needs (`pool_families` plus
  the limit's own family, so a `five_hour` limit needs a session member of
  its own and is never freed by a free week) has a member with a numeric
  `used <= cap − 2`. Not the member's `as_of`: for the active slot the
  publisher stamps it with the render time, which live merges and
  same-numbers confirmations move with no new reading, so a pre-limit 98%
  re-rendered after the limit would pass. No reset shortcut and no
  weekly-only pass: before `resets_at` only an endpoint reading can prove
  room.
- **When to look** (`pool_due`): while the limited account is the active one
  and its reset is more than `LIMIT_MATCH` ahead (not for opus/sonnet),
  every `LIMIT_EARLY_POLL` (300 s), never before a switch back to it has
  settled. One `limit-tick` every 5 min while
  a limit holds; a false lift re-marks as usual and counts toward
  `LIMIT_MAX_ATTEMPTS`.

### Codex tabs

Codex gets the same three ways out as Claude: another login, an early reset,
the clock. The pieces:

| piece | source (chezmoi) |
|---|---|
| login pool | `dot_local/bin/executable_codex-pool` (state `~/.local/state/codex-pool/`, view `~/.cache/codexbar-tmux/codex-pool.json`) |
| limit entry point, restart | `dot_local/bin/executable_codex-limit` |
| the hook-in | `agent-core-lib.sh`'s `codex_limit_hit WIN RESETS_AT TURN_ID ROLLOUT` (indicator Stop and watcher), detached |
| tests | `dot_config/tmux/tests/test_codex_pool.py` |

- **The pool** (`codex-pool list | add NAME | use NAME | next | reserve NAME
  PCT|off | remove NAME`). A saved login is a byte copy of
  `~/.codex/auth.json` (0600, the dir 0700); nothing ever prints a token
  (identities come from the id_token's claims). A swap first saves the live
  bytes into the profile of that account (rotated refresh tokens survive),
  or into a new profile named after its email when it is in none, and into
  `backups/` (last 8); then writes the new file beside the live one and
  renames it over (atomic) and reads it back. `next` picks the saved login
  with the most room, honouring a reserve like cswap's fork (`--allow-reserve`
  lifts it); with one login it says there is nothing to swap and exits 3.
- **Usage per login**, with no polling of its own: the publisher's codex block
  (`usage.json`, the endpoint through CodexBar: every 2 min while Codex is in
  use, else every 13, `@codexbar_codex_stale_after_seconds`) and every rollout `token_count`'s
  `rate_limits` (read incrementally), folded in by `codex-pool sync`, which
  the usage `--tick` spawns at most once a minute, and only when something
  changed (a Codex running, auth.json, the raw codex answer or a rollout
  newer than the last sync; builtins, no fork), else every 30 min. A
  reading belongs to the login whose same window resets at the same moment,
  else to the live one once a switch has settled (60 s); an endpoint reading
  for an email two logins share goes to the one live when it was fetched. A
  reset window counts as 0. `next` (and a limit hit, for a login with no
  reading) may fetch a saved login once through `codexbar` with a private
  `CODEX_HOME` copy, never one a running Codex is on.
- **Which login a process is on**: the pool keeps a history of live-login
  changes (its own swaps, and `codex login` by hand, dated by the file's
  mtime); a process is on the login that was live when it started, however
  many swaps came since.
- **A running Codex never sees a swap**: codex-rs caches its auth and reloads
  it only on a 401, and only for the account it started with (login/src/auth
  /manager.rs: "External modifications to stored credentials will NOT be
  observed until reload() is called explicitly"). Its token refresh reloads
  the file first and skips when the account changed ("Skipping token refresh
  because auth changed after guarded reload", in the 0.177.4 binary), so a
  tab on X does not write X over Y, except in the moment between that reload
  and its write: a file back on the login just swapped away from, within
  5 min, is put back (X's new tokens kept in its profile). So a tab moves to
  another login only by a restart: `codex-limit restart W` (SIGTERM to the
  pane's own Codex only, its pid checked on the pane's terminal and named
  codex or node; then ` clear; cd <cwd> && <resume>` typed at its shell as
  agent-refresh's `type_line` types: one guarded tmux command, `stty sane`
  first, C-c, the line once the shell reads its prompt; closed-tabs.sh's
  resume line with model and effort). A composer draft rides along, read
  byte for byte before the kill and put back into the new composer through
  agent-refresh.sh's `_codex_draft` (Ctrl+G and codex-editor, as a codex
  sleep carries one; kept in `~/.local/state/codex-pool/drafts/` and Mack
  told if it cannot go back). Refused on a draft that cannot be read whole
  (a codex not started with codex-editor), copy mode, while Mack typed in
  that pane in the last 20 s, when the live login has no room either, and
  while agent-refresh holds its lock, has the tab in its journal or the tab
  is asleep: the restart takes agent-refresh's lock for its whole length,
  so a sleep, a version refresh and a limit restart never meet in one tab
  (agent-refresh's `holder_ours` counts a codex-limit holder as live). The
  resume line is journaled before the kill: a restart cut short leaves the
  tab at its shell, and the next one types it. `--wait` returns once the
  new process is there and drew its composer (0.177 frames it in rules). There:
  registered on the session, or, with no record, running `resume <sid>` on the
  pane's terminal (the codex wrapper files the record at the launch:
  codex-terminal-ownership.md, "A resumed thread's record"). A tab with another
  thread on screen than its record's (a /new or /resume with no prompt yet, by
  Codex's log) is refused.
- **On a limit**: `codex-limit hit` records the login the tab ran on
  (`tabs[<window>].account` in codex-pool.json, from the history), marks that
  login full until the reset, and, when it is the live one, swaps to the
  saved login with the most room (logins with no reading fetched first; one
  CodexBar cannot read is tried last). Then `limit-add` and `limit-tick`.
  A hit that finds the pool busy exits 0 anyway; the next `codex-limit tick`
  adopts every codex window marked limited that no hit recorded. After a
  swap, `codex-limit sweep` restarts the idle Codex tabs still on the old
  login (Mack not typing, a draft carried along; 2 tries a tab, 1 h), rerun
  by the tick and the usage `--tick` while some are left.
- **Eligible, `pool`** (`codex_eligible`): another login is live and has at
  least 2 points of room. `limit_send` then runs `codex-limit restart
  <pane> --wait --if-stale` before the RESUME (no restart when the process
  already started after the last switch); a refused or failed restart sends
  nothing and is retried after the backoff, like a refused delivery.
- **Eligible, `early`**: the tab's own login is live, an endpoint reading
  taken after the limit (within `USAGE_FRESH`) shows room, and the reset is
  more than `LIMIT_MATCH` away. Plain RESUME, no restart.
- **When to look** (`codex_due`): while the tab's login is live, every
  `LIMIT_EARLY_POLL` for the first 30 min of the wait, then every 30 min, and
  at a saved login's reset + `POOL_GRACE`. Each `limit-tick` with a codex
  target runs `codex-limit tick` first: `sync`; a swap when a saved login has
  room again; and a fresh endpoint reading for the live login
  (`codex-pool refresh-live`) on the same back-off, doubled on battery, never
  while the publisher's own reading is younger. `limit_send` gives a restart
  600 s (one can take ~370 s when it carries a draft).
- Codex has no Remote Control bridge, so cswap-rc-revive has no Codex half:
  the restart above is the whole revival.

### The limit dialog

When a turn ends on a usage limit, Claude Code opens its own
`/rate-limit-options` dialog over the prompt box ("What do you want to
do?": `Stop and wait for limit to reset`, `Wait here, then continue
automatically at <t>`, and maybe credits or upgrade rows), unless it armed
its native auto-continue silently (a reset ≤ 24 h away). While it is up the
prompt box is gone and tmux-mcp holds every message behind it, so a RESUME
would wait there and a toast would blame "a draft".

tmux-mcp's **`answer_limit_dialog`** tool (`{pane, choice}`) recognises the
dialog strictly (the last title row within 30 rows of the bottom,
contiguous numbered rows, one of them `Stop and wait for limit to reset` or
`Stop`, nothing below but blanks, borders or the key guide) and presses ONE
key. Rows are chosen by label, since their order varies:

- `wait`: the digit of the `Wait here, then continue automatically …` row,
  which arms Claude's own wait for the reset; Escape when the dialog already
  shows `Don't continue automatically` (a wait is armed, and Escape keeps
  it) or has no Wait row;
- `dismiss`: Escape (the dialog's cancel);
- never Enter (it takes the focused row, which may be the credits one), and
  never another row's digit.

Its reply's first line is `answered: …`, `no dialog`, `unknown: …` (some
other screen: nothing pressed) or `not answered: …`. agent-pause.py
(`limit_dialog`, `DIALOG_*`) answers it for Claude agents only (codex,
OpenCode and Grok draw no such dialog here), at two moments:

- **limit-add's pass** (`limit_dialog_pass`): after limit.lock is released,
  it waits `DIALOG_DELAY` (2 s, `AGENT_PAUSE_DIALOG_DELAY`: the dialog opens
  just after the StopFailure that marked the window), answers `wait` while
  `@agent_limit_autoresume` is on and `dismiss` while it is off, and records
  `dialog` `{at, choice, result}` on the target. It never raises: a failure
  is a `limit-dialog` log line, `skipped`.
- **before every limit RESUME** (`limit_send`, from the tick, `limit-resume`
  and the press's limit half), always `dismiss`, auto-resume or not: the
  RESUME follows at once, and `wait` would arm Claude's own continue for a
  moment already past, racing the RESUME into a duplicate prompt.
  `answered` or `no dialog`: the RESUME goes
  out as usual. A refusal (`not answered`, an error reply, an older tmux-mcp
  without the tool): plain delivery as before, held behind the dialog by
  tmux-mcp's draft guard. `unknown` (or a call that timed out after
  `DIALOG_TIMEOUT`, 30 s, with no usable reply: a key may have gone in):
  nothing is sent, the flag stays on, the attempt's result is `dialog`, and
  the next try waits for the backoff (past the cap, lifted for Mack with
  `limit lifted · <label>'s limit dialog is open`).

Every answer is a `limit-dialog` log line (window, label, choice, result,
tmux-mcp's line).

### With the pause key

- **Pause** never targets a limited window between turns: agent-status
  calls it not pausable (`rate-limited`), even with background work still
  out. Only a turn running over the limit (its own RESUME's, `@agent_limit`
  kept) is pausable, and is paused like any other.
- **Resume** (prefix P, the sidebar's banner, Enter in the popup): a saved
  target whose window now carries `@agent_limit` and is **not running** (its
  PAUSE reply's turn hit the limit) gets **no** pause RESUME, which would
  spend a turn on the same error. It keeps `@agent_paused`, rewritten to the
  limit's own `since` (see the refusal step above), leaves `paused.json`, is
  merged into `limited.json`, and the toast says `<label> rate-limited until
  <t>` (the popup row: `rate-limited (left paused)`). One that is running (P
  pressed during a `[limit]` turn) is resumed like any running target: handed
  over, its Stop would clear the limit and leave it paused in neither set.
- **After the RESUMEs**, the limited agents whose limit has lifted (lifted,
  or eligible by any rule) get the `[limit]` text, never the pause
  RESUME, staggered after (auto-resume on, not past the cap, no held copy
  queued), or are marked lifted without a message (off; the resume's toast
  says so). No wake or DNS grace: Mack pressed the key. This resume's own
  leftover misses in `paused.json` do not stop it; a new pause does. Then
  `@agent_limit_due` is recomputed.
- **None of the limit half runs under the pause lock.** Under it, the press
  only decides what goes where and writes `paused.json` (and the flag
  stamps). The merge into `limited.json` and the `[limit]` deliveries run
  once the press has released the lock (`limit_after_press`), so a pause
  press meanwhile is never turned away as busy. They also run after the
  resume's own toast, so their staggers never hold it up: their outcome is a
  second toast, and a `limit-after-resume` log line.
- **void** and **dismiss** never touch `limited.json` or `@agent_limit`, and
  a void never marks a limited window `@agent_pause_voided`: that window's
  `@agent_paused` is the limit's, which keeps its own handling (the limit's
  hold and resume, `limit_end`). A limit marking a voided window takes its
  flag over and drops the mark; the limit-resume prompt and `limit_end`
  drop it with the flag.
- **status** and **dry-run** list the limited set: window, kind, type,
  `resets <time>` or `lifted`, attempts and label (dry-run adds which are
  eligible now and by which rule, and marks a saved target that resume
  would hand over).

Tests: the `RateLimits` class (private server, stub tmux-mcp, a fake
notify.sh) injects the clock, the last wake and DNS through
`AGENT_PAUSE_NOW`, `AGENT_PAUSE_WAKETIME` and `AGENT_PAUSE_DNS` (`ok`,
`fail`, or a comma list of hosts that resolve), and sets
`AGENT_PAUSE_LIMIT_STAGGER=0` (the harness also sets
`AGENT_PAUSE_DIALOG_DELAY=0`); its pool, dialog and grok cases run against
the stub's `answer_limit_dialog` (which can also answer "tool not found",
an older tmux-mcp). The pure rules (`Units`:
`test_pool_*`, `test_limit_account_is_the_slot_that_hit_it`,
`test_switch_rule_five_hour_needs_the_new_accounts_week`,
`test_limit_sync_fills_an_account_as_limit_add_would`,
`test_locate_by_the_same_live_pid_even_once_it_has_a_session`,
`test_dialog_reply_and_stuck_text`, `test_grok_tui_args`,
`test_grok_limits_are_nobody_elses`) need no server.

## Failure modes

| what | what you see | state |
|---|---|---|
| tmux-mcp refusing connections, before anything was sent | `… tmux-mcp unreachable (…), fix: launchctl kickstart -k gui/501/com.mackhaymond.tmux-mcp` | pause writes nothing; resume keeps `paused.json`, so the next press retries |
| tmux-mcp not answering `initialize` (nothing sent yet) | `… no reply from tmux-mcp (…)`, with **no** kickstart advice: a kickstart drops the messages tmux-mcp is holding | same as above |
| token missing or rejected | `tmux-mcp token missing …` / `rejected the token …` | same as above |
| agent-status missing or failing | `⏸ nothing paused: agent-status …` (`dry-run`: `cannot tell who is working: …`, exit 1) | nothing sent, nothing written |
| a message went out but no reply came back (timeout after 60 s, reset, malformed HTTP) | `… · n unconfirmed (no reply…)` | counted as reached and saved (see the toggle rule) |
| a Claude's channel did not take the PAUSE (a deaf channel, 2026-12-09) | `… · channel dead, resent by paste: labels` | tmux-mcp pasted it once: counted as sent |
| tmux-mcp could not check a channel delivery (no transcript on the record) | `… · n unconfirmed …` | counted as reached and saved, as above |
| some deliveries refused | `… · FAILED n: labels` | pause saves only the reached ones; resume keeps the failed ones for a retry (see "When a miss is dropped") |
| a saved agent's pane is gone | `… · gone n: labels` | kept for a retry; dropped after 2+ misses spanning 60 s |
| double press | `pause key busy` (the second press sends nothing) | untouched |
| an error before delivery | `pause key error: …` | untouched |
| an error during delivery | each agent still gets a result (unexpected errors count as *unknown*) | written from the results |
| an error after delivery (writing state) | the popup's NOT PAUSED / NOT RESUMED view with `pause key error: …`, plus the line | whatever was written before the error |
| popup closed with Esc while sending | the outcome as a message line once delivery ends | as usual |

The key path never exits non-zero and never prints, because `run-shell` would
open a view pane over the window. Every outcome is either the popup or a
`display-message` line on the client that pressed the key, plus one log line.
If the popup's view itself crashes, it shows the error and waits for a key (up
to 30 s) instead of blinking shut.

## Trying it without sending anything

```sh
~/.config/tmux/scripts/agent-pause.py dry-run   # who WOULD be paused (or resumed, and where), and why
~/.config/tmux/scripts/agent-pause.py status    # the saved set, or "not paused"
```

`agent-pause.py resume <client_name>` is the key's resume half alone (same
popup), and does nothing when nothing is saved. The sidebar's click uses it.

`dry-run` only reads (tmux, the session records, agent-status, the state
files). It takes no lock, opens no MCP connection and writes nothing.

Tests use a private tmux server under its own `TMUX_TMPDIR`, a stub MCP
server, and a private HOME and state dir, never the live server or port 7998.
The frame builder, the key handling (`on_key`, `state_gone`), the popup size
and `popup_geometry` are pure functions with unit tests. The `Popup` tests open
real popups, but only on the private server, on a client attached from a pty
the test owns. The wezterm CLI is never run from tests:
`AGENT_PAUSE_WEZTERM=off` skips it, and a file path there is read in its place
(that is how a sidebar layout is injected).

```sh
cd ~/.local/share/chezmoi/dot_config/tmux
( unset TMUX TMUX_PANE; python3 -m pytest -q tests/test_agent_pause.py )
```
