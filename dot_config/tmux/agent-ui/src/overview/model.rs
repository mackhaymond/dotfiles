//! The overview as data: NEEDS YOU first (when anyone needs him), then
//! every space a REGION, the desk tabs one of their own, the parked tabs one
//! more, each holding what it draws ([`Region`]). Built from THE bands ([`crate::bands::bands`], the
//! by-space view over every space), so membership and order are the
//! sidebar's: a pin goes back to its space's region (the overview is by
//! space, not by band), a desk tab to DESK, a child under its root's card
//! ([`crate::view::Agent::nested`]).
//!
//! One struct per region, so the later parts (ptys and processes, subagents
//! and workflows from `agent-bg-pending --list`, message and route edges,
//! LEFTOVERS, MACHINE) are fields or regions added here, never a second
//! walk over the view.

use crate::bands::{self, Band, BandOpts, View};
use crate::model::Cat;
use crate::view::{Agent, Need, Parked, Scope, Space, ViewModel, DESK_SPACE};

/// What a region is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// NEEDS YOU: the sidebar's NEEDS YOU band (`view.needs`, its order:
    /// failed, then asking, then done unseen), a line each; every one of
    /// them is also in its own region, so this one accounts for nobody.
    Needs,
    /// One space (its ⌘N, name and colour on the header).
    Space,
    /// DESK: the desk tabs ([`Agent::is_desk`]), both views' DESK band plus
    /// the ones asking (whose sidebar place is NEEDS YOU alone).
    Desk,
    /// PARKED: the stash (the dock's PARKED count), one line each.
    Parked,
}

/// One region of the overview.
#[derive(Debug, Clone)]
pub struct Region<'a> {
    pub kind: Kind,
    /// Its space ([`Kind::Space`]); None for DESK and PARKED.
    pub space: Option<&'a Space>,
    /// The TASK CARDS (spawn-tree roots doing something: working, asking,
    /// failed, done, paused, back from a snooze, or holding busy kids), in
    /// the bands' order (window index), pinned ones after them in pin
    /// order. Each card's kids ride on it ([`Agent::nested`]).
    pub cards: Vec<&'a Agent>,
    /// The idle agents, unpinned: one folded list (IDLE).
    pub idle: Vec<&'a Agent>,
    /// The idle PINNED agents: their own folded list (PINNED · idle), pin
    /// order.
    pub pinned: Vec<&'a Agent>,
    /// Its shells ([`bands::shells_of`]).
    pub shells: Vec<&'a Agent>,
    /// Its home window (the space itself: a click goes home).
    pub home: Option<&'a Agent>,
    /// PARKED's rows.
    pub parked: Vec<&'a Parked>,
    /// NEEDS YOU's rows.
    pub needs: Vec<&'a Need>,
    /// Folded as dormant in the sidebar ([`bands::dormant`]).
    pub dormant: bool,
}

impl<'a> Region<'a> {
    fn new(kind: Kind, space: Option<&'a Space>) -> Region<'a> {
        Region { kind, space, cards: Vec::new(), idle: Vec::new(), pinned: Vec::new(), shells: Vec::new(), home: None, parked: Vec::new(), needs: Vec::new(), dormant: false }
    }

    /// Its title: `1 main`, `DESK`, `PARKED`.
    pub fn title(&self) -> String {
        match (self.kind, self.space) {
            (Kind::Space, Some(sp)) => {
                let name = if sp.pending.is_some() { "creating…".to_string() } else { sp.name.clone() };
                match sp.index {
                    Some(n) => format!("{n} {name}"),
                    None => name,
                }
            }
            (Kind::Needs, _) => "NEEDS YOU".into(),
            (Kind::Desk, _) => "DESK".into(),
            (Kind::Parked, _) => "PARKED".into(),
            (Kind::Space, None) => "?".into(),
        }
    }

    /// Every agent (and shell) this region places, cards' kids aside
    /// (NEEDS YOU's are placed in their own regions: none).
    pub fn members(&self) -> impl Iterator<Item = &'a Agent> + '_ {
        self.cards.iter().chain(&self.idle).chain(&self.pinned).chain(&self.shells).copied().chain(self.parked.iter().map(|&p| &p.agent))
    }

    /// The header's counts, in words: `2 working · 1 asking · 5 idle · 4
    /// pinned · 3 shells` (nonzero only).
    pub fn counts(&self) -> Vec<(usize, &'static str, &'static str)> {
        let all: Vec<&Agent> = self.cards.iter().chain(&self.idle).chain(&self.pinned).copied().chain(self.needs.iter().map(|n| &n.agent)).collect();
        let n = |c: Cat| all.iter().filter(|a| a.cat == Some(c)).count();
        let mut v = vec![
            (n(Cat::Working), "working", "blue"),
            (n(Cat::NeedsInput), "asking", "yellow"),
            (n(Cat::Failed), "failed", "red"),
            (n(Cat::Done), "done", "green"),
            (n(Cat::Paused), "paused", crate::model::PAUSED_HUE),
            (self.idle.len() + self.pinned.len(), "idle", "overlay2"),
            (all.iter().filter(|a| a.pinned.is_some()).count(), "pinned", "overlay2"),
            (self.shells.len(), "shells", "overlay2"),
            (self.parked.len(), "parked", "overlay2"),
        ];
        if self.kind == Kind::Needs {
            // (What they need him for, nothing else.)
            v.retain(|(_, w, _)| matches!(*w, "asking" | "failed" | "done"));
        }
        v.retain(|(k, _, _)| *k > 0);
        for (k, word, _) in v.iter_mut() {
            if *k == 1 && *word == "shells" {
                *word = "shell";
            }
        }
        v
    }
}

/// A card or a fold line: a root doing something gets a card; idle ones
/// (nothing out, no busy kid, not back from a snooze) fold.
pub fn is_task(a: &Agent) -> bool {
    matches!(a.cat, Some(c) if c != Cat::Idle) || bands::marked(a) || a.kids_running() > 0
}

/// The sidebar's view as the overview lays it out: every space
/// shown (all scope: no space scope, no quiet line), kids folded under
/// their roots, pins and desk tabs split out, as the renderers prepare it
/// ([`crate::sidebar::layout::layout`] does the same three splits).
pub fn prepare(view: &ViewModel) -> ViewModel {
    let mut v = view.clone();
    v.scope = Scope { session: None, opt: "all".into(), ..v.scope.clone() };
    let v = if v.has_kids() { v.kids_split() } else { v };
    let v = if v.pinned.is_empty() && v.agents().any(|a| a.is_pinned()) { v.pins_split() } else { v };
    if v.desk.is_empty() && v.has_desk() { v.desk_split() } else { v }
}

/// The regions of a PREPARED view ([`prepare`]): NEEDS YOU, then the spaces
/// in THE space order (each band of [`bands::bands`]' by-space view), DESK
/// right after main's (first without one), PARKED last; an empty NEEDS YOU,
/// DESK or PARKED left out.
pub fn regions<'a>(vm: &'a ViewModel, o: BandOpts) -> Vec<Region<'a>> {
    let bs = bands::bands(vm, View::Spaces, o);
    let mut out: Vec<Region<'a>> = Vec::new();
    let mut pins: Vec<bands::Card<'a>> = Vec::new();
    let mut parked: &'a [Parked] = &[];
    let place = |out: &mut Vec<Region<'a>>, sp: &'a Space| -> usize {
        match out.iter().position(|r| r.space.is_some_and(|s| std::ptr::eq(s, sp))) {
            Some(i) => i,
            None => {
                let mut r = Region::new(Kind::Space, Some(sp));
                r.home = sp.plain.iter().find(|a| a.home);
                out.push(r);
                out.len() - 1
            }
        }
    };
    for b in &bs {
        match b {
            Band::Space(sb) => {
                let i = place(&mut out, sb.space);
                let r = &mut out[i];
                r.dormant = sb.dormant;
                for c in &sb.cards {
                    if is_task(c.agent) { r.cards.push(c.agent) } else { r.idle.push(c.agent) }
                }
                r.shells.extend(sb.shells.iter().map(|c| c.agent));
            }
            // (All scope has none; a dormant space's members are its own.)
            Band::Quiet(q) => {
                for sp in q {
                    let i = place(&mut out, sp);
                    let r = &mut out[i];
                    r.dormant = true;
                    for a in &sp.agents {
                        if is_task(a) { r.cards.push(a) } else { r.idle.push(a) }
                    }
                    r.shells.extend(bands::shells_of(sp, o.shells));
                }
            }
            Band::Pins(p) => pins.extend(p.iter().copied()),
            Band::Dock { parked: p, .. } => parked = p,
            Band::NeedsYou(_) | Band::Desk(_) | Band::Working(_) | Band::Open(_) | Band::Shells(_) => {}
        }
    }
    // The pins back at their spaces (a space all of whose agents are pinned
    // gets its region here).
    for c in pins {
        let i = match c.space {
            Some(sp) => place(&mut out, sp),
            None => {
                out.push(Region::new(Kind::Space, None));
                out.len() - 1
            }
        };
        let r = &mut out[i];
        if is_task(c.agent) { r.cards.push(c.agent) } else { r.pinned.push(c.agent) }
    }
    out.sort_by_key(|r| r.space.map(crate::view::space_order));
    // DESK: every desk tab (the asking ones too, as every space keeps its
    // own: NEEDS YOU names them again).
    if !vm.desk.is_empty() {
        let mut d = Region::new(Kind::Desk, None);
        for a in &vm.desk {
            if is_task(a) { d.cards.push(a) } else { d.idle.push(a) }
        }
        let at = out.iter().position(|r| r.space.is_some_and(|s| s.name == DESK_SPACE)).map_or(0, |i| i + 1);
        out.insert(at, d);
    }
    if !parked.is_empty() {
        let mut p = Region::new(Kind::Parked, None);
        p.parked = parked.iter().collect();
        out.push(p);
    }
    if !vm.needs.is_empty() {
        let mut n = Region::new(Kind::Needs, None);
        n.needs = vm.needs.iter().collect();
        out.insert(0, n);
    }
    out
}

/// Everything the overview must account for in a PREPARED view,
/// keyed as the frame's covers are ((session, window id)): every agent and
/// shell of every space, every pin, every desk tab, every parked row, and
/// the kids riding on any of them.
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
