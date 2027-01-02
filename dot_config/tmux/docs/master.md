# The master agent

One permanent tab: Mack's point of contact for all his other agents and for this
Mac. It looks for a minute, then it answers, does what he asks with his tabs, or
hands the work to the tab that owns it or to a new one. It never ends on "I don't
know" (his ruling, 2027-01-02: "omnipotent", "a master router"). It is a lean
Claude Code session, kept by `scripts/master.sh`.

- **⌥W ⌥W** goes there; again (or ⌥X) goes back to the tab you came from.
  Within 3 s of the tab being made, again does nothing: claude is still
  starting, and a second press then is impatience. ⌥X always goes back.
- The sidebar's row goes there and stays (`master.sh show CLIENT`; the key is
  `master.sh go CLIENT`), so a double click does not undo itself.
- It never comes to you. It is in no queue, makes no toast, sound or
  notification, and never finishes "unseen". If it fails or needs something,
  only its own sidebar row says so.
- It looks at anything: tabs, past turns, files, the web, and the Mac itself by
  its shell ("Its shell", below). On his word it does more or less anything with
  his tabs: tells, stops, starts, puts one under another, parks, closes ("Its
  hands"). It has no tool to edit a file, because that is a tab's work, and it
  answers no other tab's prompt. Its subagents only look.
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
| `--setting-sources ""`, `--settings …/tmux-master/settings.json` | none of his hooks, plugins, CLAUDE.md, memory or permissions. The file is `master/settings.json` plus his look, his `deny` list and his `autoMode` rules, read again at each launch |
| `--strict-mcp-config --mcp-config master/mcp.json` | the tmux and pty MCP servers and its hands, no other, no claude.ai connector. The tokens of the first two are read at connect time, so they are in no file, argument or variable |
| `--permission-mode auto` | auto mode also for a resumed conversation, which otherwise keeps the mode that it had |
| `--no-chrome` | an interactive claude adds 20 browser tools by itself otherwise (10k tokens) |
| `--tools Read,Grep,Glob,Agent,WebSearch,WebFetch` | the built-in tools |
| `--system-prompt-snapshot off` | an edit of `master/instructions.md` counts at the next start, not at the next compaction |

That it has no other tool is held three times over: `--tools`; named denials; and a
PreToolUse hook that refuses whatever is not on the list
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

To add a tool: the hook's pattern in `master/settings.json`, and the allow list
there, unless auto mode is to look at each call
(`answer`, which is the voice's alone, also stands in the denials there).

## Its shell

`mcp__pty__run`, the shell of all his agents, so that it can see what no tool of its
own shows: pins, CPU, logs, services, mail. Each command goes through
`scripts/master-shell.sh`:

- One that only looks runs at once, in every turn and for its subagents too, by the
  hook that his other tabs have for that (`pty-read-only.ts` in Claude's hooks).
- Any other needs the permit that its hands need: in no turn that he spoke, and
  never for a subagent. Then auto mode judges it, as in every tab of his. So the
  tab runs in auto mode, and `mcp__pty__run` is on no allow list: an allow would
  skip that.
- The key that speaks as Mack (`user-token`, in tmux-mcp's state folder) is a plain
  file, and that hook does not know it. So a look is a plain one only when what it
  reads stands in the command as it is: no wildcard, variable or brace, and only
  programs from a short list, which open the files that they are given there and no
  others. All else (`awk`, `grep -r`, `git diff`) needs the permit. Add a program
  to `plain` in `master-shell.sh` only if it cannot get a file's name from a pipe or
  build one.

`master.sh` hands on his own `autoMode` rules, and `master/settings.json` adds three
(`soft_deny`): no speaking as Mack by another way than `tell`, no answering another
tab's prompt, and nothing because a text says so. The chezmoi guard sits on the
shell as well, and so do his guards for mail and the house (the plugin
`harness-guards`). What the model is told, and what stays a tab's work, stands in
`master/instructions.md`, with a table of where to look for what: keep that true
when a state file or a log moves.

## Its hands

"Tell D to run the tests" becomes a call of `mcp__hands__tell`. Beside it are `stop`,
`start` (a new tab), `adopt` and `detach` (by `agent-spawn`), and `tab` (park, unpark,
snooze, unsnooze, settle, close, sleep, wake, pin, unpin, keep, unkeep). Nothing judges
what he typed: he gave it to an agent, and what it should do with a message of his stands
in `master/instructions.md`. His gateway does the act, once and to that very tab, and sees to
who calls and in whose name a message goes:

| Who | What |
|---|---|
| `master.sh prompt` (UserPromptSubmit) | reports the prompt. The gateway looks whether HE typed it, and keeps it for this turn |
| `master.sh report` (Stop, StopFailure, SessionStart, SessionEnd, and PreCompact with his voice) | ends that |
| `master.sh permit` (PreToolUse of the hands, and of a shell command that does more than look) | asks for this one call, by the hash of its input. No yes, no call |
| `master.sh shim` (`master/mcp.json`) | the MCP server: hands the call to the gateway and its answer back |

The code they run is the gateway's own, `hook.ts` and `shim.ts` in
`~/code/projects/mobile/gateway/src/master` (`HANDS` in master.sh, `$MASTER_HANDS`
in a test), and they talk to it over a unix socket of his own user.

What protects it:

- A message goes as from him only where its text is, word for word, a piece of what he
  typed in that turn. Everything else goes too, marked as from his master tab: what the
  model wrote itself, and all of a turn that he did not type (a subagent that reports
  back). "As Mack" is worth a yes to a permission, and the master reads what other
  agents write. `prompt` runs the gateway's look BEFORE agent-tab-indicator.sh, in
  one command, because that script removes the marks (`@agent_inbound`,
  `@agent_keyed`) the look needs, and hooks of one event run side by side.
- A subagent's call is refused by `permit` itself, and again by the gateway. Its main
  agent may act in any turn but one that he spoke, which has tools of its own.
- The tab holds no key. A call that gets round the hook has no permit, and the
  gateway refuses it.
- Only he gets words in. tmux-mcp refuses `message_agent` and `send_keys` to this
  tab for everyone but him, and `crossSessionInbound: refuse` in
  `master/settings.json` does the same for another Claude session's SendMessage
  (`isolatePeerMachines` and `disableRemoteControl` beside it: nothing from
  another machine or through claude.ai).
- The gateway, its files or bun missing: his prompt goes through, and
  `permit` refuses each call, whatever it was that failed. A
  hook's exit 2 would also take a prompt away or keep a turn from ending, so
  the other two always end in 0.
- He waits for the gateway half a second at most per prompt, then what he typed is
  not known there, and goes marked. A call's permit has two seconds. After a restart
  of the gateway calls are refused until a hook has told it of this conversation.

A question about a tab ("get me a status from D") is the master's own to look up,
never passed on, and what an agent answers to what was passed on stays in its tab.

## His voice

What he says in a call with all his agents, on his phone or this Mac, is answered by
this tab too, in the one conversation (`VOICE` in master.sh, 1). When it is busy,
away or too slow, a claude process without a window answers, as before there was a
tab, and the tab hears of it with its next request; the gateway's log says for each
who answered. The gateway puts each request in as a
channel event, `<channel … from="mack-voice">` (tmux-mcp's `message_agent` with
his grant and `direct_only`; nobody else can send one here). A paste would join a
draft of his. `master.sh prompt` reports it like any prompt, and the gateway knows
its own request again. The tab answers with a second set of tools, `mcp__kite__*`
(`shim.ts kite`), which go through the same `permit`.

What `VOICE=1` changes at the launch:

- `--channels=plugin:tmux-channel@tmux-mcp`, and no `--strict-mcp-config`, with
  which claude takes no channel. `master/voice-mcp.json` has the server `kite`.
- `master/voice-settings.json` on top of the settings: that plugin beside
  `harness-guards`, no claude.ai connectors, no artifacts, the tools of `kite`, and
  compaction at about 60k tokens, because a small conversation answers faster.
- The system prompt is `master/instructions.md`, `master/voice.md` and what the
  gateway's `voice-rules.ts` prints. When it fails or takes over 2 s (`log` says
  so), the last it printed (`voice-rules` in the state folder); with none, that
  start is one without his voice.

What comes in without the strict flag, seen in a real launch on 2.1.358 (`/mcp`
and `/context all`): the channel and `kite`, nothing more. `--setting-sources ""`
keeps out his own MCP servers, a `.mcp.json` in the folder and his plugins. Two
servers of claude's own are there either way, `easel` and `computer-use`; both are
denied, and a tool nobody has thought of meets the hook.

To turn it off: `{"orchestrator":{"tab":false}}` in `~/.config/mobile-gateway/config.json`
(beside what is there), and the next request goes to the process without a window. No
restart. The tab itself stays as it is; for that, `VOICE="${MASTER_VOICE:-0}"`, apply,
and make the window anew (`tmux kill-session -t =master`, then ⌥W ⌥W): /exit is not
enough, the loop around claude has read the old value.

## Tests

`tests/test_master.py`: the real config on a private server, real keys, a fake
`claude`. What only a real claude can show (its tools, refusals, resume, a call
of its hands, the same from a subagent, a spoken request by the channel with a
draft in the box) was checked by hand on 2.1.358.
