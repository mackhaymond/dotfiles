# Spaces

A **space** is a tmux session. Most have a project folder (`session_path`);
`main` is the home space (`~`). In a space, an **agent** is a window with a
non-empty `@agent_state` (the agent-tab indicator sets it for every live
claude/codex window, idle included, and the GC clears it); every other window
is a **shell**. One shell per space is its **home** (`@space_home 1`), and a
space IS its home: going to the space (⌘N, a click on its chip or in the
sidebar) lands there. Every other shell has a lifetime **letter**
(`@agent_key`) from the same pool as the agents', so ⌥W + the letter
reaches it, in any space; homes never have one. Past the 26 single letters
the pool hands out **overflow keys** `;a ;s ;d …` (⌥W, `;`, then the
letter; 52 in all).

## Files

| file | role |
|---|---|
| `tmux.conf.tmpl` | `set -g @spaces on` (the one flag) and `@space_hidden_sessions` (the one hidden list), near the top; `source-file -F "#{d:current_file}/spaces.conf"` as the last line |
| `spaces.conf` | everything else: hooks, status lines, keys. `%if @spaces on … %else … %endif` |
| `scripts/space.sh` | the logic a format can't do: `sync`, `shell N` (no key runs it any more; its twin `agent N`, ⌘N's, went when ⌘N became the space key), `next`/`prev`, `toggle`, `close`, `move-menu`/`move-to`, `respawn-home`, `new-space`, `open-dir`, `pick-tab`/`new-tab`, `create` (the pickers' ^N, with `new-hint`/`enter-key`/`new-key`, its fzf helpers, and `catalog-sync`), `ask-claude`/`pending-open`/`pending-go`/`pending-prompt`/`adopt-pending` (pending spaces), `revive` (a snoozed tab's space, below) |
| `scripts/space-dash.sh` | the home dashboard (below); `--once` draws one frame |
| `tests/test_spaces.py` | real `-L` servers, keys sent with `send-keys -K`, clicks as SGR reports |
| `wezterm.lua.tmpl` | the digit rows: CTRL+N, OPT+N and CMD+N each send one private key (below) |

Why a second file: `%if` is decided when a file is *parsed*, before any of its
commands run, so a `%if` on `@spaces` inside tmux.conf would see the value
from the previous load. By the time tmux.conf's `source-file` runs, its `set`
has.

`space.sh` refuses everything but `preview` and the pickers' read-only fzf
helpers (`new-hint`, `enter-key`, `new-key`, `is-english`) when `$TMUX` is empty: outside a
tmux server, a plain `tmux` reaches the DEFAULT server, whichever one the
caller meant. (A hand-run test closed a real space that way on 2026-10-15.)
Keys, hooks and popups always have `$TMUX`; the tests set it.

## The flag

`set -g @spaces off` + `prefix r` gives back the pre-spaces config: same
`list-keys` (notes included), same `status`/`status-format`, with two
deliberate differences, both about WezTerm's digit chords, which reach tmux
whatever the flag says and must keep meaning what they always meant: prefix
M-1..M-9 select window N (unbound when on; tmux's stock prefix M-1..M-7
layout presets are gone in both modes), and the chord keys `User0`-`User26` (below) do what
their chords did before spaces: CTRL+N and CMD+N select window N, OPT+N
`send-keys M-N` to the pane. Every other `%else` line undoes its `%if` twin:
`set -gu status-format` restores tmux's default array (the default format plus
catppuccin's window formats), prefix 1-9 get back `select-window -t :=N` with
their default notes, the root keys are unbound, and the rebound keys (c, C-t,
k, K, C-k, x, C-l) are re-bound verbatim (the test pins them to tmux.conf's
lines; K's spans two). prefix a / C-a (the session picker) are unbound when on; the off
branch leaves them alone because `prefix r` re-runs tmux.conf, which binds
them, before spaces.conf. The test checks cold `off`, and `on → off`.

Not gated: the hidden marker, the `@space_index` numbering and its
`@space_key` label, `@space_color` from the registry (session options), the
`user-keys` (the WezTerm chords), the `pane-died[20]` hook that respawns a
home shell or dashboard, and the `window-pane-changed[20]` hook that keeps
the focus off a dashboard. A home made while on stays a home when the flag
goes off (an ordinary shell then, closable with prefix x, still respawning if
its shell exits; its dashboard likewise). With the flag off, sync makes no
homes or dashboards and writes no registry. `status` is always on, and there
is no `jump` table (M-w is tmux.conf's ⌥W menu again).

## Hidden sessions

`agents stash scratch btop-popup pending master` get `@space_hidden 1`: by the
`session-created[20]` hook (pure tmux, at birth) and by `space.sh sync` (on
load, on `session-closed[20]`/`session-renamed[20]`). They have no tab, no
number, no home and no registry entry, and the status formats never loop into
them — `agents` alone holds hundreds of windows. `master` is the master agent's
(docs/master.md): one tab, reached by ⌥W ⌥W, on which the keys that close,
replace or add a tab refuse.

## Home: the space's main shell

Every visible space has exactly one home: a normal interactive shell at the
space folder, the space's LOWEST window, named `home`. It is where ⌘N lands
(also ⌘N for the space you are in: it goes home) and where a click on the
space lands; it has no shell tab and no letter (the space's chip wears 󰋜
while you are on it). It is what keeps a space alive: closing the last other
tab lands you on home, still in the space, and asks whether to close the
space too (below). It cannot be closed by hand:

The WINDOW carries `@space_home`; the home shell's PANE carries
`@space_home_pane` and a pane-level `remain-on-exit on`. Other panes split
into the home window are ordinary: they close, exit and take x / C-l normally.

- prefix x (CMD+W) and prefix C-l (CMD+SHIFT+W) on the home pane refuse with
  a message pointing at prefix Q; prefix C-k (replace this tab) in the home
  window only adds a tab.
- `exit` / Ctrl-D in the home pane: it stays (dead) and `pane-died[20]` runs
  `space.sh respawn-home`, which respawns that pane in place at the space
  folder (never more than once every 2 s, so a shell that dies at once cannot
  spin the server).
- killed some other way (prefix &, `kill-window`): `window-unlinked[20]` runs
  a sync, which makes a new one. `window-linked[20]` runs one too, so a window
  that lands before home (closed-tabs reopens with -b) sends home back to the
  front, so home stays the space's first window. Both hooks are gated on
  the hook's own session (`hook_session_name`), never a hidden one, whatever client is where.
- An agent started in the home pane makes it an agent for display (roster,
  ordinals); it stays uncloseable.

`sync` keeps it so, per visible space: the lowest `@space_home` window is it
(its home pane respawned if dead, the window moved back in front if it is
not; any second one only loses the markers); else a shell
window NAMED home is adopted (that is what resurrect brings back: names and
slots, not window options); else a space whose only window is a shell adopts
that shell (a new space does not get a second one); else a new shell is
inserted as the lowest window. Homes without an agent are never agent rows
in the agent-ui menu or sidebar (`@space_home` rides in agent-ui's window
format).

### Closing the last tab asks to close the space

"Closing the last tab in a space prompts to close the space. If you say no,
it goes to the home of that space" (Mack, 2026-11-03). A close made by hand
that takes a TAB (its whole window) and leaves a visible space with no
window but its home moves the client that closed it to that home
(switch-client, then the home shell pane), then opens prefix Q's box there:
same look, `last tab closed · close space NAME?`, Cancel first, `y` "Close
space". n, Esc or q leave you on home: nothing runs for a dismissed box, so
the client is moved BEFORE the box opens, and only y does anything more.
The box is a popup drawn as that menu (closed-tabs.sh `yn_box`: the
rounded red border with the title in it, ` label  (key) ` rows, Cancel lit
first; ↑↓/jk/g/G and ⏎ move and pick, a click on a row picks it, a click
outside does nothing), since tmux 3.8's display-menu no longer says whether
it was shown. That holds when the tab was closed from the agent-ui menu
while you were in another space: you land on that space's home all the same.
`y` runs `closed-tabs.sh ask-space-yes <client> <session_id>`, which checks
the space is still nothing but its home and then runs prefix Q's yes
(`@space_sh close <session_id> <client>`: every pane through closed-tabs.sh,
⌘Z reopens them); a tab opened while the box was up keeps the space, with
the toast "space has tabs again · not closed".

- **Snoozing the last tab asks too.** "snoozing the last agent/tab in a space
  should also ask to close that space and it'll be rbought back on szooze
  reopen" (Mack, 2026-11-23). snooze.sh's menu (prefix Z, the agent-ui menu's
  z), presets and Custom…, runs `apply-text` / `custom` with `--ask-space`,
  and so does its first item when an agent recommended a time ("Recommended:
  …", `apply --ask-space <epoch>`; snooze.sh's THE RECOMMENDATION)
  (the ⌘Z picker's ⌃z opens the same menu, but its rows are stashed or closed
  already, so there is never anything to ask): once the park has worked and the toast is out, it runs
  `closed-tabs.sh ask-space --snoozed <client> =SESSION:` once per session a
  tab was parked from. Same box, rules, lock and landing on home, titled
  `last tab snoozed · close space NAME until it wakes?`; the space comes back
  with the tab ("Snoozed tabs bring their space back", below). "Last tab" is
  the same test as a close's: nothing left but the home. A refused snooze, an
  unsnooze, a new time for something already stashed, and a plain park never
  ask. agent-ui's review (prefix O) runs plain `snooze.sh apply`, which never
  asks: the review asks itself (docs/review.md).
- **Which closes ask.** Only those made by hand, which opt in: prefix x (CMD+W)
  and prefix C-l (CMD+SHIFT+W) run `closed-tabs.sh close --ask-space
  <client> <pane>`; the agent-ui menu's x runs the same with the menu's
  client (actions.rs `close_line`); prefix v's range close
  (stash.sh `sel-kill-go`) closes its tabs with plain `close` and then runs
  `closed-tabs.sh ask-space <client> =SESSION:` once, so a selection that
  empties a space asks once, never once per tab (a selection is one
  session's, so it can only empty one space). A plain `close <pane>` never
  asks: space.sh close's own closer, agent-restore-prune, agent-pause, the
  limit code. A tab whose process exits by itself never goes through
  closed-tabs.sh at all.
- **Never:** main (no box; a client already in main just lands on its home
  pane), a hidden session (`@space_hidden`, or its name in
  `@space_hidden_sessions`), a space being closed (`@space_closing`), spaces
  off, a close that did not take its window (a split pane, a split of the
  home window included, or a kill that failed), a client that is gone.
- **After the window is gone.** `close --ask-space` reads the pane's window
  before the close and asks only if that window is gone after it.
  do_close's `kill-pane` is synchronous, so the check (the session's only
  window is its `@space_home` one) runs on the state the close left, after
  the history row is written. Two closes racing to empty a space can both
  see it: one box per space at a time, a mkdir lock (`ask.<id>` in the
  closed-tabs state dir) holding its holder's pid, so the second goes away
  instead of asking again after the first is answered. The lock is the
  holder's for as long as it lives (its box can stay up indefinitely); a dead
  holder's, or a day-old one (pid reuse), is taken over.
- **Another overlay up.** The client may show another popup (the agent-ui
  menu stays open after its x) or a menu. Over a popup, tmux MODIFIES that
  popup instead of opening a new one (title, styles, border), so the box is
  sent only once `yn_overlay` says the client is free: it first asks with a
  display-popup that can neither open nor modify (a 0 width and a bogus
  `-b`; tmux's error says "width" when the client is free,
  "popup-border-lines" when a popup is up, nothing when another client
  overlay is). A menu differs by version. On 3.7 it is a client overlay:
  tmux refuses a popup over it silently, the probe reads busy, and the box
  waits for the menu to close. On 3.8 it belongs to the window: the probe
  reads free and the box draws over the menu, which is back (and still
  works) once the box is answered. Only a free client gets the box; the box
  marks itself up (a file) first thing, and its `tmux display-popup` call
  holds until it is answered (3.7 and 3.8 alike). The probe's answer can go
  stale before the box goes out: a popup opened in that gap (a couple of
  tmux round trips) gets the box's title and styles instead, and the box
  tries again later. Rare, and not closed. Not shown: retried every 0.2 s
  for up to a minute by the clock (`ASK_WAIT`), each time re-checking that
  the space still has only its home and the client is still in it (gone to
  another space meanwhile: no box). The box appears when that popup
  closes.
- `tests/test_close_last_tab.py`: a private server with a nested client;
  the box is read off its screen.

### Closing a parent: its subagents go together

External subagents (agent-spawn children, docs/agent-tab-indicator.md §8)
live in their parent's space and follow it (plan §2.5). A window's FAMILY is
it and every window under it in the same session (closed-tabs.sh
`family_rows`: the derived `@agent_child`, else a raw `@agent_parent` that is
no orphan). Every way a family leaves together records it as ONE ⌘Z group:
each history entry gets `group` (one id) and `group_ord` (0 = the parent,
then tree order), and reopening (⌘Z, the picker's ⏎), a snooze's wake, a
snooze, pin or unpin of any one entry takes the whole group, parent first,
each child placed right after the one before it (forget unpins the pinned
ones and never deletes the rest). They come back as plain agents: the link
itself never survives a close.

- **Closed by hand** (prefix x, C-l, the agent-ui menu's x, the review
  popup's c) on a window with `@agent_kids` / `@agent_kids_sub`: a box
  instead of the y/n, `close + N children / keep them (they become orphans)
  / cancel`, through `closed-tabs.sh close-ask <client> <pane>` (the keys:
  tmux.conf's `if -F`; agent-ui `close_ask_line`, raised once its menu is
  down, retried like the last-tab box). Cancel is first, so ⏎ / n / Esc keep
  everything. y runs `close-family --ask-space`: the children close first, in
  parallel, then the parent, then the last-tab question. k closes the parent
  alone (`close --ask-space`); the reconcile orphans its children (they show
  `↳ (parent gone)`). The review popup asks the same in itself (y / k / n).
  N is counted at the press, from the windows, not the derived options.
- **A child closed** through closed-tabs.sh (any path: a hand close, `agent-spawn
  close`, a park) tells its parent: `agent-spawn _notify-closed <id>
  --busy|--idle [--result R]`, detached and fail-open, after the kill.
  agent-spawn words it only if the child was busy or its result was not
  collected, and never with `--parent-closing`: a family close, a space close
  with the parent in it, a family park.
- **Space close** (prefix Q, space.sh close): its question adds `· N subagents
  still working` when children are busy (`@space_n_kids_busy`); every family in
  it closes as one group per root (`CLOSED_TABS_GROUP` / `_GROUP_ORD` for the
  closer), a child with `CLOSED_TABS_PARENT_CLOSING`, and the closing toast
  warns when working children went with it.
- **Move a tab** (M-m, space.sh move-to): a parent's subagents move with it,
  right after it, in tree order.
- **Park or snooze a parent** (prefix H, the review's p / s, snooze.sh
  apply): stash.sh pins the family, children first and the parent last, into
  one group; it unparks or wakes together, parent first. Whole or not at
  all: a working child, one close --pin would refuse (asked up front,
  `pin_dry_why`), or one with no agent left (it would park as a window,
  outside the group; named in the message) keeps the family, "its subagent
  is still working: <which check> — not parking it". A refusal at the commit itself (the
  re-check, close --pin) skips the rest of that family, the parent included
  (it comes last), as does a family that would empty the session; children
  pinned before it stay pinned. Each group pinned then gets its sids
  (`closed-tabs.sh family-link`, as space close does). Parking a CHILD alone is
  allowed: it takes its own subtree, its link drops, and its parent is told as
  for a close.
- **Recorded for later** (U11 relink, unused now): `window`,
  `parent_window`, `spawn_id`, `parent_sid` (a child: its parent's session
  id) and `child_sids` (a parent: its children's), from the group's own
  entries when it closed together, else from agent-spawn's registry.
- `tests/test_agent_family.py`: all of the above on a private server, the
  close box driven by real keys.

## Home: the dashboard

The home window is two panes: on top, full width and 9 rows, the
**dashboard** (`space-dash.sh`); below it the home shell, which stays the
focused pane, so ⌘N lands in it.

```
  ▀█▀ █▄█ █ █ █ █   ⌘2  ~/.local/share/chezmoi
   █  █▀█ █ █ ▄▀▄    main  ±16
   ▀  ▀ ▀ ▀▀▀ ▀ ▀   3 agents · 2 shells · 1 parked

  ◐ a  tmux/Tmux Agent Sidebar  Two implementers are running in parallel
  ◉ d  tmux/home dashboard  Allow Bash(notifyutil -p ...)?
  ✓ f  tmux/resurrect guard  Everything is live on your server
  ⌘1-9 space · ⌥W letter jump · ⌥W digit pin · ⌥W ⇧letter diff · ⌥` agent↔shell
  ⌘T new shell · ⌘R new agent · ⌘⇧T/R in a space · ⌥N new space · prefix v select tabs · prefix Q close space
```

The key hints: ⌘1-9 a space's home; ⌥W + letter an agent or shell, + digit
the Nth pin, + ⇧letter that agent's diff popup; ⌥` agent↔shell; ⌘T / ⌘R a
new shell / claude tab in this tab's folder, ⌘⇧T / ⌘⇧R the same in a space
picked from a popup (at its folder); ⌥N the new-space picker; prefix v the
tab selection; prefix Q close the space. One row when they all fit, else
two (moving around, then making and managing) when an agent row is spare
(fewer agents than rows), else one. A row too narrow for its hints drops
whole hints, least important first (the priorities in `HINTS`), never
wrapping or cutting one; ⌥W letter, ⌘1-9, ⌘R and ⌘T go last. With four
agents (no spare row) at 120 columns:

```
  ⌘1-9 space · ⌥W letter jump · ⌥` agent↔shell · ⌘T new shell · ⌘R new agent · ⌥N new space · prefix Q close space
```

and at 60, `⌘1-9 space · ⌥W letter jump · ⌘T new shell · ⌘R new agent`. With
no agents the agent row reads `no agents here · ⌘R starts one`.

Idle cost, measured on a test server over 60 s: 0.00-0.02 s of CPU (under
0.04%) for the dashboard's bash, its reader and its `notifyutil`, wakes for
the live server's notices included. A dashboard whose pane is gone (tmux
answers a missing target with empty fields, not an error, so it checks its
own `#{pane_id}` comes back) exits at its next draw, at most 60 s later.

The name, large (a 3x5 font in half blocks; plain bold when the pane is too
narrow), in the space's colour; its ⌘N key and folder; git branch, dirty
count (`±N`, or `clean`) and ahead/behind; the agent / shell / parked counts
(parked = windows in `stash` whose `@stash_origin` is this space); one line
per agent, in window order, with its state shape (✕ ◉ ✓ ◐ ○, colours as the
roster), its ⌥W letter (`@agent_key`), its summary and detail (as many as
fit, then `+N more`); the key hints (above).

- **Redraws** on `com.mackhaymond.tmux.agent-state` and
  `com.mackhaymond.tmux.focus`: one long-lived `notifyutil -w` per dashboard,
  read in a background `read -t 60` that the loop `wait`s for (a trapped
  SIGWINCH interrupts `wait`, not `read`, so a resize redraws at once). Idle
  is a blocked `wait`: no polling, no forks; the 60 s timeout is the
  fallback refresh. A burst of notices is drawn once (0.15 s settle). Each
  redraw is one tmux call; git (`--no-optional-locks status`) runs only
  while the dashboard can be seen (session attached, home window current),
  at most every 3 s.
- **Height**: a window resize shares the change among panes, so a redraw
  that finds the pane not 9 rows resizes it back (not while zoomed, not in a
  window under 15 rows).
- **Never focused**: `window-pane-changed[20]` (not gated) hands the focus
  to the pane below it, whatever made it active (a click, prefix Up,
  vim-tmux-navigator, the pane below closing). Pure tmux, no fork.
- **Not a shell, not a tab**: shells are windows, so it is never counted or
  listed as one; `close` sends no dashboard through the closer.
- **Cannot be closed**: the pane carries `@space_dash_pane` and
  `remain-on-exit on`; when it dies `pane-died[20]` respawns it (as the home
  shell, at most every 2 s); prefix x / C-l refuse it. Splits in home close
  normally.
- **sync** keeps exactly one per home: a home without one (from before the
  dashboard) gets one, after its other commands, under the registry lock (so
  concurrent syncs never add two); a dead one, or one not running the
  dashboard, is respawned; a second marked one is killed. It also has the
  title `space-dash`, which resurrect restores (it restores titles, not
  options or this command): a restored home window's `space-dash` pane is
  respawned as the dashboard, never adopted as the home shell. A home left
  with only its dashboard gets a new shell below it.
  A new home window is made in a tmux call of its own, and a dashboard is
  split only into a window read back as `@space_home` just before, never by
  position (`$sid:^`): a tmux command list stops at its first failing
  command (a pane gone between sync's read and its write), which could drop
  the new home and leave the lowest window, an agent's, to get the
  dashboard. sync's batched commands rerun one by one when the batch fails.
- `last-pane` (prefix ;) in a home window: right after a bounce the "last"
  pane is the dashboard, so prefix ; then stays put. tmux has no way to
  restore the last-pane marker; it only matters with your own splits in
  home, and only after something tried to focus the dashboard.

## Colours

Each space has a stable colour, the session option `@space_color` (hex),
which the sidebar reads too. main is always lavender `#b4befe`; the others
get, when registered, the palette colour the fewest registered spaces use
(ties in palette order): mauve, teal, pink, sapphire, peach, flamingo, sky,
rosewater, blue. No red, yellow or green: those are states. Kept in the
registry's third column, so it survives a restart and a rename; a line from
before the column (or with a bad value) gets one at the next sync. Hidden
sessions have none.

## Registry: spaces survive a restart

`@space_registry` (default `~/.local/state/tmux-spaces/spaces.tsv`): one
`name<TAB>folder<TAB>colour` line per space, in tab order, main included. Written only
with the flag on, under a mkdir lock (held only briefly; a holder removes it
only while it still holds its own token), by `sync` (a new space is appended, a
renamed one keeps its line, one renamed into the hidden list is dropped, one
killed some other way than `close` is dropped), and by `close`.

On config load, `sync load` RECONCILES: a registered space with no session is
recreated (a session at its folder whose one window is its home), and a live
one whose folder differs gets the registry's back (`attach-session -t S -c
DIR` is the one command that sets a session's folder; from a script it then
fails "not a terminal", after setting it). The numbers follow the registry,
so the order survives too.

The first 90 s after the server starts are special. If continuum's
auto-restore is on (and `~/tmux_no_auto_restore` absent), resurrect is about
to rebuild sessions window by window, matching them by index, and it only
treats a server with ONE pane as "restoring from scratch". So the first sync
sets `@space_restore_pending` and starts `space.sh restore-wait`, which waits
for continuum_restore.sh / resurrect's restore.sh (post-restore hooks
included) to come and go, then marks it `done` and reconciles. Until then sync
only marks and numbers: no homes, no registry writes (a pending older than
15 min counts as done). Without auto-restore, early syncs still never prune
the registry or overwrite its folders, since they may run before the
load-time reconcile. Resurrect saves home windows like any other; they come
back as shells named `home` and are adopted.

### Never-used agent tabs are not kept

An agent tab that was opened and never asked anything leaves no entry at all
(Mack, 2026-12-25: a tab made in the wrong space or folder by accident is not
backlog). `closed-tabs.sh`'s NEVER USED section has the test; anything it is
unsure of is recorded, and settle's toast then says `closed … · never used, not
kept` instead of `⌘Z undoes`.

### Snoozed tabs bring their space back

"It should bring back the space" (Mack, 2026-11-18). A snoozed tab whose
space was closed (prefix Q) while it slept wakes into that space made again,
not into main. The folder and colour are recorded when the tab leaves,
because `close` unregisters them: stash.sh's park sets `@stash_origin_dir`
and `@stash_origin_color` beside `@stash_origin` (unset with it), and every
`closed-tabs.sh close` writes `space_dir` and `space_color` into the history
entry (not for a hidden session's tab; a window closed out of the stash
takes its origin's). Only a SNOOZED tab uses them (`closed-tabs.sh`'s
reopen_one, `stash.sh`'s revive_origin), at its wake or brought back by hand
(below): when the origin session is gone (by id and by name) they run
`space.sh revive NAME DIR [COLOR]`, which prints the session id to use: the visible session named NAME if there is one
(so several tabs of one closed space wake into one space, and a NAME now
taken by another folder's space takes them as before), else the visible
space on DIR, else a new space at DIR named NAME (or `new_space_name` when
NAME is taken or hidden), made under the registry lock with its row written
at the END of the order (a new number, nobody renumbered) in COLOR (else the
usual pick), then `home_now`, so its home and dashboard are there before the
tab lands. A NAME still in the registry with no session (not closed: a
restore not done yet) is made again IN PLACE instead, keeping its row,
number, colour and folder, as the load-time reconcile would. Spaces off: a
plain `new-session -d` at DIR. No client moves and
nothing is said (snooze.sh's one toast says "in NAME"). A missing folder, an
entry or window from before this (no recorded folder), or a session that
exists but is hidden or being closed (`@space_closing`: prefix Q's closer
still at work, and its kill-session would take the tab with it): main, as
before; no tab is ever put in a closing space. By HAND, before the alarm, a snoozed
tab brings its space back the same way ("it'll be rbought back on szooze
reopen", Mack, 2026-11-23): a snoozed entry reopened (the ⌘Z picker, the
agent lists) and a snoozed window unparked (`stash.sh unstash`) land in the
space made again, the client goes there, and where it goes on the bar is the
hand reopen's as ever; a revive that fails, or a restart's restore still
pending (below), lands where you are. A plain stashed, unsnoozed or backlog
one never revives (it lands where you are). A batch mixing snoozed and plain
tabs of a closed space resolves each one in turn: a plain one handled before
the snoozed one that brings the space back stays where you are, one handled
after it goes home, and the client may stay where the first one landed. The
wake's callers run from launchd with no `$TMUX`, which space.sh refuses: they
set it, for that call, to the `socket_path` of the server their own `tmux`
reaches. space.sh is
`$SPACE_SH`, else the server's `@space_sh`. A snooze across a restart keeps
them: stash.sh's restart sidecar mirrors them as fields 13 and 14 (after
`@stash_wake`'s 12) and restore-state puts them back. And no wake runs while
a restart's restore is pending (`@space_restore_pending` an epoch under
15 min old, not `done`: the rule sync uses, "Registry" above): snooze.sh's
`wake-due` logs "restore pending — wakes deferred" and leaves the alarms
due, uncounted, for the first tick after it, so a wake never races
resurrect rebuilding the very space it would revive. A hand reopen or unstash
does not wait: while it is pending it brings no space back (the tab lands
where you are).

### Back from a snooze

A tab its alarm brought back lands silently at the end of the bar, so it is
marked until you look at it (Mack, 2026-12-04): the window option
`@snooze_back` = the wake epoch, set only by the automatic wakes
(`stash.sh wake`, `closed-tabs.sh wake`), never by a hand unpark or reopen.
A family (a parent and its subagents, one alarm) is marked at its root only:
nobody lands on a kid, and with spaces on it has no tab, so its mark would
hold the space's 󰀠 for good; `@space_back` skips `@agent_child` windows too.
It draws a peach `󰀠` (nf-md-alarm, the alarm's colour, as on the sidebar's
Snoozed rows): on a shell tab (glyph and label, below), on its space's chip
and alert ("Status"), on the catppuccin tab while spaces are off and in the
sidebar. It says "back, wants a look, not urgent": a tier below failed /
needs-* / done, never in `@space_hot`, NEEDS YOU, the notch glow or prefix
d. tmux.conf's `session-window-changed[60]` and `client-session-changed[60]`
drop it when a client lands on the window (`#{window_active_clients}`, the
`@agent_mru` hooks' test; a wake's `-d` leaves it nobody's current window,
and the sidebar is no tmux client); parking or snoozing it again drops it
too. It survives a tmux restart (2026-12-04): resurrect-save.sh persists it
in tab-state.txt and the restore hook puts it back on the same tab, once,
unless a client is already on that tab (docs/resurrect-cadence.md, "Tab
state").

## Status (flag on: ONE line)

```
█⌘1 main 󰋜 ●  ⌘3● █j█ src██·█ nvim█ [+]                 … status-right
```

(Drawn only while no agent sidebar is open; the sidebar has all of it.)

The full list of spaces, with their ⌘N keys, is in the sidebar. The status
line shows, left to right:

**This space's chip**, `⌘N name`: a solid block in the space's colour
(`@space_color`, peach until it has one), bold crust text, ended by a
powerline edge (U+E0B0, which WezTerm draws itself) and a gap, so it never
reads as a shell tab. Red while the prefix is pressed (what catppuccin's
`session` module showed, see below). The label is the session option
`@space_key` (the key that reaches the space; `space.sh sync` sets it next to
`@space_index`, `⌘N` for now), so a new key scheme is one line of the script.
Spaces past 9 have no key: `@space_key` is unset, the chip shows the name
alone and their alert shows the name (`proj●`). While you are on the space's
home window a 󰋜 follows the name inside the chip: a space IS its home, so
home has no shell tab of its own. A click on the chip lands on the home (as
⌘N does). After the edge, the space's **rollup**, in the window tabs' colour
language:

- a ●: red failed > yellow needs-* > green done (done+workflow does not
  count); else a peach 󰀠 when a tab here is back from a snooze ("Back from
  a snooze" above); nothing otherwise
- glyph: 󰒓 any background workflow, else 󰍽 any computer use

Inside a hidden session its name (`[agents]`) stands in for the tab: dimmed,
or crust on red while the prefix is pressed, like the chip.

**Other spaces that need you**: `⌘N●`, the ⌘N in that space's colour and the
● red / yellow / green, for each other visible space whose rollup is failed /
needs-* / done (the states prefix d walks); below those, `⌘N󰀠` (the 󰀠
peach) for one with a tab back from a snooze. One mark per space, the
hottest. In-flight and idle spaces never show, so this is usually empty. One
`S:` loop, in name order. Each is `#[range=session|$id]`, and a click on it
lands on that space's home (below).

**The shells of this space** (below), then `status-right` on the right:
today's, minus catppuccin's `session` module while spaces are on
(`tmux.conf.tmpl` builds `@catppuccin_status_modules_right` with `set -gF`
from `@spaces`, and tpm rebuilds status-right from it on every load, so the
flag still takes a `prefix r`). The stash chip is hidden while spaces are on
(`stash-statusline.sh` folds `@spaces` into its "nothing parked" test; the
stash summary moves to the sidebar); continuum's `#()` autosave hook and the
stale-save chip are untouched.

**Shells of this space** (home and agents skipped), each
`#[range=window|N]` (click selects), marked with its LETTER (`@agent_key`:
shells and agents draw from one pool, which the agent sidebar assigns; ⌥W
then the letter goes there), `·` until it has one, and labelled with the
folder while a shell sits at the prompt, else the command (nvim, nu…); peach
chip on the one you're on. A shell back from a snooze shows `󰀠 label`, both
peach, until you land on it. Then `[+]` (`#[range=user|space-new]`).

Clicks (`MouseDown1Status`): `[+]` opens a shell at the space folder; a
session range (this space's chip, another's alert) lands on that space's
HOME, as ⌘N does (`run-shell -C "switch-client -t '$S:@home'"`: in a mouse
binding the formats expand in the clicked session, so its `W:` loop finds
that space's home; plain `switch-client -t =` would land on its last-active
window); anything else (a shell tab) falls back to `switch-client -t =`.

**During a stash range selection** (prefix v; `stash.sh sel-*`) the shells
give way to *every* window of the space as today's catppuccin tab
(`window-status-format`/`-current-format`, `@stash_sel` mauve tint included),
since the selection's only feedback is that tint and agents have no tab
otherwise. The trigger is any window of the space carrying `@stash_sel` —
the same test as tmux.conf's `@stash_live`, which keeps the mode's keys
(h/l/j/k/H/⏎/m/a/x/esc/q/C-c/space, bound in root only while a selection exists:
scripts/stash-root-keys.conf) working in that space until the selection
ends, and makes prefix v a toggle (tests/test_stash_keys.py). h/l and j/k
walk the space in the SIDEBAR's order (home, agents, shells; stash.sh
`sel_order`), not the tabs', so a selection contiguous in the sidebar can
tint tabs that are not side by side here.

No `#()` in the line, one `S:` loop, and hidden sessions are skipped before
any `W:` runs inside them.

**While the sidebar is open.** The agent sidebar (agent-ui) keeps the global
`@sidebar_open` (how many sidebars are open) and turns `status` off while any
is. A reload honours it: with spaces on, `status` is off when
`@sidebar_open` > 0, else on. With spaces off it is always on.
A sidebar killed outright (SIGKILL) never counts itself out, so with spaces
on `agent-ui sidebar --repair` (`@space_agent_ui`, default
`~/.local/bin/agent-ui`) recounts: synchronously at load, before that gate,
and on every `client-attached[21]`. No binary means no sidebar: the count is
unset and the line stays on.

## The prefix: a root binding (tmux.conf.tmpl)

`set -g prefix None` and `bind -n C-s switch-client -T prefix \; run-shell -b
"notifyutil -p com.mackhaymond.tmux.focus"`, so arming the prefix posts the
focus notice and the sidebar can show it at once (it reads
`#{client_key_table}`; the status line, hidden then, no longer can). The
`prefix` option has to be None: tmux checks it before any root binding, so a
root binding of the prefix key never runs. Checked on a test server
(`test_prefix_as_a_root_binding_keeps_every_prefix_use`): C-s <key>, C-s C-s
(the resurrect save), the `-r` repeat keys (C-s during a repeat re-arms), C-s
from copy mode (copy-mode-vi has no C-s, so tmux falls back to the root
table) all behave as before; `#{client_prefix}` still means "in the prefix
table", so the chip still turns red. `send-prefix` would send nothing; nothing
binds it (C-s C-s is the save; tmux-sensible's own `bind None …` attempts
fail silently). Only the arming edge is posted: tmux has no hook for leaving
a key table, so the sidebar re-reads `#{client_key_table}` after the next key.

## Keys (flag on)

| key | tmux | does |
|---|---|---|
| Command-1-9 | User18-26 (also prefix 1-9) | space N's HOME window, tab order; never its last-active window, and from inside space N it goes home. No fork: an `S:` loop finds the session whose `@space_index` is N and a nested `W:` loop its `@space_home` window, for one `switch-client -t '$S:@W'` (`#{s/ .*//:}` keeps the first match; no home means the bare session). No space N: `space.sh pending-go N`, the popup of the pending claude holding N, else "no space N" |
| Option-1-9 | User9-17 (`send-keys M-N`) | nothing of ours: M-1..M-9 reach the pane, as with spaces off (they were "shell N"; shells have letters now, ⌥W). Unbound with `unbind -q`, so a reload from an older spaces.conf drops them. Pinned agent N is ⌥W then N (below) |
| — | prefix t | pin / unpin THIS tab in the sidebar's PINNED section (`agent-ui pin toggle --window <win> --client <tty>`, `@space_pin`; a shell, a home, a parked tab or a hidden session's agent is refused aloud; no binary: "pin: agent-ui is not installed"). Replaces tmux's clock-mode, given back with spaces off. Not prefix p: it sits next to prefix P, the pause key. Pinning a KEPT tab unkeeps it |
| — | prefix T | KEEP / let go of THIS tab: the sidebar's KEPT section, under PINNED (`@kept_sh toggle <win> --client <tty>`, scripts/kept.sh; docs/agent-roster.md "Kept tabs"). Protected like a pin, no ⌥W digit; after `@kept_ask_days` (3) it asks "still need this?" once, and prefix T on an asking tab opens that menu (keep N more days / let it go / pin permanently). Keeping a pinned tab unpins it. Replaces tmux's stock pane-title prompt, given back with spaces off |
| Control-1-9 | User0-8 (`send-keys C-N`) | nothing of ours: C-1..C-9 reach the pane, in the bytes a terminal sends for them (extended-keys is off: `1`, NUL, ESC, FS..US, DEL, `9`). They were the space key and ⌘N was "agent N" until Mack's 2026-10-21 change: ⌘N is the space key, agents and shells are reached by their ⌥W letter only. prefix M-1..9 (⌘N's old twin) are unbound |
| ⌥L / ⌥H | M-l / M-h | kind-aware: on an agent, next / previous agent; on a shell, next / previous shell; wrapping |
| ⌥\` | M-\` | agent → last-visited shell of this space (a new shell at the space folder if there is none); shell → last-visited agent |
| ⌥M | M-m | move this tab to another space: a menu of the spaces (number = key); the tab goes to the end of that space, you stay here. Not home, not from a hidden session |
| ⌥N | M-n | new space: zoxide/fzf folder picker (as `prefix K` with spaces off), then reuse the session already on that folder, else `new-session -d -s <name> -c <dir>` (Session names); switch to it. `~` → main. ⏎ opens the highlighted folder, or a typed one that exists, and never creates: with nothing to open the popup stays ("no such folder · ^N creates it"). ^N creates from what you typed, a sentence asks Claude (Creating a project, below); a two-line coloured header says live what ⏎ and ^N would do. Inside a pending claude's popup, ⌥N hides it (detaches; claude keeps running) |
| ⌥V | M-v | sidebar VIEW, two of them (Mack, 2026-12-04): `inbox` (by state) ↔ `spaces` (by space, as before), in the global `@sidebar_view`, read trimmed and in any case (` Inbox` is the inbox). spaces.conf sets it to `inbox` at config load when unset (Mack, 2026-12-08), so a server starts in the inbox and ⌥V goes inbox → spaces → inbox; a view chosen with ⌥V survives a reload (were it unset anyway, it reads as `spaces`). `scripts/sidebar-view.sh toggle --client <client>` (`@sidebar_view_sh`) flips it and reads it back in ONE tmux command list, says `sidebar: <view>` (notify.sh) and posts `com.mackhaymond.tmux.focus` so the Rust sidebar redraws at once. `sidebar-view.sh get` prints it; `inbox` / `spaces` set it |
| ⌥⇧V | M-V | the spaces view's scope, a cycle (⌥V's until the view took it): this space → active (every space but the dormant ones, docs/agent-roster.md "Dormant spaces") → all spaces, in `@strip_scope` (posts the focus notice too) |
| ⌥W *letter* | M-w, then key table `jump` | the agent OR non-home shell whose window option `@agent_key` is that letter (one pool), in any space (`switch-client -t '$S:@W'`, one step); hidden sessions never, a home never (even with a stale `@agent_key`: homes are reached by ⌘N). A miss says "jump: nothing on x". Escape, or any other key (`Any`), cancels and is swallowed. Entering and leaving post `com.mackhaymond.tmux.focus` so the sidebar can show "jump mode" (`#{client_key_table}` = `jump`). The sidebar assigns the letters; this only reads them. No fork: an `S:`/`W:` loop, `#{s/ .*//:}` keeps the first match, the letter rides in the global `@space_jump_key` |
| ⌥W ; *letter* | M-w, then `;` (key table `jump` binds `';'` to `switch-client -T jump2`), then key table `jump2` a-z / A-Z | an OVERFLOW key: past the 26 single letters the sidebar hands out `;a ;s ;d …` (`@agent_key` holds the two characters `;a`). jump2's a-z set `@space_jump_key` to `;` + the letter and run the same `@space_jump_go`; its A-Z the same `@space_diff_go` (that agent's diff). Escape, Enter, Space and C-c cancel and are swallowed (the STASH_ROOT_KEYS rule holds for jump2 too); a key jump2 does not bind falls back to root. The sidebar shows `jump2` as jump mode (` ⌥W ; jump `). The key is quoted in the config (`';'`): a bare `\;` is a command separator |
| ⌥W *digit* | M-w, then key table `jump` 1-9 | the Nth PINNED agent (the agent sidebar's PINNED section, pin order; docs/agent-roster.md "Pinned agents"), in any space: the window whose `@pin_key` is N AND that is still a pinned agent (`@agent_pinned` and a non-empty `@agent_state`), never a home, hidden sessions (the stash among them) skipped (`switch-client -t '$S:@W'`, one step). The sidebar and every pin toggle keep the pins numbered 1..N with no gap; this only reads them. Fork-free on a hit, the letters' way (the digit rides in the global `@space_pin_n`, `@space_pin_hit`'s `S:`/`W:` loop, first match), posting the focus notice like them. A miss runs `agent-ui pin renumber` (a gap no sidebar was open to repair is gone for the next press) and says "no pin N" (`@space_pin_miss`) |
| ⌥W / | M-w, then key table `jump` `/` | a new DESK tab: Claude at the end of `main`, cwd `~/desk`, and the client switched to it (`@desk_sh --switch --client <client>`, its output dropped; a failure is said through notify.sh). See "Desk tabs" below |
| ⌥W - | M-w, then key table `jump` `-` | SETTLE this tab (`@settle_sh settle --client <client> --window <win>`, scripts/settle.sh): an agent done with (`idle`, `done` or `failed`, nothing of its own still out) closes into the ⌘Z backlog through `closed-tabs.sh close-family` (its idle subagents, if any, go with it as one ⌘Z group; none: a plain close) and a toast says `settled <title> · ⌘Z undoes`. The client moves on FIRST, while still on the tab, to the next returned agent (⌥W . below), and only then is the tab it left closed, so a slow close never pulls it back from wherever Mack went meanwhile; nothing returned: closed in place, tmux lands the client. Refused, with a toast `settle: <why>` and nothing changed: `not a space` (a hidden session), `home`, `needs you` (needs-*), `paused` (state `paused` or `@agent_paused`), `still working` (running or any other state; or `@agent_workflow` / `@agent_cua` / `@agent_pending` set, whatever the state says), `pinned`, `has running children` (decided from the LIVE family, one `list-windows -a` walked as closed-tabs.sh `family_rows` walks it, never the lagging `@agent_kids*` counts: any subagent at any depth that is not idle/done/failed, or carries those flags), `split tab` (a close takes one pane). The state and the family are read again right before the close; turned busy meanwhile: `settle: <why> · not closed`. A SHELL settles too (2026-12-12; no `@agent_state` and no agent-status record, not a home, one pane): at its prompt it closes the same way, same toast; with a command in the foreground it asks first, a menu `Running: <command>`, `s` Settle anyway (`--anyway`) or `k` Keep it (Escape too), and with no client to ask: `settle: running <command> · ⌘W closes it`. Never asks to close the space |
| ⌥W . | M-w, then key table `jump` `.` | the next RETURNED agent (`@settle_sh next --client <client>`): the first `done` row of `agent-jump.sh list` (its order: oldest `@agent_since` first; no workflow out, not paused, never a delegated child) other than the client's own window, in any space, landed with `agent-jump.sh jump` (select then switch in one command list; the ⌥S chain is recorded, so prefix D returns). failed / needs-input are ⌥S's. None: `nothing returned` |
| ⌥W ⇧*letter* | M-w, then key table `jump` A-Z | that AGENT's uncommitted diff in a popup, and you stay where you are: `agent-ui diff <@W> --client <tty>` (docs/agent-roster.md "Agent insight": only the files its own transcript says it edited, still dirty, since agents share checkouts; delta through less, ` d · title · +A −R · Nf ` in the border, Esc / q close; nothing dirty → "d: no uncommitted changes", no popup). The window is found the lowercase way (the letter, lowercased, in `@space_jump_key`; `@space_diff_hit`'s `S:`/`W:` loop, first match, fork-free) but must have an `@agent_state` (a shell has no transcript), never a home, hidden sessions skipped. A hit forks once, `run-shell -b` (`@space_diff`; no binary: "diff: agent-ui is not installed"); a miss says "diff: no agent on x" (`@space_diff_go`). prefix q's agent menu does the same with Space d on a row (its Space strip: y allow / n deny on a permission prompt, p pin, s park, x close, d diff, v preview) |
| — | prefix Q | close this space: a y/n menu box in the middle of the window ("close space bai: 2 agents, 1 shell?"; Cancel is first, so only y closes; not `confirm-before`, which draws on the status line), then `space.sh close`: it is marked `@space_closing` (no sync re-registers it or rebuilds its home meanwhile) and unregistered, clients on it move to main (detach-on-destroy would close them), every pane goes through `closed-tabs.sh close` (snapshot + agent session id, so CMD+Z can bring each back; `@space_closer` overrides, `none` skips), the session is killed and unregistered. Never main, never a hidden session |
| CMD+W, CMD+SHIFT+W | prefix x, C-l | as tmux.conf, except on home (refuse), and a close that leaves the space with only its home lands you there and asks "close space NAME?" (prefix Q's box; never for main; "Closing the last tab asks to close the space" above) |
| CMD+T, CMD+R, CMD+OPT+R | prefix c, k, C-k | the new tab starts in THIS tab's folder (`#{pane_current_path}`), in every space (Mack, 2026-10-21), except on an adopted pending claude's tab still in ~, where it is the project (`@tab_dir`, see adopt-pending); the space's own folder is the SHIFT row's (below). C-k on home adds a tab instead of replacing home |
| CMD+E, CMD+SHIFT+E | User27, User28 (root) | **Launch any agent: ⌘E / ⌘⇧E**, a popup (`agent-ui launch`, agent-ui/src/launch.rs) in the agent menu's style. WezTerm sends `\e[9140~` / `\e[9141~` (one key each); the popup is `display-popup -E -B`, centred on the WezTerm row (`@popup_x`), 46 columns (or the whole client) and one row per installed agent plus 6 high (`@launch_count`; unset = 9). One row per INSTALLED agent, in the table's order, each ONE band: the zebra's two shades (the sidebar's `tile` / `tile_lo`), the selected row lifted (`tile_me`), running from its AgentMarks logo (two-cell ligature form, in its harness colour), its name and its command (dim) along a dotted leader to its KEY, a solid key-cap at the row's right end (the letter, bold, dark on the agent's own colour). Claude is first and preselected. ⏎ picks the selected row (so ⌘E ⏎ is ⌘R's claude); a letter picks that agent at once, either case: `c` claude, `a` abby, `x` codex, `o` opencode, `g` grok, `y` agy (Antigravity, which replaced the Gemini CLI), `u` cursor-agent, `p` copilot, `d` aider (a letter no row has: "no agent on b" in the footer). ↑/↓, ⌃P/⌃N, Home/End, the wheel move; a click selects, a second click picks. Esc, q, ⌃C, ⌥W, the ✕ close. Nothing cycles. **⌘E**: the agent in a new tab right after this one, in this tab's folder (`@tab_dir`, as ⌘R): `agent-launch.sh go LETTER CLIENT PANE`; the header says where (`here  2  notes`). **⌘⇧E** (`--pick-space`; header "pick an agent, then a space"): the launcher closes and ⌘⇧R's OWN space picker opens for that agent (the same list, typed folders, ^N): `agent-launch.sh pick --after <launcher pid> LETTER CLIENT PANE`, which waits for the launcher's process to be gone (a second popup cannot open over the first; at most 3 s, then 60 ms) and runs `space.sh pick-tab agent` with `SPACE_LAUNCH=<id>`, so `new-tab` hands the window to `agent-launch.sh open`. **⌘E ⌘E is gone**: tmux drops a user key while a popup is up (User27 reaches neither the popup's program nor any table), so it is ⌘E ⏎. The popup reads ONE call (the client's row with the global `@launch_agents` / `@launch_sh`, every session's ⌘N / name / hidden / colour for the header) and, on a pick, hands the command to the server (`run-shell -b`) and exits. ONE table, `scripts/agent-launch.sh` (id, letter, command, `@agent_kind`, `@agent_harness`): agents with hooks (claude, abby = claude + `@agent_harness abby`, codex, opencode, grok, agy, copilot) are born agents as ⌘R's claude (`@agent_birth <kind>`); the hookless ones (cursor-agent, aider) open as a SHELL tab carrying `@agent_harness <id>` (the watcher knows no such process, so a birth would only flip back to a shell after the 30 s grace), which the tab's command unsets when the agent exits (zsh's `{ agent; } always { unset; }`, so a ^C'd agent unsets it too). The sidebar's shell row shows that harness's glyph in place of its `❯` only when it has an AgentMarks logo: cursor-agent does; aider has none (OTHER) and keeps the plain `❯`. Installed = `command -v` in tmux's PATH plus `~/.grok/bin` (and the other per-user bin dirs), recorded in `@launch_agents` (`c:claude:claude a:abby:abby … u:cursor:cursor-agent`, letter:id:command) and `@launch_count` at every load and on a miss: an agent gone since the last refresh still has its row, and picking it says "launch: agy not installed" (notify.sh) and records the set again. `go` and `pick` always exit 0 and print nothing (run-shell -b would show it in the pane's view mode). agent-ui is checked once, at load: without it ⌘E / ⌘⇧E say "launch: agent-ui is not installed" (⌘R / ⌘⇧R still open claude). Spaces only (off unbinds User27 and User28) |
| CMD+SHIFT+B | User29 (root) | **Sidebar width for this window**: one step full → compact → rail → full (`agent-ui sidebar-mode cycle --client <tty>`), pinned in the window option `@sidebar_mode_pin`; a step that lands back on the automatic mode (compact beside a `@pdfpane` / `@sidebar_compact` pane, else full) drops the pin. WezTerm sends `\e[9142~`. Not a spaces key: set and bound above spaces.conf's `%if`, on and off alike; without agent-ui it only says so. docs/agent-roster.md "WezTerm strip", Width modes |
| CMD+SHIFT+T, CMD+SHIFT+R | prefix C-t, K | which space? A popup (`space.sh pick-tab shell\|agent`, opened as ⌥N's is): the spaces in ⌘N order (`⌘N  name  folder`, this one marked "(here)" but still a pick), then the zoxide folders (⌥N's candidate list) that are not a space's folder yet; typing filters both, and a typed path that matches no row is taken as a folder. A space gets a new shell / claude tab at its END (`new-window -a -t '$S:{end}' -c <its folder>`) and you are switched to it; the space is never renamed, closed or reordered. A folder goes through `open-dir` first (reuse, else create): a shell in a space made just now lands on its home (its only window, no second shell), otherwise it is as picking that space; claude always adds its tab. The claude tab is born an agent (`@agent_birth` in the same command list as its `new-window`). Esc / ^C: nothing. The preview shows a space's shells (home as `home`, the others by their ⌥W letter, `·` until they have one), then its agents with their ⌥W letter and summary; a folder's listing. Rows carry a hidden key column (`s:N` / `d:/path`, `--with-nth=2`), so a pick is never parsed from its label. `space.sh new-tab shell\|agent SID\|DIR [CLIENT]` is the same without the popup. ⏎ / ^N / the header as ⌥N's: ^N's folder gets the shell / claude tab exactly as if it had been picked |

WezTerm (wezterm.lua.tmpl, the last loop) sends each digit chord as ONE
private escape sequence, which tmux reads as one key through its
`user-keys` (set in spaces.conf above the `%if`, so in both modes): CTRL+N
`\e[911N~` = `User(N-1)`, OPT+N `\e[912N~` = `User(8+N)`, CMD+N `\e[913N~` =
`User(17+N)`. No real terminal sends CSI 9111-9139 `~`. Nothing depends on
timing or on a stray modifier: CMD+N used to send `C-s` then `ESC N`, the
very bytes of OPT+N, so a dropped prefix or a touched Option landed on a
shell. The mixed chords (CMD+OPT, CMD+CTRL, CTRL+OPT, CMD+SHIFT + digit) are
`Nop` in WezTerm. OPT+N's User key only sends M-N on to the pane, in both
modes, and with spaces on CTRL+N's User key sends C-N the same way: WezTerm
cannot see `@spaces`, so it always sends its sequence and tmux decides. The
prefix 1-9 bindings (space N) stay for other terminals (ssh, a nested
client). The User keys work from copy mode too
(tmux falls back to the root table). WezTerm matches CTRL/ALT/SHIFT/SUPER
without left/right variants, so it is any Control or Option. Ctrl+digit is
free: no WezTerm default, macOS "Switch to Desktop N" is off, Karabiner only
claims digits with all four modifiers.

In a hidden session the next/prev/toggle/move keys only say "not
a space" (an `if -F` on `@space_hidden`, no fork); `space.sh` refuses hidden
sessions as well, so nothing ever selects or creates windows in agents/stash.
Script messages go to the invoking client (`'#{client_name}'` is passed
along). `space.sh` posts `com.mackhaymond.tmux.focus` (notifyutil) after it
closes, creates or recreates a space or moves a tab.

**Ordinals**: position among the session's windows with non-empty
`@agent_state` (agents) or empty (shells, home = 1), by `window_index`,
1-based. No key uses either now (⌘N was agent N until it became the space
key); `space.sh shell N` and tmux-mcp's `<space>:<N>` pane references still
use the shell ordinal.

Last-visited agent/shell are session options `@space_last_agent` /
`@space_last_shell` (window ids), written by `session-window-changed[20]` and
`client-session-changed[20]` (pure `set -F`); `space.sh toggle` re-checks the
id is still a shell/agent of the session before using it. Each write is
guarded by value (`if -F "#{!=:<new>,#{@opt}}"`), and hidden sessions
(`@space_hidden`) are skipped altogether: tmux 3.7c redraws every client in
full on ANY option change, a same-value set included, so an unguarded write
made every window change in a hidden session (the pty `agents` session)
repaint Mack's screen and re-send its sixel page. A hidden session's
`@space_last_*` are therefore not maintained (nothing reads them:
`space.sh load_session` refuses hidden sessions first).

### Why not ⌥J/⌥K

Claude Code binds `meta+j` to `app:toggleTerminal` (Global). ⌥H/⌥L are free
in Claude Code, zsh (vi keymap: no `^[` bindings in viins) and nvim (only
`<A-e>`, `<A-o>`, `<A-g>` are mapped). ⌥M, ⌥N, ⌥\` are free in all
three. ⌥1-9 are not tmux's (they reach the pane; the pins are ⌥W then a
digit: every jump goes through the ⌥W leader). Already-taken root keys
(M-s M-x M-a M-q) are untouched; M-w is the jump leader (below).

⌥W (M-w) was tmux.conf's agent menu; with spaces on the leader takes it
(2026-10-15: the menu is on hold, prefix q still opens it). It was ⌥F at
first; M-f is unbound again, so zsh's `forward-word` and Claude Code's meta+f
work in the pane. With spaces off tmux.conf's ⌥W menu binding stands and
there is no `jump` table.

## Key help: prefix ?

`prefix ?` opens a popup with every key of the setup: the WezTerm ⌘ chords,
the root ⌥ keys, the ⌥W jump table, the prefix keys, the range-select keys,
the sidebar's clicks and the agent menu's own keys. Two columns when the
popup is wide enough (one when narrow), sections never split. Typing
filters: a key, spelled out or not (`opt w`, `cmd t`, `⌥W`), or words of the
description; Backspace edits; ↑/↓, ⌃P/⌃N, PgUp/PgDn and the wheel scroll;
Esc clears the filter, then closes; `?` or `q` close while the filter is
empty. The sidebar opens the same popup (`agent_ui::keys::popup_command`).

- **The catalog is `keys.tsv`** (`~/.config/tmux/keys.tsv`), the ONE list:
  section, the key as you read it (prefix written `⌃S`), a short
  description, and, for a key tmux binds, its key table and tmux key names
  (ranges like `a..z`). Its header documents the columns. `agent-ui keys`
  reads it at every open (no rebuild needed); a binary with no readable file
  falls back to the copy built into it.
- **Add a row to keys.tsv whenever you add or move a key.**
  `tests/test_keys_catalog.py` loads the real tmux.conf (with spaces on) on
  a private server and fails for any row whose table and keys are not bound
  there BY THE CONFIG: a binding still identical to a bare server's (tmux's
  defaults) fails too, so a key renamed or dropped in the config but not in
  the catalog is caught. A stock binding listed on purpose is written
  `=key` (prefix `=z`, `=[`). WezTerm-only, Karabiner, plugin and sidebar
  rows leave those columns empty.
- **The test also checks the other direction.** Every binding the config makes
  (in the prefix, root, jump, stash and copy-mode tables, compared with a bare
  server) must be a keys.tsv row or appear in the test's `NOT_IN_HELP`
  allowlist with a reason. The allowlist holds the ⌃S and ⌥W leader keys and
  the ⌃1-9 / ⌥1-9 chords (User0..17), which WezTerm sends and tmux passes
  straight to the pane. So a new tmux key without a row fails the test. Keys
  in WezTerm, Karabiner and the agent-ui menu have no check: update their rows
  by hand. Reminders sit in the comments where those keys are defined.
- Binding: tmux.conf.tmpl's agent-ui block (`display-popup -B … agent-ui
  keys --client <tty>`, at most 124 columns, 85% high, `@popup_x`); without
  the binary, `prefix ?` is tmux's own `list-keys -N`.

## For the Rust sidebar (agent-ui)

Home windows have no `@agent_state`, so with spaces on they are never agent
rows already. Anywhere it lists plain windows (show-all, spaces off), it
should drop `@space_home` windows the way agent-ui's menu does. Anywhere it
lists PANES, it should drop `@space_dash_pane` ones (the home dashboard).
It reads `@space_color` (each space's colour), keeps `@sidebar_open` (the
status line follows it), and shows "prefix armed" / "jump mode" from
`#{client_key_table}` (`prefix` / `jump` / `jump2`) on the focus notice. It assigns
the letters ⌥W reads (`@agent_key`, one pool for agents and non-home
shells, never a home), and a click on a space (its header, its dock row)
lands on the space's home window, as ⌘N does.

Pending spaces (below) are windows in the hidden session `pending`, agents
from birth (they get a letter), each carrying window options the sidebar can
render as "pending space N · creating: REQUEST":

| option | value |
|---|---|
| `@pending_space` | N, the space number reserved for it (an integer; sync keeps it current as numbers shift, like `@space_index`) |
| `@pending_request` | the text typed in the picker |
| `@pending_client` | the tty of the client it belongs to (the last one its popup opened on) |
| `@pending_color` | `#rrggbb`, the colour space N will have (`@space_color` once adopted) |

All four go when the window is adopted into its space (it is then an ordinary
agent of that space). The reservation itself is the registry row
`pending:@W<TAB>~<TAB>colour`. A click on such a row should run
`space.sh pending-open @W <client tty>` (the popup).

## Desk tabs: one-off asks

A **desk tab** is an ordinary agent tab (Claude, or the `@agent_default`
harness, or one named with `--agent`) in `main` whose cwd is `~/desk` (or
a folder under it). Nothing marks it: the cwd is the kind, so restore, park,
⌘Z and agent-refresh keep it a desk tab for free. It is where Mack's one-off,
mostly non-coding asks live instead of a stray Claude in `~`.

- **⌥W /** (key table `jump`, from any space): `desk-new.sh --switch --client
  <client>` opens one at the END of `main`, cwd `~/desk` (made if missing),
  and switches the client to it; he types into Claude's own prompt box.
- `~/desk/CLAUDE.md` (chezmoi `desk/`) tells the tab what it is: keepers go in
  `~/desk/YYYY-MM-DD-<slug>/` (made on first write) and the final reply names
  the path; email is the spark CLI; desk has its own project memory, not the
  home folder's.
- **Title:** no project in front (not `desk/`, not `~/`), and `new` until the
  first prompt titles it, never "New Session" (agent-birth.conf's placeholder
  and agent-tab-indicator.sh's `project_name` / `is_desk_cwd`, one test in
  both).
- **The detached launch path** under it, also the router's:
  `agent-launch.sh start [--switch] [--client C] [--prompt-file F] [--agent
  ID] SPACE DIR`. It opens the tab with `new-window -d` (nothing moves: no
  client, not even SPACE's current window) unless `--switch`, and prints the
  window id. A prompt comes only by FILE: start copies it (0600) to
  `~/.local/state/agent-launch/prompts/` and the tab's `ZSH_AUTOSTART` is
  `claude -- "$(<'COPY')"`, so the text is the session's first (user) prompt
  without ever being on a tmux or shell command line or pasted.
  `desk-new.sh --prompt-file F` (no `--switch`) is a background desk ask.
  Since `new-window -d` does not make the new window the command list's
  target, start re-targets `@agent_birth`'s `set -w` commands at the new
  window's id and runs them in a second tmux call (`source-file`); a
  `{end}` target in the same list could be taken by a concurrent launch.

## Creating a project

In all three pickers (⌥N, CMD+SHIFT+T, CMD+SHIFT+R) ^N makes the folder the
query names, then goes on as if it had been picked. ⏎ never creates. ⌥⏎
makes ~/code/projects/<slug of the text> whatever the text looks like (a
sentence included: "data structures notes and more" → that folder, not
Claude). The header (`space.sh new-hint`, redrawn on every fzf `result` and
`focus`, ANSI colours)
says it in words before you press anything: green **Create** a new project
**foo** in ~/code/projects · git init · sync catalog, **New folder**
**assign4** inside **cs35l** → space **cs35l-assign4**, peach **Clone**
**gh:owner/repo** into ~/code/projects/repo, blue **Open** space **zed**, red
**Can't create**: ~/x/y — parent ~/x doesn't exist, mauve **Ask Claude**.
Resolution (`resolve_new`, first match wins, nothing special-cased):

1. an explicit git URL (`scheme://…`, `user@host:path`, `github.com/o/r`,
   `gh:owner/repo`): `git clone` into ~/code/projects/<repo>. A bare `a/b`
   is never a clone (`notes/todo` would fetch a stranger's repo): it is a
   path (2.). The clone goes to a hidden `.<repo>.clone-PID` beside the
   target and is renamed into place (rename(2): never into or over a folder
   that appeared meanwhile, which is then just opened); a failure removes
   only that temp folder and toasts git's first `fatal:`/`error:` line
2. a path (has a `/`, or starts with `~` `/` `.`): `~` and `/` absolute, `.`
   relative to the popup's folder (the tab's), anything else relative to
   ~/code/projects (`cs35l/assign4`). The parent must exist (never `mkdir
   -p`)
3. anything else: ~/code/projects/<slug>

The new folder's name is a slug: trimmed, runs of spaces become `-`, only
`[A-Za-z0-9._-]` kept, case kept; refused when empty, starting with `.` or
`-`, containing `..`, or over 64 characters. A target that exists (APFS:
any case) is just opened. What gets made: the folder; `git init -q -b main`
(no commit) only for a direct child of ~/code/projects not already inside a
work tree; a `zoxide add`; nothing else (no README, no CLAUDE.md). For a
direct child of ~/code or ~/code/projects the launchpad catalog is synced in
the background (`npm run catalog:sync` in ~/code/projects/mackhaymond.co, per
its CLAUDE.md), via `run-shell -b space.sh catalog-sync`, behind a mkdir lock
holding its owner's pid (a creation during a run leaves a mark that run picks
up, re-checked after the lock is released, so quick creations share runs; a
lock whose owner is dead is taken over), logged to
~/.local/state/tmux-spaces/catalog-sync.log, a toast only on failure. `set -g
@space_catalog_sync off` disables it (the tests do). `space.sh create
[--name] QUERY [CLIENT] [space|shell|agent]` is ^N (⌥⏎) without the popup.

## Pending spaces: a sentence asks Claude

A query that reads like a request (`is_english`, any case: 4+ words; or 2+
starting with make, create, clone, scaffold, init, write, generate or
bootstrap; or 3+ starting with build, start, set, new, add (as often nouns:
"build tools", "start page", "set theory", "new project" stay names) or with
"set up" / "spin up"; a leading `~` `/` `.`, a `://`, or one word never
counts) makes ⏎ and ^N start a claude for it instead (`space.sh
ask-claude`). ⏎ on a sentence ignores the fuzzy matches (a request matches
some folder more often than not) unless the highlighted row's name is
exactly the text's slug; ⌥⏎ makes the folder instead:

1. a window in the hidden session `pending` (made on demand, status off) at
   ~, born an agent (`@agent_birth`), its shell autostarting `claude
   "$(space.sh pending-prompt)"`: "Mack typed this into the tmux new-space
   picker: «…». Do what he described … When the folder is ready, run
   `~/.config/tmux/scripts/space.sh adopt-pending @W <dir>` …", with his
   client's tty. When claude quits while still pending, the shell exits and
   the window goes
2. the next space number N is reserved: a registry row `pending:@W` at the
   end of the order. Sync counts it as a slot, so a space made meanwhile
   gets N+1, and drops it once @W has left `pending` (claude quit, a
   restart; the `window-unlinked[20]` hook syncs for `pending` too)
3. a popup (70%×60%, centred as the others) on the client, once the
   picker's popup is gone (`pending-popup` waits for the picker's pid, then
   opens and checks a viewer attached, three tries; else a toast "claude is
   working on space N — ⌘N to open"): a nested client of the same server
   (`space.sh popup-attach`: `env -u TMUX tmux -S <socket> attach-session -t
   @W`), registered while attached in the global `@pending_viewers` as
   " NESTED_TTY>OUTER_TTY " tokens. Closing it never stops claude: ⌥N inside
   it detaches that nested client (M-n detaches a client listed in
   `@pending_viewers`, never one that is merely in `pending`). If the nested
   client leaves `pending` (⌥W x, ⌘N typed inside the popup), the
   `client-session-changed[21]` hook (`space.sh viewer-left`) detaches it,
   closing the popup, and switches the outer client there. ⌘N on N reopens it
   (`space.sh pending-go`, the digit keys' miss branch), and so does ⌥W +
   its letter (`@space_jump_pending`: the one hidden session the letters
   reach, through `space.sh pending-open`; the client stays where it is),
   its pin digit when pinned (⌥W N, `@space_pin_pending`), and the NEEDS YOU
   jump (`agent-jump.sh` next/goto/jump list it like any agent but open its
   popup instead of switching into `pending`)

`space.sh adopt-pending @W DIR` (claude runs it) makes DIR's space AT N (the
reservation's row becomes its row, colour included) or, if DIR already has a
space, reuses it (that space keeps its number; N is freed), moves @W to its
end (an agent of that space now), marks it `@tab_cwd DIR` and `@tab_cwd_from`
its pane's folder (~: claude never changes folder, so without this CMD+T on
it opened ~; spaces.conf's `@tab_dir` uses DIR while the pane is still in
`@tab_cwd_from`), clears the pending options, and closes the
popup if it is open: then the client goes to the new space, otherwise a
toast says "space N ready: NAME". Spaces mode only. One `pending` session
holds every pending claude, so two popups open at once on different windows
would share its current window (rare; each popup attaches by window id).

## Session names

`new-space`/`open-dir` keep `[A-Za-z0-9_-]` from the folder's basename
(tmux rewrites `.`/`:` anyway) and add `-2`, `-3`… when the name is taken by a
different folder, or is one of `@space_hidden_sessions` (a folder called
`stash` becomes `stash-2`, never a hidden session). A folder nested inside a
project (under ~, its parent not ~, ~/code or ~/code/projects) is
`<parent>-<basename>`: ~/code/projects/cs35l/assign4 is `cs35l-assign4`;
this names new sessions only, existing spaces keep theirs. The folder is made
absolute with its symlinks resolved (`cd && pwd -P`) before matching or
creating, so a typed `../x` or `.` works and ~/projects/x (a symlink to
~/code/projects) is the same space as ~/code/projects/x; the pickers'
candidates are deduped after resolving too. Without zoxide the pickers (⌥N,
and the folder rows of CMD+SHIFT+T / CMD+SHIFT+R) offer this tab's folder,
`~`, and the folders under `~/code/projects` and `~/code`.

## Rollout

Reload tmux (`prefix r`) BEFORE WezTerm picks up the new wezterm.lua: until
tmux has the `user-keys`, the digit chords type a raw `\e[91xN~` into panes.
