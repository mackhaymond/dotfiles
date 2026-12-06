//! One tile of the wall: what an agent was asked and what it is saying,
//! big enough to triage without going there.
//!
//! ```text
//! ┌─ ⠋ y  Agent collaboration · main ────────────── 95% ██████████ · 25m ─┐
//! │ running tests                                                         │
//! │ You: make the overview a wall of tiles, one per live agent, showing… │
//! │                                                                       │
//! │ The reply so far, re-flowed to the tile's width, bottom-aligned so the│
//! │ newest lines show and older ones scroll off the top.                  │
//! │ › Reading render.rs                                                   │
//! │ ⠋ Running cargo test                                                  │
//! │ ↳ kid task               40% ████  running tests                      │
//! └─ 60m ···████████████████ ───────── +272 −77 · 3 files · ctx 43% · main ─┘
//! ```
//!
//! The title on the top border (state glyph, or a NEEDS YOU chip; letter,
//! title, space; % done, bar and age), the HEADLINE (one bold line: the
//! progress label, the question, the failure, or the reply's last prose
//! paragraph's opening sentence, [`headline`]), "You:" (the latest prompt,
//! dim, at most 2 lines, 1 in a quiet tile), the BODY (the reply, the
//! steps while working, an ask pinned at the bottom with `⏎ go answer`, a
//! failure's reason; a pane tail for a harness with no transcript), the
//! kids, and on the bottom border the hour's state timeline (an active
//! tile's) and the footer facts. Peeked, the body is the pane's live
//! colour capture.

use super::feed::{has_transcript, Content, Stats, Text};
use super::grid::Cell;
use super::md;
use super::model::{Mood, Tile};
use super::render::{Hit, HitKind, Line};
use super::timeline;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::sidebar::layout::{self as sl, bold, clip_segs, on, seg, width, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::{ink_on, tmux_colour};
use crate::text::wez::clip;
use crate::view::{Agent, Space};
use ratatui::style::{Color, Modifier};
use std::rc::Rc;

/// A tile's border when nothing needs him (working, idle, paused).
pub const EDGE: Hue = "surface2";
/// "You:" and the prompt after it.
const YOU: Hue = "overlay1";
const STEP: Hue = "overlay1";
/// How Claude records an interrupted turn as the next "prompt".
const INTERRUPTED: &str = "[Request interrupted by user";
/// Kid rows shown before `+N more`.
const KIDS: usize = 4;
/// The title cells kept before the space, the age or the bar give way.
const TITLE_KEEP: usize = 30;
/// Steps shown under a reply with text (all of them without one).
const STEPS_UNDER_REPLY: usize = 4;
/// Bookkeeping calls, never steps (`Tmux: progress`, ToolSearch).
const BOOKKEEPING: [&str; 3] = ["Tmux: progress", "Loading tools", "Tmux: whoami"];
/// A turn before's reply (no reply yet on this one) and its rule.
const EARLIER: Hue = "overlay2";
const RULE: Hue = "overlay1";

/// The clock, the spinner and the text the tiles draw.
#[derive(Debug, Clone, Copy)]
pub struct Cx<'c> {
    pub now: f64,
    pub spin: usize,
    pub content: &'c Content,
}

/// One tile drawn: its lines, hits, who it stands for, whether a spinner
/// is on it, whether its body is a pane tail (the loop refreshes those).
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    pub covers: Vec<(String, String)>,
    pub spin: bool,
    pub tail: bool,
}

/// The border's ink by mood: saturated only for NEEDS YOU (yellow asking,
/// red failed), a calm accent for done unseen, dim otherwise.
pub fn edge_ink(m: Mood) -> Ink {
    match m {
        Mood::Asking => Ink::Pal("yellow"),
        Mood::Failed => Ink::Pal("red"),
        Mood::Done => Ink::Mix("green", 55),
        Mood::Working | Mood::Idle => Ink::Pal(EDGE),
    }
}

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

/// `left`, the gap filled with `fill` in `ink`, `right`: exactly `w`.
pub fn fit_ink(w: usize, left: Vec<Seg>, right: Vec<Seg>, fill: char, ink: Ink) -> Vec<Seg> {
    let right = clip_segs(right, w);
    let rw = width(&right);
    let mut out = clip_segs(left, w - rw);
    let pad = w - width(&out) - rw;
    if pad > 0 {
        out.push(seg(fill.to_string().repeat(pad), ink));
    }
    out.extend(right);
    out
}

/// The % done (`40%`) and, with `bar` cells, its bar.
fn pct(a: &Agent, now: f64, bar: usize) -> Vec<Seg> {
    let Some(c) = a.progress_cell(now) else { return Vec::new() };
    let (hue, b) = sl::pct_ink(c, "overlay2");
    let t = c.text().trim().to_string();
    let mut v = vec![if b { bold(t, hue) } else { seg(t, hue) }];
    if let (true, Some(p)) = (bar > 0, c.pct()) {
        let n = (usize::from(p.min(100)) * bar + 50) / 100;
        v.push(seg(" ", "text"));
        v.push(seg("█".repeat(n), sl::PCT_HUE));
        v.push(seg("░".repeat(bar - n), "surface1"));
    }
    v
}

/// Its `@agent_progress` label, one line.
fn label(a: &Agent) -> Option<String> {
    a.progress.as_ref().map(|r| crate::text::sanitize(&r.label).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty())
}

/// The title row's left and right halves (`room` cells between the border
/// corners). What stays when it is tight, most wanted first: the letter
/// and title, the % and bar, the age, the space, a state word: the richest
/// form that fits a title of [`TITLE_KEEP`] cells (the title clipped to
/// what is left). (The progress label is the headline's.)
fn title(t: &Tile, cx: Cx, room: usize, peek: bool) -> (Vec<Seg>, Vec<Seg>) {
    let a = t.agent;
    let mut head = Vec::new();
    match t.mood {
        Mood::Asking | Mood::Failed => {
            let (word, ink) = if t.mood == Mood::Asking { (if t.need.is_some_and(|n| n.agent.detail_kind == "perm") { "◉ PERM" } else { "◉ ASKS" }, Ink::Pal("yellow")) } else { ("✕ FAILED", Ink::Pal("red")) };
            head.push(Seg { bold: true, ..on(format!(" {word} "), ink_on(ink), ink) });
            head.push(seg(" ", "text"));
        }
        _ => {
            if let Some(w) = sl::word_at(a, cx.spin).filter(|w| !w.glyph.is_empty()) {
                head.push(bold(format!("{} ", w.glyph), w.hue));
            }
        }
    }
    head.push(letter_seg(a, space_ink(t.space)));
    head.push(seg(" ", "text"));
    let space: Vec<Seg> = t.space.map(|sp| vec![seg(format!(" · {}", sp.label()), "overlay2")]).unwrap_or_default();
    let live: Vec<Seg> = if peek { vec![bold(" · live", "teal")] } else { Vec::new() };
    let ag = crate::text::ago(a.since, cx.now);
    let age = |sep: &str| if ag.is_empty() { Vec::new() } else { vec![seg(format!("{sep}{ag}"), "overlay2")] };
    // The forms, richest first: (space shown, the right side).
    let mut forms: Vec<(bool, Vec<Seg>)> = Vec::new();
    let join = |parts: Vec<Vec<Seg>>| -> Vec<Seg> {
        let mut v: Vec<Seg> = Vec::new();
        for p in parts.into_iter().filter(|p| !p.is_empty()) {
            if !v.is_empty() {
                v.push(seg(" ", "text"));
            }
            v.extend(p);
        }
        v
    };
    if t.mood == Mood::Working && a.progress_cell(cx.now).is_some() {
        let (full, bare, agep) = (pct(a, cx.now, 10), pct(a, cx.now, 0), age("· "));
        forms.push((true, join(vec![full.clone(), agep.clone()])));
        forms.push((false, join(vec![full.clone(), agep])));
        forms.push((false, full));
        forms.push((false, bare));
    } else {
        if !t.mood.needs() {
            if let Some(w) = sl::word_at(a, cx.spin).filter(|w| !w.word.is_empty()) {
                let mut f = vec![bold(w.word, w.hue)];
                f.extend(age(" · "));
                forms.push((true, f));
            }
        }
        forms.push((true, age("")));
        forms.push((false, age("")));
    }
    forms.push((false, Vec::new()));
    let tw = crate::text::wez::dwidth(&a.title);
    let keep = tw.min(TITLE_KEEP);
    let pad = |r: &Vec<Seg>| if r.is_empty() { 0 } else { width(r) + 2 };
    let n = forms.len();
    let (with_space, right) = forms
        .into_iter()
        .enumerate()
        .find(|(i, (s, r))| *i + 1 == n || width(&head) + keep + if *s { width(&space) } else { 0 } + width(&live) + 1 + pad(r) <= room)
        .map(|(_, f)| f)
        .unwrap_or_default();
    let mut right = right;
    if !right.is_empty() {
        right.insert(0, seg(" ", "text"));
        right.push(seg(" ", "text"));
    }
    let extra = if with_space { width(&space) } else { 0 } + width(&live) + 1;
    let title_room = room.saturating_sub(width(&head) + extra + width(&right)).max(keep.min(room.saturating_sub(width(&head))));
    let mut left = head;
    left.push(bold(clip(&a.title, title_room), "text"));
    if with_space {
        left.extend(space);
    }
    left.extend(live);
    left.push(seg(" ", "text"));
    (left, right)
}

/// Which prose paragraph of a reply a headline comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Para {
    First,
    Last,
}

/// `reply`'s prose paragraphs (not a list item, heading, table, quote or
/// code, nor a cut reply's `…` line), as line ranges, in order.
fn prose_paras(reply: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = reply.lines().collect();
    let mut out = Vec::new();
    let mut fence = false;
    let mut at: Option<usize> = None;
    let close = |at: &mut Option<usize>, end: usize, out: &mut Vec<(usize, usize)>| {
        if let Some(a) = at.take() {
            let f = lines[a].trim();
            let list = f.starts_with("- ") || f.starts_with("* ") || f.starts_with("+ ") || f.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !list && !f.starts_with('#') && !f.starts_with('|') && !f.starts_with('>') {
                out.push((a, end));
            }
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if t.starts_with("```") {
            close(&mut at, i, &mut out);
            fence = !fence;
        } else if fence {
        } else if t.is_empty() || t == "…" {
            close(&mut at, i, &mut out);
        } else if at.is_none() {
            at = Some(i);
        }
    }
    close(&mut at, lines.len(), &mut out);
    out
}

/// A paragraph's text, markdown dropped, its lines one line.
fn para_text(reply: &str, (a, b): (usize, usize)) -> String {
    let ls: Vec<&str> = reply.lines().skip(a).take(b - a).map(str::trim).collect();
    crate::text::plain(&ls.join(" "))
}

/// The opening sentence of `text`: up to the first `.`, `!` or `?` that a
/// space or the end follows.
fn first_sentence(text: &str) -> &str {
    let end = text.char_indices().find(|&(i, c)| matches!(c, '.' | '!' | '?') && text[i + c.len_utf8()..].starts_with(' ')).map_or(text.len(), |(i, c)| i + c.len_utf8());
    text[..end].trim()
}

/// The opening sentence of `reply`'s first or last prose paragraph,
/// markdown dropped.
pub fn opening(reply: &str, which: Para) -> Option<String> {
    let ps = prose_paras(reply);
    let p = match which {
        Para::First => ps.first(),
        Para::Last => ps.last(),
    }?;
    let s = first_sentence(&para_text(reply, *p)).to_string();
    (!s.is_empty()).then_some(s)
}

/// `reply` without `sentence` at the start of its `which` prose paragraph
/// (the headline says it): the rest of that paragraph stays (as plain
/// text), an emptied one goes with the blank line after it.
pub fn without(reply: &str, which: Para, sentence: &str) -> String {
    let ps = prose_paras(reply);
    let Some(&(a, b)) = (match which {
        Para::First => ps.first(),
        Para::Last => ps.last(),
    }) else {
        return reply.to_string();
    };
    let text = para_text(reply, (a, b));
    let Some(rest) = text.strip_prefix(sentence) else { return reply.to_string() };
    let rest = rest.trim();
    let lines: Vec<&str> = reply.lines().collect();
    let mut out: Vec<&str> = lines[..a].to_vec();
    if !rest.is_empty() {
        out.push(rest);
        out.extend(&lines[b..]);
    } else {
        let skip = usize::from(lines.get(b).is_some_and(|l| l.trim().is_empty()));
        out.extend(&lines[(b + skip).min(lines.len())..]);
    }
    // (No blank line left hanging at either end.)
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    out.join("\n")
}

/// Where a headline's sentence came from (the body leaves it out there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    /// The first prose paragraph of the turn's final message
    /// ([`Text::final_text`]).
    Final,
    /// The last prose paragraph of the whole reply.
    Last,
}

/// The headline: one line saying where the agent stands, bold. Working: its
/// progress label, else the final message's opening sentence when nothing
/// came after it, else the step it is on, else its run detail, else a dim
/// `working · no activity yet`; asking: the question's first line; failed:
/// the reason; done or idle: the opening sentence of the turn's FINAL
/// message (its first prose paragraph: the final message leads with its
/// conclusion; an earlier block is a preamble), else of the reply's last
/// prose paragraph, else its detail. → (the line, where the sentence came
/// from with the sentence: the body leaves it out).
fn headline(t: &Tile, text: Option<&Text>) -> (Option<Vec<Seg>>, Option<(Src, String)>) {
    let a = t.agent;
    let said = || t.need.map(|n| n.reason.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| a.detail.clone());
    let first = |s: String| crate::text::sanitize(s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim());
    let fin = || text.and_then(|x| x.final_text.as_deref()).and_then(|f| opening(f, Para::First));
    let mut strip = None;
    let (s, hue): (String, Hue) = match t.mood {
        Mood::Working => {
            let said_last = || {
                let s = fin().filter(|_| text.is_some_and(|x| x.text_last))?;
                strip = Some((Src::Final, s.clone()));
                Some(crate::text::sanitize(&s))
            };
            let step = || text.and_then(|x| steps_of(&x.steps).pop()).map(|(s, _)| s);
            let s = label(a).or_else(said_last).or_else(step).unwrap_or_else(|| first(a.detail.clone()));
            if s.trim().is_empty() {
                return (Some(vec![seg("working · no activity yet", "overlay2")]), None);
            }
            (s, "text")
        }
        Mood::Asking => (Some(first(said())).filter(|s| !s.is_empty()).unwrap_or_else(|| "waiting on you".into()), "yellow"),
        Mood::Failed => (Some(first(said())).filter(|s| !s.is_empty()).unwrap_or_else(|| "failed".into()), "red"),
        Mood::Done | Mood::Idle => {
            let reply = text.and_then(|x| x.reply.as_deref());
            let open = fin().map(|s| (s, Src::Final)).or_else(|| reply.and_then(|r| opening(r, Para::Last)).map(|s| (s, Src::Last)));
            match open {
                Some((s, p)) => {
                    strip = Some((p, s.clone()));
                    (crate::text::sanitize(&s), "text")
                }
                None => (first(crate::text::plain(&a.detail)), "text"),
            }
        }
    };
    ((!s.trim().is_empty()).then(|| vec![bold(s, hue)]), strip)
}

/// What the body draws of `text` with the headline's sentence (`strip`)
/// left out: (the whole reply, the final message on its own).
fn shown_text(text: &Text, strip: Option<&(Src, String)>) -> (Option<String>, Option<String>) {
    let (reply, fin) = (text.reply.clone(), text.final_text.clone());
    match strip {
        Some((Src::Final, s)) => {
            let f = fin.as_deref().map(|f| without(f, Para::First, s));
            // (The reply ends with the final message when neither was cut.)
            let r = match (reply.as_deref(), fin.as_deref(), &f) {
                (Some(r), Some(old), Some(new)) if r.ends_with(old) => {
                    let pre = r[..r.len() - old.len()].trim_end();
                    Some(if pre.is_empty() { new.clone() } else if new.is_empty() { pre.to_string() } else { format!("{pre}\n\n{new}") })
                }
                _ => reply,
            };
            (r, f)
        }
        Some((Src::Last, s)) => (reply.map(|r| without(&r, Para::Last, s)), fin),
        None => (reply, fin),
    }
}

/// The footer's facts, the most that fit `room`: `+272 −77 · 3 files ·
/// ctx 43% · main`.
fn facts(st: Option<&Stats>, room: usize) -> Vec<Seg> {
    let Some(st) = st else { return Vec::new() };
    let mut parts: Vec<Vec<Seg>> = Vec::new();
    if let Some(d) = st.diff {
        parts.push(vec![seg(format!("+{}", d.added), "green"), seg(" ", "text"), seg(format!("−{}", d.removed), "red")]);
    }
    if st.files > 0 {
        parts.push(vec![seg(format!("{} file{}", st.files, if st.files == 1 { "" } else { "s" }), "overlay2")]);
    }
    if let Some(c) = st.ctx {
        let pct = (c * 100.0).round() as u32;
        parts.push(vec![seg(format!("ctx {pct}%"), if pct >= 80 { "peach" } else { "overlay2" })]);
    }
    if !st.branch.is_empty() {
        parts.push(vec![seg(clip(&st.branch, 24), "lavender")]);
    }
    // Drop from the end until they fit (with a space each side).
    while !parts.is_empty() {
        let mut v = vec![seg(" ", "text")];
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                v.push(seg(" · ", "overlay"));
            }
            v.extend(p.iter().cloned());
        }
        v.push(seg(" ", "text"));
        if width(&v) <= room {
            return v;
        }
        parts.pop();
    }
    Vec::new()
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

/// The body's last lines, `rows` of them at most, `iw` wide: the main text
/// (reply, pane tail, or a placeholder), the steps under it while working,
/// the ask or the failure pinned at the bottom. → (lines, a spinner drawn,
/// the main text is a pane tail).
fn body(t: &Tile, cx: Cx, text: Option<&Text>, strip: Option<&(Src, String)>, iw: usize, rows: usize) -> (Vec<Vec<Seg>>, bool, bool) {
    if rows == 0 {
        return (Vec::new(), false, false);
    }
    let a = t.agent;
    let mut spin = false;
    // The ask or the failure: the question verbatim, highlighted.
    let mut bottom: Vec<Vec<Seg>> = Vec::new();
    let said = t.need.map(|n| n.reason.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| a.detail.clone());
    match t.mood {
        Mood::Asking => {
            let q = if said.is_empty() { "waiting on you".to_string() } else { said };
            bottom = md::wrap_plain(&q, iw, iw, rows.saturating_sub(1).max(1), "yellow");
            if rows > 1 {
                bottom.push(vec![bold("⏎", "blue"), seg(" go answer", "overlay2")]);
            }
        }
        Mood::Failed if !said.is_empty() => bottom = md::wrap_plain(&said, iw, iw, rows.div_ceil(2), "red"),
        _ => {}
    }
    let left = rows - bottom.len().min(rows);
    // The main text.
    let tail = !has_transcript(a);
    let mut said_all = false;
    // The final message on its own (done or idle: drawn from its start
    // when the whole reply does not fit).
    let mut fin_rows: Rc<Vec<md::Row>> = Rc::default();
    let main: Rc<Vec<md::Row>> = if tail {
        Rc::new(cx.content.tails.get(&a.window_id).map(|ls| ls.iter().map(|l| md::Row { segs: vec![seg(clip(&crate::text::sanitize(l), iw), "text")], cont: false }).collect()).unwrap_or_default())
    } else {
        // (Without the sentence the headline already says.)
        let (reply, fin) = text.map(|x| shown_text(x, strip)).unwrap_or_default();
        // (All of it in the headline: nothing more to say, not nothing said.)
        said_all = reply.as_deref().is_some_and(|r| r.trim().is_empty());
        if t.mood != Mood::Working {
            fin_rows = fin.filter(|f| !f.trim().is_empty()).map(|f| cx.content.reply_rows(&f, iw)).unwrap_or_default();
        }
        reply.filter(|r| !r.trim().is_empty()).map(|r| cx.content.reply_rows(&r, iw)).unwrap_or_default()
    };
    let working = t.mood == Mood::Working && !tail;
    // A new turn with nothing said yet: the turn before's reply, dim.
    let earlier: Rc<Vec<md::Row>> = match text {
        Some(x) if working && main.is_empty() => cx.content.earlier_of(&a.window_id, &x.prompt_full).map(|r| cx.content.reply_rows(r, iw)).unwrap_or_default(),
        _ => Rc::default(),
    };
    // The steps while working (newest last, the current one bright): at
    // most a few under a reply, all of them without one.
    let mut steps: Vec<Vec<Seg>> = Vec::new();
    if working {
        let ss = steps_of(text.map(|t| t.steps.as_slice()).unwrap_or(&[]));
        let cap = if main.is_empty() { left } else { STEPS_UNDER_REPLY.min(left.saturating_sub(1)).max(1) };
        let k = ss.len().min(cap);
        for (i, (s, n)) in ss[ss.len() - k..].iter().enumerate() {
            let times = if *n > 1 { vec![seg(format!(" ×{n}"), "overlay2")] } else { Vec::new() };
            let mut v = if i + 1 == k {
                spin = true;
                vec![seg(format!("{} ", sl::SPIN[cx.spin % sl::SPIN.len()]), "blue"), seg(s.clone(), "text")]
            } else {
                vec![seg("› ", STEP), seg(s.clone(), STEP)]
            };
            v.extend(times);
            steps.push(clip_segs(v, iw));
        }
    }
    let mut out: Vec<Vec<Seg>> = Vec::new();
    if main.is_empty() && steps.is_empty() && bottom.is_empty() && earlier.is_empty() && !said_all {
        // Nothing from the transcript yet: the sidebar's own line.
        let says = match sl::says(a, cx.now) {
            Says::Now(s) | Says::Said(s) if s.trim().is_empty() => Says::Nothing,
            s => s,
        };
        match says {
            // (A working agent's run detail is what it does now, too.)
            Says::Now(s) => out.push(clip_segs(vec![seg("› ", "blue"), seg(s, "text")], iw)),
            Says::Said(s) if t.mood == Mood::Working => out.push(clip_segs(vec![seg("› ", "blue"), seg(s, "text")], iw)),
            Says::Said(s) => out = md::wrap_plain(&s, iw, iw, left.max(1), "overlay2"),
            Says::Prompt(_) | Says::Nothing => out.push(vec![seg(if tail { "no output yet" } else { "no reply yet" }, sl::PLACEHOLDER)]),
        }
    }
    let room = left.saturating_sub(steps.len());
    if main.len() > room && fin_rows.len() >= room {
        // Done or idle, too long: the final message from its START (its
        // conclusion; the tail of everything is footnotes), `⋮` under it.
        out.extend(head_cut(&fin_rows, room));
    } else if !main.is_empty() {
        out.extend(cut(&main, room));
    } else if !earlier.is_empty() && room >= 3 {
        out.push(vec![seg("── earlier ──", RULE)]);
        out.extend(cut(&earlier, room - 1).into_iter().map(|l| tint(l, EARLIER)));
    }
    out.extend(steps);
    let keep = left.min(out.len());
    let mut out: Vec<Vec<Seg>> = out.split_off(out.len() - keep);
    out.extend(bottom.into_iter().take(rows));
    (out, spin, tail)
}

/// The steps worth showing: bookkeeping calls dropped, a run of the same
/// step once with its count.
fn steps_of(raw: &[String]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for s in raw {
        let s = crate::text::sanitize(s);
        if BOOKKEEPING.iter().any(|b| s.starts_with(b)) {
            continue;
        }
        match out.last_mut() {
            Some((last, n)) if *last == s => *n += 1,
            _ => out.push((s, 1)),
        }
    }
    out
}

/// The first of `rows` that fit `room`, every row used: cut at the bottom
/// with a dim `⋮` (never right under a blank line); in a body of
/// [`SHORT_CUT`] rows or fewer, blank lines dropped.
fn head_cut(rows: &[md::Row], room: usize) -> Vec<Vec<Seg>> {
    let rows: Vec<&md::Row> = if room <= SHORT_CUT { rows.iter().filter(|r| !r.segs.is_empty()).collect() } else { rows.iter().collect() };
    if rows.len() <= room {
        return rows.into_iter().map(|r| r.segs.clone()).collect();
    }
    let k = if room >= 2 { room - 1 } else { room };
    let mut v: Vec<&md::Row> = rows[..k].to_vec();
    let mut i = k;
    while v.last().is_some_and(|r| r.segs.is_empty()) && i < rows.len() {
        v.pop();
        while i < rows.len() && rows[i].segs.is_empty() {
            i += 1;
        }
        if let Some(r) = rows.get(i) {
            v.push(r);
            i += 1;
        }
    }
    let mut out: Vec<Vec<Seg>> = v.into_iter().map(|r| r.segs.clone()).collect();
    if room >= 2 {
        out.push(vec![seg("⋮", RULE)]);
    }
    out
}

/// A body this short or shorter is cut without blank lines ([`cut`]).
const SHORT_CUT: usize = 4;

/// The last of `rows` that fit `room`. Cut at the top: a dim `⋮` first,
/// and the text starts at a paragraph or bullet when one is at most two
/// rows further down (in a body of [`SHORT_CUT`] rows or fewer: blank
/// lines dropped, every row text).
fn cut(rows: &[md::Row], room: usize) -> Vec<Vec<Seg>> {
    if rows.len() <= room {
        return rows.iter().map(|r| r.segs.clone()).collect();
    }
    if room <= SHORT_CUT {
        // A few rows (a quiet tile): every one of them text, no blank line
        // anywhere, no paragraph snap that would leave one empty.
        let text: Vec<&md::Row> = rows.iter().filter(|r| !r.segs.is_empty()).collect();
        if text.len() <= room {
            return text.into_iter().map(|r| r.segs.clone()).collect();
        }
        let k = if room >= 3 { room - 1 } else { room };
        let tail = text[text.len() - k..].iter().map(|r| r.segs.clone());
        return if room >= 3 { std::iter::once(vec![seg("⋮", RULE)]).chain(tail).collect() } else { tail.collect() };
    }
    if room < 3 {
        return rows[rows.len() - room..].iter().map(|r| r.segs.clone()).collect();
    }
    let mut start = rows.len() - (room - 1);
    if let Some(d) = (0..=2).find(|&d| rows.get(start + d).is_some_and(|r| !r.cont)) {
        start += d;
    }
    // (Never a blank line right under the `⋮`.)
    while rows.get(start).is_some_and(|r| r.segs.is_empty()) && start + 1 < rows.len() {
        start += 1;
    }
    std::iter::once(vec![seg("⋮", RULE)]).chain(rows[start..].iter().map(|r| r.segs.clone())).collect()
}

/// Every segment of `l` in `hue` (bold kept).
fn tint(l: Vec<Seg>, hue: Hue) -> Vec<Seg> {
    l.into_iter().map(|s| Seg { fg: Ink::Pal(hue), ..s }).collect()
}

/// `l` a step dimmer (an old idle tile's body).
fn dimmer(l: Vec<Seg>) -> Vec<Seg> {
    l.into_iter()
        .map(|s| {
            let fg = match s.fg {
                Ink::Pal("text") => Ink::Pal("sub"),
                Ink::Pal("teal") => Ink::Pal("dimteal"),
                Ink::Pal("blue") => Ink::Pal("dimblue"),
                Ink::Pal("overlay2") => Ink::Pal("overlay1"),
                f => f,
            };
            Seg { fg, ..s }
        })
        .collect()
}

/// The kids' rows (at most `rows`): `↳ name  40% ████  label`, a `+N more`
/// last when they do not all fit.
fn kid_rows<'a>(a: &'a Agent, cx: Cx, iw: usize, rows: usize) -> Vec<(Vec<Seg>, Option<&'a Agent>)> {
    let fam = a.family();
    if fam.is_empty() || rows == 0 {
        return Vec::new();
    }
    let show = if fam.len() <= rows.min(KIDS) { fam.len() } else { rows.min(KIDS + 1) - 1 };
    let mut out = Vec::new();
    for k in &fam[..show] {
        let mut left = vec![seg(format!("{}↳ ", "  ".repeat(usize::from(k.depth.saturating_sub(1)).min(2))), "overlay2")];
        if let Some(w) = sl::word_at(k, cx.spin).filter(|w| !w.glyph.is_empty()) {
            left.push(seg(format!("{} ", w.glyph), w.hue));
        }
        left.push(seg(k.kid_title().to_string(), "text"));
        let mut right = pct(k, cx.now, 4);
        if let Some(l) = label(k) {
            right.push(seg(format!("  {}", clip(&l, 24)), "overlay2"));
        }
        if !right.is_empty() {
            right.insert(0, seg("  ", "text"));
        }
        let right = if width(&right) * 2 > iw { Vec::new() } else { right };
        out.push((sl::fit(iw, left, right, None), Some(*k)));
    }
    if show < fam.len() {
        out.push((sl::fit(iw, vec![seg(format!("+{} more", fam.len() - show), sl::LABEL)], vec![], None), None));
    }
    out
}

/// Tile `t` in `cell`; `peek`: the live capture as its body.
pub fn draw(t: &Tile, cell: Cell, cx: Cx, peek: bool) -> Drawn {
    let a = t.agent;
    let (x0, y0, w, h) = (cell.x, cell.y, usize::from(cell.w), usize::from(cell.h));
    let mut d = Drawn::default();
    if w < 6 || h < 2 {
        return d;
    }
    let edge = edge_ink(t.mood);
    let e = |s: &str| seg(s, edge);
    let iw = w - 4;
    let ih = h - 2;
    // The top border and its title.
    let room = w - 5;
    let (left, right) = title(t, cx, room, peek);
    let quiet = t.quiet(cx.now);
    let mut top = vec![e("┌─ ")];
    top.extend(fit_ink(room, left, right, '─', edge));
    top.push(e("─┐"));
    d.spin |= t.mood == Mood::Working && a.cat == Some(Cat::Working);
    d.lines.push(Line { x: x0, y: y0, segs: top });
    let text = cx.content.texts.get(&a.window_id);
    // Inside: You, the body, the kids.
    let mut rows: Vec<(Vec<Seg>, Option<&Agent>)> = Vec::new();
    let live = cx.content.peek.as_ref().filter(|(k, ls)| peek && *k == a.window_id && !ls.is_empty());
    if let Some((_, ls)) = live {
        let k = ls.len().saturating_sub(ih);
        rows.extend(ls[k..].iter().map(|l| (styled(l, iw), None)));
    } else {
        // The headline, then You (2 lines, 1 in a quiet tile), the body.
        let (hl, strip) = headline(t, text);
        // (No headline drawn: the body keeps its sentence.)
        let strip = strip.filter(|_| hl.is_some() && ih >= 3);
        if let Some(hl) = hl.filter(|_| ih >= 3) {
            rows.push((clip_segs(hl, iw), None));
        }
        let you_max = if quiet || ih < 8 { usize::from(ih >= 4) } else { 2 };
        // (Claude's interrupt marker as the latest prompt: `(interrupted)`.)
        let prompt = text
            .and_then(|t| t.prompt_full.as_deref())
            .map(|p| if p.trim_start().starts_with(INTERRUPTED) { "(interrupted)".to_string() } else { p.split_whitespace().collect::<Vec<_>>().join(" ") })
            .filter(|p| !p.is_empty());
        if let Some(p) = prompt.filter(|_| you_max > 0) {
            // (Every line after `You: ` hangs under the prompt's start.)
            for (i, l) in md::wrap_plain(&p, iw - 5, iw - 5, you_max, YOU).into_iter().enumerate() {
                let mut v = vec![if i == 0 { bold("You: ", YOU) } else { seg("     ", YOU) }];
                v.extend(l);
                rows.push((v, None));
            }
        }
        let kid_room = ih.saturating_sub(rows.len() + 2);
        let kids = kid_rows(a, cx, iw, kid_room);
        let (mut b, spin, tail) = body(t, cx, text, strip.as_ref(), iw, ih - rows.len() - kids.len());
        if quiet {
            b = b.into_iter().map(dimmer).collect();
        }
        d.spin |= spin || a.nested.iter().any(|k| k.cat == Some(Cat::Working));
        d.tail = tail;
        let pad = (ih - rows.len() - kids.len()).saturating_sub(b.len());
        rows.extend(std::iter::repeat_with(|| (Vec::new(), None)).take(pad));
        rows.extend(b.into_iter().map(|l| (l, None)));
        rows.extend(kids);
    }
    rows.resize_with(ih, || (Vec::new(), None));
    for (i, (segs, kid)) in rows.into_iter().enumerate() {
        let y = y0 + 1 + i as u16;
        let mut v = vec![e("│ ")];
        v.extend(sl::fit(iw, segs, vec![], None));
        v.push(e(" │"));
        d.lines.push(Line { x: x0, y, segs: v });
        if let Some(k) = kid {
            d.hits.push(Hit { x: x0 + 1, y, w: (w - 2) as u16, h: 1, target: go(k), key: k.window_id.clone(), letter: k.letter, kind: HitKind::Kid, needs: false });
        }
    }
    // The bottom border: the hour's timeline (an active tile's), the facts.
    let foot = w - 4;
    let st = cx.content.stats.get(&a.window_id);
    let mut lf = Vec::new();
    if let Some((n, per)) = timeline::shape(foot.saturating_sub(8) / 2).filter(|_| !quiet) {
        let cur = t.need.map_or(a.cat, |n| n.agent.cat);
        let cells = timeline::states(cx.content.events_of(&a.window_id), &a.window_id, cur, a.since, cx.now as i64, n, per);
        lf.push(seg(" 60m ", timeline::LABEL));
        lf.extend(timeline::segs(&cells, edge));
        lf.push(seg(" ", "text"));
    }
    let rf = facts(st, foot.saturating_sub(width(&lf)));
    let mut bot = vec![e("└─")];
    bot.extend(fit_ink(foot, lf, rf, '─', edge));
    bot.push(e("─┘"));
    d.lines.push(Line { x: x0, y: y0 + h as u16 - 1, segs: bot });
    let target = go(t.target());
    d.hits.insert(0, Hit { x: x0, y: y0, w: cell.w, h: cell.h, target, key: a.window_id.clone(), letter: a.letter, kind: HitKind::Tile, needs: t.mood.needs() });
    d.covers = covering(a);
    d
}
