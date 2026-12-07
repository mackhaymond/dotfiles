//! One card of the board: two rows on one ground, as the sidebar draws its
//! agent cards (square, a bright title, a dim detail).
//!
//! ```text
//! ▎ ◆   y  Agent collaboration                          config-tmux
//! ▎ ~12m 40% running the overview tests                     ↳3 25m
//! ```
//!
//! Row 1: the harness logo (AgentMarks), the letter (a pinned agent's too:
//! the letter is what selects), the title; the space on the right. Row 2 ([`detail`]):
//! ONE dim line, cut with `…`, never wrapped; the kids (`↳3`) and the time
//! in its state on the right. The selected card is lifted and gets an edge
//! in its state's colour.

use super::model::{Mood, Tile};
use super::render::Line;
use crate::insight::AgentText;
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, fit, seg, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::tmux_colour;
use crate::view::{Agent, Space};

/// A card's ground, and the selected card's (lifted well off it).
pub const CARD_BG: Hue = "tile";
pub const LIFT_BG: Hue = sl::MINE_BG;
/// Row 2, and the space.
const DIM: Hue = "overlay2";
/// Narrower than this: the one-cell logo instead of the 3-cell one.
const WIDE_LOGO: usize = 24;
/// Row 2 keeps this many cells for its words before a working card's ETR
/// is drawn: the ETR goes first, whole.
const ETR_TEXT_ROOM: usize = 8;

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

/// Row 2's text: working, `NN% ` (its ETR before it, `~12m NN% `, while the
/// words keep [`ETR_TEXT_ROOM`] of the `room` cells) and the progress label
/// (else the last step, else its run detail); asking, the question; failed,
/// the reason; done or idle, the opening sentence of the turn's final
/// message (else its detail). Else what the sidebar's card says.
pub fn detail(t: &Tile, text: Option<&AgentText>, now: f64, room: usize) -> Vec<Seg> {
    let a = t.agent;
    let reason = || one_line(&t.need.map(|n| n.reason.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| a.detail.clone()));
    let mut v = Vec::new();
    let s = match t.mood {
        Mood::Working => {
            if let Some(c) = a.progress_cell(now) {
                let (hue, b) = sl::pct_ink(c, DIM);
                let p = c.text().trim().to_string();
                // Its ETR right before the number (`~12m 80%`,
                // [`sl::etr_hue`]): the first thing to go.
                if let Some(e) = a.etr(now) {
                    let x = e.text();
                    if crate::text::wez::dwidth(&x) + 1 + crate::text::wez::dwidth(&p) + 1 + ETR_TEXT_ROOM <= room {
                        v.extend([seg(x, sl::etr_hue(c, e, DIM)), seg(" ", DIM)]);
                    }
                }
                v.push(if b { bold(p, hue) } else { seg(p, hue) });
                v.push(seg(" ", DIM));
            }
            label(a).or_else(|| text.and_then(|x| x.last_step.as_deref()).map(one_line)).unwrap_or_else(|| one_line(&a.detail))
        }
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
        let none = if t.mood == Mood::Working { "no activity yet" } else { "nothing said yet" };
        v.push(seg(none, sl::PLACEHOLDER));
    } else {
        v.push(seg(s, if t.mood.needs() { "sub" } else { DIM }));
    }
    v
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

/// Card `t` at (x, y), `w` wide: its two rows. `sel`: lifted, its edge in
/// its state's colour.
pub fn draw(t: &Tile, text: Option<&AgentText>, x: u16, y: u16, w: usize, sel: bool, now: f64) -> [Line; 2] {
    let a = t.agent;
    let bg = if sel { LIFT_BG } else { CARD_BG };
    let edge = || if sel { bold("▎", t.mood.hue()) } else { seg(" ", "text") };
    let inner = w.saturating_sub(2);
    // Row 1.
    let mut left = vec![seg(" ", "text"), logo(a, w >= WIDE_LOGO), seg(" ", "text")];
    // The letter, a pinned agent's too (what selects it here).
    left.push(letter_seg(a, space_ink(t.space)));
    left.push(bold(a.title.clone(), "text"));
    // (The title first: the space takes what it leaves, cut, or goes.)
    let space = t.space.map(|s| s.label()).unwrap_or_default();
    let keep = crate::text::wez::dwidth(&space).min(inner.saturating_sub(sl::width(&left) + 1));
    let right = if space.is_empty() || keep < crate::text::wez::dwidth(&space).min(6) { Vec::new() } else { vec![seg(format!(" {}", crate::text::wez::clip(&space, keep)), DIM)] };
    let mut r1 = vec![edge()];
    r1.extend(fit(inner, left, right, None));
    r1.push(seg(" ", "text"));
    // Row 2.
    let mut right = Vec::new();
    if !a.nested.is_empty() {
        right.push(seg(format!(" ↳{}", a.nested.len()), DIM));
    }
    let ag = crate::text::ago(a.since, now);
    if !ag.is_empty() {
        right.push(seg(format!(" {ag}"), DIM));
    }
    let mut left = vec![seg(" ", "text")];
    left.extend(detail(t, text, now, inner.saturating_sub(1 + sl::width(&right))));
    let mut r2 = vec![edge()];
    r2.extend(fit(inner, left, right, None));
    r2.push(seg(" ", "text"));
    [Line { x, y, segs: ground(r1, bg) }, Line { x, y: y + 1, segs: ground(r2, bg) }]
}
