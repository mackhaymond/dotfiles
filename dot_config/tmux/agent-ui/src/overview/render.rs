//! The overview's pure half: a view, its content and a size in, the whole
//! screen out ([`Frame`]). No I/O.
//!
//! THE DECK: a state board in Mack's terms (app-like, square, still a
//! terminal), herdr's board and overview pages as the reference. Sized for
//! the common case (four agents, six a normal most): the cards FILL the
//! panel.
//!
//! ```text
//!  OVERVIEW                                   ◉ 1 needs you  ◐ 3 working  ○ 4 idle   12:04
//!
//!  LANDING   now               5m              15m             30m              1h
//!            ┴──●─────────●────┴───────────●───┴───────────────┴────────────────●
//!               w         q                m                                    x
//!
//!  NEXT MOVE  b ✳ School asks: “Which class?”                                  ⏎ go
//!             school · waiting 4m
//!
//!  ◉ NEEDS YOU  1   ◐ WORKING  3
//!  ▎ b  ✳✳✳  school     waiting 4m   ▎ w  ✳✳✳  config-tmux   ↳ 1/2 · 9m
//!  ▎ School asks                     ▎ Agent collaboration
//!  ▎  ASKS YOU                       ▎ dispatching 2 fixers
//!  ▎  Which class?                   ▎ ▰▰▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱  ~12m  34%
//!  ▎                                 ▎   ↳ ◐ Fix done-flash  ~5m  40%
//!
//!  ▎ q  ✳✳✳  notes          4m       ▎ m  ✳✳✳  math            21m
//!  ▎ Lecture 12 notes                ▎ Problem set 7
//!  ▎ writing section 3               ▎ checking 4b
//!  ▎ ▰▰▰▰▰▰▰▰▰▰▰▰▰▰▱▱▱▱  ~4m  80%    ▎ ▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱  ~20m  22%
//!
//!  ✓ DONE  1   ○ IDLE  4
//!  ▎ d ✳ Finished essay  done 3m  ▎ h ✳ Pdfpane   idle 2h  ▎ j ✳ CS35L prep  idle 5h
//!  ▎ The essay is in; the         ▎ Rendering fixed for    ▎ Practice exam 2 is
//!  ▎ citations are checked.       ▎ the scanned pages.     ▎ graded, 3 left.
//!  a-z go   ←→↑↓ ⇥ move   ⏎ open   esc close
//! ```
//!
//! Top to bottom: the header (summary pills, the clock); the LANDING strip
//! ([`super::strip`]) when anyone works (three rows on a tall screen, two on
//! a shorter one, none on a short one); the NEXT MOVE banner, the most
//! urgent question (NEEDS YOU's first, agent-jump's order) and how long it
//! has waited, when anyone needs him; THE MAIN BAND: every agent that needs
//! him or works, NEEDS YOU first, as cards in one grid ([`fill`]); THE LOW
//! BAND: the unseen finishes and the idle ones as short cards (DONE first,
//! each newest first); the keys. With nobody working or waiting, the low
//! band's cards take the main grid. Never a pane's contents, never a shell.
//!
//! THE GRID ([`shape`]): the number of rows whose cards come closest to an
//! [`ASPECT`] (a card about twice as wide as tall, in pixels), each row's
//! cards sharing its width (so a short last row has wider cards, never a
//! hole), the rows sharing the band's height (a blank row between). One card:
//! one wide card; two: side by side; three or four: two by two; five or six:
//! three by two (two by three when the panel is tall and narrow).
//!
//! THE ROOM, in this order ([`plan`]): the main cards at their full height
//! ([`card::want`]) and every low card short (3 rows, then 2); the main
//! cards COMPACT (3 rows); then the oldest low cards fold, a row at a time,
//! into one row of chips (`+N`, each a letter away); past that the main
//! band scrolls by whole rows to keep the selection in view (the low band
//! one row of chips). The rows to spare past that are shared: the low band
//! its count's share against twice the main band's (up to its cards at
//! [`LOW_TALL`], regridded to its new height), the rest to the main cards.
//!
//! Shapes have a picture layer ([`super::pics`]): the frame's lines carry
//! the glyph fallback, [`Frame::pics`] where the pictures go.

use super::card::{self, covering, go, space_ink, DIM};
use super::feed::Content;
use super::model::{self, Col, Mood, Tile};
use super::pics::{self, Pic, Placed};
use super::strip::{self, Landing};
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, clip_segs, fit, on, seg, width, Hue, Ink, Seg, Target};
use crate::text::wez::{clip, dwidth};
use crate::view::ViewModel;
use ratatui::buffer::Buffer;
use ratatui::style::Style;

/// Between card columns.
pub const GAP: u16 = 2;
/// A main card's narrowest (one column is always allowed).
pub const CARD_MIN: u16 = 34;
/// A low card's narrowest.
pub const LOW_MIN: u16 = 30;
/// A low card's height: at least (3 rows; 2 when tight), and the tallest
/// it grows to with room to spare (the meta line, the title, six lines of
/// its reply).
pub const LOW_H: u16 = 3;
pub const LOW_TALL: u16 = 8;
/// Shorter than this: no landing strip.
pub const STRIP_MIN_H: u16 = 18;
/// Shorter than this: no NEXT MOVE banner (the selection still starts on it).
pub const BANNER_MIN_H: u16 = 14;
/// At least this tall: a blank row between the bands, a three-row strip.
pub const AIRY_H: u16 = 30;
/// The landing strip's gutter (`LANDING`).
pub const GUTTER: u16 = 10;
/// The card shape the grid aims for: px wide over px high at a 14 x 32 px
/// cell.
pub const ASPECT: f64 = 2.0;
/// Narrower than this, a card's shape scores worse with every cell lost
/// (its words get cut).
pub const ROOMY: u16 = 48;
/// A card's full height counts at most this many rows when planning.
const WANT_MAX: usize = 8;

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A card: what the arrows walk.
    Card,
    /// A kid's row on its card.
    Kid,
    /// A folded agent's chip.
    Chip,
    /// The NEXT MOVE banner (its agent's card key).
    Banner,
}

/// Something a press lands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    /// What ⏎ (or a click) does.
    pub target: Target,
    /// Its identity across frames: the window id, what the selection holds.
    pub key: String,
    pub kind: HitKind,
}

impl Hit {
    pub fn contains(&self, x: u16, y: u16) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// One run of text at a place on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub x: u16,
    pub y: u16,
    pub segs: Vec<Seg>,
}

/// A band of the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// Needs you and working.
    Main,
    /// Done and idle.
    Low,
}

/// A band's box (its label row included), its grid's widest row and its
/// rows (scrolled out too).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub band: Band,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub cols: u16,
    pub rows: u16,
}

/// A card's place in its band's grid (drawn or scrolled out): its row and
/// column, and its cells across (x, w), what ↑ ↓ line up by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub key: String,
    /// Its band ([`Frame::lanes`]'s index).
    pub lane: usize,
    pub col: u16,
    pub row: u16,
    pub x: u16,
    pub w: u16,
}

/// One whole screen.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    /// The accounting: one entry per agent each card, kid row, chip, `+N`
    /// or count stands for, keyed (session, window id).
    pub covers: Vec<(String, String)>,
    /// Every card's key, band by band, row by row: what ⇥ walks.
    pub order: Vec<String>,
    /// Where each card is in its band's grid: what the arrows walk.
    pub grid: Vec<Slot>,
    pub lanes: Vec<Lane>,
    /// The main band's scroll (`[0]`; `[1]` unused): the first grid row
    /// drawn, kept to the next frame.
    pub offs: [usize; 2],
    /// The selected card: the one asked for while it is a card, else the
    /// default ([`pick`]).
    pub sel: Option<String>,
    /// Every lettered agent and shell of the VIEW, drawn or not, and where
    /// its letter goes.
    pub letters: Vec<(Letter, Target)>,
    /// The picture layer ([`super::pics`]).
    pub pics: Vec<Placed>,
    /// The landings as drawn (kept to the next frame: [`strip::settle`]),
    /// and whether one is still walking to its place (the next frame is
    /// due a [`strip::STEP`] from now).
    pub landing: Vec<Landing>,
    pub settling: bool,
    /// What ⇧X would clean up (window id, name), and when nothing, why not.
    pub clean: Vec<(String, String)>,
    pub clean_why: String,
    /// The bottom row is drawn (a popup too small has none: `/` and ⇧X do
    /// nothing then).
    pub has_bottom: bool,
}

impl Frame {
    /// What a press at (x, y) acts on.
    pub fn target(&self, x: u16, y: u16) -> Option<Target> {
        self.hit_at(x, y).map(|h| h.target.clone())
    }

    pub fn hit_at(&self, x: u16, y: u16) -> Option<&Hit> {
        self.hits.iter().find(|h| h.contains(x, y))
    }

    pub fn letter(&self, l: Letter) -> Option<&Target> {
        self.letters.iter().find(|(k, _)| *k == l).map(|(_, t)| t)
    }

    /// Where card `key` is in ⇥'s order.
    pub fn place(&self, key: &str) -> Option<usize> {
        self.order.iter().position(|k| k == key)
    }

    /// Card `key`'s slot.
    pub fn slot(&self, key: &str) -> Option<&Slot> {
        self.grid.iter().find(|s| s.key == key)
    }

    fn line(&mut self, x: u16, y: u16, segs: Vec<Seg>) {
        if y < self.height && x < self.width {
            let segs = clip_segs(segs, usize::from(self.width - x));
            self.lines.push(Line { x, y, segs });
        }
    }
}

/// What the frame needs besides the view and its content.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The clock the ages are measured from (None: the view's).
    pub now: Option<f64>,
    /// `@space_fold_hours` and `@agent_stale_after` in seconds as the
    /// sidebar's status block read them (the feed reads them; kept for it).
    pub fold_after: Option<i64>,
    pub stale_after: Option<i64>,
    /// The local `HH:MM` for the header ("" leaves it out).
    pub clock: String,
    /// Why the last jump failed: on the header until the next key.
    pub msg: Option<String>,
    /// The card selected, and the client's own window (the default's).
    pub sel: Option<String>,
    pub here: Option<String>,
    /// The last frame's scrolls ([`Frame::offs`]) and landings.
    pub offs: [usize; 2],
    pub landing: Vec<Landing>,
    /// What the bottom row shows ([`Bottom`]).
    pub bottom: Bottom,
}

/// How a [`Bottom::Said`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
}

/// The bottom row: the keys and the MACHINE line, or the `/` prompt, a
/// route in flight, ⇧X's y/n, or what the last of those came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Bottom {
    #[default]
    Keys,
    /// `/`: the text typed so far.
    Prompt(String),
    /// Handed to route, its answer not back yet.
    Routing(String),
    /// ⇧X: the ptys it would clean up (window id, name), waiting for y/n.
    Confirm(Vec<(String, String)>),
    /// ⇧X, y: this many on their way out.
    Cleaning(usize),
    /// What happened: until the next key.
    Said(Tone, String),
}

/// The default selection: `want` while it is a card, else the first
/// needs-you card, else the client's own tab's when it needs him or works,
/// else the first working card, else his own tab's card. `card`: whether a
/// key has a card.
pub fn pick(b: &model::Board, card: impl Fn(&str) -> bool, want: Option<&str>, here: Option<&str>) -> Option<String> {
    let main = |k: &&str| b.col(Col::Needs).iter().chain(b.col(Col::Working)).any(|t| t.agent.window_id == *k);
    let first = |c: Col| b.col(c).first().map(|t| t.agent.window_id.as_str());
    want.filter(|k| card(k))
        .or_else(|| first(Col::Needs))
        .or_else(|| here.filter(main))
        .or_else(|| first(Col::Working))
        .or_else(|| here.filter(|k| card(k)))
        .map(str::to_string)
}

/// The whole screen.
pub fn layout(view: &ViewModel, content: &Content, width: u16, height: u16, opts: &Opts) -> Frame {
    let mut f = Frame { width, height, offs: opts.offs, ..Frame::default() };
    let now = opts.now.unwrap_or(view.now);
    let prepared = model::prepare(view);
    f.letters = letters(&prepared);
    let b = model::board(&prepared);
    // The accounting first: everyone, drawn or not.
    for c in Col::ALL {
        f.covers.extend(b.col(c).iter().flat_map(|t| covering(t.agent)));
    }
    f.covers.extend(b.parked.iter().map(|q| (q.agent.session.clone(), q.agent.window_id.clone())));
    if width == 0 || height == 0 {
        f.sel = pick(&b, |_| false, None, None);
        return f;
    }
    let mx: u16 = if width >= 80 { 2 } else { u16::from(width >= 20) };
    let (bx, bw) = (mx, width.saturating_sub(2 * mx));
    let airy = u16::from(height >= AIRY_H);
    f.line(0, 0, header(&b, usize::from(width), opts));
    if height < 3 || bw == 0 {
        f.sel = pick(&b, |_| false, None, None);
        return f;
    }
    bottom(&mut f, content, &opts.bottom, bx, height - 1, bw);
    f.has_bottom = true;
    match &content.left {
        Some(l) => {
            f.clean.clone_from(&l.clean);
            f.clean_why.clone_from(&l.why);
        }
        None => f.clean_why = "leftovers not read yet".into(),
    }
    let mut y = 1 + airy;
    // The landing strip.
    let working = b.col(Col::Working);
    if !working.is_empty() && height >= STRIP_MIN_H && bw >= 30 {
        let rows = if airy > 0 { 3 } else { 2 };
        landing(&mut f, working, bx, y, bw, rows, opts, now);
        y += rows + airy;
    }
    // The banner (its hit pushed once the selection is known).
    let banner_at = b.col(Col::Needs).first().filter(|_| height >= BANNER_MIN_H).map(|_| y);
    if banner_at.is_some() {
        y += 2 + airy;
    }
    let end = (height - 1).saturating_sub(airy);
    // LEFTOVERS above the bottom row (a blank between it and the deck on a
    // tall screen).
    let lr = left_rows(content.left.as_ref(), height);
    let deck_end = if lr > 0 { end.saturating_sub(lr + airy).max(y) } else { end };
    let texts = |k: &str| content.texts.get(k);
    deck(&mut f, &b, &texts, bx, y, bw, deck_end.saturating_sub(y), airy, opts, now);
    if lr > 0 && end > deck_end {
        leftovers(&mut f, content.left.as_ref(), bx, end - lr.min(end - deck_end), bw, lr.min(end - deck_end));
    }
    if let (Some(by), Some(t)) = (banner_at, b.col(Col::Needs).first()) {
        banner(&mut f, t, b.col(Col::Needs).len(), bx, by, bw, now);
    }
    f
}

// ---------------------------------------------------------------- the plan

/// `n` cards in `rows` rows as even as can be, the first rows the fuller.
pub fn split(n: usize, rows: usize) -> Vec<usize> {
    if rows == 0 {
        return Vec::new();
    }
    (0..rows).map(|i| n / rows + usize::from(i < n % rows)).collect()
}

/// A row of `k` cards across `w` cells, [`GAP`] between: each card's (x
/// offset, width), the first ones a cell wider when it does not divide.
pub fn spans(k: usize, w: u16) -> Vec<(u16, u16)> {
    if k == 0 {
        return Vec::new();
    }
    let k16 = k as u16;
    let room = w.saturating_sub(GAP * (k16 - 1));
    let (base, extra) = (room / k16, room % k16);
    let mut x = 0;
    (0..k16)
        .map(|i| {
            let cw = base + u16::from(i < extra);
            let s = (x, cw);
            x += cw + GAP;
            s
        })
        .collect()
}

/// How many columns of cards at least `min_w` wide fit `w` (at least one).
fn cols(w: u16, min_w: u16) -> usize {
    usize::from((w + GAP) / (min_w + GAP)).max(1)
}

/// The rows for `n` cards to fill `w` x `h` (a blank row between rows):
/// the number whose cards come closest to [`ASPECT`], every card at least
/// `min_w` wide (one column always may), at least `min_h` and at most
/// `max_h` tall. None: no number fits.
pub fn shape(n: usize, w: u16, h: u16, min_w: u16, (min_h, max_h): (u16, u16)) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let score = |r: usize| -> Option<f64> {
        let c = n.div_ceil(r);
        // (Only the fewest rows for its columns: no row of a sparse grid.)
        if n.div_ceil(c) != r {
            return None;
        }
        let cw = (usize::from(w).saturating_sub(usize::from(GAP) * (c - 1))) / c;
        let room = usize::from(h).saturating_sub(r - 1);
        let ch = room / r;
        if (c > 1 && cw < usize::from(min_w)) || ch < usize::from(min_h.max(1)) || room.div_ceil(r) > usize::from(max_h) {
            return None;
        }
        let aspect = (cw as f64 * 14.0) / (ch as f64 * 32.0);
        // (A card narrower than ROOMY cuts its words: worth avoiding.)
        let narrow = usize::from(ROOMY).saturating_sub(cw) as f64 / 16.0;
        Some((aspect / ASPECT).ln().abs() + narrow)
    };
    (1..=n).filter_map(|r| score(r).map(|s| (r, s))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(r, _)| r)
}

/// A band's grid: the cards in each row, each drawn row's height, the first
/// row drawn (a scrolled band).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grid {
    pub per_row: Vec<usize>,
    pub heights: Vec<u16>,
    pub off: usize,
}

impl Grid {
    /// `n` cards in `r` rows filling `h` rows.
    fn filling(n: usize, r: usize, h: u16) -> Grid {
        let hs = split(usize::from(h).saturating_sub(r - 1), r).into_iter().map(|x| x as u16).collect();
        Grid { per_row: split(n, r), heights: hs, off: 0 }
    }

    /// `n` cards to fill `w` x `h`, each at least `min_h` tall ([`shape`]).
    fn fill(n: usize, w: u16, h: u16, min_w: u16, min_h: u16) -> Option<Grid> {
        Grid::fill_to(n, w, h, min_w, (min_h, u16::MAX))
    }

    /// [`Grid::fill`], every card at most `max_h` tall.
    fn fill_to(n: usize, w: u16, h: u16, min_w: u16, hs: (u16, u16)) -> Option<Grid> {
        shape(n, w, h, min_w, hs).map(|r| Grid::filling(n, r, h))
    }

    /// `n` cards at most `cols` a row, each `sh` tall.
    fn rows_of(n: usize, cols: usize, sh: u16) -> Grid {
        let r = n.div_ceil(cols.max(1));
        Grid { per_row: split(n, r), heights: vec![sh; r], off: 0 }
    }

    /// Its height on screen: the rows drawn, a blank between.
    pub fn height(&self) -> u16 {
        let n = self.heights.len() as u16;
        self.heights.iter().sum::<u16>() + n.saturating_sub(1)
    }

    pub fn cards(&self) -> usize {
        self.per_row.iter().sum()
    }
}

/// The deck's room shared out: the main band's grid and height (its label
/// row included), the low band's grid, how many low cards fold into chips,
/// and its height (its blank above, its label row, its chip row included).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub main: Grid,
    pub main_h: u16,
    pub low: Grid,
    pub fold: usize,
    pub low_h: u16,
}

/// The low band's height: a blank above when `airy` (and a main band is
/// above it), its label, its grid, the chip row when any fold. All folded:
/// the chip row alone (it carries the label).
fn low_height(g: &Grid, fold: usize, gap: u16) -> u16 {
    if g.cards() == 0 {
        return if fold > 0 { gap + 1 } else { 0 };
    }
    gap + 1 + g.height() + u16::from(fold > 0)
}

/// Share `h` rows `w` wide between `nm` main cards (each wanting `want`
/// rows to show in full) and `nl` low cards, as the module says.
pub fn plan(nm: usize, want: u16, nl: usize, w: u16, h: u16, airy: u16) -> Plan {
    if nm == 0 {
        // The low cards take the grid: full, short, then the oldest fold.
        for m in [card::FULL_H as u16, LOW_H, 2] {
            if let Some(g) = Grid::fill(nl, w, h.saturating_sub(1), LOW_MIN, m) {
                return Plan { low: g, fold: 0, low_h: h, ..Plan::default() };
            }
        }
        for k in (1..nl).rev() {
            if let Some(g) = Grid::fill(k, w, h.saturating_sub(2), LOW_MIN, 2) {
                return Plan { low: g, fold: nl - k, low_h: h, ..Plan::default() };
            }
        }
        return Plan { fold: nl, low_h: h.min(1), ..Plan::default() };
    }
    let lc = cols(w, LOW_MIN).min(nl.max(1));
    let lr = nl.div_ceil(lc);
    let gap = airy;
    // (rows of low cards, their height, the main cards' least height)
    let mut tiers: Vec<(usize, u16, u16)> = vec![(lr, LOW_H, want), (lr, 2, want), (lr, 2, card::COMPACT_H as u16)];
    tiers.extend((0..lr).rev().map(|r| (r, 2, card::COMPACT_H as u16)));
    let low_of = |rows: usize, sh: u16| {
        let shown = (rows * lc).min(nl);
        let g = Grid::rows_of(shown, lc, sh);
        let fold = nl - shown;
        let lh = low_height(&g, fold, gap);
        (g, fold, lh)
    };
    for (rows, sh, m) in tiers {
        let (g, fold, lh) = low_of(rows, sh);
        let avail = h.saturating_sub(lh + 1);
        if Grid::fill(nm, w, avail, CARD_MIN, m).is_none() {
            continue;
        }
        // The rows to spare past both bands' least: the low band's share
        // (a main card counts twice), up to its cards at their tallest.
        let (mut g, mut lh) = (g, lh);
        if fold == 0 && nl > 0 && m == want {
            // (As many main rows as the shape takes in the room it has now.)
            let rm = shape(nm, w, avail, CARD_MIN, (m, u16::MAX)).unwrap_or(1) as u16;
            let main_min = rm * m + rm - 1 + 1;
            let spare = h.saturating_sub(lh + main_min);
            let extra = (u32::from(spare) * nl as u32 / (2 * nm as u32 + nl as u32)) as u16;
            // (The most of it whose grid keeps every card at most LOW_TALL.)
            let mut lh2 = lh + extra;
            while lh2 > lh {
                match Grid::fill_to(nl, w, lh2 - gap - 1, LOW_MIN, (sh, LOW_TALL)) {
                    Some(g2) => {
                        (g, lh) = (g2, lh2);
                        break;
                    }
                    _ => lh2 -= 1,
                }
            }
        }
        let mh = h.saturating_sub(lh);
        let main = Grid::fill(nm, w, mh.saturating_sub(1), CARD_MIN, m).unwrap_or_default();
        return Plan { main, main_h: mh, low: g, fold, low_h: lh };
    }
    // Too many to fill: the main band scrolls by whole rows of compact cards,
    // the low band one row of chips.
    let lh = low_height(&Grid::default(), nl, gap).min(h);
    let mh = h - lh;
    let avail = mh.saturating_sub(1);
    let c = cols(w, CARD_MIN).min(nm);
    let per_row = split(nm, nm.div_ceil(c));
    let compact = card::COMPACT_H as u16;
    let vis = (usize::from(avail + 1) / usize::from(compact + 1)).clamp(1, per_row.len());
    let heights = split(usize::from(avail).saturating_sub(vis - 1), vis).into_iter().map(|x| x as u16).collect();
    Plan { main: Grid { per_row, heights, off: 0 }, main_h: mh, low: Grid::default(), fold: nl, low_h: lh }
}

/// The first row drawn of `rows` when `vis` fit: the last frame's (`prev`),
/// moved only as far as the selection's row `at` needs.
pub fn scroll(rows: usize, vis: usize, prev: usize, at: Option<usize>) -> usize {
    let top = rows.saturating_sub(vis);
    let mut off = prev.min(top);
    if let Some(a) = at.filter(|&a| a < rows) {
        if a < off {
            off = a;
        } else if a >= off + vis {
            off = a + 1 - vis.max(1);
        }
    }
    off.min(top)
}

// ---------------------------------------------------------------- the bands

type Texts<'t> = dyn Fn(&str) -> Option<&'t crate::insight::AgentText> + 't;

/// The bands in `h` rows from `y`: the plan, the selection, the main band
/// and the low band (or the low cards in the main band's place).
#[allow(clippy::too_many_arguments)]
fn deck<'t>(f: &mut Frame, b: &model::Board, texts: &Texts<'t>, bx: u16, y: u16, bw: u16, h: u16, airy: u16, opts: &Opts, now: f64) {
    let main: Vec<&Tile> = b.col(Col::Needs).iter().chain(b.col(Col::Working)).collect();
    let low: Vec<&Tile> = b.col(Col::Done).iter().chain(b.col(Col::Idle)).collect();
    if (main.is_empty() && low.is_empty()) || h == 0 {
        if h > 0 {
            let any = !b.parked.is_empty();
            let msg = if any { "nobody is working or waiting on you" } else { "no agents running" };
            let pad = usize::from(bw).saturating_sub(dwidth(msg)) / 2;
            f.line(bx, y + h / 2, fit(usize::from(bw), vec![seg(" ".repeat(pad), "text"), seg(msg, sl::PLACEHOLDER)], vec![], None));
        }
        f.sel = pick(b, |_| false, opts.sel.as_deref(), opts.here.as_deref());
        return;
    }
    let want = main.iter().map(|t| card::want(t)).max().unwrap_or(card::FULL_H).min(WANT_MAX) as u16;
    let mut p = plan(main.len(), want, low.len(), bw, h, airy);
    let carded = low.len() - p.fold;
    // The selection, then the main band's scroll to keep it in view.
    let is_card = |k: &str| main.iter().chain(&low[..carded]).any(|t| t.agent.window_id == k);
    f.sel = pick(b, is_card, opts.sel.as_deref(), opts.here.as_deref());
    if p.main.heights.len() < p.main.per_row.len() {
        let mut at = None;
        let mut i = 0;
        for (r, k) in p.main.per_row.iter().enumerate() {
            if main[i..i + k].iter().any(|t| f.sel.as_deref() == Some(t.agent.window_id.as_str())) {
                at = Some(r);
            }
            i += k;
        }
        p.main.off = scroll(p.main.per_row.len(), p.main.heights.len(), opts.offs[0], at);
    }
    f.offs = [p.main.off, 0];
    let mut y = y;
    if !main.is_empty() {
        let above: usize = p.main.per_row[..p.main.off].iter().sum();
        let below: usize = p.main.per_row[(p.main.off + p.main.heights.len()).min(p.main.per_row.len())..].iter().sum();
        band(f, Band::Main, &[Col::Needs, Col::Working], b, &main, &p.main, (above, below), bx, y, bw, p.main_h, texts, now);
        y += p.main_h;
    }
    let lh = if main.is_empty() { h } else { p.low_h };
    if lh == 0 || low.is_empty() {
        return;
    }
    // (A blank row above it under a main band, on a tall screen.)
    let gap = if main.is_empty() { 0 } else { airy };
    let (ly, lh) = (y + gap, lh.saturating_sub(gap));
    if p.low.cards() > 0 {
        band(f, Band::Low, &[Col::Done, Col::Idle], b, &low[..carded], &p.low, (0, 0), bx, ly, bw, lh, texts, now);
        if p.fold > 0 {
            let lead = vec![seg(" ", "text"), seg(format!("+{} more", p.fold), sl::LABEL), seg("   ", "text")];
            chips_row(f, lead, &low[carded..], bx, ly + lh - 1, bw, now);
        }
    } else if p.fold > 0 {
        let mut lead = label(b, &[Col::Done, Col::Idle]);
        lead.push(seg("   ", "text"));
        chips_row(f, lead, &low, bx, ly, bw, now);
    }
}

/// A band's label: each of its states that has anyone, its glyph and name
/// in its colour and its count: ` ◉ NEEDS YOU  1   ◐ WORKING  3`.
fn label(b: &model::Board, cols: &[Col]) -> Vec<Seg> {
    let mut v = vec![seg(" ", "text")];
    for c in cols.iter().filter(|c| !b.col(**c).is_empty()) {
        if v.len() > 1 {
            v.push(seg("   ", "text"));
        }
        v.push(bold(format!("{} {}", c.glyph(), c.name()), c.hue()));
        v.push(seg(format!("  {}", b.col(*c).len()), DIM));
    }
    v
}

/// One band: its label row (and, scrolled, how many cards are above and
/// below), then its grid of cards from `ts` (a band's slots for every row,
/// its cards for the rows drawn).
#[allow(clippy::too_many_arguments)]
fn band<'t>(f: &mut Frame, kind: Band, cols: &[Col], b: &model::Board, ts: &[&Tile], g: &Grid, (above, below): (usize, usize), x: u16, y: u16, w: u16, h: u16, texts: &Texts<'t>, now: f64) {
    let li = f.lanes.len();
    let widest = g.per_row.iter().copied().max().unwrap_or(0) as u16;
    f.lanes.push(Lane { band: kind, x, y, w, h, cols: widest, rows: g.per_row.len() as u16 });
    let mut more = Vec::new();
    if above > 0 {
        more.push(format!("↑ {above}"));
    }
    if below > 0 {
        more.push(format!("↓ {below}"));
    }
    let right = if more.is_empty() { vec![] } else { vec![seg(format!("{} more ", more.join("  ")), sl::LABEL)] };
    if h > 0 {
        f.line(x, y, fit(usize::from(w), label(b, cols), right, None));
    }
    // Every slot, drawn or not.
    let mut i = 0;
    for (ri, &k) in g.per_row.iter().enumerate() {
        for (ci, (sx, sw)) in spans(k, w).into_iter().enumerate() {
            let key = ts[i + ci].agent.window_id.clone();
            f.order.push(key.clone());
            f.grid.push(Slot { key, lane: li, col: ci as u16, row: ri as u16, x: x + sx, w: sw });
        }
        i += k;
    }
    // The rows drawn.
    let end = y + h;
    let mut yy = y + 1;
    let mut i: usize = g.per_row[..g.off.min(g.per_row.len())].iter().sum();
    let sel = f.sel.clone();
    // Every card of the band in one form: its shortest row's
    // ([`card::body`]); the leftover rows only add lines.
    let mut form = usize::MAX;
    let mut fy = yy;
    for (vi, &rh) in g.heights.iter().enumerate() {
        let rh = rh.min(end.saturating_sub(fy));
        if g.per_row.get(g.off + vi).is_none() || rh == 0 {
            break;
        }
        form = form.min(usize::from(rh));
        fy += rh + 1;
    }
    for (vi, &rh) in g.heights.iter().enumerate() {
        let Some(&k) = g.per_row.get(g.off + vi) else { break };
        let rh = rh.min(end.saturating_sub(yy));
        if rh == 0 {
            break;
        }
        let row: Vec<&Tile> = ts[i..i + k].to_vec();
        let sp = spans(k, w);
        let text_of = |t: &Tile| texts(&t.target().window_id).or_else(|| texts(&t.agent.window_id));
        let bodies: Vec<card::Body> = row.iter().zip(&sp).map(|(t, (_, sw))| card::body(t, text_of(t), usize::from(*sw), usize::from(rh), form, now)).collect();
        let top = bodies.iter().map(|b| b.top.len()).max().unwrap_or(0);
        for ((t, (sx, sw)), body) in row.iter().zip(&sp).zip(bodies) {
            let cx = x + sx;
            let s = sel.as_deref() == Some(t.agent.window_id.as_str());
            let d = card::draw(t, body, usize::from(*sw), usize::from(rh), top, s);
            for (dy, r) in d.rows.into_iter().enumerate() {
                f.line(cx, yy + dy as u16, r);
            }
            for (ky, kid) in &d.kids {
                f.hits.push(Hit { x: cx, y: yy + ky, w: *sw, h: 1, target: go(kid), key: kid.window_id.clone(), kind: HitKind::Kid });
            }
            // (The card's own rows: its kids' rows are theirs.)
            let head = d.kids.first().map_or(rh, |k| k.0.min(rh));
            if head > 0 {
                f.hits.push(Hit { x: cx, y: yy, w: *sw, h: head, target: go(t.target()), key: t.agent.window_id.clone(), kind: HitKind::Card });
            }
            for p in d.pics {
                f.pics.push(Placed { x: cx + p.x, y: yy + p.y, ..p });
            }
        }
        i += k;
        yy += rh + 1;
    }
}

// ---------------------------------------------------------------- the strip

/// The landing strip, `rows` rows from `y` ([`super::strip`]): three, the
/// labels, the axis with a dot per landing, the letters under the dots; two,
/// the axis, then the letters with the labels between them.
#[allow(clippy::too_many_arguments)]
fn landing(f: &mut Frame, working: &[Tile], bx: u16, y: u16, bw: u16, rows: u16, opts: &Opts, now: f64) {
    let g = if bw >= 50 { GUTTER } else { 0 };
    let (x0, n) = (bx + g, bw - g);
    let nn = usize::from(n);
    // The labels: `now` from its cell, `1h` back from the end, the rest
    // centred on theirs; one that would touch the last is left out.
    let mut labels: Vec<(usize, &str)> = Vec::new();
    let mut used = 0usize;
    let late = working.iter().any(|t| matches!(t.agent.etr(now), Some(crate::progress::Etr::Left(s)) if s > 3600));
    for (i, (m, l)) in strip::TICKS.iter().enumerate() {
        let l = if i + 1 == strip::TICKS.len() && late { "1h+" } else { l };
        let c = usize::from(strip::cell(strip::per_mille(*m), n));
        let lw = dwidth(l);
        let at = if i == 0 { c } else if i + 1 == strip::TICKS.len() { (c + 1).saturating_sub(lw) } else { c.saturating_sub(lw / 2) };
        if at < used + usize::from(used > 0) || at + lw > nn {
            continue;
        }
        labels.push((at, l));
        used = at + lw;
    }
    // Where each lands, smoothed.
    let mut cells: Vec<(&'static str, Hue)> = vec![(pics::AXIS_GLYPH, pics::ROOM); nn];
    let ticks: Vec<u16> = strip::TICKS.iter().map(|(m, _)| strip::per_mille(*m)).collect();
    for &t in &ticks {
        if let Some(c) = cells.get_mut(usize::from(strip::cell(t, n))) {
            *c = (pics::TICK_GLYPH, "overlay1");
        }
    }
    let mut marks = Vec::new();
    let mut letters: Vec<(u16, u16, Seg)> = Vec::new();
    let mut unknown: Vec<Seg> = Vec::new();
    for t in working {
        let a = t.agent;
        let lt = a.letter.map(card::letter_text).unwrap_or_else(|| "·".into());
        let lseg = bold(lt.clone(), space_ink(t.space));
        let Some(e) = a.etr(now) else {
            unknown.push(lseg);
            // (Kept as it was: an ETR back next frame walks from there, not
            // straight to wherever it says.)
            f.landing.extend(opts.landing.iter().find(|l| l.key == a.window_id).cloned());
            continue;
        };
        let (want, hue) = match e {
            crate::progress::Etr::Over(_) => (0, "peach"),
            crate::progress::Etr::Left(s) => {
                let stale = a.progress_cell(now).is_some_and(|c| !sl::pct_ink(c, DIM).1);
                (strip::per_mille(s as f64 / 60.0), if stale { DIM } else { "blue" })
            }
        };
        let l = strip::settle(&a.window_id, want, n, &opts.landing, now);
        f.settling |= l.pm != want;
        let c = strip::cell(l.pm, n);
        cells[usize::from(c)] = (pics::MARK_GLYPH, hue);
        // (The picture's dot to a quarter cell: not sent again for every
        // second of countdown.)
        let q = 4 * u32::from(n.max(1));
        let pm = ((u32::from(l.pm) * q + 500) / 1000 * 1000 / q) as u16;
        marks.push((pm, Ink::Pal(hue)));
        letters.push((c, dwidth(&lt) as u16, lseg));
        f.landing.push(l);
    }
    let mut axis: Vec<Seg> = Vec::new();
    for (g, h) in cells {
        match axis.last_mut() {
            Some(s) if s.fg == Ink::Pal(h) => s.text.push_str(g),
            _ => axis.push(seg(g, h)),
        }
    }
    let ay = if rows >= 3 { y + 1 } else { y };
    let ly = ay + 1;
    if g > 0 {
        f.line(bx, y, vec![seg("LANDING", sl::LABEL)]);
    }
    f.line(x0, ay, axis);
    f.pics.push(Placed { x: x0, y: ay, w: n, h: 1, pic: Pic::Axis { ticks, marks } });
    // The letters under their dots; on two rows the labels between them.
    let at = strip::spread(&letters.iter().map(|(c, w, _)| (*c, *w)).collect::<Vec<_>>(), n);
    let mut items: Vec<(u16, u16, Seg)> = letters.iter().zip(&at).map(|((_, w, s), a)| (*a, *w, s.clone())).collect();
    let label_items: Vec<(u16, u16, Seg)> = labels.iter().map(|(a, l)| (*a as u16, dwidth(l) as u16, seg(*l, sl::LABEL))).collect();
    if rows >= 3 {
        f.line(x0, y, pack(label_items));
    } else {
        for l in label_items {
            if items.iter().all(|(a, w, _)| l.0 + l.1 < *a || a + w < l.0) {
                items.push(l);
            }
        }
    }
    f.line(x0, ly, pack(items));
    if g > 0 && !unknown.is_empty() {
        // (No ETR to place: `?` and their letters, as many as fit.)
        let mut v = vec![seg("? ", sl::LABEL)];
        for s in unknown {
            v.push(s);
            v.push(seg(" ", "text"));
        }
        f.line(bx, ly, clip_segs(v, usize::from(g - 1)));
    }
}

/// Items at their cells (x, width, segment) as one row, left to right; one
/// that would overlap the last is left out.
fn pack(mut items: Vec<(u16, u16, Seg)>) -> Vec<Seg> {
    items.sort_by_key(|i| i.0);
    let mut row: Vec<Seg> = Vec::new();
    let mut used = 0u16;
    for (x, w, s) in items {
        if x < used {
            continue;
        }
        row.push(seg(" ".repeat(usize::from(x - used)), "text"));
        row.push(s);
        used = x + w;
    }
    row
}

// ---------------------------------------------------------------- the rest

/// NEXT MOVE: the most urgent question, two rows on its colour's tint.
fn banner(f: &mut Frame, t: &Tile, n: usize, bx: u16, y: u16, bw: u16, now: f64) {
    let a = t.agent;
    let hue = t.mood.hue();
    let tint = Ink::Mix(hue, 16);
    let w = usize::from(bw);
    let q = card::words(t, None, now);
    let verb = match t.mood {
        Mood::Failed => " failed: ",
        _ if t.target().prompt_up => " wants permission: ",
        _ => " asks: ",
    };
    let mut left = vec![bold(" NEXT MOVE  ", hue), card::letter_seg(a, space_ink(t.space)), seg(format!("{} ", a.harness.glyph()), a.harness.hue()), bold(sl::short_title(a), "text")];
    if !q.is_empty() {
        left.push(seg(verb, DIM));
        left.push(seg(format!("“{q}”"), "text"));
    }
    let sel = f.sel.as_deref() == Some(a.window_id.as_str());
    let right = if sel { vec![bold(" ⏎ go ", hue)] } else { vec![] };
    let r1 = fit(w, left, right, None);
    let wait = crate::text::ago(t.need.map_or(a.since, |nd| nd.agent.since.or(a.since)), now);
    let mut meta: Vec<String> = Vec::new();
    if let Some(sp) = t.space.map(crate::view::Space::label).filter(|s| !s.is_empty()) {
        meta.push(sp);
    }
    // (Its project: on this line under the title, never in the title.)
    if let Some(p) = sl::project_of(a) {
        meta.push(p);
    }
    if !wait.is_empty() {
        meta.push(format!("{} {wait}", if t.mood == Mood::Failed { "failed" } else { "waiting" }));
    }
    let more = if n > 1 { vec![seg(format!("+{} more need{} you ", n - 1, if n == 2 { "s" } else { "" }), DIM)] } else { vec![] };
    let r2 = fit(w, vec![seg(" ".repeat(12), "text"), seg(meta.join(" · "), DIM)], more, None);
    let tinted = |v: Vec<Seg>| v.into_iter().map(|s| Seg { bg: Some(s.bg.unwrap_or(tint)), ..s }).collect::<Vec<_>>();
    f.line(bx, y, tinted(r1));
    f.line(bx, y + 1, tinted(r2));
    f.hits.push(Hit { x: bx, y, w: bw, h: 2, target: go(t.target()), key: a.window_id.clone(), kind: HitKind::Banner });
}

/// Folded agents as one line of chips after `lead`: `letter title` (a
/// finished one with its age), ` · ` between, the rest `+N` (still a letter
/// away).
fn chips_row(f: &mut Frame, lead: Vec<Seg>, ts: &[&Tile], bx: u16, y: u16, bw: u16, now: f64) {
    let w = usize::from(bw);
    let mut row = lead;
    let more_w = 6;
    let mut hits = Vec::new();
    for (i, t) in ts.iter().enumerate() {
        let a = t.agent;
        let done = t.mood == Mood::Done;
        // (Past the letter pool, no `·` mark: the separator is one already.)
        let mut chip = if a.letter.is_some() { vec![card::letter_seg(a, space_ink(t.space))] } else { Vec::new() };
        // (One line: the title alone, as on the sidebar's folded lines.)
        chip.push(seg(clip(&sl::short_title(a), 32), if done { "sub" } else { DIM }));
        if done {
            let ag = crate::text::ago(a.since, now);
            if !ag.is_empty() {
                chip.push(seg(format!(" {ag}"), DIM));
            }
        }
        let sep = if i > 0 { vec![seg(" · ", "overlay")] } else { Vec::new() };
        let rest = ts.len() - i - 1;
        let room = w.saturating_sub(if rest > 0 { more_w } else { 0 });
        if width(&row) + width(&sep) + width(&chip) > room {
            row = fit(w.saturating_sub(more_w), row, vec![], None);
            row.push(seg(format!("{:>more_w$}", format!("+{}", ts.len() - i)), sl::LABEL));
            break;
        }
        row.extend(sep);
        hits.push((width(&row) as u16, width(&chip) as u16, go(a), a.window_id.clone()));
        row.extend(chip);
    }
    f.line(bx, y, fit(w, row, vec![], None));
    for (x, cw, target, key) in hits {
        if x < bw && y < f.height {
            f.hits.push(Hit { x: bx + x, y, w: cw.min(bw - x), h: 1, target, key, kind: HitKind::Chip });
        }
    }
}

/// Every lettered agent (kids too) and shell of `p`, and where its letter
/// goes.
fn letters(p: &ViewModel) -> Vec<(Letter, Target)> {
    let mut out: Vec<(Letter, Target)> = Vec::new();
    let agents = p.agents().chain(&p.pinned).chain(&p.desk).chain(p.needs.iter().map(|n| &n.agent)).flat_map(|a| std::iter::once(a).chain(&a.nested));
    for a in agents {
        if let Some(l) = a.letter {
            if !out.iter().any(|(k, _)| *k == l) {
                out.push((l, go(a)));
            }
        }
    }
    for s in p.spaces.iter().flat_map(|s| s.plain.iter()).filter(|s| !s.home) {
        if let Some(l) = s.letter {
            if !out.iter().any(|(k, _)| *k == l) {
                out.push((l, Target::Shell { win: s.window_id.clone(), session: s.session.clone() }));
            }
        }
    }
    out
}

/// The header: ` OVERVIEW` on the left; the summary pills (each state's
/// count on its tint) and the clock (or why the last jump failed) on the
/// right, pills dropped from the right until it fits.
fn header(b: &model::Board, w: usize, opts: &Opts) -> Vec<Seg> {
    let n = |c: Col| b.col(c).len();
    let mut pills: Vec<(String, Hue)> = Vec::new();
    if n(Col::Needs) > 0 {
        pills.push((format!("◉ {} need{} you", n(Col::Needs), if n(Col::Needs) == 1 { "s" } else { "" }), "yellow"));
    }
    if n(Col::Working) > 0 {
        pills.push((format!("◐ {} working", n(Col::Working)), "blue"));
    }
    if n(Col::Done) > 0 {
        pills.push((format!("✓ {} done", n(Col::Done)), "green"));
    }
    if n(Col::Idle) > 0 {
        pills.push((format!("○ {} idle", n(Col::Idle)), "overlay2"));
    }
    if !b.parked.is_empty() {
        pills.push((format!("▪ {} parked", b.parked.len()), "overlay2"));
    }
    let tail = || -> Vec<Seg> {
        match opts.msg.as_deref().filter(|m| !m.is_empty()) {
            Some(m) => vec![bold("  ✕ ", "red"), seg(format!("{m} "), "red")],
            None if !opts.clock.is_empty() => vec![seg(format!("   {} ", opts.clock), "overlay2")],
            None => vec![seg(" ", "text")],
        }
    };
    let left = vec![bold("  OVERVIEW", "text")];
    for k in (0..=pills.len()).rev() {
        let mut right: Vec<Seg> = Vec::new();
        for (p, hue) in &pills[..k] {
            right.push(seg(" ", "text"));
            right.push(on(format!(" {p} "), *hue, Ink::Mix(hue, 16)));
        }
        right.extend(tail());
        if width(&left) + width(&right) <= w {
            return fit(w, left, right, None);
        }
    }
    clip_segs(fit(w.max(width(&left) + width(&tail())), left, tail(), None), w)
}

/// The keys: `a-z go   / route   ⏎ open   ←→↑↓ ⇥ move   ⇧X clean up   esc
/// close` (⇧X only while something is proven orphaned; the LEFTOVERS label
/// says it too), the later ones dropped first when narrow (esc stays).
fn footer(w: usize, clean: bool) -> Vec<Seg> {
    let mut items = vec![("a-z", "go"), ("/", "route"), ("⏎", "open"), ("←→↑↓ ⇥", "move")];
    if clean {
        items.push(("⇧X", "clean up"));
    }
    items.push(("esc", "close"));
    let item = |(k, t): (&str, &str)| vec![bold(k.to_string(), "blue"), seg(format!(" {t}   "), "overlay2")];
    for keep in (1..=items.len()).rev() {
        let mut chosen: Vec<(&str, &str)> = items[..keep - 1].to_vec();
        chosen.push(items[items.len() - 1]);
        let v: Vec<Seg> = std::iter::once(seg(" ", "text")).chain(chosen.into_iter().flat_map(item)).collect();
        if width(&v) <= w {
            return v;
        }
    }
    Vec::new()
}

/// The prompt's text on its one line: a newline shown `↵`, a tab `⇥`, any
/// other control character `·` (the text itself is sent as is).
pub fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\r' => '↵',
            '\t' => '⇥',
            c if c.is_control() => '·',
            c => c,
        })
        .collect()
}

/// The tail of `s` that fits `w` cells, `…` in front when cut.
fn tail(s: &str, w: usize) -> String {
    if dwidth(s) <= w {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = crate::text::char_width(c);
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(c);
    }
    std::iter::once('…').chain(out.into_iter().rev()).collect()
}

/// The bottom row ([`Bottom`]): the keys with the MACHINE line on the
/// right, or the `/` prompt, a route in flight, ⇧X's question, an outcome.
fn bottom(f: &mut Frame, content: &Content, b: &Bottom, x: u16, y: u16, bw: u16) {
    let w = usize::from(bw);
    let row = match b {
        Bottom::Keys => {
            let m = content.machine.text();
            let right = if m.is_empty() { vec![] } else { vec![seg(format!("{m} "), if content.machine.hot() { "peach" } else { "overlay2" })] };
            let clean = content.left.as_ref().is_some_and(|l| !l.clean.is_empty());
            let keys = footer(w.saturating_sub(width(&right) + 1), clean);
            fit(w, keys, right, None)
        }
        Bottom::Prompt(t) => {
            let hint = vec![seg("⏎ route · esc cancel ", "overlay2")];
            let room = w.saturating_sub(width(&hint) + 5);
            fit(w, vec![bold(" / ", "blue"), seg(tail(&one_line(t), room), "text"), seg("▏", "blue")], hint, None)
        }
        Bottom::Routing(t) => {
            let hint = vec![seg("routing… ", "blue")];
            let room = w.saturating_sub(width(&hint) + 4);
            fit(w, vec![bold(" / ", DIM), seg(tail(&one_line(t), room), DIM)], hint, None)
        }
        Bottom::Confirm(items) => {
            let n = items.len();
            let names: Vec<&str> = items.iter().map(|(_, n)| n.as_str()).collect();
            let q = format!("clean up {n} orphan pty{}: {}?", if n == 1 { "" } else { "s" }, names.join(", "));
            let right = vec![bold("y", "blue"), seg(" yes   ", "overlay2"), bold("n", "blue"), seg(" no ", "overlay2")];
            fit(w, vec![bold(" ⇧X ", "yellow"), seg(q, "text")], right, None)
        }
        Bottom::Cleaning(n) => fit(w, vec![bold(" ⇧X ", DIM), seg(format!("cleaning {n} leftover{}…", if *n == 1 { "" } else { "s" }), "blue")], vec![], None),
        Bottom::Said(tone, s) => {
            let (g, hue) = match tone {
                Tone::Good => (" ✓ ", "green"),
                Tone::Warn => (" ◷ ", "peach"),
                Tone::Bad => (" ✕ ", "red"),
            };
            fit(w, vec![bold(g, hue), seg(one_line(s), hue)], vec![], None)
        }
    };
    f.line(x, y, row);
}

/// The LEFTOVERS box's rows on a screen `height` tall: none on a tiny one
/// or before they were first read; one (the label, the items inline)
/// below [`AIRY_H`]; else the label and a row per item, at most
/// [`LEFT_MAX`].
fn left_rows(l: Option<&crate::overview::leftovers::Summary>, height: u16) -> u16 {
    let Some(l) = l.filter(|_| height >= 10) else { return 0 };
    let n = l.rows.len() as u16;
    if height < AIRY_H || n == 0 {
        1
    } else {
        1 + n.min(LEFT_MAX)
    }
}

/// The most item rows the LEFTOVERS box takes.
pub const LEFT_MAX: u16 = 3;

/// LEFTOVERS, `h` rows from `y`: ` ◌ LEFTOVERS  2   things no open tab
/// owns` and on the right the live ptys and ⇧X; then a row per item (one
/// row: the items inline after the label).
fn leftovers(f: &mut Frame, l: Option<&crate::overview::leftovers::Summary>, x: u16, y: u16, bw: u16, h: u16) {
    let w = usize::from(bw);
    let mut left = vec![seg(" ", "text"), bold("◌ LEFTOVERS", "overlay2")];
    let Some(l) = l else {
        left.push(seg("  ?", DIM));
        f.line(x, y, fit(w, left, vec![], None));
        return;
    };
    left.push(seg(if l.rows.is_empty() { "  none".to_string() } else { format!("  {}", l.rows.len()) }, DIM));
    let shown = usize::from(h.saturating_sub(1));
    let more = if h > 1 { l.rows.len().saturating_sub(shown) } else { 0 };
    let mut count = format!("{} pty{} in {}", l.live_ptys, if l.live_ptys == 1 { "" } else { "s" }, crate::overview::leftovers::PTY_SESSION);
    if l.busy_ptys > 0 {
        count.push_str(&format!(" · {} busy", l.busy_ptys));
    }
    let more_s = (more > 0).then(|| format!("+{more} more"));
    let x_s: Vec<Seg> = if l.clean.is_empty() { vec![seg(" ", "text")] } else { vec![seg("   ", "text"), bold("⇧X", "blue"), seg(" clean up ", "overlay2")] };
    let tagline = h > 1;
    if h == 1 {
        // The items inline: `pty x (why) · claude y (why)`.
        for (i, it) in l.rows.iter().enumerate() {
            left.push(seg(if i == 0 { "   " } else { " · " }, "overlay"));
            left.push(seg(it.what.clone(), "text"));
            let why = if it.clean { "⇧X cleans it" } else { it.why.as_str() };
            left.push(seg(format!(" ({why})"), DIM));
        }
    }
    // Narrow: the tagline goes first, then the pty count, then ⇧X; the
    // items and `+N more` stay.
    let build = |tag: bool, cnt: bool, xs: bool| -> (Vec<Seg>, Vec<Seg>) {
        let mut lt = left.clone();
        if tag {
            lt.push(seg("   things no open tab owns", DIM));
        }
        let parts: Vec<String> = [cnt.then(|| count.clone()), more_s.clone()].into_iter().flatten().collect();
        let mut rt = if parts.is_empty() { vec![] } else { vec![seg(parts.join(" · "), DIM)] };
        if xs {
            rt.extend(x_s.clone());
        } else {
            rt.push(seg(" ", "text"));
        }
        (lt, rt)
    };
    let (lt, rt) = [(tagline, true, true), (false, true, true), (false, false, true), (false, false, false)]
        .into_iter()
        .map(|(a, b, c)| build(a, b, c))
        .find(|(lt, rt)| width(lt) + width(rt) <= w)
        .unwrap_or_else(|| build(false, false, false));
    f.line(x, y, fit(w, lt, rt, None));
    if h == 1 {
        return;
    }
    for (i, it) in l.rows.iter().take(shown).enumerate() {
        let lead = vec![seg("   ▸ ", "overlay2"), seg(it.what.clone(), "text"), seg(format!("   {}", it.detail), DIM)];
        let why = if it.clean { vec![seg("⇧X cleans it ", "blue")] } else { vec![seg(format!("{} ", it.why), DIM)] };
        f.line(x, y + 1 + i as u16, fit(w, lead, why, None));
    }
}

// ---------------------------------------------------------------- painting

/// Draw `f` into `buf` (its area the frame's size), the glyph fallback.
pub fn paint(f: &Frame, buf: &mut Buffer) {
    let area = buf.area;
    let canvas = Ink::Canvas.color();
    buf.set_style(area, Style::default().fg(crate::palette::color("text")).bg(canvas));
    for l in &f.lines {
        if l.y < area.height && l.x < area.width {
            let segs = clip_segs(l.segs.clone(), usize::from(area.width - l.x));
            sl::put(buf, usize::from(l.x), area.y + l.y, &segs, canvas);
        }
    }
}

/// [`paint`] with the picture layer on: every cell under a picture blanked
/// to its ground (the picture goes over it).
pub fn paint_pics(f: &Frame, buf: &mut Buffer) {
    paint(f, buf);
    let area = buf.area;
    for p in &f.pics {
        for y in p.y..p.y.saturating_add(p.h).min(area.height) {
            for x in p.x..p.x.saturating_add(p.w).min(area.width) {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_symbol(" ");
                }
            }
        }
    }
}

/// The PRESSED look over `f` already painted into `buf`: what is being gone
/// to, until it is done. `hit`'s cells get [`PRESSED_BG`] for their ground
/// (the sidebar's press); with none (a letter with no card here) the bottom
/// row says it.
pub fn press(hit: Option<&Hit>, buf: &mut Buffer) {
    let Some(h) = hit else { return last_row(buf, "going there…") };
    let cells = |b: &Buffer| -> Vec<(u16, u16)> {
        (h.y..h.y.saturating_add(h.h).min(b.area.height)).flat_map(|y| (h.x..h.x.saturating_add(h.w).min(b.area.width)).map(move |x| (x, y))).collect()
    };
    // (Its ground: what its last cell wears.)
    let Some(ground) = cells(buf).last().map(|&p| buf[p].bg) else { return };
    for p in cells(buf) {
        if buf[p].bg == ground {
            buf[p].bg = crate::palette::color(PRESSED_BG);
        }
    }
}

/// `text` alone on `buf`'s last row, for what comes after the last frame.
pub fn last_row(buf: &mut Buffer, text: &str) {
    let a = buf.area;
    if a.height == 0 {
        return;
    }
    let (y, w) = (a.bottom() - 1, usize::from(a.width));
    buf.set_style(ratatui::layout::Rect::new(a.x, y, a.width, 1), Style::reset());
    buf.set_stringn(a.x, y, format!("{:w$}", format!("   {text}")), w,
        Style::default().fg(crate::palette::color("blue")).bg(Ink::Canvas.color()));
}

/// A pressed card's ground.
const PRESSED_BG: &str = "surface2";

/// A buffer as plain text lines (the cells under a wide glyph skipped, as a
/// terminal shows them): the frames for review, `--once --plain`.
pub fn plain(buf: &Buffer) -> Vec<String> {
    crate::menu::render::dump(buf, false)
}
