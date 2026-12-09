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
//! - A paste (a burst of printable keys) does nothing ([`Nav::handle`]),
//!   except into the `/` prompt.
//! - `/`: a one-line prompt on the bottom row ([`Bottom::Prompt`]): what
//!   is typed goes to route as is on ⏎ ([`Effects::route`]; ⌫ and ^U
//!   edit, esc cancels); its answer stays on that row until the next key.
//!   One route at a time.
//! - ⇧X: clean up the leftovers proven orphaned, after a y/n on the bottom
//!   row ([`Bottom::Confirm`]; anything but y leaves them); nothing proven:
//!   why not, on that row. (Plain x is agent x's letter: every letter is.)

use super::card::letter_text;
use super::render::{Bottom, Frame, Slot, Tone};
use super::route::Outcome;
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

    /// Hand `text` to route (`/`): Ok once it is on its way (its outcome
    /// comes back through [`Nav::routed`]), Err why it could not start.
    fn route(&mut self, _text: &str) -> Result<(), String> {
        Err("no route here".into())
    }

    /// Clean up these leftovers (⇧X, after y): how it went, in a line.
    fn clean(&mut self, _items: &[(String, String)]) -> (Tone, String) {
        (Tone::Bad, "no cleanup here".into())
    }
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
    /// The bottom row: the keys, the `/` prompt, a route in flight, ⇧X's
    /// y/n, an outcome.
    pub bottom: Bottom,
    /// A route is out: its answer not back yet.
    routing_out: bool,
    /// Its answer, back while the prompt or a y/n was open.
    held: Option<(Tone, String)>,
}

/// Bracketed paste's markers (`\e[?2004h` asks the terminal for them).
pub const PASTE_START: &[u8] = b"\x1b[200~";
pub const PASTE_END: &[u8] = b"\x1b[201~";

/// One piece of input: keys for the key reader, or a pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    Keys(Vec<u8>),
    Paste(String),
}

/// Splits raw input into keys and bracketed pastes, across reads: a paste
/// still open at a read's end continues into the next; a marker cut by a
/// read's end waits for its rest (only from its third byte: a lone ESC or
/// `ESC [` goes on to the key reader at once, which owns those waits).
///
/// Never stuck: a paste whose end marker does not come within
/// [`PASTE_IDLE`] of its last byte ends there (what came is the paste; esc
/// and ⌥W work again), one longer than [`PASTE_MAX`] goes out in pieces,
/// and a held marker prefix goes on as keys after [`HOLD_WAIT`] ([`expire`]
/// on the loop's clock, [`deadline`] its wake).
///
/// [`expire`]: PasteSplit::expire
/// [`deadline`]: PasteSplit::deadline
#[derive(Debug, Clone, Default)]
pub struct PasteSplit {
    inside: Option<Vec<u8>>,
    hold: Vec<u8>,
    /// When the last bytes came.
    last: Option<Instant>,
}

/// A paste open this long with no byte: ended.
pub const PASTE_IDLE: Duration = Duration::from_secs(1);
/// A paste piece's most bytes.
pub const PASTE_MAX: usize = 1 << 20;
/// A held start-marker prefix this long: keys after all.
pub const HOLD_WAIT: Duration = crate::menu::keys::ESC_WAIT;

/// `p`'s first piece of at most [`PASTE_MAX`] bytes, cut on a character's
/// first byte.
fn piece(p: &mut Vec<u8>) -> String {
    let mut cut = PASTE_MAX.min(p.len());
    while cut > 0 && cut < p.len() && p[cut] & 0xC0 == 0x80 {
        cut -= 1;
    }
    let rest = p.split_off(cut);
    let head = std::mem::replace(p, rest);
    String::from_utf8_lossy(&head).into_owned()
}

/// The longest proper prefix of `pat` that `buf` ends with.
fn cut_marker(buf: &[u8], pat: &[u8]) -> usize {
    (1..pat.len()).rev().find(|&k| buf.ends_with(&pat[..k])).unwrap_or(0)
}

fn find(hay: &[u8], pat: &[u8]) -> Option<usize> {
    hay.windows(pat.len()).position(|w| w == pat)
}

impl PasteSplit {
    /// A paste is open (its end marker not seen yet).
    pub fn open(&self) -> bool {
        self.inside.is_some() || !self.hold.is_empty()
    }

    /// When [`PasteSplit::expire`] would act next (None: nothing open).
    pub fn deadline(&self) -> Option<Instant> {
        let last = self.last?;
        if self.inside.is_some() {
            Some(last + PASTE_IDLE)
        } else if !self.hold.is_empty() {
            Some(last + HOLD_WAIT)
        } else {
            None
        }
    }

    /// What times out at `now`: an open paste (ended with what came, a cut
    /// end marker's bytes included) or a held prefix (keys after all).
    pub fn expire(&mut self, now: Instant) -> Vec<Chunk> {
        match self.deadline() {
            Some(d) if now >= d => {}
            _ => return vec![],
        }
        let hold = std::mem::take(&mut self.hold);
        match self.inside.take() {
            Some(mut p) => {
                p.extend_from_slice(&hold);
                vec![Chunk::Paste(String::from_utf8_lossy(&p).into_owned())]
            }
            None => vec![Chunk::Keys(hold)],
        }
    }

    pub fn feed(&mut self, data: &[u8], now: Instant) -> Vec<Chunk> {
        let mut out = self.expire(now);
        self.last = Some(now);
        let mut buf = std::mem::take(&mut self.hold);
        buf.extend_from_slice(data);
        let mut keys: Vec<u8> = Vec::new();
        let mut i = 0;
        loop {
            let rest = &buf[i..];
            match self.inside.as_mut() {
                Some(p) => match find(rest, PASTE_END) {
                    Some(j) => {
                        p.extend_from_slice(&rest[..j]);
                        let text = String::from_utf8_lossy(&std::mem::take(p)).into_owned();
                        self.inside = None;
                        out.push(Chunk::Paste(text));
                        i += j + PASTE_END.len();
                    }
                    None => {
                        let k = cut_marker(rest, PASTE_END);
                        p.extend_from_slice(&rest[..rest.len() - k]);
                        while p.len() > PASTE_MAX {
                            out.push(Chunk::Paste(piece(p)));
                        }
                        self.hold = rest[rest.len() - k..].to_vec();
                        break;
                    }
                },
                None => match find(rest, PASTE_START) {
                    Some(j) => {
                        keys.extend_from_slice(&rest[..j]);
                        if !keys.is_empty() {
                            out.push(Chunk::Keys(std::mem::take(&mut keys)));
                        }
                        self.inside = Some(Vec::new());
                        i += j + PASTE_START.len();
                    }
                    None => {
                        let k = cut_marker(rest, PASTE_START);
                        let k = if k >= 3 { k } else { 0 };
                        keys.extend_from_slice(&rest[..rest.len() - k]);
                        self.hold = rest[rest.len() - k..].to_vec();
                        break;
                    }
                },
            }
        }
        if !keys.is_empty() {
            out.push(Chunk::Keys(keys));
        }
        out
    }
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
        keys.iter().any(|k| {
            let typing = matches!(self.bottom, Bottom::Prompt(_));
            // Into the prompt, a burst's ⏎ and ⇥ are text (a paste the
            // terminal did not bracket): never a send halfway through it,
            // the rest leaking out as letters.
            if let (true, true, Bottom::Prompt(t)) = (typing, burst, &mut self.bottom) {
                match k {
                    Key::Enter => {
                        t.push('\n');
                        return false;
                    }
                    Key::Tab => {
                        t.push('\t');
                        return false;
                    }
                    _ => {}
                }
            }
            !(burst && !typing && printable(k)) && self.act(*k, shown, now, fx)
        })
    }

    /// A bracketed paste ([`PasteSplit`]): into the `/` prompt as is,
    /// newlines and tabs included; anywhere else, nothing.
    pub fn paste(&mut self, text: &str) {
        if let Bottom::Prompt(t) = &mut self.bottom {
            t.push_str(text);
        }
    }

    /// Whether a route is out (its answer not back).
    pub fn routing(&self) -> bool {
        self.routing_out
    }

    /// Route's answer came back: on the bottom row, unless the prompt or a
    /// y/n is open there (then it waits until that closes).
    pub fn routed(&mut self, o: Outcome) {
        self.routing_out = false;
        let tone = match o {
            Outcome::Done(_) => Tone::Good,
            Outcome::Kept(_) | Outcome::Running(_) => Tone::Warn,
            Outcome::Failed(_) => Tone::Bad,
        };
        let said = (tone, format!("route: {}", o.text()));
        match self.bottom {
            Bottom::Prompt(_) | Bottom::Confirm(_) => self.held = Some(said),
            _ => self.bottom = Bottom::Said(said.0, said.1),
        }
    }

    /// The prompt or the y/n closed, to `next`: with a route answer held,
    /// that too (the worse tone).
    fn close(&mut self, next: Bottom) {
        let Some((ht, hs)) = self.held.take() else {
            self.bottom = next;
            return;
        };
        let rank = |t: Tone| match t {
            Tone::Good => 0,
            Tone::Warn => 1,
            Tone::Bad => 2,
        };
        self.bottom = match next {
            Bottom::Said(t, s) => Bottom::Said(if rank(t) >= rank(ht) { t } else { ht }, format!("{s} · {hs}")),
            Bottom::Routing(t) => Bottom::Routing(t),
            _ => Bottom::Said(ht, hs),
        };
    }

    /// A key while the `/` prompt is up → it stays open.
    fn prompt_key(&mut self, key: Key, fx: &mut dyn Effects) -> bool {
        let Bottom::Prompt(t) = &mut self.bottom else { return false };
        match key {
            Key::Esc | Key::CtrlC => self.close(Bottom::Keys),
            Key::Enter => {
                let text = std::mem::take(t);
                let next = if text.trim().is_empty() {
                    Bottom::Keys
                } else if self.routing_out {
                    // (Kept typed: one route at a time.)
                    self.bottom = Bottom::Prompt(text);
                    return false;
                } else {
                    match fx.route(&text) {
                        Ok(()) => {
                            self.routing_out = true;
                            Bottom::Routing(text)
                        }
                        Err(e) => Bottom::Said(Tone::Bad, e),
                    }
                };
                self.close(next);
            }
            Key::Backspace => {
                t.pop();
            }
            Key::CtrlU => t.clear(),
            Key::Char(c) if c != LEFT && c != RIGHT && !c.is_control() => t.push(c),
            _ => {}
        }
        false
    }

    /// One key → true to close.
    pub fn act(&mut self, key: Key, shown: &Shown, now: Instant, fx: &mut dyn Effects) -> bool {
        let Some(f) = shown.frame() else {
            return matches!(key, Key::Esc | Key::CtrlC);
        };
        self.msg = None;
        // The popup shrank past its bottom row: an open prompt or y/n is
        // not on screen, so it is cancelled, never answered by this key.
        if !f.has_bottom && matches!(self.bottom, Bottom::Prompt(_) | Bottom::Confirm(_)) {
            let was_confirm = matches!(self.bottom, Bottom::Confirm(_));
            self.close(if was_confirm { Bottom::Said(Tone::Warn, "left as is".into()) } else { Bottom::Keys });
            return false;
        }
        match &self.bottom {
            Bottom::Prompt(_) => return self.prompt_key(key, fx),
            Bottom::Confirm(items) => {
                let items = items.clone();
                match key {
                    Key::Char('y' | 'Y') => {
                        let (tone, said) = fx.clean(&items);
                        self.close(Bottom::Said(tone, said));
                    }
                    // (A stray click is no answer.)
                    Key::Mouse(_) => {}
                    _ => self.close(Bottom::Said(Tone::Warn, "left as is".into())),
                }
                return false;
            }
            Bottom::Said(..) if !matches!(key, Key::Mouse(_)) => self.bottom = Bottom::Keys,
            _ => {}
        }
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
            // (No bottom row drawn, a popup too small: neither acts.)
            Key::Char('/') if f.has_bottom => {
                if self.routing_out {
                    if !matches!(self.bottom, Bottom::Routing(_)) {
                        self.bottom = Bottom::Said(Tone::Warn, "a route is still out: one at a time".into());
                    }
                } else {
                    self.bottom = Bottom::Prompt(String::new());
                }
                false
            }
            Key::Char('X') if f.has_bottom => {
                self.bottom = if f.clean.is_empty() { Bottom::Said(Tone::Warn, f.clean_why.clone()) } else { Bottom::Confirm(f.clean.clone()) };
                false
            }
            Key::Char('/' | 'X') => false,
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
