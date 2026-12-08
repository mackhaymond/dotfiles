//! The lifetime LETTER keys (`@agent_key`), one pool for agents AND shells.
//!
//! Every LISTED window owns one home-row-first letter for its whole life,
//! stored on the window as the tmux user option `@agent_key`. ⌥W then the
//! letter (spaces.conf's `jump` table), the letter in the menu, or a click
//! on its key-cap in the sidebar goes straight to it. Listed ([`lettered`]):
//!
//! - every AGENT window (an agent state, in a shown session: not parked,
//!   not in a HIDDEN session), and
//! - every SHELL of every space (a window without an agent state in a
//!   session that is not `@space_hidden`), only while `@spaces` is on
//!   ([`crate::view::ViewModel::shells`]: the classic setup has no ⌥W
//!   table, so it letters agents only, as before),
//!
//! never a space's HOME window (`@space_home`): the space itself is the
//! home, reached by its ⌘N. A PENDING space's claude (the hidden `pending`
//! session's windows with `@pending_space`, [`crate::view::Space::pending`])
//! is an agent like any, listed in display order at its space's number;
//! spaces.conf's `@space_jump_pending` takes ⌥W + its letter to its popup. Agents and shells share the one pool, so no
//! letter is ever both a shell's and an agent's. An agent that exits back
//! to its shell, or a shell where an agent starts, stays listed, so it
//! keeps its letter.
//!
//! On each refresh ([`assign`], pure):
//! 1. A window whose `@agent_key` is a valid letter keeps it, unless another
//!    listed window holds the same letter with priority: on a duplicate the
//!    lower NUMERIC window id keeps it, the other is reassigned.
//! 2. Every other window (no key, junk, a duplicate's loser) takes the
//!    lowest free key in [`Letter::all`] order (the 26 single letters in
//!    [`ALPHABET`] order, then the 26 OVERFLOW keys `;a ;s ;d …` in the
//!    same order): every AGENT first, in DISPLAY order ([`lettered`]), then
//!    every shell in display order, so when keys run short a new agent still
//!    gets one before a shell does.
//! 3. Past 52 windows there is no key (the row is still navigable). A window
//!    holding an overflow key keeps it for life like any other: it is never
//!    moved to a single letter that frees up later (stability over brevity).
//! 4. A letter whose holder is no longer listed (closed, parked, made a
//!    home) is free. An unlisted window that still carries a letter a listed
//!    window now holds has its stale `@agent_key` unset, so it cannot steal
//!    the letter back when it returns (it gets the lowest free one instead).
//!
//! A window linked into two sessions is one window (keyed by id). The
//! assignment is shown at once (in memory); what changed is persisted with
//! ONE batched, fire-and-forget tmux command ([`command`], every part `-q`
//! so one dead target cannot abort the rest), and [`KeyMemo`] makes sure the
//! same write is not re-sent every tick while tmux catches up, yet is sent
//! once more if a snapshot still hasn't shown it after [`RESEND_AFTER`].

use crate::tmux::Snapshot;
use crate::view::{Agent, Space, ViewModel};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// The letters, in the order free ones are handed out: home row first.
pub const ALPHABET: [char; 26] = [
    'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', 'z', 'x', 'c',
    'v', 'b', 'n', 'm',
];

/// The tmux user option holding a window's letter.
pub const OPTION: &str = "@agent_key";

/// The key before an OVERFLOW letter: ⌥W `;` then the letter
/// (spaces.conf's `jump2` table).
pub const OVERFLOW_PREFIX: char = ';';

/// A window's lifetime key: one letter (⌥W a), or past the 26 an OVERFLOW
/// key, two keystrokes (⌥W ; a). Stored in `@agent_key` as its
/// [`Display`](std::fmt::Display) form: `a`, or `;a`. Orders singles first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Letter {
    /// `a`: ⌥W then the letter.
    Single(char),
    /// `;a`: ⌥W, `;`, then the letter.
    Overflow(char),
}

impl Letter {
    /// Every key in the order free ones are handed out: the 26 singles in
    /// [`ALPHABET`] order, then the 26 overflow keys in the same order.
    pub fn all() -> impl Iterator<Item = Letter> {
        ALPHABET.iter().map(|&c| Letter::Single(c)).chain(ALPHABET.iter().map(|&c| Letter::Overflow(c)))
    }

    /// An `@agent_key` value → its key: exactly one letter of [`ALPHABET`]
    /// (lowercase), or [`OVERFLOW_PREFIX`] and one. Anything else is junk
    /// and gets reassigned.
    pub fn parse(raw: &str) -> Option<Letter> {
        let mut it = raw.chars();
        let (first, second, rest) = (it.next()?, it.next(), it.next());
        match (first, second, rest) {
            (c, None, None) if ALPHABET.contains(&c) => Some(Letter::Single(c)),
            (OVERFLOW_PREFIX, Some(c), None) if ALPHABET.contains(&c) => Some(Letter::Overflow(c)),
            _ => None,
        }
    }

    /// The letter typed last (`a` for both `a` and `;a`).
    pub fn char(self) -> char {
        match self {
            Letter::Single(c) | Letter::Overflow(c) => c,
        }
    }

    pub fn is_overflow(self) -> bool {
        matches!(self, Letter::Overflow(_))
    }

    /// Its key-cap, always 3 cells: ` a ` for a single (as ever), `;a ` for
    /// an overflow key (the letter in the same column as a single's).
    pub fn cap(self) -> String {
        match self {
            Letter::Single(c) => format!(" {c} "),
            Letter::Overflow(c) => format!("{OVERFLOW_PREFIX}{c} "),
        }
    }
}

impl std::fmt::Display for Letter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Letter::Single(c) => write!(f, "{c}"),
            Letter::Overflow(c) => write!(f, "{OVERFLOW_PREFIX}{c}"),
        }
    }
}

/// A single letter (tests and callers that only deal in singles).
impl From<char> for Letter {
    fn from(c: char) -> Letter {
        Letter::Single(c)
    }
}

/// An `@agent_key` value → its key ([`Letter::parse`]).
pub fn parse_key(raw: &str) -> Option<Letter> {
    Letter::parse(raw)
}

/// The window id's number, `@12` → 12 (unparseable: last).
fn id_num(id: &str) -> u64 {
    id.strip_prefix('@').and_then(|n| n.parse().ok()).unwrap_or(u64::MAX)
}

/// One `@agent_key` write: set the key (Some) or unset a stale one (None).
pub type Write = (String, Option<Letter>);

/// [`assign`]'s result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assigned {
    /// window id → its key (windows past the 52nd have none).
    pub letters: HashMap<String, Letter>,
    /// What must be stored for the frame to be true next time, in display
    /// order (then the unsets).
    pub writes: Vec<Write>,
}

/// The assignment (see the module docs). `listed` is every listed agent
/// window in DISPLAY order as (window id, its `@agent_key`), a linked
/// window possibly twice (its first entry counts); `unlisted` is every
/// other window of the snapshot with its `@agent_key`.
pub fn assign(listed: &[(String, String)], unlisted: &[(String, String)]) -> Assigned {
    let mut seen: HashSet<&str> = HashSet::new();
    let agents: Vec<(&str, Option<Letter>)> = listed
        .iter()
        .filter(|(id, _)| seen.insert(id.as_str()))
        .map(|(id, raw)| (id.as_str(), parse_key(raw)))
        .collect();
    // 1. Valid keys: the lowest numeric window id holds a contested letter.
    let mut holder: HashMap<Letter, &str> = HashMap::new();
    for &(id, key) in &agents {
        if let Some(c) = key {
            match holder.get(&c) {
                Some(&h) if id_num(h) <= id_num(id) => {}
                _ => {
                    holder.insert(c, id);
                }
            }
        }
    }
    let mut letters: HashMap<String, Letter> = holder.iter().map(|(&c, &id)| (id.to_string(), c)).collect();
    // 2. The rest, in display order: the lowest free key (singles, then
    // overflow).
    let mut free = Letter::all().filter(|c| !holder.contains_key(c));
    for &(id, _) in &agents {
        if letters.contains_key(id) {
            continue;
        }
        match free.next() {
            Some(c) => {
                letters.insert(id.to_string(), c);
            }
            None => break, // 3. past 52: no key
        }
    }
    let mut writes: Vec<Write> = agents
        .iter()
        .filter_map(|&(id, key)| {
            let got = letters.get(id).copied()?;
            (key != Some(got)).then(|| (id.to_string(), Some(got)))
        })
        .collect();
    // 4. Stale claims on windows that are no longer listed.
    let held: HashSet<Letter> = letters.values().copied().collect();
    let mut gone: HashSet<&str> = HashSet::new();
    for (id, raw) in unlisted {
        if seen.contains(id.as_str()) || !gone.insert(id.as_str()) {
            continue;
        }
        if parse_key(raw).is_some_and(|c| held.contains(&c)) {
            writes.push((id.clone(), None));
        }
    }
    Assigned { letters, writes }
}

/// THE DISPLAY ORDER of the lettered windows, the one the sidebar draws
/// and the menu groups by: space by space in [`crate::view::space_order`]
/// (⌘N, then by name), and in each space its agents (agent state, by window
/// index), then its shells ([`Space::shells`]: no state, not the home, by
/// window index; none in a `@space_hidden` session). Homes are never in it.
/// A window linked into two spaces appears under both (its first entry
/// counts). Built from an UNSCOPED view (the scope never drops a window).
pub fn lettered(view: &ViewModel) -> Vec<&Agent> {
    view.ordered_spaces()
        .into_iter()
        .flat_map(|s: &Space| {
            let agents = s.agents.iter().filter(|a| !a.state.is_empty() && !a.home);
            let shells = if view.shells { s.shells() } else { Vec::new() };
            agents.chain(shells).collect::<Vec<&Agent>>()
        })
        .collect()
}

/// THE assignment for one snapshot, shared by the ⌥W menu and the CMD+B
/// sidebar so the two (and every open copy of either) always agree and
/// never fight over a letter: both call this with the snapshot and the
/// UNSCOPED view built from it ([`crate::view::ViewModel::build_with`]; the
/// sidebar's scope only renumbers, it never drops an agent from the view).
///
/// - Listed: [`lettered`] (every shown space's agents and shells, in display
///   order; never a home). Every other window of the snapshot is unlisted.
/// - `keys`: the caller's in-flight writes ([`KeyMemo`]): settled against
///   this snapshot, used as each window's key while unseen, and the writes
///   returned are only those not already in flight (plus any due a resend),
///   recorded as sent. None (`--once`, tests): every write the frame needs.
///
/// Idempotent: the same snapshot gives the same letters and the same writes
/// in any process, and a write that tmux already shows is never re-sent.
pub fn of_view(snap: &Snapshot, view: &ViewModel, keys: Option<&mut KeyMemo>) -> Assigned {
    let mut keys = keys;
    if let Some(k) = keys.as_deref_mut() {
        k.settle(snap.windows.iter().map(|w| (w.id.as_str(), w.key.as_str())));
    }
    let mut raw: HashMap<&str, &str> = HashMap::new();
    let mut homes: HashSet<&str> = HashSet::new();
    let mut kids: HashSet<&str> = HashSet::new();
    for w in &snap.windows {
        raw.entry(w.id.as_str()).or_insert(w.key.as_str());
        if w.home {
            homes.insert(w.id.as_str());
        }
        if !w.raw_parent.is_empty() || (!w.spawn_id.is_empty() && w.kid_orphan.is_empty()) {
            kids.insert(w.id.as_str());
        }
    }
    // A SET still in flight for a window that holds no pool letter any more
    // (it became a child or a home since) is forgotten: its key was cleared
    // on purpose (agent-spawn adopt), and re-sending the write after
    // RESEND_AFTER put the letter back on the child.
    if let Some(k) = keys.as_deref_mut() {
        let holders: HashSet<&str> = lettered(view)
            .into_iter()
            .filter(|a| {
                let id = a.window_id.as_str();
                !homes.contains(id) && !kids.contains(id) && a.child_of.is_none()
            })
            .map(|a| a.window_id.as_str())
            .collect();
        k.keep_sets(&holders);
    }
    let eff = |id: &str| {
        let r = raw.get(id).copied().unwrap_or("");
        keys.as_deref().map_or_else(|| r.to_string(), |k| k.effective(id, r))
    };
    // (A window that is a home in ANY of its links is a home: never listed.)
    // Nor is a delegated CHILD: `@agent_child` (the reconciler's verdict), the
    // raw `@agent_parent` (from its birth on, before the first reconcile, and
    // while its parent is parked) or `@agent_spawn_id` without
    // `@agent_kid_orphan` (agent-spawn's child whose parent is still there).
    // It is reached through its parent (the nested rows, the menu, the
    // parent's ask jump), so it holds no pool letter; a key it still carries
    // is free and is unset once another window takes it (rule 4). An ORPHAN
    // (`@agent_kid_orphan` set: its parent's agent is gone, or Mack chose
    // "keep them") is nested under nobody, so it is listed and lettered again
    // like any agent; so is an abby-era ex-child (no spawn id, no link).
    // The FILL order: every agent first (display order), then every shell,
    // so when keys run short a new agent still gets one before a shell does.
    let (agents, shells): (Vec<&Agent>, Vec<&Agent>) = lettered(view)
        .into_iter()
        .filter(|a| {
            let id = a.window_id.as_str();
            !homes.contains(id) && !kids.contains(id) && a.child_of.is_none()
        })
        .partition(|a| !a.state.is_empty());
    let shown: Vec<(String, String)> =
        agents.into_iter().chain(shells).map(|a| (a.window_id.clone(), eff(&a.window_id))).collect();
    let ids: HashSet<&str> = shown.iter().map(|(id, _)| id.as_str()).collect();
    let mut others: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for w in &snap.windows {
        if !ids.contains(w.id.as_str()) && seen.insert(w.id.as_str()) {
            others.push((w.id.clone(), eff(&w.id)));
        }
    }
    let mut a = assign(&shown, &others);
    if let Some(k) = keys {
        // New writes, then any still unseen past RESEND_AFTER (once).
        let now = Instant::now();
        let mut w = k.fresh(std::mem::take(&mut a.writes), now);
        w.extend(k.due(now));
        a.writes = w;
    }
    a
}

/// The ONE tmux command line (`;`-separated) that stores `writes`. Every
/// command is `-q`: tmux aborts a `;` list at its first error, so without
/// it a window closed since the snapshot (`-t @999`: no such window) would
/// drop every write after its own. (An overflow value `;a` is one argv word,
/// never a separator: tmux splits a command list only at a word that ENDS
/// in `;`.)
pub fn command(writes: &[Write]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    for (id, key) in writes {
        if !a.is_empty() {
            a.push(";".into());
        }
        match key {
            Some(c) => a.extend(["set-option", "-q", "-w", "-t", id, OPTION, &c.to_string()].map(String::from)),
            None => a.extend(["set-option", "-q", "-wu", "-t", id, OPTION].map(String::from)),
        }
    }
    a
}

/// How long a write may stay unseen in the snapshots before it is sent
/// once more (a lost write, or two writer threads landing out of order).
pub const RESEND_AFTER: Duration = Duration::from_millis(2500);

/// One write in flight: the value, when it was (last) sent, and whether it
/// has been re-sent already.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    key: Option<Letter>,
    at: Instant,
    resent: bool,
}

/// What this menu has written and tmux has not shown back yet, by window
/// id. While a write is in flight its value counts as the window's key (so
/// a refresh before tmux applied it assigns the same letter), and it is not
/// sent again each tick; if a snapshot still does not show it after
/// [`RESEND_AFTER`] (and the window still exists), it is re-sent ONCE
/// ([`due`](Self::due)). A window that is gone is forgotten, never re-sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyMemo {
    sent: HashMap<String, Sent>,
}

impl KeyMemo {
    /// Forget writes the snapshot now shows (or whose window is gone).
    /// `windows`: every (window id, raw @agent_key) of the snapshot.
    pub fn settle<'a>(&mut self, windows: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let now: HashMap<&str, &str> = windows.into_iter().collect();
        self.sent.retain(|id, s| match (now.get(id.as_str()), s.key) {
            (None, _) => false, // the window is gone
            (Some(raw), Some(c)) => parse_key(raw) != Some(c),
            (Some(raw), None) => !raw.is_empty(),
        });
    }

    /// Forget every in-flight SET whose window is not among `holders` (the
    /// windows that hold a pool letter now). Unsets stay.
    pub fn keep_sets(&mut self, holders: &HashSet<&str>) {
        self.sent.retain(|id, s| s.key.is_none() || holders.contains(id.as_str()));
    }

    /// The key to assign from: an in-flight write, else the snapshot's.
    pub fn effective(&self, id: &str, raw: &str) -> String {
        match self.sent.get(id).map(|s| s.key) {
            Some(Some(c)) => c.to_string(),
            Some(None) => String::new(),
            None => raw.to_string(),
        }
    }

    /// The writes not already in flight; they are recorded as sent at `now`.
    pub fn fresh(&mut self, writes: Vec<Write>, now: Instant) -> Vec<Write> {
        writes
            .into_iter()
            .filter(|(id, k)| {
                if self.sent.get(id).is_some_and(|s| s.key == *k) {
                    return false;
                }
                self.sent.insert(id.clone(), Sent { key: *k, at: now, resent: false });
                true
            })
            .collect()
    }

    /// Writes still unseen [`RESEND_AFTER`] after they were sent and not
    /// re-sent yet: send them once more (call after [`settle`](Self::settle),
    /// so a gone window is never among them). In window-id order.
    pub fn due(&mut self, now: Instant) -> Vec<Write> {
        let mut out: Vec<Write> = self
            .sent
            .iter_mut()
            .filter(|(_, s)| !s.resent && now.saturating_duration_since(s.at) >= RESEND_AFTER)
            .map(|(id, s)| {
                s.resent = true;
                s.at = now;
                (id.clone(), s.key)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    /// `id`'s key as stored (`a`, `;a`; "" none).
    fn got(a: &Assigned, id: &str) -> String {
        a.letters.get(id).map(Letter::to_string).unwrap_or_default()
    }

    fn s(c: char) -> Letter {
        Letter::Single(c)
    }

    /// A write of `key` ("" an unset).
    fn w(id: &str, key: &str) -> Write {
        (id.into(), Letter::parse(key))
    }

    #[test]
    fn keys_parse_strictly() {
        assert_eq!(ALPHABET.iter().collect::<HashSet<_>>().len(), 26);
        let (s, o) = (Letter::Single, Letter::Overflow);
        for (raw, want) in [("a", Some(s('a'))), ("m", Some(s('m'))), (";a", Some(o('a'))), (";m", Some(o('m'))),
            ("", None), ("A", None), ("ab", None), (" a", None), ("1", None), ("é", None), (";", None), (";;", None),
            (";A", None), (";ab", None), ("a;", None), (":a", None), (" ;a", None)] {
            assert_eq!(parse_key(raw), want, "{raw:?}");
        }
        // Round trip, the cap's 3 cells, the hand-out order.
        for k in Letter::all() {
            assert_eq!(Letter::parse(&k.to_string()), Some(k));
            assert_eq!(k.cap().chars().count(), 3, "{k}");
        }
        assert_eq!((s('a').cap(), o('a').cap(), o('k').to_string()), (" a ".into(), ";a ".into(), ";k".to_string()));
        let all: Vec<Letter> = Letter::all().collect();
        assert_eq!((all.len(), all[0], all[25], all[26], all[51]), (52, s('a'), s('m'), o('a'), o('m')));
        assert!(s('z') < o('a'), "singles sort first");
    }

    #[test]
    fn fresh_agents_get_home_row_letters_in_display_order() {
        let a = assign(&l(&[("@5", ""), ("@2", ""), ("@9", "")]), &[]);
        assert_eq!([got(&a, "@5"), got(&a, "@2"), got(&a, "@9")], ["a", "s", "d"]);
        assert_eq!(a.writes, [w("@5", "a"), w("@2", "s"), w("@9", "d")]);
    }

    /// Stable across refreshes: once stored, nothing moves and nothing is written.
    #[test]
    fn stored_letters_stick() {
        let a = assign(&l(&[("@5", "a"), ("@2", "s"), ("@9", "d")]), &[]);
        assert_eq!([got(&a, "@5"), got(&a, "@2"), got(&a, "@9")], ["a", "s", "d"]);
        assert!(a.writes.is_empty());
        // A new agent listed FIRST does not take anyone's letter: the lowest free.
        let a = assign(&l(&[("@20", ""), ("@5", "a"), ("@2", "s"), ("@9", "d")]), &[]);
        assert_eq!(got(&a, "@20"), "f");
        assert_eq!(a.writes, [w("@20", "f")]);
    }

    /// A close frees the letter; the next newcomer reuses the lowest free one.
    #[test]
    fn lowest_free_reuse_after_a_close() {
        let a = assign(&l(&[("@5", "a"), ("@9", "d")]), &[]); // @2 (s) closed
        assert_eq!([got(&a, "@5"), got(&a, "@9")], ["a", "d"]);
        let a = assign(&l(&[("@5", "a"), ("@9", "d"), ("@30", "")]), &[]);
        assert_eq!(got(&a, "@30"), "s");
        // A parked agent is unlisted: its letter is free; it keeps the option,
        // which is unset once someone else holds that letter.
        let a = assign(&l(&[("@5", "a"), ("@9", "d"), ("@30", "")]), &l(&[("@2", "s"), ("@7", "k"), ("@8", "")]));
        assert_eq!(got(&a, "@30"), "s");
        assert_eq!(a.writes, [w("@30", "s"), w("@2", "")]); // @7's k is nobody's: left alone
        // Back from the stash with its option unset: the lowest free letter.
        let a = assign(&l(&[("@2", ""), ("@5", "a"), ("@9", "d"), ("@30", "s")]), &[]);
        assert_eq!(got(&a, "@2"), "f");
        // ...or, when its letter is still free, its own letter back.
        let a = assign(&l(&[("@2", "s"), ("@5", "a"), ("@9", "d")]), &[]);
        assert_eq!(got(&a, "@2"), "s");
        assert!(a.writes.is_empty());
    }

    #[test]
    fn duplicates_go_to_the_lower_window_id() {
        let a = assign(&l(&[("@12", "a"), ("@3", "a"), ("@40", "s")]), &[]);
        assert_eq!([got(&a, "@3"), got(&a, "@12"), got(&a, "@40")], ["a", "d", "s"]);
        assert_eq!(a.writes, [w("@12", "d")]);
        // Junk is reassigned like no key; a linked window (listed twice) is one agent.
        let a = assign(&l(&[("@1", "Z"), ("@2", "s"), ("@2", "s"), ("@1", "Z")]), &[]);
        assert_eq!([got(&a, "@1"), got(&a, "@2")], ["a", "s"]);
        assert_eq!(a.letters.len(), 2);
        assert_eq!(a.writes, [w("@1", "a")]);
        // A listed window is never "unlisted" too.
        let a = assign(&l(&[("@1", "a")]), &l(&[("@1", "a")]));
        assert!(a.writes.is_empty());
    }

    /// Past the 26 singles: the overflow keys `;a ;s ;d …`, in the same
    /// home-row order; past 52 none.
    #[test]
    fn past_26_windows_get_overflow_keys() {
        let many: Vec<(String, String)> = (1..=30).map(|i| (format!("@{i}"), String::new())).collect();
        let a = assign(&many, &[]);
        assert_eq!(a.letters.len(), 30);
        assert_eq!([got(&a, "@1"), got(&a, "@26")], ["a", "m"]);
        assert_eq!([got(&a, "@27"), got(&a, "@28"), got(&a, "@29"), got(&a, "@30")], [";a", ";s", ";d", ";f"]);
        assert_eq!(a.letters.values().filter(|k| !k.is_overflow()).count(), 26);
        assert_eq!(a.writes.len(), 30);
        assert_eq!(a.writes[26], w("@27", ";a"));
        // 60 windows: 52 keys, the last 8 none.
        let lots: Vec<(String, String)> = (1..=60).map(|i| (format!("@{i}"), String::new())).collect();
        let b = assign(&lots, &[]);
        assert_eq!(b.letters.len(), 52);
        assert_eq!([got(&b, "@52"), got(&b, "@53"), got(&b, "@60")], [";m", "", ""]);
    }

    /// An overflow holder keeps `;a` for life: a single that frees up goes to
    /// the NEXT newcomer, never to it.
    #[test]
    fn overflow_holder_keeps_its_key_when_a_single_frees() {
        let many: Vec<(String, String)> = (1..=28).map(|i| (format!("@{i}"), String::new())).collect();
        let a = assign(&many, &[]);
        let mut stored: Vec<(String, String)> = many.iter().map(|(id, _)| (id.clone(), got(&a, id))).collect();
        assert_eq!([&stored[26].1, &stored[27].1], [";a", ";s"]);
        stored.remove(4); // @5 (g) closed
        let b = assign(&stored, &[]);
        assert_eq!([got(&b, "@27"), got(&b, "@28")], [";a", ";s"]);
        assert!(b.writes.is_empty(), "{:?}", b.writes);
        // The next window takes the freed single, not ;d.
        stored.push(("@29".into(), String::new()));
        let c = assign(&stored, &[]);
        assert_eq!((got(&c, "@29"), c.writes.clone()), ("g".to_string(), vec![w("@29", "g")]));
        // An overflow holder that closes frees its key for the next one past 26.
        stored.last_mut().unwrap().1 = "g".into(); // @29's write landed
        stored.retain(|(id, _)| id != "@27");
        stored.push(("@30".into(), String::new()));
        let d = assign(&stored, &[]);
        assert_eq!(got(&d, "@30"), ";a");
    }

    /// Duplicates of an overflow key go to the lower window id; junk keys
    /// (`;;`, `;A`, `ab`, a lone `;`) are reassigned like no key.
    #[test]
    fn overflow_duplicates_and_junk() {
        let mut v: Vec<(String, String)> = ALPHABET.iter().enumerate().map(|(i, c)| (format!("@{}", i + 1), c.to_string())).collect();
        v.extend(l(&[("@40", ";a"), ("@31", ";a"), ("@32", ";;"), ("@33", ";A"), ("@34", "ab"), ("@35", ";")]));
        let a = assign(&v, &[]);
        assert_eq!(got(&a, "@31"), ";a");
        // In display order: @40 (the duplicate's loser), then the junk.
        assert_eq!([got(&a, "@40"), got(&a, "@32"), got(&a, "@33"), got(&a, "@34"), got(&a, "@35")],
            [";s", ";d", ";f", ";g", ";h"]);
        assert_eq!(a.writes, [w("@40", ";s"), w("@32", ";d"), w("@33", ";f"), w("@34", ";g"), w("@35", ";h")]);
        // A single and an overflow key of the same letter are different keys.
        let a = assign(&l(&[("@1", "a"), ("@2", ";a")]), &[]);
        assert_eq!([got(&a, "@1"), got(&a, "@2")], ["a", ";a"]);
        assert!(a.writes.is_empty());
        // A stale overflow claim on an unlisted window is unset once held.
        let a = assign(&l(&[("@2", ";a")]), &l(&[("@9", ";a"), ("@8", ";s")]));
        assert_eq!(a.writes, [w("@9", "")]);
    }

    /// [`of_view`] over a snapshot, as the menu and the sidebar call it
    /// (`--once`: no memo).
    fn of_rows(rows: &[String]) -> Assigned {
        let snap = Snapshot::parse(&rows.join("\n"));
        let c = crate::collate::Collator::new("C");
        let args = crate::view::BuildArgs { client: None, now: 0.0, collator: &c, git: None, log: vec![], watcher_age: None };
        of_view(&snap, &ViewModel::build(&snap, args), None)
    }

    /// Spaces: work (⌘1: first), then hid and main by name. work: its home
    /// @5, its shell @6. hid (`@space_hidden`): a shell @7, an agent @8.
    /// main: its home @1, agents @2 (main:1) and @4 (main:3), a shell @3
    /// (main:2).
    fn pool(set: &[(&str, &str, &str)]) -> Vec<String> {
        type Spec<'a> = (&'a str, u32, &'a str, Vec<(&'a str, &'a str)>);
        let mut rows: Vec<Spec> = vec![
            ("main", 0, "@1", vec![("home", "1")]),
            ("main", 1, "@2", vec![("state", "running")]),
            ("main", 2, "@3", vec![]),
            ("main", 3, "@4", vec![("state", "idle")]),
            ("work", 0, "@5", vec![("home", "1"), ("space_index", "1")]),
            ("work", 1, "@6", vec![("space_index", "1")]),
            ("hid", 1, "@7", vec![("space_hidden", "1")]),
            ("hid", 2, "@8", vec![("state", "running"), ("space_hidden", "1")]),
        ];
        for (id, k, v) in set {
            for r in rows.iter_mut().filter(|r| r.2 == *id) {
                r.3.retain(|(f, _)| f != k);
                r.3.push((k, v));
            }
        }
        let mut out: Vec<String> = rows.iter().map(|(s, i, id, f)| crate::tmux::tests::row(s, *i, id, f)).collect();
        // A client with @spaces on (shells are a thing), unless `set` says "classic".
        if !set.iter().any(|(id, _, _)| *id == "classic") {
            out.push("\x1fclient\x1f/dev/ttys999\x1f@2\x1fmain\x1fon\x1f\x1f".into());
        }
        out
    }

    /// ONE pool for agents and shells. Free letters go to every agent first
    /// (display order: spaces ⌘N first, then by name; each space's agents
    /// by index), then to the shells (display order); a home never; a
    /// hidden session's shell never (its agent, as ever, yes).
    #[test]
    fn shells_share_the_pool_and_homes_never_get_one() {
        let a = of_rows(&pool(&[]));
        let got = |id: &str| a.letters.get(id).copied();
        assert_eq!([got("@8"), got("@2"), got("@4"), got("@6"), got("@3")], [Some(s('a')), Some(s('s')), Some(s('d')), Some(s('f')), Some(s('g'))]);
        assert_eq!((got("@1"), got("@5"), got("@7")), (None, None, None));
        assert_eq!(a.letters.len(), 5);
        // No letter is both a shell's and an agent's.
        assert_eq!(a.letters.values().collect::<HashSet<_>>().len(), a.letters.len());
        // A shell holding a letter an agent also claims: one pool, the lower
        // window id keeps it, the other moves.
        let a = of_rows(&pool(&[("@3", "key", "a"), ("@6", "key", "a")]));
        assert_eq!((a.letters["@3"], a.letters["@6"]), (s('a'), s('g')));
        // @spaces off (classic, no ⌥W table): agents only, as before.
        let a = of_rows(&pool(&[("classic", "", "")]));
        assert_eq!((a.letters.len(), a.letters.get("@3"), a.letters.get("@6")), (3, None, None));
    }

    /// A delegated child (`@agent_child` naming its live parent, or the raw
    /// `@agent_parent` / `@agent_spawn_id`) holds no pool letter: skipped
    /// like a home, its old key free for the next window. An abby-era
    /// ex-child with neither is an agent again.
    #[test]
    fn children_get_no_pool_letter() {
        let a = of_rows(&pool(&[("@4", "child", "@2")]));
        let got = |id: &str| a.letters.get(id).copied();
        assert_eq!([got("@8"), got("@2"), got("@6"), got("@3")], [Some(s('a')), Some(s('s')), Some(s('d')), Some(s('f'))]);
        assert_eq!(got("@4"), None);
        // A child still carrying a key: free, unset once someone holds it.
        let a = of_rows(&pool(&[("@4", "child", "@2"), ("@4", "key", "a")]));
        assert_eq!(a.letters.get("@8"), Some(&s('a')));
        assert!(a.writes.contains(&("@4".to_string(), None)), "{:?}", a.writes);
        // The birth gap (and a parked parent): the raw link, no verdict yet.
        let a = of_rows(&pool(&[("@4", "parent", "@2")]));
        assert_eq!(a.letters.get("@4"), None);
        assert_eq!(a.letters.len(), 4);
        // agent-spawn's child whose parent is still there (identity, no
        // verdict yet, e.g. a parked parent): none.
        let a = of_rows(&pool(&[("@4", "spawn_id", "s-ab1")]));
        assert_eq!(a.letters.get("@4"), None);
        // The same child orphaned (parent gone, "keep them"): nested under
        // nobody, so it is lettered again.
        let a = of_rows(&pool(&[("@4", "spawn_id", "s-ab1"), ("@4", "kid_orphan", "a")]));
        assert!(a.letters.contains_key("@4"));
        // An abby-era ex-child (no link, no spawn id): listed again.
        let a = of_rows(&pool(&[]));
        assert!(a.letters.contains_key("@4"));
    }

    /// Past 26: agents before shells. With every letter but one held by
    /// stored shells, a new agent takes the free single; a new shell gets the
    /// first overflow key.
    #[test]
    fn agents_fill_before_shells_past_26() {
        let mut rows: Vec<String> = Vec::new();
        for (k, c) in ALPHABET.iter().take(25).enumerate() {
            rows.push(crate::tmux::tests::row("main", k as u32 + 1, &format!("@{}", k + 1), &[("key", &c.to_string())]));
        }
        rows.push(crate::tmux::tests::row("main", 26, "@26", &[])); // a new shell, first in display order
        rows.push(crate::tmux::tests::row("zz", 1, "@27", &[("state", "running")])); // a new agent, last
        rows.push("\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain\x1fon\x1f\x1f".into());
        let a = of_rows(&rows);
        assert_eq!([got(&a, "@27"), got(&a, "@26")], ["m", ";a"]);
        assert_eq!(a.writes, [w("@27", "m"), w("@26", ";a")]);
        // Stored letters still stick: the shells keep all 25.
        assert_eq!(a.letters.len(), 27);
    }

    /// A window keeps its letter for life: a shell where an agent starts, and
    /// an agent that exits back to its shell, keep theirs, nothing written.
    /// A home carrying a contested letter has it unset like any unlisted
    /// window.
    #[test]
    fn shell_and_agent_keep_their_letter_across_the_switch() {
        let keys = [("@6", "key", "a"), ("@8", "key", "s"), ("@2", "key", "d"), ("@4", "key", "f"), ("@3", "key", "g")];
        let stored = of_rows(&pool(&keys));
        assert!(stored.writes.is_empty(), "{:?}", stored.writes);
        // claude starts in the shell @3; the agent @2 exits to its shell.
        let mut flip = keys.to_vec();
        flip.extend([("@3", "state", "running"), ("@2", "state", "")]);
        let a = of_rows(&pool(&flip));
        assert_eq!(a.letters, stored.letters);
        assert!(a.writes.is_empty(), "{:?}", a.writes);
        // A home with a stale contested letter: unset; with a free one: left.
        let mut stale = keys.to_vec();
        stale.extend([("@1", "key", "a"), ("@5", "key", "z")]);
        let a = of_rows(&pool(&stale));
        assert_eq!(a.writes, [("@1".to_string(), None)]);
        assert_eq!(a.letters.get("@1"), None);
    }

    #[test]
    fn one_batched_command() {
        assert!(command(&[]).is_empty());
        let c = command(&[("@3".into(), Some(s('a'))), ("@9".into(), None)]);
        assert_eq!(c, ["set-option", "-q", "-w", "-t", "@3", "@agent_key", "a", ";", "set-option", "-q", "-wu", "-t",
            "@9", "@agent_key"]);
        // An overflow key is ONE word `;a` (tmux splits only at a word ending in `;`).
        let c = command(&[w("@3", ";a"), w("@4", "s")]);
        assert_eq!(c, ["set-option", "-q", "-w", "-t", "@3", "@agent_key", ";a", ";", "set-option", "-q", "-w", "-t",
            "@4", "@agent_key", "s"]);
    }

    /// The memo deals in overflow keys like singles.
    #[test]
    fn memo_settles_overflow_keys() {
        let t = Instant::now();
        let mut m = KeyMemo::default();
        assert_eq!(m.fresh(vec![w("@3", ";a")], t).len(), 1);
        assert_eq!(m.effective("@3", ""), ";a");
        m.settle([("@3", "a")]); // a single `a` is not `;a`: still in flight
        assert!(!m.is_empty());
        m.settle([("@3", ";a")]);
        assert!(m.is_empty());
    }

    /// Through [`of_view`]: 28 agents in one space, the last two `;a ;s`.
    #[test]
    fn of_view_hands_out_overflow_keys() {
        let mut rows: Vec<String> =
            (1..=28).map(|i| crate::tmux::tests::row("main", i, &format!("@{i}"), &[("state", "idle")])).collect();
        rows.push("\x1fclient\x1f/dev/ttys999\x1f@1\x1fmain\x1fon\x1f\x1f".into());
        let a = of_rows(&rows);
        assert_eq!([got(&a, "@1"), got(&a, "@26"), got(&a, "@27"), got(&a, "@28")], ["a", "m", ";a", ";s"]);
        assert_eq!(a.writes.len(), 28);
    }

    /// A target that is gone by the time tmux runs the list (`@999`) must
    /// not abort the writes after it: every command in the list is `-q`.
    #[test]
    fn dead_target_never_aborts_the_batch() {
        let c = command(&[("@999".into(), Some(s('a'))), ("@4".into(), Some(s('s'))), ("@998".into(), None), ("@5".into(), Some(s('d')))]);
        let cmds: Vec<&[String]> = c.split(|a| a == ";").collect();
        assert_eq!(cmds.len(), 4);
        for cmd in &cmds {
            assert_eq!(&cmd[..2], ["set-option", "-q"], "{cmd:?}");
        }
        assert_eq!(cmds[1], ["set-option", "-q", "-w", "-t", "@4", "@agent_key", "s"]);
    }

    /// A write the snapshots still don't show after RESEND_AFTER is sent ONE
    /// more time (lost, or overtaken by an older thread); never a loop.
    #[test]
    fn memo_resends_once_after_the_ttl() {
        let t0 = Instant::now();
        let mut m = KeyMemo::default();
        assert_eq!(m.fresh(vec![("@4".into(), Some(s('s')))], t0).len(), 1);
        m.settle([("@4", "")]); // not applied yet
        assert!(m.due(t0 + Duration::from_millis(500)).is_empty()); // too early
        assert!(m.due(t0 + RESEND_AFTER - Duration::from_millis(1)).is_empty());
        assert_eq!(m.due(t0 + RESEND_AFTER), [("@4".to_string(), Some(s('s')))]);
        // Once only, however long it stays unseen; the letter still holds.
        m.settle([("@4", "")]);
        assert!(m.due(t0 + RESEND_AFTER * 3).is_empty());
        assert!(m.fresh(vec![("@4".into(), Some(s('s')))], t0 + RESEND_AFTER * 3).is_empty());
        assert_eq!(m.effective("@4", ""), "s");
        // An unset write the same way.
        let mut m = KeyMemo::default();
        m.fresh(vec![("@6".into(), None)], t0);
        m.settle([("@6", "a")]);
        assert_eq!(m.due(t0 + RESEND_AFTER), [("@6".to_string(), None)]);
        // The window closed: forgotten by settle, never re-sent.
        let mut m = KeyMemo::default();
        m.fresh(vec![("@7".into(), Some(s('d'))), ("@8".into(), Some(s('f')))], t0);
        m.settle([("@8", "")]); // @7 is gone
        assert_eq!(m.due(t0 + RESEND_AFTER * 2), [("@8".to_string(), Some(s('f')))]);
        m.settle([]);
        assert!(m.is_empty() && m.due(t0 + RESEND_AFTER * 9).is_empty());
        // Seen in time: nothing to re-send.
        let mut m = KeyMemo::default();
        m.fresh(vec![("@9".into(), Some(s('g')))], t0);
        m.settle([("@9", "g")]);
        assert!(m.due(t0 + RESEND_AFTER * 2).is_empty());
    }

    /// Seen live 2026-12-07: a tab got its letter, was adopted as a child 3 s
    /// later (agent-spawn cleared the key) before any snapshot had shown the
    /// write, and the re-send put the letter back on the child. A set for a
    /// window that holds no letter any more is forgotten; an unset stays.
    #[test]
    fn memo_forgets_a_set_for_a_window_that_stopped_holding_a_letter() {
        let t0 = Instant::now();
        let mut m = KeyMemo::default();
        m.fresh(vec![("@4".into(), Some(s('w'))), ("@5".into(), Some(s('e'))), ("@6".into(), None)], t0);
        m.settle([("@4", ""), ("@5", ""), ("@6", "a")]);
        m.keep_sets(&HashSet::from(["@5"])); // @4 became a child
        assert_eq!(m.effective("@4", ""), "");
        assert_eq!(m.due(t0 + RESEND_AFTER), [("@5".to_string(), Some(s('e'))), ("@6".to_string(), None)]);
    }

    #[test]
    fn memo_never_resends_and_settles() {
        let t = Instant::now();
        let mut m = KeyMemo::default();
        let w = vec![("@3".to_string(), Some(s('a'))), ("@9".to_string(), None)];
        assert_eq!(m.fresh(w.clone(), t), w);
        assert!(m.fresh(w.clone(), t).is_empty()); // tmux has not caught up: not again
        assert_eq!((m.effective("@3", ""), m.effective("@9", "s"), m.effective("@4", "k")), ("a".into(), "".into(), "k".into()));
        // The snapshot shows @3's letter; @9 still has its stale one.
        m.settle([("@3", "a"), ("@9", "s")]);
        assert_eq!(m.effective("@3", ""), ""); // forgotten: the snapshot is the truth again
        assert_eq!(m.effective("@9", "s"), "");
        m.settle([("@3", "a"), ("@9", "")]);
        assert!(m.is_empty());
        // A window that closed before its write landed is forgotten too.
        m.fresh(vec![("@5".into(), Some(s('d')))], t);
        m.settle([("@3", "a")]);
        assert!(m.is_empty());
        // A different value for the same window is a new write.
        m.fresh(vec![("@5".into(), Some(s('d')))], t);
        assert_eq!(m.fresh(vec![("@5".into(), Some(s('f')))], t).len(), 1);
    }
}
