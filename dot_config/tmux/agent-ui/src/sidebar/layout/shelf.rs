//! THE SHELF: the inbox view's dock (`@sidebar_view` `inbox`, full width).
//! Spaces are secondary in the lifecycle view, so its dock lists none (no
//! space rows, no chips, no ⌘N map: the by-space view, ⌥V, keeps them).
//! It answers instead what no other surface shows: who may be let go, what
//! comes back and when, what sits on the shelf, and what was let go last.
//! One raised panel (the dock's `tile_lo`, its `▄` / `▀` caps), bottom
//! anchored; top to bottom, each block gone when it has nothing:
//!
//! ```text
//!  SETTLE 2                   agents that SAID they are safe to settle
//!   a  Roth IRA research   → park       (oldest idle first, at most 3,
//!   k  Weekly Bus Factor   → settle      `+K more` on the header)
//!  NEXT    Westwood apt · tmrw 9:00  +2 the soonest snoozed tab, +the rest
//!   ◆  master        › Reading 3 tabs   the master's row ([`super::master`])
//!  PARKED  5  Roth IRA 1d · Westwood 55d  newest, oldest (no snoozed ones)
//!  CLOSED  Using rmprint · 2h  ⌃S ? keys  ⌘Z's last close; THE CORNER
//! ```
//!
//! The last line shown carries THE CORNER ([`super::corner_row`]): a
//! message, the watcher's warning, else the `⌃S ? keys` hint, as PARKED did
//! (a quiet day: that line alone, empty but for the hint).
//!
//! Where it comes from (nothing derived here, no fork, no file per tick):
//! SETTLE [`Agent::settles`] (`@agent_settle` in the one snapshot, gated by
//! the status library's `safe_to_close`; the tab indicator's Stop publishes
//! it from the agent's final reply); NEXT [`ViewModel::snoozed`]; PARKED
//! [`ViewModel::parked`] without the snoozed; CLOSED [`ViewModel::closed`]
//! (closed-tabs.sh's history, read with the stash's entries only when the
//! file changed). Kept tabs due for their ask have no line: the inbox body
//! already asks "still need this?" on their rows.
//!
//! Clicks: a SETTLE row (or its letter on a cut header) goes to the agent
//! (the agent row's [`Target::Go`]); NEXT and PARKED open the stash picker
//! ([`Target::Stash`]); CLOSED opens ⌘Z's backlog picker
//! ([`Target::Restore`]).
//!
//! THE LADDER, richest first, the first that fits the rows the body left:
//! the caps go first, then SETTLE's rows one by one (the header says `+K`,
//! and with none left its letters), then CLOSED, PARKED and NEXT whole; the
//! gap above the dock last of all. Always at least one line. (The master's
//! row is no part of the ladder: the frame holds it back and places it where
//! [`lines`] says, right above PARKED and CLOSED.)

use super::{
    bold, corner_row, dim, inner, module, name_ink, pad_row, short_title, space_ink, tile_row, width, Cx, Dock, Ink, Row, Seg, Target,
    KEYS_GAP, KEYS_HINTS, LABEL, PAD_BOTTOM, PAD_TOP, PANEL,
};
use super::seg;
use crate::text::wez::{clip, dwidth};
use crate::view::{Agent, Parked, SettleRec, ViewModel};

/// The most SETTLE rows the shelf lists; the rest are `+K more`.
pub const SETTLE_ROWS: usize = 3;

/// The cells a block's label column takes (` PARKED `), so every block's
/// words start in one column.
const LABEL_W: usize = 9;

/// The fewest cells a title is cut to before it goes altogether.
const TITLE_MIN: usize = 4;

/// A title keeps at least this many cells beside a recommendation (a third
/// of the line on a narrow one), or the recommendation shortens, then goes.
const SETTLE_TITLE_MIN: usize = 14;

/// One shelf line before the corner: its left side, its own right side,
/// the clickable spans of the left (inner-relative cells) and the line's
/// target.
#[derive(Debug, Clone, Default)]
struct Line {
    left: Vec<Seg>,
    own: Vec<Seg>,
    spans: Vec<(usize, usize, Target)>,
    target: Option<Target>,
}

impl Line {
    /// The line as a dock row (no corner).
    fn row(&self, w: usize) -> Row {
        let mut own = self.own.clone();
        if !own.is_empty() {
            own.push(seg(" ", "text"));
        }
        let mut row = tile_row(w, Ink::Pal(PANEL), self.left.clone(), own);
        let m = super::margin(w);
        for (a, b, t) in &self.spans {
            row.targets.push(((a + m) as u16, (b + m).min(w - m) as u16, t.clone()));
        }
        match &self.target {
            Some(t) => row.click(w, t.clone()),
            None => row,
        }
    }

    /// The line as the dock's last row, holding THE CORNER.
    fn corner(self, view: &ViewModel, w: usize, msg: Option<&str>) -> Row {
        corner_row(view, w, self.left, self.spans, self.own, self.target, msg)
    }
}

/// A block's label, padded to [`LABEL_W`].
fn label(text: &str) -> Seg {
    let t = format!(" {text}");
    let pad = LABEL_W.saturating_sub(dwidth(&t)).max(1);
    bold(format!("{t}{}", " ".repeat(pad)), LABEL)
}

/// What the shelf holds this frame.
struct Shelf<'a> {
    /// SETTLE, oldest idle first.
    settle: Vec<(&'a Agent, SettleRec)>,
    /// NEXT: the snoozed tabs, the one shown first.
    next: Vec<&'a Parked>,
    /// PARKED: the parked tabs that are not snoozed.
    parked: Vec<&'a Parked>,
}

impl<'a> Shelf<'a> {
    fn of(view: &'a ViewModel, cx: Cx) -> Shelf<'a> {
        let mut settle: Vec<(&Agent, SettleRec)> =
            view.agents().chain(&view.desk).filter_map(|a| a.settles(cx.now).map(|r| (a, r))).collect();
        settle.sort_by(|(a, _), (b, _)| a.since.unwrap_or(i64::MAX).cmp(&b.since.unwrap_or(i64::MAX)).then_with(|| a.window_id.cmp(&b.window_id)));
        // (One window linked into two spaces: listed once.)
        let mut seen = std::collections::HashSet::new();
        settle.retain(|(a, _)| seen.insert(a.window_id.clone()));
        // The soonest wake still ahead first (one overdue, which snooze.sh
        // gave up on, would say `now` for good), the rest after it.
        let ahead = cx.now.floor() as i64;
        let mut next: Vec<&Parked> = view.snoozed().collect();
        next.sort_by_key(|p| (p.wake_at.is_none_or(|t| t <= ahead), p.wake_at));
        let parked = view.parked.iter().filter(|p| p.wake_at.is_none()).collect();
        Shelf { settle, next, parked }
    }
}

/// A rung of [`THE LADDER`](self): how many SETTLE rows, how many blocks
/// dropped from the bottom (CLOSED, PARKED, NEXT, in that order).
#[derive(Debug, Clone, Copy)]
struct Level {
    settle_rows: usize,
    dropped: usize,
}

/// The shelf in `room` rows (at least 1): the richest form that fits.
pub(super) fn bottom(view: &ViewModel, cx: Cx, room: usize, msg: Option<&str>) -> Dock {
    let sh = Shelf::of(view, cx);
    let most = sh.settle.len().min(SETTLE_ROWS);
    let mut levels: Vec<Level> = (0..=most).rev().map(|k| Level { settle_rows: k, dropped: 0 }).collect();
    levels.extend((1..=DROP_ORDER.len()).map(|d| Level { settle_rows: 0, dropped: d }));
    let mut forms: Vec<(bool, bool, Level)> = vec![(true, true, levels[0])];
    forms.extend(levels.iter().map(|&l| (true, false, l)));
    let last = *levels.last().unwrap_or(&Level { settle_rows: 0, dropped: DROP_ORDER.len() });
    forms.push((false, false, last));
    let make = |gap: bool, caps: bool, lvl: Level| -> Dock {
        let (mut lines, before) = lines(view, &sh, cx, lvl, msg.is_none());
        let end = lines.pop().unwrap_or_default().corner(view, cx.w, msg);
        let mut head = if gap { vec![Row::blank(cx.w)] } else { Vec::new() };
        let mut tail = vec![end];
        if caps {
            head.push(pad_row(cx.w, Ink::Pal(PANEL), PAD_TOP));
            tail.push(pad_row(cx.w, Ink::Pal(PANEL), PAD_BOTTOM));
        }
        let master = head.len() + before;
        head.extend(lines.iter().map(|l| l.row(cx.w)));
        Dock { head, spaces: 0, master, tail }
    };
    for &(gap, caps, lvl) in &forms {
        let d = make(gap, caps, lvl);
        if d.len() <= room {
            return d;
        }
    }
    make(false, false, last)
}

/// The shelf as ONE line (a frame with no room for sections): its most
/// telling block, holding THE CORNER.
pub(super) fn line(view: &ViewModel, cx: Cx, msg: Option<&str>) -> Row {
    let sh = Shelf::of(view, cx);
    let (mut ls, _) = lines(view, &sh, cx, Level { settle_rows: 0, dropped: DROP_ORDER.len() }, msg.is_none());
    ls.pop().unwrap_or_default().corner(view, cx.w, msg)
}

/// The cells the keys hint is kept beside the last line's words: its whole
/// form (`⌃S ? keys`, as on PARKED's line in the by-space view) at the live
/// width and up, its middle one (`? keys`) on a narrower line, else `?`.
fn hint_room(w: usize) -> usize {
    let iw = inner(w);
    let (k, l) = if iw >= 36 {
        KEYS_HINTS[0]
    } else if iw >= 26 {
        KEYS_HINTS[1]
    } else {
        KEYS_HINTS[2]
    };
    KEYS_GAP + dwidth(k) + dwidth(l) + 1
}

/// The shelf's lines at `lvl`, top to bottom, and which of them the master's
/// row goes right above: PARKED, else CLOSED, else the last line (which holds
/// THE CORNER); SETTLE's header when nothing is under SETTLE (never between
/// its header and its rows). At least one line (a quiet day's empty one). The
/// last one's words leave the keys hint its cells (`hint`: no message or
/// warning takes the corner).
fn lines(view: &ViewModel, sh: &Shelf, cx: Cx, lvl: Level, hint: bool) -> (Vec<Line>, usize) {
    let w = cx.w;
    let mut out: Vec<Line> = Vec::new();
    // The blocks under SETTLE in their order; CLOSED, PARKED, NEXT go
    // first, in that order (`dropped` counts places in that order, whether
    // or not the block has anything).
    let gone = &DROP_ORDER[..lvl.dropped.min(DROP_ORDER.len())];
    let mut blocks: Vec<Block> = [Block::Next, Block::Parked, Block::Closed]
        .into_iter()
        .filter(|b| b.present(view, sh) && !gone.contains(b))
        .collect();
    // The last line standing is never empty while a block has something:
    // with no SETTLE, the block that goes last (NEXT, PARKED, CLOSED).
    if blocks.is_empty() && sh.settle.is_empty() {
        blocks.extend(DROP_ORDER.iter().rev().copied().find(|b| b.present(view, sh)));
    }
    // The last line's words leave the keys hint its cells (`hint`: no
    // message or warning takes the corner).
    let last_room = if hint { inner(w).saturating_sub(hint_room(w)) } else { inner(w) };
    if !sh.settle.is_empty() {
        let header_last = lvl.settle_rows == 0 && blocks.is_empty();
        out.push(settle_header(view, sh, cx, lvl.settle_rows, if header_last { last_room } else { inner(w) }));
        out.extend(sh.settle.iter().take(lvl.settle_rows).map(|&(a, r)| settle_row(view, a, r, cx)));
    }
    let n = blocks.len();
    let above = blocks.iter().position(|b| *b != Block::Next).or(n.checked_sub(1)).map_or(0, |i| out.len() + i);
    for (i, b) in blocks.into_iter().enumerate() {
        let mut l = b.line(view, sh, cx, if i + 1 == n { last_room } else { inner(w) });
        // (The hint goes down to its `?` before a title is cut for it.)
        if hint && i + 1 == n && l.left.iter().any(|s| s.text.ends_with('…')) {
            l = b.line(view, sh, cx, inner(w).saturating_sub(KEYS_GAP + dwidth(KEYS_HINTS[2].0) + 1));
        }
        out.push(l);
    }
    if out.is_empty() {
        out.push(Line::default());
    }
    (out, above)
}

/// The blocks under SETTLE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Next,
    Parked,
    Closed,
}

/// The order the blocks go in as rows run short.
const DROP_ORDER: [Block; 3] = [Block::Closed, Block::Parked, Block::Next];

impl Block {
    fn present(self, view: &ViewModel, sh: &Shelf) -> bool {
        match self {
            Block::Next => !sh.next.is_empty(),
            Block::Parked => !sh.parked.is_empty(),
            Block::Closed => view.closed.is_some(),
        }
    }

    /// Its line, its words in `room` cells.
    fn line(self, view: &ViewModel, sh: &Shelf, cx: Cx, room: usize) -> Line {
        match (self, &view.closed) {
            (Block::Next, _) => next_line(sh, cx, room),
            (Block::Parked, _) => parked_line(sh, room),
            (Block::Closed, Some(c)) => closed_line(c, cx, room),
            (Block::Closed, None) => Line::default(),
        }
    }
}

/// ` SETTLE n`: the count as a square green chip (green: done, let go);
/// `+K more` on the right while rows are cut; with no row left, the
/// agents' letters (each its space's colour, a click goes to it).
fn settle_header(view: &ViewModel, sh: &Shelf, cx: Cx, rows: usize, room: usize) -> Line {
    let n = sh.settle.len();
    let mut left = vec![label("SETTLE")];
    left.extend(module(&n.to_string(), "green", vec![]));
    let mut line = Line::default();
    let hidden = n - rows.min(n);
    if rows == 0 {
        let mut x = width(&left);
        for (a, _) in &sh.settle {
            let Some(l) = a.letter.filter(|_| cx.b.on) else { continue };
            let t = format!(" {l}");
            let x1 = x + dwidth(&t);
            if x1 > room {
                break;
            }
            left.push(bold(t, name_ink(space_ink(view, a))));
            line.spans.push((x + 1, x1, Target::Go { win: a.window_id.clone(), session: a.session.clone() }));
            x = x1;
        }
    } else if hidden > 0 {
        line.own = vec![seg(format!("+{hidden} more"), dim(true))];
    }
    line.left = left;
    line
}

/// A SETTLE row: its letter's key-cap (its space's colour, quiet), its
/// title, and on the right what it recommends, coloured by what it means
/// (`→ settle` green, `→ park` the stash's mauve, `→ snooze till …` the
/// alarm's peach), shortened (a snooze down to its time, `→ tmrw 9:00`) until
/// the title is whole, gone before the title is cut under
/// [`SETTLE_TITLE_MIN`]. A click goes to the agent.
fn settle_row(view: &ViewModel, a: &Agent, r: SettleRec, cx: Cx) -> Line {
    let mut left = vec![seg(" ", "text")];
    if cx.b.on {
        left.push(cx.b.seg(a, space_ink(view, a), Ink::Pal(PANEL), false));
        left.push(seg(" ", "text"));
    }
    let lead = width(&left);
    let arrow = |word: String, hue: &'static str| vec![seg("→ ", dim(true)), seg(word, hue)];
    let recs: Vec<Vec<Seg>> = match r {
        SettleRec::Settle => vec![arrow("settle".into(), "green")],
        SettleRec::Park => vec![arrow("park".into(), "mauve")],
        SettleRec::Snooze(t) => {
            let when = crate::text::wake(t, cx.now);
            vec![arrow(format!("snooze till {when}"), "peach"), arrow(format!("snooze {when}"), "peach"), arrow(when, "peach"), arrow("snooze".into(), "peach")]
        }
    };
    // (Being settled, parked, ...: the verb in the recommendation's place.)
    let recs = super::busy_word(a, cx).map_or(recs, |b| vec![vec![bold(format!("{} {}", b.glyph, b.word), b.hue)], vec![bold(b.glyph, b.hue)]]);
    let title = short_title(a);
    // (The right side's cell after it, and one between it and the title.)
    let keep = SETTLE_TITLE_MIN.min(inner(cx.w) / 3).min(dwidth(&title));
    // (The richest one beside the WHOLE title, else beside `keep` of it.)
    let fits = |keep: usize| recs.iter().find(|rec| lead + keep + 1 + width(rec) + 1 <= inner(cx.w)).cloned();
    let own = fits(dwidth(&title)).or_else(|| fits(keep)).unwrap_or_default();
    let room = inner(cx.w).saturating_sub(lead + if own.is_empty() { 1 } else { width(&own) + 2 });
    left.push(seg(clip(&title, room.max(1)), "text"));
    Line { left, own, spans: Vec::new(), target: Some(Target::Go { win: a.window_id.clone(), session: a.session.clone() }) }
}

/// `title<sep>age` pairs, ` · ` between them, in `room` cells: as many as
/// fit with their titles WHOLE (Mack, 2026-12-16: a name never ends in `…`).
/// The first alone, where even it does not fit: its age whole, its title cut
/// (never under [`TITLE_MIN`]: then the pair is its age alone).
fn pairs(items: &[(String, String, &'static str)], sep: &str, room: usize) -> Vec<Seg> {
    // (Each pair's fixed cells: its age and the separator before it; ` · `
    // between pairs.)
    for k in (1..=items.len()).rev() {
        let its = &items[..k];
        let fixed: usize = its.iter().map(|(_, age, _)| dwidth(age) + dwidth(sep)).sum::<usize>() + 3 * (k - 1);
        if fixed > room {
            continue;
        }
        if k > 1 && fixed + its.iter().map(|(t, _, _)| dwidth(t)).sum::<usize>() > room {
            continue;
        }
        let share = (room - fixed) / k;
        let mut out = Vec::new();
        let mut spare = (room - fixed) - share * k;
        for (i, (t, age, hue)) in its.iter().enumerate() {
            if i > 0 {
                out.push(seg(" · ", dim(true)));
            }
            // Two or more: each whole, as checked above.
            let budget = share + spare;
            let tw = if k > 1 { dwidth(t) } else { dwidth(t).min(budget) };
            spare = budget.saturating_sub(tw);
            if tw >= TITLE_MIN.min(dwidth(t)) && tw > 0 {
                out.push(seg(clip(t, tw), "text"));
                out.push(seg(sep, dim(true)));
            } else {
                // (No title: its separator's cells go spare.)
                spare += dwidth(sep);
            }
            out.push(seg(age.to_string(), *hue));
        }
        return out;
    }
    Vec::new()
}

/// ` NEXT    <title> · <when>  +K`: the soonest snoozed tab and when it
/// wakes (peach, the alarm's colour), `+K` for the rest while the title is
/// whole beside it. A click: the stash picker.
fn next_line(sh: &Shelf, cx: Cx, room: usize) -> Line {
    let mut left = vec![label("NEXT")];
    let first = sh.next[0];
    let when = first.wake_at.map(|t| crate::text::wake(t, cx.now)).unwrap_or_default();
    let more = sh.next.len() - 1;
    let tail = if more > 0 { format!("  +{more}") } else { String::new() };
    let title = short_title(&first.agent);
    let avail = room.saturating_sub(width(&left));
    let tail = if dwidth(&title) + dwidth(" · ") + dwidth(&when) + dwidth(&tail) <= avail { tail } else { String::new() };
    left.extend(pairs(&[(title, when, "peach")], " · ", avail - dwidth(&tail)));
    if !tail.is_empty() {
        left.push(seg(tail, dim(true)));
    }
    Line { left, target: Some(Target::Stash), ..Line::default() }
}

/// ` PARKED  n  <newest> 1d · <oldest> 55d`: the count as the stash's mauve
/// chip, then its newest and oldest tab with their ages. A click: the stash
/// picker, as prefix h.
fn parked_line(sh: &Shelf, room: usize) -> Line {
    let n = sh.parked.len();
    let mut left = vec![label("PARKED")];
    left.extend(module(&n.to_string(), "mauve", vec![]));
    left.push(seg(" ", "text"));
    let at = |p: &&&Parked| p.parked_at.unwrap_or(i64::MIN);
    let newest = sh.parked.iter().max_by_key(at).copied();
    let oldest = sh.parked.iter().min_by_key(at).copied();
    let mut items: Vec<(String, String, &'static str)> = Vec::new();
    for p in [newest, oldest].into_iter().flatten() {
        if items.len() == 1 && n == 1 {
            break;
        }
        items.push((short_title(&p.agent), p.age.clone(), dim(true)));
    }
    let avail = room.saturating_sub(width(&left));
    let words = pairs(&items, " ", avail);
    if words.is_empty() {
        left.pop();
    }
    left.extend(words);
    Line { left, target: Some(Target::Stash), ..Line::default() }
}

/// ` CLOSED  <title> · <age>`: ⌘Z's last close ([`crate::stashed::Closed`]),
/// how long ago. A click: ⌘Z's backlog picker ([`Target::Restore`]).
fn closed_line(c: &crate::stashed::Closed, cx: Cx, room: usize) -> Line {
    let mut left = vec![label("CLOSED")];
    let age = crate::text::ago(Some(c.ts), cx.now);
    let avail = room.saturating_sub(width(&left));
    left.extend(pairs(&[(crate::text::sanitize(&c.title), age, dim(true))], " · ", avail));
    Line { left, target: Some(Target::Restore), ..Line::default() }
}
