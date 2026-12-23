//! One agent of the Deck: a CARD on its own ground, square, a rule in its
//! state's colour down its left edge (herdr's board card), drawn at the
//! height its grid gives it ([`body`], [`draw`]).
//!
//! ```text
//! ▎ w  ✳✳✳ config-tmux                           ↳ 2 of 3 working · 9m
//! ▎ Agent collaboration
//! ▎ agent-ui · 12 bugs confirmed, dispatching 2 fixers to the render and
//! ▎ the nav modules
//! ▎ ▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱  ~12m  34%
//! ▎   ↳ ◐ Fix done-flash                     ▰▰▰▱▱▱▱▱  ~5m  40%
//! ▎   ↳ ○ Lint pass                                       idle 3m
//! ▎
//! ```
//!
//! Two blocks: the TOP (the meta line, the title, the words) from the top
//! edge, the BOTTOM (a working card's progress row, then its children)
//! under it; the card's ground below. A row of cards pads its tops to one
//! height ([`draw`]'s `top`), so their bars line up.
//!
//! What the room is spent on, by state, as the card grows:
//!
//! - WORKING: the meta line (letter, AgentMarks logo, space; its kids summed
//!   up and its age on the right), the title bright, what it is doing now
//!   in its own words (dim: its goal, its report's label, its activity blurb, its
//!   transcript's last step), the PROGRESS row (a bar to its %, an even
//!   pace's tick on the picture, its ETR and %, `--` when not known); then
//!   its busy children one row each (their own mini bar, ETR, %), the words
//!   wrapped to three lines, every child (the idle ones too), a second
//!   source of words (the blurb under a label).
//! - NEEDS YOU: the meta line says `waiting 4m` (`permission`, `failed`) in
//!   its colour; under the title an inset box, ASKS YOU and the question
//!   (FAILED and the reason), wrapped to as many lines as it has room for,
//!   up to [`ASK_LINES`]; its children under it.
//! - DONE, IDLE: the meta line says `done 3m` (`idle 2h`); under the title
//!   the start of its last reply (its opening paragraph), wrapped.
//!
//! COMPACT (3 rows): letter, logo and title share the first row; then the
//! words (the question in its inset) and a working card's progress row.
//! Shorter still: the first row and one line of words.
//!
//! The title is the title alone: the agent's PROJECT (the `proj/` of its
//! summary, [`sl::project_of`]) leads the line under it, dim, then a faint
//! ` · ` (`agent-ui · running tests`); an asking card's inset carries it at
//! its first row's right end. Short of room the words wrap past it and the
//! project keeps its short form.
//!
//! Never anything from a pane: the words are the agent's own report (its
//! `@agent_progress` label), its activity blurb, its transcript's last step
//! or the opening of its reply.

use super::model::{Mood, Tile};
use super::pics::{self, Pic, Placed};
use crate::insight::AgentText;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::progress::Etr;
use crate::sidebar::layout::{self as sl, bold, fit, seg, width, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::tmux_colour;
use crate::text::wez::{clip, clusters, dwidth};
use crate::view::{Agent, Space};

/// A card's ground, and the selected card's (one step lighter each, over
/// the canvas).
pub const CARD_BG: Hue = "tile_lo";
pub const LIFT_BG: Hue = sl::MINE_BG;
/// The quiet words: the meta line, what it is doing, the ages.
pub const DIM: Hue = "overlay2";
/// Narrower content than this: the one-cell logo, the short kids sum.
const WIDE: usize = 40;
/// Narrower content than this: no bar, the stat alone.
const BAR_MIN: usize = 24;
/// The stat after a bar: ` ~12m  34%`.
pub const STAT_W: usize = 1 + 5 + 2 + 4;
/// An ETR or % not known: always a mark, never a blank.
pub const UNKNOWN: &str = "--";
/// A kid's mini bar.
pub const KID_BAR: usize = 8;
/// Busy kids shown before the words get a second line.
pub const KID_ROWS: usize = 3;
/// The question's lines at most.
pub const ASK_LINES: usize = 6;
/// What it is doing: its lines at most.
const DOING_LINES: usize = 3;
/// A finished card's reply: its lines at most.
const REPLY_LINES: usize = 6;
/// At least this tall: the meta line and the title on rows of their own.
pub const FULL_H: usize = 4;
/// The compact form's height.
pub const COMPACT_H: usize = 3;

/// A letter as typed: `a`, `;a`.
pub fn letter_text(l: Letter) -> String {
    match l {
        Letter::Single(c) => c.to_string(),
        Letter::Overflow(c) => format!(";{c}"),
    }
}

/// The space colour (peach without one).
pub fn space_ink(sp: Option<&Space>) -> Ink {
    sp.and_then(|s| tmux_colour(&s.color)).unwrap_or(Ink::Pal("peach"))
}

/// `k ` bold in `ink`; `· ` past the letter pool.
pub fn letter_seg(a: &Agent, ink: Ink) -> Seg {
    match a.letter {
        Some(l) => bold(format!("{} ", letter_text(l)), ink),
        None => seg("· ", sl::PLACEHOLDER),
    }
}

/// What a press on `a` does: go to its window.
pub fn go(a: &Agent) -> Target {
    Target::Go { win: a.window_id.clone(), session: a.session.clone() }
}

/// `a` and the kids riding on it.
pub fn covering(a: &Agent) -> Vec<(String, String)> {
    std::iter::once(a).chain(&a.nested).map(|k| (k.session.clone(), k.window_id.clone())).collect()
}

/// One line of `s`: its first non-blank line, control characters out,
/// single spaces.
pub fn one_line(s: &str) -> String {
    let l = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    crate::text::sanitize(l).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Its `@agent_progress` label, one line.
fn label(a: &Agent) -> Option<String> {
    a.progress.as_ref().map(|r| one_line(&r.label)).filter(|s| !s.is_empty())
}

/// The first prose paragraph of `text` (not a list item, heading, table,
/// quote or code), markdown dropped, as one line.
pub fn paragraph(text: &str) -> Option<String> {
    let (mut fence, mut skip) = (false, false);
    let mut para: Vec<&str> = Vec::new();
    for l in text.lines().map(str::trim) {
        if l.starts_with("```") {
            if !para.is_empty() {
                break;
            }
            (fence, skip) = (!fence, false);
            continue;
        }
        if fence {
            continue;
        }
        if l.is_empty() || l == "…" {
            if !para.is_empty() {
                break;
            }
            skip = false;
            continue;
        }
        if skip {
            continue;
        }
        let list = l.starts_with("- ") || l.starts_with("* ") || l.starts_with("+ ") || l.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if para.is_empty() && (list || l.starts_with('#') || l.starts_with('|') || l.starts_with('>')) {
            // (Not prose: the whole block, to the next blank line, is skipped.)
            skip = true;
            continue;
        }
        para.push(l);
    }
    let p = one_line(&crate::text::plain(&para.join(" ")));
    (!p.is_empty()).then_some(p)
}

/// The opening sentence of `text`'s first prose paragraph ([`paragraph`]):
/// up to the first `.`, `!` or `?` that a space or the end follows.
pub fn opening(text: &str) -> Option<String> {
    let p = paragraph(text)?;
    let end = p.char_indices().find(|&(i, c)| matches!(c, '.' | '!' | '?') && p[i + c.len_utf8()..].starts_with(' ')).map_or(p.len(), |(i, c)| i + c.len_utf8());
    let s = p[..end].trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// What a WORKING agent is doing now, in its own words: its goal
/// ([`Agent::goal_now`], what its ETR is for), else its progress label, else its activity blurb, else its transcript's last step, else its run
/// detail.
pub fn doing(a: &Agent, text: Option<&AgentText>) -> String {
    a.goal_now()
        .map(str::to_string)
        .or_else(|| label(a))
        .or_else(|| a.blurb.as_deref().map(one_line).filter(|s| !s.is_empty()))
        .or_else(|| text.and_then(|x| x.last_step.as_deref()).map(one_line).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| one_line(&a.detail))
}

/// A second source of what it is doing, for a card with room: the first of
/// its progress label (only under a goal, which took its place), its activity blurb, its in-progress todo, its transcript's last step that
/// says something [`doing`] did not.
fn also_doing(a: &Agent, text: Option<&AgentText>, first: &str) -> Option<String> {
    let todo = a.insight.as_ref().and_then(|i| i.todo.as_deref());
    let last = text.and_then(|x| x.last_step.as_deref());
    let label = a.goal_now().and(a.progress.as_ref()).map(|r| r.label.as_str());
    [label, a.blurb.as_deref(), todo, last].into_iter().flatten().map(one_line).find(|s| !s.is_empty() && !s.eq_ignore_ascii_case(first))
}

/// A card's words by state: working, what it is doing ([`doing`]); asking,
/// the question; failed, the reason; done or idle, the opening sentence of
/// the turn's final message (else its detail). Else what the sidebar's
/// card says. Empty: nothing at all to say.
pub fn words(t: &Tile, text: Option<&AgentText>, now: f64) -> String {
    said(t, text, now, opening)
}

/// [`words`], a finished card's reply as its whole opening paragraph.
fn said(t: &Tile, text: Option<&AgentText>, now: f64, reply: fn(&str) -> Option<String>) -> String {
    let a = t.agent;
    let reason = || one_line(&t.need.map(|n| n.reason.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| a.detail.clone()));
    let s = match t.mood {
        Mood::Working => doing(a, text),
        Mood::Asking | Mood::Failed => reason(),
        Mood::Done | Mood::Idle => text.and_then(|x| x.final_text.as_deref()).and_then(reply).map(|s| one_line(&s)).unwrap_or_else(|| one_line(&crate::text::plain(&a.detail))),
    };
    if !s.is_empty() {
        return s;
    }
    match sl::says(a, now) {
        Says::Now(s) | Says::Said(s) => one_line(&s),
        Says::Prompt(s) => format!("> {}", one_line(&s)),
        Says::Nothing => String::new(),
    }
}

/// Where an even pace would have it by now, per-mille: the time since its
/// turn began over that plus its ETR (past its deadline: all of it), in
/// whole percents (so the picture is not sent again for every second that
/// passes). None without an ETR or a start.
pub fn pace(a: &Agent, now: f64) -> Option<u16> {
    let e = a.etr(now)?;
    let start = a.turn_start.filter(|&t| t > 0).or(a.since)? as f64;
    let el = (now - start).max(0.0);
    match e {
        Etr::Over(_) => Some(1000),
        Etr::Left(s) => {
            let total = el + s as f64;
            (total > 0.0).then(|| ((el / total) * 100.0).round().min(100.0) as u16 * 10)
        }
    }
}

/// A working agent's % cell, ink and ETR at `now`: (per-mille done, the
/// 4-cell %, its ink and bold, the ETR text and ink). None: no % at all.
pub struct Stat {
    pub done: Option<u16>,
    pub pct: Seg,
    pub etr: Option<Seg>,
    pub hue: Hue,
}

pub fn stat(a: &Agent, now: f64) -> Option<Stat> {
    let c = a.progress_cell(now)?;
    let (hue, b) = sl::pct_ink(c, DIM);
    let pct = if b { bold(c.text(), hue) } else { seg(c.text(), hue) };
    let etr = a.etr(now).map(|e| seg(format!("{:>5}", e.text()), sl::etr_hue(c, e, DIM)));
    Some(Stat { done: c.pct().map(|p| u16::from(p.min(100)) * 10), pct, etr, hue })
}

/// The ETR and % of `s`, `--` for what is not known: `  ~12m  34%`.
fn stat_segs(s: Option<&Stat>) -> Vec<Seg> {
    vec![
        s.and_then(|s| s.etr.clone()).unwrap_or_else(|| seg(format!("{UNKNOWN:>5}"), sl::PLACEHOLDER)),
        seg("  ", DIM),
        s.map_or_else(|| seg(format!("{UNKNOWN:>4}"), sl::PLACEHOLDER), |s| s.pct.clone()),
    ]
}

/// A non-working state in a word and its colour.
fn word(t: &Tile) -> (&'static str, Hue) {
    match t.mood {
        Mood::Asking if t.target().prompt_up => ("permission", "yellow"),
        Mood::Asking => ("waiting", "yellow"),
        Mood::Failed => ("failed", "red"),
        Mood::Done => ("done", "green"),
        Mood::Working => ("working", "blue"),
        Mood::Idle => ("idle", DIM),
    }
}

/// The harness logo in its brand colour: the 3-cell AgentMarks ligature
/// (one segment, as the sidebar draws it) when `wide`, else the glyph.
fn logo(a: &Agent, wide: bool) -> Seg {
    let text = if wide { a.harness.mark() } else { a.harness.glyph().to_string() };
    seg(text, a.harness.hue())
}

/// Every segment without a ground of its own on `bg`.
fn ground(segs: Vec<Seg>, bg: Ink) -> Vec<Seg> {
    segs.into_iter().map(|s| Seg { bg: Some(s.bg.unwrap_or(bg)), ..s }).collect()
}

fn busy(k: &Agent) -> bool {
    matches!(k.cat, Some(Cat::Working | Cat::Paused | Cat::NeedsInput | Cat::Failed))
}

/// The children that get a row first: working (paused too) or asking/failed.
pub fn busy_kids(a: &Agent) -> Vec<&Agent> {
    a.family().into_iter().filter(|k| busy(k)).collect()
}

/// Every child, the busy ones first (each part in family order).
fn all_kids(a: &Agent) -> Vec<&Agent> {
    let (mut b, rest): (Vec<&Agent>, Vec<&Agent>) = a.family().into_iter().partition(|k| busy(k));
    b.extend(rest);
    b
}

/// The kids summed up: `↳ 3 of 6 working`, `↳ 1 needs you`, `↳ 6`; `short`:
/// `↳ 3/6`.
pub fn kids_sum(a: &Agent, short: bool) -> Option<String> {
    let n = a.nested.len();
    if n == 0 {
        return None;
    }
    let working = a.nested.iter().filter(|k| matches!(k.cat, Some(Cat::Working | Cat::Paused))).count();
    let asking = a.nested.iter().filter(|k| matches!(k.cat, Some(Cat::NeedsInput | Cat::Failed))).count();
    if short {
        return Some(format!("↳ {}/{n}", working + asking));
    }
    let mut parts = Vec::new();
    if working > 0 {
        parts.push(format!("{working} of {n} working"));
    }
    if asking > 0 {
        parts.push(format!("{asking} need{} you", if asking == 1 { "s" } else { "" }));
    }
    Some(if parts.is_empty() { format!("↳ {n}") } else { format!("↳ {}", parts.join(", ")) })
}

/// One row of a card's content: its segments (exactly the content's
/// width), the kid it stands for, its picture (x in the content, width).
#[derive(Debug, Clone)]
pub struct Part<'a> {
    pub segs: Vec<Seg>,
    pub kid: Option<&'a Agent>,
    pub pic: Option<(usize, usize, Pic)>,
}

/// A card's content at one size: the top block and the bottom block
/// ([`body`]); together never taller than the card.
#[derive(Debug, Clone, Default)]
pub struct Body<'a> {
    pub top: Vec<Part<'a>>,
    pub bottom: Vec<Part<'a>>,
}

impl Body<'_> {
    pub fn len(&self) -> usize {
        self.top.len() + self.bottom.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `left` and `right` fitted to `cw`.
fn part<'a>(cw: usize, left: Vec<Seg>, right: Vec<Seg>) -> Part<'a> {
    Part { segs: fit(cw, left, right, None), kid: None, pic: None }
}

/// A card drawn: its rows (each exactly its width), its pictures (cells
/// relative to the card), the rows that are a kid's (row, kid).
#[derive(Debug, Clone, Default)]
pub struct Drawn<'a> {
    pub rows: Vec<Vec<Seg>>,
    pub pics: Vec<Placed>,
    pub kids: Vec<(u16, &'a Agent)>,
}

/// The card's ground: lifted when selected.
pub fn bg(sel: bool) -> Ink {
    Ink::Pal(if sel { LIFT_BG } else { CARD_BG })
}

/// One row of a card `w` wide: the rule, a cell, the content, a cell; on
/// the card's ground.
fn row(t: &Tile, w: usize, sel: bool, content_segs: Vec<Seg>) -> Vec<Seg> {
    let mut r = vec![seg(pics::RULE_GLYPH, t.mood.hue()), seg(" ", "text")];
    r.extend(fit(content(w), content_segs, vec![], None));
    r.push(seg(" ", "text"));
    ground(sl::clip_segs(r, w), bg(sel))
}

/// The content's width in a card `w` wide.
pub fn content(w: usize) -> usize {
    w.saturating_sub(3)
}

/// A bar `n` cells of `done` per-mille in `hue`, as glyphs.
pub fn bar(done: Option<u16>, n: usize, hue: Hue) -> Vec<Seg> {
    let f = pics::fill_cells(done, n);
    vec![seg(pics::FILL_GLYPH.repeat(f), hue), seg(pics::ROOM_GLYPH.repeat(n - f), pics::ROOM)]
}

/// A kid's row `w` wide (content): `↳`, its glyph, its task; on the right
/// its mini bar, ETR and % (working), its state's word (asking, failed), or
/// its state and age (idle, done). Its bar's picture with it.
fn kid_row(k: &Agent, w: usize, now: f64) -> Part<'_> {
    let left = vec![seg("  ↳ ", DIM), seg(format!("{} ", k.glyph), k.color.unwrap_or(DIM)), seg(k.kid_title().to_string(), "sub")];
    let mut right = Vec::new();
    let mut pic = None;
    match k.cat {
        Some(Cat::NeedsInput | Cat::Failed) => {
            let (wd, hue) = if k.cat == Some(Cat::Failed) { ("failed", "red") } else { ("needs you", "yellow") };
            right.push(bold(format!("  {wd}"), hue));
        }
        Some(Cat::Working | Cat::Paused) => {
            // Always an ETR and a %: `--` for what is not known.
            let s = stat(k, now);
            let (done, hue) = s.as_ref().map_or((None, DIM), |s| (s.done, s.hue));
            let with_bar = w >= 50;
            right.push(seg("  ", DIM));
            if with_bar {
                right.extend(bar(done, KID_BAR, hue));
                right.push(seg(" ", DIM));
            }
            if w >= 30 {
                right.push(s.as_ref().and_then(|s| s.etr.clone()).unwrap_or_else(|| seg(format!("{UNKNOWN:>5}"), sl::PLACEHOLDER)));
                right.push(seg(" ", DIM));
            }
            right.push(s.map_or_else(|| seg(format!("{UNKNOWN:>4}"), sl::PLACEHOLDER), |s| s.pct));
            if with_bar {
                let x = w - width(&right) + 2;
                pic = Some((x, KID_BAR, Pic::Bar { done, pace: None, hue: Ink::Pal(hue) }));
            }
        }
        _ => {
            let wd = if k.cat == Some(Cat::Done) { "done" } else { "idle" };
            let ag = crate::text::ago(k.since, now);
            right.push(seg(if ag.is_empty() { format!("  {wd}") } else { format!("  {wd} {ag}") }, DIM));
        }
    }
    Part { segs: fit(w, left, right, None), kid: Some(k), pic }
}

/// The kid rows for `n` rows of room: every kid when they fit, else the
/// first `n - 1` and a row counting the rest (`+2 more · 3 idle`); one row:
/// the first kid alone (the meta line sums them up).
fn kid_parts<'a>(a: &'a Agent, n: usize, cw: usize, now: f64) -> Vec<Part<'a>> {
    let kids = all_kids(a);
    if kids.is_empty() || n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![kid_row(kids[0], cw, now)];
    }
    let shown = if kids.len() <= n { kids.len() } else { n - 1 };
    let mut out: Vec<Part> = kids[..shown].iter().map(|k| kid_row(k, cw, now)).collect();
    let hidden = &kids[shown..];
    if !hidden.is_empty() {
        let more = hidden.iter().filter(|k| busy(k)).count();
        let idle = hidden.len() - more;
        let mut parts = Vec::new();
        if more > 0 {
            parts.push(format!("+{more} more"));
        }
        if idle > 0 {
            parts.push(format!("{idle} idle"));
        }
        out.push(part(cw, vec![seg(format!("  ↳ {}", parts.join(" · ")), sl::LABEL)], vec![]));
    }
    out
}

/// The rows a card's busy kids want: one each (up to [`KID_ROWS`]) and one
/// counting the rest.
fn busy_rows(a: &Agent) -> usize {
    let b = busy_kids(a).len().min(KID_ROWS);
    if b == 0 {
        0
    } else {
        b + usize::from(b < a.nested.len())
    }
}

/// The first row's left: the letter, the logo, then the title (`title`) or
/// the space.
fn lead(t: &Tile, cw: usize, title: bool) -> Vec<Seg> {
    let a = t.agent;
    let mut left = vec![match a.letter {
        Some(l) => bold(format!("{:<2} ", letter_text(l)), space_ink(t.space)),
        None => seg("·  ", sl::PLACEHOLDER),
    }];
    left.extend([logo(a, cw >= WIDE), seg("  ", "text")]);
    if title {
        // (The title alone: its project leads the line under it.)
        left.push(bold(sl::short_title(a), "text"));
    } else if let Some(sp) = t.space.map(Space::label).filter(|s| !s.is_empty()) {
        left.push(seg(clip(&sp, 24), DIM));
    }
    left
}

/// The first row's right: a working card's kids and age, else its state
/// and age in the state's colour.
fn tail(t: &Tile, cw: usize, now: f64) -> Vec<Seg> {
    let a = t.agent;
    let ag = crate::text::ago(a.since, now);
    if t.mood == Mood::Working {
        let s = [kids_sum(a, cw < 2 * WIDE), Some(ag).filter(|s| !s.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        return vec![seg(format!("  {s}"), DIM)];
    }
    let (wd, hue) = word(t);
    let s = if ag.is_empty() { wd.to_string() } else { format!("{wd} {ag}") };
    let mut v = vec![seg("  ", DIM)];
    if let Some(k) = kids_sum(a, true).filter(|_| cw >= WIDE) {
        v.push(seg(format!("{k} · "), DIM));
    }
    v.push(bold(s, hue));
    v
}

/// A working card's progress row `cw` wide: a bar to its % (from
/// [`BAR_MIN`]), its ETR and %.
fn progress<'a>(a: &Agent, cw: usize, now: f64) -> Part<'a> {
    let st = stat(a, now);
    let mut right = vec![seg(" ", DIM)];
    right.extend(stat_segs(st.as_ref()));
    let n = cw.saturating_sub(width(&right));
    let (done, hue) = st.as_ref().map_or((None, DIM), |s| (s.done, s.hue));
    if cw >= BAR_MIN && n > 0 {
        let mut p = part(cw, bar(done, n, hue), right);
        p.pic = Some((0, n, Pic::Bar { done, pace: pace(a, now), hue: Ink::Pal(hue) }));
        p
    } else {
        part(cw, vec![], right)
    }
}

/// `text` wrapped to at most `max` lines `width` cells wide, at the spaces;
/// a word wider than a line (a URL, a path, a sentence with no spaces)
/// breaks at the line's edge, between grapheme clusters (WezTerm's cells,
/// [`crate::text::wez::clusters`]), starting on the line it would follow
/// when that has room for a few cells of it. Text past the last line cuts
/// it with ` …`.
pub fn wrap(text: &str, width: usize, max: usize) -> Vec<String> {
    wrap_from(text, width, width, max)
}

/// [`wrap`] with a first line `first` cells wide (what a lead before it,
/// the project's, leaves), the rest `width`.
pub(crate) fn wrap_from(text: &str, first: usize, width: usize, max: usize) -> Vec<String> {
    /// Room a broken word needs left on a line to start there.
    const START: usize = 8;
    let mut out: Vec<String> = Vec::new();
    if width == 0 || max == 0 {
        return out;
    }
    let first = first.min(width).max(1);
    // (Line `n`'s cells.)
    let cap = |n: usize| if n == 0 { first } else { width };
    let (mut line, mut lw) = (String::new(), 0);
    for word in text.split_whitespace() {
        let w = cap(out.len());
        let ww = dwidth(word);
        let gap = usize::from(lw > 0);
        if lw + gap + ww <= w {
            if gap == 1 {
                line.push(' ');
            }
            line.push_str(word);
            lw += gap + ww;
            continue;
        }
        // (The lead's line, still empty, too narrow for a word a whole line
        // holds, or with under START cells for one none does: the words
        // begin on the next line, the lead alone on its own.)
        if lw == 0 && out.is_empty() && first < width && max > 1 && (ww <= width || first < START) {
            out.push(String::new());
            if ww <= width {
                line.push_str(word);
                lw = ww;
                continue;
            }
        }
        // (An empty line's word too wide for it breaks at its edge.)
        if lw > 0 && (ww <= cap(out.len() + 1) || w.saturating_sub(lw + gap) < START) {
            out.push(std::mem::take(&mut line));
            lw = 0;
            if ww <= cap(out.len()) {
                line.push_str(word);
                lw = ww;
                continue;
            }
        } else if gap == 1 {
            line.push(' ');
            lw += 1;
        }
        // Too wide for any line: a cluster at a time.
        for (g, gw) in clusters(word) {
            if lw + gw > cap(out.len()) && lw > 0 {
                out.push(std::mem::take(&mut line));
                lw = 0;
            }
            line.push_str(&g);
            lw += gw;
        }
    }
    if lw > 0 {
        out.push(line);
    }
    if out.len() > max {
        out.truncate(max);
        let last = out.pop().unwrap_or_default();
        let width = cap(max - 1);
        let keep = width.saturating_sub(2);
        let mut cut = String::new();
        let mut n = 0;
        for (g, gw) in clusters(last.trim_end()) {
            if n + gw > keep {
                break;
            }
            cut.push_str(&g);
            n += gw;
        }
        out.push(if width < 2 { "…".to_string() } else { format!("{} …", cut.trim_end()) });
    }
    out
}

/// `s` wrapped to `n` lines of `w` (the last cut with `…`), as parts in `ink`.
fn lines<'a>(s: &str, w: usize, n: usize, ink: Hue, cw: usize) -> Vec<Part<'a>> {
    wrap(s, w.max(1), n).into_iter().map(|l| part(cw, vec![seg(l, ink)], vec![])).collect()
}

/// The words a project ([`sl::project_of`]) gets past it on its line before
/// it shortens to [`sl::PROJECT_MIN`].
const PROJECT_WORDS: usize = 10;

/// A clipped project keeps at least this many cells, or is not drawn.
const PROJECT_SHOWN: usize = 4;

/// What leads the line under the title: its project, then a faint ` · `
/// (`agent-ui · `); short of room the project's short form; nothing
/// without a project or under a few cells of words past it.
fn project_lead(a: &Agent, cw: usize) -> Vec<Seg> {
    let Some(p) = sl::project_of(a) else { return Vec::new() };
    let full = dwidth(&p);
    let pw = if full + 3 + PROJECT_WORDS <= cw { full } else { full.min(sl::PROJECT_MIN) };
    if pw + 3 + 3 > cw {
        return Vec::new();
    }
    vec![seg(clip(&p, pw), sl::PROJECT_INK), seg(" · ", sl::PLACEHOLDER)]
}

/// [`lines`] `cw` wide, the first led by `lead` ([`project_lead`]) and
/// wrapped to what it leaves. `s` empty: `empty` after the lead.
fn led_lines<'a>(lead: Vec<Seg>, s: &str, n: usize, ink: Hue, cw: usize, empty: Option<Seg>) -> Vec<Part<'a>> {
    if s.is_empty() {
        let mut v = lead;
        v.extend(empty);
        return vec![part(cw, v, vec![])];
    }
    if lead.is_empty() {
        return lines(s, cw, n, ink, cw);
    }
    let lw = width(&lead);
    let mut lead = Some(lead);
    wrap_from(s, cw.saturating_sub(lw), cw.max(1), n)
        .into_iter()
        .map(|l| {
            let mut v = lead.take().unwrap_or_default();
            v.push(seg(l, ink));
            part(cw, v, vec![])
        })
        .collect()
}

/// How many lines `s` takes wrapped to `w`, at most `max`.
fn wrapped(s: &str, w: usize, max: usize) -> usize {
    wrap(s, w.max(1), max).len()
}

/// The card of `t` `w` wide and `h` tall, as content ([`Body`]): what fits,
/// spent as the module says. `text`: what it said (its transcript).
/// `form`: the height its band's shortest card has, which picks the form
/// (full from [`FULL_H`], compact from [`COMPACT_H`], tighter below), so
/// every card of a band has the same one; a taller row only adds lines.
pub fn body<'a>(t: &Tile<'a>, text: Option<&AgentText>, w: usize, h: usize, form: usize, now: f64) -> Body<'a> {
    let cw = content(w);
    let mut b = Body::default();
    if h == 0 || cw == 0 {
        return b;
    }
    let form = form.min(h);
    let a = t.agent;
    match t.mood {
        Mood::Working => {
            let first = doing(a, text);
            let doing_seg = |s: String| if s.is_empty() { seg("no activity yet", sl::PLACEHOLDER) } else { seg(s, DIM) };
            if form < FULL_H {
                let bar = form >= COMPACT_H;
                if bar {
                    b.top.push(part(cw, lead(t, cw, true), tail(t, cw, now)));
                } else {
                    let mut right = vec![seg(" ", DIM)];
                    right.extend(stat_segs(stat(a, now).as_ref()));
                    b.top.push(part(cw, lead(t, cw, true), right));
                }
                // The words in every row between (up to three lines), led
                // by its project.
                let n = (h - 1 - usize::from(bar)).min(DOING_LINES);
                if n > 0 {
                    b.top.extend(led_lines(project_lead(a, cw), &first, n, DIM, cw, Some(doing_seg(String::new()))));
                }
                if bar {
                    b.bottom.push(progress(a, cw, now));
                }
                return b;
            }
            // Full: meta, title, progress, and one line of words.
            let mut room = h - FULL_H;
            let second = also_doing(a, text, &first);
            // The busy kids, as many as fit (and a row counting the rest).
            let mut kn = busy_rows(a).min(room);
            room -= kn;
            // The words to three lines, led by its project.
            let plead = project_lead(a, cw);
            let want = if first.is_empty() { 1 } else { wrap_from(&first, cw.saturating_sub(width(&plead)), cw, DOING_LINES).len() };
            let extra = (want - 1).min(room);
            room -= extra;
            // Every kid that fits.
            let all = a.nested.len().max(kn).min(kn + room);
            room -= all - kn;
            kn = all;
            b.top.push(part(cw, lead(t, cw, false), tail(t, cw, now)));
            b.top.push(part(cw, vec![bold(sl::short_title(a), "text")], vec![]));
            b.top.extend(led_lines(plead, &first, 1 + extra, DIM, cw, Some(doing_seg(String::new()))));
            // A second source of words, with a row to spare.
            if let Some(s) = second.filter(|_| room >= 1) {
                b.top.extend(lines(&format!("› {s}"), cw, room.min(2), sl::LABEL, cw));
            }
            b.bottom.push(progress(a, cw, now));
            b.bottom.extend(kid_parts(a, kn, cw, now));
        }
        Mood::Asking | Mood::Failed => {
            let (name, hue) = match t.mood {
                Mood::Failed => ("FAILED", "red"),
                _ if t.target().prompt_up => ("PERMISSION", "yellow"),
                _ => ("ASKS YOU", "yellow"),
            };
            let inset = Ink::Mix(hue, 12);
            let boxed_lr = |segs: Vec<Seg>, right: Vec<Seg>| -> Part<'a> {
                let mut v = vec![Seg { bg: Some(inset), ..seg(" ", "text") }];
                v.extend(ground(fit(cw.saturating_sub(1), segs, right, None), inset));
                Part { segs: v, kid: None, pic: None }
            };
            let boxed = |segs: Vec<Seg>| boxed_lr(segs, vec![]);
            let s = words(t, text, now);
            let q = if s.is_empty() { (if t.mood == Mood::Failed { "failed" } else { "waiting on you" }).to_string() } else { s };
            if form < FULL_H {
                b.top.push(part(cw, lead(t, cw, true), tail(t, cw, now)));
                if h >= 2 {
                    // The label and the question on one row, its rest under it.
                    // (Its project at the first row's right end, as on the
                    // full form's label row; the question's first line wraps
                    // to what it leaves.)
                    let lw = dwidth(name) + 2;
                    let qw = cw.saturating_sub(2 + lw).max(1);
                    let tag = sl::project_of(a)
                        .map(|p| {
                            let full = dwidth(&p);
                            clip(&p, if full + 2 + PROJECT_WORDS <= qw { full } else { full.min(sl::PROJECT_MIN) })
                        })
                        .filter(|p| dwidth(p) + 2 + 3 <= qw);
                    let tw = tag.as_ref().map_or(0, |p| dwidth(p) + 2);
                    let ls = wrap_from(&q, qw - tw, qw, h - 1);
                    for (i, l) in ls.into_iter().enumerate() {
                        let head = if i == 0 { bold(format!("{name}  "), hue) } else { seg(" ".repeat(lw), "text") };
                        let right = match tag.as_ref().filter(|_| i == 0) {
                            Some(p) => vec![seg(p.clone(), sl::PROJECT_INK), seg(" ", "text")],
                            None => Vec::new(),
                        };
                        b.top.push(boxed_lr(vec![head, seg(l, "text")], right));
                    }
                }
                return b;
            }
            // Full: meta, title, the inset's label and one line.
            let mut room = h - FULL_H;
            let mut kn = busy_rows(a).min(room);
            room -= kn;
            let want = wrapped(&q, cw.saturating_sub(2), ASK_LINES);
            let extra = (want - 1).min(room);
            room -= extra;
            let all = a.nested.len().max(kn).min(kn + room);
            kn = all;
            b.top.push(part(cw, lead(t, cw, false), tail(t, cw, now)));
            b.top.push(part(cw, vec![bold(sl::short_title(a), "text")], vec![]));
            // The line under the title: the inset's label, its project at
            // the right end (the label's form of [`project_lead`]).
            // (Whole, or at least PROJECT_SHOWN cells of it: never a bare
            // `…` or `a…`; else none.)
            let proj = sl::project_of(a).and_then(|p| {
                let room = cw.saturating_sub(1 + dwidth(name) + 3);
                let full = dwidth(&p);
                let pw = if full <= room { full } else { room.min(sl::PROJECT_MIN) };
                (pw == full || pw >= PROJECT_SHOWN).then(|| clip(&p, pw)).filter(|p| !p.is_empty())
            });
            let right = proj.map(|p| vec![seg(p, sl::PROJECT_INK), seg(" ", "text")]).unwrap_or_default();
            b.top.push(boxed_lr(vec![bold(name, hue)], right));
            for l in wrap(&q, cw.saturating_sub(2).max(1), 1 + extra) {
                b.top.push(boxed(vec![seg(l, "text")]));
            }
            b.bottom.extend(kid_parts(a, kn, cw, now));
        }
        Mood::Done | Mood::Idle => {
            let s = said(t, text, now, paragraph);
            // (Led by its project, as a working card's words.)
            let reply = |n: usize| led_lines(project_lead(a, cw), &s, n, DIM, cw, Some(seg("nothing said yet", sl::PLACEHOLDER)));
            if form < FULL_H {
                b.top.push(part(cw, lead(t, cw, true), tail(t, cw, now)));
                if h >= 2 {
                    b.top.extend(reply((h - 1).min(REPLY_LINES)));
                }
                return b;
            }
            b.top.push(part(cw, lead(t, cw, false), tail(t, cw, now)));
            b.top.push(part(cw, vec![bold(sl::short_title(a), "text")], vec![]));
            b.top.extend(reply((h - 2).min(REPLY_LINES)));
        }
    }
    b
}

/// What `t` needs to show its full form, rows: the meta line, the title,
/// one line of words, its progress row (working) or the inset's label and
/// two lines (asking), its busy kids (up to [`KID_ROWS`], and their count).
pub fn want(t: &Tile) -> usize {
    let kids = busy_rows(t.agent);
    match t.mood {
        Mood::Working => FULL_H + kids,
        Mood::Asking | Mood::Failed => FULL_H + 1 + kids,
        Mood::Done | Mood::Idle => FULL_H,
    }
}

/// The card of `t`, `w` wide and `h` tall, from its [`body`]: the top block,
/// the ground to row `top` (its row's tallest top, so the bars line up),
/// the bottom block, the ground to the bottom. `sel` lifts it.
pub fn draw<'a>(t: &Tile<'a>, b: Body<'a>, w: usize, h: usize, top: usize, sel: bool) -> Drawn<'a> {
    let mut d = Drawn::default();
    let blank = || row(t, w, sel, vec![]);
    let start = top.max(b.top.len()).min(h.saturating_sub(b.bottom.len()));
    let put = |d: &mut Drawn<'a>, p: Part<'a>| {
        let y = d.rows.len() as u16;
        if let Some((x, pw, pic)) = p.pic {
            d.pics.push(Placed { x: 2 + x as u16, y, w: pw as u16, h: 1, pic });
        }
        if let Some(k) = p.kid {
            d.kids.push((y, k));
        }
        d.rows.push(row(t, w, sel, p.segs));
    };
    for p in b.top {
        put(&mut d, p);
    }
    while d.rows.len() < start {
        d.rows.push(blank());
    }
    for p in b.bottom {
        put(&mut d, p);
    }
    d.rows.truncate(h);
    while d.rows.len() < h {
        d.rows.push(blank());
    }
    d.pics.retain(|p| usize::from(p.y) < h);
    d.kids.retain(|k| usize::from(k.0) < h);
    d.pics.insert(0, Placed { x: 0, y: 0, w: 1, h: h as u16, pic: Pic::Rule(Ink::Pal(t.mood.hue())) });
    d
}
