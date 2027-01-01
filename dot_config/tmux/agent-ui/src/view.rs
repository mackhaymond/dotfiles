//! The view model both UIs draw from: one [`ViewModel`] per refresh.
//!
//! Built from one [`Snapshot`] (agent-roster.py `Roster.load` +
//! `Strip.strip_model`), plus the git cache and the event log:
//!
//! - `needs`: the status library's `returned` verdict in its order
//!   ([`model::returned`], what `agent-status returned` and so agent-jump.sh
//!   `list` print). Each entry is the window's row in its record's session
//!   (a linked window's first non-hidden one), where a jump lands.
//! - `spaces`: one per tmux session, sorted by name (code point order, the
//!   Python `sorted()`), minus HIDDEN (agents, scratch, btop-popup, master;
//!   exact names) and the stash. Each carries its counts, its ACTIVE window's
//!   cwd and branch, and the repo's ahead/behind/dirty when known.
//! - `spaces[i].agents`: that session's windows that have an agent state, plus
//!   the window the client is on, in WINDOW INDEX order. Fixed: a state change
//!   recolours a row where it is and never moves it. (The Python strip sorted
//!   by rank first; the new layout deliberately does not.) `plain` holds the
//!   rest (plain shells), for a "show all" toggle.
//! - PENDING spaces (`@spaces` on only): each claude in the hidden `pending`
//!   session that holds a space number (`@pending_space`) is a space of its
//!   own ([`Space::pending`]), at that number, in its `@pending_color`, its
//!   one agent the claude ([`Agent::pending`]). The session's other windows
//!   (none, normally) stay as before.
//! - `parked`: the stash's windows by index; a UI with a [`Core`] merges in
//!   the stashed entries (closed-tabs.sh's pinned history, no window) by
//!   stash age ([`ViewModel::add_stashed`]).
//! - `log`: the newest events, newest first.
//! - `counts`: the header's per-state counts over every shown session
//!   (stash and HIDDEN excluded), each window id once.
//! - every agent's `slot`: its sticky number key ([`assign_slots`]), and
//!   `slot_width`, the digit count every label is padded to.

use crate::collate::Collator;
use crate::events::{Event, EventLog};
use crate::git::{GitCache, GitStatus};
use crate::hotkeys;
use crate::json::Value;
use crate::model::{self, Cat, Counts, Flag};
use crate::obj;
use crate::text;
use crate::tmux::{Snapshot, Tmux, Window, HOLD, PENDING};
use std::collections::HashMap;

/// The agents that hold a number key: the watcher's `slot_active`, mirrored
/// (agent-tab-watcher.sh `reconcile_slots` STAMPS these numbers, so the UI
/// must hold exactly the windows it does, or a newcomer is shown a number
/// and then jumps to its real stamp). Read off the RAW @agent_state with a
/// fresh @agent_pending ([`Window::pending_fresh`]), a workflow or a cua
/// flag, as the watcher reads them. A slot is a key, not a status: what the
/// row SHOWS is the library's verdict ([`Window::rec`]).
pub fn holds_slot(w: &Window, now: f64) -> bool {
    let active = match w.raw_state.trim() {
        "running" | "failed" | "needs-input" | "done" => true,
        "idle" => w.pending_fresh(now),
        _ => false,
    };
    active || !w.workflow.is_empty() || !w.cua.is_empty()
}

/// The provisional numbers this process has shown, by window id: an
/// Active agent the watcher has not stamped yet keeps the number it was
/// first shown with until it is stamped (the stamp wins) or leaves the
/// Active set, so a later arrival that sorts before it can never take it.
/// The menu and the sidebar each hold one ([`Core::slots`]) across frames.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlotMemo {
    held: HashMap<String, u32>,
}

impl SlotMemo {
    /// The provisional number remembered for `window_id`.
    pub fn get(&self, window_id: &str) -> Option<u32> {
        self.held.get(window_id).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// The window id's number, `@12` → 12 (unparseable: last).
pub(crate) fn id_num(id: &str) -> u64 {
    id.strip_prefix('@').and_then(|n| n.parse().ok()).unwrap_or(u64::MAX)
}

/// Every Active window's slot (window id → number), computed the way
/// agent-tab-watcher.sh `reconcile_slots` does, from the same snapshot, so a
/// UI never shows a new agent unnumbered for the watcher's tick (the watcher
/// stamps the same numbers within about a second):
///
/// 1. Eligible: [`holds_slot`], and linked into at least one session outside
///    agent-jump.sh's EXCLUDE (`agent_state::publish::excluded`: agents,
///    stash, scratch, btop-popup). Its VISIBLE link is the one with the
///    byte-order SMALLEST session name (then the lower index). A parked or
///    hidden-only window, and every non-Active one, gets nothing.
/// 2. Keep stamps: an eligible window keeps its valid `@agent_slot`
///    ([`crate::tmux::parse_slot`]). On a duplicate the lower NUMERIC window
///    id keeps it. A stamp on a window that is no longer eligible is
///    ignored: its number is free at once.
/// 3. Remembered: every other eligible window (no stamp, junk, a
///    duplicate's loser) that `memo` holds a number for keeps it, unless a
///    stamp now holds that number (the stamp wins; rare once the hook stamps
///    synchronously).
/// 4. Fill: the rest take the LOWEST number free of both the stamps and the
///    remembered numbers, in (visible session name in plain BYTE order,
///    never the locale's collation, so "Zeta" < "alpha"; that link's window
///    index; numeric window id) order. The watcher sorts the same way.
///
/// `memo` is then exactly the provisional numbers given (steps 3 and 4): a
/// window stamped or no longer Active drops out of it. Nobody else's number
/// changes, so a freed slot leaves a gap and the next agent to become
/// active fills the lowest one. With an empty memo this is the watcher's
/// assignment exactly. `now` (epoch seconds) dates answered prompts
/// ([`holds_slot`]).
///
/// No windows at all leaves `memo` alone: a live server always has one, so
/// that is a failed or timed-out snapshot (2026-10-22), and forgetting the
/// provisional numbers then would renumber unstamped agents on the next
/// good one.
pub fn assign_slots(windows: &[Window], now: f64, memo: &mut SlotMemo) -> HashMap<String, u32> {
    if windows.is_empty() {
        return HashMap::new();
    }
    /// A window's link: (session, window index), ordered as a tuple: the
    /// session name by bytes (`str`'s `Ord`), then the index.
    type Link<'a> = (&'a str, u32);
    // Each window id once: its stamp and its visible link.
    let mut seen: HashMap<&str, (&Window, Option<Link>)> = HashMap::new();
    for w in windows {
        let vis = (!agent_state::publish::excluded(&w.session)).then_some((w.session.as_str(), w.index));
        let e = seen.entry(w.id.as_str()).or_insert((w, None));
        if let Some(v) = vis {
            if e.1.is_none_or(|cur| v < cur) {
                e.1 = Some(v);
            }
        }
    }
    let mut eligible: Vec<(&str, Link, Option<u32>)> = seen
        .into_iter()
        .filter_map(|(id, (w, vis))| Some((id, vis?, w.slot)).filter(|_| holds_slot(w, now)))
        .collect();
    // Deterministic: (visible link, window id), the fill order.
    eligible.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| id_num(a.0).cmp(&id_num(b.0))).then_with(|| a.0.cmp(b.0)));
    let mut held: HashMap<u32, &str> = HashMap::new();
    let mut need: Vec<&str> = Vec::new();
    for &(id, _, stamp) in &eligible {
        match stamp {
            Some(s) => match held.get(&s) {
                None => {
                    held.insert(s, id);
                }
                Some(&keep) if id_num(id) < id_num(keep) => {
                    held.insert(s, id);
                    need.push(keep);
                }
                Some(_) => need.push(id),
            },
            None => need.push(id),
        }
    }
    // A duplicate's loser joins in fill order, not in discovery order.
    let rank: HashMap<&str, usize> = eligible.iter().enumerate().map(|(i, e)| (e.0, i)).collect();
    need.sort_by_key(|id| rank[id]);
    let mut out: HashMap<String, u32> = held.iter().map(|(&s, &id)| (id.to_string(), s)).collect();
    // Remembered provisional numbers first, so no newcomer can take one.
    let mut fresh: Vec<&str> = Vec::new();
    for id in need.iter().copied() {
        match memo.get(id).filter(|n| !held.contains_key(n)) {
            Some(n) => {
                held.insert(n, id);
                out.insert(id.to_string(), n);
            }
            None => fresh.push(id),
        }
    }
    let mut next = 1;
    for id in fresh {
        while held.contains_key(&next) {
            next += 1;
        }
        held.insert(next, id);
        out.insert(id.to_string(), next);
    }
    memo.held = need.iter().map(|&id| (id.to_string(), out[id])).collect();
    out
}

/// One window as a row: everything a UI needs to draw it, already decided.
#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub window_id: String,
    pub session: String,
    pub index: u32,
    /// window_name.
    pub name: String,
    /// The state word of the library's `show` verdict ([`Window::state`];
    /// "" = no agent).
    pub state: String,
    /// Count bucket (None: plain shell).
    pub cat: Option<Cat>,
    /// agent-roster.py `rank` (0 failed .. 4 other, 9 none).
    pub rank: u8,
    /// The state shape (✕ ◉ ✓ ◐ ⏸ ○), " " for a plain shell.
    pub glyph: &'static str,
    /// The palette colour of the shape (Roster.dot, pulse applied), None
    /// for a plain shell.
    pub color: Option<&'static str>,
    /// Summary, else window name (@stash_label first for parked rows).
    pub title: String,
    /// `title` split at its first `/` (agent-roster.py `fit_label`'s split):
    /// the project with its slash, and the rest. No slash: ("", title).
    pub project: String,
    pub short_title: String,
    /// @agent_detail_kind / its word (perm, asks, fail, done, run) / @agent_detail.
    pub detail_kind: String,
    pub detail_word: Option<&'static str>,
    pub detail: String,
    /// The epoch from @agent_since and its `ago()`.
    pub since: Option<i64>,
    pub age: String,
    /// The state in words ("waiting on you", "done · fleet out", ...).
    pub state_words: &'static str,
    /// @agent_kind (claude|codex|opencode|grok) and its glyph (✳ ⬢ U+F489 ✦).
    pub kind: String,
    pub kind_glyph: Option<&'static str>,
    /// The harness running it (`@agent_harness`, else `@agent_kind`:
    /// [`model::Harness::of`]): the sidebar card's mark under its letter.
    /// A SHELL (no state) reads `@agent_harness` alone (⌘E's hookless
    /// agents; a stale `@agent_kind` says nothing): its row's glyph.
    pub harness: model::Harness,
    pub workflow: bool,
    pub cua: bool,
    /// `@agent_ask_bg` is set: a needs-input raised by a turn that ended
    /// asking while its background work is still out; `bg_count`, how much
    /// of it, when known ([`model::ask_bg_count`]).
    pub ask_bg: bool,
    /// An ask he has looked at and not answered (the library's `owed`): the
    /// row keeps its place (working, idle) and the ask's yellow.
    pub owed: bool,
    pub bg_count: Option<u32>,
    /// Its work is out besides the turn (the library's `work.out`: its own
    /// background work, or working or asking children): the tab's gear.
    pub work_out: bool,
    /// The side flag (workflow ⚙ / cua ◎) and its colour, pulse applied.
    pub flag: Option<(Flag, &'static str)>,
    /// Failed, needs-you or done ([`Window::attention`]).
    pub attention: bool,
    /// Work in flight, for DISPLAY only ([`Window::in_flight`]: show
    /// working, work out, a live drive; an ask alone is not). Decisions
    /// read the verdicts: [`Agent::safe_to_close`], [`Agent::prompt_up`].
    pub in_flight: bool,
    /// The library's `safe_to_close` verdict ([`Window::safe_to_close`]).
    pub safe_to_close: bool,
    /// Its own turn is open (the library's `turn.open`).
    pub turn_open: bool,
    /// A permission prompt is ON SCREEN: the library's `dialog` verdict for
    /// a permission gate ([`Window::perm_dialog`]; what allow / deny can
    /// answer, [`crate::answer::answerable`]).
    pub prompt_up: bool,
    /// A Stop held for its work (the library's `work.held`: `running` with
    /// its turn closed).
    pub held: bool,
    /// The `show` verdict is loud (an unseen ask or finish, a failure); a
    /// seen ask stays in NEEDS YOU, quiet.
    pub loud: bool,
    /// The `show` verdict's reason, one line ("turn running, 2 subagents
    /// busy", "needs you: question (seen)", "pause flag set, turn ended").
    pub why: String,
    /// A working agent reporting what it does (@agent_detail_kind run).
    pub run_detail: bool,
    /// The window the client is on (by window id, as the Python).
    pub is_current: bool,
    /// window_active in its session.
    pub active: bool,
    pub panes: u32,
    /// The active pane's cwd.
    pub path: String,
    /// The sticky number key ([`assign_slots`]; set by [`ViewModel::build`],
    /// None from [`Agent::from_window`] alone). None: not in the Active set
    /// (idle, a plain shell, parked).
    pub slot: Option<u32>,
    /// The AGENT NUMBER in the sidebar's space scope ([`ViewModel::apply_scope`]):
    /// its 1-based position among its session's windows with an agent state,
    /// by window index. None outside space scope and for a plain shell.
    pub ordinal: Option<u32>,
    /// The agent's lifetime LETTER (`@agent_key`, [`crate::menu::letters`]):
    /// set by the sidebar (the menu keeps its own map); None from
    /// [`Agent::from_window`] alone, and past 52 (26 single letters, then
    /// the 26 overflow keys `;a`).
    pub letter: Option<crate::menu::letters::Letter>,
    /// stash.sh's `@stash_sel`: in prefix v's range selection.
    pub selected: bool,
    /// What a WORKING agent is doing right now, in a few words, from its
    /// transcript (the sidebar's `activity::Activity`); None otherwise and
    /// from [`Agent::from_window`] alone.
    pub blurb: Option<String>,
    /// A Codex agent's rollout (transcript) path (`@agent_rollout`), "" for
    /// any other: where its blurb comes from.
    pub rollout: String,
    /// Its diff, doing line and context fullness, from its transcript (the
    /// sidebar's [`crate::insight::Insights`], a refresh or two behind);
    /// None otherwise and from [`Agent::from_window`] alone.
    pub insight: Option<crate::insight::Insight>,
    /// The window is its space's HOME (`@space_home` 1): the space itself,
    /// never a shell row of its own and never lettered.
    pub home: bool,
    /// What a SHELL row says ([`shell_label`]): the folder while it sits at
    /// a shell prompt, else the running command.
    pub shell: String,
    /// `@agent_pinned` (when it was pinned, epoch seconds): the sidebar
    /// lists a pinned AGENT in its PINNED section ([`ViewModel::pins_split`]).
    pub pinned: Option<i64>,
    /// A pinned agent's ⌥W digit (1-9, [`crate::pins::pin_keys`]): set by the UIs
    /// from the snapshot, None from [`Agent::from_window`] alone.
    pub pin_key: Option<u8>,
    /// `@agent_kept` (when it was kept or last confirmed, epoch seconds): the
    /// sidebar lists a KEPT agent ([`Agent::is_kept`]) in its KEPT section,
    /// right under PINNED ([`ViewModel::pins_split`]). A pin wins: a window
    /// with both is a pin.
    pub kept: Option<i64>,
    /// The agent SAID it is safe to settle, and what it recommends
    /// (`@agent_settle`, [`SettleRec::parse`]); None for a window that is
    /// no agent, or with nothing published. Read, never derived: the
    /// inbox shelf's SETTLE block lists it only while the library's
    /// `safe_to_close` verdict also holds ([`Agent::settles`]).
    pub settle: Option<SettleRec>,
    /// A PENDING SPACE's claude ([`Window::is_pending`]) in a view with
    /// `@spaces` on: the space it is building. None otherwise (spaces off:
    /// the classic view, unchanged).
    pub pending: Option<Pending>,
    /// A RATE-LIMITED agent (`show` limited, [`Window::limited`]):
    /// its limit. None for every other agent, a limited one Mack prompted
    /// again (running) included. Its mark is [`model::LIMIT_GLYPH`] in
    /// [`model::LIMIT_HUE`], its words `limit`.
    pub limit: Option<model::Limit>,
    /// `@thread_at` as stamped: when Mack last prompted this window himself
    /// (epoch seconds; None: a restore, an older window, a peer-only agent).
    /// The folding reads [`Agent::prompted_at`].
    pub thread_at: Option<i64>,
    /// A delegated CHILD (an external subagent: agent-spawn, abby-delegate)
    /// by THE verdict ([`kid_roots`]): the ROOT it folds under (its parent,
    /// or a grandchild's grandparent). No card, NEEDS YOU entry, pin or
    /// letter of its own: it folds into its root's card
    /// ([`ViewModel::kids_split`]).
    pub child_of: Option<String>,
    /// A PARENT's children as the library counts them ([`Window::kids`]):
    /// its card's `N working` while any works.
    pub kids: Option<model::Kids>,
    /// The children nested under this card (set by
    /// [`ViewModel::kids_split`], in window order; empty otherwise). Every
    /// descendant, grandchildren included; [`Agent::family`] orders them.
    pub nested: Vec<Agent>,
    /// `@agent_child` as read: the IMMEDIATE parent's window id (a
    /// grandchild's names its parent, where [`Agent::child_of`] names the
    /// root). None for any window that is no child.
    pub parent: Option<String>,
    /// How far under its root a child of THE verdict sits ([`kid_depth`]: 1
    /// the root's own child, 2 a grandchild); 0 for any other window. Set by
    /// [`ViewModel::build`].
    pub depth: u8,
    /// `@agent_spawn_task`, scrubbed: an agent-spawn child's one-line task,
    /// the title its kid row shows ([`Agent::kid_title`]). "" = none.
    pub task: String,
    /// `@agent_spawn_result`: `ready` (a finish its parent has not
    /// collected), `read`, or "".
    pub result: String,
    /// `@agent_kid_orphan`, scrubbed: set on an EX-child whose parent's
    /// agent is gone (the old parent's letter, else its window id); its
    /// card says [`ORPHAN_TAG`].
    pub orphan: String,
    /// A child drawn as its OWN card away from its root (space scope, the
    /// root in another space: [`ViewModel::kids_split`]): its `↳ a · work`
    /// tag (the root's letter and space). None otherwise.
    pub away: Option<String>,
    /// `@snooze_back`: a SNOOZED tab that woke and came back by itself, at
    /// this epoch (seconds), and Mack has not landed on it since (tmux's
    /// hooks unset it then). Agents and shells alike. Not an ask: never
    /// NEEDS YOU, never `attention`; the sidebar's peach `󰀠 back`, a tier
    /// under every louder state ([`crate::sidebar::layout`] "Back from a
    /// snooze"). None: unmarked, and ALWAYS for a CHILD (`@agent_child`;
    /// in a built view THE verdict, [`kid_roots`]): it folds under its
    /// root's card, which carries the mark, so a child's own is ignored
    /// everywhere (its card, the folds, the counts).
    pub back: Option<i64>,
    /// ASLEEP (agent sleep, `@agent_asleep`): agent-sleep.sh ended its agent
    /// process to free the memory; the pane shows the sleep viewer until
    /// Space Space wakes it. The library's `asleep_dormant` (the marker set,
    /// no live harness), so a woken agent whose marker is not cleared yet
    /// is not asleep. Its status is an idle agent's in every respect; the
    /// sidebar adds only a small sleep icon in the row's word slot
    /// ([`crate::sidebar::layout`] `ASLEEP_ICON`), nothing else changes.
    pub asleep: bool,
    /// `@agent_progress`: its own % done report
    /// ([`crate::progress::Report::parse`]); None: none (unset by the
    /// indicator when a new ask begins, or malformed).
    pub progress: Option<crate::progress::Report>,
    /// `@agent_goal`, one scrubbed line: what its ETR is for ("" = none).
    /// Drawn through [`Agent::goal_now`].
    pub goal: String,
    /// `@agent_turn_start`: when its current turn began (None: unset).
    pub turn_start: Option<i64>,
    /// A PARENT's tab children's mean progress (0..=1,
    /// [`crate::progress::kids_progress`]), what fills its report's span
    /// (`until`). Set by [`ViewModel::build`] for a report with a span;
    /// None otherwise, and from [`Agent::from_window`] alone.
    pub kids_progress: Option<f64>,
    /// `@agent_progress_hooked`: its Codex progress hooks are proven live
    /// ([`crate::tmux::Window::progress_hooked`]), so a missing report reads
    /// `?%` as on Claude Code ([`crate::progress::enforced`]).
    pub progress_hooked: bool,
    /// `@tab_busy`: what a script says it is doing to this tab. Read it
    /// through [`Agent::busy_at`], never alone (it goes stale).
    pub busy: Option<Busy>,
    /// What THIS sidebar just started on this tab, shown until the script's
    /// own mark (or the result) is in. Set by the sidebar, never by a
    /// snapshot.
    pub local: Option<Verb>,
    /// `@agent_born` of a tab whose agent has not shown up yet
    /// ([`Agent::starting`]); None once anything else is known of it.
    pub born: Option<i64>,
}

/// How long a `@tab_busy` mark counts, in seconds: past it the script that
/// set it died. tab-busy-lib.sh's BUSY_TTL: keep the two the same.
pub const BUSY_TTL: i64 = 45;
/// A mark stamped further ahead than this (seconds) is junk, not clock skew.
const BUSY_AHEAD: i64 = 5;
/// How long a born tab may wait for its agent (the watcher's BIRTH_GRACE).
pub const STARTING_FOR: i64 = 30;

/// What is being done to a tab right now. The first eight are `@tab_busy`'s
/// (tab-busy-lib.sh); the rest are the sidebar's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Parking,
    Snoozing,
    Closing,
    Settling,
    Sleeping,
    Waking,
    Moving,
    Opening,
    /// Born an agent, its agent not up yet ([`Agent::starting`]).
    Starting,
    /// A permission prompt being answered from its card.
    Allowing,
    Denying,
}

impl Verb {
    /// The words `@tab_busy` takes.
    const MARKS: [(&'static str, Verb); 8] = [
        ("parking", Verb::Parking), ("snoozing", Verb::Snoozing), ("closing", Verb::Closing), ("settling", Verb::Settling),
        ("sleeping", Verb::Sleeping), ("waking", Verb::Waking), ("moving", Verb::Moving), ("opening", Verb::Opening),
    ];

    /// As a row says it.
    pub fn word(self) -> &'static str {
        match self {
            Verb::Parking => "parking…",
            Verb::Snoozing => "snoozing…",
            Verb::Closing => "closing…",
            Verb::Settling => "settling…",
            Verb::Sleeping => "sleeping…",
            Verb::Waking => "waking…",
            Verb::Moving => "moving…",
            Verb::Opening => "opening…",
            Verb::Starting => "starting…",
            Verb::Allowing => "allowing…",
            Verb::Denying => "denying…",
        }
    }
}

/// One `@tab_busy` mark: the verb and when it was set (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy {
    pub verb: Verb,
    pub at: i64,
}

impl Busy {
    /// `"<verb> <epoch>"`; None for anything else (an unknown verb, no
    /// stamp, words after it).
    pub fn parse(raw: &str) -> Option<Busy> {
        let mut f = raw.split_whitespace();
        let (verb, at) = (f.next()?, f.next()?);
        if f.next().is_some() || !at.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let verb = Verb::MARKS.iter().find(|(w, _)| *w == verb)?.1;
        Some(Busy { verb, at: at.parse().ok()? })
    }

    /// Still counts at `now`: set within [`BUSY_TTL`], not in the future.
    pub fn live(self, now: f64) -> bool {
        let age = now.floor() as i64 - self.at;
        (-BUSY_AHEAD..BUSY_TTL).contains(&age)
    }

    /// What this mark says is being done at `now`, THE rule (a row's word, a
    /// park's check): while it is [`Busy::live`], and `waking` only while the
    /// tab is `asleep` (nobody clears that mark: the agent coming up ends it).
    pub fn verb_at(self, now: f64, asleep: bool) -> Option<Verb> {
        (self.live(now) && (self.verb != Verb::Waking || asleep)).then_some(self.verb)
    }
}

/// ASLEEP ([`Agent::asleep`]), from the window's own options.
fn asleep(w: &Window) -> bool {
    !w.state.is_empty() && agent_state::verdict::asleep_dormant(&w.rec)
}

/// What a script's own mark says is being done to window `w` at `now`
/// ([`Busy::verb_at`]), as its row says it.
pub fn marked(w: &Window, now: f64) -> Option<Verb> {
    w.tab_busy.and_then(|b| b.verb_at(now, asleep(w)))
}

/// What an ex-child's card says once its parent's agent is gone
/// (`@agent_kid_orphan`, [`Agent::kin_tag`]).
pub const ORPHAN_TAG: &str = "↳ (parent gone)";

/// [`ORPHAN_TAG`]'s short form, where a narrow card has no room for it.
pub const ORPHAN_SHORT: &str = "↳ gone";

/// The arrow a kin tag starts with ([`Agent::away`], [`ORPHAN_TAG`]).
pub const KIN_MARK: &str = "↳ ";

/// What a limit with no reset time says when the indicator gave no words
/// (`@agent_detail` empty): neutral, never a guessed model name.
pub const MODEL_LIMIT: &str = "model limit";

/// The indicator's words for a limit with no reset time (`@agent_detail`,
/// already sanitized: "Opus limit · /model to switch"; blanks collapsed),
/// else [`MODEL_LIMIT`]: (the part before ` · `, the rest).
pub fn limit_detail(detail: &str) -> (String, String) {
    let d = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    if d.is_empty() {
        return (MODEL_LIMIT.to_string(), String::new());
    }
    match d.split_once(" · ") {
        Some((head, rest)) => (head.to_string(), rest.to_string()),
        None => (d, String::new()),
    }
}

/// A rate-limited agent's limit in words, for a row with one line for it
/// (the menu's reason): the word, then what to know, by its
/// [`model::Stage`] at `now`. `limit` / `resets Tue 1:00 AM`
/// ([`text::when`]), `resetting` (inside agent-pause.py's grace), `reset
/// passed`, `reset unknown` (would not parse, absurdly far); no reset time:
/// the indicator's words (`detail`, [`limit_detail`]); lifted, `limit
/// lifted` / `waiting for you` (the menu's ⏎ goes to the window; the
/// sidebar card's chip is the resume).
pub fn limit_words(l: &model::Limit, detail: &str, now: f64) -> (String, String) {
    let limit = |t: &str| ("limit".to_string(), t.to_string());
    match l.stage(now) {
        model::Stage::Lifted => ("limit lifted".into(), "waiting for you".into()),
        model::Stage::NoTime => limit_detail(detail),
        model::Stage::Unknown => limit("reset unknown"),
        model::Stage::Passed => limit("reset passed"),
        model::Stage::Resetting => limit("resetting"),
        model::Stage::Resets(r) => limit(&format!("resets {}", text::when(r, now))),
    }
}

/// The stale-agent sweep's verdict on an agent long idle ([`Agent::stale`]):
/// a quiet hint on its sidebar card, never an action (docs/agent-roster.md
/// "Stale agents").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    /// Nothing it edited is uncommitted: `close?`.
    Close,
    /// Files it edited are still uncommitted: `unsaved work`.
    Unsaved,
}

/// `@agent_stale_after` unset: 3 hours.
pub const STALE_AFTER_DEFAULT: i64 = 3 * 3600;

/// How long a KEPT tab waits before it asks "still need this?" when
/// `@kept_ask_days` is unset: 3 days (kept.sh's default too).
pub const KEPT_ASK_DEFAULT: i64 = 3 * 86_400;

/// `@kept_ask_days` (raw, whole days) → seconds: digits as given (`0`: it
/// never asks); unset or anything that is not all digits, the default
/// ([`KEPT_ASK_DEFAULT`]). kept.sh reads the option the same way.
pub fn kept_ask_after(raw: &str) -> i64 {
    let s = raw.trim();
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return KEPT_ASK_DEFAULT;
    }
    s.parse::<i64>().map_or(KEPT_ASK_DEFAULT, |d| d * 86_400)
}

/// `@agent_stale_after` (raw) → the sweep's threshold in seconds: digits
/// as given (`0` turns the sweep off); unset, or anything that is not all
/// digits, the default ([`STALE_AFTER_DEFAULT`]).
pub fn stale_after(raw: &str) -> i64 {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return STALE_AFTER_DEFAULT;
    }
    s.parse().unwrap_or(STALE_AFTER_DEFAULT)
}

/// What a pending space's claude carries ([`Agent::pending`]): docs/spaces.md
/// "Pending spaces".
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    /// `@pending_space`: the space number N it holds.
    pub space: u32,
    /// `@pending_request`, scrubbed: what was typed into the picker.
    pub request: String,
    /// `@pending_color` as set (`#rrggbb`; "" when unset): space N's colour.
    pub color: String,
}

impl Pending {
    fn of(w: &Window) -> Option<Pending> {
        let space = w.pending_space.filter(|_| w.is_pending())?;
        Some(Pending { space, request: text::sanitize(w.pending_request.trim()), color: w.pending_color.clone() })
    }
}

impl Agent {
    pub fn from_window(w: &Window, blink: bool, cur_win: Option<&str>, now: f64) -> Agent {
        let is_current = cur_win == Some(w.id.as_str());
        let cat = w.cat();
        // Display text is scrubbed here (control chars, a newline or US in a
        // summary among them, become spaces: agent-roster.py's CONTROL), so
        // a UI can draw these fields as they are. `session`, `window_id` and
        // `path` stay raw: actions and git need the real values.
        let label = text::sanitize(&w.label);
        let limit = w.limit.clone().filter(|_| w.limited());
        let (project, short_title) = match label.split_once('/') {
            Some((p, t)) if !label.starts_with('/') => (format!("{p}/"), t.to_string()),
            _ => (String::new(), label.clone()),
        };
        Agent {
            window_id: w.id.clone(),
            session: w.session.clone(),
            index: w.index,
            name: text::sanitize(&w.name),
            state: w.state.clone(),
            cat,
            rank: Cat::rank(cat),
            glyph: if limit.is_some() { model::LIMIT_GLYPH } else { cat.map(Cat::glyph).unwrap_or(" ") },
            color: model::dot_color(w, blink, is_current),
            title: label,
            project,
            short_title,
            detail_kind: w.detail_kind.clone(),
            detail_word: model::detail_word(&w.detail_kind),
            detail: text::sanitize(&w.detail),
            since: w.since_t,
            age: text::ago(w.since_t, now),
            state_words: model::state_words(w),
            kind: w.kind.clone(),
            kind_glyph: model::kind_glyph(&w.kind),
            harness: if w.state.is_empty() { model::Harness::named(&w.harness) } else { model::Harness::of(&w.harness, &w.kind) },
            workflow: !w.workflow.is_empty(),
            cua: !w.cua.is_empty(),
            ask_bg: !w.ask_bg.is_empty(),
            owed: w.rec.owed && matches!(cat, Some(Cat::Working | Cat::Idle)) && w.child.is_empty(),
            bg_count: model::ask_bg_count(&w.ask_bg),
            work_out: !w.state.is_empty() && w.rec.work.out,
            flag: model::flag(w, blink),
            attention: w.attention(),
            in_flight: w.in_flight(),
            safe_to_close: w.safe_to_close(),
            turn_open: !w.state.is_empty() && w.rec.turn.open,
            prompt_up: w.perm_dialog(),
            held: !w.state.is_empty() && w.rec.work.held,
            loud: w.loud(),
            why: if w.state.is_empty() { String::new() } else { text::sanitize(&w.rec.v.show.why) },
            run_detail: cat == Some(Cat::Working) && w.detail_kind == "run" && !w.detail.is_empty(),
            is_current,
            active: w.active,
            panes: w.panes,
            path: w.path.clone(),
            slot: None,
            ordinal: None,
            letter: None,
            selected: w.stash_sel,
            blurb: None,
            rollout: w.rollout.clone(),
            insight: None,
            home: w.home,
            shell: shell_label(w),
            pinned: w.pinned,
            pin_key: None,
            kept: w.kept,
            settle: SettleRec::parse(&w.settle).filter(|_| !w.state.is_empty()),
            pending: None,
            limit,
            thread_at: w.thread_at,
            child_of: Some(w.child.clone()).filter(|c| !c.is_empty()),
            kids: w.kids,
            nested: Vec::new(),
            parent: Some(w.child.clone()).filter(|c| !c.is_empty()),
            depth: 0,
            task: text::sanitize(w.spawn_task.trim()),
            result: w.spawn_result.clone(),
            orphan: text::sanitize(&w.kid_orphan),
            away: None,
            back: w.snooze_back.filter(|_| w.child.is_empty()),
            asleep: asleep(w),
            progress: w.progress.clone(),
            goal: w.goal.clone(),
            turn_start: w.turn_start,
            kids_progress: None,
            progress_hooked: w.progress_hooked,
            busy: w.tab_busy,
            local: None,
            born: w.born.filter(|_| cat == Some(Cat::Idle) && !w.in_flight()),
        }
    }

    /// What is being done to this tab at `now`, or None: the script's mark
    /// while it counts ([`Busy::verb_at`]), else what this sidebar just asked
    /// for, else an agent still [`Agent::starting`]. It beats every state a
    /// row can show.
    pub fn busy_at(&self, now: f64) -> Option<Verb> {
        let mark = self.busy.and_then(|b| b.verb_at(now, self.asleep));
        mark.or(self.local).or_else(|| self.starting(now).then_some(Verb::Starting))
    }

    /// Born an agent ([`Agent::born`]) under [`STARTING_FOR`] ago and
    /// nothing known of it since: idle, not asleep. Any real state wins.
    pub fn starting(&self, now: f64) -> bool {
        let fresh = |t: i64| (-BUSY_AHEAD..STARTING_FOR).contains(&(now.floor() as i64 - t));
        !self.asleep && self.cat == Some(Cat::Idle) && self.born.is_some_and(fresh)
    }

    /// Its % done cell at `now` ([`crate::progress::cell`]): by its state,
    /// its report, the turn's start (`@agent_turn_start`, else its
    /// state stamp) and, for a parent with a span, its children's progress.
    pub fn progress_cell(&self, now: f64) -> Option<crate::progress::Cell> {
        let started = self.turn_start.filter(|&t| t > 0).or(self.since);
        // (`?%` only where reporting is enforced: Claude Code, or a Codex tab
        // whose progress hooks are marked live; not a pending
        // space's claude still creating its space.)
        let enforced = crate::progress::enforced(&self.kind, self.harness, self.progress_hooked) && self.pending.is_none() && self.session != crate::tmux::PENDING;
        // (A % runs with a turn: working with its own turn open, or its Stop
        // held for its work. A parent whose turn ended while its children
        // work shows theirs on the chip, not a missing report of its own.)
        let state = if self.state == "running" && !self.turn_open && !self.held { "" } else { self.state.as_str() };
        crate::progress::cell(state, self.progress.as_ref(), started, self.kids_progress, now, enforced)
    }

    /// The goal a WORKING agent is on (`build 26 on the phone`), in the place
    /// of its live detail; None without one, without its deadline (the
    /// indicator wipes the report and its ETR on a new ask, not the goal: one
    /// left behind is an earlier ask's), in any other state, and while
    /// it owes an answer ([`Agent::owed`]: the question stays).
    pub fn goal_now(&self) -> Option<&str> {
        let live = self.progress.as_ref().is_some_and(|r| r.eta.is_some());
        (self.cat == Some(Cat::Working) && !self.owed && live && !self.goal.is_empty()).then_some(self.goal.as_str())
    }

    /// Its ETR at `now` ([`crate::progress::etr`]): beside a WORKING
    /// number only, from its report's deadline; None without one.
    pub fn etr(&self, now: f64) -> Option<crate::progress::Etr> {
        crate::progress::etr(self.progress_cell(now), self.progress.as_ref(), now)
    }

    /// The title a kid row shows: its task (`@agent_spawn_task`), else its
    /// title without its `project/`.
    pub fn kid_title(&self) -> &str {
        if !self.task.is_empty() {
            &self.task
        } else if !self.short_title.is_empty() {
            &self.short_title
        } else {
            &self.title
        }
    }

    /// The kin tag its own card wears: [`Agent::away`] (a child drawn away
    /// from its root), else [`ORPHAN_TAG`] for an ex-child.
    pub fn kin_tag(&self) -> Option<String> {
        self.away.clone().or_else(|| (!self.orphan.is_empty() && self.child_of.is_none()).then(|| ORPHAN_TAG.to_string()))
    }

    /// Its kin tag's short form, for a narrow card: `↳ a·work` (away),
    /// [`ORPHAN_SHORT`] (an ex-child).
    pub fn kin_short(&self) -> Option<String> {
        match &self.away {
            Some(t) => Some(t.replace(" · ", "·")),
            None => (!self.orphan.is_empty() && self.child_of.is_none()).then(|| ORPHAN_SHORT.to_string()),
        }
    }

    /// The children nested under this card ([`Agent::nested`]) in FAMILY
    /// order ([`family_order`]): each right after its own parent.
    pub fn family(&self) -> Vec<&Agent> {
        family_order(&self.window_id, &self.nested)
    }

    /// How many of its children run (0: none, or not a parent).
    pub fn kids_running(&self) -> u32 {
        self.kids.map_or(0, |k| k.running)
    }

    /// Its last prompt from Mack as the folding reads it ([`prompted_at`]):
    /// `@thread_at`, else `@agent_since` while idle, else None (fresh).
    pub fn prompted_at(&self) -> Option<i64> {
        prompted_at(self.thread_at, &self.state, self.since)
    }

    /// Rate-limited and lifted: the limit has passed and it waits for Mack
    /// (`@agent_limit_lifted`).
    pub fn limit_lifted(&self) -> bool {
        self.limit.as_ref().is_some_and(|l| l.lifted.is_some())
    }

    /// Give every agent of `view` its pin key (`keys`: window id → ⌥W digit).
    pub fn set_pin_keys(view: &mut ViewModel, keys: &HashMap<String, u8>) {
        let all = view.spaces.iter_mut().flat_map(|s| s.agents.iter_mut().chain(s.plain.iter_mut()));
        for a in all.chain(view.needs.iter_mut().map(|n| &mut n.agent)).chain(view.pinned.iter_mut()) {
            a.pin_key = keys.get(&a.window_id).copied();
        }
    }

    /// Listed in PINNED: pinned, an agent (a state; a shell's stray pin is
    /// nothing), never a space's home, never a child (it folds under its
    /// parent like any other: [`ViewModel::kids_split`]).
    pub fn is_pinned(&self) -> bool {
        self.pinned.is_some() && !self.state.is_empty() && !self.home && self.child_of.is_none()
    }

    /// Listed in KEPT (kept.sh, docs/agent-roster.md "Kept tabs"): kept
    /// (`@agent_kept`), not pinned (a pin wins), and otherwise as a pin: an
    /// agent, never a home, never a child.
    pub fn is_kept(&self) -> bool {
        self.kept.is_some() && self.pinned.is_none() && !self.state.is_empty() && !self.home && self.child_of.is_none()
    }

    /// In the top block, PINNED or KEPT: moved out of its space's group.
    pub fn is_top(&self) -> bool {
        self.is_pinned() || self.is_kept()
    }

    /// A kept agent ASKING "still need this?" at `now`: kept `after` seconds
    /// or more ([`kept_ask_after`]; 0 never asks). By age alone: no status.
    pub fn kept_asking(&self, now: f64, after: i64) -> bool {
        after > 0 && self.is_kept() && self.kept.is_some_and(|k| now - k as f64 >= after as f64)
    }

    /// Listed in the inbox shelf's SETTLE block: it SAID it is safe to
    /// settle ([`Agent::settle`]) and the library agrees (`safe_to_close`),
    /// idle or done (never working, asking, failed, paused or limited),
    /// never PINNED or KEPT (kept on purpose), a home, a child or a pending
    /// space's claude. Its recommendation, when it qualifies, as of `now`: a
    /// snooze whose time has come is a plain settle (never "snooze till
    /// now").
    pub fn settles(&self, now: f64) -> Option<SettleRec> {
        let quiet = matches!(self.cat, Some(Cat::Idle | Cat::Done)) && self.limit.is_none();
        let plain = !self.is_top() && self.pinned.is_none() && self.kept.is_none() && !self.home && self.child_of.is_none() && self.pending.is_none();
        self.settle.filter(|_| self.safe_to_close && quiet && plain).map(|r| match r {
            SettleRec::Snooze(t) if t as f64 <= now => SettleRec::Settle,
            r => r,
        })
    }

    /// A DESK TAB: an agent (a state) in space [`DESK_SPACE`] whose pane
    /// folder is `~/desk` or under it ([`in_desk`], [`desk_root`]: the
    /// test desk-new.sh, agent-birth.conf and agent-tab-indicator.sh's
    /// `is_desk_cwd` make), and not pinned (PINNED wins: a kept one is a
    /// pin). Never a space's home, a child (it folds under its parent) or a
    /// pending space's claude. Derived, never stored, so restore, park and
    /// refresh keep it one. The sidebar lists desk tabs in their own DESK
    /// band ([`ViewModel::desk_split`], [`crate::bands`]); whatever else
    /// should treat them apart (an idle timer that closes them, say) asks
    /// this.
    pub fn is_desk(&self) -> bool {
        !self.state.is_empty()
            && !self.home
            && self.child_of.is_none()
            && self.pending.is_none()
            && self.session == DESK_SPACE
            && !self.is_top()
            && desk_root().is_some_and(|r| in_desk(&self.path, r))
    }

    /// The stale-agent sweep ([`Stale`]) for this agent at `now`, with the
    /// threshold `after` (seconds; [`stale_after`], 0 = off). Only an agent
    /// sitting idle or done and safe to close (the library's
    /// `safe_to_close`: never working, asking, paused or rate-limited, never
    /// with work out; never failed, nor a pending space's claude) for `after` seconds by its state stamp
    /// (`@agent_since`), and only on its insight's KNOWN answer
    /// ([`crate::insight::Insight::diff_known`]): no insight, or one still
    /// waiting on git, says nothing. Dirty is the insight's: uncommitted
    /// changes in the files the agent itself edited. A pinned agent is kept
    /// on purpose, so it is never offered a close; its unsaved work still
    /// shows.
    pub fn stale(&self, now: f64, after: i64) -> Option<Stale> {
        if after <= 0 || !self.safe_to_close || self.pending.is_some() || self.home {
            return None;
        }
        if !matches!(self.cat, Some(Cat::Idle | Cat::Done)) || !matches!(self.state.as_str(), "idle" | "done") {
            return None;
        }
        let since = self.since?;
        if now - (since as f64) < after as f64 {
            return None;
        }
        let i = self.insight.as_ref().filter(|i| i.diff_known)?;
        match i.diff {
            Some(_) => Some(Stale::Unsaved),
            None if self.is_top() => None,
            None => Some(Stale::Close),
        }
    }

    /// `session:index`.
    pub fn place(&self) -> String {
        format!("{}:{}", self.session, self.index)
    }

    pub fn to_json(&self) -> Value {
        obj![
            ("window_id", &self.window_id), ("session", &self.session), ("index", self.index),
            ("name", &self.name), ("state", &self.state), ("cat", self.cat.map(Cat::name)),
            ("rank", self.rank), ("glyph", self.glyph), ("color", self.color), ("title", &self.title),
            ("project", &self.project), ("short_title", &self.short_title),
            ("detail_kind", &self.detail_kind), ("detail_word", self.detail_word), ("detail", &self.detail),
            ("since", self.since), ("age", &self.age), ("state_words", self.state_words),
            ("kind", &self.kind), ("kind_glyph", self.kind_glyph), ("harness", self.harness.name()),
            ("workflow", self.workflow),
            ("cua", self.cua), ("ask_bg", self.ask_bg), ("bg_count", self.bg_count),
            ("flag", self.flag.map(|(f, c)| obj![
                ("kind", match f { Flag::Workflow => "workflow", Flag::Cua => "cua" }),
                ("glyph", match f { Flag::Workflow => model::STRIP_GEAR, Flag::Cua => model::STRIP_MOUSE }),
                ("color", c)])),
            ("attention", self.attention), ("in_flight", self.in_flight), ("run_detail", self.run_detail),
            ("is_current", self.is_current), ("active", self.active), ("panes", self.panes),
            ("path", &self.path), ("slot", self.slot), ("loud", self.loud), ("why", &self.why), ("pinned", self.pinned), ("kept", self.kept),
            ("limit", self.limit.as_ref().map(|l| obj![
                ("resets_at", l.resets_at), ("type", &l.kind), ("since", l.since), ("lifted", l.lifted)])),
            ("child_of", self.child_of.clone()),
            ("kids", self.kids.map(|k| obj![("total", k.total), ("running", k.running)])),
            ("turn_start", self.turn_start), ("goal", &self.goal),
            ("progress", self.progress.as_ref().map(|r| obj![
                ("pct", r.pct), ("at", r.at), ("turn_start", r.turn_start), ("until", r.until), ("label", &r.label),
                ("eta", r.eta), ("seed", r.seed), ("kids", self.kids_progress)])),
        ]
    }
}

/// A NEEDS YOU entry: the agent plus its reason line (Strip.need_detail).
#[derive(Debug, Clone, PartialEq)]
pub struct Need {
    pub agent: Agent,
    /// The detail word (perm, asks, fail, done) when there is a non-run
    /// detail, else the state in words ("waiting on you").
    pub reason_word: String,
    /// The detail text, or "" when `reason_word` is the state.
    pub reason: String,
    /// The @agent_since stamp exactly as agent-jump.sh printed it.
    pub stamp: String,
    /// A ROOT parent standing in for one asking or failed child
    /// ([`kid_needs`]): the CHILD, where the prompt is. `agent` is the
    /// parent with the child's state, stamp and detail; every click, answer
    /// and jump from the card targets this window ([`Need::target`]).
    pub via: Option<Agent>,
    /// Other asks of the same tab (its subagents') this one row stands for
    /// ([`one_per_tab`]).
    pub more: usize,
}

impl Need {
    /// The window the card acts on: the asking child, else its own agent.
    pub fn target(&self) -> &Agent {
        self.via.as_ref().unwrap_or(&self.agent)
    }

    fn new(agent: Agent, stamp: String) -> Need {
        let (word, text) = match agent.detail_word {
            Some(wd) if agent.detail_kind != "run" && !agent.detail.is_empty() => (wd.to_string(), agent.detail.clone()),
            _ => {
                let s = match agent.state.as_str() {
                    "failed" => "failed",
                    "needs-input" => "waiting on you",
                    "done" => "done",
                    other => other,
                };
                (s.to_string(), String::new())
            }
        };
        Need { agent, reason_word: word, reason: text, stamp, via: None, more: 0 }
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.agent.to_json();
        if let Value::Obj(kv) = &mut v {
            kv.push(("reason_word".into(), self.reason_word.as_str().into()));
            kv.push(("reason".into(), self.reason.as_str().into()));
            kv.push(("stamp".into(), self.stamp.as_str().into()));
            kv.push(("more".into(), (self.more as i64).into()));
            kv.push(("via".into(), self.via.as_ref().map(|c| c.window_id.clone()).into()));
        }
        v
    }
}

/// One tmux session (a herdr "space").
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub name: String,
    /// The client is in this session (one of its windows is the client's).
    pub is_current: bool,
    pub counts: Counts,
    /// The session's active window.
    pub active_window: Option<String>,
    pub active_index: Option<u32>,
    /// The active window's active-pane cwd, and with `~` for $HOME.
    pub path: String,
    pub path_short: String,
    /// git_head of `path` ("" outside a repo, under a remote prefix, or not
    /// read yet).
    pub branch: String,
    /// The repo's last `git status` (None until the first background run
    /// lands, or outside a repo).
    pub git: Option<GitStatus>,
    /// Agent windows (+ the client's window), by window index.
    pub agents: Vec<Agent>,
    /// The other (plain) windows, by window index.
    pub plain: Vec<Agent>,
    /// The session's `@space_index` (space.sh numbers the visible spaces:
    /// main = 1, ⌘N), None when unset.
    pub index: Option<u32>,
    /// The session has `@space_hidden` "1": not a space (agents, scratch…).
    pub hidden: bool,
    /// The session's `@space_color` as set (`#rrggbb`; "" when unset).
    pub color: String,
    /// The space's HOME window (`@space_home` 1), when it has one: going to
    /// the space goes there.
    pub home: Option<String>,
    /// A PENDING space (`@spaces` on): the claude window in the hidden
    /// `pending` session building space N ([`Window::is_pending`]). Such a
    /// space is that one window: `name` is its registry row's
    /// (`pending:@W`), `index` its `@pending_space`, `color` its
    /// `@pending_color`, its one agent the claude; no shells, no home, no
    /// branch. Going to it opens its popup (`space.sh pending-open`).
    pub pending: Option<String>,
    /// When Mack last prompted this space ([`last_prompt`]: the newest
    /// [`prompted_at`] of its agent windows, pinned ones included: the
    /// `@thread_at`, else an idle window's `@agent_since`). None: FRESH (an
    /// agent window with neither counts as just prompted), or no agent.
    pub thread_at: Option<i64>,
    /// Mack kept this space OPEN by hand (the sidebar's fold chip, kept in
    /// `~/.local/state/agent-ui/space-open.json` by name: `sidebar::fold`):
    /// it never folds as dormant. False in a view built as is.
    pub open: bool,
    /// How many of its windows came back from a snooze and wait to be seen
    /// ([`Agent::back`], [`back_count`]): its agents (pinned ones included,
    /// as the counts; never a child, never the home) and, in a space, its
    /// shells. The header's and the dock's peach `󰀠N`; a space holding one
    /// is never dormant.
    pub back: usize,
}

/// One window's last prompt from Mack, as the folding reads it: its
/// `@thread_at`; without one (a restore, an older window, a tab Mack never
/// typed into), its `@agent_since` epoch while it is `idle` (a prompt would
/// have moved it to running after that, so it is never OLDER than the real
/// last prompt: it can only make it look fresher, never staler; a restore
/// restamps it); else None: FRESH.
pub fn prompted_at(thread_at: Option<i64>, state: &str, since: Option<i64>) -> Option<i64> {
    thread_at.or(since.filter(|_| state == "idle"))
}

/// A space's last prompt from Mack over its windows `ws`
/// ([`Space::thread_at`]): the max over its agent windows of
/// [`prompted_at`] (shells and the home carry none), but None (fresh) as
/// soon as one agent window has neither, and None with no agent window.
pub fn last_prompt<'a>(ws: impl IntoIterator<Item = &'a Window>) -> Option<i64> {
    let mut max = None;
    for w in ws.into_iter().filter(|w| !w.state.is_empty() && !w.home) {
        let t = prompted_at(w.thread_at, &w.state, w.since_t)?;
        max = Some(max.map_or(t, |m: i64| m.max(t)));
    }
    max
}

/// A session's windows `ws` that came back from a snooze ([`Space::back`]):
/// each window id once (a linked window is one), never the home; a window
/// without an agent state only where it is a shell (`shells`: not a
/// `@space_hidden` session, `@spaces` on). `kid`: the children, counted
/// nowhere of their own.
fn back_count<'a>(ws: impl IntoIterator<Item = &'a Window>, shells: bool, kid: &dyn Fn(&Window) -> bool) -> usize {
    let mut seen = std::collections::HashSet::new();
    ws.into_iter()
        .filter(|w| w.snooze_back.is_some() && !w.home && !kid(w) && (shells || !w.state.is_empty()))
        .filter(|w| seen.insert(w.id.as_str()))
        .count()
}

/// `@space_fold_hours` unset: 4 hours.
pub const FOLD_AFTER_DEFAULT: i64 = 4 * 3600;

/// `@space_fold_hours` (raw) → seconds without a prompt from Mack before a
/// space folds as dormant and an idle agent into its space's idle line:
/// hours as a decimal (`4`, `0.5`); `0` turns both off; unset or junk, the
/// default ([`FOLD_AFTER_DEFAULT`]).
pub fn fold_after(raw: &str) -> i64 {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return FOLD_AFTER_DEFAULT;
    }
    match s.parse::<f64>() {
        Ok(h) if h.is_finite() && h >= 0.0 && h < 1e6 => (h * 3600.0).round() as i64,
        _ => FOLD_AFTER_DEFAULT,
    }
}

/// A window name that is a shell process (tmux's automatic name: the
/// foreground command, a login shell's leading `-` dropped).
pub fn is_shell_name(name: &str) -> bool {
    matches!(name.trim().trim_start_matches('-'), "zsh" | "bash" | "sh" | "fish")
}

/// A shell's label, as spaces.conf's `@space_shell_label`: a shell process
/// shows where it is (`~`, or the cwd's last part), anything else its name
/// (tmux's automatic name: the command). The window name stands in for
/// `pane_current_command` (no extra field). While a space home's DASHBOARD
/// pane is the active one, the automatic name is the dashboard's command,
/// so the shell under it is labelled by its cwd ([`Window::path`] is the
/// shell's then).
pub fn shell_label(w: &Window) -> String {
    let name = w.name.trim();
    let dash_active = w.pane_list.iter().any(|p| p.dash && p.active);
    if dash_active || is_shell_name(name) {
        let home = std::env::var("HOME").unwrap_or_default();
        // Unknown (no path) shows the name; `/` trims to "" but is a real
        // cwd, labelled `/` as `#{b:pane_current_path}` does (2026-10-22).
        if w.path.is_empty() {
            return text::sanitize(name);
        }
        let path = w.path.trim_end_matches('/');
        if path.is_empty() {
            return "/".into();
        }
        if !home.is_empty() && path == home.trim_end_matches('/') {
            return "~".into();
        }
        return text::sanitize(path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/"));
    }
    text::sanitize(name)
}

/// A pending space's claude `w` (its row `a`) as the space it is building
/// ([`Space::pending`]): named as its registry row (`pending:@W`), at its
/// `@pending_space`, in its `@pending_color`, its one agent the claude
/// (with a state or not), no shells, no home, no git.
fn pending_space(w: &Window, a: Agent, cur_win: Option<&str>) -> Space {
    Space {
        name: format!("{PENDING}:{}", w.id),
        is_current: cur_win == Some(w.id.as_str()),
        counts: Counts::of(std::iter::once(w)),
        active_window: Some(w.id.clone()),
        active_index: Some(w.index),
        path_short: text::sanitize(&tilde(&w.path)),
        path: w.path.clone(),
        branch: String::new(),
        git: None,
        agents: vec![a],
        plain: Vec::new(),
        index: w.pending_space,
        hidden: false,
        color: w.pending_color.clone(),
        home: None,
        pending: Some(w.id.clone()),
        thread_at: None,
        open: false,
        back: usize::from(w.snooze_back.is_some()),
    }
}

/// THE space order, everywhere (the sidebar's groups and dock, the menu's
/// groups, the letters' display order): `@space_index` (⌘N) first, spaces
/// without one after (by name: the view's order, kept by a stable sort).
pub fn space_order(sp: &Space) -> (bool, Option<u32>) {
    (sp.index.is_none(), sp.index)
}

impl Space {
    /// The space's SHELLS: every window without an agent state but its home,
    /// by window index, wherever the view keeps it (`plain`, or `agents`
    /// for the client's own window before [`ViewModel::apply_scope`]). A
    /// hidden session (`@space_hidden`) is no space: no shells.
    pub fn shells(&self) -> Vec<&Agent> {
        if self.hidden || self.pending.is_some() {
            return Vec::new();
        }
        let mut v: Vec<&Agent> = self.agents.iter().chain(&self.plain).filter(|a| a.state.is_empty() && !a.home).collect();
        v.sort_by_key(|a| a.index);
        v
    }

    /// What a space is called where it is named in words (the menu's group
    /// rule): its session name; a pending space `N · creating…`.
    pub fn label(&self) -> String {
        match (&self.pending, self.index) {
            (Some(_), Some(n)) => format!("{n} · creating…"),
            (Some(_), None) => "creating…".into(),
            _ => self.name.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        obj![
            ("name", &self.name), ("is_current", self.is_current), ("counts", counts_json(&self.counts)),
            ("active_window", self.active_window.clone()), ("active_index", self.active_index),
            ("path", &self.path), ("path_short", &self.path_short), ("branch", &self.branch),
            ("index", self.index), ("hidden", self.hidden), ("pending", self.pending.clone()),
            ("git", self.git.as_ref().map(|g| obj![
                ("head", &g.head), ("upstream", g.upstream.clone()), ("ahead", g.ahead),
                ("behind", g.behind), ("changed", g.changed), ("untracked", g.untracked),
                ("dirty", g.dirty())])),
            ("agents", Value::Arr(self.agents.iter().map(Agent::to_json).collect())),
            ("plain", Value::Arr(self.plain.iter().map(Agent::to_json).collect())),
        ]
    }
}

/// What an agent recommends in its SAFE TO SETTLE line (~/.claude/CLAUDE.md
/// "Say when you're safe to settle"), as `@agent_settle` carries it:
/// `settle`, `park`, or `snooze <epoch>` (the wake time snooze-recommend.py
/// reads off the line). Anything else is no recommendation (None), a snooze
/// without a usable epoch included. The sidebar only READS it: whatever
/// reads the agent's reply publishes it (and unsets it when a new turn
/// starts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettleRec {
    Settle,
    Park,
    Snooze(i64),
}

impl SettleRec {
    pub fn parse(raw: &str) -> Option<SettleRec> {
        let mut words = raw.split_whitespace();
        let rec = match words.next()?.to_ascii_lowercase().as_str() {
            "settle" => SettleRec::Settle,
            "park" => SettleRec::Park,
            "snooze" => SettleRec::Snooze(words.next()?.parse::<i64>().ok().filter(|&t| t > 0)?),
            _ => return None,
        };
        words.next().is_none().then_some(rec)
    }
}

/// A PARKED row: a `stash` window, or a STASHED agent that is no window any
/// more (a pinned closed-tabs.sh history entry, [`crate::stashed`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Parked {
    /// The row as an agent. An entry's is built from a stand-in window:
    /// window id [`crate::stashed::ENTRY_PREFIX`]`<id>`, session `stash`,
    /// its title, cwd and tool (its harness mark).
    pub agent: Agent,
    /// @stash_origin (an entry: its `session`): the space it came from.
    pub origin: String,
    /// Suspended: comes back resumed (an entry: `closed-tabs.sh reopen`; a
    /// window with @stash_session, the older suspend: `stash.sh unstash`).
    pub suspended: bool,
    /// The row's state words ([`parked_words`]): frozen, cold, the agent
    /// state, suspended, else idle shell.
    pub state_words: String,
    /// @stash_ts (an entry: `stashed_ts`, else its close time), and the age
    /// shown (stash time, else @agent_since).
    pub parked_at: Option<i64>,
    pub age: String,
    /// The pinned history entry this row is; None for a stash window.
    pub entry: Option<String>,
    /// @stash_frozen is set: its foreground jobs are stopped (unpark `fg`s them).
    pub frozen: bool,
    /// @stash_cold is set: frozen before a restart; its process is gone,
    /// its command kept (unpark re-runs it).
    pub cold: bool,
    /// SNOOZED: when it wakes (`@stash_wake`; an entry's `wake_at`), and
    /// that time compact ([`text::wake`]: `2h`, `tmrw 9:00`, `mon 9:00`).
    /// None / "" when it is only parked.
    pub wake_at: Option<i64>,
    pub wake: String,
}

/// The parked list's order: the SNOOZED rows first, soonest wake first,
/// then the rest as they were (a stable sort).
pub fn order_parked(v: &mut [Parked]) {
    v.sort_by_key(|p| p.wake_at.map_or((1, 0), |t| (0, t)));
}

/// The words a parked row's state says (the menu's Parked tab), the first
/// that holds: `cold` (@stash_cold), `frozen` (@stash_frozen: a stopped
/// job's state outranks any agent state left on the window), the agent's
/// own state words, `suspended` (@stash_session, the older suspend), `idle
/// shell` when its foreground is a shell ([`is_shell_name`]: the window's
/// automatic name stands in for `pane_current_command`), else `running`: a
/// program parked under the OLD rules (before freezing) still runs there.
pub fn parked_words(w: &Window, agent_words: &str) -> String {
    let words = if !w.stash_cold.trim().is_empty() {
        "cold"
    } else if !w.stash_frozen.trim().is_empty() {
        "frozen"
    } else if !w.state.is_empty() {
        agent_words
    } else if !w.stash_session.is_empty() {
        "suspended"
    } else if is_shell_name(&w.name) {
        "idle shell"
    } else {
        "running"
    };
    words.to_string()
}

/// What a stashed entry with no tool says: a plain shell kept on the shelf
/// (the picker's ⌃s on a shell's entry), nothing to resume.
pub const KEPT_SHELL: &str = "kept shell";

impl Parked {
    /// A `stash` window's row.
    pub fn of_window(w: &Window, a: Agent, now: f64) -> Parked {
        let when = w.stash_t.or(w.since_t);
        Parked {
            origin: text::sanitize(&w.stash_origin),
            suspended: !w.stash_session.is_empty(),
            state_words: parked_words(w, a.state_words),
            parked_at: w.stash_t,
            age: text::ago(when, now),
            entry: None,
            frozen: !w.stash_frozen.trim().is_empty(),
            cold: !w.stash_cold.trim().is_empty(),
            wake_at: w.stash_wake,
            wake: w.stash_wake.map(|t| text::wake(t, now)).unwrap_or_default(),
            agent: a,
        }
    }

    /// A stashed entry's row: a suspended agent, titled as closed-tabs.sh's
    /// picker titles it ([`crate::stashed::pick_title`]), its harness mark
    /// the entry's tool (abby told apart), its age the time it was stashed.
    /// An entry with no tool is a plain shell kept: [`KEPT_SHELL`], never
    /// suspended (the menu draws it with the shell's prompt mark).
    pub fn of_entry(e: &crate::stashed::StashEntry, blink: bool, now: f64) -> Parked {
        let agent_entry = !e.tool.trim().is_empty();
        let (title, rest) = e.title();
        let when = e.when();
        let w = Window {
            session: HOLD.into(),
            id: e.window_id(),
            name: e.tool.clone(),
            label: title,
            detail: rest,
            path: e.cwd.clone(),
            kind: e.tool.clone(),
            harness: e.harness().to_string(),
            stash_origin: e.session.clone(),
            stash_t: Some(when),
            since_t: Some(when),
            panes: 1,
            ..Window::default()
        };
        let agent = Agent::from_window(&w, blink, None, now);
        Parked {
            origin: text::sanitize(&e.session),
            suspended: agent_entry,
            state_words: if agent_entry { "suspended" } else { KEPT_SHELL }.into(),
            parked_at: Some(when),
            age: text::ago(Some(when), now),
            entry: Some(e.id.clone()),
            frozen: false,
            cold: false,
            wake_at: e.wake_at,
            wake: e.wake_at.map(|t| text::wake(t, now)).unwrap_or_default(),
            agent,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.agent.to_json();
        if let Value::Obj(kv) = &mut v {
            kv.push(("origin".into(), self.origin.as_str().into()));
            kv.push(("suspended".into(), self.suspended.into()));
            kv.push(("parked_state".into(), self.state_words.as_str().into()));
            kv.push(("parked_at".into(), self.parked_at.into()));
            kv.push(("parked_age".into(), self.age.as_str().into()));
            kv.push(("entry".into(), self.entry.clone().into()));
            kv.push(("frozen".into(), self.frozen.into()));
            kv.push(("cold".into(), self.cold.into()));
            kv.push(("wake_at".into(), self.wake_at.into()));
            kv.push(("wake".into(), self.wake.as_str().into()));
        }
        v
    }
}

/// An event-log line, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct LogEntry {
    pub event: Event,
    /// Local `HH:MM`.
    pub time: String,
    pub cat: Option<Cat>,
    /// Shape and static hue of the new state (CAT_GLYPH / CAT_HUE).
    pub glyph: &'static str,
    pub color: &'static str,
    pub age: String,
}

impl LogEntry {
    fn new(event: Event, now: f64) -> LogEntry {
        let cat = event.cat();
        LogEntry {
            time: text::clock_hm(event.epoch),
            glyph: cat.map(Cat::glyph).unwrap_or("·"),
            color: cat.map(Cat::hue).unwrap_or("overlay"),
            age: text::ago(Some(event.epoch), now),
            cat,
            event,
        }
    }

    pub fn to_json(&self) -> Value {
        let e = &self.event;
        obj![
            ("epoch", e.epoch), ("time", &self.time), ("age", &self.age), ("window_id", &e.window_id),
            ("session", &e.session), ("index", e.index), ("state", &e.state), ("prev_state", &e.prev_state),
            ("detail_kind", &e.detail_kind), ("title", &e.title), ("detail", &e.detail),
            ("cat", self.cat.map(Cat::name)), ("glyph", self.glyph), ("color", self.color),
        ]
    }
}

fn counts_json(c: &Counts) -> Value {
    Value::Obj(Cat::ALL.iter().map(|&k| (k.name().to_string(), Value::from(c.get(k)))).collect())
}

/// The space desk tabs live in (desk-new.sh's `DESK_SPACE`): [`Agent::is_desk`].
pub const DESK_SPACE: &str = "main";

/// `$HOME/desk`, the folder a desk tab's pane sits in or under (desk-new.sh's
/// `DESK_DIR`); None without a usable `$HOME`. Read once per process.
pub fn desk_root() -> Option<&'static str> {
    static ROOT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let home = std::env::var("HOME").ok()?;
        let home = home.trim_end_matches('/');
        (!home.is_empty()).then(|| format!("{home}/desk"))
    })
    .as_deref()
}

/// `path` is `root` or a folder under it, compared as text (tmux's
/// `pane_current_path`, as agent-tab-indicator.sh's `is_desk_cwd` does: no
/// symlink is resolved); a trailing `/` aside. `~/desktop` is not under
/// `~/desk`.
pub fn in_desk(path: &str, root: &str) -> bool {
    let p = path.trim_end_matches('/');
    !root.is_empty() && (p == root || p.strip_prefix(root).is_some_and(|rest| rest.starts_with('/')))
}

/// `~` for a $HOME prefix.
pub fn tilde(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() && home != "/" {
        if path == home {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(&format!("{}/", home.trim_end_matches('/'))) {
            return format!("~/{rest}");
        }
    }
    path.to_string()
}

/// Everything one frame shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewModel {
    pub now: f64,
    /// The client tty this view was built for.
    pub client: Option<String>,
    /// The client was given but is not attached (any more).
    pub client_gone: bool,
    /// The window and session the client is on.
    pub cur_win: Option<String>,
    pub cur_session: Option<String>,
    /// @agent_blink: the pulse phase every colour above was computed with.
    pub blink: bool,
    pub counts: Counts,
    pub needs: Vec<Need>,
    pub spaces: Vec<Space>,
    pub parked: Vec<Parked>,
    pub log: Vec<LogEntry>,
    /// Seconds since the watcher's heartbeat (None: no pidfile).
    pub watcher_age: Option<f64>,
    /// The collation `needs` was sorted with.
    pub locale: String,
    /// Every number label's width: the digit count of the highest slot held
    /// ([`hotkeys::slot_width`]); 0 when no agent holds one.
    pub slot_width: usize,
    /// The sidebar's scope ([`apply_scope`](Self::apply_scope)); the classic
    /// every-session view until that is called.
    pub scope: Scope,
    /// SHELLS are a thing (`@spaces` "on", the global option read off this
    /// view's client row, else any client's, as [`ViewModel::apply_scope`]
    /// does): listed in their spaces and lettered. Off (the classic
    /// sidebar, no ⌥W table): no shell is listed or lettered.
    pub shells: bool,
    /// The body the sidebar draws: `@sidebar_view` (the global option, off
    /// this view's client row, else any client's, as [`ViewModel::shells`]),
    /// [`crate::bands::View::of`]: the Inbox for `inbox`, else the by-space
    /// view. The Inbox ignores the scope (every space, always).
    pub view: crate::bands::View,
    /// THE TOP BLOCK once [`pins_split`](Self::pins_split) moved it out of
    /// the spaces: the PINNED agents (in pin order), then the KEPT ones
    /// ([`Agent::is_kept`], first kept first); empty in a view built as is.
    /// Every rule that keeps a pin out of its group, the folds and the
    /// lifecycle bands treats a kept agent the same; only the drawing tells
    /// them apart (two sections, PINNED and KEPT).
    pub pinned: Vec<Agent>,
    /// `@kept_ask_days` in seconds ([`kept_ask_after`]): when a kept agent
    /// asks "still need this?" ([`Agent::kept_asking`]).
    pub kept_ask: i64,
    /// The DESK TABS ([`Agent::is_desk`]) once [`desk_split`](Self::desk_split)
    /// moved them out of their space (window order); empty in a view built
    /// as is.
    pub desk: Vec<Agent>,
    /// THE kids' verdict this view was built on ([`kid_roots`]): each
    /// delegated child's (an external subagent's) window id → the root it folds under.
    pub kids: HashMap<String, String>,
    /// The last close of ⌘Z's backlog ([`crate::stashed::Closed`]): the
    /// inbox shelf's CLOSED line. None from a build alone; the UIs set it
    /// beside the stashed entries ([`ViewModel::add_closed`]).
    pub closed: Option<crate::stashed::Closed>,
    /// THE MASTER ([`Snapshot::master`]): the sidebar's one fixed row at the
    /// bottom, and nothing else (no space, count, NEEDS YOU entry, slot or
    /// letter: Mack goes to it, it never calls him). None: not running.
    pub master: Option<Agent>,
}

/// The sidebar's SCOPE (agent-roster.py `Strip.scope`): `"space"` shows only
/// the client's current session, numbered by agent ordinal; `"all"` is the
/// classic every-session view. The inputs are the global options `@spaces`
/// and `@strip_scope`, read from the client rows of the per-tick snapshot.
/// With `@spaces` off and `@strip_scope` unset, nothing changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    /// `@spaces` is exactly "on" (spaces.conf's value): a plain shell is
    /// never an agent row.
    pub spaces: bool,
    /// `@strip_scope` as read: "space", "all", or anything else (unset, junk).
    pub opt: String,
    /// Space scope in effect: the client's current session. None: every
    /// session (scope "all", or the client's session is unknown, hidden or
    /// the stash). The header and the bottom half both follow this.
    pub session: Option<String>,
    /// That session's counts, each window id once (the header's, in space scope).
    pub counts: Counts,
}

/// The values `@strip_scope` takes, in ⌥⇧V's cycle order: this space, the
/// ACTIVE spaces (every space but the dormant ones: the sidebar's layout,
/// "Dormant spaces"), all spaces.
pub const SCOPES: [&str; 3] = ["space", "active", "all"];

impl Scope {
    /// `"space"`, `"active"` or `"all"`: `@strip_scope` if set, else by
    /// `@spaces`.
    pub fn name(&self) -> &'static str {
        match self.opt.as_str() {
            "space" => "space",
            "active" => "active",
            "all" => "all",
            _ if self.spaces => "space",
            _ => "all",
        }
    }

    /// Active scope: every space but the dormant ones (no client session
    /// needed: like all scope, `session` stays None).
    pub fn active(&self) -> bool {
        self.name() == "active"
    }

    /// The header title is the scope toggle only once the scope is a thing
    /// (`@spaces` on, or `@strip_scope` set), so the classic sidebar is unchanged.
    pub fn toggles(&self) -> bool {
        self.spaces || SCOPES.contains(&self.opt.as_str())
    }

    /// The scope a toggle (⌥⇧V, the AGENTS hint) sets: the next in the
    /// cycle, this space → active → all → this space (spaces.conf's M-V
    /// binding cycles the same). A junk `@strip_scope` (set, but none of
    /// [`SCOPES`]) goes to this space, as M-V sends it; unset follows the
    /// scope it reads as.
    pub fn flipped(&self) -> &'static str {
        if !self.opt.is_empty() && !SCOPES.contains(&self.opt.as_str()) {
            return "space";
        }
        match self.name() {
            "space" => "active",
            "active" => "all",
            _ => "space",
        }
    }
}

impl Scope {
    /// The scope as read off the snapshot's client rows (`client`'s, else
    /// any client's: the options are global), the client in `cur_session`;
    /// no counts. [`ViewModel::build_with`] reads it for the kids' verdict,
    /// [`ViewModel::apply_scope`] for the view.
    pub fn read(snap: &Snapshot, client: Option<&str>, cur_session: Option<&str>) -> Scope {
        let me = client.and_then(|c| snap.client(c));
        let row = me.or(snap.clients.first());
        let mut scope = Scope {
            spaces: row.is_some_and(|c| c.spaces == "on"),
            opt: row.map(|c| c.strip_scope.clone()).unwrap_or_default(),
            ..Scope::default()
        };
        // A hidden session (spaces.conf's @space_hidden, else the crate's
        // HIDDEN list) or the stash has no space of its own: scope "all".
        let hidden = |s: &str| me.is_some_and(|c| c.space_hidden) || model::HIDDEN.contains(&s) || s == HOLD;
        if scope.name() == "space" {
            scope.session = cur_session.filter(|s| !hidden(s)).map(String::from);
        }
        scope
    }
}

/// A row of window `id` that is an AGENT CARD of a drawn group: an agent
/// state, not a home, in a shown session (not the stash, not a HIDDEN one)
/// and, in space scope (`scope`: the client's session), in that session or
/// pinned (PINNED is global).
fn card_row<'a>(windows: &'a [Window], id: &str, scope: Option<&str>) -> Option<&'a Window> {
    windows.iter().find(|r| {
        r.id == id
            && !r.state.is_empty()
            && !r.home
            && !model::HIDDEN.contains(&r.session.as_str())
            && r.session != HOLD
            && scope.is_none_or(|s| r.session == s || r.pinned.is_some() || r.kept.is_some())
    })
}

/// THE KIDS' VERDICT, decided once per view: each delegated CHILD (an external subagent of any harness) → the
/// ROOT it folds under. A window is a child when its `@agent_child` names a
/// window of the snapshot and it is itself an agent in a shown session
/// (never a home, never parked), and its parent is either a child itself
/// (then it folds under that one's root: a grandchild under its
/// grandparent's card) or an agent card of a drawn group ([`card_row`],
/// `scope` included). Anything else is a plain agent with its own card,
/// counts and NEEDS YOU entry: abby in a home window, a parent just parked,
/// a parent in another space under space scope. Counts, NEEDS YOU, the pins
/// and the nesting all read this one map. `scope` None: every space (the
/// pins' ⌥W digits, which every client shares).
pub fn kid_roots(windows: &[Window], scope: Option<&str>) -> HashMap<String, String> {
    // (The fold reads `@agent_child` only ([`Window::child`]), not the
    // library's `family`: which card a child folds under is a drawing
    // choice (drawn groups, scope), kept as is; every STATUS it shows is
    // still the library's.)
    let mut first: HashMap<&str, &Window> = HashMap::new();
    for w in windows {
        first.entry(w.id.as_str()).or_insert(w);
    }
    let agent = |id: &str| card_row(windows, id, None).is_some();
    let card = |id: &str| card_row(windows, id, scope).is_some();
    let up = |id: &str| first.get(id).map(|w| w.child.as_str()).filter(|p| !p.is_empty() && first.contains_key(p));
    let n = first.len() + 1;
    // A chain of `@agent_child`s that never reaches a top (a loop, or one
    // leading into a loop): junk, nothing on it folds.
    let loops = |id: &str| {
        let mut at = id;
        for _ in 0..n {
            match up(at) {
                Some(p) => at = p,
                None => return false,
            }
        }
        true
    };
    fn root<'a>(id: &str, up: &dyn Fn(&str) -> Option<&'a str>, agent: &dyn Fn(&str) -> bool,
        card: &dyn Fn(&str) -> bool) -> Option<String> {
        if !agent(id) {
            return None;
        }
        let p = up(id)?;
        root(p, up, agent, card).or_else(|| card(p).then(|| p.to_string()))
    }
    first.keys().filter(|id| !loops(id)).filter_map(|&id| root(id, &up, &agent, &card).map(|r| (id.to_string(), r))).collect()
}

/// How many `@agent_child` hops window `id` is from the root THE verdict
/// (`kids`, [`kid_roots`]) gives it: 1 for the root's own child, 2 for a
/// grandchild; 0 for a window that is no child. Capped (a chain that never
/// reaches the root stops counting).
pub fn kid_depth(windows: &[Window], id: &str, kids: &HashMap<String, String>) -> u8 {
    let Some(root) = kids.get(id) else { return 0 };
    let up = |at: &str| windows.iter().find(|w| w.id == at).map(|w| w.child.as_str()).filter(|p| !p.is_empty());
    let mut at = id;
    let mut d = 1u8;
    while d < 8 {
        match up(at) {
            Some(p) if p != root.as_str() => {
                at = p;
                d += 1;
            }
            _ => break,
        }
    }
    d
}

/// A root's descendants (`kids`, in the order given: window order) in
/// FAMILY order: the root's own children, each followed at once by its own
/// children ([`Agent::parent`]), depth first. A kid whose parent is not among
/// them (a link mid-change) goes after, at the top level. Each once.
pub fn family_order<'a>(root: &str, kids: impl IntoIterator<Item = &'a Agent>) -> Vec<&'a Agent> {
    let kids: Vec<&'a Agent> = kids.into_iter().collect();
    fn walk<'a>(at: &str, kids: &[&'a Agent], seen: &mut std::collections::HashSet<&'a str>, out: &mut Vec<&'a Agent>) {
        for &k in kids.iter().filter(|k| k.parent.as_deref() == Some(at)) {
            if seen.insert(k.window_id.as_str()) {
                out.push(k);
                walk(&k.window_id, kids, seen, out);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    walk(root, &kids, &mut seen, &mut out);
    for &k in &kids {
        if seen.insert(k.window_id.as_str()) {
            out.push(k);
            walk(&k.window_id, &kids, &mut seen, &mut out);
        }
    }
    out
}

/// One NEEDS YOU entry as [`kid_needs`] queues it: the window it lists (for
/// a stand-in, the ROOT parent wearing its child's state) and its stamp.
pub struct Queued {
    pub window: Option<Window>,
    pub stamp: String,
}

/// NEEDS YOU: the library's `returned` verdict in its order
/// ([`model::returned`]) under THE kids' verdict (`kids`, [`kid_roots`];
/// `scope` as it was read):
///
/// - every CHILD that is returned (its own `show` failed or needs-you: a
///   child's done is its parent's to report, never returned) is a STAND-IN
///   entry: sorted as the child (its stamp, session, index), it is the
///   child's ROOT parent wearing the child's record (state, stamp, detail),
///   paired with the CHILD, where every click and answer goes. A parent
///   asking itself keeps its own entry;
/// - a parent whose turn is done while its children still work is not
///   returned (the library shows it working).
pub fn kid_needs<'a>(snap: &'a Snapshot, kids: &HashMap<String, String>, scope: Option<&str>)
    -> Vec<(Queued, Option<&'a Window>)> {
    model::returned(&snap.windows)
        .into_iter()
        .map(|r| {
            let c = r.window;
            let Some(root) = kids.get(&c.id) else {
                return (Queued { window: Some(c.clone()), stamp: r.stamp }, None);
            };
            let stand_in = card_row(&snap.windows, root, scope).map(|row| {
                let mut p = row.clone();
                p.state = c.state.clone();
                p.raw_state = c.raw_state.clone();
                // The child's record (its show, ask, verdicts), with the
                // ROOT's work: the family's work still out reads on the
                // card (`◉ perm · ⚙ N`).
                let work = std::mem::take(&mut p.rec.work);
                p.rec = c.rec.clone();
                p.rec.work = work;
                p.paused.clear();
                p.ask_bg.clear();
                p.limit = None;
                p.since = c.since.clone();
                p.since_t = c.since_t;
                p.detail_kind = c.detail_kind.clone();
                p.detail = c.detail.clone();
                p
            });
            (Queued { window: stand_in, stamp: r.stamp }, Some(c))
        })
        .collect()
}

/// ONE NEEDS YOU row a tab (Mack, 2026-12-22: @k was listed twice, for its
/// own ask and for a subagent's): its own ask, else the first of its
/// subagents', in the first one's place. The rest wait behind it
/// ([`Need::more`]): the next shows once this one is seen or answered.
fn one_per_tab(needs: Vec<Need>) -> Vec<Need> {
    let mut out: Vec<Need> = Vec::with_capacity(needs.len());
    for n in needs {
        match out.iter_mut().find(|m| m.agent.window_id == n.agent.window_id) {
            Some(m) if m.via.is_some() && n.via.is_none() => *m = Need { more: m.more + 1, ..n },
            Some(m) => m.more += 1,
            None => out.push(n),
        }
    }
    out
}

/// Inputs to [`ViewModel::build`] besides the snapshot.
pub struct BuildArgs<'a> {
    pub client: Option<&'a str>,
    pub now: f64,
    pub collator: &'a Collator,
    /// None: no branches/status (tests, or a UI that does not want them).
    pub git: Option<&'a mut GitCache>,
    /// Newest first (EventLog::newest).
    pub log: Vec<Event>,
    pub watcher_age: Option<f64>,
}

impl ViewModel {
    /// A one-shot view: slots with no memory of earlier frames (a `--once`
    /// render, a test). A UI that redraws uses [`build_with`](Self::build_with).
    pub fn build(snap: &Snapshot, args: BuildArgs<'_>) -> ViewModel {
        ViewModel::build_with(snap, args, &mut SlotMemo::default())
    }

    /// The view, with `memo` keeping each provisional slot this process has
    /// shown ([`SlotMemo`], [`assign_slots`]) and updated for the next frame.
    pub fn build_with(snap: &Snapshot, args: BuildArgs<'_>, memo: &mut SlotMemo) -> ViewModel {
        let BuildArgs { client, now, collator, mut git, log, watcher_age } = args;
        let blink = snap.blink();
        let cl = client.and_then(|c| snap.client(c));
        let cur_win = cl.map(|c| c.window_id.clone());
        let cur_session = cl.and_then(|c| {
            if !c.session.is_empty() {
                Some(c.session.clone())
            } else {
                snap.find(&c.window_id).map(|w| w.session.clone())
            }
        });
        let cw = cur_win.as_deref();
        let master = snap.master.as_ref().map(|w| Agent::from_window(w, blink, cw, now));
        let slots = assign_slots(&snap.windows, now, memo);
        // `@spaces` on (the global option, off this view's client row, else
        // any client's): shells, and the pending spaces, are a thing.
        let spaces_on = cl.or(snap.clients.first()).is_some_and(|c| c.spaces == "on");
        // THE kids' verdict, once, over EVERY space: NEEDS YOU, the counts
        // and the pins are global (agent-jump.sh list, ⌥S), so they never
        // flip with the scope (⌥⇧V). The scope only changes what is DRAWN ([`ViewModel::kids_split`]).
        let kids = kid_roots(&snap.windows, None);
        let kid = |w: &Window| kids.contains_key(&w.id);
        let agent = |w: &Window| Agent {
            slot: slots.get(&w.id).copied(),
            pending: Pending::of(w).filter(|_| spaces_on),
            child_of: kids.get(&w.id).cloned(),
            depth: kid_depth(&snap.windows, &w.id, &kids),
            // (A child is never marked: [`Agent::back`].)
            back: w.snooze_back.filter(|_| !kid(w)),
            // (A parent's span fills from its tab children's own reports.)
            kids_progress: w
                .progress
                .as_ref()
                .filter(|r| r.until.is_some())
                .and_then(|_| crate::progress::kids_progress(&w.id, &snap.windows)),
            ..Agent::from_window(w, blink, cw, now)
        };

        let needs = kid_needs(snap, &kids, None)
            .into_iter()
            .filter_map(|(q, via)| {
                let w = q.window?;
                Some(Need { via: via.map(&agent), ..Need::new(agent(&w), q.stamp) })
            })
            .collect();
        let needs = one_per_tab(needs);

        // (A child is counted in its parent's state, never on its own.)
        let shown = |w: &&Window| !model::HIDDEN.contains(&w.session.as_str()) && w.session != HOLD && !kid(w);
        let counts = Counts::of(snap.windows.iter().filter(shown));

        let mut names: Vec<&str> = snap.windows.iter().filter(shown).map(|w| w.session.as_str()).collect();
        names.sort();
        names.dedup();
        let mut spaces = Vec::new();
        for name in names {
            let mut ws: Vec<&Window> = snap.windows.iter().filter(|w| w.session == name).collect();
            ws.sort_by_key(|w| w.index);
            // The hidden `pending` session: each claude building a space is
            // a space of its own, at the number it holds (spaces on only).
            if spaces_on && name == PENDING {
                for w in ws.iter().filter(|w| w.is_pending()) {
                    spaces.push(pending_space(w, agent(w), cw));
                }
                ws.retain(|w| !w.is_pending());
                if ws.is_empty() {
                    continue;
                }
            }
            let active = ws.iter().find(|w| w.active).copied();
            let path = active.map(|w| w.path.clone()).unwrap_or_default();
            let (branch, status) = match git.as_deref_mut() {
                Some(g) => (g.branch(&path, now), g.status(&path, now)),
                None => (String::new(), None),
            };
            let (agents, plain): (Vec<&Window>, Vec<&Window>) =
                ws.iter().partition(|w| !w.state.is_empty() || Some(w.id.as_str()) == cw);
            spaces.push(Space {
                name: name.to_string(),
                is_current: ws.iter().any(|w| Some(w.id.as_str()) == cw),
                counts: Counts::of(ws.iter().copied().filter(|w| !kid(w))),
                active_window: active.map(|w| w.id.clone()),
                active_index: active.map(|w| w.index),
                path_short: text::sanitize(&tilde(&path)),
                path,
                branch,
                git: status,
                agents: agents.into_iter().map(agent).collect(),
                plain: plain.into_iter().map(agent).collect(),
                // Session options: every row of the session carries the same.
                index: ws.first().and_then(|w| w.space_index),
                hidden: ws.first().is_some_and(|w| w.space_hidden),
                color: ws.first().map(|w| w.space_color.clone()).unwrap_or_default(),
                home: ws.iter().find(|w| w.home).map(|w| w.id.clone()),
                pending: None,
                thread_at: last_prompt(ws.iter().copied()),
                open: false,
                back: back_count(ws.iter().copied(), spaces_on && !ws.first().is_some_and(|w| w.space_hidden), &kid),
            });
        }

        let mut parked_ws: Vec<&Window> = snap.windows.iter().filter(|w| w.session == HOLD).collect();
        parked_ws.sort_by_key(|w| w.index);
        let mut parked: Vec<Parked> = parked_ws.into_iter().map(|w| Parked::of_window(w, agent(w), now)).collect();
        order_parked(&mut parked);

        ViewModel {
            now,
            client: client.map(String::from),
            client_gone: client.is_some() && cl.is_none(),
            cur_win,
            cur_session,
            blink,
            counts,
            needs,
            spaces,
            parked,
            // (Nor does the log speak of the master.)
            log: log
                .into_iter()
                .filter(|e| e.session != model::MASTER && snap.master.as_ref().is_none_or(|m| m.id != e.window_id))
                .map(|e| LogEntry::new(e, now)).collect(),
            watcher_age,
            locale: collator.name().to_string(),
            slot_width: hotkeys::slot_width(slots.values().copied().max()),
            scope: Scope::default(),
            shells: spaces_on,
            view: cl.or(snap.clients.first()).map_or_else(crate::bands::View::default, |c| crate::bands::View::of(&c.status.sidebar_view)),
            pinned: Vec::new(),
            kept_ask: kept_ask_after(cl.or(snap.clients.first()).map_or("", |c| c.status.kept_ask_days.as_str())),
            desk: Vec::new(),
            kids,
            closed: None,
            master,
        }
    }

    /// The PINNED agents ([`Agent::is_pinned`]) in PIN order: the first
    /// pinned first (`@agent_pinned`'s time, then the window id's number),
    /// so pinning another never moves the ones already there. A window
    /// linked into two spaces is listed once: its copy in the client's
    /// session, else its first in THE space order.
    pub fn pinned_agents(&self) -> Vec<&Agent> {
        self.top_of(Agent::is_pinned, |a| a.pinned)
    }

    /// The KEPT agents ([`Agent::is_kept`]) in KEEP order: first kept (or
    /// last confirmed) first (`@agent_kept`, then the window id's number),
    /// each window once as [`pinned_agents`](Self::pinned_agents) lists it.
    pub fn kept_agents(&self) -> Vec<&Agent> {
        self.top_of(Agent::is_kept, |a| a.kept)
    }

    /// The agents `pick` takes, each window once (its copy in the client's
    /// session, else its first in THE space order), ordered by `at` then
    /// the window id's number.
    fn top_of(&self, pick: fn(&Agent) -> bool, at: fn(&Agent) -> Option<i64>) -> Vec<&Agent> {
        let mut seen = std::collections::HashSet::new();
        let cur = self.cur_session.as_deref();
        let spaces = self.ordered_spaces();
        let mine = spaces.iter().filter(|s| Some(s.name.as_str()) == cur);
        let rest = spaces.iter().filter(|s| Some(s.name.as_str()) != cur);
        let mut v: Vec<&Agent> =
            mine.chain(rest).flat_map(|s| s.agents.iter()).filter(|a| pick(a) && seen.insert(a.window_id.as_str())).collect();
        v.sort_by_key(|a| (at(a).unwrap_or(0), id_num(&a.window_id)));
        v
    }

    /// The KEPT agents of the top block (a split view's [`pinned`](Self::pinned)
    /// past its pins).
    pub fn kept(&self) -> impl Iterator<Item = &Agent> {
        self.pinned.iter().filter(|a| a.is_kept())
    }

    /// The view the sidebar lays out: every pinned agent, then every kept
    /// one, MOVED out of its space (each copy of a linked window) into
    /// [`pinned`](Self::pinned), the pins in pin order, the kept in keep
    /// order. The spaces keep their counts (still the whole space's) and
    /// their shells.
    pub fn pins_split(&self) -> ViewModel {
        let pinned: Vec<Agent> = self.pinned_agents().into_iter().chain(self.kept_agents()).cloned().collect();
        let mut v = self.clone();
        let ids: std::collections::HashSet<&str> = pinned.iter().map(|a| a.window_id.as_str()).collect();
        for sp in &mut v.spaces {
            sp.agents.retain(|a| !(a.is_top() && ids.contains(a.window_id.as_str())));
        }
        v.pinned = pinned;
        v
    }

    /// Some agent of the view's spaces is a desk tab ([`Agent::is_desk`]).
    pub fn has_desk(&self) -> bool {
        self.agents().any(Agent::is_desk)
    }

    /// The view the sidebar lays out with the DESK TABS ([`Agent::is_desk`])
    /// MOVED out of their space into [`desk`](Self::desk), in window order
    /// (with the kids folded under them: split the kids first, then the pins,
    /// then this). Their space no longer lists them nor COUNTS them (its
    /// [`Space::counts`], which its header, the dock and the dormancy rule
    /// read), and neither does the title row ([`ViewModel::counts`], and the
    /// space scope's [`Scope::counts`]): desk tabs are not work out, by one
    /// rule in every count. Nothing else moves.
    pub fn desk_split(&self) -> ViewModel {
        let mut v = self.clone();
        let mut desk = Vec::new();
        let mut gone = std::collections::HashSet::new();
        for sp in &mut v.spaces {
            let (d, keep): (Vec<Agent>, Vec<Agent>) = std::mem::take(&mut sp.agents).into_iter().partition(Agent::is_desk);
            for a in &d {
                let Some(c) = a.cat else { continue };
                sp.counts.0[c as usize] = sp.counts.0[c as usize].saturating_sub(1);
                // (The title's counts hold each window id once.)
                if gone.insert(a.window_id.clone()) {
                    v.counts.0[c as usize] = v.counts.0[c as usize].saturating_sub(1);
                }
            }
            sp.agents = keep;
            desk.extend(d);
        }
        // The scoped space's title counts each window id with a copy there
        // once: a desk tab counts there when its desk copy is in it (main),
        // or a second copy linked into it is.
        if let Some(s) = v.scope.session.clone() {
            let mut here = std::collections::HashSet::new();
            for a in &desk {
                let Some(c) = a.cat else { continue };
                let linked = a.session == s || self.agents().any(|b| b.window_id == a.window_id && b.session == s);
                if linked && here.insert(a.window_id.clone()) {
                    v.scope.counts.0[c as usize] = v.scope.counts.0[c as usize].saturating_sub(1);
                }
            }
        }
        desk.sort_by_key(|a| (a.index, id_num(&a.window_id)));
        v.desk = desk;
        v
    }

    /// Some agent of the view is a child ([`Agent::child_of`]).
    pub fn has_kids(&self) -> bool {
        self.agents().any(|a| a.child_of.is_some())
    }

    /// The view the sidebar lays out with the KIDS folded like native
    /// subagents: every child ([`Agent::child_of`]: THE verdict's root,
    /// [`kid_roots`]) MOVED out of its space's agents into its root's
    /// [`Agent::nested`] (every copy of a linked root; each child once, in
    /// THE space order then window order; a grandchild under its
    /// grandparent's card). A child whose root is no card of the view (a
    /// race) stays an agent of its own. SCOPE (drawing only): in space scope
    /// a child in the drawn space whose root is not drawn (another space,
    /// not pinned) stays in its space's group as a card of its own, so it
    /// never vanishes; it still counts toward nothing (the counts are the
    /// every-space verdict's). Letters were assigned before this (a child
    /// keeps its letter); the spaces keep their counts. Split the pins after
    /// this ([`pins_split`](Self::pins_split)): a child is never pinned.
    pub fn kids_split(&self) -> ViewModel {
        let listed: std::collections::HashSet<&str> =
            self.agents().chain(&self.pinned).filter(|a| a.child_of.is_none()).map(|a| a.window_id.as_str()).collect();
        let scope = self.scope.session.as_deref();
        let drawn = |root: &str| {
            scope.is_none_or(|s| {
                // (A desk tab is drawn in every scope, as a pin is.)
                self.agents().chain(&self.pinned).any(|a| a.window_id == root && (a.session == s || a.is_top() || a.is_desk()))
            })
        };
        let mut kids: HashMap<String, Vec<Agent>> = HashMap::new();
        let mut folded = std::collections::HashSet::new();
        // A child left as its own card away from its root: `↳ a · work`.
        let mut away: HashMap<String, String> = HashMap::new();
        for a in self.ordered_spaces().into_iter().flat_map(|s| s.agents.iter()) {
            let Some(p) = a.child_of.as_ref().filter(|p| listed.contains(p.as_str())) else { continue };
            // (Any copy of it in the drawn space: a linked one too.)
            let here = scope.is_some_and(|s| self.agents().any(|b| b.window_id == a.window_id && b.session == s));
            if here && !drawn(p) {
                if let Some(r) = self.agents().chain(&self.pinned).find(|r| r.window_id == *p) {
                    let space = text::sanitize(&r.session);
                    let tag = match r.letter {
                        Some(l) => format!("{KIN_MARK}{l} · {space}"),
                        None => format!("{KIN_MARK}{space}"),
                    };
                    away.insert(a.window_id.clone(), tag);
                }
                continue;
            }
            if folded.insert(a.window_id.clone()) {
                kids.entry(p.clone()).or_default().push(Agent { nested: Vec::new(), ..a.clone() });
            }
        }
        let mut v = self.clone();
        for sp in &mut v.spaces {
            sp.agents.retain(|a| !folded.contains(&a.window_id));
        }
        // (A view already pin-split: its pinned parents nest theirs too.)
        v.pinned.retain(|a| !folded.contains(&a.window_id));
        for a in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()).chain(v.pinned.iter_mut()) {
            a.nested = kids.get(&a.window_id).cloned().unwrap_or_default();
            if let Some(t) = away.get(&a.window_id) {
                a.away = Some(t.clone());
            }
        }
        v
    }

    /// The sidebar's scope (agent-roster.py `Strip.load` + `strip_model`),
    /// from the snapshot this view was built from. The options ride on the
    /// client rows: this view's client's, else any client's (they are global).
    ///
    /// - `@spaces` on: the client's window is an agent row only when it has
    ///   an agent state (it moves to `plain`), in either scope.
    /// - Space scope with the client's session known: `scope.session` and
    ///   its counts are set, and that session's agents get their
    ///   [`Agent::ordinal`]. Which rows show is the layout's business: NEEDS
    ///   YOU, spaces and parked stay global.
    pub fn apply_scope(&mut self, snap: &Snapshot) {
        let mut scope = Scope::read(snap, self.client.as_deref(), self.cur_session.as_deref());
        if scope.spaces {
            // (A pending space's claude is its one card, with a state or not.)
            for sp in self.spaces.iter_mut().filter(|sp| sp.pending.is_none()) {
                if let Some(k) = sp.agents.iter().position(|a| a.state.is_empty()) {
                    sp.plain.push(sp.agents.remove(k));
                    sp.plain.sort_by_key(|a| a.index);
                }
            }
        }
        if let Some(s) = scope.session.clone() {
            scope.counts = Counts::of(snap.windows.iter().filter(|w| w.session == s && !self.kids.contains_key(&w.id)));
            for sp in self.spaces.iter_mut().filter(|sp| sp.name == s) {
                // `agents` is already in window-index order.
                for (n, a) in sp.agents.iter_mut().filter(|a| !a.state.is_empty()).enumerate() {
                    a.ordinal = Some(n as u32 + 1);
                }
            }
        }
        self.scope = scope;
    }

    /// `a`'s number label (zero-padded to `slot_width`), None when it holds
    /// no slot. Tests only: no UI draws the number labels any more.
    #[cfg(test)]
    pub fn slot_label(&self, a: &Agent) -> Option<String> {
        a.slot.map(|s| hotkeys::slot_label(s, self.slot_width))
    }

    /// Every agent row in sidebar order (space by space), for hit-testing
    /// or numbering.
    pub fn agents(&self) -> impl Iterator<Item = &Agent> {
        self.spaces.iter().flat_map(|s| s.agents.iter())
    }

    /// Every RATE-LIMITED agent ([`Agent::limit`]) of every space, PINNED
    /// included (a split view moves pins out of their spaces), each window
    /// once: the sidebar's rate-limit banner and the menu's count. The kids
    /// nested under a card ([`Agent::nested`]) count too.
    pub fn limited(&self) -> Vec<&Agent> {
        let mut seen = std::collections::HashSet::new();
        self.pinned
            .iter()
            .chain(self.agents())
            .chain(&self.desk)
            .flat_map(|a| std::iter::once(a).chain(&a.nested))
            .filter(|a| a.limit.is_some() && seen.insert(a.window_id.as_str()))
            .collect()
    }

    /// The spaces in THE space order ([`space_order`]).
    pub fn ordered_spaces(&self) -> Vec<&Space> {
        let mut v: Vec<&Space> = self.spaces.iter().collect();
        v.sort_by_key(|s| space_order(s));
        v
    }

    /// The STASHED entries ([`crate::stashed`]) merged into `parked`, each
    /// once ([`Parked::of_entry`]). The windows keep their order (by window
    /// index); the entries go in oldest stashed first, each before the first
    /// window parked after it (a window without `@stash_ts` never moves an
    /// entry ahead of it), so the list reads by stash age wherever the
    /// windows do. Calling it again replaces the entries, never doubles them.
    /// Then the SNOOZED rows, both sources, go first by wake ([`order_parked`]).
    pub fn add_stashed(&mut self, entries: &[crate::stashed::StashEntry]) {
        self.parked.retain(|p| p.entry.is_none());
        // The windows back in index order (the build put the snoozed first).
        self.parked.sort_by_key(|p| p.agent.index);
        let mut es: Vec<Parked> = entries.iter().map(|e| Parked::of_entry(e, self.blink, self.now)).collect();
        es.sort_by(|a, b| a.parked_at.cmp(&b.parked_at).then_with(|| a.entry.cmp(&b.entry)));
        let windows = std::mem::take(&mut self.parked);
        let mut es = es.into_iter().peekable();
        for w in windows {
            while let Some(e) = es.next_if(|e| w.parked_at.is_some_and(|t| e.parked_at.is_some_and(|et| et < t))) {
                self.parked.push(e);
            }
            self.parked.push(w);
        }
        self.parked.extend(es);
        order_parked(&mut self.parked);
    }

    /// The stash's last close ([`crate::stashed::Stash::closed`], read with
    /// its entries) as this view's [`ViewModel::closed`].
    pub fn add_closed(&mut self, stash: &crate::stashed::Stash) {
        self.closed = stash.closed().cloned();
    }

    /// The SNOOZED parked rows ([`Parked::wake_at`]): the first ones, by
    /// [`order_parked`].
    pub fn snoozed(&self) -> impl Iterator<Item = &Parked> {
        self.parked.iter().filter(|p| p.wake_at.is_some())
    }


    pub fn to_json(&self) -> Value {
        obj![
            ("now", self.now), ("client", self.client.clone()), ("client_gone", self.client_gone),
            ("cur_win", self.cur_win.clone()), ("cur_session", self.cur_session.clone()),
            ("blink", self.blink), ("locale", &self.locale), ("watcher_age", self.watcher_age),
            ("slot_width", self.slot_width), ("view", self.view.name()),
            ("counts", counts_json(&self.counts)),
            ("needs", Value::Arr(self.needs.iter().map(Need::to_json).collect())),
            ("spaces", Value::Arr(self.spaces.iter().map(Space::to_json).collect())),
            ("parked", Value::Arr(self.parked.iter().map(Parked::to_json).collect())),
            ("log", Value::Arr(self.log.iter().map(LogEntry::to_json).collect())),
        ]
    }
}

/// The whole read side in one place: a UI holds one Core and calls
/// [`refresh`](Core::refresh) on its tick.
pub struct Core {
    pub tmux: Tmux,
    pub git: GitCache,
    pub events: EventLog,
    pub collator: Collator,
    /// How many log events a view carries.
    pub log_limit: usize,
    /// The snapshot the last view was built from (actions re-check against it).
    pub snapshot: Snapshot,
    /// The provisional slots this UI has shown, across frames.
    pub slots: SlotMemo,
    /// The stashed entries (closed-tabs.sh's pinned history), read again
    /// only when the file changed: the Parked rows that are no window.
    pub stashed: crate::stashed::Stash,
}

impl Core {
    /// tmux from the env (AGENT_UI_TMUX_SOCKET), the default event log, the
    /// environment's collation.
    pub fn new(tmux: Tmux) -> Core {
        Core {
            tmux,
            git: GitCache::new(),
            events: EventLog::default_path(),
            collator: Collator::from_env(),
            log_limit: 50,
            snapshot: Snapshot::default(),
            slots: SlotMemo::default(),
            stashed: crate::stashed::Stash::from_env(),
        }
    }

    /// One tmux call, then the view for `client`. Never blocks on git
    /// status; a branch read may take up to BRANCH_WAIT on a cache miss.
    /// A failed tmux call keeps the last snapshot ([`Tmux::try_snapshot`]),
    /// so one busy tick neither blanks the view nor forgets its slots.
    pub fn refresh(&mut self, client: Option<&str>) -> ViewModel {
        if let Some(s) = self.tmux.try_snapshot() {
            self.snapshot = s;
        }
        self.rebuild(client)
    }

    /// The view from the last snapshot (e.g. after a git result landed).
    pub fn rebuild(&mut self, client: Option<&str>) -> ViewModel {
        let now = text::now();
        let log = self.events.newest(self.log_limit);
        let mut v = ViewModel::build_with(
            &self.snapshot,
            BuildArgs {
                client,
                now,
                collator: &self.collator,
                git: Some(&mut self.git),
                log,
                watcher_age: crate::actions::watcher_age(),
            },
            &mut self.slots,
        );
        v.add_stashed(self.stashed.entries());
        v.add_closed(&self.stashed);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::tests::row;

    fn snap() -> Snapshot {
        let rows = [
            row("main", 3, "@3", &[("state", "running"), ("summary", "proj/Three"), ("workflow", "1"), ("since", "900 running")]),
            row("main", 1, "@1", &[("state", "needs-input"), ("summary", "proj/One"), ("since", "100 needs-input"),
                ("detail_kind", "ask"), ("detail", "which deck?"), ("active", "1"), ("path", "/nonexistent/main")]),
            row("main", 2, "@2", &[]),
            row("work", 1, "@4", &[("state", "failed"), ("summary", "Four"), ("since", "300 failed"), ("active", "1")]),
            row("work", 2, "@5", &[("state", "done"), ("summary", "Five"), ("workflow", "1")]),
            row("agents", 1, "@6", &[("state", "running")]),
            row("btop-popup", 1, "@7", &[("state", "failed")]),
            row("stash", 1, "@8", &[("summary", "x"), ("stash_label", "Parked one"), ("stash_session", "sid"),
                ("stash_ts", "500"), ("stash_origin", "main")]),
            row("stash", 0, "@9", &[("state", "needs-input")]),
            row("Alpha", 0, "@10", &[("state", "idle"), ("active", "1")]),
            "\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain".into(),
        ];
        Snapshot::parse(&rows.join("\n"))
    }

    /// `@tab_busy`: `<verb> <epoch>` and nothing else, the contract's eight
    /// verbs, live for [`BUSY_TTL`] (tab-busy-lib.sh's own number).
    #[test]
    fn tab_busy_parses_and_expires() {
        for (raw, verb) in [("parking", Verb::Parking), ("snoozing", Verb::Snoozing), ("closing", Verb::Closing), ("settling", Verb::Settling),
            ("sleeping", Verb::Sleeping), ("waking", Verb::Waking), ("moving", Verb::Moving), ("opening", Verb::Opening)] {
            assert_eq!(Busy::parse(&format!("{raw} 1000")), Some(Busy { verb, at: 1000 }));
            assert_eq!(verb.word(), format!("{raw}…"));
        }
        for junk in ["", "parking", "parking soon", "parking -5", "parking 1000 x", "exploding 1000", "starting 1000", "allowing 1000", "1000 parking"] {
            assert_eq!(Busy::parse(junk), None, "{junk:?}");
        }
        let b = Busy::parse("parking 1000").unwrap();
        for (now, live) in [(1000.0, true), (1044.9, true), (1045.0, false), (9999.0, false), (996.0, true), (990.0, false)] {
            assert_eq!(b.live(now), live, "{now}");
        }
        let lib = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/tab-busy-lib.sh");
        if let Ok(lib) = std::fs::read_to_string(lib) {
            assert!(lib.lines().any(|l| l == format!("BUSY_TTL={BUSY_TTL}")), "tab-busy-lib.sh's BUSY_TTL");
        }
    }

    /// [`Agent::busy_at`] over every state; `waking` only while asleep;
    /// STARTING only for an idle tab born under 30 s ago.
    #[test]
    fn busy_beats_states_and_starting_yields_to_them() {
        let agent = |set: &[(&str, &str)]| Agent::from_window(&Window::parse(&row("main", 1, "@1", set)).unwrap(), false, None, 1000.0);
        for st in ["running", "needs-input", "failed", "done", "idle", ""] {
            assert_eq!(agent(&[("state", st), ("tab_busy", "closing 999")]).busy_at(1000.0), Some(Verb::Closing), "{st}");
        }
        let waking = |set: &[(&str, &str)]| agent(&[&[("state", "idle"), ("kind", "claude"), ("tab_busy", "waking 999")], set].concat());
        assert_eq!(waking(&[("asleep", "900 claude sid")]).busy_at(1000.0), Some(Verb::Waking));
        assert_eq!(waking(&[]).busy_at(1000.0), None, "awake: the mark means nothing");
        let born = |st: &str, at: &str| agent(&[("state", st), ("kind", "claude"), ("born", at)]);
        assert_eq!(born("idle", "990").busy_at(1000.0), Some(Verb::Starting));
        assert_eq!(born("idle", "990").busy_at(1020.0), None, "past its grace");
        assert_eq!((born("idle", "").busy_at(1000.0), born("idle", "junk").busy_at(1000.0)), (None, None));
        for st in ["running", "needs-input", "failed", "done"] {
            assert_eq!(born(st, "990").busy_at(1000.0), None, "{st} wins");
        }
        // This sidebar's own word: under a script's mark, over nothing.
        let mut a = agent(&[("state", "idle"), ("tab_busy", "snoozing 999")]);
        a.local = Some(Verb::Parking);
        assert_eq!((a.busy_at(1000.0), a.busy_at(1100.0)), (Some(Verb::Snoozing), Some(Verb::Parking)));
    }

    fn build(client: Option<&str>) -> ViewModel {
        let c = Collator::new("en_US.UTF-8");
        ViewModel::build(&snap(), BuildArgs { client, now: 1000.0, collator: &c, git: None, log: vec![], watcher_age: None })
    }

    #[test]
    fn spaces_fixed_order_and_exclusions() {
        let v = build(Some("/dev/ttys999"));
        let names: Vec<_> = v.spaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "main", "work"]); // code point order; HIDDEN and stash gone
        let main = &v.spaces[1];
        assert!(main.is_current);
        // Agents by window index (not rank), the client's plain window kept.
        assert_eq!(main.agents.iter().map(|a| a.index).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(main.plain.is_empty());
        assert_eq!(main.active_window.as_deref(), Some("@1"));
        assert_eq!(main.path, "/nonexistent/main");
        assert_eq!(main.counts.nonzero(), vec![(Cat::NeedsInput, 1), (Cat::Working, 1)]);
        assert!(main.agents[1].is_current && main.agents[1].cat.is_none());
        // Without a client the plain window is hidden.
        let v2 = build(None);
        assert_eq!(v2.spaces[1].agents.len(), 2);
        assert_eq!(v2.spaces[1].plain.len(), 1);
    }

    #[test]
    fn needs_and_counts() {
        let v = build(Some("/dev/ttys999"));
        let ids: Vec<_> = v.needs.iter().map(|n| n.agent.window_id.as_str()).collect();
        assert_eq!(ids, ["@4", "@1"]); // failed first; done-with-fleet, stash, HIDDEN excluded
        assert_eq!((v.needs[1].reason_word.as_str(), v.needs[1].reason.as_str()), ("asks", "which deck?"));
        assert_eq!(v.needs[0].reason_word, "failed");
        assert_eq!(v.needs[1].agent.age, "15m");
        // Header: failed 1, needs 1, working 2 (@3, @5), idle 1 (Alpha).
        assert_eq!(v.counts.0, [1, 1, 0, 2, 0, 1]);
        assert_eq!((v.cur_win.as_deref(), v.cur_session.as_deref(), v.client_gone), (Some("@2"), Some("main"), false));
        assert!(build(Some("/dev/nope")).client_gone);
    }

    /// A snapshot with pending spaces: main (⌘1) and notes (⌘4); in the
    /// hidden `pending` session the claude @5 holding space 3 (asking), the
    /// claude @6 holding 2 (working), and @7 with no `@pending_space` (not a
    /// pending space). `spaces`: the client row's `@spaces`.
    fn pending_snap(spaces: &str) -> Snapshot {
        let p = |n: &str, req: &str, color: &str| vec![("pending_space", n.to_string()), ("pending_request", req.to_string()),
            ("pending_color", color.to_string()), ("space_hidden", "1".to_string())];
        let mut five = p("3", "make a rust cli called fizz", "#f5c2e7");
        five.extend([("state", "needs-input".into()), ("detail_kind", "ask".into()), ("detail", "Which crate?".into()),
            ("since", "500 needs-input".into()), ("path", "/nonexistent/home".into())]);
        let mut six = p("2", "clone owner/repo", "#89b4fa");
        six.push(("state", "running".into()));
        let r = |s: &str, i, id: &str, set: &[(&str, String)]| row(s, i, id, &set.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>());
        let rows = [
            row("main", 0, "@1", &[("home", "1"), ("space_index", "1")]),
            row("main", 1, "@2", &[("state", "idle"), ("space_index", "1"), ("active", "1")]),
            row("notes", 0, "@3", &[("home", "1"), ("space_index", "4")]),
            row("notes", 1, "@4", &[("state", "running"), ("space_index", "4")]),
            r("pending", 1, "@5", &five),
            r("pending", 2, "@6", &six),
            row("pending", 3, "@7", &[("state", "idle"), ("space_hidden", "1"), ("pending_request", "stray")]),
            format!("\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain\x1f{spaces}\x1f\x1f"),
        ];
        Snapshot::parse(&rows.join("\n"))
    }

    fn pending_view(spaces: &str) -> ViewModel {
        let c = Collator::new("en_US.UTF-8");
        let args = BuildArgs { client: Some("/dev/ttys999"), now: 1000.0, collator: &c, git: None, log: vec![], watcher_age: None };
        ViewModel::build(&pending_snap(spaces), args)
    }

    /// `@spaces` on: each claude holding a number is a space of its own at
    /// that number, in its colour, its one agent the claude (carrying what
    /// it builds); the session's other windows stay a hidden space as
    /// before; THE space order puts them between the real spaces.
    #[test]
    fn pending_windows_are_spaces_at_their_number() {
        let v = pending_view("on");
        let order: Vec<(Option<u32>, &str)> = v.ordered_spaces().iter().map(|s| (s.index, s.name.as_str())).collect();
        assert_eq!(order, [(Some(1), "main"), (Some(2), "pending:@6"), (Some(3), "pending:@5"), (Some(4), "notes"), (None, "pending")]);
        let p = v.spaces.iter().find(|s| s.name == "pending:@5").unwrap();
        assert_eq!((p.pending.as_deref(), p.hidden, p.color.as_str(), p.home.as_deref()), (Some("@5"), false, "#f5c2e7", None));
        assert_eq!(p.agents.iter().map(|a| a.window_id.as_str()).collect::<Vec<_>>(), ["@5"]);
        assert!(p.shells().is_empty() && p.plain.is_empty() && p.branch.is_empty());
        assert_eq!(p.counts.get(Cat::NeedsInput), 1);
        assert_eq!(p.label(), "3 · creating…");
        let a = &p.agents[0];
        assert_eq!(a.session, "pending"); // the real session: actions need it
        assert_eq!(a.pending, Some(Pending { space: 3, request: "make a rust cli called fizz".into(), color: "#f5c2e7".into() }));
        // The stray window: no space of its own, no pending mark.
        let rest = v.spaces.iter().find(|s| s.name == "pending").unwrap();
        assert!(rest.hidden && rest.pending.is_none() && rest.agents.iter().all(|a| a.pending.is_none()));
        // It asks like any agent: NEEDS YOU and the header's counts (needs 1;
        // working @4 and @6; idle @2 and @7).
        assert_eq!(v.needs.iter().map(|n| n.agent.window_id.as_str()).collect::<Vec<_>>(), ["@5"]);
        assert!(v.needs[0].agent.pending.is_some());
        assert_eq!(v.counts.0, [0, 1, 0, 2, 0, 2]);
        // In space scope the client's space is still main's; nothing moves
        // out of a pending space (its claude is its card, state or not).
        let mut snap = pending_snap("on");
        for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
            w.state.clear();
        }
        let c = Collator::new("en_US.UTF-8");
        let args = BuildArgs { client: Some("/dev/ttys999"), now: 1000.0, collator: &c, git: None, log: vec![], watcher_age: None };
        let mut s = ViewModel::build(&snap, args);
        s.apply_scope(&snap);
        assert_eq!(s.scope.session.as_deref(), Some("main"));
        let six = s.spaces.iter().find(|x| x.name == "pending:@6").unwrap();
        assert_eq!((six.agents.len(), six.plain.len()), (1, 0));
    }

    /// `@spaces` off: nothing changes. The `pending` session is the hidden
    /// space it always was, no agent carries a pending mark, and the view is
    /// exactly the one built without the pending options.
    #[test]
    fn pending_spaces_need_spaces_on() {
        let v = pending_view("");
        assert!(v.spaces.iter().all(|s| s.pending.is_none()));
        assert!(v.spaces.iter().flat_map(|s| s.agents.iter()).chain(v.needs.iter().map(|n| &n.agent)).all(|a| a.pending.is_none()));
        let mut bare = pending_snap("");
        for w in &mut bare.windows {
            (w.pending_space, w.pending_request, w.pending_color) = (None, String::new(), String::new());
        }
        let c = Collator::new("en_US.UTF-8");
        let args = BuildArgs { client: Some("/dev/ttys999"), now: 1000.0, collator: &c, git: None, log: vec![], watcher_age: None };
        assert_eq!(v, ViewModel::build(&bare, args));
    }

    #[test]
    fn parked_rows() {
        let v = build(None);
        assert_eq!(v.parked.len(), 2);
        assert_eq!(v.parked[0].agent.window_id, "@9"); // by index
        assert_eq!(v.parked[1].agent.title, "Parked one");
        assert_eq!((v.parked[1].state_words.as_str(), v.parked[1].suspended), ("suspended", true));
        assert_eq!((v.parked[1].origin.as_str(), v.parked[1].age.as_str()), ("main", "8m"));
        assert_eq!(v.parked[0].state_words, "waiting on you");
        assert!(v.parked.iter().all(|p| p.entry.is_none() && !p.frozen && !p.cold));
    }

    /// A stash window's state: cold (`@stash_cold`) over frozen
    /// (`@stash_frozen`) over the agent's own state, then the older suspend
    /// (`@stash_session`), else an idle shell; and the JSON says which.
    #[test]
    fn parked_window_states() {
        let rows = [
            row("stash", 1, "@1", &[("stash_frozen", "0 4242 python3 -m http.server /tmp"), ("stash_ts", "900")]),
            row("stash", 2, "@2", &[("stash_frozen", "0 4242 vim /tmp"), ("stash_cold", "1")]),
            row("stash", 3, "@3", &[("stash_label", "Shell")]),
            row("stash", 4, "@4", &[("stash_session", "sid")]),
            row("stash", 5, "@5", &[("state", "idle"), ("stash_frozen", " ")]),
            row("stash", 6, "@6", &[("state", "idle"), ("stash_frozen", "0 1 btop /")]),
            // Parked under the old rules, still running (its name: the command).
            row("stash", 7, "@7", &[("name", "btop")]),
            row("stash", 8, "@8", &[("name", "-bash")]),
        ];
        let v = ViewModel::build(&Snapshot::parse(&rows.join("\n")), BuildArgs { client: None, now: 1000.0,
            collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None });
        let got: Vec<(&str, bool, bool)> = v.parked.iter().map(|p| (p.state_words.as_str(), p.frozen, p.cold)).collect();
        assert_eq!(got, [("frozen", true, false), ("cold", true, true), ("idle shell", false, false), ("suspended", false, false),
            ("idle", false, false), ("frozen", true, false), ("running", false, false), ("idle shell", false, false)]);
        assert_eq!(v.parked[0].age, "1m");
        let j = v.parked[1].to_json();
        assert_eq!((j.get("parked_state").and_then(Value::as_str), j.get("cold").and_then(Value::as_bool)), (Some("cold"), Some(true)));
        assert_eq!(j.get("entry"), Some(&Value::Null));
    }

    /// The stashed entries (closed-tabs.sh's pinned history) are Parked rows
    /// of their own: suspended, titled as the picker titles them, their
    /// harness's mark, aged from `stashed_ts`, merged in by stash age (the
    /// windows keep their index order); a garbled line is no row; adding
    /// them again replaces them.
    #[test]
    fn stashed_entries_join_parked() {
        let now = 1_790_001_000.0;
        let rows = [
            row("stash", 1, "@1", &[("stash_label", "Old"), ("stash_ts", "1790000000")]),
            row("stash", 2, "@2", &[("stash_label", "Mid"), ("stash_ts", "1790000400")]),
            row("stash", 3, "@3", &[("stash_label", "New"), ("stash_ts", "1790000900")]),
            row("main", 1, "@4", &[("state", "idle")]),
        ];
        let mut v = ViewModel::build(&Snapshot::parse(&rows.join("\n")), BuildArgs { client: None, now,
            collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None });
        let es = crate::stashed::parse_pinned(crate::stashed::tests::HISTORY);
        v.add_stashed(&es);
        let order: Vec<&str> = v.parked.iter().map(|p| p.agent.window_id.as_str()).collect();
        // Entry 13 stashed at …300, entry 12 at …500: between the windows.
        assert_eq!(order, ["@1", "entry:1790000200-13", "@2", "entry:1790000100-12", "@3"]);
        let p = &v.parked[3];
        assert_eq!((p.entry.as_deref(), p.suspended, p.state_words.as_str()), (Some("1790000100-12"), true, "suspended"));
        // "New Session" is generic: the desc is its title.
        assert_eq!((p.agent.title.as_str(), p.origin.as_str(), p.age.as_str()), ("Fix the parser", "work", "8m"));
        assert_eq!((p.agent.session.as_str(), p.agent.path.as_str(), p.parked_at), (HOLD, "/tmp/proj", Some(1_790_000_500)));
        assert_eq!((p.agent.harness, p.agent.kind_glyph, p.agent.cat), (model::Harness::named("claude"), Some("✳"), None));
        // A specific label keeps the lead; abby told apart by its command.
        let q = &v.parked[1];
        assert_eq!((q.agent.title.as_str(), q.agent.harness, q.age.as_str()), ("proj/Canvas sync", model::Harness::named("abby"), "11m"));
        let j = p.to_json();
        assert_eq!(j.get("entry").and_then(Value::as_str), Some("1790000100-12"));
        // A plain shell kept (no tool): a kept shell, not suspended.
        let sh = crate::stashed::StashEntry::parse(
            r#"{"id":"7-7","ts":1790000000,"session":"main","index":2,"cwd":"/tmp/q","label":"zsh","tool":"","pinned":true}"#).unwrap();
        let k = Parked::of_entry(&sh, false, now);
        assert_eq!((k.state_words.as_str(), k.suspended, k.agent.title.as_str()), (KEPT_SHELL, false, "shell in q (main:2)"));
        assert_eq!(k.agent.harness, model::Harness::OTHER);
        // Again: replaced, never doubled; none: the windows alone.
        v.add_stashed(&es);
        assert_eq!(v.parked.len(), 5);
        v.add_stashed(&[]);
        assert_eq!(v.parked.iter().map(|p| p.agent.window_id.as_str()).collect::<Vec<_>>(), ["@1", "@2", "@3"]);
        // Windows without a stash time never let an entry ahead of them.
        let bare = [row("stash", 1, "@1", &[]), row("stash", 2, "@2", &[])];
        let mut v = ViewModel::build(&Snapshot::parse(&bare.join("\n")), BuildArgs { client: None, now,
            collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None });
        v.add_stashed(&es);
        let order: Vec<&str> = v.parked.iter().map(|p| p.agent.window_id.as_str()).collect();
        assert_eq!(order, ["@1", "@2", "entry:1790000200-13", "entry:1790000100-12"]);
    }

    /// SNOOZED rows (a stash window's `@stash_wake`, an entry's `wake_at`)
    /// go first, soonest wake first, both sources mixed; the rest keep the
    /// stash order after them; each says when it wakes, compact.
    #[test]
    fn snoozed_rows_go_first_by_wake() {
        let now = 1_790_001_000.0;
        let rows = [
            row("stash", 1, "@1", &[("stash_label", "Plain"), ("stash_ts", "1790000000")]),
            row("stash", 2, "@2", &[("stash_label", "Later"), ("stash_wake", "1790012000")]),
            row("stash", 3, "@3", &[("stash_label", "Soon"), ("stash_wake", "1790002800")]),
        ];
        let mut v = ViewModel::build(&Snapshot::parse(&rows.join("\n")), BuildArgs { client: None, now,
            collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None });
        let ids = |v: &ViewModel| v.parked.iter().map(|p| p.agent.window_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&v), ["@3", "@2", "@1"]);
        assert_eq!((v.parked[0].wake.as_str(), v.parked[1].wake_at, v.parked[2].wake.as_str()), ("30m", Some(1_790_012_000), ""));
        let snoozed = crate::stashed::StashEntry::parse(
            r#"{"id":"8-8","ts":1790000000,"session":"work","label":"proj/Nap","tool":"claude","pinned":true,"stashed_ts":1790000100,"wake_at":1790005000}"#).unwrap();
        let mut es = crate::stashed::parse_pinned(crate::stashed::tests::HISTORY);
        es.push(snoozed);
        v.add_stashed(&es);
        // Snoozed: @3 (…2800), the entry (…5000), @2 (…12000); then the
        // stash order: @1, then the entries by stash age.
        assert_eq!(ids(&v), ["@3", "entry:8-8", "@2", "@1", "entry:1790000200-13", "entry:1790000100-12"]);
        // (Past 50 minutes: a clock time, in this process's zone.)
        let clock = text::wake(1_790_005_000, now);
        assert!(clock.contains(':') && !clock.ends_with('m'), "{clock}");
        assert_eq!((v.parked[1].wake.as_str(), v.snoozed().count()), (clock.as_str(), 3));
        let j = v.parked[1].to_json();
        assert_eq!((j.get("wake_at").and_then(Value::as_f64), j.get("wake").and_then(Value::as_str)), (Some(1_790_005_000.0), Some(clock.as_str())));
        // Again: the same, never doubled.
        v.add_stashed(&es);
        assert_eq!(ids(&v).len(), 6);
    }

    /// A shell at the filesystem root is `/` (as `#{b:pane_current_path}`),
    /// a shell with no path its name.
    #[test]
    fn shell_label_at_the_root() {
        let w = |path: &str| Window::parse(&row("main", 2, "@2", &[("name", "zsh"), ("path", path)])).unwrap();
        assert_eq!(shell_label(&w("/")), "/");
        assert_eq!(shell_label(&w("")), "zsh");
        assert_eq!(shell_label(&w("/x/proj/")), "proj");
    }

    #[test]
    fn colours_and_json() {
        let v = build(Some("/dev/ttys999"));
        let three = &v.spaces[1].agents[2];
        assert_eq!((three.glyph, three.color), ("◐", Some("pink"))); // blink "1": pulsing pink
        assert_eq!(three.flag, Some((Flag::Workflow, "teal")));
        assert_eq!((three.project.as_str(), three.short_title.as_str()), ("proj/", "Three"));
        let j = v.to_json().to_json();
        let back = crate::json::parse(&j).unwrap();
        assert_eq!(back.get("spaces").unwrap().as_array().unwrap().len(), 3);
        assert_eq!(back.get("counts").unwrap().get("working").unwrap().as_f64(), Some(2.0));
    }

    /// One frame with no memory (the watcher's own assignment).
    fn slots_of(rows: &[String]) -> Vec<(String, u32)> {
        slots_with(rows, &mut SlotMemo::default())
    }

    /// The slot tests' clock: @agent_pending "1700000000" is 0 s old.
    const T_NOW: f64 = 1_700_000_000.0;

    /// One frame of a UI that remembers what it showed in `memo`, at [`T_NOW`].
    fn slots_with(rows: &[String], memo: &mut SlotMemo) -> Vec<(String, u32)> {
        slots_at(rows, T_NOW, memo)
    }

    fn slots_at(rows: &[String], now: f64, memo: &mut SlotMemo) -> Vec<(String, u32)> {
        let s = Snapshot::parse_at(&rows.join("\n"), now as i64);
        let mut v: Vec<(String, u32)> = assign_slots(&s.windows, now, memo).into_iter().collect();
        v.sort_by_key(|(id, _)| id_num(id));
        v
    }

    fn memo_of(m: &SlotMemo) -> Vec<(String, u32)> {
        let mut v: Vec<(String, u32)> = m.held.iter().map(|(k, &n)| (k.clone(), n)).collect();
        v.sort_by_key(|(id, _)| id_num(id));
        v
    }

    fn ids(v: &[(&str, u32)]) -> Vec<(String, u32)> {
        v.iter().map(|(i, s)| (i.to_string(), *s)).collect()
    }

    /// No stamps yet (the watcher has not ticked): every Active agent gets a
    /// provisional number, lowest first in (session, index) order; idle,
    /// plain, parked and hidden windows get none.
    #[test]
    fn slots_provisional_fill() {
        let got = slots_of(&[
            row("work", 2, "@1", &[("state", "running")]),
            row("main", 3, "@2", &[("state", "needs-input")]),
            row("main", 1, "@3", &[("state", "idle")]),
            row("main", 2, "@4", &[("state", "done")]),                     // needs you
            row("main", 4, "@5", &[("state", "done"), ("workflow", "1")]), // fleet out: working
            row("main", 5, "@6", &[("cua", "1")]),                          // cua out, no state
            row("main", 6, "@7", &[]),                                      // a plain shell
            row("stash", 1, "@8", &[("state", "running")]),                 // parked
            row("agents", 1, "@9", &[("state", "failed")]),                 // hidden
            row("Alpha", 9, "@10", &[("state", "failed")]),
        ]);
        // Alpha:9, main:2, main:3, main:4, main:5, work:2.
        assert_eq!(got, ids(&[("@1", 6), ("@2", 3), ("@4", 2), ("@5", 4), ("@6", 5), ("@10", 1)]));
        // Through the view: the agents carry them, and the label width follows the highest.
        let v = ViewModel::build(&snap(), BuildArgs { client: None, now: 1000.0, collator: &Collator::new("C"), git: None,
            log: vec![], watcher_age: None });
        let main = &v.spaces[1];
        assert_eq!(main.agents.iter().map(|a| a.slot).collect::<Vec<_>>(), [Some(1), Some(2)]); // main:1, main:3
        assert_eq!(v.needs.iter().map(|n| n.agent.slot).collect::<Vec<_>>(), [Some(3), Some(1)]); // work:1, main:1
        assert!(v.parked.iter().all(|p| p.agent.slot.is_none()));
        assert_eq!(v.spaces[0].agents[0].slot, None); // Alpha: idle
        assert_eq!(v.slot_width, 1);
        assert_eq!(v.slot_label(&main.agents[1]).as_deref(), Some("2"));
    }

    /// Stamps are kept; a stamp on an agent that left the Active set (idle,
    /// parked, a plain shell) is ignored and its number is free at once.
    #[test]
    fn slots_stale_stamp_ignored() {
        let got = slots_of(&[
            row("main", 1, "@1", &[("state", "running"), ("slot", "2")]),
            row("main", 2, "@2", &[("state", "idle"), ("slot", "1")]),   // went idle: 1 is free
            row("main", 3, "@3", &[("state", "running")]),               // new: takes 1
            row("stash", 1, "@4", &[("state", "running"), ("slot", "3")]), // parked: 3 is free
            row("main", 4, "@5", &[("slot", "4")]),                      // agent exited
            row("main", 5, "@6", &[("state", "failed")]),                // new: takes 3
        ]);
        assert_eq!(got, ids(&[("@1", 2), ("@3", 1), ("@6", 3)]));
    }

    /// 1–4 held; 3 goes idle: 1, 2, 4 keep theirs and the next agent to
    /// become active takes 3. A later arrival that sorts before it takes 5:
    /// the 3 already shown is never displaced (frames through one memo).
    #[test]
    fn slots_gap_filled_by_the_next_agent() {
        let held = |three: &str| {
            vec![
                row("main", 1, "@1", &[("state", "running"), ("slot", "1")]),
                row("main", 2, "@2", &[("state", "running"), ("slot", "2")]),
                row("main", 3, "@3", &[("state", three), ("slot", "3")]),
                row("main", 4, "@4", &[("state", "needs-input"), ("slot", "4")]),
            ]
        };
        assert_eq!(slots_of(&held("running")), ids(&[("@1", 1), ("@2", 2), ("@3", 3), ("@4", 4)]));
        assert_eq!(slots_of(&held("idle")), ids(&[("@1", 1), ("@2", 2), ("@4", 4)]));
        let mut memo = SlotMemo::default();
        let mut rows = held("idle");
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@2", 2), ("@4", 4)]));
        rows.push(row("zz", 9, "@7", &[("state", "running")])); // last in fill order, still the lowest gap
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@2", 2), ("@4", 4), ("@7", 3)]));
        rows.push(row("aa", 1, "@8", &[("state", "running")])); // sorts first, arrives later
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@2", 2), ("@4", 4), ("@7", 3), ("@8", 5)]));
        // Arriving in the same frame (nothing shown yet), fill order decides.
        assert_eq!(slots_of(&rows), ids(&[("@1", 1), ("@2", 2), ("@4", 4), ("@7", 5), ("@8", 3)]));
    }

    /// The memo, frame by frame: a provisional number is stable across
    /// frames and across earlier-sorting arrivals; a stamp always wins
    /// (adopted even when it differs, and the memo drops the window); leaving
    /// the Active set releases it; a newcomer takes the lowest number free of
    /// stamps AND remembered numbers.
    #[test]
    fn slot_memo_across_frames() {
        let mut memo = SlotMemo::default();
        let run = |s: &str, i: u32, id: &str, slot: &str| {
            let mut set = vec![("state", "running")];
            if !slot.is_empty() {
                set.push(("slot", slot));
            }
            row(s, i, id, &set)
        };
        // Frame 1: one stamped agent, one new one (provisional 2).
        let mut rows = vec![run("main", 1, "@1", "1"), run("work", 5, "@5", "")];
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@5", 2)]));
        assert_eq!(memo_of(&memo), ids(&[("@5", 2)]));
        // Frame 2: the same snapshot, the same numbers.
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@5", 2)]));
        // Frame 3: two unstamped arrivals that sort before @5 (aa < work):
        // they take 3 and 4, never @5's 2.
        rows.push(run("aa", 1, "@6", ""));
        rows.push(run("main", 2, "@7", ""));
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@5", 2), ("@6", 3), ("@7", 4)]));
        assert_eq!(memo_of(&memo), ids(&[("@5", 2), ("@6", 3), ("@7", 4)]));
        // A failed snapshot (no windows at all) forgets nothing: the next
        // good frame shows the same numbers.
        assert_eq!(slots_with(&[], &mut memo), vec![]);
        assert_eq!(memo_of(&memo), ids(&[("@5", 2), ("@6", 3), ("@7", 4)]));
        // Frame 4: the watcher stamps. @5 and @6 as shown; @7 differently
        // (a race): the stamp is adopted, and stamped windows leave the memo.
        rows = vec![run("main", 1, "@1", "1"), run("work", 5, "@5", "2"), run("aa", 1, "@6", "3"),
            run("main", 2, "@7", "9")];
        assert_eq!(slots_with(&rows, &mut memo), ids(&[("@1", 1), ("@5", 2), ("@6", 3), ("@7", 9)]));
        assert!(memo.is_empty());
        // A remembered number a stamp now claims: the stamp wins, the
        // remembered window moves to the lowest free number.
        let mut memo = SlotMemo::default();
        assert_eq!(slots_with(&[run("main", 1, "@1", "")], &mut memo), ids(&[("@1", 1)]));
        assert_eq!(slots_with(&[run("main", 1, "@1", ""), run("main", 2, "@2", "1")], &mut memo),
            ids(&[("@1", 2), ("@2", 1)]));
        // Leaving the set releases a remembered number at once: the next
        // newcomer may take it.
        let mut memo = SlotMemo::default();
        assert_eq!(slots_with(&[run("main", 1, "@1", ""), run("main", 2, "@2", "")], &mut memo),
            ids(&[("@1", 1), ("@2", 2)]));
        let idle = row("main", 1, "@1", &[("state", "idle")]);
        assert_eq!(slots_with(&[idle.clone(), run("main", 2, "@2", "")], &mut memo), ids(&[("@2", 2)]));
        assert_eq!(memo_of(&memo), ids(&[("@2", 2)]));
        assert_eq!(slots_with(&[idle, run("main", 2, "@2", ""), run("zz", 1, "@3", "")], &mut memo),
            ids(&[("@2", 2), ("@3", 1)]));
        // A window that closes is gone from the memo too.
        assert_eq!(slots_with(&[run("zz", 1, "@3", "")], &mut memo), ids(&[("@3", 1)]));
        assert_eq!(memo_of(&memo), ids(&[("@3", 1)]));
    }

    /// A focused prompt (idle + a fresh @agent_pending: the stamp is set
    /// when Mack looks at the asking tab, its turn not resumed) keeps its
    /// slot as the watcher's slot rule does (its stamp, and a provisional
    /// number); bare idle does not. Derived at [`T_NOW`] (the stamp 0 s
    /// old), it SHOWS the library's seen needs-you: in NEEDS YOU, quiet.
    #[test]
    fn slots_answered_prompt_keeps_its_number() {
        let rows = [
            row("main", 1, "@1", &[("state", "running"), ("slot", "1")]),
            row("main", 2, "@2", &[("state", "idle"), ("pending", "1700000000"), ("slot", "2")]),
            row("main", 3, "@3", &[("state", "idle"), ("slot", "3")]),
            row("main", 4, "@4", &[("state", "idle"), ("pending", "1700000000")]),
        ];
        assert_eq!(slots_of(&rows), ids(&[("@1", 1), ("@2", 2), ("@4", 3)]));
        let v = ViewModel::build(&Snapshot::parse_at(&rows.join("\n"), T_NOW as i64), BuildArgs { client: None, now: T_NOW,
            collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None });
        // In NEEDS YOU, quiet (the library's seen needs-you: agent-status
        // returned's queue), drawn as an ask.
        let needs: Vec<(&str, bool)> = v.needs.iter().map(|n| (n.agent.window_id.as_str(), n.agent.loud)).collect();
        assert_eq!(needs, [("@2", false), ("@4", false)]);
        let a = &v.spaces[0].agents;
        assert_eq!(a.iter().map(|a| a.slot).collect::<Vec<_>>(), [Some(1), Some(2), None, Some(3)]);
        assert_eq!((a[1].glyph, a[3].glyph, a[2].glyph), ("◉", "◉", "○"));
        // Through a needs-input → answered → running round trip the number never moves.
        let mut memo = SlotMemo::default();
        for st in [("needs-input", ""), ("idle", "1700000000"), ("running", "")] {
            let r = [row("main", 1, "@1", &[("state", "running")]), row("aa", 1, "@9", &[("state", st.0), ("pending", st.1)])];
            assert_eq!(slots_with(&r, &mut memo), ids(&[("@1", 2), ("@9", 1)]), "{st:?}");
        }
    }

    /// The pause flag set but the state not yet rewritten: `done` and
    /// answered `idle` read `paused` yet keep their stamps, as the watcher's
    /// slot_active (raw state) does, so a newcomer never borrows one. A hook's
    /// real `paused` lets it go.
    #[test]
    fn slots_follow_the_raw_state_under_a_pause_flag() {
        let rows = [
            row("main", 1, "@1", &[("state", "done"), ("paused", "5"), ("slot", "1")]),
            row("main", 2, "@2", &[("state", "idle"), ("pending", "1700000000"), ("paused", "5"), ("slot", "2")]),
            row("main", 3, "@3", &[("state", "idle"), ("paused", "5"), ("slot", "3")]), // no answer: free
            row("main", 4, "@4", &[("state", "paused"), ("paused", "5"), ("slot", "4")]), // the hook wrote it: free
            row("main", 5, "@5", &[("state", "running")]),
        ];
        let s = Snapshot::parse(&rows.join("\n"));
        assert_eq!(s.windows.iter().map(|w| w.state.as_str()).collect::<Vec<_>>(),
            ["paused", "paused", "paused", "paused", "running"]);
        assert_eq!(slots_of(&rows), ids(&[("@1", 1), ("@2", 2), ("@5", 3)]));
    }

    /// The pending stamp ages out: at 600 s the answered agent still holds
    /// its number; at 601 s (an answer-by-No that never resumed, a seen
    /// failure) it is plain idle and lets it go, stamped or remembered. A
    /// junk stamp never held it.
    #[test]
    fn slots_answered_prompt_lapses_after_600s() {
        let answered = |pending: &str, slot: &str| {
            let mut set = vec![("state", "idle"), ("pending", pending)];
            if !slot.is_empty() {
                set.push(("slot", slot));
            }
            vec![row("main", 1, "@1", &[("state", "running"), ("slot", "1")]), row("main", 2, "@2", &set)]
        };
        let fresh = || SlotMemo::default();
        assert_eq!(slots_at(&answered("1700000000", "2"), T_NOW + 600.0, &mut fresh()), ids(&[("@1", 1), ("@2", 2)]));
        assert_eq!(slots_at(&answered("1700000000", "2"), T_NOW + 601.0, &mut fresh()), ids(&[("@1", 1)]));
        assert_eq!(slots_at(&answered("1700000000", "2"), T_NOW + 600.9, &mut fresh()), ids(&[("@1", 1), ("@2", 2)]));
        for junk in ["x", "17e8", " 1700000000", "-1"] {
            assert_eq!(slots_at(&answered(junk, "2"), T_NOW, &mut fresh()), ids(&[("@1", 1)]), "{junk:?}");
        }
        // Remembered (never stamped): kept while fresh, released at 601 s, and
        // the number is free for the next agent.
        let mut memo = SlotMemo::default();
        let r = answered("1700000000", "");
        assert_eq!(slots_at(&r, T_NOW, &mut memo), ids(&[("@1", 1), ("@2", 2)]));
        assert_eq!(slots_at(&r, T_NOW + 600.0, &mut memo), ids(&[("@1", 1), ("@2", 2)]));
        assert_eq!(slots_at(&r, T_NOW + 601.0, &mut memo), ids(&[("@1", 1)]));
        assert!(memo.is_empty());
        let mut r2 = r.clone();
        r2.push(row("zz", 1, "@3", &[("state", "running")]));
        assert_eq!(slots_at(&r2, T_NOW + 602.0, &mut memo), ids(&[("@1", 1), ("@3", 2)]));
        // Through the view: the flag follows the clock.
        let snap = Snapshot::parse(&r.join("\n"));
        for (now, want) in [(T_NOW + 600.0, Some(2)), (T_NOW + 601.0, None)] {
            let v = ViewModel::build(&snap, BuildArgs { client: None, now, collator: &Collator::new("C"), git: None,
                log: vec![], watcher_age: None });
            let a = &v.spaces[0].agents[1];
            assert_eq!(a.slot, want, "{now}");
        }
    }

    /// Duplicates: the lower window id keeps it, the loser fills like a new
    /// agent. A linked window is one window: one slot, its visible link
    /// deciding its place. Junk stamps are new agents.
    #[test]
    fn slots_duplicates_links_and_junk() {
        let got = slots_of(&[
            row("main", 1, "@9", &[("state", "running"), ("slot", "1")]),
            row("main", 2, "@3", &[("state", "running"), ("slot", "1")]),
            row("main", 3, "@5", &[("state", "running"), ("slot", "007")]),
            row("zz", 1, "@6", &[("state", "running")]),
            row("agents", 0, "@6", &[("state", "running")]), // its hidden link does not count
            row("aa", 5, "@7", &[("state", "running"), ("slot", "12")]),
        ]);
        // @3 keeps 1; then by visible link: main:1 @9 → 2, main:3 @5 → 3, zz:1 @6 → 4.
        assert_eq!(got, ids(&[("@3", 1), ("@5", 3), ("@6", 4), ("@7", 12), ("@9", 2)]));
        let s = Snapshot::parse(&[row("main", 1, "@1", &[("state", "running"), ("slot", "12")]),
            row("main", 2, "@2", &[("state", "running")])].join("\n"));
        let v = ViewModel::build(&s, BuildArgs { client: None, now: 0.0, collator: &Collator::new("C"), git: None,
            log: vec![], watcher_age: None });
        assert_eq!(v.slot_width, 2);
        let labels: Vec<_> = v.spaces[0].agents.iter().map(|a| v.slot_label(a)).collect();
        assert_eq!(labels, [Some("12".to_string()), Some("01".to_string())]);
    }

    /// The fill order is plain BYTE order (the watcher's), never the locale's
    /// collation: "Zeta" comes before "alpha" (en_US would say the opposite),
    /// and "_x" after "Zeta" but before "alpha". A linked window sorts by its
    /// byte-smallest non-hidden session and that link's index. The lower
    /// numeric id wins a duplicate (@9 < @10 though "@10" < "@9" as text).
    #[test]
    fn slots_fill_in_byte_order() {
        let got = slots_of(&[
            row("alpha", 1, "@1", &[("state", "running")]),
            row("Zeta", 1, "@2", &[("state", "running")]),
            row("_x", 1, "@3", &[("state", "running")]),
            row("beta", 9, "@4", &[("state", "running")]),
            row("Beta", 7, "@4", &[("state", "running")]),   // linked: "Beta" < "beta", index 7
            row("agents", 0, "@4", &[("state", "running")]), // hidden: never its sort key
            row("Beta", 8, "@5", &[("state", "running")]),
        ]);
        // Byte order: "Beta":7 @4, "Beta":8 @5, "Zeta" @2, "_x" @3, "alpha" @1.
        assert_eq!(got, ids(&[("@1", 5), ("@2", 3), ("@3", 4), ("@4", 1), ("@5", 2)]));
        let got = slots_of(&[
            row("main", 1, "@10", &[("state", "running"), ("slot", "1")]),
            row("main", 2, "@9", &[("state", "running"), ("slot", "1")]),
        ]);
        assert_eq!(got, ids(&[("@9", 1), ("@10", 2)]));
        // The collation the view is built with does not change any of it.
        let snap = Snapshot::parse(&[row("alpha", 1, "@1", &[("state", "running")]),
            row("Zeta", 1, "@2", &[("state", "running")])].join("\n"));
        for loc in ["en_US.UTF-8", "C"] {
            let v = ViewModel::build(&snap, BuildArgs { client: None, now: 0.0, collator: &Collator::new(loc), git: None,
                log: vec![], watcher_age: None });
            let slot = |id: &str| v.agents().find(|a| a.window_id == id).and_then(|a| a.slot);
            assert_eq!((slot("@2"), slot("@1")), (Some(1), Some(2)), "{loc}");
        }
    }

    /// The scope's inputs ride on the client rows; ordinals count agents by
    /// window index, shells skipped; @spaces "on" (only) drops the client's shell.
    #[test]
    fn scope_from_client_rows() {
        let base = [
            row("proj", 1, "@1", &[]),
            row("proj", 2, "@2", &[("state", "idle")]),
            row("proj", 3, "@3", &[]),
            row("proj", 5, "@5", &[("state", "failed")]),
            row("proj", 4, "@4", &[("state", "running")]),
            row("proj", 9, "@9", &[]),
            row("proj", 12, "@12", &[("state", "needs-input")]),
            row("other", 1, "@50", &[("state", "running")]),
        ];
        let at = |clients: &[&str], client: &str| {
            let mut rows: Vec<String> = base.to_vec();
            rows.extend(clients.iter().map(|c| c.to_string()));
            let snap = Snapshot::parse(&rows.join("\n"));
            let mut v = ViewModel::build(&snap, BuildArgs { client: Some(client), now: 0.0, collator: &Collator::new("C"),
                git: None, log: vec![], watcher_age: None });
            v.apply_scope(&snap);
            v
        };
        let proj = |v: &ViewModel| -> Vec<(String, Option<u32>)> {
            v.spaces.iter().find(|s| s.name == "proj").unwrap().agents.iter()
                .map(|a| (a.window_id.clone(), a.ordinal)).collect()
        };
        let o = |v: &[(&str, Option<u32>)]| -> Vec<(String, Option<u32>)> { v.iter().map(|(i, n)| (i.to_string(), *n)).collect() };
        let v = at(&["\x1fclient\x1f/dev/me\x1f@1\x1fproj\x1fon\x1f\x1f"], "/dev/me");
        assert_eq!((v.scope.name(), v.scope.session.as_deref(), v.scope.counts.total()), ("space", Some("proj"), 4));
        assert_eq!(proj(&v), o(&[("@2", Some(1)), ("@4", Some(2)), ("@5", Some(3)), ("@12", Some(4))]));
        assert_eq!(v.spaces.iter().find(|s| s.name == "proj").unwrap().plain.iter().map(|a| a.index).collect::<Vec<_>>(),
            [1, 3, 9]);
        // @spaces "1" is not on: classic, the client's shell kept, no ordinals.
        let v = at(&["\x1fclient\x1f/dev/me\x1f@1\x1fproj\x1f1\x1f\x1f"], "/dev/me");
        assert_eq!((v.scope.spaces, v.scope.session.as_deref()), (false, None));
        assert_eq!(proj(&v)[0], ("@1".to_string(), None));
        // Our own row wins (as agent-roster.py): an old 5-field one has no options.
        let v = at(&["\x1fclient\x1f/dev/me\x1f@50\x1fother", "\x1fclient\x1f/dev/x\x1f@1\x1fproj\x1fon\x1fspace\x1f"],
            "/dev/me");
        assert_eq!((v.scope.spaces, v.scope.session.as_deref()), (false, None));
        // Our client is gone: another client's row carries the (global)
        // options, but the session is unknown: every session.
        let v = at(&["\x1fclient\x1f/dev/x\x1f@1\x1fproj\x1fon\x1fspace\x1f"], "/dev/me");
        assert_eq!((v.scope.name(), v.scope.session.as_deref(), v.scope.toggles()), ("space", None, true));
        // Toggling cycles the option-level scope: space → active → all → space.
        assert_eq!(v.scope.flipped(), "active");
        assert_eq!(Scope::default().flipped(), "space");
        let s = |opt: &str| Scope { spaces: true, opt: opt.into(), ..Scope::default() };
        assert_eq!([s("space").flipped(), s("active").flipped(), s("all").flipped(), s("").flipped()], ["active", "all", "space", "active"]);
        assert!(s("active").active() && !s("all").active() && !s("").active());
        assert_eq!(s("active").name(), "active");
        assert!(Scope { opt: "active".into(), ..Scope::default() }.toggles());
        // Junk goes to this space, as tmux's M-V does (spaces on or off).
        assert_eq!((s("junk").flipped(), Scope { opt: "junk".into(), ..Scope::default() }.flipped()), ("space", "space"));
    }

    /// `@thread_at` → the agent's and its space's last prompt from Mack:
    /// the max over the space's agent windows; an unstamped window counts
    /// from its `@agent_since` while idle, else it is FRESH (None) and so is
    /// its space; shells and the home never count.
    #[test]
    fn last_prompt_is_the_newest_stamp_and_a_missing_one_is_fresh() {
        let build = |rows: &[String]| {
            ViewModel::build(&Snapshot::parse(&rows.join("\n")), BuildArgs { client: None, now: 9000.0,
                collator: &Collator::new("C"), git: None, log: vec![], watcher_age: None })
        };
        let sp = |v: &ViewModel, n: &str| v.spaces.iter().find(|s| s.name == n).unwrap().thread_at;
        let v = build(&[
            row("a", 1, "@1", &[("state", "idle"), ("thread_at", "100")]),
            row("a", 2, "@2", &[("state", "done"), ("thread_at", "300")]),
            row("a", 3, "@3", &[]),                                         // a shell: no stamp, no say
            row("a", 0, "@4", &[("home", "1"), ("state", "idle")]),         // the home: no say
            row("b", 1, "@5", &[("state", "idle"), ("thread_at", "100")]),
            row("b", 2, "@6", &[("state", "idle")]),                        // no stamp, no since: fresh
            row("c", 1, "@7", &[]),                                         // no agent at all
            // Unstamped and idle: its state stamp stands in (d: 500).
            row("d", 1, "@8", &[("state", "idle"), ("thread_at", "100")]),
            row("d", 2, "@9", &[("state", "idle"), ("since", "500 idle")]),
            // Unstamped and not idle (running, done): fresh, whatever its since.
            row("e", 1, "@10", &[("state", "idle"), ("thread_at", "100")]),
            row("e", 2, "@11", &[("state", "running"), ("since", "50 running")]),
            row("f", 1, "@12", &[("state", "done"), ("since", "50 done")]),
        ]);
        assert_eq!((sp(&v, "a"), sp(&v, "b"), sp(&v, "c")), (Some(300), None, None));
        assert_eq!((sp(&v, "d"), sp(&v, "e"), sp(&v, "f")), (Some(500), None, None));
        assert_eq!(v.spaces[0].agents.iter().filter(|a| !a.home).map(|a| a.thread_at).collect::<Vec<_>>(), [Some(100), Some(300)]);
        let d = &v.spaces.iter().find(|s| s.name == "d").unwrap().agents;
        assert_eq!(d.iter().map(|a| (a.thread_at, a.prompted_at())).collect::<Vec<_>>(), [(Some(100), Some(100)), (None, Some(500))]);
        assert!(v.spaces.iter().all(|s| !s.open));
    }

    /// `@space_fold_hours`: decimal hours; 0 off; unset or junk the default.
    #[test]
    fn fold_hours() {
        for (raw, want) in [("", FOLD_AFTER_DEFAULT), ("4", 14_400), (" 6 ", 21_600), ("0.5", 1800), ("0", 0),
            ("-1", FOLD_AFTER_DEFAULT), ("4h", FOLD_AFTER_DEFAULT), ("1.2.3", FOLD_AFTER_DEFAULT)] {
            assert_eq!(fold_after(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn tilde_paths() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(tilde(&format!("{home}/code/x")), "~/code/x");
        assert_eq!(tilde(&home), "~");
        assert_eq!(tilde("/etc"), "/etc");
        assert_eq!(tilde(&format!("{home}x/y")), format!("{home}x/y"));
    }
}
