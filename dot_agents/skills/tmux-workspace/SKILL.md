---
name: tmux-workspace
description: How Mack's tmux workspace is organized (spaces, homes, shells, agents, the letters agents and shells share, the sidebar, parking/stash, NEEDS YOU) and how to find and reach any pane in it. Load whenever the user says things like "agent D", "shell E", "tell S to…", "ask the sidebar agent", "shell 2 in cua-notch", "the home shell", "space 3", "⌘3/⌥W e", "park it", "unpark", "it's in needs-you", "the sidebar", "D's kids", "the child tab", or asks you to message, check on, find, or read another agent, tab, or pane, or to say which key to press.
---

# Mack's tmux workspace

One tmux server (the default socket) holds everything. Mack sees it through
WezTerm: the tmux client on the left, the **sidebar** on the right. They think in
**spaces**, **shells** and **agents**, not in tmux sessions and windows. This
skill maps their words to panes, and says how to reach a pane without asking them
or another agent.

Authoritative docs (chezmoi source, read before changing behaviour):
`~/.local/share/chezmoi/dot_config/tmux/docs/` (`spaces.md`, `agent-roster.md`,
`nav.md`, `agent-tab-indicator.md`, `kill-guard.md`, `agent-pause.md`), keys in
`dot_config/tmux/spaces.conf` (the `── keys ──` section) and `tmux.conf.tmpl`.

## Mack's own words

<!-- The user will dictate their mental model here. -->

Questions they can answer out loud to fill this in:

1. What is a space to you: a project, a context, a day of work? When do you
   open a new one instead of working in main?
2. What are your shells for (dev servers, git, scratch, nvim)? May an agent
   run commands in one of your shells, or only in its own?
3. When you say "agent D" or "tell S to…", what do you expect: a message in
   its prompt, a summary of what it's doing, or that I hand it the task?
4. What does parking mean to you ("later", "done but keep", "don't touch")?
   Should an agent ever park, close or move a tab on its own?
5. When should one agent message another instead of asking you, and is there
   anyone who must never be interrupted?

## The model

```
tmux server (default socket)
├── space  = a tmux session WITHOUT @space_hidden        "space 3", "cua-notch", ⌘3
│   ├── home    = window @space_home=1 (lowest); the space "home", "the home shell", ⌘3
│   │            itself (dashboard pane on top, the home shell pane below; no letter)
│   ├── shells  = every other window WITHOUT @agent_state "shell E" (⌥W e), cua-notch:2
│   └── agents  = windows WITH @agent_state               "agent D" (⌥W d)
└── hidden sessions (@space_hidden=1): agents stash scratch btop-popup pending master
    (no number, no home, never shown as spaces; `stash` holds parked tabs,
     `agents` holds the pty MCP helper shells)
```

- **Space**: a tmux session, numbered by the session option `@space_index`
  (`main` is always 1, the rest follow the registry order) and reached with
  ⌘N. Coloured by `@space_color`. Usually a project folder (`session_path`);
  `main` is `~`. A space lasts until it is deliberately closed (prefix Q).
  Closing all its tabs never closes it, because its home cannot be closed.
  The registry (`~/.local/state/tmux-spaces/spaces.tsv`) recreates spaces
  after a restart.
- **Home**: every space has exactly one, its lowest window, named `home`.
  A space IS its home: ⌘N lands there (never on the last-active window;
  ⌘N for the space you are in goes home), and so does a click on the
  space's chip in the status line, its header in the sidebar or its row in
  the sidebar's dock. It holds a 9-row dashboard pane on top (name, branch,
  agents with their letters; never focused) and the home shell pane below
  (`@space_home_pane`). It has no letter, no shell tab and no sidebar row of
  its own (the space stands for it). It cannot be closed by hand and
  respawns if its shell exits.
- **Shell**: any other window of a space without `@agent_state`. Each has a
  **letter** from the agents' pool (below), and Mack names shells by it:
  "shell E" is the shell whose `@agent_key` is `e`, reached with ⌥W e.
  For addressing there is also the ordinal form `<space>:<N>`: shells
  numbered per space, 1-based, in `window_index` order among shells only,
  home = 1, so `cua-notch:2` = "shell 2 of cua-notch". tmux-mcp reads it
  the same way. **For the tmux CLI it is NOT the target `cua-notch:2`**,
  which is window index 2 and may be an agent. Resolve it with the recipes
  below before you hand it to `tmux`.
- **Agent**: a window with a non-empty `@agent_state` (`idle`, `running`
  (Mack says "working"), `needs-input`, `failed`, `done`). Claude, Codex and
  OpenCode tabs are agents from birth; `@agent_kind` =
  `claude`/`codex`/`opencode`, `@agent_summary` = the title the sidebar shows
  (`project/Title`). A shell where someone starts claude, codex or opencode
  becomes an agent.
  - **Ordinal**: position among the agents of ONE space, by
    `window_index`. It shifts when tabs open or close and no key uses it
    (⌘N is the space key, not "agent N"). Name and reach agents by their
    letter (⌥W).
- **Letter** (`@agent_key`): ONE pool for agents and shells, GLOBAL across
  spaces, and kept for the window's life: a shell where claude starts keeps
  its letter as an agent, and an agent that exits back to a shell keeps it.
  The alphabet is handed out home row first: `a s d f g h j k l q w e r t y
  u i o p z x c v b n m`, in display order (spaces in ⌘N order; in each,
  its agents by window index, then its shells). Past the 26 single letters
  come the 26 **overflow keys** `;a ;s ;d … ;m` (same order; `@agent_key`
  holds the two characters `;a`; reached with ⌥W `;` a; Mack says "agent
  ;A" or "semicolon A"). Every single is handed out before any overflow
  key, and an overflow holder keeps its key for life even when a single
  frees up. Every agent (not parked, not in a hidden session) and every
  non-home shell of a space gets one; homes never, parked windows never,
  and past 52 there are none. Parking
  frees the letter: an unparked window gets it back only if nobody took it.
  Closing frees it at once. The sidebar and menu assign letters, so a
  brand-new window can be letterless for a moment (`·` on its status-line
  tab). Always lowercase in tmux (`;a`, never `;A`). "Agent D" = `@agent_key` `d` with
  `@agent_state` set; "shell E" = `@agent_key` `e`, no `@agent_state`, not
  a home. tmux-mcp and the agent recipes trust `@agent_key` as an AGENT's
  only while `@agent_state` is set, so tmux-mcp's pane `"e"` never finds a
  shell: use recipe **letter**.
- **Pinned agent**: an agent with `@agent_pinned` set (a pin timestamp). The
  sidebar lists it in its PINNED section (between NEEDS YOU and AGENTS, in
  pin order, in both scopes) instead of its space group, and it keeps its
  letter. `@pin_key` (1-9, gap-free, pin order) is its ⌥W digit; trust it only
  while `@agent_pinned` is set. Pins survive a restore (the sidebar keeps
  `~/.local/state/agent-ui/pins.json` by session id) and parking.
- **Asleep agent**: an agent tab whose process was ended to free memory
  (`agent-sleep.sh`: the timer sleeps tabs idle 2h+, or Mack presses ⌥W `,`).
  The window option `@agent_asleep` = `<epoch> <kind> <sid>` says so. It is
  still an agent: its tab, position, letter, pin, kept mark, title and every
  `@agent_*` option stay, `@agent_state` stays `idle`, and agent-status
  reports it as idle (plus `asleep`, safe to close). Its pane shows a dimmed
  snapshot of its last screen with "Space Space to wake"; waking (Space
  Space or Enter in it, ⌥W `,`, `agent-sleep.sh wake @W`) resumes the same
  conversation in place. The only mark is a small `󰒲` on its sidebar row and
  tab. Closing, settling or parking it keeps the conversation (⌘Z resumes
  it). `message_agent` to an asleep agent wakes it first (its viewer is
  signalled; nothing is typed into it), then delivers. Never sleep or wake
  another agent's tab unless Mack asks: it is his memory budget and his tab.
  Most harnesses can be asleep (claude, abby, codex, grok, copilot, agy:
  the marker's `<kind>` says which; one whose idle, draft or on-screen
  session cannot be read is simply never slept, which today means opencode
  never is). Families: a child sleeps once its job is
  over (its spawn final and done), a parent only while none of its
  children is busy; an idle, done or sleeping child never holds it. Kids of
  a sleeping parent stay its kids (it is not "gone", nothing is orphaned),
  and a sleeping child stays listed (`agent-spawn list` shows `asleep`):
  `wait` and `result` read it without waking it, `send` and its finish
  notices wake whoever they reach, `cancel` leaves it asleep and
  `cancel --close` closes it (⌘Z-able).
- **The master** ("the master agent", "ask the master"): Mack's one permanent
  agent that answers questions about all the others (`@agent_master` 1, alone
  in the hidden session `master`; `docs/master.md`). Read-only, and it never
  asks for him: no letter, no NEEDS YOU, in no list or count but its own
  sidebar row right above PARKED. ⌥W ⌥W goes there and back. Don't message,
  close, park or sleep it.
- **Tab / window / pane**: Mack's "tab" is a tmux window. A pane is a split
  inside one. "Window" may also mean a macOS/WezTerm window, so ask yourself
  which they mean.
- **Global vs per-space**: letters (agents' and shells'), NEEDS YOU, the
  parked stash, back/forward history and the sidebar's spaces list are
  global. Agent ordinals, shell ordinals (`<space>:<N>`) and home are
  per space.

## The sidebar (agent-ui)

A WezTerm split on the right (⌘B toggles it). While it is open it is the
whole UI and the tmux status line is off. Top to bottom:

- a usage panel (meters), with a red `prefix` / peach `⌥W jump` tab while a
  key table is armed; toasts (`notify.sh`) appear as stacked cards over the
  top of the sidebar, newest lowest, until they expire or are clicked;
- **NEEDS YOU**: agents in `failed` > `needs-input` > `done` (finished and
  not seen yet), oldest first, the order `agent-jump.sh list` prints. Each
  card starts with the agent's letter badge;
- **AGENTS**, grouped by space (scope "all spaces"), or only the current
  space ("this space", ⌥V toggles). A space's header IS its home: a click
  goes home, and while Mack is on home the header is lifted (lavender tint,
  lavender right edge). Under it each agent is a two-line tile with its
  letter badge; a working agent's second line is a live activity blurb
  (`› Running cargo test`, `› Editing layout.rs`, read from its transcript),
  after it finishes the start of its reply. Under the letter, on that
  second line, a 3-cell logo shows the agent's HARNESS (Claude orange,
  Codex white, Grok grey, OpenCode teal, abby red, robot = unknown), drawn
  from the AgentMarks font (`dot_config/wezterm/agent-marks/README.md`);
  the harness is `@agent_harness` (e.g. `abby`) else `@agent_kind`. Then the space's non-home
  shells, one row each: letter cap, a faint terminal glyph (nf-fa-terminal,
  U+F120), the folder (at a prompt) or the running command; Mack's own
  shell lifted like his own agent card. With little room, 2+ shells fold
  into one line of pills. In all-spaces scope a space with only shells
  still gets a group;
- the dock, **SPACES**: one row per space in ⌘N order (`N name`, its agent
  counts; a click lands on its home), the current one a solid chip in its
  colour (red while the prefix is armed);
- **PARKED** and its count (the stash; a click opens the unpark picker), with
  up to 3 parked tabs listed when there is room.

**Width modes**: `full` (the remembered width, ~34 cols, the layout above),
`compact` (14 cols: per row a letter cap coloured by state, a status glyph,
the short name) and `rail` (4 cols: letter caps only). The mode follows
the tmux window Mack is on: compact by itself while any pane of that window
has the pane option `@pdfpane` (pdfpane.nvim's PDF split) or
`@sidebar_compact` (other wide viewers opt in with `@sidebar_compact 1` on
their pane, then `notifyutil -p com.mackhaymond.tmux.focus`, else the
sidebar notices only at its 5 s fallback), else full. The window option `@sidebar_mode_pin`
(`full|compact|rail`) overrides that; **⌘⇧B** steps the window full →
compact → rail → full and pins it, dropping the pin when the step lands
back on what auto would pick (it pins even with no sidebar open: the pin
shows at the next ⌘B). agent-ui sets the strip's user var
`agent_strip_mode` (every change applies at once, with no settle: a window
hop, ⌘⇧B, a PDF opening or closing), and wezterm.lua's `user-var-changed` handler resizes the split
(in-process `AdjustPaneSize` when the strip's tab is the one on screen,
else `wezterm cli adjust-pane-size`; both assume the strip is the tab's
top-level split beside the tmux pane, as ⌘B makes it). `~/.local/state/agent-ui-strip-cols` only ever holds a FULL
width, written at ⌘B's close. A window's pin: `tmux show -wv -t <window> @sidebar_mode_pin`
(empty = auto); don't set it for Mack unless asked.

A right-click on an agent row parks it. "It's in needs-you" means
`@agent_state` is `needs-input`, `failed` or `done` and the window is in a
visible space.

**Parked / stashed**: the window was moved into the hidden `stash` session
(`@stash_origin` remembers its space). A parked Claude agent is SIGTERMed
and resumed with `claude --resume` on unpark, so its process is gone while
parked. It has no letter, isn't messageable, and isn't listed by
`list_panes` unless `include_hidden`. Never "fix" a parked tab yourself.

## What Mack says → what it means → how to resolve it

| They say | Means | Resolve |
|---|---|---|
| "agent D", "D", "tell D…" | the agent whose `@agent_key` is `d`, in any space (a bare "D" may be a shell's letter: recipe **letter** says which) | tmux MCP pane `"d"` (or `tmux://d/<handle>`); CLI: recipe **letter** |
| "agent ;A", "semicolon A", ";a" | the window whose `@agent_key` is the overflow key `;a` (an agent or a shell, as for a letter) | tmux MCP pane `";a"` (or `tmux://;a/<handle>`; agents only); CLI: recipe **letter** with `L=';a'` |
| "shell E", "E" (a shell) | the non-home shell whose `@agent_key` is `e`, no `@agent_state`, in any space | recipe **letter**, then tmux MCP by its pane id (`"%131"`); tmux-mcp's `"e"` finds agents only |
| "the sidebar agent", "the tmux-mcp agent" | an agent by its title/topic | `list_panes` filter, or grep `@agent_summary` in recipe **map** |
| "agent 3" | 3rd agent of the space Mack is looking at (no key does this any more; ask for the letter if unsure) | recipe **where is Mack**, then **ordinal**; then address it by its letter |
| "space 3", "⌘3" | session with `@space_index` 3 | recipe **space** |
| "the cua-notch space" | session named `cua-notch` | `list_panes` filter `cua-notch`; CLI: `tmux has-session -t '=cua-notch'` |
| "the home shell", "home", "⌘3" (as a place) | home window of that space (their current one if unsaid); the shell pane, not the dashboard | tmux MCP pane `"cua-notch:1"`; CLI: recipe **shell N** with N=1 |
| "shell 2 in cua-notch", `cua-notch:2` | 2nd non-agent window of cua-notch, home being the 1st (the ordinal form; Mack usually says the letter) | tmux MCP pane `"cua-notch:2"` (`tmux://cua-notch:2/<handle>`); CLI: recipe **shell N** |
| "my shell", "the shell I'm in" | the window their client shows, if it's a shell | recipe **where is Mack** |
| "it's in needs-you", "it's waiting on me" | state `needs-input`/`failed`/`done` | `agent-jump.sh list` |
| "park it", "stash it" | prefix H on that tab (or right-click it in the sidebar) | they do it. When Mack tells YOU to settle, park or snooze your own tab: `agent-tab settle\|park\|snooze "<when>" --said "<his words>"`, nothing else |
| "unpark", "bring it back" | prefix h (picker), or the sidebar's PARKED section | `stash.sh list` shows what's parked |
| "it's asleep", "D is sleeping", the 󰒲 on a row | its agent process was ended to save memory; the tab is still agent D (`@agent_asleep` set, state `idle`) | `tmux show -wqv -t <win> @agent_asleep`; `agent-sleep.sh list` lists them all |
| "sleep it", "put D to sleep" | ⌥W `,` on that tab | when he asks you to: `agent-sleep.sh sleep @W --force-idle` (exit 3 = refused, the reason on stdout) |
| "wake D", "wake it up" | Space Space in its pane, or ⌥W `,` on it | when he asks you to: `agent-sleep.sh wake @W --wait` |
| "close the space" | prefix Q (y/n; every tab goes through closed-tabs, ⌘Z reopens) | never main, never hidden ones |
| "this space" / "all spaces" (sidebar) | the scope, ⌥V | `tmux show -gv @strip_scope` |
| "the menu" | the agent menu: prefix q | |
| "child", "kid", "D's kids", "the ↳ tabs", "subagent tab" | an external subagent: an agent tab another agent started with `agent-spawn` (any harness). Its window has `@agent_child` = its IMMEDIATE parent's window id (`@agent_parent` is the raw link), `@agent_spawn_id`, `@agent_spawn_task` (its title). It has NO letter and no tab in the tab bar (the parent's tab shows `↳3`); the sidebar folds a family into the parent card's chip `↳ 3 · 2 working`. Mack reaches one by clicking that chip (a row per child), in the prefix q / ⌥W menu (nested under the parent; arrows + Enter), or from the parent's NEEDS YOU card (a child's prompt shows there, titled with the parent). Never NEEDS YOU of its own. `↳ (parent gone)` = an orphan (`@agent_kid_orphan`) | recipe **children of agent D**; tmux MCP `list_panes` nests them under the parent (`- ↳ @handle — codex · running · <task> · s-… · main:4.1`; no `[k]`, children have no key), and a parent's own `list_subagents` lists its children. Address one by its pane id (`"%214"`), never a letter. Spawning one: the `agent-spawn` skill |
| "the dashboard" | the top pane of a home window | |

## Recipes (read-only; tested on the live server 2026-10-16, the shell-letter forms of **map** and **letter** written 2026-10-19 from the config, not yet run live)

Your shell is INSIDE tmux and `$TMUX` points at the real server, so a plain
`tmux` reads it. In zsh, always quote exact-match targets: `-t '=main'`
(a bare `=main` is zsh path expansion and aborts the line).

**map**: every space, shell and agent, with shell ordinals (`shN`, home =
1), agent ordinals (`cmdN`) and letters (agents' and shells'; a home shows
`-` even if a stale key sits on it):

```sh
tmux list-windows -a -F '#{?#{@space_hidden},-,#{@space_index}}	#{session_name}	#{window_index}	#{window_id}	#{pane_id}	#{?#{@agent_state},agent,shell}	#{?#{@space_home},home,}	#{@agent_key}	#{@agent_state}	#{@agent_summary}' |
awk -F'\t' '$1!="-" { if ($2!=s) {s=$2; a=0; h=0}
  o = ($6=="agent") ? "cmd" (++a) : "sh" (++h)
  printf "space %s %-10s %-5s win %s %s pane %s  %-6s %s %-11s %s\n", $1, $2, o, $3, $4, $5, ($6=="agent"?"agent":($7=="home"?"home":"shell")), ($7=="home" || $8=="" ? "-" : $8), $9, $10 }'
```
```
space 4 cua-notch  sh1   win 1 @34 pane %35  home   -
space 4 cua-notch  cmd1  win 2 @121 pane %122  agent  f idle        cua-notch/Pause-resume agent
space 4 cua-notch  sh2   win 3 @130 pane %131  shell  g
space 1 main       cmd3  win 4 @4 pane %5  agent  d running     tmux/Tmux Agent Sidebar
space 3 schedule   cmd1  win 2 @9 pane %10  agent  k idle        math_econ_sched/P0a multi-user execution
```

**letter**: which pane is agent D, or shell E? (field 6 says which kind;
homes and hidden sessions never match)

```sh
L=d; tmux list-windows -a -F '#{@space_hidden}|#{@agent_key}|#{session_name}:#{window_index}|#{window_id}|#{pane_id}|#{?#{@space_home},home,#{?#{@agent_state},agent,shell}}|#{@agent_state}|#{@agent_summary}' |
  awk -F'|' -v l="$L" '$1=="" && $2==l && $6!="home"'
# L=d → |d|main:4|@4|%5|agent|running|tmux/Tmux Agent Sidebar   (agent D, pane %5)
# L=g → |g|cua-notch:3|@130|%131|shell||                        (shell G, pane %131)
```

For "agent D" only, add `&& $6=="agent"`; for "shell E", `&& $6=="shell"`.
An overflow key works the same, quoted for the shell: `L=';a'`.

**shell N**: shell N of space S by ordinal (home = 1; prints nothing if there is no such shell):

```sh
S=cua-notch N=1; tmux list-windows -t "=$S" -F '#{window_index} #{window_id} #{pane_id} #{?#{@agent_state},a,s} #{window_name}' |
  awk -v n="$N" '$4=="s" && ++k==n'
# → 1 @34 %35 s home       (%35 is the home SHELL pane; the dashboard is %145, pane 1)
```

**ordinal**: agent N of space S: same as **shell N**, with `$4=="a"`.

**children of agent D** (its external subagents, grandchildren indented;
fields: parent window, window, pane, harness, state, spawn id, result
`ready`/`read`, task; prints nothing when it has none):

```sh
L=d; W=$(tmux list-windows -a -F '#{@space_hidden}|#{@agent_key}|#{window_id}|#{@agent_state}' | awk -F'|' -v l="$L" '$1=="" && $2==l && $4!="" {print $3; exit}')
tmux list-windows -a -F '#{@agent_child}|#{window_id}|#{pane_id}|#{@agent_harness}#{?#{@agent_harness},,#{@agent_kind}}|#{@agent_state}|#{@agent_spawn_id}|#{@agent_spawn_result}|#{@agent_spawn_task}' |
  awk -F'|' -v w="$W" '{p[NR]=$1; id[NR]=$2; r[NR]=$0} END {for (i=1;i<=NR;i++) if (p[i]==w) {print "↳ " r[i]; for (j=1;j<=NR;j++) if (p[j]==id[i]) print "  ↳ " r[j]}}'
# → ↳ @16|@97|%214|codex|running|s-mf3k2a7x||Review parser diff
```

The parent's own counts: `#{@agent_kids}` / `#{@agent_kids_sub}` (`"<total> <busy>"`).
The durable record of every spawn, tab open or closed: `agent-spawn list
--all` (registry `~/.local/state/agent-spawn/<id>/`).

**space**: space N → session: `tmux list-sessions -F '#{@space_index} #{session_name} #{session_path}' | awk -v n=3 '$1==n'`
→ `3 schedule /Users/mackhaymond/math_econ_sched`

**where is Mack** (the client's space and tab; `table` is `prefix`/`jump`/`jump2` while a key is half-typed):

```sh
tmux list-clients -F '#{client_name} space=#{@space_index} #{session_name}:#{window_index} #{window_id} key=#{@agent_key} table=#{client_key_table}'
# → /dev/ttys000 space=1 main:7 @0 key=j table=root
```

**where am I**: Claude Code and Codex: `mcp__tmux__whoami`; OpenCode:
`tmux_whoami`. Without the MCP:
`tmux display -p -t "$TMUX_PANE" '#{session_name} space=#{@space_index} #{window_index} key=#{@agent_key}'`.
If that says session `agents`, you are in a pty MCP helper shell, not your own
tab: use whoami.

**needs you**: `~/.config/tmux/scripts/agent-jump.sh list`
(`win_id session index state since label`, best first; empty = nothing).
**parked**: `~/.config/tmux/scripts/stash.sh list`.
Hidden-ness of a session: `tmux display -p -t '=stash' '#{@space_hidden}'`
(`show -v @space_hidden` errors when it is unset).

## Reaching a peer

1. **tmux MCP first; it speaks Mack's vocabulary** (Claude Code and Codex
   have `mcp__tmux__*`; OpenCode's orchestrator has `tmux_*`). Its
   resources and pane references use the sidebar's names:
   - `tmux://d/<handle>`: agent D (the letter, global; `list_panes` prints
     `[d] @handle`). A bare `"d"` (either case) also works as a pane
     reference. Mack can `@`-mention `@tmux:tmux://d/tmux-agent-sidebar`.
   - `tmux://cua-notch:2/<handle>`: shell 2 of cua-notch. As a pane
     reference, `"cua-notch:2"` means the shell ordinal in a space (home =
     1). Only when that space has no shell N does it fall back to tmux's
     window index 2, which may be an agent, so check the answer's `at`
     location. Mack names shells by letter ("shell E"), which tmux-mcp
     does not resolve (its letters are agents' only): find the shell with
     recipe **letter** and pass its pane id (`"%131"`).
   - `tmux://main/<handle>`: an agent without a letter yet.
     `tmux://stash:3/<handle>`: a hidden session, by window index.
   - Also accepted: a handle, `main:4.1` (the exact tmux location, pane
     included), or `%5`. A bare number is a window index and is ambiguous
     across spaces, so avoid it.
   - A lettered URI whose handle is gone does NOT fall back to the letter,
     because letters are reused. When a reference fails, run `list_panes`
     again.

   Then `list_panes` (`agents_only`, `filter`, `include_hidden` for stash),
   `read_pane` (its recent conversation turns), and `message_agent`
   (attributed `[message from @you]`, refused for non-agent panes; a mid-turn
   agent takes it at its next tool call). A Claude or abby tab launched with
   the tmux channel gets it directly as a `<channel source="inbox">` event and
   the result says `via channel`; an idle Codex gets it through `codex queue`
   (`via codex queue`; a fresh /new thread `via codex queue table`) and a
   busy one through its codex-inbox hook (`via codex hook`, at its next
   tool call or as its turn ends), an OpenCode tab through its tmux-inbox plugin
   (`via opencode inbox`) and a Copilot tab with extensions on through its
   tmux-inbox extension (`via copilot inbox`), and an agy tab through its
   language server (`via agy rpc`), a draft in its box staying; every
   other case gets a bracketed paste into its prompt.
2. **No tmux MCP tools** (a client without it configured, an OpenCode
   subagent, or the tools failed to load): call the same server from the
   shell with the bundled helper. The token is read from
   `~/.local/state/tmux-mcp/token` and never goes on the command line:
   ```sh
   H=~/.agents/skills/tmux-workspace/scripts/tmux-mcp-call.py
   python3 $H list_panes '{"agents_only": true, "filter": "cua-notch"}'
   python3 $H read_pane '{"pane": "d"}'
   python3 $H message_agent '{"pane": "d", "message": "…"}'
   ```
   It needs localhost network and file access. If a sandbox refuses, ask
   for escalation. Server down: `launchctl kickstart -k gui/$(id -u)/com.mackhaymond.tmux-mcp`.
3. **Read-only tmux** always works for looking: the recipes above, and
   `tmux capture-pane -p -J -S -40 -t %5` for a screen tail.
4. **Never type into an agent's pane** with `send-keys`/`send_keys` as a
   substitute for `message_agent`. In particular, never type into a busy one
   (`running`) or one in `needs-input`, where a keystroke answers its
   permission dialog. In a shell, type only when Mack asked for it and the
   pane is at a prompt (`#{pane_current_command}` is zsh/bash).
5. Say who you are and what you need in one message, and don't poll. Use
   `wait_ms` if you need the reply.

**Waiting for a peer.** To be told when agent D is done, or to get an answer
from it, don't message and hope, and don't poll: the tmux MCP's `wake_me` with
`{"kind": "agent", "pane": "d"}` (it finishes) or `{"kind": "ask", "pane": "d",
"ask": "…"}` (it gets the question and answers it with `wake_done`), then end
your turn. `wakes` lists what you wait for and what you owe. A wait that only
Mack or an outside event can end (kinds `pty`, `signal`) gets `"standby": true`:
the tab then reads finished, not working. In a script:
`agent-wake`.

## How Mack drives it (tell them which key to press)

Prefix is **⌃S**. ⌘ chords come from WezTerm.

**The full, authoritative list is `~/.config/tmux/keys.tsv`**, the catalog
behind Mack's key help (**prefix ?**, `agent-ui keys`; the sidebar's PARKED
line shows `⌃S ? keys`). This table is a summary. When you are unsure of a
key, grep keys.tsv: `agent-ui keys --once 100x40 --query '<words>'` renders
what Mack would see. **If you add, move, re-purpose or remove any key** (a
tmux binding, a WezTerm chord, a Karabiner rule, an agent-ui menu key),
edit its keys.tsv row (chezmoi source `dot_config/tmux/keys.tsv`) in the
same change, and this table too if the key appears here. Then run
`python -m pytest tests/test_keys_catalog.py` in `dot_config/tmux`. It
catches tmux drift; WezTerm, Karabiner and menu keys have no check.

| Key | Does |
|---|---|
| ⌘1-9 | space N's home (by `@space_index`); in the space you're in, back home. Agents and shells have no number key: ⌥W + letter |
| ⌃1-9 | nothing of tmux's: they reach the program in the tab |
| ⌥1-9 | nothing of tmux's: they reach the program in the tab (all nav goes through ⌥W) |
| prefix t | pin / unpin this tab (agents only); a middle-click on a sidebar card does the same |
| ⌥L / ⌥H | next / previous of the same kind (agent→agent, shell→shell), wrapping |
| ⌥\` | agent ↔ last-visited shell of this space |
| ⌥W then a letter | jump to that agent or shell, any space; never a home (Esc cancels; a miss says "jump: nothing on x") |
| ⌥W then `;` then a letter | the same for an overflow key `;a` (past the 26 letters; key table `jump2`, the sidebar's `⌥W ; jump`); ⌥W ; Shift+letter its diff |
| ⌥W then 1-9 | jump to the Nth pinned agent (`@pin_key`, the sidebar's PINNED section, any space; a miss says "no pin N") |
| ⌥W then Shift+letter | that agent's uncommitted diff in a popup, only the files IT edited (`agent-ui diff @W`); you stay put; Esc / q close it; nothing dirty says "d: no uncommitted changes", a shell or nobody "diff: no agent on x" |
| ⌥S | next tab that needs you (CuaNotch owns it; prefix d is tmux's) |
| ⌥X / ⌥C | back / forward through visited tabs (prefix D undoes a whole run of ⌥S jumps) |
| double-tap hyper or right ⇧ | flip to the previous tab in ANY space (agent, shell or home), again to come back; skips closed/parked tabs (`@double_tap_target global`; `window` = last-window in this space) |
| ⌥N | new space (folder picker; reuses a space already on that folder). ⏎ opens, never creates; ^N creates from the query: a name → ~/code/projects/NAME (git init), a path (`cs35l/x` is under ~/code/projects; parent must exist) → that folder, an explicit git URL or `gh:owner/repo` → clone (a bare a/b is a path, never a clone); ⌥⏎ → ~/code/projects/<slug of the text>, even a sentence. A sentence ("make me a todo app"; ⏎ or ^N) → a claude in a popup holding the next space number (a "pending space", window in hidden session `pending`; ⌥N inside hides it, ⌘N on that number / its ⌥W letter / pin / NEEDS YOU reopen it; it ends with `space.sh adopt-pending @W DIR`). The header says what ⏎ / ^N / ⌥⏎ will do |
| ⌥M | move this tab to another space |
| ⌥V | sidebar scope: this space ↔ all spaces |
| ⌘B | sidebar on/off |
| ⌘⇧B | sidebar width for this window: full → compact → rail (pins it; back at auto drops the pin) |
| prefix q | agent menu (lists agents only; letters jump, a shell's too; Tab filters; Space then y allow / n deny on a permission prompt, s park / x close / p pin / d diff / v preview) |
| prefix H / prefix h | park this tab / unpark (picker) |
| ⌥W ⌥W | the master agent, from anywhere; again: back to where he was (a click on its sidebar row only goes there) |
| ⌥W then `,` | sleep this agent tab (its process ends, the tab stays, 󰒲 on it); on a sleeping tab, wake it. A refusal is a toast. Space Space (or ⏎) in a sleeping tab's pane wakes it too |
| prefix v | select a range of tabs (h/l extend, H or ⏎ park, m move, x close, ⇧Y confirms, any other key cancels (homes skipped, ⌘Z reopens), Esc) |
| prefix Q | close this space (y/n; never main) |
| prefix O | review old agents: a popup walks every agent idle 8h+ (not pinned, not kept), one per screen, space by space: c close / p park / s snooze / k keep (`@review_kept`, until it works again) / v go; emptying a space offers to close it (docs/review.md) |
| ⌘T / ⌘R | new shell tab / new agent tab (prefix c / prefix k) in THIS space, in the current tab's folder. The agent is claude unless `tmux set -g @agent_default codex` (or another harness id) names a different default; the same default drives ⌘⇧R, ⌘⌥R, desk tabs and the launcher's preselect |
| ⌘⇧T / ⌘⇧R | picker: which space gets a new shell / default-agent tab (at its end, in that space's root folder; prefix C-t / prefix K). Type a folder to open or reuse a space for it; ^N creates (as ⌥N's) and the tab opens in the new folder's space |
| ⌘E / ⌘⇧E | the agent launcher popup (`agent-ui launch`; every launch goes through `scripts/agent-launch.sh`): one row per INSTALLED coding agent (logo, name, command, then its letter as a solid key-cap at the row's right end), claude first and preselected, so ⌘E ⏎ = claude (as ⌘R; ⌘E ⌘E no longer works: tmux drops ⌘E inside a popup). A letter picks that agent at once: `c` claude, `a` abby, `x` codex, `o` opencode, `g` grok, `y` agy (Antigravity; the Gemini CLI is gone), `u` cursor-agent, `p` copilot, `d` aider. ⌘E: a new tab beside this one, in its folder (`go`). ⌘⇧E: the launcher closes and ⌘⇧R's own space picker opens for that agent (`pick`: the spaces, a typed folder, ^N; the tab lands at that space's end). ↑↓ move; Esc / q close. An agent gone since the last refresh says "launch: <name> not installed". cursor-agent / aider have no hooks: their tab is a shell row (with the agent's `@agent_harness`), not an agent; cursor-agent's row shows its logo in place of the ❯, aider's (no logo) keeps the ❯ |
| ⌘⌥R | replace this tab with a default-agent tab (claude unless `@agent_default` says otherwise) (prefix C-k; on home it adds one) |
| ⌘W / ⌘Z | close tab (refused on home) / reopen the last closed tab, agent resumed |
| prefix P | pause every working agent before closing the laptop; again to resume that set |
| prefix C-s | save the layout now (resurrect) |
| prefix ? | key help: every key, type to filter (a click on the sidebar's `⌃S ? keys` does the same) |

## Do not

- Close, kill, park, move or rename windows, sessions or spaces you don't
  own. That covers `kill-window`, `kill-session`, `rename-session`,
  `move-window`, `stash.sh` and `space.sh close`. Spaces and their homes are
  Mack's, and the registry follows renames.
- Settle, park or snooze your OWN tab any way but `agent-tab`, and only when
  Mack told this tab to. A background `sleep` plus `stash.sh`, `settle.sh` or
  `closed-tabs.sh` guesses when the turn ends and skips the checks.
- Sleep or wake another agent's tab (`agent-sleep.sh sleep|wake`) unless
  Mack asked for that tab. Never unset `@agent_asleep` or kill a sleep
  viewer by hand: the wake path does both, and a bare unset leaves a tab
  that reads idle with no agent behind it.
- Use `tmux display-message` for anything Mack should see. The status line is
  hidden behind the sidebar, so it reads as a glitch. Use
  `~/.config/tmux/scripts/notify.sh [-c CLIENT] [-k info|ok|warn|error] -- TEXT`
  (a sidebar toast, falling back to display-message on its own).
- `set-option` on the real server, unless that is your task and the docs say
  how.
- Kill the default server. `kill-server` there is behind Touch ID and a
  verified save (kill-guard). Treat it as forbidden.
- Test tmux against the real server. Use a private one, with nothing leaking
  from the real one:
  `unset TMUX; export TMUX_TMPDIR=<scratch dir>; tmux -L <name> -f /dev/null …`,
  then kill exactly that server (`tmux -L <name> kill-server`). Never a bare
  `kill-server`, and never a test server that loaded the real tmux.conf with
  resurrect/continuum on (it can resume every Claude session).
- Run `space.sh` outside tmux. With `$TMUX` empty it refuses, because a
  plain `tmux` would hit whatever the default server is.
