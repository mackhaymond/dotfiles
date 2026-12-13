## Agent sleep

An agent tab idle for a long time keeps a Claude Code process in memory for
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
a viewer ended by a wake, not by dying.

### Which tabs

By the sweep, all of these must hold (agent-refresh's rules, without its version
and battery rules):

1. Kind claude (no abby), one pane, non-home, in a visible space, on neither side
   of a delegation, not asleep already, no agent-refresh restart in flight.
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
   check` passes. A draft in the composer always refuses: no carry-over.
6. The agent is its shell's foreground job, its transcript is where `--resume`
   looks, its model is known (refresh's *The model*).
7. A viewer: `<viewer> sleep-view --help` succeeds. Without one nothing sleeps.

Pinned and kept tabs sleep like any other. At most 4 per tick, longest idle
first. The tick sleeps none while an agent-pause set is active, while
`resumeReturnDismissed` is not true (a wake would stop at a dialog), or while a
local MCP server is down. agent-refresh never restarts a sleeping tab.

By hand (`sleep @W`, ⌥W `,`) the same, except the tab may be on screen, and
`--force-idle` lifts the idle rule (only that one).

### The sleep

1. The window's options are read (refresh's saved set, plus `@agent_state`,
   `@agent_kind`, `@agent_session_id`, `@agent_kept`), the RSS of the process
   tree measured, and the visible screen captured (`capture-pane -e -p`, no
   resize) into `<sid>.ansi`.
2. The record `<sid>.json` (0600) is written: the journal.
3. The guards once more (refresh's last look); then the marker
   `@agent_asleep` = `<epoch> claude <sid>`, and SIGTERM, never -9.
4. Once the process is gone and the shell has its prompt (up to 30 s), the saved
   options go back (the indicator's SessionEnd leaves a marked tab alone; this is
   the backstop) and the line is typed. The sweep never types into a tab on
   screen: it is told once, and a later tick types it. Then the viewer must be the
   shell's foreground job, and the options go back once more 2 s later.

### The wake

- **Space Space** (or Enter) in the viewer: it exits 0 and the resume runs.
- **`wake @W`**: SIGUSR1 to the viewer's process group (its argv must name
  `sleep-view`; one that exited in between counts as woken). No viewer: it takes
  the lock (up to 45 s, else it refuses), looks again (a sleep still settling
  may just have typed the viewer), and only then, the shell at its prompt, types
  the resume instead. `--wait`: until a new process of that conversation (its session id, or
  its argv's `--resume <sid>`; never the killed pid) registers in the window, up
  to 90 s.

The indicator's SessionStart unsets the marker; `wake --wait` and the sweep do
too when they see the agent back. The record and snapshot go once the woken
agent is seen.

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
~/.config/tmux/scripts/agent-sleep.sh sleep @12 [--force-idle]   # one tab now (0 asleep, 3 refused, 1 failed)
~/.config/tmux/scripts/agent-sleep.sh wake @12 [--wait]          # 0 awake, 3 not asleep, 1 failed
~/.config/tmux/scripts/agent-sleep.sh list                       # window, letter, session, since, MB, title
~/.config/tmux/scripts/agent-sleep.sh restore                    # after a tmux restart
tmux set -g @sleep_idle 3600                                     # sleep after 1 h
```

State is in `~/.local/state/agent-sleep/`: `<sid>.json` (the record: `sid kind
window pane pane_pid pid pstart server cwd cmd line slept_at idle_since rss_kb
title cols rows snapshot phase typed told woke_seen failed failed_at opts`;
the numbers are JSON integers, `opts` an object), `<sid>.ansi` (the snapshot),
`<sid>.json.woke` (a wake's stamp; one left without its record is removed by
the sweep), and `log`. Window options: `@agent_asleep`, `@agent_woke`. The lock, toasts and `launchd.log` are agent-refresh's.
