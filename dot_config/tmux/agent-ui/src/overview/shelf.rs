//! The SHELF: the overview's last row, compact chips for all that is not
//! a card. Its sections, in order: `SHELLS`, `SPACES` (each space's ⌘N and
//! name: its home), and `PARKED 9`, a COUNT with no chip (un-parking from
//! here would be too easy by accident). `  │  ` between sections; chips that
//! do not fit end `+N` (they are still a letter away).

use super::card::{letter_seg, space_ink};
use super::model::Board;
use super::render::{Hit, HitKind};
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, seg, width, Seg, Target};
use crate::text::wez::clip;

/// One selectable thing on the shelf.
#[derive(Debug, Clone)]
pub struct Chip {
    pub segs: Vec<Seg>,
    /// What ⏎ does there, its key and letter.
    pub hit: (Target, String, Option<Letter>),
    pub covers: Vec<(String, String)>,
}

/// A labelled run of chips.
#[derive(Debug, Clone)]
pub struct Section {
    pub label: String,
    pub chips: Vec<Chip>,
    /// Who the section stands for besides its chips (PARKED's count).
    pub counted: Vec<(String, String)>,
}

/// The shelf's sections.
pub fn sections(b: &Board, vm: &crate::view::ViewModel) -> Vec<Section> {
    let mut out = Vec::new();
    if !b.shells.is_empty() {
        let chips = b
            .shells
            .iter()
            .map(|s| Chip {
                segs: vec![letter_seg(s, space_ink(crate::bands::space_of(vm, s))), seg(clip(&s.shell, 18), "green")],
                hit: (Target::Shell { win: s.window_id.clone(), session: s.session.clone() }, s.window_id.clone(), s.letter),
                covers: vec![(s.session.clone(), s.window_id.clone())],
            })
            .collect();
        out.push(Section { label: "SHELLS".into(), chips, counted: Vec::new() });
    }
    if !b.spaces.is_empty() {
        let chips = b
            .spaces
            .iter()
            .map(|s| {
                let ink = space_ink(Some(s));
                let mut segs = Vec::new();
                if let Some(n) = s.index {
                    segs.push(bold(format!("⌘{n} "), ink));
                }
                segs.push(seg(clip(&s.label(), 20), "text"));
                let target = match &s.pending {
                    Some(p) => Target::Pending(p.clone()),
                    None => Target::Session(s.name.clone()),
                };
                Chip { segs, hit: (target, format!("home:{}", s.name), None), covers: Vec::new() }
            })
            .collect();
        out.push(Section { label: "SPACES".into(), chips, counted: Vec::new() });
    }
    if !b.parked.is_empty() {
        let counted = b.parked.iter().map(|p| (p.agent.session.clone(), p.agent.window_id.clone())).collect();
        out.push(Section { label: format!("PARKED {}", b.parked.len()), chips: Vec::new(), counted });
    }
    out
}

/// One shelf row drawn: its segments (exactly the width), the chip hits
/// (x relative to the row), who it stands for.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub segs: Vec<Seg>,
    pub hits: Vec<Hit>,
    pub covers: Vec<(String, String)>,
}

/// Between two sections on a row.
const SEP: &str = "  │  ";

/// `secs` on one row of `w` at line `y` (`  │  ` between), each one's
/// chips while they fit, the rest counted `+N`; a chipless section (the
/// PARKED count) keeps its room, the chips before it give way.
pub fn draw(g: Vec<Section>, w: usize, y: u16) -> Row {
    let mut r = Row::default();
    let mut x = 0usize;
    let total: usize = g.iter().map(|s| s.chips.len()).sum();
    let mut placed = 0usize;
    let mut left: Vec<(String, String)> = Vec::new();
    let mut full = false;
    let lab_w = |si: usize, s: &Section| if si == 0 { 1 } else { SEP.chars().count() } + crate::text::wez::dwidth(&s.label);
    // The room the trailing chipless sections (PARKED) keep for themselves:
    // chips before them give way (`+N`), they stay on the row.
    let end = g.iter().rposition(|s| !s.chips.is_empty()).map_or(0, |i| i + 1);
    let trail: Vec<usize> = (0..=g.len()).map(|i| (i.max(end)..g.len()).map(|k| lab_w(k, &g[k])).sum()).collect();
    // `+N` where the chips stop, before any chipless section after them.
    let plus = |r: &mut Row, x: &mut usize, more: usize, keep: usize| {
        let t = format!("  +{more}");
        if more > 0 && *x + t.len() + keep <= w {
            *x += t.len();
            r.segs.push(seg(t, sl::LABEL));
        }
    };
    for (si, s) in g.into_iter().enumerate() {
        r.covers.extend(s.counted.iter().cloned());
        let keep = trail[si + 1];
        if full && !s.chips.is_empty() {
            left.extend(s.chips.into_iter().flat_map(|c| c.covers));
            continue;
        }
        let lead = if si == 0 { seg(" ", "text") } else { seg(SEP, "surface2") };
        let lab = vec![lead, bold(s.label.clone(), sl::LABEL)];
        // A label needs room for itself and one chip's worth of `+N`.
        if (x + width(&lab) + 4 + keep > w && !s.chips.is_empty()) || x + width(&lab) + keep > w {
            if !full {
                full = true;
                plus(&mut r, &mut x, total - placed, keep);
            }
            left.extend(s.chips.into_iter().flat_map(|c| c.covers));
            continue;
        }
        x += width(&lab);
        r.segs.extend(lab);
        for c in s.chips {
            let cw = width(&c.segs);
            // Room for this chip, and for `+N` after it unless it is the last.
            let rest = total - placed - 1;
            let need = 2 + cw + if rest > 0 { 2 + format!("+{rest}").len() } else { 0 };
            if full || x + need + keep > w {
                if !full {
                    full = true;
                    plus(&mut r, &mut x, total - placed, keep);
                }
                left.extend(c.covers);
                continue;
            }
            r.segs.push(seg("  ", "text"));
            x += 2;
            r.hits.push(Hit { x: x as u16, y, w: cw as u16, h: 1, target: c.hit.0, key: c.hit.1, letter: c.hit.2, kind: HitKind::Chip, needs: false });
            r.covers.extend(c.covers);
            r.segs.extend(c.segs);
            x += cw;
            placed += 1;
        }
    }
    r.covers.extend(left);
    r.segs = sl::fit(w, r.segs, vec![], None);
    r
}
