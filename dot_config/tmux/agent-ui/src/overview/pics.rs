//! The Deck's SHAPES as pictures: an optional layer over cells that stand
//! on their own.
//!
//! Every word on the overview is a terminal cell (sharp, selectable, a
//! click target). Only shapes may be pictures, each drawn to the pixel over
//! the cells its glyph fallback fills ([`Pic::fallback`]):
//!
//! - [`Pic::Rule`]: a card's state rule, a few pixels at the left of its
//!   column of cells (`▎`).
//! - [`Pic::Bar`]: a progress bar, a solid fill to the %, the rest hatched,
//!   a tick where an even pace would be by now (`▰▱`).
//! - [`Pic::Axis`]: the landing strip's axis, its ticks and one dot per
//!   landing (`─┴●`).
//!
//! The layout always draws the fallback glyphs ([`super::render::Frame`]'s
//! lines, what `--plain` prints and the tests read) and records where each
//! picture goes ([`Placed`]). With pictures on, the painter blanks those
//! cells to their ground and [`emit`] puts the pictures over them: an
//! indexed PNG (the sidebar meters' encoder, [`crate::sidebar::meter::encode`])
//! in WezTerm's inline image (OSC 1337 `File=`), exactly its cells' size,
//! wrapped in tmux's DCS passthrough when inside tmux (the overview runs in a
//! `display-popup`; tmux 3.8 forwards a popup's passthrough to the client
//! as it does a pane's, with `allow-passthrough` on). Off:
//! `AGENT_UI_OVERVIEW_IMG=0`, or no cell size.
//!
//! WHY THEY FLASH (measured 2026-12-08, tmux 3.8, a private server with its
//! client recorded by `script -F`): tmux keeps no passthrough image, and it
//! rewrites EVERY cell of the popup (and of every pane) on a full client
//! redraw, which a `set-option` of any window or pane option (`@agent_state`,
//! the progress options...), a status format change, `select-pane`,
//! `split-window`, `display-message` or `refresh-client` all cause. WezTerm
//! keeps an image on its cells only until they are written (an image is a
//! cell attribute there; that half not measured live), so each such
//! event wipes every picture; this painter cannot see it and puts back only
//! the pictures its own frame changed. With agents setting options all the
//! time, the pictures blinked out and back. So the painter puts EVERY
//! picture again on each new snapshot and fallback tick (`Screen::repics`
//! in overview.rs): a wipe lasts until then, not until the next change.
//! The sidebar's meters ([`crate::sidebar::meter`]) are not affected: the
//! sidebar is a WezTerm split, not a tmux pane, so tmux never redraws it.

use crate::sidebar::layout::Ink;
use crate::sidebar::meter::encode;
use crate::sidebar::status::ink_rgb;
use std::io::{self, Write};

/// A shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pic {
    /// A card's state rule in its state's colour.
    Rule(Ink),
    /// A progress bar: filled to `done` (per-mille; None: unknown, the
    /// track alone), an even pace's tick at `pace` (per-mille), in `hue`.
    Bar { done: Option<u16>, pace: Option<u16>, hue: Ink },
    /// The landing strip's axis: ticks at per-mille, one dot per landing.
    Axis { ticks: Vec<u16>, marks: Vec<(u16, Ink)> },
}

/// The fallback's glyphs.
pub const RULE_GLYPH: &str = "▎";
pub const FILL_GLYPH: &str = "▰";
pub const ROOM_GLYPH: &str = "▱";
pub const AXIS_GLYPH: &str = "─";
pub const TICK_GLYPH: &str = "┴";
pub const MARK_GLYPH: &str = "●";

/// The bar's unfilled ink (track, room).
pub const TRACK: &str = "surface1";
pub const ROOM: &str = "surface2";

/// A picture at its cells: (x, y) its top-left cell, `w` x `h` cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub pic: Pic,
}

/// A bar's fill in cells of `n` (the glyph fallback's): per-mille, rounded.
pub fn fill_cells(done: Option<u16>, n: usize) -> usize {
    done.map_or(0, |d| (usize::from(d.min(1000)) * n + 500) / 1000)
}

/// An indexed picture: palette entry 0 transparent.
#[derive(Debug, Clone)]
pub struct Raster {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    pub palette: Vec<(u8, u8, u8)>,
}

impl Raster {
    fn new(w: usize, h: usize) -> Raster {
        Raster { w, h, px: vec![0; w * h], palette: vec![(0, 0, 0)] }
    }

    /// `ink`'s palette index (added on first use).
    fn ink(&mut self, ink: Ink) -> u8 {
        let c = ink_rgb(ink);
        match self.palette.iter().skip(1).position(|p| *p == c) {
            Some(i) => (i + 1) as u8,
            None => {
                self.palette.push(c);
                (self.palette.len() - 1) as u8
            }
        }
    }

    /// Fill [x0, x1) x [y0, y1), clipped.
    fn rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, c: u8) {
        for y in y0.min(self.h)..y1.min(self.h) {
            let r = y * self.w;
            self.px[r + x0.min(self.w)..r + x1.min(self.w)].fill(c);
        }
    }

    /// A disc of radius `r` at (cx, cy).
    fn disc(&mut self, cx: usize, cy: usize, r: usize, c: u8) {
        let r2 = (r * r) as isize + r as isize / 2;
        for y in cy.saturating_sub(r)..(cy + r + 1).min(self.h) {
            for x in cx.saturating_sub(r)..(cx + r + 1).min(self.w) {
                let (dx, dy) = (x as isize - cx as isize, y as isize - cy as isize);
                if dx * dx + dy * dy <= r2 {
                    self.px[y * self.w + x] = c;
                }
            }
        }
    }

    /// The colour at (x, y).
    pub fn at(&self, x: usize, y: usize) -> Option<(u8, u8, u8)> {
        let i = *self.px.get(y * self.w + x)?;
        (i > 0).then(|| self.palette[usize::from(i)])
    }
}

/// `p` drawn `w` x `h` cells of `cw` x `ch` pixels.
pub fn raster(p: &Pic, w: u16, h: u16, cw: u16, ch: u16) -> Raster {
    let (cw, ch) = (usize::from(cw), usize::from(ch));
    let mut r = Raster::new(usize::from(w) * cw, usize::from(h) * ch);
    if r.w == 0 || r.h == 0 {
        return r;
    }
    let at = |v: u16, w: usize| (usize::from(v.min(1000)) * w + 500) / 1000;
    match p {
        Pic::Rule(ink) => {
            // About a quarter of a cell, as `▎`, but to the pixel.
            let t = ((cw as f64) * 0.28).round().max(2.0) as usize;
            let c = r.ink(*ink);
            r.rect(0, 0, t, r.h, c);
        }
        Pic::Bar { done, pace, hue } => {
            // A band a third of the cell high, in the middle of it.
            let b = ((ch as f64) * 0.32).round().max(3.0) as usize;
            let (y0, y1) = ((r.h - b.min(r.h)) / 2, (r.h - b.min(r.h)) / 2 + b);
            let (track, room, fill) = (r.ink(Ink::Pal(TRACK)), r.ink(Ink::Pal(ROOM)), r.ink(*hue));
            let x = done.map_or(0, |d| at(d, r.w));
            r.rect(0, y0, x, y1, fill);
            // The rest hatched: diagonal stripes of `room` over the track.
            let gap = (b / 2).max(3);
            for y in y0..y1 {
                for xx in x..r.w {
                    let c = if (xx + y) % (gap * 2) < gap / 2 + 1 { room } else { track };
                    r.px[y * r.w + xx] = c;
                }
            }
            // A pixel column of ground between fill and rest, so the edge
            // reads crisp.
            if x > 0 && x < r.w {
                r.rect(x, y0, x + 1, y1, 0);
            }
            if let Some(p) = pace {
                let tick = r.ink(Ink::Pal("text"));
                let tw = (cw / 6).max(2);
                let px = at(*p, r.w).saturating_sub(tw / 2).min(r.w - tw.min(r.w));
                r.rect(px, (r.h / 6).min(y0), px + tw, r.h - (r.h / 6).min(r.h - y1), tick);
            }
        }
        Pic::Axis { ticks, marks } => {
            let t = ((ch as f64) * 0.06).round().max(2.0) as usize;
            let mid = r.h / 2;
            let line = r.ink(Ink::Pal(ROOM));
            r.rect(0, mid - t / 2, r.w, mid - t / 2 + t, line);
            let tick = r.ink(Ink::Pal("overlay1"));
            let tw = (cw / 7).max(2);
            for v in ticks {
                let x = at(*v, r.w).min(r.w - tw);
                r.rect(x, mid.saturating_sub(ch / 4), x + tw, mid + t, tick);
            }
            let rad = ((cw.min(ch) as f64) * 0.32).round().max(2.0) as usize;
            for (v, ink) in marks {
                let c = r.ink(*ink);
                let x = at(*v, r.w).clamp(rad, r.w.saturating_sub(rad + 1).max(rad));
                r.disc(x, mid, rad, c);
            }
        }
    }
    r
}

/// `p`'s PNG at `cw` x `ch` a cell.
pub fn png(p: &Placed, cw: u16, ch: u16) -> Vec<u8> {
    let r = raster(&p.pic, p.w, p.h, cw, ch);
    encode(r.w, r.h, &r.palette, &r.px)
}

/// `seq` as tmux's passthrough carries it: `ESC P tmux;`, every ESC
/// doubled, `ESC \`.
pub fn passthrough(seq: &[u8]) -> Vec<u8> {
    let mut out = b"\x1bPtmux;".to_vec();
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend(b"\x1b\\");
    out
}

/// Where the pictures go: a cell's pixels, the screen's offset on the
/// terminal (a popup's top-left, (0, 0) full screen), and whether tmux's
/// passthrough carries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surface {
    pub cw: u16,
    pub ch: u16,
    pub off: (u16, u16),
    pub tmux: bool,
}

/// Every picture of `shown` at its cells on `s`: each its own sequence
/// (cursor saved, moved, the picture not moving it, the cursor put back),
/// as wide and high as its cells, not stretched.
pub fn emit(out: &mut impl Write, shown: &[Placed], s: Surface) -> io::Result<()> {
    for p in shown {
        let data = crate::wezterm::base64(&png(p, s.cw, s.ch));
        let seq = format!(
            "\x1b7\x1b[{};{}H\x1b]1337;File=inline=1;width={};height={};preserveAspectRatio=0;doNotMoveCursor=1:{}\x07\x1b8",
            p.y + s.off.1 + 1,
            p.x + s.off.0 + 1,
            p.w,
            p.h,
            data
        );
        if s.tmux {
            out.write_all(&passthrough(seq.as_bytes()))?;
        } else {
            out.write_all(seq.as_bytes())?;
        }
    }
    out.flush()
}

/// Pictures on unless `AGENT_UI_OVERVIEW_IMG=0`.
pub fn wanted() -> bool {
    std::env::var_os("AGENT_UI_OVERVIEW_IMG").is_none_or(|v| v != "0")
}

/// A cell's pixels from the terminal's window size (TIOCGWINSZ); None when
/// it does not say (a tmux popup's pty may not: then ask tmux,
/// `#{client_cell_width}`).
pub fn cell_px() -> Option<(u16, u16)> {
    let s = crossterm::terminal::window_size().ok()?;
    if s.columns == 0 || s.rows == 0 {
        return None;
    }
    let (w, h) = (s.width / s.columns, s.height / s.rows);
    (w >= 4 && h >= 8).then_some((w, h))
}

/// `tmux display -p` of the client's cell pixels and size: (cw, ch, cols,
/// rows), parsed from `"14 32 197 62"`.
pub fn parse_client(s: &str) -> Option<(u16, u16, u16, u16)> {
    let v: Vec<u16> = s.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
    match v[..] {
        [cw, ch, c, r] if cw >= 4 && ch >= 8 => Some((cw, ch, c, r)),
        _ => None,
    }
}

/// A `w` x `h` popup's top-left on a `cols` x `rows` client, centred (tmux's
/// default): (0, 0) when it fills the client.
pub fn popup_off(cols: u16, rows: u16, w: u16, h: u16) -> (u16, u16) {
    (cols.saturating_sub(w) / 2, rows.saturating_sub(h) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(pic: Pic, w: u16, h: u16) -> Placed {
        Placed { x: 3, y: 4, w, h, pic }
    }

    #[test]
    fn a_rule_is_a_few_pixels_at_the_left() {
        let r = raster(&Pic::Rule(Ink::Pal("blue")), 1, 3, 14, 32);
        assert_eq!((r.w, r.h), (14, 96));
        let blue = ink_rgb(Ink::Pal("blue"));
        assert_eq!((r.at(0, 0), r.at(3, 95), r.at(4, 50), r.at(13, 0)), (Some(blue), Some(blue), None, None));
    }

    #[test]
    fn a_bar_fills_to_its_pixel_hatches_the_rest_and_ticks_the_pace() {
        // 20 cells of 10 px: a pixel is half a percent.
        let p = Pic::Bar { done: Some(435), pace: Some(700), hue: Ink::Pal("blue") };
        let r = raster(&p, 20, 1, 10, 20);
        let mid = 10;
        let blue = ink_rgb(Ink::Pal("blue"));
        assert_eq!((r.at(86, mid), r.at(87, mid)), (Some(blue), None), "the fill ends at 87 px, a ground pixel after it");
        let rest: std::collections::BTreeSet<_> = (88..130).filter_map(|x| r.at(x, mid)).collect();
        assert_eq!(rest, [ink_rgb(Ink::Pal(TRACK)), ink_rgb(Ink::Pal(ROOM))].into_iter().collect(), "hatched: two inks");
        let text = ink_rgb(Ink::Pal("text"));
        assert_eq!((r.at(140, mid), r.at(140, 4)), (Some(text), Some(text)), "the pace tick, taller than the band");
        // Above and below the band: transparent (the card's ground shows).
        assert_eq!(r.at(20, 0), None);
        // Unknown: no fill.
        let r = raster(&Pic::Bar { done: None, pace: None, hue: Ink::Pal("blue") }, 20, 1, 10, 20);
        assert!(!r.palette.contains(&blue) || (0..200).all(|x| r.at(x, mid) != Some(blue)));
    }

    #[test]
    fn the_axis_dots_land_on_their_pixel() {
        let p = Pic::Axis { ticks: vec![0, 500, 1000], marks: vec![(250, Ink::Pal("green"))] };
        let r = raster(&p, 40, 1, 10, 20);
        let green = ink_rgb(Ink::Pal("green"));
        assert_eq!(r.at(100, 10), Some(green), "the dot's centre at 25%");
        assert_ne!(r.at(110, 10), Some(green));
        assert_eq!(r.at(200, 6), Some(ink_rgb(Ink::Pal("overlay1"))), "the tick at 50%");
        // The ends stay inside.
        let r = raster(&Pic::Axis { ticks: vec![1000], marks: vec![(0, Ink::Pal("red")), (1000, Ink::Pal("red"))] }, 5, 1, 10, 20);
        assert_eq!(r.px.len(), r.w * r.h);
    }

    #[test]
    fn png_sizes_are_the_cells() {
        let p = png(&placed(Pic::Bar { done: Some(500), pace: None, hue: Ink::Pal("blue") }, 12, 1), 14, 32);
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((&p[16..20], &p[20..24]), (&168u32.to_be_bytes()[..], &32u32.to_be_bytes()[..]));
    }

    #[test]
    fn emit_places_at_the_cells_plus_the_offset() {
        let s = Surface { cw: 10, ch: 20, off: (0, 0), tmux: false };
        let mut out = Vec::new();
        emit(&mut out, &[placed(Pic::Rule(Ink::Pal("blue")), 1, 4)], s).unwrap();
        let t = String::from_utf8_lossy(&out);
        assert!(t.starts_with("\x1b7\x1b[5;4H\x1b]1337;File=inline=1;width=1;height=4;preserveAspectRatio=0;doNotMoveCursor=1:iVBORw0KGgo"), "{}", &t[..90]);
        assert!(t.ends_with("\x07\x1b8"));
        // Inside tmux: wrapped, every ESC doubled; a popup's offset added.
        let mut out = Vec::new();
        emit(&mut out, &[placed(Pic::Rule(Ink::Pal("blue")), 1, 4)], Surface { off: (2, 1), tmux: true, ..s }).unwrap();
        let t = String::from_utf8_lossy(&out);
        assert!(t.starts_with("\x1bPtmux;\x1b\x1b7\x1b\x1b[6;6H\x1b\x1b]1337;File="), "{}", &t[..40]);
        assert!(t.ends_with("\x07\x1b\x1b8\x1b\\"));
        assert_eq!(t.matches("\x1bPtmux;").count(), 1);
    }

    #[test]
    fn the_client_and_the_offset() {
        assert_eq!(parse_client("14 32 197 62\n"), Some((14, 32, 197, 62)));
        assert_eq!(parse_client("0 0 197 62"), None);
        assert_eq!(parse_client(""), None);
        assert_eq!((popup_off(197, 62, 197, 62), popup_off(200, 60, 100, 40)), ((0, 0), (50, 10)));
    }

    #[test]
    fn fill_cells_rounds() {
        assert_eq!((fill_cells(Some(435), 10), fill_cells(Some(1000), 7), fill_cells(None, 9), fill_cells(Some(49), 10)), (4, 7, 0, 0));
    }

    /// The pictures themselves, to look at: `OVERVIEW_PNG_OUT=/dir cargo
    /// test print_overview_png -- --ignored` (a 14 x 32 px cell, Mack's).
    #[test]
    #[ignore]
    fn print_overview_png() {
        let dir = std::env::var("OVERVIEW_PNG_OUT").expect("OVERVIEW_PNG_OUT");
        let shapes: Vec<(&str, Placed)> = vec![
            ("rule-working", placed(Pic::Rule(Ink::Pal("blue")), 1, 5)),
            ("rule-needs", placed(Pic::Rule(Ink::Pal("yellow")), 1, 5)),
            ("bar-behind", placed(Pic::Bar { done: Some(340), pace: Some(620), hue: Ink::Pal("blue") }, 44, 1)),
            ("bar-ahead", placed(Pic::Bar { done: Some(800), pace: Some(450), hue: Ink::Pal("blue") }, 44, 1)),
            ("bar-unknown", placed(Pic::Bar { done: None, pace: None, hue: Ink::Pal("blue") }, 44, 1)),
            ("kid-bar", placed(Pic::Bar { done: Some(400), pace: None, hue: Ink::Pal("blue") }, 8, 1)),
            ("axis", placed(Pic::Axis { ticks: vec![0, 365, 623, 807, 1000], marks: vec![(120, Ink::Pal("blue")), (400, Ink::Pal("blue")), (900, Ink::Pal("peach"))] }, 120, 1)),
        ];
        for (name, p) in shapes {
            std::fs::write(format!("{dir}/{name}.png"), png(&p, 14, 32)).unwrap();
        }
    }
}
