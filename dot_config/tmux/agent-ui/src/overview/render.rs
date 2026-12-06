//! The overview's pure half: a view, its content and a size in, the whole
//! screen out ([`Frame`]). No I/O.
//!
//! ```text
//!  OVERVIEW · 3 working · 1 needs you · 5 idle · 9 parked    16:20 · ←↑↓→ move · … · esc back to main
//! ────────────────────────────────────────────────────────────────────────────────────────────────
//! ┌─ tile ─────────────────┐┌─ tile ─────────────────┐┌─ tile ─────────────────┐
//! │                        ││                        ││                        │
//! └────────────────────────┘└────────────────────────┘└────────────────────────┘
//!  PINNED  ⌥W 1 d CCI Hartree 1h   …
//!  IDLE  k Weekly Bus Factor 15h  …                       SPACES  ⌘1 main  ⌘2 tmux   PARKED 9
//! ```
//!
//! The header line and its rule; the WALL ([`super::model::wall`], laid
//! out by [`super::grid`], each tile by [`super::tile`]) filling everything
//! between them and the SHELF ([`super::shelf`]) at the bottom. More tiles
//! than the wall holds at the minimum sizes: the least urgent go to the
//! shelf as chips (needs-you never do), the rest keep their stable order.
//!
//! PEEK: one tile, the selected agent's, over the whole wall area, its
//! body the pane's live colour capture; the shelf stays.
//!
//! A window under [`LIST_W`] x [`LIST_H`]: a list of one-line rows.

use super::feed::Content;
use super::grid;
use super::model::{self, Mood, Tile};
use super::shelf;
use super::tile::{self, covering, go, letter_seg, space_ink, Cx};
use crate::bands::BandOpts;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::sidebar::layout::{self as sl, bold, fit, seg, width, Ink, Seg, Target};
use crate::view::ViewModel;
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

/// The header's rows (the title line and its rule).
pub const TOP: u16 = 2;
/// Smaller than this: the list.
pub const LIST_W: u16 = 40;
pub const LIST_H: u16 = 12;
/// The selection's ground (a chip or a list row) and a selected tile's
/// border when nothing louder colours it.
const SEL_BG: &str = "sel";
const SEL_EDGE: &str = "lavender";

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A tile (the whole of it).
    Tile,
    /// A kid's row inside its root's tile: a click goes to the kid; arrows
    /// skip it.
    Kid,
    /// A shelf chip, or a row of the small-window list.
    Chip,
}

/// Something a press or the selection lands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    /// What ⏎ (or a click) does.
    pub target: Target,
    /// Its identity across frames: the window id (`home:<space>` for a
    /// space), what the selection holds.
    pub key: String,
    pub letter: Option<Letter>,
    pub kind: HitKind,
    /// A tile whose agent needs him (asking, failed).
    pub needs: bool,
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

/// A tile as placed (paint redraws a selected one's border heavy).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub key: String,
    pub cell: grid::Cell,
    pub mood: Mood,
    /// An old idle tile ([`Tile::quiet`]).
    pub quiet: bool,
}

/// How the frame is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Wall,
    Peek,
    List,
}

/// One whole screen.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub mode: Mode,
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    /// The accounting: one entry per agent or shell each tile, chip or
    /// count stands for, keyed (session, window id).
    pub covers: Vec<(String, String)>,
    /// A spinner is on screen: redraw on the spinner's clock.
    pub spin: bool,
    /// The tiles drawn, in order.
    pub tiles: Vec<Placed>,
    /// The wall's tiles (drawn on the wall, or the wall's when peeking) in
    /// order, and whether each needs him: what ⇥ cycles through.
    pub order: Vec<(String, bool)>,
    /// The wall's area (x, y, w, h).
    pub wall: (u16, u16, u16, u16),
    /// The shelf's first row and how many.
    pub shelf: (u16, u16),
    /// The drawn tiles whose body is a pane tail (the loop refreshes them).
    pub tails: Vec<String>,
    /// The window peeked, when this is a peek frame.
    pub peek: Option<String>,
    /// Every lettered agent and shell of the VIEW, drawn or not, and where
    /// its letter goes.
    pub letters: Vec<(Letter, Target)>,
    pub fold_after: i64,
    pub stale_after: i64,
}

impl Frame {
    /// What a press at (x, y) acts on.
    pub fn target(&self, x: u16, y: u16) -> Option<Target> {
        self.hit_at(x, y).map(|h| h.target.clone())
    }

    /// The hit at (x, y): the smallest holding it (a kid's row inside its
    /// tile is the kid).
    pub fn hit_at(&self, x: u16, y: u16) -> Option<&Hit> {
        self.hits.iter().filter(|h| h.contains(x, y)).min_by_key(|h| u32::from(h.w) * u32::from(h.h))
    }

    pub fn letter(&self, l: Letter) -> Option<&Target> {
        self.letters.iter().find(|(k, _)| *k == l).map(|(_, t)| t)
    }

    pub fn hit(&self, key: &str) -> Option<&Hit> {
        self.hits.iter().find(|h| h.key == key)
    }

    /// The cells a spinner glyph is drawn in: a segment that is the glyph
    /// alone (or with one space after it), as the titles, the steps and the
    /// kids draw it ([`respin`] turns only these).
    pub fn spin_cells(&self) -> Vec<(u16, u16)> {
        let mut out = Vec::new();
        for l in &self.lines {
            let mut x = usize::from(l.x);
            for s in &l.segs {
                let g = s.text.strip_suffix(' ').unwrap_or(&s.text);
                if sl::SPIN.contains(&g) {
                    out.push((x as u16, l.y));
                }
                x += crate::text::wez::dwidth(&s.text);
            }
        }
        out
    }
}

/// The spinner's next step on a painted `buf`: each of `cells` holding a
/// spinner glyph gets glyph `spin` → anything changed. (The 125 ms tick:
/// no layout, no wrapping, the rest of the screen as it is.)
pub fn respin(buf: &mut Buffer, cells: &[(u16, u16)], spin: usize) -> bool {
    let g = sl::SPIN[spin % sl::SPIN.len()];
    let mut changed = false;
    for &(x, y) in cells {
        let Some(c) = buf.cell_mut((x, y)) else { continue };
        if sl::SPIN.contains(&c.symbol()) && c.symbol() != g {
            c.set_symbol(g);
            changed = true;
        }
    }
    changed
}

/// What the frame needs besides the view and its content.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The clock the ages are measured from (None: the view's).
    pub now: Option<f64>,
    pub spin: usize,
    /// `@space_fold_hours` and `@agent_stale_after` in seconds as the
    /// sidebar's status block read them; None: the defaults.
    pub fold_after: Option<i64>,
    pub stale_after: Option<i64>,
    /// The local `HH:MM` for the header ("" leaves it out).
    pub clock: String,
    /// Why the last jump failed: on the header until the next key.
    pub msg: Option<String>,
    /// The window to peek (Space), when peeking.
    pub peek: Option<String>,
}

/// The whole screen.
pub fn layout(view: &ViewModel, content: &Content, width: u16, height: u16, opts: &Opts) -> Frame {
    let mut f = Frame { width, height, ..Frame::default() };
    let now = opts.now.unwrap_or(view.now);
    let prepared = model::prepare(view);
    let bo = BandOpts {
        now,
        fold_after: opts.fold_after.unwrap_or(crate::view::FOLD_AFTER_DEFAULT),
        stale_after: opts.stale_after.unwrap_or(crate::view::STALE_AFTER_DEFAULT),
        shells: prepared.shells,
    };
    (f.fold_after, f.stale_after) = (bo.fold_after, bo.stale_after);
    f.letters = letters(&prepared);
    let wall = model::wall(&prepared, bo);
    let cx = Cx { now, spin: opts.spin, content };
    let peeking = opts.peek.as_deref().filter(|k| wall.tiles.iter().any(|t| t.agent.window_id == *k) || prepared.agents().chain(&prepared.pinned).chain(&prepared.desk).any(|a| a.window_id == *k));
    f.lines.extend(header(view, &prepared, &wall, usize::from(width), opts, peeking.is_some()));
    if height <= TOP || width == 0 {
        f.lines.retain(|l| l.y < height);
        for l in &mut f.lines {
            l.segs = sl::clip_segs(std::mem::take(&mut l.segs), usize::from(width));
        }
        return f;
    }
    if width < LIST_W || height < LIST_H {
        list(&mut f, &wall, &prepared, cx);
        return f;
    }
    let (w, h) = (width, height - TOP);
    // The shelf's rows: its sections without overflow first, then again
    // with it (the overflow needs the wall's capacity, which needs the
    // shelf's rows).
    let max_rows = shelf::MAX_ROWS.min(usize::from(h) / 4).max(1);
    let mut srows = shelf::rows_for(&shelf::sections(&wall, &[], &prepared, now), usize::from(w), max_rows);
    let keep = |rows: usize| plan(&wall.tiles, now, w, h - rows as u16);
    let mut p = keep(srows);
    let with = |over: &[usize]| {
        let ts: Vec<&Tile> = over.iter().map(|&i| &wall.tiles[i]).collect();
        shelf::rows_for(&shelf::sections(&wall, &ts, &prepared, now), usize::from(w), max_rows)
    };
    let need = with(&p.over);
    if need != srows {
        srows = need;
        p = keep(srows);
    }
    let Plan { big, strip, over, strip_h } = p;
    let wall_h = h - srows as u16;
    f.wall = (0, TOP, w, wall_h);
    let mut shown: Vec<usize> = big.iter().chain(&strip).copied().collect();
    shown.sort_unstable();
    f.order = shown.iter().map(|&i| (wall.tiles[i].agent.window_id.clone(), wall.tiles[i].mood.needs())).collect();
    let peek_tile = peeking.and_then(|k| wall.tiles.iter().find(|t| t.agent.window_id == k).cloned());
    let peek_tile = peek_tile.or_else(|| {
        // A chip's agent peeked: a tile of its own for the peek.
        let k = peeking?;
        let a = prepared.agents().chain(&prepared.pinned).chain(&prepared.desk).find(|a| a.window_id == k)?;
        Some(Tile { agent: a, space: crate::bands::space_of(&prepared, a), need: None, mood: Mood::Idle, filler: true })
    });
    if let Some(t) = peek_tile {
        f.mode = Mode::Peek;
        f.peek = Some(t.agent.window_id.clone());
        let cell = grid::Cell { x: 0, y: TOP, w, h: wall_h };
        let d = tile::draw(&t, cell, cx, true);
        place(&mut f, &t, cell, d, now);
        // The tiles not drawn are still accounted for: the wall's.
        for &i in shown.iter() {
            if wall.tiles[i].agent.window_id != t.agent.window_id {
                f.covers.extend(covering(wall.tiles[i].agent));
            }
        }
    } else if shown.is_empty() {
        empty(&mut f, w, wall_h);
    } else {
        let big_h = wall_h - strip_h;
        let quiet: Vec<bool> = big.iter().map(|&i| wall.tiles[i].quiet(now)).collect();
        let cells = grid::cells(&quiet, 0, TOP, w, big_h);
        let strip_cells = grid::row(strip.len(), 0, TOP + big_h, w, strip_h);
        for (&i, cell) in big.iter().zip(cells).chain(strip.iter().zip(strip_cells)) {
            let t = &wall.tiles[i];
            let d = tile::draw(t, cell, cx, false);
            place(&mut f, t, cell, d, now);
        }
    }
    let over_tiles: Vec<&Tile> = over.iter().map(|&i| &wall.tiles[i]).collect();
    let secs = shelf::sections(&wall, &over_tiles, &prepared, now);
    let sy = TOP + wall_h;
    f.shelf = (sy, srows as u16);
    let rows = shelf::draw(secs, usize::from(w), srows, sy);
    let drawn = rows.len();
    for (k, r) in rows.into_iter().enumerate() {
        f.lines.push(Line { x: 0, y: sy + k as u16, segs: r.segs });
        f.hits.extend(r.hits);
        f.covers.extend(r.covers);
    }
    for k in drawn..srows {
        f.lines.push(Line { x: 0, y: sy + k as u16, segs: vec![seg(" ".repeat(usize::from(w)), "text")] });
    }
    f
}

/// No agent at all: one quiet panel over the wall (never a blank screen).
fn empty(f: &mut Frame, w: u16, h: u16) {
    let (w, h) = (usize::from(w), usize::from(h));
    let e = |s: String| seg(s, tile::EDGE);
    f.lines.push(Line { x: 0, y: TOP, segs: vec![e(format!("┌{}┐", "─".repeat(w - 2)))] });
    for i in 1..h - 1 {
        let t = if i == (h - 1) / 2 { crate::text::wez::clip("no agents running · the spaces are on the shelf", w - 4) } else { String::new() };
        let pad = (w - 4 - crate::text::wez::dwidth(&t)) / 2;
        let mid = fit(w - 4, vec![seg(" ".repeat(pad), "text"), seg(t, sl::PLACEHOLDER)], vec![], None);
        let mut v = vec![e("│ ".into())];
        v.extend(mid);
        v.push(e(" │".into()));
        f.lines.push(Line { x: 0, y: TOP + i as u16, segs: v });
    }
    f.lines.push(Line { x: 0, y: TOP + h as u16 - 1, segs: vec![e(format!("└{}┘", "─".repeat(w - 2)))] });
}

/// A tile drawn into the frame.
fn place(f: &mut Frame, t: &Tile, cell: grid::Cell, d: tile::Drawn, now: f64) {
    f.lines.extend(d.lines);
    f.hits.extend(d.hits);
    f.covers.extend(d.covers);
    f.spin |= d.spin;
    if d.tail {
        f.tails.push(t.agent.window_id.clone());
    }
    f.tiles.push(Placed { key: t.agent.window_id.clone(), cell, mood: t.mood, quiet: t.quiet(now) });
}

/// The quiet strip's tiles: this tall (title border, headline, You, three
/// lines of reply, footer border), at least [`grid::MIN_W`] wide.
pub const STRIP_H: u16 = 7;
/// A lone active tile is at most about this wide: quiet ones join it.
const LONE_W: u16 = 110;

/// Where the wall's tiles go (indices into the wall's, each list in the
/// stable order): the BIG grid, the quiet STRIP under it, the shelf.
#[derive(Debug, Clone, Default, PartialEq)]
struct Plan {
    big: Vec<usize>,
    strip: Vec<usize>,
    over: Vec<usize>,
    /// The strip's height (0: no strip).
    strip_h: u16,
}

/// The wall's plan in `w` x `wh`. ACTIVE tiles (needs-you, failed, done,
/// working, idle within [`super::model::QUIET_AFTER`]) take the big grid;
/// QUIET ones (older idle) one strip of short tiles under it, as many
/// across as fit, the rest the shelf's. No active tile: the most recent
/// quiet ones are promoted (never an empty wall); a lone active tile: the
/// next most recent beside it, so it is at most about [`LONE_W`] wide.
fn plan(tiles: &[Tile], now: f64, w: u16, wh: u16) -> Plan {
    let (active, quiet): (Vec<usize>, Vec<usize>) = (0..tiles.len()).partition(|&i| !tiles[i].quiet(now));
    // The quiet ones, most recent first.
    let mut recent = quiet.clone();
    recent.sort_by_key(|&i| (std::cmp::Reverse(tiles[i].agent.since.unwrap_or(i64::MIN)), i));
    let promote = match active.len() {
        0 => model::MIN_TILES,
        1 if w >= LONE_W + grid::MIN_W => usize::from(w.div_ceil(LONE_W)) - 1,
        _ => 0,
    }
    .min(recent.len());
    let mut big: Vec<usize> = active.iter().copied().chain(recent[..promote].iter().copied()).collect();
    big.sort_unstable();
    let rest: Vec<usize> = recent[promote..].to_vec();
    let min_big = if w < grid::ONE_COLUMN_UNDER { grid::MIN_H_NARROW } else { grid::MIN_H };
    // (The strip only when the big grid keeps every tile it would hold
    // without it: a quiet tile never pushes an active one to the shelf.)
    let strip_h = if !rest.is_empty() && wh >= STRIP_H + min_big && grid::fits(w, wh - STRIP_H) >= big.len().min(grid::fits(w, wh)) { STRIP_H } else { 0 };
    let across = if strip_h > 0 { usize::from((w / grid::MIN_W).max(1)) } else { 0 };
    let mut strip: Vec<usize> = rest.iter().take(across).copied().collect();
    strip.sort_unstable();
    let big_h = wh - strip_h;
    let (keep, over_big) = split(tiles, &big, grid::fits(w, big_h), grid::most(w, big_h));
    let mut over: Vec<usize> = over_big.into_iter().chain(rest.iter().skip(across).copied()).collect();
    over.sort_unstable();
    Plan { big: keep, strip, over, strip_h }
}

/// Of the tiles `idx` (in order), those kept on a grid holding `cap` and
/// the rest: needs-you always kept (up to `most`, all the grid holds
/// squeezed: past that not even they fit); then done, working, idle, the
/// stable order breaking ties.
fn split(tiles: &[Tile], idx: &[usize], cap: usize, most: usize) -> (Vec<usize>, Vec<usize>) {
    let needs = idx.iter().filter(|&&i| tiles[i].mood.needs()).count();
    let cap = cap.max(needs).min(most);
    let mut rank: Vec<usize> = idx.to_vec();
    rank.sort_by_key(|&i| (tiles[i].mood.keep_rank(), tiles[i].filler, i));
    let mut keep: Vec<usize> = rank[..cap.min(rank.len())].to_vec();
    keep.sort_unstable();
    let over = idx.iter().copied().filter(|i| !keep.contains(i)).collect();
    (keep, over)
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

// ---------------------------------------------------------------- the header

/// The title line and its rule: what is out, the clock, the keys, and
/// where esc takes him; shorter forms until it fits (never cut).
fn header(view: &ViewModel, p: &ViewModel, wall: &model::Wall, w: usize, opts: &Opts, peek: bool) -> Vec<Line> {
    let roots = wall.tiles.iter().map(|t| t.agent).chain(wall.pinned.iter().copied()).chain(wall.idle.iter().copied());
    let all: Vec<&crate::view::Agent> = roots.flat_map(|a| std::iter::once(a).chain(&a.nested)).collect();
    let working = all.iter().filter(|a| a.cat == Some(Cat::Working)).count();
    let idle = wall.tiles.iter().filter(|t| t.mood == Mood::Idle).count() + wall.pinned.len() + wall.idle.len();
    let mut facts: Vec<Seg> = Vec::new();
    let mut fact = |s: String, hue: &'static str| {
        facts.push(seg(" · ", "overlay"));
        facts.push(seg(s, hue));
    };
    if working > 0 {
        fact(format!("{working} working"), "blue");
    }
    if !view.needs.is_empty() {
        fact(format!("{} need{} you", view.needs.len(), if view.needs.len() == 1 { "s" } else { "" }), "yellow");
    }
    if idle > 0 {
        fact(format!("{idle} idle"), "overlay2");
    }
    if !wall.parked.is_empty() {
        fact(format!("{} parked", wall.parked.len()), "overlay2");
    }
    let back = view.cur_session.as_deref().and_then(|s| p.spaces.iter().find(|sp| sp.name == s)).map(|sp| sp.label());
    let key = |k: &str| bold(k.to_string(), "blue");
    let word = |t: &str| seg(t.to_string(), "overlay2");
    // The right side, richest first.
    let right = |clock: bool, moves: bool, select: bool, place: bool| -> Vec<Seg> {
        if let Some(m) = opts.msg.as_deref().filter(|m| !m.is_empty()) {
            return vec![bold("✕ ", "red"), seg(m.to_string(), "red"), seg(" ", "text")];
        }
        let mut v = Vec::new();
        if clock && !opts.clock.is_empty() {
            v.push(word(&format!("{} · ", opts.clock)));
        }
        if moves {
            v.extend([key("←↑↓→"), word(" move · ")]);
        }
        if select {
            v.extend([key("a-z"), word(" select · ")]);
        }
        if peek {
            v.extend([key("␣"), word("/"), key("esc"), word(" back to the wall · "), key("⏎"), word(" go")]);
        } else {
            v.extend([key("␣"), word(" peek · "), key("⏎"), word(" go · "), key("esc"), word(" back")]);
            if let Some(b) = back.as_ref().filter(|_| place) {
                v.push(word(&format!(" to {b}")));
            }
        }
        v.push(seg(" ", "text"));
        v
    };
    let title = |n: usize| {
        let mut v = vec![bold(if peek { " OVERVIEW · PEEK" } else { " OVERVIEW" }, "text")];
        v.extend(facts.iter().take(n * 2).cloned());
        v
    };
    let nf = facts.len() / 2;
    let mut forms: Vec<(Vec<Seg>, Vec<Seg>)> = Vec::new();
    forms.push((title(nf), right(true, true, true, true)));
    forms.push((title(nf), right(false, true, true, true)));
    forms.push((title(nf), right(false, false, true, true)));
    forms.push((title(nf), right(false, false, false, true)));
    for n in (0..nf).rev() {
        forms.push((title(n), right(false, false, false, true)));
    }
    forms.push((title(0), right(false, false, false, false)));
    if opts.msg.as_deref().is_none_or(str::is_empty) {
        forms.push((vec![bold(" OVERVIEW", "text")], vec![key("⏎"), word(" go · "), key("esc"), word(" back ")]));
        forms.push((Vec::new(), vec![key("esc"), word(" back ")]));
    }
    let n = forms.len();
    let (l, r) = forms.into_iter().enumerate().find(|(i, (l, r))| *i + 1 == n || width(l) + width(r) < w).map(|(_, f)| f).unwrap_or_default();
    vec![Line { x: 0, y: 0, segs: fit(w, l, r, None) }, Line { x: 0, y: 1, segs: vec![seg("─".repeat(w), "surface1")] }]
}

// ---------------------------------------------------------------- the list

/// A small window: every tile, pin, idle agent, shell and space one line
/// each while they fit, the rest counted on the last row.
fn list(f: &mut Frame, wall: &model::Wall, p: &ViewModel, cx: Cx) {
    let w = usize::from(f.width);
    let rows = usize::from(f.height - TOP);
    struct Item {
        segs: Vec<Seg>,
        hit: (Target, String, Option<Letter>),
        covers: Vec<(String, String)>,
        needs: bool,
    }
    let mut items: Vec<Item> = Vec::new();
    for t in &wall.tiles {
        let a = t.agent;
        let mut left = Vec::new();
        if let Some(wd) = sl::word_at(a, cx.spin).filter(|w| !w.glyph.is_empty()) {
            left.push(bold(format!("{} ", wd.glyph), wd.hue));
        }
        left.push(letter_seg(a, space_ink(t.space)));
        left.push(seg(a.title.clone(), "text"));
        let ag = crate::text::ago(a.since, cx.now);
        f.spin |= a.cat == Some(Cat::Working);
        items.push(Item { segs: fit(w, left, vec![seg(format!(" {ag}"), "overlay2")], None), hit: (go(t.target()), a.window_id.clone(), a.letter), covers: covering(a), needs: t.mood.needs() });
    }
    let sp = |a: &crate::view::Agent| crate::bands::space_of(p, a);
    for a in wall.pinned.iter().chain(&wall.idle) {
        let segs = fit(w, vec![letter_seg(a, space_ink(sp(a))), seg(a.title.clone(), "overlay2")], vec![], None);
        items.push(Item { segs, hit: (go(a), a.window_id.clone(), a.letter), covers: covering(a), needs: false });
    }
    for s in &wall.shells {
        let segs = fit(w, vec![letter_seg(s, space_ink(sp(s))), seg(s.shell.clone(), "green")], vec![], None);
        items.push(Item { segs, hit: (Target::Shell { win: s.window_id.clone(), session: s.session.clone() }, s.window_id.clone(), s.letter), covers: vec![(s.session.clone(), s.window_id.clone())], needs: false });
    }
    let parked: Vec<(String, String)> = wall.parked.iter().map(|q| (q.agent.session.clone(), q.agent.window_id.clone())).collect();
    let n = items.len();
    let show = if n <= rows { n } else { rows.saturating_sub(1) };
    // Needs-you first when they do not all fit.
    let mut order: Vec<usize> = (0..n).collect();
    if show < n {
        order.sort_by_key(|&i| (!items[i].needs, i));
    }
    let mut kept: Vec<usize> = order[..show].to_vec();
    kept.sort_unstable();
    let mut y = TOP;
    let mut rest: Vec<(String, String)> = Vec::new();
    for (i, it) in items.into_iter().enumerate() {
        if kept.contains(&i) {
            f.lines.push(Line { x: 0, y, segs: it.segs });
            f.hits.push(Hit { x: 0, y, w: w as u16, h: 1, target: it.hit.0, key: it.hit.1, letter: it.hit.2, kind: HitKind::Chip, needs: it.needs });
            f.covers.extend(it.covers);
            y += 1;
        } else {
            rest.extend(it.covers);
        }
    }
    f.covers.extend(parked);
    if show < n {
        f.lines.push(Line { x: 0, y, segs: fit(w, vec![seg(format!("+{} more", n - show), sl::LABEL)], vec![], None) });
        f.covers.extend(rest);
    }
    f.mode = Mode::List;
    f.order = wall.tiles.iter().filter(|t| f.hits.iter().any(|h| h.key == t.agent.window_id)).map(|t| (t.agent.window_id.clone(), t.mood.needs())).collect();
}

// ---------------------------------------------------------------- painting

/// Draw `f` into `buf` (its area the frame's size), the selection (`sel`, a
/// [`Hit::key`]) marked: a tile's border heavy (lavender unless its mood
/// colours it), a chip or row on the selection's ground.
pub fn paint(f: &Frame, sel: Option<&str>, buf: &mut Buffer) {
    let area = buf.area;
    let canvas = Ink::Canvas.color();
    buf.set_style(area, Style::default().fg(crate::palette::color("text")).bg(canvas));
    for l in &f.lines {
        if l.y < area.height && l.x < area.width {
            sl::put(buf, usize::from(l.x), area.y + l.y, &l.segs, canvas);
        }
    }
    let Some(h) = sel.and_then(|k| f.hit(k)) else { return };
    if h.kind == HitKind::Tile {
        if let Some(p) = f.tiles.iter().find(|p| p.key == h.key) {
            heavy(buf, p);
        }
        return;
    }
    let bg = Ink::Pal(SEL_BG).color();
    for y in h.y..(h.y + h.h).min(area.height) {
        for x in h.x..(h.x + h.w).min(area.width) {
            buf[(area.x + x, area.y + y)].set_bg(bg);
        }
    }
}

/// A selected tile's border redrawn heavy.
fn heavy(buf: &mut Buffer, p: &Placed) {
    let area = buf.area;
    let c = p.cell;
    let ink = match p.mood {
        Mood::Asking | Mood::Failed => tile::edge_ink(p.mood),
        _ => Ink::Pal(SEL_EDGE),
    }
    .color();
    let swap = |s: &str| -> Option<&'static str> {
        Some(match s {
            "┌" => "┏",
            "┐" => "┓",
            "└" => "┗",
            "┘" => "┛",
            "─" => "━",
            "│" => "┃",
            _ => return None,
        })
    };
    let edge = |x: u16, y: u16| y == c.y || y + 1 == c.y + c.h || x == c.x || x + 1 == c.x + c.w;
    for y in c.y..(c.y + c.h).min(area.height) {
        for x in c.x..(c.x + c.w).min(area.width) {
            if !edge(x, y) {
                continue;
            }
            let cell = &mut buf[(area.x + x, area.y + y)];
            // (The border's own glyphs only: the title, the timeline and the
            // facts on it stay.)
            if let Some(h) = swap(cell.symbol()) {
                if cell.fg == tile::edge_ink(p.mood).color() {
                    cell.set_symbol(h);
                    cell.set_fg(ink);
                    cell.modifier.insert(Modifier::BOLD);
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
