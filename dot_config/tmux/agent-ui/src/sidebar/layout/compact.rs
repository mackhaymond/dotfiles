//! The COMPACT and RAIL renderers ([`super::super::mode`]): the sidebar
//! narrowed beside a wide viewer. A child of [`super`] so it shares the
//! full layout's private pieces (inks, targets, the scope and fold rules)
//! without widening their visibility.
//!
//! Mack (2026-12): "significantly narrower and shows only keys and names and
//! perhaps some kind of clever status indicator"; then, of the first cut
//! (a glyph column, a pin digit, names in 7 cells, half the screen blank):
//! "I need you to do better with information and how its presented"; then,
//! of the second (rule-glyph dividers, every cap tinted): "most important
//! things are readability and separation"; then, of the third (a wait or an
//! age under every letter): "time isn't necessary in compact mode [...] I
//! need to know what is running, title, nav key. You can have status use
//! the row's color"; and "still need blinks to show working also!". So a
//! card says exactly three things: the KEY (the agent's lifetime letter, ⌥W
//! + letter, in a 3-cell CAP column), the TITLE (every other cell), and the
//! STATE, which is COLOUR, never text: an active card's rows sit on a tint
//! of its state's colour ([`cat_hue`]: working blue, asking yellow, failed
//! red, done green until he goes to it, paused violet; and an idle tab back
//! from a snooze peach, [`BACK_HUE`], the quietest of them) under a solid
//! cap; an IDLE agent (one whose done turn he has seen too) is its
//! bare letter, quiet, so the eye lands on colour only where an agent is
//! busy or needs him. No wait, no age, no state glyph, no kid count.
//! Nothing animates but a WORKING agent's cap, which BLINKS ([`working`]:
//! one second solid, one second the bare letter, as the full layout's).
//!
//! ```text
//!  COMPACT (14)     RAIL (4)
//!  ▌⏸ PAUSED       ▌⏸     the pause banner, one row (a click resumes)
//!   ━╺━━━━━  13%   ╸━━━   the 5h usage (` ⌥W ` / ` prefix ` in front)
//!                         a GAP: one blank row between two blocks
//!   needs you             NEEDS YOU, a block: its label (yellow), then
//!  ▓l▓Todoist      ▌ l    its cards, each on its state's tint under a
//!  ░░░CS35L░░░░░░░        solid cap; listed nowhere else
//!
//!   pinned                PINNED first, a block under its dim label
//!   w CCI Hartree  1 w    an IDLE card: the bare letter, the name plain
//!     Interview
//!
//!   4 config-tmux         a space's block: its HEADER (2+ spaces shown):
//!   d Cua-notch    ▎ d¹   the number in its colour (the client's a solid
//!     task removal        cap), the name bold
//!  ▓t▓Neovim░░░░░  ▎ t    an ACTIVE card: every row on its state's tint,
//!  ░░░Typst░░░░░░         the cap solid on the first (a working one's
//!  ░░░Preview░░░░         BLINKS), the name bold, wrapped under itself
//!   x Todoist CS…  ▎ x    one line: its name fits, or short of rows
//!  ❯ j f e         ❯ j    the space's shells: ONE row of 2-cell caps
//!
//!   ◆ master        ◆     the MASTER's row, its state its mark's colour
//!   1 2 3 4 5  P7  ▌ 1    the dock: 2-cell space caps (the client's
//!                    2    solid), PARKED's count; the rail one a row
//! ```
//!
//! - BLOCKS (COMPACT): NEEDS YOU, PINNED and each space are one block each,
//!   every row on the panel ([`PANEL`]), ONE blank row on the terminal's
//!   colour ([`GAP_BG`]) between two. The usage row and the dock sit on
//!   that colour too, a gap between them and the nearest block. No rule
//!   glyphs: a block's first row is its header, ` needs you` (yellow; red
//!   while a failure waits), ` pinned` (dim), or a space's
//!   ([`space_header`]: ` 1 ` in its colour, bold, then its name in bold
//!   `text`; a long name on two rows while rows allow, else clipped with
//!   `…`; the client's space's number a SOLID cap, as in the dock). A
//!   header row clicks through to its space, a gap row to nothing.
//! - A CARD ([`card`]): the cap, then the name in all `w - 3` cells; one
//!   line when it fits, else two (three where two would cut it and three
//!   do not, with room to spare) broken between words ([`wrap2`]), the cap
//!   column blank under the letter. An ACTIVE one (working, asking, failed,
//!   done, paused, rate-limited, back from a snooze; NEEDS YOU's too): the
//!   cap solid in its
//!   state's colour on the first row, EVERY row on that colour at one of
//!   two strengths over the panel ([`TINTS`], alternating card by card:
//!   [`zebra`], so two neighbours of one state read as two), the name bold
//!   `text`. An idle one (pinned too): no fill, no tint, the letter and the
//!   name plain in [`IDLE_INK`]. Shells and folded idle agents: bare
//!   letters too; a shell back from a snooze a solid peach cap.
//! - BACK FROM A SNOOZE (`@snooze_back`, [`marked`]): the full layout's
//!   `󰀠 back` said in this idiom, its colour: an otherwise idle card goes
//!   active in peach (its rows on a peach tint, the cap solid, the name
//!   bold), a shell's cap solid peach. It never folds into a `○` row, and
//!   gives way under row pressure like any other active card, after the
//!   idle ones. A louder state keeps its own colour.
//! - A WORKING agent's cap BLINKS ([`working`], the full layout's phase,
//!   [`blink_on`]): solid in the on second; in the off second the letter
//!   alone, bold in the working hue, on the card's tint (the rail: on a
//!   quiet tint of that hue). The tint and the name hold still. Its row is
//!   [`Row::anim`], so the frame asks for redraws ([`Frame::spin`]) while
//!   one is on screen, and only then. Asking, failed and done caps are
//!   steady; so is every cap while ⌥W is armed.
//! - The client's own agent ("mine") sits on `tile_me` (every row of its
//!   card); active, its state's tint is laid over `tile_me` instead of the
//!   panel, so it is the lifted, brighter card of its colour. In the rail,
//!   a lavender `▌` edge. Otherwise the rail's first
//!   cell is a `▎` in the agent's space colour (NEEDS YOU: a `▌` in its
//!   state's; a pinned agent: its ⌥W digit). The RAIL keeps its own look:
//!   no blocks, no gaps, no card tint, idle caps a quiet tint of their
//!   space's colour, a parent's kid count on its cap.
//! - THE MASTER ([`super::master`]): one fixed row above the dock's caps
//!   ([`master_row`]), once 3 rows are left under the top. Its mark says its
//!   state: blue working, yellow waiting for him, red failed; steady, on no
//!   tint. Dim: not running. He is on it: lifted, as his own card.
//! - ⌥W armed: every cap inverted (peach on crust, the full layout's
//!   [`ARMED`]), since the letters are all that matters then.
//! - An agent in NEEDS YOU is listed there ONLY, at every height (unlike
//!   the full layout's cards: density is the point here): its card there
//!   stands for it ([`Row::covers`]); its space keeps its shells row, and
//!   its header while headers show.
//! - Pinned agents first, then the spaces in the full layout's order and
//!   scope ([`scope_groups`]), kids folded under their parents.
//! - SHORT OF ROWS, in order ([`body`]): the idle cards go to one line (a
//!   long space name too); the gap rows go; the headers go; each space's
//!   idle agents (and the idle pins) fold into one row of caps (`○` and
//!   the caps; the rail: `○` and a count); every card goes to one line;
//!   then the least urgent rows give way to a `+N` row. NEEDS YOU goes last
//!   of all. Whatever a step leaves over is given back ([`fill`]): no row
//!   stays blank while a name is cut that it would show, but the gap rows
//!   while they show (separation comes before an idle name's second
//!   line); past that step the gaps come back only when every one fits
//!   with no name cut.

use super::{
    block, bold, cat_hue, cat_word, chip_colour, fit, home_of, ink_on, italic, limit_rows, marked, name_ink, on, over, own, pace_ink,
    blink_on, etr_seg, pause_bg, pause_hue, pct_short, sel_row, seg, short_title, space_colour, space_ink, space_list,
    space_num, space_target, split_idle_by, toast_compact, toast_look, until_ms, width, Badge, Bar, Cx, Frame, Hue, Ink, KeptForm, KidForm,
    Mode, Opts, Phase, Row, Seg, Target, Toast, Usage, ARMED, CAP_TINT, CREATING, MINE_BG, MINE_HUE, PANEL, RAIL, RAIL_HEAVY,
    BACK_HUE, BUSY_HUE, TERM_BG, TOAST_BG,
};
use crate::actions::watcher_problem;
use crate::bands::{bands, cards_of, quiet_spaces, space_bands, Band, Card as BandCard, Kind as BandKind, SpaceBand, View};
use crate::model::{Cat, PAUSED_GLYPH};
use crate::text::sanitize;
use crate::text::wez::{clip, clusters, dwidth};
use crate::view::{Agent, Need, Space, ViewModel};

/// Everything the row builders share.
#[derive(Clone, Copy)]
struct K<'a> {
    w: usize,
    rail: bool,
    now: f64,
    /// ⌥W's jump table is armed: every cap inverted ([`ARMED`]).
    armed: bool,
    /// The prefix is armed: the client's space's caps go red (the dock's,
    /// its header's).
    prefix: bool,
    cx: Cx<'a>,
    /// The inbox view ([`inbox_body`]): no space headers, so a quiet letter
    /// (an idle card's, a shell's, a fold's) is inked in its SPACE's colour
    /// to say where it lives.
    inbox: bool,
}

/// What the BLOCKS sit apart on (COMPACT): the gap rows between them, the
/// usage row, the dock, the rows left over above the dock.
const GAP_BG: Hue = TERM_BG;

/// The whole screen in `opts.mode` (Compact or Rail): exactly `height` rows
/// of exactly `width` cells, like [`super::layout`]. Nothing animates but a
/// working card's cap ([`working`]).
pub(super) fn layout(view: &ViewModel, width: u16, height: u16, opts: &Opts) -> Frame {
    let (w, h) = (usize::from(width), usize::from(height));
    let mut frame = Frame { width, height, ..Frame::default() };
    if h == 0 {
        return frame;
    }
    let cx = Cx {
        w,
        b: Badge::of(view, &opts.bar),
        now: opts.now.unwrap_or(view.now),
        spin: 0,
        home: home_of(view),
        cur: view.cur_win.as_deref(),
        shells: view.shells,
        resumes: false,
        stale_after: opts.bar.stale_after.unwrap_or(crate::view::STALE_AFTER_DEFAULT),
        fold_after: opts.bar.fold_after.unwrap_or(crate::view::FOLD_AFTER_DEFAULT),
        open: &opts.kids_open,
        kids: KidForm::Fold,
        kept: KeptForm::No,
        wrap: false,
        would_wrap: None,
    };
    // The same view prep as the full layout: kids fold under their parents,
    // then pins move out of their spaces; neither while prefix v selects.
    // (Then the desk tabs into DESK, as the full layout does: one prep,
    // [`super::prepared`].)
    let prep = super::prepared(view, opts.bar.selecting.is_some());
    let view: &ViewModel = &prep;
    let k = K { w, rail: opts.mode == Mode::Rail, now: cx.now, armed: opts.bar.jump, prefix: opts.bar.prefix, cx, inbox: view.view == View::Inbox };

    // The top: the pause banner, the rate-limit banner, the marks and usage.
    let mut top: Vec<Row> = Vec::new();
    if let Some(p) = opts.pause.as_ref().filter(|_| h >= 4) {
        top.push(pause_row(p, w));
    }
    let np = top.len();
    if h >= 8 {
        top.extend(limit_rows(view, cx, 1, !opts.bar.limit_auto_off).into_iter().take(1));
    }
    let nb = top.len();
    top.extend(top_row(&opts.bar, k, h).map(|r| if k.rail { r } else { r.bg(Some(Ink::Pal(GAP_BG))) }));
    let nt = top.len();
    frame.pause = 0..np;
    frame.limit = np..nb;
    frame.status = nb..nt;
    frame.card = nb..nt;

    // The dock, from the bottom; the body gets what is left. The dock keeps
    // ONE row (the client's space and PARKED, or PARKED alone) at any
    // height from 2 free rows; its other rows go only after every need has
    // a row.
    // (The master's row first, above it: once 3 rows are left, so the body
    // and the dock keep one each.)
    let left = h.saturating_sub(nt);
    let master = (left >= 3).then(|| master_row(view, k));
    let above = usize::from(master.is_some());
    let left = left - above;
    let budget = match left {
        0 | 1 => 0,
        _ if k.rail => (left / 3).min(left.saturating_sub(view.needs.len())).max(1),
        _ => 3.min(left - 1).min(left.saturating_sub(view.needs.len())).max(1),
    };
    let dock = dock(view, k, budget, opts.bar.prefix);
    let body = left.saturating_sub(dock.rows.len());
    // (Never anything for a toast or a message: they cover a row, nothing
    // beneath moves.)
    // (The gap rows under the top and above the dock are the body's to give
    // up: [`choose`].)
    let Chosen { lead, needs, mid, agents, level } = choose(view, k, body, nt > 0, above > 0 || !dock.rows.is_empty());

    let mut rows = top;
    if lead {
        rows.push(gap(w));
    }
    let at = rows.len();
    rows.extend(needs);
    frame.needs = at..rows.len();
    if mid {
        rows.push(gap(w));
    }
    let at = rows.len();
    rows.extend(agents);
    frame.agents = at..rows.len();
    let pinned: Vec<usize> = frame.agents.clone().filter(|&y| rows[y].pinned).collect();
    frame.pinned = pinned.first().zip(pinned.last()).map_or(at..at, |(a, b)| *a..b + 1);
    while rows.len() + above + dock.rows.len() < h {
        rows.push(if k.rail { blank(w) } else { gap(w) });
    }
    frame.master = rows.len()..rows.len() + above;
    rows.extend(master);
    let at = rows.len();
    frame.dock = frame.master.start..at + dock.rows.len();
    frame.spaces = dock.spaces.map_or(at..at, |(a, b)| at + a..at + b);
    frame.parked = dock.parked.map_or(h..h, |y| at + y..at + y + 1);
    rows.extend(dock.rows);
    rows.truncate(h);
    frame.rows = rows;
    frame.agents_step = level;

    // The sidebar's message (Roster.say: a guarded click, a park or pin
    // error): COMPACT over the blank row right above the dock, else (and
    // RAIL) over PARKED's row, else the dock's last, else the frame's.
    let mut said = None;
    if let Some(m) = opts.msg.as_deref().map(sanitize).filter(|m| !m.trim().is_empty()) {
        said = say(&mut frame, view, k, &m);
        frame.said = said;
    }

    // The newest live toast over the first blank row between the body and
    // the dock (not the message's); with none, the row under the top (its
    // gap row while the gaps show). Never
    // the last row, nor the master's (the row under the top is above it
    // wherever it is drawn): `toast_compact` where it has room, else its
    // glyph alone.
    let live = opts.bar.toasts.iter().filter(|t| t.live(cx.now)).max_by_key(|t| (t.at_ms, t.seq));
    if let Some(t) = live.filter(|_| h >= 2 && w > 0) {
        let pad = (frame.agents.end..frame.dock.start.min(h - 1)).find(|&y| Some(y) != said);
        let y = pad.unwrap_or(nt.min(h - 2));
        let card = toast_row(t, w);
        let under = std::mem::take(&mut frame.rows[y].covers);
        frame.rows[y] = Row { covers: under, ..card };
        frame.toast = y..y + 1;
        frame.toast_until = Some(until_ms(t));
    }
    // A working card's cap blinks: redraws while one is on screen, and only
    // then (a toast over its cap's row took the blink with it).
    frame.spin = frame.rows.iter().any(|r| r.anim);
    frame
}

/// Draw the sidebar's message `m`. COMPACT, over the blank row right above
/// the dock when there is one (the words clipped to the width, `sub` on the
/// dock's own colour; the dock untouched: PARKED shares its row with the
/// space caps) → that row. Else over PARKED's row (its chip kept in front,
/// a stash click only on cells that already were one), else over the dock's last row, else the
/// frame's last: COMPACT the words after the chip; RAIL a `…` in PARKED's
/// edge cell, or the words' first cells where there is no chip.
fn say(frame: &mut Frame, view: &ViewModel, k: K, m: &str) -> Option<usize> {
    let (w, h) = (k.w, frame.rows.len());
    if w == 0 || h == 0 {
        return None;
    }
    let free = frame.dock.start.checked_sub(1).filter(|&y| !k.rail && y >= frame.agents.end && y < h && frame.rows[y].text().trim().is_empty());
    if let Some(y) = free {
        frame.rows[y] = line(w, vec![seg(m.to_string(), "sub")]).bg(Some(dock_bg(k.rail)));
        return Some(y);
    }
    let parked = (!frame.parked.is_empty()).then_some(frame.parked.start);
    let y = parked.or_else(|| frame.dock.end.checked_sub(1).filter(|_| !frame.dock.is_empty())).unwrap_or(h - 1);
    let chip = parked.map(|_| parked_chip(view.parked.len(), k.rail));
    let words = seg(m.to_string(), "sub");
    let (segs, span) = match chip {
        Some(c) if k.rail => (vec![bold("…", "peach"), c], (1, 1 + BADGE)),
        Some(c) => {
            let cw = dwidth(&c.text);
            (vec![c, seg(" ", "text"), words], (0, cw))
        }
        None => (vec![words], (0, 0)),
    };
    let mut row = line(w, segs).bg(Some(dock_bg(k.rail)));
    if chip_shown(&row, span) {
        // The chip's cells are the stash only where they already were (the
        // rail's own PARKED row): COMPACT the chip moves to the row's start,
        // over the space caps PARKED shared its row with, and the message
        // asks for a second click right there ("click again"), which must
        // never open the stash in place of the cap aimed at. Elsewhere the
        // chip is a picture until the message goes.
        let old = &frame.rows[y];
        let stash = |x: usize| u16::try_from(x).is_ok_and(|x| old.target_at(x) == Some(&Target::Stash));
        let mut x = span.0;
        while x < span.1 {
            let (a, mut b) = (x, x);
            while b < span.1 && stash(b) {
                b += 1;
            }
            if a < b {
                hit(&mut row, a, b, w, Target::Stash);
            }
            x = b + 1;
        }
    }
    let covers = std::mem::take(&mut frame.rows[y].covers);
    frame.rows[y] = Row { covers, ..row };
    Some(y)
}

/// A cap's cells.
const BADGE: usize = 3;

/// The chip's cells `span` are on the row whole (not cut by the width).
fn chip_shown(row: &Row, span: (usize, usize)) -> bool {
    span.0 < span.1 && span.1 <= dwidth(&row.text())
}

/// PARKED's count: COMPACT ` P4`, dim (a dock cap's lead pad; nothing is
/// happening there); the rail a mauve chip, `P4 `, a cap's 3 cells.
fn parked_chip(n: usize, rail: bool) -> Seg {
    if rail {
        block(format!("P{n:<2}"), ink_on(Ink::Pal("mauve")), "mauve")
    } else {
        seg(format!(" P{n}"), QUIET)
    }
}

/// What the dock's rows sit on: COMPACT the gaps' colour, the rail the
/// panel.
fn dock_bg(rail: bool) -> Ink {
    Ink::Pal(if rail { PANEL } else { GAP_BG })
}

/// The ink of what only labels (` pinned`, the shells' `❯`, PARKED's
/// count): dim, readable on the panel.
const QUIET: Hue = "overlay1";

// ---------------------------------------------------------------- rows

/// `w` cells of canvas.
fn blank(w: usize) -> Row {
    Row::new(vec![seg(" ".repeat(w), "text")])
}

/// A GAP row (COMPACT): `w` blank cells on [`GAP_BG`], between two blocks.
/// No target.
fn gap(w: usize) -> Row {
    blank(w).bg(Some(Ink::Pal(GAP_BG)))
}

/// `segs` as one row exactly `w` cells wide (cut, then padded).
fn line(w: usize, segs: Vec<Seg>) -> Row {
    Row::new(fit(w, segs, vec![], None))
}

/// The whole row does `t` (nothing at width 0).
fn click(mut row: Row, w: usize, t: Target) -> Row {
    if w > 0 {
        row.targets.push((0, w as u16, t));
    }
    row
}

/// Cells `[x0, x1)` of `row` do `t`, clipped to the width.
fn hit(row: &mut Row, x0: usize, x1: usize, w: usize, t: Target) {
    let (a, b) = (x0.min(w), x1.min(w));
    if a < b {
        row.targets.push((a as u16, b as u16, t));
    }
}

/// An agent's state as its card shows it: its colour (None: idle). Done
/// is green only until he goes to it ([`Cat::Done`]: unvisited, so in NEEDS
/// YOU); an idle agent, however fresh its finished turn, is a plain idle
/// card, as it has left NEEDS YOU (unlike the full layout's `✓ done` word),
/// unless it is back from a snooze ([`marked`]): PEACH ([`BACK_HUE`]), the
/// quietest active colour, every louder state keeping its own. Being
/// parked, closed, ... ([`Agent::busy_at`]) beats them all: [`BUSY_HUE`].
fn look(a: &Agent, now: f64) -> Option<Hue> {
    if a.busy_at(now).is_some() {
        return Some(BUSY_HUE);
    }
    state_look(a)
}

/// [`look`], whatever is being done to the tab.
fn state_look(a: &Agent) -> Option<Hue> {
    if let Some(c @ (Cat::NeedsInput | Cat::Failed)) = a.cat {
        return Some(cat_word(a, c).hue);
    }
    if a.owed {
        return Some(cat_hue(Cat::NeedsInput));
    }
    if a.in_flight || a.cat == Some(Cat::Working) {
        return Some(cat_hue(Cat::Working));
    }
    match a.cat {
        None => None,
        Some(Cat::Idle) => marked(a).then_some(BACK_HUE),
        Some(c) => Some(cat_word(a, c).hue),
    }
}

/// How urgent a row is when rows run short (the higher, the sooner it
/// gives way): asking, failed, working, busy or the client's 0; any other
/// state 1 (back from a snooze among them: weak attention, above idle);
/// idle 2; folded lines, shells and the quiet line 3.
fn urgency(a: &Agent, k: K) -> u8 {
    match look(a, k.now) {
        _ if own(a, k.cx) => 0,
        Some(BUSY_HUE) => 0,
        Some(h) if [cat_hue(Cat::NeedsInput), cat_hue(Cat::Failed), cat_hue(Cat::Working)].contains(&h) => 0,
        Some(_) => 1,
        None => 2,
    }
}

/// A parent's children as one superscript digit (`⁺` past 9), for the
/// rail's cap; None for any other agent.
fn kids_mark(a: &Agent) -> Option<char> {
    if a.nested.is_empty() {
        return None;
    }
    let n = a.kids.map_or(a.nested.len() as u32, |k| k.total).max(1);
    const SUP: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    Some(SUP.get(n as usize).copied().unwrap_or('⁺'))
}

/// The cap's text: ` d ` (`;d ` past 26), ` · ` without a letter. The RAIL
/// adds a parent's kid count in its right pad (` d³`); COMPACT shows the
/// key alone.
fn cap_text(a: &Agent, rail: bool) -> String {
    let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
    if let Some(m) = kids_mark(a).filter(|_| rail) {
        t.pop();
        t.push(m);
    }
    t
}

/// A SMALL cap's text, for a row of caps (the shells, a fold): ` d`
/// (`;d`), ` ·` without a letter.
fn small_text(a: &Agent) -> String {
    let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
    t.pop();
    t
}

/// A quiet cap: the letter in its space's colour (`text` for a dark one)
/// on that colour at [`CAP_TINT`]% over what the cap sits on (`under`).
fn quiet_cap(text: String, space: Ink, under: Ink) -> Seg {
    let ink = if ink_on(space) == Ink::Pal("crust") { space } else { Ink::Pal("text") };
    block(text, ink, over(space, CAP_TINT, under))
}

/// An agent's cap: its state's colour solid (dark ink); idle, NO fill in
/// COMPACT (the letter alone, quiet: [`IDLE_INK`], the client's own in
/// `text`), so colour is only where something happens; the rail's idle cap
/// a quiet tint ([`quiet_cap`]). ⌥W armed, inverted. `off`: a WORKING
/// agent's cap in the blink's off second ([`working`]): no solid fill, the
/// letter bold in the working hue on the card's tint (the rail: on a quiet
/// tint of that hue).
fn agent_cap(a: &Agent, k: K, space: Ink, hue: Option<Hue>, mine: bool, off: bool) -> Seg {
    let text = cap_text(a, k.rail);
    let under = if mine { Ink::Pal(MINE_BG) } else { Ink::Canvas };
    match hue {
        _ if k.armed && a.letter.is_some() => block(text, ARMED.0, ARMED.1),
        Some(h) if off && k.rail => quiet_cap(text, Ink::Pal(h), under),
        Some(h) if off => bold(text, h),
        Some(h) => block(text, ink_on(Ink::Pal(h)), h),
        None if k.rail => quiet_cap(text, space, under),
        None if k.inbox && !mine => seg(text, name_ink(space)),
        None => seg(text, if mine { "text" } else { IDLE_INK }),
    }
}

/// `a` WORKS, so its key cap BLINKS, as the full layout's does
/// ([`super::blinks`]: not an asking or failed agent's, even one in
/// flight): solid in the working hue while [`blink_on`] (one second on,
/// one off, every sidebar in step), the letter alone the other second
/// ([`agent_cap`]). Only the cap turns: the card's tint, its name and its
/// rows stay put. Its first row is [`Row::anim`], so the frame asks for
/// the redraws ([`Frame::spin`]: the spinner's clock, no glyph of its own).
/// So does the cap of a tab being parked, closed, ... (in [`BUSY_HUE`]).
fn working(a: &Agent, now: f64) -> bool {
    a.busy_at(now).is_some() || (a.in_flight || a.cat == Some(Cat::Working)) && !matches!(a.cat, Some(Cat::NeedsInput | Cat::Failed))
}

/// An idle card's letter and name (COMPACT): a step under an active name's
/// bold `text`, still plainly readable on the panel.
const IDLE_INK: Hue = "sub";

/// How strongly an ACTIVE card's rows take its state's colour over what the
/// card sits on (the panel; the client's own, its lifted surface): two
/// strengths, alternated card by card ([`zebra`]) so two cards of one state
/// in a row still read as two. Both plainly off the panel, both leaving a
/// bold `text` name comfortable.
const TINTS: [u8; 2] = [17, 27];

/// A card's FORMS, fewest rows first: one line (the cap and the name,
/// clipped), two (the name wrapped), and three where two still cut the name
/// or break a word; `rough`: the form shows
/// the name clipped or broken mid-word.
struct Card {
    forms: Vec<Vec<Row>>,
    rough: Vec<bool>,
}

impl Card {
    /// A card of one row and no other form.
    fn single(row: Row) -> Card {
        Card { forms: vec![vec![row]], rough: vec![false] }
    }
}

/// Where `name` can break with `r` cells for its first line: (the head, the
/// rest, mid-word), after a space (dropped), `-`, `/` or `_` that fits, and
/// at `r` cells mid-word (the last). None of them when it fits whole.
pub(super) fn breaks(name: &str, r: usize) -> Vec<(String, String, bool)> {
    let cl = clusters(name);
    let join = |a: usize, b: usize| cl[a..b].iter().map(|(c, _)| c.as_str()).collect::<String>();
    let at = |h: usize, t: usize, mid: bool| (join(0, h).trim_end().to_string(), join(t, cl.len()).trim_start().to_string(), mid);
    let mut out = Vec::new();
    let mut x = 0;
    for (i, (c, cw)) in cl.iter().enumerate() {
        if c == " " && i > 0 && x <= r {
            out.push(at(i, i + 1, false));
        }
        if x + cw > r {
            out.push(at(i, i, true));
            return out;
        }
        x += cw;
        if matches!(c.as_str(), "-" | "/" | "_") && i + 1 < cl.len() {
            out.push(at(i + 1, i + 1, false));
        }
    }
    Vec::new()
}

/// `name` in two lines, `r1` cells beside the cap and `r2` under it: the
/// break ([`breaks`]) that shows the most of the name wins, a mid-word one
/// counted [`MID_WORD`] cells short; the rest clipped with `…` to `r2`. →
/// (the lines, rough: clipped or broken mid-word). Every break that shows
/// the whole name ties, so the LAST one wins: line one as full as it gets
/// (`Cua-notch task` / `removal`, never `Cua-` / `notch task removal`).
fn wrap2(name: &str, r1: usize, r2: usize) -> (Vec<String>, bool) {
    let shown = |(h, t, mid): &(String, String, bool)| {
        // (A space the break drops is shown too: the line break is it.)
        let gap = dwidth(name).saturating_sub(dwidth(h) + dwidth(t));
        let tail = if dwidth(t) <= r2 { dwidth(t) } else { r2.saturating_sub(1) };
        (dwidth(h) + gap + tail).saturating_sub(if *mid { MID_WORD } else { 0 })
    };
    // (Ties: between words, then the later break, the fuller first line.)
    let best = breaks(name, r1).into_iter().enumerate().max_by_key(|(i, b)| (shown(b), !b.2, *i)).map(|(_, b)| b);
    match best {
        None => (vec![name.to_string()], false),
        Some((h, t, mid)) => (vec![h, clip(&t, r2)], mid || dwidth(&t) > r2),
    }
}

/// `name` in `n` lines (`r1` cells, then `r2`), each broken at its last
/// break between words that fits, mid-word only where none does; the last
/// clipped with `…`. → (the lines, clipped, broken mid-word).
fn wrap_n(name: &str, r1: usize, r2: usize, n: usize) -> (Vec<String>, bool, bool) {
    let (mut lines, mut clipped, mut mid, mut rest) = (Vec::new(), false, false, name.to_string());
    while !rest.is_empty() {
        let r = if lines.is_empty() { r1 } else { r2 };
        let b = breaks(&rest, r);
        if lines.len() + 1 == n || b.is_empty() {
            clipped = dwidth(&rest) > r;
            lines.push(clip(&rest, r));
            break;
        }
        let (h, t, m) = b.iter().rev().find(|b| !b.2 && !b.0.is_empty()).unwrap_or(&b[b.len() - 1]).clone();
        mid |= m;
        lines.push(h);
        rest = t;
    }
    (lines, clipped, mid)
}

/// How much of a name `lines` show, in cells (a clipped line's `…` not
/// counted).
fn shown(lines: &[String]) -> usize {
    lines.iter().map(|l| dwidth(l) - usize::from(l.ends_with('…'))).sum()
}

/// What a mid-word break costs a name's wrap ([`wrap2`]), in cells: it
/// wins only where it shows that much more of the name than a break
/// between words.
const MID_WORD: usize = 5;

/// A card `w` wide: `cap`, `lead` (line one only), then `name` in `style`;
/// under the cap its cells are blank (the row's colour), so the wrapped
/// lines sit under the name. One line when the name fits; else a form of
/// two lines too, and of three when two are rough and three show more of
/// the name with no word broken.
///
/// `tail` sits at the right end of its FIRST row (the % done number,
/// [`pct_tail`]); the name's first line gets what is left. On ONE line the
/// name comes first: where the two do not both fit but the name alone does,
/// it stands whole without its number (still `rough`: given a second row,
/// the card shows both).
fn card(w: usize, cap: Seg, lead: Vec<Seg>, name: &str, style: &dyn Fn(String) -> Seg, tail: Vec<Seg>) -> Card {
    card_with(w, cap, lead, name, style, tail, None)
}

/// [`card`] with a mark (`over`: an ASLEEP card's sleep icon,
/// [`super::ASLEEP_ICON`]) laid over each form's empty cells: the name wraps
/// exactly as it does without it (the same lines, forms and cuts). It ends
/// the first line with room for it, a space before it where there is one;
/// only where no line has a free cell is the first cut for it.
fn card_with(w: usize, cap: Seg, lead: Vec<Seg>, name: &str, style: &dyn Fn(String) -> Seg, tail: Vec<Seg>, over: Option<Seg>) -> Card {
    let mut first = vec![cap.clone()];
    first.extend(lead);
    let room = w.saturating_sub(width(&first) + width(&tail));
    let under = w.saturating_sub(dwidth(&cap.text));
    let rows = |lines: Vec<String>| {
        let mut out = Vec::new();
        // (`over`'s line and whether a space fits before it.)
        let mark = over.as_ref().map(|o| {
            let free = |i: usize, t: &String| w.saturating_sub(if i == 0 { width(&first) } else { dwidth(&cap.text) } + dwidth(t));
            let n = dwidth(&o.text);
            let at = lines.iter().enumerate().find(|(i, t)| free(*i, t) >= n).map(|(i, t)| (i, free(i, t) > n));
            (o.clone(), at.unwrap_or((0, true)))
        });
        for (i, t) in lines.into_iter().enumerate() {
            let mut segs = if i == 0 { first.clone() } else { vec![seg(" ".repeat(dwidth(&cap.text)), "text")] };
            let end = match &mark {
                Some((o, (y, space))) if *y == i => if *space { vec![seg(" ", "text"), o.clone()] } else { vec![o.clone()] },
                None if i == 0 => tail.clone(),
                _ => Vec::new(),
            };
            let t = if mark.is_some() { clip(&t, w.saturating_sub(width(&segs) + width(&end))) } else { t };
            if !t.is_empty() {
                segs.push(style(t));
            }
            out.push(if i == 0 || !end.is_empty() { Row::new(fit(w, segs, end, None)) } else { line(w, segs) });
        }
        out
    };
    let alone = over.is_none() && dwidth(name) > room && dwidth(name) + width(&first) <= w;
    let one = if alone {
        let mut segs = first.clone();
        segs.push(style(name.to_string()));
        vec![line(w, segs)]
    } else {
        rows(vec![name.to_string()])
    };
    let mut c = Card { forms: vec![one], rough: vec![dwidth(name) > room] };
    if !c.rough[0] {
        return c;
    }
    let (mut two, rough) = wrap2(name, room, under);
    two.resize(2, String::new());
    if rough {
        let (three, clipped, mid) = wrap_n(name, room, under, 3);
        if three.len() == 3 && !mid && (!clipped || shown(&three) > shown(&two)) {
            c.forms.push(rows(two));
            c.rough.push(rough);
            c.forms.push(rows(three));
            c.rough.push(clipped);
            return c;
        }
    }
    c.forms.push(rows(two));
    c.rough.push(rough);
    c
}

/// `c` (a card's forms) for a tab being parked, closed, ...: `verb` beside
/// the cap in the name's place, the name on its second row where it has one.
/// The same forms, each as tall, so no row moves under the pointer.
fn busy_card(w: usize, cap: &Seg, verb: &str, name: &str, c: &Card) -> Card {
    let under = seg(" ".repeat(dwidth(&cap.text)), "text");
    let row = |y: usize| match y {
        0 => line(w, vec![cap.clone(), bold(verb, "text")]),
        1 => line(w, vec![under.clone(), seg(clip(name, w.saturating_sub(dwidth(&cap.text))), IDLE_INK)]),
        _ => line(w, vec![under.clone()]),
    };
    Card { forms: c.forms.iter().map(|f| (0..f.len()).map(row).collect()).collect(), rough: c.rough.clone() }
}

/// One agent (pinned: `pin`, its ⌥W digit, for the rail's edge). COMPACT a
/// card: its cap (solid in its state's colour; idle, the bare letter), the
/// name in every other cell (bold `text`; idle, plain [`IDLE_INK`]), on
/// more lines when it wraps ([`card`]). Its STATE is its colour: every row
/// of an active card on a tint of its state's ([`It::tint`], [`zebra`]);
/// nothing says how long. The client's own on `tile_me`, and when active
/// its tint laid over `tile_me`, not the panel: the lifted card. RAIL `▎ d ` (the edge in its
/// space's colour, the client's lavender, a pinned one's digit). Every row
/// goes to it; the first stands for it.
fn agent_item(a: &Agent, k: K, space: Ink, pin: Option<u8>, level: u8) -> It {
    let w = k.w;
    let mine = own(a, k.cx);
    let hue = look(a, k.now);
    let doing = a.busy_at(k.now);
    let bg = mine.then_some(Ink::Pal(MINE_BG));
    // (⌥W armed: the armed cap, steady.)
    let turns = working(a, k.now) && hue.is_some() && !(k.armed && a.letter.is_some());
    let cap = agent_cap(a, k, space, hue, mine, turns && !blink_on(k.now));
    // (The state's own, busy or not: it decides the card's height.)
    let state = state_look(a);
    let class = if state.is_some() { Class::Live } else { Class::Idle };
    // (Done: its colour is its done mark, no `✓` beside it.)
    let pct = a.progress_cell(k.now).filter(|c| *c != crate::progress::Cell::Done);
    // A [`stat_card`] ([`It::stat`]).
    let mut stat = false;
    let c = if k.rail {
        let edge = match pin {
            _ if mine => seg(RAIL_HEAVY, MINE_HUE),
            Some(n) => bold(n.to_string(), "overlay2"),
            None => seg(RAIL, space),
        };
        // (Under a pinned card's digit, its edge cell is blank.)
        let under = if pin.is_some() && !mine { seg(" ", "text") } else { edge.clone() };
        rail_card(line(w, vec![edge, cap]), under, pct, w, doing.is_some())
    } else {
        let loud = hue.is_some() || mine;
        let style = move |t: String| if loud { bold(t, "text") } else { seg(t, IDLE_INK) };
        let title = short_title(a);
        // ASLEEP (an idle card only, [`super::ASLEEP_ICON`]): the sleep icon
        // at its first row's right end, where a live card's number goes, in
        // a stale number's quiet ink; nothing else of the card changes. It
        // always shows, where the name leaves it a cell ([`card_with`]).
        let over = (a.asleep && state.is_none() && pct.is_none()).then(|| seg(super::ASLEEP_ICON, PCT_DIM));
        let plain = card_with(w, cap.clone(), Vec::new(), &title, &style, pct_tail(pct), over);
        // Its ETR right before the number: on the first row where that row
        // still keeps the name ETR_NAME_ROOM cells and the card keeps its
        // exact shape ([`etr_tail`]); else on a row of its own under the
        // name ([`stat_card`]: 14 columns never have the room). The ETR is
        // always shown while the card has more than its one-row form.
        //
        // Which of the two is decided at the WIDEST the tail gets as the
        // clock runs ([`etr_tail`]'s probe: `~1h05`, an old `~42`), not at
        // this minute's text: `~10m` → `~9m` (or `42` → `~42`) never flips
        // the card between them, so its height holds from tick to tick.
        let etr = a.etr(k.now);
        let shape = |c: &Card| (c.forms.iter().map(Vec::len).collect::<Vec<_>>(), c.rough.clone());
        let inline = etr_tail(pct, etr, w.saturating_sub(dwidth(&cap.text))).and_then(|(tail, probe)| {
            let widest = card(w, cap.clone(), Vec::new(), &title, &style, probe.clone());
            (shape(&widest) == shape(&plain)).then(|| {
                // This minute's text, when it keeps that shape too (more
                // room: it nearly always does); else the probe's spacing.
                let with = card(w, cap.clone(), Vec::new(), &title, &style, tail);
                if shape(&with) == shape(&plain) {
                    with
                } else {
                    widest
                }
            })
        });
        let c = match (inline, pct, etr) {
            (Some(with), ..) => with,
            (None, Some(c), Some(e)) => match stat_card(w, cap.clone(), &title, &style, &plain, c, e) {
                Some(s) => {
                    stat = true;
                    s
                }
                None => plain,
            },
            _ => plain,
        };
        match doing {
            Some(v) => busy_card(w, &cap, v.word(), &title, &c),
            None => c,
        }
    };
    let go = Target::Go { win: a.window_id.clone(), session: a.session.clone() };
    let done = |row: Row| {
        let row = click(row.bg(bg), w, go.clone());
        if a.selected {
            sel_row(row)
        } else {
            row
        }
    };
    let mut it = It::of(c, class, urgency(a, k), &done);
    it.stat = stat;
    // (The rail's % row is only ever given back, [`rail_card`].)
    it.size = usize::from(!k.rail && if class == Class::Idle { level < 1 } else { level < LAST }).min(it.forms.len() - 1);
    // A stat card's name cut on its one line: at the level that gives every
    // idle card its two lines, its two-line name too (a live cut name comes
    // before an idle one; the next level sheds this row first, and [`fill`]
    // gives it back first).
    if stat && level < 1 && it.rough.get(1) == Some(&true) {
        it.size = 2.min(it.forms.len() - 1);
    }
    it.cover(a);
    it.forms.iter_mut().for_each(|f| f[0].anim = turns);
    // (A selected card is solid mauve whatever its state.)
    it.tint = hue.filter(|_| !k.rail && !a.selected).map(|h| (h, if mine { MINE_BG } else { PANEL }));
    it
}

/// The ink a stale % number takes on a compact card or the rail (a step
/// under the bold fresh one, readable on every state's tint).
const PCT_DIM: Hue = "overlay2";

/// COMPACT: a card's % done ([`crate::progress::Cell`]) as the first row's
/// right end: a space, then the number alone (`42`, `~42`, `?`, `⋯`:
/// [`pct_short`]); nothing without a cell.
fn pct_tail(pct: Option<crate::progress::Cell>) -> Vec<Seg> {
    pct.map_or_else(Vec::new, |c| vec![seg(" ", "text"), pct_short(c, PCT_DIM, 0)])
}

/// The cells a COMPACT card's first row keeps for its name before its ETR
/// is drawn ([`etr_tail`]).
const ETR_NAME_ROOM: usize = 6;

/// The cells an ETR ([`etr_seg`], its leading space with it) takes at its
/// widest under ten hours (` ~1h05`, ` +1h05`): what a COMPACT card plans
/// its first row for, whatever this minute's text ([`etr_tail`]).
const ETR_WIDEST: usize = 6;

/// The cells a working card's number ([`pct_short`]) plans for: an old
/// one's `~42` (fresh `42` turns old as the clock runs), `100`.
const PCT_WIDEST: usize = 3;

/// COMPACT: a working card's [`pct_tail`] with its ETR right before the
/// number (` ~12m 42`, [`etr_seg`]; ` +3m` peach once over: the number
/// keeps its column), when it has one and the first row still keeps
/// [`ETR_NAME_ROOM`] of its `room` cells (past the cap) for the name; None
/// otherwise. It is the first thing to go. → (the tail, the same tail
/// padded to its widest, [`ETR_WIDEST`] and [`PCT_WIDEST`]): the card
/// decides by the padded one, so a minute's tick (`~10m` → `~9m`) or a
/// number turning old never changes its shape. The room check is the
/// padded one's for the same reason.
fn etr_tail(pct: Option<crate::progress::Cell>, etr: Option<crate::progress::Etr>, room: usize) -> Option<(Vec<Seg>, Vec<Seg>)> {
    let (c, e) = (pct?, etr?);
    let es = etr_seg(c, e, PCT_DIM);
    let mut wide = es.clone();
    wide.text = format!("{:>1$}", es.text, ETR_WIDEST);
    let t = vec![es, seg(" ", "text"), pct_short(c, PCT_DIM, 0)];
    let probe = vec![wide, seg(" ", "text"), pct_short(c, PCT_DIM, PCT_WIDEST)];
    (room >= width(&probe) + ETR_NAME_ROOM).then_some((t, probe))
}

/// COMPACT: a working card whose first row has no room for its ETR: the
/// ETR and the number on a row of their own under the name, right-aligned
/// (`   ~12m 42`), so the name keeps its whole first row. Forms: `plain`'s
/// one row (the number alone at its end: what is left when rows run out,
/// `rough` so [`fill`] gives the row back first), then the name on one line
/// and on two, each with the stat row under it. None (`plain` stays) when
/// the card is too narrow for the stat row at its widest.
fn stat_card(w: usize, cap: Seg, name: &str, style: &dyn Fn(String) -> Seg, plain: &Card, c: crate::progress::Cell, e: crate::progress::Etr) -> Option<Card> {
    let stat = vec![etr_seg(c, e, PCT_DIM), seg(" ", "text"), pct_short(c, PCT_DIM, 0)];
    if w < ETR_WIDEST.max(width(&stat[..1])) + 1 + PCT_WIDEST.max(width(&stat[2..])) {
        return None;
    }
    let under = seg(" ".repeat(dwidth(&cap.text).min(w - width(&stat))), "text");
    let stat = Row::new(fit(w, vec![under], stat, None));
    let named = card(w, cap, Vec::new(), name, style, Vec::new());
    let mut out = Card { forms: vec![plain.forms[0].clone()], rough: vec![true] };
    for (rows, rough) in named.forms.into_iter().zip(named.rough).take(2) {
        let mut rows = rows;
        rows.push(stat.clone());
        out.forms.push(rows);
        out.rough.push(rough);
    }
    Some(out)
}

/// A RAIL card: its one row, and, when it has a % cell, a second form with
/// the number alone right-aligned under its cap (`under`: its edge cell
/// there). The rail's cells hold no more than the cap, so the number takes
/// a row of its own, and only a row the frame has to spare: the one-row
/// form is the card's (`rough`, so [`fill`] gives the row back first).
/// `blank` (a tab being parked, closed, ...): that row with no number in it,
/// so nothing below moves.
fn rail_card(row: Row, under: Seg, pct: Option<crate::progress::Cell>, w: usize, blank: bool) -> Card {
    let Some(c) = pct else { return Card::single(row) };
    let mut segs = vec![under];
    segs.extend((!blank).then(|| pct_short(c, PCT_DIM, w.saturating_sub(1))));
    let num = line(w, segs);
    Card { forms: vec![vec![row.clone()], vec![row, num]], rough: vec![true, false] }
}

/// How brightly the RAIL's NEEDS YOU row takes its state's colour: the
/// longer the wait (at the frame's clock), the brighter. Static: recomputed
/// per frame.
fn wait_tint(since: Option<i64>, now: f64) -> u8 {
    let waited = since.map_or(0.0, |s| (now - s as f64).max(0.0));
    match waited as i64 {
        0..60 => 8,
        60..300 => 12,
        300..900 => 17,
        900..3600 => 22,
        _ => 28,
    }
}

/// One NEEDS YOU card: the cap solid in its state's colour, every row on a
/// tint of it ([`It::tint`]), the name bold, on one line when it fits; no
/// wait, no glyph. The rail's a heavy rail on that colour over the canvas
/// ([`wait_tint`]). A click (as the full card's) acts on
/// the window that asks (a child the card stands in for: [`Need::target`]).
///
/// A KID's ask ([`Need::via`]: the parent's card wearing the child's
/// state) reads as the kid's: its own letter's cap when it has one, else
/// the parent's with the kid's place among the parent's asking kids as a
/// subscript (` f₁`, ` f₂`: `ord`); `↳` and the kid's task for a name (the
/// rail: `↳` for its edge). Two kids of one parent never look alike.
fn need_item(n: &Need, k: K, ord: usize, level: u8) -> It {
    let w = k.w;
    let a = &n.agent;
    let t = n.target();
    // (Being answered, parked, ...: its cap pulses, the verb for its name.)
    let doing = t.busy_at(k.now);
    let hue = if doing.is_some() { BUSY_HUE } else { a.cat.map_or(cat_hue(Cat::NeedsInput), |c| cat_word(a, c).hue) };
    let bg = k.rail.then(|| Ink::Mix(hue, wait_tint(a.since, k.now)));
    let (text, lettered) = match &n.via {
        Some(kid) if kid.letter.is_some() => (kid.letter.map_or_else(String::new, |l| l.cap()), true),
        Some(_) => {
            const SUB: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
            let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
            t.pop();
            t.push(SUB.get(ord).copied().unwrap_or('₊'));
            (t, a.letter.is_some())
        }
        None => (cap_text(a, k.rail), a.letter.is_some()),
    };
    let turns = doing.is_some() && !(lettered && k.armed);
    let cap = match () {
        _ if lettered && k.armed => block(text, ARMED.0, ARMED.1),
        _ if turns && !blink_on(k.now) && k.rail => quiet_cap(text, Ink::Pal(hue), Ink::Canvas),
        _ if turns && !blink_on(k.now) => bold(text, hue),
        _ => block(text, ink_on(Ink::Pal(hue)), hue),
    };
    let style = |t: String| bold(t, "text");
    // Its % done: an asking agent's last number, frozen. (Done: its colour
    // is its done mark, no `✓` beside it.)
    let pct = a.progress_cell(k.now).filter(|c| *c != crate::progress::Cell::Done);
    let (cap0, name) = (cap.clone(), short_title(a));
    // (Other asks of this tab behind it: ` +1`. The rail has no cell for it.)
    let tail = || {
        let mut v = if n.more > 0 { vec![bold(format!(" +{}", n.more), hue)] } else { Vec::new() };
        v.extend(pct_tail(pct));
        v
    };
    let c = match (&n.via, k.rail) {
        (Some(_), true) => rail_card(line(w, vec![bold("↳", hue), cap]), seg(" ", "text"), pct, w, doing.is_some()),
        (None, true) => rail_card(line(w, vec![seg(RAIL_HEAVY, hue), cap]), seg(RAIL_HEAVY, hue), pct, w, doing.is_some()),
        (Some(kid), false) => card(w, cap, vec![seg("↳ ", "sub")], &sanitize(kid.kid_title()), &style, tail()),
        (None, false) => card(w, cap, Vec::new(), &name, &style, tail()),
    };
    let c = match doing.filter(|_| !k.rail) {
        Some(v) => busy_card(w, &cap0, v.word(), &name, &c),
        None => c,
    };
    let go = Target::Go { win: t.window_id.clone(), session: t.session.clone() };
    let mut it = It::of(c, Class::Need, 0, &|row: Row| click(row.bg(bg), w, go.clone()));
    it.size = usize::from(!k.rail && level < LAST).min(it.forms.len() - 1);
    it.tint = (!k.rail).then_some((hue, PANEL));
    it.forms.iter_mut().for_each(|f| f[0].anim = turns);
    it
}

/// A block's LABEL, its first row: ` text` in `ink`, plain, on the block's
/// panel. No rule glyphs: the gap above the block is the separation.
fn label_row(w: usize, text: &str, ink: Hue) -> Row {
    line(w, vec![seg(format!(" {text}"), ink)])
}

/// NEEDS YOU's label (` needs you`): red while a failure waits, else
/// yellow.
fn needs_header(view: &ViewModel, w: usize) -> Row {
    let failed = view.needs.iter().any(|x| x.agent.cat == Some(Cat::Failed));
    label_row(w, "needs you", if failed { cat_hue(Cat::Failed) } else { cat_hue(Cat::NeedsInput) })
}

/// PINNED's label (` pinned`, dim).
fn pinned_header(w: usize) -> Row {
    label_row(w, "pinned", QUIET)
}

/// KEPT's label (` kept`, dim; peach while any asks).
fn kept_header(w: usize, asking: bool) -> Row {
    label_row(w, "kept", if asking { BACK_HUE } else { QUIET })
}

/// One KEPT agent: its card as a pin's ([`agent_item`], no digit: a kept
/// tab has none). One that ASKS "still need this?" is peach (its card's
/// tint; the rail, its row) and a click its question's menu
/// ([`Target::Kept`]) instead of the tab.
fn kept_item(a: &Agent, k: K, space: Ink, level: u8, asking: bool) -> It {
    let mut it = agent_item(a, k, space, None, level);
    it.urgency = it.urgency.min(1);
    if asking {
        let ask = Target::Kept(a.window_id.clone());
        for r in it.forms.iter_mut().flatten() {
            for (_, _, t) in r.targets.iter_mut().filter(|(_, _, t)| matches!(t, Target::Go { .. })) {
                *t = ask.clone();
            }
            if k.rail {
                r.bg = Some(Ink::Mix(BACK_HUE, 14));
            }
        }
        if !k.rail && it.tint.is_none() {
            it.tint = Some((BACK_HUE, PANEL));
        }
    }
    it
}

/// The TOP block's two sections (PINNED, then KEPT) into `out`, the idle
/// ones of each folded as a space's (`fold_row`: the view's own fold line).
/// `others`: anything else is listed (a section's label shows only then, or
/// beside the other section).
#[allow(clippy::too_many_arguments)]
fn top_items(view: &ViewModel, k: K, level: u8, deco: bool, pins: &[&Agent], kept: &[&Agent], others: bool,
    foldable: &dyn Fn(&Agent) -> bool, ink: &dyn Fn(&Agent) -> Ink, fold_row: &dyn Fn(&[&Agent]) -> Row) -> Vec<It> {
    let mut out = Vec::new();
    let pin = |a: &Agent| {
        let mut it = agent_item(a, k, ink(a), a.pin_key.filter(|&d| d > 0), level);
        it.urgency = it.urgency.min(1);
        it
    };
    let asks = |a: &Agent| a.kept_asking(k.now, view.kept_ask);
    let keep = |a: &Agent| kept_item(a, k, ink(a), level, asks(a));
    for (list, is_kept) in [(pins, false), (kept, true)] {
        if list.is_empty() {
            continue;
        }
        // (An asking kept card never folds: it waits for an answer.)
        let foldable = |a: &Agent| foldable(a) && !(is_kept && asks(a));
        let folds = list.iter().filter(|a| foldable(a)).count() >= 2;
        let idle: Vec<&Agent> = list.iter().copied().filter(|a| folds && foldable(a)).collect();
        let beside = if is_kept { !pins.is_empty() } else { !kept.is_empty() };
        if !k.rail && (others || beside) {
            let head = if is_kept { kept_header(k.w, list.iter().any(|a| asks(a))) } else { pinned_header(k.w) };
            out.push(It::deco(head, deco).pinned());
        }
        let item = |a: &Agent| if is_kept { keep(a) } else { pin(a) };
        for a in list.iter().filter(|a| !(folds && foldable(a))) {
            out.push(item(a).pinned());
        }
        if !idle.is_empty() {
            let mut it = It::new(fold_row(&idle), 3, idle.len());
            it.unfold = idle.iter().map(|a| item(a)).collect();
            out.push(it.pinned());
        }
    }
    out
}

/// A space's HEADER, the first row of its block (COMPACT only, 2+ spaces
/// shown): its number in the cap column (` 1 `), bold in its colour, then
/// its name in bold `text` in every other cell (`creating…`, dim and
/// italic, for a pending one). The client's space's number is a SOLID cap
/// in its colour with dark ink, as its dock cap (red while the prefix is
/// armed). A name too long for the cells has two forms: one row, clipped
/// with `…`; two, broken at a hyphen or a space ([`wrap2`]), the rest
/// under the name. A click on either row goes to its home.
fn space_header(sp: &Space, k: K) -> Card {
    let w = k.w;
    let c = space_colour(sp);
    let num = format!(" {} ", space_num(sp));
    let cap = if sp.is_current {
        let chip = chip_colour(sp, k.prefix);
        block(num, ink_on(chip), chip)
    } else {
        bold(num, name_ink(c))
    };
    let row = |lead: Seg, name: Seg| click(line(w, vec![lead, name]), w, space_target(sp));
    if sp.pending.is_some() {
        return Card::single(row(cap, italic(CREATING, "overlay2")));
    }
    let name = sanitize(&sp.name);
    let room = w.saturating_sub(dwidth(&cap.text));
    let one = row(cap.clone(), bold(name.clone(), "text"));
    if dwidth(&name) <= room {
        return Card::single(one);
    }
    let (mut lines, rough) = wrap2(&name, room, room);
    lines.resize(2, String::new());
    let under = seg(" ".repeat(dwidth(&cap.text)), "text");
    let two = vec![row(cap, bold(lines.remove(0), "text")), row(under, bold(lines.remove(0), "text"))];
    Card { forms: vec![vec![one], two], rough: vec![true, rough] }
}

/// A shell's cap (2 cells): the bare letter, quiet ([`IDLE_INK`], no fill);
/// the client's own solid lavender ("you are here"); ⌥W armed, inverted; in
/// prefix v's selection solid mauve; back from a snooze ([`marked`]) solid
/// PEACH ([`BACK_HUE`]), an active card's look in the alarm's colour; being
/// parked, closed, ... pulsing in [`BUSY_HUE`], as an agent's cap. The
/// rail's: a 3-cell cap, a quiet tint over the shells' strip.
fn shell_cap(s: &Agent, k: K, space: Ink) -> Seg {
    let text = if k.rail { s.letter.map_or_else(|| " · ".to_string(), |l| l.cap()) } else { small_text(s) };
    if s.selected {
        block(text, "crust", "mauve")
    } else if k.armed && s.letter.is_some() {
        block(text, ARMED.0, ARMED.1)
    } else if s.busy_at(k.now).is_some() {
        match blink_on(k.now) {
            true => block(text, ink_on(Ink::Pal(BUSY_HUE)), BUSY_HUE),
            false if k.rail => quiet_cap(text, Ink::Pal(BUSY_HUE), Ink::Pal(TERM_BG)),
            false => bold(text, BUSY_HUE),
        }
    } else if own(s, k.cx) {
        block(text, ink_on(Ink::Pal(MINE_HUE)), MINE_HUE)
    } else if marked(s) {
        block(text, ink_on(Ink::Pal(BACK_HUE)), BACK_HUE)
    } else if k.rail {
        quiet_cap(text, space, Ink::Pal(TERM_BG))
    } else if k.inbox {
        seg(text, name_ink(space))
    } else {
        seg(text, IDLE_INK)
    }
}

/// A run of caps after a lead cell (`❯` for shells, `○` for folded idle
/// agents) on one row, each cap its own target; `+K` (dim) for the caps
/// that do not fit, a click on it `more`; the lead's click `lead_t`.
fn caps_row(w: usize, lead: Seg, lead_t: Option<Target>, caps: Vec<(Seg, Target)>, more_t: Target) -> Row {
    let n = caps.len();
    let mut segs = vec![lead];
    let mut x = width(&segs);
    let mut spans: Vec<(usize, usize, Target)> = lead_t.into_iter().map(|t| (0, x, t)).collect();
    for (i, (cap, t)) in caps.into_iter().enumerate() {
        let cw = dwidth(&cap.text);
        let rest = n - i - 1;
        let more = if rest > 0 { dwidth(&format!("+{rest}")) } else { 0 };
        if x + cw + more > w {
            let text = format!("+{}", n - i);
            spans.push((x, x + dwidth(&text), more_t));
            segs.push(seg(text, "overlay2"));
            break;
        }
        spans.push((x, x + cw, t));
        segs.push(cap);
        x += cw;
    }
    let mut row = line(w, segs);
    for (a, b, t) in spans {
        hit(&mut row, a, b, w, t);
    }
    row
}

/// A space's shells: COMPACT one row of 2-cell caps in its block (on the
/// panel), a dim `❯` first; RAIL one row each (a green `❯` and the cap) on
/// the shells' strip ([`TERM_BG`]).
fn shell_rows(shells: &[&Agent], k: K, space: Ink) -> Vec<Row> {
    let target = |s: &Agent| Target::Shell { win: s.window_id.clone(), session: s.session.clone() };
    if k.rail {
        let term = Some(Ink::Pal(TERM_BG));
        let row = |s: &&Agent| click(line(k.w, vec![bold("❯", "green"), shell_cap(s, k, space)]).bg(term), k.w, target(s));
        return shells.iter().map(|s| pulsing(row(s), &[s], k)).collect();
    }
    let caps = shells.iter().map(|s| (shell_cap(s, k, space), target(s))).collect();
    vec![pulsing(caps_row(k.w, seg("❯", QUIET), None, caps, Target::Menu(Some("all"))), shells, k)]
}

/// `row` of `shells`' caps, animated while one of them pulses.
fn pulsing(mut row: Row, shells: &[&Agent], k: K) -> Row {
    row.anim = shells.iter().any(|s| s.busy_at(k.now).is_some());
    row
}

/// A count row (the rail's folds): `lead` and the count on a dim cap.
fn count_row(w: usize, lead: Seg, n: usize, bg: Ink) -> Row {
    line(w, vec![lead, on(format!(" {n} "), "sub", "surface0")]).bg(Some(bg))
}

/// Idle agents folded (short of rows, or a dormant space): COMPACT a dim
/// `○` and their 2-cell caps (bare letters, quiet: [`IDLE_INK`]), each
/// going to its agent; RAIL `○` and how many (the menu's idle tab).
/// Stands for all of them.
fn fold_row(idle: &[&Agent], k: K) -> Row {
    let lead = seg(Cat::Idle.glyph(), "overlay");
    let row = if k.rail {
        click(count_row(k.w, lead, idle.len(), Ink::Canvas).bg(None), k.w, Target::Menu(Some("idle")))
    } else {
        let cap = |a: &Agent| if k.armed && a.letter.is_some() { block(small_text(a), ARMED.0, ARMED.1) } else { seg(small_text(a), IDLE_INK) };
        let caps = idle.iter().map(|a| (cap(a), Target::Go { win: a.window_id.clone(), session: a.session.clone() })).collect();
        caps_row(k.w, lead, Some(Target::Menu(Some("idle"))), caps, Target::Menu(Some("idle")))
    };
    row.covering(idle.iter().copied())
}

/// `+N` (`+N more` in compact): the `n` agents (and shells) nothing had
/// room for, the rows' `covers` standing for them (the menu's All tab).
fn more_row(w: usize, rail: bool, covers: Vec<(String, String)>, n: usize) -> Row {
    let text = if rail { format!("+{n}") } else { format!(" +{n} more") };
    let mut row = click(line(w, vec![seg(text, "overlay2")]), w, Target::Menu(Some("all")));
    row.covers = covers;
    row.bg((!rail).then_some(Ink::Pal(PANEL)))
}

/// Active scope's dormant spaces, counted (` …2 quiet`; the rail `…2`): a
/// click is the scope's next step.
fn quiet_row(quiet: &[&Space], k: K) -> Row {
    let n = quiet.len();
    let text = if k.rail { format!("…{n}") } else { format!(" …{n} quiet") };
    click(line(k.w, vec![seg(text, "overlay2")]), k.w, Target::Scope).covering(quiet.iter().flat_map(|g| g.agents.iter()))
}

// ---------------------------------------------------------------- the body

/// What a body item is, for the order rows come back in ([`fill`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    /// A NEEDS YOU card.
    Need,
    /// An agent card with a state (working, done, paused, the client's
    /// own...).
    Live,
    /// An idle agent's card.
    Idle,
    /// A block's header (a space's, PINNED's label, NEEDS YOU's).
    Deco,
    /// The blank row between two blocks.
    Gap,
    /// A fold, a shells row, the quiet line.
    Other,
}

/// One thing in NEEDS YOU or the agents section: its forms (a card's one,
/// two or three lines, a space's header one or two; anything else its one
/// row) and which is drawn, how soon it gives way ([`urgency`]), how many
/// things a `+N` counts for it when it goes (its agent, a fold's every one,
/// a shells row's shells; a header or a gap none); a fold's agents as
/// one-line cards (opened when room allows).
struct It {
    forms: Vec<Vec<Row>>,
    /// Per form: it shows the name clipped or broken mid-word.
    rough: Vec<bool>,
    size: usize,
    shown: bool,
    class: Class,
    urgency: u8,
    count: usize,
    unfold: Vec<It>,
    /// An ACTIVE card (COMPACT): its state's colour and what it is tinted
    /// over ([`zebra`] paints its rows).
    tint: Option<(Hue, Hue)>,
    /// A working card's [`stat_card`]: its form 1 is the name on ONE line
    /// over the stat row, so a cut name there is a live card's cut name
    /// ([`fill`] gives it its two-line form first).
    stat: bool,
}

impl It {
    fn new(row: Row, urgency: u8, count: usize) -> It {
        It { forms: vec![vec![row]], rough: vec![false], size: 0, shown: true, class: Class::Other, urgency, count, unfold: Vec::new(), tint: None, stat: false }
    }

    /// A header, drawn when `shown`.
    fn deco(row: Row, shown: bool) -> It {
        It { shown, class: Class::Deco, ..It::new(row, 3, 0) }
    }

    /// The gap between two blocks, drawn when `shown`.
    fn gap(w: usize, shown: bool) -> It {
        It { shown, class: Class::Gap, ..It::new(gap(w), 3, 0) }
    }

    /// Every row with no background of its own (and its unfolded cards')
    /// on the block's panel.
    fn on_panel(mut self) -> It {
        for r in self.forms.iter_mut().flatten().filter(|r| r.bg.is_none()) {
            r.bg = Some(Ink::Pal(PANEL));
        }
        self.unfold = self.unfold.into_iter().map(It::on_panel).collect();
        self
    }

    /// A card's forms, each row through `done` (its background, its click).
    fn of(c: Card, class: Class, urgency: u8, done: &dyn Fn(Row) -> Row) -> It {
        let forms = c.forms.into_iter().map(|f| f.into_iter().map(done).collect()).collect();
        It { forms, rough: c.rough, class, urgency, count: 1, size: 0, shown: true, unfold: Vec::new(), tint: None, stat: false }
    }

    /// The rows it takes as drawn.
    fn height(&self) -> usize {
        if self.shown {
            self.forms[self.size].len()
        } else {
            0
        }
    }

    /// The rows as drawn.
    fn rows(mut self) -> Vec<Row> {
        if self.shown {
            self.forms.swap_remove(self.size)
        } else {
            Vec::new()
        }
    }

    /// Its one-line row.
    fn first(mut self) -> Row {
        self.forms.swap_remove(0).swap_remove(0)
    }

    /// Its first row (in every form) stands for `a`.
    fn cover(&mut self, a: &Agent) {
        for f in &mut self.forms {
            let r = std::mem::take(&mut f[0]);
            f[0] = r.covering([a]);
        }
    }

    /// Part of the PINNED block.
    fn pinned(mut self) -> It {
        for r in self.forms.iter_mut().flatten() {
            r.pinned = true;
        }
        self.unfold = self.unfold.into_iter().map(It::pinned).collect();
        self
    }

    /// One form bigger, when it has one: the rows that costs.
    fn grow_cost(&self) -> Option<usize> {
        let next = self.forms.get(self.size + 1)?;
        Some(next.len() - self.forms[self.size].len())
    }
}

/// The overflow ladder's last whole step ([`body`]); past it rows are cut.
const LAST: u8 = 5;

/// The ladder's steps ([`body`]): from this level the gap rows are gone,
/// the headers, and the idle agents fold.
const NO_GAPS: u8 = 2;
const NO_HEADS: u8 = 3;
const FOLDS: u8 = 4;

/// NEEDS YOU and the agents section at overflow `level`, roomiest first:
/// 0 every card on two lines that needs them (a long space name too), the
/// headers, a gap row between blocks; 1 the idle cards (and the headers)
/// one line; 2 no gaps; 3 no headers; 4 the idle agents folded (2+ in a
/// space, the pins too); 5 every card one line. COMPACT, the agents come
/// as BLOCKS (PINNED, each space, the quiet line), every row on the panel,
/// a [`Class::Gap`] item between two. An agent NEEDS YOU shows is listed
/// nowhere else (density): its card there stands for it ([`Row::covers`]);
/// its space keeps its shells (and its header).
fn body(view: &ViewModel, k: K, level: u8) -> (Vec<It>, Vec<It>) {
    if k.inbox {
        return inbox_body(view, k, level);
    }
    let (gaps, deco, fold) = (level < NO_GAPS, level < NO_HEADS, level >= FOLDS);
    // (A kid's ask: its place among its parent's asking kids, from 1.)
    let ord = |y: usize| view.needs[..y].iter().filter(|m| m.via.is_some() && m.agent.window_id == view.needs[y].agent.window_id).count() + 1;
    // THE BANDS ([`crate::bands`], by space): NEEDS YOU, PINNED, the space
    // bands, the quiet line.
    let bs = bands(view, View::Spaces, k.cx.rules());
    let need_list: &[Need] = bs.iter().find_map(|b| if let Band::NeedsYou(n) = b { Some(*n) } else { None }).unwrap_or(&[]);
    let mut needs: Vec<It> = need_list.iter().enumerate().map(|(y, n)| need_item(n, k, ord(y), level)).collect();
    // (An asking desk tab: NEEDS YOU is its place, its card there covers
    // it; DESK never lists it.)
    for (y, n) in need_list.iter().enumerate() {
        if n.via.is_none() && view.desk.iter().any(|d| d.window_id == n.agent.window_id) {
            needs[y].cover(&n.agent);
        }
    }
    let dcards: Vec<BandCard> = cards_of(&bs, BandKind::Desk).into_iter().copied().collect();
    // A card with its OWN entry in NEEDS YOU ([`BandCard::need`]: not a kid's
    // ask its card stands in for; by window id, a window linked into two
    // spaces being one agent, as the pins go) is listed there only: its
    // card there covers it (its kids too).
    let mut taken = |c: &BandCard| match c.need {
        Some(y) => {
            needs[y].cover(c.agent);
            true
        }
        None => false,
    };
    // (The compact body draws no bare space: nothing under its header.)
    let groups: Vec<&SpaceBand> = space_bands(&bs).into_iter().filter(|b| !b.bare()).collect();
    let quiet = quiet_spaces(&bs);
    // (An idle agent with a fresh finished turn stays out of the fold, as
    // in a space's own split, [`split_idle`]: the same rule for the pins;
    // so does one back from a snooze, [`marked`].)
    let foldable = |a: &Agent| fold && a.cat == Some(Cat::Idle) && !own(a, k.cx) && !super::stays(a) && a.busy_at(k.now).is_none();
    let mut blocks: Vec<Vec<It>> = Vec::new();
    let mut out = Vec::new();
    // PINNED first, then KEPT (the idle ones of each folded like a space's).
    let pins: Vec<&Agent> = cards_of(&bs, BandKind::Pins).into_iter().filter(|c| !taken(*c)).map(|c| c.agent).collect();
    let kept: Vec<&Agent> = cards_of(&bs, BandKind::Kept).into_iter().filter(|c| !taken(*c)).map(|c| c.agent).collect();
    let others = !(groups.is_empty() && quiet.is_empty() && dcards.is_empty());
    out.extend(top_items(view, k, level, deco, &pins, &kept, others, &foldable, &|a| space_ink(view, a), &|idle| fold_row(idle, k)));
    blocks.push(std::mem::take(&mut out));
    // DESK, the first group ([`desk_block`]).
    let alone = pins.is_empty() && kept.is_empty() && groups.is_empty() && quiet.is_empty();
    blocks.push(desk_block(view, k, level, &dcards, !alone));
    let heads = !k.rail && groups.len() > 1;
    for b in groups {
        let sp = b.space;
        let ink = space_colour(sp);
        if heads {
            // (Its name on two rows, where it needs them, with the idle
            // cards': level 0.)
            let mut it = It::of(space_header(sp, k), Class::Deco, 3, &|row| row);
            it.count = 0;
            it.shown = deco;
            it.size = usize::from(level < 1).min(it.forms.len() - 1);
            out.push(it);
        }
        let asleep = b.dormant;
        let (shown, idle) = if asleep { (Vec::new(), b.cards.iter().collect()) } else { split_idle_by(&b.cards, |c| c.agent, fold, k.cx) };
        for c in shown {
            if !taken(c) {
                out.push(agent_item(c.agent, k, ink, None, level));
            }
        }
        let idle: Vec<&Agent> = idle.into_iter().filter(|c| !taken(*c)).map(|c| c.agent).collect();
        if !idle.is_empty() {
            let mut it = It::new(fold_row(&idle, k), 3, idle.len());
            if !asleep {
                it.unfold = idle.iter().map(|a| agent_item(a, k, ink, None, level)).collect();
            }
            out.push(it);
        }
        let shells: Vec<&Agent> = b.shells.iter().map(|c| c.agent).collect();
        if k.rail && fold && shells.len() >= 2 {
            let row = click(count_row(k.w, bold("❯", "green"), shells.len(), Ink::Pal(TERM_BG)), k.w, space_target(sp));
            out.push(It::new(row, 3, shells.len()));
        } else if k.rail {
            out.extend(shell_rows(&shells, k, ink).into_iter().map(|row| It::new(row, 3, 1)));
        } else if !shells.is_empty() {
            out.extend(shell_rows(&shells, k, ink).into_iter().map(|row| It::new(row, 3, shells.len())));
        }
        blocks.push(std::mem::take(&mut out));
    }
    if !quiet.is_empty() {
        let n = quiet.iter().map(|g| g.agents.len()).sum();
        blocks.push(vec![It::new(quiet_row(&quiet, k), 3, n)]);
    }
    if !k.rail && !view.needs.is_empty() {
        needs.insert(0, It::deco(needs_header(view, k.w), deco));
    }
    if k.rail {
        return (needs, blocks.into_iter().flatten().collect());
    }
    // The blocks, a gap between two; every row on the panel.
    for b in blocks.into_iter().filter(|b| !b.is_empty()) {
        if !out.is_empty() {
            out.push(It::gap(k.w, gaps));
        }
        out.extend(b.into_iter().map(It::on_panel));
    }
    (needs.into_iter().map(It::on_panel).collect(), out)
}

/// [`body`] in the INBOX view ([`crate::bands::View::Inbox`]: every space,
/// by state, no space headers): NEEDS YOU as today; then the blocks PINNED
/// (as today), WORKING (its label ` working`, then its cards, oldest turn
/// first), OPEN (` open`, its idle cards newest return first; at
/// [`FOLDS`] two or more fold into one `○` row of caps, opened again where
/// rows allow) and the SHELLS (one row of caps; the rail, one row each).
/// Every quiet letter (an idle card's, a shell's, a fold's) is in its
/// SPACE's colour ([`K::inbox`]): the one thing that says where it lives
/// at this width. Short of rows the ladder is [`choose`]'s: OPEN's cards
/// and the shells (less urgent: [`urgency`]) give way before WORKING's.
fn inbox_body(view: &ViewModel, k: K, level: u8) -> (Vec<It>, Vec<It>) {
    let (gaps, deco, fold) = (level < NO_GAPS, level < NO_HEADS, level >= FOLDS);
    let ord = |y: usize| view.needs[..y].iter().filter(|m| m.via.is_some() && m.agent.window_id == view.needs[y].agent.window_id).count() + 1;
    let bs = bands(view, View::Inbox, k.cx.rules());
    let mut needs: Vec<It> = view.needs.iter().enumerate().map(|(y, n)| need_item(n, k, ord(y), level)).collect();
    // (A pin with its own NEEDS YOU entry is listed there only, as in the
    // by-space body: its card there covers it. WORKING and OPEN never hold
    // one: NEEDS YOU is its place.)
    let mut taken = |c: &BandCard| match c.need {
        Some(y) => {
            needs[y].cover(c.agent);
            true
        }
        None => false,
    };
    let pins: Vec<&Agent> = cards_of(&bs, BandKind::Pins).into_iter().filter(|c| !taken(*c)).map(|c| c.agent).collect();
    let kept: Vec<&Agent> = cards_of(&bs, BandKind::Kept).into_iter().filter(|c| !taken(*c)).map(|c| c.agent).collect();
    // Every other agent asking: NEEDS YOU is its place, its card covers it.
    for (y, n) in view.needs.iter().enumerate() {
        if n.via.is_none() && !view.pinned.iter().any(|p| p.window_id == n.agent.window_id) {
            needs[y].cover(&n.agent);
        }
    }
    let working = cards_of(&bs, BandKind::Working);
    let open = cards_of(&bs, BandKind::Open);
    let shells: Vec<&Agent> = cards_of(&bs, BandKind::Shells).into_iter().map(|c| c.agent).collect();
    let dcards: Vec<BandCard> = cards_of(&bs, BandKind::Desk).into_iter().copied().collect();
    let ink = |a: &Agent| space_ink(view, a);
    let foldable = |a: &Agent| fold && a.cat == Some(Cat::Idle) && !own(a, k.cx) && !super::stays(a) && a.busy_at(k.now).is_none();
    let mut blocks: Vec<Vec<It>> = Vec::new();
    let mut out = Vec::new();
    // PINNED, then KEPT, as in the by-space body.
    let others = !(working.is_empty() && open.is_empty() && shells.is_empty() && dcards.is_empty());
    out.extend(top_items(view, k, level, deco, &pins, &kept, others, &foldable, &ink, &|idle| inbox_fold(idle, k, &ink)));
    blocks.push(std::mem::take(&mut out));
    // DESK ([`desk_block`]): outside WORKING and OPEN.
    let alone = pins.is_empty() && kept.is_empty() && working.is_empty() && open.is_empty() && shells.is_empty();
    blocks.push(desk_block(view, k, level, &dcards, !alone));
    // WORKING.
    if !working.is_empty() {
        if !k.rail {
            out.push(It::deco(label_row(k.w, "working", QUIET), deco));
        }
        out.extend(working.iter().map(|c| agent_item(c.agent, k, ink(c.agent), None, level)));
        blocks.push(std::mem::take(&mut out));
    }
    // OPEN.
    if !open.is_empty() {
        if !k.rail {
            out.push(It::deco(label_row(k.w, "open", QUIET), deco));
        }
        let (shown, idle) = split_idle_by(&open, |c| c.agent, fold, k.cx);
        out.extend(shown.into_iter().map(|c| agent_item(c.agent, k, ink(c.agent), None, level)));
        let idle: Vec<&Agent> = idle.into_iter().map(|c| c.agent).collect();
        if !idle.is_empty() {
            let mut it = It::new(inbox_fold(&idle, k, &ink), 3, idle.len());
            it.unfold = idle.iter().map(|a| agent_item(a, k, ink(a), None, level)).collect();
            out.push(it);
        }
        blocks.push(std::mem::take(&mut out));
    }
    // The SHELLS, every space's.
    if !shells.is_empty() {
        let target = |s: &Agent| Target::Shell { win: s.window_id.clone(), session: s.session.clone() };
        if k.rail && fold && shells.len() >= 2 {
            let row = click(count_row(k.w, bold("❯", "green"), shells.len(), Ink::Pal(TERM_BG)), k.w, Target::Menu(Some("all")));
            out.push(It::new(row.covering(shells.iter().copied()), 3, shells.len()));
        } else if k.rail {
            out.extend(shells.iter().map(|s| It::new(shell_rows(&[s], k, ink(s)).remove(0).covering([*s]), 3, 1)));
        } else {
            let caps = shells.iter().map(|s| (shell_cap(s, k, ink(s)), target(s))).collect();
            let row = pulsing(caps_row(k.w, seg("❯", QUIET), None, caps, Target::Menu(Some("all"))), &shells, k);
            out.push(It::new(row.covering(shells.iter().copied()), 3, shells.len()));
        }
        blocks.push(std::mem::take(&mut out));
    }
    if !k.rail && !view.needs.is_empty() {
        needs.insert(0, It::deco(needs_header(view, k.w), deco));
    }
    if k.rail {
        return (needs, blocks.into_iter().flatten().collect());
    }
    for b in blocks.into_iter().filter(|b| !b.is_empty()) {
        if !out.is_empty() {
            out.push(It::gap(k.w, gaps));
        }
        out.extend(b.into_iter().map(It::on_panel));
    }
    (needs.into_iter().map(It::on_panel).collect(), out)
}

/// The ladder's level from which DESK folds ([`desk_block`]): the first
/// step, before the idle cards fold or any other card loses a line.
const DESK_FOLDS: u8 = 1;

/// How soon a desk row gives way when rows run out (the higher, the
/// sooner): before any other row ([`urgency`]'s 0-3): desk tabs are the
/// most disposable rows there are.
const DESK_URGENCY: u8 = 4;

/// DESK ([`crate::bands::Band::Desk`], `super::desk`) as a block, both
/// views: its label (` desk`, dim, as ` working`) where it is not all there
/// is (`label`; never in the rail), then each desk tab on ONE line (its
/// card's first form, wherever its name is cut), the least urgent rows of
/// all but the client's own ([`DESK_URGENCY`]); from [`DESK_FOLDS`] on,
/// two or more of them (never the client's own) fold into one `+` row of
/// caps, opened again where rows allow ([`fill`]). An asking one is in
/// NEEDS YOU, never here.
fn desk_block(view: &ViewModel, k: K, level: u8, cards: &[BandCard], label: bool) -> Vec<It> {
    let mut out = Vec::new();
    if cards.is_empty() {
        return out;
    }
    if label && !k.rail {
        out.push(It::deco(label_row(k.w, "desk", QUIET), level < NO_HEADS));
    }
    let ink = |a: &Agent| space_ink(view, a);
    let one = |a: &Agent| {
        let mut it = agent_item(a, k, ink(a), None, level);
        it.forms.truncate(1);
        it.rough.truncate(1);
        it.size = 0;
        if !own(a, k.cx) {
            it.urgency = DESK_URGENCY;
        }
        it
    };
    let foldable = |a: &Agent| level >= DESK_FOLDS && !own(a, k.cx) && a.busy_at(k.now).is_none();
    let folds = cards.iter().filter(|c| foldable(c.agent)).count() >= 2;
    out.extend(cards.iter().filter(|c| !(folds && foldable(c.agent))).map(|c| one(c.agent)));
    if folds {
        let gone: Vec<&Agent> = cards.iter().map(|c| c.agent).filter(|a| foldable(a)).collect();
        let mut it = It::new(desk_fold(&gone, k, &ink), DESK_URGENCY, gone.len());
        it.unfold = gone.iter().map(|a| one(a)).collect();
        out.push(it);
    }
    out
}

/// DESK's folded row: COMPACT a dim `+` and the caps (each a click to its
/// tab; the letters in the space's colour in the inbox, quiet in the
/// by-space view, as an idle fold's); RAIL `+` and how many. Stands for all
/// of them; elsewhere a click opens the menu's All tab.
fn desk_fold(gone: &[&Agent], k: K, ink: &dyn Fn(&Agent) -> Ink) -> Row {
    let lead = seg("+", QUIET);
    if k.rail {
        return click(count_row(k.w, lead, gone.len(), Ink::Canvas).bg(None), k.w, Target::Menu(Some("all"))).covering(gone.iter().copied());
    }
    let cap = |a: &Agent| match () {
        _ if k.armed && a.letter.is_some() => block(small_text(a), ARMED.0, ARMED.1),
        _ if k.inbox => seg(small_text(a), name_ink(ink(a))),
        _ => seg(small_text(a), IDLE_INK),
    };
    let caps = gone.iter().map(|a| (cap(a), Target::Go { win: a.window_id.clone(), session: a.session.clone() })).collect();
    caps_row(k.w, lead, Some(Target::Menu(Some("all"))), caps, Target::Menu(Some("all"))).covering(gone.iter().copied())
}

/// Idle agents folded in the inbox ([`fold_row`]'s look): COMPACT a dim `○`
/// and their caps, each letter in its own space's colour; the RAIL `○` and
/// how many. Stands for all of them.
fn inbox_fold(idle: &[&Agent], k: K, ink: &dyn Fn(&Agent) -> Ink) -> Row {
    if k.rail {
        return fold_row(idle, k);
    }
    let lead = seg(Cat::Idle.glyph(), "overlay");
    let cap = |a: &Agent| if k.armed && a.letter.is_some() { block(small_text(a), ARMED.0, ARMED.1) } else { seg(small_text(a), name_ink(ink(a))) };
    let caps = idle.iter().map(|a| (cap(a), Target::Go { win: a.window_id.clone(), session: a.session.clone() })).collect();
    caps_row(k.w, lead, Some(Target::Menu(Some("idle"))), caps, Target::Menu(Some("idle"))).covering(idle.iter().copied())
}

/// The rows a level left over (`left`) given back, most useful first: NEEDS
/// YOU's and the live cards whose name is cut on two lines; the folds
/// opened into one-line
/// cards (top first, each where all its agents fit); the headers (all or
/// none); the idle cards on two lines; a long space name on two; then any
/// card whose two lines still cut its name (or break a word) on three. So
/// no row is left blank while a name is cut that more rows would show (the
/// gap rows aside, while they show: [`choose`] takes theirs first, and
/// gives them back last). → the rows still left.
fn fill(needs: &mut [It], agents: &mut Vec<It>, mut left: usize) -> usize {
    // Each item `pick`s takes its form `to` where that fits, top first.
    let grow = |needs: &mut [It], agents: &mut [It], to: usize, pick: &dyn Fn(&It) -> bool, left: &mut usize| {
        for it in needs.iter_mut().chain(agents.iter_mut()) {
            match it.grow_cost() {
                Some(c) if it.shown && it.size + 1 == to && c <= *left && pick(it) => {
                    it.size = to;
                    *left -= c;
                }
                _ => {}
            }
        }
    };
    for rough in [true, false] {
        grow(needs, agents, 1, &|i| i.class == Class::Need && i.rough[0] == rough, &mut left);
        grow(needs, agents, 1, &|i| i.class == Class::Live && i.rough[0] == rough, &mut left);
        // A working stat card's name cut on its one line ([`It::stat`]):
        // a live card's cut name too, so before the folds and idle cards.
        if rough {
            grow(needs, agents, 2, &|i| i.class == Class::Live && i.stat && i.rough.get(1) == Some(&true), &mut left);
        }
    }
    let mut y = 0;
    while y < agents.len() {
        let n = agents[y].unfold.len();
        if n > 0 && n - 1 <= left {
            left -= n - 1;
            let open = std::mem::take(&mut agents[y].unfold);
            agents.splice(y..=y, open);
            y += n;
        } else {
            y += 1;
        }
    }
    let head = |i: &It| i.class == Class::Deco && !i.shown;
    let hidden = needs.iter().chain(agents.iter()).filter(|i| head(i)).count();
    if hidden > 0 && hidden <= left {
        needs.iter_mut().chain(agents.iter_mut()).filter(|i| i.class == Class::Deco).for_each(|i| i.shown = true);
        left -= hidden;
    }
    grow(needs, agents, 1, &|i| i.class == Class::Idle, &mut left);
    grow(needs, agents, 1, &|i| i.class == Class::Deco, &mut left);
    grow(needs, agents, 2, &|_| true, &mut left);
    left
}

/// The ACTIVE cards' colour: every row of each (all its forms) on its
/// state's colour at one of [`TINTS`] over what it sits on, the strengths
/// alternating from card to card down the frame (`n` counts them, across
/// NEEDS YOU and the agents), so two neighbours never share one. Idle
/// cards, headers and gaps are not counted: whatever stands between two
/// active cards, they differ.
fn zebra(items: &mut [It], n: &mut usize) {
    for it in items.iter_mut().filter(|i| i.shown) {
        let Some((hue, under)) = it.tint else { continue };
        let bg = over(Ink::Pal(hue), TINTS[*n % 2], Ink::Pal(under));
        *n += 1;
        it.forms.iter_mut().flatten().for_each(|r| r.bg = Some(bg));
    }
}

/// What [`choose`] chose: NEEDS YOU's rows and the agents', the level
/// (LAST + 1 for cut), and whether a gap row goes above NEEDS YOU (`lead`:
/// under the top) and between the two (`mid`).
struct Chosen {
    lead: bool,
    needs: Vec<Row>,
    mid: bool,
    agents: Vec<Row>,
    level: u8,
}

/// NEEDS YOU and the agents in `room` rows: the first level that fits
/// whole, its leftover rows given back ([`fill`]); else the last level cut,
/// the least urgent rows (the last first) giving way to a `+N` row, NEEDS
/// YOU only once no agent row is left to give.
///
/// COMPACT's GAPS: a blank row between two blocks ([`body`]'s, and the one
/// between NEEDS YOU and the agents), under the top (`top`: it has rows)
/// and above the dock (`dock`; that one is not a row here: `room` is left
/// one short, the frame pads it). All of them while the level is under
/// [`NO_GAPS`]; past it none, unless every one fits in what [`fill`] left
/// with the headers all shown (no name is cut for a gap).
fn choose(view: &ViewModel, k: K, room: usize, top: bool, dock: bool) -> Chosen {
    let height = |v: &[It]| v.iter().map(It::height).sum::<usize>();
    let flat = |v: Vec<It>| v.into_iter().flat_map(It::rows).collect::<Vec<Row>>();
    let any = |v: &[It]| v.iter().any(|i| i.class != Class::Gap && i.height() > 0);
    for level in 0..=LAST {
        let (mut needs, mut agents) = body(view, k, level);
        let used = height(&needs) + height(&agents);
        // The gaps outside the blocks: under the top, between NEEDS YOU
        // and the agents, above the dock.
        let (n, a) = (any(&needs), any(&agents));
        let (lead, mid, tail) = (!k.rail && top && (n || a), !k.rail && n && a, !k.rail && dock && (n || a));
        let edges = usize::from(lead) + usize::from(mid) + usize::from(tail);
        let mut gaps = level < NO_GAPS;
        let used = used + if gaps { edges } else { 0 };
        if used <= room {
            let left = fill(&mut needs, &mut agents, room - used);
            let inner = agents.iter().filter(|i| i.class == Class::Gap && !i.shown).count();
            let heads = needs.iter().chain(agents.iter()).all(|i| i.class != Class::Deco || i.shown);
            if !gaps && heads && inner + edges > 0 && inner + edges <= left {
                agents.iter_mut().for_each(|i| i.shown = true);
                gaps = true;
            }
            let mut n = 0;
            zebra(&mut needs, &mut n);
            zebra(&mut agents, &mut n);
            return Chosen { lead: gaps && lead, needs: flat(needs), mid: gaps && mid, agents: flat(agents), level };
        }
    }
    let done = |needs: Vec<Row>, agents: Vec<Row>| Chosen { lead: false, needs, mid: false, agents, level: LAST + 1 };
    // (The last level: every item one row, no headers, no gaps.)
    let (needs, agents) = body(view, k, LAST);
    let mut needs: Vec<It> = needs.into_iter().filter(|i| i.shown).collect();
    let mut tinted = 0;
    zebra(&mut needs, &mut tinted);
    let mut needs: Vec<Row> = needs.into_iter().map(It::first).collect();
    let mut agents: Vec<It> = agents.into_iter().filter(|i| i.shown).collect();
    if room == 0 {
        return done(Vec::new(), Vec::new());
    }
    let gone = |rows: &mut dyn Iterator<Item = &Row>| {
        let mut v: Vec<(String, String)> = rows.flat_map(|r| r.covers.iter().cloned()).collect();
        v.sort();
        v.dedup();
        v
    };
    if needs.len() + usize::from(!agents.is_empty()) > room {
        // Not even a `+N` for the agents beside every need: the needs that
        // fit, then ONE row counting the needs cut and every agent.
        let cut = needs.split_off(room.saturating_sub(1));
        let n = cut.len() + agents.iter().map(|i| i.count).sum::<usize>();
        let covers = gone(&mut cut.iter().chain(agents.iter().map(|i| &i.forms[0][0])));
        let mut row = more_row(k.w, k.rail, Vec::new(), n);
        row.covers = covers;
        needs.push(row);
        return done(needs, Vec::new());
    }
    // The least urgent, the last of them first, give way to a `+N`.
    let keep = room.saturating_sub(needs.len() + 1);
    let mut cut: Vec<It> = Vec::new();
    while agents.len() > keep {
        let worst = agents.iter().map(|i| i.urgency).max().unwrap_or(0);
        let at = agents.iter().rposition(|i| i.urgency == worst).unwrap_or(agents.len() - 1);
        cut.push(agents.remove(at));
    }
    let n = cut.iter().map(|i| i.count).sum();
    let mut more = more_row(k.w, k.rail, Vec::new(), n);
    more.covers = gone(&mut cut.iter().map(|i| &i.forms[0][0]));
    zebra(&mut agents, &mut tinted);
    let mut rows: Vec<Row> = agents.into_iter().map(It::first).collect();
    rows.push(more);
    done(needs, rows)
}

// ---------------------------------------------------------------- the top

/// The 5h window: status-right's `S`, else the first one shown.
fn five_hours(bar: &Bar) -> Option<&Usage> {
    bar.usage.iter().find(|u| u.label == "S").or_else(|| bar.usage.iter().find(|u| !u.label.starts_with("cx ")))
}

/// A thin usage bar `n` cells long: `━` filled in its pace's colour
/// ([`pace_ink`]) to the half cell over a `surface1` track (the full
/// meter's, without the pace tick).
fn thin_bar(u: &Usage, n: usize) -> Vec<Seg> {
    let hue = pace_ink(u);
    let halves = u.used.map_or(0, |v| ((v.clamp(0.0, 100.0) / 100.0) * (2 * n) as f64).round() as usize);
    let (full, half) = (halves / 2, halves % 2 == 1);
    let mut runs: Vec<Seg> = Vec::new();
    for i in 0..n {
        let (c, ink) = if i < full {
            ("━", hue)
        } else if i == full && half {
            ("╸", hue)
        } else if i == full && halves > 0 {
            ("╺", Ink::Pal("surface1"))
        } else {
            ("━", Ink::Pal("surface1"))
        };
        match runs.last_mut() {
            Some(r) if r.fg == ink => r.text.push_str(c),
            _ => runs.push(seg(c, ink)),
        }
    }
    runs
}

/// The key table's mark, richest first: prefix v's selection, the prefix,
/// ⌥W's jump table.
fn mark_forms(bar: &Bar) -> Vec<Seg> {
    if let Some(n) = bar.selecting {
        let m = |t: String| block(t, "crust", "mauve");
        vec![m(format!(" {n} selected ")), m(format!(" {n} sel ")), m(format!(" {n} "))]
    } else if bar.prefix {
        vec![block(" prefix ", "crust", "red"), block(" ⌃S ", "crust", "red")]
    } else if bar.jump {
        let forms: [&str; 2] = if bar.jump2 { [" ⌥W ; jump ", " ⌥W; "] } else { [" ⌥W jump ", " ⌥W "] };
        forms.iter().map(|t| block(*t, "crust", "peach")).collect()
    } else {
        Vec::new()
    }
}

/// The one row under the banners: the key table's mark (prefix, ⌥W, the
/// selection) and the 5h usage as a thin bar, its percent when there is
/// room (COMPACT ` ━━━━━╸━━  13% `, RAIL the bar alone). The mark, from 3
/// rows; the usage, from 10.
fn top_row(bar: &Bar, k: K, h: usize) -> Option<Row> {
    let w = k.w;
    let marks = mark_forms(bar);
    let usage = five_hours(bar).filter(|u| u.used.is_some() && !u.idle && h >= 10);
    if marks.is_empty() && usage.is_none() || h < 3 || w == 0 {
        return None;
    }
    let Some(u) = usage else {
        let m = marks.iter().find(|m| dwidth(&m.text) <= w).unwrap_or(&marks[marks.len() - 1]).clone();
        return Some(line(w, vec![m]));
    };
    if !marks.is_empty() {
        // The mark first; the bar in what it leaves (3 cells at least).
        let fits = marks.iter().find(|m| dwidth(&m.text) + 4 <= w);
        let m = fits.unwrap_or(&marks[marks.len() - 1]).clone();
        let mut segs = vec![m.clone()];
        if fits.is_some() {
            segs.push(seg(" ", "text"));
            segs.extend(thin_bar(u, w.saturating_sub(dwidth(&m.text) + 1)));
        }
        return Some(line(w, segs));
    }
    // The percent (unclamped: a window can pass 100%, any number) only
    // where it leaves the bar a pad and 3 cells; else the bar alone.
    let pct = format!(" {:>3.0}% ", u.used.unwrap_or(0.0));
    let n = w.saturating_sub(1 + dwidth(&pct));
    if k.rail || n < 3 {
        return Some(line(w, thin_bar(u, w)));
    }
    let mut segs = vec![seg(" ", "text")];
    segs.extend(thin_bar(u, n));
    segs.push(bold(pct, "text"));
    Some(line(w, segs))
}

/// The pause banner in one row (no spinner: the phase's glyph), the
/// richest form that fits: `▌⏸ PAUSED`, `▌ ↻ 5 ready ` (solid), `▌⏸
/// pausing 3/5`, `▌↻ resuming 5`. A settled phase's click resumes.
fn pause_row(p: &Phase, w: usize) -> Row {
    let hue = pause_hue(p);
    let rail = || seg(RAIL_HEAVY, hue);
    let progress = |word: &str, glyph: &str, a: usize, b: String| {
        vec![
            vec![rail(), bold(format!("{glyph} {word}"), hue), seg(format!(" {a}{b}"), "text")],
            vec![rail(), bold(glyph.to_string(), hue), seg(format!("{a}{b}"), "text")],
        ]
    };
    let forms: Vec<Vec<Seg>> = match p {
        Phase::Ready { labels } => {
            let n = labels.len();
            vec![vec![rail(), block(format!(" ↻ {n} ready "), "crust", hue)], vec![rail(), block(format!("↻{n}"), "crust", hue)]]
        }
        Phase::Safe { .. } => vec![vec![rail(), bold(format!("{PAUSED_GLYPH} PAUSED"), hue)], vec![rail(), bold(PAUSED_GLYPH, hue)]],
        Phase::Sending { done, n, .. } => progress("pausing", PAUSED_GLYPH, *done, format!("/{n}")),
        Phase::Stopping { stopped, n, .. } => progress("pausing", PAUSED_GLYPH, *stopped, format!("/{n}")),
        Phase::Resuming { n, .. } => progress("resuming", "↻", *n, String::new()),
    };
    let last = forms.len() - 1;
    let pick = forms.iter().enumerate().find(|(i, f)| *i == last || width(f) <= w).map(|(_, f)| f.clone()).unwrap_or_default();
    let row = line(w, pick).bg(Some(pause_bg(p)));
    if p.clickable() {
        click(row, w, Target::Resume)
    } else {
        row
    }
}

/// The newest toast in one row: [`toast_compact`] where a glyph and a few
/// words fit, else the kind's glyph alone on the toast fill. A click
/// dismisses it.
fn toast_row(t: &Toast, w: usize) -> Row {
    if w >= 10 {
        return toast_compact(t, w);
    }
    let (glyph, _, hue) = toast_look(t.kind);
    click(line(w, vec![bold(glyph, hue)]).bg(Some(Ink::Pal(TOAST_BG))), w, Target::Toast(t.id()))
}

// ---------------------------------------------------------------- the dock

/// THE MASTER's row: COMPACT ` ◆ master` (the mark in a cap's cells), the
/// rail an edge cell and the mark's 3-cell cap. The mark in its state's
/// colour (none: idle), bold while there is one.
fn master_row(view: &ViewModel, k: K) -> Row {
    use super::master::{mine, state, up, State, MARK, NAME};
    let (mine, up) = (mine(view), up(view));
    let ink = if mine { "text" } else if up { IDLE_INK } else { super::dim(true) };
    let hue = view.master.as_ref().and_then(|a| match state(a, k.now) {
        State::Quiet => None,
        State::Waits if a.cat != Some(Cat::Failed) => Some(cat_hue(Cat::NeedsInput)),
        _ => a.cat.map(|c| cat_word(a, c).hue),
    });
    let cap = format!(" {MARK} ");
    let cap = hue.map_or_else(|| seg(cap.clone(), ink), |h| bold(cap.clone(), h));
    let segs = if k.rail {
        vec![if mine { seg(RAIL_HEAVY, MINE_HUE) } else { seg(" ", "text") }, cap]
    } else {
        vec![cap, if mine { bold(NAME, ink) } else { seg(NAME, ink) }]
    };
    let bg = if mine { Ink::Pal(MINE_BG) } else { dock_bg(k.rail) };
    click(line(k.w, segs).bg(Some(bg)), k.w, Target::Master)
}

/// The dock's rows, where its spaces are, and where PARKED is (row
/// indices within it).
struct Dock {
    rows: Vec<Row>,
    spaces: Option<(usize, usize)>,
    parked: Option<usize>,
}

/// A space as a dock cap: ` N` (the rail ` N `; its ⌘N, else its initial; a
/// pending one `+`): the client's solid in its chip colour (red while the
/// prefix is armed), bold; any other COMPACT the bare digit, bold in its
/// colour (no fill); the rail's quiet (the digit in its colour on its tint).
fn space_cap(sp: &Space, prefix: bool, rail: bool) -> Seg {
    let label = match sp.index.filter(|n| (1..=9).contains(n)) {
        Some(n) => n.to_string(),
        None if sp.pending.is_some() => "+".to_string(),
        None => sanitize(&sp.name).chars().next().map_or("·".to_string(), |c| c.to_uppercase().collect()),
    };
    let text = if rail { format!(" {label} ") } else { format!(" {label}") };
    if sp.is_current {
        let chip = chip_colour(sp, prefix);
        block(text, ink_on(chip), chip)
    } else if rail {
        Seg { bold: false, ..quiet_cap(text, space_colour(sp), Ink::Pal(PANEL)) }
    } else {
        bold(text, name_ink(space_colour(sp)))
    }
}

/// One thing the dock flows: its cells, what a click does, a cell's gap
/// before it (unless it starts a row), and what it is.
struct Piece {
    segs: Vec<Seg>,
    target: Target,
    gap: bool,
    space: bool,
    parked: bool,
}

/// `pieces` flowed into rows of `w` cells (a piece never split; one wider
/// than a row is cut on its own), each row on `bg` ([`dock_bg`]).
fn flow(pieces: &[Piece], w: usize, bg: Ink) -> Dock {
    let mut rows: Vec<(Vec<Seg>, Vec<(usize, usize, Target)>, bool, bool)> = Vec::new();
    let mut x = 0;
    for p in pieces {
        let pw = width(&p.segs);
        let gap = usize::from(p.gap);
        let fits = !rows.is_empty() && x > 0 && x + gap + pw <= w;
        if !fits {
            rows.push((Vec::new(), Vec::new(), false, false));
            x = 0;
        }
        let r = rows.last_mut().expect("a row");
        if fits && gap > 0 {
            r.0.push(seg(" ", "text"));
            x += 1;
        }
        r.0.extend(p.segs.iter().cloned());
        r.1.push((x, x + pw, p.target.clone()));
        r.2 |= p.space;
        r.3 |= p.parked;
        x += pw;
    }
    let spaces: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.2).map(|(i, _)| i).collect();
    let parked = rows.iter().position(|r| r.3);
    let rows = rows
        .into_iter()
        .map(|(segs, spans, _, _)| {
            let mut row = line(w, segs).bg(Some(bg));
            for (a, b, t) in spans {
                hit(&mut row, a, b, w, t);
            }
            row
        })
        .collect();
    Dock { rows, spaces: spaces.first().zip(spaces.last()).map(|(a, b)| (*a, b + 1)), parked }
}

/// The dock in at most `budget` rows: every space a cap (COMPACT side by
/// side, wrapping; RAIL one a row, the client's with a `▌` edge in its
/// colour), then PARKED's count (` P4 `, mauve: the stash) when anything
/// is parked, and the watcher's red ` ⟳ ` (a click restarts it) when it is
/// down. Short of rows the spaces give way to a `+K` cap (the menu's All
/// tab), the client's last; never PARKED.
fn dock(view: &ViewModel, k: K, budget: usize, prefix: bool) -> Dock {
    if budget == 0 || k.w == 0 {
        return Dock { rows: Vec::new(), spaces: None, parked: None };
    }
    let list = space_list(view);
    let lead = |edge: Seg, cap: Seg| if k.rail { vec![edge, cap] } else { vec![cap] };
    let space_piece = |sp: &Space| {
        let edge = if sp.is_current { seg(RAIL_HEAVY, space_colour(sp)) } else { seg(" ", "text") };
        Piece { segs: lead(edge, space_cap(sp, prefix, k.rail)), target: space_target(sp), gap: false, space: true, parked: false }
    };
    let mut tail = Vec::new();
    if !view.parked.is_empty() {
        let chip = parked_chip(view.parked.len(), k.rail);
        tail.push(Piece { segs: lead(seg(" ", "text"), chip), target: Target::Stash, gap: true, space: false, parked: true });
    }
    if watcher_problem(view.watcher_age).is_some() {
        let chip = block(if k.rail { " ⟳ " } else { " ⟳" }, "crust", "red");
        tail.push(Piece { segs: lead(seg(" ", "text"), chip), target: Target::Restart, gap: true, space: false, parked: false });
    }
    // Every space; else the client's and `+K` for the rest, as many of the
    // others before it as fit.
    let n = list.len();
    let cur = list.iter().position(|sp| sp.is_current);
    for shown in (0..=n).rev() {
        let mut keep: Vec<usize> = cur.filter(|_| shown > 0).into_iter().collect();
        keep.extend((0..n).filter(|&i| Some(i) != cur).take(shown.saturating_sub(keep.len())));
        keep.sort_unstable();
        let mut pieces: Vec<Piece> = keep.iter().map(|&i| space_piece(list[i])).collect();
        if keep.len() < n {
            let cells = if k.rail { 3 } else { 2 };
            let more = block(format!("{:<cells$}", format!("+{}", n - keep.len())), "sub", "surface0");
            pieces.push(Piece { segs: lead(seg(" ", "text"), more), target: Target::Menu(Some("all")), gap: false, space: true, parked: false });
        }
        pieces.extend(tail.iter().map(|p| Piece { segs: p.segs.clone(), target: p.target.clone(), ..*p }));
        let d = flow(&pieces, k.w, dock_bg(k.rail));
        if d.rows.len() <= budget || shown == 0 {
            if d.rows.len() <= budget {
                return d;
            }
            // Not even PARKED fits whole: its last rows.
            let cut = d.rows.len() - budget;
            let rows = d.rows.into_iter().skip(cut).collect();
            let spaces = d.spaces.and_then(|(a, b)| (b > cut).then(|| (a.saturating_sub(cut), b - cut)));
            return Dock { rows, spaces, parked: d.parked.and_then(|p| p.checked_sub(cut)) };
        }
    }
    Dock { rows: Vec::new(), spaces: None, parked: None }
}

#[cfg(test)]
mod tests;
