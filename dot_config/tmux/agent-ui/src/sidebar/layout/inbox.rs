//! THE INBOX VIEW, full width (`@sidebar_view` `inbox`,
//! [`crate::view::ViewModel::view`]): the body drawn by lifecycle state over
//! every space instead of space by space. [`crate::bands::bands`]'
//! [`View::Inbox`] decides who is where and in what order; this file only
//! draws it and decides how much room each band gets. The scope plays no
//! part (every space, always), and there are no space headers: a card drawn
//! away from its space says where it lives (its key-cap's space colour, as
//! everywhere, and a SPACE TAG).
//!
//! ```text
//!  NEEDS YOU                         1    as today (parity with agent-jump.sh)
//!  ▌  c  Kua Yu focus timing   ◉ asks
//!  ▌  [C] Which deck?              2m
//!
//!  PINNED                  ⌥W 1   ● 1    as today, its cards naming their space
//!     q  class planning
//!     [C] > the plan       main · 1.9d
//!  KEPT                             1    PINNED's twin, right under it: no
//!     r  tax forms                       digit, `kept 2d` in the age slot
//!        > file the 1099  main · kept 2d
//!
//!  DESK              ⌥W / new  2         desk tabs ([`desk`]): not work out,
//!  ▎  g  scooter under $800  ⠋  40%     so outside WORKING and OPEN and
//!     h  in-unit laundry         12m     their counts; one row each, no tag
//!
//!  WORKING         next d 80% · ?1        turns in progress, oldest turn first
//!  ▎  d  Agent collaboration ⠹  80%     (rows never jump); the header's next
//!  ▎  [C] › Edit layout.rs  tmux · 3m    back (highest fresh %) and how many
//!  ▎  a  Master dashboard   ⠹  ?%        say `?%`; the card's % its main stat,
//!  ▎  [C] › cargo test      tmux · 8m    its second line naming its space
//!
//!  OPEN                              3    idle, newest return first: ONE row
//!     s  BBG TV feature        main 14h  each, the space tag in its colour
//!     k  Weekly Bus Factor      l&f 15h  before the age
//!     x  Todoist CS35L         schl 1.1d
//!
//!     j  ❯ ~/notes             notes      every space's shells, one row each,
//!     f  ❯ nvim  agent-ui      tmux       tagged; folded: one line of pills
//! ```
//!
//! THE LADDER (the frame's own steps come first, as in the by-space view:
//! the gaps, the dock's reserve, NEEDS YOU's second lines; then the body):
//!
//! 0. every card at full detail (a gap between the bands while rows allow);
//! 1. DESK folds first, its idle tabs oldest first then its working ones,
//!    into one `+N more · g Name, …` line (never the client's own); then
//!    OPEN folds from its oldest row up into one `+N more · k Name, …` line
//!    (each letter in its space's colour, a click on a name goes to it),
//!    down to that line and the cards that never fold (as in every other
//!    fold: the client's own, one just answered, freshly done or back from
//!    a snooze, anything not idle); then the shells fold into one line of
//!    pills;
//! 2. an open family goes to its strip;
//! 3. every card one line (PINNED's and WORKING's alike);
//! 4. OPEN and the shells go into ONE ` … N more` line, then WORKING's last
//!    cards join it: WORKING never loses a card before OPEN is wholly folded;
//! 5. PINNED itself is cut (the frame is shorter than its pins on one line).
//!
//! Every row records what it stands for ([`Row::covers`]): an asking agent's
//! NEEDS YOU card (its place here), a pin's, a desk row's, a working or open card's, a
//! fold, a shell row, a ` … N more` line; so a test proves each agent and
//! shell is on screen exactly once.
//!
//! COST: [`Body`] draws each card once per form a rung asks for (two lines
//! or one, the kid form; OPEN's and DESK's rows once per zebra parity) for the whole
//! frame, adds the rungs' heights up from those, and draws only the rung it
//! picks, so a frame costs a few draws per card however many times the
//! frame's steps ask (tests count them: `DRAWS`).

use super::{
    desk, age_of, agent_rows, agent_rows_with, back_age, bold, dim_line, etr_hue, expanded, fold_indent, fold_line, inner, key, name_ink, pin_block,
    section_header, seg, shade, shell_row_with, shells_line_by, short_title, space_ink, state_word, width, Cx, Key, KidForm, Row, Seg,
    Target, BACK_WORD, CREATING, DOING_MIN, LABEL, PCT_HUE, TAG_W, VIEW_KEY,
};
use crate::bands::{bands, cards_of, Card, Kind as BandKind, View};
use crate::model::Cat;
use crate::progress::Cell as Pct;
use std::cell::RefCell;
use std::rc::Rc;
use crate::text::sanitize;
use crate::text::wez::{clip, dwidth};
use crate::view::{Agent, ViewModel};

/// The inbox's state bands as this frame lays them out ([`bands`]): PINNED
/// is [`ViewModel::pinned`] itself, NEEDS YOU the view's list.
struct Parts<'a> {
    /// DESK ([`desk`]): the desk tabs, outside WORKING and OPEN.
    desk: Vec<Card<'a>>,
    working: Vec<Card<'a>>,
    open: Vec<Card<'a>>,
    shells: Vec<Card<'a>>,
}

fn parts<'a>(view: &'a ViewModel, cx: Cx) -> Parts<'a> {
    let bs = bands(view, View::Inbox, cx.rules());
    let take = |k: BandKind| cards_of(&bs, k).into_iter().copied().collect::<Vec<Card<'a>>>();
    Parts { desk: take(BandKind::Desk), working: take(BandKind::Working), open: take(BandKind::Open), shells: take(BandKind::Shells) }
}

/// One rung of the body's ladder (module doc).
#[derive(Debug, Clone, Copy)]
struct Rung {
    /// How many of DESK's FOLDABLE cards ([`desk::rank`]) stay rows, the
    /// most worth a row first; the rest go into its one folded line.
    desk: usize,
    /// PINNED's and WORKING's cards on two lines.
    two: bool,
    /// How many of OPEN's FOLDABLE cards ([`Body::folds`]) stay rows, the
    /// first in the band's order; the rest go into its one folded line.
    open: usize,
    /// The shells in one line of pills.
    shells_fold: bool,
    /// How an open family is drawn.
    kids: KidForm,
    /// Cut: WORKING keeps this many cards, and one ` … N more` line stands
    /// for the rest of it, all of OPEN and the shells.
    cut: Option<usize>,
}

#[cfg(test)]
thread_local! {
    /// Cards drawn by [`Body`] on this thread (tests: the ladder draws each
    /// card's forms once a frame, never once a rung).
    pub(super) static DRAWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count `n` card draws (tests: `DRAWS`).
fn drew(n: usize) {
    #[cfg(test)]
    DRAWS.with(|d| d.set(d.get() + n));
    #[cfg(not(test))]
    let _ = n;
}

/// The inbox body of ONE frame: its bands and every card's rows, each drawn
/// once in each form a rung asks for (cached here), so the ladder adds up
/// heights and draws only the rung it picks. The frame's steps
/// ([`super::sections`]) ask it many times; it is built once per frame.
pub(super) struct Body<'a> {
    view: &'a ViewModel,
    cx: Cx<'a>,
    p: Parts<'a>,
    keys: Vec<Key<'a>>,
    /// OPEN's cards that may fold, as indices into it in the band's order:
    /// idle, not the client's own, not just answered, not freshly done, not
    /// back from a snooze, not busy ([`super::split_idle_by`]'s rule). The others are
    /// always rows.
    folds: Vec<usize>,
    /// Some pin or working card's family is open.
    fam: bool,
    /// DESK's foldable cards, most worth a row first ([`desk::rank`]).
    drank: Vec<usize>,
    /// DESK's rows per card, by zebra parity (drawn when first asked).
    desk_rows: RefCell<Vec<[Option<Rc<Vec<Row>>>; 2]>>,
    /// ` INBOX` and its `⌥V by space` hint ([`inbox_header`]).
    head: Row,
    header: Option<Row>,
    /// OPEN's rows per card, by zebra parity (drawn when first asked).
    open_rows: RefCell<Vec<[Option<Rc<Vec<Row>>>; 2]>>,
    shell_rows: Vec<Row>,
    shells_line: Option<Row>,
    /// PINNED's block and WORKING's cards, by (two lines, kid form).
    pins: RefCell<Vec<((bool, KidForm), Rc<Vec<Row>>)>>,
    working: RefCell<Vec<((bool, KidForm), Rc<Vec<Vec<Row>>>)>>,
}

impl<'a> Body<'a> {
    pub(super) fn new(view: &'a ViewModel, cx: Cx<'a>) -> Body<'a> {
        let p = parts(view, cx);
        let keys: Vec<Key> = view.pinned.iter().map(key).chain(p.working.iter().map(|c| key(c.agent))).collect();
        let foldable = |a: &Agent| {
            a.cat == Some(Cat::Idle) && !a.is_current && !super::marked(a) && a.busy_at(cx.now).is_none()
        };
        let folds = (0..p.open.len()).filter(|&i| foldable(p.open[i].agent)).collect();
        let fam = view.pinned.iter().chain(p.working.iter().map(|c| c.agent)).any(|a| expanded(a, cx));
        let header = (!p.working.is_empty()).then(|| working_header(view, cx.w, &p.working, cx.now));
        let shell_rows = shell_rows(view, cx, &p.shells, false);
        let shells_line = (p.shells.len() >= 2).then(|| shell_rows_folded(view, cx, &p.shells));
        drew(p.shells.len() * 2);
        let open_rows = RefCell::new(vec![[None, None]; p.open.len()]);
        let head = inbox_header(cx.w);
        let drank = desk::rank(&p.desk, cx);
        let desk_rows = RefCell::new(vec![[None, None]; p.desk.len()]);
        Body {
            view, cx, p, keys, folds, fam, drank, desk_rows, head, header, open_rows, shell_rows, shells_line,
            pins: RefCell::default(), working: RefCell::default(),
        }
    }

    /// DESK card `i`'s row drawn `k`th in its block (the zebra's parity).
    fn desk_row(&self, i: usize, k: usize) -> Rc<Vec<Row>> {
        let par = k % 2;
        if let Some(r) = &self.desk_rows.borrow()[i][par] {
            return r.clone();
        }
        let r = Rc::new(desk::row(self.view, self.cx, self.p.desk[i].agent, par));
        drew(1);
        self.desk_rows.borrow_mut()[i][par] = Some(r.clone());
        r
    }

    /// DESK's block at rung `r`: its header, its rows, its fold line
    /// ([`desk::block`]'s, from the cached rows). Empty without a desk tab.
    fn desk(&self, r: Rung) -> Vec<Row> {
        let p = &self.p;
        if p.desk.is_empty() {
            return Vec::new();
        }
        let gone = desk::folded(&self.drank, r.desk);
        let mut rows = vec![desk::header(self.cx.w, p.desk.len())];
        let mut k = 0;
        for i in (0..p.desk.len()).filter(|i| !gone.contains(i)) {
            rows.extend(self.desk_row(i, k).iter().cloned());
            k += 1;
        }
        if !gone.is_empty() {
            let agents: Vec<&Agent> = (0..p.desk.len()).filter(|i| gone.contains(i)).map(|i| p.desk[i].agent).collect();
            rows.push(desk::fold(self.view, self.cx, &agents, k));
        }
        rows
    }

    /// DESK's height at rung `r` (what [`Body::desk`] would draw).
    fn desk_height(&self, r: Rung) -> usize {
        let p = &self.p;
        if p.desk.is_empty() {
            return 0;
        }
        let gone = desk::folded(&self.drank, r.desk);
        let rows: usize = (0..p.desk.len()).filter(|i| !gone.contains(i)).map(|i| self.desk_row(i, 0).len()).sum();
        1 + rows + usize::from(!gone.is_empty())
    }

    /// PINNED's block at (two lines, kid form).
    fn pins(&self, two: bool, kids: KidForm) -> Rc<Vec<Row>> {
        if let Some((_, b)) = self.pins.borrow().iter().find(|(k, _)| *k == (two, kids)) {
            return b.clone();
        }
        let cx = Cx { kids, ..self.cx };
        let b = Rc::new(pin_block(self.view, cx, if two { &self.keys } else { &[] }));
        drew(self.view.pinned.len());
        self.pins.borrow_mut().push(((two, kids), b.clone()));
        b
    }

    /// WORKING's cards at (two lines, kid form), each its rows.
    fn working(&self, two: bool, kids: KidForm) -> Rc<Vec<Vec<Row>>> {
        if let Some((_, b)) = self.working.borrow().iter().find(|(k, _)| *k == (two, kids)) {
            return b.clone();
        }
        let cx = Cx { kids, ..self.cx };
        let view = self.view;
        let b: Vec<Vec<Row>> = self
            .p
            .working
            .iter()
            .enumerate()
            .map(|(k, c)| agent_rows(c.agent, cx, two, k, space_ink(view, c.agent), Some(space_word(c.agent))))
            .collect();
        drew(b.len());
        let b = Rc::new(b);
        self.working.borrow_mut().push(((two, kids), b.clone()));
        b
    }

    /// OPEN card `i`'s rows drawn `k`th in its band (the zebra's parity).
    fn open(&self, i: usize, k: usize) -> Rc<Vec<Row>> {
        let par = k % 2;
        if let Some(r) = &self.open_rows.borrow()[i][par] {
            return r.clone();
        }
        let r = Rc::new(open_row(self.view, self.cx, &self.p.open[i], par));
        drew(1);
        self.open_rows.borrow_mut()[i][par] = Some(r.clone());
        r
    }

    /// OPEN's card indices folded at rung `r` (its foldable cards past the
    /// first `r.open`; none unless two or more).
    fn folded(&self, r: Rung) -> &[usize] {
        let f = &self.folds[r.open.min(self.folds.len())..];
        if f.len() >= 2 {
            f
        } else {
            &[]
        }
    }

    /// The rungs, roomiest first, with their steps (module doc).
    fn rungs(&self) -> Vec<(u8, Rung)> {
        let nf = self.folds.len();
        let nd = self.drank.len();
        let base = Rung { desk: nd, two: true, open: nf, shells_fold: false, kids: KidForm::Rows, cut: None };
        let mut rungs: Vec<(u8, Rung)> = vec![(0, base)];
        // DESK folds FIRST, its least worth a row first ([`desk`]); every
        // later rung keeps it folded.
        let dleast = desk::least(&self.drank);
        rungs.extend((dleast..nd.saturating_sub(1)).rev().map(|n| (1, Rung { desk: n, ..base })));
        let base = Rung { desk: dleast, ..base };
        // OPEN folds from its oldest foldable row up (two or more in the
        // line: one alone saves nothing).
        let least = if nf >= 2 { 0 } else { nf };
        rungs.extend((least..nf.saturating_sub(1)).rev().map(|n| (1, Rung { open: n, ..base })));
        let folds = self.p.shells.len() >= 2;
        let tight = Rung { open: least, shells_fold: folds, ..base };
        if folds {
            rungs.push((1, tight));
        }
        if self.fam {
            rungs.push((2, Rung { kids: KidForm::Strip, ..tight }));
            rungs.push((3, Rung { two: false, kids: KidForm::Strip, ..tight }));
        }
        rungs.push((3, Rung { two: false, kids: KidForm::Fold, ..tight }));
        rungs.extend((0..=self.p.working.len()).rev().map(|k| (4, Rung { two: false, kids: KidForm::Fold, cut: Some(k), ..tight })));
        rungs
    }

    /// The rows rung `r` takes (what [`Body::draw`] would draw), added up
    /// from the cached cards.
    fn height(&self, r: Rung, spaced: bool) -> usize {
        let p = &self.p;
        let mut blocks = vec![self.pins(r.two, r.kids).len(), self.desk_height(r)];
        let mut gone = 0;
        if !p.working.is_empty() {
            let cards = self.working(r.two, r.kids);
            let keep = r.cut.unwrap_or(cards.len()).min(cards.len());
            blocks.push(1 + cards[..keep].iter().map(Vec::len).sum::<usize>());
            gone = cards.len() - keep;
        }
        if r.cut.is_some() {
            gone += p.open.len() + p.shells.len();
            blocks.push(usize::from(gone > 0));
        } else {
            if !p.open.is_empty() {
                let folded = self.folded(r);
                // (Either parity's rows are as many: the first drawn counts.)
                let rows: usize = (0..p.open.len()).filter(|i| !folded.contains(i)).map(|i| self.open(i, 0).len()).sum();
                blocks.push(1 + rows + usize::from(!folded.is_empty()));
            }
            if !p.shells.is_empty() {
                blocks.push(if r.shells_fold && p.shells.len() >= 2 { 1 } else { self.shell_rows.len() });
            }
        }
        if blocks.iter().all(|&n| n == 0) && self.view.needs.is_empty() {
            blocks.push(1);
        }
        let shown = blocks.iter().filter(|&&n| n > 0).count();
        // (The INBOX header heads the first band past PINNED and DESK.)
        let head = usize::from(blocks[2..].iter().any(|&n| n > 0));
        blocks.iter().sum::<usize>() + head + if spaced { shown.saturating_sub(1) } else { 0 }
    }

    /// The bands at rung `r`, top to bottom: PINNED, WORKING, OPEN, the
    /// shells (or the cut line); a blank row between two when `spaced`.
    fn draw(&self, r: Rung, spaced: bool) -> Vec<Row> {
        let (view, p) = (self.view, &self.p);
        let cx = Cx { kids: r.kids, ..self.cx };
        let w = cx.w;
        let mut blocks: Vec<Vec<Row>> = vec![self.pins(r.two, r.kids).to_vec(), self.desk(r)];
        let mut gone: Vec<&Agent> = Vec::new();
        if let Some(h) = &self.header {
            let cards = self.working(r.two, r.kids);
            let keep = r.cut.unwrap_or(cards.len()).min(cards.len());
            let mut b = vec![h.clone()];
            b.extend(cards[..keep].iter().flatten().cloned());
            gone.extend(p.working[keep..].iter().map(|c| c.agent));
            blocks.push(b);
        }
        if r.cut.is_some() {
            gone.extend(p.open.iter().chain(&p.shells).map(|c| c.agent));
            if !gone.is_empty() {
                blocks.push(vec![more_line(w, &gone, "more")]);
            }
        } else {
            if !p.open.is_empty() {
                let folded = self.folded(r);
                let mut b = vec![section_header(w, "OPEN", vec![seg(p.open.len().to_string(), LABEL)])];
                let mut k = 0;
                for i in (0..p.open.len()).filter(|i| !folded.contains(i)) {
                    b.extend(self.open(i, k).iter().cloned());
                    k += 1;
                }
                if !folded.is_empty() {
                    let cards: Vec<Card> = folded.iter().map(|&i| p.open[i]).collect();
                    b.push(open_fold(view, cx, &cards, k));
                }
                blocks.push(b);
            }
            if !p.shells.is_empty() {
                match &self.shells_line {
                    Some(l) if r.shells_fold => blocks.push(vec![l.clone()]),
                    _ => blocks.push(self.shell_rows.clone()),
                }
            }
        }
        if blocks.iter().all(Vec::is_empty) && view.needs.is_empty() {
            blocks.push(vec![dim_line(w, "   no agents running")]);
        }
        if let Some(b) = blocks.iter_mut().skip(2).find(|b| !b.is_empty()) {
            b.insert(0, self.head.clone());
        }
        let mut out: Vec<Row> = Vec::new();
        for b in blocks.into_iter().filter(|b| !b.is_empty()) {
            if spaced && !out.is_empty() {
                out.push(Row::blank(w));
            }
            out.extend(b);
        }
        out
    }

    /// The inbox body in at most `budget` rows → (rows, its ladder step).
    /// With `spaced`, a blank row between two bands (at every rung). The
    /// first rung that fits, by its height alone; only that one is drawn.
    pub(super) fn section(&self, budget: usize, spaced: bool) -> (Vec<Row>, u8) {
        if budget == 0 {
            return (Vec::new(), 0);
        }
        if let Some((step, r)) = self.rungs().into_iter().find(|&(_, r)| self.height(r, spaced) <= budget) {
            return (self.draw(r, spaced), step);
        }
        // Shorter than the pins on one line: the first pins, then one line
        // for everything else.
        let (view, p, w) = (self.view, &self.p, self.cx.w);
        let block = self.pins(false, KidForm::Fold);
        let others = || p.desk.iter().chain(&p.working).chain(&p.open).chain(&p.shells).map(|c| c.agent);
        if budget == 1 || block.is_empty() {
            let all: Vec<&Agent> = view.pinned.iter().chain(others()).collect();
            return (if all.is_empty() { Vec::new() } else { vec![more_line(w, &all, "more")] }, 5);
        }
        let shown = (budget - 1).min(block.len());
        let mut rows = block[..shown].to_vec();
        // (The top block's agents no shown row stands for: PINNED's and KEPT's.)
        let rest: Vec<&Agent> = super::top_rest(view, &rows).into_iter().chain(others()).collect();
        if !rest.is_empty() {
            rows.push(Row { pinned: true, ..more_line(w, &rest, "more") });
        }
        (rows, 5)
    }

    /// The rows the body takes with every card on one line, nothing folded
    /// and an open family on its strip: what the frame leaves the body
    /// before NEEDS YOU gets the rest ([`super::agents_one_line`]'s twin).
    pub(super) fn one_line(&self) -> usize {
        // (DESK folded: it gives way before NEEDS YOU's rows do.)
        let r = Rung { desk: desk::least(&self.drank), two: false, open: self.folds.len(), shells_fold: false, kids: KidForm::Strip, cut: None };
        self.height(r, false)
    }
}

/// One line standing for everything the inbox places (a frame with no
/// room for sections): the pins, the asking agents, WORKING, OPEN and the
/// shells, ` … N agents`.
pub(super) fn all_row(view: &ViewModel, cx: Cx) -> Row {
    let p = parts(view, cx);
    let pinned = |a: &Agent| view.pinned.iter().any(|x| x.window_id == a.window_id);
    let mut all: Vec<&Agent> = view.pinned.iter().collect();
    all.extend(view.needs.iter().filter(|n| n.via.is_none() && !pinned(&n.agent)).map(|n| &n.agent));
    all.extend(p.desk.iter().chain(&p.working).chain(&p.open).chain(&p.shells).map(|c| c.agent));
    if all.is_empty() {
        Row::blank(cx.w)
    } else {
        more_line(cx.w, &all, "agents")
    }
}

/// A frame with no row for NEEDS YOU (the caller gave the body every row):
/// the body's last counted row becomes a ` … N more` line that also stands
/// for every asking agent no row stands for (NEEDS YOU is their only place
/// in the inbox), so none drops off the screen. With no counted row, its
/// last row is that line; with no row, the line is pushed. N counts agents,
/// not the kids folded under them.
pub(super) fn absorb(view: &ViewModel, cx: Cx, rows: &mut Vec<Row>) {
    let pair = |a: &Agent| (a.session.clone(), a.window_id.clone());
    let covered = |a: &Agent| rows.iter().any(|r| r.covers.contains(&pair(a)));
    let missing: Vec<(String, String)> = view
        .needs
        .iter()
        .filter(|n| super::need_is_place(view, n) && !covered(&n.agent))
        .map(|n| pair(&n.agent))
        .collect();
    if missing.is_empty() {
        return;
    }
    let kids = kid_ids(view);
    let at = rows.iter().rposition(|r| !r.covers.is_empty()).or_else(|| rows.len().checked_sub(1));
    let (mut covers, pinned) = match at {
        Some(y) => (std::mem::take(&mut rows[y].covers), rows[y].pinned),
        None => (Vec::new(), false),
    };
    covers.extend(missing);
    let n = covers.iter().filter(|c| !kids.contains(&c.1)).count();
    let line = Row { covers, pinned, ..dim_line(cx.w, &format!(" … {n} more")).click(cx.w, Target::Menu(Some("all"))) };
    match at {
        Some(y) => rows[y] = line,
        None => rows.push(line),
    }
}

/// Every window folded under another as its kid (any depth).
fn kid_ids(view: &ViewModel) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let mut stack: Vec<&Agent> = view.spaces.iter().flat_map(|s| s.agents.iter()).chain(&view.pinned).chain(&view.desk).collect();
    while let Some(a) = stack.pop() {
        for k in &a.nested {
            out.insert(k.window_id.clone());
            stack.push(k);
        }
    }
    out
}

/// ` … N more` (`word`): what nothing above had room for, the menu's All tab
/// on a click; it stands for each of them (their kids too).
fn more_line(w: usize, all: &[&Agent], word: &str) -> Row {
    dim_line(w, &format!(" … {} {word}", all.len())).click(w, Target::Menu(Some("all"))).covering(all.iter().copied())
}


/// ` INBOX` and on the right the way back, a herdr-style key hint as
/// AGENTS' scope hint is in the by-space view: `⌥V by space` ([`VIEW_KEY`]
/// bold blue, the words dim; a click flips the view, [`Target::View`]),
/// the words alone where the hint would crowd the title. It heads the
/// first band past PINNED, where AGENTS stands in the by-space view.
fn inbox_header(w: usize) -> Row {
    let word = "by space";
    let hint = w > dwidth(word) + 14;
    let right = if hint { vec![bold(VIEW_KEY, "blue"), seg(format!(" {word}"), LABEL)] } else { Vec::new() };
    let ww = width(&right) + 1;
    let mut row = section_header(w, "INBOX", right);
    if hint {
        row.targets.push(((w - ww) as u16, (w - 1) as u16, Target::View));
    }
    row
}

/// The word a card drawn away from its space names that space by, on its
/// second line ([`agent_rows`]' tag, as a PINNED card's): its session, or
/// [`CREATING`] for a pending space's claude.
fn space_word(a: &Agent) -> &str {
    if a.pending.is_some() {
        CREATING
    } else {
        &a.session
    }
}

/// ` WORKING` and on the right who comes back next and who is silent:
/// `next d ~12m 80% · ?1`. NEXT is the working card with the highest FRESH %
/// (the first of them in the band's order on a tie): `next`, its letter
/// bold in its space's colour, the number bold sky ([`PCT_HUE`], the card's
/// own); none without a fresh number. `?N` (peach, the `?%` cell's) counts
/// the cards with no report past their first minute; none when 0. Short of
/// room: its ETR goes (`~12m`, [`etr_hue`]: shown only beside a fresh number
/// that has one), then the `next ` word, then the `?N`, then all of it.
fn working_header(view: &ViewModel, w: usize, cards: &[Card], now: f64) -> Row {
    let best = cards
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c.agent.progress_cell(now) {
            Some(Pct::Fresh(n)) => Some((i, n, c.agent)),
            _ => None,
        })
        .min_by_key(|&(i, n, _)| (std::cmp::Reverse(n), i));
    let unknown = cards.iter().filter(|c| c.agent.progress_cell(now) == Some(Pct::Unknown)).count();
    let next = |word: bool, etr: bool| -> Vec<Seg> {
        let Some((_, n, a)) = best else { return Vec::new() };
        let mut v = Vec::new();
        if word {
            v.push(seg("next ", LABEL));
        }
        if let Some(l) = a.letter {
            v.extend([bold(l.to_string(), name_ink(space_ink(view, a))), seg(" ", "text")]);
        }
        // Its ETR right before the number (`~12m 80%`, [`etr_hue`]), the
        // first thing to go.
        if let Some(e) = a.etr(now).filter(|_| etr) {
            v.extend([seg(e.text(), etr_hue(Pct::Fresh(n), e, LABEL)), seg(" ", "text")]);
        }
        v.push(bold(format!("{n}%"), PCT_HUE));
        v
    };
    let silent = || if unknown > 0 { vec![seg(format!("?{unknown}"), "peach")] } else { Vec::new() };
    let both = |word: bool, etr: bool| {
        let (mut a, b) = (next(word, etr), silent());
        if !a.is_empty() && !b.is_empty() {
            a.push(seg(" · ", LABEL));
        }
        a.extend(b);
        a
    };
    let forms = [both(true, true), both(true, false), both(false, false), next(false, false), silent(), Vec::new()];
    let right = forms.into_iter().find(|r| dwidth(" WORKING") + width(r) + 2 <= w).unwrap_or_default();
    section_header(w, "WORKING", right)
}

/// A card's SPACE TAG forms, richest first: its space's name (clipped to
/// [`TAG_W`]) in the space's colour, then its ⌘N (`⌘2`) where it has one.
fn tags(view: &ViewModel, c: &Card) -> Vec<Vec<Seg>> {
    let Some(sp) = c.space else { return Vec::new() };
    let ink = name_ink(space_ink(view, c.agent));
    let name = if sp.pending.is_some() { CREATING.to_string() } else { sanitize(&sp.name) };
    let mut v = vec![vec![seg(clip(&name, TAG_W), ink)]];
    if let Some(n) = sp.index.filter(|n| (1..=9).contains(n)) {
        v.push(vec![seg(format!("⌘{n}"), ink)]);
    }
    v
}

/// An OPEN agent as ONE row ([`agent_rows`]' one-line card: the rail, its
/// key-cap, its title, a word only when it has one, its age), its SPACE TAG
/// before the age; no diff badge (the title first, as an aged one-liner's,
/// [`super::aged_row`]). The tag's richest form that leaves the title and
/// the age whole; else the ⌘N from 30 columns (the title is cut either
/// way), none narrower. A click goes to the agent as on its card; one on
/// its family chip opens its children under it, a row each ([`kid_row`]).
fn open_row(view: &ViewModel, cx: Cx, c: &Card, k: usize) -> Vec<Row> {
    let mut quiet = c.agent.clone();
    quiet.insight = None;
    let a = &quiet;
    // (Its family, opened by a click on its chip: a row a child under it.
    // Mack, 2026-12-13: an OPEN agent's subagents could not be expanded.)
    let cx = Cx { kids: KidForm::Lines, ..cx };
    let ink = space_ink(view, a);
    let draw = |side: Option<Vec<Seg>>| agent_rows_with(a, cx, false, k, ink, None, side, false);
    let full = short_title(a);
    let word = state_word(a, cx);
    let back = word.as_ref().is_some_and(|x| x.word == BACK_WORD);
    let age = if back { back_age(a, cx) } else { age_of(a, cx) };
    let aged = cx.ages() && !age.is_empty() && word.as_ref().is_some_and(|x| !x.busy());
    // (Whole: the title's own segment is the full title, the age's is
    // there; by segment, so a tag reading like the title proves nothing.)
    let is = |s: &Seg, t: &str| s.text == t;
    let whole = |r: &Row, tag: &[Seg]| {
        let titles = r.segs.iter().filter(|s| is(s, &full)).count() - tag.iter().filter(|s| is(s, &full)).count();
        titles > 0 && (!aged || r.segs.iter().any(|s| is(s, &format!(" {age}"))))
    };
    let forms = tags(view, c);
    for t in &forms {
        let rows = draw(Some(t.clone()));
        if whole(&rows[0], t) {
            return rows;
        }
    }
    match forms.last().filter(|_| cx.ages()) {
        Some(t) => draw(Some(t.clone())),
        None => draw(None),
    }
}

/// OPEN's folded tail: `+N more · k Name, j Name…` ([`fold_line`], the
/// idle line's look), a tile in the zebra's next shade, each letter in its
/// own space's colour, a click on a name going to it.
fn open_fold(view: &ViewModel, cx: Cx, cards: &[Card], k: usize) -> Row {
    let agents: Vec<&Agent> = cards.iter().map(|c| c.agent).collect();
    let lead = format!("{}+{} more · ", " ".repeat(fold_indent(cx)), agents.len());
    fold_line(&agents, cx, shade(k), &|a| space_ink(view, a), lead)
}

/// Every space's shells: one row each ([`shell_row_with`]), its space tag
/// at its right end while the label keeps [`DOING_MIN`] cells (the name,
/// else the ⌘N; from 30 columns); folded, one line of pills, each key-cap
/// in its space's colour ([`shell_rows_folded`]). Each row stands for its
/// shell.
fn shell_rows(view: &ViewModel, cx: Cx, cards: &[Card], fold: bool) -> Vec<Row> {
    let ink = |a: &Agent| space_ink(view, a);
    if fold && cards.len() >= 2 {
        return vec![shell_rows_folded(view, cx, cards)];
    }
    // The cells before a shell's label: the rail and a pad, the key-cap and
    // a pad, the prompt (2), the pad at the end.
    let lead = 2 + if cx.b.on { 4 } else { 0 } + 2 + 1;
    cards
        .iter()
        .map(|c| {
            let tag = tags(view, c)
                .into_iter()
                .map(|t| [vec![seg(" ", "text")], t].concat())
                .find(|t| cx.ages() && inner(cx.w).saturating_sub(lead + width(t)) >= DOING_MIN);
            shell_row_with(c.agent, cx, ink(c.agent), tag).covering([c.agent])
        })
        .collect()
}

/// Every space's shells as ONE line of pills, each key-cap in its space's
/// colour; it stands for all of them.
fn shell_rows_folded(view: &ViewModel, cx: Cx, cards: &[Card]) -> Row {
    let all: Vec<&Agent> = cards.iter().map(|c| c.agent).collect();
    shells_line_by(&all, cx, &|a: &Agent| space_ink(view, a)).covering(all.iter().copied())
}
