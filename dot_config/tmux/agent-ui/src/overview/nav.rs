//! Moving around the Deck: the selection (a card's key, so it holds
//! across redraws), the keys, the clicks. Pure but for [`Effects`].
//!
//! Everything resolves against the frame ON SCREEN ([`Shown`]), never one
//! laid out but not painted yet: a key or a press was aimed at what he saw.
//!
//! - ← → ↑ ↓: the card beside, above, below as the grid is drawn
//!   ([`neighbour`]); ↑ ↓ off a band's edge, into the band on that side;
//!   ← → stop at a row's end. The next frame scrolls it into view.
//! - A letter (`;` + a letter for an overflow one): selects that agent's
//!   card; when it has none (an idle agent, a kid, a shell), goes straight
//!   there.
//! - ⇥ / ⇧⇥: the next / previous card, wrapping.
//! - ⏎, or a press on a card, a kid's row or an idle chip: close and go there
//!   ([`Effects::go`]). A press on what only just moved under the pointer
//!   ([`crate::answer::SETTLE`]) does nothing. A go that fails stays open
//!   and says why on the header.
//! - esc, ^C, and ⌥W ⇥ (the key that opened it): close. ⌥W + a letter:
//!   straight to that agent. Space does nothing.
//! - A paste (a burst of printable keys) does nothing ([`Nav::handle`]).

use super::card::letter_text;
use super::render::{Frame, Slot};
use crate::menu::keys::Key;
use crate::menu::letters::Letter;
use crate::review::view::{LEFT, RIGHT};
use crate::sidebar::layout::Target;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What a key does beyond the selection.
pub trait Effects {
    /// Go to `t`; Err says why it could not.
    fn go(&mut self, t: &Target) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// How long a target must have sat under the pointer for a press there to
/// count (the sidebar's, [`crate::answer::SETTLE`]).
pub const SETTLE: Duration = crate::answer::SETTLE;

/// The frames that reached the screen, newest last: the one input resolves
/// against, and the ones before it as far back as [`Shown::settled`] needs.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    frames: VecDeque<(Instant, Frame)>,
}

impl Shown {
    /// `f` reached the screen at `now`. (The first one arrived under no
    /// pointer: it counts as settled at once.)
    pub fn show(&mut self, f: Frame, now: Instant) {
        let at = if self.frames.is_empty() { now.checked_sub(SETTLE).unwrap_or(now) } else { now };
        self.frames.push_back((at, f));
        let cut = now.checked_sub(SETTLE).unwrap_or(now);
        while self.frames.len() > 1 && self.frames.get(1).is_some_and(|(t, _)| *t <= cut) {
            self.frames.pop_front();
        }
    }

    /// The frame on screen.
    pub fn frame(&self) -> Option<&Frame> {
        self.frames.back().map(|(_, f)| f)
    }

    /// A press at (x, y) at `now` lands on what has been there for the
    /// whole guard window.
    pub fn settled(&self, x: u16, y: u16, now: Instant) -> bool {
        let Some(cur) = self.frame() else { return false };
        let t = cur.target(x, y);
        let cut = now.checked_sub(SETTLE).unwrap_or(now);
        let Some(from) = self.frames.iter().rposition(|(at, _)| *at <= cut) else { return false };
        self.frames.iter().skip(from).all(|(_, f)| f.target(x, y) == t)
    }
}

/// The overview's input state.
#[derive(Debug, Clone, Default)]
pub struct Nav {
    /// The selected card's key.
    pub sel: Option<String>,
    /// ⌥W pressed: the next key is ⇥ (close) or a letter (go).
    armed: bool,
    /// `;` pressed: the next letter is an overflow one.
    overflow: bool,
    /// Why the last go failed: on the header line until the next key.
    pub msg: Option<String>,
    /// When the last printable keys came ([`Nav::handle`]'s paste guard)...
    recent: VecDeque<Instant>,
    /// ...and until when a paste in progress is swallowed.
    burst_until: Option<Instant>,
}

/// More printable keys than this within [`BURST`]: a paste.
pub const BURST_KEYS: usize = 2;
pub const BURST: Duration = Duration::from_millis(30);

impl Nav {
    /// The selection the PAINTED frame `f` shows (its own, or its default
    /// when the one asked for is gone). Call it with the frame being
    /// painted, never one that may not reach the screen.
    pub fn settle(&mut self, f: &Frame) {
        self.sel.clone_from(&f.sel);
    }

    /// The keys of one read, against the frame on screen, at `now` → true to
    /// close the overview. A PASTE (more than [`BURST_KEYS`] printable keys
    /// within [`BURST`], in this read and the ones just before) is
    /// swallowed, its printable keys and any more until it stops: a stray
    /// paste must not jump to whatever agent its letters name.
    pub fn handle(&mut self, keys: &[Key], shown: &Shown, now: Instant, fx: &mut dyn Effects) -> bool {
        let printable = |k: &Key| matches!(k, Key::Char(c) if *c != LEFT && *c != RIGHT && !c.is_control());
        let n = keys.iter().filter(|k| printable(k)).count();
        self.recent.retain(|t| now.saturating_duration_since(*t) < BURST);
        let burst = n + self.recent.len() > BURST_KEYS || self.burst_until.is_some_and(|u| now < u);
        self.recent.extend(std::iter::repeat_n(now, n));
        if burst && n > 0 {
            self.burst_until = Some(now + BURST);
        }
        keys.iter().any(|k| !(burst && printable(k)) && self.act(*k, shown, now, fx))
    }

    /// One key → true to close.
    pub fn act(&mut self, key: Key, shown: &Shown, now: Instant, fx: &mut dyn Effects) -> bool {
        let Some(f) = shown.frame() else {
            return matches!(key, Key::Esc | Key::CtrlC);
        };
        self.msg = None;
        if let Key::Mouse(m) = key {
            self.armed = false;
            self.overflow = false;
            return m.is_click() && shown.settled(m.col, m.row, now) && self.click(m.col, m.row, f, fx);
        }
        let letter = |c: char, overflow: bool| {
            let c = c.to_ascii_lowercase();
            if overflow { Letter::Overflow(c) } else { Letter::Single(c) }
        };
        if self.armed {
            return match key {
                Key::Tab => true,
                Key::Char(';') if !self.overflow => {
                    self.overflow = true;
                    false
                }
                Key::Char(c) if c.is_ascii_alphabetic() => {
                    let l = letter(c, std::mem::take(&mut self.overflow));
                    self.armed = false;
                    self.go_letter(l, f, fx)
                }
                Key::AltW => {
                    self.overflow = false;
                    false
                }
                _ => {
                    (self.armed, self.overflow) = (false, false);
                    false
                }
            };
        }
        if std::mem::take(&mut self.overflow) {
            return match key {
                Key::Char(c) if c.is_ascii_alphabetic() => self.letter_key(letter(c, true), f, fx),
                _ => false,
            };
        }
        match key {
            Key::CtrlC | Key::Esc => true,
            Key::AltW => {
                self.armed = true;
                false
            }
            Key::Enter => self.enter(f, fx),
            Key::Up => self.step(Dir::Up, f),
            Key::Down => self.step(Dir::Down, f),
            Key::Char(LEFT) => self.step(Dir::Left, f),
            Key::Char(RIGHT) => self.step(Dir::Right, f),
            Key::Tab => self.cycle(1, f),
            Key::BackTab => self.cycle(-1, f),
            Key::Char(';') => {
                self.overflow = true;
                false
            }
            Key::Char(c) if c.is_ascii_alphabetic() => self.letter_key(letter(c, false), f, fx),
            _ => false,
        }
    }

    /// A letter typed: its agent's card selected when it has one (drawn or
    /// scrolled out); else straight there.
    fn letter_key(&mut self, l: Letter, f: &Frame, fx: &mut dyn Effects) -> bool {
        if let Some(Target::Go { win, .. }) = f.letter(l) {
            if f.place(win).is_some() {
                self.sel = Some(win.clone());
                return false;
            }
        }
        self.go_letter(l, f, fx)
    }

    /// Straight to the agent holding `l` (the view's, drawn or not).
    fn go_letter(&mut self, l: Letter, f: &Frame, fx: &mut dyn Effects) -> bool {
        match f.letter(l).cloned() {
            Some(t) => self.enter_target(&t, fx),
            None => {
                self.msg = Some(format!("nothing on {}", letter_text(l)));
                false
            }
        }
    }

    /// ⏎: the selected card's target.
    fn enter(&mut self, f: &Frame, fx: &mut dyn Effects) -> bool {
        let t = self.sel.as_deref().and_then(|k| f.hits.iter().find(|h| h.key == k && f.place(&h.key).is_some())).map(|h| h.target.clone());
        match t {
            Some(t) => self.enter_target(&t, fx),
            None => false,
        }
    }

    fn enter_target(&mut self, t: &Target, fx: &mut dyn Effects) -> bool {
        match fx.go(t) {
            Ok(()) => true,
            Err(e) => {
                self.msg = Some(e);
                false
            }
        }
    }

    /// A press at (x, y): ⏎ on the hit there.
    fn click(&mut self, x: u16, y: u16, f: &Frame, fx: &mut dyn Effects) -> bool {
        let Some(h) = f.hit_at(x, y) else { return false };
        if f.place(&h.key).is_some() {
            self.sel = Some(h.key.clone());
        }
        let t = h.target.clone();
        self.enter_target(&t, fx)
    }

    /// An arrow: the [`neighbour`] that way (none: stay). No selection yet:
    /// the first card.
    fn step(&mut self, d: Dir, f: &Frame) -> bool {
        let Some(s) = self.sel.as_deref().and_then(|k| f.slot(k)) else {
            self.sel = f.order.first().cloned();
            return false;
        };
        if let Some(k) = neighbour(f, s, d) {
            self.sel = Some(k);
        }
        false
    }

    /// ⇥: every card, lane by lane and row by row, wrapping; `by` steps
    /// from the selection.
    fn cycle(&mut self, by: i32, f: &Frame) -> bool {
        let ring: Vec<&String> = f.order.iter().collect();
        if ring.is_empty() {
            return false;
        }
        let at = self.sel.as_deref().and_then(|k| ring.iter().position(|r| *r == k));
        let n = ring.len() as i32;
        let to = match at {
            Some(i) => ring[(i as i32 + by).rem_euclid(n) as usize],
            None if by > 0 => ring[0],
            None => ring[ring.len() - 1],
        };
        self.sel = Some(to.clone());
        false
    }
}

/// The card next to `s` going `d`, as the grid is drawn: ← → the one beside
/// it in its row (none at the row's end); ↑ ↓ in the row above or below
/// (past its band's edge, the last or first row of the band on that side),
/// the card whose cells across are nearest its own (rows of fewer cards
/// have wider ones: the one under its middle).
pub fn neighbour(f: &Frame, s: &Slot, d: Dir) -> Option<String> {
    let in_row = |lane: usize, row: u16| f.grid.iter().filter(move |o| o.lane == lane && o.row == row);
    match d {
        Dir::Left => s.col.checked_sub(1).and_then(|c| in_row(s.lane, s.row).find(|o| o.col == c)).map(|o| o.key.clone()),
        Dir::Right => in_row(s.lane, s.row).find(|o| o.col == s.col + 1).map(|o| o.key.clone()),
        Dir::Up | Dir::Down => {
            let rows = |l: usize| f.lanes.get(l).map_or(0, |l| l.rows);
            let (lane, row) = if d == Dir::Up {
                match s.row.checked_sub(1) {
                    Some(r) => (s.lane, r),
                    None => {
                        let l = (0..s.lane).rev().find(|&l| rows(l) > 0)?;
                        (l, rows(l) - 1)
                    }
                }
            } else if s.row + 1 < rows(s.lane) {
                (s.lane, s.row + 1)
            } else {
                ((s.lane + 1..f.lanes.len()).find(|&l| rows(l) > 0)?, 0)
            };
            // (Twice the middle: whole cells.)
            let mid = |o: &Slot| 2 * u32::from(o.x) + u32::from(o.w);
            in_row(lane, row).min_by_key(|o| (mid(o).abs_diff(mid(s)), o.col)).map(|o| o.key.clone())
        }
    }
}
