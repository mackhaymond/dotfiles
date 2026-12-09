//! The overview's read side: one tmux snapshot → the view, as the sidebar
//! builds it ([`crate::sidebar`]'s `once`): the fold and stale thresholds
//! from the raw snapshot's status block, homes hidden, the restore stamps,
//! THE letters (read-only: the overview never writes `@agent_key`), the
//! activity lines, the spaces kept open. Kept across refreshes so the git
//! branch cache is warm.
//!
//! The INSIGHT (each agent's final message and last step, read from its
//! transcript) never holds up a frame: the sidebar's own worker
//! ([`Insights`]) reads it on a thread of its own, and the overview redraws
//! when a result lands ([`Feed::insight_generation`]). The first frame goes
//! up without it. [`Feed::content`] turns what has landed into what the
//! cards say ([`Content`]).

use super::render::Opts;
use super::{leftovers, machine};
use std::time::Instant;
use crate::insight::{AgentText, Insights};
use crate::sidebar::status::Bar;
use crate::sidebar::{activity, build_view, fold, hide_homes};
use crate::text;
use crate::tmux::Tmux;
use crate::view::{Core, ViewModel};
use std::collections::HashMap;
use std::time::Duration;

/// What the list draws besides the view.
#[derive(Debug, Clone, Default)]
pub struct Content {
    /// What each agent said (kids too), by window id: its card's second
    /// line when it has no report of its own (its last step, the first
    /// sentence of its reply).
    pub texts: HashMap<String, AgentText>,
    /// LEFTOVERS as last read ([`Feed::extras`]; None: not read yet, or
    /// tmux did not answer).
    pub left: Option<leftovers::Summary>,
    /// The MACHINE line.
    pub machine: machine::Machine,
}

pub struct Feed {
    pub core: Core,
    pub client: Option<String>,
    /// The activity lines' reader; None in tests (it reads the real files).
    activity: Option<activity::Activity>,
    pub insights: Insights,
    /// The MACHINE line's sampler, and when LEFTOVERS were last read.
    pub sampler: machine::Sampler,
    left_at: Option<Instant>,
}

impl Feed {
    /// The MACHINE line (at most every [`machine::EVERY`]) and LEFTOVERS
    /// (every [`leftovers::EVERY`], or now with `force`) into `into` →
    /// whether either changed.
    pub fn extras(&mut self, into: &mut Content, force: bool) -> bool {
        let m = self.sampler.sample();
        let mut changed = m != into.machine;
        into.machine = m;
        if force || self.left_at.is_none_or(|t| t.elapsed() >= leftovers::EVERY) {
            self.left_at = Some(Instant::now());
            let l = leftovers::read(&self.core.tmux).map(|l| leftovers::summary(&l, leftovers::now_ms(), &leftovers::LiveAlive));
            // (tmux did not answer: keep the last.)
            if l.is_some() && l != into.left {
                into.left = l;
                changed = true;
            }
        }
        changed
    }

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
        Feed { core, client, activity: None, insights, sampler: machine::Sampler::default(), left_at: None }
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

    /// What every agent of `view` (kids too) said, from the insights
    /// filled in.
    pub fn content(&mut self, view: &ViewModel, into: &mut Content) {
        into.texts.clear();
        let agents = view.spaces.iter().flat_map(|s| s.agents.iter()).chain(view.needs.iter().map(|n| &n.agent));
        for a in agents.flat_map(|a| std::iter::once(a).chain(&a.nested)) {
            if let Some(i) = &a.insight {
                into.texts.entry(a.window_id.clone()).or_insert_with(|| AgentText { final_text: i.final_text.clone(), last_step: i.last_step.clone() });
            }
        }
    }

    /// How many insight results have landed: a change means redraw with
    /// [`Insights::apply`].
    pub fn insight_generation(&self) -> u64 {
        self.insights.generation()
    }
}
