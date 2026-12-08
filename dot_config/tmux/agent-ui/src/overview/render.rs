//! The overview's pure half: a view, its content and a size in, the whole
//! screen out ([`Frame`]). No I/O.
//!
//! ONE list of agents in the ⌥W menu's chrome (a framed panel, the counts
//! on its top edge, a rule per section, the keys at the foot), each agent
//! a herdr-style two-row card ([`super::card`]), the sections in
//! [`model::ORDER`]: WORKING, NEEDS YOU, DONE, then IDLE folded to one or
//! two lines of letter chips. Parked rows are a count on the top edge.
//! Never a pane's contents, never a shell.
//!
//! ```text
//! ╭─ overview · ◐ 2 working · ◉ 1 needs you · ○ 6 idle ─────── 10:36 ─╮
//! │ WORKING ─────────────────────────────────────────────────────── 2 │
//! │▎w  ✳✳✳ Agent collaboration   config-tmux  ~1h ▰▰▰▱▱▱▱▱▱▱  34%     │
//! │▎        12 bugs confirmed, dispatching      ↳ 3 of 6 working · 9m │
//! │         ↳ ◐ Fix done-flash  editing hooks.rs       ~5m        40% │
//! │ IDLE ────────────────────────────────────────────────────────── 6 │
//! │  h Pdfpane Artifact · j CS35L Final Prep · s CCI Hartree …  +2    │
//! ├───────────────────────────────────────────────────────────────────┤
//! │  a-z go   ↑↓ ⇥ move   ⏎ open   esc close                          │
//! ╰───────────────────────────────────────────────────────────────────╯
//! ```
//!
//! The panel is at most [`PANEL_MAX`] wide, centred; under [`FRAME_W`] x
//! [`FRAME_H`] it drops its frame and footer. More cards than fit: the
//! list scrolls by whole cards to keep the selection in view (moving only
//! as far as it needs from the last frame's), `↑N`/`↓N more` saying what
//! is out of view.

use super::card::{self, covering, go, space_ink};
use super::feed::Content;
use super::model::{self, Col, Tile, ORDER};
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, clip_segs, fit, seg, width, Hue, Ink, Seg, Target};
use crate::text::wez::{clip, dwidth};
use crate::view::ViewModel;
use ratatui::buffer::Buffer;
use ratatui::style::Style;

/// The panel's widest.
pub const PANEL_MAX: u16 = 132;
/// Smaller than this: no frame, no footer.
pub const FRAME_W: u16 = 30;
pub const FRAME_H: u16 = 8;
/// IDLE's chip lines at most.
pub const IDLE_LINES: usize = 2;
/// The frame's ink.
const RULE: Hue = "surface1";

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A card (its two rows): what the arrows walk.
    Card,
    /// A kid's row under its card.
    Kid,
    /// An idle agent's chip.
    Chip,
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
    /// Every card's key in list order, drawn or scrolled out: what the
    /// arrows and ⇥ walk.
    pub order: Vec<String>,
    /// The first block drawn (its scroll): kept to the next frame.
    pub off: usize,
    /// The selected card: the one asked for while it is listed, else the
    /// default ([`pick`]).
    pub sel: Option<String>,
    /// The panel (x, width) and the body's rows (first, count).
    pub panel: (u16, u16),
    pub body: (u16, u16),
    /// Every lettered agent and shell of the VIEW, drawn or not, and where
    /// its letter goes.
    pub letters: Vec<(Letter, Target)>,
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

    /// Where card `key` is in the list.
    pub fn place(&self, key: &str) -> Option<usize> {
        self.order.iter().position(|k| k == key)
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
    /// The last frame's scroll ([`Frame::off`]).
    pub off: usize,
}

/// The default selection: `want` while it is a card, else the first
/// needs-you card, else the client's own tab's (`here`), else the first
/// working card, else the first card (idle agents are chips, not cards).
pub fn pick(b: &model::Board, want: Option<&str>, here: Option<&str>) -> Option<String> {
    let cards = || b.cards().filter(|t| t.mood.col() != Col::Idle);
    let has = |k: &&str| cards().any(|t| t.agent.window_id == *k);
    let first = |c: Col| b.col(c).first().map(|t| t.agent.window_id.as_str());
    want.filter(has).or_else(|| first(Col::Needs)).or_else(|| here.filter(has)).or_else(|| first(Col::Working)).or_else(|| cards().next().map(|t| t.agent.window_id.as_str())).map(str::to_string)
}

/// A block of the list: rows `w` wide, relative hits, who it stands for,
/// and its card's key.
#[derive(Debug, Clone, Default)]
struct Block {
    rows: Vec<Vec<Seg>>,
    /// (x, row, w, h, target, key, kind), relative to the block.
    hits: Vec<(u16, u16, u16, u16, Target, String, HitKind)>,
    covers: Vec<(String, String)>,
    card: Option<String>,
}

/// The whole screen.
pub fn layout(view: &ViewModel, content: &Content, width: u16, height: u16, opts: &Opts) -> Frame {
    let mut f = Frame { width, height, ..Frame::default() };
    let now = opts.now.unwrap_or(view.now);
    let prepared = model::prepare(view);
    f.letters = letters(&prepared);
    let b = model::board(&prepared);
    f.sel = pick(&b, opts.sel.as_deref(), opts.here.as_deref());
    let framed = width >= FRAME_W && height >= FRAME_H;
    let pw = width.min(PANEL_MAX);
    let px = (width - pw) / 2;
    f.panel = (px, pw);
    // The body: inside the frame (a column of margin each side), else the
    // whole screen under the header line.
    let (bx, bw, by, bh) = if framed { (px + 1, pw.saturating_sub(2), 1, height.saturating_sub(4)) } else { (px, pw, 1, height.saturating_sub(1)) };
    f.body = (by, bh);
    if height > 0 && width > 0 {
        f.lines.push(Line { x: px, y: 0, segs: header(&b, usize::from(pw), opts, framed, now) });
    }
    if framed {
        for y in 1..height - 3 {
            f.lines.push(Line { x: px, y, segs: vec![seg("│", RULE)] });
            f.lines.push(Line { x: px + pw - 1, y, segs: vec![seg("│", RULE)] });
        }
        let inner = usize::from(pw) - 2;
        f.lines.push(Line { x: px, y: height - 3, segs: vec![seg(format!("├{}┤", "─".repeat(inner)), RULE)] });
        let mut foot = vec![seg("│", RULE)];
        foot.extend(footer(inner));
        foot.push(seg("│", RULE));
        f.lines.push(Line { x: px, y: height - 2, segs: foot });
        f.lines.push(Line { x: px, y: height - 1, segs: vec![seg(format!("╰{}╯", "─".repeat(inner)), RULE)] });
    }
    let blocks = blocks(&b, content, usize::from(bw), f.sel.as_deref(), now);
    f.order = blocks.iter().filter_map(|k| k.card.clone()).collect();
    f.covers.extend(blocks.iter().flat_map(|k| k.covers.iter().cloned()));
    f.covers.extend(b.parked.iter().map(|q| (q.agent.session.clone(), q.agent.window_id.clone())));
    if bw == 0 || bh == 0 {
        return f;
    }
    if blocks.is_empty() {
        let msg = "no agents running";
        let pad = usize::from(bw).saturating_sub(dwidth(msg)) / 2;
        f.lines.push(Line { x: bx, y: by + bh / 2, segs: fit(usize::from(bw), vec![seg(" ".repeat(pad), "text"), seg(msg, sl::PLACEHOLDER)], vec![], None) });
        return f;
    }
    // The window of blocks that holds the selection.
    let heights: Vec<usize> = blocks.iter().map(|k| k.rows.len()).collect();
    let at = f.sel.as_deref().and_then(|s| blocks.iter().position(|k| k.card.as_deref() == Some(s)));
    // (A card's section rule comes with it when it is the first in view.)
    let at = at.map(|i| if i > 0 && blocks[i - 1].card.is_none() && blocks[i - 1].hits.is_empty() { (i - 1, i) } else { (i, i) });
    let (off, end) = window(&heights, usize::from(bh), opts.off, at);
    f.off = off;
    let mut y = by;
    let last = by + bh;
    if off > 0 {
        let n = blocks[..off].iter().filter(|k| k.card.is_some()).count();
        let t = if n > 0 { format!("  ↑{n} more") } else { "  ↑".to_string() };
        f.lines.push(Line { x: bx, y, segs: fit(usize::from(bw), vec![seg(t, sl::LABEL)], vec![], None) });
        y += 1;
    }
    let below = end < blocks.len();
    let stop = if below { last - 1 } else { last };
    for k in &blocks[off..end] {
        for (r, row) in k.rows.iter().enumerate() {
            let ry = y + r as u16;
            if ry >= stop {
                break;
            }
            f.lines.push(Line { x: bx, y: ry, segs: clip_segs(row.clone(), usize::from(bw)) });
        }
        for (hx, hy, hw, hh, target, key, kind) in &k.hits {
            let top = y + hy;
            if top >= stop {
                continue;
            }
            let h = (*hh).min(stop - top);
            if *hx >= bw {
                continue;
            }
            f.hits.push(Hit { x: bx + hx, y: top, w: (*hw).min(bw - hx), h, target: target.clone(), key: key.clone(), kind: *kind });
        }
        y += k.rows.len() as u16;
    }
    if below {
        let n = blocks[end..].iter().filter(|k| k.card.is_some()).count();
        let t = if n > 0 { format!("  ↓{n} more") } else { "  ↓ more".to_string() };
        f.lines.push(Line { x: bx, y: last - 1, segs: fit(usize::from(bw), vec![seg(t, sl::LABEL)], vec![], None) });
    }
    f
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

/// A section's rule: its name and count.
fn rule(c: Col, n: usize, w: usize) -> Vec<Seg> {
    let left = vec![seg(" ", "text"), bold(c.name(), c.hue()), seg(" ", "text")];
    let right = vec![seg(format!(" {n} "), sl::LABEL)];
    fit(w, left, right, Some(('─', RULE)))
}

/// The list's blocks: per section in [`ORDER`] its rule, then its cards
/// (IDLE: its chip lines).
fn blocks(b: &model::Board, content: &Content, w: usize, sel: Option<&str>, now: f64) -> Vec<Block> {
    let mut out = Vec::new();
    let texts = |k: &str| content.texts.get(k);
    let mut zebra = false;
    for c in ORDER {
        let ts = b.col(c);
        if ts.is_empty() {
            continue;
        }
        out.push(Block { rows: vec![rule(c, ts.len(), w)], ..Block::default() });
        if c == Col::Idle {
            out.extend(idle(ts, w));
            continue;
        }
        for t in ts {
            let s = sel == Some(t.agent.window_id.as_str());
            let rows = card::draw(t, texts, w, s, zebra, now);
            zebra = !zebra;
            let mut hits = vec![(0, 0, w as u16, 2, go(t.target()), t.agent.window_id.clone(), HitKind::Card)];
            // Each kid row goes to its kid.
            for (i, k) in card::busy_kids(t.agent).into_iter().take(card::KID_ROWS).enumerate() {
                hits.push((0, 2 + i as u16, w as u16, 1, go(k), k.window_id.clone(), HitKind::Kid));
            }
            out.push(Block { rows, hits, covers: covering(t.agent), card: Some(t.agent.window_id.clone()) });
        }
    }
    out
}

/// IDLE folded: `letter title` chips, ` · ` between, at most
/// [`IDLE_LINES`] lines `w` wide, the rest `+N` (still a letter away).
fn idle(ts: &[Tile], w: usize) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut cur = Block::default();
    let mut row: Vec<Seg> = vec![seg("  ", "text")];
    let more_w = 6;
    for (i, t) in ts.iter().enumerate() {
        let a = t.agent;
        let title = clip(&a.title, 28);
        let chip = vec![card::letter_seg(a, space_ink(t.space)), seg(title, "sub")];
        let sep = if width(&row) > 2 { vec![seg(" · ", "overlay")] } else { Vec::new() };
        let cw = width(&chip) + width(&sep);
        let last_line = out.len() + 1 == IDLE_LINES;
        let rest_after = ts.len() - i - 1;
        let room = w.saturating_sub(if last_line && rest_after > 0 { more_w } else { 0 });
        if width(&row) + cw > room {
            if last_line || w < 12 {
                // The rest counted on this line.
                let n = ts.len() - i;
                row.push(seg(format!("  +{n}"), sl::LABEL));
                cur.covers.extend(ts[i..].iter().flat_map(|t| covering(t.agent)));
                break;
            }
            cur.rows.push(fit(w, std::mem::take(&mut row), vec![], None));
            out.push(std::mem::take(&mut cur));
            row = vec![seg("  ", "text")];
            if width(&row) + width(&chip) > w {
                // (Not even one chip fits a line: count them all.)
                row.push(seg(format!("+{}", ts.len() - i), sl::LABEL));
                cur.covers.extend(ts[i..].iter().flat_map(|t| covering(t.agent)));
                break;
            }
            let x = width(&row) as u16;
            cur.hits.push((x, 0, width(&chip) as u16, 1, go(a), a.window_id.clone(), HitKind::Chip));
            row.extend(chip);
        } else {
            row.extend(sep);
            let x = width(&row) as u16;
            cur.hits.push((x, 0, width(&chip) as u16, 1, go(a), a.window_id.clone(), HitKind::Chip));
            row.extend(chip);
        }
        cur.covers.extend(covering(a));
    }
    cur.rows.push(fit(w, row, vec![], None));
    out.push(cur);
    out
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

/// The top edge: `╭─ overview · ◐ 2 working · … ─── 10:36 ─╮` (framed), or a
/// plain title line; facts dropped from the right until it fits, never cut.
fn header(b: &model::Board, w: usize, opts: &Opts, framed: bool, _now: f64) -> Vec<Seg> {
    let n = |c: Col| b.col(c).len();
    let mut facts: Vec<Seg> = Vec::new();
    let mut fact = |glyph: &str, s: String, hue: &'static str| {
        facts.push(seg(" · ", "overlay"));
        facts.push(seg(format!("{glyph} {s}"), hue));
    };
    if n(Col::Working) > 0 {
        fact("◐", format!("{} working", n(Col::Working)), "blue");
    }
    if n(Col::Needs) > 0 {
        fact("◉", format!("{} need{} you", n(Col::Needs), if n(Col::Needs) == 1 { "s" } else { "" }), "yellow");
    }
    if n(Col::Done) > 0 {
        fact("✓", format!("{} done", n(Col::Done)), "green");
    }
    if n(Col::Idle) > 0 {
        fact("○", format!("{} idle", n(Col::Idle)), "overlay2");
    }
    if !b.parked.is_empty() {
        fact("▪", format!("{} parked", b.parked.len()), "overlay2");
    }
    let right = |clock: bool| -> Vec<Seg> {
        let mut v = Vec::new();
        if let Some(m) = opts.msg.as_deref().filter(|m| !m.is_empty()) {
            v.extend([bold(" ✕ ", "red"), seg(format!("{m} "), "red")]);
        } else if clock && !opts.clock.is_empty() {
            v.push(seg(format!(" {} ", opts.clock), "overlay2"));
        }
        if framed {
            v.push(seg("─╮", RULE));
        }
        v
    };
    let title = |k: usize| {
        let mut v = if framed { vec![seg("╭─ ", RULE)] } else { vec![seg(" ", "text")] };
        v.push(bold("overview", "text"));
        v.extend(facts.iter().take(k * 2).cloned());
        v.push(seg(" ", "text"));
        v
    };
    let nf = facts.len() / 2;
    let fill = if framed { Some(('─', RULE)) } else { None };
    for k in (0..=nf).rev() {
        for clock in [true, false] {
            let (l, r) = (title(k), right(clock));
            if width(&l) + width(&r) <= w {
                return fit(w, l, r, fill);
            }
        }
    }
    clip_segs(fit(w.max(width(&right(false))), title(0), right(false), fill), w)
}

/// The keys: `a-z go   ↑↓ ⇥ move   ⏎ open   esc close`, the last ones
/// dropped first when narrow.
fn footer(w: usize) -> Vec<Seg> {
    let items = [("a-z", "go"), ("↑↓ ⇥", "move"), ("⏎", "open"), ("esc", "close")];
    let item = |(k, t): (&str, &str)| vec![seg("  ", "text"), bold(k.to_string(), "blue"), seg(format!(" {t}"), "overlay2")];
    // The way out first: esc stays longest.
    for keep in (1..=items.len()).rev() {
        let mut chosen: Vec<(&str, &str)> = items[..keep - 1].to_vec();
        chosen.push(items[items.len() - 1]);
        if keep == items.len() {
            chosen = items.to_vec();
        }
        let v: Vec<Seg> = chosen.into_iter().flat_map(item).collect();
        if width(&v) <= w {
            return fit(w, v, vec![], None);
        }
    }
    fit(w, vec![], vec![], None)
}

// ---------------------------------------------------------------- painting

/// Draw `f` into `buf` (its area the frame's size).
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

/// A buffer as plain text lines (the cells under a wide glyph skipped, as a
/// terminal shows them): the frames for review, `--once --plain`.
pub fn plain(buf: &Buffer) -> Vec<String> {
    crate::menu::render::dump(buf, false)
}
