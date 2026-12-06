//! The wall's grid: `n` tiles into a `w` x `h` area, filled EXACTLY (no
//! blank rows or columns between tiles, none left over at the edges). Rows
//! of tiles, row-major in the tiles' order; a shorter last row's tiles are
//! wider; the remainder cells go to the first columns and rows. A row of
//! only old idle tiles is shorter (2:3 against a row with an active one,
//! never under the minimum height).
//!
//! The shape: 1-3 tiles one row; 4 a 2x2; 5-6 3x2; 7-9 3x3; 10-12 4x3;
//! 13-16 4x4 (on a wide screen), never more columns than the width holds at
//! [`MIN_W`] each nor more rows than the height holds at the minimum height
//! ([`MIN_H`], [`MIN_H_NARROW`] in one column). Under [`ONE_COLUMN_UNDER`]
//! columns: one column.

/// A tile's narrowest and shortest (a wide screen).
pub const MIN_W: u16 = 44;
pub const MIN_H: u16 = 10;
/// A tile's shortest in a single column (a narrow window).
pub const MIN_H_NARROW: u16 = 8;
/// Narrower than this: one column of tiles.
pub const ONE_COLUMN_UNDER: u16 = 90;
/// The least a tile can be drawn at all (a border and one row inside).
pub const FLOOR_W: u16 = 12;
pub const FLOOR_H: u16 = 3;

/// One tile's cell rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// The most columns and rows of tiles `w` x `h` holds at the minimum sizes.
pub fn capacity(w: u16, h: u16) -> (u16, u16) {
    let cols = if w < ONE_COLUMN_UNDER { 1 } else { (w / MIN_W).max(1) };
    let minh = if cols == 1 { MIN_H_NARROW } else { MIN_H };
    (cols, (h / minh).max(1))
}

/// How many tiles the area takes at the minimum sizes.
pub fn fits(w: u16, h: u16) -> usize {
    let (c, r) = capacity(w, h);
    usize::from(c) * usize::from(r)
}

/// The most tiles the area takes at all, squeezed to the floor sizes (the
/// needs-you tiles, which never overflow while there is any room).
pub fn most(w: u16, h: u16) -> usize {
    let (c, _) = capacity(w, h);
    usize::from(c.max(w / FLOOR_W).max(1)) * usize::from((h / FLOOR_H).max(1))
}

/// One row of `n` cells across `w` x `h` from (`x0`, `y0`), the remainder
/// cells to the first (the quiet strip).
pub fn row(n: usize, x0: u16, y0: u16, w: u16, h: u16) -> Vec<Cell> {
    if n == 0 {
        return Vec::new();
    }
    let (cw, rem) = (usize::from(w) / n, usize::from(w) % n);
    let mut x = usize::from(x0);
    (0..n)
        .map(|i| {
            let tw = cw + usize::from(i < rem);
            let c = Cell { x: x as u16, y: y0, w: tw as u16, h };
            x += tw;
            c
        })
        .collect()
}

/// The columns `n` tiles want: one row up to 3, else the square's side
/// (4 → 2, 5-9 → 3, 10-16 → 4, …).
fn preferred_cols(n: usize) -> usize {
    if n <= 3 {
        return n.max(1);
    }
    let mut c = 1;
    while c * c < n {
        c += 1;
    }
    c
}

/// Row heights summing to `h`: weighted 2 for a QUIET row (all its tiles
/// old idle) to 3 for an active one, none under `min` (when they all fit
/// it); the cells left over go to the active rows first, top first.
fn heights(quiet: &[bool], h: usize, min: usize) -> Vec<usize> {
    let rows = quiet.len();
    let wt = |q: bool| if q { 2 } else { 3 };
    if quiet.iter().all(|&q| q == quiet[0]) || min * rows > h {
        return (0..rows).map(|r| h / rows + usize::from(r < h % rows)).collect();
    }
    let total: usize = quiet.iter().map(|&q| wt(q)).sum();
    let mut hs: Vec<usize> = quiet.iter().map(|&q| (h * wt(q) / total).max(min)).collect();
    let order: Vec<usize> = (0..rows).filter(|&r| !quiet[r]).chain((0..rows).filter(|&r| quiet[r])).collect();
    let mut i = 0;
    while hs.iter().sum::<usize>() < h {
        hs[order[i % rows]] += 1;
        i += 1;
    }
    while hs.iter().sum::<usize>() > h {
        // (Clamping to `min` overshot: from the tallest active row.)
        let Some(r) = (0..rows).filter(|&r| hs[r] > min).max_by_key(|&r| (hs[r], !quiet[r])) else { break };
        hs[r] -= 1;
    }
    hs
}

/// `n` tiles in `w` x `h` from (`x0`, `y0`): their cells in order (`quiet`:
/// which are old idle, their rows shorter, [`heights`]). More tiles than
/// [`fits`] (needs-you never overflow) squeeze past the minimum sizes down
/// to the floor; past the floor the rest get no cell (the caller never asks
/// for that many).
pub fn cells(quiet: &[bool], x0: u16, y0: u16, w: u16, h: u16) -> Vec<Cell> {
    let n = quiet.len();
    if n == 0 || w == 0 || h == 0 {
        return Vec::new();
    }
    let (maxc, maxr) = capacity(w, h);
    let (mut maxc, mut maxr) = (usize::from(maxc), usize::from(maxr));
    let mut min = usize::from(if maxc == 1 { MIN_H_NARROW } else { MIN_H });
    if n > maxc * maxr {
        // Squeeze: as many columns and rows as the floor allows.
        maxc = maxc.max(usize::from(w / FLOOR_W).max(1)).min(n);
        maxr = usize::from(h / FLOOR_H).max(1);
        min = usize::from(FLOOR_H);
    }
    let n = n.min(maxc * maxr);
    let mut cols = preferred_cols(n).min(maxc).max(1);
    while n.div_ceil(cols) > maxr && cols < maxc {
        cols += 1;
    }
    let rows = n.div_ceil(cols);
    // Spread the tiles over the rows: the first rows get the extra one.
    let (base, extra) = (n / rows, n % rows);
    let ks: Vec<usize> = (0..rows).map(|r| base + usize::from(r < extra)).collect();
    let mut at = 0;
    let row_quiet: Vec<bool> = ks
        .iter()
        .map(|&k| {
            let q = quiet[at..at + k].iter().all(|&q| q);
            at += k;
            q
        })
        .collect();
    let hs = heights(&row_quiet, usize::from(h), min);
    let mut out = Vec::with_capacity(n);
    let mut y = usize::from(y0);
    for r in 0..rows {
        let k = ks[r];
        let th = hs[r];
        let (cw, crem) = (usize::from(w) / k, usize::from(w) % k);
        let mut x = usize::from(x0);
        for c in 0..k {
            let tw = cw + usize::from(c < crem);
            out.push(Cell { x: x as u16, y: y as u16, w: tw as u16, h: th as u16 });
            x += tw;
        }
        y += th;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_on_a_wide_screen() {
        let rows_cols = |n: usize| {
            let cs = cells(&vec![false; n], 0, 0, 197, 56);
            let mut ys: Vec<u16> = cs.iter().map(|c| c.y).collect();
            ys.dedup();
            let cols = cs.iter().filter(|c| c.y == 0).count();
            (cols, ys.len())
        };
        assert_eq!(rows_cols(1), (1, 1));
        assert_eq!(rows_cols(3), (3, 1));
        assert_eq!(rows_cols(4), (2, 2));
        assert_eq!(rows_cols(6), (3, 2));
        assert_eq!(rows_cols(9), (3, 3));
        assert_eq!(rows_cols(12), (4, 3));
        assert_eq!(rows_cols(16), (4, 4));
        // A short last row is wider, still filling the width.
        let cs = cells(&[false; 5], 0, 0, 197, 56);
        assert_eq!(cs.iter().filter(|c| c.y == 0).count(), 3);
        assert_eq!(cs[3].w + cs[4].w, 197);
    }

    #[test]
    fn quiet_rows_are_shorter() {
        // 7 tiles: 3, 2, 2; the last row all old idle.
        let q = [false, false, false, false, true, true, true];
        let cs = cells(&q, 0, 0, 197, 57);
        let (a, b, c) = (cs[0].h, cs[3].h, cs[5].h);
        assert_eq!(a + b + c, 57);
        assert!(c < a && c < b && c >= MIN_H, "{a} {b} {c}");
        // All quiet, or none: even.
        let cs = cells(&[true; 4], 0, 0, 197, 40);
        assert_eq!((cs[0].h, cs[2].h), (20, 20));
        // Too short for the minimum: even, still filling.
        let cs = cells(&[false, false, false, true, true, true], 0, 0, 197, 21);
        assert_eq!(cs[0].h + cs[3].h, 21);
    }

    #[test]
    fn narrow_is_one_column() {
        assert_eq!(capacity(80, 40), (1, 5));
        let cs = cells(&[false; 3], 0, 0, 80, 40);
        assert!(cs.iter().all(|c| c.x == 0 && c.w == 80));
    }
}
