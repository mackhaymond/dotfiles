//! % DONE: how far an agent is toward coming back to Mack with its turn
//! done, as the agent itself reports it (Mack: "a main stat shown on each
//! row in the sidebar must be % done with current task, as in, % done to
//! coming back to me with done status").
//!
//! The report is the window option `@agent_progress`, written by the
//! `progress` tool / `agent-progress` CLI on the agent's own tab:
//!
//! ```text
//! @agent_progress "<pct> <epoch> <turn_start> <until|-> <label>"
//! ```
//!
//! - `pct` 0-99 (100 is never reported: done is the state's, not a number);
//! - `epoch` when it was reported (unix seconds);
//! - `turn_start` the window's `@agent_turn_start` at report time (0 unset);
//! - `until` a PARENT's range end while its tab children are out (`-` none):
//!   it shows `pct + (until − pct) × the kids' mean progress`;
//! - `label` the rest, one line (what it is doing; drawn nowhere yet).
//!
//! A report stands while the option is set: the indicator UNSETS it when a
//! new ask begins (Mack's own prompt, `clear_state`), and that unset is the
//! one authority for "a new ask". `@agent_turn_start` is not: it is
//! restamped on every real prompt, a peer agent's message included, while
//! the ask (and its report) goes on. So `turn_start` is kept (the JSON
//! dump shows it) but never compared. A malformed value is no report,
//! never a panic.
//!
//! The CELL ([`cell`], [`Cell`]) is what a card shows, 4 cells wide
//! ([`Cell::text`]), or the number alone where a mode has fewer
//! ([`Cell::short`]):
//!
//! ```text
//!   ` 42%`  fresh: reported in the last 5 min (bright)
//!   ` 42%`  stale: last report over 5 min old (dim)
//!   `~42%`  old: over 15 min (grey)
//!   `~35%`  a SEED, no report yet: the % its ETR's clock implies (dim;
//!           see THE SEED below)
//!   `   ⋯`  no report yet, the turn under 60 s old; or a harness that
//!           cannot be made to report (not Claude Code, nor a Codex tab
//!           whose hooks are marked live), however old
//!   `  ?%`  no report yet, past that, on a harness that can (the warning
//!           colour; [`enforced`])
//!   ` 42%`  asking (needs-input): the last number, frozen, never dimmed
//!   `   ✓`  done
//! ```
//!
//! The number shown is capped at [`CAP`] until the state is done (agents
//! run high and early: the research's calibration guard).
//!
//! ETR (estimated time remaining, Mack 2026-12-07: "have agents give ETRs
//! and have that displayed next to % done"): the report's `etr` minutes,
//! stored by the same writers as a DEADLINE in a second window option,
//!
//! ```text
//! @agent_progress_eta "<unix seconds>"   report epoch + etr × 60
//! ```
//!
//! set in the same tmux call as `@agent_progress` and unset by a report
//! without one. It rides on the [`Report`] ([`Report::eta`]; no report, no
//! ETR) and is drawn right before a WORKING agent's number, which keeps its
//! column ([`etr`], [`Etr`]), counting down from the deadline at each
//! redraw: `~12m 80%`, `~1h20`
//! from an hour (5-minute steps), `~1m` under a minute, and past the
//! deadline `+3m` (time over, the warning colour). None for an asking,
//! idle or done agent, a `?%` / `⋯` cell, or a report without one.
//!
//! A GOAL (Mack 2026-12-22): the window option `@agent_goal` names what that
//! ETR is for (`build 26 on the phone`), written with the deadline and unset
//! with it. The deadline is then the goal's own, stamped apart from the
//! report, so it may lie BEFORE the report's epoch (a goal already overdue
//! when its agent reports): `+3m` is drawn ([`Report::with_goal_eta`]).
//! Without a goal such a deadline is no ETR, as ever. The card draws the
//! goal in its live detail's place ([`crate::view::Agent::goal_now`]).
//!
//! THE SEED (Mack 2026-12-08: "I want sidebar to always show ETR and % on
//! it"): when a tab's job opens, tmux-mcp writes a placeholder before the
//! agent's first report, a 0% `@agent_progress` with no label and agent-time's
//! ETR in `@agent_progress_eta`, marked by a third window option,
//!
//! ```text
//! @agent_progress_seed "1"   unset by the first real report (same tmux call)
//! ```
//!
//! ([`Report::seed`]). A seeded WORKING agent's cell is an ESTIMATE from the
//! clock ([`Cell::Estimate`], [`estimate`]): elapsed ÷ (elapsed + remaining),
//! elapsed since the seed and remaining to its deadline, clamped to
//! [`EST_MIN`]..[`CAP`], drawn `~35%` in the card's dim (an estimate, not a
//! reported number), its ETR beside it counting down as any ETR does; past
//! the deadline `~95%` and the ETR over (`+3m`). Asking with only a seed:
//! no cell (there is no number of the agent's to freeze). A seed counts as
//! no progress for a parent's span (its 0).

use crate::tmux::Window;

/// A report older than this (seconds) is STALE: drawn dim.
pub const STALE_AFTER: i64 = 5 * 60;
/// Older than this (seconds), OLD: `~42%`, grey.
pub const OLD_AFTER: i64 = 15 * 60;
/// A turn with no report yet shows `⋯` this long (seconds), then `?%`.
pub const FIRST_REPORT: i64 = 60;
/// The highest number shown before the state is done.
pub const CAP: u8 = 95;
/// The cell's width in a full card.
pub const WIDTH: usize = 4;
/// The furthest an ETR's deadline may lie past its report (seconds; a
/// goal's, either side of it): the writers' cap, a day.
pub const ETA_MAX: i64 = 1440 * 60;
/// The lowest an estimate ([`Cell::Estimate`]) shows: a seeded row says it
/// has begun.
pub const EST_MIN: u8 = 1;
/// How deep a parent's span reads its children's own spans (a grandchild's
/// progress fills its parent's, which fills the root's).
const DEPTH: u8 = 3;

/// One `@agent_progress` report, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// 0-99.
    pub pct: u8,
    /// When it was reported (epoch seconds).
    pub at: i64,
    /// The `@agent_turn_start` it was reported in (0: none was set).
    pub turn_start: i64,
    /// A parent's range end while its children are out (pct..=99).
    pub until: Option<u8>,
    /// What it is doing, one line, control characters blanked.
    pub label: String,
    /// Its ETR's deadline (epoch seconds, `@agent_progress_eta`,
    /// [`Report::with_eta`]); None: it gave none.
    pub eta: Option<i64>,
    /// A SEED, not the agent's own report (`@agent_progress_seed` is `1`,
    /// [`Report::with_seed`]): drawn as an [`estimate`] from the clock.
    pub seed: bool,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 18 && s.bytes().all(|b| b.is_ascii_digit())
}

impl Report {
    /// The option's value → a report; None when it is unset or malformed
    /// (a field missing, not a number, a negative). A pct over 99 reads as
    /// 99 (the writers clamp; a hand-set 100 is still not done), an `until`
    /// under pct as pct.
    pub fn parse(raw: &str) -> Option<Report> {
        let mut f = raw.trim_start().splitn(5, ' ');
        let (pct, at, ts, until) = (f.next()?, f.next()?, f.next()?, f.next()?.trim_end());
        let label = f.next().unwrap_or("");
        if !digits(pct) || !digits(at) || !digits(ts) {
            return None;
        }
        let pct = pct.parse::<u64>().ok()?.min(99) as u8;
        let until = match until {
            "-" => None,
            u if digits(u) => Some((u.parse::<u64>().ok()?.min(99) as u8).max(pct)),
            _ => return None,
        };
        let label = crate::text::sanitize(label).trim().to_string();
        Some(Report { pct, at: at.parse().ok()?, turn_start: ts.parse().ok()?, until, label, eta: None, seed: false })
    }

    /// This report with its ETR deadline, `@agent_progress_eta` (`raw`,
    /// trimmed digits): kept only when it falls within [`ETA_MAX`] after the
    /// report itself (the writers stamp it from the same epoch), so a junk
    /// or foreign value is no ETR, never a wild one.
    pub fn with_eta(mut self, raw: &str) -> Report {
        let t = raw.trim();
        self.eta = if digits(t) { t.parse::<i64>().ok().filter(|&d| d >= self.at && d - self.at <= ETA_MAX) } else { None };
        self
    }

    /// [`Report::with_eta`] for a tab with a goal (`@agent_goal`): the
    /// deadline is the goal's, so it may be past already when the report is
    /// stamped. Kept within [`ETA_MAX`] either side of the report.
    pub fn with_goal_eta(mut self, raw: &str) -> Report {
        let t = raw.trim();
        self.eta = if digits(t) { t.parse::<i64>().ok().filter(|&d| d.abs_diff(self.at) <= ETA_MAX as u64) } else { None };
        self
    }

    /// This report marked a seed or not by `@agent_progress_seed` (`raw`):
    /// digits other than 0 (trimmed; the seed's write time, its identity,
    /// or an older writer's `1`) are a seed; anything else, unset included,
    /// a report.
    pub fn with_seed(mut self, raw: &str) -> Report {
        let t = raw.trim();
        self.seed = digits(t) && t.bytes().any(|b| b != b'0');
        self
    }

    /// The number this report stands for, before any cap: its pct, or for
    /// a parent with a span (`until`) and its children's mean progress
    /// `kids` (0..=1), `pct + (until − pct) × kids`, rounded down. No
    /// children found: its pct.
    pub fn value(&self, kids: Option<f64>) -> u8 {
        match (self.until, kids) {
            (Some(u), Some(f)) => {
                let f = if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 };
                (f64::from(self.pct) + f64::from(u.saturating_sub(self.pct)) * f).floor() as u8
            }
            _ => self.pct,
        }
    }
}

/// What a card's % cell says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// A report no older than [`STALE_AFTER`]: ` 42%`, bright.
    Fresh(u8),
    /// Older than [`STALE_AFTER`]: the same text, dim.
    Stale(u8),
    /// Older than [`OLD_AFTER`]: `~42%`, grey.
    Old(u8),
    /// Asking (needs-input): the last number, frozen (no staleness).
    Frozen(u8),
    /// A SEEDED working agent, no report of its own yet: the % its ETR's
    /// clock implies ([`estimate`]), `~35%`, dim.
    Estimate(u8),
    /// No report yet, the turn under [`FIRST_REPORT`] old (or a harness
    /// that cannot be made to report, however old): `⋯`.
    Starting,
    /// No report, past that, where reporting is enforced: `?%`, the
    /// warning colour.
    Unknown,
    /// The state is done: `✓`.
    Done,
}

impl Cell {
    /// The 4-cell form ([`WIDTH`]), right-aligned: ` 42%`, `~42%`, `  ?%`,
    /// `   ⋯`, `   ✓`.
    pub fn text(self) -> String {
        let t = match self {
            Cell::Fresh(n) | Cell::Stale(n) | Cell::Frozen(n) => format!("{n}%"),
            Cell::Old(n) | Cell::Estimate(n) => format!("~{n}%"),
            Cell::Starting => "⋯".into(),
            Cell::Unknown => "?%".into(),
            Cell::Done => "✓".into(),
        };
        format!("{t:>WIDTH$}")
    }

    /// The number alone, for a mode with less room (compact, the rail):
    /// `42`, `~42`, `?`, `⋯`, `✓`.
    pub fn short(self) -> String {
        match self {
            Cell::Fresh(n) | Cell::Stale(n) | Cell::Frozen(n) => n.to_string(),
            Cell::Old(n) | Cell::Estimate(n) => format!("~{n}"),
            Cell::Starting => "⋯".into(),
            Cell::Unknown => "?".into(),
            Cell::Done => "✓".into(),
        }
    }

    /// The number shown, when there is one.
    pub fn pct(self) -> Option<u8> {
        match self {
            Cell::Fresh(n) | Cell::Stale(n) | Cell::Old(n) | Cell::Frozen(n) | Cell::Estimate(n) => Some(n),
            _ => None,
        }
    }
}

/// The cell for an agent in `state` (its library-derived state word,
/// [`crate::view::Agent::state`]; "" for a closed parent's turn)
/// with its `report` (None: none), its turn's start `started`
/// (`@agent_turn_start`, else its state stamp; None unknown), its
/// children's mean progress `kids` (a parent's span, [`kids_progress`]), at
/// `now`; `enforced`: its harness can be made to report (Claude Code's
/// hooks, [`enforced`]). Working (`running`): the number, by the report's
/// age; with none, `⋯` while the turn is under [`FIRST_REPORT`] old, else
/// `?%` where reporting is enforced and `⋯` still where it is not (an agent
/// that cannot report is never flagged for not reporting). Asking: the last
/// number frozen (no report: no cell). Done: `✓`. Any other state (idle,
/// failed, paused, a shell): no cell. A SEED ([`Report::seed`]) is no
/// report of the agent's: working, its [`estimate`] (`~35%`); a seed with
/// no deadline is no report at all; asking, no cell.
pub fn cell(state: &str, report: Option<&Report>, started: Option<i64>, kids: Option<f64>, now: f64, enforced: bool) -> Option<Cell> {
    let shown = |r: &Report| r.value(kids).min(CAP);
    let est = report.filter(|r| r.seed).and_then(|r| estimate(r, now));
    let report = report.filter(|r| !r.seed);
    match state {
        "done" => Some(Cell::Done),
        "needs-input" => report.map(|r| Cell::Frozen(shown(r))),
        "running" => Some(match report {
            None if est.is_some() => Cell::Estimate(est.unwrap_or(EST_MIN)),
            Some(r) => {
                let age = now - r.at as f64;
                if age > OLD_AFTER as f64 {
                    Cell::Old(shown(r))
                } else if age > STALE_AFTER as f64 {
                    Cell::Stale(shown(r))
                } else {
                    Cell::Fresh(shown(r))
                }
            }
            None if !enforced => Cell::Starting,
            None => match started.filter(|&t| t > 0) {
                Some(t) if now - (t as f64) < FIRST_REPORT as f64 => Cell::Starting,
                _ => Cell::Unknown,
            },
        }),
        _ => None,
    }
}

/// A seed's estimated % at `now`: the share of its ETR's span (the seed's
/// epoch to its deadline) gone by, elapsed ÷ (elapsed + remaining), rounded,
/// clamped to [`EST_MIN`]..[`CAP`] (past the deadline, [`CAP`]). None
/// without a deadline.
pub fn estimate(r: &Report, now: f64) -> Option<u8> {
    let eta = r.eta? as f64;
    let elapsed = (now - r.at as f64).max(0.0);
    let remaining = eta - now;
    if remaining <= 0.0 {
        return Some(CAP);
    }
    let f = elapsed / (elapsed + remaining);
    Some(((f * 100.0).round() as i64).clamp(i64::from(EST_MIN), i64::from(CAP)) as u8)
}

/// A working agent's ETR at a moment: the time left to its deadline, or,
/// past it, the time over. Whole seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etr {
    /// Before the deadline (0 at it): `~12m`.
    Left(i64),
    /// Past the deadline: `+3m`, the warning colour.
    Over(i64),
}

impl Etr {
    /// The ETR of deadline `eta` at `now` (epoch seconds).
    pub fn at(eta: i64, now: f64) -> Etr {
        let d = eta as f64 - now;
        if d >= 0.0 {
            Etr::Left(d.round() as i64)
        } else {
            Etr::Over((-d).round() as i64)
        }
    }

    /// Past its deadline.
    pub fn over(self) -> bool {
        matches!(self, Etr::Over(_))
    }

    /// Its text, one token: `~12m` (whole minutes, at least `~1m`), from an
    /// hour `~1h20` (5-minute steps, `~2h` on the hour); over, `+3m`,
    /// `+1h05`.
    pub fn text(self) -> String {
        let (mark, secs) = match self {
            Etr::Left(s) => ('~', s),
            Etr::Over(s) => ('+', s),
        };
        let m = ((secs.max(0) as f64) / 60.0).round().max(1.0) as i64;
        if m < 60 {
            return format!("{mark}{m}m");
        }
        let r = ((m as f64) / 5.0).round() as i64 * 5;
        match (r / 60, r % 60) {
            (h, 0) => format!("{mark}{h}h"),
            (h, mm) => format!("{mark}{h}h{mm:02}"),
        }
    }
}

/// The ETR a card draws beside its % `cell` at `now`: only beside a
/// WORKING agent's number (fresh, stale or old, or a seed's estimate: never
/// an asking agent's frozen one, `⋯`, `?%` or `✓`), and only when its
/// `report` gave one.
pub fn etr(cell: Option<Cell>, report: Option<&Report>, now: f64) -> Option<Etr> {
    match cell? {
        Cell::Fresh(_) | Cell::Stale(_) | Cell::Old(_) | Cell::Estimate(_) => report?.eta.map(|e| Etr::at(e, now)),
        _ => None,
    }
}

/// Reporting can be ENFORCED on this agent (tmux-mcp's progress hooks
/// remind it, then refuse one call): its `@agent_kind` is `claude` (Claude
/// Code's own hooks set it) and its harness ([`crate::model::Harness::of`])
/// is `claude` or `abby` (abby runs Claude Code: its kind is `claude`,
/// `@agent_harness` names it); or it is Codex (kind `codex`, harness
/// `codex`) and `hooked`: `@agent_progress_hooked`, which codex-progress-hook
/// sets only once its hooks have run (Codex runs a hook only after Mack
/// trusts it, so an untrusted tab stays exempt), naming the window's current
/// Codex session ([`crate::tmux::hooked_by`]). Opencode, grok, copilot,
/// agy, an unmarked Codex and anything unknown: not.
pub fn enforced(kind: &str, harness: crate::model::Harness, hooked: bool) -> bool {
    match kind.trim() {
        "claude" => matches!(harness.name(), "claude" | "abby"),
        "codex" => hooked && harness.name() == "codex",
        _ => false,
    }
}

/// A parent's children's mean progress (0..=1) for its span: its TAB
/// children (the windows whose `@agent_child` is `parent`, each once
/// however many sessions it is linked into), each by [`child_progress`].
/// None when it has none.
pub fn kids_progress(parent: &str, all: &[Window]) -> Option<f64> {
    kids_at(parent, all, 0)
}

fn kids_at(parent: &str, all: &[Window], depth: u8) -> Option<f64> {
    let mut seen: Vec<&str> = Vec::new();
    let mut sum = 0.0;
    for w in all.iter().filter(|w| w.child == parent && w.id != parent) {
        if seen.contains(&w.id.as_str()) {
            continue;
        }
        seen.push(&w.id);
        sum += child_at(w, all, depth);
    }
    (!seen.is_empty()).then(|| sum / seen.len() as f64)
}

/// One child's own progress as its parent counts it (0..=1): done (its
/// state `done`, or idle with a finish agent-spawn recorded,
/// `@agent_spawn_result`) 1; else its report's number (its own span filled
/// from ITS children, a few levels deep), capped at [`CAP`]; no report 0.
pub fn child_progress(w: &Window, all: &[Window]) -> f64 {
    child_at(w, all, 0)
}

fn child_at(w: &Window, all: &[Window], depth: u8) -> f64 {
    if w.state == "done" || (w.state == "idle" && !w.spawn_result.is_empty()) {
        return 1.0;
    }
    let Some(r) = w.progress.as_ref() else { return 0.0 };
    let kids = if r.until.is_some() && depth + 1 < DEPTH { kids_at(&w.id, all, depth + 1) } else { None };
    f64::from(r.value(kids).min(CAP)) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::tests::row;

    fn rep(pct: u8, at: i64, ts: i64, until: Option<u8>, label: &str) -> Report {
        Report { pct, at, turn_start: ts, until, label: label.into(), eta: None, seed: false }
    }

    /// The ETR's text at 0, 1, 12, 59, 60, 95 and 600 minutes left, under
    /// a minute, in 5-minute steps from an hour, and over.
    #[test]
    fn the_etr_text() {
        let left = |m: f64| Etr::Left((m * 60.0) as i64).text();
        let got: Vec<String> = [0.0, 1.0, 12.0, 59.0, 60.0, 95.0, 600.0].iter().map(|&m| left(m)).collect();
        assert_eq!(got, ["~1m", "~1m", "~12m", "~59m", "~1h", "~1h35", "~10h"]);
        assert_eq!((left(0.2), left(62.0), left(63.0), left(1440.0)), ("~1m".into(), "~1h".into(), "~1h05".into(), "~24h".into()));
        assert_eq!((Etr::Over(10).text(), Etr::Over(180).text(), Etr::Over(80 * 60).text()), ("+1m".into(), "+3m".into(), "+1h20".into()));
        assert!(Etr::Over(1).over() && !Etr::Left(0).over());
    }

    /// The deadline counts down with the clock, no new report: 12 min left,
    /// then 5 min later 7, at the deadline `~1m`, then over.
    #[test]
    fn the_etr_counts_down_from_its_deadline() {
        let r = rep(80, 1000, 0, None, "").with_eta("1720");
        assert_eq!(r.eta, Some(1720));
        let at = |now: f64| etr(Some(Cell::Fresh(80)), Some(&r), now).map(Etr::text);
        assert_eq!(at(1000.0).as_deref(), Some("~12m"));
        assert_eq!(at(1300.0).as_deref(), Some("~7m"));
        assert_eq!(at(1720.0).as_deref(), Some("~1m"));
        assert_eq!(at(1900.0).as_deref(), Some("+3m"));
        assert!(etr(Some(Cell::Fresh(80)), Some(&r), 1900.0).unwrap().over());
        // Beside a working number only (stale and old too).
        for c in [Cell::Stale(80), Cell::Old(80)] {
            assert!(etr(Some(c), Some(&r), 1000.0).is_some(), "{c:?}");
        }
        for c in [Some(Cell::Frozen(80)), Some(Cell::Unknown), Some(Cell::Starting), Some(Cell::Done), None] {
            assert_eq!(etr(c, Some(&r), 1000.0), None, "{c:?}");
        }
        // No ETR given, junk, or a deadline outside its report's day: none.
        for raw in ["", " ", "soon", "-5", "999", "1720.5", &(1000 + ETA_MAX + 1).to_string()] {
            assert_eq!(rep(80, 1000, 0, None, "").with_eta(raw).eta, None, "{raw:?}");
        }
        assert_eq!(rep(80, 1000, 0, None, "").with_eta(" 1000 ").eta, Some(1000));
        assert_eq!(etr(Some(Cell::Fresh(80)), Some(&rep(80, 1000, 0, None, "")), 1000.0), None);
    }

    /// A SEED's estimate: elapsed ÷ (elapsed + remaining) of its ETR's span,
    /// 1..95; past the deadline 95. A 12-minute seed at 1000.
    #[test]
    fn a_seeds_estimate_is_its_clocks_share() {
        let s = rep(0, 1000, 0, None, "").with_eta("1720").with_seed("1");
        assert!(s.seed);
        let at = |now: f64| estimate(&s, now);
        // 0 of 12 min (1, never 0), 4 of 12, 6 of 12, 11 2/3 of 12 (97: 95),
        // at the deadline and past it 95; a clock before the seed 1.
        assert_eq!([at(1000.0), at(1240.0), at(1360.0), at(1700.0), at(1720.0), at(1900.0), at(900.0)],
            [Some(1), Some(33), Some(50), Some(95), Some(95), Some(95), Some(1)]);
        assert_eq!(at(1003.0), Some(1));
        assert_eq!((at(1360.0 + 7.2), at(1360.0 + 2.0)), (Some(51), Some(50))); // rounded
        // No deadline: no estimate.
        assert_eq!(estimate(&rep(0, 1000, 0, None, "").with_seed("1"), 1200.0), None);
        // The mark: digits other than 0 (a write time, or `1`).
        for raw in ["", "0", "00", "true", "-5", "1.5", "17e8"] {
            assert!(!rep(0, 1000, 0, None, "").with_seed(raw).seed, "{raw:?}");
        }
        for raw in ["1", "11", " 1765230000 "] {
            assert!(rep(0, 1000, 0, None, "").with_seed(raw).seed, "{raw:?}");
        }
    }

    /// A seeded WORKING agent: `~33%` (an estimate), its ETR beside it
    /// counting down; past the deadline `~95%` and the ETR over. Asking with
    /// only a seed: no cell; done `✓`. A seed with no deadline is no report.
    /// Its first real report replaces it: the reported number, fresh.
    #[test]
    fn a_seed_is_an_estimate_until_the_first_report() {
        let s = rep(0, 1000, 0, None, "").with_eta("1720").with_seed("1");
        let c = |st: &str, r: &Report, now: f64| cell(st, Some(r), Some(1000), None, now, true);
        assert_eq!(c("running", &s, 1240.0), Some(Cell::Estimate(33)));
        assert_eq!((Cell::Estimate(33).text(), Cell::Estimate(33).short()), ("~33%".into(), "~33".into()));
        assert_eq!((Cell::Estimate(1).text(), Cell::Estimate(95).text()), (" ~1%".into(), "~95%".into()));
        assert_eq!(Cell::Estimate(33).pct(), Some(33));
        assert_eq!(etr(c("running", &s, 1240.0), Some(&s), 1240.0), Some(Etr::Left(480)));
        assert_eq!(etr(c("running", &s, 1240.0), Some(&s), 1240.0).map(Etr::text).as_deref(), Some("~8m"));
        // Overdue: ~95%, +3m.
        assert_eq!(c("running", &s, 1900.0), Some(Cell::Estimate(95)));
        assert_eq!(etr(c("running", &s, 1900.0), Some(&s), 1900.0), Some(Etr::Over(180)));
        // Never aged like a report (it is no report): an hour on, still the estimate.
        let long = rep(0, 1000, 0, None, "").with_eta(&(1000 + 7200).to_string()).with_seed("1");
        assert_eq!(c("running", &long, 1000.0 + 3600.0), Some(Cell::Estimate(50)));
        // Asking: nothing of the agent's to freeze. Done: ✓. Idle: none.
        assert_eq!(c("needs-input", &s, 1240.0), None);
        assert_eq!(c("done", &s, 1240.0), Some(Cell::Done));
        assert_eq!(c("idle", &s, 1240.0), None);
        // A seed with no deadline: as no report (`⋯`, then `?%`).
        let bare = rep(0, 1000, 0, None, "").with_seed("1");
        assert_eq!(c("running", &bare, 1030.0), Some(Cell::Starting));
        assert_eq!(c("running", &bare, 1200.0), Some(Cell::Unknown));
        // The first report: the same options without the mark, the agent's number.
        let r = rep(20, 1240, 0, None, "wiring").with_eta("1600");
        assert_eq!(c("running", &r, 1250.0), Some(Cell::Fresh(20)));
        assert_eq!(etr(c("running", &r, 1250.0), Some(&r), 1250.0).map(Etr::text).as_deref(), Some("~6m"));
        // An unseeded 0% report is the agent's own 0: ` 0%`, not an estimate.
        let zero = rep(0, 1000, 0, None, "").with_eta("1720");
        assert_eq!(c("running", &zero, 1240.0), Some(Cell::Fresh(0)));
    }

    /// With a goal the deadline may lie before the report, a day either side:
    /// over at once, reported or seeded. Junk is still none.
    #[test]
    fn a_goals_deadline_may_be_past_already() {
        let r = rep(80, 100_000, 0, None, "").with_goal_eta(" 99820 ");
        assert_eq!(r.eta, Some(99_820));
        assert_eq!(etr(Some(Cell::Fresh(80)), Some(&r), 100_000.0), Some(Etr::Over(180)));
        let s = rep(0, 100_000, 0, None, "").with_goal_eta("99820").with_seed("1");
        assert_eq!(cell("running", Some(&s), None, None, 100_000.0, true), Some(Cell::Estimate(95)));
        let eta = |d: i64| rep(80, 100_000, 0, None, "").with_goal_eta(&d.to_string()).eta;
        for d in [100_000 - ETA_MAX, 100_000, 100_000 + ETA_MAX] {
            assert_eq!(eta(d), Some(d));
        }
        for raw in ["", "soon", "-5", "0", "999999999999999999", &(100_000 - ETA_MAX - 1).to_string(), &(100_001 + ETA_MAX).to_string()] {
            assert_eq!(rep(80, 100_000, 0, None, "").with_goal_eta(raw).eta, None, "{raw:?}");
        }
    }

    /// The window row carries the mark; a seeded child counts 0 in its
    /// parent's span, as a child with no report did.
    #[test]
    fn a_seed_rides_the_row_and_counts_nothing_for_a_parent() {
        let set = [("state", "running"), ("progress", "0 1000 900 -"), ("progress_eta", "1720"), ("progress_seed", "1"), ("turn_start", "1000")];
        let w = Window::parse(&row("main", 1, "@2", &set)).unwrap();
        let a = crate::view::Agent::from_window(&w, false, None, 1240.0);
        assert_eq!(a.progress_cell(1240.0), Some(Cell::Estimate(33)));
        assert_eq!(a.etr(1240.0), Some(Etr::Left(480)));
        assert!(a.to_json().to_json().contains(r#""eta":1720,"seed":true"#));
        let p = |id: &str, s: &[(&str, &str)]| Window::parse(&row("main", 1, id, s)).unwrap();
        let mut kid = set.to_vec();
        kid.push(("child", "@1"));
        let all = vec![p("@1", &[("state", "running"), ("progress", "40 1000 0 80 waiting")]), p("@2", &kid)];
        assert_eq!(kids_progress("@1", &all), Some(0.0));
    }

    #[test]
    fn parses_good_reports() {
        assert_eq!(Report::parse("42 1000 900 - running tests"), Some(rep(42, 1000, 900, None, "running tests")));
        assert_eq!(Report::parse("40 1000 900 80 3 kids out"), Some(rep(40, 1000, 900, Some(80), "3 kids out")));
        // No label (with or without its separator), an unset turn (0).
        assert_eq!(Report::parse("0 1000 0 -"), Some(rep(0, 1000, 0, None, "")));
        assert_eq!(Report::parse("7 1000 0 - "), Some(rep(7, 1000, 0, None, "")));
        // A label keeps its inner spaces; control characters are blanked.
        assert_eq!(Report::parse("5 1 0 - a  b\tc").unwrap().label, "a  b c");
        // Over 99 reads 99 (100 is never done); an until under pct is pct.
        assert_eq!(Report::parse("100 1 0 -").unwrap().pct, 99);
        assert_eq!(Report::parse("50 1 0 20 x").unwrap().until, Some(50));
        assert_eq!(Report::parse("50 1 0 120 x").unwrap().until, Some(99));
    }

    #[test]
    fn malformed_is_no_report() {
        for raw in ["", " ", "42", "42 1000", "42 1000 900", "abc 1000 900 -", "-5 1000 900 -", "42 x 900 -",
            "42 1000 y -", "42 1000 900 z", "42 1000 900 -7 x", "4.2 1000 900 -", "42  1000 900 -",
            "99999999999999999999 1 0 -", "42 1000 900 80x"] {
            assert_eq!(Report::parse(raw), None, "{raw:?}");
        }
    }

    /// A report stands whatever turn it was stamped in: a peer's message
    /// restamps `@agent_turn_start` mid-ask, and only the indicator's unset
    /// says a new ask began.
    #[test]
    fn a_report_with_another_turn_stamp_still_shows() {
        let w = |p: &str, ts: &str| Window::parse(&row("main", 1, "@1", &[("state", "running"), ("progress", p), ("turn_start", ts)])).unwrap();
        let cell_of = |w: &Window, now: f64| crate::view::Agent::from_window(w, false, None, now).progress_cell(now);
        // Reported at 1500 in the turn stamped 1000; a peer's message then
        // restamped the window's turn 2000. Still ` 60%`, aged from 1500.
        let x = w("60 1500 1000 - running tests", "2000");
        assert_eq!(x.progress.as_ref().map(|r| (r.pct, r.at, r.turn_start)), Some((60, 1500, 1000)));
        assert_eq!(cell_of(&x, 1600.0), Some(Cell::Fresh(60)));
        assert_eq!(cell_of(&x, 2100.0), Some(Cell::Stale(60)));
        assert_eq!(cell_of(&x, 2500.0), Some(Cell::Old(60)));
        assert_eq!(Cell::Fresh(60).text(), " 60%");
        // Stamped 0, or before the window's turn: still the report.
        assert!(w("42 1000 0 - x", "900").progress.is_some());
        assert!(w("42 850 900 - x", "900").progress.is_some());
        assert!(w("42 1000 900 - x", "").progress.is_some());
        assert!(w("junk", "900").progress.is_none());
    }

    #[test]
    fn a_parents_span_fills_from_its_kids() {
        let r = rep(40, 1, 0, Some(80), "");
        assert_eq!((r.value(None), r.value(Some(0.0)), r.value(Some(0.5)), r.value(Some(1.0))), (40, 40, 60, 80));
        assert_eq!(r.value(Some(0.33)), 53); // 40 + 13.2, rounded down
        assert_eq!((r.value(Some(7.0)), r.value(Some(f64::NAN))), (80, 40));
        // No span: the kids say nothing.
        assert_eq!(rep(40, 1, 0, None, "").value(Some(1.0)), 40);
    }

    const NOW: f64 = 10_000.0;

    #[test]
    fn the_cell_by_state_and_age() {
        let at = |age: i64| rep(42, NOW as i64 - age, 0, None, "");
        let c = |st: &str, r: Option<&Report>, started: Option<i64>| cell(st, r, started, None, NOW, true);
        // Working: by the report's age.
        assert_eq!(c("running", Some(&at(0)), None), Some(Cell::Fresh(42)));
        assert_eq!(c("running", Some(&at(300)), None), Some(Cell::Fresh(42)));
        assert_eq!(c("running", Some(&at(301)), None), Some(Cell::Stale(42)));
        assert_eq!(c("running", Some(&at(900)), None), Some(Cell::Stale(42)));
        assert_eq!(c("running", Some(&at(901)), None), Some(Cell::Old(42)));
        // No report: `⋯` under a minute into the turn, then `?%`.
        assert_eq!(c("running", None, Some(NOW as i64 - 59)), Some(Cell::Starting));
        assert_eq!(c("running", None, Some(NOW as i64 - 60)), Some(Cell::Unknown));
        assert_eq!(c("running", None, None), Some(Cell::Unknown));
        // Asking: frozen however old; with none, no cell.
        assert_eq!(c("needs-input", Some(&at(5000)), None), Some(Cell::Frozen(42)));
        assert_eq!(c("needs-input", None, None), None);
        // Done: ✓, report or not.
        assert_eq!(c("done", None, None), Some(Cell::Done));
        assert_eq!(c("done", Some(&at(0)), None), Some(Cell::Done));
        // Anything else: no cell.
        for st in ["idle", "failed", "paused", ""] {
            assert_eq!(c(st, Some(&at(0)), None), None, "{st}");
        }
        // The cap: never over 95 before done, asking included.
        let high = rep(99, NOW as i64, 0, None, "");
        assert_eq!(c("running", Some(&high), None), Some(Cell::Fresh(95)));
        assert_eq!(c("needs-input", Some(&high), None), Some(Cell::Frozen(95)));
        // A parent's span: shown = 40 + 40 × kids.
        let p = rep(40, NOW as i64, 0, Some(80), "");
        assert_eq!(cell("running", Some(&p), None, Some(0.5), NOW, true), Some(Cell::Fresh(60)));
        assert_eq!(cell("running", Some(&p), None, None, NOW, true), Some(Cell::Fresh(40)));
        // Not enforced (not Claude Code): never `?%`, `⋯` however old; a
        // report shows as anywhere.
        assert_eq!(cell("running", None, Some(NOW as i64 - 5000), None, NOW, false), Some(Cell::Starting));
        assert_eq!(cell("running", None, None, None, NOW, false), Some(Cell::Starting));
        assert_eq!(cell("running", Some(&at(400)), None, None, NOW, false), Some(Cell::Stale(42)));
    }

    #[test]
    fn the_cells_text() {
        use crate::text::wez::dwidth;
        let all = [(Cell::Fresh(42), " 42%", "42"), (Cell::Fresh(5), "  5%", "5"), (Cell::Stale(42), " 42%", "42"),
            (Cell::Old(42), "~42%", "~42"), (Cell::Old(5), " ~5%", "~5"), (Cell::Frozen(95), " 95%", "95"),
            (Cell::Starting, "   ⋯", "⋯"), (Cell::Unknown, "  ?%", "?"), (Cell::Done, "   ✓", "✓")];
        for (c, long, short) in all {
            assert_eq!((c.text().as_str(), c.short().as_str()), (long, short));
            assert_eq!(dwidth(&c.text()), WIDTH, "{c:?}");
        }
    }

    /// `dump --json` carries the report and the turn's start.
    #[test]
    fn the_json_dump_carries_it() {
        let w = Window::parse(&row("main", 1, "@1", &[("state", "running"), ("progress", "40 1000 900 80 kids out"), ("turn_start", "900")])).unwrap();
        let a = crate::view::Agent::from_window(&w, false, None, 1000.0);
        assert_eq!(a.progress_cell(1000.0), Some(Cell::Fresh(40)));
        let j = a.to_json().to_json();
        assert!(j.contains(r#""turn_start":900"#) && j.contains(r#""progress":{"pct":40,"at":1000,"turn_start":900,"until":80,"label":"kids out","eta":null,"seed":false,"kids":null}"#), "{j}");
        let w = Window::parse(&row("main", 1, "@1", &[("state", "running"), ("progress", "40 1000 900 - x"), ("progress_eta", "1720")])).unwrap();
        let a = crate::view::Agent::from_window(&w, false, None, 1000.0);
        assert!(a.to_json().to_json().contains(r#""eta":1720"#));
        assert_eq!(a.etr(1000.0), Some(Etr::Left(720)));
        let none = Window::parse(&row("main", 1, "@1", &[("state", "running")])).unwrap();
        assert!(crate::view::Agent::from_window(&none, false, None, 1000.0).to_json().to_json().contains(r#""progress":null"#));
    }

    /// `?%` only where reporting is enforced: Claude Code (abby too, which
    /// runs it) and a Codex tab marked hooked; every other harness, an
    /// unknown one, an unmarked Codex, a pending space's claude: `⋯`.
    #[test]
    fn only_enforced_harnesses_are_flagged() {
        use crate::model::Harness;
        for hooked in [false, true] {
            assert!(enforced("claude", Harness::of("", "claude"), hooked));
            assert!(enforced(" claude ", Harness::of("abby", "claude"), hooked));
            for (h, k) in [("", "opencode"), ("", "grok"), ("copilot", ""), ("agy", ""), ("", ""), ("", "mystery"),
                ("agy", "claude"), ("codex", "claude"), ("opencode", "codex")] {
                assert!(!enforced(k, Harness::of(h, k), hooked), "{h:?} {k:?} {hooked}");
            }
        }
        assert!(enforced("codex", Harness::of("", "codex"), true));
        assert!(enforced(" codex", Harness::of("codex", "codex"), true));
        assert!(!enforced("codex", Harness::of("", "codex"), false));
        let at = |kind: &str, harness: &str, hooked: &str| {
            let w = Window::parse(&row("main", 1, "@1", &[("state", "running"), ("kind", kind), ("harness", harness),
                ("turn_start", "100"), ("progress_hooked", hooked), ("session_id", "01a2-x")])).unwrap();
            crate::view::Agent::from_window(&w, false, None, 1000.0).progress_cell(1000.0)
        };
        assert_eq!(at("claude", "", ""), Some(Cell::Unknown));
        assert_eq!(at("claude", "abby", ""), Some(Cell::Unknown));
        for (k, h) in [("codex", ""), ("opencode", ""), ("grok", ""), ("", "copilot"), ("", "agy"), ("", "")] {
            assert_eq!(at(k, h, ""), Some(Cell::Starting), "{k:?} {h:?}");
        }
        // A Codex tab whose hooks ran: `?%` past the first minute, as Claude.
        assert_eq!(at("codex", "", "1792418628 01a2-x"), Some(Cell::Unknown));
        // Another session's mark (a dead Codex's) or the old format: exempt.
        assert_eq!(at("codex", "", "1792418628 01a2-old"), Some(Cell::Starting));
        assert_eq!(at("codex", "", "1792418628"), Some(Cell::Starting));
        // The mark on another harness's window changes nothing.
        for (k, h) in [("opencode", ""), ("grok", ""), ("", "copilot"), ("", "agy")] {
            assert_eq!(at(k, h, "1 01a2-x"), Some(Cell::Starting), "{k:?} {h:?}");
        }
    }

    #[test]
    fn kids_progress_is_their_mean() {
        let p = |id: &str, set: &[(&str, &str)]| crate::tmux::Window::parse(&row("main", 1, id, set)).unwrap();
        let all = vec![
            p("@1", &[("state", "running"), ("progress", "40 100 0 80 waiting")]),
            p("@2", &[("state", "running"), ("child", "@1"), ("progress", "50 100 0 - a")]),
            // The same child linked into a second session: counted once.
            crate::tmux::Window::parse(&row("work", 3, "@2", &[("state", "running"), ("child", "@1"), ("progress", "50 100 0 - a")])).unwrap(),
            p("@3", &[("state", "done"), ("child", "@1")]),
            p("@4", &[("state", "running"), ("child", "@1")]),
            p("@5", &[("state", "idle"), ("child", "@1"), ("spawn_result", "read")]),
            p("@6", &[("state", "running")]),
        ];
        // (0.5 + 1 + 0 + 1) / 4.
        assert_eq!(kids_progress("@1", &all), Some(0.625));
        assert_eq!(kids_progress("@6", &all), None);
        // A child's own span fills from ITS children; capped at 95.
        let deep = vec![
            p("@1", &[("state", "running"), ("progress", "0 100 0 90 x")]),
            p("@2", &[("state", "running"), ("child", "@1"), ("progress", "20 100 0 99 y")]),
            p("@3", &[("state", "done"), ("child", "@2")]),
        ];
        assert_eq!(child_progress(&deep[1], &deep), 0.95);
        assert_eq!(kids_progress("@1", &deep), Some(0.95));
    }
}
