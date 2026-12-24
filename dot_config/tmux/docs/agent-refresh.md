## Agent refresh

Claude Code updates itself on disk, but a running tab keeps the version it
started on (and its launch flags: a tab started before tmux-mcp's channel
never gets it). A timer restarts idle, outdated tabs **in place, in the
background**: the same tab, letter, pin and conversation come back on the
installed version. Success is silent (the log only); a failure is a toast with
the command that brings the tab back by hand.

| piece | source (chezmoi) |
|---|---|
| script | `dot_config/tmux/scripts/executable_agent-refresh.sh` (bash 3.2, as launchd runs it) |
| timer | LaunchAgent `com.mackhaymond.tmux-agent-refresh`, `agent-refresh.sh check` every 600 s (no RunAtLoad); installed by `.chezmoiscripts/run_onchange_after_zzz-agent-refresh-launchagent.sh.tmpl` |
| refusal guards | `stash.sh check @W` |
| resume command | `closed-tabs.sh` (`agent_snapshot`, `agent_session`, `build_cmd`) |
| tests | `dot_config/tmux/tests/test_agent_refresh.py` |

### Which tabs

All of these must hold:

1. The default tmux server, by exact socket path.
2. A one-pane, non-home window of a visible space, kind claude. No abby tabs:
   `agent-bg-pending`'s pty check does not see `~/.claude-abby`.
3. The state is `agent-status`'s (the agent-state crate; contract sections 3
   and 4), never read from the raw options here. One `agent-status batch
   --deep` asks two things, and both must hold:
   - `show=idle`: never `done`, `needs-you` or `failed` (unseen, and a restart
     would lose them; an unseen `done` put back by a quiet follow-up turn still
     shows `done`), nor `working` (a turn, a workflow, cua or anything else of
     its own out), `limited` or `paused`.
   - `safe_to_close`: nothing out, no open ask, not paused or rate-limited, not
     just started, and (`--deep`) no `caffeinate` child.

   Code 1 is a refusal with its reason; any other code (2 a broken source, 3
   a window agent-status does not know, a missing binary, a timeout) refuses
   too (the log names agent-status): never guessed safe. The draft path
   asks `show=idle` once more right before the kill. Apart from the state,
   the tab must be on neither side of a delegation (`@agent_child`,
   `@agent_parent`, `@agent_kids`: the links, not their state). The whole
   tick is skipped while an agent-pause set is active.
4. Idle for 2 h, dated by an `<epoch> idle` `@agent_since` stamp. That is a
   timestamp, not a state: any other stamp (an `<epoch> done` left by a done
   that was put back, a running one) leaves the tab undated, and an undated
   tab is refused. Past the 1 h prompt-cache TTL, so a resume costs nothing
   extra.
5. The running version (the process's own `~/.claude/sessions/<pid>.json`) is
   lower than the version `~/.local/bin/claude` links to, which must be a
   plain X.Y.Z, executable and over 10 min old. **Or** it runs exactly the
   installed version (never a newer one: no move onto an older binary) but
   its argv lacks tmux-mcp's channel (`claude-channels.sh` installed, its
   entry not in `ps`), and the resume command adds the flag (one with another
   `--channels` of its own does not: refused first thing). It must come back
   with the channel and still running, else it is a failure like a wrong
   version, never retried on this version. The log says `(channel)`.
6. Not on screen on any client.
7. Nothing lives only in the process: no `ScheduleWakeup` still ahead, no cron
   from the last 8 days that was not deleted (or that a later `CronList` no longer names), no running `Monitor`, no artifact
   watched for comments since the last 7 days (a resume brings most back, not
   all), and nothing
   out by `agent-bg-pending`'s detectors since the process start. They are
   loaded read-only and called directly, because the program answers "nothing
   out" when it fails. Missing, failing or unreadable counts as armed.
8. `stash.sh check` passes: busy, caffeinate, composer draft, subagents, and so
   on. A draft refuses only a tab idle under 8 h (`--force-idle` does not lift
   that); past 8 h it is carried over (*The draft*), and
   `STASH_CHECK_ALLOW_DRAFT=1` lets `check` pass the composer, nothing else.
9. The agent is its shell's foreground job, its transcript is where `--resume`
   looks, and the plugin's session id for that pid matches its sessions file.
10. Its model is known (see *The model*).
11. The default model is not opusplan, and `resumeReturnDismissed` is true in
    `~/.claude.json` (else the whole tick is skipped: a resume could stop at
    Claude Code's own dialog).
12. The local MCP servers answer (else the whole tick is skipped: a resume
    would come up without their tools).
13. This (window, session, installed version) has not failed before.

At most 3 per tick, one after another, longest idle first. Pinned tabs count.
A sleeping tab (`@agent_asleep`, docs/agent-sleep.md) is never restarted; the
same tick runs the sleep sweep after its own pass, whatever skipped it for
refresh's own reasons (battery, the installed version).

On battery under 40% a tick begins no restart. It still finishes one it finds
half done, and `once` by hand ignores the rule.

### The model

closed-tabs.sh's command carries the model a session *started* on. The resume
gets the one it is *on*: the last main-thread reply's `requestedModel` in the
transcript, if it dates from this process. With none, the command's own
`--model` stays; with no model at all, the tab is refused. Also refused: a last
turn that ran under a skill (the skill may have set its model), a `/model` after
the last reply, and opusplan.

The command names the *tier*, not the version: `claude-opus-5-5[1m]` resumes as
`--model 'opus[1m]'` (`tier` in the helper; opus, sonnet, haiku and fable). Claude
Code maps a tier name to a version by its own version, so a tab restarted onto a
new Claude Code also gets that tier's newest model. A tab put on an older version
on purpose moves to the newest one too (Mack, 2026-12-21). `agent sleep` uses the
same command. Any other model id is passed as it is.

### The restart

1. A journal record is written (`journal/<window>.json`: pane, session, cwd,
   command, versions, the window options).
2. The guards run once more, down to the composer. A draft carried over is
   read then (*The draft*). Then, with nothing in between, SIGTERM, never -9.
3. Once the process is gone and the pane's shell is at its prompt (up to 30 s),
   one tmux command list clears the line with C-c, waits until the shell's
   line editor reads the fresh prompt, and enters ` clear; cd <cwd> &&
   <resume>`. Never while the tab is on screen: then a toast says so once,
   with the command, and the next ticks do it.
4. Within 90 s a new process of that conversation (its session id, or its argv
   naming it) must register in that window. Any other Claude Code there is a
   failure. The saved options
   (`@agent_since`, the summary and detail, the harness, pin and review mark)
   go back, if the tab is still idle with no turn since. `@agent_since` keeps
   its old epoch, so age and the review popup's 8 h clock do not reset. A tab
   that moved on is left alone.
5. A draft carried over is pasted back (*The draft*).
6. The journal goes away, and `resurrect-save-soon.sh` saves the tab as an
   agent again.

A tick that died in the middle is finished by the next one: a tab that is back
gets its options; one still at its prompt, and off screen, gets the resume
typed once more; otherwise a toast. A resume that cannot be typed (on screen,
not at a prompt, MCP down) 30 min after the kill is given up with that reason;
it is always tried first, since a closed lid ages it too. If the session files
cannot be read, nothing is typed. A failure's toast waits until a client was
active within 10 min, is posted once, and shows for an hour. Failures go to `failed` and are not retried until a newer
version is installed.

Nothing waits forever: each tmux, python, jq, stash.sh, closed-tabs.sh and
notify call is bounded, a watchdog ends a tick after 8 min, and a lock older
than 15 min is taken over. A tmux that stalls after the kill leaves the journal
for the next tick.

### The draft

Text typed and not sent lives only in the process. Past 8 h idle it is carried
over:

1. Right before the kill, the window (off screen) is made 3000×200, since the
   TUI hard-wraps the composer to its width. Its old size is written to
   `resized` first; afterwards it is resized back and `window-size` unset
   (unsetting alone leaves a window with no client at 3000×200), and a tick
   that died in between is undone by the next. The read counts once the TUI
   has redrawn that wide (its rules 2700+ long) and the box reads the same
   twice. The capture keeps its escapes (`-e`) so that every dim run, Claude
   Code's prompt suggestion, is dropped (stash.sh's `undim_lines`;
   `has_unsent_input` reads the same way, so a box with only a suggestion in it
   is empty). The draft is Claude Code's box (stash.sh's `claude_box`): the
   rows between the last two rules on screen, a rule being a line that starts
   with `────` in its first column (the box's own rows are indented, so a `─`
   line in the draft is none), the first of them the `❯` row. `❯ ` off the
   first row, two leading blanks off the rest where both are there, trailing
   blanks and blank end rows off. Refused, and the tab left running: no box, an
   empty box, no redraw, a box that does not settle, a line 1500+ long (it may
   be wrapped), or any placeholder chip `[… #N…]` (pasted or truncated text, an
   image: that content is not on screen).
2. It goes into `drafts/<window>-<epoch>.txt` and the journal (`draft`); then
   the tab is looked at once more (idle, off screen, the same process), and
   the SIGTERM follows with nothing in between.
3. Once the agent is back (a recovery too): when the tab is off screen, idle,
   not used since the restart (no turn, no newer idle stamp), its new composer
   reads empty (a suggestion in it does) and it has bracketed paste on (else a
   newline would send it), up to 20 s, one tmux command list checks screen and
   paste mode again and pastes it (`paste-buffer -p`). Never Enter. Then the
   composer must hold it: the file goes, the log says `draft put back`.
4. Otherwise (on screen, used, not empty, no bracketed paste, not seen) the
   file stays and a toast says where. It is tried once: the journal marks it
   before the paste, and a tick that ended mid-paste hands it over instead. A
   failed restart's toast names the file too. A tick that died before the
   signal keeps the file unless the draft is still to be seen in the composer.

A **codex** tab is restarted as a codex sleep woken at once (`judge_codex`,
`codex_restart`: outdated when its process started before the installed
`@openai/codex` package was written, on another version). Its draft rides the
same 8 h rule, but is read and put back through Codex's own Ctrl+G and
`codex-editor`, byte for byte (docs/agent-sleep.md *Drafts*, also for `_codex_draft send`,
tmux-mcp's way past a draft, which takes this script's lock); a codex started
without codex-editor as its `$VISUAL`, or with a background terminal still
running, is refused.

Kept: whatever the resume command keeps (launch flags), the model, and a
draft carried over. Not
kept, as with ⌘Z and a reboot restore: what was changed inside the session
only, such as a permission mode switched since it started.

### By hand

```sh
~/.config/tmux/scripts/agent-refresh.sh --dry-run            # every agent: the resume line or why not; writes nothing
~/.config/tmux/scripts/agent-refresh.sh once @12             # one window now
~/.config/tmux/scripts/agent-refresh.sh once @12 --force-idle   # without the 2 h rule (only that one)
rm ~/.local/state/agent-refresh/failed                       # forget failures
launchctl bootout gui/$(id -u)/com.mackhaymond.tmux-agent-refresh   # timer off
```

State is in `~/.local/state/agent-refresh/`: `journal/`, `archive/` (given up
on, the newest 50), `drafts/` (drafts not put back, 30 days), `resized` (a
window being read, and its size before), `failed`, `log`
(one line per tick with every skip and its
reason, trimmed to 500 lines past 1000), `launchd.log`. `once` exits 0
restarted, 3 refused, 1 failed.
