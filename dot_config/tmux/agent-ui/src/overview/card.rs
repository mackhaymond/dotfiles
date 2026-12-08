//! One agent of the overview: a CARD of two rows on one ground (the
//! sidebar's look, herdr's two-row agent), plus one row per child that is
//! working or asking, on the same ground.
//!
//! ```text
//! ▎ w  ✳✳✳ Agent collaboration         config-tmux        ~1h ▰▰▰▱▱▱▱▱▱▱  34%
//!          12 bugs confirmed, dispatching 2 fixers          ↳ 3 of 6 working · 9m
//!          ↳ ◐ Fix done-flash   editing hooks.rs                ~5m       40%
//! ```
//!
//! Row 1: the letter (what selects it), the harness logo (AgentMarks), the
//! title; on the right its space, then its STAT, a column that lines up
//! down the list: working, the ETR, a ten-cell bar and the % ([`stat`]);
//! otherwise its state in a word. Row 2 ([`detail`]): what it is doing now,
//! ONE dim line cut with `…`, never wrapped; its children summed up and the
//! time in its state on the right. Kid rows ([`kid_row`]): its children
//! that work or ask, each its task, its own words and its own ETR and %.
//!
//! Never anything from a pane: the words are the agent's own report (its
//! `@agent_progress` label), its activity blurb, its transcript's last step
//! or the first sentence of its reply.

use super::model::{Mood, Tile};
use crate::insight::AgentText;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::sidebar::layout::{self as sl, bold, fit, seg, width, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::tmux_colour;
use crate::text::wez::{clip, dwidth};
use crate::view::{Agent, Space};

/// A card's ground (the zebra's two shades), and the selected card's.
pub const CARD_BG: Hue = "tile";
pub const CARD_BG_ALT: Hue = "tile_lo";
pub const LIFT_BG: Hue = sl::MINE_BG;
/// Row 2, the space, the ages.
const DIM: Hue = "overlay2";
/// Narrower than this: the one-cell logo instead of the 3-cell one.
const WIDE_LOGO: usize = 50;
/// At least this wide: the bar in the stat column.
pub const BAR_MIN: usize = 80;
/// At least this wide: the space on row 1.
const SPACE_MIN: usize = 60;
/// The bar's cells.
pub const BAR: usize = 10;
/// The ETR's cells, right-aligned (`~12m`, `+1h`).
const ETR_W: usize = 5;
/// Most kid rows under a card; past it one `+N more` row.
pub const KID_ROWS: usize = 3;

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
fn one_line(s: &str) -> String {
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
fn doing(a: &Agent, text: Option<&AgentText>) -> String {
    label(a)
        .or_else(|| a.blurb.as_deref().map(one_line).filter(|s| !s.is_empty()))
        .or_else(|| text.and_then(|x| x.last_step.as_deref()).map(one_line).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| one_line(&a.detail))
}

/// Row 2's words by state: working, what it is doing ([`doing`]); asking,
/// the question; failed, the reason; done, the opening sentence of the
/// turn's final message (else its detail). Else what the sidebar's card
/// says. Never empty: a dim placeholder.
pub fn detail(t: &Tile, text: Option<&AgentText>, now: f64) -> Seg {
    let a = t.agent;
    let reason = || one_line(&t.need.map(|n| n.reason.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| a.detail.clone()));
    let s = match t.mood {
        Mood::Working => doing(a, text),
        Mood::Asking => Some(reason()).filter(|s| !s.is_empty()).unwrap_or_else(|| "waiting on you".into()),
        Mood::Failed => Some(reason()).filter(|s| !s.is_empty()).unwrap_or_else(|| "failed".into()),
        Mood::Done | Mood::Idle => text.and_then(|x| x.final_text.as_deref()).and_then(opening).map(|s| one_line(&s)).unwrap_or_else(|| one_line(&crate::text::plain(&a.detail))),
    };
    let s = if s.is_empty() {
        match sl::says(a, now) {
            Says::Now(s) | Says::Said(s) => one_line(&s),
            Says::Prompt(s) => format!("> {}", one_line(&s)),
            Says::Nothing => String::new(),
        }
    } else {
        s
    };
    if s.is_empty() {
        seg(if t.mood == Mood::Working { "no activity yet" } else { "nothing said yet" }, sl::PLACEHOLDER)
    } else {
        seg(s, if t.mood.needs() { "sub" } else { DIM })
    }
}

/// The stat column's width at card width `w` (0: none).
pub fn stat_w(w: usize) -> usize {
    if w >= BAR_MIN {
        ETR_W + 1 + BAR + 1 + 4
    } else if w >= 36 {
        ETR_W + 1 + 4
    } else {
        4
    }
}

/// The ten-cell bar of `pct` in `hue` (an unknown % an empty, dim one).
fn bar(pct: Option<u8>, hue: Hue) -> Vec<Seg> {
    let n = pct.map_or(0, |p| (usize::from(p.min(100)) * BAR + 50) / 100);
    vec![seg("▰".repeat(n), hue), seg("▱".repeat(BAR - n), "surface2")]
}

/// A working agent's stat, `sw` cells ([`stat_w`]): its ETR (right-aligned
/// in five cells, blank without one), the bar (wide cards; `with_bar`
/// false leaves its cells blank, a kid row's), the 4-cell %. The sidebar's
/// inks ([`sl::pct_ink`], [`sl::etr_hue`]). None: no % to show.
pub fn stat(a: &Agent, now: f64, sw: usize, with_bar: bool) -> Option<Vec<Seg>> {
    let c = a.progress_cell(now)?;
    let (hue, b) = sl::pct_ink(c, DIM);
    let mut v = Vec::new();
    if sw > 4 {
        let e = a.etr(now).map(|e| (format!("{:>ETR_W$}", e.text()), sl::etr_hue(c, e, DIM))).unwrap_or_else(|| (" ".repeat(ETR_W), DIM));
        v.push(seg(e.0, e.1));
        v.push(seg(" ", DIM));
        if sw >= stat_w(BAR_MIN) {
            if with_bar {
                v.extend(bar(c.pct(), hue));
            } else {
                v.push(seg(" ".repeat(BAR), DIM));
            }
            v.push(seg(" ", DIM));
        }
    }
    let p = c.text();
    v.push(if b { bold(p, hue) } else { seg(p, hue) });
    Some(v)
}

/// A non-working state in a word, right-aligned in the stat column.
fn word(t: &Tile, sw: usize) -> Seg {
    let (w, hue) = match t.mood {
        Mood::Asking if t.target().prompt_up => ("permission", "yellow"),
        Mood::Asking => ("needs you", "yellow"),
        Mood::Failed => ("failed", "red"),
        Mood::Done => ("done", "green"),
        Mood::Working => ("working", "blue"),
        Mood::Idle => ("idle", DIM),
    };
    bold(format!("{w:>sw$}"), hue)
}

/// The harness logo in its brand colour: the 3-cell AgentMarks ligature
/// (one segment, as the sidebar draws it) when `wide`, else the glyph.
fn logo(a: &Agent, wide: bool) -> Seg {
    let text = if wide { a.harness.mark() } else { a.harness.glyph().to_string() };
    seg(text, a.harness.hue())
}

/// Every segment without a ground of its own on `bg`.
fn ground(segs: Vec<Seg>, bg: Hue) -> Vec<Seg> {
    segs.into_iter().map(|s| Seg { bg: Some(s.bg.unwrap_or(Ink::Pal(bg))), ..s }).collect()
}

/// The children that get a row: working (paused too) or asking/failed.
pub fn busy_kids(a: &Agent) -> Vec<&Agent> {
    a.family().into_iter().filter(|k| matches!(k.cat, Some(Cat::Working | Cat::Paused | Cat::NeedsInput | Cat::Failed))).collect()
}

/// The kids summed up: `↳ 3 of 6 working`, `↳ 1 needs you`, `↳ 6`; `short`
/// (a narrow card): `↳ 3/6`.
fn kids_sum(a: &Agent, short: bool) -> Option<String> {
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

/// The columns left of the words: the edge, the letter, the logo.
pub fn indent(w: usize) -> usize {
    1 + 3 + if w >= WIDE_LOGO { 4 } else { 2 }
}

/// A kid's row under its card, `w` wide: `↳`, its state glyph, its task,
/// its own words; its stat (or its state's word) on the right.
pub fn kid_row(k: &Agent, w: usize, now: f64, text: Option<&AgentText>) -> Vec<Seg> {
    let sw = stat_w(w);
    let asking = matches!(k.cat, Some(Cat::NeedsInput | Cat::Failed));
    let right = if asking {
        let (wd, hue) = if k.cat == Some(Cat::Failed) { ("failed", "red") } else { ("needs you", "yellow") };
        vec![seg(" ", DIM), bold(format!("{wd:>sw$}"), hue)]
    } else {
        let mut r = vec![seg(" ", DIM)];
        r.extend(stat(k, now, sw, false).unwrap_or_else(|| vec![seg(" ".repeat(sw), DIM)]));
        r
    };
    let mut left = vec![seg(" ".repeat(indent(w)), "text"), seg("↳ ", DIM), seg(format!("{} ", k.glyph), k.color.unwrap_or(DIM)), seg(k.kid_title().to_string(), "text")];
    let words = if asking { one_line(&k.detail) } else { doing(k, text) };
    if !words.is_empty() && w >= SPACE_MIN {
        left.push(seg(format!("  {words}"), if asking { "sub" } else { DIM }));
    }
    fit(w, left, right, None)
}

/// A card's rows: two, then its kid rows. `zebra` picks its shade, `sel`
/// lifts it with an edge in its state's colour. `texts` finds what each
/// agent said (by window id).
pub fn draw<'t>(t: &Tile, texts: impl Fn(&str) -> Option<&'t AgentText>, w: usize, sel: bool, zebra: bool, now: f64) -> Vec<Vec<Seg>> {
    let a = t.agent;
    let bg = if sel { LIFT_BG } else if zebra { CARD_BG_ALT } else { CARD_BG };
    let edge = || if sel { bold("▎", t.mood.hue()) } else { seg(" ", "text") };
    let inner = w.saturating_sub(2);
    let sw = stat_w(inner);
    // Row 1: letter, logo, title; space, stat.
    let mut left = vec![seg(" ", "text")];
    left.push(match a.letter {
        Some(l) => bold(format!("{:<2} ", letter_text(l)), space_ink(t.space)),
        None => seg("·  ", sl::PLACEHOLDER),
    });
    left.extend([logo(a, inner >= WIDE_LOGO), seg(" ", "text")]);
    // (The 3-cell logo sits in four cells, the glyph in two.)
    if inner >= WIDE_LOGO {
        left.push(seg(" ".repeat(4usize.saturating_sub(1 + dwidth(&a.harness.mark()))), "text"));
    }
    left.push(bold(a.title.clone(), "text"));
    let mut right: Vec<Seg> = Vec::new();
    let space = t.space.map(|s| s.label()).unwrap_or_default();
    if inner >= SPACE_MIN && !space.is_empty() {
        // (The title first: the space takes what it leaves, cut, or goes.)
        let room = inner.saturating_sub(width(&left) + 2 + sw + 2).min(18);
        if room >= dwidth(&space).min(6) {
            right.push(seg(format!("{}  ", clip(&space, room)), DIM));
        }
    }
    match (t.mood, stat(a, now, sw, true)) {
        (Mood::Working, Some(s)) => right.extend(s),
        (Mood::Working, None) => right.push(seg(" ".repeat(sw), DIM)),
        _ => right.push(word(t, sw)),
    }
    let mut r1 = vec![edge()];
    r1.extend(fit(inner, left, right, None));
    r1.push(seg(" ", "text"));
    // Row 2: what it is doing; its kids, its age.
    let mut right = Vec::new();
    let ag = crate::text::ago(a.since, now);
    let tail = match (kids_sum(a, inner < SPACE_MIN), ag.is_empty()) {
        (Some(k), false) => format!("{k} · {ag}"),
        (Some(k), true) => k,
        (None, false) => ag,
        (None, true) => String::new(),
    };
    if !tail.is_empty() {
        right.push(seg(format!("  {tail}"), DIM));
    }
    let left = vec![seg(" ".repeat(indent(inner)), "text"), detail(t, texts(&t.target().window_id).or_else(|| texts(&a.window_id)), now)];
    let mut r2 = vec![edge()];
    r2.extend(fit(inner, left, right, None));
    r2.push(seg(" ", "text"));
    let mut rows = vec![ground(r1, bg), ground(r2, bg)];
    // The kid rows.
    let kids = busy_kids(a);
    for k in kids.iter().take(KID_ROWS) {
        let mut r = vec![edge()];
        r.extend(kid_row(k, inner, now, texts(&k.window_id)));
        r.push(seg(" ", "text"));
        rows.push(ground(r, bg));
    }
    if kids.len() > KID_ROWS {
        let mut r = vec![edge()];
        r.extend(fit(inner, vec![seg(" ".repeat(indent(inner)), "text"), seg(format!("↳ +{} more", kids.len() - KID_ROWS), sl::LABEL)], vec![], None));
        r.push(seg(" ", "text"));
        rows.push(ground(r, bg));
    }
    rows
}
