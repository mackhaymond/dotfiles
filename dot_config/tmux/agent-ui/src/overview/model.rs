//! The overview as data: THE WALL ([`Wall`]). Every live agent is a TILE
//! (asking, failed, done unseen, working, paused, back from a snooze, a
//! parent with busy kids, and idle ones whose last activity is younger than
//! the sidebar's fold threshold); everything else sits on the SHELF: the
//! idle pins, the older idle agents, the shells, the spaces (their homes)
//! and the parked count.
//!
//! Built from the view AS THE SIDEBAR PREPARES IT ([`prepare`]: kids folded
//! under their roots, pins and desk tabs split out), so a tab child is never
//! a tile of its own: it rides on its root's ([`Agent::nested`]).
//!
//! The tiles' order is STABLE: by space (THE space order, ⌘N) then window
//! index. Attention never reshuffles them; it shows on the tile's border.

use crate::bands::{self, BandOpts};
use crate::model::Cat;
use crate::view::{space_order, Agent, Need, Parked, Scope, Space, ViewModel};

/// Fewer live tiles than this: the most recently active idle agents join
/// the wall until it has this many (when that many exist).
pub const MIN_TILES: usize = 3;

/// What a tile is doing, as its border and title say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mood {
    /// Waits on Mack: a question or a permission prompt.
    Asking,
    Failed,
    /// Finished and not seen yet.
    Done,
    /// A turn in progress (paused and rate-limited ones too).
    Working,
    /// Nothing out (a young idle agent, one back from a snooze, a filler).
    Idle,
}

impl Mood {
    /// Needs Mack: a saturated border, never overflowed to the shelf.
    pub fn needs(self) -> bool {
        matches!(self, Mood::Asking | Mood::Failed)
    }

    /// The order tiles are kept in when the wall is too small for all of
    /// them (needs-you first, never dropped).
    pub fn keep_rank(self) -> u8 {
        match self {
            Mood::Asking | Mood::Failed => 0,
            Mood::Done => 1,
            Mood::Working => 2,
            Mood::Idle => 3,
        }
    }

    /// The overflow chip's word.
    pub fn word(self) -> &'static str {
        match self {
            Mood::Asking => "asking",
            Mood::Failed => "failed",
            Mood::Done => "done",
            Mood::Working => "working",
            Mood::Idle => "idle",
        }
    }
}

/// One tile: an agent (a spawn-tree root), its space, its NEEDS YOU entry
/// (its own, or the one it stands in for an asking child).
#[derive(Debug, Clone)]
pub struct Tile<'a> {
    pub agent: &'a Agent,
    pub space: Option<&'a Space>,
    pub need: Option<&'a Need>,
    pub mood: Mood,
    /// Idle and on the wall only to fill it up to [`MIN_TILES`].
    pub filler: bool,
}

impl Tile<'_> {
    /// The window the tile acts on: an asking child's when it stands in for
    /// one ([`Need::target`]), else its own.
    pub fn target(&self) -> &Agent {
        self.need.map_or(self.agent, Need::target)
    }

    /// Idle longer than [`QUIET_AFTER`] (or since when unknown): its body is
    /// drawn a step dimmer and its row of the wall may be shorter.
    pub fn quiet(&self, now: f64) -> bool {
        self.mood == Mood::Idle && self.agent.since.is_none_or(|s| now - (s as f64) > QUIET_AFTER)
    }
}

/// Idle this long (seconds): a quiet tile.
pub const QUIET_AFTER: f64 = 1800.0;

/// The overview's content, before any geometry.
#[derive(Debug, Clone, Default)]
pub struct Wall<'a> {
    /// Every tile in the stable order (fillers included).
    pub tiles: Vec<Tile<'a>>,
    /// Idle pins, pin order.
    pub pinned: Vec<&'a Agent>,
    /// The other idle agents, most recently active first.
    pub idle: Vec<&'a Agent>,
    /// Every shell, by space then window index.
    pub shells: Vec<&'a Agent>,
    /// The spaces the dock lists (each one's home), ⌘N order.
    pub spaces: Vec<&'a Space>,
    /// The parked rows: counted, never drawn one by one.
    pub parked: Vec<&'a Parked>,
}

/// The sidebar's view as the overview reads it: every space (all scope),
/// kids folded under their roots, pins and desk tabs split out, as the
/// renderers prepare it ([`crate::sidebar::layout::layout`] does the same
/// three splits).
pub fn prepare(view: &ViewModel) -> ViewModel {
    let mut v = view.clone();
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

/// On the wall by itself: anything but plain idle, or idle and active
/// within `fold_after` (0: nothing folds, every idle agent is young).
fn live(a: &Agent, m: Mood, o: BandOpts) -> bool {
    if m != Mood::Idle || bands::marked(a) {
        return true;
    }
    o.fold_after <= 0 || a.since.is_some_and(|s| o.now - (s as f64) < o.fold_after as f64)
}

/// The stable order: THE space order, then the space's name, then the
/// window index.
fn place_key(t: &Tile) -> ((bool, Option<u32>), String, u32) {
    (t.space.map_or((true, None), space_order), t.space.map_or_else(|| t.agent.session.clone(), |s| s.name.clone()), t.agent.index)
}

/// THE WALL of a PREPARED view ([`prepare`]).
pub fn wall<'a>(vm: &'a ViewModel, o: BandOpts) -> Wall<'a> {
    let mut w = Wall::default();
    let mut seen = std::collections::HashSet::new();
    let pinned: std::collections::HashSet<&str> = vm.pinned.iter().map(|a| a.window_id.as_str()).collect();
    let groups = bands::all_groups(vm);
    // Every root once: the spaces' agents, the pins, the desk tabs.
    let roots = groups.iter().flat_map(|sp| sp.agents.iter()).chain(&vm.pinned).chain(&vm.desk);
    let mut quiet: Vec<&'a Agent> = Vec::new();
    for a in roots {
        if !seen.insert(a.window_id.as_str()) {
            continue;
        }
        if a.state.is_empty() {
            // (The client's own stateless window in the classic view: a shell.)
            w.shells.push(a);
            continue;
        }
        let need = vm.needs.iter().find(|n| n.agent.window_id == a.window_id);
        let m = mood(a, need);
        if live(a, m, o) {
            w.tiles.push(Tile { agent: a, space: bands::space_of(vm, a), need, mood: m, filler: false });
        } else {
            quiet.push(a);
        }
    }
    // Too few: the most recently active idle ones fill the wall up.
    quiet.sort_by_key(|a| (a.since.is_none(), std::cmp::Reverse(a.since), crate::view::id_num(&a.window_id)));
    while w.tiles.len() < MIN_TILES && !quiet.is_empty() {
        let a = quiet.remove(0);
        let need = vm.needs.iter().find(|n| n.agent.window_id == a.window_id);
        w.tiles.push(Tile { agent: a, space: bands::space_of(vm, a), need, mood: mood(a, need), filler: true });
    }
    w.tiles.sort_by_key(place_key);
    for a in quiet {
        if pinned.contains(a.window_id.as_str()) {
            continue;
        }
        w.idle.push(a);
    }
    // The idle pins in pin order (the live ones are tiles).
    let tiled: std::collections::HashSet<&str> = w.tiles.iter().map(|t| t.agent.window_id.as_str()).collect();
    w.pinned = vm.pinned.iter().filter(|a| !tiled.contains(a.window_id.as_str()) && !a.state.is_empty()).collect();
    for sp in &groups {
        for s in bands::shells_of(sp, o.shells) {
            if seen.insert(s.window_id.as_str()) {
                w.shells.push(s);
            }
        }
    }
    w.spaces = bands::space_list(vm);
    w.parked = vm.parked.iter().collect();
    w
}

/// Everything the overview must account for in a PREPARED view, keyed as
/// the frame's covers are ((session, window id)): every agent and shell of
/// every space, every pin, every desk tab, every parked row, and the kids
/// riding on any of them.
pub fn want(vm: &ViewModel, o: BandOpts) -> Vec<(String, String)> {
    let mut roots: Vec<&Agent> = Vec::new();
    for sp in bands::all_groups(vm) {
        roots.extend(sp.agents.iter().chain(bands::shells_of(sp, o.shells)));
    }
    roots.extend(vm.pinned.iter().chain(&vm.desk).chain(vm.parked.iter().map(|p| &p.agent)));
    let mut v: Vec<(String, String)> =
        roots.iter().flat_map(|a| std::iter::once(*a).chain(&a.nested)).map(|a| (a.session.clone(), a.window_id.clone())).collect();
    v.sort();
    v.dedup();
    v
}
