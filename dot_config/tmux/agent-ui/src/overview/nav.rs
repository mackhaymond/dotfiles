//! Moving around the overview: the selection (a [`Hit::key`], so it holds
//! across redraws), the peek, the keys, the clicks. Pure but for
//! [`Effects`].
//!
//! Everything resolves against the frame ON SCREEN ([`Shown`]), never one
//! laid out but not painted yet: a key or a press was aimed at what he saw.
//!
//! - ← ↑ ↓ →: the nearest tile or shelf chip that way (overlapping it
//!   across first), so ↓ from the bottom row goes into the shelf and ↑ out
//!   of it. A kid's row is a click target, not an arrow stop.
//! - A letter (`;` + a letter for an overflow one): selects that agent's
//!   tile or chip; when it has neither, goes straight there.
//! - ⇥ / ⇧⇥: the next / previous tile, the needs-you tiles first (in
//!   peek: peeks that one instead).
//! - ⏎, or a press: close and go there ([`Effects::go`]). A press on what
//!   only just moved under the pointer ([`crate::answer::SETTLE`]) does
//!   nothing. A go that fails stays open and says why on the header.
//! - Space: peek the selected agent (its live pane over the wall); Space
//!   or esc back to the wall.
//! - esc on the wall, ^C, and ⌥W ⇥ (the key that opened it): close.
//!   ⌥W + a letter: straight to that agent.
//! - A paste (a burst of printable keys) does nothing ([`Nav::handle`]).

use super::render::{Frame, Hit, HitKind};
use super::tile::letter_text;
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
    /// The selected hit's key.
    pub sel: Option<String>,
    /// The window peeked (Space), while peeking.
    pub peek: Option<String>,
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
    /// Keep the selection on something drawn: the same key if it still is,
    /// else the first needs-you tile, else the client's own tab's tile
    /// (`here`) when it is an active one, else the first working tile, else
    /// the first active tile, else the first tile, else the first hit. (Call
    /// it with the frame being PAINTED, never one that may not reach the
    /// screen: the selection is what he sees.)
    pub fn settle(&mut self, f: &Frame, here: Option<&str>) {
        if self.sel.as_deref().is_some_and(|k| f.hit(k).is_some()) {
            return;
        }
        let tiles = || f.tiles.iter().filter(|p| f.hit(&p.key).is_some_and(|h| h.kind == HitKind::Tile));
        let need = tiles().find(|p| p.mood.needs()).map(|p| p.key.as_str());
        let own = here.filter(|w| tiles().any(|p| p.key == *w && !p.quiet));
        let working = tiles().find(|p| p.mood == super::model::Mood::Working).map(|p| p.key.as_str());
        let active = tiles().find(|p| !p.quiet).map(|p| p.key.as_str());
        let first = tiles().next().map(|p| p.key.as_str());
        self.sel = need.or(own).or(working).or(active).or(first).or(f.hits.first().map(|h| h.key.as_str())).map(str::to_string);
    }

    fn cur<'f>(&self, f: &'f Frame) -> Option<&'f Hit> {
        self.sel.as_deref().and_then(|k| f.hit(k))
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
            Key::CtrlC => true,
            Key::Esc if self.peek.is_some() => {
                self.peek = None;
                false
            }
            Key::Esc => true,
            Key::AltW => {
                self.armed = true;
                false
            }
            Key::Char(' ') => {
                self.toggle_peek(f);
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

    /// Space: peek the selection (an agent's window), or back to the wall.
    fn toggle_peek(&mut self, f: &Frame) {
        if self.peek.take().is_some() {
            return;
        }
        if let Some(h) = self.cur(f).filter(|h| matches!(h.target, Target::Go { .. })) {
            self.peek = Some(h.key.clone());
        }
    }

    /// A letter typed: its tile or chip selected when drawn (peeking: the
    /// peek moves to it when it is a tile); else straight there.
    fn letter_key(&mut self, l: Letter, f: &Frame, fx: &mut dyn Effects) -> bool {
        if let Some(h) = f.hits.iter().find(|h| h.letter == Some(l) && h.kind != HitKind::Kid) {
            self.sel = Some(h.key.clone());
            return false;
        }
        if self.peek.is_some() {
            if let Some(Target::Go { win, .. }) = f.letter(l) {
                if f.order.iter().any(|(k, _)| k == win) {
                    self.peek = Some(win.clone());
                    self.sel = Some(win.clone());
                    return false;
                }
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

    /// A press at (x, y): ⏎ on the hit there.
    fn click(&mut self, x: u16, y: u16, f: &Frame, fx: &mut dyn Effects) -> bool {
        let Some(h) = f.hit_at(x, y) else { return false };
        self.sel = Some(h.key.clone());
        let t = h.target.clone();
        self.enter_target(&t, fx)
    }

    /// The nearest arrow stop `d` of the selection.
    fn step(&mut self, d: Dir, f: &Frame) -> bool {
        let stops: Vec<&Hit> = f.hits.iter().filter(|h| h.kind != HitKind::Kid).collect();
        let Some(cur) = self.cur(f) else {
            self.sel = stops.first().map(|h| h.key.clone());
            return false;
        };
        if let Some(n) = nearest(cur, d, &stops) {
            self.sel = Some(n.key.clone());
        }
        false
    }

    /// ⇥: the needs-you tiles in order, then the others, wrapping; `by`
    /// steps from the selection. Peeking, the peek follows.
    fn cycle(&mut self, by: i32, f: &Frame) -> bool {
        let mut ring: Vec<&str> = f.order.iter().filter(|(_, n)| *n).map(|(k, _)| k.as_str()).collect();
        ring.extend(f.order.iter().filter(|(_, n)| !*n).map(|(k, _)| k.as_str()));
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
        self.sel = Some(to.to_string());
        if self.peek.is_some() {
            self.peek = Some(to.to_string());
        }
        false
    }
}

/// The hit nearest `cur` in direction `d`: among those wholly past it that
/// way, the overlapping ones (in its columns for ↑ ↓, its rows for ← →)
/// first; then the least distance along `d` plus the gap across it,
/// across counted double; ties the topmost, then leftmost.
pub fn nearest<'h>(cur: &Hit, d: Dir, hits: &[&'h Hit]) -> Option<&'h Hit> {
    let span = |a0: u16, a1: u16, b0: u16, b1: u16| -> u32 {
        if a1 <= b0 {
            u32::from(b0 - a1) + 1
        } else if b1 <= a0 {
            u32::from(a0 - b1) + 1
        } else {
            0
        }
    };
    let (cy0, cy1) = (cur.y, cur.y + cur.h);
    hits.iter()
        .copied()
        .filter(|h| h.key != cur.key)
        .filter_map(|h| {
            let (hy0, hy1) = (h.y, h.y + h.h);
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
