//! What is NEW for Mack, kept across a restore: `stamps.json`, by session id.
//!
//! The sidebar decides what is new from two window options:
//! - `@agent_since` (`"<epoch> <state>"`, [`crate::tmux::Window::since_t`]):
//!   when the agent last changed state. The Inbox's OPEN band lists idle
//!   agents newest return first by it, a card's age reads it, and the idle
//!   fold and the dormant spaces fall back to it.
//! - `@thread_at` ([`crate::tmux::Window::thread_at`]): when Mack last
//!   prompted the window himself (the idle fold, the dormant spaces).
//!
//! Both are WINDOW options and die with the server. A resurrect restore (or
//! closed-tabs.sh's ⌘Z reopen) brings an agent back in a NEW window running
//! the SAME session (`claude --resume <sid>`), and its SessionStart stamps a
//! fresh `@agent_since` with no `@thread_at`: without this store every
//! restored tab read as just returned (the top of OPEN, a full card, its
//! space kept open for `@space_fold_hours`).
//!
//! So the live sidebar keeps, per session id ([`crate::pins::sessions`], as
//! the pins find it), the last state stamp and the last `@thread_at` it saw,
//! in a small state file ([`store_path`], `~/.local/state/agent-ui/stamps.json`,
//! written whole and atomically, only when a stamp changed), and lays them
//! over the snapshot before the view is built ([`reconcile`], [`apply`]):
//! - `@thread_at` unset on the window: the session's stored one (Mack's
//!   last prompt to that conversation, whichever window it was in).
//! - UNTOUCHED (idle, no `@agent_turn_start` and no `@thread_at`: nothing
//!   has happened in it since its SessionStart) and its state stamp NEWER
//!   than the stored one: the stored stamp. An untouched window never
//!   records a newer stamp over an older one: a SessionStart (a restore, an
//!   agent-refresh restart in place) and an option put back after it are
//!   not events. A real event leaves idle (running, done, asking...) or
//!   starts a turn, and is recorded then. A restored tab lands where it
//!   was, as old as it was.
//! - Untouched, NO entry, the store file already there, and its agent was
//!   started to RESUME a session ([`crate::pins::Sessions::resuming`]: claude
//!   `--resume <id>`, grok `-r <id>`, codex `resume <id>`): an old
//!   conversation the store never
//!   saw (or pruned). It lands OLD: a concrete stamp [`KEEP`] before it was
//!   first met ([`UNKNOWN_AGE`]), remembered in its new entry so it never
//!   drifts (an unknown stamp would read as FRESH to the idle fold and the
//!   dormant spaces, its whole space with it).
//! - Everything else: the window's own stamps, recorded.
//!
//! Without a session id (not resolved yet, an opencode started without one)
//! a window keeps today's behaviour; with no store file yet (the first run)
//! nothing is laid over: every agent is recorded, and from then on a restore
//! lands old tabs as old. A file from a NEWER version of this format is left
//! alone: the sidebar runs without the store. NEEDS YOU is never touched: it
//! goes by the state (agent-jump.sh's list), and a restored tab comes back
//! idle.
//!
//! Entries not seen for [`KEEP`] are pruned; at most [`MAX`] are kept.

use crate::json::{self, Value};
use crate::obj;
use crate::pins::{Procs, Sessions};
use crate::tmux::{Snapshot, Tmux};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The file format this code writes (and the newest it reads).
pub const VERSION: i64 = 1;

/// How long an entry whose session was not seen is kept (seconds): 30 days.
pub const KEEP: i64 = 30 * 86_400;

/// How old a resumed session the store never saw is taken to be (seconds
/// before it was first met): as old as the oldest entry the store keeps.
pub const UNKNOWN_AGE: i64 = KEEP;

/// The most entries kept (the least recently seen go first).
pub const MAX: usize = 1000;

/// How often a live session's `seen` is refreshed (seconds): a write at most
/// this often per entry for that alone.
pub const SEEN_EVERY: i64 = 6 * 3600;

/// The state file: `$AGENT_UI_STAMPS`, else
/// `$XDG_STATE_HOME/agent-ui/stamps.json`, else
/// `~/.local/state/agent-ui/stamps.json` (beside pins.json).
pub fn store_path() -> PathBuf {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let Some(p) = env("AGENT_UI_STAMPS") {
        return PathBuf::from(p);
    }
    let base = env("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state"));
    base.join("agent-ui/stamps.json")
}

/// The state file a process talking to `tmux` keeps: [`store_path`] for the
/// DEFAULT server ([`crate::pins::is_default_server`]); for any other only an
/// explicit `$AGENT_UI_STAMPS`, else none (a throwaway server never reads or
/// rewrites the real stamps). The pins' rule.
pub fn store_for(tmux: &Tmux) -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let explicit = env("AGENT_UI_STAMPS").is_some();
    let default = crate::pins::is_default_server(tmux.socket.as_ref(), env("TMUX").as_deref(), env("TMUX_TMPDIR").as_deref(),
        crate::tmux::uid());
    (default || explicit).then(store_path)
}

/// One session's stamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its last state stamp (`@agent_since`'s epoch); None: never seen one
    /// (a window first met with only a `@thread_at`).
    pub since: Option<i64>,
    /// Mack's last prompt to it (`@thread_at`).
    pub thread_at: Option<i64>,
    /// When it was last seen live (epoch seconds; refreshed every
    /// [`SEEN_EVERY`]).
    pub seen: i64,
}

/// The state file's contents: session id → its stamps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store {
    pub entries: HashMap<String, Entry>,
}

/// What [`Store::load`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    /// No file (or unreadable): the first run.
    Missing,
    /// A file of this version (or junk: an empty store, repaired by the next
    /// write).
    Ours(Store),
    /// A file a NEWER version wrote: never read, never overwritten.
    Foreign,
}

impl Store {
    /// Tolerant: junk is an empty store; an entry without an id is skipped; a
    /// stamp that is not a positive number is unset.
    pub fn parse(text: &str) -> Store {
        let Ok(v) = json::parse(text) else { return Store::default() };
        let num = |e: &Value, k: &str| e.get(k).and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0).map(|n| n as i64);
        let entries = v
            .get("stamps")
            .and_then(Value::as_array)
            .unwrap_or(&[])
            .iter()
            .filter_map(|e| {
                let sid = e.get("sid").and_then(Value::scalar_string).filter(|s| !s.is_empty())?;
                Some((sid, Entry { since: num(e, "since"), thread_at: num(e, "thread_at"), seen: num(e, "seen").unwrap_or(0) }))
            })
            .collect();
        Store { entries }
    }

    /// A file a newer version of this format wrote: a `version` that is not
    /// a number, or one above [`VERSION`]. (No version, or junk: ours.)
    pub fn foreign(text: &str) -> bool {
        let Ok(v) = json::parse(text) else { return false };
        match v.get("version") {
            None | Some(Value::Null) => false,
            Some(x) => x.as_f64().is_none_or(|n| n > VERSION as f64),
        }
    }

    /// Sorted by session id (a stable file: the same store, the same bytes).
    pub fn to_json(&self) -> String {
        let mut sids: Vec<&String> = self.entries.keys().collect();
        sids.sort();
        let rows: Vec<Value> = sids
            .into_iter()
            .map(|s| {
                let e = &self.entries[s];
                obj![("sid", s), ("since", e.since), ("thread_at", e.thread_at), ("seen", e.seen)]
            })
            .collect();
        obj![("version", VERSION), ("stamps", Value::Arr(rows))].to_json_pretty() + "\n"
    }

    /// The file at `path` ([`Loaded`]).
    pub fn load(path: &Path) -> Loaded {
        match std::fs::read_to_string(path) {
            Ok(t) if Store::foreign(&t) => Loaded::Foreign,
            Ok(t) => Loaded::Ours(Store::parse(&t)),
            Err(_) => Loaded::Missing,
        }
    }

    /// Written whole: a temp file beside it, then a rename (a reader never
    /// sees half a file); its folder made when missing.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Drop the entries not seen for [`KEEP`], then the least recently seen
    /// beyond [`MAX`]. Whether anything went.
    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|_, e| now - e.seen <= KEEP);
        if self.entries.len() > MAX {
            let mut by_seen: Vec<(i64, String)> = self.entries.iter().map(|(s, e)| (e.seen, s.clone())).collect();
            by_seen.sort();
            for (_, s) in by_seen.into_iter().take(self.entries.len() - MAX) {
                self.entries.remove(&s);
            }
        }
        self.entries.len() != before
    }
}

/// What to lay over one window's row(s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Patch {
    /// Some: its state stamp ([`crate::tmux::Window::since_t`]) becomes this.
    pub since: Option<i64>,
    /// Some: its `@thread_at`, unset on the window, becomes this.
    pub thread_at: Option<i64>,
}

/// Nothing has happened in the window since its agent (re)started: idle (its
/// RAW `@agent_state`: what the hooks wrote, not a status), no
/// turn started (`@agent_turn_start`, 0 counts as unset) and no prompt from
/// Mack (`@thread_at`).
fn untouched(w: &crate::tmux::Window) -> bool {
    w.raw_state.trim() == "idle" && w.turn_start.is_none_or(|t| t <= 0) && w.thread_at.is_none()
}

/// The agent windows of `snap` with no session id in `s` (not resolved
/// yet): ids, each once.
fn unresolved<'a>(snap: &'a Snapshot, s: &Sessions) -> HashSet<&'a str> {
    snap.windows.iter().filter(|w| !w.state.is_empty() && !w.home && !s.now.contains_key(&w.id)).map(|w| w.id.as_str()).collect()
}

/// One pass over `snap`'s agent windows (the module docs): `store` brought up
/// to date, the patches to lay over the snapshot, and whether the store
/// changed. `s`: [`crate::pins::sessions`]; `had_file`: the store file was
/// there (the "no entry: OLD" rule needs it).
pub fn reconcile(store: &mut Store, snap: &Snapshot, s: &Sessions, had_file: bool, now: i64) -> (HashMap<String, Patch>, bool) {
    let mut patches = HashMap::new();
    let mut changed = false;
    let mut done_wins: HashSet<&str> = HashSet::new();
    let mut done_sids: HashSet<&str> = HashSet::new();
    for w in &snap.windows {
        if w.state.is_empty() || w.home || !done_wins.insert(w.id.as_str()) {
            continue;
        }
        // (One window per session: two windows naming one would fight over it.)
        let Some(sid) = s.now.get(&w.id).filter(|sid| done_sids.insert(sid.as_str())) else { continue };
        // Kept under an id its agent was started to resume (a resumed claude
        // may report a new one): re-keyed.
        if !store.entries.contains_key(sid) {
            let old = s.resumed.get(&w.id).into_iter().flatten().find(|o| store.entries.contains_key(*o));
            if let Some(e) = old.cloned().and_then(|o| store.entries.remove(&o)) {
                store.entries.insert(sid.clone(), e);
                changed = true;
            }
        }
        let live = w.since_t;
        let mut patch = Patch::default();
        let stands_in = match (live, store.entries.get(sid)) {
            (Some(l), Some(e)) if untouched(w) => e.since.is_none_or(|t| t < l),
            (Some(_), None) if untouched(w) => had_file && s.resuming.contains(&w.id),
            _ => false,
        };
        if stands_in {
            let e = store.entries.entry(sid.clone()).or_insert_with(|| {
                changed = true;
                Entry { since: None, thread_at: None, seen: now }
            });
            if e.since.is_none() {
                // Never a stamp to go by: as old as the store goes.
                e.since = Some(now - UNKNOWN_AGE);
                changed = true;
            }
            patch.since = e.since;
            if now - e.seen >= SEEN_EVERY {
                e.seen = now;
                changed = true;
            }
        } else if live.is_some() || w.thread_at.is_some() || store.entries.contains_key(sid) {
            let e = store.entries.entry(sid.clone()).or_insert_with(|| {
                changed = true;
                Entry { since: None, thread_at: None, seen: now }
            });
            if live.is_some() && e.since != live {
                e.since = live;
                changed = true;
            }
            if w.thread_at.is_some() && e.thread_at != w.thread_at {
                e.thread_at = w.thread_at;
                changed = true;
            }
            if now - e.seen >= SEEN_EVERY {
                e.seen = now;
                changed = true;
            }
        }
        if w.thread_at.is_none() {
            patch.thread_at = store.entries.get(sid).and_then(|e| e.thread_at);
        }
        if patch != Patch::default() {
            patches.insert(w.id.clone(), patch);
        }
    }
    changed |= store.prune(now);
    (patches, changed)
}

/// Lay `patches` over every row of their windows (a window linked into two
/// sessions has a row in each). Only `since_t` and `thread_at`: the raw
/// `@agent_since` stays as tmux holds it (an ask's identity reads it).
pub fn apply(snap: &mut Snapshot, patches: &HashMap<String, Patch>) {
    if patches.is_empty() {
        return;
    }
    for w in snap.windows.iter_mut() {
        if let Some(p) = patches.get(&w.id) {
            if let Some(since) = p.since {
                w.since_t = Some(since);
            }
            if w.thread_at.is_none() {
                w.thread_at = p.thread_at;
            }
        }
    }
}

/// The live sidebar's side: the store kept in memory (re-read only when the
/// file changed), the session ids re-resolved ([`Sync::tick`]'s schedule),
/// [`reconcile`] on every refresh (no file read, no fork), the file written
/// only when a stamp changed.
#[derive(Debug)]
pub struct Sync {
    path: PathBuf,
    dir: PathBuf,
    store: Store,
    had_file: bool,
    /// The file is a newer version's: no store at all ([`Loaded::Foreign`]).
    foreign: bool,
    mtime: Option<SystemTime>,
    sessions: Sessions,
    sig: u64,
    last: f64,
    /// The session files' folder's mtime at the last lookup (a new file
    /// changes it: a claude that just started).
    dir_mtime: Option<SystemTime>,
    /// Agent windows with no session id yet → when first seen so.
    waiting: HashMap<String, f64>,
    /// How many times the file was written (observable for the tests).
    pub writes: u32,
    /// How many session lookups ran (observable for the tests).
    pub lookups: u32,
}

impl Sync {
    /// The session ids are looked up again at least this often (seconds).
    pub const EVERY: f64 = 10.0;
    /// ...and this often while an agent window waits for its id, or after
    /// the session files' folder changed.
    pub const RETRY: f64 = 1.5;
    /// How long a window may wait for its id at [`Sync::RETRY`]'s pace (an
    /// opencode started without an id never gets one).
    pub const RETRY_FOR: f64 = 30.0;

    /// `path`: the state file; `dir`: claude's session files
    /// ([`crate::pins::claude_sessions_dir`]).
    pub fn new(path: PathBuf, dir: PathBuf) -> Sync {
        Sync {
            path,
            dir,
            store: Store::default(),
            had_file: false,
            foreign: false,
            mtime: None,
            sessions: Sessions::default(),
            sig: 0,
            last: f64::NEG_INFINITY,
            dir_mtime: None,
            waiting: HashMap::new(),
            writes: 0,
            lookups: 0,
        }
    }

    /// The sync a sidebar on `tmux` runs: None off the default server
    /// without `$AGENT_UI_STAMPS` ([`store_for`]).
    pub fn for_tmux(tmux: &Tmux) -> Option<Sync> {
        store_for(tmux).map(|p| Sync::new(p, crate::pins::claude_sessions_dir()))
    }

    fn reload(&mut self) {
        let m = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if m != self.mtime {
            self.mtime = m;
            (self.store, self.had_file, self.foreign) = match Store::load(&self.path) {
                Loaded::Missing => (Store::default(), false, false),
                Loaded::Ours(s) => (s, true, false),
                Loaded::Foreign => (Store::default(), true, true),
            };
        }
    }

    /// What the windows look like to the session lookup: their ids, panes
    /// and kinds, whether they are agents, the codex hook's id.
    fn signature(snap: &Snapshot) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for w in &snap.windows {
            (&w.id, w.state.is_empty(), &w.session_id, &w.kind).hash(&mut h);
            for p in &w.pane_list {
                (&p.id, p.pid).hash(&mut h);
            }
        }
        h.finish()
    }

    /// The session ids, looked up again when the windows changed, every
    /// [`Sync::EVERY`], and every [`Sync::RETRY`] while the session files'
    /// folder changed (one stat) or an agent window has waited less than
    /// [`Sync::RETRY_FOR`] for its id (a restored claude writes its session
    /// file after its window exists).
    fn lookup(&mut self, snap: &Snapshot, now: f64, procs: &dyn Procs) {
        let sig = Self::signature(snap);
        let dm = std::fs::metadata(&self.dir).and_then(|m| m.modified()).ok();
        let soon = dm != self.dir_mtime || self.waiting.values().any(|&t| now - t < Self::RETRY_FOR);
        let due = sig != self.sig || now - self.last >= Self::EVERY || soon && now - self.last >= Self::RETRY;
        if !due {
            return;
        }
        (self.sig, self.last, self.dir_mtime) = (sig, now, dm);
        self.lookups += 1;
        self.sessions = crate::pins::sessions(snap, &self.dir, procs);
        let left = unresolved(snap, &self.sessions);
        self.waiting.retain(|id, _| left.contains(id.as_str()));
        for id in left {
            self.waiting.entry(id.to_string()).or_insert(now);
        }
    }

    /// One refresh against `snap` at `now`: the stamps recorded (the file
    /// saved when one changed) and laid over `snap` ([`apply`]).
    pub fn tick(&mut self, snap: &mut Snapshot, now: f64, procs: &dyn Procs) {
        if snap.windows.is_empty() {
            return;
        }
        self.reload();
        if self.foreign {
            return;
        }
        self.lookup(snap, now, procs);
        let (patches, changed) = reconcile(&mut self.store, snap, &self.sessions, self.had_file, now as i64);
        if changed && self.store.save(&self.path).is_ok() {
            self.writes += 1;
            self.had_file = true;
            self.mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        }
        apply(snap, &patches);
    }
}

/// Read only (`sidebar --once`): the file's stamps laid over `snap`, nothing
/// written, nothing remembered. `path`: [`store_for`]'s (None: nothing).
pub fn apply_once(path: Option<&Path>, snap: &mut Snapshot, now: f64, procs: &dyn Procs) {
    let Some(path) = path else { return };
    let Loaded::Ours(mut store) = Store::load(path) else { return };
    if snap.windows.is_empty() {
        return;
    }
    let s = crate::pins::sessions(snap, &crate::pins::claude_sessions_dir(), procs);
    let (patches, _) = reconcile(&mut store, snap, &s, true, now as i64);
    apply(snap, &patches);
}

#[cfg(test)]
mod tests;
