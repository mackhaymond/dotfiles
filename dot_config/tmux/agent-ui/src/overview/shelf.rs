//! The SHELF: the bottom rows of the overview, compact chips for all that
//! is not a tile. Its sections, in order: `PINNED` (the idle pins: `⌥W 1
//! d CCI Hartree · 1h`), the tiles that did not fit (`+3 working: y x z`,
//! needs-you never among them while the wall has any room), `IDLE` (older
//! idle agents, most recent first; overflowed idle tiles lead), `SHELLS`,
//! `SPACES` (each space's ⌘N and name: its home), and `PARKED 9`, a COUNT
//! with no chip (un-parking from here would be too easy by accident).
//! Sections share a row while they fit (`  │  ` between), so the shelf
//! takes as few rows as it can and gives the rest to the wall; past
//! [`MAX_ROWS`] the two narrowest neighbouring rows merge. A row that does
//! not hold all its chips ends `+N` (they are still a letter away).

use super::model::{Mood, Tile, Wall};
use super::render::{Hit, HitKind};
use super::tile::{covering, go, letter_seg, space_ink};
use crate::menu::letters::Letter;
use crate::sidebar::layout::{self as sl, bold, seg, width, Seg, Target};
use crate::text::wez::clip;
use crate::view::{Agent, Space};

/// The most rows the shelf takes.
pub const MAX_ROWS: usize = 4;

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

impl Section {
    fn natural(&self) -> usize {
        crate::text::wez::dwidth(&self.label) + self.chips.iter().map(|c| width(&c.segs) + 2).sum::<usize>()
    }
}

fn age(a: &Agent, now: f64) -> String {
    crate::text::ago(a.since, now)
}

fn agent_chip(a: &Agent, sp: Option<&Space>, now: f64, pin: bool, title: usize) -> Chip {
    let mut segs = Vec::new();
    if pin {
        if let Some(k) = a.pin_key {
            segs.push(seg(format!("⌥W {k} "), "overlay2"));
        }
    }
    segs.push(letter_seg(a, space_ink(sp)));
    segs.push(seg(clip(&a.title, title), "text"));
    if !a.nested.is_empty() {
        segs.push(seg(format!(" ↳{}", a.nested.len()), "overlay2"));
    }
    let ag = age(a, now);
    if !ag.is_empty() {
        segs.push(seg(format!(" {ag}"), "overlay2"));
    }
    Chip { segs, hit: (go(a), a.window_id.clone(), a.letter), covers: covering(a) }
}

/// The shelf's sections: the overflowed tiles (`over`, grouped by mood in
/// the wall's order), then the rest of `w`.
pub fn sections(w: &Wall, over: &[&Tile], vm: &crate::view::ViewModel, now: f64) -> Vec<Section> {
    let mut out = Vec::new();
    let sp = |a: &Agent| crate::bands::space_of(vm, a);
    if !w.pinned.is_empty() {
        out.push(Section { label: "PINNED".into(), chips: w.pinned.iter().map(|a| agent_chip(a, sp(a), now, true, 24)).collect(), counted: Vec::new() });
    }
    // (Overflowed idle tiles lead IDLE: they are its most recent.)
    for m in [Mood::Asking, Mood::Failed, Mood::Done, Mood::Working] {
        let ts: Vec<&&Tile> = over.iter().filter(|t| t.mood == m).collect();
        if ts.is_empty() {
            continue;
        }
        let chips = ts
            .iter()
            .map(|t| {
                let a = t.agent;
                let mut segs = vec![letter_seg(a, space_ink(t.space)), seg(clip(&a.title, 18), "text")];
                if !a.nested.is_empty() {
                    segs.push(seg(format!(" ↳{}", a.nested.len()), "overlay2"));
                }
                Chip { segs, hit: (go(t.target()), a.window_id.clone(), a.letter), covers: covering(a) }
            })
            .collect();
        out.push(Section { label: format!("+{} {}:", ts.len(), m.word()), chips, counted: Vec::new() });
    }
    let idle: Vec<Chip> = over
        .iter()
        .filter(|t| t.mood == Mood::Idle)
        .map(|t| agent_chip(t.agent, t.space, now, t.agent.is_pinned(), 20))
        .chain(w.idle.iter().map(|a| agent_chip(a, sp(a), now, false, 20)))
        .collect();
    if !idle.is_empty() {
        out.push(Section { label: "IDLE".into(), chips: idle, counted: Vec::new() });
    }
    if !w.shells.is_empty() {
        let chips = w
            .shells
            .iter()
            .map(|s| Chip {
                segs: vec![letter_seg(s, space_ink(sp(s))), seg(clip(&s.shell, 18), "green")],
                hit: (Target::Shell { win: s.window_id.clone(), session: s.session.clone() }, s.window_id.clone(), s.letter),
                covers: vec![(s.session.clone(), s.window_id.clone())],
            })
            .collect();
        out.push(Section { label: "SHELLS".into(), chips, counted: Vec::new() });
    }
    if !w.spaces.is_empty() {
        let chips = w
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
    if !w.parked.is_empty() {
        let counted = w.parked.iter().map(|p| (p.agent.session.clone(), p.agent.window_id.clone())).collect();
        out.push(Section { label: format!("PARKED {}", w.parked.len()), chips: Vec::new(), counted });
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

/// How many sections go on each row: in order, as many on a row as fit
/// `w` whole (a section wider than a row has one to itself). A chipless
/// section (PARKED's count) joins the row before it whenever that row's
/// labels and a chip's worth of `+N` leave it room: its chips give way.
fn pack(secs: &[Section], w: usize) -> Vec<usize> {
    let sep = SEP.chars().count();
    let mut rows: Vec<usize> = Vec::new();
    let (mut used, mut floor) = (0, 0);
    for s in secs {
        let n = s.natural();
        // The least this section takes on a row: its label, `  +N`.
        let least = crate::text::wez::dwidth(&s.label) + if s.chips.is_empty() { 0 } else { 6 };
        match rows.last_mut() {
            Some(k) if used + sep + n <= w || (s.chips.is_empty() && floor + sep + n <= w) => {
                *k += 1;
                used += sep + n;
                floor += sep + least;
            }
            _ => {
                rows.push(1);
                used = 1 + n;
                floor = 1 + least;
            }
        }
    }
    rows
}

/// The rows the shelf wants at `w` (sections packed), 1..=`max`.
pub fn rows_for(secs: &[Section], w: usize, max: usize) -> usize {
    pack(secs, w).len().clamp(1, max.max(1))
}

/// `secs` into `rows` rows of `w` at line `y`: packed as many to a row as
/// fit (`  │  ` between), then neighbouring rows merged (the narrowest pair
/// first) down to `rows`; each row's chips while they fit, the rest
/// counted `+N`.
pub fn draw(secs: Vec<Section>, w: usize, rows: usize, y: u16) -> Vec<Row> {
    let counts = pack(&secs, w);
    let mut it = secs.into_iter();
    let mut groups: Vec<Vec<Section>> = counts.iter().map(|&k| it.by_ref().take(k).collect()).collect();
    while groups.len() > rows.max(1) {
        let size = |g: &Vec<Section>| g.iter().map(Section::natural).sum::<usize>();
        let i = (0..groups.len() - 1).min_by_key(|&i| size(&groups[i]) + size(&groups[i + 1])).unwrap_or(0);
        let next = groups.remove(i + 1);
        groups[i].extend(next);
    }
    groups.into_iter().enumerate().map(|(k, g)| row(g, w, y + k as u16)).collect()
}

fn row(g: Vec<Section>, w: usize, y: u16) -> Row {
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
