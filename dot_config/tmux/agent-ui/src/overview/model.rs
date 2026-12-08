//! The overview as data: THE BOARD ([`Board`]). Every agent (a spawn-tree
//! root: a tab child rides on its root, [`Agent::nested`]) is in the
//! section of its state ([`Col`]): WORKING, NEEDS YOU (asking, failed),
//! DONE (finished, not seen yet), IDLE, drawn in [`ORDER`]. Pins and desk
//! tabs sit in their state's section like any other. Shells are not
//! agents: the overview never lists them (their letters still go there).
//! Parked rows are only counted.
//!
//! The state is the view's (`cat`, from the one status generator's `show`
//! verdict, as every sidebar card reads it): nothing here derives status
//! from raw tmux options.
//!
//! Built from the view AS THE SIDEBAR PREPARES IT ([`prepare`]: kids folded
//! under their roots, pins and desk tabs split out).
//!
//! Order inside a section: NEEDS YOU oldest first (agent-jump's order, the
//! view's NEEDS YOU list); the others most recently active first.

use crate::bands;
use crate::model::Cat;
use crate::view::{Agent, Need, Parked, Scope, Space, ViewModel};

/// What a card's agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mood {
    /// Waits on Mack: a question or a permission prompt.
    Asking,
    Failed,
    /// Finished and not seen yet.
    Done,
    /// A turn in progress (paused and rate-limited ones too).
    Working,
    /// Nothing out.
    Idle,
}

impl Mood {
    /// Needs Mack (asking, failed).
    pub fn needs(self) -> bool {
        matches!(self, Mood::Asking | Mood::Failed)
    }

    /// Its column.
    pub fn col(self) -> Col {
        match self {
            Mood::Asking | Mood::Failed => Col::Needs,
            Mood::Working => Col::Working,
            Mood::Done => Col::Done,
            Mood::Idle => Col::Idle,
        }
    }

    /// Its colour (a selected card's edge, the rail's when it needs him).
    pub fn hue(self) -> &'static str {
        match self {
            Mood::Asking => "yellow",
            Mood::Failed => "red",
            Mood::Done => "green",
            Mood::Working => "blue",
            Mood::Idle => "overlay2",
        }
    }
}

/// A section of the board ([`ORDER`] is the order drawn).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Col {
    Needs,
    Working,
    Done,
    Idle,
}

impl Col {
    /// Index order of [`Board::cols`].
    pub const ALL: [Col; 4] = [Col::Needs, Col::Working, Col::Done, Col::Idle];

    pub fn name(self) -> &'static str {
        match self {
            Col::Needs => "NEEDS YOU",
            Col::Working => "WORKING",
            Col::Done => "DONE",
            Col::Idle => "IDLE",
        }
    }

    /// Its header's glyph (the menu's), and its colour.
    pub fn glyph(self) -> &'static str {
        match self {
            Col::Needs => "◉",
            Col::Working => "◐",
            Col::Done => "✓",
            Col::Idle => "○",
        }
    }

    /// The header's colour.
    pub fn hue(self) -> &'static str {
        match self {
            Col::Needs => "yellow",
            Col::Working => "blue",
            Col::Done => "green",
            Col::Idle => "overlay2",
        }
    }
}

/// The sections top to bottom: who is working first (what the overview is
/// for), then who needs him, then the unseen finishes, idle last (folded to
/// one or two lines of chips).
pub const ORDER: [Col; 4] = [Col::Working, Col::Needs, Col::Done, Col::Idle];

/// One card: an agent (a spawn-tree root), its space, its NEEDS YOU entry
/// (its own, or the one it stands in for an asking child).
#[derive(Debug, Clone)]
pub struct Tile<'a> {
    pub agent: &'a Agent,
    pub space: Option<&'a Space>,
    pub need: Option<&'a Need>,
    pub mood: Mood,
}

impl Tile<'_> {
    /// The window the card acts on: an asking child's when it stands in for
    /// one ([`Need::target`]), else its own.
    pub fn target(&self) -> &Agent {
        self.need.map_or(self.agent, Need::target)
    }
}

/// The overview's content, before any geometry.
#[derive(Debug, Clone, Default)]
pub struct Board<'a> {
    /// The agents, by section (indexed by [`Col::ALL`]'s order), each in
    /// its order.
    pub cols: [Vec<Tile<'a>>; 4],
    /// The parked rows: counted, never drawn one by one.
    pub parked: Vec<&'a Parked>,
}

impl<'a> Board<'a> {
    /// The agents of section `c`.
    pub fn col(&self, c: Col) -> &[Tile<'a>] {
        &self.cols[c as usize]
    }

    /// Every agent, section by section in [`ORDER`].
    pub fn cards(&self) -> impl Iterator<Item = &Tile<'a>> {
        ORDER.into_iter().flat_map(move |c| self.cols[c as usize].iter())
    }
}

/// The sidebar's view as the overview reads it: every space (all scope),
/// kids folded under their roots, pins and desk tabs split out, as the
/// renderers prepare it ([`crate::sidebar::layout::layout`] does the same
/// three splits).
///
/// A KEPT tab (`@agent_kept`, the sidebar's KEPT section) is nothing here:
/// the board is by state, so its keep is dropped before the splits and it
/// is prepared exactly as before keeping existed (in its space's group, a
/// desk tab still a desk tab, its column its mood).
pub fn prepare(view: &ViewModel) -> ViewModel {
    let mut v = view.clone();
    let plain = v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut().chain(s.plain.iter_mut()));
    for a in plain.chain(v.needs.iter_mut().map(|n| &mut n.agent)).chain(v.pinned.iter_mut()) {
        a.kept = None;
    }
    v.scope = Scope { session: None, opt: "all".into(), ..v.scope.clone() };
    let v = if v.has_kids() { v.kids_split() } else { v };
    let v = if v.pinned.is_empty() && v.agents().any(|a| a.is_pinned()) { v.pins_split() } else { v };
    if v.desk.is_empty() && v.has_desk() { v.desk_split() } else { v }
}

/// `a`'s mood: its NEEDS YOU entry's state when it has one (a root standing
/// in for an asking child wears the child's), else its own.
fn mood(a: &Agent, need: Option<&Need>) -> Mood {
    let cat = need.map_or(a.cat, |n| n.agent.cat);
    match cat {
        Some(Cat::NeedsInput) => Mood::Asking,
        Some(Cat::Failed) => Mood::Failed,
        Some(Cat::Done) => Mood::Done,
        Some(Cat::Working | Cat::Paused) => Mood::Working,
        _ if a.kids_running() > 0 || a.nested.iter().any(|k| k.cat == Some(Cat::Working)) => Mood::Working,
        _ => Mood::Idle,
    }
}

/// THE BOARD of a PREPARED view ([`prepare`]).
pub fn board(vm: &ViewModel) -> Board<'_> {
    let mut b = Board::default();
    let mut seen = std::collections::HashSet::new();
    let groups = bands::all_groups(vm);
    // Every root once: the spaces' agents, the pins, the desk tabs.
    let roots = groups.iter().flat_map(|sp| sp.agents.iter()).chain(&vm.pinned).chain(&vm.desk);
    for a in roots {
        if !seen.insert(a.window_id.as_str()) {
            continue;
        }
        if a.state.is_empty() {
            // (The client's own stateless window in the classic view: a
            // shell, not an agent.)
            continue;
        }
        let need = vm.needs.iter().find(|n| n.agent.window_id == a.window_id);
        let m = mood(a, need);
        b.cols[m.col() as usize].push(Tile { agent: a, space: bands::space_of(vm, a), need, mood: m });
    }
    let jump = |t: &Tile| vm.needs.iter().position(|n| n.agent.window_id == t.agent.window_id).unwrap_or(usize::MAX);
    let id = |t: &Tile| crate::view::id_num(&t.agent.window_id);
    b.cols[Col::Needs as usize].sort_by_key(|t| (jump(t), t.agent.since.unwrap_or(i64::MAX), id(t)));
    for c in &mut b.cols[1..] {
        c.sort_by_key(|t| (t.agent.since.is_none(), std::cmp::Reverse(t.agent.since), id(t)));
    }
    b.parked = vm.parked.iter().collect();
    b
}
