//! The sidebar's pure half: a [`ViewModel`] and a size in, every row to draw
//! (each exactly `width` cells, with what a click on each cell does) out. No
//! I/O, so every density rule is unit-tested.
//!
//! ## Look: an app's panel, not text on a terminal
//!
//! OpenCode's and herdr's sidebars are the model. The sidebar paints its own
//! canvas, `mantle` ([`palette::CANVAS`], [`Ink::Canvas`]), one shade under
//! the terminals' `base`, so it reads as chrome beside them; no cell is ever
//! the terminal's default. On it sit raised surfaces, each leaving one
//! canvas column at each side of the sidebar ([`margin`], [`tile_row`]):
//!
//! - two PANELS in `tile_lo` behind half-block caps (`▄` above, `▀` below,
//!   [`pad_row`]): the usage panel at the top and the DOCK at the bottom;
//! - CARDS on one grid (c1 the state rail, c3-c5 the key-cap, c7 the
//!   title): agent cards are exactly two rows in ONE colour, stacked edge to
//!   edge, consecutive cards alternating the zebra's two shades ([`TONES`],
//!   [`shade`]: `tile`, `tile_lo`), afresh under each space's header; the
//!   client's own agent LIFTED ("you are here": `tile_me`, lavender 30%
//!   over the canvas, a full lavender cell down its right edge, its dim
//!   text `sub`; only the copy in the client's own space when a window is
//!   linked into two); NEEDS YOU cards their state's colour
//!   mixed over the canvas;
//! - SHELL rows: one row each, a TERMINAL LINE on a sunken strip (`term`,
//!   darker than the canvas where cards are raised), the same key-cap as
//!   an agent's, a green `❯` prompt; the client's own lifted;
//! - toasts: square `┃` bars on `surface0` (no corners).
//!
//! Hierarchy is tone and weight, never lines: section labels bold
//! `overlay2` ([`LABEL`]), titles `text` (bold when they have a state),
//! details `overlay2`, meta (ages, branches) dim. Blank canvas rows group
//! things: one above each section and each space's header, the first thing
//! to go when rows run short. Chips are square (the tmux status line's
//! catppuccin blocks): a [`module`] is ` key ` bold in dark ink on a colour,
//! then ` label ` on `surface0`.
//!
//! ## Shape: the usage panel, NEEDS YOU, the agents and shells (the body), the dock
//!
//! ```text
//!  ▄ prefix  ? keys ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄   the usage panel; the key table's
//!   S ━━━━━━━━┃━━━━━━━━━━   21%   −4%    mark a chip on its top cap; one
//!   W ━━━━━━━━━━━━━┃━━━━━   60%  +17%    meter per window, in its pace's
//!  ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀   colour (┃ = where the pace is)
//!
//!  NEEDS YOU                         1   (the count a square chip)
//!  ▌  g  1Password Sign-ins    ✓ done    a heavy rail in the state colour,
//!  ▌  ✻  Your four calls are done  4m    the key-cap solid
//!
//!  AGENTS               ⌥⇧V all spaces   (the scope: a key hint)
//! ▌ 1  main   main            ◐2 ○3     the client's space: a BAND of its
//!  ▎  d  Tmux Agent Sidebar ⠹ working    colour, a ▌ at the edge; ` N `
//!  ▎  ✻  › Running cargo test     26s    solid, the name bold in it. A card:
//!  ▎  q  Pause Resume Agents  ✓ done     a rail in its state's colour, the
//!  ▎  ⬢  Merged the pause key      2m    key-cap (quiet: the letter in its
//!     h  Canvas Syllabus                 SPACE's colour on a tint; solid for
//!     ✻  Synced 4 assignments      1h    the client's and asking / failed
//!     j  ❯ …/tmux/agent-ui               agents), the title, the state word
//!     k  ❯ nvim  agent-ui                right; idle: no rail, no word (back
//!                                        from a snooze: peach `󰀠 back`). The
//!                                        second line: the HARNESS MARK
//!   2  cs35l   main              ○1     under the cap (✻ ⬢: its 3 cells,
//!  ▎  w  Eight Component Va… ✓ done      one AgentMarks ligature), the
//!  ▎  ✻  I wrote tic-tac-toe.txt  9s     live blurb after a `›`, else a
//!                                        message; the age. Then the
//!                                        space's SHELLS, one row each a
//!                                        sunken strip: the key-cap, a green
//!                                        `❯`, the cwd, or the command and
//!                                        its folder (no mark: no harness).
//!                                        The header IS the space's home.
//!
//!  ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄   the dock: every space a row (⌘N
//!  ▌ 1  main               ◐2 ○3         order; the client's on its band),
//!    2  cs35l                 ○1         or chips; the MASTER's row, what
//!    ◆  master      › Reading 3 tabs     it does on its right; PARKED one
//!   PARKED  4              ⌃S ? keys    line, its count; on the right the
//!  ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀   keybind help's hint (a click opens
//!                                         it), a message or the watcher in
//!                                         its place; never the parked tabs
//! ```
//!
//! ## Spaces, homes and shells
//!
//! A space's HOME window (`@space_home`) is never listed: the space's header
//! is the home. A click on it (or on the space in the dock) goes to the home
//! window ([`crate::actions::space_landing`]), and while the client is on
//! the home the header wears the client's own lift (`tile_me` and the
//! lavender edge) instead of its band. Every other window without an agent
//! state is a SHELL of its space: listed in its space's group after the
//! agents, one row each ([`shell_row`]), with its letter from the same pool
//! as the agents ([`crate::menu::letters`]); in the steps that fold the idle
//! agents, two or more shells fold into one line of pills
//! ([`shells_line`]). Every space gets its group, even one with nothing but
//! its home: a BARE space is its header alone, nothing under it, a click on
//! it the home as any; a `@space_hidden` session lists no shells, and gets
//! a group only while it holds agents (as does every session with
//! `@spaces` off: no shells, no homes, the classic sidebar).
//!
//! ## Pending spaces
//!
//! A sentence typed into the new-space picker starts a claude in the hidden
//! `pending` session that builds the project and holds space number N
//! (docs/spaces.md "Pending spaces"). With `@spaces` on, each such window
//! is a space of its own ([`Space::pending`]) at N, in AGENTS and the dock
//! alike, in THE space order: the header ` N ` solid in the colour N will
//! have, [`CREATING`] dim italic where the name goes, the blue spinner after
//! it while the claude works; under it the claude's ordinary card (letter,
//! blink, rail, state word), its second line what it does now, else what it
//! asks, else the request typed (as a prompt). A click on the header, the
//! dock row or chip ([`Target::Pending`]) or the card (its [`Target::Go`])
//! opens its popup (`space.sh pending-open`): it lives in a hidden session,
//! so nothing ever selects it. It counts and asks like any agent (NEEDS YOU,
//! the header's counts); it pins; a right-click (park) does nothing.
//!
//! Without a [`Bar`] (no client space, no usage, nothing selected) the top
//! is the classic ` agents` / ` space` title with the counts.
//!
//! ## The bottom: the dock
//!
//! (The INBOX view's dock is its SHELF instead, [`shelf`]: no space list,
//! nothing held back for it; SETTLE, NEXT, KEPT, PARKED, CLOSED, the corner
//! on its last line. What follows is the by-space view's.)
//!
//! Spaces are listed nowhere else, so the dock's gap and one line of chips
//! are held back before anything else is laid out ([`spaces_min`]), with
//! the PARKED line (the old last row) and THE MASTER's row right above it
//! ([`master`]: one line in both views, from 3 rows; the title gives way to
//! it at 3, it gives way to a banner or the key-table marks). The first steps (with the gaps, and
//! the one right after) also leave the dock its rows ([`spaces_listed`],
//! [`Step::listed`]: every space a row and its caps); then the dock takes
//! the rows left over, the richest form that fits ([`bottom`]): every space
//! a row; else the client's space and those with an attention agent and
//! `+K more spaces`; else chips on as few as one line, each line kept over
//! the caps. Spare rows then buy spacing back (the section gaps, then the
//! gaps between spaces in AGENTS; never a gap between cards). PARKED is
//! always ONE line, its label and count (`none` dim with nothing parked),
//! at every height: the parked tabs themselves are never listed (prefix
//! h's picker, or the menu's Parked tab, shows them).
//!
//! The keybind help's hint rides on PARKED's right ([`keys_hint`]): `⌃S ?`
//! bold blue, ` keys` dim, as AGENTS' `⌥⇧V all spaces`; a click opens the
//! help popup on this client ([`Target::Keys`], prefix ?'s `agent-ui
//! keys`). It lives there, not on the `▀` cap under it, because PARKED is
//! the one dock row drawn at every height (the caps go when rows run
//! short), so the hint is always on screen and never costs a row. It
//! narrows to `? keys`, then `?`, and goes before PARKED's count would be
//! clipped; a message or the watcher's warning takes the corner while it
//! shows. While the prefix is armed the top cap's red ` prefix ` chip says
//! ` ? keys ` beside it too ([`marks`]).
//!
//! ## Toasts: OpenCode's cards over the top, so nothing moves
//!
//! notify.sh's messages (`@toast`, [`Toast`]) float OVER the frame as cards
//! stacked from its top (the screen's top right), oldest on top, at most
//! [`TOASTS_SHOWN`], a blank canvas row between two and under the stack
//! ([`toast_stack`], [`toast_card`]):
//!
//! ```text
//!  ┃ ✓ Done                         10:02 ┃   info ● blue, ok ✓ green,
//!  ┃ parked Canvas Syllabus               ┃   warn ▲ peach, error ✕ red
//! ```
//!
//! Square `┃` bars in the kind's colour down a `surface0` fill, a canvas
//! margin each side; the glyph and title (notify.sh `-T`, else Info / Done
//! / Warning / Error) bold on the first row, the local time it was posted
//! right-aligned; the text wrapped into at most [`TOAST_LINES`] rows. A
//! toast with a click action (`notify.sh -a`) asks for something, so it is
//! louder: a solid [`ASK_BG`] block with half-row pads ([`ask_card`]). The
//! rows beneath keep their place and what they stand for. A click anywhere
//! on a card dismisses that toast in this sidebar ([`Target::Toast`]); each
//! expires at its own deadline by the frame's clock, and
//! [`Frame::toast_until`] is the earliest one on screen. Short frames drop
//! the oldest card first, then body lines; the last row is never covered,
//! nor are the key-table marks and the selection hint (the cards start
//! under them). A sidebar too small for a card (under 16 columns or 3 free
//! rows) shows the newest toast as one compact row, down to 2 free rows: a
//! toast notify.sh posted is never lost to a size.
//!
//! ## Density ladder: agents lose detail last; never scroll, never drop an agent silently
//!
//! The agents section is the body. A frame takes the first step at which
//! every agent still gets its full detail ([`STEPS`]):
//!
//! 1. the dock gets the rows left over (above: "The bottom"); its minimum
//!    is held back before anything else is laid out;
//! 2. the blank rows go (the gaps between spaces in AGENTS first, then the
//!    section gaps: pure decoration goes before anything that says
//!    something); then, as needed, the bare spaces' headers (they say
//!    least: the dock lists those spaces too), from the end of the list,
//!    the client's own last, counted on one ` … N empty spaces` line, then
//!    that line too (with nothing left to list, the empty words are back);
//! 3. the dock's reserve goes (it may fall to chips); a bare header never
//!    outlasts the dock's list of every space a row (both list spaces;
//!    the headers say less);
//! 4. NEEDS YOU cards go from 2 lines to 1;
//! 5. only then do the agents compress (below), NEEDS YOU kept to the rows
//!    the agents' one-line shape leaves (at least 2, and at least a third of
//!    the body), cut with a `… N more need you` line.
//!
//! The agents' own ladder keeps every agent row the same height, the bare
//! spaces' headers already gone (its step 0 drops them, as above); then the idle
//! agents of a space fold into one `○○○ 3 idle · Name, Name…` tile (and its
//! shells into one line; never an agent back from a snooze: "Back from a
//! snooze" below); then every agent goes to one line (age beside its
//! state), unfolded, then folded again; then whole spaces collapse to their
//! header (with its counts, its shells gone with it), fewest attention
//! agents first (then the client's last, then fewest in flight, then
//! fewest windows back from a snooze); finally a `… N more` line. (Dormant spaces are their
//! header, and idle agents out of mind one line each, at EVERY step, step 0
//! included: "Dormant spaces" below.) The ladder's idle line names each
//! agent after its letter (`○○ 2 idle · k Notch Tasks, j Lost suit…`, the
//! letter bold in its space's key-cap colour), and a click on a name goes
//! to that agent ([`fold_row`]).
//!
//! Every agents-section row records the agents it stands for
//! ([`Row::covers`]), so a test can prove each agent is shown, folded,
//! collapsed or counted.
//!
//! ## Dormant spaces: state and recency fold too, not only rows
//!
//! The ladder above folds under ROW pressure; this folds what Mack is not
//! working on, at every height (2026-11-10). Its clock is `@thread_at`, the
//! epoch of Mack's OWN last prompt into a window (agent-tab-indicator.sh
//! stamps it on UserPromptSubmit only when its classifier says the prompt
//! is his: never a peer's `message_agent`, never a harness wake-up). A
//! space's last prompt is the newest over its agent windows
//! ([`crate::view::Space::thread_at`]). A window without a stamp (a
//! restore, an older window, a tab Mack never typed into) counts from its
//! `@agent_since` while it is idle ([`crate::view::prompted_at`]: a prompt
//! would have moved it to running since, so that is never OLDER than the
//! real last prompt, only fresher; a restore restamps it, so a restore
//! stays fresh); with neither it counts as just prompted (FAIL SAFE: it
//! never folds or dims anything). N is `@space_fold_hours` (a global,
//! hours, default 4, `0` off: the dormant fold, the idle fold and the stale
//! nudge all; [`Bar::fold_after`], [`Cx::fold_after`]).
//!
//! ```text
//!  ▌ 1  main                  ◐1 ○2     the client's space: never folds
//!  ▎  d  Tmux Agent Sidebar ⠹ working
//!  ▎  ✻  › Running cargo test     26s
//!     k  Notch Tasks Orchestrator  5h   idle and unprompted for N: ONE line
//!     j  Lost suit jacket         10h   each, letter, title, age
//!
//!    3  schedule               ○3 ▸     DORMANT: its header and counts alone
//!    4  bai                 3d ○2 ▸     ...and STALE: dimmed, the age
//!    6  mackhaymond.co         ○2 ▾     dormant but kept open by hand
//!     m  Launchpad catalog         5h
//!     n  Tunnel hostname           6h
//! ```
//!
//! - A space is DORMANT ([`dormant`]) when every agent in it is idle (by the
//!   whole space's counts, pinned ones included: nothing working, asking,
//!   failed, done or paused; no prompt just answered, no work out), none of
//!   its windows is back from a snooze ([`Space::back`]), and Mack has not
//!   prompted it for N. It is its header and counts alone (the
//!   collapsed form, its shells gone with it; the header stands for all its
//!   agents), whatever the rows. Never the client's space (⌘N or a header
//!   click lands there, so it is open on arrival; it folds again once he
//!   leaves), never a pending space, never one kept open by hand.
//! - KEEP OPEN by hand: a dormant header ends in a fold chip, `▸` after its
//!   counts; a click on the counts or the chevron ([`Target::Fold`]) keeps
//!   the space open (`▾` then), a second lets it fold again. The rest of the
//!   header still goes home, so "a click on a header goes home" holds
//!   wherever it did. Kept by space NAME in
//!   `~/.local/state/agent-ui/space-open.json` ([`super::fold`]: a session
//!   option would die with its server; a restore brings spaces back by
//!   name). Only a header that is dormant by the clock carries the chip:
//!   one collapsed for rows does not (keeping it open would not give rows).
//! - ONE LINE under an open header: an agent idle (its state stamp) and
//!   unprompted (its last prompt, [`Agent::prompted_at`]) for N ([`aged`])
//!   is its own one-row line at every height ([`aged_row`]: the ladder's
//!   one-line card, its letter's key-cap, its TITLE first (no diff badge;
//!   the age goes before the title is cut), its age), in the zebra, a click
//!   going to it as its card's. Working, asking, done and recently prompted
//!   agents keep their two-row cards, and so does the client's own, one
//!   with unsaved work and one back from a snooze (its `󰀠 back` card). Only row pressure (the ladder) merges idle agents
//!   into the `○ K idle · k Name, …` line. Shells are unchanged.
//! - STALE: a space Mack has not prompted for [`STALE_SPACE`] (two days),
//!   with nothing live in it (nor back from a snooze), dims ([`stale_space`]): its number a quiet
//!   chip (its colour on a tint), its name in the dim ink, the age (`3d`)
//!   before its counts. A hint only; nothing is done to it.
//! - ACTIVE scope (⌥⇧V, below) lists every space but the dormant ones (and
//!   the bare ones), which one ` … K quiet spaces` line counts and stands
//!   for; a click on it is the next scope, all spaces.
//!
//! ## Back from a snooze: weak attention, never an ask
//!
//! A snoozed tab (scripts/snooze.sh) comes back by itself when its alarm
//! fires, to the end of its space. Until Mack lands on it, the window
//! carries `@snooze_back` (the epoch it woke; tmux's hooks unset it on
//! arrival), on agents and shells alike ([`crate::view::Agent::back`]). It
//! says "this came back and wants your attention, but it is not urgent": a
//! tier UNDER needs-input, failed and done, never NEEDS YOU, never prefix d,
//! never the ⌥W menu's attention order. Its colour is peach ([`BACK_HUE`],
//! the alarm's: the menu's Snoozed rows), its glyph the alarm
//! ([`BACK_GLYPH`], nf-md-alarm, the tmux tab bar's).
//!
//! ```text
//! ▌ 1  main               ◐1 ○2 󰀠2   the header (and the dock row) count
//!  ▎  d  Tmux Agent Sidebar ⠹ working   the marked windows, agents and
//!  ▎  ✻  › Running cargo test     26s   shells: a peach `󰀠N` after the
//!  ▎  k  Weekly review        󰀠 back    state counts. An otherwise IDLE
//!  ▎  ✻  Drafted the summary      4m    card: a peach rail and `󰀠 back`,
//!     j  󰀠 …/tmux/agent-ui              its age since it WOKE. A shell:
//!                                       the alarm for the `❯`, its label
//!                                       peach.
//! ```
//!
//! - The CARD: only where it has no louder state word ([`state_word`]: an
//!   idle agent, no turn just done). Working, asking, failed, done, paused
//!   and rate-limited keep their own look; the mark adds nothing there (the
//!   header still counts it).
//! - It NEVER FOLDS while marked ([`marked`]): not an aged one-liner
//!   ([`aged`]), not in the idle tile ([`split_idle`]), and a space whose
//!   group lists a marked window (an agent in place or a shell:
//!   [`listed_back`]; a pinned one is in PINNED, never folded) is never
//!   DORMANT nor STALE-dimmed. Under ROW pressure it is WEAK attention, a
//!   tier under done: a collapsed space keeps it before a plain idle agent
//!   and after the attention, working, own and just-done ones
//!   ([`promotion_rank`]); among spaces equal on attention, the client's and
//!   in-flight work, more marks collapse later. Folded shells (the steps
//!   that fold, [`shells_line`]) keep their pill, its label peach.
//! - The header's `󰀠N` ([`Space::back`]) counts every marked window of the
//!   space, pinned agents too (as its state counts do). A CHILD is never
//!   marked (it folds under its root's card: the root carries the mark).
//!   The client's own shell keeps its own look (the hook clears the mark on
//!   landing anyway).
//! - COMPACT says it in its own idiom (the state is the row's colour): an
//!   otherwise idle card goes active in peach, a shell's cap solid peach
//!   ([`compact`]).
//!
//! ## Narrow widths
//!
//! Under 30 columns the ages go, under 26 the second lines, then the state
//! word shrinks to its glyph; titles take what is left and are clipped. A row
//! is always exactly the frame's width: nothing wraps. A card's insight
//! extra ([`extras`]: the diff badge) gives way first, its file count,
//! then the badge, before the doing text (or a one-line card's title) has
//! under [`DOING_MIN`] cells.
//!
//! ## Letters
//!
//! Every agent card, shell row and NEEDS YOU card carries the window's
//! lifetime letter (`@agent_key`, one pool for agents and shells, assigned
//! by [`crate::menu::letters::of_view`], the menu's own function) as a
//! key-cap ([`Badge`]) in its SPACE's colour, so the window says where it
//! lives anywhere in the list: quiet by default, solid where you look next.
//! A working agent's cap BLINKS, a second solid in the working blue (the
//! client's own, already solid, inverts: blue on `crust`) and a second its
//! usual look ([`blink_on`]), so the left edge says who works.
//! While ⌥W's jump table is armed every cap is inverted ([`ARMED`]: a peach
//! letter on `crust`), a look no calm cap has. Windows without one show the
//! cap blank; with no letter anywhere the column is not drawn.
//!
//! ## Harness marks
//!
//! Every FULL agent card (two rows: AGENTS, PINNED, NEEDS YOU, a pending
//! space's claude) says which harness runs it ([`crate::model::Harness`]:
//! `@agent_harness` when set, `abby` today, else `@agent_kind`; anything
//! else is OTHER): its logo from the AgentMarks font (WezTerm's fallback,
//! plane-16 private use: U+10C100 claude, ..01 codex, ..02 opencode, ..03
//! grok, ..04 abby, ..05 other), on the second row in the key-cap's 3
//! cells, exactly under the ` k ` cap ([`mark_lead`]). It is drawn as THREE
//! code points, the glyph then the continuation U+10C1FF twice (each one
//! cell; a continuation alone is blank), in ONE segment so the three cells
//! share fg, bg and attributes: WezTerm shapes that run into one ligature,
//! a logo 3 cells wide and a full cell high. Without a letter column the
//! card's indent (3 cells) has no room for the ligature and its pads, so
//! the bare one-cell glyph sits a pad after the rail. The colour is the
//! harness's brand colour (`h_claude` orange, `h_codex` near-white,
//! opencode `teal`, grok `sub`, `h_abby` a true red apart from the failed
//! state's, other faint `overlay1`) on the card's own colour: the cells
//! have no fill (one background per card); a selected card inks them crust
//! like the rest. A PINNED card's ⌥W digit ([`pin_cap`]) therefore sits
//! BESIDE its letter on the first row (the cells under the letter are the
//! mark's). One-line cards, the folded idle tile and the shell pills carry
//! no mark: a mark needs the second row. A SHELL row whose window has a
//! known harness (`@agent_harness`, set by ⌘E's launcher on a hookless
//! agent's tab) shows its one-cell glyph in its colour where the green `❯`
//! goes ([`shell_row`]): cursor-agent does; aider has no logo (OTHER) and
//! keeps the `❯`, as a plain shell does.
//!
//! ## Scope
//!
//! [`crate::view::Scope`] (`@spaces` / `@strip_scope`): in SPACE scope the
//! agents section shows only the client's session, its agents and shells
//! (its header and ` no agents in this space` when it has neither); in ALL
//! scope every space, in the space order, a bare one (no agents, no shells,
//! or all its agents pinned) as its header alone (the classic sidebar,
//! `@spaces` off: every session with agents). The words under AGENTS
//! (` no agents running`, ` all pinned above`) then show only when not one
//! space is listed (none at all, or every bare header made way for rows):
//! under bare headers they would say nothing new. ACTIVE scope (between
//! the two in ⌥⇧V's cycle: this space → active → all) is all scope less the
//! dormant and the bare spaces, the dormant ones counted on one ` … K quiet
//! spaces` line ("Dormant spaces" above; with nothing else listed the
//! words say ` all quiet`). NEEDS YOU, the spaces and parked stay global.
//! The AGENTS header's scope word (`⌥⇧V this space`, `⌥⇧V active`, `⌥⇧V
//! all spaces`) is the next step of the cycle once the scope is a thing.
//! (⌥V itself flips the VIEW: by space ↔ the inbox, [`inbox`], whose INBOX
//! header says `⌥V by space`.)
//!
//! ## Pinned
//!
//! A pinned agent (`@agent_pinned`, [`crate::pins`]) MOVES out of its
//! space's group into the PINNED block at the top of the agents section,
//! above the AGENTS header ([`pin_block`]): ` PINNED` like the other section
//! labels, the `⌥W 1-N` hint and the count on the right; its cards in PIN
//! order (first pinned first: pinning another never moves one already
//! there), each exactly as in its space (letter, state, rail, the client's
//! lift, clicks), the zebra afresh, its second line naming its space before
//! the age (`main · 4m`), and its ⌥W digit ([`pin_cap`]) beside its letter
//! (under the letter is its harness mark, as on every card). Global in BOTH scopes (that is what a pin is
//! for). NEEDS YOU still lists a pinned agent that asks. On the ladder the
//! pins take the frame's card height but never fold, and the spaces
//! collapse before a pin loses its card; only a frame too short for every
//! pin on one line cuts them ([`pins_cut`]).
//!
//! ## Desk
//!
//! Desk tabs ([`Agent::is_desk`]: main, `~/desk`) MOVE out of main's group
//! ([`ViewModel::desk_split`]) into DESK ([`desk`]), the first group under
//! AGENTS here and its own band after PINNED in the inbox; one row each,
//! folded first when rows run short; NEEDS YOU and PINNED win.
//!
//! ## Kids
//!
//! A delegated CHILD (an external subagent: any harness's tab spawned by
//! `agent-spawn`, abby-delegate's among them) is its parent's subagent
//! here, by the reconciler's derived options alone (`@agent_child`,
//! `@agent_kids`; docs/agent-roster.md "External subagents"). Before
//! anything is laid out (and before the pins split) every child MOVES under
//! its ROOT's card ([`ViewModel::kids_split`]): no card, NEEDS YOU entry,
//! pin, letter or count of its own. Who is a child is decided once per view
//! ([`crate::view::kid_roots`] over every space: its parent a shown agent,
//! no home, not parked; never by scope, so NEEDS YOU and the counts never
//! flip with ⌥⇧V). Not while the selection is live (every tab in its place,
//! as for the pins).
//!
//! ```text
//!  ▎  a  Abby orchestrator ↳ 4 · 3 working ⠋    FOLDED (the default): one chip
//!  ▎  Ⓐ  › Bash cargo test                5m    ([`kid_chips`]); line 2 the
//!                                                busiest child's doing
//!  ▎  a  Abby orchestrator ↳ 4 · 3 working ⠋    OPEN (a click on the chip,
//!  ▎  Ⓐ  › Bash cargo test                5m    [`Target::Kids`]): a row a
//!  ▎     ↳ ✻ Parser rewrite             ⠋ 2m    child ([`kid_row`]), family
//!  ▎       ↳ ✻ Fixture gen              ⠋ 7m    order, a grandchild 2 cells
//!  ▎     ↳ ⬢ Docs pass                  ✓ 3m    in
//!  ▎     ↳ ✻ Tests for parser         ◉ perm
//!
//!  ▎  ↳  ✻ ⠋  ✻ ⠋  ⬢ ✓  ✻ ◉ perm                ...short of rows: the STRIP
//! ```
//!
//! - FOLDED, by default: the parent's card carries one chip after its title,
//!   ` ↳ 3 · 2 working` (`@agent_kids`' total and busy; shorter forms ` ↳
//!   2/3`, ` ↳ 3` as room runs out, the state word going to its glyph
//!   first), and no child rows; its first row stands for every child
//!   ([`Row::covering`]). The workflow's gear is not drawn while a child is
//!   busy (the watcher lights it for busy children too): only for a workflow
//!   with no child busy.
//! - OPEN: a click on the chip opens the family in THIS sidebar
//!   ([`Opts::kids_open`], view state, never a tmux option); a second folds
//!   it. Under the full card, one live row per child ([`kid_row`], Design
//!   A): its key-cap (no letter: blinking to the working blue while it works,
//!   solid in its state's colour while it asks or failed), `↳`, its one-cell
//!   harness mark, its task (`@agent_spawn_task`), bright while working or
//!   asking and dim once done; its state on the right (the spinner and age,
//!   `◉ perm`, `✕ error`, a `✓` green while its parent has not collected the
//!   result, `@agent_spawn_result` ready, dim once read). A grandchild is
//!   indented 2 cells a level (capped at 2 levels). A click on a row goes to
//!   that child's pane.
//! - The LADDER: an open family keeps its rows at full detail; short of
//!   rows it goes to ONE strip row ([`kid_strip`], Design B: a pill a child,
//!   its mark and state, `+N` for the rest; a click on a pill goes to that
//!   child, on the `↳` folds the family) before the cards go to one line,
//!   and keeps its strip under a one-line card; from the spaces' collapse on
//!   it folds like a closed one ([`KidForm`]).
//! - A HELD parent (busy children, no run of its own) says on its second
//!   line what its busiest child does now (`› Bash cargo test`), else
//!   `waiting on N subagents`.
//! - NEEDS YOU: EVERY child asking or failed is a NEEDS YOU card of its
//!   root's (the root's title, the child's state and words after `↳`:
//!   `↳ perm Bash`), the card, its answer chips and a jump acting on the
//!   CHILD's pane ([`Need::via`]). Never a card of the child's own.
//! - KIN TAGS on a card of its own: in space scope a child here whose root
//!   lives in another space is drawn as its own card, its second line
//!   tagged `↳ a · work` (the root's letter and space, [`Agent::away`]); an
//!   ex-child whose parent's agent is gone (`@agent_kid_orphan`) is a plain
//!   agent tagged `↳ (parent gone)`.
//!
//! ## Space order
//!
//! ONE order everywhere: `@space_index` (⌘N), spaces without one after, by
//! name ([`space_order`]). The agents section's groups and the dock's spaces
//! both sort by it.
//!
//! ## Colour
//!
//! Every tint is mixed over the canvas ([`palette::mix`], [`Ink::Mix`],
//! [`Ink::Tint`]), or over a card ([`over`]: a quiet key-cap). Surfaces
//! ([`palette::UI`]): `tile` / `tile_lo` (the zebra), `tile_me` (the
//! client's own agent, both rows, its own shell, and its space's header while
//! it is on the home: [`MINE_BG`]), the panels (`tile_lo`),
//! NEEDS YOU cards (their state colour, 14% / 9%), the client's space's band
//! ([`band`]: apart from every card shade), the stash selection (SOLID
//! mauve with crust ink, the tab bar's selected tab: [`sel_row`]), toasts (`surface0`), and the solid chips. Dim text is `overlay2`.

use super::mode::Mode;
use super::pause::{Held, Phase};
use super::status::{ink_on, ink_rgb, tmux_colour, Bar, Kind, Toast, ToastId, Usage};
use crate::actions::watcher_problem;
use crate::bands::{bands, BandOpts, View};
use crate::model::{Cat, Counts, Flag, Limit, Stage, LIMIT_GLYPH, LIMIT_HUE, PAUSED_GLYPH, PAUSED_HUE};
use crate::palette;
use crate::progress::Cell as Pct;
// WezTerm draws the sidebar, so its cells are WezTerm's (2026-10-22: they
// were tmux's, see [`crate::text::wez`]).
use crate::text::wez::{clip, clusters, dwidth};
use crate::text::{plain, sanitize};
pub use crate::view::space_order;
use crate::view::{Agent, Need, Space, Stale, ViewModel};
use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::cmp::Reverse;
use std::num::NonZeroU16;
use std::ops::Range;

/// A palette colour name ([`palette::HEX`] or [`palette::UI`]).
pub type Hue = &'static str;

/// A colour a segment is drawn in: a palette name, one a tmux option
/// spelled (`@space_color`'s `#rrggbb`, the usage modules' `colour239`), or
/// a palette colour mixed over the canvas (a tinted surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Pal(Hue),
    Rgb(u8, u8, u8),
    Idx(u8),
    /// The colour at this percent over the canvas ([`palette::mix`]).
    Mix(Hue, u8),
    /// Any (r, g, b) at this percent over the canvas: a space's own colour
    /// as the tint of its header ([`tint`]).
    Tint(u8, u8, u8, u8),
    /// The canvas itself ([`palette::CANVAS`], the sidebar's own `mantle`),
    /// for the margin cells of a row that is otherwise a tile.
    Canvas,
}

impl Ink {
    pub fn color(self) -> Color {
        match self {
            Ink::Pal(p) => palette::color(p),
            Ink::Rgb(r, g, b) => Color::Rgb(r, g, b),
            Ink::Idx(n) => Color::Indexed(n),
            Ink::Mix(p, pct) => palette::mix(p, pct),
            Ink::Tint(r, g, b, pct) => {
                let (r, g, b) = palette::over_canvas((r, g, b), pct);
                Color::Rgb(r, g, b)
            }
            Ink::Canvas => palette::color(palette::CANVAS),
        }
    }
}

/// `ink` at `pct`% over `under` (any two inks, as the terminal shows them):
/// a key-cap's tint over its card, the client's dock chip over the dock.
pub fn over(ink: Ink, pct: u8, under: Ink) -> Ink {
    let (a, b) = (ink_rgb(ink), ink_rgb(under));
    let p = f64::from(pct.min(100)) / 100.0;
    let m = |x: u8, y: u8| (f64::from(x) * p + f64::from(y) * (1.0 - p)).round() as u8;
    Ink::Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// The client's space's BAND (its header in AGENTS, its row in the dock):
/// its colour over the canvas, from [`BAND_MIN`]% up in steps of 2 until
/// the band sits plainly apart (at least [`BAND_APART`] in RGB distance)
/// from the canvas and every card shade that can sit next to it (`tile`,
/// `tile_lo`, `tile_hi`), and [`BAND_APART_MINE`] from the client's own
/// card (`tile_me`, lighter and edged, often right under it); at most
/// [`BAND_MAX`]%.
pub fn band(ink: Ink) -> Ink {
    let (r, g, b) = ink_rgb(ink);
    let apart = |pct: u8| {
        let t = palette::over_canvas((r, g, b), pct);
        let d = |c: (u8, u8, u8)| {
            let d = |x: u8, y: u8| (f64::from(x) - f64::from(y)).powi(2);
            (d(t.0, c.0) + d(t.1, c.1) + d(t.2, c.2)).sqrt()
        };
        [palette::CANVAS, "tile", "tile_lo", "tile_hi"].iter().all(|n| d(palette::rgb(n)) >= BAND_APART)
            && d(palette::rgb(MINE_BG)) >= BAND_APART_MINE
    };
    let pct = (BAND_MIN..=BAND_MAX).step_by(2).find(|&p| apart(p)).unwrap_or(BAND_MAX);
    Ink::Tint(r, g, b, pct)
}

/// [`band`]'s range and how far apart it must sit.
pub const BAND_MIN: u8 = 16;
pub const BAND_MAX: u8 = 34;
const BAND_APART: f64 = 20.0;
/// How far a band keeps from the client's own card (lighter than any band
/// and marked by its lavender edge, so a smaller margin suffices).
const BAND_APART_MINE: f64 = 12.0;

/// `ink` at `pct`% over the canvas: a palette colour as [`Ink::Mix`], any
/// other (`@space_color`'s `#rrggbb`, `colourN`) as [`Ink::Tint`].
pub fn tint(ink: Ink, pct: u8) -> Ink {
    match ink {
        Ink::Pal(p) => Ink::Mix(p, pct),
        Ink::Canvas => Ink::Canvas,
        other => {
            let (r, g, b) = ink_rgb(other);
            Ink::Tint(r, g, b, pct)
        }
    }
}

impl From<Hue> for Ink {
    fn from(h: Hue) -> Ink {
        Ink::Pal(h)
    }
}

/// A run of text in one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    pub fg: Ink,
    /// None: the row's background.
    pub bg: Option<Ink>,
    pub bold: bool,
    /// Italic: only a pending space's `creating…` ([`CREATING`]).
    pub italic: bool,
}

pub(crate) fn seg(text: impl Into<String>, fg: impl Into<Ink>) -> Seg {
    Seg { text: text.into(), fg: fg.into(), bg: None, bold: false, italic: false }
}

pub(crate) fn bold(text: impl Into<String>, fg: impl Into<Ink>) -> Seg {
    Seg { bold: true, ..seg(text, fg) }
}

fn italic(text: impl Into<String>, fg: impl Into<Ink>) -> Seg {
    Seg { italic: true, ..seg(text, fg) }
}

/// A solid block: `text` in `fg` on `bg`, bold.
fn block(text: impl Into<String>, fg: impl Into<Ink>, bg: impl Into<Ink>) -> Seg {
    Seg { bg: Some(bg.into()), ..bold(text, fg) }
}

/// A pill cell: `text` in `fg` on `bg`, not bold.
pub(crate) fn on(text: impl Into<String>, fg: impl Into<Ink>, bg: impl Into<Ink>) -> Seg {
    Seg { bg: Some(bg.into()), ..seg(text, fg) }
}

pub(crate) fn width(segs: &[Seg]) -> usize {
    segs.iter().map(|s| dwidth(&s.text)).sum()
}

/// At most `room` cells; the segment that does not fit is cut with `…`
/// ([`clip`]) and nothing after it is kept.
pub(crate) fn clip_segs(segs: Vec<Seg>, room: usize) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut used = 0;
    for s in segs {
        let w = dwidth(&s.text);
        if used + w <= room {
            used += w;
            out.push(s);
            continue;
        }
        let left = room - used;
        if left > 0 {
            out.push(Seg { text: clip(&s.text, left), ..s });
        }
        break;
    }
    out
}

/// One line exactly `w` cells wide, `left` clipped to leave room for
/// `right`, the gap filled with `fill` (a space by default).
pub(crate) fn fit(w: usize, left: Vec<Seg>, right: Vec<Seg>, fill: Option<(char, Hue)>) -> Vec<Seg> {
    let right = clip_segs(right, w);
    let rw = width(&right);
    let mut out = clip_segs(left, w - rw);
    let pad = w - width(&out) - rw;
    if pad > 0 {
        let (c, hue) = fill.unwrap_or((' ', "text"));
        out.push(seg(c.to_string().repeat(pad), hue));
    }
    out.extend(right);
    out
}

// ---------------------------------------------------------------- surfaces

/// The canvas columns a tile leaves at each side of the sidebar (none in a
/// frame too narrow to spare them).
fn margin(w: usize) -> usize {
    usize::from(w >= 8)
}

/// A tile's width between the margins.
fn inner(w: usize) -> usize {
    w - 2 * margin(w)
}

/// `n` cells of the canvas, explicitly (a tiled row's margin).
fn bare(n: usize) -> Seg {
    Seg { bg: Some(Ink::Canvas), ..seg(" ".repeat(n), "text") }
}

/// One row of a TILE (a raised surface): `left` and `right` fitted into the
/// tile's width on `bg`, a canvas margin each side. The row's `bg` is the
/// tile's (segments without their own sit on it).
fn tile_row(w: usize, bg: Ink, left: Vec<Seg>, right: Vec<Seg>) -> Row {
    let m = margin(w);
    let mut segs = Vec::new();
    if m > 0 {
        segs.push(bare(m));
    }
    segs.extend(fit(inner(w), left, right, None));
    if m > 0 {
        segs.push(bare(m));
    }
    Row::new(segs).bg(Some(bg))
}

/// `row` (built [`inner`] wide) as a tile row on `bg`, its targets moved
/// past the margin.
fn into_tile(row: Row, w: usize, bg: Ink) -> Row {
    let m = margin(w) as u16;
    let mut t = tile_row(w, bg, row.segs, vec![]);
    t.targets = row.targets.into_iter().map(|(a, b, x)| (a + m, b + m, x)).collect();
    let meter = row.meter.map(|i| super::meter::MeterImg { x: i.x + m, ..i });
    Row { covers: row.covers, anim: row.anim, meter, ..t }
}

/// The half-block above the usage panel (`▄`, its top padding: half a row
/// of canvas, then half a row of the tile) or below it (`▀`): the tile's
/// colour on the canvas, between the margins. Not a target, stands for no
/// one. List tiles (agents, NEEDS YOU cards) have no pads: they
/// stack edge to edge, parted by the zebra ([`TONES`]).
const PAD_TOP: char = '▄';
const PAD_BOTTOM: char = '▀';

fn pad_row(w: usize, bg: Ink, glyph: char) -> Row {
    pad_with(w, bg, glyph, Vec::new())
}

/// A pad row carrying `chips` (solid blocks) from its third cell: a tab on
/// the tile's top edge.
fn pad_with(w: usize, bg: Ink, glyph: char, chips: Vec<Seg>) -> Row {
    let m = margin(w);
    let iw = inner(w);
    let lead = usize::from(!chips.is_empty() && iw > 2);
    let chips = clip_segs(chips, iw.saturating_sub(2));
    let mut segs = vec![seg(" ".repeat(m), "text"), seg(glyph.to_string().repeat(lead), bg)];
    let rest = iw - lead - width(&chips);
    segs.extend(chips);
    segs.push(seg(glyph.to_string().repeat(rest), bg));
    segs.push(seg(" ".repeat(m), "text"));
    Row::new(segs.into_iter().filter(|s| !s.text.is_empty()).collect())
}

/// A status-line module, the tmux bar's catppuccin blocks (square ends, no
/// caps): ` key ` bold in dark ink on its colour, then ` label ` on
/// `surface0` (no label: the key alone). Segments of the label without a
/// background of their own sit on `surface0`.
fn module(key: &str, key_bg: impl Into<Ink>, label: Vec<Seg>) -> Vec<Seg> {
    let bg = key_bg.into();
    let mut out = vec![block(format!(" {key} "), ink_on(bg), bg)];
    if !label.is_empty() {
        let s0 = Ink::Pal("surface0");
        out.push(on(" ", "text", s0));
        out.extend(label.into_iter().map(|s| Seg { bg: s.bg.or(Some(s0)), ..s }));
        out.push(on(" ", "text", s0));
    }
    out
}


/// The zebra's two shades: list tiles stacked edge to edge (agent cards,
/// one row or two, the idle fold) alternate them, so every card is ONE colour
/// and its neighbours the other.
const TONES: (Hue, Hue) = ("tile", "tile_lo");

/// The two panels' colour (the usage panel at the top, the dock at the
/// bottom), behind half-block caps.
const PANEL: Hue = "tile_lo";

/// The `k`th tile of a run's shade ([`TONES`]); a run starts afresh under
/// each space's header.
fn shade(k: usize) -> Ink {
    Ink::Pal(if k.is_multiple_of(2) { TONES.0 } else { TONES.1 })
}

/// What a click on a cell does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An agent row or a needs card: agent-jump.sh goto (`Actions::go`,
    /// Strip.click "goto").
    Go { win: String, session: String },
    /// A dock space row or chip, or a space header: that space's HOME
    /// window, else the session's active one (Strip.click "session",
    /// [`crate::actions::space_landing`]).
    Session(String),
    /// A PENDING space's header, dock row or chip (the claude window
    /// building it, [`Space::pending`]): its popup, `space.sh pending-open
    /// <win> <client>` ([`crate::actions::Actions::open_pending`]), never a
    /// select (it lives in a hidden session). Its card is a [`Target::Go`]
    /// like any agent's, which [`crate::actions::Actions::go`] routes there.
    Pending(String),
    /// A shell row (or its pill in a folded line): that window, like an
    /// agent row, but never parked by a right-click.
    Shell { win: String, session: String },
    /// agent-jump.sh next / back (no button draws them any more; kept for
    /// the click handler).
    Next,
    Back,
    /// The agents menu (Strip.open_menu), optionally on a tab ("all", "idle").
    Menu(Option<&'static str>),
    /// PARKED (its one line): the stash picker, exactly prefix h's
    /// `stash.sh unstash '' <client>`.
    Stash,
    /// THE MASTER's row ([`master`]): `master.sh show <client>`
    /// ([`crate::sidebar::master_command`]): there, starting it first when it
    /// is not running.
    Master,
    /// The inbox shelf's CLOSED line: ⌘Z's backlog picker on this client,
    /// exactly prefix X's `closed-tabs.sh pick-popup <session_id> <client>`
    /// (the client's own session, where a reopened tab lands).
    Restore,
    /// The `⌃S ? keys` hint on PARKED's right ([`keys_hint`]): the keybind
    /// help popup on this sidebar's client, exactly prefix ?'s
    /// (`agent-ui keys --client <client>`, [`crate::keys::popup_command`]).
    Keys,
    /// The red watcher warning: restart it (the strip's ⟳, Strip.click "restart").
    Restart,
    /// The scope word (or the classic title), and active scope's `… K quiet
    /// spaces` line: the next scope (this space → active → all), persisted
    /// in `@strip_scope` (Strip.toggle_scope).
    Scope,
    /// The inbox's `⌥V by space` hint (its INBOX header, [`inbox`]) and,
    /// in the inbox, the classic title: the other view, persisted in
    /// `@sidebar_view` (the sidebar's `toggle_view`, as ⌥V).
    View,
    /// A dormant space header's fold chip (its counts and `▸` / `▾`,
    /// [`group_header`]): keep that space open by hand, or let it fold again
    /// (`sidebar::fold`, kept by name across a restore). The rest of the
    /// header still goes to the space's home.
    Fold(String),
    /// A toast ([`Toast::id`]): dismissed, in this sidebar only.
    Toast(ToastId),
    /// The pause banner once the pause is settled (safe to close, or ready
    /// after a wake): `agent-pause.py resume <client>`, never `toggle`.
    Resume,
    /// The settled banner's `✕ void` chip ([`void_chip`]): a first click
    /// only arms it (the sidebar redraws it as [`Target::VoidArmed`]).
    Void,
    /// The void chip, armed by a first click: a second one within
    /// [`crate::sidebar::VOID_ARM`] runs `agent-pause.py void <client>`
    /// (docs/agent-pause.md "Dismiss and void"): the saved set is forgotten,
    /// nobody is resumed.
    VoidArmed,
    /// A perm card's `y allow` / `n deny` chip ([`answer_chips`]): answer
    /// that window's permission prompt ([`crate::answer::answer`]), only
    /// the one the card showed (`prompt`: [`crate::answer::prompt_key`]).
    Answer { win: String, session: String, allow: bool, prompt: String },
    /// A card's diff badge ([`extras`]): that window's diff popup,
    /// `agent-ui diff <win> --client <client>` (nothing when it fails).
    Diff(String),
    /// A pause banner's held row ([`held_rows`]): that agent's window, as
    /// [`Target::Go`], but never parked or pinned from the banner, and
    /// trusted only once settled under the pointer (when the agent stops,
    /// the banner settles and a resume row can land where the row was).
    Held { win: String, session: String },
    /// A LIFTED rate-limited card's `⏎ resume` chip ([`limit_line`]):
    /// `agent-pause.py limit-resume <win>`, that one agent, never the pause
    /// key's `resume` (docs/agent-roster.md "Rate-limited agents"). The rest
    /// of the card still goes to the window.
    LimitResume(String),
    /// A parent card's family chip (`↳ 3 · 2 working`, [`kid_chips`]), or
    /// the `↳` at the head of its strip ([`kid_strip`]): show or fold that
    /// window's children under its card. View state of THIS sidebar only
    /// ([`Opts::kids_open`]), never a tmux option; folded by default.
    Kids(String),
    /// A KEPT card that ASKS "still need this?" ([`kept_block`]): kept.sh's
    /// menu for that window on this sidebar's client (`kept.sh menu <win>
    /// --client <client>`: keep 3 more days, let it go, pin permanently).
    /// A kept card that does not ask is a [`Target::Go`] like any card.
    Kept(String),
}

/// One screen line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    /// Exactly the frame's width in cells.
    pub segs: Vec<Seg>,
    /// The row's background (None: the terminal's own background).
    pub bg: Option<Ink>,
    /// Click targets, `[x0, x1)` in 0-based cells (Strip.targets).
    pub targets: Vec<(u16, u16, Target)>,
    /// The agents, as (session, window id), this row stands for in the
    /// agents section: shown, folded, collapsed into a header, or counted.
    pub covers: Vec<(String, String)>,
    /// The row draws a spinner frame (a working agent): the frame animates.
    pub anim: bool,
    /// The row is part of the PINNED block (its header, its cards, its
    /// `… more` line), at the top of the agents section.
    pub pinned: bool,
    /// A usage meter whose bar is drawn as an image over this row's blank
    /// bar cells ([`super::meter`]); None: the text bar, or no meter.
    pub meter: Option<super::meter::MeterImg>,
}

impl Row {
    fn new(segs: Vec<Seg>) -> Row {
        Row { segs, ..Row::default() }
    }

    fn blank(w: usize) -> Row {
        Row::new(vec![seg(" ".repeat(w), "text")])
    }

    fn bg(mut self, bg: Option<Ink>) -> Row {
        self.bg = bg;
        self
    }

    /// The whole row does `t`.
    fn click(mut self, w: usize, t: Target) -> Row {
        self.targets.push((0, w as u16, t));
        self
    }

    /// The row stands for `agents`, and for the children nested under each
    /// ([`Agent::nested`]: a card, a fold or a count that holds a parent holds
    /// its kids; their own rows under its card cover nothing).
    fn covering<'a>(mut self, agents: impl IntoIterator<Item = &'a Agent>) -> Row {
        let all = agents.into_iter().flat_map(|a| std::iter::once(a).chain(&a.nested));
        self.covers.extend(all.map(|a| (a.session.clone(), a.window_id.clone())));
        self
    }

    /// The row's text, styles dropped.
    pub fn text(&self) -> String {
        self.segs.iter().map(|s| s.text.as_str()).collect()
    }

    /// The target drawn at cell `x` (Strip.target).
    pub fn target_at(&self, x: u16) -> Option<&Target> {
        self.targets.iter().find(|(x0, x1, _)| (*x0..*x1).contains(&x)).map(|(_, _, t)| t)
    }
}

/// One whole screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    /// Exactly `height` rows.
    pub rows: Vec<Row>,
    /// The ladder step the frame settled on: 0..STEPS.len() an entry of
    /// [`STEPS`] (agents at full detail), STEPS.len() the agents compressed.
    pub step: u8,
    /// The agents section's own ladder step (0 = full detail).
    pub agents_step: u8,
    /// The panel's content rows (the selection hint, usage, the stale save;
    /// the key-table marks without a panel): empty without a [`Bar`].
    pub status: Range<usize>,
    /// The usage panel's rows, its two half-block pads included; empty when
    /// the frame is too short (or narrow) for one.
    pub card: Range<usize>,
    /// The rows the toast cards are drawn over (from the top, under the
    /// key-table marks and the selection hint; the rows beneath keep their
    /// place and what they stand for). Empty: none drawn.
    pub toast: Range<usize>,
    /// When the first toast on screen expires (epoch milliseconds, rounded
    /// up): the sidebar wakes then to draw the frame without it.
    pub toast_until: Option<i64>,
    /// The pause banner's rows ([`pause_rows`]): the very top. Empty: none.
    pub pause: Range<usize>,
    /// The rate-limit banner's rows ([`limit_rows`]): right under the pause
    /// banner (the top without one). Empty: no agent is rate-limited, or no
    /// room.
    pub limit: Range<usize>,
    /// The rows of each section, header included (empty: not drawn).
    pub needs: Range<usize>,
    /// The agents section: the PINNED block (when anything is pinned), then
    /// every shown space's header (its home), its agents, then its shells.
    pub agents: Range<usize>,
    /// The PINNED block's rows (its header and cards), inside `agents`;
    /// empty when nothing is pinned.
    pub pinned: Range<usize>,
    /// The dock, through the last row: its gap (when room), its `▄` cap,
    /// the spaces, the master, PARKED, its `▀` cap.
    pub dock: Range<usize>,
    /// The dock's spaces: one row per space (or the client's and the
    /// attention ones and `+K more`), or, short of rows, chips.
    pub spaces: Range<usize>,
    /// THE MASTER's row ([`master`]), inside `dock`: right above PARKED
    /// (compact and rail: above the space caps). Empty: no room.
    pub master: Range<usize>,
    /// The dock's PARKED line (the stash's count, the message or watcher
    /// problem on the right): the last row, or the one above the dock's
    /// bottom cap. Never the parked tabs themselves.
    pub parked: Range<usize>,
    /// The row the sidebar's message was drawn OVER (compact: the blank row
    /// above the dock, PARKED's, the dock's last), hiding what that row
    /// stands for until it expires; None where nothing was covered (Full
    /// writes the message into PARKED's own line). The click guard keeps
    /// that row's arrival times meanwhile (`sidebar::Landed`).
    pub said: Option<usize>,
    /// A spinner is on screen: the sidebar redraws it every
    /// [`crate::sidebar::SPIN_EVERY`] (and only then).
    pub spin: bool,
}

impl Frame {
    /// The target at 0-based cell (x, y), if any.
    pub fn target(&self, x: u16, y: u16) -> Option<&Target> {
        self.rows.get(y as usize).and_then(|r| r.target_at(x))
    }
}

/// What the layout needs besides the view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Opts {
    /// A transient message for the last row (Roster.say).
    pub msg: Option<String>,
    /// What the hidden tmux status line showed ([`Bar`]); the default (no
    /// client space) draws the classic header and no card.
    pub bar: Bar,
    /// The spinner frame ([`SPIN`] index; any number, taken modulo).
    pub spin: usize,
    /// The clock ages are shown against (epoch seconds); None: the view's
    /// snapshot time. The live sidebar passes the time of each frame.
    pub now: Option<f64>,
    /// Where the pause key's pause stands ([`super::pause`]): a banner at
    /// the very top. None: nothing at all.
    pub pause: Option<Phase>,
    /// The settled banner's void chip is armed: a first click on it asked
    /// "void?" ([`void_chip`]); the sidebar disarms it after
    /// [`crate::sidebar::VOID_ARM`] or once the phase changes.
    pub void_armed: bool,
    /// `paused.json` has `glow_dismissed_at` (the notch's ring dismissed):
    /// a settled banner says `glow off`, dim, on its second row. The banner
    /// itself stays either way.
    pub glow_off: bool,
    /// The parents whose children this sidebar shows (window ids: a click
    /// on a family chip, [`Target::Kids`]); every other family is folded
    /// into its parent's chip.
    pub kids_open: Vec<String>,
    /// The width mode ([`super::mode`]): anything but Full is drawn by
    /// [`compact`] instead of the ladder below.
    pub mode: Mode,
    /// The usage meters' bars are drawn as images ([`super::meter`]): their
    /// cells are left blank and each meter row says where they are.
    pub meter_img: bool,
}

/// The working spinner: braille, one cell, ten frames.
pub const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// A state's colour in the sidebar: CAT_HUE, working the steady blue.
pub fn cat_hue(c: Cat) -> Hue {
    match c {
        Cat::Failed => "red",
        Cat::NeedsInput => "yellow",
        Cat::Done => "green",
        Cat::Working => "blue",
        Cat::Paused => PAUSED_HUE,
        Cat::Idle => "overlay",
    }
}

/// `✕1 ◉2 ◐4 ⏸3`: nonzero only, each in its state colour.
fn count_segs(c: &Counts) -> Vec<Seg> {
    let mut v = Vec::new();
    for (i, (k, n)) in c.nonzero().into_iter().enumerate() {
        if i > 0 {
            v.push(seg(" ", "text"));
        }
        v.push(seg(format!("{}{n}", k.glyph()), cat_hue(k)));
    }
    v
}

/// A line of dim words on the canvas (`… 3 more`, `no agents running`).
fn dim_line(w: usize, text: &str) -> Row {
    Row::new(fit(w, vec![seg(text, LABEL)], vec![], None))
}

/// Dim text: `overlay2` everywhere text says something (on the mantle
/// canvas about 6:1, on any surface 4:1 or better); `overlay` only for the
/// faintest marks on the canvas, never on a surface, where it would not
/// read.
fn dim(on_surface: bool) -> Hue {
    if on_surface {
        "overlay2"
    } else {
        "overlay"
    }
}

/// The section labels' ink (NEEDS YOU, AGENTS, PARKED: bold,
/// uppercase) and the canvas's dim text.
pub(crate) const LABEL: Hue = "overlay2";

/// A section header: one blank row's worth of canvas around it is the
/// caller's (the gaps); ` LABEL` bold in [`LABEL`] at the first content
/// column, `right` ending at the last.
fn section_header(w: usize, label: &str, right: Vec<Seg>) -> Row {
    let mut right = right;
    if !right.is_empty() {
        right.push(seg(" ", "text"));
    }
    Row::new(fit(w, vec![bold(format!(" {label}"), LABEL)], right, None))
}

/// An agent's age at the frame's clock (`2m`), so a frame laid out between
/// snapshots (the spinner's) shows the true age.
fn age_of(a: &Agent, cx: Cx) -> String {
    crate::text::ago(a.since, cx.now)
}

/// Everything the row builders share: the width, the letter column, the
/// clock and the spinner frame.
#[derive(Debug, Clone, Copy)]
struct Cx<'a> {
    w: usize,
    b: Badge,
    now: f64,
    spin: usize,
    /// The space whose copy of the client's window is its own card (a
    /// window linked into two spaces is current in both: [`own`]); None:
    /// any copy.
    home: Option<&'a str>,
    /// The client's window: on a space's HOME, that space's header is "you".
    cur: Option<&'a str>,
    /// Shells are listed (`@spaces` on: [`ViewModel::shells`]).
    shells: bool,
    /// A pause is saved and settled or settling (the banner's stopping, safe
    /// or ready: `paused.json` lists targets), so prefix P resumes: a paused
    /// card says so.
    resumes: bool,
    /// The stale-agent sweep's threshold (seconds; 0: off): `@agent_stale_after`
    /// ([`Bar::stale_after`], else [`crate::view::STALE_AFTER_DEFAULT`]).
    stale_after: i64,
    /// Seconds without a prompt from Mack before a space folds as dormant
    /// and an idle agent into its space's idle line (0: off):
    /// `@space_fold_hours` ([`Bar::fold_after`], else
    /// [`crate::view::FOLD_AFTER_DEFAULT`]).
    fold_after: i64,
    /// The parents whose families are open ([`Opts::kids_open`]).
    open: &'a [String],
    /// How an OPEN family is drawn at this rung of the ladder ([`KidForm`]).
    kids: KidForm,
    /// The card drawn is a KEPT row ([`kept_block`]): its age slot says how
    /// long it has been kept, and an asking one its question.
    kept: KeptForm,
    /// A two-line card whose title does not fit its first row wraps it onto
    /// a row of its own ([`title_wrap`]). The full layout keeps it only on
    /// spare rows: at the step the frame takes without it ([`layout`]).
    wrap: bool,
    /// Set when a card drawn would wrap its title were [`Cx::wrap`] on (the
    /// unwrapped pass tells [`layout`] whether a wrapped one can differ).
    would_wrap: Option<&'a std::cell::Cell<bool>>,
}

/// What a card's KEPT form is ([`Cx::kept`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeptForm {
    /// Any card but a KEPT row.
    No,
    /// A KEPT row: `kept 2d` in its age slot.
    Kept,
    /// A KEPT row that ASKS ([`crate::view::Agent::kept_asking`]): the
    /// highlighted form, peach as a card back from a snooze ([`back_bg`]),
    /// its second line ` ? still need this?` (a one-line card: `still
    /// need?` beside its title), a click its question's menu
    /// ([`Target::Kept`]).
    Asking,
}

/// How an open family ([`Target::Kids`]) is drawn under its parent's card:
/// the ladder's rungs, roomiest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KidForm {
    /// Design A: one live row per child under a full card ([`kid_row`]).
    Rows,
    /// Design A under a ONE-LINE card too (the inbox's OPEN rows).
    Lines,
    /// Design B: the whole family on ONE row ([`kid_strip`]), under a full
    /// or a one-line card.
    Strip,
    /// Folded into the parent's chip, as a closed family always is.
    Fold,
}

impl Cx<'_> {
    /// The clock and thresholds [`crate::bands`]' rules read, as this frame has them.
    fn rules(self) -> BandOpts {
        BandOpts { now: self.now, fold_after: self.fold_after, stale_after: self.stale_after, shells: self.shells }
    }

    /// Ages are drawn (30 columns and up).
    fn ages(self) -> bool {
        self.w >= 30
    }

    /// Second lines are drawn (26 columns and up).
    fn seconds(self) -> bool {
        self.w >= 26
    }
}

// ---------------------------------------------------------------- the top

/// Whether there is a card at all (a client space, usage, a stale save or a
/// selection to show). Without one the frame has the classic title.
fn bar_shown(bar: &Bar) -> bool {
    bar.space.is_some() || !bar.usage.is_empty() || bar.stale.is_some() || bar.selecting.is_some()
}

/// The classic title (no client space): ` agents` / ` space`, the scope's
/// counts on the right; the title toggles the scope once that is a thing.
/// Text on the canvas, like the section headers.
fn title_row(view: &ViewModel, w: usize) -> Row {
    let (title, counts) = match view.scope.session {
        Some(_) => (" space", &view.scope.counts),
        None => (" agents", &view.counts),
    };
    let mut right = count_segs(counts);
    right.push(seg(" ", "text"));
    let mut row = Row::new(fit(w, vec![bold(title, "text")], right, None));
    let end = dwidth(title).min(w) as u16;
    if view.scope.toggles() && end > 1 {
        // (The inbox has no scope: the title flips the view there.)
        row.targets.push((1, end, if view.view == View::Inbox { Target::View } else { Target::Scope }));
    }
    row
}

/// Something a flowing line holds: a chip or pill, and what a click on it does.
#[derive(Debug, Clone)]
struct Item {
    segs: Vec<Seg>,
    target: Option<Target>,
}

fn item(segs: Vec<Seg>, target: Option<Target>) -> Item {
    Item { segs, target }
}

/// `items` left to right from column 1, one cell apart, over at most
/// `lines` rows of `w` cells (the last column kept free); an item wider
/// than a whole line is clipped. None when they do not fit.
fn place(items: &[Item], w: usize, lines: usize) -> Option<Vec<Row>> {
    let end = w.saturating_sub(1).max(1);
    type Line = (Vec<Seg>, Vec<(u16, u16, Target)>, usize);
    let fresh = || -> Line { (vec![seg(" ", "text")], Vec::new(), 1) };
    let mut out: Vec<Line> = vec![fresh()];
    for it in items {
        let cw = width(&it.segs);
        loop {
            let line = out.last_mut().expect("a line");
            let empty = line.2 == 1;
            let x0 = line.2 + usize::from(!empty);
            if x0 + cw <= end || empty {
                if !empty {
                    line.0.push(seg(" ", "text"));
                }
                let segs = clip_segs(it.segs.clone(), end.saturating_sub(x0));
                let x1 = x0 + width(&segs);
                if let Some(t) = it.target.clone().filter(|_| x1 > x0) {
                    line.1.push((x0 as u16, x1 as u16, t));
                }
                line.0.extend(segs);
                line.2 = x1;
                break;
            }
            if out.len() >= lines {
                return None;
            }
            out.push(fresh());
        }
    }
    let w = w.max(1);
    Some(out.into_iter().map(|(segs, targets, _)| Row { targets, ..Row::new(fit(w, clip_segs(segs, w), vec![], None)) }).collect())
}

/// `fixed` (never dropped) then `items`, in at most `lines` rows. When they
/// do not fit, items go (the last of `rank`, most important first, before
/// the others) and `more(k)` stands for the k gone. → (rows, items shown).
fn pack(fixed: &[Item], items: &[Item], rank: &[usize], w: usize, lines: usize, more: &dyn Fn(usize) -> Item) -> (Vec<Row>, usize) {
    if lines == 0 {
        return (Vec::new(), 0);
    }
    let mut shown = vec![true; items.len()];
    let mut drop = rank.iter().rev();
    loop {
        let gone = shown.iter().filter(|s| !**s).count();
        let mut seq: Vec<Item> = fixed.to_vec();
        seq.extend(items.iter().zip(&shown).filter(|(_, s)| **s).map(|(i, _)| i.clone()));
        if gone > 0 {
            seq.push(more(gone));
        }
        if let Some(rows) = place(&seq, w, lines) {
            return (rows, items.len() - gone);
        }
        match drop.next() {
            Some(&i) => shown[i] = false,
            None => {
                let mut rows = place(&seq, w, usize::MAX).unwrap_or_default();
                rows.truncate(lines);
                return (rows, 0);
            }
        }
    }
}

/// The key-table marks, solid chips: a red ` prefix ` while the client's key
/// table is `prefix` (and, dim on `surface1`, ` ? keys `: the next key that
/// lists every other, [`KEYS_HINTS`]); a peach ` ⌥W jump ` and `type a letter` while it is
/// `jump`. They sit as a tab on the usage panel's top pad, so arming a
/// table never changes the panel's height; a frame too short for the panel
/// gives them a row of their own. No space chip: the dock at the bottom
/// already marks the client's space.
/// `room`: the cells the marks may take (` ? keys ` only whole, never
/// clipped).
fn marks(bar: &Bar, room: usize) -> Vec<Seg> {
    if bar.prefix {
        let mut v = vec![block(" prefix ", "crust", "red")];
        let keys = on(" ? keys ", "sub", "surface1");
        if width(&v) + dwidth(&keys.text) <= room {
            v.push(keys);
        }
        v
    } else if bar.jump {
        let chip = if bar.jump2 { " ⌥W ; jump " } else { " ⌥W jump " };
        vec![block(chip, "crust", "peach"), on(" type a letter ", "peach", "surface1")]
    } else {
        Vec::new()
    }
}

/// prefix v's range selection is live: ` N selected ` on mauve and stash.sh's
/// real keys (tmux.conf.tmpl's `stash` table), as many as fit. j/k, not
/// h/l (both work): this list is vertical, and they walk it top to bottom
/// (stash.sh's `sel_order` is this sidebar's order).
/// Every key on one row when it fits; else two (2026-10-25: one narrow row
/// had to drop m move or x close), the second under the first's keys.
fn hint_rows(n: usize, w: usize) -> Vec<Row> {
    let chip = block(format!(" {n} selected "), "crust", "mauve");
    let cw = dwidth(&chip.text);
    let room = w.saturating_sub(2 + cw);
    let pick = |tiers: &[&'static str]| tiers.iter().copied().find(|k| dwidth(k) < room);
    let row = |lead: Seg, keys: &str| Row::new(fit(w, vec![seg(" ", "text"), lead, seg(format!(" {keys}"), "sub")], vec![], None));
    let one = ["j/k extend · ⏎ park · m move · x close · esc cancel", "j/k · ⏎ park · m move · x close · esc", "j/k ⏎ park m move x close esc"];
    if let Some(keys) = pick(&one) {
        return vec![row(chip, keys)];
    }
    let first = pick(&["j/k · ⏎ park · esc", "j/k ⏎ park esc", "j/k ⏎ esc"]).unwrap_or("");
    let second = pick(&["m move · x close", "m move x close"]);
    let mut rows = vec![row(chip, first)];
    rows.extend(second.map(|k| row(seg(" ".repeat(cw), "text"), k)));
    rows
}

/// A signed delta as the meter prints it: `+17%`, `−4%` (a real minus),
/// `±0%`. A pooled pace reads the same.
fn delta_text(u: &Usage) -> String {
    let Some(d) = u.delta else { return String::new() };
    let sign = match d.signum() {
        1 => "+",
        -1 => "−",
        _ => "±",
    };
    format!("{sign}{}%", d.unsigned_abs())
}

/// The pace bands (percentage points over the pace): green up to
/// `PACE_OK`, yellow up to `PACE_SLACK`, red beyond. The publisher's
/// (codexbar-usage-status.sh `color_for_pace_delta`), as UsageBar's and
/// CuaNotch's.
pub const PACE_OK: i32 = 5;
pub const PACE_SLACK: i32 = 15;
/// The level bands (percent used; its `@codexbar_warn_percent` /
/// `@codexbar_critical_percent` defaults).
pub const LEVEL_WARN: f64 = 80.0;
pub const LEVEL_CRITICAL: f64 = 95.0;

/// A usage window's colour: the status line's own (`@codex_<w>_color`),
/// which the publisher already decided from the level AND the pace
/// (`color_for_level_and_pace`, `pool_window_color`), so the sidebar,
/// the status line, UsageBar and CuaNotch never disagree. Without one,
/// the same rule here ([`level_pace_ink`]).
fn pace_ink(u: &Usage) -> Ink {
    u.color.unwrap_or_else(|| level_pace_ink(u))
}

/// The publisher's rule: the pace's band (by the used % when there is no
/// pace: green ≤ 49, yellow ≤ 79), the level's (red at critical or 100,
/// yellow at warn), the worse of the two, red when both are yellow or
/// worse; and red whatever the pool says when the active account is at its
/// cap or critical. Nothing known: dim.
fn level_pace_ink(u: &Usage) -> Ink {
    let pace = match (u.delta, u.used) {
        (Some(d), _) if d <= PACE_OK => 0,
        (Some(d), _) if d <= PACE_SLACK => 1,
        (Some(_), _) => 2,
        (None, Some(p)) if p < 50.0 => 0,
        (None, Some(p)) if p < 80.0 => 1,
        (None, Some(_)) => 2,
        (None, None) => return Ink::Pal("overlay2"),
    };
    let level = match u.used {
        Some(p) if p >= LEVEL_CRITICAL || p >= 100.0 => 2,
        Some(p) if p >= LEVEL_WARN => 1,
        _ => 0,
    };
    let blocked = u.members.iter().any(|m| m.active && (m.used >= m.cap || f64::from(m.used) >= LEVEL_CRITICAL));
    let rank = if blocked || (pace >= 1 && level >= 1) { 2 } else { pace.max(level) };
    Ink::Pal(["green", "yellow", "red"][rank])
}

/// Time until `at` as the meter's reset hint says it: `45m`, `3h`, `2d`.
fn until(at: i64, now: f64) -> Option<String> {
    let s = (at as f64 - now).floor();
    if s <= 0.0 {
        return None;
    }
    let s = s as i64;
    Some(match s {
        0..=3599 => format!("{}m", (s / 60).max(1)),
        3600..=172_799 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    })
}

/// One usage window as a meter: its label bold in its colour ([`pace_ink`]:
/// the status line's, level and pace), a progress bar (Textual's: `━` filled in that colour over
/// a `surface1` track, to the half cell: the fill ends on `╸` or the track
/// starts on `╺`) with a tick (`┃`, `text`) where the pace expects it,
/// the percent (bold), the signed delta in the pace's colour (so "fine" or
/// "over" reads before the number) and, when it fits, when the window
/// resets (`↻3h`, dim). The reset goes first, then the delta, when the bar
/// would be too short. Dim is `overlay2`: the meter sits on the usage panel.
#[cfg(test)]
fn meter_row(u: &Usage, w: usize, now: f64) -> Row {
    meter_row_as(u, w, now, false)
}

/// [`meter_row`]; with `img` its bar's cells are left blank and the row
/// says where they are ([`Row::meter`]): the sidebar draws the bar there as
/// an image, to the pixel ([`super::meter`]).
fn meter_row_as(u: &Usage, w: usize, now: f64, img: bool) -> Row {
    let hue = pace_ink(u);
    let label = clip(&sanitize(&u.label), 6);
    let pct = if u.idle {
        "idle".to_string()
    } else {
        u.used.map_or("--".to_string(), |v| format!("{v:.0}%"))
    };
    let delta = delta_text(u);
    let resets = u.resets.and_then(|r| until(r, now)).map(|r| format!("↻{r}"));
    let lw = dwidth(&label) + 2;
    let build = |with_delta: bool, with_reset: bool| -> Vec<Seg> {
        let mut r = vec![bold(format!(" {pct:>4}"), "text")];
        if with_delta && !delta.is_empty() {
            r.push(seg(format!(" {delta:>5}"), hue));
        }
        if let Some(rs) = resets.as_ref().filter(|_| with_reset) {
            r.push(seg(format!(" {rs:>4}"), "overlay2"));
        }
        r.push(seg(" ", "text"));
        r
    };
    let mut right = build(true, true);
    if w.saturating_sub(lw + width(&right)) < 21 {
        right = build(true, false);
    }
    if w.saturating_sub(lw + width(&right)) < 8 {
        right = build(false, false);
    }
    let bw = w.saturating_sub(lw + width(&right) + 1);
    let mut left = vec![seg(" ", "text"), bold(label, hue), seg(" ", "text")];
    if bw >= 3 && img {
        let meter = super::meter::MeterImg {
            x: width(&left) as u16,
            cells: bw as u16,
            used: u.used.map(super::meter::per_mille),
            expected: u.expected.map(super::meter::per_mille),
            hue,
        };
        left.push(seg(" ".repeat(bw), "text"));
        return Row { meter: Some(meter), ..Row::new(fit(w, left, right, None)) };
    }
    if bw >= 3 {
        // The fill and tick are clamped to the bar; the percent is not.
        let cells = |v: f64| ((v.clamp(0.0, 100.0) / 100.0) * bw as f64).round() as usize;
        // The fill in half cells: `full` whole ones, then a left half (`╸`)
        // when odd; on a whole cell the track's first cell is a right half
        // (`╺`), so fill and track always meet at a half-cell gap.
        let halves = u.used.map_or(0, |v| ((v.clamp(0.0, 100.0) / 100.0) * (2 * bw) as f64).round() as usize);
        let (full, half) = (halves / 2, halves % 2 == 1);
        let tick = u.expected.map(|e| cells(e).min(bw - 1));
        let mut runs: Vec<Seg> = Vec::new();
        for i in 0..bw {
            let (c, ink): (&str, Ink) = if Some(i) == tick {
                ("┃", Ink::Pal("text"))
            } else if i < full {
                ("━", hue)
            } else if i == full && half {
                ("╸", hue)
            } else if i == full && halves > 0 {
                ("╺", Ink::Pal("surface1"))
            } else {
                ("━", Ink::Pal("surface1"))
            };
            match runs.last_mut() {
                Some(r) if r.fg == ink => r.text.push_str(c),
                _ => runs.push(seg(c, ink)),
            }
        }
        left.extend(runs);
    }
    Row::new(fit(w, left, right, None))
}

/// OpenAI Codex's meters ([`crate::sidebar::status::oai_usage`]: `cx S`,
/// `cx W`), after Claude's in [`Bar::usage`].
fn is_codex(u: &Usage) -> bool {
    u.label.starts_with("cx ")
}

/// Usage in one line for a shorter frame: ` S 21%  W 60%  F 2%  cx S 12%
/// W 40%`. Claude's windows exactly as before Codex's came (all of them,
/// the line cut at the width like any row); Codex's after them (`cx` said
/// once, dim), each only whole: one that does not fit is left off, with the
/// one after it, never drawn cut.
fn usage_row(bar: &Bar, w: usize) -> Option<Row> {
    usage_line(&bar.usage.iter().collect::<Vec<_>>(), w)
}

/// [`usage_row`] of these windows (Codex's alone, too: none fitting, no row).
fn usage_line(us: &[&Usage], w: usize) -> Option<Row> {
    if us.is_empty() {
        return None;
    }
    let pct = |u: &Usage| if u.idle { "idle".into() } else { u.used.map_or("--".to_string(), |x| format!("{x:.0}%")) };
    let mut v = vec![seg(" ", "text")];
    let mut n = 0;
    for u in us.iter().filter(|u| !is_codex(u)) {
        if n > 0 {
            v.push(seg("  ", "text"));
        }
        v.push(bold(format!("{} ", clip(&sanitize(&u.label), 6)), pace_ink(u)));
        v.push(seg(pct(u), "text"));
        n += 1;
    }
    let mut said_cx = false;
    for u in us.iter().filter(|u| is_codex(u)) {
        let mut item = Vec::new();
        if n > 0 {
            item.push(seg("  ", "text"));
        }
        if !said_cx {
            item.push(seg("cx ", "overlay2"));
        }
        item.push(bold(format!("{} ", clip(&sanitize(&u.label[3..]), 6)), pace_ink(u)));
        item.push(seg(pct(u), "text"));
        if width(&v) + width(&item) > w {
            break;
        }
        said_cx = true;
        v.extend(item);
        n += 1;
    }
    (n > 0).then(|| Row::new(fit(w, v, vec![], None)))
}

/// The red stale-save chip of status-right (`@resurrect_stale`).
fn stale_row(bar: &Bar, w: usize) -> Option<Row> {
    let s = bar.stale.as_ref()?;
    Some(Row::new(fit(w, vec![seg(" ", "text"), block(" ! ", "crust", "red"), seg(format!(" {s}"), "red")], vec![], None)))
}

// ---------------------------------------------------------------- toasts

/// A toast's glyph, default title and colour: info `●` Info blue, ok `✓`
/// Done green, warn `▲` Warning peach, error `✕` Error red.
fn toast_look(k: Kind) -> (&'static str, &'static str, Hue) {
    match k {
        Kind::Info => ("●", "Info", "blue"),
        Kind::Ok => ("✓", "Done", "green"),
        Kind::Warn => ("▲", "Warning", "peach"),
        Kind::Error => ("✕", "Error", "red"),
    }
}

/// A toast card's fill: a raised surface of its own (no tint: the bars
/// carry the kind's colour).
const TOAST_BG: Hue = "surface0";

/// The fill of a toast with a click action: a solid block, its text in ink
/// picked to read on it ([`ink_on`]). The one solid surface at the top of
/// the frame, so it is seen without being read.
const ASK_BG: Hue = "mauve";

/// The bar down each side of a toast (OpenCode's `SplitBorder`).
const TOAST_BAR: &str = "┃";

/// At most this many toast cards at once (the newest), and body lines each.
const TOASTS_SHOWN: usize = 3;
const TOAST_LINES: usize = 3;

/// When a toast was posted, as its card says it (`10:02`, local time:
/// [`crate::text::clock_hm`], libc `localtime_r`); "" if the C library
/// says no.
fn posted_at(t: &Toast) -> String {
    crate::text::clock_hm(t.at_ms.div_euclid(1000))
}

/// One row of a toast card: `┃` in the kind's colour down each side of a
/// `surface0` fill (square, no corners), a cell of padding inside each bar.
fn toast_row(w: usize, hue: Hue, left: Vec<Seg>, right: Vec<Seg>) -> Row {
    let mut l = vec![seg(TOAST_BAR, hue), seg(" ", "text")];
    l.extend(left);
    let mut r = right;
    r.extend([seg(" ", "text"), seg(TOAST_BAR, hue)]);
    tile_row(w, Ink::Pal(TOAST_BG), l, r)
}

/// One toast as a card (OpenCode's): square `┃` bars in the kind's colour
/// on `surface0`, a canvas margin each side; the glyph and title (the `-T`
/// one, else the kind's) bold in its colour on the first row, the local
/// time it was posted right-aligned (dim; dropped when narrow); the text
/// word-wrapped under it into at most `lines` rows, `…` on the last when
/// more is left. Every row of it dismisses it here. One with a click action
/// is an [`ask_card`] instead.
///
/// ```text
///  ┃ ✓ Done                         10:42 ┃
///  ┃ parked Canvas Syllabus               ┃
/// ```
fn toast_card(t: &Toast, w: usize, lines: usize) -> Vec<Row> {
    if t.action.is_some() {
        return ask_card(t, w, lines);
    }
    let (glyph, default, hue) = toast_look(t.kind);
    let iw = inner(w);
    let room = iw.saturating_sub(4);
    let title = bold(format!("{glyph} {}", t.title.as_deref().unwrap_or(default)), hue);
    let at = posted_at(t);
    let right = if !at.is_empty() && dwidth(&title.text) + 1 + dwidth(&at) <= room { vec![seg(at, "overlay2")] } else { vec![] };
    let id = Target::Toast(t.id());
    let mut rows = vec![toast_row(w, hue, vec![title], right)];
    for l in wrap(&t.text, room, lines) {
        rows.push(toast_row(w, hue, vec![seg(l, "text")], vec![]));
    }
    rows.into_iter().map(|r| r.click(w, id.clone())).collect()
}

/// One row of an [`ask_card`]: a solid fill, two cells of padding each side.
fn ask_row(w: usize, left: Vec<Seg>, right: Vec<Seg>) -> Row {
    let mut l = vec![seg("  ", "text")];
    l.extend(left);
    let mut r = right;
    r.push(seg("  ", "text"));
    tile_row(w, Ink::Pal(ASK_BG), l, r)
}

/// A toast with a click action (`notify.sh -a`) as a solid card: the title
/// (ending in ` ›`) and time, then the text, all in one dark ink on
/// [`ASK_BG`], between half-row pads (dropped with the body cut to one line,
/// so the smallest card is as tall as a plain one). Every row of it runs the
/// action and dismisses it here.
fn ask_card(t: &Toast, w: usize, lines: usize) -> Vec<Row> {
    let bg = Ink::Pal(ASK_BG);
    let ink = ink_on(bg);
    let (glyph, default, _) = toast_look(t.kind);
    let room = inner(w).saturating_sub(4);
    let title = bold(format!("{glyph} {} ›", t.title.as_deref().unwrap_or(default)), ink);
    let at = posted_at(t);
    let right = if !at.is_empty() && dwidth(&title.text) + 1 + dwidth(&at) <= room { vec![seg(at, ink)] } else { vec![] };
    let mut rows = vec![ask_row(w, vec![title], right)];
    for l in wrap(&t.text, room, lines) {
        rows.push(ask_row(w, vec![seg(l, ink)], vec![]));
    }
    if lines > 1 {
        rows.insert(0, pad_row(w, bg, PAD_TOP));
        rows.push(pad_row(w, bg, PAD_BOTTOM));
    }
    let id = Target::Toast(t.id());
    rows.into_iter().map(|r| r.click(w, id.clone())).collect()
}

/// A card needs this many columns; narrower, a toast is a compact row.
const TOAST_CARD_W: usize = 16;

/// One toast in a single row, for a sidebar too small for a card: the
/// card's bars and fill, the glyph bold in the kind's colour and the text
/// (clipped). The row dismisses it.
fn toast_compact(t: &Toast, w: usize) -> Row {
    let (glyph, _, hue) = toast_look(t.kind);
    if t.action.is_some() {
        let ink = ink_on(Ink::Pal(ASK_BG));
        let left = vec![bold(format!("{glyph} {}", t.text), ink)];
        return tile_row(w, Ink::Pal(ASK_BG), left, vec![]).click(w, Target::Toast(t.id()));
    }
    let left = vec![bold(format!("{glyph} "), hue), seg(t.text.clone(), "text")];
    let row = if inner(w) >= 6 { toast_row(w, hue, left, vec![]) } else { tile_row(w, Ink::Pal(TOAST_BG), left, vec![]) };
    row.click(w, Target::Toast(t.id()))
}

/// The live toasts (at `now`) as stacked cards from the top of `h` rows of
/// a frame `w` wide, oldest on top, the newest [`TOASTS_SHOWN`] at most, a
/// blank canvas row between two cards and (room permitting) one under the
/// stack, in at most `h - 1` rows (the frame's last row stays): the oldest
/// go first, then body lines, when they do not fit. Too small for even one
/// card (under [`TOAST_CARD_W`] columns or 3 rows): the newest as a
/// compact row ([`toast_compact`]), down to 2 rows. → (rows, the earliest
/// deadline among them). The blank rows are no target: they belong to no
/// toast.
fn toast_stack(toasts: &[Toast], w: usize, h: usize, now: f64) -> (Vec<Row>, Option<i64>) {
    let mut live: Vec<&Toast> = toasts.iter().filter(|t| t.live(now)).collect();
    live.sort_by_key(|t| (t.at_ms, t.seq));
    let room = h.saturating_sub(1);
    let Some(&newest) = live.last() else { return (Vec::new(), None) };
    if room == 0 || w == 0 {
        return (Vec::new(), None);
    }
    let mut live = live.split_off(live.len().saturating_sub(TOASTS_SHOWN));
    if w >= TOAST_CARD_W {
        for lines in (1..=TOAST_LINES).rev() {
            while !live.is_empty() {
                let mut rows: Vec<Row> = Vec::new();
                for (k, t) in live.iter().enumerate() {
                    if k > 0 {
                        rows.push(Row::blank(w));
                    }
                    rows.extend(toast_card(t, w, lines));
                }
                if rows.len() <= room {
                    if rows.len() < room {
                        rows.push(Row::blank(w));
                    }
                    return (rows, live.iter().map(|t| until_ms(t)).min());
                }
                if live.len() == 1 {
                    break;
                }
                live.remove(0);
            }
        }
    }
    (vec![toast_compact(newest, w)], Some(until_ms(newest)))
}

/// `text` in lines of at most `width` cells, broken at spaces (a word
/// longer than a line is cut); at most `max` lines, the last ending in `…`
/// when text is left over.
fn wrap(text: &str, width: usize, max: usize) -> Vec<String> {
    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < words.len() {
        if lines.len() + 1 >= max.max(1) {
            // The last line: everything left, cut.
            let rest = words[i..].join(" ");
            lines.push(clip(&if cur.is_empty() { rest } else { format!("{cur} {rest}") }, width));
            return lines;
        }
        let next = if cur.is_empty() { words[i].to_string() } else { format!("{cur} {}", words[i]) };
        if dwidth(&next) <= width {
            cur = next;
            i += 1;
        } else if cur.is_empty() {
            lines.push(clip(words[i], width));
            i += 1;
        } else {
            lines.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// A toast's deadline as [`Frame::toast_until`] holds it.
fn until_ms(t: &Toast) -> i64 {
    (t.until() * 1000.0).ceil() as i64
}

/// The top of the frame ([`top_rows`]).
struct Top {
    rows: Vec<Row>,
    /// The content rows.
    status: Range<usize>,
    /// The panel's rows (empty: no panel).
    card: Range<usize>,
    /// How many of the top rows stay above any toast card: through the
    /// key-table marks and the selection hint, when shown (what a key press
    /// is waiting on is never covered).
    keep: usize,
}

/// The top of the frame. With a [`Bar`]: the usage panel, a tile with a
/// half-block pad above and below its content rows, the key-table marks a
/// tab on its top pad. It needs 16 rows and 20 columns; one meter per
/// window 30 rows (else usage in one line, from 12; the stale save from 12
/// too); the selection hint 6. Short of the panel, the marks get a row of
/// their own and the content sits on the canvas. Without a bar: the
/// classic title.
fn top_rows(view: &ViewModel, bar: &Bar, w: usize, h: usize, now: f64, meter_img: bool) -> Top {
    let mut top = Top { rows: Vec::new(), status: 0..0, card: 0..0, keep: 0 };
    if !bar_shown(bar) {
        top.rows.push(title_row(view, w));
        top.status = 1..1;
        return top;
    }
    let paneled = w >= 20 && h >= 16;
    let iw = if paneled { inner(w) } else { w };
    let mut content = Vec::new();
    // (On the panel's top pad from its third cell, else a row from the
    // second: [`pad_with`].)
    let marks = marks(bar, if paneled { iw.saturating_sub(2) } else { w.saturating_sub(1) });
    let hint = bar.selecting.filter(|_| h >= 6);
    if let Some(n) = hint {
        content.extend(hint_rows(n, iw));
    }
    if h >= 30 {
        // Claude's windows as meters; Codex's on one line under them (one
        // row, not two more meters).
        content.extend(bar.usage.iter().filter(|u| !is_codex(u)).map(|u| meter_row_as(u, iw, now, meter_img)));
        content.extend(usage_line(&bar.usage.iter().filter(|u| is_codex(u)).collect::<Vec<_>>(), iw));
    } else if h >= 12 {
        content.extend(usage_row(bar, iw));
    }
    if h >= 12 {
        content.extend(stale_row(bar, iw));
    }
    if content.is_empty() || !paneled {
        // No panel: the marks on a row of their own, first.
        top.keep = usize::from(!marks.is_empty()) + usize::from(hint.is_some());
        if !marks.is_empty() {
            top.rows.push(Row::new(fit(w, [vec![seg(" ", "text")], marks.clone()].concat(), vec![], None)));
        }
        top.rows.extend(content);
        top.status = 0..top.rows.len();
        return top;
    }
    top.keep = if hint.is_some() { 2 } else { usize::from(!marks.is_empty()) };
    let bg = Ink::Pal(PANEL);
    top.rows.push(pad_with(w, bg, PAD_TOP, marks));
    top.rows.extend(content.into_iter().map(|r| into_tile(r, w, bg)));
    top.rows.push(pad_row(w, bg, PAD_BOTTOM));
    let n = top.rows.len();
    top.status = 1..n - 1;
    top.card = 0..n;
    top
}

// ---------------------------------------------------------------- the rate-limit banner

/// How strongly the rate-limit banner takes its peach (one tint for the
/// whole strip, between the pause banner's moving and settled tints).
pub const LIMIT_TINT: u8 = 12;

/// How many rows the rate-limit banner may take in a frame `h` tall: two
/// from 16 rows (the pause banner's and the usage panel's threshold), one
/// from 8, none below (the pause banner, the sections and PARKED keep the
/// smallest frames). Two only when one row cannot say it all.
pub fn limit_lines(h: usize) -> usize {
    match h {
        16.. => 2,
        8.. => 1,
        _ => 0,
    }
}

/// What the rate-limit banner says about when, and the agent a click goes
/// to: the limited agents not lifted yet, by their EARLIEST believable reset
/// ([`Limit::reset_at`]): `resets Tue 1:00 AM` before it, `resetting` inside
/// agent-pause.py's grace ([`crate::model::LIMIT_GRACE`]), `reset passed ·
/// resume when ready` after it; with no believable reset among them (written
/// 0, garbled, absurdly far) `no reset time · resume when ready`; every one
/// lifted, `lifted · waiting for you`.
fn limit_when<'a>(limited: &[&'a Agent], now: f64) -> (String, &'a Agent) {
    let held: Vec<&Agent> = limited.iter().copied().filter(|a| !a.limit_lifted()).collect();
    let reset = |a: &Agent| a.limit.as_ref().and_then(|l| l.reset_at(now));
    if let Some((a, r)) = held.iter().filter_map(|a| Some((*a, reset(a)?))).min_by_key(|(_, r)| *r) {
        let says = match a.limit.as_ref().map(|l| l.stage(now)) {
            Some(Stage::Resets(_)) => format!("resets {}", crate::text::when(r, now)),
            Some(Stage::Resetting) => "resetting".to_string(),
            _ => "reset passed · resume when ready".to_string(),
        };
        return (says, a);
    }
    if let Some(a) = held.first().copied() {
        return ("no reset time · resume when ready".to_string(), a);
    }
    ("lifted · waiting for you".to_string(), limited[0])
}

/// The RATE-LIMIT banner (docs/agent-roster.md "Rate-limited agents"),
/// apart from the pause banner's cyan "all paused" glow: drawn only while
/// some agent is rate-limited ([`ViewModel::limited`], global in both
/// scopes), right under the pause banner. ONE peach tile ([`LIMIT_TINT`],
/// like the pause banner's), a heavy `▌` rail down it; the mark and
/// `rate-limited` bold in peach, the count bold, when it resets (the
/// earliest, [`limit_when`]) and Mack's auto-resume setting
/// (`@agent_limit_autoresume`) after it:
///
/// ```text
///  ▌ 󱎫 rate-limited · 2 · resets Tue 1:00 AM · auto ↻     (one row, when it fits)
///  ▌ 󱎫 rate-limited · 2                 auto ↻          (two rows at 34 columns)
///  ▌   resets Tue 1:00 AM
///  ▌ 󱎫 2 · resets Tue 1:00 AM                            (one row, narrow)
/// ```
///
/// One row when everything fits on it; else two where the frame allows
/// ([`limit_lines`]): the first sheds `rate-limited`, then the setting, the
/// second `resets`, then is clipped; else the one row sheds `· auto`, then
/// `rate-limited`, then `resets`, then the time. The COUNT is never cut. A
/// click goes to the agent the banner is about (the earliest reset; one
/// with no reset time).
fn limit_rows(view: &ViewModel, cx: Cx, lines: usize, auto: bool) -> Vec<Row> {
    let w = cx.w;
    let limited = view.limited();
    if lines == 0 || w == 0 || limited.is_empty() {
        return Vec::new();
    }
    let (when, first) = limit_when(&limited, cx.now);
    let bg = Ink::Mix(LIMIT_HUE, LIMIT_TINT);
    let dimc = dim(true);
    let rail = || seg(RAIL_HEAVY, LIMIT_HUE);
    let n = limited.len().to_string();
    let head = |word: bool| {
        let mut v = vec![rail(), seg(" ", "text"), bold(LIMIT_GLYPH, LIMIT_HUE), seg(" ", "text")];
        if word {
            v.extend([bold("rate-limited", LIMIT_HUE), seg(" · ", dimc)]);
        }
        v.push(bold(n.clone(), "text"));
        v
    };
    let auto_segs = || if auto { vec![seg("auto ", dimc), bold("↻", LIMIT_HUE)] } else { vec![seg("auto off", dimc)] };
    let short = when.strip_prefix("resets ").unwrap_or(&when).to_string();
    let go = Target::Go { win: first.window_id.clone(), session: first.session.clone() };
    let fits = |l: &[Seg]| width(l) < inner(w);
    let full = [head(true), vec![seg(format!(" · {when} · "), dimc)], auto_segs()].concat();
    let rows = if fits(&full) {
        vec![tile_row(w, bg, full, vec![])]
    } else if lines >= 2 {
        // The first row: the count whole, `rate-limited` and then the
        // setting giving way (a cell clear between the two sides).
        let right = || [auto_segs(), vec![seg(" ", "text")]].concat();
        let forms = [(head(true), right()), (head(false), right()), (head(false), vec![])];
        let last = forms.len() - 1;
        let (l1, r1) = forms
            .into_iter()
            .enumerate()
            .find(|(i, (l, r))| *i == last || width(l) + 1 + width(r) <= inner(w))
            .map(|(_, f)| f)
            .unwrap_or_default();
        let l2 = |t: &str| vec![rail(), seg("   ", "text"), seg(t.to_string(), "text")];
        let second = if fits(&l2(&when)) { l2(&when) } else { l2(&short) };
        vec![tile_row(w, bg, l1, r1), tile_row(w, bg, second, vec![])]
    } else {
        let forms = [
            [head(true), vec![seg(format!(" · {when}"), dimc)]].concat(),
            [head(false), vec![seg(format!(" · {when}"), dimc)]].concat(),
            [head(false), vec![seg(format!(" · {short}"), dimc)]].concat(),
            head(false),
        ];
        let pick = forms.iter().find(|f| fits(f)).unwrap_or(&forms[3]).clone();
        vec![tile_row(w, bg, pick, vec![])]
    };
    rows.into_iter().map(|r| r.click(w, go.clone())).collect()
}

// ---------------------------------------------------------------- the pause banner

/// How strongly a SETTLED pause banner (safe, ready) takes its cyan (one
/// tint for the whole banner, NEEDS YOU's first).
pub const PAUSE_TINT: u8 = 14;

/// The settled banner's accent (safe to close, ready to resume): electric
/// cyan, as CuaNotch glows once every paused agent has stopped. The paused
/// CARDS stay violet ([`PAUSED_HUE`]); only the "all stopped" signal is
/// cyan. (White before it; Mack: "solid white is no good".)
pub const SETTLED_HUE: &str = "cyan";

/// How strongly a MOVING pause banner (pausing, resuming) takes it: the
/// NEEDS YOU zebra's quieter tint, a step under [`PAUSE_TINT`].
pub const PAUSE_TINT_MOVING: u8 = 9;

/// A phase's colour, matching CuaNotch (Mack's ask): in progress (sending,
/// stopping, resuming: the spinner) the quieter `dimviolet`, as the notch
/// pulses violet while pausing; settled (safe to close, ready to resume)
/// [`SETTLED_HUE`] cyan, as the notch glows once every agent has stopped.
/// Never green: green means done. The two settled phases part by emphasis
/// ([`pause_rows`]): safe says `⏸ PAUSED` bold in cyan, ready puts its
/// count on a SOLID cyan chip, the one that asks for a press.
pub fn pause_hue(p: &Phase) -> Hue {
    if p.busy() { "dimviolet" } else { SETTLED_HUE }
}

/// A phase's banner background over the canvas: the paused violet at
/// [`PAUSE_TINT_MOVING`] while something moves, cyan at [`PAUSE_TINT`]
/// once settled.
pub fn pause_bg(p: &Phase) -> Ink {
    if p.busy() { Ink::Mix(PAUSED_HUE, PAUSE_TINT_MOVING) } else { Ink::Mix(SETTLED_HUE, PAUSE_TINT) }
}

/// How many rows the banner gets in a frame `h` tall: two (the second the
/// dim detail) from 16 rows, the usage panel's own threshold; one from 4;
/// none below. It is cut only after everything but the frame's last row:
/// the sections under it take the squeeze (the agents compress, NEEDS YOU
/// folds), never the banner.
pub fn pause_lines(h: usize) -> usize {
    match h {
        16.. => 2,
        4.. => 1,
        _ => 0,
    }
}

/// `n agent(s)`.
fn agents_n(n: usize) -> String {
    format!("{n} agent{}", if n == 1 { "" } else { "s" })
}

/// The pause banner (docs/agent-pause.md "In the sidebar"): ONE tile in
/// its phase's colour mixed over the canvas ([`pause_bg`], like a NEEDS YOU
/// card), a heavy `▌` rail in its phase's colour ([`pause_hue`]) down its
/// rows; the glyph (the
/// spinner while something moves) and the word bold in the colour, what it
/// means in `text` after it. The second row, when there is room and
/// something to say, is the detail under the word: who is still working
/// (`sub`, after a dim `still working`), else the agents' labels (dim),
/// clipped.
///
/// ```text
///  ▌ ⠹ PAUSING  sending 2 of 5          dim violet on 9% (a press in flight)
///  ▌ ⠹ PAUSING  3 of 5 stopped          dim violet on 9%
///  ▌   still working  Tmux Sidebar, …
///  ▌ ⏸ PAUSED  safe to close    [✕ void]  cyan on 14%, bold word; a click resumes
///  ▌   Tmux Sidebar, Island…    glow off  (glow off: the notch's ring dismissed)
///  ▌ [↻ 5 ready] Tmux Sidebar…  [✕ void]  cyan on 14%: a SOLID chip; a click resumes
///  ▌   prefix P or click to resume        (one row: ↻ 5 ready  prefix P · click)
///  ▌ ⠹ RESUMING  5 agents…              dim violet on 9%
/// ```
///
/// Safe and ready rows click through to [`Target::Resume`], but for the
/// `✕ void` chip at the first row's right end ([`void_row`]); the others
/// do nothing (a press is in flight, or agents are still stopping). Ready
/// always says how to resume (Mack asked for the prefix P hint), so at the
/// usual 34 columns the hint takes the second row and the labels the rest
/// of the first. Agents whose PAUSE tmux-mcp holds get up to
/// `held` rows of their own under it ([`held_rows`]), and leave the
/// `still working` row (gone when they are the only ones still working).
fn pause_rows(p: &Phase, cx: Cx, lines: usize, held: usize, settled: Settled) -> Vec<Row> {
    let w = cx.w;
    if lines == 0 || w == 0 {
        return Vec::new();
    }
    let hue = pause_hue(p);
    let bg = pause_bg(p);
    let spin = SPIN[cx.spin % SPIN.len()];
    let dimc = dim(true);
    let names = |l: &[String]| seg(l.join(", "), dimc);
    let rail = || seg(RAIL_HEAVY, hue);
    let armed = settled.armed;
    // `glow off` at the second row's right end, when the notch's ring was
    // dismissed, a cell clear of the labels cut before it (else just the
    // pad).
    let glow = |on: bool| if on { vec![seg(" ", "text"), seg(GLOW_OFF, dimc), seg(" ", "text")] } else { vec![seg(" ", "text")] };
    if let Phase::Ready { labels } = p {
        // The chip: the count in dark ink on solid cyan, "press me".
        let lead = vec![rail(), seg(" ", "text"), block(format!(" ↻ {} ready ", labels.len()), "crust", hue), seg(" ", "text")];
        let rows = if lines >= 2 {
            // The labels give way to the void chip (keeping a few while it
            // is quiet; an armed one takes what it needs).
            let need = width(&lead) + if armed { 0 } else { VOID_NAMES };
            let l1 = [lead, vec![names(labels)]].concat();
            // The hint whole beside `glow off`, else shorter, else no
            // `glow off`.
            let hint = |h: &str| vec![rail(), seg("   ", "text"), bold("prefix P", "text"), seg(h, dimc)];
            let fits = |l: &[Seg], r: &[Seg]| width(l) + 1 + width(r) <= inner(w);
            let (full, short) = (hint(" or click to resume"), hint(" · click"));
            let on = glow(settled.glow_off);
            let (l2, r2) = if !settled.glow_off || fits(&full, &on) {
                (full, on)
            } else if fits(&short, &on) {
                (short, on)
            } else {
                (full, glow(false))
            };
            vec![void_row(w, bg, l1, need, armed), tile_row(w, bg, l2, r2)]
        } else {
            // One row: `· click` goes when no form of the chip fits
            // beside it.
            let full = [lead.clone(), vec![bold("prefix P", "text"), seg(" · click", dimc)]].concat();
            let l1 = if void_fits(armed, w, width(&full)) { full } else { [lead, vec![bold("prefix P", "text")]].concat() };
            let need = width(&l1);
            vec![void_row(w, bg, l1, need, armed)]
        };
        return rows.into_iter().map(|r| r.click(w, Target::Resume)).collect();
    }
    let (word, rest, detail): (String, String, Vec<Seg>) = match p {
        Phase::Sending { done, n, labels, .. } => (format!("{spin} PAUSING"), format!("sending {done} of {n}"), vec![names(labels)]),
        Phase::Resuming { n, labels } => (format!("{spin} RESUMING"), format!("{}…", agents_n(*n)), vec![names(labels)]),
        // (Only the held still working: their own rows say who, and why.)
        Phase::Stopping { stopped, n, working, .. } if working.is_empty() => (format!("{spin} PAUSING"), format!("{stopped} of {n} stopped"), vec![]),
        Phase::Stopping { stopped, n, working, .. } => (
            format!("{spin} PAUSING"),
            format!("{stopped} of {n} stopped"),
            vec![seg("still working  ", dimc), seg(working.join(", "), "sub")],
        ),
        Phase::Safe { labels } => (format!("{PAUSED_GLYPH} PAUSED"), "safe to close".into(), vec![names(labels)]),
        Phase::Ready { .. } => unreachable!("handled above"),
    };
    let safe = matches!(p, Phase::Safe { .. });
    let mut left = vec![rail(), seg(" ", "text"), bold(word, hue)];
    // Armed, the chip asks its question where `safe to close` was.
    if !(safe && armed) {
        left.push(seg(format!("  {rest}"), "text"));
    }
    let mut rows = vec![if safe {
        let need = width(&left);
        void_row(w, bg, left, need, armed)
    } else {
        tile_row(w, bg, left, vec![])
    }];
    let says = detail.iter().any(|s| !s.text.trim().is_empty());
    if lines >= 2 && says {
        let mut l2 = vec![rail(), seg("   ", "text")];
        l2.extend(detail);
        rows.push(tile_row(w, bg, l2, glow(safe && settled.glow_off)));
    }
    let busy = p.busy();
    let mut rows: Vec<Row> = rows
        .into_iter()
        .map(|r| {
            let r = Row { anim: busy, ..r };
            if p.clickable() {
                r.click(w, Target::Resume)
            } else {
                r
            }
        })
        .collect();
    rows.extend(held_rows(p.held(), w, bg, held));
    rows
}

/// What a settled banner shows besides its phase ([`Opts::void_armed`],
/// [`Opts::glow_off`]).
#[derive(Debug, Clone, Copy, Default)]
struct Settled {
    armed: bool,
    glow_off: bool,
}

/// What a settled banner's second row says at its right end once the
/// notch's "all paused" ring was dismissed (`glow_dismissed_at`).
pub const GLOW_OFF: &str = "glow off";

/// The void chip's forms, longest first ([`void_chip`]): quiet, and armed
/// by a first click.
pub const VOID_QUIET: [&str; 2] = [" ✕ void ", " ✕ "];
pub const VOID_ASKS: [&str; 3] = [" ✕ void? click again ", " ✕ void? ", " void? "];

/// The armed chip's colour: the sidebar's red (a failure, the deny cap),
/// because a second click forgets the paused set.
pub const VOID_HUE: Hue = "red";

/// How many cells of ready's labels a QUIET void chip leaves before it
/// shrinks to ` ✕ ` (an armed one takes what it needs).
const VOID_NAMES: usize = 10;

/// The void chip (docs/agent-pause.md "Dismiss and void"), square like a
/// key-cap: quiet, ` ✕ void ` in dim ink on the banner's cyan a step up
/// (` ✕ ` short of room, as at Mack's usual 34 columns); armed by a first
/// click, ` ✕ void? click again ` bold dark ink on solid [`VOID_HUE`]
/// (` ✕ void? `, ` void? ` short of room). The longest form that fits
/// `room` cells, else the shortest.
fn void_chip(armed: bool, room: usize, bg: Ink) -> Seg {
    let forms: &[&str] = if armed { &VOID_ASKS } else { &VOID_QUIET };
    let text = forms.iter().find(|f| dwidth(f) <= room).or(forms.last()).copied().unwrap_or_default();
    if armed {
        block(text, ink_on(Ink::Pal(VOID_HUE)), VOID_HUE)
    } else {
        on(text, dim(true), over(Ink::Pal(SETTLED_HUE), CAP_TINT, bg))
    }
}

/// The cells a void chip may take beside `need` cells of a first row: the
/// tile's width less a gap before the chip and the pad after it.
fn void_room(w: usize, need: usize) -> usize {
    inner(w).saturating_sub(need + 2)
}

/// Some form of the chip fits beside `need` cells.
fn void_fits(armed: bool, w: usize, need: usize) -> bool {
    let forms: &[&str] = if armed { &VOID_ASKS } else { &VOID_QUIET };
    forms.iter().any(|f| dwidth(f) <= void_room(w, need))
}

/// A settled banner's first row: `left`, and the void chip at its right
/// end ([`void_chip`], as long as `need` cells of `left` leave room;
/// anything of `left` past them is cut first), a pad after it. The chip's
/// cells are [`Target::Void`] ([`Target::VoidArmed`] once armed), ahead of
/// the row's resume.
fn void_row(w: usize, bg: Ink, left: Vec<Seg>, need: usize, armed: bool) -> Row {
    let chip = void_chip(armed, void_room(w, need), bg);
    let cw = dwidth(&chip.text);
    let mut row = tile_row(w, bg, left, vec![chip, seg(" ", "text")]);
    // (A chip wider than the tile is drawn cut ([`fit`]): the span is kept
    // to the cells drawn.)
    let drawn = (cw + 1).min(inner(w));
    let x0 = margin(w) + inner(w) - drawn;
    let x1 = x0 + cw.min(drawn);
    if x0 < x1 {
        row.targets.insert(0, (x0 as u16, x1 as u16, if armed { Target::VoidArmed } else { Target::Void }));
    }
    row
}

/// A held row's accent ([`held_rows`]): `yellow`, the sidebar's "needs
/// you" colour (`◉ asks`, NEEDS YOU), because the row asks Mack to act
/// (leave copy mode, close a dialog, …).
/// Never `peach` (⌥W's armed caps), never green.
pub const HELD_HUE: Hue = "yellow";

/// A held row's glyph: a pencil, the PAUSE waiting to be typed into the
/// agent's prompt box.
pub const HELD_GLYPH: &str = "✎";

/// At most this many held rows under the banner; past it the last says
/// how many more.
pub const HELD_MAX: usize = 3;

/// How many held rows a frame `h` tall gives the banner: up to
/// [`HELD_MAX`] where it has its two rows, one from 10 rows tall (the
/// banner's one row and the sections keep room), none below.
pub fn held_lines(h: usize) -> usize {
    match h {
        16.. => HELD_MAX,
        10.. => 1,
        _ => 0,
    }
}

/// A held row's longer form, before what it asks.
const HELD_WAIT: &str = "waiting: ";

/// What a held row asks when tmux-mcp gave no reason.
pub const HELD_LOOK: &str = "look at its tab";

/// What a held row says after its title, and whether it is an action:
/// what to do about tmux-mcp's reason ([`super::pause::ask`]: `leave copy
/// mode`, `close its dialog`, …), else the reason itself (not an action:
/// `sub`), else [`HELD_LOOK`].
fn held_ask(h: &Held) -> (String, bool) {
    match super::pause::ask(&h.why) {
        Some(a) => (a.to_string(), true),
        None if !h.why.is_empty() => (h.why.clone(), false),
        None => (HELD_LOOK.to_string(), true),
    }
}

/// The banner's HELD rows (`pause::Held`: the PAUSE tmux-mcp holds because
/// it cannot read that agent's prompt box, so it works on), under its own
/// rows, on its tint: one per agent, at most `room` (the last says `+N
/// more` when they do not fit). The banner's violet tile carries them, but
/// the rail and the `✎` are [`HELD_HUE`]: the one thing on the banner Mack
/// has to do. A click jumps to that agent's tab ([`Target::Held`], as its
/// card's; `+N more` to the first not listed).
///
/// ```text
///  ▌ ⠹ PAUSING  1 of 2 stopped           dim violet on 9%
///  ▌ ✎ P0a  waiting: leave copy mode          yellow rail and ✎
///  ▌ ✎ [k] leave copy mode                    a long title: its letter
/// ```
fn held_rows(held: &[Held], w: usize, bg: Ink, room: usize) -> Vec<Row> {
    if room == 0 || held.is_empty() {
        return Vec::new();
    }
    let shown = if held.len() <= room { held.len() } else { room - 1 };
    let mut rows: Vec<Row> = held[..shown].iter().map(|h| held_row(h, w, bg)).collect();
    if let Some(first) = held.get(shown) {
        let k = held.len() - shown;
        let who = if shown == 0 { format!("{k} agents waiting") } else { format!("+{k} more") };
        let l = vec![seg(RAIL_HEAVY, HELD_HUE), seg(" ", "text"), bold(HELD_GLYPH, HELD_HUE), seg(" ", "text"), bold(who, "text"), seg("  look at their tabs", dim(true))];
        rows.push(held_click(tile_row(w, bg, l, vec![seg(" ", "text")]), w, first));
    }
    rows
}

/// A held row clicks through to its agent's window, when the snapshot
/// placed it.
fn held_click(row: Row, w: usize, h: &Held) -> Row {
    if h.session.is_empty() || h.window_id.is_empty() {
        return row;
    }
    row.click(w, Target::Held { win: h.window_id.clone(), session: h.session.clone() })
}

/// One held agent's row ([`held_rows`]): `✎ <title>  waiting: <ask>`
/// ([`held_ask`]); short of room the `waiting:` goes, then the title gives
/// way to the agent's letter (its key-cap, as on its card), then the title
/// is cut.
fn held_row(h: &Held, w: usize, bg: Ink) -> Row {
    let dimc = dim(true);
    // The rail, a pad, the glyph, a pad; a pad at the right.
    let room = inner(w).saturating_sub(5);
    let tw = dwidth(&h.label);
    let (said, act) = held_ask(h);
    let ask = || seg(said.clone(), if act { "text" } else { "sub" });
    let title = |n: usize| bold(clip(&h.label, n), "text");
    let need = |extra: &str| dwidth(extra) + 2 + dwidth(&said);
    // The title whole, or at least `min` cells of it, beside `extra`.
    let fits = |extra: &str, min: usize| {
        let left = room.saturating_sub(need(extra));
        (room >= need(extra) && (tw <= left || left >= min)).then_some(left.min(tw))
    };
    let body = if let Some(n) = fits(HELD_WAIT, 10) {
        vec![title(n), seg("  ", "text"), seg(HELD_WAIT, dimc), ask()]
    } else if let Some(n) = fits("", 8) {
        vec![title(n), seg("  ", "text"), ask()]
    } else if let Some(c) = h.letter.filter(|_| room >= BADGE_W + 1 + dwidth(&said)) {
        vec![block(c.cap(), "text", over(Ink::Pal(HELD_HUE), CAP_TINT, bg)), seg(" ", "text"), ask()]
    } else {
        // What it asks whole, beside a few cells of title; one too long
        // for that (a reason, not an action) is cut by the row instead.
        let left = room.saturating_sub(need(""));
        let n = tw.min(if left >= 4 { left } else { 8.min(room) }).max(1);
        vec![title(n), seg("  ", "text"), ask()]
    };
    let mut l = vec![seg(RAIL_HEAVY, HELD_HUE), seg(" ", "text"), bold(HELD_GLYPH, HELD_HUE), seg(" ", "text")];
    l.extend(body);
    held_click(tile_row(w, bg, l, vec![seg(" ", "text")]), w, h)
}

// ---------------------------------------------------------------- shells

/// A shell row's prompt (green, bold): what says "a terminal", not an
/// agent, at a glance.
pub const PROMPT: &str = "❯ ";

/// A space's SHELLS as its group lists them ([`crate::bands::shells_of`]).
fn shells_of(sp: &Space, on: bool) -> Vec<&Agent> {
    crate::bands::shells_of(sp, on)
}

/// A shell row's sunken strip ([`palette::UI`]'s `term`, between the canvas
/// and `crust`).
const TERM_BG: Hue = "term";

/// A shell as its prompt line says it: (the running command, None at a
/// shell prompt; its cwd, `~` for $HOME).
fn shell_parts(s: &Agent) -> (Option<String>, String) {
    let name = s.name.trim().trim_start_matches('-');
    let prompt = name.is_empty() || matches!(name, "zsh" | "bash" | "sh" | "fish");
    let dir = sanitize(&crate::view::tilde(&s.path));
    let dir = if dir.is_empty() { sanitize(&s.shell) } else { dir };
    ((!prompt).then(|| sanitize(&s.shell)), dir)
}

/// A path in at most `room` cells, cut from the LEFT at a folder boundary
/// (`…/tmux/agent-ui`, as a prompt truncates it): a path's end is the part
/// that says where. A last folder too long on its own is cut mid-name.
fn clip_left(text: &str, room: usize) -> String {
    if dwidth(text) <= room {
        return text.to_string();
    }
    let parts: Vec<&str> = text.split('/').collect();
    for k in (1..parts.len()).rev() {
        let t = format!("…/{}", parts[parts.len() - k..].join("/"));
        if dwidth(&t) <= room {
            return t;
        }
    }
    if room == 0 {
        return String::new();
    }
    // Whole clusters (2026-10-22: by char, a VS16 could end up after the
    // `…` without its base, two cells wide).
    let mut tail: Vec<String> = Vec::new();
    let mut used = 1;
    for (t, cw) in clusters(text).into_iter().rev() {
        if used + cw > room {
            break;
        }
        used += cw;
        tail.push(t);
    }
    format!("…{}", tail.into_iter().rev().collect::<String>())
}

/// One of a space's shells as ONE row in its group, after its agents, drawn
/// as a TERMINAL LINE: a sunken strip ([`TERM_BG`], darker than the canvas,
/// where the agent cards are raised tiles; one colour for the row), on the
/// card grid (c1 the rail, c3-c5 the key-cap, c7 the prompt). The key-cap
/// is EXACTLY an agent's (a quiet cap drawn as over the zebra's first
/// shade, `tile`; solid for the client's own; inverted while ⌥W is armed),
/// so its letter is as easy to spot. Then a green [`PROMPT`] and what the
/// prompt line would say: at a shell prompt its cwd (`~` for $HOME, cut
/// from the left at a folder: `…/tmux/agent-ui`) in `sub`; running a
/// command, the command bold `text` and the folder dim after it. The
/// client's own shell is lifted like its own agent card (`tile_me`, a
/// lavender rail, a full lavender cell down its right edge, the path
/// `text`); prefix v's selection makes the whole row solid mauve with
/// crust ink ([`sel_row`]). A shell BACK from a snooze ([`Agent::back`])
/// wears the peach alarm ([`BACK_GLYPH`]) where the prompt (or a harness's
/// glyph) goes, and its label (the cwd, or the command) in peach
/// ([`BACK_HUE`]): "this came back", without a word of its own; its whole
/// strip is peach ([`back_bg`]) instead of `term`, as a back card is. A click
/// goes to the shell.
fn shell_row(s: &Agent, cx: Cx, space: Ink) -> Row {
    shell_row_with(s, cx, space, None)
}

/// [`shell_row`] with `tag` (the inbox's space tag) at its right end, before
/// the pad; the label gets what is left.
fn shell_row_with(s: &Agent, cx: Cx, space: Ink, tag: Option<Vec<Seg>>) -> Row {
    let w = cx.w;
    let mine = own(s, cx);
    let back = marked(s) && !mine;
    let bg = if s.selected {
        Ink::Pal(SEL_BG)
    } else if mine {
        Ink::Pal(MINE_BG)
    } else if back {
        back_bg()
    } else {
        Ink::Pal(TERM_BG)
    };
    let rail = if s.selected {
        seg(" ", "text")
    } else if mine {
        seg(RAIL, "lavender")
    } else {
        seg(" ", "text")
    };
    let mut left = vec![rail, seg(" ", "text")];
    if cx.b.on {
        left.extend([cx.b.seg(s, space, Ink::Pal(TONES.0), mine), seg(" ", "text")]);
    }
    // A shell running a hookless agent (⌘E's launcher sets its
    // `@agent_harness`) with a logo (cursor-agent; not aider, whose id is
    // OTHER): that harness's one-cell glyph in its colour where the prompt
    // goes; any other shell the prompt. Back from a snooze, the alarm over
    // either. (The client's own shell keeps its own look: the hook clears
    // the mark on landing anyway.)
    if back {
        left.push(bold(format!("{BACK_GLYPH} "), BACK_HUE));
    } else if s.harness != crate::model::Harness::OTHER {
        left.push(seg(format!("{} ", s.harness.glyph()), s.harness.hue()));
    } else {
        left.push(bold(PROMPT, "green"));
    }
    // (Being parked, closed, ...: the spinner and the verb, before its tag.)
    let doing = busy_word(s, cx);
    let mut right = Vec::new();
    if let Some(b) = &doing {
        // (The glyph alone where the words would leave no label.)
        let full = format!("{} {}", b.glyph, b.word);
        let roomy = inner(w) >= width(&left) + dwidth(&full) + 2 + DOING_MIN;
        right.push(bold(if roomy { full } else { b.glyph.to_string() }, b.hue));
        right.extend(tag.is_some().then(|| seg(" ", "text")));
    }
    right.extend(tag.unwrap_or_default());
    right.push(seg(" ", "text"));
    if mine && cx.seconds() {
        right.push(seg(MINE, MINE_HUE));
    }
    let dimc = if mine { MINE_DIM } else { dim(true) };
    let room = inner(w).saturating_sub(width(&left) + width(&right));
    let (cmd, dir) = shell_parts(s);
    match cmd {
        Some(c) => {
            let c = clip(&c, room);
            let rest = room.saturating_sub(dwidth(&c) + 2);
            let folder = dir.rsplit('/').next().unwrap_or(&dir).to_string();
            left.push(bold(c, if back { BACK_HUE } else { "text" }));
            if rest >= 4 {
                left.push(seg(format!("  {}", clip(&folder, rest)), dimc));
            }
        }
        None => left.push(seg(clip_left(&dir, room), if back { BACK_HUE } else if mine { "text" } else { "sub" })),
    }
    let mut row = tile_row(w, bg, left, right).click(w, Target::Shell { win: s.window_id.clone(), session: s.session.clone() });
    row.anim = doing.is_some();
    if s.selected {
        sel_row(row)
    } else {
        row
    }
}

/// A space's shells in ONE row, for the steps that fold (the idle agents
/// fold into one line then too): the shell rows' strip, from the card
/// grid's cap column each shell its key-cap (as on its row) and its label
/// (the command it runs, else its folder), two cells apart, `+K` (dim) for
/// those that do not fit; without letters, the green prompt before each
/// label. Each shell's cells click through to it. A shell in prefix v's
/// selection is a solid mauve pill, crust ink ([`SEL_BG`]); one back from
/// a snooze its label in peach ([`BACK_HUE`]), the alarm for the prompt,
/// the pill on the peach tint ([`back_bg`]).
fn shells_line(shells: &[&Agent], cx: Cx, space: Ink) -> Row {
    shells_line_by(shells, cx, &|_| space)
}

/// [`shells_line`] with each shell's key-cap in its own space's colour
/// (`ink`): the inbox's one strip of every space's shells.
fn shells_line_by(shells: &[&Agent], cx: Cx, ink: &dyn Fn(&Agent) -> Ink) -> Row {
    let w = cx.w;
    let m = margin(w);
    let end = inner(w).saturating_sub(1);
    let mut segs: Vec<Seg> = vec![seg("  ", "text")];
    let mut targets = Vec::new();
    let mut x = 2;
    for (k, s) in shells.iter().enumerate() {
        let mut pill = Vec::new();
        if cx.b.on {
            pill.extend([cx.b.seg(s, ink(s), Ink::Pal(TONES.0), own(s, cx)), seg(" ", "text")]);
        } else if marked(s) && !own(s, cx) {
            pill.push(bold(format!("{BACK_GLYPH} "), BACK_HUE));
        } else {
            pill.push(bold(PROMPT, "green"));
        }
        let ink = if own(s, cx) { "text" } else if marked(s) { BACK_HUE } else { "sub" };
        pill.push(match busy_word(s, cx) {
            // (The verb in its label's place.)
            Some(b) => bold(format!("{} {}", b.glyph, b.word), b.hue),
            None => seg(clip(&sanitize(&s.shell), 14), ink),
        });
        if s.selected {
            for p in &mut pill {
                (p.fg, p.bg) = (Ink::Pal(SEL_INK), Some(Ink::Pal(SEL_BG)));
            }
        } else if marked(s) && !own(s, cx) {
            // (The key-cap keeps its own ground: only the bare cells tint.)
            for p in pill.iter_mut().filter(|p| p.bg.is_none()) {
                p.bg = Some(back_bg());
            }
        }
        let gap = usize::from(k > 0) * 2;
        let left = shells.len() - k - 1;
        let more = if left > 0 { dwidth(&format!("  +{left}")) } else { 0 };
        if x + gap + width(&pill) + more > end {
            let rest = format!("{}+{}", if k > 0 { "  " } else { "" }, shells.len() - k);
            segs.push(seg(rest, dim(true)));
            break;
        }
        if gap > 0 {
            segs.push(seg("  ", "text"));
        }
        let x0 = m + x + gap;
        x += gap + width(&pill);
        segs.extend(pill);
        targets.push((x0 as u16, (m + x) as u16, Target::Shell { win: s.window_id.clone(), session: s.session.clone() }));
    }
    let anim = shells.iter().any(|s| busy_word(s, cx).is_some());
    Row { targets, anim, ..tile_row(w, Ink::Pal(TERM_BG), segs, vec![]) }
}

// ---------------------------------------------------------------- agents

/// The agents' LETTER column: each agent row and NEEDS YOU card shows its
/// lifetime letter ([`crate::menu::letters`], the same `@agent_key` the
/// agents menu and UB's ⌥W table go by) as a key-cap ([`Badge::seg`]).
/// Agents without a letter (past 26, the client's plain window) leave it
/// blank so titles stay aligned; with no letter anywhere the column is not
/// drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Badge {
    on: bool,
    loud: bool,
}

/// A key-cap's cells (` a `).
const BADGE_W: usize = 3;

/// How strongly a quiet key-cap takes its space's colour over its card.
pub const CAP_TINT: u8 = 22;

/// The state rail down a card's left edge (U+258E, a quarter block), and
/// the heavier one of a NEEDS YOU card and the stash selection (U+258C).
const RAIL: &str = "▎";
const RAIL_HEAVY: &str = "▌";

/// The client's own card ("you are here", at a glance): its surface,
/// lavender at 30% over the canvas (`tile_me`, well off both zebra shades,
/// the stash selection, the NEEDS YOU tints; every space's band kept apart
/// from it), its dim text (`sub`: `overlay2` is about 3:1 there), and a
/// full lavender cell down its right edge, both rows ([`MINE`]).
pub const MINE_BG: Hue = "tile_me";
const MINE_DIM: Hue = "sub";
const MINE: &str = "█";
const MINE_HUE: Hue = "lavender";

/// prefix v's range selection (`@stash_sel`): the WHOLE card goes solid
/// `mauve` with `crust` ink, exactly the tab bar's selected tab (tmux.conf's
/// `#cba6f7` background, `#11111b` text), so the sidebar and the tabs say
/// "these are selected" in one colour. Dark ink on the light fill, not a
/// tint with bright text: crust on mauve is about 9:1, and a solid fill is
/// the one look no other card has (every other surface is dark). Dim text
/// keeps a step down ([`SEL_SOFT`]% crust over mauve, about 4.8:1); a
/// key-cap or chip inverts (its text in mauve on crust). [`sel_row`].
const SEL_BG: Hue = "mauve";
const SEL_INK: Hue = "crust";
const SEL_SOFT: u8 = 70;

/// `row` (a selected window's card row, a tile) as [`SEL_BG`] through: the
/// row's colour mauve; every text in [`SEL_INK`] (dim text the softer
/// [`SEL_SOFT`] ink; bold kept); a chip's or key-cap's own fill inverted to
/// crust with its text mauve, a blank one dropped into the card; the
/// canvas margins left alone. One colour per card, both rows.
fn sel_row(mut row: Row) -> Row {
    let soft = over(Ink::Pal(SEL_INK), SEL_SOFT, Ink::Pal(SEL_BG));
    let dim = |ink: Ink| match ink {
        Ink::Pal(h) => matches!(h, "overlay" | "overlay0" | "overlay1" | "overlay2" | "sub" | "surface0" | "surface1" | "surface2"),
        Ink::Mix(..) | Ink::Tint(..) => true,
        _ => false,
    };
    row.bg = Some(Ink::Pal(SEL_BG));
    for s in &mut row.segs {
        match s.bg {
            Some(Ink::Canvas) => {}
            Some(_) if s.text.trim().is_empty() => s.bg = None,
            Some(_) => (s.fg, s.bg) = (Ink::Pal(SEL_BG), Some(Ink::Pal(SEL_INK))),
            None => s.fg = if dim(s.fg) { soft } else { Ink::Pal(SEL_INK) },
        }
    }
    row
}

/// What the jump table (⌥W) turns every key-cap into: INVERTED, a bold
/// peach letter (its ` ⌥W jump ` mark's colour) on `crust`, darker than
/// any surface. No calm cap can look like it: a quiet cap's tint sits over
/// its card (never as dark as crust) and a solid one is its space's colour
/// with dark ink (never a peach letter), whatever the space's colour, the
/// colourless default peach included. (The client's working cap blinks to
/// `crust` too, [`blink_cap`], but with a blue letter.)
const ARMED: (Hue, Hue) = ("peach", "crust");

impl Badge {
    #[cfg(test)]
    const OFF: Badge = Badge { on: false, loud: false };

    fn of(view: &ViewModel, bar: &Bar) -> Badge {
        let shells = view.spaces.iter().flat_map(|s| s.plain.iter());
        let on = view.agents().chain(&view.pinned).chain(shells).chain(view.needs.iter().map(|n| &n.agent)).any(|a| a.letter.is_some());
        Badge { on, loud: bar.jump }
    }

    /// The cells before a title: the rail, a pad, the key-cap and a pad; or
    /// the rail and a pad.
    fn lead(self) -> usize {
        if self.on {
            BADGE_W + 3
        } else {
            2
        }
    }

    /// `a`'s key-cap on a card of colour `card`. Quiet: the letter bold in
    /// its SPACE's colour (`space`) on that colour at [`CAP_TINT`]% over the
    /// card, so an agent says where it lives without shouting. `filled`
    /// (the client's own agent, one asking or failed, every NEEDS YOU card):
    /// a solid chip in the space's colour (dark ink), "look here". While ⌥W
    /// is armed every cap with a letter is solid peach ([`ARMED`]), unlike
    /// any quiet cap. Without a letter, the cap blank.
    fn seg(self, a: &Agent, space: Ink, card: Ink, filled: bool) -> Seg {
        let tint = over(space, CAP_TINT, card);
        // A dark @space_color would not read as a letter on its own tint.
        let letter_ink = if ink_on(space) == Ink::Pal("crust") { space } else { Ink::Pal("text") };
        match a.letter {
            Some(c) if self.loud => block(c.cap(), ARMED.0, ARMED.1),
            Some(c) if filled => block(c.cap(), ink_on(space), space),
            Some(c) => block(c.cap(), letter_ink, tint),
            // (Armed: no letter to type, but the column stays one look.)
            None if self.loud => on(" · ", "overlay2", ARMED.1),
            None => on(" ".repeat(BADGE_W), "text", if filled { space } else { tint }),
        }
    }
}

/// An agent's state as the row's right side says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    /// The spinner frame, ✕ ◉ ✓; "" when idle.
    pub(crate) glyph: &'static str,
    /// "" when idle: the default state says nothing.
    pub(crate) word: &'static str,
    pub(crate) hue: Hue,
}

impl Word {
    fn working(self: &Word) -> bool {
        self.word == "working" || (self.word == OWED_WORD && self.glyph != "◉")
    }

    /// Idle: no rail, no word, a regular title.
    fn idle(&self) -> bool {
        self.word.is_empty()
    }

    /// Something is being done to the tab ([`busy_word`]).
    fn busy(&self) -> bool {
        self.hue == BUSY_HUE
    }
}

/// What a tab being parked, closed, answered, ... is drawn in
/// ([`busy_word`]): lavender, calm, and no state's own hue.
pub(crate) const BUSY_HUE: Hue = "lavender";

/// THE BUSY WORD ([`Agent::busy_at`] at the frame's clock): the spinner and
/// `parking…`, on an agent's row or a shell's, over whatever state it has.
/// Its row is [`Row::anim`], so a mark that goes stale is dropped within a
/// spinner tick.
fn busy_word(a: &Agent, cx: Cx) -> Option<Word> {
    a.busy_at(cx.now).map(|v| Word { glyph: SPIN[cx.spin % SPIN.len()], word: v.word(), hue: BUSY_HUE })
}

/// The state word, the library's `show` verdict ([`Agent::cat`]):
/// `⠹ working` (blue, animated), `◉ asks` / `◉ perm` (yellow), `✕ error`
/// (red), `✓ done` (green: an unseen finish; a finish Mack has seen shows
/// idle, as the library says), `⏸ paused` (violet: never done-green,
/// whatever its last turn said); idle says nothing ([`Word::idle`]), unless it came back from
/// a snooze ([`marked`]): then `󰀠 back` (peach), the quietest word there is,
/// its age the time since it woke ([`back_age`]); every louder state above
/// keeps its own look over it. A tab being parked, closed, ... says that
/// ([`busy_word`]) over any of them. None for a plain shell.
fn state_word(a: &Agent, cx: Cx) -> Option<Word> {
    busy_word(a, cx).or_else(|| word_at(a, cx.spin))
}

/// [`state_word`] at spinner frame `spin` (the overview's cards say their
/// state in the same words and glyphs).
pub(crate) fn word_at(a: &Agent, spin: usize) -> Option<Word> {
    // Asking or failed wins over working (the library's `show` precedence):
    // such an agent waits on Mack (NEEDS YOU), whatever still runs beside it.
    Some(match a.cat? {
        // Seen, not answered ([`Agent::owed`]): where it is, in the ask's yellow.
        Cat::Working if a.owed => Word { glyph: SPIN[spin % SPIN.len()], word: OWED_WORD, hue: cat_hue(Cat::NeedsInput) },
        Cat::Idle if a.owed => Word { glyph: "◉", word: OWED_WORD, hue: cat_hue(Cat::NeedsInput) },
        Cat::Working => Word { glyph: SPIN[spin % SPIN.len()], word: "working", hue: "blue" },
        Cat::Idle if a.back.is_some() => Word { glyph: BACK_GLYPH, word: BACK_WORD, hue: BACK_HUE },
        Cat::Idle => Word { glyph: "", word: "", hue: "overlay2" },
        c => cat_word(a, c),
    })
}

/// The word of an ask he has seen and not answered ([`Agent::owed`]).
pub const OWED_WORD: &str = "asked";

/// The alarm of a tab BACK from a snooze ([`Agent::back`]: `@snooze_back`,
/// "Back from a snooze" in the module doc): nf-md-alarm (U+F0020), the tmux
/// tab bar's glyph for it.
pub const BACK_GLYPH: &str = "\u{F0020}";
/// Its colour: peach, the alarm's (the menu's Snoozed rows say when they
/// wake in it).
pub const BACK_HUE: Hue = "peach";

/// The ground of a row back from a snooze, all of it: [`BACK_HUE`] mixed over
/// the canvas at NEEDS YOU's first strength ([`NEED_TINT`]), as a done card's
/// green is ([`agent_bg`], [`shell_row`], [`shells_line`]).
fn back_bg() -> Ink {
    Ink::Mix(BACK_HUE, NEED_TINT[0])
}
/// An agent card's state word for it.
pub const BACK_WORD: &str = "back";

/// An ASLEEP agent's mark ([`Agent::asleep`]: agent-sleep.sh ended its
/// process; Space Space in its pane wakes it): nf-md-sleep (U+F04B2), the
/// sleep viewer's own banner icon ([`crate::sleep_view::ICON`]). Mack: "a
/// little icon that shows this tab's currently sleeping", nothing else: it
/// sits in an idle row's empty word slot ([`Word::idle`]) in the row's dim
/// text colour, so the title, its brightness, the background, the key-cap
/// and the rail are exactly an idle row's. A louder word (a stale state the
/// library already maps to idle never is one) keeps its own look.
pub const ASLEEP_ICON: &str = crate::sleep_view::ICON;

/// `a` is asleep and its row says nothing else: the icon goes in its word
/// slot ([`ASLEEP_ICON`]).
/// Which form of an agent row's right side was built ([`agent_rows_with`]'s
/// `right_of` with its arguments, or `right_short`): an ASLEEP row builds
/// the planned one again, with its icon.
#[derive(Clone, Copy)]
enum Right {
    Of(bool, bool, u8, bool, bool),
    Short(bool),
}

fn sleeps(a: &Agent, word: Option<&Word>) -> bool {
    a.asleep && word.is_some_and(Word::idle)
}

/// `a` is MARKED back from a snooze ([`crate::bands::marked`]).
fn marked(a: &Agent) -> bool {
    crate::bands::marked(a)
}

/// Weak attention, so never folded away: back from a snooze, or an ask seen
/// and not answered.
fn stays(a: &Agent) -> bool {
    marked(a) || a.owed
}

/// How many windows the space's group LISTS back from a snooze
/// ([`crate::bands::listed_back`]).
fn listed_back(sp: &Space, cx: Cx) -> usize {
    crate::bands::listed_back(sp, cx.shells)
}

/// How long ago a marked window woke, at the frame's clock (`4m`).
fn back_age(a: &Agent, cx: Cx) -> String {
    crate::text::ago(a.back, cx.now)
}

/// A state's glyph and word by its category alone (a NEEDS YOU card's: an
/// asking agent with a workflow flag is in flight, but it still asks).
fn cat_word(a: &Agent, c: Cat) -> Word {
    match c {
        Cat::Failed => Word { glyph: "✕", word: "error", hue: "red" },
        Cat::NeedsInput => Word { glyph: "◉", word: if a.detail_kind == "perm" { "perm" } else { "asks" }, hue: "yellow" },
        Cat::Done | Cat::Idle => Word { glyph: "✓", word: "done", hue: "green" },
        Cat::Working => Word { glyph: "◐", word: "working", hue: "blue" },
        // Rate-limited: a paused agent with a reason, its own mark.
        Cat::Paused if a.limit.is_some() => Word { glyph: LIMIT_GLYPH, word: "limit", hue: LIMIT_HUE },
        Cat::Paused => Word { glyph: PAUSED_GLYPH, word: "paused", hue: PAUSED_HUE },
    }
}

/// A current % done number's ink: bold sky, a hue no state word, flag or
/// chip uses, so the card's main stat reads apart from its title.
pub const PCT_HUE: Hue = "sky";

/// The % DONE cell's look ([`Pct`], [`crate::progress`]): the card's MAIN
/// stat. A fresh number, and an asking agent's frozen one, bold [`PCT_HUE`]
/// (sky); a stale one (no report for 5 min) the card's
/// dim; an old one (15 min, `~42%`) the faint [`PLACEHOLDER`]; `⋯` (no
/// report yet, the turn under a minute old) dim; `?%` (no report past that)
/// peach, the warning colour; `✓` (done) green, bold. A seed's estimate
/// (`~35%`, no report yet but agent-time's ETR) dim, like the secondary
/// text it is: an estimate, never the agent's number.
pub(crate) fn pct_ink(c: Pct, dimc: Hue) -> (Hue, bool) {
    match c {
        Pct::Fresh(_) | Pct::Frozen(_) => (PCT_HUE, true),
        Pct::Stale(_) | Pct::Starting | Pct::Estimate(_) => (dimc, false),
        Pct::Old(_) => (PLACEHOLDER, false),
        Pct::Unknown => ("peach", false),
        Pct::Done => (cat_hue(Cat::Done), true),
    }
}

/// The cell in a full card: its 4 cells ([`Pct::text`], right-aligned, so
/// the `%` signs line up down the list) in [`pct_ink`].
fn pct_seg(c: Pct, dimc: Hue) -> Seg {
    let (hue, b) = pct_ink(c, dimc);
    if b {
        bold(c.text(), hue)
    } else {
        seg(c.text(), hue)
    }
}

/// The cell where a mode has less room (COMPACT, the RAIL): the number
/// alone ([`Pct::short`]: `42`, `~42`, `?`, `⋯`, `✓`), right-aligned in
/// `w` cells (0: as it is), in [`pct_ink`].
fn pct_short(c: Pct, dimc: Hue, w: usize) -> Seg {
    let (hue, b) = pct_ink(c, dimc);
    let t = format!("{:>w$}", c.short());
    if b {
        bold(t, hue)
    } else {
        seg(t, hue)
    }
}

/// A working card's ETR, drawn right BEFORE its % cell
/// ([`crate::progress::Etr`]): ` ~12m` in the cell's own ink, never bold (a
/// stale number's dim, an old one's faint); past its deadline ` +3m` in
/// peach, the `?%` cell's warning colour (not NEEDS YOU's red). One token:
/// drawn whole or not at all. Its leading space parts it from what is left
/// of it.
pub(crate) fn etr_seg(c: Pct, e: crate::progress::Etr, dimc: Hue) -> Seg {
    seg(format!(" {}", e.text()), etr_hue(c, e, dimc))
}

/// [`etr_seg`]'s ink.
pub(crate) fn etr_hue(c: Pct, e: crate::progress::Etr, dimc: Hue) -> Hue {
    if e.over() {
        "peach"
    } else {
        pct_ink(c, dimc).0
    }
}

/// A resumable rate-limited card's resume chip ([`Target::LimitResume`]):
/// square, dark ink on solid [`LIMIT_HUE`], the one thing on the card that
/// asks for a click.
pub const LIMIT_RESUME: &str = " ⏎ resume ";

pub use crate::view::{limit_detail, MODEL_LIMIT};

/// A RATE-LIMITED card's second line (docs/agent-roster.md "Rate-limited
/// agents"), in place of [`paused_line`], by its [`Stage`] at `now`:
/// `limit` bold peach, then dim ` · resets 1:00 AM` (` · resets Tue 1:00
/// AM` on another day, [`crate::text::when`]); ` · resetting` inside
/// agent-pause.py's grace; ` · reset passed` after it; ` · reset unknown`
/// for a reset that would not parse or is absurdly far; with no reset time
/// the indicator's own words (`detail`, [`limit_detail`]); lifted, `limit
/// lifted`. Whenever a manual resume is allowed ([`Limit::resumable`]:
/// lifted, no or unknown reset time, past the grace) the [`LIMIT_RESUME`]
/// chip follows. The richest form that fits `room` cells, down to `limit`
/// alone. Also returns the chip's cells within the line (`[x0, x1)`), when
/// it is drawn.
fn limit_line(l: &Limit, detail: &str, now: f64, room: usize, dimc: Hue) -> (Vec<Seg>, Option<(usize, usize)>) {
    let word = |t: &str| bold(t.to_string(), LIMIT_HUE);
    let limit_and = |t: &str| vec![word("limit"), seg(format!(" · {t}"), dimc)];
    let chip_on = l.resumable(now);
    let chip_w = if chip_on { dwidth(LIMIT_RESUME) } else { 0 };
    let texts: Vec<Vec<Seg>> = match l.stage(now) {
        Stage::Lifted => vec![vec![word("limit lifted")], vec![word("lifted")]],
        Stage::NoTime => {
            let (head, rest) = limit_detail(detail);
            let mut v = Vec::new();
            if !rest.is_empty() {
                v.push(vec![word(&head), seg(format!(" · {rest}"), dimc)]);
            }
            v.push(vec![word(&head)]);
            // A long head, cut to what is left beside the chip, else to the
            // room (no chip).
            for r in [room.saturating_sub(chip_w), room] {
                if r >= 6 {
                    v.push(vec![word(&clip(&head, r))]);
                }
            }
            v.push(vec![word("limit")]);
            v
        }
        Stage::Unknown => vec![limit_and("reset unknown"), vec![word("limit")]],
        Stage::Passed => vec![limit_and("reset passed"), vec![word("limit")]],
        Stage::Resetting => vec![limit_and("resetting"), vec![word("limit")]],
        Stage::Resets(r) => {
            let at = crate::text::when(r, now);
            vec![limit_and(&format!("resets {at}")), limit_and(&at), vec![word("limit")]]
        }
    };
    let mut forms: Vec<Vec<Seg>> = Vec::new();
    if chip_on {
        // (The chip's own pad parts it from the words: `limit lifted` whole
        // at Mack's 34 columns, beside the age.)
        let chip = || block(LIMIT_RESUME, ink_on(Ink::Pal(LIMIT_HUE)), LIMIT_HUE);
        forms.extend(texts.iter().map(|t| [t.clone(), vec![chip()]].concat()));
        forms.push(vec![chip()]);
    }
    // Without the chip (too narrow for it, or not resumable), the shortest
    // last.
    forms.extend(texts);
    let last = forms.len() - 1;
    let line = forms.into_iter().enumerate().find(|(i, f)| *i == last || width(f) <= room).map(|(_, f)| f).unwrap_or_default();
    let span = line.iter().position(|s| s.text == LIMIT_RESUME).map(|k| {
        let x0 = width(&line[..k]);
        (x0, x0 + dwidth(LIMIT_RESUME))
    });
    (line, span)
}

/// A paused card's second line (docs/agent-pause.md "The paused state"):
/// `paused` bold violet, then, while a pause is saved ([`Cx::resumes`]),
/// the key that resumes it, dim: ` · prefix P resumes` where it fits in
/// `room` cells, ` · prefix P` where that does (Mack's usual 34 columns),
/// else `paused` alone. It stands in for the agent's last reply (the
/// PAUSE's own acknowledgement says nothing), so a paused agent never reads
/// as done.
fn paused_line(room: usize, resumes: bool, dimc: Hue) -> Vec<Seg> {
    let mut v = vec![bold("paused", PAUSED_HUE)];
    let hint = [" · prefix P resumes", " · prefix P"].into_iter().find(|h| dwidth("paused") + dwidth(h) <= room);
    if let Some(h) = hint.filter(|_| resumes) {
        v.push(seg(h, dimc));
    }
    v
}

/// The cards that ask for a solid key-cap: the client's own agent, and one
/// asking or failed (what you will most likely type next).
fn loud_card(a: &Agent, cx: Cx) -> bool {
    own(a, cx) || matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed))
}

/// A working agent's key-cap BLINKS, so "working" reads from the left edge,
/// where the eye scans the list (the word sits far right): its ON look
/// ([`blink_cap`]) while [`blink_on`], its usual look (quiet tint, or the
/// client's solid) the other second. Not an asking or failed agent's, even
/// one in flight: its cap stays solid and steady (it asks; it does not work).
fn blinks(a: &Agent, word: Option<&Word>) -> bool {
    word.is_some_and(Word::working) && !matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed))
}

/// A blinking cap's ON second (`a` on a card of colour `card`). Over a quiet
/// cap: SOLID in the working hue (dark ink). Over one already solid in its
/// space's colour (`solid`: the client's own card), a solid blue would
/// barely differ, or not at all in a blue, sapphire or sky space, so it
/// INVERTS instead: the letter bold in the working hue on `crust` (darker
/// than any card, so the swap reads whatever the space; a blue letter,
/// never the armed peach). While ⌥W is armed, the armed look.
fn blink_cap(b: Badge, a: &Agent, card: Ink, solid: bool) -> Seg {
    let hue = Ink::Pal(cat_hue(Cat::Working));
    match a.letter {
        _ if b.loud || !solid => b.seg(a, hue, card, true),
        Some(c) => block(c.cap(), hue, "crust"),
        None => on(" ".repeat(BADGE_W), "text", "crust"),
    }
}

/// The blink's phase: on in even wall-clock seconds, off in odd ones (one
/// second on, one off, as the tab bar's old `@agent_blink` pulse; every
/// sidebar in step). A frame with a working card already redraws on the
/// spinner's clock ([`Frame::spin`]), which turns the cap within one of its
/// frames of the second: no wakeup of its own.
pub fn blink_on(now: f64) -> bool {
    (now.floor() as i64).rem_euclid(2) == 0
}

/// The client's session when it holds a copy of the client's window (a
/// window linked into two spaces is `is_current` in both, by window id):
/// that copy, and only it, is the client's own card.
fn home_of(view: &ViewModel) -> Option<&str> {
    let s = view.cur_session.as_deref()?;
    let rows = view.spaces.iter().flat_map(|sp| sp.agents.iter().chain(&sp.plain)).chain(&view.pinned);
    rows.into_iter().any(|a| a.is_current && a.session == s).then_some(s)
}

/// `a` is the client's own card ([`home_of`]).
fn own(a: &Agent, cx: Cx) -> bool {
    a.is_current && cx.home.is_none_or(|s| a.session == s)
}

/// The second line's message: the latest one, only for a working agent
/// (what it runs or says now, never the last turn's outcome), one asking
/// or failed, and one done (unseen). A detail that is nothing but markup
/// counts as none.
fn message(a: &Agent, _now: f64) -> Option<String> {
    let m = plain(&a.detail);
    if m.is_empty() {
        return None;
    }
    let show = if a.cat == Some(Cat::Working) {
        !matches!(a.detail_kind.as_str(), "done" | "fail")
    } else {
        matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed | Cat::Done))
    };
    show.then_some(m)
}

/// A working agent's live activity blurb ([`Agent::blurb`], from its
/// transcript), when it has one.
fn live_blurb(a: &Agent) -> Option<&str> {
    // Working by its state alone (`in_flight` is also an asking agent's with
    // a workflow or cua flag: its line says what it needs).
    (a.cat == Some(Cat::Working)).then_some(a.blurb.as_deref()).flatten().filter(|b| !b.trim().is_empty())
}

/// What a card's second line says, and so how it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Says {
    /// What it does right now (a working agent's goal, in-progress todo, its
    /// live activity blurb): after a blue `›`.
    Now(String),
    /// A message as it is: a reason, a run detail, an outcome.
    Said(String),
    /// Its last prompt, YOUR words: after a faint `> ` ([`PROMPT_MARK`]).
    Prompt(String),
    /// Nothing at all: the faint [`placeholder`].
    Nothing,
}

/// How a last prompt is marked on a card: Claude Code's own mark for what
/// you typed (its transcript shows your turns as `> …`), so the line reads
/// as yours; not the blue `›` of what it does now, nor a shell's `❯`.
pub const PROMPT_MARK: &str = "> ";

/// What a two-line agent row says under its title, first that applies:
/// a working agent's goal ([`Agent::goal_now`], what its ETR is for);
/// a working agent's in-progress todo ([`crate::insight::Insight::todo`]),
/// then its live activity blurb ([`live_blurb`]); else the [`message`] (an
/// asking agent's question, a working one's run detail, a done one's
/// outcome); else, for an idle agent, its last turn's outcome (what it last
/// said is still true of it); else its last prompt; else nothing (a working
/// agent's old outcome never reads as what it does now). A pending space's
/// claude ([`crate::view::Agent::pending`]), past its doing line, says what
/// it asks (asking or failed), else the request typed into the picker, as a
/// prompt. Every agent row is two lines either way.
pub(crate) fn says(a: &Agent, now: f64) -> Says {
    let ins = a.insight.as_ref();
    // (Whitespace runs one space: a todo or blurb may hold newlines, tabs.)
    let some = |s: Option<&str>| s.map(|s| sanitize(s).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty());
    if a.cat == Some(Cat::Working) {
        if let Some(g) = a.goal_now() {
            return Says::Now(g.to_string());
        }
        if let Some(t) = some(ins.and_then(|i| i.todo.as_deref())).or_else(|| some(live_blurb(a))) {
            return Says::Now(t);
        }
        // A parent HELD for its children (busy children, no turn of its own
        // running: its own turn ended, or its Stop was held `running` with
        // its reply as the `done` detail; no blurb or todo of its own, above):
        // what its busiest child does now, else that it waits on them. A
        // parent mid-turn of its own never describes a child's work as its own.
        let held = !a.turn_open || a.detail_kind == "done";
        if a.kids_running() > 0 && held && message(a, now).is_none() {
            let doing = |k: &&Agent| {
                let t = k.insight.as_ref().and_then(|i| i.todo.as_deref()).or_else(|| live_blurb(k));
                some(t.or_else(|| k.run_detail.then_some(k.detail.as_str())))
            };
            let busy = a.family().into_iter().filter(|k| k.cat == Some(Cat::Working)).find_map(|k| doing(&k));
            return match busy {
                Some(t) => Says::Now(t),
                None => {
                    let n = a.kids_running();
                    Says::Said(format!("waiting on {n} subagent{}", if n == 1 { "" } else { "s" }))
                }
            };
        }
    }
    // A pending space's claude: what it asks or why it failed, else what
    // it was asked to build (your words, as a prompt).
    if let Some(p) = a.pending.as_ref().filter(|p| !p.request.is_empty()) {
        let asks = matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed));
        if let Some(m) = message(a, now).filter(|m| asks && !m.trim().is_empty()) {
            return Says::Said(m);
        }
        return Says::Prompt(p.request.clone());
    }
    if let Some(m) = message(a, now).or_else(|| (!a.in_flight && a.cat != Some(Cat::Working)).then(|| plain(&a.detail))) {
        if !m.trim().is_empty() {
            return Says::Said(m);
        }
    }
    some(ins.and_then(|i| i.prompt.as_deref())).map_or(Says::Nothing, Says::Prompt)
}

/// The faint ink of a second line with nothing to say ([`placeholder`]):
/// fainter than any real detail (`overlay2`), still 3:1 on every card.
pub const PLACEHOLDER: Hue = "overlay1";

/// What an agent's empty second line says: `no activity yet` while it
/// works (no blurb, no run detail), else `no reply yet`.
pub(crate) fn placeholder(a: &Agent) -> &'static str {
    if a.in_flight || a.cat == Some(Cat::Working) {
        "no activity yet"
    } else {
        "no reply yet"
    }
}

/// A diff's line count, compact: `48`, `1.2k`, `12k` (9950 and up: `10k`,
/// never `10.0k`).
fn lines_n(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=9949 => format!("{:.1}k", n as f64 / 1000.0),
        9950..=9999 => "10k".to_string(),
        _ => format!("{}k", n / 1000),
    }
}

/// How strongly the diff badge's `+` and `−` take green and red over the
/// card: dim, a colour that means added / removed without shouting.
pub const DIFF_TINT: u8 = 70;

/// The doing text keeps at least this many cells past its `›` / `>` mark
/// (or its whole) before a card's right side gives up its file count, then
/// its diff badge.
pub const DOING_MIN: usize = 12;

/// [`extras`]' levels, richest first: the badge with its file count; the
/// badge; nothing.
const EXTRA_LEVELS: u8 = 3;

/// What an agent's insight adds to a card's right side at `level`
/// ([`EXTRA_LEVELS`]), after a space: the diff badge (`+48 −12`, `+` dim
/// green and `−` dim red over the card `bg`, [`DIFF_TINT`], a zero side
/// left out; ` · 3f` in `dimc` at level 0; none while clean). Returns the
/// segments and the badge's cells `[x0, x1)` among them: a click there opens
/// the agent's diff ([`Target::Diff`]).
fn extras(a: &Agent, level: u8, bg: Ink, dimc: Hue) -> (Vec<Seg>, Option<(usize, usize)>) {
    let Some(i) = a.insight.as_ref() else { return (Vec::new(), None) };
    let mut v = Vec::new();
    let mut span = None;
    if let Some(d) = i.diff.filter(|_| level < 2) {
        v.push(seg(" ", "text"));
        let x0 = width(&v);
        // (A side with nothing to say goes: `+5`, `−3`; both none, `+0`.)
        if d.added > 0 || d.removed == 0 {
            v.push(seg(format!("+{}", lines_n(d.added)), over(Ink::Pal("green"), DIFF_TINT, bg)));
        }
        if d.removed > 0 {
            if d.added > 0 {
                v.push(seg(" ", "text"));
            }
            v.push(seg(format!("−{}", lines_n(d.removed)), over(Ink::Pal("red"), DIFF_TINT, bg)));
        }
        if level == 0 {
            v.push(seg(format!(" · {}f", d.files), dimc));
        }
        span = Some((x0, width(&v)));
    }
    (v, span)
}

/// The stale-agent sweep's hint ([`Agent::stale`], docs/agent-roster.md
/// "Stale agents") on a card's second line, by how much room there is,
/// richest first: `unsaved work`, then `unsaved` (dim peach over the card,
/// as the diff badge's colours, [`DIFF_TINT`]); `close?` (the faint
/// placeholder ink: `faint`). Each with a ` ·` before the age, then (its
/// last form) without, so it still fits Mack's 34 columns. Past its forms,
/// nothing. Returns the segment and whether the ` ·` follows.
fn stale_hint(s: Option<Stale>, form: usize, bg: Ink, faint: Hue) -> Option<(Seg, bool)> {
    let (forms, ink): (&[(&str, bool)], Ink) = match s? {
        Stale::Unsaved => {
            (&[("unsaved work", true), ("unsaved", true), ("unsaved", false)], over(Ink::Pal("peach"), DIFF_TINT, bg))
        }
        Stale::Close => (&[("close?", true), ("close?", false)], Ink::Pal(faint)),
    };
    forms.get(form).map(|(t, dot)| (seg(*t, ink), *dot))
}

/// How the second line's right side gives way, richest first: (the
/// [`extras`] level, the [`stale_hint`] form). The file count goes, then
/// the hint shortens, then the badge goes, then the hint's ` ·`; the tag
/// after these, the hint last of all.
const GIVE_WAY: [(u8, usize); 5] = [(0, 0), (1, 0), (1, 1), (2, 1), (2, 2)];

/// `row`'s cells `span` of its right side (`right_w` cells wide, ending at
/// the tile's last cell) open window `win`'s diff, before the row's own
/// click.
fn diff_click(mut row: Row, w: usize, right_w: usize, span: Option<(usize, usize)>, win: &str) -> Row {
    if let Some((x0, x1)) = span {
        // (A right side wider than the tile is drawn clipped from its end
        // ([`fit`]): the span is kept to the cells drawn.)
        let drawn = right_w.min(inner(w));
        let at = margin(w) + inner(w) - drawn;
        let (a, b) = (at + x0.min(drawn), at + x1.min(drawn));
        if a < b {
            row.targets.insert(0, (a as u16, b as u16, Target::Diff(win.to_string())));
        }
    }
    row
}

/// A title too wide for the `room` cells of its card's first row, in two:
/// (line one, the rest), broken at the LAST break between words (a space,
/// `-`, `/` or `_`) that leaves line one in `room`, so line one is as full
/// as it gets (`Sidebar titles wrap at` / `32 chars`). None when it fits,
/// or when no such break does (one long word: clipped as before, never
/// broken mid-word).
fn title_wrap(full: &str, room: usize) -> Option<(String, String)> {
    if dwidth(full) <= room {
        return None;
    }
    compact::breaks(full, room)
        .into_iter()
        .rev()
        .find(|(h, t, mid)| !mid && !h.is_empty() && !t.is_empty())
        .map(|(h, t, _)| (h, t))
}

/// A title's continuation row under its card's first ([`title_wrap`]):
/// `lead` (the rail and indent, or the harness mark under the letter), the
/// rest of the title clipped to what the row leaves, in the first line's
/// weight; `right` its right end (the pad, the own card's edge).
fn title_rest(w: usize, bg: Ink, mut lead: Vec<Seg>, rest: &str, strong: bool, right: Vec<Seg>, go: Target) -> Row {
    let room = inner(w).saturating_sub(width(&lead) + width(&right));
    let t = clip(rest, room);
    lead.push(if strong { bold(t, "text") } else { seg(t, "text") });
    tile_row(w, bg, lead, right).click(w, go)
}

/// A title without a bare `~/` "project" (a summary made in $HOME).
fn no_home(title: &str) -> &str {
    title.strip_prefix("~/").unwrap_or(title)
}

/// The title under its space's header: the `project/` prefix dropped (the
/// space already says where it is).
pub(crate) fn short_title(a: &Agent) -> String {
    if a.short_title.trim().is_empty() {
        // (A bare `foo/`: the project is all the title there is, said once.)
        let t = no_home(&a.title);
        return sanitize(t.strip_suffix('/').filter(|s| !s.trim().is_empty()).unwrap_or(t));
    }
    sanitize(&a.short_title)
}

/// An agent's project as its card's second line leads with it: the
/// `project/` of its title ([`Agent::project`]) without the slash, trimmed;
/// None without one, for a blank or bare `~` one (a summary made in $HOME
/// says nowhere), or when it is the whole title (`foo/`: [`short_title`]
/// says it). The title line never carries it.
pub(crate) fn project_of(a: &Agent) -> Option<String> {
    if a.short_title.trim().is_empty() {
        return None;
    }
    let p = sanitize(a.project.trim_end_matches('/')).trim().to_string();
    (!p.is_empty() && p != "~").then_some(p)
}

/// The project's ink on a second line: a step brighter than the words
/// after it (`overlay2`), a step under the bold title.
pub const PROJECT_INK: Hue = "sub";

/// A project short of room keeps this many cells (`tmux-pt…`) before the
/// words after it go.
pub const PROJECT_MIN: usize = 8;

/// The words after a project keep this many cells (their mark included,
/// or their whole) before the project shortens to [`PROJECT_MIN`].
const PROJECT_WORDS: usize = 10;

/// The cells between a project and the words after it ([`project_line`]):
/// none without words, a space before a `›` / `>` mark, else ` · `.
fn project_sep(words: bool, marked: bool) -> usize {
    match (words, marked) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 3,
    }
}

/// The cells a project's line takes before its words at the least
/// ([`project_line`]: its short form and the separator): what a card's
/// right side leaves for the words is counted past it. 0 without one.
fn project_pre(proj: Option<&str>, words: bool, marked: bool) -> usize {
    proj.map_or(0, |p| dwidth(p).min(PROJECT_MIN) + project_sep(words, marked))
}

/// Whether a second line's words open with a `›` / `>` mark (the space
/// form after a project); a KEPT row's `? ` is not one.
fn opens_with_mark(text: &[Seg]) -> bool {
    text.len() > 1 && matches!(text[0].text.trim_end(), "›" | ">")
}

/// A second line led by the project ([`project_of`]): `proj` in
/// [`PROJECT_INK`], then `words` (the line's own segments, `marked` when
/// they open with a `›` / `>` mark), all in `room` cells. Parted by a space
/// before a mark (`agent-ui › Running grep`), else by a faint ` · `
/// (`agent-ui · Which deck?`); no words, the project alone. Short of room
/// the words clip first, down to [`PROJECT_WORDS`] cells; then the project
/// shortens to [`PROJECT_MIN`] and the words take what is left; under
/// `least` cells of words (3, or a word that must stay whole: `paused`),
/// they go and the project has the line.
pub(crate) fn project_line(proj: &str, words: Vec<Seg>, marked: bool, room: usize, faint: Hue, least: usize) -> Vec<Seg> {
    let tw = width(&words);
    let sw = project_sep(tw > 0, marked);
    let sep = match sw {
        0 => "",
        1 => " ",
        _ => " · ",
    };
    let full = dwidth(proj);
    let pw = if full + sw + tw.min(PROJECT_WORDS) <= room { full } else { full.min(PROJECT_MIN) };
    let left = room.saturating_sub(pw + sw);
    let mut out = Vec::new();
    if tw == 0 || left < tw.min(least.max(1)) {
        out.push(seg(clip(proj, room), PROJECT_INK));
        return out;
    }
    out.push(seg(clip(proj, pw), PROJECT_INK));
    out.push(seg(sep, faint));
    out.extend(clip_segs(words, left));
    out
}

/// The ONE colour an agent's card sits on, both its rows: prefix v's
/// selection solid mauve ([`SEL_BG`], crust ink: [`sel_row`]), the
/// client's own agent [`MINE_BG`] (lifted well off the zebra: "you are
/// here"), else the zebra's shade for the `k`th card of its group
/// ([`shade`]: consecutive cards alternate, so cards stacked with no gap
/// still part).
///
/// A DONE card (`Cat::Done`: finished and not yet visited, so it is in
/// NEEDS YOU) is green all over, the very green of a NEEDS YOU card
/// ([`NEED_TINT`]'s first), so "finished, go read it" shows on the tab
/// itself (Mack, 2026-12: "make it so the sidebar tabs themselves go green
/// when they are done ... same green as the needs you green, and no green
/// highlight when you go to it, like how it leaves needs you"). Once you
/// visit it (idle, a recent finished turn: green word and rail only) the
/// card is the zebra's again.
///
/// A card BACK from a snooze (`back`: its word is [`BACK_WORD`]) is peach
/// all over the same way, [`BACK_HUE`] at NEEDS YOU's strength ([`back_bg`]):
/// the whole row says "this came back" until he lands on it and the hook
/// clears the mark (Mack, 2026-12-04: "I'd like a highlight on the whole
/// row"). Never in NEEDS YOU for it.
fn agent_bg(a: &Agent, k: usize, mine: bool, done: bool, back: bool) -> Ink {
    if a.selected {
        Ink::Pal(SEL_BG)
    } else if mine {
        Ink::Pal(MINE_BG)
    } else if done {
        Ink::Mix(cat_hue(Cat::Done), NEED_TINT[0])
    } else if back {
        back_bg()
    } else {
        shade(k)
    }
}

/// One agent as a card in one colour ([`agent_bg`]; `k`: its place in its
/// group, for the zebra), on the card grid: a state rail (`▎` in the
/// state's colour; the client's own idle agent lavender; none when idle,
/// nor on a selected card, solid mauve with crust ink through, both rows:
/// [`sel_row`]), a pad, its key-cap ([`Badge::seg`]:
/// solid for the client's and an asking or failed agent, else a quiet
/// tint of its space's colour, `space`; a working agent's blinks,
/// [`blinks`]), a pad, the title (`text`, bold
/// for any state and for the client's), a flag (⚙ workflow, ◎ cua), and on
/// the right the state's glyph and word bold in its colour (nothing when
/// idle; `󰀠 back` in peach, with the age since it woke, for an idle one back
/// from a snooze), the age beside it; with `two`, the harness mark under the
/// key-cap ([`mark_lead`]) and a second line under the title ([`says`]: `overlay2`, `sub` when it asks or failed, what it does now
/// after a blue `›`, your last prompt after a faint `> `, else a faint
/// placeholder) with the age at its end, so every agent row is the same
/// height; that line led by the agent's project ([`project_line`]:
/// `agent-ui › Edit layout.rs`; the title line never carries it; a
/// one-line card shows none); the insight's diff badge ([`extras`]) before
/// the age (a one-line card's before its word), the badge a click into the
/// diff ([`Target::Diff`]). Both lines click through. `tag`: a dim word
/// before the second line's age (a PINNED card's space, `cs35l · 4m`),
/// dropped when it would leave the line under [`TAG_ROOM`] cells. A stale
/// agent's hint ([`stale_hint`]: `close?`, `unsaved work`) sits after the
/// badge on the second line (`close? · 4h`); a one-line card has none. A
/// parent's family ([`Agent::nested`]) is its chip after the title
/// ([`kid_chips`], a click opens it), and, open, its rows or strip under the
/// card by the rung's [`KidForm`]; a child drawn on its own card (away from
/// its root, or orphaned) wears its kin tag ([`Agent::kin_tag`]) as the tag.
///
/// The % DONE cell ([`pct_seg`], [`crate::progress`]) is the card's MAIN
/// stat: working, or asking with a report, at the first row's right end
/// after the word (` 42%`, `~42%`, `  ?%`, `   ⋯`). Short of room the title
/// keeps its whole before a working card's word does (it goes to its
/// spinner, then goes), then the title keeps [`DOING_MIN`]; at the
/// narrowest the cell is the number alone ([`pct_short`]). A done card
/// shows none (its `✓ done` is its mark).
fn agent_rows(a: &Agent, cx: Cx, two: bool, k: usize, space: Ink, tag: Option<&str>) -> Vec<Row> {
    agent_rows_with(a, cx, two, k, space, tag, None, false)
}

/// [`agent_rows`], and on a ONE-LINE card (no second line) `side` right
/// after its state word, before its age: the inbox's OPEN row puts its
/// space tag there ([`inbox`]). None: exactly [`agent_rows`]. `terse`, a
/// DESK row ([`desk`]): a state word is its glyph alone and stands for the
/// age (an idle row keeps its age), so a working one reads `⠹  40%`.
#[allow(clippy::too_many_arguments)]
fn agent_rows_with(a: &Agent, cx: Cx, two: bool, k: usize, space: Ink, tag: Option<&str>, side: Option<Vec<Seg>>, terse: bool) -> Vec<Row> {
    let w = inner(cx.w);
    let go = Target::Go { win: a.window_id.clone(), session: a.session.clone() };
    let msg = (two && cx.seconds()).then(|| says(a, cx.now));
    let word = state_word(a, cx);
    let mine = own(a, cx);
    // (Its edge from 26 columns, like second lines: narrower, the title.)
    let edged = mine && cx.seconds();
    let busy = word.as_ref().filter(|x| !x.idle()).map(|x| x.hue);
    // (Being parked, closed, ...: the verb stands for its state, its %, its
    // ETR and, on one line, its age.)
    let doing = word.as_ref().is_some_and(Word::busy);
    let back = word.as_ref().is_some_and(|x| x.word == BACK_WORD);
    let bg = agent_bg(a, k, mine, a.cat == Some(Cat::Done) && busy == Some(cat_hue(Cat::Done)), back || cx.kept == KeptForm::Asking);
    let rail = if a.selected {
        seg(" ", "text")
    } else if cx.kept == KeptForm::Asking {
        seg(RAIL, BACK_HUE)
    } else if let Some(h) = busy {
        seg(RAIL, h)
    } else if mine {
        seg(RAIL, "lavender")
    } else {
        seg(" ", "text")
    };
    // (Back from a snooze, the age is since it woke: [`back_age`].)
    // (A KEPT row: how long it has been kept, `kept 2d`.)
    let kept_age = || a.kept.map(|k| format!("kept {}", crate::text::ago(Some(k), cx.now))).unwrap_or_default();
    let age = Some(if cx.kept != KeptForm::No {
        kept_age()
    } else if back {
        back_age(a, cx)
    } else {
        age_of(a, cx)
    })
    .filter(|g| cx.ages() && !g.is_empty() && word.is_some() && !(doing && msg.is_none()));
    let asking = cx.kept == KeptForm::Asking;
    // (Its own ask or failure, agent-status's verdict as the view has it,
    // keeps its words: "still need this?" yields to it; the peach rail stays.)
    let question = asking && !doing && !matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed));
    let side = if question && side.is_none() { Some(vec![bold(KEPT_ASK_SHORT, BACK_HUE)]) } else { side };
    // Dim text on a tile needs the surface's dim; the own card's lift
    // needs `sub` (overlay2 is about 3:1 there).
    let dimc = if mine { MINE_DIM } else { dim(true) };
    // The % DONE cell ([`pct_seg`], [`crate::progress`]): the card's MAIN
    // stat, at the first row's right end; short of room the state word goes
    // to its glyph, then goes, before it does. (A done card's `✓ done` word
    // is its done mark: no second `✓`.)
    let cell = a.progress_cell(cx.now).filter(|c| *c != Pct::Done && !doing);
    let pct = cell.map(|c| pct_seg(c, dimc));
    // Its ETR beside the number ([`etr_seg`], a working one's only): the
    // FIRST thing to go short of room, before the word, the glyph and the
    // number (`etr` false in the forms below).
    let etr = cell.zip(a.etr(cx.now)).map(|(c, e)| etr_seg(c, e, dimc));
    // A family: its chip after the title ([`kid_chips`], a click opens it).
    // The watcher lights the workflow's gear for busy children too, so with
    // a child busy the chip says it and no gear shows; the gear stays for a
    // workflow with no child busy. (Children that fold under no card here:
    // the gear with how many, `⚙ 2`.)
    let family = !a.nested.is_empty();
    let flag = a.flag.and_then(|(f, _)| match f {
        Flag::Workflow if family && a.kids_running() > 0 => None,
        Flag::Workflow if a.kids_running() > 0 => Some(seg(format!(" ⚙ {}", a.kids_running()), "teal")),
        Flag::Workflow => Some(seg(" ⚙", "teal")),
        Flag::Cua => Some(seg(" ◎", if a.attention { "overlay2" } else { "blue" })),
    });
    // (Bold "open" only when this rung draws the family under the card: its
    // rows (under a full card; the inbox's OPEN rows, under their one
    // line), or its strip; else the folded look, so a
    // click reads as what it will do.)
    let shown_open = expanded(a, cx)
        && match cx.kids {
            KidForm::Rows => msg.is_some(),
            KidForm::Lines | KidForm::Strip => true,
            KidForm::Fold => false,
        };
    let chips = kid_chips(a, shown_open);
    // A PINNED card's ⌥W digit ([`pin_cap`]): beside its letter (the cap
    // column's second line is the harness mark's, [`mark_lead`]).
    let pin = a.pin_key.filter(|_| tag.is_some() && cx.b.on).map(|n| pin_cap(n, bg, cx.b.loud));
    // Its kin tag ([`Agent::kin_tag`]: `↳ a · work`, a child drawn away from
    // its root; `↳ (parent gone)`, an ex-child) rides as the second line's
    // tag, before a PINNED card's space, and gets wider room ([`KIN_W`]).
    // Short of room it takes the age's place, then its short form
    // ([`Agent::kin_short`]: `↳ a·work`, `↳ gone`), before it goes.
    let kin = a.kin_tag();
    let tag_w = if kin.is_some() { KIN_W } else { TAG_W };
    let with_pin = |k: String| match tag {
        Some(t) => format!("{k} · {t}"),
        None => k,
    };
    let tag_text: Option<String> = kin.clone().map(with_pin).or_else(|| tag.map(String::from));
    let kin_forms: Vec<(String, bool)> = match &kin {
        Some(k) => {
            let short = a.kin_short().unwrap_or_else(|| k.clone());
            vec![(with_pin(k.clone()), false), (with_pin(short.clone()), true), (short.clone(), true), (short, false)]
        }
        None => Vec::new(),
    };
    let inline = pin.is_some();
    let lead = cx.b.lead() + if inline { BADGE_W + 1 } else { 0 };
    // A paused card with its second line says `paused` there: the first
    // line keeps just the ⏸ (one word once, not twice).
    let paused = a.cat == Some(Cat::Paused) && !a.in_flight && !doing;
    let word_below = paused && msg.is_some();
    // A one-line card's insight extras ([`extras`]: the diff badge) before
    // its word; a two-line card's go on its second line.
    // (`said`: the state word, or its glyph, is drawn at all; only a
    // WORKING card with a % cell ever drops it (its blinking cap still says
    // it works; an asking or failed one keeps its glyph). Past that, the
    // narrowest working card's cell is the number alone, [`pct_short`].)
    let drops = pct.is_some() && word.as_ref().is_some_and(Word::working);
    // ASLEEP ([`ASLEEP_ICON`]): the idle word slot holds the sleep icon, in
    // every form of the row (one line, two, the desk's, the narrowest). It
    // is drawn into the right side the plan picks WITHOUT it (below), so it
    // costs only title cells. (`last`: the right side's last form built, to
    // build it again with the icon.)
    let icon = std::cell::Cell::new(false);
    let last = std::cell::Cell::new(Right::Of(false, false, 0, false, false));
    let right_of = |full: bool, with_age: bool, level: u8, said: bool, e: bool| -> Vec<Seg> {
        last.set(Right::Of(full, with_age, level, said, e));
        let said = said || !drops;
        let mut r = Vec::new();
        if msg.is_none() {
            r.extend(extras(a, level, bg, dimc).0);
            // (A space between them and the word.)
            if !r.is_empty() && said && (icon.get() || word.as_ref().is_some_and(|x| !x.idle())) {
                r.push(seg(" ", "text"));
            }
        }
        if let Some(wd) = word.as_ref().filter(|x| !x.idle() && said) {
            let full = full && !word_below && !terse;
            r.push(bold(if full { format!("{} {}", wd.glyph, wd.word) } else { wd.glyph.to_string() }, wd.hue));
        } else if icon.get() {
            r.push(seg(ASLEEP_ICON, dimc));
        }
        if let Some(s) = side.as_ref().filter(|_| msg.is_none()) {
            if !r.is_empty() {
                r.push(seg(" ", "text"));
            }
            r.extend(s.iter().cloned());
        }
        if with_age && msg.is_none() && !(terse && word.as_ref().is_some_and(|x| !x.idle())) {
            if let Some(ag) = &age {
                r.push(seg(format!(" {ag}"), dimc));
            }
        }
        // The % cell last, the right end (a space parts it from anything
        // before it; its own pad right-aligns the number), its ETR right
        // before it (` ~12m`): the number keeps its column, the ETR's width
        // moves only what is left of it.
        if let Some(p) = &pct {
            if let Some(x) = etr.as_ref().filter(|_| e) {
                if !r.is_empty() {
                    r.push(seg(" ", "text"));
                }
                r.push(x.clone());
            }
            if !r.is_empty() {
                r.push(seg(" ", "text"));
            }
            r.push(p.clone());
        }
        r.push(seg(" ", "text"));
        r
    };
    // The narrowest forms: the number alone ([`pct_short`]; an asking or
    // failed card keeps its glyph before it), then, but for a working card,
    // the glyph alone (the title before the number there).
    let right_short = |with_cell: bool| -> Vec<Seg> {
        last.set(Right::Short(with_cell));
        let mut r: Vec<Seg> = Vec::new();
        if let Some(wd) = word.as_ref().filter(|x| !x.idle() && !drops) {
            r.push(bold(wd.glyph, wd.hue));
        } else if icon.get() {
            r.push(seg(ASLEEP_ICON, dimc));
        }
        if let Some(c) = cell.filter(|_| with_cell) {
            if !r.is_empty() {
                r.push(seg(" ", "text"));
            }
            r.push(pct_short(c, dimc, 0));
        }
        r.push(seg(" ", "text"));
        r
    };
    let fixed = |r: &[Seg], chip: usize| lead + flag.as_ref().map_or(0, |f| dwidth(&f.text)) + chip + width(r) + 1 + usize::from(edged);
    let full = short_title(a);
    // The richest chip, then the richest extras, that leave the title its
    // whole or DOING_MIN cells. (Never wider than the tile; an empty title
    // still keeps a cell.)
    // (A family's chip says the work: the state word goes to its glyph
    // before the chip shortens. A card with a % cell: then the word goes to
    // its glyph before the title is cut under DOING_MIN; the glyph goes only
    // where nothing else would fit, below; the cell, the main stat, stays.)
    let chip_w = |i: usize| chips.get(i).map_or(0, |c| dwidth(&c.text));
    let forms = chips.len().max(1);
    let mut tries: Vec<(usize, bool, bool)> = (0..forms)
        .flat_map(|i| if chips.is_empty() { vec![(i, true, true)] } else { vec![(i, true, true), (i, false, true)] })
        .collect();
    if pct.is_some() {
        tries.push((forms - 1, false, true));
    }
    // (With a % cell, first the forms with the richest chip that leave the
    // title WHOLE: the word is worth less than the title and the number.)
    // (pass, cells the title keeps): pass 0 tries the richest chip only.
    let least = dwidth(&full).clamp(1, DOING_MIN);
    let keeps: Vec<(u8, usize)> = if pct.is_some() { vec![(0, dwidth(&full).max(1)), (1, least)] } else { vec![(1, least)] };
    // The right side, with the ETR (`e`) or without: (chip form, words,
    // said: the glyph as DRAWN, extras level, the side, short).
    let plan = |e: bool| {
        let (ci, words, said, level) = keeps
            .iter()
            .find_map(|&(pass, keep)| {
                // (A working card with a % cell spells its word out only beside
                // a whole title: its spinner says it.)
                tries.iter().filter(|t| if pass == 0 { t.0 == 0 } else { !(drops && t.1) }).find_map(|&(i, wf, sd)| {
                    (0..EXTRA_LEVELS)
                        .find(|&l| {
                            let f = fixed(&right_of(wf, true, l, sd, e), chip_w(i));
                            f <= w && w - f >= keep
                        })
                        .map(|l| (i, wf, sd, l))
                })
            })
            .unwrap_or((forms - 1, true, true, EXTRA_LEVELS - 1));
        let cw = chip_w(ci);
        // The title before the age: an age that would clip it goes (a working
        // agent's age is the least of what the row says).
        let mut right = right_of(words, true, level, said, e);
        if fixed(&right, cw) + dwidth(&full) > w {
            right = right_of(words, false, level, said, e);
        }
        if w < fixed(&right, cw) + 6 {
            right = right_of(false, false, level, said, e);
        }
        // (Still short: the word's glyph goes, the % cell stays; then it is
        // the number alone.)
        let mut said = said;
        if w < fixed(&right, cw) + 6 {
            right = right_of(false, false, level, false, e);
            said = !drops;
        }
        // (The short forms draw no extras: no diff badge to click.)
        let mut short = false;
        if cell.is_some() && w < fixed(&right, cw) + 6 {
            right = right_short(true);
            short = true;
        }
        if cell.is_some() && !drops && w < fixed(&right, cw) + 6 {
            right = right_short(false);
        }
        (ci, words, said, level, right, short, last.get())
    };
    // The ETR stays only where it costs nothing but title cells past
    // [`DOING_MIN`] (and the word spelled out, and the age): the same chip,
    // extras, glyph (as drawn, the fallback's drop included) and full %
    // cell as without it, the title keeping its whole or DOING_MIN cells.
    // Else it is the first thing to go.
    let without = plan(false);
    let (ci, _, _, level, right, short, form) = match etr.as_ref() {
        Some(_) => {
            let with = plan(true);
            let keeps_rest = (with.0, with.2, with.3, with.5) == (without.0, without.2, without.3, without.5) && !with.5;
            let has = with.4.iter().any(|s| etr.as_ref().is_some_and(|x| *x == *s));
            if keeps_rest && has && w.saturating_sub(fixed(&with.4, chip_w(with.0))) >= least {
                with
            } else {
                without
            }
        }
        None => without,
    };
    // ASLEEP: the same right side again, the sleep icon in its word slot
    // (always: the title is what gives it its cells, cut two sooner).
    let right = if sleeps(a, word.as_ref()) {
        icon.set(true);
        match form {
            Right::Of(full, with_age, level, said, e) => right_of(full, with_age, level, said, e),
            Right::Short(with_cell) => right_short(with_cell),
        }
    } else {
        right
    };
    let (chip, cw) = (chips.get(ci).cloned(), chip_w(ci));
    let room = w.saturating_sub(fixed(&right, cw));
    // A two-line card's title too wide for its row wraps at a break between
    // words, the rest on a row of its own under it ([`title_wrap`]).
    let wrapped = if msg.is_some() && (cx.wrap || cx.would_wrap.is_some()) { title_wrap(&full, room) } else { None };
    if let Some(c) = cx.would_wrap.filter(|_| wrapped.is_some()) {
        c.set(true);
    }
    let wrapped = wrapped.filter(|_| cx.wrap);
    let strong = busy.is_some() || mine;
    let title = match &wrapped {
        Some((head, _)) => head.clone(),
        None => clip(&full, room),
    };
    let title = if strong { bold(title, "text") } else { seg(title, "text") };
    let mut left = vec![rail.clone(), seg(" ", "text")];
    if cx.b.on {
        let cap = if blinks(a, word.as_ref()) && blink_on(cx.now) {
            blink_cap(cx.b, a, bg, loud_card(a, cx))
        } else {
            cx.b.seg(a, space, bg, loud_card(a, cx))
        };
        left.extend([cap, seg(" ", "text")]);
    }
    if let Some(p) = pin.filter(|_| inline) {
        left.extend([p, seg(" ", "text")]);
    }
    left.push(title);
    // (The chip's cells on the row: past the margin and what is left of it.)
    let chip_x = margin(cx.w) + width(&left);
    left.extend(chip);
    left.extend(flag);
    // The client's own card: a full lavender cell down its right edge
    // (both rows), where no state rail ever is.
    let edge = |mut r: Vec<Seg>| {
        if edged {
            // (After the right side's own pad: the word never touches it.)
            r.push(seg(MINE, MINE_HUE));
        }
        r
    };
    let right = edge(right);
    let rw = width(&right);
    let span = if msg.is_none() && !short { extras(a, level, bg, dimc).1 } else { None };
    let first = tile_row(cx.w, bg, left, right).click(cx.w, go.clone());
    let mut first = diff_click(first, cx.w, rw, span, &a.window_id).covering([a]);
    if cw > 0 && chip_x + cw <= margin(cx.w) + inner(cx.w) {
        first.targets.insert(0, (chip_x as u16, (chip_x + cw) as u16, Target::Kids(a.window_id.clone())));
    }
    first.anim = doing || word.as_ref().is_some_and(Word::working);
    let sel = |rows: Vec<Row>| if a.selected { rows.into_iter().map(sel_row).collect() } else { rows };
    let Some(m) = msg else {
        // A one-line card's open family: its rows, or its strip, as the
        // rung allows ([`KidForm`]), as under a full card.
        let mut rows = vec![first];
        if expanded(a, cx) {
            match cx.kids {
                KidForm::Lines => rows.extend(a.family().into_iter().map(|k| kid_row(k, cx, bg, space, rail.clone(), edged, dimc))),
                KidForm::Strip => rows.push(kid_strip(a, cx, bg, rail, edged, dimc)),
                KidForm::Rows | KidForm::Fold => {}
            }
        }
        return sel(rows);
    };
    // Under the title (past the key-cap); without letters, indented anyway,
    // so a message never reads as another agent.
    let indent = if cx.b.on { lead - 1 } else { 3 };
    let faint = if mine { "overlay2" } else { PLACEHOLDER };
    let text: Vec<Seg> = match m {
        // A KEPT row that asks: its question, in the snooze's peach.
        _ if question => vec![seg("? ", BACK_HUE), bold(KEPT_ASK, BACK_HUE)],
        Says::Now(t) => vec![seg("› ", "blue"), seg(t, dimc)],
        Says::Prompt(p) => vec![seg(PROMPT_MARK, faint), seg(p, dimc)],
        Says::Said(m) => {
            let asks = matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed));
            vec![seg(m, if asks { "sub" } else { dimc })]
        }
        // Nothing to say yet: a faint placeholder, so the row never reads
        // as a broken card (the age stays where it is).
        Says::Nothing if a.cat.is_some() => vec![seg(placeholder(a), faint)],
        Says::Nothing => Vec::new(),
    };
    // (The words' cells: a `› ` / `> ` mark is not the text DOING_MIN keeps.)
    let mark = if text.len() > 1 { width(&text[..1]) } else { 0 };
    // A paused card's line under the title: a rate-limited one's own
    // ([`limit_line`]), else [`paused_line`].
    let below = |room: usize| match &a.limit {
        Some(l) => limit_line(l, &a.detail, cx.now, room, dimc),
        None => (paused_line(room, cx.resumes, dimc), None),
    };
    let tw = if word_below { width(&below(usize::MAX).0) } else { width(&text) - mark };
    // The stale-agent sweep's hint ([`stale_hint`]): on this second line only.
    let stale = a.stale(cx.now, cx.stale_after);
    // The right side: the extras ([`extras`]), the sweep's hint, the tag,
    // the age (after a ` ·` when a hint or tag stands before it).
    let right2 = |level: u8, form: usize, tag: Option<&str>, aged: bool| {
        let (mut r, span) = extras(a, level, bg, dimc);
        let hint = stale_hint(stale, form, bg, faint);
        let some = !r.is_empty() || hint.is_some();
        let mut dot = false;
        if let Some((h, d)) = hint {
            r.extend([seg(" ", "text"), h]);
            dot = d;
        }
        if let Some(t) = tag {
            if dot {
                r.push(seg(" ·", dimc));
            }
            r.push(seg(format!(" {}", clip(&sanitize(t), tag_w)), dimc));
            dot = true;
        }
        let age = age.as_ref().filter(|_| aged);
        if dot && age.is_some() {
            r.push(seg(" ·", dimc));
        }
        r.extend(age.iter().map(|ag| seg(format!(" {ag}"), dimc)));
        r.push(seg(" ", "text"));
        (edge(r), span, some)
    };
    // Richest first ([`GIVE_WAY`]): the file count goes, then the hint
    // shortens, then the badge goes, then the tag, then the hint; extras and
    // the hint only while the text keeps its whole or DOING_MIN cells, the
    // tag only while the text keeps TAG_ROOM.
    let room = |r: &[Seg]| inner(cx.w).saturating_sub(1 + indent + width(r));
    let (last, gone) = (EXTRA_LEVELS - 1, GIVE_WAY[GIVE_WAY.len() - 1].1 + 1);
    // (A kin tag, short of room: in the age's place, then short, with the
    // age and without; the extras and the hint give way to it first.)
    let kin_tries = kin_forms.iter().flat_map(|(t, aged)| {
        [(last, gone - 1, Some(t.as_str()), *aged), (last, gone, Some(t.as_str()), *aged)]
    });
    let tries = GIVE_WAY
        .map(|(l, f)| (l, f, tag_text.as_deref(), true))
        .into_iter()
        .chain(kin_tries)
        .chain([(last, gone - 1, None, true), (last, gone, None, true)]);
    // Its project leads the line ([`project_line`]): the title line has the
    // title alone. Its short form and separator (`pre`) come off the room
    // before the words are measured, so the extras, the hint and the tag
    // give way before the words go under it.
    let proj = project_of(a);
    let marks = !word_below && opens_with_mark(&text);
    let pre = project_pre(proj.as_deref(), tw > 0 || mark > 0, marks);
    let fits = |(r, _, some): &(Vec<Seg>, Option<(usize, usize)>, bool), t: Option<&str>| {
        let fit = 1 + indent + width(r) <= inner(cx.w);
        (!some || fit && room(r) >= pre + mark + tw.clamp(1, DOING_MIN)) && (t.is_none() || room(r) >= pre + TAG_ROOM)
    };
    let (r2, span, _) = tries
        .map(|(l, f, t, aged)| (right2(l, f, t, aged), t))
        .find(|(x, t)| fits(x, *t))
        .map_or_else(|| right2(last, gone, None, true), |(x, _)| x);
    // The harness mark under the letter (a pinned card's ⌥W digit sits
    // beside the letter on the first line, `inline`): on the title's own
    // second row when it wraps, the project's line then plainly indented.
    let rest = wrapped.as_ref().map(|(_, t)| {
        let l = mark_lead(a, rail.clone(), indent, cx.b.on);
        title_rest(cx.w, bg, l, t, strong, edge(vec![seg(" ", "text")]), go.clone())
    });
    let mut l2 = if rest.is_some() { vec![rail.clone(), seg(" ".repeat(indent), "text")] } else { mark_lead(a, rail.clone(), indent, cx.b.on) };
    let mut chip = None;
    if word_below {
        let mut r = room(&r2);
        if let Some(p) = &proj {
            // (The paused line's words, measured whole, decide the project's
            // form; then the line gets what the project leaves, or none
            // under its shortest form: `paused`, `limit` stay whole.)
            let least = width(&below(0).0);
            let pre: Vec<Seg> = project_line(p, below(usize::MAX).0, false, r, faint, least).into_iter().take(2).collect();
            let alone = pre.len() < 2;
            r = if alone { 0 } else { r.saturating_sub(width(&pre)) };
            l2.extend(pre);
        }
        if r > 0 || proj.is_none() {
            let (line, at) = below(r);
            // (The chip's cells on the row: past the margin, the rail/indent
            // and the project.)
            let x = margin(cx.w) + width(&l2);
            chip = at.map(|(x0, x1)| ((x + x0) as u16, (x + x1) as u16));
            l2.extend(line);
        }
    } else {
        match &proj {
            Some(p) => l2.extend(project_line(p, text, marks, room(&r2), faint, 3)),
            None => l2.extend(text),
        }
    }
    let rw = width(&r2);
    let mut second = diff_click(tile_row(cx.w, bg, l2, r2).click(cx.w, go), cx.w, rw, span, &a.window_id);
    if let Some((x0, x1)) = chip.filter(|&(_, x1)| usize::from(x1) <= margin(cx.w) + inner(cx.w)) {
        second.targets.insert(0, (x0, x1, Target::LimitResume(a.window_id.clone())));
    }
    // Its children, while its family is open: one live row each (Design
    // A), or the one-row strip on a tighter rung (Design B). Folded (the
    // default), the card's first row
    // stands for them ([`Row::covering`]); the rows under it cover nothing.
    let mut rows = vec![first];
    rows.extend(rest);
    rows.push(second);
    if expanded(a, cx) {
        match cx.kids {
            KidForm::Rows | KidForm::Lines => rows.extend(a.family().into_iter().map(|k| kid_row(k, cx, bg, space, rail.clone(), edged, dimc))),
            KidForm::Strip => rows.push(kid_strip(a, cx, bg, rail, edged, dimc)),
            KidForm::Fold => {}
        }
    }
    sel(rows)
}

/// The arrow before a nested child's title ([`kid_row`]) and in a family's
/// chip ([`kid_chips`]).
pub const KID_MARK: &str = "↳ ";

/// `a`'s family is OPEN in this frame: it has children folded under it
/// ([`Agent::nested`]) and a click opened them ([`Cx::open`]).
fn expanded(a: &Agent, cx: Cx) -> bool {
    !a.nested.is_empty() && cx.open.iter().any(|w| *w == a.window_id)
}

/// A parent card's FAMILY CHIP, after its title (teal; bold while the family
/// is open), richest first: ` ↳ 3 · 2 working` (how many children, how many
/// busy: `@agent_kids`, else the children folded here), ` ↳ 2/3`, ` ↳ 3`;
/// with none busy, ` ↳ 3` alone. A click on it opens or folds the family
/// ([`Target::Kids`]). Empty for a card with no children under it.
fn kid_chips(a: &Agent, open: bool) -> Vec<Seg> {
    if a.nested.is_empty() {
        return Vec::new();
    }
    let total = a.kids.map_or(a.nested.len() as u32, |k| k.total).max(1);
    let busy = a.kids_running().min(total);
    let mk = |t: String| if open { bold(t, "teal") } else { seg(t, "teal") };
    let mut v = Vec::new();
    if busy > 0 {
        v.push(mk(format!(" {KID_MARK}{total} · {busy} working")));
        v.push(mk(format!(" {KID_MARK}{busy}/{total}")));
    }
    v.push(mk(format!(" {KID_MARK}{total}")));
    v
}

/// A child's state as its kid row or strip pill says it: the mark, whether
/// its title is BRIGHT (working or asking), and whether its age follows.
/// Asking or failed: `◉ perm` / `◉ asks` / `✕ error` bold in the state's
/// colour (no age: the ask is what matters). Working: the blue spinner.
/// Paused: ⏸ (or the limit's mark). Finished: `✓`, green while its parent
/// has not collected the result (`@agent_spawn_result` ready, or an unseen
/// done), dim once read; idle with no finish yet (born, not started): a dim
/// `○`. Being closed, started, ... says that over any of them
/// ([`busy_word`]).
fn kid_state(k: &Agent, cx: Cx, dimc: Hue) -> (Seg, bool, bool) {
    if let Some(b) = busy_word(k, cx) {
        return (bold(format!("{} {}", b.glyph, b.word), b.hue), true, false);
    }
    match k.cat {
        Some(c @ (Cat::NeedsInput | Cat::Failed)) => {
            let w = cat_word(k, c);
            (bold(format!("{} {}", w.glyph, w.word), w.hue), true, false)
        }
        _ if k.in_flight || k.cat == Some(Cat::Working) => (bold(SPIN[cx.spin % SPIN.len()], "blue"), true, true),
        Some(c @ Cat::Paused) => {
            let w = cat_word(k, c);
            (bold(w.glyph, w.hue), false, true)
        }
        // (Working is the spinner above.)
        Some(Cat::Done | Cat::Idle | Cat::Working) => {
            let ready = k.result == "ready" || (k.result.is_empty() && k.cat == Some(Cat::Done));
            let finished = ready || k.result == "read" || k.detail_kind == "done";
            if ready {
                (bold("✓", "green"), false, true)
            } else if finished {
                (seg("✓", dimc), false, true)
            } else {
                (seg("○", dimc), false, true)
            }
        }
        None => (seg(" ", "text"), false, false),
    }
}

/// A child's state cell(s) on its kid row or strip pill, ASLEEP or not
/// ([`ASLEEP_ICON`], round 1's "a little icon, nothing else" rule): a
/// sleeping child (the library's asleep: idle, nothing running, its spawn
/// final) shows the quiet sleep icon in its dim `○`'s place; one whose
/// result is in shows the icon before its `✓` (still green while unread:
/// the result is what its parent needs). Title, cap, age, rail unchanged.
fn kid_sleep(k: &Agent, state: Seg, dimc: Hue) -> Vec<Seg> {
    if !(k.asleep && k.cat == Some(Cat::Idle)) || state.fg == Ink::Pal(BUSY_HUE) {
        return vec![state];
    }
    if state.text == "○" {
        return vec![seg(ASLEEP_ICON, dimc)];
    }
    vec![seg(ASLEEP_ICON, dimc), seg(" ", "text"), state]
}

/// A child's key-cap in its kid row: it holds no letter (the pool skips
/// children), so the cap speaks by its fill: SOLID in the state's colour
/// while it asks or failed, BLINKING to the working blue while it works
/// ([`blink_on`], as an agent card's cap), else the quiet tint of its
/// space's colour. While ⌥W is armed, the armed look.
fn kid_cap(k: &Agent, cx: Cx, space: Ink, bg: Ink) -> Seg {
    let text = k.letter.map_or_else(|| " ".repeat(BADGE_W), |c| c.cap());
    match k.cat {
        _ if cx.b.loud || busy_word(k, cx).is_some() => cx.b.seg(k, space, bg, false),
        Some(c @ (Cat::NeedsInput | Cat::Failed)) => block(text, "crust", cat_hue(c)),
        _ if (k.in_flight || k.cat == Some(Cat::Working)) && blink_on(cx.now) => block(text, "crust", cat_hue(Cat::Working)),
        _ => cx.b.seg(k, space, bg, false),
    }
}

/// A CHILD under its parent's full card while the family is open (Design
/// A, [`KidForm::Rows`]): ONE live row on the card's own colour with the
/// card's rail, so it reads as part of the card: the child's key-cap
/// ([`kid_cap`]), its depth's indent (2 cells a level past the first,
/// capped at 2 levels), `↳`, its one-cell harness mark ([`harness_mark`]),
/// its task (`@agent_spawn_task`, else its title: [`Agent::kid_title`]),
/// `text` while working or asking, dim once done; on the right its state
/// ([`kid_state`]) and age. A click goes to the child's pane
/// ([`Target::Go`]); the row covers nothing (the card's first row stands
/// for its children).
fn kid_row(k: &Agent, cx: Cx, bg: Ink, space: Ink, rail: Seg, edged: bool, dimc: Hue) -> Row {
    let (state, bright, aged) = kid_state(k, cx, dimc);
    let mut left = vec![rail, seg(" ", "text")];
    if cx.b.on {
        left.extend([kid_cap(k, cx, space, bg), seg(" ", "text")]);
    }
    let indent = 2 * usize::from(k.depth.max(1) - 1).min(2);
    if indent > 0 {
        left.push(seg(" ".repeat(indent), "text"));
    }
    left.extend([seg(KID_MARK, dimc), harness_mark(k, false), seg(" ", "text")]);
    let mut right = kid_sleep(k, state, dimc);
    if let Some(ag) = Some(age_of(k, cx)).filter(|g| aged && cx.ages() && !g.is_empty()) {
        right.push(seg(format!(" {ag}"), dimc));
    }
    right.push(seg(" ", "text"));
    if edged {
        right.push(seg(MINE, MINE_HUE));
    }
    let room = inner(cx.w).saturating_sub(width(&left) + width(&right));
    let ink = if bright || k.is_current { "text" } else { dimc };
    left.push(seg(clip(&sanitize(k.kid_title()), room), ink));
    let mut row = tile_row(cx.w, bg, left, right).click(cx.w, Target::Go { win: k.window_id.clone(), session: k.session.clone() });
    row.anim = kid_moves(k, cx);
    row
}

/// A child's row or pill draws a spinner: it works, or it is busy.
fn kid_moves(k: &Agent, cx: Cx) -> bool {
    k.in_flight || k.cat == Some(Cat::Working) || busy_word(k, cx).is_some()
}

/// An open family on ONE row (Design B, [`KidForm::Strip`]: the ladder's
/// rung before its children lose their rows): the card's rail, a teal `↳`
/// in the key-cap column (a click folds the family, [`Target::Kids`]), then
/// one pill per child in family order, its harness mark and its state
/// ([`kid_state`]: `✻ ⠋  ⬢ ✓  ✻ ◉ perm`), as many as fit and `+N` for the
/// rest. A click on a pill goes to that child; anywhere else to the parent.
/// Covers nothing (the card's first row stands for the family).
fn kid_strip(a: &Agent, cx: Cx, bg: Ink, rail: Seg, edged: bool, dimc: Hue) -> Row {
    let kids = a.family();
    let m = margin(cx.w);
    let mut left = vec![rail, seg(" ", "text")];
    let head_x = m + width(&left);
    left.push(seg(if cx.b.on { " ↳ " } else { "↳" }, "teal"));
    let head = (head_x, m + width(&left));
    left.push(seg(" ", "text"));
    let mut right = vec![seg(" ", "text")];
    if edged {
        right.push(seg(MINE, MINE_HUE));
    }
    let room = inner(cx.w).saturating_sub(width(&left) + width(&right));
    let more = |n: usize| format!("  +{n}");
    let mut used = 0;
    let mut spans = Vec::new();
    let mut shown = 0;
    let mut working = false;
    for (i, k) in kids.iter().enumerate() {
        let (state, ..) = kid_state(k, cx, dimc);
        let mut pill = vec![harness_mark(k, false), seg(" ", "text")];
        pill.extend(kid_sleep(k, state, dimc));
        let pw = width(&pill);
        let sep = if i > 0 { 2 } else { 0 };
        let rest = kids.len() - i - 1;
        let reserve = if rest > 0 { dwidth(&more(rest)) } else { 0 };
        if used + sep + pw + reserve > room {
            break;
        }
        if sep > 0 {
            left.push(seg("  ", "text"));
        }
        let x0 = m + width(&left);
        left.extend(pill);
        spans.push((x0, m + width(&left), Target::Go { win: k.window_id.clone(), session: k.session.clone() }));
        used += sep + pw;
        shown += 1;
        working |= kid_moves(k, cx);
    }
    if shown < kids.len() {
        left.push(seg(if shown == 0 { format!("+{}", kids.len()) } else { more(kids.len() - shown) }, dimc));
    }
    let mut row = tile_row(cx.w, bg, left, right);
    row.targets.push((head.0 as u16, head.1 as u16, Target::Kids(a.window_id.clone())));
    row.targets.extend(spans.into_iter().map(|(x0, x1, t)| (x0 as u16, x1 as u16, t)));
    let mut row = row.click(cx.w, Target::Go { win: a.window_id.clone(), session: a.session.clone() });
    row.anim = working;
    row
}

/// The HARNESS MARK ([`crate::model::Harness`]): which harness runs the
/// agent, its logo in its brand colour ([`crate::model::Harness::hue`]) on
/// the card's own colour (no cap fill: one background per card). `wide`:
/// the 3-cell form ([`crate::model::Harness::mark`]: the glyph and two
/// continuations, ONE segment so all three cells share fg, bg and
/// attributes, which WezTerm needs to ligate them into one 3-cell,
/// full-height logo); else the bare one-cell glyph.
fn harness_mark(a: &Agent, wide: bool) -> Seg {
    let text = if wide { a.harness.mark() } else { a.harness.glyph().to_string() };
    seg(text, a.harness.hue())
}

/// A full card's second-line lead (an agent card's, a NEEDS YOU card's):
/// the rail, a pad, then the harness mark ([`harness_mark`]) in the key-cap
/// column, its 3 cells exactly under the ` k ` cap (c3-c5), then pads to
/// `indent` (`rail` + `indent` cells in all, as the plain indent it
/// replaces). With no letter column the 3-cell mark sits a pad after the
/// rail when a pad still follows it before the text; else (the 3-cell
/// indent of a card without letters) the bare one-cell glyph does. A plain
/// window (no state) gets the plain indent.
fn mark_lead(a: &Agent, rail: Seg, indent: usize, letters: bool) -> Vec<Seg> {
    if a.cat.is_none() || indent < 3 {
        return vec![rail, seg(" ".repeat(indent), "text")];
    }
    // (pad, mark, pad): the wide mark needs a pad on both sides.
    let wide = letters || indent >= BADGE_W + 2;
    let w = if wide { BADGE_W } else { 1 };
    vec![rail, seg(" ", "text"), harness_mark(a, wide), seg(" ".repeat(indent - 1 - w), "text")]
}

/// A pinned card's digit as a key-cap (` 1 `, [`BADGE_W`] wide): ⌥W then
/// that digit goes there (spaces.conf's `jump` table, like the letters).
/// The digit bold `text` on a neutral cap (overlay at 30% over the card),
/// the letter's quiet twin without a space colour: it is a key, not a place.
/// While ⌥W's table is armed (`loud`) it inverts with every letter cap
/// ([`ARMED`]). The PINNED header says `⌥W 1-3`.
fn pin_cap(n: u8, card: Ink, loud: bool) -> Seg {
    if loud {
        block(format!(" {n} "), ARMED.0, ARMED.1)
    } else {
        block(format!(" {n} "), "text", over(Ink::Pal("overlay"), 30, card))
    }
}

/// A second line's tag ([`agent_rows`]) is at most this many cells, and
/// goes when the line's text would keep fewer than [`TAG_ROOM`].
const TAG_W: usize = 10;
/// A kin tag's cells at most ([`Agent::kin_tag`]): `↳ (parent gone)` whole.
const KIN_W: usize = 18;
const TAG_ROOM: usize = 10;

/// A space's counts: the idle glyph's `overlay` lifted to `dimc` (the dim
/// of what they sit on).
fn surface_counts(c: &Counts, dimc: Hue) -> Vec<Seg> {
    count_segs(c).into_iter().map(|s| if s.fg == Ink::Pal("overlay") { Seg { fg: Ink::Pal(dimc), ..s } } else { s }).collect()
}

/// A space's counts as its header and its dock row say them
/// ([`surface_counts`]), then, when any of its windows came back from a
/// snooze ([`Space::back`]: agents and shells), how many: `󰀠N` in peach
/// ([`BACK_HUE`]) after the state counts (`◐1 ○2 󰀠1`). Those agents are
/// still counted by their state too: the mark is not a state.
fn space_counts(sp: &Space, dimc: Hue) -> Vec<Seg> {
    let mut v = surface_counts(&sp.counts, dimc);
    if sp.back > 0 {
        if !v.is_empty() {
            v.push(seg(" ", "text"));
        }
        v.push(seg(format!("{BACK_GLYPH}{}", sp.back), BACK_HUE));
    }
    v
}

/// A space's ⌘N number as its chip says it (` 2 `; blank past 9 or unset).
fn space_num(sp: &Space) -> String {
    sp.index.filter(|n| (1..=9).contains(n)).map_or(" ".to_string(), |n| n.to_string())
}

/// What stands where a PENDING space's name goes ([`Space::pending`]), dim
/// and italic: the space is being made.
pub const CREATING: &str = "creating…";

/// A pending space whose claude works: its header shows the spinner.
fn pending_spins(sp: &Space) -> bool {
    sp.pending.is_some() && sp.counts.get(Cat::Working) > 0
}

/// What a click on a space (its header, its dock row or chip) does: its
/// home ([`Target::Session`]), or a pending space's popup ([`Target::Pending`]).
fn space_target(sp: &Space) -> Target {
    match &sp.pending {
        Some(win) => Target::Pending(win.clone()),
        None => Target::Session(sp.name.clone()),
    }
}

/// The ink a space's name is bold in on a dark surface: its colour, or
/// `text` for a dark `@space_color` that would not read.
fn name_ink(ink: Ink) -> Ink {
    if ink_on(ink) == Ink::Pal("crust") {
        ink
    } else {
        Ink::Pal("text")
    }
}

/// A space's header in the agents section (herdr's statusline module): on
/// the canvas, ` N ` solid in the space's colour (dark ink, the one fill of
/// the group), the name bold in that colour, its branch dim when there is
/// room, its counts on the right, where a card's end ([`space_counts`]: the
/// windows back from a snooze, `󰀠N`, after them). The client's space
/// is a BAND ([`band`]: its colour washed over the card's columns) with a
/// `▌` in its colour at the very edge, the branch and idle count lifted to
/// `sub`, so "where am I" reads at a glance and the band never melts into
/// the card under it. The header IS the space's HOME (no home row is
/// listed): a click goes to the home window, and while the client is ON
/// its home the header gets the client's own lift instead of the band
/// (`tile_me`, and a full lavender cell down its right edge, as the
/// client's own agent card). Collapsed, it stands for all its agents.
/// (Never red: the header keeps the colour its agents' key-caps wear.)
///
/// A PENDING space's header ([`Space::pending`]): ` N ` solid in the colour
/// it will have, then [`CREATING`] dim italic where the name goes (nothing
/// is there yet) and, while its claude works, the blue spinner after it
/// (the row animates; its counts then say nothing more). A click opens the
/// claude's popup ([`Target::Pending`]).
fn group_header(sp: &Space, cx: Cx, collapsed: bool) -> Row {
    let w = cx.w;
    let ink = space_colour(sp);
    let m = margin(w);
    let mine = sp.home.is_some() && sp.home.as_deref() == cx.cur;
    let here = sp.is_current || mine;
    let dimc = if here { "sub" } else { "overlay2" };
    let spin = pending_spins(sp).then(|| SPIN[cx.spin % SPIN.len()]);
    // A space Mack has not prompted for days: the age, dim, before its
    // counts, and the whole header dimmed ([`stale_space`]).
    let stale = if here { None } else { stale_space(sp, cx) };
    let mut right = Vec::new();
    if let Some(age) = &stale {
        right.push(seg(age.clone(), "overlay"));
    }
    let counts = if spin.is_none() { space_counts(sp, dimc) } else { Vec::new() };
    let counts_w = width(&counts);
    if !right.is_empty() && !counts.is_empty() {
        right.push(seg(" ", "text"));
    }
    right.extend(counts);
    // A DORMANT space's fold chip: `▸` folded (a click keeps it open), `▾`
    // kept open by hand (a click lets it fold again). Only where folding is
    // the dormancy's, never on a space folded for rows ([`dormant_eligible`]).
    let chevron = dormant_eligible(sp, cx).then_some(if sp.open { FOLD_OPEN } else { FOLD_SHUT });
    if let Some(c) = chevron {
        if !right.is_empty() {
            right.push(seg(" ", "text"));
        }
        right.push(bold(c, dimc));
    }
    if !right.is_empty() {
        // (A cell between a name cut short and its counts.)
        right.insert(0, seg(" ", "text"));
    }
    // The fold chip's cells: the counts and the chevron (the age before them
    // and the pad after are the header's), counted from the right edge.
    let chip_w = chevron.map_or(0, |c| counts_w + usize::from(counts_w > 0) + dwidth(c));
    right.push(seg(" ", "text"));
    if mine && cx.seconds() {
        // (After the right side's own pad, where an own card's edge is.)
        right.push(seg(MINE, MINE_HUE));
    }
    let num = format!(" {} ", space_num(sp));
    let mut left = if stale.is_some() {
        // Dimmed: the number a quiet chip (its colour on a tint, as a quiet
        // key-cap), the name in the canvas's dim ink.
        vec![Seg { bold: true, ..on(num, ink, tint(ink, CAP_TINT)) }, seg(" ", "text")]
    } else {
        vec![block(num, ink_on(ink), ink), seg(" ", "text")]
    };
    if sp.pending.is_some() {
        left.push(italic(CREATING, dimc));
        left.extend(spin.map(|g| bold(format!(" {g}"), cat_hue(Cat::Working))));
    } else if stale.is_some() {
        left.push(bold(sanitize(&sp.name), LABEL));
    } else {
        left.push(bold(sanitize(&sp.name), name_ink(ink)));
    }
    if !sp.branch.is_empty() {
        let br = format!("  \u{e0a0} {}", sanitize(&sp.branch));
        if width(&left) + dwidth(&br) + width(&right) < inner(w) {
            left.push(seg(br, dimc));
        }
    }
    // The space's home: [`crate::actions::space_landing`]; a pending
    // space's claude: its popup.
    let target = space_target(sp);
    let bg = if mine { Ink::Pal(MINE_BG) } else { band(ink) };
    // The home in prefix v's selection: the header a solid mauve tile like
    // any selected card ([`sel_row`]).
    let sel = sp.agents.iter().chain(&sp.plain).any(|a| a.home && a.selected);
    let mut row = if here || sel { tile_row(w, bg, left, right) } else { Row::new([vec![bare(m)], fit(inner(w), left, right, None), vec![bare(m)]].concat()) };
    if here && m > 0 {
        row.segs[0] = Seg { bg: Some(Ink::Canvas), ..seg(RAIL_HEAVY, ink) };
    }
    if sel {
        row = sel_row(row);
    }
    // The fold chip first (a cell's first target wins), then the home.
    let end = m + inner(w);
    let chip_w = chip_w.min(end.saturating_sub(m + 1));
    if chip_w > 0 {
        // (The pad after the chevron is the right side's last cell before
        // the margin: the chip ends one cell short of `end`.)
        let x1 = end - 1;
        row.targets.push(((x1 - chip_w) as u16, x1 as u16, Target::Fold(sp.name.clone())));
    }
    let mut row = row.click(w, target);
    row.anim = spin.is_some();
    if collapsed {
        row.covering(&sp.agents)
    } else {
        row
    }
}

/// The fewest cells a title keeps in the pressure line ([`fold_row`]) before
/// its agent goes to its letter alone: `Not…`.
const FOLD_NAME_MIN: usize = 4;

/// `○○ 2 idle · k Notch Tasks, j Lost suit…`: a space's idle agents in one
/// line, a one-row tile on `bg`, for the ladder's idle-folding steps (row
/// pressure) only. Each name after its LETTER, bold in its space's key-cap
/// colour (`space`), so ⌥W + letter reaches it; a click on a name (its
/// letter included) goes to that agent ([`Target::Go`], right / middle as
/// its card), anywhere else on the line opens the menu's Idle tab. It
/// starts in the key-cap column (with letters; else the title column).
/// Short of room every LETTER stays and a title shows WHOLE or not at all
/// (its letter alone; with no letter it is only counted), the first ones
/// first. Only where not one fits whole is the first cut with `…`.
fn fold_row(idle: &[&Agent], cx: Cx, bg: Ink, space: Ink) -> Row {
    let k = idle.len();
    let lead = format!("{}{} {k} idle · ", " ".repeat(fold_indent(cx)), "○".repeat(k.min(4)));
    fold_line(idle, cx, bg, &|_| space, lead)
}

/// Where a folded line's words start ([`fold_row`]): the key-cap column
/// with letters, else the title column.
fn fold_indent(cx: Cx) -> usize {
    if cx.b.on { 2 } else { cx.b.lead() }
}

/// [`fold_row`]'s line after its `lead` words: each agent's letter bold in
/// its own space's key-cap colour (`ink`), its title whole or left out.
fn fold_line(idle: &[&Agent], cx: Cx, bg: Ink, ink: &dyn Fn(&Agent) -> Ink, lead: String) -> Row {
    let k = idle.len();
    let m = margin(cx.w);
    // (The right pad's cell is not the names'.)
    let end = m + inner(cx.w).saturating_sub(1);
    let letter = |a: &Agent| a.letter.filter(|_| cx.b.on).map(|l| l.to_string());
    let titles: Vec<String> = idle.iter().map(|a| short_title(a)).collect();
    // The fixed cells: each letter and its pad, the `, ` after it.
    let fixed = idle.iter().map(|a| letter(a).map_or(0, |l| dwidth(&l) + 3)).sum::<usize>();
    // (The last item has no `, ` after it.)
    let mut room = (end + 2).saturating_sub(m + dwidth(&lead) + fixed);
    // Each title's cells: whole, the first ones first, or none.
    let mut budgets: Vec<usize> = Vec::with_capacity(k);
    for (a, t) in idle.iter().zip(&titles) {
        let need = dwidth(t) + if letter(a).is_some() { 0 } else { 2 };
        let fits = need <= room;
        budgets.push(if fits { dwidth(t) } else { 0 });
        room -= if fits { need } else { 0 };
    }
    // Not one whole: the first is cut to what is left.
    if budgets.iter().all(|b| *b == 0) && !idle.is_empty() {
        let left = room.saturating_sub(if letter(idle[0]).is_some() { 0 } else { 2 });
        budgets[0] = if left >= FOLD_NAME_MIN { left.min(dwidth(&titles[0])) } else { 0 };
    }
    let mut x = m + dwidth(&lead);
    let mut left = vec![seg(lead, dim(true))];
    let mut spans: Vec<(usize, usize, &Agent)> = Vec::new();
    for (a, (t, &b)) in idle.iter().zip(titles.iter().zip(&budgets)) {
        let l = letter(a);
        if b == 0 && l.is_none() {
            continue;
        }
        if !spans.is_empty() {
            left.push(seg(", ", dim(true)));
            x += 2;
        }
        let x0 = x;
        if let Some(l) = &l {
            let l = if b > 0 { format!("{l} ") } else { l.clone() };
            x += dwidth(&l);
            left.push(bold(l, name_ink(ink(a))));
        }
        if b > 0 {
            let t = clip(t, b);
            x += dwidth(&t);
            left.push(seg(t, "sub"));
        }
        spans.push((x0, x, a));
    }
    let mut row = tile_row(cx.w, bg, left, vec![seg(" ", "text")]);
    // (One the row's own clip cut short still clicks.)
    for (x0, x1, a) in spans.into_iter().filter(|s| s.0 < end) {
        row.targets.push((x0 as u16, x1.min(end) as u16, Target::Go { win: a.window_id.clone(), session: a.session.clone() }));
    }
    // The menu's Idle tab: just the idle agents.
    row.click(cx.w, Target::Menu(Some("idle"))).covering(idle.iter().copied())
}

/// An agent out of mind ([`aged`]) under an open header: ONE row, the
/// ladder's one-line card ([`agent_rows`] without its second line: the rail
/// or indent, its letter's key-cap, its title, its age), at every height.
/// The title comes first: no diff badge takes its cells (the age goes
/// before the title is clipped). A click goes to the agent as on its card.
fn aged_row(a: &Agent, cx: Cx, k: usize, space: Ink) -> Vec<Row> {
    let mut quiet = a.clone();
    quiet.insight = None;
    agent_rows(&quiet, cx, false, k, space, None)
}

/// `… N more`: the agents nothing above has room for (`spaces`: how many
/// spaces they come from; 0: all of them, `… N agents`).
fn more_row(w: usize, agents: &[&Agent], spaces: usize) -> Row {
    let n = agents.len();
    let text = match spaces {
        0 => format!(" … {n} agents"),
        1 => format!(" … {n} more"),
        _ => format!(" … {n} more in {spaces} spaces"),
    };
    // The menu's All tab: the hidden agents may be idle, which Active omits.
    dim_line(w, &text).click(w, Target::Menu(Some("all"))).covering(agents.iter().copied())
}

/// `… N empty spaces`: the bare spaces' headers the agents section has no
/// room for. Words, not a button: there is nothing of theirs to open, and
/// the dock lists each of them.
fn empty_spaces_row(w: usize, n: usize) -> Row {
    dim_line(w, &format!(" … {n} empty space{}", if n == 1 { "" } else { "s" }))
}

/// An agent's identity across frames: (session, window id).
type Key<'a> = (&'a str, &'a str);

fn key(a: &Agent) -> Key<'_> {
    (&a.session, &a.window_id)
}

// ---------------------------------------------------------------- dormant spaces

/// A dormant space's fold chip: folded (a click keeps it open) / kept open
/// by hand (a click lets it fold again).
pub const FOLD_SHUT: &str = "▸";
pub const FOLD_OPEN: &str = "▾";

/// How long a space may go without a prompt from Mack before its header
/// dims and shows the age ([`stale_space`]): two days.
pub const STALE_SPACE: i64 = 2 * 86_400;

/// Seconds since Mack last prompted `t` at the frame's clock
/// ([`crate::bands::unprompted`]); None: FRESH, never old.
fn unprompted(t: Option<i64>, cx: Cx) -> Option<i64> {
    crate::bands::unprompted(t, cx.now)
}

/// The space could fold as DORMANT ([`crate::bands::dormant_eligible`]).
fn dormant_eligible(sp: &Space, cx: Cx) -> bool {
    crate::bands::dormant_eligible(sp, cx.rules())
}

/// The space is folded as DORMANT ([`crate::bands::dormant`]): its header
/// and counts alone (the collapsed form), whatever the rows.
fn dormant(sp: &Space, cx: Cx) -> bool {
    crate::bands::dormant(sp, cx.rules())
}

/// A space Mack has not prompted for [`STALE_SPACE`] or more, with nothing
/// live in it (no agent working, asking, failed or done, no window back
/// from a snooze): its age (`3d`),
/// for a dimmed header. A hint only, nothing is done to it. Never a pending
/// space, never a fresh one, never with `@space_fold_hours` 0 (that turns
/// the whole recency fold off, this nudge with it).
fn stale_space(sp: &Space, cx: Cx) -> Option<String> {
    let live = [Cat::Working, Cat::NeedsInput, Cat::Failed, Cat::Done].iter().any(|&c| sp.counts.get(c) > 0)
        || sp.agents.iter().any(|a| a.busy_at(cx.now).is_some());
    if cx.fold_after <= 0 || sp.pending.is_some() || live || listed_back(sp, cx) > 0 || sp.agents.iter().any(|a| a.attention || a.in_flight) {
        return None;
    }
    unprompted(sp.thread_at, cx).filter(|&q| q >= STALE_SPACE).map(|_| crate::text::ago(sp.thread_at, cx.now))
}

/// An idle agent out of mind: idle (its state stamp) and not prompted by
/// Mack ([`Agent::prompted_at`]: its `@thread_at`, else its state stamp)
/// for `fold_after`. It is ONE line ([`aged_row`]) at EVERY height, not
/// only when rows run short. Never
/// the client's window, a prompt just answered, a turn just done, nor one
/// with work out, nor one the stale sweep says has UNSAVED WORK
/// ([`Agent::stale`]: its card's `unsaved work` hint is a risk worth
/// seeing; a `close?` one goes to one line, the softer close), nor one back
/// from a snooze ([`marked`]: its `󰀠 back` card).
fn aged(a: &Agent, cx: Cx) -> bool {
    let old = |t: Option<i64>| unprompted(t, cx).is_some_and(|q| q >= cx.fold_after);
    cx.fold_after > 0
        && a.cat == Some(Cat::Idle)
        && !a.is_current
        && !a.in_flight
        && !stays(a)
        && old(a.since)
        && old(a.prompted_at())
        && a.stale(cx.now, cx.stale_after) != Some(Stale::Unsaved)
}

/// With `fold` (the ladder's idle-folding steps, row pressure), a space's
/// idle agents go into its one idle line ([`fold_row`]), when there are 2+
/// of them (never the client's window, never one back from a snooze:
/// [`marked`], nor one being parked, opened, ...; a gate Mack has seen but not
/// answered is needs-you, never idle)
/// → (shown in place, folded). Without, none (an agent out of mind is its
/// own one-line row: [`aged_row`]).
fn split_idle<'a>(sp: &'a Space, fold: bool, cx: Cx) -> (Vec<&'a Agent>, Vec<&'a Agent>) {
    split_idle_by(&sp.agents, |a| a, fold, cx)
}

/// [`split_idle`] over any list of `items` holding agents (a space band's
/// cards, [`crate::bands::Card`]), each `agent(item)`.
fn split_idle_by<'a, T>(items: &'a [T], agent: impl Fn(&T) -> &Agent, fold: bool, cx: Cx) -> (Vec<&'a T>, Vec<&'a T>) {
    let foldable = |a: &Agent| fold && a.cat == Some(Cat::Idle) && !a.is_current && !stays(a) && a.busy_at(cx.now).is_none();
    let (idle, shown): (Vec<&T>, Vec<&T>) = items.iter().partition(|t| foldable(agent(t)));
    if idle.len() >= 2 {
        (shown, idle)
    } else {
        (items.iter().collect(), vec![])
    }
}

/// A space's agent cards in window-index order (the folded line last),
/// stacked edge to edge (no pads: consecutive cards alternate the zebra's
/// two shades, [`shade`], afresh under each space's header, so each card is
/// one colour and the next another); the agents in `two` get their second
/// line, an agent out of mind ([`aged`]) never (its one row, [`aged_row`]).
/// Then its shells ([`shells_of`]), one row each ([`shell_row`]); with
/// `fold` (the steps that fold the idle agents), two or more of them in one
/// line ([`shells_line`]).
fn group_rows(sp: &Space, cx: Cx, two: &[Key], fold: bool) -> Vec<Row> {
    let (shown, idle) = split_idle(sp, fold, cx);
    let ink = space_colour(sp);
    let mut rows: Vec<Row> = Vec::new();
    for (k, a) in shown.iter().enumerate() {
        if aged(a, cx) {
            rows.extend(aged_row(a, cx, k, ink));
        } else {
            rows.extend(agent_rows(a, cx, two.contains(&key(a)), k, ink, None));
        }
    }
    if !idle.is_empty() {
        // The zebra goes on: the fold is the next card.
        rows.push(fold_row(&idle, cx, shade(shown.len()), ink));
    }
    let shells = shells_of(sp, cx.shells);
    if fold && shells.len() >= 2 {
        rows.push(shells_line(&shells, cx, ink));
    } else {
        rows.extend(shells.iter().map(|s| shell_row(s, cx, ink)));
    }
    rows
}

/// A space's agents in `room` rows: all of them one line each if they fit
/// (and as many of its shells as fit after them), else the `room - 1` that
/// matter most ([`promotion_rank`], kept in list order) and a `… N more`
/// line for the rest.
fn partial_rows(sp: &Space, cx: Cx, room: usize) -> Vec<Row> {
    let ink = space_colour(sp);
    if sp.agents.len() <= room {
        let mut rows: Vec<Row> = sp.agents.iter().enumerate().flat_map(|(k, a)| agent_rows(a, cx, false, k, ink, None)).collect();
        let left = room - rows.len();
        rows.extend(shells_of(sp, cx.shells).into_iter().take(left).map(|s| shell_row(s, cx, ink)));
        return rows;
    }
    let mut ranked: Vec<usize> = (0..sp.agents.len()).collect();
    ranked.sort_by_key(|&k| promotion_rank(&sp.agents[k], cx.now));
    let mut keep = ranked[..room - 1].to_vec();
    keep.sort_unstable();
    let mut rows: Vec<Row> = keep.iter().enumerate().flat_map(|(n, &k)| agent_rows(&sp.agents[k], cx, false, n, ink, None)).collect();
    let rest: Vec<&Agent> = (0..sp.agents.len()).filter(|k| !keep.contains(k)).map(|k| &sp.agents[k]).collect();
    rows.push(more_row(cx.w, &rest, 1));
    rows
}

/// Which agents a collapsed space keeps first, when its rows run short:
/// attention, then in flight (or being parked, opened, ...), then the client's window, then any with a
/// message (a turn just done among them), then one back from a snooze
/// (WEAK attention, a tier under done: [`marked`]); ties in list order.
fn promotion_rank(a: &Agent, now: f64) -> u8 {
    if a.attention {
        0
    } else if a.in_flight || a.busy_at(now).is_some() {
        1
    } else if a.is_current {
        2
    } else if message(a, now).is_some() {
        3
    } else if stays(a) {
        4
    } else {
        5
    }
}

/// The spaces the agents section draws in the scope, in [`space_order`]
/// ([`crate::bands::groups`]): what the accounting walks.
fn groups(view: &ViewModel) -> Vec<&Space> {
    crate::bands::groups(view)
}

/// Nothing to list under a space's header: no agent, no shell
/// ([`crate::bands::bare_group`]).
fn bare_group(view: &ViewModel, sp: &Space) -> bool {
    crate::bands::bare_group(view, sp)
}

/// The spaces the agents section draws in the frame's scope, and the ones
/// it counts on its `… K quiet spaces` line instead: [`bands`]' space bands
/// and its quiet line ([`View::Spaces`]; every space band's members are its
/// space's agents and [`shells_of`], so a group draws its space).
fn scope_groups<'a>(view: &'a ViewModel, cx: Cx) -> (Vec<&'a Space>, Vec<&'a Space>) {
    let bs = bands(view, View::Spaces, cx.rules());
    (crate::bands::space_bands(&bs).into_iter().map(|b| b.space).collect(), crate::bands::quiet_spaces(&bs))
}

/// ` … K quiet spaces`: active scope's dormant spaces, each a header in all
/// scope. It stands for their agents; a click is the scope's next step
/// (all spaces, where they are listed).
fn quiet_row(w: usize, quiet: &[&Space]) -> Row {
    let n = quiet.len();
    let agents = quiet.iter().flat_map(|g| g.agents.iter());
    dim_line(w, &format!(" … {n} quiet space{}", if n == 1 { "" } else { "s" })).click(w, Target::Scope).covering(agents)
}

/// The agents section's rows when every agent (and shell) is on one line,
/// nothing folded or collapsed for rows: only what folds at every step
/// does (a dormant space its header alone; an agent out of mind is one
/// line anyway), each group exactly as [`group_rows`] lays it out one line
/// each: what step 4 leaves the agents before NEEDS YOU gets the rest.
/// (The bare spaces' headers are gone by then: [`agents_section`] drops
/// them before anything else; with nothing else to list, the words are
/// back.) Active scope's quiet line counts too.
fn agents_one_line(view: &ViewModel, cx: Cx) -> usize {
    // (DESK folded, as every step past its own keeps it: [`desk`].)
    let dcards = crate::bands::desk_cards(view);
    let pins = top_one_line(view) + desk::block(view, cx, &dcards, desk::least(&desk::rank(&dcards, cx))).len();
    let (groups, quiet) = scope_groups(view, cx);
    let quiet = usize::from(!quiet.is_empty());
    let space = view.scope.session.is_some();
    if groups.iter().all(|g| bare_group(view, g)) {
        return pins + 2 + usize::from(space) + quiet;
    }
    let full = groups.iter().filter(|g| !bare_group(view, g));
    let rows = |g: &Space| if dormant(g, cx) { 1 } else { 1 + group_rows(g, cx, &[], false).len() };
    pins + 1 + quiet + full.map(|g| rows(g)).sum::<usize>()
}

/// A space header in the agents section ([`group_header`]: the whole row
/// switches to its space; nothing else there does but a dormant space's
/// fold chip, [`Target::Fold`], the one other target it may carry).
fn is_group_header(r: &Row, w: usize) -> bool {
    match r.targets.as_slice() {
        [(0, x1, Target::Session(_) | Target::Pending(_))] | [(_, _, Target::Fold(_)), (0, x1, Target::Session(_))] => {
            usize::from(*x1) == w
        }
        _ => false,
    }
}

/// DESK's header ([`desk::header`]): ` DESK` on the canvas, no click, no
/// one covered.
fn is_desk_header(r: &Row) -> bool {
    r.bg.is_none() && r.targets.is_empty() && r.covers.is_empty() && !r.pinned && r.text().starts_with(" DESK")
}

/// A blank canvas row that does nothing and stands for no one (a gap).
fn is_blank(r: &Row) -> bool {
    r.bg.is_none() && r.targets.is_empty() && r.covers.is_empty() && r.text().trim().is_empty()
}

/// Where an agents section wants a gap that it does not have: above each
/// space header but the first, and above the AGENTS header under the
/// PINNED block.
fn gap_spots(rows: &[Row], w: usize) -> Vec<usize> {
    let mut seen = false;
    let mut v = Vec::new();
    for (y, r) in rows.iter().enumerate() {
        // (DESK's header heads the first group: [`desk`].)
        if is_group_header(r, w) || is_desk_header(r) {
            if seen {
                v.push(y);
            }
            seen = true;
        } else if y > 0 && rows[y - 1].pinned && !r.pinned && !is_blank(r) {
            v.push(y);
        }
    }
    v.retain(|&y| !is_blank(&rows[y - 1]));
    v
}

/// How many headers in an agents section lack their gap ([`gap_spots`]).
fn group_gaps(rows: &[Row], w: usize) -> usize {
    gap_spots(rows, w).len()
}

/// The agents section with a gap above each space header but the first,
/// and under the PINNED block (spare rows spent on spacing, whatever the
/// agents' step).
fn spaced_groups(rows: Vec<Row>, w: usize) -> Vec<Row> {
    let spots = gap_spots(&rows, w);
    let mut out: Vec<Row> = Vec::with_capacity(rows.len() + spots.len());
    for (y, r) in rows.into_iter().enumerate() {
        if spots.contains(&y) {
            out.push(Row::blank(w));
        }
        out.push(r);
    }
    out
}

/// The PINNED block's header: ` PINNED` like the other section labels; on
/// the right the keys that reach them as a herdr-style hint (`⌥W` bold
/// blue, as AGENTS' `⌥⇧V`, then the digits dim: `⌥W 1-3`, `⌥W 1` for one;
/// none when no pin holds a key), then the pin glyph and how many, dim (a
/// pin asks for nothing). Too narrow for both, the count stays.
fn pinned_header(pins: &[Agent], w: usize) -> Row {
    let keys = pins.iter().filter_map(|a| a.pin_key).max();
    let mut right = Vec::new();
    match keys {
        Some(1) => right.extend([bold("⌥W", "blue"), seg(" 1", LABEL)]),
        Some(k) => right.extend([bold("⌥W", "blue"), seg(format!(" 1-{k}"), LABEL)]),
        None => {}
    }
    let count = format!("{} {}", crate::pins::GLYPH, pins.len());
    right.push(seg(if keys.is_some() { format!("  {count}") } else { count.clone() }, LABEL));
    if keys.is_some() && dwidth(" PINNED") + width(&right) + 2 > w {
        right = vec![seg(count, LABEL)];
    }
    Row { pinned: true, ..section_header(w, "PINNED", right) }
}

/// The PINNED block: its header, then each pinned agent ([`ViewModel::pinned`],
/// pin order) as its own card, exactly as in its space (letter, state, the
/// client's lift, clicks), the zebra afresh under the header, the agents in
/// `two` on two lines; out of its space's group, its second line names the
/// space (dim, before the age), and its key-cap wears the space's colour as
/// everywhere. Never folded: a pin says "keep this in view". Empty when
/// nothing is pinned.
fn pin_block(view: &ViewModel, cx: Cx, two: &[Key]) -> Vec<Row> {
    let pins: Vec<Agent> = view.pinned.iter().filter(|a| !a.is_kept()).cloned().collect();
    let mut rows = if pins.is_empty() { Vec::new() } else { vec![pinned_header(&pins, cx.w)] };
    for (k, a) in pins.iter().enumerate() {
        // (A pending space's claude: its space has no name yet.)
        let tag = if a.pending.is_some() { CREATING } else { &a.session };
        let cards = agent_rows(a, cx, two.contains(&key(a)), k, space_ink(view, a), Some(tag));
        rows.extend(cards.into_iter().map(|r| Row { pinned: true, ..r }));
    }
    // KEPT, right under it ([`kept_block`]).
    rows.extend(kept_block(view, cx, two));
    rows
}

/// A KEPT row's question on its second line ([`KeptForm::Asking`]).
pub const KEPT_ASK: &str = "still need this?";
/// The question beside the title of a one-line asking row.
pub const KEPT_ASK_SHORT: &str = "still need?";

/// KEPT's header: ` KEPT` like PINNED, and on the right how many (dim; in
/// peach and bold, `? N` before it, while any asks).
fn kept_header(kept: &[&Agent], asking: usize, w: usize) -> Row {
    let mut right = Vec::new();
    if asking > 0 && dwidth(" KEPT") + 8 <= w {
        right.extend([bold(format!("? {asking}"), BACK_HUE), seg("  ", LABEL)]);
    }
    right.push(seg(kept.len().to_string(), LABEL));
    Row { pinned: true, ..section_header(w, "KEPT", right) }
}

/// A row's go-to clicks ON window `win` made `t` (an asking KEPT card: its
/// question's menu). Its children's rows and pills keep their own clicks.
fn retarget(mut row: Row, win: &str, t: &Target) -> Row {
    for (_, _, x) in row.targets.iter_mut().filter(|(_, _, x)| matches!(x, Target::Go { win: w, .. } if w == win)) {
        *x = t.clone();
    }
    row
}

/// The KEPT block, right under PINNED ([`pin_block`] draws both): its
/// header, then each kept agent (the rest of [`ViewModel::pinned`], keep
/// order) as a pinned card is drawn (no ⌥W digit: a kept tab has none),
/// its age slot `kept 2d`; an ASKING one ([`crate::view::Agent::kept_asking`])
/// in the highlighted form ([`KeptForm::Asking`]), a click its menu. Empty
/// when nothing is kept.
fn kept_block(view: &ViewModel, cx: Cx, two: &[Key]) -> Vec<Row> {
    let kept: Vec<&Agent> = view.kept().collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let asks = |a: &Agent| a.kept_asking(cx.now, view.kept_ask);
    let mut rows = vec![kept_header(&kept, kept.iter().filter(|a| asks(a)).count(), cx.w)];
    for (k, a) in kept.into_iter().enumerate() {
        let tag = if a.pending.is_some() { CREATING } else { &a.session };
        let form = if asks(a) { KeptForm::Asking } else { KeptForm::Kept };
        let cards = agent_rows(a, Cx { kept: form, ..cx }, two.contains(&key(a)), k, space_ink(view, a), Some(tag));
        let ask = Target::Kept(a.window_id.clone());
        rows.extend(cards.into_iter().map(|r| {
            let r = if form == KeptForm::Asking { retarget(r, &a.window_id, &ask) } else { r };
            Row { pinned: true, ..r }
        }));
    }
    rows
}

/// The rows of the top block on one line each (PINNED, then KEPT): a
/// header and a row per agent, each section only when it lists any.
fn top_one_line(view: &ViewModel) -> usize {
    let kept = view.kept().count();
    let pins = view.pinned.len() - kept;
    (if pins > 0 { 1 + pins } else { 0 }) + if kept > 0 { 1 + kept } else { 0 }
}

/// The top block's agents (PINNED's and KEPT's) none of `rows` stands for.
fn top_rest<'a>(view: &'a ViewModel, rows: &[Row]) -> Vec<&'a Agent> {
    view.pinned.iter().filter(|a| !rows.iter().any(|r| r.covers.iter().any(|(s, w)| *s == a.session && *w == a.window_id))).collect()
}

/// ` AGENTS` and the scope on the right (`this space` / `active` / `all
/// spaces`): a
/// herdr-style key hint once the scope is a thing (`⌥⇧V` bold blue, the
/// word dim: ⌥⇧V cycles the scope, ⌥V flips the view; a click on it flips
/// the scope too: a hint, not a selection, so no fill), else the word dim.
fn agents_header(view: &ViewModel, w: usize) -> Row {
    let word = if view.scope.session.is_some() {
        "this space"
    } else if view.scope.active() {
        "active"
    } else {
        "all spaces"
    };
    let toggles = view.scope.toggles() && w > dwidth(word) + 14;
    let right = if toggles { vec![bold(SCOPE_KEY, "blue"), seg(format!(" {word}"), LABEL)] } else { vec![seg(word, LABEL)] };
    let ww = width(&right) + 1;
    let mut row = section_header(w, "AGENTS", right);
    if toggles {
        row.targets.push(((w - ww) as u16, (w - 1) as u16, Target::Scope));
    }
    row
}

/// The agents section (header, then each group's header and rows), at most
/// `budget` rows → (rows, its ladder step). `spaced`: a blank row between
/// groups when everything else fits (the frame's [`STEPS`] say when).
///
/// Steps: 0 every agent two lines (as asked, then without the gaps between
/// groups, then without the bare spaces' headers); 1 the same, idle
/// folded; 2 every agent one line; 3 the same, idle folded; 4 spaces
/// collapsed; 5 `… N more`. Never a mix of heights in one frame.
///
/// A BARE space (nothing under its header: no agent, no shell; in all
/// scope) says least, so its header goes first, before any agent loses a
/// line: from the end of the list, the client's own last, the ones gone
/// counted on one ` … N empty spaces` line at the section's end (only
/// when that saves a row: two or more of them); then that line too (with
/// nothing left, the empty words). Every later step lists only the spaces
/// with something in them. The dock still lists every space. `heads`: the
/// bare headers may stand at all; the frame's [`STEPS`] allow them only
/// while the dock lists every space a row ([`Step::listed`]), and ask for
/// this step 0 in the rows they leave, so the headers go before the dock's
/// list and NEEDS YOU's second lines.
///
/// The PINNED block ([`pin_block`]) comes first, above the AGENTS header
/// (a blank row between them when `spaced`): its cards take the same
/// height as every other agent row but never fold, and the spaces collapse
/// before it loses anything; only a frame too short for every pin on one
/// line cuts it (the first pins, then one `… N agents` line for the rest).
fn agents_section(view: &ViewModel, cx: Cx, budget: usize, spaced: bool, heads: bool) -> (Vec<Row>, u8) {
    if budget == 0 {
        return (vec![], 0);
    }
    let w = cx.w;
    // (Active scope: the dormant spaces are `quiet`, one line at the end.)
    let bs = bands(view, View::Spaces, cx.rules());
    let groups: Vec<&Space> = crate::bands::space_bands(&bs).into_iter().map(|b| b.space).collect();
    let quiet = crate::bands::quiet_spaces(&bs);
    // DESK ([`desk`]): the first group under the header, in every scope;
    // its rows fold first (`dk`: how many of its foldable ones stay rows).
    let dcards: Vec<crate::bands::Card> = crate::bands::cards_of(&bs, crate::bands::Kind::Desk).into_iter().copied().collect();
    let dranks = desk::rank(&dcards, cx);
    let (dall, dleast) = (dranks.len(), desk::least(&dranks));
    let desked = !dcards.is_empty();
    let space = view.scope.session.is_some();
    let header = agents_header(view, w);
    let pins = !view.pinned.is_empty();
    // Nothing (else) to list: in space scope the space's header even with
    // nothing in it, so the section says whose it is; the words say why. In
    // all scope only when not one space is listed: under bare spaces'
    // headers the words would say nothing they do not (and back once every
    // bare header has made way).
    let none = |gs: &[&Space]| if space { gs.iter().all(|g| bare_group(view, g)) } else { gs.is_empty() };
    let bare = none(&groups);
    let mine_pinned = view.pinned.iter().any(|a| Some(&a.session) == view.scope.session.as_ref());
    // (Above in KEPT alone, never a pin: say so.)
    let above = if view.pinned.iter().all(|a| a.is_kept()) { "   all kept above" } else { "   all pinned above" };
    let empty = match (space, pins) {
        (true, _) if mine_pinned => above,
        (true, _) => "   no agents in this space",
        (false, true) => above,
        (false, false) if !quiet.is_empty() => "   all quiet",
        (false, false) => "   no agents running",
    };
    // `gs`: the groups listed (`collapsed` says which of them are), `gone`
    // how many bare spaces' headers the end counts.
    // (`kf`: how the open families are drawn at this rung, [`KidForm`].)
    let build = |gs: &[&Space], two: &[Key], fold: bool, collapsed: &[bool], spaced: bool, gone: usize, kf: KidForm, dk: usize| {
        let cx = Cx { kids: kf, ..cx };
        let mut rows = pin_block(view, cx, two);
        if spaced && pins {
            rows.push(Row::blank(w));
        }
        rows.push(header.clone());
        rows.extend(desk::block(view, cx, &dcards, dk));
        if none(gs) {
            if space {
                if spaced && desked {
                    rows.push(Row::blank(w));
                }
                rows.extend(gs.iter().map(|g| group_header(g, cx, false)));
            }
            // (All scope: under DESK's rows the words would say nothing.)
            if space || !desked {
                rows.push(dim_line(w, empty));
            }
            if !quiet.is_empty() {
                rows.push(quiet_row(w, &quiet));
            }
            return rows;
        }
        for (k, (sp, &c)) in gs.iter().zip(collapsed).enumerate() {
            // (DESK is the first group: a gap under it too.)
            if spaced && (k > 0 || desked) {
                rows.push(Row::blank(w));
            }
            rows.push(group_header(sp, cx, c));
            if !c {
                rows.extend(group_rows(sp, cx, two, fold));
            }
        }
        if gone > 0 {
            rows.push(empty_spaces_row(w, gone));
        }
        if !quiet.is_empty() {
            rows.push(quiet_row(w, &quiet));
        }
        rows
    };
    // Nothing collapsed for rows yet: only the DORMANT spaces are their
    // header alone ([`dormant`]), at every step.
    let open = |gs: &[&Space]| gs.iter().map(|g| dormant(g, cx)).collect::<Vec<bool>>();
    // The header and the words, nothing to fold. (Cut short: the last
    // step, so a frame's full-detail search never takes it for a fit.)
    let words = |gs: &[&Space]| {
        let mut rows = build(gs, &[], false, &open(gs), false, 0, KidForm::Fold, dall);
        let step = if rows.len() > budget { 5 } else { 0 };
        rows.truncate(budget);
        // (The quiet line cut off: its agents on the last row that is left.)
        if step == 5 && !quiet.is_empty() {
            let q: Vec<&Agent> = quiet.iter().flat_map(|g| g.agents.iter()).collect();
            if let Some(last) = rows.last_mut() {
                *last = more_row(w, &q, quiet.len());
            }
        }
        (rows, step)
    };
    // (Words alone only with nothing to fold: no pin, no desk tab.)
    if bare && !pins && !desked {
        return words(&groups);
    }
    let all: Vec<Key> = view.pinned.iter().map(key).chain(groups.iter().flat_map(|g| g.agents.iter().map(key))).collect();
    // The bare spaces' headers, in the order they go: from the end of the
    // list, the client's own last.
    let mut drop: Vec<usize> = (0..groups.len()).filter(|&i| !bare && bare_group(view, groups[i])).collect();
    drop.sort_by_key(|&i| (groups[i].is_current, Reverse(i)));
    let kept = |k: usize| -> Vec<&Space> { (0..groups.len()).filter(|i| !drop[..k].contains(i)).map(|i| groups[i]).collect() };
    if heads {
        // Full detail: the gaps between spaces go first.
        for sp in [spaced, false] {
            let rows = build(&groups, &all, false, &open(&groups), sp, 0, KidForm::Rows, dall);
            if rows.len() <= budget {
                return (rows, 0);
            }
        }
        // Then the bare headers, still at full detail: two or more counted
        // on one line (one alone saves nothing)...
        for k in 2..=drop.len() {
            let gs = kept(k);
            let rows = build(&gs, &all, false, &open(&gs), false, k, KidForm::Rows, dall);
            if rows.len() <= budget {
                return (rows, 0);
            }
        }
    }
    // ...then none and no line (nothing left to list: the words, as for a
    // view without a space).
    let groups = kept(drop.len());
    let bare = none(&groups);
    if bare && !pins && !desked {
        return words(&groups);
    }
    if !drop.is_empty() || !heads {
        let rows = build(&groups, &all, false, &open(&groups), false, 0, KidForm::Rows, dall);
        if rows.len() <= budget {
            return (rows, 0);
        }
    }
    // DESK folds FIRST (step 1, before any agent loses a line or an idle
    // one folds): its least worth a row into its one line, as many as it
    // takes ([`desk`]). Every later rung keeps it folded.
    for n in (dleast..dall.saturating_sub(1)).rev() {
        let rows = build(&groups, &all, false, &open(&groups), false, 0, KidForm::Rows, n);
        if rows.len() <= budget {
            return (rows, 1);
        }
    }
    let build = |two: &[Key], fold: bool, collapsed: &[bool], spaced: bool, kf: KidForm| build(&groups, two, fold, collapsed, spaced, 0, kf, dleast);
    // (DESK's rows, folded, under the AGENTS header at every later step.)
    let dlen = desk::block(view, cx, &dcards, dleast).len();
    let dagents: Vec<&Agent> = dcards.iter().map(|c| c.agent).collect();
    let mut collapsed = open(&groups);
    // Every agent row the same height: all two lines (idle folded), else all
    // one. An open family keeps its rows, then its strip (before the cards
    // go to one line), and its strip under one-line cards; from the spaces'
    // collapse on, it folds like any other.
    let opened = groups.iter().flat_map(|g| g.agents.iter()).chain(&view.pinned).any(|a| expanded(a, cx));
    let rungs = [(1, &all[..], true, KidForm::Rows), (1, &all[..], true, KidForm::Strip), (2, &[][..], false, KidForm::Strip),
        (3, &[][..], true, KidForm::Strip)];
    for (step, two, fold, kf) in rungs.into_iter().filter(|r| opened || r.3 != KidForm::Strip || r.0 > 1) {
        let rows = build(two, fold, &collapsed, false, kf);
        if rows.len() <= budget {
            return (rows, step);
        }
    }
    // The pinned block on one line each: what every later step keeps.
    let lead = pin_block(view, cx, &[]).len();
    // (What a cut counts: the listed spaces, then the quiet ones.)
    let counted: Vec<&Space> = groups.iter().chain(&quiet).copied().collect();
    if bare {
        return pins_cut(view, cx, &counted, &dagents, &header, budget);
    }
    // Collapse whole spaces: fewest attention agents first, then the client's
    // space last, then fewest in flight, then fewest windows back from a
    // snooze (weak attention: [`listed_back`], the pins aside), then from the
    // end of the list: [`promotion_rank`]'s tiers. (A dormant space is
    // collapsed already.)
    let mut order: Vec<usize> = (0..groups.len()).filter(|&i| !collapsed[i]).collect();
    order.sort_by_key(|&i| {
        let g = groups[i];
        let attn = g.agents.iter().filter(|a| a.attention).count();
        let busy = g.agents.iter().filter(|a| a.in_flight).count();
        (attn, g.is_current, busy, listed_back(g, cx), Reverse(i))
    });
    for &i in &order {
        collapsed[i] = true;
        let base = build(&[], true, &collapsed, false, KidForm::Fold);
        if base.len() > budget {
            continue;
        }
        let spare = budget - base.len();
        let at = lead + 1 + dlen + (0..i)
            .map(|j| 1 + if collapsed[j] { 0 } else { group_rows(groups[j], cx, &[], true).len() })
            .sum::<usize>();
        if spare < 2 {
            if spare == 0 {
                return (base, 4);
            }
            // One row: the collapsed space's most important agent under its
            // header, which still counts the rest.
            let g = groups[i];
            let Some(top) = (0..g.agents.len()).min_by_key(|&k| (promotion_rank(&g.agents[k], cx.now), k)) else {
                return (base, 4);
            };
            let mut rows = base;
            // (It and its children: its own row stands for them now.)
            let top_a = &g.agents[top];
            let gone: Vec<Key> = std::iter::once(top_a).chain(&top_a.nested).map(key).collect();
            rows[at].covers.retain(|(s, id)| !gone.contains(&(s.as_str(), id.as_str())));
            rows.insert(at + 1, agent_rows(&g.agents[top], cx, false, 0, space_colour(g), None).remove(0));
            return (rows, 4);
        }
        // The space whose collapse made it fit keeps the rows that frees:
        // its most important agents, one line each, and `… N more`.
        let mut rows = base;
        rows[at] = group_header(groups[i], cx, false);
        rows.splice(at + 1..at + 1, partial_rows(groups[i], cx, spare));
        return (rows, 4);
    }
    // More spaces than rows: the first ones as headers, the rest counted
    // (active scope's quiet spaces with them, their line cut).
    // (DESK's folded rows stay while they leave that line a row; else it is
    // counted with the rest.)
    if budget < lead + dlen + 2 {
        return pins_cut(view, cx, &counted, &dagents, &header, budget);
    }
    let keep = (budget - lead - dlen - 2).min(groups.len());
    let mut rows = build(&[], true, &collapsed, false, KidForm::Fold);
    rows.truncate(lead + 1 + dlen + keep);
    let rest: Vec<&Agent> = counted[keep..].iter().flat_map(|g| g.agents.iter()).collect();
    rows.push(more_row(w, &rest, counted.len() - keep));
    (rows, 5)
}

/// The agents section in fewer rows than the pins on one line each and a
/// line for the rest (step 5): the PINNED header and the first pins, then
/// one `… N more` line for every agent not shown (or the AGENTS header, when
/// every pin is shown and nothing else is listed). One row: that line alone.
/// Without pins it is the old last resort, unchanged. The DESK's rows
/// (`desk`, its cards' agents) are counted with the spaces' agents.
fn pins_cut(view: &ViewModel, cx: Cx, groups: &[&Space], desk: &[&Agent], header: &Row, budget: usize) -> (Vec<Row>, u8) {
    let w = cx.w;
    let in_groups = || desk.iter().copied().chain(groups.iter().flat_map(|g| g.agents.iter()));
    if budget == 1 {
        let all: Vec<&Agent> = view.pinned.iter().chain(in_groups()).collect();
        let spaces = if view.pinned.is_empty() && desk.is_empty() { groups.len() } else { 0 };
        return (vec![more_row(w, &all, spaces)], 5);
    }
    let block = pin_block(view, cx, &[]);
    let shown = (budget - 1).min(block.len());
    let mut rows: Vec<Row> = block[..shown].to_vec();
    let rest: Vec<&Agent> = top_rest(view, &rows).into_iter().chain(in_groups()).collect();
    rows.push(if rest.is_empty() { header.clone() } else { Row { pinned: true, ..more_row(w, &rest, 0) } });
    (rows, 5)
}

// ---------------------------------------------------------------- needs you

/// How strongly a NEEDS YOU card takes its state's colour (one tint for the
/// whole card): consecutive cards, edge to edge, alternate the two.
const NEED_TINT: [u8; 2] = [14, 9];

/// A NEEDS YOU card on the card grid, a tile of 2 or 1 lines all on its
/// state's colour mixed over the canvas (`tint`: [`NEED_TINT`]'s index,
/// the zebra's), a heavy `▌` rail in that colour down both rows; the
/// key-cap always solid (the letter you will press; on a parent-titled
/// card standing in for an asking child, the PARENT's letter, while a
/// click, Enter and the answer chips act on the CHILD's pane, which has no
/// letter of its own), the title bold, and
/// on the right the state's glyph and word bold in its colour (the age
/// beside it on a one-line card). Line 2: the reason in `text` (here the
/// detail IS the content; a `perm` prompt says so), or the state in words;
/// the age at its end. A permission prompt Claude waits on
/// ([`crate::answer::answerable`]) ends its line 2 with the answer chips
/// instead ([`answer_chips`]), and its age moves up beside the state. The
/// title line is the title alone: its project leads line 2
/// ([`project_line`], the reason clipping first):
///
/// ```text
///  ▌  s  Answer from the sidebar         ◉ perm 2m      50 columns
///  ▌     tmux · perm Bash carg…  y  allow   n  deny
///  ▌  s  Answer from th… ◉ perm 2m                      34: the caps alone
///  ▌     tmux · perm Bash …  y   n
/// ```
fn need_rows(n: &Need, cx: Cx, lines: u8, tint: usize, space: Ink) -> Vec<Row> {
    let w = cx.w;
    let iw = inner(w);
    let a = &n.agent;
    // What the card acts on: the window itself, or the CHILD a parent stands
    // in for ([`Need::target`]: the prompt is there).
    let t = n.target();
    // (From 26 columns, like an agent card's second line: narrower, no room.)
    // (Being answered, parked, ...: the verb stands for its state, and no
    // chip is left to click twice.)
    let doing = busy_word(t, cx);
    let answering = lines >= 2 && cx.seconds() && doing.is_none() && crate::answer::answerable(t);
    let moves = doing.is_some();
    let word = doing.or_else(|| a.cat.map(|c| cat_word(a, c)));
    let hue = word.as_ref().map_or(a.color.unwrap_or("overlay2"), |x| x.hue);
    let bg = Ink::Mix(hue, NEED_TINT[tint]);
    let go = Target::Go { win: t.window_id.clone(), session: t.session.clone() };
    let card = |bg: Ink, l: Vec<Seg>, r: Vec<Seg>| tile_row(w, bg, l, r).click(w, go.clone());
    let rail = || seg(RAIL_HEAVY, hue);
    let age = Some(age_of(a, cx)).filter(|g| cx.ages() && !g.is_empty()).map(|g| seg(format!(" {g}"), dim(true)));
    let lead = cx.b.lead();
    // An ask standing while its background work is still out (the
    // library's `work.out`, the tab's gear) reads `◉ asks · ⚙ N`
    // (model::bg_tail): it asks, and the work goes on. (Children still
    // working are such work: `⚙ N`, N of them.)
    let kids = Some(a.kids_running()).filter(|&n| n > 0);
    let tail = if moves { None } else { crate::model::bg_tail(a.cat, a.work_out, a.bg_count.or(kids)) }.unwrap_or_default();
    // (Other asks of this tab behind it, [`Need::more`]: `◉ asks +1`.)
    let more = if n.more > 0 && !moves { format!(" +{}", n.more) } else { String::new() };
    let state = |full: bool| match &word {
        Some(x) if full => bold(format!("{} {}{more}{tail}", x.glyph, x.word), hue),
        Some(x) if moves => bold(x.glyph, hue),
        _ => bold(format!("{}{more}", a.glyph), hue),
    };
    // An asking agent's % done, frozen at its last report ([`pct_seg`]):
    // at the right end, after the word. (Done: the `✓ done` word is its
    // mark, no second one.)
    let cell = a.progress_cell(cx.now).filter(|c| *c != Pct::Done && !moves);
    let pct = cell.map(|c| pct_seg(c, dim(true)));
    // The richest right side that leaves the title room (its whole, or 10
    // cells: the word is worth a clipped title, as on an agent's card):
    // the word, then the glyph alone, then (a one-line card) no age.
    let one = lines < 2 || answering;
    // (Then the number alone, then none: the title, what to answer, is
    // worth more here.)
    let short = cell.map(|c| pct_short(c, dim(true), 0));
    let form = |full: bool, aged: bool, p: Option<&Seg>| {
        let mut r = vec![state(full)];
        r.extend(age.clone().filter(|_| aged));
        if let Some(p) = p {
            r.extend([seg(" ", "text"), p.clone()]);
        }
        r.push(seg(" ", "text"));
        r
    };
    let rights: Vec<Vec<Seg>> = match &pct {
        Some(p) => vec![form(true, one, Some(p)), form(false, one, Some(p)), form(false, false, Some(p)),
            form(false, false, short.as_ref()), form(false, false, None)],
        None => vec![form(true, one, None), form(false, one, None), form(false, false, None)],
    };
    // The title alone: its project leads the second line ([`project_line`]).
    let full = short_title(a);
    let want = dwidth(&full).min(10);
    let right = rights.iter().find(|r| lead + width(r) + 1 + want <= iw).unwrap_or(&rights[rights.len() - 1]).clone();
    let room = iw.saturating_sub(lead + width(&right) + 1);
    // Too wide for its row, a two-line card's title wraps at a break
    // between words onto a row of its own ([`title_wrap`]).
    let wrapped = if lines >= 2 && (cx.wrap || cx.would_wrap.is_some()) && cx.seconds() { title_wrap(&full, room) } else { None };
    if let Some(c) = cx.would_wrap.filter(|_| wrapped.is_some()) {
        c.set(true);
    }
    let wrapped = wrapped.filter(|_| cx.wrap);
    let title = match &wrapped {
        Some((head, _)) => head.clone(),
        None => clip(&full, room),
    };
    let mut first = vec![rail(), seg(" ", "text")];
    if cx.b.on {
        first.extend([cx.b.seg(a, space, bg, true), seg(" ", "text")]);
    }
    first.push(bold(title, "text"));
    let mut rows = vec![card(bg, first, right)];
    rows[0].anim = moves;
    if lines >= 2 {
        let indent = if cx.b.on { lead - 1 } else { 3 };
        // The harness mark under the solid letter cap ([`mark_lead`]): on
        // the title's second row when it wraps.
        if let Some((_, rest)) = &wrapped {
            rows.push(title_rest(w, bg, mark_lead(a, rail(), indent, cx.b.on), rest, true, vec![seg(" ", "text")], go.clone()));
        }
        let mut l2 = if wrapped.is_some() { vec![rail(), seg(" ".repeat(indent), "text")] } else { mark_lead(a, rail(), indent, cx.b.on) };
        let head = l2.len();
        // A parent standing in for its child: the child's letter first
        // (`↳ k: perm Bash`), so ⌥W + k reaches the prompt.
        if let Some(c) = &n.via {
            let who = c.letter.map_or_else(|| KID_MARK.to_string(), |l| format!("{KID_MARK}{l}: "));
            l2.push(seg(who, "sub"));
        }
        if n.reason.is_empty() {
            l2.push(seg(n.reason_word.clone(), hue));
        } else {
            if n.reason_word == "perm" {
                l2.push(seg("perm ", "yellow"));
            }
            l2.push(seg(plain(&n.reason), "text"));
        }
        // Its project leads the words ([`project_line`]; they clip first),
        // in the cells the right side leaves.
        let words = l2.split_off(head);
        let proj = project_of(a);
        let lead_w = width(&l2);
        let led = |words: Vec<Seg>, r2: &[Seg]| -> Vec<Seg> {
            match &proj {
                Some(p) => project_line(p, words, false, iw.saturating_sub(lead_w + width(r2)), PLACEHOLDER, 3),
                None => words,
            }
        };
        // (The project's short form and ` · `: off the room before the
        // reason is measured.)
        let pre = project_pre(proj.as_deref(), true, false);
        if answering {
            // (The detail keeps ANSWER_DETAIL cells past the project's
            // short form before the chips' words go.)
            let room = iw.saturating_sub(lead_w + 1 + pre);
            let (chips, spans) = answer_chips(room);
            let at = (margin(w) + iw - 1 - width(&chips)) as u16;
            let mut r2 = vec![seg(" ", "text")];
            r2.extend(chips);
            r2.push(seg(" ", "text"));
            l2.extend(led(words, &r2));
            let mut row = card(bg, l2, r2);
            for (k, (x0, x1)) in spans.into_iter().enumerate() {
                let ans = Target::Answer { win: t.window_id.clone(), session: t.session.clone(), allow: k == 0,
                    prompt: crate::answer::prompt_key(t) };
                row.targets.insert(k, (at + x0 as u16, at + x1 as u16, ans));
            }
            rows.push(row);
            return rows;
        }
        // The diff badge before the age, while the reason keeps its whole
        // or DOING_MIN cells (its file count first to go).
        let tw = width(&words);
        let right2 = |level: u8| {
            let (mut r, span) = extras(a, level, bg, dim(true));
            r.extend(age.clone());
            r.push(seg(" ", "text"));
            (r, span)
        };
        let (r2, span) = (0..2)
            .map(right2)
            .find(|(r, span)| {
                let used = lead_w + width(r);
                span.is_some() && used <= iw && iw - used >= pre + tw.clamp(1, DOING_MIN)
            })
            .unwrap_or_else(|| right2(EXTRA_LEVELS - 1));
        l2.extend(led(words, &r2));
        let rw = width(&r2);
        rows.push(diff_click(card(bg, l2, r2), w, rw, span, &a.window_id));
    }
    rows
}

/// What the detail keeps beside the answer chips before they shrink.
const ANSWER_DETAIL: usize = 10;

/// A perm card's answer chips, square key-caps like the letter's: ` y `
/// solid green then `allow`, ` n ` solid red then `deny`, on the card's own
/// colour (one background); as caps alone (` y   n `) when the labels would
/// leave the detail under [`ANSWER_DETAIL`] of `room` (the cells after the
/// card's lead), as at Mack's usual 34 columns. Returns the segments and
/// each chip's cells `[x0, x1)` within them (allow, then deny): a click on
/// a cap or its word answers.
fn answer_chips(room: usize) -> (Vec<Seg>, [(usize, usize); 2]) {
    let cap = |k: &str, hue: Hue| block(format!(" {k} "), ink_on(Ink::Pal(hue)), hue);
    let full = vec![cap("y", "green"), seg(" allow", "text"), seg("  ", "text"), cap("n", "red"), seg(" deny", "text")];
    if room >= width(&full) + 1 + ANSWER_DETAIL {
        let y = BADGE_W + dwidth(" allow");
        return (full, [(0, y), (y + 2, y + 2 + BADGE_W + dwidth(" deny"))]);
    }
    let caps = vec![cap("y", "green"), seg(" ", "text"), cap("n", "red")];
    (caps, [(0, BADGE_W), (BADGE_W + 1, 2 * BADGE_W + 1)])
}

/// The colour of `a`'s space (its session's `@space_color`, else peach; a
/// pending space's claude its `@pending_color`), for a card outside its
/// space's group.
fn space_ink(view: &ViewModel, a: &Agent) -> Ink {
    if let Some(p) = &a.pending {
        return tmux_colour(&p.color).unwrap_or(Ink::Pal("peach"));
    }
    view.spaces.iter().find(|s| s.name == a.session).map_or(Ink::Pal("peach"), space_colour)
}

/// ` NEEDS YOU` and the count as a square chip (dark ink on yellow; on red
/// when a failure is waiting), or `✓ all clear` in green with nothing
/// pending.
fn needs_header(view: &ViewModel, w: usize) -> Row {
    let n = view.needs.len();
    let failed = view.needs.iter().any(|x| x.agent.cat == Some(Cat::Failed));
    let right = if n > 0 { module(&n.to_string(), if failed { "red" } else { "yellow" }, vec![]) } else { vec![seg("✓ all clear", "green")] };
    section_header(w, "NEEDS YOU", right)
}

/// The whole NEEDS YOU section: its header and the cards, edge to edge
/// (each one tint, consecutive cards alternating). Never empty: with
/// nothing pending it is the header saying so.
fn needs_block(view: &ViewModel, cx: Cx, lines: u8) -> Vec<Row> {
    let mut rows = vec![needs_header(view, cx.w)];
    for (k, n) in view.needs.iter().enumerate() {
        let tint = usize::from(!k.is_multiple_of(2));
        let mut card = need_rows(n, cx, lines, tint, space_ink(view, &n.agent));
        // In the inbox NEEDS YOU is an asking agent's PLACE (its own entry,
        // not a kid's ask it stands in for, and not a pin's): the card
        // stands for it ([`inbox`]). So it is an asking desk tab's, in
        // either view ([`need_is_place`]).
        if need_is_place(view, n) {
            card[0] = std::mem::take(&mut card[0]).covering([&n.agent]);
        }
        rows.extend(card);
    }
    rows
}

/// NEEDS YOU is `n`'s PLACE, its card standing for it (no other row
/// does): its own entry (not a kid's ask it stands in for), not a pin's,
/// and in the inbox ([`View::Inbox`]) or a DESK TAB's ([`ViewModel::desk`],
/// either view: [`crate::bands`]' duplication rule).
fn need_is_place(view: &ViewModel, n: &Need) -> bool {
    let id = n.agent.window_id.as_str();
    n.via.is_none()
        && !view.pinned.iter().any(|p| p.window_id == id)
        && (view.view == View::Inbox || view.desk.iter().any(|d| d.window_id == id))
}

/// NEEDS YOU in at most `room` rows: 1-line cards, the rest counted.
fn needs_cut(view: &ViewModel, cx: Cx, room: usize) -> Vec<Row> {
    let w = cx.w;
    let n = view.needs.len();
    let more = |k: usize, words: &str| {
        Row::new(fit(w, vec![seg(format!(" … {k} {words}"), "yellow")], vec![], None)).click(w, Target::Menu(None))
    };
    let mut rows = needs_block(view, cx, 1);
    if rows.len() <= room {
        return rows;
    }
    // (The inbox: the line stands for the cards it cuts, as they did.)
    let cut = |rows: &[Row]| rows.iter().flat_map(|r| r.covers.clone()).collect::<Vec<_>>();
    match room {
        0 => vec![],
        1 => vec![Row { covers: cut(&rows), ..more(n, "need you") }],
        _ => {
            let gone = cut(&rows[room - 1..]);
            rows.truncate(room - 1);
            rows.push(Row { covers: gone, ..more(n - (room - 2), "more need you") });
            rows
        }
    }
}

// ---------------------------------------------------------------- the dock

/// The spaces the dock lists, in [`space_order`]: [`bands`]' dock
/// ([`crate::bands::space_list`]).
fn space_list(view: &ViewModel) -> Vec<&Space> {
    crate::bands::space_list(view)
}

/// A space has an agent needing attention (failed, needs you, done).
fn space_alert(sp: &Space) -> bool {
    sp.agents.iter().any(|a| a.attention)
}

/// A space's colour: its `@space_color`, else the status line's default
/// (`@space_col`: peach).
fn space_colour(sp: &Space) -> Ink {
    tmux_colour(&sp.color).unwrap_or(Ink::Pal("peach"))
}

/// The client's space's chip colour: red while the prefix is armed (the
/// status line's `@space_chip`), else the space's own.
fn chip_colour(sp: &Space, prefix: bool) -> Ink {
    if prefix {
        Ink::Pal("red")
    } else {
        space_colour(sp)
    }
}

/// The state glyph of a space's most urgent attention agent, in its colour.
fn alert_of(sp: &Space) -> Option<(&'static str, Hue)> {
    sp.agents.iter().filter(|a| a.attention).min_by_key(|a| a.rank).and_then(|a| a.cat).map(|c| (c.glyph(), cat_hue(c)))
}

/// How strongly the client's space's chip takes its colour over the dock.
const HERE_CHIP: u8 = 30;

/// A space as a chip in the dock (the status line's modules, square
/// ends): ` N ` solid in its colour (dark ink; the client's red while the
/// prefix is armed), then ` name ` on `surface0` (`sub`; dim when it holds
/// no agent); the client's name bold `text` on its colour washed over the
/// dock ([`HERE_CHIP`]); an attention agent's glyph inside the name, bold
/// in its colour, else, with a window back from a snooze, the peach alarm. A click switches the client to it.
fn space_pill(sp: &Space, prefix: bool) -> Item {
    let here = sp.is_current;
    let ink = if here { chip_colour(sp, prefix) } else { space_colour(sp) };
    let name_bg = if here { over(space_colour(sp), HERE_CHIP, Ink::Pal(PANEL)) } else { Ink::Pal("surface0") };
    let name = clip(&sanitize(&sp.name), 12);
    let quiet = sp.counts.total() == 0 && sp.back == 0;
    let mut segs = match sp.index.filter(|n| (1..=9).contains(n)) {
        Some(n) => vec![block(format!(" {n} "), ink_on(ink), ink)],
        // The client's still says it is the client's (and armed) by a swatch.
        None if here => vec![block(" ", ink_on(ink), ink)],
        None => vec![],
    };
    segs.push(on(" ", "text", name_bg));
    segs.push(if sp.pending.is_some() {
        Seg { bg: Some(name_bg), ..italic(CREATING, dim(true)) }
    } else if here {
        block(name, "text", name_bg)
    } else {
        on(name, if quiet { dim(true) } else { "sub" }, name_bg)
    });
    if let Some((g, hue)) = alert_of(sp) {
        segs.push(block(format!(" {g}"), hue, name_bg));
    } else if sp.back > 0 {
        // (Weak attention: only where no agent asks.)
        segs.push(block(format!(" {BACK_GLYPH}"), BACK_HUE, name_bg));
    }
    segs.push(on(" ", "text", name_bg));
    item(segs, Some(space_target(sp)))
}

/// The spaces as chips in at most `lines` dock rows (the bottom's last
/// resort): all of them, else the client's space, those with an attention
/// agent, then ⌘N order, kept (shown in list order), and a `+K` chip (the
/// menu's All tab) for the rest.
fn pill_rows(view: &ViewModel, w: usize, lines: usize, prefix: bool) -> Vec<Row> {
    let list = space_list(view);
    let items: Vec<Item> = list.iter().map(|sp| space_pill(sp, prefix)).collect();
    let mut rank: Vec<usize> = (0..list.len()).collect();
    rank.sort_by_key(|&i| (!list[i].is_current, !space_alert(list[i])));
    let more = |k: usize| item(module(&format!("+{k}"), "overlay2", vec![]), Some(Target::Menu(Some("all"))));
    let rows = pack(&[], &items, &rank, inner(w), lines, &more).0;
    rows.into_iter().map(|r| into_tile(r, w, Ink::Pal(PANEL))).collect()
}

/// How many chip lines every space needs (at most 3).
fn pill_lines(view: &ViewModel, w: usize) -> usize {
    let items: Vec<Item> = space_list(view).iter().map(|sp| space_pill(sp, false)).collect();
    place(&items, inner(w), usize::MAX).map_or(1, |r| r.len()).clamp(1, 3)
}

/// The rows the spaces keep however short the frame (held back before
/// anything else is laid out, agents included): the gap above the dock
/// and one line of chips. 0 with no spaces, or when `avail` is under 4.
fn spaces_min(view: &ViewModel, avail: usize) -> usize {
    if space_list(view).is_empty() || avail < 4 {
        0
    } else {
        2
    }
}

/// How many spaces the dock lists whole before it prefers its collapsed
/// form when reserving rows ([`spaces_listed`]).
const SPACES_LISTED: usize = 6;

/// The rows the dock with its spaces stood on end needs (its gap, its
/// caps, every space a row, up to [`SPACES_LISTED`] of them, else the
/// collapsed form; PARKED and the shells' line aside). What the steps
/// that keep decoration leave it.
fn spaces_listed(view: &ViewModel, w: usize) -> usize {
    let n = space_list(view).len();
    if n == 0 {
        return 0;
    }
    let form = if n <= SPACES_LISTED { SpacesForm::Full } else { SpacesForm::Collapsed };
    spaces_rows(view, w, form, false).len() + 3
}

/// One space as a row of the dock, the status line's modules stood on
/// end: ` N ` solid in the space's colour (dark bold digit), its name
/// (`sub`, dim with no agent), its branch dim when there is room, its
/// agents' counts on the right (the AGENTS headers' glyphs, and `󰀠N` for
/// its windows back from a snooze: [`space_counts`]). The client's
/// space is its BAND ([`band`]), a `▌` in its colour at the panel's edge,
/// the name bold `text`, its chip red while the prefix is armed. A click
/// switches to it.
fn space_row(sp: &Space, w: usize, prefix: bool) -> Row {
    let here = sp.is_current;
    let ink = space_colour(sp);
    let chip = if here { chip_colour(sp, prefix) } else { ink };
    let dimc = if here { "sub" } else { dim(true) };
    let mut right = space_counts(sp, dimc);
    if !right.is_empty() {
        // (A cell between a name cut short and its counts.)
        right.insert(0, seg(" ", "text"));
    }
    right.push(seg(" ", "text"));
    let name = sanitize(&sp.name);
    let quiet = sp.counts.total() == 0 && sp.back == 0;
    let mut left = vec![
        if here { seg(RAIL_HEAVY, ink) } else { seg(" ", "text") },
        block(format!(" {} ", space_num(sp)), ink_on(chip), chip),
        seg(" ", "text"),
        if sp.pending.is_some() {
            italic(CREATING, dimc)
        } else if here {
            bold(name, "text")
        } else {
            seg(name, if quiet { dim(true) } else { "sub" })
        },
    ];
    if !sp.branch.is_empty() {
        let br = format!("  \u{e0a0} {}", sanitize(&sp.branch));
        if width(&left) + dwidth(&br) + width(&right) < inner(w) {
            left.push(seg(br, dimc));
        }
    }
    let bg = if here { band(ink) } else { Ink::Pal(PANEL) };
    tile_row(w, bg, left, right).click(w, space_target(sp))
}

/// `+K more spaces`: the ones a collapsed dock leaves out (the menu's All
/// tab).
fn spaces_more(k: usize, w: usize) -> Row {
    tile_row(w, Ink::Pal(PANEL), [vec![seg(" ", "text")], module(&format!("+{k}"), "overlay2", vec![]), vec![seg(" more spaces", dim(true))]].concat(), vec![])
        .click(w, Target::Menu(Some("all")))
}

/// The dock's space rows in a form, richest first: every space a row
/// (`full`); the client's space and those with an attention agent, then
/// `+K more`; else (the last resort) the chips in `lines` lines.
fn spaces_rows(view: &ViewModel, w: usize, form: SpacesForm, prefix: bool) -> Vec<Row> {
    let list = space_list(view);
    if list.is_empty() {
        return Vec::new();
    }
    match form {
        SpacesForm::Full => list.iter().map(|sp| space_row(sp, w, prefix)).collect(),
        SpacesForm::Collapsed => {
            let kept: Vec<&&Space> = list.iter().filter(|sp| sp.is_current || space_alert(sp)).collect();
            let mut rows: Vec<Row> = kept.iter().map(|sp| space_row(sp, w, prefix)).collect();
            rows.push(spaces_more(list.len() - kept.len(), w));
            rows
        }
        SpacesForm::Chips(lines) => pill_rows(view, w, lines.max(1), prefix),
    }
}

/// How the dock's spaces are drawn ([`spaces_rows`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpacesForm {
    Full,
    Collapsed,
    Chips(usize),
}

/// The scope cycle's key (tmux's M-V, spaces.conf): AGENTS' hint.
pub const SCOPE_KEY: &str = "⌥⇧V";
/// The view toggle's key (tmux's M-v, scripts/sidebar-view.sh): the
/// inbox's hint ([`inbox`]).
pub const VIEW_KEY: &str = "⌥V";

/// The keybind help's key hint ([`keys_hint`]), richest first: the whole
/// chord and the word, then the second key and the word, then the key
/// alone. (⌃S is the prefix: tmux.conf.tmpl's `prefix C-s`.)
pub const KEYS_HINTS: [(&str, &str); 3] = [("⌃S ?", " keys"), ("?", " keys"), ("?", "")];

/// The cells kept between PARKED's count and the keys hint.
const KEYS_GAP: usize = 2;

/// The keybind help's hint on the PARKED line's right, herdr-style like
/// AGENTS' `⌥⇧V all spaces` (the key bold blue, the word dim): the richest
/// of [`KEYS_HINTS`] that fits in `room` cells with [`KEYS_GAP`] before it
/// and a cell after it; None when not even `?` does.
fn keys_hint(room: usize) -> Option<Vec<Seg>> {
    // (The gap, the hint, then a cell before the margin.)
    KEYS_HINTS.iter().find(|(k, l)| KEYS_GAP + dwidth(k) + dwidth(l) < room).map(|&(k, l)| {
        let mut v = vec![bold(k, "blue")];
        if !l.is_empty() {
            v.push(seg(l, LABEL));
        }
        v
    })
}

/// The dock's PARKED line: ` PARKED` and its count as a square mauve chip
/// (the stash's colour; `none` dim with nothing parked; snoozed ones
/// counted too), then, with anything snoozed, `wakes 2h` (the soonest): a
/// click opens the same popup as prefix h ([`Target::Stash`]). On the right a message
/// (Roster.say) or the watcher's problem in red (click: restart); else the
/// keybind help's hint ([`keys_hint`], `⌃S ? keys`: a click opens it,
/// [`Target::Keys`]), shortened as the line narrows, gone before the count
/// is ever clipped. The line is drawn at every height (it is the last row
/// but for the dock's bottom cap, which short frames drop), so the hint
/// costs no row of its own; a message or the watcher's warning takes the
/// corner from it while it shows (both say something now; the hint is
/// always there).
fn parked_header(view: &ViewModel, w: usize, msg: Option<&str>) -> Row {
    let n = view.parked.len();
    let mut left = vec![bold(" PARKED", LABEL), seg(" ", "text")];
    if n > 0 {
        left.extend(module(&n.to_string(), "mauve", vec![]));
    } else {
        left.push(seg("none", dim(true)));
    }
    // Anything snoozed: when the next one wakes (`wakes 2h`, peach: the
    // alarm's colour, as the menu's Snoozed rows), only while it fits whole.
    // Only wakes still ahead: one overdue (snooze.sh gave up on it after
    // its failed tries; the menu still lists it, `now`) would otherwise say
    // `wakes now` for good and hide the real next one.
    let ahead = view.now.floor() as i64;
    if let Some(next) = view.snoozed().filter_map(|p| p.wake_at).filter(|t| *t > ahead).min() {
        let when = vec![seg(" ", "text"), seg(format!("wakes {}", crate::text::wake(next, view.now)), "peach")];
        if width(&left) + width(&when) < inner(w) {
            left.extend(when);
        }
    }
    corner_row(view, w, left, Vec::new(), Vec::new(), Some(Target::Stash), msg)
}

/// A dock line that holds THE CORNER (the dock's last line: PARKED in the
/// by-space view, the shelf's last line in the inbox, [`shelf`]): `left`
/// (its `spans`, inner-relative cells, each its own target; the rest of the
/// line `target`) and on the right a message (Roster.say) or the watcher's
/// problem in red (click: restart); else the line's own `own` right side
/// (a SETTLE row's recommendation), else the keybind help's hint
/// ([`keys_hint`], `⌃S ? keys`: a click opens it, [`Target::Keys`]),
/// shortened as the line narrows, gone before `left` is ever clipped.
fn corner_row(
    view: &ViewModel,
    w: usize,
    left: Vec<Seg>,
    spans: Vec<(usize, usize, Target)>,
    own: Vec<Seg>,
    target: Option<Target>,
    msg: Option<&str>,
) -> Row {
    let lw = width(&left);
    let (right, restart, keys) = match (msg, watcher_problem(view.watcher_age)) {
        (Some(m), _) => (vec![seg(format!("{} ", sanitize(m)), "sub")], false, false),
        (None, Some(p)) => (vec![seg(format!("watcher {p} "), "red")], true, false),
        (None, None) if !own.is_empty() => {
            let mut own = own;
            own.push(seg(" ", "text"));
            (own, false, false)
        }
        (None, None) => match keys_hint(inner(w).saturating_sub(lw)) {
            Some(mut hint) => {
                hint.push(seg(" ", "text"));
                (hint, false, true)
            }
            None => (vec![], false, false),
        },
    };
    // (The line's own right side is the line's: its target runs through it.)
    let mine = msg.is_none() && watcher_problem(view.watcher_age).is_none() && !keys;
    let rw = width(&clip_segs(right.clone(), inner(w)));
    let mut row = tile_row(w, Ink::Pal(PANEL), left, right);
    // The corner (and the margin beside it) is the message's or the
    // watcher's; the rest of the line is the line's own target. The keys
    // hint is its own cells only (not the cell after it, not the margin):
    // the line's ends stay the line's.
    let edge = if rw > 0 && !keys && !mine { (w - margin(w) - rw) as u16 } else { w as u16 };
    let w16 = w as u16;
    if keys {
        let x1 = w - margin(w) - 1;
        row.targets.push(((x1 + 1 - rw) as u16, x1 as u16, Target::Keys));
    }
    let m = margin(w);
    for (a, b, t) in spans {
        let (a, b) = ((a + m) as u16, ((b + m) as u16).min(edge));
        if a < b {
            row.targets.push((a, b, t));
        }
    }
    if let Some(t) = target.filter(|_| edge > 0) {
        row.targets.push((0, edge, t));
    }
    if restart && edge < w16 {
        row.targets.push((edge, w16, Target::Restart));
    }
    row
}

/// The dock: one raised panel anchoring the bottom (OpenCode's prompt
/// box), the gap above it, then its `▄` cap, the spaces, the shells' line
/// when they are folded into it (the caller's), PARKED, its `▀` cap.
#[derive(Debug, Default)]
struct Dock {
    /// The gap, the top cap and the space rows (the shelf: its lines but
    /// the last).
    head: Vec<Row>,
    /// Where in `head` the master's row goes: before this row (its length:
    /// right above `tail`). The row itself is the caller's to put there.
    master: usize,
    /// How many rows of `head` right above that place are spaces.
    spaces: usize,
    /// PARKED and the bottom cap.
    tail: Vec<Row>,
}

impl Dock {
    fn len(&self) -> usize {
        self.head.len() + self.tail.len()
    }
}

/// The dock in `room` rows (at least 1; the shells' line aside), the
/// richest form that fits. PARKED is always its one line
/// ([`parked_header`]: the label and the count), never the parked tabs
/// themselves, at any height. As rows run short the spaces collapse to
/// the client's space and the attention ones (`+K more`), then to chips on
/// as few as one line, each line of chips going only after the caps (a
/// space is content, the caps are not); the gap above the dock goes last
/// of all (with the spaces).
fn bottom(view: &ViewModel, w: usize, room: usize, prefix: bool, msg: Option<&str>) -> Dock {
    let header = parked_header(view, w, msg);
    let make = |gap: bool, caps: bool, spaces: Vec<Row>| -> Dock {
        let mut head = if gap { vec![Row::blank(w)] } else { Vec::new() };
        let mut tail = vec![header.clone()];
        if caps {
            head.push(pad_row(w, Ink::Pal(PANEL), PAD_TOP));
            tail.push(pad_row(w, Ink::Pal(PANEL), PAD_BOTTOM));
        }
        let n = spaces.len();
        head.extend(spaces);
        Dock { master: head.len(), head, spaces: n, tail }
    };
    let list = space_list(view);
    if list.is_empty() {
        let forms = [(true, true), (true, false), (false, false)];
        return forms.into_iter().map(|(g, c)| make(g, c, Vec::new())).find(|d| d.len() <= room).unwrap_or_else(|| make(false, false, Vec::new()));
    }
    if room < 3 {
        return make(false, false, Vec::new());
    }
    let chips = pill_lines(view, w);
    let collapsible = list.iter().any(|sp| !sp.is_current && !space_alert(sp));
    let mut forms: Vec<(SpacesForm, bool)> = vec![(SpacesForm::Full, true)];
    if collapsible {
        forms.push((SpacesForm::Collapsed, true));
    }
    // Every space's chip before the caps.
    forms.extend((1..=chips).rev().flat_map(|l| [(SpacesForm::Chips(l), true), (SpacesForm::Chips(l), false)]));
    for (form, caps) in forms {
        let d = make(true, caps, spaces_rows(view, w, form, prefix));
        if d.len() <= room {
            return d;
        }
    }
    make(false, false, Vec::new())
}

/// One step at which agents keep full detail ([`STEPS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// Blank gaps between sections (and between spaces in AGENTS).
    pub gaps: bool,
    /// The dock keeps the rows its spaces stood on end need (every space a
    /// row, [`spaces_listed`]); without, it has its held-back minimum and
    /// takes what is left.
    pub listed: bool,
    /// NEEDS YOU card lines.
    pub lines: u8,
}

/// The steps at which agents keep full detail, roomiest first: the gaps
/// go (pure decoration, before anything that says something; the gaps
/// between spaces in AGENTS before the section gaps), then the bare
/// spaces' headers as needed (they say least, and stand only while the
/// dock lists every space a row), then the dock's reserve, then the cards'
/// second lines. The dock takes what each leaves
/// over. (No step has pads: list tiles stack edge to edge, in the zebra,
/// at every height.)
pub const STEPS: [Step; 4] = [
    Step { gaps: true, listed: true, lines: 2 },
    Step { gaps: false, listed: true, lines: 2 },
    Step { gaps: false, listed: false, lines: 2 },
    Step { gaps: false, listed: false, lines: 1 },
];

/// The whole screen: the panel, NEEDS YOU, agents (and shells), spare rows, the
/// spaces, the last row; then the live toasts as cards over its top. Always
/// exactly `height` rows of exactly `width` cells.
pub fn layout(view: &ViewModel, width: u16, height: u16, opts: &Opts) -> Frame {
    let unscoped = unscoped(view);
    let view: &ViewModel = &unscoped;
    // Compact and rail have their own renderer (the one hook into this file).
    if opts.mode != Mode::Full {
        return compact::layout(view, width, height, opts);
    }
    // Titles too wide for their card's first row wrap onto a row of their
    // own ([`title_wrap`]) while the rows are spare: the frame at the very
    // step it takes without them. Else every title clips on its row as
    // before (the wraps are the first thing a shrinking frame gives up, so
    // nothing comes back as it shrinks), and the ladder goes on from there.
    // (Unwrapped first: wraps only add rows, so a frame past the gaps
    // without them is past them with them, and one pass is all a tight
    // frame costs; nor is there a second when no title would wrap.)
    let seen = std::cell::Cell::new(false);
    let plain = full_layout(view, width, height, opts, false, Some(&seen));
    if !seen.get() || plain.step > 1 || plain.agents_step > 0 {
        return plain;
    }
    let wrapped = full_layout(view, width, height, opts, true, None);
    if wrapped.step == plain.step && wrapped.agents_step == 0 {
        wrapped
    } else {
        plain
    }
}

/// [`layout`]'s full mode, titles wrapping (`wrap`, [`Cx::wrap`]) or not;
/// `seen` set when a title would ([`Cx::would_wrap`]).
fn full_layout(view: &ViewModel, width: u16, height: u16, opts: &Opts, wrap: bool, seen: Option<&std::cell::Cell<bool>>) -> Frame {
    let (w, h) = (usize::from(width), usize::from(height));
    let mut frame = Frame { width, height, ..Frame::default() };
    if w == 0 || h == 0 {
        return frame;
    }
    let cx = Cx {
        w,
        b: Badge::of(view, &opts.bar),
        now: opts.now.unwrap_or(view.now),
        spin: opts.spin,
        home: home_of(view),
        cur: view.cur_win.as_deref(),
        shells: view.shells,
        resumes: matches!(opts.pause, Some(Phase::Stopping { .. } | Phase::Safe { .. } | Phase::Ready { .. })),
        stale_after: opts.bar.stale_after.unwrap_or(crate::view::STALE_AFTER_DEFAULT),
        fold_after: opts.bar.fold_after.unwrap_or(crate::view::FOLD_AFTER_DEFAULT),
        open: &opts.kids_open,
        kept: KeptForm::No,
        // (The agents section opens the families it has room for: [`agents_section`].)
        kids: KidForm::Fold,
        wrap,
        would_wrap: seen,
    };
    // Pinned agents move out of their spaces into PINNED (a view already
    // split is laid out as it is). The letters, the client's own card and
    // the key-caps above were read off the whole view. While prefix v's
    // range selection is live ([`Bar::selecting`]) nothing moves: PINNED is
    // not drawn and every pinned agent sits in its space's group, so the
    // selection reads in tab order; PINNED is back once it ends.
    // The KIDS (external subagents: children of any harness) fold under their parents' cards
    // first ([`ViewModel::kids_split`]: a child is never pinned), and, like
    // the pins, not while the selection wants every tab in its place.
    // Then the DESK TABS move out of main into DESK ([`desk`]), as the pins
    // do, and not while the selection reads in tab order. (No desk tab:
    // nothing moves, the frame is exactly what it was.) All three:
    // [`prepared`], which `agent-ui order` lays its rows out from too.
    let prep = prepared(view, opts.bar.selecting.is_some());
    let view: &ViewModel = &prep;
    let keep = sections(view, &mut frame, opts, cx).min(frame.rows.len());
    // The toasts float over whatever is there: nothing beneath moves, and
    // the rows they hide still stand for their agents (back when they go).
    // They start under the key-table marks and the selection hint, which
    // stay readable while a key press waits on them.
    // Never over PARKED either (the stash, a message, the watcher's
    // warning), nor the master's row above it: the stack ends above them,
    // whatever the dock's caps put under them (toast_stack keeps the last
    // row of the height it is given).
    let limit = [&frame.master, &frame.parked].into_iter().find(|r| !r.is_empty()).map_or(frame.rows.len(), |r| r.start + 1);
    let (cards, until) = toast_stack(&opts.bar.toasts, w, limit.saturating_sub(keep), cx.now);
    let n = cards.len();
    for (y, card) in (keep..).zip(cards) {
        let under = std::mem::take(&mut frame.rows[y].covers);
        frame.rows[y] = Row { covers: under, ..card };
    }
    frame.toast = keep..keep + n;
    frame.toast_until = until;
    frame.spin = frame.rows.iter().any(|r| r.anim);
    frame
}

/// The view as [`layout`] reads it before any renderer (Full, Compact) sees
/// it: the inbox is every space whatever the scope, so it is laid out
/// unscoped (the kids fold under their roots as in all scope, the title is
/// the agents'). Anything else as it is.
pub(crate) fn unscoped(view: &ViewModel) -> std::borrow::Cow<'_, ViewModel> {
    if view.view == View::Inbox && view.scope.session.is_some() {
        std::borrow::Cow::Owned(ViewModel { scope: crate::view::Scope { session: None, ..view.scope.clone() }, ..view.clone() })
    } else {
        std::borrow::Cow::Borrowed(view)
    }
}

/// THE VIEW PREP every renderer lays out (the full layout, the compact one)
/// and `agent-ui order` lists from: the KIDS fold under their parents
/// ([`ViewModel::kids_split`]), then the pins and kept agents move out of
/// their spaces ([`ViewModel::pins_split`]), then the desk tabs
/// ([`ViewModel::desk_split`]); none of it while prefix v's selection is
/// live (`selecting`: every tab in its place), and a view already split is
/// left as it is.
pub(crate) fn prepared(view: &ViewModel, selecting: bool) -> std::borrow::Cow<'_, ViewModel> {
    use std::borrow::Cow;
    let mut v = Cow::Borrowed(view);
    if selecting {
        return v;
    }
    if v.has_kids() {
        v = Cow::Owned(v.kids_split());
    }
    if v.pinned.is_empty() && v.agents().any(|a| a.is_top()) {
        v = Cow::Owned(v.pins_split());
    }
    if v.desk.is_empty() && v.has_desk() {
        v = Cow::Owned(v.desk_split());
    }
    v
}

/// [`layout`]'s sections, into `frame`.
fn sections(view: &ViewModel, frame: &mut Frame, opts: &Opts, cx: Cx) -> usize {
    let (w, h) = (cx.w, usize::from(frame.height));
    let bar = &opts.bar;
    // The pause banner first, at the very top: the panel under it is laid
    // out in the rows it leaves, and the toasts float under it, never over.
    let settled = Settled { armed: opts.void_armed, glow_off: opts.glow_off };
    let mut banner = opts.pause.as_ref().map_or_else(Vec::new, |p| pause_rows(p, cx, pause_lines(h), held_lines(h), settled));
    let np = banner.len();
    // The rate-limit banner right under it (its own strip, never the
    // pause's glow), while some agent is rate-limited.
    banner.extend(limit_rows(view, cx, limit_lines(h), !bar.limit_auto_off));
    let nb = banner.len();
    let Top { rows: top, status, card, keep } = top_rows(view, bar, w, h - nb, cx.now, opts.meter_img);
    let shift = |r: Range<usize>| r.start + nb..r.end + nb;
    let (mut status, mut card, keep) = (shift(status), shift(card), keep + nb);
    frame.pause = 0..np;
    frame.limit = np..nb;
    let mut top = [banner, top].concat();
    // The master's row, held back beside PARKED's while the sections keep a
    // row. At 3 rows the title gives way to it; a banner or the key-table
    // marks never do: then it goes.
    if h == 3 && top.len() == 1 && keep == 0 {
        top.clear();
        (status, card) = (0..0, 0..0);
    }
    let master = top.len() + 3 <= h;
    // The rows between the top and the PARKED line (held back like the old
    // last row: it carries the stash, the messages and the watcher).
    let avail = h.saturating_sub(top.len() + 1 + usize::from(master));
    if avail == 0 {
        // No room for sections: one row still counts every agent of the
        // scope, then the parked row. (The inbox: every one it places.)
        let mut rows = vec![top.into_iter().next().unwrap_or_else(|| Row::blank(w))];
        if view.view == View::Inbox {
            rows.push(inbox::all_row(view, cx));
        } else {
            // (The desk tabs too, an asking one included: no NEEDS YOU row
            // stands for it here.)
            let all: Vec<&Agent> =
                view.pinned.iter().chain(&view.desk).chain(groups(view).into_iter().flat_map(|s| s.agents.iter())).collect();
            rows.push(if all.is_empty() { Row::blank(w) } else { more_row(w, &all, 0) });
        }
        // (The inbox: its shelf's one line, [`shelf`].)
        rows.push(if view.view == View::Inbox { shelf::line(view, cx, opts.msg.as_deref()) } else { parked_header(view, w, opts.msg.as_deref()) });
        rows.truncate(h);
        // (Its line is the third row: empty when the frame cut it.)
        frame.parked = if rows.len() == 3 { 2..3 } else { rows.len()..rows.len() };
        frame.dock = frame.parked.clone();
        frame.rows = rows;
        frame.step = STEPS.len() as u8;
        frame.status = 0..0;
        // (The banner, when there is one, is that first row: the pause's,
        // else the rate limit's.)
        frame.pause = 0..np.min(1);
        frame.limit = if np == 0 { 0..nb.min(1) } else { 1..1 };
        return keep.min(1);
    }
    // The inbox lists no space in its dock (its shelf, [`shelf`]: one line
    // at least, the one `avail` already leaves): nothing held back, the
    // body first, the shelf what is left.
    let inboxed = view.view == View::Inbox;
    // By space, the dock's gap and one line of chips are held back first:
    // spaces are listed nowhere else, so they never go before the agents
    // lose detail.
    let min = if inboxed { 0 } else { spaces_min(view, avail) };
    let avail = avail - min;
    // The spaces stood on end say something (each space's counts): the
    // steps that keep them ([`Step::listed`]) leave the dock its rows; the
    // others only its held-back minimum.
    let reserve = if min == 0 { 0 } else { spaces_listed(view, w).saturating_sub(min) };
    // The bare spaces' headers (all scope) stand only while the dock lists
    // every space a row: both list spaces, and the headers say less.
    // The body: the inbox's bands ([`inbox::Body`], its cards drawn once
    // for the whole frame), else the agents section by space.
    let ib = inboxed.then(|| inbox::Body::new(view, cx));
    let body = |budget: usize, spaced: bool, heads: bool| match &ib {
        Some(b) => b.section(budget, spaced),
        None => agents_section(view, cx, budget, spaced, heads),
    };
    let bare = !inboxed && view.scope.session.is_none() && scope_groups(view, cx).0.iter().any(|g| bare_group(view, g));
    let reserve_heads = if bare && min > 0 { (spaces_rows(view, w, SpacesForm::Full, false).len() + 3).saturating_sub(min) } else { reserve };
    let fits = STEPS.iter().enumerate().find_map(|(i, &Step { gaps, listed, lines })| {
        let needs = needs_block(view, cx, lines);
        let gap_rows = usize::from(gaps) * 2;
        // (The rows the dock holds back, whether bare headers may stand.)
        // Past the gaps the agents get, at full detail, the rows left: the
        // bare headers make way ([`agents_section`]'s step 0) before the
        // dock's list, so never at the cost of a NEEDS YOU second line.
        let tries: &[(usize, bool)] = match (gaps, listed) {
            (true, _) => &[(reserve_heads, true)],
            (false, true) => &[(reserve_heads, true), (reserve, false)],
            (false, false) => &[(0, false)],
        };
        let agents = tries.iter().find_map(|&(held, heads)| {
            let room = avail.saturating_sub(held);
            let budget = if gaps { usize::MAX } else { room.saturating_sub(needs.len()) };
            let (agents, at) = body(budget, gaps, heads);
            (budget > 0 && at == 0 && needs.len() + agents.len() + gap_rows <= room).then_some(agents)
        })?;
        Some((i as u8, gaps, needs, agents))
    });
    let (step, gaps, needs, (mut agents, agents_step)) = match fits {
        Some((i, gaps, needs, agents)) => (i, gaps, needs, (agents, 0)),
        None => {
            // The agents compress. NEEDS YOU gets what the agents' one-line
            // shape leaves (up to the whole, at least 2 rows and a third of
            // the body), and always leaves the agents a row.
            let n1 = needs_block(view, cx, 1).len();
            let floor = (avail / 3).max(2);
            let one = Cx { kids: KidForm::Strip, ..cx };
            let lines = match &ib {
                Some(b) => b.one_line(),
                None => agents_one_line(view, one),
            };
            let room = n1.min(avail.saturating_sub(lines).max(floor)).min(avail - 1);
            let needs = needs_cut(view, cx, room);
            let mut agents = body(avail - needs.len(), false, false);
            if needs.is_empty() && view.needs.iter().any(|n| need_is_place(view, n)) {
                // (No row for NEEDS YOU: the body's last line counts the
                // asking agents NEEDS YOU is the only place of too: every
                // one in the inbox, a desk tab's in either view.)
                inbox::absorb(view, cx, &mut agents.0);
            }
            (STEPS.len() as u8, false, needs, agents)
        }
    };
    // The section gaps the step keeps. (No gap above NEEDS YOU when nothing
    // is on top, none above an empty section.)
    let mut gap_needs = gaps && !top.is_empty();
    let mut gap_agents = gaps && !agents.is_empty();
    // The dock takes the rows left over (the richest form that fits: its
    // spaces are content); what it leaves buys spacing back, never detail:
    // the agents' shape (and so the ladder's steps) is already settled.
    // Never a gap between cards: they stack, in the zebra.
    let used = |n: &[Row], a: &[Row], g: [bool; 2]| top.len() + n.len() + a.len() + g.iter().filter(|x| **x).count();
    let room = h.saturating_sub(used(&needs, &agents, [gap_needs, gap_agents]) + usize::from(master));
    let mut dock = if inboxed { shelf::bottom(view, cx, room, opts.msg.as_deref()) } else { bottom(view, w, room, bar.prefix, opts.msg.as_deref()) };
    let mut spare = room.saturating_sub(dock.len());
    if master {
        dock.head.insert(dock.master, master::row(view, cx));
    }
    // 1. The gap above each section header: AGENTS, NEEDS YOU.
    for (gap, there) in [(&mut gap_agents, !agents.is_empty()), (&mut gap_needs, !top.is_empty())] {
        if there && !*gap && spare > 0 {
            *gap = true;
            spare -= 1;
        }
    }
    // 2. A gap above each space header in AGENTS (but the first): all or none.
    // (The last use of spare rows: PARKED never takes any, it is always its
    // one line.)
    if let Some(b) = &ib {
        // (The inbox: a gap between its bands, all or none, at the step
        // the frame settled on.)
        let (spaced, at) = b.section(agents.len() + spare, true);
        if at == agents_step && spaced.len() > agents.len() && spaced.len() <= agents.len() + spare {
            agents = spaced;
        }
    } else {
        let missing = group_gaps(&agents, w);
        if missing > 0 && missing <= spare {
            agents = spaced_groups(agents, w);
        }
    }
    let mut rows = top;
    frame.status = status;
    frame.card = card;
    if gap_needs {
        rows.push(Row::blank(w));
    }
    let at = rows.len();
    rows.extend(needs);
    frame.needs = at..rows.len();
    if gap_agents {
        rows.push(Row::blank(w));
    }
    let at = rows.len();
    rows.extend(agents);
    frame.agents = at..rows.len();
    let pinned: Vec<usize> = frame.agents.clone().filter(|&y| rows[y].pinned).collect();
    frame.pinned = pinned.first().zip(pinned.last()).map_or(at..at, |(a, b)| *a..b + 1);
    // Spare rows collect here (what spacing could not use); the dock sits
    // at the bottom.
    while rows.len() + dock.len() < h {
        rows.push(Row::blank(w));
    }
    let Dock { head, spaces, master: before, tail } = dock;
    let at = rows.len();
    // The master's row, or where it would be: right under the spaces.
    let y = at + before;
    frame.dock = at.min(h)..h;
    frame.spaces = (y - spaces).min(h)..y.min(h);
    frame.master = y.min(h)..(y + usize::from(master)).min(h);
    rows.extend(head);
    let at = rows.len();
    rows.extend(tail);
    rows.truncate(h);
    frame.parked = at.min(rows.len())..(at + 1).min(rows.len());
    frame.rows = rows;
    frame.step = step;
    frame.agents_step = agents_step;
    keep
}

/// Draw a frame into a ratatui buffer: each row's background (the
/// sidebar's own canvas, [`palette::CANVAS`], unless the row is a tile)
/// across the whole line, then its segments at the cells the layout
/// counted (a segment never spills into the next, whatever width ratatui
/// gives a grapheme). No cell is ever left the terminal's default.
pub fn paint(frame: &Frame, buf: &mut Buffer) {
    let area = buf.area;
    let canvas = Ink::Canvas.color();
    buf.set_style(area, Style::default().fg(palette::color("text")).bg(canvas));
    for (y, row) in frame.rows.iter().enumerate().take(usize::from(area.height)) {
        let y = area.y + y as u16;
        let row_bg = row.bg.map_or(canvas, Ink::color);
        buf.set_style(Rect::new(area.x, y, area.width, 1), Style::default().fg(palette::color("text")).bg(row_bg));
        put(buf, 0, y, &row.segs, row_bg);
    }
}

/// The PRESSED look, over `frame` already painted into `buf`: what a click on
/// row `y` is about to do `t` for, until it is done. A row or card (its
/// touching rows with that target) is lifted, its ground [`PRESSED_BG`]; a
/// chip (or anything in the rail, where a cap is the whole row) is inverted.
pub fn press(frame: &Frame, buf: &mut Buffer, t: &Target, y: u16) {
    let (area, canvas) = (buf.area, Ink::Canvas.color());
    let hit = |y: usize| -> Vec<u16> {
        let Some(r) = frame.rows.get(y) else { return Vec::new() };
        (0..frame.width.min(area.width)).filter(|&x| r.target_at(x) == Some(t)).collect()
    };
    let y = usize::from(y);
    let chip = frame.width < PRESS_LIFT_MIN || hit(y).len() * 2 < usize::from(frame.width);
    let touching = |y: &usize| !hit(*y).is_empty();
    let up = (0..y).rev().take_while(touching);
    let rows: Vec<usize> = if chip { vec![y] } else { up.chain((y..frame.rows.len()).take_while(touching)).collect() };
    for y in rows.into_iter().filter(|&y| y < usize::from(area.height)) {
        let ground = frame.rows[y].bg.map_or(canvas, Ink::color);
        for x in hit(y) {
            let c = &mut buf[(area.x + x, area.y + y as u16)];
            if chip {
                std::mem::swap(&mut c.fg, &mut c.bg);
            } else if c.bg == ground {
                c.bg = palette::color(PRESSED_BG);
            }
        }
    }
}

/// A pressed row's ground ([`press`]): a step over every tile and the
/// client's own lift.
const PRESSED_BG: Hue = "surface2";
/// Under this many columns (the rail) a pressed row inverts instead.
const PRESS_LIFT_MIN: u16 = 8;

/// `segs` drawn on row `y` from cell `x0` of the buffer's area, each at the
/// cells the layout counted (a segment never spills into the next, whatever
/// width ratatui gives a grapheme), clipped at the area's edge.
///
/// Each cluster ([`clusters`], the layout's own cells: WezTerm's) goes in at
/// the column the layout counted, and where ratatui would size it otherwise
/// (`❤️`: two cells to `unicode-width`, one as WezTerm draws it) its head
/// cell carries [`CellDiffOption::ForcedWidth`], so the diff emits the next
/// cell where WezTerm's cursor really is. A zero-cell cluster (a soft
/// hyphen) is not drawn. (2026-10-22: with `set_stringn` the rest of such a
/// row landed a cell off on screen, the last cell wrapping onto the next
/// row; then the cells were tmux's, so a `✌` left a stale cell after it.)
pub(crate) fn put(buf: &mut Buffer, x0: usize, y: u16, segs: &[Seg], row_bg: Color) {
    let area = buf.area;
    let mut x = x0;
    for s in segs {
        let sw = dwidth(&s.text);
        let room = usize::from(area.width).saturating_sub(x);
        if sw > 0 && room > 0 {
            let mut st = Style::default().fg(s.fg.color()).bg(s.bg.map_or(row_bg, Ink::color));
            if s.bold {
                st = st.add_modifier(Modifier::BOLD);
            }
            if s.italic {
                st = st.add_modifier(Modifier::ITALIC);
            }
            let end = x + sw.min(room);
            buf.set_style(Rect::new(area.x + x as u16, y, (end - x) as u16, 1), st);
            let mut cx = x;
            for (t, cw) in clusters(&s.text) {
                if cx + cw > end {
                    break; // no half a glyph at the edge
                }
                if cw > 0 {
                    // (A control character keeps its cell, blank.)
                    let sym = if t.contains(char::is_control) { " " } else { t.as_str() };
                    let cell = &mut buf[(area.x + cx as u16, y)];
                    cell.set_symbol(sym).set_style(st);
                    if sym.cell_width() != cw as u16 {
                        cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::new(cw as u16).unwrap_or(NonZeroU16::MIN)));
                    }
                    for k in cx + 1..cx + cw {
                        buf[(area.x + k as u16, y)].set_symbol(" ").set_style(st);
                    }
                }
                cx += cw;
            }
        }
        x += sw;
    }
}

fn sgr(fg: Color, bg: Color, m: Modifier) -> String {
    let mut s = String::from("\x1b[0");
    match fg {
        Color::Rgb(r, g, b) => s.push_str(&format!(";38;2;{r};{g};{b}")),
        Color::Indexed(n) => s.push_str(&format!(";38;5;{n}")),
        _ => {}
    }
    match bg {
        Color::Rgb(r, g, b) => s.push_str(&format!(";48;2;{r};{g};{b}")),
        Color::Indexed(n) => s.push_str(&format!(";48;5;{n}")),
        _ => {}
    }
    if m.contains(Modifier::BOLD) {
        s.push_str(";1");
    }
    if m.contains(Modifier::ITALIC) {
        s.push_str(";3");
    }
    s.push('m');
    s
}

/// A buffer as truecolour ANSI lines (`sidebar --once`): one SGR per style
/// change, the cells under a wide grapheme skipped as a terminal would. A
/// [`Color::Reset`] background writes no background at all.
pub fn to_ansi(buf: &Buffer) -> String {
    let mut out = String::new();
    let area = buf.area;
    for y in area.top()..area.bottom() {
        let mut last = None;
        let mut skip = 0usize;
        for x in area.left()..area.right() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let c = &buf[(x, y)];
            let key = (c.fg, c.bg, c.modifier);
            if last != Some(key) {
                out.push_str(&sgr(c.fg, c.bg, c.modifier));
                last = Some(key);
            }
            out.push_str(c.symbol());
            skip = usize::from(c.cell_width()).saturating_sub(1); // ForcedWidth too
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

mod compact;
mod desk;
mod inbox;
mod master;
mod shelf;

#[cfg(test)]
mod tests;
