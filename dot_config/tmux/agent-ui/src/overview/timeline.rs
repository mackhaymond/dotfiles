//! A tile's STATE TIMELINE: the last hour of one agent as a strip of cells
//! on its bottom border, oldest left, read from the agent event log
//! ([`crate::events`]): working a dim block, asking yellow, failed red,
//! done a calm one, idle a dot, nothing known the border itself. A cell
//! shows the loudest state it saw, so a short ask never vanishes between
//! two cells.

use crate::events::Event;
use crate::model::Cat;
use crate::sidebar::layout::{seg, Ink, Seg};

/// How far back the strip reaches (seconds).
pub const SPAN: i64 = 3600;
/// How much of the event log's end is read: an hour of every agent's
/// changes, with room to spare.
pub const LOG_BYTES: u64 = 1 << 20;

/// The `60m` before the strip (it reads as time).
pub const LABEL: crate::sidebar::layout::Hue = "overlay1";

/// The events of `events` (oldest first) by window, each oldest first:
/// bucketed once per read of the log, not once per tile per frame.
pub fn by_window(events: Vec<Event>) -> std::collections::HashMap<String, Vec<Event>> {
    let mut m: std::collections::HashMap<String, Vec<Event>> = std::collections::HashMap::new();
    for e in events {
        m.entry(e.window_id.clone()).or_default().push(e);
    }
    m
}

/// Seconds per cell: the first of these whose strip fits.
const STEPS: [i64; 6] = [120, 180, 240, 300, 360, 600];

/// The cells a strip takes in `room` cells: (cells, seconds per cell), or
/// None when not even the coarsest fits.
pub fn shape(room: usize) -> Option<(usize, i64)> {
    STEPS.iter().map(|&s| ((SPAN / s) as usize, s)).find(|&(n, _)| n <= room)
}

fn loud(c: Option<Cat>) -> u8 {
    match c {
        Some(Cat::Failed) => 6,
        Some(Cat::NeedsInput) => 5,
        Some(Cat::Working) => 4,
        Some(Cat::Done) => 3,
        Some(Cat::Paused) => 2,
        Some(Cat::Idle) => 1,
        None => 0,
    }
}

/// The states of `win` over the last [`SPAN`] at `now`, `n` cells of
/// `per` seconds, oldest first. `events` oldest first (any windows);
/// `cur` and `since` the agent's state now and its stamp, for the time
/// after the log's last word on it (or with no log at all).
pub fn states(events: &[Event], win: &str, cur: Option<Cat>, since: Option<i64>, now: i64, n: usize, per: i64) -> Vec<Option<Cat>> {
    // The changes as (from, state): the first event's prev_state before
    // it, then each event, then the state now from its stamp.
    let mut segs: Vec<(i64, Option<Cat>)> = Vec::new();
    for e in events.iter().filter(|e| e.window_id == win) {
        if segs.is_empty() {
            segs.push((i64::MIN, Cat::of_state(&e.prev_state)));
        }
        segs.push((e.epoch, e.cat()));
    }
    match since {
        Some(s) if segs.last().is_none_or(|&(t, _)| s >= t) => segs.push((s, cur)),
        None if segs.is_empty() => segs.push((i64::MIN, cur)),
        _ => {}
    }
    let start = now - per * n as i64;
    (0..n)
        .map(|i| {
            let (a, b) = (start + per * i as i64, start + per * (i as i64 + 1));
            let mut best = None;
            for (k, &(from, c)) in segs.iter().enumerate() {
                let to = segs.get(k + 1).map_or(i64::MAX, |s| s.0);
                if from < b && to > a && loud(c) > loud(best) {
                    best = c;
                }
            }
            best
        })
        .collect()
}

/// The strip as border segments; `edge`: the border's own ink, for the
/// cells nothing is known of.
pub fn segs(cells: &[Option<Cat>], edge: Ink) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    for c in cells {
        let s = match c {
            Some(Cat::Working) => seg("█", "dimblue"),
            Some(Cat::NeedsInput) => seg("█", "yellow"),
            Some(Cat::Failed) => seg("█", "red"),
            Some(Cat::Done) => seg("█", "dimteal"),
            Some(Cat::Paused) => seg("█", "dimviolet"),
            Some(Cat::Idle) => seg("·", "overlay1"),
            None => seg("─", edge),
        };
        match out.last_mut() {
            Some(l) if l.fg == s.fg => l.text.push_str(&s.text),
            _ => out.push(s),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: i64, st: &str, prev: &str) -> Event {
        Event::parse(&[t.to_string(), "@7".into(), "s".into(), "1".into(), st.into(), prev.into(), "".into(), "t".into(), "".into()].join("\x1f")).unwrap()
    }

    #[test]
    fn an_hour_from_the_log() {
        let now = 100_000;
        // Idle until 50 min ago, working 50..20 min ago, a 1-minute ask at
        // 30 min ago, working again, failed 10 min ago.
        let log = vec![
            ev(now - 3000, "running", "idle"),
            ev(now - 1800, "needs-input", "running"),
            ev(now - 1760, "running", "needs-input"),
            ev(now - 600, "failed", "running"),
        ];
        let s = states(&log, "@7", Some(Cat::Failed), Some(now - 600), now, 30, 120);
        assert_eq!(s.len(), 30);
        assert_eq!(s[0], Some(Cat::Idle));
        assert_eq!(s[10], Some(Cat::Working));
        assert_eq!(s[15], Some(Cat::NeedsInput), "the short ask shows: {s:?}");
        assert_eq!(s[29], Some(Cat::Failed));
        // No log at all: the state now from its stamp, nothing before.
        let s = states(&[], "@7", Some(Cat::Working), Some(now - 900), now, 30, 120);
        assert_eq!(s[0], None);
        assert_eq!(s[29], Some(Cat::Working));
        assert_eq!(shape(30), Some((30, 120)));
        assert_eq!(shape(25), Some((20, 180)));
        assert_eq!(shape(5), None);
    }
}
