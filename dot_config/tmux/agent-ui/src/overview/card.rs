//! One agent of the Deck: a CARD on its own ground, square, a rule in its
//! state's colour down its left edge (herdr's board card).
//!
//! ```text
//! ▎ w  ✳✳✳ config-tmux                              ↳ 3/6 · 9m
//! ▎ Agent collaboration
//! ▎ 12 bugs confirmed, dispatching 2 fixers
//! ▎ ▰▰▰▰▰▰▰▰▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱▱  ~12m  34%
//! ▎   ↳ ◐ Fix done-flash               ▰▰▰▱▱▱▱▱  ~5m  40%
//! ▎   ↳ +2 more · 3 idle
//! ```
//!
//! WORKING ([`draw`]): the meta line (letter, AgentMarks logo, space; its
//! kids summed up and its age on the right), the title bright, what it is
//! doing now in its own words (dim, one line), then its PROGRESS: a bar to
//! its %, an even pace's tick on the picture ([`pace`]), its ETR and %,
//! both always there (`--` when not known, never a blank).
//! NEEDS YOU: the meta line says `waiting 4m` (`permission`, `failed`) on
//! the right in its colour, and under the title an inset box, ASKS YOU and
//! the question (FAILED and the reason), two lines at most.
//! Children: one row each for those working or asking (their own mini bar,
//! ETR, %), at most [`KID_ROWS`]; the rest and the idle ones only counted.
//!
//! Never anything from a pane: the words are the agent's own report (its
//! `@agent_progress` label), its activity blurb, its transcript's last step
//! or the first sentence of its reply.

use super::model::{Mood, Tile};
use super::pics::{self, Pic, Placed};
use crate::insight::AgentText;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::progress::Etr;
use crate::sidebar::layout::{self as sl, bold, fit, seg, width, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::tmux_colour;
use crate::text::wez::clip;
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
/// Most kid rows under a card; past it one `+N more` row.
pub const KID_ROWS: usize = 3;
/// The question's lines at most.
const ASK_LINES: usize = 2;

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

/// The opening sentence of `text`'s first prose paragraph (not a list
/// item, heading, table, quote or code), markdown dropped: up to the first
/// `.`, `!` or `?` that a space or the end follows.
pub fn opening(text: &str) -> Option<String> {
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
    let p = crate::text::plain(&para.join(" "));
    let end = p.char_indices().find(|&(i, c)| matches!(c, '.' | '!' | '?') && p[i + c.len_utf8()..].starts_with(' ')).map_or(p.len(), |(i, c)| i + c.len_utf8());
    let s = p[..end].trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// What a WORKING agent is doing now, in its own words: its progress label,
/// else its activity blurb, else its transcript's last step, else its run
/// detail.
pub fn doing(a: &Agent, text: Option<&AgentText>) -> String {
    label(a)
        .or_else(|| a.blurb.as_deref().map(one_line).filter(|s| !s.is_empty()))
        .or_else(|| text.and_then(|x| x.last_step.as_deref()).map(one_line).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| one_line(&a.detail))
}

/// A card's words by state: working, what it is doing ([`doing`]); asking,
/// the question; failed, the reason; done or idle, the opening sentence of
/// the turn's final message (else its detail). Else what the sidebar's
/// card says. Empty: nothing at all to say.
pub fn words(t: &Tile, text: Option<&AgentText>, now: f64) -> String {
    let a = t.agent;
    let reason = || one_line(&t.need.map(|n| n.reason.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| a.detail.clone()));
    let s = match t.mood {
        Mood::Working => doing(a, text),
        Mood::Asking | Mood::Failed => reason(),
        Mood::Done | Mood::Idle => text.and_then(|x| x.final_text.as_deref()).and_then(opening).map(|s| one_line(&s)).unwrap_or_else(|| one_line(&crate::text::plain(&a.detail))),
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

/// The children that get a row: working (paused too) or asking/failed.
pub fn busy_kids(a: &Agent) -> Vec<&Agent> {
    a.family().into_iter().filter(|k| matches!(k.cat, Some(Cat::Working | Cat::Paused | Cat::NeedsInput | Cat::Failed))).collect()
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

/// One row of a card `w` wide: the rule, a cell, `left` and `right` fitted
/// to the content's width, a cell; on the card's ground.
fn row(t: &Tile, w: usize, sel: bool, left: Vec<Seg>, right: Vec<Seg>) -> Vec<Seg> {
    let mut r = vec![seg(pics::RULE_GLYPH, t.mood.hue()), seg(" ", "text")];
    r.extend(fit(content(w), left, right, None));
    r.push(seg(" ", "text"));
    ground(sl::clip_segs(r, w), bg(sel))
}

/// A row of nothing but the rule and the ground (the grid's padding).
pub fn blank(t: &Tile, w: usize, sel: bool) -> Vec<Seg> {
    row(t, w, sel, vec![], vec![])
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

/// A kid's row `w` wide (content): `↳`, its glyph, its task; its mini bar,
/// ETR and % (or its state's word) on the right. Its picture's offset in the
/// content when it has a bar.
fn kid_row(k: &Agent, w: usize, now: f64) -> (Vec<Seg>, Option<(usize, Pic)>) {
    let asking = matches!(k.cat, Some(Cat::NeedsInput | Cat::Failed));
    let left = vec![seg("  ↳ ", DIM), seg(format!("{} ", k.glyph), k.color.unwrap_or(DIM)), seg(k.kid_title().to_string(), "sub")];
    let mut right = Vec::new();
    let mut pic = None;
    if asking {
        let (wd, hue) = if k.cat == Some(Cat::Failed) { ("failed", "red") } else { ("needs you", "yellow") };
        right.push(bold(format!("  {wd}"), hue));
    } else {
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
            pic = Some((x, Pic::Bar { done, pace: None, hue: Ink::Pal(hue) }));
        }
    }
    (fit(w, left, right, None), pic)
}

/// The card of `t`, `w` wide; `sel` lifts it. `texts` finds what each agent
/// said (by window id).
pub fn draw<'a, 't>(t: &Tile<'a>, texts: impl Fn(&str) -> Option<&'t AgentText>, w: usize, sel: bool, now: f64) -> Drawn<'a> {
    let a = t.agent;
    let cw = content(w);
    let mut d = Drawn::default();
    let said = words(t, texts(&t.target().window_id).or_else(|| texts(&a.window_id)), now);
    // The meta line: letter, logo, space; kids and age, or the state.
    let mut left = vec![match a.letter {
        Some(l) => bold(format!("{:<2} ", letter_text(l)), space_ink(t.space)),
        None => seg("·  ", sl::PLACEHOLDER),
    }];
    left.extend([logo(a, cw >= WIDE), seg("  ", "text")]);
    if let Some(sp) = t.space.map(Space::label).filter(|s| !s.is_empty()) {
        left.push(seg(clip(&sp, 24), DIM));
    }
    let ag = crate::text::ago(a.since, now);
    let right = if t.mood == Mood::Working {
        let s = [kids_sum(a, cw < 2 * WIDE), Some(ag).filter(|s| !s.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        vec![seg(format!("  {s}"), DIM)]
    } else {
        let (wd, hue) = word(t);
        let s = if ag.is_empty() { wd.to_string() } else { format!("{wd} {ag}") };
        vec![seg("  ", DIM), bold(s, hue)]
    };
    d.rows.push(row(t, w, sel, left, right));
    // The title.
    d.rows.push(row(t, w, sel, vec![bold(a.title.clone(), "text")], vec![]));
    match t.mood {
        Mood::Asking | Mood::Failed => {
            // The inset: its label, the question.
            let (name, hue) = match t.mood {
                Mood::Failed => ("FAILED", "red"),
                _ if t.target().prompt_up => ("PERMISSION", "yellow"),
                _ => ("ASKS YOU", "yellow"),
            };
            let inset = Ink::Mix(hue, 12);
            let box_row = |segs: Vec<Seg>| vec![Seg { bg: Some(inset), ..seg(" ", "text") }].into_iter().chain(ground(fit(cw.saturating_sub(1), segs, vec![], None), inset)).collect::<Vec<_>>();
            d.rows.push(row(t, w, sel, box_row(vec![bold(name, hue)]), vec![]));
            let q = if said.is_empty() { (if t.mood == Mood::Failed { "failed" } else { "waiting on you" }).to_string() } else { said };
            for l in crate::review::view::wrap(&q, cw.saturating_sub(2).max(1), ASK_LINES) {
                d.rows.push(row(t, w, sel, box_row(vec![seg(l, "text")]), vec![]));
            }
        }
        _ => {
            let s = if said.is_empty() { seg("no activity yet", sl::PLACEHOLDER) } else { seg(said, DIM) };
            d.rows.push(row(t, w, sel, vec![s], vec![]));
            // The progress row.
            let y = d.rows.len() as u16;
            let st = stat(a, now);
            let mut right = vec![seg(" ", DIM)];
            // Always an ETR and a %: `--` for what is not known.
            right.push(st.as_ref().and_then(|s| s.etr.clone()).unwrap_or_else(|| seg(format!("{UNKNOWN:>5}"), sl::PLACEHOLDER)));
            right.push(seg("  ", DIM));
            right.push(st.as_ref().map_or_else(|| seg(format!("{UNKNOWN:>4}"), sl::PLACEHOLDER), |s| s.pct.clone()));
            let n = cw.saturating_sub(width(&right));
            let (done, hue) = st.as_ref().map_or((None, DIM), |s| (s.done, s.hue));
            let left = if cw >= BAR_MIN { bar(done, n, hue) } else { vec![] };
            if cw >= BAR_MIN && n > 0 {
                d.pics.push(Placed { x: 2, y, w: n as u16, h: 1, pic: Pic::Bar { done, pace: pace(a, now), hue: Ink::Pal(hue) } });
            }
            d.rows.push(row(t, w, sel, left, right));
        }
    }
    // The kids: those at work or asking, the rest counted.
    let kids = busy_kids(a);
    for k in kids.iter().take(KID_ROWS) {
        let y = d.rows.len() as u16;
        let (r, pic) = kid_row(k, cw, now);
        if let Some((x, p)) = pic {
            d.pics.push(Placed { x: 2 + x as u16, y, w: KID_BAR as u16, h: 1, pic: p });
        }
        d.kids.push((y, *k));
        d.rows.push(row(t, w, sel, r, vec![]));
    }
    let more = kids.len().saturating_sub(KID_ROWS);
    let idle = a.nested.len().saturating_sub(kids.len());
    if more > 0 || (idle > 0 && !kids.is_empty()) {
        let mut parts = Vec::new();
        if more > 0 {
            parts.push(format!("+{more} more"));
        }
        if idle > 0 {
            parts.push(format!("{idle} idle"));
        }
        d.rows.push(row(t, w, sel, vec![seg(format!("  ↳ {}", parts.join(" · ")), sl::LABEL)], vec![]));
    }
    d.pics.insert(0, Placed { x: 0, y: 0, w: 1, h: d.rows.len() as u16, pic: Pic::Rule(Ink::Pal(t.mood.hue())) });
    d
}
