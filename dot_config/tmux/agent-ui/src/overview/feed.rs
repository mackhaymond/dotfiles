//! The overview's read side: one tmux snapshot → the view, as the sidebar
//! builds it ([`crate::sidebar`]'s `once`): the fold and stale thresholds
//! from the raw snapshot's status block, homes hidden, the restore stamps,
//! THE letters (read-only: the overview never writes `@agent_key`), the
//! activity lines, the spaces kept open. Kept across refreshes so the git
//! branch cache is warm.
//!
//! The INSIGHT (each agent's diff and context, read from its transcript)
//! never holds up a frame: the sidebar's own worker ([`Insights`]) reads it
//! on a thread of its own, and the overview redraws when a result lands
//! ([`Feed::insight_generation`]). The first frame goes up without it.

use crate::insight::Insights;
use super::render::Opts;
use crate::sidebar::status::Bar;
use crate::sidebar::{activity, build_view, fold, hide_homes};
use crate::text;
use crate::tmux::Tmux;
use crate::view::{Core, ViewModel};
use std::time::Duration;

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

    /// How many insight results have landed: a change means redraw with
    /// [`Insights::apply`].
    pub fn insight_generation(&self) -> u64 {
        self.insights.generation()
    }
}
