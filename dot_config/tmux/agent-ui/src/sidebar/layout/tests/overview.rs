//! THE OVERVIEW (`crate::overview`, ⌥W ⇥): a WALL of tiles, one per live
//! agent, filling everything between the header and the shelf at every
//! size; every agent and shell reachable exactly once (a tile, a kid row, a
//! shelf chip, or counted); the order stable; needs-you never overflowed;
//! a reply bottom-aligned and wrapped by display width; a headline, "You:"
//! at most 2 lines; the quiet strip; the hour's timeline; the peek; the
//! keys (a paste swallowed); nothing panics.

use super::desk::{many, three};
use super::inbox::{ag, built_of, inbox_rows, report};
use super::*;
use crate::bands::BandOpts;
use crate::menu::keys::{Key, Mouse};
use crate::menu::letters::Letter;
use crate::overview::feed::{Content, Stats, Text};
use crate::overview::model;
use crate::overview::nav::{self, Dir, Nav, Shown};
use crate::overview::render::{self as ov, Frame as OFrame, HitKind, Mode as OMode};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The sizes the popup is opened at, and smaller ones.
const SIZES: [(u16, u16); 5] = [(197, 62), (222, 73), (140, 40), (100, 30), (60, 30)];

/// The inbox fixture plus a family in tmux (@16 and @17, kids of @12) and a
/// second asking agent in school.
fn families() -> Vec<String> {
    let tmux = [("space_index", "2"), ("space_color", "#94e2d5")];
    let school = [("space_index", "3"), ("space_color", "#f5c2e7")];
    let mut rows = inbox_rows();
    let r40 = report(40, 30);
    rows.push(ag("tmux", 6, "@16", "running", "kid one", 100, &[("child", "@12"), ("progress", &r40), tmux[0], tmux[1]]));
    rows.push(ag("tmux", 7, "@17", "idle", "kid two", 300, &[("child", "@12"), tmux[0], tmux[1]]));
    rows.push(ag("school", 3, "@23", "needs-input", "School asks", 30, &[("detail_kind", "ask"), ("detail", "Which class?"), school[0], school[1]]));
    rows
}

/// `spaces` more spaces of `per` agents each (mixed states, a pin, a shell)
/// on top of [`many`]'s desk: too much for any one screen.
fn crowd(spaces: usize, per: usize) -> Vec<String> {
    let states = ["running", "idle", "needs-input", "idle", "failed", "done", "idle", "running", "idle"];
    let mut rows = many(14);
    for s in 0..spaces {
        let sess = format!("sp{s}");
        let idx = (4 + s).to_string();
        let sp = [("space_index", idx.as_str()), ("space_color", "#a6e3a1")];
        rows.push(row(&sess, 0, &format!("@{}", 1000 + s * 100), &[("home", "1"), sp[0], sp[1]]));
        for i in 1..=per {
            let st = states[(i + s) % states.len()];
            let id = format!("@{}", 1000 + s * 100 + i);
            let title = format!("{sess} task number {i} with a long title");
            let mut more: Vec<(&str, &str)> = vec![sp[0], sp[1]];
            if i == 2 {
                more.push(("pinned", "300"));
            }
            // (Idle ones a day old: the shelf's.)
            let ago = if st == "idle" { 86_400 } else { 60 * i as i64 };
            rows.push(ag(&sess, i as u32, &id, st, &title, ago, &more));
        }
        rows.push(row(&sess, per as u32 + 1, &format!("@{}", 1000 + s * 100 + 99), &[("path", "/x/sh"), sp[0], sp[1]]));
    }
    rows
}

/// One space of `n` working agents (no idle one to fill the wall with).
fn working(n: usize) -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]])];
    for i in 0..n {
        let r = report((i * 7 % 99) as u8, 20);
        rows.push(ag("main", 1 + i as u32, &format!("@{}", 100 + i), "running", &format!("working task {i}"), 60 + i as i64, &[("progress", &r), sp[0], sp[1]]));
    }
    rows
}

fn v_of(rows: Vec<String>) -> ViewModel {
    built_of(rows, ("@2", "main"), "all", "spaces")
}

/// Every fixture: (name, view).
fn fixtures() -> Vec<(String, ViewModel)> {
    let sets: Vec<(&str, Vec<String>)> =
        vec![("inbox", inbox_rows()), ("three", three()), ("families", families()), ("many5", many(5)), ("many14", many(14)), ("crowd", crowd(8, 9))];
    let mut out: Vec<(String, ViewModel)> = sets.into_iter().map(|(n, r)| (n.to_string(), v_of(r))).collect();
    out.push(("families/inbox-view".into(), built_of(families(), ("@2", "main"), "all", "inbox")));
    out.push(("families/scoped".into(), built_of(families(), ("@2", "main"), "space", "spaces")));
    out
}

/// What the transcripts say, for the fixtures' agents: @2 a prompt, a
/// long reply and steps; @3 (asking) a reply; @12 a CJK and emoji reply;
/// @11 steps only.
fn texts() -> Content {
    let mut c = Content::default();
    let long: String = (1..=40).map(|i| format!("Line {i} of the reply says something useful about the work.")).collect::<Vec<_>>().join("\n");
    c.texts.insert(
        "@2".into(),
        Text {
            prompt_full: Some("make the overview a wall of tiles, one per live agent, showing what each was asked and what it says, big enough to triage without attaching; every tile fills its space and nothing is left blank anywhere on the screen at all".into()),
            reply: Some(format!("# Plan\n\n{long}\n\nThe **last** line of the reply.")),
            final_text: None,
            text_last: false,
                        steps: vec!["Reading render.rs".into(), "Editing tile.rs".into(), "Running cargo test".into()],
        },
    );
    c.texts.insert("@3".into(), Text { prompt_full: Some("time the focus blocks".into()), reply: Some("I drafted two decks.\n- deck A\n- deck B".into()), final_text: None, text_last: false, steps: Vec::new() });
    c.texts.insert("@12".into(), Text { prompt_full: None, reply: Some("日本語の文章はスペースが無いので文字の境界で折り返す 🎉🎉 emoji 🎉 too".into()), final_text: None, text_last: false, steps: Vec::new() });
    c.texts.insert("@11".into(), Text { prompt_full: None, reply: None, final_text: None, text_last: false, steps: vec!["Running cargo test".into()] });
    c.stats.insert("@2".into(), Stats { diff: Some(crate::insight::DiffStat { added: 272, removed: 77, files: 3 }), files: 3, ctx: Some(0.43), branch: "main".into() });
    c
}

fn lay(v: &ViewModel, w: u16, h: u16) -> OFrame {
    ov::layout(v, &Content::default(), w, h, &ov::Opts::default())
}

fn lay_c(v: &ViewModel, c: &Content, w: u16, h: u16) -> OFrame {
    ov::layout(v, c, w, h, &ov::Opts::default())
}

fn paint(f: &OFrame, sel: Option<&str>) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, f.width, f.height));
    ov::paint(f, sel, &mut buf);
    buf
}

fn text(f: &OFrame) -> String {
    ov::plain(&paint(f, None)).join("\n")
}

fn bo(v: &ViewModel) -> BandOpts {
    BandOpts { now: NOW as f64, fold_after: crate::view::FOLD_AFTER_DEFAULT, stale_after: crate::view::STALE_AFTER_DEFAULT, shells: v.shells }
}

/// Every agent and shell exactly once (a tile, a chip, or counted), nobody
/// else.
fn check_accounting(name: &str, v: &ViewModel, f: &OFrame) {
    let p = model::prepare(v);
    let want: BTreeMap<String, usize> = model::want(&p, bo(&p)).into_iter().map(|(_, w)| (w, 1)).collect();
    let mut got: BTreeMap<String, usize> = BTreeMap::new();
    for c in &f.covers {
        *got.entry(c.1.clone()).or_default() += 1;
    }
    assert_eq!(got, want, "{name} {}x{} ({:?}):\n{}", f.width, f.height, f.mode, text(f));
}

/// Every line and hit inside the screen, every line its own width.
fn check_bounds(name: &str, f: &OFrame) {
    for l in &f.lines {
        let w = crate::sidebar::layout::width(&l.segs);
        assert!(l.y < f.height && usize::from(l.x) + w <= usize::from(f.width), "{name}: line at ({}, {}) w {w} past {}x{}", l.x, l.y, f.width, f.height);
    }
    for h in &f.hits {
        assert!(h.x + h.w <= f.width && h.y + h.h <= f.height && h.w > 0 && h.h > 0, "{name}: hit {h:?} past {}x{}", f.width, f.height);
    }
}

/// The tiles cover the wall exactly: inside it, no overlap, areas adding
/// up (so no blank row or column anywhere).
fn check_fill(name: &str, f: &OFrame) {
    let (wx, wy, ww, wh) = f.wall;
    let mut area = 0u32;
    for (i, a) in f.tiles.iter().enumerate() {
        let c = a.cell;
        assert!(c.x >= wx && c.y >= wy && c.x + c.w <= wx + ww && c.y + c.h <= wy + wh, "{name}: {c:?} outside the wall {:?}", f.wall);
        area += u32::from(c.w) * u32::from(c.h);
        for b in &f.tiles[i + 1..] {
            let d = b.cell;
            let meet = c.x < d.x + d.w && d.x < c.x + c.w && c.y < d.y + d.h && d.y < c.y + c.h;
            assert!(!meet, "{name}: {c:?} overlaps {d:?}");
        }
    }
    assert_eq!(area, u32::from(ww) * u32::from(wh), "{name} {}x{}: the tiles do not fill the wall:\n{}", f.width, f.height, text(f));
    // And the shelf sits right under the wall, to the screen's bottom.
    assert_eq!(f.shelf.0, wy + wh, "{name}");
    assert_eq!(f.shelf.0 + f.shelf.1, f.height, "{name}");
}

#[test]
fn the_wall_fills_its_area_at_every_count_and_size() {
    for n in [1usize, 2, 3, 4, 6, 9, 12, 16] {
        let v = v_of(working(n));
        for (w, h) in SIZES {
            let f = lay_c(&v, &texts(), w, h);
            let name = format!("{n} tiles {w}x{h}");
            assert_eq!(f.mode, OMode::Wall, "{name}");
            check_fill(&name, &f);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
            assert!(f.tiles.iter().all(|t| t.cell.w >= 44 || w < 90), "{name}: a tile under 44 wide: {:?}", f.tiles);
            assert!(f.tiles.iter().all(|t| t.cell.h >= 8), "{name}: a tile under 8 tall: {:?}", f.tiles);
        }
    }
    // The shapes at 197 wide: 4 a 2x2, 6 a 3x2, 9 a 3x3, 16 a 4x4.
    for (n, cols, rows) in [(3, 3, 1), (4, 2, 2), (6, 3, 2), (9, 3, 3), (12, 4, 3), (16, 4, 4)] {
        let f = lay(&v_of(working(n)), 197, 62);
        let top = f.tiles.iter().filter(|t| t.cell.y == f.wall.1).count();
        let mut ys: Vec<u16> = f.tiles.iter().map(|t| t.cell.y).collect();
        ys.dedup();
        assert_eq!((top, ys.len(), f.tiles.len()), (cols, rows, n), "{n}: {:?}", f.tiles);
    }
    // Narrow: one column.
    let f = lay(&v_of(working(4)), 80, 40);
    assert!(f.tiles.iter().all(|t| t.cell.x == 0 && t.cell.w == 80), "{:?}", f.tiles);
}

#[test]
fn every_agent_is_reachable_once_at_every_size() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(120, 32), (101, 31), (250, 70), (300, 30), (89, 40), (40, 12), (39, 11)]) {
            let f = lay_c(&v, &texts(), w, h);
            check_bounds(&name, &f);
            check_accounting(&name, &v, &f);
            if f.mode == OMode::Wall {
                check_fill(&name, &f);
            }
        }
    }
}

/// Tab children are rows in their root's tile, never tiles; a kid's row is
/// the kid's hit.
#[test]
fn kids_ride_on_their_roots_tile() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    assert!(f.tiles.iter().all(|t| t.key != "@16" && t.key != "@17"));
    let p = f.hit("@12").expect("@12's tile").clone();
    for k in ["@16", "@17"] {
        let h = f.hit(k).unwrap_or_else(|| panic!("{k}'s row"));
        assert!(h.kind == HitKind::Kid && h.h == 1 && p.contains(h.x, h.y), "{h:?} in {p:?}");
    }
    let t = text(&f);
    assert!(t.contains("↳ ⠋ kid one") && t.contains("40%"), "{t}");
}

/// Order is by space (⌘N) then window index inside each zone (the active
/// tiles, then the quiet strip); attention never reshuffles.
#[test]
fn the_order_is_stable() {
    let v = v_of(families());
    let f = lay(&v, 222, 73);
    let keys: Vec<&str> = f.tiles.iter().map(|t| t.key.as_str()).collect();
    // Active: main @2 @3; tmux @11 @12 @14; school @23. Quiet: @5 @22.
    assert_eq!(keys, ["@2", "@3", "@11", "@12", "@14", "@23", "@5", "@22"], "{}", text(&f));
    // The same day with @11 asking: same places.
    let asks: Vec<String> = families().into_iter().map(|r| if r.split('\x1f').any(|x| x == "@11") { r.replacen("running", "needs-input", 1) } else { r }).collect();
    let g = lay(&v_of(asks), 222, 73);
    let k2: Vec<&str> = g.tiles.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, k2);
    assert!(g.hit("@11").unwrap().needs);
}

/// More tiles than fit: needs-you are all drawn; the least urgent go to the
/// shelf as `+N working:` chips, each reachable.
#[test]
fn needs_you_never_overflow() {
    let v = v_of(crowd(8, 9));
    let p = model::prepare(&v);
    let wall = model::wall(&p, bo(&p));
    let needs: Vec<&str> = wall.tiles.iter().filter(|t| t.mood.needs()).map(|t| t.agent.window_id.as_str()).collect();
    assert!(needs.len() > 8, "{needs:?}");
    for (w, h) in SIZES {
        let f = lay(&v, w, h);
        for k in &needs {
            let hit = f.hit(k).unwrap_or_else(|| panic!("{w}x{h}: {k} not drawn"));
            assert_eq!(hit.kind, HitKind::Tile, "{w}x{h}: {k}");
        }
        check_fill(&format!("crowd {w}x{h}"), &f);
    }
    let f = lay(&v, 197, 62);
    let t = text(&f);
    assert!(t.contains(" working:"), "{t}");
    // The overflowed agents are chips (as many as the shelf holds).
    let over: Vec<&str> = wall.tiles.iter().filter(|t| f.tiles.iter().all(|p| p.key != t.agent.window_id)).map(|t| t.agent.window_id.as_str()).collect();
    assert!(!over.is_empty());
    assert!(over.iter().any(|k| f.hit(k).is_some_and(|h| h.kind == HitKind::Chip)), "{t}");
}

/// The reply: re-flowed to the tile's width by display width, the newest
/// lines at the bottom, older ones off the top.
#[test]
fn the_reply_is_bottom_aligned_and_wrapped() {
    let v = v_of(families());
    let c = texts();
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let p = f.tiles.iter().find(|t| t.key == "@2").expect("@2's tile").cell;
    let inner: Vec<String> = (p.y + 1..p.y + p.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(p.x)).take(usize::from(p.w)).collect()).collect();
    let pos = |needle: &str| inner.iter().position(|l| l.contains(needle));
    // The last reply line sits right above the steps, which end the body.
    let last = pos("The last line of the reply.").expect("the last line drawn");
    let cur = pos("Running cargo test").expect("the current step");
    assert!(last < cur, "{inner:#?}");
    assert!(pos("Line 40 of").is_some(), "{inner:#?}");
    assert!(pos("Line 1 of").is_none(), "older lines scroll off: {inner:#?}");
    assert!(pos("# Plan").is_none(), "markers dropped");
    // The CJK and emoji reply, wrapped by cells inside @12's tile.
    check_bounds("cjk", &f);
    let t = text(&f);
    assert!(t.contains("日本語"), "{t}");
    // A narrow tile wraps the CJK reply over several lines.
    let n = lay_c(&v, &c, 60, 30);
    check_bounds("cjk narrow", &n);
}

/// "You:" is the latest prompt, dim, under the headline: at most 2 lines
/// (then `…`), 1 in a quiet tile.
#[test]
fn you_is_capped_at_two_lines() {
    let v = v_of(families());
    let f = lay_c(&v, &texts(), 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let p = f.tiles.iter().find(|t| t.key == "@2").unwrap().cell;
    // (Its first row is the headline.)
    let row = |k: u16| lines[usize::from(p.y + 2 + k)].chars().skip(usize::from(p.x)).take(usize::from(p.w)).collect::<String>();
    assert!(row(0).starts_with("│ You: make the overview"), "{}", row(0));
    assert!(row(1).starts_with("│      ") && row(1).contains('…'), "{}", row(1));
    assert!(!row(2).contains("You:") && !row(2).starts_with("│      "), "{}", row(2));
}

/// A tight title keeps the title, the % and bar, the age and the space;
/// the progress label is the headline, the body's first row, bold.
#[test]
fn a_tight_title_gives_up_the_label_first() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let buf = paint(&f, None);
    let lines = ov::plain(&buf);
    let p = f.tiles.iter().find(|t| t.key == "@2").unwrap().cell;
    let top = &lines[usize::from(p.y)];
    assert!(top.contains("Agent collaboration · main") && top.contains("80% ████████░░ · 5m") && !top.contains("running tests"), "{top}");
    let first: String = lines[usize::from(p.y + 1)].chars().skip(usize::from(p.x)).collect();
    assert!(first.starts_with("│ running tests"), "{first}");
    assert!(buf[(p.x + 2, p.y + 1)].modifier.contains(ratatui::style::Modifier::BOLD));
    // Wide: still only the % and bar on the title.
    let f = lay(&v_of(working(1)), 197, 62);
    let top = &ov::plain(&paint(&f, None))[usize::from(ov::TOP)];
    assert!(top.contains("working task 0 · main") && top.contains("0%"), "{top}");
    // Tighter still: the space goes before the age, the age before the bar.
    let f = lay(&v, 100, 30);
    let t = text(&f);
    assert!(t.contains("Agent collaboration"), "{t}");
}

/// Steps: bookkeeping calls dropped, repeats counted, at most 4 under a
/// reply; a new turn with no reply yet shows the turn before's, dim, under
/// `── earlier ──`.
#[test]
fn steps_are_the_work_and_an_empty_turn_shows_the_one_before() {
    let v = v_of(families());
    let mut c = Content::default();
    let steps: Vec<String> = ["Reading a.rs", "Tmux: progress", "Loading tools", "Running cargo test", "Running cargo test", "Running cargo test", "Editing b.rs", "Editing c.rs", "Editing d.rs", "Reading e.rs"].iter().map(|s| s.to_string()).collect();
    c.texts.insert("@11".into(), Text { prompt_full: Some("go".into()), reply: Some("Working on it.".into()), final_text: None, text_last: false, steps: steps.clone() });
    let t = text(&lay_c(&v, &c, 197, 62));
    assert!(!t.contains("Tmux: progress") && !t.contains("Loading tools"), "{t}");
    assert!(!t.contains("Reading a.rs") && !t.contains("Running cargo test") && t.contains("› Editing b.rs"), "4 under a reply: {t}");
    assert!(t.contains("⠋ Reading e.rs"), "{t}");
    // No reply on this turn: the one before's, then every step.
    c.texts.insert("@11".into(), Text { prompt_full: Some("next".into()), reply: None, final_text: None, text_last: false, steps });
    c.earlier.insert("@11".into(), (Some("next".into()), "The **previous** answer.".into()));
    let f = lay_c(&v, &c, 197, 62);
    let t = text(&f);
    assert!(t.contains("── earlier ──") && t.contains("The previous answer.") && t.contains("› Reading a.rs"), "{t}");
    assert!(t.contains("› Running cargo test ×3"), "{t}");
    // ...dim; for another prompt it is not shown.
    let buf = paint(&f, None);
    let (x, y) = find(&buf, "previous");
    assert_eq!(buf[(x, y)].fg, Ink::Pal("overlay2").color());
    c.earlier.insert("@11".into(), (Some("older".into()), "The previous answer.".into()));
    assert!(!text(&lay_c(&v, &c, 197, 62)).contains("earlier"));
}

/// Where `s` starts on screen.
fn find(buf: &Buffer, s: &str) -> (u16, u16) {
    let lines = ov::plain(buf);
    for (y, l) in lines.iter().enumerate() {
        if let Some(i) = l.find(s) {
            let x = crate::text::wez::dwidth(&l[..i]);
            return (x as u16, y as u16);
        }
    }
    panic!("{s} not on screen");
}

/// A reply cut at the top starts with a dim `⋮`, at a paragraph's start.
#[test]
fn a_cut_reply_starts_at_a_paragraph() {
    let v = v_of(families());
    let mut c = Content::default();
    let long: String = (1..=30).map(|i| format!("- bullet {i} is long enough that it wraps onto a second line inside a tile of this width")).collect::<Vec<_>>().join("\n");
    c.texts.insert("@11".into(), Text { reply: Some(long), ..Text::default() });
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let p = f.tiles.iter().find(|t| t.key == "@11").unwrap().cell;
    let inner: Vec<String> = (p.y + 1..p.y + p.h - 1).map(|y| lines[usize::from(y)][..].chars().skip(usize::from(p.x) + 2).collect()).collect();
    let i = inner.iter().position(|l| l.starts_with('⋮')).unwrap_or_else(|| panic!("{inner:#?}"));
    assert!(inner[i + 1].starts_with("- bullet"), "{inner:#?}");
}

/// An old idle tile's body is a step dimmer; its title is not.
#[test]
fn old_idle_tiles_are_dimmer() {
    let v = v_of(families());
    let mut c = Content::default();
    // @5 (Class planning) idle 2h: a quiet tile. (List items: the headline
    // is not their opening sentence, so each is drawn once.)
    c.texts.insert("@5".into(), Text { reply: Some("- Plan drafted".into()), ..Text::default() });
    c.texts.insert("@2".into(), Text { reply: Some("- Fresh reply".into()), ..Text::default() });
    let buf = paint(&lay_c(&v, &c, 197, 62), None);
    let (x, y) = find(&buf, "Plan drafted");
    assert_eq!(buf[(x, y)].fg, Ink::Pal("sub").color());
    let (x, y) = find(&buf, "Fresh reply");
    assert_eq!(buf[(x, y)].fg, Ink::Pal("text").color());
    let (x, y) = find(&buf, "Class planning");
    assert_eq!(buf[(x, y)].fg, Ink::Pal("text").color());
}

/// No control character in a prompt, reply or step reaches a cell (an
/// escape is a space; what followed it is plain text).
#[test]
fn escapes_never_reach_the_terminal() {
    let v = v_of(working(3));
    let mut c = Content::default();
    let evil = "ok \x1b]52;c;ZXZpbA==\x07 \x1b[2J\u{9b}31m \x07 end";
    for i in 0..3 {
        c.texts.insert(format!("@{}", 100 + i), Text { prompt_full: Some(evil.into()), reply: Some(format!("{evil}\n> {evil}")), final_text: None, text_last: false, steps: vec![evil.into()] });
    }
    let buf = paint(&lay_c(&v, &c, 197, 62), None);
    let bad = |ch: char| (ch as u32) < 0x20 || (0x7f..=0x9f).contains(&(ch as u32));
    assert!(buf.content.iter().all(|cell| !cell.symbol().chars().any(bad)));
    let ansi = crate::sidebar::layout::to_ansi(&buf);
    assert!(!ansi.contains("\x1b]") && !ansi.contains('\x07') && !ansi.contains('\u{9b}') && !ansi.contains("\x1b[2J"));
}

/// The shelf packs its sections onto as few rows as fit.
#[test]
fn the_shelf_packs_its_rows() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    assert_eq!(f.shelf.1, 1, "{}", text(&f));
    let l = &ov::plain(&paint(&f, None))[usize::from(f.shelf.0)];
    assert!(l.contains("IDLE") && l.contains("  │  SHELLS") && l.contains("│  PARKED 1"), "{l}");
    let f = lay(&v, 100, 30);
    assert!(f.shelf.1 >= 2);
    check_fill("packed", &f);
}

/// The bottom border: the hour's timeline from the event log, the facts.
#[test]
fn the_timeline_reads_the_event_log() {
    let v = v_of(families());
    let mut c = texts();
    let ev = |t: i64, st: &str, prev: &str| crate::events::Event::parse(&[t.to_string(), "@2".into(), "main".into(), "1".into(), st.into(), prev.into(), String::new(), "t".into(), String::new()].join("\x1f")).unwrap();
    c.set_events(vec![ev(NOW - 3000, "running", "idle"), ev(NOW - 1800, "needs-input", "running"), ev(NOW - 1700, "running", "needs-input")]);
    let f = ov::layout(&v, &c, 197, 62, &ov::Opts { now: Some(NOW as f64), ..ov::Opts::default() });
    let buf = paint(&f, None);
    let p = f.tiles.iter().find(|t| t.key == "@2").unwrap().cell;
    let y = p.y + p.h - 1;
    let row: String = (p.x..p.x + p.w).map(|x| buf[(x, y)].symbol().to_string()).collect();
    assert!(row.starts_with("└─ 60m ·"), "{row}");
    // A quiet tile has none.
    let q = f.tiles.iter().find(|t| t.quiet).unwrap().cell;
    let qrow: String = (q.x..q.x + q.w).map(|x| buf[(x, q.y + q.h - 1)].symbol().to_string()).collect();
    assert!(!qrow.contains("60m"), "{qrow}");
    let yellow = Ink::Pal("yellow").color();
    let blue = Ink::Pal("dimblue").color();
    assert!((p.x..p.x + p.w).any(|x| buf[(x, y)].symbol() == "█" && buf[(x, y)].fg == yellow), "the ask shows: {row}");
    assert!((p.x..p.x + p.w).any(|x| buf[(x, y)].symbol() == "█" && buf[(x, y)].fg == blue), "{row}");
    assert!(row.contains("+272 −77 · 3 files · ctx 43%"), "{row}");
}

/// A first frame: no transcript text yet, the tiles say what the sidebar
/// says (a working one's activity, a step) or `no reply yet`.
#[test]
fn the_first_frame_without_text_says_something() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let t = text(&f);
    assert!(t.contains("› Edit layout.rs"), "@2's run detail: {t}");
    assert!(t.contains("no reply yet"), "{t}");
    assert!(t.contains("Which deck?") && t.contains("⏎ go answer"), "the ask, pinned: {t}");
    // With steps and no reply: the steps.
    let mut c = Content::default();
    c.texts.insert("@11".into(), Text { steps: vec!["Reading a.rs".into(), "Running cargo test".into()], ..Text::default() });
    let t = text(&lay_c(&v, &c, 197, 62));
    assert!(t.contains("› Reading a.rs") && t.contains("⠋ Running cargo test"), "{t}");
}

/// A harness with no transcript shows its pane's tail; the frame says
/// which tiles want one.
#[test]
fn a_harness_without_a_transcript_shows_its_pane() {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = working(2);
    let since = format!("{} running", NOW - 50);
    rows.push(row("main", 9, "@9", &[("state", "running"), ("summary", "Open code"), ("since", since.as_str()), ("kind", "opencode"), sp[0], sp[1]]));
    let v = v_of(rows);
    let f = lay(&v, 197, 62);
    assert_eq!(f.tails, ["@9"]);
    let mut c = Content::default();
    c.tails.insert("@9".into(), vec!["$ opencode run".into(), "thinking about it".into()]);
    let t = text(&lay_c(&v, &c, 197, 62));
    assert!(t.contains("thinking about it"), "{t}");
}

/// Space peeks: the selected agent's live capture over the wall; the shelf
/// stays; Space or esc back; esc on the wall closes.
#[test]
fn peek_zooms_one_tile_over_the_wall() {
    let v = v_of(families());
    let mut c = texts();
    let line = crate::ansi::parse_line("\x1b[1;32mlive\x1b[0m pane text");
    c.peek = Some(("@12".into(), vec![line]));
    let f = ov::layout(&v, &c, 197, 62, &ov::Opts { peek: Some("@12".into()), ..ov::Opts::default() });
    assert_eq!(f.mode, OMode::Peek);
    assert_eq!(f.peek.as_deref(), Some("@12"));
    let tiles: Vec<&ov::Hit> = f.hits.iter().filter(|h| h.kind == HitKind::Tile).collect();
    assert_eq!(tiles.len(), 1);
    assert_eq!((tiles[0].x, tiles[0].y, tiles[0].w, tiles[0].h), f.wall);
    let t = text(&f);
    assert!(t.contains("live pane text") && t.contains("· live"), "{t}");
    assert!(f.shelf.1 > 0 && t.contains("SPACES"), "{t}");
    check_accounting("peek", &v, &f);
    check_bounds("peek", &f);
    // The keys: Space peeks the selection, Space again back, esc back, esc closes.
    let w = lay(&v, 197, 62);
    let (shown, now) = on_screen(&w);
    let mut nav = Nav::default();
    nav.sel = Some("@12".into());
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Char(' '), &shown, now, &mut fx));
    assert_eq!(nav.peek.as_deref(), Some("@12"));
    assert!(!nav.act(Key::Char(' '), &shown, now, &mut fx));
    assert_eq!(nav.peek, None);
    nav.peek = Some("@12".into());
    assert!(!nav.act(Key::Esc, &shown, now, &mut fx), "esc leaves the peek");
    assert_eq!(nav.peek, None);
    assert!(nav.act(Key::Esc, &shown, now, &mut fx), "esc on the wall closes");
    assert!(fx.went.is_empty());
}

/// Records what the overview did; `fail`: every go fails with it.
#[derive(Default)]
struct Fx {
    went: Vec<Target>,
    fail: Option<String>,
}

impl nav::Effects for Fx {
    fn go(&mut self, t: &Target) -> Result<(), String> {
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        self.went.push(t.clone());
        Ok(())
    }
}

fn hit_of<'f>(f: &'f OFrame, win: &str) -> &'f ov::Hit {
    f.hit(win).unwrap_or_else(|| panic!("{win} not a hit: {:?}", f.hits.iter().map(|h| &h.key).collect::<Vec<_>>()))
}

fn on_screen(f: &OFrame) -> (Shown, Instant) {
    let mut s = Shown::default();
    let t = Instant::now();
    s.show(f.clone(), t);
    (s, t + Duration::from_secs(1))
}

fn click(x: u16, y: u16) -> Key {
    Key::Mouse(Mouse { button: 0, col: x, row: y, press: true })
}

/// The selection starts on the first needs-you tile, else the client's own
/// tile, else the first tile.
#[test]
fn the_default_selection() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert_eq!(nav.sel.as_deref(), Some("@3"), "the first asking tile");
    let calm: Vec<String> = families().into_iter().map(|r| r.replace("needs-input", "idle")).collect();
    let v = v_of(calm);
    let f = lay(&v, 197, 62);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@12"));
    assert_eq!(nav.sel.as_deref(), Some("@12"), "his own tab's tile");
    let mut nav = Nav::default();
    nav.settle(&f, Some("@nowhere"));
    assert_eq!(nav.sel.as_deref(), Some(f.tiles[0].key.as_str()), "the first tile");
    // It holds across a redraw at another size.
    nav.sel = Some("@14".into());
    nav.settle(&lay(&v, 140, 40), Some("@2"));
    assert_eq!(nav.sel.as_deref(), Some("@14"));
}

/// Arrows move geometrically between tiles, down into the shelf and up
/// out of it; never onto a kid's row.
#[test]
fn arrows_move_between_tiles_and_the_shelf() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let stops: Vec<&ov::Hit> = f.hits.iter().filter(|h| h.kind != HitKind::Kid).collect();
    for cur in &stops {
        for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
            if let Some(n) = nav::nearest(cur, d, &stops) {
                let ok = match d {
                    Dir::Down => n.y >= cur.y + cur.h,
                    Dir::Up => n.y + n.h <= cur.y,
                    Dir::Right => n.x >= cur.x + cur.w,
                    Dir::Left => n.x + n.w <= cur.x,
                };
                assert!(ok, "{d:?} from {cur:?} went to {n:?}");
            }
        }
    }
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    // 6 active tiles at 197x62: @2 @3 @11 / @12 @14 @23, the quiet strip
    // @5 @22. @2 → right @3 → down @14 (under it) → left @12.
    nav.sel = Some("@2".into());
    assert!(!nav.act(Key::Char(crate::review::view::RIGHT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@3"));
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@14"));
    assert!(!nav.act(Key::Char(crate::review::view::LEFT), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    // Down twice: the quiet strip, then the shelf.
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(hit_of(&f, nav.sel.as_deref().unwrap()).kind, HitKind::Tile);
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    let chip = hit_of(&f, nav.sel.as_deref().unwrap()).clone();
    assert_eq!(chip.kind, HitKind::Chip, "{chip:?}");
    assert!(chip.y >= f.shelf.0);
    // Up again: a bottom-row tile.
    let bottom = f.tiles.iter().map(|t| t.cell.y).max().unwrap();
    nav.sel = Some(chip.key.clone());
    let mut up = nav.clone();
    while hit_of(&f, up.sel.as_deref().unwrap()).kind == HitKind::Chip {
        assert!(!up.act(Key::Up, &shown, now, &mut fx));
    }
    assert_eq!(hit_of(&f, up.sel.as_deref().unwrap()).y, bottom);
    assert!(fx.went.is_empty(), "moving goes nowhere");
}

/// ⇥ cycles the needs-you tiles first, then the others.
#[test]
fn tab_cycles_needs_you_first() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    let mut seen = vec![nav.sel.clone().unwrap()];
    for _ in 0..f.order.len() {
        nav.act(Key::Tab, &shown, now, &mut fx);
        seen.push(nav.sel.clone().unwrap());
    }
    assert_eq!(&seen[..3], ["@3", "@23", "@2"], "{seen:?}");
    assert_eq!(seen.last(), seen.first(), "it wraps");
    // ⇧⇥ from the first needs-you tile: the last of the others.
    nav.act(Key::BackTab, &shown, now, &mut fx);
    let last_calm = f.order.iter().rev().find(|(_, n)| !*n).unwrap();
    assert_eq!(nav.sel.as_deref(), Some(last_calm.0.as_str()));
}

#[test]
fn letters_select_and_go() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    // @12's letter, typed: its tile selected; ⏎: go there and close.
    let Some(Letter::Single(c)) = hit_of(&f, "@12").letter else { panic!("@12 has a single letter") };
    let mut nav = Nav::default();
    let mut fx = Fx::default();
    assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    assert!(nav.act(Key::Enter, &shown, now, &mut fx), "⏎ closes");
    assert_eq!(fx.went, [Target::Go { win: "@12".into(), session: "tmux".into() }]);
    // ⌥W + letter: straight there.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::AltW, &shown, now, &mut fx));
    assert!(nav.act(Key::Char(c), &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
    // A shell's chip: ⏎ is its Shell target.
    let s15 = hit_of(&f, "@15").clone();
    assert_eq!(s15.kind, HitKind::Chip);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    nav.sel = Some("@15".into());
    assert!(nav.act(Key::Enter, &shown, now, &mut fx));
    assert_eq!(fx.went, [s15.target]);
    // A letter on nobody drawn goes straight there; nobody's at all says so.
    let v = v_of(crowd(8, 9));
    let f = lay(&v, 100, 30);
    let drawn: Vec<&str> = f.hits.iter().map(|h| h.key.as_str()).collect();
    let (shown, now) = on_screen(&f);
    if let Some((Letter::Single(c), t)) = f.letters.iter().find(|(l, t)| matches!(l, Letter::Single(_)) && matches!(t, Target::Go { win, .. } if !drawn.contains(&win.as_str()))).cloned() {
        let mut fx = Fx::default();
        assert!(Nav::default().act(Key::Char(c), &shown, now, &mut fx));
        assert_eq!(fx.went, [t]);
    }
    if let Some(c) = ('a'..='z').find(|c| !f.letters.iter().any(|(l, _)| *l == Letter::Single(*c))) {
        let mut fx = Fx::default();
        let mut nav = Nav::default();
        assert!(!nav.act(Key::Char(c), &shown, now, &mut fx));
        assert!(nav.msg.is_some() && fx.went.is_empty());
    }
}

#[test]
fn a_click_is_enter_and_a_kid_row_is_the_kid() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let h = hit_of(&f, "@2").clone();
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(nav.act(click(h.x + h.w - 1, h.y + h.h - 1), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@2".into(), session: "main".into() }]);
    let k = hit_of(&f, "@16").clone();
    let mut fx = Fx::default();
    assert!(nav.act(click(k.x + 3, k.y), &shown, now, &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@16".into(), session: "tmux".into() }]);
    // A release, the wheel, the header rule do nothing.
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(Key::Mouse(Mouse { button: 0, col: h.x, row: h.y, press: false }), &shown, now, &mut fx));
    assert!(!nav.act(Key::Mouse(Mouse { button: 64, col: h.x, row: h.y, press: true }), &shown, now, &mut fx));
    assert!(!nav.act(click(f.width - 1, 1), &shown, now, &mut fx));
    assert!(fx.went.is_empty());
}

/// Input resolves against the frame ON SCREEN, and a tile that only just
/// moved under the pointer takes no press.
#[test]
fn input_goes_by_the_frame_on_screen_and_a_moved_tile_waits() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 197, 62);
    // The same day without @2: @3's tile takes @2's place.
    let gone = |r: &String| r.split('\x1f').any(|f| f == "@2");
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 197, 62);
    let (h2, h3) = (hit_of(&a, "@2").clone(), hit_of(&b, "@3").clone());
    assert_eq!((h2.x, h2.y), (h3.x, h3.y), "@3 lands where @2 was");
    let t0 = Instant::now();
    let mut shown = Shown::default();
    shown.show(a.clone(), t0);
    let mut fx = Fx::default();
    assert!(Nav::default().act(click(h2.x + 1, h2.y + 1), &shown, t0 + Duration::from_secs(1), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@2".into(), session: "main".into() }]);
    let t1 = t0 + Duration::from_secs(1);
    shown.show(b.clone(), t1);
    let mut fx = Fx::default();
    let mut nav = Nav::default();
    assert!(!nav.act(click(h3.x + 1, h3.y + 1), &shown, t1 + Duration::from_millis(100), &mut fx));
    assert!(fx.went.is_empty(), "{:?}", fx.went);
    assert!(nav.act(click(h3.x + 1, h3.y + 1), &shown, t1 + nav::SETTLE + Duration::from_millis(10), &mut fx));
    assert_eq!(fx.went, [Target::Go { win: "@3".into(), session: "main".into() }]);
}

#[test]
fn the_ways_out() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx::default();
    for keys in [vec![Key::Esc], vec![Key::CtrlC], vec![Key::AltW, Key::Tab]] {
        let mut nav = Nav::default();
        nav.settle(&f, Some("@2"));
        assert!(nav.handle(&keys, &shown, now, &mut fx), "{keys:?} closes");
    }
    assert!(fx.went.is_empty());
}

#[test]
fn a_failed_jump_says_why_until_the_next_key() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let mut fx = Fx { fail: Some("pane gone".into()), ..Fx::default() };
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert!(!nav.act(Key::Enter, &shown, now, &mut fx), "a failed go stays open");
    assert_eq!(nav.msg.as_deref(), Some("pane gone"));
    let g = ov::layout(&v, &Content::default(), 197, 62, &ov::Opts { msg: nav.msg.clone(), ..ov::Opts::default() });
    assert!(ov::plain(&paint(&g, None))[0].contains("✕ pane gone"));
    assert!(!nav.act(Key::Down, &shown, now, &mut fx));
    assert_eq!(nav.msg, None, "the next key clears it");
}

/// PARKED is a count, never a chip: nothing on the overview un-parks.
#[test]
fn parked_is_a_count_without_a_hit() {
    let v = v_of(three());
    let f = lay(&v, 197, 62);
    assert!(f.hit("@901").is_none(), "{:?}", f.hits.iter().map(|h| &h.key).collect::<Vec<_>>());
    assert!(f.letters.iter().all(|(_, t)| !matches!(t, Target::Go { win, .. } if win == "@901")));
    let t = text(&f);
    assert!(t.contains("PARKED 1"), "{t}");
    check_accounting("three", &v, &f);
}

/// The shelf: pins with their ⌥W digit, idle agents, shells, spaces.
#[test]
fn the_shelf_holds_the_rest() {
    let v = v_of(crowd(2, 9));
    let f = lay(&v, 197, 62);
    let shelf: Vec<String> = ov::plain(&paint(&f, None))[usize::from(f.shelf.0)..].to_vec();
    let s = shelf.join("\n");
    for w in ["PINNED", "⌥W ", "IDLE", "SHELLS", "SPACES", "⌘1 main", "PARKED 1"] {
        assert!(s.contains(w), "{w}: {s}");
    }
    let home = hit_of(&f, "home:main");
    assert_eq!(home.target, Target::Session("main".into()));
}

/// The header never cuts: its keys or at least the way out at 60, 120 and
/// 197 wide.
#[test]
fn the_header_fits() {
    for (name, v) in fixtures() {
        for w in [60u16, 120, 197] {
            let l = ov::plain(&paint(&lay(&v, w, 40), None))[0].clone();
            assert!(l.trim_end().ends_with("back") || l.contains(" back to "), "{name} {w}: {l}");
            assert!(crate::text::wez::dwidth(&l) <= usize::from(w));
        }
        let l = ov::plain(&paint(&lay(&v, 197, 40), None))[0].clone();
        assert!(l.contains("␣ peek · ⏎ go · esc back to main"), "{name}: {l}");
        let l = ov::plain(&paint(&lay(&v, 120, 40), None))[0].clone();
        assert!(l.contains("⏎ go"), "{name}: {l}");
    }
}

/// Small windows: one column of tiles under 90 wide; a list under 40x12;
/// never an empty screen.
#[test]
fn small_windows() {
    let v = v_of(families());
    let f = lay(&v, 70, 30);
    assert_eq!(f.mode, OMode::Wall);
    assert!(f.tiles.iter().all(|t| t.cell.x == 0 && t.cell.h >= if t.quiet { ov::STRIP_H } else { 8 }), "{:?}", f.tiles);
    let f = lay(&v, 38, 11);
    assert_eq!(f.mode, OMode::List);
    let t = text(&f);
    assert!(t.lines().count() >= 10 && t.contains("more"), "{t}");
    check_accounting("list", &v, &f);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert!(nav.sel.is_some());
    // No agents at all: a quiet panel, the shelf.
    let f = lay(&v_of(vec![row("main", 0, "@1", &[("home", "1"), ("space_index", "1")])]), 120, 30);
    let t = text(&f);
    assert!(t.contains("no agents running"), "{t}");
}

#[test]
fn nothing_panics_at_any_size() {
    let vs = [v_of(crowd(8, 9)), built_of(families(), ("@2", "main"), "all", "inbox")];
    for v in &vs {
        for (w, h) in [(1, 1), (0, 0), (2, 1), (500, 200), (41, 3), (99, 29), (100, 29), (89, 12), (40, 12), (43, 200)] {
            let f = lay_c(v, &texts(), w, h);
            check_bounds("tiny", &f);
            let _ = paint(&f, f.hits.first().map(|h| h.key.as_str()));
        }
        for w in (1..=260).step_by(29) {
            for h in (1..=80).step_by(13) {
                let f = lay_c(v, &texts(), w, h);
                check_bounds("sweep", &f);
                let _ = paint(&f, f.hits.iter().find(|h| h.kind == HitKind::Tile).map(|h| h.key.as_str()));
            }
        }
    }
}

/// Hits never overlap (but a kid's row inside its tile) and never repeat.
#[test]
fn hits_do_not_overlap_or_repeat() {
    let mut bad = Vec::new();
    for (name, v) in fixtures() {
        for (w, h) in SIZES.into_iter().chain([(300, 12), (100, 200), (143, 40), (39, 30)]) {
            let f = lay_c(&v, &texts(), w, h);
            for (i, a) in f.hits.iter().enumerate() {
                for b in &f.hits[i + 1..] {
                    let meet = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                    let inside = |o: &ov::Hit, i: &ov::Hit| i.kind == HitKind::Kid && o.kind == HitKind::Tile && o.contains(i.x, i.y);
                    if meet && !inside(a, b) && !inside(b, a) {
                        bad.push(format!("{name} {w}x{h}: overlap {} {}", a.key, b.key));
                    }
                }
            }
            let mut keys: Vec<&String> = f.hits.iter().map(|h| &h.key).collect();
            keys.sort();
            let n = keys.len();
            keys.dedup();
            if keys.len() != n {
                bad.push(format!("{name} {w}x{h}: duplicate hit keys"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A selected tile's border is drawn heavy; a chip's ground lifts.
#[test]
fn the_selection_shows() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let p = f.tiles.iter().find(|t| t.key == "@2").unwrap().cell;
    let buf = paint(&f, Some("@2"));
    assert_eq!(buf[(p.x, p.y)].symbol(), "┏");
    assert_eq!(buf[(p.x, p.y + 1)].symbol(), "┃");
    let c = hit_of(&f, "@15");
    let (plain, lifted) = (paint(&f, None), paint(&f, Some("@15")));
    assert_ne!(plain[(c.x, c.y)].bg, lifted[(c.x, c.y)].bg);
}

/// Open to first frame, the overview's own path: the feed from a snapshot
/// (no insight, no capture), the layout, the paint.
#[test]
fn the_first_frame_is_fast() {
    let mut rows = families();
    let mut client = vec![String::new(), "client".into(), CLIENT.into(), "@2".into(), "main".into(), "on".into(), "all".into(), String::new(), String::new()];
    client.extend((0..crate::tmux::STATUS_FORMATS.len()).map(|i| if i == 40 { "spaces".to_string() } else { String::new() }));
    rows.push(client.join("\x1f"));
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-none-{}", std::process::id()))));
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let mut feed = crate::overview::feed::Feed::bare(tmux.clone(), Some(CLIENT.into()), crate::insight::Insights::off());
        feed.core.snapshot = Snapshot::parse(&rows.join("\n"));
        let t = Instant::now();
        let (view, base) = feed.build();
        let mut c = Content::default();
        feed.content(&view, &mut c);
        let f = ov::layout(&view, &c, 197, 62, &base);
        let _ = paint(&f, None);
        best = best.min(t.elapsed());
        assert!(f.hit("@12").is_some());
    }
    eprintln!("overview first frame (families, 197x62, this build): {:.1} ms", best.as_secs_f64() * 1e3);
    assert!(best < Duration::from_millis(100), "{best:?}");
}

/// The insight's text reaches the tiles through the feed; a new turn with
/// no reply yet asks for the one before's; an interrupt marker reads
/// `(interrupted)`.
#[test]
fn the_insight_text_reaches_the_tiles() {
    let mut v = v_of(families());
    let set = |v: &mut ViewModel, win: &str, i: crate::insight::Insight| {
        for a in v.spaces.iter_mut().flat_map(|s| s.agents.iter_mut()) {
            if a.window_id == win {
                a.insight = Some(i.clone());
            }
        }
    };
    let i = crate::insight::Insight { prompt_full: Some("[Request interrupted by user]".into()), reply: Some("partial **answer**".into()), steps: vec!["Reading x.rs".into()], ..Default::default() };
    set(&mut v, "@2", i);
    set(&mut v, "@11", crate::insight::Insight { prompt_full: Some("next".into()), transcript: "/nonexistent/t.jsonl".into(), ..Default::default() });
    let tmux = crate::tmux::Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-ov-text-{}", std::process::id()))));
    let mut feed = crate::overview::feed::Feed::bare(tmux, Some(CLIENT.into()), crate::insight::Insights::off());
    let mut c = Content::default();
    feed.content(&v, &mut c);
    assert_eq!(c.texts["@2"].reply.as_deref(), Some("partial **answer**"));
    assert_eq!(c.want_earlier.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["@11"]);
    // What the worker read comes in through `earlier`; asked once.
    c.earlier.insert("@11".into(), (Some("next".into()), "read later".into()));
    feed.content(&v, &mut c);
    assert!(c.want_earlier.is_empty());
    let t = text(&lay_c(&v, &c, 197, 62));
    assert!(t.contains("You: (interrupted)") && t.contains("partial answer") && t.contains("read later"), "{t}");
}

/// `active` working agents and `quiet` idle ones (2 h, older the further
/// down), in one space.
fn calm(active: usize, quiet: usize) -> Vec<String> {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let mut rows = vec![row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]])];
    for i in 0..active {
        rows.push(ag("main", 1 + i as u32, &format!("@{}", 100 + i), "running", &format!("busy {i}"), 60, &[sp[0], sp[1]]));
    }
    for i in 0..quiet {
        rows.push(ag("main", 20 + i as u32, &format!("@{}", 200 + i), "idle", &format!("calm {i}"), 7200 + 60 * i as i64, &[sp[0], sp[1]]));
    }
    rows
}

/// Two tile sizes: the active tiles in the big grid, the quiet ones in one
/// strip of short tiles under it (the rest on the shelf); no active tile:
/// the most recent quiet ones promoted; a lone active tile: one beside it.
#[test]
fn quiet_tiles_take_a_strip_of_short_ones() {
    let check = |name: &str, v: &ViewModel, f: &OFrame| {
        check_fill(name, f);
        check_bounds(name, f);
        check_accounting(name, v, f);
    };
    // Six active, two quiet (families at 197x62): the strip is the wall's
    // last row, 7 tall, quiet only.
    let v = v_of(families());
    let f = lay_c(&v, &texts(), 197, 62);
    let strip: Vec<_> = f.tiles.iter().filter(|t| t.cell.h == ov::STRIP_H).collect();
    assert_eq!(strip.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["@5", "@22"], "{:?}", f.tiles);
    assert!(strip.iter().all(|t| t.quiet && t.cell.y + t.cell.h == f.wall.1 + f.wall.3));
    assert!(f.tiles.iter().filter(|t| !t.quiet).all(|t| t.cell.h >= 10));
    check("families", &v, &f);
    // A quiet tile: title, headline, one You line, three of reply, footer.
    let lines = ov::plain(&paint(&f, None));
    let q = strip[0].cell;
    let inner: Vec<String> = (q.y + 1..q.y + q.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(q.x)).take(usize::from(q.w)).collect()).collect();
    assert_eq!(inner.len(), 5, "{inner:#?}");
    // One active tile: one quiet tile beside it, the next four in the
    // strip, the last on the shelf.
    let v = v_of(calm(1, 6));
    let f = lay(&v, 197, 62);
    let big: Vec<&str> = f.tiles.iter().filter(|t| t.cell.h > ov::STRIP_H).map(|t| t.key.as_str()).collect();
    assert_eq!(big, ["@100", "@200"], "{:?}", f.tiles);
    assert!(f.tiles.iter().find(|t| t.key == "@100").unwrap().cell.w <= 110);
    assert_eq!(f.tiles.iter().filter(|t| t.cell.h == ov::STRIP_H).count(), 4);
    assert_eq!(hit_of(&f, "@205").kind, HitKind::Chip, "{}", text(&f));
    check("calm(1, 6)", &v, &f);
    // None active: never an empty wall.
    let v = v_of(calm(0, 6));
    let f = lay(&v, 197, 62);
    assert_eq!(f.tiles.iter().filter(|t| t.cell.h > ov::STRIP_H).count(), model::MIN_TILES, "{:?}", f.tiles);
    check("calm(0, 6)", &v, &f);
    for (w, h) in SIZES.into_iter().chain([(90, 20), (44, 18), (300, 30)]) {
        for (a, q) in [(0, 9), (1, 9), (3, 9), (9, 9)] {
            let v = v_of(calm(a, q));
            let f = lay(&v, w, h);
            if f.mode == OMode::Wall {
                check(&format!("calm({a}, {q}) {w}x{h}"), &v, &f);
            }
        }
    }
}

/// The headline: one bold line where the agent stands.
#[test]
fn every_tile_leads_with_a_headline() {
    use crate::overview::tile::{opening, without, Para};
    let r = "# Title\n\nIntro **said**. More.\n\n- a\n- b\n\nAll **done** here. Next steps follow.\n\n1. one";
    assert_eq!(opening(r, Para::First), Some("Intro said.".into()), "headings and lists are not prose");
    assert_eq!(opening(r, Para::Last), Some("All done here.".into()));
    assert_eq!(opening("- only\n- items", Para::First), None);
    assert_eq!(opening("…\ncut text. More", Para::First), Some("cut text.".into()), "a cut reply's `…` line is no paragraph");
    assert_eq!(without(r, Para::First, "Intro said."), "# Title\n\nMore.\n\n- a\n- b\n\nAll **done** here. Next steps follow.\n\n1. one");
    assert_eq!(without("All set.\n\n- x", Para::First, "All set."), "- x");
    assert_eq!(without("All set.", Para::First, "All set."), "");
    let v = v_of(families());
    let mut c = texts();
    // Done: the FINAL message's opening sentence (not the preamble written
    // before the tool calls, not the footnotes).
    let fin = "The fix is in. Tests pass.\n\n- a.rs\n\nSources: - somewhere";
    c.texts.insert("@14".into(), Text { reply: Some(format!("Reading the files first.\n\n{fin}")), final_text: Some(fin.into()), ..Text::default() });
    // A final message that opens with a heading, the reply cut.
    let fin22 = "## Result\n\n**Answer:** it works. More";
    c.texts.insert("@22".into(), Text { reply: Some(format!("…\nfootnote para.\n\n{fin22}")), final_text: Some(fin22.into()), ..Text::default() });
    // A reply that is only the one sentence.
    c.texts.insert("@5".into(), Text { reply: Some("All set.".into()), final_text: Some("All set.".into()), ..Text::default() });
    let f = lay_c(&v, &c, 197, 62);
    let buf = paint(&f, None);
    let lines = ov::plain(&buf);
    let inner = |k: &str| -> Vec<String> {
        let p = f.tiles.iter().find(|t| t.key == k).unwrap().cell;
        (p.y + 1..p.y + p.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(p.x) + 2).take(usize::from(p.w) - 4).collect::<String>().trim_end().to_string()).collect()
    };
    let first = |k: &str| {
        let p = f.tiles.iter().find(|t| t.key == k).unwrap().cell;
        assert!(buf[(p.x + 2, p.y + 1)].modifier.contains(ratatui::style::Modifier::BOLD), "{k}");
        inner(k)[0].clone()
    };
    assert_eq!(first("@14"), "The fix is in.");
    assert_eq!(first("@22"), "Answer: it works.");
    assert_eq!(first("@5"), "All set.");
    assert_eq!(first("@3"), "Which deck?", "the question");
    assert_eq!(first("@2"), "running tests", "the progress label");
    assert_eq!(first("@11"), "Running cargo test", "no label: the step");
    // Never said twice: the body goes on after it; a reply that was only
    // the sentence leaves the body blank (not `no reply yet`).
    let b14 = inner("@14");
    assert_eq!(b14.iter().filter(|l| l.contains("The fix is in")).count(), 1, "{b14:#?}");
    assert!(b14.iter().any(|l| l.contains("Tests pass.")) && b14.iter().any(|l| l.contains("Reading the files first.")), "{b14:#?}");
    let b5 = inner("@5");
    assert_eq!(b5.iter().filter(|l| l.contains("All set")).count(), 1, "{b5:#?}");
    assert!(!b5.iter().any(|l| l.contains("no reply yet")), "{b5:#?}");
    let b22 = inner("@22");
    assert_eq!(b22.iter().filter(|l| l.contains("it works")).count(), 1, "{b22:#?}");
    // A final message with no prose: the reply's last prose paragraph.
    let mut c = texts();
    c.texts.insert("@14".into(), Text { reply: Some("Intro.\n\nLast words here.\n\n- a\n- b".into()), final_text: Some("- a\n- b".into()), ..Text::default() });
    // Working, no label: the final message when nothing came after it,
    // else the step.
    c.texts.insert("@11".into(), Text { reply: Some("Found it. Fixing now".into()), final_text: Some("Found it. Fixing now".into()), text_last: true, steps: vec!["Running cargo test".into()], ..Text::default() });
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let first = |f: &OFrame, lines: &[String], k: &str| {
        let p = f.tiles.iter().find(|t| t.key == k).unwrap().cell;
        lines[usize::from(p.y + 1)].chars().skip(usize::from(p.x) + 2).take(usize::from(p.w) - 4).collect::<String>().trim_end().to_string()
    };
    assert_eq!(first(&f, &lines, "@14"), "Last words here.");
    assert_eq!(first(&f, &lines, "@11"), "Found it.");
    c.texts.get_mut("@11").unwrap().text_last = false;
    let f = lay_c(&v, &c, 197, 62);
    assert_eq!(first(&f, &ov::plain(&paint(&f, None)), "@11"), "Running cargo test");
    // Working with nothing at all to say: a dim line, not a blank one.
    let f = lay(&v_of(calm(1, 0)), 197, 62);
    let buf = paint(&f, None);
    let p = f.tiles[0].cell;
    assert!(ov::plain(&buf)[usize::from(p.y + 1)].contains("working · no activity yet"));
    assert_eq!(buf[(p.x + 2, p.y + 1)].fg, Ink::Pal("overlay2").color());
}

/// A done or idle reply longer than its tile: the final message from its
/// START (the conclusion), `⋮` at the bottom; the footnotes off the end.
#[test]
fn a_long_final_message_shows_its_top() {
    let v = v_of(families());
    let mut c = texts();
    let notes: String = (1..=40).map(|i| format!("Footnote {i} is here.")).collect::<Vec<_>>().join("\n\n");
    let fin = format!("Shipped the overview. Every tile reads well.\n\nSecond point first in line.\n\n{notes}");
    c.texts.insert("@14".into(), Text { reply: Some(format!("Preamble before tools.\n\n{fin}")), final_text: Some(fin), ..Text::default() });
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let p = f.tiles.iter().find(|t| t.key == "@14").unwrap().cell;
    let inner: Vec<String> = (p.y + 1..p.y + p.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(p.x) + 2).take(usize::from(p.w) - 4).collect::<String>().trim_end().to_string()).collect();
    assert_eq!(inner[0], "Shipped the overview.", "{inner:#?}");
    let body: Vec<&String> = inner.iter().skip(1).skip_while(|l| l.starts_with("You:") || l.starts_with("     ")).collect();
    assert!(body[0].starts_with("Every tile reads well."), "{inner:#?}");
    assert!(inner.iter().any(|l| l.contains("Second point")), "{inner:#?}");
    assert_eq!(inner.last().map(String::as_str), Some("⋮"), "{inner:#?}");
    assert!(!inner.iter().any(|l| l.contains("Footnote 40") || l.contains("Preamble")), "{inner:#?}");
    // A quiet tile: the same, every row text.
    c.texts.insert("@5".into(), c.texts["@14"].clone());
    let f = lay_c(&v, &c, 197, 62);
    let lines = ov::plain(&paint(&f, None));
    let p = f.tiles.iter().find(|t| t.key == "@5").unwrap().cell;
    let inner: Vec<String> = (p.y + 1..p.y + p.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(p.x) + 2).take(usize::from(p.w) - 4).collect::<String>().trim_end().to_string()).collect();
    assert!(inner.iter().all(|l| !l.is_empty()) && inner.last().map(String::as_str) == Some("⋮"), "{inner:#?}");
}

/// A quiet strip tile uses every row: the cut reply has no blank line
/// above or below its `⋮`.
#[test]
fn a_quiet_tile_wastes_no_row() {
    let v = v_of(families());
    let mut c = texts();
    let long: String = (1..=12).map(|i| format!("Paragraph {i} goes on for a while.")).collect::<Vec<_>>().join("\n\n");
    c.texts.insert("@5".into(), Text { prompt_full: Some("plan".into()), reply: Some(long), ..Text::default() });
    let f = lay_c(&v, &c, 197, 62);
    let p = f.tiles.iter().find(|t| t.key == "@5").unwrap();
    assert_eq!(p.cell.h, ov::STRIP_H);
    let lines = ov::plain(&paint(&f, None));
    let inner: Vec<String> = (p.cell.y + 1..p.cell.y + p.cell.h - 1).map(|y| lines[usize::from(y)].chars().skip(usize::from(p.cell.x) + 2).take(usize::from(p.cell.w) - 4).collect::<String>().trim_end().to_string()).collect();
    assert!(inner.iter().all(|l| !l.is_empty()), "{inner:#?}");
    assert_eq!(inner[2], "⋮", "{inner:#?}");
    // (No final message known: the headline is the last paragraph, so the
    // body's tail is the one before it.)
    assert!(inner[0].contains("Paragraph 12") && inner[4].contains("Paragraph 11"), "{inner:#?}");
}

/// The default selection is never a quiet tile while an active one is up:
/// his own tab only when it is active.
#[test]
fn the_default_selection_skips_his_quiet_tab() {
    let sp = [("space_index", "1"), ("space_color", "#b4befe")];
    let rows = vec![
        row("main", 0, "@1", &[("home", "1"), sp[0], sp[1]]),
        ag("main", 1, "@2", "idle", "mine, long idle", 7200, &[sp[0], sp[1]]),
        ag("main", 2, "@3", "done", "finished", 120, &[sp[0], sp[1]]),
        ag("main", 3, "@4", "running", "busy", 60, &[sp[0], sp[1]]),
    ];
    let f = lay(&v_of(rows), 197, 62);
    assert!(f.tiles.iter().any(|t| t.key == "@2" && t.quiet), "{:?}", f.tiles);
    let mut nav = Nav::default();
    nav.settle(&f, Some("@2"));
    assert_eq!(nav.sel.as_deref(), Some("@4"), "the first working tile");
    let mut nav = Nav::default();
    nav.settle(&f, Some("@3"));
    assert_eq!(nav.sel.as_deref(), Some("@3"), "his own, active");
}

/// A frame laid out but never painted does not move the selection: a
/// queued ⏎ acts on what he saw selected, never on a re-settled tile.
#[test]
fn a_queued_enter_acts_on_the_selection_drawn() {
    let here = ("@4", "main");
    let a = lay(&built_of(families(), here, "all", "spaces"), 197, 62);
    let mut nav = Nav::default();
    nav.settle(&a, None);
    let drawn = nav.sel.clone().unwrap();
    // The selected tile's window goes; the next frame is laid out, not yet
    // painted (input was pending), so nothing settles on it.
    let gone = |r: &String| r.split('\x1f').any(|f| f == drawn);
    let b = lay(&built_of(families().into_iter().filter(|r| !gone(r)).collect(), here, "all", "spaces"), 197, 62);
    assert!(b.hit(&drawn).is_none());
    let (shown, now) = on_screen(&a);
    let mut fx = Fx::default();
    assert!(nav.handle(&[Key::Enter], &shown, now, &mut fx));
    assert_eq!(fx.went.len(), 1);
    assert!(matches!(&fx.went[0], Target::Go { win, .. } if *win == drawn), "{:?}", fx.went);
}

/// The spinner's tick wraps nothing and repaints only the spinner cells.
#[test]
fn a_tick_rewraps_nothing_and_turns_only_the_spinners() {
    let v = v_of(families());
    let c = texts();
    let at = |spin: usize| ov::layout(&v, &c, 197, 62, &ov::Opts { now: Some(NOW as f64), spin, ..ov::Opts::default() });
    let f0 = at(0);
    let wraps = c.wrapped.get();
    assert!(wraps > 0);
    let f1 = at(1);
    assert_eq!(c.wrapped.get(), wraps, "the same text at the same width: from the cache");
    let mut b0 = paint(&f0, None);
    assert!(!f0.spin_cells().is_empty());
    assert!(ov::respin(&mut b0, &f0.spin_cells(), 1));
    assert_eq!(b0, paint(&f1, None), "the tick's repaint is the next frame");
    assert!(!ov::respin(&mut b0, &f0.spin_cells(), 1), "nothing left to turn");
}

/// A paste (a burst of printable keys) selects nothing and goes nowhere;
/// typing one letter still selects.
#[test]
fn a_paste_is_swallowed() {
    let v = v_of(families());
    let f = lay(&v, 197, 62);
    let (shown, now) = on_screen(&f);
    let Some(Letter::Single(c)) = hit_of(&f, "@12").letter else { panic!("@12 has a single letter") };
    let mut nav = Nav::default();
    nav.sel = Some("@2".into());
    let mut fx = Fx::default();
    let paste: Vec<Key> = format!("{c}{c}x y{c}").chars().map(Key::Char).collect();
    assert!(!nav.handle(&paste, &shown, now, &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@2"));
    // Its tail, in the next read moments later: still the paste.
    assert!(!nav.handle(&[Key::Char(c)], &shown, now + Duration::from_millis(10), &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@2"));
    assert!(fx.went.is_empty());
    // A key typed after: works.
    assert!(!nav.handle(&[Key::Char(c)], &shown, now + Duration::from_millis(200), &mut fx));
    assert_eq!(nav.sel.as_deref(), Some("@12"));
    // `;` and a letter, one read: two keys, not a paste.
    let mut nav = Nav::default();
    let _ = nav.handle(&[Key::Char(';'), Key::Char('a')], &shown, now + Duration::from_secs(5), &mut fx);
}

/// PARKED never takes a shelf row of its own while the last row can make
/// room for it.
#[test]
fn parked_joins_the_last_shelf_row() {
    for (name, v) in fixtures() {
        for (w, h) in SIZES {
            let f = lay(&v, w, h);
            if f.mode != OMode::Wall {
                continue;
            }
            let lines = ov::plain(&paint(&f, None));
            for y in f.shelf.0..f.shelf.0 + f.shelf.1 {
                let l = lines[usize::from(y)].trim();
                assert!(!(l.starts_with("PARKED") && f.shelf.1 > 1), "{name} {w}x{h}: {l}\n{}", text(&f));
            }
        }
    }
}

/// The frames, for a person to look at (writes the review file).
#[test]
#[ignore]
fn overview_frames_for_review() {
    let out = std::env::var("OVERVIEW_FRAMES").unwrap_or_else(|_| "/private/tmp/claude-501/s/412011989078/scratchpad/wall-frames.txt".into());
    let mut s = String::new();
    let sets: Vec<(&str, ViewModel)> = vec![
        ("families", v_of(families())),
        ("three desk tabs", v_of(three())),
        ("many(14) desk tabs", v_of(many(14))),
        ("crowd: 8 more spaces of 9", v_of(crowd(8, 9))),
        ("one working, six quiet", v_of(calm(1, 6))),
        ("all quiet", v_of(calm(0, 6))),
    ];
    let c = texts();
    let frame = |s: &mut String, title: String, v: &ViewModel, f: &OFrame| {
        let mut nav = Nav::default();
        nav.settle(f, v.cur_win.as_deref());
        s.push_str(&format!("==== {title} · {}x{} · {:?} · selected {:?}\n", f.width, f.height, f.mode, nav.sel));
        for l in ov::plain(&paint(f, nav.sel.as_deref())) {
            s.push_str(l.trim_end());
            s.push('\n');
        }
        s.push('\n');
    };
    for (name, v) in &sets {
        for (w, h) in [(197, 62), (222, 73), (140, 40), (100, 30)] {
            let f = lay_c(v, &c, w, h);
            frame(&mut s, name.to_string(), v, &f);
        }
    }
    let v = v_of(families());
    let mut pc = texts();
    let cap = "\x1b[1m● Bash(cargo test)\x1b[0m\n  ⎿ running 412 tests\n  test overview::wall ... \x1b[32mok\x1b[0m\n\n> make the shelf denser\n";
    pc.peek = Some(("@12".into(), crate::actions::peek_from_capture(cap, 50)));
    let f = ov::layout(&v, &pc, 197, 62, &ov::Opts { peek: Some("@12".into()), ..ov::Opts::default() });
    frame(&mut s, "families, peek @12".into(), &v, &f);
    std::fs::write(&out, s).expect("write the frames");
}
