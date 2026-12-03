//! The COMPACT and RAIL renderers ([`super::super::mode`]): the sidebar
//! narrowed beside a wide viewer. A child of [`super`] so it shares the
//! full layout's private pieces (inks, targets, the scope and fold rules)
//! without widening their visibility.
//!
//! Mack (2026-12): "significantly narrower and shows only keys and names and
//! perhaps some kind of clever status indicator"; then, of the first cut
//! (a glyph column, a pin digit, names in 7 cells, half the screen blank):
//! "I need you to do better with information and how its presented". The
//! KEYS are the point: every agent's lifetime letter (⌥W + letter) is a
//! 3-cell CAP whose BACKGROUND is its state, in the full layout's state
//! colours ([`cat_hue`]): working blue, asking yellow, failed red, done
//! green, paused violet; idle a quiet tint of its space's colour. The NAME
//! gets every other cell. STATIC: no spinner, no blink, nothing that
//! animates (frame.spin is never set).
//!
//! ```text
//!  COMPACT (14)     RAIL (4)
//!  ▌⏸ PAUSED       ▌⏸     the pause banner, one row (a click resumes)
//!   ━╺━━━━━  13%   ╸━━━   the 5h usage (` ⌥W ` / ` prefix ` in front)
//!  ─ needs you ──         NEEDS YOU (its divider when room allows):
//!   l Todoist      ▌ l    cards on their state's tint, brighter the
//!   2hCS35L               longer they wait; listed nowhere else
//!  ─ pinned ─────         PINNED first (its divider when room allows)
//!   w CCI Hartree  1 w
//!     Interview
//!  ━ 4 config ━━━         a space's divider (2+ spaces shown; the
//!   d¹Cua-notch    ▎ d¹   client's heavy); a parent's kid count
//!     task removal
//!   t Neovim       ▎ t    a CARD: a TALL cap (its state's colour down
//!  17mTypst               its rows) with the TOKEN under the letter
//!     Preview             (a wait or age, ✓ ✕ ⏸), the name wrapped
//!   x Todoist CS…  ▎ x    one line: idle, or short of rows
//!  ❯ j f e         ❯ j    the space's shells: ONE row of 2-cell caps
//!   1 2 3 4 5  P7  ▌ 1    the dock: 2-cell space caps (the client's
//!                    2    solid), PARKED's count; the rail one a row
//! ```
//!
//! - A CARD ([`card`]): the cap, then the name in all `w - 3` cells; on
//!   two lines (three where two would cut it and three do not, with room
//!   to spare) broken between words ([`wrap2`]), the cap's colour carried
//!   down as a solid block with the STATE TOKEN in it ([`token`]: an
//!   asking agent's wait, a working one's age, done `✓`, failed `✕`,
//!   paused `⏸`, a rate-limited one its mark). An idle card whose name fits
//!   is one line.
//! - The client's own agent ("mine") sits on `tile_me` (every row of its
//!   card); in the rail, a lavender `▌` edge. Otherwise the rail's first
//!   cell is a `▎` in the agent's space colour (NEEDS YOU: a `▌` in its
//!   state's; a pinned agent: its ⌥W digit).
//! - ⌥W armed: every cap inverted (peach on crust, the full layout's
//!   [`ARMED`]), since the letters are all that matters then.
//! - An agent in NEEDS YOU is listed there ONLY, at every height (unlike
//!   the full layout's cards: density is the point here): its card there
//!   stands for it ([`Row::covers`]); its space keeps its shells row, and
//!   its divider while dividers show.
//! - Pinned agents first, then the spaces in the full layout's order and
//!   scope ([`scope_groups`]), kids folded under their parents (a
//!   superscript count on the cap).
//! - SHORT OF ROWS, in order ([`body`]): the idle cards go to one line;
//!   the dividers go; each space's idle agents (and the idle pins) fold
//!   into one row of caps (`○` and the caps; the rail: `○` and a count);
//!   every card goes to one line; then the least urgent rows give way to a
//!   `+N` row. NEEDS YOU goes last of all. Whatever a step leaves over is
//!   given back ([`fill`]): no row stays blank while a name is cut that it
//!   would show.

use super::{
    block, bold, cat_hue, cat_word, chip_colour, dormant, fit, home_of, ink_on, italic, limit_rows, name_ink, on, over, own, pace_ink,
    pause_bg, pause_hue, recent_done, scope_groups, sel_row, seg, shells_of, short_title, space_colour, space_ink, space_list,
    space_num, space_target, split_idle, tint, toast_compact, toast_look, until_ms, width, Badge, Bar, Cx, Frame, Hue, Ink, KidForm,
    Mode, Opts, Phase, Row, Seg, Target, Toast, Usage, ARMED, CAP_TINT, CREATING, MINE_BG, MINE_HUE, PANEL, RAIL, RAIL_HEAVY,
    TERM_BG, TOAST_BG,
};
use crate::actions::watcher_problem;
use crate::model::{Cat, PAUSED_GLYPH};
use crate::text::ago;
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
    cx: Cx<'a>,
}

/// The whole screen in `opts.mode` (Compact or Rail): exactly `height` rows
/// of exactly `width` cells, like [`super::layout`]. Static: no row
/// animates.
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
    };
    // The same view prep as the full layout: kids fold under their parents,
    // then pins move out of their spaces; neither while prefix v selects.
    let kids;
    let selecting = opts.bar.selecting.is_some();
    let view = if !selecting && view.has_kids() {
        kids = view.kids_split();
        &kids
    } else {
        view
    };
    let split;
    let view = if view.pinned.is_empty() && !selecting && view.agents().any(|a| a.is_pinned()) {
        split = view.pins_split();
        &split
    } else {
        view
    };
    let k = K { w, rail: opts.mode == Mode::Rail, now: cx.now, armed: opts.bar.jump, cx };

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
    top.extend(top_row(&opts.bar, k, h));
    let nt = top.len();
    frame.pause = 0..np;
    frame.limit = np..nb;
    frame.status = nb..nt;
    frame.card = nb..nt;

    // The dock, from the bottom; the body gets what is left. The dock keeps
    // ONE row (the client's space and PARKED, or PARKED alone) at any
    // height from 2 free rows; its other rows go only after every need has
    // a row.
    let left = h.saturating_sub(nt);
    let budget = match left {
        0 | 1 => 0,
        _ if k.rail => (left / 3).min(left.saturating_sub(view.needs.len())).max(1),
        _ => 3.min(left - 1).min(left.saturating_sub(view.needs.len())).max(1),
    };
    let dock = dock(view, k, budget, opts.bar.prefix);
    let body = left.saturating_sub(dock.rows.len());
    // (Never anything for a toast or a message: they cover a row, nothing
    // beneath moves.)
    let (needs, agents, level) = choose(view, k, body);

    let mut rows = top;
    let at = rows.len();
    rows.extend(needs);
    frame.needs = at..rows.len();
    let at = rows.len();
    rows.extend(agents);
    frame.agents = at..rows.len();
    let pinned: Vec<usize> = frame.agents.clone().filter(|&y| rows[y].pinned).collect();
    frame.pinned = pinned.first().zip(pinned.last()).map_or(at..at, |(a, b)| *a..b + 1);
    while rows.len() + dock.rows.len() < h {
        rows.push(blank(w));
    }
    let at = rows.len();
    frame.dock = at..at + dock.rows.len();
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
    }

    // The newest live toast over the first blank row between the body and
    // the dock (not the message's); with none, the row under the top. Never
    // the last row: `toast_compact` where it has room, else its glyph
    // alone.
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
    frame.spin = false;
    frame
}

/// Draw the sidebar's message `m`. COMPACT, over the blank row right above
/// the dock when there is one (the words clipped to the width, `sub` on the
/// dock's panel colour; the dock untouched: PARKED shares its row with the
/// space caps) → that row. Else over PARKED's row (its chip kept in front,
/// and its stash target with it), else over the dock's last row, else the
/// frame's last: COMPACT the words after the chip; RAIL a `…` in PARKED's
/// edge cell, or the words' first cells where there is no chip.
fn say(frame: &mut Frame, view: &ViewModel, k: K, m: &str) -> Option<usize> {
    let (w, h) = (k.w, frame.rows.len());
    if w == 0 || h == 0 {
        return None;
    }
    let free = frame.dock.start.checked_sub(1).filter(|&y| !k.rail && y >= frame.agents.end && y < h && frame.rows[y].text().trim().is_empty());
    if let Some(y) = free {
        frame.rows[y] = line(w, vec![seg(m.to_string(), "sub")]).bg(Some(Ink::Pal(PANEL)));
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
    let mut row = line(w, segs).bg(Some(Ink::Pal(PANEL)));
    if chip_shown(&row, span) {
        hit(&mut row, span.0, span.1, w, Target::Stash);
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

/// PARKED's count as a mauve chip: ` P4` (a dock cap's lead pad; the rail
/// `P4 `, a cap's 3 cells).
fn parked_chip(n: usize, rail: bool) -> Seg {
    let text = if rail { format!("P{n:<2}") } else { format!(" P{n}") };
    block(text, ink_on(Ink::Pal("mauve")), "mauve")
}

// ---------------------------------------------------------------- rows

/// `w` cells of canvas.
fn blank(w: usize) -> Row {
    Row::new(vec![seg(" ".repeat(w), "text")])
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

/// An agent's state as its cap shows it: the colour (None: idle, a quiet
/// cap) and a static glyph (the working one is `◐`, never a spinner).
/// The full layout's [`super::state_word`] without the animation.
fn look(a: &Agent, now: f64) -> (Option<Hue>, &'static str) {
    if let Some(c @ (Cat::NeedsInput | Cat::Failed)) = a.cat {
        let w = cat_word(a, c);
        return (Some(w.hue), w.glyph);
    }
    if a.in_flight || a.cat == Some(Cat::Working) {
        return (Some(cat_hue(Cat::Working)), Cat::Working.glyph());
    }
    match a.cat {
        None => (None, " "),
        Some(Cat::Idle) if !recent_done(a, now) => (None, Cat::Idle.glyph()),
        Some(c) => {
            let w = cat_word(a, c);
            (Some(w.hue), w.glyph)
        }
    }
}

/// How urgent a row is when rows run short (the higher, the sooner it
/// gives way): asking, failed, working or the client's 0; any other
/// state 1; idle 2; folded lines, shells and the quiet line 3.
fn urgency(a: &Agent, k: K) -> u8 {
    match look(a, k.now) {
        _ if own(a, k.cx) => 0,
        (Some(h), _) if [cat_hue(Cat::NeedsInput), cat_hue(Cat::Failed), cat_hue(Cat::Working)].contains(&h) => 0,
        (Some(_), _) => 1,
        (None, _) => 2,
    }
}

/// A parent's children as one superscript digit (`⁺` past 9); None for
/// any other agent.
fn kids_mark(a: &Agent) -> Option<char> {
    if a.nested.is_empty() {
        return None;
    }
    let n = a.kids.map_or(a.nested.len() as u32, |k| k.total).max(1);
    const SUP: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    Some(SUP.get(n as usize).copied().unwrap_or('⁺'))
}

/// The cap's text: ` d ` (`;d ` past 26), ` · ` without a letter; a
/// parent's kid count in its right pad (` d³`).
fn cap_text(a: &Agent) -> String {
    let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
    if let Some(m) = kids_mark(a) {
        t.pop();
        t.push(m);
    }
    t
}

/// A SMALL cap's text, for a row of caps (the shells, a fold): ` d`
/// (`;d`), ` ·` without a letter; a parent `d³`.
fn small_text(a: &Agent) -> String {
    let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
    t.pop();
    match kids_mark(a) {
        Some(m) => format!("{}{m}", t.trim_start()),
        None => t,
    }
}

/// A quiet cap: the letter in its space's colour (`text` for a dark one)
/// on that colour at [`CAP_TINT`]% over what the cap sits on (`under`).
fn quiet_cap(text: String, space: Ink, under: Ink) -> Seg {
    let ink = if ink_on(space) == Ink::Pal("crust") { space } else { Ink::Pal("text") };
    block(text, ink, over(space, CAP_TINT, under))
}

/// An agent's cap: its state's colour solid (dark ink), else quiet; ⌥W
/// armed, inverted.
fn agent_cap(a: &Agent, k: K, space: Ink, hue: Option<Hue>, under: Ink) -> Seg {
    let text = cap_text(a);
    match hue {
        _ if k.armed && a.letter.is_some() => block(text, ARMED.0, ARMED.1),
        Some(h) => block(text, ink_on(Ink::Pal(h)), h),
        None => quiet_cap(text, space, under),
    }
}

/// The STATE TOKEN, the legend under a card's letter (its cap's second
/// row): an asking agent's wait (`5m`), a working one's age (`12m`), done
/// `✓`, failed `✕`, paused `⏸`, rate-limited its limit mark. None when idle
/// (the default says nothing).
fn token(a: &Agent, now: f64) -> Option<String> {
    let (hue, glyph) = look(a, now);
    hue?;
    let busy = a.in_flight || a.cat == Some(Cat::Working);
    let text = match a.cat {
        Some(Cat::NeedsInput) => ago(a.since, now),
        Some(Cat::Failed) => String::new(),
        _ if busy => ago(a.since, now),
        _ => String::new(),
    };
    Some(legend(text, glyph))
}

/// A token as the cap can show it: `text` where it fits a cap's cells, else
/// (empty, or wider: `100d`) the state's `glyph`. Never blank.
fn legend(text: String, glyph: &str) -> String {
    if text.is_empty() || dwidth(&text) > BADGE {
        glyph.to_string()
    } else {
        text
    }
}

/// A card's FORMS, fewest rows first: one line (the cap and the name,
/// clipped), two (the name wrapped, the token under the letter), and three
/// where two still cut the name or break a word; `rough`: the form shows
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

/// The cap's rows under the first: its cells continued on its background,
/// so a card is a solid block of its state's colour down the left; the
/// token in the second (dark ink, right-aligned under the letter: ` 8m`,
/// `12m`; a one-cell mark centred, ` ✓ `), else blank.
fn tall(cap: &Seg, token: Option<&str>) -> Seg {
    let n = dwidth(&cap.text);
    let text = match token.map(|t| (t, dwidth(t))) {
        Some((t, 1)) if n >= 3 => format!(" {t}{}", " ".repeat(n - 2)),
        Some((t, tw)) if tw <= n => format!("{}{t}", " ".repeat(n - tw)),
        // (Wider than the cap: as much as fits, never blank.)
        Some((t, _)) => {
            let c = clip(t, n);
            format!("{c}{}", " ".repeat(n.saturating_sub(dwidth(&c))))
        }
        None => " ".repeat(n),
    };
    Seg { text, ..cap.clone() }
}

/// Where `name` can break with `r` cells for its first line: (the head, the
/// rest, mid-word), after a space (dropped), `-`, `/` or `_` that fits, and
/// at `r` cells mid-word (the last). None of them when it fits whole.
fn breaks(name: &str, r: usize) -> Vec<(String, String, bool)> {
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
/// (the lines, rough: clipped or broken mid-word).
fn wrap2(name: &str, r1: usize, r2: usize) -> (Vec<String>, bool) {
    let shown = |(h, t, mid): &(String, String, bool)| {
        let tail = if dwidth(t) <= r2 { dwidth(t) } else { r2.saturating_sub(1) };
        (dwidth(h) + tail).saturating_sub(if *mid { MID_WORD } else { 0 })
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
/// `token` under the letter ([`tall`]). Forms of two lines when the name
/// wraps or there is a token, three when two are rough and three show more
/// of the name with no word broken.
fn card(w: usize, cap: Seg, lead: Vec<Seg>, name: &str, style: &dyn Fn(String) -> Seg, token: Option<String>) -> Card {
    let mut first = vec![cap.clone()];
    first.extend(lead);
    let room = w.saturating_sub(width(&first));
    let under = w.saturating_sub(dwidth(&cap.text));
    let rows = |lines: Vec<String>| {
        let mut out = Vec::new();
        for (i, t) in lines.into_iter().enumerate() {
            let mut segs = if i == 0 { first.clone() } else { vec![tall(&cap, token.as_deref().filter(|_| i == 1))] };
            if !t.is_empty() {
                segs.push(style(t));
            }
            out.push(line(w, segs));
        }
        out
    };
    let mut c = Card { forms: vec![rows(vec![name.to_string()])], rough: vec![dwidth(name) > room] };
    if !c.rough[0] && token.is_none() {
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

/// One agent (pinned: `pin`, its ⌥W digit, for the rail's edge). COMPACT a
/// card: its cap (solid in its state's colour, else quiet), the name in
/// every other cell, two lines when it wraps or has a token
/// ([`card`]); the client's own on `tile_me`. RAIL `▎ d ` (the edge in its
/// space's colour, the client's lavender, a pinned one's digit). Every row
/// goes to it; the first stands for it.
fn agent_item(a: &Agent, k: K, space: Ink, pin: Option<u8>, level: u8) -> It {
    let w = k.w;
    let mine = own(a, k.cx);
    let (hue, _) = look(a, k.now);
    let bg = mine.then_some(Ink::Pal(MINE_BG));
    let cap = agent_cap(a, k, space, hue, bg.unwrap_or(Ink::Canvas));
    let class = if hue.is_some() { Class::Live } else { Class::Idle };
    let c = if k.rail {
        let edge = match pin {
            _ if mine => seg(RAIL_HEAVY, MINE_HUE),
            Some(n) => bold(n.to_string(), "overlay2"),
            None => seg(RAIL, space),
        };
        Card::single(line(w, vec![edge, cap]))
    } else {
        let loud = hue.is_some() || mine;
        let style = move |t: String| if loud { bold(t, "text") } else { seg(t, "sub") };
        card(w, cap, Vec::new(), &short_title(a), &style, token(a, k.now))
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
    it.size = usize::from(if class == Class::Idle { level < 1 } else { level < 4 }).min(it.forms.len() - 1);
    it.cover(a);
    it
}

/// How brightly a NEEDS YOU card takes its state's colour: the longer the
/// wait (at the frame's clock), the brighter. Static: recomputed per frame.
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

/// One NEEDS YOU card: the cap solid in its state's colour, both rows that
/// colour over the canvas ([`wait_tint`]), its token the wait (`5m`), `✕`
/// or `✓`; a heavy rail in the rail. A click (as the full card's) acts on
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
    let (hue, glyph) = match a.cat.map(|c| cat_word(a, c)) {
        Some(x) => (x.hue, x.glyph),
        None => ("yellow", Cat::NeedsInput.glyph()),
    };
    let bg = Ink::Mix(hue, wait_tint(a.since, k.now));
    let (text, lettered) = match &n.via {
        Some(kid) if kid.letter.is_some() => (kid.letter.map_or_else(String::new, |l| l.cap()), true),
        Some(_) => {
            const SUB: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
            let mut t = a.letter.map_or_else(|| " · ".to_string(), |l| l.cap());
            t.pop();
            t.push(SUB.get(ord).copied().unwrap_or('₊'));
            (t, a.letter.is_some())
        }
        None => (cap_text(a), a.letter.is_some()),
    };
    let cap = if lettered && k.armed { block(text, ARMED.0, ARMED.1) } else { block(text, ink_on(Ink::Pal(hue)), hue) };
    let waited = if a.cat == Some(Cat::NeedsInput) { ago(a.since, k.now) } else { String::new() };
    let tok = legend(waited, glyph);
    let style = |t: String| bold(t, "text");
    let c = match (&n.via, k.rail) {
        (Some(_), true) => Card::single(line(w, vec![bold("↳", hue), cap])),
        (None, true) => Card::single(line(w, vec![seg(RAIL_HEAVY, hue), cap])),
        (Some(kid), false) => card(w, cap, vec![seg("↳ ", "sub")], &sanitize(kid.kid_title()), &style, Some(tok)),
        (None, false) => card(w, cap, Vec::new(), &short_title(a), &style, Some(tok)),
    };
    let go = Target::Go { win: t.window_id.clone(), session: t.session.clone() };
    let mut it = It::of(c, Class::Need, 0, &|row: Row| click(row.bg(Some(bg)), w, go.clone()));
    it.size = usize::from(level < 4).min(it.forms.len() - 1);
    it
}

/// A DIVIDER: `─ `, `lead`, a rule to the edge in `rule` (`━` when
/// `heavy`). A lead too long for the rule keeps the first `─ ` alone, then
/// starts the row itself (its words whole where they fit), else is
/// clipped with `…`.
fn rule_row(w: usize, lead: Vec<Seg>, rule: Ink, heavy: bool) -> Row {
    let c = if heavy { "━" } else { "─" };
    let lw = width(&lead);
    let mut segs = Vec::new();
    if lw + 4 <= w {
        segs.extend([seg(c, rule), seg(" ", "text")]);
        segs.extend(lead);
        segs.push(seg(" ", "text"));
        segs.push(seg(c.repeat(w - lw - 3), rule));
    } else if lw + 2 <= w {
        segs.extend([seg(c, rule), seg(" ", "text")]);
        segs.extend(lead);
    } else {
        segs.extend(lead);
    }
    line(w, segs)
}

/// NEEDS YOU's divider (`─ needs you ──`), when room allows: bold in red
/// while a failure waits, else yellow.
fn needs_header(view: &ViewModel, w: usize) -> Row {
    let failed = view.needs.iter().any(|x| x.agent.cat == Some(Cat::Failed));
    let hue = if failed { cat_hue(Cat::Failed) } else { cat_hue(Cat::NeedsInput) };
    rule_row(w, vec![bold("needs you", hue)], tint(Ink::Pal(hue), 45), false)
}

/// PINNED's divider (`─ pinned ─────`, dim), when room allows.
fn pinned_header(w: usize) -> Row {
    rule_row(w, vec![seg("pinned", "overlay2")], Ink::Pal("surface1"), false)
}

/// A space's divider (COMPACT only, 2+ spaces shown): `─ 1 main ────` in
/// its colour, the number bold, the name plain (`creating…` for a pending
/// one), the rule dim; the client's space EMPHASISED (`━ 1 main ━━━━`:
/// heavy, the rule in full colour, the name bold). A click goes to its
/// home.
fn divider(sp: &Space, k: K) -> Row {
    let c = space_colour(sp);
    let ink = name_ink(c);
    let mut lead = Vec::new();
    let num = space_num(sp);
    if !num.trim().is_empty() {
        lead.extend([bold(num, ink), seg(" ", "text")]);
    }
    lead.push(if sp.pending.is_some() {
        italic(CREATING, "overlay2")
    } else if sp.is_current {
        bold(sanitize(&sp.name), ink)
    } else {
        seg(sanitize(&sp.name), ink)
    });
    let rule = if sp.is_current { c } else { tint(c, 45) };
    click(rule_row(k.w, lead, rule, sp.is_current), k.w, space_target(sp))
}

/// A shell's cap (2 cells): quiet over the shells' strip; the client's own
/// solid lavender ("you are here"); ⌥W armed, inverted; in prefix v's
/// selection solid mauve. The rail's: a 3-cell cap.
fn shell_cap(s: &Agent, k: K, space: Ink) -> Seg {
    let text = if k.rail { s.letter.map_or_else(|| " · ".to_string(), |l| l.cap()) } else { small_text(s) };
    if s.selected {
        block(text, "crust", "mauve")
    } else if k.armed && s.letter.is_some() {
        block(text, ARMED.0, ARMED.1)
    } else if own(s, k.cx) {
        block(text, ink_on(Ink::Pal(MINE_HUE)), MINE_HUE)
    } else {
        quiet_cap(text, space, Ink::Pal(TERM_BG))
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

/// A space's shells: COMPACT one row of 2-cell caps on the shells' strip
/// ([`TERM_BG`]), a green `❯` first; RAIL one row each (`❯` and the cap).
fn shell_rows(shells: &[&Agent], k: K, space: Ink) -> Vec<Row> {
    let target = |s: &Agent| Target::Shell { win: s.window_id.clone(), session: s.session.clone() };
    let lead = || bold("❯", "green");
    let term = Some(Ink::Pal(TERM_BG));
    if k.rail {
        return shells.iter().map(|s| click(line(k.w, vec![lead(), shell_cap(s, k, space)]).bg(term), k.w, target(s))).collect();
    }
    let caps = shells.iter().map(|s| (shell_cap(s, k, space), target(s))).collect();
    vec![caps_row(k.w, lead(), None, caps, Target::Menu(Some("all"))).bg(term)]
}

/// A count row (the rail's folds): `lead` and the count on a dim cap.
fn count_row(w: usize, lead: Seg, n: usize, bg: Ink) -> Row {
    line(w, vec![lead, on(format!(" {n} "), "sub", "surface0")]).bg(Some(bg))
}

/// Idle agents folded (short of rows, or a dormant space): COMPACT a dim
/// `○` and their quiet 2-cell caps (each in its space's colour, `ink`),
/// each going to its agent; RAIL `○` and how many (the menu's idle tab).
/// Stands for all of them.
fn fold_row(idle: &[&Agent], k: K, ink: &dyn Fn(&Agent) -> Ink) -> Row {
    let lead = seg(Cat::Idle.glyph(), "overlay");
    let row = if k.rail {
        click(count_row(k.w, lead, idle.len(), Ink::Canvas).bg(None), k.w, Target::Menu(Some("idle")))
    } else {
        let cap = |a: &Agent| if k.armed && a.letter.is_some() { block(small_text(a), ARMED.0, ARMED.1) } else { quiet_cap(small_text(a), ink(a), Ink::Canvas) };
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
    row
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
    /// A divider (a space's, PINNED's, NEEDS YOU's).
    Deco,
    /// A fold, a shells row, the quiet line.
    Other,
}

/// One thing in NEEDS YOU or the agents section: its forms (a card's one,
/// two or three lines; anything else its one row) and which is drawn, how
/// soon it gives way ([`urgency`]), how many things a `+N` counts for it
/// when it goes (its agent, a fold's every one, a shells row's shells; a
/// divider none); a fold's agents as one-line cards (opened when room
/// allows).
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
}

impl It {
    fn new(row: Row, urgency: u8, count: usize) -> It {
        It { forms: vec![vec![row]], rough: vec![false], size: 0, shown: true, class: Class::Other, urgency, count, unfold: Vec::new() }
    }

    /// A divider, drawn when `shown`.
    fn deco(row: Row, shown: bool) -> It {
        It { shown, class: Class::Deco, ..It::new(row, 3, 0) }
    }

    /// A card's forms, each row through `done` (its background, its click).
    fn of(c: Card, class: Class, urgency: u8, done: &dyn Fn(Row) -> Row) -> It {
        let forms = c.forms.into_iter().map(|f| f.into_iter().map(done).collect()).collect();
        It { forms, rough: c.rough, class, urgency, count: 1, size: 0, shown: true, unfold: Vec::new() }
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
const LAST: u8 = 4;

/// NEEDS YOU and the agents section at overflow `level`, roomiest first:
/// 0 every card on two lines that needs them, the dividers; 1 the idle
/// cards one line; 2 no dividers; 3 the idle agents folded (2+ in a space,
/// the pins too); 4 every card one line. An agent NEEDS YOU shows is
/// listed nowhere else (density): its card there stands for it
/// ([`Row::covers`]); its space keeps its shells (and its divider).
fn body(view: &ViewModel, k: K, level: u8) -> (Vec<It>, Vec<It>) {
    let (deco, fold) = (level < 2, level >= 3);
    // (A kid's ask: its place among its parent's asking kids, from 1.)
    let ord = |y: usize| view.needs[..y].iter().filter(|m| m.via.is_some() && m.agent.window_id == view.needs[y].agent.window_id).count() + 1;
    let mut needs: Vec<It> = view.needs.iter().enumerate().map(|(y, n)| need_item(n, k, ord(y), level)).collect();
    // The need that is `a`'s OWN (not a kid's ask its card stands in for),
    // by window id (a window linked into two spaces is one agent, as the
    // pins go).
    let needed = |a: &Agent| view.needs.iter().position(|n| n.via.is_none() && n.agent.window_id == a.window_id);
    // `a` is in NEEDS YOU: its card there covers it (its kids too).
    let mut taken = |a: &Agent| match needed(a) {
        Some(y) => {
            needs[y].cover(a);
            true
        }
        None => false,
    };
    let (groups, quiet) = scope_groups(view, k.cx);
    let groups: Vec<&Space> = groups.into_iter().filter(|g| !g.agents.is_empty() || !shells_of(g, k.cx.shells).is_empty()).collect();
    let foldable = |a: &Agent| fold && a.cat == Some(Cat::Idle) && !own(a, k.cx) && !a.answered && !recent_done(a, k.now);
    let mut out = Vec::new();
    // PINNED first (its idle ones folded like a space's).
    let pins: Vec<&Agent> = view.pinned.iter().filter(|a| !taken(a)).collect();
    let folds = pins.iter().filter(|a| foldable(a)).count() >= 2;
    let idle: Vec<&Agent> = pins.iter().copied().filter(|a| folds && foldable(a)).collect();
    if !pins.is_empty() && !k.rail && !(groups.is_empty() && quiet.is_empty()) {
        out.push(It::deco(pinned_header(k.w), deco).pinned());
    }
    let pin = |a: &Agent| {
        let mut it = agent_item(a, k, space_ink(view, a), a.pin_key.filter(|&d| d > 0), level);
        it.urgency = it.urgency.min(1);
        it
    };
    for a in pins.iter().filter(|a| !(folds && foldable(a))) {
        out.push(pin(a).pinned());
    }
    if !idle.is_empty() {
        let mut it = It::new(fold_row(&idle, k, &|a: &Agent| space_ink(view, a)), 3, idle.len());
        it.unfold = idle.iter().map(|a| pin(a)).collect();
        out.push(it.pinned());
    }
    let heads = !k.rail && groups.len() > 1;
    for sp in groups {
        let ink = space_colour(sp);
        if heads {
            out.push(It::deco(divider(sp, k), deco));
        }
        let asleep = dormant(sp, k.cx);
        let (shown, idle) = if asleep { (Vec::new(), sp.agents.iter().collect()) } else { split_idle(sp, fold, k.cx) };
        for a in shown {
            if !taken(a) {
                out.push(agent_item(a, k, ink, None, level));
            }
        }
        let idle: Vec<&Agent> = idle.into_iter().filter(|a| !taken(a)).collect();
        if !idle.is_empty() {
            let mut it = It::new(fold_row(&idle, k, &|_| ink), 3, idle.len());
            if !asleep {
                it.unfold = idle.iter().map(|a| agent_item(a, k, ink, None, level)).collect();
            }
            out.push(it);
        }
        let shells = shells_of(sp, k.cx.shells);
        if k.rail && fold && shells.len() >= 2 {
            let row = click(count_row(k.w, bold("❯", "green"), shells.len(), Ink::Pal(TERM_BG)), k.w, space_target(sp));
            out.push(It::new(row, 3, shells.len()));
        } else if k.rail {
            out.extend(shell_rows(&shells, k, ink).into_iter().map(|row| It::new(row, 3, 1)));
        } else if !shells.is_empty() {
            out.extend(shell_rows(&shells, k, ink).into_iter().map(|row| It::new(row, 3, shells.len())));
        }
    }
    if !quiet.is_empty() {
        let n = quiet.iter().map(|g| g.agents.len()).sum();
        out.push(It::new(quiet_row(&quiet, k), 3, n));
    }
    if !k.rail && !view.needs.is_empty() {
        needs.insert(0, It::deco(needs_header(view, k.w), deco));
    }
    (needs, out)
}

/// The rows a level left over (`left`) given back, most useful first: NEEDS
/// YOU's and the live cards on two lines (those whose name is cut first,
/// then those that only gain their token); the folds opened into one-line
/// cards (top first, each where all its agents fit); the dividers (all or
/// none); the idle cards on two lines; then any card whose two lines still
/// cut its name (or break a word) on three. So no row is left blank while
/// a name is cut that more rows would show.
fn fill(needs: &mut [It], agents: &mut Vec<It>, mut left: usize) {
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
    let hidden = needs.iter().chain(agents.iter()).filter(|i| !i.shown).count();
    if hidden > 0 && hidden <= left {
        needs.iter_mut().chain(agents.iter_mut()).for_each(|i| i.shown = true);
        left -= hidden;
    }
    grow(needs, agents, 1, &|i| i.class == Class::Idle, &mut left);
    grow(needs, agents, 2, &|_| true, &mut left);
}

/// NEEDS YOU and the agents in `room` rows: the first level that fits
/// whole, its leftover rows given back ([`fill`]); else the last level cut,
/// the least urgent rows (the last first) giving way to a `+N` row, NEEDS
/// YOU only once no agent row is left to give. → (needs, agents, the
/// level: LAST + 1 for cut).
fn choose(view: &ViewModel, k: K, room: usize) -> (Vec<Row>, Vec<Row>, u8) {
    let height = |v: &[It]| v.iter().map(It::height).sum::<usize>();
    let flat = |v: Vec<It>| v.into_iter().flat_map(It::rows).collect::<Vec<Row>>();
    for level in 0..=LAST {
        let (mut needs, mut agents) = body(view, k, level);
        let used = height(&needs) + height(&agents);
        if used <= room {
            fill(&mut needs, &mut agents, room - used);
            return (flat(needs), flat(agents), level);
        }
    }
    // (The last level: every item one row, no dividers.)
    let (needs, agents) = body(view, k, LAST);
    let mut needs: Vec<Row> = needs.into_iter().filter(|i| i.shown).map(It::first).collect();
    let mut agents: Vec<It> = agents.into_iter().filter(|i| i.shown).collect();
    if room == 0 {
        return (Vec::new(), Vec::new(), LAST + 1);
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
        return (needs, Vec::new(), LAST + 1);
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
    let mut rows: Vec<Row> = agents.into_iter().map(It::first).collect();
    rows.push(more);
    (needs, rows, LAST + 1)
}

// ---------------------------------------------------------------- the top

/// The 5h window: status-right's `S`, else the first one shown.
fn five_hours(bar: &Bar) -> Option<&Usage> {
    bar.usage.iter().find(|u| u.label == "S").or_else(|| bar.usage.first())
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

/// The dock's rows, where its spaces are, and where PARKED is (row
/// indices within it).
struct Dock {
    rows: Vec<Row>,
    spaces: Option<(usize, usize)>,
    parked: Option<usize>,
}

/// A space as a dock cap: ` N` (the rail ` N `; its ⌘N, else its initial; a
/// pending one `+`): the client's solid in its chip colour (red while the
/// prefix is armed), bold; any other quiet (the digit in its colour on its
/// tint).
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
    } else {
        let c = space_colour(sp);
        Seg { bold: false, ..quiet_cap(text, c, Ink::Pal(PANEL)) }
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
/// than a row is cut on its own), each row on the dock's panel colour.
fn flow(pieces: &[Piece], w: usize) -> Dock {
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
            let mut row = line(w, segs).bg(Some(Ink::Pal(PANEL)));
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
        let d = flow(&pieces, k.w);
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
