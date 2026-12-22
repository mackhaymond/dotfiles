# Agent roster (`prefix q`)

A herdr-style list of every agent across every tmux session, in one popup.
It is a **reader**: everything it shows comes from the per-window options the
hook pipeline already maintains (see [agent-tab-indicator.md](agent-tab-indicator.md)).
It keeps no state and runs only while the popup is open.

**agent-ui** (Rust, see [below](#agent-ui)) draws both the Option-W popup
and the CMD+B sidebar. The Python roster that preceded it
(`scripts/agent-roster.py`, prefix q's and CMD+B's fallback when the binary
was missing) was removed on 2026-12-05: without `~/.local/bin/agent-ui`
those keys only say it is not installed, as pin, diff and launch already
did. Its rules live on in agent-ui's modules (comments there still name the
Python function each one was ported from); the script is in git history.

## agent-ui

`~/.local/bin/agent-ui` is one ratatui/crossterm binary for both surfaces:

| Surface | Command |
|---|---|
| Option-W / `prefix q` / `prefix C-q` popup | `agent-ui menu --client <tty> [--tab all\|active\|needs\|working\|idle\|parked]` |
| CMD+B WezTerm sidebar | `agent-ui sidebar [--client <tty>]` (wezterm.lua also passes `--tmux-pane`, `--wezterm`) |
| `prefix a` / `prefix C-a` session picker | `agent-ui sessions --client <tty>` (see [below](#agent-ui-sessions-prefix-a)) |
| screenshot / test render | `agent-ui sidebar --once WxH`, `agent-ui menu --once WxH [--client <tty>] [--tab x] [--select <letter>] [--preview] [--plain]` (read-only: never writes `@agent_key`), `agent-ui sessions --once WxH [--client <tty>] [--query q] [--ansi]` |

- **The agent-ui menu** opens on **All**: every agent, grouped by space in the
  sidebar's fixed by-name order, then by window index. The order never
  depends on state, age or which session you were last in: an agent going
  from working to needs-input keeps its row and only changes glyph and
  colour; rows appear or disappear only when windows do. There is no NEEDS
  YOU section and no duplicate row (only a window linked into two spaces is
  listed under both): a needs-you agent stays in place, its title turns the
  needs colour (yellow; red failed, green done) and its reason shows inline
  (`asks Which deck?`, `perm Bash git push`, `failed`). Parked tabs fold
  into one row at the end, `▪ N parked ⇥`, which opens the Parked filter.
- **Header**: one status line in the top border, `agents · ◉ 1 need you ·
  ◐ 4 working · ○ 6 idle · ▪ 6 parked` (zero counts dropped; when narrow the
  last ones drop whole), plus the filter's name when it is not All
  (`Working ⇥`, click to cycle). A red banner there flags a stalled watcher
  or a gone client.
- **Rows**: `[letter] glyph Title  reason  · here ·  project  age`. The
  letter badge is reverse video on the agent's state colour (needs yellow,
  failed red, working blue, done green, paused violet, idle overlay); a `project/` prefix
  of the title moves to the dim tag on the right (a bare `~/` is dropped);
  `· here ·` marks the window the popup is covering; idle titles are dimmer
  but readable. Short of room the project tag goes first, then `here`.
- **Filters** (Tab / Shift-Tab): All, Active (working or needing you, or a
  prompt just answered), Needs you (agent-jump.sh's queue, in its order),
  Working, Idle (paused agents too), Parked (every parked tab). The sidebar's idle fold opens
  the menu on Idle, its `… N more` rows on All.
- **Paused** (the pause key's stopped agents, [agent-pause.md](agent-pause.md)
  "The paused state"): a state of its own, `⏸` in electric violet (`violet`,
  `#7f6bff`, the same on every surface; it was lavender `#b4befe`) on the
  row's glyph, its letter badge and a `⏸ N paused` header count (between working and idle). Paused is
  the agent-state library's `show` verdict `paused` (contract §3; agent-ui
  derives it from its own snapshot in `status.rs` and reads it through
  `Window::show`); a window still working or asking with the pause flag
  keeps its live state. Never in NEEDS YOU, the Needs you or Active
  filters, never done-green; ranked with the quiet states.
- **Rate-limited** (see [Rate-limited agents](#rate-limited-agents)): a
  paused agent with `@agent_limit`. Its glyph and letter badge are the limit
  mark in peach, the header counts it apart (`󱎫 N limit`, the paused count
  without it), and where an asking row says what it asks it says its limit:
  `limit  resets Tue 1:00 AM`, `limit  resetting`, `limit  reset unknown`,
  with no reset time the indicator's own `@agent_detail` (`Opus limit
  /model to switch`; `model limit` without one), `limit lifted  waiting for
  you`. Listed under Idle with the paused; never Needs you or Active.
- **Initial cursor**: the oldest agent that needs you (the first in
  `agent-jump.sh list` order), else the last agent (where ⌥W would go), else
  the window the popup covers, else the first row. A state change never
  moves it; if the selected row goes away it moves to the nearest surviving
  row, and ⏎ / Space typed before a frame showed that are refused ("that tab
  moved · pick it again"), never retargeted.
- **Pinned**: a pinned agent (the sidebar's PINNED section, [Pinned
  agents](#agent-ui-sidebar-layout-sync-lifecycle)) keeps its row where it
  is and wears a dim pin glyph and its ⌥W digit after the title (`` 2``);
  Space p pins or unpins the selected agent.
- **Preview**: off by default. Space v turns on a strip of up to 10 lines
  under the list, full width, its rule naming `title · session:index · ✳
  claude · ⌥ branch · ~/path`; the pane's tail is captured on a worker
  thread only while it is on.
- **Source**: the crate lives only in the chezmoi source tree,
  `~/.local/share/chezmoi/dot_config/tmux/agent-ui/` (`.chezmoiignore` keeps
  it out of `~/.config`).
- **Build**: `chezmoi apply` runs
  `.chezmoiscripts/run_onchange_after_zz-build-agent-ui.sh.tmpl`, which runs
  `cargo build --release --locked` with `CARGO_TARGET_DIR=~/.cache/agent-ui/target`
  and installs the result to `~/.local/bin/agent-ui` atomically (copy to a
  temp file beside it, then `mv`), so a running sidebar or menu keeps its old
  inode. It re-runs whenever `Cargo.toml`, `Cargo.lock` or any file under
  `src/` changes (a hash of all of them is rendered into the script), or when
  cargo appears on PATH. No cargo: one line, exit 0, and the agent-ui keys
  only say it is not installed.
  A failed build prints cargo's error and exits non-zero, so chezmoi reports
  it; the installed binary is left alone.
- **Rebuild by hand** (ignores the hash):
  `chezmoi execute-template < ~/.local/share/chezmoi/.chezmoiscripts/run_onchange_after_zz-build-agent-ui.sh.tmpl | bash`.
  It is idempotent: cargo is a no-op and an identical binary is not reinstalled.
- **Binding**:
  - tmux checks for the binary once, when tmux.conf is loaded: bindings that
    only say "agent-ui is not installed" (notify.sh) are written first, then
    an `if-shell "test -x …/agent-ui"` block
    re-binds q, C-q and M-w to `display-popup -E -B -w <cap> -h 75% …/agent-ui
    menu --client '#{client_tty}'`. agent-ui draws its own rounded border and
    title, hence `-B` and no `-T`. The width is capped at 100 columns (the
    whole client when narrower) so a row's title, project tag and age stay in
    one glance: `-w '#{?#{e|<:#{client_width},100},#{client_width},100}'`,
    expanded by the binding's `run-shell -C` (display-popup itself neither
    expands formats in `-w` nor accepts a width wider than the client; the
    sidebar's ≡ button asks for `#{client_width}` and applies the same cap).
    After installing or removing the binary, `prefix r`.
  - WezTerm checks at every CMD+B (`io.open`, no fork), so no reload is
    needed; without the binary CMD+B shows a toast saying so.

Why the popup's choice is made at load time (keypress → first frame, private
`tmux -L` server with `-f /dev/null`, one window, a real client in a pty,
`send-keys -K M-w`, until the menu has drawn the window's name; send-keys
round trip subtracted; 20-50 runs each at load 6-10, 2026-10-08):

| Binding | median | min |
|---|---|---|
| the retired python roster (for scale) | ~41 ms | ~39 ms |
| agent-ui, chosen at config load (**used**) | ~8-13 ms | ~7 ms |
| agent-ui via `if-shell -F '#{@agent_ui}'`, option set at load | ~11-14 ms | ~6 ms |
| agent-ui via `if-shell "test -x …"` on every press | ~11-17 ms | ~9-12 ms |
| agent-ui via `run-shell "test -x … && tmux display-popup …"` | ~19-20 ms | ~15 ms |

tmux 3.7 formats cannot test for a file, so a per-press check needs a fork:
`if-shell` with a shell command costs a `/bin/sh` (+2-4 ms), and plain
`run-shell` a `zsh -c` plus a tmux client (+~10 ms). `if-shell -F` on an
option set at load is no cheaper than binding the right command at load, and
just as stale. The test server has one window; on the real one (169
windows) the first tmux snapshot takes longer, the same for every variant.

agent-ui menu keys:

| Key | Does |
|---|---|
| **Option-W**, or `prefix q` / `prefix C-q` | open the menu |
| an agent's **letter** (`a s d f g h j k l q w e r t y u i o p z x c v b n m`, capitals too) | go to that agent at once and close; the letter is its lifetime `@agent_key` (see [Letter keys](#agent-ui-menu-letter-keys)) |
| **`;`** then a letter (an **overflow key** `;a`, past the 26) | go to that window at once and close; Esc, a digit or another `;` after the `;` cancels only the `;` (the key bar says `; a–z go to ;a–z  esc cancel` meanwhile) |
| **Option-W** inside the menu | go to the [last agent](#last-agent) (so ⌥W ⌥W flips between two agents); with none, close |
| ↑ / ↓, C-p / C-n, PgUp / PgDn, Home / End, wheel | move (`j` / `k` are letters now) |
| ⏎ | go to the selected row (a parked tab comes back via `stash.sh unstash`; the `▪ N parked` row opens the Parked filter); a click selects, a second click goes |
| Tab / Shift-Tab | cycle the filter: All, Active, Needs you, Working, Idle, Parked |
| `/` | search title, session, `session:index`, detail and path as you type (letters and digits type); ⏎ goes to the selected match; Esc leaves and clears it (a second Esc closes); Backspace on an empty query leaves it |
| Space | the actions strip for the selected row, in the footer; the next key runs one, Esc cancels: `p` pin / unpin (the sidebar's PINNED section, at once, no y/n; the strip says which), `s` park (`stash.sh stash`, after y/n), `x` close the agent's pane through `closed-tabs.sh` after y/n (CMD+Z undoes it; on a parked row: discard via `stash.sh kill-many`), `d` its uncommitted diff in a popup (any row, parked too: the menu closes, and `agent-ui diff --after <menu pid>` opens it once the menu's popup is gone; see [Agent insight](#agent-insight-srcinsightrs)), `v` preview strip on/off (was `p`), `r` restart the watcher, ⏎ go. A parked row offers neither `p` nor `s`; a pending space's claude (the hidden `pending` session, building a space) no `s` (it is in no space yet: the park would only refuse). A Claude agent waiting on a permission prompt offers `y` allow and `n` deny first (at once, no y/n: see [Answering a permission prompt](#answering-a-permission-prompt-srcanswerrs)) |
| Option-S / Option-X | next tab that needs you (agent-jump.sh) / one step back through the tabs you were on (nav.sh, the same Option-X as everywhere: [nav.md](nav.md)), and close. When CuaNotch's `keyJumpToNeedy` is opt+s (this machine's setting), CuaNotch owns Option-S, so while it runs only Option-X reaches the menu |
| Esc / C-c | close |

The menu also closes by itself when the client is moved to another window
by someone else while it is open (CuaNotch's Option-S jump, a tab click):
a refresh that finds the client's row on a different window than at open
ends it rather than leave the popup stale over the new window. A missing
client row never counts, and the menu's own park/close of the client's
window is followed, not closed on.

Related keys: **Option-S** jumps to the next thing that needs you
(scripts/agent-jump.sh). **Option-X** / **Option-C** go back / forward through
every tab the client has been on, a jump included (scripts/nav.sh,
[nav.md](nav.md)); the menu's Option-X and the sidebar's `⤺ back` button run
the same `nav.sh back`. `prefix D` still undoes a whole run of jumps in one
step (agent-jump.sh `back`). When CuaNotch's
`keyJumpToNeedy` is opt+s (this machine's setting), CuaNotch owns Option-S as
a global macOS hotkey and tmux's `bind -n M-s` (`agent-jump.sh next`) is the
fallback, firing only when CuaNotch isn't running or hasn't claimed the key.
CuaNotch merges tmux's queue (`agent-jump.sh list`, which includes the
client's own window) with its own rows (Codex / Claude desktop) and picks one.
It skips the client's current window only while WezTerm is frontmost. For a
tmux target it runs `agent-jump.sh jump <client_tty> <win> <session>` (exit
codes and the full contract are in the script header) and activates WezTerm.
A `jump` onto the window the client already shows returns 0 and clears its
tint. `jump` records the same back-chain as `next`, even when two jumps race,
so `prefix D` still returns to where the jumps began; Option-X steps back from
a CuaNotch jump like from any other move. `prefix d` /
`prefix C-d` are always tmux's `next`.

## agent-ui sessions (`prefix a`)

The session picker, a port of `scripts/mru-session-switch.sh` (bash + fzf,
with `preview_session.sh`), which stays bound as the fallback when the binary
is missing (the agent-ui `if-shell` block re-binds `a` and `C-a`,
`display-popup -E -B -w 60% -h 75%`).

- **Rows**: sessions by `session_last_attached`, newest first (ties by name,
  like the script's `sort -k1,1nr`), minus the client's own session and
  hidden ones (`@space_hidden`, or a name in `@space_hidden_sessions`). Each
  row: the name, then the agent rollup exactly as the script's `decorate()`
  computes it from `@agent_show`: a ● in the colour of the most urgent
  window (failed red > needs-you yellow > done green > working pink > idle
  overlay; a child counts only while it asks or failed), then
  `N needs you · M working` or `N idle`. The dot does not pulse (the
  script's static colours, not the core's `dot_color`). Unit tests run the
  script's own `decorate()` and list pipeline (tmux faked) and diff them.
- **Filter**: typing matches the NAME only (never the rollup, so a new name
  like `work` can't hit "2 working"), case-insensitive: exact, then prefix,
  then substring, then subsequence; MRU order within each. The first match
  is selected. ↑/↓, C-p/C-n, C-k/C-j move; Backspace, C-u (clear), C-w
  (word). Esc or C-c closes (Backspace on an empty query does not: an extra
  Backspace while fixing a typo shouldn't close the picker).
- **⏎**: a match → `switch-client -c <tty> -t =<name>`. No match: an empty
  query closes; `scratch` closes; an invalid name (not `^[A-Za-z0-9_-]+$`)
  shows the script's message inline and stays open; an existing session
  (typed in full, e.g. `stash`) is switched to; anything else asks inline,
  "Create and go to [name]? Y/n": ⏎, y or Y runs `new-session -d -s <name>
  -c ~` and switches, any other key goes back to the list.
- **Preview**: the bottom rows of the selected session's active pane
  (`capture-pane -ep -t =<name>:`), coloured, in the lower ~70%; captured on a
  worker thread 40 ms after the selection settles, then every second.
- **Speed and typed-ahead keys**: raw mode is entered first thing, with
  `TCSANOW` (crossterm's `enable_raw_mode`; `TCSAFLUSH` would drop them), and
  the reader thread starts at once, so nothing typed after the key that
  opened the popup is lost. Bytes that arrived while the tty was still
  cooked (counted with `FIONREAD` on entry) went through ICRNL, so their LF
  is Enter. Then ONE tmux call (the core snapshot), the queued keys are
  applied to the loaded list (an early ⏎ acts on the filtered rows), and the
  first frame is drawn. `AGENT_UI_SESSIONS_TRACE=<file>` appends
  `first_frame_us`, `done_us <outcome>` and `cooked_bytes` lines.

Measured 2026-10-09 on a private `-L fastpick` server with a real client
(4 sessions), F12 bound like `prefix a`:

| | old (bash + fzf) | agent-ui sessions |
|---|---|---|
| key → list on the client's screen | 70-88 ms | 21-42 ms (the menu: 21-24 ms on the same harness) |
| first frame, in-process | — | 5.5-13 ms |
| "beta" ⏎ typed 1, 2, 5 ms apart (one control-mode client) | 0/10 landed each | 10/10 each |
| "beta" ⏎ typed 5 / 15 ms apart (a `send-keys` process per key) | 20/20, 20/20 | 20/20, 20/20 |

Keys that reach tmux before the popup exists at all (the same `send-keys`
command as the opening key) still go to the pane underneath: tmux routes
them before the binding's popup is created, for either picker.

## Number keys

### agent-ui menu: letter keys

The agent-ui menu takes no number keys any more: every listed agent owns a
home-row-first **letter** for its whole life, drawn as a badge at the start
of its row, and pressing it goes there at once (no second key, no wait).
Shells draw from the SAME pool (one set of letters for agents and shells,
`menu::letters::lettered`): the menu lists only agents, but a shell's
letter pressed there still goes to that shell.

- **Who has one**: every agent window (an `@agent_state`, in a shown
  session: not parked, not in `agents`/`scratch`/`btop-popup`),
  idle ones included, AND every shell of every space (a window without an
  `@agent_state` in a session that is not `@space_hidden`). Never a space's
  home window (`@space_home`: the space itself, reached by ⌘N), never a
  parked tab. A window linked into two sessions is one window (one letter,
  keyed by window id). A window keeps its letter for life across the
  shell/agent change: a shell where claude starts stays listed, and so does
  an agent that exits back to its shell.
- **One assignment, two UIs**: the menu and the CMD+B sidebar both call
  `menu::letters::of_view` (snapshot + unscoped view + their own in-flight
  `KeyMemo`), so every open menu and sidebar shows and writes the same
  letters from the same snapshot; a write tmux already shows is never sent
  again, and two writers that raced converge on the next refresh (a
  duplicate goes to the lower window id). spaces.conf's ⌥W `jump` table
  reads the same `@agent_key`, for agents and shells alike (never a home).
- **Alphabet**, in hand-out order: `a s d f g h j k l q w e r t y u i o p z
  x c v b n m` (26), then the 26 **overflow keys** `;a ;s ;d … ;m` in the
  same order (two keystrokes: ⌥W `;` then the letter, spaces.conf's
  `jump2` table; in the menu `;` then the letter). Every single letter is
  handed out before any overflow key, agents still before shells. The type
  is `menu::letters::Letter` (`Single(c)` / `Overflow(c)`); `@agent_key`
  holds `a` or the two characters `;a`. A badge is always 3 cells: ` a `
  for a single as ever, `;a ` for an overflow key (its letter in the same
  column as a single's). An overflow holder keeps its key for life like any
  other: it is NOT moved to a single letter that frees up later (that goes
  to the next newcomer); lifetime stability beats a shorter key. The
  menu's key bar says both ranges (`a–m ;a–f  go`). Past 52 windows a row
  has no badge but is still navigable.
- **Stored** on the window as the tmux user option `@agent_key`, read in the
  same snapshot as everything else (no extra tmux call). On each refresh
  (`menu::letters::assign`): a window whose `@agent_key` is a valid letter
  keeps it, unless another listed window holds it too, where the lower
  numeric window id wins and the other is reassigned (an overflow `;a` and
  a single `a` are different keys); every window without a valid key (junk
  such as `;;`, `;A`, `ab` included) takes the lowest free one in hand-out
  order (singles, then overflow), windows taken
  in DISPLAY order (spaces in ⌘N order, then by name; in each, its agents by
  window index, then its shells). A letter whose holder is no longer listed
  (closed, parked, made a home) is free at once; if an unlisted window
  still carries a letter a listed window now holds, its stale `@agent_key`
  is unset, so it gets a free letter (not its old one back) when it
  returns. A parked window whose letter nobody took gets it back on
  unpark. Readers that care only about agents (tmux-mcp, the
  tmux-workspace recipes) trust `@agent_key` as an agent's only while
  `@agent_state` is set: a key without a state is a shell's letter.
- **Writes**: the frame shows the assignment immediately (in memory); only
  when it differs from what tmux stores does the menu (or a live sidebar)
  send ONE batched
  command (`set-option -w -t @id @agent_key x \; set-option -wu -t @id2
  @agent_key …`) from a background thread, never blocking a frame. A write
  in flight is remembered (`KeyMemo`): it counts as the window's key until a
  snapshot shows it, and is never re-sent each tick. `--once` never writes.
- **What a letter resolves against**: the frame ON SCREEN. Each letter maps
  to the window that held it when the frame was drawn (its first row on
  screen, else its first row in the All order, so a letter whose row is
  scrolled off or on another filter still goes; a shell, which has no row,
  goes to the shell in its space). If that window closed and a
  newcomer took its letter before the next frame, the key still means the
  old window (the jump fails and says so), never the newcomer. A letter
  nobody holds says "no agent on k".
- The key bar shows the range in play in alphabet order, e.g. `a–j  go`.
- `menu --once … --select <letter>` selects that agent's row.

Neither the menu nor the sidebar draws the sticky slot numbers below any
more: the sidebar shows the letters too (see
[agent-ui sidebar](#agent-ui-sidebar-layout-sync-lifecycle)). The slots are
still computed (the watcher stamps `@agent_slot`, `view::assign_slots`) and
documented here because `agent-ui dump` carries them.

### agent-ui: sticky slots

In agent-ui every number is an agent's **slot**, not a row position, and it
sticks to the agent (no UI draws it now; the sidebar and the menu use the
letters above).

- **Who has one**: the ACTIVE set only, exactly the menu's Active tab:
  working (running, a workflow or cua out), needing you (failed,
  needs-input, done without a workflow: agent-jump.sh's queue), or a prompt
  just answered ("idle AND @agent_pending is an epoch no older than 600 s",
  the watcher's rule: you went to answer it and its turn has not resumed
  yet; a junk or empty stamp never counts, and once the stamp is 601 s old,
  say after answering No, the agent is plain idle and lets its number go),
  in a session outside agent-jump.sh's `EXCLUDE` (agents,
  stash, scratch, btop-popup). The answered agent stays on the Active tab
  with its number (drawn as idle `○`) and is never folded into the
  sidebar's idle line, so jumping to a question never costs it its number;
  it is NOT in NEEDS YOU, which stays byte-identical to `agent-jump.sh
  list`. Other idle agents, parked tabs and plain windows have none and
  show no number.
- **How numbers are given** (agent-tab-watcher.sh stamps `@agent_slot`;
  agent-ui computes the same thing from the same snapshot, `view::assign_slots`,
  so a new agent is numbered in its first frame instead of up to a second
  later): an Active agent keeps its valid stamp (`^[1-9][0-9]{0,8}$`; on a
  duplicate the lower numeric window id keeps it); a stamp on an agent that
  is no longer Active is ignored, its number free at once; every Active agent
  without one takes the LOWEST free number, in (session name in plain BYTE
  order, so `Zeta` before `alpha`; window index; numeric window id) order. A
  window linked into several sessions sorts by its byte-smallest non-hidden
  session and that link's index. The watcher sorts exactly the same way, so
  the two always agree. Nobody else's number ever changes: with 1-4 held, 3
  going idle frees 3, and 1, 2 and 4 stay put; the next agent to become
  active takes 3.
- **Provisional numbers stick** (`view::SlotMemo`, one per menu / sidebar
  process): an Active agent shown before the watcher stamped it keeps the
  number it was first shown with until it is stamped or leaves the Active
  set. A later arrival that sorts before it takes the next number free of
  both the stamps and those remembered numbers, never its number. A valid
  stamp always wins over the memory (if it differs, the stamp is adopted;
  rare, since the hook stamps synchronously). `--once` renders have no
  memory and show the watcher's assignment exactly.
- **Labels**: zero-padded to the digit count of the HIGHEST slot held,
  across everything, not just the rows on screen. Up to 9: one digit
  (`1`…`9`). Once any slot is 10 or more, every label is two digits (`01`,
  `03`, `12`) and a number is complete after two keys. Equal widths keep the
  set prefix-free, so nothing waits on a timer; a bare `0` is never a label.
  A window linked into two sessions shows the same number on both rows.

**Sidebar**: no longer draws slots (nor the space-scope 1-9 ordinals;
Command-N still goes by position): every agent row, shell row and NEEDS
YOU card starts with the window's [letter](#agent-ui-menu-letter-keys)
badge instead.

Known limit: two unstamped agents that first appear in the SAME frame are
numbered together in fill order; the watcher numbers them the same way.
Once a number is shown, it stays (above).

## Mechanics

The menu's plumbing (`src/tmux.rs`, `src/actions.rs`, `src/menu/keys.rs`,
`src/text.rs`; first written for the Python roster and ported with its
tests).

- Bound through `run-shell -C`, because `display-popup` does not expand
  formats in its command and the menu has to be told which client opened it
  (`--client #{client_tty}`). See [Launch speed](#launch-speed).
- Each refresh, and before the first frame: ONE tmux call,
  `list-windows -a -F … \; list-clients -F …` (US-separated fields; client
  rows are tagged). The needs-you order, the client's current window, each
  session's current window and its active pane's cwd (the branch), and the
  `@agent_kind` / `@agent_detail_kind` / `@agent_detail` options all come
  out of that one snapshot.
- Moves go through `agent-jump.sh goto|next`: `select-window` then
  `switch-client`, so the visit discharges the tint like a tab click does.
- `x` finds the agent's pane by TTY, the way the watcher does: `list-panes`
  (`pane_id`, `pane_tty`, `pane_active`) plus one `ps -ax -o tty=,comm=`, run
  only on `x` (and for the preview) and only for a split window, matching a comm of
  `claude`, `codex`, `opencode`, `copilot`, `agy`, a grok one (`GROK_COMM`:
  `^grok(-(macos|linux|windows)-[a-z0-9_]+)?$`, `grok` or the real binary's
  `grok-macos-aarch64`; never its other symlink `agent`) or a bare version
  like `2.1.291`.
  `pane_current_command` is not used: codex launched through npm shows there
  as `node`. The window's `@agent_kind` steers it (`pick_agent_pane`'s
  `kind`, in `actions.rs`): an `opencode`
  pane counts only in an opencode window, so `opencode serve` split beside a
  Claude is never what `x` closes, and a `grok` pane only in a grok window
  (`grok -p` and `grok sessions` share the TUI's comm, and only the comm is
  read here), and likewise a `copilot` / `agy` pane only in a window of that
  kind (`copilot -p`, `agy --print`; `MARKED_KINDS`); among several agent panes the one whose
  comm matches the kind (`comm_kind`: codex, opencode, grok, copilot, agy, else claude) wins
  before the active-pane fallback. A one-pane window closes that pane; a
  split window where no pane runs an agent, or several do and neither the
  kind nor the active pane picks one, is refused ("can't tell which pane is
  the agent · close it from the tab") rather than guessed at.
- Keys: a read that ends in a bare ESC or a cut-off sequence (`ESC [`,
  `ESC [1;`) waits 25 ms for the rest; only silence makes a lone ESC close the
  popup. Alt+key is ignored, and UTF-8 is decoded incrementally across reads.
- The y/n after `x` / `s` has to come in a later read than the key that asked
  (a paste or a fast "sy" never confirms itself), and `y` re-checks the
  window: if it was closed, parked or unparked in between, nothing runs and
  the footer says so.
- Every line is clipped to one cell short of the popup width (emoji and VS16
  sequences count as two cells), so nothing autowraps.
- Watcher health: the mtime of `$TMPDIR/agent-tab-watcher.$UID.pid`, which the
  watcher restamps every tick. Older than 30 s (ensure_watcher's grace) shows
  a red banner; `r` respawns the watcher the same way `prefix r` does.
- Drawn in truecolour (`src/palette.rs`), not curses: inside tmux, curses only
  gets the 256-colour palette, and these hues have to match the tab bar and
  CuaNotch exactly. The pulse reads `@agent_blink`, so it beats in step with
  the tabs.

### Last agent

The data behind "Option-W Option-W jumps to the last agent" (a Cmd-Tab tap).
tmux keeps two GLOBAL options, each a window id (`@12`) or empty:

| option | meaning |
|---|---|
| `@agent_mru_cur` | the agent window a client most recently landed on |
| `@agent_mru_prev` | the agent window landed on before that; never equal to cur |

- **Agent window** = `@agent_state` is set. It is the one marker present on
  every live Claude/Codex/OpenCode/Grok window, idle ones included: the hooks write it and
  the watcher seeds `idle` for any agent process it finds without one, and its
  GC unsets it when the agent is gone (the same field the roster and
  agent-jump.sh filter on). `@agent_kind` would mostly work too, but it is a
  side field, never the presence test.
- **Landing** on agent window W: if W differs from cur, prev := cur and
  cur := W. Landing on a non-agent window changes nothing, so
  agent → shell → agent still pairs the two agents.
- **Landed** means W is now some client's current window
  (`#{window_active_clients}` non-zero). A `select-window` in a session no
  client is looking at records nothing until a client switches there.
- **The window being left is handled first.** A window can become an agent
  while the client sits on it (claude started in a shell tab), so landing on
  it recorded nothing. The internal option `@agent_mru_here` holds the window
  of the last landing, agent or not. On every landing, if `here` is now an
  agent and isn't cur, it is pushed first (prev := cur, cur := here), and
  then the landing rule runs. So B → shell → (claude starts) → B gives cur=B,
  prev=that window, however you leave it (the menu, Cmd-N, switch-client).
  `@agent_mru_left` holds that step's intermediate value. Readers ignore both
  options. `window_last_flag` / `client_last_session` are not used, because
  after kill-window, or agent-jump's select in a session the client isn't
  on, they name windows the client never looked at.
- A burst of selects in one command list runs the hooks after the whole list,
  so the windows passed through record nothing and the chain stays
  consistent. A killed `here` is simply not found, so it is never pushed.
- Kept by `session-window-changed[2]` and `client-session-changed[2]` in
  tmux.conf.tmpl, one identical `{ … }` block of `set -gF` commands each: no fork, no
  watcher tick, so it is current the instant the client moves. Not
  `after-select-window`: that one also fires for a no-op select and then
  expands `#{window_id}` against the client's OLD session (the trap noted at
  the clear-current hooks). `session-window-changed` fires only on a real
  change of a session's current window (select / next / previous /
  last-window, a tab click, Cmd-N) and `client-session-changed` covers a
  `switch-client` (agent-jump.sh, the menu's go) into a session whose current
  window stays put.
- A closed window's id can linger in either option; the reader treats an id
  that isn't a listed agent as absent.
- Tests: `tests/test_agent_last.py` (throwaway `-L` server with `-f
  /dev/null`, sources only these two hook blocks, attaches one client from a
  pty it opens itself).
- Check it live: `tmux show -gv @agent_mru_cur; tmux show -gv @agent_mru_prev`.

## WezTerm strip (`CMD+B`)

An always-visible agent list in a narrow WezTerm split beside the tmux pane:
on the right by default, or the left with `STRIP_SIDE = "Left"` in
wezterm.lua. `CMD+B` (wezterm.lua) opens it, and closes it again if the tab
already has one. It runs `~/.local/bin/agent-ui sidebar` (see
[agent-ui](#agent-ui)); without the binary CMD+B only shows a toast saying
it is not installed. The sidebar starts each agent row, shell row and NEEDS
YOU card with the window's lifetime letter, the same one the menu and ⌥W
use (see [letter keys](#agent-ui-menu-letter-keys)), and replaces the tmux
status line while it is open. Its layout (status block, NEEDS YOU, agents
and shells by space, the dock; no log), its sync (Darwin notices, not a
poll) and its lifecycle (it leaves when its tmux client does) are in
[agent-ui sidebar](#agent-ui-sidebar-layout-sync-lifecycle). This section
covers the WezTerm side and the rules the sidebar shares with the menu.

- **Scope** (`view::Scope`, `ViewModel::apply_scope`; global option
  `@strip_scope` = `space` | `active` | `all`, `active` between the two in
  ⌥⇧V's cycle, see [Dormant spaces](#dormant-spaces-layoutrs-dormant-spaces-sidebarfoldrs)).
  Unset, the scope is `space` when `@spaces` is `on` (exactly `on`,
  spaces.conf's test), else `all`. The scope in effect is `all` whenever the
  client's session is unknown, one of the hidden ones (`agents`,
  `scratch`, `btop-popup`) or `stash`, none of which is a space. In space
  scope the header's counts are that session's and the agents section
  (`agents  this space`, else `by space`) holds only the client's session's
  rule and rows (its agents and shells); every row keeps its letter badge,
  and NEEDS YOU, the spaces list and parked stay global, so an agent needing
  you in another space still surfaces. **Shells**: with `@spaces` on, a
  window without `@agent_state` is never an agent row (shells are rows of
  their own under each space's agents); with it off, the current window
  stays a row even as a plain shell. The scope KEY is **Option-Shift-V**
  (`ESC V`, as tmux's root `M-V` since 2026-12-04); **Option-V** (`ESC v`,
  as tmux's `M-v`) flips the VIEW instead (`@sidebar_view`, see
  [The inbox view](#the-inbox-view-sidebar_view-layoutinboxrs-bandsrs)).
  The AGENTS header's scope word (once a client is known, else the
  ` agents` / ` space` title) toggles it too, with `set-option -g
  @strip_scope`, so every sidebar and the next CMD+B agree; on failure the
  old scope is kept and `couldn't set @strip_scope` shown. A `@strip_scope`
  set from outside (tmux's `M-V`) shows at once when the binding posts the
  focus notice (see [agent-ui sidebar](#agent-ui-sidebar-layout-sync-lifecycle)).
  The inputs cost no extra call: the client rows of the one `list-windows \;
  list-clients` call carry `#{session_name}`, `#{@spaces}`,
  `#{@strip_scope}` and `#{@space_hidden}` (a client-context format falls
  back to the global session options); any client's row supplies the
  options when the sidebar's own client is missing. Spaces off and
  `@strip_scope` unset: frames byte-identical to before (`tests/sidebar.rs`
  `once_follows_the_scope_options` checks unset → set → unset).
- **Shapes and colours** (shape and colour both carry the state, herdr's
  rule): failed red `✕`, needs-input yellow `◉`, done green `✓` (finished and
  unseen; a visit discharges it), working `◐` pulsing pink/blue on
  `@agent_blink` (the window you are on stays blue), paused violet `⏸`
  (steady), idle grey `○`; workflow teal `⚙` and computer use blue `◎` pulse
  like the tab glyphs (`model.rs` `Cat::glyph` / `Cat::hue`). The hex values
  are `src/palette.rs`'s `HEX`, the tab bar's (tmux.conf.tmpl's palette
  note). A dim `✳` (Claude), `⬢` (Codex), U+F489 (OpenCode, Nerd Font
  nf-oct-terminal), `✦` (Grok Build, U+2726, one cell) or the AgentMarks
  logo of GitHub Copilot CLI (U+10C108) or Antigravity CLI (agy, U+10C118;
  `HARNESSES`' glyphs, one cell through WezTerm's fallback font) follows the
  state when `@agent_kind` is set (`model::kind_glyph`). Titles: `project/`
  is kept only if it fits whole in a third of the width, else the title gets
  everything (`text.rs` `fit_label`).
- **Branch** (`src/git.rs`): dim `⎇ name` after the session name, when it
  fits. Read from the session's current window's active-pane cwd by walking
  up to `.git`: a directory is the git dir, a file (worktree, submodule)
  points at it with `gitdir:`; `HEAD` gives `ref: refs/heads/<name>`, or a
  detached sha (shown as 7 chars). Pure file reads, no `git`; cached per cwd
  for 30 s. It can never stall a frame:
  - nothing at or under `/Volumes`, `/Network`, `/net`, `/home` is read
    (`REMOTE_PREFIXES`; an SMB share whose server dropped would hang a stat
    for the network timeout). A local disk under `/Volumes` shows no branch
    either; a mount table or `statvfs` check was not used because `statvfs`
    itself can hang on a dead mount and `mount` is a fork;
  - `.git` files and `HEAD` are read only if they are regular files, checked
    with `fstat` on a descriptor opened `O_NONBLOCK` (`read_small`), so a
    FIFO named HEAD is refused instead of blocking `open()` forever;
  - each read runs on a worker thread and a frame waits for it at most 50 ms
    (`BRANCH_WAIT`). A read that takes longer finishes on its own; until
    then, and for 10 minutes (`BRANCH_SLOW_TTL`), that cwd keeps its last
    branch (or none) and starts no new read.
- **Focus**: clicking a pane makes WezTerm focus it (and, with the default
  `swallow_mouse_click_on_pane_focus = false`, still delivers the click), and
  every CMD shortcut in wezterm.lua is a `SendKey` to the ACTIVE pane. So each
  click first hands focus back, `wezterm cli activate-pane --pane-id <tmux
  pane>`, then moves. Any key that lands in the strip anyway is forwarded to
  the tmux pane (`wezterm cli send-text --no-paste`) and focus handed back, so
  a CMD+T typed at the wrong moment still reaches tmux. The keys kept are
  Option-V (`ESC v`, the view) and Option-Shift-V (`ESC V`, the scope;
  `take_scope_keys`). Mouse reports never
  count as typing, not even one cut in two by the 25 ms ESC wait (both
  halves are dropped). If focus cannot be handed back (two `activate-pane`
  failures with a re-resolve between them), the strip says
  `couldn't focus tmux · click it`.
- **Which tmux client**: `wezterm cli list --format json` → the pane in the
  strip's own tab (`$WEZTERM_PANE`) that is not the strip and whose `tty_name`
  is an attached tmux `client_tty` (preferring the pane CMD+B was pressed in,
  passed as `--tmux-pane`). Resolved at start; while there is no such client
  (shown as a dim `no tmux client` line) it retries at most every 5 s, and an
  `activate-pane` that fails re-resolves once. A failed `wezterm cli list`
  keeps the client and pane it already had.
- **Toggle** (wezterm.lua `toggle_strip`): the strip is recognized by the user
  var it sets on start (OSC 1337 `SetUserVar=agent_strip=1`), by its title
  `agent-strip`, or by the pane id recorded in `wezterm.GLOBAL` when it was
  split off (covers the moment before the sidebar paints, so a fast double
  CMD+B cannot stack two). Open: if `io.open` finds `~/.local/bin/agent-ui`
  (`agent_ui_installed`),
  `pane:split{direction=<STRIP_SIDE>, size=<width>, top_level=true, args=strip_argv(pane)}`
  (`agent-ui sidebar --tmux-pane <id> --wezterm <exe>`), then the tmux pane
  is re-activated; without it, a toast (`window:toast_notification`) and no
  split. Close: `wezterm cli kill-pane` in the background (the Lua Pane has
  no kill, and CloseCurrentPane would close the active pane, i.e. tmux);
  the sidebar exits quietly on the SIGHUP.
- **Absolute paths**: WezTerm launched from the Dock has a thin PATH, so the
  split runs agent-ui by its full path,
  sets `PATH` to Homebrew's bin + the system dirs (agent-jump.sh and stash.sh
  call `tmux`), sets `LANG` / `LC_CTYPE` to `en_US.UTF-8` (a Dock launch has
  no locale, and the strip is all box-drawing and state glyphs), and passes
  `--wezterm <executable_dir>/wezterm`.
- **Window size**: while the strip is open the tmux client is 35 columns
  narrower (34 + the split line); tmux resizes the window as for any terminal
  resize, and it grows back when the strip closes. Compact and rail (below)
  give most of that back.
- **Width modes**. Three:

  | mode | cols | rows |
  |---|---|---|
  | `full` | the remembered width (34 the first time) | the full layout ([agent-ui sidebar](#agent-ui-sidebar-layout-sync-lifecycle)) |
  | `compact` | 24 (`STRIP_COMPACT_COLS`) | blocks of cards: a letter cap, the short name (below) |
  | `rail` | 4 (`STRIP_RAIL_COLS`) | letter caps only |

  **Compact's look** (`sidebar/layout/compact.rs`; "readability and
  separation"). NEEDS YOU, PINNED and each space are one BLOCK each, every
  row on the panel colour, with ONE blank row on the terminal's colour
  between two blocks; the usage row (top) and the dock (bottom) sit on the
  terminal's colour too, a blank row between them and the nearest block.
  No rule glyphs: a block's first row is its header, ` needs you` (yellow;
  red while a failure waits), ` pinned` (dim), or a space's: its number in
  the 3-cell cap column, bold in the space's colour, then its name in bold
  (a long name wraps onto a second row at a hyphen or space while rows
  allow, else is clipped with `…`). The client's own space is marked by a
  SOLID number cap (dark ink on the space's colour, red while the prefix is
  armed), as in the dock. A card says three things only: the nav key, the
  title, and the state, and the state is COLOUR, never text: no wait, no
  age, no `✓` `✕` `⏸`, no kid count. Every row of an active card (working,
  asking, failed, done, paused or rate-limited; NEEDS YOU's cards too; done
  is green only until you go to it, as it leaves NEEDS YOU, after which it
  is a plain idle card however fresh the finished turn) sits
  on a tint of its state's colour (17% or 27% over the panel, alternating
  card by card so two neighbours of one state read as two), with a solid
  3-cell cap in that colour on its first row and a bold name; the cap
  column is blank under the letter, so wrapped lines sit under the name,
  and a name that fits is one row. A WORKING agent's cap BLINKS, in step
  with the full layout's (one second solid, one second the bare letter in
  the working blue on the card's tint; the rail's cap blinks too): the
  only thing that animates, and the frame asks for redraws only while such
  a card is on screen. An idle agent (pinned too) has no fill and no tint,
  a quiet letter and a plain, dimmer name. Shells (`❯ j f e`) and folded
  idle agents (`○ g h`) are bare letters; the dock's other spaces bare
  digits in their colours, PARKED's count dim. The client's own agent's
  card is
  lifted (`tile_me`; when active, its state's tint over `tile_me`, the
  brighter card of that colour); ⌥W armed inverts every cap (steady). Every row of a card goes
  to its agent, a header row to its space, a gap row nowhere. Short of
  rows, in order: idle cards (and a long space name) go to one line; the
  gap rows go; the headers go; each space's idle agents fold into one row
  of caps; every card goes to one line; then the least urgent rows give way
  to `+N more`, NEEDS YOU last. Rows a step leaves over are given back (a
  cut name's next line first); the gap rows are the one thing kept while a
  name is cut, until their step. The rail keeps its own look (no blocks,
  idle caps a quiet tint).

  The mode belongs to the tmux WINDOW the strip's client is on, so hopping
  windows changes it. **Auto**: `compact` while any pane of that window has
  the pane option `@pdfpane` (pdfpane.nvim's sixel PDF split sets it) or
  `@sidebar_compact`, else `full`. Other wide viewers can opt in by setting
  `@sidebar_compact 1` on their pane, then posting the focus notice
  (`notifyutil -p com.mackhaymond.tmux.focus`; nothing else wakes the
  sidebar for a pane option, so it would wait for the 5 s fallback), and the
  same when they clear it. **Pin**: the window option
  `@sidebar_mode_pin` = `full` | `compact` | `rail` overrides auto.
  **⌘⇧B** (WezTerm `\e[9142~`, tmux `User29`, bound above spaces.conf's
  `%if`, so spaces on or off) runs `agent-ui sidebar-mode cycle --client
  <tty>`: one step full → compact → rail → full from the mode in effect,
  pinned; a step that lands on what auto would pick drops the pin instead,
  so the window follows its panes again. Without agent-ui, ⌘⇧B only says so.
  **The resize**: agent-ui sets the user var `agent_strip_mode` (OSC 1337
  SetUserVar, `full|compact|rail`) from inside the strip, written and
  flushed the moment the mode switches (before the rest of that refresh
  and before the frame). Every change applies AT ONCE, with no settle: a
  window hop, ⌘⇧B, a PDF opening or closing. A fast burst of hops may
  resize at each one (accepted: the switch must be instant); a read that
  wants the mode already shown changes nothing. The read: on the focus
  notice (its own notify fd), ONE `display-message -c <client>` of the
  window's pin and wideness, before the notice's 12 ms debounce
  (`App::probe_mode`); then every refresh's snapshot, first thing after it
  (`App::follow_mode`).
  wezterm.lua's `user-var-changed` handler sizes that pane: compact / rail
  to their constant, full to the width that strip had when it left full
  (else the remembered one). When the strip's tab is the active tab of the
  GUI window the handler is given (compared by `tab_id`, under pcall), by
  `window:perform_action(wezterm.action.AdjustPaneSize { dir, n }, strip)`
  in the GUI process: no process spawn, no mux socket round trip.
  Otherwise (a strip in a background tab, no window, the action failing,
  or the strip's width not moving because an overlay such as the launcher,
  PaneSelect or a close confirmation swallowed the action, which still
  returns Ok) by `wezterm cli adjust-pane-size --pane-id <strip> --amount <|delta|>
  <dir>` in the background. Both move the divider of the split above the
  TAB's active pane, Right growing the first (left) child; the action acts
  on the window's ACTIVE tab, hence the check, while the CLI finds the tab
  from `--pane-id`, so a strip in a background tab resizes its own tab.
  It ASSUMES the strip is the tab's top-level side-by-side split beside the
  tmux pane, as CMD+B makes it; a hand-made WezTerm split beside the tmux pane would get its divider
  moved instead. Strip on the right (the second child): grow = `Left`,
  shrink = `Right`; on the left, flipped. The side is read from the layout
  (`panes_with_info`'s `left`), `STRIP_SIDE` only when that fails. A zoomed
  tab would ignore it, so nothing is sent; the width catches up at the next
  mode change. Staying in full never resizes (a dragged full strip keeps
  its drag). **Fast changes**: the resize may land after the handler
  returns (always on the CLI path), so a second change right behind it (⌘⇧B ⌘⇧B) would still read the old
  width; for 2 s after a resize (`STRIP_SETTLE_S`) the handler counts from
  the width it COMMANDED, after that from the live one (a drag is
  respected). Per strip, `wezterm.GLOBAL` keeps its mode, its full width
  and the last command (`agent_strip_{mode,full,target,at}_<pane id>`;
  CMD+B's close clears them). **The state file holds only a FULL width**:
  `~/.local/state/agent-ui-strip-cols` is written only at CMD+B's close,
  and then only when `agent_strip_mode` is unset or `full`. Never 14 or 4,
  nor a width a smaller display forced on a strip on its way to compact.
- **Hop pre-size** (tmux.conf.tmpl, `session-window-changed[40]`,
  `client-session-changed[40]`, `client-resized[41]`; pure tmux, no fork).
  A hop between windows of different modes used to be drawn twice: tmux laid
  the new window out at the client's OLD width and drew it, the strip
  resized ~10-60 ms later, tmux laid it out and drew it again; every pane
  got two SIGWINCHes, the second 250 ms late (tmux's resize timer), so a
  PDF pane rendered its sixel twice. Now the hop's own command queue sizes
  the window, before the server's next redraw, to the width its client is
  about to have: `the window we came from's width + its strip columns -
  this window's strip columns` (the WezTerm row is constant; the divider
  cancels). The strip columns per mode are `@sidebar_cols_full` (kept by
  the leading sidebar while it shows full: `App::sync_cols_full` writes it
  whenever the value its snapshot read back differs, so a new leader or an
  unset option is caught by the next refresh; it goes with the last
  sidebar, like `@sidebar_width`), `@sidebar_cols_compact` and `@sidebar_cols_rail` (set beside the
  hooks: wezterm.lua's `STRIP_COMPACT_COLS` / `STRIP_RAIL_COLS`). The first
  frame is the final layout, cropped (window wider than the client; a sixel
  is clipped by tmux, not dropped) or padded (`│` and `fill-character`) on
  the right until the client's resize lands; panes last shown at that width
  get no SIGWINCH.
  - `resize-window -x` takes no format: the command is `set -gF` into the
    scratch hook entry `alert-silence[90]` and run with `set-hook -R
    alert-silence` (synchronous; `run-shell -C` runs one event-loop turn
    later, after the redraw). `set-hook -R` cannot run a single index (it
    runs the whole array), so `alert-silence` must stay otherwise empty: a
    real entry would survive but also run at every pre-size.
  - It leaves the window `window-size manual`, marked `@hop_presized`.
    `client-resized[41]` unsets both once that client is as wide as the
    window; a `run-shell -b -d 0.3 -C` timer unsets them regardless, so a
    resize that never comes (a zoomed WezTerm tab, a dead sidebar, a hop
    burst, a wrong guess) costs 0.3 s of cropped / padded view and then the
    ordinary reflow. A genuine terminal resize is followed as before.
  - No option is set at all (any `set-option` makes tmux 3.7c redraw every
    client in full) when no client listed in `@sidebar_clients` shows the
    session (`@sidebar_open` 0, a client without a sidebar, a hidden
    session, a popup's nested client) or `@sidebar_cols_full` is unset.
    Past that gate, no `resize-window` when: the two modes are the same;
    the guessed width is already the client's (a tab closed onto a window
    of the mode shown, a stale "from": no client resize would follow, and
    the timer's unset would cost a full redraw at +0.3 s); the window is
    `window-size manual` without `@hop_presized` (agent-refresh.sh's and
    stash.sh's own holds); or the pre-sized window would pan (tmux scrolls
    a window wider than its client to keep the cursor in view: the active
    pane's visible cursor, or its copy-mode cursor while in a mode, right
    of the old width).
  - A pdfpane.nvim viewer in a native WezTerm pane (`@pdfpane_wez`, split
    right of the client's WezTerm pane, shown and parked by `pdfpane-wez
    sync` from the `[70]` hooks beside these) takes `@pdfpane_cols` + 1
    columns from the client while its window is current and unzoomed, so
    the formula works with each window's EAT, `@hop_eat` = strip columns +
    those: a hop between a PDF window and another is pre-sized to the
    final width, and the strip's mode change and the viewer's park /
    unpark both land as client resizes before `client-resized[41]` lets
    go. Two PDF windows with the same width, or two without, have equal
    eats: no pre-size, as before (a PDF to PDF hop parks one viewer and
    unparks the other, so the client is resized twice). Known limits:
    `@hop_eat` trusts the window options, so a viewer that is dead
    (respawn pending), shown in another client's tab, or wider than
    `@pdfpane_cols` until its next park gives a wrong guess, which the
    0.3 s timer undoes; an attach runs sync twice (`client-attached` and
    `client-session-changed`), the second a no-op.
  - One writer for the widths: while any pdfpane window exists,
    `pdfpane-wez` (pdfpane.nvim's `bin/`) owns the strip's width as well as
    the viewer's. It says so with an active file in
    `~/.local/state/pdfpane-wez/` and `@pdfpane_wez_active` (which keeps
    `@pdfpane_any` true, so the sync after the last PDF window goes still
    forks); wezterm.lua's strip-mode handler then only records the mode and
    runs a sync. Each sync sizes every client's strip for the mode of its
    current window (`#{E:@hop_mode}`: `@sidebar_cols_compact`,
    `@sidebar_cols_rail`, or the full width it keeps), the viewer to
    `@pdfpane_cols`, the client to the rest, re-listing after every change
    and resizing only from the client's pane (so focus never moves). The
    full width starts as wezterm.lua's remembered one and changes only when
    the strip is dragged while full; `pdfpane-wez` sets `@sidebar_cols_full`
    to it (so the pre-size above stays right) instead of taking agent-ui's,
    which follows whatever width the strip last drew at: a closing viewer's
    columns, for one, go to the strip until the next sync. A viewer no window
    owns any more is parked, so its columns come back. The tab is kept as
    `[[client | viewer] | strip]`, so the viewer comes and goes at the
    client's expense only and every layout a request leaves is fit to be
    seen: on a hop into a PDF window the strip takes its mode width first,
    then the viewer is split off the client at its final width and place,
    then told to draw; on a hop away the viewer goes out, then the strip
    takes its width; the hop pre-size holds the tmux window through the
    client's two resizes. A strip mode change while the viewer shows (⌘⇧B, a
    pin) needs the root, which only the strip reaches without a focus
    change: the viewer goes out and comes back after it (a blink). CMD+B's
    open and close beside a viewer park the viewer first (in wezterm.lua's
    own process) and a sync brings it back. The last sync (no PDF window
    left) puts the strips back on target, then clears the state; from then
    on the handler resizes the strip itself, as before. Dragging the
    client|viewer divider moves just those two (it is the split between
    them) and sets `@pdfpane_cols` (marked `@pdfpane_cols_hand=1`), read by
    the sync `client-resized[70]` runs once the client has kept its size for
    0.3 s (the timer carries the size it saw and compares; no option is set,
    so an idle second client gets 0 bytes during a drag). A drag of the
    strip's own edge (the root; it resizes no tmux client: the next sync
    sees it) sets the full width while the strip is full, else the strip
    goes back; the viewer keeps its width either way. Known limits: a resize
    is put off while focus is in the strip; a GUI window resize is corrected
    at the next sync.
  - Not covered: a width change WITHOUT a hop (⌘⇧B, a PDF opening) still
    reflows once, as it must; the first hop into a window after a real
    terminal resize reflows once (its stored width is stale); a zoomed pane
    is unzoomed and rezoomed by `resize-window`, so it still gets two
    SIGWINCHes.
- **Trying it by hand** without touching the real client:
  `agent-ui sidebar --once 34x40 --client <tty>` renders one frame and
  exits. A live `agent-ui sidebar --client /dev/ttys999` pins a (fake)
  client; clicks still run agent-jump.sh, so point `PATH` at a fake tmux
  (tests/test_agent_jump_watcher.py's `FakeEnv`) first.

## agent-ui sidebar: layout, sync, lifecycle

What `agent-ui sidebar` (CMD+B) draws and how it stays current. Code:
`agent-ui/src/sidebar.rs`, `src/sidebar/layout.rs`,
`src/sidebar/status.rs`, `src/sidebar/notice.rs`.

- **The sidebar is the whole UI**: while any sidebar is open the tmux status
  line is hidden (`set -g status off`) and everything it showed is drawn in
  the sidebar's status block (below). See **Status line** further down.
- **Layout** (top to bottom; `agent-ui sidebar --once 34x40 --client <tty>`
  renders one frame):

  ```
   ▄ prefix ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄    the usage panel (`tile_lo`, half-block
    S ━━━━━┃━━━━━━━━━━━    21%   −4%     caps); the key table's mark a solid tab
    W ━━━━━━━━━━┃━━━━━━    60%  +17%     on its top cap; one meter per window
   ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
                                         a blank row above each section
   NEEDS YOU                        2    agent-jump.sh order: cards in one tint
   ▌  a  Slides export        ✕ error    of the state colour, a heavy ▌ rail,
   ▌     AX tree came back empty  3m     the key-cap solid, the reason in text

   PINNED               ⌥W 1-2   2    pinned agents, MOVED here, pin order;
   ▎  f  Kua Yu focus ti…  ◉ asks      every scope; ⌥W's digit under the letter,
   ▎  1  Which deck sho… main · 5m     the space before the age (see Pinned
      k  BAI Info Session Slides       agents below)
      2  Slides 4-9 rew… work · 9m

   AGENTS              ⌥⇧V all spaces    THE BODY: every space (or the client's
  ▌ 1  main   main          ◉1 ◐1 ○1    in space scope); the client's space a
   ▎  d  Sidebar status   ⠹ working      BAND of its colour with a ▌ at the edge
   ▎     › Running cargo test     26s    (only it: "where am I"), any other
      h  Canvas Syllabus                 header on the canvas; ` N ` solid in
         Synced 4 assignments      1h    the colour, the name bold in it. The
      j  >_ agent-ui                     header IS the space's home (click: go
      k  >_ nvim                         home). Every agent a 2-line card on
                                         the card grid: rail, key-cap, title
    2  cs35l   main                ○1    (bold when it has a state), the state
   ▎  w  Eight Component     ✓ done      word right; idle says NOTHING (no
   ▎     I wrote tic-tac-toe       9s    rail, no word). Then the space's
                                         shells, one row each on the canvas
                                         (`>_` here = the terminal glyph)
                                         spare rows collect here
   ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄    THE DOCK: one panel to the last row
   ▌ 1  main             ◐1 ○3           every space a row (the client's on its
     2  bai                 ○2           band, its chip red on prefix), or chips;
    PARKED  3                            PARKED: always one line, a message or
   ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀    the watcher on the right
  ```

- **Spaces, homes and shells**: a space's HOME window (`@space_home`) is
  never listed; the space's header stands for it. A click on the header
  (or on the space's dock row or chip) goes to the home window
  (`actions::space_landing`: the home, else the session's active window),
  and while the client is ON the home the header wears the client's own
  lift instead of its band (`tile_me` and a full lavender cell down its
  right edge, as the client's own agent card). Every other window without
  an agent state is a SHELL of its space, listed in its space's group
  after the agents, one row each (`layout::shell_row`): on the card grid
  (rail, key-cap, label) but on the CANVAS, no tile, so it reads quieter
  than the agent cards; the key-cap exactly an agent's (its letter from the
  same pool, inverted while ⌥W is armed); then the terminal glyph
  (`SHELL_GLYPH`, nf-fa-terminal U+F120, faint) and the label in `sub`:
  the folder while it sits at a shell prompt (`~`, or the cwd's last
  part), else the running command (`view::shell_label`, spaces.conf's
  `@space_shell_label` rule; a home's dashboard pane never lends its
  name). The client's own shell is lifted like its own agent card; prefix
  v's selection tints it mauve. A click goes there (`Target::Shell`,
  agent-jump.sh goto; a right-click never parks it). In the steps that
  fold the idle agents, two or more shells fold into one line of pills
  (`layout::shells_line`: each its cap and label, `+K` for those that do
  not fit). In ALL scope EVERY space gets a group, in the ⌘N order, even
  one with nothing in it: a BARE space (no agents and no shells, only its
  home; or every agent pinned) is its header alone, nothing under it, the
  header behaving as any (the click goes to the home, lifted while the
  client is on the home). A `@space_hidden` session lists no shells and
  gets a group only while it holds agents; with `@spaces` off (the classic
  sidebar) every session with agents, as before. The words under AGENTS
  (`no agents running`, `all pinned above`) show in ALL scope only when not
  one space is listed (none at all, or every bare header gone for rows):
  under bare headers they would say nothing new (SPACE scope keeps its
  header and `no agents in this space` / `all pinned above`). Short of
  rows the bare headers are the first thing to go after the gaps, before
  the dock's list of every space a row, before a NEEDS YOU card's second
  line (a perm prompt's answer chips) and before any agent loses a line:
  from the end of the list, the client's own last, the ones gone counted
  on one dim ` … N empty spaces` line at the section's end (two or more:
  one alone saves no row), then that line too. A bare header stands only
  while the dock lists every space a row (both list spaces); every later
  step lists only the spaces with something in them, and the dock still
  lists every space. There is no SHELLS section any more, and no shells'
  line in the dock.

- **Pending spaces** (docs/spaces.md "Pending spaces"; `@spaces` on only):
  a claude in the hidden `pending` session building space N (its window
  has `@pending_space` N) is the one hidden-session window the sidebar
  lists, as a space of its own AT N (`view::Space::pending`, named by its
  registry row `pending:@W`), in THE space order, in AGENTS and the dock:
  the header ` N ` solid in `@pending_color` (the colour N will have),
  `creating…` dim italic where the name goes, the working spinner after it
  while the claude works (its counts otherwise); under it the claude's
  ordinary card (letter, blink, rail, state word), whose second line is
  what it does now (todo, blurb), else what it asks, else
  `@pending_request` after the prompt mark. The dock row and chip say
  ` N  creating…` the same way. A click on the header, the dock row or
  chip (`Target::Pending`) or on the card (`Target::Go`, which
  `Actions::go` routes) runs `space.sh pending-open @W <client>` (its
  popup; never a select, the client stays where it is). It counts in the
  header and NEEDS YOU like any agent (its NEEDS YOU card's cap in the
  pending colour; a click there opens the popup too), it is lettered in
  display order at N (⌥W + the letter: spaces.conf's
  `@space_jump_pending`), a middle-click pins it (PINNED says `creating`
  where a space's name would be), a right-click (park) does nothing. The
  menu lists it as a group `N · creating…`, Enter its popup. On adoption
  the options clear and the window is an ordinary agent of its space.
  With `@spaces` off nothing changes (the `pending` session is the hidden,
  unnumbered group it always was).

  The look follows OpenCode's and herdr's sidebars: the sidebar paints
  its own canvas, `mantle` (#181825, a shade under the terminals' `base`),
  so it reads as chrome, never as a terminal printing coloured text; on it
  sit raised surfaces with one canvas column at each side; hierarchy is
  tone and weight (bold `text` titles over `overlay2` details, bold
  `overlay2` section labels), not lines; blank rows group sections and
  spaces. Palette: the zebra `tile` (#30314a) and `tile_lo` (#28283b): every
  card is one colour, both rows, consecutive agent cards alternating the
  two, afresh under each space's header (shell rows sit on the canvas);
  `tile_hi` (#31394f: lifted the old SHELLS section's active shell; no row
  wears it now, but bands still keep apart from it); `tile_me` (#474a66,
  lavender 30% over the canvas: the client's own agent or shell, or its
  space's header while it is on the home, below); the two
  panels (usage, dock) `tile_lo` behind `▄` / `▀` caps. The client's
  space's band is its colour over the canvas at the least strength (16%
  up) that keeps it 20+ RGB apart from the canvas and every card shade
  (`layout::band`), so it never melts into the client's lifted card under
  it. Chips are square (the tmux status line's catppuccin blocks): ` key `
  bold in dark ink on a colour, then ` label ` on `surface0`, for the
  NEEDS YOU and PARKED counts, the dock's spaces and `+K`. `colour0`-`colour15`
  space colours are read as WezTerm's catppuccin-mocha ANSI colours (what
  the terminal draws), not stock xterm's. The panel shows no space chip
  (the dock says which space the client is in) and no shells. Under
  pressure every agent row stays the same height: idle agents fold first
  (a space's shells into one line with them), then every agent goes to one
  line at once.
- **Cards and state**: a state rail `▎` down a card's left edge in its
  state's colour (blue working, yellow asking, red failed, green done,
  violet paused; the client's own idle agent lavender; the stash
  selection a heavier mauve `▌`), its glyph and word bold in that colour on
  the right (`⠹ working`, `◉ asks`, `✕ error`, `✓ done`, `⏸ paused`; the
  glyph alone when narrow). A PAUSED card's second line says `paused` (bold
  violet) in place of the agent's last reply, then, while a pause is
  saved (the banner's stopping, safe or ready), the key that resumes it, dim:
  `paused · prefix P resumes`, `paused · prefix P` at 34 columns; its first
  line keeps just the `⏸` (the word once, not twice). A RATE-LIMITED card
  is a paused card in peach with its limit below ([Rate-limited
  agents](#rate-limited-agents)). Paused agents never
  fold into the idle line, and every count (the space headers, the title,
  the dock) has a violet `⏸N` bucket after working (the rate-limited
  counted in it). Idle is the
  absence of all that: no rail, no word, a regular title. The second line
  is `overlay2` (`sub` for an asking or failed agent: there it is the
  question), a live blurb after a blue `›`, the age at its end.
- **Your own card** ("you are here" at a glance): the client's own agent
  card is LIFTED, both rows, on `tile_me` (#474a66, lavender 30% over the
  canvas: 30+ RGB apart from both zebra shades, `tile_hi`, the stash
  selection and the NEEDS YOU tints; every space's band keeps 12+ apart
  from it), with a full lavender `█` cell down its right edge (from 26
  columns), its key-cap solid, its title bold `text`, its dim text `sub`
  (`overlay2` is about 3:1 there). The left state rail is as on any card.
  A window linked into two spaces is current in both (window ids): only
  the copy in the client's own space (`cur_session`) is lifted. The same
  lift marks the client's own shell row and, while the client is on its
  space's home, that space's header.

- **The second line** (`layout::says`; the blurb is `sidebar/activity.rs`'s):
  a WORKING agent's live activity, a few words of what it does right now, after a blue `›`
  (`Running cargo test`, `Editing layout.rs`, a Bash or Agent call's own
  `description`, an in-progress todo's `activeForm`, `Thinking…` before its
  first tool call), changing as the turn goes on, like Claude's subagent
  names; without one, its run detail as before. Every other agent as
  before: an asking or failed agent's message, a finished one's reply
  (`done` detail), an idle one's last outcome. The blurb comes from the
  agent's own transcript (`sidebar::activity`; no hook, no fork):
  `~/.claude/sessions/<pid>.json` maps the tmux window (its `tmux` field)
  to the session id and cwd (a live pid's file only), the transcript is
  `~/.claude/projects/<cwd slug>/<sid>.jsonl` (else found once by a scan,
  then cached). Only for agents whose state is working (an asking agent
  with a workflow or cua flag shows its question), only when the file's
  (len, mtime) changed, at most its last 64 KB (nothing usable there: the
  run detail), walked back from the end through the current turn (to the
  last real prompt; a tool result is none): the in-progress todo first (a
  task a later update closed no longer counts), else the latest tool call
  phrased (a hashed file name by what it is, `a transcript`, `tool output`;
  never a word that looks like a secret), else `Thinking…`. A Codex
  agent's comes from its rollout, whose path the window carries
  (`@agent_rollout`, set by agent-tab-indicator.sh; a field of the
  sidebar's one snapshot): the same 64 KB tail and caching, walked back to
  the turn's `task_started` — the in-progress `update_plan` step, else the
  latest call (`function_call`, `custom_tool_call` — `apply_patch`, or
  `exec`'s code-mode JavaScript, its last `tools.<name>(…)` call that says
  something —
  `local_shell_call`, `web_search_call`): a shell `Running cargo test` (an
  argv's `bash -lc` script unwrapped), a patch `Editing <first file>`, MCP
  `<server>: <tool>`, `Searching the web for …`, `Messaging <agent>`;
  reasoning only `Thinking…`; a turn already over (`task_complete`,
  `turn_aborted`) nothing, so the run detail shows. Inline code (`-c`,
  `-e`, `-m`) is shown as just the interpreter; a script file only by a
  plain, not secret-looking name. `AGENT_UI_CLAUDE_DIR` points the Claude side
  elsewhere (tests; Codex needs no directory). An OpenCode, Grok, Copilot
  or agy agent (`insight::OWN_TRANSCRIPT`; the insight engine skips them
  too) has no blurb (no transcript reader for any yet; a Grok's
  `transcript_path` is its own `updates.jsonl`, not a Claude transcript):
  its run detail shows, and it never borrows the words of a Claude session
  naming the same window.

- **Letters**: every agent tile and shell row (both scopes) and every
  NEEDS YOU card starts, after its rail and a pad, with a ` a ` key-cap in
  the window's SPACE's `@space_color` (peach without one), the colour of
  its space header's ` N ` chip, so a window says which space it lives in
  anywhere in the list. Quiet by default: the letter bold in the colour on the
  colour at 22% over its card (`text` for a dark colour). SOLID (dark ink
  on the colour) only where you look next: the client's own agent, an
  asking or failed one, every NEEDS YOU card. A WORKING agent's cap
  BLINKS (`layout::blink_on`): solid in the working blue (dark ink) in even
  wall-clock seconds (the client's own, already solid, inverts instead: a
  blue letter on `crust`, so it shows even in a blue space), its usual look
  (quiet, or the client's solid) in odd
  ones, so "working" reads from the left edge where the list is scanned,
  not only from the word on the right (Mack, 2026-10-21: "second on, second
  off"). Every sidebar blinks in step; it rides the spinner's 8 fps redraw
  (no wakeup of its own), and its rail stays a steady blue `▎` down both
  rows (the blinking cap is the one moving thing; a steady rail keeps the
  edge saying "working" in the off second). Asking, failed, done, idle and
  paused caps never blink; ⌥W armed wins over both phases. The letter is the window's lifetime letter (one
  pool for agents and shells), from the menu's own assignment
  (`menu::letters::of_view`, see [letter keys](#agent-ui-menu-letter-keys)).
  A live sidebar persists the letters it assigns to `@agent_key` exactly
  like the menu (one batched background write, `KeyMemo`), so the ⌥W
  `jump` table, the menu and every sidebar agree; `--once` never writes. While the client's key table is
  `jump` (⌥W armed) or `jump2` (⌥W `;` armed, an overflow key next) every cap is inverted (a bold peach letter on `crust`,
  darker than any surface: no calm cap looks like it, quiet or solid, a
  peach space's included) and the panel's top cap carries a `⌥W jump │
  type a letter` tab (`⌥W ; jump` in `jump2`). An overflow key's cap is
  `;a ` (3 cells, as every cap). No key (past 52): a blank cap; no letter
  anywhere: no column. The 1-9 ordinals and slot numbers are gone.
- **Status block** (`status::Bar`, built from the one per-tick snapshot,
  before home windows are hidden; no script runs per frame):
  - a tab on the usage panel's top pad: a red ` prefix ` chip while
    `#{client_key_table}` is `prefix`, a peach ` ⌥W jump ` chip and a
    ` type a letter ` one while it is `jump` (` ⌥W ; jump ` in `jump2`; no
    panel: a row of their own);
  - (no shells: they are rows of their space in the agents section now,
    see **Spaces, homes and shells** above);
  - usage meters: `@codex_<w>_used` / `_expected` / `_delta` / `_resets`
    (`<w>` = `session` / `weekly` / `scoped`, falling back to `_text`) with
    their `_color`; the percent bold, the pace as `+17%` / `−4%` (a real
    minus, no brackets), no `Σ` for a pooled one; `--` while one is unset.
    A meter is Textual's progress bar: `━` over a `surface1` `━` track, `┃`
    (`text`) where the pace expects it; the label, the fill and the delta
    wear the PACE's colour (`layout::pace_ink`): green on or under it, peach
    up to 15 points over, red beyond (no pace: the status line's `_color`),
    so "fine" or "over" reads before the number. `_members` (`slot:used:active[:cap],…`, the
    optional cap = 100 − the account's reserve, 100 when absent) is parsed
    into `status::Member` (not drawn yet). A **weekly-only** account (the
    active account has no 5-hour session window: `@codex_session_limit`
    `"0"`, trimmed, on the same client row, `Status::no_session_limit`) has
    no S meter: it goes, and the account label moves onto W (`mack W`), as
    the status line's own `codex_session` / `codex_weekly` modules do; `"1"`
    and `""` (unknown: another account's block, an older publisher) draw all
    three, the label on S;
  - `@resurrect_stale` as ` ! last save 2h ago` / `save refused`, red;
  - prefix v's range selection (below).
  All of it rides on the client row of the same `list-clients` call
  (`tmux::STATUS_FORMATS`) and the window rows (`@space_color`,
  `@stash_sel`). Shorter frames give up, in order: the meters for one usage
  line (under 30), the panel itself (under 16 rows or 20 columns: its
  content then sits on the canvas), usage and the stale save (under 12),
  the selection hint (under 6); a panel with nothing in it is not drawn.
- **Stash selection** (prefix v, stash.sh `sel-start` / `sel-move`): live
  while the client is in the `stash` key table or any window still has
  `@stash_sel`. Every selected window's WHOLE row goes solid mauve with
  crust ink, the tab bar's selected tab (`#cba6f7` / `#11111b`): an agent
  card (both lines, one colour, no rail), a shell row (a pill in the
  folded shells line), a home's space header; dim text a softer crust
  (70% over mauve, about 4.8:1; crust itself about 9:1) and key-caps
  inverted (mauve letter on crust) (`layout::sel_row`). While it is live
  PINNED is not drawn: every pinned agent sits in its space's group, so
  the selection reads in the sidebar's own order; PINNED is back when it
  ends. That order is the one the keys walk: j/k (or h/l) move the cursor
  through a space as its group lists it, its home (the header) first, then
  its agents by window index, then its shells by window index (stash.sh
  `sel_order`), never the tab bar's order, and the range is the run
  between anchor and cursor in it; the park and the move take the tabs in
  that order too. tests/sidebar.rs `selection_walks_the_sidebars_order`
  checks it against a rendered frame. The panel's first row reads
  ` N selected  j/k extend · ⏎ park · m move · x close · esc cancel` (as
  many keys as fit). x closes the selected tabs once confirmed: a small
  popup says what is at stake, e.g. `close 3 tabs (2 agents, 1 working,
  1 needs input)? · home stays` (stash.sh `sel_kill_survey`: working is
  `@agent_state` running or a workflow or cua flag; a needs-input agent
  counts as that, not both), over
  `⇧Y close 3 tabs · any other key cancels`, and reads one key. ⇧Y closes
  each tab through closed-tabs.sh (CMD+Z reopens it) and ends the
  selection; every other key, y, ⏎, Esc and q included, cancels, is
  swallowed, and leaves the selection live. Not a y/n menu: x's root twin
  is live during a selection, so "proxy" typed at speed answered one with
  y, and a menu's k / G / Tab walk onto Close before a ⏎. The done toast
  counts the tabs whose windows are really gone (`closed 2 of 3 tabs`
  otherwise). A space's home is never closed: it is skipped, and a
  selection of only the home just says so (stash.sh `sel-kill`,
  `sel-kill-ask`, `sel-kill-go`). stash.sh posts the focus notice
  after sel-start, sel-move, sel-cancel, the park and the close, so it
  shows at once. Those keys hold
  for as long as a window of the client's session carries `@stash_sel`,
  even after a click, a focus change (into this sidebar and back) or a
  stray key has dropped the client out of the `stash` table: root twins of
  them (scripts/stash-root-keys.conf, bound by sel-start and unbound by
  every ending, so never at rest), guarded fork-free by `@stash_live`, do
  the table's action and otherwise pass the key to the pane unchanged.
  prefix v again cancels.

  There is no event log and no divider any more (`@agent_sidebar_split` is
  no longer read; `--split` is accepted and ignored). The spaces list has no
  git line, so the sidebar never runs `git status`; the branch still shows on
  each rule.
- **The dock** (the status bar is hidden, so this is where every space is
  seen): one `tile_lo` panel anchoring the bottom (OpenCode's prompt box),
  after a gap: its `▄` cap, the spaces, PARKED, its `▀` cap. The spaces: one row per session,
  sessions with `@space_hidden` 1 left out, ordered by the session option
  `@space_index` (space.sh's number: main = 1, then the registry),
  unnumbered ones last by name; the agents section's groups use the same
  order. A row is the status line's module stood on end: ` N ` (⌘N,
  Cmd+N; blank past 9) bold in dark ink on the space's `@space_color`
  (peach without one), its name, its branch dim when there is room, its
  agents' counts on the right (the AGENTS headers' glyphs). The client's
  space is on its band, a `▌` in its colour at the panel's edge, its name
  bold, its chip red while the prefix is armed. As rows run short: the
  client's space and those with an attention agent and `+K more spaces`
  (click: the menu's All tab), then chips on as few as one line (` N ` then
  ` name ` on `surface0`; the client's name bold on its colour at 30% over
  the dock; an attention agent's glyph inside it), each line of chips
  going only after the caps. A click switches the client to that space's
  HOME (`agent-jump.sh goto` on its `@space_home` window, else its active
  one, in that session), as ⌘N does. The index,
  hidden mark and colour are SESSION options read through the window-row
  format, so they cost no extra tmux call.
- **Stash** (PARKED, the dock's last line): always ONE line, at every
  height: `PARKED` and the count as a square mauve chip (`none` dim with
  nothing parked), a message or the watcher's problem on the right.
  The parked tabs themselves are never listed (prefix h's picker and the
  menu's Parked tab show them). A click on the line runs exactly prefix h's
  command, `tmux run-shell "stash.sh unstash '' <client>"` (the sidebar's
  client for `#{client_name}`; a unit test compares it with tmux.conf.tmpl's
  `bind-key h`), so the same picker popup opens on that client. A plain
  **right-click** (SGR button 2; wezterm.lua binds no right-click, so it
  reaches the pane) on an agent row or NEEDS YOU card parks that window:
  `run-shell -b "stash.sh stash <win>"`, prefix H's command for one window,
  which records `@stash_origin` so unparking puts it back in its space. The
  footer says `parking <name>…`, then `parked <name>` once a snapshot shows
  the window in `stash` (stash.sh's refusals, a working agent or a session's
  last tab, show on the status line as before). The move fires the
  `window-unlinked` hook's agent-state notice, so every sidebar redraws at
  once. A right press anywhere else, or with a modifier, only hands focus
  back.
- **Desk tabs** (`agent-ui/src/sidebar/layout/desk.rs`, `Band::Desk`,
  `Agent::is_desk`): an agent in `main` whose pane folder is `~/desk` or
  under it (textual, as `is_desk_cwd` in agent-tab-indicator.sh; no
  symlinks resolved), not pinned, not a child. Mack: desk tabs are "not
  work I have out", "meant to be ultra-short-lived unless pinned", so they
  leave WORKING / OPEN (and their counts: WORKING's `next … · ?N`, OPEN's
  number) and main's group (and main's counts) for a DESK section in BOTH
  views: the inbox after PINNED, before INBOX/WORKING; by space the first
  group under AGENTS, above the client's space; global in every scope, as
  PINNED is. Header ` DESK`, `⌥W / new` (a reminder, no click) and the
  count; one row per tab (letter, title; a working one its spinner and %,
  `?%` unreported; an idle one its age; no space tag), clicks as any card.
  NEEDS YOU wins (an asking or freshly done desk tab is only on its NEEDS
  YOU card, in both views), PINNED wins, kids fold under their desk
  parent. Short of rows DESK folds FIRST (idle oldest first, then working)
  into one `+N more · g Name, …` line (the client's own never), before
  OPEN or any card loses a line; in compact (` desk` label) and the rail
  its rows are the first to give way. Idle ones close themselves (next
  bullet). Prefix v's selection puts them back in main's group, as it does
  pins.
- **Desk tabs close themselves** (`scripts/desk-sweep.sh`, its header has
  the whole rule; Mack 2026-12-05: "yes idle desk tabs close themselves"):
  a desk tab idle `@desk_idle_close` seconds (default 7200; `0` = off) is
  closed into the ⌘Z backlog through `closed-tabs.sh close` (a described
  entry; ⌘Z brings the conversation back). Desk is the same test as
  `Agent::is_desk`, done in bash (main, an `@agent_state`, not a home, not
  pinned, not a child, pane path `~/desk` or under it).
  - **The sweep's own record**, `~/.local/state/tmux-desk/seen.json`
    (0600): every desk tab of the last sweep by window id + pane pid, with
    `first` (the sweep that first saw it), `viewed` (the latest sweep at
    which an attached client had it on screen) and `touched` (sticky), plus
    `last_sweep` (that sweep's time). A window missing from the
    last record, or with another pane pid, is NEW: a ⌘Z reopen, a snooze
    wake, an unstash, a restore, a `cd ~/desk`. Windows that stopped being
    desk tabs leave it. **Turning it on**: with no seen.json the first
    sweep only records (`first` = then for every desk tab) and closes
    nothing, so nothing closes in the first 2 h after deploy.
  - **Idle since** = the latest of `@agent_since`, `@agent_seen_at`,
    `@thread_at`, `@agent_turn_start`, `@agent_turn_end`, `first` and
    `viewed`. So a tab that just came back waits the full 2 h from when the
    sweep first saw it, a quiet (agent-origin) finish counts from its turn
    end, and one on screen at a sweep counts from then.
  - **Touched** (Mack looked or prompted): `viewed`; an `@agent_seen_at` /
    `@thread_at` / `@agent_turn_start` after `first`; for a NEW window,
    such a stamp after the previous sweep's `last_sweep` (a quick tab he
    opened, asked, read and left between two sweeps), or with no previous
    sweep time a `@thread_at` / `@agent_turn_start` under 2 h old; or a
    born marker (desk-new.sh runs `desk-sweep.sh arm --born <window>`, a
    file `tmux-desk/born/<window>` holding its pane pid, read and removed
    by the next sweep). Once touched, the record keeps it touched.
  - **Not looked at since it came back** (never touched: a restore, a wake
    nobody has looked at): it closes only `@desk_unseen_close` seconds
    (default 86400) after `first`. So a restart does not sweep away
    replies nobody has read for a day; after 24 h they go to ⌘Z all the
    same.
  - **KEPT, never closed**: any agent-status error; the first sweep; a
    pins.json that cannot be read (every tab, that sweep); its session id
    in agent-ui's `pins.json` (a pin not put back yet), or an id its pane's
    process was started to resume (`--resume X`, `-r X`, `--resume=X`, as
    pins.rs matches them); no session id (not
    resumable); split; copy mode; on some client's screen, or list-clients
    failing (every tab); `@snooze_back`; not `idle` by agent-status's
    `show` (working, needs you, failed, rate-limited, paused, `done` = a
    reply not seen yet); a dialog; any open child or busy subagent;
    `safe_to_close` false; text in the Claude prompt box, or no box found
    (the `❯` line between `─` rules; dim placeholder text counts as empty:
    tmux-mcp's draft guard; so a non-Claude agent under `~/desk`, with no
    such box, is never closed). Nothing at all while a restore is pending
    (`@space_restore_pending`) or tmux does not answer (every tmux call,
    and agent-status, has a 20 s timeout: a wedged server ends the sweep,
    logged `tmux unreachable`, everything kept).
  - **Closing**: right before each close the row, pins.json, agent-status
    (with `--deep`: caffeinate), the prompt box and, last of all, the
    attached clients are read again. At most 3 closes a sweep (the rest a
    minute later); a lock dir with the sweeper's pid (stale only when that
    pid is dead; by age, over 15 min, only when the pid file is missing).
    One line per close in
    `tmux-desk/sweep.log` and ONE toast per sweep (`closed 2 idle desk tabs
    · ⌘Z`).
  - **Timer**: snooze's LaunchAgent. `snooze.sh wake-due` (every 60 s)
    looks only once the desk is ARMED, i.e. the directory
    `~/.local/state/tmux-desk` exists (no directory: nothing is started,
    the tick costs nothing). It is armed by the first desk tab (desk-new.sh
    runs `desk-sweep.sh arm` at every birth) or one manual
    `desk-sweep.sh arm`. Armed, it reads `tmux-desk/sweep-next` with
    builtins and, when it is due, malformed or missing, starts
    `desk-sweep.sh run` inside that tick under a 90 s cap (launchd kills whatever a job leaves running, so it is not backgrounded). While any desk
    tab exists the next look is at most 10 min away; with none (or off),
    an hour.
  - **Limits**: a look shorter than the gap between sweeps (up to 10 min)
    is not noticed unless it stamped `@agent_seen_at`; about a second
    passes between the last check and the kill; a tab parked and unparked
    within one sweep gap keeps its old clock (same window, same pid: the
    sweep never saw it leave; it needs a stamp from stash.sh, a later
    change).
  - `desk-sweep.sh list` shows every desk tab with `would-close` / `kept`
    and why; `desk-sweep.sh --dry-run` what a sweep would close.
- **Pinned agents** (the Codex app's pins; `agent-ui/src/pins.rs`,
  `layout::pin_block`):
  - **What**: the window option `@agent_pinned` = the epoch second it was
    pinned. A pinned AGENT (a state; never a shell or a home) MOVES out of
    its space's group into the PINNED block between NEEDS YOU and AGENTS
    (not duplicated; NEEDS YOU still lists it while it asks, as for every
    agent). The block is global in BOTH scopes: in "this space" a pin from
    another space still shows (that is what pinning is for). A window
    linked into two spaces is pinned once (its copy in the client's space).
    Exception: while prefix v's stash selection is live the block goes and
    every pin is back in its group (see Stash selection above).
  - **Order**: pin order, first pinned first (`@agent_pinned`, then the
    window id): pinning another appends it and never moves the ones
    already there, the sidebar's "nothing moves under the mouse" rule. A
    toggle stores `max(now, the latest pin + 1)`, so a pin made in the
    same second as another still sorts after it.
  - **Look**: ` PINNED` like the other section labels, `⌥W 1-N` (`⌥W` bold
    blue, the AGENTS header's `⌥⇧V` style, the digits dim; just the count
    when narrow) and the pin glyph and count dim on the right. Each card is
    exactly its space-group card (letter cap in the space's colour, state
    rail and word, the client's lift, clicks: go / right-click park /
    middle-click unpin), zebra afresh; its second line ends `<space> ·
    <age>` (dim; dropped when the line's text would keep under 10 cells)
    and its digit sits as a neutral cap UNDER its letter cap (beside it on a
    one-line card), so no title room is lost. While ⌥W is armed the digit
    caps invert with every letter cap.
  - **Ladder**: pins take the frame's one card height (two lines, then one)
    but never fold into an idle line; the spaces collapse before a pin loses
    its card; only a frame too short for every pin on one line cuts them
    (the first pins, then `… N agents`). A space whose every agent is
    pinned keeps its header in ALL scope (a bare space, above); AGENTS says
    `all pinned above` only where no header is left to say it: in SPACE
    scope under the space's header, or in ALL scope with not one space
    listed.
  - **Toggle**: prefix t on the current tab (spaces.conf: `agent-ui pin
    toggle --window <win> --client <tty>`; it replaces tmux's clock-mode,
    which comes back with spaces off; not prefix p, next to prefix P's
    pause-everything), the menu's Space p (pin / unpin, no y/n), or a plain
    MIDDLE click (SGR button 1) on a sidebar card. Each sets or clears the
    option, renumbers the pins' digits, updates `pins.json`, posts the
    agent-state notice (every sidebar redraws at once) and says `pinned
    <title> · ⌥W 2` (notify.sh / the footer). Refused, aloud: a shell
    (`only agents pin`), a home, a parked tab (`a parked tab is never
    pinned · unpark it first`), an agent in a hidden session (`agents is
    not a space`), a gone tab. `agent-ui pin [toggle|on|off] [--window @id]
    [--client tty]`: exit 0 done, 1 refused, 2 usage; `agent-ui pin
    renumber` only renumbers.
  - **⌥W then 1-9** (`@pin_key`): the first nine pins in pin order hold
    1..9, no gap (`pins::pin_keys`); past nine, no key. Every toggle
    renumbers at once (`pins::renumber`), and the live sidebar repairs any
    gap on each refresh (a pin closed, parked, unpinned or exited
    elsewhere), like the letters: ONE batched `set-option` from a thread,
    only what differs, never re-sent while in flight (`pins::KeyMemo`,
    resent once after 5 s unseen). spaces.conf's `jump` table (⌥W, the one
    nav leader) binds 1-9 beside the letters: the window whose `@pin_key`
    is N and that is still a pinned agent (`@agent_pinned` and a state, so
    a stale key on an exited agent never lands), in any space but a hidden
    one, fork-free; a miss runs `agent-ui pin renumber` (no sidebar open to
    repair the gap) and says `no pin N` (docs/spaces.md).
  - **Parking** a pinned agent keeps its pin (a window option travels with
    the window): it leaves the list while parked (no digit then; the stash
    is hidden, so ⌥W never lands there) and comes back pinned, with a key,
    when unparked.
  - **Kept across a restore**: `~/.local/state/agent-ui/pins.json`
    (`$AGENT_UI_PINS`), one entry per pin: the agent's SESSION ID, the pin
    time, the server it was last seen in (`#{start_time}`), its window
    there, when last seen. A window's session id: claude's
    `~/.claude/sessions/<pid>.json` (its `"tmux"` field names
    `<session>:<@window>.<%pane>`; the pid alive, the pane still in that
    window, the newest `startedAt`), plus the ids its argv was started to
    RESUME (`--resume <id>` / `-r <id>` / `--resume=<id>`, read with
    `sysctl(KERN_PROCARGS2)`, no fork): every restore path (assistant-
    restore.sh, closed-tabs.sh, stash.sh's unpark) runs `claude --resume
    <sid>` and a resumed claude may report a NEW id (after a compaction), so
    an entry under the old id still finds its window and is RE-KEYED to the
    new one (`--continue` names no id and is not matched); codex's
    `@agent_session_id`; opencode's `-s <id>` / `--session <id>` from the
    argv of the opencode process under one of its panes (libproc's child
    list from `#{pane_pid}`), so one started without an id has none (its
    pin lives as long as its window); grok's from the Grok TUI process
    under one of its panes (argv[0] a grok one and the TUI rule,
    `actions::grok_tui`, on the real argv; a subcommand-word "no" is
    overruled when that pid has a `grok-<pid>.json` resurrect record or a
    row in `active_sessions.json`), its id from Grok's own
    `~/.grok/active_sessions.json` (`$GROK_HOME`) by that pid, else its
    `-s <id>` / `--session-id <id>`, else `@agent_session_id` (never a
    claude file naming the window), and the ids it was started to resume
    (`-r <id>` / `--resume <id>`) re-key an entry as claude's do. The
    insight engine skips the Grok pass (`pins::sessions_with` with no
    sources: no map read, no process walk). The live sidebar syncs
    (`pins::Sync`: only while anything is pinned or stored, when the windows
    changed or every 10 s, no fork): a pinned window's entry is kept
    current; an entry whose session now runs in an unpinned window is put
    back (`@agent_pinned` = its old time) when that is a NEW server (a
    resurrect restore) or a new window (closed-tabs.sh's ⌘Z reopen), and
    dropped when it is the same window in the same server (unpinned); an
    entry whose session runs nowhere is kept a week (parked, closed, not
    restored yet), dropped at once if its window is still here unpinned.
    Writes are whole-file renames; a lost race is repaired by the next
    sync, which never re-pins a window it saw unpinned in the same server.
    Only the DEFAULT server's processes touch the file: the server's
    socket path, resolved (`/tmp` → `/private/tmp`), must be
    `realpath(${TMUX_TMPDIR:-/tmp})/tmux-<uid>/default`, whether it comes
    from `--socket`, `$AGENT_UI_TMUX_SOCKET` or an ambient `$TMUX`
    (`pins::is_default_server`); any other needs an explicit
    `$AGENT_UI_PINS`, so tests, previews and a private server running the
    real config never rewrite it.
- **Kept tabs** (`scripts/kept.sh`, `layout::kept_block`; Mack 2026-12-06:
  pinned-permanently and kept-for-a-while "should literally just be two
  different sections where the kept for a bit ones prompt after a number of
  days like you still need this"):
  - **What**: the window option `@agent_kept` = the epoch it was kept or
    last confirmed. A tab is a PIN or KEPT, never both (`Agent::is_kept`: kept
    and not pinned, an agent, never a home or a child): keeping a pinned tab
    unpins it (kept.sh runs `agent-ui pin off`), pinning a kept tab unkeeps
    it (`pins::toggle` unsets `@agent_kept`). A kept tab has NO ⌥W digit and
    no `@pin_key`; the pins' digits stay 1..N over the pins alone.
  - **Where**: a section ` KEPT` (its count; `? N` in peach while any asks)
    right under PINNED, in BOTH views and at every width, mirroring PINNED
    at each step (full, short, narrow, compact ` kept`, the rail): the
    view's top block (`ViewModel::pinned` holds the pins, then the kept
    tabs, keep order: `@agent_kept`, then the window id), so a kept tab
    leaves its space's group, its lifecycle band and DESK exactly as a pin
    does, and folds, collapses and gets cut as one. Its card is a pin's
    without the digit; the age slot says `kept 2d`. The full-screen
    overview ignores the keep (its deck is by state).
  - **Protected like a pin**: settle.sh never closes it as it is; ⌥W -
    on a kept tab that is otherwise done ASKS (Mack 2026-12-10, "how am I
    supposed to settle a kept tab if it won't let me?"): a menu `Kept:
    <title>` on his client, `s` Let it go and settle (settle.sh again with
    `--let-go`: every check runs again, and only once the last look before
    the close passes does kept.sh's own `unkeep` let the keep go, so a
    refused settle keeps it) or `k` Keep it (Escape too: nothing changes).
    No client to ask: `settle: kept · prefix T lets it go`. A pin still
    just refuses (`settle: pinned · prefix t unpins`). desk-sweep.sh never
    closes it (not a desk tab while `@agent_kept` is set; `kept` when its session is in pins.json's `kept`), review skips it, and
    `pins.json` keeps it across a restore and park / unpark: a `kept` array
    beside `pins` (same fields, `at` = `@agent_kept`, and `asked` = its
    `@agent_kept_asked` when set, put back with it so a restore or ⌘Z
    reopen never asks twice for one episode), synced by the same
    reconcile (`Plan::Keep` puts it back) and by `agent-ui pin sync`, which
    kept.sh runs after every change. Still `"version": 1`: an old file loads
    as nothing kept; with nothing kept the file is what an older binary
    writes (an older binary that rewrites it drops `kept`; the next sync of
    a live kept window puts its entry back).
  - **The ask**: `@kept_ask_days` (global, whole days, default 3; `0` never
    asks). Kept that long, a tab ASKS (by age only, no status): its row
    turns peach (the snooze's "back" accent, never NEEDS YOU red), two
    lines `title` / `? still need this?` (one line: `still need?` beside the
    title), and a click opens its question's menu. ONE toast per asking
    episode ("Still need <title>? It has been kept N days", a click on it
    opens the menu too), from `kept.sh tick`, deduplicated by
    `@agent_kept_asked` (= the `@agent_kept` it asked about). It never
    enters NEEDS YOU and never touches `@agent_state`; unanswered, it just
    keeps asking, with no more toasts. An asking tab that also asks a
    question of its own or failed (its state, as the view has it) keeps
    those words on its second line; the peach rail stays. The tick reads the
    keep again right before it asks, so an answer in between wins.
  - **Agent gone**: a kept window whose agent exited to its shell (no
    `@agent_state`, a shell in the pane, no session running in it) is no
    kept tab: the sidebar's sync (`Plan::Unkeep`) and the tick (the
    backstop) clear `@agent_kept`, its asked mark and its entry, so a new
    agent there starts unkept. Pins are unchanged by this.
  - **The tick**: snooze.sh's LaunchAgent (`wake-due`, every 60 s) looks
    only once `~/.local/state/tmux-kept` exists (the first keep makes it),
    reads `tmux-kept/tick-next` with builtins and runs `kept.sh tick` (30 s
    cap) when it is due: the earliest moment a kept tab not asked yet will
    ask, an hour at most; every keep, confirm and let-go lowers it to at
    most an hour from then (a lowered `@kept_ask_days` is seen within the
    hour).
  - **The answer**: a tmux menu "Still need <title>?": `k` Keep N more days
    (`@agent_kept` = now, the asked mark cleared), `l` Let it go (unkept: an
    ordinary tab again, NOT closed), `p` Pin permanently (unkept, then
    pinned). It opens on a click on the asking row, on the toast, or on
    prefix T on an asking tab.
  - **Keys**: prefix T keeps this tab, or lets a kept one go (on an asking
    one: the menu); the agent menu's Space k (keep / unkeep, never the
    menu; offered only where kept.sh keeps: an agent, no child, no home,
    nothing parked or pending; always on a kept row); prefix t pins as
    before. On an asking row a click opens the menu, a right-click parks
    and a middle-click pins, as on any card.
- **Density ladder** (`layout::STEPS`): agents lose detail last. Before
  anything else the dock's gap and one line of chips are held back, with
  the PARKED line; the first two steps (with the gaps, and the one right
  after) also leave the dock its rows (every space a row and its caps). A
  frame then takes the first step at which every agent still gets two
  lines: (1) the dock takes the leftover rows, the richest form that fits
  (every space a row, else the client's and the attention ones, else
  chips; its caps go before a line of chips); (2) the blank rows go, the
  gaps between spaces in AGENTS before the section gaps; (3) the dock's
  reserve goes; (4) NEEDS YOU cards go to 1 line. There are no pads at any
  step: list tiles always stack edge to edge, every card one colour, consecutive
  cards alternating `tile` / `tile_lo`.
  (The bare spaces' headers go right after the gaps, `… N empty spaces`
  then nothing, every agent still at full detail; none outlasts the dock's
  list of every space a row.)
  Only then do the agents compress (idle folded into a `○○○ 3 idle · …` tile
  and a space's 2+ shells into one line, every agent one line, folded
  again, spaces collapsed to their header, their shells gone with it,
  then `… N more`), with NEEDS YOU held to at least 2 rows and a third of
  the body (`… N more need you`). Never two heights of agent row in one
  frame. Nothing is dropped silently: every agents-section row records the
  agents it stands for (`Row::covers`), and tests prove each is shown,
  folded, collapsed or counted at every size 2-110 rows.
- **Colour**: the canvas is the sidebar's own `mantle` (`palette::CANVAS`;
  every cell is painted, `--once` writes a `48;2;24;24;37` code on every
  untinted cell), and every tint is mixed over it. The surfaces are tiles
  and buttons in solid fills (no box-drawing lines anywhere): `tile` /
  `tile_lo` / `tile_hi` / `tile_me`, the panels, NEEDS YOU cards in their state colour
  mixed over the canvas (`Ink::Mix`, one tint per card, consecutive cards
  14% / 9%), the client's space's band (`layout::band`), the stash
  selection's mauve, the key-caps and the status-line modules; tests
  re-check every one against the canvas and its neighbours. Rows left
  over after all that buy spacing back: the gaps above AGENTS and
  NEEDS YOU, then the gaps between spaces in AGENTS (never a gap between
  cards; never PARKED: it stays one line). Dim text is `overlay2` (about
  6:1 on the canvas, 4:1 or better on any surface; `overlay` there is
  under 3:1).
- **Sync (told, not polling)**: the loop sleeps in `poll(2)` on stdin, the
  signal pipe, one Darwin-notification fd (`notify_register_file_descriptor`,
  libc FFI, no crate) and the client's exit watch. Two notice names:
  `com.mackhaymond.tmux.agent-state` (already posted by the indicator, the
  watcher and the window-linked/unlinked hooks on every state change) and
  `com.mackhaymond.tmux.focus` (posted by tmux hooks on session / window
  switches, session rename / close, by the `M-V` scope binding and the
  `M-v` view binding (scripts/sidebar-view.sh); the sidebar posts it itself
  after its own scope or view toggle so other sidebars
  follow). `$AGENT_STATE_NOTICE` / `$AGENT_FOCUS_NOTICE` rename them (tests).
  A notice schedules one snapshot 12 ms later (a burst is one refresh). The
  focus notice is registered on a fd of its own: it also reads the width
  mode at once (one `display-message`, "Width modes" above), so a resize
  never waits for that debounce. The
  timer is only a safety net: 5 s, or 0.5 s while a drawn agent pulses with
  `@agent_blink` (in flight, workflow or cua) or when notify(3) is missing.
  Measured on a private `-L` server (2026-10-15): window switch → sidebar
  shows `here` on the new row in ~40 ms, a state write + notice → card in
  ~37 ms (was 300-500 ms with the 0.5 s tick). Idle CPU over 60 s with
  nothing pulsing: 0.05 s sidebar (+children) and 0.02 s tmux server, down
  from 0.56 s and 0.12 s; with an agent pulsing, unchanged (~0.54 s + 0.13 s).
- **Never alone**: once the sidebar has seen its client (`#{client_pid}` in
  the snapshot's client rows), it exits (status 0, so the pane closes) the
  moment that process exits: a kqueue `EVFILT_PROC`/`NOTE_EXIT` fd in the
  same poll, free until it fires (detach, `tmux` exit, or the tmux pane
  closed). A client missing from the snapshot proves nothing by itself
  (tmux 3.7 leaves suspended, prefix C-z, and locked clients out of
  `list-clients`): it counts as gone only if its pid is dead. While no client was ever resolved, a `wezterm cli list` (at most one
  per 5 s, as before) that finds the CMD+B pane gone or nothing else in the
  tab ends it too. A pinned fake `--client` never exits this way.
- **Status line** (`status::Registry`): `@sidebar_pids` lists the open
  sidebars' pids and `@sidebar_open` is its length (UB's bindings read the
  count). A live sidebar registers on start and unregisters on every exit
  path (a guard dropped on a normal return, the never-alone exit, SIGHUP /
  SIGTERM, an error, or a panic unwinding). Each change runs under a
  `flock` (one lock file per tmux socket, in `$TMPDIR`), drops every listed
  pid that is no longer a live `agent-ui` process (`kill 0` +
  `proc_pidpath`, so a reused pid does not count), and writes the list, the
  count and `status off` (count > 0) or `status on` (count 0) in ONE tmux
  command. Crash repair (a SIGKILLed sidebar leaves its pid behind): the
  next sidebar to start drops it; a live sidebar's refresh repairs at once
  (at most every 2 s) when its own pid is missing, a dead one is listed,
  the count disagrees, or the status line is on again (a config reload);
  and `agent-ui sidebar --repair` (one read, one write; prints the count)
  does it with no sidebar open, turning the line back on, and leaves
  `status` alone when there was nothing to repair. Hook it wherever a
  cheap check fits (e.g. `client-attached`). `@sidebar_clients` rides in
  the same writes, word for word beside `@sidebar_pids`: each open
  sidebar's client (`-` until one is resolved); a sidebar whose client
  resolves or changes re-registers on its next refresh (the same repair
  check).
- **Popups centre on the WezTerm row** (`@sidebar_width`, tmux.conf.tmpl
  "POPUP POSITION"): with a sidebar beside it the tmux client is narrower
  than the window, so tmux's `-x C` put every popup and menu off the
  middle. The leader (lowest live pid, as for the status jobs) keeps
  `@sidebar_width` = its columns + 1 (WezTerm's split divider), negated
  when it sits LEFT of its client (`STRIP_SIDE = "Left"`: its `left_col` in
  the `wezterm cli list` that resolved the client is the smaller), written
  only when tmux's value differs (first frame, a resize, a dropped value);
  the registry write that empties the list, or a `--repair` that finds
  none, unsets it. `@popup_x` = `(client_width - 1 + extra) / 2 -
  popup_width / 2`, extra = `@sidebar_width` when `#{client_tty}` is a word
  of `@sidebar_clients`, else 0 (then it is tmux's own `popup_centre_x`);
  tmux clamps a popup too wide to fit shifted to the client's right edge.
  Every centred display-popup / display-menu passes `-x '#{E:@popup_x}'`
  (`##{…}` inside `run-shell -C`, which expands formats before the popup
  exists); scripts and agent-ui (`status::POPUP_X`) pass
  `#{?#{@popup_x},#{E:@popup_x},#{popup_centre_x}}`, so a server that has
  not reloaded tmux.conf still centres (an unset `@popup_x` would be column
  0). One width for all sidebars: two of different widths share the
  leader's. tests/test_popup_x.py reads the drawn column off a nested client.
- **Toasts** (`scripts/notify.sh`, `status::Toast`, layout.rs "Toasts"):
  with the status line off, `tmux display-message` draws on the client's
  bottom line, which reads as the status line coming back. Scripts say
  things through `notify.sh [-c CLIENT] [-k info|ok|warn|error] [-t SECONDS]
  [-m SECONDS] [-T TITLE] [--] TEXT...` instead. One tmux read (`display -p` of the
  client's name, `@sidebar_pids`, `@sidebar_clients`, `@toast_seq`, the
  current `@toast` and the text expanded as display-message would) decides:
  a LIVE sidebar (its paired pid passes `kill -0`, so a SIGKILLed one still
  listed never swallows a message) open for that client (or, with no client
  resolved, any live sidebar) → a TOAST: one tmux write of `@toast_seq`
  (+1) and `@toast` = up to 4 records separated by RS (U+001E), oldest
  first, each `seq⇥epoch_ms⇥kind⇥ttl⇥client⇥text⇥title` (client empty =
  every sidebar, title empty = the kind's; expired records dropped, the
  newest 3 kept beside the new one; a trailing `;` escaped so tmux keeps
  it), then the focus notice (`notifyutil`, in the background). 6-field
  records (from before `-T`) still parse. Otherwise exactly the old
  `display-message [-c CLIENT] -- TEXT`. Every message is logged to
  `~/.local/state/tmux-notify/log` (`epoch⇥kind⇥client⇥text`, `⇥title`
  appended when `-T` gave one; trimmed to 500 lines past 1000). The
  sidebar reads `@toast` in its one snapshot (a `STATUS_FORMATS` field),
  keeps the records for its client or every sidebar, and draws the live
  ones as OpenCode-style cards OVER the top of the frame (no row moves; the
  rows beneath keep what they stand for), oldest on top, at most 3, a
  blank canvas row between two and under the stack:

  ```
   ┃ ✓ Done                         10:42 ┃    info ● Info blue · ok ✓ Done green
   ┃ parked Canvas Syllabus               ┃    warn ▲ Warning peach
                                               error ✕ Error red
  ```

  Square `┃` bars in the kind's colour down both sides of a `surface0`
  fill, no corners, a canvas margin each side; the glyph and title (`-T`'s,
  else the kind's) bold in the colour on the first row, the local time it
  was posted (`HH:MM`, libc `localtime_r`) right-aligned, dropped when
  narrow; the text word-wrapped under it into at most 3 lines, `…` on the
  last when more is left. Short frames drop the oldest card first, then
  body lines; a card never covers the last row, nor the key-table marks
  and the selection hint (the cards start under them). Under 16 columns or
  3 free rows the newest toast is one compact row instead (its bars, glyph
  and text), down to 2 free rows. The blank rows dismiss nothing. Each shows
  until `epoch + ttl` (default 4 s, error 8 s): the loop wakes at the
  earliest deadline on screen to draw that one away (no polling); a left
  click anywhere on a card dismisses THAT toast in that sidebar only, by
  its (seq, epoch_ms) id (the seq is read then written, so two racing
  posts can share one; never their posting time too). The dismissed ids
  are bounded (8) and forgotten once `@toast` no longer holds them.
- **Pause banner** (`sidebar/pause.rs`, layout.rs `pause_rows`; the
  contract is [agent-pause.md](agent-pause.md) "In the sidebar"): where
  prefix P's pause stands, so closing its popup or the tab loses nothing.
  `pause::phase` is pure (the parsed `progress.json` / `paused.json`, a
  clock of now / last wake / last boot, the snapshot's working and existing
  window ids and the server's `#{start_time}` → resuming, sending, ready,
  stopping, safe, or nothing), first match wins.
  `pause::Reader` stats both files in `$AGENT_PAUSE_STATE_DIR` (else
  `~/.local/state/agent-pause`) on every refresh and re-parses one only
  when its inode, size or mtime changed; `sysctl kern.waketime` only while
  `paused.json` lists targets, `kern.boottime` once. A press is in flight
  only while not done, its `<ms>-<pid>` process alive, begun after the
  boot and under 20 min ago (8 deliveries at a time, 60 s each: 160
  agents fit), so a killed toggle whose pid is reused never holds the
  banner; its record-only rows (a pause's `unidentified`, a resume's
  `gone`) are not counted. A wake OR a boot after `paused_at` is ready. A
  tmux server started after `paused_at` numbers windows from @0 again, so
  then every saved `window_id` counts as gone. WORKING is an agent window
  whose `stopped_for_pause` verdict is false, on the RAW snapshot (before
  homes are blanked; `pause::windows`); a gone window counts as stopped.
  While a press is in flight the files are re-stat'ed on the spinner's ticks (the script posts
  no notice per delivery). Malformed or torn files show nothing. The
  banner is the very top: one tile tinted in its phase's colour, a heavy
  `▌` rail, glyph and word bold in that colour, the meaning after it; a
  second row (dim) with who is still working or the labels. It matches
  CuaNotch (`layout::pause_hue`, `pause_bg`), never green (green means
  done), never peach: the MOVING phases (pausing, resuming: the spinner)
  the quieter `dimviolet` (`#6c5bd9`, violet at 85% brightness, same hue)
  on a 9% violet tint, as the notch pulses violet while pausing; the
  SETTLED ones (safe, ready: every paused agent stopped) electric `cyan`
  (`#00d9ff`) on a 14% cyan tint, as the notch glows cyan until the
  resume (white before; Mack: "solid white is no good"). Paused CARDS stay
  violet. The settled two part by emphasis: safe's `⏸ PAUSED` bold in
  cyan, ready's count on a SOLID cyan chip (dark ink), the one that asks
  for a press:

  ```
   ▌ ⠹ PAUSING  2 of 5 stopped          dim violet, 9% (also "sending 2 of 5")
   ▌   still working  Tmux Agent Sidebar, I…
   ▌ ⏸ PAUSED  safe to close            cyan, 14%, bold word
   ▌ [ ↻ 3 ready ] Tmux Agent Sidebar…  cyan, 14%, solid chip
   ▌   prefix P or click to resume
   ▌ ⠹ RESUMING  3 agents…              dim violet, 9%
  ```

  Two rows from 16 rows tall, one from 4: the panel under it and the
  sections take the squeeze, and toasts float under it, never over. Safe
  and ready rows click to `agent-pause.py resume <client>` through
  `run-shell -b` (prefix P's own shape; never `toggle`); the others do
  nothing.

  A target whose PAUSE tmux-mcp HELD (`"result": "held"` on a
  `progress.json` or `paused.json` target) and whose `window_id` still
  works is `pause::Held`: pausing (sending or stopping) lists it apart,
  never in `still working` (that row goes when only held agents are
  left), with its session and letter from the RAW snapshot (`@agent_key`,
  none in a hidden session). The PAUSE goes out urgent (through a draft),
  so tmux-mcp holds it only while it cannot read the prompt box; the
  reason is the `<why>` of the target's `detail` (`held for @h (…):
  <why>. It will be delivered…`, `pause::held_why`), and `pause::ask` maps
  tmux-mcp's wording to what to do: copy mode → `leave copy mode`, no
  prompt box on screen → `show its prompt`, the box without the cursor →
  `close its dialog`, a permission or question prompt → `answer its
  prompt`, a draft → `clear its prompt box`; any other reason is shown as
  it is (dim `sub`), none at all → `look at its tab`. `paused.json` keeps
  `held` until the resume, so `pause::Reader` remembers every held window
  it has seen existing and NOT working (per `paused_at`, per press):
  delivered, it is never held again in that pause (an agent woken while
  still paused is just `still working`); a window missing from the
  snapshot proves nothing. Each held agent gets a row of its own under the
  banner, on the banner's violet tint, its rail and `✎` in `yellow` (the
  "needs you" colour: the one thing to do there; never peach, ⌥W's armed
  caps). `waiting:` goes first when short of room, then a long title gives
  way to the agent's letter cap, then the title is cut. Up to 3 rows from
  16 rows tall (past 3: two and `+N more  look at their tabs`), one from
  10 (`N agents waiting` when several), none below. A click jumps to that
  agent's tab (`Target::Held`: the card's jump, but never a park or pin
  from the banner; `+N more` to the first not listed). Once its window
  stops working the row goes and the banner settles like any other.
  `Target::Held` and `Target::Resume` are guarded like the answer chips
  (`sidebar.rs` `guarded`, 400 ms `SETTLE`): when the held agent stops,
  the settled banner's resume row lands where the held row was, and a
  click aimed at the held row must not resume everyone.

  ```
   ▌ ⠹ PAUSING  1 of 2 stopped
   ▌ ✎ P0a  waiting: leave copy mode      44 cols
   ▌ ✎ P0a  leave copy mode               34 cols
   ▌ ✎ [k] clear its prompt box           34 cols, a long title
  ```

  **Void and glow off** ([agent-pause.md](agent-pause.md) "Dismiss and
  void"). The settled banner (safe, ready) carries a square `✕ void` chip
  at its first row's right end (`layout::void_row`), dim on the cyan a
  step up; ` ✕ ` when short of room, as at 34 columns (ready's labels keep
  10 cells before it shrinks). Voiding is confirmed: a first click only
  arms it (`Target::Void`), and the chip turns to ` ✕ void? click again `
  bold dark ink on solid red (` ✕ void? ` at 34; safe's `safe to close`
  makes way for it). A second click within 3 s (`sidebar::VOID_ARM`) on
  the armed chip (`Target::VoidArmed`) runs `agent-pause.py void <client>`
  through `run-shell -b`, exactly as the resume runs. The armed state
  reverts after 3 s (the loop wakes then to redraw it) and whenever the
  phase or the pause changes (safe → ready, resumed, voided, a new
  `paused_at`: compared on every re-read); a click on an armed chip that
  has just reverted arms it afresh, never voids. The armed chip ignores
  clicks for 700 ms after arming (`sidebar::VOID_FLOOR`; a re-arm starts
  it over), so a fast double click never confirms. Both chips are guarded like the resume (`guarded`, 400 ms
  `SETTLE`): a click aimed at a row a relayout moved never arms or
  confirms, and the armed chip is new under the pointer, so a double click
  never voids. A plain click anywhere else on the banner still resumes
  (and disarms). A moving banner has no chip. Right-click does nothing on
  the banner. `--once --void-armed` draws the armed state (previews).

  The banner ignores `glow_dismissed_at` (`agent-pause.py dismiss`, the
  notch's ring off): it shows whenever `paused.json` lists targets,
  dismissed or not, until resume or void. Dismissed, a settled banner says
  `glow off`, dim, at its second row's right end (`pause::Paused::glow_off`,
  `Reader::glow_off`); ready's hint shortens to `prefix P · click` for it
  at 34 columns.

  ```
   ▌ ⏸ PAUSED  safe to close   [✕ void]   44 cols ([✕] at 34)
   ▌   Island resize spring, C… glow off
   ▌ ⏸ PAUSED       [✕ void? click again]  armed, solid red ([✕ void?] at 34)
  ```
- **Rate-limit banner** (layout.rs `limit_rows`): a strip of its own, apart
  from the pause banner's cyan glow, right under it (the very top without
  one), only while some agent is rate-limited ([Rate-limited
  agents](#rate-limited-agents)). See there.
- **Status jobs** (`status::Keeper`): with the line hidden tmux runs none of
  status-right's `#()` jobs, and two of them must keep running:
  continuum's autosave (`continuum_save.sh`) and the usage tick
  (`codexbar-usage-status.sh --tick`). So the open sidebar with the lowest
  live pid reads `status-interval` and status-right (every 60 s) and runs
  each distinct `#()` command through `run-shell -b` once per interval (one
  tmux call), formats expanded as the line would. Needs a client row in the
  snapshot (no attached client: the line would not run them either).
- **Home windows**: a window with `@space_home` 1 (a space's landing
  screen) is never an agent row and never counted, in any scope, with
  `@spaces` on or off (its agent options are ignored; its space still shows
  as the client's). It has no row and no letter: the space's header stands
  for it (a click goes there; lifted while the client is on it).
- **Tests**: `tests/sidebar.rs` drives the live loop with test-only notice
  names (state and focus notices reflected in well under the 5 s net, scope
  set from outside, a window switch, the prefix / jump / stash key tables, a
  stray `@stash_sel`), checks the letters land in `@agent_key`, the
  registry (count, status line, crash repair by the next start, by a
  refresh and by `--repair`), the status job kept running, and that
  detaching a real nested client ends the sidebar within 1.5 s with the
  status line back on. `notify_toasts_in_the_sidebar_and_falls_back_without_one`
  runs notify.sh against the test server (`NOTIFY_TMUX`): the card on
  screen in under 1 s, gone at its ttl, dismissed by a click, two stacked
  (a `-T` title on the older), and `display-message` for a client without
  a sidebar and after the sidebar closes; `tests/test_notify.py` covers the
  script's CLI, sanitising, decision, the record stack (at most 4, expired
  dropped, 6-field records kept, the title field) and log.

### Rate-limited agents

A usage limit (Claude's StopFailure `rate_limit`, Codex's
`usage_limit_exceeded`, Grok's 429 `rate_limit`; Grok's capacity
`rate_limit`, a 503/529, stays a red failure) does not fail the agent: the tab hook marks it a
PAUSED agent with a reason (the contract is
[agent-tab-indicator.md](agent-tab-indicator.md) and
[agent-pause.md](agent-pause.md)): `@agent_state paused` and
`@agent_paused` as for the pause key, plus the window's `@agent_limit
"<resets_at> <type> <since>"` (`resets_at` epoch seconds, 0 when unknown: a
model limit) and, once the limit has passed but the agent waits for Mack,
`@agent_limit_lifted <epoch>`; `@agent_detail_kind limit` with readable
`@agent_detail`. Mack's setting is the global `@agent_limit_autoresume`
(on unless `off` / `0` / `false` / `no`, trimmed, any case, as
agent-pause.py reads it; unset = on).

- **Read**: agent-ui's window format carries `#{@agent_limit}` and
  `#{@agent_limit_lifted}` (`tmux.rs` `FIELDS`), parsed into
  `model::Limit` (a junk reset reads 0, never a guess); the global setting
  rides on the client row (`STATUS_FORMATS`, `Status::limit_autoresume`,
  no extra fork).
- **What it is**: `Window::limited` (`status.rs`), the library's `show`
  verdict `limited` (contract §3): `@agent_limit` is set, the turn state is
  `paused` OR `idle`, and the window is not working. Idle
  counts because agent-pause.py's `limit_send` unsets `@agent_paused` and
  flips paused → idle just before its RESUME: a paste held behind a draft
  (up to 2 h) or lost leaves the window idle with the limit (maybe lifted),
  and it must still read limited (its card, its chip). `Cat::of_show` files
  every limited window in the paused bucket: never attention, never NEEDS
  YOU nor agent-jump.sh's queue, never idle-folded or
  stale. Slots follow the RAW state, mirroring the watcher's `slot_active`:
  `paused` holds none; `idle` holds one only with a fresh `@agent_pending`
  (an answered prompt), limited or not, so the two never disagree on a
  number. A limited agent that is running, asking, failed or done (Mack
  prompted it again; the limit is kept until the turn's outcome) is what it
  is, not limited.
- **Mark**: `󱎫` (nf-md-timer_sand, U+F13AB) in peach (`#fab387`),
  `model::LIMIT_GLYPH` / `LIMIT_HUE`,
  the same whether the limit holds or has lifted: the words tell those
  apart. Provisional; it must match the tab's mark and CuaNotch's palette.
  Its words are `limit`, never `paused` (`model::state_words`).
- **Where a limit stands** (`model::Limit::stage`):
  lifted; no reset time (resets_at written 0); unknown (the reset would not
  parse, overflows an i64, or is more than 400 days from now,
  `LIMIT_HORIZON`: never drawn, never a crash nor an empty time); before
  the reset; resetting (past it, inside agent-pause.py's 120 s grace,
  `model::LIMIT_GRACE` and agent-pause.py's `LIMIT_GRACE`:
  change them together); passed (past the grace, not lifted: the tick
  deferred it, a manual pause or the wake grace). It is RESUMABLE
  (`Limit::resumable`, the script's own rule) when lifted, with no or an
  unknown reset time, or passed.
- **Sidebar card**: a paused card in peach: the rail, the mark on the
  right (`󱎫 limit` on a one-line card), and in place of `paused` its
  second line (`layout::limit_line`), the richest form that fits:

  ```
   ▎  s  Soon limited            󱎫
   ▎     limit · resets 1:00 AM   2m      today
   ▎     limit · resets Tue 1:00 AM       another day (Nov 2 1:00 AM a week out)
   ▎     limit · resetting                inside the grace: no chip
   ▎     limit · reset passed[ ⏎ resume ] past it, deferred
   ▎     Opus limit[ ⏎ resume ]           no reset time: @agent_detail's words
   ▎     model limit[ ⏎ resume ]          ... or this, without any
   ▎     limit · reset unknown[ ⏎ resume ]
   ▎     limit lifted[ ⏎ resume ]  5m      lifted
  ```

  With no reset time the line is the indicator's `@agent_detail`
  (sanitized, blanks collapsed; `Opus limit · /model to switch` whole when
  it fits, else the part before ` · `, else cut), `model limit` without
  one (`view::limit_detail`). A Grok limit always has no reset time (type
  `grok`, `resets_at` 0: its free tier resets over a rolling 24 h), so its
  card reads `Grok limit · resets over 24h` (or `Grok limit`) with the
  chip: only Mack resumes it. The ` ⏎ resume ` chip (solid peach) follows
  whenever the card is resumable. Narrower, `resets` goes, then the time
  (`limit`); the words give way before the chip, then the chip alone, then
  the words without it. Times are local (`text::when`: 12-hour clock, the
  weekday within six days, the date further).
- **Resume**: the chip (`Target::LimitResume`, guarded like the answer
  chips) runs `agent-pause.py limit-resume <win>` through `run-shell -b`
  for that one agent, never the pause key's `resume`.
  `Actions::limit_resume` checks the window as it is now first and says
  why not in the footer, in the script's words: gone, `not rate-limited
  any more`, `rate-limited until <t>` before the reset, `limit just reset ·
  auto-continue first, try after <t>` inside the grace; the script decides
  the rest. Anywhere else on the card goes to the window as before. The
  menu has no per-agent resume (⏎ goes to the window): it only shows.
- **Banner** (`layout::limit_rows`): drawn while any agent of any space is
  rate-limited (`ViewModel::limited`, PINNED included, global in both
  scopes), under the pause banner. One tile, peach at 12% (`LIMIT_TINT`),
  a heavy peach `▌` rail; the mark and `rate-limited` bold peach, the count
  bold, then when (the EARLIEST believable reset among those not lifted:
  `resets <t>`, `resetting` inside its grace, `reset passed · resume when
  ready` after; none believable (written 0, garbled, too far): `no reset
  time · resume when ready`; all lifted: `lifted · waiting for you`) and the
  setting (`auto ↻` or `auto off`):

  ```
   ▌ 󱎫 rate-limited · 2 · resets Tue 1:00 AM · auto ↻    one row when it fits
   ▌ 󱎫 rate-limited · 2               auto ↻             two rows (34 columns)
   ▌   resets Tue 1:00 AM
   ▌ 󱎫 2 · resets Tue 1:00 AM                            one short row
  ```

  Two rows from 16 rows tall (the first shedding `rate-limited`, then the
  setting; the second `resets`, then clipped), one from 8 (shedding `·
  auto`, `rate-limited`, `resets`, then the time), none below. The COUNT is
  never cut. A click goes to the agent it is about (the earliest reset;
  else the first held).
- **Menu**: the glyph and letter badge peach, the reason by stage (`limit
  resets …`, `Opus limit  /model to switch`, `model limit`, `limit
  resetting`, `limit  reset unknown`; `view::limit_words`), the header
  `󱎫 N limit` apart from `⏸ N paused`.
- **Tests**: `sidebar/layout/tests/limit.rs` (cards, chip cells, forms,
  banner forms and placement, every size), `model.rs`
  `limited_is_paused_with_a_reason` / `limit_parse_and_resumable`,
  `tmux.rs` `the_limit_fields_are_last`, `actions.rs`
  `limited_agents_park_and_resume_through_limit_resume`, `sidebar.rs`
  `a_lifted_limit_card_resumes_on_its_chip`, `menu/render.rs`
  `limited_is_a_peach_paused_agent_out_of_the_needs` /
  `limit_reasons_at_the_edges`, `text.rs`
  `when_words_say_the_day`.

### Agent insight (`src/insight.rs`)

Per agent, from its OWN transcript (several agents often share one checkout
with no worktrees, so `git diff` of the folder is everyone's work): the
files it edited that are still uncommitted (`+48 −12 · 3f`), what it is
doing, and how full its context is (`Agent::insight` in the view; the
context only for `agent-ui insight`, never on a card). On the cards
(`layout.rs`, `says` / `extras`):

```text
 ▎  d  Tmux Agent Sidebar      ⠹ working
 ▎     › Wiring the badge +48 −12 · 3f 1m   working: its todo
    g  Lost suit jacket
       > find the receipt         +5 7m    idle: your last prompt
```

- **Row 2 says**, first that applies: an asking / failed agent's reason
  (unchanged); a working agent's in-progress todo, else its live activity
  (both after the blue `›`), else its run detail (`Edit layout.rs`), else
  your last prompt; a done agent's message; an idle one's old outcome,
  else your last prompt. A prompt reads after a faint `> ` (how Claude Code
  marks what you typed), never the blue `›` of what it does now.
  `no reply yet` / `no activity yet` only when there is nothing at all.
- **Diff badge**, before the age: `+48` dim green, `−12` dim red (a zero
  side left out), ` · 3f` dim; none while clean. A click on it runs
  `agent-ui diff <win> --client <tty>` (nothing when that fails; `no tmux
  client` without one; ignored, like the answer chips, until the card has
  sat 400 ms), with `AGENT_UI_DIFF_FILES` naming its shared file (below)
  when there is one; a right or middle press there still parks or pins the
  card. NEEDS YOU cards carry it too (line 2, never beside the answer
  chips); a one-line card puts it before the state word.
- **One publisher per server** (`insight::Board`, `src/insight/board.rs`).
  Every WezTerm tab runs a sidebar; only the one holding `<dir>/<key>.lock`
  (`flock(LOCK_EX|LOCK_NB)`, held for its life, let go by the kernel
  however it exits) runs the insight engine and writes the shared files.
  The others run NO engine: they mirror `<key>.json` whenever `<key>.gen`
  changes, woken at once by the publisher's Darwin notice
  (`com.mackhaymond.agent-ui.insight`, `$AGENT_INSIGHT_NOTICE`; on a fd of
  its own, read with no snapshot), so every sidebar's badges agree; and
  they try the lock again on every refresh, so one takes over when the
  holder is gone. Taking the lock first removes what the key had published
  (`.gen` first: a crashed holder's files are never trusted) and other
  servers' leftovers whose lock nobody holds (`.gen`, `.json`, `.files`;
  their `.lock` once untouched a day; temp files after a minute). A worker
  that gives up (3 engine panics, or no thread) removes `.gen`, then lets
  the lock go, for good; a holder exiting cleanly does the same; a publish
  that cannot write (full or read-only disk) ends publishing (its own
  engine kept). A FAILED snapshot (tmux did not answer) changes nothing:
  the key stands and the engine never sees it (it would forget every
  window's history). No key known yet, or a folder it cannot use: its own
  engine, nothing published.
- **Shared files**, under `<dir>` = `$AGENT_UI_INSIGHT_DIR`, else
  `$XDG_STATE_HOME/agent-ui/insight`, else `~/.local/state/agent-ui/insight`
  (`insight::files_dir`). `<key>` = `<#{start_time}>_<8 hex: FNV-1a of
  #{socket_path}>` (`board::server_key`: a restart renumbers windows, so a
  new key; two servers started in the same second still differ):
  - `<key>-<window id without @>.files` (`files_path(key, win)`): that
    agent's dirty files, `insight-files`' format exactly (each repo's work
    tree on its own line, then its files repo-relative after a tab).
    Written only when the set changed; removed once the window has no
    dirty file or is gone.
  - `<key>.json`: every window's insight (`board::encode`: `generation`,
    then `windows` → `{kind, transcript, doing, todo, prompt, ctx_used,
    ctx_window, diff: {added, removed, files} | null, diff_known,
    dirty_files, touched}`; `diff_known` missing, from an older publisher,
    reads false).
  - `<key>.gen`: `<pid> <generation> <complete>`, written LAST after each
    result (`complete` 1 once a pass with every repo answered whole landed
    since this holder took the lock); then the lock file is touched and
    the notice posted.
  - `<key>.lock`: the election.
  All written atomically (temp file + rename), 0600, folder 0700. A reader
  (`agent-ui diff`) trusts the `.files` only while `board::verified`: `.gen`
  there saying complete, and the lock held (a try fails); else its own
  one-off engine, ` · unverified`. `AGENT_UI_DIFF_FILES` (the click passes
  it) comes first.
- **No context meter** (Mack: "no need for the context %"): the insight
  still reads it (`ctx_used` / `ctx_window`, `agent-ui insight`), but no
  card draws it, one line or two, NEEDS YOU or PINNED; its cells go to
  the doing text and the badge.
- **Narrow**: the file count goes first, then the badge, then a PINNED
  card's space tag, before the doing text has under 12 cells past its
  mark (`DOING_MIN`, or its whole). At 34 columns a working card keeps
  `+48 −12` beside a 12-cell doing line.
- **Freshness**: the worker's result lands after the refresh that asked
  for it; while it holds a snapshot (at most 10 s) the publisher's loop
  looks every 0.5 s (`TICK`) and puts a new generation into the view (and
  the shared files) without a snapshot; a mirror reads it when the
  insight notice wakes it. `sidebar --once` reads the insight once, synchronously.
  `AGENT_UI_NO_INSIGHT=1` reads none at all, live or `--once` (the
  integration tests set it).

- **Transcript.** Claude: the window's session id as the pins resolve it
  (`pins::sessions`), then `~/.claude/projects/<slug>/<sid>.jsonl` (else a
  scan of the project folders, cached), plus `<sid>/subagents/*.jsonl` for
  its subagents' edits. Codex: `@agent_rollout`, else
  `~/.codex/sessions/*/*/*/rollout-*-<@agent_session_id>.jsonl`. OpenCode,
  Grok: none (a Grok's `transcript_path` is its own `updates.jsonl`, never a
  Claude transcript; `Engine::update` skips both kinds).
- **Reads.** Incremental per file by (inode, len, mtime): only appended
  whole lines (a half-written one is read again whole); shrunk, replaced or
  rewritten → parsed again. At most the last 32 MB on first sight (an edit
  further back in a 100 MB transcript is not attributed). Lines are
  JSON-parsed only when a substring test says they matter.
- **Extracts.** Touched files: Claude Edit / Write / MultiEdit /
  NotebookEdit (an errored call does not count), Codex `FileChange` items
  (else `apply_patch` paths). Doing: the latest todo list's in-progress item
  (TodoWrite, TaskUpdate, Codex `update_plan`), else the last real prompt
  (no tool results, meta, notifications, peer messages; `<pasted_content>`
  tags off; first line). Context: Claude's latest usage (input + cache read
  + cache creation) of 1M for a `[1m]` id / Fable / anything seen past 200k,
  else 200k; Codex `token_count` (`last_token_usage.input_tokens` of
  `model_context_window`).
- **Diff.** Touched files by repo root; per repo one `git diff --numstat -z
  --no-renames HEAD -- <files>` plus `git ls-files --others
  --exclude-standard` (untracked = all lines added), `--no-optional-locks`,
  3 s timeout; asked again only when the files, index, HEAD or HEAD reflog
  changed, and at most every 5 s (a half answer, one of the two failed, is
  asked again). Committed files drop out by themselves, and once a current
  answer shows a file clean after an agent's last settled edit of it, a
  later change there is not that agent's until it edits the file again
  (A's committed edit never lends A the diff B makes afterwards).
- **Doing and context, refined.** A real prompt newer than the todo list
  hides its stale in-progress item; `[message from @…]` (another agent) is
  no prompt; a model switch or a compaction forgets the usage peak.
- **Threading.** The sidebar's `Insights` hands the latest snapshot to its
  own worker thread at most every 2 s, only while that is idle; a frame
  reads the last results and never waits (`generation()` moves when new
  ones land). A panic in the engine is caught (never stuck busy), the
  engine is made afresh, and three in a row turn insights off. Transcripts
  and untracked files are opened non-blocking and only when regular (a
  FIFO never hangs the worker).
- **CLI.** `agent-ui insight [@id] [--json]` prints them;
  `agent-ui insight-files @id` prints that agent's dirty files: each repo's
  work tree on its own line, then its files repo-relative, one per line
  after a tab.
- **Diff popup** (`src/diff.rs`). `agent-ui diff @id --client tty` (the
  client is required: tmux would guess one) shows those files' uncommitted
  diff, nobody else's. The files: `AGENT_UI_DIFF_FILES` (the sidebar's
  click passes its own published file), else, while `@sidebar_open` says a
  sidebar runs, its published file for the window (`insight::files_path`,
  keyed by the server's `#{start_time}`; none = nothing dirty, as the badge
  says), else a one-off engine over the window, whose title ends `·
  unverified` (no attribution history, last 32 MB only). Per repo `git diff
  --no-renames HEAD -- <files>` (the empty tree before a first commit),
  then each untracked one as an addition (`git diff --no-index /dev/null
  <file>`; at most 200, none over 1 MB: a `# untracked, not shown: …` line
  instead); pathspecs in batches of at most 128 KB, never one argv near
  ARG_MAX; several repos each start with a `# repo <root>` line (a magenta
  rule in the less fallback). A git that fails says `diff: git failed in
  <root>: <its first error line>`. The plain diff goes to a 0600 temp file
  and a `display-popup -w 90% -h 85% -x <@popup_x>` titled ` d · <title> ·
  +A −R · Nf ` pages it: `delta` (git's `core.pager` here, so its `[delta]`
  config) through `less -R -c --mouse`, else `less -R` over the diff in
  git's colours (`AGENT_UI_DIFF_PAGER=less` forces that). No `-E`: tmux
  closes the popup on Esc / C-c itself (less cannot tell a bare Esc from an
  arrow key's), and after `q` the script runs `display-popup -C -c <tty>`.
  The popup opens the file, unlinks it, then pages (its command and `-d`
  are not formats: no `#` doubling there). Nothing dirty: no popup,
  notify.sh says `d: no uncommitted changes` (the letter, else the title);
  not an agent / no transcript / gone: said the same way. Exit 0 shown, 1
  refused, 2 usage. It returns when the popup closes (tmux's display-popup
  client waits), so callers run it detached or from `run-shell -b`. tmux
  silently opens no popup over one still up: the temp file still there
  afterwards says so (`diff: popup could not open`, exit 1). The menu's
  Space d passes `--after <its pid>` and closes; the diff waits for that
  pid first and retries once 300 ms later. Keys: ⌥W then ⇧letter
  (spaces.conf, docs/spaces.md), the menu's Space d, a card's diff badge.
  `--print` prints the popup's tmux argv, one per line, instead.

### Stale agents (`Agent::stale`, `layout.rs` `stale_hint`)

A quiet sweep hint on the card of an agent that has sat a long time with
nothing to do: a hint only, never an action (no auto-close, no key of its
own; close it as ever: prefix q, Space x, or ⌘W on the tab).

```text
    g  Lost suit jacket
       > find the receipt   close? · 4h      idle 4h, nothing it edited dirty
    k  Port the parser
       > port it +48 −12 unsaved work · 5h   idle 5h, its edits uncommitted
```

- **Who.** An agent whose state is `idle` or `done` (by `@agent_since`'s
  epoch, the state stamp) for at least `@agent_stale_after` seconds. Never
  working, asking, failed or paused, never with a workflow (⚙) or cua (◎)
  flag in flight, never an idle agent whose prompt was just answered
  (`@agent_pending` fresh), never a pending space's claude.
- **Clean or dirty** is the insight's answer, nothing new is asked of git:
  uncommitted changes in the files the agent itself edited (its transcript's
  Edit / Write / … and its subagents', [Agent insight](#agent-insight-srcinsightrs)),
  not the whole cwd repo (several agents share one checkout; a change made
  through Bash, `sed` say, is not attributed). Only a KNOWN answer counts
  (`Insight::diff_known`: every touched file outside any repo, dirty now,
  or shown clean by a whole git answer current since the agent's last edit
  of it). No insight (an OpenCode or Grok agent, a transcript not found yet), or a
  repo not answered yet: no hint, never a guess.
- **The hint**, on the card's second line after the diff badge, before the
  age: `close?` in the placeholder's faint ink (`overlay1`; `overlay2` on
  your own card) when nothing it edited is dirty; `unsaved work` dim peach
  (peach at the badge's 70% over the card) when something is. Narrower, in
  order: the badge's file count goes, `unsaved work` becomes `unsaved`,
  the badge goes, the ` ·` before the age goes (`close? 4h`, so Mack's 34
  columns still say it), then the hint, all before the text keeps under
  `DOING_MIN` cells. A one-line card (under 26 columns, or the tightest
  step) has no hint. NEEDS YOU cards carry none either (they are there to
  be read).
- **Pinned** agents are kept on purpose: never `close?`; `unsaved work`
  still shows (on their PINNED card, before the space tag).
- **`@agent_stale_after`** (global user option, seconds; unset: 10800 = 3
  hours; `0` turns the sweep off; anything not all digits is the default).
  It rides the sidebar's one snapshot call (the client row's status tail,
  `tmux::STATUS_FORMATS`), so it costs nothing per tick:
  `tmux set -g @agent_stale_after 7200`.

### Sleeping agents (`@agent_asleep`, agent-sleep.sh)

An agent tab idle for long enough (`@sleep_idle`, default 2 h; 30 min
under memory pressure), or one Mack puts down with ⌥W `,`, is **asleep**:
its agent process is gone (the memory is freed), but the tab stays where it
was with its letter, pin, kept mark, title and `@agent_*` options, and its
pane shows a dimmed snapshot of its last screen with "Space Space to wake"
(Enter or ⌥W `,` wake it too; the same conversation resumes in that pane).
Every surface keeps treating it as the idle agent it was: agent-status
reports `show=idle` (plus `asleep`, `safe_to_close` true, never pausable),
so the roster row, the stale hint, the jump order and settle/park/snooze are
unchanged; the only mark is a small sleep icon (`󰒲`) on the row and on the
tab bar. Closing it (⌘W, settle, park) writes the ⌘Z entry from its sleep
record, so ⌘Z resumes that conversation. Mechanics: docs/agent-tab-indicator.md
(`@agent_asleep`) and agent-sleep.sh.

Every harness the roster knows except opencode can sleep (claude, abby,
codex, grok, copilot, agy; opencode never, see agent-sleep.md; the marker's second word is its kind, and the row keeps
its harness logo). In a family nothing changes shape: a sleeping child keeps
its nested row under its parent (with the same `󰒲`), counts in the parent's
kids chip and is never busy; a sleeping parent keeps its children (it is
idle, not gone: no orphan mark), and its kids chip keeps counting them. A
desk tab that is asleep is closed by desk-sweep's usual idle rules (its
prompt-box check is skipped: the viewer has none, and a sleeping tab has no
draft by construction).

### Instant feedback (`@tab_busy`, `Agent::busy_at`, `App::handle_with`)

What is being done to a tab shows on its row from the next frame on.

- **The mark.** Scripts set the window option `@tab_busy` = `<verb> <epoch>`
  (`scripts/tab-busy-lib.sh`: parking, snoozing, closing, settling, sleeping,
  waking, moving, opening) and clear it. The snapshot carries it
  (`view::Busy`); an unknown verb, a mark 45 s old (`BUSY_TTL`, the library's
  own number) or one stamped over 5 s ahead is none, so a dead script never
  sticks. `waking` counts only while `@agent_asleep` is set: nobody clears it.
- **Starting.** An idle tab with `@agent_born` under 30 s old reads
  `starting…`; any real state beats it. The watcher unsets the option within
  a second of the agent's process showing up and posts no notice, so the
  sidebar refreshes every second while a tab is starting.
- **Drawing.** Spinner and verb (`⠋ parking…`) in lavender (`BUSY_HUE`) in
  place of the state word, over every state, on agents, NEEDS YOU cards (no
  answer chips meanwhile), shells, children and their strip; a desk row shows
  the glyph alone. Compact puts the verb for the title and its cap pulses, as
  it does in the rail. No idle, dormant or desk fold holds a busy tab. A mark
  that lapses needs no notice: the row's own spinner ticks draw that frame.
- **Presses.** `handle_with` draws one frame before anything that can block:
  the pressed row lifted or chip inverted (`layout::press`), or `parking…` on
  a right-clicked row (`App::local`). That row keeps this sidebar's word for
  1.5 s at most (`PARK_ACK`), then shows stash.sh's own mark; the mark gone
  with the tab still there is a refusal, and the row is its state again. A
  right-click on a tab already on its way only says so (`already closing…`);
  a left click still goes to it.
- **Answers** run on a thread of their own: the card says `allowing…` /
  `denying…`, and takes no second answer, until the prompt is gone or the
  refusal is said. A closing sidebar waits for one still out, 2 s at most
  (`App::finish_answers`). After a click on the pause banner its files are read on
  the spinner's ticks until it moves (6 s at most).

### Dormant spaces (`layout.rs` "Dormant spaces", `sidebar/fold.rs`)

State and recency fold the agents section, not only row pressure
(2026-11-10). The clock is `@thread_at`, the epoch of Mack's own last
prompt into a window (docs/agent-tab-indicator.md: a peer's message or a
harness wake-up never stamps it); a space's last prompt is the newest over
its agent windows. A window without a stamp (a restore, an older window,
a tab Mack never typed into) counts from its `@agent_since` while it is
idle (a prompt would have moved it to running since, so that is never
older than the real last prompt; a restore restamps it); with neither it
counts as just prompted and never folds or dims anything.

- **Dormant space**: every agent idle (nothing working, asking, failed,
  done or paused) and no prompt from Mack for `@space_fold_hours` (global,
  hours, default 4, `0` off; rides the one snapshot call). Shown as its
  header and counts alone, with rows to spare. Never the client's space
  (⌘N or a header click lands there, so it is open on arrival and folds
  again once he leaves), never a pending space.
- **Keep open by hand**: a dormant header ends in `▸`; a click on its
  counts or the chevron keeps the space open (`▾`), a second lets it fold
  again; anywhere else on the header still goes home. Kept by space name in
  `~/.local/state/agent-ui/space-open.json` (survives a restore; only the
  default server's sidebars write it, `$AGENT_UI_SPACE_OPEN` overrides).
- **Idle fold**: under an open header, an agent idle and unprompted for
  the same N folds into the space's `○ K idle · …` line at every height.
  Working, asking, done, recently prompted agents and the client's own keep
  their cards.
- **Stale nudge**: a space not prompted for two days with nothing live in
  it dims and shows the age (`3d`) before its counts. A hint only; off with
  `@space_fold_hours 0` too.
- **⌥⇧V** (Option-Shift-V; tmux's `M-V`, and `ESC V` typed into the
  sidebar) cycles the scope: this space → **active** (every space but the
  dormant and empty ones, the dormant counted on one `… K quiet spaces`
  line, a click on it goes on to all) → all spaces. The AGENTS header's
  hint names it (`⌥⇧V all spaces`). **⌥V** flips the view instead (the
  inbox, below). `tmux set -g @space_fold_hours 8` to change N.

### The inbox view (`@sidebar_view`, `layout/inbox.rs`, `bands.rs`)

The sidebar body has two views: **by space** (the default, everything
above) and the **inbox**, by lifecycle state over every space
(2026-12-04). The global `@sidebar_view` picks the view: `inbox`
(trimmed, any case) is the inbox. Unset or anything else is the by-space
view, byte-identical to before. It rides the one snapshot call (the client
row's status tail, `tmux::STATUS_FORMATS` field 40, `ViewModel::view`), so
a `set -g @sidebar_view inbox` shows at the next redraw.
`agent-ui dump --json` says which view is on (`"view": "inbox"` or
`"spaces"`). **⌥V** flips it: tmux's root `M-v` runs
`scripts/sidebar-view.sh toggle`, and `ESC v` typed into the sidebar
sets the option the same way. Either posts the focus notice, so every
sidebar redraws at once. A click on the INBOX header's `⌥V by space`
hint, or on the classic title in the inbox, flips it too.

The keys follow the view: in the inbox ⌥L / ⌥H walk its rows and a close,
park, snooze or settle lands the client where it came from (else the next
row), never asking to close a space (docs/nav.md "Keys in the inbox view").
Scripts read the rows with `agent-ui order --client <tty> [--json]`
(`sidebar/order.rs`: `bands::listed` over the renderers' own view prep,
`layout::prepared`), never a second copy of the order.

`bands::bands(…, View::Inbox, …)` decides who goes where and in what
order. Top to bottom:

- **NEEDS YOU** and **PINNED** are as in the by-space view, in the same
  order and with the same cards. In the inbox an asking agent's NEEDS YOU
  card is its only place.
- **INBOX**, a header in the slot AGENTS has in the by-space view, carries
  the way back on its right: `⌥V by space`.
- **WORKING** shows every running turn, oldest turn first, so rows never
  jump. Each is today's two-row card with the % cell as its main stat; the
  second line names the space (`tmux · 3m`). The header's right side reads
  `next d 80% · ?1`: the card with the highest fresh %, then how many still
  show `?%`. Either part is left out when it has nothing to say.
- **ETR before the %** (every view, `progress.rs` `Etr`): a report's `etr`
  (minutes left until the agent hands back; `progress(pct, label, etr,
  until?)`, `agent-progress … --etr MIN`; REQUIRED, like pct: a report
  without it is refused by the tool and the CLI, and is no report to the
  reminder hook) is stored as a deadline,
  `@agent_progress_eta` = report epoch + etr × 60 (unix seconds, set in the
  same tmux call; the indicator unsets it with `@agent_progress`). A WORKING card draws it right BEFORE its number,
  which keeps its column (`⠋  ~12m  80%`: the ETR's changing width moves
  only the gap and the title), counting down at each redraw: `~12m`,
  `~1h20` from an hour (5-minute steps), `~1m` under a minute; past the
  deadline `+3m` in peach, still counting. Nothing on an asking, idle or done card, a
  `?%` / `⋯` cell, or without an etr. It is the first thing to go short of
  room, whole (the title keeps `DOING_MIN`, the glyph and the number stay):
  full cards, the header (`next d ~12m 80% · ?1`)
  the overview card's progress row (`▰▰▰▰▱▱ ~12m   80%`) and its landing
  strip (the letter at its ETR, now to an hour out); never the rail.
  COMPACT always shows it: on the first row (`~12m 42`) where the name
  still keeps 6 cells there and the card its height, else on a row of its
  own under the name, right-aligned (14 columns: always that row). Only a
  card squeezed to its one row drops it (the number stays).
- **The seed: an ETR and a % from the turn's start** (Mack 2026-12-08:
  "always show ETR and %"). When a tab's job opens, reopens, or goes on
  under Mack's prompt (tmux-mcp's progress hooks: Mack's own prompt opening
  or continuing a job, a tab child's first prompt, a reopened round),
  tmux-mcp asks agent-time for the job's ETR at the job's last reported %
  (the main agent's own reports, remembered by the hooks; 0 at a job's
  opening), as a bare query, and with an answer writes a SEED:
  `@agent_progress` `<P> <epoch> <turn_start> -` (no label),
  `@agent_progress_eta`, and `@agent_progress_seed <write time>` (the
  seed's identity; agent-ui takes any nonzero digits as a seed). The epoch
  is set back (now − ETR × P ÷ (100 − P), never before the job's start) so
  the estimate below reads P at once and grows from there. One tmux call,
  landing only on the session's own agent window (`@agent_state` set,
  `@agent_session_id` empty or the same; ordinary tabs carry none, so the
  window is found by `@agent_session_id`, then tmux-mcp's agent records,
  then `~/.claude/sessions/<pid>.json`) while it has no real report or an
  older seed; written again ~2 s later, past the indicator's new-ask
  unset, only if the session still resolves to that window and no later
  prompt asked for another seed and the session has not ended. Every real
  report (the tool, `agent-progress`) unsets `@agent_progress_seed` in its
  own call; whoever unsets `@agent_progress` (the indicator's new-ask unset
  and `clear_state`) unsets it too, and agent-refresh carries it across a
  restart. No agent-time answer, no seed.
  A seed is not a report: the reminder hook never counts it. While seeded,
  a WORKING row shows the ETR as above and an ESTIMATED % from the clock,
  elapsed ÷ (elapsed + remaining) since the seed, clamped 1..95, with a
  leading `~` in the dim ink (`⠋  ~8m ~33%`; compact `~8m ~33`; the rail
  `~33` alone); past the deadline `~95%` and the ETR `+3m`. An asking card
  with only a seed shows no %. A seeded child counts 0 in its parent's span.
- **OPEN** shows idle and seen agents, newest return first, ONE row each:
  key-cap, title, the space tag (its name in the space's colour, or `⌘N`
  when the name would cut the title), then the age.
- **Shells**: every space's shells, one row each, tagged with their space;
  folded, one line of pills.
- The **dock** is the SHELF (below): no space list.

There are no space headers. The scope (⌥⇧V) plays no part: the inbox
always covers every space.

**The shelf (`layout/shelf.rs`, 2026-12-09).** Spaces are secondary in the
lifecycle view, so the inbox's dock lists none: no space rows, no chips,
no ⌘N map, no click to a space's home (on purpose, no replacement; ⌥V's
by-space view keeps today's dock, and compact and rail keep their own).
It is one raised panel (`tile_lo`, `▄` / `▀` caps), bottom anchored, that
answers what no other surface shows. Top to bottom, each block gone when
it has nothing:

```text
 SETTLE 4                       +1 more   said SAFE TO SETTLE, oldest idle
  l  Todoist CS35L             → settle   first, at most 3 (`→ park` mauve,
  j  Weekly Bus Factor → snooze tmrw 5:46 `→ snooze …` peach, `→ settle`
  d  BBG TV feature              → park   green); a click goes to it
 NEXT     Westwood apt · 6:46  +1         the soonest snoozed tab, +the rest
 PARKED 3  Roth IRA 1d · UCLA Westw… 11d  newest, oldest (snoozed: NEXT's)
 CLOSED   Using rmprint · 2h   ⌃S ? keys  ⌘Z's last close, THE CORNER
```

- **SETTLE** lists an agent that SAID it is safe to settle (`@agent_settle`:
  `settle`, `park` or `snooze <epoch>`, the recommendation of its "SAFE TO
  SETTLE…" line) while the status library's `safe_to_close` holds, idle or
  done: never pinned, kept, working, asking, failed, paused or limited, a
  child, a home or a pending space's claude (`Agent::settles`). The
  sidebar only READS the option, from the one snapshot. The tab indicator's
  Stop publishes it from the agent's final reply (its last bold SAFE TO
  SETTLE line, when it ends the reply, read by snooze-recommend.py
  `settle`), unsets it at any turn start, with the session, on a park,
  snooze, unpark or wake, and on a tab child (agent-tab-indicator.md, "The
  settle verdict"). A `snooze` whose time has come shows as a plain
  `→ settle`. The recommendation
  shortens with the width (`→ snooze till
  <when>`, `→ snooze <when>`, `→ snooze`), then goes before the title is cut
  under a third of the line (14 cells at most).
- **NEXT**: the soonest wake still ahead (`ViewModel::snoozed`), `+K` the
  rest. Click: the stash picker (`Target::Stash`, as prefix h).
- Kept tabs due for "still need this?" have no shelf line: the inbox body's
  KEPT section already asks on their rows.
- **PARKED**: the count (mauve chip) of the parked tabs that are not
  snoozed, then the newest and the oldest with their ages; the titles share
  what is left, each cut with `…`, gone under 4 cells. Click: the stash
  picker.
- **CLOSED**: the last close of ⌘Z's backlog, the history's last unpinned
  line (what a bare ⌘Z reopens; a reopened entry is gone from the file),
  titled as closed-tabs.sh's picker titles it, and its age. Read with the
  stash's pinned entries (`stashed.rs`, only when the file's mtime, size or
  inode changed; the scan stops at the last unpinned line). Click: ⌘Z's
  backlog picker (`Target::Restore`, prefix X's `closed-tabs.sh pick-popup
  '' <client>`; closed-tabs.sh finds the client's session from its tty).
- **THE CORNER** moves to the shelf's last line: a message, the watcher's
  warning, else the `⌃S ? keys` hint (its whole form kept at 36+ inner
  cells: the last line's words leave it room). A quiet day is that line
  alone, empty but for the hint.

The body has priority: the inbox holds no rows back for its dock (the
by-space view's space reserve is gone here), the shelf takes what the body
leaves, at least one line. Short of rows the caps go first, then SETTLE's
rows one by one (`+K more`, then the header with the agents' letters),
then CLOSED, PARKED and NEXT whole, the gap above the dock last of all.
The one line left is never empty while a block has something (SETTLE's
header, else NEXT, PARKED, CLOSED).

**Short of rows.** The frame's own steps come first, as in the by-space
view: the gaps, NEEDS YOU's second lines (the dock holds no reserve in the
inbox). Then:

1. OPEN folds from its oldest row up into one `+N more · k Name, …` line.
   Each letter is in its space's colour, and a click on a name goes to it.
   Some cards never fold, as in every other fold: the client's own, one
   just answered, freshly done or back from a snooze, and anything not
   idle.
2. The shells go into one line of pills.
3. An open family goes to its strip.
4. Every PINNED and WORKING card drops to one line.
5. OPEN and the shells go into one ` … N more` line, and WORKING's last
   cards join it.
6. PINNED itself is cut.

WORKING never loses a card before OPEN is wholly folded. A frame too short
to give NEEDS YOU a row still counts the asking agents, on the body's last
` … N more` line.

The ladder costs a few card draws per frame however many rungs it tries:
`layout/inbox.rs`'s `Body` draws each card once per form and adds the
heights up. At 60 agents a release frame takes about 3–4 ms, against
6–23 ms for the by-space view.

**Compact and rail** draw the same blocks: ` working` and ` open` labels
in compact; OPEN's idle cards fold into one `○` row of caps; the shells go
on one caps row. With no space headers, a quiet letter (an idle card's, a
shell's, a fold's) is inked in its space's colour.

**A restore lands old tabs as old (`src/stamps.rs`, 2026-12-05).** What
reads as new goes by two window options that die with the server:
`@agent_since` (OPEN's newest-return order, a card's age, the idle fold)
and `@thread_at` (the idle fold, dormant spaces). A restore or a ⌘Z reopen
brings the agent back in a new window, running the same session, with a
fresh `@agent_since` from its SessionStart and no `@thread_at`. Before this,
every restored tab read as just returned. Now the live sidebar keeps both per SESSION
ID (found as the pins find it) in `~/.local/state/agent-ui/stamps.json`
(`$AGENT_UI_STAMPS`; default server only, like `pins.json`). The file is
written atomically and only when a stamp changes. Entries unseen for 30
days are pruned, and it holds at most 1000. On every refresh the stored
stamps are laid over the snapshot before the view is built:
- `@thread_at` unset → the session's stored one.
- An UNTOUCHED window (idle, no `@agent_turn_start`, no `@thread_at`)
  whose stamp is newer than the stored one → the stored stamp, until the
  window's own stamp changes or a turn starts.
- No entry, but the agent was started to resume (claude `--resume <id>`,
  grok `-r <id>`) and the file exists → a stamp 30 days before it was first
  met: it sinks to the bottom of OPEN, never on top as new, and its space
  can still go dormant. A file written by a newer version is left alone
  (the sidebar then runs without the store).

A window with no session id, or a sidebar running before the file's first
write, behaves as before. NEEDS YOU is untouched: a restored tab comes back
idle, so an unread reply from before the restore lands as seen. Only
`since_t` / `thread_at` in the sidebar's own snapshot change; tmux's options
stay as written. `@snooze_back` already survives a restore through
`resurrect-save.sh`'s tab-state.txt.

### External subagents (`view.rs` `kids_split` / `kid_needs`, `layout.rs` "Kids")

A parent agent's CHILD tabs (external subagents of any harness: claude,
abby, codex, opencode, grok, copilot, agy, spawned by `agent-spawn` or
abby-delegate; docs/agent-tab-indicator.md §8) are its subagents in the
sidebar and the menu, not agents of their own (Mack's direction,
2026-11-23: like native subagents, folded by default). The sidebar trusts
only the shell reconciler's DERIVED options (never `@agent_parent`):
`@agent_child` (on a child: its IMMEDIATE parent's window id, set only while
that parent is a live agent in a visible space), `@agent_kids` (`"<total>
<busy>"` on the root: busy is running, asking, paused or not started) and
`@agent_kids_ask` (the most urgent asking child; the sidebar does not need
it). Drawing only: `@agent_spawn_task` (a child's one-line task, its row's
title), `@agent_spawn_result` (`ready` / `read`: its ✓ green or dim) and
`@agent_kid_orphan` (an ex-child's tag). The snapshot reads all of them in
its one call (agent-ui `tmux.rs` FIELDS, 56). A child stuck before its first
turn (a startup dialog, or any screen that is no prompt box) is written
`needs-input` with detail kind `startup` ("startup dialog: …" / "not
started: …") by agent-spawn's `_startup`, so it is an asking child like any
other: its root's NEEDS YOU card, no allow/deny keys (docs/agent-tab-
indicator.md §8, "A child that never starts").

```text
 NEEDS YOU                             2
 ▌  a  Abby orchestrator ◉ perm · ⚙ 3 4m    an asking child: its root's
 ▌ [A] ↳ perm Bash ca…  y  allow   n  deny   title, the child's state; a
 ▌  h  Plain asker                ◉ asks    click, y/n go to the CHILD.
 ▌ [C] Ship it?                       6m    One card per asking child.
 AGENTS                        all spaces
 ▎  a  Abby orchestrator ↳ 4 · 3 working ⠋  FOLDED (the default): one chip;
 ▎ [A] › Bash cargo test                1m  line 2 the busiest child's doing

 ▎  a  Abby orchestrator ↳ 4 · 3 working ⠋  OPEN (a click on the chip):
 ▎ [A] › Bash cargo test                1m  a live row per child, family
 ▎     ↳ C Parser rewrite              ⠋ 2m  order, a grandchild 2 cells in;
 ▎       ↳ C Fixture gen               ⠋ 5m  its cap blinks while it works,
 ▎     ↳ X Docs pass                   ✓ 3m  solid while it asks; ✓ green
 ▎     ↳ C Tests for parser          ◉ perm  until the parent reads it

 ▎  ↳  C ⠋  C ⠋  X ✓  C ◉ perm               short of rows: ONE strip row
```

(`[A]`, `C` and `X` stand for the AgentMarks logos: abby's 3-cell mark, the
1-cell claude and codex glyphs.)

- **Who is a child** is decided ONCE per view (`view::kid_roots`): its
  `@agent_child` names a window, it is itself an agent in a shown session,
  and its parent is a child itself (a grandchild folds under the root) or
  a shown agent: not a home, not parked or hidden, in ANY space. Otherwise
  it is a plain agent: own card, counts and NEEDS YOU entry. Counts, NEEDS
  YOU, pins and the menu read that one verdict, so none of them flips with
  the scope or the view (⌥⇧V, ⌥V; they match `agent-jump.sh list` and ⌥S).
- **A child** has no card, PINNED entry, ⌥W pin digit (pinning one is
  refused) or pool letter (`menu/letters.rs` skips it from birth: the raw
  `@agent_parent` / `@agent_spawn_id`), and counts in no header. Ways in: a
  click on its row under an open family, the menu (below), and its root's
  NEEDS YOU card while it asks.
- **Folded by default**: the root's card carries one chip after its title,
  ` ↳ 3 · 2 working` (shorter as room runs out: ` ↳ 2/3`, ` ↳ 3`; the state
  word goes to its glyph first), and no child rows; its first row stands
  for the whole family. The workflow's gear is not drawn while a child is
  busy (the watcher lights it for busy children too; a workflow with no
  child busy keeps it).
- **Open**: a click on the chip opens the family in THIS sidebar (view
  state, never a tmux option; a second click folds it; `agent-ui sidebar
  --once WxH --kids-open @1` previews it): a live row per child (Design A)
  under the full card, each a click to the child's pane. Short of rows the
  family goes to one STRIP row (Design B: a pill a child, its mark and
  state, `+N` for the rest; a pill goes to its child, the `↳` folds), before
  the cards go to one line, and keeps it under a one-line card; from the
  spaces' collapse on it folds like a closed one.
- **The root** reads as working while any child is busy (a done turn is
  then no NEEDS YOU entry, like a fleet out). Held for them (no run of its
  own), its second line says what its busiest child does now, else
  `waiting on N subagents`.
- **Every asking child** (its own current state needs-input or failed)
  is one NEEDS YOU card: its root's title, the child's state, stamp and
  words after `↳` (`↳ perm Bash`), sorted as the child (as `agent-jump.sh
  list` and ⌥S do); the card, its answer chips, a right-click and the
  menu's Needs row act on the child's pane. Never a card of the child's
  own. A parent asking itself has its own card besides. `agent-ui needs`
  mirrors `agent-jump.sh list`: both are the library's `returned` order
  (`model::returned`, `agent-status returned`; `tests/parity.rs` checks it).
- **Kin tags**: in space scope a child in this space whose root lives in
  another space is drawn as its own card here (it still counts nowhere),
  its second line tagged `↳ a · work` (the root's letter and space); an
  ex-child whose parent's agent is gone (`@agent_kid_orphan`) is a plain
  agent tagged `↳ (parent gone)`.
- **The menu** (prefix q / ⌥W): a child is listed right under its root
  (its family in family order, `↳` and indented 2 cells a level past the
  first, titled by its task); it has no letter, so the arrows and Enter
  reach it. A filter that leaves the root out lists it in its own space.
- **The review popup** (prefix O) never offers a child; a parent's card
  says `↳ N kids`.
- **Adopted and detached children** (`agent-spawn adopt` / `detach`,
  2026-12-07). An existing agent tab adopted as a child gets the same
  options a spawned one is born with and is reconciled at once, so it folds
  into its new root's chip, its asks route to the root's NEEDS YOU card,
  and it drops off the AGENTS list and out of the pool on the next draw.
  `adopt` unsets its `@agent_key` itself (the allocator would otherwise keep
  the stale key until another window took the letter), so nothing caches a
  letter for it. A detached tab has every child option unset: it is a plain
  agent again on the next snapshot and the allocator gives it a letter (not
  necessarily its old one). The sidebar has no code of its own for either.

### Answering a permission prompt (`src/answer.rs`)

A Claude agent in NEEDS YOU on a tool-permission prompt (`@agent_state`
needs-input, `@agent_detail_kind` perm, `@agent_kind` claude) can be
allowed or denied without going to its tab:

- **Sidebar.** Its NEEDS YOU card ends line 2 with two square caps,
  ` y  allow   n  deny` (solid green / red key-caps, the words on the
  card's own colour; still two rows, one background), and its age moves up
  beside `◉ perm`. Under 39 columns (Mack's usual 34) the caps alone,
  ` y   n `, so the detail keeps its room; under 26 (no second lines) and on
  one-line cards in a squeezed frame, none. A left click on a cap or its
  word answers; the rest of the card still goes there.
- **Menu.** On that agent's row the Space strip lists `y allow` and
  `n deny` first: Space y / Space n answer at once (no y/n of the menu's
  own; the capture below is the check).
- **CLI.** `agent-ui answer <@id> allow|deny [--client <tty>] [--since
  <raw>] [--detail <raw>] [--nonce <value>]`: exit 0 sent, 3 the nonce is
  not the window's `@agent_prompt_nonce` or was already answered with
  (nothing sent; spent nonces are kept in `@agent_prompt_nonce_spent`), 1
  refused or a tmux read failed (said through
  notify.sh, warn, to `--client` when given; `$NOTIFY_SH` names another),
  2 usage (an unknown flag, a flag without its value or given twice; older
  CuaNotch builds take exit 2 as "fall back"). `--since` / `--detail` are
  the window's `@agent_since` / `@agent_detail` exactly as tmux gave them
  when the caller (CuaNotch's Allow / Deny buttons) drew its prompt; either
  one given that no longer matches is refused as `that prompt changed ·
  look again`, nothing sent (`answer::Seen`: the since's first word,
  numerically when both are numbers, else as text; the detail through the
  sidebar's `sanitize`, whitespace-trimmed). The match is against the
  snapshot whose raw values step 4's guard pins, so a re-ask between that
  read and the send is refused by tmux at the send as well.

Every path runs `answer::answer`, which sends nothing unless it is sure:

1. The window (as the current snapshot has it) is a Claude or Codex agent
   still in needs-input on a permission gate. Codex's approval overlay
   (verified on a live 0.177.4 pane) is answered only when its headline is
   one of Codex's own and what it asks matches the card's detail: allow
   types the digit of the single-use yes row, deny sends Esc; a question
   picker, a stdin request or any other layout is refused (`its screen
   shows another prompt · answer it in its tab`). After an answer the pane
   is read again, and a queued second approval keeps the tab in needs-input
   with a card for it. Grok (`answer Grok prompts in its tab`: its approval
   dialog is not read here), OpenCode and unknown kinds are refused.
2. It is the prompt the click or key saw: a chip and a menu row carry the
   prompt they drew (`answer::prompt_key`: `@agent_since` and the detail),
   and a window on another prompt by now is refused (`that prompt changed
   · look again`). The sidebar also trusts a left press on a chip (or a
   diff badge) only once that same target (window, allow / deny, prompt)
   has sat at that cell for 400 ms (`answer::Arrivals`, kept per target
   and cell across redraws, so the spinner's 125 ms redraws never restart
   or fake it): perm cards' chips stack in one column, so a card leaving
   would slide the next card's chip under a click aimed at the old one. A
   right or middle press on a chip parks or pins the card, as anywhere on
   it.
3. `capture-pane -p` of the agent's own pane (`Actions::agent_pane`, by
   TTY in a split) shows Claude Code's dialog as the LAST thing on screen
   (`answer::detect`, against captures of Claude Code 2.1.306 in
   `src/answer/fixtures/`): the last line starting `Do you want to` (`…
   proceed?`, `… create x.txt?`, `… make this edit to …?`), numbered options
   under it in order, one reading exactly `Yes` and a `No…` one last, then
   only blanks, wrapped option lines, the footer (`Esc to cancel · Tab to
   amend`, or a row of key hints in any order that holds `esc to cancel`,
   wrapped or not) and at most one closing rule under it (2.1.355 draws
   one, with the session's title). A side panel beside the dialog is
   cropped at the `│` where the dialog's own top rule ends. The top rule
   must be on screen: a dialog taller than the pane is refused (`the top
   of that prompt is off screen · answer it in its tab`), and so is a
   `Yes` row that wraps. With `--nonce` (the phone) the dialog's kind of
   tool (Bash, a file edit, Fetch, an MCP server, the sandbox network
   dialog) must not contradict the tool `@agent_detail` names (`its screen
   shows another prompt · answer it in its tab`); chips, the menu and
   CuaNotch send no nonce and skip that. An answered prompt (the input box is back), an
   AskUserQuestion picker (`Type something.`, `Chat about this`, `Enter to
   select` in any case) or any other layout is refused, with nothing sent; so is the
   select's `❯` anywhere but on the `Yes` line (moved onto an editable
   "don't ask again" row, a digit would type into it).
4. The capture rides in one tmux call with the pane's `cursor_y`,
   `history_size`, `pane_in_mode`, `pane_mode` and `synchronize-panes`,
   and the keys go through ONE `if-shell -F -t %N` whose condition is
   those same values plus the window's `@agent_since` and `@agent_detail`
   as the snapshot read them (escaped as format literals: `#,` `#}` `##`)
   (`answer::plan`): a pane that redrew or scrolled in between, or a
   prompt asked again in between, gets nothing (`its screen changed · try
   again`), checked by tmux itself at the send. Keys go to the
   pane by id: allow is the `Yes` option's digit (`1`: the single-use yes,
   never "Yes, and don't ask again"; Claude's select takes a digit as the
   pick), deny is `Escape` (the dialog's cancel, the same as its No). A
   pane left in copy or view mode (scrolled back) captures its live screen
   but would eat the keys as copy-mode commands, so `send-keys -X cancel`
   leads the same command list (only the scroll position is lost: the
   point is not having to go there); any other pane mode, and a window
   with `synchronize-panes` on (the key would reach every pane), is
   refused.
5. Then the window is discharged exactly as a look at it would: the
   indicator's own focus-hook entry point, `agent-tab-indicator.sh
   clear-current <window>` (needs-input → idle, `@agent_pending` and
   `@agent_seen_at` stamped), run through `run-shell` so it has the
   server's `$TMUX`. A denied call fires no PostToolUse, so without it the
   card stayed; and during a long allowed tool a second click would have
   answered the NEXT prompt. An allowed tool's heartbeat still re-arms
   `running` from the pending stamp, as after any answered prompt.

## Launch speed

Goal: the first frame well under 100 ms after the keypress. The binding runs
no shell and no tmux client: `run-shell -C` runs a tmux command, and
display-popup given several arguments execs `agent-ui menu` directly, which
paints in ~8-13 ms on a private server (the table in [agent-ui](#agent-ui)).
The old binding (a `run-shell` job through `zsh -c`, a `tmux display-popup`
client, the popup command through `zsh -c` again, then the Python roster)
took ~94 ms; the per-stage numbers of that work (2026-10-07) are in this
file's git history, with the Python roster.

The `zsh -c` cost is mostly ~/.zshenv's keychain lookup for the 1Password
token: the tmux server's environment does not carry it, so every `zsh -c` the
server forks runs `security` (`zsh -f -c true` is ~4 ms). The old binding
paid that twice.

## Troubleshooting

- **Which binding is live**: `tmux list-keys -T root M-w` shows
  `…/agent-ui menu`, or the notify.sh line that says agent-ui is not
  installed. Not what you expect: check `test -x ~/.local/bin/agent-ui`,
  then `prefix r`.
- **agent-ui popup flashes and vanishes**: run it by hand in a pane,
  `~/.local/bin/agent-ui menu --client "$(tmux display -p '#{client_tty}')"`
  (careful: ⏎ and the letter keys in that copy really move that client), or
  render one frame with `--once 120x40`. A build that fails shows up in
  `chezmoi apply`'s output; rebuild by hand to see cargo's error again.
- **Strip says `no tmux client`**: the other pane in its tab is not an
  attached tmux client (e.g. tmux was detached). It re-checks every 5 s.
- **CMD+B does nothing**: `wezterm show-keys | grep -w b` should list
  `SUPER b -> EmitEvent(...)`; run the sidebar by hand inside a WezTerm split
  to see the error: `~/.local/bin/agent-ui sidebar` (or `agent-ui sidebar
  --once 34x40` for one frame).
- **Red "client is gone" banner**: the tty passed in no longer matches an
  attached client (for example, the terminal was reattached). Close the popup and reopen it.
- **Ages all read the same**: `@agent_since` ("<epoch> <state>") is stamped at
  each transition by the hook's `set_state` (agent-tab-indicator.sh). The
  watcher is the backstop: it stamps changes that bypass the hook (the seen-it
  discharge, the stuck-running reconcile, the GC) and seeds windows it finds
  with no stamp (the idle seed). So every window the watcher seeded at once,
  for example on first deploy, shows that same moment. Ages become accurate
  from the next state change.
