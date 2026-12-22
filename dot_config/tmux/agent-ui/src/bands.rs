//! THE BANDS: what goes in which section of the sidebar, and in what order,
//! decided once. The Full renderer (`sidebar::layout`), the Compact/Rail one
//! (`sidebar::layout::compact`) and, later, a full-screen overview all draw
//! [`bands`]' output, so they cannot disagree about membership or order;
//! how much room each band gets (the ladders: folds, collapses, `… N more`)
//! stays each renderer's own business.
//!
//! Two views ([`View`], ⌥V flips between them):
//!
//! - [`View::Spaces`], today's sidebar: NEEDS YOU, PINNED, KEPT, DESK, one band
//!   per space in the scope's order ([`groups`], [`scope_groups`]: the
//!   current space alone in `space` scope; active scope's dormant spaces
//!   counted on one quiet line), then the dock.
//! - [`View::Inbox`], by lifecycle state over every visible space: PINNED,
//!   KEPT, NEEDS YOU, DESK, WORKING, OPEN, the shells, the dock. Drawn while
//!   `@sidebar_view` is `inbox` ([`View::of`]; `sidebar::layout`'s "The
//!   inbox view").
//!
//! [`bands`] reads the view AS PREPARED by the renderer: kids folded under
//! their roots ([`ViewModel::kids_split`]), pins moved out of their spaces
//! ([`ViewModel::pins_split`]) and desk tabs too ([`ViewModel::desk_split`]),
//! or none of it (prefix v's selection, a test). [`Band::Pins`] and
//! [`Band::Kept`] are exactly [`ViewModel::pinned`] (its pins, then its kept
//! agents: KEPT is PINNED's twin, a section of its own right under it, and
//! every rule below that names a pin holds for a kept agent alike);
//! [`Band::NeedsYou`] is exactly [`ViewModel::needs`]
//! ([`crate::model::needs_order`]'s order, which `agent-jump.sh list` must
//! match byte for byte), never re-derived.
//!
//! DESK ([`Band::Desk`]): the desk tabs ([`crate::view::Agent::is_desk`]:
//! one-off asks in `main`, cwd `~/desk`), which are not work out. Mack,
//! 2026-12-05: "the whole point of a desk tab is that its *not* work I have
//! out [...] I want a desk section in both [views], meant to be
//! ultra-short-lived unless pinned". So they are in no space band and in
//! neither WORKING nor OPEN, in either view and every scope (a global band,
//! as PINNED is); a pinned one is a pin. A desk tab with its own NEEDS YOU
//! entry has NEEDS YOU as its place in BOTH views (never also in DESK).
//!
//! THE DUPLICATION RULE (both views). Every listed agent has exactly ONE
//! PLACE: [`Band::Pins`] when the view holds it in [`ViewModel::pinned`];
//! [`Band::Desk`] when it holds it in [`ViewModel::desk`] (unless it has its
//! own NEEDS YOU entry: then NEEDS YOU is its place, in both views);
//! else, in Spaces, its space's band ([`Band::Space`], or the
//! [`Band::Quiet`] line counting a dormant space); in Inbox, its STATE band,
//! where an agent with its own NEEDS YOU entry has NEEDS YOU itself as its
//! place ([`Band::Working`] and [`Band::Open`] never repeat it). NEEDS YOU
//! is a listing ON TOP of the places: an agent asking or failed is in NEEDS
//! YOU and ALSO at its place in Spaces (its space's card, or its pin), and
//! at its pin in Inbox. Each [`Card`] says whether it is also in NEEDS YOU
//! ([`Card::need`]), so a renderer chooses how to draw that repeat: Full
//! draws the card twice (as it always has); Compact draws it in NEEDS YOU
//! only, that card covering it (density). A pin is never repeated anywhere
//! but NEEDS YOU. A stand-in entry (a root wearing its asking child's state,
//! [`Need::via`]) is the CHILD's ask: it never counts as the root's own
//! entry, so the root keeps its place by its own state.
//!
//! The rules the bands are made of (dormancy, the shells a space lists, the
//! spaces a scope draws) live here too, as plain functions the renderers
//! call for the same answers ([`dormant`], [`shells_of`], [`groups`]...).

use crate::model::Cat;
use crate::view::{id_num, space_order, Agent, Need, Parked, Space, Stale, ViewModel};
use std::collections::{HashMap, HashSet};

/// Which body the sidebar draws: the global `@sidebar_view` ([`View::of`],
/// [`crate::view::ViewModel::view`]; ⌥V flips it), [`View::Spaces`]
/// unless it says `inbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum View {
    /// By lifecycle state, every visible space: PINNED, NEEDS YOU, WORKING,
    /// OPEN, the shells, the dock.
    Inbox,
    /// By space, as today: NEEDS YOU, PINNED, each space in the scope, the
    /// quiet line, the dock.
    #[default]
    Spaces,
}

/// The values `@sidebar_view` takes.
pub const VIEWS: [&str; 2] = ["inbox", "spaces"];

impl View {
    /// `@sidebar_view` as read (trimmed, any case): `inbox` is the Inbox;
    /// anything else, unset included, the by-space view (so nothing changes
    /// until the option is set).
    pub fn of(opt: &str) -> View {
        if opt.trim().eq_ignore_ascii_case("inbox") {
            View::Inbox
        } else {
            View::Spaces
        }
    }

    /// Its option value ([`VIEWS`]): what `agent-ui dump --json` says.
    pub fn name(self) -> &'static str {
        match self {
            View::Inbox => VIEWS[0],
            View::Spaces => VIEWS[1],
        }
    }
}

/// The clock and thresholds the rules read (a renderer's `Cx` carries the
/// same): no clock is read here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandOpts {
    /// The frame's clock (epoch seconds).
    pub now: f64,
    /// `@space_fold_hours` in seconds (0: no dormancy):
    /// [`crate::view::fold_after`].
    pub fold_after: i64,
    /// `@agent_stale_after` in seconds (0: off): [`crate::view::stale_after`].
    pub stale_after: i64,
    /// Shells are listed in their spaces: [`ViewModel::shells`] in every real
    /// frame (`@spaces` on).
    pub shells: bool,
}

impl BandOpts {
    /// The defaults a view is drawn with when nothing is set: `vm`'s clock,
    /// its shells, the default fold and stale thresholds.
    pub fn of(vm: &ViewModel) -> BandOpts {
        BandOpts {
            now: vm.now,
            fold_after: crate::view::FOLD_AFTER_DEFAULT,
            stale_after: crate::view::STALE_AFTER_DEFAULT,
            shells: vm.shells,
        }
    }
}

/// One row of a band: an agent (or a shell) and what any renderer needs to
/// tag it where it is drawn away from its space.
#[derive(Debug, Clone, Copy)]
pub struct Card<'a> {
    pub agent: &'a Agent,
    /// The space it lives in ([`space_of`]): its name, `@space_color` and
    /// ⌘N number, for a card drawn outside its space's group (PINNED, every
    /// Inbox band). None only for a window of no listed space (a race).
    pub space: Option<&'a Space>,
    /// Its OWN NEEDS YOU entry ([`need_of`]): the index into
    /// [`ViewModel::needs`]. Some: it is listed there too (the duplication
    /// rule in the module doc). Always None for a shell.
    pub need: Option<usize>,
}

impl<'a> Card<'a> {
    fn of(vm: &'a ViewModel, agent: &'a Agent) -> Card<'a> {
        Card { agent, space: space_of(vm, agent), need: need_of(vm, agent) }
    }

    fn in_space(vm: &'a ViewModel, agent: &'a Agent, space: &'a Space) -> Card<'a> {
        Card { agent, space: Some(space), need: need_of(vm, agent) }
    }
}

/// One space's band in [`View::Spaces`]: its cards in window-index order
/// (as the prepared view holds them), then its shells.
#[derive(Debug, Clone)]
pub struct SpaceBand<'a> {
    pub space: &'a Space,
    /// Folded as DORMANT ([`dormant`]): its header alone at every step.
    pub dormant: bool,
    /// Its agents (pins moved out, kids folded, when the view was split).
    pub cards: Vec<Card<'a>>,
    /// Its shells ([`shells_of`]).
    pub shells: Vec<Card<'a>>,
}

impl SpaceBand<'_> {
    /// Nothing under its header: no agent, no shell.
    pub fn bare(&self) -> bool {
        self.cards.is_empty() && self.shells.is_empty()
    }
}

/// A typed section of the sidebar with its members, in drawing order.
#[derive(Debug, Clone)]
pub enum Band<'a> {
    /// The PINNED agents: [`ViewModel::pinned`]'s pins, pin order. Empty
    /// when the view was not pin-split.
    Pins(Vec<Card<'a>>),
    /// The KEPT agents ([`crate::view::Agent::is_kept`]): the rest of
    /// [`ViewModel::pinned`], keep order. Empty when the view was not
    /// pin-split.
    Kept(Vec<Card<'a>>),
    /// NEEDS YOU: exactly [`ViewModel::needs`] (agent-jump.sh's order).
    NeedsYou(&'a [Need]),
    /// DESK, both views: [`ViewModel::desk`] in window order, less any with
    /// its own NEEDS YOU entry (NEEDS YOU is its place). Empty when the view
    /// was not desk-split.
    Desk(Vec<Card<'a>>),
    /// [`View::Spaces`]: one space as its group lists it.
    Space(SpaceBand<'a>),
    /// [`View::Spaces`], active scope: the dormant spaces counted on one
    /// quiet line (their agents and shells stand behind it). Empty in any
    /// other scope.
    Quiet(Vec<&'a Space>),
    /// [`View::Inbox`]: turns in progress (working, paused or rate-limited,
    /// and any other live state NEEDS YOU does not list), oldest turn first.
    Working(Vec<Card<'a>>),
    /// [`View::Inbox`]: idle agents (seen replies, answered asks, a fresh
    /// start), newest return first.
    Open(Vec<Card<'a>>),
    /// [`View::Inbox`]: every shell, by space then window index.
    Shells(Vec<Card<'a>>),
    /// The dock: every non-hidden space ([`space_list`]) and PARKED.
    Dock { spaces: Vec<&'a Space>, parked: &'a [Parked] },
}

/// What kind of band a [`Band`] is (tests, a renderer's dispatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Pins,
    Kept,
    NeedsYou,
    Desk,
    Space,
    Quiet,
    Working,
    Open,
    Shells,
    Dock,
}

impl<'a> Band<'a> {
    pub fn kind(&self) -> Kind {
        match self {
            Band::Pins(_) => Kind::Pins,
            Band::Kept(_) => Kind::Kept,
            Band::NeedsYou(_) => Kind::NeedsYou,
            Band::Desk(_) => Kind::Desk,
            Band::Space(_) => Kind::Space,
            Band::Quiet(_) => Kind::Quiet,
            Band::Working(_) => Kind::Working,
            Band::Open(_) => Kind::Open,
            Band::Shells(_) => Kind::Shells,
            Band::Dock { .. } => Kind::Dock,
        }
    }

    /// The agent and shell cards that have their PLACE in this band (a
    /// space band's cards then its shells); none for NEEDS YOU (a listing),
    /// the quiet line (spaces) and the dock.
    pub fn cards(&self) -> Vec<&Card<'a>> {
        match self {
            Band::Pins(v) | Band::Kept(v) | Band::Desk(v) | Band::Working(v) | Band::Open(v) | Band::Shells(v) => v.iter().collect(),
            Band::Space(b) => b.cards.iter().chain(&b.shells).collect(),
            Band::NeedsYou(_) | Band::Quiet(_) | Band::Dock { .. } => Vec::new(),
        }
    }
}

/// The space bands of `bs`, in order.
pub fn space_bands<'b, 'a>(bs: &'b [Band<'a>]) -> Vec<&'b SpaceBand<'a>> {
    bs.iter().filter_map(|b| if let Band::Space(s) = b { Some(s) } else { None }).collect()
}

/// The spaces of `bs`' quiet line (empty without one).
pub fn quiet_spaces<'a>(bs: &[Band<'a>]) -> Vec<&'a Space> {
    bs.iter().find_map(|b| if let Band::Quiet(q) = b { Some(q.clone()) } else { None }).unwrap_or_default()
}

/// The cards of `bs`' first band of `kind` (empty without one).
pub fn cards_of<'b, 'a>(bs: &'b [Band<'a>], kind: Kind) -> Vec<&'b Card<'a>> {
    bs.iter().find(|b| b.kind() == kind).map(Band::cards).unwrap_or_default()
}

/// THE seam: the sidebar's sections for `view`, in drawing order. Pure: no
/// tmux, no clock (`o` carries it). Every band is there in every view, empty
/// or not, except [`Band::Space`] (one per space the scope lists, Spaces
/// only):
///
/// - Spaces: NeedsYou, Pins, Kept, Desk, Space…, Quiet, Dock.
/// - Inbox: Pins, Kept, NeedsYou, Desk, Working, Open, Shells, Dock.
pub fn bands<'a>(vm: &'a ViewModel, view: View, o: BandOpts) -> Vec<Band<'a>> {
    let (kept, pins): (Vec<Card<'a>>, Vec<Card<'a>>) = vm.pinned.iter().map(|a| Card::of(vm, a)).partition(|c| c.agent.is_kept());
    let kept = Band::Kept(kept);
    let desk = Band::Desk(desk_cards(vm));
    let dock = Band::Dock { spaces: space_list(vm), parked: &vm.parked };
    match view {
        View::Spaces => {
            let (shown, quiet) = scope_groups(vm, o);
            let mut v = vec![Band::NeedsYou(&vm.needs), Band::Pins(pins), kept, desk];
            v.extend(shown.into_iter().map(|sp| {
                Band::Space(SpaceBand {
                    space: sp,
                    dormant: dormant(sp, o),
                    cards: sp.agents.iter().map(|a| Card::in_space(vm, a, sp)).collect(),
                    shells: shells_of(sp, o.shells).into_iter().map(|s| Card { agent: s, space: Some(sp), need: None }).collect(),
                })
            }));
            v.push(Band::Quiet(quiet));
            v.push(dock);
            v
        }
        View::Inbox => {
            let (working, open, shells) = inbox(vm, o);
            vec![Band::Pins(pins), kept, Band::NeedsYou(&vm.needs), desk, Band::Working(working), Band::Open(open), Band::Shells(shells), dock]
        }
    }
}

/// One window the sidebar lists as a row ([`listed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listed<'a> {
    pub window_id: &'a str,
    pub session: &'a str,
    /// The band it is listed in first (NEEDS YOU for an asking agent).
    pub kind: Kind,
}

/// THE ROWS, top to bottom, as the sidebar draws them for `view` (`agent-ui
/// order`, ⌥L / ⌥H and the close landing in the inbox view): NEEDS YOU first
/// (it is drawn above the body in both views; an entry standing in for an
/// asking child is the CHILD's row: [`Need::target`], where its click goes),
/// then every band's cards in [`bands`]' order (Spaces: PINNED, KEPT, DESK,
/// each space's cards then its shells; Inbox: PINNED, KEPT, DESK, WORKING,
/// OPEN, the shells). Each window ONCE, at its first row: the duplication
/// rule's second copy (an asking agent's card in its space, its pin) is not
/// a row of its own here. Not listed: a DORMANT space's cards (its header
/// alone is drawn), the quiet line's spaces, the dock, the homes (no card),
/// parked tabs and the kids folded under their root (rows only while their
/// family is opened by a click, which tmux does not hold). This is BAND
/// order, not what a given height draws: when the sidebar is short of rows
/// and folds cards (a space's idle agents into one line, OPEN's oldest into
/// `+N more`, `… N more`), those agents are still listed here, each at its
/// band position, so ⌥L visits them there even though no card of their own
/// is on screen. `vm` as prepared ([`crate::sidebar::layout::prepared`]).
pub fn listed<'a>(vm: &'a ViewModel, view: View, o: BandOpts) -> Vec<Listed<'a>> {
    let bs = bands(vm, view, o);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |a: &'a Agent, kind: Kind| {
        if seen.insert(a.window_id.as_str()) {
            out.push(Listed { window_id: &a.window_id, session: &a.session, kind });
        }
    };
    for n in &vm.needs {
        push(n.target(), Kind::NeedsYou);
    }
    for b in &bs {
        match b {
            Band::Space(sb) if sb.dormant => {}
            Band::Space(sb) => sb.cards.iter().chain(&sb.shells).for_each(|c| push(c.agent, Kind::Space)),
            Band::Pins(v) | Band::Kept(v) | Band::Desk(v) | Band::Working(v) | Band::Open(v) | Band::Shells(v) => {
                v.iter().for_each(|c| push(c.agent, b.kind()))
            }
            Band::NeedsYou(_) | Band::Quiet(_) | Band::Dock { .. } => {}
        }
    }
    out
}

impl Kind {
    /// Its word in `agent-ui order --json`.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Pins => "pinned",
            Kind::Kept => "kept",
            Kind::NeedsYou => "needs",
            Kind::Desk => "desk",
            Kind::Space => "space",
            Kind::Quiet => "quiet",
            Kind::Working => "working",
            Kind::Open => "open",
            Kind::Shells => "shell",
            Kind::Dock => "dock",
        }
    }
}

/// DESK's cards: [`ViewModel::desk`] in its (window) order, less any with
/// its own NEEDS YOU entry (NEEDS YOU is its place, both views).
pub fn desk_cards(vm: &ViewModel) -> Vec<Card<'_>> {
    vm.desk.iter().map(|a| Card::of(vm, a)).filter(|c| c.need.is_none()).collect()
}

/// When a working card's turn began: `@agent_turn_start` (0 counts as
/// unset, as in [`Agent::progress_cell`]), else its state stamp.
fn turn_began(a: &Agent) -> Option<i64> {
    a.turn_start.filter(|&t| t > 0).or(a.since)
}

/// A card's tie-break: its letter (none last), then its window id's number.
fn tie(a: &Agent) -> (bool, Option<crate::menu::letters::Letter>, u64) {
    (a.letter.is_none(), a.letter, id_num(&a.window_id))
}

/// The Inbox's state bands → (Working, Open, Shells). Over every visible
/// space ([`all_groups`]: the scope plays no part), each window once (a
/// window linked into two spaces: its copy in the client's session, else
/// its first in THE space order, as the pins go).
///
/// - An agent with its own NEEDS YOU entry: NEEDS YOU is its place.
/// - WORKING: working or paused (a held turn, a rate limit), and any other
///   live state NEEDS YOU does not list (failed, asking or done in a session
///   agent-jump.sh excludes); ordered by when the turn began (oldest first,
///   so a row never moves while its turn runs; [`turn_began`]: none last),
///   ties by letter.
/// - OPEN: everything else (idle: a seen reply, an answered ask, a fresh
///   start; the client's own stateless window in the classic view), an ask
///   seen and not answered ([`Agent::owed`]) first, then newest
///   return first (the state stamp, descending; none last), ties by letter.
/// - Shells: [`shells_of`] for each space, by space then window index.
fn inbox<'a>(vm: &'a ViewModel, o: BandOpts) -> (Vec<Card<'a>>, Vec<Card<'a>>, Vec<Card<'a>>) {
    let spaces = all_groups(vm);
    let cur = vm.cur_session.as_deref();
    let order = spaces.iter().filter(|s| Some(s.name.as_str()) == cur).chain(spaces.iter().filter(|s| Some(s.name.as_str()) != cur));
    let mut seen = HashSet::new();
    // (A desk tab linked into another space too is the DESK's, whichever
    // copy: one window, one row.)
    let pinned: HashSet<&str> = vm.pinned.iter().chain(&vm.desk).map(|a| a.window_id.as_str()).collect();
    let (mut working, mut open) = (Vec::new(), Vec::new());
    for sp in order {
        for a in &sp.agents {
            if pinned.contains(a.window_id.as_str()) || !seen.insert(a.window_id.as_str()) {
                continue;
            }
            let c = Card::in_space(vm, a, sp);
            if c.need.is_some() {
                continue;
            }
            let live = matches!(a.cat, Some(Cat::Working | Cat::Paused | Cat::Failed | Cat::NeedsInput | Cat::Done));
            if live { working.push(c) } else { open.push(c) }
        }
    }
    working.sort_by_key(|c| (turn_began(c.agent).is_none(), turn_began(c.agent), tie(c.agent)));
    open.sort_by_key(|c| (!c.agent.owed, c.agent.since.is_none(), std::cmp::Reverse(c.agent.since), tie(c.agent)));
    let mut seen = HashSet::new();
    let shells = spaces
        .iter()
        .flat_map(|sp| shells_of(sp, o.shells).into_iter().map(move |s| Card { agent: s, space: Some(sp), need: None }))
        .filter(|c| seen.insert(c.agent.window_id.as_str()))
        .collect();
    (working, open, shells)
}

// ---------------------------------------------------------------- the rules

/// `a`'s OWN NEEDS YOU entry (not a kid's ask its card stands in for), by
/// window id (a window linked into two spaces is one agent): its index in
/// [`ViewModel::needs`].
pub fn need_of(vm: &ViewModel, a: &Agent) -> Option<usize> {
    vm.needs.iter().position(|n| n.via.is_none() && n.agent.window_id == a.window_id)
}

/// The space `a` lives in: a pending space's claude its pending space, else
/// its session's.
pub fn space_of<'a>(vm: &'a ViewModel, a: &Agent) -> Option<&'a Space> {
    if a.pending.is_some() {
        if let Some(sp) = vm.spaces.iter().find(|s| s.pending.as_deref() == Some(a.window_id.as_str())) {
            return Some(sp);
        }
    }
    vm.spaces.iter().find(|s| s.name == a.session)
}

/// A space's SHELLS as its group lists them: [`Space::shells`] (no agent
/// state, never the home: the space's header IS the home), minus a window
/// the group already shows as a card (the client's own window in the
/// classic scope, `@spaces` off). `on`: shells are a thing at all
/// ([`ViewModel::shells`], `@spaces` on); off, none (the classic sidebar).
pub fn shells_of(sp: &Space, on: bool) -> Vec<&Agent> {
    if !on {
        return Vec::new();
    }
    sp.shells().into_iter().filter(|s| !sp.agents.iter().any(|a| a.window_id == s.window_id)).collect()
}

/// `a` is MARKED back from a snooze ([`Agent::back`]): what keeps it out of
/// every fold (the idle tile, an aged one-liner, a dormant space) and ranks
/// it as weak attention under row pressure, whatever its card says.
pub fn marked(a: &Agent) -> bool {
    a.back.is_some()
}

/// How many windows the space's group LISTS back from a snooze: its agents
/// in place (never a pinned one, drawn in PINNED, which collapsing and
/// dormancy never hide; never a child: [`crate::view::Agent::back`] is unset
/// on one) and its shells (`shells`: they are listed). What dormancy, the
/// stale dimming and the collapse order go by; the header's `󰀠N`
/// ([`Space::back`]) counts the pinned ones too, as its state counts do.
pub fn listed_back(sp: &Space, shells: bool) -> usize {
    sp.agents.iter().filter(|a| marked(a)).count() + shells_of(sp, shells).into_iter().filter(|s| marked(s)).count()
}

/// Seconds since Mack last prompted `t` at `now` ([`crate::view::prompted_at`]:
/// the stamp, else an idle window's state stamp); None: FRESH, never old.
pub fn unprompted(t: Option<i64>, now: f64) -> Option<i64> {
    t.map(|t| (now.floor() as i64 - t).max(0))
}

/// Nothing in the space is live: it has agents, every one idle (by the
/// whole space's counts, pinned agents included: not working, asking,
/// failed, done or paused), none with work out.
pub fn all_idle(sp: &Space) -> bool {
    sp.counts.total() > 0
        && sp.counts.total() == sp.counts.get(Cat::Idle)
        && !sp.agents.iter().any(|a| a.in_flight || a.attention)
}

/// The space folds as DORMANT unless Mack kept it open by hand: all idle
/// ([`all_idle`]) and not prompted by Mack for `fold_after` (the newest
/// last prompt of its agent windows, [`Space::thread_at`]: `@thread_at`,
/// else an idle window's `@agent_since`; a window with neither makes it
/// fresh). Never the client's space (⌘N or a header
/// click lands there, so it is open on arrival and folds again once he
/// leaves), never a pending space, never with `@space_fold_hours` 0, never
/// one listing a window back from a snooze ([`listed_back`]: an agent or a
/// shell; it came back to be seen. A pinned one shows in PINNED, which
/// folds nothing).
pub fn dormant_eligible(sp: &Space, o: BandOpts) -> bool {
    o.fold_after > 0
        && sp.pending.is_none()
        && !sp.is_current
        && all_idle(sp)
        && unprompted(sp.thread_at, o.now).is_some_and(|q| q >= o.fold_after)
        // (A window back from a snooze wants to be seen: [`listed_back`].)
        && listed_back(sp, o.shells) == 0
        // (Nor one with a tab being parked, opened, ...: its row says so.)
        && !sp.agents.iter().chain(&sp.plain).any(|a| a.busy_at(o.now).is_some())
        // (An agent with UNSAVED WORK keeps its card: the layout's `aged`.)
        && !sp.agents.iter().any(|a| a.stale(o.now, o.stale_after) == Some(Stale::Unsaved))
}

/// [`dormant_eligible`] and not kept open ([`Space::open`]): the space is
/// its header and counts alone (the collapsed form), whatever the rows.
pub fn dormant(sp: &Space, o: BandOpts) -> bool {
    dormant_eligible(sp, o) && !sp.open
}

/// Nothing to list under a space's header: no agent, no shell.
pub fn bare_group(vm: &ViewModel, sp: &Space) -> bool {
    sp.agents.is_empty() && shells_of(sp, vm.shells).is_empty()
}

/// The spaces a by-space body draws, in [`space_order`]: every space
/// (the dock's, [`space_list`]), even one with nothing in it but its home,
/// and a `@space_hidden` session only while it holds agents; in space
/// scope, just the client's session, whatever it holds. (`@spaces` off,
/// the classic sidebar: sessions, not spaces, so only those with agents.)
pub fn groups(vm: &ViewModel) -> Vec<&Space> {
    let mut v: Vec<&Space> = match &vm.scope.session {
        Some(s) => vm.spaces.iter().filter(|sp| &sp.name == s).collect(),
        None => return all_groups(vm),
    };
    v.sort_by_key(|s| space_order(s));
    v
}

/// [`groups`] as all scope lists them, whatever the scope: every space
/// that is listed at all (the Inbox's spaces).
pub fn all_groups(vm: &ViewModel) -> Vec<&Space> {
    let listed = |s: &Space| vm.shells && !s.hidden || !bare_group(vm, s);
    let mut v: Vec<&Space> = vm.spaces.iter().filter(|s| listed(s)).collect();
    v.sort_by_key(|s| space_order(s));
    v
}

/// The spaces a by-space body draws in the frame's scope, and the ones it
/// counts on its `… K quiet spaces` line instead. ACTIVE scope
/// ([`crate::view::Scope::active`]) is all scope less the dormant spaces
/// (counted on that line) and the bare ones (no agent, no shell: the dock
/// lists them); any other scope draws [`groups`] and counts none.
pub fn scope_groups(vm: &ViewModel, o: BandOpts) -> (Vec<&Space>, Vec<&Space>) {
    let gs = groups(vm);
    if !vm.scope.active() || vm.scope.session.is_some() {
        return (gs, Vec::new());
    }
    let (quiet, shown): (Vec<&Space>, Vec<&Space>) = gs.into_iter().partition(|g| dormant(g, o));
    (shown.into_iter().filter(|g| !bare_group(vm, g)).collect(), quiet)
}

/// The spaces the dock lists, in [`space_order`]: every session the view
/// holds except `@space_hidden` ones.
pub fn space_list(vm: &ViewModel) -> Vec<&Space> {
    let mut v: Vec<&Space> = vm.spaces.iter().filter(|s| !s.hidden).collect();
    v.sort_by_key(|s| space_order(s));
    v
}

// ---------------------------------------------------------------- accounting

/// THE ACCOUNTING INVARIANT, for any fixture and either view (a helper for
/// every unit that draws bands): every visible agent and shell is in
/// exactly the bands the duplication rule (module doc) says, and nothing
/// else is.
///
/// - Desk: each of [`ViewModel::desk`] once in [`Band::Desk`], or, with its
///   own NEEDS YOU entry, in no band (both views, every scope).
/// - Visible: [`ViewModel::pinned`], plus every agent and shell
///   ([`shells_of`], with [`ViewModel::shells`]) of the spaces the view
///   lists: [`groups`] in Spaces (the scope's), [`all_groups`] in Inbox.
/// - Spaces, keyed by (session, window id) as the frame's covers are: each
///   once among Pins, the space bands and the quiet line's spaces.
/// - Inbox, keyed by window id (a linked window is one row): each agent once
///   among Pins, Working and Open, or, unpinned with its own NEEDS YOU
///   entry, in none of them; each shell once in Shells.
/// - Both: every card's [`Card::need`] is [`need_of`]; NEEDS YOU is the
///   view's list; a dock lists [`space_list`].
///
/// → Err with every problem found.
pub fn accounting(vm: &ViewModel, view: View, bs: &[Band]) -> Result<(), String> {
    let mut errs: Vec<String> = Vec::new();
    let spaces = match view {
        View::Spaces => groups(vm),
        View::Inbox => all_groups(vm),
    };
    let key = |a: &Agent| match view {
        View::Spaces => (a.session.clone(), a.window_id.clone()),
        View::Inbox => (String::new(), a.window_id.clone()),
    };
    // What should be there, and how many times (a linked window's copies
    // are one key in the Inbox).
    let mut want: HashMap<(String, String), usize> = HashMap::new();
    let mut pin_ids = HashSet::new();
    for a in &vm.pinned {
        pin_ids.insert(a.window_id.clone());
        want.insert(key(a), 1);
    }
    for sp in &spaces {
        for a in sp.agents.iter().chain(shells_of(sp, vm.shells)) {
            let k = key(a);
            match view {
                View::Spaces => *want.entry(k).or_default() += 1,
                View::Inbox => {
                    let placed = pin_ids.contains(&a.window_id) || a.state.is_empty() || need_of(vm, a).is_none();
                    want.insert(k, usize::from(placed));
                }
            }
        }
    }
    // The desk tabs (every scope): DESK once, unless NEEDS YOU is its place.
    for a in &vm.desk {
        want.insert(key(a), usize::from(need_of(vm, a).is_none()));
    }
    let mut got: HashMap<(String, String), usize> = HashMap::new();
    for b in bs {
        for c in b.cards() {
            *got.entry(key(c.agent)).or_default() += 1;
            if c.need != need_of(vm, c.agent) && !(c.agent.state.is_empty() && c.need.is_none()) {
                errs.push(format!("{:?}: {} need {:?}", b.kind(), c.agent.window_id, c.need));
            }
        }
        match b {
            Band::Quiet(q) => {
                for sp in q {
                    for a in sp.agents.iter().chain(shells_of(sp, vm.shells)) {
                        *got.entry(key(a)).or_default() += 1;
                    }
                }
            }
            Band::NeedsYou(n) if !std::ptr::eq(*n, vm.needs.as_slice()) => errs.push("NEEDS YOU is not the view's list".into()),
            Band::Dock { spaces, .. } if spaces.iter().map(|s| &s.name).ne(space_list(vm).iter().map(|s| &s.name)) => {
                errs.push("the dock is not space_list".into())
            }
            _ => {}
        }
    }
    want.retain(|_, n| *n > 0);
    let mut keys: Vec<&(String, String)> = want.keys().chain(got.keys()).collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        let (w, g) = (want.get(k).copied().unwrap_or(0), got.get(k).copied().unwrap_or(0));
        if w != g {
            errs.push(format!("{k:?}: want {w}, got {g}"));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs.join("\n")) }
}

#[cfg(test)]
mod tests;
