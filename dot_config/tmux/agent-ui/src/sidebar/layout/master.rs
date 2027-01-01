//! THE MASTER'S ROW: the one fixed row at the bottom of the sidebar, right
//! above PARKED, for Mack's one permanent master agent ([`ViewModel::master`],
//! `@agent_master`). In both views, always one line, always there:
//!
//! ```text
//!   ◆  master                             idle, or done: nothing to say
//!   ◆  master        › Reading 3 tabs     working: what it does now
//!   ◆  master            waits for you    at a dialog, or failed
//!   ◆  master                             (all dim) not running
//! ▎ ◆  master                         █   he is on it: lifted, bold
//! ```
//!
//! It never calls him (his rule): no tint, no spinner, no blink, no NEEDS
//! YOU. He goes to it: a click ([`Target::Master`]) runs `master.sh show`,
//! which starts it when it is not running. It stands for no agent of the
//! sections ([`Row::covers`] stays empty).

use super::*;

/// Its mark, one cell, in a key-cap's place (it has no letter).
pub(super) const MARK: &str = "◆";
/// Its name, whatever its tab is called.
pub(super) const NAME: &str = "master";

/// The cells kept between the name and what it says.
const GAP: usize = 2;
/// The fewest cells of what it is doing worth showing after the `› `.
const DOING_MIN: usize = 4;

/// What the master's row says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    /// Idle, done, or no agent there: nothing.
    Quiet,
    /// Working: what it does now ([`says`]).
    Works(String),
    /// At a dialog, failed, or an ask he has seen and not answered.
    Waits,
    /// Stopped for a while: `paused`, `limit`.
    Held(&'static str),
}

pub(super) fn state(a: &Agent, now: f64) -> State {
    match a.cat {
        Some(Cat::NeedsInput | Cat::Failed) => State::Waits,
        Some(Cat::Working) => State::Works(match says(a, now) {
            Says::Now(t) | Says::Said(t) => t,
            Says::Prompt(_) | Says::Nothing => "working".into(),
        }),
        Some(c @ Cat::Paused) => State::Held(cat_word(a, c).word),
        _ if a.owed => State::Waits,
        _ => State::Quiet,
    }
}

/// He is on it.
pub(super) fn mine(view: &ViewModel) -> bool {
    view.master.as_ref().is_some_and(|a| a.is_current)
}

/// An agent runs there. (A window without one yet, or any more, is as dim as
/// no window.)
pub(super) fn up(view: &ViewModel) -> bool {
    view.master.as_ref().is_some_and(|a| a.cat.is_some())
}

/// The full layout's row, on the dock's panel.
pub(super) fn row(view: &ViewModel, cx: Cx) -> Row {
    let (mine, up) = (mine(view), up(view));
    let mark = format!(" {MARK} ");
    let left = if mine {
        vec![seg(RAIL, MINE_HUE), bold(mark, "text"), seg(" ", "text"), bold(NAME, "text")]
    } else if up {
        vec![seg(" ", "text"), seg(mark, "sub"), seg(" ", "text"), seg(NAME, "text")]
    } else {
        vec![seg(" ", "text"), seg(mark, dim(true)), seg(" ", "text"), seg(NAME, dim(true))]
    };
    let mut end = vec![seg(" ", "text")];
    if mine && cx.seconds() {
        end.push(seg(MINE, MINE_HUE));
    }
    // (The name stays whole: what it says takes what is left.)
    let room = inner(cx.w).saturating_sub(width(&left) + GAP + width(&end));
    let words = |forms: &[&str]| forms.iter().find(|t| dwidth(t) <= room).map(|t| vec![seg(*t, "sub")]).unwrap_or_default();
    let mut right = match view.master.as_ref().map_or(State::Quiet, |a| state(a, cx.now)) {
        State::Quiet => Vec::new(),
        State::Works(t) if room >= 2 + DOING_MIN => vec![seg("› ", "blue"), seg(clip(&t, room - 2), "sub")],
        State::Works(_) => vec![seg(clip("›", room), "blue")],
        State::Waits => words(&["waits for you", "waits"]),
        State::Held(w) => words(&[w]),
    };
    right.extend(end);
    let bg = Ink::Pal(if mine { MINE_BG } else { PANEL });
    tile_row(cx.w, bg, left, right).click(cx.w, Target::Master)
}
