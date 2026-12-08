//! THE LANDING STRIP: when each working agent will be done, at a glance.
//!
//! ```text
//! LANDING   now      5m            15m           30m           1h
//!           ┴──●───────●──────┴───────────●──┴─────────────┴──────●
//! ? g          w       q                   m                      x
//! ```
//!
//! An axis from now to an hour out, log-ish ([`frac`]: the first five
//! minutes take about a third of it, the rest compressed; later than an
//! hour lands at the end, `1h+`), each working agent with an ETR as a dot
//! on it and its letter under the dot. Past its deadline: at `now`, in the
//! warning colour. No ETR: its letter in the gutter under `?`.
//!
//! SMOOTHED ([`settle`]): a landing moves at most one cell per step toward
//! where its ETR puts it, a step at most once a [`STEP`], so one noisy
//! report never throws a dot across the strip; it lands exactly once it is
//! within a cell. A landing seen for the first time is put straight there.

/// The axis' end, minutes.
pub const SPAN: f64 = 60.0;
/// The log's knee, minutes: smaller stretches the first minutes wider.
const KNEE: f64 = 2.0;
/// A landing moves one cell at most this often (seconds).
pub const STEP: f64 = 1.0;
/// The ticks: (minutes, label).
pub const TICKS: [(f64, &str); 5] = [(0.0, "now"), (5.0, "5m"), (15.0, "15m"), (30.0, "30m"), (60.0, "1h")];

/// Where `mins` from now sits on the axis, 0..=1.
pub fn frac(mins: f64) -> f64 {
    let m = mins.clamp(0.0, SPAN);
    (1.0 + m / KNEE).ln() / (1.0 + SPAN / KNEE).ln()
}

/// `mins` as per-mille of the axis.
pub fn per_mille(mins: f64) -> u16 {
    (frac(mins) * 1000.0).round() as u16
}

/// Per-mille `pm` as a cell of an axis `n` cells wide.
pub fn cell(pm: u16, n: u16) -> u16 {
    if n == 0 {
        return 0;
    }
    ((u32::from(pm.min(1000)) * u32::from(n - 1) + 500) / 1000) as u16
}

/// A landing as last drawn: its card's key, where (per-mille), since when
/// there.
#[derive(Debug, Clone, PartialEq)]
pub struct Landing {
    pub key: String,
    pub pm: u16,
    pub at: f64,
}

/// Where `key` lands now: its target per-mille `want` on an axis `n` cells
/// wide, from where it was (`prev`), at `now`. Within a cell: exactly
/// there. Further: one cell toward it, if the last move was a [`STEP`] ago,
/// else where it was.
pub fn settle(key: &str, want: u16, n: u16, prev: &[Landing], now: f64) -> Landing {
    let Some(p) = prev.iter().find(|l| l.key == key) else {
        return Landing { key: key.into(), pm: want, at: now };
    };
    let one = if n > 1 { 1000 / i32::from(n - 1) } else { 1000 };
    let d = i32::from(want) - i32::from(p.pm);
    if d.abs() <= one {
        let at = if want == p.pm { p.at } else { now };
        return Landing { key: key.into(), pm: want, at };
    }
    if now - p.at < STEP {
        return p.clone();
    }
    let pm = (i32::from(p.pm) + one * d.signum()).clamp(0, 1000) as u16;
    Landing { key: key.into(), pm, at: now }
}

/// The letters' cells on a row `n` wide: each wants to start at its
/// landing's cell; overlapping ones are pushed right (a cell between
/// letters), then, past the end, packed back from the right. `ws` (want,
/// width) in any order; the result in the same order.
pub fn spread(ws: &[(u16, u16)], n: u16) -> Vec<u16> {
    let mut idx: Vec<usize> = (0..ws.len()).collect();
    idx.sort_by_key(|&i| (ws[i].0, i));
    let mut at = vec![0u16; ws.len()];
    let mut next = 0u16;
    for &i in &idx {
        let x = ws[i].0.max(next);
        at[i] = x;
        next = x + ws[i].1 + 1;
    }
    // From the right: nothing past the end.
    let mut limit = n;
    for &i in idx.iter().rev() {
        let w = ws[i].1;
        if at[i] + w > limit {
            at[i] = limit.saturating_sub(w);
        }
        limit = at[i].saturating_sub(1);
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_axis_is_log_ish() {
        assert_eq!((per_mille(0.0), per_mille(60.0), per_mille(600.0)), (0, 1000, 1000));
        // The first five minutes take about a third; 15 m past the middle.
        assert!((330..400).contains(&per_mille(5.0)), "{}", per_mille(5.0));
        assert!((580..660).contains(&per_mille(15.0)), "{}", per_mille(15.0));
        assert!(per_mille(1.0) > per_mille(0.5) && per_mille(30.0) < per_mille(45.0));
        assert_eq!((cell(0, 100), cell(1000, 100), cell(500, 101)), (0, 99, 50));
    }

    #[test]
    fn a_landing_moves_a_cell_a_step() {
        // 101 cells: a cell is 10 per-mille.
        let prev = vec![Landing { key: "@1".into(), pm: 300, at: 100.0 }];
        // First seen: straight there.
        assert_eq!(settle("@2", 800, 101, &prev, 100.5).pm, 800);
        // Within a cell: exactly there, at once.
        assert_eq!(settle("@1", 309, 101, &prev, 100.1), Landing { key: "@1".into(), pm: 309, at: 100.1 });
        // A noisy report far off: one cell toward it, and not again within STEP.
        let a = settle("@1", 900, 101, &prev, 101.5);
        assert_eq!((a.pm, a.at), (310, 101.5));
        assert_eq!(settle("@1", 900, 101, std::slice::from_ref(&a), 101.9).pm, 310);
        assert_eq!(settle("@1", 900, 101, std::slice::from_ref(&a), 102.6).pm, 320);
        // Back down too; never past the ends.
        assert_eq!(settle("@1", 0, 101, &prev, 102.0).pm, 290);
        assert_eq!(settle("@1", 1000, 2, &[Landing { key: "@1".into(), pm: 0, at: 0.0 }], 5.0).pm, 1000);
        // Unmoved: its time kept (so a later jump is not held back).
        assert_eq!(settle("@1", 300, 101, &prev, 150.0).at, 100.0);
    }

    #[test]
    fn letters_spread_apart() {
        assert_eq!(spread(&[(5, 1), (5, 1), (6, 1)], 40), [5, 7, 9]);
        assert_eq!(spread(&[(10, 2), (0, 1)], 40), [10, 0]);
        // Crowded at the end: packed back from it, still apart.
        assert_eq!(spread(&[(39, 1), (39, 1), (38, 1)], 40), [37, 39, 35]);
        assert_eq!(spread(&[], 10), Vec::<u16>::new());
    }
}
