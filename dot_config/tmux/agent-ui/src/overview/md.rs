//! Text into a tile: word wrap by DISPLAY width (WezTerm cells: CJK and
//! emoji are two, a word wider than the line breaks between clusters), and
//! the light markdown a reply is written in:
//! - code fences and blank lines kept (fenced lines and tables clipped,
//!   never wrapped);
//! - `#` headings and `**bold**` drawn bold without their markers;
//! - `` `code` `` spans in the code colour without their backticks;
//! - `[text](url)` drawn as its text in the link colour; a bare URL longer
//!   than [`URL_MAX`] cells shortened to `host/…/last-segment`;
//! - `> ` quotes dim behind a bar;
//! - bullets as written, their continuation lines hung under the text.
//!
//! Each line says whether it CONTINUES a wrapped paragraph or bullet (a
//! tile cut at the top would rather not start on one).

use crate::sidebar::layout::{bold, clip_segs, seg, Hue, Seg};
use crate::text::wez::{clip, clusters, dwidth};

/// A reply's body text.
pub const TEXT: Hue = "text";
/// Code (fenced lines, inline spans) and a fence's own line.
pub const CODE: Hue = "teal";
pub const FENCE: Hue = "overlay1";
/// A link's text, a shortened URL.
pub const LINK: Hue = "blue";
/// A quote's text and its bar.
pub const QUOTE: Hue = "overlay2";
const BAR: Hue = "overlay1";
/// A bare URL wider than this is shortened.
pub const URL_MAX: usize = 40;

/// How a piece of a word is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Plain,
    Bold,
    Code,
    Link,
}

type Piece = (String, Style);
/// One word: its pieces (`**bold**,` is a bold piece and a plain one).
type Word = Vec<Piece>;

/// One line of a tile's text: its segments and whether it continues the
/// line above (a wrapped paragraph's or bullet's second line on).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub segs: Vec<Seg>,
    pub cont: bool,
}

fn wwidth(w: &Word) -> usize {
    w.iter().map(|(s, _)| dwidth(s)).sum()
}

/// `words` greedily into lines of `width` cells, the first line `first`
/// wide (a prefix stands before it), the rest after `hang` cells of
/// indent. A word wider than its line is broken between clusters.
fn pack(words: Vec<Word>, width: usize, first: usize, hang: usize) -> Vec<Vec<Word>> {
    let mut out: Vec<Vec<Word>> = Vec::new();
    let mut line: Vec<Word> = Vec::new();
    let mut used = 0;
    let room = |out: &Vec<Vec<Word>>| if out.is_empty() { first } else { width.saturating_sub(hang) }.max(1);
    for w in words {
        let ww = wwidth(&w);
        let gap = usize::from(!line.is_empty());
        if used + gap + ww <= room(&out) {
            used += gap + ww;
            line.push(w);
            continue;
        }
        if !line.is_empty() {
            out.push(std::mem::take(&mut line));
        }
        if ww <= room(&out) {
            used = ww;
            line.push(w);
            continue;
        }
        // Wider than a whole line: cut it between clusters.
        let mut piece: Word = Vec::new();
        let mut pw = 0;
        for (text, st) in w {
            for (c, cw) in clusters(&text) {
                if pw + cw > room(&out) && pw > 0 {
                    out.push(vec![std::mem::take(&mut piece)]);
                    pw = 0;
                }
                match piece.last_mut() {
                    Some((t, s)) if *s == st => t.push_str(&c),
                    _ => piece.push((c, st)),
                }
                pw += cw;
            }
        }
        used = pw;
        line.push(piece);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// `url` as `host/…/last-segment` (`host/last`, `host`), the scheme,
/// `www.`, the query and the fragment dropped.
pub fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let segs: Vec<&str> = parts.collect();
    let out = match segs.as_slice() {
        [] => host.to_string(),
        [one] => format!("{host}/{}", clip(one, 24)),
        [.., last] => format!("{host}/…/{}", clip(last, 24)),
    };
    clip(&out, URL_MAX)
}

/// A line's inline markdown as styled pieces: `**bold**`, `` `code` ``,
/// `[text](url)`; markers dropped.
fn pieces(s: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let push = |out: &mut Vec<Piece>, t: &str, st: Style| match out.last_mut() {
        Some((p, s)) if *s == st => p.push_str(t),
        _ => out.push((t.to_string(), st)),
    };
    let mut bold_on = false;
    let mut i = 0;
    while i < s.len() {
        let r = &s[i..];
        if r.starts_with("**") {
            bold_on = !bold_on;
            i += 2;
            continue;
        }
        if let Some(body) = r.strip_prefix('`') {
            if let Some(end) = body.find('`') {
                push(&mut out, &body[..end], Style::Code);
                i += end + 2;
                continue;
            }
        }
        if let Some(body) = r.strip_prefix('[') {
            if let Some(close) = body.find("](") {
                let after = &body[close + 2..];
                if let Some(paren) = after.find(')') {
                    if !body[..close].contains('[') && !after[..paren].contains(char::is_whitespace) {
                        let text = &body[..close];
                        push(&mut out, if text.is_empty() { &after[..paren] } else { text }, Style::Link);
                        i += 1 + close + 2 + paren + 1;
                        continue;
                    }
                }
            }
        }
        let c = r.chars().next().unwrap_or(' ');
        push(&mut out, &r[..c.len_utf8()], if bold_on { Style::Bold } else { Style::Plain });
        i += c.len_utf8();
    }
    out
}

/// Pieces into words at the whitespace (a word may hold several styles);
/// a bare long URL shortened.
fn words_of(ps: Vec<Piece>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut cur: Word = Vec::new();
    for (text, st) in ps {
        let mut buf = String::new();
        for c in text.chars() {
            if c.is_whitespace() {
                if !buf.is_empty() {
                    cur.push((std::mem::take(&mut buf), st));
                }
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            } else {
                buf.push(c);
            }
        }
        if !buf.is_empty() {
            cur.push((buf, st));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    for w in &mut out {
        if let [(t, Style::Plain)] = w.as_mut_slice() {
            let core = t.trim_start_matches('<').trim_end_matches(['>', '.', ',', ')', ';', ':']);
            if (core.starts_with("https://") || core.starts_with("http://")) && dwidth(core) > URL_MAX {
                *w = vec![(short_url(core), Style::Link)];
            }
        }
    }
    out
}

fn words(s: &str, all_bold: bool) -> Vec<Word> {
    let mut ws = words_of(pieces(s));
    if all_bold {
        for w in &mut ws {
            for p in w.iter_mut().filter(|p| p.1 == Style::Plain) {
                p.1 = Style::Bold;
            }
        }
    }
    ws
}

fn to_segs(ws: Vec<Word>, hue: Hue) -> Vec<Seg> {
    let mut v = Vec::new();
    for (i, w) in ws.into_iter().enumerate() {
        if i > 0 {
            v.push(seg(" ", hue));
        }
        for (t, st) in w {
            v.push(match st {
                Style::Plain => seg(t, hue),
                Style::Bold => bold(t, hue),
                Style::Code => seg(t, CODE),
                Style::Link => seg(t, LINK),
            });
        }
    }
    v
}

/// Plain text (no markdown) wrapped into at most `max` lines of `width`
/// (the first `first` wide), the last ending `…` when text was left over;
/// in `hue`.
pub fn wrap_plain(s: &str, width: usize, first: usize, max: usize, hue: Hue) -> Vec<Vec<Seg>> {
    if max == 0 || width == 0 {
        return Vec::new();
    }
    let ws: Vec<Word> = crate::text::sanitize(s).split_whitespace().map(|w| vec![(w.to_string(), Style::Plain)]).collect();
    let mut lines = pack(ws, width, first, 0);
    if lines.len() > max {
        lines.truncate(max);
        let room = if max == 1 { first } else { width };
        let last = lines.pop().unwrap_or_default();
        let text: Vec<String> = last.into_iter().map(|w| w.into_iter().map(|p| p.0).collect::<String>()).collect();
        lines.push(vec![vec![(clip(&format!("{} …", text.join(" ")), room), Style::Plain)]]);
    }
    lines.into_iter().map(|l| to_segs(l, hue)).collect()
}

/// A bullet's marker (`- `, `* `, `+ `, `12. `) after the line's indent:
/// its width with the indent, or None.
fn bullet(s: &str) -> Option<usize> {
    let indent = s.len() - s.trim_start().len();
    let t = s.trim_start();
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return Some(indent + 2);
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return Some(indent + digits + 2);
    }
    None
}

/// `lead` (first line) / `hang` (the rest) before each of `lines`.
fn hung(out: &mut Vec<Row>, lines: Vec<Vec<Word>>, lead: Vec<Seg>, hang: Vec<Seg>, hue: Hue) {
    for (i, l) in lines.into_iter().enumerate() {
        let mut v = if i == 0 { lead.clone() } else { hang.clone() };
        v.extend(to_segs(l, hue));
        v.retain(|s| !s.text.is_empty());
        out.push(Row { segs: v, cont: i > 0 });
    }
}

/// A reply as tile lines `width` wide (each at most `width` cells), every
/// line of it (the caller keeps the last ones: bottom-aligned).
pub fn reply(text: &str, width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut out: Vec<Row> = Vec::new();
    let mut fence = false;
    let mut blank = true; // (no blank line first, none doubled)
    let one = |segs: Vec<Seg>| Row { segs, cont: false };
    for raw in text.lines() {
        // (No control character reaches the terminal: an escape in a reply
        // is a space.)
        let line = crate::text::sanitize(&raw.trim_end().replace('\t', "    "));
        let t = line.trim_start();
        if t.starts_with("```") {
            fence = !fence;
            out.push(one(vec![seg(clip(&line, width), FENCE)]));
            blank = false;
            continue;
        }
        if fence {
            out.push(one(vec![seg(clip(&line, width), CODE)]));
            blank = false;
            continue;
        }
        if t.is_empty() {
            if !blank {
                out.push(Row::default());
            }
            blank = true;
            continue;
        }
        blank = false;
        if t.starts_with('|') {
            // A table row: clipped, never wrapped.
            out.push(one(clip_segs(to_segs(words(&line, false), TEXT), width)));
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            let q = q.trim_start_matches('>').trim_start();
            let bar = vec![seg("▎ ", BAR)];
            hung(&mut out, pack(words(q, false), width, width.saturating_sub(2), 2), bar.clone(), bar, QUOTE);
            continue;
        }
        let hashes = t.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            hung(&mut out, pack(words(&t[hashes..], true), width, width, 0), Vec::new(), Vec::new(), TEXT);
            continue;
        }
        match bullet(&line) {
            Some(m) if m < width => {
                let lead = vec![seg(line[..m].to_string(), TEXT)];
                let hang = vec![seg(" ".repeat(m), TEXT)];
                hung(&mut out, pack(words(&line[m..], false), width, width - m, m), lead, hang, TEXT);
            }
            _ => {
                let indent = (line.len() - t.len()).min(width / 2);
                let pad = vec![seg(" ".repeat(indent), TEXT)];
                hung(&mut out, pack(words(t, false), width, width - indent, indent), pad.clone(), pad, TEXT);
            }
        }
    }
    while out.last().is_some_and(|r| r.segs.is_empty()) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::layout::{width, Ink};

    fn plain(l: &[Seg]) -> String {
        l.iter().map(|s| s.text.as_str()).collect()
    }

    fn texts(ls: &[Row]) -> Vec<String> {
        ls.iter().map(|l| plain(&l.segs)).collect()
    }

    #[test]
    fn wraps_by_display_width() {
        // Two-cell glyphs: 10 of them are 20 cells, a 12-wide line holds 6.
        let ls = reply("日本語の文章はスペースが無い", 12);
        assert!(ls.iter().all(|l| width(&l.segs) <= 12), "{:?}", texts(&ls));
        assert_eq!(ls.len(), 3);
        let ls = reply("a 🎉🎉🎉 party with emoji 🎉 everywhere", 10);
        assert!(ls.iter().all(|l| width(&l.segs) <= 10));
    }

    #[test]
    fn markdown_light() {
        let md = "# Heading\n\nSome **bold** words here.\n\n\n- a bullet that wraps over two lines\n```\nlet x = a_very_long_line_of_code_that_is_clipped();\n```\n| a | b | c | d | e | f |";
        let ls = reply(md, 20);
        let txt = texts(&ls);
        assert_eq!(txt[0], "Heading");
        assert!(ls[0].segs.iter().all(|s| s.bold));
        assert_eq!(txt[1], "", "a blank line kept");
        assert!(txt[2].starts_with("Some bold"), "{txt:?}");
        assert!(ls[2].segs.iter().any(|s| s.bold && s.text == "bold"));
        assert_eq!(txt.iter().filter(|t| t.is_empty()).count(), 2, "blank runs collapse: {txt:?}");
        let b = txt.iter().position(|t| t.starts_with("- a bullet")).unwrap();
        assert!(txt[b + 1].starts_with("  ") && ls[b + 1].cont && !ls[b].cont, "hung: {txt:?}");
        assert!(txt.iter().any(|t| t.starts_with("let x = a_very_long") && t.ends_with('…')), "{txt:?}");
        assert!(ls.iter().all(|l| width(&l.segs) <= 20));
    }

    #[test]
    fn links_code_and_quotes() {
        let md = "See [the listing](https://thevendry.com/venue/275701/topgolf-el-segundo) and `cargo test`, then https://press.topgolf.com/2026-06-29-TOPGOLF-SWINGS-INTO-SUMMER?x=1 now.\n> quoted **line**";
        let ls = reply(md, 200);
        let txt = texts(&ls);
        assert_eq!(txt[0], "See the listing and cargo test, then press.topgolf.com/2026-06-29-TOPGOLF-SWINGS-INTO-SUMMER now.".replace("press.topgolf.com/2026-06-29-TOPGOLF-SWINGS-INTO-SUMMER", &short_url("https://press.topgolf.com/2026-06-29-TOPGOLF-SWINGS-INTO-SUMMER")), "{txt:?}");
        let link = ls[0].segs.iter().find(|s| s.text == "listing").unwrap();
        assert_eq!(link.fg, Ink::Pal(LINK));
        assert!(ls[0].segs.iter().any(|s| s.text == "cargo" && s.fg == Ink::Pal(CODE)));
        assert_eq!(txt[1], "▎ quoted line");
        assert!(ls[1].segs.iter().any(|s| s.text == "quoted" && s.fg == Ink::Pal(QUOTE)));
        assert_eq!(short_url("https://www.example.com/a/b/last-bit?q=1"), "example.com/…/last-bit");
        assert_eq!(short_url("https://example.com/one"), "example.com/one");
        // A short URL stays as written.
        assert_eq!(texts(&reply("go to https://x.io/a", 80))[0], "go to https://x.io/a");
    }

    #[test]
    fn plain_caps_with_an_ellipsis() {
        let ls = wrap_plain("one two three four five six seven eight nine ten eleven", 10, 6, 3, TEXT);
        assert_eq!(ls.len(), 3);
        assert!(plain(&ls[2]).ends_with('…'));
        assert!(width(&ls[0]) <= 6);
    }
}
