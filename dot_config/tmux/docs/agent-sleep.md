## Agent sleep

An agent tab idle for a long time keeps its agent's process in memory for
nothing. Sleep ends the **process**, not the tab: the window, its place, letter,
pin and scrollback stay; the pane shows the last screen, dimmed, as a preview
("Space Space to wake"); waking resumes the same conversation in the same pane.
The sidebar shows only a small sleep icon on the row.

| piece | source (chezmoi) |
|---|---|
| verbs | `dot_config/tmux/scripts/executable_agent-refresh.sh` (`sleep`, `wake`, `sweep`, `restore`, `list`; bash 3.2) |
| CLI | `dot_config/tmux/scripts/executable_agent-sleep.sh` (hands its arguments to agent-refresh.sh) |
| timer | agent-refresh's LaunchAgent (`check` every 600 s) runs the sweep after its own pass |
| viewer | `agent-ui sleep-view --record <record>` (`$AGENT_SLEEP_VIEWER` in tests) |
| tests | `dot_config/tmux/tests/test_agent_sleep.py` (agent-refresh's harness) |

It is agent-refresh's first half (docs/agent-refresh.md): the same guards,
journal, last look, SIGTERM and wait for the shell's prompt. Then one line is
typed at that prompt:

```
 <viewer> sleep-view --record <record> && touch <record>.woke && clear && cd <cwd> && <resume>
```

The viewer blocks on the terminal until Space twice, Enter, or SIGUSR1 (`wake`),
and exits 0: the shell runs the rest, the resume command. Nothing else is
needed for a wake by hand. `<record>.woke` (its mtime) is how the sweep knows
a viewer ended by a wake, not by dying. A subagent's line ends
`&& { <resume>; <tail>; }` (see *Families*); a tab with a draft starts
`_draft_back` right before the resume (see *Drafts*).

### Harnesses

Every harness sleeps where its session, its composer and its return can all be
read; otherwise it is refused with the reason. The session and the resume come
from closed-tabs.sh's lookup (`agent_snapshot`, `agent_session`,
`codex_tied_sid`, `build_cmd`: what `do_close --pin` reopens), so the record's
`cmd` is what a pinned close would type. The kill is SIGTERM for every one, as
closed-tabs.sh's close sends.

| kind | the session open now (`live_sid`) | composer read by | back when |
|---|---|---|---|
| claude | `~/.claude/sessions/<pid>.json` (refresh's `session_in`) | `has_unsent_input` (claude_box) | a new pid registers that session there |
| abby | the same, in `~/.claude-abby/sessions` | `has_unsent_input` (claude_box) | the same, in abby's dir |
| codex | codex-session-track's record only (`CODEX_TIED_SOURCES=tracker codex_tied_sid`): it follows /new and /resume | `helper box codex` (tmux-mcp `codexBox`) | closed-tabs.sh's lookup finds codex under a new pid, on that session or with it in its argv |
| grok | `~/.grok/active_sessions.json`'s entry for the pid, which grok rewrites on /new and /resume | `helper box grok` (`grokBox`, the ghost text by colour) | the same, for grok |
| copilot | the one `session-state/<id>/inuse.<pid>.lock` held by a copilot process on the pane's terminal | `helper box copilot` (`ruledBox`, prompt `❯`) | the same, for copilot |
| agy | the one `presence/<id>.lock` the agy process holds open (lsof) | `helper box agy` (`ruledBox`, prompt `>`) | the same, for agy |
| opencode | **not slept**: its tracker writes the last session with any event (a subagent's too), and opening another session in the TUI writes nothing | (`opencodeBox`, ported) | (an unresolved opencode under a new pid, after a wake was issued) |

closed-tabs.sh's lookup also falls back to what the agent was launched on
(argv) or to a record refiled only at a session's start or stop: right for
reopening a closed tab, wrong for one resumed in place after a /new or
/resume. A sleep needs the lookup's session and the live one to be the same;
otherwise `can't tie its <kind> session to what is on screen`.

`helper box` is a port of tmux-mcp's readers (`src/server.ts`: `undim`,
`codexBox`, `opencodeBox`, `styledScreen`, `grokBox`, `ruledBox`, `readBox`):
it exits 0 for an empty composer, 3 for a draft, and 2 when it cannot find the
box or the cursor is not in it. A 2 refuses: `can't read <kind>'s composer`.
A pane the lookup cannot tie to a session is refused (`couldn't tie its <kind>
session to this tab`), as is a resume that does not end in that session's own
flag (`resume`, `-s`, `-r`, `--resume`, `--conversation`).

Claude Code's own checks (refresh's `helper scan` for armed work, `agent-bg-pending`,
`resumeReturnDismissed` and opusplan in that config dir) run for claude and
abby only. Abby resumes as `abby --resume <sid>` with no `--model`: abby picks
its own model, as stash.sh's unpark does.

### Families

A subagent tab (`@agent_child`, `@agent_parent` or `@agent_spawn_id`) sleeps
only when agent-status says its job is over (`final_for_spawn` = `done`); a
parent (`@agent_kids`) only when no child of its family is busy (`family_busy`
= 0). Both come from the same `agent-status batch --deep` call as `idle` and
`safe_to_close`. The links stay as they are: a sleeping child is still its
parent's.

A subagent's typed line carries agent-spawn's exit tail, so a real exit of the
woken agent is still recorded for its parent:

```
 <viewer> sleep-view --record <rec> && touch <rec>.woke && clear && cd <cwd> && { <resume>; <tail>; }
```

The tail is `agent-spawn _tail <spawn-id>`'s answer, or, from an agent-spawn
without that verb, `command '<agent-spawn>' _exited '<id>' $?`. Only the
resume's own exit runs it: a viewer that exits 1 ends the line before the
braces. A child with no valid spawn id, or no agent-spawn to run, is refused.
The record keeps the tail (`tail`, `spawn`) for a wake or a retype.

### Which tabs

By the sweep, all of these must hold (agent-refresh's rules, without its version
and battery rules):

1. A kind the table above names, one pane, non-home, in a visible space, not
   asleep already, no agent-refresh restart in flight; a family member by
   *Families*.
2. `agent-status` shows it `idle` and `safe_to_close --deep`.
3. Idle at least `@sleep_idle` seconds (a global tmux option, 7200 by default),
   or 1800 while `sysctl kern.memorystatus_vm_pressure_level` is 2 or more.
   The idle time is the epoch of `@agent_since`, whatever its word (`idle`,
   `done`), as long as agent-status shows idle, or of `@agent_woke` (stamped by
   the engine whenever it sees a wake) when that is later. The indicator's
   SessionStart also restamps `@agent_since` on a tab that was asleep: its state
   stayed idle, so nothing else would.
4. Not on screen on any client.
5. Nothing only the process holds (a wakeup, a cron, a Monitor, a watched
   artifact, background work: refresh's `helper scan` and `bg`), and `stash.sh
   check` passes. A draft in a claude or abby composer is carried over (see
   *Drafts*); in any other harness's it refuses, and so does a composer that
   cannot be read. The scans are Claude Code's (claude and abby); `stash.sh
   check` runs for every kind.
6. The agent is its shell's foreground job; for claude, its transcript is where
   `--resume` looks and its model is known (refresh's *The model*).
7. A viewer: `<viewer> sleep-view --help` succeeds. Without one nothing sleeps.

Pinned and kept tabs sleep like any other. At most 4 per tick, longest idle
first. The tick sleeps none while an agent-pause set is active, or while a
local MCP server (from `~/.claude.json`) is down. A config dir whose
`resumeReturnDismissed` is not true (a wake would stop at a dialog) refuses
that dir's claude or abby tabs only. agent-refresh never restarts a sleeping
tab.

By hand (`sleep @W`, ⌥W `,`) the same, except the tab may be on screen, and
`--force-idle` lifts the idle rule (only that one).

### The sleep

1. The window's options are read (refresh's saved set, plus `@agent_state`,
   `@agent_kind`, `@agent_session_id`, `@agent_kept`), the RSS of the process
   tree measured, and the visible screen captured (`capture-pane -e -p`, no
   resize) into `<sid>.ansi`.
2. The record `<sid>.json` (0600) is written: the journal.
3. The guards once more (refresh's last look; a draft is read and kept here,
   see *Drafts*); then the marker
   `@agent_asleep` = `<epoch> <kind> <sid>`, and SIGTERM, never -9. Before the
   marker, every process on the pane's terminal but its shell is listed; all
   must be the agent or under it (else `other processes on its terminal`).
4. Once every listed process is gone from the terminal and the shell has its
   prompt (up to 30 s; copilot's supervisor can leave its CLI behind), the saved
   options go back (the indicator's SessionEnd leaves a marked tab alone; this is
   the backstop) and the line is typed. Putting them back is one tmux command,
   `if-shell -F '#{@agent_asleep}' '<the set-options>'`: a woken agent's start
   that unset the marker in between is never written over. The sweep never types into a tab on
   screen: it is told once, and a later tick types it. Then the viewer must be the
   shell's foreground job, and the options go back once more 2 s later.
5. Still running after those 30 s (SIGTERM ignored or slow): undone in place,
   options back, marker and record gone, no toast, nothing typed. The agent
   gone but something it ran still on the terminal: a failure (the record
   kept with its resume command), nothing typed.

### The wake

- **Space Space** (or Enter) in the viewer: it exits 0 and the resume runs.
- **`wake @W`**: SIGUSR1 to the viewer's process group (its argv must name
  `sleep-view`; one that exited in between counts as woken). No viewer: it says
  `waking @W …` at once (a caller with its own deadline knows it is under way),
  takes the lock (up to 45 s, else it refuses), looks again (a sleep still
  settling may just have typed the viewer), and only then, the shell at its
  prompt, types ` touch <record>.woke && clear && cd <cwd> && <resume>` instead
  (with a subagent's tail). `--wait`: until a
  new process of that conversation (its session id, or its argv naming the sid;
  never the killed pid) is in the window, up to 90 s counted from the start of
  the wake, the lock's wait included. Its first line of output always starts
  `waking @W` (or says why not).

The indicator's SessionStart unsets the marker; `wake --wait` and the sweep do
too when they see the agent back. The record and snapshot go once the woken
agent is seen.

### Drafts

Text typed in a claude or abby composer and not sent no longer keeps a tab
awake: it is carried over, on the sleep's own idle rule (refresh's 8 h draft
rule is refresh's alone). Other harnesses still refuse a draft.

- **Before the kill** (after the last look and the terminal check, before the
  marker): refresh's `read_draft` reads it whole, the window made 3000 wide for
  a second or two (on screen too, for a sleep by hand; the viewer's snapshot is
  taken earlier, at its own size). A draft that cannot be read whole (a pasted
  text or image chip, a line too long, no redraw) refuses the sleep: `its draft
  cannot be carried over: …`, nothing killed. Kept in
  `agent-refresh/drafts/sleep-<sid>-<epoch>.txt` (0600) and in the record
  (`draft`, `draft_file`, `draft_done`); then the cheap facts once more.
- **The line** gets one piece before the resume, only with a draft:

  ```
   … && cd <cwd> && ( /bin/bash <agent-refresh.sh> _draft_back <rec> </dev/null >/dev/null 2>&1 & ) && <resume>
  ```

  so a Space Space wake, `wake` and its no-viewer line all start it (a
  subshell's `&`: no job, no job-control line; it exits 0, so the resume still
  needs a good `cd`). `_draft_back` leaves the terminal (`setsid`), takes no
  lock, claims the file by renaming it (`.taking`: pasted at most once), and
  waits up to 90 s for: the same pane, the conversation back in a new process,
  `@agent_state` idle, no turn begun since, bracketed paste on, the composer
  read empty. On screen is fine. One tmux command list pastes it
  (`paste-buffer -p`, never Enter); once it shows, the file goes and the record
  (if still there) says `draft_done back`.
- **Not put back** (typed in first, in use, no bracketed paste, timeout): the
  file is handed over, renamed `drafts/handed-<sid>-<epoch>.txt` and touched,
  `draft_done handed`, and one toast says where (`Agent wake`).
- A sleep undone with its agent alive (never signalled, SIGTERM ignored): the
  draft is still in its composer and the file goes.
- Every other end hands the waiting file over the same way, once, and says
  where: a sleep given up (`sleep_fail`: its failure toast names it); a record
  the sweep drops because the conversation runs again or no tab is asleep with
  it (closed, reopened or parked: closed-tabs.sh and stash.sh resume it, not
  the line; just after a wake the sweep waits 3 min first); a file whose record
  closed-tabs.sh removed (handed over by the sweep 3 min after); and a claim
  (`.taking`) left over 5 min by a `_draft_back` that died (never pasted
  again).
- Files are renamed, never copied: of two takers only one has the file, so
  nothing is pasted or told twice. A waiting `sleep-…` file is never pruned; a
  `handed-…` one goes 30 days after Mack was told.

### The sweep

Each tick, before sleeping anything, every record is held against its tab
(found by the session id in its marker: window ids change over a tmux restart):

- the agent is back: marker off, record and snapshot gone;
- the viewer is up: nothing;
- no viewer and no agent, the shell at its prompt: the line is typed once more
  (the record counts `typed`); a second end of the viewer is a failure;
- a wake that brought nothing back (`woke_seen` or `<record>.woke` past 90 s,
  never re-slept) is a failure, but not while a `--resume <sid>` is still
  starting in the pane;
- a kill never typed (on screen, no prompt) is given up after 30 min;
- no tab carries its marker: woken or closed, the record goes (one from before
  a tmux restart that no restore marked again is a failure instead, unless its
  conversation is running again).

No new sleep begins past 300 s into a tick, nor within 90 s of the watchdog.

A failure is a toast with the command that brings the tab back by hand
(`Agent sleep failed`, `Agent wake failed`); the marker goes and the record stays
7 days for that command. A marker with neither a record nor a viewer is cleared.

### After a tmux restart

Only the marker is saved by resurrect. `restore` (run after the restore chain)
finds each marked tab by its session id, updates the record's window and pane,
puts the saved options back, and types the line into every shell at its prompt
and off screen (up to 20 s for shells still starting; the rest is the sweep's).

### By hand

```sh
~/.config/tmux/scripts/agent-sleep.sh sweep --dry-run            # every agent: the line or why not; writes nothing
~/.config/tmux/scripts/agent-sleep.sh sleep @12 [--force-idle]   # one tab now (0 asleep, 3 refused, 1 failed or no such window)
~/.config/tmux/scripts/agent-sleep.sh wake @12 [--wait]          # 0 awake, 3 not asleep, 1 failed (no such window, no server)
~/.config/tmux/scripts/agent-sleep.sh list                       # window, letter, session, since, MB, title
~/.config/tmux/scripts/agent-sleep.sh restore                    # after a tmux restart
tmux set -g @sleep_idle 3600                                     # sleep after 1 h
```

State is in `~/.local/state/agent-sleep/`: `<sid>.json` (the record: `sid kind
window pane pane_pid pid pstart server cwd cmd line slept_at idle_since rss_kb
title cols rows snapshot phase typed told woke_seen failed failed_at tail spawn
draft draft_file draft_done opts`;
the numbers are JSON integers, `opts` an object), `<sid>.ansi` (the snapshot),
`<sid>.json.woke` (a wake's stamp; one left without its record is removed by
the sweep), and `log`. Window options: `@agent_asleep`, `@agent_woke`. The lock, toasts and `launchd.log` are agent-refresh's.
