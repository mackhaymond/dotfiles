# The master agent

One permanent tab Mack goes to with questions about all his other agents: who
is doing what, what was decided, what waits for him. It is a lean, read-only
Claude Code session, kept by `scripts/master.sh`.

- **⌥W ⌥W** goes there; again (or ⌥X) goes back to the tab you came from.
  Within 3 s of the tab being made, again does nothing: claude is still
  starting, and a second press then is impatience. ⌥X always goes back.
- The sidebar's row goes there and stays (`master.sh show CLIENT`; the key is
  `master.sh go CLIENT`), so a double click does not undo itself.
- It never comes to you. It is in no queue, makes no toast, sound or
  notification, and never finishes "unseen". If it fails or needs something,
  only its own sidebar row says so.
- It reads; it changes nothing. It cannot message, start, stop or close a
  tab, run a command or edit a file. Neither can its subagents.
- `/clear` in the tab starts a new conversation.

## Where it lives

A hidden tmux session, `master`, with one window of that name carrying
`@agent_master 1`. Everything that must know it goes by one of those two:

| By | What |
|---|---|
| the session name | `@space_hidden_sessions`, `@resurrect-exclude-sessions` (tmux.conf); the built-in lists in agent-jump.sh, agent-core-lib.sh (`SLOT_EXCLUDE`), kept.sh, stash.sh, closed-tabs.sh, agent-refresh.sh, agent-pause.py; `EXCLUDE` in agent-state's publish.rs (the `returned` queue: ⌥S, ⌥W ., NEEDS YOU) |
| `@agent_master` | the key guards (spaces.conf, prefix v in tmux.conf), closed-tabs.sh's close, agent-tab-indicator.sh |

Being in a hidden session already keeps it out of spaces, letters, sleep,
refresh, settle, park, snooze, keep and review.

In the indicator a finish there is always a seen one (`idle`, never `done`), a
usage limit is an ordinary `failed` (no pause, no resume message later), and
the title never changes from "master". `failed` stays, for its own row.

## Staying

- ⌘W, ⌘⇧W, ⌘T, ⌘⌥T, ⌘⌥R, prefix t and prefix v say "master: this tab always
  stays" and do nothing. ⌘R, ⌘E, prefix T, H, Z and Q refuse in their own
  words. Not guarded: tmux's own prefix & and the `@spaces off` bindings; the
  key brings the tab back.
- The window runs `master.sh run`, a loop around claude with no shell under it.
  /exit comes back on the same conversation, ⌃Z at once. A claude that dies
  within 10 s waits for Enter. ⌃C and ⌃D end nothing there, and should the
  session go all the same, `detach-on-destroy off` leaves his client in tmux.
- After a tmux restore, `@resurrect-hook-post-restore-all` ends with
  `master.sh ensure` (the default server only). Without a restore, the first ⌥W ⌥W creates the tab.
- `~/.local/state/tmux-master/session` holds the conversation's id, written by
  a SessionStart hook (so `/clear` is followed). No transcript for it, or a
  resume claude refuses: a new conversation, and `log` says so (the old id is in
  `session.failed`). The id is replaced only once the new one is up, so a claude
  that is missing, was killed or refuses every start costs nothing.

## The launch

`master.sh command` prints it. The parts that matter:

| Flag | Why |
|---|---|
| `--setting-sources ""`, `--settings …/tmux-master/settings.json` | none of his hooks, plugins, CLAUDE.md, memory or permissions. The file is `master/settings.json` plus his look and his `deny` list, read again at each launch |
| `--strict-mcp-config --mcp-config master/mcp.json` | the tmux MCP server and no other, no claude.ai connector. Its token is read at connect time, so it is in no file, argument or variable |
| `--no-chrome` | an interactive claude adds 20 browser tools by itself otherwise (10k tokens) |
| `--tools Read,Grep,Glob,Agent` | the built-in tools |
| `--system-prompt-snapshot off` | an edit of `master/instructions.md` counts at the next start, not at the next compaction |

Read-only is held four times over: `--tools`; `dontAsk` with an allow list;
named denials; and a PreToolUse hook that refuses whatever is not on the list
(tools that do not exist yet) and any subagent with an `isolation` (a worktree
is a write; a cloud agent has none of these limits). All of them hold in
subagents too.

Closed FILES are held twice: by the `Read(...)` denials, his included, which
claude matches against the path as text, and by `scripts/master-guard.sh`
(PreToolUse of Read, Grep, Glob), which asks which file it really is: a
symlink, another case or `/System/Volumes/Data/...` is the same file. It takes
the plain `~/` ones of the same list, refuses a Grep over a folder that holds
one and a Glob pattern that leaves its folder, and refuses everything it cannot
check. His denials are read at launch: one he adds later counts from the
master's next start.

A rule claude does not know in `permissions` is not ignored: it opens a
"Settings Warning" dialog at every start, and the tab sits at it. Try an edit
of `master/settings.json` in a real launch.

To add a tool: the allow list and the hook's pattern in `master/settings.json`.

## Tests

`tests/test_master.py`: the real config on a private server, real keys, a fake
`claude`. What only a real claude can show (its tools, refusals, resume) was
checked by hand on 2.1.358.
