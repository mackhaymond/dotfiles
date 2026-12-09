//! The usage meters' tracks as IMAGES (the full sidebar only).
//!
//! A meter's bar in text is `━` cells: one cell is about 5% of a window.
//! Here the same bar is a picture exactly as big as its cells, drawn to the
//! pixel: the fill, the pace tick and the stretch between the two (how far
//! ahead of or behind the pace) land well under 1%. It keeps the text bar's
//! look: a thin line in the pace's colour over a `surface1` track, a `text`
//! tick, on the panel's own background (the picture's is transparent).
//!
//! - **Layout.** With [`super::layout::Opts::meter_img`] a meter row leaves
//!   its bar's cells blank and says where they are ([`MeterImg`] on the
//!   row); everything else on the row is the text it always was.
//! - **Picture.** [`png`]: an indexed PNG (5 colours, the first
//!   transparent), stored deflate, no dependency.
//! - **On screen.** [`emit`]: WezTerm's inline image (iTerm2's OSC 1337
//!   `File=`), at the bar's first cell, as wide as the bar and one row
//!   high. The sidebar ([`super::App`]) writes it after a frame, and only
//!   when a picture changed, moved, or the screen was cleared: the blank
//!   cells under it never change, so the text diff leaves it alone.
//! - **Fallback.** No pixel size from the terminal, a width mode other than
//!   full, or `AGENT_UI_METER_IMG=0`: the text bar.

use super::layout::{Frame, Ink};
use super::status::ink_rgb;
use std::io::{self, Write};

/// A meter's bar as a picture: where its cells are on its row, and what it
/// shows (per-mille of the bar, clamped to it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeterImg {
    /// The bar's first cell on its row.
    pub x: u16,
    /// How many cells wide.
    pub cells: u16,
    /// Used, 0..=1000 of the bar; None: unknown.
    pub used: Option<u16>,
    /// Where the pace expects it, 0..=1000; None: no pace.
    pub expected: Option<u16>,
    /// The fill's colour (the window's pace colour).
    pub hue: Ink,
}

/// A percent (unclamped) as per-mille of the bar.
pub fn per_mille(pct: f64) -> u16 {
    (pct.clamp(0.0, 100.0) * 10.0).round() as u16
}

/// Every meter picture of `frame`: (its row, it).
pub fn placements(frame: &Frame) -> Vec<(u16, MeterImg)> {
    frame.rows.iter().enumerate().filter_map(|(y, r)| Some((u16::try_from(y).ok()?, r.meter?))).collect()
}

/// The picture's palette indices.
const BG: u8 = 0;
const TRACK: u8 = 1;
const FILL: u8 = 2;
const ROOM: u8 = 3;
const TICK: u8 = 4;

/// `m` as pixels, `cw` x `ch` a cell: (width, height, one palette index a
/// pixel, row by row). The line is about an eighth of the cell high, in the
/// middle of it:
///
/// - the track end to end;
/// - the fill from the left edge to `used`;
/// - UNDER the pace, the stretch from `used` to the pace in a dim tint of
///   the fill's colour (the room left before the pace is reached);
/// - OVER the pace, the stretch from the pace to `used` twice as high (how
///   far past it);
/// - the tick at the pace, most of the cell high.
pub fn pixels(m: &MeterImg, cw: u16, ch: u16) -> (usize, usize, Vec<u8>) {
    let (w, h) = (usize::from(m.cells) * usize::from(cw), usize::from(ch));
    let mut px = vec![BG; w * h];
    if w == 0 || h == 0 {
        return (w, h, px);
    }
    let at = |v: u16| (usize::from(v.min(1000)) * w + 500) / 1000;
    let line = ((h as f64) * 0.13).round().max(2.0) as usize;
    let band = |t: usize| {
        let t = t.min(h);
        let y0 = (h - t) / 2;
        y0..y0 + t
    };
    let mut span = |x0: usize, x1: usize, t: usize, c: u8| {
        for y in band(t) {
            px[y * w + x0.min(w)..y * w + x1.min(w)].fill(c);
        }
    };
    span(0, w, line, TRACK);
    let pace = m.expected.map(at);
    // Used unknown: the track and the tick only, as the text bar draws it
    // (no fill and no room band, which would read as "0% used").
    if let Some(used) = m.used.map(at) {
        span(0, used, line, FILL);
        match pace {
            Some(p) if used < p => span(used, p, line, ROOM),
            Some(p) if used > p => span(p, used, line * 2 + 1, FILL),
            _ => {}
        }
    }
    if let Some(p) = pace {
        let tw = (usize::from(cw) / 5).max(2);
        let x0 = p.saturating_sub(tw / 2).min(w - tw.min(w));
        span(x0, x0 + tw, h - (h / 6) * 2, TICK);
    }
    (w, h, px)
}

/// `m`'s picture as a PNG ([`pixels`]), its background transparent.
pub fn png(m: &MeterImg, cw: u16, ch: u16) -> Vec<u8> {
    let (w, h, px) = pixels(m, cw, ch);
    let track = ink_rgb(Ink::Pal("surface1"));
    let fill = ink_rgb(m.hue);
    let mix = |a: u8, b: u8| ((u16::from(a) * 45 + u16::from(b) * 55) / 100) as u8;
    let room = (mix(fill.0, track.0), mix(fill.1, track.1), mix(fill.2, track.2));
    let palette = [(0, 0, 0), track, fill, room, ink_rgb(Ink::Pal("text"))];
    encode(w, h, &palette, &px)
}

/// An indexed PNG (colour type 3, 8 bits), palette entry 0 fully
/// transparent, the data in stored (uncompressed) deflate blocks.
pub fn encode(w: usize, h: usize, palette: &[(u8, u8, u8)], px: &[u8]) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, 3, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"PLTE", &palette.iter().flat_map(|c| [c.0, c.1, c.2]).collect::<Vec<u8>>());
    chunk(b"tRNS", &[0]);
    // Each scanline: filter 0, then its pixels.
    let mut raw = Vec::with_capacity((w + 1) * h);
    for row in px.chunks(w.max(1)).take(h) {
        raw.push(0);
        raw.extend(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut blocks = raw.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        z.extend([1, 0, 0, 0xff, 0xff]);
    }
    while let Some(b) = blocks.next() {
        let n = b.len() as u16;
        z.push(u8::from(blocks.peek().is_none()));
        z.extend(n.to_le_bytes());
        z.extend((!n).to_le_bytes());
        z.extend(b);
    }
    z.extend(adler32(&raw).to_be_bytes());
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for x in data {
        a = (a + u32::from(*x)) % 65_521;
        b = (b + a) % 65_521;
    }
    b << 16 | a
}

/// Every picture of `shown` written at its cells (`cw` x `ch` a cell): the
/// cursor saved and put back, each picture as wide as its bar and one row
/// high, not stretched (it is exactly its cells' pixels).
pub fn emit(out: &mut impl Write, shown: &[(u16, MeterImg)], cw: u16, ch: u16) -> io::Result<()> {
    if shown.is_empty() {
        return Ok(());
    }
    out.write_all(b"\x1b7")?;
    for (y, m) in shown {
        let data = crate::wezterm::base64(&png(m, cw, ch));
        write!(out, "\x1b[{};{}H\x1b]1337;File=inline=1;width={};height=1;preserveAspectRatio=0;doNotMoveCursor=1:{}\x07", y + 1, m.x + 1, m.cells, data)?;
    }
    out.write_all(b"\x1b8")?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(used: Option<u16>, expected: Option<u16>) -> MeterImg {
        MeterImg { x: 3, cells: 20, used, expected, hue: Ink::Pal("green") }
    }

    /// The colour of the bar's middle line at pixel column `x`.
    fn mid(m: &MeterImg, x: usize) -> u8 {
        let (w, h, px) = pixels(m, 10, 20);
        px[(h / 2) * w + x]
    }

    #[test]
    fn checksums() {
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn png_is_well_formed() {
        let p = png(&img(Some(600), Some(430)), 10, 20);
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&p[12..16], b"IHDR");
        assert_eq!((&p[16..20], &p[20..24], &p[24..26]), (&200u32.to_be_bytes()[..], &20u32.to_be_bytes()[..], &[8u8, 3][..]));
        assert_eq!(&p[p.len() - 12..], b"\x00\x00\x00\x00IEND\xae\x42\x60\x82");
        // Every chunk's CRC holds, and the stored blocks hold every scanline.
        let (mut i, mut idat) = (8, Vec::new());
        while i < p.len() {
            let n = u32::from_be_bytes(p[i..i + 4].try_into().unwrap()) as usize;
            assert_eq!(crc32(&p[i + 4..i + 8 + n]).to_be_bytes(), p[i + 8 + n..i + 12 + n]);
            if &p[i + 4..i + 8] == b"IDAT" {
                idat = p[i + 8..i + 8 + n].to_vec();
            }
            i += 12 + n;
        }
        let n = u16::from_le_bytes([idat[3], idat[4]]) as usize;
        assert_eq!((idat[2], n), (1, 201 * 20));
        assert_eq!(adler32(&idat[7..7 + n]).to_be_bytes(), idat[7 + n..]);
    }

    /// To the pixel: 200 px wide, so a pixel is half a percent.
    #[test]
    fn fill_and_pace_land_on_their_pixels() {
        // 43.5% used, no pace: 87 px of fill, then track.
        let m = img(Some(435), None);
        assert_eq!((mid(&m, 86), mid(&m, 87)), (FILL, TRACK));
        // Under the pace (60% of 43%... used 43, pace 60): the room between.
        let m = img(Some(430), Some(600));
        assert_eq!((mid(&m, 85), mid(&m, 86), mid(&m, 118), mid(&m, 120), mid(&m, 122)), (FILL, ROOM, ROOM, TICK, TRACK));
        // Over the pace: filled to used, higher past the pace, the tick at it.
        let m = img(Some(600), Some(430));
        let (w, h, px) = pixels(&m, 10, 20);
        let high = |x: usize| (0..h).filter(|y| px[y * w + x] == FILL).count();
        assert_eq!((mid(&m, 86), mid(&m, 119), mid(&m, 120)), (TICK, FILL, TRACK));
        assert!(high(100) > high(40) && high(40) >= 2, "{} {}", high(100), high(40));
        // The ends: nothing out of bounds, the tick kept inside.
        for (u, e) in [(0, 0), (1000, 1000), (0, 1000), (1000, 0)] {
            let (w, h, px) = pixels(&img(Some(u), Some(e)), 10, 20);
            assert_eq!(px.len(), w * h);
            assert!(px.contains(&TICK));
        }
        // Rows above and below the line are the background (transparent).
        assert_eq!(pixels(&img(Some(500), None), 10, 20).2[0], BG);
    }

    /// Used unknown with a known pace: the track and the tick, nothing
    /// filled and no room band (the text bar's own drawing of it).
    #[test]
    fn unknown_used_draws_only_track_and_tick() {
        let m = img(None, Some(600));
        let (_, _, px) = pixels(&m, 10, 20);
        assert!(!px.contains(&FILL) && !px.contains(&ROOM));
        assert_eq!((mid(&m, 0), mid(&m, 60), mid(&m, 120), mid(&m, 199)), (TRACK, TRACK, TICK, TRACK));
        let (_, _, px) = pixels(&img(None, None), 10, 20);
        assert!(px.iter().all(|&c| c == BG || c == TRACK));
    }

    /// The pictures themselves, to look at (`METER_PNG_OUT=/dir cargo test
    /// print_meter_png -- --ignored`): under, over and on the pace.
    #[test]
    #[ignore]
    fn print_meter_png() {
        let dir = std::env::var("METER_PNG_OUT").expect("METER_PNG_OUT");
        for (name, used, pace, hue) in [("under", 430, 600, "green"), ("over", 720, 550, "yellow"), ("far", 950, 400, "red"), ("even", 500, 500, "green")] {
            let m = MeterImg { x: 0, cells: 22, used: Some(used), expected: Some(pace), hue: Ink::Pal(hue) };
            std::fs::write(format!("{dir}/{name}.png"), png(&m, 18, 42)).unwrap();
        }
    }

    #[test]
    fn emit_places_each_picture_at_its_cells() {
        let mut out = Vec::new();
        emit(&mut out, &[(4, img(Some(500), None))], 10, 20).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.starts_with("\x1b7\x1b[5;4H\x1b]1337;File=inline=1;width=20;height=1;preserveAspectRatio=0;doNotMoveCursor=1:iVBORw0KGgo"), "{}", &s[..80]);
        assert!(s.ends_with("\x07\x1b8"));
        let mut none = Vec::new();
        emit(&mut none, &[], 10, 20).unwrap();
        assert!(none.is_empty());
    }
}
