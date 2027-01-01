# Back / forward (Option-X / Option-C)

Browser-style history of the tabs each client has been on.

- **Option-X**: back to the previous tab. The tab you leave goes onto forward.
- **Option-C**: forward again.
- Any other move (a key, a click, Option-S, the sidebar, a menu, a
  `switch-client` from a script) is a new navigation: it is recorded and it
  clears forward.

This replaces Option-X's old meaning ("back to where the Option-S jumps
began", `agent-jump.sh back`). An Option-S jump is an ordinary navigation, so
Option-X right after it returns to where you were. After a run of several
Option-S jumps, Option-X steps back one jump at a time. prefix D still returns
to the start of the chain in one step.

## Rules

- One history per client, keyed by client name (its tty). Attaching starts a
  fresh one; detaching drops it.
- Entries are `<session_id>:<window_id>`. Consecutive repeats of a window
  collapse, and back keeps at most 50 entries (`NAV_CAP`).
- Back and forward skip, and drop, entries whose window is gone or now lives
  only in a hidden session (`@space_hidden`, or a name in
  `@space_hidden_sessions`: agents stash scratch btop-popup master). A parked
  tab is one example. A window moved to another visible space is followed
  there. Crossing spaces is fine. Landing in a hidden session never happens.
- A client sitting in a hidden session records nothing. Option-X from there
  returns to the last recorded tab. So does a second ⌥W ⌥W on the master agent
  (docs/master.md; `nav.sh last`): a visit there leaves the history as it was.
- If there is nothing to move to, a chip says "nothing to go back to" or
  "nothing to go forward to".
- The sidebar refresh (`notifyutil -p com.mackhaymond.tmux.focus`) comes from
  the existing `session-window-changed[50]` / `client-session-changed[50]`
  hooks, which the move fires. nav.sh posts nothing itself.

## Double-tap: flip to the last tab

Double-tapping hyper (caps lock) or right shift in WezTerm flips to the tab
you were on before this one, in any space. Double-tap again to come back, so
it toggles between the two most recently visited tabs, the way the same
double-tap toggles Arc's tabs with Ctrl+Tab.

- Karabiner (`.chezmoitemplates/karabiner-base.json`) detects the double-tap
  and runs `scripts/double-tap-switch.sh`, which finds the focused client and
  runs `nav.sh last <client>`. `@double_tap_target` picks the flip:
  `global` (the default, this one), `session` (the top row of prefix a) or
  `window` (tmux's `last-window`, this space only, the old default).
- It goes to `<prev>`, the tab you just left, whichever way you left it: a
  click, a key, Option-X or Option-C. After Option-X from B to A, the
  double-tap returns to B (B sits on forward, not on back's end).
- If that tab is closed or now lives only in a hidden session, it falls back to
  the end of the same per-client history as Option-X, which it skips and drops
  the same way. It never lands in a hidden session. From inside one, it
  returns to the last recorded tab.
- Agents, shells and homes all count. A home is a tab you visit like any other,
  and nav records it like any other.
- Unlike Option-X, the flip is a new navigation: the tab you leave goes onto
  back, forward is cleared, and it becomes `<prev>`. That is what makes the
  next double-tap return. A back entry naming the target is dropped first, so
  flipping back and forth does not grow back.
- With nothing to flip to, a chip says "no previous tab".

## Keys in the inbox view

The sidebar has two views, flipped with ⌥V (`@sidebar_view`,
`scripts/sidebar-view.sh`): the INBOX (every space's agents in one list, by
state) and BY SPACE. In the inbox, the keys that walk or leave a tab follow
the inbox's list instead of one space's window order. In the by-space view
every key below does exactly what it did before. The test is
`scripts/inbox-view-lib.sh`'s `inbox_view` (the sidebar's own rule: the
option, trimmed, in any case, says `inbox`), and the same rule as a format in
spaces.conf's ⌥L / ⌥H bindings.

| Key | By space (unchanged) | Inbox view |
|---|---|---|
| ⌘W, ⌘⇧W (prefix x, C-l), the agent menu's x, ⌃S O's c | tmux lands the client (the session's last window, often its home); the last tab of a space asks "close space?" | the client lands FIRST, then the tab closes: the tab it came from, else the next row of the inbox, else the row before it, else tmux's landing. Never the "close space?" box (⌃S O's popup asks none either): the space keeps its home. A split tab survives the close: nobody moves |
| park (prefix H, ⌥W =), snooze (prefix Z, ⌥W 0), prefix v's range close | tmux lands it; a snooze of the last tab asks | the same landing as a close; never the box |
| settle (⌥W -; an agent or a shell) | the next returned agent, else tmux lands it | the next returned agent, else the same landing as a close |
| ⌥L / ⌥H | the next / previous agent (or shell) of this space | the next / previous row of the inbox, across spaces, wrapping; from a tab that is no row (a home), the first / last row |
| ⌘R (prefix k), both views | | on a desk tab (cwd `~/desk` or under it): a new desk tab, as ⌥W / (`desk-new.sh --switch`); in a hidden session: refused with a toast |
| ⌘E, both views | | any agent with hooks (⏎ = the default agent) from a desk tab: a new desk tab, as ⌘R there (`agent-launch.sh go`); in a hidden session: refused with a toast before the launcher opens |
| the double-tap | | unchanged; after a landing it flips between the landing tab and the tab before it |

How it works:

- **The rows.** `agent-ui order --client <tty> [--json]` prints the window
  ids the sidebar lists for that client in its current view and scope, top
  to bottom: NEEDS YOU, PINNED, KEPT, DESK, then WORKING, OPEN and the shells
  (inbox) or each space's cards and shells (by space). Each window once, at
  its first row; no homes, no parked tabs, no folded subagents (an asking
  one's NEEDS YOU card is its row), no dormant space's cards. It is built from
  the same view prep and bands as the sidebar (`layout::prepared`,
  `bands::listed`), from one tmux snapshot. It is BAND order, not what the
  sidebar's height lets it draw: agents folded into one line when rows run
  short (a space's idle line, OPEN's `+N more`, `… N more`) are still listed,
  each at its band position, so ⌥L / ⌥H visit them there.
- **The landing.** `scripts/inbox-nav.sh land <window_id>...` runs before the
  kill or the move, for every client ON one of those tabs (a client anywhere
  else never moves, so closing a tab that is not on screen moves nobody):
  first `nav.sh last <client> --skip "<the windows>" --quiet`, the
  double-tap's own move with the closing tabs read as already gone (one
  history write, in the same command list as the move); with no usable
  history, the next row after the closing tab in `agent-ui order` that is not
  closing too, else the row before it. The tab left becomes `<prev>`; it is
  dead once closed, so the next double-tap skips it and goes to back's end:
  the tab before the landing one. `nav.sh peek-last <client> [--skip ...]`
  prints that target without moving. The client that pressed the key
  (`--client`) lands first; every other client's window is read again right
  before it moves, since landing one client moves another on the same
  session too (one current window per session): one already off the closing
  tabs is left where it is. `agent-ui order` is capped at 1 s
  (`INBOX_ORDER_CAP`); a hung one leaves the landing to tmux.
- **Never off a tab that stays.** The landing comes after every refusal the
  caller can make first (settle's last look; a park's per-window checks, so
  stash.sh lands each tab's clients right before that tab moves; only
  windows that close whole: a split tab keeps its client). A close or park
  refused or failed after the landing leaves the tab on its bar: `inbox-nav.sh
  unland` puts the client back on it (one ordinary move), unless it moved on
  meanwhile.
- **⌥L / ⌥H.** `inbox-nav.sh step next|prev <client>`: one `agent-ui order`
  call and one tmux move per press (about 35 ms with a debug build).

## How it works

`scripts/nav.sh` keeps two global options per client:
`@nav_<key> = "<cur>|<back...>|<forward...>|<prev>"` and a write counter,
`@nav_seq_<key>`. `<prev>` is the tab the client was on just before `<cur>`.
Every write that changes `<cur>`'s window sets it: a recorded move, back,
forward and the double-tap. Only the double-tap reads it.

- **Recording.** The hooks only say who may have moved. The script reads
  where that client is now, so a late or reordered `run-shell -b` hook can
  only record the truth.
- **Cost.** Each hook that fires runs `run-shell -b` once: `sh`, then `bash
  nav.sh`, then one tmux call to read where the client is and its history. A
  second tmux call writes, but only when the client really moved.
  `record session` (the session-window-changed hook) first spends one more
  tmux call on `list-clients`. A switch to another space can fire both hooks,
  and so both runs. Nothing else forks: no subshells beyond capturing those
  tmux outputs. The gates run in the server, so a window change in a hidden
  session or one nobody is looking at runs nothing.
- **Back/forward are not navigations.** The new history (cur = target) is
  written in the same tmux command list as the move
  (`select-window ; [switch-client ;] set-option`; the switch only when the
  target is in another session). When the move's own hooks
  run, they find the client already on `cur` and do nothing. `cur` is the
  per-client marker.
- **No lock.** Every write is a compare-and-set on the counter
  (`if -F "#{==:#{@nav_seq_<key>},<read>}" {...}`). tmux runs one command list
  at a time. A writer that read stale state changes nothing. It retries for as
  long as other writers keep winning (up to 50 in a row), so a burst of
  Option-X presses all land. A retry re-reads only the client and its history.
  The window table is listed again only after a move failed because its target
  vanished (at most 3 times).
- Back first catches up with a move whose hook hasn't run yet, for example a
  click followed at once by Option-X.

## tmux.conf lines

These lines are what `tests/test_nav.py` loads, read from tmux.conf.tmpl once
they are there. Hook slot 30 is unused elsewhere.

```tmux
set-hook -g 'client-attached[30]' { run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh attach '#{hook_client}'" }
set-hook -g 'client-detached[30]' { run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh forget '#{hook_client}'" }
set-hook -g 'client-session-changed[30]' { if-shell -F "#{?#{@space_hidden},,1}" { run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh record client '#{hook_client}'" } }
set-hook -g 'session-window-changed[30]' { if-shell -F "#{&&:#{session_attached},#{?#{@space_hidden},0,1}}" { run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh record session '#{hook_session}'" } }
bind-key -n M-x run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh back '#{client_name}'"
bind-key -n M-c run-shell -b "#{HOME}/.config/tmux/scripts/nav.sh forward '#{client_name}'"
```

## Keys checked

Option-C (`M-c`) is not bound in tmux's root table. Claude Code's Meta keys
don't include it (no `~/.claude/keybindings.json`). zsh isn't in vi mode, and
WezTerm has no Option-C binding. As with Option-X, the root binding takes the
chord from whatever runs in the pane: zsh's emacs-mode `M-c`
(capitalize-word) is lost.
