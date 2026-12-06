//! The overview's read side: one tmux snapshot → the view, as the sidebar
//! builds it ([`crate::sidebar`]'s `once`): the fold and stale thresholds
//! from the raw snapshot's status block, homes hidden, the restore stamps,
//! THE letters (read-only: the overview never writes `@agent_key`), the
//! activity lines, the spaces kept open. Kept across refreshes so the git
//! branch cache is warm.
//!
//! The INSIGHT (each agent's prompt, reply, steps, diff and context, read
//! from its transcript) never holds up a frame: the sidebar's own worker
//! ([`Insights`]) reads it on a thread of its own, and the overview redraws
//! when a result lands ([`Feed::insight_generation`]). The first frame goes
//! up without it. [`Feed::content`] turns what has landed into what the
//! tiles draw ([`Text`], [`Stats`]); the event log ([`Events`]) feeds the
//! timelines.

use super::render::Opts;
use crate::events::Event;
use crate::insight::{DiffStat, Insight, Insights};
use crate::sidebar::status::Bar;
use crate::sidebar::{activity, build_view, fold, hide_homes};
use crate::text;
use crate::tmux::Tmux;
use crate::view::{Agent, Core, ViewModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// What a tile says of an agent, from its transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text {
    /// Mack's latest prompt, in full.
    pub prompt_full: Option<String>,
    /// The agent's latest reply, markdown as written.
    pub reply: Option<String>,
    /// The turn's final message, from its start ([`Insight::final_text`]).
    pub final_text: Option<String>,
    /// Nothing (no step) came after it.
    pub text_last: bool,
    /// The tool calls since the prompt, oldest first ("Running cargo test").
    pub steps: Vec<String>,
}

/// The insight's text (the overview's own engine fills it).
pub fn text_of(i: &Insight) -> Text {
    Text { prompt_full: i.prompt_full.clone(), reply: i.reply.clone(), final_text: i.final_text.clone(), text_last: i.text_last, steps: i.steps.clone() }
}

/// A tile's footer facts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// Uncommitted lines in the files it edited.
    pub diff: Option<DiffStat>,
    /// Its dirty files.
    pub files: usize,
    /// How full its context is (0..=1).
    pub ctx: Option<f64>,
    /// The git branch of its folder ("" outside a repo or not read yet).
    pub branch: String,
}

/// What the tiles draw besides the view: by window id.
#[derive(Debug, Clone, Default)]
pub struct Content {
    pub texts: HashMap<String, Text>,
    pub stats: HashMap<String, Stats>,
    /// A plain `capture-pane` tail of each agent with no transcript (not
    /// Claude, not Codex), newest line last.
    pub tails: HashMap<String, Vec<String>>,
    /// The event log's last hour or so, by window, oldest first
    /// ([`Content::set_events`]).
    events: HashMap<String, Vec<Event>>,
    /// Replies wrapped, by (text hash, width): a frame that changes nothing
    /// re-wraps nothing ([`Content::reply_rows`]); and how many wraps ran.
    wraps: RefCell<HashMap<(u64, usize), Rc<Vec<super::md::Row>>>>,
    pub wrapped: Cell<usize>,
    /// The peeked window's live capture.
    pub peek: Option<(String, Vec<crate::ansi::StyledLine>)>,
    /// The agents on a new turn with no reply yet: (window id, kind, path,
    /// the new turn's prompt), for the worker to read the turn before's
    /// reply ([`super::capture::earlier_reply`])...
    pub want_earlier: Vec<(String, crate::insight::Kind, PathBuf, Option<String>)>,
    /// ...and what it read: by window id, (the prompt it came before, the
    /// reply; "" when there was none). Kept across refreshes.
    pub earlier: HashMap<String, (Option<String>, String)>,
}

/// The most wrapped replies kept (past it the cache starts afresh).
const WRAPS_MAX: usize = 512;

impl Content {
    /// The event log's events (oldest first), bucketed by window.
    pub fn set_events(&mut self, events: Vec<Event>) {
        self.events = super::timeline::by_window(events);
    }

    /// `win`'s events, oldest first.
    pub fn events_of(&self, win: &str) -> &[Event] {
        self.events.get(win).map_or(&[], Vec::as_slice)
    }

    /// `text` wrapped `width` wide ([`super::md::reply`]), from the cache
    /// when it was wrapped before.
    pub fn reply_rows(&self, text: &str, width: usize) -> Rc<Vec<super::md::Row>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        let key = (h.finish(), width);
        if let Some(r) = self.wraps.borrow().get(&key) {
            return r.clone();
        }
        let rows = Rc::new(super::md::reply(text, width));
        self.wrapped.set(self.wrapped.get() + 1);
        let mut m = self.wraps.borrow_mut();
        if m.len() >= WRAPS_MAX {
            m.clear();
        }
        m.insert(key, rows.clone());
        rows
    }

    /// The reply of the turn before `win`'s current one (prompt `prompt`),
    /// when read.
    pub fn earlier_of(&self, win: &str, prompt: &Option<String>) -> Option<&str> {
        self.earlier.get(win).filter(|(p, r)| p == prompt && !r.is_empty()).map(|(_, r)| r.as_str())
    }
}

/// The agent has a transcript the insight reads (its text comes from
/// there); any other shows its pane.
pub fn has_transcript(a: &Agent) -> bool {
    a.insight.is_some() || matches!(a.harness.name(), "claude" | "codex")
}

/// The event log, re-read only when it changed (size or mtime).
#[derive(Debug, Default)]
pub struct Events {
    path: PathBuf,
    seen: Option<(u64, Option<SystemTime>)>,
}

impl Events {
    pub fn new(path: PathBuf) -> Events {
        Events { path, seen: None }
    }

    /// The events, when the log changed since the last call.
    pub fn changed(&mut self) -> Option<Vec<Event>> {
        let stamp = std::fs::metadata(&self.path).ok().map(|m| (m.len(), m.modified().ok()));
        if stamp == self.seen {
            return None;
        }
        self.seen = stamp;
        Some(if stamp.is_some() { crate::events::read_tail_n(&self.path, super::timeline::LOG_BYTES) } else { Vec::new() })
    }
}

pub struct Feed {
    pub core: Core,
    pub client: Option<String>,
    /// The activity lines' reader; None in tests (it reads the real files).
    activity: Option<activity::Activity>,
    pub insights: Insights,
}

impl Feed {
    pub fn new(tmux: Tmux, client: Option<String>) -> Feed {
        let insights = if crate::insight::disabled() { Insights::off() } else { Insights::home() };
        let mut f = Feed::bare(tmux, client, insights);
        f.activity = Some(activity::Activity::home());
        f
    }

    /// No activity reader; `insights` as given (tests: [`Insights::off`]).
    pub fn bare(tmux: Tmux, client: Option<String>, insights: Insights) -> Feed {
        let mut core = Core::new(tmux);
        core.git.branch_wait = Duration::ZERO;
        Feed { core, client, activity: None, insights }
    }

    /// Read tmux now → (the view, the frame's options from tmux: the
    /// clock and the thresholds); None when tmux did not answer (keep the
    /// last frame).
    pub fn load(&mut self) -> Option<(ViewModel, Opts)> {
        let snap = self.core.tmux.try_snapshot()?;
        if !crate::menu::usable(&snap, &self.core.snapshot) {
            return None;
        }
        self.core.snapshot = snap;
        Some(self.build())
    }

    /// The view of the snapshot held, with the insights that have landed so
    /// far; the worker is handed this snapshot (a clone and a send: it never
    /// waits).
    pub fn build(&mut self) -> (ViewModel, Opts) {
        let client = self.client.as_deref();
        let bar = Bar::build(&self.core.snapshot, client);
        hide_homes(&mut self.core.snapshot);
        let now = text::now();
        crate::stamps::apply_once(crate::stamps::store_for(&self.core.tmux).as_deref(), &mut self.core.snapshot, now, &crate::pins::LiveProcs);
        let (mut view, _) = build_view(&mut self.core, client, None);
        if let Some(a) = self.activity.as_mut() {
            a.apply(&mut view);
        }
        fold::Store::new(fold::store_for(&self.core.tmux)).apply(&mut view);
        self.insights.refresh(&self.core.snapshot);
        self.insights.apply(&mut view);
        let opts = Opts { now: Some(now), fold_after: bar.fold_after, stale_after: bar.stale_after, ..Opts::default() };
        (view, opts)
    }

    /// The tiles' text and footer facts for every agent of `view` (kids
    /// too) from the insights filled in, the branches from the git cache;
    /// `into`'s tails, events, peek and earlier replies kept. Also what the
    /// worker should read: the earlier replies of turns with none yet.
    pub fn content(&mut self, view: &ViewModel, into: &mut Content) {
        let now = text::now();
        into.texts.clear();
        into.stats.clear();
        into.want_earlier.clear();
        let agents = view.spaces.iter().flat_map(|s| s.agents.iter()).chain(view.needs.iter().map(|n| &n.agent));
        for a in agents.flat_map(|a| std::iter::once(a).chain(&a.nested)) {
            if into.stats.contains_key(&a.window_id) {
                continue;
            }
            let mut st = Stats { branch: self.core.git.branch(&a.path, now), ..Stats::default() };
            if let Some(i) = &a.insight {
                into.texts.insert(a.window_id.clone(), text_of(i));
                // A new turn with nothing said yet: the turn before's reply.
                if let Some(t) = into.texts.get(&a.window_id).filter(|t| t.reply.is_none() && t.prompt_full.is_some()) {
                    if into.earlier.get(&a.window_id).is_none_or(|(p, _)| *p != t.prompt_full) {
                        into.want_earlier.push((a.window_id.clone(), i.kind, i.transcript.clone(), t.prompt_full.clone()));
                    }
                }
                st.diff = i.diff;
                st.files = i.dirty_files.len();
                st.ctx = i.ctx_fraction();
            }
            into.stats.insert(a.window_id.clone(), st);
        }
    }

    /// How many insight results have landed: a change means redraw with
    /// [`Insights::apply`].
    pub fn insight_generation(&self) -> u64 {
        self.insights.generation()
    }
}
