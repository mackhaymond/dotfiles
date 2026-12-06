//! Moving around the overview: the selection (a [`Hit::key`], so it holds
//! across redraws), the keys, the clicks. Pure but for [`Effects`].
//!
//! Everything resolves against the frame ON SCREEN ([`Shown`]), never one
//! laid out but not painted yet: a key or a press was aimed at what he saw.
//!
//! - ↑ ↓ ← →: the nearest card, kid row or line that way (in its column
//!   for ↑ ↓, its rows for ← →, first).
//! - A letter (`;` + a letter for an overflow one) is always an AGENT (or
//!   shell): it selects that card when it is drawn; when it is not (counted
//!   in a `… N more`), it goes straight there. There is no h j k l and no q.
//! - ⇥ / ⇧⇥: the first card of the next / previous region.
//! - ⏎, or a press on a card: close and go there ([`Effects::go`]). A press
//!   on a card that only just moved under the pointer
//!   ([`crate::answer::SETTLE`]) does nothing: it was aimed at what was
//!   there before (the sidebar's rule, [`Shown::settled`]).
//! - esc, ^C, and ⌥W ⇥ (the key that opened it, again): close, nothing
//!   done. ⌥W + a letter: straight to that agent, from the view, drawn or
//!   not, as ⌥W + letter does everywhere else.
//! - `/`: reserved for the route line (a later part): nothing, not even a
//!   beep.

use super::render::{Frame, Hit, NEEDS_KEY};
use crate::menu::keys::Key;
use crate::menu::letters::Letter;
use crate::review::view::{LEFT, RIGHT};
use crate::sidebar::layout::Target;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What a key does beyond the selection.
pub trait Effects {
    /// Go to `t` (a [`Target::Go`], `Shell`, `Session`, `Pending` or
    /// `Held`); Err says why it could not.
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
        // Keep the newest frame at or before the guard window and every one
        // after it.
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
    /// whole guard window: every frame shown since `now - SETTLE`, and the
    /// one on screen just before, put the same target at that cell.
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
    /// The selected hit's key.
    pub sel: Option<String>,
    /// ⌥W pressed: the next key is ⇥ (close) or a letter (go).
    armed: bool,
    /// `;` pressed (alone, or after ⌥W): the next letter is an overflow one.
    overflow: bool,
    /// Why the last go failed: on the header line until the next key.
    pub msg: Option<String>,
}

impl Nav {
    /// Keep the selection on something drawn: the same key if it still is,
    /// else the first NEEDS YOU row (someone needs him: ⏎ at once goes
    /// there), else `here` (the client's own window), else the first asking
    /// card, else the first hit.
    pub fn settle(&mut self, f: &Frame, here: Option<&str>) {
        if self.sel.as_deref().is_some_and(|k| f.hit(k).is_some()) {
            return;
        }
        let need = f.hits.iter().find(|h| h.key.starts_with(NEEDS_KEY));
        let ask = f.hits.iter().find(|h| h.asks);
        self.sel = need.or_else(|| here.and_then(|w| f.hit(w))).or(ask).or(f.hits.first()).map(|h| h.key.clone());
    }

    fn cur<'f>(&self, f: &'f Frame) -> Option<&'f Hit> {
        self.sel.as_deref().and_then(|k| f.hit(k))
    }

    /// The keys of one read, against the frame on screen, at `now` → true to
    /// close the overview.
    pub fn handle(&mut self, keys: &[Key], shown: &Shown, now: Instant, fx: &mut dyn Effects) -> bool {
        keys.iter().any(|k| self.act(*k, shown, now, fx))
    }

    /// One key → true to close.
    pub fn act(&mut self, key: Key, shown: &Shown, now: Instant, fx: &mut dyn Effects) -> bool {
        let Some(f) = shown.frame() else {
            return matches!(key, Key::Esc | Key::CtrlC);
        };
        // (A message lasts until the next key.)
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
                // (⌥W again: still armed.)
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
            Key::Esc | Key::CtrlC => true,
            Key::AltW => {
                self.armed = true;
                false
            }
            Key::Enter => self.enter(f, fx),
            Key::Up => self.step(Dir::Up, f),
            Key::Down => self.step(Dir::Down, f),
            Key::Char(LEFT) => self.step(Dir::Left, f),
            Key::Char(RIGHT) => self.step(Dir::Right, f),
            Key::Tab => self.region(1, f),
            Key::BackTab => self.region(-1, f),
            Key::Home => {
                self.sel = f.hits.first().map(|h| h.key.clone());
                false
            }
            Key::End => {
                self.sel = f.hits.last().map(|h| h.key.clone());
                false
            }
            // Reserved for the route line.
            Key::Char('/') => false,
            Key::Char(';') => {
                self.overflow = true;
                false
            }
            Key::Char(c) if c.is_ascii_alphabetic() => self.letter_key(letter(c, false), f, fx),
            _ => false,
        }
    }

    /// A letter typed: its card selected when drawn; else straight there.
    fn letter_key(&mut self, l: Letter, f: &Frame, fx: &mut dyn Effects) -> bool {
        if let Some(h) = f.hits.iter().find(|h| h.letter == Some(l)) {
            self.sel = Some(h.key.clone());
            return false;
        }
        self.go_letter(l, f, fx)
    }

    /// Straight to the agent holding `l` (the view's, drawn or not).
    fn go_letter(&mut self, l: Letter, f: &Frame, fx: &mut dyn Effects) -> bool {
        match f.letter(l).cloned() {
            Some(t) => self.enter_target(&t, fx),
            None => {
                self.msg = Some(format!("nothing on {}", super::render::letter_text(l)));
                false
            }
        }
    }

    fn enter(&mut self, f: &Frame, fx: &mut dyn Effects) -> bool {
        match self.cur(f).map(|h| h.target.clone()) {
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

    /// A press at (x, y): on a card, a kid row, any line with a hit, it is
    /// ⏎ there.
    fn click(&mut self, x: u16, y: u16, f: &Frame, fx: &mut dyn Effects) -> bool {
        let Some(h) = f.hit_at(x, y) else { return false };
        self.sel = Some(h.key.clone());
        let t = h.target.clone();
        self.enter_target(&t, fx)
    }

    /// The nearest hit `d` of the selection.
    fn step(&mut self, d: Dir, f: &Frame) -> bool {
        let Some(cur) = self.cur(f) else {
            self.sel = f.hits.first().map(|h| h.key.clone());
            return false;
        };
        if let Some(n) = nearest(cur, d, &f.hits) {
            self.sel = Some(n.key.clone());
        }
        false
    }

    /// The first hit of the region `by` regions on (wrapping).
    fn region(&mut self, by: i32, f: &Frame) -> bool {
        let mut regions: Vec<usize> = f.hits.iter().map(|h| h.region).collect();
        regions.dedup();
        if regions.is_empty() {
            return false;
        }
        let at = self.cur(f).and_then(|h| regions.iter().position(|&r| r == h.region)).unwrap_or(0);
        let n = regions.len() as i32;
        let to = regions[((at as i32 + by).rem_euclid(n)) as usize];
        self.sel = f.hits.iter().find(|h| h.region == to).map(|h| h.key.clone());
        false
    }
}

/// The hit nearest `cur` in direction `d`, measured by their arrow rows
/// ([`Hit::nav_h`]: a card's own rows, its kids' rows below them): among
/// those wholly past it that way, the overlapping ones (in its column for
/// ↑ ↓, its rows for ← →) first; then the least distance along `d` plus
/// the gap across it, across counted double.
pub fn nearest<'h>(cur: &Hit, d: Dir, hits: &'h [Hit]) -> Option<&'h Hit> {
    let span = |a0: u16, a1: u16, b0: u16, b1: u16| -> u32 {
        // The gap between [a0, a1) and [b0, b1); 0 when they overlap.
        if a1 <= b0 {
            u32::from(b0 - a1) + 1
        } else if b1 <= a0 {
            u32::from(a0 - b1) + 1
        } else {
            0
        }
    };
    let (cy0, cy1) = (cur.y, cur.y + cur.nav_h);
    hits.iter()
        .filter(|h| h.key != cur.key)
        .filter_map(|h| {
            let (hy0, hy1) = (h.y, h.y + h.nav_h);
            let (along, across) = match d {
                Dir::Down if hy0 >= cy1 => (hy0 - cy1, span(cur.x, cur.x + cur.w, h.x, h.x + h.w)),
                Dir::Up if hy1 <= cy0 => (cy0 - hy1, span(cur.x, cur.x + cur.w, h.x, h.x + h.w)),
                Dir::Right if h.x >= cur.x + cur.w => (h.x - (cur.x + cur.w), span(cy0, cy1, hy0, hy1)),
                Dir::Left if h.x + h.w <= cur.x => (cur.x - (h.x + h.w), span(cy0, cy1, hy0, hy1)),
                _ => return None,
            };
            Some((across > 0, u32::from(along) + 2 * across, h.y, h.x, h))
        })
        .min_by_key(|&(apart, score, y, x, _)| (apart, score, y, x))
        .map(|(_, _, _, _, h)| h)
}
