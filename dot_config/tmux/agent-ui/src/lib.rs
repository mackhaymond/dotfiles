//! # agent-ui core
//!
//! The data, ordering, actions and helpers behind the agent sidebar (a
//! herdr-style WezTerm split) and the Option-W tmux popup menu. A faithful
//! port of `scripts/agent-roster.py`'s model; the UIs live in
//! `src/sidebar*.rs` and `src/menu*.rs` and build only on what is here.
//!
//! ## The loop a UI runs
//!
//! ```no_run
//! use agent_ui::{Core, Tmux, Actions};
//! let mut core = Core::new(Tmux::from_env());
//! let actions = Actions::new(core.tmux.clone());
//! let client = Some("/dev/ttys004");
//! loop {
//!     let view = core.refresh(client);         // ONE tmux call; never waits on git status
//!     // draw `view` ... then on input:
//!     // actions.go(&core.snapshot, client.unwrap(), &agent.window_id, &agent.session)
//!     std::thread::sleep(std::time::Duration::from_secs(1)); // REFRESH
//! #   break;
//! }
//! ```
//!
//! - **Cadence.** The Python refreshes once a second ([`REFRESH`]) and redraws
//!   only when the frame changed. `@agent_blink` (the pulse) is a global the
//!   watcher flips every second, read from the same snapshot, so a 1 s tick
//!   can alias against it (two frames in one phase). A UI that wants a
//!   steadier pulse may refresh at 0.5 s; the snapshot is cheap (~5 ms).
//!   The view's own colours ([`Agent::color`], [`Agent::flag`]) already
//!   have that phase applied (the window the client is on never pulses);
//!   that pulse freezes when the watcher stops (it stops flipping), exactly
//!   like the tab bar. The sidebar's working key-cap blink is NOT that
//!   pulse: it follows the wall clock (`sidebar::layout::blink_on`, one
//!   second on, one off, the client's own card included) on the spinner's
//!   redraws, since a snapshot-borne `@agent_blink` would stutter. The
//!   sidebar does not poll for changes: it wakes on Darwin notices
//!   ([`sidebar::notice`]) and keeps the 0.5 s tick only while something it
//!   draws pulses.
//! - **Input between refreshes** must be resolved against the frame ON
//!   SCREEN (the Python handles queued input before redrawing): keep the
//!   last drawn [`ViewModel`]/labels/click targets until the next draw.
//! - **After a move** (go/next/back) refresh at once so the highlight
//!   follows without waiting a tick (Strip.click).
//! - **Git** ([`Space::branch`], [`Space::git`]) fills in over the first
//!   refreshes: status arrives from a background thread; call
//!   [`Core::rebuild`] (no tmux call) on the next tick to pick it up.
//!
//! ## Modules
//!
//! - [`tmux`]: the server handle ([`Tmux`], socket override
//!   `AGENT_UI_TMUX_SOCKET`), the snapshot format and its parse
//!   ([`Snapshot`], [`Window`], [`Client`]).
//! - [`status`]: every status shown, from the shared `agent_state` library
//!   (its verdicts over agent-ui's own snapshot, [`Window::rec`]).
//! - [`model`]: the verdicts as buckets ([`Cat`], [`Counts`]), colours
//!   (`dot_color`, `flag`), glyphs and words, and the NEEDS YOU order
//!   ([`model::returned`]: the library's `returned` verdict).
//! - [`view`]: [`ViewModel`] = needs + spaces (with agents) + parked + log +
//!   counts, and [`Core`], the read side in one struct.
//! - [`bands`]: which section of the sidebar each agent and shell goes in,
//!   and in what order ([`bands::bands`], by space or by state): every
//!   renderer draws the same bands.
//! - [`actions`]: [`Actions`] (go, next, back, goto_session, unstash, park,
//!   close, restart_watcher, agent_pane, peek), [`pick_agent_pane`],
//!   `watcher_age`.
//! - [`answer`]: allow / deny an agent's permission prompt from here, once
//!   a capture shows Claude Code's dialog on its pane.
//! - [`wezterm`]: the sidebar's marker OSC, mouse mode, client resolution
//!   and focus hand-back ([`WeztermLink`]).
//! - [`pins`]: PINNED agents (`@agent_pinned`), toggled and kept across a
//!   restore in `pins.json` by session id.
//! - [`stashed`]: the stashed agents that are no window any more: the
//!   pinned entries of closed-tabs.sh's history, listed as Parked rows.
//! - [`hotkeys`]: the sticky slots' number labels.
//! - [`insight`]: per agent, from its transcript: its uncommitted diff (the
//!   files IT edited), what it is doing, how full its context is.
//! - [`diff`]: that uncommitted diff in a popup (`agent-ui diff`).
//! - [`launch`]: ⌘E, the agent launcher popup (`agent-ui launch`).
//! - [`overview`]: ⌥W ⇥, every agent on one full screen (`agent-ui
//!   overview`): one list by state, what each is doing, its ETR and % done.
//! - [`review`]: prefix O, the "review old agents" popup (`agent-ui review`).
//! - [`git`]: `git_head` (pure file reads) and the [`GitCache`].
//! - [`events`]: the event log reader.
//! - [`text`]: cell widths, `clip`, `fit_label`, `ago`, `sanitize`.
//! - [`palette`]: the colour table ([`palette::HEX`], byte-identical to the
//!   Python's; cua-notch check-invariants section 65 guards it).
//! - [`ansi`]: `capture-pane -e` → styled lines for peeks.
//! - [`json`]: the small JSON value used by `dump` and `wezterm cli list`.
//! - [`collate`]: libc collation (names sorted for people).
//! - [`proc`]: subprocesses with deadlines.

pub mod actions;
pub mod ansi;
pub mod answer;
pub mod bands;
pub mod collate;
pub mod diff;
pub mod events;
pub mod git;
pub mod hotkeys;
pub mod insight;
pub mod json;
pub use agent_state::obj;
pub mod keys;
pub mod launch;
pub mod menu;
pub mod model;
pub mod overview;
pub mod palette;
pub mod pins;
pub mod proc;
pub mod progress;
pub mod review;
pub mod sessions;
pub mod sidebar;
pub mod sleep_view;
pub mod stamps;
pub mod stashed;
pub mod status;
pub mod text;
pub mod tmux;
pub mod view;
pub mod wezterm;

pub use actions::{pick_agent_pane, Actions};
pub use collate::Collator;
pub use events::{Event, EventLog};
pub use git::{GitCache, GitStatus};
pub use model::{Cat, Counts, Flag};
pub use tmux::{Client, Snapshot, Socket, Tmux, Window};
pub use view::{Agent, Core, LogEntry, Need, Parked, SlotMemo, Space, ViewModel};
pub use wezterm::WeztermLink;

/// agent-roster.py `REFRESH`: one snapshot a second.
pub const REFRESH: std::time::Duration = std::time::Duration::from_secs(1);
