//! The overview's read side: one tmux snapshot → the view and the left
//! column's options, as the sidebar builds them ([`crate::sidebar`]'s
//! `once` and `App::paint`): the status block and the pause banner from the
//! raw snapshot, homes hidden, the restore stamps, THE letters (read-only:
//! the overview never writes `@agent_key`), the activity lines, the spaces
//! kept open. Kept across refreshes so the git branch cache is warm.
//!
//! The INSIGHT (each agent's diff and context, read from its transcript)
//! never holds up a frame: the sidebar's own worker ([`Insights`]) reads it
//! on a thread of its own, and the overview redraws when a result lands
//! ([`Feed::insight_generation`]). The first frame goes up without it.

use crate::insight::Insights;
use crate::sidebar::layout::Opts;
use crate::sidebar::status::Bar;
use crate::sidebar::{activity, build_view, fold, hide_homes, mode, pause};
use crate::text;
use crate::tmux::Tmux;
use crate::view::{Core, ViewModel};
use std::time::Duration;

pub struct Feed {
    pub core: Core,
    pub client: Option<String>,
    pause: pause::Reader,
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
        Feed { core, client, pause: pause::Reader::home(), activity: None, insights }
    }

    /// Read tmux now → (the view, the left column's options); None when
    /// tmux did not answer (keep the last frame).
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
        let pause = self.pause.phase(&pause::windows(&self.core.snapshot));
        let glow_off = self.pause.glow_off();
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
        let opts = Opts { msg: None, bar, spin: 0, now: Some(now), pause, void_armed: false, glow_off, kids_open: Vec::new(), mode: mode::Mode::Full };
        (view, opts)
    }

    /// How many insight results have landed: a change means redraw with
    /// [`Insights::apply`].
    pub fn insight_generation(&self) -> u64 {
        self.insights.generation()
    }
}
