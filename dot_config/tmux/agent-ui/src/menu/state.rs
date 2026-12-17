//! The menu's state machine, driven by [`Key`]s and clicks, with every side
//! effect behind [`Effects`] so the tests can record instead of act.
//!
//! The keys (one mode at a time):
//! - **List**: a letter (or its capital) goes to the agent holding it AT ONCE
//!   (no second key, no wait); ↑/↓, C-n/C-p, PgUp/PgDn, Home/End and the
//!   wheel move; ⏎ goes to the selected row (the `▪ N parked` row opens the
//!   Parked filter); ⇥/⇧⇥ cycle the filter; `/` searches; Space opens the
//!   actions strip; ⌥S goes next, ⌥X back (nav.sh's history, the same
//!   ⌥X as everywhere else: docs/nav.md); Esc / C-c close. (When CuaNotch's
//!   keyJumpToNeedy is opt+s it owns ⌥S globally, so the popup's ⌥S only
//!   fires while CuaNotch isn't running.)
//! - **Search** (`/`): typed characters (letters and digits included) filter
//!   the list; ⏎ goes to the selected match; Esc leaves the search and clears
//!   it (a second Esc closes); Backspace on an empty query leaves it.
//! - **Actions** (Space): the footer lists what the selected row offers
//!   (`p` pin / unpin: the sidebar's PINNED section, `k` keep / unkeep
//!   (kept.sh; not a pending claude, a home, a shell or a delegated child),
//!   `s` park, `z` snooze
//!   (snooze.sh's durations menu, after this popup closes; on a parked row
//!   too: set or clear its wake), `x` close or discard, `d` its uncommitted
//!   diff in a popup (closes the menu), `v` the preview strip, `r` restart
//!   the watcher, ⏎ go; a parked row offers neither p nor s, a pending
//!   space's claude and a space's home no s nor z; a Claude agent waiting
//!   on a permission prompt offers `y` allow and `n` deny first, answered in
//!   place by [`crate::answer`], no y/n of its own: the capture is the
//!   check); the next key runs one; Esc or any other key cancels.
//! - **y/n** after park / close: only `y` (on a prompt already on screen)
//!   confirms; any other key cancels.
//! - **⌥W**, in every mode: go to the LAST agent ([`Data::last`]); with none,
//!   close the menu.
//!
//! Nothing is silent (2026-12-17): before anything that can block, the
//! frame is drawn ([`Effects::show`]) with the row pressed or what is being
//! done in the footer. A park or close is FOLLOWED ([`Doing`]): its row says
//! `parking…` / `closing…`, "closed X" comes once the window has left the
//! list, and a script that let go of the tab (its `@tab_busy` gone, the tab
//! still there) puts the row back.
//!
//! The safety rules:
//! - Letters resolve against the frame ON SCREEN ([`Menu::drawn`], set by
//!   the renderer), never a list rebuilt since: each letter maps to the
//!   window that held it when the frame was drawn. If that agent has gone
//!   and its letter went to a newcomer before the next frame, the letter
//!   still means the old window (the jump fails and says so); a letter
//!   nobody held in that frame does nothing.
//! - ⏎ and Space act only on a row the user can see and last saw selected:
//!   a refresh that removed it refuses the key ("that tab moved · pick it
//!   again"); a row scrolled off screen is scrolled back instead.
//! - A key that opens a y/n drops the rest of its read, so a paste or a fast
//!   " xy" never confirms itself; a `y` typed before the prompt was drawn
//!   neither confirms nor cancels.
//! - A confirm acts on the window as it is NOW: gone, or moved to another
//!   session meanwhile, refuses with the reason (the core's re-check).
//! - Moved out from under: when a refresh shows the client on another
//!   window than at open and the menu did not cause it (CuaNotch's ⌥S jump,
//!   anything external), [`Menu::moved_away`] is set and the loop closes the
//!   popup rather than leave it stale over the new window. A missing client
//!   row never counts; the menu's own go/next/back close it anyway, and its
//!   own park/close of the client's window is followed, not closed on.

use super::keys::{Key, Mouse};
use super::letters::{Letter, ALPHABET, OVERFLOW_PREFIX};
use super::rows::{build_rows, need_of, Data, Row, RowKey, Tab, Target};
use crate::actions::{Started, TAB_MOVED};
use crate::ansi::StyledLine;
use crate::view::{Agent, Need, Verb, BUSY_TTL};
use ratatui::layout::Rect;
use std::collections::{BTreeMap, HashMap};

/// What the frame on screen offers the keys (set by the renderer).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drawn {
    /// The window rows on screen, in display order.
    pub rows: Vec<Target>,
    /// Key (a letter, or an overflow `;a`) → the row it goes to, for every
    /// key in the frame's data: its first row on screen, else its first row
    /// in the All order.
    pub letters: BTreeMap<Letter, Target>,
    /// Where ⌥W goes in this frame.
    pub last: Option<Target>,
}

impl Drawn {
    /// The frame of `d` with `rows` on screen.
    pub fn of(d: &Data, rows: Vec<Target>) -> Drawn {
        let row = |win: &str| rows.iter().find(|t| t.win == win && !t.parked()).cloned().or_else(|| d.first_row(win));
        let letters = d.letters.iter().filter_map(|(w, &c)| Some((c, row(w)?))).collect();
        let last = d.last.as_deref().and_then(row);
        Drawn { letters, last, rows }
    }
}

/// Everything the menu can do to the outside world. `Err` carries the
/// footer text.
pub trait Effects {
    /// Put `m`'s frame on screen now: a call that may block comes next.
    fn show(&mut self, _m: &mut Menu) {}
    /// Go to `win` as listed under `session` (a parked row unstashes).
    fn go(&mut self, win: &str, session: &str) -> Result<(), String>;
    /// agent-jump.sh next.
    fn next(&mut self) -> Result<(), String>;
    /// nav.sh back: one step back through the client's history (⌥X).
    fn back(&mut self) -> Result<(), String>;
    /// After the y: park / close (or discard a parked tab). Ok: on its way.
    fn park(&mut self, win: &str, session: &str) -> Result<Started, String>;
    fn close(&mut self, win: &str, session: &str) -> Result<Started, String>;
    fn restart_watcher(&mut self) -> String;
    /// Space p: pin (`pin`) or unpin window `win` ([`crate::pins::toggle`]).
    /// Ok = footer text.
    fn pin(&mut self, win: &str, pin: bool) -> Result<String, String>;
    /// Space k: keep or unkeep window `win` (kept.sh `toggle --no-ask`).
    /// Ok = footer text.
    fn keep(&mut self, win: &str) -> Result<String, String>;
    /// Space y / Space n: allow or deny window `win`'s permission prompt,
    /// the one the row showed (`prompt`, [`crate::answer::prompt_key`];
    /// [`crate::answer::answer`]). Ok = footer text.
    fn answer(&mut self, win: &str, allow: bool, prompt: &str) -> Result<String, String>;
    /// Space d: window `win`'s uncommitted diff in a popup of its own
    /// ([`crate::diff`]), once this menu's popup is gone. Ok closes the menu.
    fn diff(&mut self, win: &str) -> Result<(), String>;
    /// Space z: snooze.sh's durations menu for window `win` as listed under
    /// `session` (a stashed entry's `entry:<id>` too), once this menu's
    /// popup is gone ([`crate::actions::Actions::snooze`]). Ok closes the menu.
    fn snooze(&mut self, win: &str, session: &str) -> Result<(), String>;
}

/// Effects that refuse everything: `--once` and tests that must not act.
pub struct NoEffects;

impl Effects for NoEffects {
    fn go(&mut self, _: &str, _: &str) -> Result<(), String> {
        Err("read-only".into())
    }
    fn next(&mut self) -> Result<(), String> {
        Err("read-only".into())
    }
    fn back(&mut self) -> Result<(), String> {
        Err("read-only".into())
    }
    fn park(&mut self, _: &str, _: &str) -> Result<Started, String> {
        Err("read-only".into())
    }
    fn close(&mut self, _: &str, _: &str) -> Result<Started, String> {
        Err("read-only".into())
    }
    fn restart_watcher(&mut self) -> String {
        "read-only".into()
    }
    fn pin(&mut self, _: &str, _: bool) -> Result<String, String> {
        Err("read-only".into())
    }
    fn keep(&mut self, _: &str) -> Result<String, String> {
        Err("read-only".into())
    }
    fn answer(&mut self, _: &str, _: bool, _: &str) -> Result<String, String> {
        Err("read-only".into())
    }
    fn diff(&mut self, _: &str) -> Result<(), String> {
        Err("read-only".into())
    }
    fn snooze(&mut self, _: &str, _: &str) -> Result<(), String> {
        Err("read-only".into())
    }
}

/// Which y/n is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Park,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    pub action: Action,
    pub target: Target,
}

impl Confirm {
    /// The footer's verb: park, close, or discard (closing a parked tab).
    pub fn verb(&self) -> &'static str {
        match self.action {
            Action::Park => "park",
            Action::Close if self.target.parked() => "discard",
            Action::Close => "close",
        }
    }
}

/// A park or close handed to its script, followed until it is true
/// ([`Menu::follow_doing`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Doing {
    pub target: Target,
    pub verb: Verb,
    /// What to say once the window has left the list...
    pub done: String,
    /// ...or, for a close, this pane of it (the agent's) is gone: a split's
    /// window stays.
    pub pane: Option<String>,
    /// When it was asked for (epoch seconds).
    pub asked: f64,
    /// The script's own mark (`@tab_busy`) was seen on the tab.
    pub marked: bool,
}

/// What a row can have done to it (⏎, and the Space strip's keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Go,
    /// Toggle the bottom preview strip.
    Peek,
    /// Pin or unpin (the sidebar's PINNED section).
    Pin,
    /// Keep or unkeep (the sidebar's KEPT section, kept.sh).
    Keep,
    Park,
    Close,
    Restart,
    /// Answer the row's permission prompt: allow (the single-use Yes) or
    /// deny ([`crate::answer`]).
    Allow,
    Deny,
    /// Its uncommitted diff in a popup ([`crate::diff`]).
    Diff,
    /// snooze.sh's durations menu for it (closes this menu first).
    Snooze,
}

/// The actions strip's entries for `t`: (key, act, words). `p` pins (or
/// unpins: the row says which) an agent's window; a parked tab is neither
/// pinned nor parked again; a pending space's claude ([`Target::pending`])
/// is not parked (it is in no space yet: the park would only refuse). `d`
/// shows its diff (a parked one's too). The preview strip is `v` ("view").
/// A row a permission prompt waits on offers `y` allow and `n` deny first.
/// A space's home ([`Target::home`]) is never parked, and with no split
/// never closed (its agent is the home shell pane; prefix Q closes the
/// space), so neither is offered then (2026-10-22). A stashed entry
/// ([`Target::entry`]) offers no `d` (no window, no cwd of its own to read),
/// and no parked row offers `r` (the watcher tracks the bar's agents, none
/// of them parked): a stash window z, x, d, v; an entry z, x, v.
/// `z` snoozes (a snooze parks, so never a pending claude or a home); a
/// parked row offers it too (its wake set, changed or cleared).
pub fn strip(t: &Target) -> Vec<(char, Act, &'static str)> {
    let mut v = Vec::new();
    if t.perm.is_some() && !t.parked() {
        v.push(('y', Act::Allow, "allow"));
        v.push(('n', Act::Deny, "deny"));
    }
    if !t.parked() {
        v.push(('p', Act::Pin, if t.pinned { "unpin" } else { "pin" }));
        // (kept.sh's refusals: a pending claude is in no space yet; a home,
        // a shell or a delegated child is never kept. A kept one can always
        // be let go.)
        if t.kept || (!t.pending && !t.home && t.keepable) {
            v.push(('k', Act::Keep, if t.kept { "unkeep" } else { "keep" }));
        }
        if !t.pending && !t.home {
            v.push(('s', Act::Park, "park"));
        }
    }
    if t.parked() || (!t.pending && !t.home) {
        v.push(('z', Act::Snooze, "snooze"));
    }
    if t.parked() || !(t.home && t.panes <= 1) {
        v.push(('x', Act::Close, if t.parked() { "discard" } else { "close" }));
    }
    // (A stashed entry has no window to diff.)
    if !t.entry() {
        v.push(('d', Act::Diff, "diff"));
    }
    v.push(('v', Act::Peek, "preview"));
    // The watcher tracks the bar's agents: no parked row (a stash window, a
    // stashed entry) is one of them.
    if !t.parked() {
        v.push(('r', Act::Restart, "restart watcher"));
    }
    v
}

/// What a click at a cell does (the click map of the frame on screen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    /// The ✕ in the top border.
    Close,
    /// The header's filter words: the next filter.
    Filter,
    Row(Target),
    /// The `▪ N parked ⇥` row.
    Fold,
}

/// One capture of a pane: None when tmux could not capture it.
#[derive(Debug, Clone, PartialEq)]
pub struct PeekData {
    pub lines: Option<Vec<StyledLine>>,
    /// How many lines were asked for.
    pub n: usize,
}

/// A capture the UI would like: `n` lines of `target`'s pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekWant {
    pub target: Target,
    pub n: usize,
}

/// How long a footer message stays.
pub const MSG_SECS: f64 = 3.0;
/// How long a row keeps this menu's own `parking…` / `closing…` while its
/// script has not marked the tab (the sidebar's PARK_ACK).
pub const ACK: f64 = 1.5;
/// How long after an action the list is read again at [`super::FAST`].
pub const FAST_FOR: f64 = 2.0;
/// Rows the wheel scrolls per notch.
pub const WHEEL_ROWS: usize = 3;

/// A letter key's letter (capitals too), if it is one of [`ALPHABET`].
pub fn letter_key(c: char) -> Option<char> {
    let l = c.to_ascii_lowercase();
    ALPHABET.contains(&l).then_some(l)
}

/// A row's title as the footer names it while something is done to it.
fn name_of(t: &Target) -> String {
    let s = crate::text::clip(&crate::text::sanitize(super::render::shown_title(&t.title)), 40);
    format!("{}…", s.trim_end_matches('…'))
}

pub struct Menu {
    pub data: Data,
    pub tab: Tab,
    pub query: String,
    /// The search has the keys.
    pub searching: bool,
    pub rows: Vec<Row>,
    pub sel: Option<RowKey>,
    /// First list line on screen, and whether the next draw must scroll the
    /// selection into view (false after a wheel scroll).
    pub top: usize,
    pub follow: bool,
    /// Rows a PgUp/PgDn moves (the list's height, set by the renderer).
    pub page: usize,
    pub confirm: Option<Confirm>,
    /// A frame showing the open y/n has reached the terminal: until then a
    /// `y` (typed ahead, or queued during a refresh) answers nothing.
    pub prompt_shown: bool,
    /// Space: the actions strip is open for this row.
    pub actions: Option<Target>,
    /// `;` was typed: the next letter is an OVERFLOW key (`;a`); anything
    /// else (Esc included) only cancels this.
    pub overflow: bool,
    /// The bottom preview strip is on (Space v). Off by default.
    pub preview: bool,
    pub msg: String,
    pub msg_until: f64,
    /// The row being gone to: drawn pressed until the jump is done.
    pub pressed: Option<Target>,
    /// The parks and closes on their way.
    pub doing: Vec<Doing>,
    /// Read the list again quickly until then (epoch seconds).
    pub fast_until: f64,
    /// A row on screen wears a spinner (set by the renderer).
    pub spinning: bool,
    /// The last frame's rows, letters and last agent (set by the renderer):
    /// keys resolve against this.
    pub drawn: Drawn,
    /// The last frame's click map.
    pub clicks: Vec<(Rect, Hit)>,
    /// Captured panes by (window, session).
    pub peeks: HashMap<(String, String), PeekData>,
    /// Lines the preview strip shows (set by the renderer; 0: none).
    pub preview_rows: usize,
    /// The selected row as the user last saw it drawn, or last chose it (a
    /// move, a click, a search, a filter): ⏎ / Space act only while that row
    /// is still listed.
    pub drawn_sel: Option<Target>,
    /// The filter `rows` was built for (the fallback walks the previous
    /// rows of the same filter).
    rows_tab: Tab,
    /// The client's window (its snapshot client row) when the menu opened,
    /// or the first frame that had the row: see [`Menu::moved_away`].
    home_win: Option<String>,
    /// Windows this menu parked or closed: the client leaving one of them
    /// is the menu's own doing, so the menu follows instead of closing.
    acted_on: Vec<String>,
    /// The client's window changed under the open menu and the menu did not
    /// cause it (CuaNotch's ⌥S jump, a click on the tab bar, any outside
    /// switch): the popup is stale over the new window, so the loop closes.
    pub moved_away: bool,
}

impl Menu {
    pub fn new(data: Data, tab: Tab) -> Menu {
        let mut m = Menu {
            data,
            tab,
            query: String::new(),
            searching: false,
            rows: Vec::new(),
            sel: None,
            top: 0,
            follow: true,
            page: 10,
            confirm: None,
            prompt_shown: false,
            actions: None,
            overflow: false,
            preview: false,
            msg: String::new(),
            msg_until: 0.0,
            pressed: None,
            doing: Vec::new(),
            fast_until: 0.0,
            spinning: false,
            drawn: Drawn::default(),
            clicks: Vec::new(),
            peeks: HashMap::new(),
            preview_rows: 0,
            drawn_sel: None,
            rows_tab: tab,
            home_win: None,
            acted_on: Vec::new(),
            moved_away: false,
        };
        m.track_client();
        m.rebuild();
        m
    }

    /// Follow the client's window. The first frame only records it; a
    /// missing client row (a snapshot that timed out, the client between
    /// sessions) changes nothing. Only a row that is present and names
    /// another window counts: after the menu's own park/close of the home
    /// window the new window becomes home, anything else sets
    /// [`moved_away`](Self::moved_away). The menu's go / next / back never
    /// get here: a move that ran closes the menu on the spot.
    fn track_client(&mut self) {
        let Some(cur) = self.data.view.cur_win.clone().filter(|w| !w.is_empty()) else { return };
        match &self.home_win {
            None => self.home_win = Some(cur),
            Some(h) if *h == cur => {}
            Some(h) if self.acted_on.contains(h) => self.home_win = Some(cur),
            Some(_) => self.moved_away = true,
        }
    }

    /// The user picked the current selection: keys may act on it before
    /// the next draw.
    fn chose(&mut self) {
        self.drawn_sel = self.selected_target();
    }

    /// A new refresh's data. Check [`moved_away`](Self::moved_away) after.
    pub fn set_data(&mut self, data: Data) {
        if data != self.data {
            self.data = data;
            self.track_client();
            self.rebuild();
        }
        self.follow_doing(crate::text::now());
    }

    /// The parks and closes on their way, against the newest data: gone from
    /// the list (or the agent's pane gone from a split), it is true and said;
    /// marked by its script and let go again
    /// with the tab still there, it was refused (the script's toast says
    /// why). One never marked is waited for as long as a mark may live.
    pub fn follow_doing(&mut self, now: f64) {
        let mut said = None;
        let data = &self.data;
        self.doing.retain_mut(|d| {
            let Some(a) = data.find(&d.target.win, &d.target.session) else {
                said = Some(std::mem::take(&mut d.done));
                return false;
            };
            if d.pane.as_ref().is_some_and(|p| data.pane_gone(&d.target.win, p)) {
                said = Some(std::mem::take(&mut d.done));
                return false;
            }
            if a.busy.and_then(|b| b.verb_at(now, a.asleep)).is_some() {
                d.marked = true;
            } else if d.marked {
                let un = if d.verb == Verb::Parking { "parked" } else { "closed" };
                said = Some(format!("{} was not {un} (see toast)", d.target.title));
                return false;
            }
            now - d.asked < BUSY_TTL as f64
        });
        if let Some(m) = said {
            self.say(m);
        }
    }

    /// What is being done to `a`'s tab: what its row says over its state
    /// ([`Agent::busy_at`]), else what this menu asked for under [`ACK`] ago.
    pub fn busy(&self, a: &Agent, now: f64) -> Option<Verb> {
        a.busy_at(now).or_else(|| {
            let mine = |d: &&Doing| d.target.win == a.window_id && d.target.session == a.session;
            self.doing.iter().find(mine).filter(|d| !d.marked && now - d.asked < ACK).map(|d| d.verb)
        })
    }

    /// The list is due a quick re-read at `now` (an action is landing).
    pub fn hurried(&self, now: f64) -> bool {
        now < self.fast_until
    }

    /// Say `text` and have it on screen before what comes next.
    fn say_first(&mut self, text: String, fx: &mut dyn Effects) {
        self.say(text);
        fx.show(self);
    }

    /// Something was done: its result shows soon.
    fn hurry(&mut self) {
        self.fast_until = crate::text::now() + FAST_FOR;
    }

    /// `verb` on `t`, as its row and the footer say it from this moment.
    fn begin(&mut self, t: &Target, verb: Verb, fx: &mut dyn Effects) {
        let asked = crate::text::now();
        self.doing.retain(|d| d.target.win != t.win);
        self.doing.push(Doing { target: t.clone(), verb, done: String::new(), pane: None, asked, marked: false });
        self.say_first(format!("{} {}", verb.word().trim_end_matches('…'), name_of(t)), fx);
    }

    /// The rows for the filter and query, and a selection that survives it.
    ///
    /// On open: the oldest agent that needs you (the first in
    /// `agent-jump.sh list` order: its row in the session that queue names,
    /// else any of its rows), else the last agent (⌥W's), else the window
    /// the client is on, else the first row. The selection is a row key,
    /// never a position, so a refresh that changes an agent's state keeps
    /// it. When the selected row goes away (filter typed, tab parked, filter
    /// switched) it goes to another row of the same window, else the nearest
    /// row that survived (the next one in the previous order, else the one
    /// before), else the client's window, else the first row.
    pub fn rebuild(&mut self) {
        let old_keys: Vec<RowKey> =
            if self.rows_tab == self.tab { self.rows.iter().filter_map(Row::key).collect() } else { Vec::new() };
        self.rows = build_rows(&self.data, self.tab, &self.query);
        self.rows_tab = self.tab;
        let keys: Vec<RowKey> = self.rows.iter().filter_map(Row::key).collect();
        // An empty list (a blank snapshot, a search typo) keeps the selection
        // for when the rows come back.
        if keys.is_empty() || self.sel.as_ref().is_some_and(|k| keys.contains(k)) {
            return;
        }
        let row_for = |wid: &str| -> Option<RowKey> {
            let hits: Vec<&RowKey> = keys.iter().filter(|k| k.window() == wid && !wid.is_empty()).collect();
            hits.iter().find(|k| matches!(k, RowKey::Agent(..))).or(hits.first()).map(|k| (*k).clone())
        };
        let cur = self.data.view.cur_win.clone();
        let cur_row = || cur.as_deref().and_then(row_for);
        let first_need = || {
            self.data.view.needs.iter().find_map(|n| {
                // (A stand-in's row is keyed by its child: [`Row::key`].)
                let a = n.target();
                [RowKey::Need(a.window_id.clone()), RowKey::Agent(a.session.clone(), a.window_id.clone())]
                    .into_iter()
                    .find(|k| keys.contains(k))
                    .or_else(|| row_for(&a.window_id))
            })
        };
        let last_row = || self.data.last.as_deref().and_then(row_for);
        let neighbour = |old: &RowKey| -> Option<RowKey> {
            let i = old_keys.iter().position(|k| k == old)?;
            old_keys[i + 1..].iter().chain(old_keys[..i].iter().rev()).find(|k| keys.contains(k)).cloned()
        };
        self.sel = match self.sel.take() {
            None => first_need().or_else(last_row).or_else(cur_row),
            Some(old) => row_for(old.window()).or_else(|| neighbour(&old)).or_else(cur_row),
        }
        .or_else(|| keys.first().cloned());
        self.follow = true;
    }

    /// The selected row.
    pub fn selected(&self) -> Option<&Row> {
        let k = self.sel.as_ref()?;
        self.rows.iter().find(|r| r.key().as_ref() == Some(k))
    }

    pub fn selected_target(&self) -> Option<Target> {
        self.selected().and_then(Row::target)
    }

    /// The need a row shows inline (its reason): a Needs row's own, or an
    /// attention agent's queue entry.
    pub fn reason_of<'a>(&'a self, row: &'a Row) -> Option<&'a Need> {
        match row {
            Row::Need(n) => Some(n),
            Row::Agent(a) => need_of(&self.data.view, a),
            _ => None,
        }
    }

    /// The need an agent's row shows inline, wherever it is listed.
    pub fn reason_of_agent(&self, a: &crate::view::Agent) -> Option<&Need> {
        need_of(&self.data.view, a)
    }

    /// The row is in the frame on screen.
    pub fn on_screen(&self, key: &RowKey) -> bool {
        self.drawn.rows.iter().any(|t| t.key == *key)
    }

    /// The frame just written to the terminal is the one `render` last drew:
    /// an open y/n is now on screen.
    pub fn frame_shown(&mut self) {
        self.prompt_shown = self.confirm.is_some();
    }

    fn ask(&mut self, action: Action, target: Target) {
        self.confirm = Some(Confirm { action, target });
        self.prompt_shown = false;
    }

    /// Run `act` on the row `t`.
    fn act_on(&mut self, act: Act, t: Target, fx: &mut dyn Effects) -> bool {
        match act {
            Act::Go => return self.go(&t, fx),
            Act::Peek => {
                self.preview = !self.preview;
                self.follow = true;
            }
            Act::Pin => {
                self.say_first(format!("{} {}", if t.pinned { "unpinning" } else { "pinning" }, name_of(&t)), fx);
                let r = fx.pin(&t.win, !t.pinned);
                self.hurry();
                self.say(r.unwrap_or_else(|e| e));
            }
            Act::Keep => {
                // (kept.sh may take its 3 s.)
                self.say_first(format!("{} {}", if t.kept { "letting go of" } else { "keeping" }, name_of(&t)), fx);
                let r = fx.keep(&t.win);
                self.hurry();
                self.say(r.unwrap_or_else(|e| e));
            }
            Act::Park if t.parked() => self.say("already parked"),
            Act::Park => self.ask(Action::Park, t),
            Act::Close => self.ask(Action::Close, t),
            Act::Restart => {
                let m = fx.restart_watcher();
                self.say(m);
            }
            Act::Allow | Act::Deny => {
                self.begin(&t, if act == Act::Allow { Verb::Allowing } else { Verb::Denying }, fx);
                let r = fx.answer(&t.win, act == Act::Allow, t.perm.as_deref().unwrap_or_default());
                self.doing.retain(|d| d.target.win != t.win);
                self.hurry();
                self.say(r.unwrap_or_else(|e| e));
            }
            // The diff's popup can only open once this one has closed.
            Act::Diff => match fx.diff(&t.win) {
                Ok(()) => return true,
                Err(e) => self.say(e),
            },
            // tmux opens snooze.sh's menu only once this popup is gone.
            Act::Snooze => match fx.snooze(&t.win, &t.session) {
                Ok(()) => return true,
                Err(e) => self.say(e),
            },
        }
        false
    }

    /// By `d` selectable rows, clamped.
    pub fn move_by(&mut self, d: i64) {
        let keys: Vec<RowKey> = self.rows.iter().filter_map(Row::key).collect();
        if keys.is_empty() {
            return;
        }
        let i = self.sel.as_ref().and_then(|k| keys.iter().position(|x| x == k)).unwrap_or(0) as i64;
        self.sel = Some(keys[(i + d).clamp(0, keys.len() as i64 - 1) as usize].clone());
        self.follow = true;
        self.chose();
    }

    pub fn set_tab(&mut self, tab: Tab) {
        if tab != self.tab {
            self.tab = tab;
            self.top = 0;
            self.rebuild();
            self.chose();
        }
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.msg = text.into();
        self.msg_until = crate::text::now() + MSG_SECS;
    }

    /// Ok closes the menu; a refusal stays, with why.
    fn go(&mut self, t: &Target, fx: &mut dyn Effects) -> bool {
        // The row pressed, before a jump that can take a while; a row this
        // frame does not show (another filter's letter) is named instead.
        self.pressed = Some(t.clone());
        if self.on_screen(&t.key) {
            fx.show(self);
        } else {
            self.say_first(format!("going to {}", name_of(t)), fx);
        }
        let r = fx.go(&t.win, &t.session);
        self.pressed = None;
        match r {
            Ok(()) => true,
            Err(e) => {
                self.say(e);
                false
            }
        }
    }

    /// next / back (`back`): close once it ran, else say why.
    fn jump(&mut self, back: bool, fx: &mut dyn Effects) -> bool {
        self.say_first(if back { "going back…" } else { "going to the next one…" }.into(), fx);
        let r = if back { fx.back() } else { fx.next() };
        match r {
            Ok(()) => true,
            Err(e) => {
                self.say(e);
                false
            }
        }
    }

    /// ⌥W: the last agent of the frame on screen, else close.
    fn last(&mut self, fx: &mut dyn Effects) -> bool {
        match self.drawn.last.clone() {
            Some(t) => self.go(&t, fx),
            None => true,
        }
    }

    /// A letter (or an overflow `;a`): the window holding it in the frame
    /// on screen.
    fn letter(&mut self, c: Letter, fx: &mut dyn Effects) -> bool {
        match self.drawn.letters.get(&c).cloned() {
            Some(t) => self.go(&t, fx),
            None => {
                self.say(format!("nothing on {c}"));
                false
            }
        }
    }

    /// One read's keys → true to close the menu.
    pub fn handle(&mut self, keys: &[Key], fx: &mut dyn Effects) -> bool {
        for &key in keys {
            let asking = self.confirm.is_none();
            if self.act(key, fx) {
                return true;
            }
            if asking && self.confirm.is_some() {
                return false; // a y/n opened: drop the rest of this read
            }
        }
        false
    }

    /// The y of a confirm: act on the window as it is now.
    fn run_confirm(&mut self, c: Confirm, fx: &mut dyn Effects) {
        let t = &c.target;
        // (A row in no list this data has: nothing to follow.)
        let listed = self.data.find(&t.win, &t.session).is_some();
        self.begin(t, if c.action == Action::Park { Verb::Parking } else { Verb::Closing }, fx);
        let r = match c.action {
            Action::Park => fx.park(&t.win, &t.session),
            Action::Close => fx.close(&t.win, &t.session),
        };
        match &r {
            Ok(s) if listed => {
                if let Some(d) = self.doing.iter_mut().find(|d| d.target.win == t.win) {
                    d.done.clone_from(&s.done);
                    d.pane.clone_from(&s.pane);
                }
            }
            _ => self.doing.retain(|d| d.target.win != t.win),
        }
        self.hurry();
        match r {
            Ok(s) => {
                // Parking or closing the client's own window moves the client.
                self.acted_on.push(t.win.clone());
                self.say(s.ing)
            }
            Err(e) if e == TAB_MOVED => {
                let k = if c.action == Action::Park { "s" } else { "x" };
                self.say(format!("{TAB_MOVED} · press ␣ {k} again"));
            }
            Err(e) => self.say(e),
        }
    }

    /// The selection, unless the row last seen selected went away under the
    /// key: then refuse, and None.
    fn moved_selection(&mut self) -> Option<Target> {
        let t = self.selected_target()?;
        let gone = self.drawn_sel.as_ref().is_some_and(|d| !self.rows.iter().any(|r| r.key().as_ref() == Some(&d.key)));
        if gone {
            self.say(format!("{TAB_MOVED} · pick it again"));
            self.follow = true;
            return None;
        }
        Some(t)
    }

    /// The selection, if a key may act on it: a row the user can see and
    /// last saw selected. Else refuse (the row went away under the key) or
    /// scroll it back into view, and None.
    fn checked_selection(&mut self) -> Option<Target> {
        let t = self.moved_selection()?;
        if !self.on_screen(&t.key) {
            self.follow = true;
            return None;
        }
        Some(t)
    }

    /// ⏎: go to the selected row; the fold row opens the Parked filter.
    /// `seen`: the row must also be in the frame on screen (the list's ⏎).
    fn enter(&mut self, fx: &mut dyn Effects, seen: bool) -> bool {
        if self.sel == Some(RowKey::Fold) {
            self.set_tab(Tab::Parked);
            return false;
        }
        let t = if seen { self.checked_selection() } else { self.moved_selection() };
        match t {
            Some(t) => self.go(&t, fx),
            None => false,
        }
    }

    // KEY HELP: the menu's keys (here and in the key handlers below) are
    // listed in keys.tsv's "Agent menu" section, which the prefix ? popup
    // shows. Change a key here and you change its row there too; no test
    // checks this section.

    /// Keys while the search has them.
    fn search_key(&mut self, key: Key, fx: &mut dyn Effects) -> bool {
        match key {
            Key::Esc => {
                self.searching = false;
                self.query.clear();
            }
            Key::CtrlC => return true,
            // Refused as in the list when a refresh moved the selection away
            // from what was drawn (2026-10-22): every edit below re-takes it
            // (chose). Not the on-screen half: a typed-ahead `/query⏎` lands
            // on a match no frame has drawn yet, and goes to it.
            Key::Enter => return self.enter(fx, false),
            Key::Backspace if self.query.is_empty() => self.searching = false,
            Key::Backspace => {
                self.query.pop();
            }
            Key::CtrlU => self.query.clear(),
            Key::Char(c) => self.query.push(c),
            Key::Up | Key::CtrlP => self.move_by(-1),
            Key::Down | Key::CtrlN => self.move_by(1),
            Key::PgUp => self.move_by(-(self.page as i64)),
            Key::PgDn => self.move_by(self.page as i64),
            Key::Home => self.move_by(i64::MIN / 2),
            Key::End => self.move_by(i64::MAX / 2),
            Key::Tab => self.set_tab(self.tab.step(1)),
            Key::BackTab => self.set_tab(self.tab.step(-1)),
            Key::AltS => return self.jump(false, fx),
            Key::AltX => return self.jump(true, fx),
            _ => return false,
        }
        self.rebuild();
        self.chose();
        false
    }

    /// The key after Space: run that action on the strip's row, or cancel.
    fn strip_key(&mut self, key: Key, t: Target, fx: &mut dyn Effects) -> bool {
        let act = match key {
            Key::Enter => Some(Act::Go),
            Key::Char(c) => strip(&t).into_iter().find(|(k, _, _)| *k == c.to_ascii_lowercase()).map(|(_, a, _)| a),
            _ => None, // Esc, and anything else: cancelled
        };
        match act {
            Some(a) => self.act_on(a, t, fx),
            None => false,
        }
    }

    /// One key → true to close the menu.
    pub fn act(&mut self, key: Key, fx: &mut dyn Effects) -> bool {
        if let Key::Mouse(m) = key {
            return self.mouse(m, fx);
        }
        if key == Key::AltW {
            self.overflow = false; // a pending `;` is spent either way
            return self.last(fx); // the key that opened the menu: the last agent, or close
        }
        if self.confirm.is_some() {
            let yes = matches!(key, Key::Char('y' | 'Y'));
            if yes && !self.prompt_shown {
                return false; // the question was never on screen: neither yes nor no
            }
            let c = self.confirm.take().expect("checked");
            if yes {
                self.run_confirm(c, fx);
            }
            return false;
        }
        if let Some(t) = self.actions.take() {
            return self.strip_key(key, t, fx);
        }
        if self.searching {
            return self.search_key(key, fx);
        }
        if std::mem::take(&mut self.overflow) {
            // `;` then a letter (capitals too): that overflow key. Anything
            // else (Esc, a digit, a second `;`) only cancels the `;`.
            return match key {
                Key::Char(c) => letter_key(c).is_some_and(|l| self.letter(Letter::Overflow(l), fx)),
                _ => false,
            };
        }
        match key {
            Key::Char(OVERFLOW_PREFIX) => self.overflow = true,
            // (On the fold row Space does nothing: it falls through below.)
            Key::Char(' ') if self.sel != Some(RowKey::Fold) => self.actions = self.checked_selection(),
            Key::Char('/') => {
                self.searching = true;
                self.query.clear();
            }
            Key::Char(c) => {
                if let Some(l) = letter_key(c) {
                    return self.letter(Letter::Single(l), fx);
                }
            }
            Key::Enter => return self.enter(fx, true),
            Key::Esc | Key::CtrlC => return true,
            Key::Down | Key::CtrlN => self.move_by(1),
            Key::Up | Key::CtrlP => self.move_by(-1),
            Key::PgDn => self.move_by(self.page as i64),
            Key::PgUp => self.move_by(-(self.page as i64)),
            Key::Home => self.move_by(i64::MIN / 2),
            Key::End => self.move_by(i64::MAX / 2),
            Key::Tab => self.set_tab(self.tab.step(1)),
            Key::BackTab => self.set_tab(self.tab.step(-1)),
            Key::AltS => return self.jump(false, fx),
            Key::AltX => return self.jump(true, fx),
            _ => {}
        }
        false
    }

    /// The click map of the frame on screen at (col, row).
    pub fn hit(&self, col: u16, row: u16) -> Option<&Hit> {
        self.clicks.iter().find(|(r, _)| col >= r.x && col < r.right() && row >= r.y && row < r.bottom()).map(|(_, h)| h)
    }

    /// A mouse report. A click is a key like any other: it cancels a y/n
    /// or the actions strip (and only that). The wheel only scrolls.
    fn mouse(&mut self, m: Mouse, fx: &mut dyn Effects) -> bool {
        if let Some(d) = m.wheel() {
            self.overflow = false; // scrolling drops a pending `;`
            if self.confirm.is_none() {
                self.scroll(d);
            }
            return false;
        }
        if !m.is_click() {
            return false;
        }
        if self.confirm.take().is_some() || self.actions.take().is_some() || std::mem::take(&mut self.overflow) {
            return false;
        }
        let Some(hit) = self.hit(m.col, m.row).cloned() else { return false };
        match hit {
            Hit::Close => return true,
            Hit::Filter => self.set_tab(self.tab.step(1)),
            Hit::Fold => self.set_tab(Tab::Parked),
            Hit::Row(t) => {
                // Click the selected row (or double-click) to go.
                if self.sel.as_ref() == Some(&t.key) {
                    return self.go(&t, fx);
                }
                self.sel = Some(t.key);
                self.follow = true;
                self.chose();
            }
        }
        false
    }

    /// The wheel: move the list; the renderer then pulls the selection
    /// into the rows left on screen.
    fn scroll(&mut self, d: i32) {
        self.follow = false;
        self.top = if d < 0 { self.top.saturating_sub(WHEEL_ROWS) } else { self.top + WHEEL_ROWS };
    }

    /// The capture the preview strip wants now (none while it is off).
    pub fn peek_want(&self) -> Option<PeekWant> {
        if !self.preview || self.preview_rows == 0 {
            return None;
        }
        self.selected_target().map(|t| PeekWant { target: t, n: self.preview_rows })
    }

    /// A capture landed.
    pub fn peek_result(&mut self, win: String, session: String, data: PeekData) {
        self.peeks.insert((win, session), data);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::rows::tests::{data, data_of, fixture, stored, with_states};
    use super::super::rows::Tab;
    use super::*;
    use Key::*;

    /// Records every effect; `go_err` / `close_err` make them fail.
    #[derive(Default)]
    pub struct Rec {
        pub calls: Vec<String>,
        /// Each frame put on screen first: the footer, the pressed row's
        /// window, and how many calls had been made by then.
        pub shown: Vec<(String, Option<String>, usize)>,
        pub go_err: Option<String>,
        pub close_err: Option<String>,
        /// The pane a close says it closes.
        pub pane: Option<String>,
    }

    impl Effects for Rec {
        fn go(&mut self, win: &str, session: &str) -> Result<(), String> {
            self.calls.push(format!("go {win} {session}"));
            self.go_err.clone().map_or(Ok(()), Err)
        }
        fn next(&mut self) -> Result<(), String> {
            self.calls.push("next".into());
            Ok(())
        }
        fn back(&mut self) -> Result<(), String> {
            self.calls.push("back".into());
            Ok(())
        }
        fn show(&mut self, m: &mut Menu) {
            self.shown.push((m.msg.clone(), m.pressed.as_ref().map(|t| t.win.clone()), self.calls.len()));
        }
        fn park(&mut self, win: &str, session: &str) -> Result<Started, String> {
            self.calls.push(format!("park {win} {session}"));
            Ok(Started { ing: format!("parking {win}…"), done: format!("parked {win}"), pane: None })
        }
        fn close(&mut self, win: &str, session: &str) -> Result<Started, String> {
            self.calls.push(format!("close {win} {session}"));
            self.close_err.clone().map_or_else(|| Ok(Started { ing: format!("closing {win}…"), done: format!("closed {win}"), pane: self.pane.clone() }), Err)
        }
        fn restart_watcher(&mut self) -> String {
            self.calls.push("watcher".into());
            "restarting the watcher…".into()
        }
        fn pin(&mut self, win: &str, pin: bool) -> Result<String, String> {
            self.calls.push(format!("{} {win}", if pin { "pin" } else { "unpin" }));
            Ok(format!("{} {win}", if pin { "pinned" } else { "unpinned" }))
        }
        fn keep(&mut self, win: &str) -> Result<String, String> {
            self.calls.push(format!("keep {win}"));
            Ok(format!("kept {win}"))
        }
        fn answer(&mut self, win: &str, allow: bool, prompt: &str) -> Result<String, String> {
            self.calls.push(format!("{} {win} [{prompt}]", if allow { "allow" } else { "deny" }));
            Ok(format!("{} {win}", if allow { "allowed" } else { "denied" }))
        }
        fn diff(&mut self, win: &str) -> Result<(), String> {
            self.calls.push(format!("diff {win}"));
            self.go_err.clone().map_or(Ok(()), Err)
        }
        fn snooze(&mut self, win: &str, session: &str) -> Result<(), String> {
            self.calls.push(format!("snooze {win} {session}"));
            self.go_err.clone().map_or(Ok(()), Err)
        }
    }

    fn keys(s: &str) -> Vec<Key> {
        s.chars().map(Char).collect()
    }

    /// Mark every row as drawn (as a tall-enough frame would).
    pub fn draw_all(m: &mut Menu) {
        let targets = m.rows.iter().filter_map(Row::target).collect();
        m.drawn = Drawn::of(&m.data, targets);
        m.drawn_sel = m.selected_target();
    }

    fn menu_of(d: Data) -> Menu {
        let mut m = Menu::new(d, Tab::All);
        draw_all(&mut m);
        m
    }

    fn menu() -> Menu {
        menu_of(data())
    }

    fn ak(s: &str, w: &str) -> RowKey {
        RowKey::Agent(s.into(), w.into())
    }

    fn row_keys(m: &Menu) -> Vec<RowKey> {
        m.rows.iter().filter_map(Row::key).collect()
    }

    /// The fixture with the global MRU pair set.
    fn with_mru(cur: &str, prev: &str) -> Data {
        let mut snap = fixture();
        for w in &mut snap.windows {
            w.mru_cur = cur.into();
            w.mru_prev = prev.into();
        }
        data_of(&snap)
    }

    #[test]
    fn opens_on_all() {
        assert_eq!(crate::menu::parse_args(&[]).unwrap().tab, Tab::All);
        let m = menu();
        assert_eq!(m.tab, Tab::All);
        assert!(!m.preview && !m.searching && m.actions.is_none());
    }

    /// The oldest need (the first in needs order: @6 failed), else the last
    /// agent, else the client's window, else the first row.
    #[test]
    fn initial_cursor() {
        assert_eq!(menu().sel, Some(ak("work", "@6")));
        let calm = |cur: &str, prev: &str| {
            let mut snap = with_states(&[("@6", "idle"), ("@1", "idle")]);
            for w in &mut snap.windows {
                w.mru_cur = cur.into();
                w.mru_prev = prev.into();
            }
            data_of(&snap)
        };
        assert!(calm("", "").view.needs.is_empty());
        // No needs: the last agent (prev, since cur is the client's @2).
        assert_eq!(Menu::new(calm("@2", "@7"), Tab::All).sel, Some(ak("work", "@7")));
        // A linked last agent: its first row in display order.
        assert_eq!(Menu::new(calm("@3", ""), Tab::All).sel, Some(ak("main", "@3")));
        // No last agent: the client's window.
        assert_eq!(Menu::new(calm("", ""), Tab::All).sel, Some(ak("main", "@2")));
        // Not even that: the first row.
        let mut d = calm("", "");
        d.view.cur_win = Some("@99".into());
        let m = Menu::new(d, Tab::All);
        assert_eq!(m.sel, Some(ak("Alpha", "@8")));
        // A need outranks the last agent.
        assert_eq!(Menu::new(with_mru("@2", "@7"), Tab::All).sel, Some(ak("work", "@6")));
        // On the Needs filter: its own row.
        assert_eq!(Menu::new(data(), Tab::Needs).sel, Some(RowKey::Need("@6".into())));
    }

    /// The point of the fixed order: a state change never moves a row or
    /// the selection.
    #[test]
    fn state_flip_keeps_rows_and_selection() {
        let mut m = menu();
        let before = row_keys(&m);
        m.sel = Some(ak("main", "@2"));
        m.set_data(data_of(&with_states(&[("@2", "needs-input")])));
        assert_eq!(row_keys(&m), before);
        assert_eq!(m.sel, Some(ak("main", "@2")));
        let a = m.selected().and_then(Row::agent).unwrap();
        assert_eq!((a.glyph, a.color), ("◉", Some("yellow")));
        assert_eq!(m.reason_of(m.selected().unwrap()).map(|n| n.reason_word.as_str()), Some("waiting on you"));
        // Letters don't move either.
        assert_eq!(m.data.letter("@2"), data().letter("@2"));
        m.set_data(data_of(&with_states(&[("@2", "idle"), ("@6", "running")])));
        assert_eq!(row_keys(&m), before);
        assert_eq!(m.sel, Some(ak("main", "@2")));
    }

    /// The selected agent goes away: the nearest surviving row; a key typed
    /// against the frame that still showed it is refused, not retargeted.
    #[test]
    fn selection_leaving_the_list() {
        let mut fx = Rec::default();
        let mut m = menu();
        assert_eq!(m.sel, Some(ak("work", "@6")));
        let mut snap = fixture();
        snap.windows.retain(|w| w.id != "@6");
        m.set_data(data_of(&snap));
        assert_eq!(m.sel, Some(ak("work", "@7"))); // the next row, not the client's @2
        for k in [Enter, Char(' ')] {
            assert!(!m.handle(&[k], &mut fx), "{k:?}");
            assert_eq!(m.msg, "that tab moved · pick it again", "{k:?}");
        }
        assert!(fx.calls.is_empty() && m.actions.is_none());
        draw_all(&mut m);
        assert!(m.handle(&[Enter], &mut fx));
        assert_eq!(fx.calls, ["go @7 work"]);
        // A move is a choice: ↑ then ⏎ before any redraw acts on the new row.
        let mut fx = Rec::default();
        let mut m = menu();
        m.set_data(data_of(&snap));
        assert!(m.handle(&[Up, Enter], &mut fx));
        assert_eq!(fx.calls, ["go @4 main"]);
        // The same in the search: ⏎ typed against the frame that showed @6
        // is refused once a refresh moved the selection to @7.
        let mut fx = Rec::default();
        let mut m = menu();
        m.handle(&keys("/"), &mut fx);
        assert!(m.searching && m.sel == Some(ak("work", "@6")));
        m.set_data(data_of(&snap));
        assert_eq!(m.sel, Some(ak("work", "@7")));
        assert!(!m.handle(&[Enter], &mut fx));
        assert_eq!(m.msg, "that tab moved · pick it again");
        assert!(fx.calls.is_empty());
    }

    /// A letter goes at once, to the window holding it in the frame on screen.
    #[test]
    fn letters_go_at_once() {
        let mut fx = Rec::default();
        // Alpha:@8 a, main:@1 s, @2 d, @3 f, @4 g, work:@6 h, @7 j; then
        // the shells: main's @5 k.
        assert!(menu().handle(&[Char('d')], &mut fx));
        assert!(menu().handle(&[Char('J')], &mut fx)); // capitals too
        assert!(menu().handle(&[Char('f')], &mut fx)); // linked: its first row on screen (main)
        assert_eq!(fx.calls, ["go @2 main", "go @7 work", "go @3 main"]);
        // A shell's letter (one pool with the agents): the shell, though
        // the menu lists no row for it.
        assert!(menu().handle(&[Char('k')], &mut fx));
        assert_eq!(fx.calls[3], "go @5 main");
        // j and k are letters now, not movement.
        let mut m = menu();
        assert!(!m.handle(&[Char('l')], &mut fx)); // nobody holds l
        assert_eq!(m.msg, "nothing on l");
        assert_eq!(m.sel, Some(ak("work", "@6")));
        // Digits do nothing.
        assert!(!m.handle(&keys("123"), &mut fx));
        assert_eq!(fx.calls.len(), 4);
        // Off screen (another filter): still the agent's.
        let mut m = Menu::new(data(), Tab::Parked);
        draw_all(&mut m);
        assert!(m.handle(&[Char('a')], &mut fx));
        assert_eq!(fx.calls[4], "go @8 Alpha");
    }

    /// `;` then a letter: the overflow key `;a`. Esc, a digit or a second
    /// `;` after the `;` cancels only the `;` (the menu stays, nothing goes).
    #[test]
    fn overflow_keys_go_after_a_semicolon() {
        let mut fx = Rec::default();
        let overflowed = || {
            let mut d = data();
            d.letters.insert("@7".into(), Letter::Overflow('a')); // work's @7: `;a`, not j
            let mut m = Menu::new(d, Tab::All);
            draw_all(&mut m);
            m
        };
        assert!(overflowed().handle(&[Char(';'), Char('a')], &mut fx));
        assert!(overflowed().handle(&[Char(';'), Char('A')], &mut fx)); // capitals too
        assert_eq!(fx.calls, ["go @7 work", "go @7 work"]);
        // A plain `a` is still Alpha's single.
        assert!(overflowed().handle(&[Char('a')], &mut fx));
        assert_eq!(fx.calls[2], "go @8 Alpha");
        // Nobody on ;s: says so, stays.
        let mut m = overflowed();
        assert!(!m.handle(&[Char(';'), Char('s')], &mut fx));
        assert_eq!(m.msg, "nothing on ;s");
        // Cancelled by Esc / a digit / another `;`: the next letter is a single again.
        for cancel in [Key::Esc, Char('1'), Char(';')] {
            let mut m = overflowed();
            assert!(!m.handle(&[Char(';'), cancel], &mut fx), "{cancel:?}");
            assert!(!m.overflow, "{cancel:?}");
            assert!(m.handle(&[Char('d')], &mut fx));
        }
        assert_eq!(fx.calls[3..], ["go @2 main", "go @2 main", "go @2 main"]);
        // While searching, `;` is just text.
        let mut m = overflowed();
        m.handle(&[Char('/'), Char(';')], &mut fx);
        assert!(m.searching && !m.overflow && m.query == ";");
    }

    /// ⌥W after `;` spends the `;`: when its go fails (the menu stays, the
    /// footer saying why), the next `a` is Alpha's single, not `;a`.
    #[test]
    fn alt_w_clears_a_pending_semicolon() {
        let mut d = data();
        d.letters.insert("@7".into(), Letter::Overflow('a'));
        d.last = Some("@2".into());
        let mut m = Menu::new(d, Tab::All);
        draw_all(&mut m);
        let mut fx = Rec { go_err: Some("gone".into()), ..Rec::default() };
        assert!(!m.handle(&[Char(';'), Key::AltW], &mut fx), "the go failed: the menu stays");
        assert_eq!(fx.calls, ["go @2 main"]);
        assert!(!m.overflow, "⌥W spent the `;`");
        assert_eq!(m.msg, "gone");
        fx.go_err = None;
        assert!(m.handle(&[Char('a')], &mut fx));
        assert_eq!(fx.calls[1], "go @8 Alpha");
        // A wheel notch drops a pending `;` too.
        m.overflow = true;
        m.act(Key::Mouse(crate::menu::keys::Mouse { button: 64, col: 5, row: 5, press: true }), &mut fx);
        assert!(!m.overflow);
    }

    /// The drawn-frame rule: a letter freed and handed to a newcomer between
    /// frames still means the window that held it when the frame was drawn;
    /// a letter that appeared since the draw does nothing until drawn.
    #[test]
    fn letters_resolve_against_the_drawn_frame() {
        let mut fx = Rec::default();
        let base = stored(fixture());
        let mut m = menu_of(data_of(&base));
        assert_eq!(m.drawn.letters[&'a'.into()].win, "@8");
        let mut snap = base.clone();
        snap.windows.retain(|w| w.id != "@8"); // @8 closes...
        snap.windows.push(crate::tmux::Window::parse(&crate::tmux::tests::row("work", 9, "@30",
            &[("state", "running")])).unwrap()); // ...and a newcomer takes a
        m.set_data(data_of(&snap));
        assert_eq!(m.data.letter("@30"), Some('a'.into()));
        assert!(m.handle(&[Char('a')], &mut fx));
        assert_eq!(fx.calls, ["go @8 Alpha"]); // the old window (gone: the real go refuses), never @30
        draw_all(&mut m);
        assert!(m.handle(&[Char('a')], &mut fx));
        assert_eq!(fx.calls[1], "go @30 work");
        // A failed go stays open and says why.
        fx.go_err = Some("that window is gone".into());
        assert!(!m.handle(&[Char('a')], &mut fx));
        assert_eq!(m.msg, "that window is gone");
    }

    /// ⌥W goes to the last agent; with none it closes; in every mode.
    #[test]
    fn option_w_is_last_agent() {
        let mut fx = Rec::default();
        let mut m = menu_of(with_mru("@2", "@7"));
        assert!(m.act(AltW, &mut fx));
        assert_eq!(fx.calls, ["go @7 work"]);
        let mut m = menu_of(with_mru("@6", "@7")); // cur is another agent: cur
        assert!(m.handle(&[Char('/'), Char('x'), AltW], &mut fx)); // from the search too
        assert_eq!(fx.calls[1], "go @6 work");
        let mut m = menu_of(with_mru("@6", ""));
        m.handle(&[Char(' '), Char('x')], &mut fx); // from a y/n too
        assert!(m.confirm.is_some());
        assert!(m.act(AltW, &mut fx));
        assert_eq!(fx.calls[2], "go @6 work");
        // None: closes, runs nothing.
        let mut fx = Rec::default();
        assert!(menu().act(AltW, &mut fx));
        assert!(menu_of(with_mru("@2", "@10")).act(AltW, &mut fx)); // parked: not an agent here
        assert!(fx.calls.is_empty());
        // A refused go stays open.
        fx.go_err = Some("nope".into());
        assert!(!menu_of(with_mru("@7", "")).act(AltW, &mut fx));
    }

    #[test]
    fn search_mode() {
        let mut fx = Rec::default();
        let mut m = menu();
        // Letters type in the search; the selection follows the filter.
        assert!(!m.handle(&keys("/kua"), &mut fx));
        assert!(m.searching && m.query == "kua" && fx.calls.is_empty());
        assert_eq!(m.sel, Some(ak("main", "@1")));
        // ⏎ goes to the selected match.
        assert!(m.act(Enter, &mut fx));
        assert_eq!(fx.calls, ["go @1 main"]);
        // Even typed ahead in one read against a frame that never drew the
        // match (scrolled to @6): the search's ⏎ needs no on-screen row.
        let mut fx = Rec::default();
        let mut m = menu();
        m.drawn.rows.retain(|t| t.key == ak("work", "@6"));
        let mut typed = keys("/kua");
        typed.push(Enter);
        assert!(m.handle(&typed, &mut fx), "{:?}", m.msg);
        assert_eq!(fx.calls, ["go @1 main"]);
        // Esc leaves and clears; a second Esc closes.
        let mut m = menu();
        m.handle(&keys("/kua"), &mut fx);
        assert!(!m.act(Esc, &mut fx));
        assert!(!m.searching && m.query.is_empty());
        assert_eq!(row_keys(&m), row_keys(&menu()));
        assert!(m.act(Esc, &mut fx));
        // Backspace edits; on an empty query it leaves the search.
        let mut m = menu();
        m.handle(&keys("/ab"), &mut fx);
        m.handle(&[Backspace, Backspace], &mut fx);
        assert!(m.searching && m.query.is_empty());
        m.act(Backspace, &mut fx);
        assert!(!m.searching);
        // Every printable types (space, digits, x, s, p); C-u clears; ↑↓ move.
        let mut m = menu();
        m.handle(&keys("/x s p1"), &mut fx);
        assert_eq!(m.query, "x s p1");
        m.act(CtrlU, &mut fx);
        assert!(m.query.is_empty() && m.searching && m.confirm.is_none());
        let before = m.sel.clone();
        m.act(Down, &mut fx);
        assert_ne!(m.sel, before);
        // ⏎ with no match does nothing.
        m.handle(&keys("zzz"), &mut fx);
        assert!(!m.act(Enter, &mut fx));
        assert_eq!(fx.calls.len(), 1);
        // C-c closes from the search.
        assert!(m.act(CtrlC, &mut fx));
    }

    /// Space opens the actions strip for the selected row; the next key runs
    /// one; Esc (or anything else) cancels.
    #[test]
    fn actions_strip() {
        let mut fx = Rec::default();
        let mut m = menu();
        m.act(Char(' '), &mut fx);
        assert_eq!(m.actions.as_ref().map(|t| t.win.as_str()), Some("@6"));
        assert!(!m.act(Char('v'), &mut fx)); // v: the preview strip
        assert!(m.preview && m.actions.is_none());
        m.handle(&keys(" v"), &mut fx);
        assert!(!m.preview);
        // Esc cancels (and does not close); a letter after Space is not a jump.
        m.act(Char(' '), &mut fx);
        assert!(!m.act(Esc, &mut fx));
        assert!(m.actions.is_none());
        m.act(Char(' '), &mut fx);
        assert!(!m.act(Char('a'), &mut fx));
        assert!(m.actions.is_none() && fx.calls.is_empty());
        // s / x open their y/n; y (once drawn) runs it.
        m.handle(&keys(" s"), &mut fx);
        assert_eq!(m.confirm.as_ref().map(|c| c.verb()), Some("park"));
        m.frame_shown();
        m.act(Char('y'), &mut fx);
        assert_eq!(fx.calls, ["park @6 work"]);
        m.handle(&keys(" x"), &mut fx);
        assert_eq!(m.confirm.as_ref().map(|c| c.verb()), Some("close"));
        m.act(Char('n'), &mut fx); // anything but y cancels
        assert!(m.confirm.is_none() && fx.calls.len() == 1);
        // r restarts the watcher; ⏎ goes.
        m.handle(&keys(" r"), &mut fx);
        assert_eq!((fx.calls[1].as_str(), m.msg.as_str()), ("watcher", "restarting the watcher…"));
        m.act(Char(' '), &mut fx);
        assert!(m.act(Enter, &mut fx));
        assert_eq!(fx.calls[2], "go @6 work");
        // A parked row: x discards, s is not offered.
        let mut m = Menu::new(data(), Tab::Parked);
        draw_all(&mut m);
        m.handle(&keys(" s"), &mut fx);
        assert!(m.confirm.is_none());
        m.handle(&keys(" x"), &mut fx);
        assert_eq!(m.confirm.as_ref().map(|c| c.verb()), Some("discard"));
    }

    /// Space k is offered only where kept.sh would keep (an agent, no
    /// delegated child, no home, nothing pending; never a parked row), and
    /// always where the row is kept (to let it go).
    #[test]
    fn space_k_only_where_kept_sh_keeps() {
        let m = menu();
        let t = m.selected_target().unwrap();
        let ks = |t: &Target| strip(t).iter().find(|(k, _, _)| *k == 'k').map(|x| x.2);
        assert_eq!(ks(&t), Some("keep"));
        for (name, f) in [("shell or child", (|t: &mut Target| t.keepable = false) as fn(&mut Target)),
            ("home", |t: &mut Target| t.home = true), ("pending", |t: &mut Target| t.pending = true),
            ("parked", |t: &mut Target| t.session = crate::tmux::HOLD.into())] {
            let mut u = t.clone();
            f(&mut u);
            assert_eq!(ks(&u), None, "{name}");
        }
        let mut u = t.clone();
        (u.keepable, u.kept) = (false, true);
        assert_eq!(ks(&u), Some("unkeep"));
        // Target::of: a shell and a delegated child are not keepable.
        let w = |opts: &[(&str, &str)]| crate::tmux::Window::parse(&crate::tmux::tests::row("main", 2, "@2", opts)).unwrap();
        let of = |w: &crate::tmux::Window| Target::of(t.key.clone(), &crate::view::Agent::from_window(w, false, None, 0.0));
        assert!(of(&w(&[("state", "idle")])).keepable);
        assert!(!of(&w(&[])).keepable);
        assert!(!of(&w(&[("state", "idle"), ("child", "@9")])).keepable);
    }

    /// Space p pins the selected agent at once (no y/n), or unpins it when
    /// its row showed it pinned; the footer says which. A parked row is
    /// offered no pin.
    #[test]
    fn space_p_pins_and_unpins() {
        let mut fx = Rec::default();
        let mut m = menu();
        let t = m.selected_target().unwrap();
        assert_eq!(strip(&t).iter().map(|(k, _, w)| format!("{k} {w}")).collect::<Vec<_>>(),
            ["p pin", "k keep", "s park", "z snooze", "x close", "d diff", "v preview", "r restart watcher"]);
        assert!(!m.handle(&keys(" p"), &mut fx));
        assert_eq!((fx.calls.as_slice(), m.msg.as_str(), m.confirm.is_none()), (&["pin @6".to_string()][..], "pinned @6", true));
        // The same window, pinned in tmux: p unpins.
        let mut snap = fixture();
        for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
            w.pinned = Some(1_792_000_000);
        }
        let mut m = menu_of(data_of(&snap));
        let t = m.selected_target().unwrap();
        assert!(t.pinned);
        assert_eq!(strip(&t)[0].2, "unpin");
        m.handle(&keys(" p"), &mut fx);
        assert_eq!(fx.calls.last().map(String::as_str), Some("unpin @6"));
        // Parked: no p (and p does nothing there).
        let mut m = Menu::new(data(), Tab::Parked);
        draw_all(&mut m);
        let t = m.selected_target().unwrap();
        assert!(!strip(&t).iter().any(|(k, _, _)| *k == 'p'));
        let n = fx.calls.len();
        m.handle(&keys(" p"), &mut fx);
        assert_eq!(fx.calls.len(), n);
    }

    /// A pending space's claude (a window of the hidden `pending` session
    /// building space N) is in no space yet, so `Actions::park` would only
    /// refuse it: its strip offers no s (and s does nothing there), but
    /// still x close. `@spaces` on (its own group) or off (`-- pending`).
    #[test]
    fn a_pending_space_is_not_offered_park() {
        let mut snap = fixture();
        let set = [("state", "idle"), ("summary", "Rust CLI fizz"), ("pending_space", "2"), ("pending_request", "make fizz"),
            ("pending_color", "#f5c2e7"), ("space_hidden", "1")];
        snap.windows.push(crate::tmux::Window::parse(&crate::tmux::tests::row("pending", 1, "@40", &set)).unwrap());
        for spaces in [true, false] {
            if !spaces {
                snap.clients[0].spaces = String::new();
            }
            let mut fx = Rec::default();
            let mut m = menu_of(data_of(&snap));
            m.sel = Some(ak("pending", "@40"));
            draw_all(&mut m);
            let t = m.selected_target().unwrap_or_else(|| panic!("{spaces}: no pending row"));
            assert!(t.pending && t.win == "@40", "{spaces}: {t:?}");
            assert_eq!(strip(&t).iter().map(|(k, _, w)| format!("{k} {w}")).collect::<Vec<_>>(),
                ["p pin", "x close", "d diff", "v preview", "r restart watcher"], "{spaces}");
            m.handle(&keys(" s"), &mut fx);
            assert!(m.confirm.is_none() && fx.calls.is_empty(), "{spaces}: {:?}", fx.calls);
            m.handle(&keys(" x"), &mut fx);
            assert_eq!(m.confirm.as_ref().map(|c| c.verb()), Some("close"), "{spaces}");
            // Any other agent row still offers it.
            let other = menu_of(data_of(&snap)).selected_target().unwrap();
            assert!(!other.pending && strip(&other).iter().any(|(k, _, _)| *k == 's'), "{spaces}: {other:?}");
        }
    }

    /// A space's home running an agent is never offered s park, nor x close
    /// while its agent is the home shell pane (no split); with a split, x
    /// stays (Actions::close refuses only the home pane itself).
    #[test]
    fn a_home_is_not_offered_park_or_close() {
        let keys_of = |t: &Target| strip(t).iter().map(|(k, _, _)| *k).collect::<String>();
        for (panes, want) in [(1, "pdvr"), (2, "pxdvr")] {
            let mut snap = fixture();
            for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
                (w.home, w.panes) = (true, panes); // work:1, failed
            }
            let t = data_of(&snap).first_row("@6").expect("its row");
            assert!(t.home, "{t:?}");
            assert_eq!(keys_of(&t), want, "{panes} panes");
        }
    }

    /// Space d hands the selected row's window to the diff popup and closes
    /// the menu (that popup can only open once this one is gone); a refusal
    /// stays, with why. Offered on a parked row too; a bare d is a letter.
    #[test]
    fn space_d_shows_the_diff() {
        let mut fx = Rec::default();
        let mut m = menu();
        assert!(m.handle(&keys(" d"), &mut fx));
        assert_eq!(fx.calls, ["diff @6"]);
        let mut m = menu();
        assert!(m.handle(&keys(" D"), &mut fx)); // the strip takes either case
        assert_eq!(fx.calls.len(), 2);
        fx.go_err = Some("d: no uncommitted changes".into());
        let mut m = menu();
        assert!(!m.handle(&keys(" d"), &mut fx));
        assert_eq!((m.msg.as_str(), m.actions.is_none()), ("d: no uncommitted changes", true));
        let mut m = Menu::new(data(), Tab::Parked);
        draw_all(&mut m);
        let t = m.selected_target().unwrap();
        assert!(strip(&t).iter().any(|(k, a, w)| (*k, *a, *w) == ('d', Act::Diff, "diff")));
        m.handle(&keys(" d"), &mut fx);
        assert_eq!(fx.calls.last().map(String::as_str), Some(format!("diff {}", t.win).as_str()));
        // Esc after Space: nothing.
        let n = fx.calls.len();
        let mut m = menu();
        m.act(Char(' '), &mut fx);
        m.act(Esc, &mut fx);
        assert_eq!(fx.calls.len(), n);
    }

    /// Space y / Space n answer a Claude or Codex agent's permission prompt at once
    /// (the capture is the check, no y/n of the menu's own), listed first in
    /// the strip; a row without one (an asking, an OpenCode, a failed agent) is
    /// offered neither, and y / n there cancel like any other key.
    #[test]
    fn space_y_n_answer_a_permission_prompt() {
        let perm = |kind: &str, dk: &str| {
            let mut snap = fixture();
            for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
                (w.kind, w.detail_kind) = (kind.into(), dk.into());
                (w.detail, w.since_t) = ("Bash ls".into(), Some(500));
            }
            // (The prompt is up: the library's `dialog`, what allow / deny read.)
            crate::status::set_raw(&mut snap.windows, "@6", &[("@agent_state", "needs-input"), ("@agent_kind", kind),
                ("@agent_detail_kind", dk), ("@agent_detail", "Bash ls"), ("@agent_since", "500 needs-input")], crate::status::now());
            let mut m = menu_of(data_of(&snap));
            m.sel = Some(ak("work", "@6"));
            draw_all(&mut m);
            m
        };
        let mut fx = Rec::default();
        let mut m = perm("claude", "perm");
        let t = m.selected_target().unwrap();
        // The row names the prompt it showed: answer() refuses another one.
        assert_eq!(t.perm.as_deref(), Some("500 Bash ls"));
        assert_eq!(strip(&t).iter().map(|(k, _, w)| format!("{k} {w}")).take(3).collect::<Vec<_>>(),
            ["y allow", "n deny", "p pin"]);
        assert!(!m.handle(&keys(" y"), &mut fx));
        assert_eq!((fx.calls.as_slice(), m.msg.as_str(), m.confirm.is_none()),
            (&["allow @6 [500 Bash ls]".to_string()][..], "allowed @6", true));
        m.handle(&keys(" n"), &mut fx);
        assert_eq!(fx.calls.last().map(String::as_str), Some("deny @6 [500 Bash ls]"));
        // Codex: answered the same way.
        let mut m = perm("codex", "perm");
        assert_eq!(m.selected_target().unwrap().perm.as_deref(), Some("500 Bash ls"));
        m.handle(&keys(" y"), &mut fx);
        assert_eq!(fx.calls.last().map(String::as_str), Some("allow @6 [500 Bash ls]"));
        for (kind, dk) in [("claude", "ask"), ("opencode", "perm"), ("grok", "perm")] {
            let mut m = perm(kind, dk);
            let t = m.selected_target().unwrap();
            assert!(t.perm.is_none() && !strip(&t).iter().any(|(k, _, _)| matches!(k, 'y' | 'n')), "{kind} {dk}");
            let n = fx.calls.len();
            m.handle(&keys(" y n"), &mut fx);
            assert_eq!(fx.calls.len(), n, "{kind} {dk}");
        }
        // Failed (the fixture's own @6): nothing to answer.
        assert!(menu().selected_target().unwrap().perm.is_none());
    }

    /// A batch never confirms itself; a y before the prompt was drawn does
    /// nothing.
    #[test]
    fn a_batch_never_confirms_itself() {
        let mut fx = Rec::default();
        let mut m = menu();
        for burst in [" sy", " xy", " xYy"] {
            m.confirm = None;
            assert!(!m.handle(&keys(burst), &mut fx));
            assert!(fx.calls.is_empty(), "{burst}");
            assert!(m.confirm.is_some(), "{burst}");
        }
        assert!(!m.handle(&[Char('y')], &mut fx)); // still not on screen
        assert!(fx.calls.is_empty() && m.confirm.is_some());
        m.frame_shown();
        m.handle(&[Char('y')], &mut fx);
        assert_eq!(fx.calls, ["close @6 work"]);
        // A refusal says why, and how to ask again.
        fx.close_err = Some(TAB_MOVED.into());
        m.handle(&keys(" x"), &mut fx);
        m.frame_shown();
        m.act(Char('y'), &mut fx);
        assert_eq!(m.msg, "that tab moved · press ␣ x again");
    }

    /// ⏎ and Space never act on a row that is not on screen: they scroll
    /// back to it instead.
    #[test]
    fn keys_refuse_a_row_off_screen() {
        let mut fx = Rec::default();
        let mut m = menu();
        m.drawn.rows.retain(|t| t.key != ak("work", "@6"));
        m.follow = false;
        for k in [Enter, Char(' ')] {
            assert!(!m.act(k, &mut fx));
            assert!(m.follow, "{k:?} re-follows");
            m.follow = false;
        }
        assert!(fx.calls.is_empty() && m.actions.is_none());
    }

    #[test]
    fn moving_and_the_fold() {
        let mut fx = Rec::default();
        let mut m = menu();
        m.act(Home, &mut fx);
        assert_eq!(m.sel, Some(ak("Alpha", "@8")));
        let mut seen = vec![m.sel.clone().unwrap()];
        for _ in 0..12 {
            m.act(Down, &mut fx);
            seen.push(m.sel.clone().unwrap());
        }
        // Every row once, top to bottom, the fold last, then it stays.
        assert_eq!(seen[1], ak("main", "@1"));
        assert_eq!(seen[8], RowKey::Fold);
        assert!(seen[8..].iter().all(|k| *k == RowKey::Fold));
        m.act(CtrlP, &mut fx);
        assert_eq!(m.sel, Some(ak("work", "@3")));
        m.act(CtrlN, &mut fx);
        m.act(End, &mut fx);
        assert_eq!(m.sel, Some(RowKey::Fold));
        // Space on the fold does nothing; ⏎ opens Parked.
        m.act(Char(' '), &mut fx);
        assert!(m.actions.is_none());
        assert!(!m.act(Enter, &mut fx));
        assert_eq!(m.tab, Tab::Parked);
        assert_eq!(m.sel, Some(RowKey::Parked("@10".into())));
        assert!(fx.calls.is_empty());
        // ⇥ cycles back round to All.
        m.act(Key::Tab, &mut fx);
        assert_eq!(m.tab, Tab::All);
        m.act(BackTab, &mut fx);
        assert_eq!(m.tab, Tab::Parked);
    }

    #[test]
    fn going_and_closing() {
        let mut fx = Rec::default();
        let mut m = menu();
        assert!(m.act(Enter, &mut fx));
        assert_eq!(fx.calls, ["go @6 work"]);
        fx.go_err = Some("agent-jump.sh goto timed out".into());
        assert!(!m.act(Enter, &mut fx));
        assert!(m.msg.contains("timed out"));
        let mut fx = Rec::default();
        assert!(m.act(AltS, &mut fx) && m.act(AltX, &mut fx));
        assert_eq!(fx.calls, ["next", "back"]);
        // A parked row goes through its own session (unstash).
        let mut m = Menu::new(data(), Tab::Parked);
        draw_all(&mut m);
        m.act(End, &mut fx);
        assert!(m.act(Enter, &mut fx));
        assert_eq!(fx.calls[2], "go @14 stash");
        // Esc and C-c close; a y/n's Esc only cancels.
        assert!(menu().act(Esc, &mut NoEffects));
        assert!(menu().act(CtrlC, &mut NoEffects));
        let mut m = menu();
        m.handle(&keys(" x"), &mut NoEffects);
        assert!(!m.act(Esc, &mut NoEffects));
        assert!(m.confirm.is_none());
    }

    /// A stashed entry's row (Parked, after the windows by stash age): ⏎
    /// hands its `entry:<id>` to go (closed-tabs.sh reopen), x asks
    /// "discard" and its y hands it to close (closed-tabs.sh unpin); the
    /// strip offers neither p, s nor d.
    #[test]
    fn a_stashed_entry_reopens_and_discards() {
        let mut d = data();
        d.view.add_stashed(&crate::stashed::parse_pinned(crate::stashed::tests::HISTORY));
        let mut m = Menu::new(d, Tab::Parked);
        draw_all(&mut m);
        assert_eq!(row_keys(&m).iter().map(|k| k.window().to_string()).collect::<Vec<_>>(),
            ["@10", "@11", "@12", "@13", "@14", "entry:1790000200-13", "entry:1790000100-12"]);
        m.act(End, &mut NoEffects);
        let t = m.selected_target().unwrap();
        assert!(t.parked() && t.entry());
        assert_eq!(strip(&t).iter().map(|(k, _, w)| format!("{k} {w}")).collect::<Vec<_>>(),
            ["z snooze", "x discard", "v preview"]);
        let mut fx = Rec::default();
        assert!(m.act(Enter, &mut fx));
        assert_eq!(fx.calls, ["go entry:1790000100-12 stash"]);
        m.handle(&keys(" x"), &mut fx);
        assert_eq!(m.confirm.as_ref().map(|c| c.verb()), Some("discard"));
        m.frame_shown();
        m.act(Char('y'), &mut fx);
        assert_eq!(fx.calls[1], "close entry:1790000100-12 stash");
        // Found by its title (the desc of a generic label), like any row.
        m.set_tab(Tab::Parked);
        let rows = super::super::rows::build_rows(&m.data, Tab::Parked, "parser");
        assert_eq!(rows.iter().filter_map(Row::key).map(|k| k.window().to_string()).collect::<Vec<_>>(), ["entry:1790000100-12"]);
    }

    /// Space z: the row's snooze (snooze.sh's menu) closes this menu; an
    /// agent row and a parked row (window or stashed entry) offer it, a
    /// space's home does not; a refusal stays, with why.
    #[test]
    fn space_z_snoozes() {
        let mut fx = Rec::default();
        let mut m = menu();
        assert!(m.handle(&keys(" z"), &mut fx));
        assert_eq!(fx.calls, ["snooze @6 work"]);
        let mut d = data();
        d.view.add_stashed(&crate::stashed::parse_pinned(crate::stashed::tests::HISTORY));
        let mut m = Menu::new(d, Tab::Parked);
        draw_all(&mut m);
        m.act(End, &mut NoEffects);
        assert!(m.handle(&keys(" z"), &mut fx));
        m.act(Home, &mut NoEffects);
        // A parked stash window: its own actions only (no watcher restart).
        let t = m.selected_target().unwrap();
        assert_eq!(strip(&t).iter().map(|(k, _, w)| format!("{k} {w}")).collect::<Vec<_>>(),
            ["z snooze", "x discard", "d diff", "v preview"]);
        assert!(m.handle(&keys(" z"), &mut fx));
        assert_eq!(&fx.calls[1..], ["snooze entry:1790000100-12 stash", "snooze @10 stash"]);
        let mut fx = Rec { go_err: Some("Busy is working, can't snooze".into()), ..Rec::default() };
        let mut m = menu();
        assert!(!m.handle(&keys(" z"), &mut fx));
        assert_eq!(m.msg, "Busy is working, can't snooze");
        // A space's home: never snoozed (a snooze parks).
        let mut snap = fixture();
        for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
            w.home = true;
        }
        let t = menu_of(data_of(&snap)).selected_target().unwrap();
        assert!(t.home && !strip(&t).iter().any(|(k, _, _)| *k == 'z'), "{t:?}");
    }

    /// A blank snapshot (or a search that matches nothing) keeps the
    /// selection; when the rows come back it is still there.
    #[test]
    fn empty_list_keeps_the_selection() {
        let mut m = menu();
        m.move_by(3);
        let sel = m.sel.clone();
        let empty = Data::build(&crate::tmux::Snapshot::default(), Some("/dev/ttys999"), 1000.0,
            &crate::Collator::new("C"), None, Some(1.0));
        m.set_data(empty);
        assert_eq!(m.sel, sel);
        m.set_data(data());
        assert_eq!(m.sel, sel);
        m.handle(&keys("/qqq"), &mut NoEffects); // matches nothing
        assert_eq!(m.sel, sel);
        m.handle(&[Esc], &mut NoEffects);
        assert_eq!(m.sel, sel);
    }

    /// The client moved under the open menu (CuaNotch's ⌥S, a tab click):
    /// close. The first frame, a missing client row, and the menu's own
    /// park/close of the client's window never count.
    #[test]
    fn closes_when_moved_out_from_under() {
        let at = |w: Option<&str>| {
            let mut d = data();
            d.view.cur_win = w.map(String::from);
            d
        };
        let mut m = menu_of(at(Some("@2"))); // the first frame only records
        assert!(!m.moved_away);
        for w in [None, Some(""), Some("@2")] {
            m.set_data(at(w)); // a missing row is transient; @2 is home
            assert!(!m.moved_away, "{w:?}");
        }
        m.set_data(at(Some("@6")));
        assert!(m.moved_away);
        // Opened while the row was missing: the first present one is home.
        let mut m = menu_of(at(None));
        m.set_data(at(Some("@6")));
        assert!(!m.moved_away);
        m.set_data(at(Some("@7")));
        assert!(m.moved_away);
        // The menu parked the client's own window: follow, don't close...
        let mut fx = Rec::default();
        let mut m = menu_of(at(Some("@6")));
        m.handle(&keys(" s"), &mut fx);
        m.frame_shown();
        m.act(Char('y'), &mut fx);
        assert_eq!(fx.calls, ["park @6 work"]);
        m.set_data(at(Some("@7")));
        assert!(!m.moved_away);
        // ...but a move after that is someone else's.
        m.set_data(at(Some("@3")));
        assert!(m.moved_away);
        // Parking ANOTHER window doesn't excuse a move off home.
        let mut fx = Rec::default();
        let mut m = menu_of(at(Some("@2")));
        m.handle(&keys(" s"), &mut fx);
        m.frame_shown();
        m.act(Char('y'), &mut fx);
        assert_eq!(fx.calls, ["park @6 work"]);
        m.set_data(at(Some("@7")));
        assert!(m.moved_away);
    }

    #[test]
    fn preview_wants_captures_only_when_on() {
        let mut m = menu();
        m.preview_rows = 9;
        assert_eq!(m.peek_want(), None); // off by default
        m.handle(&keys(" v"), &mut NoEffects);
        assert_eq!(m.peek_want().map(|w| (w.target.win, w.n)), Some(("@6".into(), 9)));
        m.preview_rows = 0; // no room for it
        assert_eq!(m.peek_want(), None);
    }

    /// The menu on the fixture with @6 wearing `mark` ("<verb>", just now).
    fn marked(mark: Option<Verb>) -> Data {
        let mut snap = fixture();
        let at = crate::text::now() as i64;
        for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
            w.tab_busy = mark.map(|verb| crate::view::Busy { verb, at });
        }
        data_of(&snap)
    }

    /// ␣ `key` y on @6, its row's word and the footer right after.
    fn asked(key: char) -> (Menu, Rec) {
        asked_on(marked(None), key, Rec::default())
    }

    fn asked_on(d: Data, key: char, mut fx: Rec) -> (Menu, Rec) {
        let mut m = menu_of(d);
        m.sel = Some(RowKey::Agent("work".into(), "@6".into()));
        draw_all(&mut m);
        m.handle(&keys(&format!(" {key}")), &mut fx);
        m.frame_shown();
        m.handle(&keys("y"), &mut fx);
        (m, fx)
    }

    fn word(m: &Menu) -> Option<Verb> {
        m.busy(m.data.find("@6", "work").unwrap(), crate::text::now())
    }

    /// A close is "closing…" on its row and in the footer before the script
    /// is called, and "closed" only once the list no longer has the tab.
    #[test]
    fn a_close_is_said_when_it_is_true() {
        let (mut m, fx) = asked('x');
        let first = fx.shown.iter().find(|s| s.0.starts_with("closing ")).expect("a frame");
        assert_eq!(first.2, 0, "drawn before the call");
        assert_eq!(fx.calls, ["close @6 work"]);
        assert_eq!((m.msg.as_str(), word(&m)), ("closing @6…", Some(Verb::Closing)));
        assert!(m.hurried(crate::text::now()));
        m.set_data(marked(Some(Verb::Closing)));
        assert_eq!((m.msg.as_str(), word(&m)), ("closing @6…", Some(Verb::Closing)));
        let mut snap = fixture();
        snap.windows.retain(|w| w.id != "@6");
        m.set_data(data_of(&snap));
        assert_eq!(m.msg, "closed @6");
    }

    /// The script let go of a tab that is still there: refused, the row is
    /// its own again. One that never marks it stops being busy after ACK.
    #[test]
    fn a_refusal_puts_the_row_back() {
        let (mut m, _) = asked('s');
        m.set_data(marked(Some(Verb::Parking)));
        m.set_data(marked(None));
        assert!(m.msg.ends_with("was not parked (see toast)"), "{}", m.msg);
        assert_eq!(word(&m), None);
        let (m, _) = asked('s');
        let a = m.data.find("@6", "work").unwrap();
        let now = crate::text::now();
        assert_eq!((m.busy(a, now), m.busy(a, now + ACK)), (Some(Verb::Parking), None));
    }

    /// The agent of a SPLIT closed: its window stays through the other pane
    /// (a plain shell's row now), the mark gone. Closed all the same; with
    /// its pane still there, refused.
    #[test]
    fn a_split_is_closed_when_the_agents_pane_is_gone() {
        let split = |mark: Option<Verb>, panes: &[&str], state: &str| {
            let mut snap = fixture();
            let at = crate::text::now() as i64;
            for w in snap.windows.iter_mut().filter(|w| w.id == "@6") {
                w.tab_busy = mark.map(|verb| crate::view::Busy { verb, at });
                w.state = state.into();
                w.panes = panes.len() as u32;
                w.pane_list = panes.iter().zip(1..)
                    .map(|(id, index)| crate::tmux::Pane { id: id.to_string(), index, active: index == 1, dash: false, pid: None }).collect();
            }
            data_of(&snap)
        };
        let start = || {
            let fx = Rec { pane: Some("%6".into()), ..Rec::default() };
            let (mut m, _) = asked_on(split(None, &["%6", "%7"], "failed"), 'x', fx);
            m.set_data(split(Some(Verb::Closing), &["%6", "%7"], "failed"));
            assert_eq!(m.msg, "closing @6…");
            m
        };
        let mut m = start();
        m.set_data(split(None, &["%7"], ""));
        assert!(m.data.find("@6", "work").is_some(), "the window stays");
        assert_eq!((m.msg.as_str(), word(&m)), ("closed @6", None));
        // Seen while the script still marks it: closed too.
        let mut m = start();
        m.set_data(split(Some(Verb::Closing), &["%7"], ""));
        assert_eq!(m.msg, "closed @6");
        let mut m = start();
        m.set_data(split(None, &["%6", "%7"], "failed"));
        assert!(m.msg.ends_with("was not closed (see toast)"), "{}", m.msg);
    }

    /// A finished wake leaves its mark on an awake tab: not the park's own,
    /// so its going away is no refusal.
    #[test]
    fn a_wakes_leftover_is_not_the_parks_mark() {
        let (mut m, _) = asked('s');
        m.set_data(marked(Some(Verb::Waking)));
        assert_eq!(word(&m), Some(Verb::Parking));
        m.set_data(marked(None));
        assert_eq!(m.msg, "parking @6…");
        m.set_data(marked(Some(Verb::Parking)));
        m.set_data(marked(None));
        assert!(m.msg.ends_with("was not parked (see toast)"), "{}", m.msg);
    }

    /// ⏎ draws its row pressed, ␣ k says so, before the call that blocks.
    #[test]
    fn a_frame_comes_before_a_blocking_call() {
        let mut m = menu_of(marked(None));
        let mut fx = Rec { go_err: Some("nope".into()), ..Rec::default() };
        m.sel = Some(RowKey::Agent("work".into(), "@6".into()));
        draw_all(&mut m);
        m.handle(&[Enter], &mut fx);
        assert_eq!(fx.calls, ["go @6 work"]);
        assert!(fx.shown.iter().any(|s| s.1.as_deref() == Some("@6") && s.2 == 0), "{:?}", fx.shown);
        assert!(m.pressed.is_none() && m.msg.contains("nope"), "let go again: {}", m.msg);
        let mut fx = Rec::default();
        draw_all(&mut m);
        m.handle(&keys(" k"), &mut fx);
        assert!(fx.shown.iter().any(|s| s.0.starts_with("keeping ") && s.2 == 0), "{:?}", fx.shown);
        assert_eq!(m.msg, "kept @6");
    }
}
