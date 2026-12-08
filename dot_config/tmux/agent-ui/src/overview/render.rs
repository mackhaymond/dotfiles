//! The overview's pure half: a view, its content and a size in, the whole
//! screen out ([`Frame`]). No I/O.
//!
//! THE DECK: a state board in Mack's terms (app-like, square, still a
//! terminal), herdr's board and overview pages as the reference.
//!
//! ```text
//!  OVERVIEW                                   ◉ 1 needs you  ◐ 4 working  ✓ 2 done  ○ 9 idle   12:04
//!
//!  LANDING   now               5m              15m             30m              1h
//!            ┴──●─────────●────┴───────────●───┴───────────────┴────────────────●
//!               w         q                m                                    x
//!
//!  NEXT MOVE  b ✳ School asks: “Which class?”                                          ⏎ go
//!             school · waiting 4m                                           +1 more needs you
//!
//!  ◐ WORKING  4                                             ◉ NEEDS YOU  2
//!  ▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔   ▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
//!  ▎ w  ✳✳✳  config-tmux   9m   ▎ q  ✳✳✳  notes       4m   ▎ b  ✳✳✳  school   waiting 4m
//!  ▎ Agent collaboration        ▎ Lecture 12 notes          ▎ School asks
//!  ▎ dispatching 2 fixers       ▎ writing section 3         ▎  ASKS YOU
//!  ▎ ▰▰▰▰▰▰▱▱▱▱▱▱▱  ~12m  34%    ▎ ▰▰▰▰▰▰▰▰▱▱  ~4m  80%      ▎  Which class?
//!
//!  ✓ DONE  2   d ✳ Finished essay 3m · e ✳ Lint pass 12m
//!  ○ IDLE  9   h Pdfpane · j CS35L Final Prep · s CCI Hartree · …                       +4
//!  a-z go   ←→↑↓ ⇥ move   ⏎ open   esc close
//! ```
//!
//! Top to bottom: the header (summary pills, the clock); the LANDING strip
//! ([`super::strip`]) when anyone works; the NEXT MOVE banner, the most
//! urgent question (NEEDS YOU's first, agent-jump's order) and how long it
//! has waited, when anyone needs him; the LANES: WORKING cards in a grid in
//! the left two thirds, NEEDS YOU cards in the right third, each lane its
//! own scroll ([`window`]); an empty lane gives its room to the other; a
//! narrow screen stacks them (NEEDS YOU on top). DONE as one line of chips,
//! IDLE as one dim line; the keys. Never a pane's contents, never a shell.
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
/// A card column's narrowest.
pub const CARD_MIN: u16 = 54;
/// Shorter than this: no landing strip.
pub const STRIP_MIN_H: u16 = 22;
/// Shorter than this: no NEXT MOVE banner (the selection still starts on it).
pub const BANNER_MIN_H: u16 = 14;
/// At least this tall: a blank row between the bands.
pub const AIRY_H: u16 = 30;
/// The landing strip's gutter (`LANDING`).
pub const GUTTER: u16 = 10;

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A card: what the arrows walk.
    Card,
    /// A kid's row on its card.
    Kid,
    /// A DONE or IDLE chip.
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

/// A lane of cards: its section, its box (header included), its grid's
/// columns and rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub col: Col,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub cols: u16,
    pub rows: u16,
}

/// A card's place in its lane's grid (drawn or scrolled out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub key: String,
    /// Its lane ([`Frame::lanes`]'s index).
    pub lane: usize,
    pub col: u16,
    pub row: u16,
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
    /// Every card's key, lane by lane, row by row: what ⇥ walks.
    pub order: Vec<String>,
    /// Where each card is in its lane's grid: what the arrows walk.
    pub grid: Vec<Slot>,
    pub lanes: Vec<Lane>,
    /// Each lane's scroll ([`lane_ix`]): the first grid row drawn, kept to
    /// the next frame.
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
}

/// A lane's slot in [`Frame::offs`].
pub fn lane_ix(c: Col) -> usize {
    usize::from(c != Col::Working)
}

/// The default selection: `want` while it is a card, else the first
/// needs-you card, else the client's own tab's (`here`), else the first
/// working card. Done and idle agents are chips, not cards.
pub fn pick(b: &model::Board, want: Option<&str>, here: Option<&str>) -> Option<String> {
    let cards = || b.col(Col::Needs).iter().chain(b.col(Col::Working));
    let has = |k: &&str| cards().any(|t| t.agent.window_id == *k);
    let first = |c: Col| b.col(c).first().map(|t| t.agent.window_id.as_str());
    want.filter(has).or_else(|| first(Col::Needs)).or_else(|| here.filter(has)).or_else(|| first(Col::Working)).map(str::to_string)
}

/// The whole screen.
pub fn layout(view: &ViewModel, content: &Content, width: u16, height: u16, opts: &Opts) -> Frame {
    let mut f = Frame { width, height, offs: opts.offs, ..Frame::default() };
    let now = opts.now.unwrap_or(view.now);
    let prepared = model::prepare(view);
    f.letters = letters(&prepared);
    let b = model::board(&prepared);
    f.sel = pick(&b, opts.sel.as_deref(), opts.here.as_deref());
    // The accounting first: everyone, drawn or not.
    for c in Col::ALL {
        f.covers.extend(b.col(c).iter().flat_map(|t| covering(t.agent)));
    }
    f.covers.extend(b.parked.iter().map(|q| (q.agent.session.clone(), q.agent.window_id.clone())));
    if width == 0 || height == 0 {
        return f;
    }
    let mx: u16 = if width >= 80 { 2 } else { u16::from(width >= 20) };
    let (bx, bw) = (mx, width.saturating_sub(2 * mx));
    let airy = u16::from(height >= AIRY_H);
    f.line(0, 0, header(&b, usize::from(width), opts));
    if height < 3 || bw == 0 {
        return f;
    }
    // The foot, bottom up: the keys, IDLE, DONE.
    let mut bottom = height - 1;
    f.line(bx, bottom, footer(usize::from(bw)));
    let texts = |k: &str| content.texts.get(k);
    for c in [Col::Idle, Col::Done] {
        if !b.col(c).is_empty() && bottom > 2 {
            bottom -= 1;
            chips_row(&mut f, c, b.col(c), bx, bottom, bw, now);
        }
    }
    let foot = bottom.saturating_sub(airy);
    let mut y = 1 + airy;
    // The landing strip.
    let working = b.col(Col::Working);
    if !working.is_empty() && height >= STRIP_MIN_H && bw >= 30 {
        landing(&mut f, working, bx, y, bw, opts, now);
        y += 3 + airy;
    }
    // The banner.
    if let Some(t) = b.col(Col::Needs).first().filter(|_| height >= BANNER_MIN_H) {
        banner(&mut f, t, b.col(Col::Needs).len(), bx, y, bw, now);
        y += 2 + airy;
    }
    let region = foot.saturating_sub(y);
    lanes(&mut f, &b, &texts, bx, y, bw, region, now);
    f
}

// ---------------------------------------------------------------- the lanes

/// The lanes' boxes in `region` rows from `y`: WORKING and NEEDS YOU side
/// by side (NEEDS YOU one card column on the right), or stacked when only
/// one card column fits (NEEDS YOU on top: its natural height `needs_h` up
/// to half, but room for its tallest card `tall` when there is, and four
/// rows left for WORKING; too short for both, NEEDS YOU alone, WORKING a
/// letter away); an empty one gives its room to the other.
fn boxes(b: &model::Board, (needs_h, tall): (u16, u16), bx: u16, y: u16, bw: u16, region: u16) -> Vec<Lane> {
    let n = ((bw + GAP) / (CARD_MIN + GAP)).max(1);
    let (wk, nd) = (!b.col(Col::Working).is_empty(), !b.col(Col::Needs).is_empty());
    let lane = |col, x, y, w, h, cols| Lane { col, x, y, w, h, cols, rows: 0 };
    match (wk, nd) {
        (true, true) if n >= 2 => {
            let cw = (bw - GAP * (n - 1)) / n;
            let wl = (n - 1) * cw + (n - 2) * GAP;
            vec![lane(Col::Working, bx, y, wl, region, n - 1), lane(Col::Needs, bx + wl + GAP, y, bw - wl - GAP, region, 1)]
        }
        (true, true) if region < tall + 10 => vec![lane(Col::Needs, bx, y, bw, region, 1)],
        (true, true) => {
            let top = needs_h.min(region / 2).max(needs_h.min(2 + tall + 2)).min(region.saturating_sub(4));
            vec![lane(Col::Needs, bx, y, bw, top, 1), lane(Col::Working, bx, y + top, bw, region - top, 1)]
        }
        (true, false) => vec![lane(Col::Working, bx, y, bw, region, n)],
        (false, true) => vec![lane(Col::Needs, bx, y, bw, region, n)],
        (false, false) => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn lanes<'t>(f: &mut Frame, b: &model::Board, texts: &impl Fn(&str) -> Option<&'t crate::insight::AgentText>, bx: u16, y: u16, bw: u16, region: u16, now: f64) {
    // A stacked NEEDS YOU lane's natural height, and its tallest card's.
    let hs: Vec<u16> = b.col(Col::Needs).iter().map(|t| card::draw(t, texts, usize::from(bw), false, now).rows.len() as u16).collect();
    let needs = (2 + hs.iter().map(|h| h + 1).sum::<u16>(), hs.iter().copied().max().unwrap_or(0));
    let boxes = boxes(b, needs, bx, y, bw, region);
    if boxes.is_empty() || region == 0 {
        if region > 0 {
            let any = Col::ALL.iter().any(|c| !b.col(*c).is_empty()) || !b.parked.is_empty();
            let msg = if any { "nobody is working or waiting on you" } else { "no agents running" };
            let pad = usize::from(bw).saturating_sub(dwidth(msg)) / 2;
            f.line(bx, y + region / 2, fit(usize::from(bw), vec![seg(" ".repeat(pad), "text"), seg(msg, sl::PLACEHOLDER)], vec![], None));
        }
        return;
    }
    f.lanes = boxes;
    for li in 0..f.lanes.len() {
        let l = f.lanes[li].clone();
        lane(f, li, &l, b.col(l.col), texts, now);
    }
}

/// One lane: its header and underline, then its cards in a grid of whole
/// rows, scrolled to keep the selection in view.
fn lane<'t>(f: &mut Frame, li: usize, l: &Lane, ts: &[Tile], texts: &impl Fn(&str) -> Option<&'t crate::insight::AgentText>, now: f64) {
    let lw = usize::from(l.w);
    let hue = l.col.hue();
    let mut y = l.y;
    let end = l.y + l.h;
    if l.h >= 4 {
        let left = vec![seg(" ", "text"), bold(format!("{} {}", l.col.glyph(), l.col.name()), hue), seg(format!("  {}", ts.len()), DIM)];
        f.line(l.x, y, fit(lw, left, vec![], None));
        f.line(l.x, y + 1, vec![seg(pics::UNDER_GLYPH.repeat(lw), hue)]);
        f.pics.push(Placed { x: l.x, y: y + 1, w: l.w, h: 1, pic: Pic::Under(Ink::Pal(hue)) });
        y += 2;
    }
    let k = usize::from(l.cols.max(1));
    let cw = (l.w.saturating_sub(GAP * (l.cols.max(1) - 1)) / l.cols.max(1)).max(1);
    // Every card drawn (their heights make the grid), in rows of `k`.
    let sel = f.sel.clone();
    let drawn: Vec<card::Drawn> = ts.iter().map(|t| card::draw(t, texts, usize::from(cw), sel.as_deref() == Some(t.agent.window_id.as_str()), now)).collect();
    let rows: Vec<std::ops::Range<usize>> = (0..ts.len()).step_by(k).map(|i| i..(i + k).min(ts.len())).collect();
    let heights: Vec<usize> = rows.iter().map(|r| drawn[r.clone()].iter().map(|d| d.rows.len()).max().unwrap_or(0) + 1).collect();
    for (ri, r) in rows.iter().enumerate() {
        for (ci, i) in r.clone().enumerate() {
            let key = ts[i].agent.window_id.clone();
            f.order.push(key.clone());
            f.grid.push(Slot { key, lane: li, col: ci as u16, row: ri as u16 });
        }
    }
    f.lanes[li].rows = rows.len() as u16;
    let at = sel.as_deref().and_then(|s| f.slot(s)).filter(|s| s.lane == li).map(|s| (usize::from(s.row), usize::from(s.row)));
    let avail = usize::from(end.saturating_sub(y));
    let ix = lane_ix(l.col);
    // (Each row's height counts the blank after it; the last one's may fall
    // off the end.)
    let (off, stop_row) = window(&heights, avail + 1, f.offs[ix], at);
    f.offs[ix] = off;
    if avail == 0 {
        return;
    }
    if off > 0 && avail >= 3 {
        let n: usize = rows[..off].iter().map(|r| r.len()).sum();
        f.line(l.x, y, vec![seg(format!("  ↑ {n} more"), sl::LABEL)]);
        y += 1;
    }
    let below = stop_row < rows.len();
    let stop = if below { end - 1 } else { end };
    for (ri, r) in rows.iter().enumerate().take(stop_row).skip(off) {
        let hr = (heights[ri] - 1) as u16;
        for (ci, i) in r.clone().enumerate() {
            let t = &ts[i];
            let x = l.x + ci as u16 * (cw + GAP);
            let s = sel.as_deref() == Some(t.agent.window_id.as_str());
            let d = &drawn[i];
            for dy in 0..hr {
                let yy = y + dy;
                if yy >= stop {
                    break;
                }
                let row = d.rows.get(usize::from(dy)).cloned().unwrap_or_else(|| card::blank(t, usize::from(cw), s));
                f.line(x, yy, row);
            }
            let vis = hr.min(stop.saturating_sub(y));
            if vis == 0 {
                continue;
            }
            for (ky, kid) in &d.kids {
                if *ky < vis {
                    f.hits.push(Hit { x, y: y + ky, w: cw, h: 1, target: go(kid), key: kid.window_id.clone(), kind: HitKind::Kid });
                }
            }
            // (The card's own rows: its kids' rows are theirs.)
            let head = d.kids.first().map_or(vis, |k| k.0.min(vis));
            f.hits.push(Hit { x, y, w: cw, h: head, target: go(t.target()), key: t.agent.window_id.clone(), kind: HitKind::Card });
            for p in &d.pics {
                if p.y >= vis {
                    continue;
                }
                let h = if matches!(p.pic, Pic::Rule(_)) { vis } else { p.h.min(vis - p.y) };
                f.pics.push(Placed { x: x + p.x, y: y + p.y, w: p.w, h, pic: p.pic.clone() });
            }
        }
        y += heights[ri] as u16;
    }
    if below {
        let n: usize = rows[stop_row..].iter().map(|r| r.len()).sum();
        f.line(l.x, end - 1, vec![seg(format!("  ↓ {n} more"), sl::LABEL)]);
    }
}

/// Which blocks of `heights` fit `rows` rows: (first, end). `prev` is the
/// last frame's first; `at` the selection's (first block it needs, its own
/// block). The window moves only as far as the selection needs; a row goes
/// to `↑` above when it starts past 0, one to `↓ more` when it ends short.
pub fn window(heights: &[usize], rows: usize, prev: usize, at: Option<(usize, usize)>) -> (usize, usize) {
    let n = heights.len();
    if n == 0 {
        return (0, 0);
    }
    // The end when drawing from `off` (at least one block).
    let end_of = |off: usize| {
        let avail = rows.saturating_sub(usize::from(off > 0));
        let mut used = 0;
        let mut e = off;
        while e < n && used + heights[e] <= avail {
            used += heights[e];
            e += 1;
        }
        if e < n {
            // `↓ more` takes a row: drop blocks until it fits.
            while e > off && used + 1 > avail {
                e -= 1;
                used -= heights[e];
            }
        }
        e.max(off + 1).min(n)
    };
    // Everything fits: no scroll.
    if heights.iter().sum::<usize>() <= rows {
        return (0, n);
    }
    let mut off = prev.min(n - 1);
    if let Some((first, own)) = at {
        if own < off || first < off {
            off = first;
        }
        while off < own && end_of(off) <= own {
            off += 1;
        }
    }
    // No blank tail: pull back while an earlier start still holds the rest.
    while off > 0 && end_of(off - 1) >= n && at.is_none_or(|(_, own)| off - 1 <= own) {
        off -= 1;
    }
    (off, end_of(off))
}

// ---------------------------------------------------------------- the bands

/// The landing strip, three rows from `y`: the labels, the axis with a dot
/// per landing, the letters under the dots ([`super::strip`]).
fn landing(f: &mut Frame, working: &[Tile], bx: u16, y: u16, bw: u16, opts: &Opts, now: f64) {
    let g = if bw >= 50 { GUTTER } else { 0 };
    let (x0, n) = (bx + g, bw - g);
    let nn = usize::from(n);
    // The labels: `now` from its cell, `1h` back from the end, the rest
    // centred on theirs; one that would touch the last is left out.
    let mut labels: Vec<Seg> = Vec::new();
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
        labels.push(seg(" ".repeat(at - used), "text"));
        labels.push(seg(l, sl::LABEL));
        used = at + lw;
    }
    if g > 0 {
        f.line(bx, y, vec![seg("LANDING", sl::LABEL)]);
    }
    f.line(x0, y, labels);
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
    f.line(x0, y + 1, axis);
    f.pics.push(Placed { x: x0, y: y + 1, w: n, h: 1, pic: Pic::Axis { ticks, marks } });
    // The letters under their dots.
    let at = strip::spread(&letters.iter().map(|(c, w, _)| (*c, *w)).collect::<Vec<_>>(), n);
    let mut order: Vec<usize> = (0..letters.len()).collect();
    order.sort_by_key(|&i| at[i]);
    let mut row: Vec<Seg> = Vec::new();
    let mut used = 0u16;
    for i in order {
        if at[i] < used {
            continue;
        }
        row.push(seg(" ".repeat(usize::from(at[i] - used)), "text"));
        row.push(letters[i].2.clone());
        used = at[i] + letters[i].1;
    }
    f.line(x0, y + 2, row);
    if g > 0 && !unknown.is_empty() {
        // (No ETR to place: `?` and their letters, as many as fit.)
        let mut v = vec![seg("? ", sl::LABEL)];
        for s in unknown {
            v.push(s);
            v.push(seg(" ", "text"));
        }
        f.line(bx, y + 2, clip_segs(v, usize::from(g - 1)));
    }
}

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
    let mut left = vec![bold(" NEXT MOVE  ", hue), card::letter_seg(a, space_ink(t.space)), seg(format!("{} ", a.harness.glyph()), a.harness.hue()), bold(a.title.clone(), "text")];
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

/// DONE or IDLE as one line of chips: its label, then `letter title` (DONE
/// with its age), ` · ` between, the rest `+N` (still a letter away).
fn chips_row(f: &mut Frame, c: Col, ts: &[Tile], bx: u16, y: u16, bw: u16, now: f64) {
    let w = usize::from(bw);
    let hue = c.hue();
    let mut row = vec![seg(" ", "text"), bold(format!("{} {}", c.glyph(), c.name()), hue), seg(format!("  {}", ts.len()), DIM), seg("   ", "text")];
    let title_ink: Hue = if c == Col::Done { "sub" } else { DIM };
    let more_w = 6;
    let mut hits = Vec::new();
    for (i, t) in ts.iter().enumerate() {
        let a = t.agent;
        let mut chip = vec![card::letter_seg(a, space_ink(t.space)), seg(clip(&a.title, 28), title_ink)];
        if c == Col::Done {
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
        if x < bw {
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

// ---------------------------------------------------------------- the edges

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

/// The keys: `a-z go   ←→↑↓ ⇥ move   ⏎ open   esc close`, the middle ones
/// dropped first when narrow (esc stays).
fn footer(w: usize) -> Vec<Seg> {
    let items = [("a-z", "go"), ("←→↑↓ ⇥", "move"), ("⏎", "open"), ("esc", "close")];
    let item = |(k, t): (&str, &str)| vec![bold(k.to_string(), "blue"), seg(format!(" {t}   "), "overlay2")];
    for keep in (1..=items.len()).rev() {
        let mut chosen: Vec<(&str, &str)> = items[..keep - 1].to_vec();
        chosen.push(items[items.len() - 1]);
        let v: Vec<Seg> = std::iter::once(seg(" ", "text")).chain(chosen.into_iter().flat_map(item)).collect();
        if width(&v) <= w {
            return fit(w, v, vec![], None);
        }
    }
    fit(w, vec![], vec![], None)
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

/// A buffer as plain text lines (the cells under a wide glyph skipped, as a
/// terminal shows them): the frames for review, `--once --plain`.
pub fn plain(buf: &Buffer) -> Vec<String> {
    crate::menu::render::dump(buf, false)
}
