//! The overview's pure half: a view and a size in, the whole screen out
//! ([`Frame`]): the header, the LEFT COLUMN (the sidebar's own frame,
//! [`crate::sidebar::layout::layout`] at [`LEFT_W`] columns: whichever view
//! `@sidebar_view` says, the same code, so it cannot drift), and the
//! regions ([`super::model`]) packed into the columns on its right. No I/O.
//!
//! ## The right-hand side
//!
//! The regions go into equal COLUMNS (as many of at least [`MIN_COL`]
//! cells as fit), in order, each where its bottom edge ends highest
//! (masonry; ties: the narrower, then the leftmost); a region may span up
//! to half the columns when that ends it higher (more work, more room). The
//! layout never reshuffles by state: the order is the bands'.
//!
//! A region is a box: `┌─ 1 main ──── 2 working · 5 idle─┐`, then its TASK
//! CARDS, its idle pins (`PINNED · idle`, a line each), its idle agents
//! folded on flowing `IDLE` lines, its shells on `shells` lines, its home.
//! A card is a box of its own: the state glyph, letter and title on its top
//! edge with the % done and its bar and the age (a state word for an agent
//! not working), the activity line (the sidebar card's second line), one
//! row per child (`↳`), and for an asking one `⏎ go there`.
//!
//! ## The ladder ([`Step`])
//!
//! The richest rung at which every region fits whole: full cards with
//! their kids' rows; then the kids fold into a `↳N` chip; then every card
//! is one line; then CUT: a region that does not fit whole takes the rows
//! left in the shortest column and counts the rest on a `… N more` line,
//! and a region with no room at all is counted on the side's last line
//! (`… N more in K regions`). Every agent and shell is on screen exactly
//! once or counted ([`Frame::covers`]).
//!
//! ## Sizes
//!
//! At [`MIN_W`] x [`MIN_H`] and up: the header (2 rows), the left column
//! ([`LEFT_W`]), a divider, the regions. Smaller: the sidebar's frame alone,
//! full size ([`Frame::narrow`]).

use super::model::{self, Kind, Region};
use crate::bands::BandOpts;
use crate::menu::letters::Letter;
use crate::model::Cat;
use crate::sidebar::layout::{self as sl, bold, clip_segs, fit, on, seg, width, Hue, Ink, Says, Seg, Target};
use crate::sidebar::status::tmux_colour;
use crate::text::wez::{clip, dwidth};
use crate::view::{Agent, Parked, ViewModel};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// The left column's width: the sidebar's frame, as a Full sidebar draws it.
pub const LEFT_W: u16 = 40;
/// Below this width (or [`MIN_H`] rows) the overview is the left column
/// alone, full size.
pub const MIN_W: u16 = 100;
pub const MIN_H: u16 = 30;
/// The header's rows (the title line and its rule).
pub const TOP: u16 = 2;
/// Where the regions start: the left column, the divider, a blank cell.
pub const RIGHT_X: u16 = LEFT_W + 2;
/// The narrowest column of regions.
pub const MIN_COL: usize = 44;
/// Cells between two columns.
const GAP: usize = 2;
/// A region's and a card's border ink; the selection's ground.
const EDGE: Hue = "surface2";
const SEL_BG: Hue = "sel";

/// The rung of the ladder the right-hand side settled on (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Full,
    NoKids,
    OneLine,
    Cut,
}

pub const STEPS: [Step; 4] = [Step::Full, Step::NoKids, Step::OneLine, Step::Cut];

/// Something on the right a press or the selection lands on: an agent's
/// card or line, a fold line's name, a shell, a space's home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    /// What ⏎ (or a click) does: [`Target::Go`] for an agent,
    /// [`Target::Shell`] a shell, [`Target::Session`] a home.
    pub target: Target,
    /// Its identity across frames: the window id (`home:<space>` for a
    /// home), what the selection holds.
    pub key: String,
    /// The window's letter: pressing it selects this.
    pub letter: Option<Letter>,
    /// The region it is in (⇥ steps between regions).
    pub region: usize,
    /// An asking agent's (the first selection when he is on none).
    pub asks: bool,
    /// The rows arrows measure it by: a card's own rows above its kids'
    /// (each kid row a hit of its own, inside the card's), else `h`.
    pub nav_h: u16,
}

impl Hit {
    pub fn contains(&self, x: u16, y: u16) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    /// Its middle, for moving between hits.
    pub fn centre(&self) -> (f64, f64) {
        (f64::from(self.x) + f64::from(self.w) / 2.0, f64::from(self.y) + f64::from(self.nav_h) / 2.0)
    }
}

/// One run of text at a place on screen (the header and the right side).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub x: u16,
    pub y: u16,
    pub segs: Vec<Seg>,
}

/// One whole screen.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    /// The sidebar's frame: the left column, or the whole screen when
    /// [`Frame::narrow`].
    pub left: sl::Frame,
    /// Its top-left cell.
    pub left_at: (u16, u16),
    /// Too small for the regions: the sidebar's frame alone.
    pub narrow: bool,
    /// The header and the right side, every cell they draw.
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    /// The right side's accounting: one entry per agent or shell each line
    /// stands for (drawn, folded or counted), keyed (session, window id).
    pub covers: Vec<(String, String)>,
    pub step: Option<Step>,
    /// A spinner is on screen (left or right): redraw on the spinner's clock.
    pub spin: bool,
    /// The regions, as many as were laid out, by title (tests, the header).
    pub titles: Vec<String>,
    /// Each laid-out region's (title, columns spanned, folded as dormant).
    pub regions: Vec<(String, usize, bool)>,
    /// The dormancy and stale thresholds the right side went by (seconds):
    /// the left column's own (`Bar::fold_after`, `Bar::stale_after`).
    pub fold_after: i64,
    pub stale_after: i64,
    /// Every lettered agent and shell of the VIEW, drawn or not, and where
    /// its letter goes: a letter for one counted in `… N more` still works.
    pub letters: Vec<(Letter, Target)>,
}

impl Frame {
    /// What a press at (x, y) acts on: the left column's own target (the
    /// sidebar's), else the right side's hit.
    pub fn target(&self, x: u16, y: u16) -> Option<Target> {
        let (lx, ly) = self.left_at;
        let lw = if self.narrow { self.width } else { LEFT_W };
        if x >= lx && x < lx + lw && y >= ly {
            return self.left.target(x - lx, y - ly).cloned();
        }
        self.hit_at(x, y).map(|h| h.target.clone())
    }

    /// The hit at (x, y): the smallest holding it (a kid's row inside its
    /// card is the kid).
    pub fn hit_at(&self, x: u16, y: u16) -> Option<&Hit> {
        self.hits.iter().filter(|h| h.contains(x, y)).min_by_key(|h| u32::from(h.w) * u32::from(h.h))
    }

    /// Where letter `l` goes, from the view.
    pub fn letter(&self, l: Letter) -> Option<&Target> {
        self.letters.iter().find(|(k, _)| *k == l).map(|(_, t)| t)
    }

    pub fn hit(&self, key: &str) -> Option<&Hit> {
        self.hits.iter().find(|h| h.key == key)
    }
}

/// What the frame needs besides the view.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The left column's options (the sidebar's [`sl::Opts`]: its bar, the
    /// pause, the spinner frame, the clock, the open families).
    pub left: sl::Opts,
    /// The dormancy and stale thresholds (`@space_fold_hours`,
    /// `@agent_stale_after`); None: the defaults.
    pub fold_after: Option<i64>,
    pub stale_after: Option<i64>,
    /// The local clock's `HH:MM` for the header ("" leaves it out).
    pub clock: String,
    /// Why the last jump failed: said on the header line until the next key.
    pub msg: Option<String>,
}

/// The whole screen.
pub fn layout(view: &ViewModel, width: u16, height: u16, opts: &Opts) -> Frame {
    let mut f = Frame { width, height, ..Frame::default() };
    let left_opts = sl::Opts { mode: crate::sidebar::mode::Mode::Full, ..opts.left.clone() };
    f.letters = letters(view);
    if width < MIN_W || height < MIN_H {
        f.narrow = true;
        f.left = quiet(sl::layout(view, width, height, &left_opts));
        f.spin = f.left.spin;
        f.hits = left_hits(view, &f.left);
        return f;
    }
    f.left = quiet(sl::layout(view, LEFT_W, height - TOP, &left_opts));
    f.left_at = (0, TOP);
    let now = opts.left.now.unwrap_or(view.now);
    let cx = Cx { now, spin: opts.left.spin };
    let prepared = model::prepare(view);
    let bo = BandOpts {
        now,
        // (The left column's own thresholds, so both halves agree.)
        fold_after: opts.fold_after.or(opts.left.bar.fold_after).unwrap_or(crate::view::FOLD_AFTER_DEFAULT),
        stale_after: opts.stale_after.or(opts.left.bar.stale_after).unwrap_or(crate::view::STALE_AFTER_DEFAULT),
        shells: prepared.shells,
    };
    (f.fold_after, f.stale_after) = (bo.fold_after, bo.stale_after);
    let regions = model::regions(&prepared, bo);
    f.lines.extend(header(view, &prepared, &regions, usize::from(width), opts));
    let rw = usize::from(width - RIGHT_X);
    let rh = usize::from(height - TOP);
    let side = right(&regions, rw, rh, cx);
    for (x, y, l) in side.lines {
        f.lines.push(Line { x: RIGHT_X + x as u16, y: TOP + y as u16, segs: l });
    }
    f.hits = side.hits.into_iter().map(|h| Hit { x: h.x + RIGHT_X, y: h.y + TOP, ..h }).collect();
    f.covers = side.covers;
    f.step = Some(side.step);
    f.spin = f.left.spin || side.spin;
    f.titles = side.titles;
    f.regions = side.regions;
    f
}

/// The clock and the spinner frame the right side is drawn with.
#[derive(Debug, Clone, Copy)]
struct Cx {
    now: f64,
    spin: usize,
}

/// The sidebar frame with only the targets the overview acts on: a jump
/// (an agent, a shell, a space, a pending space, a held row). Its chips
/// that act in place (answer, diff, kids, fold, toast, the dock's buttons)
/// get no hit here, so nothing looks clickable that does nothing.
fn quiet(mut f: sl::Frame) -> sl::Frame {
    for r in &mut f.rows {
        r.targets.retain(|(_, _, t)| jumps(t));
    }
    f
}

/// A target the overview acts on: it goes somewhere.
pub fn jumps(t: &Target) -> bool {
    matches!(t, Target::Go { .. } | Target::Shell { .. } | Target::Session(_) | Target::Pending(_) | Target::Held { .. })
}

/// Every lettered agent (kids too) and shell of `view`, and where its
/// letter goes.
fn letters(view: &ViewModel) -> Vec<(Letter, Target)> {
    let p = model::prepare(view);
    let mut out: Vec<(Letter, Target)> = Vec::new();
    let agents = p.agents().chain(&p.pinned).chain(&p.desk).chain(p.needs.iter().map(|n| &n.agent)).flat_map(|a| std::iter::once(a).chain(&a.nested));
    for a in agents {
        if let Some(l) = a.letter {
            if !out.iter().any(|(k, _)| *k == l) {
                out.push((l, go(a)));
            }
        }
    }
    for s in p.spaces.iter().flat_map(|s| s.plain.iter()).filter(|s| !s.home) {
        if let Some(l) = s.letter {
            if !out.iter().any(|(k, _)| *k == l) {
                out.push((l, Target::Shell { win: s.window_id.clone(), session: s.session.clone() }));
            }
        }
    }
    out
}

/// Too small for the regions: the sidebar frame's own rows are what moves
/// and letters select (each window once, its first row).
fn left_hits(view: &ViewModel, left: &sl::Frame) -> Vec<Hit> {
    let prepared = model::prepare(view);
    let all: Vec<&Agent> = prepared
        .agents()
        .chain(&prepared.pinned)
        .chain(&prepared.desk)
        .chain(prepared.spaces.iter().flat_map(|s| s.plain.iter()))
        .flat_map(|a| std::iter::once(a).chain(&a.nested))
        .collect();
    let mut out: Vec<Hit> = Vec::new();
    for (y, row) in left.rows.iter().enumerate() {
        for (x0, x1, t) in &row.targets {
            let key = match t {
                Target::Go { win, .. } | Target::Shell { win, .. } => win.clone(),
                Target::Session(s) => format!("home:{s}"),
                _ => continue,
            };
            if out.iter().any(|h| h.key == key) {
                continue;
            }
            let a = all.iter().find(|a| a.window_id == key);
            out.push(Hit {
                x: *x0,
                y: y as u16,
                w: x1.saturating_sub(*x0).max(1),
                h: 1,
                target: t.clone(),
                letter: a.and_then(|a| a.letter),
                asks: a.is_some_and(|a| a.cat == Some(Cat::NeedsInput)),
                key,
                region: y,
                nav_h: 1,
            });
        }
    }
    out
}

// ---------------------------------------------------------------- the header

/// The title line and its rule: what is out, in one line; where ⏎ and esc
/// take him.
fn header(view: &ViewModel, prepared: &ViewModel, regions: &[Region], w: usize, opts: &Opts) -> Vec<Line> {
    let spaces = regions.iter().filter(|r| r.kind == Kind::Space).count();
    let roots: Vec<&Agent> = regions.iter().flat_map(|r| r.cards.iter().chain(&r.idle).chain(&r.pinned)).copied().collect();
    let agents: Vec<&Agent> = roots.iter().flat_map(|a| std::iter::once(*a).chain(&a.nested)).collect();
    let working = agents.iter().filter(|a| a.cat == Some(Cat::Working)).count();
    let shells: usize = regions.iter().map(|r| r.shells.len()).sum();
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut facts = vec![plural(spaces, "space", "spaces")];
    let mut a = plural(agents.len(), "agent", "agents");
    let mut busy = Vec::new();
    if working > 0 {
        busy.push(format!("{working} working"));
    }
    if !view.needs.is_empty() {
        busy.push(format!("{} need{} you", view.needs.len(), if view.needs.len() == 1 { "s" } else { "" }));
    }
    if !busy.is_empty() {
        a = format!("{a} ({})", busy.join(", "));
    }
    facts.push(a);
    facts.push(plural(shells, "shell", "shells"));
    // Where esc goes back to: the client's window, its place and letter.
    let here = view.cur_win.as_deref().and_then(|w| {
        prepared.agents().chain(&prepared.pinned).chain(&prepared.desk).chain(prepared.spaces.iter().flat_map(|s| s.plain.iter())).find(|a| a.window_id == w)
    });
    // The mock's `13:24 · ⌥W ⇥ / esc → back to main:7 t`.
    let back = |clock: bool| {
        let mut right = Vec::new();
        // A jump that failed says why, in place of the way back, until the
        // next key.
        if let Some(m) = opts.msg.as_deref().filter(|m| !m.is_empty()) {
            right.push(bold("✕ ", "red"));
            right.push(seg(m.to_string(), "red"));
            right.push(seg(" ", "text"));
            return right;
        }
        if clock && !opts.clock.is_empty() {
            right.push(seg(format!("{} · ", opts.clock), "overlay2"));
        }
        right.push(bold("a-z", "blue"));
        right.push(seg(" select · ", "overlay2"));
        right.push(bold("⏎", "blue"));
        right.push(seg(" go · ", "overlay2"));
        right.push(bold("⌥W ⇥", "blue"));
        right.push(seg(" / ", "overlay2"));
        right.push(bold("esc", "blue"));
        right.push(seg(" → back", "overlay2"));
        if let Some(a) = here {
            right.push(seg(format!(" to {}", a.place()), "overlay2"));
            if let Some(l) = a.letter {
                right.push(bold(format!(" {}", letter_text(l)), "lavender"));
            }
        }
        right.push(seg(" ", "text"));
        right
    };
    // The richest that fits: the tagline goes first, then the clock, then
    // the facts from the end.
    let line = |tag: bool, nfacts: usize| {
        let mut left = vec![bold(" OVERVIEW", "text")];
        if tag {
            left.push(seg(" · everything running now", "overlay2"));
        }
        for f in &facts[..nfacts] {
            left.push(seg(format!(" · {f}"), "overlay2"));
        }
        left
    };
    let mut forms = vec![(line(true, facts.len()), back(true)), (line(false, facts.len()), back(true)), (line(false, facts.len()), back(false))];
    for n in (0..facts.len()).rev() {
        forms.push((line(false, n), back(false)));
    }
    let n = forms.len();
    let (left, right) = forms.into_iter().enumerate().find(|(i, (l, r))| *i + 1 == n || width(l) + width(r) < w).map(|(_, f)| f).unwrap_or_default();
    vec![
        Line { x: 0, y: 0, segs: fit(w, left, right, None) },
        Line { x: 0, y: 1, segs: vec![seg("─".repeat(w), "surface1")] },
    ]
}

/// A letter as typed: `a`, `;a`.
pub fn letter_text(l: Letter) -> String {
    match l {
        Letter::Single(c) => c.to_string(),
        Letter::Overflow(c) => format!(";{c}"),
    }
}

// ---------------------------------------------------------------- one line

/// One line of a region or card, exactly its width: its text, the hits on
/// it (x relative to the line; a box's hit is on its top line, `h` rows
/// tall), and who it stands for.
#[derive(Debug, Clone, Default)]
struct PLine {
    segs: Vec<Seg>,
    hits: Vec<RHit>,
    covers: Vec<(String, String)>,
    anim: bool,
}

#[derive(Debug, Clone)]
struct RHit {
    x: usize,
    w: usize,
    h: usize,
    target: Target,
    key: String,
    letter: Option<Letter>,
    asks: bool,
    nav_h: usize,
}

impl PLine {
    fn of(segs: Vec<Seg>) -> PLine {
        PLine { segs, ..PLine::default() }
    }
}

/// `a` and the kids on its card: what its card or line stands for.
fn covering(a: &Agent) -> Vec<(String, String)> {
    std::iter::once(a).chain(&a.nested).map(|k| (k.session.clone(), k.window_id.clone())).collect()
}

/// What a press on `a` does: go to its window (a pending space's claude:
/// [`crate::actions::Actions::go`] opens its popup).
fn go(a: &Agent) -> Target {
    Target::Go { win: a.window_id.clone(), session: a.session.clone() }
}

fn agent_hit(a: &Agent, x: usize, w: usize, h: usize) -> RHit {
    RHit { x, w, h, target: go(a), key: a.window_id.clone(), letter: a.letter, asks: a.cat == Some(Cat::NeedsInput), nav_h: h }
}

/// An agent's state as glyph, word and ink: the sidebar's own
/// ([`sl::word_at`]: `⠹ working`, `◉ asks`, `✕ error`, `✓ done`, `⏸ paused`,
/// back from a snooze); idle (or a shell) says nothing.
fn look(a: &Agent, cx: Cx) -> (&'static str, &'static str, Hue) {
    match sl::word_at(a, cx.spin) {
        Some(w) => (w.glyph, w.word, w.hue),
        None => ("", "", "overlay2"),
    }
}

fn age(a: &Agent, cx: Cx) -> String {
    crate::text::ago(a.since, cx.now)
}

/// The space colour of `a`'s letter (peach without one).
fn space_ink(view_space: Option<&crate::view::Space>) -> Ink {
    view_space.and_then(|s| tmux_colour(&s.color)).unwrap_or(Ink::Pal("peach"))
}

/// `k ` bold in `ink`; `· ` past the letter pool (no letter to type).
fn letter_seg(a: &Agent, ink: Ink) -> Vec<Seg> {
    match a.letter {
        Some(l) => vec![bold(format!("{} ", letter_text(l)), ink)],
        None => vec![seg("· ", sl::PLACEHOLDER)],
    }
}

/// The % done (`40% ████░░░░░░`, or `?%`, `⋯`) of a working agent.
fn pct_segs(a: &Agent, cx: Cx, bar: bool) -> Vec<Seg> {
    let Some(c) = a.progress_cell(cx.now) else { return Vec::new() };
    let (hue, b) = sl::pct_ink(c, "overlay2");
    let t = c.text().trim().to_string();
    let mut v = vec![if b { bold(t, hue) } else { seg(t, hue) }];
    if let (true, Some(p)) = (bar, c.pct()) {
        let n = (usize::from(p.min(100)) * 10 + 50) / 100;
        v.push(seg(" ", "text"));
        v.push(seg("█".repeat(n), sl::PCT_HUE));
        v.push(seg("░".repeat(10 - n), "surface1"));
    }
    v
}

/// The kids chip of a folded family: `↳3`, `↳3·2⠋`.
fn kids_chip(a: &Agent, cx: Cx) -> Vec<Seg> {
    if a.nested.is_empty() {
        return Vec::new();
    }
    let n = a.nested.len();
    let busy = a.nested.iter().filter(|k| k.cat == Some(Cat::Working)).count();
    let mut v = vec![seg(format!(" ↳{n}"), "overlay2")];
    if busy > 0 {
        v.push(seg(format!("·{busy}{}", sl::SPIN[cx.spin % sl::SPIN.len()]), "blue"));
    }
    v
}

/// The activity line (the sidebar card's second line, [`sl::says`]).
fn activity(a: &Agent, cx: Cx) -> Vec<Seg> {
    match sl::says(a, cx.now) {
        Says::Now(t) => vec![seg("› ", "blue"), seg(t, "text")],
        Says::Said(t) if a.cat == Some(Cat::NeedsInput) => {
            vec![seg(if a.detail_kind == "perm" { "perm: " } else { "asks: " }, "yellow"), seg(t, "text")]
        }
        Says::Said(t) => vec![seg(t, "overlay2")],
        Says::Prompt(t) => vec![seg(sl::PROMPT_MARK, sl::PLACEHOLDER), seg(t, "overlay2")],
        Says::Nothing => vec![seg(sl::placeholder(a), sl::PLACEHOLDER)],
    }
}

/// The right side of a card's top edge or line: % done and its bar and the
/// age while working, else the state word and the age; the richest of its
/// forms that leaves the title `keep` cells in `room`.
fn card_right(a: &Agent, cx: Cx, room: usize, keep: usize, one_line: bool) -> Vec<Seg> {
    let (_, word, hue) = look(a, cx);
    let ag = age(a, cx);
    let mut forms: Vec<Vec<Seg>> = Vec::new();
    if a.cat == Some(Cat::Working) {
        let p = pct_segs(a, cx, true);
        if !p.is_empty() && !one_line {
            forms.push([p, vec![seg(format!(" {ag}"), "overlay2")]].concat());
        }
        let p = pct_segs(a, cx, false);
        forms.push([p, vec![seg(format!(" {ag}"), "overlay2")]].concat());
    } else if !word.is_empty() {
        forms.push(vec![bold(word, hue), seg(format!(" · {ag}"), "overlay2")]);
    }
    forms.push(vec![seg(ag.clone(), "overlay2")]);
    forms.push(Vec::new());
    forms.into_iter().find(|f| width(f) + keep <= room).unwrap_or_default()
}

/// The glyph, letter and title of a card or line, with its kids chip when
/// its family is folded.
fn title_segs(a: &Agent, ink: Ink, cx: Cx, chip: bool) -> Vec<Seg> {
    let (g, _, hue) = look(a, cx);
    let mut v = Vec::new();
    if !g.is_empty() {
        v.push(bold(format!("{g} "), hue));
    }
    v.extend(letter_seg(a, ink));
    v.push(if a.cat.is_some_and(|c| c != Cat::Idle) { bold(a.title.clone(), "text") } else { seg(a.title.clone(), "text") });
    if chip {
        v.extend(kids_chip(a, cx));
    }
    v
}

// ---------------------------------------------------------------- cards

/// A task card as a box `w` wide: its top edge (glyph, letter, title; %
/// done, bar and age), the activity line, its kids' rows (`kids`), and for
/// an asking one `⏎ go there`.
fn card_box(a: &Agent, ink: Ink, w: usize, cx: Cx, kids: bool) -> Vec<PLine> {
    let w = w.max(8);
    let edge = |t: &str| seg(t, EDGE);
    let inner = w - 4;
    let mut title = title_segs(a, ink, cx, !kids);
    title.push(seg(" ", "text"));
    // ┌─ <title> ─…─ <right>─┐: the title keeps 12 cells when it can.
    let room = w - 5;
    let right = card_right(a, cx, room.saturating_sub(3), width(&title).min(12), false);
    let mut right_segs = Vec::new();
    if !right.is_empty() {
        right_segs.push(seg(" ", "text"));
        right_segs.extend(right);
    }
    let mut top = vec![edge("┌─ ")];
    top.extend(fit(w - 5, title, right_segs, Some(('─', EDGE))));
    top.push(edge("─┐"));
    // (`fit` pads with the fill only between: one more `─` before the right.)
    let body = |segs: Vec<Seg>| -> PLine {
        let mut v = vec![edge("│ ")];
        v.extend(fit(inner, segs, vec![], None));
        v.push(edge(" │"));
        PLine::of(v)
    };
    let mut lines = vec![PLine { segs: top, ..PLine::default() }];
    lines.push(body(activity(a, cx)));
    if kids {
        for k in a.family() {
            let (g, word, hue) = look(k, cx);
            let pad = "  ".repeat(usize::from(k.depth.saturating_sub(1)).min(2));
            let left = vec![seg(format!("{pad}↳ "), "overlay2"), seg(k.kid_title().to_string(), if word.is_empty() { "overlay2" } else { "text" })];
            let mut right = Vec::new();
            if !g.is_empty() {
                right.push(seg(format!("{g} "), hue));
            }
            right.push(seg(age(k, cx), "overlay2"));
            let mut v = vec![edge("│ ")];
            v.extend(fit(inner, left, right, None));
            v.push(edge(" │"));
            let mut l = PLine::of(v);
            l.anim = k.cat == Some(Cat::Working);
            // The kid's own row: a press or ⏎ there goes to the KID.
            l.hits.push(agent_hit(k, 0, w, 1));
            lines.push(l);
        }
    }
    if a.cat == Some(Cat::NeedsInput) {
        lines.push(body(vec![bold("⏎", "blue"), seg(" go there", "overlay2")]));
    }
    lines.push(PLine::of(vec![edge(&format!("└{}┘", "─".repeat(w - 2)))]));
    let h = lines.len();
    let mut hit = agent_hit(a, 0, w, h);
    if kids && !a.nested.is_empty() {
        hit.nav_h = 2; // its top edge and activity line, above the kids
    }
    lines[0].hits.push(hit);
    lines[0].covers = covering(a);
    lines[0].anim = a.cat == Some(Cat::Working) || a.nested.iter().any(|k| k.cat == Some(Cat::Working));
    lines
}

/// A task card on one line `w` wide: glyph, letter, title (kids chip), %
/// or state word, age.
fn card_line(a: &Agent, ink: Ink, w: usize, cx: Cx) -> PLine {
    let title = title_segs(a, ink, cx, true);
    let right = card_right(a, cx, w, width(&title).min(12), true);
    let mut r = Vec::new();
    if !right.is_empty() {
        r.push(seg(" ", "text"));
        r.extend(right);
    }
    PLine {
        segs: fit(w, title, r, None),
        hits: vec![agent_hit(a, 0, w, 1)],
        covers: covering(a),
        anim: a.cat == Some(Cat::Working) || a.nested.iter().any(|k| k.cat == Some(Cat::Working)),
    }
}

// ---------------------------------------------------------------- folds

/// One thing on a flowing line: its text, its hit, who it stands for.
struct Item {
    segs: Vec<Seg>,
    hit: Option<(Target, String, Option<Letter>)>,
    covers: Vec<(String, String)>,
}

/// `label` then `items` flowing over as many lines of `w` as they need
/// (continuations indented under the first item); every item kept (one
/// wider than a line is clipped).
fn flow(label: &str, items: Vec<Item>, w: usize, sep: &str) -> Vec<PLine> {
    let lead = dwidth(label) + 2;
    let indent = if lead * 2 > w { 0 } else { lead };
    let mut out: Vec<PLine> = Vec::new();
    let mut cur = PLine::of(vec![bold(label.to_string(), sl::LABEL), seg("  ", "text")]);
    let mut x = lead;
    let mut first = true;
    for it in items {
        let sw = dwidth(sep);
        let iw = width(&it.segs);
        let need = if first { iw } else { sw + iw };
        if !first && x + need > w {
            cur.segs = fit(w, cur.segs, vec![], None);
            out.push(std::mem::take(&mut cur));
            cur = PLine::of(vec![seg(" ".repeat(indent), "text")]);
            x = indent;
            first = true;
        }
        if !first {
            cur.segs.push(seg(sep.to_string(), "overlay"));
            x += sw;
        }
        let segs = clip_segs(it.segs, w.saturating_sub(x));
        let iw = width(&segs);
        if let Some((target, key, letter)) = it.hit {
            if iw > 0 {
                cur.hits.push(RHit { x, w: iw, h: 1, target, key, letter, asks: false, nav_h: 1 });
            }
        }
        cur.covers.extend(it.covers);
        cur.segs.extend(segs);
        x += iw;
        first = false;
    }
    cur.segs = fit(w, clip_segs(cur.segs, w), vec![], None);
    out.push(cur);
    out
}

fn idle_item(a: &Agent, ink: Ink, cx: Cx) -> Item {
    let mut segs = letter_seg(a, ink);
    segs.push(seg(clip(&a.title, 24), "text"));
    segs.extend(kids_chip(a, cx));
    segs.push(seg(format!(" {}", age(a, cx)), "overlay2"));
    Item { segs, hit: Some((go(a), a.window_id.clone(), a.letter)), covers: covering(a) }
}

fn shell_item(s: &Agent, ink: Ink) -> Item {
    let mut segs = letter_seg(s, ink);
    segs.push(seg(clip(&s.shell, 18), "green"));
    let target = Target::Shell { win: s.window_id.clone(), session: s.session.clone() };
    Item { segs, hit: Some((target, s.window_id.clone(), s.letter)), covers: vec![(s.session.clone(), s.window_id.clone())] }
}

/// An idle pin, a line of its own: its ⌥W digit, letter, title, age.
fn pin_line(a: &Agent, ink: Ink, w: usize, cx: Cx) -> PLine {
    let mut left = Vec::new();
    if let Some(k) = a.pin_key {
        left.push(seg(format!("⌥W {k} "), "overlay2"));
    }
    left.extend(letter_seg(a, ink));
    left.push(seg(a.title.clone(), "text"));
    left.extend(kids_chip(a, cx));
    PLine { segs: fit(w, left, vec![seg(format!(" {}", age(a, cx)), "overlay2")], None), hits: vec![agent_hit(a, 0, w, 1)], covers: covering(a), anim: false }
}

fn parked_line(p: &Parked, w: usize) -> PLine {
    let words: Vec<&str> = [p.origin.as_str(), p.state_words.as_str(), p.age.as_str()].into_iter().filter(|w| !w.is_empty()).collect();
    let right = vec![seg(format!(" {}", words.join(" · ")), "overlay2")];
    // A press brings it back, as the menu's PARKED row does (Actions::go:
    // an entry reopens, a held window unstashes).
    let a = &p.agent;
    PLine {
        segs: fit(w, vec![seg(a.title.clone(), "text")], right, None),
        covers: vec![(a.session.clone(), a.window_id.clone())],
        hits: vec![RHit { x: 0, w, h: 1, target: go(a), key: a.window_id.clone(), letter: a.letter, asks: false, nav_h: 1 }],
        anim: false,
    }
}

/// The home line: `home  <what it runs>` and `⌘N`; a press goes home.
fn home_line(r: &Region, w: usize) -> Option<PLine> {
    let sp = r.space?;
    let mut left = vec![bold("home", sl::LABEL)];
    if let Some(h) = r.home.filter(|h| !h.shell.is_empty()) {
        left.push(seg(format!("  {}", h.shell), "green"));
    }
    if !sp.path_short.is_empty() {
        left.push(seg(format!("  {}", sp.path_short), "overlay2"));
    }
    let right = sp.index.map(|n| vec![seg(format!(" ⌘{n}"), "overlay2")]).unwrap_or_default();
    let segs = fit(w, left, right, None);
    let target = if sp.pending.is_some() { Target::Pending(sp.pending.clone().unwrap_or_default()) } else { Target::Session(sp.name.clone()) };
    let hit = RHit { x: 0, w, h: 1, target, key: format!("home:{}", sp.name), letter: None, asks: false, nav_h: 1 };
    Some(PLine { segs, hits: vec![hit], ..PLine::default() })
}

// ---------------------------------------------------------------- regions

/// A region's blocks at `step`, `w` wide: each block's lines (a block is
/// never split across sub-columns).
fn blocks(r: &Region, step: Step, w: usize, cx: Cx) -> Vec<Vec<PLine>> {
    let ink = space_ink(r.space);
    let mut out: Vec<Vec<PLine>> = Vec::new();
    for a in &r.cards {
        let ink = if r.kind == Kind::Desk { Ink::Pal("peach") } else { ink };
        out.push(match step {
            Step::Full => card_box(a, ink, w, cx, true),
            Step::NoKids => card_box(a, ink, w, cx, false),
            Step::OneLine | Step::Cut => vec![card_line(a, ink, w, cx)],
        });
    }
    if !r.pinned.is_empty() {
        let mut v = vec![PLine::of(fit(w, vec![bold("PINNED", sl::LABEL), seg(" · idle", "overlay2")], vec![], None))];
        v.extend(r.pinned.iter().map(|a| pin_line(a, ink, w, cx)));
        out.push(v);
    }
    if !r.idle.is_empty() {
        out.push(flow("IDLE", r.idle.iter().map(|a| idle_item(a, ink, cx)).collect(), w, " · "));
    }
    if !r.shells.is_empty() {
        out.push(flow("shells", r.shells.iter().map(|s| shell_item(s, ink)).collect(), w, "   "));
    }
    if !r.parked.is_empty() {
        out.push(r.parked.iter().map(|p| parked_line(p, w)).collect());
    }
    if let Some(h) = home_line(r, w) {
        out.push(vec![h]);
    }
    out
}

/// A region's box `w` wide holding `cols` lines side by side (sub-columns
/// of `sub` cells, 2 apart), `rows` tall inside.
fn region_box(r: &Region, w: usize, cols: Vec<Vec<PLine>>, sub: usize) -> Vec<PLine> {
    let edge = |t: &str| seg(t, EDGE);
    let ink = space_ink(r.space);
    let title_ink = match r.kind {
        Kind::Space if r.dormant => Ink::Pal("overlay2"),
        Kind::Space => ink,
        Kind::Desk => Ink::Pal("peach"),
        Kind::Parked => Ink::Pal(sl::LABEL),
    };
    let title = r.title();
    let (num, name) = match (r.kind, title.split_once(' ')) {
        (Kind::Space, Some((n, rest))) if n.chars().all(|c| c.is_ascii_digit()) => (Some(n.to_string()), rest.to_string()),
        _ => (None, title.clone()),
    };
    let mut left = Vec::new();
    if let Some(n) = num {
        left.push(on(format!(" {n} "), crate::sidebar::status::ink_on(ink), ink));
        left.push(seg(" ", "text"));
    }
    left.push(bold(name, title_ink));
    left.push(seg(" ", "text"));
    let mut right: Vec<Seg> = Vec::new();
    for (i, (n, word, hue)) in r.counts().into_iter().enumerate() {
        right.push(seg(if i == 0 { " " } else { " · " }, "overlay"));
        right.push(seg(format!("{n} {word}"), hue));
    }
    if !right.is_empty() {
        right.push(seg(" ", "text"));
    }
    let mut top = vec![edge("┌─ ")];
    let room = w - 5;
    let right = if width(&right) + width(&left).min(14) < room { right } else { Vec::new() };
    let mut r2 = Vec::new();
    if !right.is_empty() {
        r2.push(seg(" ", "text"));
        r2.extend(right);
    }
    top.extend(fit(room, left, r2, Some(('─', EDGE))));
    top.push(edge("─┐"));
    let rows = cols.iter().map(Vec::len).max().unwrap_or(0);
    let inner = w - 4;
    let mut out = vec![PLine::of(top)];
    for y in 0..rows {
        let mut line = PLine::of(vec![edge("│ ")]);
        let mut x = 2;
        for (k, col) in cols.iter().enumerate() {
            if k > 0 {
                line.segs.push(seg("  ", "text"));
                x += 2;
            }
            match col.get(y) {
                Some(l) => {
                    for h in &l.hits {
                        line.hits.push(RHit { x: h.x + x, ..h.clone() });
                    }
                    line.covers.extend(l.covers.iter().cloned());
                    line.anim |= l.anim;
                    line.segs.extend(l.segs.iter().cloned());
                }
                None => line.segs.push(seg(" ".repeat(sub), "text")),
            }
            x += sub;
        }
        let used = x - 2;
        if used < inner {
            line.segs.push(seg(" ".repeat(inner - used), "text"));
        }
        line.segs.push(edge(" │"));
        out.push(line);
    }
    out.push(PLine::of(vec![edge(&format!("└{}┘", "─".repeat(w - 2)))]));
    out
}

/// The width of a region spanning `s` columns of `colw`.
fn span_w(s: usize, colw: usize) -> usize {
    s * colw + (s - 1) * GAP
}

/// `r` laid out `w` wide in `s` sub-columns at `step`: its box's lines.
fn panel(r: &Region, step: Step, w: usize, s: usize, cx: Cx) -> Vec<PLine> {
    let inner = w.saturating_sub(4);
    let sub = (inner.saturating_sub(GAP * (s - 1)) / s).max(1);
    let bs = blocks(r, step, sub, cx);
    // The blocks in order over at most `s` sub-columns, the tallest as short
    // as it can be: the least height at which they go in `s` greedily.
    let hs: Vec<usize> = bs.iter().map(Vec::len).collect();
    let fits = |cap: usize| {
        let (mut n, mut cur) = (1, 0);
        for &h in &hs {
            if cur > 0 && cur + h > cap {
                n += 1;
                cur = 0;
            }
            cur += h;
        }
        n <= s
    };
    let lo = hs.iter().copied().max().unwrap_or(0);
    let cap = (lo..=hs.iter().sum::<usize>().max(lo)).find(|&c| fits(c)).unwrap_or(lo);
    let mut cols: Vec<Vec<PLine>> = vec![Vec::new()];
    for b in bs {
        let cur = cols.last_mut().expect("a column");
        if !cur.is_empty() && cur.len() + b.len() > cap {
            cols.push(b);
        } else {
            cur.extend(b);
        }
    }
    region_box(r, w, cols, sub)
}

/// The right side, laid out.
struct Side {
    regions: Vec<(String, usize, bool)>,
    lines: Vec<(usize, usize, Vec<Seg>)>,
    hits: Vec<Hit>,
    covers: Vec<(String, String)>,
    step: Step,
    spin: bool,
    titles: Vec<String>,
}

/// One region placed: its lines at (x, y).
struct Placed {
    region: usize,
    span: usize,
    x: usize,
    y: usize,
    lines: Vec<PLine>,
}

/// The regions in `rw` x `rh`: the richest rung at which all fit whole,
/// else cut (module doc).
fn right(regions: &[Region], rw: usize, rh: usize, cx: Cx) -> Side {
    let ncols = ((rw + GAP) / (MIN_COL + GAP)).max(1);
    let colw = (rw.saturating_sub(GAP * (ncols - 1)) / ncols).max(1);
    let cap = if regions.len() > 1 { ncols.div_ceil(2) } else { ncols };
    let mut placed = None;
    let mut step = Step::Cut;
    for s in [Step::Full, Step::NoKids, Step::OneLine] {
        if let Some(p) = pack(regions, s, ncols, colw, cap, rh, cx) {
            placed = Some((p, Vec::new()));
            step = s;
            break;
        }
    }
    let (placed, dropped) = placed.unwrap_or_else(|| cut(regions, ncols, colw, cap, rh, cx));
    let mut side = Side { regions: Vec::new(), lines: Vec::new(), hits: Vec::new(), covers: Vec::new(), step, spin: false, titles: Vec::new() };
    for p in &placed {
        side.titles.push(regions[p.region].title());
        side.regions.push((regions[p.region].title(), p.span, regions[p.region].dormant));
        for (dy, l) in p.lines.iter().enumerate() {
            let y = p.y + dy;
            if y >= rh {
                break;
            }
            side.lines.push((p.x, y, l.segs.clone()));
            side.covers.extend(l.covers.iter().cloned());
            side.spin |= l.anim;
            for h in &l.hits {
                side.hits.push(Hit {
                    x: (p.x + h.x) as u16,
                    y: y as u16,
                    w: h.w as u16,
                    h: h.h.min(rh - y) as u16,
                    target: h.target.clone(),
                    key: h.key.clone(),
                    letter: h.letter,
                    region: p.region,
                    asks: h.asks,
                    nav_h: h.nav_h.min(h.h).min(rh - y).max(1) as u16,
                });
            }
        }
    }
    if !dropped.is_empty() && rh > 0 {
        // The side's last line counts every region with no room at all.
        let mut who: Vec<(String, String)> = Vec::new();
        let mut names = Vec::new();
        for &i in &dropped {
            let r = &regions[i];
            names.push(r.title());
            for a in r.members() {
                who.extend(covering(a));
            }
        }
        let n = who.len();
        let text = format!("… {n} more in {} region{}: {}", dropped.len(), if dropped.len() == 1 { "" } else { "s" }, names.join(", "));
        side.lines.push((0, rh - 1, fit(rw, vec![seg(text, sl::LABEL)], vec![], None)));
        side.covers.extend(who);
    }
    side
}

/// `r`'s box at `step`: one column wide when that is no taller than the
/// side, else the fewest columns (up to `cap`) that are; (its span, its
/// lines). A wide box only for a region one column cannot hold, so no
/// half-empty two-column box takes the room a cut region needs.
fn shape(r: &Region, step: Step, colw: usize, cap: usize, rh: usize, cx: Cx) -> (usize, Vec<PLine>) {
    let mut last = None;
    for s in 1..=cap.max(1) {
        let lines = panel(r, step, span_w(s, colw), s, cx);
        if lines.len() <= rh {
            return (s, lines);
        }
        last = Some((s, lines));
    }
    last.expect("cap >= 1")
}

/// The column `s` wide where a box `h` tall ends highest (then the
/// leftmost): (its column, its top), or None when it fits nowhere.
fn slot(col_h: &[usize], s: usize, h: usize, rh: usize) -> Option<(usize, usize)> {
    (0..=col_h.len().saturating_sub(s))
        .map(|c| (c, col_h[c..c + s].iter().copied().max().unwrap_or(0)))
        .filter(|&(_, y)| y + h <= rh)
        .min_by_key(|&(c, y)| (y, c))
}

/// Every region whole at `step`, or None.
fn pack(regions: &[Region], step: Step, ncols: usize, colw: usize, cap: usize, rh: usize, cx: Cx) -> Option<Vec<Placed>> {
    let mut col_h = vec![0usize; ncols];
    let mut out = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        let (s, lines) = shape(r, step, colw, cap.min(ncols), rh, cx);
        let (c, y) = slot(&col_h, s, lines.len(), rh)?;
        for h in &mut col_h[c..c + s] {
            *h = y + lines.len() + 1;
        }
        out.push(Placed { region: i, span: s, x: c * (colw + GAP), y, lines });
    }
    Some(out)
}

/// The last rung: one-line cards; a region that does not fit whole takes
/// the rows left in the shortest column, its rest counted on a `… N more`
/// line; one with no room is dropped (the caller counts it on the side's
/// last line, which it keeps free).
fn cut(regions: &[Region], ncols: usize, colw: usize, cap: usize, rh: usize, cx: Cx) -> (Vec<Placed>, Vec<usize>) {
    let attempt = |rh: usize| {
        let mut col_h = vec![0usize; ncols];
        let mut out = Vec::new();
        let mut dropped = Vec::new();
        for (i, r) in regions.iter().enumerate() {
            let (s, lines) = shape(r, Step::Cut, colw, cap.min(ncols), rh, cx);
            if let Some((c, y)) = slot(&col_h, s, lines.len(), rh) {
                for h in &mut col_h[c..c + s] {
                    *h = y + lines.len() + 1;
                }
                out.push(Placed { region: i, span: s, x: c * (colw + GAP), y, lines });
                continue;
            }
            // The shortest column's rows left, if a box fits there at all.
            let (c, y) = col_h.iter().copied().enumerate().min_by_key(|&(c, y)| (y, c)).unwrap_or((0, 0));
            let room = rh.saturating_sub(y);
            if room < 4 {
                dropped.push(i);
                continue;
            }
            let lines = truncated(r, colw, room, cx);
            col_h[c] = y + lines.len() + 1;
            out.push(Placed { region: i, span: 1, x: c * (colw + GAP), y, lines });
        }
        (out, dropped)
    };
    let (out, dropped) = attempt(rh);
    if dropped.is_empty() {
        return (out, dropped);
    }
    // Keep the last row for the count of the dropped ones.
    attempt(rh.saturating_sub(1))
}

/// `r` one column wide in `room` rows: its lines in order while they fit,
/// the rest counted on one `… N more` line.
fn truncated(r: &Region, w: usize, room: usize, cx: Cx) -> Vec<PLine> {
    let inner = w.saturating_sub(4).max(1);
    let lines: Vec<PLine> = blocks(r, Step::Cut, inner, cx).into_iter().flatten().collect();
    if lines.len() + 2 <= room {
        return region_box(r, w, vec![lines], inner);
    }
    let keep = room.saturating_sub(3);
    let mut kept: Vec<PLine> = lines[..keep.min(lines.len())].to_vec();
    let rest: Vec<(String, String)> = lines[kept.len()..].iter().flat_map(|l| l.covers.iter().cloned()).collect();
    let more = PLine { segs: fit(inner, vec![seg(format!("… {} more", rest.len()), sl::LABEL)], vec![], None), covers: rest, ..PLine::default() };
    kept.push(more);
    region_box(r, w, vec![kept], inner)
}

// ---------------------------------------------------------------- painting

/// Draw `f` into `buf` (its area the frame's size), the selection (`sel`, a
/// [`Hit::key`]) lifted.
pub fn paint(f: &Frame, sel: Option<&str>, buf: &mut Buffer) {
    let area = buf.area;
    let canvas = Ink::Canvas.color();
    buf.set_style(area, Style::default().fg(crate::palette::color("text")).bg(canvas));
    if f.narrow {
        sl::paint(&f.left, buf);
        lift(f, sel, buf);
        return;
    }
    let (lx, ly) = f.left_at;
    let lh = f.height.saturating_sub(ly);
    // (Painted at the origin and copied: Buffer::merge overflows u16 on a
    // big screen.)
    let (cw, ch) = (LEFT_W.min(area.width.saturating_sub(lx)), lh.min(area.height.saturating_sub(ly)));
    let mut left = Buffer::empty(Rect::new(0, 0, cw, ch));
    sl::paint(&f.left, &mut left);
    for y in 0..ch {
        for x in 0..cw {
            buf[(area.x + lx + x, area.y + ly + y)] = left[(x, y)].clone();
        }
    }
    // The divider.
    for y in ly..f.height.min(area.height) {
        if LEFT_W < area.width {
            let st = Style::default().fg(sl::Ink::Pal("surface1").color()).bg(canvas);
            buf[(area.x + LEFT_W, area.y + y)].set_symbol("│").set_style(st);
        }
    }
    for l in &f.lines {
        if l.y < area.height && l.x < area.width {
            sl::put(buf, usize::from(l.x), area.y + l.y, &l.segs, canvas);
        }
    }
    lift(f, sel, buf);
}

/// The selection's ground under its hit (in either mode).
fn lift(f: &Frame, sel: Option<&str>, buf: &mut Buffer) {
    let area = buf.area;
    if let Some(h) = sel.and_then(|k| f.hit(k)) {
        let bg = Ink::Pal(SEL_BG).color();
        for y in h.y..(h.y + h.h).min(area.height) {
            for x in h.x..(h.x + h.w).min(area.width) {
                buf[(area.x + x, area.y + y)].set_bg(bg);
            }
        }
    }
}

/// A buffer as plain text lines (the cells under a wide glyph skipped, as a
/// terminal shows them): golden frames, `--once --plain`.
pub fn plain(buf: &Buffer) -> Vec<String> {
    crate::menu::render::dump(buf, false)
}
