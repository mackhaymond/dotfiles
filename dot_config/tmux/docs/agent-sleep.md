## Agent sleep

An agent tab idle for a long time keeps its agent's process in memory for
nothing. Sleep ends the **process**, not the tab: the window, its place, letter,
pin and scrollback stay; the pane shows the last screen in its own colours
inside a solid lavender band (no agent state uses that colour; the top row says
"Space Space to wake"), so it can't pass for a live one; waking resumes the same conversation in the same pane.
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
 <viewer> sleep-view --record <record> && touch <record>.woke && cd <cwd> && <resume>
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
| codex | codex-session-track's record only (`CODEX_TIED_SOURCES=tracker codex_tied_sid`), there from a resume's launch; a /new or /resume not prompted yet shows in Codex's log (`codex-terminal-owner screen`) and is refused | `helper box codex` (tmux-mcp `codexBox`) | closed-tabs.sh's lookup finds codex under a new pid, on that session or with it in its argv |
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
 <viewer> sleep-view --record <rec> && touch <rec>.woke && cd <cwd> && { <resume>; <tail>; }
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
   check` passes. A draft in a claude, abby or codex composer is carried over
   (see *Drafts*); in any other harness's it refuses, and so does a composer
   that cannot be read. The scans are Claude Code's (claude and abby); for a
   codex, a background terminal still running (a child of codex on a pty of
   its own: its footer's `1 background terminal running`) refuses, since Codex
   stops them as it exits. `stash.sh check` runs for every kind.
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

### Catch-up on Mack's own wake (off by default)

Off since 2026-12-25: a tab he wakes comes back quiet. With `tmux set -g
@wake_catchup 1` a claude or abby tab Mack wakes himself resumes with a first message, `catch
me up (sent automatically: this tab just woke from sleep)`, which loads the
catch-up skill (`~/.agents/skills/catch-up`): what the tab was, whether its work
landed, and a settle / park / snooze recommendation. His wakes are Space Space
or Enter in the viewer (nothing writes `woke_seen`), and ⌥W `,` and the phone
app's Wake (both `wake --catch-up`: `catchup 1` in the record). Every other wake (tmux-mcp's
`message_agent`, `agent-spawn send`, a restart's sleep-and-wake) is a plain
`wake`: it writes `woke_seen`, clears `catchup`, and the tab resumes with
nothing typed. Subagents (a line with a tail) and other harnesses never get it.

Which wake it was is known only when it happens, so the typed line asks then:
`_ar_cu=$(/bin/bash <this script> _catchup <record> … || :) && <resume>
${_ar_cu:+"$_ar_cu"}` (the prompt as one more word, or no word at all). The
prompt sits after `--resume <sid>`, where a rebuilt resume (build_cmd,
assistant-restore) stops at the first bare word, so it is never replayed. A
snooze that brings a tab back does the same (closed-tabs.sh reopen_one, mode
wake), with `… came back from a snooze`; that one is on by default and has its
own switch, `tmux set -g @auto_catchup 0`.

### Drafts

Text typed in a claude, abby or codex composer and not sent no longer keeps a
tab awake: it is carried over, on the sleep's own idle rule (refresh's 8 h
draft rule is refresh's alone; a codex version refresh, being a codex sleep
woken at once, keeps that 8 h rule too). Other harnesses (opencode, grok,
copilot, agy) still refuse a draft.

**Codex** goes through its own editor, because its screen cannot prove a
draft whole (a tab shows as blanks, trailing blanks and wrapped vs typed line
breaks look alike, a tall draft scrolls). Codex's Ctrl+G writes the composer,
byte for byte (a `[Pasted Content N chars]` chip comes out expanded), to a
temp file and runs `$VISUAL` on it; on exit 0 it reads the file back with its
trailing whitespace trimmed. The codex wrapper (`~/.local/bin/codex`) makes
`$VISUAL` `~/.local/bin/codex-editor` and keeps Mack's own editor in
`CODEX_EDITOR_REAL`. codex-editor runs that editor, unless agent-refresh left
a request for the pane's terminal in `${XDG_STATE_HOME}/codex-editor/<tty>.req`:
four lines, the verb (`dump`, `load` or `noop`; `swap`, `take` and `edit` for
a message, below), a path, the pid of the codex
it is for, and the epoch it is good until. One is taken once (renamed first),
and only while good and when that pid is codex-editor's parent (or its
parent's parent); anything else is dropped and Mack's editor runs. Then it
copies the composer out or the file in and exits at once, no editor shown.

- **Pressing Ctrl+G** (`codex_editor_call`): the request, then ONE tmux
  command list that presses Ctrl+G only while the pane is still that shell's
  and not in copy mode. Not pressed: the request is taken back at once. Pressed
  and not answered in 5 s (a busy codex): the request becomes a `noop` good
  for 30 s (one that changes the composer, a `load`, `swap`, `take` or `edit`, is waited
  for once codex-editor has taken it, 15 s, and its answer counts; it is never
  asked a second time, so a draft cannot go in twice), so the Ctrl+G landing late opens no editor and moves no text (it
  can only trim the composer's trailing blanks, as any Ctrl+G does); one that
  codex-editor took just too late has its output waited for and dropped.
  Outputs go to codex-editor's own folder first (`out-*`, `put-*`, gone after
  10 min), so a late one is never a stray draft. After every answer,
  `codex_editor_back` waits for the codex to be back from its editor (no
  codex-editor under it, bracketed paste on again: Codex turns it off while
  its editor runs) before anything is pasted.
- **Read** (`codex_read_draft`): only a codex whose process has `VISUAL=…/codex-editor`
  (read from its environment; a codex started before the wrapper set it
  refuses the draft as before), its composer read as a draft by the codex
  reader right before. What comes back must be the composer on screen (its top
  `›` row is in it; a chip-only composer: at least the chip's N characters
  back and no chip left in them; no image placeholder). The trailing blanks
  Codex trimmed on the way back are pasted back at once, so the composer is
  byte for byte as it was whatever comes next (a sleep refused after the read
  leaves it untouched).
- **Put back** (`codex_put_draft`, from `_draft_back`, once the woken composer
  reads empty): a `load` through codex-editor (the draft minus its trailing
  whitespace, which Codex would trim), a `dump` to see it whole, then the
  trailing whitespace as one bracketed paste. codex-editor never loads over
  text: anything typed in since the composer read empty stays as typed (its
  trailing blanks pasted back) and the draft is handed over instead. A woken
  codex without codex-editor gets the whole file as one bracketed paste (a
  long one shows as Codex's chip, which expands to the same text). Proven
  byte-exact on a real Codex 0.177.4, its composer in INSERT and in vim NORMAL
  (Ctrl+G works in both and leaves the mode as it was; a bracketed paste
  inserts as text in both): multi-line, tabs, trailing blanks and tab,
  unicode, a 300-char line, more lines than the composer shows, a pasted chip.
  A resumed codex draws its composer up to a second before it takes a Ctrl+G;
  one pressed then is dropped, never late (0.177.4, measured; codex-limit's
  restart puts its draft back right then). So a `load` not taken is pressed
  again every 1.2 s. A draft that ends in an `@name` or is a `/command` opens
  its menu, and Codex takes no Ctrl+G while one is open: it is then checked on
  the screen instead of by the `dump`.
- **A message through a composer with a draft** (`_codex_draft send <pane>
  <pid> <file>`, `codex_send`; tmux-mcp's `via codex editor`). An interrupted
  Codex holds its queue, so only the composer takes a message. `swap` saves
  the composer to `drafts/send-<epoch>-<pid>.draft` and puts the message in, in
  one Ctrl+G; `take` sees that the composer holds the message and nothing else
  (what was typed meanwhile joins the draft, bar a key pressed in the 10-20 ms
  Codex's editor runs: Codex drops those); Enter, only while the cursor is where
  it was when the screen last showed the message alone, else `take` again (16
  tries, about 10 s of someone typing without a pause); an empty composer (or
  `take` again) shows it went; the draft goes back, also while the new turn
  runs, what was typed since after it. If the message is gone with no Enter
  of its own (Mack pressed Enter, or cleared it with Ctrl+C or Ctrl+U), the
  session's rollout says whether it was sent; if it does not, `unconfirmed`. It
  says `enter <epoch>` right before its Enter and `sent <epoch>` once it went,
  for a caller that stops waiting. It takes agent-refresh's lock (5 s), and
  refuses before any key on an image chip, an open menu, a slash command, a
  codex without codex-editor, a sleeping tab or one in the journal (exit 3:
  nothing sent, the composer as it was). An Enter that sends nothing, or cannot be
  pressed, is undone (`edit`). A draft that cannot go back, or a send cut short, is kept as
  `drafts/handed-codex-<epoch>-<pid>.txt` with a toast (exit 4 sent, 5 not
  known to be sent); one left by a kill -9 is handed over by the next sweep. A
  message whose last word holds an `@` or a `$` gets a blank and a word joiner
  (U+2060, invisible) after it, or Enter would pick from the menu. The cursor
  ends up at the end of the draft. Proven byte-exact on 0.177.4 and 0.178.0.
- **Its terminal**: Codex 0.177.4 leaves the terminal raw when SIGTERM ends it
  (`-isig -icanon -icrnl`), so the C-c before the sleep line would be a
  literal byte in zsh's line (it ran as `^C'agent-ui' …`, not found).
  `type_line` runs `stty sane` on the pane's terminal first, for a codex only,
  inside its guarded tmux command list (never on a tab the guard turned away).

- **Before the kill** (after the last look and the terminal check, before the
  marker): codex's through codex-editor (above); claude's and abby's by
  refresh's `read_draft`, which reads it whole, the window made 3000 wide for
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
  (`paste-buffer -p`, never Enter; a codex: `codex_put_draft`, above); once it
  shows, the file goes and the record (if still there) says `draft_done back`.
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
