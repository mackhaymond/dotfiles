//! The overview's pure half: a view, its content and a size in, the whole
//! screen out ([`Frame`]). No I/O.
//!
//! ```text
//!  OVERVIEW · 3 working · 1 needs you · 5 idle       16:20 · ←→↑↓ move · … · esc back
//! ────────────────────────────────────────────────────────────────────────────────────
//!  ● NEEDS YOU 1        ● WORKING 2          ● DONE 0             ● IDLE 5
//! ▎ ◆ y Agent coll… main  ◆ k Board     main                        ◆ d CCI…   cs35l
//! ▎ Can I delete…    4m   40% tests       2m                        The fix is in.  1h
//!                                                                    +3 more
//! ━━ y  Agent collaboration · main · live ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ ● kid task ━━
//! (the selected agent's pane, live, its newest rows)
//!  SHELLS  e zsh  │  SPACES  ⌘1 main  ⌘2 tmux  │  PARKED 9
//! ```
//!
//! The header line and its rule; the BOARD band ([`super::model::board`]:
//! four columns, NEEDS YOU, WORKING, DONE, IDLE, each a header and its
//! cards, [`super::card`]); the LIVE rail (the selected card's agent, its
//! tab children as chips on the right) and the LIVE PANE (that agent's
//! pane, its newest rows, as the capture worker last read it) filling the
//! rest; the SHELF ([`super::shelf`]) on the last row.
//!
//! An empty column is only as wide as its header; the others share the
//! rest by how many sub-columns of cards each lays out ([`plan`]: the
//! counts that make the band the shortest), a column's cards filling one
//! sub-column top to bottom, then the next. The band is as tall as its
//! tallest column wants, at most [`BAND_CAP`] of the screen and never so
//! tall the pane gets under [`PANE_MIN`] rows; a column with more cards
//! than fit scrolls to keep the selection in view, a dim `+N more` on its
//! last row.
//!
//! A window under [`LIST_W`] x [`LIST_H`]: a list of one-line rows.

use super::card::{self, covering, go, letter_seg, space_ink};
use super::feed::Content;
use super::model::{self, Col, Tile};
use super::shelf;
use crate::bands::BandOpts;
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, cat_hue, clip_segs, fit, seg, width, Hue, Ink, Seg, Target};
use crate::view::ViewModel;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

/// The header's rows (the title line and its rule).
pub const TOP: u16 = 2;
/// Smaller than this: the list.
pub const LIST_W: u16 = 100;
pub const LIST_H: u16 = 20;
/// The band's most, as a share of the screen's height (2/5).
pub const BAND_CAP: (u16, u16) = (2, 5);
/// The live pane's fewest rows (the band shrinks first).
pub const PANE_MIN: u16 = 8;
/// Between two columns.
const GAP: usize = 1;
/// A card's rows, and with the gap under it.
pub const CARD_H: u16 = 2;
const CARD_STEP: usize = 3;
/// A card's narrowest (more sub-columns only while they stay this wide)
/// and widest.
pub const CARD_MIN: usize = 44;
pub const CARD_MAX: usize = 72;
/// The selection's ground in the list.
const SEL_BG: Hue = "sel";
/// The rail when nothing needs him.
const RAIL: Hue = "surface2";

/// What a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A card (both its rows), or a card's row in the list.
    Card,
    /// The live rail and pane: a click goes to the selected agent.
    Pane,
    /// A tab child's chip on the rail.
    Kid,
    /// A shelf chip (a shell, a space), or a shell's row in the list.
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
    /// Its identity across frames: the window id (`home:<space>` for a
    /// space), what the selection holds.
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

/// How the frame is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Board,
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
    /// The accounting: one entry per agent or shell each card, chip, `+N
    /// more` or count stands for, keyed (session, window id).
    pub covers: Vec<(String, String)>,
    /// Every card's key by column ([`Col::ALL`]'s order), in order, drawn
    /// or scrolled out: what the arrows and ⇥ walk.
    pub cols: [Vec<String>; 4],
    /// Each column's first card drawn (its scroll), its sub-columns and
    /// the cards in each: card `i` is in sub-column `(i - off) / per`,
    /// row `(i - off) % per`.
    pub offs: [usize; 4],
    pub subs: [usize; 4],
    pub per: [usize; 4],
    /// The selected card: the one asked for while it is on the board, else
    /// the default ([`pick`]).
    pub sel: Option<String>,
    /// The band (first row, rows), the live pane's area (x, y, w, h: the
    /// rail is the row above it) and the shelf's row.
    pub band: (u16, u16),
    pub pane: (u16, u16, u16, u16),
    pub shelf: u16,
    /// The window the live pane shows: the selected card's target (an
    /// asking child's when the card stands in for one), what ⏎ goes to.
    /// None in the list (no pane).
    pub peek: Option<String>,
    /// Every lettered agent and shell of the VIEW, drawn or not, and where
    /// its letter goes.
    pub letters: Vec<(Letter, Target)>,
}

impl Frame {
    /// What a press at (x, y) acts on.
    pub fn target(&self, x: u16, y: u16) -> Option<Target> {
        self.hit_at(x, y).map(|h| h.target.clone())
    }

    /// The hit at (x, y): the smallest holding it (a kid's chip on the rail
    /// is the kid).
    pub fn hit_at(&self, x: u16, y: u16) -> Option<&Hit> {
        self.hits.iter().filter(|h| h.contains(x, y)).min_by_key(|h| u32::from(h.w) * u32::from(h.h))
    }

    pub fn letter(&self, l: Letter) -> Option<&Target> {
        self.letters.iter().find(|(k, _)| *k == l).map(|(_, t)| t)
    }

    /// Where card `key` is: (column, place in it).
    pub fn place(&self, key: &str) -> Option<(usize, usize)> {
        self.cols.iter().enumerate().find_map(|(c, ks)| ks.iter().position(|k| k == key).map(|i| (c, i)))
    }
}

/// What the frame needs besides the view and its content.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The clock the ages are measured from (None: the view's).
    pub now: Option<f64>,
    /// `@space_fold_hours` and `@agent_stale_after` in seconds as the
    /// sidebar's status block read them; None: the defaults.
    pub fold_after: Option<i64>,
    pub stale_after: Option<i64>,
    /// The local `HH:MM` for the header ("" leaves it out).
    pub clock: String,
    /// Why the last jump failed: on the header until the next key.
    pub msg: Option<String>,
    /// The card selected, and the client's own window (the default's).
    pub sel: Option<String>,
    pub here: Option<String>,
    /// The last frame's scroll ([`Frame::offs`]; the list's in `[0]`): it
    /// moves only as far as the selection needs.
    pub offs: [usize; 4],
}

/// The default selection: `want` while it is a card, else the first
/// needs-you card, else the client's own tab's (`here`), else the first
/// working card, else the first card.
pub fn pick(b: &model::Board, want: Option<&str>, here: Option<&str>) -> Option<String> {
    let has = |k: &&str| b.cards().any(|t| t.agent.window_id == *k);
    let first = |c: Col| b.cols[c as usize].first().map(|t| t.agent.window_id.as_str());
    want.filter(has).or_else(|| first(Col::Needs)).or_else(|| here.filter(has)).or_else(|| first(Col::Working)).or_else(|| b.cards().next().map(|t| t.agent.window_id.as_str())).map(str::to_string)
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
    f.letters = letters(&prepared);
    let b = model::board(&prepared, bo);
    for (c, ts) in b.cols.iter().enumerate() {
        f.cols[c] = ts.iter().map(|t| t.agent.window_id.clone()).collect();
    }
    f.sel = pick(&b, opts.sel.as_deref(), opts.here.as_deref());
    f.lines.extend(header(view, &prepared, &b, usize::from(width), opts, width < LIST_W || height < LIST_H));
    if height <= TOP || width == 0 {
        f.lines.retain(|l| l.y < height);
        for l in &mut f.lines {
            l.segs = clip_segs(std::mem::take(&mut l.segs), usize::from(width));
        }
        return f;
    }
    if width < LIST_W || height < LIST_H {
        list(&mut f, &b, &prepared, now, opts.offs[0]);
        return f;
    }
    let w = usize::from(width);
    // The rows: the band, the rail, the pane, the shelf.
    let avail = height - TOP - 1;
    let p = plan(&b, w);
    let most = p.per.iter().copied().max().unwrap_or(0).max(1);
    let wanted = 1 + (CARD_STEP * most - 1) as u16;
    let cap = (height * BAND_CAP.0 / BAND_CAP.1).max(1 + CARD_H);
    let band = wanted.min(cap).min(avail.saturating_sub(1 + PANE_MIN)).max(1 + CARD_H);
    f.band = (TOP, band);
    board(&mut f, &b, &p, content, now, opts.offs);
    let rail = TOP + band;
    let pane_h = avail - band - 1;
    f.pane = (0, rail + 1, width, pane_h);
    let sel = f.sel.as_deref().and_then(|k| b.cards().find(|t| t.agent.window_id == k));
    live(&mut f, sel, content, w, rail);
    f.shelf = height - 1;
    let r = shelf::draw(shelf::sections(&b, &prepared), w, f.shelf);
    f.lines.push(Line { x: 0, y: f.shelf, segs: r.segs });
    f.hits.extend(r.hits);
    f.covers.extend(r.covers);
    f
}

/// A column's header: its dot, name and count (dim when empty).
fn head(col: Col, n: usize) -> Vec<Seg> {
    let (dot, name) = if n == 0 { ("overlay", "overlay") } else { (col.hue(), "text") };
    vec![seg(" ", "text"), bold("● ", dot), bold(col.name(), name), seg(format!("  {n}"), "overlay2")]
}

/// How the band's width is shared ([`plan`]).
#[derive(Debug, Clone, Default)]
struct Plan {
    /// Each column's width.
    w: [usize; 4],
    /// Its sub-columns (0 for an empty column).
    k: [usize; 4],
    /// Its cards per sub-column with nothing cut: `ceil(n / k)`.
    per: [usize; 4],
}

/// The band's columns: an empty one only as wide as its header (and a
/// gutter); the rest of the width shared among the others by how many
/// sub-columns of cards each takes, the counts that make the band the
/// shortest with cards at least [`CARD_MIN`] wide; a card at most
/// [`CARD_MAX`] (what is left over stays blank on the right).
fn plan(b: &model::Board, w: usize) -> Plan {
    let n: [usize; 4] = std::array::from_fn(|c| b.cols[c].len());
    let mut p = Plan::default();
    for (c, col) in Col::ALL.into_iter().enumerate() {
        if n[c] == 0 {
            p.w[c] = width(&head(col, 0)) + 2;
        }
    }
    let full: Vec<usize> = (0..4).filter(|&c| n[c] > 0).collect();
    let Some(most) = full.iter().map(|&c| n[c]).max() else { return p };
    let room = w.saturating_sub(p.w.iter().sum::<usize>() + 3 * GAP);
    // The least height whose sub-columns all fit (else one each).
    for h in 1..=most {
        let k: Vec<usize> = full.iter().map(|&c| n[c].div_ceil(h)).collect();
        let subs: usize = k.iter().sum();
        if subs * CARD_MIN + (subs - full.len()) * GAP <= room || h == most {
            for (&c, &k) in full.iter().zip(&k) {
                p.k[c] = k;
                p.per[c] = n[c].div_ceil(k);
            }
            break;
        }
    }
    let subs: usize = p.k.iter().sum();
    let cells = room.saturating_sub((subs - full.len()) * GAP);
    let cw = (cells / subs).min(CARD_MAX);
    let mut spare = if cw == CARD_MAX { 0 } else { cells - cw * subs };
    for &c in &full {
        let extra = spare.min(p.k[c]);
        spare -= extra;
        p.w[c] = p.k[c] * cw + (p.k[c] - 1) * GAP + extra;
    }
    p
}

/// A column `w` wide's `k` sub-columns: each one's x (from the column's)
/// and width.
fn sub_cols(w: usize, k: usize) -> Vec<(usize, usize)> {
    let k = k.max(1);
    let cells = w.saturating_sub((k - 1) * GAP);
    let mut x = 0;
    (0..k)
        .map(|s| {
            let cw = cells / k + usize::from(s < cells % k);
            let at = x;
            x += cw + GAP;
            (at, cw)
        })
        .collect()
}

/// A column's scroll: the first card drawn of `n`, in `k` sub-columns of
/// `per`, with card `at` selected (None: not in this column). The last
/// frame's (`prev`) is kept and moves only as far as the selection needs;
/// with sub-columns, in whole sub-columns (the cards keep their places as
/// it moves).
pub fn scroll(prev: usize, at: Option<usize>, n: usize, k: usize, per: usize) -> usize {
    let (k, per) = (k.max(1), per.max(1));
    let unit = if k > 1 { per } else { 1 };
    let window = k * per;
    let most = if n > window { (n - window).div_ceil(unit) * unit } else { 0 };
    let off = prev.min(most) / unit * unit;
    let Some(at) = at else { return off };
    if at < off {
        at / unit * unit
    } else if at >= off + window {
        (at + 1 - window).div_ceil(unit) * unit
    } else {
        off
    }
}

/// The four columns, their headers and cards: a column's cards fill its
/// first sub-column top to bottom, then the next.
fn board(f: &mut Frame, b: &model::Board, p: &Plan, content: &Content, now: f64, prev: [usize; 4]) {
    let (y0, band) = f.band;
    let rows = usize::from(band - 1);
    let fits = (rows + 1) / CARD_STEP;
    let mut x = 0usize;
    for (c, col) in Col::ALL.into_iter().enumerate() {
        let ts = &b.cols[c];
        let cw = p.w[c];
        f.covers.extend(ts.iter().flat_map(|t| covering(t.agent)));
        if ts.is_empty() {
            f.lines.push(Line { x: x as u16, y: y0, segs: fit(cw, head(col, 0), vec![], None) });
            x += cw + GAP;
            continue;
        }
        // The cards that fit, scrolled to keep the selection in view.
        let k = p.k[c];
        let (per, more) = if p.per[c] <= fits.max(1) { (p.per[c], false) } else { ((rows / CARD_STEP).max(1), true) };
        let at = f.sel.as_deref().and_then(|s| ts.iter().position(|t| t.agent.window_id == s));
        let off = scroll(prev[c], at, ts.len(), k, per);
        let shown = (k * per).min(ts.len() - off);
        (f.offs[c], f.subs[c], f.per[c]) = (off, k, per);
        let subs = sub_cols(cw, k);
        for (j, t) in ts.iter().enumerate().skip(off).take(shown) {
            let (s, r) = ((j - off) / per, (j - off) % per);
            let (sx, sw) = subs[s];
            let (cx, y) = ((x + sx) as u16, y0 + 1 + (r * CARD_STEP) as u16);
            let sel = f.sel.as_deref() == Some(t.agent.window_id.as_str());
            f.lines.extend(card::draw(t, content.texts.get(&t.agent.window_id), cx, y, sw, sel, now));
            f.hits.push(card_hit(t, cx, y, sw as u16));
        }
        // Scrolled out above: `↑N` on the header line; below: `+N more` on
        // the band's last row.
        let below = ts.len() - off - shown;
        let up = if off > 0 { vec![seg(format!("↑{off} "), sl::LABEL)] } else { Vec::new() };
        f.lines.push(Line { x: x as u16, y: y0, segs: fit(cw, head(col, ts.len()), up, None) });
        if more && below > 0 && rows >= CARD_STEP {
            f.lines.push(Line { x: x as u16, y: y0 + rows as u16, segs: fit(cw, vec![seg(format!("  +{below} more"), sl::LABEL)], vec![], None) });
        }
        x += cw + GAP;
    }
}

fn card_hit(t: &Tile, x: u16, y: u16, w: u16) -> Hit {
    Hit { x, y, w, h: CARD_H, target: go(t.target()), key: t.agent.window_id.clone(), kind: HitKind::Card }
}

/// The live rail (at row `y`) and the pane under it: the selected agent
/// (`t`), its tab children as chips, its pane's newest rows.
fn live(f: &mut Frame, t: Option<&Tile>, content: &Content, w: usize, y: u16) {
    let (_, py, _, ph) = f.pane;
    let Some(t) = t else {
        f.lines.push(Line { x: 0, y, segs: vec![seg("━".repeat(w), RAIL)] });
        let msg = "no agents running · the spaces are on the shelf";
        let pad = w.saturating_sub(crate::text::wez::dwidth(msg)) / 2;
        f.lines.push(Line { x: 0, y: py + ph / 2, segs: fit(w, vec![seg(" ".repeat(pad), "text"), seg(msg, sl::PLACEHOLDER)], vec![], None) });
        return;
    };
    let a = t.agent;
    // The pane shown is the one ⏎ goes to: an asking child's when the card
    // stands in for one (the rail names its task).
    let tg = t.target();
    f.peek = Some(tg.window_id.clone());
    let gone = content.gone.as_deref() == Some(tg.window_id.as_str());
    let hue = if t.mood.needs() { t.mood.hue() } else { RAIL };
    let mut left = vec![bold("━━ ", hue), letter_seg(a, space_ink(t.space)), seg(" ", "text"), bold(a.title.clone(), "text")];
    if tg.window_id != a.window_id {
        left.extend([seg(" ↳ ", "overlay2"), letter_seg(tg, space_ink(t.space)), bold(tg.kid_title().to_string(), "text")]);
    }
    if let Some(sp) = t.space {
        left.push(seg(format!(" · {}", sp.label()), "overlay2"));
    }
    // A capture that failed: the old rows dimmed, and said so.
    left.push(if gone { seg(" · no pane ", "overlay2") } else { bold(" · live ", "teal") });
    // The kids' chips, right-aligned, while they leave the rail's left half.
    let mut chips: Vec<(Vec<Seg>, &crate::view::Agent)> = Vec::new();
    let mut used = 3;
    for k in a.family() {
        let c = vec![seg(" ", "text"), seg("● ", k.cat.map_or("overlay", cat_hue)), seg(crate::text::wez::clip(k.kid_title(), 24), "text"), seg(" ", "text")];
        if used + width(&c) + 1 > w / 2 {
            break;
        }
        used += width(&c) + 1;
        chips.push((c, k));
    }
    let mut right: Vec<Seg> = Vec::new();
    for (c, _) in &chips {
        right.push(seg("━", hue));
        right.extend(c.iter().cloned());
    }
    if !right.is_empty() {
        right.push(seg("━━━", hue));
    }
    let mut x = (w - width(&right)) as u16;
    for (c, k) in &chips {
        x += 1;
        let cw = width(c) as u16;
        f.hits.push(Hit { x, y, w: cw, h: 1, target: go(k), key: k.window_id.clone(), kind: HitKind::Kid });
        x += cw;
    }
    f.lines.push(Line { x: 0, y, segs: fit(w, left, right, Some(('━', hue))) });
    f.hits.push(Hit { x: 0, y, w: w as u16, h: ph + 1, target: go(t.target()), key: a.window_id.clone(), kind: HitKind::Pane });
    // The pane: the newest rows the capture has, left-aligned, cropped on
    // the right; another window's last capture dimmed until this one's
    // lands, this one's dimmed when the last try failed.
    let Some((k, ls)) = &content.peek else { return };
    let fresh = *k == tg.window_id && !gone;
    let n = ls.len().saturating_sub(usize::from(ph));
    for (i, l) in ls[n..].iter().enumerate() {
        let mut segs = styled(l, w - 1);
        if !fresh {
            segs = segs.into_iter().map(|s| Seg { fg: Ink::Pal("surface2"), bg: None, bold: false, ..s }).collect();
        }
        f.lines.push(Line { x: 1, y: py + i as u16, segs });
    }
}

/// A ratatui colour as a segment ink (a capture's colours).
fn ink_of(c: Color) -> Option<Ink> {
    Some(match c {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => Ink::Rgb(r, g, b),
        Color::Indexed(n) => Ink::Idx(n),
        Color::Black => Ink::Idx(0),
        Color::Red => Ink::Idx(1),
        Color::Green => Ink::Idx(2),
        Color::Yellow => Ink::Idx(3),
        Color::Blue => Ink::Idx(4),
        Color::Magenta => Ink::Idx(5),
        Color::Cyan => Ink::Idx(6),
        Color::Gray => Ink::Idx(7),
        Color::DarkGray => Ink::Idx(8),
        Color::LightRed => Ink::Idx(9),
        Color::LightGreen => Ink::Idx(10),
        Color::LightYellow => Ink::Idx(11),
        Color::LightBlue => Ink::Idx(12),
        Color::LightMagenta => Ink::Idx(13),
        Color::LightCyan => Ink::Idx(14),
        Color::White => Ink::Idx(15),
    })
}

/// One captured line as segments, clipped to `w`.
pub fn styled(l: &crate::ansi::StyledLine, w: usize) -> Vec<Seg> {
    let segs = l
        .spans
        .iter()
        .map(|(st, t)| Seg {
            text: t.clone(),
            fg: st.fg.and_then(ink_of).unwrap_or(Ink::Pal("text")),
            bg: st.bg.and_then(ink_of),
            bold: st.add_modifier.contains(Modifier::BOLD),
            italic: st.add_modifier.contains(Modifier::ITALIC),
        })
        .collect();
    clip_segs(segs, w)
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
fn header(view: &ViewModel, p: &ViewModel, b: &model::Board, w: usize, opts: &Opts, list: bool) -> Vec<Line> {
    // The columns' counts, as the columns show them.
    let n = |c: Col| b.cols[c as usize].len();
    let mut facts: Vec<Seg> = Vec::new();
    let mut fact = |s: String, hue: &'static str| {
        facts.push(seg(" · ", "overlay"));
        facts.push(seg(s, hue));
    };
    if n(Col::Working) > 0 {
        fact(format!("{} working", n(Col::Working)), "blue");
    }
    if n(Col::Needs) > 0 {
        fact(format!("{} need{} you", n(Col::Needs), if n(Col::Needs) == 1 { "s" } else { "" }), "yellow");
    }
    if n(Col::Done) > 0 {
        fact(format!("{} done", n(Col::Done)), "green");
    }
    if n(Col::Idle) > 0 {
        fact(format!("{} idle", n(Col::Idle)), "overlay2");
    }
    if !b.parked.is_empty() {
        fact(format!("{} parked", b.parked.len()), "overlay2");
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
            // (The list has no columns: ← → do nothing there.)
            v.extend([key(if list { "↑↓" } else { "←→↑↓" }), word(" move · "), key("⇥"), word(" next · ")]);
        }
        if select {
            v.extend([key("a-z"), word(" select · ")]);
        }
        v.extend([key("⏎"), word(" go · "), key("esc"), word(" back")]);
        if let Some(b) = back.as_ref().filter(|_| place) {
            v.push(word(&format!(" to {b}")));
        }
        v.push(seg(" ", "text"));
        v
    };
    let title = |n: usize| {
        let mut v = vec![bold(" OVERVIEW", "text")];
        v.extend(facts.iter().take(n * 2).cloned());
        v
    };
    let nf = facts.len() / 2;
    let mut forms: Vec<(Vec<Seg>, Vec<Seg>)> = vec![
        (title(nf), right(true, true, true, true)),
        (title(nf), right(false, true, true, true)),
        (title(nf), right(false, false, true, true)),
        (title(nf), right(false, false, false, true)),
    ];
    for n in (0..nf).rev() {
        forms.push((title(n), right(false, false, false, true)));
    }
    forms.push((title(0), right(false, false, false, false)));
    if opts.msg.as_deref().is_none_or(str::is_empty) {
        forms.push((Vec::new(), vec![key("esc"), word(" back ")]));
    }
    let n = forms.len();
    let (l, r) = forms.into_iter().enumerate().find(|(i, (l, r))| *i + 1 == n || width(l) + width(r) < w).map(|(_, f)| f).unwrap_or_default();
    vec![Line { x: 0, y: 0, segs: fit(w, l, r, None) }, Line { x: 0, y: 1, segs: vec![seg("─".repeat(w), "surface1")] }]
}

// ---------------------------------------------------------------- the list

/// A small window: every card (column by column) and shell one line each;
/// more than fit, a window of them that holds the selection (it moves only
/// as far as the selection needs, from the last frame's, `prev`), the rest
/// counted on the last row.
fn list(f: &mut Frame, b: &model::Board, p: &ViewModel, now: f64, prev: usize) {
    let w = usize::from(f.width);
    let rows = usize::from(f.height - TOP);
    // (A row's segments, its hit, who it stands for.)
    type Item = (Vec<Seg>, Hit, Vec<(String, String)>);
    let mut items: Vec<Item> = Vec::new();
    let hit = |target: Target, key: &str, kind: HitKind| Hit { x: 0, y: 0, w: w as u16, h: 1, target, key: key.to_string(), kind };
    for t in b.cards() {
        let a = t.agent;
        let left = vec![bold("● ", t.mood.hue()), letter_seg(a, space_ink(t.space)), seg(a.title.clone(), "text")];
        let mut segs = fit(w, left, vec![seg(format!(" {}", crate::text::ago(a.since, now)), "overlay2")], None);
        if f.sel.as_deref() == Some(a.window_id.as_str()) {
            segs = segs.into_iter().map(|s| Seg { bg: Some(Ink::Pal(SEL_BG)), ..s }).collect();
        }
        items.push((segs, hit(go(t.target()), &a.window_id, HitKind::Card), covering(a)));
    }
    for s in &b.shells {
        let segs = fit(w, vec![letter_seg(s, space_ink(crate::bands::space_of(p, s))), seg(s.shell.clone(), "green")], vec![], None);
        let target = Target::Shell { win: s.window_id.clone(), session: s.session.clone() };
        items.push((segs, hit(target, &s.window_id, HitKind::Chip), vec![(s.session.clone(), s.window_id.clone())]));
    }
    let n = items.len();
    let show = if n <= rows { n } else { rows.saturating_sub(1) };
    let at = f.sel.as_deref().and_then(|k| items.iter().position(|(_, h, _)| h.key == k));
    let off = if show == 0 { 0 } else { scroll(prev, at, n, 1, show) };
    f.offs[0] = off;
    let mut y = TOP;
    for (i, (segs, mut h, covers)) in items.into_iter().enumerate() {
        f.covers.extend(covers);
        if (off..off + show).contains(&i) {
            h.y = y;
            f.lines.push(Line { x: 0, y, segs });
            f.hits.push(h);
            y += 1;
        }
    }
    f.covers.extend(b.parked.iter().map(|q| (q.agent.session.clone(), q.agent.window_id.clone())));
    if show < n {
        let below = n - off - show.min(n - off);
        let mut t = Vec::new();
        if off > 0 {
            t.push(seg(format!("↑{off}  "), sl::LABEL));
        }
        if below > 0 {
            t.push(seg(format!("+{below} more"), sl::LABEL));
        }
        f.lines.push(Line { x: 0, y: TOP + show as u16, segs: fit(w, t, vec![], None) });
    }
    f.mode = Mode::List;
}

// ---------------------------------------------------------------- painting

/// Draw `f` into `buf` (its area the frame's size).
pub fn paint(f: &Frame, buf: &mut Buffer) {
    let area = buf.area;
    let canvas = Ink::Canvas.color();
    buf.set_style(area, Style::default().fg(crate::palette::color("text")).bg(canvas));
    for l in &f.lines {
        if l.y < area.height && l.x < area.width {
            sl::put(buf, usize::from(l.x), area.y + l.y, &l.segs, canvas);
        }
    }
}

/// A buffer as plain text lines (the cells under a wide glyph skipped, as a
/// terminal shows them): the frames for review, `--once --plain`.
pub fn plain(buf: &Buffer) -> Vec<String> {
    crate::menu::render::dump(buf, false)
}
