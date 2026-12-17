//! THE DESK BLOCK, full width ([`crate::bands::Band::Desk`]): the desk
//! tabs ([`crate::view::Agent::is_desk`]: one-off asks in `main`, cwd
//! `~/desk`), which are not work out, so they stand apart from it in both
//! views. In the inbox it comes after PINNED (and NEEDS YOU) and before the
//! INBOX header, outside WORKING and OPEN and their counts; in the by-space
//! view it is the first group under the AGENTS header, out of main's group
//! (and main's counts).
//!
//! ```text
//!  DESK                      ⌥W / new  3    the key that opens one, how many
//!  ▎  s  scooter under $800        ⠹  40%   ONE line each, whatever its state:
//!     f  in-unit laundry             12m    working, its glyph and % (`?%`
//!     j  why is laptop slow           3h    unreported); else its age
//! ```
//!
//! No space tag (they are all `main`'s), no second line, no diff badge. The
//! most disposable rows there are: short of rows DESK folds FIRST, before
//! OPEN loses a row or WORKING a card, into one `+N more · s Name, …` line
//! (the least worth a row first: idle before working, the oldest first);
//! the client's own tab never folds. An asking, failed or freshly done desk
//! tab is in NEEDS YOU (its place there, both views), never here too. A
//! pinned one is a pin.

use super::{agent_rows_with, bold, fold_indent, fold_line, own, section_header, seg, shade, space_ink, width, Cx, KidForm, Row, LABEL};
use crate::bands::Card;
use crate::model::Cat;
use crate::text::wez::dwidth;
use crate::view::{Agent, ViewModel};
use std::cmp::Reverse;

/// The key that opens a new desk tab (keys.tsv's `⌥W /`): DESK's hint.
pub const DESK_KEY: &str = "⌥W /";

/// DESK's cards that may FOLD, most worth a row first (the fold takes them
/// from the end): never the client's own (it keeps its lift) nor one being
/// parked, opened, ...; working ones
/// first (their % is the row's news), then by return, newest first; ties by
/// place.
pub(super) fn rank(cards: &[Card], cx: Cx) -> Vec<usize> {
    let mut v: Vec<usize> = (0..cards.len()).filter(|&i| !own(cards[i].agent, cx) && cards[i].agent.busy_at(cx.now).is_none()).collect();
    let idle = |a: &Agent| !a.in_flight && a.cat == Some(Cat::Idle);
    v.sort_by_key(|&i| {
        let a = cards[i].agent;
        (idle(a), a.since.is_none(), Reverse(a.since), i)
    });
    v
}

/// The cards folded when the first `keep` of `rank` stay rows: the rest,
/// two or more (one alone saves nothing), else none.
pub(super) fn folded(rank: &[usize], keep: usize) -> &[usize] {
    let f = &rank[keep.min(rank.len())..];
    if f.len() >= 2 {
        f
    } else {
        &[]
    }
}

/// The fewest of `rank` that ever stay rows (all of them fold, if two or
/// more can).
pub(super) fn least(rank: &[usize]) -> usize {
    if rank.len() >= 2 {
        0
    } else {
        rank.len()
    }
}

/// ` DESK`, and on the right the key that opens one as a herdr-style hint
/// (`⌥W /` bold blue, ` new` dim) where it fits, then how many (dim).
pub(super) fn header(w: usize, n: usize) -> Row {
    let count = seg(n.to_string(), LABEL);
    let hint = vec![bold(DESK_KEY, "blue"), seg(" new  ", LABEL), count.clone()];
    let right = if dwidth(" DESK") + width(&hint) + 4 <= w { hint } else { vec![count] };
    section_header(w, "DESK", right)
}

/// One desk tab as ONE row, `k`th in its block (the zebra): the one-line
/// card ([`agent_rows_with`], `terse`: a state word is its glyph, the %
/// cell its stat, an idle one its age), no diff badge; an open family on
/// its strip. A click goes to it as on any card.
pub(super) fn row(view: &ViewModel, cx: Cx, a: &Agent, k: usize) -> Vec<Row> {
    let mut quiet = a.clone();
    quiet.insight = None;
    let cx = Cx { kids: KidForm::Strip, ..cx };
    agent_rows_with(&quiet, cx, false, k, space_ink(view, a), None, None, true)
}

/// DESK's folded tail: `+N more · s Name, j Name…` ([`fold_line`], OPEN's
/// look), a tile in the zebra's `k`th shade, a click on a name going to it.
pub(super) fn fold(view: &ViewModel, cx: Cx, agents: &[&Agent], k: usize) -> Row {
    let lead = format!("{}+{} more · ", " ".repeat(fold_indent(cx)), agents.len());
    let mut row = fold_line(agents, cx, shade(k), &|a| space_ink(view, a), lead);
    // DESK folds working tabs too, so the line's own click opens the whole
    // menu, not its Idle tab (OPEN's fold, which holds only idle tabs).
    for t in row.targets.iter_mut() {
        if t.2 == super::Target::Menu(Some("idle")) {
            t.2 = super::Target::Menu(Some("all"));
        }
    }
    row
}

/// The whole block with the first `keep` of [`rank`] (and the client's own)
/// as rows, the rest folded ([`folded`]): its header, the rows in the
/// band's order, the fold line last. Empty without a desk tab.
pub(super) fn block(view: &ViewModel, cx: Cx, cards: &[Card], keep: usize) -> Vec<Row> {
    if cards.is_empty() {
        return Vec::new();
    }
    let ranked = rank(cards, cx);
    let gone = folded(&ranked, keep);
    let mut rows = vec![header(cx.w, cards.len())];
    let mut k = 0;
    for c in cards.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, c)| c) {
        rows.extend(row(view, cx, c.agent, k));
        k += 1;
    }
    if !gone.is_empty() {
        let agents: Vec<&Agent> = (0..cards.len()).filter(|i| gone.contains(i)).map(|i| cards[i].agent).collect();
        rows.push(fold(view, cx, &agents, k));
    }
    rows
}
